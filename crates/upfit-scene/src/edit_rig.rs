//! Undoable rig / hierarchy edits: the ZModeler "hierarchy + dummies" workflow.
//!
//! [`RigEdit`]s live inside [`SceneEdit::Rig`] so they share the app's undo stack
//! ([`crate::edit::History`]) with every other tool. Like the other edits they carry the old and
//! the new value: [`RigEdit::invert`] is pure.
//!
//! Index semantics: nodes are addressed by index. [`RigEdit::InsertNode`] inserts a *leaf* at
//! `index` and shifts every index `>= index` up by one; [`RigEdit::RemoveNode`] is its exact
//! inverse (only leaves without geometry can be removed: "delete empty helper"). Both record the
//! parent in the indexing *without* the node, so `invert` swaps the variant and keeps the fields.
//! [`SceneEdit::node_remap`] tells tools that keep per-node state (selection, visibility, render
//! nodes) how indices moved.
//!
//! Bone properties the exporter reads from a node's `props` (namespaced so they never collide
//! with ZModeler's own `RotX`/`Flags`/... keys):
//! * [`PROP_BONE_FLAGS`] - skeleton flags override (`0x100f`), else the vanilla table value;
//! * [`PROP_BONE_TAG`] - bone tag override (decimal), else `ElfHash(UPPER(name)) % 0xFE8F + 0x170`;
//! * [`PROP_LIGHT_ID`] - light ID 0..18 written into `vehicle_lightsemissive` Colour0 alpha when the
//!   mesh has no per-vertex IDs (else the light bone's vanilla ID);
//! * [`PROP_EXTRA_FLAGS`] - free text kept with the bone for the vehicles.meta extras generator.

use glam::{Mat4, Vec3};

use crate::edit::{EditError, SceneEdit};
use crate::{LodSlot, Node, NodeKind, Scene};

pub const PROP_BONE_FLAGS: &str = "upfit.bone_flags";
pub const PROP_BONE_TAG: &str = "upfit.bone_tag";
pub const PROP_LIGHT_ID: &str = "upfit.light_id";
pub const PROP_EXTRA_FLAGS: &str = "upfit.extra_flags";

#[derive(Debug, Clone)]
pub enum RigEdit {
    Rename { node: usize, from: String, to: String },
    /// Replace the local transform.
    SetTransform { node: usize, from: Mat4, to: Mat4 },
    /// Move `node` from position `from_pos` of `from_parent`'s children (or the roots) to
    /// position `to_pos` of `to_parent` (positions in the list *without* the node).
    Reparent { node: usize, from_parent: Option<usize>, from_pos: usize, to_parent: Option<usize>, to_pos: usize },
    /// Replace the whole property list.
    SetProps { node: usize, from: Vec<(String, String)>, to: Vec<(String, String)> },
    /// Insert leaf `node` at index `index` under `parent` (index in the scene without the node)
    /// at child position `pos`.
    InsertNode { index: usize, parent: Option<usize>, pos: usize, node: Box<Node> },
    /// Remove leaf `index` (no children, no mesh); inverse of InsertNode.
    RemoveNode { index: usize, parent: Option<usize>, pos: usize, node: Box<Node> },
    /// Change what a node IS (kind, LOD slot, source class) in place, keeping its index
    /// (Convert to Compound / Convert to Dummy on a compound).
    SetKind { node: usize, from: NodeShape, to: NodeShape },
}

/// The "what is it" fields of a node changed by [`RigEdit::SetKind`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NodeShape {
    pub kind: NodeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lod: Option<LodSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_class: Option<String>,
}

impl NodeShape {
    pub fn of(n: &Node) -> NodeShape {
        NodeShape { kind: n.kind, lod: n.lod, source_class: n.source_class.clone() }
    }
}

fn err<T>(s: impl Into<String>) -> Result<T, EditError> {
    Err(EditError(s.into()))
}

fn siblings(s: &Scene, p: Option<usize>) -> &Vec<usize> {
    match p {
        Some(p) => &s.nodes[p].children,
        None => &s.roots,
    }
}
fn siblings_mut(s: &mut Scene, p: Option<usize>) -> &mut Vec<usize> {
    match p {
        Some(p) => &mut s.nodes[p].children,
        None => &mut s.roots,
    }
}

fn is_descendant_or_self(s: &Scene, maybe_child: usize, ancestor: usize) -> bool {
    let mut cur = Some(maybe_child);
    while let Some(c) = cur {
        if c == ancestor {
            return true;
        }
        cur = s.nodes[c].parent;
    }
    false
}

impl RigEdit {
    pub fn invert(&self) -> RigEdit {
        match self {
            RigEdit::Rename { node, from, to } => RigEdit::Rename { node: *node, from: to.clone(), to: from.clone() },
            RigEdit::SetTransform { node, from, to } => RigEdit::SetTransform { node: *node, from: *to, to: *from },
            RigEdit::Reparent { node, from_parent, from_pos, to_parent, to_pos } => {
                RigEdit::Reparent { node: *node, from_parent: *to_parent, from_pos: *to_pos, to_parent: *from_parent, to_pos: *from_pos }
            }
            RigEdit::SetProps { node, from, to } => RigEdit::SetProps { node: *node, from: to.clone(), to: from.clone() },
            RigEdit::InsertNode { index, parent, pos, node } => RigEdit::RemoveNode { index: *index, parent: *parent, pos: *pos, node: node.clone() },
            RigEdit::RemoveNode { index, parent, pos, node } => RigEdit::InsertNode { index: *index, parent: *parent, pos: *pos, node: node.clone() },
            RigEdit::SetKind { node, from, to } => RigEdit::SetKind { node: *node, from: to.clone(), to: from.clone() },
        }
    }

    pub fn label(&self) -> String {
        match self {
            RigEdit::Rename { from, to, .. } => format!("Rename {from} -> {to}"),
            RigEdit::SetTransform { .. } => "Transform".into(),
            RigEdit::Reparent { .. } => "Reparent".into(),
            RigEdit::SetProps { .. } => "Bone properties".into(),
            RigEdit::InsertNode { node, .. } => format!("Add {}", node.name),
            RigEdit::RemoveNode { node, .. } => format!("Delete {}", node.name),
            RigEdit::SetKind { to, .. } => format!("Convert to {:?}", to.kind),
        }
    }

    /// Node this edit is about (index valid after the edit for inserts, before it for removes).
    pub fn node(&self) -> usize {
        match self {
            RigEdit::Rename { node, .. } | RigEdit::SetTransform { node, .. } | RigEdit::Reparent { node, .. } | RigEdit::SetProps { node, .. } | RigEdit::SetKind { node, .. } => *node,
            RigEdit::InsertNode { index, .. } | RigEdit::RemoveNode { index, .. } => *index,
        }
    }

    /// Old index -> new index after this edit (`None` = removed); `None` overall when indices
    /// do not move.
    pub fn remap(&self, n_before: usize) -> Option<Vec<Option<usize>>> {
        match self {
            RigEdit::InsertNode { index, .. } => Some((0..n_before).map(|i| Some(if i >= *index { i + 1 } else { i })).collect()),
            RigEdit::RemoveNode { index, .. } => Some((0..n_before).map(|i| if i == *index { None } else { Some(if i > *index { i - 1 } else { i }) }).collect()),
            _ => None,
        }
    }

    pub fn apply(&self, s: &mut Scene) -> Result<(), EditError> {
        let n = s.nodes.len();
        let check = |i: usize| if i < n { Ok(()) } else { err(format!("node {i} does not exist")) };
        match self {
            RigEdit::Rename { node, from, to } => {
                check(*node)?;
                if &s.nodes[*node].name != from {
                    return err(format!("rename node {node}: name is {:?}, expected {from:?}", s.nodes[*node].name));
                }
                s.nodes[*node].name = to.clone();
            }
            RigEdit::SetTransform { node, from, to } => {
                check(*node)?;
                if !s.nodes[*node].local.abs_diff_eq(*from, 1e-6) {
                    return err(format!("transform node {node}: current transform differs from the recorded one"));
                }
                s.nodes[*node].local = *to;
            }
            RigEdit::Reparent { node, from_parent, from_pos, to_parent, to_pos } => {
                check(*node)?;
                if let Some(p) = to_parent {
                    check(*p)?;
                    if is_descendant_or_self(s, *p, *node) {
                        return err(format!("reparent node {node}: would create a cycle"));
                    }
                }
                if s.nodes[*node].parent != *from_parent || siblings(s, *from_parent).get(*from_pos) != Some(node) {
                    return err(format!("reparent node {node}: node is not at the recorded position"));
                }
                let len_after = siblings(s, *to_parent).len() - usize::from(to_parent == from_parent);
                if *to_pos > len_after {
                    return err(format!("reparent node {node}: position {to_pos} out of range"));
                }
                siblings_mut(s, *from_parent).remove(*from_pos);
                siblings_mut(s, *to_parent).insert(*to_pos, *node);
                s.nodes[*node].parent = *to_parent;
            }
            RigEdit::SetProps { node, from, to } => {
                check(*node)?;
                if &s.nodes[*node].props != from {
                    return err(format!("properties of node {node} differ from the recorded ones"));
                }
                s.nodes[*node].props = to.clone();
            }
            RigEdit::SetKind { node, from, to } => {
                check(*node)?;
                if NodeShape::of(&s.nodes[*node]) != *from {
                    return err(format!("convert node {node}: its kind / LOD slot differs from the recorded one"));
                }
                let n = &mut s.nodes[*node];
                n.kind = to.kind;
                n.lod = to.lod;
                n.source_class = to.source_class.clone();
            }
            RigEdit::InsertNode { index, parent, pos, node } => {
                if *index > n {
                    return err(format!("insert node at {index}: scene has {n} nodes"));
                }
                if let Some(p) = parent {
                    check(*p)?;
                }
                if !node.children.is_empty() {
                    return err("insert node: only leaves can be inserted");
                }
                if let Some(m) = node.mesh {
                    if m >= s.meshes.len() {
                        return err(format!("insert node: mesh {m} does not exist"));
                    }
                }
                if *pos > siblings(s, *parent).len() {
                    return err(format!("insert node: child position {pos} out of range"));
                }
                let sh = |i: usize| if i >= *index { i + 1 } else { i };
                for nd in &mut s.nodes {
                    nd.parent = nd.parent.map(sh);
                    nd.children.iter_mut().for_each(|c| *c = sh(*c));
                }
                s.roots.iter_mut().for_each(|r| *r = sh(*r));
                let parent2 = parent.map(sh);
                let mut nd = (**node).clone();
                nd.parent = parent2;
                nd.children.clear();
                s.nodes.insert(*index, nd);
                siblings_mut(s, parent2).insert(*pos, *index);
            }
            RigEdit::RemoveNode { index, parent, pos, node } => {
                check(*index)?;
                let cur = &s.nodes[*index];
                // a node may only be removed when nothing is lost: no children, and either no
                // geometry or a mesh another node still uses (an instance copy)
                let orphan = cur.mesh.is_some_and(|m| !s.nodes.iter().enumerate().any(|(i, x)| i != *index && x.mesh == Some(m)));
                if !cur.children.is_empty() || orphan {
                    return err(format!("delete {}: only empty helpers (no children, no geometry) can be deleted", cur.name));
                }
                if cur.name != node.name {
                    return err(format!("delete node {index}: name is {:?}, expected {:?}", cur.name, node.name));
                }
                let parent_now = parent.map(|p| if p >= *index { p + 1 } else { p });
                if cur.parent != parent_now || siblings(s, parent_now).get(*pos) != Some(index) {
                    return err(format!("delete {}: node is not at the recorded position", node.name));
                }
                siblings_mut(s, parent_now).remove(*pos);
                s.nodes.remove(*index);
                let sh = |i: usize| if i > *index { i - 1 } else { i };
                for nd in &mut s.nodes {
                    nd.parent = nd.parent.map(sh);
                    nd.children.iter_mut().for_each(|c| *c = sh(*c));
                }
                s.roots.iter_mut().for_each(|r| *r = sh(*r));
            }
        }
        Ok(())
    }
}

impl SceneEdit {
    /// Old -> new node index map of this edit (`None` = no node moved). Batches compose.
    pub fn node_remap(&self, n_before: usize) -> Option<Vec<Option<usize>>> {
        match self {
            SceneEdit::Rig(r) => r.remap(n_before),
            SceneEdit::Collision(c) => Some(c.remap(n_before)),
            SceneEdit::LodNodes(l) => {
                // removal (descending) then insertion (ascending), as `edit_lod` applies them
                let mut map: Vec<Option<usize>> = (0..n_before).map(Some).collect();
                let mut rm: Vec<usize> = l.remove.iter().map(|r| r.index).collect();
                rm.sort_unstable_by(|a, b| b.cmp(a));
                for r in rm {
                    map.iter_mut().for_each(|x| {
                        *x = x.and_then(|i| match i.cmp(&r) {
                            std::cmp::Ordering::Equal => None,
                            std::cmp::Ordering::Greater => Some(i - 1),
                            std::cmp::Ordering::Less => Some(i),
                        })
                    });
                }
                let mut ins: Vec<usize> = l.insert.iter().map(|r| r.index).collect();
                ins.sort_unstable();
                for a in ins {
                    map.iter_mut().for_each(|x| *x = x.map(|i| if i >= a { i + 1 } else { i }));
                }
                if map.iter().enumerate().all(|(i, x)| *x == Some(i)) {
                    None
                } else {
                    Some(map)
                }
            }
            SceneEdit::Batch { edits, .. } => {
                let mut acc: Option<Vec<Option<usize>>> = None;
                let mut n = n_before;
                for e in edits {
                    let added = node_inserts(e);
                    if let Some(m) = e.node_remap(n) {
                        n = m.iter().flatten().count() + added;
                        acc = Some(match acc {
                            None => m,
                            Some(a) => a.into_iter().map(|x| x.and_then(|i| m[i])).collect(),
                        });
                    } else {
                        n += added;
                    }
                }
                acc
            }
            _ => None,
        }
    }

    /// True when the edit touches the node hierarchy, transforms, names or bone properties.
    pub fn is_rig(&self) -> bool {
        match self {
            SceneEdit::Rig(_) | SceneEdit::Collision(_) => true,
            SceneEdit::Batch { edits, .. } => edits.iter().any(SceneEdit::is_rig),
            _ => false,
        }
    }

    /// Rig edits in application order (flattened batches).
    pub fn rig_edits(&self) -> Vec<&RigEdit> {
        match self {
            SceneEdit::Rig(r) => vec![&**r],
            SceneEdit::Batch { edits, .. } => edits.iter().flat_map(SceneEdit::rig_edits).collect(),
            _ => vec![],
        }
    }
}

/// Nodes a (non-batch or batch) edit inserts.
fn node_inserts(e: &SceneEdit) -> usize {
    match e {
        SceneEdit::Rig(r) => usize::from(matches!(**r, RigEdit::InsertNode { .. })),
        SceneEdit::Collision(c) => usize::from(matches!(**c, crate::edit_collision::CollisionEdit::AddMeshNode { .. })),
        SceneEdit::LodNodes(l) => l.insert.len(),
        SceneEdit::Batch { edits, .. } => edits.iter().map(node_inserts).sum(),
        _ => 0,
    }
}

fn rig(e: RigEdit) -> SceneEdit {
    SceneEdit::Rig(Box::new(e))
}

/// Rename `node`.
pub fn rename(s: &Scene, node: usize, to: &str) -> SceneEdit {
    rig(RigEdit::Rename { node, from: s.nodes[node].name.clone(), to: to.to_string() })
}

/// Set the local transform of `node`.
pub fn set_local(s: &Scene, node: usize, to: Mat4) -> SceneEdit {
    rig(RigEdit::SetTransform { node, from: s.nodes[node].local, to })
}

/// Move `node` so its world position becomes `world_pos` (rotation/scale kept).
pub fn set_world_position(s: &Scene, node: usize, world_pos: Vec3) -> SceneEdit {
    let pw = s.nodes[node].parent.map(|p| s.world_transform(p)).unwrap_or(Mat4::IDENTITY);
    let mut l = s.nodes[node].local;
    let lp = pw.inverse().transform_point3(world_pos);
    l.w_axis = lp.extend(1.0);
    set_local(s, node, l)
}

/// Replace the property list of `node`.
pub fn set_props(s: &Scene, node: usize, to: Vec<(String, String)>) -> SceneEdit {
    rig(RigEdit::SetProps { node, from: s.nodes[node].props.clone(), to })
}

/// Set (Some) / remove (None) one property, keeping the others in order.
pub fn set_prop(s: &Scene, node: usize, key: &str, value: Option<String>) -> Option<SceneEdit> {
    let mut p = s.nodes[node].props.clone();
    let pos = p.iter().position(|(k, _)| k == key);
    match (pos, value) {
        (Some(i), Some(v)) if p[i].1 == v => return None,
        (Some(i), Some(v)) => p[i].1 = v,
        (Some(i), None) => {
            p.remove(i);
        }
        (None, Some(v)) => p.push((key.to_string(), v)),
        (None, None) => return None,
    }
    Some(set_props(s, node, p))
}

pub fn prop<'a>(n: &'a Node, key: &str) -> Option<&'a str> {
    n.props.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Reparent `node` under `new_parent` (None = top level) at the end, keeping its world
/// transform (one undo step: Reparent + SetTransform).
pub fn reparent_keep_world(s: &Scene, node: usize, new_parent: Option<usize>) -> Result<SceneEdit, EditError> {
    if let Some(p) = new_parent {
        if p >= s.nodes.len() {
            return err(format!("reparent: node {p} does not exist"));
        }
        if is_descendant_or_self(s, p, node) {
            return err(format!("reparent {}: {} is inside it", s.nodes[node].name, s.nodes[p].name));
        }
    }
    let cur = s.nodes[node].parent;
    let from_pos = siblings(s, cur).iter().position(|&c| c == node).ok_or_else(|| EditError("node not linked".into()))?;
    let to_pos = siblings(s, new_parent).len() - usize::from(new_parent == cur);
    let world = s.world_transform(node);
    let pw = new_parent.map(|p| s.world_transform(p)).unwrap_or(Mat4::IDENTITY);
    let local = pw.inverse() * world;
    let name = s.nodes[node].name.clone();
    let to_name = new_parent.map(|p| s.nodes[p].name.clone()).unwrap_or_else(|| "(top level)".into());
    Ok(SceneEdit::Batch {
        label: format!("Reparent {name} -> {to_name}"),
        edits: vec![
            rig(RigEdit::Reparent { node, from_parent: cur, from_pos, to_parent: new_parent, to_pos }),
            rig(RigEdit::SetTransform { node, from: s.nodes[node].local, to: local }),
        ],
    })
}

/// Local transform of a new helper at scene point `at` that is turned like its parent
/// and has size 1, whatever scale the parent has.
pub fn local_like_parent(s: &Scene, parent: Option<usize>, at: Vec3) -> Mat4 {
    let pw = parent.map_or(Mat4::IDENTITY, |p| s.world_transform(p));
    let one = |k: f32| if (k.abs() - 1.0).abs() < 1e-4 || k.abs() < 1e-9 { 1.0 } else { 1.0 / k.abs() };
    let k = pw.to_scale_rotation_translation().0;
    Mat4::from_scale_rotation_translation(Vec3::new(one(k.x), one(k.y), one(k.z)), glam::Quat::IDENTITY, pw.inverse().transform_point3(at))
}

/// Add a dummy (helper) named `name` under `parent` at local transform `local` (appended).
pub fn add_dummy(s: &Scene, name: &str, parent: Option<usize>, local: Mat4) -> SceneEdit {
    let mut n = Node::new(name, NodeKind::Dummy);
    n.local = local;
    n.source_class = Some("CDummyNode".into());
    let pos = siblings(s, parent).len();
    rig(RigEdit::InsertNode { index: s.nodes.len(), parent, pos, node: Box::new(n) })
}

/// Delete an empty helper (leaf without geometry).
pub fn delete_helper(s: &Scene, node: usize) -> Result<SceneEdit, EditError> {
    let n = &s.nodes[node];
    if !n.children.is_empty() || n.mesh.is_some() {
        return err(format!("{} is not an empty helper ({} children{})", n.name, n.children.len(), if n.mesh.is_some() { ", has geometry" } else { "" }));
    }
    let pos = siblings(s, n.parent).iter().position(|&c| c == node).ok_or_else(|| EditError("node not linked".into()))?;
    let parent = n.parent.map(|p| if p > node { p - 1 } else { p });
    Ok(rig(RigEdit::RemoveNode { index: node, parent, pos, node: Box::new(n.clone()) }))
}

/// Nodes that [`delete_parts`] would remove for `nodes` (each listed node with its whole
/// subtree, de-duplicated), children before their parent.
pub fn delete_order(s: &Scene, nodes: &[usize]) -> Vec<usize> {
    fn post(s: &Scene, n: usize, seen: &mut std::collections::BTreeSet<usize>, out: &mut Vec<usize>) {
        if !seen.insert(n) {
            return;
        }
        for &c in &s.nodes[n].children {
            post(s, c, seen, out);
        }
        out.push(n);
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    // tops first in index order; a node inside another listed subtree is covered by it
    let mut tops: Vec<usize> = nodes.iter().copied().filter(|&n| n < s.nodes.len()).collect();
    tops.sort_unstable();
    tops.dedup();
    let inside = |n: usize| tops.iter().any(|&t| t != n && is_descendant_or_self(s, n, t));
    let tops: Vec<usize> = tops.iter().copied().filter(|&n| !inside(n)).collect();
    for t in tops {
        post(s, t, &mut seen, &mut out);
    }
    out
}

/// Delete whole parts (ZModeler's Edit > Delete at Object level): every listed node
/// with its subtree, as ONE edit. Built from the existing index-exact removal steps, leaf by
/// leaf (children first): a node whose mesh no remaining node uses goes with its mesh
/// ([`crate::edit_lod::LodNodesEdit`] remove entry), any other node (helpers, instance copies
/// that share their mesh) via [`RigEdit::RemoveNode`]. Undo re-inserts everything at the same
/// node, child and mesh indices (byte-identical). Refused: top-level nodes (layers / scene
/// roots) and anything that would remove the `chassis` (the car's root bone).
pub fn delete_parts(s: &Scene, nodes: &[usize]) -> Result<SceneEdit, EditError> {
    use std::collections::BTreeSet;
    if nodes.is_empty() {
        return err("delete: nothing selected");
    }
    for &n in nodes {
        let Some(x) = s.nodes.get(n) else { return err(format!("delete: node {n} does not exist")) };
        if x.parent.is_none() || x.kind == NodeKind::Layer {
            return err(format!("{} is a top-level node (layer / scene root): it cannot be deleted", x.name));
        }
    }
    let order = delete_order(s, nodes);
    if let Some(&c) = order.iter().find(|&&i| s.nodes[i].name.eq_ignore_ascii_case("chassis")) {
        let what = if nodes.contains(&c) { "the chassis".to_string() } else { format!("the chassis (it is inside {})", s.nodes[nodes[0]].name) };
        return err(format!("refused: this would delete {what}, the car's root bone; every other part hangs off it"));
    }
    let mut users: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for n in &s.nodes {
        if let Some(m) = n.mesh {
            *users.entry(m).or_default() += 1;
        }
    }
    let mut gone_n: BTreeSet<usize> = BTreeSet::new();
    let mut gone_m: BTreeSet<usize> = BTreeSet::new();
    let mut edits = Vec::new();
    for &n in &order {
        let node = &s.nodes[n];
        let Some(p) = node.parent else { return err(format!("{} has no parent", node.name)) };
        let cur = |j: usize, set: &BTreeSet<usize>| j - set.range(..j).count();
        let (ci, cp) = (cur(n, &gone_n), cur(p, &gone_n));
        let pos = s.nodes[p].children.iter().take_while(|&&c| c != n).filter(|c| !gone_n.contains(c)).count();
        let mesh_now = node.mesh.map(|m| cur(m, &gone_m));
        let own_mesh = node.mesh.filter(|m| users.get(m).copied() == Some(1));
        let mut nd = node.clone();
        nd.children.clear();
        nd.mesh = mesh_now;
        if let Some(m) = own_mesh {
            nd.parent = None;
            let mi = mesh_now.unwrap_or(m);
            edits.push(SceneEdit::LodNodes(Box::new(crate::edit_lod::LodNodesEdit {
                label: format!("Delete {}", node.name),
                remove: vec![crate::edit_lod::LodNodeEntry { index: ci, parent: cp, pos, node: nd, mesh_index: mi, mesh: s.meshes[m].clone() }],
                insert: vec![],
            })));
            gone_m.insert(m);
        } else {
            let parent_after = if cp > ci { cp - 1 } else { cp };
            nd.parent = Some(parent_after);
            edits.push(rig(RigEdit::RemoveNode { index: ci, parent: Some(parent_after), pos, node: Box::new(nd) }));
        }
        if let Some(m) = node.mesh {
            if let Some(u) = users.get_mut(&m) {
                *u -= 1;
            }
        }
        gone_n.insert(n);
    }
    let tops: Vec<&str> = nodes.iter().filter(|&&n| !nodes.iter().any(|&t| t != n && is_descendant_or_self(s, n, t))).map(|&n| s.nodes[n].name.as_str()).collect();
    let label = if tops.len() == 1 { format!("Delete {}", tops[0]) } else { format!("Delete {} parts", tops.len()) };
    Ok(SceneEdit::Batch { label, edits })
}

/// Left/right counterpart of a GTA bone name (`window_lf` <-> `window_rf`, `headlight_l` <->
/// `headlight_r`, `door_dside_f` <-> `door_pside_f`, `wheel_lm1` <-> `wheel_rm1`, `neon_l` <->
/// `neon_r`). `None` when the name has no side.
pub fn mirror_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("dside") {
        return Some(swap_ci(name, "dside", "pside"));
    }
    if lower.contains("pside") {
        return Some(swap_ci(name, "pside", "dside"));
    }
    // last `_` segment starting with l/r followed by f/r/m/digits or nothing
    let us = name.rfind('_')?;
    let seg = &name[us + 1..];
    let b = seg.as_bytes();
    if b.is_empty() {
        return None;
    }
    let rest = &seg[1..];
    let side_ok = rest.is_empty() || rest.chars().all(|c| matches!(c.to_ascii_lowercase(), 'f' | 'r' | 'm') || c.is_ascii_digit());
    if !side_ok || rest.len() > 3 {
        return None;
    }
    let sw = match b[0] {
        b'l' => 'r',
        b'r' => 'l',
        b'L' => 'R',
        b'R' => 'L',
        _ => return None,
    };
    Some(format!("{}_{}{}", &name[..us], sw, rest))
}

fn swap_ci(s: &str, a: &str, b: &str) -> String {
    let i = s.to_ascii_lowercase().find(a).unwrap();
    let rep = if s[i..i + a.len()].chars().next().is_some_and(|c| c.is_ascii_uppercase()) { b.to_ascii_uppercase() } else { b.to_string() };
    format!("{}{}{}", &s[..i], rep, &s[i + a.len()..])
}

/// World transform mirrored across the model's X = 0 plane (ZModeler and GTA both put left/right
/// on X). `S * M * S` keeps a proper rotation (a reflected frame would not be a valid bone).
pub fn mirror_x(m: Mat4) -> Mat4 {
    let s = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    s * m * s
}

/// Create the L<->R counterpart of helper `node`: mirrored name, world transform mirrored in X,
/// parent = the mirrored counterpart of its parent when that exists (window_lf under
/// door_dside_f -> window_rf under door_pside_f), else the same parent. Properties are copied.
/// Geometry is not duplicated (the new node is a dummy).
pub fn mirror_node(s: &Scene, node: usize) -> Result<(SceneEdit, String), EditError> {
    let n = &s.nodes[node];
    let Some(name) = mirror_name(&n.name) else { return err(format!("{} has no left/right side in its name", n.name)) };
    if find_by_name(s, &name).is_some() {
        return err(format!("{name} already exists"));
    }
    let parent = n.parent.map(|p| mirror_name(&s.nodes[p].name).and_then(|m| find_by_name(s, &m)).unwrap_or(p));
    let world = mirror_x(s.world_transform(node));
    let pw = parent.map(|p| s.world_transform(p)).unwrap_or(Mat4::IDENTITY);
    let mut e = add_dummy(s, &name, parent, pw.inverse() * world);
    if let SceneEdit::Rig(r) = &mut e {
        if let RigEdit::InsertNode { node: nd, .. } = &mut **r {
            nd.props = n.props.clone();
        }
    }
    Ok((e, name))
}

/// First node with this name (exact, then case-insensitive).
pub fn find_by_name(s: &Scene, name: &str) -> Option<usize> {
    s.nodes.iter().position(|n| n.name == name).or_else(|| s.nodes.iter().position(|n| n.name.eq_ignore_ascii_case(name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::History;

    fn scene() -> Scene {
        let mut s = Scene::default();
        let root = s.add_node(Node::new("chassis", NodeKind::Dummy), None);
        let mut d = Node::new("door_dside_f", NodeKind::Dummy);
        d.local = Mat4::from_translation(Vec3::new(0.9, 0.2, -0.8));
        let door = s.add_node(d, Some(root));
        let mut w = Node::new("window_lf", NodeKind::Dummy);
        w.local = Mat4::from_translation(Vec3::new(-0.1, 0.5, 0.6));
        s.add_node(w, Some(door));
        let mut p = Node::new("door_pside_f", NodeKind::Dummy);
        p.local = Mat4::from_translation(Vec3::new(-0.9, 0.2, -0.8));
        s.add_node(p, Some(root));
        s.add_node(Node::new("seat_dside_f", NodeKind::Dummy), Some(root));
        s
    }

    fn check_links(s: &Scene) {
        for (i, n) in s.nodes.iter().enumerate() {
            for &c in &n.children {
                assert_eq!(s.nodes[c].parent, Some(i), "child {c} of {i}");
            }
            match n.parent {
                Some(p) => assert!(s.nodes[p].children.contains(&i)),
                None => assert!(s.roots.contains(&i)),
            }
        }
    }

    #[test]
    fn mirror_names() {
        for (a, b) in [("window_lf", "window_rf"), ("headlight_l", "headlight_r"), ("door_dside_f", "door_pside_f"), ("handle_pside_r", "handle_dside_r"), ("wheel_lm1", "wheel_rm1"), ("neon_l", "neon_r"), ("indicator_rr", "indicator_lr"), ("taillight_R", "taillight_L")] {
            assert_eq!(mirror_name(a).as_deref(), Some(b), "{a}");
        }
        for n in ["chassis", "bonnet", "siren1", "extra_1", "misc_a", "boot", "exhaust_2", "wheelmesh_lf_ng"] {
            assert_eq!(mirror_name(n), None, "{n}");
        }
    }

    #[test]
    fn insert_remove_reparent_undo() {
        let mut s = scene();
        let mut h = History::new();
        let n0 = s.nodes.len();
        // insert a dummy in the middle (index 2) under the door
        let e = rig(RigEdit::InsertNode { index: 2, parent: Some(1), pos: 0, node: Box::new(Node::new("handle_dside_f", NodeKind::Dummy)) });
        assert_eq!(e.node_remap(n0).unwrap(), vec![Some(0), Some(1), Some(3), Some(4), Some(5)]);
        h.apply(&mut s, e).unwrap();
        check_links(&s);
        assert_eq!(s.nodes[2].name, "handle_dside_f");
        assert_eq!(s.nodes[3].parent, Some(1)); // window shifted
        // delete it again through the helper, then undo twice
        let d = delete_helper(&s, 2).unwrap();
        h.apply(&mut s, d).unwrap();
        check_links(&s);
        assert_eq!(s.nodes.len(), n0);
        h.undo(&mut s).unwrap();
        assert_eq!(s.nodes[2].name, "handle_dside_f");
        h.undo(&mut s).unwrap();
        assert_eq!(s.nodes.len(), n0);
        check_links(&s);
        // reparent keeping the world position
        let win = find_by_name(&s, "window_lf").unwrap();
        let w0 = s.world_transform(win);
        let e = reparent_keep_world(&s, win, Some(0)).unwrap();
        h.apply(&mut s, e).unwrap();
        check_links(&s);
        assert_eq!(s.nodes[win].parent, Some(0));
        assert!(s.world_transform(win).abs_diff_eq(w0, 1e-5));
        // cycle refused
        assert!(reparent_keep_world(&s, 0, Some(1)).is_err());
        h.undo(&mut s).unwrap();
        assert_eq!(s.nodes[win].parent, Some(1));
        // a non-empty helper cannot be deleted
        assert!(delete_helper(&s, 1).is_err());
    }

    #[test]
    fn delete_parts_with_children_meshes_and_shared_shape_undo_exact() {
        use crate::{Mesh, SubMesh};
        let mesh = |k: u32| Mesh { name: format!("m{k}"), positions: vec![[k as f32, 0.0, 0.0]; 3], indices: vec![0, 1, 2], submeshes: vec![SubMesh { material: 0, start: 0, count: 3 }], ..Default::default() };
        let mut s = scene();
        // door (1) gets a mesh of its own; window (2) gets a mesh shared with the seat (4);
        // a late child of the door (index 5, appended) with its own mesh, and a reparent that
        // puts the passenger door (3) under the late node (a child with a LOWER index)
        for k in 0..3 {
            s.meshes.push(mesh(k));
        }
        s.nodes[1].mesh = Some(0);
        s.nodes[2].mesh = Some(1);
        s.nodes[4].mesh = Some(1);
        let mut late = Node::new("door_handle", NodeKind::Mesh);
        late.mesh = Some(2);
        let late = s.add_node(late, Some(1));
        reparent_keep_world(&s, 3, Some(late)).unwrap().apply(&mut s).unwrap();
        check_links(&s);
        let fp = |s: &Scene| format!("{:?}", (&s.roots, s.nodes.iter().map(|n| (&n.name, n.parent, &n.children, n.mesh, n.local)).collect::<Vec<_>>(), s.meshes.iter().map(|m| &m.name).collect::<Vec<_>>()));
        let before = fp(&s);
        assert_eq!(delete_order(&s, &[1, 2]), vec![2, 3, 5, 1], "children first, listed child covered by its parent");
        let e = delete_parts(&s, &[1, 2]).unwrap();
        assert_eq!(e.label(), "Delete door_dside_f");
        let mut h = History::new();
        h.apply(&mut s, e).unwrap();
        check_links(&s);
        assert_eq!(s.nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["chassis", "seat_dside_f"]);
        // the shared mesh stays (the seat still uses it), the door's and the handle's go
        assert_eq!(s.meshes.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["m1"]);
        assert_eq!(s.nodes[1].mesh, Some(0));
        h.undo(&mut s).unwrap();
        check_links(&s);
        assert_eq!(fp(&s), before, "undo is exact");
        h.redo(&mut s).unwrap();
        assert_eq!(s.nodes.len(), 2);
        h.undo(&mut s).unwrap();
        // refusals: the chassis, a subtree holding it, a top-level node
        assert!(delete_parts(&s, &[0]).unwrap_err().0.contains("chassis"));
        let mut t = Scene::default();
        let layer = t.add_node(Node::new("Layer 0", NodeKind::Layer), None);
        let r = t.add_node(Node::new("#Root_0", NodeKind::Group), Some(layer));
        t.add_node(Node::new("chassis", NodeKind::Dummy), Some(r));
        assert!(delete_parts(&t, &[layer]).is_err());
        assert!(delete_parts(&t, &[r]).unwrap_err().0.contains("chassis"));
    }

    #[test]
    fn mirror_window_under_mirrored_door() {
        let mut s = scene();
        let win = find_by_name(&s, "window_lf").unwrap();
        let (e, name) = mirror_node(&s, win).unwrap();
        assert_eq!(name, "window_rf");
        e.apply(&mut s).unwrap();
        let n = find_by_name(&s, "window_rf").unwrap();
        assert_eq!(s.nodes[s.nodes[n].parent.unwrap()].name, "door_pside_f");
        let a = s.world_transform(win).w_axis.truncate();
        let b = s.world_transform(n).w_axis.truncate();
        assert!((b - Vec3::new(-a.x, a.y, a.z)).length() < 1e-5, "{a} {b}");
        assert!(mirror_node(&s, win).is_err(), "exists already");
    }

    #[test]
    fn props_and_rename() {
        let mut s = scene();
        let e = set_prop(&s, 1, PROP_BONE_FLAGS, Some("0x100f".into())).unwrap();
        e.apply(&mut s).unwrap();
        assert_eq!(prop(&s.nodes[1], PROP_BONE_FLAGS), Some("0x100f"));
        assert!(set_prop(&s, 1, PROP_BONE_FLAGS, Some("0x100f".into())).is_none());
        let r = rename(&s, 4, "seat_pside_f");
        r.apply(&mut s).unwrap();
        r.invert().apply(&mut s).unwrap();
        assert_eq!(s.nodes[4].name, "seat_dside_f");
        // stale precondition refused
        assert!(r.invert().apply(&mut s).is_err());
    }
}
