// Temporal antialiasing.
//
// The scene is drawn with a sub-pixel shift that changes every frame; this pass mixes it with the image of the last
// frames (`texture1`), found by projecting each pixel with last frame's camera. The history is kept inside of the colors
// around the pixel, so moving objects (which have no velocity of their own) leave no trails.

struct Params {
    blend: f32,  // share of the new frame (1 = no history)
};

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

fn post(p: PostInput) -> vec4<f32> {
    let texel = 1.0 / input_size();
    let input = textureSampleLevel(input_texture, nearest_sampler, p.uv, 0.0);
    if (params.blend > 0.999) {
        return input;
    }
    let center = taa_weigh(input.rgb);
    var lo = center;
    var hi = center;
    var near = p.uv;       // the nearest surface around the pixel decides where it came from
    var near_depth = scene_depth(p.uv);
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let uv = p.uv + vec2<f32>(f32(x), f32(y)) * texel;
            let c = taa_weigh(textureSampleLevel(input_texture, nearest_sampler, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb);
            lo = min(lo, c);
            hi = max(hi, c);
            let d = scene_depth(uv);
            if (d < near_depth) {
                near_depth = d;
                near = uv;
            }
        }
    }
    let ndc = vec4<f32>(near.x * 2.0 - 1.0, 1.0 - near.y * 2.0, 1.0 - near_depth, 1.0);
    let world = frame.inv_view_proj * ndc;
    let prev = frame.prev_view_proj * vec4<f32>(world.xyz / world.w, 1.0);
    let now = frame.view_proj * vec4<f32>(world.xyz / world.w, 1.0);
    if (prev.w <= 0.0) {
        return input;
    }
    // The shift of this frame is in both projections of the same point, so it cancels out.
    let motion = vec2<f32>(now.x / now.w - prev.x / prev.w, prev.y / prev.w - now.y / now.w) * 0.5;
    let uv = p.uv - motion;
    if (uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0) {
        return input;
    }
    let old = clamp(taa_weigh(textureSampleLevel(texture1, linear_sampler, uv, 0.0).rgb), lo, hi);
    return vec4<f32>(taa_unweigh(mix(old, center, params.blend)), input.a);
}
