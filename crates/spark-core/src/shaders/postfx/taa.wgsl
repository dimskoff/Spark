// Temporal antialiasing with a velocity buffer.
//
// `velocity_fs` runs before the resolve: it rebuilds the world position of each pixel from the depth
// buffer, projects it with this frame's and the previous frame's view-projection, and stores the
// screen-space motion in rg (encoded to 0..1). The renderer runs it at full resolution and binds
// the result as `texture2` of the resolve.
//
// `post` mixes the new image with the history image (`texture1`) found through that motion. The
// history is clamped to the 3x3 neighbourhood of the new image (intersected with a variance box),
// so a moving edge does not smear; a pixel whose history falls off the screen starts over.
//
// The sub-pixel jitter the scene pass applies is part of both matrices used by `velocity_fs`, so it
// cancels: a still camera produces zero motion and the image converges instead of drifting.

struct Params {
    blend: f32,  // share of the new frame (1 = no history)
}

// Half-width of the variance box, in standard deviations of the 3x3 neighbourhood.
const TAA_GAMMA: f32 = 1.25;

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
    let input = textureSampleLevel(input_texture, nearest_sampler, p.uv, 0.0);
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
    let old = clamp(taa_weigh(textureSampleLevel(texture1, linear_sampler, uv, 0.0).rgb), low, high);
    return vec4<f32>(taa_unweigh(mix(old, center, params.blend)), input.a);
}
