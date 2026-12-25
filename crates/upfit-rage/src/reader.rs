//! Pointer-chasing reader over a [`Resource`], with block coverage tracking.
//!
//! Every struct read records `(address, length, kind)` in a block map. The block map is what a
//! byte-exact writer needs (it tells which bytes belong to which parsed block) and what the
//! coverage report uses to list the byte spans nobody parsed.

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde::Serialize;
use upfit_limits::{Budget, Limits, MIB};

use crate::error::{Error, Result};
use crate::rsc::Resource;

/// One parsed block in the resource address space.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct BlockSpan {
    pub addr: u64,
    pub len: u64,
    pub kind: &'static str,
}

/// A fixed-size view of bytes at a virtual address. Accessors take offsets relative to the start
/// of the view; the view's length is validated when it is created, so in-range constant offsets
/// cannot fail.
#[derive(Clone, Copy, Debug)]
pub struct View<'a> {
    pub addr: u64,
    pub b: &'a [u8],
}

macro_rules! le {
    ($name:ident, $t:ty, $n:expr) => {
        #[inline]
        pub fn $name(&self, o: usize) -> $t {
            let mut a = [0u8; $n];
            a.copy_from_slice(&self.b[o..o + $n]);
            <$t>::from_le_bytes(a)
        }
    };
}

impl<'a> View<'a> {
    le!(u16, u16, 2);
    le!(i16, i16, 2);
    le!(u32, u32, 4);
    le!(i32, i32, 4);
    le!(u64, u64, 8);
    le!(f32, f32, 4);
    #[inline]
    pub fn u8(&self, o: usize) -> u8 {
        self.b[o]
    }
    pub fn vec3(&self, o: usize) -> [f32; 3] {
        [self.f32(o), self.f32(o + 4), self.f32(o + 8)]
    }
    pub fn vec4(&self, o: usize) -> [f32; 4] {
        [self.f32(o), self.f32(o + 4), self.f32(o + 8), self.f32(o + 12)]
    }
    pub fn mat4(&self, o: usize) -> [[f32; 4]; 4] {
        [self.vec4(o), self.vec4(o + 16), self.vec4(o + 32), self.vec4(o + 48)]
    }
    pub fn bytes(&self, o: usize, n: usize) -> &'a [u8] {
        &self.b[o..o + n]
    }
    pub fn len(&self) -> usize {
        self.b.len()
    }
    pub fn is_empty(&self) -> bool {
        self.b.is_empty()
    }
}

/// Reader over an inflated resource.
pub struct Reader<'a> {
    pub res: &'a Resource,
    spans: RefCell<Vec<BlockSpan>>,
    budget: Budget,
}

/// Everything read from one resource may add up to this many times its inflated size (blocks may
/// be shared, so real files read some bytes several times) ...
const READ_RATIO: u64 = 16;
/// ... or to this much for small ones.
const READ_FLOOR: u64 = 64 * MIB;
/// Charged per struct, string or array on top of its bytes, so that empty and tiny reads count.
const READ_COST: u64 = 64;

impl<'a> Reader<'a> {
    pub fn new(res: &'a Resource) -> Self {
        let size = res.system.len() + res.graphics.len();
        let l = Limits { single_alloc: Limits::RESOURCE.single_alloc, total: u64::MAX, ratio: READ_RATIO, floor: READ_FLOOR };
        Reader { res, spans: RefCell::new(Vec::new()), budget: Budget::new(l, size) }
    }

    /// Account for `bytes` more of parsed data. Pointers may form cycles or name one block many
    /// times; the sum of all reads is what ends such a file with an error.
    pub(crate) fn charge(&self, bytes: u64) -> Result<()> {
        Ok(self.budget.charge("resource blocks (repeated or cyclic pointers)", bytes.saturating_add(READ_COST))?)
    }

    /// Bytes charged so far (corpus measurements).
    pub fn charged(&self) -> u64 {
        self.budget.used()
    }

    /// Raw bytes at a pointer, without recording coverage.
    pub fn slice(&self, ptr: u64, len: usize, what: &'static str) -> Result<&'a [u8]> {
        let bad = || Error::BadPointer { ptr, len, what };
        let (seg, off) = self.res.resolve(ptr).ok_or_else(bad)?;
        let end = off.checked_add(len).ok_or_else(bad)?;
        seg.get(off..end).ok_or_else(bad)
    }

    /// A view of `len` bytes at `ptr`, recorded in the block map as `what`.
    pub fn view(&self, ptr: u64, len: usize, what: &'static str) -> Result<View<'a>> {
        let b = self.slice(ptr, len, what)?;
        self.charge(len as u64)?;
        self.mark(ptr, len as u64, what);
        Ok(View { addr: ptr, b })
    }

    /// Bytes at a pointer, recorded in the block map.
    pub fn bytes(&self, ptr: u64, len: usize, what: &'static str) -> Result<Vec<u8>> {
        Ok(self.view(ptr, len, what)?.b.to_vec())
    }

    /// Record a span as parsed.
    pub fn mark(&self, addr: u64, len: u64, kind: &'static str) {
        if len > 0 {
            self.spans.borrow_mut().push(BlockSpan { addr, len, kind });
        }
    }

    /// NUL-terminated string at `ptr` (null pointer -> `None`).
    pub fn cstring(&self, ptr: u64, what: &'static str) -> Result<Option<String>> {
        if ptr == 0 {
            return Ok(None);
        }
        let (seg, off) =
            self.res.resolve(ptr).ok_or(Error::BadPointer { ptr, len: 1, what })?;
        let tail = seg.get(off..).ok_or(Error::BadPointer { ptr, len: 1, what })?;
        let n = tail
            .iter()
            .position(|&c| c == 0)
            .ok_or(Error::BadPointer { ptr, len: tail.len(), what })?;
        self.charge(n as u64)?;
        self.mark(ptr, n as u64 + 1, what);
        Ok(Some(String::from_utf8_lossy(&tail[..n]).into_owned()))
    }

    pub fn u16s(&self, ptr: u64, n: usize, what: &'static str) -> Result<Vec<u16>> {
        if ptr == 0 || n == 0 {
            return Ok(Vec::new());
        }
        let v = self.view(ptr, n * 2, what)?;
        Ok((0..n).map(|i| v.u16(i * 2)).collect())
    }
    pub fn i16s(&self, ptr: u64, n: usize, what: &'static str) -> Result<Vec<i16>> {
        if ptr == 0 || n == 0 {
            return Ok(Vec::new());
        }
        let v = self.view(ptr, n * 2, what)?;
        Ok((0..n).map(|i| v.i16(i * 2)).collect())
    }
    pub fn u32s(&self, ptr: u64, n: usize, what: &'static str) -> Result<Vec<u32>> {
        if ptr == 0 || n == 0 {
            return Ok(Vec::new());
        }
        let v = self.view(ptr, n * 4, what)?;
        Ok((0..n).map(|i| v.u32(i * 4)).collect())
    }
    pub fn u64s(&self, ptr: u64, n: usize, what: &'static str) -> Result<Vec<u64>> {
        if ptr == 0 || n == 0 {
            return Ok(Vec::new());
        }
        let v = self.view(ptr, n * 8, what)?;
        Ok((0..n).map(|i| v.u64(i * 8)).collect())
    }
    pub fn f32s(&self, ptr: u64, n: usize, what: &'static str) -> Result<Vec<f32>> {
        if ptr == 0 || n == 0 {
            return Ok(Vec::new());
        }
        let v = self.view(ptr, n * 4, what)?;
        Ok((0..n).map(|i| v.f32(i * 4)).collect())
    }
    pub fn vec4s(&self, ptr: u64, n: usize, what: &'static str) -> Result<Vec<[f32; 4]>> {
        if ptr == 0 || n == 0 {
            return Ok(Vec::new());
        }
        let v = self.view(ptr, n * 16, what)?;
        Ok((0..n).map(|i| v.vec4(i * 16)).collect())
    }
    pub fn mat4s(&self, ptr: u64, n: usize, what: &'static str) -> Result<Vec<[[f32; 4]; 4]>> {
        if ptr == 0 || n == 0 {
            return Ok(Vec::new());
        }
        let v = self.view(ptr, n * 64, what)?;
        Ok((0..n).map(|i| v.mat4(i * 64)).collect())
    }

    /// Optional raw block: null pointer -> `None`.
    pub fn opt_bytes(&self, ptr: u64, len: usize, what: &'static str) -> Result<Option<RawBlock>> {
        if ptr == 0 {
            return Ok(None);
        }
        Ok(Some(RawBlock { addr: ptr, bytes: self.bytes(ptr, len, what)? }))
    }

    /// All recorded spans (unsorted, may overlap where blocks are shared).
    pub fn spans(&self) -> Vec<BlockSpan> {
        self.spans.borrow().clone()
    }

    /// Coverage of the two segments by parsed blocks.
    pub fn coverage(&self) -> Coverage {
        coverage_from_spans(self.res, &self.spans.borrow())
    }
}

/// Coverage of a resource's segments by a set of parsed spans.
pub fn coverage_from_spans(res: &Resource, spans: &[BlockSpan]) -> Coverage {
    {
        let mut by_kind: BTreeMap<&'static str, u64> = BTreeMap::new();
        for s in spans.iter() {
            *by_kind.entry(s.kind).or_default() += s.len;
        }
        let seg = |base: u64, size: usize| {
            let mut iv: Vec<(u64, u64)> = spans
                .iter()
                .filter(|s| s.addr & 0xF000_0000 == base)
                .map(|s| {
                    let a = s.addr & 0x0FFF_FFFF;
                    (a, a + s.len)
                })
                .collect();
            iv.sort();
            let mut covered = 0u64;
            let mut gaps = Vec::new();
            let mut cur = 0u64;
            for (a, b) in iv {
                if a > cur {
                    gaps.push((cur, a));
                }
                if b > cur {
                    covered += b - a.max(cur);
                    cur = b;
                }
            }
            if (cur as usize) < size {
                gaps.push((cur, size as u64));
            }
            SegmentCoverage { size: size as u64, covered, gaps }
        };
        Coverage {
            system: seg(0x5000_0000, res.system.len()),
            graphics: seg(0x6000_0000, res.graphics.len()),
            bytes_by_kind: by_kind.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        }
    }
}

/// Opaque bytes preserved for the writer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RawBlock {
    pub addr: u64,
    #[serde(serialize_with = "ser_len")]
    pub bytes: Vec<u8>,
}

pub(crate) fn ser_len<S: serde::Serializer>(v: &[u8], s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str(&format!("<{} bytes>", v.len()))
}

/// Coverage of one segment.
#[derive(Clone, Debug, Serialize)]
pub struct SegmentCoverage {
    pub size: u64,
    pub covered: u64,
    /// Uncovered `[start, end)` offsets within the segment.
    pub gaps: Vec<(u64, u64)>,
}

impl SegmentCoverage {
    /// Bytes in gaps that are not all zero (zero gaps are padding).
    pub fn nonzero_gap_bytes(&self, seg: &[u8]) -> u64 {
        self.gaps
            .iter()
            .filter(|(a, b)| seg[*a as usize..*b as usize].iter().any(|&x| x != 0 && x != 0xCD))
            .map(|(a, b)| b - a)
            .sum()
    }
}

/// Coverage of a whole resource.
#[derive(Clone, Debug, Serialize)]
pub struct Coverage {
    pub system: SegmentCoverage,
    pub graphics: SegmentCoverage,
    pub bytes_by_kind: Vec<(String, u64)>,
}
