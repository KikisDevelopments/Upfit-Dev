//! UVs of the same part's other LOD meshes: what the UV
//! editor draws faintly behind the edited L0 so a modder sees whether L1..L4 still follow the
//! map after an L0 UV edit.
//!
//! "Same part": the other LOD slots (`L0`..`L4`, not `[COL]`, not property slots) of the same
//! compound when the node is a compound slot; otherwise mesh nodes whose bone name is the same
//! (the exporter's rule: case-insensitive, `_L0`..`_L4` / ` L3` suffix and `[ ]` ignored) with a
//! different LOD level. Triangles are returned in UV space of the requested channel (no 3D
//! mapping is needed: each LOD carries its own UVs); a LOD whose mesh lacks that channel is
//! listed with `has_channel = false` and no triangles.

use serde::Serialize;
use upfit_scene::{LodLevel, NodeKind, Scene};

use crate::copy_impl::{bone_key, split_lod};
use crate::{node_mesh, MeshError};

/// UVs of one other LOD of the part.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LodUvs {
    pub node: usize,
    pub name: String,
    /// 0..4.
    pub level: u8,
    pub has_channel: bool,
    /// UV triangles (corner UVs) of the whole LOD mesh on the channel.
    pub triangles: Vec<[[f32; 2]; 3]>,
}

/// LOD level of a node: its compound slot level, else its name suffix (`_L2`), else 0.
pub fn lod_level(scene: &Scene, node: usize) -> Option<u8> {
    let n = scene.nodes.get(node)?;
    if let Some(slot) = n.lod {
        return match slot.level {
            LodLevel::L(k) => Some(k),
            _ => None,
        };
    }
    let (_, sfx) = split_lod(&n.name);
    if sfx.to_ascii_lowercase().contains("[col]") {
        return None;
    }
    Some(sfx.bytes().last().filter(|b| b.is_ascii_digit()).map_or(0, |b| b - b'0'))
}

/// The other LOD meshes of `node`'s part with their UVs on `channel`, sorted by level.
pub fn lod_uvs(scene: &Scene, node: usize, channel: u8) -> Result<Vec<LodUvs>, MeshError> {
    node_mesh(scene, node)?;
    let me = &scene.nodes[node];
    let Some(level) = lod_level(scene, node) else { return Ok(Vec::new()) };
    let compound = me.parent.filter(|&p| scene.nodes[p].kind == NodeKind::Compound && me.lod.is_some());
    let candidates: Vec<usize> = match compound {
        Some(p) => scene.nodes[p].children.clone(),
        None => {
            let key = bone_key(&me.name);
            (0..scene.nodes.len()).filter(|&i| bone_key(&scene.nodes[i].name) == key).collect()
        }
    };
    let mut out = Vec::new();
    for i in candidates {
        if i == node || scene.nodes[i].mesh.is_none() || upfit_scene::edit_collision::is_col_node(&scene.nodes[i]) {
            continue;
        }
        let Some(l) = lod_level(scene, i) else { continue };
        if l == level || l > 4 {
            continue;
        }
        let (_, m) = node_mesh(scene, i)?;
        let uvs = m.uvs.get(channel as usize);
        let triangles = match uvs {
            Some(u) if u.len() == m.positions.len() => m.indices.chunks_exact(3).map(|t| [u[t[0] as usize], u[t[1] as usize], u[t[2] as usize]]).collect(),
            _ => Vec::new(),
        };
        out.push(LodUvs { node: i, name: scene.nodes[i].name.clone(), level: l, has_channel: uvs.is_some(), triangles });
    }
    out.sort_by_key(|x| (x.level, x.node));
    Ok(out)
}
