//! Transforms that follow the mouse without holding a button (Blender's G / R / S / E),
//! and the same machinery for dragging whole objects with the Move / Rotate tool (ZModeler).
//!
//! While one runs it owns the keyboard and the pointer over the views: X / Y / Z keep it to an
//! axis (Shift = the plane without that axis), digits type an exact value, Enter / left click
//! confirms, Esc / right click cancels. One undo step; a cancelled one leaves none.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke};
use glam::{Mat4, Vec3};

use crate::app::State;
use crate::keys;
use crate::mesh_gizmo::{self, GMode, ModalDrag, ModalIn};
use crate::selection::NodeId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Move,
    Rotate,
    Scale,
    Extrude,
}

impl Kind {
    fn gmode(self) -> GMode {
        match self {
            Kind::Rotate => GMode::Rotate,
            Kind::Scale => GMode::Scale,
            _ => GMode::Move,
        }
    }
}

struct Obj {
    node: NodeId,
    /// document space at the start
    world: Mat4,
    parent_inv: Mat4,
}

enum Target {
    Sub(ModalDrag),
    Object(Vec<Obj>),
    Extrude,
}

pub struct Run {
    pub kind: Kind,
    target: Target,
    /// (axis, true = the plane without it)
    axis: Option<(usize, bool)>,
    typed: String,
    p0: Pos2,
    p: Pos2,
    /// ends when the left button is released (tool drag), else on a click
    held: bool,
    pivot: Vec3,
    axes: [Vec3; 3],
    value: [f32; 3],
    xf: Mat4,
    depth0: usize,
    what: String,
}

#[derive(Default)]
pub struct ModalUi {
    pub run: Option<Run>,
    /// start this once the running mesh operation landed (undo depth before it)
    queued: Option<(Kind, usize)>,
    pub last: String,
}

pub fn active(st: &State) -> bool {
    st.modal.run.is_some()
}

fn flip(st: &State) -> Mat4 {
    let z = st.scene.as_ref().and_then(|s| s.doc.as_ref()).is_some_and(|d| d.space == upfit_scene::Space::ZModeler);
    if z { Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) } else { Mat4::IDENTITY }
}

/// The selected objects without those that sit under another selected one.
fn objects(st: &State) -> Vec<NodeId> {
    let v = crate::view_menu::targets(st);
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return vec![] };
    v.iter()
        .copied()
        .filter(|&n| {
            let mut p = d.nodes.get(n).and_then(|x| x.parent);
            while let Some(q) = p {
                if v.contains(&q) {
                    return false;
                }
                p = d.nodes[q].parent;
            }
            n < d.nodes.len()
        })
        .collect()
}

/// Start after the mesh operation that was just launched has landed (Shift+D on faces).
pub fn queue(st: &mut State, kind: Kind) {
    st.modal.queued = Some((kind, st.history.undo_depth()));
}

/// Start a transform of the selection (or of `nodes`) from the pointer position `at`.
pub fn start(st: &mut State, kind: Kind, at: Option<Pos2>, held: bool, nodes: Option<Vec<NodeId>>) -> bool {
    if st.modal.run.is_some() || crate::modify_panel::busy(st) {
        return false;
    }
    let r = st.viewport_rect;
    let p = at.or_else(|| st.modify_ctx().and_then(|c| crate::view_window::pointer(st, &c))).filter(|p| r.contains(*p)).unwrap_or(r.center());
    let world_axes = crate::axes::frame([Vec3::X, Vec3::Y, Vec3::Z]);
    let depth0 = st.history.undo_depth();
    let (target, pivot, axes, what) = if st.selection.mode.is_sub() {
        if kind == Kind::Extrude {
            if !mesh_gizmo::extrude_begin(st, p) {
                st.status = "Extrude: select faces first (polygon level)".into();
                return false;
            }
            (Target::Extrude, Vec3::ZERO, world_axes, "faces".to_string())
        } else {
            let Some((d, pivot, axes)) = mesh_gizmo::modal_start(st, p) else {
                st.status = format!("{kind:?}: select vertices, edges or faces first");
                return false;
            };
            (Target::Sub(d), pivot, axes, "selection".to_string())
        }
    } else {
        if matches!(kind, Kind::Scale | Kind::Extrude) {
            st.status = format!("{kind:?} works on vertices, edges and faces: switch to a level first (key {})", keys::label(if keys::label("level.toggle_edit").is_empty() { "level.vertex" } else { "level.toggle_edit" }));
            return false;
        }
        let nodes = nodes.unwrap_or_else(|| objects(st));
        let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()).filter(|_| !nodes.is_empty()) else {
            st.status = format!("{kind:?}: select an object first");
            return false;
        };
        let f = flip(st);
        let objs: Vec<Obj> = nodes.iter().map(|&n| Obj { node: n, world: d.world_transform(n), parent_inv: d.nodes[n].parent.map(|p| d.world_transform(p)).unwrap_or(Mat4::IDENTITY).inverse() }).collect();
        let pivot = f.transform_point3(objs.iter().map(|o| o.world.w_axis.truncate()).sum::<Vec3>() / objs.len() as f32);
        let axes = match st.gizmo.orient {
            mesh_gizmo::Orient::World => world_axes,
            mesh_gizmo::Orient::Screen => {
                let (r, u) = st.cam.right_up();
                [r, u, -st.cam.forward()]
            }
            mesh_gizmo::Orient::Local => {
                let w = f * objs[0].world;
                crate::axes::frame([w.x_axis, w.y_axis, w.z_axis].map(|v| v.truncate().normalize_or(Vec3::X)))
            }
        };
        let name = if objs.len() == 1 { d.nodes[objs[0].node].name.clone() } else { format!("{} objects", objs.len()) };
        (Target::Object(objs), pivot, axes, name)
    };
    st.modal.run = Some(Run { kind, target, axis: None, typed: String::new(), p0: p, p, held, pivot, axes, value: [0.0; 3], xf: Mat4::IDENTITY, depth0, what });
    if held {
        // a tool drag follows the axis buttons
        let free: Vec<usize> = (0..3).filter(|&k| st.gizmo.lock[k]).collect();
        let ax = match free.len() {
            1 => Some((free[0], false)),
            2 if !st.cam.ortho || kind == Kind::Move => (0..3).find(|k| !free.contains(k)).map(|k| (k, true)),
            _ => None,
        };
        st.modal.run.as_mut().unwrap().axis = ax;
    }
    update(st, false);
    true
}

fn typed_value(r: &Run) -> Option<f32> {
    r.typed.parse::<f32>().ok()
}

fn update(st: &mut State, ctrl: bool) {
    let Some(mut r) = st.modal.run.take() else { return };
    let typed = typed_value(&r);
    if let Target::Extrude = r.target {
        r.value[0] = mesh_gizmo::extrude_follow(st, r.p, typed, ctrl);
    } else {
        let i = ModalIn { mode: r.kind.gmode(), axis: r.axis, p0: r.p0, p: r.p, typed, ctrl };
        let (xf, value) = mesh_gizmo::modal_xf(st, r.pivot, r.axes, &i);
        r.value = value;
        if xf != r.xf {
            r.xf = xf;
            match &r.target {
                Target::Sub(d) => mesh_gizmo::modal_preview(st, d, xf),
                Target::Object(objs) => {
                    let f = flip(st);
                    let label = format!("{:?} {}", r.kind, r.what);
                    let edit = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| {
                        let mut edits: Vec<_> = objs.iter().map(|o| upfit_scene::edit_rig::set_local(d, o.node, o.parent_inv * f * xf * f * o.world)).collect();
                        if edits.len() == 1 { edits.pop().unwrap() } else { upfit_scene::edit::SceneEdit::Batch { label, edits } }
                    });
                    if let Some(e) = edit {
                        st.apply_edit(e, Some(format!("modal-{}", r.depth0)));
                    }
                }
                Target::Extrude => {}
            }
            st.viewport_dirty = true;
        }
    }
    let axis = match r.axis {
        Some((k, false)) => format!(" along {}", ["X", "Y", "Z"][k]),
        Some((k, true)) => format!(" in the {} plane", ["YZ", "XZ", "XY"][k]),
        None => String::new(),
    };
    let v = r.value;
    let val = match r.kind {
        Kind::Move => format!("{:.4}, {:.4}, {:.4} m", v[0], v[1], v[2]),
        Kind::Rotate => format!("{:.2}°", v[0]),
        Kind::Scale => format!("{:.3}, {:.3}, {:.3}", v[0], v[1], v[2]),
        Kind::Extrude => format!("{:.4} m", v[0]),
    };
    let typed = if r.typed.is_empty() { String::new() } else { format!(" [{}]", r.typed) };
    st.status = format!("{:?} {}{axis}: {val}{typed} · X / Y / Z axis · type a value · Enter or click confirms · Esc or right-click cancels", r.kind, r.what);
    st.modal.run = Some(r);
}

pub fn confirm(st: &mut State) {
    let Some(r) = st.modal.run.take() else { return };
    let moved = r.xf != Mat4::IDENTITY;
    let v = r.value;
    let label = format!("{:?} {}", r.kind, r.what);
    match r.target {
        Target::Sub(d) => {
            if moved {
                mesh_gizmo::modal_commit(st, d, r.kind.gmode());
            }
        }
        Target::Object(_) => {}
        Target::Extrude => mesh_gizmo::extrude_end(st, true),
    }
    st.modal.last = format!("{label}: confirmed, value [{:.4}, {:.4}, {:.4}] axis {:?}", v[0], v[1], v[2], r.axis);
    st.status = if moved || r.kind == Kind::Extrude { format!("{label}: one undo step") } else { format!("{label}: nothing changed") };
}

pub fn cancel(st: &mut State) {
    let Some(r) = st.modal.run.take() else { return };
    match r.target {
        Target::Sub(d) => mesh_gizmo::modal_preview(st, &d, Mat4::IDENTITY),
        Target::Object(_) => {
            if st.history.undo_depth() > r.depth0 {
                st.undo();
            }
        }
        Target::Extrude => mesh_gizmo::extrude_end(st, false),
    }
    st.viewport_dirty = true;
    st.modal.last = format!("{:?} {}: cancelled", r.kind, r.what);
    st.status = format!("{:?} cancelled: nothing changed", r.kind);
}

/// First keyboard handler of the frame: a running transform takes every key.
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if st.modal.run.is_none() {
        if let Some((k, d)) = st.modal.queued {
            if !crate::modify_panel::busy(st) && !crate::subsel::busy(st) {
                st.modal.queued = None;
                if st.history.undo_depth() > d {
                    start(st, k, None, false, None);
                }
            }
        }
        return;
    }
    let (mut esc, mut ok, mut back, mut axis, mut kind, mut text) = (false, false, false, None, None, String::new());
    ctx.input_mut(|i| {
        esc = keys::take(i, "cancel");
        ok = keys::take(i, "confirm");
        back = keys::take(i, "step_back");
        for (k, id) in ["modal.x", "modal.y", "modal.z"].into_iter().enumerate() {
            if keys::take(i, id) {
                axis = Some((k, i.modifiers.shift));
            }
        }
        for (id, k) in [("transform.move", Kind::Move), ("transform.rotate", Kind::Rotate), ("transform.scale", Kind::Scale)] {
            if keys::hit(i, id) {
                kind = Some(k);
            }
        }
        for e in &i.events {
            if let egui::Event::Text(t) = e {
                text.extend(t.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | ',')).map(|c| if c == ',' { '.' } else { c }));
            }
        }
        i.events.retain(|e| !matches!(e, egui::Event::Key { pressed: true, .. } | egui::Event::Text(_)));
    });
    if esc {
        return cancel(st);
    }
    if ok {
        return confirm(st);
    }
    if let Some(k) = kind {
        let (old, held) = st.modal.run.as_ref().map(|r| (r.kind, r.held)).unwrap();
        if k != old && old != Kind::Extrude && !held {
            cancel(st);
            start(st, k, None, false, None);
            return;
        }
    }
    let Some(r) = st.modal.run.as_mut() else { return };
    if let Some(a) = axis {
        r.axis = if r.axis == Some(a) { None } else { Some(a) };
    }
    if back {
        r.typed.pop();
    }
    for c in text.chars() {
        match c {
            '-' if r.typed.starts_with('-') => {
                r.typed.remove(0);
            }
            '-' => r.typed.insert(0, '-'),
            '.' if r.typed.contains('.') => {}
            c if r.typed.len() < 12 => r.typed.push(c),
            _ => {}
        }
    }
    if axis.is_some() || back || !text.is_empty() {
        update(st, false);
    }
}

/// Pointer handling over the active view; true while a transform runs (nothing else then sees
/// the pointer, including the click that ends it).
pub fn input(st: &mut State, ui: &egui::Ui) -> bool {
    let Some(r) = st.modal.run.as_mut() else { return false };
    let (pos, released, down, sec, ctrl) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_released(), i.pointer.primary_down(), i.pointer.secondary_released(), i.modifiers.command));
    if let Some(p) = pos {
        r.p = p;
    }
    let end = released || (r.held && !down);
    update(st, ctrl);
    if sec {
        cancel(st);
    } else if end {
        confirm(st);
    }
    true
}

/// ZModeler's Move / Rotate tool at Object level: a left drag that starts on an object moves it
/// (Selected mode on: the selection, from anywhere). Returns true when a drag started.
pub fn tool_drag(st: &mut State, ui: &egui::Ui, resp: &egui::Response, free: bool) -> bool {
    use crate::selection::SelectMode;
    if !st.ws.layout.object_tools || !free || st.selection.mode != SelectMode::Object || st.selmode.tool != crate::selected_mode::Tool::Transform || !resp.drag_started_by(egui::PointerButton::Primary) {
        return false;
    }
    let Some(p) = ui.input(|i| i.pointer.press_origin()) else { return false };
    let kind = match st.gizmo.mode {
        GMode::Move => Kind::Move,
        GMode::Rotate => Kind::Rotate,
        GMode::Scale => Kind::Scale,
    };
    let nodes = if st.selmode.on {
        None
    } else {
        let r = st.viewport_rect;
        let (o, d) = st.cam.ray((p.x - r.left()) / r.width() * 2.0 - 1.0, 1.0 - (p.y - r.top()) / r.height() * 2.0, r.width() / r.height().max(1.0));
        match st.scene.as_ref().and_then(|s| s.pick_face(o, d, &crate::disable::pick_mask(st)).map(|(di, _, _)| s.draws[di].node)) {
            Some(n) => Some(vec![n]),
            None => return false,
        }
    };
    start(st, kind, Some(p), true, nodes)
}

/// The axis the transform keeps to, as a line through its pivot.
pub fn paint(st: &State, painter: &egui::Painter, rect: Rect) {
    let Some(r) = st.modal.run.as_ref() else { return };
    let Some((k, plane)) = r.axis else { return };
    let pr = crate::subsel::Proj::new(st);
    let len = st.cam.radius.max(0.5) * 4.0;
    let cols: [Color32; 3] = crate::theme::axes();
    for a in 0..3 {
        if (a == k) == plane {
            continue;
        }
        // several short pieces: a point behind the camera drops only its own piece
        let pt = |t: f32| pr.screen(r.pivot + r.axes[a] * (len * t));
        for n in -12..12 {
            if let (Some(p), Some(q)) = (pt(n as f32 / 12.0), pt((n + 1) as f32 / 12.0)) {
                painter.with_clip_rect(rect).line_segment([p, q], Stroke::new(1.5, cols[a].gamma_multiply(0.8)));
            }
        }
    }
}

pub fn dump(st: &State) -> String {
    match &st.modal.run {
        Some(r) => format!("modal {:?} running, axis {:?}, value [{:.4}, {:.4}, {:.4}]", r.kind, r.axis, r.value[0], r.value[1], r.value[2]),
        None => format!("modal idle, last {:?}", st.modal.last),
    }
}
