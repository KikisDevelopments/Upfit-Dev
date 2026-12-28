//! ZModeler's Display ▸ Disable - a node stays DRAWN (dimmed) but can no longer be
//! picked, rectangle- / circle- / lasso-selected or hit by an armed tool in any view, so a
//! finished body shell does not get in the way while fitting a lightbar.
//!
//! * The flag is the core's node property `upfit.disabled` (`upfit_scene::disabled`): saved in
//!   the project, journaled, one undo step per toggle; exporters ignore it.
//! * A disabled ancestor disables its subtree (`is_disabled_effective`), so disabling a group
//!   is one property; "Disable with children" writes the flag on every node (ZModeler's
//!   behaviour on a multi-object selection).
//! * The scene tree keeps working on disabled nodes (that is where they are enabled again):
//!   an arrow icon next to the eye toggles the flag, the right-click menu has Disable /
//!   Enable (with children) / Enable all, and Alt+D toggles the selected objects.

use eframe::egui::{self, Color32, Pos2, Stroke};

use crate::app::State;

/// Shortcut (ZModeler's own key is not documented in the pages that could be read).
pub const SHORTCUT: &str = "Alt+D";

/// Effective "disabled" flag per node (own flag or a disabled ancestor), rebuilt with the
/// render masks.
pub fn refresh(st: &mut State) {
    let Some(s) = st.scene.as_ref() else {
        st.disabled.clear();
        return;
    };
    let n = s.nodes.len();
    let mut out = vec![false; n];
    if let Some(d) = s.doc.as_ref() {
        for (i, o) in out.iter_mut().enumerate().take(d.nodes.len()) {
            *o = upfit_scene::disabled::is_disabled_effective(d, i);
        }
    }
    st.disabled = out;
}

pub fn is_disabled(st: &State, n: usize) -> bool {
    st.disabled.get(n).copied().unwrap_or(false)
}

/// Visible AND selectable: the mask every viewport pick / rectangle / lasso uses.
pub fn pick_mask(st: &State) -> Vec<bool> {
    st.vis.iter().enumerate().map(|(i, v)| *v && !is_disabled(st, i)).collect()
}

/// Set / clear the flag on `node` (and its subtree): one undo step.
pub fn set(st: &mut State, node: usize, on: bool, subtree: bool) -> bool {
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else {
        st.status = "Disable: open a model or project (GLB previews are read-only)".into();
        return false;
    };
    let name = d.nodes.get(node).map(|n| n.name.clone()).unwrap_or_default();
    let Some(edit) = upfit_scene::disabled::set_disabled(d, node, on, subtree) else {
        st.status = format!("{name} is already {}", if on { "disabled" } else { "enabled" });
        return false;
    };
    if !st.apply_edit(edit, None) {
        return false;
    }
    // a disabled node leaves the viewport selection (it can no longer be picked)
    if on {
        let sub: Vec<usize> = st.scene.as_ref().map(|s| s.subtree(node)).unwrap_or_default();
        st.selection.nodes.retain(|n| !sub.contains(n));
        st.selection.faces.retain(|n, _| !sub.contains(n));
        st.selection.verts.retain(|n, _| !sub.contains(n));
        st.selection.edges.retain(|n, _| !sub.contains(n));
        if st.selected.is_some_and(|n| sub.contains(&n)) {
            st.select(None, false);
        }
        st.selection_changed();
    }
    st.draws_dirty = true;
    st.status = format!(
        "{} {name}{}: {} (one undo step)",
        if on { "Disabled" } else { "Enabled" },
        if subtree { " with children" } else { "" },
        if on { "still drawn (dimmed), no longer selectable in the views" } else { "selectable again" }
    );
    true
}

/// Alt+D: toggle the selected objects (all disabled -> enable them, else disable them).
pub fn toggle_selected(st: &mut State) {
    let mut nodes: Vec<usize> = st.selection.nodes.clone();
    if nodes.is_empty() {
        nodes.extend(st.selected);
    }
    if nodes.is_empty() {
        st.status = format!("Disable ({SHORTCUT}): select an object in the tree or a view first");
        return;
    }
    let own = |st: &State, n: usize| st.scene.as_ref().and_then(|s| s.doc.as_ref()).and_then(|d| d.nodes.get(n)).is_some_and(upfit_scene::disabled::is_disabled);
    let on = !nodes.iter().all(|&n| own(st, n));
    if nodes.len() == 1 {
        set(st, nodes[0], on, false);
        return;
    }
    // several objects: one undo step for all of them
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let edits: Vec<_> = nodes.iter().filter_map(|&n| upfit_scene::disabled::set_disabled(d, n, on, false)).collect();
    if edits.is_empty() {
        return;
    }
    let label = format!("{} {} objects", if on { "Disable" } else { "Enable" }, edits.len());
    if st.apply_edit(upfit_scene::edit::SceneEdit::Batch { label: label.clone(), edits }, None) {
        if on {
            st.selection.nodes.clear();
            st.select(None, false);
            st.selection_changed();
        }
        st.draws_dirty = true;
        st.status = format!("{label} (one undo step)");
    }
}

/// Enable every disabled node (ZModeler's Enable): one undo step.
pub fn enable_all(st: &mut State) {
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let edits: Vec<_> = upfit_scene::disabled::disabled_nodes(d).into_iter().filter_map(|n| upfit_scene::disabled::set_disabled(d, n, false, false)).collect();
    if edits.is_empty() {
        st.status = "Enable all: nothing is disabled".into();
        return;
    }
    let n = edits.len();
    if st.apply_edit(upfit_scene::edit::SceneEdit::Batch { label: format!("Enable all ({n})"), edits }, None) {
        st.draws_dirty = true;
        st.status = format!("Enabled {n} node(s) (one undo step)");
    }
}

pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() || st.scene.is_none() {
        return;
    }
    if ctx.input_mut(|i| crate::keys::take(i, "edit.disable")) {
        toggle_selected(st);
    }
}

/// Tree icon: an arrow cursor ("selectable"); crossed out when the node is disabled, faint
/// when only an ancestor disables it.
pub fn draw_icon(p: &egui::Painter, c: Pos2, own: bool, inherited: bool, col: Color32) {
    let col = if inherited && !own { col.gamma_multiply(0.5) } else { col };
    let pts = vec![
        Pos2::new(c.x - 3.5, c.y - 6.0),
        Pos2::new(c.x - 3.5, c.y + 4.5),
        Pos2::new(c.x - 0.8, c.y + 2.0),
        Pos2::new(c.x + 1.4, c.y + 6.0),
        Pos2::new(c.x + 3.0, c.y + 5.2),
        Pos2::new(c.x + 0.9, c.y + 1.3),
        Pos2::new(c.x + 4.2, c.y + 1.0),
    ];
    if own || inherited {
        p.add(egui::Shape::closed_line(pts, Stroke::new(1.1, col)));
        p.line_segment([Pos2::new(c.x - 6.0, c.y + 6.0), Pos2::new(c.x + 6.0, c.y - 6.0)], Stroke::new(1.6, crate::theme::fit(Color32::from_rgb(0xFF, 0x6B, 0x6B)).gamma_multiply(if own { 1.0 } else { 0.55 })));
    } else {
        p.add(egui::Shape::convex_polygon(pts[..3].to_vec(), col, Stroke::NONE));
        p.add(egui::Shape::closed_line(pts, Stroke::new(1.1, col)));
    }
}

/// Tree right-click entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Disable { subtree: bool },
    Enable { subtree: bool },
    EnableAll,
}

pub fn tree_menu(ui: &mut egui::Ui, own: bool) -> Option<MenuAction> {
    let mut a = None;
    let item = |ui: &mut egui::Ui, txt: &str, probe: &str| {
        let r = crate::menu::btn(ui, if probe == "tree_enable_all" { "display.enable_all" } else { "edit.disable" }, egui::RichText::new(txt).size(crate::theme::pt(11.5)));
        crate::ui_script::probe(probe, r.rect);
        r.clicked()
    };
    if own {
        if item(ui, "Enable (selectable again)", "tree_enable") {
            a = Some(MenuAction::Enable { subtree: false });
        }
    } else if item(ui, &format!("Disable (visible, not selectable)  {SHORTCUT}"), "tree_disable") {
        a = Some(MenuAction::Disable { subtree: false });
    }
    if item(ui, "Disable with children", "tree_disable_children") {
        a = Some(MenuAction::Disable { subtree: true });
    }
    if item(ui, "Enable with children", "tree_enable_children") {
        a = Some(MenuAction::Enable { subtree: true });
    }
    if item(ui, "Enable all", "tree_enable_all") {
        a = Some(MenuAction::EnableAll);
    }
    if a.is_some() {
        ui.close();
    }
    a
}

pub fn apply_menu(st: &mut State, node: usize, a: MenuAction) {
    match a {
        MenuAction::Disable { subtree } => {
            set(st, node, true, subtree);
        }
        MenuAction::Enable { subtree } => {
            set(st, node, false, subtree);
        }
        MenuAction::EnableAll => enable_all(st),
    }
}

pub fn dump(st: &State) -> String {
    let Some(s) = st.scene.as_ref() else { return "disabled: -".into() };
    let own: Vec<String> = s.doc.as_ref().map(|d| upfit_scene::disabled::disabled_nodes(d).into_iter().map(|n| d.nodes[n].name.clone()).collect()).unwrap_or_default();
    let sel_dis = st.selection.nodes.iter().filter(|&&n| is_disabled(st, n)).count() + st.selection.faces.keys().chain(st.selection.verts.keys()).filter(|&&n| is_disabled(st, n)).count();
    format!("disabled: own {:?}, effective {} nodes; selected objects {} (disabled among them {sel_dis})", own, st.disabled.iter().filter(|x| **x).count(), st.selection.nodes.len())
}
