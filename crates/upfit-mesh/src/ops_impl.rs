//! Implementations behind [`crate::ops`].

use std::collections::{BTreeMap, BTreeSet, HashMap};

use glam::{Mat3, Vec3};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_lod::{LodNodeEntry, LodNodesEdit};
use upfit_scene::{Mesh, Node, NodeKind, Scene};

use crate::build::{scene_edit, Channels, Rebuilt, Src, WFace, Work, SPLIT_GROUP_PROP, VERTEX_ID_PROP};
use crate::normals::{recompute_grouped, NormalOptions, Weighting};
use crate::ops::*;
use crate::select::{face_islands, vertex_islands, ElementKind, FaceRule, SubSelection};
use crate::topo::{Topology, NO_EDGE};
use crate::{node_mesh, MeshError};

type R = Result<Option<SceneEdit>, MeshError>;

/// Everything an operation needs about the node.
struct Ctx<'a> {
    scene: &'a Scene,
    node: usize,
    mi: usize,
    m: &'a Mesh,
    t: Topology,
}

impl<'a> Ctx<'a> {
    fn new(scene: &'a Scene, node: usize) -> Result<Ctx<'a>, MeshError> {
        let (mi, m) = node_mesh(scene, node)?;
        if let Err(e) = upfit_scene::edit_mesh::check_mesh(m) {
            return Err(MeshError::Layout(format!("mesh {mi} ({}): {e}", m.name)));
        }
        let t = Topology::for_node(scene, node, m);
        Ok(Ctx { scene, node, mi, m, t })
    }
    fn channels(&self) -> Channels {
        Channels::of_node(self.scene, self.node, self.m)
    }
    fn work(&self) -> Work {
        Work::new(self.m, self.channels())
    }
    fn edit(&self, label: &str, rb: &Rebuilt) -> Option<SceneEdit> {
        scene_edit(self.scene, self.node, self.mi, label, rb)
    }
    /// Faces of a selection: faces as they are, vertices / edges by `rule`.
    fn faces(&self, sel: &SubSelection, rule: FaceRule) -> BTreeSet<u32> {
        sel.face_set(&self.t, rule)
    }
}

fn plural(n: usize, what: &str) -> String {
    match (n, what) {
        (1, _) => format!("1 {what}"),
        (_, "vertex") => format!("{n} vertices"),
        _ => format!("{n} {what}s"),
    }
}

/// Final render vertices whose source is in `old` (or that are new), as a mask for
/// [`recompute_grouped`].
fn mask_of(rb: &Rebuilt, old: &BTreeSet<u32>, include_new: bool) -> Vec<bool> {
    rb.vsrc
        .iter()
        .map(|s| match s {
            Src::Kept(o) => old.contains(o),
            _ => include_new,
        })
        .collect()
}

fn flatten_into(out: &mut Vec<SceneEdit>, e: Option<SceneEdit>) {
    match e {
        Some(SceneEdit::Batch { edits, .. }) => out.extend(edits),
        Some(e) => out.push(e),
        None => {}
    }
}

// ------------------------------------------------------------------ delete --

pub fn delete(s: &Scene, n: usize, sel: &SubSelection, o: DeleteOptions) -> R {
    let c = Ctx::new(s, n)?;
    let fs = c.faces(sel, if sel.kind == ElementKind::Face { FaceRule::Full } else { FaceRule::Partial });
    if fs.is_empty() {
        return Ok(None);
    }
    let mut w = c.work();
    w.faces.retain(|f| !matches!(f.src, Src::Kept(x) if fs.contains(&x)));
    let rb = w.finish(o.cleanup_unused);
    Ok(c.edit(&format!("Delete {}", plural(fs.len(), "face")), &rb))
}

// --------------------------------------------------------------- duplicate --

pub fn duplicate(s: &Scene, n: usize, sel: &SubSelection) -> Result<Option<OpOutcome>, MeshError> {
    let c = Ctx::new(s, n)?;
    let fs = c.faces(sel, FaceRule::Full);
    if fs.is_empty() {
        return Ok(None);
    }
    let mut w = c.work();
    let g = w.fresh_group();
    let mut map: BTreeMap<u32, u32> = BTreeMap::new();
    for &f in &fs {
        let face = w.faces[f as usize];
        let v = face.v.map(|r| {
            *map.entry(r).or_insert_with(|| {
                let x = w.copy_vertex(r);
                w.groups[x as usize] = g;
                x
            })
        });
        w.faces.push(WFace { v, sub: face.sub, src: Src::Copy(f), surf: face.surf });
    }
    let rb = w.finish(false);
    let faces_after = rb.new_faces();
    Ok(c.edit(&format!("Duplicate {}", plural(fs.len(), "face")), &rb).map(|edit| OpOutcome { edit, faces_after, new_node: None, face_map: None }))
}

// ----------------------------------------------------------------- extrude --

pub fn extrude(s: &Scene, n: usize, sel: &SubSelection, o: ExtrudeOptions) -> Result<Option<OpOutcome>, MeshError> {
    extrude_uv(s, n, sel, o, SideUvs::default())
}

pub fn extrude_uv(s: &Scene, n: usize, sel: &SubSelection, o: ExtrudeOptions, side: SideUvs) -> Result<Option<OpOutcome>, MeshError> {
    let c = Ctx::new(s, n)?;
    let Some((rb, faces_after, nf)) = extrude_build(&c, sel, o, side) else { return Ok(None) };
    Ok(c.edit(&format!("Extrude {}", plural(nf, "face")), &rb).map(|edit| OpOutcome { edit, faces_after, new_node: None, face_map: None }))
}

pub fn extrude_preview(s: &Scene, n: usize, sel: &SubSelection, o: ExtrudeOptions) -> Result<Option<ExtrudePreview>, MeshError> {
    let c = Ctx::new(s, n)?;
    Ok(extrude_build(&c, sel, o, SideUvs::default()).map(|(rb, faces_after, _)| ExtrudePreview { mesh: rb.mesh, faces_after }))
}

/// The rebuilt mesh, the cap faces after, and the number of selected faces.
fn extrude_build(c: &Ctx, sel: &SubSelection, o: ExtrudeOptions, side: SideUvs) -> Option<(Rebuilt, BTreeSet<u32>, usize)> {
    let t = &c.t;
    let fs = c.faces(sel, FaceRule::Full);
    if fs.is_empty() {
        return None;
    }
    // offset per logical vertex
    let mut offset: BTreeMap<u32, Vec3> = BTreeMap::new();
    match o.direction {
        ExtrudeDirection::RegionNormal => {
            for isl in face_islands(t, &fs) {
                let nrm = isl.iter().map(|&f| t.face_normal_raw(f)).sum::<Vec3>().normalize_or_zero();
                for &f in &isl {
                    for &v in &t.faces[f as usize] {
                        offset.insert(v, nrm * o.distance);
                    }
                }
            }
        }
        ExtrudeDirection::VertexNormals => {
            let mut acc: BTreeMap<u32, Vec3> = BTreeMap::new();
            for &f in &fs {
                for &v in &t.faces[f as usize] {
                    *acc.entry(v).or_default() += t.face_normal(f);
                }
            }
            for (v, a) in acc {
                offset.insert(v, a.normalize_or_zero() * o.distance);
            }
        }
        ExtrudeDirection::Vector(d) => {
            for &f in &fs {
                for &v in &t.faces[f as usize] {
                    offset.insert(v, d);
                }
            }
        }
    }
    let n_old = c.m.positions.len() as u32;
    let mut w = c.work();
    let copies = w.separate(&fs);
    // render vertex -> the old render vertex it descends from
    let mut orig_of: BTreeMap<u32, u32> = copies.iter().map(|(&a, &b)| (b, a)).collect();
    let root = |r: u32, orig_of: &BTreeMap<u32, u32>| -> u32 { if r < n_old { r } else { orig_of[&r] } };
    let off = |r: u32, orig_of: &BTreeMap<u32, u32>| -> Vec3 { offset.get(&t.vert_of[root(r, orig_of) as usize]).copied().unwrap_or(Vec3::ZERO) };
    // border sides (face, bottom a, bottom b) in the face's winding
    let mut sides: Vec<(u32, u32, u32)> = Vec::new();
    for &f in &fs {
        for k in 0..3 {
            let e = t.face_edges[f as usize][k];
            if e == NO_EDGE {
                continue;
            }
            if t.faces_of_edge(e).iter().filter(|g| fs.contains(g)).count() == 1 {
                let fv = w.faces[f as usize].v;
                sides.push((f, fv[k], fv[(k + 1) % 3]));
            }
        }
    }
    // side vertices: copies of the border corners, bottom row stays, top row moves with the cap
    let mut side_verts: Vec<[u32; 4]> = Vec::with_capacity(sides.len());
    for &(_, a, b) in &sides {
        let ra = root(a, &orig_of);
        let rb_ = root(b, &orig_of);
        let (a0, b0, a1, b1) = (w.copy_vertex(a), w.copy_vertex(b), w.copy_vertex(a), w.copy_vertex(b));
        orig_of.insert(a0, ra);
        orig_of.insert(a1, ra);
        orig_of.insert(b0, rb_);
        orig_of.insert(b1, rb_);
        side_verts.push([a0, b0, a1, b1]);
    }
    let cap: BTreeSet<u32> = fs.iter().flat_map(|&f| w.faces[f as usize].v).collect();
    let moving: Vec<u32> = cap.iter().copied().chain(side_verts.iter().flat_map(|s| [s[2], s[3]])).collect();
    for r in moving {
        let p = Vec3::from(w.m.positions[r as usize]) + off(r, &orig_of);
        w.m.positions[r as usize] = p.to_array();
    }
    for (&(f, ca, cb), sv) in sides.iter().zip(&side_verts) {
        let [a0, b0, a1, b1] = *sv;
        let p = |x: u32| Vec3::from(w.m.positions[x as usize]);
        let nrm = (p(b0) - p(a0)).cross(p(b1) - p(a0)).normalize_or_zero();
        if nrm != Vec3::ZERO {
            if let Some(ns) = w.m.normals.as_mut() {
                for x in [a0, b0, a1, b1] {
                    ns[x as usize] = nrm.to_array();
                }
            }
            if let Some(ts) = w.m.tangents.as_mut() {
                for x in [a0, b0, a1, b1] {
                    let tv = ts[x as usize];
                    let tt = Vec3::new(tv[0], tv[1], tv[2]);
                    let o = (tt - nrm * nrm.dot(tt)).normalize_or_zero();
                    let o = if o == Vec3::ZERO { nrm.any_orthonormal_vector() } else { o };
                    ts[x as usize] = [o.x, o.y, o.z, tv[3]];
                }
            }
        }
        let face = w.faces[f as usize];
        if side == SideUvs::Unroll {
            // top row keeps the cap's border UVs; the bottom row unrolls away from the cap at
            // the border edge's texel density (per UV set)
            let third = face.v.iter().copied().find(|&x| x != ca && x != cb);
            let p = |x: u32| Vec3::from(w.m.positions[x as usize]);
            let len = (p(b1) - p(a1)).length();
            let (ha, hb) = ((p(a1) - p(a0)).length(), (p(b1) - p(b0)).length());
            for uvs in w.m.uvs.iter_mut() {
                let ua = glam::Vec2::from(uvs[a1 as usize]);
                let ub = glam::Vec2::from(uvs[b1 as usize]);
                let du = ub - ua;
                if du.length() < 1e-9 || len < 1e-9 {
                    continue;
                }
                let s = du.length() / len;
                let mut perp = glam::Vec2::new(-du.y, du.x) / du.length();
                if let Some(c) = third {
                    if perp.dot(glam::Vec2::from(uvs[c as usize]) - ua) > 0.0 {
                        perp = -perp;
                    }
                }
                uvs[a0 as usize] = (ua + perp * s * ha).to_array();
                uvs[b0 as usize] = (ub + perp * s * hb).to_array();
            }
        }
        w.faces.push(WFace { v: [a0, b0, b1], sub: face.sub, src: Src::Copy(f), surf: face.surf });
        w.faces.push(WFace { v: [a0, b1, a1], sub: face.sub, src: Src::Copy(f), surf: face.surf });
    }
    let cap_old: BTreeSet<u32> = cap.iter().copied().filter(|&r| r < n_old).collect();
    let n_cap_copies = copies.len();
    let mut rb = w.finish(false);
    if o.direction == ExtrudeDirection::VertexNormals {
        // the cap changed shape: recompute its normals (sides keep their flat ones). The cap's
        // new vertices are the first `n_cap_copies` new ones (made by `separate`).
        let mut mask = mask_of(&rb, &cap_old, false);
        let mut k = 0usize;
        for (i, s) in rb.vsrc.iter().enumerate() {
            if !s.is_kept() {
                if k < n_cap_copies {
                    mask[i] = true;
                }
                k += 1;
            }
        }
        recompute_grouped(&mut rb.mesh, Some(&mask), NormalOptions::EDIT);
    }
    let faces_after = rb.kept_faces(&fs);
    Some((rb, faces_after, fs.len()))
}

// ------------------------------------------------------- weld / collapse --

/// Merge each cluster of logical vertices into one at its target position.
fn merge_clusters(c: &Ctx, clusters: &[(Vec<u32>, Vec3)], label: &str) -> R {
    use upfit_scene::edit_mesh::{attrs_of, read_attr, Attr};
    let t = &c.t;
    let clusters: Vec<&(Vec<u32>, Vec3)> = clusters.iter().filter(|(v, _)| v.len() > 1).collect();
    if clusters.is_empty() {
        return Ok(None);
    }
    let mut w = c.work();
    let attrs: Vec<Attr> = attrs_of(&w.m).into_iter().filter(|a| *a != Attr::Position).collect();
    let mut cl_of: HashMap<u32, u32> = HashMap::new();
    for (k, (vs, _)) in clusters.iter().enumerate() {
        for &v in vs {
            cl_of.insert(v, k as u32);
        }
    }
    let mut affected: BTreeSet<u32> = BTreeSet::new();
    let mut remap: HashMap<u32, u32> = HashMap::new();
    for (k, (vs, target)) in clusters.iter().enumerate() {
        let g = w.groups[t.members(vs[0])[0] as usize];
        let mut reps: HashMap<Vec<u8>, u32> = HashMap::new();
        for &l in vs {
            for &r in t.members(l) {
                w.m.positions[r as usize] = target.to_array();
                w.groups[r as usize] = g;
                // render vertices whose every other attribute matches become one
                let mut key: Vec<u8> = attrs.iter().flat_map(|&a| read_attr(&w.m, a, &[r]).unwrap_or_default()).collect();
                if let Some(ids) = &w.vids {
                    key.extend_from_slice(&ids[r as usize].to_le_bytes());
                }
                key.extend_from_slice(&(k as u32).to_le_bytes());
                match reps.get(&key) {
                    Some(&rep) => {
                        remap.insert(r, rep);
                    }
                    None => {
                        reps.insert(key, r);
                    }
                }
            }
            for &f in t.faces_of_vertex(l) {
                affected.extend(&c.m.indices[f as usize * 3..f as usize * 3 + 3]);
            }
        }
    }
    let lkey = |l: u32| -> u64 { cl_of.get(&l).map_or(l as u64, |&k| (1u64 << 40) + k as u64) };
    w.faces.retain(|f| {
        let Src::Kept(o) = f.src else { return true };
        let [a, b, cc] = t.faces[o as usize].map(lkey);
        a != b && b != cc && a != cc
    });
    for f in w.faces.iter_mut() {
        for x in f.v.iter_mut() {
            if let Some(&r) = remap.get(x) {
                *x = r;
            }
        }
    }
    let mut rb = w.finish(true);
    let mask = mask_of(&rb, &affected, false);
    recompute_grouped(&mut rb.mesh, Some(&mask), NormalOptions::EDIT);
    Ok(c.edit(label, &rb))
}

fn uf_find(p: &mut [usize], x: usize) -> usize {
    let mut r = x;
    while p[r] != r {
        r = p[r];
    }
    let mut y = x;
    while p[y] != r {
        let nx = p[y];
        p[y] = r;
        y = nx;
    }
    r
}

pub fn weld(s: &Scene, n: usize, sel: &SubSelection, o: WeldOptions) -> R {
    let c = Ctx::new(s, n)?;
    let t = &c.t;
    let verts: Vec<u32> = sel.vertex_set(t).into_iter().collect();
    // union-find over pairs closer than the tolerance (sweep along x)
    let mut parent: Vec<usize> = (0..verts.len()).collect();
    let mut order: Vec<usize> = (0..verts.len()).collect();
    order.sort_by(|&a, &b| t.positions[verts[a] as usize].x.total_cmp(&t.positions[verts[b] as usize].x));
    for i in 0..order.len() {
        let pi = t.positions[verts[order[i]] as usize];
        for &oj in &order[i + 1..] {
            let pj = t.positions[verts[oj] as usize];
            if pj.x - pi.x > o.tolerance {
                break;
            }
            if (pj - pi).length() <= o.tolerance {
                let (a, b) = (uf_find(&mut parent, order[i]), uf_find(&mut parent, oj));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for i in 0..verts.len() {
        let r = uf_find(&mut parent, i);
        groups.entry(r).or_default().push(verts[i]);
    }
    let clusters: Vec<(Vec<u32>, Vec3)> = groups
        .into_values()
        .filter(|v| v.len() > 1)
        .map(|v| {
            let ctr = v.iter().map(|&x| t.positions[x as usize]).sum::<Vec3>() / v.len() as f32;
            (v, ctr)
        })
        .collect();
    let merged: usize = clusters.iter().map(|c| c.0.len() - 1).sum();
    merge_clusters(&c, &clusters, &format!("Weld {}", plural(merged, "vertex")))
}

pub fn weld_target(s: &Scene, n: usize, from: u32, onto: u32) -> R {
    let c = Ctx::new(s, n)?;
    let nv = c.t.vertex_count() as u32;
    if from >= nv || onto >= nv {
        return Err(MeshError::Invalid(format!("target weld: vertex {} out of range ({nv} vertices)", from.max(onto))));
    }
    if from == onto {
        return Ok(None);
    }
    let target = c.t.positions[onto as usize];
    merge_clusters(&c, &[(vec![onto, from], target)], "Target weld")
}

pub fn collapse(s: &Scene, n: usize, sel: &SubSelection) -> R {
    let c = Ctx::new(s, n)?;
    let t = &c.t;
    let verts = sel.vertex_set(t);
    let clusters: Vec<(Vec<u32>, Vec3)> = vertex_islands(t, &verts)
        .into_iter()
        .filter(|v| v.len() > 1)
        .map(|v| {
            let ctr = v.iter().map(|&x| t.positions[x as usize]).sum::<Vec3>() / v.len() as f32;
            (v, ctr)
        })
        .collect();
    merge_clusters(&c, &clusters, "Collapse")
}

// ------------------------------------------------------------------- split --

/// Faces at logical vertex `v`, grouped into fans joined across edges at `v` where `cut` is
/// false. Fans in first-face order.
fn fans_at(t: &Topology, v: u32, cut: &dyn Fn(u32) -> bool) -> Vec<Vec<u32>> {
    let fs = t.faces_of_vertex(v);
    let mut parent: Vec<usize> = (0..fs.len()).collect();
    let mut by_edge: HashMap<u32, usize> = HashMap::new();
    for (i, &f) in fs.iter().enumerate() {
        for &e in &t.face_edges[f as usize] {
            if e == NO_EDGE || !t.edges[e as usize].contains(&v) || cut(e) {
                continue;
            }
            match by_edge.get(&e) {
                Some(&j) => {
                    let (a, b) = (uf_find(&mut parent, i), uf_find(&mut parent, j));
                    if a != b {
                        parent[a.max(b)] = a.min(b);
                    }
                }
                None => {
                    by_edge.insert(e, i);
                }
            }
        }
    }
    let mut out: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for i in 0..fs.len() {
        let r = uf_find(&mut parent, i);
        out.entry(r).or_default().push(fs[i]);
    }
    out.into_values().collect()
}

pub fn split(s: &Scene, n: usize, sel: &SubSelection) -> R {
    let c = Ctx::new(s, n)?;
    let t = &c.t;
    let mut w = c.work();
    let label;
    match sel.kind {
        ElementKind::Face => {
            let fs = c.faces(sel, FaceRule::Full);
            // only faces touching unselected ones can be split off
            let touches = fs.iter().any(|&f| t.faces[f as usize].iter().any(|&l| t.faces_of_vertex(l).iter().any(|g| !fs.contains(g))));
            if fs.is_empty() || !touches {
                return Ok(None);
            }
            w.separate(&fs);
            let g = w.fresh_group();
            for &f in &fs {
                for r in w.faces[f as usize].v {
                    w.groups[r as usize] = g;
                }
            }
            label = format!("Split {}", plural(fs.len(), "face"));
        }
        ElementKind::Vertex | ElementKind::Edge => {
            let cut_edges: BTreeSet<u32> = if sel.kind == ElementKind::Edge { sel.edge_set(t, FaceRule::Full) } else { BTreeSet::new() };
            let verts: BTreeSet<u32> = sel.vertex_set(t);
            let mut g = w.fresh_group();
            let mut changed = 0usize;
            for &v in &verts {
                let fans: Vec<Vec<u32>> = if sel.kind == ElementKind::Vertex { t.faces_of_vertex(v).iter().map(|&f| vec![f]).collect() } else { fans_at(t, v, &|e| cut_edges.contains(&e)) };
                for fan in fans.iter().skip(1) {
                    let mut map: BTreeMap<u32, u32> = BTreeMap::new();
                    for &f in fan {
                        let k = t.faces[f as usize].iter().position(|&x| x == v).unwrap();
                        let r = w.faces[f as usize].v[k];
                        let x = *map.entry(r).or_insert_with(|| {
                            let x = w.copy_vertex(r);
                            w.groups[x as usize] = g;
                            x
                        });
                        w.faces[f as usize].v[k] = x;
                    }
                    g += 1;
                    changed += 1;
                }
            }
            if changed == 0 {
                return Ok(None);
            }
            label = format!("Split {}", plural(verts.len(), "vertex"));
        }
    }
    let rb = w.finish(true);
    Ok(c.edit(&label, &rb))
}

// -------------------------------------------------------------------- flip --

pub fn flip(s: &Scene, n: usize, sel: &SubSelection) -> R {
    let c = Ctx::new(s, n)?;
    let fs = c.faces(sel, FaceRule::Full);
    if fs.is_empty() {
        return Ok(None);
    }
    let mut w = c.work();
    w.separate(&fs);
    let mut verts = BTreeSet::new();
    for &f in &fs {
        let face = &mut w.faces[f as usize];
        face.v.swap(1, 2);
        verts.extend(face.v);
    }
    for &r in &verts {
        if let Some(ns) = w.m.normals.as_mut() {
            let x = ns[r as usize];
            ns[r as usize] = [-x[0], -x[1], -x[2]];
        }
        if let Some(ts) = w.m.tangents.as_mut() {
            ts[r as usize][3] = -ts[r as usize][3];
        }
    }
    let rb = w.finish(true);
    Ok(c.edit(&format!("Flip {}", plural(fs.len(), "face")), &rb))
}

// ----------------------------------------------------------------- normals --

/// Recompute normals at logical vertices `verts`: faces around each are grouped into fans
/// joined across edges where `cut` is false; each fan gets one weighted normal, written to the
/// corners of faces where `assign` is true (render vertices split where one vertex needs two
/// normals). Unassigned corners keep their normal.
fn renormal(c: &Ctx, verts: &BTreeSet<u32>, assign: &dyn Fn(u32) -> bool, cut: &dyn Fn(u32) -> bool, weighting: Weighting, label: &str) -> R {
    let t = &c.t;
    let Some(old_n) = c.m.normals.as_ref() else { return Err(MeshError::Invalid(format!("mesh {} has no normals", c.m.name))) };
    let weight = |f: u32, v: u32| -> f32 {
        let fv = t.faces[f as usize];
        let k = fv.iter().position(|&x| x == v).unwrap_or(0);
        let p = fv.map(|x| t.positions[x as usize]);
        match weighting {
            Weighting::Angle => {
                let a = (p[(k + 1) % 3] - p[k]).normalize_or_zero();
                let b = (p[(k + 2) % 3] - p[k]).normalize_or_zero();
                a.dot(b).clamp(-1.0, 1.0).acos()
            }
            Weighting::Area => t.face_normal_raw(f).length() * 0.5,
            Weighting::Uniform => 1.0,
        }
    };
    // desired normal per (face, corner)
    let mut desired: HashMap<(u32, usize), [f32; 3]> = HashMap::new();
    for &v in verts {
        for fan in fans_at(t, v, cut) {
            let nrm = fan.iter().map(|&f| t.face_normal(f) * weight(f, v)).sum::<Vec3>().normalize_or_zero();
            if nrm == Vec3::ZERO {
                continue;
            }
            for &f in &fan {
                if assign(f) {
                    let k = t.faces[f as usize].iter().position(|&x| x == v).unwrap();
                    desired.insert((f, k), nrm.to_array());
                }
            }
        }
    }
    if desired.is_empty() {
        return Ok(None);
    }
    let mut w = c.work();
    let mut corners: BTreeMap<u32, Vec<(u32, usize)>> = BTreeMap::new();
    for (f, face) in w.faces.iter().enumerate() {
        for k in 0..3 {
            corners.entry(face.v[k]).or_default().push((f as u32, k));
        }
    }
    for (r, cs) in corners {
        // classes by desired normal bits; None = keep the stored normal
        let mut classes: Vec<(Option<[u32; 3]>, Vec<(u32, usize)>)> = Vec::new();
        for (f, k) in cs {
            let key = desired.get(&(f, k)).map(|n| n.map(f32::to_bits));
            match classes.iter_mut().find(|c| c.0 == key) {
                Some(c) => c.1.push((f, k)),
                None => classes.push((key, vec![(f, k)])),
            }
        }
        if let Some(p) = classes.iter().position(|c| c.0.is_none()) {
            let x = classes.remove(p);
            classes.insert(0, x);
        }
        for (i, (key, cs)) in classes.into_iter().enumerate() {
            let Some(bits) = key else { continue };
            let target = if i == 0 { r } else { w.copy_vertex(r) };
            w.m.normals.as_mut().unwrap()[target as usize] = bits.map(f32::from_bits);
            if target != r {
                for (f, k) in cs {
                    w.faces[f as usize].v[k] = target;
                }
            }
        }
    }
    // tangents follow the new normals (copies compare against their source's stored normal)
    let before: Vec<[f32; 3]> = (0..w.vertex_count()).map(|v| if v < old_n.len() { old_n[v] } else { old_n[w.vsrc[v].origin().unwrap_or(0) as usize] }).collect();
    let after = w.m.normals.clone().unwrap();
    crate::normals::reorthogonalise_tangents(&mut w.m, &before, &after);
    let rb = w.finish(true);
    Ok(c.edit(label, &rb))
}

pub fn recalc_normals(s: &Scene, n: usize, sel: &SubSelection, o: RecalcOptions) -> R {
    let c = Ctx::new(s, n)?;
    let t = &c.t;
    let fs: BTreeSet<u32> = if sel.is_empty() { (0..t.face_count() as u32).collect() } else { c.faces(sel, FaceRule::Full) };
    if fs.is_empty() {
        return Ok(None);
    }
    let verts: BTreeSet<u32> = fs.iter().flat_map(|&f| t.faces[f as usize]).collect();
    let cos_lim = o.angle_deg.clamp(0.0, 180.0).to_radians().cos();
    let cut = |e: u32| -> bool {
        let ef = t.faces_of_edge(e);
        if ef.len() != 2 {
            return true;
        }
        t.face_normal(ef[0]).dot(t.face_normal(ef[1])) < cos_lim - 1e-6
    };
    renormal(&c, &verts, &|f| fs.contains(&f), &cut, o.weighting, &format!("Recalculate normals ({})", plural(fs.len(), "face")))
}

pub fn set_edge_hardness(s: &Scene, n: usize, sel: &SubSelection, hard: bool) -> R {
    let c = Ctx::new(s, n)?;
    let t = &c.t;
    let edges = sel.edge_set(t, FaceRule::Full);
    if edges.is_empty() {
        return Ok(None);
    }
    let verts: BTreeSet<u32> = edges.iter().flat_map(|&e| t.edges[e as usize]).collect();
    let hard_now: BTreeSet<u32> = verts.iter().flat_map(|&v| t.edges_of_vertex(v).iter().copied()).filter(|&e| t.is_hard_edge(c.m, e)).collect();
    let cut = |e: u32| if edges.contains(&e) { hard } else { hard_now.contains(&e) };
    renormal(&c, &verts, &|_| true, &cut, Weighting::Angle, &format!("Set {} {}", plural(edges.len(), "edge"), if hard { "hard" } else { "soft" }))
}

// ------------------------------------------------------------------ mirror --

fn local_plane(c: &Ctx, p: Plane) -> (Vec3, Vec3) {
    if p.world {
        let w = c.scene.world_transform(c.node);
        let o = w.inverse().transform_point3(p.point);
        let n = (Mat3::from_mat4(w).transpose() * p.normal).normalize_or_zero();
        (o, n)
    } else {
        (p.point, p.normal.normalize_or_zero())
    }
}

pub fn mirror(s: &Scene, n: usize, sel: &SubSelection, o: MirrorOptions) -> R {
    let c = Ctx::new(s, n)?;
    let fs = c.faces(sel, FaceRule::Full);
    if fs.is_empty() {
        return Ok(None);
    }
    let (po, pn) = local_plane(&c, o.plane);
    if pn == Vec3::ZERO {
        return Err(MeshError::Invalid("mirror: plane normal is zero".into()));
    }
    let rp = move |p: Vec3| p - 2.0 * (p - po).dot(pn) * pn;
    let rd = move |d: Vec3| d - 2.0 * d.dot(pn) * pn;
    let reflect_vertex = |w: &mut Work, r: u32| {
        let p = rp(Vec3::from(w.m.positions[r as usize]));
        w.m.positions[r as usize] = p.to_array();
        if let Some(ns) = w.m.normals.as_mut() {
            ns[r as usize] = rd(Vec3::from(ns[r as usize])).to_array();
        }
        if let Some(ts) = w.m.tangents.as_mut() {
            let tv = ts[r as usize];
            let d = rd(Vec3::new(tv[0], tv[1], tv[2]));
            ts[r as usize] = [d.x, d.y, d.z, -tv[3]];
        }
    };
    let mut w = c.work();
    if o.copy {
        let g = w.fresh_group();
        let mut map: BTreeMap<u32, u32> = BTreeMap::new();
        for &f in &fs {
            let face = w.faces[f as usize];
            let v = face.v.map(|r| {
                *map.entry(r).or_insert_with(|| {
                    let x = w.copy_vertex(r);
                    w.groups[x as usize] = g;
                    x
                })
            });
            w.faces.push(WFace { v: [v[0], v[2], v[1]], sub: face.sub, src: Src::Copy(f), surf: face.surf });
        }
        for (&r, &x) in &map {
            reflect_vertex(&mut w, x);
            if let Some(tol) = o.weld_seam {
                let p = Vec3::from(c.m.positions[r as usize]);
                if (p - po).dot(pn).abs() <= tol {
                    // on the plane: same position and split group as the original = one logical vertex
                    w.m.positions[x as usize] = c.m.positions[r as usize];
                    w.groups[x as usize] = w.groups[r as usize];
                }
            }
        }
    } else {
        w.separate(&fs);
        let mut verts = BTreeSet::new();
        for &f in &fs {
            let face = &mut w.faces[f as usize];
            face.v.swap(1, 2);
            verts.extend(face.v);
        }
        for r in verts {
            reflect_vertex(&mut w, r);
        }
    }
    let rb = w.finish(true);
    Ok(c.edit(&format!("Mirror {}", plural(fs.len(), "face")), &rb))
}

// ------------------------------------------------------------ detach/attach --

/// Mesh made of faces `fs` of `m` (only the vertices they use), with its channels.
fn subset(m: &Mesh, ch: Channels, fs: &BTreeSet<u32>) -> Rebuilt {
    let mut w = Work::new(m, ch);
    w.faces.retain(|f| matches!(f.src, Src::Kept(x) if fs.contains(&x)));
    let mut out = w.finish(true);
    // also drop vertices that were already unused in the source
    let used: BTreeSet<u32> = out.mesh.indices.iter().copied().collect();
    if used.len() == out.mesh.positions.len() {
        return out;
    }
    let order: Vec<u32> = used.into_iter().collect();
    let mut remap = vec![u32::MAX; out.mesh.positions.len()];
    for (i, &v) in order.iter().enumerate() {
        remap[v as usize] = i as u32;
    }
    let b = upfit_scene::edit_mesh::VertexBlock::gather(&out.mesh, &order);
    out.mesh.positions = b.positions;
    out.mesh.normals = b.normals;
    out.mesh.tangents = b.tangents;
    out.mesh.uvs = b.uvs;
    out.mesh.colors = b.colors;
    for i in out.mesh.indices.iter_mut() {
        *i = remap[*i as usize];
    }
    out.channels.groups = order.iter().map(|&v| out.channels.groups[v as usize]).collect();
    out.channels.vertex_ids = out.channels.vertex_ids.as_ref().map(|ids| order.iter().map(|&v| ids[v as usize]).collect());
    out
}

fn unique_name(s: &Scene, base: &str) -> String {
    if !s.nodes.iter().any(|n| n.name == base) {
        return base.to_string();
    }
    (2..).map(|k| format!("{base}_{k}")).find(|x| !s.nodes.iter().any(|n| &n.name == x)).unwrap()
}

pub fn detach_outcome(s: &Scene, n: usize, sel: &SubSelection, o: &DetachOptions) -> Result<Option<OpOutcome>, MeshError> {
    let c = Ctx::new(s, n)?;
    let fs = c.faces(sel, FaceRule::Full);
    if fs.is_empty() {
        return Ok(None);
    }
    let src = &s.nodes[n];
    let Some(parent) = src.parent else { return Err(MeshError::Invalid(format!("detach: node '{}' has no parent (top-level mesh nodes are not supported)", src.name))) };
    let pos = s.nodes[parent].children.iter().position(|&x| x == n).map_or(s.nodes[parent].children.len(), |p| p + 1);
    let part = subset(c.m, c.channels(), &fs);
    let mut mesh = part.mesh;
    mesh.name = format!("{}_detached", c.m.name);
    mesh.source_id = None;
    let name = unique_name(s, o.name.as_deref().unwrap_or(&format!("{}_detached", src.name)));
    let mut node = Node::new(name.clone(), NodeKind::Mesh);
    node.local = src.local;
    node.lod = src.lod;
    node.stored_matrix = src.stored_matrix;
    node.flags = src.flags;
    node.source_class = src.source_class.clone();
    node.mesh = Some(s.meshes.len());
    let runs = upfit_scene::edit_collision::encode_runs;
    if let Some(ids) = &part.channels.vertex_ids {
        node.props.push((VERTEX_ID_PROP.to_string(), runs(ids)));
    }
    if let Some(sf) = &part.channels.surfaces {
        node.props.push((upfit_scene::edit_collision::COL_SURFACE_PROP.to_string(), runs(sf)));
    }
    if part.channels.groups.iter().any(|&g| g != 0) {
        node.props.push((SPLIT_GROUP_PROP.to_string(), runs(&part.channels.groups)));
    }
    for (k, v) in &src.props {
        if k == upfit_scene::edit_collision::COL_GENERATED_PROP {
            node.props.push((k.clone(), v.clone()));
        }
    }
    let new_index = s.nodes.len();
    let entry = LodNodeEntry { index: new_index, parent, pos, node, mesh_index: s.meshes.len(), mesh };
    let mut edits = Vec::new();
    if !o.keep_original {
        let mut w = c.work();
        w.faces.retain(|f| !matches!(f.src, Src::Kept(x) if fs.contains(&x)));
        let rb = w.finish(true);
        flatten_into(&mut edits, c.edit("Detach", &rb));
    }
    let label = format!("Detach {} to {name}", plural(fs.len(), "face"));
    edits.push(SceneEdit::LodNodes(Box::new(LodNodesEdit { label: label.clone(), remove: vec![], insert: vec![entry] })));
    Ok(Some(OpOutcome { edit: SceneEdit::Batch { label, edits }, faces_after: BTreeSet::new(), new_node: Some(new_index), face_map: None }))
}

pub fn detach(s: &Scene, n: usize, sel: &SubSelection, o: &DetachOptions) -> R {
    Ok(detach_outcome(s, n, sel, o)?.map(|x| x.edit))
}

pub fn attach(s: &Scene, n: usize, other: usize) -> R {
    let c = Ctx::new(s, n)?;
    let (omi, om) = node_mesh(s, other)?;
    if other == n || omi == c.mi {
        return Err(MeshError::Invalid("attach: a node cannot be attached to itself".into()));
    }
    let on = &s.nodes[other];
    if !on.children.is_empty() {
        return Err(MeshError::Invalid(format!("attach: '{}' has child nodes; move them first", on.name)));
    }
    let Some(oparent) = on.parent else { return Err(MeshError::Invalid(format!("attach: '{}' has no parent", on.name))) };
    if crate::mesh_users(s, omi).len() > 1 {
        return Err(MeshError::Invalid(format!("attach: the mesh of '{}' is shared by other nodes", on.name)));
    }
    if let Err(e) = upfit_scene::edit_mesh::check_mesh(om) {
        return Err(MeshError::Layout(format!("attach: mesh of '{}': {e}", on.name)));
    }
    let xf = s.world_transform(n).inverse() * s.world_transform(other);
    let lin = Mat3::from_mat4(xf);
    let nrm_m = lin.inverse().transpose();
    let mirrored = lin.determinant() < 0.0;
    let och = Channels::of_node(s, other, om);
    let mut w = c.work();
    let base = w.vertex_count() as u32;
    let g = w.fresh_group();
    for v in 0..om.positions.len() {
        let m = &mut w.m;
        m.positions.push(xf.transform_point3(Vec3::from(om.positions[v])).to_array());
        if let Some(ns) = m.normals.as_mut() {
            let x = om.normals.as_ref().map_or(Vec3::Y, |n| Vec3::from(n[v]));
            ns.push((nrm_m * x).normalize_or_zero().to_array());
        }
        if let Some(ts) = m.tangents.as_mut() {
            let x = om.tangents.as_ref().map_or([1.0, 0.0, 0.0, 1.0], |t| t[v]);
            let d = (lin * Vec3::new(x[0], x[1], x[2])).normalize_or_zero();
            ts.push([d.x, d.y, d.z, if mirrored { -x[3] } else { x[3] }]);
        }
        for (k, u) in m.uvs.iter_mut().enumerate() {
            u.push(om.uvs.get(k).map_or([0.0, 0.0], |s| s[v]));
        }
        for (k, col) in m.colors.iter_mut().enumerate() {
            col.push(om.colors.get(k).map_or([255; 4], |s| s[v]));
        }
        if let Some(ids) = w.vids.as_mut() {
            ids.push(och.vertex_ids.as_ref().map_or(0, |x| x[v]));
        }
        // the attached piece stays a separate logical piece (its own split groups shifted)
        w.groups.push(g + och.groups[v]);
        w.vsrc.push(Src::New);
    }
    let default_surf = w.faces.first().map_or(0, |f| f.surf);
    for sm in &om.submeshes {
        let sub = w.sub_for(sm.material);
        for f in (sm.start / 3)..((sm.start + sm.count) / 3) {
            let i = f as usize * 3;
            let mut v = [om.indices[i] + base, om.indices[i + 1] + base, om.indices[i + 2] + base];
            if mirrored {
                v.swap(1, 2);
            }
            let surf = och.surfaces.as_ref().map_or(default_surf, |x| x[f as usize]);
            w.faces.push(WFace { v, sub, src: Src::New, surf });
        }
    }
    let rb = w.finish(false);
    let label = format!("Attach {} to {}", on.name, s.nodes[n].name);
    let mut edits = Vec::new();
    flatten_into(&mut edits, c.edit(&label, &rb));
    let pos = s.nodes[oparent].children.iter().position(|&x| x == other).unwrap_or(0);
    let mut unlinked = on.clone();
    unlinked.parent = None;
    unlinked.children.clear();
    edits.push(SceneEdit::LodNodes(Box::new(LodNodesEdit { label: label.clone(), remove: vec![LodNodeEntry { index: other, parent: oparent, pos, node: unlinked, mesh_index: omi, mesh: om.clone() }], insert: vec![] })));
    Ok(Some(SceneEdit::Batch { label, edits }))
}

// -------------------------------------------------------------------- info --

pub fn info(s: &Scene, n: usize) -> Result<MeshInfo, MeshError> {
    let (mi, m) = node_mesh(s, n)?;
    let t = Topology::for_node(s, n, m);
    let mut per_mat: BTreeMap<usize, usize> = BTreeMap::new();
    for sm in &m.submeshes {
        *per_mat.entry(sm.material).or_default() += sm.count as usize / 3;
    }
    let ne = t.edge_count() as u32;
    Ok(MeshInfo {
        node: n,
        name: s.nodes[n].name.clone(),
        mesh: mi,
        render_vertices: m.positions.len(),
        logical_vertices: t.vertex_count(),
        edges: t.edge_count(),
        faces: t.face_count(),
        border_edges: (0..ne).filter(|&e| t.faces_of_edge(e).len() == 1).count(),
        non_manifold_edges: (0..ne).filter(|&e| t.faces_of_edge(e).len() > 2).count(),
        hard_edges: (0..ne).filter(|&e| t.faces_of_edge(e).len() == 2 && t.is_hard_edge(m, e)).count(),
        degenerate_faces: t.face_edges.iter().filter(|fe| fe.contains(&NO_EDGE)).count(),
        submeshes: m.submeshes.len(),
        uv_sets: m.uvs.len(),
        color_sets: m.colors.len(),
        has_normals: m.normals.is_some(),
        has_tangents: m.tangents.is_some(),
        shared_with: crate::mesh_users(s, mi).into_iter().filter(|&x| x != n).collect(),
        faces_per_material: per_mat,
    })
}
