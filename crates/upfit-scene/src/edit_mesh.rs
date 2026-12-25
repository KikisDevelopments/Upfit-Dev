//! Reversible geometry edits of one mesh (mesh editing).
//!
//! A [`MeshEdit`] is an ordered list of [`MeshStep`]s against ONE mesh of the scene. Each step
//! carries the old and the new data of only what it changes (vertex runs removed / inserted,
//! sparse attribute changes, face runs, sub-mesh table), so:
//!
//! * [`MeshEdit::invert`] is pure (steps reversed, each step swapped) and undo is exact: every
//!   attribute of every vertex comes back bit-for-bit (floats are compared and stored as bits);
//! * the journal line is small: moving 200 vertices of a 60,000-vertex body stores 200 positions
//!   (and their recomputed normals / tangents), never the whole mesh;
//! * applying checks that the recorded "before" data equals the scene (a journal that diverged
//!   from the document is refused instead of silently corrupting it); on error the scene is
//!   unchanged.
//!
//! Step semantics (all positions are in the numbering current at that step):
//! * [`MeshStep::Vertices`]: remove runs (`removed`, old numbering) and insert runs (`inserted`,
//!   new numbering). Every triangle index is renumbered; a triangle that still uses a removed
//!   vertex makes the step fail, so face changes that drop those references come first.
//! * [`MeshStep::Faces`]: same for whole triangles (indices unchanged otherwise).
//! * [`MeshStep::SetAttr`] / [`MeshStep::SetFaces`]: sparse changes.
//! * [`MeshStep::Submeshes`]: replace the sub-mesh table.
//!
//! After the last step the mesh must be consistent (every index in range, sub-meshes tiling the
//! index buffer in order); otherwise the whole edit is rolled back.
//!
//! Serialised form (journal): vertex blocks, attribute values and triangle lists are base64 of
//! the little-endian bytes; vertex / face id lists are range strings (`"0-41,57"`).

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::edit::EditError;
use crate::{Mesh, Scene, SubMesh};

fn err<T>(s: impl Into<String>) -> Result<T, EditError> {
    Err(EditError(s.into()))
}

/// A per-vertex attribute stream of a [`Mesh`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Attr {
    Position,
    Normal,
    Tangent,
    Uv(u8),
    Color(u8),
}

impl Attr {
    /// Bytes per vertex.
    pub fn stride(self) -> usize {
        match self {
            Attr::Position | Attr::Normal => 12,
            Attr::Tangent => 16,
            Attr::Uv(_) => 8,
            Attr::Color(_) => 4,
        }
    }
}

/// Raw little-endian bytes of `stride` per vertex for `verts` of attribute `attr`; None when the
/// mesh lacks the stream or a vertex is out of range.
pub fn read_attr(m: &Mesh, attr: Attr, verts: &[u32]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(verts.len() * attr.stride());
    for &v in verts {
        let v = v as usize;
        match attr {
            Attr::Position => m.positions.get(v)?.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
            Attr::Normal => m.normals.as_ref()?.get(v)?.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
            Attr::Tangent => m.tangents.as_ref()?.get(v)?.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
            Attr::Uv(k) => m.uvs.get(k as usize)?.get(v)?.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
            Attr::Color(k) => out.extend_from_slice(m.colors.get(k as usize)?.get(v)?),
        }
    }
    Some(out)
}

fn f32s<const N: usize>(b: &[u8]) -> [f32; N] {
    std::array::from_fn(|i| f32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]))
}

/// Write bytes produced by [`read_attr`] layout. Caller checked ranges.
fn write_attr(m: &mut Mesh, attr: Attr, verts: &[u32], data: &[u8]) {
    let s = attr.stride();
    for (k, &v) in verts.iter().enumerate() {
        let b = &data[k * s..(k + 1) * s];
        let v = v as usize;
        match attr {
            Attr::Position => m.positions[v] = f32s(b),
            Attr::Normal => m.normals.as_mut().unwrap()[v] = f32s(b),
            Attr::Tangent => m.tangents.as_mut().unwrap()[v] = f32s(b),
            Attr::Uv(i) => m.uvs[i as usize][v] = f32s(b),
            Attr::Color(i) => m.colors[i as usize][v] = [b[0], b[1], b[2], b[3]],
        }
    }
}

/// Every attribute stream the mesh carries, in a fixed order.
pub fn attrs_of(m: &Mesh) -> Vec<Attr> {
    let mut a = vec![Attr::Position];
    if m.normals.is_some() {
        a.push(Attr::Normal);
    }
    if m.tangents.is_some() {
        a.push(Attr::Tangent);
    }
    a.extend((0..m.uvs.len()).map(|k| Attr::Uv(k as u8)));
    a.extend((0..m.colors.len()).map(|k| Attr::Color(k as u8)));
    a
}

/// Complete vertex records of a run (struct of arrays, in the mesh's attribute layout).
#[derive(Debug, Clone, Default)]
pub struct VertexBlock {
    pub positions: Vec<[f32; 3]>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub tangents: Option<Vec<[f32; 4]>>,
    pub uvs: Vec<Vec<[f32; 2]>>,
    pub colors: Vec<Vec<[u8; 4]>>,
}

impl PartialEq for VertexBlock {
    /// Bitwise (NaN-safe, -0 != +0).
    fn eq(&self, o: &Self) -> bool {
        self.to_bytes() == o.to_bytes() && self.layout() == o.layout()
    }
}

impl VertexBlock {
    pub fn len(&self) -> usize {
        self.positions.len()
    }
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }
    /// Vertices `range` of `m`.
    pub fn from_mesh(m: &Mesh, range: std::ops::Range<usize>) -> VertexBlock {
        VertexBlock {
            positions: m.positions[range.clone()].to_vec(),
            normals: m.normals.as_ref().map(|n| n[range.clone()].to_vec()),
            tangents: m.tangents.as_ref().map(|n| n[range.clone()].to_vec()),
            uvs: m.uvs.iter().map(|u| u[range.clone()].to_vec()).collect(),
            colors: m.colors.iter().map(|c| c[range.clone()].to_vec()).collect(),
        }
    }
    /// Vertices `ids` of `m` (any order).
    pub fn gather(m: &Mesh, ids: &[u32]) -> VertexBlock {
        let g2 = |v: &Vec<[f32; 2]>| ids.iter().map(|&i| v[i as usize]).collect::<Vec<_>>();
        VertexBlock {
            positions: ids.iter().map(|&i| m.positions[i as usize]).collect(),
            normals: m.normals.as_ref().map(|n| ids.iter().map(|&i| n[i as usize]).collect()),
            tangents: m.tangents.as_ref().map(|n| ids.iter().map(|&i| n[i as usize]).collect()),
            uvs: m.uvs.iter().map(g2).collect(),
            colors: m.colors.iter().map(|c| ids.iter().map(|&i| c[i as usize]).collect()).collect(),
        }
    }
    /// Append vertex `v` of `m`.
    pub fn push_from(&mut self, m: &Mesh, v: usize) {
        self.positions.push(m.positions[v]);
        if let (Some(d), Some(s)) = (self.normals.as_mut(), m.normals.as_ref()) {
            d.push(s[v]);
        }
        if let (Some(d), Some(s)) = (self.tangents.as_mut(), m.tangents.as_ref()) {
            d.push(s[v]);
        }
        for (d, s) in self.uvs.iter_mut().zip(&m.uvs) {
            d.push(s[v]);
        }
        for (d, s) in self.colors.iter_mut().zip(&m.colors) {
            d.push(s[v]);
        }
    }
    /// Empty block with the layout of `m`.
    pub fn empty_like(m: &Mesh) -> VertexBlock {
        VertexBlock {
            positions: Vec::new(),
            normals: m.normals.as_ref().map(|_| Vec::new()),
            tangents: m.tangents.as_ref().map(|_| Vec::new()),
            uvs: vec![Vec::new(); m.uvs.len()],
            colors: vec![Vec::new(); m.colors.len()],
        }
    }
    /// `(has normals, has tangents, uv sets, colour sets)`.
    pub fn layout(&self) -> (bool, bool, usize, usize) {
        (self.normals.is_some(), self.tangents.is_some(), self.uvs.len(), self.colors.len())
    }
    fn layout_ok(&self) -> bool {
        let n = self.len();
        self.normals.as_ref().is_none_or(|v| v.len() == n)
            && self.tangents.as_ref().is_none_or(|v| v.len() == n)
            && self.uvs.iter().all(|v| v.len() == n)
            && self.colors.iter().all(|v| v.len() == n)
    }
    fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        self.positions.iter().flatten().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
        self.normals.iter().flatten().flatten().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
        self.tangents.iter().flatten().flatten().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
        self.uvs.iter().flatten().flatten().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
        self.colors.iter().flatten().flatten().for_each(|x| b.push(*x));
        b
    }
    fn from_bytes(n: usize, layout: (bool, bool, usize, usize), b: &[u8]) -> Option<VertexBlock> {
        let need = n * (12 + if layout.0 { 12 } else { 0 } + if layout.1 { 16 } else { 0 } + layout.2 * 8 + layout.3 * 4);
        if b.len() != need {
            return None;
        }
        let mut at = 0usize;
        let mut take = |len: usize| {
            let s = &b[at..at + len];
            at += len;
            s
        };
        let positions = take(n * 12).chunks_exact(12).map(f32s::<3>).collect();
        let normals = layout.0.then(|| take(n * 12).chunks_exact(12).map(f32s::<3>).collect());
        let tangents = layout.1.then(|| take(n * 16).chunks_exact(16).map(f32s::<4>).collect());
        let uvs = (0..layout.2).map(|_| take(n * 8).chunks_exact(8).map(f32s::<2>).collect()).collect();
        let colors = (0..layout.3).map(|_| take(n * 4).chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect()).collect();
        Some(VertexBlock { positions, normals, tangents, uvs, colors })
    }
}

#[derive(Serialize, Deserialize)]
struct VertexBlockDoc {
    n: usize,
    /// `[normals, tangents, uv sets, colour sets]`
    layout: [usize; 4],
    data: String,
}

impl Serialize for VertexBlock {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let l = self.layout();
        VertexBlockDoc { n: self.len(), layout: [l.0 as usize, l.1 as usize, l.2, l.3], data: b64_encode(&self.to_bytes()) }.serialize(s)
    }
}

impl<'de> Deserialize<'de> for VertexBlock {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let doc = VertexBlockDoc::deserialize(d)?;
        let bytes = b64_decode(&doc.data).ok_or_else(|| serde::de::Error::custom("vertex block: bad base64"))?;
        let l = doc.layout;
        VertexBlock::from_bytes(doc.n, (l[0] != 0, l[1] != 0, l[2], l[3]), &bytes).ok_or_else(|| serde::de::Error::custom("vertex block: size does not match layout"))
    }
}

/// Triangle list, serialised as base64 of little-endian u32s.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tris(pub Vec<[u32; 3]>);

impl Serialize for Tris {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut b = Vec::with_capacity(self.0.len() * 12);
        self.0.iter().flatten().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
        b64_encode(&b).serialize(s)
    }
}

impl<'de> Deserialize<'de> for Tris {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let t = String::deserialize(d)?;
        let b = b64_decode(&t).filter(|b| b.len() % 12 == 0).ok_or_else(|| serde::de::Error::custom("triangles: bad base64"))?;
        Ok(Tris(b.chunks_exact(12).map(|c| std::array::from_fn(|i| u32::from_le_bytes([c[i * 4], c[i * 4 + 1], c[i * 4 + 2], c[i * 4 + 3]]))).collect()))
    }
}

/// Raw bytes, serialised as base64.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bytes(pub Vec<u8>);

impl Serialize for Bytes {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        b64_encode(&self.0).serialize(s)
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let t = String::deserialize(d)?;
        b64_decode(&t).map(Bytes).ok_or_else(|| serde::de::Error::custom("bad base64"))
    }
}

/// Sorted id list, serialised as ranges (`"0-41,57"`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ids(pub Vec<u32>);

impl Serialize for Ids {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        crate::vcol::encode_verts(&self.0).serialize(s)
    }
}

impl<'de> Deserialize<'de> for Ids {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let t = String::deserialize(d)?;
        crate::vcol::decode_verts(&t).map(Ids).ok_or_else(|| serde::de::Error::custom("bad id list"))
    }
}

/// One step of a [`MeshEdit`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum MeshStep {
    /// Remove vertex runs `(start in the old numbering, records)` and insert runs `(start in the
    /// new numbering, records)`; triangle indices are renumbered.
    Vertices { removed: Vec<(u32, VertexBlock)>, inserted: Vec<(u32, VertexBlock)> },
    /// Remove / insert triangle runs (same position rules as `Vertices`).
    Faces { removed: Vec<(u32, Tris)>, inserted: Vec<(u32, Tris)> },
    /// Sparse change of one attribute stream (`verts` ascending).
    SetAttr { attr: Attr, verts: Ids, from: Bytes, to: Bytes },
    /// Sparse change of whole triangles (`faces` ascending).
    SetFaces { faces: Ids, from: Tris, to: Tris },
    /// Replace the sub-mesh table.
    Submeshes { from: Vec<SubMesh>, to: Vec<SubMesh> },
    /// Re-express positions / normals / tangents through an affine matrix (local axis edits;
    /// see [`crate::edit_axis`]).
    Affine(Box<crate::edit_axis::AffineStep>),
    /// Remove UV channel `at` (its recorded values, `removed`) and / or insert a channel at `at`
    /// (`inserted`); channels after `at` shift (UV editor channel add / remove).
    /// Values are little-endian f32 pairs, one per vertex.
    UvSet { at: u8, removed: Option<Bytes>, inserted: Option<Bytes> },
}

fn uv_bytes(v: &[[f32; 2]]) -> Vec<u8> {
    let mut b = Vec::with_capacity(v.len() * 8);
    v.iter().flatten().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
    b
}

impl MeshStep {
    /// Step adding channel `at` with `values` (one per vertex).
    pub fn insert_uv_set(at: u8, values: &[[f32; 2]]) -> MeshStep {
        MeshStep::UvSet { at, removed: None, inserted: Some(Bytes(uv_bytes(values))) }
    }
    /// Step removing channel `at` of `m`.
    pub fn remove_uv_set(m: &Mesh, at: u8) -> Option<MeshStep> {
        Some(MeshStep::UvSet { at, removed: Some(Bytes(uv_bytes(m.uvs.get(at as usize)?))), inserted: None })
    }
    pub fn invert(&self) -> MeshStep {
        match self {
            MeshStep::Vertices { removed, inserted } => MeshStep::Vertices { removed: inserted.clone(), inserted: removed.clone() },
            MeshStep::Faces { removed, inserted } => MeshStep::Faces { removed: inserted.clone(), inserted: removed.clone() },
            MeshStep::SetAttr { attr, verts, from, to } => MeshStep::SetAttr { attr: *attr, verts: verts.clone(), from: to.clone(), to: from.clone() },
            MeshStep::SetFaces { faces, from, to } => MeshStep::SetFaces { faces: faces.clone(), from: to.clone(), to: from.clone() },
            MeshStep::Submeshes { from, to } => MeshStep::Submeshes { from: to.clone(), to: from.clone() },
            MeshStep::Affine(a) => MeshStep::Affine(Box::new(a.invert())),
            MeshStep::UvSet { at, removed, inserted } => MeshStep::UvSet { at: *at, removed: inserted.clone(), inserted: removed.clone() },
        }
    }

    fn apply(&self, m: &mut Mesh) -> Result<(), EditError> {
        match self {
            MeshStep::Vertices { removed, inserted } => apply_vertices(m, removed, inserted),
            MeshStep::Faces { removed, inserted } => apply_faces(m, removed, inserted),
            MeshStep::SetAttr { attr, verts, from, to } => {
                let n = verts.0.len() * attr.stride();
                if from.0.len() != n || to.0.len() != n || !ascending(&verts.0) {
                    return err(format!("set {attr:?}: malformed step"));
                }
                match read_attr(m, *attr, &verts.0) {
                    Some(cur) if cur == from.0 => {}
                    Some(_) => return err(format!("set {attr:?}: current values differ from the recorded ones")),
                    None => return err(format!("set {attr:?}: stream missing or vertex out of range")),
                }
                write_attr(m, *attr, &verts.0, &to.0);
                Ok(())
            }
            MeshStep::SetFaces { faces, from, to } => {
                let nf = m.indices.len() / 3;
                if from.0.len() != faces.0.len() || to.0.len() != faces.0.len() || !ascending(&faces.0) || faces.0.last().is_some_and(|&f| f as usize >= nf) {
                    return err("set faces: malformed step or face out of range");
                }
                for (k, &f) in faces.0.iter().enumerate() {
                    let f = f as usize * 3;
                    if m.indices[f..f + 3] != from.0[k] {
                        return err(format!("set faces: face {} differs from the recorded one", f / 3));
                    }
                }
                for (k, &f) in faces.0.iter().enumerate() {
                    let f = f as usize * 3;
                    m.indices[f..f + 3].copy_from_slice(&to.0[k]);
                }
                Ok(())
            }
            MeshStep::Submeshes { from, to } => {
                if &m.submeshes != from {
                    return err("set sub-meshes: current table differs from the recorded one");
                }
                m.submeshes = to.clone();
                Ok(())
            }
            MeshStep::Affine(a) => a.apply(m),
            MeshStep::UvSet { at, removed, inserted } => {
                let at = *at as usize;
                let nv = m.positions.len();
                if let Some(r) = removed {
                    match m.uvs.get(at) {
                        Some(cur) if uv_bytes(cur) == r.0 => {}
                        Some(_) => return err(format!("remove UV channel {at}: current values differ from the recorded ones")),
                        None => return err(format!("remove UV channel {at}: no such channel")),
                    }
                }
                if let Some(i) = inserted {
                    let after = m.uvs.len() - removed.is_some() as usize;
                    if i.0.len() != nv * 8 || at > after {
                        return err(format!("insert UV channel {at}: malformed step"));
                    }
                }
                if removed.is_some() {
                    m.uvs.remove(at);
                }
                if let Some(i) = inserted {
                    m.uvs.insert(at, i.0.chunks_exact(8).map(f32s::<2>).collect());
                }
                Ok(())
            }
        }
    }

    /// Bytes of payload this step carries (journal size estimate).
    pub fn payload_bytes(&self) -> usize {
        match self {
            MeshStep::Vertices { removed, inserted } => removed.iter().chain(inserted).map(|(_, b)| b.to_bytes().len()).sum(),
            MeshStep::Faces { removed, inserted } => removed.iter().chain(inserted).map(|(_, t)| t.0.len() * 12).sum(),
            MeshStep::SetAttr { from, to, verts, .. } => from.0.len() + to.0.len() + verts.0.len() * 4,
            MeshStep::SetFaces { from, to, faces } => (from.0.len() + to.0.len()) * 12 + faces.0.len() * 4,
            MeshStep::Submeshes { from, to } => (from.len() + to.len()) * 24,
            MeshStep::Affine(a) => a.payload_bytes(),
            MeshStep::UvSet { removed, inserted, .. } => removed.iter().chain(inserted).map(|b| b.0.len()).sum(),
        }
    }
}

fn ascending(v: &[u32]) -> bool {
    v.windows(2).all(|w| w[0] < w[1])
}

/// Kept-element mask + new length for a splice; checks run order / bounds.
fn splice_plan(n_old: usize, removed: &[(u32, usize)], inserted: &[(u32, usize)]) -> Result<(Vec<bool>, usize), EditError> {
    let mut keep = vec![true; n_old];
    let mut last_end = 0usize;
    for &(at, len) in removed {
        let at = at as usize;
        if at < last_end || at + len > n_old {
            return err("splice: removed runs overlap, are unsorted or out of range");
        }
        keep[at..at + len].iter_mut().for_each(|k| *k = false);
        last_end = at + len;
    }
    let kept = keep.iter().filter(|&&k| k).count();
    let n_new = kept + inserted.iter().map(|r| r.1).sum::<usize>();
    let mut last_end = 0usize;
    for &(at, len) in inserted {
        let at = at as usize;
        if at < last_end || at + len > n_new {
            return err("splice: inserted runs overlap, are unsorted or out of range");
        }
        last_end = at + len;
    }
    Ok((keep, n_new))
}

/// Splice one stream: drop `!keep`, then insert runs at their new positions.
fn splice<T: Clone>(v: &[T], keep: &[bool], inserted: &[(u32, &[T])], n_new: usize) -> Vec<T> {
    let mut out = Vec::with_capacity(n_new);
    let mut kept = v.iter().zip(keep).filter(|(_, &k)| k).map(|(x, _)| x.clone());
    for (at, items) in inserted {
        while out.len() < *at as usize {
            out.push(kept.next().expect("checked by splice_plan"));
        }
        out.extend_from_slice(items);
    }
    out.extend(kept);
    out
}

/// Old -> new index map (`None` = removed) and the new length of a splice of `n_old` elements
/// (`removed` runs in the old numbering, `inserted` runs in the new one, as in
/// [`MeshStep::Faces`]); `None` when the runs are malformed.
pub fn splice_index_map(n_old: usize, removed: &[(u32, usize)], inserted: &[(u32, usize)]) -> Option<(Vec<Option<u32>>, usize)> {
    let (keep, n_new) = splice_plan(n_old, removed, inserted).ok()?;
    let map = splice_map(&keep, inserted, n_new);
    Some((map.into_iter().map(|x| (x != u32::MAX).then_some(x)).collect(), n_new))
}

/// Old index -> new index (u32::MAX = removed) for a splice.
fn splice_map(keep: &[bool], inserted: &[(u32, usize)], n_new: usize) -> Vec<u32> {
    let mut map = vec![u32::MAX; keep.len()];
    let mut ins = inserted.iter().peekable();
    let mut pos = 0usize;
    for (old, &k) in keep.iter().enumerate() {
        if !k {
            continue;
        }
        while let Some(&&(at, len)) = ins.peek() {
            if at as usize == pos {
                pos += len;
                ins.next();
            } else {
                break;
            }
        }
        map[old] = pos as u32;
        pos += 1;
    }
    debug_assert!(pos <= n_new);
    map
}

fn bits3(v: &[[f32; 3]]) -> impl Iterator<Item = u32> + '_ {
    v.iter().flatten().map(|x| x.to_bits())
}

fn block_matches(m: &Mesh, at: usize, b: &VertexBlock) -> bool {
    let r = at..at + b.len();
    if r.end > m.positions.len() || b.layout() != (m.normals.is_some(), m.tangents.is_some(), m.uvs.len(), m.colors.len()) {
        return false;
    }
    VertexBlock::from_mesh(m, r) == *b
        && bits3(&m.positions[at..at + b.len()]).eq(bits3(&b.positions))
}

fn apply_vertices(m: &mut Mesh, removed: &[(u32, VertexBlock)], inserted: &[(u32, VertexBlock)]) -> Result<(), EditError> {
    let layout = (m.normals.is_some(), m.tangents.is_some(), m.uvs.len(), m.colors.len());
    for (at, b) in removed {
        if !b.layout_ok() || !block_matches(m, *at as usize, b) {
            return err(format!("remove vertices at {at}: recorded vertices differ from the mesh"));
        }
    }
    if inserted.iter().any(|(_, b)| !b.layout_ok() || b.layout() != layout) {
        return err("insert vertices: attribute layout differs from the mesh");
    }
    let n_old = m.positions.len();
    let rl: Vec<(u32, usize)> = removed.iter().map(|(a, b)| (*a, b.len())).collect();
    let il: Vec<(u32, usize)> = inserted.iter().map(|(a, b)| (*a, b.len())).collect();
    let (keep, n_new) = splice_plan(n_old, &rl, &il)?;
    let map = splice_map(&keep, &il, n_new);
    if m.indices.iter().any(|&i| map.get(i as usize).is_none_or(|&x| x == u32::MAX)) {
        return err("remove vertices: a triangle still uses a removed vertex");
    }
    m.positions = splice(&m.positions, &keep, &inserted.iter().map(|(a, b)| (*a, &b.positions[..])).collect::<Vec<_>>(), n_new);
    if let Some(n) = m.normals.as_mut() {
        *n = splice(n, &keep, &inserted.iter().map(|(a, b)| (*a, &b.normals.as_ref().unwrap()[..])).collect::<Vec<_>>(), n_new);
    }
    if let Some(t) = m.tangents.as_mut() {
        *t = splice(t, &keep, &inserted.iter().map(|(a, b)| (*a, &b.tangents.as_ref().unwrap()[..])).collect::<Vec<_>>(), n_new);
    }
    for (k, u) in m.uvs.iter_mut().enumerate() {
        *u = splice(u, &keep, &inserted.iter().map(|(a, b)| (*a, &b.uvs[k][..])).collect::<Vec<_>>(), n_new);
    }
    for (k, c) in m.colors.iter_mut().enumerate() {
        *c = splice(c, &keep, &inserted.iter().map(|(a, b)| (*a, &b.colors[k][..])).collect::<Vec<_>>(), n_new);
    }
    for i in m.indices.iter_mut() {
        *i = map[*i as usize];
    }
    Ok(())
}

fn apply_faces(m: &mut Mesh, removed: &[(u32, Tris)], inserted: &[(u32, Tris)]) -> Result<(), EditError> {
    let tris: Vec<[u32; 3]> = m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    for (at, t) in removed {
        let a = *at as usize;
        if a + t.0.len() > tris.len() || tris[a..a + t.0.len()] != t.0[..] {
            return err(format!("remove faces at {at}: recorded triangles differ from the mesh"));
        }
    }
    let rl: Vec<(u32, usize)> = removed.iter().map(|(a, t)| (*a, t.0.len())).collect();
    let il: Vec<(u32, usize)> = inserted.iter().map(|(a, t)| (*a, t.0.len())).collect();
    let (keep, n_new) = splice_plan(tris.len(), &rl, &il)?;
    let out = splice(&tris, &keep, &inserted.iter().map(|(a, t)| (*a, &t.0[..])).collect::<Vec<_>>(), n_new);
    m.indices = out.into_iter().flatten().collect();
    Ok(())
}

/// A reversible geometry edit of mesh `mesh` (see the module docs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshEdit {
    pub label: String,
    pub mesh: usize,
    pub steps: Vec<MeshStep>,
}

impl MeshEdit {
    pub fn invert(&self) -> MeshEdit {
        MeshEdit { label: self.label.clone(), mesh: self.mesh, steps: self.steps.iter().rev().map(MeshStep::invert).collect() }
    }

    pub fn label(&self) -> String {
        self.label.clone()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Bytes of geometry payload carried (before base64), for journal-size reports.
    pub fn payload_bytes(&self) -> usize {
        self.steps.iter().map(MeshStep::payload_bytes).sum()
    }

    /// True when the edit only changes vertex attributes in place (a transform): the vertex and
    /// triangle counts, the index buffer and the sub-mesh table are unchanged.
    pub fn is_attribute_only(&self) -> bool {
        self.steps.iter().all(|s| matches!(s, MeshStep::SetAttr { .. }))
    }

    /// Apply; on error the scene is unchanged.
    pub fn apply(&self, scene: &mut Scene) -> Result<(), EditError> {
        let Some(m) = scene.meshes.get_mut(self.mesh) else { return err(format!("{}: mesh {} does not exist", self.label, self.mesh)) };
        for (k, s) in self.steps.iter().enumerate() {
            if let Err(e) = s.apply(m) {
                for d in self.steps[..k].iter().rev() {
                    d.invert().apply(m).expect("rollback of a just-applied mesh step");
                }
                return err(format!("{} (mesh {}): {}", self.label, self.mesh, e.0));
            }
        }
        if let Err(e) = check_mesh(m) {
            for d in self.steps.iter().rev() {
                d.invert().apply(m).expect("rollback of a just-applied mesh step");
            }
            return err(format!("{} (mesh {}): {}", self.label, self.mesh, e.0));
        }
        Ok(())
    }

    /// `self` followed by `next` as one edit, when both only change vertex attributes of the same
    /// mesh in place (gizmo drags: one undo step per drag).
    pub fn merge_then(&self, next: &MeshEdit) -> Option<MeshEdit> {
        if self.mesh != next.mesh || !self.is_attribute_only() || !next.is_attribute_only() {
            return None;
        }
        // per attribute: vertex -> (from, to)
        let mut per: Vec<(Attr, std::collections::BTreeMap<u32, (Vec<u8>, Vec<u8>)>)> = Vec::new();
        for s in self.steps.iter().chain(&next.steps) {
            let MeshStep::SetAttr { attr, verts, from, to } = s else { unreachable!() };
            let st = attr.stride();
            let slot = match per.iter().position(|(a, _)| a == attr) {
                Some(p) => p,
                None => {
                    per.push((*attr, Default::default()));
                    per.len() - 1
                }
            };
            for (k, &v) in verts.0.iter().enumerate() {
                let f = from.0[k * st..(k + 1) * st].to_vec();
                let t = to.0[k * st..(k + 1) * st].to_vec();
                per[slot].1.entry(v).and_modify(|e| e.1 = t.clone()).or_insert((f, t));
            }
        }
        let steps = per
            .into_iter()
            .filter_map(|(attr, map)| {
                let map: Vec<_> = map.into_iter().filter(|(_, (f, t))| f != t).collect();
                if map.is_empty() {
                    return None;
                }
                let verts = Ids(map.iter().map(|(v, _)| *v).collect());
                let from = Bytes(map.iter().flat_map(|(_, (f, _))| f.clone()).collect());
                let to = Bytes(map.iter().flat_map(|(_, (_, t))| t.clone()).collect());
                Some(MeshStep::SetAttr { attr, verts, from, to })
            })
            .collect();
        Some(MeshEdit { label: self.label.clone(), mesh: self.mesh, steps })
    }
}

/// Consistency of a mesh after an edit: indices in range, sub-meshes tile the index buffer.
pub fn check_mesh(m: &Mesh) -> Result<(), EditError> {
    let n = m.positions.len();
    if m.normals.as_ref().is_some_and(|v| v.len() != n) || m.tangents.as_ref().is_some_and(|v| v.len() != n) || m.uvs.iter().any(|v| v.len() != n) || m.colors.iter().any(|v| v.len() != n) {
        return err("attribute streams have different lengths");
    }
    if m.indices.len() % 3 != 0 || m.indices.iter().any(|&i| i as usize >= n) {
        return err("index out of range");
    }
    if !crate::edit_faces::is_contiguous(m) {
        return err("sub-meshes do not tile the index buffer");
    }
    Ok(())
}

// ------------------------------------------------------------------ base64 --

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding.
pub fn b64_encode(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(B64[(n >> 18) as usize & 63] as char);
        s.push(B64[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    s
}

/// Inverse of [`b64_encode`].
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.as_bytes();
    if s.len() % 4 != 0 {
        return None;
    }
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    for q in s.chunks(4) {
        let pad = q.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 {
            return None;
        }
        let mut n = 0u32;
        for (i, &c) in q.iter().enumerate() {
            n = n << 6 | if i >= 4 - pad { 0 } else { val(c)? };
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad() -> Mesh {
        Mesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
            normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
            uvs: vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]],
            colors: vec![vec![[1, 2, 3, 4]; 4]],
            indices: vec![0, 1, 2, 0, 2, 3],
            submeshes: vec![SubMesh { material: 0, start: 0, count: 6 }],
            ..Default::default()
        }
    }

    #[test]
    fn base64_round_trip() {
        for n in 0..20 {
            let b: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(b64_decode(&b64_encode(&b)).unwrap(), b);
        }
        assert_eq!(b64_encode(b"Man"), "TWFu");
        assert_eq!(b64_encode(b"Ma"), "TWE=");
    }

    #[test]
    fn splice_vertices_faces_and_undo() {
        let mut s = Scene::default();
        s.meshes.push(quad());
        let before = format!("{:?}", s.meshes[0]);
        // remove face 1 and vertex 3, insert a new vertex at 1 and a face using it
        let m = &s.meshes[0];
        let nv = VertexBlock::from_mesh(m, 0..1);
        let e = MeshEdit {
            label: "t".into(),
            mesh: 0,
            steps: vec![
                MeshStep::Faces { removed: vec![(1, Tris(vec![[0, 2, 3]]))], inserted: vec![] },
                MeshStep::Vertices { removed: vec![(3, VertexBlock::from_mesh(m, 3..4))], inserted: vec![(1, nv)] },
                MeshStep::Faces { removed: vec![], inserted: vec![(1, Tris(vec![[1, 2, 3]]))] },
                MeshStep::Submeshes { from: m.submeshes.clone(), to: vec![SubMesh { material: 0, start: 0, count: 6 }] },
            ],
        };
        e.apply(&mut s).unwrap();
        assert_eq!(s.meshes[0].positions.len(), 4);
        assert_eq!(s.meshes[0].indices, vec![0, 2, 3, 1, 2, 3]);
        let j = serde_json::to_string(&e).unwrap();
        let back: MeshEdit = serde_json::from_str(&j).unwrap();
        assert_eq!(back, e);
        back.invert().apply(&mut s).unwrap();
        assert_eq!(format!("{:?}", s.meshes[0]), before);
        // stale data is refused, scene unchanged
        let bad = MeshEdit { label: "bad".into(), mesh: 0, steps: vec![MeshStep::SetAttr { attr: Attr::Position, verts: Ids(vec![0]), from: Bytes(vec![1; 12]), to: Bytes(vec![0; 12]) }] };
        assert!(bad.apply(&mut s).is_err());
        assert_eq!(format!("{:?}", s.meshes[0]), before);
    }
}
