//! Glue between mesh edits and the viewport: after an edit (or its undo / redo)
//! changes geometry, refresh the render scene (in place when the vertex counts are unchanged,
//! otherwise a re-flatten that keeps the selection level), drop cached topology, and collect the
//! feedback the Modify panel shows (stale generated LODs, touched collision meshes).

use std::time::Instant;

use glam::{Mat3, Vec3};
use upfit_scene::edit::SceneEdit;

use crate::app::State;

/// Feedback after mesh edits (owned by `State::mesh_fb`).
#[derive(Default)]
pub struct MeshFeedback {
    /// [COL] node names the last edit touched (cleared by the next non-collision edit)
    pub col_touched: Vec<String>,
    /// generated LODs whose L0 changed since generation: (count, names)
    pub stale: Option<(usize, Vec<String>)>,
    /// selection (and node count) kept across a render re-flatten
    pub stash: Option<Stash>,
    /// (what, ms) of render refreshes after edits
    pub sync_ms: Vec<(String, f64)>,
    /// UI-thread phases of the last after-edit refresh
    pub phases: String,
    /// UI-thread phases of the last apply_edit of a mesh edit
    pub apply_phases: String,
}

/// View state saved by `lod_panel::rebuild_render` (which resets it) so a mesh edit can keep it.
pub struct Stash {
    pub selection: crate::selection::Selection,
    pub nodes: usize,
    pub selected: Option<usize>,
    pub hidden: Vec<bool>,
    /// per node (render vertices, triangles) before the edit
    pub counts: Vec<(u32, u32)>,
}

/// Call after an edit (forward, undo or redo) has been applied to the document.
pub fn after_edit(st: &mut State, applied: &SceneEdit) {
    let meshes = crate::mesh_api::geometry_meshes(applied);
    if meshes.is_empty() {
        return;
    }
    let n0 = st.scene.as_ref().map(|s| s.nodes.len()).unwrap_or(0);
    let t0 = Instant::now();
    sync_render(st, &meshes);
    let t1 = Instant::now();
    let same = st.scene.as_ref().is_some_and(|s| s.nodes.len() == n0);
    if same {
        let users: Vec<usize> = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| (0..d.nodes.len()).filter(|&n| d.nodes[n].mesh.is_some_and(|m| meshes.contains(&m))).collect()).unwrap_or_default();
        crate::subsel::invalidate_nodes(st, &users);
    } else {
        crate::subsel::invalidate(st);
    }
    let t2 = Instant::now();
    feedback(st, &meshes);
    let t3 = Instant::now();
    st.selection_changed();
    let ms = |a: Instant, b: Instant| (b - a).as_secs_f64() * 1000.0;
    st.mesh_fb.phases = format!("sync {:.1} / topology restart {:.1} / feedback {:.1} / selection {:.1} ms", ms(t0, t1), ms(t1, t2), ms(t2, t3), ms(t3, Instant::now()));
}

/// Geometry-only re-flatten when the node list is unchanged but some node's vertex / triangle
/// count changed: nodes whose counts are unchanged keep their render vertices (paint preview,
/// effective light-ID alpha), changed ones are rebuilt from the document; then draws, the
/// vertex and the index buffer are replaced. Returns false (nothing done) when not applicable.
pub fn fast_reflatten(st: &mut State) -> bool {
    let t0 = Instant::now();
    let Some(s) = st.scene.as_ref() else { return false };
    let Some(doc) = s.doc.as_ref() else { return false };
    if s.nodes.len() != doc.nodes.len() {
        return false;
    }
    let count = |i: usize| doc.nodes[i].mesh.and_then(|m| doc.meshes.get(m)).map(|m| (m.positions.len() as u32, (m.indices.len() / 3) as u32));
    let mut changed = vec![false; s.nodes.len()];
    let mut any = false;
    for i in 0..s.nodes.len() {
        let r = s.nodes[i].mesh.as_ref().map(|m| (m.verts, m.tris));
        let d = count(i);
        if r.is_some() != d.is_some() || s.vbase[i].is_some() != d.is_some() {
            return false; // a node gained / lost its mesh: full rebuild
        }
        if r.map(|x| x.0) != d.map(|x| x.0) {
            changed[i] = true;
            any = true;
        }
    }
    if !any {
        return false;
    }
    let old_counts: Vec<(u32, u32)> = s.nodes.iter().map(|n| n.mesh.as_ref().map(|m| (m.verts, m.tris)).unwrap_or((0, 0))).collect();
    let stash = Stash { selection: st.selection.clone(), nodes: s.nodes.len(), selected: st.selected, hidden: st.hidden.clone(), counts: old_counts };
    let State { scene, renderer, hidden_faces, .. } = st;
    let s = scene.as_mut().unwrap();
    let doc = s.doc.take().unwrap();
    let order = crate::scene::dfs_order(&s.nodes, &s.roots);
    let mut verts = Vec::with_capacity(s.vertices.len());
    let mut vbase = vec![None; s.nodes.len()];
    for &ni in &order {
        let Some(mi) = doc.nodes[ni].mesh else { continue };
        let m = &doc.meshes[mi];
        let base = verts.len() as u32;
        match (changed[ni], s.vbase[ni]) {
            (false, Some(ob)) => {
                let n = m.positions.len();
                verts.extend_from_slice(&s.vertices[ob as usize..ob as usize + n]);
            }
            _ => {
                let world = s.nodes[ni].world;
                let nmat = Mat3::from_mat4(world).inverse().transpose();
                for (k, p) in m.positions.iter().enumerate() {
                    let nrm = m.normals.as_ref().and_then(|v| v.get(k)).map(|n| (nmat * Vec3::from(*n)).normalize_or(Vec3::Y)).unwrap_or(Vec3::Y);
                    verts.push(crate::scene::Vertex {
                        pos: world.transform_point3(Vec3::from(*p)).into(),
                        nrm: nrm.into(),
                        uv: m.uvs.first().and_then(|u| u.get(k)).copied().unwrap_or([0.0, 0.0]),
                        color: m.colors.first().and_then(|c| c.get(k)).copied().unwrap_or([255; 4]),
                        uv2: crate::scene::uv2_of(m, k),
                    });
                }
                if let Some(info) = s.nodes[ni].mesh.as_mut() {
                    let (lo, hi) = m.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
                    info.verts = m.positions.len() as u32;
                    info.tris = (m.indices.len() / 3) as u32;
                    info.submeshes = m.submeshes.len() as u32;
                    info.local_min = Vec3::from(lo);
                    info.local_max = Vec3::from(hi);
                }
                hidden_faces.remove(&ni);
            }
        }
        vbase[ni] = Some(base);
    }
    s.vertices = verts;
    s.vbase = vbase;
    s.flatten_draws(&doc, hidden_faces);
    s.doc = Some(doc);
    renderer.replace_vertices(s);
    renderer.replace_indices(s);
    renderer.rebuild_materials(s);
    st.layout_sig = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(crate::selection_ui::layout_signature).unwrap_or(0);
    st.mesh_fb.stash = Some(stash);
    st.draws_dirty = true;
    st.viewport_dirty = true;
    st.mesh_fb.sync_ms.push(("geometry re-flatten".into(), t0.elapsed().as_secs_f64() * 1000.0));
    true
}

/// Bring the render scene in line with the document for `meshes`.
pub fn sync_render(st: &mut State, meshes: &[usize]) {
    let t0 = Instant::now();
    let need_rebuild = {
        let Some(s) = st.scene.as_ref() else { return };
        let Some(doc) = s.doc.as_ref() else { return };
        s.nodes.len() != doc.nodes.len()
            || doc.nodes.iter().enumerate().any(|(i, n)| {
                let dv = n.mesh.and_then(|m| doc.meshes.get(m)).map(|m| m.positions.len()).unwrap_or(0);
                let rv = s.nodes[i].mesh.as_ref().map(|m| m.verts as usize).unwrap_or(0);
                dv != rv
            })
    };
    let n0 = st.scene.as_ref().map(|s| s.nodes.len()).unwrap_or(0);
    // the document's own re-flatten (after_doc_change) may already have run: it leaves a stash
    let rebuilt = need_rebuild || st.mesh_fb.stash.is_some();
    if need_rebuild {
        crate::lod_panel::rebuild_render(st);
        let what = "re-flatten (vertex / node count changed)";
        st.mesh_fb.sync_ms.push((what.into(), t0.elapsed().as_secs_f64() * 1000.0));
    } else {
        refresh_vertices(st, meshes);
        st.refresh_hidden_faces();
        st.mesh_fb.sync_ms.push(("in-place vertex refresh".into(), t0.elapsed().as_secs_f64() * 1000.0));
    }
    // keep the selection level; keep the selection itself when the node list is unchanged
    let stash = st.mesh_fb.stash.take().unwrap_or_else(|| Stash { selection: st.selection.clone(), nodes: n0, selected: st.selected, hidden: st.hidden.clone(), counts: vec![] });
    let old_counts = stash.counts.clone();
    let (keep, n_before) = (stash.selection, stash.nodes);
    let same_nodes = st.scene.as_ref().is_some_and(|s| s.nodes.len() == n_before);
    let mode = keep.mode;
    if same_nodes {
        // the edited object stays the active one (vertex / edge / element levels work on it)
        st.selected = stash.selected;
        if stash.hidden.len() == st.hidden.len() {
            st.hidden = stash.hidden;
        }
        st.draws_dirty = true;
        st.selection = keep;
        if rebuilt {
            // vertex / face ids of the edited meshes changed: their sub-selection is void (the
            // operation that made the edit re-selects its result itself)
            let users: Vec<(usize, u32, u32)> = st
                .scene
                .as_ref()
                .and_then(|s| s.doc.as_ref())
                .map(|d| (0..d.nodes.len()).filter_map(|n| d.nodes[n].mesh.filter(|m| meshes.contains(m)).map(|m| (n, d.meshes[m].positions.len() as u32, (d.meshes[m].indices.len() / 3) as u32))).collect())
                .unwrap_or_default();
            for (n, v, f) in users {
                let (ov, of) = old_counts.get(n).copied().unwrap_or((u32::MAX, u32::MAX));
                // face ids survive when the face count did (flip, normals); vertex ids only
                // when both counts did
                if of != f {
                    st.selection.faces.remove(&n);
                }
                if of != f || ov != v {
                    st.selection.verts.remove(&n);
                    st.selection.edges.remove(&n);
                }
            }
        }
    }
    st.selection.mode = mode;
    if let Some(doc) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) {
        st.selection.retain_valid(doc);
    }
    crate::vertex_paint::sync_colors(st, meshes, &[]);
}

/// Rewrite render positions / normals / UVs of every node that uses one of `meshes`.
fn refresh_vertices(st: &mut State, meshes: &[usize]) {
    let State { scene, renderer, .. } = st;
    let Some(s) = scene.as_mut() else { return };
    let Some(doc) = s.doc.as_ref() else { return };
    let mut ranges = Vec::new();
    for (ni, n) in doc.nodes.iter().enumerate() {
        let Some(mi) = n.mesh.filter(|m| meshes.contains(m)) else { continue };
        let Some(base) = s.vbase.get(ni).copied().flatten() else { continue };
        let m = &doc.meshes[mi];
        let base = base as usize;
        if base + m.positions.len() > s.vertices.len() {
            continue;
        }
        let world = s.nodes[ni].world;
        let nmat = Mat3::from_mat4(world).inverse().transpose();
        for (k, p) in m.positions.iter().enumerate() {
            let v = &mut s.vertices[base + k];
            v.pos = world.transform_point3(Vec3::from(*p)).into();
            if let Some(nr) = m.normals.as_ref().and_then(|x| x.get(k)) {
                v.nrm = (nmat * Vec3::from(*nr)).normalize_or_zero().into();
            }
            if let Some(uv) = m.uvs.first().and_then(|u| u.get(k)) {
                v.uv = *uv;
            }
            v.uv2 = crate::scene::uv2_of(m, k);
        }
        ranges.push((base, m.positions.len()));
    }
    for (b, n) in ranges {
        renderer.write_vertices(b, &s.vertices[b..b + n]);
    }
}

/// Stale-LOD + collision feedback for the meshes an edit touched.
pub fn feedback(st: &mut State, meshes: &[usize]) {
    let Some(doc) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let col: Vec<String> = doc.nodes.iter().filter(|n| n.mesh.is_some_and(|m| meshes.contains(&m)) && upfit_scene::edit_collision::is_col_node(n)).map(|n| n.name.clone()).collect();
    st.mesh_fb.col_touched = col;
    let stale = upfit_lod::stale_lods(doc);
    st.mesh_fb.stale = (!stale.is_empty()).then(|| (stale.len(), stale.iter().take(8).map(|s| format!("{} (L{})", s.name, s.level)).collect()));
}

/// One line for `dump`: render-refresh timings and feedback.
pub fn dump(st: &State) -> String {
    format!(
        "mesh feedback: stale {:?}; collision touched {:?}; last full re-flatten {:?} ms; apply {}; phases {}; refresh ms {:?}",
        st.mesh_fb.stale.as_ref().map(|s| s.0),
        st.mesh_fb.col_touched,
        st.lods.rebuild_ms.last().map(|x| (x * 10.0).round() / 10.0),
        st.mesh_fb.apply_phases,
        st.mesh_fb.phases,
        st.mesh_fb.sync_ms.iter().rev().take(3).map(|(w, ms)| format!("{w} {ms:.1}")).collect::<Vec<_>>()
    )
}
