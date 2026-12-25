//! Bodies of [`crate::patch`] (break, connect, fill hole, bridge).

use std::collections::{BTreeMap, BTreeSet};

use glam::Vec3;
use upfit_scene::edit::SceneEdit;
use upfit_scene::{Mesh, Scene};

use crate::build::{scene_edit, Channels, Src, WFace, Work};
use crate::create_impl::{newell, set_normal, triangulate_loop};
use crate::patch::*;
use crate::select::SubSelection;
use crate::topo::NO_EDGE;
use crate::{node_mesh, MeshError, OpOutcome, Topology};

fn inv(s: impl Into<String>) -> MeshError {
    MeshError::Invalid(s.into())
}

fn ctx(scene: &Scene, node: usize) -> Result<(usize, &Mesh, Topology), MeshError> {
    let (mi, m) = node_mesh(scene, node)?;
    if let Err(e) = upfit_scene::edit_mesh::check_mesh(m) {
        return Err(MeshError::Layout(format!("mesh {mi} ({}): {e}", m.name)));
    }
    Ok((mi, m, Topology::for_node(scene, node, m)))
}

pub fn break_vertices(scene: &Scene, node: usize, verts: &BTreeSet<u32>) -> Result<Option<SceneEdit>, MeshError> {
    let (_, _, t) = ctx(scene, node)?;
    if let Some(&bad) = verts.iter().find(|&&v| v as usize >= t.vertex_count()) {
        return Err(inv(format!("vertex {bad} does not exist (the mesh has {} vertices)", t.vertex_count())));
    }
    if verts.iter().all(|&v| t.faces_of_vertex(v).len() < 2) {
        return Ok(None);
    }
    crate::ops::split(scene, node, &SubSelection::vertices(verts.iter().copied()))
}

/// One step of a directed boundary loop: vertex, the open edge leaving it, the face owning it.
#[derive(Debug, Clone, Copy)]
struct Step {
    v: u32,
    e: u32,
    f: u32,
}

/// Open boundary loops, each in the direction its bordering faces run.
fn loops(t: &Topology) -> Vec<Vec<Step>> {
    let mut out_of: BTreeMap<u32, Vec<(u32, u32, u32)>> = BTreeMap::new(); // from -> (to, edge, face)
    for e in 0..t.edge_count() as u32 {
        let fs = t.faces_of_edge(e);
        if fs.len() != 1 {
            continue;
        }
        let f = fs[0];
        let Some(k) = t.face_edges[f as usize].iter().position(|&x| x == e) else { continue };
        let c = t.faces[f as usize];
        out_of.entry(c[k]).or_default().push((c[(k + 1) % 3], e, f));
    }
    let mut used: BTreeSet<u32> = BTreeSet::new();
    let mut res = Vec::new();
    let starts: Vec<(u32, u32, u32, u32)> = out_of.iter().flat_map(|(&a, v)| v.iter().map(move |&(b, e, f)| (a, b, e, f))).collect();
    for (a, b, e, f) in starts {
        if used.contains(&e) {
            continue;
        }
        used.insert(e);
        let mut lp = vec![Step { v: a, e, f }];
        let mut cur = b;
        let mut closed = false;
        while lp.len() <= t.edge_count() {
            if cur == a {
                closed = true;
                break;
            }
            let Some(next) = out_of.get(&cur).and_then(|v| v.iter().find(|x| !used.contains(&x.1)).copied()) else { break };
            used.insert(next.1);
            lp.push(Step { v: cur, e: next.1, f: next.2 });
            cur = next.0;
        }
        if closed && lp.len() >= 3 {
            res.push(lp);
        }
    }
    res
}

pub fn boundary_loops(scene: &Scene, node: usize) -> Result<Vec<Vec<u32>>, MeshError> {
    let (_, _, t) = ctx(scene, node)?;
    Ok(loops(&t).into_iter().map(|l| l.into_iter().map(|s| s.v).collect()).collect())
}

fn min_angle_deg(a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let ang = |p: Vec3, q: Vec3, r: Vec3| (q - p).angle_between(r - p).to_degrees();
    ang(a, b, c).min(ang(b, c, a)).min(ang(c, a, b))
}

/// Most common material among `faces`.
fn common_material(m: &Mesh, t: &Topology, faces: impl Iterator<Item = u32>) -> Option<usize> {
    let mut tally: BTreeMap<usize, usize> = BTreeMap::new();
    for f in faces {
        if let Some(s) = m.submeshes.get(t.face_submesh[f as usize] as usize) {
            *tally.entry(s.material).or_default() += 1;
        }
    }
    tally.into_iter().max_by_key(|&(k, c)| (c, std::cmp::Reverse(k))).map(|(k, _)| k)
}

pub fn fill_hole(scene: &Scene, node: usize, edges: &BTreeSet<u32>, o: &FillOptions) -> Result<Option<FillOutcome>, MeshError> {
    let (mi, m, t) = ctx(scene, node)?;
    if edges.is_empty() {
        return Ok(None);
    }
    if let Some(&bad) = edges.iter().find(|&&e| e as usize >= t.edge_count()) {
        return Err(inv(format!("edge {bad} does not exist (the mesh has {} edges)", t.edge_count())));
    }
    let touch_v: BTreeSet<u32> = edges.iter().flat_map(|&e| t.edges[e as usize]).collect();
    let chosen: Vec<Vec<Step>> = loops(&t).into_iter().filter(|l| l.iter().any(|s| edges.contains(&s.e) || touch_v.contains(&s.v))).collect();
    if chosen.is_empty() {
        return Err(inv("the selection touches no open boundary loop: there is no hole there (select an edge or vertex on the hole's rim)"));
    }
    let mut w = Work::new(m, Channels::of_node(scene, node, m));
    let sign = crate::create_impl::winding_sign(scene, Some(node));
    let mut q = FillQuality { min_angle_deg: 180.0, ..Default::default() };
    let mut notes = Vec::new();
    let mut new_tris = 0usize;
    for lp in &chosen {
        let n = lp.len();
        if n > o.max_vertices {
            return Err(inv(format!("the hole has {n} border vertices, more than the limit {} (raise it to try anyway)", o.max_vertices)));
        }
        // the fill runs against the border faces: reversed loop
        let rev: Vec<Step> = lp.iter().rev().copied().collect();
        let pts: Vec<Vec3> = rev.iter().map(|s| t.positions[s.v as usize]).collect();
        let pn = newell(&pts).normalize_or(Vec3::Y);
        let c = pts.iter().copied().sum::<Vec3>() / n as f32;
        let dev = pts.iter().map(|p| (*p - c).dot(pn).abs()).fold(0.0f32, f32::max);
        let diam = pts.iter().flat_map(|a| pts.iter().map(move |b| (*a - *b).length())).fold(0.0f32, f32::max).max(1e-9);
        let np = dev / (0.5 * diam);
        q.non_planarity = q.non_planarity.max(np);
        if np > o.max_non_planarity {
            return Err(inv(format!("a hole with {n} border vertices is too far from flat to fill cleanly (non-planarity {np:.2}, limit {:.2}): fill it in parts with hand-built polygons, or raise the limit to try anyway", o.max_non_planarity)));
        }
        let (tris, _, fan) = triangulate_loop(&pts);
        q.fan_fallback |= fan;
        if fan {
            notes.push(format!("a hole with {n} border vertices could not be ear-clipped (its outline crosses itself seen from its average plane): filled with a fan, check it"));
        }
        // the border's render vertex at each loop corner (corner of the face owning the step's
        // open edge; for the reversed loop, step i's vertex is still a corner of its face)
        let mut border_n = Vec3::ZERO;
        let mut rv = Vec::with_capacity(n);
        let fill_n = pn * crate::create_impl::local_sign(m, rev.iter().map(|s| s.f), sign);
        let sign = if fill_n.dot(pn) < 0.0 { -1.0 } else { 1.0 };
        for s in &rev {
            let r0 = t.corner_render(m, s.f, s.v).unwrap_or(t.members(s.v)[0]);
            let nr = m.normals.as_ref().map(|ns| Vec3::from(ns[r0 as usize])).unwrap_or(fill_n);
            border_n += nr;
            if o.smooth && nr.dot(fill_n) > 45f32.to_radians().cos() {
                rv.push(r0);
            } else {
                let v = w.copy_vertex(r0);
                set_normal(&mut w.m, v as usize, fill_n);
                rv.push(v);
            }
        }
        let mat = o.material.filter(|&x| x < scene.materials.len()).or_else(|| common_material(m, &t, rev.iter().map(|s| s.f))).unwrap_or(0);
        if let Some(x) = o.material.filter(|&x| x >= scene.materials.len()) {
            return Err(inv(format!("material {x} does not exist")));
        }
        let sub = w.sub_for(mat);
        let surf = w.faces.get(rev[0].f as usize).map_or(0, |x| x.surf);
        for tr in &tris {
            let [a, b, cc] = tr.map(|k| pts[k as usize]);
            let fnrm = (b - a).cross(cc - a);
            if fnrm.length_squared() <= 1e-24 {
                continue;
            }
            q.min_angle_deg = q.min_angle_deg.min(min_angle_deg(a, b, cc));
            if (fnrm * sign).dot(border_n) < 0.0 {
                q.against_surface += 1;
            }
            w.faces.push(WFace { v: tr.map(|k| rv[k as usize]), sub, src: Src::New, surf });
            new_tris += 1;
        }
        q.loops += 1;
        q.loop_vertices += n;
    }
    q.triangles = new_tris;
    if q.min_angle_deg < 5.0 {
        notes.push(format!("thin triangles in the fill (smallest corner {:.1} degrees): fine for a hidden patch, check shading on a visible one", q.min_angle_deg));
    }
    if q.against_surface > 0 {
        notes.push(format!("{} fill triangles face against the surrounding surface (the border's own winding is inconsistent): flip them if they look dark", q.against_surface));
    }
    let rb = w.finish(false);
    let label = format!("Fill {} ({} triangles)", if q.loops == 1 { "hole".to_string() } else { format!("{} holes", q.loops) }, new_tris);
    let Some(edit) = scene_edit(scene, node, mi, &label, &rb) else { return Ok(None) };
    let outcome = OpOutcome { edit, faces_after: rb.new_faces(), new_node: None, face_map: None }.with_face_map(scene, node);
    Ok(Some(FillOutcome { outcome, quality: q, notes }))
}

pub fn connect_vertices(scene: &Scene, node: usize, a: u32, b: u32) -> Result<Option<OpOutcome>, MeshError> {
    let (mi, m, t) = ctx(scene, node)?;
    let nv = t.vertex_count() as u32;
    if a >= nv || b >= nv {
        return Err(inv(format!("vertex {} does not exist (the mesh has {nv} vertices)", a.max(b))));
    }
    if a == b {
        return Err(inv("pick two different vertices"));
    }
    if t.edge_between(a, b).is_some() {
        return Err(inv("these two vertices are already joined by an edge"));
    }
    // the polygon around a: coplanar (1 degree) faces of one sub-mesh joined across edges
    let cos1 = 1f32.to_radians().cos();
    let mut best: Option<BTreeSet<u32>> = None;
    for &f0 in t.faces_of_vertex(a) {
        let n0 = t.face_normal(f0);
        let s0 = t.face_submesh[f0 as usize];
        // breadth-first over coplanar faces of one sub-mesh, stopping at the first face that
        // has b as a corner: the smallest polygon joining the two
        let mut reg: BTreeSet<u32> = BTreeSet::from([f0]);
        let mut queue = std::collections::VecDeque::from([f0]);
        let mut hit = t.faces[f0 as usize].contains(&b);
        'bfs: while let Some(f) = queue.pop_front() {
            if hit || reg.len() >= 64 {
                break;
            }
            for &e in &t.face_edges[f as usize] {
                if e == NO_EDGE {
                    continue;
                }
                let fs = t.faces_of_edge(e);
                if fs.len() != 2 {
                    continue;
                }
                for &g in fs {
                    if !reg.contains(&g) && t.face_submesh[g as usize] == s0 && t.face_normal(g).dot(n0) > cos1 {
                        reg.insert(g);
                        queue.push_back(g);
                        if t.faces[g as usize].contains(&b) {
                            hit = true;
                            break 'bfs;
                        }
                    }
                }
            }
        }
        if hit && best.as_ref().is_none_or(|x| reg.len() < x.len()) {
            best = Some(reg);
        }
    }
    let Some(reg) = best else { return Err(inv("the two vertices do not share a polygon (no flat face of one material contains both): Connect only splits a face between two of its corners")) };
    // boundary of the region (face direction)
    let mut count: BTreeMap<u32, usize> = BTreeMap::new();
    for &f in &reg {
        for &e in &t.face_edges[f as usize] {
            *count.entry(e).or_default() += 1;
        }
    }
    let mut next: BTreeMap<u32, u32> = BTreeMap::new();
    let mut render_at: BTreeMap<u32, u32> = BTreeMap::new();
    for &f in &reg {
        let c = t.faces[f as usize];
        for k in 0..3 {
            let r = m.indices[f as usize * 3 + k];
            if let Some(&old) = render_at.get(&c[k]) {
                let attrs = |x: u32| (m.normals.as_ref().map(|n| n[x as usize]), m.uvs.iter().map(|u| u[x as usize]).collect::<Vec<_>>());
                if old != r && attrs(old) != attrs(r) {
                    return Err(inv("the polygon between the two vertices has a UV / shading seam inside it: split it with hand-built polygons instead"));
                }
            } else {
                render_at.insert(c[k], r);
            }
            if count.get(&t.face_edges[f as usize][k]) == Some(&1) && next.insert(c[k], c[(k + 1) % 3]).is_some() {
                return Err(inv("the polygon between the two vertices is not a simple outline"));
            }
        }
    }
    let verts: BTreeSet<u32> = reg.iter().flat_map(|&f| t.faces[f as usize]).collect();
    if next.len() != verts.len() {
        return Err(inv("the polygon between the two vertices has vertices inside it: Connect works on the outline of a flat polygon only"));
    }
    let mut lp = vec![a];
    let mut cur = *next.get(&a).ok_or_else(|| inv("vertex is not on the polygon's outline"))?;
    while cur != a && lp.len() <= next.len() {
        lp.push(cur);
        cur = next[&cur];
    }
    if lp.len() != next.len() {
        return Err(inv("the polygon between the two vertices is not one simple outline"));
    }
    let ib = lp.iter().position(|&x| x == b).ok_or_else(|| inv("the second vertex is inside the polygon, not on its outline"))?;
    let p1: Vec<u32> = lp[..=ib].to_vec();
    let mut p2: Vec<u32> = lp[ib..].to_vec();
    p2.push(a);
    let n0 = reg.iter().map(|&f| t.face_normal_raw(f)).sum::<Vec3>();
    let mut tris_l: Vec<[u32; 3]> = Vec::new();
    for poly in [&p1, &p2] {
        let pts: Vec<Vec3> = poly.iter().map(|&v| t.positions[v as usize]).collect();
        if newell(&pts).dot(n0) <= 0.0 {
            return Err(inv("a straight edge between these vertices would run outside the polygon (concave outline)"));
        }
        let (tr, _, fan) = triangulate_loop(&pts);
        if fan {
            return Err(inv("could not split the polygon cleanly along that line"));
        }
        tris_l.extend(tr.iter().map(|x| x.map(|k| poly[k as usize])));
    }
    let mut w = Work::new(m, Channels::of_node(scene, node, m));
    let f0 = *reg.iter().next().unwrap();
    let (sub, surf) = (w.faces[f0 as usize].sub, w.faces[f0 as usize].surf);
    w.faces.retain(|x| !matches!(x.src, Src::Kept(o) if reg.contains(&o)));
    for tr in &tris_l {
        w.faces.push(WFace { v: tr.map(|l| render_at[&l]), sub, src: Src::New, surf });
    }
    let rb = w.finish(false);
    let label = format!("Connect vertices ({} faces re-split)", reg.len());
    let Some(edit) = scene_edit(scene, node, mi, &label, &rb) else { return Ok(None) };
    Ok(Some(OpOutcome { edit, faces_after: rb.new_faces(), new_node: None, face_map: None }.with_face_map(scene, node)))
}

pub fn bridge_loops(scene: &Scene, node: usize, la: &BTreeSet<u32>, lb: &BTreeSet<u32>, o: &BridgeOptions) -> Result<Option<OpOutcome>, MeshError> {
    let (mi, m, t) = ctx(scene, node)?;
    let all = loops(&t);
    let find = |sel: &BTreeSet<u32>| all.iter().position(|l| l.iter().any(|s| sel.contains(&s.e)));
    let (Some(ia), Some(ib)) = (find(la), find(lb)) else { return Err(inv("pick one open edge on each of the two border loops to bridge")) };
    if ia == ib {
        return Err(inv("both picks are on the same border loop: pick edges of two different holes / borders"));
    }
    let (a, bl) = (&all[ia], &all[ib]);
    let bs: Vec<Step> = bl.iter().rev().copied().collect();
    let (na, nb) = (a.len(), bs.len());
    let pa = |i: usize| t.positions[a[i % na].v as usize];
    let pb = |j: usize| t.positions[bs[j % nb].v as usize];
    let off = (0..nb).min_by(|&x, &y| {
        let cost = |k: usize| (0..na).map(|i| (pa(i) - pb((i * nb + na / 2) / na + k)).length()).sum::<f32>();
        cost(x).total_cmp(&cost(y))
    }).unwrap_or(0);
    let mut w = Work::new(m, Channels::of_node(scene, node, m));
    // render vertex per loop corner: a copy of the border face's corner (bridge shading is its own)
    let mut ra = Vec::with_capacity(na);
    for s in a {
        ra.push(w.copy_vertex(t.corner_render(m, s.f, s.v).unwrap_or(t.members(s.v)[0])));
    }
    let mut rbv = Vec::with_capacity(nb);
    for s in &bs {
        rbv.push(w.copy_vertex(t.corner_render(m, s.f, s.v).unwrap_or(t.members(s.v)[0])));
    }
    // zipper: (i, j) walk both loops once, advancing the side with the shorter diagonal
    let mut tris: Vec<([u32; 3], [Vec3; 3])> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < na || j < nb {
        let adv_a = if i >= na {
            false
        } else if j >= nb {
            true
        } else {
            (pa(i + 1) - pb(j + off)).length() <= (pa(i) - pb(j + 1 + off)).length()
        };
        if adv_a {
            tris.push(([ra[(i + 1) % na], ra[i % na], rbv[(j + off) % nb]], [pa(i + 1), pa(i), pb(j + off)]));
            i += 1;
        } else {
            tris.push(([ra[i % na], rbv[(j + off) % nb], rbv[(j + 1 + off) % nb]], [pa(i), pb(j + off), pb(j + 1 + off)]));
            j += 1;
        }
    }
    let mat = o.material.filter(|&x| x < scene.materials.len()).or_else(|| common_material(m, &t, a.iter().map(|s| s.f))).unwrap_or(0);
    let sub = w.sub_for(mat);
    let surf = w.faces.get(a[0].f as usize).map_or(0, |x| x.surf);
    let mut acc: BTreeMap<u32, Vec3> = BTreeMap::new();
    let sign = crate::create_impl::winding_sign(scene, Some(node));
    let sign = crate::create_impl::local_sign(m, a.iter().chain(bl.iter()).map(|s| s.f), sign);
    for (v, p) in &tris {
        let fnrm = (p[1] - p[0]).cross(p[2] - p[0]) * sign;
        for &r in v {
            *acc.entry(r).or_default() += fnrm;
        }
    }
    for (r, nrm) in &acc {
        set_normal(&mut w.m, *r as usize, nrm.normalize_or(Vec3::Y));
    }
    for (v, p) in &tris {
        if (p[1] - p[0]).cross(p[2] - p[0]).length_squared() > 1e-24 {
            w.faces.push(WFace { v: *v, sub, src: Src::New, surf });
        }
    }
    let rb = w.finish(false);
    let label = format!("Bridge loops ({na} + {nb} vertices)");
    let Some(edit) = scene_edit(scene, node, mi, &label, &rb) else { return Ok(None) };
    Ok(Some(OpOutcome { edit, faces_after: rb.new_faces(), new_node: None, face_map: None }.with_face_map(scene, node)))
}

pub fn loop_plane(pts: &[Vec3]) -> (Vec3, Vec3) {
    let n = pts.len().max(1) as f32;
    let c = pts.iter().copied().sum::<Vec3>() / n;
    (c, newell(pts).normalize_or(Vec3::Y))
}
