//! The 2D canvas: vertex upload, pipelines and layer drawing.

use spark_core::{Batch, Canvas, CanvasTexture, Layer, Vertex2D, World};

use crate::assets::*;
use crate::consts::*;
use crate::gpu_util::*;
use crate::renderer::*;

/// Vertices in one 2D quad: two triangles. `canvas_quads` in [`FrameStats`](crate::FrameStats) is the canvas vertex
/// count divided by this, so text glyphs, sprites, rects and a circle fan all report a number of the same unit.
const CANVAS_VERTICES_PER_QUAD: usize = 6;

/// What the 2D canvas draws this frame, for [`FrameStats`](crate::FrameStats)' `canvas_*` fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CanvasDrawStats {
    pub draw_calls: u32,
    pub quads: u32,
}

impl Renderer {
    /// Uploads the frame's canvas vertices and returns what the two layers will draw. Both layers are always drawn when
    /// they hold vertices: "scene" inside the 3D image, "ui" over the final post image.
    pub(crate) fn prepare_canvas(&mut self, canvas: &Canvas) -> CanvasDrawStats {
        let scene = canvas.layer_data(Layer::Scene);
        let ui = canvas.layer_data(Layer::Ui);
        let stats = CanvasDrawStats {
            draw_calls: (scene.batches.len() + ui.batches.len()) as u32,
            quads: ((scene.vertices.len() + ui.vertices.len()) / CANVAS_VERTICES_PER_QUAD) as u32,
        };
        self.canvas_ui_base = scene.vertices.len() as u32;
        if canvas.is_empty() {
            return stats;
        }
        let size = canvas.size();
        let uniform: [f32; 4] = [2.0 / size.x, -2.0 / size.y, -1.0, 1.0];
        self.queue.write_buffer(&self.canvas_buffer, 0, bytemuck::bytes_of(&uniform));

        let stride = size_of::<Vertex2D>() as u64;
        let scene_bytes = scene.vertices.len() as u64 * stride;
        let total = scene_bytes + ui.vertices.len() as u64 * stride;
        if total > self.canvas_vertices.size() {
            self.canvas_vertices = vertex_buffer(&self.device, total.next_power_of_two());
        }
        if !scene.vertices.is_empty() {
            self.queue.write_buffer(&self.canvas_vertices, 0, bytemuck::cast_slice(&scene.vertices));
        }
        if !ui.vertices.is_empty() {
            self.queue.write_buffer(&self.canvas_vertices, scene_bytes, bytemuck::cast_slice(&ui.vertices));
        }

        let fonts = &canvas.fonts;
        if fonts.version() != self.glyph_version {
            let atlas = fonts.atlas();
            match &self.glyphs {
                Some(g) if g.texture.width() == atlas.width && g.texture.height() == atlas.height => {
                    self.queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &g.texture,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        &atlas.pixels,
                        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(atlas.width * 4), rows_per_image: Some(atlas.height) },
                        extent((atlas.width, atlas.height)),
                    );
                }
                _ => {
                    self.glyphs = Some(upload_texture(
                        &self.device,
                        &self.queue,
                        &self.texture_layout,
                        &self.texture_samplers,
                        &self.flat_normal,
                        atlas,
                        GLYPH_FORMAT,
                        None,
                    ));
                }
            }
            self.glyph_version = fonts.version();
        }
        stats
    }

    /// Draws 2D batches into an open pass. `base` = offset of the layer in `canvas_vertices`.
    pub(crate) fn draw_canvas_batches(&self, pass: &mut wgpu::RenderPass<'_>, format: wgpu::TextureFormat, batches: &[Batch], base: u32) {
        if batches.is_empty() {
            return;
        }
        pass.set_pipeline(&self.canvas_pipelines[&format]);
        pass.set_bind_group(0, &self.canvas_bind_group, &[]);
        pass.set_vertex_buffer(0, self.canvas_vertices.slice(..));
        for b in batches {
            let tex = match b.texture {
                CanvasTexture::White => &self.white,
                CanvasTexture::Texture(id) => self.textures.get(id.0 as usize).unwrap_or(&self.white),
                CanvasTexture::Glyphs => self.glyphs.as_ref().unwrap_or(&self.white),
            };
            pass.set_bind_group(1, if b.nearest { &tex.nearest_clamp } else { &tex.linear_clamp }, &[]);
            pass.draw(base + b.start..base + b.start + b.count, 0..1);
        }
    }

    pub(crate) fn ensure_canvas_pipeline(&mut self, format: wgpu::TextureFormat) {
        if !self.canvas_pipelines.contains_key(&format) {
            let p = canvas_pipeline(&self.device, &self.canvas_pipeline_layout, &self.canvas_shader, format);
            self.canvas_pipelines.insert(format, p);
        }
    }

    /// 2D "scene" layer: drawn into the 3D image, so it goes through the post passes. With temporal antialiasing it is
    /// drawn later, into the output of the TAA pass (see `draw_post`): it is not jittered and has no motion of its own,
    /// so blending it with the history of the 3D image smears it.
    ///
    /// This frame's vertices are already uploaded: `draw_scene` calls `prepare_canvas` once per frame, before it runs
    /// the pass graph, because with temporal antialiasing this layer is drawn by the post chain and no 3D pass draws it.
    pub(crate) fn draw_scene_canvas(&mut self, encoder: &mut wgpu::CommandEncoder, world: &World) {
        if world.render.postfx.taa {
            return;
        }
        let target = self.scene_target.as_ref().expect("scene target"); // ensure_scene_target() was called
        let view = target.color_view.clone();
        self.draw_scene_layer_into(encoder, world, &view);
    }

    /// Draws the 2D "scene" layer over `view` (an image in the scene format).
    pub(crate) fn draw_scene_layer_into(&self, encoder: &mut wgpu::CommandEncoder, world: &World, view: &wgpu::TextureView) {
        let scene_layer = world.canvas.layer_data(Layer::Scene);
        if !scene_layer.is_empty() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("spark canvas scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.draw_canvas_batches(&mut pass, self.scene_format, &scene_layer.batches, 0);
        }
    }
}

pub(crate) fn canvas_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("spark canvas"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex2D>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &CANVAS_ATTRIBUTES,
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
