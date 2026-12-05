//! 3D models: glTF 2.0 (`.glb` / `.gltf`) loading - meshes, base-color materials, the node hierarchy,
//! skins and animation clips. Spawning and playback live in [`crate::animation`].

use std::collections::BTreeMap;
use std::path::Path;

use glam::{Mat4, Quat, Vec3, Vec4};

use crate::assets::{Assets, ImageData, MeshId, TextureId};
use crate::color::Color;
use crate::material::Material;
use crate::mesh::{Aabb, MeshData, Vertex};

/// Handle to a model stored in [`Assets`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModelId(pub u32);

/// One node of the model hierarchy (a bone, a mesh holder or an empty).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ModelNode {
    pub name: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
    /// Index into [`ModelData::meshes`].
    pub mesh: Option<usize>,
    /// Index into [`ModelData::skins`].
    pub skin: Option<usize>,
}

/// Per-vertex bone influences of a skinned primitive (4 bones per vertex).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct SkinWeights {
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
}

/// Part of a mesh with one material.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Primitive {
    /// Bind-pose mesh (shared by every instance).
    pub mesh: MeshId,
    pub material: Material,
    pub skin: Option<SkinWeights>,
    /// Generated detail meshes in increasing camera distance.
    pub lod: Vec<(f32, MeshId)>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Skin {
    /// Joint node indices.
    pub joints: Vec<usize>,
    pub inverse_bind: Vec<Mat4>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Property {
    Translation,
    Rotation,
    Scale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Interpolation {
    Step,
    Linear,
    /// Hermite spline: 3 values per key (in-tangent, value, out-tangent).
    Cubic,
}

/// Keyframes of one node property. Vectors use xyz, rotations are quaternions (xyzw).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Channel {
    pub node: usize,
    pub property: Property,
    pub interpolation: Interpolation,
    pub times: Vec<f32>,
    pub values: Vec<Vec4>,
}

impl Channel {
    /// Value at time `t` (clamped to the key range).
    pub fn sample(&self, t: f32) -> Vec4 {
        let n = self.times.len();
        let cubic = self.interpolation == Interpolation::Cubic;
        let value = |i: usize| if cubic { self.values[i * 3 + 1] } else { self.values[i] };
        if n == 0 || self.values.is_empty() {
            return Vec4::ZERO;
        }
        if n == 1 || t <= self.times[0] {
            return value(0);
        }
        if t >= self.times[n - 1] {
            return value(n - 1);
        }
        let i = self.times.partition_point(|&k| k <= t).saturating_sub(1).min(n - 2);
        let (t0, t1) = (self.times[i], self.times[i + 1]);
        let dt = (t1 - t0).max(1e-6);
        let k = ((t - t0) / dt).clamp(0.0, 1.0);
        let rot = self.property == Property::Rotation;
        match self.interpolation {
            Interpolation::Step => value(i),
            Interpolation::Linear => {
                let (a, b) = (value(i), value(i + 1));
                if rot { slerp(a, b, k) } else { a.lerp(b, k) }
            }
            Interpolation::Cubic => {
                let (p0, m0) = (self.values[i * 3 + 1], self.values[i * 3 + 2] * dt);
                let (p1, m1) = (self.values[(i + 1) * 3 + 1], self.values[(i + 1) * 3] * dt);
                let (k2, k3) = (k * k, k * k * k);
                let v = p0 * (2.0 * k3 - 3.0 * k2 + 1.0) + m0 * (k3 - 2.0 * k2 + k) + p1 * (-2.0 * k3 + 3.0 * k2) + m1 * (k3 - k2);
                if rot { unit_quat(Quat::from_vec4(v)).into() } else { v }
            }
        }
    }
}

fn slerp(a: Vec4, b: Vec4, k: f32) -> Vec4 {
    unit_quat(Quat::from_vec4(a)).slerp(unit_quat(Quat::from_vec4(b)), k).into()
}

/// `q` with length 1; a zero, tiny or non-finite quaternion (bad data in a file) is no rotation.
pub(crate) fn unit_quat(q: Quat) -> Quat {
    let len = q.length();
    if len.is_finite() && len > 1e-6 { q / len } else { Quat::IDENTITY }
}

/// A node hierarchy from a file is a tree: no node is its own ancestor. Deeper than [`crate::doc::MAX_DEPTH`] is fine
/// for a rig (matrices are computed by walking up), but a cycle is an error.
pub(crate) fn check_tree(nodes: &[ModelNode]) -> Result<(), String> {
    // 0 = not seen, 1 = on the current walk, 2 = known to reach a root.
    let mut state = vec![0u8; nodes.len()];
    for start in 0..nodes.len() {
        let mut path = Vec::new();
        let mut cur = Some(start);
        while let Some(i) = cur {
            match state[i] {
                2 => break,
                1 => return Err(format!("node '{}' is its own ancestor (a cycle in the node tree)", nodes[i].name)),
                _ => {}
            }
            state[i] = 1;
            path.push(i);
            cur = nodes[i].parent.filter(|p| *p < nodes.len());
        }
        for i in path {
            state[i] = 2;
        }
    }
    Ok(())
}

/// An animation (e.g. "walk").
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Clip {
    pub name: String,
    /// Seconds.
    pub duration: f32,
    pub channels: Vec<Channel>,
}

/// A loaded model.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ModelData {
    pub name: String,
    pub nodes: Vec<ModelNode>,
    /// Top-level nodes of the default scene.
    pub roots: Vec<usize>,
    pub meshes: Vec<Vec<Primitive>>,
    pub skins: Vec<Skin>,
    pub clips: Vec<Clip>,
    /// Bind-pose bounds in model space.
    pub bounds: Aabb,
    /// Files read by a glTF model, relative to the model's folder, with their content hashes.
    pub(crate) dependencies: BTreeMap<String, [u8; 32]>,
}

impl ModelData {
    pub fn mesh_ids(&self) -> impl Iterator<Item = MeshId> + '_ {
        self.meshes
            .iter()
            .flatten()
            .flat_map(|primitive| std::iter::once(primitive.mesh).chain(primitive.lod.iter().map(|(_, mesh)| *mesh)))
    }

    pub fn clip(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.name == name)
    }

    pub fn clip_names(&self) -> Vec<String> {
        self.clips.iter().map(|c| c.name.clone()).collect()
    }

    pub fn node(&self, name: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.name == name)
    }

    /// Model-space bind matrix of a node.
    pub fn node_matrix(&self, mut node: usize) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        // Loaders reject parent cycles (`check_tree`), so a walk ends after at most every node once.
        for _ in 0..=self.nodes.len() {
            let n = &self.nodes[node];
            m = Mat4::from_scale_rotation_translation(n.scale, n.rotation, n.translation) * m;
            match n.parent {
                Some(p) => node = p,
                None => break,
            }
        }
        m
    }

    /// Loads a `.glb` / `.gltf` file, adding its meshes and textures to `assets`.
    pub fn load(path: &Path, assets: &mut Assets) -> Result<Self, String> {
        let err = |e: String| format!("cannot load model '{}': {e}", path.display());
        let bytes = crate::vfs::read(path).map_err(err)?;
        Self::load_bytes(path, &bytes, assets)
    }

    /// Like [`ModelData::load`] for file contents already in memory. `path` selects the format (`.fbx`, otherwise glTF),
    /// names the model and is the folder external files (textures, `.bin`) are looked up in. Malformed data gives
    /// `Err`, never a panic.
    pub fn load_bytes(path: &Path, bytes: &[u8], assets: &mut Assets) -> Result<Self, String> {
        Self::load_bytes_cancellable(path, bytes, assets, &|| false)
    }

    pub(crate) fn load_bytes_cancellable(
        path: &Path,
        bytes: &[u8],
        assets: &mut Assets,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        let err = |e: String| format!("cannot load model '{}': {e}", path.display());
        if cancelled() {
            return Err("model loading cancelled".into());
        }
        if path.extension().map(|e| e.eq_ignore_ascii_case("fbx")).unwrap_or(false) {
            return crate::fbx::load(path, bytes, assets);
        }
        // The `gltf` crate (1.4) panics on some malformed accessors (size asserts, arithmetic overflow, `unreachable!`),
        // so a bad file must not take the game down: turn any panic inside the glTF reader into an error.
        // `caught` also tells the app's panic hook that this panic is not fatal (no error box, no crash log).
        crate::panics::caught(|| Self::load_gltf(path, bytes, assets, cancelled))
            .unwrap_or_else(|_| Err(err("malformed glTF data (the glTF reader rejected it)".into())))
    }

    fn load_gltf(path: &Path, bytes: &[u8], assets: &mut Assets, cancelled: &dyn Fn() -> bool) -> Result<Self, String> {
        let err = |e: String| format!("cannot load model '{}': {e}", path.display());
        let checkpoint = || if cancelled() { Err("model loading cancelled".to_owned()) } else { Ok(()) };
        let gltf = gltf::Gltf::from_slice(bytes).map_err(|e| err(e.to_string()))?;
        let dir = path.parent().unwrap_or(Path::new("."));
        let mut dependencies = BTreeMap::new();
        let mut buffers: Vec<Vec<u8>> = Vec::new();
        for b in gltf.buffers() {
            checkpoint()?;
            let data = match b.source() {
                gltf::buffer::Source::Bin => gltf.blob.clone().ok_or_else(|| err("missing GLB binary chunk".into()))?,
                gltf::buffer::Source::Uri(uri) => read_uri(dir, uri, &mut dependencies).map_err(err)?,
            };
            if data.len() < b.length() {
                return Err(err(format!("buffer {} is too short", b.index())));
            }
            buffers.push(data);
        }
        let get = |b: gltf::Buffer| buffers.get(b.index()).map(|v| v.as_slice());
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let mut model = ModelData { name, bounds: Aabb::EMPTY, ..Default::default() };

        // Images (decoded lazily: only those used as base color).
        let mut images: Vec<Option<TextureId>> = vec![None; gltf.images().len()];
        let mut image = |index: usize, assets: &mut Assets| -> Result<TextureId, String> {
            if let Some(id) = images[index] {
                return Ok(id);
            }
            checkpoint()?;
            let img = gltf.images().nth(index).ok_or("bad image index")?;
            let data = match img.source() {
                gltf::image::Source::View { view, .. } => {
                    let buf = buffers.get(view.buffer().index()).ok_or("image buffer out of range")?;
                    let end = view.offset().checked_add(view.length()).ok_or("image view out of range")?;
                    buf.get(view.offset()..end).ok_or("image view out of range")?.to_vec()
                }
                gltf::image::Source::Uri { uri, .. } => read_uri(dir, uri, &mut dependencies)?,
            };
            let id = assets.add_texture(ImageData::decode(&data).map_err(|e| format!("image {index}: {e}"))?);
            images[index] = Some(id);
            Ok(id)
        };

        // Packed occlusion / roughness / metallic maps, by the images they are made of.
        let mut orm_cache: std::collections::HashMap<OrmKey, TextureId> = Default::default();
        let mut warned: Vec<String> = Vec::new();
        for mesh in gltf.meshes() {
            let mut prims = Vec::new();
            for p in mesh.primitives() {
                checkpoint()?;
                if p.mode() != gltf::mesh::Mode::Triangles {
                    log::warn!("{}: skipping non-triangle primitive", model.name);
                    continue;
                }
                let r = p.reader(get);
                let Some(positions) = r.read_positions() else { continue };
                let positions: Vec<[f32; 3]> = positions.collect();
                let uvs: Vec<[f32; 2]> =
                    r.read_tex_coords(0).map(|t| t.into_f32().collect()).unwrap_or_else(|| vec![[0.0, 0.0]; positions.len()]);
                let mut indices: Vec<u32> =
                    r.read_indices().map(|i| i.into_u32().collect()).unwrap_or_else(|| (0..positions.len() as u32).collect());
                indices.truncate(indices.len() / 3 * 3);
                if let Some(bad) = indices.iter().find(|&&i| i as usize >= positions.len()) {
                    return Err(err(format!("mesh index {bad} is out of range ({} vertices)", positions.len())));
                }
                let normals: Vec<[f32; 3]> = match r.read_normals() {
                    Some(n) => n.collect(),
                    None => smooth_normals(&positions, &indices),
                };
                let tangents: Vec<[f32; 4]> = r.read_tangents().map(|values| values.collect()).unwrap_or_default();
                let vertices = (0..positions.len())
                    .map(|i| Vertex {
                        position: positions[i],
                        normal: normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
                        uv: uvs.get(i).copied().unwrap_or([0.0, 0.0]),
                        tangent: tangents.get(i).copied().unwrap_or_default(),
                    })
                    .collect();
                let skin = match (r.read_joints(0), r.read_weights(0)) {
                    (Some(j), Some(w)) => {
                        let joints: Vec<[u16; 4]> = j.into_u16().collect();
                        let weights: Vec<[f32; 4]> = w
                            .into_f32()
                            .map(|w| {
                                let s = w[0] + w[1] + w[2] + w[3];
                                if s > 0.0 { w.map(|x| x / s) } else { [1.0, 0.0, 0.0, 0.0] }
                            })
                            .collect();
                        (joints.len() == positions.len() && weights.len() == positions.len()).then_some(SkinWeights { joints, weights })
                    }
                    _ => None,
                };
                let m = p.material();
                let pbr = m.pbr_metallic_roughness();
                let f = pbr.base_color_factor();
                let mut material = Material {
                    color: Color::rgba(to_srgb(f[0]), to_srgb(f[1]), to_srgb(f[2]), f[3]),
                    unlit: m.unlit(),
                    double_sided: m.double_sided(),
                    blend: match m.alpha_mode() {
                        gltf::material::AlphaMode::Blend => crate::material::BlendMode::Alpha,
                        _ => crate::material::BlendMode::Opaque,
                    },
                    // Kept for `obj.pbr = true`; models keep the classic look by default.
                    metallic: pbr.metallic_factor().clamp(0.0, 1.0),
                    roughness: pbr.roughness_factor().clamp(0.0, 1.0),
                    emissive: {
                        let e = m.emissive_factor();
                        Color::rgb(to_srgb(e[0]), to_srgb(e[1]), to_srgb(e[2]))
                    },
                    alpha_cutoff: match m.alpha_mode() {
                        gltf::material::AlphaMode::Mask => m.alpha_cutoff().unwrap_or(0.5).clamp(0.0, 1.0),
                        // Opaque means opaque: the alpha of the texture is ignored.
                        _ => 0.0,
                    },
                    ..Default::default()
                };
                let mut unsupported = |what: &str, on: bool| {
                    if on && !warned.contains(&what.to_string()) {
                        warned.push(what.to_string());
                        log::warn!("{}: {what} is not supported and was ignored", model.name);
                    }
                };
                unsupported("COLOR_0 (vertex colors)", r.read_colors(0).is_some());
                unsupported("morph targets", p.morph_targets().len() > 0);
                unsupported(
                    "a second UV set (TEXCOORD_1)",
                    [
                        pbr.base_color_texture().map(|t| t.tex_coord()),
                        pbr.metallic_roughness_texture().map(|t| t.tex_coord()),
                        m.normal_texture().map(|t| t.tex_coord()),
                        m.occlusion_texture().map(|t| t.tex_coord()),
                        m.emissive_texture().map(|t| t.tex_coord()),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|set| set != 0),
                );
                if let Some(info) = m.emissive_texture() {
                    match image(info.texture().source().index(), assets) {
                        Ok(id) => material.emissive_map = Some(id),
                        Err(e) => log::warn!("{}: {e}", model.name),
                    }
                }
                let mr = pbr.metallic_roughness_texture().map(|t| t.texture().source().index());
                let ao = m.occlusion_texture().map(|t| (t.texture().source().index(), t.strength()));
                if mr.is_some() || ao.is_some() {
                    let key = (mr, ao.map(|(i, s)| (i, s.to_bits())));
                    let made = match orm_cache.get(&key) {
                        Some(id) => Ok(*id),
                        None => {
                            let mr = mr.map(|i| image(i, assets)).transpose();
                            let ao = ao.map(|(i, s)| image(i, assets).map(|t| (t, s))).transpose();
                            match (mr, ao) {
                                (Ok(mr), Ok(ao)) => pack_orm(assets, mr, ao),
                                (Err(e), _) | (_, Err(e)) => Err(e),
                            }
                        }
                    };
                    match made {
                        Ok(id) => {
                            orm_cache.insert(key, id);
                            material.orm_map = Some(id);
                        }
                        Err(e) => log::warn!("{}: {e}", model.name),
                    }
                }
                if let Some(info) = pbr.base_color_texture() {
                    match image(info.texture().source().index(), assets) {
                        Ok(id) => material.texture = Some(id),
                        Err(e) => log::warn!("{}: {e}", model.name),
                    }
                }
                // KHR_materials_pbrSpecularGlossiness (older exporters): the diffuse part is the base color.
                if let Some(sg) = m.pbr_specular_glossiness() {
                    let f = sg.diffuse_factor();
                    material.color = Color::rgba(to_srgb(f[0]), to_srgb(f[1]), to_srgb(f[2]), f[3]);
                    material.roughness = (1.0 - sg.glossiness_factor()).clamp(0.0, 1.0);
                    if let Some(info) = sg.diffuse_texture() {
                        match image(info.texture().source().index(), assets) {
                            Ok(id) => material.texture = Some(id),
                            Err(e) => log::warn!("{}: {e}", model.name),
                        }
                    }
                }
                if let Some(info) = m.normal_texture() {
                    match image(info.texture().source().index(), assets) {
                        Ok(id) => material.normal_map = Some(id),
                        Err(e) => log::warn!("{}: {e}", model.name),
                    }
                }
                let mesh_id = assets.add_mesh(MeshData::new(vertices, indices));
                prims.push(Primitive { mesh: mesh_id, material, skin, lod: Vec::new() });
            }
            model.meshes.push(prims);
        }

        for node in gltf.nodes() {
            let (t, r, s) = node.transform().decomposed();
            model.nodes.push(ModelNode {
                name: node.name().map(str::to_owned).unwrap_or_else(|| format!("node{}", node.index())),
                parent: None,
                children: node.children().map(|c| c.index()).collect(),
                translation: Vec3::from_array(t),
                // A zero (or broken) quaternion in the file is no rotation, not NaN.
                rotation: unit_quat(Quat::from_array(r)),
                scale: Vec3::from_array(s),
                mesh: node.mesh().map(|m| m.index()),
                skin: node.skin().map(|s| s.index()),
            });
        }
        for i in 0..model.nodes.len() {
            for c in model.nodes[i].children.clone() {
                if let Some(n) = model.nodes.get_mut(c) {
                    n.parent = Some(i);
                }
            }
        }
        check_tree(&model.nodes).map_err(err)?;
        model.roots = match gltf.default_scene().or_else(|| gltf.scenes().next()) {
            Some(scene) => scene.nodes().map(|n| n.index()).collect(),
            None => (0..model.nodes.len()).filter(|&i| model.nodes[i].parent.is_none()).collect(),
        };

        for skin in gltf.skins() {
            checkpoint()?;
            let joints: Vec<usize> = skin.joints().map(|j| j.index()).collect();
            let inverse_bind: Vec<Mat4> = match skin.reader(get).read_inverse_bind_matrices() {
                Some(m) => m.map(|c| Mat4::from_cols_array_2d(&c)).collect(),
                None => vec![Mat4::IDENTITY; joints.len()],
            };
            model.skins.push(Skin { joints, inverse_bind });
        }

        for (ai, anim) in gltf.animations().enumerate() {
            let mut clip = Clip {
                name: anim.name().map(str::to_owned).unwrap_or_else(|| format!("animation{ai}")),
                duration: 0.0,
                channels: Vec::new(),
            };
            for ch in anim.channels() {
                checkpoint()?;
                let r = ch.reader(get);
                let (Some(inputs), Some(outputs)) = (r.read_inputs(), r.read_outputs()) else { continue };
                use gltf::animation::util::ReadOutputs;
                let (property, values): (Property, Vec<Vec4>) = match outputs {
                    ReadOutputs::Translations(v) => (Property::Translation, v.map(|p| Vec3::from_array(p).extend(0.0)).collect()),
                    ReadOutputs::Scales(v) => (Property::Scale, v.map(|p| Vec3::from_array(p).extend(0.0)).collect()),
                    ReadOutputs::Rotations(v) => (Property::Rotation, v.into_f32().map(Vec4::from_array).collect()),
                    ReadOutputs::MorphTargetWeights(_) => continue,
                };
                let interpolation = match ch.sampler().interpolation() {
                    gltf::animation::Interpolation::Step => Interpolation::Step,
                    gltf::animation::Interpolation::Linear => Interpolation::Linear,
                    gltf::animation::Interpolation::CubicSpline => Interpolation::Cubic,
                };
                let times: Vec<f32> = inputs.collect();
                let need = if interpolation == Interpolation::Cubic { times.len() * 3 } else { times.len() };
                if times.is_empty() || values.len() < need {
                    continue;
                }
                clip.duration = clip.duration.max(*times.last().unwrap_or(&0.0));
                clip.channels.push(Channel { node: ch.target().node().index(), property, interpolation, times, values });
            }
            model.clips.push(clip);
        }

        // Bind-pose bounds (skinned meshes use their own vertex positions, like most viewers).
        for (i, n) in model.nodes.iter().enumerate() {
            if let Some(m) = n.mesh {
                let matrix = if n.skin.is_some() { Mat4::IDENTITY } else { model.node_matrix(i) };
                for p in &model.meshes[m] {
                    model.bounds = model.bounds.union(&assets.mesh_bounds(p.mesh).transform(&matrix));
                }
            }
        }
        model.dependencies = dependencies;
        Ok(model)
    }
}

/// The images an ORM map is made of: metallic-roughness, and occlusion with the bits of its strength.
type OrmKey = (Option<usize>, Option<(usize, u32)>);

/// One map with R = occlusion, G = roughness, B = metallic out of the glTF textures (either may be missing; they may have
/// different sizes, then the larger one decides).
fn pack_orm(assets: &mut Assets, mr: Option<TextureId>, ao: Option<(TextureId, f32)>) -> Result<TextureId, String> {
    let get = |t: TextureId| assets.texture(t).filter(|i| i.width > 0 && i.height > 0).ok_or("empty texture");
    let mr = mr.map(get).transpose()?;
    let ao = match ao {
        Some((t, s)) => Some((get(t)?, s.clamp(0.0, 1.0))),
        None => None,
    };
    let (w, h) = [mr, ao.map(|a| a.0)].into_iter().flatten().fold((1, 1), |(w, h), i| (w.max(i.width), h.max(i.height)));
    let at = |i: &ImageData, x: u32, y: u32| i.pixel(x * i.width / w, y * i.height / h);
    let mut pixels = Vec::with_capacity(ImageData::byte_len(w, h).unwrap_or(0));
    for y in 0..h {
        for x in 0..w {
            let occlusion = match ao {
                Some((i, s)) => (255.0 * (1.0 + s * (f32::from(at(i, x, y)[0]) / 255.0 - 1.0))).round() as u8,
                None => 255,
            };
            let [_, rough, metal, _] = mr.map_or([255; 4], |i| at(i, x, y));
            pixels.extend([occlusion, rough, metal, 255]);
        }
    }
    let packed = ImageData::try_new(w, h, pixels)?;
    Ok(assets.add_texture(packed))
}

fn to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

fn smooth_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut n = vec![Vec3::ZERO; positions.len()];
    for t in indices.as_chunks::<3>().0 {
        let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
        if a >= n.len() || b >= n.len() || c >= n.len() {
            continue;
        }
        let (pa, pb, pc) = (Vec3::from(positions[a]), Vec3::from(positions[b]), Vec3::from(positions[c]));
        let f = (pb - pa).cross(pc - pa);
        n[a] += f;
        n[b] += f;
        n[c] += f;
    }
    n.into_iter().map(|v| v.normalize_or(Vec3::Y).to_array()).collect()
}

/// Reads an external file or a `data:...;base64,` URI.
fn read_uri(dir: &Path, uri: &str, dependencies: &mut BTreeMap<String, [u8; 32]>) -> Result<Vec<u8>, String> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (_, data) = rest.split_once(";base64,").ok_or("unsupported data URI")?;
        return base64_decode(data).ok_or_else(|| "bad base64 data".into());
    }
    let rel = external_model_path(uri)
        .ok_or_else(|| format!("refusing external file '{uri}': model files may only reference files next to / below the model"))?;
    let bytes = crate::vfs::read(&dir.join(&rel))?;
    let mut hash = crate::sha256::Sha256::new();
    hash.update(&bytes);
    dependencies.insert(rel.to_string_lossy().replace('\\', "/"), hash.finalize());
    Ok(bytes)
}

/// A relative path that stays inside its base folder (no absolute paths, drive letters, URL
/// schemes or `..` climbing out). A downloaded model cannot read arbitrary files.
/// Resolves an external glTF URI within its model folder.
pub fn external_model_path(uri: &str) -> Option<std::path::PathBuf> {
    safe_relative(&percent_decode(uri))
}

fn safe_relative(uri: &str) -> Option<std::path::PathBuf> {
    use std::path::Component;
    // Any ':' (drive letters anywhere in the path, NTFS streams, URLs): PathBuf::push of C:x replaces the base on Windows.
    if uri.contains(':') || uri.contains('\0') || uri.starts_with('/') || uri.starts_with('\\') {
        return None;
    }
    let mut out = std::path::PathBuf::new();
    for c in Path::new(&uri.replace('\\', "/")).components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 3 <= b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_sandbox() {
        assert_eq!(safe_relative("textures/a.png").unwrap(), std::path::PathBuf::from("textures/a.png"));
        assert_eq!(safe_relative("./x/../b.bin").unwrap(), std::path::PathBuf::from("b.bin"));
        for bad in [
            "../secret.txt",
            "/etc/passwd",
            "C:/Windows/win.ini",
            "a/../../b",
            "http://x/y.png",
            "\\\\server\\share",
            "",
            "a/C:x.png",
            "tex/D:/y.png",
            "a.png:ads",
        ] {
            assert!(safe_relative(bad).is_none(), "{bad}");
        }
        assert_eq!(percent_decode("a%20b%20"), "a b ");
    }

    fn node(name: &str, parent: Option<usize>) -> ModelNode {
        ModelNode {
            name: name.into(),
            parent,
            children: Vec::new(),
            translation: Vec3::Y,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            mesh: None,
            skin: None,
        }
    }

    #[test]
    fn zero_quaternions_are_no_rotation() {
        assert_eq!(unit_quat(Quat::from_xyzw(0.0, 0.0, 0.0, 0.0)), Quat::IDENTITY);
        assert_eq!(unit_quat(Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0)), Quat::IDENTITY);
        let q = unit_quat(Quat::from_xyzw(0.0, 2.0, 0.0, 0.0));
        assert!((q.length() - 1.0).abs() < 1e-6 && q.y > 0.99);
        let ch = Channel {
            node: 0,
            property: Property::Rotation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0],
            values: vec![Vec4::ZERO, Vec4::ZERO],
        };
        assert!(ch.sample(0.5).is_finite());
    }

    #[test]
    fn deep_rigs_are_computed_and_cycles_refused() {
        // 300 bones in a chain: the matrix of the last one has all 300 steps of 1 m.
        let mut m = ModelData::default();
        for i in 0..300usize {
            m.nodes.push(node("b", i.checked_sub(1)));
        }
        assert!(check_tree(&m.nodes).is_ok());
        assert!((m.node_matrix(299).w_axis.y - 300.0).abs() < 1e-2, "{}", m.node_matrix(299).w_axis.y);
        m.nodes[0].parent = Some(299);
        assert!(check_tree(&m.nodes).unwrap_err().contains("own ancestor"));
        assert!(m.node_matrix(10).is_finite(), "a walk over a cycle still ends");
    }

    #[test]
    fn base64() {
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(percent_decode("a%20b.bin"), "a b.bin");
    }

    #[test]
    fn channel_sampling() {
        let ch = Channel {
            node: 0,
            property: Property::Translation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0, 2.0],
            values: vec![Vec4::ZERO, Vec4::new(2.0, 0.0, 0.0, 0.0), Vec4::new(2.0, 4.0, 0.0, 0.0)],
        };
        assert_eq!(ch.sample(0.5).x, 1.0);
        assert_eq!(ch.sample(1.5).y, 2.0);
        assert_eq!(ch.sample(9.0).y, 4.0);
        assert_eq!(ch.sample(-1.0).x, 0.0);
    }
}
