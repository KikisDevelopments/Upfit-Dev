//! Rebuilding a mesh with provenance, and turning (old mesh, rebuilt mesh) into a compact
//! [`MeshEdit`] plus the node-property updates that keep per-vertex / per-face data in step.
//!
//! Every operation works on a [`Work`] copy: it may change attributes of existing vertices, add
//! vertices copied from existing ones, drop triangles, change triangle corners and add triangles
//! to a sub-mesh. [`Work::finish`] orders triangles by sub-mesh (kept triangles keep their order,
//! new ones go to the end of their sub-mesh), drops vertices nobody uses any more (new ones
//! always, old ones only when asked to), and records where each element came from. Untouched
//! vertices are copied whole, so every attribute (UV sets, colour sets, tangents) is preserved
//! bit-for-bit.
//!
//! Per-element node properties that must follow the geometry:
//! * `upfit.vertex_ids` (per render vertex: light id the exporter writes into colour alpha);
//! * `upfit.col_surfaces` (per triangle of a `[COL]` mesh: collision surface word).
//! Both are run-length lists ([`upfit_scene::edit_collision::encode_runs`]); kept elements keep
//! their value, copies take their source's value, new elements take the value of the element
//! they were built from (or 0).

use std::collections::BTreeSet;

use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_collision::{decode_runs, encode_runs, COL_SURFACE_PROP};
use upfit_scene::edit_mesh::{attrs_of, read_attr, Bytes, Ids, MeshEdit, MeshStep, Tris, VertexBlock};
use upfit_scene::{Mesh, Scene, SubMesh};

/// Per-render-vertex light-id property (same key the exporter reads).
pub const VERTEX_ID_PROP: &str = "upfit.vertex_ids";

/// Per-render-vertex split group (mesh editing): render vertices with the same position but a
/// different group are NOT the same logical vertex (pieces made separate by split / unweld,
/// duplicate, mirror copy). Absent = every vertex in group 0. Exporters ignore it.
pub const SPLIT_GROUP_PROP: &str = "upfit.mesh.split_groups";

/// Where an element of the rebuilt mesh comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Src {
    /// The same element as old element `i` (kept; order preserved).
    Kept(u32),
    /// A new element copied / derived from old element `i`.
    Copy(u32),
    /// A new element with no source.
    New,
}

impl Src {
    pub fn origin(self) -> Option<u32> {
        match self {
            Src::Kept(i) | Src::Copy(i) => Some(i),
            Src::New => None,
        }
    }
    pub fn is_kept(self) -> bool {
        matches!(self, Src::Kept(_))
    }
}

/// One triangle of a [`Work`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WFace {
    pub v: [u32; 3],
    /// Index into [`Work::subs`].
    pub sub: u32,
    pub src: Src,
    /// Collision surface word (only meaningful when the node has `upfit.col_surfaces`).
    pub surf: u32,
}

/// Per-node, per-element data stored in node properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Channels {
    /// `upfit.vertex_ids` (None = absent or not matching the vertex count).
    pub vertex_ids: Option<Vec<u32>>,
    /// `upfit.mesh.split_groups` (all zeros when absent).
    pub groups: Vec<u32>,
    pub had_groups: bool,
    /// `upfit.col_surfaces` (None = absent or not matching the triangle count).
    pub surfaces: Option<Vec<u32>>,
    /// Other per-render-vertex run lists that must follow the geometry (UV pins
    /// `upfit.uv.pins.<channel>`), key -> values (length = vertex count).
    pub vertex_extra: Vec<(String, Vec<u32>)>,
    /// Other per-triangle run lists that must follow the geometry (marked UV seams
    /// `upfit.uv.seams`), key -> values (length = triangle count).
    pub face_extra: Vec<(String, Vec<u32>)>,
}

/// True for node properties that are per-render-vertex run lists carried by [`Channels::vertex_extra`].
pub fn is_vertex_extra_prop(key: &str) -> bool {
    key.starts_with(crate::uv::PIN_PROP_PREFIX)
}

/// True for node properties that are per-triangle run lists carried by [`Channels::face_extra`].
pub fn is_face_extra_prop(key: &str) -> bool {
    key == crate::uv::SEAM_PROP
}

fn prop<'a>(scene: &'a Scene, node: usize, key: &str) -> Option<&'a str> {
    scene.nodes.get(node)?.props.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

impl Channels {
    /// Read the channels of `node` (whose mesh is `m`).
    pub fn of_node(scene: &Scene, node: usize, m: &Mesh) -> Channels {
        let nv = m.positions.len();
        let nf = m.indices.len() / 3;
        let runs = |k: &str, n: usize| prop(scene, node, k).and_then(decode_runs).filter(|v| v.len() == n);
        let g = runs(SPLIT_GROUP_PROP, nv);
        let mut vertex_extra = Vec::new();
        let mut face_extra = Vec::new();
        if let Some(n) = scene.nodes.get(node) {
            for (k, v) in &n.props {
                if is_vertex_extra_prop(k) {
                    if let Some(vals) = decode_runs(v).filter(|x| x.len() == nv) {
                        vertex_extra.push((k.clone(), vals));
                    }
                } else if is_face_extra_prop(k) {
                    if let Some(vals) = decode_runs(v).filter(|x| x.len() == nf) {
                        face_extra.push((k.clone(), vals));
                    }
                }
            }
        }
        Channels { vertex_ids: runs(VERTEX_ID_PROP, nv), had_groups: g.is_some(), groups: g.unwrap_or_else(|| vec![0; nv]), surfaces: runs(COL_SURFACE_PROP, nf), vertex_extra, face_extra }
    }
}

/// Split groups of `node` (zeros when absent), for [`crate::Topology::with_groups`].
pub fn node_groups(scene: &Scene, node: usize, m: &Mesh) -> Vec<u32> {
    Channels::of_node(scene, node, m).groups
}

/// Editable copy of a mesh with provenance and channels (see module docs).
#[derive(Debug, Clone)]
pub struct Work {
    /// Vertex streams (indices / sub-meshes are rebuilt by [`Work::finish`]).
    pub m: Mesh,
    pub vsrc: Vec<Src>,
    pub faces: Vec<WFace>,
    /// Material of each sub-mesh slot (old sub-meshes first, in table order).
    pub subs: Vec<usize>,
    /// Per-vertex light ids (when the node has them).
    pub vids: Option<Vec<u32>>,
    /// Per-vertex split group.
    pub groups: Vec<u32>,
    had_groups: bool,
    has_surfaces: bool,
    /// Per-vertex extra run lists ([`Channels::vertex_extra`]), kept in step with the vertices.
    pub vextra: Vec<(String, Vec<u32>)>,
    /// Per-triangle extra run lists of the OLD faces ([`Channels::face_extra`]); remapped
    /// through face provenance in [`Work::finish`].
    fextra: Vec<(String, Vec<u32>)>,
    n_old: usize,
    used_before: Vec<bool>,
}

/// Result of [`Work::finish`].
#[derive(Debug, Clone)]
pub struct Rebuilt {
    pub mesh: Mesh,
    pub vsrc: Vec<Src>,
    pub fsrc: Vec<Src>,
    /// Final channel values.
    pub channels: Channels,
}

impl Rebuilt {
    /// Same numbering, new vertex data (transforms).
    pub fn in_place(mesh: Mesh, channels: Channels) -> Rebuilt {
        Rebuilt { vsrc: (0..mesh.positions.len() as u32).map(Src::Kept).collect(), fsrc: (0..(mesh.indices.len() / 3) as u32).map(Src::Kept).collect(), mesh, channels }
    }
    /// Final ids of the elements that did not exist before (copies / new), e.g. to select them.
    pub fn new_faces(&self) -> BTreeSet<u32> {
        self.fsrc.iter().enumerate().filter(|(_, s)| !s.is_kept()).map(|(i, _)| i as u32).collect()
    }
    /// Final ids of the kept old faces in `old`.
    pub fn kept_faces(&self, old: &BTreeSet<u32>) -> BTreeSet<u32> {
        self.fsrc.iter().enumerate().filter(|(_, s)| matches!(s, Src::Kept(o) if old.contains(o))).map(|(i, _)| i as u32).collect()
    }
}

impl Work {
    /// Work copy of `m` with the channels `ch` (use [`Channels::of_node`]).
    pub fn new(m: &Mesh, ch: Channels) -> Work {
        let mut used = vec![false; m.positions.len()];
        for &i in &m.indices {
            if let Some(u) = used.get_mut(i as usize) {
                *u = true;
            }
        }
        let mut faces = Vec::with_capacity(m.indices.len() / 3);
        for (k, s) in m.submeshes.iter().enumerate() {
            for f in (s.start / 3)..((s.start + s.count) / 3) {
                let i = f as usize * 3;
                let surf = ch.surfaces.as_ref().map_or(0, |v| v[f as usize]);
                faces.push(WFace { v: [m.indices[i], m.indices[i + 1], m.indices[i + 2]], sub: k as u32, src: Src::Kept(f), surf });
            }
        }
        let mut shell = m.clone();
        shell.indices = Vec::new();
        Work {
            m: shell,
            vsrc: (0..m.positions.len() as u32).map(Src::Kept).collect(),
            faces,
            subs: m.submeshes.iter().map(|s| s.material).collect(),
            vids: ch.vertex_ids,
            groups: ch.groups,
            had_groups: ch.had_groups,
            has_surfaces: ch.surfaces.is_some(),
            vextra: ch.vertex_extra,
            fextra: ch.face_extra,
            n_old: m.positions.len(),
            used_before: used,
        }
    }

    pub fn vertex_count(&self) -> usize {
        self.m.positions.len()
    }

    /// True when the node carries per-face collision surfaces.
    pub fn has_surfaces(&self) -> bool {
        self.has_surfaces
    }

    /// A split-group id not used yet.
    pub fn fresh_group(&self) -> u32 {
        self.groups.iter().copied().max().map_or(1, |g| g + 1)
    }

    /// Append a copy of vertex `v` (all attributes and channels); returns its index.
    pub fn copy_vertex(&mut self, v: u32) -> u32 {
        let v = v as usize;
        let m = &mut self.m;
        m.positions.push(m.positions[v]);
        if let Some(n) = m.normals.as_mut() {
            n.push(n[v]);
        }
        if let Some(t) = m.tangents.as_mut() {
            t.push(t[v]);
        }
        for u in m.uvs.iter_mut() {
            u.push(u[v]);
        }
        for c in m.colors.iter_mut() {
            c.push(c[v]);
        }
        if let Some(ids) = self.vids.as_mut() {
            ids.push(ids[v]);
        }
        self.groups.push(self.groups[v]);
        for (_, vals) in self.vextra.iter_mut() {
            vals.push(vals[v]);
        }
        let src = self.vsrc[v].origin().map_or(Src::New, Src::Copy);
        self.vsrc.push(src);
        (m.positions.len() - 1) as u32
    }

    /// Sub-mesh slot for `material` (an existing slot when one uses it, else a new one).
    pub fn sub_for(&mut self, material: usize) -> u32 {
        match self.subs.iter().position(|&x| x == material) {
            Some(k) => k as u32,
            None => {
                self.subs.push(material);
                (self.subs.len() - 1) as u32
            }
        }
    }

    /// Render vertex -> faces using it (current state).
    pub fn vertex_faces(&self) -> Vec<Vec<u32>> {
        let mut out = vec![Vec::new(); self.vertex_count()];
        for (i, f) in self.faces.iter().enumerate() {
            for &v in &f.v {
                if out[v as usize].last() != Some(&(i as u32)) {
                    out[v as usize].push(i as u32);
                }
            }
        }
        out
    }

    /// Give the faces `inside` (indices into `self.faces`) their own copies of every render
    /// vertex they share with faces outside the set. Returns old -> copy for the copied vertices.
    pub fn separate(&mut self, inside: &BTreeSet<u32>) -> std::collections::BTreeMap<u32, u32> {
        let vf = self.vertex_faces();
        let mut copies = std::collections::BTreeMap::new();
        for (v, fs) in vf.iter().enumerate() {
            let ins = fs.iter().any(|f| inside.contains(f));
            let outs = fs.iter().any(|f| !inside.contains(f));
            if ins && outs {
                let c = self.copy_vertex(v as u32);
                copies.insert(v as u32, c);
            }
        }
        for &f in inside {
            let face = &mut self.faces[f as usize];
            for x in face.v.iter_mut() {
                if let Some(&c) = copies.get(x) {
                    *x = c;
                }
            }
        }
        copies
    }

    /// Finish: order triangles by sub-mesh slot, drop unused vertices (`cleanup`: also old ones
    /// that this operation left unused; old vertices that were already unused stay), rebuild
    /// indices and sub-meshes. Sub-meshes that the operation emptied are dropped.
    pub fn finish(self, cleanup: bool) -> Rebuilt {
        let Work { mut m, vsrc, mut faces, subs, vids, groups, had_groups, has_surfaces, vextra, fextra, n_old, used_before } = self;
        faces.sort_by_key(|f| f.sub); // stable: kept faces keep their order
        let nv = m.positions.len();
        let mut used = vec![false; nv];
        for f in &faces {
            for &v in &f.v {
                used[v as usize] = true;
            }
        }
        let keep: Vec<bool> = (0..nv).map(|v| if v >= n_old { used[v] } else { used[v] || !(cleanup && used_before[v]) }).collect();
        let mut remap = vec![u32::MAX; nv];
        let mut order = Vec::with_capacity(nv);
        for v in 0..nv {
            if keep[v] {
                remap[v] = order.len() as u32;
                order.push(v as u32);
            }
        }
        let identity = order.len() == nv;
        if !identity {
            let b = VertexBlock::gather(&m, &order);
            m.positions = b.positions;
            m.normals = b.normals;
            m.tangents = b.tangents;
            m.uvs = b.uvs;
            m.colors = b.colors;
        }
        let pick = |v: &Vec<u32>| order.iter().map(|&i| v[i as usize]).collect::<Vec<u32>>();
        let vsrc: Vec<Src> = order.iter().map(|&v| vsrc[v as usize]).collect();
        let groups = pick(&groups);
        let vids = vids.as_ref().map(pick);
        let vertex_extra: Vec<(String, Vec<u32>)> = vextra.iter().map(|(k, v)| (k.clone(), pick(v))).collect();
        let mut indices = Vec::with_capacity(faces.len() * 3);
        let mut submeshes = Vec::new();
        let mut fsrc = Vec::with_capacity(faces.len());
        let mut surfs = Vec::with_capacity(faces.len());
        let mut i = 0usize;
        for (k, &mat) in subs.iter().enumerate() {
            let start = indices.len() as u32;
            while i < faces.len() && faces[i].sub as usize == k {
                indices.extend(faces[i].v.map(|v| remap[v as usize]));
                fsrc.push(faces[i].src);
                surfs.push(faces[i].surf);
                i += 1;
            }
            let count = indices.len() as u32 - start;
            if count > 0 {
                submeshes.push(SubMesh { material: mat, start, count });
            }
        }
        m.indices = indices;
        m.submeshes = submeshes;
        let face_extra: Vec<(String, Vec<u32>)> = fextra.iter().map(|(k, v)| (k.clone(), remap_values(v, &fsrc))).collect();
        let channels = Channels { vertex_ids: vids, groups, had_groups, surfaces: has_surfaces.then_some(surfs), vertex_extra, face_extra };
        Rebuilt { mesh: m, vsrc, fsrc, channels }
    }
}

/// Map an id list through a provenance list (kept / copied elements take their source's value,
/// new ones 0). None when the list length does not match the old element count.
pub fn remap_values(old: &[u32], src: &[Src]) -> Vec<u32> {
    src.iter().map(|s| s.origin().and_then(|o| old.get(o as usize).copied()).unwrap_or(0)).collect()
}

/// The compact [`MeshEdit`] turning `old` into `new.mesh` (see `upfit_scene::edit_mesh`).
/// Requires `new.vsrc` / `new.fsrc` kept entries to be ascending (guaranteed by [`Work`]).
pub fn diff_edit(label: &str, mesh: usize, old: &Mesh, new: &Rebuilt) -> MeshEdit {
    let n_old = old.positions.len();
    let nm = &new.mesh;
    let mut steps = Vec::new();
    // final vertex -> intermediate (all old + all new) numbering
    let kept_v: Vec<(usize, u32)> = new.vsrc.iter().enumerate().filter_map(|(i, s)| if let Src::Kept(o) = s { Some((i, *o)) } else { None }).collect();
    let new_v: Vec<usize> = new.vsrc.iter().enumerate().filter(|(_, s)| !matches!(s, Src::Kept(_))).map(|(i, _)| i).collect();
    let mut to_u = vec![0u32; nm.positions.len()];
    for &(i, o) in &kept_v {
        to_u[i] = o;
    }
    for (j, &i) in new_v.iter().enumerate() {
        to_u[i] = (n_old + j) as u32;
    }
    // 1. append new vertices
    if !new_v.is_empty() {
        let ids: Vec<u32> = new_v.iter().map(|&i| i as u32).collect();
        steps.push(MeshStep::Vertices { removed: vec![], inserted: vec![(n_old as u32, VertexBlock::gather(nm, &ids))] });
    }
    // 2. faces in the intermediate numbering
    let old_tris: Vec<[u32; 3]> = old.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let new_tris: Vec<[u32; 3]> = nm.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]].map(|v| to_u[v as usize])).collect();
    let mut kept_f = vec![false; old_tris.len()];
    let mut set_ids = Vec::new();
    let mut set_from = Vec::new();
    let mut set_to = Vec::new();
    let mut inserted: Vec<(u32, Tris)> = Vec::new();
    for (i, s) in new.fsrc.iter().enumerate() {
        match s {
            Src::Kept(o) => {
                kept_f[*o as usize] = true;
                if old_tris[*o as usize] != new_tris[i] {
                    set_ids.push(i as u32);
                    set_from.push(old_tris[*o as usize]);
                    set_to.push(new_tris[i]);
                }
            }
            _ => match inserted.last_mut() {
                Some((at, t)) if *at as usize + t.0.len() == i => t.0.push(new_tris[i]),
                _ => inserted.push((i as u32, Tris(vec![new_tris[i]]))),
            },
        }
    }
    let mut removed: Vec<(u32, Tris)> = Vec::new();
    for (o, t) in old_tris.iter().enumerate() {
        if kept_f[o] {
            continue;
        }
        match removed.last_mut() {
            Some((at, r)) if *at as usize + r.0.len() == o => r.0.push(*t),
            _ => removed.push((o as u32, Tris(vec![*t]))),
        }
    }
    if !removed.is_empty() || !inserted.is_empty() {
        steps.push(MeshStep::Faces { removed, inserted });
    }
    if !set_ids.is_empty() {
        steps.push(MeshStep::SetFaces { faces: Ids(set_ids), from: Tris(set_from), to: Tris(set_to) });
    }
    // 3. drop removed old vertices
    let mut kept_o = vec![false; n_old];
    for &(_, o) in &kept_v {
        kept_o[o as usize] = true;
    }
    let mut vrem: Vec<(u32, VertexBlock)> = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    for o in 0..=n_old {
        let gone = o < n_old && !kept_o[o];
        match (&mut run, gone) {
            (Some((_, e)), true) => *e = o + 1,
            (None, true) => run = Some((o, o + 1)),
            (Some((s, e)), false) => {
                vrem.push((*s as u32, VertexBlock::from_mesh(old, *s..*e)));
                run = None;
            }
            (None, false) => {}
        }
    }
    if !vrem.is_empty() {
        steps.push(MeshStep::Vertices { removed: vrem, inserted: vec![] });
    }
    // 4. attribute changes of kept vertices (final numbering)
    for attr in attrs_of(old) {
        let mut ids = Vec::new();
        let mut from = Vec::new();
        let mut to = Vec::new();
        let st = attr.stride();
        let (Some(ob), Some(nb)) = (read_attr(old, attr, &kept_v.iter().map(|k| k.1).collect::<Vec<_>>()), read_attr(nm, attr, &kept_v.iter().map(|k| k.0 as u32).collect::<Vec<_>>())) else { continue };
        for (k, &(i, _)) in kept_v.iter().enumerate() {
            let (a, b) = (&ob[k * st..(k + 1) * st], &nb[k * st..(k + 1) * st]);
            if a != b {
                ids.push(i as u32);
                from.extend_from_slice(a);
                to.extend_from_slice(b);
            }
        }
        if !ids.is_empty() {
            steps.push(MeshStep::SetAttr { attr, verts: Ids(ids), from: Bytes(from), to: Bytes(to) });
        }
    }
    // 5. sub-mesh table
    if old.submeshes != nm.submeshes {
        steps.push(MeshStep::Submeshes { from: old.submeshes.clone(), to: nm.submeshes.clone() });
    }
    MeshEdit { label: label.to_string(), mesh, steps }
}

/// Node-property edits that store the rebuilt channels of `node` (`upfit.vertex_ids`,
/// `upfit.col_surfaces`, `upfit.mesh.split_groups`); unchanged ones produce nothing.
pub fn channel_edits(scene: &Scene, node: usize, new: &Rebuilt) -> Vec<SceneEdit> {
    let mut out = Vec::new();
    let ch = &new.channels;
    let groups = if ch.had_groups || ch.groups.iter().any(|&g| g != 0) { Some(&ch.groups) } else { None };
    for (key, vals) in [(VERTEX_ID_PROP, ch.vertex_ids.as_ref()), (COL_SURFACE_PROP, ch.surfaces.as_ref()), (SPLIT_GROUP_PROP, groups)] {
        let from = prop(scene, node, key).map(str::to_string);
        let to = match vals {
            Some(v) if key == SPLIT_GROUP_PROP && v.iter().all(|&g| g == 0) => None,
            Some(v) => Some(encode_runs(v)),
            None => continue,
        };
        if from != to {
            out.push(SceneEdit::SetNodeProp { node, key: key.to_string(), from, to });
        }
    }
    // extra run lists: written back when present; an all-zero list is written as zeros when the
    // property exists (removing it would re-add it at the end of the list on undo) and left out
    // when it does not
    for (key, vals) in ch.vertex_extra.iter().chain(ch.face_extra.iter()) {
        let from = prop(scene, node, key).map(str::to_string);
        let to = if vals.iter().all(|&x| x == 0) && from.is_none() { None } else { Some(encode_runs(vals)) };
        if from != to {
            out.push(SceneEdit::SetNodeProp { node, key: key.clone(), from, to });
        }
    }
    out
}

/// Mesh edit + property edits as ONE scene edit (None when nothing changes).
pub fn scene_edit(scene: &Scene, node: usize, mesh: usize, label: &str, new: &Rebuilt) -> Option<SceneEdit> {
    let old = &scene.meshes[mesh];
    let me = diff_edit(label, mesh, old, new);
    let props = channel_edits(scene, node, new);
    if me.is_empty() && props.is_empty() {
        return None;
    }
    let mut edits = Vec::new();
    if !me.is_empty() {
        edits.push(SceneEdit::Mesh(Box::new(me)));
    }
    edits.extend(props);
    Some(if edits.len() == 1 { edits.pop().unwrap() } else { SceneEdit::Batch { label: label.to_string(), edits } })
}

/// Set of old vertices referenced by `faces` (render ids).
pub fn render_verts_of_faces(m: &Mesh, faces: &BTreeSet<u32>) -> BTreeSet<u32> {
    faces.iter().flat_map(|&f| m.indices[f as usize * 3..f as usize * 3 + 3].iter().copied()).collect()
}
