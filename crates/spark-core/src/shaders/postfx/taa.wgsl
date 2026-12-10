// Temporal antialiasing with a velocity buffer, and temporal upscaling.
//
// `velocity_fs` runs before the resolve: it rebuilds the world position of each pixel from the depth
// buffer, projects it with this frame's and the previous frame's view-projection, and stores the
// screen-space motion in rg (encoded to 0..1). The renderer runs it at the scene resolution and binds
// the result as `texture2` of the resolve.
//
// `post` mixes the new image with the history image (`texture1`) found through that motion. The
// history is clamped to the 3x3 neighbourhood of the new image (intersected with a variance box),
// so a moving edge does not smear; a pixel whose history falls off the screen starts over.
//
// When the pass renders at a higher resolution than its input (`graphics.render_scale` below 1), the
// low-resolution scene is reconstructed with a Catmull-Rom kernel instead of a bilinear tap, and the
// history is read with the same kernel. `sharpen_fs` then puts back the edge contrast the
// reconstruction flattens. The scene resolution is the input size, so the same module serves both
// paths; the final copy to the screen follows.
//
// The sub-pixel jitter the scene pass applies is part of both matrices used by `velocity_fs`, so it
// cancels: a still camera produces zero motion and the image converges instead of drifting.

struct Params {
    blend: f32,  // share of the new frame (1 = no history)
}

// Half-width of the variance box, in standard deviations of the 3x3 neighbourhood.
const TAA_GAMMA: f32 = 1.25;
// Unsharp-mask strength of the upscale: low enough to keep noise under control, high enough to give
// back the edge a 0.67x reconstruction softens. The 2D scene layer is drawn after it and stays crisp.
const TAA_SHARPEN: f32 = 0.35;

fn taa_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Bright pixels count less, so that single ones do not flicker.
fn taa_weigh(c: vec3<f32>) -> vec3<f32> {
    return c / (1.0 + taa_luma(c));
}

fn taa_unweigh(c: vec3<f32>) -> vec3<f32> {
    return c / max(1.0 - taa_luma(c), 0.0001);
}

fn cubic_weight(t: f32) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return vec4<f32>(
        -0.5 * t3 + t2 - 0.5 * t,
        1.5 * t3 - 2.5 * t2 + 1.0,
        -1.5 * t3 + 2.0 * t2 + 0.5 * t,
        0.5 * t3 - 0.5 * t2,
    );
}

// Catmull-Rom reconstruction of `tex` at `uv`: 4x4 texel taps weighted by the cubic kernel, then
// clamped to the local 2x2 box so the negative lobes cannot ring on a hard edge.
fn catmull_rom(tex: texture_2d<f32>, size: vec2<f32>, uv: vec2<f32>) -> vec4<f32> {
    let p = uv * size - vec2<f32>(0.5);
    let base = vec2<i32>(floor(p));
    let f = p - floor(p);
    let wx = cubic_weight(f.x);
    let wy = cubic_weight(f.y);
    let max_i = vec2<i32>(max(size, vec2<f32>(1.0))) - vec2<i32>(1);
    var sum = vec4<f32>(0.0);
    for (var j = 0; j < 4; j = j + 1) {
        for (var i = 0; i < 4; i = i + 1) {
            let at = clamp(base + vec2<i32>(i - 1, j - 1), vec2<i32>(0), max_i);
            sum = sum + textureLoad(tex, at, 0) * wx[i] * wy[j];
        }
    }
    let c0 = textureLoad(tex, clamp(base, vec2<i32>(0), max_i), 0);
    let c1 = textureLoad(tex, clamp(base + vec2<i32>(1, 0), vec2<i32>(0), max_i), 0);
    let c2 = textureLoad(tex, clamp(base + vec2<i32>(0, 1), vec2<i32>(0), max_i), 0);
    let c3 = textureLoad(tex, clamp(base + vec2<i32>(1, 1), vec2<i32>(0), max_i), 0);
    return clamp(sum, min(min(c0, c1), min(c2, c3)), max(max(c0, c1), max(c2, c3)));
}

@fragment
fn velocity_fs(p: PostInput) -> @location(0) vec4<f32> {
    let depth = scene_depth(p.uv);
    if (depth >= 1.0) {
        return vec4<f32>(0.5, 0.5, 0.0, 1.0); // sky: no valid motion
    }
    let ndc = vec4<f32>(p.uv.x * 2.0 - 1.0, 1.0 - p.uv.y * 2.0, 1.0 - depth, 1.0);
    let world = frame.inv_view_proj * ndc;
    let wp = world.xyz / world.w;
    let now = frame.view_proj * vec4<f32>(wp, 1.0);
    let prev = frame.prev_view_proj * vec4<f32>(wp, 1.0);
    if (now.w <= 0.0 || prev.w <= 0.0) {
        return vec4<f32>(0.5, 0.5, 0.0, 1.0);
    }
    let now_uv = vec2<f32>(now.x / now.w * 0.5 + 0.5, 0.5 - now.y / now.w * 0.5);
    let prev_uv = vec2<f32>(prev.x / prev.w * 0.5 + 0.5, 0.5 - prev.y / prev.w * 0.5);
    // Encoded as uv * 0.5 + 0.5 so it fits an unsigned or sRGB target; the resolve decodes it.
    let stored = clamp((now_uv - prev_uv) * 0.5 + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    return vec4<f32>(stored, 0.0, 1.0);
}

fn post(p: PostInput) -> vec4<f32> {
    let texel = 1.0 / input_size();
    // Temporal upscaling: the resolve target is bigger than its input.
    let upscale = output_size().x > input_size().x + 0.5;
    var input = textureSampleLevel(input_texture, nearest_sampler, p.uv, 0.0);
    if (upscale) {
        input = catmull_rom(input_texture, input_size(), p.uv);
    }
    let center = taa_weigh(input.rgb);
    if (params.blend > 0.999) {
        return input;
    }

    // 3x3 neighbourhood: bounded and variance-clipped, so a thin line cannot be pulled out of the
    // colours that surround it (the usual TAA "ghost" fix of Salvi / Karis).
    var lo = center;
    var hi = center;
    var sum = vec3<f32>(0.0);
    var sum2 = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let uv = clamp(p.uv + vec2<f32>(f32(x), f32(y)) * texel, vec2<f32>(0.0), vec2<f32>(1.0));
            let c = taa_weigh(textureSampleLevel(input_texture, nearest_sampler, uv, 0.0).rgb);
            lo = min(lo, c);
            hi = max(hi, c);
            sum = sum + c;
            sum2 = sum2 + c * c;
        }
    }
    let mean = sum / 9.0;
    let sigma = sqrt(max(sum2 / 9.0 - mean * mean, vec3<f32>(0.0)));
    let low = max(lo, mean - sigma * TAA_GAMMA);
    let high = min(hi, mean + sigma * TAA_GAMMA);

    // texture2 is the velocity buffer of this frame (0.5, 0.5 = no motion).
    let motion = textureSampleLevel(texture2, nearest_sampler, p.uv, 0.0).rg * 2.0 - 1.0;
    let uv = p.uv - motion;
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return input; // history is not on screen: disocclusion
    }
    var old = textureSampleLevel(texture1, linear_sampler, uv, 0.0);
    if (upscale) {
        old = catmull_rom(texture1, vec2<f32>(textureDimensions(texture1)), uv);
    }
    return vec4<f32>(taa_unweigh(mix(clamp(taa_weigh(old.rgb), low, high), center, params.blend)), input.a);
}

// Unsharp mask after the temporal resolve: a 4-neighbour blur subtracted from the image, which gives
// back the edge contrast the reconstruction of a smaller frame flattens. HDR values are kept (no
// clamp to 1: the scene is still linear and tonemapping follows).
@fragment
fn sharpen_fs(p: PostInput) -> @location(0) vec4<f32> {
    let texel = 1.0 / output_size();
    let c = textureSampleLevel(input_texture, nearest_sampler, p.uv, 0.0);
    let l = textureSampleLevel(input_texture, nearest_sampler, p.uv - vec2<f32>(texel.x, 0.0), 0.0);
    let r = textureSampleLevel(input_texture, nearest_sampler, p.uv + vec2<f32>(texel.x, 0.0), 0.0);
    let u = textureSampleLevel(input_texture, nearest_sampler, p.uv - vec2<f32>(0.0, texel.y), 0.0);
    let d = textureSampleLevel(input_texture, nearest_sampler, p.uv + vec2<f32>(0.0, texel.y), 0.0);
    let blur = (l.rgb + r.rgb + u.rgb + d.rgb) * 0.25;
    return vec4<f32>(max(c.rgb + (c.rgb - blur) * TAA_SHARPEN, vec3<f32>(0.0)), c.a);
}
