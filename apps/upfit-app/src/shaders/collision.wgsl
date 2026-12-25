// Collision overlay: [COL] triangles as a translucent fill coloured by surface
// material plus their edges, drawn after the scene passes from an own small vertex buffer
// (position + sRGB colour with alpha). Depth-tested, no depth writes.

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

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) color: vec4<f32>,
};
struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};
struct FOut {
    @location(0) color: vec4<f32>,
    @location(1) glow: vec4<f32>,
};

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return pow(c, vec3<f32>(2.2));
}

@vertex
fn vs_fill(v: VIn) -> VOut {
    var o: VOut;
    var c = g.view_proj * vec4<f32>(v.pos, 1.0);
    c.z = c.z - 1.0e-5 * c.w;
    o.clip = c;
    o.color = v.color;
    return o;
}

@vertex
fn vs_edge(v: VIn) -> VOut {
    var o: VOut;
    var c = g.view_proj * vec4<f32>(v.pos, 1.0);
    c.z = c.z - 3.0e-5 * c.w;
    o.clip = c;
    o.color = v.color;
    return o;
}

@fragment
fn fs(i: VOut) -> FOut {
    var o: FOut;
    o.color = vec4<f32>(to_linear(i.color.rgb) * i.color.a, i.color.a);
    o.glow = vec4<f32>(0.0);
    return o;
}
