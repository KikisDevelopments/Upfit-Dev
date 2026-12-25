//! Applying per-corner UVs to a mesh: split / merge render vertices, recompute tangents.
//!
//! Every UV edit is expressed as "face corner -> new UV on channel `ch`". A render vertex whose
//! corners all get the same UV is changed in place; one whose corners get different UVs is
//! split (the group that keeps an unedited corner, else the largest group, keeps the vertex;
//! the others get copies with every other attribute and per-vertex property identical). After
//! the change, an edited render vertex that became identical in EVERY attribute (and split
//! group, light id, pins) to another render vertex is merged into the lower-numbered one.
//! Tangents: when `ch == 0` and the mesh stores tangents, the tangent of every render vertex
//! whose UV0 changed is recomputed from the faces around it (per-face UV gradients, accumulated
//! by area, orthonormalised to the normal) using the mesh's own sign convention (calibrated
//! against untouched vertices); every other tangent stays bit-for-bit.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use glam::{Vec2, Vec3};
use upfit_scene::Scene;

use super::UvEdit;
use crate::build::{scene_edit, Channels, Work};
use crate::{mesh_users, node_mesh, MeshError};

fn bits(uv: [f32; 2]) -> (u32, u32) {
    (uv[0].to_bits(), uv[1].to_bits())
}

/// Corner targets: face -> new UV per corner (`None` = keep).
pub(crate) type Corners = BTreeMap<u32, [Option<[f32; 2]>; 3]>;

thread_local! {
    static FACE_MASK: std::cell::RefCell<Option<std::rc::Rc<BTreeSet<u32>>>> = const { std::cell::RefCell::new(None) };
}

/// Run UV operations that may only change the UVs of `faces` (the UV editor shows
/// one material, and an island can run on into faces of another, hidden one). Corners of other
/// faces keep their UVs; a UV vertex shared with them is split. `None` = no restriction.
pub fn with_faces<R>(faces: Option<BTreeSet<u32>>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<std::rc::Rc<BTreeSet<u32>>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FACE_MASK.with(|m| *m.borrow_mut() = self.0.take());
        }
    }
    let _restore = Restore(FACE_MASK.with(|m| m.replace(faces.map(std::rc::Rc::new))));
    f()
}

/// Apply `targets` on channel `ch` of `node` as ONE edit labelled `label`.
pub(crate) fn apply_corners(scene: &Scene, node: usize, ch: u8, targets: &Corners, label: &str) -> Result<UvEdit, MeshError> {
    let (mi, m) = node_mesh(scene, node)?;
    let c = ch as usize;
    if c >= m.uvs.len() {
        return Err(MeshError::Invalid(format!("mesh has no UV channel {ch}")));
    }
    if let Err(e) = upfit_scene::edit_mesh::check_mesh(m) {
        return Err(MeshError::Layout(format!("mesh {mi} ({}): {e}", m.name)));
    }
    let mut out = UvEdit::default();
    let users = mesh_users(scene, mi);
    if users.len() > 1 {
        out.notes.push(format!("mesh is shared by {} nodes: the UV change shows on all of them", users.len()));
    }
    let mut w = Work::new(m, Channels::of_node(scene, node, m));
    // original face id -> work face index
    let mut wf_of = vec![u32::MAX; m.indices.len() / 3];
    for (i, f) in w.faces.iter().enumerate() {
        if let crate::build::Src::Kept(o) = f.src {
            wf_of[o as usize] = i as u32;
        }
    }
    let n_old = w.vertex_count();
    let vf = w.vertex_faces();
    let mut touched: BTreeSet<u32> = BTreeSet::new();
    let mut want: HashMap<(u32, u8), [f32; 2]> = HashMap::new();
    let mask = FACE_MASK.with(|m| m.borrow().clone());
    for (&f, t) in targets {
        if mask.as_ref().is_some_and(|m| !m.contains(&f)) {
            continue;
        }
        let Some(&wf) = wf_of.get(f as usize) else { continue };
        if wf == u32::MAX {
            continue;
        }
        for k in 0..3 {
            if let Some(uv) = t[k] {
                want.insert((wf, k as u8), uv);
                touched.insert(w.faces[wf as usize].v[k]);
            }
        }
    }
    let mut changed: BTreeSet<u32> = BTreeSet::new();
    for &r in &touched {
        // (uv bits, corners, has an unedited corner)
        let mut groups: Vec<((u32, u32), Vec<(u32, u8)>, bool)> = Vec::new();
        let cur = w.m.uvs[c][r as usize];
        for &wf in &vf[r as usize] {
            for k in 0..3u8 {
                if w.faces[wf as usize].v[k as usize] != r {
                    continue;
                }
                let (uv, edited) = match want.get(&(wf, k)) {
                    Some(&uv) => (uv, true),
                    None => (cur, false),
                };
                let key = bits(uv);
                match groups.iter_mut().find(|g| g.0 == key) {
                    Some(g) => {
                        g.1.push((wf, k));
                        g.2 |= !edited;
                    }
                    None => groups.push((key, vec![(wf, k)], !edited)),
                }
            }
        }
        if groups.is_empty() {
            continue;
        }
        let keep = groups.iter().position(|g| g.2).unwrap_or_else(|| {
            let mut best = 0;
            for (i, g) in groups.iter().enumerate() {
                if g.1.len() > groups[best].1.len() {
                    best = i;
                }
            }
            best
        });
        for (i, g) in groups.iter().enumerate() {
            let uv = [f32::from_bits(g.0 .0), f32::from_bits(g.0 .1)];
            let v = if i == keep {
                r
            } else {
                let nv = w.copy_vertex(r);
                out.split_vertices += 1;
                for &(wf, k) in &g.1 {
                    w.faces[wf as usize].v[k as usize] = nv;
                }
                nv
            };
            if bits(w.m.uvs[c][v as usize]) != g.0 || v >= n_old as u32 {
                w.m.uvs[c][v as usize] = uv;
                changed.insert(v);
            }
        }
    }
    if c == 0 && w.m.tangents.is_some() && w.m.normals.is_some() && !changed.is_empty() {
        out.tangents_recomputed = recompute_tangents(&mut w, &changed, m);
    }
    out.merged_vertices = merge_identical(&mut w, &changed);
    let rb = w.finish(true);
    out.edit = scene_edit(scene, node, mi, label, &rb);
    Ok(out)
}

/// Per-face tangent (dP/du) and bitangent (dP/dv) from positions and UV0, plus 2x area.
fn face_tb(p: [Vec3; 3], t: [Vec2; 3]) -> Option<(Vec3, Vec3, f32)> {
    let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
    let (d1, d2) = (t[1] - t[0], t[2] - t[0]);
    let det = d1.x * d2.y - d2.x * d1.y;
    if det.abs() < 1e-20 {
        return None;
    }
    let r = 1.0 / det;
    let tan = (e1 * d2.y - e2 * d1.y) * r;
    let bit = (e2 * d1.x - e1 * d2.x) * r;
    let area = e1.cross(e2).length();
    Some((tan, bit, area))
}

/// Raw (tangent, bitangent) sums at each vertex of `verts` over the current work faces.
fn accumulate(w: &Work, verts: &BTreeSet<u32>) -> HashMap<u32, (Vec3, Vec3)> {
    let mut acc: HashMap<u32, (Vec3, Vec3)> = verts.iter().map(|&v| (v, (Vec3::ZERO, Vec3::ZERO))).collect();
    for f in &w.faces {
        if !f.v.iter().any(|v| verts.contains(v)) {
            continue;
        }
        let p = f.v.map(|v| Vec3::from(w.m.positions[v as usize]));
        let t = f.v.map(|v| Vec2::from(w.m.uvs[0][v as usize]));
        let Some((tan, bit, area)) = face_tb(p, t) else { continue };
        for &v in &f.v {
            if let Some(a) = acc.get_mut(&v) {
                a.0 += tan.normalize_or_zero() * area;
                a.1 += bit.normalize_or_zero() * area;
            }
        }
    }
    acc
}

fn orthonormal(n: Vec3, t: Vec3, b: Vec3) -> Option<(Vec3, f32)> {
    let t = (t - n * n.dot(t)).normalize_or_zero();
    if t == Vec3::ZERO {
        return None;
    }
    let w = if n.cross(t).dot(b) < 0.0 { -1.0 } else { 1.0 };
    Some((t, w))
}

/// Recompute tangents of `changed`; returns how many were written.
fn recompute_tangents(w: &mut Work, changed: &BTreeSet<u32>, old: &upfit_scene::Mesh) -> usize {
    // calibrate the mesh's own convention on up to 256 untouched used vertices
    let used: BTreeSet<u32> = w.faces.iter().flat_map(|f| f.v).collect();
    let step = (old.positions.len() / 256).max(1);
    let sample: BTreeSet<u32> = (0..old.positions.len() as u32).step_by(step).filter(|v| !changed.contains(v) && used.contains(v)).collect();
    let (mut t_agree, mut t_n, mut w_agree) = (0i32, 0i32, 0i32);
    let ns = w.m.normals.clone().unwrap();
    let ts = w.m.tangents.clone().unwrap();
    for (v, (t, b)) in accumulate(w, &sample) {
        let n = Vec3::from(ns[v as usize]);
        let Some((tc, wc)) = orthonormal(n, t, b) else { continue };
        let st = ts[v as usize];
        let d = tc.dot(Vec3::new(st[0], st[1], st[2]));
        if d.abs() > 0.5 {
            t_n += 1;
            t_agree += (d > 0.0) as i32;
            let ws = if d > 0.0 { wc } else { -wc };
            w_agree += ((ws > 0.0) == (st[3] > 0.0)) as i32;
        }
    }
    let t_sign = if t_n > 0 && t_agree * 2 < t_n { -1.0f32 } else { 1.0 };
    let w_sign = if t_n > 0 && w_agree * 2 < t_n { -1.0f32 } else { 1.0 };
    let acc = accumulate(w, changed);
    let mut count = 0;
    let tans = w.m.tangents.as_mut().unwrap();
    for (&v, &(t, b)) in &acc {
        let n = Vec3::from(ns[v as usize]);
        let Some((tc, wc)) = orthonormal(n, t, b) else { continue };
        let tc = tc * t_sign;
        let ws = wc * t_sign * w_sign;
        let nt = [tc.x, tc.y, tc.z, ws];
        if tans[v as usize].map(f32::to_bits) != nt.map(f32::to_bits) {
            tans[v as usize] = nt;
            count += 1;
        }
    }
    count
}

/// Merge each vertex of `changed` into an identical (all attributes + per-vertex data) used
/// render vertex at the same position with a lower index. Returns the number merged.
fn merge_identical(w: &mut Work, changed: &BTreeSet<u32>) -> usize {
    if changed.is_empty() {
        return 0;
    }
    let key = |w: &Work, v: usize| -> Vec<u32> {
        let m = &w.m;
        let mut k: Vec<u32> = m.positions[v].iter().map(|x| x.to_bits()).collect();
        if let Some(n) = &m.normals {
            k.extend(n[v].iter().map(|x| x.to_bits()));
        }
        if let Some(t) = &m.tangents {
            k.extend(t[v].iter().map(|x| x.to_bits()));
        }
        for u in &m.uvs {
            k.extend(u[v].iter().map(|x| x.to_bits()));
        }
        for c in &m.colors {
            k.push(u32::from_le_bytes(c[v]));
        }
        k.push(w.groups[v]);
        if let Some(ids) = &w.vids {
            k.push(ids[v]);
        }
        for (_, vals) in &w.vextra {
            k.push(vals[v]);
        }
        k
    };
    let pos_of = |w: &Work, v: usize| w.m.positions[v].map(f32::to_bits);
    let wanted: BTreeSet<[u32; 3]> = changed.iter().map(|&v| pos_of(w, v as usize)).collect();
    let used: BTreeSet<u32> = w.faces.iter().flat_map(|f| f.v).collect();
    let mut first: HashMap<Vec<u32>, u32> = HashMap::new();
    let mut remap: HashMap<u32, u32> = HashMap::new();
    for &v in &used {
        if !wanted.contains(&pos_of(w, v as usize)) {
            continue;
        }
        let k = key(w, v as usize);
        match first.get(&k) {
            Some(&f) if changed.contains(&v) || changed.contains(&f) => {
                remap.insert(v, f);
            }
            Some(_) => {}
            None => {
                first.insert(k, v);
            }
        }
    }
    if remap.is_empty() {
        return 0;
    }
    for f in w.faces.iter_mut() {
        for x in f.v.iter_mut() {
            if let Some(&t) = remap.get(x) {
                *x = t;
            }
        }
    }
    remap.len()
}

/// Corner targets that move every corner of the faces around the UV vertices in `new_uv`
/// (UV vertex -> new UV) of topology `t`.
pub(crate) fn corners_from_verts(t: &super::UvTopology, new_uv: &BTreeMap<u32, [f32; 2]>) -> Corners {
    let mut out = Corners::new();
    for (&u, &uv) in new_uv {
        for &f in t.faces_of_vertex(u) {
            let e = out.entry(f).or_insert([None; 3]);
            for k in 0..3 {
                if t.faces[f as usize][k] == u {
                    e[k] = Some(uv);
                }
            }
        }
    }
    out
}
