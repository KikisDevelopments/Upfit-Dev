// Post: emissive bloom (downsample + separable blur, half and quarter res) and the final
// composite/tonemap into the Rgba8Unorm texture egui displays (gamma-encoded, as egui expects).

struct PostU {
    texel: vec2<f32>,   // source texel size
    dir: vec2<f32>,     // blur direction (1,0)/(0,1)
    params: vec4<f32>,  // composite: bloom half strength, bloom quarter strength, glow on, vignette
};

@group(0) @binding(0) var t0: texture_2d<f32>;
@group(0) @binding(1) var t1: texture_2d<f32>;
@group(0) @binding(2) var t2: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> u: PostU;

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> VOut {
    var o: VOut;
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    o.clip = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}

@fragment
fn fs_down(in: VOut) -> @location(0) vec4<f32> {
    let o = u.texel;
    var c = textureSample(t0, samp, in.uv) * 0.5;
    c += textureSample(t0, samp, in.uv + vec2<f32>(-o.x, -o.y)) * 0.125;
    c += textureSample(t0, samp, in.uv + vec2<f32>( o.x, -o.y)) * 0.125;
    c += textureSample(t0, samp, in.uv + vec2<f32>(-o.x,  o.y)) * 0.125;
    c += textureSample(t0, samp, in.uv + vec2<f32>( o.x,  o.y)) * 0.125;
    return vec4<f32>(c.rgb, 1.0);
}

@fragment
fn fs_blur(in: VOut) -> @location(0) vec4<f32> {
    // 9-tap gaussian folded into 5 bilinear taps
    let off = array<f32, 3>(0.0, 1.3846153846, 3.2307692308);
    let w = array<f32, 3>(0.2270270270, 0.3162162162, 0.0702702703);
    let step = u.dir * u.texel * 1.5;
    var c = textureSample(t0, samp, in.uv).rgb * w[0];
    for (var k = 1; k < 3; k++) {
        c += textureSample(t0, samp, in.uv + step * off[k]).rgb * w[k];
        c += textureSample(t0, samp, in.uv - step * off[k]).rgb * w[k];
    }
    return vec4<f32>(c, 1.0);
}

// part of the bloom that is laid over the lenses themselves, so that their texture stays readable
const ON_LENS: f32 = 0.3;

fn shoulder(c: f32) -> f32 {
    let k = 0.72;
    if (c <= k) { return c; }
    let x = c - k;
    return k + x / (1.0 + x / (1.0 - k));
}

fn to_srgb(c: f32) -> f32 {
    if (c <= 0.0031308) { return c * 12.92; }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

@fragment
fn fs_composite(in: VOut) -> @location(0) vec4<f32> {
    let own = textureSample(t0, samp, in.uv);
    var c = own.rgb;
    let b1 = textureSample(t1, samp, in.uv).rgb;
    let b2 = textureSample(t2, samp, in.uv).rgb;
    // alpha is 0 on a lens of the light preview (renderer/lights.rs) and 1 elsewhere
    c += (b1 * u.params.x + b2 * u.params.y) * u.params.z * mix(ON_LENS, 1.0, clamp(own.a, 0.0, 1.0));
    // subtle vignette
    let d = in.uv - vec2<f32>(0.5);
    c *= 1.0 - u.params.w * dot(d, d);
    let m = vec3<f32>(shoulder(c.r), shoulder(c.g), shoulder(c.b));
    return vec4<f32>(to_srgb(clamp(m.r, 0.0, 1.0)), to_srgb(clamp(m.g, 0.0, 1.0)), to_srgb(clamp(m.b, 0.0, 1.0)), 1.0);
}
