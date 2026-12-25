//! Mesh editing core: what Upfit needs to reshape geometry without going back to
//! ZModeler. UI-free; the app builds the viewport tools on this API.
//!
//! * [`topo`]: logical vertices (render vertices split along UV / normal / colour seams act as
//!   one, tolerance [`topo::LOGICAL_EPS`]), edges, faces, adjacency — everything picking and
//!   hit-testing need ([`node_geometry`] gives world-space positions).
//! * [`select`]: vertex / edge / face [`SubSelection`] with conversions, grow / shrink, linked,
//!   edge loop, by material, invert, all / none.
//! * [`xform`]: translate / rotate / scale about a pivot in local or world axes, soft selection,
//!   snapping helpers; [`xform::transform_edit`] is the undoable commit,
//!   [`xform::preview_positions`] the live drag preview.
//! * [`ops`]: delete, detach, attach, duplicate, extrude, weld (+ target weld), split, flip,
//!   recalculate normals, hard / soft edges, mirror, collapse — each ONE undoable
//!   [`SceneEdit`] whose geometry part is a compact `upfit_scene::edit_mesh::MeshEdit`.
//! * [`normals`]: smoothing-group-preserving normal recomputation (shared with auto-LOD).
//! * [`build`]: provenance-tracking rebuild + delta construction (internal plumbing, public for
//!   tools that need custom operations).
//!
//! Every function takes the scene by shared reference and returns an edit; nothing here mutates
//! a document. Ids (logical vertices, edges) are only valid for the mesh they were computed on:
//! rebuild the [`Topology`] after every applied edit.
#![forbid(unsafe_code)]

pub mod axis;
mod axis_impl;
pub mod align;
mod align_impl;
pub mod build;
pub mod compound;
mod compound_impl;
pub mod copy;
mod copy_impl;
pub mod create;
mod create_impl;
pub mod facing;
pub mod instance;
pub mod find;
mod find_impl;
pub mod fixtures;
pub mod normals;
pub mod ops;
mod ops_impl;
pub mod patch;
mod patch_impl;
pub mod select;
pub mod topo;
pub mod uv;
pub mod xform;

pub use ops::*;
pub use select::{ElementKind, FaceRule, SubSelection};
pub use topo::{Topology, LOGICAL_EPS};
pub use xform::{transform_edit, Axes, Falloff, Motion, Pivot, SoftMetric, SoftSelection, Transform};

use glam::{Mat4, Vec3};
use upfit_scene::{Mesh, Scene};

/// Why a mesh operation could not be built.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum MeshError {
    #[error("node {0} does not exist")]
    NoNode(usize),
    #[error("node {0} has no mesh")]
    NoMesh(usize),
    #[error("mesh layout not supported: {0}")]
    Layout(String),
    #[error("{0}")]
    Invalid(String),
    #[error("{0} is not implemented yet")]
    NotImplemented(&'static str),
    /// The node's mesh is shared with other nodes (instances) and this tool cannot
    /// edit it for all of them. `users` = number of nodes using the mesh (>= 2). The UI can
    /// offer "make unique and continue" (`instance::make_unique`, then retry).
    #[error("this part's geometry is shared with {} other part(s) (instances): make it unique first", users - 1)]
    SharedMesh { node: usize, mesh: usize, users: usize },
}

/// Mesh index and mesh of node `node`.
pub fn node_mesh(scene: &Scene, node: usize) -> Result<(usize, &Mesh), MeshError> {
    let n = scene.nodes.get(node).ok_or(MeshError::NoNode(node))?;
    let mi = n.mesh.ok_or(MeshError::NoMesh(node))?;
    let m = scene.meshes.get(mi).ok_or(MeshError::NoMesh(node))?;
    Ok((mi, m))
}

/// Everything the viewport needs to draw and pick sub-objects of a node.
#[derive(Debug, Clone)]
pub struct NodeGeometry {
    pub node: usize,
    pub mesh: usize,
    pub world: Mat4,
    pub topo: Topology,
    /// Logical vertex positions in world space (same ids as `topo`).
    pub world_positions: Vec<Vec3>,
}

impl NodeGeometry {
    /// World-space endpoints of edge `e`.
    pub fn edge_world(&self, e: u32) -> [Vec3; 2] {
        self.topo.edges[e as usize].map(|v| self.world_positions[v as usize])
    }
    /// World-space corners of face `f`.
    pub fn face_world(&self, f: u32) -> [Vec3; 3] {
        self.topo.faces[f as usize].map(|v| self.world_positions[v as usize])
    }
}

/// Topology + world positions of node `node`'s mesh.
pub fn node_geometry(scene: &Scene, node: usize) -> Result<NodeGeometry, MeshError> {
    let (mi, m) = node_mesh(scene, node)?;
    let world = scene.world_transform(node);
    let topo = Topology::for_node(scene, node, m);
    let world_positions = topo.positions.iter().map(|p| world.transform_point3(*p)).collect();
    Ok(NodeGeometry { node, mesh: mi, world, topo, world_positions })
}

/// Nodes whose `mesh` is `mesh` (an edit of a shared mesh changes all of them).
pub fn mesh_users(scene: &Scene, mesh: usize) -> Vec<usize> {
    scene.nodes.iter().enumerate().filter(|(_, n)| n.mesh == Some(mesh)).map(|(i, _)| i).collect()
}

/// True when `edit` changes the geometry of a collision (`[COL]`) mesh node of `scene` (the
/// scene BEFORE the edit is applied).
pub fn touches_collision(scene: &Scene, edit: &upfit_scene::edit::SceneEdit) -> bool {
    let mut ms = Vec::new();
    edit.geometry_meshes(&mut ms);
    ms.iter().any(|&m| mesh_users(scene, m).iter().any(|&n| upfit_scene::edit_collision::is_col_node(&scene.nodes[n])))
}
