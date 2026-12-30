//! Viewport selection model.
//!
//! One [`Selection`] per open document, owned by the app `State` (`st.selection`). It is pure
//! data + pure functions over the document (`upfit_scene::Scene`) so tools other than the
//! viewport (vertex paint "fill selected faces", per-polygon material assign, export filters)
//! can consume it without touching the renderer.
//!
//! * **Ids.** [`NodeId`] = index into `scene.nodes` (the render scene and its document share node
//!   order). A face id is the triangle index inside the node's mesh: triangle `f` is
//!   `mesh.indices[3f..3f+3]`. Face ids are only stable until the mesh topology changes (a
//!   per-polygon material assign re-orders triangles); tools that change topology remap or clear
//!   the face selection (see `upfit_scene::edit_faces::FaceMaterialEdit::moved`).
//! * **Modes.** [`SelectMode::Object`] picks nodes, [`SelectMode::Polygon`] picks faces. Both sets
//!   are kept; the mode decides which one viewport clicks edit and which one is drawn.
//! * **Combine.** click = replace, Shift = add, Ctrl = remove ([`Combine::from_modifiers`]).
//! * **Topology helpers** (grow/shrink/connected) weld vertices by position, so UV/normal seams
//!   (z3d meshes split vertices there) do not stop a flood fill.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Index into `scene.nodes` (render scene == document order).
pub type NodeId = usize;
/// Per-node face sets (face = triangle index in the node's mesh).
pub type FaceMap = BTreeMap<NodeId, BTreeSet<u32>>;
/// Per-node raw mesh vertex sets (always whole logical vertices).
pub type VertMap = BTreeMap<NodeId, BTreeSet<u32>>;
/// Per-node edges as raw vertex pairs `(a, b)` with `a < b` (every raw copy of a logical edge).
pub type EdgeMap = BTreeMap<NodeId, BTreeSet<(u32, u32)>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectMode {
    #[default]
    Object,
    /// Logical vertices (seam duplicates move together).
    Vertex,
    /// Edges between logical vertices.
    Edge,
    Polygon,
    /// A connected piece (faces flood-filled through welded vertices); stored as faces.
    Element,
}

impl SelectMode {
    /// Toolbar / menu order (ZModeler: 1 vertices, 2 edges, 3 polygons, 4 objects; 5 = element).
    pub const ALL: [SelectMode; 5] = [SelectMode::Vertex, SelectMode::Edge, SelectMode::Polygon, SelectMode::Element, SelectMode::Object];
    pub fn label(self) -> &'static str {
        match self {
            SelectMode::Object => "Object",
            SelectMode::Vertex => "Vertex",
            SelectMode::Edge => "Edge",
            SelectMode::Polygon => "Polygon",
            SelectMode::Element => "Element",
        }
    }
    /// Number key that switches to this level. 1 = Object and 3 = Polygon are the keys earlier
    /// batches shipped (kept so muscle memory survives); the new levels take the free 2 / 4 / 5.
    pub fn key(self) -> String {
        crate::keys::label(self.action())
    }
    /// The action that switches to this level.
    pub fn action(self) -> &'static str {
        match self {
            SelectMode::Object => "level.object",
            SelectMode::Vertex => "level.vertex",
            SelectMode::Polygon => "level.polygon",
            SelectMode::Edge => "level.edge",
            SelectMode::Element => "level.element",
        }
    }
    pub fn parse(s: &str) -> Option<SelectMode> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "object" | "objects" | "1" => SelectMode::Object,
            "vertex" | "vertices" | "2" => SelectMode::Vertex,
            "edge" | "edges" | "4" => SelectMode::Edge,
            "polygon" | "polygons" | "face" | "faces" | "3" => SelectMode::Polygon,
            "element" | "elements" | "5" => SelectMode::Element,
            _ => return None,
        })
    }
    /// Levels whose selection is a face set (materials, vertex paint, collision surfaces use it).
    pub fn uses_faces(self) -> bool {
        matches!(self, SelectMode::Polygon | SelectMode::Element)
    }
    /// Any sub-object level (the mesh-editing gizmo works on these).
    pub fn is_sub(self) -> bool {
        self != SelectMode::Object
    }
}

/// How a pick combines with the current selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combine {
    Replace,
    Add,
    Remove,
}

impl Combine {
    /// click = replace, Shift = add, Ctrl (Cmd) = remove.
    pub fn from_modifiers(shift: bool, ctrl: bool) -> Combine {
        if ctrl {
            Combine::Remove
        } else if shift {
            Combine::Add
        } else {
            Combine::Replace
        }
    }
}

/// Rectangle select rule in polygon mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RectRule {
    /// Face centroid inside the rectangle (ZModeler default).
    #[default]
    Centroid,
    /// Any vertex of the face inside the rectangle.
    AnyVertex,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    pub mode: SelectMode,
    /// Selected nodes, last = primary.
    pub nodes: Vec<NodeId>,
    /// Selected faces per node (no empty sets are stored).
    pub faces: FaceMap,
    /// Vertex level: raw mesh vertex indices, whole logical vertices.
    pub verts: VertMap,
    /// Edge level.
    pub edges: EdgeMap,
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.faces.is_empty() && self.verts.is_empty() && self.edges.is_empty()
    }
    pub fn face_count(&self) -> usize {
        self.faces.values().map(BTreeSet::len).sum()
    }
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
    pub fn primary_node(&self) -> Option<NodeId> {
        self.nodes.last().copied()
    }
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.faces.clear();
        self.verts.clear();
        self.edges.clear();
    }
    /// Clear only the current level's sub-object selection.
    pub fn clear_level(&mut self) {
        match self.mode {
            SelectMode::Object => self.nodes.clear(),
            SelectMode::Vertex => self.verts.clear(),
            SelectMode::Edge => self.edges.clear(),
            SelectMode::Polygon | SelectMode::Element => self.faces.clear(),
        }
    }
    /// Combine raw vertex indices of one node.
    pub fn combine_node_verts(&mut self, node: NodeId, verts: impl IntoIterator<Item = u32>, how: Combine) {
        let mut m = VertMap::new();
        m.insert(node, verts.into_iter().collect());
        combine_map(&mut self.verts, m, how);
    }
    pub fn combine_verts(&mut self, map: VertMap, how: Combine) {
        combine_map(&mut self.verts, map, how);
    }
    pub fn combine_edges(&mut self, map: EdgeMap, how: Combine) {
        combine_map(&mut self.edges, map, how);
    }
    pub fn clear_faces(&mut self) {
        self.faces.clear();
    }
    #[allow(dead_code)] // API for tools (vertex paint fill)
    pub fn contains_face(&self, node: NodeId, face: u32) -> bool {
        self.faces.get(&node).is_some_and(|s| s.contains(&face))
    }
    #[allow(dead_code)]
    pub fn faces_of(&self, node: NodeId) -> Option<&BTreeSet<u32>> {
        self.faces.get(&node)
    }

    /// Combine nodes into the node selection.
    pub fn combine_nodes(&mut self, ids: impl IntoIterator<Item = NodeId>, how: Combine) {
        if how == Combine::Replace {
            self.nodes.clear();
        }
        for n in ids {
            match how {
                Combine::Replace | Combine::Add => {
                    self.nodes.retain(|&x| x != n);
                    self.nodes.push(n);
                }
                Combine::Remove => self.nodes.retain(|&x| x != n),
            }
        }
    }

    /// Combine a face map into the face selection.
    pub fn combine_faces(&mut self, map: FaceMap, how: Combine) {
        combine_map(&mut self.faces, map, how);
    }

    /// Combine faces of one node.
    pub fn combine_node_faces(&mut self, node: NodeId, faces: impl IntoIterator<Item = u32>, how: Combine) {
        let mut m = FaceMap::new();
        m.insert(node, faces.into_iter().collect());
        self.combine_faces(m, how);
    }

    /// Drop faces/nodes that no longer exist in `doc` (after loads/edits).
    pub fn retain_valid(&mut self, doc: &upfit_scene::Scene) {
        self.nodes.retain(|&n| n < doc.nodes.len());
        self.faces.retain(|&n, fs| {
            let count = node_face_count(doc, n);
            fs.retain(|&f| f < count);
            !fs.is_empty()
        });
        self.verts.retain(|&n, vs| {
            let count = node_mesh(doc, n).map(|m| m.positions.len() as u32).unwrap_or(0);
            vs.retain(|&v| v < count);
            !vs.is_empty()
        });
        self.edges.retain(|&n, es| {
            let count = node_mesh(doc, n).map(|m| m.positions.len() as u32).unwrap_or(0);
            es.retain(|&(a, b)| a < count && b < count);
            !es.is_empty()
        });
    }

    /// Status-bar text, e.g. "Polygon · 1,204 faces on 3 objects".
    pub fn summary(&self) -> String {
        match self.mode {
            SelectMode::Object if self.nodes.is_empty() => "nothing selected".into(),
            SelectMode::Object => objects(self.nodes.len()),
            SelectMode::Polygon | SelectMode::Element => format!("{} · {} faces on {}", self.mode.label(), self.face_count(), objects(self.faces.len())),
            SelectMode::Vertex => format!("Vertex · {} raw vertices on {}", self.verts.values().map(BTreeSet::len).sum::<usize>(), objects(self.verts.len())),
            SelectMode::Edge => format!("Edge · {} raw edges on {}", self.edges.values().map(BTreeSet::len).sum::<usize>(), objects(self.edges.len())),
        }
    }
}

/// "1 object", "2 objects".
pub fn objects(n: usize) -> String {
    format!("{n} object{}", if n == 1 { "" } else { "s" })
}

/// Replace / add / remove `map` into `cur` (no empty sets kept).
fn combine_map<T: Ord>(cur: &mut BTreeMap<NodeId, BTreeSet<T>>, map: BTreeMap<NodeId, BTreeSet<T>>, how: Combine) {
    if how == Combine::Replace {
        cur.clear();
    }
    for (n, fs) in map {
        match how {
            Combine::Replace | Combine::Add => cur.entry(n).or_default().extend(fs),
            Combine::Remove => {
                if let Some(c) = cur.get_mut(&n) {
                    for f in fs {
                        c.remove(&f);
                    }
                }
            }
        }
    }
    cur.retain(|_, s| !s.is_empty());
}

// ------------------------------------------------------------------- document queries

/// Mesh of a node (None for non-mesh nodes).
pub fn node_mesh(doc: &upfit_scene::Scene, node: NodeId) -> Option<&upfit_scene::Mesh> {
    doc.nodes.get(node).and_then(|n| n.mesh).and_then(|m| doc.meshes.get(m))
}

/// Triangle count of the node's mesh.
pub fn node_face_count(doc: &upfit_scene::Scene, node: NodeId) -> u32 {
    node_mesh(doc, node).map(|m| (m.indices.len() / 3) as u32).unwrap_or(0)
}

/// Material of a face (via the sub-mesh that covers it).
#[allow(dead_code)]
pub fn face_material(doc: &upfit_scene::Scene, node: NodeId, face: u32) -> Option<usize> {
    let m = node_mesh(doc, node)?;
    let i = face * 3;
    m.submeshes.iter().find(|s| i >= s.start && i < s.start + s.count).map(|s| s.material)
}

/// Faces of `node` that use `material`.
pub fn faces_with_material(doc: &upfit_scene::Scene, node: NodeId, material: usize) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    if let Some(m) = node_mesh(doc, node) {
        for s in m.submeshes.iter().filter(|s| s.material == material) {
            out.extend(s.start / 3..(s.start + s.count) / 3);
        }
    }
    out
}

/// Select-by-material over `nodes` (e.g. the visible mesh nodes).
pub fn select_by_material(doc: &upfit_scene::Scene, nodes: impl IntoIterator<Item = NodeId>, material: usize) -> FaceMap {
    let mut out = FaceMap::new();
    for n in nodes {
        let fs = faces_with_material(doc, n, material);
        if !fs.is_empty() {
            out.insert(n, fs);
        }
    }
    out
}

/// Every face of `nodes`.
pub fn select_all(doc: &upfit_scene::Scene, nodes: impl IntoIterator<Item = NodeId>) -> FaceMap {
    let mut out = FaceMap::new();
    for n in nodes {
        let c = node_face_count(doc, n);
        if c > 0 {
            out.insert(n, (0..c).collect());
        }
    }
    out
}

/// Faces of `nodes` that are NOT in `sel`.
pub fn invert(doc: &upfit_scene::Scene, sel: &FaceMap, nodes: impl IntoIterator<Item = NodeId>) -> FaceMap {
    let mut out = FaceMap::new();
    for n in nodes {
        let c = node_face_count(doc, n);
        let cur = sel.get(&n);
        let fs: BTreeSet<u32> = (0..c).filter(|f| !cur.is_some_and(|s| s.contains(f))).collect();
        if !fs.is_empty() {
            out.insert(n, fs);
        }
    }
    out
}

/// Position-welded vertex ids per face + faces per welded vertex.
pub struct Adjacency {
    /// welded vertex id of each corner (3 per face)
    pub corners: Vec<u32>,
    /// faces touching each welded vertex
    pub vert_faces: Vec<Vec<u32>>,
}

impl Adjacency {
    pub fn build(m: &upfit_scene::Mesh) -> Adjacency {
        let mut weld: HashMap<[i32; 3], u32> = HashMap::new();
        let q = |p: [f32; 3]| p.map(|c| (c * 1.0e5).round() as i32);
        let vid: Vec<u32> = m
            .positions
            .iter()
            .map(|p| {
                let n = weld.len() as u32;
                *weld.entry(q(*p)).or_insert(n)
            })
            .collect();
        let corners: Vec<u32> = m.indices.iter().map(|&i| vid.get(i as usize).copied().unwrap_or(u32::MAX)).collect();
        let mut vert_faces = vec![Vec::new(); weld.len()];
        for (k, &v) in corners.iter().enumerate() {
            if let Some(l) = vert_faces.get_mut(v as usize) {
                l.push((k / 3) as u32);
            }
        }
        Adjacency { corners, vert_faces }
    }

    /// Faces sharing a (welded) vertex with face `f`.
    pub fn neighbours(&self, f: u32) -> impl Iterator<Item = u32> + '_ {
        self.corners[f as usize * 3..f as usize * 3 + 3]
            .iter()
            .filter_map(|&v| self.vert_faces.get(v as usize))
            .flatten()
            .copied()
            .filter(move |&g| g != f)
    }
}

fn per_node(doc: &upfit_scene::Scene, sel: &FaceMap, f: impl Fn(&Adjacency, &BTreeSet<u32>, u32) -> BTreeSet<u32>) -> FaceMap {
    let mut out = FaceMap::new();
    for (&n, fs) in sel {
        let Some(m) = node_mesh(doc, n) else { continue };
        let adj = Adjacency::build(m);
        let r = f(&adj, fs, (m.indices.len() / 3) as u32);
        if !r.is_empty() {
            out.insert(n, r);
        }
    }
    out
}

/// Add every face that shares a vertex with the selection.
pub fn grow(doc: &upfit_scene::Scene, sel: &FaceMap) -> FaceMap {
    per_node(doc, sel, |adj, fs, _| {
        let mut out = fs.clone();
        for &f in fs {
            out.extend(adj.neighbours(f));
        }
        out
    })
}

/// Remove selected faces on the selection border (touching an unselected face).
pub fn shrink(doc: &upfit_scene::Scene, sel: &FaceMap) -> FaceMap {
    per_node(doc, sel, |adj, fs, _| fs.iter().copied().filter(|&f| adj.neighbours(f).all(|g| fs.contains(&g))).collect())
}

/// Flood-fill each selected face to its connected (vertex-welded) element.
pub fn connected(doc: &upfit_scene::Scene, sel: &FaceMap) -> FaceMap {
    per_node(doc, sel, |adj, fs, _| {
        let mut out = fs.clone();
        let mut stack: Vec<u32> = fs.iter().copied().collect();
        while let Some(f) = stack.pop() {
            for g in adj.neighbours(f) {
                if out.insert(g) {
                    stack.push(g);
                }
            }
        }
        out
    })
}

/// Parse a CLI face spec `node=NAME,faces=0-200;3;7[,material=NAME]` (faces = ranges/singles
/// separated by `;` or `+`; `faces=all` = every face; `material=` keeps only faces of that
/// material). Returns (node name, faces or None = all, material filter).
pub fn parse_face_spec(spec: &str) -> Result<(String, Option<BTreeSet<u32>>, Option<String>), String> {
    let mut node = None;
    let mut faces = None;
    let mut material = None;
    for part in spec.split(',') {
        let (k, v) = part.split_once('=').ok_or_else(|| format!("expected key=value in {part:?}"))?;
        match k.trim() {
            "node" => node = Some(v.trim().to_string()),
            "faces" => {
                if v.trim() == "all" {
                    faces = None;
                    continue;
                }
                let mut s = BTreeSet::new();
                for r in v.split([';', '+', ' ']).filter(|r| !r.is_empty()) {
                    match r.split_once('-') {
                        Some((a, b)) => {
                            let a: u32 = a.trim().parse().map_err(|_| format!("bad face range {r:?}"))?;
                            let b: u32 = b.trim().parse().map_err(|_| format!("bad face range {r:?}"))?;
                            s.extend(a..=b);
                        }
                        None => {
                            s.insert(r.trim().parse().map_err(|_| format!("bad face {r:?}"))?);
                        }
                    }
                }
                faces = Some(s);
            }
            "material" => material = Some(v.trim().to_string()),
            other => return Err(format!("unknown key {other:?} (node=, faces=, material=)")),
        }
    }
    Ok((node.ok_or("missing node=")?, faces, material))
}

#[cfg(test)]
mod tests {
    use super::*;
    use upfit_scene::{Mesh, Node, NodeKind, Scene, SubMesh};

    /// 2x1 quad strip (4 triangles), two materials, duplicated vertices on the seam.
    pub fn strip() -> Scene {
        let mut s = Scene::default();
        s.materials.push(upfit_scene::Material::named("a"));
        s.materials.push(upfit_scene::Material::named("b"));
        let positions = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            // seam duplicates of 1 and 2
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            // a separate island
            [5.0, 0.0, 0.0],
            [6.0, 0.0, 0.0],
            [5.0, 1.0, 0.0],
        ];
        let indices = vec![0, 1, 2, 0, 2, 3, 4, 6, 7, 4, 7, 5, 8, 9, 10];
        s.meshes.push(Mesh { positions, indices, submeshes: vec![SubMesh { material: 0, start: 0, count: 6 }, SubMesh { material: 1, start: 6, count: 9 }], ..Default::default() });
        let mut n = Node::new("strip", NodeKind::Mesh);
        n.mesh = Some(0);
        s.add_node(n, None);
        s
    }

    #[test]
    fn combine_and_queries() {
        let doc = strip();
        let mut sel = Selection { mode: SelectMode::Polygon, ..Default::default() };
        sel.combine_node_faces(0, [0, 1], Combine::Replace);
        sel.combine_node_faces(0, [2], Combine::Add);
        assert_eq!(sel.face_count(), 3);
        sel.combine_node_faces(0, [0], Combine::Remove);
        assert_eq!(sel.faces_of(0).unwrap().iter().copied().collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(face_material(&doc, 0, 3), Some(1));
        assert_eq!(select_by_material(&doc, [0], 1)[&0].len(), 3);
        let inv = invert(&doc, &sel.faces, [0]);
        assert_eq!(inv[&0].iter().copied().collect::<Vec<_>>(), vec![0, 3, 4]);
        sel.combine_nodes([0], Combine::Replace);
        assert_eq!(sel.primary_node(), Some(0));
        sel.combine_node_faces(0, [9], Combine::Add);
        sel.retain_valid(&doc);
        assert!(!sel.contains_face(0, 9));
    }

    #[test]
    fn grow_shrink_connected_weld_seams() {
        let doc = strip();
        let mut m = FaceMap::new();
        m.insert(0, BTreeSet::from([0u32]));
        // face 0 touches face 1 directly and faces 2,3 through the welded seam
        let g = grow(&doc, &m);
        assert_eq!(g[&0].iter().copied().collect::<Vec<_>>(), vec![0, 1, 2, 3]);
        let c = connected(&doc, &m);
        assert_eq!(c[&0].len(), 4, "the island (face 4) is not connected");
        assert_eq!(shrink(&doc, &g), g, "a closed element does not shrink");
        let mut two = FaceMap::new();
        two.insert(0, BTreeSet::from([0u32, 1]));
        assert!(shrink(&doc, &two).is_empty(), "both faces touch the unselected half");
        let all = select_all(&doc, [0]);
        assert_eq!(shrink(&doc, &all)[&0].len(), 5);
    }

    #[test]
    fn face_spec() {
        let (n, f, m) = parse_face_spec("node=bodyshell,faces=0-3;7").unwrap();
        assert_eq!(n, "bodyshell");
        assert_eq!(f.unwrap().len(), 5);
        assert!(m.is_none());
        assert_eq!(parse_face_spec("node=a,material=paint").unwrap().2.as_deref(), Some("paint"));
        assert!(parse_face_spec("node=x,faces=all").unwrap().1.is_none());
        assert!(parse_face_spec("faces=1").is_err());
    }
}
