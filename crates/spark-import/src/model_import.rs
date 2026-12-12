//! Portable offline model artifacts. Untrusted artifacts are validated before publication.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glam::{Vec2, Vec3};

use crate::model::{Interpolation, check_tree};
use crate::sink::PreparedModel;
use spark_types::MeshId;
use spark_types::clock::SystemTime;
use spark_types::mesh::MeshData;

const MAGIC: &[u8; 8] = b"SPKMDL02";
const MAX_DECODED: usize = 512 * 1024 * 1024;
const HEADER: usize = 41;
pub type Simplifier = fn(&MeshData, usize, f32) -> Vec<u32>;

pub struct ModelImportInfo<'a> {
    pub nodes: usize,
    pub clips: usize,
    pub base_triangles: usize,
    pub lod_levels: usize,
    pub dependencies: &'a BTreeMap<String, [u8; 32]>,
}

impl PreparedModel {
    /// Counts and dependencies used by the offline asset report.
    pub fn import_info(&self) -> ModelImportInfo<'_> {
        let mut base_triangles = 0;
        let mut lod_levels = 0;
        for primitive in self.model.meshes.iter().flatten() {
            if let Some((mesh, _)) = self.meshes.get(primitive.mesh.0 as usize) {
                base_triangles += mesh.indices.len() / 3;
            }
            lod_levels += primitive.lod.len();
        }
        ModelImportInfo {
            nodes: self.model.nodes.len(),
            clips: self.model.clips.len(),
            base_triangles,
            lod_levels,
            dependencies: &self.model.dependencies,
        }
    }
}

pub fn supported(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("gltf") || ext.eq_ignore_ascii_case("glb"))
}

pub fn cache_path(root: &Path, path: &Path) -> Option<PathBuf> {
    let relative = path.strip_prefix(root).ok()?;
    let mut name = relative.file_name()?.to_os_string();
    name.push(".spmdl");
    Some(root.join(crate::texture_import::DIRECTORY).join(relative.with_file_name(name)))
}

fn fingerprint(bytes: &[u8]) -> [u8; 32] {
    let mut sha = spark_codecs::sha256::Sha256::new();
    sha.update(bytes);
    sha.finalize()
}

pub fn load(
    root: &Path,
    path: PathBuf,
    stamp: Option<SystemTime>,
    bytes: &[u8],
    cancelled: &dyn Fn() -> bool,
) -> Result<PreparedModel, String> {
    if cancelled() {
        return Err("model loading cancelled".into());
    }
    if let Some(cache) = cache_path(root, &path)
        && let Ok(encoded) = spark_types::vfs::read(&cache)
        && let Some(model) = decode(&path, stamp, bytes, &encoded)
    {
        return Ok(model);
    }
    PreparedModel::from_bytes_cancellable(path, stamp, bytes, cancelled)
}

pub fn is_current(path: &Path, source: &[u8], cache: &[u8], lod: bool) -> bool {
    cache.get(40) == Some(&u8::from(lod)) && decode(path, None, source, cache).is_some()
}

pub fn decode(path: &Path, stamp: Option<SystemTime>, source: &[u8], cache: &[u8]) -> Option<PreparedModel> {
    if !supported(path) || cache.len() < HEADER || &cache[..8] != MAGIC || cache[8..40] != fingerprint(source) || cache[40] > 1 {
        return None;
    }
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&cache[HEADER..], MAX_DECODED).ok()?;
    let (mut model, read): (PreparedModel, usize) =
        bincode::serde::decode_from_slice(&raw, bincode::config::standard().with_limit::<MAX_DECODED>()).ok()?;
    if read != raw.len() || !valid(&model) {
        return None;
    }
    for (name, hash) in &model.model.dependencies {
        if spark_types::vfs::game_relative(name).ok()?.as_str() != name {
            return None;
        }
        let parent = path.parent()?;
        if fingerprint(&spark_types::vfs::read(&parent.join(name)).ok()?) != *hash {
            return None;
        }
    }
    model.path = path.to_path_buf();
    model.stamp = stamp;
    Some(model)
}

fn valid(prepared: &PreparedModel) -> bool {
    let model = &prepared.model;
    let node_count = model.nodes.len();
    let valid_node = |n: &usize| *n < node_count;
    let valid_mesh = |id: MeshId| (id.0 as usize) < prepared.meshes.len();
    if !model.roots.iter().all(valid_node)
        || model.nodes.iter().any(|node| {
            node.parent.is_some_and(|p| !valid_node(&p))
                || !node.children.iter().all(valid_node)
                || node.skin.is_some_and(|skin| skin >= model.skins.len())
                || node.mesh.is_some_and(|mesh| mesh >= model.meshes.len())
                || !(node.scale.is_finite() && node.translation.is_finite() && node.rotation.is_finite())
                || node.morph_weights.iter().any(|weight| !weight.is_finite())
        })
        || check_tree(&model.nodes).is_err()
        || prepared.textures.iter().any(|texture| texture.width == 0 || texture.height == 0 || texture.validate().is_err())
    {
        return false;
    }
    for (mesh, _) in &prepared.meshes {
        if !mesh.indices.len().is_multiple_of(3)
            || mesh.indices.iter().any(|&i| i as usize >= mesh.vertices.len())
            || mesh.vertices.iter().any(|v| v.position.iter().chain(&v.normal).chain(&v.uv).chain(&v.tangent).any(|v| !v.is_finite()))
        {
            return false;
        }
    }
    for parts in &model.meshes {
        if let Some(first) = parts.first()
            && parts.iter().any(|part| part.morph_targets.len() != first.morph_targets.len())
        {
            return false;
        }
    }
    for node in &model.nodes {
        let count = node.mesh.and_then(|m| model.meshes.get(m)).and_then(|parts| parts.first()).map_or(0, |p| p.morph_targets.len());
        if !node.morph_weights.is_empty() && node.morph_weights.len() != count {
            return false;
        }
    }
    for primitive in model.meshes.iter().flatten() {
        if !valid_mesh(primitive.mesh)
            || primitive.lod.iter().any(|(distance, mesh)| !distance.is_finite() || *distance <= 0.0 || !valid_mesh(*mesh))
        {
            return false;
        }
        let vertex_count = prepared.meshes[primitive.mesh.0 as usize].0.vertices.len();
        if primitive.morph_targets.iter().any(|target| {
            [&target.positions, &target.normals, &target.tangents]
                .into_iter()
                .any(|data| (!data.is_empty() && data.len() != vertex_count) || data.iter().flatten().any(|value| !value.is_finite()))
        }) {
            return false;
        }
        if primitive.skin.as_ref().is_some_and(|skin| {
            skin.joints.len() != vertex_count
                || skin.weights.len() != vertex_count
                || skin.weights.iter().flatten().any(|weight| !weight.is_finite())
        }) {
            return false;
        }
        let material = primitive.material;
        if material.shader.is_some()
            || [material.texture, material.normal_map, material.orm_map, material.emissive_map]
                .into_iter()
                .flatten()
                .any(|id| id.0 as usize >= prepared.textures.len())
        {
            return false;
        }
    }
    model.skins.iter().all(|skin| skin.joints.iter().all(valid_node) && skin.inverse_bind.iter().all(|matrix| matrix.is_finite()))
        && model.clips.iter().all(|clip| {
            clip.duration.is_finite()
                && clip.channels.iter().all(|channel| {
                    let stride = if channel.interpolation == Interpolation::Cubic { 3 } else { 1 };
                    valid_node(&channel.node)
                        && channel.values.len() >= channel.times.len().saturating_mul(stride)
                        && channel.values.iter().all(|v| v.is_finite())
                        && channel.times.iter().all(|t| t.is_finite())
                        && channel.times.windows(2).all(|pair| pair[0] <= pair[1])
                })
                && clip.morph_channels.iter().all(|channel| {
                    let stride = if channel.interpolation == Interpolation::Cubic { 3 } else { 1 };
                    valid_node(&channel.node)
                        && channel.count > 0
                        && channel.values.len() == channel.times.len().saturating_mul(stride).saturating_mul(channel.count)
                        && model.nodes[channel.node]
                            .mesh
                            .and_then(|m| model.meshes.get(m))
                            .and_then(|p| p.first())
                            .is_some_and(|p| p.morph_targets.len() == channel.count)
                        && channel.values.iter().all(|v| v.is_finite())
                        && channel.times.iter().all(|t| t.is_finite())
                        && channel.times.windows(2).all(|pair| pair[0] <= pair[1])
                })
        })
}

pub fn compile(path: &Path, source: &[u8], simplify: Option<Simplifier>) -> Result<Vec<u8>, String> {
    let mut prepared = PreparedModel::from_bytes(path.to_path_buf(), None, source)?;
    if !valid(&prepared) {
        return Err("model has invalid geometry or animation data".into());
    }
    for (mesh, _) in &mut prepared.meshes {
        bake_tangents(mesh);
    }
    if let Some(simplify) = simplify {
        for primitive in prepared.model.meshes.iter_mut().flatten().filter(|primitive| primitive.skin.is_none()) {
            let (mesh, bounds) = &prepared.meshes[primitive.mesh.0 as usize];
            let size = bounds.size().max_element().max(0.1);
            if mesh.indices.len() < 96 {
                continue;
            }
            let mut last_count = mesh.indices.len();
            let mut generated = Vec::new();
            for (divisor, distance, tolerance) in [(2, 12.0, 0.01), (5, 28.0, 0.03)] {
                let target = (mesh.indices.len() / (divisor * 3)) * 3;
                let indices = simplify(mesh, target, tolerance);
                if !indices.is_empty() && indices.len() < last_count {
                    last_count = indices.len();
                    generated.push((size * distance, compact(mesh, indices)));
                }
            }
            for (distance, mesh) in generated {
                let id = MeshId(prepared.meshes.len() as u32);
                let bounds = mesh.bounds();
                prepared.meshes.push((mesh, bounds));
                primitive.lod.push((distance, id));
            }
        }
    }
    let data = bincode::serde::encode_to_vec(&prepared, bincode::config::standard()).map_err(|error| error.to_string())?;
    if data.len() > MAX_DECODED {
        return Err(format!("prepared model is larger than {} MiB", MAX_DECODED >> 20));
    }
    let mut cache = MAGIC.to_vec();
    cache.extend(fingerprint(source));
    cache.push(u8::from(simplify.is_some()));
    cache.extend(miniz_oxide::deflate::compress_to_vec_zlib(&data, 6));
    Ok(cache)
}

fn compact(source: &MeshData, mut indices: Vec<u32>) -> MeshData {
    let mut vertices = Vec::new();
    let mut remap = BTreeMap::new();
    for index in &mut indices {
        *index = *remap.entry(*index).or_insert_with(|| {
            let id = vertices.len() as u32;
            vertices.push(source.vertices[*index as usize]);
            id
        });
    }
    MeshData::new(vertices, indices)
}

fn bake_tangents(mesh: &mut MeshData) {
    let mut sums = vec![(Vec3::ZERO, Vec3::ZERO); mesh.vertices.len()];
    for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
        let [v0, v1, v2] = [a, b, c].map(|i| mesh.vertices[i as usize]);
        let p = Vec3::from_array(v0.position);
        let (x, y) = (Vec3::from_array(v1.position) - p, Vec3::from_array(v2.position) - p);
        let uv = Vec2::from_array(v0.uv);
        let (u, v) = (Vec2::from_array(v1.uv) - uv, Vec2::from_array(v2.uv) - uv);
        let det = u.perp_dot(v);
        if det.abs() <= 1e-10 {
            continue;
        }
        let tangent = (x * v.y - y * u.y) / det;
        let bitangent = (y * u.x - x * v.x) / det;
        for i in [a, b, c] {
            sums[i as usize].0 += tangent;
            sums[i as usize].1 += bitangent;
        }
    }
    for (vertex, (tangent, bitangent)) in mesh.vertices.iter_mut().zip(sums) {
        if vertex.tangent[3] != 0.0 {
            continue;
        }
        let n = Vec3::from_array(vertex.normal).normalize_or_zero();
        let t = (tangent - n * tangent.dot(n)).normalize_or_zero();
        if t != Vec3::ZERO && n != Vec3::ZERO {
            let direction = if n.cross(t).dot(bitangent) < 0.0 { -1.0 } else { 1.0 };
            vertex.tangent = t.extend(direction).to_array();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_skinned_model_cache_from_bincode_2_0_1() {
        // SPKMDL02 emitted by the original importer from the checked-in rig, without LOD.
        let source = include_bytes!("../../../examples/ragdoll-demo/assets/rig.glb");
        let cache = include_bytes!("testdata/rig-v2.spmdl");
        let path = Path::new("relocated/rig.glb");
        assert!(is_current(path, source, cache, false));
        assert!(!is_current(path, source, cache, true));
        let model = decode(path, None, source, cache).expect("old prepared model must still decode");
        let info = model.import_info();
        assert_eq!(model.path, path);
        assert_eq!((info.nodes, info.clips, info.base_triangles, model.model.skins.len()), (6, 3, 48, 1));
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&cache[HEADER..], MAX_DECODED).unwrap();
        assert_eq!(bincode::serde::encode_to_vec(&model, bincode::config::standard()).unwrap(), raw);
        let fresh = compile(path, source, None).unwrap();
        assert!(is_current(path, source, &fresh, false));
    }
}
