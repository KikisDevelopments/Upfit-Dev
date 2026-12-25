// Selection overlay: selected faces as a translucent fill + their edges, drawn after
// the scene passes with the scene's vertex buffer and its own index buffers. Kept separate from
// scene.wgsl so channel-view / paint shader modes can evolve independently.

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

struct SelU {
    fill: vec4<f32>,   // linear rgb, alpha
    edge: vec4<f32>,   // linear rgb, alpha
    bias: vec4<f32>,   // fill depth pull, edge depth pull, dot depth pull (clip z per w), -
    view: vec4<f32>,   // 2 / width px, 2 / height px, -, -  (vertex dots)
};
@group(1) @binding(0) var<uniform> s: SelU;

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) nrm: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
};
struct FOut {
    @location(0) color: vec4<f32>,
    @location(1) glow: vec4<f32>,
};

@vertex
fn vs_fill(v: VIn) -> @builtin(position) vec4<f32> {
    var c = g.view_proj * vec4<f32>(v.pos, 1.0);
    c.z = c.z - s.bias.x * c.w;
    return c;
}

@vertex
fn vs_edge(v: VIn) -> @builtin(position) vec4<f32> {
    var c = g.view_proj * vec4<f32>(v.pos, 1.0);
    c.z = c.z - s.bias.y * c.w;
    return c;
}

@fragment
fn fs_fill() -> FOut {
    var o: FOut;
    o.color = vec4<f32>(s.fill.rgb * s.fill.a, s.fill.a);
    o.glow = vec4<f32>(0.0);
    return o;
}

@fragment
fn fs_edge() -> FOut {
    var o: FOut;
    o.color = vec4<f32>(s.edge.rgb * s.edge.a, s.edge.a);
    o.glow = vec4<f32>(0.0);
    return o;
}

// ---- vertex dots, one screen-aligned square per instance, depth-tested so dots of
// hidden geometry stay hidden (the "Through" pipeline draws them all)
struct DotIn {
    @location(0) pos: vec3<f32>,
    @location(1) size: f32,
    @location(2) color: vec4<f32>,
};
struct DotOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_dot(@builtin(vertex_index) vi: u32, d: DotIn) -> DotOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0)
    );
    let c = corners[vi];
    var p = g.view_proj * vec4<f32>(d.pos, 1.0);
    p.z = p.z - s.bias.z * p.w;
    p.x = p.x + c.x * d.size * s.view.x * p.w;
    p.y = p.y + c.y * d.size * s.view.y * p.w;
    var o: DotOut;
    o.clip = p;
    o.color = d.color;
    return o;
}

@fragment
fn fs_dot(i: DotOut) -> FOut {
    var o: FOut;
    o.color = vec4<f32>(i.color.rgb * i.color.a, i.color.a);
    o.glow = vec4<f32>(0.0);
    return o;
}
