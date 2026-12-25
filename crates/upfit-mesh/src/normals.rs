//! Mesh normals with smoothing groups. Shared by mesh editing and auto-LOD (`upfit-lod` calls
//! [`recompute_grouped`] with [`NormalOptions::LOD`], which is exactly what it needs).
//!
//! * **Smoothing groups are kept**: render vertices are grouped by (position, stored normal). A
//!   hard edge is a split vertex with a different stored normal, so it stays its own group and
//!   keeps its crease; UV-only splits share the stored normal and are smoothed together.
//! * Each group's normal = weighted sum of the unit face normals of the triangles that use the
//!   group ([`Weighting`]).
//! * Tangents are re-orthogonalised to the new normal (direction and handedness kept); UVs,
//!   colours and everything else are untouched.

use glam::Vec3;
use upfit_scene::Mesh;

/// How face normals are weighted at a vertex.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Weighting {
    /// By the corner angle (the usual "smooth" look; default).
    #[default]
    Angle,
    /// By triangle area (big faces dominate).
    Area,
    /// Every face counts the same.
    Uniform,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormalOptions {
    /// Keep the stored normal bit-exactly when the new one is within this angle (degrees).
    pub keep_within_deg: f32,
    /// Leave out faces that point against the stored normal (decimation folds; LOD only).
    pub skip_against_stored: bool,
    pub weighting: Weighting,
}

impl NormalOptions {
    /// Auto-LOD: keep within 3 degrees, ignore folded faces, angle weights.
    pub const LOD: NormalOptions = NormalOptions { keep_within_deg: 3.0, skip_against_stored: true, weighting: Weighting::Angle };
    /// Mesh editing: always recompute the affected vertices.
    pub const EDIT: NormalOptions = NormalOptions { keep_within_deg: 0.0, skip_against_stored: false, weighting: Weighting::Angle };
}

/// Recompute normals keeping the stored smoothing groups (see module docs). `only` limits the
/// vertices whose normal (and tangent) may change; `None` = all. Returns the changed vertices.
/// Meshes without normals are left alone.
pub fn recompute_grouped(m: &mut Mesh, only: Option<&[bool]>, opts: NormalOptions) -> Vec<u32> {
    let Some(normals) = m.normals.clone() else { return Vec::new() };
    let nv = m.positions.len();
    if normals.len() != nv {
        return Vec::new();
    }
    let key = |v: usize| -> [u32; 6] {
        let p = m.positions[v];
        let n = normals[v];
        let z = |x: f32| if x == 0.0 { 0 } else { x.to_bits() };
        [z(p[0]), z(p[1]), z(p[2]), z(n[0]), z(n[1]), z(n[2])]
    };
    let mut gmap: std::collections::HashMap<[u32; 6], u32> = std::collections::HashMap::with_capacity(nv);
    let group: Vec<u32> = (0..nv)
        .map(|v| {
            let l = gmap.len() as u32;
            *gmap.entry(key(v)).or_insert(l)
        })
        .collect();
    let ng = gmap.len();
    // groups that need a value
    let wanted: Option<Vec<bool>> = only.map(|o| {
        let mut w = vec![false; ng];
        for v in 0..nv {
            if o.get(v).copied().unwrap_or(false) {
                w[group[v] as usize] = true;
            }
        }
        w
    });
    let mut acc = vec![Vec3::ZERO; ng];
    for t in m.indices.chunks_exact(3) {
        if let Some(w) = &wanted {
            if !t.iter().any(|&v| w[group[v as usize] as usize]) {
                continue;
            }
        }
        let p = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        let fnrm = (p[1] - p[0]).cross(p[2] - p[0]);
        if fnrm.length_squared() == 0.0 {
            continue;
        }
        let fu = fnrm.normalize();
        for k in 0..3 {
            let v = t[k] as usize;
            let weight = match opts.weighting {
                Weighting::Angle => {
                    let a = (p[(k + 1) % 3] - p[k]).normalize_or_zero();
                    let b = (p[(k + 2) % 3] - p[k]).normalize_or_zero();
                    a.dot(b).clamp(-1.0, 1.0).acos()
                }
                Weighting::Area => fnrm.length() * 0.5,
                Weighting::Uniform => 1.0,
            };
            if opts.skip_against_stored {
                let stored = Vec3::from(normals[v]);
                // a face against the stored normal is a fold / flip: never let it darken the group
                if stored.length_squared() > 0.0 && fu.dot(stored) < 0.0 {
                    continue;
                }
            }
            acc[group[v] as usize] += fu * weight;
        }
    }
    let keep_cos = opts.keep_within_deg.to_radians().cos();
    let mut new_n = normals.clone();
    let mut changed = Vec::new();
    for v in 0..nv {
        if only.is_some_and(|o| !o.get(v).copied().unwrap_or(false)) {
            continue;
        }
        let a = acc[group[v] as usize];
        if a.length_squared() < 1e-20 {
            continue;
        }
        let n = a.normalize();
        let stored = Vec3::from(normals[v]);
        let sl = stored.length();
        if opts.keep_within_deg > 0.0 && sl > 0.0 && n.dot(stored / sl) >= keep_cos {
            continue;
        }
        if new_n[v] != n.to_array() {
            new_n[v] = n.to_array();
            changed.push(v as u32);
        }
    }
    reorthogonalise_tangents(m, &normals, &new_n);
    m.normals = Some(new_n);
    changed
}

/// Re-orthogonalise tangents of vertices whose normal changed (direction and handedness kept).
pub fn reorthogonalise_tangents(m: &mut Mesh, old: &[[f32; 3]], new: &[[f32; 3]]) {
    let nv = m.positions.len();
    if let Some(ts) = m.tangents.as_mut() {
        if ts.len() == nv {
            for v in 0..nv {
                if new[v] == old[v] {
                    continue;
                }
                let n = Vec3::from(new[v]);
                let t = Vec3::new(ts[v][0], ts[v][1], ts[v][2]);
                let o = (t - n * n.dot(t)).normalize_or_zero();
                if o != Vec3::ZERO {
                    ts[v] = [o.x, o.y, o.z, ts[v][3]];
                }
            }
        }
    }
}
