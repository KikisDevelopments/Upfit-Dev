//! Instance tools on the parity core (`upfit_mesh::instance`, through
//! `parity_api`).
//!
//! * A small "linked" marker with the instance count on parts that share their shape (scene
//!   tree rows and the Modify panel header).
//! * Tree right-click menu + Modify panel group INSTANCES: Select all instances, Make unique
//!   (selection-wide, one undo step), Replace with an instance of… (pick a part from a list).
//! * When a tool is refused because the shape is shared, a dialog: "This shape is shared by N
//!   parts" with "make this one unique and continue" (and "edit all of them" only where the
//!   core supports it: the refusing tools - local axes, Convert to Dummy, mirror object,
//!   vertex-colour AO - change one part's own frame, so it is shown greyed with the reason).

use std::collections::HashMap;

use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Stroke, Vec2};

use crate::app::State;
use crate::theme::{TEXT, TEXT_DIM};

#[allow(non_snake_case)]

pub fn LINK() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0x3F, 0xB9, 0xD6))

}

/// A refused tool the dialog can run again once the part is unique.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Retry {
    CentreObject,
    ResetWorld,
    ResetParent,
    ToPivot,
    ConvertDummy(usize),
    /// object-level Flip from the view / tree menu (the part)
    FlipObject(usize),
}

impl Retry {
    fn run(self, st: &mut State) -> bool {
        match self {
            Retry::CentreObject => crate::local_axis::centre_to_object(st),
            Retry::ResetWorld => crate::local_axis::reset_world(st),
            Retry::ResetParent => crate::local_axis::reset_parent(st),
            Retry::ToPivot => crate::local_axis::to_pivot_helper(st),
            Retry::ConvertDummy(n) => crate::copy_ui::convert_dummy(st, n),
            Retry::FlipObject(n) => crate::view_menu::flip_parts(st, &[n], false),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SharedDialog {
    pub what: String,
    pub node: usize,
    pub users: usize,
    pub names: Vec<String>,
    pub retry: Option<Retry>,
}

#[derive(Default)]
pub struct InstUi {
    /// node -> number of nodes using its mesh (only shared ones, >= 2)
    pub counts: HashMap<usize, usize>,
    /// (doc node count, mesh count, mapping hash) the counts were built for
    sig: Option<(usize, usize, u64)>,
    /// node -> mesh mapping hash the render scene was built for (a SetNodeMesh / undo of one
    /// changes what a node draws without changing vertex counts)
    pub render_sig: Option<u64>,
    /// the tool a caller is about to run (taken by the refusal hook)
    pub pending: Option<Retry>,
    pub dialog: Option<SharedDialog>,
    /// "Replace with an instance of…" picker: targets, filter
    pub replace: Option<(Vec<usize>, String)>,
    pub last: String,
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

fn mapping_hash(d: &upfit_scene::Scene) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for n in &d.nodes {
        n.mesh.hash(&mut h);
    }
    d.meshes.len().hash(&mut h);
    h.finish()
}

/// Rebuild the counts when the document's node -> mesh mapping changed.
pub fn refresh(st: &mut State) {
    let Some(d) = doc(st) else {
        st.inst.counts.clear();
        st.inst.sig = None;
        return;
    };
    let sig = (d.nodes.len(), d.meshes.len(), mapping_hash(d));
    if st.inst.sig == Some(sig) {
        return;
    }
    let mut m = HashMap::new();
    for g in crate::parity_api::instance_groups(d) {
        for n in &g {
            m.insert(*n, g.len());
        }
    }
    st.inst.counts = m;
    st.inst.sig = Some(sig);
}

/// After a document change: true when nodes now draw other meshes than the render scene was
/// built with (Make unique / Replace with an instance and their undo): the caller re-flattens.
pub fn mapping_changed(st: &mut State) -> bool {
    let Some(d) = doc(st) else { return false };
    let h = mapping_hash(d);
    match st.inst.render_sig {
        Some(old) if old != h => {
            st.inst.render_sig = Some(h);
            true
        }
        None => {
            st.inst.render_sig = Some(h);
            false
        }
        _ => false,
    }
}

/// Note the render scene matches the document now (after a load / rebuild).
pub fn render_synced(st: &mut State) {
    st.inst.render_sig = doc(st).map(mapping_hash);
}

pub fn count(st: &State, node: usize) -> usize {
    st.inst.counts.get(&node).copied().unwrap_or(0)
}

/// The "linked" marker painted as one widget: two chain rings + the count.
pub fn marker(ui: &egui::Ui, at: Pos2, n: usize) -> Rect {
    let r = Rect::from_min_size(at, Vec2::new(30.0, 14.0));
    let p = ui.painter();
    p.rect(r, crate::theme::rad(3), LINK().gamma_multiply(0.18), Stroke::new(1.0, LINK().gamma_multiply(0.8)), egui::StrokeKind::Inside);
    let c = Pos2::new(r.left() + 8.0, r.center().y);
    p.circle_stroke(c - Vec2::new(2.2, 0.0), 2.8, Stroke::new(1.3, LINK()));
    p.circle_stroke(c + Vec2::new(2.2, 0.0), 2.8, Stroke::new(1.3, LINK()));
    p.text(Pos2::new(r.right() - 4.0, r.center().y), egui::Align2::RIGHT_CENTER, format!("{n}"), FontId::new(crate::theme::pt(10.5), crate::theme::bold()), LINK());
    r
}

fn names(st: &State, nodes: &[usize]) -> Vec<String> {
    doc(st).map(|d| nodes.iter().filter_map(|&n| d.nodes.get(n).map(|x| x.name.clone())).collect()).unwrap_or_default()
}

fn targets(st: &State) -> Vec<usize> {
    let mut v: Vec<usize> = st.selection.nodes.iter().copied().collect();
    if v.is_empty() {
        v.extend(st.selected);
    }
    v
}

// ------------------------------------------------------------------------------- actions

pub fn select_instances(st: &mut State, node: usize) {
    let Some(d) = doc(st) else { return };
    let all = crate::parity_api::instances_of(d, node);
    let n = all.len();
    st.selection.mode = crate::selection::SelectMode::Object;
    st.selection.clear();
    st.selection.nodes = all.clone();
    st.select(all.first().copied(), true);
    st.selection_changed();
    st.recompute_masks();
    st.status = if n > 1 { format!("Selected all {n} instances: {}", names(st, &all).join(", ")) } else { "This part does not share its shape with another part".into() };
    st.inst.last = st.status.clone();
}

pub fn make_unique(st: &mut State, nodes: &[usize]) -> bool {
    let Some(d) = doc(st) else { return false };
    match crate::parity_api::make_unique(d, nodes) {
        Ok((Some(e), changed, notes)) => {
            let ok = st.apply_edit(e, None);
            if ok {
                st.status = format!("Made {changed} part(s) unique (one undo step). {}", notes.join(" "));
            }
            st.inst.last = st.status.clone();
            ok
        }
        Ok((None, _, notes)) => {
            st.status = format!("Make unique: {}", notes.join(" "));
            st.inst.last = st.status.clone();
            false
        }
        Err(e) => {
            st.status = crate::app::not_done("Make unique", &e);
            st.inst.last = st.status.clone();
            false
        }
    }
}

pub fn replace_with(st: &mut State, targets: &[usize], source: usize) -> bool {
    let Some(d) = doc(st) else { return false };
    let src = d.nodes.get(source).map(|n| n.name.clone()).unwrap_or_default();
    match crate::parity_api::replace_with_instance(d, targets, source) {
        Ok((Some(e), changed, notes)) => {
            let ok = st.apply_edit(e, None);
            if ok {
                st.status = format!("{changed} part(s) now share the shape of {src} (one undo step). {}", notes.join(" "));
            }
            st.inst.last = st.status.clone();
            ok
        }
        Ok((None, _, notes)) => {
            st.status = format!("Replace: nothing to change. {}", notes.join(" "));
            false
        }
        Err(e) => {
            st.status = crate::app::not_done("Replace with an instance", &e);
            st.inst.last = st.status.clone();
            false
        }
    }
}

/// Hook for tools refused with the core's typed shared-mesh error: opens the dialog. Returns
/// true when the error was a shared-mesh refusal (the caller then shows nothing else).
pub fn refused(st: &mut State, what: &str, err: &upfit_mesh::MeshError) -> bool {
    let retry = st.inst.pending.take();
    let upfit_mesh::MeshError::SharedMesh { node, users, .. } = err else { return false };
    let all = doc(st).map(|d| crate::parity_api::instances_of(d, *node)).unwrap_or_default();
    st.inst.dialog = Some(SharedDialog { what: what.to_string(), node: *node, users: *users, names: names(st, &all), retry });
    st.status = format!("{what}: this shape is shared by {users} parts - choose what to do");
    true
}

// ------------------------------------------------------------------------------- UI

/// Modify panel header chip: the selected part shares its shape.
pub fn header_chip(st: &mut State, ui: &mut egui::Ui) {
    refresh(st);
    let Some(n) = st.selected else { return };
    let c = count(st, n);
    if c < 2 {
        return;
    }
    ui.horizontal(|ui| {
        let (r, resp) = ui.allocate_exact_size(Vec2::new(30.0, 14.0), egui::Sense::hover());
        marker(ui, r.min, c);
        resp.on_hover_text("Linked: this part shares its shape with other parts (an instance). Shape edits change all of them.");
        ui.label(RichText::new(format!("Linked: shares its shape with {} other part(s)", c - 1)).size(crate::theme::pt(11.5)).color(LINK()));
        let b = ui.small_button("Select them");
        crate::ui_script::probe("inst_chip_select", b.rect);
        if b.clicked() {
            select_instances(st, n);
        }
    });
}

/// Modify panel group INSTANCES.
pub fn section(st: &mut State, ui: &mut egui::Ui) {
    refresh(st);
    let t = targets(st);
    let shared: Vec<usize> = t.iter().copied().filter(|&n| count(st, n) > 1).collect();
    let w = ((ui.available_width() - 8.0) / 2.0).max(90.0);
    ui.label(RichText::new(if t.is_empty() { "Select a part first.".to_string() } else if shared.is_empty() { format!("{} selected part(s), none shares its shape.", t.len()) } else { format!("{} of {} selected part(s) share their shape (linked).", shared.len(), t.len()) }).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
    ui.horizontal_wrapped(|ui| {
        let b = ui.add_enabled(st.selected.is_some(), egui::Button::new("Select all instances").min_size(Vec2::new(w, 0.0)));
        crate::ui_script::probe("inst_select_all", b.rect);
        if b.on_hover_text("Select every part that shares the selected part's shape").clicked() {
            if let Some(n) = st.selected {
                select_instances(st, n);
            }
        }
        let b = ui.add_enabled(!shared.is_empty(), egui::Button::new("Make unique").min_size(Vec2::new(w, 0.0)));
        crate::ui_script::probe("inst_make_unique", b.rect);
        if b.on_hover_text("Give every selected part its own copy of the shape (one undo step); afterwards each can be edited alone").clicked() {
            make_unique(st, &t);
        }
        let b = ui.add_enabled(!t.is_empty(), egui::Button::new("Replace with an instance of…").min_size(Vec2::new(w * 2.0 + 4.0, 0.0)));
        crate::ui_script::probe("inst_replace", b.rect);
        if b.on_hover_text("Make the selected parts use another part's shape (they keep their own place, name and settings)").clicked() {
            st.inst.replace = Some((t.clone(), String::new()));
        }
    });
    if !st.inst.last.is_empty() {
        ui.add(egui::Label::new(RichText::new(&st.inst.last).size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
    }
}

/// Tree right-click entries; returns the chosen action (0 select all, 1 make unique, 2 replace).
pub fn tree_menu(ui: &mut egui::Ui, name: &str, count: usize) -> Option<u8> {
    let mut out = None;
    let r = crate::menu::add(ui, count > 1, "", if count > 1 { format!("Select all instances ({count})") } else { "Select all instances".into() }, |b| b);
    crate::ui_script::probe(&format!("tree_inst_select_{name}"), r.rect);
    if r.clicked() {
        out = Some(0);
        ui.close();
    }
    let r = crate::menu::add(ui, count > 1, "", "Make unique", |b| b);
    crate::ui_script::probe(&format!("tree_inst_unique_{name}"), r.rect);
    if r.on_hover_text("This part (and the other selected ones) get their own copy of the shape").clicked() {
        out = Some(1);
        ui.close();
    }
    let r = crate::menu::btn(ui, "", "Replace with an instance of…");
    crate::ui_script::probe(&format!("tree_inst_replace_{name}"), r.rect);
    if r.clicked() {
        out = Some(2);
        ui.close();
    }
    out
}

pub fn tree_action(st: &mut State, node: usize, a: u8) {
    let mut t = targets(st);
    if !t.contains(&node) {
        t = vec![node];
    }
    match a {
        0 => select_instances(st, node),
        1 => {
            make_unique(st, &t);
        }
        _ => st.inst.replace = Some((t, String::new())),
    }
}

pub fn windows(st: &mut State, ctx: &egui::Context) {
    replace_window(st, ctx);
    shared_dialog(st, ctx);
}

fn replace_window(st: &mut State, ctx: &egui::Context) {
    let Some((targets, mut filter)) = st.inst.replace.clone() else { return };
    let Some(d) = doc(st) else {
        st.inst.replace = None;
        return;
    };
    let tnames = names(st, &targets);
    // candidate parts: mesh nodes (and compounds) that are not the targets
    let mut cands: Vec<(usize, String, usize)> = d
        .nodes
        .iter()
        .enumerate()
        .filter(|(i, n)| !targets.contains(i) && (n.mesh.is_some() || n.kind == upfit_scene::NodeKind::Compound) && crate::parity_api::is_part(d, *i))
        .map(|(i, n)| (i, n.name.clone(), n.mesh.and_then(|m| d.meshes.get(m)).map(|m| m.triangle_count()).unwrap_or(0)))
        .collect();
    let q = filter.trim().to_ascii_lowercase();
    cands.retain(|c| q.is_empty() || c.1.to_ascii_lowercase().contains(&q));
    let mut open = true;
    let mut pick = None;
    egui::Window::new(RichText::new("Replace with an instance of…").size(crate::theme::pt(14.0)).strong().color(crate::theme::STRONG())).open(&mut open).collapsible(false).resizable(true).default_size([420.0, 460.0]).default_pos([520.0, 200.0]).show(ctx, |ui| {
        ui.add(egui::Label::new(RichText::new(format!("{} will use the shape of the part you pick (each keeps its own place, name and settings). One undo step.", tnames.join(", "))).size(crate::theme::pt(11.5)).color(TEXT())).wrap());
        let r = ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Filter parts…").desired_width(f32::INFINITY));
        crate::ui_script::probe("inst_replace_filter", r.rect);
        egui::ScrollArea::vertical().max_height(340.0).auto_shrink([false, false]).show(ui, |ui| {
            for (i, name, tris) in cands.iter().take(400) {
                let r = ui.selectable_label(false, RichText::new(format!("{name}   ({tris} triangles)")).size(crate::theme::pt(12.0)));
                crate::ui_script::probe(&format!("inst_pick_{name}"), r.rect);
                if r.clicked() {
                    pick = Some(*i);
                }
            }
            crate::ui_script::scroll_pending(ui);
        });
        if ui.button("Cancel").clicked() {
            st.inst.replace = None;
        }
    });
    if st.inst.replace.is_some() {
        st.inst.replace = Some((targets.clone(), filter));
    }
    if !open {
        st.inst.replace = None;
    }
    if let Some(src) = pick {
        st.inst.replace = None;
        replace_with(st, &targets, src);
    }
}

fn shared_dialog(st: &mut State, ctx: &egui::Context) {
    let Some(dl) = st.inst.dialog.clone() else { return };
    let mut close = false;
    let mut go = false;
    let mut edit_all = false;
    egui::Modal::new(egui::Id::unique("upfit_shared_mesh")).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
        ui.set_width(470.0);
        ui.label(RichText::new(format!("This shape is shared by {} parts", dl.users)).size(crate::theme::pt(15.0)).strong().color(crate::theme::STRONG()));
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(format!("\"{}\" was not applied: {} use the same shape (they are instances, linked copies).", dl.what, dl.names.join(", "))).size(crate::theme::pt(12.0)).color(TEXT())).wrap());
        ui.add_space(8.0);
        // Flip changes the shared SHAPE, so flipping all linked parts together is
        // a real choice there; the axis / convert tools change one part's own frame
        let all_ok = matches!(dl.retry, Some(Retry::FlipObject(_)));
        let b = ui.add_enabled(all_ok, egui::Button::new("Edit all of them").min_size(Vec2::new(440.0, 26.0)));
        crate::ui_script::probe("shared_edit_all", b.rect);
        if all_ok {
            if b.on_hover_text("Flip the shared shape: every linked part shows the change (one undo step)").clicked() {
                edit_all = true;
            }
            ui.label(RichText::new("Flip turns the shared shape inside out: all linked parts change together.").size(crate::theme::pt(10.5)).color(TEXT_DIM()));
        } else {
            b.on_disabled_hover_text("This tool changes ONE part's own axes / frame, which cannot be right for all of them at once. Shape tools (move vertices, extrude, UVs…) do edit all linked parts together.");
            ui.label(RichText::new("Not offered for this tool: it changes one part's own axes, not the shared shape.").size(crate::theme::pt(10.5)).color(TEXT_DIM()));
        }
        ui.add_space(4.0);
        let b = ui.add(egui::Button::new(RichText::new("Make this one unique and continue").color(crate::theme::STRONG())).fill(crate::theme::soft(0.8)).min_size(Vec2::new(440.0, 26.0)));
        crate::ui_script::probe("shared_unique_continue", b.rect);
        if b.on_hover_text("Give this part its own copy of the shape (one undo step), then run the tool on it (a second undo step)").clicked() {
            go = true;
        }
        let b = ui.add(egui::Button::new("Cancel").min_size(Vec2::new(440.0, 24.0)));
        crate::ui_script::probe("shared_cancel", b.rect);
        if b.clicked() {
            close = true;
        }
    });
    if close {
        st.inst.dialog = None;
        st.status = format!("{}: cancelled (nothing changed)", dl.what);
    }
    if edit_all {
        st.inst.dialog = None;
        if let Some(Retry::FlipObject(n)) = dl.retry {
            crate::view_menu::flip_parts(st, &[n], true);
        }
    }
    if go {
        st.inst.dialog = None;
        if make_unique(st, &[dl.node]) {
            match dl.retry {
                Some(r) => {
                    let ok = r.run(st);
                    st.status = if ok { format!("Made the part unique, then {}: two undo steps", dl.what) } else { format!("Made the part unique; {} then: {}", dl.what, st.status) };
                }
                None => st.status = format!("Made the part unique. Run {} again.", dl.what),
            }
            st.inst.last = st.status.clone();
        }
    }
}

/// `instdump` line: undo, instance groups (sizes), selected part's count, dialog.
pub fn dump(st: &mut State) -> String {
    refresh(st);
    let groups = doc(st).map(crate::parity_api::instance_groups).unwrap_or_default();
    let sizes: Vec<String> = groups.iter().take(12).map(|g| format!("{}x{}", g.len(), names(st, &g[..1]).first().cloned().unwrap_or_default())).collect();
    format!(
        "instdump: undo {} ({}) | groups {} [{}] | shared nodes {} | selected {:?} count {} | dialog {:?} | replace open {} | meshes {}",
        st.history.undo_depth(),
        st.history.undo_label().unwrap_or_default(),
        groups.len(),
        sizes.join(", "),
        st.inst.counts.len(),
        st.selected.and_then(|n| names(st, &[n]).first().cloned()),
        st.selected.map(|n| count(st, n)).unwrap_or(0),
        st.inst.dialog.as_ref().map(|d| (d.what.clone(), d.users)),
        st.inst.replace.is_some(),
        doc(st).map(|d| d.meshes.len()).unwrap_or(0)
    )
}
