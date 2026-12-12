use std::path::PathBuf;

use spark_types::clock::SystemTime;
use spark_types::{Aabb, ImageData, MeshData, MeshId, TextureId};

use crate::model::ModelData;

/// Minimal sink used by model importers (glTF, FBX) to register decoded meshes and textures
/// without coupling the import pipeline to `spark_core::Assets`.
pub trait AssetSink {
    fn add_mesh(&mut self, mesh: MeshData) -> MeshId;
    fn mesh_bounds(&self, id: MeshId) -> Aabb;
    fn add_texture(&mut self, image: ImageData) -> TextureId;
    fn texture(&self, id: TextureId) -> Option<&ImageData>;
}

/// Standalone staging buffer implementing [`AssetSink`] for worker-thread model decoding.
#[derive(Default)]
pub struct StagingAssets {
    pub meshes: Vec<(MeshData, Aabb)>,
    pub textures: Vec<ImageData>,
}

impl AssetSink for StagingAssets {
    fn add_mesh(&mut self, mesh: MeshData) -> MeshId {
        let bounds = mesh.bounds();
        self.meshes.push((mesh, bounds));
        MeshId(self.meshes.len() as u32 - 1)
    }

    fn mesh_bounds(&self, id: MeshId) -> Aabb {
        self.meshes.get(id.0 as usize).map(|(_, b)| *b).unwrap_or(Aabb::EMPTY)
    }

    fn add_texture(&mut self, image: ImageData) -> TextureId {
        self.textures.push(image);
        TextureId(self.textures.len() as u32 - 1)
    }

    fn texture(&self, id: TextureId) -> Option<&ImageData> {
        self.textures.get(id.0 as usize)
    }
}

/// Model and its resources, prepared without access to the live game's asset ids.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct PreparedModel {
    #[serde(skip)]
    pub path: PathBuf,
    #[serde(skip)]
    pub stamp: Option<SystemTime>,
    pub model: ModelData,
    pub meshes: Vec<(MeshData, Aabb)>,
    pub textures: Vec<ImageData>,
}

impl PreparedModel {
    /// Decode geometry, animation and textures on a worker thread.
    pub fn from_bytes(path: PathBuf, stamp: Option<SystemTime>, bytes: &[u8]) -> Result<Self, String> {
        Self::from_bytes_cancellable(path, stamp, bytes, &|| false)
    }

    pub fn from_bytes_cancellable(
        path: PathBuf,
        stamp: Option<SystemTime>,
        bytes: &[u8],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        let mut staging = StagingAssets::default();
        let model = ModelData::load_bytes_cancellable(&path, bytes, &mut staging, cancelled)?;
        Ok(Self { path, stamp, model, meshes: staging.meshes, textures: staging.textures })
    }
}
