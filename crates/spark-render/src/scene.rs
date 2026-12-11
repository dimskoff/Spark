//! The 3D scene pass: culling, batching, shadow passes and the main color pass.

use std::collections::HashMap;

use spark_core::material::BlendMode;
use spark_core::{Mat4, ObjectId, ShaderKind, TextureFilter, Vec3, World};

use crate::clusters::build_clusters;
use crate::consts::*;
use crate::culling::*;
use crate::gi_probes::{VoxelObject, world_bounds};
use crate::gpu_util::*;
use crate::lighting::*;
use crate::pass_graph::{FrameGraph, PassKind, ScenePasses};
use crate::renderer::*;
use crate::resources::*;
use crate::stats::*;
use crate::uniforms::*;

/// A camera that moves farther than this in one frame (metres) or turns more than about 45 degrees has cut to another shot.
const CAMERA_CUT_DISTANCE: f32 = 10.0;
const CAMERA_CUT_COS: f32 = 0.7;

/// Which part of the (possibly split) 3D color pass one call draws. Glass forces the split so its refraction samples
/// only opaque pixels; a game without glass keeps the single pass.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ScenePhase {
    Opaque,
    Transparent,
}

/// Moves the image by a part of a pixel (clip space).
fn taa_shift(frame: u64, size: (u32, u32)) -> Mat4 {
    let halton = |mut i: u64, base: u64| {
        let (mut f, mut r) = (1.0, 0.0);
        while i > 0 {
            f /= base as f32;
            r += f * (i % base) as f32;
            i /= base;
        }
        r - 0.5
    };
    let i = frame % 8 + 1;
    let offset = Vec3::new(halton(i, 2) * 2.0 / size.0 as f32, halton(i, 3) * 2.0 / size.1 as f32, 0.0);
    Mat4::from_translation(offset)
}

impl Renderer {
    /// Draws the scene. `Err` when the frame cannot be drawn safely (see `check_instance_budget`), instead of
    /// recording an invalid draw.
    pub(crate) fn draw_scene(&mut self, encoder: &mut wgpu::CommandEncoder, world: &World) -> Result<FrameStats, String> {
        self.sync_assets(&world.assets);
        self.skin_models(encoder, world);
        self.sync_shaders(&world.assets);
        let rs = &world.render;
        // Automatic exposure: poll last frame's meter and adapt before this frame's numbers are written. The result
        // reaches the shaders through the frame block (`fog_height.z`) and the `auto_exposure` post pass.
        self.exposure_begin(rs.postfx.auto_exposure.as_ref(), world.time.dt);
        let samples = self.supported_samples(rs.msaa.max(1));
        self.ensure_scene_target(rs.internal_size(self.width, self.height), samples);
        let internal = self.scene_target.as_ref().expect("scene target").size; // ensure_scene_target() was called
        self.ssr.sync(&self.device, rs.ssr > 0.0 || rs.ssgi > 0.0 || rs.contact_shadows > 0.0, internal, self.scene_format);
        // Culling phase 2: the previous frame's depth, reduced and read back, becomes the pyramid `occluded` tests
        // against below. A failed readback only costs this frame's occlusion, never the frame.
        if let Err(err) = self.occlusion_begin() {
            log::warn!("occlusion readback failed, drawing without phase 2 this frame: {err}");
        }
        // The GPU cull pass reads its two counters a frame later: poll them without waiting, then build this frame.
        self.gpu_cull.begin_frame(&self.device);

        let scene = &world.scene;
        let cam = &scene.camera;
        let aspect = self.width as f32 / self.height as f32;
        let (view, plain_proj) = (cam.view(), cam.render_projection(aspect));
        // A new level or a restart: shadow cubes and the temporal history show the old one. A camera cut: the history.
        let forward = view.inverse().transform_vector3(Vec3::NEG_Z).normalize_or_zero();
        let level = world.level().generation;
        let cut = self.last_camera.is_some_and(|(p, f)| p.distance(cam.position) > CAMERA_CUT_DISTANCE || f.dot(forward) < CAMERA_CUT_COS);
        if level != self.seen_level {
            self.seen_level = level;
            self.light_slots = [None; MAX_SHADOWED];
            self.forget_history();
            // The depth in hand was rendered for another level's camera: nothing is culled until one is recorded.
            self.forget_occlusion();
            self.ssr.forget();
            self.ssgi.forget();
        } else if cut {
            self.forget_history();
            self.forget_occlusion();
            self.ssr.forget();
            self.ssgi.forget();
        }
        self.last_camera = Some((cam.position, forward));
        // Temporal antialiasing: a sub-pixel shift that changes every frame (Halton points).
        let shift = if rs.postfx.taa { taa_shift(world.time.frame, internal) } else { Mat4::IDENTITY };
        let proj = shift * plain_proj;
        let view_proj = proj * view;
        let planes = frustum_planes(&view_proj);
        let sun = scene.sun.color.to_linear();
        let si = scene.sun.intensity;
        let (fog_color, fog) = match scene.fog {
            Some(f) => (f.color.to_linear(), [f.near, f.far, 1.0, world.render.volumetric_light.max(0.0)]),
            None => ([0.0; 4], [0.0; 4]),
        };

        // World matrices + visibility of every object in one O(n) pass (interpolated bodies).
        let mut mats = std::mem::take(&mut self.world_matrices);
        let mut vis = std::mem::take(&mut self.world_visible);
        scene.compute_world_transforms(world.time.alpha(), &mut mats, &mut vis);
        // Glass needs the opaque image of this frame copied before any blended pixel is drawn: keep the copy (and its
        // mip chain) only while a transmissive object is visible, so a game without glass pays nothing.
        let transmission_on =
            scene.iter().any(|(id, obj)| obj.mesh.is_some() && vis[id.index() as usize] && obj.material.transmission > 0.0);
        self.transmission.sync(&self.device, transmission_on, internal, self.scene_format);
        let SelectedLights { mut lights, dropped: lights_dropped, shadows: shadow_requests } = collect_lights(scene, &mats, &vis, &planes);
        let light_count = lights.len();
        // Diffuse probes: the bounce light of the whole scene, including geometry past the screen edge. Only opaque
        // meshes are solid to a probe ray; a transparent one lets light through and is left out.
        match rs.gi_probes {
            Some(settings) => {
                let mut objects = Vec::new();
                for (id, obj) in scene.iter() {
                    let i = id.index() as usize;
                    if obj.mesh.is_none() || !vis[i] || obj.material.is_transparent() {
                        continue;
                    }
                    let bounds = obj.local_bounds();
                    if bounds.is_empty() {
                        continue;
                    }
                    let (min, max) = world_bounds(&mats[i], bounds.min, bounds.max);
                    let color = obj.material.color.to_linear();
                    // An unlit surface shows its color as is, so to a probe it is a light source, not a reflector.
                    let emissive = if obj.material.unlit { color } else { obj.material.emissive.to_linear() };
                    objects.push(VoxelObject {
                        min,
                        max,
                        albedo: [color[0], color[1], color[2]],
                        emissive: [emissive[0], emissive[1], emissive[2]],
                    });
                }
                self.gi_probes.sync(
                    &self.queue,
                    Some(settings),
                    world.time.frame,
                    cam.position,
                    &objects,
                    scene.sun.direction.normalize_or(Vec3::NEG_Y),
                    [sun[0] * si, sun[1] * si, sun[2] * si],
                );
            }
            None => self.gi_probes.off(),
        }
        self.decals.sync(&self.queue, world);
        self.probes.sync(&self.queue, world);
        // Shadow cubes of point / spot lights (light.shadows = true), the closest `light_shadows` of them.
        let light_max = (rs.light_shadows as usize).min(MAX_SHADOWED);
        let light_size = rs.light_shadow_size.clamp(64, self.device.limits().max_texture_dimension_2d.min(2048));
        let want_light_shadows = light_max > 0 && !shadow_requests.is_empty();
        let layers = (light_max * 6) as u32;
        if want_light_shadows && self.light_shadow.as_ref().is_none_or(|m| m.size != light_size || m.layers.len() as u32 != layers) {
            self.light_shadow = Some(light_shadow_map(&self.device, light_size, layers));
            for s in self.light_slots.iter_mut().flatten() {
                s.fresh = false;
            }
        } else if !want_light_shadows {
            self.light_shadow = None;
            self.light_slots = [None; MAX_SHADOWED];
        }
        let light_render = if want_light_shadows {
            assign_light_shadows(
                &mut self.light_slots,
                &mut self.light_shadow_cursor,
                shadow_requests,
                light_max,
                rs.light_shadow_updates as usize,
                &mut lights,
            )
        } else {
            Vec::new()
        };
        let mut light_vps = [[[0.0f32; 4]; 4]; SHADOW_FACES];
        for (i, s) in self.light_slots.iter().enumerate() {
            if let Some(s) = s {
                for face in 0..6 {
                    light_vps[i * 6 + face] = light_face_view_proj(s.position, s.range, face).to_cols_array_2d();
                }
            }
        }

        // Sun shadow map.
        let max_dim = self.device.limits().max_texture_dimension_2d;
        let shadow_size = rs.shadow_size.clamp(256, max_dim.min(8192));
        let shadows = rs.shadows && si > 0.0 && rs.shadow_distance > 0.0;
        let cascade_count = if shadows { rs.shadow_cascades.clamp(1, MAX_CASCADES as u32) } else { 1 };
        if shadows && self.shadow.as_ref().is_none_or(|m| m.size != shadow_size || m.layers.len() as u32 != cascade_count) {
            self.shadow = Some(shadow_map(&self.device, shadow_size, cascade_count));
            self.frame_group_stale = true;
        } else if !shadows {
            self.shadow = None;
        }
        let sky = scene.sky;
        let sky_cube = sky.and_then(|s| s.cubemap).map(|c| c.0 as usize).filter(|&c| c < self.cubemaps.len());
        let sky_cube_id = sky.and_then(|s| s.cubemap).filter(|c| (c.0 as usize) < self.cubemaps.len());
        // The prefiltered sky (irradiance / specular cubes) is regenerated when the sky changes;
        // its generation is part of the bind group key. Do this before the key is compared.
        self.sync_ibl(&world.assets, sky, sky_cube_id, world.time.frame);
        let key = (
            self.shadow.as_ref().map(|m| m.size * 8 + m.layers.len() as u32),
            sky_cube,
            self.light_shadow.as_ref().map(|m| m.size * 64 + m.layers.len() as u32),
            self.ibl.generation,
            (self.ssr.generation << 32) | (self.ssgi.generation & 0xffff_ffff),
            self.transmission.generation,
        );
        if key != self.frame_group_key || std::mem::take(&mut self.frame_group_stale) {
            let shadow_view = self.shadow.as_ref().map_or(&self.shadow_dummy.view, |m| &m.view);
            let sky_view = sky_cube.map_or(&self.sky_dummy.view, |c| &self.cubemaps[c].view);
            let light_shadow_view = self.light_shadow.as_ref().map_or(&self.light_shadow_dummy.view, |m| &m.view);
            self.frame_bind_group = frame_bind_group(
                &self.device,
                &self.frame_layout,
                &self.frame_buffer,
                &self.lights_buffer,
                &self.clusters_buffer,
                shadow_view,
                &self.shadow_sampler,
                sky_view,
                &self.sky_sampler,
                light_shadow_view,
                &self.ibl.diffuse.view,
                &self.ibl.specular.view,
                &self.ibl.lut,
                self.ssr.views(),
                (&self.decals.buffer, &self.decals.view),
                (&self.probes.buffer, &self.probes.view),
                self.ssgi.view(),
                self.transmission.view(),
                self.gi_probes.view(),
            );
            // The capture passes bind the same resources with the probe frame uniform instead.
            self.probe_frame_bind_group = frame_bind_group(
                &self.device,
                &self.frame_layout,
                &self.probe_frame_buffer,
                &self.lights_buffer,
                &self.clusters_buffer,
                shadow_view,
                &self.shadow_sampler,
                sky_view,
                &self.sky_sampler,
                light_shadow_view,
                &self.ibl.diffuse.view,
                &self.ibl.specular.view,
                &self.ibl.lut,
                self.ssr.views(),
                (&self.decals.buffer, &self.decals.view),
                (&self.probes.buffer, &self.probes.view),
                self.ssgi.view(),
                self.transmission.view(),
                self.gi_probes.view(),
            );
            self.frame_group_key = key;
        }
        let cascades = if shadows {
            sun_cascades(cam, aspect, scene.sun.direction, rs.shadow_distance, shadow_size, cascade_count as usize)
        } else {
            vec![(Mat4::IDENTITY, f32::MAX, 0.0)]
        };
        // (view-projection, end, texel) of cascade `i`; the last one stands for those that do not exist.
        let cascade = |i: usize| cascades[i.min(cascades.len() - 1)];
        let texel_world = cascades[0].2;

        let t = &world.time;
        let (probes, probes_info) = self.gi_probes.frame_params();
        // Only a new frame moves the history (a screenshot of the same frame keeps it).
        if self.camera_history.is_none_or(|(f, _, _)| f != t.frame) {
            let plain = plain_proj * view;
            self.prev_view_proj = self.camera_history.map_or(plain, |(_, vp, _)| vp);
            // The image and depth copied for SSR / SSGI / contact shadows were drawn with the frame's own jitter.
            self.history_view_proj = self.camera_history.map_or(view_proj, |(_, _, vp)| vp);
            self.camera_history = Some((t.frame, plain, view_proj));
        }
        // The history image and depth were drawn with last frame's jitter, `prev_view_proj` carries this frame's: the
        // two matrices differ by a clip-space translation only, so that translation is all the shaders need to
        // reproject into the history exactly. (Two full history matrices would not fit the frame block's budget.)
        let prev_uniform = shift * self.prev_view_proj;
        let history_shift = (self.history_view_proj * prev_uniform.inverse()).w_axis.truncate();
        let frame = FrameUniform {
            view_proj: view_proj.to_cols_array_2d(),
            view: view.to_cols_array_2d(),
            proj: proj.to_cols_array_2d(),
            inv_view_proj: view_proj.inverse().to_cols_array_2d(),
            camera_pos: cam.position.extend(1.0).to_array(),
            camera: [cam.near.max(0.0001), cam.far, cam.fov.clamp(1.0, 179.0).to_radians(), aspect],
            screen: [internal.0 as f32, internal.1 as f32, self.width as f32, self.height as f32],
            time: [t.elapsed as f32, t.dt, t.unscaled_elapsed as f32, t.frame as f32],
            sun_dir: scene.sun.direction.normalize_or(Vec3::NEG_Y).extend(0.0).to_array(),
            sun_color: [sun[0] * si, sun[1] * si, sun[2] * si, 1.0],
            ambient: scene.ambient.to_linear(),
            fog_color,
            fog,
            light_count: [light_count as u32, self.decals.count, self.probes.count, 0],
            shadow_view_proj: cascades[0].0.to_cols_array_2d(),
            shadow: [flag(shadows), 1.0 / shadow_size as f32, texel_world * 1.5, rs.shadow_distance],
            // With the shift of this frame: the difference to `view_proj` is the motion alone.
            prev_view_proj: prev_uniform.to_cols_array_2d(),
            // Back to the matrix the history was actually rendered with: its jitter, not this frame's.
            history_shift: history_shift.extend(0.0).to_array(),
            sky_top: sky.map_or([0.0; 4], |s| s.top.to_linear()),
            sky_bottom: sky.map_or([0.0; 4], |s| s.bottom.to_linear()),
            sky: match sky {
                Some(s) => [
                    1.0,
                    if sky_cube.is_some() && s.blend > 0.0 { s.blend.min(1.0) } else { 0.0 }, // NaN -> 0
                    s.lighting.max(0.0),
                    sky_cube.map_or(1, |c| self.cubemaps[c].mips) as f32,
                ],
                None => [0.0; 4],
            },
            light_shadow_view_proj: light_vps,
            light_shadow: [flag(self.light_shadow.is_some()), 1.0 / light_size as f32, flag(rs.light_shadow_soft), 0.0],
            shadow_cascades: std::array::from_fn(|i| cascade(i).0.to_cols_array_2d()),
            shadow_splits: std::array::from_fn(|i| cascade(i).1),
            shadow_offsets: std::array::from_fn(|i| cascade(i).2 * 1.5),
            shadow_count: [cascades.len() as u32, 0, 0, 0],
            // One mip per roughness level: the shader turns roughness into a level with this.
            // y = screen-space reflection strength (0 until a frame is in the history), z = its march distance in metres.
            ibl: [
                if self.ibl.enabled { self.ibl.specular.mips as f32 } else { 0.0 },
                if self.ssr.ready() { rs.ssr.clamp(0.0, 1.0) } else { 0.0 },
                rs.ssr_distance.max(0.1),
                rs.debug_view.index() as f32,
            ],
            gi: [
                if self.ssgi.ready() { rs.ssgi.clamp(0.0, 1.0) } else { 0.0 },
                rs.ssgi_distance.max(0.1),
                if self.ssr.ready() { rs.contact_shadows.clamp(0.0, 1.0) } else { 0.0 },
                rs.contact_shadow_length.max(0.01),
            ],
            fog_height: [rs.fog_falloff.max(0.0), rs.fog_height, self.exposure.multiplier(), 0.0],
            probes,
            probes_info,
        };
        // The light list is its own storage buffer (group 0, binding 6): upload it once, after the shadow slots
        // were written into `params.y`.
        if !lights.is_empty() {
            self.queue.write_buffer(&self.lights_buffer, 0, bytemuck::cast_slice(&lights));
        }
        // The cluster grid of this frame: which lights each cell of the view can see (see `clusters.rs`). Its header
        // carries the grid size, so it is uploaded every frame, empty scene included.
        let grid = build_clusters(&lights, cam, &view, aspect);
        self.queue.write_buffer(&self.clusters_buffer, 0, bytemuck::cast_slice(&grid.words[..grid.upload_words]));
        if !light_render.is_empty() {
            let stride = self.light_shadow_stride as usize;
            let mut views = vec![0u8; stride * SHADOW_FACES];
            for (i, vp) in light_vps.iter().enumerate() {
                views[i * stride..i * stride + 64].copy_from_slice(bytemuck::bytes_of(vp));
            }
            self.queue.write_buffer(&self.light_shadow_buffer, 0, &views);
        }
        if shadows {
            let stride = self.light_shadow_stride as usize;
            let mut views = vec![0u8; stride * MAX_CASCADES];
            for (i, c) in cascades.iter().enumerate() {
                views[i * stride..i * stride + 64].copy_from_slice(bytemuck::bytes_of(&c.0.to_cols_array_2d()));
            }
            self.queue.write_buffer(&self.shadow_buffer, 0, &views);
        }

        // Candidates: everything visible in the camera or casting into the shadow map.
        let mut cands = std::mem::take(&mut self.candidates);
        cands.clear();
        // The lights a cluster could not list join the ones the budget left out: a light is only "dropped" when it
        // reached no cluster at all; the pairs cut from a full cluster are the separate overflow counter.
        let (gpu_culled, gpu_visible) = self.gpu_cull.stats();
        let mut stats = FrameStats {
            internal_size: internal,
            lights_dropped: (lights_dropped as u32).saturating_add(grid.unlisted),
            cluster_overflow: grid.overflow,
            clusters: grid.occupied,
            cluster_lights: grid.index_entries,
            cluster_max: grid.max_lights,
            gpu_culled,
            gpu_visible,
            ..Default::default()
        };
        // GPU culling keeps every drawable object in the color order and lets the compute pass reject it, so the
        // stats above stay the CPU's decision while `gpu_*` report what the GPU actually did.
        let gpu = self.gpu_cull.is_effective();
        let fallback = self.asset_shader(rs.shader, ShaderKind::Surface).unwrap_or(ShaderRef::Default);
        for (id, obj) in scene.iter() {
            if obj.mesh.is_none() {
                continue;
            }
            let i = id.index() as usize;
            if !vis[i] {
                continue;
            }
            let model = mats[i];
            let m = &obj.material;
            let bounds = obj.local_bounds();
            let center = model.transform_point3(if bounds.is_empty() { Vec3::ZERO } else { (bounds.min + bounds.max) * 0.5 });
            // Level of detail by camera distance; a missing / empty LOD mesh falls back to the base mesh.
            let uploaded = |m: Option<spark_core::MeshId>| m.map(|m| m.0 as usize).filter(|&m| matches!(self.meshes.get(m), Some(Some(_))));
            let Some(mesh) = uploaded(obj.mesh_at(center.distance(cam.position))).or_else(|| uploaded(obj.mesh)) else { continue };
            let Some(Some(gpu_mesh)) = self.meshes.get(mesh) else { continue };
            let in_view = !outside_frustum(&(view_proj * model), &bounds);
            let transparent = m.is_transparent();
            let mut caster = 0u8;
            if shadows && m.cast_shadow && !transparent {
                for (i, c) in cascades.iter().enumerate() {
                    if !outside_frustum(&(c.0 * model), &bounds) {
                        caster |= 1 << i;
                    }
                }
            }
            let scale = model.x_axis.truncate().length().max(model.y_axis.truncate().length()).max(model.z_axis.truncate().length());
            let radius = if bounds.is_empty() { 0.0 } else { (bounds.max - bounds.min).length() * 0.5 * scale };
            let light_caster = m.cast_shadow
                && !transparent
                && light_render.iter().any(|&(_, p, r)| center.distance_squared(p) < (r + radius) * (r + radius));
            // Culling phase 2: the previous frame's depth can prove an in-view opaque object fully hidden. It leaves
            // the color pass exactly like a frustum-culled object would, so it still casts into the sun cascades and
            // the light cubes; only a drawable one is dropped here.
            let hidden = in_view && !transparent && self.occluded(&bounds, &model, center, radius);
            if !in_view {
                stats.culled += 1;
            }
            if hidden {
                stats.occluded += 1;
            }
            // The CPU drops a rejected object only on the fallback path. With GPU culling every drawable object
            // keeps a record, so the pass can reject it from the same bounds and pyramid the CPU just used.
            let visible = in_view && !hidden;
            if !gpu && !visible && caster == 0 && !light_caster {
                continue;
            }
            let in_view = visible;
            let variant = match m.effective_blend() {
                BlendMode::Alpha => VARIANT_ALPHA,
                BlendMode::Additive => VARIANT_ADDITIVE,
                _ => 0,
                // Cloth is seen from both sides whatever its material says: a flag has no inside.
            } | if m.double_sided || obj.cloth.is_some() { VARIANT_DOUBLE_SIDED } else { 0 };
            let normal_map = m.normal_map.map(|t| t.0 as usize).filter(|&t| t < self.textures.len());
            let normal_two_channel = self.normal_map_is_two_channel(&world.assets, normal_map);
            let orm_map = m.orm_map.map(|t| t.0 as usize).filter(|&t| t < self.textures.len());
            let emissive_map = m.emissive_map.map(|t| t.0 as usize).filter(|&t| t < self.textures.len());
            let emissive = m.emissive.to_linear();
            // A terrain chunk reads its shared layer atlas (base), splat (ORM slot) and normal atlas from the
            // material; the uniforms carry the layer count, height range and per-layer tiling.
            let terrain = obj.terrain().and_then(|id| world.terrains.get(id));
            let (data, info, terrain_info) = match terrain {
                Some(t) => {
                    let size = t.size();
                    (
                        t.layer_tilings(),
                        [1.0 / size.x, 1.0 / size.y, flag(m.unlit), flag(m.pbr)],
                        [t.layers().len() as f32, t.max_height(), flag(t.splat_texture().is_some()), flag(t.normal_atlas().is_some())],
                    )
                }
                None => (m.data, [m.tiling.x, m.tiling.y, flag(m.unlit), flag(m.pbr)], [0.0; 4]),
            };
            // Blended pixels are only skipped when invisible; opaque ones are cut out below the material's cutoff.
            let cutoff = if transparent { 0.004 } else { m.alpha_cutoff };
            // A skinned instance is drawn from its own deformed vertices, which only exist for the mesh
            // its own skin deforms (an LOD swap would need another pose and is left to the base mesh).
            let skin = (world.animator.gpu_job(id).is_some_and(|job| job.mesh.0 as usize == mesh)
                && self.skinning.as_ref().is_some_and(|skinning| skinning.draw(id).is_some()))
            .then_some(id);
            cands.push(Candidate {
                id,
                batch: 0,
                uniform: ObjectUniform {
                    model: model.to_cols_array_2d(),
                    normal_matrix: normal_matrix(&model).to_cols_array_2d(),
                    color: m.color.to_linear(),
                    data,
                    info,
                    pbr: [
                        m.metallic,
                        m.roughness,
                        flag(normal_map.is_some()),
                        flag(orm_map.is_some()) + 2.0 * flag(emissive_map.is_some()) + 4.0 * flag(normal_two_channel),
                    ],
                    emissive: [emissive[0], emissive[1], emissive[2], cutoff],
                    coat: [m.clearcoat, m.clearcoat_roughness, m.sheen, m.sheen_roughness],
                    glass: [m.transmission.clamp(0.0, 1.0), m.ior.clamp(1.0, 3.0), m.thickness.max(0.0), 0.0],
                    glass_tint: {
                        let a = m.transmission_absorption();
                        [a[0], a[1], a[2], 0.0]
                    },
                    subsurface: [m.subsurface, m.subsurface_radius, m.subsurface_thickness, 0.0],
                    subsurface_tint: m.subsurface_color.to_linear(),
                    terrain: terrain_info,
                },
                shader: self.asset_shader(m.shader, ShaderKind::Surface).unwrap_or(fallback),
                variant,
                mesh,
                skin,
                texture: m.texture.map(|t| t.0 as usize).filter(|&t| t < self.textures.len()),
                normal_map,
                orm_map,
                emissive_map,
                depth: -view.transform_point3(center).z,
                in_view,
                caster,
                light_caster,
                center,
                radius,
                bounds,
                triangles: (gpu_mesh.index_count / 3) as u64,
            });
        }
        self.world_matrices = mats;
        self.world_visible = vis;

        // Pipelines for every (shader, variant) in use; broken shaders fall back to the default.
        let mut usable: HashMap<(ShaderRef, u8), bool> = HashMap::new();
        for c in cands.iter_mut().filter(|c| c.in_view || gpu) {
            let key = (c.shader, c.variant);
            let ok = match usable.get(&key) {
                Some(&ok) => ok,
                None => {
                    let ok = self.ensure_shader_pipeline(c.shader, (self.scene_format, c.variant, samples));
                    usable.insert(key, ok);
                    ok
                }
            };
            if !ok {
                c.shader = ShaderRef::Default;
                self.ensure_shader_pipeline(ShaderRef::Default, (self.scene_format, c.variant, samples));
            }
        }

        // Order: opaque grouped by batch (instanced), then transparent back to front.
        let mut order = std::mem::take(&mut self.order);
        order.clear();
        // One id per distinct draw identity: the opaque order sorts on it instead of on every material binding.
        let mut ids: HashMap<BatchKey, u32> = HashMap::new();
        for c in cands.iter_mut() {
            let next = ids.len() as u32;
            c.batch = *ids.entry(c.key()).or_insert(next);
        }
        if gpu {
            order.extend(0..cands.len() as u32);
        } else {
            order.extend((0..cands.len() as u32).filter(|&i| cands[i as usize].in_view));
        }
        let transparent = |c: &Candidate| c.variant & (VARIANT_ALPHA | VARIANT_ADDITIVE) != 0;
        order.sort_by(|&a, &b| {
            let (a, b) = (&cands[a as usize], &cands[b as usize]);
            match (transparent(a), transparent(b)) {
                (false, false) => a.batch.cmp(&b.batch),
                (true, true) => b.depth.total_cmp(&a.depth),
                (ta, tb) => ta.cmp(&tb),
            }
        });
        let scene_count = order.len();
        // What the color pass drew: visible objects minus the ones phase 2 proved hidden. In GPU mode the color order
        // also holds the rejected records, so the count comes from the candidates, not from the order's length.
        stats.instances = cands.iter().filter(|c| c.in_view).count() as u32;
        // One run of casters per cascade.
        let mut cascade_ends = Vec::with_capacity(cascades.len());
        for i in 0..cascades.len() {
            let start = order.len();
            order.extend((0..cands.len() as u32).filter(|&c| cands[c as usize].caster & (1 << i) != 0));
            order[start..].sort_by_key(|&c| cands[c as usize].mesh);
            cascade_ends.push(order.len());
        }
        let sun_end = order.len();
        // One run of casters per light cube to render (objects whose bounding sphere reaches the light). The object
        // carrying the light (a bulb mesh around it) would black the whole cube out, so it never casts for its own.
        let mut light_ends = Vec::with_capacity(light_render.len());
        for &(slot, p, r) in &light_render {
            let owner = self.light_slots[slot].map(|s| s.id);
            let start = order.len();
            order.extend((0..cands.len() as u32).filter(|&i| {
                let c = &cands[i as usize];
                c.light_caster && Some(c.id) != owner && c.center.distance_squared(p) < (r + c.radius) * (r + c.radius)
            }));
            order[start..].sort_by_key(|&i| cands[i as usize].mesh);
            light_ends.push(order.len());
        }

        // Every record of the frame (color, sun cascades and light cubes) goes into one storage buffer bound as one
        // binding, so the whole frame must fit that binding: refuse it here, before any record is written, instead of
        // binding more bytes than the device allows and drawing nothing reliable.
        let frame_records = order.len();
        let binding = self.device.limits().max_storage_buffer_binding_size;
        let instance_limit = instance_buffer_limit(binding);
        if let Err(err) = check_instance_budget(frame_records as u32, binding) {
            // Hand the frame's scratch buffers back: the error ends the frame before any pass was recorded.
            self.candidates = cands;
            self.order = order;
            return Err(err);
        }

        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        let mut batches = std::mem::take(&mut self.batches);
        let mut shadow_batches = std::mem::take(&mut self.shadow_batches);
        let mut light_batches = std::mem::take(&mut self.light_batches);
        let mut light_owner = std::mem::take(&mut self.light_batch_owner);
        let mut light_faces = std::mem::take(&mut self.light_batch_faces);
        batches.clear();
        shadow_batches.clear();
        light_batches.clear();
        light_owner.clear();
        light_faces.clear();
        let capacity = instance_capacity(binding);
        let mut owner = 0;
        let mut cascade_batches = std::mem::take(&mut self.cascade_batches);
        cascade_batches.clear();
        cascade_batches.resize(cascades.len(), (0, 0));
        let mut sun_owner = 0;
        // Every slot writes exactly one instance record, so the record index (`first_instance`) of the
        // next batch is the slot number itself.
        for (slot, &ci) in order.iter().enumerate() {
            let c = &cands[ci as usize];
            let shadow_part = slot >= scene_count;
            let light_part = slot >= sun_end;
            while light_part && slot >= light_ends[owner] {
                owner += 1;
            }
            let sun_part = shadow_part && !light_part;
            while sun_part && slot >= cascade_ends[sun_owner] {
                sun_owner += 1;
            }
            if !shadow_part && c.in_view {
                stats.triangles += c.triangles;
            }
            let list = if light_part {
                &mut light_batches
            } else if shadow_part {
                &mut shadow_batches
            } else {
                &mut batches
            };
            // The first caster of a cascade or of a light starts a batch of its own; the depth pass needs no material.
            let break_run = (sun_part && cascade_batches[sun_owner].1 == 0) || (light_part && light_owner.last() != Some(&owner));
            let key = if shadow_part { BatchKey::shadow(c.mesh, c.skin) } else { c.key() };
            let faces = if light_part { cube_face_mask(c.center - light_render[owner].1, c.radius) } else { 0 };
            if push_instance(list, key, slot as u32, capacity, break_run) {
                if light_part {
                    light_owner.push(owner);
                    light_faces.push(faces);
                }
                if sun_part {
                    let n = list.len();
                    let r = &mut cascade_batches[sun_owner];
                    *r = if r.0 == r.1 { (n - 1, n) } else { (r.0, n) };
                }
            } else if light_part {
                *light_faces.last_mut().expect("light batch") |= faces;
            }
            scratch.extend_from_slice(bytemuck::bytes_of(&c.uniform));
        }
        stats.draw_calls = batches.len() as u32;
        self.candidates = cands;
        self.order = order;

        // The instance buffer holds exactly this frame's records: the whole buffer is bound, no window behind it.
        let needed = scratch.len();
        if let Some(bytes) = grown_capacity(self.object_capacity, needed, instance_limit) {
            self.object_capacity = bytes;
            let (buffer, visible, bind_group) = object_buffer(&self.device, &self.object_layout, self.object_capacity);
            self.object_buffer = buffer;
            self.object_visible_buffer = visible;
            self.object_bind_group = bind_group;
        }
        if !scratch.is_empty() {
            self.queue.write_buffer(&self.object_buffer, 0, &scratch);
        }
        self.scratch = scratch;

        // The batches the pass executors read: they live in `self` (the color pass takes its own back out, see
        // `encode_scene_color`).
        self.batches = batches;
        self.shadow_batches = shadow_batches;
        self.cascade_batches = cascade_batches;
        self.light_batches = light_batches;
        self.light_batch_owner = light_owner;
        self.light_batch_faces = light_faces;

        // GPU culling: one record per color-pass slot, one indirect arg block per batch, and the identity visible list
        // the pass compacts. It is encoded here, before the probe captures and the declared passes run, so every pass
        // that reads the list or the arguments sees this frame's decision: a capture draws with direct draws but its
        // shaders still map `instance_index` through the identity list written below.
        self.visible_scratch.clear();
        self.visible_scratch.extend(0..frame_records as u32);
        if !self.visible_scratch.is_empty() {
            self.queue.write_buffer(&self.object_visible_buffer, 0, bytemuck::cast_slice(&self.visible_scratch));
        }

        let mut batch_count = 0u32;
        for b in self.batches.iter_mut() {
            b.arg = batch_count;
            batch_count += 1;
        }
        for b in self.shadow_batches.iter_mut() {
            b.arg = batch_count;
            batch_count += 1;
        }
        for b in self.light_batches.iter_mut() {
            b.arg = batch_count;
            batch_count += 1;
        }
        // Color batches start at 0 instances (the cull pass fills the count); the shadow and light batches are already
        // culled by the CPU, so their count is final and they only need the visible-list indirection.
        let mut args = Vec::with_capacity(batch_count as usize * INDIRECT_ARGS_WORDS);
        for b in self.batches.iter() {
            let index_count = self.meshes[b.mesh].as_ref().map_or(0, |m| m.index_count);
            args.extend_from_slice(&indirect_args(index_count, 0, b.first));
        }
        for b in self.shadow_batches.iter().chain(self.light_batches.iter()) {
            let index_count = self.meshes[b.mesh].as_ref().map_or(0, |m| m.index_count);
            args.extend_from_slice(&indirect_args(index_count, b.count, b.first));
        }
        if gpu {
            let mut records = Vec::with_capacity(scene_count);
            for (batch, b) in self.batches.iter().enumerate() {
                for slot in b.first..b.first + b.count {
                    let c = &self.candidates[self.order[slot as usize] as usize];
                    let opaque = c.variant & (VARIANT_ALPHA | VARIANT_ADDITIVE) == 0;
                    records.push(GpuCullRecord {
                        min: c.bounds.min.extend(0.0).to_array(),
                        max: c.bounds.max.extend(0.0).to_array(),
                        info: [batch as u32, u32::from(opaque), slot, b.first],
                    });
                }
            }
            if records.is_empty() {
                self.gpu_cull.clear_frame();
            } else {
                self.gpu_cull.prepare(
                    &self.device,
                    &self.queue,
                    encoder,
                    &self.object_buffer,
                    &self.object_visible_buffer,
                    view_proj,
                    self.occlusion.pyramid(),
                    &records,
                    &args,
                    batch_count,
                );
            }
        }

        // The frame's material bind groups and its probe captures are part of preparing the frame, not of drawing it:
        // both read the batches above, and the capture passes need the same bind groups the color pass will bind.
        self.ensure_batch_materials(world, rs.filter == TextureFilter::Nearest);
        self.capture_due_probes(world, &frame);
        // Only now is the frame uniform final: a capture runs with its own copy of it.
        self.queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));

        // The frame's passes as data, in the order they run (the post stages are appended to this same list by
        // `draw_post`). These facts mirror exactly the passes decided above.
        self.begin_frame_graph();
        self.graph = FrameGraph::scene(ScenePasses {
            shadows,
            light_shadows: self.light_shadow.is_some(),
            msaa: samples > 1,
            depth_wanted: !world.render.post.is_empty()
                || world.render.postfx.is_active()
                || self.occlusion_enabled()
                || world.render.ssr > 0.0
                || world.render.ssgi > 0.0
                || world.render.contact_shadows > 0.0,
            taa: rs.postfx.taa,
            occlusion: self.occlusion_enabled(),
            transmission: transmission_on,
        });

        // The 2D canvas vertices are uploaded once per frame here: the "scene" layer pass draws them inside the 3D
        // phase, and with temporal antialiasing that layer is drawn by the post chain instead (see `draw_scene_canvas`).
        // Its counters are reported apart from the 3D pass, so a 2D game never looks like it drew nothing.
        let canvas = self.prepare_canvas(&world.canvas, encoder);
        stats.canvas_draw_calls = canvas.draw_calls;
        stats.canvas_quads = canvas.quads;

        // Execute the declared 3D passes in order: the graph, not this function, says what the frame encodes.
        let count = self.graph.len();
        for index in 0..count {
            let Some(pass) = self.graph.pass(index).cloned() else { continue };
            self.graph_pass_begin(encoder, index);
            match pass.kind {
                PassKind::SunShadow => self.draw_sun_shadows(encoder, shadows, &self.shadow_batches, &self.cascade_batches),
                PassKind::LightShadow => {
                    self.draw_light_shadows(encoder, &light_render, &self.light_batches, &self.light_batch_owner, &self.light_batch_faces)
                }
                PassKind::SceneColor => self.encode_scene_color(encoder, world, ScenePhase::Opaque, transmission_on),
                PassKind::Transmission => self.encode_transmission(encoder),
                PassKind::SceneTransparent => self.encode_scene_color(encoder, world, ScenePhase::Transparent, true),
                PassKind::DepthResolve => self.resolve_depth(encoder, world, samples),
                PassKind::OcclusionRecord => {
                    // Record this frame's depth for the next frame's phase 2. It goes after the resolve: with MSAA the
                    // single sample depth is what the pyramid is built from.
                    if let Err(err) = self.occlusion_record(encoder, internal, samples, view_proj, cam.position, cam.near, cam.far) {
                        log::warn!("occlusion record failed, next frame draws without phase 2: {err}");
                    }
                }
                // The 2D "scene" layer is drawn into the 3D image, so it goes through the post passes.
                PassKind::SceneLayer => self.draw_scene_canvas(encoder, world),
                PassKind::Post(_) => log::error!("a post pass was declared in the 3D phase"),
            }
            self.graph_pass_end(encoder, index, pass.name);
        }
        // Meter this frame's resolved scene for the next frame's exposure. The readback never blocks (see
        // `exposure.rs`); the pass reads the single-sample color, which the scene pass resolved above.
        self.exposure_record(encoder, rs.postfx.auto_exposure.as_ref());
        // The resolved image and depth of this frame become the next frame's reflection history.
        if let Some(target) = self.scene_target.as_ref() {
            self.ssr.record(encoder, &target._color, &target._depth, target.size);
        }
        // ... and its bounce light, gathered from that history at half resolution.
        let rs = &world.render;
        match self.ssr.history().filter(|_| rs.ssgi > 0.0) {
            Some(history) => self.ssgi.record(
                &self.device,
                &self.queue,
                encoder,
                history,
                view_proj,
                cam.position,
                (cam.near.max(0.0001), cam.far),
                rs.ssgi_distance,
                world.time.frame,
            ),
            None => self.ssgi.off(),
        }
        Ok(stats)
    }

    /// One phase of the 3D color pass into the scene target (and its MSAA target): sky + opaque batches, or the blended
    /// counterparts once `split` moved them into a pass after the transmission copy. It reads what it needs from `self`
    /// / `world`, so the pass executor above can run it without threading the frame's locals through.
    fn encode_scene_color(&mut self, encoder: &mut wgpu::CommandEncoder, world: &World, phase: ScenePhase, split: bool) {
        // ensure_scene_target() runs at the start of every frame; if it ever did not, skip the pass with a log
        // instead of taking a running game down over an internal invariant.
        let Some(target) = self.scene_target.as_ref() else {
            log::error!("scene color: the frame has no scene target; skipping the 3D pass");
            return;
        };
        let samples = target.samples;
        let sky = world.scene.sky;
        let nearest = world.render.filter == TextureFilter::Nearest;
        let bg = world.scene.background.to_linear();
        // The material bind groups were ensured with the frame's batches (see `ensure_batch_materials`), so the pass
        // only looks them up. The list is borrowed out because the draws read `self` while iterating it.
        let batches = std::mem::take(&mut self.batches);

        let opaque = phase == ScenePhase::Opaque;
        if sky.is_some() && opaque {
            self.ensure_sky_pipeline(samples);
        }
        let target = self.scene_target.as_ref().expect("scene target"); // ensure_scene_target() was called
        let blended = |b: &Batch3| b.variant & (VARIANT_ALPHA | VARIANT_ADDITIVE) != 0;
        {
            let (color_view, resolve, depth_view) = match &target.msaa {
                Some((_, cv, _, dv)) => (cv, Some(&target.color_view), dv),
                None => (&target.color_view, None, &target.depth_view),
            };
            // The MSAA image must survive a split: the transparent pass loads what the opaque one stored. With a single
            // pass (or on the last one) the resolve writes the image and the multisampled attachment is dead.
            let store = if resolve.is_some() && !(opaque && split) { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store };
            let color_ops = wgpu::Operations {
                load: if opaque {
                    wgpu::LoadOp::Clear(wgpu::Color { r: bg[0] as f64, g: bg[1] as f64, b: bg[2] as f64, a: 1.0 })
                } else {
                    wgpu::LoadOp::Load
                },
                store,
            };
            let depth_ops =
                wgpu::Operations { load: if opaque { wgpu::LoadOp::Clear(0.0) } else { wgpu::LoadOp::Load }, store: wgpu::StoreOp::Store };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(if opaque { "spark scene" } else { "spark scene transparent" }),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    depth_slice: None,
                    resolve_target: resolve,
                    ops: color_ops,
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(depth_ops),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            if sky.is_some() && opaque {
                pass.set_pipeline(&self.sky_pipelines[&samples]); // ensure_sky_pipeline() above
                pass.draw(0..3, 0..1);
            }
            let (mut last_pipe, mut last_shader, mut last_mesh, mut last_texture) = (None, None, usize::MAX, None::<MaterialMapsKey>);
            let mut last_skin: Option<ObjectId> = None;
            // Without a split this one pass draws both halves; with one, each phase draws only its own.
            for b in batches.iter().filter(|b| !split || blended(b) != opaque) {
                let pipe_key = (self.scene_format, b.variant, samples);
                if last_pipe != Some((b.shader, b.variant)) {
                    let Some(pipe) = self.try_pipeline(b.shader, pipe_key).or_else(|| self.try_pipeline(ShaderRef::Default, pipe_key))
                    else {
                        log::error!("scene: missing pipeline for shader {:?} variant {}; skipping batch", b.shader, b.variant);
                        continue;
                    };
                    pass.set_pipeline(pipe);
                    last_pipe = Some((b.shader, b.variant));
                }
                if last_shader != Some(b.shader) {
                    pass.set_bind_group(3, &self.shader(b.shader).resources, &[]);
                    last_shader = Some(b.shader);
                }
                pass.set_bind_group(1, &self.object_bind_group, &[]);
                let Some(mesh) = self.meshes.get(b.mesh).and_then(|m| m.as_ref()) else {
                    continue;
                };
                let textures = (b.texture, b.normal_map, b.orm_map, b.emissive_map, nearest);
                if last_texture != Some(textures) {
                    let group = match b.maps(nearest) {
                        Some(key) => &self.normal_mapped_groups[&key], // created above
                        None => {
                            let tex = b.texture.map(|t| &self.textures[t]).unwrap_or(&self.white);
                            if nearest { &tex.nearest } else { &tex.linear }
                        }
                    };
                    pass.set_bind_group(2, group, &[]);
                    last_texture = Some(textures);
                }
                if last_mesh != b.mesh || last_skin != b.skin {
                    pass.set_vertex_buffer(0, self.batch_vertices(b));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    last_mesh = b.mesh;
                    last_skin = b.skin;
                }
                if self.gpu_cull.active() {
                    // Instance count and first instance come from the cull pass's compacted list.
                    pass.draw_indexed_indirect(self.gpu_cull.args(), u64::from(b.arg) * INDIRECT_ARGS_BYTES);
                } else {
                    pass.draw_indexed(0..mesh.index_count, 0, b.first..b.first + b.count);
                }
            }
        }
        self.batches = batches;
    }

    /// Creates the texture bind group of every normal / ORM / emissive-mapped batch once per frame. The color pass and
    /// the probe captures both bind them; ensuring them before either runs keeps a capture from mutating the renderer
    /// while it draws with it.
    fn ensure_batch_materials(&mut self, world: &World, nearest: bool) {
        let batches = std::mem::take(&mut self.batches);
        for b in &batches {
            let Some(key) = b.maps(nearest) else { continue };
            if self.normal_mapped_groups.contains_key(&key) {
                continue;
            }
            self.ensure_data_texture(&world.assets, b.normal_map, MapRole::Normal);
            self.ensure_data_texture(&world.assets, b.orm_map, MapRole::Data);
            let data = |t: Option<usize>, role: MapRole| t.and_then(|t| self.data_textures.get(&(self.texture_uids[t], role)));
            let base = b.texture.map_or(&self.white.view, |t| &self.textures[t].view);
            let view = wgpu::BindingResource::TextureView;
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("spark mapped material"),
                layout: &self.texture_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: view(base) },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.texture_samplers[if nearest { 0 } else { 1 }]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: view(data(b.normal_map, MapRole::Normal).unwrap_or(&self.flat_normal.normal)),
                    },
                    wgpu::BindGroupEntry { binding: 3, resource: view(data(b.orm_map, MapRole::Data).unwrap_or(&self.flat_normal.orm)) },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: view(b.emissive_map.map_or(&self.flat_normal.white, |t| &self.textures[t].view)),
                    },
                ],
            });
            self.normal_mapped_groups.insert(key, group);
        }
        self.batches = batches;
    }

    /// Captures every probe whose cube is stale this frame (see [`crate::probes::Probes::due`]).
    fn capture_due_probes(&mut self, world: &World, base: &FrameUniform) {
        let due = self.probes.due(world);
        for (slot, id, revision, probe) in due {
            self.capture_probe(world, base, slot, id, revision, &probe);
        }
    }

    /// Renders the six cube faces of one probe, reads them back, prefilters them on the CPU and uploads the result into
    /// the probe's layers. One face is submitted at a time because each needs a different frame uniform; the readback
    /// waits for the GPU, which is why a probe is a snapshot and not part of the per-frame path.
    fn capture_probe(
        &mut self,
        world: &World,
        base: &FrameUniform,
        slot: usize,
        id: u64,
        revision: u64,
        probe: &spark_core::reflection_probe::ReflectionProbe,
    ) {
        let size = probe.capture_size();
        let mip = (spark_core::reflection_probe::MAX_PROBE_RESOLUTION / size).trailing_zeros();
        let (colors, depth, texture): ([wgpu::TextureView; 6], wgpu::TextureView, wgpu::Texture) = {
            let capture = self.probes.capture();
            let Some(faces) = capture.color.get(mip as usize) else {
                log::warn!("reflection probe at {size}px has no capture mip; skipping the capture");
                return;
            };
            let Some(depth) = capture.depth.get(mip as usize).cloned() else {
                log::warn!("reflection probe at {size}px has no capture depth; skipping the capture");
                return;
            };
            (std::array::from_fn(|face| faces[face].clone()), depth, capture.texture.clone())
        };
        let texel = crate::ibl::bytes_per_texel(self.scene_format);
        let padded = (size * texel).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("spark reflection probe readback"),
            size: u64::from(padded) * u64::from(size) * 6,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        if world.scene.sky.is_some() {
            self.ensure_sky_pipeline(1);
        }
        // The capture draws at one sample per pixel whatever the game's MSAA setting, so its pipelines are not the
        // color pass's. Ensured here because `draw_capture_batches` only looks them up.
        let batches = std::mem::take(&mut self.batches);
        for b in &batches {
            if b.variant & (VARIANT_ALPHA | VARIANT_ADDITIVE) != 0 {
                continue;
            }
            if !self.ensure_shader_pipeline(b.shader, (self.scene_format, b.variant, 1)) {
                self.ensure_shader_pipeline(ShaderRef::Default, (self.scene_format, b.variant, 1));
            }
        }
        self.batches = batches;
        let nearest = world.render.filter == TextureFilter::Nearest;
        let bg = world.scene.background.to_linear();
        for (face, color) in colors.iter().enumerate() {
            let (view, proj) = crate::probes::capture_view_proj(probe.position, face);
            let view_proj = proj * view;
            // The capture runs as a normal opaque pass with the probe's camera: no lights, decals, shadows, SSR, GI,
            // contact shadows, fog or debug view. Sky lighting (diffuse IBL) and the sun stay: they are what gives the
            // captured room its own colour.
            let mut pf = *base;
            pf.view_proj = view_proj.to_cols_array_2d();
            pf.view = view.to_cols_array_2d();
            pf.proj = proj.to_cols_array_2d();
            pf.inv_view_proj = view_proj.inverse().to_cols_array_2d();
            pf.camera_pos = probe.position.extend(1.0).to_array();
            pf.camera = [crate::probes::CAPTURE_NEAR, crate::probes::CAPTURE_FAR, std::f32::consts::FRAC_PI_2, 1.0];
            pf.screen = [size as f32, size as f32, size as f32, size as f32];
            pf.prev_view_proj = pf.view_proj;
            pf.light_count = [0; 4];
            pf.shadow = [0.0; 4];
            pf.shadow_count = [0; 4];
            pf.light_shadow = [0.0; 4];
            pf.ibl = [pf.ibl[0], 0.0, 0.0, 0.0];
            pf.gi = [0.0; 4];
            pf.fog = [0.0; 4];
            pf.fog_height = [0.0; 4];
            self.queue.write_buffer(&self.probe_frame_buffer, 0, bytemuck::bytes_of(&pf));

            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("spark probe capture") });
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("spark probe face"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: color,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color { r: bg[0] as f64, g: bg[1] as f64, b: bg[2] as f64, a: 1.0 }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth,
                        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &self.probe_frame_bind_group, &[]);
                if world.scene.sky.is_some()
                    && let Some(sky) = self.sky_pipelines.get(&1)
                {
                    pass.set_pipeline(sky);
                    pass.draw(0..3, 0..1);
                }
                self.draw_capture_batches(&mut pass, nearest);
            }
            if face == colors.len() - 1 {
                encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: mip,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &staging,
                        layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(size) },
                    },
                    wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 6 },
                );
            }
            self.queue.submit([encoder.finish()]);
        }

        let slice = staging.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        if let Err(err) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            log::warn!("reflection probe capture readback failed: {err}");
            return;
        }
        let faces = match slice.get_mapped_range() {
            Ok(data) => {
                let faces = crate::probes::decode_faces(&data, size, padded, self.scene_format);
                drop(data);
                faces
            }
            Err(err) => {
                log::warn!("reflection probe capture readback failed: {err:?}");
                None
            }
        };
        staging.unmap();
        let Some(faces) = faces else { return };
        let Some(source) = crate::ibl::CubeSource::from_linear(size, faces) else {
            log::warn!("reflection probe capture of {size}x{size} faces does not fit the prefilter");
            return;
        };
        let levels = crate::ibl::specular(&source, crate::probes::PROBE_SIZE, crate::probes::PROBE_MIPS);
        crate::ibl::write_cube_array_levels(&self.queue, self.probes.cube(), slot as u32 * 6, &levels);
        self.probes.mark_captured(slot, id, revision);
    }

    /// Draws the opaque batches into a probe capture pass. Same bindings as the color pass, but no split: a probe
    /// captures the opaque scene only.
    fn draw_capture_batches(&self, pass: &mut wgpu::RenderPass<'_>, nearest: bool) {
        let (mut last_pipe, mut last_shader, mut last_mesh, mut last_texture) = (None, None, usize::MAX, None::<MaterialMapsKey>);
        let mut last_skin: Option<ObjectId> = None;
        for b in self.batches.iter().filter(|b| b.variant & (VARIANT_ALPHA | VARIANT_ADDITIVE) == 0) {
            if last_pipe != Some((b.shader, b.variant)) {
                let key = (self.scene_format, b.variant, 1);
                let Some(pipe) = self.try_pipeline(b.shader, key).or_else(|| self.try_pipeline(ShaderRef::Default, key)) else {
                    continue;
                };
                pass.set_pipeline(pipe);
                last_pipe = Some((b.shader, b.variant));
            }
            if last_shader != Some(b.shader) {
                pass.set_bind_group(3, &self.shader(b.shader).resources, &[]);
                last_shader = Some(b.shader);
            }
            pass.set_bind_group(1, &self.object_bind_group, &[]);
            let Some(mesh) = self.meshes.get(b.mesh).and_then(|m| m.as_ref()) else {
                continue;
            };
            let textures = (b.texture, b.normal_map, b.orm_map, b.emissive_map, nearest);
            if last_texture != Some(textures) {
                let group = match b.maps(nearest) {
                    Some(key) => &self.normal_mapped_groups[&key], // created above
                    None => {
                        let tex = b.texture.map(|t| &self.textures[t]).unwrap_or(&self.white);
                        if nearest { &tex.nearest } else { &tex.linear }
                    }
                };
                pass.set_bind_group(2, group, &[]);
                last_texture = Some(textures);
            }
            if last_mesh != b.mesh || last_skin != b.skin {
                pass.set_vertex_buffer(0, self.batch_vertices(b));
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                last_mesh = b.mesh;
                last_skin = b.skin;
            }
            pass.draw_indexed(0..mesh.index_count, 0, b.first..b.first + b.count);
        }
    }

    /// Copies the opaque scene color of this frame into the transmission image, then builds its mip chain. It runs
    /// between the opaque and transparent halves of the split so glass refracts opaque pixels only, never another pane.
    fn encode_transmission(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let Some(target) = self.scene_target.as_ref() else {
            log::error!("transmission: the frame has no scene target; skipping the copy");
            return;
        };
        let Some(transmission) = self.transmission.target() else {
            log::error!("transmission: the pass ran without a copy target; skipping it");
            return;
        };
        let size = target.size;
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &target._color,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &transmission.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        );
        // Roughness picks a level of this chain; a sharp pane still samples level 0 (see `transmission_shade`).
        self.mip_gen.generate_in(&self.device, encoder, &transmission.texture, crate::mips::MipMode::Data);
    }
}
