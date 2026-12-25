//! Per-polygon material assignment: move a set of triangles of one mesh into the
//! sub-mesh of another material ("assign material to selected faces", ZModeler's #1 materials
//! workflow).
//!
//! A mesh's sub-meshes are contiguous index ranges (`SubMesh { start, count }`), so moving faces
//! between materials re-orders the index buffer. The edit is deterministic and compact (the face
//! set is stored as ranges, never the whole index buffer) and still has an exact pure inverse:
//!
//! * **Precondition:** the sub-meshes tile the index buffer in order (`start` of each = end of
//!   the previous, first at 0, last ends at `indices.len()`; every imported z3d/glTF mesh does).
//! * **Forward:** for every sub-mesh in order keep its faces that are not moved; the target
//!   sub-mesh (first one with `material`) gets the moved faces appended in ascending order; when
//!   the node has no such sub-mesh one is appended at the end. Sub-meshes left empty are dropped.
//! * **Inverse:** the non-moved faces appear in the new buffer in their old relative order, and
//!   the moved block sits at `moved_start`; walking old face ids 0..n and taking from the moved
//!   block for ids in the moved set (else from the non-moved stream) rebuilds the old buffer.
//!
//! The vertex buffer is never touched; exporters split per sub-mesh, so the export follows.

use crate::edit::{EditError, SceneEdit};
use crate::{Mesh, Scene, SubMesh};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// `SceneEdit::SetFaceMaterial` payload (also the journal op payload in `upfit-project`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaceMaterialEdit {
    pub mesh: usize,
    /// Moved faces (ids before the edit) as sorted, disjoint, inclusive ranges.
    pub faces: Vec<[u32; 2]>,
    /// Material the faces get.
    pub material: usize,
    /// Sub-meshes before / after as (material, start, count).
    pub from_submeshes: Vec<[u32; 3]>,
    pub to_submeshes: Vec<[u32; 3]>,
    /// First face id of the moved block after the edit.
    pub moved_start: u32,
    /// True for the inverse direction (restores `from_submeshes`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restore: bool,
}

fn fail<T>(s: impl Into<String>) -> Result<T, EditError> {
    Err(EditError(s.into()))
}

fn sub_tuples(v: &[SubMesh]) -> Vec<[u32; 3]> {
    v.iter().map(|s| [s.material as u32, s.start, s.count]).collect()
}

fn subs_from(v: &[[u32; 3]]) -> Vec<SubMesh> {
    v.iter().map(|t| SubMesh { material: t[0] as usize, start: t[1], count: t[2] }).collect()
}

/// Sorted face ids -> inclusive ranges.
pub fn to_ranges(faces: impl IntoIterator<Item = u32>) -> Vec<[u32; 2]> {
    let mut out: Vec<[u32; 2]> = Vec::new();
    for f in faces {
        match out.last_mut() {
            Some(r) if r[1] + 1 == f => r[1] = f,
            _ => out.push([f, f]),
        }
    }
    out
}

/// Inclusive ranges -> face ids.
pub fn from_ranges(r: &[[u32; 2]]) -> impl Iterator<Item = u32> + '_ {
    r.iter().flat_map(|r| r[0]..=r[1])
}

/// True when the sub-meshes tile the index buffer in order (the precondition of face edits).
pub fn is_contiguous(m: &Mesh) -> bool {
    let mut cursor = 0u32;
    for s in &m.submeshes {
        if s.start != cursor || s.count % 3 != 0 {
            return false;
        }
        cursor += s.count;
    }
    cursor as usize == m.indices.len()
}

/// Build the edit that gives `faces` of mesh `mesh` the material `material`.
/// Faces already in the target sub-mesh and out-of-range ids are ignored; returns `Ok(None)` when
/// nothing would change.
pub fn set_face_material(scene: &Scene, mesh: usize, faces: &BTreeSet<u32>, material: usize) -> Result<Option<FaceMaterialEdit>, EditError> {
    if material >= scene.materials.len() {
        return fail(format!("assign to faces: material {material} does not exist"));
    }
    let Some(m) = scene.meshes.get(mesh) else { return fail(format!("assign to faces: mesh {mesh} does not exist")) };
    if !is_contiguous(m) {
        return fail(format!("assign to faces: sub-meshes of mesh {mesh} ({}) do not tile its index buffer in order", m.name));
    }
    let n = (m.indices.len() / 3) as u32;
    let target = m.submeshes.iter().position(|s| s.material == material);
    let in_target = |f: u32| target.is_some_and(|t| {
        let s = &m.submeshes[t];
        f * 3 >= s.start && f * 3 < s.start + s.count
    });
    let moved: Vec<u32> = faces.iter().copied().filter(|&f| f < n && !in_target(f)).collect();
    if moved.is_empty() {
        return Ok(None);
    }
    let moved_set: BTreeSet<u32> = moved.iter().copied().collect();
    let mut to = Vec::new();
    let mut cursor = 0u32;
    let mut moved_start = 0u32;
    for (k, s) in m.submeshes.iter().enumerate() {
        let kept = (s.start / 3..(s.start + s.count) / 3).filter(|f| !moved_set.contains(f)).count() as u32;
        let mut count = kept;
        if Some(k) == target {
            moved_start = cursor + kept;
            count += moved.len() as u32;
        }
        if count > 0 {
            to.push([s.material as u32, cursor * 3, count * 3]);
        }
        cursor += count;
    }
    if target.is_none() {
        moved_start = cursor;
        to.push([material as u32, cursor * 3, moved.len() as u32 * 3]);
    }
    Ok(Some(FaceMaterialEdit {
        mesh,
        faces: to_ranges(moved),
        material,
        from_submeshes: sub_tuples(&m.submeshes),
        to_submeshes: to,
        moved_start,
        restore: false,
    }))
}

impl FaceMaterialEdit {
    pub fn invert(&self) -> FaceMaterialEdit {
        FaceMaterialEdit { restore: !self.restore, ..self.clone() }
    }

    pub fn moved_count(&self) -> u32 {
        self.faces.iter().map(|r| r[1] - r[0] + 1).sum()
    }

    /// Face ids of the moved faces after the forward edit (to keep them selected).
    pub fn moved_after(&self) -> std::ops::Range<u32> {
        self.moved_start..self.moved_start + self.moved_count()
    }

    pub fn label(&self) -> String {
        let n = self.moved_count();
        if self.restore {
            format!("Restore {n} faces")
        } else {
            format!("Assign material to {n} face{}", if n == 1 { "" } else { "s" })
        }
    }

    /// Materials whose usage changes.
    pub fn touched_materials(&self, out: &mut Vec<usize>) {
        out.push(self.material);
        out.extend(self.from_submeshes.iter().map(|s| s[0] as usize));
    }

    pub fn apply(&self, scene: &mut Scene) -> Result<(), EditError> {
        let mesh = self.mesh;
        let Some(m) = scene.meshes.get_mut(mesh) else { return fail(format!("face material: mesh {mesh} does not exist")) };
        let (expect, next) = if self.restore { (&self.to_submeshes, &self.from_submeshes) } else { (&self.from_submeshes, &self.to_submeshes) };
        if sub_tuples(&m.submeshes) != *expect || !is_contiguous(m) {
            return fail(format!("face material: sub-meshes of mesh {mesh} differ from the recorded layout"));
        }
        let n = m.indices.len() / 3;
        let moved: Vec<u32> = from_ranges(&self.faces).collect();
        if moved.last().is_some_and(|&f| f as usize >= n) || self.moved_start as usize + moved.len() > n {
            return fail(format!("face material: face ids out of range for mesh {mesh}"));
        }
        let tri = |ix: &[u32], f: u32| -> [u32; 3] { [ix[f as usize * 3], ix[f as usize * 3 + 1], ix[f as usize * 3 + 2]] };
        let mut out: Vec<u32> = Vec::with_capacity(m.indices.len());
        if !self.restore {
            let moved_set: BTreeSet<u32> = moved.iter().copied().collect();
            let from = subs_from(&self.from_submeshes);
            let target = from.iter().position(|s| s.material == self.material);
            for (k, s) in from.iter().enumerate() {
                for f in s.start / 3..(s.start + s.count) / 3 {
                    if !moved_set.contains(&f) {
                        out.extend(tri(&m.indices, f));
                    }
                }
                if Some(k) == target {
                    debug_assert_eq!(out.len() / 3, self.moved_start as usize);
                    for &f in &moved {
                        out.extend(tri(&m.indices, f));
                    }
                }
            }
            if target.is_none() {
                for &f in &moved {
                    out.extend(tri(&m.indices, f));
                }
            }
        } else {
            let block = self.moved_start..self.moved_start + moved.len() as u32;
            let mut rest = (0..n as u32).filter(|f| !block.contains(f));
            let mut mv = block.clone();
            let mut next_moved = moved.iter().peekable();
            for p in 0..n as u32 {
                let f = if next_moved.peek() == Some(&&p) {
                    next_moved.next();
                    mv.next()
                } else {
                    rest.next()
                };
                let Some(f) = f else { return fail(format!("face material: inconsistent restore of mesh {mesh}")) };
                out.extend(tri(&m.indices, f));
            }
        }
        if out.len() != m.indices.len() {
            return fail(format!("face material: rebuilt index buffer of mesh {mesh} has the wrong length"));
        }
        m.indices = out;
        m.submeshes = subs_from(next);
        Ok(())
    }
}

/// Does `e` change face layout (index order / sub-mesh ranges)? Face selections must be remapped
/// or cleared afterwards and the viewport re-flattened.
pub fn changes_faces(e: &SceneEdit) -> bool {
    match e {
        SceneEdit::SetFaceMaterial(_) => true,
        SceneEdit::Batch { edits, .. } => edits.iter().any(changes_faces),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::History;
    use crate::{Material, Node, NodeKind};

    fn scene() -> Scene {
        let mut s = Scene::default();
        for n in ["a", "b", "c"] {
            s.materials.push(Material::named(n));
        }
        // 6 triangles: 0..3 material a, 3..6 material b; vertex index = 10*face + corner
        let indices: Vec<u32> = (0..6u32).flat_map(|f| [10 * f, 10 * f + 1, 10 * f + 2]).collect();
        s.meshes.push(Mesh {
            positions: vec![[0.0; 3]; 60],
            indices,
            submeshes: vec![SubMesh { material: 0, start: 0, count: 9 }, SubMesh { material: 1, start: 9, count: 9 }],
            ..Default::default()
        });
        let mut n = Node::new("n", NodeKind::Mesh);
        n.mesh = Some(0);
        s.add_node(n, None);
        s
    }

    fn faces_of(s: &Scene) -> Vec<u32> {
        s.meshes[0].indices.chunks(3).map(|t| t[0] / 10).collect()
    }

    #[test]
    fn move_into_existing_and_new_submesh_with_undo() {
        let mut s = scene();
        let orig = s.meshes[0].clone();
        let mut h = History::new();
        // faces 1 (a) and 4 (b) -> b: face 4 is already in b and is ignored
        let e = set_face_material(&s, 0, &BTreeSet::from([1, 4]), 1).unwrap().unwrap();
        assert_eq!(e.faces, vec![[1, 1]]);
        h.apply(&mut s, SceneEdit::SetFaceMaterial(Box::new(e.clone()))).unwrap();
        assert_eq!(faces_of(&s), vec![0, 2, 3, 4, 5, 1]);
        assert_eq!(s.meshes[0].submeshes, vec![SubMesh { material: 0, start: 0, count: 6 }, SubMesh { material: 1, start: 6, count: 12 }]);
        assert_eq!(e.moved_after(), 5..6);
        // all of a's remaining faces -> c (new sub-mesh appended, a's sub-mesh dropped)
        let e2 = set_face_material(&s, 0, &BTreeSet::from([0, 1]), 2).unwrap().unwrap();
        h.apply(&mut s, SceneEdit::SetFaceMaterial(Box::new(e2))).unwrap();
        assert_eq!(faces_of(&s), vec![3, 4, 5, 1, 0, 2]);
        assert_eq!(s.meshes[0].submeshes, vec![SubMesh { material: 1, start: 0, count: 12 }, SubMesh { material: 2, start: 12, count: 6 }]);
        h.undo(&mut s).unwrap();
        assert_eq!(faces_of(&s), vec![0, 2, 3, 4, 5, 1]);
        h.undo(&mut s).unwrap();
        assert_eq!(s.meshes[0].indices, orig.indices);
        assert_eq!(s.meshes[0].submeshes, orig.submeshes);
        h.redo(&mut s).unwrap();
        h.redo(&mut s).unwrap();
        assert_eq!(faces_of(&s), vec![3, 4, 5, 1, 0, 2]);
        // a stale edit (recorded against another layout) is refused without changing the mesh
        let before = s.meshes[0].clone();
        let stale = SceneEdit::SetFaceMaterial(Box::new(e));
        assert!(stale.apply(&mut s).is_err());
        assert_eq!(s.meshes[0].indices, before.indices);
        // nothing to do
        assert!(set_face_material(&s, 0, &BTreeSet::from([0]), 1).unwrap().is_none());
        assert!(set_face_material(&s, 0, &BTreeSet::from([0]), 9).is_err());
    }

    #[test]
    fn exhaustive_small_round_trips() {
        // every subset of 6 faces to every material: forward + inverse restores the mesh exactly
        for mat in 0..3 {
            for bits in 0u32..64 {
                let mut s = scene();
                let orig = s.meshes[0].clone();
                let set: BTreeSet<u32> = (0..6).filter(|f| bits & (1 << f) != 0).collect();
                let Some(e) = set_face_material(&s, 0, &set, mat).unwrap() else { continue };
                let ed = SceneEdit::SetFaceMaterial(Box::new(e.clone()));
                ed.apply(&mut s).unwrap();
                // moved faces carry the new material
                for f in e.moved_after() {
                    let sm = s.meshes[0].submeshes.iter().find(|x| f * 3 >= x.start && f * 3 < x.start + x.count).unwrap();
                    assert_eq!(sm.material, mat);
                }
                assert!(is_contiguous(&s.meshes[0]));
                ed.invert().apply(&mut s).unwrap();
                assert_eq!(s.meshes[0].indices, orig.indices, "mat {mat} bits {bits:06b}");
                assert_eq!(s.meshes[0].submeshes, orig.submeshes);
            }
        }
    }

    #[test]
    fn ranges_and_serde() {
        assert_eq!(to_ranges([1, 2, 3, 7, 9, 10]), vec![[1, 3], [7, 7], [9, 10]]);
        let s = scene();
        let e = set_face_material(&s, 0, &BTreeSet::from([0, 1, 2]), 2).unwrap().unwrap();
        let j = serde_json::to_string(&e).unwrap();
        assert!(!j.contains("restore"));
        let back: FaceMaterialEdit = serde_json::from_str(&j).unwrap();
        assert_eq!(back, e);
    }
}
