// Light preview: siren playback + light-ID preview. Emissive pass re-draws the
// vehicle_lightsemissive triangles with the colour of their channel (lit) or a dark lens (unlit);
// corona pass adds discs at the siren bones. Own shader so scene.wgsl stays as is.
// A lit lens glows in the colour of its own texture; the colour of its channel is for lenses without one.
// A siren's lens is grown and turned about its origin; a glow may face a direction of its own.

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
    params: vec4<f32>,         // depth pull, off-lens level, extra corona pull (world), cosine of full glow
    lens: array<vec4<f32>, 128>, // per siren: origin + scale; cosine, sine of its heading
    look: vec4<f32>, // strength of the glow (View > Light preview), -, -, -
};
@group(1) @binding(0) var<uniform> u: LightU;
@group(2) @binding(0) var diffuse_tex: texture_2d<f32>;
@group(2) @binding(1) var diffuse_samp: sampler;

// A dark texel of a lit lens is brightened GAIN times, a bright one less and never to more than TOP. So a
// dark tail lamp is seen to be on and a bright lens still shows its texture and is no flat patch.
const GAIN: f32 = 8.0;
const TOP: f32 = 0.75;
// The brightest texels of a lens (its LEDs) burn hotter, up to CORE times; from CORE_FROM on
const CORE: f32 = 5.0;
const CORE_FROM: f32 = 0.45;
const CORE_FULL: f32 = 0.95;
// and lean towards the next lighter colour, as a lamp does: blue to cyan, red to orange. Not towards white or pink.
const SPILL: f32 = 0.22;
// how much deeper than the texture the colour of the rest gets
const RICH: f32 = 0.6;
// Part of that light that goes into the halo, and the strength of the glow discs. More, and the light of lenses side by
// side melts into one blob.
const HALO: f32 = 0.13;
const DISC: f32 = 0.16;

// as in scene.wgsl, half as much: the blue of a lamp is lighter than the pure blue of the screen, which looks violet
fn lamp(c: vec3<f32>) -> vec3<f32> {
    let blue = max(c.b - max(c.r, c.g), 0.0);
    return c + blue * vec3<f32>(0.02, 0.13, 0.0);
}

struct FOut {
    @location(0) color: vec4<f32>,
    @location(1) glow: vec4<f32>,
};

struct EOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) ch: u32,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>, // brightness painted on the lens, 1 = has a texture
};

@vertex
fn vs_emit(@location(0) pos: vec3<f32>, @location(1) ch: u32, @location(2) uv: vec2<f32>, @location(3) color: vec4<f32>) -> EOut {
    var o: EOut;
    var p = pos;
    if (ch >= 32u) {
        let k = min(ch - 32u, 63u) * 2u;
        let a = u.lens[k];
        let r = u.lens[k + 1u];
        let d = (pos - a.xyz) * a.w;
        p = a.xyz + vec3<f32>(r.x * d.x + r.y * d.z, d.y, r.x * d.z - r.y * d.x);
    }
    var c = g.view_proj * vec4<f32>(p, 1.0);
    c.z = c.z - u.params.x * c.w;
    o.clip = c;
    o.ch = ch;
    o.uv = uv;
    o.color = color;
    return o;
}

@fragment
fn fs_emit(in: EOut) -> FOut {
    let c = u.ch[min(in.ch, 95u)];
    let t = textureSample(diffuse_tex, diffuse_samp, in.uv);
    // View > Textures off: as a lens without a texture
    let textured = in.color.a > 0.5 && g.misc.w > 0.5;
    if (textured && t.a < 0.02) { discard; }
    var o: FOut;
    var rgb = c.rgb;
    var a = 1.0;
    if (textured) {
        rgb = t.rgb * in.color.rgb;
        a = t.a;
    }
    if (c.w > 0.0) {
        // a red or a blue has one colour channel where a white lamp has three: some more halo to look as strong
        let top = max(rgb.r, max(rgb.g, rgb.b));
        let pure = 1.0 - dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722)) / max(top, 1e-4);
        let gain = GAIN * (0.6 + 0.4 * c.w);
        let deep = max(mix(vec3<f32>(dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722))), rgb, 1.0 + RICH * pure), vec3<f32>(0.0));
        let hot = smoothstep(CORE_FROM, CORE_FULL, top);
        let e = lamp(mix(deep, rgb, hot)) * gain / (1.0 + gain * top / TOP) * (1.0 + (CORE - 1.0) * hot) + vec3<f32>(0.25, 1.0, 0.25) * SPILL * hot * hot * pure;
        let h = e * HALO * c.w * (1.0 + 0.6 * pure) * u.look.x;
        o.color = vec4<f32>(e * a, a);
        o.glow = vec4<f32>(h * a, a);
    } else if (textured) {
        o.color = vec4<f32>(rgb * u.params.y * 10.0 * a, a);
        o.glow = vec4<f32>(0.0, 0.0, 0.0, a);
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
fn vs_corona(@builtin(vertex_index) vi: u32, @location(0) pos_size: vec4<f32>, @location(1) color: vec4<f32>, @location(2) dir_pull: vec4<f32>) -> COut {
    var corners = array<vec2<f32>, 6>(vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let k = corners[vi];
    let to_cam = normalize(g.cam_pos.xyz - pos_size.xyz);
    var n = to_cam;
    var strength = 1.0;
    if (dot(dir_pull.xyz, dir_pull.xyz) > 0.25) {
        // faces its own direction: gone from behind and edge-on (siren_motion::glow_strength)
        n = dir_pull.xyz;
        strength = smoothstep(0.0, u.params.w, dot(n, to_cam));
    }
    var up0 = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(n.y) > 0.95) { up0 = vec3<f32>(0.0, 0.0, 1.0); }
    let right = normalize(cross(up0, n));
    let up = cross(n, right);
    let p = pos_size.xyz + (right * k.x + up * k.y) * pos_size.w;
    // pulled towards the camera in depth only, so its size on screen stays the same
    let eye = g.cam_pos.xyz - p;
    let dist = length(eye);
    let near = g.view_proj * vec4<f32>(p + eye / dist * min(dir_pull.w + u.params.z, dist * 0.9), 1.0);
    var o: COut;
    o.clip = g.view_proj * vec4<f32>(p, 1.0);
    o.clip.z = near.z / near.w * o.clip.w;
    o.uv = k;
    o.color = vec4<f32>(color.rgb, color.w * strength);
    return o;
}

@fragment
fn fs_corona(in: COut) -> FOut {
    let r2 = dot(in.uv, in.uv);
    let a = exp(-r2 * 4.0) * (1.0 - smoothstep(0.8, 1.0, r2)) + 0.6 * exp(-r2 * 40.0);
    let e = in.color.rgb * in.color.w * a * DISC * u.look.x;
    var o: FOut;
    o.color = vec4<f32>(e, 0.0);
    o.glow = vec4<f32>(e * 0.7, 0.0);
    return o;
}
