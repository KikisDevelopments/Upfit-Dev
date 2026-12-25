//! `matDiffuseColor`: paint layer or literal tint.
//!
//! The game reads `matDiffuseColor = (2, n, n, 0)` as "use paint layer n" (1 primary,
//! 2 secondary, 3 pearlescent, 4 wheel, 5 default / not paintable, 6 interior trim, 7 dashboard)
//! and any other value as a literal RGB tint (Sollumz docs
//! "Paint Colors"). ZModeler3 does not store the value: it derives it at export. The rule below
//! is measured on the author's ZModeler export of `reference.z3d` (`reference*.yft`,
//! 46 + 34 shaders, every one matched by shader + texture list; `car_ground_truth` asserts it):
//!
//! 1. material name carries `[PAINT:n]` (n = 1..7) -> `(2, n, n, 0)` whatever the shader
//!    (paint3 `[PAINT:1]` -> (2,1,1), paint2 `[PAINT:1]` -> (2,1,1), dash_emissive `[PAINT:2]` ->
//!    (2,2,2) and `[PAINT:4]` -> (2,4,4));
//! 2. an explicit `matDiffuseColor` user parameter on the material wins over the defaults below
//!    (not seen in the samples; it is what a user would type to force a tint);
//! 3. no tag, shader `vehicle_vehglass` / `vehicle_vehglass_inner` / `vehicle_licenseplate` ->
//!    the material's diffuse colour as a literal tint with alpha 0 (z3d diffuse 0.8 -> (0.8, 0.8,
//!    0.8, 0); 11 glass/plate shaders);
//! 4. no tag, `vehicle_lightsemissive` -> (2,5,5,0) (author: 6/6; the vanilla default (1,1,1,0)
//!    renders the same white, but (2,5,5) also greys out when the car is scorched);
//! 5. otherwise the shader's vanilla default (`vehicle_templates.json`): (2,5,5,0)
//!    for mesh/tire/badges/dash/detail (author: 30/30 untagged mesh/tire/badges = (2,5,5)),
//!    (2,1,1,0) for paint*/shuts, (1,1,1,0) for the remaining literal-default shaders.
//!
//! The z3d diffuse colour is NOT used for any other shader (author: `car_chrome` has diffuse
//! (1,1,1) and `car_rubber` 0.8, both export (2,5,5)).

use upfit_rage::joaat;

/// Display names of paint layers 1..=7.
pub const LAYER_NAMES: [&str; 7] = ["Primary", "Secondary", "Pearlescent", "Wheel", "Default (not paintable)", "Interior trim", "Dashboard"];

/// Shaders whose untagged materials export the z3d diffuse colour as a literal tint (rule 3).
pub const LITERAL_DIFFUSE_SHADERS: [&str; 3] = ["vehicle_vehglass", "vehicle_vehglass_inner", "vehicle_licenseplate"];

/// Shaders ZModeler gives (2,5,5,0) although the vanilla default is a literal (rule 4).
pub const DEFAULT_LAYER_SHADERS: [&str; 1] = ["vehicle_lightsemissive"];

/// Name of paint layer `n` (1..=7).
pub fn layer_name(n: u8) -> Option<&'static str> {
    (1..=7).contains(&n).then(|| LAYER_NAMES[n as usize - 1])
}

/// `[PAINT:n]` tag in a ZModeler material name (case-insensitive, spaces tolerated), n = 1..7.
pub fn paint_tag(name: &str) -> Option<u8> {
    let up = name.to_ascii_uppercase();
    let mut rest = up.as_str();
    while let Some(i) = rest.find('[') {
        let tail = &rest[i + 1..];
        let end = tail.find(']')?;
        let inner: String = tail[..end].chars().filter(|c| !c.is_whitespace()).collect();
        if let Some(n) = inner.strip_prefix("PAINT:").and_then(|n| n.parse::<u8>().ok()) {
            if (1..=7).contains(&n) {
                return Some(n);
            }
        }
        rest = &tail[end..];
    }
    None
}

/// Paint layer selected by a `matDiffuseColor` value, if it is one (`(2, n, n, *)`, n = 1..7).
pub fn layer_of(v: [f32; 4]) -> Option<u8> {
    let n = v[1];
    (v[0] == 2.0 && v[1] == v[2] && n.fract() == 0.0 && (1.0..=7.0).contains(&n)).then_some(n as u8)
}

/// Human-readable description of a `matDiffuseColor` value ("Primary", "tint 0.80 0.80 0.80").
pub fn describe(v: [f32; 4]) -> String {
    match layer_of(v) {
        Some(n) => format!("paint layer {n}: {}", LAYER_NAMES[n as usize - 1]),
        None => format!("tint {:.2} {:.2} {:.2}", v[0], v[1], v[2]),
    }
}

/// Where a material's `matDiffuseColor` came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// `[PAINT:n]` in the material name.
    PaintTag,
    /// Explicit `matDiffuseColor` user parameter.
    Param,
    /// The material's diffuse colour (glass / plate).
    Diffuse,
    /// ZModeler's (2,5,5) for lightsemissive.
    ZmDefaultLayer,
    /// The shader's vanilla default.
    Vanilla,
}

/// Parse a z3d parameter value the way ZModeler writes it: the given components, the rest 0
/// (author: `matDiffuseColor2 "1.0, 1.0, 1.0"` -> (1,1,1,0)).
pub fn parse_param(s: &str) -> Option<[f32; 4]> {
    let f: Vec<f32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    if f.is_empty() {
        return None;
    }
    let mut v = [0.0; 4];
    for (c, x) in f.iter().take(4).enumerate() {
        v[c] = *x;
    }
    Some(v)
}

/// `matDiffuseColor` for a material (rules 1-5 of the module docs). `shader` is the lower-case
/// GTA shader name, `vanilla` the shader's vanilla default value.
pub fn mat_diffuse_color(shader: &str, name: &str, params: &[(String, String)], diffuse: Option<[f32; 4]>, vanilla: [f32; 4]) -> ([f32; 4], Source) {
    if let Some(n) = paint_tag(name) {
        let n = n as f32;
        return ([2.0, n, n, 0.0], Source::PaintTag);
    }
    if let Some(v) = params.iter().find(|(k, _)| joaat(k) == joaat("matDiffuseColor")).and_then(|(_, v)| parse_param(v)) {
        return (v, Source::Param);
    }
    if LITERAL_DIFFUSE_SHADERS.contains(&shader) {
        if let Some(d) = diffuse {
            return ([d[0], d[1], d[2], 0.0], Source::Diffuse);
        }
    }
    if DEFAULT_LAYER_SHADERS.contains(&shader) {
        return ([2.0, 5.0, 5.0, 0.0], Source::ZmDefaultLayer);
    }
    (vanilla, Source::Vanilla)
}

/// Paint layer a material will be exported with, when it is a layer (for UI labels). Uses the
/// vanilla template default of the shader for untagged materials.
pub fn material_layer(shader: &str, name: &str, params: &[(String, String)]) -> Option<u8> {
    let s = shader.trim().to_ascii_lowercase();
    let s = s.strip_suffix(".sps").unwrap_or(&s).to_string();
    let vanilla = crate::templates::templates()
        .shader(&s)
        .and_then(|t| t.params.iter().find(|p| p.hash == joaat("matDiffuseColor")))
        .and_then(|p| p.default.as_ref().and_then(|d| d.first().copied()))
        .unwrap_or([1.0, 1.0, 1.0, 0.0]);
    layer_of(mat_diffuse_color(&s, name, params, None, vanilla).0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paint_tag_mapping() {
        assert_eq!(paint_tag("vehicle_generic_smallspecmap [PAINT:1]"), Some(1));
        assert_eq!(paint_tag("script_rt_dials_feroci [PAINT:2]"), Some(2));
        assert_eq!(paint_tag("x [paint: 4]"), Some(4));
        assert_eq!(paint_tag("x [LOD] [PAINT:7]"), Some(7));
        assert_eq!(paint_tag("x [PAINT:0]"), None);
        assert_eq!(paint_tag("x [PAINT:8]"), None);
        assert_eq!(paint_tag("car_plastic"), None);
        assert_eq!(paint_tag("broken [PAINT:3"), None);
        let v = |s: &str, n: &str, d: Option<[f32; 4]>, van: [f32; 4]| mat_diffuse_color(s, n, &[], d, van).0;
        // rule 1: the tag wins on any shader
        assert_eq!(v("vehicle_paint3", "body [PAINT:1]", Some([1.0; 4]), [2.0, 1.0, 1.0, 0.0]), [2.0, 1.0, 1.0, 0.0]);
        assert_eq!(v("vehicle_dash_emissive", "dials [PAINT:2]", None, [2.0, 5.0, 5.0, 0.0]), [2.0, 2.0, 2.0, 0.0]);
        assert_eq!(v("vehicle_dash_emissive", "dials [PAINT:4]", None, [2.0, 5.0, 5.0, 0.0]), [2.0, 4.0, 4.0, 0.0]);
        assert_eq!(v("vehicle_vehglass", "glass [PAINT:2]", Some([0.8, 0.8, 0.8, 1.0]), [1.0, 1.0, 1.0, 0.0]), [2.0, 2.0, 2.0, 0.0]);
        // rule 3: glass/plate take the diffuse colour, alpha 0
        assert_eq!(v("vehicle_vehglass", "glass", Some([0.8, 0.8, 0.8, 1.0]), [1.0, 1.0, 1.0, 0.0]), [0.8, 0.8, 0.8, 0.0]);
        assert_eq!(v("vehicle_licenseplate", "plate", Some([0.8, 0.8, 0.8, 1.0]), [1.0, 1.0, 1.0, 0.0]), [0.8, 0.8, 0.8, 0.0]);
        assert_eq!(v("vehicle_vehglass", "glass", None, [1.0, 1.0, 1.0, 0.0]), [1.0, 1.0, 1.0, 0.0]);
        // rule 4/5: no diffuse tint on other shaders
        assert_eq!(v("vehicle_lightsemissive", "lights", Some([0.8; 4]), [1.0, 1.0, 1.0, 0.0]), [2.0, 5.0, 5.0, 0.0]);
        assert_eq!(v("vehicle_mesh", "chrome", Some([0.0, 0.0, 0.0, 1.0]), [2.0, 5.0, 5.0, 0.0]), [2.0, 5.0, 5.0, 0.0]);
        // rule 2: explicit param
        let p = vec![("matDiffuseColor".to_string(), "2, 6, 6".to_string())];
        assert_eq!(mat_diffuse_color("vehicle_mesh", "seat", &p, None, [2.0, 5.0, 5.0, 0.0]), ([2.0, 6.0, 6.0, 0.0], Source::Param));
        // layers
        assert_eq!(layer_of([2.0, 2.0, 2.0, 0.0]), Some(2));
        assert_eq!(layer_of([2.0, 2.0, 3.0, 0.0]), None);
        assert_eq!(layer_of([0.8, 0.8, 0.8, 0.0]), None);
        assert_eq!(layer_name(2), Some("Secondary"));
        assert_eq!(describe([2.0, 1.0, 1.0, 0.0]), "paint layer 1: Primary");
        assert_eq!(parse_param("1.0, 1.0, 1.0"), Some([1.0, 1.0, 1.0, 0.0]));
        assert_eq!(material_layer("vehicle_paint3", "body [PAINT:2]", &[]), Some(2));
        assert_eq!(material_layer("vehicle_mesh", "plastic", &[]), Some(5));
        assert_eq!(material_layer("vehicle_vehglass", "glass", &[]), None);
    }
}
