//! Navigation: layered grids, polygon meshes and agents that follow routes on either surface.
//!
//! The grid has several floors: every column keeps all heights an agent can stand at. It is made by casting rays and
//! testing the agent's capsule, so it needs a physics backend and bodies; bake it again when the level changes.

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
    /// The connected part ("island") of every place, same shape as `columns`; made on the first path search. A target on
    /// another island is refused at once instead of searching the whole island of the start.
    islands: std::sync::OnceLock<Vec<Vec<u32>>>,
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

impl NavGrid {
    /// Number of places to stand.
    pub fn len(&self) -> usize {
        self.columns.iter().map(Vec::len).sum()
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

    /// The neighbour in a direction, if one can walk there.
    fn next(&self, s: Spot, d: (i32, i32)) -> Option<Spot> {
        let x = s.0.checked_add_signed(d.0 as isize).filter(|x| *x < self.size.0)?;
        let z = s.1.checked_add_signed(d.1 as isize).filter(|z| *z < self.size.1)?;
        let y = self.column(s.0, s.1)[s.2];
        let floor = self.column(x, z).iter().position(|h| (h - y).abs() <= self.step)?;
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
        let mut cost: HashMap<Spot, f32> = HashMap::from([(a, 0.0)]);
        let mut came: HashMap<Spot, Spot> = HashMap::new();
        let mut open = BinaryHeap::from([Open(0.0, a)]);
        let mut closed = std::collections::HashSet::new();
        while let Some(Open(_, s)) = open.pop() {
            if s == b {
                break;
            }
            if !closed.insert(s) {
                continue;
            }
            for d in AROUND {
                let Some(n) = self.next(s, d) else { continue };
                let c = cost[&s] + self.at(s).distance(self.at(n));
                if cost.get(&n).is_none_or(|old| c < *old) {
                    cost.insert(n, c);
                    came.insert(n, s);
                    open.push(Open(c + self.at(n).distance(goal), n));
                }
            }
        }
        if a != b && !came.contains_key(&b) {
            return None;
        }
        let mut spots = vec![b];
        while let Some(p) = came.get(spots.last().expect("not empty")) {
            if spots.last() == Some(&a) {
                break;
            }
            spots.push(*p);
        }
        spots.reverse();
        // Corners only: keep a spot when the next one cannot be seen from the last kept one.
        let mut out = Vec::new();
        let mut last = 0;
        for i in 1..spots.len() {
            if i + 1 == spots.len() || !self.straight(spots[last], spots[i + 1]) {
                out.push(self.at(spots[i]));
                last = i;
            }
        }
        // The very point, if it lies in the last cell.
        if (to.x - goal.x).abs().max((to.z - goal.z).abs()) <= self.cell * 0.5 {
            out.pop();
            out.push(Vec3::new(to.x, goal.y, to.z));
        }
        Some(out)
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

    /// One can walk straight from one spot to another.
    fn straight(&self, a: Spot, b: Spot) -> bool {
        let (p, q) = (self.at(a), self.at(b));
        let steps = ((p.distance(q) / self.cell) * 4.0).ceil().max(1.0) as usize;
        let mut s = a;
        for i in 1..=steps {
            let t = p.lerp(q, i as f32 / steps as f32);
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
    Ok(NavGrid { min: spec.min, cell: spec.cell, step: spec.step, size, columns, islands: Default::default() })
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
    mode: NavMode,
    path: Vec<Vec3>,
    /// Empty on a grid. A true entry denotes a separately traversed 3D connection.
    links: Vec<bool>,
    next: usize,
    target: Vec3,
    stuck: f32,
    /// Seconds without progress before the next search for another way (grows while none helps).
    patience: f32,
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
}

/// Baked surfaces and agents. Rebaking one representation does not discard the other.
#[derive(Debug, Default)]
pub struct Nav {
    pub grid: NavGrid,
    mesh: Option<NavMesh>,
    mode: NavMode,
    agents: BTreeMap<ObjectId, Agent>,
}

impl Nav {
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
    }

    pub fn set_mesh(&mut self, mesh: NavMesh) {
        self.mesh = Some(mesh);
        self.mode = NavMode::Mesh;
        self.agents.retain(|_, a| a.mode != NavMode::Mesh);
    }

    pub fn path(&self, from: Vec3, to: Vec3, mode: NavMode) -> Option<Vec<Vec3>> {
        match mode {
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

    fn route(&self, from: Vec3, to: Vec3, mode: NavMode) -> Option<(Vec<Vec3>, Vec<bool>)> {
        match mode {
            NavMode::Grid => self.grid.path(from, to).map(|p| (p, Vec::new())),
            NavMode::Mesh => Some(self.mesh.as_ref()?.route(from, to)?.into_iter().map(|w| (w.point, w.link)).unzip()),
        }
    }

    pub fn agent(&self, id: ObjectId) -> Option<&Agent> {
        self.agents.get(&id)
    }

    pub fn stop(&mut self, id: ObjectId) -> bool {
        self.agents.remove(&id).is_some()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Sends an object to a point. False: there is no way (the object stays where it is).
pub fn go(world: &mut World, id: ObjectId, target: Vec3, speed: f32, radius: f32, stop: f32, turn: bool) -> bool {
    go_on(world, id, target, speed, radius, stop, turn, world.nav.mode())
}

#[allow(clippy::too_many_arguments)]
pub fn go_on(world: &mut World, id: ObjectId, target: Vec3, speed: f32, radius: f32, stop: f32, turn: bool, mode: NavMode) -> bool {
    let Some(obj) = world.scene.get(id) else { return false };
    if mode == NavMode::Mesh && (obj.body2d.is_some() || obj.body.as_ref().is_some_and(|b| b.kind != crate::BodyKind::Kinematic)) {
        return false;
    }
    let from = feet(world, id);
    match world.nav.route(from, target, mode) {
        Some((path, links)) => {
            world.nav.agents.insert(
                id,
                Agent { speed, radius, stop, turn, mode, path, links, next: 0, target, stuck: 0.0, patience: 1.0, arrived: false },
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

/// Moves the agents by one fixed step.
pub fn update(world: &mut World, dt: f32) {
    if world.nav.agents.is_empty() || dt <= 0.0 {
        return;
    }
    let mut agents = std::mem::take(&mut world.nav.agents);
    agents.retain(|id, _| world.scene.contains(*id));
    let places: Vec<(ObjectId, Vec3, f32)> = agents.iter().map(|(id, a)| (*id, feet(world, *id), a.radius)).collect();
    let near = Near::new(&places);
    for (i, (id, a)) in agents.iter_mut().enumerate() {
        let here = places[i].1;
        while let Some(corner) = a.path.get(a.next) {
            let last = a.next + 1 == a.path.len();
            let d = Vec3::new(corner.x - here.x, 0.0, corner.z - here.z).length();
            let exact = a.links.get(a.next).copied().unwrap_or(false) || a.links.get(a.next + 1).copied().unwrap_or(false);
            if (exact && corner.distance(here) > 0.002)
                || (!exact && d > if last { a.stop.max(a.speed * dt) } else { (a.speed * dt).max(0.15) })
            {
                break;
            }
            a.next += 1;
        }
        let Some(corner) = a.path.get(a.next) else {
            a.arrived = true;
            continue;
        };
        a.arrived = false;
        if a.links.get(a.next).copied().unwrap_or(false) {
            world.scene.translate_world(*id, (*corner - here).clamp_length_max(a.speed * dt));
            a.stuck = 0.0;
            continue;
        }
        let to = Vec3::new(corner.x - here.x, 0.0, corner.z - here.z);
        let mut dir = to.normalize_or_zero();
        // Away from other agents that are too near.
        for (other, p, r) in near.around(here).into_iter().map(|j| &places[j]) {
            let off = Vec3::new(here.x - p.x, 0.0, here.z - p.z);
            let (d, room) = (off.length(), a.radius + r);
            if other != id && d < room && (here.y - p.y).abs() < 2.0 {
                // Exactly on top of each other: the order of the objects decides.
                let push = if d > 1e-3 {
                    off / d
                } else if *id < *other {
                    Vec3::X
                } else {
                    Vec3::NEG_X
                };
                dir += (push + Vec3::new(-push.z, 0.0, push.x) * 0.5) * (1.0 - d / room) * 1.5;
            }
        }
        let entering_link = a.links.get(a.next + 1).copied().unwrap_or(false);
        let wish = if entering_link { to.clamp_length_max(a.speed * dt) } else { dir.clamp_length_max(1.0) * a.speed * dt };
        if entering_link && to.length_squared() < 0.000004 {
            // A heightfield clearance test or an authored anchor has already admitted this traversal.
            world.scene.translate_world(*id, (*corner - here).clamp_length_max(a.speed * dt));
            continue;
        }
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
            if let Some((path, links)) = world.nav.route(here, a.target, a.mode) {
                a.path = path;
                a.links = links;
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
        NavGrid { min: Vec3::ZERO, cell: 1.0, step: 0.5, size: (rows[0].len(), rows.len()), columns, islands: Default::default() }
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
        w.scene.destroy(b);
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
}
