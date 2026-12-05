//! The post chain: built-in effects, game post shaders, upscale and the 2D "ui" layer.

use spark_core::{Layer, PassSize, ShaderKind, TextureFilter, World};

use crate::gpu_util::*;
use crate::renderer::*;
use crate::resources::*;
use crate::uniforms::*;

impl Renderer {
    /// Post chain: the game's passes in order, ending at the output (a plain upscale is added when
    /// needed), then the 2D "ui" layer. Returns the number of game passes run.
    pub(crate) fn draw_post(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        world: &World,
    ) -> u32 {
        let output = (self.width, self.height);
        let scene_size = self.scene_target.as_ref().expect("scene target").size; // ensure_scene_target() was called
        let mut chain: Vec<(ShaderRef, (u32, u32))> = Vec::new();

        // Built-in post effects (run before user passes, at scene resolution).
        let mut passes = world.render.postfx.passes();
        self.prepare_taa(&mut passes, scene_size, world.time.frame);
        self.update_postfx_params(&passes);
        chain.extend(passes.iter().map(|(kind, _)| (ShaderRef::Fx(*kind), scene_size)));

        // User-defined post passes.
        for p in &world.render.post {
            let Some(r) = self.asset_shader(Some(p.shader), ShaderKind::Post) else { continue };
            chain.push((r, if p.size == PassSize::Scene { scene_size } else { output }));
        }
        // The temporal pass is read back as history: it never draws to the output itself.
        let taa = ShaderRef::Fx(spark_core::shader::PostFxKind::Taa);
        if chain.last().is_none_or(|l| l.1 != output || l.0 == taa) {
            chain.push((ShaderRef::Copy, output));
        }
        // Pipelines: intermediate passes render to the scene format, the last one to `format`.
        let n = chain.len();
        let mut keep = Vec::with_capacity(n);
        for (i, (r, _)) in chain.iter().enumerate() {
            let f = if i + 1 == n { format } else { self.scene_format };
            keep.push(self.ensure_shader_pipeline(*r, (f, 0, 1)));
        }
        let mut chain: Vec<_> = chain.into_iter().zip(keep).filter(|(_, ok)| *ok).map(|(c, _)| c).collect();
        if chain.last().is_none_or(|l| l.1 != output || !self.shader(l.0).pipelines.get(&(format, 0, 1)).is_some_and(|p| p.is_some())) {
            self.ensure_shader_pipeline(ShaderRef::Copy, (format, 0, 1));
            chain.push((ShaderRef::Copy, output));
        }
        let n = chain.len();
        // With TAA the 2D "scene" layer goes after the temporal pass; if that pass did not make it into the chain (its
        // pipeline failed), it goes into the scene image as without TAA.
        let taa_runs = chain.iter().take(n - 1).any(|c| c.0 == taa);
        if world.render.postfx.taa && !taa_runs {
            let view = self.scene_target.as_ref().expect("scene target").color_view.clone();
            self.draw_scene_layer_into(encoder, world, &view);
        }
        let game_passes = chain.iter().filter(|c| c.0 != ShaderRef::Copy).count() as u32;

        // Intermediate images and per-pass info buffers.
        let max = self.device.limits().max_texture_dimension_2d;
        for (i, link) in chain.iter().enumerate().take(n - 1) {
            let size = (link.1.0.clamp(1, max), link.1.1.clamp(1, max));
            if self.post_targets.get(i).is_none_or(|t| t.size != size) {
                let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("spark post target"),
                    size: extent(size),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.scene_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let t = PostTarget { size, view: texture.create_view(&Default::default()), _texture: texture };
                if i < self.post_targets.len() {
                    self.post_targets[i] = t;
                } else {
                    self.post_targets.push(t);
                }
            }
        }
        while self.pass_buffers.len() < n {
            self.pass_buffers.push(uniform_buffer(&self.device, "spark pass info", size_of::<PassUniform>() as u64));
        }
        let sampler = match world.render.upscale {
            TextureFilter::Nearest => &self.texture_samplers[2],
            TextureFilter::Linear => &self.texture_samplers[3],
        };
        let target = self.scene_target.as_ref().expect("scene target"); // ensure_scene_target() was called
        let mut input_size = scene_size;
        for (i, &(r, size)) in chain.iter().enumerate() {
            let last = i + 1 == n;
            let info = PassUniform {
                input_size: [input_size.0 as f32, input_size.1 as f32, 0.0, 0.0],
                output_size: [size.0 as f32, size.1 as f32, 0.0, 0.0],
            };
            self.queue.write_buffer(&self.pass_buffers[i], 0, bytemuck::bytes_of(&info));
            let input = if i == 0 { &target.color_view } else { &self.post_targets[i - 1].view };
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("spark post"),
                layout: &self.post_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.frame_buffer.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(input) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&target.depth_view) },
                    wgpu::BindGroupEntry { binding: 4, resource: self.pass_buffers[i].as_entire_binding() },
                ],
            });
            let out = if last { view } else { &self.post_targets[i].view };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("spark post"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(self.pipeline(r, (if last { format } else { self.scene_format }, 0, 1)));
            pass.set_bind_group(0, &bind_group, &[]);
            let resources = match &self.taa {
                Some(h) if r == taa => &h.resources,
                _ => &self.shader(r).resources,
            };
            pass.set_bind_group(1, resources, &[]);
            pass.draw(0..3, 0..1);
            if last {
                // 2D "ui" layer: crisp, at full output resolution.
                self.draw_canvas_batches(&mut pass, format, &world.canvas.layer_data(Layer::Ui).batches, self.canvas_ui_base);
            }
            drop(pass);
            if r == taa
                && !last
                && let Some(h) = &mut self.taa
            {
                let from = self.post_targets[i]._texture.as_image_copy();
                encoder.copy_texture_to_texture(from, h.texture.as_image_copy(), extent(h.size));
                h.frame = Some(world.time.frame);
                // The history holds the 3D image only; the 2D layer is drawn over it for the passes that follow.
                self.draw_scene_layer_into(encoder, world, &self.post_targets[i].view);
            }
            input_size = size;
        }
        game_passes
    }

    /// The history image of temporal antialiasing: made, replaced and dropped as needed. A history that is not of the last
    /// frame (the first one, a pause of the effect) is not used.
    fn prepare_taa(
        &mut self,
        passes: &mut [(spark_core::shader::PostFxKind, spark_core::render::PostFxParams)],
        size: (u32, u32),
        frame: u64,
    ) {
        let kind = spark_core::shader::PostFxKind::Taa;
        let Some((_, params)) = passes.iter_mut().find(|p| p.0 == kind) else {
            self.taa = None;
            return;
        };
        if self.taa.as_ref().is_none_or(|h| h.size != size) {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("spark taa history"),
                size: extent(size),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.scene_format,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let s = &self.built_in_post[kind as usize];
            let resources = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("spark taa"),
                layout: &self.shader_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: s.params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.white.view) },
                    // Clamped at the edges of the screen.
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.texture_samplers[3]) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&self.texture_samplers[2]) },
                ],
            });
            self.taa = Some(TaaHistory { size, texture, resources, frame: None, decided: None });
        }
        let h = self.taa.as_mut().expect("made above");
        let usable = match h.decided {
            Some((f, usable)) if f == frame => usable,
            _ => {
                let usable = h.frame.is_some_and(|l| l == frame || l + 1 == frame);
                h.decided = Some((frame, usable));
                usable
            }
        };
        if !usable {
            *params = vec![("blend", vec![1.0])];
        }
    }

    /// Forgets the temporal history (TAA image and the previous camera): after a level change, a restart or a camera
    /// cut the last frame shows something else, and mixing it in leaves a ghost image and a motion streak.
    pub(crate) fn forget_history(&mut self) {
        if let Some(h) = &mut self.taa {
            h.frame = None;
            h.decided = None;
        }
        self.camera_history = None;
    }
}
