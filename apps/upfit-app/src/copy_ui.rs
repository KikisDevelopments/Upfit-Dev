//! Object Copy, mirrored copy, Convert to Dummy / Compound (on the core API:
//! `upfit_mesh::copy`, `upfit_mesh::compound`, `upfit_mesh::axis::convert_to_dummy`).
//!
//! Where a ZModeler user finds it:
//! * **Modify panel, "CREATE ▸ COPY" section** (ZModeler keeps Copy under Create): options
//!   With children, Mirrored copy (axis X / Y / Z, plane through World / the object's axes /
//!   the pivot helper / the parent, mirror axes too, mirror geometry, affect children), a name
//!   for the copy (empty = the core's automatic name, previewed), "Interaction: Move" (the
//!   copy can be dragged right away, ZModeler's Copy option), buttons Copy / Mirrored copy and
//!   Convert to Dummy / Convert to Compound.
//! * **Scene tree right-click menu**: Copy, Copy with children, Mirrored copy X / Y / Z,
//!   Duplicate, Convert to Dummy, Convert to Compound (greyed with the core's reason when it
//!   refuses).
//! * **Keys**: Ctrl+C remembers the selected object, Ctrl+V pastes a copy of it (same place,
//!   then Interaction: Move), Ctrl+D duplicates the selection at once.
//!
//! Every copy / convert is ONE undo step built by the core. The copy is selected (Object
//! level) and revealed in the tree. With "Interaction: Move" the next left drag moves it in
//! the view plane of the pane it starts in (an ortho Front view moves it only across X / Y);
//! Selected mode is respected: SEL on = a drag anywhere moves the copy, SEL off = the drag
//! must start on the copy (elsewhere it is an ordinary rectangle selection and the move offer
//! ends). The move is its own undo step (it merges over the drag). Esc / right-click ends it.

use eframe::egui::{self, Color32, RichText};
use glam::Vec3;
use upfit_mesh::copy::{CopyOptions, CopyOutcome, MirrorSpec};
use upfit_mesh::{MirrorAxis, PlaneBase};

use crate::app::State;
use crate::selection::SelectMode;
use crate::theme::{ORANGE, TEXT_DIM};

/// Where the mirror plane of a mirrored copy sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CopyBase {
    /// world origin, world axes (the car's centre line for X) - ZModeler's default for parts
    #[default]
    World,
    /// through the object's own origin, its axes
    Object,
    /// through the pivot helper (ZModeler's "Base to pivot")
    Pivot,
    /// through the parent's origin, its axes
    Parent,
}

impl CopyBase {
    pub const ALL: [CopyBase; 4] = [CopyBase::World, CopyBase::Object, CopyBase::Pivot, CopyBase::Parent];
    pub fn label(self) -> &'static str {
        match self {
            CopyBase::World => "World",
            CopyBase::Object => "Object axes",
            CopyBase::Pivot => "Pivot helper",
            CopyBase::Parent => "Parent",
        }
    }
    pub fn parse(s: &str) -> Option<CopyBase> {
        match s.trim().to_ascii_lowercase().as_str() {
            "world" => Some(CopyBase::World),
            "object" | "node" => Some(CopyBase::Object),
            "pivot" => Some(CopyBase::Pivot),
            "parent" => Some(CopyBase::Parent),
            _ => None,
        }
    }
}

/// An object drag after a copy (Interaction: Move).
struct MoveDrag {
    node: usize,
    /// drag plane (display space): point + normal (the view direction of the pane)
    origin: Vec3,
    normal: Vec3,
    hit0: Vec3,
    /// the node's world position (document space) at the start
    start: Vec3,
    merge: String,
    delta: Vec3,
}

pub struct CopyUi {
    pub with_children: bool,
    pub mirror_axis: usize,
    pub base: CopyBase,
    /// mirror the copy's axes too (ZModeler "Mirror Matrix")
    pub matrix: bool,
    /// mirror the geometry (ZModeler "Mirror Geometry")
    pub geometry: bool,
    pub affect_children: bool,
    pub name: String,
    /// ZModeler's Copy "Interaction: Move"
    pub interaction_move: bool,
    /// Ctrl+C: (node, name) remembered for Ctrl+V
    pub clipboard: Option<(usize, String)>,
    /// the copy that the next drag moves
    pub move_armed: Option<usize>,
    drag: Option<MoveDrag>,
    /// last refusal from the core (shown red in the panel)
    pub refusal: Option<String>,
    pub last: String,
    pub log: Vec<String>,
    /// cost of the last copy: core ms, apply + refresh ms
    pub timing: (f64, f64),
    /// (node, undo depth, redo depth, node count) -> refusal reasons
    refuse_cache: Option<((usize, usize, usize, usize), (Option<String>, Option<String>))>,
    /// scene-tree node whose right-click menu was opened last
    pub menu_node: Option<usize>,
    /// undo depth right after the copy (another edit / undo ends the Move offer)
    armed_depth: usize,
    /// phases of the last applied edit (set by `State::apply_edit`)
    pub phases: String,
    /// phases of the last document refresh (`State::after_doc_change`)
    pub refresh_phases: String,
}

impl Default for CopyUi {
    fn default() -> Self {
        CopyUi {
            with_children: true,
            mirror_axis: 0,
            base: CopyBase::World,
            matrix: true,
            geometry: true,
            affect_children: true,
            name: String::new(),
            interaction_move: true,
            clipboard: None,
            move_armed: None,
            drag: None,
            refusal: None,
            last: String::new(),
            log: Vec::new(),
            timing: (0.0, 0.0),
            refuse_cache: None,
            menu_node: None,
            armed_depth: 0,
            phases: String::new(),
            refresh_phases: String::new(),
        }
    }
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// The object a copy / convert works on: the primary object selection, else the tree's.
pub fn target(st: &State) -> Option<usize> {
    st.selection.primary_node().filter(|_| st.selection.mode == SelectMode::Object).or(st.selected)
}

fn mirror_spec(st: &State) -> MirrorSpec {
    let base = match st.copy.base {
        CopyBase::World => PlaneBase::World,
        CopyBase::Object => PlaneBase::NodeOrigin,
        CopyBase::Pivot => PlaneBase::WorldAt(crate::pivot_helper::doc_point(st)),
        CopyBase::Parent => PlaneBase::ParentOrigin,
    };
    MirrorSpec { axis: [MirrorAxis::X, MirrorAxis::Y, MirrorAxis::Z][st.copy.mirror_axis.min(2)], base, geometry: st.copy.geometry, matrix: st.copy.matrix, affect_children: st.copy.affect_children }
}

fn options(st: &State, mirrored: bool, with_children: bool) -> CopyOptions {
    let name = st.copy.name.trim();
    CopyOptions { with_children, name: (!name.is_empty()).then(|| name.to_string()), mirror: mirrored.then(|| mirror_spec(st)), ..Default::default() }
}

/// Name the core would give the copy (panel preview).
pub fn preview_name(st: &State, node: usize, mirrored: bool) -> Option<String> {
    let d = doc(st)?;
    let n = d.nodes.get(node)?;
    let name = st.copy.name.trim();
    if !name.is_empty() {
        return Some(name.to_string());
    }
    Some(upfit_mesh::copy::copy_name(d, &n.name, mirrored, &Default::default()))
}

/// Copy `node` (one undo step); select the copy and offer Interaction: Move.
pub fn copy(st: &mut State, node: usize, mirrored: bool, with_children: bool) -> bool {
    if crate::modify_panel::busy(st) {
        st.status = "Copy: wait for the running mesh operation".into();
        return false;
    }
    let opts = options(st, mirrored, with_children);
    let Some(d) = doc(st) else {
        st.status = "Copy: open a model or project (GLB previews are read-only)".into();
        return false;
    };
    let src = d.nodes.get(node).map(|n| n.name.clone()).unwrap_or_default();
    let n_before = d.nodes.len();
    let t0 = std::time::Instant::now();
    let r = if mirrored { upfit_mesh::copy::mirrored_copy(d, node, &opts) } else { upfit_mesh::copy::copy_node(d, node, &opts) };
    let core_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let out: CopyOutcome = match r {
        Ok(o) => o,
        Err(e) => {
            let what = if mirrored { "Mirrored copy" } else { "Copy" };
            let msg = format!("{what} of {src} refused: {e}");
            st.copy.refusal = Some(msg.clone());
            st.copy.log.push(msg.clone());
            st.status = msg;
            return false;
        }
    };
    st.copy.refusal = None;
    let merge = format!("copy-{}-{}", out.top, st.history.undo_depth());
    let t1 = std::time::Instant::now();
    if !st.apply_edit(out.edit.clone(), None) {
        st.copy.refusal = Some(st.status.clone());
        return false;
    }
    let apply_ms = t1.elapsed().as_secs_f64() * 1000.0;
    st.copy.timing = (core_ms, apply_ms);
    if let Some(l) = st.lods.log.last().filter(|l| l.contains("re-flatten")) {
        st.copy.log.push(format!("refresh: {l}; apply phases {}; refresh phases {}", st.copy.phases, st.copy.refresh_phases));
    }
    let top = out.top;
    let n_after = doc(st).map(|d| d.nodes.len()).unwrap_or(0);
    let top_name = doc(st).and_then(|d| d.nodes.get(top)).map(|n| n.name.clone()).unwrap_or_default();
    // the copy is the selection (Object level), revealed in the tree
    st.selection.mode = SelectMode::Object;
    st.selection.clear();
    st.selection.nodes = vec![top];
    st.select(Some(top), true);
    st.selection_changed();
    st.recompute_masks();
    let kind = if mirrored { "Mirrored copy" } else { "Copy" };
    let mut msg = format!("{kind}: {src} -> {top_name} ({} node(s), {} -> {} in the scene): one undo step", out.nodes.len(), n_before, n_after);
    if st.copy.interaction_move {
        st.copy.move_armed = Some(top);
        st.copy.armed_depth = st.history.undo_depth();
        st.copy.drag = None;
        msg += if st.selmode.on { " · drag anywhere in a view to move it (Esc ends)" } else { " · drag the copy in a view to move it (Esc ends)" };
    }
    let _ = merge;
    for n in &out.notes {
        st.copy.log.push(format!("note: {n}"));
    }
    st.copy.last = format!("{msg}; names {:?}; meshes added {}; core {core_ms:.1} ms, apply + refresh {apply_ms:.1} ms", out.names.iter().take(6).collect::<Vec<_>>(), out.meshes_added.len());
    st.copy.log.push(st.copy.last.clone());
    st.status = msg;
    true
}

/// Mirror the object itself (the core had it before the app; only the CLI used it):
/// axis, plane and what goes along come from the Modify panel's COPY group. One undo step.
pub fn mirror_in_place(st: &mut State, node: usize) -> bool {
    if crate::modify_panel::busy(st) {
        st.status = "Mirror object: wait for the running mesh operation".into();
        return false;
    }
    let spec = mirror_spec(st);
    let Some(d) = doc(st) else {
        st.status = "Mirror object: open a model or project (GLB previews are read-only)".into();
        return false;
    };
    let Some(name) = d.nodes.get(node).map(|n| n.name.clone()) else { return false };
    let r = upfit_mesh::copy::mirror_object(d, node, &spec);
    let kids = st.scene.as_ref().map(|s| s.subtree(node).len().saturating_sub(1)).unwrap_or(0);
    let axis = crate::axes::letters().iter().find(|x| x.0 == st.copy.mirror_axis).map(|x| x.1).unwrap_or("X");
    let refuse = |st: &mut State, m: String| {
        st.copy.refusal = Some(m.clone());
        st.copy.log.push(m.clone());
        st.status = m;
        false
    };
    match r {
        Err(e) => refuse(st, format!("Mirror {name} refused: {e}")),
        Ok(None) => refuse(st, format!("Mirror {name}: switch on 'Mirror geometry' or 'Mirror axes too' (Modify panel, COPY)")),
        Ok(Some(e)) => {
            if !st.apply_edit(e, None) {
                return refuse(st, st.status.clone());
            }
            st.copy.refusal = None;
            let with = match (kids, st.copy.affect_children) {
                (0, _) => String::new(),
                (n, true) => format!(" with its {n} children"),
                (n, false) => format!(", its {n} children stay"),
            };
            let m = format!("Mirrored {name}{with} across {axis}, plane through {} (one undo step)", st.copy.base.label());
            st.copy.last = m.clone();
            st.copy.log.push(m.clone());
            st.status = m;
            true
        }
    }
}

/// Convert to Dummy (the rules of the core); shows the core's refusal as is.
pub fn convert_dummy(st: &mut State, node: usize) -> bool {
    let Some(d) = doc(st) else { return false };
    let name = d.nodes.get(node).map(|n| n.name.clone()).unwrap_or_default();
    match upfit_mesh::axis::convert_to_dummy(d, node, Default::default()) {
        Ok(e) => {
            if st.apply_edit(e, None) {
                st.copy.refusal = None;
                st.status = format!("Convert to Dummy: {name}: one undo step");
                st.copy.log.push(st.status.clone());
                true
            } else {
                false
            }
        }
        Err(e) => {
            // a shared shape gets the "make this one unique and continue" dialog
            st.inst.pending = Some(crate::instance_ui::Retry::ConvertDummy(node));
            if crate::instance_ui::refused(st, "Convert to Dummy", &e) {
                return false;
            }
            let msg = format!("Convert to Dummy refused: {e}");
            st.copy.refusal = Some(msg.clone());
            st.copy.log.push(msg.clone());
            st.status = msg;
            false
        }
    }
}

pub fn convert_compound(st: &mut State, node: usize) -> bool {
    let Some(d) = doc(st) else { return false };
    let name = d.nodes.get(node).map(|n| n.name.clone()).unwrap_or_default();
    let plan = upfit_mesh::compound::plan_compound(d, node, &Default::default());
    match plan.and_then(|p| upfit_mesh::compound::convert_to_compound(d, node, &Default::default()).map(|e| (p, e))) {
        Ok((p, e)) => {
            if st.apply_edit(e, None) {
                st.copy.refusal = None;
                st.status = format!("Convert to Compound: {name} -> part {} with {} slot(s): one undo step", p.name, p.slots.len());
                st.copy.log.push(st.status.clone());
                if doc(st).is_some_and(|d| p.part < d.nodes.len()) {
                    st.select(Some(p.part), true);
                }
                true
            } else {
                false
            }
        }
        Err(e) => {
            let msg = format!("Convert to Compound refused: {e}");
            st.copy.refusal = Some(msg.clone());
            st.copy.log.push(msg.clone());
            st.status = msg;
            false
        }
    }
}

/// Why Convert to Dummy / Compound would be refused for `node` (None = allowed); cached per
/// node and document revision (the dummy check builds the edit).
pub fn refusals(st: &mut State, node: usize) -> (Option<String>, Option<String>) {
    let key = (node, st.history.undo_depth(), st.history.redo_depth(), doc(st).map(|d| d.nodes.len()).unwrap_or(0));
    if let Some((k, r)) = &st.copy.refuse_cache {
        if *k == key {
            return r.clone();
        }
    }
    let r = {
        let Some(d) = doc(st) else { return (Some("no editable document".into()), Some("no editable document".into())) };
        let dummy = upfit_mesh::axis::convert_to_dummy(d, node, Default::default()).err().map(|e| e.to_string());
        let comp = upfit_mesh::compound::plan_compound(d, node, &Default::default()).err().map(|e| e.to_string());
        (dummy, comp)
    };
    st.copy.refuse_cache = Some((key, r.clone()));
    r
}

// ------------------------------------------------------------------------------ keys

/// Ctrl+C / Ctrl+V / Ctrl+D (Object level or a tree selection); Esc ends Interaction: Move.
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() || doc(st).is_none() {
        return;
    }
    if st.copy.move_armed.is_some() && ctx.input_mut(|i| crate::keys::take(i, "cancel")) {
        end_move(st, "Esc");
        return;
    }
    let (c, v, d) = ctx.input_mut(|i| (crate::keys::take(i, "edit.copy"), crate::keys::take(i, "edit.paste"), crate::keys::take(i, "edit.duplicate_object")));
    let tgt = target(st);
    if c {
        match tgt.and_then(|n| doc(st).and_then(|d| d.nodes.get(n)).map(|x| (n, x.name.clone()))) {
            Some((n, name)) => {
                st.status = crate::keys::words(format!("Copied {name} to the clipboard: Ctrl+V pastes a copy"));
                // with an empty clipboard egui reports no Ctrl+V at all
                ctx.copy_text(name.clone());
                st.copy.clipboard = Some((n, name));
            }
            None => st.status = crate::keys::words("Ctrl+C: select an object first"),
        }
    }
    if v {
        paste(st);
    }
    if d {
        match tgt {
            Some(n) => {
                let wc = st.copy.with_children;
                copy(st, n, false, wc);
            }
            None => st.status = crate::keys::words("Ctrl+D: select an object first"),
        }
    }
}

/// Ctrl+V (and the view menu's Paste): paste a copy of the remembered object.
pub fn paste(st: &mut State) {
    // the clipboard holds a node index: find it again by name if the scene changed
    let clip = st.copy.clipboard.clone().and_then(|(n, name)| {
        let d = doc(st)?;
        if d.nodes.get(n).is_some_and(|x| x.name == name) {
            Some(n)
        } else {
            d.nodes.iter().position(|x| x.name == name)
        }
    });
    match clip {
        Some(n) => {
            let wc = st.copy.with_children;
            copy(st, n, false, wc);
        }
        None => st.status = crate::keys::words("Ctrl+V: nothing copied (Ctrl+C on an object first)"),
    }
}

fn end_move(st: &mut State, why: &str) {
    if st.copy.move_armed.take().is_some() {
        st.copy.drag = None;
        st.status = format!("Copy: move ended ({why})");
    }
}

// ------------------------------------------------------------------------------ viewport

fn plane_hit(o: Vec3, d: Vec3, p0: Vec3, n: Vec3) -> Option<Vec3> {
    let den = d.dot(n);
    if den.abs() < 1e-8 {
        return None;
    }
    Some(o + d * ((p0 - o).dot(n) / den))
}

fn ray(st: &State, p: egui::Pos2) -> (Vec3, Vec3) {
    let r = st.viewport_rect;
    let nx = (p.x - r.left()) / r.width() * 2.0 - 1.0;
    let ny = 1.0 - (p.y - r.top()) / r.height() * 2.0;
    st.cam.ray(nx, ny, r.width() / r.height().max(1.0))
}

/// Interaction: Move after a copy (active pane, before picking / rectangles). Returns true
/// while it owns the pointer.
pub fn input(st: &mut State, ui: &egui::Ui, resp: &egui::Response) -> bool {
    let Some(top) = st.copy.move_armed else { return false };
    // undo / redo / another edit since the copy: the offer is stale
    if st.copy.drag.is_none() && st.history.undo_depth() != st.copy.armed_depth {
        st.copy.move_armed = None;
        return false;
    }
    if resp.secondary_clicked() {
        end_move(st, "right-click");
        return false;
    }
    let (pressed, down, alt, origin) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.modifiers.alt, i.pointer.press_origin()));
    if st.copy.drag.is_none() {
        if !(pressed && !alt) {
            return false;
        }
        let Some(p) = origin.filter(|p| st.viewport_rect.contains(*p)) else { return false };
        let (o, d) = ray(st, p);
        // Selected mode: on = anywhere moves the copy, off = the press must hit the copy
        let on_copy = st.scene.as_ref().and_then(|s| s.pick_face(o, d, &st.vis).map(|(di, _, _)| s.draws[di].node)).is_some_and(|n| st.scene.as_ref().is_some_and(|s| s.subtree(top).contains(&n)));
        if !st.selmode.on && !on_copy {
            end_move(st, "the drag started off the copy");
            return false;
        }
        let Some(s) = st.scene.as_ref() else { return false };
        let Some(dd) = s.doc.as_ref() else { return false };
        let Some(node) = s.nodes.get(top) else { return false };
        let pivot = node.world.w_axis.truncate();
        let normal = st.cam.forward();
        let Some(h) = plane_hit(o, d, pivot, normal) else { return false };
        let start = dd.world_transform(top).w_axis.truncate();
        st.copy.drag = Some(MoveDrag { node: top, origin: pivot, normal, hit0: h, start, merge: format!("copy-move-{top}-{}", st.history.undo_depth()), delta: Vec3::ZERO });
        return true;
    }
    if down {
        let p = ui.input(|i| i.pointer.interact_pos());
        if let Some(p) = p {
            let (o, d) = ray(st, p);
            let (orig, n, hit0, start, node, merge) = {
                let m = st.copy.drag.as_ref().unwrap();
                (m.origin, m.normal, m.hit0, m.start, m.node, m.merge.clone())
            };
            if let Some(h) = plane_hit(o, d, orig, n) {
                let delta = h - hit0;
                let moved = st.copy.drag.as_ref().is_some_and(|m| (m.delta - delta).length() > 1e-6);
                if moved {
                    let mut dd = delta;
                    if doc(st).is_some_and(|x| x.space == upfit_scene::Space::ZModeler) {
                        dd.x = -dd.x; // display space mirrors ZModeler's X
                    }
                    if let Some(d0) = doc(st) {
                        let e = upfit_scene::edit_rig::set_world_position(d0, node, start + dd);
                        st.apply_edit(e, Some(merge));
                    }
                    if let Some(m) = st.copy.drag.as_mut() {
                        m.delta = delta;
                    }
                }
            }
        }
        return true;
    }
    // released: one Move step done, the offer ends
    if let Some(m) = st.copy.drag.take() {
        st.copy.move_armed = None;
        let name = doc(st).and_then(|d| d.nodes.get(m.node)).map(|n| n.name.clone()).unwrap_or_default();
        let by = crate::axes::show(m.delta);
        st.status = format!("Moved {name} by ({:.3}, {:.3}, {:.3}) m (display axes): one undo step", by.x, by.y, by.z);
        st.copy.last = st.status.clone();
        st.copy.log.push(st.status.clone());
    }
    true
}

// ------------------------------------------------------------------------------ panel

/// Modify panel section "CREATE ▸ COPY".
pub fn section(st: &mut State, ui: &mut egui::Ui) {
    let Some(node) = target(st) else {
        (|ui: &mut egui::Ui| {
            ui.label(RichText::new("Select an object (Object level or the Scene tree) to copy or convert it.").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
        })(ui);
        return;
    };
    let name = doc(st).and_then(|d| d.nodes.get(node)).map(|n| n.name.clone()).unwrap_or_default();
    (|ui: &mut egui::Ui| {
        ui.label(RichText::new(format!("Object: {name}")).size(crate::theme::pt(11.0)).color(crate::theme::SEL_TEXT()));
        ui.horizontal_wrapped(|ui| {
            let r = ui.checkbox(&mut st.copy.with_children, RichText::new("With children").size(crate::theme::pt(11.0)));
            crate::ui_script::probe("copy_with_children", r.rect);
            let r = ui.checkbox(&mut st.copy.interaction_move, RichText::new("Interaction: Move").size(crate::theme::pt(11.0))).on_hover_text("After the copy, the next drag in a view moves it (ZModeler's Copy option). Selected mode on: drag anywhere; off: drag the copy itself.");
            crate::ui_script::probe("copy_interaction_move", r.rect);
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").size(crate::theme::pt(11.0)));
            let auto = preview_name(st, node, false).unwrap_or_default();
            let auto_m = preview_name(st, node, true).unwrap_or_default();
            let r = ui.add_sized([150.0, 18.0], egui::TextEdit::singleline(&mut st.copy.name).hint_text(auto.clone()).font(egui::TextStyle::Small)).on_hover_text(format!("Empty = automatic name: Copy -> {auto}, Mirrored copy -> {auto_m}"));
            crate::ui_script::probe("copy_name", r.rect);
        });
        ui.horizontal(|ui| {
            let b = ui.add(egui::Button::new(RichText::new("Copy").size(crate::theme::pt(11.5)).color(crate::theme::STRONG())).fill(crate::theme::soft(0.7))).on_hover_text(crate::keys::words("Create ▸ Copy (Ctrl+D; Ctrl+C / Ctrl+V)"));
            crate::ui_script::probe("copy_do", b.rect);
            if b.clicked() {
                let wc = st.copy.with_children;
                copy(st, node, false, wc);
            }
            let b = ui.add(egui::Button::new(RichText::new("Mirrored copy").size(crate::theme::pt(11.5)).color(crate::theme::STRONG())).fill(crate::theme::soft(0.5))).on_hover_text("Copy and mirror in one undo step (left part -> right part, names follow)");
            crate::ui_script::probe("copy_mirrored", b.rect);
            if b.clicked() {
                let wc = st.copy.with_children;
                copy(st, node, true, wc);
            }
            let b = ui.button(RichText::new("Mirror object").size(crate::theme::pt(11.5)));
            crate::ui_script::probe("mirror_object", b.rect);
            if crate::icons::tip(b, "object.mirror", None).clicked() {
                mirror_in_place(st, node);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Mirror").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            for (k, a) in crate::axes::letters() {
                let r = ui.selectable_label(st.copy.mirror_axis == k, RichText::new(a).size(crate::theme::pt(11.0)));
                crate::ui_script::probe(&format!("copy_axis_{}", a.to_ascii_lowercase()), r.rect);
                if r.clicked() {
                    st.copy.mirror_axis = k;
                }
            }
            ui.label(RichText::new("plane through").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            egui::ComboBox::from_id_salt("copy_base").selected_text(RichText::new(st.copy.base.label()).size(crate::theme::pt(11.0))).width(92.0).show_ui(ui, |ui| {
                for b in CopyBase::ALL {
                    ui.selectable_value(&mut st.copy.base, b, b.label());
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            let r = ui.checkbox(&mut st.copy.matrix, RichText::new("Mirror axes too").size(crate::theme::pt(11.0))).on_hover_text("ZModeler's Mirror Matrix: the copy's local axes go to their mirror place");
            crate::ui_script::probe("copy_mirror_axes", r.rect);
            ui.checkbox(&mut st.copy.geometry, RichText::new("Mirror geometry").size(crate::theme::pt(11.0)));
            let r = ui.checkbox(&mut st.copy.affect_children, RichText::new("Affect children").size(crate::theme::pt(11.0)));
            crate::ui_script::probe("copy_affect_children", r.rect);
        });
        ui.horizontal(|ui| {
            let (dummy, comp) = refusals(st, node);
            let b = ui.add_enabled(dummy.is_none(), egui::Button::new(RichText::new("Convert to Dummy").size(crate::theme::pt(11.0))));
            crate::ui_script::probe("convert_dummy", b.rect);
            let b = match &dummy {
                Some(r) => b.on_disabled_hover_text(format!("Not available: {r}")),
                None => b.on_hover_text("The mesh moves to a child <name>_mesh; the node becomes a dummy (siren recipe)"),
            };
            if b.clicked() {
                convert_dummy(st, node);
            }
            let b = ui.add_enabled(comp.is_none(), egui::Button::new(RichText::new("Convert to Compound").size(crate::theme::pt(11.0))));
            crate::ui_script::probe("convert_compound", b.rect);
            let b = match &comp {
                Some(r) => b.on_disabled_hover_text(format!("Not available: {r}")),
                None => b.on_hover_text("Make a compound part: the mesh becomes its L0 slot (the other half of the siren recipe)"),
            };
            if b.clicked() {
                convert_compound(st, node);
            }
        });
        if let Some(r) = &st.copy.refusal {
            ui.label(RichText::new(r).size(crate::theme::pt(11.0)).color(crate::theme::fit(Color32::from_rgb(0xFF, 0x6B, 0x6B))));
        }
        if let Some(n) = st.copy.move_armed {
            let nm = doc(st).and_then(|d| d.nodes.get(n)).map(|x| x.name.clone()).unwrap_or_default();
            ui.label(RichText::new(format!("MOVE: drag {nm} in a view (Esc / right-click ends)")).size(crate::theme::pt(11.0)).color(ORANGE()));
        }
    })(ui);
}

/// What a scene-tree context menu asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TreeAction {
    Copy { children: bool },
    Mirrored { axis: usize },
    /// the object itself
    MirrorObject { axis: usize, children: bool },
    Dummy,
    Compound,
    /// Surface ▸ Mapping ▸ Edit UV
    EditUv,
    /// open the Number sirens window
    NumberSirens,
}

// the scene tree's menu body is `view_menu::tree_menu` (same entries and probes,
// in the view menu's order and wording)

pub fn apply_tree_action(st: &mut State, node: usize, a: TreeAction) {
    match a {
        TreeAction::EditUv => {
            crate::uv_editor::open_for(st, Some(node), None);
        }
        TreeAction::NumberSirens => {
            if !st.selection.nodes.contains(&node) {
                st.selection.nodes = vec![node];
                st.select(Some(node), false);
                st.selection_changed();
            }
            crate::siren_number_ui::open(st);
        }
        TreeAction::Copy { children } => {
            copy(st, node, false, children);
        }
        TreeAction::Mirrored { axis } => {
            st.copy.mirror_axis = axis;
            let wc = st.copy.with_children;
            copy(st, node, true, wc);
        }
        TreeAction::MirrorObject { axis, children } => {
            st.copy.mirror_axis = axis;
            st.copy.affect_children = children;
            mirror_in_place(st, node);
        }
        TreeAction::Dummy => {
            convert_dummy(st, node);
        }
        TreeAction::Compound => {
            convert_compound(st, node);
        }
    }
}

// ------------------------------------------------------------------------------ CLI

/// `--copy-node node=NAME[,children][,mirror=x|y|z][,axes=on|off][,base=world|object|pivot|parent][,name=N]`
/// (log-only automation; the panel / menu / keys are the user paths).
pub fn apply_cli(st: &mut State) -> Vec<String> {
    let mut out = Vec::new();
    for spec in st.args.copy_node.clone() {
        let mut node = None;
        let (mut children, mut mirror) = (false, None);
        for part in spec.split(',') {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            match k.trim() {
                "node" => node = doc(st).and_then(|d| d.nodes.iter().position(|n| n.name == v.trim())),
                "children" => children = true,
                "mirror" => mirror = ["x", "y", "z"].iter().position(|a| *a == v.trim().to_ascii_lowercase()),
                "axes" => st.copy.matrix = v.trim() != "off",
                "base" => st.copy.base = CopyBase::parse(v).unwrap_or(st.copy.base),
                "name" => st.copy.name = v.trim().to_string(),
                _ => {}
            }
        }
        match node {
            Some(n) => {
                if let Some(a) = mirror {
                    st.copy.mirror_axis = a;
                }
                let ok = copy(st, n, mirror.is_some(), children);
                out.push(format!("--copy-node {spec}: {}", if ok { st.copy.last.clone() } else { st.status.clone() }));
            }
            None => out.push(format!("--copy-node {spec}: no such node")),
        }
    }
    out
}

pub fn dump(st: &State) -> String {
    let d = doc(st);
    let sel = target(st).and_then(|n| d.and_then(|d| d.nodes.get(n)).map(|x| format!("{n} {}", x.name))).unwrap_or_else(|| "-".into());
    let subtree = target(st).and_then(|n| st.scene.as_ref().map(|s| s.subtree(n).len())).unwrap_or(0);
    let tris = target(st).and_then(|n| st.scene.as_ref().and_then(|s| s.nodes.get(n)).map(|x| x.subtree_tris)).unwrap_or(0);
    let refresh = st.copy.log.iter().rev().find(|l| l.starts_with("refresh:")).cloned().unwrap_or_default();
    format!(
        "copy: target {sel} (subtree {subtree} nodes, {tris} tris); armed move {:?}; last {:?}; refusal {:?}; timing core {:.1} ms apply {:.1} ms; {refresh}",
        st.copy.move_armed,
        st.copy.last,
        st.copy.refusal,
        st.copy.timing.0,
        st.copy.timing.1
    )
}
