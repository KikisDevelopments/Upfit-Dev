//! Bodies of the UV edit operations (channels, seams, pins, transforms, weld, stitch, split,
//! align, relax, reset, projections, layout export).

use std::collections::{BTreeMap, BTreeSet};

use glam::DVec3;
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_collision::{decode_runs, encode_runs};
use upfit_scene::edit_mesh::{MeshEdit, MeshStep};
use upfit_scene::Scene;

use super::apply::{apply_corners, corners_from_verts, Corners};
use super::layout::LayoutOptions;
use super::pack::PackOptions;
use super::pack_impl::pack_with_areas;
use super::project::{ProjectOptions, Projection};
use super::topology::{Dsu, UvSelection, UvTopology};
use super::*;
use crate::topo::NO_EDGE;
use crate::{node_mesh, MeshError, Topology};

/// Most texcoord channels a RAGE vertex declaration can carry.
pub const MAX_CHANNELS: usize = 8;

fn node_prop<'a>(scene: &'a Scene, node: usize, key: &str) -> Option<&'a str> {
    scene.nodes.get(node)?.props.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn set_prop(scene: &Scene, node: usize, key: &str, to: Option<String>) -> Option<SceneEdit> {
    let from = node_prop(scene, node, key).map(str::to_string);
    // an existing property is emptied, never removed: removing it would put it back at the end
    // of the node's property list on undo (props are ordered; undo must be byte-identical)
    let to = if to.is_none() && from.is_some() { Some(String::new()) } else { to };
    (from != to).then(|| SceneEdit::SetNodeProp { node, key: key.to_string(), from, to })
}

fn batch(label: &str, mut edits: Vec<SceneEdit>) -> Option<SceneEdit> {
    match edits.len() {
        0 => None,
        1 => edits.pop(),
        _ => Some(SceneEdit::Batch { label: label.to_string(), edits }),
    }
}

fn runs_or_none(v: &[u32]) -> Option<String> {
    if v.iter().all(|&x| x == 0) {
        None
    } else {
        Some(encode_runs(v))
    }
}

// ---------------------------------------------------------------------------------------------
// Channels

/// Pin-property renames when channel `at` is inserted (`+1`) or removed (`-1`).
fn pin_shift(scene: &Scene, node: usize, n_ch: usize, at: usize, insert: bool) -> Vec<SceneEdit> {
    let mut out = Vec::new();
    let get = |c: usize| node_prop(scene, node, &pin_prop(c as u8)).map(str::to_string);
    if insert {
        // new layout: pins[c+1] = old pins[c] for c >= at; pins[at] = none
        for c in at..=n_ch {
            let new = if c == at { None } else { get(c - 1) };
            if let Some(e) = set_prop(scene, node, &pin_prop(c as u8), new) {
                out.push(e);
            }
        }
    } else {
        for c in at..n_ch {
            let new = if c + 1 < n_ch { get(c + 1) } else { None };
            if let Some(e) = set_prop(scene, node, &pin_prop(c as u8), new) {
                out.push(e);
            }
        }
    }
    out
}

pub(super) fn add_channel(scene: &Scene, node: usize, at: Option<u8>, init: ChannelInit) -> Result<UvEdit, MeshError> {
    let (mi, m) = node_mesh(scene, node)?;
    let n = m.uvs.len();
    let at = at.map_or(n, |a| a as usize);
    if at > n {
        return Err(MeshError::Invalid(format!("cannot add UV channel {at}: the mesh has {n} channel(s)")));
    }
    if n >= MAX_CHANNELS {
        return Err(MeshError::Invalid(format!("the mesh already has {n} UV channels (RAGE maximum {MAX_CHANNELS})")));
    }
    let values: Vec<[f32; 2]> = match init {
        ChannelInit::Zero => vec![[0.0, 0.0]; m.positions.len()],
        ChannelInit::CopyOf(c) => m.uvs.get(c as usize).cloned().ok_or_else(|| MeshError::Invalid(format!("no UV channel {c} to copy")))?,
    };
    let me = MeshEdit { label: format!("Add UV channel {at}"), mesh: mi, steps: vec![MeshStep::insert_uv_set(at as u8, &values)] };
    let mut edits = vec![SceneEdit::Mesh(Box::new(me))];
    edits.extend(pin_shift(scene, node, n, at, true));
    Ok(UvEdit { edit: batch(&format!("Add UV channel {at}"), edits), ..Default::default() })
}

pub(super) fn remove_channel(scene: &Scene, node: usize, channel: u8) -> Result<UvEdit, MeshError> {
    let (mi, m) = node_mesh(scene, node)?;
    let n = m.uvs.len();
    if channel as usize >= n {
        return Err(MeshError::Invalid(format!("no UV channel {channel} (the mesh has {n})")));
    }
    if n == 1 {
        return Err(MeshError::Invalid("cannot remove the only UV channel: export needs one (use a projection or reset to start over)".into()));
    }
    let step = MeshStep::remove_uv_set(m, channel).expect("checked");
    let me = MeshEdit { label: format!("Remove UV channel {channel}"), mesh: mi, steps: vec![step] };
    let mut edits = vec![SceneEdit::Mesh(Box::new(me))];
    edits.extend(pin_shift(scene, node, n, channel as usize, false));
    Ok(UvEdit { edit: batch(&format!("Remove UV channel {channel}"), edits), notes: vec!["render vertices that differed only in the removed channel stay separate (export is unaffected)".into()], ..Default::default() })
}

pub(super) fn copy_channel(scene: &Scene, node: usize, from: u8, to: u8, faces: Option<&BTreeSet<u32>>) -> Result<UvEdit, MeshError> {
    let (mi, m) = node_mesh(scene, node)?;
    let n = m.uvs.len();
    if from as usize >= n {
        return Err(MeshError::Invalid(format!("no UV channel {from} (the mesh has {n})")));
    }
    if from == to {
        return Ok(UvEdit::default());
    }
    if to as usize > n {
        return Err(MeshError::Invalid(format!("cannot copy to UV channel {to}: the mesh has {n} channel(s), the target must exist or be {n}")));
    }
    if to as usize == n {
        // new channel
        let values: Vec<[f32; 2]> = match faces {
            None => m.uvs[from as usize].clone(),
            Some(fs) => {
                let mut v = vec![[0.0f32; 2]; m.positions.len()];
                for &f in fs {
                    for k in 0..3 {
                        if let Some(&r) = m.indices.get(f as usize * 3 + k) {
                            v[r as usize] = m.uvs[from as usize][r as usize];
                        }
                    }
                }
                v
            }
        };
        if n >= MAX_CHANNELS {
            return Err(MeshError::Invalid(format!("the mesh already has {n} UV channels (RAGE maximum {MAX_CHANNELS})")));
        }
        let label = format!("Copy UV{from} to new UV{to}");
        let me = MeshEdit { label: label.clone(), mesh: mi, steps: vec![MeshStep::insert_uv_set(to, &values)] };
        return Ok(UvEdit { edit: Some(SceneEdit::Mesh(Box::new(me))), ..Default::default() });
    }
    let all: BTreeSet<u32>;
    let fs = match faces {
        Some(f) => f,
        None => {
            all = (0..(m.indices.len() / 3) as u32).collect();
            &all
        }
    };
    let src = &m.uvs[from as usize];
    let mut c = Corners::new();
    for &f in fs {
        let i = f as usize * 3;
        if i + 2 >= m.indices.len() {
            continue;
        }
        c.insert(f, [0, 1, 2].map(|k| Some(src[m.indices[i + k] as usize])));
    }
    apply_corners(scene, node, to, &c, &format!("Copy UV{from} to UV{to}"))
}

// ---------------------------------------------------------------------------------------------
// Seams and pins

fn seam_bits(scene: &Scene, node: usize, nf: usize) -> Vec<u32> {
    node_prop(scene, node, SEAM_PROP).and_then(decode_runs).filter(|v| v.len() == nf).unwrap_or_else(|| vec![0; nf])
}

pub(super) fn marked_seams(scene: &Scene, node: usize) -> Result<BTreeSet<u32>, MeshError> {
    let (_, m) = node_mesh(scene, node)?;
    let t = Topology::for_node(scene, node, m);
    let bits = seam_bits(scene, node, m.indices.len() / 3);
    let mut out = BTreeSet::new();
    for (f, &b) in bits.iter().enumerate() {
        for k in 0..3 {
            if b & (1 << k) != 0 && t.face_edges[f][k] != NO_EDGE {
                out.insert(t.face_edges[f][k]);
            }
        }
    }
    Ok(out)
}

fn write_seams(scene: &Scene, node: usize, t: &Topology, edges: &BTreeSet<u32>, label: &str) -> UvEdit {
    let mut bits = vec![0u32; t.face_count()];
    for &e in edges {
        if (e as usize) >= t.edge_count() {
            continue;
        }
        for &f in t.faces_of_edge(e) {
            for k in 0..3 {
                if t.face_edges[f as usize][k] == e {
                    bits[f as usize] |= 1 << k;
                }
            }
        }
    }
    let edit = set_prop(scene, node, SEAM_PROP, runs_or_none(&bits)).map(|e| match e {
        SceneEdit::SetNodeProp { .. } => SceneEdit::Batch { label: label.to_string(), edits: vec![e] },
        x => x,
    });
    UvEdit { edit, ..Default::default() }
}

pub(super) fn mark_seams(scene: &Scene, node: usize, edges: &BTreeSet<u32>, mark: bool) -> Result<UvEdit, MeshError> {
    let (_, m) = node_mesh(scene, node)?;
    let t = Topology::for_node(scene, node, m);
    let mut cur = marked_seams(scene, node)?;
    if mark {
        cur.extend(edges.iter().copied().filter(|&e| (e as usize) < t.edge_count()));
    } else {
        cur.retain(|e| !edges.contains(e));
    }
    Ok(write_seams(scene, node, &t, &cur, if mark { "Mark seams" } else { "Clear seams" }))
}

pub(super) fn clear_all_seams(scene: &Scene, node: usize) -> Result<UvEdit, MeshError> {
    let (_, m) = node_mesh(scene, node)?;
    let t = Topology::for_node(scene, node, m);
    Ok(write_seams(scene, node, &t, &BTreeSet::new(), "Clear all seams"))
}

pub(super) fn seams_from_islands(scene: &Scene, node: usize, channel: u8, replace: bool) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let mut cur = if replace { BTreeSet::new() } else { t.marked_seams.clone() };
    cur.extend(t.seam_edges());
    Ok(write_seams(scene, node, &t.topo, &cur, "Seams from islands"))
}

pub(super) fn seams_from_angle(scene: &Scene, node: usize, angle_deg: f32, hard_edges: bool) -> Result<UvEdit, MeshError> {
    let (_, m) = node_mesh(scene, node)?;
    let t = Topology::for_node(scene, node, m);
    let mut cur = marked_seams(scene, node)?;
    let cos_lim = angle_deg.to_radians().cos();
    for e in 0..t.edge_count() as u32 {
        let fs = t.faces_of_edge(e);
        if fs.len() != 2 {
            continue;
        }
        let by_angle = angle_deg > 0.0 && t.face_normal(fs[0]).dot(t.face_normal(fs[1])) < cos_lim;
        if by_angle || (hard_edges && t.is_hard_edge(m, e)) {
            cur.insert(e);
        }
    }
    Ok(write_seams(scene, node, &t, &cur, "Seams from angle"))
}

pub(super) fn set_pins(scene: &Scene, node: usize, channel: u8, uv_verts: &BTreeSet<u32>, pin: bool) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let (_, m) = node_mesh(scene, node)?;
    let key = pin_prop(channel);
    let mut v = node_prop(scene, node, &key).and_then(decode_runs).filter(|v| v.len() == m.positions.len()).unwrap_or_else(|| vec![0; m.positions.len()]);
    for &u in uv_verts {
        if (u as usize) < t.vertex_count() {
            for &r in t.members(u) {
                v[r as usize] = pin as u32;
            }
        }
    }
    let edit = set_prop(scene, node, &key, runs_or_none(&v)).map(|e| SceneEdit::Batch { label: if pin { "Pin UVs".into() } else { "Unpin UVs".into() }, edits: vec![e] });
    Ok(UvEdit { edit, ..Default::default() })
}

// ---------------------------------------------------------------------------------------------
// Transforms

fn centre(t: &UvTopology, vs: &BTreeSet<u32>, bounds: bool) -> [f32; 2] {
    if bounds {
        let (lo, hi) = t.bounds(vs.iter().copied()).unwrap_or(([0.0; 2], [0.0; 2]));
        return [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1])];
    }
    let n = vs.len().max(1) as f64;
    let (mut x, mut y) = (0.0f64, 0.0f64);
    for &u in vs {
        x += t.uv[u as usize][0] as f64;
        y += t.uv[u as usize][1] as f64;
    }
    [(x / n) as f32, (y / n) as f32]
}

/// Pivot per selected UV vertex.
fn pivots(t: &UvTopology, vs: &BTreeSet<u32>, pivot: UvPivot) -> BTreeMap<u32, [f32; 2]> {
    match pivot {
        UvPivot::IndividualOrigins => {
            let mut by: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
            for &u in vs {
                by.entry(t.island_of_vertex(u).unwrap_or(u32::MAX)).or_default().insert(u);
            }
            let mut out = BTreeMap::new();
            for (_, set) in by {
                let c = centre(t, &set, true);
                for u in set {
                    out.insert(u, c);
                }
            }
            out
        }
        p => {
            let c = match p {
                UvPivot::SelectionCenter => centre(t, vs, false),
                UvPivot::BoundsCenter => centre(t, vs, true),
                UvPivot::Point(c) => c,
                UvPivot::IndividualOrigins => unreachable!(),
            };
            vs.iter().map(|&u| (u, c)).collect()
        }
    }
}

fn motion(p: [f32; 2], c: [f32; 2], m: UvMotion) -> [f32; 2] {
    match m {
        UvMotion::Translate(d) => [p[0] + d[0], p[1] + d[1]],
        UvMotion::Rotate(a) => {
            let (s, co) = (a as f64).sin_cos();
            let (x, y) = ((p[0] - c[0]) as f64, (p[1] - c[1]) as f64);
            [(x * co - y * s + c[0] as f64) as f32, (x * s + y * co + c[1] as f64) as f32]
        }
        UvMotion::Scale(k) => {
            // exact for mirror (k = -1): no rounding of untouched axes
            let ax = |v: f32, cc: f32, kk: f32| if kk == 1.0 { v } else { (v - cc) * kk + cc };
            [ax(p[0], c[0], k[0]), ax(p[1], c[1], k[1])]
        }
    }
}

fn moved(t: &UvTopology, sel: &UvSelection, tr: &UvTransform) -> BTreeMap<u32, [f32; 2]> {
    let vs = sel.verts(t);
    let piv = pivots(t, &vs, tr.pivot);
    vs.iter().map(|&u| (u, motion(t.uv[u as usize], piv[&u], tr.motion))).collect()
}

fn verts_edit(scene: &Scene, node: usize, channel: u8, t: &UvTopology, new_uv: &BTreeMap<u32, [f32; 2]>, label: &str) -> Result<UvEdit, MeshError> {
    let changed: BTreeMap<u32, [f32; 2]> = new_uv.iter().filter(|(&u, p)| t.uv[u as usize].map(f32::to_bits) != p.map(f32::to_bits)).map(|(&u, &p)| (u, p)).collect();
    if changed.is_empty() {
        return Ok(UvEdit::default());
    }
    apply_corners(scene, node, channel, &corners_from_verts(t, &changed), label)
}

pub(super) fn transform(scene: &Scene, node: usize, channel: u8, sel: &UvSelection, tr: &UvTransform) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let label = match tr.motion {
        UvMotion::Translate(_) => "UV move",
        UvMotion::Rotate(_) => "UV rotate",
        UvMotion::Scale(k) if k[0] == -1.0 && k[1] == 1.0 => "UV mirror U",
        UvMotion::Scale(k) if k[0] == 1.0 && k[1] == -1.0 => "UV mirror V",
        UvMotion::Scale(_) => "UV scale",
    };
    verts_edit(scene, node, channel, &t, &moved(&t, sel, tr), label)
}

pub(super) fn preview_transform(topo: &UvTopology, sel: &UvSelection, tr: &UvTransform) -> Vec<[f32; 2]> {
    let mut out = topo.uv.clone();
    for (u, p) in moved(topo, sel, tr) {
        out[u as usize] = p;
    }
    out
}

pub(super) fn set_uv(scene: &Scene, node: usize, channel: u8, sel: &UvSelection, u: Option<f32>, v: Option<f32>) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let new: BTreeMap<u32, [f32; 2]> = sel.verts(&t).iter().map(|&x| {
        let p = t.uv[x as usize];
        (x, [u.unwrap_or(p[0]), v.unwrap_or(p[1])])
    }).collect();
    verts_edit(scene, node, channel, &t, &new, "UV set")
}

pub(super) fn snap_to_pixels(scene: &Scene, node: usize, channel: u8, sel: &UvSelection, texture: [u32; 2], mode: PixelSnap) -> Result<UvEdit, MeshError> {
    if texture[0] == 0 || texture[1] == 0 {
        return Err(MeshError::Invalid("texture size must be non-zero".into()));
    }
    let t = UvTopology::build(scene, node, channel)?;
    let off = if mode == PixelSnap::Center { 0.5 } else { 0.0 };
    let snap = |x: f32, n: u32| (((x as f64) * n as f64 - off).round() + off) / n as f64;
    let new: BTreeMap<u32, [f32; 2]> = sel.verts(&t).iter().map(|&u| {
        let p = t.uv[u as usize];
        (u, [snap(p[0], texture[0]) as f32, snap(p[1], texture[1]) as f32])
    }).collect();
    verts_edit(scene, node, channel, &t, &new, "UV snap to pixels")
}

pub(super) fn weld(scene: &Scene, node: usize, channel: u8, sel: &UvSelection, distance: f32, any_vertex: bool) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let vs: Vec<u32> = sel.verts(&t).into_iter().collect();
    let d2 = (distance.max(0.0) as f64).powi(2);
    let mut dsu = Dsu::new(vs.len());
    let close = |a: u32, b: u32| {
        let (p, q) = (t.uv[a as usize], t.uv[b as usize]);
        let (dx, dy) = ((p[0] - q[0]) as f64, (p[1] - q[1]) as f64);
        dx * dx + dy * dy <= d2
    };
    if any_vertex {
        // grid on UV
        let cell = (distance.max(1e-7)) as f64;
        let mut grid: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
        for (i, &u) in vs.iter().enumerate() {
            let p = t.uv[u as usize];
            let key = ((p[0] as f64 / cell).floor() as i64, (p[1] as f64 / cell).floor() as i64);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    if let Some(list) = grid.get(&(key.0 + dx, key.1 + dy)) {
                        for &j in list {
                            if close(u, vs[j]) {
                                dsu.union(i as u32, j as u32);
                            }
                        }
                    }
                }
            }
            grid.entry(key).or_default().push(i);
        }
    } else {
        let mut by: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for (i, &u) in vs.iter().enumerate() {
            by.entry(t.logical[u as usize]).or_default().push(i);
        }
        for list in by.values() {
            for (a, &i) in list.iter().enumerate() {
                for &j in &list[a + 1..] {
                    if close(vs[i], vs[j]) {
                        dsu.union(i as u32, j as u32);
                    }
                }
            }
        }
    }
    let mut groups: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for i in 0..vs.len() {
        groups.entry(dsu.find(i as u32)).or_default().push(vs[i]);
    }
    let mut new = BTreeMap::new();
    for g in groups.values().filter(|g| g.len() > 1) {
        let s: BTreeSet<u32> = g.iter().copied().collect();
        let c = centre(&t, &s, false);
        for &u in g {
            new.insert(u, c);
        }
    }
    verts_edit(scene, node, channel, &t, &new, "UV weld")
}

pub(super) fn weld_to(scene: &Scene, node: usize, channel: u8, sel: &UvSelection, target: [f32; 2]) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let new: BTreeMap<u32, [f32; 2]> = sel.verts(&t).iter().map(|&u| (u, target)).collect();
    verts_edit(scene, node, channel, &t, &new, "UV target weld")
}

/// Least-squares similarity (complex `z' = a z + b`) mapping `src` onto `dst`.
pub(super) fn similarity(src: &[[f64; 2]], dst: &[[f64; 2]]) -> ([f64; 2], [f64; 2]) {
    let n = src.len() as f64;
    let (mut sx, mut sy, mut dx, mut dy) = (0.0, 0.0, 0.0, 0.0);
    for i in 0..src.len() {
        sx += src[i][0];
        sy += src[i][1];
        dx += dst[i][0];
        dy += dst[i][1];
    }
    let (sc, dc) = ([sx / n, sy / n], [dx / n, dy / n]);
    let (mut num_r, mut num_i, mut den) = (0.0, 0.0, 0.0);
    for i in 0..src.len() {
        let (a, b) = (src[i][0] - sc[0], src[i][1] - sc[1]);
        let (c, d) = (dst[i][0] - dc[0], dst[i][1] - dc[1]);
        // conj(s) * d
        num_r += a * c + b * d;
        num_i += a * d - b * c;
        den += a * a + b * b;
    }
    let a = if den > 1e-30 { [num_r / den, num_i / den] } else { [1.0, 0.0] };
    // b = dc - a * sc
    let b = [dc[0] - (a[0] * sc[0] - a[1] * sc[1]), dc[1] - (a[0] * sc[1] + a[1] * sc[0])];
    (a, b)
}

pub(super) fn stitch(scene: &Scene, node: usize, channel: u8, sel: &UvSelection, mode: StitchMode) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    // seam UV edges of the selection
    let edges: Vec<u32> = match sel.kind {
        UvElement::Edge => sel.items.iter().copied().filter(|&e| (e as usize) < t.edge_count() && t.is_seam(e)).collect(),
        _ => {
            let vs = sel.verts(&t);
            (0..t.edge_count() as u32).filter(|&e| t.is_seam(e) && t.edges[e as usize].iter().all(|u| vs.contains(u))).collect()
        }
    };
    if edges.is_empty() {
        return Ok(UvEdit { notes: vec!["no seam edges in the selection: nothing to stitch".into()], ..Default::default() });
    }
    // anchor island = island of the lowest face on the first selected edge
    let anchor = t.island_of_face[*t.faces_of_edge(edges[0]).iter().min().unwrap() as usize];
    // pairs (anchor-side uv vertex, other uv vertex) grouped by the other island
    let mut pairs: BTreeMap<u32, BTreeMap<u32, u32>> = BTreeMap::new(); // other island -> (other vert -> anchor vert)
    let mut avg: Vec<(u32, u32)> = Vec::new();
    for &e in &edges {
        let ie = t.island_of_face[t.faces_of_edge(e)[0] as usize];
        for p in t.seam_partners(e) {
            let ip = t.island_of_face[t.faces_of_edge(p)[0] as usize];
            let (a_edge, o_edge, oi) = if ip == anchor && ie != anchor { (p, e, ie) } else { (e, p, ip) };
            let ea = t.edges[a_edge as usize];
            let eo = t.edges[o_edge as usize];
            for &va in &ea {
                if let Some(&vo) = eo.iter().find(|&&vo| t.logical[vo as usize] == t.logical[va as usize]) {
                    if mode == StitchMode::Average || oi == t.island_of_face[t.faces_of_edge(a_edge)[0] as usize] {
                        avg.push((va, vo));
                    } else {
                        pairs.entry(oi).or_default().insert(vo, va);
                    }
                }
            }
        }
    }
    let mut new: BTreeMap<u32, [f32; 2]> = BTreeMap::new();
    for (oi, map) in &pairs {
        let src: Vec<[f64; 2]> = map.keys().map(|&v| [t.uv[v as usize][0] as f64, t.uv[v as usize][1] as f64]).collect();
        let dst: Vec<[f64; 2]> = map.values().map(|&v| [t.uv[v as usize][0] as f64, t.uv[v as usize][1] as f64]).collect();
        let (a, b) = similarity(&src, &dst);
        for &u in &t.islands[*oi as usize].verts {
            let p = t.uv[u as usize];
            let (x, y) = (p[0] as f64, p[1] as f64);
            new.insert(u, [(a[0] * x - a[1] * y + b[0]) as f32, (a[0] * y + a[1] * x + b[1]) as f32]);
        }
        for (&vo, &va) in map {
            new.insert(vo, t.uv[va as usize]);
        }
    }
    for (va, vo) in avg {
        let (p, q) = (t.uv[va as usize], t.uv[vo as usize]);
        let m = [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1])];
        new.insert(va, m);
        new.insert(vo, m);
    }
    verts_edit(scene, node, channel, &t, &new, "UV stitch")
}

pub(super) fn split(scene: &Scene, node: usize, channel: u8, sel: &UvSelection, offset: [f32; 2]) -> Result<UvEdit, MeshError> {
    if offset == [0.0, 0.0] {
        return Err(MeshError::Invalid("split needs a non-zero offset (UV vertices are defined by position: a split left in place joins again)".into()));
    }
    let t = UvTopology::build(scene, node, channel)?;
    let fs = sel.face_set(&t);
    let mut c = Corners::new();
    for &f in &fs {
        c.insert(f, t.faces[f as usize].map(|u| {
            let p = t.uv[u as usize];
            Some([p[0] + offset[0], p[1] + offset[1]])
        }));
    }
    apply_corners(scene, node, channel, &c, "UV split")
}

pub(super) fn rotate90(scene: &Scene, node: usize, channel: u8, sel: &UvSelection, clockwise: bool, pivot: UvPivot) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let vs = sel.verts(&t);
    let piv = pivots(&t, &vs, pivot);
    let new: BTreeMap<u32, [f32; 2]> = vs.iter().map(|&u| {
        let (p, c) = (t.uv[u as usize], piv[&u]);
        let (x, y) = (p[0] - c[0], p[1] - c[1]);
        (u, if clockwise { [c[0] + y, c[1] - x] } else { [c[0] - y, c[1] + x] })
    }).collect();
    verts_edit(scene, node, channel, &t, &new, "UV rotate 90")
}

pub(super) fn align(scene: &Scene, node: usize, channel: u8, sel: &UvSelection, axis: UvAxis, mode: AlignMode) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let vs = sel.verts(&t);
    let k = if axis == UvAxis::U { 0 } else { 1 };
    let Some((lo, hi)) = t.bounds(vs.iter().copied()) else { return Ok(UvEdit::default()) };
    let x = match mode {
        AlignMode::Min => lo[k],
        AlignMode::Max => hi[k],
        AlignMode::Center => 0.5 * (lo[k] + hi[k]),
    };
    let new = vs.iter().map(|&u| {
        let mut p = t.uv[u as usize];
        p[k] = x;
        (u, p)
    }).collect();
    verts_edit(scene, node, channel, &t, &new, "UV align")
}

pub(super) fn straighten(scene: &Scene, node: usize, channel: u8, sel: &UvSelection) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let vs: Vec<u32> = sel.verts(&t).into_iter().collect();
    if vs.len() < 3 {
        return Ok(UvEdit::default());
    }
    let (mut best, mut ends) = (-1.0f64, (vs[0], vs[1]));
    for (i, &a) in vs.iter().enumerate() {
        for &b in &vs[i + 1..] {
            let (p, q) = (t.uv[a as usize], t.uv[b as usize]);
            let d = ((p[0] - q[0]) as f64).powi(2) + ((p[1] - q[1]) as f64).powi(2);
            if d > best {
                best = d;
                ends = (a, b);
            }
        }
    }
    let (p, q) = (t.uv[ends.0 as usize], t.uv[ends.1 as usize]);
    let d = [(q[0] - p[0]) as f64, (q[1] - p[1]) as f64];
    let l2 = d[0] * d[0] + d[1] * d[1];
    if l2 < 1e-30 {
        return Ok(UvEdit::default());
    }
    let new = vs.iter().map(|&u| {
        let x = t.uv[u as usize];
        let s = (((x[0] - p[0]) as f64) * d[0] + ((x[1] - p[1]) as f64) * d[1]) / l2;
        (u, [(p[0] as f64 + s * d[0]) as f32, (p[1] as f64 + s * d[1]) as f32])
    }).collect();
    verts_edit(scene, node, channel, &t, &new, "UV straighten")
}

/// Cotangent weight of each UV edge from the 3D triangle angles (clamped positive).
fn cot_weights(t: &UvTopology) -> Vec<f64> {
    let mut w = vec![0.0f64; t.edge_count()];
    for f in 0..t.face_count() {
        let p = t.topo.faces[f].map(|v| t.topo.positions[v as usize].as_dvec3());
        for k in 0..3 {
            let e = t.face_edges[f][k];
            if e == NO_EDGE {
                continue;
            }
            // angle opposite side k (corner k+2)
            let o = p[(k + 2) % 3];
            let (a, b) = (p[k] - o, p[(k + 1) % 3] - o);
            let s = a.cross(b).length();
            if s > 1e-30 {
                w[e as usize] += 0.5 * a.dot(b) / s;
            }
        }
    }
    w.iter().map(|&x| x.max(1e-4)).collect()
}

pub(super) fn relax(scene: &Scene, node: usize, channel: u8, sel: &UvSelection, iterations: u32) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let vs = sel.verts(&t);
    let w = cot_weights(&t);
    let mut on_border = vec![false; t.vertex_count()];
    for e in 0..t.edge_count() as u32 {
        if t.is_boundary(e) || t.faces_of_edge(e).len() > 2 {
            for &u in &t.edges[e as usize] {
                on_border[u as usize] = true;
            }
        }
    }
    let free: Vec<u32> = vs.iter().copied().filter(|&u| !t.pinned[u as usize] && !on_border[u as usize]).collect();
    // neighbour lists through UV edges
    let mut nb: BTreeMap<u32, Vec<(u32, f64)>> = BTreeMap::new();
    let freeset: BTreeSet<u32> = free.iter().copied().collect();
    for e in 0..t.edge_count() {
        let [a, b] = t.edges[e];
        if freeset.contains(&a) {
            nb.entry(a).or_default().push((b, w[e]));
        }
        if freeset.contains(&b) {
            nb.entry(b).or_default().push((a, w[e]));
        }
    }
    let mut uv: Vec<[f64; 2]> = t.uv.iter().map(|p| [p[0] as f64, p[1] as f64]).collect();
    for _ in 0..iterations.min(10_000) {
        let prev = uv.clone();
        for (&u, list) in &nb {
            let (mut x, mut y, mut s) = (0.0, 0.0, 0.0);
            for &(v, wt) in list {
                x += prev[v as usize][0] * wt;
                y += prev[v as usize][1] * wt;
                s += wt;
            }
            if s > 0.0 {
                // damped Jacobi
                uv[u as usize] = [0.5 * prev[u as usize][0] + 0.5 * x / s, 0.5 * prev[u as usize][1] + 0.5 * y / s];
            }
        }
    }
    let new = free.iter().map(|&u| (u, [uv[u as usize][0] as f32, uv[u as usize][1] as f32])).collect();
    verts_edit(scene, node, channel, &t, &new, "UV relax")
}

pub(super) fn reset_faces(scene: &Scene, node: usize, channel: u8, faces: &BTreeSet<u32>) -> Result<UvEdit, MeshError> {
    let (_, m) = node_mesh(scene, node)?;
    let nf = (m.indices.len() / 3) as u32;
    let c: Corners = faces.iter().copied().filter(|&f| f < nf).map(|f| (f, [Some([0.0, 0.0]), Some([1.0, 0.0]), Some([0.0, 1.0])])).collect();
    apply_corners(scene, node, channel, &c, "UV reset")
}

// ---------------------------------------------------------------------------------------------
// Projections

fn frame(normal: DVec3, up: Option<DVec3>) -> (DVec3, DVec3, DVec3) {
    let n = normal.normalize_or_zero();
    let n = if n == DVec3::ZERO { DVec3::Z } else { n };
    let mut up = up.map(|u| u.normalize_or_zero()).unwrap_or(DVec3::Y);
    if up == DVec3::ZERO || up.dot(n).abs() > 0.99 {
        up = if n.dot(DVec3::Y).abs() > 0.99 { DVec3::NEG_Z } else { DVec3::Y };
    }
    let right = n.cross(up).normalize();
    let up2 = right.cross(n).normalize();
    (n, right, up2)
}

pub(super) fn project(scene: &Scene, node: usize, channel: u8, faces: &BTreeSet<u32>, proj: Projection, opts: ProjectOptions) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let fs: Vec<u32> = faces.iter().copied().filter(|&f| (f as usize) < t.face_count()).collect();
    if fs.is_empty() {
        return Ok(UvEdit::default());
    }
    let pos = |f: u32, k: usize| t.topo.positions[t.topo.faces[f as usize][k] as usize].as_dvec3();
    // selection centre (bounds)
    let (mut lo, mut hi) = (DVec3::splat(f64::MAX), DVec3::splat(f64::MIN));
    for &f in &fs {
        for k in 0..3 {
            lo = lo.min(pos(f, k));
            hi = hi.max(pos(f, k));
        }
    }
    let mid = (lo + hi) * 0.5;
    let wrap = |mut a: [f64; 3]| {
        let (mn, mx) = (a.iter().cloned().fold(f64::MAX, f64::min), a.iter().cloned().fold(f64::MIN, f64::max));
        if mx - mn > std::f64::consts::PI {
            for x in a.iter_mut() {
                if *x < 0.0 {
                    *x += std::f64::consts::TAU;
                }
            }
        }
        a
    };
    // raw corner UVs in metres (V down: image rows grow downwards in GTA / DirectX textures)
    let mut raw: BTreeMap<u32, [[f64; 2]; 3]> = BTreeMap::new();
    match proj {
        Projection::Planar { normal, up } => {
            let (_, r, u) = frame(normal.as_dvec3(), up.map(|v| v.as_dvec3()));
            for &f in &fs {
                raw.insert(f, std::array::from_fn(|k| [pos(f, k).dot(r), -pos(f, k).dot(u)]));
            }
        }
        Projection::Box => {
            for &f in &fs {
                let n = t.topo.face_normal(f).as_dvec3();
                let a = n.abs();
                let axis = if a.x >= a.y && a.x >= a.z { DVec3::X * n.x.signum() } else if a.y >= a.z { DVec3::Y * n.y.signum() } else { DVec3::Z * n.z.signum() };
                let (_, r, u) = frame(-axis, None);
                raw.insert(f, std::array::from_fn(|k| [pos(f, k).dot(r), -pos(f, k).dot(u)]));
            }
        }
        Projection::Cylinder { axis, center } | Projection::Sphere { axis, center } => {
            let a = axis.as_dvec3().normalize_or_zero();
            let a = if a == DVec3::ZERO { DVec3::Y } else { a };
            let c = center.map_or(mid, |v| v.as_dvec3());
            let x0 = if a.dot(DVec3::X).abs() < 0.9 { a.cross(DVec3::X).cross(a).normalize() } else { a.cross(DVec3::Z).cross(a).normalize() };
            let y0 = a.cross(x0);
            let sphere = matches!(proj, Projection::Sphere { .. });
            // mean radius for metric U
            let mut rs = 0.0;
            let mut nr = 0.0;
            for &f in &fs {
                for k in 0..3 {
                    let d = pos(f, k) - c;
                    rs += if sphere { d.length() } else { (d - a * d.dot(a)).length() };
                    nr += 1.0;
                }
            }
            let rad = (rs / nr).max(1e-9);
            for &f in &fs {
                let ds: [DVec3; 3] = std::array::from_fn(|k| pos(f, k) - c);
                let fc = (ds[0] + ds[1] + ds[2]) / 3.0;
                let ang = |d: DVec3| {
                    let p = d - a * d.dot(a);
                    let p = if p.length() < 1e-9 * rad { fc - a * fc.dot(a) } else { p };
                    p.dot(y0).atan2(p.dot(x0))
                };
                let th = wrap(std::array::from_fn(|k| ang(ds[k])));
                raw.insert(f, std::array::from_fn(|k| {
                    let v = if sphere { (ds[k].dot(a) / ds[k].length().max(1e-30)).clamp(-1.0, 1.0).asin() * rad } else { ds[k].dot(a) };
                    [th[k] * rad, -v]
                }));
            }
        }
    }
    let mut c = Corners::new();
    let mut notes = Vec::new();
    // winding: match the old UVs' majority (ZModeler space is mirrored; a texture must read the
    // same way on the new UVs as on the rest of the part)
    let old_sum: f64 = fs.iter().map(|&f| t.face_area_uv(f) as f64).sum();
    let new_sum: f64 = raw.values().map(|q| tri_area(*q)).sum();
    if old_sum != 0.0 && new_sum != 0.0 && old_sum.signum() != new_sum.signum() {
        for q in raw.values_mut() {
            for p in q.iter_mut() {
                p[0] = -p[0];
            }
        }
        notes.push("U mirrored to match the winding of the part's existing UVs".into());
    }
    if opts.continuous || !opts.fit {
        let (mut ulo, mut uhi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in raw.values().flatten() {
            for k in 0..2 {
                ulo[k] = ulo[k].min(p[k]);
                uhi[k] = uhi[k].max(p[k]);
            }
        }
        let (w, h) = ((uhi[0] - ulo[0]).max(1e-30), (uhi[1] - ulo[1]).max(1e-30));
        let map = |p: [f64; 2]| -> [f32; 2] {
            if !opts.fit {
                return [(p[0] * opts.scale as f64) as f32, (p[1] * opts.scale as f64) as f32];
            }
            if opts.keep_aspect {
                let s = 1.0 / w.max(h);
                [(((p[0] - ulo[0]) * s) + (1.0 - w * s) * 0.5) as f32, (((p[1] - ulo[1]) * s) + (1.0 - h * s) * 0.5) as f32]
            } else {
                [((p[0] - ulo[0]) / w) as f32, ((p[1] - ulo[1]) / h) as f32]
            }
        };
        for (&f, p) in &raw {
            c.insert(f, p.map(|q| Some(map(q))));
        }
    } else {
        // keep existing islands as separate charts: pack them
        let mut by: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for &f in &fs {
            by.entry(t.island_of_face[f as usize]).or_default().push(f);
        }
        let groups: Vec<Vec<u32>> = by.into_values().collect();
        let pts: Vec<Vec<[f32; 2]>> = groups.iter().map(|g| g.iter().flat_map(|f| raw[f].map(|p| [p[0] as f32, p[1] as f32])).collect()).collect();
        let a3: Vec<f64> = groups.iter().map(|g| g.iter().map(|&f| t.face_area_3d(f) as f64).sum()).collect();
        let auv: Vec<f64> = groups.iter().map(|g| g.iter().map(|f| tri_area(raw[f]).abs()).sum()).collect();
        let po = PackOptions { rotate: false, keep_scale: false, average_scale: false, ..PackOptions::default() };
        let (places, n2) = pack_with_areas(&pts, &a3, &auv, &po);
        notes.extend(n2);
        for (g, pl) in groups.iter().zip(&places) {
            for &f in g {
                c.insert(f, raw[&f].map(|p| Some(pl.apply([p[0] as f32, p[1] as f32]))));
            }
        }
    }
    let label = match proj {
        Projection::Planar { .. } => "UV planar projection",
        Projection::Box => "UV box projection",
        Projection::Cylinder { .. } => "UV cylinder projection",
        Projection::Sphere { .. } => "UV sphere projection",
    };
    let mut e = apply_corners(scene, node, channel, &c, label)?;
    e.notes.extend(notes);
    Ok(e)
}

fn tri_area(p: [[f64; 2]; 3]) -> f64 {
    0.5 * ((p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]))
}

// ---------------------------------------------------------------------------------------------
// Layout export

struct Canvas {
    w: u32,
    h: u32,
    px: Vec<u8>,
}

impl Canvas {
    fn blend(&mut self, x: i64, y: i64, c: [u8; 4], cov: f32) {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return;
        }
        let a = (c[3] as f32 / 255.0) * cov.clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let i = (y as usize * self.w as usize + x as usize) * 4;
        let d = &mut self.px[i..i + 4];
        let da = d[3] as f32 / 255.0;
        let oa = a + da * (1.0 - a);
        for k in 0..3 {
            let v = if oa > 0.0 { (c[k] as f32 * a + d[k] as f32 * da * (1.0 - a)) / oa } else { 0.0 };
            d[k] = v.round().clamp(0.0, 255.0) as u8;
        }
        d[3] = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    fn tri(&mut self, p: [[f32; 2]; 3], c: [u8; 4]) {
        let minx = p.iter().map(|q| q[0]).fold(f32::MAX, f32::min).floor().max(0.0) as i64;
        let maxx = p.iter().map(|q| q[0]).fold(f32::MIN, f32::max).ceil().min(self.w as f32) as i64;
        let miny = p.iter().map(|q| q[1]).fold(f32::MAX, f32::min).floor().max(0.0) as i64;
        let maxy = p.iter().map(|q| q[1]).fold(f32::MIN, f32::max).ceil().min(self.h as f32) as i64;
        let e = |a: [f32; 2], b: [f32; 2], x: f32, y: f32| (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]);
        let area = e(p[0], p[1], p[2][0], p[2][1]);
        if area.abs() < 1e-12 {
            return;
        }
        for y in miny..maxy {
            for x in minx..maxx {
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                let w0 = e(p[1], p[2], cx, cy) / area;
                let w1 = e(p[2], p[0], cx, cy) / area;
                let w2 = e(p[0], p[1], cx, cy) / area;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    self.blend(x, y, c, 1.0);
                }
            }
        }
    }
    /// Anti-aliased 1-px line (Xiaolin Wu).
    fn line(&mut self, a: [f32; 2], b: [f32; 2], c: [u8; 4]) {
        let (mut x0, mut y0, mut x1, mut y1) = (a[0] - 0.5, a[1] - 0.5, b[0] - 0.5, b[1] - 0.5);
        let steep = (y1 - y0).abs() > (x1 - x0).abs();
        if steep {
            std::mem::swap(&mut x0, &mut y0);
            std::mem::swap(&mut x1, &mut y1);
        }
        if x0 > x1 {
            std::mem::swap(&mut x0, &mut x1);
            std::mem::swap(&mut y0, &mut y1);
        }
        let dx = x1 - x0;
        let g = if dx.abs() < 1e-12 { 1.0 } else { (y1 - y0) / dx };
        let xs = x0.round() as i64;
        let xe = x1.round() as i64;
        let lim = (self.w.max(self.h) as i64) + 2;
        let (xs, xe) = (xs.max(-2), xe.min(lim));
        for x in xs..=xe {
            let y = y0 + g * (x as f32 - x0);
            let yi = y.floor() as i64;
            let f = y - y.floor();
            if steep {
                self.blend(yi, x, c, 1.0 - f);
                self.blend(yi + 1, x, c, f);
            } else {
                self.blend(x, yi, c, 1.0 - f);
                self.blend(x, yi + 1, c, f);
            }
        }
    }
}

/// Faces of node `n` to draw and its topology.
fn layout_faces(scene: &Scene, nodes: &[usize], n: usize, channel: u8, opts: &LayoutOptions) -> Result<Option<(UvTopology, Vec<u32>)>, MeshError> {
    let (_, m) = node_mesh(scene, n)?;
    if (channel as usize) >= m.uvs.len() {
        return Ok(None);
    }
    let t = UvTopology::build(scene, n, channel)?;
    let mut tri_mat = vec![usize::MAX; t.face_count()];
    for s in &m.submeshes {
        for f in (s.start / 3)..((s.start + s.count) / 3) {
            if let Some(x) = tri_mat.get_mut(f as usize) {
                *x = s.material;
            }
        }
    }
    let fs = (0..t.face_count() as u32)
        .filter(|&f| opts.material.is_none_or(|mm| tri_mat[f as usize] == mm))
        .filter(|f| nodes.len() != 1 || opts.faces.as_ref().is_none_or(|s| s.contains(f)))
        .collect();
    Ok(Some((t, fs)))
}

pub(super) fn layout_rgba(scene: &Scene, nodes: &[usize], channel: u8, opts: &LayoutOptions) -> Result<Vec<u8>, MeshError> {
    let [w, h] = opts.size;
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err(MeshError::Invalid("layout size must be 1..16384 pixels per side".into()));
    }
    let mut cv = Canvas { w, h, px: vec![0; w as usize * h as usize * 4] };
    for p in cv.px.chunks_exact_mut(4) {
        p.copy_from_slice(&opts.background);
    }
    let tp = |uv: [f32; 2]| -> [f32; 2] { [uv[0] * w as f32, if opts.flip_v { (1.0 - uv[1]) * h as f32 } else { uv[1] * h as f32 }] };
    for &n in nodes {
        let Some((t, fs)) = layout_faces(scene, nodes, n, channel, opts)? else { continue };
        if let Some(fill) = opts.fill {
            for &f in &fs {
                cv.tri(t.faces[f as usize].map(|u| tp(t.uv[u as usize])), fill);
            }
        }
        let fset: BTreeSet<u32> = fs.iter().copied().collect();
        let mut border = Vec::new();
        let mut inner = Vec::new();
        for e in 0..t.edge_count() as u32 {
            let ef = t.faces_of_edge(e);
            let n_in = ef.iter().filter(|f| fset.contains(f)).count();
            if n_in == 0 {
                continue;
            }
            if n_in == 1 {
                border.push(e);
            } else {
                inner.push(e);
            }
        }
        if opts.all_edges {
            for &e in &inner {
                let [a, b] = t.edges[e as usize];
                cv.line(tp(t.uv[a as usize]), tp(t.uv[b as usize]), opts.outline);
            }
        }
        let sc = opts.seam.unwrap_or(opts.outline);
        for &e in &border {
            let [a, b] = t.edges[e as usize];
            cv.line(tp(t.uv[a as usize]), tp(t.uv[b as usize]), sc);
        }
    }
    Ok(cv.px)
}

pub(super) fn layout_png(scene: &Scene, nodes: &[usize], channel: u8, opts: &LayoutOptions) -> Result<Vec<u8>, MeshError> {
    let px = layout_rgba(scene, nodes, channel, opts)?;
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, opts.size[0], opts.size[1]);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().map_err(|e| MeshError::Invalid(format!("png: {e}")))?;
        wr.write_image_data(&px).map_err(|e| MeshError::Invalid(format!("png: {e}")))?;
    }
    Ok(out)
}

fn hex(c: [u8; 4]) -> (String, f32) {
    (format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]), c[3] as f32 / 255.0)
}

pub(super) fn layout_svg(scene: &Scene, nodes: &[usize], channel: u8, opts: &LayoutOptions) -> Result<String, MeshError> {
    use std::fmt::Write;
    let [w, h] = opts.size;
    let mut s = String::new();
    let _ = writeln!(s, "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">");
    if opts.background[3] > 0 {
        let (c, a) = hex(opts.background);
        let _ = writeln!(s, "<rect width=\"{w}\" height=\"{h}\" fill=\"{c}\" fill-opacity=\"{a:.3}\"/>");
    }
    let tp = |uv: [f32; 2]| -> (f32, f32) { (uv[0] * w as f32, if opts.flip_v { (1.0 - uv[1]) * h as f32 } else { uv[1] * h as f32 }) };
    for &n in nodes {
        let Some((t, fs)) = layout_faces(scene, nodes, n, channel, opts)? else { continue };
        let _ = writeln!(s, "<g id=\"{}\">", xml_escape(&scene.nodes[n].name));
        let (oc, oa) = hex(opts.outline);
        let fill = opts.fill.map(hex);
        let mut d = String::new();
        for &f in &fs {
            let p = t.faces[f as usize].map(|u| tp(t.uv[u as usize]));
            let _ = write!(d, "M{:.2} {:.2}L{:.2} {:.2}L{:.2} {:.2}Z", p[0].0, p[0].1, p[1].0, p[1].1, p[2].0, p[2].1);
        }
        let (fc, fa) = fill.unwrap_or(("none".into(), 0.0));
        let stroke = if opts.all_edges { format!(" stroke=\"{oc}\" stroke-opacity=\"{oa:.3}\" stroke-width=\"1\"") } else { String::new() };
        let _ = writeln!(s, "<path d=\"{d}\" fill=\"{fc}\" fill-opacity=\"{fa:.3}\"{stroke} stroke-linejoin=\"round\"/>");
        let fset: BTreeSet<u32> = fs.iter().copied().collect();
        let mut b = String::new();
        for e in 0..t.edge_count() as u32 {
            if t.faces_of_edge(e).iter().filter(|f| fset.contains(f)).count() == 1 {
                let [x, y] = t.edges[e as usize];
                let (p, q) = (tp(t.uv[x as usize]), tp(t.uv[y as usize]));
                let _ = write!(b, "M{:.2} {:.2}L{:.2} {:.2}", p.0, p.1, q.0, q.1);
            }
        }
        let (sc, sa) = hex(opts.seam.unwrap_or(opts.outline));
        let _ = writeln!(s, "<path d=\"{b}\" fill=\"none\" stroke=\"{sc}\" stroke-opacity=\"{sa:.3}\" stroke-width=\"1.5\"/>");
        let _ = writeln!(s, "</g>");
    }
    s.push_str("</svg>\n");
    Ok(s)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
