use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::color::Color;
use crate::mesh::{Aabb, MeshData, Vertex};
use crate::mesh_source::MeshSource;
use crate::model::{ModelData, ModelId};
use crate::shader::{ShaderData, ShaderId};

/// Handle to a mesh stored in [`Assets`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeshId(pub u32);

/// Handle to a texture stored in [`Assets`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub u32);

/// Handle to a cubemap (six square faces) stored in [`Assets`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CubemapId(pub u32);

/// Cube faces in GPU layer order.
pub const CUBE_FACES: [&str; 6] = ["+X", "-X", "+Y", "-Y", "+Z", "-Z"];

/// Largest accepted image side in pixels (a 16384 x 16384 RGBA8 image is 1 GiB).
pub const MAX_IMAGE_SIDE: u32 = 16384;

/// RGBA8 image in sRGB space.
///
/// The fields are public for convenience, so every consumer (GPU upload, [`ImageData::save_png`], icons)
/// calls [`ImageData::validate`] first. Build images with [`ImageData::try_new`] when the size is not trusted.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl ImageData {
    /// Byte length of a `width` x `height` RGBA8 image, or `None` if a side is over [`MAX_IMAGE_SIDE`] or the size overflows.
    pub fn byte_len(width: u32, height: u32) -> Option<usize> {
        if width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
            return None;
        }
        (width as usize).checked_mul(height as usize)?.checked_mul(4)
    }

    /// Checked constructor: sides within [`MAX_IMAGE_SIDE`] and `pixels.len() == width * height * 4`.
    pub fn try_new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, String> {
        let image = Self { width, height, pixels };
        image.validate()?;
        Ok(image)
    }

    /// Fails when the pixel buffer does not match the size (or the size is over the limit).
    pub fn validate(&self) -> Result<(), String> {
        let Some(expected) = Self::byte_len(self.width, self.height) else {
            return Err(format!("image {}x{} is too large (max side {MAX_IMAGE_SIDE})", self.width, self.height));
        };
        if self.pixels.len() != expected {
            return Err(format!("image {}x{} needs {expected} bytes of RGBA pixels, got {}", self.width, self.height, self.pixels.len()));
        }
        Ok(())
    }

    /// Like [`ImageData::try_new`] but panics on a mismatch (for sizes the caller computed itself).
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        match Self::try_new(width, height, pixels) {
            Ok(image) => image,
            Err(e) => panic!("ImageData::new: {e}"),
        }
    }

    /// 1x1 image of one color.
    pub fn solid(color: Color) -> Self {
        Self::new(1, 1, color.to_rgba8().to_vec())
    }

    /// Checkerboard: `size` pixels wide, `cells` squares per side.
    pub fn checker(size: u32, cells: u32, a: Color, b: Color) -> Self {
        let size = size.clamp(1, MAX_IMAGE_SIDE);
        let cell = (size / cells.max(1)).max(1);
        let (a, b) = (a.to_rgba8(), b.to_rgba8());
        let mut pixels = Vec::with_capacity(Self::byte_len(size, size).unwrap_or(0));
        for y in 0..size {
            for x in 0..size {
                pixels.extend(if ((x / cell) + (y / cell)).is_multiple_of(2) { a } else { b });
            }
        }
        Self::new(size, size, pixels)
    }

    /// Loads a PNG or JPEG file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = crate::vfs::read(path)?;
        let fail = |e: &dyn std::fmt::Display| format!("cannot load image '{}': {e}", path.display());
        Self::decode(&bytes).map_err(|e| fail(&e))
    }

    /// An encoded image (PNG, JPEG) in memory. The size is checked before any pixel memory is allocated.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
        let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
        if Self::byte_len(w, h).is_none() {
            return Err(format!("{w}x{h} is too large (max side {MAX_IMAGE_SIDE})"));
        }
        let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?.to_rgba8();
        Self::try_new(img.width(), img.height(), img.into_raw())
    }

    /// Saves as PNG, creating parent folders.
    pub fn save_png(&self, path: &Path) -> Result<(), String> {
        self.validate().map_err(|e| format!("cannot save '{}': {e}", path.display()))?;
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create '{}': {e}", dir.display()))?;
        }
        image::save_buffer_with_format(
            path,
            &self.pixels,
            self.width,
            self.height,
            image::ExtendedColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .map_err(|e| format!("cannot save '{}': {e}", path.display()))
    }

    /// The image as a PNG file in memory.
    pub fn encode_png(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let mut out = std::io::Cursor::new(Vec::new());
        image::write_buffer_with_format(
            &mut out,
            &self.pixels,
            self.width,
            self.height,
            image::ExtendedColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .map_err(|e| e.to_string())?;
        Ok(out.into_inner())
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3]]
    }
}

/// All meshes and textures of a game. Pure data: the renderer uploads new entries automatically.
#[derive(Debug, Default)]
pub struct Assets {
    meshes: Vec<(MeshData, Aabb)>,
    /// Bumped when a mesh is edited in place (renderer re-uploads it).
    mesh_versions: Vec<u64>,
    mesh_edits: u64,
    texture_edits: u64,
    /// One recipe per mesh (see [`MeshSource`]).
    mesh_sources: Vec<MeshSource>,
    /// `None`: freed.
    models: Vec<Option<ModelData>>,
    model_paths: HashMap<PathBuf, ModelId>,
    textures: Vec<ImageData>,
    texture_paths: HashMap<PathBuf, TextureId>,
    cubemaps: Vec<[ImageData; 6]>,
    cubemap_paths: HashMap<PathBuf, CubemapId>,
    /// Textures that came inside a model file, as `model.glb#index`.
    embedded: HashMap<String, TextureId>,
    /// Modification time of the files assets were loaded from (see [`Assets::reload`]).
    stamps: HashMap<PathBuf, Option<SystemTime>>,
    /// An identity per entry that survives [`Assets::reload`] (ids do not): the renderer keeps its GPU copy by it.
    mesh_uids: Vec<u64>,
    texture_uids: Vec<u64>,
    cubemap_uids: Vec<u64>,
    next_uid: u64,
    shaders: Vec<ShaderData>,
    shader_paths: HashMap<PathBuf, ShaderId>,
    generation: u64,
    /// Base folder for relative asset paths.
    pub root: PathBuf,
    /// Only paths inside [Assets::root] may be loaded (set for game scripts; see [crate::vfs::game_relative]).
    pub confine: bool,
}

impl Assets {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a mesh with no recipe ([`MeshSource::RuntimeOnly`]); use [`Assets::add_mesh_with_source`] when it has one.
    pub fn add_mesh(&mut self, mesh: MeshData) -> MeshId {
        self.add_mesh_with_source(mesh, MeshSource::RuntimeOnly)
    }

    /// Adds a mesh and remembers how it was made (the caller guarantees the recipe rebuilds the same vertices).
    pub fn add_mesh_with_source(&mut self, mesh: MeshData, source: MeshSource) -> MeshId {
        let bounds = mesh.bounds();
        self.meshes.push((mesh, bounds));
        self.mesh_versions.push(0);
        let uid = self.uid();
        self.mesh_uids.push(uid);
        self.mesh_sources.push(source);
        MeshId(self.meshes.len() as u32 - 1)
    }

    fn uid(&mut self) -> u64 {
        self.next_uid += 1;
        self.next_uid
    }

    /// Identity of a mesh / texture / cubemap across [`Assets::reload`] (0 for unknown ids).
    pub fn mesh_uid(&self, id: MeshId) -> u64 {
        self.mesh_uids.get(id.0 as usize).copied().unwrap_or(0)
    }

    pub fn texture_uid(&self, id: TextureId) -> u64 {
        self.texture_uids.get(id.0 as usize).copied().unwrap_or(0)
    }

    pub fn cubemap_uid(&self, id: CubemapId) -> u64 {
        self.cubemap_uids.get(id.0 as usize).copied().unwrap_or(0)
    }

    fn stamp(&mut self, path: &Path) {
        self.stamps.insert(path.to_path_buf(), crate::vfs::modified(path));
    }

    /// The file an asset came from is the same as when it was loaded.
    fn unchanged(&self, path: &Path) -> bool {
        self.stamps.get(path).is_some_and(|s| *s == crate::vfs::modified(path))
    }

    /// How a mesh was made. Unknown ids read as [`MeshSource::RuntimeOnly`].
    pub fn mesh_source(&self, id: MeshId) -> &MeshSource {
        self.mesh_sources.get(id.0 as usize).unwrap_or(&MeshSource::RuntimeOnly)
    }

    /// Replaces the recipe of a mesh (ignored for unknown ids).
    pub fn set_mesh_source(&mut self, id: MeshId, source: MeshSource) {
        if let Some(s) = self.mesh_sources.get_mut(id.0 as usize) {
            *s = source;
        }
    }

    pub fn mesh(&self, id: MeshId) -> Option<&MeshData> {
        self.meshes.get(id.0 as usize).map(|(m, _)| m)
    }

    pub fn mesh_bounds(&self, id: MeshId) -> Aabb {
        self.meshes.get(id.0 as usize).map(|(_, b)| *b).unwrap_or(Aabb::EMPTY)
    }

    /// Replaces a mesh's vertices (same count, e.g. skinning). The renderer re-uploads it.
    pub fn update_mesh_vertices(&mut self, id: MeshId, vertices: Vec<Vertex>) {
        let i = id.0 as usize;
        if let Some((m, b)) = self.meshes.get_mut(i) {
            m.vertices = vertices;
            *b = m.bounds();
            self.mesh_versions[i] += 1;
            self.mesh_edits += 1;
        }
    }

    /// Drops the data of a mesh made by code; objects that still use it draw nothing. The id stays taken. False for meshes
    /// that others may share (from files, primitives).
    pub fn free_mesh(&mut self, id: MeshId) -> bool {
        if self.mesh_source(id) != &MeshSource::RuntimeOnly || self.mesh(id).is_none() {
            return false;
        }
        self.drop_mesh(id);
        true
    }

    fn drop_mesh(&mut self, id: MeshId) {
        let i = id.0 as usize;
        if i < self.meshes.len() {
            self.meshes[i] = (MeshData::default(), Aabb::EMPTY);
            // Nobody finds the empty mesh by its recipe.
            self.mesh_sources[i] = MeshSource::RuntimeOnly;
            self.mesh_versions[i] += 1;
            self.mesh_edits += 1;
        }
    }

    /// Drops the pixels of a texture: what still uses it is drawn without one (white). The id stays taken; loading the file
    /// again gives a new id. False for textures inside a model (free the model) and unknown ids.
    pub fn free_texture(&mut self, id: TextureId) -> bool {
        if self.texture(id).is_none() || self.embedded.values().any(|t| *t == id) {
            return false;
        }
        self.drop_texture(id);
        true
    }

    fn drop_texture(&mut self, id: TextureId) {
        let i = id.0 as usize;
        self.textures[i] = ImageData::solid(Color::WHITE);
        self.texture_uids[i] = self.uid();
        self.texture_edits += 1;
        let stamps = &mut self.stamps;
        self.texture_paths.retain(|p, t| {
            if *t == id {
                stamps.remove(p);
            }
            *t != id
        });
    }

    /// Number of textures freed so far (the renderer looks for changed [`Assets::texture_uid`]s).
    pub fn texture_edits(&self) -> u64 {
        self.texture_edits
    }

    /// Drops a model with its meshes and the textures inside it (see [`crate::animation::free_model`], which looks for users).
    pub(crate) fn free_model(&mut self, id: ModelId) {
        let Some(model) = self.models.get_mut(id.0 as usize).and_then(Option::take) else { return };
        for p in model.meshes.iter().flatten() {
            self.drop_mesh(p.mesh);
        }
        let paths: Vec<PathBuf> = self.model_paths.iter().filter(|(_, m)| **m == id).map(|(p, _)| p.clone()).collect();
        for path in paths {
            let prefix = format!("{}#", self.relative(&path));
            let inside: Vec<(String, TextureId)> =
                self.embedded.iter().filter(|(k, _)| k.starts_with(&prefix)).map(|(k, t)| (k.clone(), *t)).collect();
            for (key, t) in inside {
                self.embedded.remove(&key);
                // A file the game may have loaded on its own stays.
                if !self.texture_paths.values().any(|x| *x == t) {
                    self.drop_texture(t);
                }
            }
            self.model_paths.remove(&path);
            self.stamps.remove(&path);
        }
    }

    /// Drops meshes made for a freed model.
    pub(crate) fn free_copies(&mut self, meshes: impl IntoIterator<Item = MeshId>) {
        for m in meshes {
            self.drop_mesh(m);
        }
    }

    /// Edit counter of one mesh (see [`Assets::update_mesh_vertices`]).
    pub fn mesh_version(&self, id: MeshId) -> u64 {
        self.mesh_versions.get(id.0 as usize).copied().unwrap_or(0)
    }

    /// Total number of in-place mesh edits so far.
    pub fn mesh_edits(&self) -> u64 {
        self.mesh_edits
    }

    /// Loads a glTF model (`.glb` / `.gltf`) once; later calls with the same path return the same id.
    pub fn load_model(&mut self, path: &str) -> Result<ModelId, String> {
        let full = self.resolve(path)?;
        if let Some(&id) = self.model_paths.get(&full) {
            return Ok(id);
        }
        let before = self.textures.len();
        let model = ModelData::load(&full, self)?;
        let rel = self.relative(&full);
        for i in before..self.textures.len() {
            self.embedded.insert(format!("{rel}#{}", i - before), TextureId(i as u32));
        }
        for node in &model.nodes {
            let Some(prims) = node.mesh.and_then(|m| model.meshes.get(m)) else { continue };
            for (pi, p) in prims.iter().enumerate() {
                // The first node using a mesh names it; meshes shared by several nodes keep that recipe.
                if self.mesh_source(p.mesh) == &MeshSource::RuntimeOnly {
                    let source = MeshSource::Asset { asset: rel.clone(), node: node.name.clone(), primitive: pi as u32 };
                    self.set_mesh_source(p.mesh, source);
                }
            }
        }
        self.models.push(Some(model));
        let id = ModelId(self.models.len() as u32 - 1);
        self.stamp(&full);
        self.model_paths.insert(full, id);
        Ok(id)
    }

    pub fn model(&self, id: ModelId) -> Option<&ModelData> {
        self.models.get(id.0 as usize)?.as_ref()
    }

    pub fn mesh_count(&self) -> usize {
        self.meshes.len()
    }

    pub fn add_texture(&mut self, image: ImageData) -> TextureId {
        self.textures.push(image);
        let uid = self.uid();
        self.texture_uids.push(uid);
        TextureId(self.textures.len() as u32 - 1)
    }

    /// Loads an image file once; later calls with the same path return the same id.
    /// `"model.glb#2"` is the third texture inside a model.
    pub fn load_texture(&mut self, path: &str) -> Result<TextureId, String> {
        if let Some((model, index)) = path.rsplit_once('#')
            && index.parse::<usize>().is_ok()
        {
            let id = self.load_model(model)?;
            let model = self.relative(&self.model_paths.iter().find(|(_, m)| **m == id).map(|(p, _)| p.clone()).unwrap_or_default());
            let key = format!("{model}#{index}");
            return self.embedded.get(&key).copied().ok_or_else(|| format!("'{model}' has no texture #{index}"));
        }
        let full = self.resolve(path)?;
        if let Some(&id) = self.texture_paths.get(&full) {
            return Ok(id);
        }
        let id = self.add_texture(ImageData::load(&full)?);
        self.stamp(&full);
        self.texture_paths.insert(full, id);
        Ok(id)
    }

    /// The project path of a texture ([`Assets::load_texture`] gives the same texture for it): a file, or
    /// `"assets/robot.glb#2"` for one inside a model. `None` for textures made by code.
    pub fn texture_path(&self, id: TextureId) -> Option<String> {
        if let Some((p, _)) = self.texture_paths.iter().find(|(_, t)| **t == id) {
            return Some(self.relative(p));
        }
        self.embedded.iter().filter(|(_, t)| **t == id).map(|(p, _)| p.clone()).min()
    }

    /// The project path of a shader loaded from a file.
    pub fn shader_path(&self, id: ShaderId) -> Option<String> {
        self.shader_paths.iter().find(|(_, s)| **s == id).map(|(p, _)| self.relative(p))
    }

    /// The project path of a cubemap loaded from a file.
    pub fn cubemap_path(&self, id: CubemapId) -> Option<String> {
        self.cubemap_paths.iter().find(|(_, c)| **c == id).map(|(p, _)| self.relative(p))
    }

    fn relative(&self, full: &Path) -> String {
        full.strip_prefix(&self.root).unwrap_or(full).to_string_lossy().replace('\\', "/")
    }

    pub fn texture(&self, id: TextureId) -> Option<&ImageData> {
        self.textures.get(id.0 as usize)
    }

    pub fn texture_count(&self) -> usize {
        self.textures.len()
    }

    /// Adds a cubemap from six square faces of the same size, in [`CUBE_FACES`] order
    /// (+X, -X, +Y, -Y, +Z, -Z; +Y is up, -Z is forward like the Spark camera).
    pub fn add_cubemap(&mut self, faces: [ImageData; 6]) -> Result<CubemapId, String> {
        let size = faces[0].width;
        if size == 0 {
            return Err("cubemap faces are empty".into());
        }
        for (f, name) in faces.iter().zip(CUBE_FACES) {
            f.validate().map_err(|e| format!("cubemap face {name}: {e}"))?;
            if f.width != size || f.height != size {
                return Err(format!("cubemap face {name} is {}x{}; all faces must be {size}x{size}", f.width, f.height));
            }
        }
        self.cubemaps.push(faces);
        let uid = self.uid();
        self.cubemap_uids.push(uid);
        Ok(CubemapId(self.cubemaps.len() as u32 - 1))
    }

    /// Loads a cubemap once from a horizontal strip image (6 square faces side by side, in
    /// +X, -X, +Y, -Y, +Z, -Z order, so the image is 6 times wider than tall).
    pub fn load_cubemap(&mut self, path: &str) -> Result<CubemapId, String> {
        let full = self.resolve(path)?;
        if let Some(&id) = self.cubemap_paths.get(&full) {
            return Ok(id);
        }
        let strip = ImageData::load(&full)?;
        let id = self.add_cubemap(split_strip(&strip).map_err(|e| format!("{path}: {e}"))?)?;
        self.stamp(&full);
        self.cubemap_paths.insert(full, id);
        Ok(id)
    }

    pub fn cubemap(&self, id: CubemapId) -> Option<&[ImageData; 6]> {
        self.cubemaps.get(id.0 as usize)
    }

    pub fn cubemap_count(&self) -> usize {
        self.cubemaps.len()
    }

    /// Compiles WGSL code (see [`crate::shader`]).
    pub fn add_shader(&mut self, name: &str, code: &str) -> Result<ShaderId, String> {
        self.shaders.push(ShaderData::compile(name, code)?);
        Ok(ShaderId(self.shaders.len() as u32 - 1))
    }

    /// Loads and compiles a `.wgsl` file once; later calls with the same path return the same id.
    pub fn load_shader(&mut self, path: &str) -> Result<ShaderId, String> {
        let full = self.resolve(path)?;
        if let Some(&id) = self.shader_paths.get(&full) {
            return Ok(id);
        }
        let code = crate::vfs::read_string(&full).map_err(|e| format!("cannot read shader: {e}"))?;
        let id = self.add_shader(path, &code)?;
        self.shader_paths.insert(full, id);
        Ok(id)
    }

    pub fn shader(&self, id: ShaderId) -> Option<&ShaderData> {
        self.shaders.get(id.0 as usize)
    }

    pub fn shader_mut(&mut self, id: ShaderId) -> Option<&mut ShaderData> {
        self.shaders.get_mut(id.0 as usize)
    }

    pub fn shader_count(&self) -> usize {
        self.shaders.len()
    }

    /// Shaders loaded from files (for hot reload).
    pub fn shader_files(&self) -> impl Iterator<Item = (&Path, ShaderId)> {
        self.shader_paths.iter().map(|(p, id)| (p.as_path(), *id))
    }

    /// True when a texture, cubemap, model or shader was loaded from `path` (an editor reloads what shows it when the
    /// file changes). Compared by path components, so `a/b` and `a\b` are the same file.
    pub fn uses_file(&self, path: &Path) -> bool {
        let same = |p: &PathBuf| p.as_path() == path;
        self.texture_paths.keys().any(same)
            || self.cubemap_paths.keys().any(same)
            || self.model_paths.keys().any(same)
            || self.shader_paths.keys().any(same)
    }

    /// Resolves a path relative to [`Assets::root`]. With [`Assets::confine`] the path must stay inside the root.
    pub fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        if self.confine {
            return crate::vfs::jail(&self.root, path);
        }
        let p = Path::new(path);
        Ok(if p.is_absolute() { p.to_path_buf() } else { self.root.join(p) })
    }

    /// Starts over for a restarted game: everything made by code goes, textures, cubemaps and models loaded from files that
    /// did not change stay (renumbered: old ids become invalid), so a restart does not decode and upload them again.
    /// A model that may refer to other files (`.gltf`, `.fbx`) is loaded again.
    pub fn reload(&mut self) {
        let keep_texture: Vec<(PathBuf, TextureId)> = sorted(&self.texture_paths, |p| self.unchanged(p));
        let keep_cube: Vec<(PathBuf, CubemapId)> = sorted(&self.cubemap_paths, |p| self.unchanged(p));
        let keep_model: Vec<(PathBuf, ModelId)> =
            sorted(&self.model_paths, |p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("glb")) && self.unchanged(p));
        let mut old = std::mem::take(self);
        self.root = std::mem::take(&mut old.root);
        self.confine = old.confine;
        self.generation = old.generation + 1;
        self.next_uid = old.next_uid;
        self.mesh_edits = old.mesh_edits;
        self.texture_edits = old.texture_edits;
        let mut stamps = std::mem::take(&mut old.stamps);

        let mut textures: Vec<Option<ImageData>> = std::mem::take(&mut old.textures).into_iter().map(Some).collect();
        let mut moved: HashMap<TextureId, TextureId> = HashMap::new();
        let mut take_texture = |me: &mut Self, id: TextureId| -> Option<TextureId> {
            if let Some(new) = moved.get(&id) {
                return Some(*new);
            }
            let image = textures.get_mut(id.0 as usize)?.take()?;
            me.textures.push(image);
            me.texture_uids.push(old.texture_uids[id.0 as usize]);
            let new = TextureId(me.textures.len() as u32 - 1);
            moved.insert(id, new);
            Some(new)
        };
        for (path, id) in keep_texture {
            if let Some(new) = take_texture(self, id) {
                self.stamps.insert(path.clone(), stamps.remove(&path).flatten());
                self.texture_paths.insert(path, new);
            }
        }
        for (path, id) in keep_cube {
            let i = id.0 as usize;
            self.cubemaps.push(std::mem::replace(
                &mut old.cubemaps[i],
                std::array::from_fn(|_| ImageData { width: 0, height: 0, pixels: Vec::new() }),
            ));
            self.cubemap_uids.push(old.cubemap_uids[i]);
            self.stamps.insert(path.clone(), stamps.remove(&path).flatten());
            self.cubemap_paths.insert(path, CubemapId(self.cubemaps.len() as u32 - 1));
        }
        for (path, id) in keep_model {
            let Some(mut model) = old.models[id.0 as usize].take() else { continue };
            for p in model.meshes.iter_mut().flatten() {
                let i = p.mesh.0 as usize;
                let mesh = std::mem::take(&mut old.meshes[i]);
                self.meshes.push(mesh);
                self.mesh_versions.push(old.mesh_versions[i]);
                self.mesh_uids.push(old.mesh_uids[i]);
                self.mesh_sources.push(old.mesh_sources[i].clone());
                p.mesh = MeshId(self.meshes.len() as u32 - 1);
                let m = &mut p.material;
                for slot in [&mut m.texture, &mut m.normal_map, &mut m.orm_map, &mut m.emissive_map] {
                    *slot = slot.and_then(|t| take_texture(self, t));
                }
            }
            let prefix = format!("{}#", self.relative(&path));
            let mut inside: Vec<(String, TextureId)> =
                old.embedded.iter().filter(|(k, _)| k.starts_with(&prefix)).map(|(k, t)| (k.clone(), *t)).collect();
            inside.sort();
            for (key, t) in inside {
                if let Some(new) = take_texture(self, t) {
                    self.embedded.insert(key, new);
                }
            }
            self.models.push(Some(model));
            self.stamps.insert(path.clone(), stamps.remove(&path).flatten());
            self.model_paths.insert(path, ModelId(self.models.len() as u32 - 1));
        }
    }

    /// Removes everything. Old ids become invalid.
    pub fn clear(&mut self) {
        self.meshes.clear();
        self.mesh_versions.clear();
        self.mesh_sources.clear();
        self.models.clear();
        self.model_paths.clear();
        self.textures.clear();
        self.texture_paths.clear();
        self.cubemaps.clear();
        self.cubemap_paths.clear();
        self.shaders.clear();
        self.shader_paths.clear();
        self.stamps.clear();
        self.embedded.clear();
        self.mesh_uids.clear();
        self.texture_uids.clear();
        self.cubemap_uids.clear();
        self.generation += 1;
    }

    /// Makes these assets different from any other world's for a renderer shared between worlds (tests, previews).
    pub fn clear_generation_for_tests(&mut self) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1 << 40);
        let base = NEXT.fetch_add(1 << 20, Ordering::Relaxed);
        self.generation = base;
        for (i, u) in self.mesh_uids.iter_mut().chain(&mut self.texture_uids).chain(&mut self.cubemap_uids).enumerate() {
            *u = base + i as u64;
        }
        self.next_uid = base + (1 << 19);
    }

    /// Changes every time [`Assets::clear`] or [`Assets::reload`] is called (ids are not valid any more).
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

/// The entries whose path passes, in path order (a reload renumbers the same way every time).
fn sorted<T: Copy>(paths: &HashMap<PathBuf, T>, keep: impl Fn(&Path) -> bool) -> Vec<(PathBuf, T)> {
    let mut out: Vec<(PathBuf, T)> = paths.iter().filter(|(p, _)| keep(p)).map(|(p, id)| (p.clone(), *id)).collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Cuts a 6:1 horizontal strip into its six square faces.
fn split_strip(strip: &ImageData) -> Result<[ImageData; 6], String> {
    let size = strip.height;
    if size == 0 || strip.width != size * 6 {
        return Err(format!(
            "a cubemap strip must be 6 square faces side by side (width = 6 x height), got {}x{}",
            strip.width, strip.height
        ));
    }
    strip.validate()?;
    let (side, width) = (size as usize, strip.width as usize);
    Ok(std::array::from_fn(|face| {
        let mut pixels = Vec::with_capacity(side * side * 4);
        for y in 0..side {
            let start = (y * width + face * side) * 4;
            pixels.extend_from_slice(&strip.pixels[start..start + side * 4]);
        }
        ImageData::new(size, size, pixels)
    }))
}

#[cfg(test)]
mod reload_tests {
    use super::*;

    #[test]
    fn a_reload_keeps_unchanged_files_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("spark-assets-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let red = ImageData::solid(Color::RED);
        red.save_png(&dir.join("a.png")).unwrap();
        red.save_png(&dir.join("b.png")).unwrap();
        let mut a = Assets::new();
        a.root = dir.clone();
        let mut kept = None;
        for round in 0..20 {
            a.add_texture(ImageData::solid(Color::WHITE));
            let ta = a.load_texture("a.png").unwrap();
            let tb = a.load_texture("b.png").unwrap();
            a.add_mesh(MeshData::cube(1.0));
            let uids = (a.texture_uid(ta), a.texture_uid(tb));
            if let Some(old) = kept {
                assert_eq!(uids, old, "round {round}: not loaded again");
            }
            kept = Some(uids);
            a.reload();
            assert_eq!((a.texture_count(), a.mesh_count(), a.model_paths.len()), (2, 0, 0), "nothing made by code stays");
        }
        // A changed file is read again.
        std::fs::write(dir.join("b.png"), std::fs::read(dir.join("a.png")).unwrap()).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(dir.join("b.png")).unwrap().set_modified(later).unwrap();
        a.reload();
        assert_eq!(a.texture_count(), 1);
        let tb = a.load_texture("b.png").unwrap();
        assert_ne!(a.texture_uid(tb), kept.unwrap().1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_files_an_asset_came_from_are_known() {
        let dir = std::env::temp_dir().join(format!("spark-assets-uses-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        ImageData::solid(Color::RED).save_png(&dir.join("tex").join("a.png")).unwrap();
        let mut a = Assets::new();
        a.root = dir.clone();
        a.confine = true;
        assert!(!a.uses_file(&dir.join("tex").join("a.png")));
        a.load_texture("tex/a.png").unwrap();
        // The watcher's path (system separators) and the loader's (`/`) are the same file.
        assert!(a.uses_file(&dir.join("tex").join("a.png")));
        assert!(a.uses_file(&dir.join("tex/a.png")));
        assert!(!a.uses_file(&dir.join("tex").join("b.png")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod cubemap_tests {
    use super::*;

    fn face(c: u8, size: u32) -> ImageData {
        ImageData::new(size, size, [c, c, c, 255].repeat((size * size) as usize))
    }

    #[test]
    fn image_size_is_checked() {
        assert_eq!(ImageData::byte_len(2, 3), Some(24));
        assert_eq!(ImageData::byte_len(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE), Some(MAX_IMAGE_SIDE as usize * MAX_IMAGE_SIDE as usize * 4));
        assert_eq!(ImageData::byte_len(MAX_IMAGE_SIDE + 1, 1), None);
        // 65536 * 65536 * 4 overflowed u32 (to 0) before; now it is refused, not silently "valid" for an empty buffer
        assert_eq!(ImageData::byte_len(65536, 65536), None);
        assert!(ImageData::try_new(65536, 65536, Vec::new()).unwrap_err().contains("too large"));
        assert!(ImageData::try_new(u32::MAX, u32::MAX, Vec::new()).is_err());
        assert!(ImageData::try_new(2, 2, vec![0; 15]).unwrap_err().contains("needs 16 bytes"));
        assert!(ImageData::try_new(2, 2, vec![0; 17]).is_err());
        assert!(ImageData::try_new(2, 2, vec![0; 16]).is_ok());
        assert!(ImageData::try_new(0, 0, Vec::new()).is_ok());
    }

    #[test]
    fn mismatched_public_fields_are_caught_by_consumers() {
        let bad = ImageData { width: 4, height: 4, pixels: vec![0; 8] };
        assert!(bad.validate().is_err());
        let dir = std::env::temp_dir().join(format!("spark-imagedata-test-{}", std::process::id()));
        let err = bad.save_png(&dir.join("bad.png")).unwrap_err();
        assert!(err.contains("needs 64 bytes"), "{err}");
        assert!(!dir.join("bad.png").exists());
        let mut a = Assets::new();
        let mut faces: [ImageData; 6] = std::array::from_fn(|_| face(0, 4));
        faces[2].pixels.truncate(8);
        assert!(a.add_cubemap(faces).unwrap_err().contains("+Y"));
        assert!(split_strip(&ImageData { width: 12, height: 2, pixels: vec![0; 4] }).is_err());
    }

    #[test]
    #[should_panic(expected = "ImageData::new")]
    fn new_panics_on_mismatch() {
        let _ = ImageData::new(2, 2, vec![0; 3]);
    }

    #[test]
    fn strip_splits_into_faces_in_order() {
        // 6 faces of 2x2, face i filled with value i * 10.
        let (size, w) = (2u32, 12u32);
        let mut pixels = Vec::new();
        for _y in 0..size {
            for x in 0..w {
                let v = (x / size) as u8 * 10;
                pixels.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let faces = split_strip(&ImageData::new(w, size, pixels)).unwrap();
        for (i, f) in faces.iter().enumerate() {
            assert_eq!(*f, face(i as u8 * 10, size), "face {}", CUBE_FACES[i]);
        }
        assert!(split_strip(&ImageData::new(4, 2, vec![0; 32])).is_err(), "not 6:1");
    }

    #[test]
    fn cubemap_faces_must_match() {
        let mut a = Assets::new();
        let ok = a.add_cubemap(std::array::from_fn(|i| face(i as u8, 4))).unwrap();
        assert_eq!(a.cubemap(ok).unwrap()[5], face(5, 4));
        let mut bad: [ImageData; 6] = std::array::from_fn(|_| face(0, 4));
        bad[3] = face(0, 2);
        assert!(a.add_cubemap(bad).unwrap_err().contains("-Y"));
        assert!(a.add_cubemap(std::array::from_fn(|_| face(0, 0))).is_err());
        a.clear();
        assert_eq!(a.cubemap_count(), 0);
    }
}
