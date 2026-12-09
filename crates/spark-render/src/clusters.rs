//! Clustered lighting: the view-space grid a frame's lights are binned into (see ADR 0012).
//!
//! One `array<u32>` storage buffer (group 0, binding 10) carries the whole grid: an eight-word header, one
//! `(offset, count)` range per cluster and an index page of global light indices. The surface shader looks up the
//! cluster a fragment falls in and walks only that cluster's list instead of testing every light of the frame. The
//! grid is fixed (16 x 9 screen tiles x 24 logarithmic depth slices), so the buffer is a constant size whatever the
//! viewport and a fragment's work is bounded by [`MAX_CLUSTER_LIGHTS`].
//!
//! The CPU and the WGSL in `spark-core/src/shaders/surface.wgsl` must agree on the mapping: `cluster_index` there
//! repeats [`build_clusters`]'s tile and slice arithmetic. Change one, change the other.

use spark_core::{Camera, Mat4, Vec3};

use crate::uniforms::{LightUniform, MAX_LIGHTS};

/// Screen tiles across the view, horizontally.
pub(crate) const GRID_X: u32 = 16;
/// Screen tiles down the view: a 16:9-ish view keeps the tiles roughly square.
pub(crate) const GRID_Y: u32 = 9;
/// Logarithmic depth slices between the camera near and far plane.
pub(crate) const GRID_Z: u32 = 24;
/// Clusters of the grid.
pub(crate) const CLUSTER_COUNT: usize = (GRID_X * GRID_Y) as usize * GRID_Z as usize;
/// Most light indices one cluster lists. Sized so every light of the frame budget (256) with a moderate range fits:
/// 128 candidates cover 256 lights of range 12 to 20 spread over the default grid (the dense ring tested is 78 at
/// most); a denser stack keeps its most important [`MAX_CLUSTER_LIGHTS`] and counts the rest in
/// [`ClusterGrid::overflow`].
pub(crate) const MAX_CLUSTER_LIGHTS: usize = 128;
/// Header words: grid x, y, z, words per range, range base, index base, lights laid out, reserved.
pub(crate) const HEADER_WORDS: usize = 8;
/// Words one cluster's `(offset, count)` range takes.
pub(crate) const RANGE_WORDS: usize = 2;
/// First word of the index page: the header and one range per cluster come first.
pub(crate) const INDEX_BASE: usize = HEADER_WORDS + RANGE_WORDS * CLUSTER_COUNT;
/// Words of the index page: one fixed stride of [`MAX_CLUSTER_LIGHTS`] per cluster, so a cluster's offset is
/// `INDEX_BASE + c * MAX_CLUSTER_LIGHTS` and no prefix sum has to be built.
pub(crate) const INDEX_WORDS: usize = CLUSTER_COUNT * MAX_CLUSTER_LIGHTS;
/// The whole block, in words.
pub(crate) const CLUSTER_BUFFER_WORDS: usize = INDEX_BASE + INDEX_WORDS;
/// The whole block, in bytes: what one storage binding has to reach (the widest of the three the 3D pass binds).
pub(crate) const CLUSTER_BUFFER_SIZE: u64 = CLUSTER_BUFFER_WORDS as u64 * 4;
/// NDC slack kept around a cluster's tile. A fragment's tile comes from the jittered view-projection and the
/// builder's from the plain one (a TAA sub-pixel shift apart), and the loop owns rounding either way, so a light is
/// listed in the neighbour tiles it can reach rather than dropping out of one side of a boundary.
const TILE_SLACK: f32 = 0.005;

/// What one frame's grid holds, and what the frame reports about it.
pub(crate) struct ClusterGrid {
    /// [`CLUSTER_BUFFER_WORDS`] words: header, one range per cluster and the index page of the clusters in use.
    pub(crate) words: Vec<u32>,
    /// Words from the start that are current, so the upload skips the tail of the index page nobody listed.
    pub(crate) upload_words: usize,
    /// Clusters that listed at least one light.
    pub(crate) occupied: u32,
    /// Largest per-cluster list length: one fragment's upper bound on the lights it walks.
    pub(crate) max_lights: u32,
    /// Sum of every cluster's list length: the entries the grid hands the fragments.
    pub(crate) index_entries: u32,
    /// Lights of the list that are in no cluster at all: distinct lights the frame did not draw anywhere. At most the
    /// number of lights in the list, unlike [`ClusterGrid::overflow`].
    pub(crate) unlisted: u32,
    /// Light-cluster pairs cut from a cluster that already held its [`MAX_CLUSTER_LIGHTS`] most important lights. One
    /// light covering several full clusters adds one here per cut pair, so this can exceed the number of lights.
    pub(crate) overflow: u32,
}

/// The view-space geometry of one frame's grid: its depth slices, its tile corners and its camera.
struct View {
    lo: f32,
    /// ln(far / lo): the depth slices are geometric between those two.
    span: f32,
    tan_half: f32,
    aspect: f32,
    /// Half extents of an orthographic view in metres; `None` for a perspective camera.
    ortho: Option<(f32, f32)>,
}

impl View {
    fn of(cam: &Camera, aspect: f32) -> Self {
        let aspect = aspect.max(0.001);
        // The shader reads the same two numbers out of `frame.camera` (`clusters.rs` and the WGSL must agree).
        let lo = cam.near.max(0.0001).max(0.001);
        let hi = cam.far.max(lo * 2.0);
        let ortho = cam.ortho.map(|h| {
            let hh = h.max(0.001) * 0.5;
            (hh * aspect, hh)
        });
        let tan_half = (cam.fov.clamp(1.0, 179.0).to_radians() * 0.5).tan();
        View { lo, span: (hi / lo).ln(), tan_half, aspect, ortho }
    }

    /// View depths covered by depth slice `k`. The last slice runs on to the end of the world, the way the shader
    /// clamps a depth past the far plane into it: a light behind a visible surface still has to light it.
    fn depths(&self, k: u32) -> (f32, f32) {
        let step = 1.0 / GRID_Z as f32;
        let at = |i: u32| self.lo * (i as f32 * step * self.span).exp();
        let d0 = at(k);
        let d1 = if k + 1 == GRID_Z { self.lo * self.span.exp() * 1e3 } else { at(k + 1) };
        (d0, d1)
    }

    /// Depth slice a view depth falls in (0 .. [`GRID_Z`]), saturating at both ends.
    fn slice(&self, depth: f32) -> u32 {
        if !depth.is_finite() || depth <= self.lo {
            return 0;
        }
        let t = (depth / self.lo).ln() / self.span;
        let k = (t * GRID_Z as f32).floor();
        if k <= 0.0 { 0 } else { (k as u32).min(GRID_Z - 1) }
    }

    /// NDC x of a view-space x seen at one view depth (or anywhere, for an orthographic camera).
    fn ndc_x(&self, x: f32, depth: f32) -> Option<f32> {
        match self.ortho {
            Some((hw, _)) => Some(x / hw),
            None => {
                let d = depth * self.tan_half * self.aspect;
                if d <= 1e-6 { None } else { Some(x / d) }
            }
        }
    }

    /// NDC y of a view-space y seen at one view depth (or anywhere, for an orthographic camera).
    fn ndc_y(&self, y: f32, depth: f32) -> Option<f32> {
        match self.ortho {
            Some((_, hh)) => Some(y / hh),
            None => {
                let d = depth * self.tan_half;
                if d <= 1e-6 { None } else { Some(y / d) }
            }
        }
    }

    /// View-space box around the cell (tile x, tile y, depth slice k), padded by [`TILE_SLACK`].
    fn cell(&self, x: u32, y: u32, k: u32) -> (Vec3, Vec3) {
        let (d0, d1) = self.depths(k);
        let nx0 = 2.0 * x as f32 / GRID_X as f32 - 1.0 - TILE_SLACK;
        let nx1 = 2.0 * (x + 1) as f32 / GRID_X as f32 - 1.0 + TILE_SLACK;
        let ny0 = 1.0 - 2.0 * (y + 1) as f32 / GRID_Y as f32 - TILE_SLACK;
        let ny1 = 1.0 - 2.0 * y as f32 / GRID_Y as f32 + TILE_SLACK;
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for d in [d0, d1] {
            for nx in [nx0, nx1] {
                for ny in [ny0, ny1] {
                    // Left to right, in the same order the fragment side uses, so a tied boundary stays tied.
                    let (px, py) = match self.ortho {
                        Some((hw, hh)) => (nx * hw, ny * hh),
                        None => (nx * d * self.tan_half * self.aspect, ny * d * self.tan_half),
                    };
                    let p = Vec3::new(px, py, -d);
                    min = min.min(p);
                    max = max.max(p);
                }
            }
        }
        (min, max)
    }
}

/// Squared distance from `p` to the box (0 inside it).
fn box_distance_sq(min: Vec3, max: Vec3, p: Vec3) -> f32 {
    let q = Vec3::new(p.x.clamp(min.x, max.x), p.y.clamp(min.y, max.y), p.z.clamp(min.z, max.z));
    (q - p).length_squared()
}

/// Grid cell of a world point, the way the shader computes it: for the tests, which have to agree with
/// `cluster_index` in the WGSL (the debug heatmap of W4-DEBUG will want it too).
#[cfg(test)]
pub(crate) fn cell_of(world: Vec3, cam: &Camera, view: &Mat4, aspect: f32) -> usize {
    let grid = View::of(cam, aspect);
    let p = view.transform_point3(world);
    let depth = -p.z;
    let k = grid.slice(depth);
    let nx = grid.ndc_x(p.x, depth).unwrap_or(0.0);
    let ny = grid.ndc_y(p.y, depth).unwrap_or(0.0);
    let u = (nx * 0.5 + 0.5).clamp(0.0, 0.999_999_9);
    let v = (0.5 - ny * 0.5).clamp(0.0, 0.999_999_9);
    let x = (u * GRID_X as f32) as u32;
    let y = (v * GRID_Y as f32) as u32;
    (k * GRID_Y + y) as usize * GRID_X as usize + x as usize
}

/// How much one light can contribute to one cluster: its brightest channel times the shader's smooth range window at
/// the distance to the closest point of the cluster. A full cluster keeps the highest values, so the lights whose cut
/// changes the image least are the ones that go; ties break on the light index (ascending) for a stable frame.
fn importance(light: &LightUniform, distance: f32) -> f32 {
    let range = light.position[3];
    if range.is_nan() || range <= 0.0 {
        return 0.0;
    }
    let x = (distance / range).clamp(0.0, 1.0);
    // The same window and attenuation as the shader (`surface.wgsl`, `lighting`), so "important" means "bright here".
    let window = 1.0 - x * x;
    let attenuation = window * window / (1.0 + 4.0 * x * x);
    let brightness = light.color[0].max(light.color[1]).max(light.color[2]).max(0.0);
    brightness * attenuation
}

/// Bins this frame's lights into the view-space grid: one range per cluster and an index page of the global light
/// indices each cluster can see. Each cluster keeps its [`MAX_CLUSTER_LIGHTS`] most important candidates (see
/// [`importance`]), ordered brightest-first, so an overflowing cluster loses its dimmest / farthest lights instead of
/// a block of the view, and counts every cut pair in [`ClusterGrid::overflow`].
pub(crate) fn build_clusters(lights: &[LightUniform], cam: &Camera, view: &Mat4, aspect: f32) -> ClusterGrid {
    let grid = View::of(cam, aspect);
    let count = lights.len().min(MAX_LIGHTS);
    let mut words = vec![0u32; CLUSTER_BUFFER_WORDS];
    words[0] = GRID_X;
    words[1] = GRID_Y;
    words[2] = GRID_Z;
    words[3] = RANGE_WORDS as u32;
    words[4] = HEADER_WORDS as u32;
    words[5] = INDEX_BASE as u32;
    words[6] = count as u32;

    // Per-cluster list length and the importance parallel to the index page, so an insertion compares floats instead
    // of recomputing a candidate's distance to a cluster it was not binned for.
    let mut counts = vec![0u32; CLUSTER_COUNT];
    let mut weights = vec![0f32; INDEX_WORDS];
    let mut overflow = 0u32;
    for (i, light) in lights[..count].iter().enumerate() {
        let centre = view.transform_point3(Vec3::new(light.position[0], light.position[1], light.position[2]));
        let radius = light.position[3].max(0.0);
        let depth = -centre.z;
        // The slices the light's own depth interval reaches, one slice of slack on each side so a fragment whose
        // slice comes out of the shader's `log` one ulp away still finds the light.
        let k0 = grid.slice(depth - radius).saturating_sub(1);
        let k1 = grid.slice(depth + radius).saturating_add(1).min(GRID_Z - 1);
        for k in k0..=k1 {
            let (xs, ys) = light_tiles(&grid, k, centre, radius);
            for y in ys.0..=ys.1 {
                for x in xs.0..=xs.1 {
                    let (min, max) = grid.cell(x, y, k);
                    let distance_sq = box_distance_sq(min, max, centre);
                    if distance_sq > radius * radius {
                        continue;
                    }
                    let c = (k * GRID_Y + y) as usize * GRID_X as usize + x as usize;
                    let weight = importance(light, distance_sq.sqrt());
                    let n = counts[c] as usize;
                    let page = c * MAX_CLUSTER_LIGHTS;
                    // Insert brightest-first; a tie keeps the earlier (closer to the camera) light ahead.
                    let mut at = n;
                    while at > 0 && weights[page + at - 1] < weight {
                        at -= 1;
                    }
                    if n == MAX_CLUSTER_LIGHTS {
                        // The list is full: whatever is inserted drops the dimmest entry, and a candidate below it is
                        // the one that goes. Either way one light-cluster pair is missing from the page.
                        overflow += 1;
                        if at == n {
                            continue;
                        }
                        words.copy_within(INDEX_BASE + page + at..INDEX_BASE + page + n - 1, INDEX_BASE + page + at + 1);
                        weights.copy_within(page + at..page + n - 1, page + at + 1);
                    } else {
                        words.copy_within(INDEX_BASE + page + at..INDEX_BASE + page + n, INDEX_BASE + page + at + 1);
                        weights.copy_within(page + at..page + n, page + at + 1);
                        counts[c] = n as u32 + 1;
                    }
                    words[INDEX_BASE + page + at] = i as u32;
                    weights[page + at] = weight;
                }
            }
        }
    }
    let (mut occupied, mut max_lights, mut index_entries, mut used) = (0u32, 0u32, 0u32, 0usize);
    let mut present = vec![false; count];
    for (c, &n) in counts.iter().enumerate() {
        if n == 0 {
            continue;
        }
        let page = c * MAX_CLUSTER_LIGHTS;
        let at = HEADER_WORDS + c * RANGE_WORDS;
        words[at] = (INDEX_BASE + page) as u32;
        words[at + 1] = n;
        for j in 0..n as usize {
            present[words[INDEX_BASE + page + j] as usize] = true;
        }
        occupied += 1;
        index_entries += n;
        max_lights = max_lights.max(n);
        used = c + 1;
    }
    // Distinct lights: the ones no list ended up holding, after every eviction (not the pairs an insertion replaced).
    let unlisted = present.iter().filter(|&&shown| !shown).count() as u32;
    let floor = HEADER_WORDS + RANGE_WORDS * CLUSTER_COUNT;
    let upload_words = (INDEX_BASE + used * MAX_CLUSTER_LIGHTS).max(floor).min(CLUSTER_BUFFER_WORDS);
    ClusterGrid { words, upload_words, occupied, max_lights, index_entries, unlisted, overflow }
}

/// Tile columns and rows of one depth slice that can hold a light sphere: a superset of the clusters the cell test
/// below then accepts. A point of the sphere is at most `radius` from its centre on every axis, so the NDC corners
/// of `centre +- radius` at both slice depths bound every NDC value it can project to (the division by depth is
/// monotone on each side of zero, so the two ends are enough). The last slice runs on to the end of the world, and a
/// camera-plane or non-finite case falls back to the whole grid: the cell test, never the box, decides.
fn light_tiles(grid: &View, k: u32, centre: Vec3, radius: f32) -> ((u32, u32), (u32, u32)) {
    let whole = ((0, GRID_X - 1), (0, GRID_Y - 1));
    if k + 1 == GRID_Z {
        return whole;
    }
    let (d0, d1) = grid.depths(k);
    if d0 <= 1e-4 || !d1.is_finite() {
        return whole;
    }
    let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for d in [d0, d1] {
        for ex in [centre.x - radius, centre.x + radius] {
            let Some(nx) = grid.ndc_x(ex, d) else { return whole };
            x0 = x0.min(nx);
            x1 = x1.max(nx);
        }
        for ey in [centre.y - radius, centre.y + radius] {
            let Some(ny) = grid.ndc_y(ey, d) else { return whole };
            y0 = y0.min(ny);
            y1 = y1.max(ny);
        }
    }
    if !(x0.is_finite() && x1.is_finite() && y0.is_finite() && y1.is_finite()) {
        return whole;
    }
    // One tile of slack on each side, then clamp into the grid; tile rows count down from the top, so -ndc.y.
    let tiles = |lo: f32, hi: f32, n: u32| {
        let first = (((lo * 0.5 + 0.5) * n as f32).floor() as i64 - 1).clamp(0, n as i64 - 1) as u32;
        let last = (((hi * 0.5 + 0.5) * n as f32).ceil() as i64 - 1).clamp(0, n as i64 - 1) as u32;
        (first, last.max(first))
    };
    let (cx0, cx1) = tiles(x0, x1, GRID_X);
    let (cy0, cy1) = tiles(-y1, -y0, GRID_Y);
    ((cx0, cx1), (cy0, cy1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASPECT: f32 = 16.0 / 9.0;

    /// The camera every number below is for: fov 60, near 0.1, far 500, at the origin looking down -Z, so view space
    /// and world space are the same and the view is 2 * tan(30) tall at one metre.
    fn camera() -> Camera {
        Camera { position: Vec3::ZERO, rotation: spark_core::glam::Quat::IDENTITY, fov: 60.0, near: 0.1, far: 500.0, ..Default::default() }
    }

    fn light(at: Vec3, range: f32) -> LightUniform {
        LightUniform {
            position: [at.x, at.y, at.z, range],
            color: [1.0, 1.0, 1.0, 0.0],
            direction: [0.0, 0.0, -1.0, -2.0],
            params: [0.0; 4],
        }
    }

    /// The index page of one cluster, read the way the shader reads it.
    fn list(grid: &ClusterGrid, x: u32, y: u32, k: u32) -> Vec<u32> {
        let c = (k * GRID_Y + y) as usize * GRID_X as usize + x as usize;
        let at = HEADER_WORDS + c * RANGE_WORDS;
        let (offset, count) = (grid.words[at] as usize, grid.words[at + 1] as usize);
        if count == 0 {
            return Vec::new();
        }
        grid.words[offset..offset + count].to_vec()
    }

    #[test]
    fn the_block_lays_out_its_header_ranges_and_index_page() {
        assert_eq!(CLUSTER_COUNT, 3456);
        assert_eq!(INDEX_BASE, 6920);
        assert_eq!(CLUSTER_BUFFER_SIZE, 1_797_152);
        let cam = camera();
        let view = cam.view();
        let grid = build_clusters(&[light(Vec3::new(0.0, 0.0, -10.0), 3.0)], &cam, &view, ASPECT);
        assert_eq!(grid.words.len(), CLUSTER_BUFFER_WORDS);
        let header = [GRID_X, GRID_Y, GRID_Z, RANGE_WORDS as u32, HEADER_WORDS as u32, INDEX_BASE as u32, 1, 0];
        assert_eq!(grid.words[..HEADER_WORDS], header);
        // A cluster in use points at its own fixed-stride page; one nobody listed stays zero.
        let mut last = None;
        for c in 0..CLUSTER_COUNT {
            let at = HEADER_WORDS + c * RANGE_WORDS;
            if grid.words[at + 1] == 0 {
                assert_eq!(grid.words[at], 0);
            } else {
                assert_eq!(grid.words[at] as usize, INDEX_BASE + c * MAX_CLUSTER_LIGHTS);
                last = Some(c);
            }
        }
        // The uploaded prefix reaches the last listing cluster and stops before the untouched tail.
        let last = last.expect("one light lists some cluster");
        assert_eq!(grid.upload_words, INDEX_BASE + (last + 1) * MAX_CLUSTER_LIGHTS);
        assert!(grid.upload_words >= HEADER_WORDS + RANGE_WORDS * CLUSTER_COUNT && grid.upload_words <= CLUSTER_BUFFER_WORDS);
    }

    #[test]
    fn a_light_reaches_the_clusters_its_range_covers_and_no_others() {
        let cam = camera();
        let view = cam.view();
        let grid = build_clusters(&[light(Vec3::new(0.0, 0.0, -10.0), 3.0)], &cam, &view, ASPECT);
        let centre = Vec3::new(0.0, 0.0, -10.0);
        // The cluster the light itself falls in lists it: fov 60 / 16:9 puts the axis in tile 8 of 16, row 4 of 9, and
        // 10 m on the log scale of near 0.1 / far 500 is slice 12 of 24. The shader's own mapping must agree.
        let c = cell_of(centre, &cam, &view, ASPECT);
        let (k, rest) = ((c / (GRID_X * GRID_Y) as usize) as u32, c % (GRID_X * GRID_Y) as usize);
        let (y, x) = ((rest / GRID_X as usize) as u32, (rest % GRID_X as usize) as u32);
        assert_eq!((x, y, k), (8, 4, 12));
        assert_eq!(list(&grid, 8, 4, 12), vec![0]);
        // Every cluster whose cell a 3 m sphere touches lists it, and no other cluster does.
        let view_of = View::of(&cam, ASPECT);
        let mut expected = 0u32;
        for k in 0..GRID_Z {
            for y in 0..GRID_Y {
                for x in 0..GRID_X {
                    let (min, max) = view_of.cell(x, y, k);
                    let hit = box_distance_sq(min, max, centre) <= 9.0;
                    assert_eq!(!list(&grid, x, y, k).is_empty(), hit, "cluster x={x} y={y} k={k}");
                    expected += u32::from(hit);
                }
            }
        }
        assert_eq!(grid.occupied, expected);
        assert_eq!(grid.index_entries, expected);
        assert_eq!(grid.max_lights, 1);
        assert_eq!(grid.unlisted, 0);
        assert_eq!(grid.overflow, 0);
        // A sphere 3 m around a point 10 m away is a small part of the view, nowhere near every cluster of the grid.
        assert!((10..200).contains(&expected), "{expected} clusters for one small light");
        assert!(list(&grid, 0, 0, 0).is_empty() && list(&grid, 15, 8, 23).is_empty());
    }

    #[test]
    fn a_light_on_a_tile_and_slice_boundary_is_listed_in_both_clusters() {
        let cam = camera();
        let view = cam.view();
        // NDC x = -0.5 is the boundary between tile 3 and tile 4; 0.1 * 5000^(6/24) m is the boundary between slice 5
        // and slice 6. A 1 cm sphere there is seen by a fragment on either side of both boundaries.
        let depth = 0.1 * 5000f32.powf(6.0 / 24.0);
        let x = -0.5 * depth * (30f32.to_radians()).tan() * ASPECT;
        let grid = build_clusters(&[light(Vec3::new(x, 0.0, -depth), 0.01)], &cam, &view, ASPECT);
        for (tile, slice) in [(3, 5), (4, 5), (3, 6), (4, 6)] {
            assert_eq!(list(&grid, tile, 4, slice), vec![0], "tile {tile} slice {slice} lost the light");
        }
        // Two slices or three tiles away no fragment of that sphere can be, so no cluster there pays for it.
        assert!(list(&grid, 3, 4, 2).is_empty() && list(&grid, 4, 4, 20).is_empty() && list(&grid, 0, 4, 5).is_empty());
        assert!(grid.max_lights <= MAX_CLUSTER_LIGHTS as u32);
    }

    #[test]
    fn three_hundred_lights_are_kept_to_their_neighbourhoods() {
        let cam = camera();
        let view = cam.view();
        let tan_half = (30f32.to_radians()).tan();
        let mut lights = Vec::new();
        for iz in 0..5 {
            for iy in 0..6 {
                for ix in 0..10 {
                    let depth = 8.0 + iz as f32 * 8.0;
                    let nx = -0.7 + 1.4 * ix as f32 / 9.0;
                    let ny = -0.7 + 1.4 * iy as f32 / 5.0;
                    lights.push(light(Vec3::new(nx * depth * tan_half * ASPECT, ny * depth * tan_half, -depth), 0.5));
                }
            }
        }
        assert_eq!(lights.len(), 300);
        let grid = build_clusters(&lights, &cam, &view, ASPECT);
        assert_eq!(grid.overflow, 0, "the budgeted 256 small lights all fit their clusters");
        assert_eq!(grid.unlisted, 0, "every budgeted light is drawn by a cluster it reaches");
        assert!(grid.occupied > 100, "{} clusters in use", grid.occupied);
        // The point of the grid: a fragment walks the lights of its own cluster, never the frame's 300.
        assert!(grid.max_lights <= 12, "one cluster listed {} of the 300 lights", grid.max_lights);
        let average = grid.index_entries / grid.occupied.max(1);
        assert!(average <= 12, "the average cluster lists {average} of the 300 lights");
        assert!(grid.index_entries < 300 * 12, "{} index entries for 300 lights", grid.index_entries);
        for k in 0..GRID_Z {
            for y in 0..GRID_Y {
                for x in 0..GRID_X {
                    assert!(list(&grid, x, y, k).len() <= MAX_CLUSTER_LIGHTS);
                }
            }
        }
    }

    #[test]
    fn two_hundred_and_fifty_six_moderate_lights_fit_the_default_grid() {
        // The tester's dense ring (200 lights of range 12 over a plane, one more light per step to 256): the default
        // grid's clusters each see fewer than 32..128 candidates, so raising the per-cluster page is what keeps every
        // light listed. Before that cap a cluster dropped its further lights, which cut the lit pool into blocks.
        let mut cam = camera();
        cam.position = Vec3::new(0.0, 40.0, 70.0);
        cam.look_at(Vec3::ZERO);
        let view = cam.view();
        let golden_angle = 0.618_034 * std::f32::consts::TAU;
        let lights: Vec<LightUniform> = (1..=256)
            .map(|i| {
                let i = i as f32;
                let a = i * golden_angle;
                let r = 5.0 + (i / 256.0) * 55.0;
                light(Vec3::new(a.cos() * r, 4.0, a.sin() * r), 12.0)
            })
            .collect();
        let grid = build_clusters(&lights, &cam, &view, ASPECT);
        assert_eq!(grid.unlisted, 0, "every one of the 256 lights is drawn by a cluster it reaches");
        assert_eq!(grid.overflow, 0, "{} light-cluster pairs cut; the 256 lights of range 12 must all fit", grid.overflow);
        assert!(grid.max_lights > 32, "the case needs more than the old 32-entry page: {}", grid.max_lights);
        assert!(grid.max_lights <= MAX_CLUSTER_LIGHTS as u32, "one cluster listed {} lights", grid.max_lights);
    }

    #[test]
    fn a_cluster_past_its_share_keeps_the_brightest_and_counts_the_rest() {
        let cam = camera();
        let view = cam.view();
        // 200 lights in the same cluster, each brighter than the last: the page keeps the 128 brightest, not the
        // first 128 the light list happened to give (a hard, rectangular cut in the old builder).
        let lights: Vec<LightUniform> = (0..200)
            .map(|i| {
                let mut l = light(Vec3::new(0.0, 0.0, -10.0), 1.5);
                let brightness = (i + 1) as f32;
                l.color = [brightness, brightness, brightness, 0.0];
                l
            })
            .collect();
        let grid = build_clusters(&lights, &cam, &view, ASPECT);
        assert!(grid.occupied > 0, "the stack lists some cluster");
        let kept: Vec<u32> = (200 - MAX_CLUSTER_LIGHTS as u32..200).rev().collect();
        for k in 0..GRID_Z {
            for y in 0..GRID_Y {
                for x in 0..GRID_X {
                    let listed = list(&grid, x, y, k);
                    if !listed.is_empty() {
                        assert_eq!(listed, kept, "cluster x={x} y={y} k={k} kept the brightest lights");
                    }
                }
            }
        }
        // Every cluster cuts the 72 dimmest lights of the stack: a pair per cut, the separate overflow counter.
        assert_eq!(grid.max_lights as usize, MAX_CLUSTER_LIGHTS);
        assert_eq!(grid.index_entries, grid.occupied * MAX_CLUSTER_LIGHTS as u32);
        assert_eq!(grid.overflow, 72 * grid.occupied, "{} clusters, {} pairs cut", grid.occupied, grid.overflow);
        // ...but those 72 lights are in no list at all, so the distinct count is 72, not the pair count.
        assert_eq!(grid.unlisted, 72, "the 72 dimmest lights are drawn nowhere");
    }
}
