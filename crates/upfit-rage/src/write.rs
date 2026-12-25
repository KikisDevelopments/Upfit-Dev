//! Writers.
//!
//! * [`Layout`] - a page packer that turns a list of blocks into RSC7 page flags + offsets,
//!   honouring the rule that no block may straddle a page boundary. Shared by future writers.
//! * [`Ytd::write`](crate::Ytd::write) - fresh layout writer for texture dictionaries.
//! * [`Ytd::write_preserving`](crate::Ytd::write_preserving) - re-emits every parsed block at
//!   its recorded address (byte-exact payload for an unmodified dictionary).

use crate::common::joaat;
use crate::error::{Error, Result};
use crate::rsc::{PageFlags, Resource, Rsc7Header, GRAPHICS_BASE, RSC7_MAGIC, SYSTEM_BASE};
use crate::texture::{Texture, TextureBase, TextureDictionary, TextureFormat, TEXTURE_SIZE};
use crate::{versions, Ytd};

/// A block to place: size and alignment (power of two).
#[derive(Clone, Copy, Debug)]
pub struct BlockReq {
    pub size: u64,
    pub align: u64,
}

/// Result of packing one segment.
#[derive(Clone, Debug)]
pub struct Layout {
    pub flags: PageFlags,
    /// Offset of each requested block within the segment (same order as the request).
    pub offsets: Vec<u64>,
    pub size: u64,
}

fn align_up(v: u64, a: u64) -> u64 {
    v.div_ceil(a) * a
}

impl Layout {
    /// Pack `blocks` into pages. If `root_first`, block 0 is placed at offset 0 of the segment.
    /// Strategy: base page `B = 0x200 << shift` with the smallest shift such that a `16*B` page
    /// holds the largest block; first-fit-decreasing into `16*B` pages (up to 127); then the
    /// least-filled pages are shrunk into the single-instance 8B/4B/2B/1B classes where they fit.
    pub fn pack(blocks: &[BlockReq], root_first: bool, version_nibble: u32) -> Result<Layout> {
        Ok(Layout::pack_with_tail(blocks, root_first, version_nibble, 0)?.0)
    }

    /// [`Layout::pack`], then room for `tail` more bytes after everything else in the segment:
    /// behind the content of the last page when they fit, else in a page added at the end.
    /// Returns the tail's offset; `tail == 0` gives exactly the plain layout.
    pub fn pack_with_tail(blocks: &[BlockReq], root_first: bool, version_nibble: u32, tail: u64) -> Result<(Layout, u64)> {
        if blocks.is_empty() {
            let flags = PageFlags::from_counts(0, [0; 9], version_nibble).ok_or(Error::Unsupported("flags".into()))?;
            if tail > 0 {
                return Err(Error::Unsupported("a tail needs a segment with content".into()));
            }
            return Ok((Layout { flags, offsets: vec![], size: 0 }, 0));
        }
        let largest = blocks.iter().map(|b| b.size).max().unwrap_or(0).max(1);
        for shift in 0..=0xF {
            let base = 0x200u64 << shift;
            let page = base * 16;
            if page < largest {
                continue;
            }
            // order: root first, then by size descending (stable)
            let mut order: Vec<usize> = (0..blocks.len()).collect();
            let rest = if root_first { 1 } else { 0 };
            order[rest..].sort_by(|&a, &b| blocks[b].size.cmp(&blocks[a].size));
            let mut used: Vec<u64> = Vec::new();
            let mut place = vec![(0usize, 0u64); blocks.len()];
            for &i in &order {
                let b = blocks[i];
                let mut done = false;
                for (p, u) in used.iter_mut().enumerate() {
                    let off = align_up(*u, b.align.max(1));
                    if off + b.size <= page {
                        place[i] = (p, off);
                        *u = off + b.size;
                        done = true;
                        break;
                    }
                }
                if !done {
                    used.push(b.size);
                    place[i] = (used.len() - 1, 0);
                }
            }
            if used.len() > 127 {
                continue;
            }
            // class multiplier per page (16 by default); shrink some pages
            let mut class = vec![16u64; used.len()];
            for c in [8u64, 4, 2, 1] {
                let cand = (0..used.len())
                    .filter(|&p| class[p] == 16 && !(root_first && p == 0) && used[p] <= c * base)
                    .max_by_key(|&p| used[p]);
                if let Some(p) = cand {
                    class[p] = c;
                }
            }
            // segment order: larger classes first, stable
            let order_of = |class: &[u64]| {
                let mut pages: Vec<usize> = (0..class.len()).collect();
                pages.sort_by(|&a, &b| class[b].cmp(&class[a]));
                pages
            };
            let mut pages = order_of(&class);
            if tail > 0 && !place_tail(&mut used, &mut class, &mut pages, base, tail, &order_of) {
                continue;
            }
            let mut page_base = vec![0u64; used.len()];
            let mut cur = 0;
            for &p in &pages {
                page_base[p] = cur;
                cur += class[p] * base;
            }
            let mut counts = [0u32; 9];
            for &c in &class {
                let idx = match c {
                    16 => 4,
                    8 => 5,
                    4 => 6,
                    2 => 7,
                    _ => 8,
                };
                counts[idx] += 1;
            }
            let flags = PageFlags::from_counts(shift, counts, version_nibble)
                .ok_or_else(|| Error::Unsupported("page counts do not fit flags".into()))?;
            let offsets = place.iter().map(|(p, o)| page_base[*p] + o).collect();
            let tail_off = match pages.last() {
                Some(&p) if tail > 0 => page_base[p] + align_up(used[p], 16),
                _ => 0,
            };
            return Ok((Layout { flags, offsets, size: cur }, tail_off));
        }
        Err(Error::Unsupported(format!("cannot page-pack blocks (largest {largest})")))
    }
}

/// Make the last page (in segment order) hold `tail` bytes after its content; false = not
/// possible with this base page size.
fn place_tail(used: &mut Vec<u64>, class: &mut Vec<u64>, pages: &mut Vec<usize>, base: u64, tail: u64, order_of: &dyn Fn(&[u64]) -> Vec<usize>) -> bool {
    loop {
        let Some(&last) = pages.last() else { return false };
        if align_up(used[last], 16) + tail <= class[last] * base {
            return true;
        }
        let free = |class: &[u64], c: u64| !class.contains(&c);
        // smallest unused page class that sorts after every page there is
        if let Some(c) = [1, 2, 4, 8].into_iter().find(|&c| c < class[last] && c * base >= tail && free(class, c)) {
            used.push(0);
            class.push(c);
        } else if let Some(c) = [2, 4, 8].into_iter().find(|&c| c > class[last] && free(class, c)) {
            class[last] = c;
        } else if class[last] < 16 && class.iter().filter(|&&c| c == 16).count() < 127 {
            class[last] = 16;
        } else {
            return false;
        }
        *pages = order_of(class);
    }
}

/// Little-endian writer into a segment buffer.
struct Seg {
    data: Vec<u8>,
}
impl Seg {
    fn put(&mut self, off: u64, bytes: &[u8]) {
        let o = off as usize;
        self.data[o..o + bytes.len()].copy_from_slice(bytes);
    }
    fn u16(&mut self, off: u64, v: u16) {
        self.put(off, &v.to_le_bytes())
    }
    fn u32(&mut self, off: u64, v: u32) {
        self.put(off, &v.to_le_bytes())
    }
    fn u64(&mut self, off: u64, v: u64) {
        self.put(off, &v.to_le_bytes())
    }
}

/// Default `grcTexture` / dictionary vtable values observed in every vanilla PC `.ytd`.
const TEXTURE_VFT: u32 = 0x4061_7568;
const TXD_VFT: u32 = 0x4057_1500;

impl Texture {
    /// New texture with vanilla defaults. `data` is the packed mip chain.
    pub fn new(name: &str, format: TextureFormat, width: u16, height: u16, levels: u8, data: Vec<u8>) -> Result<Texture> {
        let need = Texture::data_len(format, width as u32, height as u32, 1, levels as u32)
            .ok_or_else(|| Error::Unsupported(format!("texture format {}", format.name())))?;
        if need != data.len() as u64 {
            return Err(Error::invalid("Texture::new", format!("data is {} bytes, mip chain needs {need}", data.len())));
        }
        let stride = (format.level_size(width as u32, height as u32).unwrap_or(0) / height.max(1) as u64) as u16;
        let mut raw = vec![0u8; 80];
        raw[0..4].copy_from_slice(&TEXTURE_VFT.to_le_bytes());
        raw[4] = 1;
        raw[0x30] = 1; // u16 at 0x30 = 1
        raw[0x32..0x34].copy_from_slice(&0x80u16.to_le_bytes());
        // usage DIFFUSE + flags as on typical vanilla textures
        raw[0x40..0x44].copy_from_slice(&0x2000_b014u32.to_le_bytes());
        Ok(Texture {
            base: TextureBase { addr: 0, name: Some(name.to_string()), name_ptr: 0, vft: TEXTURE_VFT, usage_data: 0x2000_b014, extra_flags: 0, raw },
            width,
            height,
            depth: 1,
            stride,
            format,
            format_name: format.name(),
            levels,
            data_ptr: 0,
            data,
            raw_ext: vec![0u8; TEXTURE_SIZE - 0x50],
        })
    }

    /// Serialise the 144-byte struct with the given pointers.
    fn struct_bytes(&self, name_ptr: u64, data_ptr: u64) -> Vec<u8> {
        let mut b = vec![0u8; TEXTURE_SIZE];
        b[..80].copy_from_slice(&self.base.raw[..80]);
        b[80..].copy_from_slice(&self.raw_ext);
        let mut s = Seg { data: b };
        s.u32(0, self.base.vft);
        s.u64(0x28, name_ptr);
        s.u32(0x40, self.base.usage_data);
        s.u32(0x48, self.base.extra_flags);
        s.u16(0x50, self.width);
        s.u16(0x52, self.height);
        s.u16(0x54, self.depth);
        s.u16(0x56, self.stride);
        s.u32(0x58, self.format.0);
        s.data[0x5D] = self.levels;
        s.u64(0x70, data_ptr);
        s.data
    }
}

impl TextureDictionary {
    /// New dictionary from textures (sorted by name hash on write).
    pub fn from_textures(textures: Vec<Texture>) -> TextureDictionary {
        let mut raw = vec![0u8; 64];
        raw[0..4].copy_from_slice(&TXD_VFT.to_le_bytes());
        raw[4] = 1;
        TextureDictionary {
            addr: 0,
            file: crate::common::FileBase { vft: TXD_VFT, unknown_4: 1, pages_info_ptr: 0, pages_info: None },
            unknown_10: [0, 0, 1, 0],
            hashes: textures.iter().map(|t| joaat(t.name())).collect(),
            hashes_ptr: 0,
            hashes_capacity: textures.len() as u16,
            textures_ptr: 0,
            textures_capacity: textures.len() as u16,
            textures,
            raw,
        }
    }
}

impl Ytd {
    /// Build an `.ytd` from textures.
    pub fn from_textures(textures: Vec<Texture>) -> Result<Ytd> {
        let d = TextureDictionary::from_textures(textures);
        let bytes = write_txd(&d)?;
        Ytd::read(&bytes)
    }

    /// Serialise with a fresh page layout (textures sorted by JOAAT of the lowercase name, as
    /// the engine binary-searches the hash array). Returns a complete RSC7 file.
    pub fn write(&self) -> Result<Vec<u8>> {
        write_txd(&self.dictionary)
    }

    /// Re-emit every parsed block at its original virtual address into zeroed segments of the
    /// original sizes. For an unmodified dictionary the inflated payload is byte-identical to
    /// the source (checked over the corpus in tests); compression differs (our deflate encoder).
    pub fn write_preserving(&self) -> Result<Vec<u8>> {
        let d = &self.dictionary;
        let mut sys = Seg { data: vec![0u8; self.resource.system.len()] };
        let mut gfx = Seg { data: vec![0u8; self.resource.graphics.len()] };
        let put = |sys: &mut Seg, gfx: &mut Seg, ptr: u64, b: &[u8]| -> Result<()> {
            let off = ptr & 0x0FFF_FFFF;
            let seg = match ptr & 0xF000_0000 {
                0x5000_0000 => sys,
                0x6000_0000 => gfx,
                _ => return Err(Error::BadPointer { ptr, len: b.len(), what: "write_preserving" }),
            };
            if off as usize + b.len() > seg.data.len() {
                return Err(Error::BadPointer { ptr, len: b.len(), what: "write_preserving" });
            }
            seg.put(off, b);
            Ok(())
        };
        // dictionary
        let mut head = Seg { data: d.raw.clone() };
        head.u32(0, d.file.vft);
        head.u32(4, d.file.unknown_4);
        head.u64(8, d.file.pages_info_ptr);
        for (i, v) in d.unknown_10.iter().enumerate() {
            head.u32(0x10 + 4 * i as u64, *v);
        }
        head.u64(0x20, d.hashes_ptr);
        head.u16(0x28, d.hashes.len() as u16);
        head.u16(0x2A, d.hashes_capacity);
        head.u64(0x30, d.textures_ptr);
        head.u16(0x38, d.textures.len() as u16);
        head.u16(0x3A, d.textures_capacity);
        put(&mut sys, &mut gfx, d.addr, &head.data)?;
        if let Some(p) = &d.file.pages_info {
            put(&mut sys, &mut gfx, p.addr, &p.bytes)?;
        }
        let hb: Vec<u8> = d.hashes.iter().flat_map(|h| h.to_le_bytes()).collect();
        if d.hashes_ptr != 0 {
            put(&mut sys, &mut gfx, d.hashes_ptr, &hb)?;
        }
        let pb: Vec<u8> = d.textures.iter().flat_map(|t| t.base.addr.to_le_bytes()).collect();
        if d.textures_ptr != 0 {
            put(&mut sys, &mut gfx, d.textures_ptr, &pb)?;
        }
        for t in &d.textures {
            put(&mut sys, &mut gfx, t.base.addr, &t.struct_bytes(t.base.name_ptr, t.data_ptr))?;
            if let Some(n) = &t.base.name {
                let mut nb = n.as_bytes().to_vec();
                nb.push(0);
                put(&mut sys, &mut gfx, t.base.name_ptr, &nb)?;
            }
            if t.data_ptr != 0 {
                put(&mut sys, &mut gfx, t.data_ptr, &t.data)?;
            }
        }
        Ok(Resource { header: self.header, system: sys.data, graphics: gfx.data }.to_bytes())
    }
}

fn write_txd(d: &TextureDictionary) -> Result<Vec<u8>> {
    let n = d.textures.len();
    // sort by hash of the lowercase name
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| joaat(d.textures[i].name()));
    let hashes: Vec<u32> = order.iter().map(|&i| joaat(d.textures[i].name())).collect();
    if hashes.windows(2).any(|w| w[0] == w[1]) {
        return Err(Error::invalid("Ytd::write", "duplicate texture name hash"));
    }

    // graphics segment: one block per texture's data
    let greqs: Vec<BlockReq> = order
        .iter()
        .map(|&i| {
            let s = d.textures[i].data.len() as u64;
            BlockReq { size: s.max(1), align: s.next_power_of_two().clamp(16, 0x2000) }
        })
        .collect();
    let gl = Layout::pack(&greqs, false, versions::YTD & 0xF)?;
    let gfx_pages = gl.flags.pages().len();

    // system segment: dict, textures, pointer array, pages info, hashes, names
    let names: Vec<Vec<u8>> = order
        .iter()
        .map(|&i| {
            let mut b = d.textures[i].name().as_bytes().to_vec();
            b.push(0);
            b
        })
        .collect();
    let mut sys_pages = 1usize;
    let sl = loop {
        let mut reqs = vec![BlockReq { size: 64, align: 16 }];
        reqs.extend((0..n).map(|_| BlockReq { size: TEXTURE_SIZE as u64, align: 16 }));
        reqs.push(BlockReq { size: (8 * n).max(8) as u64, align: 16 });
        reqs.push(BlockReq { size: 16 + 8 * (sys_pages + gfx_pages) as u64, align: 16 });
        reqs.push(BlockReq { size: (4 * n).max(4) as u64, align: 16 });
        reqs.extend(names.iter().map(|b| BlockReq { size: b.len() as u64, align: 1 }));
        let l = Layout::pack(&reqs, true, versions::YTD >> 4)?;
        let pages = l.flags.pages().len();
        if pages == sys_pages {
            break l;
        }
        sys_pages = pages;
    };
    let mut sys = Seg { data: vec![0u8; sl.size as usize] };
    let mut gfx = Seg { data: vec![0u8; gl.size as usize] };
    let so = |k: usize| SYSTEM_BASE + sl.offsets[k];
    let tex_idx = |j: usize| 1 + j;
    let ptrs_idx = 1 + n;
    let pinfo_idx = 2 + n;
    let hash_idx = 3 + n;
    let name_idx = |j: usize| 4 + n + j;

    // dictionary
    let mut head = Seg { data: if d.raw.len() == 64 { d.raw.clone() } else { vec![0u8; 64] } };
    head.u32(0, if d.file.vft != 0 { d.file.vft } else { TXD_VFT });
    head.u32(4, 1);
    head.u64(8, so(pinfo_idx));
    for (i, v) in d.unknown_10.iter().enumerate() {
        head.u32(0x10 + 4 * i as u64, *v);
    }
    head.u64(0x20, so(hash_idx));
    head.u16(0x28, n as u16);
    head.u16(0x2A, n as u16);
    head.u64(0x30, so(ptrs_idx));
    head.u16(0x38, n as u16);
    head.u16(0x3A, n as u16);
    sys.put(0, &head.data);
    // pages info: counts at +8/+9, rest zero (filled at runtime)
    let pi = sl.offsets[pinfo_idx];
    sys.data[pi as usize + 8] = sys_pages as u8;
    sys.data[pi as usize + 9] = gfx_pages as u8;
    for (j, &i) in order.iter().enumerate() {
        let t = &d.textures[i];
        let data_ptr = if t.data.is_empty() { 0 } else { GRAPHICS_BASE + gl.offsets[j] };
        sys.put(sl.offsets[tex_idx(j)], &t.struct_bytes(so(name_idx(j)), data_ptr));
        sys.put(sl.offsets[name_idx(j)], &names[j]);
        sys.u64(sl.offsets[ptrs_idx] + 8 * j as u64, so(tex_idx(j)));
        sys.u32(sl.offsets[hash_idx] + 4 * j as u64, hashes[j]);
        if !t.data.is_empty() {
            gfx.put(gl.offsets[j], &t.data);
        }
    }
    let header = Rsc7Header {
        magic: RSC7_MAGIC,
        version: versions::YTD,
        system_flags: sl.flags,
        graphics_flags: gl.flags,
    };
    Ok(Resource { header, system: sys.data, graphics: gfx.data }.to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_respects_pages() {
        let reqs: Vec<BlockReq> = [174760u64, 5456, 87376, 32768, 43688, 16384, 43688, 43688, 2728, 16, 8]
            .iter()
            .map(|&s| BlockReq { size: s, align: 16 })
            .collect();
        let l = Layout::pack(&reqs, false, 0xD).unwrap();
        assert_eq!(l.flags.size(), l.size);
        let pages = l.flags.pages();
        let mut bounds = vec![];
        let mut c = 0;
        for p in &pages {
            bounds.push((c, c + p));
            c += p;
        }
        for (i, r) in reqs.iter().enumerate() {
            let o = l.offsets[i];
            assert!(bounds.iter().any(|(a, b)| o >= *a && o + r.size <= *b), "block {i} straddles");
            for (j, s) in reqs.iter().enumerate() {
                if i != j {
                    let p = l.offsets[j];
                    assert!(o + r.size <= p || p + s.size <= o, "overlap {i} {j}");
                }
            }
        }
    }

    #[test]
    fn tail_comes_last_and_fits_its_page() {
        let mut x = 7u64;
        let mut rnd = |n: u64| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) % n
        };
        let mut grown = 0;
        for _ in 0..3000 {
            let blocks: Vec<BlockReq> = (0..1 + rnd(40)).map(|_| BlockReq { size: 1 + rnd(9000), align: 16 }).collect();
            let plain = Layout::pack(&blocks, true, 0xA).unwrap();
            let (l, t) = Layout::pack_with_tail(&blocks, true, 0xA, 384).unwrap();
            assert_eq!(l.offsets[0], 0, "root stays first");
            assert_eq!(l.flags.size(), l.size);
            assert_eq!(t % 16, 0);
            let mut c = 0;
            let bounds: Vec<(u64, u64)> = l
                .flags
                .pages()
                .iter()
                .map(|p| {
                    c += p;
                    (c - p, c)
                })
                .collect();
            for (o, s) in l.offsets.iter().zip(&blocks).map(|(o, b)| (*o, b.size)).chain([(t, 384)]) {
                assert!(bounds.iter().any(|(a, b)| o >= *a && o + s <= *b), "straddles a page");
            }
            assert!(l.offsets.iter().zip(&blocks).all(|(o, b)| o + b.size <= t), "tail is last");
            grown += (l.size != plain.size) as usize;
        }
        assert!(grown > 0 && grown < 3000, "both cases exercised: {grown}");
    }

    #[test]
    fn new_ytd_roundtrip() {
        let data = vec![0x55u8; 128 + 32 + 8 + 8]; // 16x16 DXT1, 4 mips
        let t = Texture::new("Test_Tex", TextureFormat::DXT1, 16, 16, 4, data.clone()).unwrap();
        let t2 = Texture::new("other", TextureFormat::A8R8G8B8, 2, 2, 1, vec![1u8; 16]).unwrap();
        let y = Ytd::from_textures(vec![t, t2]).unwrap();
        assert_eq!(y.dictionary.textures.len(), 2);
        let tt = y.dictionary.textures.iter().find(|t| t.name() == "Test_Tex").unwrap();
        assert_eq!((tt.width, tt.height, tt.levels, tt.format), (16, 16, 4, TextureFormat::DXT1));
        assert_eq!(tt.data, data);
        let mut h = y.dictionary.hashes.clone();
        h.sort();
        assert_eq!(h, y.dictionary.hashes);
    }
}
