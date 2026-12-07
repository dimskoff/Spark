//! Uploads `Assets` (meshes, textures, cubemaps) to the GPU and keeps them in sync.

use std::collections::HashMap;

use spark_core::texture_import::{self, TextureMips};
use spark_core::{Assets, Color, CubemapId, ImageData, MeshId, TextureId};
use wgpu::util::DeviceExt;

use crate::consts::*;
use crate::gpu_util::*;
use crate::renderer::*;
use crate::resources::*;

impl Renderer {
    /// GPU payload bytes currently owned for game meshes and textures, including mip levels.
    /// Render targets, pipeline state and device allocator overhead are tracked separately.
    pub fn asset_memory_bytes(&self) -> (u64, u64) {
        let meshes = self.meshes.iter().flatten().map(|mesh| mesh.vertices.size() + mesh.indices.size()).sum();
        let textures = self
            .textures
            .iter()
            .map(|texture| &texture.texture)
            .chain(self.cubemaps.iter().map(|cube| cube.view.texture()))
            .chain(self.data_textures.values().map(wgpu::TextureView::texture))
            .map(texture_payload)
            .sum();
        (meshes, textures)
    }

    /// Uploads meshes/textures added to `assets` since the last frame.
    pub(crate) fn sync_assets(&mut self, assets: &Assets) {
        // After a reload the ids are new, but what was loaded from unchanged files is the same data: its GPU copy stays.
        let (mut old_meshes, mut old_textures, mut old_cubemaps) = (HashMap::new(), HashMap::new(), HashMap::new());
        if assets.generation() != self.assets_generation {
            old_meshes = self.mesh_uids.drain(..).zip(self.meshes.drain(..)).collect();
            old_textures = self.texture_uids.drain(..).zip(self.textures.drain(..)).collect();
            old_cubemaps = self.cubemap_uids.drain(..).zip(self.cubemaps.drain(..)).collect();
            // The shader bindings and the sky refer to the old numbers.
            self.frame_group_key = (None, None, None, 0);
            self.frame_group_stale = true;
            self.normal_mapped_groups.clear();
            self.shaders.clear();
            self.assets_generation = assets.generation();
        }
        while self.meshes.len() < assets.mesh_count() {
            // loop condition guarantees mesh id < assets.mesh_count().
            let id = MeshId(self.meshes.len() as u32);
            let data = assets.mesh(id).expect("mesh id in range");
            let uid = assets.mesh_uid(id);
            self.mesh_uids.push(uid);
            if let Some(gpu) = old_meshes.remove(&uid) {
                self.meshes.push(gpu);
                continue;
            }
            self.uploads += 1;
            let gpu = upload_mesh(&self.device, data, assets.mesh_version(MeshId(self.meshes.len() as u32)));
            self.meshes.push(gpu);
        }
        // Meshes edited in place (skinned models, procedural edits): rewrite their buffers, or make new ones when the
        // size changed or the mesh was empty at upload.
        if assets.mesh_edits() != self.mesh_edits {
            self.mesh_edits = assets.mesh_edits();
            for (i, slot) in self.meshes.iter_mut().enumerate() {
                let id = MeshId(i as u32);
                let version = assets.mesh_version(id);
                if slot.as_ref().is_some_and(|g| g.version == version) {
                    continue;
                }
                let Some(data) = assets.mesh(id).filter(|d| !d.vertices.is_empty() && !d.indices.is_empty()) else {
                    *slot = None; // freed or emptied
                    continue;
                };
                match slot {
                    Some(gpu) if gpu.vertex_count == data.vertices.len() && gpu.index_count as usize == data.indices.len() => {
                        gpu.version = version;
                        self.queue.write_buffer(&gpu.vertices, 0, bytemuck::cast_slice(&data.vertices));
                        self.queue.write_buffer(&gpu.indices, 0, bytemuck::cast_slice(&data.indices));
                    }
                    _ => *slot = upload_mesh(&self.device, data, version),
                }
            }
        }
        let max = self.device.limits().max_texture_dimension_2d;
        while self.textures.len() < assets.texture_count() {
            // loop condition guarantees texture id < assets.texture_count().
            let id = TextureId(self.textures.len() as u32);
            let image = assets.texture(id).expect("texture id in range");
            let uid = assets.texture_uid(id);
            self.texture_uids.push(uid);
            if let Some(gpu) = old_textures.remove(&uid) {
                self.textures.push(gpu);
                continue;
            }
            let gpu = self.upload_image(image, assets.texture_mips(id));
            self.textures.push(gpu);
        }
        if assets.texture_edits() != self.texture_edits {
            self.texture_edits = assets.texture_edits();
            self.replace_textures(assets);
        }
        if !old_textures.is_empty() {
            let alive: std::collections::HashSet<u64> = self.texture_uids.iter().copied().collect();
            self.data_textures.retain(|(uid, _), _| alive.contains(uid));
        }
        while self.cubemaps.len() < assets.cubemap_count() {
            // loop condition guarantees cubemap id < assets.cubemap_count().
            let id = CubemapId(self.cubemaps.len() as u32);
            let faces = assets.cubemap(id).expect("cubemap id in range");
            let uid = assets.cubemap_uid(id);
            self.cubemap_uids.push(uid);
            if let Some(gpu) = old_cubemaps.remove(&uid) {
                self.cubemaps.push(gpu);
                continue;
            }
            self.uploads += 1;
            let invalid = faces.iter().find_map(|f| f.validate().err());
            let gpu = if invalid.is_some() || faces[0].width > max {
                match &invalid {
                    Some(e) => log::error!("cubemap is invalid ({e}); using white"),
                    None => log::error!("cubemap faces {0}x{0} are too big (max {1}); using white", faces[0].width, max),
                }
                upload_cube(&self.device, &self.queue, &self.mip_gen, &std::array::from_fn(|_| ImageData::solid(Color::WHITE)))
            } else {
                upload_cube(&self.device, &self.queue, &self.mip_gen, faces)
            };
            self.cubemaps.push(gpu);
        }
    }
}

fn texture_payload(texture: &wgpu::Texture) -> u64 {
    let format = texture.format();
    let (bw, bh) = format.block_dimensions();
    let bytes = u64::from(format.block_copy_size(None).unwrap_or(0));
    let layers = u64::from(texture.depth_or_array_layers());
    (0..texture.mip_level_count())
        .map(|level| {
            let w = (texture.width() >> level).max(1).div_ceil(bw);
            let h = (texture.height() >> level).max(1).div_ceil(bh);
            u64::from(w) * u64::from(h) * bytes * layers
        })
        .sum()
}

impl Renderer {
    fn upload_image(&mut self, image: &ImageData, imported: Option<&TextureMips>) -> GpuTexture {
        self.uploads += 1;
        let max = self.device.limits().max_texture_dimension_2d;
        let invalid = image.validate().err();
        if invalid.is_some() || image.width == 0 || image.height == 0 || image.width > max || image.height > max {
            match &invalid {
                Some(e) => log::error!("texture is invalid ({e}); using magenta"),
                None => log::error!("texture {}x{} is not supported (max {max}x{max}); using magenta", image.width, image.height),
            }
            let magenta = ImageData::solid(Color::hex(0xff00ff));
            upload_texture(
                &self.device,
                &self.queue,
                &self.texture_layout,
                &self.texture_samplers,
                &self.flat_normal,
                &magenta,
                COLOR_FORMAT,
                None,
            )
        } else if let Some(mips) = imported {
            let compressed = !mips.bc3.is_empty() && self.device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
            let rgba;
            let (format, bytes) = if compressed {
                (wgpu::TextureFormat::Bc3RgbaUnormSrgb, mips.bc3.as_slice())
            } else {
                rgba = [&image.pixels[..], &mips.rgba_tail[..]].concat();
                (COLOR_FORMAT, rgba.as_slice())
            };
            let texture = self.device.create_texture_with_data(
                &self.queue,
                &wgpu::TextureDescriptor {
                    label: Some("spark imported texture"),
                    size: extent((image.width, image.height)),
                    mip_level_count: texture_import::levels(image.width, image.height).count() as u32,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                bytes,
            );
            bind_texture(&self.device, &self.texture_layout, &self.texture_samplers, &self.flat_normal, texture)
        } else {
            upload_texture(
                &self.device,
                &self.queue,
                &self.texture_layout,
                &self.texture_samplers,
                &self.flat_normal,
                image,
                COLOR_FORMAT,
                Some(&self.mip_gen),
            )
        }
    }

    /// Textures that were freed: their GPU copy goes, with everything that holds on to it.
    fn replace_textures(&mut self, assets: &Assets) {
        for i in 0..self.textures.len() {
            let id = TextureId(i as u32);
            let uid = assets.texture_uid(id);
            if self.texture_uids[i] == uid {
                continue;
            }
            let Some(image) = assets.texture(id) else { continue };
            let gpu = self.upload_image(image, assets.texture_mips(id));
            self.textures[i] = gpu;
            let old = std::mem::replace(&mut self.texture_uids[i], uid);
            self.data_textures.retain(|(u, _), _| *u != old);
            self.normal_mapped_groups.clear();
            for s in self.shaders.iter_mut().filter(|s| s.textures.contains(&Some(id))) {
                // Bound again by `sync_shaders`.
                s.textures = [Some(TextureId(u32::MAX)); 2];
            }
        }
    }
}

impl Renderer {
    /// The linear copy of a texture that a material uses as data. Nothing for a texture that cannot be used.
    pub(crate) fn ensure_data_texture(&mut self, assets: &Assets, texture: Option<usize>, role: MapRole) {
        let Some(t) = texture else { return };
        let key = (self.texture_uids[t], role);
        if self.data_textures.contains_key(&key) {
            return;
        }
        let max = self.device.limits().max_texture_dimension_2d;
        let Some(image) = assets.texture(TextureId(t as u32)).filter(|i| i.validate().is_ok() && i.width > 0 && i.height > 0) else {
            return;
        };
        if image.width > max || image.height > max {
            return;
        }
        self.uploads += 1;
        let mode = match role {
            MapRole::Normal => crate::mips::MipMode::Normal,
            MapRole::Data => crate::mips::MipMode::Data,
        };
        let texture = crate::mips::texture_with_mips(
            &self.device,
            &self.queue,
            &self.mip_gen,
            "spark data texture",
            (image.width, image.height, 1),
            DATA_FORMAT,
            mode,
            &image.pixels,
        );
        self.data_textures.insert(key, texture.create_view(&Default::default()));
    }
}

/// Full mip chain of a data texture on the CPU: plain averages, normals as vectors. The reference the GPU chains are
/// tested against.
#[cfg(test)]
pub(crate) fn data_mips(image: &ImageData, role: MapRole) -> (u32, Vec<u8>) {
    let (mut w, mut h) = (image.width as usize, image.height as usize);
    let levels = 32 - (w.max(h) as u32).leading_zeros();
    let mut out = image.pixels.clone();
    let mut cur: Vec<f32> = image.pixels.iter().map(|b| f32::from(*b) / 255.0).collect();
    for _ in 1..levels {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = vec![0.0f32; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                let mut acc = [0.0f32; 4];
                for (sx, sy) in [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)] {
                    let p = &cur[(sy.min(h - 1) * w + sx.min(w - 1)) * 4..][..4];
                    for c in 0..4 {
                        acc[c] += p[c] * 0.25;
                    }
                }
                if role == MapRole::Normal {
                    let n = spark_core::Vec3::new(acc[0], acc[1], acc[2]) * 2.0 - 1.0;
                    let n = n.normalize_or(spark_core::Vec3::Z) * 0.5 + 0.5;
                    acc[..3].copy_from_slice(&n.to_array());
                }
                next[(y * nw + x) * 4..][..4].copy_from_slice(&acc);
            }
        }
        out.extend(next.iter().map(|v| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8));
        cur = next;
        (w, h) = (nw, nh);
    }
    (levels, out)
}

/// Uploads six square faces (+X, -X, +Y, -Y, +Z, -Z) with a full mip chain each.
pub(crate) fn upload_cube(device: &wgpu::Device, queue: &wgpu::Queue, mip_gen: &crate::mips::MipGen, faces: &[ImageData; 6]) -> GpuCube {
    let size = faces[0].width;
    let data: Vec<u8> = faces.iter().flat_map(|f| f.pixels.iter().copied()).collect();
    let texture = crate::mips::texture_with_mips(
        device,
        queue,
        mip_gen,
        "spark sky cubemap",
        (size, size, 6),
        COLOR_FORMAT,
        crate::mips::MipMode::Color,
        &data,
    );
    let mips = texture.mip_level_count();
    let view =
        texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::Cube), ..Default::default() });
    GpuCube { view, mips }
}

#[allow(clippy::too_many_arguments)] // too many arguments mirror the GPU API: each is a distinct wgpu resource; bundling them into a one-use struct would only move the list
pub(crate) fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    samplers: &[wgpu::Sampler; 4],
    flat: &crate::resources::FlatMaps,
    image: &ImageData,
    format: wgpu::TextureFormat,
    mips: Option<&crate::mips::MipGen>,
) -> GpuTexture {
    let texture = match mips {
        // A full chain is drawn on the GPU (colors only: `format` is the sRGB color format then).
        Some(mip_gen) => crate::mips::texture_with_mips(
            device,
            queue,
            mip_gen,
            "spark texture",
            (image.width, image.height, 1),
            format,
            crate::mips::MipMode::Color,
            &image.pixels,
        ),
        None => device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("spark texture"),
                size: extent((image.width, image.height)),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &image.pixels,
        ),
    };
    bind_texture(device, layout, samplers, flat, texture)
}

fn bind_texture(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    samplers: &[wgpu::Sampler; 4],
    flat: &crate::resources::FlatMaps,
    texture: wgpu::Texture,
) -> GpuTexture {
    let view = texture.create_view(&Default::default());
    let bind_group = |sampler: &wgpu::Sampler| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("spark texture"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&flat.normal) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&flat.orm) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&flat.white) },
            ],
        })
    };
    GpuTexture {
        nearest: bind_group(&samplers[0]),
        linear: bind_group(&samplers[1]),
        nearest_clamp: bind_group(&samplers[2]),
        linear_clamp: bind_group(&samplers[3]),
        texture,
        view,
    }
}

/// Full mip chain on the CPU (box filter in linear space, sRGB RGBA8): the reference the GPU chains are tested against.
///
/// Each level is made from the 8-bit level above it, on all cores: no float copy of the image (an 8192x8192 texture used
/// to take a gigabyte of floats and seconds of one core).
#[cfg(test)]
pub(crate) fn build_mips(image: &ImageData) -> (u32, std::borrow::Cow<'_, [u8]>) {
    let (mut w, mut h) = (image.width as usize, image.height as usize);
    let levels = 32 - (w.max(h) as u32).leading_zeros();
    if levels <= 1 {
        return (1, std::borrow::Cow::Borrowed(&image.pixels[..]));
    }
    let to_lin: [f32; 256] = std::array::from_fn(|i| (i as f32 / 255.0).powf(2.2));
    let mut total = 0;
    let (mut tw, mut th) = (w, h);
    for _ in 0..levels {
        total += tw * th * 4;
        (tw, th) = ((tw / 2).max(1), (th / 2).max(1));
    }
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&image.pixels);
    let mut start = 0;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(16);
    for _ in 1..levels {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let next = out.len();
        out.resize(next + nw * nh * 4, 0);
        let (done, dst) = out.split_at_mut(next);
        let src = &done[start..start + w * h * 4];
        let rows = nh.div_ceil(threads).max(1);
        let lin = &to_lin;
        std::thread::scope(|scope| {
            for (n, chunk) in dst.chunks_mut(rows * nw * 4).enumerate() {
                let mut work = move || downsample_rows(src, (w, h), chunk, nw, n * rows, lin);
                // Small levels are not worth a thread.
                if nw * nh < 64 * 64 {
                    work();
                } else {
                    scope.spawn(work);
                }
            }
        });
        start = next;
        (w, h) = (nw, nh);
    }
    (levels, std::borrow::Cow::Owned(out))
}

#[cfg(test)]
/// Rows `first..` of the level below `src` (`w` x `h`, RGBA8 sRGB) into `dst` (whole rows of `nw` pixels).
fn downsample_rows(src: &[u8], (w, h): (usize, usize), dst: &mut [u8], nw: usize, first: usize, to_lin: &[f32; 256]) {
    let enc = |v: f32| (v.max(0.0).powf(1.0 / 2.2) * 255.0 + 0.5).min(255.0) as u8;
    for (r, row) in dst.chunks_mut(nw * 4).enumerate() {
        let y = first + r;
        for x in 0..nw {
            let mut acc = [0.0f32; 4];
            let mut wsum = 0.0;
            for (sx, sy) in [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)] {
                let (sx, sy) = (sx.min(w - 1), sy.min(h - 1));
                let p = &src[(sy * w + sx) * 4..][..4];
                // alpha-weighted color so transparent texels don't bleed dark fringes
                let a = (p[3] as f32 / 255.0).max(1e-4);
                for c in 0..3 {
                    acc[c] += to_lin[p[c] as usize] * a;
                }
                acc[3] += p[3] as f32 / 255.0;
                wsum += a;
            }
            let o = &mut row[x * 4..][..4];
            for c in 0..3 {
                o[c] = enc(acc[c] / wsum);
            }
            o[3] = (acc[3] / 4.0 * 255.0 + 0.5).min(255.0) as u8;
        }
    }
}

/// GPU buffers of a mesh; `None` for an empty one.
fn upload_mesh(device: &wgpu::Device, data: &spark_core::mesh::MeshData, version: u64) -> Option<GpuMesh> {
    (!data.vertices.is_empty() && !data.indices.is_empty()).then(|| GpuMesh {
        vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("spark vertices"),
            contents: bytemuck::cast_slice(&data.vertices),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE,
        }),
        indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("spark indices"),
            contents: bytemuck::cast_slice(&data.indices),
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        }),
        index_count: data.indices.len() as u32,
        vertex_count: data.vertices.len(),
        version,
    })
}

#[cfg(test)]
mod mip_tests {
    use super::*;

    /// Full mip chain on the CPU (box filter in linear space, sRGB RGBA8): the reference the GPU chains are tested against.
    fn reference_mips(image: &ImageData) -> (u32, std::borrow::Cow<'_, [u8]>) {
        let (mut w, mut h) = (image.width as usize, image.height as usize);
        let levels = 32 - (w.max(h) as u32).leading_zeros();
        if levels <= 1 {
            return (1, std::borrow::Cow::Borrowed(&image.pixels[..]));
        }
        let to_lin: Vec<f32> = (0..256).map(|i| (i as f32 / 255.0).powf(2.2)).collect();
        let mut out = image.pixels.clone();
        let mut cur: Vec<f32> = image
            .pixels
            .chunks(4)
            .flat_map(|p| [to_lin[p[0] as usize], to_lin[p[1] as usize], to_lin[p[2] as usize], p[3] as f32 / 255.0])
            .collect();
        for _ in 1..levels {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let mut next = vec![0.0f32; nw * nh * 4];
            for y in 0..nh {
                for x in 0..nw {
                    let mut acc = [0.0f32; 4];
                    let mut wsum = 0.0;
                    for (sx, sy) in [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)] {
                        let (sx, sy) = (sx.min(w - 1), sy.min(h - 1));
                        let p = &cur[(sy * w + sx) * 4..][..4];
                        // alpha-weighted color so transparent texels don't bleed dark fringes
                        let a = p[3].max(1e-4);
                        for c in 0..3 {
                            acc[c] += p[c] * a;
                        }
                        acc[3] += p[3];
                        wsum += a;
                    }
                    let o = &mut next[(y * nw + x) * 4..][..4];
                    for c in 0..3 {
                        o[c] = acc[c] / wsum;
                    }
                    o[3] = acc[3] / 4.0;
                }
            }
            out.extend(next.chunks(4).flat_map(|p| {
                let e = |v: f32| (v.max(0.0).powf(1.0 / 2.2) * 255.0 + 0.5).min(255.0) as u8;
                [e(p[0]), e(p[1]), e(p[2]), (p[3] * 255.0 + 0.5).min(255.0) as u8]
            }));
            cur = next;
            (w, h) = (nw, nh);
        }
        (levels, std::borrow::Cow::Owned(out))
    }

    #[test]
    fn mips_from_8_bit_levels_match_the_float_chain() {
        // A noisy, partly transparent 300x200 image (odd sizes on the way down).
        let (w, h) = (300u32, 200u32);
        let mut seed = 12345u32;
        let pixels: Vec<u8> = (0..w * h * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        let image = ImageData { width: w, height: h, pixels };
        let (la, a) = build_mips(&image);
        let (lb, b) = reference_mips(&image);
        assert_eq!((la, a.len()), (lb, b.len()));
        let worst = a.iter().zip(b.iter()).map(|(x, y)| (*x as i32 - *y as i32).abs()).max().unwrap();
        assert!(worst <= 3, "a level differs by {worst}");
    }
}
