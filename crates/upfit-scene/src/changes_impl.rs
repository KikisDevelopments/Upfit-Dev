//! Implementation of [`SceneEdit::changes`] (see `changes`).

use std::collections::HashMap;

use crate::changes::{EditChanges, FaceMap};
use crate::edit::SceneEdit;
use crate::edit_collision::CollisionEdit;
use crate::edit_rig::RigEdit;
use crate::Scene;

/// Index bookkeeping for one kind of item (nodes or meshes).
struct Track {
    /// original index -> current index
    cur: Vec<Option<usize>>,
    n: usize,
    moved: bool,
    added: Vec<usize>,
    removed: Vec<usize>,
    /// category lists in current numbering
    lists: Vec<Vec<usize>>,
}

impl Track {
    fn new(n: usize, lists: usize) -> Track {
        Track { cur: (0..n).map(Some).collect(), n, moved: false, added: Vec::new(), removed: Vec::new(), lists: vec![Vec::new(); lists] }
    }
    fn map_all(&mut self, f: impl Fn(usize) -> Option<usize>) {
        for x in self.cur.iter_mut() {
            *x = x.and_then(&f);
        }
        self.added = self.added.iter().filter_map(|&i| f(i)).collect();
        for l in self.lists.iter_mut() {
            *l = l.iter().filter_map(|&i| f(i)).collect();
        }
    }
    fn insert(&mut self, at: usize) {
        if at != self.n {
            self.moved = true;
        }
        self.map_all(|i| Some(if i >= at { i + 1 } else { i }));
        self.added.push(at);
        self.n += 1;
    }
    fn remove(&mut self, at: usize) {
        if let Some(orig) = self.cur.iter().position(|&c| c == Some(at)) {
            self.removed.push(orig);
        }
        self.moved = true;
        self.map_all(|i| match i.cmp(&at) {
            std::cmp::Ordering::Less => Some(i),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(i - 1),
        });
        self.n -= 1;
    }
    fn is_added(&self, i: usize) -> bool {
        self.added.contains(&i)
    }
}

const MOVED: usize = 0;
const RELINKED: usize = 1;
const CHANGED: usize = 2;
const GEOMETRY: usize = 0;

struct Walk<'a> {
    before: &'a Scene,
    nodes: Track,
    meshes: Track,
    /// current mesh index -> (old face -> current face, current face count)
    faces: HashMap<usize, (Vec<Option<u32>>, usize)>,
    materials: Vec<usize>,
    textures: Vec<usize>,
    scene_props: Vec<String>,
}

impl Walk<'_> {
    fn mesh_insert(&mut self, at: usize) {
        self.meshes.insert(at);
        self.faces = std::mem::take(&mut self.faces).into_iter().map(|(k, v)| (if k >= at { k + 1 } else { k }, v)).collect();
    }
    fn mesh_remove(&mut self, at: usize) {
        self.meshes.remove(at);
        self.faces = std::mem::take(&mut self.faces).into_iter().filter(|(k, _)| *k != at).map(|(k, v)| (if k > at { k - 1 } else { k }, v)).collect();
    }

    fn leaf(&mut self, e: &SceneEdit) {
        match e {
            SceneEdit::Batch { edits, .. } => edits.iter().for_each(|x| self.leaf(x)),
            SceneEdit::Rig(r) => match &**r {
                RigEdit::Rename { node, .. } | RigEdit::SetProps { node, .. } | RigEdit::SetKind { node, .. } => self.nodes.lists[CHANGED].push(*node),
                RigEdit::SetTransform { node, .. } => self.nodes.lists[MOVED].push(*node),
                RigEdit::Reparent { node, .. } => self.nodes.lists[RELINKED].push(*node),
                RigEdit::InsertNode { index, .. } => self.nodes.insert(*index),
                RigEdit::RemoveNode { index, .. } => self.nodes.remove(*index),
            },
            SceneEdit::Collision(c) => match &**c {
                CollisionEdit::AddMeshNode { node_index, mesh_index, .. } => {
                    self.mesh_insert(*mesh_index);
                    self.nodes.insert(*node_index);
                }
                CollisionEdit::RemoveMeshNode { node_index, mesh_index, .. } => {
                    self.nodes.remove(*node_index);
                    self.mesh_remove(*mesh_index);
                }
            },
            SceneEdit::LodNodes(l) => {
                let mut ns: Vec<usize> = l.remove.iter().map(|r| r.index).collect();
                ns.sort_unstable_by(|a, b| b.cmp(a));
                ns.into_iter().for_each(|i| self.nodes.remove(i));
                let mut ms: Vec<usize> = l.remove.iter().map(|r| r.mesh_index).collect();
                ms.sort_unstable_by(|a, b| b.cmp(a));
                ms.into_iter().for_each(|i| self.mesh_remove(i));
                let mut ms: Vec<usize> = l.insert.iter().map(|r| r.mesh_index).collect();
                ms.sort_unstable();
                ms.into_iter().for_each(|i| self.mesh_insert(i));
                let mut ns: Vec<usize> = l.insert.iter().map(|r| r.index).collect();
                ns.sort_unstable();
                ns.into_iter().for_each(|i| self.nodes.insert(i));
            }
            SceneEdit::Mesh(m) => {
                let mi = m.mesh;
                if self.meshes.is_added(mi) {
                    return;
                }
                self.meshes.lists[GEOMETRY].push(mi);
                if !m.steps.iter().any(|s| matches!(s, crate::edit_mesh::MeshStep::Faces { .. })) {
                    return;
                }
                let entry = self.faces.entry(mi).or_insert_with(|| {
                    let orig = self.meshes.cur.iter().position(|&c| c == Some(mi));
                    let n = orig.and_then(|o| self.before.meshes.get(o)).map_or(0, |x| x.indices.len() / 3);
                    ((0..n as u32).map(Some).collect(), n)
                });
                let (step, n_after) = m.face_map(entry.1);
                for x in entry.0.iter_mut() {
                    *x = x.and_then(|f| step.get(f as usize).copied().flatten());
                }
                entry.1 = n_after;
            }
            SceneEdit::SetFaceMaterial(f) => {
                if !self.meshes.is_added(f.mesh) {
                    self.meshes.lists[GEOMETRY].push(f.mesh);
                }
            }
            SceneEdit::SetVertexColors { mesh, .. } | SceneEdit::AddColorSet { mesh, .. } | SceneEdit::RemoveColorSet { mesh, .. } => {
                if !self.meshes.is_added(*mesh) {
                    self.meshes.lists[GEOMETRY].push(*mesh);
                }
            }
            SceneEdit::Instance(x) => match &**x {
                crate::edit_instance::InstanceEdit::AddMesh { index, .. } => self.mesh_insert(*index),
                crate::edit_instance::InstanceEdit::RemoveMesh { index, .. } => self.mesh_remove(*index),
                crate::edit_instance::InstanceEdit::SetNodeMesh { node, .. } => self.nodes.lists[CHANGED].push(*node),
                crate::edit_instance::InstanceEdit::AddTexture { index, .. } | crate::edit_instance::InstanceEdit::RemoveTexture { index, .. } => self.textures.push(*index),
            },
            SceneEdit::SetNodeProp { node, .. } => self.nodes.lists[CHANGED].push(*node),
            SceneEdit::SetSceneProp { key, .. } => self.scene_props.push(key.clone()),
            SceneEdit::SetMaterial { index, .. } | SceneEdit::AddMaterial { index, .. } | SceneEdit::RemoveMaterial { index, .. } => self.materials.push(*index),
            SceneEdit::SetSubmeshMaterial { mesh, from, to, .. } => {
                self.materials.extend([*from, *to]);
                if !self.meshes.is_added(*mesh) {
                    self.meshes.lists[GEOMETRY].push(*mesh);
                }
            }
        }
    }
}

fn sorted(mut v: Vec<usize>) -> Vec<usize> {
    v.sort_unstable();
    v.dedup();
    v
}

pub(crate) fn changes(e: &SceneEdit, before: &Scene) -> EditChanges {
    let mut w = Walk { before, nodes: Track::new(before.nodes.len(), 3), meshes: Track::new(before.meshes.len(), 1), faces: HashMap::new(), materials: Vec::new(), textures: Vec::new(), scene_props: Vec::new() };
    w.leaf(e);
    let added_nodes = w.nodes.added.clone();
    let not_added = |v: &[usize]| sorted(v.iter().copied().filter(|i| !added_nodes.contains(i)).collect());
    let mut face_maps: Vec<FaceMap> = w.faces.into_iter().map(|(mesh, (map, faces_after))| FaceMap { mesh, map, faces_after }).collect();
    face_maps.sort_by_key(|f| f.mesh);
    EditChanges {
        node_map: w.nodes.moved.then(|| w.nodes.cur.clone()),
        nodes_added: sorted(w.nodes.added.clone()),
        nodes_removed: sorted(w.nodes.removed.clone()),
        mesh_map: w.meshes.moved.then(|| w.meshes.cur.clone()),
        meshes_added: sorted(w.meshes.added.clone()),
        meshes_removed: sorted(w.meshes.removed.clone()),
        meshes_changed: sorted(w.meshes.lists[GEOMETRY].clone()),
        nodes_moved: not_added(&w.nodes.lists[MOVED]),
        nodes_relinked: not_added(&w.nodes.lists[RELINKED]),
        nodes_changed: not_added(&w.nodes.lists[CHANGED]),
        materials: sorted(w.materials),
        textures: sorted(w.textures),
        scene_props: {
            let mut s = w.scene_props;
            s.sort();
            s.dedup();
            s
        },
        face_maps,
    }
}
