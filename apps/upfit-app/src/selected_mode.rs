//! ZModeler's "Selected mode" (SEL) and the viewport tool (Select / Move / Rotate /
//! Scale).
//!
//! * **SEL off** (ZModeler's start-up state, Upfit's default): a tool works on the thing UNDER
//!   THE CURSOR. The hover highlight shows the vertex / edge / face / element that the next click
//!   or drag will touch; no selection is needed and the selection is left alone. A Modify
//!   operation button ARMS a tool: the next click on the mesh applies it to the element under
//!   the cursor (right-click or Esc disarms).
//! * **SEL on**: tools work on the current selection as a whole. With the Move / Rotate /
//!   Scale tool a drag anywhere in the viewport transforms the selection; Modify buttons apply
//!   to the selection at once.
//! * The gizmo handles always act on the selection (they are drawn on it), in both modes.
//! * Tool Select (Q): click selects, drag draws a rectangle, in both modes. Move / Rotate /
//!   Scale (W / E / R) make plain drags transform (SEL off: the element under the cursor when
//!   the drag starts on one, otherwise a rectangle; SEL on: the selection).
//! * The status bar always says in plain words what the next click will do ([`next_click`]).
//! * The choice is remembered in `<config dir>/editor_settings.json` (`UPFIT_CONFIG_DIR`
//!   overrides; scripted runs never write the real file unless that variable is set).

use std::collections::BTreeSet;
use std::path::PathBuf;

use eframe::egui;
use upfit_mesh::SubSelection;

use crate::app::State;
use crate::mesh_gizmo::GMode;
use crate::modify_panel::Op;
use crate::selection::{NodeId, SelectMode, VertMap};
use crate::subsel::Hover;

/// What a plain left drag in the viewport does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tool {
    /// click selects, drag = rectangle (Q)
    #[default]
    Select,
    /// drags transform with the gizmo mode (W / E / R)
    Transform,
}

/// SEL state (owned by `State::selmode`).
pub struct SelModeUi {
    /// Selected mode on = tools act on the selection; off = on what is under the cursor.
    pub on: bool,
    pub tool: Tool,
    /// Modify operation armed while SEL is off (next click applies it under the cursor).
    pub armed: Option<Op>,
    /// the next `modify_panel::run_on` is an under-the-cursor run (selection left alone)
    pub cursor_run: bool,
    /// where the choice is saved (None = do not save: scripted runs without UPFIT_CONFIG_DIR)
    save_to: Option<PathBuf>,
    pub log: Vec<String>,
}

impl Default for SelModeUi {
    fn default() -> Self {
        SelModeUi { on: false, tool: Tool::Select, armed: None, cursor_run: false, save_to: None, log: Vec::new() }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct EditorSettings {
    #[serde(default)]
    selected_mode: bool,
    /// show "Where you left off" when a project opens
    #[serde(default = "yes")]
    left_off_card: bool,
    /// "screen" = the start screen, else the id of the product to open directly
    #[serde(default)]
    start: String,
    /// Discord
    #[serde(default = "yes")]
    presence: bool,
}

fn yes() -> bool {
    true
}

/// `<config dir>/editor_settings.json`.
pub fn settings_path() -> PathBuf {
    upfit_export::game::config_dir().join("editor_settings.json")
}

/// Load the saved choice once at start-up; `--selected-mode on|off` overrides it for this run.
pub fn init(st: &mut State) {
    let scripted = st.args.window_shot.is_some() || st.args.screenshot.is_some() || !st.args.ui_script.is_empty();
    let own_dir = std::env::var_os("UPFIT_CONFIG_DIR").is_some();
    let path = settings_path();
    if !scripted || own_dir {
        if let Some(s) = crate::settings_file::read(&path, "Your editor settings", EditorSettings { selected_mode: st.selmode.on, left_off_card: true, start: String::new(), presence: true }) {
            st.selmode.on = s.selected_mode;
            st.notes.card_on = s.left_off_card;
            st.launcher.start = crate::launcher::Product::parse(&s.start);
            st.presence.on = s.presence;
        }
        st.selmode.save_to = Some(path);
    }
    if let Some(v) = st.args.selected_mode.as_deref() {
        st.selmode.on = matches!(v.to_ascii_lowercase().as_str(), "on" | "1" | "true" | "yes");
    }
}

pub fn save(st: &mut State) {
    let Some(p) = st.selmode.save_to.clone() else { return };
    let s = EditorSettings { selected_mode: st.selmode.on, left_off_card: st.notes.card_on, start: st.launcher.start.map_or("screen", |p| p.id()).into(), presence: st.presence.on };
    match crate::settings_file::write(&p, &s) {
        Ok(()) => st.selmode.log.push(format!("saved selected_mode={} to {}", s.selected_mode, p.display())),
        Err(e) => st.selmode.log.push(format!("could not save {}: {e}", p.display())),
    }
}

/// Toggle Selected mode (toolbar button, status bar chip, Space). Turning it ON while an
/// operation is armed applies that operation to the selection right away.
pub fn toggle(st: &mut State) {
    st.selmode.on = !st.selmode.on;
    save(st);
    let armed = st.selmode.armed.take();
    st.status = if st.selmode.on { "Selected mode: on. Tools act on the whole selection.".into() } else { "Selected mode: off. Tools act on what is under the cursor.".into() };
    st.viewport_dirty = true;
    if let (true, Some(op)) = (st.selmode.on, armed) {
        crate::modify_panel::run(st, op);
    }
}

/// Arm `op` (SEL off): the next click on the mesh applies it to the element under the cursor.
pub fn arm(st: &mut State, op: Op) {
    st.selmode.armed = Some(op);
    st.status = format!("{} armed: click the {} to apply it · right-click or Esc cancels · Space applies it to the selection instead", op.label(), target_word(st, op));
}

pub fn disarm(st: &mut State, why: &str) {
    if let Some(op) = st.selmode.armed.take() {
        st.status = format!("{} disarmed ({why})", op.label());
        st.selmode.log.push(st.status.clone());
    }
}

/// Word for what an armed operation will hit at the current level.
fn target_word(st: &State, op: Op) -> &'static str {
    match (st.selection.mode, op) {
        (SelectMode::Object, _) => "object",
        (SelectMode::Vertex, _) => "vertex",
        (SelectMode::Edge, _) => "edge",
        (SelectMode::Polygon, _) => "face",
        (SelectMode::Element, _) => "connected piece",
    }
}

/// Keys: Space toggles Selected mode, Q = Select tool (W / E / R in `mesh_gizmo::keyboard`),
/// Esc disarms an armed operation. Runs after the siren grid (which keeps Space for play /
/// pause while IT has the keyboard) and before the gizmo keys.
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() || st.scene.is_none() {
        return;
    }
    let (space, q, esc) = ctx.input_mut(|i| {
        let space = crate::keys::take(i, "mode.selected");
        let q = crate::keys::take(i, "tool.select");
        let esc = (st.selmode.armed.is_some() || st.pivot.placing) && crate::keys::take(i, "cancel");
        (space, q, esc)
    });
    if space {
        toggle(st);
    }
    if q {
        st.selmode.tool = Tool::Select;
        st.status = "Select tool (Q): click selects, drag draws a rectangle".into();
    }
    if esc {
        if st.pivot.placing {
            st.pivot.placing = false;
            st.status = "Place pivot helper cancelled".into();
        }
        disarm(st, "Esc");
    }
}

/// The element under the cursor as (node, core sub-selection, raw vertices it moves).
pub fn hovered_element(st: &mut State, h: Hover) -> Option<(NodeId, SubSelection, VertMap)> {
    let mode = st.selection.mode;
    let node = match h {
        Hover::Vertex(n, _) | Hover::Edge(n, _) | Hover::Face(n, _) => n,
    };
    let t = crate::subsel::topo(st, node)?;
    let doc = st.scene.as_ref()?.doc.as_ref()?;
    let m = crate::selection::node_mesh(doc, node)?;
    let mut raw: BTreeSet<u32> = BTreeSet::new();
    let sub = match (mode, h) {
        (_, Hover::Vertex(_, v)) => {
            raw.extend(t.copies(v).iter().copied());
            SubSelection::vertices([*t.logical.get(v as usize)?])
        }
        (_, Hover::Edge(_, e)) => {
            for &(a, b) in t.edge_raw.get(e as usize)? {
                raw.extend(t.copies(a).iter().copied());
                raw.extend(t.copies(b).iter().copied());
            }
            SubSelection::edges([e])
        }
        (SelectMode::Element, Hover::Face(_, f)) => {
            let fs = t.element(m, [f]);
            for &g in &fs {
                for &i in &m.indices[g as usize * 3..g as usize * 3 + 3] {
                    raw.extend(t.copies(i).iter().copied());
                }
            }
            SubSelection::faces(fs)
        }
        (_, Hover::Face(_, f)) => {
            for &i in m.indices.get(f as usize * 3..f as usize * 3 + 3)? {
                raw.extend(t.copies(i).iter().copied());
            }
            SubSelection::faces([f])
        }
    };
    let mut vm = VertMap::new();
    vm.insert(node, raw);
    Some((node, sub, vm))
}

/// Viewport click while an operation is armed (SEL off): apply it to the element under the
/// cursor (the selection is not touched). Returns true when the click was consumed.
pub fn armed_click(st: &mut State, pos: egui::Pos2) -> bool {
    let Some(op) = st.selmode.armed else { return false };
    if st.selection.mode == SelectMode::Object {
        // object level: the object under the cursor (Recalculate normals is the one that fits)
        let r = st.viewport_rect;
        let nx = (pos.x - r.left()) / r.width() * 2.0 - 1.0;
        let ny = 1.0 - (pos.y - r.top()) / r.height() * 2.0;
        let (o, d) = st.cam.ray(nx, ny, r.width() / r.height().max(1.0));
        let hit = st.scene.as_ref().and_then(|s| s.pick_face(o, d, &crate::disable::pick_mask(st)).map(|(di, _, _)| s.draws[di].node));
        match hit {
            Some(n) => {
                st.selmode.armed = None;
                st.selmode.cursor_run = true;
                crate::modify_panel::run_on(st, op, vec![(n, SubSelection::new(upfit_mesh::ElementKind::Face))]);
            }
            None => st.status = format!("{}: no object under the cursor (still armed; right-click or Esc cancels)", op.label()),
        }
        return true;
    }
    let Some(h) = crate::subsel::hit(st, pos) else {
        st.status = format!("{}: nothing under the cursor (still armed; right-click or Esc cancels)", op.label());
        return true;
    };
    let Some((n, sub, _)) = hovered_element(st, h) else { return true };
    st.selmode.armed = None;
    st.selmode.log.push(format!("armed {} applied under the cursor: node {n}, {} {:?} element(s)", op.label(), sub.len(), sub.kind));
    st.selmode.cursor_run = true;
    crate::modify_panel::run_on(st, op, vec![(n, sub)]);
    true
}

/// What the next click / drag in the viewport will do, in plain words (status bar).
pub fn next_click(st: &State) -> String {
    if st.scene.as_ref().is_none_or(|s| s.doc.is_none()) {
        return String::new();
    }
    if let Some(p) = st.modify.pick {
        return match p {
            crate::modify_panel::PickFor::Attach => "Next click: the object to merge in (Esc cancels)".into(),
            crate::modify_panel::PickFor::TargetWeld => "Next click: the vertex to weld onto (Esc cancels)".into(),
        };
    }
    if st.gizmo.picking_pivot {
        return "Next click: puts the pivot on the vertex / surface point you click (Esc cancels)".into();
    }
    if let Some(t) = crate::local_axis::pick_text(st) {
        return t;
    }
    if crate::pivot_helper::placing(st) {
        return "Next click: puts the pivot helper on the surface point you click (Esc cancels)".into();
    }
    let lvl = st.selection.mode;
    let what = |plural: bool| -> &'static str {
        match (lvl, plural) {
            (SelectMode::Object, false) => "object",
            (SelectMode::Object, true) => "objects",
            (SelectMode::Vertex, false) => "vertex",
            (SelectMode::Vertex, true) => "vertices",
            (SelectMode::Edge, false) => "edge",
            (SelectMode::Edge, true) => "edges",
            (SelectMode::Polygon, false) => "face",
            (SelectMode::Polygon, true) => "faces",
            (SelectMode::Element, false) => "connected piece",
            (SelectMode::Element, true) => "faces",
        }
    };
    if let Some(op) = st.selmode.armed {
        return format!("Next click: {} the {} under the cursor · right-click / Esc cancels · Space = apply to the selection", op.label().trim_end_matches('…').to_lowercase(), target_word(st, op));
    }
    if crate::local_axis::axis_mode(st) {
        return "Drag the purple gizmo: moves / rotates the object's AXES only, the geometry stays put".into();
    }
    if !lvl.is_sub() {
        return crate::keys::words("Click selects an object · Shift adds · Ctrl removes · drag = rectangle");
    }
    let n = match lvl {
        SelectMode::Vertex => st.sub.counts.0,
        SelectMode::Edge => st.sub.counts.1,
        _ => st.sub.counts.2,
    };
    match (st.selmode.tool, st.selmode.on) {
        (Tool::Select, _) => crate::keys::words(format!("Click selects a {} · drag = rectangle · Shift adds, Ctrl removes · gizmo handles move the selection", what(false))),
        (Tool::Transform, false) => format!("Drag a {} to {} it (selection unchanged) · drag empty space = rectangle · click selects", what(false), verb(st.gizmo.mode)),
        (Tool::Transform, true) if n > 0 => format!("Drag anywhere: {} the {n} selected {}", verb(st.gizmo.mode), what(n != 1)),
        (Tool::Transform, true) => format!("Nothing selected: drag = rectangle to select {} first", what(true)),
    }
}

fn verb(m: GMode) -> &'static str {
    match m {
        GMode::Move => "move",
        GMode::Rotate => "rotate",
        GMode::Scale => "scale",
    }
}

/// Toolbar / status-bar chip text.
pub fn chip_text(st: &State) -> &'static str {
    if st.selmode.on {
        "Selected mode: on"
    } else {
        "Selected mode: off"
    }
}

/// One line for `dump`.
pub fn dump(st: &State) -> String {
    format!("sel-mode {} tool {:?} armed {:?}; next click {:?}", if st.selmode.on { "on" } else { "off" }, st.selmode.tool, st.selmode.armed.map(|o| o.id()), next_click(st))
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_round_trip() {
        let s = super::EditorSettings { selected_mode: true, left_off_card: false, start: "sirens".into(), presence: false };
        let t = serde_json::to_string(&s).unwrap();
        let back: super::EditorSettings = serde_json::from_str(&t).unwrap();
        assert!(back.selected_mode && back.start == "sirens" && !back.presence);
        // an older / empty file keeps the default (off)
        let empty: super::EditorSettings = serde_json::from_str("{}").unwrap();
        assert!(empty.presence && crate::launcher::Product::parse(&empty.start).is_none());
        assert!(!empty.selected_mode && empty.left_off_card && !back.left_off_card);
    }
}
