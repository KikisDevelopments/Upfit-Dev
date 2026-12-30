//! Where a siren's lens and glow point, and how big the lens is, at one moment of the light preview.
//!
//! An approximation of the game from public guides and Rockstar's own data files; nothing here was compared with the
//! running game. Which rule has a source and which is an assumption stands at each function.
//!
//! All positions are in render space: Y up, the car's nose at -Z, the driver's side (left) at -X. The model's own
//! axes differ between file types, but the flattened scene always has these (see `scene.rs`).

use glam::{Quat, Vec3};
use upfit_meta::carcols::{SirenLight, SirenSetting};

use crate::app::State;
use crate::renderer::CoronaInstance;

/// A glow with `faceCamera` off is at full strength once it is seen from less than about 70 degrees off its
/// direction and gone at 90 (cosine). ASSUMPTION: sources only say that it is "only visible from the preset
/// direction" (modding-forum guide 18), not how it fades.
pub const GLOW_FULL_AT: f32 = 0.35;

/// Radius of a glow disc of `size` 1 against half the diagonal of the car: about as large as a lamp of a light bar, so
/// that the car around it stays readable. ASSUMPTION, by eye: no source gives the unit of `size`.
const GLOW_SIZE: f32 = 0.022;

/// How the lens of one siren is drawn: grown and turned about the siren's origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lens {
    pub pivot: Vec3,
    /// Radians about the car's up axis, + = towards the driver's side, as `delta`.
    pub heading: f32,
    pub scale: f32,
}

impl Default for Lens {
    fn default() -> Self {
        Lens { pivot: Vec3::ZERO, heading: 0.0, scale: 1.0 }
    }
}

impl Lens {
    /// As the vertex shader reads it: origin + scale, cosine + sine.
    pub fn gpu(&self) -> [[f32; 4]; 2] {
        let (s, c) = self.heading.sin_cos();
        [[self.pivot.x, self.pivot.y, self.pivot.z, self.scale], [c, s, 0.0, 0.0]]
    }

    /// Which way the light of this siren points. The lens is turned by the same `heading` ([`Lens::gpu`]); the glow
    /// disc and the cast light both ask here, so none of them can point somewhere else.
    pub fn aim(&self) -> Vec3 {
        direction(self.heading)
    }

    /// The same in Rust (`vs_emit` in `shaders/lights.wgsl`).
    #[cfg(test)]
    pub fn apply(&self, p: Vec3) -> Vec3 {
        self.pivot + Quat::from_rotation_y(self.heading) * ((p - self.pivot) * self.scale)
    }
}

/// What the preview shows of one siren that has a bone.
#[derive(Debug, Clone)]
pub struct Shown {
    pub number: u32,
    pub on: bool,
    pub rotator: bool,
    pub lens: Lens,
    /// Distance of the farthest lens point from the siren's origin, as modelled.
    pub reach: f32,
    pub glow: Option<CoronaInstance>,
    /// where its cast light points
    pub cast: Option<Vec3>,
    /// node of its bone
    pub node: usize,
}

/// Which way a heading points: 0 = nose, + = towards the driver's side.
pub fn direction(heading: f32) -> Vec3 {
    Quat::from_rotation_y(heading) * Vec3::NEG_Z
}

/// Strength of a glow with a direction of its own, seen from `to_camera` (unit vector). 0 from behind and edge-on.
/// The shader does the same for every view (`vs_corona`).
pub fn glow_strength(direction: Vec3, to_camera: Vec3) -> f32 {
    let x = (direction.dot(to_camera) / GLOW_FULL_AT).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Is siren `number` lit? An add-on's stage names the sirens that follow the pattern and the steady ones (`mask`).
pub fn lit(mask: Option<&(std::collections::BTreeSet<u32>, std::collections::BTreeSet<u32>)>, number: u32, r: &SirenLight, t: f32, s: &SirenSetting) -> bool {
    let pattern = || r.lit_at(t, s.sequencer_bpm, s.time_multiplier);
    match mask {
        Some((follow, steady)) => steady.contains(&number) || (follow.contains(&number) && pattern()),
        None => pattern(),
    }
}

/// Brightness that the vertex colour (Colour0) gives a lit lens. A grey dims it: authors fill a lens with 51, 130 or
/// 255 for that (WildFyr docs). Rockstar's own lamps hold other data there, one meaning per channel, and
/// are not dark in the game: a colour that is no grey, and black, count as full. ASSUMPTION: that this tells them apart.
pub fn painted_brightness(c: [u8; 4]) -> u8 {
    if c[0] == c[1] && c[1] == c[2] && c[0] > 0 { c[0] } else { 255 }
}

/// Strength of a lit lens in the light preview, where a lit headlight has 1. Never less than the headlight: the game
/// brightens the light meshes of the whole car by the same setting (`car.defaultlight.*.emissive.on` in
/// visualsettings.dat, modding-forum guide 18). ASSUMPTION: that it rises with `intensity`; the sources say that this
/// is the brightness of the cast light only. It is kept here so that the setting shows.
pub fn lens_strength(intensity: f32) -> f32 {
    1.0 + 0.35 * (1.0 + intensity.clamp(0.0, 10.0)).ln()
}

/// The lens of a siren at time `t`. A paused preview shows a rotator where its turn begins.
pub fn lens(r: &SirenLight, pivot: Vec3, on: bool, playing: bool, t: f32, s: &SirenSetting) -> Lens {
    let heading = if playing { r.heading_at(t, s.sequencer_bpm, s.time_multiplier) } else { r.rest_heading() };
    Lens { pivot, heading, scale: r.lens_scale(on) }
}

/// The glow of a lit siren; `car` = half the diagonal of the car. None when the setting hides it.
///
/// * `size` 0 or `intensity` 0 hide it (fivemad's siren editor docs, Dawnstar docs). In between the look is an
///   ASSUMPTION: no source gives the unit of `size` or the brightness curve.
/// * `faceCamera` on: seen from everywhere (LiveLights' help text). Off: a disc that faces the light's direction.
/// * `pull`: moved that far towards the camera (guide 18, LiveLights); metres are an ASSUMPTION.
pub fn glow(r: &SirenLight, l: &Lens, car: f32, rgb: [f32; 3]) -> Option<CoronaInstance> {
    let (size, power) = (r.corona.size.min(8.0), r.corona.intensity);
    if !(size > 0.0 && power > 1e-3) {
        return None;
    }
    let grow = if size < 1.0 { 1.5 * size } else { 1.0 + 0.5 * size };
    let bright = (0.5 + 0.25 * (1.0 + power).ln()) * power.min(1.0);
    let d = if r.corona.face_camera { Vec3::ZERO } else { l.aim() };
    Some(CoronaInstance {
        pos_size: [l.pivot.x, l.pivot.y, l.pivot.z, car * GLOW_SIZE * grow],
        color: [rgb[0], rgb[1], rgb[2], bright],
        dir_pull: [d.x, d.y, d.z, r.corona.pull.max(0.0)],
    })
}

/// The glow disc of a siren that has a lens to light up: a hint only, as the light around a lens comes from the shape
/// of the lens itself. A siren without a lens keeps the full disc, there is nothing else to see of it.
/// `reach` = size of its lens, 0 = none.
pub fn beside_lens(mut g: CoronaInstance, reach: f32) -> CoronaInstance {
    if reach <= 0.0 {
        return g;
    }
    g.pos_size[3] *= 0.7;
    g.color[3] *= 0.35;
    g
}

/// Script step `motiondump`: per siren with a bone what the last frame showed. `lens` = metres from the siren's
/// origin to the farthest point of the lens as drawn, `glow` = strength of the glow from the active view's camera.
pub fn dump(st: &State) -> String {
    let eye = st.cam.eye();
    let rows: Vec<String> = st
        .lighting
        .motion
        .iter()
        .map(|m| {
            let glow = m.glow.as_ref().map_or(0.0, |g| {
                let (d, p) = (Vec3::from_slice(&g.dir_pull[..3]), Vec3::from_slice(&g.pos_size[..3]));
                if d == Vec3::ZERO { 1.0 } else { glow_strength(d, (eye - p).normalize_or_zero()) }
            });
            let deg = m.lens.heading.to_degrees().rem_euclid(360.0);
            format!("siren{} {}{} heading {deg:.1} scale {:.2} lens {:.4} glow {glow:.2}", m.number, if m.on { "on" } else { "off" }, if m.rotator { " rotator" } else { "" }, m.lens.scale, m.reach * m.lens.scale)
        })
        .collect();
    format!("motiondump: playing {} t {:.3} tris {} [{}]", st.lighting.playing, st.lighting.time, st.lighting.geom_tris, rows.join("; "))
}

/// Degrees about the car's up axis, as `delta`: 0 front, 90 driver's side, 180 rear, 270 the other side.
pub fn degrees(d: Vec3) -> f32 {
    let a = (-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0);
    if a > 359.95 { 0.0 } else { a + 0.0 }
}

/// Script step `aimdump`: one line per siren with a bone, to see on any car what its lights point by.
/// The headings are read back from what was drawn, not calculated again. `-` = not drawn (unlit, hidden or off).
pub fn aim_dump(st: &mut State) -> String {
    let Some(s) = crate::addon_preview::siren_override(st).or_else(|| crate::lighting_panel::sirens(st)) else {
        return "aimdump: the car has no siren setting".into();
    };
    let from = crate::siren_tools::same_as_preset(&s).map_or("none of the game's".into(), |p| format!("the game's setting {} {}", p.id, p.name));
    let mut out = format!("aimdump: setting {} \"{}\", directions as in {from}, playing {}, time {:.3}", s.id, s.name, st.lighting.playing, st.lighting.time);
    let deg = |r: f32| (r.to_degrees() * 10.0).round() / 10.0;
    for m in &st.lighting.motion {
        let Some(r) = s.sirens.get(m.number as usize - 1) else { continue };
        let bone = st.scene.as_ref().and_then(|x| x.nodes.get(m.node)).map_or(0.0, |n| degrees(n.world.transform_vector3(Vec3::NEG_Z)));
        let kind = match (r.flash, r.rotate) {
            (false, true) => "rotator, rotation",
            (true, true) => "flash+rotate, flashiness",
            (true, false) => "flasher, flashiness",
            _ => "steady, flashiness",
        };
        let show = |d: Option<Vec3>| d.map_or("-".into(), |d| if d == Vec3::ZERO { "camera".into() } else { format!("{:.1}", degrees(d)) });
        out += &format!(
            "\naimdump: siren{} {} at {:.2} {:.2} {:.2} bone {bone:.1} | {kind}.delta used {} (flashiness {} rotation {} start {}) | lens {:.1} glow {} cast {}",
            m.number,
            if m.on { "on" } else { "off" },
            m.lens.pivot.x,
            m.lens.pivot.y,
            m.lens.pivot.z,
            deg(r.facing()),
            deg(r.flashiness.delta),
            deg(r.rotation.delta),
            deg(r.rotation.start),
            degrees(m.lens.aim()),
            show(m.glow.as_ref().map(|g| Vec3::from_slice(&g.dir_pull[..3]))),
            show(m.cast),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    const FRONT: Vec3 = Vec3::NEG_Z;
    const LEFT: Vec3 = Vec3::NEG_X;

    fn near(a: Vec3, b: Vec3) {
        assert!(a.distance(b) < 1e-4, "{a} is not {b}");
    }

    fn light(delta: f32) -> SirenLight {
        let mut r = SirenLight::default();
        r.flashiness.delta = delta;
        r
    }

    /// Render space really has the driver's side at -X for a ZModeler file: the scene is mirrored in X.
    #[test]
    fn render_space_axes() {
        let (left, front) = crate::siren_tools::axes(upfit_scene::Space::ZModeler);
        near(left * Vec3::new(-1.0, 1.0, 1.0), LEFT);
        near(front, FRONT);
        let (left, front) = crate::siren_tools::axes(upfit_scene::Space::GltfRightHanded);
        near(left, LEFT);
        near(front, FRONT);
    }

    /// 0 front, +90 driver's side, 180 rear, -90 (= 270 in Rockstar's files) passenger's side.
    #[test]
    fn delta_turns_light_and_lens_the_right_way() {
        let s = SirenSetting::default();
        for (delta, want) in [(0.0, FRONT), (FRAC_PI_2, LEFT), (PI, -FRONT), (-FRAC_PI_2, -LEFT), (4.712389, -LEFT)] {
            let at = Vec3::new(0.4, 1.2, -0.3);
            for playing in [false, true] {
                let l = lens(&light(delta), at, false, playing, 1.7, &s);
                near(direction(l.heading), want);
                // a lens point 10 cm ahead of the siren's origin goes to the side the light faces; height stays
                near(l.apply(at + FRONT * 0.1 + Vec3::Y * 0.02), at + want * 0.1 + Vec3::Y * 0.02);
                near(l.apply(at), at);
            }
        }
    }

    #[test]
    fn a_paused_rotator_rests_and_a_playing_one_turns() {
        let s = SirenSetting { sequencer_bpm: 60, ..Default::default() };
        let mut r = SirenLight { flash: false, rotate: true, scale: false, ..Default::default() };
        r.rotation.sequencer = u32::MAX;
        r.rotation.delta = FRAC_PI_2;
        let at = |playing, t| direction(lens(&r, Vec3::ZERO, true, playing, t, &s).heading);
        near(at(false, 0.0), LEFT);
        near(at(false, 0.6), LEFT);
        near(at(true, 0.25), -FRONT);
        near(at(true, 0.5), -LEFT);
    }

    /// Lens, glow disc and cast light of every kind of light, at rest and playing, point the same way.
    #[test]
    fn lens_glow_and_cast_light_point_the_same_way() {
        let s = SirenSetting { light_offset: 2.0, light_falloff_max: 10.0, light_outer_cone_angle: 70.0, ..Default::default() };
        for (flash, rotate) in [(true, false), (false, false), (false, true), (true, true)] {
            for (fd, rd) in [(0.0, 0.0), (FRAC_PI_2, 0.0), (PI, 0.0), (-FRAC_PI_2, 0.3), (0.0, PI)] {
                for (playing, spot) in [(false, true), (true, true), (true, false)] {
                    let mut r = SirenLight { flash, rotate, light: true, spot_light: spot, intensity: 1.0, ..light(fd) };
                    r.rotation.delta = rd;
                    r.rotation.start = 0.4;
                    r.rotation.speed = 3.0;
                    r.corona.face_camera = false;
                    let l = lens(&r, Vec3::Y, true, playing, 0.7, &s);
                    let lens_way = (l.apply(Vec3::Y + FRONT) - Vec3::Y).normalize();
                    let g = glow(&r, &l, 3.0, [1.0; 3]).unwrap();
                    let c = crate::siren_cast::cast(&r, &s, &l, [1.0; 3]).unwrap();
                    near(Vec3::from_slice(&g.dir_pull[..3]), lens_way);
                    near(Vec3::from_slice(&c.dir[..3]), lens_way);
                    // lightOffset moves the source along the same line
                    let moved = Vec3::from_slice(&c.pos_reach[..3]) - Vec3::Y;
                    near(moved, if spot { lens_way * 2.0 } else { Vec3::ZERO });
                    if !rotate {
                        near(lens_way, direction(fd));
                    }
                }
            }
        }
        assert_eq!([FRONT, LEFT, -FRONT, -LEFT].map(|d| degrees(d).round()), [0.0, 90.0, 180.0, 270.0]);
    }

    #[test]
    fn a_scaled_lens_grows_about_its_origin() {
        let s = SirenSetting::default();
        let at = Vec3::new(0.0, 1.0, 0.0);
        let r = SirenLight { scale: true, scale_factor: 5, ..Default::default() };
        let size = |on| lens(&r, at, on, true, 0.0, &s).apply(at + Vec3::Y * 0.01).distance(at);
        assert!((size(false) - 0.01).abs() < 1e-6 && (size(true) - 0.05).abs() < 1e-6);
    }

    #[test]
    fn glow_fades_from_the_side_and_is_gone_from_behind() {
        assert_eq!(glow_strength(FRONT, FRONT), 1.0);
        assert_eq!(glow_strength(FRONT, -FRONT), 0.0);
        assert!(glow_strength(FRONT, LEFT) < 1e-6);
        let side = (LEFT + FRONT * 0.2).normalize();
        assert!((0.1..0.9).contains(&glow_strength(FRONT, side)));
    }

    #[test]
    fn glow_follows_the_setting() {
        let at = Lens { heading: PI, ..Default::default() };
        let mut r = light(PI);
        r.corona.pull = 0.2;
        let g = glow(&r, &at, 3.0, [1.0, 0.0, 0.0]).unwrap();
        near(Vec3::from_slice(&g.dir_pull[..3]), -FRONT);
        assert_eq!(g.dir_pull[3], 0.2);
        r.corona.size = 0.1;
        assert!(glow(&r, &at, 3.0, [1.0; 3]).unwrap().pos_size[3] < g.pos_size[3] * 0.2);
        r.corona.face_camera = true;
        assert_eq!(glow(&r, &at, 3.0, [1.0; 3]).unwrap().dir_pull[..3], [0.0; 3]);
        // the usual ways to hide the glow
        r.corona.size = 0.0;
        assert!(glow(&r, &at, 3.0, [1.0; 3]).is_none());
        r.corona.size = 1.0;
        r.corona.intensity = 1e-8;
        assert!(glow(&r, &at, 3.0, [1.0; 3]).is_none());
    }

    #[test]
    fn siren_disc_is_a_hint_beside_a_lens_only() {
        let g = CoronaInstance { pos_size: [1.0, 2.0, 3.0, 0.2], color: [0.0, 0.0, 1.0, 1.0], dir_pull: [0.0; 4] };
        assert_eq!(bytemuck::bytes_of(&beside_lens(g, 0.0)), bytemuck::bytes_of(&g), "nothing else to see of this siren");
        let b = beside_lens(g, 0.1);
        assert!(b.color[3] < 0.5 && b.pos_size[3] < 0.16 && b.pos_size[..3] == g.pos_size[..3] && b.color[..3] == g.color[..3], "{b:?}");
    }

    #[test]
    fn only_a_painted_grey_dims_a_lens() {
        assert_eq!([[51, 51, 51, 3], [255; 4]].map(painted_brightness), [51, 255]);
        // the lamps of police2: AO, deformation, burn
        assert_eq!([[0, 255, 255, 1], [0, 255, 0, 4], [0, 0, 0, 1]].map(painted_brightness), [255; 3]);
    }

    #[test]
    fn a_lens_is_as_strong_as_a_headlight_and_rises_with_intensity() {
        assert!(lens_strength(0.0) >= 1.0);
        for (a, b) in [(0.0, 0.5), (0.5, 1.0), (1.0, 2.0), (2.0, 4.0)] {
            assert!(lens_strength(b) > lens_strength(a) + 0.05, "{a} {b}");
        }
    }

    /// Read back: the texture of a lit lens is still seen, bright or dark, with a row of lit lenses beside
    /// it; the halo is modest and goes with the glow setting; the lens itself stays as bright without it.
    #[test]
    fn a_lit_lens_shows_its_texture_and_a_modest_halo() {
        use crate::renderer::{DrawState, LightVertex, ViewportRenderer, LIGHT_CHANNELS, LIGHT_SIRENS, SIREN_BASE};
        let Some(rs) = crate::glass_test::render_state() else {
            eprintln!("no GPU adapter: lens texture test skipped");
            return;
        };
        let n = 256u32;
        let mut r = ViewportRenderer::new(&rs);
        // brightest channel of: a bright texel, a dark texel, 16 pixels below the row of lenses; and how far the two
        // texels are apart in all channels
        let mut shot_with = |light: [u8; 4], dark: [u8; 4], strength: f32, glow: f32, discs: bool| {
            let mut s = crate::glass_test::scene();
            // 8 x 8 texels, left half one, right half the other
            s.textures[0].prepared.as_mut().unwrap().mips = vec![[light.repeat(4), dark.repeat(4)].concat().repeat(8)];
            let gs = r.uploader().upload(&mut s);
            r.set_scene(Some(gs));
            r.update_draws(&s, &[DrawState::default(), DrawState::default()]);
            r.ensure_size(&rs, [n, n]);
            r.set_light_preview_active(true);
            r.set_light_glow(glow);
            let channel = SIREN_BASE;
            let mut verts = vec![];
            for k in -2..=2 {
                let x0 = k as f32 * 0.5;
                let v = |x: f32, y: f32| LightVertex { pos: [x0 + x * 0.2, y * 0.12, 0.0], channel, uv: [0.5 + x * 0.4, 0.5], color: [255; 4] };
                let (a, b, c, d) = (v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0));
                verts.extend([a, b, c, a, c, d]);
            }
            let count = verts.len() as u32;
            r.set_light_geometry(&verts, vec![(1, 0, count)], vec![false, false]);
            let mut channels = [[0.0; 4]; LIGHT_CHANNELS];
            channels[channel as usize] = [1.0, 0.0, 0.0, strength];
            // the glow discs of the game's setting for this car: size 1.1, intensity 50 at most
            let mut row = SirenLight { ..Default::default() };
            row.corona.face_camera = true;
            row.corona.size = 1.1;
            row.corona.intensity = 50.0;
            let discs: Vec<CoronaInstance> = if discs && strength > 0.0 { (-2..=2).filter_map(|k| super::glow(&row, &Lens { pivot: Vec3::X * k as f32 * 0.5, ..Default::default() }, 3.0, [1.0, 0.0, 0.0])).collect() } else { vec![] };
            r.set_light_state(&channels, Some(&[Lens::default(); LIGHT_SIRENS]), &discs, 0.0, 0.0);
            let mut f = crate::glass_test::frame(true);
            f.glow = true;
            r.render(&f);
            let img = r.read_output().expect("readback");
            let top = |x: u32, y: u32| *img.get_pixel(x, y).0[..3].iter().max().unwrap() as i32;
            // 1 m = 91 pixels
            let sum = |x: u32| img.get_pixel(x, n / 2).0[..3].iter().map(|c| *c as i32).sum::<i32>();
            (top(n / 2 - 9, n / 2), top(n / 2 + 9, n / 2), top(n / 2, n / 2 + 11 + 16), sum(n / 2 - 9) - sum(n / 2 + 9), top(n / 2 - 3, n / 2))
        };
        // the middle of a dark lens is the middle of its glow disc as well: the disc stays off it
        let lamp = [40, 4, 3, 255];
        let (with, without) = (shot_with(lamp, lamp, 1.2, 1.0, true).4, shot_with(lamp, lamp, 1.2, 1.0, false).4);
        eprintln!("disc on a lens: {with} against {without}");
        assert!(with - without <= 8, "the glow disc lies over the lens: {with} against {without}");
        let mut shot = |light, dark, strength, glow| shot_with(light, dark, strength, glow, true);
        for (what, light, dark, least) in [("dark lamp", [120, 10, 8, 255], [40, 4, 3, 255], 60), ("light bar", [235, 20, 15, 255], [110, 8, 6, 255], 25), ("bright lens", [255, 60, 60, 255], [170, 30, 30, 255], 30)] {
            let on = shot(light, dark, 1.2, 1.0);
            assert!(on.3 >= least, "{what}: its texture is washed out {on:?}");
            let off = shot(light, dark, 0.0, 1.0);
            assert!(on.0 > off.0 + 60, "{what}: on {on:?}, off {off:?}");
            assert!(on.2 < off.2 + 90, "{what}: halo {on:?} against {off:?}");
            let (low, none) = (shot(light, dark, 1.2, 0.4), shot(light, dark, 1.2, 0.0));
            assert!(none.2 <= off.2 + 2 && low.2 > none.2 && low.2 < on.2, "{what}: halo none {none:?} low {low:?} normal {on:?}");
            assert!(none.0 > off.0 + 60, "{what}: without glow still lit {none:?}");
            eprintln!("{what}: normal {on:?} low {low:?} none {none:?} unlit {off:?}");
        }
    }

    /// The real pipelines, read back. A lens shows the colour of its texture, not of its channel; a red or blue siren
    /// lens is as bright as a headlight of the same size and lights up as much around itself.
    #[test]
    fn a_lens_glows_in_its_texture_colour_like_a_headlight() {
        use crate::renderer::{DrawState, LightVertex, ViewportRenderer, LIGHT_CHANNELS, LIGHT_SIRENS, SIREN_BASE};
        let Some(rs) = crate::glass_test::render_state() else {
            eprintln!("no GPU adapter: lens glow test skipped");
            return;
        };
        let n = 128u32;
        let mut r = ViewportRenderer::new(&rs);
        // (rgb in the middle, brightest channel beside the lens) of a lens with this texture and vertex colour
        let mut shot = |texture: Option<[u8; 4]>, vertex: u8, channel: u32, rgb: [f32; 3], strength: f32| {
            let mut s = crate::glass_test::scene();
            if let Some(px) = texture {
                s.textures[0].prepared.as_mut().unwrap().mips = vec![px.repeat(64)];
            }
            let gs = r.uploader().upload(&mut s);
            r.set_scene(Some(gs));
            r.update_draws(&s, &[DrawState::default(), DrawState::default()]);
            r.ensure_size(&rs, [n, n]);
            r.set_light_preview_active(true);
            let v = |x: f32, y: f32| LightVertex { pos: [x, y, 0.0], channel, uv: [0.5; 2], color: [vertex, vertex, vertex, if texture.is_some() { 255 } else { 0 }] };
            let (a, b, c, d) = (v(-0.2, -0.2), v(0.2, -0.2), v(0.2, 0.2), v(-0.2, 0.2));
            r.set_light_geometry(&[a, b, c, a, c, d], vec![(1, 0, 6)], vec![false, false]);
            let mut channels = [[0.0; 4]; LIGHT_CHANNELS];
            channels[channel as usize] = [rgb[0], rgb[1], rgb[2], strength];
            r.set_light_state(&channels, Some(&[Lens::default(); LIGHT_SIRENS]), &[], 0.0, 0.0);
            let mut f = crate::glass_test::frame(true);
            f.glow = true;
            r.render(&f);
            let img = r.read_output().expect("readback");
            let p = |x: u32| img.get_pixel(x, n / 2).0.map(|c| c as i32);
            let m = p(n / 2);
            ([m[0], m[1], m[2]], *p(n / 2 + 18)[..3].iter().max().unwrap())
        };
        let (cream, siren, tail) = ([1.0, 0.95, 0.85], SIREN_BASE + 2, 3);
        let top = |c: [i32; 3]| c.into_iter().max().unwrap();
        let grey = Some([200, 200, 200, 255]);
        let red = Some([190, 20, 20, 255]);
        let head = shot(grey, 255, 1, cream, 1.0);
        assert!(head.0[0] - head.0[2] < 12, "a headlight is not coloured {head:?}");
        // a red texture glows red although the channel says white, and red as a tail lamp too
        for (channel, strength) in [(siren, lens_strength(0.5)), (tail, 1.0)] {
            let l = shot(red, 255, channel, [1.0; 3], strength);
            assert!(l.0[0] > l.0[1] + 80 && l.0[0] > l.0[2] + 80, "red lens {l:?}");
            assert!(top(l.0) >= top(head.0) - 3 && l.1 >= head.1, "lens {l:?}, headlight {head:?}");
        }
        let blue = shot(Some([20, 40, 190, 255]), 255, siren, [1.0, 0.0, 0.0], lens_strength(0.5));
        assert!(blue.0[2] > blue.0[0] + 80 && top(blue.0) >= top(head.0) - 3 && blue.1 >= head.1, "blue lens {blue:?}, headlight {head:?}");
        // intensity shows, the vertex colour dims, an unlit lens is dark but red
        let (one, four) = (shot(red, 255, siren, [1.0; 3], lens_strength(0.5)), shot(red, 255, siren, [1.0; 3], lens_strength(4.0)));
        assert!(four.1 > one.1 || four.0[1] > one.0[1], "intensity 4 {four:?}, 0.5 {one:?}");
        let dim = shot(red, 51, siren, [1.0; 3], lens_strength(0.5));
        assert!(dim.1 < one.1 && dim.0[0] < one.0[0], "vertex colour 51 {dim:?}, 255 {one:?}");
        let off = shot(red, 255, siren, [1.0; 3], 0.0);
        assert!(off.0[0] < 130 && off.0[0] > off.0[1], "unlit {off:?}");
        // no texture: the colour of the channel, as before
        let plain = shot(None, 255, siren, [0.0, 0.0, 1.0], 1.0);
        assert!(plain.0[2] > 200 && plain.0[0] < 120 && plain.0[2] > plain.0[1] + 20, "no texture {plain:?}");
    }

    #[test]
    fn an_add_on_stage_decides_what_is_lit() {
        let s = SirenSetting::default();
        let on = SirenLight { flashiness: upfit_meta::carcols::SirenMotion { sequencer: u32::MAX, ..Default::default() }, ..Default::default() };
        let mask = (std::collections::BTreeSet::from([1]), std::collections::BTreeSet::from([2]));
        assert!(lit(None, 3, &on, 0.0, &s) && lit(Some(&mask), 1, &on, 0.0, &s) && !lit(Some(&mask), 3, &on, 0.0, &s));
        let dark = SirenLight::default();
        assert!(!lit(Some(&mask), 1, &dark, 0.0, &s) && lit(Some(&mask), 2, &dark, 0.0, &s));
    }

    /// The real pipelines, read back: the shader turns, grows and fades as the maths above says, and the scene does
    /// not draw a lens a second time where it is modelled. The camera stands behind the car.
    #[test]
    fn drawn_as_calculated() {
        use crate::renderer::{DrawState, LightVertex, ViewportRenderer, LIGHT_CHANNELS, LIGHT_SIRENS, SIREN_BASE};
        let Some(rs) = crate::glass_test::render_state() else {
            eprintln!("no GPU adapter: siren motion test skipped");
            return;
        };
        let n = 128u32;
        let mut r = ViewportRenderer::new(&rs);
        let mut s = crate::glass_test::scene();
        let gs = r.uploader().upload(&mut s);
        r.set_scene(Some(gs));
        // the big red quad stands for the lens in the scene, the glass is left out
        r.update_draws(&s, &[DrawState { visible: true, ..Default::default() }, DrawState::default()]);
        r.ensure_size(&rs, [n, n]);
        r.set_light_preview_active(true);
        // a lens of siren 3, 0.1 m high and long, 0.5 m ahead of its origin, seen edge-on until it is turned
        let v = |y: f32, z: f32| LightVertex { pos: [0.0, y, z], channel: SIREN_BASE + 2, uv: [0.0; 2], color: [255, 255, 255, 0] };
        let (a, b, c, d) = (v(-0.05, -0.55), v(0.05, -0.55), v(0.05, -0.45), v(-0.05, -0.45));
        r.set_light_geometry(&[a, b, c, a, c, d], vec![(0, 0, 6)], vec![true, false]);
        let mut channels = [[0.0; 4]; LIGHT_CHANNELS];
        channels[SIREN_BASE as usize + 2] = [0.0, 0.0, 1.0, 1.0];
        let mut shot = |lens: Option<Lens>, glow: Option<CoronaInstance>| {
            let lenses = lens.map(|l| {
                let mut all = [Lens::default(); LIGHT_SIRENS];
                all[2] = l;
                all
            });
            r.set_light_state(&channels, lenses.as_ref(), glow.as_slice(), 0.0, 0.0);
            r.render(&crate::glass_test::frame(true));
            let img = r.read_output().expect("readback");
            // blue and green pixels and the mean column of the blue ones, the red of the middle
            let of = |k: usize| img.enumerate_pixels().filter(|(_, _, p)| p[k] > 100 && p[0] < 100).map(|(x, ..)| x as f32).collect::<Vec<_>>();
            let blue = of(2);
            (blue.len(), blue.iter().sum::<f32>() / blue.len().max(1) as f32, of(1).len(), img.get_pixel(n / 2, n / 2 + 20)[0])
        };
        let turned = |heading, scale| Some(Lens { pivot: Vec3::ZERO, heading, scale });
        let off = shot(None, None);
        assert!(off.3 < 60, "sirens off: still drawn here only {off:?}");
        let left = shot(turned(FRAC_PI_2, 1.0), None);
        let right = shot(turned(-FRAC_PI_2, 1.0), None);
        assert!(left.3 < 60, "sirens on: the scene leaves it out {left:?}");
        assert!(left.0 > 5 && left.1 < 50.0 && right.0 > 5 && right.1 > 78.0, "left {left:?} right {right:?}");
        let big = shot(turned(FRAC_PI_2, 1.5), None);
        assert!(big.0 as f32 > left.0 as f32 * 1.6 && big.1 < left.1, "grown about its origin {big:?} against {left:?}");
        let glow = |d: Vec3| Some(CoronaInstance { pos_size: [0.0, 0.0, 0.0, 0.5], color: [0.0, 4.0, 0.0, 1.0], dir_pull: [d.x, d.y, d.z, 0.0] });
        let still = turned(0.0, 1.0);
        let (rear, front, side, camera) = (shot(still, glow(-FRONT)).2, shot(still, glow(FRONT)).2, shot(still, glow(LEFT)).2, shot(still, glow(Vec3::ZERO)).2);
        assert!(rear > 100 && camera > 100 && front == 0 && side == 0, "glow: rear {rear} front {front} side {side} camera {camera}");
    }
}
