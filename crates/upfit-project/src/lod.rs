//! Journaled LOD-node edits (auto-LOD): the project side of
//! `upfit_scene::edit_lod::LodNodesEdit`.
//!
//! [`Op::LodNodes`] removes and inserts leaf mesh nodes index-exactly (node order, child order,
//! mesh order), so undo restores a byte-identical `scene.json`. Geometry of every inserted AND
//! removed mesh lives in content-addressed mesh blobs written before the op is journaled, so
//! replay, redo and undo reload them (like `Op::Import` / `Op::AddMeshNode`).

use crate::doc::{MeshDoc, NodeDoc, NodeId};
use crate::error::{Error, Result};
use crate::ops::Op;
use crate::project::Project;
use crate::{blob, store};
use serde::{Deserialize, Serialize};
use upfit_scene::edit_lod::{check_insert, check_remove, insert_entries, remove_entries, LodNodeEntry, LodNodesEdit};
use upfit_scene::Mesh;

fn op_err(msg: impl Into<String>) -> Error {
    Error::Op(msg.into())
}

/// One leaf mesh node of an [`Op::LodNodes`] (indices in the state where the node exists).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LodNodeDoc {
    /// Node index.
    pub index: usize,
    /// Child position under `node.parent`.
    pub pos: usize,
    /// The node (`parent` = parent id, no children, `mesh` = `mesh_index`).
    pub node: NodeDoc,
    pub mesh_index: usize,
    pub mesh: MeshDoc,
}

fn hash_of(m: &Mesh) -> crate::hash::BlobHash {
    crate::hash::BlobHash::of(&blob::encode_payload(m))
}

fn doc_of(e: &LodNodeEntry, id: NodeId, parent: NodeId) -> LodNodeDoc {
    let mut n = e.node.clone();
    n.parent = None;
    n.children.clear();
    n.mesh = Some(e.mesh_index);
    let mut d = NodeDoc::from_node(&n, id, &[]);
    d.parent = Some(parent);
    LodNodeDoc { index: e.index, pos: e.pos, node: d, mesh_index: e.mesh_index, mesh: MeshDoc::from_mesh(&e.mesh, hash_of(&e.mesh)) }
}

/// Static translation (scene index -> id map; inserted nodes get `fresh`, `fresh + 1`, ...).
pub(crate) fn lod_op_with(e: &LodNodesEdit, node_id: &dyn Fn(usize) -> NodeId, fresh: NodeId) -> Op {
    let remove = e.remove.iter().map(|r| doc_of(r, node_id(r.index), node_id(r.parent))).collect();
    // parents of inserted entries are final-state indices of nodes that existed before: map
    // them back to the pre-edit index to look up their id
    let removed: Vec<usize> = e.remove.iter().map(|r| r.index).collect();
    let inserted: std::collections::BTreeSet<usize> = e.insert.iter().map(|r| r.index).collect();
    let pre_index = |f: usize| -> usize {
        let after_removal = f - inserted.range(..f).count();
        // invert the removal compaction
        let mut rm = removed.clone();
        rm.sort_unstable();
        let mut i = after_removal;
        for r in rm {
            if r <= i {
                i += 1;
            }
        }
        i
    };
    let mut ins: Vec<&LodNodeEntry> = e.insert.iter().collect();
    ins.sort_by_key(|x| x.index);
    let insert = ins.iter().enumerate().map(|(k, r)| doc_of(r, NodeId(fresh.0 + k as u64), node_id(pre_index(r.parent)))).collect();
    Op::LodNodes { label: e.label.clone(), remove, insert }
}

impl Project {
    /// Journal op for a LOD-node edit with the live ids; writes the blobs of every inserted and
    /// removed mesh first (replay / redo / undo read them).
    pub(crate) fn lod_edit_op(&mut self, e: &LodNodesEdit) -> Op {
        self.sync_ids();
        for r in e.remove.iter().chain(&e.insert) {
            // an I/O error surfaces when the op is applied (the blob read fails there)
            let _ = self.write_mesh_blob(&r.mesh);
        }
        let ids = self.ids.clone();
        lod_op_with(e, &|i| ids[i], NodeId(self.next_id))
    }

    fn load_lod_mesh(&self, md: &MeshDoc) -> Result<Mesh> {
        let path = store::mesh_path(&self.root, md.blob);
        let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, e))?;
        let geo = blob::decode_mesh_blob(&bytes, md.blob).map_err(|k| op_err(format!("LOD mesh blob {}: {k:?}", path.display())))?;
        let mut m = md.to_mesh_shell();
        geo.apply_to(&mut m);
        Ok(m)
    }

    /// Apply [`Op::LodNodes`] (called from `apply_op`).
    pub(crate) fn apply_lod_op(&mut self, remove: &[LodNodeDoc], insert: &[LodNodeDoc]) -> Result<()> {
        // ---- removal (current coordinates)
        let mut rents = Vec::with_capacity(remove.len());
        for d in remove {
            if self.ids.get(d.index) != Some(&d.node.id) {
                return Err(op_err(format!("lod_nodes: node {} is not at index {}", d.node.id, d.index)));
            }
            let parent = d.node.parent.and_then(|p| self.node_index(p)).ok_or_else(|| op_err(format!("lod_nodes {}: parent missing", d.node.name)))?;
            let mesh = self.scene.meshes.get(d.mesh_index).cloned().ok_or_else(|| op_err(format!("lod_nodes {}: mesh {} missing", d.node.name, d.mesh_index)))?;
            rents.push(LodNodeEntry { index: d.index, parent, pos: d.pos, node: d.node.to_node_unlinked(), mesh_index: d.mesh_index, mesh });
        }
        // load inserted meshes before touching anything
        let mut meshes = Vec::with_capacity(insert.len());
        for d in insert {
            if self.node_index(d.node.id).is_some() && !remove.iter().any(|r| r.node.id == d.node.id) {
                return Err(op_err(format!("lod_nodes: node {} already exists", d.node.id)));
            }
            meshes.push(self.load_lod_mesh(&d.mesh)?);
        }
        check_remove(&self.scene, &rents).map_err(|e| op_err(format!("lod_nodes: {e}")))?;
        let saved = (self.ids.clone(), self.mesh_blob.clone(), self.mesh_gen.clone(), self.broken_meshes.clone());
        remove_entries(&mut self.scene, &rents);
        let mut nodes: Vec<usize> = rents.iter().map(|e| e.index).collect();
        nodes.sort_unstable_by(|a, b| b.cmp(a));
        for i in nodes {
            self.ids.remove(i);
        }
        let mut ms: Vec<usize> = rents.iter().map(|e| e.mesh_index).collect();
        ms.sort_unstable_by(|a, b| b.cmp(a));
        for m in ms {
            self.mesh_blob.remove(m);
            self.mesh_gen.remove(m);
            self.broken_meshes = std::mem::take(&mut self.broken_meshes).into_iter().filter(|(i, _)| *i != m).map(|(i, d)| (if i > m { i - 1 } else { i }, d)).collect();
        }
        // ---- insertion (final coordinates)
        let mut order: Vec<usize> = (0..insert.len()).collect();
        order.sort_by_key(|&k| insert[k].index);
        let mut ids_after = self.ids.clone();
        for &k in &order {
            if insert[k].index > ids_after.len() {
                self.restore_after_failed_insert(&rents, saved);
                return Err(op_err("lod_nodes: insert index out of range"));
            }
            ids_after.insert(insert[k].index, insert[k].node.id);
        }
        let mut ients = Vec::with_capacity(insert.len());
        for (d, mesh) in insert.iter().zip(meshes) {
            let Some(parent) = d.node.parent.and_then(|p| ids_after.iter().position(|&x| x == p)) else {
                self.restore_after_failed_insert(&rents, saved);
                return Err(op_err(format!("lod_nodes {}: parent missing", d.node.name)));
            };
            ients.push(LodNodeEntry { index: d.index, parent, pos: d.pos, node: d.node.to_node_unlinked(), mesh_index: d.mesh_index, mesh });
        }
        if let Err(e) = check_insert(&self.scene, &ients) {
            self.restore_after_failed_insert(&rents, saved);
            return Err(op_err(format!("lod_nodes: {e}")));
        }
        insert_entries(&mut self.scene, &ients);
        self.ids = ids_after;
        let mut by_mesh: Vec<&LodNodeDoc> = insert.iter().collect();
        by_mesh.sort_by_key(|d| d.mesh_index);
        for d in by_mesh {
            self.mesh_blob.insert(d.mesh_index, Some(d.mesh.blob));
            self.mesh_gen.insert(d.mesh_index, 0);
            self.broken_meshes = std::mem::take(&mut self.broken_meshes).into_iter().map(|(i, x)| (if i >= d.mesh_index { i + 1 } else { i }, x)).collect();
            self.next_id = self.next_id.max(d.node.id.0 + 1);
        }
        for d in insert {
            self.next_id = self.next_id.max(d.node.id.0 + 1);
        }
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    fn restore_after_failed_insert(
        &mut self,
        rents: &[LodNodeEntry],
        saved: (Vec<NodeId>, Vec<Option<crate::hash::BlobHash>>, Vec<u64>, std::collections::HashMap<usize, MeshDoc>),
    ) {
        insert_entries(&mut self.scene, rents);
        self.ids = saved.0;
        self.mesh_blob = saved.1;
        self.mesh_gen = saved.2;
        self.broken_meshes = saved.3;
    }
}
