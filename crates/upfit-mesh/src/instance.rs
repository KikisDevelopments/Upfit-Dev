//! Instances = nodes sharing one mesh (ZModeler `Copy > Instance`,
//! [`crate::copy::CopyMesh::Instance`]).
//!
//! * [`instance_groups`] lists every mesh used by two or more nodes; [`part_groups`] the same at
//!   PART level (compound parts whose LOD / collision slots share meshes).
//! * [`instances_of`] = "select all instances of this".
//! * [`make_unique`] gives one node / part / a selection their own copies of shared meshes in
//!   ONE undo step. A compound part is handled like a deep copy: every shared slot (L0..L4,
//!   `[COL]`) gets its own mesh, so auto LODs stay attached and fresh (the copied geometry and the
//!   placement are identical, the stored L0 hash still matches) and collision stays per part.
//! * [`replace_with_instance`] points a node / part at another node's / part's meshes.
//! * [`check_unshared`] is the typed guard tools use: [`MeshError::SharedMesh`] carries the
//!   instance count so the UI can offer "make unique and continue".
//!
//! What edit operations do on a shared mesh today (documented here so the UI can tell the user):
//! geometry tools of [`crate::ops`] / [`crate::xform`] / UV tools edit the mesh itself, so every
//! instance changes ("edit all" is the supported behaviour, as in ZModeler). Tools that cannot
//! be right for every user refuse with [`MeshError::SharedMesh`]: local-axis tools
//! ([`crate::axis`]: the geometry is re-expressed in ONE node's frame), "discard"
//! (`convert_to_dummy`), and vertex-colour AO bakes (`upfit-bake`). Auto-LOD (crate `upfit-lod`)
//! refuses shared meshes with its own message.
//!
//! Export: the exporter (`upfit-export`) writes every node as its own drawable geometry, so a
//! shared mesh is written once PER USER in the `.yft` (duplicated, not shared); the package is
//! correct, only larger.

use crate::MeshError;
use std::collections::{BTreeMap, BTreeSet};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_instance::InstanceEdit;
use upfit_scene::{NodeKind, Scene};

/// Nodes sharing one mesh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceGroup {
    pub mesh: usize,
    /// Users in node order (at least two).
    pub nodes: Vec<usize>,
}

/// Every mesh used by two or more nodes, by mesh index.
pub fn instance_groups(scene: &Scene) -> Vec<InstanceGroup> {
    let mut by: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, n) in scene.nodes.iter().enumerate() {
        if let Some(m) = n.mesh {
            by.entry(m).or_default().push(i);
        }
    }
    by.into_iter().filter(|(_, v)| v.len() > 1).map(|(mesh, nodes)| InstanceGroup { mesh, nodes }).collect()
}

/// Parts (compounds, or plain mesh nodes outside a compound) whose geometry is shared with
/// other parts: each group lists the part nodes that are instances of each other.
pub fn part_groups(scene: &Scene) -> Vec<Vec<usize>> {
    // union-find over parts linked by a shared mesh
    let parts: Vec<usize> = (0..scene.nodes.len()).map(|i| part_of(scene, i)).collect();
    let mut parent: BTreeMap<usize, usize> = BTreeMap::new();
    fn find(p: &mut BTreeMap<usize, usize>, x: usize) -> usize {
        let mut r = x;
        while let Some(&q) = p.get(&r) {
            if q == r {
                break;
            }
            r = q;
        }
        p.insert(x, r);
        r
    }
    for g in instance_groups(scene) {
        let ps: BTreeSet<usize> = g.nodes.iter().map(|&n| parts[n]).collect();
        let mut it = ps.into_iter();
        let Some(first) = it.next() else { continue };
        let a = find(&mut parent, first);
        for p in it {
            let b = find(&mut parent, p);
            if a != b {
                parent.insert(b.max(a), b.min(a));
            }
        }
    }
    let keys: Vec<usize> = parent.keys().copied().collect();
    let mut out: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for k in keys {
        let r = find(&mut parent, k);
        out.entry(r).or_default().insert(k);
    }
    out.into_values().filter(|s| s.len() > 1).map(|s| s.into_iter().collect()).collect()
}

/// The part a node belongs to: its compound when it is a LOD / collision slot, else itself.
pub fn part_of(scene: &Scene, node: usize) -> usize {
    match scene.nodes[node].parent {
        Some(p) if scene.nodes[node].lod.is_some() && scene.nodes[p].kind == NodeKind::Compound => p,
        _ => node,
    }
}

/// Mesh-carrying nodes of a part (the node itself and, for a compound, its slot children).
fn part_mesh_nodes(scene: &Scene, node: usize) -> Vec<usize> {
    let mut v = Vec::new();
    if scene.nodes[node].mesh.is_some() {
        v.push(node);
    }
    if scene.nodes[node].kind == NodeKind::Compound {
        v.extend(scene.nodes[node].children.iter().copied().filter(|&c| scene.nodes[c].mesh.is_some() && scene.nodes[c].lod.is_some()));
    }
    v
}

/// "Select all instances of this": every node using `node`'s mesh (itself included, node
/// order). For a compound part (or one of its slots) the PARTS sharing any slot mesh with it.
/// A node whose mesh is not shared returns just itself.
pub fn instances_of(scene: &Scene, node: usize) -> Vec<usize> {
    if node >= scene.nodes.len() {
        return Vec::new();
    }
    let part = part_of(scene, node);
    if scene.nodes[part].kind == NodeKind::Compound {
        return part_groups(scene).into_iter().find(|g| g.contains(&part)).unwrap_or_else(|| vec![part]);
    }
    match scene.nodes[node].mesh {
        Some(m) => crate::mesh_users(scene, m),
        None => vec![node],
    }
}

/// Number of nodes using `node`'s mesh (1 = not shared, 0 = no mesh).
pub fn instance_count(scene: &Scene, node: usize) -> usize {
    scene.nodes.get(node).and_then(|n| n.mesh).map(|m| crate::mesh_users(scene, m).len()).unwrap_or(0)
}

/// Typed guard: `Err(MeshError::SharedMesh)` when `node`'s mesh has other users.
pub fn check_unshared(scene: &Scene, node: usize) -> Result<(), MeshError> {
    let (mi, _) = crate::node_mesh(scene, node)?;
    let users = crate::mesh_users(scene, mi).len();
    if users > 1 {
        return Err(MeshError::SharedMesh { node, mesh: mi, users });
    }
    Ok(())
}

/// Result of [`make_unique`].
#[derive(Debug, Clone)]
pub struct MakeUnique {
    /// One undo step (`None` when nothing was shared).
    pub edit: Option<SceneEdit>,
    /// (node, old mesh, new mesh) for every node that got its own mesh.
    pub changed: Vec<(usize, usize, usize)>,
    /// Plain-language notes.
    pub notes: Vec<String>,
}

/// Give `nodes` (mesh nodes or compound parts; slots are redirected to their part) their own
/// copies of every shared mesh, as ONE undo step. Each shared mesh is copied once per node that
/// leaves the group; when the whole group is selected, the first user keeps the original.
/// Meshes are appended at the end of the mesh list (undo removes them again).
pub fn make_unique(scene: &Scene, nodes: &[usize]) -> Result<MakeUnique, MeshError> {
    let mut targets: BTreeSet<usize> = BTreeSet::new();
    for &n in nodes {
        if n >= scene.nodes.len() {
            return Err(MeshError::NoNode(n));
        }
        let p = part_of(scene, n);
        targets.extend(part_mesh_nodes(scene, p));
    }
    let mut edits = Vec::new();
    let mut changed = Vec::new();
    let mut next = scene.meshes.len();
    for g in instance_groups(scene) {
        let picked: Vec<usize> = g.nodes.iter().copied().filter(|n| targets.contains(n)).collect();
        if picked.is_empty() {
            continue;
        }
        // if every user is picked, the first keeps the original mesh
        let leaving: Vec<usize> = if picked.len() == g.nodes.len() { picked[1..].to_vec() } else { picked };
        for n in leaving {
            let mut m = scene.meshes[g.mesh].clone();
            m.name = scene.nodes[n].name.clone();
            edits.push(SceneEdit::Instance(Box::new(InstanceEdit::AddMesh { index: next, mesh: Box::new(m) })));
            edits.push(SceneEdit::Instance(Box::new(InstanceEdit::SetNodeMesh { node: n, from: g.mesh, to: next })));
            changed.push((n, g.mesh, next));
            next += 1;
        }
    }
    let mut notes = Vec::new();
    if changed.is_empty() {
        notes.push("nothing to do: no selected part shares its geometry".into());
        return Ok(MakeUnique { edit: None, changed, notes });
    }
    notes.push(format!("{} mesh(es) copied; the copies can now be edited on their own", changed.len()));
    let label = if changed.len() == 1 { format!("Make {} unique", scene.nodes[changed[0].0].name) } else { format!("Make {} nodes unique", changed.len()) };
    Ok(MakeUnique { edit: Some(SceneEdit::Batch { label, edits }), changed, notes })
}

/// Result of [`replace_with_instance`].
#[derive(Debug, Clone)]
pub struct ReplaceOutcome {
    pub edit: Option<SceneEdit>,
    /// (node, old mesh, new mesh).
    pub changed: Vec<(usize, usize, usize)>,
    /// Meshes no node uses any more (kept in the document so undo is exact; never exported).
    pub orphaned: Vec<usize>,
    pub notes: Vec<String>,
}

/// "Replace this part's mesh with an instance of that one": every target node (or, for compound
/// parts, every slot matched by LOD level: L0 -> L0, `[COL]` -> `[COL]`) is pointed at
/// `source`'s mesh. One undo step. Slots without a counterpart are left alone (listed in the
/// notes). The node keeps its own placement, name, properties and children.
pub fn replace_with_instance(scene: &Scene, targets: &[usize], source: usize) -> Result<ReplaceOutcome, MeshError> {
    if source >= scene.nodes.len() {
        return Err(MeshError::NoNode(source));
    }
    let sp = part_of(scene, source);
    let src_slots = part_mesh_nodes(scene, sp);
    if src_slots.is_empty() {
        return Err(MeshError::NoMesh(source));
    }
    let key = |n: usize| scene.nodes[n].lod.map(|l| l.mask);
    let mut edits = Vec::new();
    let mut changed = Vec::new();
    let mut notes = Vec::new();
    let mut seen = BTreeSet::new();
    for &t in targets {
        if t >= scene.nodes.len() {
            return Err(MeshError::NoNode(t));
        }
        let tp = part_of(scene, t);
        if tp == sp {
            return Err(MeshError::Invalid(format!("{} cannot become an instance of itself", scene.nodes[tp].name)));
        }
        if !seen.insert(tp) {
            continue;
        }
        let tslots = part_mesh_nodes(scene, tp);
        if tslots.is_empty() {
            return Err(MeshError::NoMesh(tp));
        }
        for n in tslots {
            let from = scene.nodes[n].mesh.unwrap();
            let src = if src_slots.len() == 1 && key(src_slots[0]) == key(n).or(key(src_slots[0])) {
                Some(src_slots[0])
            } else {
                src_slots.iter().copied().find(|&s| key(s) == key(n))
            };
            match src {
                Some(s) => {
                    let to = scene.nodes[s].mesh.unwrap();
                    if to != from {
                        edits.push(SceneEdit::Instance(Box::new(InstanceEdit::SetNodeMesh { node: n, from, to })));
                        changed.push((n, from, to));
                    }
                }
                None => notes.push(format!("{}: {} has no matching slot, kept as it was", scene.nodes[n].name, scene.nodes[sp].name)),
            }
        }
    }
    let mut users: BTreeMap<usize, usize> = BTreeMap::new();
    for n in &scene.nodes {
        if let Some(m) = n.mesh {
            *users.entry(m).or_default() += 1;
        }
    }
    for &(_, from, to) in &changed {
        *users.entry(from).or_default() -= 1;
        *users.entry(to).or_default() += 1;
    }
    let orphaned: Vec<usize> = changed.iter().map(|c| c.1).filter(|m| users.get(m) == Some(&0)).collect::<BTreeSet<_>>().into_iter().collect();
    if !orphaned.is_empty() {
        notes.push(format!("{} mesh(es) are no longer used by any node; they stay in the project (undo needs them) and are not exported", orphaned.len()));
    }
    if changed.is_empty() {
        return Ok(ReplaceOutcome { edit: None, changed, orphaned, notes });
    }
    let label = format!("Replace with instance of {}", scene.nodes[sp].name);
    Ok(ReplaceOutcome { edit: Some(SceneEdit::Batch { label, edits }), changed, orphaned, notes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::copy::{copy_node, CopyMesh, CopyOptions};

    fn scene_with_instance() -> (Scene, usize, usize) {
        let s = crate::fixtures::cube_scene();
        let n = s.nodes.iter().position(|n| n.mesh.is_some()).unwrap();
        let out = copy_node(&s, n, &CopyOptions { mesh: CopyMesh::Instance, ..Default::default() }).unwrap();
        let mut s2 = s.clone();
        out.edit.apply(&mut s2).unwrap();
        (s2, n, out.top)
    }

    fn doc(s: &Scene) -> String {
        serde_json::to_string(s).unwrap()
    }

    #[test]
    fn groups_unique_and_undo() {
        let (mut s, a, b) = scene_with_instance();
        assert_eq!(instance_groups(&s).len(), 1);
        assert_eq!(instances_of(&s, a), vec![a, b]);
        assert!(matches!(check_unshared(&s, b), Err(MeshError::SharedMesh { users: 2, .. })));
        let before = doc(&s);
        let mu = make_unique(&s, &[b]).unwrap();
        let e = mu.edit.unwrap();
        e.apply(&mut s).unwrap();
        assert!(instance_groups(&s).is_empty());
        assert!(check_unshared(&s, b).is_ok());
        assert_eq!(s.meshes[s.nodes[a].mesh.unwrap()].positions, s.meshes[s.nodes[b].mesh.unwrap()].positions);
        e.invert().apply(&mut s).unwrap();
        assert_eq!(doc(&s), before, "undo is byte-identical");
        // replace with instance back
        let e = make_unique(&s, &[a, b]).unwrap().edit.unwrap();
        e.apply(&mut s).unwrap();
        let r = replace_with_instance(&s, &[b], a).unwrap();
        assert_eq!(r.orphaned.len(), 1);
        r.edit.unwrap().apply(&mut s).unwrap();
        assert_eq!(instances_of(&s, b), vec![a, b]);
    }
}
