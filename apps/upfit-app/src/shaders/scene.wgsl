// Main scene shaders: background, meshes (opaque / blended glass+ghost), ground grid.
// All lighting is in linear space into an Rgba16Float MSAA target; target 1 collects emissive
// glow for the bloom pass.

struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,     // xyz eye, w = scene radius
    key_dir: vec4<f32>,     // direction TO the key light
    fill_dir: vec4<f32>,    // direction TO the fill light
    grid: vec4<f32>,        // minor spacing, ground y, extent radius, enabled
    grid_center: vec4<f32>, // x, z
    misc: vec4<f32>,        // ghost alpha, glow enabled, vertex colours on, textures on
    vcol: vec4<f32>,        // channel view mode (0 off, 1 RGB, 2 R, 3 G, 4 B, 5 A grey, 6 A light IDs)
    brush: vec4<f32>,       // vertex-paint brush: world centre xyz, radius (<= 0 hidden)
    grid_u: vec4<f32>,      // view-plane grid u axis (ortho views)
    grid_v: vec4<f32>,      // view-plane grid v axis
    grid_o: vec4<f32>,      // plane origin xyz, w = 1 view-plane grid / 0 ground grid
    // theme: background top, bottom, grid (w = 1: the two built-in greys), wire,
    // selected mesh, accent, axes X / Y / Z
    th: array<vec4<f32>, 9>,
    // light preview: number of cast lights, strength of the view's own lamps; the ground: centre
    // xyz, radius; the lights
    cast_n: vec4<f32>,
    ground: vec4<f32>,
    casts: array<Cast, 16>,
};
// one light of a siren (siren_cast::Cast)
struct Cast {
    pos: vec4<f32>,   // where it comes from, reach
    color: vec4<f32>, // linear rgb x strength, falloff exponent
    dir: vec4<f32>,   // where it points
    cone: vec4<f32>,  // cosines: full strength, nothing
};
@group(0) @binding(0) var<uniform> g: Globals;

struct DrawU {
    color: vec4<f32>,     // linear rgb, alpha
    emissive: vec4<f32>,  // linear rgb, strength
    params: vec4<f32>,    // gloss, selected (1 node / 2 material), ghost, glass
    extra: vec4<f32>,     // has diffuse texture, cutout, -, -
    tint: vec4<f32>,      // diffuse multiplier, UV channel of the diffuse map (1 or 2)
    detail: vec4<f32>,    // has normal map, has spec map, placeholder diffuse, bumpiness
    spec: vec4<f32>,      // spec map intensity mask rgb, specular intensity multiplier
    highlight: vec4<f32>, // colour of the highlight (selected = 2), 1 = use it
};
@group(1) @binding(0) var<uniform> d: DrawU;
@group(2) @binding(0) var diffuse_tex: texture_2d<f32>;
@group(2) @binding(1) var diffuse_samp: sampler;
@group(2) @binding(2) var normal_tex: texture_2d<f32>;
@group(2) @binding(3) var spec_tex: texture_2d<f32>;

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) nrm: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) uv2: vec2<f32>,
};
struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) wpos: vec3<f32>,
    @location(1) nrm: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) dif: vec2<f32>, // UV of the diffuse map
};
struct FOut {
    @location(0) color: vec4<f32>,
    @location(1) glow: vec4<f32>,
};

// a glass texel at or above this texture alpha is solid (the black frit border, black
// trim drawn with a glass shader): drawn in the opaque pass, hides what is behind it
const GLASS_SOLID: f32 = 0.96;
// how much the texture of a lens is brightened while the light preview is off
const EMIT_TEX: f32 = 1.6;
// How much light of the sirens the colour of the car's surfaces takes. Less than the ground: white paint
// stays white and gets a soft tint, the highlights on it are not weakened. By eye.
const PAINT: f32 = 0.4;
// ... and how much of the other colours a strong light takes away there: white paint is near the top of the scale, so
// added light alone would not show on it. By eye.
const TINT: f32 = 0.5;
// the stage of the light preview: background and floor (linear)
const STAGE_BACK: vec3<f32> = vec3<f32>(0.0009, 0.0012, 0.0018);
const STAGE_FLOOR: vec3<f32> = vec3<f32>(0.0116, 0.0168, 0.0319);

@vertex
fn vs_mesh(v: VIn) -> VOut {
    var o: VOut;
    o.clip = g.view_proj * vec4<f32>(v.pos, 1.0);
    o.wpos = v.pos;
    o.nrm = v.nrm;
    o.uv = v.uv;
    o.dif = select(v.uv, v.uv2, d.tint.w > 1.5);
    o.color = v.color;
    return o;
}

fn lit(base: vec3<f32>, n: vec3<f32>, v: vec3<f32>, gloss: f32, wpos: vec3<f32>) -> vec3<f32> {
    return tinted(lit_k(base, n, v, gloss, 1.0), base, n, v, gloss, 1.0, wpos);
}

// light of siren light `i` that arrives at `wpos`, and where it comes from (siren_cast::arrives has the
// same without the angle to the surface)
struct Arrives { rgb: vec3<f32>, l: vec3<f32> };
fn cast_at(i: u32, wpos: vec3<f32>) -> Arrives {
    var o: Arrives;
    o.rgb = vec3<f32>(0.0);
    let to = g.casts[i].pos.xyz - wpos;
    let q = dot(to, to) / (g.casts[i].pos.w * g.casts[i].pos.w);
    if (q >= 1.0 || q <= 0.0) { return o; }
    o.l = normalize(to);
    let cone = g.casts[i].cone;
    let edge = clamp((-dot(o.l, g.casts[i].dir.xyz) - cone.y) / (cone.x - cone.y), 0.0, 1.0);
    if (edge <= 0.0) { return o; }
    // no visible border where the cone ends
    let soft = edge * edge * (3.0 - 2.0 * edge);
    o.rgb = lamp(g.casts[i].color.rgb) * pow(1.0 - q, g.casts[i].color.w) * soft;
    return o;
}

// A pure blue of the screen looks violet on the ground and on paint; the blue of a lamp is a lighter one. A
// little of the neighbouring colours goes with a pure blue or red, white and mixed colours stay. By eye.
fn lamp(c: vec3<f32>) -> vec3<f32> {
    let blue = max(c.b - max(c.r, c.g), 0.0);
    let red = max(c.r - max(c.g, c.b), 0.0);
    return c + blue * vec3<f32>(0.08, 0.3, 0.0) + red * vec3<f32>(0.0, 0.04, 0.0);
}

// the lights of the sirens on a surface: its colour, and the same highlight as `lit_k` gives the key light
fn cast_on(base: vec3<f32>, n: vec3<f32>, v: vec3<f32>, gloss: f32, ksm: f32, wpos: vec3<f32>) -> vec3<f32> {
    var c = vec3<f32>(0.0);
    let p = mix(12.0, 220.0, gloss);
    let ks = mix(0.03, 0.55, gloss) * (p + 8.0) / 64.0 * ksm;
    for (var i = 0u; i < u32(g.cast_n.x); i++) {
        let a = cast_at(i, wpos);
        let nl = dot(n, a.l);
        if (nl > 0.0) {
            c += a.rgb * nl * (base + vec3<f32>(ks * pow(max(dot(n, normalize(a.l + v)), 0.0), p)));
        }
    }
    return c;
}

// the car's surface `c` in the light of the sirens (cast_on)
fn tinted(c: vec3<f32>, base: vec3<f32>, n: vec3<f32>, v: vec3<f32>, gloss: f32, ksm: f32, wpos: vec3<f32>) -> vec3<f32> {
    let l = cast_on(vec3<f32>(1.0), n, v, 0.0, 0.0, wpos);
    let top = max(l.r, max(l.g, l.b));
    if (top <= 0.0) { return c; }
    let w = TINT * top / (top + 1.0);
    return c * mix(vec3<f32>(1.0), l / top, w) + cast_on(base * PAINT, n, v, gloss, ksm, wpos);
}

// `ksm` scales the specular highlight (the material's specular map)
fn lit_k(base: vec3<f32>, n: vec3<f32>, v: vec3<f32>, gloss: f32, ksm: f32) -> vec3<f32> {
    let up = n.y * 0.5 + 0.5;
    let hemi = mix(vec3<f32>(0.075, 0.070, 0.065), vec3<f32>(0.27, 0.30, 0.35), up);
    let key_col = vec3<f32>(1.0, 0.96, 0.90) * 1.45;
    let fill_col = vec3<f32>(0.50, 0.60, 0.80) * 0.55;
    let kd = max(dot(n, g.key_dir.xyz), 0.0);
    let fd = max(dot(n, g.fill_dir.xyz), 0.0);
    var c = base * (hemi + key_col * kd + fill_col * fd);
    // Blinn-Phong spec driven by per-material gloss, energy-ish normalised
    let p = mix(12.0, 220.0, gloss);
    let ks = mix(0.03, 0.55, gloss) * (p + 8.0) / 64.0 * ksm;
    let hk = normalize(g.key_dir.xyz + v);
    let hf = normalize(g.fill_dir.xyz + v);
    c += key_col * ks * pow(max(dot(n, hk), 0.0), p) * kd;
    c += fill_col * ks * 0.6 * pow(max(dot(n, hf), 0.0), p) * fd;
    // Fresnel rim / sky reflection
    let ndv = max(dot(n, v), 0.0);
    let fr = pow(1.0 - ndv, 5.0);
    c += vec3<f32>(0.42, 0.47, 0.55) * fr * mix(0.08, 0.55, gloss) * min(ksm, 1.5);
    return c * g.cast_n.y;
}

// tangent-space normal map without stored tangents (screen-space derivatives of the
// position and UV give the tangent frame per pixel). `tn` = the decoded map normal (xy scaled by
// the material's bumpiness).
fn perturb(n: vec3<f32>, p: vec3<f32>, uv: vec2<f32>, tn: vec3<f32>) -> vec3<f32> {
    let dp1 = dpdx(p);
    let dp2 = dpdy(p);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    let t = dp2perp * duv1.x + dp1perp * duv2.x;
    let b = dp2perp * duv1.y + dp1perp * duv2.y;
    let m = max(dot(t, t), dot(b, b));
    if (m < 1e-20) { return n; }
    let inv = inverseSqrt(m);
    // GTA / DirectX maps: green points down the texture (v grows downwards) -> -b
    let r = t * inv * tn.x - b * inv * tn.y + n * tn.z;
    return normalize(r);
}

// decode a normal map texel (rg, z rebuilt; BC5 / DXT5 / RGBA all carry x,y in rg)
fn decode_normal(t: vec4<f32>, bump: f32) -> vec3<f32> {
    var xy = t.rg * 2.0 - vec2<f32>(1.0);
    xy = xy * bump;
    let z = sqrt(max(1.0 - dot(xy, xy), 0.04));
    return normalize(vec3<f32>(xy, z));
}

fn view_normal(nrm: vec3<f32>, wpos: vec3<f32>) -> vec4<f32> {
    let v = normalize(g.cam_pos.xyz - wpos);
    var n = normalize(nrm);
    // Two-sided lighting: ZModeler's X-mirror flips winding/normals on some parts.
    if (dot(n, v) < 0.0) { n = -n; }
    return vec4<f32>(n, 0.0);
}

fn selection(c: vec3<f32>, ndv: f32) -> vec3<f32> {
    if (g.cast_n.z > 0.5) { return c; } // the stage shows no selection
    let rim = pow(1.0 - ndv, 2.0);
    if (d.params.y > 1.5) {
        // material highlight: accent blue, or the colour an add-on asked for
        let hl = mix(g.th[5].rgb, d.highlight.rgb, d.highlight.a);
        return mix(c, hl * 0.5, 0.35) + hl * rim * 1.1;
    }
    return mix(c, g.th[4].rgb * 0.55, 0.28) + g.th[4].rgb * rim * 0.9;
}

// Diffuse map (sRGB texture -> linear) x tint, else the heuristic colour; optional vertex colours.
// Sampled unconditionally (a 1x1 white texture is bound for untextured materials) to keep
// derivatives in uniform control flow.
fn base_color(uv: vec2<f32>, vcol: vec4<f32>) -> vec4<f32> {
    let t = textureSample(diffuse_tex, diffuse_samp, uv);
    var c = vec4<f32>(d.color.rgb, 1.0);
    // extra.x 2 = a preview texture (AO bake) shown even with textures switched off
    if (d.extra.x > 1.5 || (d.extra.x > 0.5 && g.misc.w > 0.5)) {
        c = vec4<f32>(t.rgb * d.tint.rgb, t.a);
    }
    if (g.misc.z > 0.5) {
        c = vec4<f32>(c.rgb * vcol.rgb, c.a);
    }
    return c;
}

// ---------------------------------------------------------------- vertex colour views
fn srgb_to_lin(v: f32) -> f32 {
    if (v <= 0.04045) { return v / 12.92; }
    return pow((v + 0.055) / 1.055, 2.4);
}
// inverse of post.wgsl's highlight shoulder, so the composite shows the exact byte value
fn unshoulder(t: f32) -> f32 {
    let k = 0.72;
    if (t <= k) { return t; }
    let y = min(t, 0.998) - k;
    return k + y / (1.0 - y / (1.0 - k));
}
fn show(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(unshoulder(srgb_to_lin(c.r)), unshoulder(srgb_to_lin(c.g)), unshoulder(srgb_to_lin(c.b)));
}
// GTA V vehicle light IDs 0..18 (Colour0 alpha on vehicle_lightsemissive), sRGB; same table as
// vertex_paint::LIGHT_ID_PALETTE
fn light_id_colour(a: u32) -> vec3<f32> {
    var p = array<vec3<f32>, 19>(
        vec3<f32>(0.75, 0.75, 0.75), vec3<f32>(1.00, 0.92, 0.47), vec3<f32>(1.00, 0.78, 0.00),
        vec3<f32>(0.90, 0.16, 0.16), vec3<f32>(0.59, 0.08, 0.16), vec3<f32>(1.00, 0.55, 0.00),
        vec3<f32>(1.00, 0.71, 0.39), vec3<f32>(0.75, 0.35, 0.00), vec3<f32>(1.00, 0.39, 0.55),
        vec3<f32>(0.78, 0.00, 0.78), vec3<f32>(0.47, 0.00, 0.63), vec3<f32>(1.00, 0.00, 0.35),
        vec3<f32>(0.94, 0.94, 1.00), vec3<f32>(0.59, 0.78, 1.00), vec3<f32>(0.00, 0.78, 0.47),
        vec3<f32>(0.47, 0.90, 0.24), vec3<f32>(0.00, 0.67, 0.78), vec3<f32>(0.16, 0.35, 1.00),
        vec3<f32>(0.71, 0.55, 1.00));
    if (a <= 18u) { return p[a]; }
    // not a light ID: dim grey of the value
    return vec3<f32>(0.12 + 0.18 * f32(a) / 255.0);
}
fn vcol_view(c: vec4<f32>) -> vec3<f32> {
    let m = u32(g.vcol.x + 0.5);
    switch m {
        case 1u: { return show(c.rgb); }
        case 2u: { return show(vec3<f32>(c.r)); }
        case 3u: { return show(vec3<f32>(c.g)); }
        case 4u: { return show(vec3<f32>(c.b)); }
        case 5u: { return show(vec3<f32>(c.a)); }
        default: { return show(light_id_colour(u32(round(c.a * 255.0)))); }
    }
}
// world-space brush ring + soft disc
fn brush_overlay(c: vec3<f32>, wpos: vec3<f32>) -> vec3<f32> {
    let r = g.brush.w;
    if (r <= 0.0) { return c; }
    let d = distance(wpos, g.brush.xyz);
    let w = r * 0.035;
    let ring = 1.0 - smoothstep(0.0, w, abs(d - r));
    let edge = 1.0 - smoothstep(w, w * 2.2, abs(d - r));
    let inner = (1.0 - smoothstep(r * 0.96, r, d)) * 0.18;
    let dot_ = 1.0 - smoothstep(0.0, w, d - r * 0.04);
    var col = mix(c, g.th[4].rgb * 0.6, inner);
    col = mix(col, vec3<f32>(0.0), edge * 0.85);
    return mix(col, g.th[4].rgb * 1.4, max(ring, dot_));
}

@fragment
fn fs_opaque(in: VOut) -> FOut {
    if (g.vcol.x > 0.5) {
        // channel view: unlit, exact byte values (composite skips bloom/vignette)
        var vo: FOut;
        var vc = vcol_view(in.color);
        if (d.params.z > 0.5) { vc = vc * 0.25; }
        vo.color = vec4<f32>(brush_overlay(vc, in.wpos), 1.0);
        vo.glow = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        return vo;
    }
    let n0 = view_normal(in.nrm, in.wpos).xyz;
    let v = normalize(g.cam_pos.xyz - in.wpos);
    let base0 = base_color(in.dif, in.color);
    // detail maps (View > Detail maps, textures on, not glass / decal layers):
    // sampled and differentiated here, in uniform control flow, before any discard
    let nt = textureSample(normal_tex, diffuse_samp, in.uv);
    let stex = textureSample(spec_tex, diffuse_samp, in.uv);
    let np = perturb(n0, in.wpos, in.uv, decode_normal(nt, d.detail.w));
    let det = g.vcol.y > 0.5 && g.misc.w > 0.5 && d.params.w < 0.5 && d.extra.w < 0.5;
    var n = n0;
    var ksm = 1.0;
    var base = base0;
    if (det) {
        if (d.detail.x > 0.5) { n = np; }
        if (d.detail.y > 0.5) {
            // intensity from the map's channels the shader's specMapIntMask selects, x the
            // material's specularIntensityMult; 2x so a mid-grey map keeps today's strength
            ksm = clamp(dot(stex.rgb, d.spec.rgb), 0.0, 1.0) * d.spec.w * 2.0;
        }
        if (d.detail.z > 0.5) {
            // a placeholder diffuse (vehshare black.dds 4x4) means "black trim" in the game and
            // in ZModeler (screenshot zmod_interior_CORRECT.png: near-black, grain from the spec
            // map): keep it dark but not zero, so the normal map's relief still shows
            base = vec4<f32>(max(base0.rgb, vec3<f32>(0.035)), base0.a);
        }
    }
    if (d.extra.y > 0.5 && d.extra.x > 0.5 && g.misc.w > 0.5 && base.a < 0.35) {
        discard;
    }
    // glass in the opaque pass = only its solid texels (the rest is blended later);
    // a decal / badge layer (extra.w): its solid texels, or all of it with textures off
    let texd = d.extra.x > 0.5 && g.misc.w > 0.5;
    if (d.params.w > 0.5 && (!texd || base.a < GLASS_SOLID)) {
        discard;
    }
    if (d.extra.w > 0.5 && texd && base.a < GLASS_SOLID) {
        discard;
    }
    var c = tinted(lit_k(base.rgb, n, v, d.params.x, ksm), base.rgb, n, v, d.params.x, ksm, in.wpos);
    var glow = vec3<f32>(0.0);
    if (d.emissive.a > 0.0) {
        var e = d.emissive.rgb * d.emissive.a;
        if (d.extra.x > 0.5 && g.misc.w > 0.5) {
            // a lens glows in the colour of its own texture; the name-derived colour (cream for most
            // lamps, so tail lamps looked like headlights) is for lenses without one
            e = base.rgb * d.emissive.a * EMIT_TEX;
        }
        c = c * 0.35 + e * 2.2;
        glow = e * g.misc.y;
    }
    if (d.params.y > 0.5) {
        c = selection(c, max(dot(n, v), 0.0));
    }
    // disabled node (visible, not selectable): greyed and darker
    if (d.params.z > 0.1 && d.params.z < 0.5) {
        let grey = dot(c, vec3<f32>(0.30, 0.59, 0.11));
        // fully grey, clamped dark (a white body used to stay near white after the
        // tone curve) and a subtle diagonal hatch in screen space, so "disabled" reads at a
        // glance without hiding the shape (the shading still shows through)
        let g2 = min(grey, 0.9) * 0.16 + 0.015;
        let k = in.clip.x + in.clip.y;
        let hatch = 1.0 - smoothstep(0.0, 1.2, abs(fract(k / 9.0) - 0.5) * 9.0 - 0.6);
        c = vec3<f32>(g2) * mix(1.0, 0.45, hatch);
    }
    // a stock part the mod-kit wizard will hide: the disabled look (darkened, hatched)
    // in a red tint with bolder stripes the other way, so "this goes away" reads at a glance
    if (d.extra.z > 0.5) {
        let grey = dot(c, vec3<f32>(0.30, 0.59, 0.11));
        let g2 = min(grey, 0.9) * 0.22 + 0.03;
        let k = in.clip.x - in.clip.y;
        let hatch = 1.0 - smoothstep(0.0, 1.2, abs(fract(k / 10.0) - 0.5) * 10.0 - 1.6);
        c = mix(vec3<f32>(g2 * 1.35, g2 * 0.55, g2 * 0.5), vec3<f32>(0.62, 0.07, 0.04), hatch * 0.9);
    }
    c = brush_overlay(c, in.wpos);
    var o: FOut;
    o.color = vec4<f32>(c, 1.0);
    o.glow = vec4<f32>(glow, 1.0);
    return o;
}

// Blended pass (premultiplied alpha): glass and isolate-ghosts. Depth test on, write off.
@fragment
fn fs_blend(in: VOut) -> FOut {
    let n = view_normal(in.nrm, in.wpos).xyz;
    let v = normalize(g.cam_pos.xyz - in.wpos);
    let ndv = max(dot(n, v), 0.0);
    let fr = pow(1.0 - ndv, 4.0);
    var o: FOut;
    o.glow = vec4<f32>(0.0);
    if (d.params.z > 0.5) {
        // ghost
        let a = g.misc.x + fr * 0.07;
        let c = vec3<f32>(0.40, 0.46, 0.58) * (0.5 + 0.8 * fr);
        o.color = vec4<f32>(c * a, a);
        return o;
    }
    if (d.extra.w > 0.5) {
        // decal / badge layer: the see-through texels of its texture, lit, over the
        // surface under it (solid texels were drawn by the opaque pass)
        let texd = d.extra.x > 0.5 && g.misc.w > 0.5;
        let t = base_color(in.dif, in.color);
        if (!texd || t.a >= GLASS_SOLID || t.a < 0.004) {
            discard;
        }
        var lc = lit(t.rgb, n, v, d.params.x, in.wpos);
        if (d.emissive.a > 0.0) {
            // same emission as fs_opaque, faded with the texel's alpha
            let e = t.rgb * d.emissive.a * EMIT_TEX;
            lc = lc * 0.35 + e * 2.2;
            o.glow = vec4<f32>(e * g.misc.y * t.a, t.a);
        }
        if (d.params.y > 0.5) {
            lc = selection(lc, ndv);
        }
        o.color = vec4<f32>(lc * t.a, t.a);
        return o;
    }
    // glass: tinted transmission + strong spec + fresnel reflection
    // a textured glass material takes its colour AND its opacity per texel from the
    // diffuse texture (GTA vehglass: alpha ~1 = black frit border, low alpha = clear pane);
    // solid texels were drawn by the opaque pass. Untextured: the name-derived colour / alpha.
    var tint = d.color.rgb;
    var a0 = d.color.a;
    if (d.extra.x > 0.5 && g.misc.w > 0.5) {
        let t = base_color(in.dif, in.color);
        if (t.a >= GLASS_SOLID) {
            discard;
        }
        tint = t.rgb;
        a0 = t.a;
    }
    let a = clamp(a0 + fr * 0.45, 0.0, 0.95);
    var c = tint * (0.25 + 0.75 * max(dot(n, g.key_dir.xyz), 0.0)) * a;
    let hk = normalize(g.key_dir.xyz + v);
    c += vec3<f32>(1.0, 0.97, 0.92) * 1.6 * pow(max(dot(n, hk), 0.0), 180.0);
    c += vec3<f32>(0.42, 0.47, 0.55) * fr * 0.5;
    c = c * g.cast_n.y;
    // the lights of the sirens, as the key light above: a little on the tint, and a highlight
    for (var i = 0u; i < u32(g.cast_n.x); i++) {
        let l = cast_at(i, in.wpos);
        let nl = dot(n, l.l);
        if (nl > 0.0) {
            c += l.rgb * nl * (tint * a * 0.75 + vec3<f32>(1.1 * pow(max(dot(n, normalize(l.l + v)), 0.0), 180.0)));
        }
    }
    if (d.params.y > 0.5) {
        c = selection(c, ndv);
    }
    o.color = vec4<f32>(c, a);
    return o;
}

// ---------------------------------------------------------------- background
struct FsOut2 {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> FsOut2 {
    var o: FsOut2;
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    o.clip = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 1.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}

@fragment
fn fs_background(in: FsOut2) -> FOut {
    let top = g.th[0].rgb;
    let bot = g.th[1].rgb;
    let c = select(mix(top, bot, clamp(in.uv.y, 0.0, 1.0)) * g.cast_n.y, STAGE_BACK, g.cast_n.z > 0.5);
    var o: FOut;
    o.color = vec4<f32>(c, 1.0);
    o.glow = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    return o;
}

// ---------------------------------------------------------------- grid
struct GridOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) wp: vec3<f32>,
};

@vertex
fn vs_grid(@builtin(vertex_index) i: u32) -> GridOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let c = corners[i] * g.grid.z + g.grid_center.xy;
    var wp = vec3<f32>(c.x, g.grid.y, c.y);
    if (g.grid_o.w > 0.5) {
        // orthographic view - the grid square lies in the view plane behind the model
        wp = g.grid_o.xyz + g.grid_u.xyz * c.x + g.grid_v.xyz * c.y;
    }
    var o: GridOut;
    o.clip = g.view_proj * vec4<f32>(wp, 1.0);
    o.wp = wp;
    return o;
}

// ---------------------------------------------------------------- ground of the light preview
// A plain, matt, dark surface that fades out around the car, so that the light of the sirens falls on something.
// The light of the sirens shows more strongly on it than the lamps of the view do: the pools of light are
// what tells which way a light points. Chosen by eye.
const POOL: f32 = 0.5;
const POOL_TOP: f32 = 0.55;

@vertex
fn vs_ground(@builtin(vertex_index) i: u32) -> GridOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let c = corners[i] * g.ground.w;
    var o: GridOut;
    o.wp = g.ground.xyz + vec3<f32>(c.x, 0.0, c.y);
    o.clip = g.view_proj * vec4<f32>(o.wp, 1.0);
    return o;
}

@fragment
fn fs_ground(in: GridOut) -> FOut {
    let v = normalize(g.cam_pos.xyz - in.wp);
    let r = distance(in.wp.xz, g.ground.xz) / g.ground.w;
    let stage = g.cast_n.z > 0.5;
    let a = 1.0 - smoothstep(select(0.35, 0.7, stage), 1.0, r);
    let n = vec3<f32>(0.0, 1.0, 0.0);
    let own = select(lit_k(vec3<f32>(0.10), n, v, 0.0, 1.0), STAGE_FLOOR, stage);
    // several lights on one spot run into POOL_TOP together, not into a flat sheet of full colour
    let l = cast_on(vec3<f32>(POOL), n, v, 0.0, 0.0, in.wp);
    let c = own + l / (1.0 + max(l.r, max(l.g, l.b)) / POOL_TOP);
    var o: FOut;
    o.color = vec4<f32>(c * a, a);
    o.glow = vec4<f32>(0.0, 0.0, 0.0, a);
    return o;
}

// world axis colour of a unit axis (X red, Y green, Z blue)
fn axis_colour(a: vec3<f32>) -> vec3<f32> {
    return abs(a.x) * g.th[6].rgb + abs(a.y) * g.th[7].rgb + abs(a.z) * g.th[8].rgb;
}

// view-plane grid of the orthographic views (no radial fade: it fills the view)
fn ortho_grid(wp: vec3<f32>) -> FOut {
    let s = g.grid.x;
    let p = vec2<f32>(dot(wp, g.grid_u.xyz), dot(wp, g.grid_v.xyz));
    let minor = grid_line(p / s);
    let major = grid_line(p / (s * 10.0));
    var col = g.th[2].rgb;
    var a = max(minor * 0.16, major * 0.42);
    let wu = fwidth(p.y) * 1.2;
    let wv = fwidth(p.x) * 1.2;
    let au = 1.0 - min(abs(p.y) / max(wu, 1e-6), 1.0);
    let av = 1.0 - min(abs(p.x) / max(wv, 1e-6), 1.0);
    if (au > 0.01) { col = mix(col, axis_colour(g.grid_u.xyz), au); a = max(a, au * 0.85); }
    if (av > 0.01) { col = mix(col, axis_colour(g.grid_v.xyz), av); a = max(a, av * 0.85); }
    a = a * g.grid.w;
    var o: FOut;
    o.color = vec4<f32>(col * a, a);
    o.glow = vec4<f32>(0.0);
    return o;
}

fn grid_line(coord: vec2<f32>) -> f32 {
    let w = fwidth(coord);
    let gl = abs(fract(coord - 0.5) - 0.5) / max(w, vec2<f32>(1e-6));
    let l = 1.0 - min(min(gl.x, gl.y), 1.0);
    // fade lines that get denser than ~3px apart (moire)
    let density = max(w.x, w.y);
    return l * (1.0 - smoothstep(0.15, 0.45, density));
}

@fragment
fn fs_grid(in: GridOut) -> FOut {
    if (g.grid_o.w > 0.5) {
        return ortho_grid(in.wp);
    }
    let s = g.grid.x;
    let p = in.wp.xz;
    let minor = grid_line(p / s);
    let major = grid_line(p / (s * 10.0));
    let r = length(p - g.grid_center.xy);
    let fade = 1.0 - smoothstep(g.grid.z * 0.35, g.grid.z, r);
    var col = select(g.th[2].rgb, vec3<f32>(0.13, 0.14, 0.16), g.th[2].w > 0.5);
    var a = max(minor * 0.10, major * 0.26);
    // axis lines: X (red) runs along z=0, Z (blue) along x=0
    let wx = fwidth(p.y) * 1.2;
    let wz = fwidth(p.x) * 1.2;
    let ax = 1.0 - min(abs(p.y) / max(wx, 1e-6), 1.0);
    let az = 1.0 - min(abs(p.x) / max(wz, 1e-6), 1.0);
    if (ax > 0.01) { col = mix(col, g.th[6].rgb, ax); a = max(a, ax * 0.85); }
    if (az > 0.01) { col = mix(col, g.th[8].rgb, az); a = max(a, az * 0.85); }
    a = a * fade * g.grid.w;
    var o: FOut;
    o.color = vec4<f32>(col * a, a);
    o.glow = vec4<f32>(0.0);
    return o;
}

// ---------------------------------------------------------------- wireframe views
// Hidden-line wireframe: opaque triangles write depth only (fs_depth_only), then the triangle
// edges are drawn depth-tested, pulled a little towards the camera so they win against their
// own faces.
@vertex
fn vs_wire(v: VIn) -> @builtin(position) vec4<f32> {
    var c = g.view_proj * vec4<f32>(v.pos, 1.0);
    c.z = c.z - 4.0e-5 * c.w;
    return c;
}

@fragment
fn fs_depth_only() -> FOut {
    var o: FOut;
    o.color = vec4<f32>(0.0);
    o.glow = vec4<f32>(0.0);
    return o;
}

@fragment
fn fs_wire() -> FOut {
    var c = g.th[3].rgb;
    if (d.params.y > 1.5) {
        c = mix(g.th[5].rgb, d.highlight.rgb, d.highlight.a) * 0.9 + vec3<f32>(0.05);
    } else if (d.params.y > 0.5) {
        c = g.th[4].rgb * 0.9;
    }
    if (d.params.z > 0.5) {
        c = c * 0.3;
    }
    var o: FOut;
    o.color = vec4<f32>(c, 1.0);
    o.glow = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    return o;
}
