//! Bodies of [`crate::find`].

use std::collections::BTreeSet;

use upfit_scene::{Mesh, Scene};

use crate::find::*;
use crate::{node_mesh, MeshError, Topology};

/// Number of separate face fans around logical vertex `v` (faces connected through edges that
/// contain `v`).
fn fans(t: &Topology, v: u32) -> usize {
    let fs = t.faces_of_vertex(v);
    if fs.len() <= 1 {
        return fs.len();
    }
    let mut parent: Vec<usize> = (0..fs.len()).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for &e in t.edges_of_vertex(v) {
        let ef = t.faces_of_edge(e);
        let idx: Vec<usize> = ef.iter().filter_map(|f| fs.iter().position(|x| x == f)).collect();
        for w in idx.windows(2) {
            let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
            parent[a] = b;
        }
    }
    (0..fs.len()).filter(|&i| find(&mut parent, i) == i).count()
}

pub fn non_manifold_vertices(t: &Topology) -> BTreeSet<u32> {
    let mut out: BTreeSet<u32> = BTreeSet::new();
    for e in non_manifold_edges(t) {
        out.extend(t.edges[e as usize]);
    }
    for v in 0..t.vertex_count() as u32 {
        if !out.contains(&v) && fans(t, v) > 1 {
            out.insert(v);
        }
    }
    out
}

pub fn by_smoothing(t: &Topology, m: &Mesh, seeds: &BTreeSet<u32>) -> BTreeSet<u32> {
    let mut seen: BTreeSet<u32> = seeds.iter().copied().filter(|&f| (f as usize) < t.face_count()).collect();
    let mut stack: Vec<u32> = seen.iter().copied().collect();
    while let Some(f) = stack.pop() {
        for &e in &t.face_edges[f as usize] {
            if e == crate::topo::NO_EDGE {
                continue;
            }
            let fs = t.faces_of_edge(e);
            if fs.len() != 2 || t.is_hard_edge(m, e) {
                continue;
            }
            for &g in fs {
                if seen.insert(g) {
                    stack.push(g);
                }
            }
        }
    }
    seen
}

pub fn select_info(scene: &Scene, node: usize) -> Result<SelectInfo, MeshError> {
    let (_, m) = node_mesh(scene, node)?;
    let t = Topology::for_node(scene, node, m);
    let open = open_edges(&t);
    // boundary loops: connected components of open edges
    let mut loops = 0usize;
    let mut seen_e: BTreeSet<u32> = BTreeSet::new();
    for &e in &open {
        if !seen_e.insert(e) {
            continue;
        }
        loops += 1;
        let mut stack = vec![e];
        while let Some(x) = stack.pop() {
            for v in t.edges[x as usize] {
                for &y in t.edges_of_vertex(v) {
                    if open.contains(&y) && seen_e.insert(y) {
                        stack.push(y);
                    }
                }
            }
        }
    }
    let mut regions = 0usize;
    let mut done = vec![false; t.face_count()];
    for f in 0..t.face_count() as u32 {
        if done[f as usize] {
            continue;
        }
        regions += 1;
        for g in by_smoothing(&t, m, &BTreeSet::from([f])) {
            done[g as usize] = true;
        }
    }
    Ok(SelectInfo {
        node,
        name: scene.nodes[node].name.clone(),
        faces: t.face_count(),
        edges: t.edge_count(),
        vertices: t.vertex_count(),
        open_edges: open.len(),
        boundary_loops: loops,
        non_manifold_edges: non_manifold_edges(&t).len(),
        non_manifold_vertices: non_manifold_vertices(&t).len(),
        hard_edges: hard_edges(&t, m).len(),
        degenerate_faces: degenerate_faces(&t, 1e-10).len(),
        isolated_vertices: isolated_vertices(&t).len(),
        smoothing_regions: regions,
    })
}
