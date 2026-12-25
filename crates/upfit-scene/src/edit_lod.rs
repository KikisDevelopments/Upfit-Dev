//! Index-exact add / remove of LOD mesh nodes as ONE undoable edit (auto-LOD).
//!
//! A [`LodNodesEdit`] removes a set of leaf mesh nodes (each owning its mesh exclusively) and
//! inserts another set, at recorded node indices, child positions and mesh indices. Removal
//! happens first (entries in the coordinates of the scene *before* the edit), insertion second
//! (entries in the coordinates of the scene *after* the edit). [`LodNodesEdit::invert`] swaps the
//! two lists, so undo restores the node order, child order, mesh order and every node's mesh
//! index exactly: the scene document is byte-identical after undo.
//!
//! Order of work: removal unlinks children per parent in descending child position, then removes
//! nodes in descending index and meshes in descending mesh index (shifting every reference);
//! insertion inserts meshes ascending, nodes ascending, then links children per parent in
//! ascending child position. Each phase is the exact inverse of the other.

use crate::edit::EditError;
use crate::{Mesh, Node, Scene};

/// One leaf mesh node with its mesh.
#[derive(Debug, Clone)]
pub struct LodNodeEntry {
    /// Node index (in the scene state where the node exists: before removal / after insertion).
    pub index: usize,
    /// Parent node index in the same state.
    pub parent: usize,
    /// Position among the parent's children in the same state.
    pub pos: usize,
    /// The node, unlinked (`parent` None, `children` empty); `mesh` = `Some(mesh_index)`.
    pub node: Node,
    /// Mesh index in the same state.
    pub mesh_index: usize,
    pub mesh: Mesh,
}

/// Remove + insert LOD mesh nodes as one step.
#[derive(Debug, Clone)]
pub struct LodNodesEdit {
    pub label: String,
    pub remove: Vec<LodNodeEntry>,
    pub insert: Vec<LodNodeEntry>,
}

fn err<T>(s: impl Into<String>) -> Result<T, EditError> {
    Err(EditError(s.into()))
}

impl LodNodesEdit {
    pub fn invert(&self) -> LodNodesEdit {
        LodNodesEdit { label: self.label.clone(), remove: self.insert.clone(), insert: self.remove.clone() }
    }

    pub fn label(&self) -> String {
        self.label.clone()
    }

    /// Apply; on error the scene is unchanged.
    pub fn apply(&self, scene: &mut Scene) -> Result<(), EditError> {
        check_remove(scene, &self.remove)?;
        remove_entries(scene, &self.remove);
        if let Err(e) = check_insert(scene, &self.insert) {
            insert_entries(scene, &self.remove);
            return Err(e);
        }
        insert_entries(scene, &self.insert);
        Ok(())
    }
}

/// Validate removal entries against the current scene.
pub fn check_remove(scene: &Scene, rs: &[LodNodeEntry]) -> Result<(), EditError> {
    let mut seen_n = std::collections::BTreeSet::new();
    let mut seen_m = std::collections::BTreeSet::new();
    for e in rs {
        let Some(n) = scene.nodes.get(e.index) else { return err(format!("remove LOD node {}: no such node", e.index)) };
        if !n.children.is_empty() {
            return err(format!("remove LOD node {} '{}': it has children", e.index, n.name));
        }
        if n.name != e.node.name || n.mesh != Some(e.mesh_index) {
            return err(format!("remove LOD node {} '{}': node differs from the recorded '{}'", e.index, n.name, e.node.name));
        }
        if n.parent != Some(e.parent) || scene.nodes.get(e.parent).and_then(|p| p.children.get(e.pos)) != Some(&e.index) {
            return err(format!("remove LOD node {} '{}': not at the recorded position", e.index, n.name));
        }
        let Some(m) = scene.meshes.get(e.mesh_index) else { return err(format!("remove LOD node {}: mesh {} missing", e.index, e.mesh_index)) };
        if m.positions.len() != e.mesh.positions.len() || m.indices.len() != e.mesh.indices.len() {
            return err(format!("remove LOD node {} '{}': mesh differs from the recorded one", e.index, n.name));
        }
        if !seen_n.insert(e.index) || !seen_m.insert(e.mesh_index) {
            return err("remove LOD nodes: duplicate entry");
        }
    }
    // the removed meshes must not be used by any other node
    for (i, n) in scene.nodes.iter().enumerate() {
        if let Some(m) = n.mesh {
            if seen_m.contains(&m) && !seen_n.contains(&i) {
                return err(format!("remove LOD nodes: mesh {m} is shared with node {i} '{}'", n.name));
            }
        }
    }
    Ok(())
}

/// Validate insertion entries against the scene after removal.
pub fn check_insert(scene: &Scene, is: &[LodNodeEntry]) -> Result<(), EditError> {
    let n_final = scene.nodes.len() + is.len();
    let m_final = scene.meshes.len() + is.len();
    let idx: std::collections::BTreeSet<usize> = is.iter().map(|e| e.index).collect();
    let midx: std::collections::BTreeSet<usize> = is.iter().map(|e| e.mesh_index).collect();
    if idx.len() != is.len() || midx.len() != is.len() {
        return err("insert LOD nodes: duplicate entry");
    }
    if idx.iter().any(|&i| i >= n_final) || midx.iter().any(|&i| i >= m_final) {
        return err("insert LOD nodes: index out of range");
    }
    // final index -> current index for non-inserted nodes
    let to_cur = |f: usize| -> Option<usize> {
        if idx.contains(&f) {
            return None;
        }
        Some(f - idx.range(..f).count())
    };
    let mut extra: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for e in is {
        let Some(p) = to_cur(e.parent) else { return err(format!("insert LOD node '{}': parent is an inserted node", e.node.name)) };
        if p >= scene.nodes.len() {
            return err(format!("insert LOD node '{}': parent {} out of range", e.node.name, e.parent));
        }
        extra.entry(p).or_default().push(e.pos);
    }
    for (p, mut pos) in extra {
        pos.sort_unstable();
        let base = scene.nodes[p].children.len();
        for (k, q) in pos.iter().enumerate() {
            if *q > base + k {
                return err(format!("insert LOD nodes: child position {q} out of range under node {p}"));
            }
        }
    }
    Ok(())
}

fn shift_refs(scene: &mut Scene, at: usize, up: bool) {
    let f = |x: &mut usize| {
        if up && *x >= at {
            *x += 1
        } else if !up && *x > at {
            *x -= 1
        }
    };
    for n in &mut scene.nodes {
        if let Some(p) = n.parent.as_mut() {
            f(p);
        }
        n.children.iter_mut().for_each(f);
    }
    scene.roots.iter_mut().for_each(f);
}

fn shift_mesh_refs(scene: &mut Scene, at: usize, up: bool) {
    for n in &mut scene.nodes {
        if let Some(m) = n.mesh.as_mut() {
            if up && *m >= at {
                *m += 1
            } else if !up && *m > at {
                *m -= 1
            }
        }
    }
}

/// Remove validated entries (see module docs for the order).
pub fn remove_entries(scene: &mut Scene, rs: &[LodNodeEntry]) {
    let mut links: Vec<(usize, usize)> = rs.iter().map(|e| (e.parent, e.pos)).collect();
    links.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    for (p, pos) in links {
        scene.nodes[p].children.remove(pos);
    }
    let mut nodes: Vec<usize> = rs.iter().map(|e| e.index).collect();
    nodes.sort_unstable_by(|a, b| b.cmp(a));
    for i in nodes {
        scene.nodes.remove(i);
        shift_refs(scene, i, false);
    }
    let mut meshes: Vec<usize> = rs.iter().map(|e| e.mesh_index).collect();
    meshes.sort_unstable_by(|a, b| b.cmp(a));
    for m in meshes {
        scene.meshes.remove(m);
        shift_mesh_refs(scene, m, false);
    }
}

/// Insert validated entries (see module docs for the order).
pub fn insert_entries(scene: &mut Scene, is: &[LodNodeEntry]) {
    let mut by_mesh: Vec<&LodNodeEntry> = is.iter().collect();
    by_mesh.sort_unstable_by_key(|e| e.mesh_index);
    for e in by_mesh {
        shift_mesh_refs(scene, e.mesh_index, true);
        scene.meshes.insert(e.mesh_index, e.mesh.clone());
    }
    let mut by_node: Vec<&LodNodeEntry> = is.iter().collect();
    by_node.sort_unstable_by_key(|e| e.index);
    for e in &by_node {
        shift_refs(scene, e.index, true);
        let mut n = e.node.clone();
        n.parent = None;
        n.children.clear();
        n.mesh = Some(e.mesh_index);
        scene.nodes.insert(e.index, n);
    }
    for e in is {
        scene.nodes[e.index].parent = Some(e.parent);
    }
    let mut links: Vec<(usize, usize, usize)> = is.iter().map(|e| (e.parent, e.pos, e.index)).collect();
    links.sort_unstable();
    for (p, pos, i) in links {
        scene.nodes[p].children.insert(pos, i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NodeKind, SubMesh};

    fn mesh(k: u32) -> Mesh {
        Mesh { name: format!("m{k}"), positions: vec![[k as f32, 0.0, 0.0]; 3], indices: vec![0, 1, 2], submeshes: vec![SubMesh { material: 0, start: 0, count: 3 }], ..Default::default() }
    }

    fn scene() -> Scene {
        let mut s = Scene::default();
        let root = s.add_node(Node::new("root", NodeKind::Compound), None);
        for k in 0..4u32 {
            let mut n = Node::new(format!("p_L{k}"), NodeKind::Mesh);
            n.mesh = Some(s.meshes.len());
            s.meshes.push(mesh(k));
            s.add_node(n, Some(root));
        }
        let other = s.add_node(Node::new("other", NodeKind::Compound), Some(root));
        let mut n = Node::new("q_L0", NodeKind::Mesh);
        n.mesh = Some(s.meshes.len());
        s.meshes.push(mesh(9));
        s.add_node(n, Some(other));
        s
    }

    fn fp(s: &Scene) -> String {
        format!("{:?}", (&s.roots, s.nodes.iter().map(|n| (&n.name, n.parent, &n.children, n.mesh)).collect::<Vec<_>>(), s.meshes.iter().map(|m| &m.name).collect::<Vec<_>>()))
    }

    fn entry(s: &Scene, i: usize) -> LodNodeEntry {
        let n = &s.nodes[i];
        let p = n.parent.unwrap();
        let mut c = n.clone();
        c.children.clear();
        c.parent = None;
        LodNodeEntry { index: i, parent: p, pos: s.nodes[p].children.iter().position(|&x| x == i).unwrap(), node: c, mesh_index: n.mesh.unwrap(), mesh: s.meshes[n.mesh.unwrap()].clone() }
    }

    #[test]
    fn remove_insert_roundtrip_is_exact() {
        let s0 = scene();
        let before = fp(&s0);
        // remove the middle L1 and L2 nodes, append two new nodes (one under each parent)
        let rem = vec![entry(&s0, 2), entry(&s0, 3)];
        let mut n1 = Node::new("p_L3b", NodeKind::Mesh);
        n1.mesh = Some(3);
        let mut n2 = Node::new("q_L1", NodeKind::Mesh);
        n2.mesh = Some(4);
        // after removal: 5 nodes (root, p_L0, p_L3, other, q_L0), 3 meshes
        let ins = vec![
            LodNodeEntry { index: 5, parent: 0, pos: 1, node: n1, mesh_index: 3, mesh: mesh(5) },
            LodNodeEntry { index: 6, parent: 3, pos: 1, node: n2, mesh_index: 4, mesh: mesh(6) },
        ];
        let e = LodNodesEdit { label: "gen".into(), remove: rem, insert: ins };
        let mut s = s0.clone();
        e.apply(&mut s).unwrap();
        assert_eq!(s.nodes.len(), 7);
        assert_eq!(s.nodes[0].children.iter().map(|&c| s.nodes[c].name.clone()).collect::<Vec<_>>(), ["p_L0", "p_L3b", "p_L3", "other"]);
        assert_eq!(s.nodes[s.nodes[6].parent.unwrap()].name, "other");
        assert_eq!(s.meshes[s.nodes[6].mesh.unwrap()].name, "m6");
        e.invert().apply(&mut s).unwrap();
        assert_eq!(fp(&s), before);
        // a wrong recorded state is refused and leaves the scene unchanged
        let bad = LodNodesEdit { label: "x".into(), remove: vec![entry(&s0, 2)], insert: vec![] };
        let mut t = s0.clone();
        let mut bad2 = bad.clone();
        bad2.remove[0].pos = 3;
        assert!(bad2.apply(&mut t).is_err());
        assert_eq!(fp(&t), before);
    }
}
