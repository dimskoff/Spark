//! Polygon navigation over a layered walkable-height bake. Only cleared cell edges become portals;
//! coplanar cells of the same area merge into convex rectangles. A route searches the polygon graph,
//! then pulls a string through the chosen portals. Steps and authored links break the planar corridor.

use std::collections::{BTreeMap, BinaryHeap};

use glam::{Quat, Vec3};

use super::{NavGrid, NavSpec, Spot, bake};
use crate::{Shape, World};

/// Paint the walkable samples in this world-space volume. Later volumes win overlaps.
#[derive(Clone, Debug)]
pub struct NavArea {
    pub min: Vec3,
    pub max: Vec3,
    pub name: String,
    /// Distance multiplier in this area. 1 is the default, greater values discourage travel.
    pub cost: f32,
}

/// An authored traversal across a gap, between floors, or through a special connection.
#[derive(Clone, Copy, Debug)]
pub struct NavLink {
    pub from: Vec3,
    pub to: Vec3,
    pub bidirectional: bool,
    pub cost: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct NavPolygon {
    pub min: Vec3,
    pub max: Vec3,
    /// 0 is the default; other indices refer to the paint volumes in bake order, starting at 1.
    pub area: usize,
}

impl NavPolygon {
    pub fn vertices(self) -> [Vec3; 4] {
        [self.min, Vec3::new(self.max.x, self.min.y, self.min.z), self.max, Vec3::new(self.min.x, self.min.y, self.max.z)]
    }

    fn project(self, p: Vec3) -> Vec3 {
        p.clamp(self.min, self.max)
    }

    fn center(self) -> Vec3 {
        self.min * 0.5 + self.max * 0.5
    }
}

#[derive(Clone, Copy, Debug)]
struct Edge {
    to: usize,
    portal: [Vec3; 2], // left then right, looking in the direction of travel
    exit: Vec3,        // used when crossing to another elevation or taking a link
    link: Option<f32>,
}

impl Edge {
    fn entry(self) -> Vec3 {
        self.portal[0] * 0.5 + self.portal[1] * 0.5
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Waypoint {
    pub(super) point: Vec3,
    /// Travel this segment in 3D without a ground snap (authored link).
    pub(super) link: bool,
}

#[derive(Debug)]
pub struct NavMesh {
    polygons: Vec<NavPolygon>,
    edges: Vec<Vec<Edge>>,
    areas: Vec<(String, f32)>,
    index: Vec<Region>,
    order: Vec<usize>,
}

/// A small BVH for repeated endpoint projection, without allocating a search buffer per query.
#[derive(Debug)]
struct Region {
    bounds: NavPolygon,
    indices: std::ops::Range<usize>,
    children: Option<[usize; 2]>,
}

fn index_regions(polys: &[NavPolygon], order: &mut [usize], index: &mut Vec<Region>, start: usize) -> usize {
    let id = index.len();
    let mut bounds = polys[order[0]];
    for &p in &order[1..] {
        bounds.min = bounds.min.min(polys[p].min);
        bounds.max = bounds.max.max(polys[p].max);
    }
    let indices = start..start + order.len();
    index.push(Region { bounds, indices, children: None });
    if order.len() > 8 {
        let size = bounds.max - bounds.min;
        let axis = if size.x >= size.y && size.x >= size.z {
            0
        } else if size.y >= size.z {
            1
        } else {
            2
        };
        let mid = order.len() / 2;
        order.select_nth_unstable_by(mid, |&a, &b| polys[a].center()[axis].total_cmp(&polys[b].center()[axis]).then(a.cmp(&b)));
        let (left, right) = order.split_at_mut(mid);
        let l = index_regions(polys, left, index, start);
        let r = index_regions(polys, right, index, start + mid);
        index[id].children = Some([l, r]);
    }
    id
}

pub fn bake_mesh(world: &mut World, spec: &NavSpec, areas: &[NavArea], links: &[NavLink]) -> Result<NavMesh, String> {
    const MAX_PAINT: usize = 128;
    const MAX_LINKS: usize = 4_096;
    if areas.len() > MAX_PAINT || links.len() > MAX_LINKS {
        return Err(format!("nav.bake_mesh: at most {MAX_PAINT} areas and {MAX_LINKS} links"));
    }
    let cost_ok = |c: f32| (0.01..=1000.0).contains(&c);
    if areas.iter().any(|a| !a.min.is_finite() || !a.max.is_finite() || !a.min.cmple(a.max).all() || a.name.is_empty() || !cost_ok(a.cost))
    {
        return Err("nav.bake_mesh: areas need a name, finite min <= max and cost in [0.01, 1000]".into());
    }
    if links.iter().any(|l| !l.from.is_finite() || !l.to.is_finite() || l.from == l.to || !cost_ok(l.cost)) {
        return Err("nav.bake_mesh: links need distinct finite endpoints and cost in [0.01, 1000]".into());
    }
    let grid = bake(world, spec)?;
    // Keep the agent above the higher of the two treads while testing the shared edge. This rules
    // out thin walls/low ceilings that happen to fall entirely between the sample centers.
    let height = (spec.height - spec.step).max(spec.radius * 2.0);
    let shape = Shape::Capsule { radius: spec.radius, height };
    NavMesh::from_grid(&grid, areas, links, |a, b| {
        let from = a.with_y(a.y.max(b.y) + height * 0.5 + 0.022);
        let delta = b.with_y(from.y) - from;
        world.physics.sweep(shape, from, Quat::IDENTITY, delta, delta.length(), &spec.query).is_none()
    })
}

impl NavMesh {
    fn from_grid(grid: &NavGrid, areas: &[NavArea], links: &[NavLink], clear: impl Fn(Vec3, Vec3) -> bool) -> Result<Self, String> {
        const MAX_SAMPLES: usize = 1_000_000;
        const NONE: usize = usize::MAX;
        let count = grid.len();
        if count > MAX_SAMPLES {
            return Err(format!("nav.bake_mesh: too many walkable samples ({count}, limit {MAX_SAMPLES})"));
        }
        let (width, depth) = grid.size;
        let mut starts = Vec::with_capacity(grid.columns.len() + 1);
        let mut samples = Vec::with_capacity(count);
        for (column, floors) in grid.columns.iter().enumerate() {
            starts.push(samples.len());
            for f in 0..floors.len() {
                let s = (column % width, column / width, f);
                let p = grid.at(s);
                let area = areas.iter().rposition(|a| p.cmpge(a.min).all() && p.cmple(a.max).all()).map_or(0, |a| a + 1);
                samples.push((s, p, area));
            }
        }
        let sample_id = |(x, z, f): Spot| starts[z * width + x] + f;
        // A layer has at most one portal in a cardinal direction. Consider the closest adjacent
        // floor first and do not bridge to another deck simply because a wall blocks that floor.
        let mut edges = vec![[NONE; 2]; count];
        for (i, &((x, z, _), at, _)) in samples.iter().enumerate() {
            for (axis, nx, nz) in [(0, x + 1, z), (1, x, z + 1)] {
                if nx >= width || nz >= depth {
                    continue;
                }
                let floors = grid.column(nx, nz);
                let f = floors.partition_point(|&y| y < at.y);
                if let Some((f, _)) = [f, f.wrapping_sub(1)]
                    .into_iter()
                    .filter_map(|f| Some((f, (floors.get(f)? - at.y).abs())))
                    .filter(|&(_, dy)| dy <= grid.step)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                {
                    let j = sample_id((nx, nz, f));
                    if clear(at, samples[j].1) {
                        edges[i][axis] = j;
                    }
                }
            }
        }

        let mut polygons = Vec::new();
        let mut owner = vec![NONE; count];
        for (i, &(s, at, area)) in samples.iter().enumerate() {
            if owner[i] != NONE {
                continue;
            }
            let mut row = vec![i];
            let fits =
                |j: usize, owner: &[usize]| j != NONE && owner[j] == NONE && samples[j].2 == area && (samples[j].1.y - at.y).abs() < 1e-4;
            while let Some(&j) = row.last() {
                let next = edges[j][0];
                if !fits(next, &owner) {
                    break;
                }
                row.push(next);
            }
            let (cols, mut rows) = (row.len(), 0);
            let mut below = Vec::with_capacity(cols);
            loop {
                rows += 1;
                for &j in &row {
                    owner[j] = polygons.len();
                }
                below.clear();
                for &j in &row {
                    let k = edges[j][1];
                    if !fits(k, &owner) || below.last().is_some_and(|&l: &usize| edges[l][0] != k) {
                        break;
                    }
                    below.push(k);
                }
                if below.len() != cols {
                    break;
                }
                std::mem::swap(&mut row, &mut below);
            }
            let at_edge = |x, z| Vec3::new(grid.min.x + x as f32 * grid.cell, at.y, grid.min.z + z as f32 * grid.cell);
            polygons.push(NavPolygon { min: at_edge(s.0, s.1), max: at_edge(s.0 + cols, s.1 + rows), area });
        }

        let mut portals: BTreeMap<(usize, usize, usize), Vec<usize>> = BTreeMap::new();
        for (i, &(s, _, _)) in samples.iter().enumerate() {
            for (axis, &j) in edges[i].iter().enumerate() {
                if j != NONE && owner[i] != owner[j] {
                    portals.entry((owner[i], owner[j], axis)).or_default().push(if axis == 0 { s.1 } else { s.0 });
                }
            }
        }
        let areas = std::iter::once(("default".to_owned(), 1.0)).chain(areas.iter().map(|a| (a.name.clone(), a.cost))).collect();
        let order = (0..polygons.len()).collect();
        let mut mesh = Self { edges: vec![Vec::new(); polygons.len()], polygons, areas, index: Vec::new(), order };
        if !mesh.order.is_empty() {
            index_regions(&mesh.polygons, &mut mesh.order, &mut mesh.index, 0);
        }
        for ((a, b, axis), mut line) in portals {
            line.sort_unstable();
            line.dedup();
            let p = mesh.polygons[a];
            for span in line.chunk_by(|&a, &b| a + 1 == b) {
                let lo = (span[0] as f32 + 0.025) * grid.cell;
                let hi = (span[span.len() - 1] as f32 + 0.975) * grid.cell;
                let [left, right] = if axis == 0 {
                    [Vec3::new(p.max.x, p.min.y, grid.min.z + hi), Vec3::new(p.max.x, p.min.y, grid.min.z + lo)]
                } else {
                    [Vec3::new(grid.min.x + lo, p.min.y, p.max.z), Vec3::new(grid.min.x + hi, p.min.y, p.max.z)]
                };
                mesh.connect(a, b, [left, right], None, true);
            }
        }
        for (i, link) in links.iter().enumerate() {
            let Some((a, from)) = mesh.project(link.from, grid.cell * 1.5) else {
                return Err(format!("nav.bake_mesh: link {} start is not near a polygon", i + 1));
            };
            let Some((b, to)) = mesh.project(link.to, grid.cell * 1.5) else {
                return Err(format!("nav.bake_mesh: link {} end is not near a polygon", i + 1));
            };
            if a == b {
                return Err(format!("nav.bake_mesh: link {} endpoints are on the same polygon", i + 1));
            }
            mesh.connect(a, b, [from; 2], Some((to, link.cost)), link.bidirectional);
        }
        Ok(mesh)
    }

    fn connect(&mut self, a: usize, b: usize, portal: [Vec3; 2], link: Option<(Vec3, f32)>, reverse: bool) {
        let entry = portal[0] * 0.5 + portal[1] * 0.5;
        let exit = link.map_or(entry.with_y(self.polygons[b].min.y), |(to, _)| to);
        let link = link.map(|(_, cost)| cost);
        self.edges[a].push(Edge { to: b, portal, exit, link });
        if reverse {
            let back = if link.is_some() { [exit; 2] } else { [portal[1].with_y(exit.y), portal[0].with_y(exit.y)] };
            self.edges[b].push(Edge { to: a, portal: back, exit: entry, link });
        }
    }

    pub fn polygons(&self) -> &[NavPolygon] {
        &self.polygons
    }

    pub fn area_name(&self, polygon: NavPolygon) -> &str {
        &self.areas[polygon.area].0
    }

    pub fn nearest(&self, p: Vec3, reach: f32) -> Option<Vec3> {
        self.project(p, reach).map(|(_, p)| p)
    }

    fn project(&self, p: Vec3, reach: f32) -> Option<(usize, Vec3)> {
        if self.index.is_empty() || !p.is_finite() || reach < 0.0 || !reach.is_finite() {
            return None;
        }
        let mut best = (reach * reach, usize::MAX, Vec3::ZERO);
        self.closest(0, p, &mut best);
        (best.1 != usize::MAX).then_some((best.1, best.2))
    }

    fn closest(&self, i: usize, p: Vec3, best: &mut (f32, usize, Vec3)) {
        let node = &self.index[i];
        if node.bounds.project(p).distance_squared(p) > best.0 {
            return;
        }
        if let Some([a, b]) = node.children {
            let d = |i: usize| self.index[i].bounds.project(p).distance_squared(p);
            let (near, far) = if d(a) <= d(b) { (a, b) } else { (b, a) };
            self.closest(near, p, best);
            self.closest(far, p, best);
        } else {
            for &j in &self.order[node.indices.clone()] {
                let q = self.polygons[j].project(p);
                let d = q.distance_squared(p);
                if d < best.0 || (d == best.0 && j < best.1) {
                    *best = (d, j, q);
                }
            }
        }
    }

    pub fn path(&self, from: Vec3, to: Vec3) -> Option<Vec<Vec3>> {
        Some(self.route(from, to)?.into_iter().map(|w| w.point).collect())
    }

    pub(super) fn route(&self, from: Vec3, to: Vec3) -> Option<Vec<Waypoint>> {
        let ((a, start), (b, goal)) = (self.project(from, 2.0)?, self.project(to, 2.0)?);
        let center = |i: usize| self.polygons[i].center();
        let weight = |i: usize| self.areas[self.polygons[i].area].1;
        // All cost multipliers are >= .01, so this remains admissible even with cheap links/areas.
        let h = |i: usize| center(i).distance(center(b)) * 0.01;
        let mut best = vec![f32::INFINITY; self.polygons.len()];
        let mut prev = vec![None; best.len()];
        let mut queue = BinaryHeap::from([super::Open(h(a), (a, 0, 0))]);
        best[a] = 0.0;
        while let Some(super::Open(f, (i, _, _))) = queue.pop() {
            if i == b {
                break;
            }
            if f > best[i] + h(i) {
                continue;
            }
            for (e, edge) in self.edges[i].iter().enumerate() {
                let j = edge.to;
                let entry = edge.entry();
                let dist = center(i).distance(entry) * weight(i)
                    + entry.distance(edge.exit) * edge.link.unwrap_or((weight(i) + weight(j)) * 0.5)
                    + edge.exit.distance(center(j)) * weight(j);
                if best[i] + dist < best[j] {
                    best[j] = best[i] + dist;
                    prev[j] = Some((i, e));
                    queue.push(super::Open(best[j] + h(j), (j, 0, 0)));
                }
            }
        }
        let mut corridor = Vec::new();
        let mut at = b;
        while at != a {
            let (i, e) = prev[at]?;
            corridor.push(self.edges[i][e]);
            at = i;
        }
        let mut out = Vec::new();
        let mut portals = Vec::new();
        let mut cur = start;
        if start.distance_squared(from) > 1e-6 {
            out.push(Waypoint { point: start, link: false });
        }
        for edge in corridor.into_iter().rev() {
            if edge.link.is_some() || edge.entry().y != edge.exit.y {
                pull(cur, edge.entry(), &mut portals, &mut out);
                out.push(Waypoint { point: edge.exit, link: true });
                cur = edge.exit;
            } else {
                portals.push(edge.portal);
            }
        }
        pull(cur, goal, &mut portals, &mut out);
        Some(out)
    }
}

/// Planar funnel (negative signed area = counterclockwise in XZ). A degenerate final portal is the goal.
fn pull(start: Vec3, end: Vec3, portals: &mut Vec<[Vec3; 2]>, out: &mut Vec<Waypoint>) {
    let cross = |a: Vec3, b: Vec3, c: Vec3| (c.x - a.x) * (b.z - a.z) - (b.x - a.x) * (c.z - a.z);
    let mut append = |point| {
        if out.last().is_none_or(|w| w.point != point) {
            out.push(Waypoint { point, link: false });
        }
    };
    portals.push([end; 2]);
    let (mut root, mut l, mut r) = (start, start, start);
    let (mut li, mut ri, mut i) = (0, 0, 0);
    while let Some(&[left, right]) = portals.get(i) {
        if cross(root, r, right) <= 0.0 {
            if root == r || cross(root, l, right) > 0.0 {
                (r, ri) = (right, i);
            } else {
                append(l);
                (root, r) = (l, l);
                (ri, i) = (li, li + 1);
                continue;
            }
        }
        if cross(root, l, left) >= 0.0 {
            if root == l || cross(root, r, left) < 0.0 {
                (l, li) = (left, i);
            } else {
                append(r);
                (root, l) = (r, r);
                (li, i) = (ri, ri + 1);
                continue;
            }
        }
        i += 1;
    }
    portals.clear();
    append(end);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f32, z: f32) -> Vec3 {
        Vec3::new(x, 0.0, z)
    }

    fn grid(rows: &[&str]) -> NavGrid {
        let columns = rows
            .iter()
            .flat_map(|r| r.bytes())
            .map(|c| match c {
                b'#' => vec![],
                b'=' => vec![0.0, 3.0],
                _ => vec![0.0],
            })
            .collect();
        NavGrid { min: Vec3::ZERO, cell: 1.0, step: 0.4, size: (rows[0].len(), rows.len()), columns, islands: Default::default() }
    }

    #[test]
    fn coplanar_rectangles_funnel_around_a_cutout_in_both_directions() {
        let g = grid(&["......", "####..", "......"]);
        let m = NavMesh::from_grid(&g, &[], &[], |_, _| true).unwrap();
        assert_eq!(m.polygons().len(), 3);
        let (a, b) = (p(0.4, 0.5), p(0.6, 2.5));
        for (a, b) in [(a, b), (b, a)] {
            let path = m.path(a, b).unwrap();
            assert_eq!(path.len(), 3, "{path:?}");
            assert_eq!(path[2], b);
            for (from, to) in std::iter::once(a).chain(path.iter().copied()).zip(path.iter().copied()) {
                for j in 0..=100 {
                    let at = from.lerp(to, j as f32 / 100.0);
                    assert_eq!(m.nearest(at, 0.001), Some(at), "off the surface at {at:?} for {path:?}");
                }
            }
        }
        assert_eq!(m.path(p(4.5, 0.25), p(5.1, 2.5)).unwrap(), [p(5.1, 2.5)]);
    }

    #[test]
    fn do_not_merge_through_a_thin_wall_or_between_decks() {
        let g = grid(&["===="]);
        let m = NavMesh::from_grid(&g, &[], &[], |a, b| !(a.x < 2.0 && b.x > 2.0 && a.y < 1.0)).unwrap();
        assert_eq!(m.polygons().len(), 3);
        assert!(m.path(p(0.2, 0.5), p(3.5, 0.5)).is_none());
        assert!(m.path(p(0.2, 0.5), p(0.2, 0.5).with_y(3.0)).is_none());
        assert_eq!(m.path(p(0.2, 0.5).with_y(3.0), p(3.5, 0.5).with_y(3.0)).unwrap().len(), 1);
    }

    #[test]
    fn high_cost_area_changes_route_and_a_one_way_link_is_walkable() {
        let g = grid(&[".......", ".......", "......."]);
        let paint = NavArea { name: "mud".into(), min: p(2.0, 1.0), max: p(5.0, 2.0), cost: 40.0 };
        let m = NavMesh::from_grid(&g, &[paint], &[], |_, _| true).unwrap();
        assert_eq!(m.polygons().iter().filter(|&&p| m.area_name(p) == "mud").count(), 1);
        let path = m.path(p(1.0, 1.5), p(6.0, 1.5)).unwrap();
        assert!(path.iter().any(|p| p.z <= 1.0 || p.z >= 2.0), "{path:?}");

        let g = grid(&["..###.."]);
        let (a, b) = (p(1.5, 0.5), p(5.5, 0.5));
        let m = NavMesh::from_grid(&g, &[], &[NavLink { from: a, to: b, bidirectional: false, cost: 1.0 }], |_, _| true).unwrap();
        assert_eq!(m.path(a, b).unwrap(), [a, b]);
        assert!(m.path(b, a).is_none());
        let mut w = World::new();
        w.nav.set_grid(g);
        w.nav.set_mesh(m);
        assert!(w.nav.path(a, b, super::super::NavMode::Grid).is_none());
        let id = w.spawn_empty();
        w.scene[id].transform.position = p(0.6, 0.5);
        assert!(super::super::go(&mut w, id, p(6.4, 0.5), 2.0, 0.2, 0.02, false));
        for _ in 0..240 {
            super::super::update(&mut w, 1.0 / 60.0);
        }
        assert!(w.nav.agent(id).unwrap().arrived());
        assert!(w.scene.world_position(id).distance(p(6.4, 0.5)) < 0.05);
    }
}
