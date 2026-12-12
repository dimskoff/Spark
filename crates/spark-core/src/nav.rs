//! Navigation: layered grids, polygon meshes and agents that follow routes on either surface.
//!
//! The grid has several floors: every column keeps all heights an agent can stand at. It is made by casting rays and
//! testing the agent's capsule, so it needs a physics backend and bodies; bake it again when the level changes.

use std::cell::OnceCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};

use glam::{Quat, Vec3};

use crate::physics::{QueryOptions, Shape};
use crate::scene::ObjectId;
use crate::world::World;

#[path = "navmesh.rs"]
mod mesh;
pub use mesh::{NavArea, NavLink, NavMesh, NavPolygon, bake_mesh};

/// Largest grid (cells in one floor).
pub const MAX_CELLS: usize = 1_000_000;

/// Height above a floor that a carving obstacle has to reach into to cut it: a body stands through
/// this much of a column, so a beam higher than an agent does not cut the floor under it (m).
const CARVE_HEADROOM: f32 = 2.0;

/// Most runtime links one world can hold: a script that adds links every frame cannot grow the list
/// without end (the same cap as the authored links of a mesh bake).
const MAX_RUNTIME_LINKS: usize = 4_096;

/// Seconds ahead that local avoidance looks for contacts: enough to turn, short enough to keep the
/// agents on their routes.
const AVOID_HORIZON: f32 = 0.7;

/// Headings tried around the wanted one (radians); a fan is deterministic and needs no solver.
const AVOID_ANGLES: [f32; 13] = [0.0, 0.5, -0.5, 1.0, -1.0, 1.5, -1.5, 2.0, -2.0, 2.5, -2.5, 3.0, -3.0];

/// Speed fractions of the wanted speed tried for every heading: full tilt down to a stop.
const AVOID_SPEEDS: [f32; 5] = [1.0, 0.75, 0.5, 0.25, 0.0];

/// Contacts closer than this in Y belong to the same floor for avoidance (m).
const AVOID_FLOOR: f32 = 2.0;

/// A link traversal waiting for the script host: which agent crossed which runtime link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Traversal {
    pub agent: ObjectId,
    /// Handle returned by [`Nav::link`].
    pub link: u32,
}

/// One step of an agent's route.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    /// Walk the ground to the next corner.
    #[default]
    Walk,
    /// Travel straight to the next corner without a ground snap (an authored link). The handle names
    /// the runtime link when it has one; links baked with `bake_mesh` carry none.
    Link(Option<u32>),
}

impl Step {
    pub fn is_link(self) -> bool {
        matches!(self, Step::Link(_))
    }
}

/// What to bake.
#[derive(Clone, Debug, PartialEq)]
pub struct NavSpec {
    pub min: Vec3,
    pub max: Vec3,
    /// Size of a cell (m).
    pub cell: f32,
    pub radius: f32,
    pub height: f32,
    /// Highest step up or down between neighbours (m).
    pub step: f32,
    /// Steepest ground (radians).
    pub slope: f32,
    /// What counts as the level.
    pub query: QueryOptions,
}

impl Default for NavSpec {
    fn default() -> Self {
        Self {
            min: Vec3::splat(-20.0),
            max: Vec3::splat(20.0),
            cell: 0.5,
            radius: 0.3,
            height: 1.8,
            step: 0.4,
            slope: 50f32.to_radians(),
            query: QueryOptions::default(),
        }
    }
}

/// The walkable places of a level.
#[derive(Clone, Debug, Default)]
pub struct NavGrid {
    min: Vec3,
    cell: f32,
    step: f32,
    size: (usize, usize),
    /// Heights of every column, lowest first.
    columns: Vec<Vec<f32>>,
    /// Parallel to `columns`: a place a dynamic obstacle carved out (see [`Nav::obstacle`]).
    blocked: Vec<Vec<bool>>,
    /// Painted volumes and their distance multipliers (see [`Nav::mark`]); later volumes win.
    areas: Vec<NavArea>,
    /// The connected part ("island") of every place, same shape as `columns`; made on the first path search. A target on
    /// another island is refused at once instead of searching the whole island of the start. Dropped when a carve
    /// changes which places touch.
    islands: OnceCell<Vec<Vec<u32>>>,
}

/// A place: column x, z and floor.
type Spot = (usize, usize, usize);

#[derive(PartialEq)]
struct Open(f32, Spot);
impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Open {
    fn cmp(&self, o: &Self) -> Ordering {
        // The smallest cost first; the spot makes the order the same in every run.
        o.0.total_cmp(&self.0).then_with(|| o.1.cmp(&self.1))
    }
}

const AROUND: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];

/// A runtime link as seen by the grid search: endpoint places and authored points.
#[derive(Clone, Copy)]
struct Jump {
    id: u32,
    a: Spot,
    b: Spot,
    from: Vec3,
    to: Vec3,
    cost: f32,
    both: bool,
}

/// A link the route takes into one place.
#[derive(Clone, Copy)]
struct Taken {
    id: u32,
    entry: Vec3,
    exit: Vec3,
}

impl NavGrid {
    /// Number of places to stand (carved ones are not places).
    pub fn len(&self) -> usize {
        let width = self.size.0;
        self.columns
            .iter()
            .enumerate()
            .map(|(i, c)| c.iter().enumerate().filter(|(f, _)| !self.is_blocked(i % width, i / width, *f)).count())
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn column(&self, x: usize, z: usize) -> &[f32] {
        &self.columns[z * self.size.0 + x]
    }

    fn at(&self, s: Spot) -> Vec3 {
        let y = self.column(s.0, s.1)[s.2];
        Vec3::new(self.min.x + (s.0 as f32 + 0.5) * self.cell, y, self.min.z + (s.1 as f32 + 0.5) * self.cell)
    }

    fn is_blocked(&self, x: usize, z: usize, f: usize) -> bool {
        self.blocked.get(z * self.size.0 + x).and_then(|b| b.get(f)).copied().unwrap_or(false)
    }

    /// The distance multiplier of a place: the last painted volume that contains it wins.
    pub fn cost(&self, at: Vec3) -> f32 {
        self.areas.iter().rfind(|a| at.cmpge(a.min).all() && at.cmple(a.max).all()).map_or(1.0, |a| a.cost)
    }

    /// The neighbour in a direction, if one can walk there.
    fn next(&self, s: Spot, d: (i32, i32)) -> Option<Spot> {
        let x = s.0.checked_add_signed(d.0 as isize).filter(|x| *x < self.size.0)?;
        let z = s.1.checked_add_signed(d.1 as isize).filter(|z| *z < self.size.1)?;
        let y = self.column(s.0, s.1)[s.2];
        let floor = self.column(x, z).iter().enumerate().position(|(f, h)| (h - y).abs() <= self.step && !self.is_blocked(x, z, f))?;
        // No cutting of corners.
        if d.0 != 0 && d.1 != 0 {
            self.next(s, (d.0, 0))?;
            self.next(s, (0, d.1))?;
        }
        Some((x, z, floor))
    }

    /// The place nearest to a point (within `reach` meters).
    fn spot(&self, p: Vec3, reach: f32) -> Option<Spot> {
        if self.cell <= 0.0 {
            return None;
        }
        let c = ((p.x - self.min.x) / self.cell, (p.z - self.min.z) / self.cell);
        let r = (reach / self.cell).ceil();
        let range =
            |c: f32, n: usize| ((c - r).floor().max(0.0) as usize)..=((c + r).floor().clamp(-1.0, n as f32 - 1.0) as i64).max(0) as usize;
        let mut best: Option<(f32, Spot)> = None;
        for z in range(c.1, self.size.1) {
            for x in range(c.0, self.size.0) {
                if x >= self.size.0 || z >= self.size.1 {
                    continue;
                }
                for f in 0..self.column(x, z).len() {
                    if self.is_blocked(x, z, f) {
                        continue;
                    }
                    let d = self.at((x, z, f)).distance(p);
                    if d <= reach + self.cell && best.is_none_or(|b| d < b.0) {
                        best = Some((d, (x, z, f)));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// The walkable point nearest to `p`.
    pub fn nearest(&self, p: Vec3, reach: f32) -> Option<Vec3> {
        self.spot(p, reach).map(|s| self.at(s))
    }

    /// A walk from `from` to `to` (without the start). `None`: there is none. Ends as near as possible to `to`
    /// on the grid when `to` itself is walkable within two meters.
    pub fn path(&self, from: Vec3, to: Vec3) -> Option<Vec<Vec3>> {
        let (a, b) = (self.spot(from, 2.0)?, self.spot(to, 2.0)?);
        if self.island(a) != self.island(b) {
            return None;
        }
        let goal = self.at(b);
        let (spots, taken) = self.search(a, b, goal, &[])?;
        Some(self.corners(&spots, &taken, goal, to))
    }

    /// A walk that may use runtime links, for example to cross a gap or a ladder between two islands.
    /// Returns the corners and, per corner, whether it is entered over a link and with which handle.
    pub fn path_with_links(&self, from: Vec3, to: Vec3, links: &[(u32, NavLink)]) -> Option<(Vec<Vec3>, Vec<Step>)> {
        let (a, b) = (self.spot(from, 2.0)?, self.spot(to, 2.0)?);
        let jumps: Vec<Jump> = links
            .iter()
            .filter_map(|&(id, link)| {
                let (x, y) = (self.spot(link.from, 2.0)?, self.spot(link.to, 2.0)?);
                (x != y).then_some(Jump { id, a: x, b: y, from: link.from, to: link.to, cost: link.cost, both: link.bidirectional })
            })
            .collect();
        if jumps.is_empty() {
            return self.path(from, to).map(|path| {
                let steps = vec![Step::Walk; path.len()];
                (path, steps)
            });
        }
        let goal = self.at(b);
        let (spots, taken) = self.search(a, b, goal, &jumps)?;
        let mut points: Vec<Vec3> = Vec::new();
        let mut steps: Vec<Step> = Vec::new();
        for i in self.kept(&spots, &taken).into_iter().skip(1) {
            match taken[i] {
                Some(jump) => {
                    // Walk to the authored start, then travel the link as one exact 3D segment.
                    if points.last() != Some(&jump.entry) {
                        points.push(jump.entry);
                        steps.push(Step::Walk);
                    }
                    points.push(jump.exit);
                    steps.push(Step::Link(Some(jump.id)));
                }
                None => {
                    points.push(self.at(spots[i]));
                    steps.push(Step::Walk);
                }
            }
        }
        // The very point, if it lies in the last cell and no link ends there.
        let close = (to.x - goal.x).abs().max((to.z - goal.z).abs()) <= self.cell * 0.5;
        if close && (points.is_empty() || steps.last() == Some(&Step::Walk)) {
            if !points.is_empty() {
                points.pop();
            }
            points.push(Vec3::new(to.x, goal.y, to.z));
            if steps.last() != Some(&Step::Walk) {
                steps.push(Step::Walk);
            }
        }
        Some((points, steps))
    }

    /// A* over the places; link endpoints become extra edges. Returns the places along the route and,
    /// for each of them, the link (handle, authored start and exit point) it was entered over.
    fn search(&self, a: Spot, b: Spot, goal: Vec3, jumps: &[Jump]) -> Option<(Vec<Spot>, Vec<Option<Taken>>)> {
        // Cheap refusal first: a jump may join two islands, so only islands decide when there are none.
        if jumps.is_empty() && a != b && self.island(a) != self.island(b) {
            return None;
        }
        let min_cost = 0.01; // the smallest area multiplier, so the heuristic never overestimates
        let mut cost: HashMap<Spot, f32> = HashMap::from([(a, 0.0)]);
        let mut came: HashMap<Spot, (Spot, Option<Taken>)> = HashMap::new();
        let mut open = BinaryHeap::from([Open(0.0, a)]);
        let mut closed = std::collections::HashSet::new();
        while let Some(Open(f, s)) = open.pop() {
            if s == b {
                break;
            }
            if !closed.insert(s) {
                continue;
            }
            let base = cost[&s];
            if f > base + self.at(s).distance(goal) * min_cost {
                continue;
            }
            let mut relax = |n: Spot, c: f32, jump: Option<Taken>| {
                if cost.get(&n).is_none_or(|old| c < *old) {
                    cost.insert(n, c);
                    came.insert(n, (s, jump));
                    open.push(Open(c + self.at(n).distance(goal) * min_cost, n));
                }
            };
            for d in AROUND {
                let Some(n) = self.next(s, d) else { continue };
                relax(n, base + self.at(s).distance(self.at(n)) * self.cost(self.at(n)), None);
            }
            // A link can be entered from its own endpoint place only: the walk to it is a normal path.
            for jump in jumps {
                let (target, entry, exit) = if jump.a == s {
                    (jump.b, jump.from, jump.to)
                } else if jump.both && jump.b == s {
                    (jump.a, jump.to, jump.from)
                } else {
                    continue;
                };
                let length = entry.distance(exit);
                relax(target, base + length * jump.cost, Some(Taken { id: jump.id, entry, exit }));
            }
        }
        if a != b && !came.contains_key(&b) {
            return None;
        }
        let mut chain = vec![b];
        while *chain.last()? != a {
            chain.push(came.get(chain.last()?)?.0);
        }
        chain.reverse();
        let mut taken = vec![None];
        for pair in chain.windows(2) {
            taken.push(came.get(&pair[1]).and_then(|(_, jump)| *jump));
        }
        Some((chain, taken))
    }

    /// The places that survive corner smoothing. The ends of a link are always kept so the straight
    /// 3D segment is not smoothed away.
    fn kept(&self, spots: &[Spot], taken: &[Option<Taken>]) -> Vec<usize> {
        let mut keep = vec![0];
        let mut last = 0;
        for i in 1..spots.len() {
            let boundary = taken[i].is_some() || taken.get(i + 1).is_some_and(Option::is_some) || i + 1 == spots.len();
            if boundary || !self.straight(spots[last], spots[i + 1]) {
                keep.push(i);
                last = i;
            }
        }
        keep
    }

    /// The places along a route as corner points; without links this is [`NavGrid::path`].
    fn corners(&self, spots: &[Spot], taken: &[Option<Taken>], goal: Vec3, to: Vec3) -> Vec<Vec3> {
        let mut out: Vec<Vec3> = self.kept(spots, taken).into_iter().skip(1).map(|i| self.at(spots[i])).collect();
        // The very point, if it lies in the last cell.
        if (to.x - goal.x).abs().max((to.z - goal.z).abs()) <= self.cell * 0.5 {
            out.pop();
            out.push(Vec3::new(to.x, goal.y, to.z));
        }
        out
    }

    fn island(&self, s: Spot) -> u32 {
        let islands = self.islands.get_or_init(|| self.find_islands());
        islands[s.1 * self.size.0 + s.0][s.2]
    }

    /// Labels every place with its connected part. A diagonal move may be allowed one way and not the other (corners are
    /// checked from the side one starts on), so parts join over a move in either direction: places with different
    /// labels can never reach each other, which is all `path` needs.
    fn find_islands(&self) -> Vec<Vec<u32>> {
        // Union-find over every place, numbered column by column.
        let mut first = Vec::with_capacity(self.columns.len() + 1);
        let mut n = 0u32;
        for c in &self.columns {
            first.push(n);
            n += c.len() as u32;
        }
        let index = |s: Spot| first[s.1 * self.size.0 + s.0] + s.2 as u32;
        let mut parent: Vec<u32> = (0..n).collect();
        fn root(parent: &mut [u32], mut i: u32) -> u32 {
            while parent[i as usize] != i {
                parent[i as usize] = parent[parent[i as usize] as usize];
                i = parent[i as usize];
            }
            i
        }
        for z in 0..self.size.1 {
            for x in 0..self.size.0 {
                for f in 0..self.column(x, z).len() {
                    if self.is_blocked(x, z, f) {
                        continue;
                    }
                    let s = (x, z, f);
                    for d in AROUND {
                        if let Some(m) = self.next(s, d) {
                            let (a, b) = (root(&mut parent, index(s)), root(&mut parent, index(m)));
                            if a != b {
                                parent[a.max(b) as usize] = a.min(b);
                            }
                        }
                    }
                }
            }
        }
        self.columns.iter().enumerate().map(|(ci, c)| (0..c.len()).map(|f| root(&mut parent, first[ci] + f as u32)).collect()).collect()
    }

    /// Paints a volume: places inside it cost `area.cost` times the walked distance.
    pub fn paint(&mut self, area: NavArea) {
        self.areas.push(area);
    }

    /// Reprices every painted volume with this name (the price is used by later [`NavGrid::paint`] calls too).
    /// Returns true when at least one volume carries the name.
    pub fn price(&mut self, name: &str, cost: f32) -> bool {
        let mut hit = false;
        for area in &mut self.areas {
            if area.name == name {
                area.cost = cost;
                hit = true;
            }
        }
        hit
    }

    /// Cuts (or restores) the places covered by the carving obstacles. Only the columns in `dirty` are
    /// recomputed: callers pass the union of the volumes that were added and removed.
    pub fn apply_carves(&mut self, carves: &[(Vec3, Vec3)], dirty: (Vec3, Vec3)) -> bool {
        if self.cell <= 0.0 || self.size.0 == 0 || self.size.1 == 0 || !dirty.0.is_finite() || !dirty.1.is_finite() {
            return false;
        }
        self.blocked.resize_with(self.columns.len(), Vec::new);
        for (b, c) in self.blocked.iter_mut().zip(&self.columns) {
            b.resize(c.len(), false);
        }
        let x0 = (((dirty.0.x - self.min.x) / self.cell).floor().max(0.0) as usize).min(self.size.0 - 1);
        let x1 = (((dirty.1.x - self.min.x) / self.cell).ceil().max(0.0) as usize).min(self.size.0 - 1);
        let z0 = (((dirty.0.z - self.min.z) / self.cell).floor().max(0.0) as usize).min(self.size.1 - 1);
        let z1 = (((dirty.1.z - self.min.z) / self.cell).ceil().max(0.0) as usize).min(self.size.1 - 1);
        let mut changed = false;
        for z in z0..=z1 {
            for x in x0..=x1 {
                for f in 0..self.column(x, z).len() {
                    let at = self.at((x, z, f));
                    let cut = carves.iter().any(|&(min, max)| {
                        at.x >= min.x && at.x < max.x && at.z >= min.z && at.z < max.z && at.y < max.y && at.y + CARVE_HEADROOM > min.y
                    });
                    changed |= self.blocked[z * self.size.0 + x][f] != cut;
                    self.blocked[z * self.size.0 + x][f] = cut;
                }
            }
        }
        if changed {
            self.islands.take();
        }
        changed
    }

    /// One can walk straight from one spot to another.
    fn straight(&self, a: Spot, b: Spot) -> bool {
        let (p, q) = (self.at(a), self.at(b));
        // Do not smooth a detour around an expensive area back through it.
        let cheap = self.cost(p).min(self.cost(q)) + 1e-4;
        let steps = ((p.distance(q) / self.cell) * 4.0).ceil().max(1.0) as usize;
        let mut s = a;
        for i in 1..=steps {
            let t = p.lerp(q, i as f32 / steps as f32);
            if self.cost(t) > cheap {
                return false;
            }
            let x = ((t.x - self.min.x) / self.cell) as i32;
            let z = ((t.z - self.min.z) / self.cell) as i32;
            let d = (x - s.0 as i32, z - s.1 as i32);
            if d == (0, 0) {
                continue;
            }
            match self.next(s, (d.0.clamp(-1, 1), d.1.clamp(-1, 1))) {
                Some(n) => s = n,
                None => return false,
            }
        }
        s == b
    }
}

/// Makes the grid of a level as it is now (also of objects spawned in this very frame).
pub fn bake(world: &mut World, spec: &NavSpec) -> Result<NavGrid, String> {
    if ![spec.cell, spec.radius, spec.height, spec.step, spec.slope].iter().all(|v| v.is_finite())
        || !spec.min.is_finite()
        || !spec.max.is_finite()
        || !(spec.max - spec.min).is_finite()
        || spec.cell < 0.05
        || spec.radius <= 0.0
        || spec.height <= spec.radius * 2.0
        || spec.step < 0.0
        || !(spec.max - spec.min).cmpgt(Vec3::ZERO).all()
    {
        return Err("nav: needs finite min < max, cell >= 0.05, radius > 0, height > 2 * radius and step >= 0".into());
    }
    let size = (((spec.max.x - spec.min.x) / spec.cell).ceil() as usize, ((spec.max.z - spec.min.z) / spec.cell).ceil() as usize);
    if size.0.saturating_mul(size.1) > MAX_CELLS {
        return Err(format!("nav: {} x {} cells are too many (at most {MAX_CELLS}); use larger cells or a smaller area", size.0, size.1));
    }
    if !world.physics.has_backend() {
        return Err("nav: there is no physics".into());
    }
    crate::physics::sync(world).map_err(|e| format!("nav: {e}"))?;
    let physics = &world.physics;
    let flat = spec.slope.clamp(0.0, 1.57).cos();
    // The capsule stands a step above the ground, so that the next stair is not an obstacle.
    let body = Shape::Capsule { radius: spec.radius, height: (spec.height - spec.step).max(spec.radius * 2.0) };
    let lift = spec.step + (spec.height - spec.step).max(spec.radius * 2.0) * 0.5 + 0.02;
    let mut columns = Vec::with_capacity(size.0 * size.1);
    for z in 0..size.1 {
        for x in 0..size.0 {
            let (px, pz) = (spec.min.x + (x as f32 + 0.5) * spec.cell, spec.min.z + (z as f32 + 0.5) * spec.cell);
            let mut floors = Vec::new();
            let mut y = spec.max.y;
            // Every surface from the top down; inside of something, a little further down.
            for _ in 0..256 {
                if y <= spec.min.y {
                    break;
                }
                let Some(hit) = physics.raycast_with(Vec3::new(px, y, pz), Vec3::NEG_Y, y - spec.min.y, &spec.query) else { break };
                if hit.distance <= 1e-4 {
                    y -= 0.1;
                    continue;
                }
                if hit.normal.y >= flat {
                    let at = hit.point + Vec3::Y * lift;
                    if physics.overlap(body, at, Quat::IDENTITY, &spec.query).is_empty() {
                        floors.push(hit.point.y);
                    }
                }
                y = hit.point.y - 0.01;
            }
            floors.reverse();
            columns.push(floors);
        }
    }
    Ok(NavGrid {
        min: spec.min,
        cell: spec.cell,
        step: spec.step,
        size,
        columns,
        blocked: Vec::new(),
        areas: Vec::new(),
        islands: Default::default(),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavMode {
    #[default]
    Grid,
    Mesh,
}

/// An object that walks.
#[derive(Clone, Debug)]
pub struct Agent {
    pub speed: f32,
    pub radius: f32,
    /// Arrived when this near (m).
    pub stop: f32,
    /// Turns the object along its way.
    pub turn: bool,
    /// 0..1: how much of the way this agent keeps when two of them meet. Higher values hold their
    /// line and react later; lower values give way (default 0.5).
    pub priority: f32,
    mode: NavMode,
    path: Vec<Vec3>,
    /// One entry per corner: how it is entered (walking or over a link).
    steps: Vec<Step>,
    next: usize,
    /// Planar velocity of the last step, what local avoidance reasons about.
    velocity: Vec3,
    target: Vec3,
    stuck: f32,
    /// Seconds without progress before the next search for another way (grows while none helps).
    patience: f32,
    /// The surface changed under it (a carve): plan again before the next move.
    replan: bool,
    arrived: bool,
}

impl Agent {
    pub fn arrived(&self) -> bool {
        self.arrived
    }

    /// The corners still ahead.
    pub fn ahead(&self) -> &[Vec3] {
        &self.path[self.next.min(self.path.len())..]
    }

    /// The steps still ahead: walking or over an authored link.
    pub fn steps(&self) -> &[Step] {
        &self.steps[self.next.min(self.steps.len())..]
    }
}

/// A dynamic obstacle: an object other agents steer around, or one that cuts the walkable surface.
#[derive(Clone, Copy, Debug, Default)]
pub struct Obstacle {
    /// Cut the navmesh (only the covered tiles) instead of only steering around it.
    pub carve: bool,
    /// Extra clearance around the object's bounds, for both carving and local avoidance (m).
    pub radius: f32,
}

/// Baked surfaces, agents, runtime links, painted areas and dynamic obstacles. Rebaking one
/// representation does not discard the other.
#[derive(Debug, Default)]
pub struct Nav {
    pub grid: NavGrid,
    mesh: Option<NavMesh>,
    mode: NavMode,
    agents: BTreeMap<ObjectId, Agent>,
    obstacles: BTreeMap<ObjectId, Obstacle>,
    /// The world bounds of the carving obstacles applied to the surfaces now.
    carves: Vec<(ObjectId, Vec3, Vec3)>,
    /// Runtime links (`nav.link`), by handle, used by both surfaces.
    links: Vec<(u32, NavLink)>,
    next_link: u32,
    /// Painted area prices by name; `nav.area` before `nav.mark` still applies.
    prices: BTreeMap<String, f32>,
    /// Link traversals since the script host last asked (`Nav::take_traversals`).
    traversals: Vec<Traversal>,
}

impl Nav {
    pub(crate) fn remove_object(&mut self, id: ObjectId) {
        self.agents.remove(&id);
        self.obstacles.remove(&id);
    }
    pub fn mode(&self) -> NavMode {
        self.mode
    }

    pub fn mesh(&self) -> Option<&NavMesh> {
        self.mesh.as_ref()
    }

    pub fn set_grid(&mut self, grid: NavGrid) {
        self.grid = grid;
        self.mode = NavMode::Grid;
        self.agents.retain(|_, a| a.mode != NavMode::Grid);
        let regions = self.carve_regions();
        self.grid.apply_carves(&regions, carve_span(&regions));
    }

    pub fn set_mesh(&mut self, mesh: NavMesh) {
        self.mesh = Some(mesh);
        self.mode = NavMode::Mesh;
        self.agents.retain(|_, a| a.mode != NavMode::Mesh);
        let regions = self.carve_regions();
        let span = carve_span(&regions);
        if let Some(mesh) = &mut self.mesh {
            for &(id, link) in &self.links {
                if let Err(e) = mesh.add_link(id, link) {
                    log::warn!("nav: a runtime link does not land on the new mesh: {e}");
                }
            }
            mesh.apply_carves(&regions, span);
        }
    }

    pub fn path(&self, from: Vec3, to: Vec3, mode: NavMode) -> Option<Vec<Vec3>> {
        match mode {
            NavMode::Grid if !self.links.is_empty() => self.grid.path_with_links(from, to, &self.links).map(|(p, _)| p),
            NavMode::Grid => self.grid.path(from, to),
            NavMode::Mesh => self.mesh.as_ref()?.path(from, to),
        }
    }

    pub fn nearest(&self, p: Vec3, reach: f32, mode: NavMode) -> Option<Vec3> {
        match mode {
            NavMode::Grid => self.grid.nearest(p, reach),
            NavMode::Mesh => self.mesh.as_ref()?.nearest(p, reach),
        }
    }

    fn route(&self, from: Vec3, to: Vec3, mode: NavMode) -> Option<(Vec<Vec3>, Vec<Step>)> {
        match mode {
            NavMode::Grid if !self.links.is_empty() => self.grid.path_with_links(from, to, &self.links),
            NavMode::Grid => self.grid.path(from, to).map(|path| {
                let steps = vec![Step::Walk; path.len()];
                (path, steps)
            }),
            NavMode::Mesh => Some(self.mesh.as_ref()?.route(from, to)?.into_iter().map(|w| (w.point, w.step)).unzip()),
        }
    }

    pub fn agent(&self, id: ObjectId) -> Option<&Agent> {
        self.agents.get(&id)
    }

    pub fn stop(&mut self, id: ObjectId) -> bool {
        self.agents.remove(&id).is_some()
    }

    /// Registers (or updates) a dynamic obstacle around an object. `carve` cuts the surface where the
    /// object stands; without it agents only steer around it. The object's bounds are re-read every
    /// step, so moving it moves the obstacle.
    pub fn obstacle(&mut self, id: ObjectId, obstacle: Obstacle) {
        self.obstacles.insert(id, obstacle);
    }

    /// Stops treating the object as an obstacle; a carved surface is restored.
    pub fn remove_obstacle(&mut self, id: ObjectId) -> bool {
        self.obstacles.remove(&id).is_some()
    }

    /// The obstacle registered on an object, if any.
    pub fn obstacle_of(&self, id: ObjectId) -> Option<&Obstacle> {
        self.obstacles.get(&id)
    }

    /// Adds a runtime link between two points and returns its handle. Both surfaces use it: the grid
    /// through its search, the mesh as an extra edge.
    pub fn add_link(&mut self, link: NavLink) -> Result<u32, String> {
        if self.links.len() >= MAX_RUNTIME_LINKS {
            return Err(format!("nav.link: at most {MAX_RUNTIME_LINKS} runtime links"));
        }
        let cost_ok = (0.01..=1000.0).contains(&link.cost);
        if !link.from.is_finite() || !link.to.is_finite() || link.from == link.to || !cost_ok {
            return Err("nav.link: endpoints must be distinct and finite, cost in [0.01, 1000]".into());
        }
        // A link joins two places on the baked surface; an anchor in the air (or outside the bake) would never be
        // reachable. The mesh surface has the same check in `NavMesh::add_link`.
        if self.mode == NavMode::Grid && (self.grid.nearest(link.from, 2.0).is_none() || self.grid.nearest(link.to, 2.0).is_none()) {
            return Err("nav.link: both endpoints must be on the baked surface".into());
        }
        let id = self.next_link.max(1);
        if let Some(mesh) = &mut self.mesh {
            mesh.add_link(id, link)?;
        }
        self.next_link = id + 1;
        self.links.push((id, link));
        Ok(id)
    }

    /// Removes a runtime link by handle; false when it was already gone.
    pub fn remove_link(&mut self, id: u32) -> bool {
        let before = self.links.len();
        self.links.retain(|&(handle, _)| handle != id);
        if self.links.len() == before {
            return false;
        }
        if let Some(mesh) = &mut self.mesh {
            mesh.remove_link(id);
        }
        true
    }

    /// The runtime links, by handle.
    pub fn links(&self) -> &[(u32, NavLink)] {
        &self.links
    }

    /// Paints a volume with an area name; the path search multiplies distance inside it by the price
    /// of the name (see [`Nav::price`]). Later volumes win where they overlap.
    pub fn mark(&mut self, name: &str, min: Vec3, max: Vec3) -> bool {
        if name.is_empty() || !min.is_finite() || !max.is_finite() || !min.cmple(max).all() {
            return false;
        }
        let cost = self.price_of(name);
        let area = NavArea { name: name.to_owned(), min, max, cost };
        self.grid.paint(area.clone());
        if let Some(mesh) = &mut self.mesh {
            mesh.paint(area);
        }
        true
    }

    /// Sets the distance multiplier of an area name (`1` is the default road). Returns true when a
    /// painted volume or a mesh area carries the name.
    pub fn price(&mut self, name: &str, cost: f32) -> bool {
        if name.is_empty() || !(0.01..=1000.0).contains(&cost) {
            return false;
        }
        self.prices.insert(name.to_owned(), cost);
        let in_grid = self.grid.price(name, cost);
        let in_mesh = self.mesh.as_mut().is_some_and(|m| m.price(name, cost));
        in_grid || in_mesh
    }

    fn price_of(&self, name: &str) -> f32 {
        self.prices.get(name).copied().unwrap_or(1.0)
    }

    /// The link traversals since the last call, oldest first.
    pub fn take_traversals(&mut self) -> Vec<Traversal> {
        std::mem::take(&mut self.traversals)
    }

    fn push_traversal(&mut self, agent: ObjectId, link: u32) {
        const MAX_PENDING: usize = 4_096; // a bounded queue: a game that never reads them cannot grow it without end
        if self.traversals.len() < MAX_PENDING {
            self.traversals.push(Traversal { agent, link });
        }
    }

    /// The carve volumes as AABBs, for the surfaces.
    fn carve_regions(&self) -> Vec<(Vec3, Vec3)> {
        self.carves.iter().map(|&(_, min, max)| (min, max)).collect()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Reads the carving obstacles off the scene and re-cuts the surfaces only when one moved.
fn refresh_carves(world: &mut World) {
    let wanted: Vec<(ObjectId, Vec3, Vec3)> = world
        .nav
        .obstacles
        .iter()
        .filter(|&(&id, o)| o.carve && world.scene.contains(id))
        .filter_map(|(&id, o)| {
            let bounds = world.scene.world_bounds(id);
            let pad = Vec3::splat(o.radius);
            let (min, max) = if bounds.is_empty() {
                let p = world.scene.world_position(id);
                (p - pad - Vec3::splat(0.5), p + pad + Vec3::splat(0.5))
            } else {
                (bounds.min - pad, bounds.max + pad)
            };
            (min.x < max.x && min.z < max.z && min.y < max.y).then_some((id, min, max))
        })
        .collect();
    if wanted == world.nav.carves {
        return;
    }
    let regions: Vec<(Vec3, Vec3)> = wanted.iter().map(|&(_, min, max)| (min, max)).collect();
    let span = union_span(carve_span(&regions), carve_span(&world.nav.carve_regions()));
    world.nav.carves = wanted;
    let grid_changed = world.nav.grid.apply_carves(&regions, span);
    let mesh_changed = world.nav.mesh.as_mut().is_some_and(|m| m.apply_carves(&regions, span));
    if grid_changed || mesh_changed {
        for agent in world.nav.agents.values_mut() {
            agent.replan = true;
        }
    }
}

/// The AABB that contains every carve volume; empty when there is none.
fn carve_span(regions: &[(Vec3, Vec3)]) -> (Vec3, Vec3) {
    regions.iter().fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), &(min, max)| (lo.min(min), hi.max(max)))
}

/// The AABB that contains both spans.
fn union_span(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> (Vec3, Vec3) {
    (a.0.min(b.0), a.1.max(b.1))
}

/// Sends an object to a point. False: there is no way (the object stays where it is).
pub fn go(world: &mut World, id: ObjectId, target: Vec3, speed: f32, radius: f32, stop: f32, turn: bool) -> bool {
    go_on(world, id, target, speed, radius, stop, turn, world.nav.mode(), 0.5)
}

/// Like [`go`], with the avoidance priority (0 gives way, 1 keeps its line) and an explicit surface.
#[allow(clippy::too_many_arguments)]
pub fn go_on(
    world: &mut World,
    id: ObjectId,
    target: Vec3,
    speed: f32,
    radius: f32,
    stop: f32,
    turn: bool,
    mode: NavMode,
    priority: f32,
) -> bool {
    let Some(obj) = world.scene.get(id) else { return false };
    if mode == NavMode::Mesh && (obj.body2d.is_some() || obj.body.as_ref().is_some_and(|b| b.kind != crate::BodyKind::Kinematic)) {
        return false;
    }
    let from = feet(world, id);
    match world.nav.route(from, target, mode) {
        Some((path, steps)) => {
            world.nav.agents.insert(
                id,
                Agent {
                    speed,
                    radius,
                    stop,
                    turn,
                    priority: priority.clamp(0.0, 1.0),
                    mode,
                    path,
                    steps,
                    next: 0,
                    velocity: Vec3::ZERO,
                    target,
                    stuck: 0.0,
                    patience: 1.0,
                    replan: false,
                    arrived: false,
                },
            );
            true
        }
        None => {
            world.nav.agents.remove(&id);
            false
        }
    }
}

/// Where an object touches the ground: the bottom of its body or mesh.
fn feet(world: &World, id: ObjectId) -> Vec3 {
    let p = world.scene.world_position(id);
    let b = world.scene.world_bounds(id);
    let Some(o) = world.scene.get(id) else { return p };
    let scale = world.scene.world_parts(id).0.y.abs();
    let half = match o.body.as_ref().map(|b| b.shape) {
        Some(Shape::Capsule { height, .. } | Shape::Cylinder { height, .. }) => Some(height * 0.5 * scale),
        Some(Shape::Sphere { radius }) => Some(radius * scale),
        Some(Shape::Box { size }) => Some(size.y * 0.5 * scale),
        _ => None,
    };
    let y = half.map(|h| p.y - h).unwrap_or(if b.is_empty() { p.y } else { b.min.y });
    Vec3::new(p.x, y, p.z)
}

/// Another body that local avoidance sees: an agent, or a dynamic obstacle that does not carve.
#[derive(Clone, Copy)]
struct Body {
    at: Vec3,
    vel: Vec3,
    radius: f32,
}

/// Time until two discs touch when both keep their velocity, if that happens within `horizon`.
fn hit_time(here: Vec3, vel: Vec3, body: Body, room: f32, horizon: f32) -> Option<f32> {
    let rel = Vec3::new(body.at.x - here.x, 0.0, body.at.z - here.z);
    let rv = Vec3::new(body.vel.x - vel.x, 0.0, body.vel.z - vel.z);
    let c = rel.length_squared() - room * room;
    let a = rv.length_squared();
    if a < 1e-8 {
        return (c < 0.0).then_some(0.0);
    }
    if c < 0.0 {
        // Already touching: only a velocity that separates them is safe.
        return (rel.dot(rv) <= 0.0).then_some(0.0);
    }
    let b = rel.dot(rv);
    if b >= 0.0 {
        return None;
    }
    let disc = b * b - a * c;
    if disc < 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()) / a;
    (0.0..=horizon).contains(&t).then_some(t)
}

/// ORCA-lite: tries a fixed fan of headings and speeds and keeps the one closest to the wanted
/// velocity that is collision free for `horizon` seconds. Deterministic: a fixed order, no clock,
/// no random numbers.
fn choose_velocity(preferred: Vec3, here: Vec3, agents: &[Body], horizon: f32) -> Vec3 {
    let speed = preferred.length();
    if speed < 1e-6 {
        return Vec3::ZERO;
    }
    let base = preferred / speed;
    let mut best: Option<(f32, Vec3)> = None;
    let mut fallback: Option<(f32, Vec3)> = None;
    for &fraction in &AVOID_SPEEDS {
        for &angle in &AVOID_ANGLES {
            let (sin, cos) = angle.sin_cos();
            let dir = Vec3::new(base.x * cos - base.z * sin, 0.0, base.x * sin + base.z * cos);
            let velocity = dir * (speed * fraction);
            let mut free = true;
            let mut nearest = f32::INFINITY;
            for &body in agents {
                let room = body.radius;
                if (body.at.y - here.y).abs() > AVOID_FLOOR {
                    continue;
                }
                if let Some(t) = hit_time(here, velocity, body, room, horizon) {
                    free = false;
                    nearest = nearest.min(t);
                }
            }
            if free {
                let score = (velocity - preferred).length();
                if best.is_none_or(|b| score < b.0) {
                    best = Some((score, velocity));
                }
            } else if fallback.is_none_or(|f| nearest > f.0) {
                fallback = Some((nearest, velocity));
            }
        }
    }
    best.or(fallback).map_or(Vec3::ZERO, |b| b.1)
}

/// Moves the agents by one fixed step.
pub fn update(world: &mut World, dt: f32) {
    if dt <= 0.0 {
        return;
    }
    world.nav.obstacles.retain(|id, _| world.scene.contains(*id));
    // Re-cut the tiles a moved carving obstacle covers before the agents look at their routes.
    refresh_carves(world);
    if world.nav.agents.is_empty() {
        return;
    }
    let mut agents = std::mem::take(&mut world.nav.agents);
    agents.retain(|id, _| world.scene.contains(*id));
    let places: Vec<(ObjectId, Vec3, f32)> = agents.iter().map(|(id, a)| (*id, feet(world, *id), a.radius)).collect();
    let velocities: Vec<Vec3> = agents.values().map(|a| a.velocity).collect();
    let near = Near::new(&places);
    let obstacles: Vec<(Vec3, f32)> = world
        .nav
        .obstacles
        .iter()
        .filter(|(_, o)| !o.carve)
        .filter_map(|(&id, o)| {
            if !world.scene.contains(id) {
                return None;
            }
            let b = world.scene.world_bounds(id);
            if b.is_empty() {
                let p = world.scene.world_position(id);
                return Some((p - Vec3::Y, o.radius.max(0.05)));
            }
            let c = (b.min + b.max) * 0.5;
            Some((Vec3::new(c.x, b.min.y, c.z), (b.max.x - b.min.x).max(b.max.z - b.min.z) * 0.5 + o.radius))
        })
        .collect();
    for (i, (id, a)) in agents.iter_mut().enumerate() {
        let here = places[i].1;
        if a.replan {
            a.replan = false;
            match world.nav.route(here, a.target, a.mode) {
                Some((path, steps)) => {
                    a.path = path;
                    a.steps = steps;
                }
                None => {
                    a.path.clear();
                    a.steps.clear();
                }
            }
            a.next = 0;
        }
        while let Some(corner) = a.path.get(a.next) {
            let last = a.next + 1 == a.path.len();
            let d = Vec3::new(corner.x - here.x, 0.0, corner.z - here.z).length();
            let step = a.steps.get(a.next).copied().unwrap_or(Step::Walk);
            let next_step = a.steps.get(a.next + 1).copied().unwrap_or(Step::Walk);
            let exact = step.is_link() || next_step.is_link();
            if (exact && corner.distance(here) > 0.002)
                || (!exact && d > if last { a.stop.max(a.speed * dt) } else { (a.speed * dt).max(0.15) })
            {
                break;
            }
            if let Step::Link(Some(link)) = step {
                world.nav.push_traversal(*id, link);
            }
            a.next += 1;
        }
        let Some(corner) = a.path.get(a.next) else {
            a.arrived = true;
            continue;
        };
        a.arrived = false;
        let step = a.steps.get(a.next).copied().unwrap_or(Step::Walk);
        if step.is_link() {
            let moved = (*corner - here).clamp_length_max(a.speed * dt);
            world.scene.translate_world(*id, moved);
            a.velocity = Vec3::new(moved.x, 0.0, moved.z) / dt;
            a.stuck = 0.0;
            continue;
        }
        let to = Vec3::new(corner.x - here.x, 0.0, corner.z - here.z);
        let entering_link = a.steps.get(a.next + 1).is_some_and(|s| s.is_link());
        if entering_link && to.length_squared() < 0.000004 {
            // A heightfield clearance test or an authored anchor has already admitted this traversal.
            let moved = (*corner - here).clamp_length_max(a.speed * dt);
            world.scene.translate_world(*id, moved);
            a.velocity = Vec3::new(moved.x, 0.0, moved.z) / dt;
            continue;
        }
        // Local avoidance: the agents near this one and the dynamic obstacles that do not carve.
        let mut bodies: Vec<Body> = Vec::new();
        for j in near.around(here) {
            if j == i {
                continue;
            }
            let (_, p, r) = places[j];
            bodies.push(Body { at: p, vel: velocities[j], radius: a.radius + r });
        }
        for &(at, radius) in &obstacles {
            bodies.push(Body { at, vel: Vec3::ZERO, radius: a.radius + radius });
        }
        let horizon = AVOID_HORIZON * (1.0 - 0.5 * a.priority);
        let wish = if entering_link {
            to.clamp_length_max(a.speed * dt)
        } else {
            choose_velocity(to.normalize_or_zero() * a.speed, here, &bodies, horizon) * dt
        };
        let has_body = world.scene.get(*id).is_some_and(|o| o.body.is_some());
        let moved = if has_body {
            let (rot, pos) = (world.scene.rigid_rotation(*id), world.scene.world_position(*id));
            // Down a little too: the controller snaps to the ground.
            let m = world.physics.move_character(*id, pos, rot, wish + Vec3::Y * -0.1, dt);
            m.map_or(wish, |m| m.translation)
        } else {
            // Without a body the height comes from the path.
            let flat = to.length().max(1e-4);
            wish + Vec3::Y * (corner.y - here.y) * (wish.length() / flat).min(1.0)
        };
        world.scene.translate_world(*id, moved);
        a.velocity = Vec3::new(moved.x, 0.0, moved.z) / dt;
        if a.turn && wish.length_squared() > 1e-8 {
            // The way is in world space; the rotation of an object is in its parent's.
            let look = Quat::from_rotation_arc(Vec3::NEG_Z, wish.normalize());
            let parent = world.scene.get(*id).and_then(|o| o.parent()).map_or(Quat::IDENTITY, |p| world.scene.rigid_rotation(p));
            let local = (parent.inverse() * look).normalize();
            if let Some(o) = world.scene.get_mut(*id) {
                let k = (10.0 * dt).min(1.0);
                o.transform.rotation = o.transform.rotation.slerp(local, k).normalize();
            }
        }
        // Not getting anywhere: look for another way, less and less often while none helps (1, 2, 4, 8 s).
        if moved.length() < wish.length() * 0.2 {
            a.stuck += dt;
        } else {
            a.stuck = 0.0;
            a.patience = 1.0;
        }
        if a.stuck > a.patience {
            a.stuck = 0.0;
            a.patience = (a.patience * 2.0).min(8.0);
            if let Some((path, steps)) = world.nav.route(here, a.target, a.mode) {
                a.path = path;
                a.steps = steps;
                a.next = 0;
            }
        }
    }
    world.nav.agents = agents;
}

/// Agents near each other, found through a grid of buckets (not every agent against every other one).
struct Near {
    size: f32,
    buckets: HashMap<(i32, i32), Vec<usize>>,
}

impl Near {
    fn new(places: &[(ObjectId, Vec3, f32)]) -> Self {
        // A bucket is as wide as the largest pair of radii: every pair that touches is in neighbouring buckets.
        let size = places.iter().map(|p| p.2).fold(0.0f32, f32::max).max(0.05) * 2.0;
        let mut buckets: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (i, (_, p, _)) in places.iter().enumerate() {
            buckets.entry(Self::key(size, *p)).or_default().push(i);
        }
        Self { size, buckets }
    }

    fn key(size: f32, p: Vec3) -> (i32, i32) {
        ((p.x / size).floor() as i32, (p.z / size).floor() as i32)
    }

    /// Indices of the agents in the 3 x 3 buckets around `p`, in order.
    fn around(&self, p: Vec3) -> Vec<usize> {
        let (x, z) = Self::key(self.size, p);
        let mut out: Vec<usize> = (-1..=1)
            .flat_map(|dz: i32| (-1..=1).map(move |dx: i32| (x.saturating_add(dx), z.saturating_add(dz))))
            .filter_map(|k| self.buckets.get(&k))
            .flatten()
            .copied()
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid from a drawing: `#` is a wall, a digit a height (in half meters).
    fn grid(rows: &[&str]) -> NavGrid {
        let columns = rows
            .iter()
            .flat_map(|r| r.chars())
            .map(|c| if c == '#' { vec![] } else { vec![c.to_digit(10).unwrap_or(0) as f32 * 0.5] })
            .collect();
        NavGrid {
            min: Vec3::ZERO,
            cell: 1.0,
            step: 0.5,
            size: (rows[0].len(), rows.len()),
            columns,
            blocked: Vec::new(),
            areas: Vec::new(),
            islands: Default::default(),
        }
    }

    fn p(x: f32, z: f32) -> Vec3 {
        Vec3::new(x, 0.0, z)
    }

    #[test]
    fn around_a_wall_and_straight_where_possible() {
        let g = grid(&["......", "####..", "......"]);
        let path = g.path(p(0.5, 0.5), p(0.5, 2.5)).unwrap();
        assert!(path.iter().any(|c| c.x > 4.0), "around the end of the wall: {path:?}");
        assert_eq!(*path.last().unwrap(), p(0.5, 2.5));
        assert_eq!(grid(&["......", "......"]).path(p(0.5, 0.5), p(5.2, 1.4)).unwrap(), [p(5.2, 1.4)], "one straight line");
        assert_eq!(grid(&["..#..", "..#.."]).path(p(0.5, 0.5), p(4.5, 0.5)), None);
        assert_eq!(NavGrid::default().path(p(0.0, 0.0), p(1.0, 0.0)), None);
    }

    #[test]
    fn steps_yes_cliffs_no_corners_not_cut() {
        assert!(grid(&["0123"]).path(p(0.5, 0.5), Vec3::new(3.5, 1.5, 0.5)).is_some());
        assert!(grid(&["0033"]).path(p(0.5, 0.5), Vec3::new(3.5, 1.5, 0.5)).is_none());
        let g = grid(&[".#", ".."]);
        assert!(g.next((0, 0, 0), (1, 1)).is_none() && g.next((0, 1, 0), (1, 0)).is_some());
        assert_eq!(g.nearest(p(1.6, 0.2), 2.0).map(|n| n.z > 0.0), Some(true));
        assert_eq!(g.nearest(p(90.0, 90.0), 2.0), None);
    }

    #[test]
    fn agents_walk_around_each_other_and_arrive() {
        let mut w = World::new();
        w.nav.grid = grid(&["..........", "..........", ".........."]);
        let a = w.spawn_empty();
        let b = w.spawn_empty();
        w.scene[a].transform.position = p(0.5, 1.5);
        w.scene[b].transform.position = p(9.5, 1.5);
        assert!(go(&mut w, a, p(9.5, 1.5), 2.0, 0.4, 0.1, true) && go(&mut w, b, p(0.5, 1.5), 2.0, 0.4, 0.1, true));
        let mut nearest = f32::MAX;
        for _ in 0..600 {
            update(&mut w, 1.0 / 60.0);
            nearest = nearest.min(w.scene.world_position(a).distance(w.scene.world_position(b)));
        }
        assert!(w.nav.agent(a).unwrap().arrived() && w.nav.agent(b).unwrap().arrived());
        assert!(w.scene.world_position(a).distance(p(9.5, 1.5)) < 0.3);
        assert!(nearest > 0.3, "they passed each other, {nearest}");
        assert!(!go(&mut w, a, p(50.0, 50.0), 2.0, 0.4, 0.1, true) && w.nav.agent(a).is_none());
        w.destroy_object(b);
        update(&mut w, 0.1);
        assert!(w.nav.agent(b).is_none());
    }

    #[test]
    fn an_unreachable_target_is_refused_without_searching_the_level() {
        // 400 x 400 places split by a wall: every search from the left to the right half would visit 80,000 places.
        let row = format!("{}#{}", ".".repeat(200), ".".repeat(199));
        let rows: Vec<&str> = (0..400).map(|_| row.as_str()).collect();
        let g = grid(&rows);
        assert!(g.path(p(0.5, 0.5), p(399.5, 399.5)).is_none());
        let t = std::time::Instant::now();
        for i in 0..200 {
            assert!(g.path(p(0.5, i as f32 + 0.5), p(399.5, 399.5)).is_none());
        }
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "200 refusals took {:?}", t.elapsed());
        // A one-way diagonal does not split an island.
        let corner = grid(&[".#", ".."]);
        assert!(corner.path(p(1.5, 1.5), p(0.5, 0.5)).is_some() && corner.path(p(0.5, 0.5), p(1.5, 1.5)).is_some());
    }

    #[test]
    fn a_walker_with_a_turned_parent_faces_where_it_goes() {
        let mut w = World::new();
        w.nav.grid = grid(&["..........", ".........."]);
        let parent = w.spawn_empty();
        w.scene[parent].transform.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let a = w.spawn_empty();
        w.scene.set_parent(a, Some(parent)).unwrap();
        let at = w.scene.world_position(a);
        w.scene.translate_world(a, p(0.5, 0.5) - at);
        assert!(go(&mut w, a, p(9.5, 0.5), 2.0, 0.3, 0.1, true));
        for _ in 0..60 {
            update(&mut w, 1.0 / 60.0);
        }
        // Forward (-Z of the object) in the world is +X, the way it walks.
        let forward = w.scene.world_parts(a).1 * Vec3::NEG_Z;
        assert!(forward.x > 0.95, "{forward}");
    }

    #[test]
    fn crossing_agents_keep_their_distance_and_arrive() {
        let mut w = World::new();
        w.nav.grid = grid(&[".........", ".........", ".........", ".........", ".........", ".........", "........."]);
        let a = w.spawn_empty();
        let b = w.spawn_empty();
        w.scene[a].transform.position = p(0.5, 3.5);
        w.scene[b].transform.position = p(4.5, 0.5);
        assert!(go(&mut w, a, p(8.5, 3.5), 2.0, 0.4, 0.1, true) && go(&mut w, b, p(4.5, 6.5), 2.0, 0.4, 0.1, true));
        let mut nearest = f32::MAX;
        for _ in 0..600 {
            update(&mut w, 1.0 / 60.0);
            nearest = nearest.min(w.scene.world_position(a).distance(w.scene.world_position(b)));
        }
        assert!(w.nav.agent(a).unwrap().arrived() && w.nav.agent(b).unwrap().arrived());
        assert!(nearest > 0.7, "the discs overlapped: {nearest}");
    }

    #[test]
    fn a_carved_place_is_cut_and_restored() {
        let mut g = grid(&[".......", ".......", "......."]);
        let span = (Vec3::new(2.0, -2.0, -1.0), Vec3::new(5.0, 2.0, 3.0));
        // x = 3, z = 0 and 1: the straight walk along z = 0.5 has to go around it.
        assert!(g.apply_carves(&[(Vec3::new(3.0, -1.0, 0.0), Vec3::new(4.0, 1.0, 2.0))], span));
        assert_eq!(g.len(), 21 - 2);
        let path = g.path(p(0.5, 0.5), p(6.5, 0.5)).unwrap();
        assert!(path.iter().all(|c| !(c.x > 2.5 && c.x < 3.5 && c.z < 2.0)), "the path still crosses the carve: {path:?}");
        assert!(g.apply_carves(&[], span));
        assert_eq!(g.len(), 21);
        assert_eq!(g.path(p(0.5, 0.5), p(6.5, 0.5)).unwrap(), [p(6.5, 0.5)]);
        assert!(!g.apply_carves(&[], span), "nothing left to restore");
    }

    #[test]
    fn a_runtime_link_joins_two_islands_and_reports_the_traversal() {
        let mut w = World::new();
        w.nav.grid = grid(&["....#....."]);
        assert!(w.nav.grid.path(p(0.5, 0.5), p(6.5, 0.5)).is_none());
        let link = w.nav.add_link(NavLink { from: p(3.5, 0.5), to: p(5.5, 0.5), bidirectional: true, cost: 1.0 }).unwrap();
        let a = w.spawn_empty();
        w.scene[a].transform.position = p(0.5, 0.5);
        assert!(go(&mut w, a, p(6.5, 0.5), 2.0, 0.3, 0.1, true));
        assert!(w.nav.agent(a).unwrap().steps().contains(&Step::Link(Some(link))));
        for _ in 0..200 {
            update(&mut w, 1.0 / 60.0);
        }
        let events = w.nav.take_traversals();
        assert!(events.iter().any(|e| e.agent == a && e.link == link), "{events:?}");
        assert!(w.nav.agent(a).unwrap().arrived());
        assert!(w.scene.world_position(a).distance(p(6.5, 0.5)) < 0.2);
        assert!(w.nav.remove_link(link));
        assert!(w.nav.grid.path_with_links(p(0.5, 0.5), p(6.5, 0.5), &[]).is_none());
    }

    #[test]
    fn a_painted_area_changes_the_route_and_its_price() {
        let mut g = grid(&[".......", ".......", "......."]);
        assert_eq!(g.path(p(0.5, 1.5), p(6.5, 1.5)).unwrap(), [p(6.5, 1.5)]);
        g.paint(NavArea { name: "mud".into(), min: Vec3::new(1.0, 0.0, 1.0), max: Vec3::new(6.0, 1.0, 2.0), cost: 50.0 });
        let path = g.path(p(0.5, 1.5), p(6.5, 1.5)).unwrap();
        assert!(path.iter().any(|c| c.z < 1.0 || c.z >= 2.0), "the path stayed in the mud: {path:?}");
        assert_eq!(g.cost(Vec3::new(2.5, 0.0, 1.5)), 50.0);
        assert!(g.price("mud", 0.5));
        assert_eq!(g.cost(Vec3::new(2.5, 0.0, 1.5)), 0.5);
        assert!(!g.price("lava", 2.0));
    }

    #[test]
    fn marks_and_prices_apply_to_the_grid_surface() {
        let mut w = World::new();
        w.nav.grid = grid(&[".....", ".....", "....."]);
        assert!(w.nav.mark("mud", Vec3::new(1.0, -1.0, 0.0), Vec3::new(4.0, 1.0, 3.0)));
        assert_eq!(w.nav.grid.cost(p(2.5, 0.5)), 1.0);
        assert!(w.nav.price("mud", 20.0));
        assert_eq!(w.nav.grid.cost(p(2.5, 0.5)), 20.0);
        assert!(!w.nav.price("lava", 2.0));
    }
}
