//! Block graph of a parsed resource and the `.yft` writers built on it.
//!
//! A RAGE resource is a set of blocks (structs, arrays, strings, vertex data, ...) that point
//! at each other with virtual addresses. [`BlockGraph::from_fragment`] walks a `.yft` with the
//! same struct knowledge as the reader and records for
//! every block its address, length and the offsets of the pointer fields inside it. Blocks
//! that overlap or nest (shared skeletons, parameter blocks with inline data, ...) are merged,
//! so every block is an independent, contiguous unit that can be moved.
//!
//! * [`crate::Yft::write_preserving`] puts every block back at its recorded address and carries
//!   the spans the reader does not understand as raw bytes: byte-exact inflated payload.
//! * [`crate::Yft::write`] packs the blocks into fresh pages ([`crate::write::Layout`]), root
//!   first, rewrites the pages-info blocks and relocates every pointer field: a new layout.
//!
//! Clean-room: written from our own reader structs; no third-party code.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::error::{Error, Result};
use crate::rsc::{Resource, Rsc7Header, GRAPHICS_BASE, RSC7_MAGIC, SYSTEM_BASE};
use crate::write::{BlockReq, Layout};
use crate::Texture;

/// One movable block.
#[derive(Clone, Debug)]
pub struct GBlock {
    /// Address in the source resource.
    pub addr: u64,
    pub len: u64,
    /// Kind of the first struct registered at this address (diagnostics).
    pub kind: &'static str,
    /// Offsets (within the block) of u64 pointer fields.
    pub ptrs: Vec<u64>,
    /// Byte alignment required when re-packing.
    pub align: u64,
    /// True for struct blocks (scanned for unknown pointers), false for data arrays/strings.
    pub is_struct: bool,
}

impl GBlock {
    pub fn end(&self) -> u64 {
        self.addr + self.len
    }
    fn is_system(&self) -> bool {
        self.addr & 0xF000_0000 == SYSTEM_BASE
    }
}

/// The blocks of a resource, sorted by address, non-overlapping.
#[derive(Clone, Debug, Default)]
pub struct BlockGraph {
    pub blocks: Vec<GBlock>,
    /// Content the walker knows exists but cannot relocate (e.g. EnvironmentCloth sim data).
    pub unsupported: Vec<String>,
    /// Source addresses of every drawable (`rmcDrawable` / `fragDrawable`) walked, in walk order.
    pub drawables: Vec<u64>,
}

struct Walker<'a> {
    res: &'a Resource,
    /// Reads textures; its budget also bounds the whole walk.
    r: crate::reader::Reader<'a>,
    raw: Vec<GBlock>,
    seen: HashSet<(u64, &'static str)>,
    unsupported: Vec<String>,
    drawables: Vec<u64>,
}

fn is_ptr(v: u64) -> bool {
    matches!(v & 0xFFFF_FFFF_F000_0000, 0x5000_0000 | 0x6000_0000)
}

impl<'a> Walker<'a> {
    fn slice(&self, p: u64, n: usize) -> Result<&'a [u8]> {
        let bad = || Error::BadPointer { ptr: p, len: n, what: "graph walk" };
        let (seg, off) = self.res.resolve(p).ok_or_else(bad)?;
        seg.get(off..off + n).ok_or_else(bad)
    }
    fn u8(&self, p: u64) -> Result<u8> {
        Ok(self.slice(p, 1)?[0])
    }
    fn u16(&self, p: u64) -> Result<u16> {
        let b = self.slice(p, 2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&self, p: u64) -> Result<u32> {
        let b = self.slice(p, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&self, p: u64) -> Result<u64> {
        let b = self.slice(p, 8)?;
        Ok(u64::from_le_bytes(b.try_into().unwrap()))
    }

    /// Register a block. Returns false if this (addr, kind) was already walked.
    fn blk(&mut self, addr: u64, len: u64, kind: &'static str, ptrs: &[u64]) -> Result<bool> {
        if addr == 0 || len == 0 {
            return Ok(false);
        }
        self.slice(addr, len as usize)?;
        self.r.charge(8 * ptrs.len() as u64)?;
        if !self.seen.insert((addr, kind)) {
            return Ok(false);
        }
        self.raw.push(GBlock { addr, len, kind, ptrs: ptrs.to_vec(), align: 16, is_struct: true });
        Ok(true)
    }
    /// Data array (no pointers, not scanned).
    fn data(&mut self, addr: u64, len: u64, kind: &'static str) -> Result<()> {
        if self.blk(addr, len, kind, &[])? {
            self.raw.last_mut().unwrap().is_struct = false;
        }
        Ok(())
    }
    /// Array of `n` pointers (every slot is a pointer field).
    fn ptr_array(&mut self, addr: u64, n: usize, kind: &'static str) -> Result<Vec<u64>> {
        if addr == 0 || n == 0 {
            return Ok(Vec::new());
        }
        // the count is only a claim until the array is known to be inside the resource
        self.slice(addr, 8 * n)?;
        let offs: Vec<u64> = (0..n as u64).map(|i| i * 8).collect();
        self.blk(addr, 8 * n as u64, kind, &offs)?;
        if let Some(b) = self.raw.last_mut() {
            if b.addr == addr && b.kind == kind {
                b.is_struct = false;
            }
        }
        (0..n as u64).map(|i| self.u64(addr + 8 * i)).collect()
    }
    fn cstring(&mut self, p: u64) -> Result<()> {
        if p == 0 {
            return Ok(());
        }
        let (seg, off) = self.res.resolve(p).ok_or(Error::BadPointer { ptr: p, len: 1, what: "string" })?;
        let n = seg
            .get(off..)
            .and_then(|t| t.iter().position(|&c| c == 0))
            .ok_or(Error::BadPointer { ptr: p, len: 1, what: "string" })?;
        self.r.charge(n as u64)?;
        if self.blk(p, n as u64 + 1, "string", &[])? {
            let b = self.raw.last_mut().unwrap();
            b.align = 1;
            b.is_struct = false;
        }
        Ok(())
    }
    fn pages_info(&mut self, pp: u64) -> Result<()> {
        if pp == 0 {
            return Ok(());
        }
        let h = self.slice(pp, 16)?;
        let n = h[8] as u64 + h[9] as u64;
        self.data(pp, 16 + 8 * n, "pages info")
    }

    // ----------------------------------------------------------------- fragment
    fn fragment(&mut self, p: u64) -> Result<()> {
        self.blk(p, 304, "Fragment", &[0x08, 0x30, 0x38, 0x40, 0x58, 0x60, 0xA8, 0xE0, 0xF0, 0xF8, 0x110, 0x120])?;
        self.pages_info(self.u64(p + 8)?)?;
        self.frag_drawable(self.u64(p + 0x30)?)?;
        let n = self.u32(p + 0x48)? as usize;
        for d in self.ptr_array(self.u64(p + 0x38)?, n, "frag drawable array")? {
            self.frag_drawable(d)?;
        }
        for s in self.ptr_array(self.u64(p + 0x40)?, n, "frag drawable names")? {
            self.cstring(s)?;
        }
        self.cstring(self.u64(p + 0x58)?)?;
        let cl = self.u64(p + 0x60)?;
        let cn = self.u16(p + 0x68)? as usize;
        if cl != 0 && cn > 0 {
            self.ptr_array(cl, cn, "cloth pointers")?;
            self.unsupported.push(format!("{cn} EnvironmentCloth (cloth simulation data not parsed)"));
        }
        let bt = self.u64(p + 0xA8)?;
        if bt != 0 {
            let n = self.u8(bt + 0x10)? as u64;
            self.data(bt, 32 + 48 * n, "frag bone transforms")?;
        }
        let gwn = self.u8(p + 0xD9)? as usize;
        for g in self.ptr_array(self.u64(p + 0xE0)?, gwn, "glass window pointers")? {
            self.blk(g, 112, "FragGlassWindow", &[])?;
        }
        self.lod_group(self.u64(p + 0xF0)?)?;
        self.frag_drawable(self.u64(p + 0xF8)?)?;
        let lp = self.u64(p + 0x110)?;
        let ln = self.u16(p + 0x118)? as u64;
        self.blk(lp, 168 * ln, "LightAttr", &[])?;
        let vg = self.u64(p + 0x120)?;
        if vg != 0 {
            let total = self.u32(vg + 8)? as u64;
            self.data(vg, total, "VehicleGlassWindows")?;
        }
        Ok(())
    }

    fn drawable_base(&mut self, p: u64) -> Result<()> {
        self.pages_info(self.u64(p + 8)?)?;
        self.shader_group(self.u64(p + 0x10)?)?;
        self.skeleton(self.u64(p + 0x18)?)?;
        for o in [0x50u64, 0x58, 0x60, 0x68] {
            self.lod_models(self.u64(p + o)?)?;
        }
        self.joints(self.u64(p + 0x90)?)?;
        Ok(())
    }

    fn frag_drawable(&mut self, p: u64) -> Result<()> {
        if p == 0 {
            return Ok(());
        }
        let ptrs = [0x08, 0x10, 0x18, 0x50, 0x58, 0x60, 0x68, 0x90, 0xA0, 0xF0, 0xF8, 0x108, 0x130];
        if !self.blk(p, 336, "FragDrawable", &ptrs)? {
            return Ok(());
        }
        self.drawables.push(p);
        self.drawable_base(p)?;
        self.bound(self.u64(p + 0xF0)?, 0)?;
        let n = self.u16(p + 0x100)? as u64;
        let cap = self.u16(p + 0x102)? as u64;
        self.data(self.u64(p + 0xF8)?, 8 * n, "frag matrix ids")?;
        self.data(self.u64(p + 0x108)?, 64 * cap, "frag matrices")?;
        self.cstring(self.u64(p + 0x130)?)?;
        Ok(())
    }

    // ----------------------------------------------------------------- shaders
    fn shader_group(&mut self, p: u64) -> Result<()> {
        if p == 0 || !self.blk(p, 64, "ShaderGroup", &[0x08, 0x10])? {
            return Ok(());
        }
        self.txd(self.u64(p + 8)?)?;
        let n = self.u16(p + 0x18)? as usize;
        for s in self.ptr_array(self.u64(p + 0x10)?, n, "shader pointers")? {
            self.shader(s)?;
        }
        Ok(())
    }

    fn shader(&mut self, p: u64) -> Result<()> {
        if p == 0 || !self.blk(p, 48, "Shader", &[0x00])? {
            return Ok(());
        }
        let pp = self.u64(p)?;
        let count = self.u8(p + 0x10)? as u64;
        if pp == 0 || count == 0 {
            return Ok(());
        }
        let mut data_len = 0;
        let mut texs = Vec::new();
        for i in 0..count {
            let t = self.u8(pp + 16 * i)? as u64;
            data_len += 16 * t;
            if t == 0 {
                texs.push(self.u64(pp + 16 * i + 8)?);
            }
        }
        let offs: Vec<u64> = (0..count).map(|i| 16 * i + 8).collect();
        // The parameter block is followed by a zeroed reserve the engine fills at run time:
        // block = 32 + 20*count + data, then 4 x ParameterDataSize (shader +0x16, = that size
        // padded to 16). Every vanilla shader (25,073/25,073) keeps [20*count+data, end) zero and
        // nothing else there; packing another block into it crashes the game.
        let base = count * 20 + data_len + 32;
        let pdsize = self.u16(p + 0x16)? as u64;
        let full = base + 4 * pdsize;
        let len = if dev_switch("UPFIT_WRITER_NO_PARAM_RESERVE") {
            count * 20 + data_len
        } else if pdsize >= base && pdsize <= base + 15 && self.slice(pp, full as usize).is_ok() {
            full
        } else if self.slice(pp, base as usize).is_ok() {
            base
        } else {
            count * 20 + data_len
        };
        self.blk(pp, len, "shader params", &offs)?;
        for t in texs {
            if t != 0 && self.blk(t, 80, "TextureBase", &[0x28])? {
                self.cstring(self.u64(t + 0x28)?)?;
            }
        }
        Ok(())
    }

    fn txd(&mut self, p: u64) -> Result<()> {
        if p == 0 || !self.blk(p, 64, "TextureDictionary", &[0x08, 0x20, 0x30])? {
            return Ok(());
        }
        self.pages_info(self.u64(p + 8)?)?;
        let hn = self.u16(p + 0x28)? as u64;
        self.data(self.u64(p + 0x20)?, 4 * hn, "txd hashes")?;
        let tn = self.u16(p + 0x38)? as usize;
        let tcap = self.u16(p + 0x3A)? as usize;
        let ptrs = self.ptr_array(self.u64(p + 0x30)?, tn.max(tcap), "txd texture pointers")?;
        // Texture data lengths follow the reader's rules (format, stride quirks).
        for t in ptrs.into_iter().take(tn) {
            if t == 0 || !self.blk(t, 144, "Texture", &[0x28, 0x70])? {
                continue;
            }
            self.cstring(self.u64(t + 0x28)?)?;
            let tex = Texture::read(&self.r, t)?;
            if tex.data_ptr != 0 {
                self.data(tex.data_ptr, tex.data.len() as u64, "texture data")?;
            }
        }
        Ok(())
    }

    // ----------------------------------------------------------------- skeleton
    fn skeleton(&mut self, p: u64) -> Result<()> {
        if p == 0 || !self.blk(p, 112, "Skeleton", &[0x10, 0x20, 0x28, 0x30, 0x38, 0x40])? {
            return Ok(());
        }
        let cap = self.u16(p + 0x18)? as usize;
        let n = self.u16(p + 0x5E)? as u64;
        let cn = self.u16(p + 0x60)? as u64;
        for mut e in self.ptr_array(self.u64(p + 0x10)?, cap, "bone tag slots")? {
            // an entry already walked has a walked tail: shared chains and cycles end here
            while e != 0 && self.blk(e, 16, "BoneTag", &[8])? {
                e = self.u64(e + 8)?;
            }
        }
        let bp = self.u64(p + 0x20)?;
        if bp != 0 {
            let offs: Vec<u64> = (0..n).map(|i| 16 + 80 * i + 0x38).collect();
            self.blk(bp.wrapping_sub(16), 16 + 80 * n, "bones", &offs)?;
            for i in 0..n {
                self.cstring(self.u64(bp + 80 * i + 0x38)?)?;
            }
        }
        self.data(self.u64(p + 0x28)?, 64 * n, "bone inverse transforms")?;
        self.data(self.u64(p + 0x30)?, 64 * n, "bone transforms")?;
        self.data(self.u64(p + 0x38)?, 2 * n, "bone parent indices")?;
        self.data(self.u64(p + 0x40)?, 2 * cn, "bone child indices")?;
        Ok(())
    }

    fn joints(&mut self, p: u64) -> Result<()> {
        if p == 0 || !self.blk(p, 64, "Joints", &[0x10, 0x18])? {
            return Ok(());
        }
        let rc = self.u16(p + 0x30)? as u64;
        let tc = self.u16(p + 0x32)? as u64;
        self.blk(self.u64(p + 0x10)?, 192 * rc, "JointRotationLimit", &[])?;
        self.blk(self.u64(p + 0x18)?, 64 * tc, "JointTranslationLimit", &[])?;
        Ok(())
    }

    // ----------------------------------------------------------------- models
    fn lod_models(&mut self, p: u64) -> Result<()> {
        if p == 0 || !self.blk(p, 16, "LodModels", &[0x00])? {
            return Ok(());
        }
        let n = self.u16(p + 8)? as usize;
        let cap = self.u16(p + 10)? as usize;
        let ms = self.ptr_array(self.u64(p)?, n.max(cap), "model pointers")?;
        for m in ms.into_iter().take(n) {
            self.model(m)?;
        }
        Ok(())
    }

    fn model(&mut self, p: u64) -> Result<()> {
        if p == 0 || !self.blk(p, 48, "Model", &[0x08, 0x18, 0x20])? {
            return Ok(());
        }
        let n = self.u16(p + 0x10)? as u64;
        let naabb = if n > 1 { n + 1 } else { n };
        self.data(self.u64(p + 0x18)?, 32 * naabb, "model aabbs")?;
        self.data(self.u64(p + 0x20)?, 2 * n, "model shader mapping")?;
        for g in self.ptr_array(self.u64(p + 8)?, n as usize, "geometry pointers")? {
            self.geometry(g)?;
        }
        Ok(())
    }

    fn geometry(&mut self, p: u64) -> Result<()> {
        if p == 0 || !self.blk(p, 152, "Geometry", &[0x18, 0x38, 0x68, 0x78])? {
            return Ok(());
        }
        let bn = self.u16(p + 0x72)? as u64;
        self.data(self.u64(p + 0x68)?, 2 * bn, "geometry bone ids")?;
        let vb = self.u64(p + 0x18)?;
        if vb != 0 && self.blk(vb, 128, "VertexBuffer", &[0x10, 0x20, 0x30])? {
            let stride = self.u16(vb + 8)? as u64;
            let count = self.u32(vb + 0x18)? as u64;
            let d1 = self.u64(vb + 0x10)?;
            let d2 = self.u64(vb + 0x20)?;
            let dp = if d1 != 0 { d1 } else { d2 };
            self.data(dp, stride * count, "vertex data")?;
            self.data(self.u64(vb + 0x30)?, 16, "VertexDecl")?;
        }
        let ib = self.u64(p + 0x38)?;
        if ib != 0 && self.blk(ib, 96, "IndexBuffer", &[0x10])? {
            let count = self.u32(ib + 8)? as u64;
            self.data(self.u64(ib + 0x10)?, 2 * count, "index data")?;
        }
        Ok(())
    }

    // ----------------------------------------------------------------- bounds
    fn bound(&mut self, p: u64, depth: u32) -> Result<()> {
        if p == 0 {
            return Ok(());
        }
        upfit_limits::check_depth("composite bounds", depth as usize, upfit_limits::MAX_BOUND_DEPTH)?;
        let ty = self.u8(p + 0x10)?;
        let bt = crate::bounds::BoundType::from_u8(ty);
        let size = bt.block_size().ok_or_else(|| Error::Unsupported(format!("bound type {ty}")))? as u64;
        let mut ptrs = vec![0x08u64];
        match ty {
            4 | 8 => ptrs.extend([0x78, 0x88, 0xB0, 0xB8, 0xC0, 0xC8, 0xF0, 0xF8, 0x118]),
            10 => ptrs.extend([0x70, 0x78, 0x80, 0x88, 0x90, 0x98, 0xA8]),
            _ => {}
        }
        if ty == 8 && self.u64(p + 0x130)? > 0xFFFF {
            ptrs.push(0x130);
        }
        if !self.blk(p, size, "Bound", &ptrs)? {
            return Ok(());
        }
        self.pages_info(self.u64(p + 8)?)?;
        match ty {
            4 | 8 => {
                let shrunk_n = self.u32(p + 0x84)? as u64;
                let nverts = self.u32(p + 0xD0)? as u64;
                let npolys = self.u32(p + 0xD4)? as u64;
                let nmats = self.u8(p + 0x120)? as u64;
                let nmatcols = self.u8(p + 0x121)? as u64;
                self.data(self.u64(p + 0x78)?, 6 * shrunk_n, "bound shrunk vertices")?;
                self.data(self.u64(p + 0x88)?, 16 * npolys, "bound polygons")?;
                self.data(self.u64(p + 0xB0)?, 6 * nverts, "bound vertices")?;
                self.data(self.u64(p + 0xB8)?, 4 * nverts, "bound vertex colours")?;
                let op = self.u64(p + 0xC0)?;
                if op != 0 {
                    self.data(op, 32, "bound octant counts")?;
                    let ip = self.u64(p + 0xC8)?;
                    let items = self.ptr_array(ip, 8, "bound octant pointers")?;
                    for (i, it) in items.into_iter().enumerate() {
                        let c = self.u32(op + 4 * i as u64)? as u64;
                        self.data(it, 4 * c, "bound octant items")?;
                    }
                }
                let mp = self.u64(p + 0xF0)?;
                if mp != 0 {
                    let n = if self.slice(mp, 8 * nmats.max(4) as usize).is_ok() { nmats.max(4) } else { nmats };
                    self.data(mp, 8 * n, "bound materials")?;
                }
                self.data(self.u64(p + 0xF8)?, 4 * nmatcols, "bound material colours")?;
                self.data(self.u64(p + 0x118)?, npolys, "bound polygon material indices")?;
                if ty == 8 {
                    let bp = self.u64(p + 0x130)?;
                    if bp > 0xFFFF {
                        self.bvh(bp)?;
                    }
                }
            }
            10 => {
                let n = self.u16(p + 0xA0)? as u64;
                let ch = self.ptr_array(self.u64(p + 0x70)?, n as usize, "composite children")?;
                self.data(self.u64(p + 0x78)?, 64 * n, "composite transforms1")?;
                self.data(self.u64(p + 0x80)?, 64 * n, "composite transforms2")?;
                self.data(self.u64(p + 0x88)?, 32 * n, "composite aabbs")?;
                self.data(self.u64(p + 0x90)?, 8 * n, "composite flags1")?;
                self.data(self.u64(p + 0x98)?, 8 * n, "composite flags2")?;
                for c in ch {
                    self.bound(c, depth + 1)?;
                }
                self.bvh(self.u64(p + 0xA8)?)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn bvh(&mut self, p: u64) -> Result<()> {
        if p == 0 || !self.blk(p, 128, "Bvh", &[0x00, 0x70])? {
            return Ok(());
        }
        let cap = self.u32(p + 12)? as u64;
        let tc = self.u16(p + 0x78)? as u64;
        self.data(self.u64(p)?, 16 * cap, "bvh nodes")?;
        self.data(self.u64(p + 0x70)?, 16 * tc, "bvh trees")?;
        Ok(())
    }

    // ----------------------------------------------------------------- physics
    fn lod_group(&mut self, p: u64) -> Result<()> {
        if p == 0 || !self.blk(p, 48, "PhysicsLodGroup", &[0x10, 0x18, 0x20])? {
            return Ok(());
        }
        for o in [0x10u64, 0x18, 0x20] {
            self.phys_lod(self.u64(p + o)?)?;
        }
        Ok(())
    }

    fn archetype(&mut self, p: u64) -> Result<()> {
        if p == 0 || !self.blk(p, 224, "PhysArchetype", &[0x18, 0x20])? {
            return Ok(());
        }
        self.cstring(self.u64(p + 0x18)?)?;
        self.bound(self.u64(p + 0x20)?, 0)
    }

    fn phys_lod(&mut self, p: u64) -> Result<()> {
        let ptrs = [0x20, 0x28, 0xC0, 0xC8, 0xD0, 0xD8, 0xE0, 0xE8, 0xF0, 0xF8, 0x100, 0x108, 0x110];
        if p == 0 || !self.blk(p, 304, "PhysicsLod", &ptrs)? {
            return Ok(());
        }
        let gn = self.u8(p + 0x11A)? as usize;
        let cn = self.u8(p + 0x11D)? as usize;
        let d1n = self.u8(p + 0x118)? as u64;
        let d2n = self.u8(p + 0x119)? as u64;
        for g in self.ptr_array(self.u64(p + 0xC8)?, gn, "phys group pointers")? {
            self.blk(g, 176, "PhysGroup", &[])?;
        }
        let gnp = self.u64(p + 0xC0)?;
        if gnp != 0 {
            let offs: Vec<u64> = (0..gn as u64).map(|i| 8 * i).collect();
            if self.blk(gnp, 8 * gn as u64 + 8, "phys group names", &offs)? {
                self.raw.last_mut().unwrap().is_struct = false;
            }
            // vanilla points into each group's inline name (+0x80, merged with the group);
            // ZModeler points at separate strings that must move with the table
            for i in 0..gn as u64 {
                let s = self.u64(gnp + 8 * i)?;
                if is_ptr(s) {
                    self.cstring(s)?;
                }
            }
        }
        for c in self.ptr_array(self.u64(p + 0xD0)?, cn, "phys child pointers")? {
            if c == 0 || !self.blk(c, 256, "PhysChild", &[0xA0, 0xA8, 0xB0])? {
                continue;
            }
            self.frag_drawable(self.u64(c + 0xA0)?)?;
            self.frag_drawable(self.u64(c + 0xA8)?)?;
            self.blk(self.u64(c + 0xB0)?, 48, "evtSet", &[])?;
        }
        self.archetype(self.u64(p + 0xD8)?)?;
        self.archetype(self.u64(p + 0xE0)?)?;
        self.bound(self.u64(p + 0xE8)?, 0)?;
        self.data(self.u64(p + 0x28)?, 4 * cn as u64, "children unk floats")?;
        self.data(self.u64(p + 0xF0)?, 16 * cn as u64, "children inertia")?;
        self.data(self.u64(p + 0xF8)?, 16 * cn as u64, "children unk vecs")?;
        let ft = self.u64(p + 0x100)?;
        if ft != 0 {
            let n = self.u32(ft + 0x10)? as u64;
            self.data(ft, 32 + 64 * n, "frag transforms")?;
        }
        let ab = self.u64(p + 0x20)?;
        if ab != 0 && self.blk(ab, 176, "ArticulatedBody", &[0x78, 0x80])? {
            let jn = self.u8(ab + 0x89)? as usize;
            let vn = self.u8(ab + 0x88)? as u64;
            for j in self.ptr_array(self.u64(ab + 0x78)?, jn, "joint pointers")? {
                if j == 0 {
                    continue;
                }
                let t = self.u8(j + 0x15)?;
                let size = match t {
                    0 => 176,
                    1 => 240,
                    x => return Err(Error::Unsupported(format!("frag joint type {x}"))),
                };
                self.blk(j, size, "FragJoint", &[])?;
            }
            self.data(self.u64(ab + 0x80)?, 16 * vn, "articulated body vectors")?;
        }
        self.data(self.u64(p + 0x108)?, d1n, "phys lod unknown data1")?;
        self.data(self.u64(p + 0x110)?, d2n, "phys lod unknown data2")?;
        Ok(())
    }
}

impl BlockGraph {
    /// Walk a `.yft` resource (root = `fragType` at the start of the system segment).
    pub fn from_fragment(res: &Resource) -> Result<BlockGraph> {
        let mut w = Walker { res, r: crate::reader::Reader::new(res), raw: Vec::new(), seen: HashSet::new(), unsupported: Vec::new(), drawables: Vec::new() };
        w.fragment(SYSTEM_BASE)?;
        Ok(BlockGraph { blocks: merge(w.raw), unsupported: w.unsupported, drawables: w.drawables })
    }

    /// Index of the block containing `addr` (source address space).
    pub fn find(&self, addr: u64) -> Option<usize> {
        let i = self.blocks.partition_point(|b| b.addr <= addr);
        if i == 0 {
            return None;
        }
        let b = &self.blocks[i - 1];
        (addr < b.end()).then_some(i - 1)
    }

    /// Pointer-like values (8-byte aligned u64 that land inside the resource) in struct blocks
    /// at offsets that are not registered pointer fields: `(block kind, offset, value)`.
    /// A non-empty list means the walker misses a pointer the fresh writer would not relocate.
    pub fn unknown_pointers(&self, res: &Resource) -> Vec<(&'static str, u64, u64)> {
        let mut out = Vec::new();
        for b in self.blocks.iter().filter(|b| b.is_struct) {
            let Some(bytes) = slice(res, b.addr, b.len) else { continue };
            let known: HashSet<u64> = b.ptrs.iter().copied().collect();
            let start = (8 - (b.addr % 8)) % 8;
            let mut o = start;
            while o + 8 <= b.len {
                let v = u64::from_le_bytes(bytes[o as usize..o as usize + 8].try_into().unwrap());
                if !known.contains(&o) && is_ptr(v) && self.find(v).is_some() && !KNOWN_NON_POINTERS.contains(&(b.kind, o)) {
                    out.push((b.kind, o, v));
                }
                o += 8;
            }
        }
        out
    }
}

fn slice(res: &Resource, addr: u64, len: u64) -> Option<&[u8]> {
    let (seg, off) = res.resolve(addr)?;
    seg.get(off..off + len as usize)
}

/// Struct fields that are floats which can look like pointers: `PhysicsLod` +0x18 is a large
/// inertia-like float (kosatka: 2.19e10 = 0x50A2DB3A), +0x14 next to it is 2.19e6.
const KNOWN_NON_POINTERS: &[(&str, u64)] = &[("PhysicsLod", 0x18)];

/// Sort by address and merge overlapping blocks (shared or nested structs) into one block.
fn merge(mut raw: Vec<GBlock>) -> Vec<GBlock> {
    raw.sort_by_key(|b| (b.addr, std::cmp::Reverse(b.len)));
    let mut out: Vec<GBlock> = Vec::with_capacity(raw.len());
    for b in raw {
        if let Some(cur) = out.last_mut() {
            let same_seg = (cur.addr & 0xF000_0000) == (b.addr & 0xF000_0000);
            if same_seg && b.addr < cur.end() {
                let shift = b.addr - cur.addr;
                let bend = b.end();
                cur.ptrs.extend(b.ptrs.iter().map(|p| p + shift));
                cur.len = cur.len.max(bend - cur.addr);
                cur.align = cur.align.max(b.align);
                cur.is_struct |= b.is_struct;
                continue;
            }
        }
        out.push(b);
    }
    for b in &mut out {
        b.ptrs.sort_unstable();
        b.ptrs.dedup();
    }
    out
}

// ------------------------------------------------------------------ contiguous regions
//
// Two drawable regions are stored as ONE contiguous run in every vanilla file, and the drawable
// carries their size:
//
// * models block: drawable +0xA0 points at its start (= the High LOD list), +0x9A holds its size
//   / 16. Order: per LOD (High, Med, Low, VLow) the 16-byte list header, the model pointer array
//   (pad 16); per model the 48-byte model, its shader mapping (2 bytes per geometry; for one
//   geometry 8 bytes, else pad 16), the geometry pointer array (pad 16), the AABB array; per
//   geometry the 152-byte struct padded to 160 followed by its bone-id palette (pad 16).
// * shader-group block: grmShaderGroup (64) + shader pointer array (pad 16) + the 48-byte shaders;
//   size / 16 at group +0x30.
//
// The fresh layout keeps each region together (one packing unit) instead of scattering its
// blocks by size. A region is only formed when every member is a whole, unshared block of the
// graph that fits its slot; otherwise the members are packed individually as before.

/// Dev-only bisect switches: set the environment variable to fall back to the old
/// behaviour of one writer rule, so in-game tests can isolate it. Never set in normal use.
fn dev_switch(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

fn pad16(v: u64) -> u64 {
    v.div_ceil(16) * 16
}

/// One packing unit: blocks with their offsets inside the unit.
struct Unit {
    members: Vec<(usize, u64)>,
    /// Fixed size for regions; `None` = single block (size taken from its data).
    size: Option<u64>,
    align: u64,
}

fn rd(res: &Resource, a: u64, n: usize) -> Option<&[u8]> {
    slice(res, a, n as u64)
}
fn r16(res: &Resource, a: u64) -> Option<u64> {
    rd(res, a, 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u64)
}
fn r64(res: &Resource, a: u64) -> Option<u64> {
    rd(res, a, 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
}

/// Most structs of one models block (vanilla: a few hundred).
const MAX_REGION_ITEMS: usize = 65_536;

/// Planned (source address, offset in region, slot length) of a drawable's models block. `max` =
/// most items planned: a file that uses the same structs over and over has no contiguous region.
fn models_region(res: &Resource, d: u64, max: usize) -> Option<(Vec<(u64, u64, u64)>, u64)> {
    let mut items = Vec::new();
    let mut off = 0u64;
    for k in 0..4u64 {
        let lm = r64(res, d + 0x50 + 8 * k)?;
        if lm == 0 {
            continue;
        }
        let n = r16(res, lm + 8)?;
        let cap = r16(res, lm + 10)?;
        off = pad16(off);
        items.push((lm, off, 16));
        off += 16;
        let arr = r64(res, lm)?;
        let slots = n.max(cap);
        if arr != 0 && slots > 0 {
            items.push((arr, off, 8 * slots));
            off += 8 * slots;
        }
        for j in 0..n {
            let m = r64(res, arr + 8 * j)?;
            if m == 0 || items.len() > max {
                return None;
            }
            off = pad16(off);
            items.push((m, off, 48));
            off += 48;
            let g = r16(res, m + 0x10)?;
            let sm = r64(res, m + 0x20)?;
            if sm != 0 {
                items.push((sm, off, 2 * g));
            }
            off += if g == 1 { 8 } else { pad16(2 * g) };
            let gp = r64(res, m + 8)?;
            if gp != 0 && g > 0 {
                items.push((gp, off, 8 * g));
            }
            off = pad16(off + 8 * g);
            let na = if g > 1 { g + 1 } else { g };
            let ab = r64(res, m + 0x18)?;
            if ab != 0 && na > 0 {
                items.push((ab, off, 32 * na));
            }
            off += 32 * na;
            for q in 0..g {
                let ge = r64(res, gp + 8 * q)?;
                if ge == 0 || items.len() > max {
                    return None;
                }
                off = pad16(off);
                items.push((ge, off, 160));
                off += 160;
                let bn = r16(res, ge + 0x72)?;
                let bp = r64(res, ge + 0x68)?;
                if bn > 0 && bp != 0 {
                    items.push((bp, off, pad16(2 * bn)));
                    off += pad16(2 * bn);
                }
            }
        }
    }
    if items.is_empty() {
        return None;
    }
    Some((items, pad16(off)))
}

/// Planned shader-group region of a drawable.
fn shader_group_region(res: &Resource, d: u64) -> Option<(Vec<(u64, u64, u64)>, u64)> {
    let sg = r64(res, d + 0x10)?;
    if sg == 0 {
        return None;
    }
    let n = r16(res, sg + 0x18)?;
    let sp = r64(res, sg + 0x10)?;
    let mut items = vec![(sg, 0, 64)];
    if sp == 0 || n == 0 {
        return Some((items, 64));
    }
    items.push((sp, 64, pad16(8 * n)));
    let mut off = 64 + pad16(8 * n);
    for i in 0..n {
        let s = r64(res, sp + 8 * i)?;
        if s == 0 {
            return None;
        }
        items.push((s, off, 48));
        off += 48;
    }
    Some((items, off))
}

/// Packing units of one segment: contiguous regions first (when valid), then single blocks.
fn plan_units(res: &Resource, g: &BlockGraph, idx: &[usize], data: &[Vec<u8>]) -> Vec<Unit> {
    let in_seg: HashSet<usize> = idx.iter().copied().collect();
    let mut claimed: HashSet<usize> = HashSet::new();
    let mut units = Vec::new();
    let mut seen_regions: HashSet<u64> = HashSet::new();
    let drawables: &[u64] = if dev_switch("UPFIT_WRITER_NO_REGIONS") { &[] } else { &g.drawables };
    for &d in drawables {
        for region in [models_region(res, d, MAX_REGION_ITEMS), shader_group_region(res, d)].into_iter().flatten() {
            let (items, size) = region;
            if !seen_regions.insert(items[0].0) {
                continue; // shared (e.g. one shader group referenced twice)
            }
            let mut members = Vec::new();
            let mut ok = true;
            let mut mine = HashSet::new();
            for &(addr, off, slot) in &items {
                match g.find(addr) {
                    Some(t)
                        if g.blocks[t].addr == addr
                            && data[t].len() as u64 <= slot
                            && in_seg.contains(&t)
                            && !claimed.contains(&t)
                            && mine.insert(t) =>
                    {
                        members.push((t, off))
                    }
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && !members.is_empty() {
                claimed.extend(mine);
                units.push(Unit { members, size: Some(size), align: 16 });
            }
        }
    }
    let mut out: Vec<Unit> = idx
        .iter()
        .filter(|i| !claimed.contains(i))
        .map(|&i| Unit { members: vec![(i, 0)], size: None, align: g.blocks[i].align })
        .collect();
    out.extend(units);
    out
}

/// Contiguous-region violations of a `.yft` (see the region comment above): for every drawable,
/// the models block must start at +0xA0, hold every model-tree struct at its vanilla offset and
/// match +0x9A*16; the shader group + pointer array + shaders must be contiguous and match
/// group +0x30*16. Returns one message per violation (empty = vanilla-shaped).
pub fn region_violations(res: &Resource) -> Result<Vec<String>> {
    let g = BlockGraph::from_fragment(res)?;
    let mut out = Vec::new();
    for &d in &g.drawables {
        if let Some((items, size)) = models_region(res, d, MAX_REGION_ITEMS) {
            let start = items[0].0;
            let mp = r64(res, d + 0xA0).unwrap_or(0);
            let have = r16(res, d + 0x9A).unwrap_or(0) * 16;
            if mp != start {
                out.push(format!("drawable {d:#x}: +0xA0 {mp:#x} != High LOD list {start:#x}"));
            }
            if have != size {
                out.push(format!("drawable {d:#x}: +0x9A*16 = {have} != models block {size}"));
            }
            let bad = items.iter().filter(|(a, o, _)| *a != start + o).count();
            if bad > 0 {
                out.push(format!("drawable {d:#x}: {bad}/{} model-tree structs not at their models-block offset", items.len()));
            }
        }
        if let Some((items, size)) = shader_group_region(res, d) {
            // run-time reserve after every shader parameter block must be free (zero)
            for &(s, _, _) in items.iter().skip(2) {
                let (Some(pp), Some(c)) = (r64(res, s), rd(res, s + 0x10, 1).map(|b| b[0] as u64)) else { continue };
                let pd = r16(res, s + 0x16).unwrap_or(0);
                if pp == 0 || c == 0 {
                    continue;
                }
                let data: u64 = (0..c).filter_map(|k| rd(res, pp + 16 * k, 1)).map(|b| 16 * b[0] as u64).sum();
                let used = 20 * c + data;
                let end = used + 32 + 4 * pd;
                match rd(res, pp + used, (end - used) as usize) {
                    Some(t) if t.iter().all(|&x| x == 0) => {}
                    _ => out.push(format!("shader {s:#x}: parameter block reserve [{used}, {end}) not free")),
                }
            }
            let sg = items[0].0;
            let have = rd(res, sg + 0x30, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as u64 * 16).unwrap_or(0);
            if have != size {
                out.push(format!("drawable {d:#x}: shader group +0x30*16 = {have} != {size}"));
            }
            let bad = items.iter().filter(|(a, o, _)| *a != sg + o).count();
            if bad > 0 {
                out.push(format!("drawable {d:#x}: {bad}/{} shader-group structs not contiguous", items.len()));
            }
        }
    }
    Ok(out)
}

/// Statistics of a fresh write.
#[derive(Clone, Debug, Default)]
pub struct WriteStats {
    pub blocks: usize,
    pub pointers: usize,
    pub system_size: u64,
    pub graphics_size: u64,
}

/// Re-emit all blocks at their recorded addresses into zeroed segments of the source sizes and
/// copy `raw_spans` (unparsed but non-zero source spans) verbatim.
pub fn write_preserving(res: &Resource, g: &BlockGraph, raw_spans: &[(u64, u64)]) -> Result<Resource> {
    let mut sys = vec![0u8; res.system.len()];
    let mut gfx = vec![0u8; res.graphics.len()];
    let mut put = |addr: u64, len: u64| -> Result<()> {
        let src = slice(res, addr, len).ok_or(Error::BadPointer { ptr: addr, len: len as usize, what: "write_preserving" })?;
        let off = (addr & 0x0FFF_FFFF) as usize;
        let dst = if addr & 0xF000_0000 == SYSTEM_BASE { &mut sys } else { &mut gfx };
        dst[off..off + len as usize].copy_from_slice(src);
        Ok(())
    };
    for b in &g.blocks {
        put(b.addr, b.len)?;
    }
    for &(a, l) in raw_spans {
        put(a, l)?;
    }
    Ok(Resource { header: res.header, system: sys, graphics: gfx })
}

/// Pack the graph into fresh pages and relocate every pointer. `version` is the resource
/// version (162 for `.yft`). The root block must start at the system base.
pub fn write_fresh(res: &Resource, g: &BlockGraph, version: u32) -> Result<(Resource, WriteStats)> {
    write_fresh_with(res, g, version, &Extra::default())
}

/// Bytes outside the block graph that [`write_fresh_with`] adds to the system segment.
#[derive(Clone, Debug, Default)]
pub struct Extra {
    /// Placed directly after the root block, in the same page.
    pub root_tail: Vec<u8>,
    /// Placed after all other content of the segment (16-byte aligned).
    pub tail: Vec<u8>,
}

/// [`write_fresh`] with extra bytes; an empty `extra` changes nothing.
pub fn write_fresh_with(res: &Resource, g: &BlockGraph, version: u32, extra: &Extra) -> Result<(Resource, WriteStats)> {
    if !g.unsupported.is_empty() {
        return Err(Error::Unsupported(format!("fresh layout: {}", g.unsupported.join(", "))));
    }
    if g.blocks.first().map(|b| b.addr) != Some(SYSTEM_BASE) {
        return Err(Error::invalid("write_fresh", "root block is not at the system base"));
    }
    let mut data: Vec<Vec<u8>> = g
        .blocks
        .iter()
        .map(|b| slice(res, b.addr, b.len).map(|s| s.to_vec()))
        .collect::<Option<_>>()
        .ok_or(Error::invalid("write_fresh", "block outside resource"))?;
    let pinfo: Vec<usize> = g.blocks.iter().enumerate().filter(|(_, b)| b.kind == "pages info").map(|(i, _)| i).collect();
    let sys_idx: Vec<usize> = (0..g.blocks.len()).filter(|&i| g.blocks[i].is_system()).collect();
    let gfx_idx: Vec<usize> = (0..g.blocks.len()).filter(|&i| !g.blocks[i].is_system()).collect();
    // root (block 0, system base) stays the first unit of the system segment
    let sys_units = plan_units(res, g, &sys_idx, &data);
    let gfx_units = plan_units(res, g, &gfx_idx, &data);
    let req = |data: &Vec<Vec<u8>>, units: &[Unit]| -> Vec<BlockReq> {
        units
            .iter()
            .map(|u| BlockReq { size: u.size.unwrap_or_else(|| data[u.members[0].0].len() as u64), align: u.align })
            .collect()
    };
    let gl = Layout::pack(&req(&data, &gfx_units), false, version & 0xF)?;
    let gfx_pages = gl.flags.pages().len();
    if !extra.root_tail.is_empty() {
        // the root is a single block at offset 0 of its unit, so growing it moves what follows
        if sys_units[0].size.is_some() || sys_units[0].members != [(0, 0)] {
            return Err(Error::Unsupported("fresh layout: nothing can be placed after this root block".into()));
        }
        data[0].extend_from_slice(&extra.root_tail);
    }
    let mut sys_pages = 1usize;
    let mut tries = 0;
    let (sl, tail_off) = loop {
        tries += 1;
        if tries > 64 {
            return Err(Error::invalid("write_fresh", "the page layout does not settle"));
        }
        for &i in &pinfo {
            let mut b = vec![0u8; 16 + 8 * (sys_pages + gfx_pages)];
            b[..16].copy_from_slice(&data[i][..16]);
            b[8] = sys_pages as u8;
            b[9] = gfx_pages as u8;
            data[i] = b;
        }
        let (l, t) = Layout::pack_with_tail(&req(&data, &sys_units), true, version >> 4, extra.tail.len() as u64)?;
        let n = l.flags.pages().len();
        if n == sys_pages {
            break (l, t);
        }
        sys_pages = n;
    };
    let mut new_addr = vec![0u64; g.blocks.len()];
    for (k, u) in sys_units.iter().enumerate() {
        for &(i, o) in &u.members {
            new_addr[i] = SYSTEM_BASE + sl.offsets[k] + o;
        }
    }
    for (k, u) in gfx_units.iter().enumerate() {
        for &(i, o) in &u.members {
            new_addr[i] = GRAPHICS_BASE + gl.offsets[k] + o;
        }
    }
    let mut pointers = 0;
    let ends: HashMap<u64, usize> = g.blocks.iter().enumerate().rev().map(|(i, b)| (b.end(), i)).collect();
    for (i, b) in g.blocks.iter().enumerate() {
        for &o in &b.ptrs {
            let o = o as usize;
            if o + 8 > data[i].len() {
                continue;
            }
            let v = u64::from_le_bytes(data[i][o..o + 8].try_into().unwrap());
            if v == 0 || !is_ptr(v) {
                continue;
            }
            let t = match g.find(v) {
                Some(t) => t,
                // pointer to the end of an array (e.g. empty child-index list right after
                // another block): relocate relative to that block's end
                None => {
                    let t = *ends.get(&v).ok_or_else(|| {
                        Error::invalid("write_fresh", format!("pointer {v:#x} in {} +{o:#x} hits no block", b.kind))
                    })?;
                    let nv = new_addr[t] + g.blocks[t].len;
                    data[i][o..o + 8].copy_from_slice(&nv.to_le_bytes());
                    pointers += 1;
                    continue;
                }
            };
            let nv = new_addr[t] + (v - g.blocks[t].addr);
            data[i][o..o + 8].copy_from_slice(&nv.to_le_bytes());
            pointers += 1;
        }
    }
    let mut sys = vec![0u8; sl.size as usize];
    let mut gfx = vec![0u8; gl.size as usize];
    for (i, d) in data.iter().enumerate() {
        let off = (new_addr[i] & 0x0FFF_FFFF) as usize;
        let seg = if g.blocks[i].is_system() { &mut sys } else { &mut gfx };
        seg[off..off + d.len()].copy_from_slice(d);
    }
    let t = tail_off as usize;
    sys[t..t + extra.tail.len()].copy_from_slice(&extra.tail);
    let header = Rsc7Header { magic: RSC7_MAGIC, version, system_flags: sl.flags, graphics_flags: gl.flags };
    let stats = WriteStats { blocks: g.blocks.len(), pointers, system_size: sl.size, graphics_size: gl.size };
    Ok((Resource { header, system: sys, graphics: gfx }, stats))
}

/// Count blocks per kind (diagnostics).
pub fn kind_histogram(g: &BlockGraph) -> BTreeMap<&'static str, (usize, u64)> {
    let mut m: BTreeMap<&'static str, (usize, u64)> = BTreeMap::new();
    for b in &g.blocks {
        let e = m.entry(b.kind).or_default();
        e.0 += 1;
        e.1 += b.len;
    }
    m
}
