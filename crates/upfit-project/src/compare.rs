//! Bit-exact scene comparison (round-trip tests, "did anything change?").

use crate::blob::encode_payload;
use crate::doc::{MaterialDoc, NodeDoc, NodeId, TextureDoc};
use upfit_scene::Scene;

/// Every difference between two scenes, compared bit-exactly (floats by
/// bits, so NaN == NaN and 0.0 != -0.0). Empty = identical. Node identity
/// is positional (index i of `a` vs index i of `b`).
pub fn diff_scenes(a: &Scene, b: &Scene) -> Vec<String> {
    let mut d = Vec::new();
    if a.name != b.name {
        d.push(format!("name {:?} != {:?}", a.name, b.name));
    }
    if a.space != b.space {
        d.push(format!("space {:?} != {:?}", a.space, b.space));
    }
    if a.roots != b.roots {
        d.push(format!("roots {:?} != {:?}", a.roots, b.roots));
    }
    let ids_a: Vec<NodeId> = (0..a.nodes.len() as u64).map(NodeId).collect();
    let ids_b: Vec<NodeId> = (0..b.nodes.len() as u64).map(NodeId).collect();
    if a.nodes.len() != b.nodes.len() {
        d.push(format!("node count {} != {}", a.nodes.len(), b.nodes.len()));
    } else {
        for (i, (x, y)) in a.nodes.iter().zip(&b.nodes).enumerate() {
            let (dx, dy) = (NodeDoc::from_node(x, ids_a[i], &ids_a), NodeDoc::from_node(y, ids_b[i], &ids_b));
            if dx != dy || x.lod != y.lod {
                d.push(format!("node #{i} {:?} differs:\n    {dx:?}\n    {dy:?}", x.name));
            }
        }
    }
    if a.materials.len() != b.materials.len() {
        d.push(format!("material count {} != {}", a.materials.len(), b.materials.len()));
    } else {
        for (i, (x, y)) in a.materials.iter().zip(&b.materials).enumerate() {
            if MaterialDoc::from_material(x) != MaterialDoc::from_material(y) {
                d.push(format!("material #{i} {:?} differs", x.name));
            }
        }
    }
    if a.textures.len() != b.textures.len() {
        d.push(format!("texture count {} != {}", a.textures.len(), b.textures.len()));
    } else {
        for (i, (x, y)) in a.textures.iter().zip(&b.textures).enumerate() {
            if TextureDoc::from_texture(x, None) != TextureDoc::from_texture(y, None) {
                d.push(format!("texture #{i} {:?} metadata differs", x.name));
            }
            if x.dds != y.dds {
                d.push(format!("texture #{i} {:?} DDS bytes differ", x.name));
            }
        }
    }
    if a.meshes.len() != b.meshes.len() {
        d.push(format!("mesh count {} != {}", a.meshes.len(), b.meshes.len()));
    } else {
        for (i, (x, y)) in a.meshes.iter().zip(&b.meshes).enumerate() {
            if x.name != y.name || x.source_id != y.source_id || x.submeshes != y.submeshes {
                d.push(format!("mesh #{i} {:?} metadata differs", x.name));
            }
            if encode_payload(x) != encode_payload(y) {
                d.push(format!("mesh #{i} {:?} geometry differs", x.name));
            }
        }
    }
    d
}
