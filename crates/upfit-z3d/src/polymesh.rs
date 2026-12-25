//! scene::CPolyMesh DATA decoder/encoder (port of tools/z3d/polymesh.py).
//!
//! header: u32 vertex_format, u32 vertex_count, u32 face_mode, u32 face_count
//! vertex record (stride = 20 + payload): u32 vflags, u32 vunk1, u32 vunk2,
//!   u32 vertex_format, then by bit: 0x1 pos f32x3 | 0x2 normal f32x3 |
//!   0x10 tangent f32x4 | 0x4 color0 u32 | 0x8 color1 u32 | bits16-19 = n uv
//!   f32x2 | 0x20 extra uv f32x2 | 0x100000 16 bytes | 0x200000 20 bytes |
//!   u32 vtail.
//! face record: [u32 poly_type if mode 1], u32 fflags, u32 funk1, u32 faux,
//!   u32 material_id, u32 n, u16 index[n], u32 ftail.
//!
//! Vertex records are kept as raw bytes (`vertex_data`) so encoding is
//! byte-exact; typed accessors read fields out of them.

use crate::prim::{put_u32, u32_at, u32s, R};
use crate::Z3dError;

pub const KNOWN_BITS: u32 =
    0x1 | 0x2 | 0x4 | 0x8 | 0x10 | 0x20 | 0xF0000 | 0x100000 | 0x200000 | 0x70000000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    U32,
    F32(usize),
    Bytes(usize),
}

impl FieldKind {
    pub fn size(self) -> usize {
        match self {
            FieldKind::U32 => 4,
            FieldKind::F32(n) => 4 * n,
            FieldKind::Bytes(n) => n,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub offset: usize,
    pub kind: FieldKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VertexLayout {
    pub fmt: u32,
    pub stride: usize,
    pub fields: Vec<Field>,
    /// True when the format had unknown bits and the stride was inferred.
    pub inferred: bool,
}

const BOOKKEEPING: [&str; 5] = ["vflags", "vunk1", "vunk2", "fmt", "vtail"];

impl VertexLayout {
    /// Layout for a known vertex format (numpy dtype of polymesh.py).
    pub fn for_format(fmt: u32) -> Result<Self, String> {
        if fmt & !KNOWN_BITS != 0 {
            return Err(format!("unknown vertex format bits {:#x} in {fmt:#x}", fmt & !KNOWN_BITS));
        }
        let mut f: Vec<(String, FieldKind)> = vec![
            ("vflags".into(), FieldKind::U32),
            ("vunk1".into(), FieldKind::U32),
            ("vunk2".into(), FieldKind::U32),
            ("fmt".into(), FieldKind::U32),
        ];
        if fmt & 0x1 != 0 {
            f.push(("pos".into(), FieldKind::F32(3)));
        }
        if fmt & 0x2 != 0 {
            f.push(("normal".into(), FieldKind::F32(3)));
        }
        if fmt & 0x10 != 0 {
            f.push(("tangent".into(), FieldKind::F32(4)));
        }
        if fmt & 0x4 != 0 {
            f.push(("color0".into(), FieldKind::U32));
        }
        if fmt & 0x8 != 0 {
            f.push(("color1".into(), FieldKind::U32));
        }
        let nuv = ((fmt >> 16) & 0xF) as usize;
        for i in 0..nuv {
            f.push((format!("uv{i}"), FieldKind::F32(2)));
        }
        if fmt & 0x20 != 0 {
            f.push((format!("uv{nuv}"), FieldKind::F32(2)));
        }
        if fmt & 0x100000 != 0 {
            f.push(("extra16".into(), FieldKind::Bytes(16)));
        }
        if fmt & 0x200000 != 0 {
            f.push(("extra20".into(), FieldKind::Bytes(20)));
        }
        f.push(("vtail".into(), FieldKind::U32));
        let mut off = 0;
        let fields = f
            .into_iter()
            .map(|(name, kind)| {
                let fl = Field { name, offset: off, kind };
                off += kind.size();
                fl
            })
            .collect();
        Ok(VertexLayout { fmt, stride: off, fields, inferred: false })
    }

    /// Fallback for unknown formats: pos/normal at fixed offsets + raw rest.
    fn inferred(fmt: u32, stride: usize) -> Self {
        let mk = |n: &str, o, k| Field { name: n.into(), offset: o, kind: k };
        VertexLayout {
            fmt,
            stride,
            fields: vec![
                mk("vflags", 0, FieldKind::U32),
                mk("vunk1", 4, FieldKind::U32),
                mk("vunk2", 8, FieldKind::U32),
                mk("fmt", 12, FieldKind::U32),
                mk("pos", 16, FieldKind::F32(3)),
                mk("normal", 28, FieldKind::F32(3)),
                mk("rest", 40, FieldKind::Bytes(stride - 40)),
            ],
            inferred: true,
        }
    }

    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.name == name)
    }

    /// Attribute names (excluding per-vertex bookkeeping words).
    pub fn attributes(&self) -> Vec<String> {
        self.fields.iter().filter(|f| !BOOKKEEPING.contains(&f.name.as_str())).map(|f| f.name.clone()).collect()
    }
}

fn infer_stride(b: &[u8], fmt: u32) -> Option<usize> {
    let pat = fmt.to_le_bytes();
    let mut j = 0x20;
    while j + 4 <= b.len() {
        if b[j..j + 4] == pat && (j - 0x1c) % 4 == 0 {
            return Some(j - 0x1c);
        }
        j += 1;
    }
    None
}

#[derive(Debug, Clone, PartialEq)]
pub struct PolyMesh {
    pub fmt: u32,
    /// 1 mixed, 2 all n-gons, 3 all tris, 4 all quads.
    pub mode: u32,
    pub layout: VertexLayout,
    /// `vertex_count * layout.stride` raw bytes.
    pub vertex_data: Vec<u8>,
    pub face_type: Vec<u32>,
    pub face_flags: Vec<u32>,
    pub face_unk1: Vec<u32>,
    pub face_aux: Vec<u32>,
    pub face_material: Vec<u32>,
    pub face_tail: Vec<u32>,
    pub face_counts: Vec<u32>,
    /// Concatenated polygon corner indices (stored as u16 in the file).
    pub face_indices: Vec<u32>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MeshStats {
    pub fmt: u32,
    pub face_mode: u32,
    pub vertices: usize,
    pub faces: usize,
    pub triangles: usize,
    pub attributes: Vec<String>,
    pub materials: Vec<u32>,
    pub degenerate_faces: usize,
    pub warnings: Vec<String>,
}

fn pm_err(s: impl Into<String>) -> Z3dError {
    Z3dError::PolyMesh(s.into())
}

impl PolyMesh {
    pub fn decode(b: &[u8]) -> R<Self> {
        let [fmt, nv, mode, nf] = u32s::<4>(b, 0)?;
        let (nv, nf) = (nv as usize, nf as usize);
        let mut warnings = Vec::new();
        let layout = match VertexLayout::for_format(fmt) {
            Ok(l) => l,
            Err(e) => {
                let stride = infer_stride(b, fmt).ok_or_else(|| pm_err("cannot infer stride"))?;
                if stride < 40 {
                    return Err(pm_err(format!("inferred stride {stride} too small")));
                }
                warnings.push(format!("{e}; inferred stride {stride}, decoding pos/normal only"));
                VertexLayout::inferred(fmt, stride)
            }
        };
        if !(1..=4).contains(&mode) {
            return Err(pm_err(format!("unknown face mode {mode}")));
        }
        let stride = layout.stride;
        let vend = nv
            .checked_mul(stride)
            .and_then(|x| x.checked_add(16))
            .filter(|&e| e <= b.len())
            .ok_or_else(|| pm_err("vertex block overruns body"))?;
        let vertex_data = b[16..vend].to_vec();
        for i in 0..nv {
            if u32_at(&vertex_data, i * stride + 12)? != fmt {
                return Err(pm_err("per-vertex format mismatch (stride wrong?)"));
            }
        }
        let mut o = vend;
        let cap = nf.min(b.len() / 24);
        let mut m = PolyMesh {
            fmt,
            mode,
            layout,
            vertex_data,
            face_type: Vec::with_capacity(cap),
            face_flags: Vec::with_capacity(cap),
            face_unk1: Vec::with_capacity(cap),
            face_aux: Vec::with_capacity(cap),
            face_material: Vec::with_capacity(cap),
            face_tail: Vec::with_capacity(cap),
            face_counts: Vec::with_capacity(cap),
            face_indices: Vec::with_capacity(cap * 4),
            warnings,
        };
        for _ in 0..nf {
            let pt = if mode == 1 {
                o += 4;
                u32_at(b, o - 4)?
            } else {
                0
            };
            let [fl, u1, ax, mat, n] = u32s::<5>(b, o)?;
            o += 20;
            let n = n as usize;
            let ib = crate::prim::slice(b, o, n.checked_mul(2).ok_or_else(|| pm_err("face size"))?)
                .map_err(|_| pm_err("face indices overrun body"))?;
            m.face_indices.extend(ib.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]]) as u32));
            o += 2 * n;
            let tail = u32_at(b, o)?;
            o += 4;
            m.face_type.push(pt);
            m.face_flags.push(fl);
            m.face_unk1.push(u1);
            m.face_aux.push(ax);
            m.face_material.push(mat);
            m.face_counts.push(n as u32);
            m.face_tail.push(tail);
        }
        if o != b.len() {
            return Err(pm_err(format!("face block ends at {o}, body is {}", b.len())));
        }
        if m.face_indices.iter().any(|&i| i as usize >= nv) {
            return Err(pm_err("face index out of range"));
        }
        Ok(m)
    }

    pub fn encode(&self) -> Vec<u8> {
        let nf = self.face_counts.len();
        let mut out = Vec::with_capacity(16 + self.vertex_data.len() + nf * 32 + self.face_indices.len() * 2);
        put_u32(&mut out, self.fmt);
        put_u32(&mut out, self.vertex_count() as u32);
        put_u32(&mut out, self.mode);
        put_u32(&mut out, nf as u32);
        out.extend_from_slice(&self.vertex_data);
        let mut off = 0usize;
        for i in 0..nf {
            let n = self.face_counts[i] as usize;
            if self.mode == 1 {
                put_u32(&mut out, self.face_type[i]);
            }
            for v in [self.face_flags[i], self.face_unk1[i], self.face_aux[i], self.face_material[i], n as u32] {
                put_u32(&mut out, v);
            }
            for &ix in &self.face_indices[off..off + n] {
                out.extend_from_slice(&(ix as u16).to_le_bytes());
            }
            put_u32(&mut out, self.face_tail[i]);
            off += n;
        }
        out
    }

    pub fn vertex_count(&self) -> usize {
        self.vertex_data.len().checked_div(self.layout.stride).unwrap_or(0)
    }

    pub fn face_count(&self) -> usize {
        self.face_counts.len()
    }

    fn rd(&self, i: usize, off: usize) -> u32 {
        let p = i * self.layout.stride + off;
        let s = &self.vertex_data[p..p + 4];
        u32::from_le_bytes([s[0], s[1], s[2], s[3]])
    }

    /// f32xN attribute (e.g. "pos", "normal", "tangent", "uv0").
    pub fn attr_f32<const N: usize>(&self, name: &str) -> Option<Vec<[f32; N]>> {
        let f = self.layout.field(name)?;
        if f.kind != FieldKind::F32(N) {
            return None;
        }
        Some(
            (0..self.vertex_count())
                .map(|i| {
                    let mut a = [0f32; N];
                    for (k, x) in a.iter_mut().enumerate() {
                        *x = f32::from_bits(self.rd(i, f.offset + 4 * k));
                    }
                    a
                })
                .collect(),
        )
    }

    /// u32 attribute (e.g. "color0", "vflags").
    pub fn attr_u32(&self, name: &str) -> Option<Vec<u32>> {
        let f = self.layout.field(name)?;
        if f.kind != FieldKind::U32 {
            return None;
        }
        Some((0..self.vertex_count()).map(|i| self.rd(i, f.offset)).collect())
    }

    /// Raw bytes of one field for one vertex.
    pub fn attr_raw(&self, name: &str, i: usize) -> Option<&[u8]> {
        let f = self.layout.field(name)?;
        let p = i * self.layout.stride + f.offset;
        self.vertex_data.get(p..p + f.kind.size())
    }

    /// Overwrite a f32xN attribute of vertex `i`.
    pub fn set_attr_f32<const N: usize>(&mut self, name: &str, i: usize, v: [f32; N]) -> bool {
        let Some(f) = self.layout.field(name).cloned() else { return false };
        if f.kind != FieldKind::F32(N) || i >= self.vertex_count() {
            return false;
        }
        let p = i * self.layout.stride + f.offset;
        for (k, x) in v.iter().enumerate() {
            self.vertex_data[p + 4 * k..p + 4 * k + 4].copy_from_slice(&x.to_le_bytes());
        }
        true
    }

    pub fn positions(&self) -> Option<Vec<[f32; 3]>> {
        self.attr_f32::<3>("pos")
    }

    /// Fan triangulation; faces with < 3 corners dropped.
    /// Returns (triangles, per-triangle material id).
    pub fn triangulate(&self) -> (Vec<[u32; 3]>, Vec<u32>) {
        let total: usize = self.face_counts.iter().map(|&c| (c as usize).saturating_sub(2)).sum();
        let mut tris = Vec::with_capacity(total);
        let mut mats = Vec::with_capacity(total);
        let mut s = 0usize;
        for (f, &c) in self.face_counts.iter().enumerate() {
            let c = c as usize;
            let idx = &self.face_indices[s..s + c];
            for k in 0..c.saturating_sub(2) {
                tris.push([idx[0], idx[k + 1], idx[k + 2]]);
                mats.push(self.face_material[f]);
            }
            s += c;
        }
        (tris, mats)
    }

    pub fn triangle_count(&self) -> usize {
        self.face_counts.iter().map(|&c| (c as usize).saturating_sub(2)).sum()
    }

    /// Vertex min/max == node bbox (min at [0..3], max at [4..7]) within 1e-4.
    pub fn check_bbox(&self, bbox: &[f32; 8]) -> bool {
        let Some(f) = self.layout.field("pos").cloned() else { return true };
        let nv = self.vertex_count();
        if nv == 0 {
            return true;
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for i in 0..nv {
            for k in 0..3 {
                let x = f32::from_bits(self.rd(i, f.offset + 4 * k)) as f64;
                if x.is_nan() {
                    return false; // numpy min/max propagate NaN -> comparison False
                }
                lo[k] = lo[k].min(x);
                hi[k] = hi[k].max(x);
            }
        }
        let mut d = 0f64;
        let mut e = 0f64;
        for k in 0..3 {
            let a = (lo[k] - bbox[k] as f64).abs();
            let b = (hi[k] - bbox[4 + k] as f64).abs();
            if a.is_nan() || b.is_nan() {
                return false;
            }
            d = d.max(a);
            e = e.max(b);
        }
        d < 1e-4 && e < 1e-4
    }

    pub fn stats(&self) -> MeshStats {
        let mut mats: Vec<u32> = self.face_material.clone();
        mats.sort_unstable();
        mats.dedup();
        MeshStats {
            fmt: self.fmt,
            face_mode: self.mode,
            vertices: self.vertex_count(),
            faces: self.face_count(),
            triangles: self.triangle_count(),
            attributes: self.layout.attributes(),
            materials: mats,
            degenerate_faces: self.face_counts.iter().filter(|&&c| c < 3).count(),
            warnings: self.warnings.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strides_match_notes() {
        for (fmt, stride) in [
            (0x3, 44),
            (0x10013, 68),
            (0x10017, 72),
            (0x10037, 80),
            (0x100003, 60),
            (0x110037, 96),
            (0x11003f, 100),
            (0x4031003f, 120),
            (0x7031003f, 120),
        ] {
            assert_eq!(VertexLayout::for_format(fmt).unwrap().stride, stride, "fmt {fmt:#x}");
        }
        assert!(VertexLayout::for_format(0x400).is_err());
    }

    #[test]
    fn encode_decode_synthetic() {
        // one triangle, fmt 0x3 (pos+normal), mixed face mode
        let mut b = Vec::new();
        for v in [0x3u32, 3, 1, 1] {
            put_u32(&mut b, v);
        }
        for i in 0..3 {
            for v in [1u32, 0, 0, 0x3] {
                put_u32(&mut b, v);
            }
            for x in [i as f32, 0.0, 0.0, 0.0, 1.0, 0.0] {
                b.extend_from_slice(&x.to_le_bytes());
            }
            put_u32(&mut b, 0);
        }
        for v in [3u32, 1, 0, 0, 0x0101_0000, 3] {
            put_u32(&mut b, v);
        }
        for i in [0u16, 1, 2] {
            b.extend_from_slice(&i.to_le_bytes());
        }
        put_u32(&mut b, 0);
        let m = PolyMesh::decode(&b).unwrap();
        assert_eq!(m.vertex_count(), 3);
        assert_eq!(m.triangulate().0, vec![[0, 1, 2]]);
        assert_eq!(m.encode(), b);
        assert!(m.check_bbox(&[0.0, 0.0, 0.0, 1.0, 2.0, 0.0, 0.0, 1.0]));
    }
}
