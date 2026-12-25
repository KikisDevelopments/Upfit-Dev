//! Occluder geometry: the BVH is `upfit_scene::vcol::Bvh` (median-split binary BVH, any-hit
//! ray queries; the same one the app's vertex-paint AO uses), fed here with world-space
//! triangles of the chosen occluder set.

use crate::Occluders;
use glam::{Mat4, Vec3};
use upfit_scene::{LodLevel, NodeKind, Scene};

pub use upfit_scene::vcol::Bvh;

/// True for nodes drawn at L0 in the exported car: mesh, not a lower LOD / `[COL]` slot, not
/// disabled, not inside ZModeler's never-exported `Options` subtree.
pub fn drawn_at_l0(scene: &Scene, node: usize) -> bool {
    let n = &scene.nodes[node];
    if n.mesh.is_none() || n.name.contains("[COL]") {
        return false;
    }
    if let Some(l) = n.lod {
        if !(l.is_l0_or_none()) || l.level == LodLevel::Collision {
            return false;
        }
    }
    if upfit_scene::disabled::is_disabled_effective(scene, node) {
        return false;
    }
    let mut cur = n.parent;
    while let Some(p) = cur {
        if scene.nodes[p].name.trim().eq_ignore_ascii_case("options") {
            return false;
        }
        cur = scene.nodes[p].parent;
    }
    true
}

/// Mesh nodes a selection stands for: compound parts -> their L0 / non-LOD slots; mesh nodes as
/// given; duplicates removed, order kept.
pub fn expand_targets(scene: &Scene, nodes: &[usize]) -> Vec<usize> {
    let mut out = Vec::new();
    for &n in nodes {
        let Some(nd) = scene.nodes.get(n) else { continue };
        if nd.kind == NodeKind::Compound {
            for &c in &nd.children {
                if scene.nodes[c].mesh.is_some() && drawn_at_l0(scene, c) && !out.contains(&c) {
                    out.push(c);
                }
            }
        }
        if nd.mesh.is_some() && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

fn is_glass(scene: &Scene, material: usize) -> bool {
    scene.materials.get(material).and_then(|m| m.shader.as_deref()).map(|s| s.to_ascii_lowercase().contains("glass")).unwrap_or(false)
}

/// World-space triangles of the occluder set.
pub fn occluder_triangles(scene: &Scene, targets: &[usize], occ: Occluders) -> Vec<[[f32; 3]; 3]> {
    let nodes: Vec<usize> = match occ {
        Occluders::Selection => targets.to_vec(),
        _ => (0..scene.nodes.len()).filter(|&i| drawn_at_l0(scene, i) || targets.contains(&i)).collect(),
    };
    let mut tris = Vec::new();
    for n in nodes {
        let Some(m) = scene.nodes[n].mesh.and_then(|mi| scene.meshes.get(mi)) else { continue };
        let w: Mat4 = scene.world_transform(n);
        let wp: Vec<Vec3> = m.positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect();
        for sm in &m.submeshes {
            if occ == Occluders::WholeCarWithoutGlass && is_glass(scene, sm.material) {
                continue;
            }
            let end = (sm.start + sm.count).min(m.indices.len() as u32) as usize;
            for t in m.indices[sm.start as usize..end].chunks_exact(3) {
                if let (Some(a), Some(b), Some(c)) = (wp.get(t[0] as usize), wp.get(t[1] as usize), wp.get(t[2] as usize)) {
                    tris.push([a.to_array(), b.to_array(), c.to_array()]);
                }
            }
        }
    }
    tris
}
