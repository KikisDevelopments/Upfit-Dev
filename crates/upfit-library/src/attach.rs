//! Virtual attach points (asked for by the app): `roof` is not a
//! vanilla bone, so a part asked to sit on the `roof` is attached to `chassis` with an offset
//! that puts the bottom centre of its L0 bounds on the roof surface, found by a downward ray
//! through the centre of the body's L0 bounds (wheels, collision, `Options` and L1+ excluded).
//! Same rule as the app's Library tab (`library_panel.rs::roof_point/place_on`), in document
//! space, so the CLI places parts exactly like the app.

use glam::{Mat4, Vec3};
use upfit_scene::{LodLevel, Scene};

/// Names that resolve to a virtual point when the project has no node of that name.
pub const VIRTUAL_POINTS: &[&str] = &["roof"];

pub fn is_virtual(name: &str) -> bool {
    VIRTUAL_POINTS.iter().any(|v| v.eq_ignore_ascii_case(name.trim()))
}

/// Visible full-detail geometry: L0 slots or untagged meshes, not collision, not `Options`, not L1+ by name.
pub fn lod0_visible(s: &Scene, i: usize) -> bool {
    let mut k = Some(i);
    let mut first = true;
    while let Some(j) = k {
        let n = &s.nodes[j];
        let l = n.name.to_ascii_lowercase();
        if l.contains("[col]") || l.trim() == "options" {
            return false;
        }
        if first || n.lod.is_some() {
            if let Some(lod) = n.lod {
                if !matches!(lod.level, LodLevel::L(0) | LodLevel::None) {
                    return false;
                }
            }
        }
        if ["_l1", "_l2", "_l3", "_l4", " l1", " l2", " l3", " l4"].iter().any(|s| l.ends_with(s)) {
            return false;
        }
        first = false;
        k = n.parent;
    }
    true
}

/// World-space bounds of the meshes passing `filter`.
pub fn bounds(s: &Scene, filter: impl Fn(usize) -> bool) -> Option<(Vec3, Vec3)> {
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for (i, n) in s.nodes.iter().enumerate() {
        let Some(m) = n.mesh.and_then(|m| s.meshes.get(m)) else { continue };
        if !filter(i) {
            continue;
        }
        let w = s.world_transform(i);
        for p in &m.positions {
            let q = w.transform_point3(Vec3::from(*p));
            mn = mn.min(q);
            mx = mx.max(q);
        }
    }
    (mn.x <= mx.x).then_some((mn, mx))
}

fn is_wheel(s: &Scene, i: usize) -> bool {
    let mut k = Some(i);
    while let Some(j) = k {
        if s.nodes[j].name.to_ascii_lowercase().contains("wheel") {
            return true;
        }
        k = s.nodes[j].parent;
    }
    false
}

/// Roof surface point (document space, Y up): highest hit of a downward ray through the centre
/// of the body's visible L0 bounds. None when there is no geometry under the ray.
pub fn roof_point(s: &Scene) -> Option<Vec3> {
    let body = |i: usize| lod0_visible(s, i) && !is_wheel(s, i);
    let (mn, mx) = bounds(s, body)?;
    let c = (mn + mx) * 0.5;
    let (x, z) = (c.x, c.z);
    let mut best: Option<f32> = None;
    for (i, n) in s.nodes.iter().enumerate() {
        let Some(m) = n.mesh.and_then(|m| s.meshes.get(m)) else { continue };
        if !body(i) {
            continue;
        }
        let w = s.world_transform(i);
        let p: Vec<Vec3> = m.positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect();
        for t in m.indices.chunks_exact(3) {
            let (a, b, cc) = (p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]);
            // barycentric in the XZ plane
            let d = (b.z - cc.z) * (a.x - cc.x) + (cc.x - b.x) * (a.z - cc.z);
            if d.abs() < 1e-12 {
                continue;
            }
            let l1 = ((b.z - cc.z) * (x - cc.x) + (cc.x - b.x) * (z - cc.z)) / d;
            let l2 = ((cc.z - a.z) * (x - cc.x) + (a.x - cc.x) * (z - cc.z)) / d;
            let l3 = 1.0 - l1 - l2;
            if l1 < -1e-6 || l2 < -1e-6 || l3 < -1e-6 {
                continue;
            }
            let y = l1 * a.y + l2 * b.y + l3 * cc.y;
            if best.is_none_or(|b| y > b) {
                best = Some(y);
            }
        }
    }
    best.map(|y| Vec3::new(x, y, z))
}

/// Offset (bone-local) that puts the bottom centre of `[part_min, part_max]` on `surface`.
pub fn place_on(bone_world: Mat4, surface: Vec3, part_min: Vec3, part_max: Vec3) -> Vec3 {
    let local = bone_world.inverse().transform_point3(surface);
    let bottom = Vec3::new((part_min.x + part_max.x) * 0.5, part_min.y, (part_min.z + part_max.z) * 0.5);
    local - bottom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roof_placement_offset() {
        // same numbers as the app's test (library_panel.rs)
        let bone = Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0));
        let off = place_on(bone, Vec3::new(0.0, 1.6, 0.1), Vec3::new(0.9, -0.1, -0.2), Vec3::new(1.1, 0.1, 0.2));
        assert!((off - Vec3::new(-1.0, 1.2, 0.1)).length() < 1e-5, "{off}");
    }

    #[test]
    fn roof_ray_hits_the_top() {
        let mut s = Scene::default();
        let n = s.add_node(upfit_scene::Node::new("body", upfit_scene::NodeKind::Mesh), None);
        // a 2 x 1.5 x 4 box top face at y = 1.5 (two triangles) + bottom at y = 0
        let m = upfit_scene::Mesh {
            name: "b".into(),
            positions: vec![[-1.0, 1.5, -2.0], [1.0, 1.5, -2.0], [1.0, 1.5, 2.0], [-1.0, 1.5, 2.0], [-1.0, 0.0, -2.0], [1.0, 0.0, -2.0], [1.0, 0.0, 2.0], [-1.0, 0.0, 2.0]],
            normals: None,
            tangents: None,
            uvs: vec![],
            colors: vec![],
            indices: vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7],
            submeshes: vec![],
            source_id: None,
        };
        s.meshes.push(m);
        s.nodes[n].mesh = Some(0);
        let p = roof_point(&s).unwrap();
        assert!((p - Vec3::new(0.0, 1.5, 0.0)).length() < 1e-5, "{p}");
    }
}
