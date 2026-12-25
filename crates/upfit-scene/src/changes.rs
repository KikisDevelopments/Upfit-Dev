//! What an edit changed, for tools that keep per-node / per-mesh state:
//! the app's selection, visibility, render nodes and GPU meshes can be updated
//! incrementally from an [`EditChanges`] instead of re-flattening the whole scene.
//!
//! [`SceneEdit::changes`] walks the edit's leaves in application order and follows every index
//! shift (inserted / removed nodes and meshes), so all lists are in the numbering of the scene
//! AFTER the edit, except `nodes_removed` / `meshes_removed` (numbering BEFORE). Face maps tell
//! how triangle ids of an edited mesh moved (old face -> new face, `None` = removed), so a face
//! selection survives an operation that renumbers faces.

use std::collections::BTreeSet;

use crate::edit::SceneEdit;
use crate::edit_mesh::{MeshEdit, MeshStep};
use crate::Scene;

/// Old -> new triangle ids of one mesh.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FaceMap {
    /// Mesh index after the edit.
    pub mesh: usize,
    /// `map[old_face]` = new face id, `None` = the face was removed (or rebuilt).
    pub map: Vec<Option<u32>>,
    /// Face count after the edit.
    pub faces_after: usize,
}

impl FaceMap {
    /// A face set (old ids) in the new numbering; removed faces are dropped.
    pub fn remap(&self, faces: impl IntoIterator<Item = u32>) -> BTreeSet<u32> {
        faces.into_iter().filter_map(|f| self.map.get(f as usize).copied().flatten()).collect()
    }
    /// Faces that did not exist before (new ids).
    pub fn added(&self) -> BTreeSet<u32> {
        let kept: BTreeSet<u32> = self.map.iter().flatten().copied().collect();
        (0..self.faces_after as u32).filter(|f| !kept.contains(f)).collect()
    }
}

/// Everything an edit changed (module docs for the numbering).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditChanges {
    /// Old node index -> new (`None` = removed); `None` when no node index moved.
    pub node_map: Option<Vec<Option<usize>>>,
    /// Nodes created by the edit (after).
    pub nodes_added: Vec<usize>,
    /// Nodes deleted by the edit (before).
    pub nodes_removed: Vec<usize>,
    /// Old mesh index -> new; `None` when no mesh index moved.
    pub mesh_map: Option<Vec<Option<usize>>>,
    pub meshes_added: Vec<usize>,
    pub meshes_removed: Vec<usize>,
    /// Existing meshes whose geometry changed (after; re-upload).
    pub meshes_changed: Vec<usize>,
    /// Nodes whose local transform changed (their subtree moved in the world).
    pub nodes_moved: Vec<usize>,
    /// Nodes whose parent or child order changed.
    pub nodes_relinked: Vec<usize>,
    /// Nodes whose name, kind, LOD slot or properties changed.
    pub nodes_changed: Vec<usize>,
    /// Materials whose value or count changed.
    pub materials: Vec<usize>,
    /// Textures added or removed at the end of the list.
    pub textures: Vec<usize>,
    /// Document properties changed (keys).
    pub scene_props: Vec<String>,
    /// Face renumbering of edited meshes that existed before the edit.
    pub face_maps: Vec<FaceMap>,
}

impl EditChanges {
    /// True when nothing structural happened (no node / mesh added or removed): the app can
    /// patch its render state in place.
    pub fn is_incremental(&self) -> bool {
        self.node_map.is_none() && self.mesh_map.is_none()
    }
    /// Face map of mesh `mesh` (after numbering), when the edit renumbered its faces.
    pub fn face_map(&self, mesh: usize) -> Option<&FaceMap> {
        self.face_maps.iter().find(|f| f.mesh == mesh)
    }
}

impl SceneEdit {
    /// What this edit changes when applied to `before` (module docs).
    pub fn changes(&self, before: &Scene) -> EditChanges {
        crate::changes_impl::changes(self, before)
    }
}

impl MeshEdit {
    /// Old -> new face ids of this edit for a mesh that had `faces_before` triangles, and the
    /// face count after.
    pub fn face_map(&self, faces_before: usize) -> (Vec<Option<u32>>, usize) {
        let mut map: Vec<Option<u32>> = (0..faces_before as u32).map(Some).collect();
        let mut n = faces_before;
        for s in &self.steps {
            if let MeshStep::Faces { removed, inserted } = s {
                let step = crate::edit_mesh::splice_index_map(n, &removed.iter().map(|(a, t)| (*a, t.0.len())).collect::<Vec<_>>(), &inserted.iter().map(|(a, t)| (*a, t.0.len())).collect::<Vec<_>>());
                let Some((m, n_new)) = step else { return ((0..faces_before).map(|_| None).collect(), n) };
                for x in map.iter_mut() {
                    *x = x.and_then(|i| m[i as usize]);
                }
                n = n_new;
            }
        }
        (map, n)
    }
}
