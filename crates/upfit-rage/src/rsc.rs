//! RSC7 container: 16-byte header, page flags, raw-deflate payload, virtual/physical segments.
//!
//! Layout of a `.yft/.ydr/.ytd/.ybn` file as stored on disk / in an RPF7 archive:
//!
//! ```text
//! 0x00 u32  magic   "RSC7" (0x37435352 little endian)
//! 0x04 u32  version (resource type version: 162 yft, 165 ydr, 13 ytd, 43 ybn)
//! 0x08 u32  system  (virtual) page flags
//! 0x0C u32  graphics (physical) page flags
//! 0x10 ...  raw DEFLATE stream (no zlib header) of system_size + graphics_size bytes
//! ```
//!
//! After inflating, the first `system_size` bytes are the *system* (CPU, "virtual") segment,
//! mapped at virtual address `0x5000_0000`; the remaining `graphics_size` bytes are the *graphics*
//! (GPU, "physical") segment mapped at `0x6000_0000`. Every pointer inside the resource is one
//! of those virtual addresses (or 0 for null).

use std::io::Write;

use serde::Serialize;
use upfit_limits::{read_up_to, Budget, Limits, DEFLATE_MAX_RATIO};

use crate::error::{Error, Result};

/// "RSC7" little-endian.
pub const RSC7_MAGIC: u32 = 0x3743_5352;
/// Base virtual address of the system segment.
pub const SYSTEM_BASE: u64 = 0x5000_0000;
/// Base virtual address of the graphics segment.
pub const GRAPHICS_BASE: u64 = 0x6000_0000;

/// One of the two page-flag words. Encodes the page size shift, the number of pages of each of
/// nine size classes (`base << 8` .. `base << 0`) and a version nibble in the top 4 bits.
///
/// Bit layout (LSB first):
/// * 0..=3   page shift `s`; base page size = `0x200 << s`
/// * 4       count of pages of size `base*256` (1 bit)
/// * 5..=6   count of `base*128` pages (2 bits)
/// * 7..=10  count of `base*64` pages (4 bits)
/// * 11..=16 count of `base*32` pages (6 bits)
/// * 17..=23 count of `base*16` pages (7 bits)
/// * 24      count of `base*8` pages (1 bit)
/// * 25      count of `base*4` pages (1 bit)
/// * 26      count of `base*2` pages (1 bit)
/// * 27      count of `base*1` pages (1 bit)
/// * 28..=31 4 bits of the resource version (system: high nibble, graphics: low nibble)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PageFlags(pub u32);

/// (bit offset, bit width, size multiplier) for the nine page-count fields.
const PAGE_FIELDS: [(u32, u32, u64); 9] = [
    (4, 1, 256),
    (5, 2, 128),
    (7, 4, 64),
    (11, 6, 32),
    (17, 7, 16),
    (24, 1, 8),
    (25, 1, 4),
    (26, 1, 2),
    (27, 1, 1),
];

impl PageFlags {
    /// Page shift (bits 0..=3).
    pub fn shift(self) -> u32 {
        self.0 & 0xF
    }
    /// Base page size in bytes.
    pub fn base_size(self) -> u64 {
        0x200u64 << self.shift()
    }
    /// Version nibble (bits 28..=31).
    pub fn version_nibble(self) -> u32 {
        self.0 >> 28
    }
    /// Page counts per size class, largest class first (multipliers 256,128,..,1).
    pub fn page_counts(self) -> [u32; 9] {
        let mut out = [0u32; 9];
        for (i, (off, width, _)) in PAGE_FIELDS.iter().enumerate() {
            out[i] = (self.0 >> off) & ((1 << width) - 1);
        }
        out
    }
    /// Individual page sizes in segment order (largest pages first).
    pub fn pages(self) -> Vec<u64> {
        let base = self.base_size();
        let counts = self.page_counts();
        let mut v = Vec::new();
        for (i, (_, _, mult)) in PAGE_FIELDS.iter().enumerate() {
            for _ in 0..counts[i] {
                v.push(base * mult);
            }
        }
        v
    }
    /// Total segment size in bytes.
    pub fn size(self) -> u64 {
        let base = self.base_size();
        let counts = self.page_counts();
        PAGE_FIELDS
            .iter()
            .zip(counts)
            .map(|((_, _, m), c)| base * m * c as u64)
            .sum()
    }
    /// Build flags from a shift, per-class page counts and a version nibble.
    /// Returns `None` if a count does not fit its bit field.
    pub fn from_counts(shift: u32, counts: [u32; 9], version_nibble: u32) -> Option<Self> {
        if shift > 0xF || version_nibble > 0xF {
            return None;
        }
        let mut v = shift | (version_nibble << 28);
        for (i, (off, width, _)) in PAGE_FIELDS.iter().enumerate() {
            if counts[i] >= (1 << width) {
                return None;
            }
            v |= counts[i] << off;
        }
        Some(PageFlags(v))
    }
    /// Smallest page layout that holds `len` bytes, choosing the smallest shift for which the
    /// greedy decomposition fits. Used by writers. `len == 0` gives an empty segment.
    pub fn for_size(len: u64, version_nibble: u32) -> Option<Self> {
        if len == 0 {
            return PageFlags::from_counts(0, [0; 9], version_nibble);
        }
        for shift in 0..=0xF {
            let base = 0x200u64 << shift;
            // round up to base pages, then greedily split into classes
            let mut units = len.div_ceil(base);
            let mut counts = [0u32; 9];
            for (i, (_, width, mult)) in PAGE_FIELDS.iter().enumerate() {
                let max = (1u64 << width) - 1;
                let n = (units / mult).min(max);
                counts[i] = n as u32;
                units -= n * mult;
            }
            if units == 0 {
                return PageFlags::from_counts(shift, counts, version_nibble);
            }
        }
        None
    }
}

/// The 16-byte RSC7 header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Rsc7Header {
    pub magic: u32,
    pub version: u32,
    pub system_flags: PageFlags,
    pub graphics_flags: PageFlags,
}

impl Rsc7Header {
    /// Parse the first 16 bytes.
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() < 16 {
            return Err(Error::Truncated("RSC7 header"));
        }
        let u = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let magic = u(0);
        if magic != RSC7_MAGIC {
            return Err(Error::BadMagic(magic));
        }
        Ok(Rsc7Header {
            magic,
            version: u(4),
            system_flags: PageFlags(u(8)),
            graphics_flags: PageFlags(u(12)),
        })
    }
    pub fn to_bytes(&self) -> [u8; 16] {
        let mut o = [0u8; 16];
        o[0..4].copy_from_slice(&self.magic.to_le_bytes());
        o[4..8].copy_from_slice(&self.version.to_le_bytes());
        o[8..12].copy_from_slice(&self.system_flags.0.to_le_bytes());
        o[12..16].copy_from_slice(&self.graphics_flags.0.to_le_bytes());
        o
    }
    /// Version reconstructed from the two flag nibbles (matches `version` in vanilla files).
    pub fn version_from_flags(&self) -> u32 {
        (self.system_flags.version_nibble() << 4) | self.graphics_flags.version_nibble()
    }
}

/// A decoded resource: header plus the two inflated segments.
#[derive(Clone, Debug)]
pub struct Resource {
    pub header: Rsc7Header,
    pub system: Vec<u8>,
    pub graphics: Vec<u8>,
}

impl Resource {
    /// Parse a complete RSC7 file (header + deflate payload).
    pub fn from_bytes(file: &[u8]) -> Result<Self> {
        let header = Rsc7Header::parse(file)?;
        let (sys, gfx) = (header.system_flags.size(), header.graphics_flags.size());
        // the page flags are a claim: check it before allocating
        let budget = Budget::new(Limits::RESOURCE, file.len());
        let want = budget.inflated("resource pages", sys + gfx, file.len() - 16, DEFLATE_MAX_RATIO)?;
        let sys = sys as usize;
        // Some writers pad the stream; anything past the declared segments is not read.
        let mut data = read_up_to("resource pages", flate2::read::DeflateDecoder::new(&file[16..]), want)?.map_err(|e| Error::Decompress(e.to_string()))?;
        if data.len() < want {
            return Err(Error::SizeMismatch { expected: want, got: data.len() });
        }
        let graphics = data.split_off(sys);
        Ok(Resource { header, system: data, graphics })
    }

    /// Build from an already-inflated payload (e.g. what CodeWalker's `ExtractFile` returns).
    pub fn from_decompressed(header: Rsc7Header, data: &[u8]) -> Result<Self> {
        let sys = header.system_flags.size() as usize;
        let gfx = header.graphics_flags.size() as usize;
        if data.len() < sys + gfx {
            return Err(Error::SizeMismatch { expected: sys + gfx, got: data.len() });
        }
        Ok(Resource {
            header,
            system: data[..sys].to_vec(),
            graphics: data[sys..sys + gfx].to_vec(),
        })
    }

    /// Inflated payload (system followed by graphics).
    pub fn decompressed(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(self.system.len() + self.graphics.len());
        v.extend_from_slice(&self.system);
        v.extend_from_slice(&self.graphics);
        v
    }

    /// Serialise as an RSC7 file (header + raw deflate, best compression).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.header.to_bytes().to_vec();
        let mut enc = flate2::write::DeflateEncoder::new(&mut out, flate2::Compression::best());
        // writes into a Vec cannot fail
        let _ = enc.write_all(&self.system);
        let _ = enc.write_all(&self.graphics);
        let _ = enc.finish();
        out
    }

    /// Resolve a virtual address to (segment bytes, offset).
    pub fn resolve(&self, ptr: u64) -> Option<(&[u8], usize)> {
        match ptr & 0xF000_0000 {
            0x5000_0000 => Some((&self.system, (ptr & 0x0FFF_FFFF) as usize)),
            0x6000_0000 => Some((&self.graphics, (ptr & 0x0FFF_FFFF) as usize)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_flags_roundtrip() {
        for len in [1u64, 0x200, 0x1234, 0x2_0000, 0x10_0000, 3_000_000, 17_000_000] {
            let f = PageFlags::for_size(len, 0xA).unwrap();
            assert!(f.size() >= len, "{len}");
            assert_eq!(f.version_nibble(), 0xA);
            assert_eq!(PageFlags::from_counts(f.shift(), f.page_counts(), 0xA), Some(f));
            assert_eq!(f.pages().iter().sum::<u64>(), f.size());
        }
    }
}
