//! Renderer tests (headless GPU).

use crate::canvas::{CANVAS_UNIFORM_SIZE, CanvasLight, CanvasUniform};
use crate::consts::*;
use crate::gpu_util::*;
use crate::lighting::*;
use crate::uniforms::*;
use crate::*;
use spark_core::glam::Quat;
use spark_core::*;
use spark_core::{Material, MeshData};

thread_local! {
    /// Set by [`gpu_guard`] for the lifetime of a GPU test, so [`gpu_renderer`] can prove the
    /// process-wide lock is held. Creating a second device without it deadlocked the Windows driver.
    static GPU_LOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Allow GPU-less development, and make every skipped GPU test a failure in the desktop gate.
pub(crate) fn gpu_renderer(width: u32, height: u32) -> Option<Renderer> {
    debug_assert!(
        GPU_LOCKED.with(|f| f.get()),
        "gpu_renderer called without gpu_guard(); holding the guard keeps the process-wide GPU lock and arms the watchdog"
    );
    match Renderer::new_headless(width, height) {
        Ok(renderer) => {
            eprintln!("Spark GPU test initialized");
            Some(renderer)
        }
        Err(error) => {
            unavailable(&error.to_string());
            None
        }
    }
}

/// The only way a GPU test may stop: under the gate ("SPARK_REQUIRE_GPU_TESTS") it is a failure.
///
/// Public to the rest of the crate so a capability check (an adapter without a feature) cannot
/// return green on its own; the gate counts the tests that reached an adapter against the
/// checked-in baseline, so a test that stops without this call is a missing test, not a pass.
pub(crate) fn unavailable(reason: &str) {
    assert!(std::env::var_os("SPARK_REQUIRE_GPU_TESTS").is_none(), "required GPU test unavailable: {reason}");
    eprintln!("skipping GPU test: {reason}");
}

/// GPU tests share one process-wide lock: creating several wgpu instances/devices at once has
/// deadlocked inside the Windows driver under CPU/GPU contention (a full `cargo test --workspace`
/// hung for 20+ minutes). The guard also arms a watchdog so a stuck test fails loudly after
/// `GPU_TEST_TIMEOUT` instead of hanging CI forever.
const GPU_TEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

pub(crate) struct GpuGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    done: std::sync::mpsc::Sender<()>,
}

impl Drop for GpuGuard {
    fn drop(&mut self) {
        GPU_LOCKED.with(|f| f.set(false));
        let _ = self.done.send(());
    }
}

pub(crate) fn gpu_guard() -> GpuGuard {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    GPU_LOCKED.with(|f| f.set(true));
    let name = std::thread::current().name().unwrap_or("?").to_string();
    let (done, rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if rx.recv_timeout(GPU_TEST_TIMEOUT) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            eprintln!(
                "GPU test `{name}` made no progress for {GPU_TEST_TIMEOUT:?}: the GPU driver is hung (device creation, shader compile or readback). Aborting."
            );
            std::process::exit(101);
        }
    });
    GpuGuard { _lock: lock, done }
}
#[test]
fn uniforms_are_16_byte_aligned() {
    assert_eq!(size_of::<FrameUniform>() % 16, 0);
    assert_eq!(size_of::<ObjectUniform>() % 16, 0);
    // The instance record is read by the shader and split into draws by this size: 304 bytes is the ABI, not a
    // private detail. (The instance buffer is a storage buffer; there is no 64-record uniform window.)
    assert_eq!(size_of::<ObjectUniform>(), 304);
    // The GPU cull records mirror `CullParams` / `CullRecord` in gpu_cull.wgsl: a drift here misreads every record.
    assert_eq!(size_of::<GpuCullParams>(), 208);
    assert_eq!(size_of::<GpuCullRecord>(), 48);
}

/// The canvas uniform is the shader's ABI too: a 48-byte header (transform, ambient, counts) and 64 light records of
/// 64 bytes each, so the block is exactly `CANVAS_UNIFORM_SIZE` for all 64 lights.
#[test]
fn canvas_uniform_matches_the_shader_layout() {
    assert_eq!(size_of::<CanvasLight>(), CANVAS_LIGHT_BYTES as usize);
    assert_eq!(size_of::<CanvasUniform>(), CANVAS_UNIFORM_SIZE as usize);
    assert_eq!(CANVAS_UNIFORM_SIZE, CANVAS_HEADER_BYTES + CANVAS_LIGHT_BYTES * CANVAS_SHADOW_LIGHTS as u64);
    assert_eq!(CANVAS_SHADOW_LIGHTS, 64);
}

/// A single big quad is lit at its center and dark at its corners: the GPU lights per pixel, so no subdivision is
/// needed (with per-vertex color the center would interpolate from four dark corners).
#[test]
fn a_big_quad_is_lit_per_pixel() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.canvas.set_output_size(64, 64);
    world.canvas.virtual_height = 64.0;
    world.canvas.begin_frame((64, 64));
    world.canvas.set_ambient(Color::rgb(0.02, 0.02, 0.02));
    world.canvas.add_light(Light2d { position: Vec2::splat(32.0), color: Color::WHITE, energy: 2.0, radius: 28.0, ..Light2d::default() });
    world.canvas.rect(Vec2::ZERO, Vec2::splat(64.0), Color::WHITE, Align::TOP_LEFT);
    let image = r.screenshot(&world).expect("screenshot");
    let center = image.pixel(32, 32);
    let corner = image.pixel(1, 1);
    assert!(center[0] > 240, "the center is fully lit: {center:?}");
    assert!(center[0] > corner[0] + 100, "center {} vs corner {}", center[0], corner[0]);
    assert_eq!(r.last_stats().canvas_quads, 1, "one quad, no per-vertex cells");
}

/// An occluder between the light and a pixel puts that pixel in shadow; the same quad on the lit side stays bright.
/// The shadow map is built on the GPU from the segment, so a static scene is deterministic.
#[test]
fn an_occluder_shadows_a_pixel_behind_it() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.canvas.set_output_size(64, 64);
    world.canvas.virtual_height = 64.0;
    world.canvas.begin_frame((64, 64));
    world.canvas.set_ambient(Color::BLACK);
    world.canvas.add_light(Light2d {
        position: Vec2::new(20.0, 32.0),
        color: Color::WHITE,
        energy: 1.0,
        radius: 60.0,
        shadows: true,
        ..Light2d::default()
    });
    world.canvas.add_occluder(Vec2::new(32.0, 0.0), Vec2::new(32.0, 64.0));
    world.canvas.rect(Vec2::ZERO, Vec2::splat(64.0), Color::WHITE, Align::TOP_LEFT);
    let image = r.screenshot(&world).expect("screenshot");
    let lit = image.pixel(24, 32);
    let shadowed = image.pixel(44, 32);
    assert!(lit[0] > 200, "the lit side is bright: {lit:?}");
    assert!(shadowed[0] < 40, "the wall blocks the light: {shadowed:?}");

    let again = r.screenshot(&world).expect("screenshot");
    assert_eq!(again.pixels, image.pixels, "the same scene gives the same pixels");
}

/// A light starts at the draw it follows: the same distance from its center is dark before it and lit after it, and
/// the "ui" pass starts at a nonzero global vertex index (the light's `at` is layer-local and the shader compares it
/// with the whole canvas buffer's vertex index).
#[test]
fn a_light_starts_at_the_draw_it_follows() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.canvas.set_output_size(64, 64);
    world.canvas.virtual_height = 64.0;
    world.canvas.begin_frame((64, 64));
    world.canvas.set_ambient(Color::BLACK);
    // One scene-layer quad makes the "ui" layer start at vertex 6; the light is added on "ui" at local vertex 6.
    world.canvas.set_layer(Layer::Scene);
    world.canvas.rect(Vec2::ZERO, Vec2::splat(1.0), Color::BLACK, Align::TOP_LEFT);
    world.canvas.set_layer(Layer::Ui);
    world.canvas.rect(Vec2::new(0.0, 0.0), Vec2::new(32.0, 64.0), Color::WHITE, Align::TOP_LEFT);
    world.canvas.add_light(Light2d {
        position: Vec2::new(32.0, 32.0),
        color: Color::WHITE,
        energy: 1.0,
        radius: 30.0,
        ..Light2d::default()
    });
    world.canvas.rect(Vec2::new(32.0, 0.0), Vec2::new(32.0, 64.0), Color::WHITE, Align::TOP_LEFT);
    let image = r.screenshot(&world).expect("screenshot");
    let before = image.pixel(24, 32);
    let after = image.pixel(40, 32);
    assert!(before[0] < 20, "the draw before the light stays unlit: {before:?}");
    assert!(after[0] > 200, "the draw after the light is lit: {after:?}");
}

#[test]
fn cube_face_mask_covers_every_face_a_sphere_touches() {
    // Every point of the sphere lands in the face of its major axis: that face must be in the mask.
    let face_of = |v: Vec3| {
        let a = v.abs();
        if a.x >= a.y && a.x >= a.z {
            if v.x > 0.0 { 0 } else { 1 }
        } else if a.y >= a.z {
            if v.y > 0.0 { 2 } else { 3 }
        } else if v.z > 0.0 {
            4
        } else {
            5
        }
    };
    let mut seed = 7u32;
    let mut rnd = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    for _ in 0..2000 {
        let d = Vec3::new(rnd(), rnd(), rnd()) * 6.0;
        let r = rnd().abs() * 2.0;
        let mask = cube_face_mask(d, r);
        for _ in 0..64 {
            let p = d + Vec3::new(rnd(), rnd(), rnd()).normalize_or_zero() * r;
            assert!(mask & (1 << face_of(p)) != 0, "d {d} r {r} mask {mask:06b} misses {p}");
        }
    }
    // A small box well inside +X reaches only that face.
    assert_eq!(cube_face_mask(Vec3::new(4.0, 0.2, -0.3), 0.5), 1);
    // A sphere around the light reaches all of them.
    assert_eq!(cube_face_mask(Vec3::new(0.1, 0.0, 0.0), 1.0), 0b11_1111);
}

#[test]
fn normal_matrix_keeps_normals_perpendicular_under_shear() {
    // Child rotated 45° under a parent scaled (3, 1, 1): the world matrix has shear.
    let parent = Mat4::from_scale(Vec3::new(3.0, 1.0, 1.0));
    let child = Mat4::from_quat(Quat::from_rotation_z(std::f32::consts::FRAC_PI_4));
    let model = parent * child;
    let nm = normal_matrix(&model);
    // A surface with local normal +Y contains the local +X direction.
    let tangent = model.transform_vector3(Vec3::X);
    let normal = nm.transform_vector3(Vec3::Y).normalize();
    assert!(tangent.dot(normal).abs() < 1e-5, "normal not perpendicular: {}", tangent.dot(normal));
}

#[test]
fn normal_matrix_degenerate_is_identity() {
    assert_eq!(normal_matrix(&Mat4::from_scale(Vec3::ZERO)), Mat4::IDENTITY);
}

/// Real GPU round trip: a white unlit cube in front of the camera ends up in the image.
/// Skipped when the machine has no GPU / software Vulkan (CI installs lavapipe).
#[test]
fn headless_render_draws_scene() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    let cube = world.add_mesh(MeshData::cube(2.0));
    world.spawn(cube, Material::unlit(Color::WHITE));
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    let image = r.screenshot(&world).expect("screenshot");
    assert_eq!((image.width, image.height), (64, 64));
    let center = image.pixel(32, 32);
    let corner = image.pixel(0, 0);
    assert!(center[0] > 200, "cube not drawn: center = {center:?}");
    assert!(corner[0] < 30, "background not cleared: corner = {corner:?}");
    assert!(r.last_stats().draw_calls >= 1);
    assert!(!r.is_device_lost());
}

/// A host that opens the device itself (the editor through eframe) gets wgpu's default limits unless it asks for the
/// adapter's: 16 sampled textures per stage, two fewer than the lit surface shader binds. That used to build a
/// renderer whose pipeline layout was invalid and panic on the first frame ("pipeline ensured"). Now such a device is
/// refused with SPK-1501 and the fix, and a device that grants exactly the requirement draws a lit scene.
#[test]
fn a_device_below_the_texture_requirement_is_refused_and_one_at_it_draws() {
    let _gpu = gpu_guard();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        unavailable("no adapter");
        return;
    };
    let open = |limits: wgpu::Limits| {
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() }))
    };
    let Ok((device, queue)) = open(wgpu::Limits::default()) else {
        unavailable("no device with default limits");
        return;
    };
    let refused = Renderer::from_device(instance.clone(), &adapter, device, queue, 64, 64).err().expect("default limits are refused");
    assert!(refused.starts_with("SPK-1501") && refused.contains("adapter.limits()"), "{refused}");

    let limits = wgpu::Limits {
        max_sampled_textures_per_shader_stage: crate::init::SAMPLED_TEXTURES,
        max_storage_buffers_per_shader_stage: adapter.limits().max_storage_buffers_per_shader_stage,
        max_storage_buffer_binding_size: adapter.limits().max_storage_buffer_binding_size,
        ..wgpu::Limits::default()
    };
    let Ok((device, queue)) = open(limits) else {
        unavailable("no device at the texture requirement");
        return;
    };
    let mut r = Renderer::from_device(instance, &adapter, device, queue, 64, 64).expect("a renderer at the requirement");
    let mut world = World::default();
    world.scene.sun = Sun { direction: Vec3::new(-0.3, -1.0, -0.2), color: Color::WHITE, intensity: 2.0 };
    let cube = world.add_mesh(MeshData::cube(2.0));
    world.spawn(cube, Material::pbr(Color::rgb(0.8, 0.2, 0.2), 0.0, 0.5));
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    let image = r.screenshot(&world).expect("a frame at the requirement");
    let center = image.pixel(32, 32);
    assert!(center[0] > 40 && center[0] > center[2], "the lit red cube is drawn: {center:?}");
}

/// 2D drawing is reported apart from the 3D pass: four rects and a text block count as two canvas batches (shape and
/// glyph texture) and nine quads, while the 3D counters stay 0 because the scene has no mesh.
#[test]
fn canvas_draws_are_counted_apart_from_the_3d_pass() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.canvas.set_output_size(64, 64);
    world.canvas.virtual_height = 64.0;
    world.canvas.begin_frame((64, 64));
    for i in 0..4 {
        world.canvas.rect(Vec2::new(8.0 + i as f32 * 12.0, 8.0), Vec2::splat(8.0), Color::WHITE, Align::TOP_LEFT);
    }
    world.canvas.text("HELLO", Vec2::new(32.0, 32.0), &TextParams { size: 16.0, align: Align::CENTER, ..Default::default() });
    r.screenshot(&world).expect("screenshot");
    let stats = r.last_stats();
    assert_eq!((stats.draw_calls, stats.instances, stats.triangles), (0, 0, 0), "no 3D object: {stats:?}");
    assert_eq!(stats.canvas_draw_calls, 2, "rects share one batch, text is the glyph batch: {stats:?}");
    assert_eq!(stats.canvas_quads, 9, "four rects and five glyphs: {stats:?}");
}

/// A material at 20% alpha is faint, not gone (the opaque cutout of 0.3 must not apply to blended materials).
#[test]
fn faint_alpha_material_is_still_drawn() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    let cube = world.add_mesh(MeshData::cube(2.0));
    world.spawn(cube, Material::unlit(Color::WHITE.with_alpha(0.2)));
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    let image = r.screenshot(&world).expect("screenshot");
    let center = image.pixel(32, 32);
    assert!(center[0] > 20 && center[0] < 200, "alpha 0.2 should give a dim cube, got {center:?}");
}

/// A red unlit backdrop filling the view, a unit pane in front of it and the camera on the axis: what a transmissive
/// material sees through its center.
fn glass_over_red(material: Material) -> (World, ObjectId) {
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    let backdrop = world.add_mesh(MeshData::cube(1.0));
    let id = world.spawn(backdrop, Material::unlit(Color::rgb(1.0, 0.0, 0.0)));
    let o = world.scene.get_mut(id).expect("backdrop");
    o.transform.position = Vec3::new(0.0, 0.0, -3.0);
    o.transform.scale = Vec3::new(12.0, 12.0, 0.2);
    let pane = world.add_mesh(MeshData::cube(2.0));
    let id = world.spawn(pane, material);
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    (world, id)
}

/// Glass refracts the opaque scene of this frame: the red backdrop stays red through the pane.
#[test]
fn clear_glass_refracts_the_opaque_scene() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let (world, _) = glass_over_red(Material::color(Color::WHITE).with_transmission(1.0, 1.5, 0.05, Color::WHITE));
    let center = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!(center[0] > 100, "the red backdrop must show through clear glass, got {center:?}");
    assert!(center[0] > center[1] + 40, "the pane is not tinted, got {center:?}");
}

/// Beer-Lambert: a grey tint absorbs the same share per metre, so the longer path through 0.8 m is darker than 0.1 m.
/// (A saturated tint would swallow the red channel even at 0.1 m, which proves nothing about thickness.)
#[test]
fn thicker_tinted_glass_darkens_more() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let tint = Color::rgb(0.8, 0.8, 0.8);
    let (mut world, id) = glass_over_red(Material::color(Color::WHITE).with_transmission(1.0, 1.5, 0.1, tint));
    let thin = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    world.scene.get_mut(id).expect("pane").material.thickness = 0.8;
    let thick = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!(thin[0] > 40, "0.1 m of grey glass keeps some red, got {thin:?}");
    assert!(thick[0] + 30 < thin[0], "0.8 m of the same glass must be darker: thin {thin:?}, thick {thick:?}");
}

/// The tint is what the volume keeps, not what it blocks: a black tint keeps nothing (it must not turn the ambient
/// light white), and a red tint keeps red (it must not leave cyan). See `Material::transmission_absorption`.
#[test]
fn a_glass_tint_keeps_only_its_own_channels() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let (mut world, id) = glass_over_red(Material::color(Color::WHITE).with_transmission(1.0, 1.5, 0.05, Color::BLACK));
    let black = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!(black[..3].iter().all(|&c| c < 60), "a black tint keeps no light, got {black:?}");
    world.scene.get_mut(id).expect("pane").material.transmission_tint = Color::RED;
    let red = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!(red[0] > red[1] + 60 && red[0] > red[2] + 60, "a red tint keeps red, not its complement, got {red:?}");
}

/// A striped red backdrop behind a pane, so a blurred sample loses its contrast.
fn glass_over_stripes(material: Material) -> (World, ObjectId) {
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    let mut pixels = Vec::new();
    for _ in 0..16 {
        for x in 0..16 {
            pixels.extend_from_slice(if x % 2 == 0 { &[255, 0, 0, 255] } else { &[0, 0, 0, 255] });
        }
    }
    let texture = world.assets.add_texture(ImageData::new(16, 16, pixels));
    let backdrop = world.add_mesh(MeshData::cube(1.0));
    let id = world.spawn(backdrop, Material::unlit(Color::WHITE).with_texture(texture));
    let o = world.scene.get_mut(id).expect("backdrop");
    o.transform.position = Vec3::new(0.0, 0.0, -3.0);
    o.transform.scale = Vec3::new(12.0, 12.0, 0.2);
    let pane = world.add_mesh(MeshData::cube(2.0));
    let id = world.spawn(pane, material);
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    (world, id)
}

/// Peak-to-peak red over a screen row through the pane: how much stripe detail survives the glass.
fn stripe_contrast(image: &ImageData) -> u8 {
    let (mut low, mut high) = (u8::MAX, 0);
    for v in (24..40).map(|x| image.pixel(x, 32)[0]) {
        low = low.min(v);
        high = high.max(v);
    }
    high - low
}

/// Roughness picks a bigger mip of the copy: the stripes seen through a frosted pane are flatter than through clear glass.
#[test]
fn rough_glass_blurs_the_scene_behind() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let (mut world, id) = glass_over_stripes(Material::color(Color::WHITE).with_transmission(1.0, 1.5, 0.05, Color::WHITE));
    let clear = stripe_contrast(&r.screenshot(&world).expect("screenshot"));
    world.scene.get_mut(id).expect("pane").material.roughness = 1.0;
    let frosted = stripe_contrast(&r.screenshot(&world).expect("screenshot"));
    assert!(clear > 30, "clear glass shows the stripes, got contrast {clear}");
    assert!(frosted + 10 < clear, "frosted glass must blur them: clear {clear}, frosted {frosted}");
}

/// The opaque cutoff is the object's Material.alpha_cutoff, not a pipeline constant: a texture at alpha 0.5 is cut
/// out at cutoff 0.6 and drawn after the same object's cutoff is lowered to 0.4.
#[test]
fn opaque_alpha_cutoff_discards_alpha_texels() {
    use spark_core::ImageData;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    let texture = world.assets.add_texture(ImageData::new(2, 2, [255, 255, 255, 128].repeat(4)));
    let cube = world.add_mesh(MeshData::cube(2.0));
    let id = world.spawn(cube, Material::unlit(Color::WHITE).with_texture(texture));
    world.scene.get_mut(id).expect("spawned object").material.alpha_cutoff = 0.6;
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    let cut = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!(cut[0] < 20, "alpha 0.5 below cutoff 0.6 should be discarded, got {cut:?}");
    world.scene.get_mut(id).expect("spawned object").material.alpha_cutoff = 0.4;
    let drawn = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!(drawn[0] > 200, "alpha 0.5 above cutoff 0.4 should be drawn, got {drawn:?}");
}

/// A mesh edited in place with another vertex count is uploaded again (it was silently kept as it was).
#[test]
fn a_mesh_edit_with_another_vertex_count_is_drawn() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    let mut away = MeshData::cube(2.0);
    for v in &mut away.vertices {
        v.position[0] += 100.0;
    }
    let mesh = world.add_mesh(away);
    let obj = world.spawn(mesh, Material::unlit(Color::WHITE));
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    assert!(r.screenshot(&world).unwrap().pixel(32, 32)[0] < 30);
    let mut here = MeshData::cube(2.0).vertices;
    here.push(here[0]);
    world.assets.update_mesh_vertices(mesh, here);
    world.set_mesh(obj, mesh); // the object takes the new bounds

    let center = r.screenshot(&world).unwrap().pixel(32, 32);
    assert!(center[0] > 200, "the edited mesh was not uploaded: {center:?}");
}

fn test_world() -> World {
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    let cube = world.add_mesh(MeshData::cube(2.0));
    // 4x brighter than white: only an HDR scene keeps that until tonemapping.
    world.spawn(cube, Material::unlit(Color::rgb(4.0, 4.0, 4.0)));
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    world
}

/// All twelve built-in effects together render without GPU validation errors.
#[test]
fn builtin_effects_render() {
    use spark_core::render::*;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(96, 64) else { return };
    let mut world = test_world();
    world.render.postfx = PostProcessing {
        tonemap: Tonemap::Aces,
        bloom: Some(Bloom::default()),
        auto_exposure: Some(AutoExposure::default()),
        ssao: Some(Ssao::default()),
        motion_blur: Some(MotionBlur::default()),
        dof: Some(DepthOfField::default()),
        color_grading: Some(ColorGrading::default()),
        fxaa: true,
        dither: true,
        taa: true,
        chromatic_aberration: Some(ChromaticAberration::default()),
        film_grain: Some(FilmGrain::default()),
        vignette: Some(Vignette::default()),
    };
    let scope = r.device.push_error_scope(wgpu::ErrorFilter::Validation);
    for frame in 1..=3 {
        world.time.frame = frame;
        world.scene.camera.position.x = frame as f32 * 0.1; // moving camera: motion blur path
        r.screenshot(&world).expect("screenshot");
    }
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "GPU validation error: {error:?}");
    assert_eq!(r.last_stats().post_passes, 12);
}

/// PBR (metal + rough dielectric), normal maps, emissive and mesh LOD render without GPU
/// validation errors, with and without MSAA.
#[test]
fn pbr_normal_map_and_lod_render() {
    use spark_core::ImageData;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    let normal = world.assets.add_texture(ImageData::checker(16, 4, Color::rgb(0.5, 0.5, 1.0), Color::rgb(0.7, 0.5, 0.8)));
    let base = world.assets.add_texture(ImageData::checker(16, 2, Color::WHITE, Color::GRAY));
    let sphere = world.add_mesh(MeshData::sphere(0.8, 16));
    let cube = world.add_mesh(MeshData::cube(1.0));
    let metal = Material::pbr(Color::WHITE, 1.0, 0.2).with_normal_map(Some(normal));
    let a = world.spawn(sphere, metal);
    world.scene.get_mut(a).unwrap().transform.position = Vec3::new(-1.0, 0.0, 0.0);
    let mut plastic = Material::pbr(Color::RED, 0.0, 0.8).with_normal_map(Some(normal));
    plastic.texture = Some(base);
    let b = world.spawn(cube, plastic);
    world.scene.get_mut(b).unwrap().transform.position = Vec3::new(1.0, 0.0, 0.0);
    let classic = Material::color(Color::GREEN).with_normal_map(Some(normal));
    let c = world.spawn(cube, classic);
    world.scene.get_mut(c).unwrap().transform.position = Vec3::new(0.0, 1.0, 0.0);
    world.scene.camera.position = Vec3::new(0.0, 0.0, 5.0);
    world.scene.camera.look_at(Vec3::ZERO);
    let scope = r.device.push_error_scope(wgpu::ErrorFilter::Validation);
    for samples in [4, 1] {
        world.render.msaa = samples;
        r.screenshot(&world).expect("screenshot");
    }
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "GPU validation error: {error:?}");
}

/// A shadowed point light: a blocker below it darkens the floor (-Y face of the cube), one beside it darkens the
/// wall (+X face). Each face only draws the casters that reach it, so this also checks that culling keeps them.
#[test]
fn light_shadow_cube_faces_keep_their_casters() {
    use spark_core::Light;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    world.render.shadows = false;
    let cube = world.add_mesh(MeshData::cube(1.0));
    let white = Material::color(Color::WHITE);
    let floor = world.spawn(cube, white);
    let o = world.scene.get_mut(floor).unwrap();
    o.transform.position = Vec3::new(0.0, -0.05, 0.0);
    o.transform.scale = Vec3::new(12.0, 0.1, 12.0);
    let wall = world.spawn(cube, white);
    let o = world.scene.get_mut(wall).unwrap();
    o.transform.position = Vec3::new(3.05, 2.0, 0.0);
    o.transform.scale = Vec3::new(0.1, 6.0, 12.0);
    let lamp = world.spawn_empty();
    let o = world.scene.get_mut(lamp).unwrap();
    o.transform.position = Vec3::new(0.0, 2.0, 0.0);
    let mut light = Light::point(Color::WHITE, 3.0, 9.0);
    light.shadows = true;
    o.light = Some(light);
    let mut shade = |world: &mut World, blocker: Vec3, eye: Vec3, at: Vec3| {
        world.scene.camera.position = eye;
        world.scene.camera.look_at(at);
        let lit = r.screenshot(world).expect("screenshot").pixel(32, 32);
        let b = world.spawn(cube, white);
        let o = world.scene.get_mut(b).unwrap();
        o.transform.position = blocker;
        o.transform.scale = Vec3::splat(0.3);
        let dark = r.screenshot(world).expect("screenshot").pixel(32, 32);
        world.scene.destroy(b);
        (lit[0], dark[0])
    };
    let (lit, dark) = shade(&mut world, Vec3::new(0.4, 1.0, 0.0), Vec3::new(0.8, 6.0, 3.0), Vec3::new(0.8, 0.0, 0.0));
    assert!(lit > 40 && dark < lit / 3, "floor under the blocker: lit {lit}, shadowed {dark}");
    let (lit, dark) = shade(&mut world, Vec3::new(1.5, 2.0, 0.0), Vec3::new(0.5, 2.0, 3.0), Vec3::new(3.0, 2.0, 0.0));
    assert!(lit > 40 && dark < lit / 3, "wall beside the blocker: lit {lit}, shadowed {dark}");
}

/// Emissive light shows on a black surface in the dark; past its LOD distance an object
/// draws its LOD mesh instead (here a small cube that leaves the edge pixels empty).
#[test]
fn emissive_and_lod_switch() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    let big = world.add_mesh(MeshData::cube(2.0));
    let tiny = world.add_mesh(MeshData::cube(0.5));
    let id = world.spawn(big, Material::pbr(Color::BLACK, 0.0, 1.0).with_emissive(Color::rgb(1.0, 0.0, 0.0)));
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    let image = r.screenshot(&world).expect("screenshot");
    let (center, edge) = (image.pixel(32, 32), image.pixel(20, 32));
    assert!(center[0] > 200 && center[1] < 40, "emissive not drawn: {center:?}");
    assert!(edge[0] > 200, "full mesh covers the edge: {edge:?}");
    world.scene.get_mut(id).unwrap().lod = vec![(3.0, tiny)];
    let image = r.screenshot(&world).expect("screenshot");
    assert!(image.pixel(32, 32)[0] > 200, "LOD mesh drawn");
    assert!(image.pixel(20, 32)[0] < 30, "LOD mesh replaces the full mesh: {:?}", image.pixel(20, 32));
}

/// Gradient sky: up shows `top`, down shows `bottom`; with a cubemap the face in view shows.
#[test]
fn sky_gradient_and_cubemap() {
    use spark_core::{ImageData, Sky};
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(32, 32) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.sky = Some(Sky::gradient(Color::rgb(0.0, 0.0, 1.0), Color::rgb(0.0, 1.0, 0.0)));
    world.scene.camera.position = Vec3::ZERO;
    world.scene.camera.look_at(Vec3::new(0.0, 10.0, -0.01)); // straight up
    let up = r.screenshot(&world).expect("screenshot").pixel(16, 16);
    world.scene.camera.look_at(Vec3::new(0.0, -10.0, -0.01)); // straight down
    let down = r.screenshot(&world).expect("screenshot").pixel(16, 16);
    assert!(up[2] > 200 && up[1] < 60, "up = {up:?}");
    assert!(down[1] > 200 && down[2] < 60, "down = {down:?}");

    // Faces: +X red, -X black, +Y black, -Y black, +Z black, -Z white (the camera looks along -Z).
    let colors = [Color::rgb(1.0, 0.0, 0.0), Color::BLACK, Color::BLACK, Color::BLACK, Color::BLACK, Color::WHITE];
    let cube = world.assets.add_cubemap(colors.map(|c| ImageData::new(4, 4, c.to_rgba8().repeat(16)))).unwrap();
    world.scene.sky = Some(Sky::cubemap(cube));
    let scope = r.device.push_error_scope(wgpu::ErrorFilter::Validation);
    for samples in [4, 1] {
        world.render.msaa = samples;
        world.scene.camera.look_at(Vec3::new(0.0, 0.0, -10.0));
        let fwd = r.screenshot(&world).expect("screenshot").pixel(16, 16);
        assert!(fwd.iter().take(3).all(|&c| c > 200), "-Z face: {fwd:?}");
        world.scene.camera.look_at(Vec3::new(10.0, 0.0, 0.0));
        let right = r.screenshot(&world).expect("screenshot").pixel(16, 16);
        assert!(right[0] > 200 && right[1] < 60, "+X face: {right:?}");
    }
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "GPU validation error: {error:?}");
}

/// Sky lighting: in a scene with no ambient color and no sun, a white diffuse cube is lit by
/// the sky only when `lighting` is above 0, and a metal reflects the sky.
#[test]
fn sky_lights_the_scene() {
    use spark_core::Sky;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(32, 32) else { return };
    let mut world = World::default();
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    let cube = world.add_mesh(MeshData::cube(2.0));
    let id = world.spawn(cube, Material::color(Color::WHITE));
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    let sky = Sky::gradient(Color::rgb(0.8, 0.8, 0.8), Color::rgb(0.8, 0.8, 0.8));
    world.scene.sky = Some(sky);
    let dark = r.screenshot(&world).expect("screenshot").pixel(16, 16);
    assert!(dark[0] < 20, "lighting 0 keeps the flat (black) ambient: {dark:?}");
    world.scene.sky = Some(sky.with_lighting(1.0));
    let lit = r.screenshot(&world).expect("screenshot").pixel(16, 16);
    assert!(lit[0] > 150, "sky lights the cube: {lit:?}");
    world.scene.get_mut(id).unwrap().material = Material::pbr(Color::WHITE, 1.0, 0.1);
    let metal = r.screenshot(&world).expect("screenshot").pixel(16, 16);
    assert!(metal[0] > 150, "metal reflects the sky: {metal:?}");
}

/// The tester's dense-light repro: 200 point lights of range 12 on a ring over a 200 m plane, seen from
/// (0, 40, 70). Before the wider per-cluster page their overlapping pool broke into rectangular cluster blocks.
fn dense_lights_world() -> World {
    let mut world = World::default();
    let plane = world.add_mesh(MeshData::plane(200.0, 200.0));
    world.spawn(plane, Material::color(Color::rgb(0.25, 0.25, 0.28)));
    world.scene.camera.position = Vec3::new(0.0, 40.0, 70.0);
    world.scene.camera.look_at(Vec3::ZERO);
    let golden_angle = 0.618_034 * std::f32::consts::TAU;
    for i in 1..=200 {
        let i = i as f32;
        let a = i * golden_angle;
        let r = 5.0 + (i / 200.0) * 55.0;
        let id = world.spawn_empty();
        let light = world.scene.get_mut(id).expect("spawned light");
        light.transform.position = Vec3::new(a.cos() * r, 4.0, a.sin() * r);
        light.light = Some(Light::point(Color::rgb(1.0, 0.8, 0.6), 2.0, 12.0));
    }
    world
}

/// Clustered lighting: the frame's point lights light the surface they reach, a pixel away from every light stays dark,
/// and a light whose centre sits exactly on a tile boundary of the view grid lights the pixels on BOTH sides of it -
/// the "no pop while a light crosses a cluster boundary" case at pixel level. The frame's numbers say how much of the
/// grid was used and that no cluster ever lists more than a fragment may walk.
#[test]
fn clustered_lights_light_the_scene_and_a_boundary_light_does_not_pop() {
    use spark_core::Light;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    // A wall on the XY plane at the origin, facing the camera 6 m back, with no sky and no ambient: every pixel below
    // is that wall, black unless a point light reaches it. A 90 degree view from 6 m shows +-6 m of it, so world x is
    // 6 * ndc.x and the 16 columns of the view grid are 4 pixels each: x = -3 (columns 3|4), x = 0 (7|8), x = +3 (11|12).
    let wall = world.add_mesh(MeshData::quad(40.0, 40.0));
    world.spawn(wall, Material::color(Color::WHITE));
    world.scene.camera.position = Vec3::new(0.0, 0.0, 6.0);
    world.scene.camera.fov = 90.0;
    world.scene.camera.look_at(Vec3::ZERO);
    let lamp = |world: &mut World, at: Vec3, intensity: f32, range: f32| {
        let id = world.spawn_empty();
        let light = world.scene.get_mut(id).expect("spawned light");
        light.transform.position = at;
        light.light = Some(Light::point(Color::WHITE, intensity, range));
    };
    // Two metres before the wall, one group of lights on each vertical tile boundary of the view, the centre one
    // (x = 0, the boundary between columns 7 and 8) exactly on it.
    for x in [-3.0f32, 0.0, 3.0] {
        for y in [-0.6f32, 0.0, 0.6] {
            lamp(&mut world, Vec3::new(x, y, 2.0), 6.0, 4.0);
        }
    }
    // Two hundred more lights 60 m behind the wall, each with a range of half a metre: their spheres touch nothing of
    // the wall, so the clusters it is lit from must not pay for them, and they overflow their own far cluster, an
    // overflow the frame has to count (distinct lights in no list, and the pairs a full cluster cut).
    for i in 0..200 {
        let t = i as f32 / 199.0;
        lamp(&mut world, Vec3::new(-1.0 + 2.0 * t, -0.3 + 0.6 * t, -60.0), 1.0, 0.5);
    }

    let image = r.screenshot(&world).expect("screenshot");
    let (left, right) = (image.pixel(16, 32), image.pixel(48, 32));
    assert!(left[0] > 150 && right[0] > 150, "the groups on the left and the right boundary are lit: {left:?} {right:?}");
    let dark = image.pixel(32, 2);
    assert!(dark[0] < 20, "a pixel that no light reaches stays dark: {dark:?}");
    // A fragment on either side of the boundary the centre light sits on: both are lit, so a light crossing a cluster
    // boundary does not pop off one side of it.
    let (left_side, right_side) = (image.pixel(30, 32), image.pixel(33, 32));
    assert!(left_side[0] > 150, "the pixel left of the boundary is lit: {left_side:?}");
    assert!(right_side[0] > 150, "the pixel right of the boundary is lit: {right_side:?}");

    let stats = r.last_stats();
    assert!(stats.clusters > 0, "the lights of the frame landed in some cluster of the grid: {stats:?}");
    assert!(stats.cluster_lights >= stats.clusters, "every listed cluster holds at least one light: {stats:?}");
    assert!(
        stats.cluster_max as usize <= crate::clusters::MAX_CLUSTER_LIGHTS,
        "one cluster listed {} lights, more than a fragment may walk in this grid: {stats:?}",
        stats.cluster_max
    );
    // 200 lights stack on one far cluster: 128 are kept, the 72 dimmest are in no list (the distinct `lights_dropped`,
    // never more than the frame's light count) and each full cluster counts the pairs it cuts separately.
    assert!(stats.lights_dropped > 0, "the lights in no cluster list are counted as dropped, not silently cut: {stats:?}");
    assert!(stats.lights_dropped <= 209, "drops are distinct lights, not light-cluster pairs: {stats:?}");
    assert!(stats.cluster_overflow > 0, "the full cluster's cut pairs are the separate overflow counter: {stats:?}");
}

/// The tester's dense-light pool at a resolution where a cluster tile is several pixels wide: 200 overlapping point
/// lights must light the plane smoothly, with no rectangular step where the view grid changes which lights a cell
/// lists. This is the pixel-level form of bug 6 (the 16x9x24 grid's blocks over a 200-light pool).
#[test]
fn dense_overlapping_lights_do_not_show_cluster_blocks() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(320, 180) else { return };
    let world = dense_lights_world();
    let image = r.screenshot(&world).expect("screenshot");
    let width = image.width as usize;
    let height = image.height as usize;
    let rgb = &image.pixels;
    let lum = |x: usize, y: usize| -> i32 {
        let at = (y * width + x) * 4;
        i32::from(rgb[at]) + i32::from(rgb[at + 1]) + i32::from(rgb[at + 2])
    };
    // The central part of the pool: the plane's own edge and the background are outside it, and every point there is
    // lit, so a step is the grid and not the geometry.
    let (x0, x1) = (width * 3 / 8, width * 5 / 8);
    let (y0, y1) = (height * 9 / 20, height * 3 / 5);
    let mut worst = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            worst = worst.max((lum(x + 1, y) - lum(x, y)).abs());
        }
    }
    for y in y0..y1 - 1 {
        for x in x0..x1 {
            worst = worst.max((lum(x, y + 1) - lum(x, y)).abs());
        }
    }
    assert!(worst < 60, "a cluster-shaped step of {worst} (of 765) breaks the lit pool: no tile border may show");
}

/// Image-based lighting comes from the scene sky: a PBR surface lit only by a white sky is bright,
/// and the same surface under a red sky turns red. The prefiltered maps are rebuilt when the sky
/// changes (so they are never a fixed built-in environment).
#[test]
fn ibl_follows_the_scene_sky() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    let cube = world.add_mesh(MeshData::cube(2.0));
    let id = world.spawn(cube, Material::pbr(Color::WHITE, 0.0, 0.5));
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    // Constant gradients, so every sampled direction has the same color.
    let white = Sky::gradient(Color::WHITE, Color::WHITE).with_lighting(1.0);
    let red = Sky::gradient(Color::rgb(1.0, 0.0, 0.0), Color::rgb(1.0, 0.0, 0.0)).with_lighting(1.0);
    let scope = r.device.push_error_scope(wgpu::ErrorFilter::Validation);
    world.scene.sky = Some(white);
    let lit = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!(r.ibl.enabled && r.ibl.specular.mips > 1, "prefiltered sky maps: {lit:?}");
    assert!(lit.iter().take(3).all(|&c| c > 120), "the white sky lights the PBR cube: {lit:?}");
    world.scene.sky = Some(red);
    let red_lit = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!(red_lit[0] > 120 && red_lit[1] < 40 && red_lit[2] < 40, "IBL follows the sky: {red_lit:?}");
    // A metal reads the prefiltered specular map, not just the irradiance.
    world.scene.get_mut(id).unwrap().material = Material::pbr(Color::WHITE, 1.0, 0.2);
    let metal = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!(metal[0] > 120 && metal[1] < 40, "metal reflects the sky: {metal:?}");
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "GPU validation error: {error:?}");
}

/// A reflection probe stands in for the sky: the polished floor of a room mirrors the red wall captured inside the
/// probe's box, where without it the same floor mirrors the white sky.
#[test]
fn a_reflection_probe_replaces_the_sky_inside_its_box() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    // Constant white sky: without a probe every reflection in the scene is white.
    world.scene.sky = Some(Sky::gradient(Color::WHITE, Color::WHITE).with_lighting(1.0));
    let floor = world.add_mesh(MeshData::plane(20.0, 20.0));
    world.spawn(floor, Material::pbr(Color::WHITE, 1.0, 0.05));
    // A red wall behind the floor point the camera looks at: the floor reflects it.
    let wall = world.add_mesh(MeshData::cube(1.0));
    let id = world.spawn(wall, Material::unlit(Color::rgb(1.0, 0.0, 0.0)));
    {
        let o = world.scene.get_mut(id).expect("red wall");
        o.transform.position = Vec3::new(0.0, 3.0, -5.0);
        o.transform.scale = Vec3::new(6.0, 6.0, 2.0);
    }
    world.scene.camera.position = Vec3::new(0.0, 2.0, 5.0);
    world.scene.camera.look_at(Vec3::ZERO);
    let scope = r.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let sky = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!(sky.iter().take(3).all(|&c| c > 150), "the mirror floor reflects the white sky: {sky:?}");
    world.reflection_probes.add(spark_core::reflection_probe::ReflectionProbe {
        position: Vec3::new(0.0, 2.0, 0.0),
        size: Vec3::new(20.0, 12.0, 20.0),
        ..Default::default()
    });
    let probe = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!(probe[0] > 40 && probe[0] > probe[1] + 20 && probe[0] > probe[2] + 20, "the probe puts the red wall in the floor: {probe:?}");
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "GPU validation error: {error:?}");
}

/// Values above 1 reach the tonemapper: Reinhard x / (1 + x) stays above 0.5 (sRGB 188) only
/// if the scene kept x > 1; an 8-bit scene clips to 1.0 first and gives exactly ~188.
#[test]
fn hdr_scene_reaches_tonemapper() {
    use spark_core::render::Tonemap;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    if r.scene_format != HDR_FORMAT {
        return unavailable("adapter has no HDR render target");
    }
    let mut world = test_world();
    world.render.postfx.tonemap = Tonemap::Reinhard;
    let center = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!((200..=252).contains(&center[0]), "center = {center:?}");
}

/// Restarting a game again and again does not upload its unchanged files again, and leaves nothing behind.
#[test]
fn reloads_keep_unchanged_textures_on_the_gpu() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let dir = std::env::temp_dir().join(format!("spark-render-reload-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    spark_core::ImageData::solid(Color::WHITE).save_png(&dir.join("white.png")).unwrap();
    spark_core::ImageData::solid(Color::BLACK).save_png(&dir.join("black.png")).unwrap();
    let mut world = World::default();
    let mut uploads = Vec::new();
    for round in 0..20 {
        world.reset();
        world.assets.root = dir.clone();
        world.scene.background = Color::BLACK;
        // Loaded in another order each time: the ids change, the pictures must not.
        let names = if round % 2 == 0 { ["white.png", "black.png"] } else { ["black.png", "white.png"] };
        for n in names {
            world.assets.load_texture(n).unwrap();
        }
        let white = world.assets.load_texture("white.png").unwrap();
        let cube = world.add_mesh(MeshData::cube(2.0));
        let mut m = Material::unlit(Color::WHITE);
        m.texture = Some(white);
        world.spawn(cube, m);
        world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
        world.scene.camera.look_at(Vec3::ZERO);
        let image = r.screenshot(&world).expect("screenshot");
        assert!(image.pixel(32, 32)[0] > 200, "round {round}: {:?}", image.pixel(32, 32));
        uploads.push(r.uploads());
        assert_eq!((r.textures.len(), r.meshes.len()), (2, 1), "round {round}");
    }
    // Only the mesh made by code is uploaded again.
    assert!(uploads.windows(2).all(|w| w[1] == w[0] + 1), "{uploads:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A freed texture is replaced on the GPU (also where a material map or a shader is bound to it); the file can be loaded again.
#[test]
fn freed_textures_leave_the_gpu() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let dir = std::env::temp_dir().join(format!("spark-render-free-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    spark_core::ImageData::new(64, 64, [0, 0, 0, 255].repeat(64 * 64)).save_png(&dir.join("black.png")).unwrap();
    let mut world = World::default();
    world.assets.root = dir.clone();
    world.scene.background = Color::BLACK;
    let black = world.assets.load_texture("black.png").unwrap();
    let cube = world.add_mesh(MeshData::cube(2.0));
    let mut m = Material::unlit(Color::WHITE);
    m.texture = Some(black);
    m.orm_map = Some(black);
    world.spawn(cube, m);
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    assert!(r.screenshot(&world).expect("screenshot").pixel(32, 32)[0] < 20);
    assert_eq!(r.textures[0].texture.width(), 64);

    assert!(world.assets.free_texture(black));
    assert!(r.screenshot(&world).expect("screenshot").pixel(32, 32)[0] > 200, "drawn without the texture");
    assert_eq!(r.textures[0].texture.width(), 1);
    assert!(r.data_textures.values().all(|v| v.texture().width() == 1));
    let again = world.assets.load_texture("black.png").unwrap();
    assert_ne!(again, black);
    let uploads = r.uploads();
    r.screenshot(&world).expect("screenshot");
    assert_eq!(r.uploads(), uploads + 1, "only the new one");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Normal and ORM maps are numbers: their mips are plain averages (normals renormalized), not sRGB blends.
#[test]
fn data_mips_are_linear() {
    let px = |a: [u8; 4], b: [u8; 4]| spark_core::ImageData::new(2, 2, [a, b, a, b].concat());
    let (levels, data) = crate::assets::data_mips(&px([0, 0, 0, 255], [255, 100, 50, 255]), crate::resources::MapRole::Data);
    assert_eq!((levels, &data[16..20]), (2, &[128u8, 50, 25, 255][..]));
    // Two normals tilted to opposite sides average to straight up, at full length.
    let (_, data) = crate::assets::data_mips(&px([218, 128, 218, 255], [38, 128, 218, 255]), crate::resources::MapRole::Normal);
    let n: Vec<f32> = data[16..19].iter().map(|b| f32::from(*b) / 255.0 * 2.0 - 1.0).collect();
    assert!(n[0].abs() < 0.02 && n[1].abs() < 0.02 && n[2] > 0.98, "{n:?}");
}

/// A material's maps reach the shader with the right meaning: an ORM value is what the image says (no sRGB curve), the
/// emissive map masks the glow.
#[test]
fn material_maps_are_sampled_as_they_are() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let half = |c: [u8; 4]| spark_core::ImageData::new(2, 2, [c, c, c, c].concat());
    let mut shot = |orm: Option<[u8; 4]>, emissive: Option<[u8; 4]>| {
        let mut world = World::default();
        world.scene.background = Color::BLACK;
        world.scene.sun.intensity = 0.0;
        world.scene.ambient = Color::rgb(0.5, 0.5, 0.5);
        let cube = world.add_mesh(MeshData::cube(2.0));
        let mut m = Material::pbr(Color::WHITE, 0.0, 1.0);
        m.orm_map = orm.map(|c| world.assets.add_texture(half(c)));
        m.emissive_map = emissive.map(|c| world.assets.add_texture(half(c)));
        if emissive.is_some() {
            m.color = Color::BLACK;
            m.emissive = Color::WHITE;
        }
        world.spawn(cube, m);
        world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
        world.scene.camera.look_at(Vec3::ZERO);
        // The same renderer draws unrelated worlds: none of their assets are the same.
        world.assets.clear_generation_for_tests();
        r.screenshot(&world).expect("screenshot").pixel(32, 32)
    };
    let plain = shot(None, None)[0];
    let full = shot(Some([255, 255, 0, 255]), None)[0];
    assert!(plain.abs_diff(full) <= 2, "white occlusion changes nothing: {plain} {full}");
    // Occlusion 188 / 255 = 0.737 in linear light; read through the sRGB curve it would be 0.5.
    let dim = shot(Some([188, 255, 0, 255]), None)[0];
    let linear = |v: u8| (f32::from(v) / 255.0).powf(2.2);
    let ratio = linear(dim) / linear(full);
    assert!((ratio - 0.737).abs() < 0.06, "occlusion came out as {ratio}");
    let glow = shot(None, Some([255, 0, 0, 255]));
    assert!(glow[0] > 200 && glow[1] < 60, "{glow:?}");
}

/// Every cascade contains its slice of the view, near slices are sharper, and turning the camera moves the maps by whole
/// texels only.
#[test]
fn cascades_cover_the_view_and_do_not_crawl() {
    use crate::lighting::sun_cascades;
    let mut cam = spark_core::Camera { position: Vec3::new(3.0, 5.0, -2.0), ..Default::default() };
    cam.look_at(Vec3::new(20.0, 0.0, 30.0));
    let sun = Vec3::new(-0.4, -1.0, -0.3);
    let c = sun_cascades(&cam, 16.0 / 9.0, sun, 150.0, 1024, 4);
    assert_eq!(c.len(), 4);
    assert!(c.windows(2).all(|w| w[0].1 < w[1].1 && w[0].2 < w[1].2), "{c:?}");
    assert!((c[3].1 - 150.0).abs() < 0.01);
    let single = sun_cascades(&cam, 16.0 / 9.0, sun, 150.0, 1024, 1);
    assert!(c[0].2 < single[0].2 * 0.25, "the near map is at least 4 times sharper: {} {}", c[0].2, single[0].2);
    let inv = (cam.render_projection(16.0 / 9.0) * cam.view()).inverse();
    let mut start = cam.near.max(0.05);
    for (vp, end, _) in &c {
        for d in [start, (start + end) * 0.5, *end] {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (0.0, 0.0)] {
                // A ray through the screen corner, at view depth d.
                let p = inv.project_point3(Vec3::new(x, y, 0.5));
                let dir = (p - cam.position) / (p - cam.position).dot(cam.forward());
                let clip = vp.project_point3(cam.position + dir * d);
                assert!(clip.x.abs() <= 1.001 && clip.y.abs() <= 1.001 && (0.0..=1.0).contains(&clip.z), "depth {d}: {clip}");
            }
        }
        start = *end;
    }
    // The same world point lands on the same place inside its texel after the camera turned a little.
    let mut turned = cam;
    turned.look_at(Vec3::new(21.0, 0.0, 29.0));
    let t = sun_cascades(&turned, 16.0 / 9.0, sun, 150.0, 1024, 4);
    for (a, b) in c.iter().zip(&t) {
        let at = |vp: &spark_core::Mat4| vp.project_point3(Vec3::ZERO) * 512.0;
        let d = at(&a.0) - at(&b.0);
        assert!((d.x - d.x.round()).abs() < 0.02 && (d.y - d.y.round()).abs() < 0.02, "{d}");
    }
}

/// A box on the ground throws its shadow with one map and with four, near and far.
#[test]
fn cascaded_shadows_fall_where_the_single_map_puts_them() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(128, 128) else { return };
    let mut shot = |cascades: u32, distance: f32, box_z: f32| {
        let mut world = World::default();
        world.assets.clear_generation_for_tests();
        world.scene.background = Color::BLACK;
        world.scene.ambient = Color::BLACK;
        world.scene.sun.direction = Vec3::new(0.0, -1.0, 0.0);
        world.scene.sun.color = Color::WHITE;
        world.scene.sun.intensity = 1.0;
        world.render.shadow_cascades = cascades;
        world.render.shadow_distance = distance;
        let ground = world.add_mesh(MeshData::plane(400.0, 400.0));
        world.spawn(ground, Material::color(Color::WHITE));
        let cube = world.add_mesh(MeshData::cube(4.0));
        let o = world.spawn(cube, Material::color(Color::WHITE));
        world.scene[o].transform.position = Vec3::new(0.0, 8.0, box_z);
        world.scene.camera.position = Vec3::new(0.0, 6.0, box_z + 12.0);
        world.scene.camera.look_at(Vec3::new(0.0, 0.0, box_z));
        let image = r.screenshot(&world).expect("screenshot");
        (image.pixel(64, 64)[0], image.pixel(8, 100)[0])
    };
    for (cascades, distance, z) in [(1, 60.0, 0.0), (4, 200.0, 0.0), (3, 300.0, -50.0)] {
        let (shadow, lit) = shot(cascades, distance, z);
        assert!(lit > 150 && shadow < 40, "{cascades} cascades, {distance} m: shadow {shadow}, lit {lit}");
    }
}

#[test]
fn particles_are_drawn_in_their_color() {
    use spark_core::particles::{ParticleSpec, attach, burst, update};
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::new();
    world.scene.background = Color::BLACK;
    world.scene.camera.position = Vec3::new(0.0, 0.0, 3.0);
    world.scene.camera.look_at(Vec3::ZERO);
    let id = world.spawn_empty();
    let spec = ParticleSpec { speed: [0.0, 0.0], size: [1.0, 1.0], color: [Color::RED, Color::RED], ..Default::default() };
    attach(&mut world, id, spec);
    burst(&mut world, id, 1);
    update(&mut world, 0.001);
    let image = r.screenshot(&world).unwrap();
    let [red, green, blue, _] = image.pixel(32, 32);
    assert!(red > 200 && green < 70 && blue < 70, "{red} {green} {blue}");
    assert_eq!(image.pixel(2, 2)[0], 0, "nothing beside it");
}

#[test]
fn untextured_particles_are_soft_round_sprites() {
    use spark_core::particles::{ParticleSpec, attach, burst, update};
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::new();
    world.scene.background = Color::BLACK;
    world.scene.camera.position = Vec3::new(0.0, 0.0, 3.0);
    world.scene.camera.look_at(Vec3::ZERO);
    let id = world.spawn_empty();
    // A quad wider than the view: its centre and an inner corner both lie on the screen, so a hard square would fill
    // both pixels while the default radial falloff leaves only the centre bright.
    let spec = ParticleSpec { speed: [0.0, 0.0], size: [3.0, 3.0], color: [Color::WHITE, Color::WHITE], ..Default::default() };
    attach(&mut world, id, spec);
    burst(&mut world, id, 1);
    update(&mut world, 0.001);
    let image = r.screenshot(&world).unwrap();
    let center = image.pixel(32, 32)[0];
    let corner = image.pixel(8, 8)[0];
    assert!(center > 150, "the centre of the sprite is bright: {center}");
    assert!(corner * 3 < center, "the falloff darkens the corner: centre {center}, corner {corner}");
}

/// A slanted edge over many frames: temporal antialiasing gives in-between values where one frame has none, and a
/// still picture stays where it is.
#[test]
fn taa_smooths_edges_over_frames() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = test_world();
    world.render.msaa = 1;
    let id = world.scene.iter().next().unwrap().0;
    world.scene[id].material = Material::unlit(Color::WHITE);
    world.scene[id].transform.rotation = spark_core::Quat::from_rotation_z(0.2);
    let between = |i: &spark_core::ImageData| i.pixels.as_chunks::<4>().0.iter().filter(|p| p[0] > 20 && p[0] < 235).count();
    let hard = r.screenshot(&world).unwrap();
    world.render.postfx.taa = true;
    let mut image = hard.clone();
    for _ in 0..40 {
        world.time.advance(1.0 / 60.0);
        image = r.screenshot(&world).unwrap();
    }
    assert!(between(&image) > between(&hard) + 40, "{} before, {} after", between(&hard), between(&image));
    assert!(image.pixel(32, 32)[0] > 240 && image.pixel(1, 1)[0] < 10);
    // The edge did not move: the mean brightness is the same.
    let mean = |i: &spark_core::ImageData| i.pixels.as_chunks::<4>().0.iter().map(|p| f64::from(p[0])).sum::<f64>() / 4096.0;
    assert!((mean(&image) - mean(&hard)).abs() < 6.0, "{} {}", mean(&image), mean(&hard));
}

/// The 2D "scene" layer under temporal antialiasing: a rectangle stays sharp while the 3D camera turns (it is not jittered,
/// so mixing it with the 3D history smeared it).
#[test]
fn taa_leaves_the_2d_scene_layer_sharp() {
    use spark_core::{Align, Layer, Vec2};
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.render.msaa = 1;
    world.render.postfx.taa = true;
    let mut image = None;
    for f in 0..30 {
        world.time.advance(1.0 / 60.0);
        world.scene.camera.position = Vec3::new(f as f32 * 0.3, 0.0, 4.0);
        world.scene.camera.look_at(Vec3::new(f as f32 * 0.3 + 1.0, 0.0, 0.0));
        world.canvas.begin_frame((64, 64));
        world.canvas.set_layer(Layer::Scene);
        let size = world.canvas.size();
        world.canvas.rect(Vec2::ZERO, Vec2::new(size.x * 0.5, size.y), Color::WHITE, Align::TOP_LEFT);
        // A line one pixel wide: the finest thing TAA can blur.
        world.canvas.rect(Vec2::new(size.x * 48.0 / 64.0, 0.0), Vec2::new(size.x / 64.0, size.y), Color::WHITE, Align::TOP_LEFT);
        image = Some(r.screenshot(&world).unwrap());
    }
    let image = image.unwrap();
    for y in [8, 32, 56] {
        assert!(image.pixel(30, y)[0] > 240, "inside: {:?}", image.pixel(30, y));
        assert!(image.pixel(34, y)[0] < 10, "outside, smeared: {:?}", image.pixel(34, y));
        assert!(image.pixel(48, y)[0] > 240, "thin line blurred: {:?}", image.pixel(48, y));
        assert!(image.pixel(47, y)[0] < 10 && image.pixel(49, y)[0] < 10, "thin line smeared");
    }
}

/// Mean absolute difference over the RGB channels of two pictures of the same size, 0..255 per channel.
fn mean_channel_error(a: &spark_core::ImageData, b: &spark_core::ImageData) -> f64 {
    assert_eq!((a.width, a.height), (b.width, b.height), "pictures of different sizes");
    let (mut sum, mut channels) = (0.0f64, 0u64);
    for (pa, pb) in a.pixels.as_chunks::<4>().0.iter().zip(b.pixels.as_chunks::<4>().0.iter()) {
        for c in 0..3 {
            sum += (f64::from(pa[c]) - f64::from(pb[c])).abs();
            channels += 1;
        }
    }
    if channels == 0 { 0.0 } else { sum / channels as f64 }
}

/// Culling phase 2: a big opaque wall in front of eight cubes takes them out of the color pass and leaves the picture
/// alone. Enabling occlusion only records the first frame's depth; the frame after it is the one that can reject.
#[test]
fn occlusion_culling_drops_objects_a_wall_fully_hides() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    world.render.shadows = false;
    let cube = world.add_mesh(MeshData::cube(1.0));
    // A 60 x 60 m wall at the origin covers the whole view from 10 m away; eight cubes sit 6 m behind it, each well
    // inside its silhouette.
    let wall = world.spawn(cube, Material::unlit(Color::WHITE));
    world.scene[wall].transform.scale = Vec3::new(60.0, 60.0, 0.2);
    const CUBES: u32 = 8;
    for i in 0..CUBES {
        let id = world.spawn(cube, Material::unlit(Color::rgb(1.0, 0.5, 0.0)));
        let o = &mut world.scene[id];
        o.transform.position = Vec3::new(-2.1 + 1.4 * (i % 4) as f32, if i < 4 { 0.7 } else { -0.7 }, -6.0);
        o.transform.scale = Vec3::splat(0.6);
    }
    world.scene.camera.position = Vec3::new(0.0, 0.0, 10.0);
    world.scene.camera.look_at(Vec3::ZERO);

    r.set_occlusion(false);
    assert!(!r.occlusion_enabled(), "the control render runs with occlusion off");
    r.screenshot(&world).expect("screenshot");
    let plain = r.screenshot(&world).expect("screenshot");
    let off = r.last_stats();
    assert_eq!(off.occluded, 0, "occlusion off must reject nothing: {off:?}");

    r.set_occlusion(true);
    assert!(r.occlusion_enabled());
    r.screenshot(&world).expect("screenshot"); // records this frame's depth, rejects nothing yet
    let hidden = r.screenshot(&world).expect("screenshot"); // tests against the pyramid built from that depth
    let on = r.last_stats();
    assert!(
        on.occluded > 0,
        "the wall hides nothing: occluded {}, instances {} ({} without occlusion)",
        on.occluded,
        on.instances,
        off.instances
    );
    assert_eq!(on.occluded, CUBES, "the wall covers every cube: {on:?} vs {off:?}");
    assert!(
        on.instances < off.instances,
        "fewer instance records must reach the color pass: {} with occlusion, {} without",
        on.instances,
        off.instances
    );
    assert_eq!(on.instances + on.occluded, off.instances, "every rejected object left the color pass: {on:?} vs {off:?}");

    // The hidden cubes were behind the wall: the same picture, to the last channel.
    let error = mean_channel_error(&plain, &hidden);
    assert!(error <= 1.0 / 255.0, "occlusion changed the picture: mean absolute channel error {error:.6} (allowed {:.6})", 1.0 / 255.0);
}

/// The query is conservative: a cube seen through the gap between two occluders is never rejected and is still drawn
/// on the frame after the depth was recorded.
#[test]
fn occlusion_culling_keeps_what_shows_through_a_gap() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(128, 128) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    world.render.shadows = false;
    let cube = world.add_mesh(MeshData::cube(1.0));
    // Two 40 x 60 m walls at the origin leave a 4 m gap: 44 px wide on this camera, wider than one 16 px tile, so the
    // tiles around the centre see the background as well as the cube.
    for side in [-1.0f32, 1.0] {
        let id = world.spawn(cube, Material::unlit(Color::WHITE));
        let o = &mut world.scene[id];
        o.transform.position = Vec3::new(side * 22.0, 0.0, 0.0);
        o.transform.scale = Vec3::new(40.0, 60.0, 0.2);
    }
    let seen = world.spawn(cube, Material::unlit(Color::rgb(1.0, 0.0, 0.0)));
    world.scene[seen].transform.position = Vec3::new(0.0, 0.0, -5.0);
    world.scene[seen].transform.scale = Vec3::splat(0.6);
    world.scene.camera.position = Vec3::new(0.0, 0.0, 10.0);
    world.scene.camera.look_at(Vec3::ZERO);

    r.set_occlusion(true);
    r.screenshot(&world).expect("screenshot"); // records the depth
    let image = r.screenshot(&world).expect("screenshot"); // the frame that could reject
    let stats = r.last_stats();
    assert_eq!(stats.occluded, 0, "the gap shows the background, so nothing may be rejected: {stats:?}");
    assert_eq!(stats.instances, 3, "both walls and the cube through the gap are drawn: {stats:?}");
    let center = image.pixel(64, 64);
    assert!(center[0] > 200 && center[1] < 60 && center[2] < 60, "the cube through the gap is gone: {center:?}");
}

/// A frame whose depth map has not landed yet draws every instance: the readback never waits for the GPU, so the
/// frame after a slow one culls nothing instead of paying for it. The map cannot land here because the frame that
/// recorded the depth also queued far more copying than the CPU needs to prepare the next frame, which is exactly
/// the case a waiting readback turns into a stall every frame.
#[test]
fn a_frame_without_a_ready_depth_map_draws_every_instance() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    world.render.shadows = false;
    let cube = world.add_mesh(MeshData::cube(1.0));
    let wall = world.spawn(cube, Material::unlit(Color::WHITE));
    world.scene[wall].transform.scale = Vec3::new(60.0, 60.0, 0.2);
    for i in 0..8 {
        let id = world.spawn(cube, Material::unlit(Color::rgb(1.0, 0.5, 0.0)));
        let o = &mut world.scene[id];
        o.transform.position = Vec3::new(-2.1 + 1.4 * (i % 4) as f32, if i < 4 { 0.7 } else { -0.7 }, -6.0);
        o.transform.scale = Vec3::splat(0.6);
    }
    world.scene.camera.position = Vec3::new(0.0, 0.0, 10.0);
    world.scene.camera.look_at(Vec3::ZERO);

    // What a frame draws with occlusion off, so "every instance" has a number.
    r.set_occlusion(false);
    let plain = {
        let mut encoder = r.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("spark occlusion test") });
        r.draw_scene(&mut encoder, &world).expect("draw_scene")
    };
    // A copy costing far more than a frame: it keeps the GPU busy past the end of this frame's preparation.
    const SLOW: u64 = 64 << 20;
    let slow = |label: &str| {
        r.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: SLOW,
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let (source, dest) = (slow("spark occlusion test source"), slow("spark occlusion test dest"));

    r.set_occlusion(true);
    let mut encoder = r.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("spark occlusion test") });
    let first = r.draw_scene(&mut encoder, &world).expect("draw_scene");
    for _ in 0..8 {
        encoder.copy_buffer_to_buffer(&source, 0, &dest, 0, SLOW);
    }
    r.queue.submit([encoder.finish()]);
    assert_eq!(first.occluded, 0, "the first frame of a scene has no depth to cull with: {first:?}");

    // The frame after it: the grid is still being copied on the GPU.
    let mut encoder = r.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("spark occlusion test") });
    let second = r.draw_scene(&mut encoder, &world).expect("draw_scene");
    r.queue.submit([encoder.finish()]);
    assert!(!r.occlusion.has_pyramid(), "the depth map must not have landed yet for this test to mean anything");
    assert_eq!(second.occluded, 0, "a frame without a ready depth map rejects nothing: {second:?}");
    assert_eq!(second.instances, plain.instances, "every instance is drawn: {second:?} vs {plain:?}");
    // Let the queued copies finish before the device goes away.
    let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
}

/// One renderer draws frames two ways: the capture path (`screenshot`, which waits for the GPU) and the frame path
/// (`draw_scene` + submit, which does not). Both read back into the same staging buffer, so interleaving them is the
/// shape a leaked map, a second view or a lost readback would break: after the captures the pyramid must still be
/// there, and nothing may panic.
#[test]
fn occlusion_readback_survives_a_capture_interleaved_with_frames() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    world.render.shadows = false;
    let cube = world.add_mesh(MeshData::cube(1.0));
    let wall = world.spawn(cube, Material::unlit(Color::WHITE));
    world.scene[wall].transform.scale = Vec3::new(60.0, 60.0, 0.2);
    for i in 0..8 {
        let id = world.spawn(cube, Material::unlit(Color::rgb(1.0, 0.5, 0.0)));
        let o = &mut world.scene[id];
        o.transform.position = Vec3::new(-2.1 + 1.4 * (i % 4) as f32, if i < 4 { 0.7 } else { -0.7 }, -6.0);
        o.transform.scale = Vec3::splat(0.6);
    }
    world.scene.camera.position = Vec3::new(0.0, 0.0, 10.0);
    world.scene.camera.look_at(Vec3::ZERO);

    let frame = |r: &mut Renderer, world: &World| {
        let mut encoder = r.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("spark occlusion test") });
        let stats = r.draw_scene(&mut encoder, world).expect("draw_scene");
        r.queue.submit([encoder.finish()]);
        stats
    };

    r.set_occlusion(true);
    // Two frames in flight, then a capture over them, then a frame, then a second capture, all without a wait
    // between them: the staging buffer is mapped, unmapped, mapped and unmapped again while the GPU is behind.
    // A leaked map, a second view or an unread grid would panic here instead of returning.
    frame(&mut r, &world);
    frame(&mut r, &world);
    r.screenshot(&world).expect("screenshot after frames");
    frame(&mut r, &world);
    r.screenshot(&world).expect("screenshot over a frame in flight");
    // The readback must still deliver after that: the map was dropped, not leaked, and the grid is re-recorded.
    // Waiting here is what the capture path does anyway, so the frame after it is the deterministic one to check.
    let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
    let stats = frame(&mut r, &world);
    assert!(r.occlusion.has_pyramid(), "the readback must hand over a pyramid again after the interleaving");
    assert_eq!(stats.occluded, 8, "the wall covers every cube after the interleaving: {stats:?}");
    assert_eq!(stats.instances, 1, "only the wall is drawn: {stats:?}");
}

/// The GPU pass and the CPU path reject the same objects when only the frustum phase runs: one cube behind the camera
/// is culled, the two in front are drawn, and both paths produce the same picture.
#[test]
fn gpu_culling_matches_the_cpu_path_frustum_for_frustum() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(96, 96) else { return };
    if !r.gpu_culling() {
        return unavailable("adapter cannot run the GPU cull pass");
    }
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    world.render.shadows = false;
    let cube = world.add_mesh(MeshData::cube(1.0));
    // A second mesh makes a second color batch, so the nonzero first instance of its indirect draw is exercised.
    let small = world.add_mesh(MeshData::cube(0.8));
    // Two cubes in front of the camera, one behind it: the frustum test alone separates them.
    for (mesh, x, z) in [(cube, -1.5f32, 0.0f32), (small, 1.5, 0.0), (cube, 0.0, 6.0)] {
        let id = world.spawn(mesh, Material::unlit(Color::WHITE));
        world.scene[id].transform.position = Vec3::new(x, 0.0, z);
    }
    world.scene.camera.position = Vec3::new(0.0, 0.0, 5.0);
    world.scene.camera.look_at(Vec3::ZERO);

    r.set_occlusion(false);
    r.set_gpu_culling(false);
    assert!(!r.gpu_culling());
    r.screenshot(&world).expect("screenshot");
    let cpu = r.screenshot(&world).expect("screenshot");
    let cpu_stats = r.last_stats();
    assert_eq!((cpu_stats.instances, cpu_stats.culled), (2, 1), "the CPU path draws two of three cubes: {cpu_stats:?}");
    assert_eq!((cpu_stats.gpu_culled, cpu_stats.gpu_visible), (0, 0), "the CPU path reports no GPU counters: {cpu_stats:?}");

    r.set_gpu_culling(true);
    assert!(r.gpu_culling());
    r.screenshot(&world).expect("screenshot"); // the counters of the first GPU frame land on the next one
    let gpu = r.screenshot(&world).expect("screenshot");
    let gpu_stats = r.last_stats();
    assert_eq!((gpu_stats.gpu_culled, gpu_stats.gpu_visible), (1, 2), "the GPU rejects and keeps the same cubes: {gpu_stats:?}");
    assert_eq!((gpu_stats.instances, gpu_stats.culled), (2, 1), "the CPU stats still describe the same frame: {gpu_stats:?}");
    let error = mean_channel_error(&cpu, &gpu);
    assert!(error <= 1.0 / 255.0, "GPU culling changed the picture: mean absolute channel error {error:.6}");
}

/// The GPU Hi-Z phase rejects the same eight cubes the CPU phase does when a wall covers them, and the wall alone
/// reaches the picture.
#[test]
fn gpu_hi_z_culling_rejects_the_cubes_a_wall_hides() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    if !r.gpu_culling() {
        return unavailable("adapter cannot run the GPU cull pass");
    }
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    world.render.shadows = false;
    let cube = world.add_mesh(MeshData::cube(1.0));
    let wall = world.spawn(cube, Material::unlit(Color::WHITE));
    world.scene[wall].transform.scale = Vec3::new(60.0, 60.0, 0.2);
    for i in 0..8 {
        let id = world.spawn(cube, Material::unlit(Color::rgb(1.0, 0.5, 0.0)));
        let o = &mut world.scene[id];
        o.transform.position = Vec3::new(-2.1 + 1.4 * (i % 4) as f32, if i < 4 { 0.7 } else { -0.7 }, -6.0);
        o.transform.scale = Vec3::splat(0.6);
    }
    world.scene.camera.position = Vec3::new(0.0, 0.0, 10.0);
    world.scene.camera.look_at(Vec3::ZERO);

    r.set_occlusion(true);
    r.screenshot(&world).expect("screenshot"); // records the depth and culls with it in the same capture
    let image = r.screenshot(&world).expect("screenshot"); // reads the counters of the first culling frame
    let stats = r.last_stats();
    assert_eq!((stats.occluded, stats.instances), (8, 1), "the CPU agrees the wall hides every cube: {stats:?}");
    assert_eq!((stats.gpu_culled, stats.gpu_visible), (8, 1), "the GPU pass rejects every cube behind the wall: {stats:?}");

    // The CPU path draws the same wall-only picture: the GPU rejected exactly what the CPU did.
    r.set_gpu_culling(false);
    let cpu = r.screenshot(&world).expect("screenshot");
    let error = mean_channel_error(&cpu, &image);
    assert!(error <= 1.0 / 255.0, "GPU and CPU occlusion differ: mean absolute channel error {error:.6}");
}

/// A renderer with GPU culling switched off draws through the direct path and reports zero GPU counters, whether the
/// switch is off or the adapter never supported the pass.
#[test]
fn gpu_culling_falls_back_to_direct_draws() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    world.scene.ambient = Color::BLACK;
    world.scene.sun.intensity = 0.0;
    world.render.shadows = false;
    let cube = world.add_mesh(MeshData::cube(1.0));
    world.spawn(cube, Material::unlit(Color::WHITE));
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);

    r.set_occlusion(false);
    r.set_gpu_culling(false);
    assert!(!r.gpu_culling(), "the switch is off");
    let image = r.screenshot(&world).expect("screenshot");
    let stats = r.last_stats();
    assert_eq!((stats.instances, stats.culled), (1, 0), "the direct path still draws the cube: {stats:?}");
    assert_eq!((stats.gpu_culled, stats.gpu_visible), (0, 0), "no GPU pass ran: {stats:?}");
    assert!(image.pixel(32, 32)[0] > 0, "the capture holds the cube");

    // Asking for the pass on a device that cannot run it is the same fallback, with the same numbers.
    r.set_gpu_culling(true);
    if !r.gpu_culling() {
        let stats = {
            r.screenshot(&world).expect("screenshot");
            r.last_stats()
        };
        assert_eq!(
            (stats.instances, stats.gpu_culled, stats.gpu_visible),
            (1, 0, 0),
            "an unsupported device stays on the CPU path: {stats:?}"
        );
    }
}

// ── W4-PASS: the frame's passes are declared in the pass graph, and execution follows that declaration ──────────────

/// Every built-in effect on, for the order tests: the longest post chain the engine can build.
fn all_postfx() -> spark_core::render::PostProcessing {
    use spark_core::render::*;
    PostProcessing {
        tonemap: Tonemap::Aces,
        bloom: Some(Bloom::default()),
        auto_exposure: Some(AutoExposure::default()),
        ssao: Some(Ssao::default()),
        motion_blur: Some(MotionBlur::default()),
        dof: Some(DepthOfField::default()),
        color_grading: Some(ColorGrading::default()),
        fxaa: true,
        dither: true,
        taa: true,
        chromatic_aberration: Some(ChromaticAberration::default()),
        film_grain: Some(FilmGrain::default()),
        vignette: Some(Vignette::default()),
    }
}

/// The graph declares every pass that runs today - the 3D passes and all 12 built-in post effects - and the order the
/// frame executed is exactly the declared order, including the per-pass GPU timings the debug flag asks for.
#[test]
fn executed_pass_order_matches_the_declared_graph() {
    use spark_core::shader::PostFxKind;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(96, 64) else { return };
    r.set_pass_timings(true);
    assert!(r.pass_timings());
    let mut world = test_world();
    world.render.postfx = all_postfx();
    let mut last = None;
    for frame in 1..=3 {
        world.time.frame = frame;
        last = Some(r.screenshot(&world).expect("screenshot"));
    }
    let image = last.expect("three frames were rendered");
    assert!(image.width == 96 && image.height == 64);
    let stats = r.last_stats();
    let declared = r.graph.names();
    let count = stats.pass_count as usize;
    let executed: Vec<&str> = stats.passes[..count].iter().map(|pass| pass.name).collect();
    assert_eq!(executed, declared, "the frame executed the graph's declared order");
    // The 3D passes are the frame's first passes, in the documented order (TAA moves the 2D layer into post).
    assert_eq!(&declared[..4], ["sun_shadow", "scene", "depth_resolve", "occlusion"], "declared: {declared:?}");
    // Every built-in effect the settings turn on is declared, and the final upscale to the output is last.
    for kind in PostFxKind::ALL {
        let prefix = crate::pass_graph::fx_prefix(kind);
        assert!(declared.iter().any(|name| name.starts_with(prefix)), "{prefix} is missing from {declared:?}");
    }
    let last = r.graph.pass(declared.len() - 1).expect("the graph's last pass");
    assert_eq!(last.outputs, [crate::pass_graph::Resource::Output], "the chain ends at the output: {declared:?}");
    if r.pass_timings_supported() {
        let total: f32 = stats.passes[..count].iter().map(|pass| pass.gpu_ms).sum();
        assert!(total > 0.0, "the adapter records timestamps, so the passes report time: {stats:?}");
    }
}

/// Disabling one post pass takes it out of the executed order and off the picture: the same frame with the vignette
/// effect turned off has bright corners instead of dark ones.
#[test]
fn disabling_a_post_pass_removes_it_and_its_effect() {
    use spark_core::render::Vignette;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    r.set_pass_timings(true);
    let mut world = World::default();
    world.scene.background = Color::WHITE;
    world.render.postfx.vignette = Some(Vignette { strength: 1.0, inner: 0.0, outer: 1.0, color: Color::BLACK });
    let before = r.screenshot(&world).expect("screenshot");
    let stats = r.last_stats();
    assert!(
        stats.passes[..stats.pass_count as usize].iter().any(|pass| pass.name == "fx:vignette"),
        "the vignette pass runs: {:?}",
        &stats.passes[..stats.pass_count as usize]
    );
    let dark_corner = before.pixel(0, 0)[0];
    assert!(dark_corner < 60, "the vignette darkens the corner: {dark_corner}");

    r.set_pass_enabled("fx:vignette", false);
    let after = r.screenshot(&world).expect("screenshot");
    let stats = r.last_stats();
    assert!(!stats.passes[..stats.pass_count as usize].iter().any(|pass| pass.name == "fx:vignette"), "the disabled pass is not executed");
    assert!(!r.graph.names().contains(&"fx:vignette"), "and it left the declaration");
    let bright_corner = after.pixel(0, 0)[0];
    assert!(bright_corner > 200, "the effect is gone from the image: corner {dark_corner} -> {bright_corner}");
}

/// Inserting a trivial copy pass after a declared pass changes the executed order at that position and leaves the
/// picture alone: the graph is data, so no render source file changes to add it.
#[test]
fn inserting_a_copy_pass_changes_the_executed_order() {
    use spark_core::render::Tonemap;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    r.set_pass_timings(true);
    let mut world = test_world();
    world.render.postfx.tonemap = Tonemap::Aces;
    // Exactness of a copy is what this checks: the final dither would turn half-float rounding in the extra pool image
    // into whole 8-bit steps on a few pixels, so it is off here (it has its own test below).
    world.render.postfx.dither = false;
    let plain = r.screenshot(&world).expect("screenshot");
    let declared_before = r.graph.names();

    r.insert_copy_after("fx:tonemap");
    let copied = r.screenshot(&world).expect("screenshot");
    let declared_after = r.graph.names();
    assert_eq!(declared_after.len(), declared_before.len() + 1, "{declared_before:?} -> {declared_after:?}");
    let at = declared_after.iter().position(|name| *name == "fx:tonemap").expect("the tonemap pass is declared");
    assert_eq!(declared_after[at + 1], "post:copy", "the copy runs at the declared position: {declared_after:?}");
    let stats = r.last_stats();
    let executed: Vec<&str> = stats.passes[..stats.pass_count as usize].iter().map(|pass| pass.name).collect();
    assert_eq!(executed, declared_after);
    assert_eq!(executed[at + 1], "post:copy");
    // A copy pass copies: the frame is the same picture, to the last channel.
    let error = mean_channel_error(&plain, &copied);
    assert!(error <= 1.0 / 255.0, "the inserted copy changed the picture: mean absolute channel error {error:.6}");
}

/// The final dither breaks a smooth gradient into noise one 8-bit step wide, and only when it is on.
#[test]
fn the_final_image_is_dithered_unless_turned_off() {
    use spark_core::render::Tonemap;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = test_world();
    world.render.postfx.tonemap = Tonemap::Aces;
    world.render.postfx.dither = false;
    let exact = r.screenshot(&world).expect("screenshot");
    world.render.postfx.dither = true;
    let dithered = r.screenshot(&world).expect("screenshot");
    let mut changed = 0;
    for y in 0..64 {
        for x in 0..64 {
            let (a, b) = (exact.pixel(x, y), dithered.pixel(x, y));
            let step = (0..3).map(|i| (i32::from(a[i]) - i32::from(b[i])).abs()).max().unwrap_or(0);
            assert!(step <= 1, "dither moves a channel by at most one step, got {step} at {x},{y}");
            changed += usize::from(step > 0);
        }
    }
    assert!(changed > 0, "the dither changed nothing");
}

/// A debug view shows the raw value: roughness 0.2 reads 51/255 even with ACES tonemapping on.
#[test]
fn debug_views_show_raw_values_through_the_post_chain() {
    use spark_core::render::{DebugView, Tonemap};
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut world = World::default();
    world.scene.background = Color::BLACK;
    let cube = world.add_mesh(MeshData::cube(2.0));
    world.spawn(cube, Material::pbr(Color::WHITE, 0.6, 0.2));
    world.scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    world.scene.camera.look_at(Vec3::ZERO);
    world.render.postfx.tonemap = Tonemap::Aces;
    world.render.debug_view = DebugView::Roughness;
    let rough = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!((rough[0] as i32 - 51).abs() <= 2, "roughness 0.2 should read 51, got {rough:?}");
    world.render.debug_view = DebugView::Metallic;
    let metal = r.screenshot(&world).expect("screenshot").pixel(32, 32);
    assert!((metal[0] as i32 - 153).abs() <= 2, "metallic 0.6 should read 153, got {metal:?}");
}

/// Auto exposure points the right way: a bright frame lowers the EV (the next frame is scaled down) and a dark one
/// raises it, and the multiplier the post pass applies follows the EV.
#[test]
fn auto_exposure_adapts_toward_middle_grey() {
    use spark_core::render::{AutoExposure, Tonemap};
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(32, 32) else { return };
    let mut world = World::default();
    world.render.postfx.tonemap = Tonemap::Aces;
    world.render.postfx.auto_exposure = Some(AutoExposure { speed_up: 50.0, speed_down: 50.0, ..AutoExposure::default() });
    for _ in 0..8 {
        world.scene.background = Color::WHITE;
        world.time.advance(1.0 / 60.0);
        r.screenshot(&world).expect("screenshot");
    }
    let bright = r.exposure.ev();
    let bright_average = r.exposure.average().expect("the meter landed");
    assert!(bright < -1.0, "a bright frame is scaled down: EV {bright}");
    assert!(r.exposure.multiplier() < 0.5, "2^EV follows the EV: {}", r.exposure.multiplier());
    for _ in 0..10 {
        world.scene.background = Color::BLACK;
        world.time.advance(1.0 / 60.0);
        r.screenshot(&world).expect("screenshot");
    }
    let dark = r.exposure.ev();
    let dark_average = r.exposure.average().expect("the meter landed");
    assert!(dark_average < bright_average, "the meter sees the darker frame: {dark_average} after {bright_average}");
    assert!(dark > bright + 2.0, "a dark frame is scaled up: EV {dark} after {bright}");
    assert!(r.exposure.multiplier() > 1.0);
}

/// A still settles the exposure before it is saved, so `spark screenshot` and a golden show the scene the way a player
/// sees it once eye adaptation finished, not the 0 EV of the first rendered frame.
#[test]
fn still_settles_auto_exposure() {
    use spark_core::render::{AutoExposure, Tonemap};
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(32, 32) else { return };
    let mut world = World::default();
    world.render.postfx.tonemap = Tonemap::Aces;
    world.scene.background = Color::rgb(0.2, 0.2, 0.2);
    world.render.postfx.auto_exposure = Some(AutoExposure::default());
    let dark = r.screenshot(&world).expect("screenshot");
    assert_eq!(r.exposure.ev(), 0.0, "the first frame is drawn at 0 EV");
    let settled = r.still(&world).expect("still");
    let settings = world.render.postfx.auto_exposure.as_ref().expect("settings");
    let expected = settings.target_ev(r.exposure.average().expect("the meter landed"));
    assert!((r.exposure.ev() - expected).abs() < 1e-3, "a still settles at the metered EV: {} vs {expected}", r.exposure.ev());
    assert!(r.exposure.ev() > 1.0, "a dim frame is lifted: EV {}", r.exposure.ev());
    let (before, after) = (dark.pixel(16, 16)[0], settled.pixel(16, 16)[0]);
    assert!(after > before + 40, "the saved still is brighter: {after} vs {before}");
}

/// Temporal upscaling at two thirds reconstructs to the output instead of stretching a smaller image: the frame is
/// close to native, and the 3D scene really is rendered smaller.
#[test]
fn taa_upscale_at_two_thirds_is_close_to_native() {
    use spark_core::render::Tonemap;
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(192, 108) else { return };
    let mut world = test_world();
    world.render.postfx.taa = true;
    world.render.postfx.tonemap = Tonemap::Aces;
    world.render.postfx.dither = false;
    world.render.scale = 1.0;
    for _ in 0..8 {
        world.time.advance(1.0 / 60.0);
        r.screenshot(&world).expect("screenshot");
    }
    let native = r.screenshot(&world).expect("screenshot");
    world.render.scale = 2.0 / 3.0;
    let mut upscaled = native.clone();
    for _ in 0..8 {
        world.time.advance(1.0 / 60.0);
        upscaled = r.screenshot(&world).expect("screenshot");
    }
    let scene = r.scene_target.as_ref().expect("scene target").size;
    assert_eq!(scene, (128, 72), "the 3D image is two thirds of the output");
    let error = mean_channel_error(&native, &upscaled);
    assert!(error < 6.0, "0.67 upscale differs from native by {error:.2} channel steps (0..255)");
}

/// Frame time at native and at 0.67 render scale, for the docs' quality / perf trade-off. Needs a real GPU and a
/// release build: `cargo test -p spark-render --release taa_upscale_bench -- --ignored --nocapture`.
///
/// Two scenes, because the trade-off is not one number. A *light* scene (one cube: the post chain is the frame) pays
/// the reconstruction and saves almost nothing. A *shading-bound* scene (a wall of lit boxes that fills the view)
/// saves the 3D fill, which is what render_scale is for.
#[test]
#[ignore = "benchmark: needs a real GPU and a release build"]
fn taa_upscale_bench() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(1280, 720) else { return };
    let measure = |r: &mut Renderer, world: &World| {
        for _ in 0..10 {
            r.draw_timed(world).expect("warmup");
        }
        let (mut cpu, mut gpu) = (0.0, 0.0);
        for _ in 0..60 {
            let (c, g) = r.draw_timed(world).expect("frame");
            cpu += c.as_secs_f64() * 1e3;
            gpu += g.as_secs_f64() * 1e3;
        }
        (cpu / 60.0, gpu / 60.0)
    };
    let bench = |r: &mut Renderer, name: &str, world: &mut World| {
        world.render.postfx.taa = true;
        world.render.postfx.tonemap = spark_core::render::Tonemap::Aces;
        world.render.scale = 1.0;
        let (cpu_native, gpu_native) = measure(r, world);
        world.render.scale = 2.0 / 3.0;
        let (cpu_scaled, gpu_scaled) = measure(r, world);
        println!(
            "taa 1280x720 {name}: native {cpu_native:.2} ms CPU + {gpu_native:.2} ms GPU; 0.67 {cpu_scaled:.2} ms CPU + \
             {gpu_scaled:.2} ms GPU"
        );
    };
    bench(&mut r, "light scene (one cube)", &mut test_world());
    // A wall of lit boxes covers the frame: this is the fill render_scale actually saves.
    let mut heavy = test_world();
    heavy.scene.sun.intensity = 3.0;
    let cube = heavy.add_mesh(MeshData::cube(2.0));
    let material = Material::pbr(Color::rgb(0.7, 0.66, 0.6), 0.2, 0.5);
    for row in 0..8 {
        for col in 0..16 {
            let id = heavy.spawn(cube, material);
            let o = &mut heavy.scene[id];
            o.transform.position = Vec3::new((col as f32 - 7.5) * 1.1, (row as f32 - 3.5) * 0.9, -2.0 - row as f32 * 0.1);
        }
    }
    bench(&mut r, "shading-bound (128 lit boxes)", &mut heavy);
}

/// A sky that keeps changing (an atmosphere following the sun) is prefiltered at the cheaper live size, and once it
/// has been still for a while it is redone at full size.
#[test]
fn a_changing_sky_is_prefiltered_small_then_at_full_size_once_still() {
    use crate::ibl::{IBL_LIVE_SPECULAR_SIZE, IBL_SPECULAR_SIZE};
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(32, 32) else { return };
    let mut world = World::default();
    world.scene.sky = Some(spark_core::Sky::gradient(Color::BLUE, Color::BLACK).with_lighting(1.0));
    world.time.frame = 1;
    r.screenshot(&world).expect("screenshot");
    assert_eq!(r.ibl.specular_size, IBL_SPECULAR_SIZE, "the first sky gets full quality");
    world.scene.sky = Some(spark_core::Sky::gradient(Color::RED, Color::BLACK).with_lighting(1.0));
    world.time.frame = 20;
    r.screenshot(&world).expect("screenshot");
    assert_eq!(r.ibl.specular_size, IBL_LIVE_SPECULAR_SIZE, "a sky changing again soon is live");
    world.time.frame = 400;
    r.screenshot(&world).expect("screenshot");
    assert_eq!(r.ibl.specular_size, IBL_SPECULAR_SIZE, "a still sky is redone at full size");
}

/// A thin slab with its light behind it glows through with subsurface scattering; the same PBR material without it
/// stays black. This is the whole point of the feature (leaves, wax, skin), and it only shows on the GPU.
#[test]
fn a_back_lit_slab_scatters_light_through() {
    let _gpu = gpu_guard();
    let Some(mut r) = gpu_renderer(64, 64) else { return };
    let mut shot = |material: Material| {
        let mut world = World::default();
        world.scene.background = Color::BLACK;
        world.scene.ambient = Color::BLACK;
        // The sun sits behind the slab (light travels towards +z, the camera is at +z): only light that crosses the
        // material and leaves on the camera side can reach the eye.
        world.scene.sun.direction = Vec3::new(0.0, 0.0, 1.0);
        world.scene.sun.color = Color::WHITE;
        world.scene.sun.intensity = 4.0;
        world.scene.camera.position = Vec3::new(0.0, 0.0, 3.0);
        world.scene.camera.look_at(Vec3::ZERO);
        let mesh = world.add_mesh(MeshData::plane(4.0, 4.0));
        let id = world.spawn(mesh, material.with_double_sided(true));
        // The plane lies in XZ; stand it up with its normal towards the camera.
        world.scene[id].transform.rotation = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        r.screenshot(&world).expect("screenshot")
    };
    let plain = shot(Material::pbr(Color::WHITE, 0.0, 0.8)).pixel(32, 32);
    let scattered =
        shot(Material::pbr(Color::WHITE, 0.0, 0.8).with_subsurface(1.0, Color::rgb(0.0, 1.0, 0.0), 0.1).with_subsurface_thickness(0.01))
            .pixel(32, 32);
    assert!(plain[1] < 12, "a back-lit PBR slab without scattering stays dark: {plain:?}");
    assert!(scattered[1] > plain[1] + 40, "the light comes through the slab, tinted green: {scattered:?}");
    assert!(scattered[1] > scattered[0] + 40, "the scatter colour wins over the base colour: {scattered:?}");
}
