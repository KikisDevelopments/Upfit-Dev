//! Logical topology of a render mesh.
//!
//! Render meshes are split along UV, normal and colour seams: one corner of the car body can be
//! three or four render vertices with the same position. Editing must treat them as ONE
//! **logical vertex**, or moving a corner tears the surface open.
//!
//! **Logical vertex rule.** Render vertices `a` and `b` are the same logical vertex when their
//! positions (mesh-local space) are within [`LOGICAL_EPS`] on every axis (Chebyshev distance)
//! AND they are in the same split group (node property `upfit.mesh.split_groups`, absent = all
//! in group 0). Split groups are how pieces that touch but must move independently stay apart:
//! split / unweld, duplicate and mirror-copy give the new render vertices a fresh group; weld
//! puts welded vertices back into one group.
//! Grouping is greedy in render-vertex order (each vertex joins the first earlier group whose
//! representative is within the tolerance), so it is deterministic. z3d seams are bit-identical
//! copies, so the tolerance only absorbs float noise; it is far below any real feature
//! (0.01 mm), so two different vertices are never joined by accident.
//!
//! Faces are the mesh triangles (face id = triangle index in [`upfit_scene::Mesh::indices`], the
//! same id the app's polygon selection already uses). Edges are unordered pairs of logical
//! vertices used by at least one triangle. A triangle with two corners on the same logical vertex
//! (degenerate) has `u32::MAX` for that edge.

use glam::Vec3;
use upfit_scene::Mesh;

/// Position tolerance for "same logical vertex" (metres, per axis).
pub const LOGICAL_EPS: f32 = 1e-5;

/// Missing edge (degenerate triangle side).
pub const NO_EDGE: u32 = u32::MAX;

/// Logical vertices, edges, faces and their adjacency for one mesh. Built from the mesh as it is;
/// rebuild after every geometry edit (ids are not stable across edits).
#[derive(Debug, Clone, Default)]
pub struct Topology {
    /// Render vertex -> logical vertex.
    pub vert_of: Vec<u32>,
    /// Logical vertex position (= its first render vertex), mesh-local space.
    pub positions: Vec<Vec3>,
    /// Triangle -> its three logical corners (render order).
    pub faces: Vec<[u32; 3]>,
    /// Logical edges `[a, b]`, `a < b`.
    pub edges: Vec<[u32; 2]>,
    /// Triangle -> edge of side `k` (corner `k` to corner `k+1`), [`NO_EDGE`] when degenerate.
    pub face_edges: Vec<[u32; 3]>,
    /// Triangle -> sub-mesh index (u32::MAX when no sub-mesh covers it).
    pub face_submesh: Vec<u32>,
    members: Csr,
    vert_faces: Csr,
    vert_edges: Csr,
    edge_faces: Csr,
}

/// Compressed adjacency lists.
#[derive(Debug, Clone, Default)]
struct Csr {
    start: Vec<u32>,
    items: Vec<u32>,
}

impl Csr {
    fn build(n: usize, pairs: impl Iterator<Item = (u32, u32)> + Clone) -> Csr {
        let mut count = vec![0u32; n + 1];
        for (k, _) in pairs.clone() {
            count[k as usize + 1] += 1;
        }
        for i in 0..n {
            count[i + 1] += count[i];
        }
        let mut fill = count.clone();
        let mut items = vec![0u32; count[n] as usize];
        for (k, v) in pairs {
            items[fill[k as usize] as usize] = v;
            fill[k as usize] += 1;
        }
        Csr { start: count, items }
    }
    fn get(&self, k: u32) -> &[u32] {
        let k = k as usize;
        if k + 1 >= self.start.len() {
            return &[];
        }
        &self.items[self.start[k] as usize..self.start[k + 1] as usize]
    }
}

/// Group render positions into logical vertices (see the module docs).
pub fn logical_map(positions: &[[f32; 3]], eps: f32, groups: Option<&[u32]>) -> (Vec<u32>, Vec<Vec3>) {
    use std::collections::HashMap;
    let cell = (eps * 4.0).max(f32::MIN_POSITIVE);
    let key = |p: Vec3| -> (i64, i64, i64) { ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64) };
    let mut grid: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::with_capacity(positions.len());
    let mut reps: Vec<Vec3> = Vec::new();
    let mut rep_group: Vec<u32> = Vec::new();
    let mut map = Vec::with_capacity(positions.len());
    for (r, p) in positions.iter().enumerate() {
        let g = groups.and_then(|gs| gs.get(r).copied()).unwrap_or(0);
        let p = Vec3::from(*p);
        let (x, y, z) = key(p);
        let mut found = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(list) = grid.get(&(x + dx, y + dy, z + dz)) {
                        for &l in list {
                            let d = (reps[l as usize] - p).abs();
                            if rep_group[l as usize] == g && d.x <= eps && d.y <= eps && d.z <= eps {
                                found = Some(found.map_or(l, |f: u32| f.min(l)));
                            }
                        }
                    }
                }
            }
        }
        let l = match found {
            Some(l) => l,
            None => {
                let l = reps.len() as u32;
                reps.push(p);
                rep_group.push(g);
                grid.entry((x, y, z)).or_default().push(l);
                l
            }
        };
        map.push(l);
    }
    (map, reps)
}

impl Topology {
    /// Build with [`LOGICAL_EPS`].
    pub fn new(m: &Mesh) -> Topology {
        Topology::with_eps(m, LOGICAL_EPS)
    }

    pub fn with_eps(m: &Mesh, eps: f32) -> Topology {
        Topology::with_groups(m, eps, None)
    }

    /// Topology of node `node` honouring its split groups (`upfit.mesh.split_groups`: pieces
    /// separated by split / duplicate / mirror stay separate logical vertices). Use this one for
    /// editing; [`Topology::new`] ignores the groups.
    pub fn for_node(scene: &upfit_scene::Scene, node: usize, m: &Mesh) -> Topology {
        let g = crate::build::node_groups(scene, node, m);
        Topology::with_groups(m, LOGICAL_EPS, Some(&g))
    }

    /// Build with explicit split groups (render vertices in different groups never merge).
    pub fn with_groups(m: &Mesh, eps: f32, groups: Option<&[u32]>) -> Topology {
        let (vert_of, positions) = logical_map(&m.positions, eps, groups);
        let nl = positions.len();
        let faces: Vec<[u32; 3]> = m.indices.chunks_exact(3).map(|t| [vert_of[t[0] as usize], vert_of[t[1] as usize], vert_of[t[2] as usize]]).collect();
        let mut edge_ix: std::collections::HashMap<(u32, u32), u32> = std::collections::HashMap::with_capacity(faces.len() * 2);
        let mut edges = Vec::new();
        let mut face_edges = Vec::with_capacity(faces.len());
        for f in &faces {
            let mut fe = [NO_EDGE; 3];
            for k in 0..3 {
                let (a, b) = (f[k], f[(k + 1) % 3]);
                if a == b {
                    continue;
                }
                let key = (a.min(b), a.max(b));
                let next = edges.len() as u32;
                let e = *edge_ix.entry(key).or_insert(next);
                if e == next {
                    edges.push([key.0, key.1]);
                }
                fe[k] = e;
            }
            face_edges.push(fe);
        }
        let mut face_submesh = vec![u32::MAX; faces.len()];
        for (k, s) in m.submeshes.iter().enumerate() {
            for f in (s.start / 3)..((s.start + s.count) / 3) {
                if let Some(x) = face_submesh.get_mut(f as usize) {
                    *x = k as u32;
                }
            }
        }
        let members = Csr::build(nl, vert_of.iter().enumerate().map(|(r, &l)| (l, r as u32)));
        let vf_pairs = faces.iter().enumerate().flat_map(|(f, c)| {
            let c = *c;
            (0..3).filter(move |&k| !c[..k].contains(&c[k])).map(move |k| (c[k], f as u32))
        });
        let vert_faces = Csr::build(nl, vf_pairs);
        let vert_edges = Csr::build(nl, edges.iter().enumerate().flat_map(|(e, ab)| [(ab[0], e as u32), (ab[1], e as u32)]));
        let edge_faces = Csr::build(edges.len(), face_edges.iter().enumerate().flat_map(|(f, fe)| fe.iter().filter(|&&e| e != NO_EDGE).map(move |&e| (e, f as u32))));
        Topology { vert_of, positions, faces, edges, face_edges, face_submesh, members, vert_faces, vert_edges, edge_faces }
    }

    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }
    pub fn face_count(&self) -> usize {
        self.faces.len()
    }
    /// Render vertices of logical vertex `l`.
    pub fn members(&self, l: u32) -> &[u32] {
        self.members.get(l)
    }
    /// Triangles using logical vertex `l` (each once).
    pub fn faces_of_vertex(&self, l: u32) -> &[u32] {
        self.vert_faces.get(l)
    }
    /// Edges ending at logical vertex `l`.
    pub fn edges_of_vertex(&self, l: u32) -> &[u32] {
        self.vert_edges.get(l)
    }
    /// Triangles that have edge `e` as a side (1 = open border, 2 = manifold, more = non-manifold).
    pub fn faces_of_edge(&self, e: u32) -> &[u32] {
        self.edge_faces.get(e)
    }
    /// Edge between logical vertices `a` and `b`.
    pub fn edge_between(&self, a: u32, b: u32) -> Option<u32> {
        let (lo, hi) = (a.min(b), a.max(b));
        self.edges_of_vertex(lo).iter().copied().find(|&e| self.edges[e as usize] == [lo, hi])
    }
    /// Logical vertices sharing an edge with `l`.
    pub fn neighbours(&self, l: u32) -> impl Iterator<Item = u32> + '_ {
        self.edges_of_vertex(l).iter().map(move |&e| {
            let [a, b] = self.edges[e as usize];
            if a == l {
                b
            } else {
                a
            }
        })
    }
    /// True when edge `e` has exactly one adjacent triangle.
    pub fn is_border(&self, e: u32) -> bool {
        self.faces_of_edge(e).len() == 1
    }
    /// Unnormalised triangle normal (cross product; length = 2 x area) in mesh space.
    pub fn face_normal_raw(&self, f: u32) -> Vec3 {
        let [a, b, c] = self.faces[f as usize].map(|v| self.positions[v as usize]);
        (b - a).cross(c - a)
    }
    pub fn face_normal(&self, f: u32) -> Vec3 {
        self.face_normal_raw(f).normalize_or_zero()
    }
    pub fn face_center(&self, f: u32) -> Vec3 {
        let [a, b, c] = self.faces[f as usize].map(|v| self.positions[v as usize]);
        (a + b + c) / 3.0
    }
    pub fn edge_center(&self, e: u32) -> Vec3 {
        let [a, b] = self.edges[e as usize];
        (self.positions[a as usize] + self.positions[b as usize]) * 0.5
    }
    /// Sharp edge: the render normals of its two sides differ at either end (the mesh stores a
    /// crease there), or it is a border. Needs the mesh the topology was built from.
    pub fn is_hard_edge(&self, m: &Mesh, e: u32) -> bool {
        let fs = self.faces_of_edge(e);
        if fs.len() != 2 {
            return true;
        }
        let Some(n) = m.normals.as_ref() else { return false };
        let [a, b] = self.edges[e as usize];
        for l in [a, b] {
            let pick = |f: u32| -> Option<[f32; 3]> {
                let k = self.faces[f as usize].iter().position(|&c| c == l)?;
                Some(n[m.indices[f as usize * 3 + k] as usize])
            };
            match (pick(fs[0]), pick(fs[1])) {
                (Some(x), Some(y)) if Vec3::from(x).dot(Vec3::from(y)) < 0.9999 => return true,
                _ => {}
            }
        }
        false
    }
    /// Render vertex used by triangle `f` at logical corner `l`.
    pub fn corner_render(&self, m: &Mesh, f: u32, l: u32) -> Option<u32> {
        let k = self.faces[f as usize].iter().position(|&c| c == l)?;
        Some(m.indices[f as usize * 3 + k])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::cube_split;

    #[test]
    fn cube_with_split_seams_has_8_logical_vertices() {
        let m = cube_split();
        assert_eq!(m.positions.len(), 24);
        let t = Topology::new(&m);
        assert_eq!(t.vertex_count(), 8);
        assert_eq!(t.face_count(), 12);
        assert_eq!(t.edge_count(), 18);
        assert!((0..t.edge_count() as u32).all(|e| t.faces_of_edge(e).len() == 2));
        for l in 0..8 {
            assert_eq!(t.members(l).len(), 3);
        }
        // cube faces are split per side: every box edge is hard, face diagonals are soft
        let hard = (0..18u32).filter(|&e| t.is_hard_edge(&m, e)).count();
        assert_eq!(hard, 12);
    }
}
