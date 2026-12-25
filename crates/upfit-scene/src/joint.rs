//! Joint (rotation) limits of hinged parts: the scene-side model of a `crJointData`
//! rotation-limit record.
//!
//! Corpus rule (all 5,826 records of the 1,548 vanilla `.yft`, `examples/joints_corpus`): a
//! record is a fixed 192-byte template in which only the bone tag and the min/max angles vary;
//! 5,822 records open about exactly one axis with 0 inside `[min, max]`. So a joint is
//! `{axis, min, max}` in GTA bone axes (+X right, +Y front, +Z up), degrees.
//!
//! Stored as node property [`PROP_JOINT`] = `"Z,-72,0"` (axis, min, max in degrees) or `"none"`
//! (the part gets no joint even if vanilla would give it one). Precedence at export:
//! `upfit.joint` > ZModeler `RotX/RotY/RotZ` options > vanilla default for the part name.
//!
//! ZModeler stores the limit per object as `RotX/RotY/RotZ = "min, max"` (degrees, its own
//! Y-up mirrored axes). The author's reference export is the ground truth for the mapping:
//! `RotX 0,45` (bonnet) -> X `[0, 45]`, `RotX -75,0` (boot) -> X `[-75, 0]`, `RotY 0,70`
//! (driver doors) -> Z `[-70, 0]`, `RotY -70,0` (passenger doors) -> Z `[0, 70]`. That is the
//! pseudo-vector rule for the axis map `(x,y,z) -> (-x,-z,y)` (a reflection, det -1):
//! GTA X = ZM X, GTA Z = -ZM Y (min/max swap and negate), GTA Y = ZM Z.

use crate::Node;

/// Node property holding the joint limit (see the module docs).
pub const PROP_JOINT: &str = "upfit.joint";

/// Rotation axis in GTA bone space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        }
    }
    pub fn from_index(i: usize) -> Axis {
        match i {
            0 => Axis::X,
            1 => Axis::Y,
            _ => Axis::Z,
        }
    }
    pub fn letter(self) -> char {
        ['X', 'Y', 'Z'][self.index()]
    }
    pub fn parse(s: &str) -> Option<Axis> {
        match s.trim().to_ascii_uppercase().as_str() {
            "X" => Some(Axis::X),
            "Y" => Some(Axis::Y),
            "Z" => Some(Axis::Z),
            _ => None,
        }
    }
}

/// One rotation limit, degrees, GTA bone axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointLimit {
    pub axis: Axis,
    pub min: f32,
    pub max: f32,
}

/// Bone flags every vanilla sliding bone has (54/54): 0x1000, LimitTranslation 0x80, TransX/Y/Z
/// 0x70, RotX/Y/Z 0x7; LimitRotation 0x8 is off.
pub const SLIDE_BONE_FLAGS: u16 = 0x10F7;

/// One translation (sliding) limit, metres along a GTA bone axis: a 64-byte
/// `crJointData` translation record. Vanilla: 54 records in 30 `.yft` (sliding doors of vans,
/// trains and helicopters, the forklift's forks, the Handler's frame), each open along one axis
/// with 0 at one end, never on a bone that also has a rotation record.
/// Text form in [`PROP_JOINT`]: `"slide Y,-1.25,0"`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlideLimit {
    pub axis: Axis,
    pub min: f32,
    pub max: f32,
}

impl SlideLimit {
    pub const fn new(axis: Axis, min: f32, max: f32) -> Self {
        SlideLimit { axis, min, max }
    }

    /// Min / max xyz as written to the record (`+0x20`, `+0x30`).
    pub fn metres(&self) -> ([f32; 3], [f32; 3]) {
        let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
        mn[self.axis.index()] = self.min;
        mx[self.axis.index()] = self.max;
        (mn, mx)
    }

    /// From a record's min / max: the first axis with a non-zero range.
    pub fn from_metres(mn: [f32; 3], mx: [f32; 3]) -> Option<SlideLimit> {
        let k = (0..3).find(|&k| (mx[k] - mn[k]).abs() > 1e-7)?;
        Some(SlideLimit { axis: Axis::from_index(k), min: mn[k], max: mx[k] })
    }

    /// The same slide seen from an axis pointing the other way.
    pub fn reversed(&self) -> SlideLimit {
        SlideLimit { axis: self.axis, min: -self.max + 0.0, max: -self.min + 0.0 }
    }

    /// Way it can travel, metres.
    pub fn range(&self) -> f32 {
        self.max - self.min
    }

    pub fn format(&self) -> String {
        format!("slide {},{},{}", self.axis.letter(), self.min + 0.0, self.max + 0.0)
    }
}

/// Value of [`PROP_JOINT`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JointSetting {
    Limit(JointLimit),
    /// The part slides instead of turning.
    Slide(SlideLimit),
    /// Explicitly no joint.
    None,
}

impl JointLimit {
    pub const fn new(axis: Axis, min: f32, max: f32) -> Self {
        JointLimit { axis, min, max }
    }

    /// Min/max per axis in radians, as written to the record (`+0x5C` min xyz, `+0x68` max xyz).
    /// Angles convert with `f32::to_radians` (bit-exact with the author's ZModeler export).
    pub fn radians(&self) -> ([f32; 3], [f32; 3]) {
        let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
        mn[self.axis.index()] = self.min.to_radians();
        mx[self.axis.index()] = self.max.to_radians();
        (mn, mx)
    }

    /// Opening angle (degrees).
    pub fn range(&self) -> f32 {
        self.max - self.min
    }

    /// Text form `"Z,-72,0"`.
    pub fn format(&self) -> String {
        format!("{},{},{}", self.axis.letter(), fmt_deg(self.min), fmt_deg(self.max))
    }

    /// From a record's min/max (radians): the axis with a non-zero range (the first one when
    /// several open; None when none does).
    pub fn from_radians(mn: [f32; 3], mx: [f32; 3]) -> Option<JointLimit> {
        let k = (0..3).find(|&k| (mx[k] - mn[k]).abs() > 1e-7)?;
        let r = |v: f32| (v.to_degrees() * 1000.0).round() / 1000.0 + 0.0;
        Some(JointLimit { axis: Axis::from_index(k), min: r(mn[k]), max: r(mx[k]) })
    }
}

fn fmt_deg(v: f32) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

impl JointSetting {
    pub fn parse(s: &str) -> Option<JointSetting> {
        let t = s.trim();
        if t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("off") {
            return Some(JointSetting::None);
        }
        let head = t.get(..5).filter(|h| h.eq_ignore_ascii_case("slide"));
        if let Some(rest) = head.and(t.get(5..)).filter(|r| r.starts_with(char::is_whitespace)) {
            return match JointSetting::parse(rest)? {
                JointSetting::Limit(l) => Some(JointSetting::Slide(SlideLimit::new(l.axis, l.min, l.max))),
                _ => None,
            };
        }
        let parts: Vec<&str> = t.split([',', ' ', ';']).filter(|p| !p.trim().is_empty()).collect();
        let [a, mn, mx] = parts.as_slice() else { return None };
        let axis = Axis::parse(a)?;
        let (mn, mx): (f32, f32) = (mn.trim().parse().ok()?, mx.trim().parse().ok()?);
        if !mn.is_finite() || !mx.is_finite() || mn > mx {
            return None;
        }
        Some(JointSetting::Limit(JointLimit { axis, min: mn, max: mx }))
    }
    pub fn format(&self) -> String {
        match self {
            JointSetting::Limit(l) => l.format(),
            JointSetting::Slide(l) => l.format(),
            JointSetting::None => "none".into(),
        }
    }
    /// The rotation limit, if it is one.
    pub fn limit(&self) -> Option<JointLimit> {
        match self {
            JointSetting::Limit(l) => Some(*l),
            _ => None,
        }
    }
    pub fn slide(&self) -> Option<SlideLimit> {
        match self {
            JointSetting::Slide(l) => Some(*l),
            _ => None,
        }
    }
}

/// ZModeler `"min, max"` option value.
fn zm_pair(v: &str) -> Option<(f32, f32)> {
    let mut it = v.split(',').map(|x| x.trim().parse::<f32>());
    let a = it.next()?.ok()?;
    let b = it.next()?.ok()?;
    Some((a.min(b), a.max(b)))
}

/// Joint from ZModeler per-object options `RotX/RotY/RotZ` (`"min, max"` in ZModeler axes),
/// converted to GTA axes (module docs). None when every option is `0, 0` or absent. When more
/// than one axis is open, the widest one wins (vanilla records open one axis: 5,822/5,826).
pub fn from_zmodeler(props: &[(String, String)]) -> Option<JointLimit> {
    let get = |k: &str| props.iter().rev().find(|(key, _)| key == k).and_then(|(_, v)| zm_pair(v));
    let mut best: Option<JointLimit> = None;
    for (key, conv) in [("RotX", 0usize), ("RotY", 1), ("RotZ", 2)] {
        let Some((a, b)) = get(key) else { continue };
        if (b - a).abs() < 1e-6 {
            continue;
        }
        let l = match conv {
            0 => JointLimit::new(Axis::X, a, b),
            1 => JointLimit::new(Axis::Z, -b, -a),
            _ => JointLimit::new(Axis::Y, a, b),
        };
        if best.is_none_or(|x| l.range().abs() > x.range().abs()) {
            best = Some(l);
        }
    }
    best.map(|mut l| {
        // -0 -> 0 (keeps the text form and the record bits clean)
        l.min += 0.0;
        l.max += 0.0;
        l
    })
}

/// Did the source carry ZModeler joint options at all.
pub fn has_zmodeler_options(props: &[(String, String)]) -> bool {
    props.iter().any(|(k, _)| matches!(k.as_str(), "RotX" | "RotY" | "RotZ"))
}

/// Explicit setting on a node (last [`PROP_JOINT`]).
pub fn node_setting(n: &Node) -> Option<JointSetting> {
    n.props.iter().rev().find(|(k, _)| k == PROP_JOINT).and_then(|(_, v)| JointSetting::parse(v))
}

/// Vanilla default limit of a hinged part (the most common record per bone name over the
/// vanilla corpus): doors Z `[-72, 0]` driver side / `[0, 72]` passenger side,
/// bonnet X `[0, 72]`, boot X `[-72, 0]`.
pub fn vanilla_default(bone: &str) -> Option<JointLimit> {
    const OPEN: f32 = 72.0;
    match bone {
        "bonnet" => Some(JointLimit::new(Axis::X, 0.0, OPEN)),
        "boot" => Some(JointLimit::new(Axis::X, -OPEN, 0.0)),
        "door_dside_f" | "door_dside_r" => Some(JointLimit::new(Axis::Z, -OPEN, 0.0)),
        "door_pside_f" | "door_pside_r" => Some(JointLimit::new(Axis::Z, 0.0, OPEN)),
        _ => None,
    }
}

/// Vanilla alternatives per hinged part (records seen >= 5 times in the corpus),
/// most common first: (limit, share of that bone's records).
pub fn vanilla_variants(bone: &str) -> &'static [(JointLimit, f32)] {
    use Axis::*;
    const DF: &[(JointLimit, f32)] = &[
        (JointLimit::new(Z, -72.0, 0.0), 0.81),
        (JointLimit::new(Z, -80.0, 0.0), 0.03),
        (JointLimit::new(Z, -75.0, 0.0), 0.03),
        (JointLimit::new(Z, -90.0, 0.0), 0.02),
        (JointLimit::new(Y, -140.0, 0.0), 0.01),
        (JointLimit::new(Y, -120.0, 0.0), 0.01),
    ];
    const PF: &[(JointLimit, f32)] = &[
        (JointLimit::new(Z, 0.0, 72.0), 0.86),
        (JointLimit::new(Z, 0.0, 75.0), 0.03),
        (JointLimit::new(Z, 0.0, 90.0), 0.02),
        (JointLimit::new(Z, 0.0, 80.0), 0.02),
        (JointLimit::new(Z, 0.0, 60.0), 0.01),
    ];
    const DR: &[(JointLimit, f32)] = &[
        (JointLimit::new(Z, -72.0, 0.0), 0.66),
        (JointLimit::new(Z, -135.0, 0.0), 0.10),
        (JointLimit::new(X, 0.0, 50.0), 0.05),
        (JointLimit::new(Z, -120.0, 0.0), 0.03),
        (JointLimit::new(Z, -75.0, 0.0), 0.03),
        (JointLimit::new(Z, -160.0, 0.0), 0.02),
    ];
    const PR: &[(JointLimit, f32)] = &[
        (JointLimit::new(Z, 0.0, 72.0), 0.70),
        (JointLimit::new(Z, 0.0, 135.0), 0.08),
        (JointLimit::new(Z, 0.0, 120.0), 0.03),
        (JointLimit::new(Z, 0.0, 75.0), 0.03),
        (JointLimit::new(Z, 0.0, 90.0), 0.03),
        (JointLimit::new(Z, 0.0, 125.0), 0.02),
    ];
    const BN: &[(JointLimit, f32)] = &[
        (JointLimit::new(X, 0.0, 72.0), 0.70),
        (JointLimit::new(X, -72.0, 0.0), 0.08),
        (JointLimit::new(X, 0.0, 75.0), 0.04),
        (JointLimit::new(X, -90.0, 0.0), 0.02),
        (JointLimit::new(X, 0.0, 65.0), 0.02),
        (JointLimit::new(X, -45.0, 0.0), 0.02),
    ];
    const BT: &[(JointLimit, f32)] = &[
        (JointLimit::new(X, -72.0, 0.0), 0.64),
        (JointLimit::new(X, -75.0, 0.0), 0.06),
        (JointLimit::new(X, 0.0, 90.0), 0.05),
        (JointLimit::new(X, 0.0, 72.0), 0.04),
        (JointLimit::new(X, -45.0, 0.0), 0.02),
        (JointLimit::new(X, -40.0, 0.0), 0.02),
    ];
    match bone {
        "door_dside_f" => DF,
        "door_pside_f" => PF,
        "door_dside_r" => DR,
        "door_pside_r" => PR,
        "bonnet" => BN,
        "boot" => BT,
        _ => &[],
    }
}

/// Vanilla envelope of a hinged part: (axes seen, smallest opening, largest opening) in degrees
/// over every corpus record of that bone name. A limit outside it is something
/// no vanilla car does (a finding, not an error).
pub fn vanilla_envelope(bone: &str) -> Option<(&'static [Axis], f32, f32)> {
    use Axis::*;
    match bone {
        "door_dside_f" => Some((&[Z, Y, X], 45.0, 160.0)),
        "door_pside_f" => Some((&[Z, Y, X], 60.0, 180.0)),
        "door_dside_r" => Some((&[Z, X, Y], 25.0, 180.0)),
        "door_pside_r" => Some((&[Z, Y, X], 42.0, 180.0)),
        "bonnet" => Some((&[X], 13.5, 110.0)),
        "boot" => Some((&[X, Z, Y], 30.0, 180.0)),
        _ => None,
    }
}

/// Bone names that carry a rotation limit in the vanilla corpus (43 names over 5,826 records):
/// the hinges plus turrets, landing gear, hatches and a handful of one-offs. A
/// joint on any other bone is unusual (a finding, not an error).
pub fn is_vanilla_jointed(bone: &str) -> bool {
    const NAMES: &[&str] = &[
        "cargodoor", "carriage", "door_hatch_l", "door_hatch_r", "extra_3", "extra_5", "extra_7", "extra_8", "f_wing_l", "f_wing_r", "flaps", "light_cover", "misc_e", "roof", "scoop", "tow_arm",
    ];
    vanilla_default(bone).is_some() || NAMES.contains(&bone) || bone.starts_with("turret_") || bone.starts_with("gear_")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(kv: &[(&str, &str)]) -> Vec<(String, String)> {
        kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn zmodeler_mapping_matches_author_export() {
        // reference.z3d options -> the author's reference.yft records
        let b = from_zmodeler(&props(&[("RotX", "0, 45"), ("RotY", "0, 0"), ("RotZ", "0, 0")])).unwrap();
        assert_eq!(b, JointLimit::new(Axis::X, 0.0, 45.0));
        let t = from_zmodeler(&props(&[("Flags", "E"), ("RotX", "-75, 0"), ("RotY", "0, 0"), ("RotZ", "0, 0")])).unwrap();
        assert_eq!(t, JointLimit::new(Axis::X, -75.0, 0.0));
        let d = from_zmodeler(&props(&[("RotX", "0, 0"), ("RotY", "0, 70"), ("RotZ", "0, 0")])).unwrap();
        assert_eq!(d, JointLimit::new(Axis::Z, -70.0, 0.0));
        let p = from_zmodeler(&props(&[("RotX", "0, 0"), ("RotY", "-70, 0"), ("RotZ", "0, 0")])).unwrap();
        assert_eq!(p, JointLimit::new(Axis::Z, 0.0, 70.0));
        assert_eq!(p.format(), "Z,0,70");
        assert!(from_zmodeler(&props(&[("RotX", "0, 0"), ("RotY", "0, 0")])).is_none());
    }

    #[test]
    fn text_round_trip() {
        for s in ["Z,-72,0", "X,0,45.5", "Y,-140,0"] {
            let j = JointSetting::parse(s).unwrap();
            assert_eq!(j.format(), s);
        }
        for s in ["slide Y,-1.25,0", "slide Z,0,5.6"] {
            let j = JointSetting::parse(s).unwrap();
            assert_eq!((j.format(), j.limit()), (s.to_string(), None));
            let (mn, mx) = j.slide().unwrap().metres();
            assert_eq!(SlideLimit::from_metres(mn, mx), j.slide());
        }
        for s in ["slide", "slide none", "slide Y,1,0", "slide slide Y,0,1", "slideY,0,1"] {
            assert_eq!(JointSetting::parse(s), None, "{s}");
        }
        assert_eq!(JointSetting::parse("none"), Some(JointSetting::None));
        assert!(JointSetting::parse("Q,0,1").is_none());
        assert!(JointSetting::parse("X,10,0").is_none());
        let (mn, mx) = JointLimit::new(Axis::Z, -72.0, 0.0).radians();
        assert_eq!(JointLimit::from_radians(mn, mx), Some(JointLimit::new(Axis::Z, -72.0, 0.0)));
    }
}
