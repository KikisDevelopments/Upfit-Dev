//! Crash-bisection builds: splice blocks of two `.yft` resources.
//!
//! A [`Splice`] starts from one fragment's inflated system segment, appends a second resource
//! (pointer fields relocated with the second resource's [`BlockGraph`]), then individual
//! pointer fields are re-aimed. The result is re-parsed and written with the fresh-layout
//! writer, which walks from the root and so drops every block nothing points at.
//!
//! Builds (all clean-room, from our reader's struct knowledge):
//! * A: vanilla fragment, renamed, read -> write round trip (tests the writer alone).
//! * B: vanilla fragment (skeleton, physics, joints, glass) + our main drawable and wheel child
//!   drawable; our blend indices re-mapped onto the vanilla skeleton by bone name.
//! * C: our fragment + the vanilla physics LOD group and joint limits (children whose bone is
//!   not in our skeleton are dropped; the vanilla wheel drawable is replaced by ours).

use std::collections::HashMap;

use glam::Vec3;
use upfit_rage::graph::BlockGraph;
use upfit_rage::rsc::{PageFlags, Resource, Rsc7Header, RSC7_MAGIC, SYSTEM_BASE};
use upfit_rage::{Error, Result, Yft};

use crate::yft::{emit_bvh, Flat};

fn inv(what: &'static str, msg: &str) -> Error {
    Error::Invalid { what, msg: msg.into() }
}

fn is_sys_ptr(v: u64) -> bool {
    v & 0xFFFF_FFFF_F000_0000 == SYSTEM_BASE
}

/// A flat system segment being spliced (addresses are final `0x5xxxxxxx` addresses).
pub struct Splice {
    pub w: Flat,
}

impl Splice {
    /// Start from a `.yft` resource (root stays at the system base).
    pub fn new(res: &Resource) -> Result<Self> {
        let mut s = Splice { w: Flat::new() };
        s.append(res)?;
        Ok(s)
    }

    /// Append a whole `.yft` system segment; returns the address delta of its blocks.
    pub fn append(&mut self, res: &Resource) -> Result<u64> {
        if !res.graphics.is_empty() {
            return Err(Error::Unsupported("splice: graphics segment".into()));
        }
        let g = BlockGraph::from_fragment(res)?;
        let base = self.w.bytes(&res.system, 16);
        let delta = base - SYSTEM_BASE;
        for b in g.blocks.iter().filter(|b| b.addr & 0xF000_0000 == SYSTEM_BASE) {
            for &o in &b.ptrs {
                if o + 8 > b.len {
                    continue;
                }
                let a = b.addr + delta + o;
                let v = self.w.get_u64(a);
                if v != 0 && is_sys_ptr(v) {
                    self.w.u64(a, v + delta);
                }
            }
        }
        Ok(delta)
    }

    /// Final `.yft` file bytes (fresh layout; unreachable blocks are dropped) + re-read check.
    pub fn finish(self) -> Result<Vec<u8>> {
        let v = upfit_rage::versions::YFT;
        let flags = PageFlags::for_size(self.w.buf.len() as u64, v >> 4).ok_or_else(|| inv("splice", "too large"))?;
        let mut sys = self.w.buf;
        sys.resize((flags.size() as usize).max(sys.len()), 0);
        let res = Resource { header: Rsc7Header { magic: RSC7_MAGIC, version: v, system_flags: flags, graphics_flags: PageFlags(v & 0xF) }, system: sys, graphics: Vec::new() };
        let y = Yft::from_resource(res)?;
        let bytes = y.write()?;
        Yft::read(&bytes)?;
        Ok(bytes)
    }

    // ------------------------------------------------------------------- navigation helpers
    pub fn main_drawable(&self, frag: u64) -> u64 {
        self.w.get_u64(frag + 0x30)
    }
    pub fn skeleton(&self, frag: u64) -> u64 {
        self.w.get_u64(self.main_drawable(frag) + 0x18)
    }
    /// Physics LODs (1..3) of a fragment.
    pub fn phys_lods(&self, frag: u64) -> Vec<u64> {
        let g = self.w.get_u64(frag + 0xF0);
        if g == 0 {
            return Vec::new();
        }
        [0x10u64, 0x18, 0x20].iter().map(|o| self.w.get_u64(g + o)).filter(|&p| p != 0).collect()
    }
    pub fn cstr_at(&self, p: u64) -> String {
        let o = (p - SYSTEM_BASE) as usize;
        let e = self.w.buf[o..].iter().position(|&c| c == 0).unwrap_or(0);
        String::from_utf8_lossy(&self.w.buf[o..o + e]).into_owned()
    }
    /// Bone names (index order) and tags of a skeleton.
    pub fn bones(&self, skel: u64) -> Vec<(String, u16, Option<usize>)> {
        let n = self.w.get_u16(skel + 0x5E) as u64;
        let bp = self.w.get_u64(skel + 0x20);
        (0..n)
            .map(|i| {
                let a = bp + 80 * i;
                let parent = self.w.get_u16(a + 0x32);
                (self.cstr_at(self.w.get_u64(a + 0x38)), self.w.get_u16(a + 0x44), (parent != 0xFFFF).then_some(parent as usize))
            })
            .collect()
    }
    /// (child struct address, bone tag) of a physics LOD.
    pub fn children(&self, lod: u64) -> Vec<(u64, u16)> {
        let n = self.w.get_u8(lod + 0x11D) as u64;
        let cp = self.w.get_u64(lod + 0xD0);
        (0..n).map(|i| self.w.get_u64(cp + 8 * i)).map(|c| (c, self.w.get_u16(c + 0x12))).collect()
    }
    /// Child drawable with geometry (the wheel) of a physics LOD: (child, drawable).
    pub fn geometry_children(&self, lod: u64) -> Vec<(u64, u16, u64)> {
        self.children(lod)
            .into_iter()
            .filter_map(|(c, tag)| {
                let d = self.w.get_u64(c + 0xA0);
                (d != 0 && (0..4).any(|i| self.w.get_u64(d + 0x50 + 8 * i) != 0)).then_some((c, tag, d))
            })
            .collect()
    }

    /// Rename the fragment (`pack:/<name>`) and every physics archetype (`<name>`, keeping a
    /// vanilla `_hi`-style suffix if `old` is a prefix of the old archetype name).
    pub fn rename(&mut self, frag: u64, name: &str, old: &str) {
        let n = self.w.cstr(&format!("pack:/{name}"));
        self.w.u64(frag + 0x58, n);
        for lod in self.phys_lods(frag) {
            for o in [0xD8u64, 0xE0] {
                let a = self.w.get_u64(lod + o);
                if a == 0 {
                    continue;
                }
                let cur = self.cstr_at(self.w.get_u64(a + 0x18));
                let new = match cur.strip_prefix(old) {
                    Some(rest) => format!("{name}{rest}"),
                    None => name.to_string(),
                };
                let s = self.w.cstr(&new);
                self.w.u64(a + 0x18, s);
            }
        }
    }

    /// Re-map the blend indices of every skinned geometry of `drawable` with `map` (old bone
    /// index -> new) and give each geometry an identity palette of `nbones` (vanilla layout);
    /// sets the models' matrix count. `layout(addr)` = (vertex data, count, stride, blend
    /// indices offset) of a vertex buffer, from our reader.
    pub fn remap_skin(&mut self, models: &[(u64, Vec<(u64, u64, usize, usize, Option<usize>)>)], map: &[usize], nbones: usize) {
        let palette: Vec<u8> = (0..nbones as u16).flat_map(|i| i.to_le_bytes()).collect();
        for (model, geoms) in models {
            let sb = self.w.get_u32(model + 0x28);
            if (sb >> 8) & 0xFF == 0 {
                continue; // unskinned
            }
            self.w.u32(model + 0x28, (sb & !0xFF) | (nbones as u32 & 0xFF));
            for &(geom, data, count, stride, bi) in geoms {
                if let Some(bi) = bi {
                    for v in 0..count {
                        let a = data + (v * stride + bi) as u64;
                        for k in 0..4u64 {
                            let old = self.w.get_u8(a + k) as usize;
                            self.w.u8(a + k, *map.get(old).unwrap_or(&0) as u8);
                        }
                    }
                }
                // one palette array per geometry, as in every vanilla file
                let pal = self.w.bytes(&palette, 16);
                self.w.u64(geom + 0x68, pal);
                self.w.u16(geom + 0x72, nbones as u16);
            }
        }
    }

    /// Keep only the physics children (and their groups, group i <-> child i) of `lod` for which
    /// `keep[i]`; rebuilds every per-child array, the group tree indices, the composite arrays
    /// and its BVH.
    pub fn compact_physics(&mut self, lod: u64, keep: &[bool]) -> Result<()> {
        let w = &mut self.w;
        let n = w.get_u8(lod + 0x11D) as usize;
        if keep.len() != n || w.get_u8(lod + 0x11A) as usize != n {
            return Err(inv("compact_physics", "groups != children"));
        }
        let kept: Vec<usize> = (0..n).filter(|&i| keep[i]).collect();
        let m = kept.len();
        let new_of: HashMap<usize, usize> = kept.iter().enumerate().map(|(k, &o)| (o, k)).collect();
        let gp = w.get_u64(lod + 0xC8);
        let cp = w.get_u64(lod + 0xD0);
        let groups: Vec<u64> = (0..n as u64).map(|i| w.get_u64(gp + 8 * i)).collect();
        let children: Vec<u64> = (0..n as u64).map(|i| w.get_u64(cp + 8 * i)).collect();
        // group tree
        let parent_old: Vec<Option<usize>> = groups.iter().map(|&g| w.get_u8(g + 0x4D)).map(|p| (p != 0xFF).then_some(p as usize)).collect();
        for (k, &o) in kept.iter().enumerate() {
            let g = groups[o];
            let par = parent_old[o].map(|p| *new_of.get(&p).unwrap_or(&0));
            let kids: Vec<usize> = kept.iter().enumerate().filter(|(_, &j)| parent_old[j] == Some(o)).map(|(kk, _)| kk).collect();
            w.u8(g + 0x4C, kids.first().map(|&x| x as u8).unwrap_or(0xFF));
            w.u8(g + 0x4D, par.map(|p| p as u8).unwrap_or(0xFF));
            w.u8(g + 0x4E, k as u8);
            w.u8(g + 0x50, kids.len() as u8);
            w.u16(children[o] + 0x10, k as u16);
        }
        let copy_arr = |w: &mut Flat, src: u64, stride: usize| -> u64 {
            if src == 0 {
                return 0;
            }
            let dst = w.alloc(stride * m.max(1), 16);
            for (k, &o) in kept.iter().enumerate() {
                let b = w.get_bytes(src + (stride * o) as u64, stride);
                w.at(dst + (stride * k) as u64, stride).copy_from_slice(&b);
            }
            dst
        };
        let ng = copy_arr(w, gp, 8);
        w.u64(lod + 0xC8, ng);
        let nc = copy_arr(w, cp, 8);
        w.u64(lod + 0xD0, nc);
        let names = w.alloc(8 * m + 8, 16);
        for (k, &o) in kept.iter().enumerate() {
            w.u64(names + 8 * k as u64, groups[o] + 0x80);
        }
        w.u64(lod + 0xC0, names);
        for (off, stride) in [(0x28u64, 4usize), (0xF0, 16), (0xF8, 16)] {
            let src = w.get_u64(lod + off);
            let d = copy_arr(w, src, stride);
            w.u64(lod + off, d);
        }
        let ft = w.get_u64(lod + 0x100);
        if ft != 0 {
            let hdr = w.get_bytes(ft, 32);
            let nft = w.alloc(32 + 64 * m, 16);
            w.at(nft, 32).copy_from_slice(&hdr);
            w.u32(nft + 0x10, m as u32);
            for (k, &o) in kept.iter().enumerate() {
                let b = w.get_bytes(ft + 32 + 64 * o as u64, 64);
                w.at(nft + 32 + 64 * k as u64, 64).copy_from_slice(&b);
            }
            w.u64(lod + 0x100, nft);
        }
        w.u8(lod + 0x11A, m as u8);
        w.u8(lod + 0x11D, m as u8);
        w.u8(lod + 0x11E, m as u8);
        // composite (the physics LOD bound and the archetype bound are the same block)
        let comp = w.get_u64(lod + 0xE8);
        if comp != 0 && w.get_u8(comp + 0x10) == 10 {
            let t1 = w.get_u64(comp + 0x78);
            let t2 = w.get_u64(comp + 0x80);
            for (off, stride) in [(0x70u64, 8usize), (0x78, 64), (0x80, 64), (0x88, 32), (0x90, 8), (0x98, 8)] {
                let src = w.get_u64(comp + off);
                let d = if off == 0x80 && t2 == t1 { w.get_u64(comp + 0x78) } else { copy_arr(w, src, stride) };
                w.u64(comp + off, d);
            }
            w.u16(comp + 0xA0, m as u16);
            w.u16(comp + 0xA2, m as u16);
            // composite-space item boxes: local AABB + transform translation (vanilla vehicle
            // composite transforms have identity rotation)
            let tf = w.get_u64(comp + 0x78);
            let bb = w.get_u64(comp + 0x88);
            let items: Vec<(Vec3, Vec3)> = (0..m as u64)
                .map(|k| {
                    let t = w.get_v3(tf + 64 * k + 48);
                    (w.get_v3(bb + 32 * k) + t, w.get_v3(bb + 32 * k + 16) + t)
                })
                .collect();
            let (bmin, bmax) = (w.get_v3(comp + 0x30), w.get_v3(comp + 0x20));
            let bvh = emit_bvh(w, &items, bmin, bmax);
            w.u64(comp + 0xA8, bvh);
        }
        Ok(())
    }
}

/// Our bone index -> vanilla bone index: same name, else the nearest ancestor whose name the
/// vanilla skeleton has, else the root.
pub fn bone_map(ours: &[(String, u16, Option<usize>)], vanilla: &[(String, u16, Option<usize>)]) -> Vec<usize> {
    let by_name: HashMap<&str, usize> = vanilla.iter().enumerate().map(|(i, b)| (b.0.as_str(), i)).collect();
    (0..ours.len())
        .map(|i| {
            let mut k = Some(i);
            while let Some(j) = k {
                if let Some(&v) = by_name.get(ours[j].0.as_str()) {
                    return v;
                }
                k = ours[j].2;
            }
            0
        })
        .collect()
}

/// (model address, [(geometry, vertex data, vertex count, stride, blend-indices offset)]) of
/// every model of a parsed drawable, addresses shifted by `delta`.
pub fn skinned_models(d: &upfit_rage::DrawableBase, delta: u64) -> Vec<(u64, Vec<(u64, u64, usize, usize, Option<usize>)>)> {
    let mut out = Vec::new();
    for lm in d.lods.iter().flatten() {
        for m in &lm.models {
            let mut gs = Vec::new();
            for g in &m.geometries {
                let Some(vb) = &g.vertex_buffer else { continue };
                let data = if vb.data_ptr1 != 0 { vb.data_ptr1 } else { vb.data_ptr2 };
                let bi = vb.decl.layout().iter().find(|e| e.name == "BlendIndices").map(|e| e.offset);
                gs.push((g.addr + delta, data + delta, vb.vertex_count as usize, vb.stride as usize, bi));
            }
            out.push((m.addr + delta, gs));
        }
    }
    out
}

/// Bisect A: a vanilla fragment renamed, through our read -> write.
pub fn build_a(vanilla: &[u8], name: &str, old: &str) -> Result<Vec<u8>> {
    let y = Yft::read(vanilla)?;
    let mut s = Splice::new(&y.resource)?;
    s.rename(SYSTEM_BASE, name, old);
    s.finish()
}

/// Bisect B: vanilla fragment with our main drawable (shaders + LOD models) and our wheel
/// child drawable. Our skin is re-mapped onto the vanilla skeleton by bone name.
pub fn build_b(vanilla: &[u8], ours: &[u8], name: &str, old: &str) -> Result<(Vec<u8>, Vec<String>)> {
    let vy = Yft::read(vanilla)?;
    let oy = Yft::read(ours)?;
    let mut s = Splice::new(&vy.resource)?;
    let delta = s.append(&oy.resource)?;
    let root = SYSTEM_BASE;
    let oroot = SYSTEM_BASE + delta;
    let mut notes = Vec::new();
    let vd = s.main_drawable(root);
    let od = s.main_drawable(oroot);
    // shader group, bounds, LOD lists, LOD distances, render masks, model-size word, models
    for (from, len) in [(0x10u64, 8usize), (0x20, 0x30), (0x50, 0x20), (0x70, 0x10), (0x80, 0x10), (0x98, 0x10)] {
        let b = s.w.get_bytes(od + from, len);
        s.w.at(vd + from, len).copy_from_slice(&b);
    }
    let b = s.w.get_bytes(oroot + 0x20, 16);
    s.w.at(root + 0x20, 16).copy_from_slice(&b);
    // skin re-map onto the vanilla skeleton
    let vb = s.bones(s.skeleton(root));
    let ob = s.bones(s.skeleton(oroot));
    let map = bone_map(&ob, &vb);
    let unmapped: Vec<String> = ob.iter().enumerate().filter(|(i, b)| vb[map[*i]].0 != b.0).map(|(i, b)| format!("{}->{}", b.0, vb[map[i]].0)).collect();
    notes.push(format!("skin: {} of {} bones re-mapped by name; by ancestor: {}", ob.len() - unmapped.len(), ob.len(), unmapped.join(", ")));
    let models = skinned_models(&oy.fragment.drawable.as_ref().ok_or(inv("build_b", "no drawable"))?.base, delta);
    s.remap_skin(&models, &map, vb.len());
    // wheel child drawable: ours replaces the vanilla one (same child, vanilla bound/skeleton)
    let vskel = s.skeleton(root);
    let (Some(vl), Some(ol)) = (s.phys_lods(root).first().copied(), s.phys_lods(oroot).first().copied()) else {
        return Err(inv("build_b", "no physics"));
    };
    let ours_geo = s.geometry_children(ol);
    for (vc, tag, vdraw) in s.geometry_children(vl) {
        if let Some(&(_, _, odraw)) = ours_geo.iter().find(|(_, t, _)| *t == tag).or(ours_geo.first()) {
            let bound = s.w.get_u64(vdraw + 0xF0);
            s.w.u64(odraw + 0x18, vskel);
            s.w.u64(odraw + 0xF0, bound);
            s.w.u64(vc + 0xA0, odraw);
            notes.push(format!("child drawable of tag {tag} replaced by ours"));
        }
    }
    s.rename(root, name, old);
    Ok((s.finish()?, notes))
}

/// Bisect C: our fragment with the vanilla physics LOD group (+ the vanilla joint limits that
/// articulate it, if ours has none). Vanilla children whose bone tag
/// our skeleton lacks are dropped; the vanilla wheel drawable is replaced by ours; every child
/// drawable points at our skeleton.
pub fn build_c(ours: &[u8], vanilla: &[u8], name: &str, old: &str) -> Result<(Vec<u8>, Vec<String>)> {
    let oy = Yft::read(ours)?;
    let vy = Yft::read(vanilla)?;
    let mut s = Splice::new(&oy.resource)?;
    let delta = s.append(&vy.resource)?;
    let root = SYSTEM_BASE;
    let vroot = SYSTEM_BASE + delta;
    let mut notes = Vec::new();
    let oskel = s.skeleton(root);
    let otags: Vec<u16> = s.bones(oskel).iter().map(|b| b.1).collect();
    let vbones = s.bones(s.skeleton(vroot));
    let our_lod = s.phys_lods(root).first().copied().ok_or(inv("build_c", "no physics"))?;
    let our_geo = s.geometry_children(our_lod);
    let vgroup = s.w.get_u64(vroot + 0xF0);
    s.w.u64(root + 0xF0, vgroup);
    // the vanilla articulation data goes with the vanilla physics: joint limits (crJointData,
    // keyed by bone tag) + the LimitRotation (0x8) flag on those bones of our skeleton
    let vjoints = s.w.get_u64(s.main_drawable(vroot) + 0x90);
    if vjoints != 0 && s.w.get_u64(s.main_drawable(root) + 0x90) == 0 {
        let od = s.main_drawable(root);
        s.w.u64(od + 0x90, vjoints);
        let rc = s.w.get_u16(vjoints + 0x30) as u64;
        let rp = s.w.get_u64(vjoints + 0x10);
        let ltags: Vec<u16> = (0..rc).map(|i| s.w.get_u16(rp + 192 * i + 8)).collect();
        let bp = s.w.get_u64(oskel + 0x20);
        let n = s.w.get_u16(oskel + 0x5E) as u64;
        let mut flagged = Vec::new();
        for i in 0..n {
            let a = bp + 80 * i;
            if ltags.contains(&s.w.get_u16(a + 0x44)) {
                let f = s.w.get_u16(a + 0x40);
                s.w.u16(a + 0x40, f | 0x8);
                flagged.push(s.cstr_at(s.w.get_u64(a + 0x38)));
            }
        }
        notes.push(format!("vanilla joint limits ({rc}) added; LimitRotation set on {}", flagged.join(", ")));
    }
    for lod in s.phys_lods(root) {
        let ch = s.children(lod);
        let keep: Vec<bool> = ch.iter().map(|(_, t)| otags.contains(t)).collect();
        let dropped: Vec<String> = ch.iter().filter(|(_, t)| !otags.contains(t)).map(|(_, t)| vbones.iter().find(|b| b.1 == *t).map(|b| b.0.clone()).unwrap_or(format!("tag {t}"))).collect();
        if !dropped.is_empty() {
            notes.push(format!("dropped vanilla children (bone not in our skeleton): {}", dropped.join(", ")));
            s.compact_physics(lod, &keep)?;
        }
        for (c, tag) in s.children(lod) {
            let d = s.w.get_u64(c + 0xA0);
            if d == 0 {
                continue;
            }
            let has_geo = (0..4).any(|i| s.w.get_u64(d + 0x50 + 8 * i) != 0);
            if has_geo {
                if let Some(&(_, _, odraw)) = our_geo.iter().find(|(_, t, _)| *t == tag).or(our_geo.first()) {
                    let bound = s.w.get_u64(d + 0xF0);
                    s.w.u64(odraw + 0xF0, bound);
                    s.w.u64(c + 0xA0, odraw);
                    notes.push(format!("vanilla child drawable of tag {tag} replaced by our wheel drawable"));
                    continue;
                }
            }
            s.w.u64(d + 0x18, oskel);
        }
    }
    s.rename(root, name, old);
    Ok((s.finish()?, notes))
}
