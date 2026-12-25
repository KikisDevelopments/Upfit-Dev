//! Part classification for the auto-LOD rules: node / bone names first, then material shaders,
//! then size. Every decision carries a human-readable source string for the review UI.

use serde::{Deserialize, Serialize};
use upfit_scene::Scene;

/// Part category a rule is keyed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartCategory {
    /// `bodyshell`, `chassis` (main body mesh).
    BodyShell,
    /// Doors, bonnet, boot, wings/fenders (hinged or bolted body panels).
    Panel,
    /// `bumper_f/r`.
    Bumper,
    /// Wheel / tyre / hub meshes (`wheel_*`, `wheelmesh_*`).
    Wheel,
    /// Windows / windscreens (`window_*`, `windscreen*`), glass shaders, breakable glass.
    Glass,
    /// Seats, dash, steering wheel, dials, interior trim.
    Interior,
    /// Engine bay / engine / exhaust details under the bonnet.
    EngineBay,
    /// Head / tail / brake / indicator / reversing light housings and lenses.
    Lights,
    /// Siren and emissive light meshes (`siren*`, `vehicle_lightsemissive`, `emissive` shaders).
    Emissive,
    /// Lightbars, push bars, police equipment (`lightbar`, `pushbar`, `misc_*`).
    Equipment,
    /// Antennas, badges, wipers, mirrors, handles: small details.
    SmallDetail,
    /// `extra_N` parts.
    Extra,
    /// Number plates (`platelight`, `numberplate`, plate shaders).
    Plate,
    /// Underbody / suspension / chassis_lowlod detail.
    Underbody,
    Other,
}

impl PartCategory {
    pub const ALL: [PartCategory; 15] = [
        PartCategory::BodyShell,
        PartCategory::Panel,
        PartCategory::Bumper,
        PartCategory::Wheel,
        PartCategory::Glass,
        PartCategory::Interior,
        PartCategory::EngineBay,
        PartCategory::Lights,
        PartCategory::Emissive,
        PartCategory::Equipment,
        PartCategory::SmallDetail,
        PartCategory::Extra,
        PartCategory::Plate,
        PartCategory::Underbody,
        PartCategory::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PartCategory::BodyShell => "Body shell",
            PartCategory::Panel => "Doors / bonnet / boot",
            PartCategory::Bumper => "Bumpers",
            PartCategory::Wheel => "Wheels",
            PartCategory::Glass => "Glass",
            PartCategory::Interior => "Interior",
            PartCategory::EngineBay => "Engine bay",
            PartCategory::Lights => "Lights / lenses",
            PartCategory::Emissive => "Sirens / emissive",
            PartCategory::Equipment => "Lightbar / equipment",
            PartCategory::SmallDetail => "Small details",
            PartCategory::Extra => "Extras",
            PartCategory::Plate => "Plates",
            PartCategory::Underbody => "Underbody",
            PartCategory::Other => "Other",
        }
    }

    /// Glass and emissive / siren meshes are never merged into other materials.
    pub fn protected_materials(self) -> bool {
        matches!(self, PartCategory::Glass | PartCategory::Emissive)
    }
}

/// Category from a bone / node name (lower-case, LOD suffix stripped). None = unknown name.
pub fn category_from_name(name: &str) -> Option<PartCategory> {
    use PartCategory as C;
    let n = name.to_ascii_lowercase();
    let n = n.trim_matches(|c| c == '[' || c == ']');
    let starts = |p: &str| n.starts_with(p);
    let has = |p: &str| n.contains(p);
    Some(if starts("extra_") {
        C::Extra
    } else if starts("siren") || has("emissive") || starts("lightbar_light") {
        C::Emissive
    } else if starts("window") || starts("windscreen") || has("glass") {
        C::Glass
    } else if starts("wheel") || starts("tyre") || starts("hub_") {
        C::Wheel
    } else if starts("bodyshell") || n == "chassis" {
        C::BodyShell
    } else if starts("chassis_lowlod") || has("suspension") || has("underbody") || starts("transmission") || has("axle") || starts("swingarm") {
        C::Underbody
    } else if starts("bumper") {
        C::Bumper
    } else if starts("door_") || starts("bonnet") || starts("boot") || starts("wing_") || starts("tailgate") || starts("hood") || starts("trunk") {
        C::Panel
    } else if starts("headlight") || starts("taillight") || starts("brakelight") || starts("indicator") || starts("reversinglight") || starts("extralight") || starts("neon") || starts("light_") {
        C::Lights
    } else if has("plate") {
        C::Plate
    } else if starts("seat") || starts("steering") || starts("dials") || starts("dash") || has("interior") || starts("gear") || starts("pedal") || starts("handbrake") || starts("roll_cage") || starts("rollcage") || starts("cage") {
        C::Interior
    } else if starts("engine") || starts("exhaust") || has("engine") || starts("intake") || starts("radiator") {
        C::EngineBay
    } else if has("lightbar") || has("pushbar") || has("push_bar") || starts("misc_") || has("spotlight") || has("bullbar") || has("radio") || has("computer") || has("laptop") || has("partition") {
        C::Equipment
    } else if has("antenna") || has("aerial") || has("badge") || has("wiper") || has("mirror") || has("handle") || has("emblem") || has("logo") || starts("spoiler") || has("vent") {
        C::SmallDetail
    } else {
        return None;
    })
}

/// Shader-based category (wins for glass / emissive even over the name: a lens with a glass
/// shader inside `headlight_l` stays a light, but a part made only of glass is glass).
fn category_from_shaders(shaders: &[(String, usize)]) -> Option<(PartCategory, String)> {
    let total: usize = shaders.iter().map(|s| s.1).sum();
    if total == 0 {
        return None;
    }
    let share = |pred: &dyn Fn(&str) -> bool| shaders.iter().filter(|(s, _)| pred(s)).map(|s| s.1).sum::<usize>() as f32 / total as f32;
    let glass = share(&|s| s.contains("glass") || s.contains("vehglass"));
    if glass >= 0.999 {
        return Some((PartCategory::Glass, "shader: all glass".into()));
    }
    let emis = share(&|s| s.contains("emissive") || s.contains("lightsemissive"));
    if emis >= 0.999 {
        return Some((PartCategory::Emissive, "shader: all emissive".into()));
    }
    None
}

/// Shader names (lower-case) of a mesh node with their triangle counts.
pub fn shaders_of(scene: &Scene, node: usize) -> Vec<(String, usize)> {
    let Some(mi) = scene.nodes[node].mesh else { return Vec::new() };
    let m = &scene.meshes[mi];
    let mut out: Vec<(String, usize)> = Vec::new();
    for sm in &m.submeshes {
        let mat = scene.materials.get(sm.material);
        let s = mat.and_then(|m| m.shader.clone()).unwrap_or_else(|| mat.map(|m| m.name.clone()).unwrap_or_default()).to_ascii_lowercase();
        let t = sm.count as usize / 3;
        match out.iter_mut().find(|x| x.0 == s) {
            Some(x) => x.1 += t,
            None => out.push((s, t)),
        }
    }
    out
}

/// Classify the part whose L0 mesh node is `node`, given its bone name. Returns the category and
/// the reason. Order: all-glass / all-emissive shaders, then the bone name, then the node
/// name, then the enclosing bones up the tree, then size (diagonal < 0.25 m = small detail).
pub fn classify_part(scene: &Scene, node: usize, bone: &str) -> (PartCategory, String) {
    let shaders = shaders_of(scene, node);
    if let Some((c, why)) = category_from_shaders(&shaders) {
        return (c, why);
    }
    if let Some(c) = category_from_name(bone) {
        return (c, format!("bone: {bone}"));
    }
    let clean = crate::workflow::clean_name(&scene.nodes[node].name);
    if let Some(c) = category_from_name(&clean) {
        return (c, format!("name: {clean}"));
    }
    let mut p = scene.nodes[node].parent;
    while let Some(i) = p {
        let nm = crate::workflow::clean_name(&scene.nodes[i].name);
        if let Some(c) = category_from_name(&nm) {
            // a mesh inside a door / extra / interior bone inherits it, except sirens' parents
            return (c, format!("parent: {nm}"));
        }
        p = scene.nodes[i].parent;
    }
    if let Some(mi) = scene.nodes[node].mesh {
        if let Some((lo, hi)) = scene.meshes[mi].bounds() {
            let d = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
            if d < 0.25 {
                return (PartCategory::SmallDetail, format!("size: {d:.2} m"));
            }
        }
    }
    (PartCategory::Other, "no rule matched".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(category_from_name("bodyshell"), Some(PartCategory::BodyShell));
        assert_eq!(category_from_name("door_dside_f"), Some(PartCategory::Panel));
        assert_eq!(category_from_name("window_lf"), Some(PartCategory::Glass));
        assert_eq!(category_from_name("siren12"), Some(PartCategory::Emissive));
        assert_eq!(category_from_name("extra_3"), Some(PartCategory::Extra));
        assert_eq!(category_from_name("wheel_lf"), Some(PartCategory::Wheel));
        assert_eq!(category_from_name("steeringwheel"), Some(PartCategory::Interior));
        assert_eq!(category_from_name("headlight_l"), Some(PartCategory::Lights));
        assert_eq!(category_from_name("misc_c"), Some(PartCategory::Equipment));
        assert_eq!(category_from_name("bumper_r"), Some(PartCategory::Bumper));
        assert_eq!(category_from_name("zzz"), None);
    }
}
