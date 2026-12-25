//! Unwrap (LSCM) and smart project bodies.
//!
//! **LSCM** (least-squares conformal maps, Lévy, Petitjean, Ray, Maillot 2002; own
//! implementation from the paper's energy): every triangle is laid flat in its own plane; the
//! energy is the area-weighted squared violation of the Cauchy-Riemann equations of the linear
//! map from the flat triangle to UV, summed over the chart. With two or more fixed (pinned)
//! vertices the minimiser is unique; it is found with conjugate gradients on the normal
//! equations (Jacobi preconditioner, f64), matrix-free. Charts come from cutting the selection
//! along marked seams (+ existing UV splits unless `continuous`, + hard edges when asked, + the
//! selection border, + non-manifold edges).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use glam::DVec3;
use upfit_scene::Scene;

use super::apply::{apply_corners, Corners};
use super::pack_impl::pack_with_areas;
use super::query::{flat3, tri_stretch};
use super::topology::{Dsu, UvTopology};
use super::unwrap::{Distortion, InPlaceFit, SmartOptions, UnwrapMethod, UnwrapOptions, UnwrapPlacement};
use super::UvEdit;
use crate::topo::NO_EDGE;
use crate::{node_mesh, MeshError};

/// Edges where the surface folds back by more than this (cosine of the angle between the two
/// face normals; -0.5 = 120 degrees) are always cut: a fold that tight (double-sided panels,
/// a skin folded over a rim) cannot lie flat without overlapping and makes LSCM flip faces.
const FOLD_COS: f32 = -0.5;

/// One chart: faces (mesh ids) and, per face corner, the chart vertex.
struct Chart {
    faces: Vec<u32>,
    corner: Vec<[u32; 3]>,
    nverts: usize,
}

/// Cut the selection into charts.
fn charts(t: &UvTopology, fs: &[u32], cut: &dyn Fn(u32) -> bool) -> Vec<Chart> {
    let idx: HashMap<u32, usize> = fs.iter().enumerate().map(|(i, &f)| (f, i)).collect();
    let n = fs.len();
    let mut cdsu = Dsu::new(n * 3);
    let mut fdsu = Dsu::new(n);
    // within a face, corners on the same logical vertex (degenerate) are one
    for (i, &f) in fs.iter().enumerate() {
        let c = t.topo.faces[f as usize];
        for a in 0..3 {
            for b in a + 1..3 {
                if c[a] == c[b] {
                    cdsu.union((i * 3 + a) as u32, (i * 3 + b) as u32);
                }
            }
        }
    }
    let mut done: BTreeSet<u32> = BTreeSet::new();
    for &f in fs {
        for k in 0..3 {
            let e = t.topo.face_edges[f as usize][k];
            if e == NO_EDGE || !done.insert(e) || cut(e) {
                continue;
            }
            let ef: Vec<u32> = t.topo.faces_of_edge(e).iter().copied().filter(|g| idx.contains_key(g)).collect();
            if ef.len() != 2 || t.topo.faces_of_edge(e).len() != 2 {
                continue; // border of the selection or non-manifold: cut
            }
            let (fa, fb) = (ef[0], ef[1]);
            let (ia, ib) = (idx[&fa], idx[&fb]);
            fdsu.union(ia as u32, ib as u32);
            for &l in &t.topo.edges[e as usize] {
                let ka = t.topo.faces[fa as usize].iter().position(|&x| x == l).unwrap();
                let kb = t.topo.faces[fb as usize].iter().position(|&x| x == l).unwrap();
                cdsu.union((ia * 3 + ka) as u32, (ib * 3 + kb) as u32);
            }
        }
    }
    let mut chart_of_root: BTreeMap<u32, usize> = BTreeMap::new();
    let mut out: Vec<Chart> = Vec::new();
    let mut vmap: Vec<HashMap<u32, u32>> = Vec::new();
    for (i, &f) in fs.iter().enumerate() {
        let r = fdsu.find(i as u32);
        let ci = *chart_of_root.entry(r).or_insert_with(|| {
            out.push(Chart { faces: Vec::new(), corner: Vec::new(), nverts: 0 });
            vmap.push(HashMap::new());
            out.len() - 1
        });
        let mut cs = [0u32; 3];
        for k in 0..3 {
            let root = cdsu.find((i * 3 + k) as u32);
            let next = vmap[ci].len() as u32;
            cs[k] = *vmap[ci].entry(root).or_insert(next);
        }
        out[ci].faces.push(f);
        out[ci].corner.push(cs);
    }
    for (c, m) in out.iter_mut().zip(&vmap) {
        c.nverts = m.len();
    }
    out
}

/// Sparse rows (col, value) of the LSCM system over 2 * nverts unknowns (u_i = 2i, v_i = 2i+1).
fn lscm_rows(t: &UvTopology, ch: &Chart) -> Vec<Vec<(u32, f64)>> {
    let mut rows = Vec::with_capacity(ch.faces.len() * 2);
    for (j, &f) in ch.faces.iter().enumerate() {
        let p = flat3(t, f);
        let area = 0.5 * ((p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]));
        if area <= 1e-20 {
            continue;
        }
        let s = 1.0 / (2.0 * area.sqrt());
        let mut r1 = Vec::with_capacity(6);
        let mut r2 = Vec::with_capacity(6);
        for k in 0..3 {
            // edge opposite corner k: p[k+2] - p[k+1]
            let a = p[(k + 1) % 3];
            let b = p[(k + 2) % 3];
            let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
            let vi = ch.corner[j][k];
            // r1 = u_x - v_y = sum(-ey u - ex v); r2 = u_y + v_x = sum(ex u - ey v)
            r1.push((2 * vi, -ey * s));
            r1.push((2 * vi + 1, -ex * s));
            r2.push((2 * vi, ex * s));
            r2.push((2 * vi + 1, -ey * s));
        }
        rows.push(r1);
        rows.push(r2);
    }
    rows
}

/// Solve the chart with fixed values `fixed` (unknown -> value). Returns (solution, converged).
fn solve(rows: &[Vec<(u32, f64)>], n: usize, fixed: &BTreeMap<u32, f64>, max_it: u32) -> (Vec<f64>, bool) {
    let mut x = vec![0.0f64; n];
    for (&k, &v) in fixed {
        x[k as usize] = v;
    }
    let free: Vec<bool> = (0..n).map(|i| !fixed.contains_key(&(i as u32))).collect();
    // b = -A_f^T (A_p x_p)
    let mut b = vec![0.0f64; n];
    for r in rows {
        let ap: f64 = r.iter().filter(|(c, _)| !free[*c as usize]).map(|(c, v)| v * x[*c as usize]).sum();
        if ap != 0.0 {
            for &(c, v) in r {
                if free[c as usize] {
                    b[c as usize] -= v * ap;
                }
            }
        }
    }
    let mut diag = vec![0.0f64; n];
    for r in rows {
        for &(c, v) in r {
            diag[c as usize] += v * v;
        }
    }
    let apply = |p: &[f64], out: &mut [f64]| {
        out.iter_mut().for_each(|o| *o = 0.0);
        for r in rows {
            let s: f64 = r.iter().filter(|(c, _)| free[*c as usize]).map(|(c, v)| v * p[*c as usize]).sum();
            if s != 0.0 {
                for &(c, v) in r {
                    if free[c as usize] {
                        out[c as usize] += v * s;
                    }
                }
            }
        }
    };
    let mut xf = vec![0.0f64; n];
    let mut r = b.clone();
    let inv: Vec<f64> = (0..n).map(|i| if free[i] && diag[i] > 0.0 { 1.0 / diag[i] } else { 0.0 }).collect();
    let mut z: Vec<f64> = (0..n).map(|i| r[i] * inv[i]).collect();
    let mut p = z.clone();
    let mut rz: f64 = (0..n).map(|i| r[i] * z[i]).sum();
    let b2: f64 = b.iter().map(|v| v * v).sum::<f64>().max(1e-300);
    let mut ap = vec![0.0f64; n];
    let mut converged = rz.abs() < 1e-300;
    for _ in 0..max_it {
        if converged {
            break;
        }
        apply(&p, &mut ap);
        let pap: f64 = (0..n).map(|i| p[i] * ap[i]).sum();
        if pap.abs() < 1e-300 {
            break;
        }
        let a = rz / pap;
        for i in 0..n {
            xf[i] += a * p[i];
            r[i] -= a * ap[i];
        }
        let r2: f64 = r.iter().map(|v| v * v).sum();
        if r2 / b2 < 1e-20 {
            converged = true;
            break;
        }
        for i in 0..n {
            z[i] = r[i] * inv[i];
        }
        let rz2: f64 = (0..n).map(|i| r[i] * z[i]).sum();
        let beta = rz2 / rz;
        rz = rz2;
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
    }
    for i in 0..n {
        if free[i] {
            x[i] = xf[i];
        }
    }
    (x, converged)
}

/// Chart vertex 3D positions (first corner wins).
fn chart_positions(t: &UvTopology, ch: &Chart) -> Vec<DVec3> {
    let mut pos = vec![DVec3::ZERO; ch.nverts];
    for (j, &f) in ch.faces.iter().enumerate() {
        for k in 0..3 {
            pos[ch.corner[j][k] as usize] = t.topo.positions[t.topo.faces[f as usize][k] as usize].as_dvec3();
        }
    }
    pos
}

fn signed_area(q: [[f64; 2]; 3]) -> f64 {
    0.5 * ((q[1][0] - q[0][0]) * (q[2][1] - q[0][1]) - (q[2][0] - q[0][0]) * (q[1][1] - q[0][1]))
}

struct Solved {
    uv: Vec<[f64; 2]>,
    pinned: bool,
    converged: bool,
}

fn solve_chart(t: &UvTopology, ch: &Chart, use_pins: bool, max_it: u32) -> Solved {
    let pos = chart_positions(t, ch);
    let mut pins: BTreeMap<u32, [f64; 2]> = BTreeMap::new();
    if use_pins {
        for (j, &f) in ch.faces.iter().enumerate() {
            for k in 0..3 {
                let u = t.faces[f as usize][k];
                if t.pinned[u as usize] {
                    let p = t.uv[u as usize];
                    pins.insert(ch.corner[j][k], [p[0] as f64, p[1] as f64]);
                }
            }
        }
    }
    let user_pins = pins.len();
    if pins.len() < 2 {
        // auto pins: farthest pair (two sweeps), placed at their 3D distance along U
        let start = pins.keys().next().copied().unwrap_or(0) as usize;
        let far = |from: usize| (0..pos.len()).max_by(|&a, &b| (pos[a] - pos[from]).length_squared().partial_cmp(&(pos[b] - pos[from]).length_squared()).unwrap()).unwrap_or(0);
        let a = if user_pins == 1 { start } else { far(start) };
        let b = far(a);
        let d = (pos[b] - pos[a]).length().max(1e-9);
        let pa = pins.get(&(a as u32)).copied().unwrap_or([0.0, 0.0]);
        pins.insert(a as u32, pa);
        if b != a {
            pins.insert(b as u32, [pa[0] + d, pa[1]]);
        }
    }
    let rows = lscm_rows(t, ch);
    let fixed: BTreeMap<u32, f64> = pins.iter().flat_map(|(&v, p)| [(2 * v, p[0]), (2 * v + 1, p[1])]).collect();
    let (x, converged) = solve(&rows, ch.nverts * 2, &fixed, max_it);
    let uv = (0..ch.nverts).map(|i| [x[2 * i], x[2 * i + 1]]).collect();
    Solved { uv, pinned: user_pins >= 2, converged }
}

/// Solve `c`; when the result folds over (faces whose winding disagrees with the chart's
/// majority) and the chart is not held by user pins, split it into connected same-winding pieces
/// and solve those again (up to 3 levels).
fn refine(t: &UvTopology, c: Chart, opts: &UnwrapOptions, depth: u32, out_c: &mut Vec<Chart>, out_s: &mut Vec<Solved>) {
    let s = solve_chart(t, &c, opts.use_pins, opts.max_iterations);
    let signs: Vec<f64> = (0..c.faces.len()).map(|j| signed_area(c.corner[j].map(|v| s.uv[v as usize]))).collect();
    let maj: f64 = signs.iter().sum::<f64>().signum();
    let bad = signs.iter().filter(|&&a| a * maj < 0.0).count();
    if bad == 0 || s.pinned || depth >= 3 || c.faces.len() < 2 {
        out_c.push(c);
        out_s.push(s);
        return;
    }
    // components of faces with the same winding, connected through chart edges
    let mut by_edge: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (j, cc) in c.corner.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (cc[k], cc[(k + 1) % 3]);
            if a != b {
                by_edge.entry((a.min(b), a.max(b))).or_default().push(j);
            }
        }
    }
    let mut dsu = Dsu::new(c.faces.len());
    for list in by_edge.values() {
        for w in list.windows(2) {
            if (signs[w[0]] >= 0.0) == (signs[w[1]] >= 0.0) {
                dsu.union(w[0] as u32, w[1] as u32);
            }
        }
    }
    let mut groups: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for j in 0..c.faces.len() {
        groups.entry(dsu.find(j as u32)).or_default().push(j);
    }
    if groups.len() < 2 {
        out_c.push(c);
        out_s.push(s);
        return;
    }
    for g in groups.into_values() {
        let mut map: HashMap<u32, u32> = HashMap::new();
        let mut sub = Chart { faces: Vec::with_capacity(g.len()), corner: Vec::with_capacity(g.len()), nverts: 0 };
        for j in g {
            sub.faces.push(c.faces[j]);
            sub.corner.push(c.corner[j].map(|v| {
                let n = map.len() as u32;
                *map.entry(v).or_insert(n)
            }));
        }
        sub.nverts = map.len();
        refine(t, sub, opts, depth + 1, out_c, out_s);
    }
}

pub(super) fn unwrap(scene: &Scene, node: usize, channel: u8, faces: &BTreeSet<u32>, opts: &UnwrapOptions) -> Result<UvEdit, MeshError> {
    if opts.method == UnwrapMethod::AngleBased {
        return Err(MeshError::NotImplemented("angle-based (ABF) unwrap"));
    }
    let t = UvTopology::build(scene, node, channel)?;
    let (_, m) = node_mesh(scene, node)?;
    let fs: Vec<u32> = faces.iter().copied().filter(|&f| (f as usize) < t.face_count()).collect();
    if fs.is_empty() {
        return Ok(UvEdit::default());
    }
    let fold = |e: u32| {
        let fs = t.topo.faces_of_edge(e);
        fs.len() == 2 && t.topo.face_normal(fs[0]).dot(t.topo.face_normal(fs[1])) < FOLD_COS
    };
    let cut = |e: u32| t.marked_seams.contains(&e) || (!opts.continuous && t.is_split_logical(e)) || (opts.cut_hard_edges && t.topo.is_hard_edge(m, e)) || fold(e);
    let cs = charts(&t, &fs, &cut);
    let n_cut = cs.len();
    let mut cs2 = Vec::new();
    let mut solved = Vec::new();
    for c in cs {
        refine(&t, c, opts, 0, &mut cs2, &mut solved);
    }
    let cs = cs2;
    let mut dist = Distortion { charts: cs.len(), faces: fs.len(), ..Default::default() };
    let mut notes = Vec::new();
    if cs.len() > n_cut {
        notes.push(format!("some charts folded over themselves (closed or doubled-back surface): {} charts were split into {} where the fold flipped faces; mark seams there for a cleaner cut", n_cut, cs.len()));
    }
    // orientation: match each unpinned chart's winding to its old UVs' majority (mirrored source)
    for (c, s) in cs.iter().zip(solved.iter_mut()) {
        if !s.converged {
            dist.unconverged += 1;
        }
        if s.pinned {
            continue;
        }
        let old: f64 = c.faces.iter().map(|&f| t.face_area_uv(f) as f64).sum();
        let new: f64 = (0..c.faces.len()).map(|j| signed_area(c.corner[j].map(|v| s.uv[v as usize]))).sum();
        if (old < 0.0 && new > 0.0) || (old >= 0.0 && new < 0.0 && old != 0.0) {
            for p in s.uv.iter_mut() {
                p[0] = -p[0];
            }
        }
    }
    // placement 1: every unpinned chart is turned / scaled / moved onto its old UVs (least-squares
    // similarity over its corners), so a re-unwrap keeps the island where the user had it; charts
    // without usable old UVs are turned to their smallest bounding rectangle, size in metres
    let free: Vec<usize> = (0..cs.len()).filter(|&i| !solved[i].pinned).collect();
    for &i in &free {
        let c = &cs[i];
        let mut src = Vec::new();
        let mut dst = Vec::new();
        for (j, &f) in c.faces.iter().enumerate() {
            for k in 0..3 {
                src.push(solved[i].uv[c.corner[j][k] as usize]);
                let o = t.uv[t.faces[f as usize][k] as usize];
                dst.push([o[0] as f64, o[1] as f64]);
            }
        }
        let old_area: f64 = c.faces.iter().map(|&f| (t.face_area_uv(f) as f64).abs()).sum();
        let (a, b) = if old_area > 1e-12 {
            super::edit_impl::similarity(&src, &dst)
        } else {
            let ang = super::pack_impl::best_angle(&solved[i].uv);
            let (lo, hi) = t.bounds(c.faces.iter().flat_map(|&f| t.faces[f as usize])).unwrap_or(([0.0; 2], [0.0; 2]));
            let oc = [0.5 * (lo[0] + hi[0]) as f64, 0.5 * (lo[1] + hi[1]) as f64];
            let a = [ang.cos(), ang.sin()];
            let n = solved[i].uv.len().max(1) as f64;
            let cx = solved[i].uv.iter().map(|p| a[0] * p[0] - a[1] * p[1]).sum::<f64>() / n;
            let cy = solved[i].uv.iter().map(|p| a[0] * p[1] + a[1] * p[0]).sum::<f64>() / n;
            (a, [oc[0] - cx, oc[1] - cy])
        };
        for p in solved[i].uv.iter_mut() {
            *p = [a[0] * p[0] - a[1] * p[1] + b[0], a[0] * p[1] + a[1] * p[0] + b[1]];
        }
    }
    // placement 2: pack, or fit back in place
    let partial = fs.len() < t.face_count();
    let mode = match opts.placement {
        UnwrapPlacement::Auto if partial => UnwrapPlacement::InPlace(InPlaceFit::FitBounds),
        UnwrapPlacement::Auto => UnwrapPlacement::Pack,
        x => x,
    };
    let old_box = t.bounds(fs.iter().flat_map(|&f| t.faces[f as usize])).filter(|(lo, hi)| hi[0] - lo[0] > 1e-9 && hi[1] - lo[1] > 1e-9);
    let mode = match (mode, old_box) {
        (UnwrapPlacement::InPlace(_), None) => {
            notes.push("in-place unwrap: the faces had no usable old UVs (zero area), so the charts were packed into 0..1 instead".to_string());
            UnwrapPlacement::Pack
        }
        (m, _) => m,
    };
    if let (UnwrapPlacement::InPlace(fit), Some((lo, hi))) = (mode, old_box) {
        if !free.is_empty() {
            if free.len() > 1 {
                let po = opts.pack.unwrap_or_default();
                let po = super::pack::PackOptions { keep_scale: false, ..po };
                let pts: Vec<Vec<[f32; 2]>> = free.iter().map(|&i| solved[i].uv.iter().map(|p| [p[0] as f32, p[1] as f32]).collect()).collect();
                let a3: Vec<f64> = free.iter().map(|&i| cs[i].faces.iter().map(|&f| t.face_area_3d(f) as f64).sum()).collect();
                let auv: Vec<f64> = free.iter().map(|&i| (0..cs[i].faces.len()).map(|j| signed_area(cs[i].corner[j].map(|v| solved[i].uv[v as usize])).abs()).sum()).collect();
                let (places, _) = pack_with_areas(&pts, &a3, &auv, &po);
                for (k, &i) in free.iter().enumerate() {
                    for p in solved[i].uv.iter_mut() {
                        let q = places[k].apply([p[0] as f32, p[1] as f32]);
                        *p = [q[0] as f64, q[1] as f64];
                    }
                }
            }
            let (mut nlo, mut nhi) = ([f64::MAX; 2], [f64::MIN; 2]);
            for &i in &free {
                for p in &solved[i].uv {
                    for k in 0..2 {
                        nlo[k] = nlo[k].min(p[k]);
                        nhi[k] = nhi[k].max(p[k]);
                    }
                }
            }
            let (olo, ohi) = ([lo[0] as f64, lo[1] as f64], [hi[0] as f64, hi[1] as f64]);
            let nspan = [(nhi[0] - nlo[0]).max(1e-12), (nhi[1] - nlo[1]).max(1e-12)];
            let s = match fit {
                InPlaceFit::FitBounds => ((ohi[0] - olo[0]) / nspan[0]).min((ohi[1] - olo[1]) / nspan[1]),
                InPlaceFit::SameArea => {
                    let old_area: f64 = fs.iter().map(|&f| (t.face_area_uv(f) as f64).abs()).sum();
                    let new_area: f64 = free.iter().map(|&i| (0..cs[i].faces.len()).map(|j| signed_area(cs[i].corner[j].map(|v| solved[i].uv[v as usize])).abs()).sum::<f64>()).sum();
                    if new_area > 1e-30 { (old_area / new_area).sqrt() } else { 1.0 }
                }
            };
            let nc = [0.5 * (nlo[0] + nhi[0]), 0.5 * (nlo[1] + nhi[1])];
            let oc = [0.5 * (olo[0] + ohi[0]), 0.5 * (olo[1] + ohi[1])];
            // shrink by a hair so f32 rounding never pokes out of the old box
            let s = if fit == InPlaceFit::FitBounds { s * (1.0 - 1e-6) } else { s };
            for &i in &free {
                for p in solved[i].uv.iter_mut() {
                    *p = [(p[0] - nc[0]) * s + oc[0], (p[1] - nc[1]) * s + oc[1]];
                }
            }
            notes.push(format!("unwrapped in place: {} chart(s) fitted into their old UV box ({:.4},{:.4})..({:.4},{:.4}){}", free.len(), lo[0], lo[1], hi[0], hi[1], if fit == InPlaceFit::SameArea { " at the same UV area" } else { "" }));
        }
    } else if let Some(po) = &opts.pack {
        if !free.is_empty() {
            let pts: Vec<Vec<[f32; 2]>> = free.iter().map(|&i| solved[i].uv.iter().map(|p| [p[0] as f32, p[1] as f32]).collect()).collect();
            let a3: Vec<f64> = free.iter().map(|&i| cs[i].faces.iter().map(|&f| t.face_area_3d(f) as f64).sum()).collect();
            let auv: Vec<f64> = free.iter().map(|&i| (0..cs[i].faces.len()).map(|j| signed_area(cs[i].corner[j].map(|v| solved[i].uv[v as usize])).abs()).sum()).collect();
            let (places, _) = pack_with_areas(&pts, &a3, &auv, po);
            for (k, &i) in free.iter().enumerate() {
                for p in solved[i].uv.iter_mut() {
                    let q = places[k].apply([p[0] as f32, p[1] as f32]);
                    *p = [q[0] as f64, q[1] as f64];
                }
            }
        }
    }
    // distortion + corners
    let mut corners = Corners::new();
    let (mut w, mut ang, mut co, mut ar) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for (c, s) in cs.iter().zip(&solved) {
        let tot3: f64 = c.faces.iter().map(|&f| t.face_area_3d(f) as f64).sum();
        let qs: Vec<[[f64; 2]; 3]> = c.corner.iter().map(|cc| cc.map(|v| s.uv[v as usize])).collect();
        let totuv: f64 = qs.iter().map(|q| signed_area(*q).abs()).sum();
        let sign: f64 = qs.iter().map(|q| signed_area(*q)).sum::<f64>().signum();
        for (j, &f) in c.faces.iter().enumerate() {
            let q = qs[j];
            let a = t.face_area_3d(f) as f64;
            let sa = signed_area(q);
            if sa * sign < 0.0 {
                dist.flipped += 1;
            }
            let (an, cf) = tri_stretch(flat3(&t, f), q);
            dist.max_angle = dist.max_angle.max(an);
            if a > 0.0 {
                w += a;
                ang += a * an as f64;
                co += a * if cf.is_finite() { (cf as f64).min(10.0) } else { 10.0 };
                let ratio = if tot3 > 0.0 && totuv > 0.0 { (sa.abs() / totuv) / (a / tot3) } else { 0.0 };
                ar += a * if ratio > 0.0 { ratio.ln().abs() } else { 10.0 };
            }
            corners.insert(f, q.map(|p| Some([p[0] as f32, p[1] as f32])));
        }
    }
    if w > 0.0 {
        dist.mean_angle = (ang / w) as f32;
        dist.mean_conformal = (co / w) as f32;
        dist.mean_area_log = (ar / w) as f32;
    }
    let mut e = apply_corners(scene, node, channel, &corners, "UV unwrap")?;
    e.distortion = Some(dist);
    e.notes.extend(notes);
    if dist.unconverged > 0 {
        e.notes.push(format!("{} chart(s) did not fully converge in {} iterations (result applied)", dist.unconverged, opts.max_iterations));
    }
    Ok(e)
}

pub(super) fn smart_project(scene: &Scene, node: usize, channel: u8, faces: &BTreeSet<u32>, opts: &SmartOptions) -> Result<UvEdit, MeshError> {
    let t = UvTopology::build(scene, node, channel)?;
    let fs: Vec<u32> = faces.iter().copied().filter(|&f| (f as usize) < t.face_count()).collect();
    if fs.is_empty() {
        return Ok(UvEdit::default());
    }
    let sel: BTreeSet<u32> = fs.iter().copied().collect();
    let cos_lim = (opts.angle_limit_deg.clamp(1.0, 89.0) as f64).to_radians().cos();
    let normal = |f: u32| t.topo.face_normal(f).as_dvec3();
    let mut order = fs.clone();
    order.sort_by(|&a, &b| t.face_area_3d(b).partial_cmp(&t.face_area_3d(a)).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b)));
    let mut group_of: HashMap<u32, usize> = HashMap::new();
    let mut groups: Vec<(Vec<u32>, DVec3)> = Vec::new();
    for &seed in &order {
        if group_of.contains_key(&seed) || normal(seed) == DVec3::ZERO {
            continue;
        }
        let gi = groups.len();
        let mut n_sum = normal(seed) * t.face_area_3d(seed) as f64;
        let mut members = vec![seed];
        group_of.insert(seed, gi);
        let mut stack = vec![seed];
        while let Some(f) = stack.pop() {
            for k in 0..3 {
                let e = t.topo.face_edges[f as usize][k];
                if e == NO_EDGE || (opts.use_seams && t.marked_seams.contains(&e)) {
                    continue;
                }
                for &g in t.topo.faces_of_edge(e) {
                    if g == f || !sel.contains(&g) || group_of.contains_key(&g) {
                        continue;
                    }
                    let gn = normal(g);
                    if gn.dot(n_sum.normalize_or_zero()) >= cos_lim {
                        group_of.insert(g, gi);
                        n_sum += gn * t.face_area_3d(g) as f64;
                        members.push(g);
                        stack.push(g);
                    }
                }
            }
        }
        groups.push((members, n_sum.normalize_or_zero()));
    }
    // zero-area faces join the group of a neighbour, else their own
    for &f in &fs {
        if !group_of.contains_key(&f) {
            groups.push((vec![f], DVec3::Y));
            group_of.insert(f, groups.len() - 1);
        }
    }
    let pos = |f: u32, k: usize| t.topo.positions[t.topo.faces[f as usize][k] as usize].as_dvec3();
    let mut raw: Vec<Vec<(u32, [[f64; 2]; 3])>> = Vec::new();
    for (members, n) in &groups {
        let n = if *n == DVec3::ZERO { DVec3::Y } else { *n };
        let mut up = DVec3::Y;
        if up.dot(n).abs() > 0.99 {
            up = DVec3::NEG_Z;
        }
        let right = n.cross(up).normalize();
        let up2 = right.cross(n).normalize();
        let mut q: Vec<(u32, [[f64; 2]; 3])> = members.iter().map(|&f| (f, std::array::from_fn(|k| [pos(f, k).dot(right), -pos(f, k).dot(up2)]))).collect();
        let old: f64 = members.iter().map(|&f| t.face_area_uv(f) as f64).sum();
        let new: f64 = q.iter().map(|(_, x)| signed_area(*x)).sum();
        if old != 0.0 && new != 0.0 && old.signum() != new.signum() {
            for (_, x) in q.iter_mut() {
                for p in x.iter_mut() {
                    p[0] = -p[0];
                }
            }
        }
        raw.push(q);
    }
    let pts: Vec<Vec<[f32; 2]>> = raw.iter().map(|g| g.iter().flat_map(|(_, q)| q.map(|p| [p[0] as f32, p[1] as f32])).collect()).collect();
    let a3: Vec<f64> = groups.iter().map(|(m, _)| m.iter().map(|&f| t.face_area_3d(f) as f64).sum()).collect();
    let auv: Vec<f64> = raw.iter().map(|g| g.iter().map(|(_, q)| signed_area(*q).abs()).sum()).collect();
    let (places, notes) = pack_with_areas(&pts, &a3, &auv, &opts.pack);
    let mut corners = Corners::new();
    let mut flipped = 0;
    for (g, pl) in raw.iter().zip(&places) {
        let sign: f64 = g.iter().map(|(_, q)| signed_area(*q)).sum::<f64>().signum();
        for (f, q) in g {
            let uv = q.map(|p| pl.apply([p[0] as f32, p[1] as f32]));
            if signed_area(*q) * sign < 0.0 {
                flipped += 1;
            }
            corners.insert(*f, uv.map(Some));
        }
    }
    let mut e = apply_corners(scene, node, channel, &corners, "UV smart project")?;
    e.notes.extend(notes);
    e.distortion = Some(Distortion { charts: groups.len(), faces: fs.len(), flipped, ..Default::default() });
    Ok(e)
}
