//! Selection helpers (ZModeler `Select` tab): open (boundary) edges, non-manifold
//! edges / vertices, by smoothing (faces connected without crossing a hard edge), hard edges,
//! degenerate faces and isolated vertices. Pure queries on a [`Topology`] (ids are its logical
//! vertices / edges and triangle ids); circle / polyline selection are UI-side.

use std::collections::BTreeSet;

use upfit_scene::{Mesh, Scene};

use crate::{MeshError, Topology};

/// Edges used by exactly one face (holes, open borders).
pub fn open_edges(t: &Topology) -> BTreeSet<u32> {
    (0..t.edge_count() as u32).filter(|&e| t.faces_of_edge(e).len() == 1).collect()
}

/// Edges used by three or more faces.
pub fn non_manifold_edges(t: &Topology) -> BTreeSet<u32> {
    (0..t.edge_count() as u32).filter(|&e| t.faces_of_edge(e).len() > 2).collect()
}

/// Non-manifold vertices: on a non-manifold edge, or "bow-tie" vertices whose faces form more
/// than one fan (two pieces touching at a single corner).
pub fn non_manifold_vertices(t: &Topology) -> BTreeSet<u32> {
    crate::find_impl::non_manifold_vertices(t)
}

/// Hard edges (the render normals on the two sides differ: a crease).
pub fn hard_edges(t: &Topology, m: &Mesh) -> BTreeSet<u32> {
    (0..t.edge_count() as u32).filter(|&e| t.faces_of_edge(e).len() == 2 && t.is_hard_edge(m, e)).collect()
}

/// Select by smoothing: every face reachable from `seeds` through edges that are NOT hard (and
/// not open / non-manifold). ZModeler's "by smoothing group".
pub fn by_smoothing(t: &Topology, m: &Mesh, seeds: &BTreeSet<u32>) -> BTreeSet<u32> {
    crate::find_impl::by_smoothing(t, m, seeds)
}

/// Faces with (near) zero area: area below `min_area` (m^2) or two corners on the same logical
/// vertex. `1e-10` is a good default.
pub fn degenerate_faces(t: &Topology, min_area: f32) -> BTreeSet<u32> {
    (0..t.face_count() as u32)
        .filter(|&f| {
            let [a, b, c] = t.faces[f as usize];
            a == b || b == c || a == c || 0.5 * t.face_normal_raw(f).length() < min_area
        })
        .collect()
}

/// Logical vertices used by no face.
pub fn isolated_vertices(t: &Topology) -> BTreeSet<u32> {
    (0..t.vertex_count() as u32).filter(|&v| t.faces_of_vertex(v).is_empty()).collect()
}

/// Counts for `upfit-cli mesh select-info` and the UI status line.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct SelectInfo {
    pub node: usize,
    pub name: String,
    pub faces: usize,
    pub edges: usize,
    pub vertices: usize,
    pub open_edges: usize,
    /// Number of open boundary loops (holes + outer borders).
    pub boundary_loops: usize,
    pub non_manifold_edges: usize,
    pub non_manifold_vertices: usize,
    pub hard_edges: usize,
    pub degenerate_faces: usize,
    pub isolated_vertices: usize,
    /// Faces in the largest smoothing region / number of smoothing regions.
    pub smoothing_regions: usize,
}

/// All the counts above for one node.
pub fn select_info(scene: &Scene, node: usize) -> Result<SelectInfo, MeshError> {
    crate::find_impl::select_info(scene, node)
}
