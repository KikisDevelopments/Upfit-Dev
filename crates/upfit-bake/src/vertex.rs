//! Which vertex colour channel may hold baked AO.
//!
//! GTA V vehicle shaders read Colour0 (`Mesh::colors[0]`, RGBA) per shader
//! (measured on the vanilla corpus, and the app's vertex paint panel): on the
//! generic shaders R = ambient occlusion (255 = none), G = crash deformation, B = burnt
//! overlay, A = shader-specific (glass tint, badge opacity, snow, light id). On emissive shaders
//! R is the light's BRIGHTNESS, so AO there would dim the light. Dirt is a texture, not a vertex
//! colour.
//!
//! Rule used here (conservative): AO goes into Colour0 RED, and only into vertices whose faces
//! all use a shader on the allow-list below; vertices touching anything else (emissive, glass,
//! decals, badges, unknown or missing shader) keep their colour, and a mesh with no allowed
//! sub-mesh is refused with the reason. G, B and A are never written.

use serde::{Deserialize, Serialize};
use upfit_scene::Scene;

/// A colour set + component of a mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VertexChannel {
    /// Colour set (0 = Colour0).
    pub set: usize,
    /// 0 = R, 1 = G, 2 = B, 3 = A.
    pub component: usize,
    /// The mesh has no colour set yet: the bake adds Colour0 filled white (the exporter's
    /// default for meshes without colours, so nothing else changes) before writing.
    pub add_set: bool,
}

impl VertexChannel {
    pub fn label(&self) -> String {
        format!("Colour{} {}", self.set, ["R", "G", "B", "A"][self.component.min(3)])
    }
}

/// Shaders whose Colour0 red is ambient occlusion.
pub fn red_is_ao(shader: &str) -> bool {
    let s = shader.trim().to_ascii_lowercase();
    let s = s.strip_suffix(".sps").unwrap_or(&s);
    s.starts_with("vehicle_paint")
        || s.starts_with("vehicle_mesh")
        || s.starts_with("vehicle_interior")
        || s == "vehicle_shuts"
        || s == "vehicle_tire"
        || s.starts_with("vehicle_detail")
        || s == "vehicle_generic"
        || s == "vehicle_cutout"
        || s == "vehicle_blurredrotor"
        || s == "vehicle_nosplash"
        || s == "vehicle_nowater"
}

/// Why a shader's red channel is not AO (plain words), None when it is.
fn red_reason(shader: Option<&str>) -> Option<String> {
    let Some(sh) = shader.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()) else {
        return Some("a material has no GTA shader yet, so the meaning of its vertex colours is unknown".into());
    };
    if red_is_ao(&sh) {
        return None;
    }
    Some(if sh.contains("emissive") || sh.contains("lights") {
        format!("{sh} uses vertex red as light brightness")
    } else if sh.contains("glass") {
        format!("{sh} (glass) has no AO channel; its alpha is the tint switch")
    } else if sh.contains("decal") || sh.contains("badge") {
        format!("{sh} uses vertex colours for decal opacity")
    } else {
        format!("no known AO channel for {sh}")
    })
}

/// The channel an AO vertex bake may write for `node`, or the reason it may not. A mesh whose
/// materials are only partly safe (a bonnet with a glass sub-mesh) is accepted: the bake then
/// writes only the vertices of the safe sub-meshes ([`safe_vertices`]) and leaves the others
/// untouched. Refused when no sub-mesh is safe.
pub fn safe_vertex_colour_channel(scene: &Scene, node: usize) -> Result<VertexChannel, String> {
    let n = scene.nodes.get(node).ok_or_else(|| format!("node {node} does not exist"))?;
    let mi = n.mesh.ok_or_else(|| format!("{} has no geometry", n.name))?;
    let m = scene.meshes.get(mi).ok_or_else(|| format!("{} has no geometry", n.name))?;
    if m.submeshes.is_empty() {
        return Err(format!("{} has no material", n.name));
    }
    let mut first_reason = None;
    let mut any_safe = false;
    for sm in &m.submeshes {
        let shader = scene.materials.get(sm.material).and_then(|x| x.shader.as_deref());
        match red_reason(shader) {
            None => any_safe = true,
            Some(r) => {
                first_reason.get_or_insert(r);
            }
        }
    }
    if !any_safe {
        return Err(first_reason.unwrap_or_else(|| "no safe channel".into()));
    }
    Ok(VertexChannel { set: 0, component: 0, add_set: m.colors.is_empty() })
}

/// Per vertex of `node`'s mesh: true when every face using it has a material whose Colour0 red
/// is AO (vertices shared with an emissive / glass / decal face are never written), plus the
/// reasons for the sub-meshes that were left out.
pub fn safe_vertices(scene: &Scene, node: usize) -> (Vec<bool>, Vec<String>) {
    let Some(m) = scene.nodes.get(node).and_then(|n| n.mesh).and_then(|mi| scene.meshes.get(mi)) else { return (Vec::new(), Vec::new()) };
    let mut used = vec![false; m.positions.len()];
    let mut blocked = vec![false; m.positions.len()];
    let mut reasons = Vec::new();
    for sm in &m.submeshes {
        let shader = scene.materials.get(sm.material).and_then(|x| x.shader.as_deref());
        let r = red_reason(shader);
        let end = (sm.start + sm.count).min(m.indices.len() as u32) as usize;
        for &v in &m.indices[sm.start as usize..end] {
            if let Some(x) = used.get_mut(v as usize) {
                *x = true;
            }
            if r.is_some() {
                if let Some(x) = blocked.get_mut(v as usize) {
                    *x = true;
                }
            }
        }
        if let Some(r) = r {
            let name = scene.materials.get(sm.material).map(|x| x.name.as_str()).unwrap_or("?");
            reasons.push(format!("material {name}: {r}"));
        }
    }
    (used.iter().zip(&blocked).map(|(u, b)| *u && !*b).collect(), reasons)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_list() {
        assert!(red_is_ao("vehicle_paint1"));
        assert!(red_is_ao("vehicle_paint3_enveff"));
        assert!(red_is_ao("vehicle_mesh"));
        assert!(red_is_ao("vehicle_interior2"));
        assert!(!red_is_ao("vehicle_lightsemissive"));
        assert!(!red_is_ao("vehicle_vehglass"));
        assert!(!red_is_ao("vehicle_decal"));
        assert!(red_reason(Some("vehicle_dash_emissive")).unwrap().contains("brightness"));
        assert!(red_reason(None).is_some());
    }
}
