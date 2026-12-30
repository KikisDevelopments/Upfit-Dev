//! The light a lit siren casts on the car and on a plain ground, in the light preview.
//!
//! An approximation from public guides and Rockstar's own data files; nothing here was compared with the running
//! game. Where a rule comes from stands at each function.
//! No shadows: the light goes through the car. Positions are in render space, as in `siren_motion`.

use glam::Vec3;
use upfit_meta::carcols::{SirenLight, SirenSetting};

use crate::app::State;
use crate::siren_motion::{Lens, GLOW_FULL_AT};

/// The most lights that shade the picture at once. A setting has 20 to 64 rows and alternating patterns light about
/// half of them. The size of the array in `shaders/scene.wgsl`.
pub const MAX_CAST: usize = 16;

/// Light of `intensity` 1 at its source against the viewport's own lamps. ASSUMPTION: chosen by eye so that the light
/// is seen in the bright modelling view; no source gives a unit.
const STRENGTH: f32 = 6.0;

/// The view's own lamps while the sirens are on (View > Light preview > Darker view): as bright as they are, white
/// paint is at the end of the scale and shows no colour. Chosen by eye.
pub const DUSK: f32 = 0.35;

/// One light as the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Cast {
    /// where it comes from, reach
    pub pos_reach: [f32; 4],
    /// linear rgb times strength, falloff exponent
    pub color_exp: [f32; 4],
    /// where it points, -
    pub dir: [f32; 4],
    /// cosines: full strength from here on, nothing from here on, -, -
    pub cone: [f32; 4],
}

/// What the last frame cast, for the renderer and the script step `castdump`.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    pub shown: Vec<(u32, Cast)>,
    /// lights that were lit and cast light, before the cap
    pub wanted: usize,
    pub ground: bool,
    /// strength of the view's own lamps
    pub lamps: f32,
}

/// Cosines of the inner and the outer edge of the cone.
///
/// * `spotLight` on: `lightInnerConeAngle` is full strength, `lightOuterConeAngle` the edge, in degrees (fivemad and
///   Dawnstar docs). ASSUMPTION: both are measured from the middle of the beam, not across it. The game's values
///   point that way: 63.43495 is the angle whose tangent is 2, and Dawnstar calls 90 a floodlight.
/// * off: "a 180 degree arc from the siren dummy" (flwpheonix, LCPDFR). fivemad calls it a round glow. The soft edge
///   is an ASSUMPTION, the same as that of the glow.
pub fn cone(r: &SirenLight, s: &SirenSetting) -> [f32; 2] {
    if !r.spot_light {
        return [GLOW_FULL_AT, 0.0];
    }
    let outer = s.light_outer_cone_angle.clamp(0.1, 180.0);
    let inner = s.light_inner_cone_angle.clamp(0.0, outer - 0.05);
    [inner.to_radians().cos(), outer.to_radians().cos()]
}

/// Where the light comes from: the siren's origin, for a spot light moved by `lightOffset` ("only used when
/// Spotlight=true ... pulls or pushes the light source further or closer to the siren dummy", flwpheonix, LCPDFR).
/// ASSUMPTION: along the light's direction, + = forward, in metres.
pub fn origin(r: &SirenLight, s: &SirenSetting, l: &Lens) -> Vec3 {
    l.pivot + if r.spot_light { l.aim() * s.light_offset } else { Vec3::ZERO }
}

/// The light a lit siren casts, or None: `light` off, no intensity, no reach, or black.
/// `cast_shadows` is not used, the preview has no shadows.
pub fn cast(r: &SirenLight, s: &SirenSetting, l: &Lens, rgb: [f32; 3]) -> Option<Cast> {
    let (reach, power) = (s.light_falloff_max, r.intensity.min(100.0) * STRENGTH);
    if !(r.light && power > 0.0 && reach > 0.0 && rgb.iter().any(|c| *c > 0.0)) {
        return None;
    }
    let (p, d, [inner, outer]) = (origin(r, s, l), l.aim(), cone(r, s));
    Some(Cast {
        pos_reach: [p.x, p.y, p.z, reach],
        color_exp: [rgb[0] * power, rgb[1] * power, rgb[2] * power, s.light_falloff_exponent.max(0.0)],
        dir: [d.x, d.y, d.z, 0.0],
        cone: [inner, outer, 0.0, 0.0],
    })
}

/// The lights that are drawn when more than `max` are lit: the brightest, among equals the nearest to the eye.
/// In the order of their numbers.
pub fn pick(mut all: Vec<(u32, Cast)>, eye: Vec3, max: usize) -> Vec<(u32, Cast)> {
    if all.len() > max {
        let bright = |c: &Cast| c.color_exp[0].max(c.color_exp[1]).max(c.color_exp[2]);
        let far = |c: &Cast| Vec3::from_slice(&c.pos_reach[..3]).distance_squared(eye);
        all.sort_by(|(m, a), (n, b)| bright(b).total_cmp(&bright(a)).then(far(a).total_cmp(&far(b))).then(m.cmp(n)));
        all.truncate(max);
        all.sort_by_key(|(n, _)| *n);
    }
    all
}

/// Script step `castdump`: the lights of the last frame.
pub fn dump(st: &State) -> String {
    let f = &st.lighting.cast;
    let rows: Vec<String> = f
        .shown
        .iter()
        .map(|(n, c)| {
            let ([x, y, z, reach], [r, g, b, exp]) = (c.pos_reach, c.color_exp);
            format!("siren{n} at {x:.2} {y:.2} {z:.2} to {:.2} {:.2} {:.2} reach {reach:.1} exponent {exp:.1} rgb {r:.2} {g:.2} {b:.2} cone {:.1} {:.1}", c.dir[0], c.dir[1], c.dir[2], c.cone[0].acos().to_degrees(), c.cone[1].acos().to_degrees())
        })
        .collect();
    format!("castdump: wanted {} shown {} ground {} lamps {} [{}]", f.wanted, f.shown.len(), f.ground, f.lamps, rows.join("; "))
}

/// Strength at a distance: 1 at the source, 0 at the reach, lower in between for a larger exponent (`cast_at` in
/// `shaders/scene.wgsl`).
#[cfg(test)]
pub fn falloff(distance: f32, reach: f32, exponent: f32) -> f32 {
    let d = distance / reach;
    if d >= 1.0 { 0.0 } else { (1.0 - d * d).powf(exponent) }
}

/// Light that arrives at `p` on a surface facing `n`, before the colour of the surface (`cast_at`).
#[cfg(test)]
pub fn arrives(c: &Cast, p: Vec3, n: Vec3) -> Vec3 {
    let to = Vec3::from_slice(&c.pos_reach[..3]) - p;
    let l = to.normalize_or_zero();
    let edge = ((-l.dot(Vec3::from_slice(&c.dir[..3])) - c.cone[1]) / (c.cone[0] - c.cone[1])).clamp(0.0, 1.0);
    let edge = edge * edge * (3.0 - 2.0 * edge);
    Vec3::from_slice(&c.color_exp[..3]) * falloff(to.length(), c.pos_reach[3], c.color_exp[3]) * edge * n.dot(l).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::siren_motion::direction;
    use std::f32::consts::PI;

    const RED: [f32; 3] = [1.0, 0.0, 0.0];

    /// Siren setting 1 of the game: reach 10, exponent 10, cone 2.29 / 70, offset 0.
    fn setting() -> SirenSetting {
        SirenSetting { light_falloff_max: 10.0, light_falloff_exponent: 10.0, light_inner_cone_angle: 2.29061, light_outer_cone_angle: 70.0, light_offset: 0.0, ..Default::default() }
    }

    fn light() -> SirenLight {
        SirenLight { light: true, spot_light: true, intensity: 1.0, ..Default::default() }
    }

    fn at(heading: f32) -> Lens {
        Lens { pivot: Vec3::Y, heading, scale: 1.0 }
    }

    impl Lens {
        fn moved(mut self, by: Vec3) -> Lens {
            self.pivot += by;
            self
        }
    }

    #[test]
    fn falloff_ends_at_the_reach_and_a_larger_exponent_is_dimmer() {
        assert_eq!((falloff(0.0, 10.0, 10.0), falloff(10.0, 10.0, 10.0), falloff(12.0, 10.0, 0.0)), (1.0, 0.0, 0.0));
        for d in [1.0, 3.0, 5.0, 9.0] {
            assert!(falloff(d, 10.0, 32.0) < falloff(d, 10.0, 10.0) && falloff(d, 10.0, 10.0) < falloff(d, 10.0, 2.0), "{d}");
            assert!(falloff(d, 10.0, 10.0) < falloff(d, 20.0, 10.0), "{d}");
            assert!(falloff(d, 10.0, 10.0) < falloff(d - 0.5, 10.0, 10.0), "{d}");
        }
    }

    #[test]
    fn cone_is_full_inside_and_dark_outside() {
        let (r, mut s) = (light(), setting());
        s.light_inner_cone_angle = 20.0;
        s.light_outer_cone_angle = 40.0;
        let c = cast(&r, &s, &at(0.0), RED).unwrap();
        // points 1 m away, turned from the nose (-Z) towards the driver's side, each facing the light
        let power = |deg: f32| {
            let to = direction(deg.to_radians());
            arrives(&c, Vec3::Y + to, -to).x / (STRENGTH * falloff(1.0, 10.0, 10.0))
        };
        assert!((power(0.0) - 1.0).abs() < 1e-4 && (power(19.0) - 1.0).abs() < 1e-4 && (power(-19.0) - 1.0).abs() < 1e-4);
        assert!((0.1..0.9).contains(&power(30.0)));
        assert!(power(41.0) == 0.0 && power(180.0) == 0.0);
        // equal or swapped angles still give a cone
        s.light_inner_cone_angle = 90.0;
        let [i, o] = cone(&r, &s);
        assert!(i > o);
    }

    #[test]
    fn without_spot_light_it_reaches_half_the_way_round() {
        let (mut r, s) = (light(), setting());
        r.spot_light = false;
        let c = cast(&r, &s, &at(PI), RED).unwrap();
        let power = |deg: f32| arrives(&c, Vec3::Y + direction(deg.to_radians()), -direction(deg.to_radians())).x;
        assert!(power(180.0) > 1.0 && power(105.0) > 0.0 && power(-105.0) > 0.0);
        assert!(power(80.0) == 0.0 && power(0.0) == 0.0);
    }

    #[test]
    fn offset_moves_a_spot_light_along_its_direction() {
        let (mut r, mut s) = (light(), setting());
        s.light_offset = 2.0;
        let near = |a: Vec3, b: Vec3| assert!(a.distance(b) < 1e-4, "{a} is not {b}");
        near(origin(&r, &s, &at(0.0)), Vec3::new(0.0, 1.0, -2.0));
        near(origin(&r, &s, &at(PI)), Vec3::new(0.0, 1.0, 2.0));
        s.light_offset = -0.5;
        near(origin(&r, &s, &at(PI / 2.0)), Vec3::new(0.5, 1.0, 0.0));
        r.spot_light = false;
        near(origin(&r, &s, &at(0.0)), Vec3::Y);
    }

    #[test]
    fn only_a_light_with_something_to_cast_casts() {
        let (r, s) = (light(), setting());
        let one = cast(&r, &s, &at(0.0), RED).unwrap();
        let two = cast(&SirenLight { intensity: 2.0, ..r.clone() }, &s, &at(0.0), RED).unwrap();
        assert_eq!(two.color_exp[0], one.color_exp[0] * 2.0);
        assert_eq!(cast(&SirenLight { light: false, ..r.clone() }, &s, &at(0.0), RED), None);
        assert_eq!(cast(&SirenLight { intensity: 0.0, ..r.clone() }, &s, &at(0.0), RED), None);
        assert_eq!(cast(&r, &s, &at(0.0), [0.0; 3]), None);
        assert_eq!(cast(&r, &SirenSetting { light_falloff_max: 0.0, ..setting() }, &at(0.0), RED), None);
        // the shadows flag changes nothing
        assert_eq!(cast(&SirenLight { cast_shadows: true, ..r }, &s, &at(0.0), RED), Some(one));
    }

    #[test]
    fn the_cap_keeps_the_brightest_then_the_nearest() {
        let s = setting();
        let one = |n: u32, intensity: f32, x: f32| (n, cast(&SirenLight { intensity, ..light() }, &s, &Lens { pivot: Vec3::X * x, ..Default::default() }, RED).unwrap());
        let all = vec![one(1, 1.0, 9.0), one(2, 1.0, 1.0), one(3, 0.5, 0.0), one(4, 3.0, 50.0), one(5, 1.0, 2.0)];
        let of = |v: Vec<(u32, Cast)>| v.iter().map(|x| x.0).collect::<Vec<_>>();
        assert_eq!(of(pick(all.clone(), Vec3::ZERO, 3)), [2, 4, 5]);
        assert_eq!(of(pick(all.clone(), Vec3::X * 10.0, 2)), [1, 4]);
        assert_eq!(of(pick(all, Vec3::ZERO, 5)), [1, 2, 3, 4, 5]);
    }

    /// The real pipelines, read back. The camera looks along -Z at a big red wall (z = -1) and from above at the
    /// ground. A light in front of the wall lights the middle, not the edge; one facing away lights nothing.
    #[test]
    fn drawn_as_calculated() {
        use crate::renderer::{DrawState, ViewportRenderer, LIGHT_CHANNELS, LIGHT_SIRENS};
        let Some(rs) = crate::glass_test::render_state() else {
            eprintln!("no GPU adapter: siren cast light test skipped");
            return;
        };
        let n = 128u32;
        let mut r = ViewportRenderer::new(&rs);
        let mut s = crate::glass_test::scene();
        // the car's surfaces take PAINT of the light (scene.wgsl)
        s.materials[0].color = [0.05 / 0.4; 3];
        let gs = r.uploader().upload(&mut s);
        r.set_scene(Some(gs));
        r.ensure_size(&rs, [n, n]);
        r.set_light_preview_active(true);
        r.set_light_state(&[[0.0; 4]; LIGHT_CHANNELS], Some(&[Lens::default(); LIGHT_SIRENS]), &[], 0.0, 0.0);
        let mut shot = |r: &mut ViewportRenderer, wall: bool, gloss: f32, lights: &[(u32, Cast)], ground: Option<[f32; 4]>, eye: Vec3| {
            s.materials[0].gloss = gloss;
            r.update_draws(&s, &[DrawState { visible: wall, ..Default::default() }, DrawState::default()]);
            r.set_cast_light(lights, ground, 1.0);
            let mut f = crate::glass_test::frame(true);
            f.eye = eye;
            f.view = glam::Mat4::look_at_rh(eye, Vec3::ZERO, if eye.z == 0.0 { Vec3::NEG_Z } else { Vec3::Y });
            r.render(&f);
            r.read_output().expect("readback")
        };
        let front = Vec3::new(0.0, 0.0, 3.0);
        let blue = |img: &image::RgbaImage, x: u32, y: u32| img.get_pixel(x, y)[2] as i32;
        let spot = |z: f32, heading: f32| {
            let set = SirenSetting { light_outer_cone_angle: 40.0, light_falloff_max: 5.0, light_falloff_exponent: 2.0, ..setting() };
            [(1, cast(&light(), &set, &Lens { pivot: Vec3::new(0.0, 0.0, z), heading, scale: 1.0 }, [0.0, 0.0, 1.0]).unwrap())]
        };
        let m = n / 2;
        let dark = shot(&mut r, true, 0.0, &[], None, front);
        let lit = shot(&mut r, true, 0.0, &spot(0.0, 0.0), None, front);
        assert!(blue(&lit, m, m) > blue(&dark, m, m) + 60, "middle {} from {}", blue(&lit, m, m), blue(&dark, m, m));
        assert_eq!(blue(&lit, m + 45, m), blue(&dark, m + 45, m), "outside of the cone");
        // a lamp's blue, lighter than the screen's: some green goes with it, hardly any red
        let grown = |k: usize| lit.get_pixel(m, m)[k] as i32 - dark.get_pixel(m, m)[k] as i32;
        assert!(grown(1) > 8 && grown(1) < grown(2) && grown(0) < grown(1), "a blue light gives {:?}", [grown(0), grown(1), grown(2)]);
        let away = shot(&mut r, true, 0.0, &spot(0.0, PI), None, front);
        assert_eq!(away, dark, "facing away");
        // out of reach: 5 m is less than the way from z = 4.5
        assert_eq!(shot(&mut r, true, 0.0, &spot(4.5, 0.0), None, front), dark, "out of reach");
        // the shader follows `arrives`, in linear light: inside the soft edge of the cone, and for a larger exponent
        let lin = |c: u8| {
            let c = c as f32 / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        for (exponent, inner) in [(2.0, 2.0), (2.0, 39.0), (12.0, 2.0)] {
            let set = SirenSetting { light_outer_cone_angle: 40.0, light_inner_cone_angle: inner, light_falloff_max: 5.0, light_falloff_exponent: exponent, ..setting() };
            let c = cast(&light(), &set, &at(0.0).moved(Vec3::Y * -1.0), [0.0, 0.0, 1.0]).unwrap();
            let img = shot(&mut r, true, 0.0, &[(1, c)], None, front);
            // 20 pixels beside the middle the wall (z = -1, 4 m away, 50 degrees of view) is 0.58 m to the side
            let got = lin(img.get_pixel(m + 20, m)[2]) - lin(dark.get_pixel(m + 20, m)[2]);
            let x = 20.5 / 64.0 * 25f32.to_radians().tan() * 4.0;
            let want = arrives(&c, Vec3::new(x, 0.0, -1.0), Vec3::Z).z * 0.05;
            assert!((got - want).abs() < want * 0.2 + 0.004, "exponent {exponent}, inner {inner}: {got} instead of {want}");
        }
        // a glossy surface shows a small bright spot where the light mirrors, over what a matt one shows
        let grow = |gloss: f32, x: u32, r: &mut ViewportRenderer, shot: &mut dyn FnMut(&mut ViewportRenderer, bool, f32, &[(u32, Cast)], Option<[f32; 4]>, Vec3) -> image::RgbaImage| {
            let off = shot(r, true, gloss, &[], None, front);
            blue(&shot(r, true, gloss, &spot(0.0, 0.0), None, front), x, m) - blue(&off, x, m)
        };
        assert!(grow(1.0, m, &mut r, &mut shot) > grow(0.0, m, &mut r, &mut shot) + 10, "highlight");
        // the ground, from above: lit ahead of the light (up in the picture), not behind it
        let above = Vec3::new(0.0, 4.0, 0.0);
        let ground = Some([0.0, -0.5, 0.0, 10.0]);
        let set = setting();
        let on_ground = [(1, cast(&light(), &set, &at(0.0), [0.0, 0.0, 1.0]).unwrap())];
        let plain = shot(&mut r, false, 0.0, &[], ground, above);
        let g = shot(&mut r, false, 0.0, &on_ground, ground, above);
        assert!(blue(&g, m, 20) > blue(&plain, m, 20) + 8 && blue(&g, m, 108) == blue(&plain, m, 108), "ground ahead {} from {}", blue(&g, m, 20), blue(&plain, m, 20));
        // no ground asked for: nothing to be lit; from below it is not drawn
        assert_eq!(shot(&mut r, false, 0.0, &on_ground, None, above), shot(&mut r, false, 0.0, &[], None, above));
        assert_eq!(shot(&mut r, false, 0.0, &on_ground, ground, -above), shot(&mut r, false, 0.0, &[], None, -above));
        // preview off: as if there was none
        r.set_light_preview_active(false);
        assert_eq!(shot(&mut r, true, 0.0, &spot(0.0, 0.0), ground, front), dark, "preview off");
        // dimmed lamps: the wall is darker, the light on it is not
        r.set_light_preview_active(true);
        r.set_cast_light(&[], None, DUSK);
        r.update_draws(&s, &[DrawState { visible: true, ..Default::default() }, DrawState::default()]);
        r.render(&crate::glass_test::frame(true));
        let dim = r.read_output().expect("readback");
        assert!(dim.get_pixel(m, m)[0] + 20 < dark.get_pixel(m, m)[0], "dimmed {:?} from {:?}", dim.get_pixel(m, m), dark.get_pixel(m, m));
    }
}
