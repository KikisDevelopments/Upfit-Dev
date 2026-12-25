//! Local axis (object pivot) edits, scene side.
//!
//! Moving a node's axes without moving its geometry re-expresses the node's mesh in the new
//! axes: every position goes through one affine matrix `D` (normals through its inverse
//! transpose, tangents through its linear part with the handedness flipped for a reflection).
//! Storing that as sparse per-vertex `SetAttr` steps would put the whole mesh in the journal
//! twice (about 200 KB for the sample car's bonnet). An [`AffineStep`] stores only:
//!
//! * the matrix and its inverse as f64 bits (computation runs in f64, rounded once to f32, so
//!   it is deterministic and the same on every machine);
//! * 64-bit content hashes of the position / normal / tangent streams before and after (a
//!   journal that diverged from the document is refused, as with every other step);
//! * the few vertex values for which running the inverse matrix does NOT give back the original
//!   bits (`fix_back`), so undo restores the document bit-for-bit. Running the forward matrix
//!   on the exact original always gives the recorded result, so the forward list is normally
//!   empty (`fix`); [`AffineStep::invert`] swaps the two.
//!
//! Applying checks the "before" hash, transforms, applies the fix list, and checks the "after"
//! hash; any mismatch leaves the mesh unchanged and reports an error.
//!
//! The whole axis edit is an ordinary `SceneEdit::Batch` (label `Local axis: ...`) of a rig
//! `SetTransform` for the node, one `SceneEdit::Mesh` with an [`AffineStep`] per compensated
//! mesh, `SetTransform`s for compensated children and, when the hinge rule rewrites it, a
//! property change; so undo, the project journal (`Op::Batch` of existing ops) and crash replay
//! need no new edit kinds. Builders: `upfit_mesh::axis`.

use glam::{DMat3, DMat4, DVec3, DVec4};
use serde::{Deserialize, Serialize};

use crate::edit::{EditError, SceneEdit};
use crate::edit_mesh::{Attr, Bytes, Ids, MeshEdit, MeshStep};
use crate::Mesh;

/// Label prefix of every axis edit (the app and the CLI use it to recognise one).
pub const LABEL_PREFIX: &str = "Local axis";

fn err<T>(s: impl Into<String>) -> Result<T, EditError> {
    Err(EditError(s.into()))
}

/// Values written after the matrix for vertices whose computed value is not the recorded one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttrFix {
    pub attr: Attr,
    pub verts: Ids,
    pub to: Bytes,
}

/// Re-express a mesh through an affine matrix (see the module docs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AffineStep {
    /// Vertex count (integrity check).
    pub n: u32,
    /// Column-major f64 matrix, 16 little-endian f64 (base64).
    pub matrix: Bytes,
    /// Its inverse (used by [`AffineStep::invert`]).
    pub inverse: Bytes,
    /// Content hash of positions / normals / tangents before and after.
    pub hash_from: u64,
    pub hash_to: u64,
    /// Corrections applied after the matrix in this direction (normally empty).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fix: Vec<AttrFix>,
    /// Corrections for the opposite direction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fix_back: Vec<AttrFix>,
}

fn mat_bytes(m: &DMat4) -> Bytes {
    Bytes(m.to_cols_array().iter().flat_map(|x| x.to_le_bytes()).collect())
}

fn mat_from(b: &Bytes) -> Option<DMat4> {
    if b.0.len() != 128 {
        return None;
    }
    let a: [f64; 16] = std::array::from_fn(|i| f64::from_le_bytes(b.0[i * 8..i * 8 + 8].try_into().unwrap()));
    Some(DMat4::from_cols_array(&a))
}

/// FNV-1a 64 of the position, normal and tangent streams (what an axis step changes).
pub fn geometry_hash(m: &Mesh) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |x: f32| {
        for b in x.to_bits().to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    m.positions.iter().flatten().for_each(|&x| eat(x));
    eat(f32::from_bits(0x4E4E_4E4E)); // stream separator
    m.normals.iter().flatten().flatten().for_each(|&x| eat(x));
    eat(f32::from_bits(0x5454_5454));
    m.tangents.iter().flatten().flatten().for_each(|&x| eat(x));
    h
}

/// Position / normal / tangent streams of a mesh.
#[derive(Clone)]
struct Streams {
    p: Vec<[f32; 3]>,
    n: Option<Vec<[f32; 3]>>,
    t: Option<Vec<[f32; 4]>>,
}

impl Streams {
    fn of(m: &Mesh) -> Streams {
        Streams { p: m.positions.clone(), n: m.normals.clone(), t: m.tangents.clone() }
    }
    fn put(self, m: &mut Mesh) {
        m.positions = self.p;
        m.normals = self.n;
        m.tangents = self.t;
    }
}

fn is_identity3(l: &DMat3) -> bool {
    *l == DMat3::IDENTITY
}

fn unit(v: DVec3) -> Option<DVec3> {
    let l = v.length();
    (l > 1e-300 && l.is_finite()).then(|| v / l)
}

/// Apply `d` to the streams (deterministic f64 arithmetic, one rounding to f32).
fn transform(s: &mut Streams, d: &DMat4) {
    for p in &mut s.p {
        let v = *d * DVec4::new(p[0] as f64, p[1] as f64, p[2] as f64, 1.0);
        *p = [v.x as f32, v.y as f32, v.z as f32];
    }
    let l = DMat3::from_mat4(*d);
    if is_identity3(&l) {
        return;
    }
    let nm = l.inverse().transpose();
    let flip = l.determinant() < 0.0;
    // a pure rotation / reflection keeps lengths: skip the renormalisation, so running the
    // inverse gives the original bits back far more often (smaller undo correction list)
    let ortho = (l.transpose() * l).abs_diff_eq(DMat3::IDENTITY, 1e-12);
    let norm = |v: DVec3| if ortho { Some(v) } else { unit(v) };
    if let Some(ns) = s.n.as_mut() {
        for n in ns.iter_mut() {
            let v = DVec3::new(n[0] as f64, n[1] as f64, n[2] as f64);
            if let Some(u) = norm(nm * v) {
                *n = [u.x as f32, u.y as f32, u.z as f32];
            }
        }
    }
    if let Some(ts) = s.t.as_mut() {
        for t in ts.iter_mut() {
            let v = DVec3::new(t[0] as f64, t[1] as f64, t[2] as f64);
            let w = if flip { -t[3] } else { t[3] };
            match norm(l * v) {
                Some(u) => *t = [u.x as f32, u.y as f32, u.z as f32, w],
                None => t[3] = w,
            }
        }
    }
}

fn bits3(a: &[f32; 3]) -> [u32; 3] {
    a.map(f32::to_bits)
}
fn bits4(a: &[f32; 4]) -> [u32; 4] {
    a.map(f32::to_bits)
}

/// Corrections that turn `got` into `want` (bitwise).
fn fixes(got: &Streams, want: &Streams) -> Vec<AttrFix> {
    let mut out = Vec::new();
    let mut add = |attr: Attr, ids: Vec<u32>, bytes: Vec<u8>| {
        if !ids.is_empty() {
            out.push(AttrFix { attr, verts: Ids(ids), to: Bytes(bytes) });
        }
    };
    let (mut ids, mut by) = (Vec::new(), Vec::new());
    for (i, (g, w)) in got.p.iter().zip(&want.p).enumerate() {
        if bits3(g) != bits3(w) {
            ids.push(i as u32);
            w.iter().for_each(|x| by.extend_from_slice(&x.to_le_bytes()));
        }
    }
    add(Attr::Position, ids, by);
    if let (Some(g), Some(w)) = (&got.n, &want.n) {
        let (mut ids, mut by) = (Vec::new(), Vec::new());
        for (i, (a, b)) in g.iter().zip(w).enumerate() {
            if bits3(a) != bits3(b) {
                ids.push(i as u32);
                b.iter().for_each(|x| by.extend_from_slice(&x.to_le_bytes()));
            }
        }
        add(Attr::Normal, ids, by);
    }
    if let (Some(g), Some(w)) = (&got.t, &want.t) {
        let (mut ids, mut by) = (Vec::new(), Vec::new());
        for (i, (a, b)) in g.iter().zip(w).enumerate() {
            if bits4(a) != bits4(b) {
                ids.push(i as u32);
                b.iter().for_each(|x| by.extend_from_slice(&x.to_le_bytes()));
            }
        }
        add(Attr::Tangent, ids, by);
    }
    out
}

fn f32_at(b: &[u8], i: usize) -> f32 {
    f32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]])
}

fn apply_fixes(s: &mut Streams, fx: &[AttrFix]) -> Result<(), EditError> {
    for f in fx {
        let st = f.attr.stride();
        if f.to.0.len() != f.verts.0.len() * st {
            return err("axis step: malformed correction list");
        }
        for (k, &v) in f.verts.0.iter().enumerate() {
            let v = v as usize;
            let b = &f.to.0[k * st..(k + 1) * st];
            match f.attr {
                Attr::Position if v < s.p.len() => s.p[v] = std::array::from_fn(|i| f32_at(b, i)),
                Attr::Normal if s.n.as_ref().is_some_and(|n| v < n.len()) => s.n.as_mut().unwrap()[v] = std::array::from_fn(|i| f32_at(b, i)),
                Attr::Tangent if s.t.as_ref().is_some_and(|t| v < t.len()) => s.t.as_mut().unwrap()[v] = std::array::from_fn(|i| f32_at(b, i)),
                _ => return err("axis step: correction for a missing stream or vertex"),
            }
        }
    }
    Ok(())
}

impl AffineStep {
    /// Build the step that re-expresses `m` through `d`, and the resulting mesh streams.
    pub fn build(m: &Mesh, d: DMat4) -> AffineStep {
        let inv = d.inverse();
        let before = Streams::of(m);
        let mut after = before.clone();
        transform(&mut after, &d);
        let mut back = after.clone();
        transform(&mut back, &inv);
        let fix_back = fixes(&back, &before);
        let mut mm = Mesh { positions: Vec::new(), ..Default::default() };
        after.put(&mut mm);
        AffineStep { n: m.positions.len() as u32, matrix: mat_bytes(&d), inverse: mat_bytes(&inv), hash_from: geometry_hash(m), hash_to: geometry_hash(&mm), fix: Vec::new(), fix_back }
    }

    /// The forward matrix.
    pub fn matrix(&self) -> Option<DMat4> {
        mat_from(&self.matrix)
    }

    pub fn invert(&self) -> AffineStep {
        AffineStep {
            n: self.n,
            matrix: self.inverse.clone(),
            inverse: self.matrix.clone(),
            hash_from: self.hash_to,
            hash_to: self.hash_from,
            fix: self.fix_back.clone(),
            fix_back: self.fix.clone(),
        }
    }

    /// True when applying changes nothing (identity matrix, no corrections).
    pub fn is_noop(&self) -> bool {
        self.hash_from == self.hash_to && self.fix.is_empty() && self.matrix().is_some_and(|m| m == DMat4::IDENTITY)
    }

    /// Payload bytes (journal size estimate).
    pub fn payload_bytes(&self) -> usize {
        256 + 16 + self.fix.iter().chain(&self.fix_back).map(|f| f.to.0.len() + f.verts.0.len() * 4).sum::<usize>()
    }

    /// Apply to a mesh; on error the mesh is unchanged.
    pub fn apply(&self, m: &mut Mesh) -> Result<(), EditError> {
        let Some(d) = self.matrix() else { return err("axis step: malformed matrix") };
        if m.positions.len() != self.n as usize {
            return err(format!("axis step: mesh has {} vertices, the step expects {}", m.positions.len(), self.n));
        }
        if geometry_hash(m) != self.hash_from {
            return err("axis step: mesh geometry differs from the recorded one");
        }
        let before = Streams::of(m);
        let mut s = before.clone();
        transform(&mut s, &d);
        apply_fixes(&mut s, &self.fix)?;
        s.put(m);
        if geometry_hash(m) != self.hash_to {
            before.put(m);
            return err("axis step: result differs from the recorded one");
        }
        Ok(())
    }
}

/// One-mesh edit carrying a single [`AffineStep`] (`None` when `d` changes nothing).
pub fn affine_mesh_edit(label: &str, mesh_index: usize, m: &Mesh, d: DMat4) -> Option<MeshEdit> {
    let st = AffineStep::build(m, d);
    if st.hash_from == st.hash_to && st.fix_back.is_empty() {
        return None;
    }
    Some(MeshEdit { label: label.to_string(), mesh: mesh_index, steps: vec![MeshStep::Affine(Box::new(st))] })
}

/// True when `e` is a local-axis edit (label prefix) - its mesh steps change how geometry is
/// stored, not where it is in the world.
pub fn is_axis_edit(e: &SceneEdit) -> bool {
    e.label().starts_with(LABEL_PREFIX)
}

/// True when every mesh change in `e` is an [`AffineStep`] (world-space shape unchanged).
pub fn only_affine_mesh_steps(e: &SceneEdit) -> bool {
    match e {
        SceneEdit::Mesh(m) => m.steps.iter().all(|s| matches!(s, MeshStep::Affine(_))),
        SceneEdit::Batch { edits, .. } => edits.iter().all(only_affine_mesh_steps),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{DQuat, DVec3};

    fn mesh() -> Mesh {
        let mut m = Mesh::default();
        let mut s = 12345u32;
        let mut r = || {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            (s >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        for _ in 0..500 {
            m.positions.push([r() * 2.0, r() + 1.3, r() * 0.7 - 2.1]);
        }
        m.normals = Some((0..500).map(|_| {
            let v = glam::Vec3::new(r(), r(), r()).normalize_or(glam::Vec3::Y);
            v.to_array()
        }).collect());
        m.tangents = Some((0..500).map(|k| {
            let v = glam::Vec3::new(r(), r(), r()).normalize_or(glam::Vec3::X);
            [v.x, v.y, v.z, if k % 3 == 0 { -1.0 } else { 1.0 }]
        }).collect());
        m.indices = vec![0, 1, 2];
        m.submeshes = vec![crate::SubMesh { material: 0, start: 0, count: 3 }];
        m
    }

    fn same(a: &Mesh, b: &Mesh) -> bool {
        geometry_hash(a) == geometry_hash(b)
    }

    #[test]
    fn round_trip_is_bit_exact() {
        for d in [
            DMat4::from_translation(DVec3::new(0.123, -0.37, 1.9)),
            DMat4::from_rotation_translation(DQuat::from_euler(glam::EulerRot::XYZ, 0.3, -1.1, 0.7), DVec3::new(0.5, 0.0, -0.2)),
            DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0)) * DMat4::from_translation(DVec3::new(0.2, 0.0, 0.0)),
        ] {
            let m0 = mesh();
            let mut m = m0.clone();
            let st = AffineStep::build(&m, d);
            st.apply(&mut m).unwrap();
            assert!(!same(&m, &m0));
            let after = m.clone();
            st.invert().apply(&mut m).unwrap();
            assert!(same(&m, &m0), "undo is bit-exact");
            st.apply(&mut m).unwrap();
            assert!(same(&m, &after), "redo is bit-exact");
            // a second apply is refused (hash) and changes nothing
            assert!(st.apply(&mut m).is_err());
            assert!(same(&m, &after));
            // serialisation round trip
            let j = serde_json::to_string(&MeshStep::Affine(Box::new(st.clone()))).unwrap();
            let back: MeshStep = serde_json::from_str(&j).unwrap();
            assert_eq!(back, MeshStep::Affine(Box::new(st)));
        }
    }

    #[test]
    fn translation_keeps_normals_and_world_positions() {
        let m0 = mesh();
        let mut m = m0.clone();
        let t = DVec3::new(-0.4, 0.25, 0.01);
        AffineStep::build(&m, DMat4::from_translation(t)).apply(&mut m).unwrap();
        assert_eq!(m.normals, m0.normals);
        assert_eq!(m.tangents, m0.tangents);
        for (a, b) in m.positions.iter().zip(&m0.positions) {
            for k in 0..3 {
                assert!(((a[k] as f64) - (b[k] as f64 + t[k])).abs() < 1e-6);
            }
        }
    }
}
