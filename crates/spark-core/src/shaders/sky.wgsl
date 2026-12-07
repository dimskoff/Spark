// ─── Sky ───────────────────────────────────────────────────────

// Sky cubemap (a 1x1 white cube when the scene has none) and its trilinear sampler.
@group(0) @binding(3) var spark_sky_cube: texture_cube<f32>;
@group(0) @binding(4) var spark_sky_sampler: sampler;

// Sky color (linear) seen in world direction `dir`: the top / bottom gradient with the cubemap
// blended over it. `blur` 0 = sharp, 1 = the blurriest cubemap mip (rough reflections, ambient).
// Black when the scene has no sky.
fn sky_color(dir: vec3<f32>, blur: f32) -> vec3<f32> {
    let d = normalize(dir);
    var c = mix(frame.sky_bottom.rgb, frame.sky_top.rgb, clamp(d.y * 0.5 + 0.5, 0.0, 1.0));
    if (frame.sky.y > 0.0) {
        let lod = clamp(blur, 0.0, 1.0) * max(frame.sky.w - 1.0, 0.0);
        c = mix(c, textureSampleLevel(spark_sky_cube, spark_sky_sampler, d, lod).rgb, frame.sky.y);
    }
    return c * frame.sky.x;
}

// Ambient (indirect) light arriving at a surface with normal `n`: the sky when sky lighting is on,
// otherwise the scene's flat ambient color.
fn ambient_light(n: vec3<f32>) -> vec3<f32> {
    if (frame.sky.z > 0.0) {
        return sky_color(n, 1.0) * frame.sky.z;
    }
    return frame.ambient.rgb;
}

// ─── Image-based lighting (see ibl.rs) ─────────────────────────

// The scene sky prefiltered on the CPU: irradiance / PI, GGX-prefiltered specular (one mip per
// roughness level) and the split-sum BRDF lookup table. Sampled with the sky sampler.
@group(0) @binding(7) var spark_ibl_diffuse: texture_cube<f32>;
@group(0) @binding(8) var spark_ibl_specular: texture_cube<f32>;
@group(0) @binding(9) var spark_ibl_brdf: texture_2d<f32>;

// Sky irradiance / PI arriving at a surface with normal `n`: multiply it by the albedo (a Lambert
// surface needs no other factor). Falls back to the gradient / cubemap sky without the maps.
fn ibl_diffuse(n: vec3<f32>) -> vec3<f32> {
    if (frame.ibl.x <= 0.0) {
        return sky_color(n, 1.0);
    }
    return textureSampleLevel(spark_ibl_diffuse, spark_sky_sampler, normalize(n), 0.0).rgb;
}

// Sky arriving from the reflection direction `r`, prefiltered to `roughness` (0 = mirror).
fn ibl_specular(r: vec3<f32>, roughness: f32) -> vec3<f32> {
    if (frame.ibl.x <= 0.0) {
        return sky_color(r, sqrt(clamp(roughness, 0.0, 1.0)));
    }
    let lod = clamp(roughness, 0.0, 1.0) * max(frame.ibl.x - 1.0, 0.0);
    return textureSampleLevel(spark_ibl_specular, spark_sky_sampler, normalize(r), lod).rgb;
}

// Split-sum environment BRDF: `F0 * A + B` scales an `ibl_specular` sample.
// x = NdotV, y = roughness (both in 0..1). From the CPU-generated lookup table.
fn ibl_brdf(n_dot_v: f32, roughness: f32) -> vec2<f32> {
    let uv = clamp(vec2<f32>(n_dot_v, roughness), vec2<f32>(0.0), vec2<f32>(1.0));
    return textureSampleLevel(spark_ibl_brdf, spark_sky_sampler, uv, 0.0).rg;
}

// Light reflected towards the camera by a surface with `r` = reflection direction: the prefiltered
// sky when the maps exist, else the gradient / cubemap with a roughness-driven blur.
fn ambient_reflection(r: vec3<f32>, roughness: f32) -> vec3<f32> {
    if (frame.sky.z > 0.0) {
        return ibl_specular(r, roughness) * frame.sky.z;
    }
    return frame.ambient.rgb;
}
