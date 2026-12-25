//! Tells whether the author of a ZModeler-exported vehicle fragment (`.yft`) locked it, so that
//! Upfit can open such a file view-only.
//!
//! Clean-room: every rule here was read off exported files only (one model exported locked and
//! unlocked, repeated exports of small models, and unlocked files for comparison).
//! Two marks were found:
//!
//! 1. **The flag.** ZModeler hides a small block in the file (no pointer leads to it; its offset is
//!    spread over three words after the fragment root). The block holds a thumbnail, and the byte
//!    in front of the thumbnail is 1 in locked files and 0 in unlocked ones.
//! 2. **The counts.** In locked files the triangle count and the vertex count of every geometry
//!    are 0, while the index count and the counts in the index and vertex buffers are intact. A
//!    model without geometry has only the flag.
//!
//! [`mark`] sets both on an unlocked ZModeler export, [`mark_foreign`] on a file without the block, such
//! as one of Upfit's own exports. Removing a lock is deliberately not offered.
#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::fmt;
use std::io::Write;

mod foreign;
pub use foreign::{mark_foreign, mark_foreign_with, Noise, Params, RootWord};

use upfit_limits::{read_up_to, Budget, Limits, DEFLATE_MAX_RATIO};

/// What [`detect`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockState {
    /// The file was read completely and carries neither mark.
    NotLocked,
    /// The author locked this file.
    Locked { evidence: Vec<Evidence> },
    /// The file could not be judged. Treat it like a locked one: view-only.
    Unknown(String),
}

impl LockState {
    /// Only a file that is known to be unlocked may be edited.
    pub fn may_edit(&self) -> bool {
        matches!(self, LockState::NotLocked)
    }
}

/// One mark found in a locked file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Evidence {
    /// The flag byte of ZModeler's hidden block is 1.
    Flag { block_offset: usize },
    /// Every geometry declares 0 triangles and 0 vertices although its buffers are filled.
    ZeroedCounts { geometries: usize },
}

impl fmt::Display for Evidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Evidence::Flag { block_offset } => write!(f, "the lock flag is set in the ZModeler block at 0x{block_offset:X}"),
            Evidence::ZeroedCounts { geometries } => write!(f, "all {geometries} geometries hide their triangle and vertex counts"),
        }
    }
}

const RSC7: u32 = 0x3743_5352;
/// Resource version of a fragment.
const FRAGMENT_VERSION: u32 = 162;
/// Most pointers followed in one file. Real vehicles need a few hundred.
const MAX_STEPS: usize = 1 << 20;

/// Judge a complete `.yft` file.
pub fn detect(file: &[u8]) -> LockState {
    match inflate(file) {
        Ok((system, graphics)) => detect_segments(&system, &graphics),
        Err(e) => LockState::Unknown(e),
    }
}

/// Judge the inflated system and graphics segments of a fragment (resource version 162).
pub fn detect_segments(system: &[u8], graphics: &[u8]) -> LockState {
    let mem = Mem { system, graphics };
    let block = read_block(system);
    let counts = count_geometries(&mem);
    if let Block::Flag { offset, value: 1 } = block {
        let mut evidence = vec![Evidence::Flag { block_offset: offset }];
        if let Ok(Counts { total, zeroed, .. }) = counts {
            if total > 0 && zeroed == total {
                evidence.push(Evidence::ZeroedCounts { geometries: total });
            }
        }
        return LockState::Locked { evidence };
    }
    let unknown = |s: String| LockState::Unknown(s);
    let c = match counts {
        Ok(c) => c,
        Err(e) => return unknown(format!("the geometry list cannot be read: {e}")),
    };
    match block {
        Block::Damaged(why) => unknown(format!("the ZModeler block is damaged: {why}")),
        Block::Flag { value, .. } if value > 1 => unknown(format!("the lock flag has the unknown value {value}")),
        _ if c.hidden > 0 => unknown(format!("{} of {} geometries hide a count, but no lock flag is set", c.hidden, c.total)),
        Block::Absent if c.total == 0 => unknown("no geometry and no ZModeler block to judge by".into()),
        _ => LockState::NotLocked,
    }
}

/// Lock an unlocked ZModeler export: sets the flag in its hidden block and zeroes the triangle and
/// vertex count of every geometry. Everything else in the inflated data stays as it is.
///
/// Refuses any file that [`detect`] does not call `NotLocked`, and any file without the hidden block
/// (game files, exports of other tools): how to make such a block is not known. Whether ZModeler or
/// the game treat the result like a real locked export is untested.
pub fn mark(file: &[u8]) -> Result<Vec<u8>, String> {
    let (mut system, mut graphics) = inflate(file)?;
    match detect_segments(&system, &graphics) {
        LockState::NotLocked => {}
        LockState::Locked { .. } => return Err("the file is locked already".into()),
        LockState::Unknown(why) => return Err(why),
    }
    let Block::Flag { offset, value: 0 } = read_block(&system) else {
        return Err("the file has no ZModeler block to put the lock flag in".into());
    };
    let geometries = count_geometries(&Mem { system: &system, graphics: &graphics })?.geometries;
    zero_counts(&mut system, &mut graphics, &geometries)?;
    // stored XORed with the key, so this turns 0 into 1
    system[offset + 8 + FLAG] ^= 1;
    // structures of a damaged file can overlap: never hand out a file that does not read as locked
    if !matches!(detect_segments(&system, &graphics), LockState::Locked { .. }) {
        return Err("the file cannot be marked: its structures overlap".into());
    }
    pack(file[..16].to_vec(), &system, &graphics, true)
}

fn zero_counts(system: &mut [u8], graphics: &mut [u8], geometries: &HashSet<u64>) -> Result<(), String> {
    for p in geometries {
        let segment = if p >> 28 == 5 { &mut *system } else { &mut *graphics };
        let at = (p & 0x0FFF_FFFF) as usize + 0x5C;
        segment.get_mut(at..at + 6).ok_or("a geometry is cut off")?.fill(0);
    }
    Ok(())
}

/// Compress a file. `trailer`: every ZModeler export ends in the Adler-32 of its inflated data.
fn pack(header: Vec<u8>, system: &[u8], graphics: &[u8], trailer: bool) -> Result<Vec<u8>, String> {
    let fail = |e: std::io::Error| format!("cannot compress: {e}");
    let mut enc = flate2::write::DeflateEncoder::new(header, flate2::Compression::best());
    enc.write_all(system).map_err(fail)?;
    enc.write_all(graphics).map_err(fail)?;
    let mut out = enc.finish().map_err(fail)?;
    if trailer {
        out.extend(adler32(&[system, graphics]).to_be_bytes());
    }
    Ok(out)
}

fn adler32(parts: &[&[u8]]) -> u32 {
    let (mut a, mut b) = (1u64, 0u64);
    for chunk in parts.iter().flat_map(|p| p.chunks(1 << 16)) {
        for &x in chunk {
            a += u64::from(x);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16 | a) as u32
}

// ---------------------------------------------------------------------------------------------
// Container
// ---------------------------------------------------------------------------------------------

/// (bit offset, bit width, size in base pages) of the nine page classes
const CLASSES: [(u32, u32, u64); 9] = [(4, 1, 256), (5, 2, 128), (7, 4, 64), (11, 6, 32), (17, 7, 16), (24, 1, 8), (25, 1, 4), (26, 1, 2), (27, 1, 1)];

fn segment_size(flags: u32) -> u64 {
    let base = 0x200u64 << (flags & 0xF);
    CLASSES.iter().map(|&(at, width, pages)| base * pages * u64::from((flags >> at) & ((1 << width) - 1))).sum()
}

fn inflate(file: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let word = |o| u32_at(file, o).ok_or("the file is shorter than its header");
    if word(0)? != RSC7 {
        return Err("not a game resource (no RSC7 header)".into());
    }
    let version = word(4)?;
    if version != FRAGMENT_VERSION {
        return Err(format!("resource version {version} is not a fragment"));
    }
    let (sys, gfx) = (segment_size(word(8)?), segment_size(word(12)?));
    let body = &file[16..];
    let want = Budget::new(Limits::RESOURCE, file.len()).inflated("resource pages", sys + gfx, body.len(), DEFLATE_MAX_RATIO)?;
    let mut data = read_up_to("resource pages", flate2::read::DeflateDecoder::new(body), want)?.map_err(|e| format!("cannot decompress: {e}"))?;
    if data.len() < want {
        return Err(format!("the file holds {} of {want} declared bytes", data.len()));
    }
    let graphics = data.split_off(sys as usize);
    Ok((data, graphics))
}

fn bytes<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..at.checked_add(N)?)?.try_into().ok()
}
fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    bytes(b, at).map(u16::from_le_bytes)
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    bytes(b, at).map(u32::from_le_bytes)
}

// ---------------------------------------------------------------------------------------------
// Mark 1: the hidden block
// ---------------------------------------------------------------------------------------------

/// Offset of the lock flag in the payload of the hidden block.
const FLAG: usize = 5;

#[derive(Debug, PartialEq, Eq)]
enum Block {
    /// No block where ZModeler puts one: a game file or one written by another tool.
    Absent,
    /// The block's signature is there, but its other fixed relations do not hold.
    Damaged(&'static str),
    Flag { offset: usize, value: u8 },
}

/// ```text
/// root + 0x134, 0x138, 0x13C   u16 each: bits 0..8, 8..16 and 16.. of the block's offset
/// block + 0   a, b, a ^ 0xA0, b ^ 0x37     (a, b differ in every export)
/// block + 4   u24 payload length, u8 tag   (tag: 0x24, 0x08 and 0x02 seen)
/// block + 8   payload, every byte XORed with key = head[2] ^ head[3] ^ tag:
///             3 bytes that differ in every export, tag, 0, FLAG, thumbnail (JPEG) ...,
///             last byte: stored as b ^ 0xEE
/// ```
/// Round 3 explained the odd ends: tag and the 3 bytes are a clock value, and the key is a 4-byte
/// key slid over the payload (see `foreign::seal`). The relations checked here are the same.
fn read_block(system: &[u8]) -> Block {
    let part = |at| u16_at(system, at).map(usize::from);
    let (Some(lo), Some(mid), Some(hi)) = (part(0x134), part(0x138), part(0x13C)) else { return Block::Absent };
    let offset = lo | mid << 8 | hi << 16;
    let Some(head) = bytes::<8>(system, offset) else { return Block::Absent };
    if head[0] ^ head[2] != 0xA0 || head[1] ^ head[3] != 0x37 {
        return Block::Absent;
    }
    let len = usize::from(head[4]) | usize::from(head[5]) << 8 | usize::from(head[6]) << 16;
    let tag = head[7];
    if len < 7 {
        return Block::Damaged("too short");
    }
    let Some(payload) = system.get(offset + 8..offset + 8 + len) else { return Block::Damaged("longer than the file") };
    let key = head[2] ^ head[3] ^ tag;
    if payload[len - 1] != head[1] ^ 0xEE {
        return Block::Damaged("wrong last byte");
    }
    if payload[3] ^ key != tag || payload[4] != key {
        return Block::Damaged("wrong payload header");
    }
    Block::Flag { offset, value: payload[FLAG] ^ key }
}

// ---------------------------------------------------------------------------------------------
// Mark 2: the geometry counts
// ---------------------------------------------------------------------------------------------

struct Mem<'a> {
    system: &'a [u8],
    graphics: &'a [u8],
}

type R<T> = Result<T, String>;

impl<'a> Mem<'a> {
    /// The bytes from `ptr + add` to the end of the segment.
    fn at(&self, ptr: u64, add: usize) -> R<&'a [u8]> {
        let seg = match ptr >> 28 {
            5 => self.system,
            6 => self.graphics,
            _ => return Err(format!("bad pointer 0x{ptr:X}")),
        };
        seg.get((ptr & 0x0FFF_FFFF) as usize + add..).ok_or_else(|| format!("pointer 0x{ptr:X} leads out of the file"))
    }
    fn read<const N: usize>(&self, ptr: u64, add: usize) -> R<[u8; N]> {
        bytes(self.at(ptr, add)?, 0).ok_or_else(|| format!("structure at 0x{ptr:X} is cut off"))
    }
    fn u8(&self, ptr: u64, add: usize) -> R<u8> {
        self.read::<1>(ptr, add).map(|b| b[0])
    }
    fn u16(&self, ptr: u64, add: usize) -> R<u16> {
        self.read(ptr, add).map(u16::from_le_bytes)
    }
    fn u32(&self, ptr: u64, add: usize) -> R<u32> {
        self.read(ptr, add).map(u32::from_le_bytes)
    }
    fn ptr(&self, ptr: u64, add: usize) -> R<u64> {
        self.read(ptr, add).map(u64::from_le_bytes)
    }
}

#[derive(Default, Debug)]
struct Counts {
    total: usize,
    /// Triangle and vertex count both 0 with filled buffers.
    zeroed: usize,
    /// At least one of the two is 0 with a filled buffer.
    hidden: usize,
    /// Where they are.
    geometries: HashSet<u64>,
}

struct Walk<'a> {
    mem: &'a Mem<'a>,
    drawables: HashSet<u64>,
    steps: usize,
    counts: Counts,
}

const ROOT: u64 = 0x5000_0000;

fn count_geometries(mem: &Mem) -> R<Counts> {
    let mut w = Walk { mem, drawables: HashSet::new(), steps: 0, counts: Counts::default() };
    w.drawable(mem.ptr(ROOT, 0x30)?)?;
    w.drawable(mem.ptr(ROOT, 0xF8)?)?;
    let extra = mem.ptr(ROOT, 0x38)?;
    if extra != 0 {
        let n = mem.u32(ROOT, 0x48)? as usize;
        w.list(extra, n, Walk::drawable)?;
    }
    let physics = mem.ptr(ROOT, 0xF0)?;
    if physics != 0 {
        for at in [0x10, 0x18, 0x20] {
            let lod = mem.ptr(physics, at)?;
            if lod != 0 {
                let n = usize::from(mem.u8(lod, 0x11D)?);
                w.list(mem.ptr(lod, 0xD0)?, n, Walk::child)?;
            }
        }
    }
    Ok(w.counts)
}

impl Walk<'_> {
    fn step(&mut self) -> R<()> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err(format!("more than {MAX_STEPS} pointers"));
        }
        Ok(())
    }
    /// Call `f` for each of the `n` pointers stored at `array`.
    fn list(&mut self, array: u64, n: usize, f: fn(&mut Self, u64) -> R<()>) -> R<()> {
        for i in 0..n {
            self.step()?;
            f(self, self.mem.ptr(array, i * 8)?)?;
        }
        Ok(())
    }
    fn child(&mut self, p: u64) -> R<()> {
        self.drawable(self.mem.ptr(p, 0xA0)?)?;
        self.drawable(self.mem.ptr(p, 0xA8)?)
    }
    fn drawable(&mut self, p: u64) -> R<()> {
        if p == 0 || !self.drawables.insert(p) {
            return Ok(());
        }
        for lod in [0x50, 0x58, 0x60, 0x68] {
            let models = self.mem.ptr(p, lod)?;
            if models != 0 {
                let n = usize::from(self.mem.u16(models, 8)?);
                self.list(self.mem.ptr(models, 0)?, n, Walk::model)?;
            }
        }
        Ok(())
    }
    fn model(&mut self, p: u64) -> R<()> {
        let n = usize::from(self.mem.u16(p, 0x10)?);
        if n == 0 {
            return Ok(());
        }
        self.list(self.mem.ptr(p, 8)?, n, Walk::geometry)
    }
    fn geometry(&mut self, p: u64) -> R<()> {
        if !self.counts.geometries.insert(p) {
            return Ok(());
        }
        let m = self.mem;
        let (vertex_buffer, index_buffer) = (m.ptr(p, 0x18)?, m.ptr(p, 0x38)?);
        let (indices, triangles, vertices) = (m.u32(p, 0x58)?, m.u32(p, 0x5C)?, m.u16(p, 0x60)?);
        let buffer_vertices = m.u32(vertex_buffer, 0x18)?;
        let buffer_indices = m.u32(index_buffer, 8)?;
        let no_triangles = triangles == 0 && (indices > 0 || buffer_indices > 0);
        let no_vertices = vertices == 0 && buffer_vertices > 0;
        self.counts.total += 1;
        self.counts.zeroed += usize::from(no_triangles && no_vertices);
        self.counts.hidden += usize::from(no_triangles || no_vertices);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
