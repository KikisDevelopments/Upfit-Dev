//! Shared small blocks: the `pgBase` file header and its pages-info block.

use serde::Serialize;

use crate::error::Result;
use crate::reader::{RawBlock, Reader, View};

/// The 16-byte `pgBase` head present on every top-level resource object (and on bounds).
#[derive(Clone, Debug, Serialize)]
pub struct FileBase {
    pub vft: u32,
    pub unknown_4: u32,
    pub pages_info_ptr: u64,
    /// `datResourcePagesInfo`: 16 bytes + 8 per page (system + graphics). In files it holds the page
    /// counts (byte 8 = system pages, byte 9 = graphics pages) and zeroed slots the runtime fills.
    pub pages_info: Option<RawBlock>,
}

impl FileBase {
    pub fn read(r: &Reader, v: &View) -> Result<Self> {
        let pages_info_ptr = v.u64(8);
        let pages_info = if pages_info_ptr != 0 {
            let head = r.slice(pages_info_ptr, 16, "pages info")?;
            let n = head[8] as usize + head[9] as usize;
            r.opt_bytes(pages_info_ptr, 16 + 8 * n, "pages info")?
        } else {
            None
        };
        Ok(FileBase { vft: v.u32(0), unknown_4: v.u32(4), pages_info_ptr, pages_info })
    }
}

/// Jenkins one-at-a-time hash as used by RAGE ("joaat"), on lowercase ASCII.
pub fn joaat(s: &str) -> u32 {
    let mut h: u32 = 0;
    for c in s.bytes() {
        let c = c.to_ascii_lowercase() as u32;
        h = h.wrapping_add(c);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h = h.wrapping_add(h << 15);
    h
}

#[cfg(test)]
mod tests {
    #[test]
    fn joaat_police() {
        assert_eq!(super::joaat("police"), 0x79FB_B0C5);
    }
}
