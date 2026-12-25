//! Journaled rig edits: the project side of `upfit_scene::edit_rig`.
//!
//! The app edits an index-addressed `upfit_scene::Scene`; journal ops address nodes by stable
//! [`NodeId`]. [`Project::execute_scene_edit`] translates an app edit step by step with the
//! project's *live* id table (an inserted helper gets a fresh id, later sub-edits of the same
//! batch see it) and journals the result as one op, so the document and the project stay
//! index-aligned: [`Op::InsertNode`] / [`Op::RemoveNode`] insert/remove at the same index the app
//! did (the older subtree ops `RestoreNode` append at the end instead).

use crate::doc::{mat_to, NodeDoc, NodeId};
use crate::error::{Error, Result};
use crate::ops::Op;
use crate::project::Project;
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_rig::RigEdit;

fn op_err(msg: impl Into<String>) -> Error {
    Error::Op(msg.into())
}

/// Journal op for a rig edit with a static index -> id map (inserted nodes get `fresh`).
pub(crate) fn rig_op_with(e: &RigEdit, node_id: &dyn Fn(usize) -> NodeId, fresh: NodeId) -> Op {
    match e {
        RigEdit::Rename { node, from, to } => Op::Rename { node: node_id(*node), from: from.clone(), to: to.clone() },
        RigEdit::SetTransform { node, from, to } => Op::SetTransform { node: node_id(*node), from: mat_to(from), to: mat_to(to) },
        RigEdit::Reparent { node, from_parent, from_pos, to_parent, to_pos } => Op::Reparent {
            node: node_id(*node),
            from_parent: from_parent.map(node_id),
            from_index: *from_pos,
            to_parent: to_parent.map(node_id),
            to_index: *to_pos,
        },
        RigEdit::SetProps { node, from, to } => Op::SetNodeProps { node: node_id(*node), from: from.clone(), to: to.clone() },
        RigEdit::SetKind { node, from, to } => Op::SetNodeKind { node: node_id(*node), from: from.clone(), to: to.clone() },
        RigEdit::InsertNode { index, parent, pos, node } => {
            // `parent` is an index in the scene without the node: same as the current indexing
            let mut nd = leaf_doc(node, fresh);
            nd.parent = parent.map(node_id);
            Op::InsertNode { index: *index, pos: *pos, node: Box::new(nd) }
        }
        RigEdit::RemoveNode { index, parent, pos, node } => {
            // `parent` is in the indexing without the node; map through the current one
            let p_now = parent.map(|p| if p >= *index { p + 1 } else { p });
            let mut nd = leaf_doc(node, node_id(*index));
            nd.parent = p_now.map(node_id);
            Op::RemoveNode { index: *index, pos: *pos, node: Box::new(nd) }
        }
    }
}

/// NodeDoc of a leaf without links (the caller sets `parent`).
fn leaf_doc(n: &upfit_scene::Node, id: NodeId) -> NodeDoc {
    let mut c = n.clone();
    c.parent = None;
    c.children.clear();
    NodeDoc::from_node(&c, id, &[])
}

impl Project {
    fn rig_idx(&self, id: NodeId) -> Result<usize> {
        self.node_index(id).ok_or_else(|| op_err(format!("node {id} does not exist")))
    }

    /// Apply SetNodeProps / InsertNode / RemoveNode (called from `apply_op`).
    pub(crate) fn apply_rig_op(&mut self, op: &Op) -> Result<()> {
        match op {
            Op::SetNodeProps { node, from, to } => {
                let i = self.rig_idx(*node)?;
                if &self.scene.nodes[i].props != from {
                    return Err(op_err(format!("set_node_props {node}: properties differ from the recorded ones")));
                }
                self.scene.nodes[i].props = to.clone();
            }
            Op::SetNodeKind { node, from, to } => {
                let i = self.rig_idx(*node)?;
                let edit = RigEdit::SetKind { node: i, from: from.clone(), to: to.clone() };
                edit.apply(&mut self.scene).map_err(|e| op_err(format!("set_node_kind: {e}")))?;
            }
            Op::InsertNode { index, pos, node } => {
                if self.node_index(node.id).is_some() {
                    return Err(op_err(format!("insert_node: node {} already exists", node.id)));
                }
                if *index > self.scene.nodes.len() {
                    return Err(op_err(format!("insert_node at {index}: project has {} nodes", self.scene.nodes.len())));
                }
                if let Some(m) = node.mesh {
                    if m >= self.scene.meshes.len() {
                        return Err(op_err(format!("insert_node: mesh {m} does not exist")));
                    }
                }
                let parent = node.parent.map(|p| self.rig_idx(p)).transpose()?;
                let n_sib = match parent {
                    Some(p) => self.scene.nodes[p].children.len(),
                    None => self.scene.roots.len(),
                };
                if *pos > n_sib {
                    return Err(op_err(format!("insert_node: child position {pos} out of range")));
                }
                let edit = RigEdit::InsertNode { index: *index, parent, pos: *pos, node: Box::new(node.to_node_unlinked()) };
                edit.apply(&mut self.scene).map_err(|e| op_err(format!("insert_node: {e}")))?;
                self.ids.insert(*index, node.id);
                self.next_id = self.next_id.max(node.id.0 + 1);
            }
            Op::RemoveNode { index, pos, node } => {
                if self.ids.get(*index) != Some(&node.id) {
                    return Err(op_err(format!("remove_node: node {} is not at index {index}", node.id)));
                }
                let parent_now = node.parent.map(|p| self.rig_idx(p)).transpose()?;
                let parent = parent_now.map(|p| if p > *index { p - 1 } else { p });
                let edit = RigEdit::RemoveNode { index: *index, parent, pos: *pos, node: Box::new(node.to_node_unlinked()) };
                edit.apply(&mut self.scene).map_err(|e| op_err(format!("remove_node: {e}")))?;
                self.ids.remove(*index);
            }
            _ => return Err(op_err("apply_rig_op: not a rig op")),
        }
        Ok(())
    }

    /// Journal op for one app edit with the current ids (no state change; inserted nodes get the
    /// next free id).
    pub fn scene_edit_op(&mut self, e: &SceneEdit) -> Op {
        self.sync_ids();
        let ids = self.ids.clone();
        let fresh = NodeId(self.next_id);
        match e {
            SceneEdit::Rig(r) => rig_op_with(r, &|i| ids[i], fresh),
            SceneEdit::Collision(c) => {
                // the generated mesh's blob must exist before the op is applied/replayed
                self.prepare_collision_edit(c);
                crate::collision::mesh_node_op(c, &|i| ids[i], fresh)
            }
            SceneEdit::LodNodes(l) => self.lod_edit_op(l),
            SceneEdit::Instance(x) => {
                self.prepare_instance_edit(x);
                crate::instance::instance_op(x, &|i| ids[i])
            }
            _ => Op::from_scene_edit_with(e, &|i| ids[i]),
        }
    }

    /// Apply an app-level edit (any [`SceneEdit`], rig edits included) as ONE journaled op.
    /// Batches are translated step by step against the live id table, so a helper inserted by
    /// the batch can be renamed/re-parented by a later step of the same batch.
    pub fn execute_scene_edit(&mut self, e: &SceneEdit) -> Result<()> {
        let mut done: Vec<Op> = Vec::new();
        let label = e.label();
        let leaves: Vec<SceneEdit> = flatten(e);
        for x in &leaves {
            let op = self.scene_edit_op(x);
            if let Err(err) = self.apply_op(&op, None) {
                for o in done.iter().rev() {
                    self.apply_op(&o.invert(), None).expect("rollback of a just-applied op");
                }
                return Err(err);
            }
            done.push(op);
        }
        for o in done.iter().rev() {
            self.apply_op(&o.invert(), None).expect("rollback of a just-applied op");
        }
        // a named batch keeps its name in the history even with a single step (an
        // add-on action is always "<add-on>: <action>")
        let op = if done.len() == 1 && !matches!(e, SceneEdit::Batch { .. }) { done.pop().unwrap() } else { Op::Batch { label, ops: done } };
        self.execute(op)
    }
}

fn flatten(e: &SceneEdit) -> Vec<SceneEdit> {
    match e {
        SceneEdit::Batch { edits, .. } => edits.iter().flat_map(flatten).collect(),
        x => vec![x.clone()],
    }
}
