//! Vertex / edge / face sub-object selection of one mesh node.
//!
//! A [`SubSelection`] holds element ids of ONE kind, in the numbering of a [`Topology`] built
//! from the node's current mesh: logical vertex ids, edge ids or face (triangle) ids. Face ids are
//! the same triangle indices the app's polygon selection (`Selection::faces`) already uses, so a
//! polygon selection converts with [`SubSelection::faces`] directly.
//!
//! Conversions follow ZModeler / Blender conventions:
//! * faces -> vertices / edges: every corner / side of a selected face;
//! * vertices -> faces: [`FaceRule::Full`] (all three corners selected) or [`FaceRule::Partial`]
//!   (any corner selected); vertices -> edges: both ends (Full) or either end (Partial);
//! * edges -> faces: Full = all three sides selected, Partial = any side.

use std::collections::BTreeSet;

use crate::topo::{Topology, NO_EDGE};

/// Element level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementKind {
    Vertex,
    Edge,
    #[default]
    Face,
}

impl ElementKind {
    pub fn label(self) -> &'static str {
        match self {
            ElementKind::Vertex => "Vertex",
            ElementKind::Edge => "Edge",
            ElementKind::Face => "Polygon",
        }
    }
}

/// How lower-level elements become faces / edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FaceRule {
    /// Every element of the face (edge) is selected.
    #[default]
    Full,
    /// At least one element is selected.
    Partial,
}

/// Selected elements of one kind (ids in a [`Topology`] of the node's current mesh).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubSelection {
    pub kind: ElementKind,
    pub items: BTreeSet<u32>,
}

impl SubSelection {
    pub fn new(kind: ElementKind) -> Self {
        SubSelection { kind, items: BTreeSet::new() }
    }
    pub fn vertices(items: impl IntoIterator<Item = u32>) -> Self {
        SubSelection { kind: ElementKind::Vertex, items: items.into_iter().collect() }
    }
    pub fn edges(items: impl IntoIterator<Item = u32>) -> Self {
        SubSelection { kind: ElementKind::Edge, items: items.into_iter().collect() }
    }
    pub fn faces(items: impl IntoIterator<Item = u32>) -> Self {
        SubSelection { kind: ElementKind::Face, items: items.into_iter().collect() }
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Number of elements of `kind` in `t`.
    pub fn universe(t: &Topology, kind: ElementKind) -> u32 {
        (match kind {
            ElementKind::Vertex => t.vertex_count(),
            ElementKind::Edge => t.edge_count(),
            ElementKind::Face => t.face_count(),
        }) as u32
    }

    /// Select everything of this kind.
    pub fn all(t: &Topology, kind: ElementKind) -> Self {
        SubSelection { kind, items: (0..Self::universe(t, kind)).collect() }
    }

    /// Clear.
    pub fn none(kind: ElementKind) -> Self {
        Self::new(kind)
    }

    /// Complement within the same kind.
    pub fn invert(&self, t: &Topology) -> Self {
        SubSelection { kind: self.kind, items: (0..Self::universe(t, self.kind)).filter(|i| !self.items.contains(i)).collect() }
    }

    /// Logical vertices touched by the selection.
    pub fn vertex_set(&self, t: &Topology) -> BTreeSet<u32> {
        match self.kind {
            ElementKind::Vertex => self.items.iter().copied().filter(|&v| (v as usize) < t.vertex_count()).collect(),
            ElementKind::Edge => self.items.iter().filter_map(|&e| t.edges.get(e as usize)).flatten().copied().collect(),
            ElementKind::Face => self.items.iter().filter_map(|&f| t.faces.get(f as usize)).flatten().copied().collect(),
        }
    }

    /// Edges of the selection (faces -> their sides; vertices -> by `rule`).
    pub fn edge_set(&self, t: &Topology, rule: FaceRule) -> BTreeSet<u32> {
        match self.kind {
            ElementKind::Edge => self.items.iter().copied().filter(|&e| (e as usize) < t.edge_count()).collect(),
            ElementKind::Face => self.items.iter().filter_map(|&f| t.face_edges.get(f as usize)).flatten().copied().filter(|&e| e != NO_EDGE).collect(),
            ElementKind::Vertex => {
                let mut out = BTreeSet::new();
                for &v in &self.items {
                    if v as usize >= t.vertex_count() {
                        continue;
                    }
                    for &e in t.edges_of_vertex(v) {
                        let [a, b] = t.edges[e as usize];
                        let ok = match rule {
                            FaceRule::Full => self.items.contains(&a) && self.items.contains(&b),
                            FaceRule::Partial => true,
                        };
                        if ok {
                            out.insert(e);
                        }
                    }
                }
                out
            }
        }
    }

    /// Faces of the selection (vertices / edges -> by `rule`).
    pub fn face_set(&self, t: &Topology, rule: FaceRule) -> BTreeSet<u32> {
        match self.kind {
            ElementKind::Face => self.items.iter().copied().filter(|&f| (f as usize) < t.face_count()).collect(),
            ElementKind::Vertex => {
                let mut out = BTreeSet::new();
                for &v in &self.items {
                    if v as usize >= t.vertex_count() {
                        continue;
                    }
                    for &f in t.faces_of_vertex(v) {
                        let ok = match rule {
                            FaceRule::Full => t.faces[f as usize].iter().all(|c| self.items.contains(c)),
                            FaceRule::Partial => true,
                        };
                        if ok {
                            out.insert(f);
                        }
                    }
                }
                out
            }
            ElementKind::Edge => {
                let mut out = BTreeSet::new();
                for &e in &self.items {
                    if e as usize >= t.edge_count() {
                        continue;
                    }
                    for &f in t.faces_of_edge(e) {
                        let ok = match rule {
                            FaceRule::Full => t.face_edges[f as usize].iter().all(|x| *x == NO_EDGE || self.items.contains(x)),
                            FaceRule::Partial => true,
                        };
                        if ok {
                            out.insert(f);
                        }
                    }
                }
                out
            }
        }
    }

    /// The same selection expressed at another level.
    pub fn convert(&self, t: &Topology, kind: ElementKind, rule: FaceRule) -> SubSelection {
        let items = match kind {
            ElementKind::Vertex => self.vertex_set(t),
            ElementKind::Edge => self.edge_set(t, rule),
            ElementKind::Face => self.face_set(t, rule),
        };
        SubSelection { kind, items }
    }

    /// Grow by one ring of neighbours (vertices: across edges; edges: sharing a vertex; faces:
    /// sharing a vertex, like ZModeler's / Blender's "select more").
    pub fn grow(&self, t: &Topology) -> SubSelection {
        let mut items = self.items.clone();
        match self.kind {
            ElementKind::Vertex => {
                for &v in &self.items {
                    items.extend(t.neighbours(v));
                }
            }
            ElementKind::Edge => {
                for &e in &self.items {
                    for &v in &t.edges[e as usize] {
                        items.extend(t.edges_of_vertex(v));
                    }
                }
            }
            ElementKind::Face => {
                for &f in &self.items {
                    for &v in &t.faces[f as usize] {
                        items.extend(t.faces_of_vertex(v));
                    }
                }
            }
        }
        SubSelection { kind: self.kind, items }
    }

    /// Shrink: drop elements on the selection's border (inverse of [`Self::grow`] on closed areas).
    pub fn shrink(&self, t: &Topology) -> SubSelection {
        let inv = self.invert(t).grow(t);
        SubSelection { kind: self.kind, items: self.items.iter().copied().filter(|i| !inv.items.contains(i)).collect() }
    }

    /// Select every element connected (through shared logical vertices) to the selection.
    pub fn linked(&self, t: &Topology) -> SubSelection {
        let seeds = self.vertex_set(t);
        let verts = connected_vertices(t, &seeds);
        let all = SubSelection { kind: ElementKind::Vertex, items: verts };
        all.convert(t, self.kind, FaceRule::Full)
    }

    /// Faces (triangles) whose sub-mesh uses `material` (scene material index).
    pub fn by_material(t: &Topology, m: &upfit_scene::Mesh, material: usize) -> SubSelection {
        let subs: BTreeSet<u32> = m.submeshes.iter().enumerate().filter(|(_, s)| s.material == material).map(|(k, _)| k as u32).collect();
        SubSelection::faces((0..t.face_count() as u32).filter(|&f| subs.contains(&t.face_submesh[f as usize])))
    }

    /// Edge loop through each selected edge, on the quads the triangles form: an edge whose two
    /// triangles are nearly coplanar and for which it is the longest side of both is treated as
    /// a quad diagonal and ignored. The loop walks straight on across vertices with four
    /// (non-diagonal) edges, follows the border across border vertices with three, and stops at
    /// poles or where it closes (ZModeler / Blender "select loop"). Only for edge selections
    /// (others are returned unchanged). Cheap and approximate: on irregular triangulation it
    /// stops early rather than guessing.
    pub fn edge_loop(&self, t: &Topology) -> SubSelection {
        if self.kind != ElementKind::Edge {
            return self.clone();
        }
        let diag = |e: u32| is_quad_diagonal(t, e);
        // faces of the quads touching edge e
        let quads_of = |e: u32| -> BTreeSet<u32> {
            let mut out = BTreeSet::new();
            for &f in t.faces_of_edge(e) {
                out.insert(f);
                for &fe in &t.face_edges[f as usize] {
                    if fe != NO_EDGE && diag(fe) {
                        out.extend(t.faces_of_edge(fe));
                    }
                }
            }
            out
        };
        let mut items = self.items.clone();
        for &e0 in &self.items {
            if e0 as usize >= t.edge_count() || diag(e0) {
                continue;
            }
            for start in t.edges[e0 as usize] {
                let mut e = e0;
                let mut v = start;
                for _ in 0..t.edge_count() {
                    let ve: Vec<u32> = t.edges_of_vertex(v).iter().copied().filter(|&x| !diag(x)).collect();
                    let next = if ve.len() == 4 {
                        let q = quads_of(e);
                        ve.iter().copied().find(|&c| c != e && !t.faces_of_edge(c).iter().any(|f| q.contains(f)))
                    } else if ve.len() == 3 && t.is_border(e) {
                        ve.iter().copied().find(|&c| c != e && t.is_border(c))
                    } else {
                        None
                    };
                    let Some(next) = next else { break };
                    if !items.insert(next) {
                        break;
                    }
                    let [a, b] = t.edges[next as usize];
                    v = if a == v { b } else { a };
                    e = next;
                }
            }
        }
        SubSelection { kind: ElementKind::Edge, items }
    }
}

/// True when edge `e` looks like the hidden diagonal of a quad: two nearly coplanar triangles
/// for both of which it is the longest side.
pub fn is_quad_diagonal(t: &Topology, e: u32) -> bool {
    let fs = t.faces_of_edge(e);
    if fs.len() != 2 || t.face_normal(fs[0]).dot(t.face_normal(fs[1])) < 0.98 {
        return false;
    }
    let len = |x: u32| {
        let [a, b] = t.edges[x as usize];
        (t.positions[a as usize] - t.positions[b as usize]).length()
    };
    let le = len(e);
    fs.iter().all(|&f| t.face_edges[f as usize].iter().all(|&x| x == e || x == NO_EDGE || len(x) < le))
}

/// All logical vertices connected to `seeds` through edges.
pub fn connected_vertices(t: &Topology, seeds: &BTreeSet<u32>) -> BTreeSet<u32> {
    let mut seen = vec![false; t.vertex_count()];
    let mut stack: Vec<u32> = seeds.iter().copied().filter(|&v| (v as usize) < t.vertex_count()).collect();
    for &s in &stack {
        seen[s as usize] = true;
    }
    while let Some(v) = stack.pop() {
        for n in t.neighbours(v) {
            if !seen[n as usize] {
                seen[n as usize] = true;
                stack.push(n);
            }
        }
    }
    (0..t.vertex_count() as u32).filter(|&v| seen[v as usize]).collect()
}

/// Connected groups of selected faces (sharing a logical vertex), each sorted.
pub fn face_islands(t: &Topology, faces: &BTreeSet<u32>) -> Vec<Vec<u32>> {
    let mut seen: BTreeSet<u32> = BTreeSet::new();
    let mut out = Vec::new();
    for &f0 in faces {
        if !seen.insert(f0) {
            continue;
        }
        let mut island = vec![f0];
        let mut stack = vec![f0];
        while let Some(f) = stack.pop() {
            for &v in &t.faces[f as usize] {
                for &g in t.faces_of_vertex(v) {
                    if faces.contains(&g) && seen.insert(g) {
                        island.push(g);
                        stack.push(g);
                    }
                }
            }
        }
        island.sort_unstable();
        out.push(island);
    }
    out
}

/// Connected groups of selected logical vertices (through edges between selected vertices).
pub fn vertex_islands(t: &Topology, verts: &BTreeSet<u32>) -> Vec<Vec<u32>> {
    let mut seen: BTreeSet<u32> = BTreeSet::new();
    let mut out = Vec::new();
    for &v0 in verts {
        if !seen.insert(v0) {
            continue;
        }
        let mut island = vec![v0];
        let mut stack = vec![v0];
        while let Some(v) = stack.pop() {
            for n in t.neighbours(v) {
                if verts.contains(&n) && seen.insert(n) {
                    island.push(n);
                    stack.push(n);
                }
            }
        }
        island.sort_unstable();
        out.push(island);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::cube_split;

    #[test]
    fn conversions_grow_shrink_linked() {
        let m = cube_split();
        let t = Topology::new(&m);
        let f = SubSelection::faces([0, 1]); // one cube side (two triangles)
        assert_eq!(f.vertex_set(&t).len(), 4);
        assert_eq!(f.edge_set(&t, FaceRule::Full).len(), 5);
        let v = f.convert(&t, ElementKind::Vertex, FaceRule::Full);
        assert_eq!(v.face_set(&t, FaceRule::Full), [0, 1].into_iter().collect());
        assert_eq!(v.face_set(&t, FaceRule::Partial).len(), 10, "every face but the opposite side touches the 4 corners");
        let g = f.grow(&t);
        assert_eq!(g.len(), 10);
        assert!(g.shrink(&t).items.is_subset(&g.items));
        assert!(SubSelection::all(&t, ElementKind::Face).shrink(&t).len() == 12, "a closed mesh has no border to shrink from");
        assert_eq!(f.linked(&t).len(), 12);
        assert_eq!(f.invert(&t).len(), 10);
        assert_eq!(SubSelection::all(&t, ElementKind::Edge).len(), 18);
        assert_eq!(SubSelection::by_material(&t, &m, 1).len(), 2);
    }

    #[test]
    fn edge_loop_runs_along_a_quad_strip() {
        let m = crate::fixtures::strip(6);
        let t = Topology::new(&m);
        let at = |x: f32, z: f32| (0..t.vertex_count() as u32).find(|&v| t.positions[v as usize] == glam::Vec3::new(x, 0.0, z)).unwrap();
        let first = t.edge_between(at(0.0, 0.0), at(1.0, 0.0)).unwrap();
        let l = SubSelection::edges([first]).edge_loop(&t);
        assert_eq!(l.len(), 6, "the whole bottom border row");
        assert!(l.items.iter().all(|&e| t.edges[e as usize].iter().all(|&v| t.positions[v as usize].z == 0.0)));
        // a rung (vertical edge) stops at once: its ends have three edges and it is no border
        let rung = t.edge_between(at(2.0, 0.0), at(2.0, 1.0)).unwrap();
        assert_eq!(SubSelection::edges([rung]).edge_loop(&t).len(), 1);
    }
}
