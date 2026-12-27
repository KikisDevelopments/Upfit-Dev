//! Selection tools on the app state: overlay build, rectangle select, select ops
//! (all/none/invert/grow/shrink/connected/by material), viewport-only hide/unhide/isolate,
//! per-polygon material assign, general material delete, CLI automation.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui;
use glam::{Vec3, Vec4Swizzles};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_faces::{changes_faces, set_face_material};

use crate::app::State;
use crate::selection::{self as sel, Combine, FaceMap, RectRule, SelectMode};

/// Selection commands (menu, toolbar, shortcuts, CLI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelOp {
    All,
    None,
    Invert,
    Grow,
    Shrink,
    Connected,
    HideSelected,
    UnhideAll,
    IsolateSelected,
}

impl SelOp {
    pub fn parse(s: &str) -> Option<SelOp> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "all" => SelOp::All,
            "none" => SelOp::None,
            "invert" => SelOp::Invert,
            "grow" => SelOp::Grow,
            "shrink" => SelOp::Shrink,
            "connected" => SelOp::Connected,
            "hide" => SelOp::HideSelected,
            "unhide" => SelOp::UnhideAll,
            "isolate" => SelOp::IsolateSelected,
            _ => return None,
        })
    }
}

/// A structural signature of the document's sub-mesh layouts (detects face-layout changes from
/// undo/redo without inspecting the edit).
pub fn layout_signature(doc: &upfit_scene::Scene) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for m in &doc.meshes {
        m.indices.len().hash(&mut h);
        for s in &m.submeshes {
            (s.material, s.start, s.count).hash(&mut h);
        }
    }
    h.finish()
}

impl State {
    fn doc(&self) -> Option<&upfit_scene::Scene> {
        self.scene.as_ref().and_then(|s| s.doc.as_ref())
    }

    /// Visible nodes that carry a mesh in the render scene (and are not Disabled:
    /// rectangle / lasso / select-all never take a disabled node).
    pub fn visible_mesh_nodes(&self) -> Vec<usize> {
        let Some(s) = &self.scene else { return vec![] };
        (0..s.nodes.len()).filter(|&n| self.vis.get(n).copied().unwrap_or(false) && !crate::disable::is_disabled(self, n) && s.vbase.get(n).copied().flatten().is_some() && !s.nodes[n].draws.is_empty()).collect()
    }

    /// Selected-face overlay (polygon mode): fill triangles + edges in flattened vertex indices.
    pub fn rebuild_selection_overlay(&mut self) {
        let (mut fill, mut edges) = (Vec::new(), Vec::new());
        if self.selection.mode.uses_faces() {
            if let Some(s) = &self.scene {
                if let Some(doc) = &s.doc {
                    for (&n, fs) in &self.selection.faces {
                        if !self.vis.get(n).copied().unwrap_or(false) {
                            continue;
                        }
                        let (Some(base), Some(m)) = (s.vbase.get(n).copied().flatten(), sel::node_mesh(doc, n)) else { continue };
                        let hid = self.hidden_faces.get(&n);
                        for &f in fs {
                            if hid.is_some_and(|h| h.contains(&f)) || (f as usize + 1) * 3 > m.indices.len() {
                                continue;
                            }
                            let t = &m.indices[f as usize * 3..f as usize * 3 + 3];
                            let [a, b, c] = [base + t[0], base + t[1], base + t[2]];
                            fill.extend([a, b, c]);
                            edges.extend([a, b, b, c, c, a]);
                        }
                    }
                }
            }
        }
        crate::subsel::overlay_edges(self, &mut edges);
        crate::lod_panel::wire_edges(self, &mut edges);
        self.renderer.set_selection_overlay(&fill, &edges);
        self.viewport_dirty = true;
    }

    /// Rectangle select (`r` in screen points inside the viewport rect).
    pub fn rect_select(&mut self, r: egui::Rect, how: Combine) {
        self.region_select(&crate::lasso::Region::Rect(r), how)
    }

    /// Rectangle / circle / lasso select at every level (faces and objects by the
    /// rectangle rule: face centre or any corner inside the region).
    pub fn region_select(&mut self, reg: &crate::lasso::Region, how: Combine) {
        if matches!(self.selection.mode, SelectMode::Vertex | SelectMode::Edge | SelectMode::Element) {
            return crate::subsel::region(self, reg, how);
        }
        let through = self.sub.through || self.selection.mode == SelectMode::Object;
        let eye = self.cam.eye();
        let vr = self.viewport_rect;
        let Some(s) = &self.scene else { return };
        let Some(doc) = &s.doc else { return };
        let aspect = vr.width() / vr.height().max(1.0);
        let vp = self.cam.proj(aspect) * self.cam.view();
        let to_screen = |p: [f32; 3]| -> Option<egui::Pos2> {
            let c = vp * Vec3::from(p).extend(1.0);
            if c.w <= 1e-6 {
                return None;
            }
            let n = c.xyz() / c.w;
            Some(egui::pos2(vr.left() + (n.x * 0.5 + 0.5) * vr.width(), vr.top() + (0.5 - n.y * 0.5) * vr.height()))
        };
        let rule = self.rect_rule;
        let mut map = FaceMap::new();
        for n in self.visible_mesh_nodes() {
            let (Some(base), Some(m)) = (s.vbase[n], sel::node_mesh(doc, n)) else { continue };
            let hid = self.hidden_faces.get(&n);
            let mut fs = BTreeSet::new();
            for (f, t) in m.indices.chunks_exact(3).enumerate() {
                let f = f as u32;
                if hid.is_some_and(|h| h.contains(&f)) {
                    continue;
                }
                let pts: Vec<Option<egui::Pos2>> = t.iter().map(|&i| to_screen(s.vertices[(base + i) as usize].pos)).collect();
                let inside = match rule {
                    RectRule::AnyVertex => pts.iter().flatten().any(|p| reg.contains(*p)),
                    RectRule::Centroid => {
                        let c = t.iter().fold(Vec3::ZERO, |a, &i| a + Vec3::from(s.vertices[(base + i) as usize].pos)) / 3.0;
                        to_screen(c.into()).is_some_and(|p| reg.contains(p))
                    }
                };
                if inside && !through {
                    // select-through off ignores faces turned away from the camera
                    let vs: Vec<&crate::scene::Vertex> = t.iter().map(|&i| &s.vertices[(base + i) as usize]).collect();
                    let c = vs.iter().fold(Vec3::ZERO, |a, v| a + Vec3::from(v.pos)) / 3.0;
                    let nrm = vs.iter().fold(Vec3::ZERO, |a, v| a + Vec3::from(v.nrm));
                    let to_eye = if self.cam.ortho { -self.cam.forward() } else { eye - c };
                    if nrm != Vec3::ZERO && nrm.dot(to_eye) <= 0.0 {
                        continue;
                    }
                }
                if inside {
                    fs.insert(f);
                }
            }
            if !fs.is_empty() {
                map.insert(n, fs);
            }
        }
        match self.selection.mode {
            SelectMode::Polygon | SelectMode::Vertex | SelectMode::Edge | SelectMode::Element => {
                let n = map.values().map(BTreeSet::len).sum::<usize>();
                self.selection.combine_faces(map, how);
                self.status = format!("{}: {n} faces · {}", reg.label(), self.selection.summary());
            }
            SelectMode::Object => {
                let nodes: Vec<usize> = map.keys().copied().collect();
                if how == Combine::Replace && nodes.is_empty() {
                    self.selection.nodes.clear();
                }
                self.selection.combine_nodes(nodes, how);
                let p = self.selection.primary_node();
                self.select(p, true);
                self.status = format!("{}: {}", reg.label(), self.selection.summary());
            }
        }
        self.selection_changed();
    }

    /// Faces that use material `m` on the visible meshes (Materials panel "Select faces").
    pub fn select_faces_by_material(&mut self, mats: &[usize], how: Combine) {
        let nodes = self.visible_mesh_nodes();
        let Some(doc) = self.doc() else { return };
        let mut map = FaceMap::new();
        for &m in mats {
            for (n, fs) in sel::select_by_material(doc, nodes.iter().copied(), m) {
                map.entry(n).or_default().extend(fs);
            }
        }
        // hidden faces are not selectable
        for (n, fs) in map.iter_mut() {
            if let Some(h) = self.hidden_faces.get(n) {
                fs.retain(|f| !h.contains(f));
            }
        }
        map.retain(|_, s| !s.is_empty());
        self.selection.mode = SelectMode::Polygon;
        self.selection.combine_faces(map, how);
        self.status = format!("Select by material: {}", self.selection.summary());
        self.selection_changed();
    }

    pub fn sel_op(&mut self, op: SelOp) {
        let nodes = self.visible_mesh_nodes();
        let polygon = self.selection.mode.uses_faces();
        if matches!(self.selection.mode, SelectMode::Vertex | SelectMode::Edge) && !matches!(op, SelOp::HideSelected | SelOp::UnhideAll | SelOp::IsolateSelected) {
            return self.sub_sel_op(op, nodes);
        }
        match op {
            SelOp::HideSelected => return self.hide_selected(),
            SelOp::UnhideAll => return self.unhide_all(),
            SelOp::IsolateSelected => return self.isolate_selected(),
            _ => {}
        }
        if !polygon {
            match op {
                SelOp::All => self.selection.combine_nodes(nodes, Combine::Replace),
                SelOp::None => self.selection.nodes.clear(),
                SelOp::Invert => {
                    let cur: BTreeSet<usize> = self.selection.nodes.iter().copied().collect();
                    self.selection.nodes = nodes.into_iter().filter(|n| !cur.contains(n)).collect();
                }
                _ => {
                    self.status = format!("{op:?} works on faces: switch to Polygon mode");
                    return;
                }
            }
            let p = self.selection.primary_node();
            self.select(p, false);
        } else {
            let Some(doc) = self.doc() else { return };
            let cur = self.selection.faces.clone();
            let next = match op {
                SelOp::All => sel::select_all(doc, nodes),
                SelOp::None => FaceMap::new(),
                SelOp::Invert => sel::invert(doc, &cur, nodes),
                SelOp::Grow => sel::grow(doc, &cur),
                SelOp::Shrink => sel::shrink(doc, &cur),
                SelOp::Connected => sel::connected(doc, &cur),
                _ => cur,
            };
            self.selection.faces = next;
            let hidden = self.hidden_faces.clone();
            for (n, fs) in self.selection.faces.iter_mut() {
                if let Some(h) = hidden.get(n) {
                    fs.retain(|f| !h.contains(f));
                }
            }
            self.selection.faces.retain(|_, s| !s.is_empty());
        }
        self.status = format!("{op:?}: {}", self.selection.summary());
        self.selection_changed();
    }

    /// Vertex / edge levels: All / None / Invert / Grow / Connected.
    fn sub_sel_op(&mut self, op: SelOp, nodes: Vec<usize>) {
        let vertex = self.selection.mode == SelectMode::Vertex;
        let mut vmap = sel::VertMap::new();
        let mut emap = sel::EdgeMap::new();
        for n in nodes {
            let Some(t) = crate::subsel::topo(self, n) else { continue };
            let cur_v = self.selection.verts.get(&n).cloned().unwrap_or_default();
            let cur_e = self.selection.edges.get(&n).cloned().unwrap_or_default();
            let all_v = || (0..t.logical.len() as u32).collect::<BTreeSet<u32>>();
            let all_e = || t.edge_raw.iter().flatten().copied().collect::<BTreeSet<(u32, u32)>>();
            if vertex {
                let next: BTreeSet<u32> = match op {
                    SelOp::All => all_v(),
                    SelOp::None => BTreeSet::new(),
                    SelOp::Invert => all_v().difference(&cur_v).copied().collect(),
                    SelOp::Grow | SelOp::Connected => {
                        let mut out = cur_v.clone();
                        let mut front: Vec<u32> = cur_v.iter().map(|&v| t.logical[v as usize]).collect::<BTreeSet<u32>>().into_iter().collect();
                        let mut seen: BTreeSet<u32> = front.iter().copied().collect();
                        loop {
                            let mut next_front = Vec::new();
                            for &(a, b) in &t.edges {
                                for (x, y) in [(a, b), (b, a)] {
                                    if front.binary_search(&x).is_ok() && seen.insert(y) {
                                        next_front.push(y);
                                    }
                                }
                            }
                            for &l in &next_front {
                                out.extend(t.members[l as usize].iter().copied());
                            }
                            next_front.sort_unstable();
                            if op == SelOp::Grow || next_front.is_empty() {
                                break;
                            }
                            front = next_front;
                        }
                        out
                    }
                    _ => cur_v,
                };
                if !next.is_empty() {
                    vmap.insert(n, next);
                }
            } else {
                let next: BTreeSet<(u32, u32)> = match op {
                    SelOp::All => all_e(),
                    SelOp::None => BTreeSet::new(),
                    SelOp::Invert => all_e().difference(&cur_e).copied().collect(),
                    _ => cur_e,
                };
                if !next.is_empty() {
                    emap.insert(n, next);
                }
            }
        }
        if vertex {
            self.selection.verts = vmap;
        } else {
            if matches!(op, SelOp::Grow | SelOp::Shrink | SelOp::Connected) {
                self.status = format!("{op:?} works on vertices and faces");
                return;
            }
            self.selection.edges = emap;
        }
        self.selection_changed();
        self.status = format!("{op:?}: {}", crate::subsel::status_text(self));
    }

    /// Hide the selection (viewport only, this session): faces in polygon mode, nodes otherwise.
    pub fn hide_selected(&mut self) {
        match self.selection.mode {
            SelectMode::Vertex | SelectMode::Edge => {
                self.status = "Hide works on faces or objects: switch to Polygon or Object".into();
            }
            SelectMode::Polygon | SelectMode::Element => {
                let faces = std::mem::take(&mut self.selection.faces);
                let n = faces.values().map(BTreeSet::len).sum::<usize>();
                for (node, fs) in faces {
                    self.hidden_faces.entry(node).or_default().extend(fs);
                }
                self.refresh_hidden_faces();
                self.status = format!("Hid {n} faces (viewport only · Alt+H unhides)");
            }
            SelectMode::Object => {
                let nodes: Vec<usize> = self.selection.nodes.clone();
                for n in &nodes {
                    if let Some(h) = self.hidden.get_mut(*n) {
                        *h = true;
                    }
                }
                self.selection.nodes.clear();
                self.select(None, false);
                self.status = format!("Hid {} nodes (viewport only · Alt+H unhides)", nodes.len());
            }
        }
        self.draws_dirty = true;
    }

    pub fn unhide_all(&mut self) {
        self.hidden.iter_mut().for_each(|h| *h = false);
        let had_faces = !self.hidden_faces.is_empty();
        self.hidden_faces.clear();
        if had_faces {
            self.refresh_hidden_faces();
        }
        self.status = "Unhide all".into();
        self.draws_dirty = true;
    }

    /// Hide everything except the selection (viewport only).
    pub fn isolate_selected(&mut self) {
        let nodes = self.visible_mesh_nodes();
        match self.selection.mode {
            SelectMode::Vertex | SelectMode::Edge => {
                self.status = "Isolate works on faces or objects: switch to Polygon or Object".into();
                return;
            }
            SelectMode::Polygon | SelectMode::Element => {
                if self.selection.faces.is_empty() {
                    self.status = "Isolate: select faces first".into();
                    return;
                }
                let Some(doc) = self.doc() else { return };
                let mut hid = FaceMap::new();
                for n in &nodes {
                    let count = sel::node_face_count(doc, *n);
                    let keep = self.selection.faces.get(n);
                    let fs: BTreeSet<u32> = (0..count).filter(|f| !keep.is_some_and(|k| k.contains(f))).collect();
                    if !fs.is_empty() {
                        hid.insert(*n, fs);
                    }
                }
                for (n, fs) in hid {
                    self.hidden_faces.entry(n).or_default().extend(fs);
                }
                self.refresh_hidden_faces();
            }
            SelectMode::Object => {
                let Some(s) = &self.scene else { return };
                let mut keep = vec![false; s.nodes.len()];
                for &n in &self.selection.nodes {
                    for i in s.subtree(n) {
                        keep[i] = true;
                    }
                }
                if !keep.iter().any(|k| *k) {
                    self.status = "Isolate: select nodes first".into();
                    return;
                }
                for n in nodes {
                    if !keep[n] {
                        self.hidden[n] = true;
                    }
                }
            }
        }
        self.status = format!("Isolated {} (viewport only · Alt+H unhides)", self.selection.summary());
        self.draws_dirty = true;
    }

    /// Re-flatten the render draws (hidden faces / face layout changed) and re-upload indices.
    pub fn refresh_hidden_faces(&mut self) {
        let Some(scene) = self.scene.as_mut() else { return };
        let Some(doc) = scene.doc.take() else { return };
        self.hidden_faces.retain(|&n, fs| {
            let c = sel::node_face_count(&doc, n);
            fs.retain(|&f| f < c);
            !fs.is_empty()
        });
        scene.flatten_draws(&doc, &self.hidden_faces);
        scene.doc = Some(doc);
        self.renderer.replace_indices(scene);
        self.renderer.rebuild_materials(scene);
        self.draws_dirty = true;
        self.viewport_dirty = true;
    }

    /// Called after every document change: re-flatten when sub-mesh layouts changed.
    pub fn sync_face_layout(&mut self) {
        let Some(doc) = self.doc() else { return };
        let sig = layout_signature(doc);
        if sig != self.layout_sig {
            self.layout_sig = sig;
            // face ids changed: hidden faces no longer match; selection is remapped by the
            // assign path, otherwise cleared
            self.hidden_faces.clear();
            if !self.keep_faces_once {
                self.selection.clear_faces();
            }
            self.keep_faces_once = false;
            self.refresh_hidden_faces();
        }
    }

    /// Give the selected faces the primary material (Materials panel "Assign to selection").
    /// Returns true when an edit was applied.
    pub fn assign_material_to_faces(&mut self, material: usize) -> bool {
        let Some(doc) = self.doc() else { return false };
        // group faces by mesh (nodes sharing a mesh: union)
        let mut by_mesh: BTreeMap<usize, (BTreeSet<u32>, Vec<usize>)> = BTreeMap::new();
        for (&n, fs) in &self.selection.faces {
            if let Some(mi) = doc.nodes.get(n).and_then(|x| x.mesh) {
                let e = by_mesh.entry(mi).or_default();
                e.0.extend(fs.iter().copied());
                e.1.push(n);
            }
        }
        let mut edits = Vec::new();
        let mut moved: Vec<(Vec<usize>, std::ops::Range<u32>)> = Vec::new();
        for (mi, (fs, nodes)) in by_mesh {
            match set_face_material(doc, mi, &fs, material) {
                Ok(Some(e)) => {
                    moved.push((nodes, e.moved_after()));
                    edits.push(SceneEdit::SetFaceMaterial(Box::new(e)));
                }
                Ok(None) => {}
                Err(e) => {
                    self.status = format!("Assign refused: {e}");
                    return false;
                }
            }
        }
        if edits.is_empty() {
            self.status = "Assign: the selected faces already use this material".into();
            return false;
        }
        let total: u32 = moved.iter().map(|(_, r)| r.len() as u32).sum();
        let name = doc.materials.get(material).map(|m| m.name.clone()).unwrap_or_default();
        let edit = if edits.len() == 1 { edits.pop().unwrap() } else { SceneEdit::Batch { label: format!("Assign {name} to {total} faces"), edits } };
        debug_assert!(changes_faces(&edit));
        self.keep_faces_once = true;
        if !self.apply_edit(edit, None) {
            self.keep_faces_once = false;
            return false;
        }
        // the moved faces now sit in one block per mesh: keep exactly them selected
        self.selection.faces.clear();
        for (nodes, r) in moved {
            for n in nodes {
                self.selection.faces.insert(n, r.clone().collect());
            }
        }
        self.status = format!("Assigned {name} to {total} faces");
        self.selection_changed();
        true
    }

    /// Materials referenced by any sub-mesh of the document.
    pub fn used_materials(&self) -> BTreeSet<usize> {
        self.doc().map(|d| d.meshes.iter().flat_map(|m| m.submeshes.iter().filter(|s| s.count > 0).map(|s| s.material)).collect()).unwrap_or_default()
    }

    /// Delete materials `del` (any indices). Materials still used are first reassigned to
    /// `reassign` (refused when None). Later materials shift down; one undo step.
    pub fn delete_materials(&mut self, del: &[usize], reassign: Option<usize>) -> bool {
        let Some(doc) = self.doc() else { return false };
        match delete_materials_edit(doc, del, reassign) {
            Ok(edit) => {
                let n = del.len();
                if self.apply_edit(edit, None) {
                    self.sel_mats.clear();
                    let keep = reassign.map(|r| r - del.iter().filter(|&&d| d < r).count());
                    self.select_material(keep, false);
                    self.status = format!("Deleted {n} material{}", if n == 1 { "" } else { "s" });
                    return true;
                }
                false
            }
            Err(e) => {
                self.status = format!("Delete refused: {e}");
                false
            }
        }
    }

    /// CLI automation for selection. Returns log lines.
    pub fn apply_selection_cli(&mut self) -> Vec<String> {
        let a = self.args.clone();
        let mut log = Vec::new();
        if let Some(m) = &a.select_mode {
            self.selection.mode = SelectMode::parse(m).unwrap_or(SelectMode::Object);
        }
        if a.rect_any_vertex {
            self.rect_rule = RectRule::AnyVertex;
        }
        let find_mat = |st: &State, name: &str| -> Option<usize> {
            let doc = st.doc()?;
            let l = name.to_lowercase();
            doc.materials.iter().position(|m| m.name == name).or_else(|| doc.materials.iter().position(|m| m.name.to_lowercase().contains(&l)))
        };
        for name in &a.select_material {
            match find_mat(self, name) {
                Some(i) => {
                    self.select_faces_by_material(&[i], Combine::Add);
                    log.push(format!("--select-material {name:?}: {}", self.selection.summary()));
                }
                None => log.push(format!("--select-material: no material matching {name:?}")),
            }
        }
        for spec in &a.select_faces {
            match sel::parse_face_spec(spec) {
                Ok((node, faces, mat)) => {
                    let Some(s) = &self.scene else { continue };
                    let ln = node.to_lowercase();
                    let hit = s.nodes.iter().position(|n| n.name == node && n.has_mesh).or_else(|| s.nodes.iter().position(|n| n.has_mesh && n.name.to_lowercase().contains(&ln)));
                    match (hit, self.doc()) {
                        (Some(n), Some(doc)) => {
                            let count = sel::node_face_count(doc, n);
                            let mut fs: BTreeSet<u32> = faces.unwrap_or_else(|| (0..count).collect()).into_iter().filter(|&f| f < count).collect();
                            if let Some(mname) = &mat {
                                match find_mat(self, mname) {
                                    Some(mi) => {
                                        let keep = sel::faces_with_material(self.doc().expect("doc"), n, mi);
                                        fs.retain(|f| keep.contains(f));
                                    }
                                    None => log.push(format!("--select-faces: no material matching {mname:?}")),
                                }
                            }
                            self.selection.mode = SelectMode::Polygon;
                            self.selection.combine_node_faces(n, fs, Combine::Add);
                            self.selection_changed();
                            log.push(format!("--select-faces {spec:?}: {}", self.selection.summary()));
                        }
                        _ => log.push(format!("--select-faces: no mesh node matching {node:?}")),
                    }
                }
                Err(e) => log.push(format!("--select-faces {spec:?}: {e}")),
            }
        }
        // a trailing `--sel-op none` runs last (after assign/isolate/hide): clean screenshots
        let late_none = a.sel_op.last().is_some_and(|o| o.eq_ignore_ascii_case("none")) && (a.assign_material.is_some() || a.isolate_selected || a.hide_selected);
        let early = if late_none { &a.sel_op[..a.sel_op.len() - 1] } else { &a.sel_op[..] };
        for op in early {
            match SelOp::parse(op) {
                Some(o) => {
                    self.recompute_masks();
                    self.sel_op(o);
                    log.push(format!("--sel-op {op}: {}", self.status));
                }
                None => log.push(format!("--sel-op {op}: unknown (all none invert grow shrink connected hide unhide isolate)")),
            }
        }
        if let Some(name) = &a.assign_material {
            match find_mat(self, name) {
                Some(i) => {
                    let ok = self.assign_material_to_faces(i);
                    log.push(format!("--assign-material {name:?}: {} ({})", if ok { "applied" } else { "not applied" }, self.status));
                }
                None => log.push(format!("--assign-material: no material matching {name:?}")),
            }
        }
        if a.isolate_selected {
            self.recompute_masks();
            self.isolate_selected();
            log.push(format!("--isolate-selected: {}", self.status));
        }
        if a.hide_selected {
            self.hide_selected();
            log.push(format!("--hide-selected: {}", self.status));
        }
        if late_none {
            self.sel_op(SelOp::None);
            log.push("--sel-op none (after the edits)".into());
        }
        if !a.delete_material.is_empty() {
            let ids: Vec<usize> = a.delete_material.iter().filter_map(|n| find_mat(self, n)).collect();
            let re = a.reassign_to.as_deref().and_then(|n| find_mat(self, n));
            let ok = self.delete_materials(&ids, re);
            log.push(format!("--delete-material {:?}: {} ({})", a.delete_material, ok, self.status));
        }
        if self.selection.face_count() > 0 || !self.selection.nodes.is_empty() {
            log.push(format!("selection: {}", self.selection.summary()));
        }
        self.recompute_masks();
        log
    }
}

// ------------------------------------------------------------------------------ UI pieces

/// Select menu (menu bar).
pub fn select_menu(st: &mut State, ui: &mut egui::Ui) {
    for m in SelectMode::ALL {
        if crate::menu::radio(ui, m.action(), st.selection.mode == m, format!("{} level      {}", m.label(), m.key())).clicked() {
            set_mode(st, m);
            ui.close();
        }
    }
    if crate::menu::check(ui, "", &mut st.sub.through, "Select through (rectangles take back faces)").clicked() {
        ui.close();
    }
    ui.separator();
    let items: [(SelOp, &str); 9] = [
        (SelOp::All, "All                    Ctrl+A"),
        (SelOp::None, "None                   Esc"),
        (SelOp::Invert, "Invert                 Ctrl+I"),
        (SelOp::Grow, "Grow                   +"),
        (SelOp::Shrink, "Shrink                 -"),
        (SelOp::Connected, "Select connected   L"),
        (SelOp::HideSelected, "Hide selected        H"),
        (SelOp::UnhideAll, "Unhide all             Alt+H"),
        (SelOp::IsolateSelected, "Isolate selected     Shift+I"),
    ];
    for (k, (op, label)) in items.into_iter().enumerate() {
        if k == 6 {
            ui.separator();
        }
        if crate::menu::btn(ui, ["select.all", "select.none", "select.invert", "select.grow", "select.shrink", "select.connected", "view.hide", "view.unhide", "select.isolate"][k], crate::keys::words(label)).clicked() {
            st.sel_op(op);
            ui.close();
        }
    }
    ui.separator();
    let mats = st.selected_materials();
    if crate::menu::add(ui, !mats.is_empty(), "", "Faces of selected material(s)", |b| b).clicked() {
        st.select_faces_by_material(&mats, Combine::Replace);
        ui.close();
    }
    let any = st.rect_rule == RectRule::AnyVertex;
    if crate::menu::radio(ui, "", !any, "Rectangle: face centre inside").clicked() {
        st.rect_rule = RectRule::Centroid;
    }
    if crate::menu::radio(ui, "", any, "Rectangle: any vertex inside").clicked() {
        st.rect_rule = RectRule::AnyVertex;
    }
    // selection shapes and the topology helpers (ZModeler's Select tab)
    ui.separator();
    for s in [crate::lasso::Shape::Rect, crate::lasso::Shape::Circle, crate::lasso::Shape::Lasso] {
        if crate::menu::radio(ui, &format!("select.{}", if s == crate::lasso::Shape::Rect { "box" } else { s.key() }), st.lasso.shape == s, format!("Shape: {}      {}", s.label(), s.shortcut())).clicked() {
            crate::lasso::set_shape(st, s);
            ui.close();
        }
    }
    ui.separator();
    crate::patch_ui::select_helpers_menu(st, ui);
}

/// Second toolbar row in polygon mode (selection ops) + selection count.
/// Placed at `top` (under the first row's measured bottom) and wraps when the
/// viewport is narrow; returns its bottom edge (0 when not shown).
pub fn select_toolbar(st: &mut State, ui: &mut egui::Ui, rect: egui::Rect, top: f32) -> f32 {
    if st.scene.as_ref().is_none_or(|s| s.doc.is_none()) {
        return 0.0;
    }
    let tb = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, top), egui::vec2(rect.width() - 20.0, 30.0));
    let shown = ui.scope_builder(egui::UiBuilder::new().max_rect(tb).layout(egui::Layout::left_to_right(egui::Align::Min)), |ui| {
        egui::Frame::new()
            .fill(crate::theme::float_bg(225))
            .stroke(egui::Stroke::new(1.0, crate::theme::over(14)))
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(6, 3))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(egui::RichText::new("SELECT").size(10.5).color(crate::theme::TEXT_FAINT()));
                    // selection level (Object / Polygon; Vertex / Edge / Element)
                    for m in SelectMode::ALL {
                        let on = st.selection.mode == m;
                        let b = crate::icons::Button {
                            id: m.action(),
                            text: m.label(),
                            labels: crate::workspace_ui::labels(st),
                            strip: false,
                            on,
                            enabled: true,
                            height: 20.0,
                            font: egui::FontId::new(11.0, crate::theme::bold()),
                            rest: crate::theme::BTN(),
                        };
                        let r = crate::icons::tip(b.show(ui), m.action(), None);
                        crate::ui_script::probe(&format!("level_{}", m.label().to_lowercase()), r.rect);
                        if r.clicked() {
                            set_mode(st, m);
                        }
                    }
                    let thr = st.sub.through;
                    let mut b = egui::Button::new(egui::RichText::new("Through").size(11.0).color(if thr { crate::theme::STRONG() } else { crate::theme::TEXT_DIM() })).small();
                    if thr {
                        b = b.fill(crate::theme::ACCENT_DIM());
                    }
                    let r = ui.add(b).on_hover_text("Select through: rectangles also take back-facing vertices / edges / faces (off = ignore back faces)");
                    crate::ui_script::probe("select_through", r.rect);
                    if r.clicked() {
                        st.sub.through = !thr;
                    }
                    // selection shape (ZModeler's Select tab: rectangle, circle, polyline)
                    ui.separator();
                    crate::lasso::shape_buttons(st, ui, "");
                    ui.separator();
                    let polygon = st.selection.mode.uses_faces();
                    let vertex = st.selection.mode == SelectMode::Vertex;
                    let ops: &[(SelOp, &str, &str)] = &[
                        (SelOp::All, "All", "select.all"),
                        (SelOp::None, "None", "select.none"),
                        (SelOp::Invert, "Invert", "select.invert"),
                        (SelOp::Grow, "Grow", "select.grow"),
                        (SelOp::Shrink, "Shrink", "select.shrink"),
                        (SelOp::Connected, "Connected", "select.connected"),
                        (SelOp::HideSelected, "Hide", "view.hide"),
                        (SelOp::UnhideAll, "Unhide", "view.unhide"),
                        (SelOp::IsolateSelected, "Isolate", "select.isolate"),
                    ];
                    for (op, label, id) in ops {
                        let enabled = match op {
                            SelOp::Grow | SelOp::Connected => polygon || vertex,
                            SelOp::Shrink => polygon,
                            SelOp::HideSelected | SelOp::IsolateSelected => polygon || st.selection.mode == SelectMode::Object,
                            _ => true,
                        };
                        let r = ui.add_enabled(enabled, egui::Button::new(egui::RichText::new(*label).size(11.0)).small());
                        if crate::icons::tip(r, id, (!enabled).then_some("not at this level")).clicked() {
                            st.sel_op(*op);
                        }
                    }
                    // edge loop (the core's SubSelection::edge_loop)
                    let r = ui.add_enabled(st.selection.mode == SelectMode::Edge, egui::Button::new(egui::RichText::new("Loop").size(11.0)).small());
                    let r = crate::icons::tip(r, "select.loop", (st.selection.mode != SelectMode::Edge).then_some("switch to the edge level first"));
                    crate::ui_script::probe("sel_loop", r.rect);
                    if r.clicked() {
                        crate::subsel::edge_loop(st);
                    }
                    let n = st.selection.face_count();
                    if st.selection.mode.is_sub() {
                        let (v, e, f) = st.sub.counts;
                        let t = match st.selection.mode {
                            SelectMode::Vertex => format!("{v} vertices"),
                            SelectMode::Edge => format!("{e} edges"),
                            _ => format!("{f} faces"),
                        };
                        let _ = n;
                        ui.label(egui::RichText::new(t).size(11.0).color(crate::theme::SELECT_EDGE()));
                    } else {
                        ui.label(egui::RichText::new(format!("{} nodes", st.selection.node_count())).size(11.0).color(crate::theme::SELECT_EDGE()));
                    }
                    if !st.hidden_faces.is_empty() {
                        let h: usize = st.hidden_faces.values().map(BTreeSet::len).sum();
                        ui.label(egui::RichText::new(format!("· {h} hidden")).size(11.0).color(crate::theme::TEXT_FAINT()));
                    }
                });
            });
    });
    shown.response.rect.bottom()
}

/// LMB drag in the viewport (no Alt) = rectangle select; draws the marquee.
pub fn rect_drag(st: &mut State, ui: &mut egui::Ui, resp: &egui::Response, lmb_plain: bool) {
    if resp.drag_started() && lmb_plain {
        st.rect_start = resp.interact_pointer_pos();
    }
    let Some(a) = st.rect_start else { return };
    let cur = ui.input(|i| i.pointer.interact_pos()).unwrap_or(a);
    let r = egui::Rect::from_two_pos(a, cur);
    let p = ui.painter();
    p.rect_filled(r, egui::CornerRadius::ZERO, egui::Color32::from_rgba_unmultiplied(255, 106, 26, 24));
    p.rect_stroke(r, egui::CornerRadius::ZERO, egui::Stroke::new(1.0, crate::theme::SELECT_EDGE()), egui::StrokeKind::Inside);
    let right = st.ws.nav.right_drag_selects && ui.input(|i| i.pointer.secondary_down() || i.pointer.secondary_released());
    if resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down() || (right && i.pointer.secondary_down())) {
        st.rect_start = None;
        if r.width() > 3.0 && r.height() > 3.0 {
            // a right-button rectangle adds (ZModeler), Ctrl removes
            let how = ui.input(|i| Combine::from_modifiers(i.modifiers.shift || right, i.modifiers.command));
            st.rect_select(r, how);
        }
    }
}

/// Switch the selection level (toolbar, keys 1-5, menu). Each level keeps its own selection
/// (ZModeler-style); the gizmo / Modify panel work on the current level's selection.
pub fn set_mode(st: &mut SelState, m: SelectMode) {
    if st.selection.mode == m {
        return;
    }
    st.selection.mode = m;
    st.sub.hover = None;
    st.status = format!("{} level ({})", m.label(), m.key());
    st.selection_changed();
}
type SelState = State;

/// Selection keys: 1/3 modes, Ctrl+A all, Ctrl+I invert, +/- grow/shrink, L connected,
/// Shift+I isolate selected.
pub fn shortcuts(st: &mut State, ctx: &egui::Context) {
    use crate::keys::hit;
    let (level, all, inv, grow, shrink, conn, iso) = ctx.input(|i| {
        (
            SelectMode::ALL.into_iter().find(|m| hit(i, m.action())),
            hit(i, "select.all"),
            hit(i, "select.invert"),
            hit(i, "select.grow"),
            hit(i, "select.shrink"),
            hit(i, "select.connected"),
            hit(i, "select.isolate"),
        )
    });
    if let Some(m) = level {
        set_mode(st, m);
    }
    let polygon = st.selection.mode.uses_faces() || st.selection.mode == SelectMode::Vertex;
    if all {
        st.sel_op(SelOp::All);
    }
    if inv {
        st.sel_op(SelOp::Invert);
    }
    if polygon && grow {
        st.sel_op(SelOp::Grow);
    }
    if polygon && shrink {
        st.sel_op(SelOp::Shrink);
    }
    if polygon && conn {
        st.sel_op(SelOp::Connected);
    }
    if iso {
        st.sel_op(SelOp::IsolateSelected);
    }
}

// --------------------------------------------------------------- live project (journal)

impl State {
    /// Mirror one applied document edit into the open project's journal (crash-safe at once).
    pub fn journal_edit(&mut self, e: &SceneEdit) {
        if self.project_diverged {
            return;
        }
        let Some(p) = self.project.as_mut() else { return };
        // execute_scene_edit translates node indices against the project's live id table (rig
        // and node-prop edits) and records the whole edit as one journaled op
        if let Err(x) = p.execute_scene_edit(e) {
            self.project_diverged = true;
            self.status = format!("Journal could not record \"{}\" ({x}); the next save rewrites the project", e.label());
        }
    }

    /// Every frame: autosave snapshots of the open project, window title with the unsaved mark.
    pub fn tick_project(&mut self, ctx: &egui::Context) {
        if let Some(p) = self.project.as_mut() {
            let _ = p.autosave(std::time::Duration::from_secs(120));
        }
        let name = self.scene.as_ref().map(|s| s.file_name.clone()).unwrap_or_default();
        let title = crate::launcher::title(self, &name, self.history.is_dirty() || crate::notes_ui::dirty(self));
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    /// Save through the live project (journal already holds the edits). Returns None when the
    /// target is not the open project (caller falls back to create/sync).
    pub fn save_live_project(&mut self, target: &std::path::Path) -> Option<anyhow::Result<String>> {
        let same = self.project.as_ref().is_some_and(|p| p.root() == target);
        if !same {
            // saving to a new folder: create it and keep it open (journal-on-edit from now on)
            if target.join("scene.json").exists() {
                return None;
            }
            let doc = self.doc()?.clone();
            return Some(match upfit_project::Project::create(target, doc) {
                Ok(p) => {
                    self.project = Some(p);
                    self.project_diverged = false;
                    Ok("new project, every change is kept in it from now on".into())
                }
                Err(e) => Err(anyhow::anyhow!("{e}")),
            });
        }
        let doc = self.doc()?.clone();
        let diverged = self.project_diverged;
        let p = self.project.as_mut()?;
        if diverged {
            *p.scene_mut() = doc;
        }
        let r = p.save().map(|s| format!("{} blobs written, journal compacted{}", s.blobs_written, if diverged { ", scene rewritten" } else { "" })).map_err(|e| anyhow::anyhow!("{e}"));
        if r.is_ok() {
            self.project_diverged = false;
        }
        Some(r)
    }
}

/// One undo step deleting `del`: optional reassignment of their geometry to `reassign`, then
/// for each deleted material (highest first) shift the later materials down (SetMaterial),
/// re-point sub-meshes above it (SetSubmeshMaterial) and drop the last slot (RemoveMaterial).
/// Only existing, journaled edit kinds are used.
pub fn delete_materials_edit(doc: &upfit_scene::Scene, del: &[usize], reassign: Option<usize>) -> Result<SceneEdit, String> {
    let mut del: Vec<usize> = del.iter().copied().filter(|&d| d < doc.materials.len()).collect();
    del.sort_unstable();
    del.dedup();
    if del.is_empty() {
        return Err("nothing to delete".into());
    }
    if let Some(r) = reassign {
        if del.contains(&r) || r >= doc.materials.len() {
            return Err("the reassignment target is being deleted".into());
        }
    }
    let mut mats = doc.materials.clone();
    let mut refs: Vec<Vec<usize>> = doc.meshes.iter().map(|m| m.submeshes.iter().map(|s| s.material).collect()).collect();
    let mut edits = Vec::new();
    // 1. reassign used geometry
    let mut used_tris = 0u64;
    for (mi, m) in doc.meshes.iter().enumerate() {
        for (si, s) in m.submeshes.iter().enumerate() {
            if del.contains(&s.material) {
                used_tris += s.count as u64 / 3;
                let Some(r) = reassign else { continue };
                edits.push(SceneEdit::SetSubmeshMaterial { mesh: mi, submesh: si, from: s.material, to: r });
                refs[mi][si] = r;
            }
        }
    }
    if used_tris > 0 && reassign.is_none() {
        return Err(format!("{used_tris} triangles still use the selected material(s): choose a material to reassign them to"));
    }
    // 2. delete highest first so lower indices stay valid
    for &d in del.iter().rev() {
        let last = mats.len() - 1;
        for k in d..last {
            edits.push(SceneEdit::SetMaterial { index: k, from: Box::new(mats[k].clone()), to: Box::new(mats[k + 1].clone()) });
        }
        for (mi, r) in refs.iter_mut().enumerate() {
            for (si, m) in r.iter_mut().enumerate() {
                if *m > d {
                    edits.push(SceneEdit::SetSubmeshMaterial { mesh: mi, submesh: si, from: *m, to: *m - 1 });
                    *m -= 1;
                }
            }
        }
        // after the shift slot `last` still holds the old last material (now duplicated one
        // slot lower, or the deleted one itself when d == last): remove it
        let removed = mats[last].clone();
        mats.remove(d);
        edits.push(SceneEdit::RemoveMaterial { index: last, material: Box::new(removed) });
    }
    let label = if del.len() == 1 { format!("Delete material {}", doc.materials[del[0]].name) } else { format!("Delete {} materials", del.len()) };
    Ok(SceneEdit::Batch { label, edits })
}

#[cfg(test)]
mod tests {
    use super::*;
    use upfit_scene::edit::History;
    use upfit_scene::{Material, Mesh, Scene, SubMesh};

    fn doc() -> Scene {
        let mut s = Scene::default();
        for n in ["a", "b", "c", "d"] {
            s.materials.push(Material::named(n));
        }
        s.meshes.push(Mesh { indices: vec![0; 12], submeshes: vec![SubMesh { material: 0, start: 0, count: 3 }, SubMesh { material: 2, start: 3, count: 3 }, SubMesh { material: 3, start: 6, count: 6 }], ..Default::default() });
        s
    }

    fn names(s: &Scene) -> Vec<&str> {
        s.materials.iter().map(|m| m.name.as_str()).collect()
    }

    #[test]
    fn delete_unused_shifts_and_undoes() {
        let mut s = doc();
        let mut h = History::new();
        // b (1) is unused: deleting it shifts c, d down and re-points their sub-meshes
        let e = delete_materials_edit(&s, &[1], None).unwrap();
        h.apply(&mut s, e).unwrap();
        assert_eq!(names(&s), vec!["a", "c", "d"]);
        let used: Vec<usize> = s.meshes[0].submeshes.iter().map(|x| x.material).collect();
        assert_eq!(used, vec![0, 1, 2]);
        h.undo(&mut s).unwrap();
        assert_eq!(names(&s), vec!["a", "b", "c", "d"]);
        assert_eq!(s.meshes[0].submeshes.iter().map(|x| x.material).collect::<Vec<_>>(), vec![0, 2, 3]);
    }

    #[test]
    fn delete_used_needs_reassign_multi() {
        let mut s = doc();
        assert!(delete_materials_edit(&s, &[2], None).is_err());
        // delete b (unused) + c (used) with reassignment to d
        let e = delete_materials_edit(&s, &[1, 2], Some(3)).unwrap();
        e.apply(&mut s).unwrap();
        assert_eq!(names(&s), vec!["a", "d"]);
        assert_eq!(s.meshes[0].submeshes.iter().map(|x| x.material).collect::<Vec<_>>(), vec![0, 1, 1]);
        // the last material alone
        let mut s = doc();
        delete_materials_edit(&s, &[3], Some(0)).unwrap().apply(&mut s).unwrap();
        assert_eq!(names(&s), vec!["a", "b", "c"]);
        assert_eq!(s.meshes[0].submeshes.iter().map(|x| x.material).collect::<Vec<_>>(), vec![0, 2, 0]);
    }
}
