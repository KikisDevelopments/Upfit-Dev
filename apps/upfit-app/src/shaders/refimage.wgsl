// Reference images (blueprints) in the views. One textured quad per image, its four
// corners in display space (uniform), drawn without depth: right after the background ("behind
// the model": opaque parts cover it, a wireframe view shows it through the car) or after every
// overlay ("in front"). The texture is sRGB (sampled linear); the colour written is pre-shaped
// so the composite's highlight shoulder gives back the image's own colours.

struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,
    key_dir: vec4<f32>,
    fill_dir: vec4<f32>,
    grid: vec4<f32>,
    grid_center: vec4<f32>,
    misc: vec4<f32>,
};
@group(0) @binding(0) var<uniform> g: Globals;

struct Quad {
    // corners: 0 = top-left (uv 0,0), 1 = top-right, 2 = bottom-right, 3 = bottom-left
    c0: vec4<f32>,
    c1: vec4<f32>,
    c2: vec4<f32>,
    c3: vec4<f32>,
    // x = opacity, y = highlight (selected: thin outline), z/w unused
    params: vec4<f32>,
};
@group(1) @binding(0) var<uniform> q: Quad;
@group(1) @binding(1) var tex: texture_2d<f32>;
@group(1) @binding(2) var samp: sampler;

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
struct FOut {
    @location(0) color: vec4<f32>,
    @location(1) glow: vec4<f32>,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> VOut {
    // two triangles: 0 1 2, 0 2 3
    var idx = array<u32, 6>(0u, 1u, 2u, 0u, 2u, 3u);
    var uvs = array<vec2<f32>, 4>(vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0));
    let k = idx[vi];
    var p = q.c0.xyz;
    if (k == 1u) { p = q.c1.xyz; }
    if (k == 2u) { p = q.c2.xyz; }
    if (k == 3u) { p = q.c3.xyz; }
    var o: VOut;
    o.clip = g.view_proj * vec4<f32>(p, 1.0);
    o.uv = uvs[k];
    return o;
}

// inverse of post.wgsl `shoulder` (k = 0.72) so 0..1 comes back out of the composite
fn unshoulder(m: f32) -> f32 {
    let k = 0.72;
    if (m <= k) { return m; }
    let y = min(m, 0.999) - k;
    return k + y / (1.0 - y / (1.0 - k));
}

@fragment
fn fs(in: VOut) -> FOut {
    let t = textureSample(tex, samp, in.uv);
    var c = vec3<f32>(unshoulder(t.r), unshoulder(t.g), unshoulder(t.b));
    var a = t.a * q.params.x;
    // selected image: a 1.5 % accent frame
    let e = min(min(in.uv.x, 1.0 - in.uv.x), min(in.uv.y, 1.0 - in.uv.y));
    if (q.params.y > 0.5 && e < 0.006) {
        c = vec3<f32>(0.075, 0.27, 1.0);
        a = 1.0;
    }
    var o: FOut;
    o.color = vec4<f32>(c * a, a);
    o.glow = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    return o;
}
