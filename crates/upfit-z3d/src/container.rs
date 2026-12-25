//! Container layer: header + chunk list, SBST zlib sub-stream, DECL/DATA
//! object graph (port of z3d.py `Chunk`, `SBST`, `Z3DFile`, `parse_decl`).
//!
//! Every chunk body is kept verbatim so writing is byte-exact. SBST keeps the
//! original deflate stream and re-emits it while the inner chunk bytes are
//! unchanged (ZModeler's deflate output is not reproducible by zlib).

use crate::prim::{latin1, put_u32, rstr, u32_at, R};
use crate::Z3dError;
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use std::collections::HashMap;
use std::path::Path;
use upfit_limits::{vec_with_capacity, Budget, Limits, DEFLATE_MAX_RATIO};

pub const MAGIC: &[u8; 4] = b"ZM3S";
pub const ZIP_CLASS: &[u8] = b"core::io::CZIPStream\0";

#[derive(Debug, Clone)]
pub struct Chunk {
    pub tag: [u8; 4],
    pub oid: u32,
    pub flags: u32,
    /// Verbatim body. EMPTY for SBST chunks - their body is regenerated from
    /// [`Chunk::sbst`] (saves holding the compressed stream twice).
    pub body: Vec<u8>,
    pub sbst: Option<Sbst>,
}

impl Chunk {
    /// Length of the body as stored in the file.
    pub fn body_len(&self) -> usize {
        match &self.sbst {
            Some(s) => s.encoded_len(),
            None => self.body.len(),
        }
    }

    pub fn write_to(&self, out: &mut Vec<u8>, recompress: bool) -> R<()> {
        out.extend_from_slice(&self.tag);
        put_u32(out, self.oid);
        put_u32(out, self.flags);
        match &self.sbst {
            Some(s) => {
                let body = s.to_bytes(recompress)?;
                put_u32(out, body.len() as u32);
                out.extend_from_slice(&body);
            }
            None => {
                put_u32(out, self.body.len() as u32);
                out.extend_from_slice(&self.body);
            }
        }
        Ok(())
    }
}

/// Fingerprint of the original decompressed bytes (length + xxh3-128).
/// Python uses sha1; a fast 128-bit hash is enough to detect edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint {
    pub len: usize,
    pub hash: u128,
}

impl Fingerprint {
    pub fn of(b: &[u8]) -> Self {
        Fingerprint { len: b.len(), hash: xxhash_rust::xxh3::xxh3_128(b) }
    }
}

#[derive(Debug, Clone)]
pub struct Sbst {
    /// Stream class name bytes ("core::io::CZIPStream\0").
    pub stream_class: Vec<u8>,
    /// Declared uncompressed size.
    pub usize: u32,
    /// Original compressed stream (verbatim).
    pub zdata: Vec<u8>,
    pub inner_fingerprint: Fingerprint,
    /// Parsed inner chunk list (DECL/DATA, no ENDF).
    pub chunks: Vec<Chunk>,
}

impl Sbst {
    fn encoded_len(&self) -> usize {
        8 + self.stream_class.len() + self.zdata.len()
    }

    pub fn inner_bytes(&self) -> R<Vec<u8>> {
        let mut raw = Vec::with_capacity(self.usize as usize);
        for c in &self.chunks {
            c.write_to(&mut raw, false)?;
        }
        Ok(raw)
    }

    /// SBST body. Reuses the original deflate stream when the inner bytes are
    /// unchanged (and `recompress` is false), else zlib level 6.
    pub fn to_bytes(&self, recompress: bool) -> R<Vec<u8>> {
        let raw = self.inner_bytes()?;
        let mut out = Vec::new();
        put_u32(&mut out, self.stream_class.len() as u32);
        out.extend_from_slice(&self.stream_class);
        put_u32(&mut out, raw.len() as u32);
        if !recompress && Fingerprint::of(&raw) == self.inner_fingerprint {
            out.extend_from_slice(&self.zdata);
        } else {
            out.extend_from_slice(&zlib_compress(&raw)?);
        }
        Ok(out)
    }
}

pub fn zlib_compress(raw: &[u8]) -> R<Vec<u8>> {
    let mut c = Compress::new(Compression::new(6), true);
    let mut out = Vec::with_capacity(raw.len() / 2 + 64);
    loop {
        let before_in = c.total_in() as usize;
        if out.capacity() - out.len() < 64 {
            out.reserve(out.capacity().max(4096));
        }
        let st = c
            .compress_vec(&raw[before_in..], &mut out, FlushCompress::Finish)
            .map_err(|e| Z3dError::Format(format!("zlib compress: {e}")))?;
        if st == Status::StreamEnd {
            return Ok(out);
        }
    }
}

fn zlib_decompress_exact(z: &[u8], usize: usize, budget: &Budget) -> R<Vec<u8>> {
    // the size is a claim: check it before allocating
    budget.inflated("SBST stream", usize as u64, z.len(), DEFLATE_MAX_RATIO)?;
    let mut d = Decompress::new(true);
    // one spare byte so an oversized stream is detected instead of truncated
    let mut raw = vec_with_capacity("SBST stream", usize + 1)?;
    let st = d
        .decompress_vec(z, &mut raw, FlushDecompress::Finish)
        .map_err(|e| Z3dError::Format(format!("SBST zlib: {e}")))?;
    if st != Status::StreamEnd || d.total_in() as usize != z.len() {
        return Err(Z3dError::Format("SBST zlib stream has trailing data / not terminated".into()));
    }
    if raw.len() != usize {
        return Err(Z3dError::Format(format!("SBST size mismatch {} != {usize}", raw.len())));
    }
    Ok(raw)
}

pub fn parse_chunks(b: &[u8], off: usize, end: usize, stop_at_endf: bool) -> R<(Vec<Chunk>, usize)> {
    parse_level(b, off, end, stop_at_endf, Some(&Budget::new(Limits::Z3D, b.len())))
}

/// `budget`: `None` inside a stream. Another stream in there is not part of the format, and could
/// nest without end.
fn parse_level(b: &[u8], mut off: usize, end: usize, stop_at_endf: bool, budget: Option<&Budget>) -> R<(Vec<Chunk>, usize)> {
    let mut out = Vec::new();
    while off < end {
        if off + 16 > end {
            return Err(Z3dError::Format(format!("truncated chunk header at {off:#x}")));
        }
        let tag: [u8; 4] = b[off..off + 4].try_into().unwrap();
        let oid = u32_at(b, off + 4)?;
        let flags = u32_at(b, off + 8)?;
        let size = u32_at(b, off + 12)? as usize;
        if off + 16 + size > end {
            return Err(Z3dError::Format(format!(
                "chunk {:?} at {off:#x} size {size} overruns buffer",
                latin1(&tag)
            )));
        }
        let body = &b[off + 16..off + 16 + size];
        let c = if &tag == b"SBST" {
            let budget = budget.ok_or_else(|| Z3dError::Format("an SBST stream inside an SBST stream".into()))?;
            Chunk { tag, oid, flags, body: Vec::new(), sbst: Some(parse_sbst(body, budget)?) }
        } else {
            Chunk { tag, oid, flags, body: body.to_vec(), sbst: None }
        };
        out.push(c);
        off += 16 + size;
        if &tag == b"ENDF" && stop_at_endf {
            break;
        }
    }
    Ok((out, off))
}

fn parse_sbst(body: &[u8], budget: &Budget) -> R<Sbst> {
    let n = u32_at(body, 0)? as usize;
    let cls = crate::prim::slice(body, 4, n)?;
    if cls != ZIP_CLASS {
        return Err(Z3dError::Format(format!("unknown SBST stream class {:?}", latin1(cls))));
    }
    let usize = u32_at(body, 4 + n)?;
    let z = &body[8 + n..];
    let raw = zlib_decompress_exact(z, usize as usize, budget)?;
    let (chunks, end) = parse_level(&raw, 0, raw.len(), false, None)?;
    if end != raw.len() {
        return Err(Z3dError::Format("SBST inner stream not fully consumed".into()));
    }
    Ok(Sbst {
        stream_class: cls.to_vec(),
        usize,
        zdata: z.to_vec(),
        inner_fingerprint: Fingerprint::of(&raw),
        chunks,
    })
}

/// Where an object chunk lives: top-level chunk index, and inner index when
/// inside an SBST.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkLoc {
    pub outer: usize,
    pub inner: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct Obj {
    pub oid: u32,
    pub decl: Option<ChunkLoc>,
    pub data: Option<ChunkLoc>,
    /// DECL kind (18 scene object, 33 service, 64 named/preset, 66 interface).
    pub kind: u32,
    pub cls: String,
    pub decl_extra: Vec<u8>,
}

/// DECL body: u32 kind, then either str class (18/33/66) or u32 0 + str name
/// (kind 64). Trailing bytes kept raw.
pub fn parse_decl(b: &[u8]) -> R<(u32, String, Vec<u8>)> {
    let kind = u32_at(b, 0)?;
    let n = u32_at(b, 4)? as usize;
    if n != 0 && 8 + n <= b.len() && b[8 + n - 1] == 0 {
        return Ok((kind, latin1(&b[8..8 + n - 1]), b[8 + n..].to_vec()));
    }
    if n == 0 {
        let (name, o) = rstr(b, 8)?;
        return Ok((kind, name, b[o..].to_vec()));
    }
    Err(Z3dError::Format(format!("unparseable DECL {}", crate::prim::hex(&b[..b.len().min(32)]))))
}

#[derive(Debug, Clone)]
pub struct Z3dFile {
    pub version: [u8; 4],
    pub object_count: u32,
    pub chunks: Vec<Chunk>,
    pub trailer: Vec<u8>,
    pub path: String,
    /// oid -> object
    pub objects: HashMap<u32, Obj>,
    /// oids in DECL order
    pub order: Vec<u32>,
}

impl Z3dFile {
    pub fn read(path: impl AsRef<Path>) -> R<Self> {
        let p = path.as_ref();
        let b = std::fs::read(p)?;
        Self::from_bytes(&b, &p.to_string_lossy())
    }

    pub fn from_bytes(b: &[u8], path: &str) -> R<Self> {
        if b.len() < 12 || &b[..4] != MAGIC {
            return Err(Z3dError::Format("not a ZM3S file".into()));
        }
        let version: [u8; 4] = b[4..8].try_into().unwrap();
        let object_count = u32_at(b, 8)?;
        let (chunks, end) = parse_chunks(b, 12, b.len(), true)?;
        let mut z = Z3dFile {
            version,
            object_count,
            chunks,
            trailer: b[end..].to_vec(),
            path: path.to_string(),
            objects: HashMap::new(),
            order: Vec::new(),
        };
        z.reindex()?;
        Ok(z)
    }

    pub fn to_bytes(&self) -> R<Vec<u8>> {
        self.to_bytes_opt(false)
    }

    /// `recompress = true` forces zlib re-compression of SBST streams.
    pub fn to_bytes_opt(&self, recompress: bool) -> R<Vec<u8>> {
        let mut out = Vec::with_capacity(16 << 20);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.version);
        put_u32(&mut out, self.object_count);
        for c in &self.chunks {
            c.write_to(&mut out, recompress)?;
        }
        out.extend_from_slice(&self.trailer);
        Ok(out)
    }

    pub fn write(&self, path: impl AsRef<Path>, recompress: bool) -> R<()> {
        std::fs::write(path, self.to_bytes_opt(recompress)?)?;
        Ok(())
    }

    /// All DECL/DATA chunks (top level and inside SBST), in file order.
    pub fn object_chunks(&self) -> impl Iterator<Item = (ChunkLoc, &Chunk)> {
        self.chunks.iter().enumerate().flat_map(|(i, c)| {
            let v: Vec<(ChunkLoc, &Chunk)> = match &c.sbst {
                Some(s) => s
                    .chunks
                    .iter()
                    .enumerate()
                    .map(|(j, ic)| (ChunkLoc { outer: i, inner: Some(j) }, ic))
                    .collect(),
                None if &c.tag == b"DECL" || &c.tag == b"DATA" => vec![(ChunkLoc { outer: i, inner: None }, c)],
                None => Vec::new(),
            };
            v
        })
    }

    /// Rebuild `objects`/`order` from the chunk list (call after editing chunks).
    pub fn reindex(&mut self) -> R<()> {
        let mut objects: HashMap<u32, Obj> = HashMap::new();
        let mut order = Vec::new();
        for (loc, c) in self.object_chunks() {
            match &c.tag {
                b"DECL" => {
                    let o = objects.entry(c.oid).or_insert_with(|| Obj { oid: c.oid, ..Default::default() });
                    o.decl = Some(loc);
                    let (kind, cls, extra) = parse_decl(&c.body)?;
                    o.kind = kind;
                    o.cls = cls;
                    o.decl_extra = extra;
                    order.push(c.oid);
                }
                b"DATA" => {
                    let o = objects.entry(c.oid).or_insert_with(|| Obj { oid: c.oid, ..Default::default() });
                    o.data = Some(loc);
                }
                t => return Err(Z3dError::Format(format!("unexpected object chunk {:?}", latin1(t)))),
            }
        }
        self.objects = objects;
        self.order = order;
        Ok(())
    }

    pub fn chunk(&self, loc: ChunkLoc) -> &Chunk {
        let c = &self.chunks[loc.outer];
        match loc.inner {
            Some(j) => &c.sbst.as_ref().expect("SBST").chunks[j],
            None => c,
        }
    }

    pub fn chunk_mut(&mut self, loc: ChunkLoc) -> &mut Chunk {
        let c = &mut self.chunks[loc.outer];
        match loc.inner {
            Some(j) => &mut c.sbst.as_mut().expect("SBST").chunks[j],
            None => c,
        }
    }

    pub fn obj(&self, oid: u32) -> Option<&Obj> {
        self.objects.get(&oid)
    }

    /// DATA body of an object (empty when it has none).
    pub fn body(&self, oid: u32) -> &[u8] {
        self.objects
            .get(&oid)
            .and_then(|o| o.data)
            .map(|l| self.chunk(l).body.as_slice())
            .unwrap_or(&[])
    }

    /// DATA chunk flags = per-class serialisation version.
    pub fn data_version(&self, oid: u32) -> Option<u32> {
        self.objects.get(&oid).and_then(|o| o.data).map(|l| self.chunk(l).flags)
    }

    pub fn by_class<'a>(&'a self, cls: &'a str) -> impl Iterator<Item = &'a Obj> + 'a {
        self.order.iter().map(|i| &self.objects[i]).filter(move |o| o.cls == cls)
    }

    pub fn thumbnail(&self) -> Option<&[u8]> {
        self.chunks.iter().find(|c| &c.tag == b"THMB").map(|c| c.body.as_slice())
    }

    pub fn info(&self) -> Option<&[u8]> {
        self.chunks.iter().find(|c| &c.tag == b"INFO").map(|c| c.body.as_slice())
    }

    pub fn file_name(&self) -> String {
        Path::new(&self.path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }
}
