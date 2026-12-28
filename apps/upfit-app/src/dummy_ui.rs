//! The Create dummy tool.
//!
//! A dummy is an empty node with a name, a position and a rotation; in game it becomes a bone. With
//! the tool on, a click in a 3D view puts the point on the view's working plane (the plane the
//! Create primitives use; Grid and Vertex snap count) and opens a small name field there. Enter
//! makes the dummy (one undo step) and selects it, Esc makes nothing; the tool stays on for the
//! next click. The hierarchy's "Add child dummy here" opens the same field for a dummy at the
//! parent's origin, and the Rig panel's ADD DUMMY ends in the same [`insert`].
//!
//! The scene model keeps no display size for a dummy, so a drag places it like a click.

use std::collections::HashSet;

use eframe::egui::{self, Color32, FontId, Key, Modifiers, Pos2, Rect, RichText, Stroke, Vec2};
use glam::{Mat4, Vec3};
use upfit_export::rig::{bone_name, Rig};
use upfit_scene::{edit_rig, NodeKind, Scene};

use crate::app::State;
use crate::create_ui::Tool;
use crate::selection::{NodeId, SelectMode};
use crate::theme::{ACCENT, ORANGE, STRONG, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::ui_script::probe;

/// The name field that is open: where the dummy goes and what it will be called.
pub struct Pending {
    /// view-space point; `None` = at the parent's origin ("Add child dummy here")
    pub at: Option<Vec3>,
    anchor: Pos2,
    pub name: String,
    /// the user typed something: the list of bone names shows
    typed: bool,
    pub parent: Option<NodeId>,
    /// row of the list picked with the arrow keys
    row: Option<usize>,
    /// put the cursor into the field in the next frame; true = with all of it selected
    focus: Option<bool>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct DummyUi {
    pub pending: Option<Pending>,
    /// the dummy just made: the next one goes beside it, not inside it
    last: Option<NodeId>,
    /// marks drawn in the view painted last (`dummydump`)
    drawn: std::cell::Cell<usize>,
}

fn doc(st: &State) -> Option<&Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

fn flip(st: &State, p: Vec3) -> Vec3 {
    if doc(st).is_some_and(|d| d.space == upfit_scene::Space::ZModeler) { Vec3::new(-p.x, p.y, p.z) } else { p }
}

// ------------------------------------------------------------------------------ names

/// Every name a new dummy cannot have: those of the bones, and of all nodes in the tree.
pub fn taken(d: &Scene) -> HashSet<String> {
    let rig = Rig::build(d);
    rig.bones.iter().map(|b| b.name.clone()).chain(d.nodes.iter().map(|n| n.name.trim().to_ascii_lowercase())).chain(d.nodes.iter().filter(|n| n.kind == NodeKind::Dummy).map(bone_name)).collect()
}

/// `dummy_1`, `dummy_2`, ...: the first free one.
pub fn default_name(taken: &HashSet<String>) -> String {
    (1..).map(|k| format!("dummy_{k}")).find(|n| !taken.contains(n)).unwrap()
}

/// Siren, extra and misc bones are numbered: the next free one of the family `stem` names.
pub fn next_free(taken: &HashSet<String>, stem: &str) -> Option<String> {
    let free = |n: &String| !taken.contains(n);
    match stem.trim_end_matches('_') {
        "siren" => (1..=32).map(|k| format!("siren{k}")).find(free),
        // the game's own name of number 10
        "extra" => (1..=14).map(|k| if k == 10 { "extra_ten".into() } else { format!("extra_{k}") }).find(free),
        "misc" => (b'a'..=b'z').map(|c| format!("misc_{}", c as char)).find(free),
        _ => None,
    }
}

/// The list under the name field: (name, what it is), only names that are still free.
pub fn completions(taken: &HashSet<String>, typed: &str) -> Vec<(String, String)> {
    let q = typed.trim().to_ascii_lowercase();
    if q.is_empty() {
        return vec![];
    }
    let mut out: Vec<(String, String)> = ["siren", "extra", "misc"].iter().filter(|f| f.starts_with(&q) || **f == q.trim_end_matches('_')).filter_map(|f| Some((next_free(taken, f)?, format!("next free {f}")))).collect();
    let mut pal: Vec<_> = upfit_rage::validate::rig::palette().bones.iter().filter(|b| b.name.contains(&q) && !taken.contains(&b.name) && upfit_rage::validate::rig::name_problem(&b.name).is_none()).collect();
    pal.sort_by(|a, b| (!a.name.starts_with(&q), !a.required).cmp(&(!b.name.starts_with(&q), !b.required)).then(b.car_share.total_cmp(&a.car_share)));
    for b in pal {
        if !out.iter().any(|o| o.0 == b.name) {
            out.push((b.name.clone(), format!("{} · {:.0} % of the game's cars", b.role, b.car_share * 100.0)));
        }
    }
    out.truncate(40);
    out
}

/// The name as it is stored (lowercase), or why it cannot be used.
pub fn check_name(taken: &HashSet<String>, raw: &str) -> Result<String, String> {
    let n = raw.trim().to_ascii_lowercase();
    if n.is_empty() {
        return Err("Type a name first".into());
    }
    if let Some((msg, fix)) = upfit_rage::validate::rig::name_problem(&n) {
        return Err(match fix {
            Some(f) => format!("{msg}. Use {f}"),
            None => msg,
        });
    }
    if taken.contains(&n) {
        return Err(format!("'{n}' already exists: two nodes with one name become one bone"));
    }
    Ok(n)
}

// ------------------------------------------------------------------------------ parent

/// Can nodes hang under `n` and still reach the skeleton? The mesh slots of a compound and
/// collision shapes cannot hold a bone: their part does.
pub fn holder(d: &Scene, mut n: NodeId) -> NodeId {
    while let Some(p) = d.nodes[n].parent {
        let slot = d.nodes[p].kind == NodeKind::Compound && d.nodes[n].lod.is_some();
        if !slot && !d.nodes[n].name.to_ascii_lowercase().contains("[col]") {
            break;
        }
        n = p;
    }
    n
}

/// The selected node, else the chassis, else the vehicle's root, else the top level of the
/// first scene layer in use.
pub fn default_parent(d: &Scene, selected: Option<NodeId>, last: Option<NodeId>) -> Option<NodeId> {
    let n = d.nodes.len();
    if let Some(s) = selected.filter(|&s| s < n) {
        if last == Some(s) {
            return d.nodes[s].parent.or_else(|| crate::tree::top_parent(d, Some(s)));
        }
        return Some(holder(d, s));
    }
    let rig = Rig::build(d);
    let chassis = rig.find("chassis").and_then(|b| rig.bones[b].node).or_else(|| d.nodes.iter().position(|x| x.name.eq_ignore_ascii_case("chassis")));
    let top = crate::tree::top_parent(d, None);
    let root = || {
        let kids: &[usize] = top.map_or(&d.roots[..], |t| &d.nodes[t].children[..]);
        kids.iter().copied().find(|&k| d.nodes[k].mesh.is_none() && !crate::tree::is_frame_doc(d, k) && !d.nodes[k].name.eq_ignore_ascii_case("options"))
    };
    chassis.or_else(root).or(top)
}

/// (node, name as the list shows it) of everything a dummy can hang under.
fn parents(d: &Scene) -> Vec<(NodeId, String)> {
    let top = crate::tree::top_parent(d, None).map(|t| (t, "top level".to_string()));
    let own = (0..d.nodes.len()).filter(|&i| !crate::tree::is_frame_doc(d, i) && holder(d, i) == i).map(|i| (i, d.nodes[i].name.clone()));
    top.into_iter().chain(own).collect()
}

fn parent_name(d: &Scene, p: Option<NodeId>) -> String {
    p.filter(|&p| p < d.nodes.len()).map_or("top level".into(), |p| crate::tree::parent_text(d, p))
}

// ------------------------------------------------------------------------------ making one

/// Local transform of a dummy at document point `at`, turned like its parent.
pub fn local_at(d: &Scene, parent: Option<NodeId>, at: Vec3) -> Mat4 {
    edit_rig::local_like_parent(d, parent, at)
}

/// Add the dummy (one undo step) and select it. The one way in for the tool, the hierarchy menu
/// and the Rig panel; `name` has passed [`check_name`].
pub fn insert(st: &mut State, name: &str, parent: Option<NodeId>, local: Mat4, how: &str) -> bool {
    let Some(d) = doc(st) else {
        st.status = "Dummy: open a model or project (GLB previews are read-only)".into();
        return false;
    };
    // a node at the top level still belongs to a scene layer
    let parent = parent.or_else(|| crate::tree::top_parent(d, None));
    let e = edit_rig::add_dummy(d, name, parent, local);
    let (idx, under) = (d.nodes.len(), parent_name(d, parent));
    if !st.apply_edit(e, None) {
        return false;
    }
    st.selection.mode = SelectMode::Object;
    st.selection.clear();
    st.selection.nodes = vec![idx];
    st.select(Some(idx), true);
    st.selection_changed();
    st.recompute_masks();
    st.create.dummy.last = Some(idx);
    let exported = doc(st).is_some_and(|d| Rig::build(d).find(name).is_some());
    st.status = format!("Added dummy {name} under {under}{how}{}", if exported { "" } else { ". It is outside the vehicle, so it is not exported" });
    st.create.log.push(st.status.clone());
    true
}

/// Open the name field. `at` = view-space point (`None` = the parent's origin).
pub fn begin(st: &mut State, at: Option<Vec3>, anchor: Pos2, parent: Option<NodeId>) {
    let Some(d) = doc(st) else {
        st.status = "Dummy: open a model or project (GLB previews are read-only)".into();
        return;
    };
    // the field is open already: the click only moves the point
    if at.is_some() && st.create.dummy.pending.as_ref().is_some_and(|p| p.at.is_some()) {
        let p = st.create.dummy.pending.as_mut().unwrap();
        p.at = at;
        p.anchor = anchor;
        p.focus = Some(false);
        return;
    }
    let parent = parent.map(|p| holder(d, p)).or_else(|| default_parent(d, st.selected, st.create.dummy.last));
    let name = default_name(&taken(d));
    st.create.dummy.pending = Some(Pending { at, anchor, name, typed: false, parent, row: None, focus: Some(true), error: None });
    st.status = "Dummy: type its name, Enter adds it, Esc cancels".into();
}

pub fn cancel(st: &mut State) -> bool {
    let was = st.create.dummy.pending.take().is_some();
    if was {
        st.status = "Dummy cancelled, nothing was added".into();
    }
    was
}

fn confirm(st: &mut State) {
    let Some(d) = doc(st) else { return };
    let Some(p) = st.create.dummy.pending.as_ref() else { return };
    let taken = taken(d);
    let typed = p.name.trim().to_ascii_lowercase();
    let list = if p.typed { completions(&taken, &typed) } else { vec![] };
    // a row picked with the arrows, else "siren" and the like = the next free one, else as typed
    let name = p.row.and_then(|r| list.get(r)).map(|r| r.0.clone()).or_else(|| next_free(&taken, &typed)).unwrap_or(typed);
    let parent = p.parent.filter(|&n| n < d.nodes.len());
    let name = match check_name(&taken, &name) {
        Ok(n) => n,
        Err(e) => {
            st.status = format!("Dummy: {e}");
            let p = st.create.dummy.pending.as_mut().unwrap();
            p.error = Some(e);
            p.focus = Some(false);
            return;
        }
    };
    let (local, how) = match p.at {
        Some(at) => {
            let s = crate::axes::show(at);
            (local_at(d, parent, flip(st, at)), format!(" at {:.3}, {:.3}, {:.3}", s.x, s.y, s.z))
        }
        None => (Mat4::IDENTITY, " at its origin".into()),
    };
    let tool = st.create.tool == Some(Tool::Dummy);
    if insert(st, &name, parent, local, &how) {
        st.create.dummy.pending = None;
        if tool {
            st.status.push_str(" (click for the next one, Esc ends the tool)");
        }
    }
}

// ------------------------------------------------------------------------------ input

/// Keys of the open name field. First in the frame: egui takes the focus away on Esc before any
/// widget runs, and the other tools would then read the key as theirs.
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if st.create.dummy.pending.is_none() || egui::Popup::is_any_open(ctx) || st.ws.search.on {
        return;
    }
    let take = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    if take(Key::Escape) {
        cancel(st);
        ctx.memory_mut(|m| m.stop_text_input());
        return;
    }
    if take(Key::Enter) {
        confirm(st);
        if st.create.dummy.pending.is_none() {
            ctx.memory_mut(|m| m.stop_text_input());
        }
        return;
    }
    let (up, down, tab) = (take(Key::ArrowUp), take(Key::ArrowDown), take(Key::Tab));
    if !(up || down || tab) {
        return;
    }
    let list = match (doc(st), st.create.dummy.pending.as_ref()) {
        (Some(d), Some(p)) if p.typed => completions(&taken(d), &p.name),
        _ => vec![],
    };
    let p = st.create.dummy.pending.as_mut().unwrap();
    p.focus = Some(false);
    if list.is_empty() {
        return;
    }
    if tab {
        p.name = list[p.row.unwrap_or(0).min(list.len() - 1)].0.clone();
        p.row = None;
        p.typed = false;
    } else if down {
        p.row = Some(p.row.map_or(0, |r| (r + 1).min(list.len() - 1)));
    } else {
        p.row = p.row.and_then(|r| r.checked_sub(1));
    }
}

/// A click (or the start of a drag) in pane `i` with the tool on.
pub fn view_click(st: &mut State, i: usize, pos: Pos2) {
    match crate::create_ui::place(st, i, pos) {
        Some(at) => begin(st, Some(at), pos, None),
        None => st.status = "Dummy: this view looks along the ground; click in a view that sees it".into(),
    }
}

// ------------------------------------------------------------------------------ drawing

pub fn window(st: &mut State, ctx: &egui::Context) {
    let Some(mut p) = st.create.dummy.pending.take() else { return };
    let Some(d) = doc(st) else { return };
    if p.parent.is_some_and(|n| n >= d.nodes.len()) {
        p.parent = default_parent(d, None, None);
    }
    let taken = taken(d);
    let list = if p.typed { completions(&taken, &p.name) } else { vec![] };
    let under = parent_name(d, p.parent);
    let (mut add, mut stop) = (false, false);
    egui::Area::new(egui::Id::unique("dummy_name")).order(egui::Order::Foreground).fade_in(false).constrain(true).fixed_pos(p.anchor + Vec2::new(16.0, 14.0)).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(264.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new(if p.at.is_some() { "New dummy".to_string() } else { format!("New dummy at the origin of {under}") }).size(crate::theme::pt(12.0)).strong().color(STRONG()));
            let id = egui::Id::unique("dummy_name_field");
            let mut out = egui::TextEdit::singleline(&mut p.name).id(id).desired_width(f32::INFINITY).hint_text("name").show(ui);
            let r = out.response.response.clone();
            probe("dummy_name", r.rect);
            if r.changed() {
                p.typed = true;
                p.row = None;
                p.error = None;
            }
            // the field keeps the keyboard unless a list is open
            let lost = !r.has_focus() && !egui::Popup::is_any_open(ui.ctx()) && ui.memory(|m| m.focused().is_none());
            if let Some(all) = p.focus.take().or(lost.then_some(false)) {
                r.request_focus();
                let n = p.name.chars().count();
                let c = |k: usize| egui::text::CCursor::new(k);
                out.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(c(if all { 0 } else { n }), c(n))));
                out.state.store(ui.ctx(), id);
            }
            if let Some(e) = &p.error {
                let r = ui.add(egui::Label::new(RichText::new(e).size(crate::theme::pt(11.0)).color(ORANGE())).wrap());
                probe("dummy_error", r.rect);
            }
            if !list.is_empty() {
                egui::ScrollArea::vertical().id_salt("dummy_names").max_height(132.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (k, (n, about)) in list.iter().enumerate() {
                        let on = p.row == Some(k);
                        let r = ui.add_sized([ui.available_width(), 19.0], egui::Button::new(RichText::new(n).size(crate::theme::pt(12.0))).selected(on).shortcut_text(RichText::new(about).size(crate::theme::pt(10.5)).color(TEXT_FAINT())).frame_when_inactive(false));
                        if ui.is_rect_visible(r.rect) {
                            probe(&format!("dummy_pick_{n}"), r.rect);
                        }
                        if on {
                            r.scroll_to_me(None);
                        }
                        if r.clicked() {
                            p.name = n.clone();
                            p.typed = false;
                            p.row = None;
                            p.error = None;
                            p.focus = Some(false);
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("Parent").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
                let cb = egui::ComboBox::from_id_salt("dummy_parent").selected_text(&under).width(196.0).height(300.0).show_ui(ui, |ui| {
                    for (n, name) in parents(d) {
                        let r = ui.selectable_label(p.parent == Some(n), &name);
                        probe(&format!("dummy_parent_{}", name.replace(' ', "_")), r.rect);
                        if r.clicked() {
                            p.parent = Some(n);
                            // the suggested name is still to be typed over
                            p.focus = Some(!p.typed);
                        }
                    }
                });
                probe("dummy_parent", cb.response.rect);
            });
            if let Some(at) = p.at {
                let s = crate::axes::show(at);
                ui.label(RichText::new(format!("X {:.3}   Y {:.3}   Z {:.3} m", s.x, s.y, s.z)).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            }
            ui.horizontal(|ui| {
                let r = ui.add(egui::Button::new(RichText::new("Add").color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
                probe("dummy_add", r.rect);
                add = r.on_hover_text("Enter").clicked();
                let r = ui.button("Cancel");
                probe("dummy_cancel", r.rect);
                stop = r.on_hover_text("Esc").clicked();
            });
        });
    });
    st.create.dummy.pending = Some(p);
    if add {
        confirm(st);
    } else if stop {
        cancel(st);
    }
}

fn mark(st: &State, p: &egui::Painter, i: usize, w: Mat4, size: f32, ring: Color32, strong: bool) -> Option<Pos2> {
    let o = w.w_axis.truncate();
    let at = crate::views::project(st, i, o)?;
    for (k, c) in crate::theme::axes().into_iter().enumerate() {
        if let Some(e) = crate::views::project(st, i, o + w.col(k).truncate().normalize_or_zero() * size) {
            p.line_segment([at, e], Stroke::new(if strong { 2.0 } else { 1.0 }, if strong { c } else { c.gamma_multiply(0.75) }));
        }
    }
    p.circle_stroke(at, if strong { 4.0 } else { 2.5 }, Stroke::new(if strong { 1.5 } else { 1.0 }, ring));
    Some(at)
}

fn mark_size(st: &State) -> f32 {
    st.scene.as_ref().map_or(0.05, |s| ((s.max - s.min).length() * 0.012).clamp(1e-3, 1.0))
}

/// The point the open name field is about, in every 3D view.
pub fn paint(st: &State, p: &egui::Painter, i: usize) {
    let Some(q) = &st.create.dummy.pending else { return };
    let green = crate::theme::fit(Color32::from_rgb(0x4C, 0xD9, 0x7B));
    let w = match (q.at, q.parent.and_then(|n| st.scene.as_ref()?.nodes.get(n))) {
        (Some(at), _) => Mat4::from_translation(at),
        (None, Some(n)) => n.world,
        _ => Mat4::IDENTITY,
    };
    if let Some(c) = mark(st, p, i, w, mark_size(st) * 1.6, green, true) {
        p.text(c + Vec2::new(8.0, -8.0), egui::Align2::LEFT_BOTTOM, &q.name, FontId::proportional(crate::theme::pt(12.0)), green);
    }
}

/// Small axes on every dummy: the workspace's own choice, else on in the ZModeler, Blender and
/// Upfit presets.
pub fn shows_axes(st: &State) -> bool {
    st.ws.layout.dummy_axes.unwrap_or(matches!(st.ws.preset.as_str(), "zmodeler" | "blender" | "upfit"))
}

/// Dummies while "Bones" is off: the selected one always, every one while the tool is on or where
/// the workspace shows them. A click on a mark selects it when it hits no mesh and no other tool
/// waited for that click.
pub fn marks(st: &mut State, ui: &egui::Ui, i: usize, rect: Rect, resp: &egui::Response) {
    let tool = st.create.tool == Some(Tool::Dummy);
    let all = tool || shows_axes(st);
    let (Some(s), Some(d)) = (st.scene.as_ref(), doc(st)) else { return };
    let plain = |n: usize| d.nodes[n].kind == NodeKind::Dummy && d.nodes[n].mesh.is_none();
    let sel = st.selected.filter(|&n| n < d.nodes.len() && plain(n));
    let list: Vec<usize> = if all { (0..d.nodes.len().min(s.nodes.len())).filter(|&n| plain(n) && st.vis.get(n).copied().unwrap_or(true)).collect() } else { sel.into_iter().collect() };
    let p = ui.painter_at(rect);
    let size = mark_size(st);
    let ring = crate::theme::fit(Color32::from_rgb(0xFF, 0xB4, 0x5A));
    let (mut hits, mut drawn) = (vec![], 0);
    for &n in &list {
        let on = sel == Some(n);
        let Some(at) = mark(st, &p, i, s.nodes[n].world, if on { size * 1.6 } else { size }, if on { ORANGE() } else { ring }, on) else { continue };
        drawn += 1;
        if !rect.contains(at) {
            continue;
        }
        hits.push((n, at));
        // every mark, so a script can click one by name
        probe(&format!("dmark_{}", d.nodes[n].name), Rect::from_center_size(at, Vec2::splat(6.0)));
        if on {
            probe("dummy_mark_selected", Rect::from_center_size(at, Vec2::splat(10.0)));
        }
        if on || resp.hover_pos().is_some_and(|h| h.distance(at) < 8.0) {
            p.text(at + Vec2::new(8.0, -8.0), egui::Align2::LEFT_BOTTOM, &d.nodes[n].name, FontId::proportional(crate::theme::pt(11.5)), if on { STRONG() } else { TEXT() });
        }
    }
    st.create.dummy.drawn.set(drawn);
    if tool || !resp.clicked() || !st.views.click_free || st.selected.is_some() || st.selection.mode.is_sub() || ui.input(|i| i.modifiers.any()) {
        return;
    }
    let near = resp.interact_pointer_pos().and_then(|h| hits.iter().map(|&(n, at)| (n, at.distance(h))).filter(|x| x.1 < 8.0).min_by(|a, b| a.1.total_cmp(&b.1)));
    if let Some((n, _)) = near {
        let name = d.nodes[n].name.clone();
        st.selection.nodes = vec![n];
        st.select(Some(n), true);
        st.selection_changed();
        st.status = format!("Selected {name}");
    }
}

/// `dummydump`: the open field, the dummies of the document, the selected one with its parent and
/// view-space position.
pub fn dump(st: &State) -> String {
    let Some(d) = doc(st) else { return "dummydump: no document".into() };
    let p = st.create.dummy.pending.as_ref().map_or("closed".into(), |p| {
        let list = if p.typed { completions(&taken(d), &p.name) } else { vec![] };
        // does it stand exactly on a vertex of the model?
        let hit = p.at.is_some_and(|a| st.scene.as_ref().is_some_and(|s| s.vertices.iter().any(|v| glam::Vec3::from(v.pos).distance_squared(a) < 1e-10)));
        format!("open name {:?} parent {} at {} on a vertex {hit} error {:?} list [{}]", p.name, parent_name(d, p.parent), p.at.map_or("origin".into(), |a| format!("({:.3}, {:.3}, {:.3})", a.x, a.y, a.z)), p.error, list.iter().take(5).map(|x| x.0.as_str()).collect::<Vec<_>>().join(" "))
    });
    let sel = st.selected.and_then(|n| {
        let x = d.nodes.get(n)?;
        let w = flip(st, d.world_transform(n).w_axis.truncate());
        let mut top = n;
        while let Some(q) = d.nodes[top].parent {
            top = q;
        }
        Some(format!("{:?} {} parent {} at ({:.3}, {:.3}, {:.3}) in {}", x.kind, x.name, x.parent.map_or("-".into(), |q| d.nodes[q].name.clone()), w.x, w.y, w.z, d.nodes[top].name))
    });
    // angle of the selected node against its parent and against the world
    let turned = st.selected.filter(|&n| n < d.nodes.len()).map_or("-".into(), |n| {
        let q = |n: usize| d.world_transform(n).to_scale_rotation_translation().1;
        let up = d.nodes[n].parent.map_or(glam::Quat::IDENTITY, q);
        format!("{:.1} from parent, {:.1} from world", q(n).angle_between(up).to_degrees(), q(n).angle_between(glam::Quat::IDENTITY).to_degrees())
    });
    format!(
        "dummydump: tool {} field {p} | nodes {} dummies {} | selected {} | undo {} ({}) | status {:?} | axes {} | turned {turned}",
        st.create.tool == Some(Tool::Dummy),
        d.nodes.len(),
        d.nodes.iter().filter(|n| n.kind == NodeKind::Dummy).count(),
        sel.unwrap_or("-".into()),
        st.history.undo_depth(),
        st.history.undo_label().unwrap_or_default(),
        st.status,
        st.create.dummy.drawn.get()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use upfit_scene::edit::History;
    use upfit_scene::{LodSlot, Mesh, Node, SubMesh};

    /// Layer 0 > #Root_0 > car > chassis (a mesh) > door; and a compound with an L0 slot.
    fn car() -> Scene {
        let mut d = Scene::default();
        d.materials.push(upfit_scene::Material::named("m"));
        let l = d.add_node(Node::new("Layer 0", NodeKind::Layer), None);
        let r = d.add_node(Node::new("#Root_0", NodeKind::Group), Some(l));
        let car = d.add_node(Node::new("car", NodeKind::Dummy), Some(r));
        let mut ch = Node::new("chassis", NodeKind::Dummy);
        ch.local = Mat4::from_rotation_translation(glam::Quat::from_rotation_y(0.5), Vec3::new(0.0, 0.4, 0.0));
        let ch = d.add_node(ch, Some(car));
        let quad = |k: f32| Mesh { positions: vec![[k, 0.0, 0.0], [k + 1.0, 0.0, 0.0], [k, 1.0, 0.0]], normals: Some(vec![[0.0, 0.0, 1.0]; 3]), uvs: vec![vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]], indices: vec![0, 1, 2], submeshes: vec![SubMesh { material: 0, start: 0, count: 3 }], ..Default::default() };
        let mut body = Node::new("bodyshell", NodeKind::Mesh);
        body.mesh = Some(0);
        d.meshes.push(quad(0.0));
        d.add_node(body, Some(ch));
        let c = d.add_node(Node::new("bonnet", NodeKind::Compound), Some(ch));
        let mut l0 = Node::new("bonnet L0", NodeKind::Mesh);
        l0.mesh = Some(1);
        l0.lod = Some(LodSlot::from_mask(1));
        d.meshes.push(quad(2.0));
        d.add_node(l0, Some(c));
        d
    }

    fn at(d: &Scene, n: &str) -> usize {
        d.nodes.iter().position(|x| x.name == n).unwrap()
    }

    #[test]
    fn default_names_are_free() {
        let mut d = car();
        assert_eq!(default_name(&taken(&d)), "dummy_1");
        d.add_node(Node::new("Dummy_1", NodeKind::Dummy), Some(3));
        d.add_node(Node::new("[dummy_2]", NodeKind::Dummy), Some(3));
        assert_eq!(default_name(&taken(&d)), "dummy_3", "case and ZModeler's brackets do not count");
    }

    #[test]
    fn families_complete_to_the_next_free_number() {
        let mut d = car();
        for n in ["siren1", "siren2", "misc_a", "extra_1", "siren4"] {
            d.add_node(Node::new(n, NodeKind::Dummy), Some(3));
        }
        let t = taken(&d);
        assert_eq!(next_free(&t, "siren").as_deref(), Some("siren3"));
        assert_eq!(next_free(&t, "extra_").as_deref(), Some("extra_2"));
        assert_eq!(next_free(&t, "misc").as_deref(), Some("misc_b"));
        assert_eq!(next_free(&t, "door"), None);
        assert_eq!(completions(&t, "siren")[0].0, "siren3");
        assert_eq!(completions(&t, "MIS")[0].0, "misc_b");
        // extra 10 has the game's own name
        let mut t9 = t.clone();
        t9.extend((1..=9).map(|k| format!("extra_{k}")));
        assert_eq!(next_free(&t9, "extra").as_deref(), Some("extra_ten"));
        let door = completions(&t, "door_ds");
        assert!(door.iter().any(|x| x.0 == "door_dside_f"), "{door:?}");
        assert!(completions(&t, "siren").iter().all(|x| !t.contains(&x.0)), "only free names");
        assert!(completions(&t, "").is_empty());
    }

    #[test]
    fn a_refused_name_says_why() {
        let t = taken(&car());
        assert_eq!(check_name(&t, " Siren7 ").unwrap(), "siren7");
        assert!(check_name(&t, "").unwrap_err().contains("Type a name"));
        assert!(check_name(&t, "siren_3").unwrap_err().contains("Use siren3"));
        assert!(check_name(&t, "extra_10").unwrap_err().contains("extra_ten"));
        assert!(check_name(&t, "roof rack").unwrap_err().contains("letters, digits"));
        assert!(check_name(&t, "Bonnet").unwrap_err().contains("already exists"));
    }

    #[test]
    fn the_parent_is_the_selection_else_the_chassis() {
        let d = car();
        let ch = at(&d, "chassis");
        assert_eq!(default_parent(&d, None, None), Some(ch));
        assert_eq!(default_parent(&d, Some(at(&d, "car")), None), Some(at(&d, "car")));
        // a compound's mesh slot cannot hold a bone: its part does
        assert_eq!(default_parent(&d, Some(at(&d, "bonnet L0")), None), Some(at(&d, "bonnet")));
        // the dummy just made is selected: the next one goes beside it
        assert_eq!(default_parent(&d, Some(at(&d, "bonnet")), Some(at(&d, "bonnet"))), Some(ch));
        // no chassis: the vehicle's root; nothing at all: the layer
        let mut e = d.clone();
        e.nodes[ch].name = "body".into();
        assert_eq!(default_parent(&e, None, None), Some(at(&e, "car")));
        let mut f = Scene::default();
        let l = f.add_node(Node::new("Layer 0", NodeKind::Layer), None);
        let r = f.add_node(Node::new("#Root_0", NodeKind::Group), Some(l));
        assert_eq!(default_parent(&f, None, None), Some(r), "inside the scene layer");
        assert_eq!(default_parent(&Scene::default(), None, None), None);
    }

    #[test]
    fn placed_where_clicked_one_undo_step_inside_the_layer() {
        let mut d = car();
        let n0 = d.nodes.len();
        let p = default_parent(&d, None, None);
        let want = Vec3::new(0.7, 1.2, -0.3);
        let e = edit_rig::add_dummy(&d, "siren1", p, local_at(&d, p, want));
        let mut h = History::new();
        h.apply(&mut d, e).unwrap();
        let w = d.world_transform(n0);
        assert!((w.w_axis.truncate() - want).length() < 1e-5, "{w}");
        let pw = d.world_transform(p.unwrap());
        for k in 0..3 {
            assert!(w.col(k).abs_diff_eq(pw.col(k), 1e-5), "turned like the parent");
        }
        assert!(!w.x_axis.abs_diff_eq(glam::Vec4::X, 0.1), "the parent is turned in this test");
        assert_eq!((h.undo_depth(), d.nodes[n0].kind, d.nodes[n0].parent), (1, NodeKind::Dummy, p));
        let mut top = n0;
        while let Some(q) = d.nodes[top].parent {
            top = q;
        }
        assert_eq!(d.nodes[top].kind, NodeKind::Layer);
        h.undo(&mut d).unwrap();
        assert_eq!(d.nodes.len(), n0);
    }

    /// Exported and read back: the bone is there, under its parent, where it was clicked.
    #[test]
    fn a_new_dummy_is_a_bone_of_the_exported_car() {
        let mut d = car();
        for (name, parent, p) in [("siren1", "chassis", Vec3::new(0.7, 1.2, -0.3)), ("misc_a", "bonnet", Vec3::new(-0.2, 0.9, -1.5)), ("exhaust", "siren1", Vec3::new(0.1, 0.2, 2.0))] {
            let q = Some(at(&d, parent));
            edit_rig::add_dummy(&d, &check_name(&taken(&d), name).unwrap(), q, local_at(&d, q, p)).apply(&mut d).unwrap();
        }
        let out = upfit_export::export_vehicle(&d, &upfit_export::ExportOptions { name: "handmade".into(), ..Default::default() }).unwrap();
        let yft = &out.files.iter().find(|f| f.0 == "handmade.yft").unwrap().1;
        let y = upfit_rage::Yft::read(yft).unwrap();
        let b = y.fragment.drawable.as_ref().unwrap().base.bones().to_vec();
        let world = |mut i: usize| {
            let mut m = Mat4::IDENTITY;
            loop {
                m = Mat4::from_rotation_translation(glam::Quat::from_array(b[i].rotation), Vec3::from(b[i].translation)) * m;
                if b[i].parent < 0 {
                    return m.w_axis.truncate();
                }
                i = b[i].parent as usize;
            }
        };
        for (name, parent, p) in [("siren1", "chassis", Vec3::new(0.7, 1.2, -0.3)), ("misc_a", "bonnet", Vec3::new(-0.2, 0.9, -1.5)), ("exhaust", "siren1", Vec3::new(0.1, 0.2, 2.0))] {
            let i = b.iter().position(|x| x.name == name).unwrap_or_else(|| panic!("{name} is not in the skeleton"));
            assert_eq!(b[b[i].parent as usize].name, parent, "{name}");
            assert!((world(i) - upfit_export::rig::to_gta(p)).length() < 1e-4, "{name}: {} vs {}", world(i), upfit_export::rig::to_gta(p));
        }
    }
}
