//! The app's door to the mesh-editing core (crate `upfit-mesh` +
//! `upfit_scene::edit_mesh`). Every geometry change the app makes goes through here or through
//! `upfit_mesh::*` directly, so the UI code never implements mesh algorithms itself.

use std::collections::BTreeSet;

use upfit_mesh::{ElementKind, SubSelection};
use upfit_scene::edit::SceneEdit;

use crate::selection::{NodeId, SelectMode, Selection};
use crate::subsel::Topo;

/// Meshes whose geometry the (applied) edit changed.
pub fn geometry_meshes(e: &SceneEdit) -> Vec<usize> {
    let mut v = Vec::new();
    e.geometry_meshes(&mut v);
    v.sort_unstable();
    v.dedup();
    v
}

pub fn is_mesh_edit(e: &SceneEdit) -> bool {
    !geometry_meshes(e).is_empty()
}

/// Set positions of raw vertices of `node`'s mesh (node-local coordinates) as ONE undoable,
/// journaled edit: the core moves whole logical vertices and recomputes the touched normals
/// with smoothing groups kept (`upfit_mesh::xform::set_positions_edit`).
pub fn set_positions(doc: &upfit_scene::Scene, node: usize, moves: &[(u32, [f32; 3])], label: &str) -> Result<SceneEdit, String> {
    match upfit_mesh::xform::set_positions_edit(doc, node, moves) {
        Ok(Some(e)) => Ok(relabel(e, label)),
        Ok(None) => Err("nothing moved".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// Give a core edit the app's label ("Move 12 vertices").
fn relabel(e: SceneEdit, label: &str) -> SceneEdit {
    match e {
        SceneEdit::Mesh(mut m) => {
            m.label = label.to_string();
            SceneEdit::Mesh(m)
        }
        SceneEdit::Batch { edits, .. } => SceneEdit::Batch { label: label.to_string(), edits },
        e => e,
    }
}

/// The current level's selection on `node` as a core [`SubSelection`] (logical ids).
pub fn sub_selection(sel: &Selection, node: NodeId, t: &Topo) -> SubSelection {
    match sel.mode {
        SelectMode::Vertex => SubSelection::vertices(sel.verts.get(&node).into_iter().flatten().filter_map(|&v| t.logical.get(v as usize).copied()).collect::<BTreeSet<u32>>()),
        SelectMode::Edge => SubSelection::edges(sel.edges.get(&node).into_iter().flatten().filter_map(|p| t.raw_edge.get(p).copied()).collect::<BTreeSet<u32>>()),
        SelectMode::Polygon | SelectMode::Element => SubSelection::faces(sel.faces.get(&node).into_iter().flatten().copied()),
        SelectMode::Object => SubSelection::new(ElementKind::Face),
    }
}

/// Nodes that carry a sub-selection at the current level.
pub fn selected_nodes(sel: &Selection) -> Vec<NodeId> {
    match sel.mode {
        SelectMode::Vertex => sel.verts.keys().copied().collect(),
        SelectMode::Edge => sel.edges.keys().copied().collect(),
        SelectMode::Polygon | SelectMode::Element => sel.faces.keys().copied().collect(),
        SelectMode::Object => sel.nodes.clone(),
    }
}
