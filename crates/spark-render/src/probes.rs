//! Reflection probes on the GPU (see `spark_core::reflection_probe`).
//!
//! Every probe owns six consecutive layers of one `texture_cube_array` (group 0, binding 19) and one record of a fixed
//! uniform buffer (binding 18), so adding or removing a probe never rebuilds the frame bind group. The renderer
//! captures the scene from the probe's centre as six cube faces into a shared scratch cube array, reads them back,
//! prefilters them on the CPU with the sky prefilter (`ibl::specular`) and uploads the result into the probe's layers.
//!
//! Captures are synchronous and at most one staging readback is in flight per probe: a probe is a scene snapshot, not a
//! per-frame effect, and pretending otherwise would make the frame's cost depend on how many probes a game keeps.

use bytemuck::{Pod, Zeroable};
use spark_core::reflection_probe::{MAX_PROBE_RESOLUTION, MAX_REFLECTION_PROBES, ProbeUpdate, ReflectionProbe};
use spark_core::{Mat4, Vec3, World};

use crate::consts::*;
use crate::ibl::*;

/// Group 0 binding of the probe records.
pub(crate) const PROBE_BUFFER_BINDING: u32 = 18;
/// Group 0 binding of the prefiltered probe cubes.
pub(crate) const PROBE_CUBE_BINDING: u32 = 19;
/// Side of a stored probe cubemap (pixels). A reflection seen in a surface is filtered by the surface's roughness,
/// and the mip chain hides the rest: a sharper cube would cost memory without showing.
pub(crate) const PROBE_SIZE: u32 = 32;
/// One mip per roughness level of a [`PROBE_SIZE`] cube down to 1x1.
pub(crate) const PROBE_MIPS: u32 = 6;
/// Six cube faces per probe slot.
pub(crate) const PROBE_LAYERS: u32 = MAX_REFLECTION_PROBES as u32 * 6;
/// Mips of the capture target: [`MAX_PROBE_RESOLUTION`] halving down to the smallest accepted capture side.
pub(crate) const CAPTURE_MIPS: u32 = 4;
/// Near plane of a probe capture (m). The probe has no camera geometry in front of it.
pub(crate) const CAPTURE_NEAR: f32 = 0.05;
/// Far plane of a probe capture (m): a level or a skybox farther than this is outside every practical probe box.
pub(crate) const CAPTURE_FAR: f32 = 100.0;

/// Matches `struct ReflectionProbeRecord` in `sky.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct ProbeRecord {
    /// xyz = box centre (m), w = slot in the cube array (layer = slot * 6 + face).
    position: [f32; 4],
    /// xyz = box half extents (m), w = blend (0 = the probe does not apply).
    extents: [f32; 4],
}

pub(crate) const BUFFER_SIZE: u64 = (MAX_REFLECTION_PROBES * std::mem::size_of::<ProbeRecord>()) as u64;

/// Which probe the cube layers of a slot currently belong to. `(id, revision)` and not just the revision: a new probe
/// reusing an evicted slot starts at revision 1 again, and must not inherit the old cube.
type Captured = Option<(u64, u64)>;

pub(crate) struct Probes {
    pub(crate) buffer: wgpu::Buffer,
    cube: wgpu::Texture,
    /// `CubeArray` view of `cube` bound to the surface and skybox shaders.
    pub(crate) view: wgpu::TextureView,
    capture: Capture,
    captured: [Captured; MAX_REFLECTION_PROBES],
    /// `ReflectionProbes::version` already uploaded to `buffer`.
    uploaded: Option<u64>,
    /// Record slots the shader loops over: 0 when the world has no probe, all of them otherwise (an empty slot has
    /// blend 0, so a hole left by a removal reads as "not there" instead of the removed probe).
    pub(crate) count: u32,
}

/// Shared scratch target of every capture: six faces, mips down to the smallest accepted resolution, and a depth
/// target per mip. One probe is rendered at a time, so one target serves all of them.
pub(crate) struct Capture {
    pub(crate) texture: wgpu::Texture,
    /// `[mip][face]`: a render pass attachment is one 2D slice, never the whole array.
    pub(crate) color: [[wgpu::TextureView; 6]; CAPTURE_MIPS as usize],
    pub(crate) depth: [wgpu::TextureView; CAPTURE_MIPS as usize],
}

impl Probes {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat, scene_format: wgpu::TextureFormat) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("spark reflection probes"),
            size: BUFFER_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cube = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("spark reflection probe cubes"),
            size: wgpu::Extent3d { width: PROBE_SIZE, height: PROBE_SIZE, depth_or_array_layers: PROBE_LAYERS },
            mip_level_count: PROBE_MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view =
            cube.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::CubeArray), ..Default::default() });
        Self {
            buffer,
            cube,
            view,
            capture: Capture::new(device, scene_format),
            captured: [None; MAX_REFLECTION_PROBES],
            uploaded: None,
            count: 0,
        }
    }

    /// The capture scratch target, for the passes the renderer records into it.
    pub(crate) fn capture(&self) -> &Capture {
        &self.capture
    }

    pub(crate) fn cube(&self) -> &wgpu::Texture {
        &self.cube
    }

    /// Uploads the probe records when the world's collection changed. `self.count` is what the shader loops over.
    pub(crate) fn sync(&mut self, queue: &wgpu::Queue, world: &World) {
        let probes = &world.reflection_probes;
        self.count = if probes.is_empty() { 0 } else { MAX_REFLECTION_PROBES as u32 };
        if self.uploaded == Some(probes.version()) {
            return;
        }
        self.uploaded = Some(probes.version());
        let mut records = [ProbeRecord::zeroed(); MAX_REFLECTION_PROBES];
        for (slot, _id, _revision, probe) in probes.entries() {
            if let Some(record) = records.get_mut(slot) {
                let half = probe.half_extents();
                *record = ProbeRecord {
                    position: [probe.position.x, probe.position.y, probe.position.z, slot as f32],
                    extents: [half.x, half.y, half.z, probe.blend.clamp(0.0, 1.0)],
                };
            }
        }
        queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&records));
    }

    /// Probes whose cube is stale this frame: `Always` ones every frame, `Once` / `Manual` ones when their revision
    /// changed since the last capture (a new probe, `update()`, or a field setter).
    pub(crate) fn due(&self, world: &World) -> Vec<(usize, u64, u64, ReflectionProbe)> {
        world
            .reflection_probes
            .entries()
            .filter_map(|(slot, id, revision, probe)| {
                let fresh = self.captured.get(slot).copied().flatten() != Some((id, revision));
                (probe.update == ProbeUpdate::Always || fresh).then_some((slot, id, revision, *probe))
            })
            .collect()
    }

    /// Remembers that a slot's cube now holds `revision` of probe `id`.
    pub(crate) fn mark_captured(&mut self, slot: usize, id: u64, revision: u64) {
        if let Some(entry) = self.captured.get_mut(slot) {
            *entry = Some((id, revision));
        }
    }
}

impl Capture {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let size = wgpu::Extent3d { width: MAX_PROBE_RESOLUTION, height: MAX_PROBE_RESOLUTION, depth_or_array_layers: 6 };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("spark reflection probe capture"),
            size,
            mip_level_count: CAPTURE_MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("spark reflection probe capture depth"),
            size: wgpu::Extent3d { width: MAX_PROBE_RESOLUTION, height: MAX_PROBE_RESOLUTION, depth_or_array_layers: 1 },
            mip_level_count: CAPTURE_MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let color = std::array::from_fn(|mip| {
            std::array::from_fn(|face| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: mip as u32,
                    mip_level_count: Some(1),
                    base_array_layer: face as u32,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
        });
        let depth = std::array::from_fn(|mip| {
            depth.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_mip_level: mip as u32,
                mip_level_count: Some(1),
                ..Default::default()
            })
        });
        Self { texture, color, depth }
    }
}

/// View and projection of one face of a probe capture (+X, -X, +Y, -Y, +Z, -Z), 90 degree square, reversed depth.
pub(crate) fn capture_view_proj(position: Vec3, face: usize) -> (Mat4, Mat4) {
    const FACES: [(Vec3, Vec3); 6] = [
        (Vec3::X, Vec3::NEG_Y),
        (Vec3::NEG_X, Vec3::NEG_Y),
        (Vec3::Y, Vec3::Z),
        (Vec3::NEG_Y, Vec3::NEG_Z),
        (Vec3::Z, Vec3::NEG_Y),
        (Vec3::NEG_Z, Vec3::NEG_Y),
    ];
    let (dir, up) = FACES[face.min(FACES.len() - 1)];
    // The scene pipeline compares depth with `Greater` against a 0.0 clear, so the capture must use the same
    // reversed projection the render camera does; a standard 0..1 projection would keep the farthest surface.
    let camera = spark_core::Camera { fov: 90.0, near: CAPTURE_NEAR, far: CAPTURE_FAR, ..Default::default() };
    let proj = camera.render_projection(1.0);
    (spark_core::glam::camera::rh::view::look_to_mat4(position, dir, up), proj)
}

/// Turns the six read-back faces of a capture (linear colour, `size * size` each, rows `padded` bytes apart) into the
/// faces [`crate::ibl::CubeSource::from_linear`] and the prefilter expect.
pub(crate) fn decode_faces(data: &[u8], size: u32, padded: u32, format: wgpu::TextureFormat) -> Option<Vec<Vec<[f32; 3]>>> {
    let bytes = crate::ibl::bytes_per_texel(format);
    let mut faces = Vec::with_capacity(6);
    for face in 0..6 {
        let mut texels = Vec::with_capacity((size * size) as usize);
        for y in 0..size {
            let row = (face * size + y) * padded;
            for x in 0..size {
                let start = row + x * bytes;
                let texel = data.get(start as usize..(start + bytes) as usize)?;
                let color = match format {
                    wgpu::TextureFormat::Rgba16Float => [
                        half_to_f32(u16::from_le_bytes([texel[0], texel[1]])),
                        half_to_f32(u16::from_le_bytes([texel[2], texel[3]])),
                        half_to_f32(u16::from_le_bytes([texel[4], texel[5]])),
                    ],
                    wgpu::TextureFormat::Rgba8UnormSrgb => {
                        [srgb8_to_linear(texel[0]), srgb8_to_linear(texel[1]), srgb8_to_linear(texel[2])]
                    }
                    // The scene format is one of the two above; anything else is read as linear 8-bit.
                    _ => [f32::from(texel[0]) / 255.0, f32::from(texel[1]) / 255.0, f32::from(texel[2]) / 255.0],
                };
                texels.push(color);
            }
        }
        faces.push(texels);
    }
    Some(faces)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_records_fit_one_uniform_binding() {
        assert_eq!(std::mem::size_of::<ProbeRecord>(), 32);
        assert_eq!(BUFFER_SIZE, 256);
        const { assert!(BUFFER_SIZE <= 16 * 1024, "every GPU grants a 16 KiB uniform binding") };
    }

    #[test]
    fn a_capture_reads_back_every_face_row() {
        // 2x2 sRGB faces, rows padded to 8 bytes: the decoder must skip the padding, not the texels.
        let size = 2;
        let padded = 8;
        let mut data = vec![0u8; (6 * size * padded) as usize];
        for face in 0..6u32 {
            for y in 0..size {
                for x in 0..size {
                    let i = (face * size + y) * padded + x * 4;
                    data[i as usize] = (face * 4 + y * 2 + x) as u8;
                }
            }
        }
        let faces = decode_faces(&data, size, padded, wgpu::TextureFormat::Rgba8UnormSrgb).expect("six faces");
        assert_eq!(faces.len(), 6);
        for (face, texels) in faces.iter().enumerate() {
            assert_eq!(texels.len(), 4);
            // srgb8_to_linear(0) = 0 and the sequence is strictly increasing, so the order tells the faces apart.
            assert!(texels[0][0] < texels[3][0], "face {face} kept its rows");
        }
    }
}
