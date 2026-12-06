//! Compute skinning for ordinary skeletal meshes. Morphing meshes retain the CPU path.
use crate::renderer::Renderer;
use spark_core::{MeshId, World};
use std::collections::{HashMap, HashSet};
use wgpu::util::DeviceExt;

const SHADER: &str = r#"
struct Influence { joints: vec4<u32>, weights: vec4<f32> };
@group(0) @binding(0) var<storage, read> source: array<f32>;
@group(0) @binding(1) var<storage, read> influences: array<Influence>;
@group(0) @binding(2) var<storage, read> bones: array<mat4x4<f32>>;
@group(0) @binding(3) var<storage, read_write> output: array<f32>;
fn unit_or(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    if dot(v, v) > 1e-20 { return normalize(v); }
    return fallback;
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= arrayLength(&influences) { return; }
    let k = i * 12u;
    let inf = influences[i];
    var m = mat4x4<f32>();
    for (var j = 0u; j < 4u; j++) {
        if inf.weights[j] > 0.0 {
            var bone = mat4x4<f32>(vec4<f32>(1,0,0,0), vec4<f32>(0,1,0,0), vec4<f32>(0,0,1,0), vec4<f32>(0,0,0,1));
            if inf.joints[j] < arrayLength(&bones) { bone = bones[inf.joints[j]]; }
            m += bone * inf.weights[j];
        }
    }
    let p = (m * vec4<f32>(source[k], source[k+1u], source[k+2u], 1)).xyz;
    let x = m[0].xyz; let y = m[1].xyz; let z = m[2].xyz;
    let c = mat3x3<f32>(cross(y,z), cross(z,x), cross(x,y));
    let sign = select(1.0, -1.0, dot(cross(x,y),z) < 0.0);
    let n = unit_or(sign * c * vec3<f32>(source[k+3u], source[k+4u], source[k+5u]), vec3<f32>(0,1,0));
    let t = unit_or((m * vec4<f32>(source[k+8u], source[k+9u], source[k+10u], 0)).xyz, vec3<f32>(0));
    output[k]=p.x; output[k+1u]=p.y; output[k+2u]=p.z;
    output[k+3u]=n.x; output[k+4u]=n.y; output[k+5u]=n.z;
    output[k+6u]=source[k+6u]; output[k+7u]=source[k+7u];
    output[k+8u]=t.x; output[k+9u]=t.y; output[k+10u]=t.z; output[k+11u]=source[k+11u];
}
"#;

struct SkinBuffers {
    source_uid: u64,
    source: wgpu::Buffer,
    influences: wgpu::Buffer,
    bones: wgpu::Buffer,
    bone_bytes: u64,
}
pub(crate) struct Skinning {
    pipeline: wgpu::ComputePipeline,
    cache: HashMap<MeshId, SkinBuffers>,
    generation: u64,
}

impl Skinning {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("spark skinning"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("spark skinning"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { pipeline, cache: HashMap::new(), generation: 0 }
    }
}

impl Renderer {
    /// True when this device has the compute/storage limits required by the skinning pass.
    pub fn supports_gpu_skinning(&self) -> bool {
        let l = self.device.limits();
        l.max_storage_buffers_per_shader_stage >= 4 && l.max_compute_workgroup_size_x >= 64 && l.max_compute_invocations_per_workgroup >= 64
    }

    /// Selects GPU skinning for a world when this renderer supports it; otherwise CPU skinning remains active.
    pub fn configure_skinning(&self, world: &mut World) {
        world.gpu_skinning = self.supports_gpu_skinning();
        world.gpu_skinning_max_bytes = u64::from(self.device.limits().max_storage_buffer_binding_size);
        world.gpu_skinning_max_workgroups = self.device.limits().max_compute_workgroups_per_dimension;
    }

    pub(crate) fn skin_models(&mut self, encoder: &mut wgpu::CommandEncoder, world: &World) {
        if !world.gpu_skinning || !self.supports_gpu_skinning() {
            return;
        }
        let skinning = self.skinning.get_or_insert_with(|| Skinning::new(&self.device));
        if skinning.generation != world.assets.generation() {
            skinning.cache.clear();
            skinning.generation = world.assets.generation();
        }
        let mut alive = HashSet::new();
        for job in world.animator.gpu_jobs() {
            let Some(prim) = world.assets.model(job.model).and_then(|m| m.meshes.get(job.mesh_index)).and_then(|m| m.get(job.primitive))
            else {
                continue;
            };
            let (Some(mesh), Some(weights), Some(Some(dst))) =
                (world.assets.mesh(prim.mesh), prim.skin.as_ref(), self.meshes.get(job.mesh.0 as usize))
            else {
                continue;
            };
            if mesh.vertices.is_empty() || job.joints.is_empty() {
                continue;
            }
            let count = mesh.vertices.len();
            let bone_bytes = (job.joints.len() * 64) as u64;
            let max = u64::from(self.device.limits().max_storage_buffer_binding_size);
            if dst.vertices.size() > max || bone_bytes > max || (count as u64) * 32 > max {
                continue;
            }
            alive.insert(job.mesh);
            let uid = world.assets.mesh_uid(prim.mesh);
            if skinning.cache.get(&job.mesh).is_none_or(|b| b.source_uid != uid || b.bone_bytes != bone_bytes) {
                let mut packed = Vec::<u32>::with_capacity(count * 8);
                for (j, w) in weights.joints.iter().zip(&weights.weights) {
                    packed.extend(j.iter().map(|&v| u32::from(v)));
                    packed.extend(w.iter().map(|v| v.to_bits()));
                }
                let create = |label, data: &[u8], usage| {
                    self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: data, usage })
                };
                let storage = wgpu::BufferUsages::STORAGE;
                skinning.cache.insert(
                    job.mesh,
                    SkinBuffers {
                        source_uid: uid,
                        source: create("skin source", bytemuck::cast_slice(&mesh.vertices), storage),
                        influences: create("skin influences", bytemuck::cast_slice(&packed), storage),
                        bones: create("skin bones", bytemuck::cast_slice(&job.joints), storage | wgpu::BufferUsages::COPY_DST),
                        bone_bytes,
                    },
                );
            }
            let buffers = &skinning.cache[&job.mesh];
            self.queue.write_buffer(&buffers.bones, 0, bytemuck::cast_slice(&job.joints));
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("skin inputs"),
                layout: &skinning.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: buffers.source.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: buffers.influences.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: buffers.bones.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: dst.vertices.as_entire_binding() },
                ],
            });
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("skin models"), timestamp_writes: None });
            pass.set_pipeline(&skinning.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((count as u32).div_ceil(64), 1, 1);
        }
        skinning.cache.retain(|id, _| alive.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_moves_a_skinned_vertex() {
        let _guard = crate::tests::gpu_guard();
        let renderer = Renderer::new_headless(32, 32).expect("GPU needed for skinning check");
        if !renderer.supports_gpu_skinning() {
            return;
        }
        let device = &renderer.device;
        let skin = Skinning::new(device);
        let create =
            |data: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: data, usage });
        let vertex = [0.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
        let influence = [0u32, 0, 0, 0, 1.0f32.to_bits(), 0, 0, 0];
        let bone = spark_core::Mat4::from_translation(spark_core::Vec3::new(2.0, 3.0, 4.0));
        let source = create(bytemuck::cast_slice(&vertex), wgpu::BufferUsages::STORAGE);
        let weights = create(bytemuck::cast_slice(&influence), wgpu::BufferUsages::STORAGE);
        let bones = create(bytemuck::bytes_of(&bone), wgpu::BufferUsages::STORAGE);
        let out = create(bytemuck::cast_slice(&vertex), wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 48,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &skin.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: source.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: weights.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: bones.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: out.as_entire_binding() },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: None, timestamp_writes: None });
            pass.set_pipeline(&skin.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&out, 0, &read, 0, 48);
        renderer.queue.submit([encoder.finish()]);
        let slice = read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = slice.get_mapped_range().unwrap();
        let values: &[f32] = bytemuck::cast_slice(&data);
        assert_eq!(&values[0..3], &[2.0, 3.0, 4.0]);
    }
}
