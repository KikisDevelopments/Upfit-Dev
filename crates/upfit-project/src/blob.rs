//! Mesh geometry blobs (`meshes/<hash>.bin`).
//!
//! ```text
//! header (24 bytes, little-endian)
//!   0  [u8;4]  magic "UPMB"
//!   4  u16     blob format version (1)
//!   6  u8      codec: 0 = none, 1 = lz4 (lz4_flex block), 2 = zstd
//!   7  u8      reserved (0)
//!   8  u64     raw payload length (uncompressed)
//!  16  u64     stored payload length (bytes following the header)
//! payload (after decompression), all LE:
//!   u32 n, n x [f32;3] positions
//!   u32 n | 0xFFFFFFFF (absent), n x [f32;3] normals
//!   u32 n | 0xFFFFFFFF (absent), n x [f32;4] tangents
//!   u32 sets, per set: u32 n, n x [f32;2] uv
//!   u32 sets, per set: u32 n, n x [u8;4] rgba
//!   u32 n, n x u32 triangle-list indices
//! ```
//! The blob address is XXH3-128 of the *uncompressed payload*, so the same
//! geometry dedupes regardless of codec. Names, submeshes (material indices)
//! and source ids live in scene.json, so identical geometry under different
//! names/materials shares one file.

use crate::hash::BlobHash;
use serde::{Deserialize, Serialize};
use std::io::Read;
use upfit_limits::{Budget, Limits, LZ4_MAX_RATIO};
use upfit_scene::Mesh;

#[cfg(target_endian = "big")]
compile_error!("upfit-project blob encoding assumes a little-endian host");

pub const MESH_MAGIC: &[u8; 4] = b"UPMB";
pub const MESH_BLOB_VERSION: u16 = 1;
pub const HEADER_LEN: usize = 24;
const ABSENT: u32 = u32::MAX;

/// Compression used for mesh blobs (textures are always stored as-is).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "codec", rename_all = "lowercase")]
pub enum MeshCodec {
    None,
    #[default]
    Lz4,
    Zstd { level: i32 },
}

impl MeshCodec {
    fn id(self) -> u8 {
        match self {
            MeshCodec::None => 0,
            MeshCodec::Lz4 => 1,
            MeshCodec::Zstd { .. } => 2,
        }
    }
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_slice<T: bytemuck::Pod>(out: &mut Vec<u8>, v: &[T]) {
    put_u32(out, v.len() as u32);
    out.extend_from_slice(bytemuck::cast_slice(v));
}

fn put_opt<T: bytemuck::Pod>(out: &mut Vec<u8>, v: &Option<Vec<T>>) {
    match v {
        Some(v) => put_slice(out, v),
        None => put_u32(out, ABSENT),
    }
}

/// Uncompressed geometry payload (deterministic; hashed for the address).
pub fn encode_payload(m: &Mesh) -> Vec<u8> {
    let n = m.positions.len();
    let mut out = Vec::with_capacity(
        64 + n * (12 + 12 + 16 + 8 * m.uvs.len() + 4 * m.colors.len()) + m.indices.len() * 4,
    );
    put_slice(&mut out, &m.positions);
    put_opt(&mut out, &m.normals);
    put_opt(&mut out, &m.tangents);
    put_u32(&mut out, m.uvs.len() as u32);
    for uv in &m.uvs {
        put_slice(&mut out, uv);
    }
    put_u32(&mut out, m.colors.len() as u32);
    for c in &m.colors {
        put_slice(&mut out, c);
    }
    put_slice(&mut out, &m.indices);
    out
}

/// Geometry extracted from a payload.
#[derive(Debug, Default)]
pub struct Geometry {
    pub positions: Vec<[f32; 3]>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub tangents: Option<Vec<[f32; 4]>>,
    pub uvs: Vec<Vec<[f32; 2]>>,
    pub colors: Vec<Vec<[u8; 4]>>,
    pub indices: Vec<u32>,
}

impl Geometry {
    pub fn of(m: &Mesh) -> Self {
        Geometry {
            positions: m.positions.clone(),
            normals: m.normals.clone(),
            tangents: m.tangents.clone(),
            uvs: m.uvs.clone(),
            colors: m.colors.clone(),
            indices: m.indices.clone(),
        }
    }
    pub fn apply_to(self, m: &mut Mesh) {
        m.positions = self.positions;
        m.normals = self.normals;
        m.tangents = self.tangents;
        m.uvs = self.uvs;
        m.colors = self.colors;
        m.indices = self.indices;
    }
}

struct Rd<'a> {
    b: &'a [u8],
    o: usize,
}

impl<'a> Rd<'a> {
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.b.get(self.o..self.o + 4).ok_or("payload truncated")?;
        self.o += 4;
        Ok(u32::from_le_bytes(s.try_into().unwrap()))
    }
    fn arr<T: bytemuck::Pod>(&mut self, n: u32) -> Result<Vec<T>, String> {
        let len = (n as usize).checked_mul(std::mem::size_of::<T>()).ok_or("count overflow")?;
        let s = self.b.get(self.o..self.o + len).ok_or("payload truncated")?;
        self.o += len;
        Ok(bytemuck::pod_collect_to_vec(s))
    }
    fn vec<T: bytemuck::Pod>(&mut self) -> Result<Vec<T>, String> {
        let n = self.u32()?;
        self.arr(n)
    }
    fn opt<T: bytemuck::Pod>(&mut self) -> Result<Option<Vec<T>>, String> {
        match self.u32()? {
            ABSENT => Ok(None),
            n => self.arr(n).map(Some),
        }
    }
}

pub fn decode_payload(b: &[u8]) -> Result<Geometry, String> {
    let mut r = Rd { b, o: 0 };
    let positions = r.vec()?;
    let normals = r.opt()?;
    let tangents = r.opt()?;
    let nuv = r.u32()?;
    if nuv > 64 {
        return Err(format!("implausible uv set count {nuv}"));
    }
    let uvs = (0..nuv).map(|_| r.vec()).collect::<Result<_, _>>()?;
    let ncol = r.u32()?;
    if ncol > 64 {
        return Err(format!("implausible colour set count {ncol}"));
    }
    let colors = (0..ncol).map(|_| r.vec()).collect::<Result<_, _>>()?;
    let indices = r.vec()?;
    if r.o != b.len() {
        return Err(format!("{} trailing payload bytes", b.len() - r.o));
    }
    Ok(Geometry { positions, normals, tangents, uvs, colors, indices })
}

/// Wrap a payload into a blob file.
pub fn pack(payload: &[u8], codec: MeshCodec) -> Vec<u8> {
    let stored: Vec<u8> = match codec {
        MeshCodec::None => payload.to_vec(),
        MeshCodec::Lz4 => lz4_flex::block::compress(payload),
        MeshCodec::Zstd { level } => zstd::bulk::compress(payload, level).expect("zstd compress"),
    };
    let mut out = Vec::with_capacity(HEADER_LEN + stored.len());
    out.extend_from_slice(MESH_MAGIC);
    out.extend_from_slice(&MESH_BLOB_VERSION.to_le_bytes());
    out.push(codec.id());
    out.push(0);
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&(stored.len() as u64).to_le_bytes());
    out.extend_from_slice(&stored);
    out
}

/// Unwrap a blob file into its payload (decompressing).
pub fn unpack(file: &[u8]) -> Result<Vec<u8>, String> {
    if file.len() < HEADER_LEN {
        return Err(format!("file is {} bytes, shorter than the {HEADER_LEN}-byte header", file.len()));
    }
    if &file[0..4] != MESH_MAGIC {
        return Err("bad magic (not an Upfit mesh blob)".into());
    }
    let ver = u16::from_le_bytes([file[4], file[5]]);
    if ver > MESH_BLOB_VERSION {
        return Err(format!("mesh blob version {ver} is newer than supported {MESH_BLOB_VERSION}"));
    }
    let codec = file[6];
    let raw_len = u64::from_le_bytes(file[8..16].try_into().unwrap()) as usize;
    let stored_len = u64::from_le_bytes(file[16..24].try_into().unwrap()) as usize;
    let stored = &file[HEADER_LEN..];
    if stored.len() != stored_len {
        return Err(format!("payload is {} bytes, header says {stored_len} (truncated?)", stored.len()));
    }
    // the raw length is a claim: check it before allocating. zstd has no fixed ratio, so its
    // output grows while it is read
    let ratio = match codec {
        0 => 1,
        1 => LZ4_MAX_RATIO,
        _ => u64::MAX,
    };
    Budget::new(Limits::BLOB, stored.len()).inflated("mesh data", raw_len as u64, stored.len(), ratio)?;
    let raw = match codec {
        0 => stored.to_vec(),
        1 => lz4_flex::block::decompress(stored, raw_len).map_err(|e| format!("lz4: {e}"))?,
        2 => {
            let d = zstd::stream::read::Decoder::with_buffer(stored).map_err(|e| format!("zstd: {e}"))?;
            let mut v = Vec::with_capacity(raw_len.min(stored.len().saturating_mul(4)));
            // one byte more than declared shows a stream that is longer
            d.take(raw_len as u64 + 1).read_to_end(&mut v).map_err(|e| format!("zstd: {e}"))?;
            v
        }
        c => return Err(format!("unknown codec {c}")),
    };
    if raw.len() != raw_len {
        return Err(format!("decompressed {} bytes, header says {raw_len}", raw.len()));
    }
    Ok(raw)
}

/// Encode a mesh: (address, file bytes).
pub fn encode_mesh_blob(m: &Mesh, codec: MeshCodec) -> (BlobHash, Vec<u8>) {
    let payload = encode_payload(m);
    (BlobHash::of(&payload), pack(&payload, codec))
}

/// Decode + verify a mesh blob file against its expected address.
pub fn decode_mesh_blob(file: &[u8], expect: BlobHash) -> Result<Geometry, crate::error::BlobProblemKind> {
    use crate::error::BlobProblemKind as K;
    let raw = unpack(file).map_err(K::Corrupt)?;
    let actual = BlobHash::of(&raw);
    if actual != expect {
        return Err(K::HashMismatch { actual });
    }
    decode_payload(&raw).map_err(K::Corrupt)
}
