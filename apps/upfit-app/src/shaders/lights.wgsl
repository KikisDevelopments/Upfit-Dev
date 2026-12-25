// Light preview: siren playback + light-ID preview. Emissive pass re-draws the
// vehicle_lightsemissive triangles with the colour of their channel (lit) or a dark lens (unlit);
// corona pass adds camera-facing discs at the siren bones. Own shader so scene.wgsl stays as is.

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

struct LightU {
    ch: array<vec4<f32>, 96>,  // linear rgb, intensity (0 = off)
    params: vec4<f32>,         // depth pull, off-lens level, corona pull (world), -
};
@group(1) @binding(0) var<uniform> u: LightU;

struct FOut {
    @location(0) color: vec4<f32>,
    @location(1) glow: vec4<f32>,
};

struct EOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) ch: u32,
};

@vertex
fn vs_emit(@location(0) pos: vec3<f32>, @location(1) ch: u32) -> EOut {
    var o: EOut;
    var c = g.view_proj * vec4<f32>(pos, 1.0);
    c.z = c.z - u.params.x * c.w;
    o.clip = c;
    o.ch = ch;
    return o;
}

@fragment
fn fs_emit(in: EOut) -> FOut {
    let c = u.ch[min(in.ch, 95u)];
    var o: FOut;
    if (c.w > 0.0) {
        let e = c.rgb * (1.5 + 2.5 * c.w);
        o.color = vec4<f32>(e, 1.0);
        o.glow = vec4<f32>(e * 0.9, 1.0);
    } else {
        // unlit lens: dark, faintly tinted with the channel colour
        o.color = vec4<f32>(vec3<f32>(u.params.y) + c.rgb * 0.06, 1.0);
        o.glow = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return o;
}

struct COut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_corona(@builtin(vertex_index) vi: u32, @location(0) pos_size: vec4<f32>, @location(1) color: vec4<f32>) -> COut {
    var corners = array<vec2<f32>, 6>(vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let k = corners[vi];
    let to_cam = normalize(g.cam_pos.xyz - pos_size.xyz);
    var up0 = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(to_cam.y) > 0.95) { up0 = vec3<f32>(0.0, 0.0, 1.0); }
    let right = normalize(cross(up0, to_cam));
    let up = cross(to_cam, right);
    let centre = pos_size.xyz + to_cam * u.params.z;
    let p = centre + (right * k.x + up * k.y) * pos_size.w;
    var o: COut;
    o.clip = g.view_proj * vec4<f32>(p, 1.0);
    o.uv = k;
    o.color = color;
    return o;
}

@fragment
fn fs_corona(in: COut) -> FOut {
    let r2 = dot(in.uv, in.uv);
    let a = exp(-r2 * 4.0) * (1.0 - smoothstep(0.8, 1.0, r2)) + 0.6 * exp(-r2 * 40.0);
    let e = in.color.rgb * in.color.w * a;
    var o: FOut;
    o.color = vec4<f32>(e, 0.0);
    o.glow = vec4<f32>(e * 0.7, 0.0);
    return o;
}
