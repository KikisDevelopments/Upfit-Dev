//! Decimation of one part (one scene mesh) with meshoptimizer (`meshopt` crate, MIT OR
//! Apache-2.0; vendored meshoptimizer 1.3, MIT).
//!
//! Guarantees (proved by `tests/simplify.rs` and the sample tests):
//! * **Material boundaries / UV seams / hard normals**: every vertex is first split per material
//!   (a vertex used by two materials becomes two vertices at the same position). meshoptimizer
//!   treats coincident-but-distinct vertices as an attribute *seam* and only collapses seam edges
//!   along the seam, both sides together; z3d UV seams and hard normals are already split
//!   vertices, so the same rule protects them. Output triangles are assigned to the material of
//!   their vertices (all three agree for edge collapse; counted in
//!   [`SimplifyOutput::material_mismatch`]).
//! * **No cracks between separately decimated parts**: a crack can only open where two parts
//!   touch, so every vertex that coincides (0.5 mm, world space) with a vertex of another part
//!   is locked ([`SimplifyParams::shared_locks`]); the crack metric proves they all survive.
//!   The first pass also locks every open border (`LockBorder`); later passes let unshared
//!   open borders simplify along themselves (the part's own outline, reported as `moved`).
//! * **Vertex colours / IDs**: attributes are never interpolated: output vertices are copies of
//!   input vertices ([`SimplifyOutput::vertex_map`]), so colours, UVs, normals, tangents and
//!   `upfit.vertex_ids` are bit-identical on survivors. Boundaries of the DISCRETE game data are
//!   LOCKED: the per-vertex GTA IDs (light ID / dial group, `upfit.vertex_ids`) and colour0 alpha
//!   on materials whose alpha is data (glass tint 0/255, dial group, light ID: glass and emissive
//!   shaders, [`SimplifyParams::alpha_data_materials`]). A vertex with an edge-neighbour (or a
//!   coincident wedge) of a different value never moves, so those regions keep their exact
//!   outline and no triangle spans a new mix of IDs. The continuous channels colour0 R (AO),
//!   G (deform: smooth 78..84 gradients on the sample car, 148 distinct values), B (burn blend,
//!   weight 1.0) and colour1 are weighted attributes instead: locking every colour difference
//!   locked 60 % of the body shell and blocked reduction.
//! * **Permissive fallback (L3/L4 only)**: UV / normal seams may collapse; material boundaries
//!   are `Protect`ed and paint / ID boundaries stay `Lock`ed.
//! * Degenerate triangles and unused vertices are removed; each sub-mesh is re-ordered for the
//!   vertex cache, the vertex buffer for fetch (first-use order). Deterministic: the same input
//!   gives the same bytes (no hashing / threading inside one call).

use crate::metrics;
use crate::{CrackMetric, LodError};
use glam::Vec3;
use meshopt::{SimplifyOptions, SimplifyVertex, VertexDataAdapter};
use upfit_scene::{Mesh, SubMesh};

/// Parameters of [`simplify_mesh`].
#[derive(Debug, Clone, PartialEq)]
pub struct SimplifyParams {
    /// Triangle target (the result may stay above it when locks / the error limit stop it).
    pub target_triangles: usize,
    /// Error limit relative to the mesh's bounding diagonal (meshoptimizer convention).
    pub max_error: f32,
    /// Topology-free clustering instead of edge collapse.
    pub sloppy: bool,
    /// Merge every non-protected sub-mesh into this material before simplifying.
    pub merge_into: Option<usize>,
    /// Materials never merged (glass / emissive).
    pub protected_materials: Vec<usize>,
    /// Lock open borders (default true).
    pub lock_borders: bool,
    /// meshoptimizer `Permissive`: allow collapses across UV / normal seams (L3/L4 fallback).
    /// Material boundaries and paint / ID boundaries stay protected.
    pub permissive: bool,
    /// Per source vertex: locked because it touches another part (empty = none). The crack
    /// metric's `shared_*` fields are computed over these.
    pub shared_locks: Vec<bool>,
    /// Materials whose colour0 alpha is game data (glass tint, dial group, light ID: glass and
    /// emissive shaders); alpha boundaries are locked only on these.
    pub alpha_data_materials: Vec<usize>,
    /// Measure `shared_locks` in the crack metric but do not lock them (L4 sloppy only).
    pub shared_unlocked: bool,
    /// Absolute geometric error limit in model units (metres). `Some` overrides `max_error`
    /// for edge collapse (meshoptimizer `ErrorAbsolute`): the simplifier stops before any
    /// collapse would move the surface further than this (L1 errors of 7-35 cm with
    /// the old relative limit 1.0 were the dents / missing edges seen in the app).
    pub abs_error: Option<f32>,
    /// Multiplier on every attribute weight (normal / UV / colour quadrics). Attributes are not
    /// normalised by meshoptimizer while positions are, so large weights trade geometry for
    /// attribute smoothness.
    pub attr_scale: f32,
    /// Recompute normals of the result within the source smoothing groups.
    pub recompute_normals: bool,
    /// meshoptimizer `ErrorClamped`: clamp attribute error to the position error scale.
    pub error_clamped: bool,
    /// Lock the outlines of vertex-ID regions (light IDs / dial groups). Off only at L4:
    /// the IDs stay exact per vertex, only the region outline may simplify.
    pub id_locks: bool,
    /// meshoptimizer `Prune`: small disconnected pieces may vanish (L4 only).
    pub prune: bool,
    /// `shared_locks` become meshoptimizer `Priority` (kept when possible) instead of `Lock`;
    /// the crack metric still measures them (L3/L4 seams).
    pub shared_priority: bool,
}

impl Default for SimplifyParams {
    fn default() -> Self {
        SimplifyParams {
            target_triangles: 0,
            max_error: 1.0,
            sloppy: false,
            merge_into: None,
            protected_materials: Vec::new(),
            lock_borders: true,
            permissive: false,
            shared_locks: Vec::new(),
            alpha_data_materials: Vec::new(),
            shared_unlocked: false,
            abs_error: None,
            attr_scale: 1.0,
            recompute_normals: false,
            error_clamped: false,
            id_locks: true,
            prune: false,
            shared_priority: false,
        }
    }
}

/// Result of [`simplify_mesh`].
#[derive(Debug, Clone)]
pub struct SimplifyOutput {
    pub mesh: Mesh,
    /// For each output vertex, the source vertex it was copied from (attributes are copied
    /// verbatim: colours, UVs, normals, tangents, IDs are bit-identical on survivors).
    pub vertex_map: Vec<u32>,
    /// Max geometric deviation, absolute model units (source vertices -> result surface).
    pub error: f32,
    pub crack: CrackMetric,
    /// Output triangles whose three vertices came from different materials (0 for edge
    /// collapse; sloppy clustering may produce some, assigned to the first vertex's material).
    pub material_mismatch: usize,
    /// Vertices locked for paint / ID region boundaries.
    pub locked_vertices: usize,
}

/// Simplify `mesh` (see module docs for the guarantees).
pub fn simplify_mesh(mesh: &Mesh, params: &SimplifyParams) -> Result<SimplifyOutput, LodError> {
    simplify_mesh_ids(mesh, None, params)
}

/// [`simplify_mesh`] with per-vertex GTA IDs (`upfit.vertex_ids`: locked at region boundaries,
/// carried exactly via [`remap_ids`]).
pub fn simplify_mesh_ids(mesh: &Mesh, ids: Option<&[u32]>, params: &SimplifyParams) -> Result<SimplifyOutput, LodError> {
    let nv = mesh.positions.len();
    if mesh.indices.iter().any(|&i| i as usize >= nv) {
        return Err(LodError::Invalid(format!("mesh '{}': index out of range", mesh.name)));
    }
    if let Some(ids) = ids {
        if ids.len() != nv {
            return Err(LodError::Invalid(format!("mesh '{}': {} vertex IDs for {nv} vertices", mesh.name, ids.len())));
        }
    }
    // ---- material per triangle (optionally merged) and per-material vertex split
    let merged = |m: usize| -> usize {
        match params.merge_into {
            Some(t) if !params.protected_materials.contains(&m) => t,
            _ => m,
        }
    };
    let mut tri_mat: Vec<usize> = Vec::with_capacity(mesh.indices.len() / 3);
    let mut tri_idx: Vec<u32> = Vec::with_capacity(mesh.indices.len());
    for sm in &mesh.submeshes {
        let s = (sm.start as usize).min(mesh.indices.len());
        let e = (s + sm.count as usize).min(mesh.indices.len());
        for t in mesh.indices[s..e].chunks_exact(3) {
            tri_mat.push(merged(sm.material));
            tri_idx.extend_from_slice(t);
        }
    }
    let mut mats: Vec<usize> = tri_mat.clone();
    mats.sort_unstable();
    mats.dedup();
    let nm = mats.len().max(1);
    let mslot = |m: usize| mats.binary_search(&m).unwrap();
    // split: (source vertex, material) -> expanded vertex, first-use order (deterministic)
    let mut table: Vec<u32> = vec![u32::MAX; nv * nm];
    let mut ex_src: Vec<u32> = Vec::new();
    let mut ex_mat: Vec<usize> = Vec::new();
    let mut ex_idx: Vec<u32> = Vec::with_capacity(tri_idx.len());
    for (t, &m) in tri_idx.chunks_exact(3).zip(&tri_mat) {
        let ms = mslot(m);
        for &v in t {
            let k = v as usize * nm + ms;
            if table[k] == u32::MAX {
                table[k] = ex_src.len() as u32;
                ex_src.push(v);
                ex_mat.push(m);
            }
            ex_idx.push(table[k]);
        }
    }
    drop(table);
    let ne = ex_src.len();
    let pos: Vec<[f32; 3]> = ex_src.iter().map(|&s| mesh.positions[s as usize]).collect();

    // ---- attributes
    let has_n = mesh.normals.as_ref().is_some_and(|n| n.len() == nv);
    let uv_sets: Vec<&Vec<[f32; 2]>> = mesh.uvs.iter().filter(|u| u.len() == nv).take(2).collect();
    let col_sets: Vec<&Vec<[u8; 4]>> = mesh.colors.iter().filter(|c| c.len() == nv).take(2).collect();
    let mut weights: Vec<f32> = Vec::new();
    if has_n {
        weights.extend([0.5; 3]);
    }
    for k in 0..uv_sets.len() {
        weights.extend(if k == 0 { [1.0; 2] } else { [0.5; 2] });
    }
    for k in 0..col_sets.len() {
        weights.extend(if k == 0 { [0.5, 0.5, 1.0, 0.5] } else { [0.25; 4] });
    }
    for w in &mut weights {
        *w *= params.attr_scale;
    }
    let stride = weights.len();
    let mut attrs: Vec<f32> = Vec::with_capacity(ne * stride);
    for &s in &ex_src {
        let s = s as usize;
        if has_n {
            attrs.extend(mesh.normals.as_ref().unwrap()[s]);
        }
        for u in &uv_sets {
            attrs.extend(u[s]);
        }
        for c in &col_sets {
            attrs.extend(c[s].map(|x| x as f32 / 255.0));
        }
    }

    // ---- locks: discrete paint / ID region boundaries
    let weld = metrics::weld_by_position(&pos);
    let discrete = |e: usize| -> (u32, u8) {
        let s = ex_src[e] as usize;
        let id = if params.id_locks { ids.map(|i| i[s]).unwrap_or(0) } else { 0 };
        let a = if params.alpha_data_materials.contains(&ex_mat[e]) { col_sets.first().map(|c| c[s][3]).unwrap_or(0) } else { 0 };
        (id, a)
    };
    let mut lock_pos = vec![false; ne];
    for t in ex_idx.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (t[k] as usize, t[(k + 1) % 3] as usize);
            if discrete(a) != discrete(b) {
                lock_pos[weld[a] as usize] = true;
                lock_pos[weld[b] as usize] = true;
            }
        }
    }
    // vertices touching another part (crack-relevant joins)
    let mut prio_pos = vec![false; ne];
    if params.shared_locks.len() == nv && !params.shared_unlocked {
        for e in 0..ne {
            if params.shared_locks[ex_src[e] as usize] {
                if params.shared_priority {
                    prio_pos[weld[e] as usize] = true;
                } else {
                    lock_pos[weld[e] as usize] = true;
                }
            }
        }
    }
    // a wedge at the same position with a different discrete value is a boundary too
    for e in 0..ne {
        let w = weld[e] as usize;
        if w != e && discrete(e) != discrete(w) {
            lock_pos[w] = true;
        }
    }
    // a lock applies to every wedge at the same position (else the other side could move)
    let locked_vertices = (0..ne).filter(|&e| lock_pos[weld[e] as usize]).count();
    // material boundaries (wedges of different materials at one position): Protect in permissive mode
    let mut first_mat: Vec<usize> = vec![usize::MAX; ne];
    let mut mat_border = vec![false; ne];
    for e in 0..ne {
        let w = weld[e] as usize;
        if first_mat[w] == usize::MAX {
            first_mat[w] = ex_mat[e];
        } else if first_mat[w] != ex_mat[e] {
            mat_border[w] = true;
        }
    }
    let lock: Vec<SimplifyVertex> = (0..ne)
        .map(|e| {
            let w = weld[e] as usize;
            let mut f = SimplifyVertex::None;
            if lock_pos[w] {
                f |= SimplifyVertex::Lock;
            } else if prio_pos[w] {
                f |= SimplifyVertex::Priority;
            }
            if params.permissive && mat_border[w] {
                f |= SimplifyVertex::Protect;
            }
            f
        })
        .collect();

    // ---- simplify
    let target_idx = (params.target_triangles * 3).min(ex_idx.len());
    let bytes: &[u8] = bytemuck::cast_slice(&pos);
    let adapter = VertexDataAdapter::new(bytes, 12, 0).map_err(|e| LodError::Invalid(format!("meshopt: {e:?}")))?;
    let mut opts = SimplifyOptions::None;
    if params.lock_borders {
        opts |= SimplifyOptions::LockBorder;
    }
    if params.permissive {
        opts |= SimplifyOptions::Permissive;
    }
    if params.error_clamped {
        opts |= SimplifyOptions::ErrorClamped;
    }
    if params.prune {
        opts |= SimplifyOptions::Prune;
    }
    let edge_error = match params.abs_error {
        Some(e) => {
            opts |= SimplifyOptions::ErrorAbsolute;
            e
        }
        None => params.max_error,
    };
    let out_idx: Vec<u32> = if target_idx >= ex_idx.len() || ex_idx.is_empty() {
        ex_idx.clone()
    } else if params.sloppy {
        meshopt::simplify_sloppy_with_locks(&ex_idx, &adapter, &lock, target_idx, params.max_error, None)
    } else if stride > 0 {
        meshopt::simplify_with_attributes_and_locks(&ex_idx, &adapter, &attrs, &weights, stride * std::mem::size_of::<f32>(), &lock, target_idx, edge_error, opts, None)
    } else {
        meshopt::simplify_with_locks(&ex_idx, &adapter, &lock, target_idx, edge_error, opts, None)
    };

    // ---- clean: drop degenerate triangles, group per material
    let mut per_mat: Vec<Vec<u32>> = vec![Vec::new(); nm];
    let mut material_mismatch = 0;
    for t in out_idx.chunks_exact(3) {
        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
            continue;
        }
        let p = |i: u32| Vec3::from(pos[i as usize]);
        if (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length_squared() == 0.0 {
            continue;
        }
        let m = ex_mat[t[0] as usize];
        if ex_mat[t[1] as usize] != m || ex_mat[t[2] as usize] != m {
            material_mismatch += 1;
        }
        per_mat[mslot(m)].extend_from_slice(t);
    }
    // material order: as the source sub-meshes list them (after merging)
    let mut order: Vec<usize> = Vec::new();
    for sm in &mesh.submeshes {
        let m = merged(sm.material);
        if !order.contains(&m) && mats.binary_search(&m).is_ok() {
            order.push(m);
        }
    }
    // vertex cache per sub-mesh, then fetch order (first use) over the whole mesh
    let mut new_of: Vec<u32> = vec![u32::MAX; ne];
    let mut vertex_ex: Vec<u32> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut submeshes: Vec<SubMesh> = Vec::new();
    for m in order {
        let tris = &per_mat[mslot(m)];
        if tris.is_empty() {
            continue;
        }
        let opt = meshopt::optimize_vertex_cache(tris, ne);
        let start = indices.len() as u32;
        for &i in &opt {
            if new_of[i as usize] == u32::MAX {
                new_of[i as usize] = vertex_ex.len() as u32;
                vertex_ex.push(i);
            }
            indices.push(new_of[i as usize]);
        }
        submeshes.push(SubMesh { material: m, start, count: indices.len() as u32 - start });
    }
    let vertex_map: Vec<u32> = vertex_ex.iter().map(|&e| ex_src[e as usize]).collect();
    let pick = |n: usize| n == nv;
    let mut out = Mesh {
        name: mesh.name.clone(),
        positions: vertex_map.iter().map(|&s| mesh.positions[s as usize]).collect(),
        normals: mesh.normals.as_ref().filter(|n| pick(n.len())).map(|n| vertex_map.iter().map(|&s| n[s as usize]).collect()),
        tangents: mesh.tangents.as_ref().filter(|t| pick(t.len())).map(|t| vertex_map.iter().map(|&s| t[s as usize]).collect()),
        uvs: mesh.uvs.iter().filter(|u| pick(u.len())).map(|u| vertex_map.iter().map(|&s| u[s as usize]).collect()).collect(),
        colors: mesh.colors.iter().filter(|c| pick(c.len())).map(|c| vertex_map.iter().map(|&s| c[s as usize]).collect()).collect(),
        indices,
        submeshes,
        source_id: mesh.source_id,
    };
    if params.recompute_normals && out.indices.len() != mesh.indices.len() {
        recompute_normals(&mut out);
    }
    let error = if out.indices.len() == mesh.indices.len() { 0.0 } else { metrics::hausdorff(&mesh.positions, &out) };
    let mut crack = metrics::crack_metric(mesh, &out);
    if params.shared_locks.len() == nv {
        let present: std::collections::HashSet<[u32; 3]> = out.positions.iter().map(|p| p.map(f32::to_bits)).collect();
        // only shared vertices that the source actually uses
        let mut used = vec![false; nv];
        for &i in &mesh.indices {
            used[i as usize] = true;
        }
        let shared: Vec<usize> = (0..nv).filter(|&v| params.shared_locks[v] && used[v]).collect();
        crack.shared_vertices = shared.len();
        let gone: Vec<usize> = shared.into_iter().filter(|&v| !present.contains(&mesh.positions[v].map(f32::to_bits))).collect();
        crack.shared_moved = gone.len();
        for v in gone {
            let p = Vec3::from(mesh.positions[v]);
            let d = out.positions.iter().map(|q| p.distance(Vec3::from(*q))).fold(f32::MAX, f32::min);
            if d != f32::MAX {
                crack.shared_max_gap = crack.shared_max_gap.max(d);
            }
        }
    }
    Ok(SimplifyOutput { mesh: out, vertex_map, error, crack, material_mismatch, locked_vertices })
}

/// Remap per-vertex values (IDs) through a [`SimplifyOutput::vertex_map`].
pub fn remap_ids(ids: &[u32], vertex_map: &[u32]) -> Vec<u32> {
    vertex_map.iter().map(|&s| ids[s as usize]).collect()
}

/// Angle below which a recomputed normal keeps the author's stored normal bit-exactly.
pub const NORMAL_KEEP_DEG: f32 = 3.0;

/// Recompute the normals of a decimated mesh. The surviving vertices still carry the
/// L0 normals, which no longer match the coarser faces (dark blotches on the bonnet at L1, black
/// triangles at L3/L4).
///
/// * **Smoothing groups are kept**: vertices are grouped by (position, stored normal). A hard
///   edge or a material seam in the source is a split vertex with a different stored normal, so it
///   stays a separate group and keeps its crease; UV-only splits share the stored normal and are
///   smoothed together.
/// * Each group's normal = angle-weighted sum of the face normals of the triangles that use the
///   group. Faces pointing against the stored normal (folds / flipped slivers from the collapse)
///   are left out, so they cannot pull the shading dark.
/// * Where the result is within [`NORMAL_KEEP_DEG`] of the stored normal the stored normal is kept
///   exactly (the author's shading survives on unchanged areas).
/// * Tangents are re-orthogonalised to the new normal (direction and handedness kept); UVs,
///   colours and IDs are untouched.
pub fn recompute_normals(m: &mut Mesh) {
    // shared with mesh editing: identical behaviour with the LOD options
    upfit_mesh::normals::recompute_grouped(m, None, upfit_mesh::normals::NormalOptions::LOD);
}
