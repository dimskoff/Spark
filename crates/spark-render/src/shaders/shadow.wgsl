// Sun shadow map and light shadow cubes: depth only. Reads the same per-object instance records as the scene pass,
// so `Object` must match ObjectUniform field for field (a shorter struct shifts every instance after the first).
struct Object {
    model: mat4x4<f32>,
    normal_matrix: mat4x4<f32>,
    color: vec4<f32>,
    data: vec4<f32>,
    info: vec4<f32>,
    pbr: vec4<f32>,
    emissive: vec4<f32>,
    coat: vec4<f32>,
    glass: vec4<f32>,
    glass_tint: vec4<f32>,
    subsurface: vec4<f32>,
    subsurface_tint: vec4<f32>,
    terrain: vec4<f32>,
};

@group(0) @binding(0) var<uniform> light_view_proj: mat4x4<f32>;
@group(1) @binding(0) var<storage, read> objects: array<Object>;
@group(1) @binding(1) var<storage, read> visible: array<u32>;

@vertex
fn vs_main(@location(0) position: vec3<f32>, @builtin(instance_index) i: u32) -> @builtin(position) vec4<f32> {
    return light_view_proj * objects[visible[i]].model * vec4<f32>(position, 1.0);
}
