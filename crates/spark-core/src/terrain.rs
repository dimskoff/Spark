//! CPU terrain: a height grid, chunked LOD meshes, baked material layers and a rapier heightfield.
//!
//! A terrain is centred on the origin and spans `size.x` by `size.z` metres. `resolution` samples per
//! side means `(resolution - 1)²` cells; the renderer draws it as chunks of [`CHUNK_CELLS`] cells with
//! three LOD levels and skirts, and the physics backend turns the same grid into a heightfield. The
//! material layers are baked per chunk on the CPU (albedo + tangent normal map) so the existing lit
//! PBR/shadow path draws them unchanged.

use glam::{Vec2, Vec3};

use crate::assets::{Assets, ImageData, MeshId, TextureId};
use crate::color::Color;
use crate::material::Material;
use crate::mesh::{MeshData, ShapeHint, Vertex};
use crate::physics::{Body, BodyKind};
use crate::scene::{Object, ObjectId};
use crate::world::World;

/// Cells along one side of a render chunk (`33 x 33` vertices at LOD 0).
pub const CHUNK_CELLS: usize = 32;
/// LOD meshes per chunk (including the base mesh).
pub const CHUNK_LODS: usize = 3;
/// Albedo / normal texture side of one chunk in texels. 128 is about 0.4 m per texel on a 50 m chunk,
/// enough to keep the blended layers sharp without a heavy CPU bake.
pub const CHUNK_TEXTURE_SIZE: u32 = 128;
/// Largest accepted height sample grid (`513 x 513` = 263,169 floats, about 1 MiB).
pub const MAX_RESOLUTION: usize = 513;
/// Distance in metres at which LOD 1 and LOD 2 take over. The base mesh is LOD 0.
const LOD_DISTANCES: [f32; CHUNK_LODS - 1] = [96.0, 224.0];
/// A skirt always reaches at least this far below the chunk (covers float noise on a flat seam).
const MIN_SKIRT: f32 = 1.0;
/// Default metres per texture repeat for a layer that does not name `tiling`.
pub const DEFAULT_TILING: f32 = 8.0;

/// Handle to a terrain in [`World::terrains`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TerrainId(pub u32);

/// One material layer: a base colour texture, an optional normal map and how many metres one repeat covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainLayer {
    /// Albedo texture, sampled triplanar on steep faces.
    pub texture: TextureId,
    /// Tangent-space normal map (OpenGL convention), sampled like `texture`.
    pub normal_map: Option<TextureId>,
    /// Metres per texture repeat. Values below 0.01 are clamped.
    pub tiling: f32,
}

impl TerrainLayer {
    pub fn new(texture: TextureId) -> Self {
        Self { texture, normal_map: None, tiling: DEFAULT_TILING }
    }
}

/// What [`World::create_terrain`] needs. Heights are in metres and laid out row by row: `z` rows,
/// `x` columns, row 0 at `-size.z / 2`.
#[derive(Clone, Debug)]
pub struct TerrainSpec {
    /// Full size in metres (x, z). The terrain is centred on the origin.
    pub size: Vec2,
    /// Samples per side, 2..=[`MAX_RESOLUTION`].
    pub resolution: usize,
    /// Heights are clamped to `-max_height ..= max_height`; the slope / height layer rules use it.
    pub max_height: f32,
    /// `resolution²` heights (metres), row by row (`z`, then `x`).
    pub heights: Vec<f32>,
    /// 1 to 4 layers. Layer 0 is the base.
    pub layers: Vec<TerrainLayer>,
    /// Optional RGBA weights (R, G, B, A = layers 0..3). Without it the slope / height rules pick layers.
    pub splat: Option<ImageData>,
}

impl TerrainSpec {
    /// A flat terrain of one layer, useful in tests and for a quick ground plane.
    pub fn flat(size: Vec2, resolution: usize, max_height: f32, texture: TextureId) -> Self {
        Self {
            size,
            resolution,
            max_height,
            heights: vec![0.0; resolution * resolution],
            layers: vec![TerrainLayer::new(texture)],
            splat: None,
        }
    }
}

/// One rendered piece of a terrain.
#[derive(Clone, Debug)]
struct Chunk {
    /// First grid column / row (inclusive).
    x0: usize,
    z0: usize,
    /// Cells across x / z (the last row and column of chunks can be shorter).
    cells_x: usize,
    cells_z: usize,
    object: Option<ObjectId>,
    meshes: [MeshId; CHUNK_LODS],
    albedo: TextureId,
    normal: TextureId,
}

impl Chunk {
    fn empty() -> Self {
        Self {
            x0: 0,
            z0: 0,
            cells_x: 0,
            cells_z: 0,
            object: None,
            meshes: [MeshId(u32::MAX); CHUNK_LODS],
            albedo: TextureId(u32::MAX),
            normal: TextureId(u32::MAX),
        }
    }

    /// World-space centre of the chunk on the XZ plane.
    fn center(&self, size: Vec2, resolution: usize) -> Vec2 {
        let cell = cell_size(size, resolution);
        Vec2::new(
            -size.x * 0.5 + (self.x0 as f32 + self.cells_x as f32 * 0.5) * cell.x,
            -size.y * 0.5 + (self.z0 as f32 + self.cells_z as f32 * 0.5) * cell.y,
        )
    }
}

/// The height grid and its chunks. Build one with [`World::create_terrain`].
#[derive(Clone, Debug)]
pub struct Terrain {
    size: Vec2,
    resolution: usize,
    max_height: f32,
    heights: Vec<f32>,
    layers: Vec<TerrainLayer>,
    splat: Option<ImageData>,
    chunks: Vec<Chunk>,
    root: Option<ObjectId>,
    collider: Option<ObjectId>,
    version: u64,
}

impl Terrain {
    fn new(spec: TerrainSpec) -> Self {
        Self {
            size: spec.size,
            resolution: spec.resolution,
            max_height: spec.max_height,
            heights: spec.heights,
            layers: spec.layers,
            splat: spec.splat,
            chunks: Vec::new(),
            root: None,
            collider: None,
            version: 1,
        }
    }

    /// Full size in metres (x, z).
    pub fn size(&self) -> Vec2 {
        self.size
    }

    /// Samples per side.
    pub fn resolution(&self) -> usize {
        self.resolution
    }

    /// Heights are clamped to `-max_height ..= max_height`, and the slope / height layer rules use it.
    pub fn max_height(&self) -> f32 {
        self.max_height
    }

    pub fn layers(&self) -> &[TerrainLayer] {
        &self.layers
    }

    /// The raw height grid: `resolution²` metres, row by row (`z`, then `x`).
    pub fn heights(&self) -> &[f32] {
        &self.heights
    }

    /// Bumped by every sculpt; physics rebuilds the heightfield when it changes.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The root object of the terrain's chunks (transient, not saved).
    pub fn object(&self) -> Option<ObjectId> {
        self.root
    }

    /// The invisible static object whose body is the heightfield collider.
    pub fn collider_object(&self) -> Option<ObjectId> {
        self.collider
    }

    /// Height in metres at a world XZ point. Outside the terrain the nearest edge sample is used.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let (gx, gz) = self.grid_position(x, z);
        self.height_grid(gx, gz)
    }

    /// Smooth surface normal at a world XZ point (central differences, approx. one cell).
    pub fn normal(&self, x: f32, z: f32) -> Vec3 {
        let cell = cell_size(self.size, self.resolution);
        let e = cell.x.max(cell.y).max(0.001);
        let dx = (self.height(x + e, z) - self.height(x - e, z)) / (2.0 * e);
        let dz = (self.height(x, z + e) - self.height(x, z - e)) / (2.0 * e);
        Vec3::new(-dx, 1.0, -dz).normalize_or(Vec3::Y)
    }

    fn grid_position(&self, x: f32, z: f32) -> (f32, f32) {
        let last = (self.resolution - 1) as f32;
        let u = ((x + self.size.x * 0.5) / self.size.x).clamp(0.0, 1.0);
        let v = ((z + self.size.y * 0.5) / self.size.y).clamp(0.0, 1.0);
        (u * last, v * last)
    }

    fn height_grid(&self, gx: f32, gz: f32) -> f32 {
        let (x0, z0, fx, fz) = self.grid_cell(gx, gz);
        let r = self.resolution;
        let h00 = self.heights[z0 * r + x0];
        let h10 = self.heights[z0 * r + x0 + 1];
        let h01 = self.heights[(z0 + 1) * r + x0];
        let h11 = self.heights[(z0 + 1) * r + x0 + 1];
        (h00 * (1.0 - fx) + h10 * fx) * (1.0 - fz) + (h01 * (1.0 - fx) + h11 * fx) * fz
    }

    fn height_index(&self, gx: usize, gz: usize) -> f32 {
        self.heights[gz * self.resolution + gx]
    }

    /// Integer cell and the fraction inside it, clamped to the valid range.
    fn grid_cell(&self, gx: f32, gz: f32) -> (usize, usize, f32, f32) {
        let last = (self.resolution - 1) as f32;
        let gx = gx.clamp(0.0, last);
        let gz = gz.clamp(0.0, last);
        let x0 = (gx.floor() as usize).min(self.resolution - 2);
        let z0 = (gz.floor() as usize).min(self.resolution - 2);
        (x0, z0, gx - x0 as f32, gz - z0 as f32)
    }

    fn normal_grid(&self, gx: usize, gz: usize) -> Vec3 {
        let last = self.resolution - 1;
        let xm = gx.saturating_sub(1);
        let xp = (gx + 1).min(last);
        let zm = gz.saturating_sub(1);
        let zp = (gz + 1).min(last);
        let cell = cell_size(self.size, self.resolution);
        let dx = (self.height_index(xp, gz) - self.height_index(xm, gz)) / ((xp - xm).max(1) as f32 * cell.x);
        let dz = (self.height_index(gx, zp) - self.height_index(gx, zm)) / ((zp - zm).max(1) as f32 * cell.y);
        Vec3::new(-dx, 1.0, -dz).normalize_or(Vec3::Y)
    }
}

/// Terrain collection of a [`World`]. Ids are stable until [`Terrains::clear`] (a restart).
#[derive(Debug, Default)]
pub struct Terrains {
    entries: Vec<Option<Terrain>>,
}

impl Terrains {
    pub fn add(&mut self, terrain: Terrain) -> TerrainId {
        self.entries.push(Some(terrain));
        TerrainId(self.entries.len() as u32 - 1)
    }

    pub fn get(&self, id: TerrainId) -> Option<&Terrain> {
        self.entries.get(id.0 as usize).and_then(Option::as_ref)
    }

    pub fn get_mut(&mut self, id: TerrainId) -> Option<&mut Terrain> {
        self.entries.get_mut(id.0 as usize).and_then(Option::as_mut)
    }

    pub fn version(&self, id: TerrainId) -> Option<u64> {
        self.get(id).map(Terrain::version)
    }

    pub fn len(&self) -> usize {
        self.entries.iter().filter(|t| t.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = (TerrainId, &Terrain)> {
        self.entries.iter().enumerate().filter_map(|(i, t)| t.as_ref().map(|t| (TerrainId(i as u32), t)))
    }

    /// Drops every terrain (a restart).
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

fn cell_size(size: Vec2, resolution: usize) -> Vec2 {
    size / (resolution - 1) as f32
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < f32::EPSILON {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn normalize_weights(mut w: [f32; 4], count: usize) -> [f32; 4] {
    for value in w.iter_mut().skip(count) {
        *value = 0.0;
    }
    let sum: f32 = w.iter().take(count).sum();
    if sum <= 1e-6 {
        let mut fallback = [0.0; 4];
        fallback[0] = 1.0;
        return fallback;
    }
    for value in w.iter_mut().take(count) {
        *value /= sum;
    }
    w
}

impl World {
    /// Creates a terrain, its chunk objects and its stateless heightfield collider. The grid is
    /// checked here; an invalid spec is an error and nothing is added.
    pub fn create_terrain(&mut self, mut spec: TerrainSpec) -> Result<TerrainId, String> {
        if !spec.size.x.is_finite() || !spec.size.y.is_finite() || spec.size.x <= 0.0 || spec.size.y <= 0.0 {
            return Err(format!("terrain size must be two positive finite numbers, got ({}, {})", spec.size.x, spec.size.y));
        }
        if !(2..=MAX_RESOLUTION).contains(&spec.resolution) {
            return Err(format!("terrain resolution must be 2..={MAX_RESOLUTION}, got {}", spec.resolution));
        }
        if !spec.max_height.is_finite() || spec.max_height <= 0.0 {
            return Err(format!("terrain max_height must be a positive finite number, got {}", spec.max_height));
        }
        let samples = spec.resolution * spec.resolution;
        if spec.heights.len() != samples {
            return Err(format!("terrain needs {} x {} = {samples} heights, got {}", spec.resolution, spec.resolution, spec.heights.len()));
        }
        if !spec.heights.iter().all(|h| h.is_finite()) {
            return Err("terrain heights must be finite numbers".into());
        }
        if spec.layers.is_empty() || spec.layers.len() > 4 {
            return Err(format!("terrain needs 1..=4 layers, got {}", spec.layers.len()));
        }
        for (i, layer) in spec.layers.iter_mut().enumerate() {
            if !layer.tiling.is_finite() || layer.tiling <= 0.0 {
                return Err(format!("terrain layer {i}: tiling must be a positive number of metres, got {}", layer.tiling));
            }
            layer.tiling = layer.tiling.max(0.01);
        }
        if let Some(splat) = &spec.splat {
            splat.validate().map_err(|e| format!("terrain splat: {e}"))?;
        }
        let limit = spec.max_height;
        for h in &mut spec.heights {
            *h = h.clamp(-limit, limit);
        }

        let id = self.terrains.add(Terrain::new(spec));
        let root = self.scene.add(Object { name: "Terrain".into(), transient: true, ..Object::empty() });
        let collider = {
            let mut object = Object { name: "Terrain collider".into(), transient: true, ..Object::empty() };
            object.body = Some(Body::new(BodyKind::Static));
            object.terrain = Some(id);
            self.scene.add(object)
        };
        if let Some(terrain) = self.terrains.get_mut(id) {
            terrain.root = Some(root);
            terrain.collider = Some(collider);
        }
        self.plan_terrain_chunks(id);
        let count = self.terrains.get(id).map_or(0, |t| t.chunks.len());
        for i in 0..count {
            self.refresh_terrain_chunk(id, i, true)?;
        }
        Ok(id)
    }

    /// Sets the height at a world XZ point (and within `radius` metres of it) by `delta`, with a smooth
    /// falloff. Rebuilds the meshes, baked textures and (via `Terrain::version`) the collider of every
    /// touched chunk. Returns the number of chunks rebuilt.
    pub fn set_terrain_height(&mut self, id: TerrainId, x: f32, z: f32, radius: f32, delta: f32) -> Result<usize, String> {
        if !x.is_finite() || !z.is_finite() {
            return Err(format!("terrain position must be finite, got ({x}, {z})"));
        }
        if !radius.is_finite() || radius <= 0.0 {
            return Err(format!("terrain sculpt radius must be positive, got {radius}"));
        }
        if !delta.is_finite() {
            return Err(format!("terrain sculpt delta must be finite, got {delta}"));
        }
        let Some(terrain) = self.terrains.get_mut(id) else {
            return Err("terrain was destroyed (the world was reset?)".into());
        };
        let cell = cell_size(terrain.size, terrain.resolution);
        let last = terrain.resolution - 1;
        let cx = (x + terrain.size.x * 0.5) / cell.x;
        let cz = (z + terrain.size.y * 0.5) / cell.y;
        let rx = radius / cell.x;
        let rz = radius / cell.y;
        let x_start = ((cx - rx).floor() as isize).clamp(0, last as isize) as usize;
        let x_end = ((cx + rx).ceil() as isize).clamp(0, last as isize) as usize;
        let z_start = ((cz - rz).floor() as isize).clamp(0, last as isize) as usize;
        let z_end = ((cz + rz).ceil() as isize).clamp(0, last as isize) as usize;
        let limit = terrain.max_height;
        for gz in z_start..=z_end {
            for gx in x_start..=x_end {
                let dx = (gx as f32 - cx) * cell.x;
                let dz = (gz as f32 - cz) * cell.y;
                let d = (dx * dx + dz * dz).sqrt();
                if d > radius {
                    continue;
                }
                let falloff = smoothstep(0.0, 1.0, 1.0 - d / radius);
                let h = &mut terrain.heights[gz * terrain.resolution + gx];
                *h = (*h + delta * falloff).clamp(-limit, limit);
            }
        }
        // The cell range maps to chunk ranges. The last (short) chunk is included by clamping.
        let (chunk_x0, chunk_z0, chunk_x1, chunk_z1) = {
            let chunk_of = |g: usize, cells: usize| g.min(cells.saturating_sub(1)) / CHUNK_CELLS;
            let cx0 = chunk_of(x_start, last);
            let cx1 = chunk_of(x_end, last);
            let cz0 = chunk_of(z_start, last);
            let cz1 = chunk_of(z_end, last);
            (cx0, cz0, cx1, cz1)
        };
        let per_row = last.div_ceil(CHUNK_CELLS);
        let mut rebuilt = 0;
        let mut indices = Vec::new();
        for cz in chunk_z0..=chunk_z1 {
            for cx in chunk_x0..=chunk_x1 {
                indices.push(cz * per_row + cx);
            }
        }
        for index in indices {
            if self.refresh_terrain_chunk(id, index, false).is_ok() {
                rebuilt += 1;
            }
        }
        if let Some(terrain) = self.terrains.get_mut(id) {
            terrain.version = terrain.version.wrapping_add(1).max(1);
        }
        // The heightfield collider is rebuilt by the next physics sync, which skips work when nothing in the scene
        // changed: new heights are a change it must not skip.
        crate::physics::invalidate_sync(self);
        Ok(rebuilt)
    }
}

// The chunk planning and rebuilding methods are separate so `create_terrain` stays readable.

impl World {
    fn plan_terrain_chunks(&mut self, id: TerrainId) {
        let Some(terrain) = self.terrains.get_mut(id) else { return };
        let cells = terrain.resolution - 1;
        terrain.chunks.clear();
        for z0 in (0..cells).step_by(CHUNK_CELLS) {
            for x0 in (0..cells).step_by(CHUNK_CELLS) {
                let mut chunk = Chunk::empty();
                chunk.x0 = x0;
                chunk.z0 = z0;
                chunk.cells_x = CHUNK_CELLS.min(cells - x0);
                chunk.cells_z = CHUNK_CELLS.min(cells - z0);
                terrain.chunks.push(chunk);
            }
        }
    }

    fn refresh_terrain_chunk(&mut self, id: TerrainId, index: usize, create: bool) -> Result<(), String> {
        let Some(terrain) = self.terrains.get(id) else {
            return Err("terrain was destroyed (the world was reset?)".into());
        };
        let Some(chunk) = terrain.chunks.get(index) else {
            return Err(format!("terrain has no chunk {index}"));
        };
        let baked = bake_chunk(terrain, &self.assets, chunk);
        let meshes: Vec<MeshData> = (0..CHUNK_LODS).map(|lod| build_chunk_mesh(terrain, chunk, 1 << lod)).collect();
        let lod0_bounds = meshes[0].bounds();
        let albedo = if create || chunk.albedo.0 == u32::MAX {
            self.assets.add_texture(baked.albedo)
        } else {
            self.assets.update_texture(chunk.albedo, baked.albedo);
            chunk.albedo
        };
        let normal = if create || chunk.normal.0 == u32::MAX {
            self.assets.add_texture(baked.normal)
        } else {
            self.assets.update_texture(chunk.normal, baked.normal);
            chunk.normal
        };
        let mut mesh_ids = chunk.meshes;
        for (lod, mesh) in meshes.into_iter().enumerate() {
            if create || mesh_ids[lod].0 == u32::MAX {
                mesh_ids[lod] = self.assets.add_mesh(mesh);
            } else {
                self.assets.update_mesh_vertices(mesh_ids[lod], mesh.vertices);
            }
        }
        let center = chunk.center(terrain.size, terrain.resolution);
        let root = terrain.root;
        let object_id = chunk.object;
        if create || object_id.is_none() {
            let mut object = Object { name: format!("Terrain chunk {} {}", chunk.x0, chunk.z0), transient: true, ..Object::empty() };
            object.transform.position = Vec3::new(center.x, 0.0, center.y);
            object.mesh = Some(mesh_ids[0]);
            object.lod = [(LOD_DISTANCES[0], mesh_ids[1]), (LOD_DISTANCES[1], mesh_ids[2])].to_vec();
            object.material = Material::color(Color::WHITE).with_texture(albedo).with_normal_map(Some(normal)).with_double_sided(true);
            object.local_bounds = lod0_bounds;
            object.parent = root;
            object.terrain = Some(id);
            let made = self.scene.add(object);
            if let Some(terrain) = self.terrains.get_mut(id)
                && let Some(chunk) = terrain.chunks.get_mut(index)
            {
                chunk.object = Some(made);
                chunk.meshes = mesh_ids;
                chunk.albedo = albedo;
                chunk.normal = normal;
            }
        } else if let Some(object_id) = object_id {
            if let Some(object) = self.scene.get_mut(object_id) {
                object.mesh = Some(mesh_ids[0]);
                object.local_bounds = lod0_bounds;
                object.material.texture = Some(albedo);
                object.material.normal_map = Some(normal);
            }
            if let Some(terrain) = self.terrains.get_mut(id)
                && let Some(chunk) = terrain.chunks.get_mut(index)
            {
                chunk.meshes = mesh_ids;
                chunk.albedo = albedo;
                chunk.normal = normal;
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------- mesh building

fn build_chunk_mesh(terrain: &Terrain, chunk: &Chunk, step: usize) -> MeshData {
    let step = step.max(1);
    let nx = chunk.cells_x.div_ceil(step);
    let nz = chunk.cells_z.div_ceil(step);
    let row = nx + 1;
    let cell = cell_size(terrain.size, terrain.resolution);
    let center = chunk.center(terrain.size, terrain.resolution);
    let (min_h, max_h) = chunk_height_range(terrain, chunk);
    // Reach below the lowest surface point (not just below the highest) so a neighbour at any LOD and
    // height cannot peek through the seam.
    let skirt_depth = (max_h - min_h) + MIN_SKIRT;

    let mut mesh = MeshData { shape: ShapeHint::Custom, ..MeshData::default() };
    mesh.vertices.reserve((row) * (nz + 1) + 2 * (row + nz + 1));
    // The baked chunk texture is clamped by its edge texels, so the UVs stop half a texel short of 0 and
    // 1: sampling the border with a repeat would otherwise blend in the opposite edge of the chunk.
    let inset = 0.5 / CHUNK_TEXTURE_SIZE as f32;
    let span = 1.0 - 2.0 * inset;
    let mut grid_gx = Vec::with_capacity(row);
    let mut grid_gz = Vec::with_capacity(nz + 1);
    for i in 0..=nx {
        grid_gx.push(chunk.x0 + (i * step).min(chunk.cells_x));
    }
    for j in 0..=nz {
        grid_gz.push(chunk.z0 + (j * step).min(chunk.cells_z));
    }
    for &gz in &grid_gz {
        for &gx in &grid_gx {
            let world = Vec3::new(
                -terrain.size.x * 0.5 + gx as f32 * cell.x,
                terrain.height_index(gx, gz),
                -terrain.size.y * 0.5 + gz as f32 * cell.y,
            );
            let local = Vec3::new(world.x - center.x, world.y, world.z - center.y);
            let tu = (gx.saturating_sub(chunk.x0)) as f32 / chunk.cells_x as f32;
            let tv = (gz.saturating_sub(chunk.z0)) as f32 / chunk.cells_z as f32;
            let uv = [inset + tu * span, inset + tv * span];
            mesh.vertices.push(Vertex::new(local, terrain.normal_grid(gx, gz), uv));
        }
    }
    for j in 0..nz {
        for i in 0..nx {
            let a = (j * row + i) as u32;
            let b = a + row as u32;
            // Counter-clockwise seen from above (+Y).
            mesh.indices.extend([a, b + 1, a + 1, a, b, b + 1]);
        }
    }
    add_skirts(&mut mesh, row, nz, skirt_depth);
    mesh
}

fn chunk_height_range(terrain: &Terrain, chunk: &Chunk) -> (f32, f32) {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for gz in chunk.z0..=chunk.z0 + chunk.cells_z {
        for gx in chunk.x0..=chunk.x0 + chunk.cells_x {
            let h = terrain.height_index(gx, gz);
            min = min.min(h);
            max = max.max(h);
        }
    }
    (min, max)
}

/// Drops a vertical skirt from every border vertex so a neighbour at another LOD cannot show a crack.
fn add_skirts(mesh: &mut MeshData, row: usize, nz: usize, depth: f32) {
    let last_col = row - 1;
    let mut skirt_of = vec![None; row * (nz + 1)];
    let mut edges: Vec<(u32, u32)> = Vec::new();
    // Top and bottom edges.
    for i in 0..last_col {
        edges.push((i as u32, (i + 1) as u32));
        let base = nz * row;
        edges.push(((base + i) as u32, (base + i + 1) as u32));
    }
    // Left and right edges.
    for j in 0..nz {
        edges.push(((j * row) as u32, ((j + 1) * row) as u32));
        edges.push(((j * row + last_col) as u32, ((j + 1) * row + last_col) as u32));
    }
    let mut add_skirt = |mesh: &mut MeshData, main: u32| -> u32 {
        if let Some(existing) = skirt_of[main as usize] {
            return existing;
        }
        let mut v = mesh.vertices[main as usize];
        v.position[1] -= depth;
        let made = mesh.vertices.len() as u32;
        mesh.vertices.push(v);
        skirt_of[main as usize] = Some(made);
        made
    };
    for (a, b) in edges {
        let sa = add_skirt(mesh, a);
        let sb = add_skirt(mesh, b);
        mesh.indices.extend([a, b, sa, b, sb, sa]);
    }
}

// ------------------------------------------------------------------------- layer baking

struct Baked {
    albedo: ImageData,
    normal: ImageData,
}

fn bake_chunk(terrain: &Terrain, assets: &Assets, chunk: &Chunk) -> Baked {
    let layer_images: Vec<Option<ImageData>> = terrain.layers.iter().map(|l| assets.texture(l.texture).cloned()).collect();
    let normal_images: Vec<Option<ImageData>> =
        terrain.layers.iter().map(|l| l.normal_map.and_then(|t| assets.texture(t).cloned())).collect();
    let size = CHUNK_TEXTURE_SIZE;
    let cell = cell_size(terrain.size, terrain.resolution);
    let x_start = -terrain.size.x * 0.5 + chunk.x0 as f32 * cell.x;
    let z_start = -terrain.size.y * 0.5 + chunk.z0 as f32 * cell.y;
    let width = chunk.cells_x as f32 * cell.x;
    let depth = chunk.cells_z as f32 * cell.y;
    let mut albedo = Vec::with_capacity((size * size * 4) as usize);
    let mut normal = Vec::with_capacity((size * size * 4) as usize);
    for texel_z in 0..size {
        let v = (texel_z as f32 + 0.5) / size as f32;
        let z = z_start + v * depth;
        for texel_x in 0..size {
            let u = (texel_x as f32 + 0.5) / size as f32;
            let x = x_start + u * width;
            let y = terrain.height(x, z);
            let n = terrain.normal(x, z);
            let weights = layer_weights(terrain, x, z, y, n);
            let mut color = [0.0f32; 3];
            let mut tangent = Vec3::ZERO;
            for (i, weight) in weights.iter().enumerate() {
                if *weight <= 0.0 {
                    continue;
                }
                if let Some(image) = &layer_images[i] {
                    let c = triplanar_color(image, terrain.layers[i].tiling, x, y, z, n);
                    for k in 0..3 {
                        color[k] += c[k] * weight;
                    }
                } else {
                    for c in &mut color {
                        *c += *weight;
                    }
                }
                if let Some(image) = &normal_images[i] {
                    tangent += triplanar_normal(image, terrain.layers[i].tiling, x, y, z, n) * *weight;
                }
            }
            albedo.extend([to_u8(color[0]), to_u8(color[1]), to_u8(color[2]), 255]);
            let tangent = tangent.normalize_or(Vec3::Z);
            normal.extend([to_u8(tangent.x * 0.5 + 0.5), to_u8(tangent.y * 0.5 + 0.5), to_u8(tangent.z * 0.5 + 0.5), 255]);
        }
    }
    Baked {
        albedo: ImageData { width: size, height: size, pixels: albedo },
        normal: ImageData { width: size, height: size, pixels: normal },
    }
}

fn layer_weights(terrain: &Terrain, x: f32, z: f32, y: f32, normal: Vec3) -> [f32; 4] {
    let count = terrain.layers.len().min(4);
    if count == 1 {
        return [1.0, 0.0, 0.0, 0.0];
    }
    if let Some(splat) = &terrain.splat {
        let u = ((x + terrain.size.x * 0.5) / terrain.size.x).clamp(0.0, 1.0);
        let v = ((z + terrain.size.y * 0.5) / terrain.size.y).clamp(0.0, 1.0);
        let p = sample_image(splat, u, v, false);
        return normalize_weights([p[0], p[1], p[2], p[3]], count);
    }
    // Each rule fully covers the base layer where it applies (steep rock, high ground, a lake bed), so a
    // four-layer terrain shows its layers instead of a green tint everywhere.
    let slope = 1.0 - normal.y.abs().clamp(0.0, 1.0);
    let height = (y / terrain.max_height).clamp(0.0, 1.0);
    let mut w = [0.0; 4];
    w[1] = if count > 1 { 0.95 * smoothstep(0.20, 0.45, slope) } else { 0.0 };
    w[2] = if count > 2 { smoothstep(0.55, 0.80, height) } else { 0.0 };
    // The fourth layer is a lake bed: full below 15% of the height range and gone at sea level, so a
    // flat terrain at 0 m keeps its grass.
    w[3] = if count > 3 { 1.0 - smoothstep(-0.15 * terrain.max_height, 0.0, y) } else { 0.0 };
    w[0] = 1.0 - w[1].max(w[2]).max(w[3]);
    normalize_weights(w, count)
}

fn triplanar_color(image: &ImageData, tiling: f32, x: f32, y: f32, z: f32, normal: Vec3) -> [f32; 3] {
    let mut weights = [normal.x * normal.x, normal.y * normal.y, normal.z * normal.z];
    let sum = weights.iter().sum::<f32>().max(1e-6);
    for w in &mut weights {
        *w /= sum;
    }
    let px = sample_image(image, x / tiling, y / tiling, true);
    let py = sample_image(image, x / tiling, z / tiling, true);
    let pz = sample_image(image, z / tiling, y / tiling, true);
    let mut color = [0.0; 3];
    for k in 0..3 {
        color[k] = px[k] * weights[0] + py[k] * weights[1] + pz[k] * weights[2];
    }
    color
}

fn triplanar_normal(image: &ImageData, tiling: f32, x: f32, y: f32, z: f32, normal: Vec3) -> Vec3 {
    let mut weights = [normal.x * normal.x, normal.y * normal.y, normal.z * normal.z];
    let sum = weights.iter().sum::<f32>().max(1e-6);
    for w in &mut weights {
        *w /= sum;
    }
    let decode = |p: [f32; 4]| Vec3::new(p[0] * 2.0 - 1.0, p[1] * 2.0 - 1.0, p[2] * 2.0 - 1.0);
    let px = decode(sample_image(image, x / tiling, y / tiling, true));
    let py = decode(sample_image(image, x / tiling, z / tiling, true));
    let pz = decode(sample_image(image, z / tiling, y / tiling, true));
    let n = px * weights[0] + py * weights[1] + pz * weights[2];
    if n.length_squared() < 1e-8 { Vec3::Z } else { n.normalize() }
}

fn sample_image(image: &ImageData, u: f32, v: f32, wrap: bool) -> [f32; 4] {
    if image.width == 0 || image.height == 0 || image.pixels.len() < 4 {
        return [1.0, 1.0, 1.0, 1.0];
    }
    let w = image.width as i64;
    let h = image.height as i64;
    let mut x = u * image.width as f32;
    let mut y = v * image.height as f32;
    if wrap {
        x = x.rem_euclid(image.width as f32);
        y = y.rem_euclid(image.height as f32);
    } else {
        x = x.clamp(0.0, (image.width - 1) as f32);
        y = y.clamp(0.0, (image.height - 1) as f32);
    }
    let x0 = x.floor() as i64;
    let y0 = y.floor() as i64;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let at = |px: i64, py: i64| -> [f32; 4] {
        let px = if wrap { px.rem_euclid(w) } else { px.clamp(0, w - 1) };
        let py = if wrap { py.rem_euclid(h) } else { py.clamp(0, h - 1) };
        let i = (py as usize * image.width as usize + px as usize) * 4;
        [
            image.pixels[i] as f32 / 255.0,
            image.pixels[i + 1] as f32 / 255.0,
            image.pixels[i + 2] as f32 / 255.0,
            image.pixels[i + 3] as f32 / 255.0,
        ]
    };
    let p00 = at(x0, y0);
    let p10 = at(x0 + 1, y0);
    let p01 = at(x0, y0 + 1);
    let p11 = at(x0 + 1, y0 + 1);
    let mut out = [0.0; 4];
    for k in 0..4 {
        let top = p00[k] * (1.0 - fx) + p10[k] * fx;
        let bottom = p01[k] * (1.0 - fx) + p11[k] * fx;
        out[k] = top * (1.0 - fy) + bottom * fy;
    }
    out
}

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

// ------------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::ImageData;

    fn texture(world: &mut World, color: [u8; 4]) -> TextureId {
        world.assets.add_texture(ImageData::solid(Color::rgba(
            color[0] as f32 / 255.0,
            color[1] as f32 / 255.0,
            color[2] as f32 / 255.0,
            color[3] as f32 / 255.0,
        )))
    }

    fn checker_texture(world: &mut World) -> TextureId {
        world.assets.add_texture(ImageData::checker(8, 4, Color::rgba(0.25, 0.55, 0.3, 1.0), Color::rgba(0.8, 0.7, 0.45, 1.0)))
    }

    fn bumpy_spec(world: &mut World, resolution: usize) -> TerrainSpec {
        // A checker (not a solid colour) so re-baking after a sculpt produces different pixels.
        let tex = checker_texture(world);
        let mut spec = TerrainSpec::flat(Vec2::new(64.0, 64.0), resolution, 20.0, tex);
        for z in 0..resolution {
            for x in 0..resolution {
                let fx = x as f32 / (resolution - 1) as f32;
                let fz = z as f32 / (resolution - 1) as f32;
                spec.heights[z * resolution + x] = (fx * 6.0).sin() * 2.0 + fz * 3.0;
            }
        }
        spec
    }

    #[test]
    fn height_is_bilinear_and_clamped_at_the_edge() {
        let mut world = World::new();
        let tex = texture(&mut world, [255, 255, 255, 255]);
        let mut spec = TerrainSpec::flat(Vec2::new(4.0, 4.0), 3, 10.0, tex);
        // corners: (-2,-2)=0, (2,-2)=2, (-2,2)=4, (2,2)=6
        spec.heights = vec![0.0, 2.0, 4.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0];
        // A 3 x 3 grid over 4 m has 2 m cells; sample the middle of the first cell.
        spec.heights[0] = 0.0;
        spec.heights[1] = 0.0;
        spec.heights[2] = 0.0;
        spec.heights[3] = 0.0;
        spec.heights[4] = 4.0;
        spec.heights[5] = 4.0;
        spec.heights[6] = 0.0;
        spec.heights[7] = 0.0;
        spec.heights[8] = 0.0;
        let id = world.create_terrain(spec).unwrap();
        let t = world.terrains.get(id).unwrap();
        assert_eq!(t.height(0.0, 0.0), 4.0);
        assert!((t.height(-1.0, 0.0) - 2.0).abs() < 1e-5);
        assert_eq!(t.height(-2.0, 0.0), 0.0, "the left edge is the nearest sample");
        assert_eq!(t.height(2.0, 0.0), 4.0, "the right edge is the nearest sample");
        assert_eq!(t.height(-100.0, -100.0), 0.0);
        // The height rises with x, so the normal tilts towards -x and still points up.
        let n = t.normal(0.0, 0.0);
        assert!(n.y > 0.0 && n.x < 0.0, "normal {n:?} tilts uphill");
    }

    #[test]
    fn chunk_borders_use_the_same_global_heights() {
        let mut world = World::new();
        let spec = bumpy_spec(&mut world, 65);
        let id = world.create_terrain(spec).unwrap();
        let t = world.terrains.get(id).unwrap();
        assert_eq!(t.chunks.len(), 4, "64 m at 32 m per chunk");
        // `build_chunk_mesh` pushes the grid first and the skirt duplicates after it; only the grid
        // lies on the surface.
        let grid = (CHUNK_CELLS + 1) * (CHUNK_CELLS + 1);
        let lookup = |mesh: &MeshData, object: ObjectId, world: &World| {
            let origin = world.scene[object].transform.position;
            mesh.vertices.iter().take(grid).map(|v| Vec3::from_array(v.position) + Vec3::new(origin.x, 0.0, origin.z)).collect::<Vec<_>>()
        };
        let left = &t.chunks[0];
        let right = &t.chunks[1];
        let left_mesh = world.assets.mesh(left.meshes[0]).unwrap().clone();
        let right_mesh = world.assets.mesh(right.meshes[0]).unwrap().clone();
        let left_points = lookup(&left_mesh, left.object.unwrap(), &world);
        let right_points = lookup(&right_mesh, right.object.unwrap(), &world);
        for p in left_points.iter().chain(right_points.iter()) {
            assert!((p.y - t.height(p.x, p.z)).abs() < 1e-4, "vertex {p:?} is off the sampled surface");
        }
        let border = 0.0;
        let l = left_points.iter().find(|p| (p.x - border).abs() < 1e-4).unwrap();
        let r = right_points.iter().find(|p| (p.x - border).abs() < 1e-4).unwrap();
        assert!((l.y - r.y).abs() < 1e-5, "neighbours agree on the seam: {} vs {}", l.y, r.y);
    }

    #[test]
    fn every_lod_has_a_skirt_below_the_surface() {
        let mut world = World::new();
        let spec = bumpy_spec(&mut world, 65);
        let id = world.create_terrain(spec).unwrap();
        let t = world.terrains.get(id).unwrap();
        let chunk = &t.chunks[0];
        let lod0 = world.assets.mesh(chunk.meshes[0]).unwrap();
        let lod1 = world.assets.mesh(chunk.meshes[1]).unwrap();
        assert!(lod1.vertices.len() < lod0.vertices.len(), "LOD 1 has fewer grid vertices");
        let (min, max) = chunk_height_range(t, chunk);
        let lowest = lod1.vertices.iter().map(|v| v.position[1]).fold(f32::INFINITY, f32::min);
        assert!(lowest <= min - MIN_SKIRT + 1e-4, "skirt reaches below the lowest height: {lowest} vs {min}");
        assert!(max - min > 0.0);
        // The coarse grid vertices still sit exactly on the sampled surface (only the skirt leaves it).
        // `build_chunk_mesh` pushes the `(nx + 1) * (nz + 1)` grid vertices before the skirt duplicates.
        let grid = (CHUNK_CELLS / 2 + 1) * (CHUNK_CELLS / 2 + 1);
        let origin = world.scene[chunk.object.unwrap()].transform.position;
        let surface = lod1.vertices.iter().take(grid).all(|v| {
            let p = Vec3::from_array(v.position) + Vec3::new(origin.x, 0.0, origin.z);
            (p.y - t.height(p.x, p.z)).abs() < 1e-4
        });
        assert!(surface, "the LOD 1 grid samples the same height function");
        assert!(
            lod0.vertices.iter().all(|v| v.uv[0] > 0.0 && v.uv[0] < 1.0 && v.uv[1] > 0.0 && v.uv[1] < 1.0),
            "chunk UVs stay half a texel inside the baked texture so the edges do not wrap"
        );
    }

    #[test]
    fn sculpting_changes_the_mesh_texture_and_version() {
        let mut world = World::new();
        let spec = bumpy_spec(&mut world, 65);
        let id = world.create_terrain(spec).unwrap();
        let before_version = world.terrains.get(id).unwrap().version();
        let chunk = world.terrains.get(id).unwrap().chunks[0].clone();
        let before_y = world.terrains.get(id).unwrap().height(-28.0, -28.0);
        let before_vertex = world.assets.mesh(chunk.meshes[0]).unwrap().vertices[0].position;
        let before_pixels = world.assets.texture(chunk.albedo).unwrap().pixels.clone();
        let rebuilt = world.set_terrain_height(id, -28.0, -28.0, 6.0, 3.0).unwrap();
        assert!(rebuilt >= 1);
        let after = world.terrains.get(id).unwrap();
        assert!(after.version() > before_version);
        assert!(after.height(-28.0, -28.0) > before_y);
        assert_ne!(world.assets.mesh(chunk.meshes[0]).unwrap().vertices[0].position, before_vertex);
        assert_ne!(world.assets.texture(chunk.albedo).unwrap().pixels, before_pixels);
        assert!(world.scene[chunk.object.unwrap()].local_bounds.min.y < world.scene[chunk.object.unwrap()].local_bounds.max.y);
    }

    #[test]
    fn splat_weights_pick_layers() {
        let mut world = World::new();
        let tex = texture(&mut world, [255, 0, 0, 255]);
        let mut spec = TerrainSpec::flat(Vec2::new(8.0, 8.0), 5, 10.0, tex);
        spec.layers = vec![TerrainLayer::new(tex), TerrainLayer::new(tex), TerrainLayer::new(tex), TerrainLayer::new(tex)];
        let mut splat = ImageData::solid(Color::rgba(0.0, 0.0, 0.0, 1.0));
        splat.pixels = vec![0, 0, 0, 255];
        spec.splat = Some(splat);
        let id = world.create_terrain(spec).unwrap();
        let t = world.terrains.get(id).unwrap();
        assert_eq!(layer_weights(t, 0.0, 0.0, 0.0, Vec3::Y), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn slope_and_height_rules_pick_the_upper_layers() {
        let mut world = World::new();
        let tex = texture(&mut world, [255, 255, 255, 255]);
        let mut spec = TerrainSpec::flat(Vec2::new(8.0, 8.0), 5, 20.0, tex);
        spec.layers = (0..4).map(|_| TerrainLayer::new(tex)).collect();
        let id = world.create_terrain(spec).unwrap();
        let t = world.terrains.get(id).unwrap();
        // Flat ground at sea level is the base layer.
        assert_eq!(layer_weights(t, 0.0, 0.0, 0.0, Vec3::Y), [1.0, 0.0, 0.0, 0.0]);
        // A 20-degree face is rock, and it covers the base.
        let steep = Vec3::new(1.0, 0.35, 0.0).normalize();
        let w = layer_weights(t, 0.0, 0.0, 0.0, steep);
        assert!(w[1] > 0.9 && w[0] < 0.1, "rock on a slope: {w:?}");
        // High ground is the pale layer.
        let w = layer_weights(t, 0.0, 0.0, 18.0, Vec3::Y);
        assert!(w[2] > 0.9, "pale high ground: {w:?}");
        // A lake bed is the fourth layer, with no grass left.
        let w = layer_weights(t, 0.0, 0.0, -18.0, Vec3::Y);
        assert!(w[3] > 0.99 && w[0] == 0.0, "lake bed: {w:?}");
    }

    #[test]
    fn invalid_specs_are_errors() {
        let mut world = World::new();
        let tex = texture(&mut world, [255, 255, 255, 255]);
        let mut spec = TerrainSpec::flat(Vec2::new(8.0, 8.0), 5, 10.0, tex);
        spec.heights.pop();
        assert!(world.create_terrain(spec).unwrap_err().contains("heights"));
        assert!(world.terrains.is_empty());
    }
}
