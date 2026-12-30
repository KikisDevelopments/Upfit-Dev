//! Local axis tools (UI on the core, `upfit_mesh::axis`): ZModeler's
//! Display > Local Axes. Show a node's own axes as a tripod, move / rotate the AXES with the
//! gizmo while the geometry stays where it is ("Move axis" mode, purple gizmo), Centre to object,
//! Centre to selection, Axis to pivot helper, Reset to world, Reset to parent, Copy axes from
//! another node (pick it in the viewport) and typed exact values with an "axes only / geometry
//! too" choice. Every action is ONE undo step built by the core; a refusal shows the core's
//! reason. The app does no axis maths of its own beyond turning a gizmo drag into the target
//! world matrix it hands to `set_axis`.
//!
//! Spaces: the viewport draws ZModeler files with X flipped (display = F * document, F =
//! diag(-1, 1, 1)); every matrix / point handed to the core is converted back with F.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Stroke, Vec2};
use glam::{Mat3, Mat4, Quat, Vec3};
use upfit_mesh::axis::{self as ax, AxisOptions, AxisReset, CenterMode};
use upfit_scene::edit::SceneEdit;

use crate::app::State;
use crate::mesh_gizmo::GMode;
use crate::selection::NodeId;
use crate::subsel::Proj;
use crate::theme::{TEXT, TEXT_DIM, TEXT_FAINT};

/// Gizmo colour in Move-axis mode (clearly not the R/G/B object gizmo).
#[allow(non_snake_case)]
pub fn AXIS_COL() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xC0, 0x6C, 0xFF))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AHandle {
    Axis(usize),
    Ring(usize),
}

impl AHandle {
    fn probe(self) -> String {
        match self {
            AHandle::Axis(k) => format!("axis_handle_{}", ["x", "y", "z"][k]),
            AHandle::Ring(k) => format!("axis_ring_{}", ["x", "y", "z"][k]),
        }
    }
}

struct ADrag {
    handle: AHandle,
    node: NodeId,
    /// display-space axes at the start
    w0: Mat4,
    axes: [Vec3; 3],
    hit0: Vec3,
    /// current display-space delta applied to the axes (about their origin)
    xf: Mat4,
    value: f32,
}

#[derive(Default)]
pub struct LocalAxisUi {
    /// draw the target node's axes as a tripod
    pub show: bool,
    /// ... and a small tripod on every visible node
    pub show_all: bool,
    /// the gizmo moves / rotates the target node's AXES (geometry stays)
    pub axis_mode: bool,
    /// next viewport click picks the node to copy axes from
    pub copy_pick: bool,
    pub reset_orientation_only: bool,
    /// typed values: move (m) and rotate (deg), in the node's own axes
    pub num_move: [f32; 3],
    pub num_rot: [f32; 3],
    /// typed values also move the geometry (an ordinary node transform)
    pub geometry_too: bool,
    pub last: String,
    pub last_error: Option<String>,
    drag: Option<ADrag>,
    handles: Vec<(AHandle, Rect, Vec<Pos2>)>,
    hot: Option<AHandle>,
    pub log: Vec<String>,
}

fn flip(st: &State) -> Mat4 {
    match st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| d.space) {
        Some(upfit_scene::Space::ZModeler) => Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)),
        _ => Mat4::IDENTITY,
    }
}

/// The node the tools work on: the selected object (a part's dummy stands for itself: the core
/// redirects LOD / collision slot meshes to their part), else the node of the sub-selection.
pub fn target_node(st: &State) -> Option<NodeId> {
    st.selected.or_else(|| st.selection.primary_node()).or_else(|| crate::mesh_api::selected_nodes(&st.selection).first().copied())
}

/// The axis owner of the target (what actually moves).
fn owner(st: &State) -> Option<NodeId> {
    let n = target_node(st)?;
    let d = st.scene.as_ref()?.doc.as_ref()?;
    (n < d.nodes.len()).then(|| ax::axis_owner(d, n))
}

pub fn axis_mode(st: &State) -> bool {
    st.axis.axis_mode && owner(st).is_some()
}

pub fn pick_text(st: &State) -> Option<String> {
    st.axis.copy_pick.then(|| "Next click: the object whose axes are copied onto the selected one (Esc cancels)".to_string())
}

fn opts() -> AxisOptions {
    AxisOptions::default()
}

/// Apply a core result as one undo step; show the refusal reason otherwise.
fn finish(st: &mut State, what: &str, r: Result<Option<SceneEdit>, upfit_mesh::MeshError>) -> bool {
    if r.is_ok() {
        st.inst.pending = None;
    }
    match r {
        Ok(Some(e)) => {
            // auto LODs of the part stay fresh: the world geometry did not move
            let e = match st.scene.as_ref().and_then(|s| s.doc.as_ref()) {
                Some(d) => upfit_lod::keep_fresh_after_axis_edit(d, e),
                None => e,
            };
            let label = e.label();
            let rig = e.is_rig();
            let ok = st.apply_edit(e, None);
            if ok {
                if !rig {
                    crate::bones_panel::sync_after(st, Some(None));
                }
                st.axis.last_error = None;
                st.axis.last = format!("{label}: one undo step");
                st.status = st.axis.last.clone();
            } else {
                st.axis.last_error = Some(st.status.clone());
            }
            st.axis.log.push(format!("{what}: {}", st.status));
            ok
        }
        Ok(None) => {
            st.status = format!("{what}: the axes are already there (nothing to change)");
            st.axis.last = st.status.clone();
            st.axis.last_error = None;
            st.axis.log.push(st.status.clone());
            false
        }
        // a shared shape gets the "make this one unique and continue" dialog
        Err(e) if crate::instance_ui::refused(st, what, &e) => false,
        Err(e) => {
            st.status = crate::app::not_done(what, &e);
            st.axis.last_error = Some(st.status.clone());
            st.axis.log.push(st.status.clone());
            false
        }
    }
}

fn no_target(st: &mut State, what: &str) {
    st.status = format!("{what}: select an object, a dummy / bone or a [COL] part first");
    st.axis.last_error = Some(st.status.clone());
    st.axis.log.push(st.status.clone());
}

pub fn centre_to_object(st: &mut State) -> bool {
    let Some(n) = target_node(st) else {
        no_target(st, "Centre axes to object");
        return false;
    };
    st.inst.pending = Some(crate::instance_ui::Retry::CentreObject);
    let r = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| ax::center_axis(d, n, CenterMode::BoundsCenter, opts()));
    r.is_some_and(|r| finish(st, "Centre axes to object", r))
}

pub fn centre_to_selection(st: &mut State) -> bool {
    // the sub-selection's node (a mesh) and its core sub-selection
    let nodes = crate::mesh_api::selected_nodes(&st.selection);
    let Some(&n) = nodes.first().filter(|_| st.selection.mode.is_sub()) else {
        st.status = "Centre axes to selection: select vertices, edges or faces first (Vertex / Edge / Polygon level)".into();
        st.axis.last_error = Some(st.status.clone());
        return false;
    };
    let Some(t) = crate::subsel::topo(st, n) else { return false };
    let sub = crate::mesh_api::sub_selection(&st.selection, n, &t);
    let r = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| ax::center_axis_on(d, n, &sub, opts()));
    r.is_some_and(|r| finish(st, "Centre axes to selection", r))
}

pub fn to_pivot_helper(st: &mut State) -> bool {
    let Some(n) = target_node(st) else {
        no_target(st, "Axes to pivot helper");
        return false;
    };
    let p = crate::pivot_helper::doc_point(st);
    st.inst.pending = Some(crate::instance_ui::Retry::ToPivot);
    let r = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| ax::axis_to_point(d, n, p, opts()));
    r.is_some_and(|r| finish(st, "Axes to pivot helper", r))
}

pub fn reset_world(st: &mut State) -> bool {
    let Some(n) = target_node(st) else {
        no_target(st, "Reset to world");
        return false;
    };
    let what = if st.axis.reset_orientation_only { AxisReset::Orientation } else { AxisReset::Full };
    st.inst.pending = Some(crate::instance_ui::Retry::ResetWorld);
    let r = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| ax::reset_axis_to_world(d, n, what, opts()));
    r.is_some_and(|r| finish(st, "Reset to world", r))
}

pub fn reset_parent(st: &mut State) -> bool {
    let Some(n) = target_node(st) else {
        no_target(st, "Reset to parent");
        return false;
    };
    st.inst.pending = Some(crate::instance_ui::Retry::ResetParent);
    let r = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| ax::reset_axis_to_parent(d, n, opts()));
    r.is_some_and(|r| finish(st, "Reset to parent", r))
}

/// Arm "Copy axes from": the next viewport click picks the source node.
pub fn arm_copy(st: &mut State) {
    if target_node(st).is_none() {
        no_target(st, "Copy axes");
        return;
    }
    st.axis.copy_pick = !st.axis.copy_pick;
    st.status = if st.axis.copy_pick { "Copy axes: click the object whose axes to copy (Esc cancels)".into() } else { "Copy axes cancelled".into() };
}

pub fn copy_from(st: &mut State, from: NodeId) -> bool {
    let Some(n) = target_node(st) else {
        no_target(st, "Copy axes");
        return false;
    };
    let r = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| ax::copy_axis_from(d, n, from, opts()));
    let name = st.scene.as_ref().and_then(|s| s.nodes.get(from)).map(|x| x.name.clone()).unwrap_or_default();
    r.is_some_and(|r| finish(st, &format!("Copy axes from {name}"), r))
}

/// Viewport click while "Copy axes" is armed. Returns true when consumed.
pub fn pick_click(st: &mut State, pos: Pos2) -> bool {
    if !st.axis.copy_pick {
        return false;
    }
    st.axis.copy_pick = false;
    let r = st.viewport_rect;
    let nx = (pos.x - r.left()) / r.width() * 2.0 - 1.0;
    let ny = 1.0 - (pos.y - r.top()) / r.height() * 2.0;
    let (o, d) = st.cam.ray(nx, ny, r.width() / r.height().max(1.0));
    let hit = st.scene.as_ref().and_then(|s| s.pick_face(o, d, &st.vis).map(|(di, _, _)| s.draws[di].node));
    match hit {
        Some(n) => {
            let from = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| ax::axis_owner(d, n)).unwrap_or(n);
            copy_from(st, from);
        }
        None => st.status = "Copy axes: nothing under the cursor".into(),
    }
    true
}

/// Typed values: axes only (core `move_axis`) or geometry too (a plain node transform).
pub fn apply_typed(st: &mut State) -> bool {
    let Some(n) = target_node(st) else {
        no_target(st, "Exact transform");
        return false;
    };
    let (t, r) = (Vec3::from(st.axis.num_move), st.axis.num_rot);
    let q = Quat::from_rotation_z(r[2].to_radians()) * Quat::from_rotation_y(r[1].to_radians()) * Quat::from_rotation_x(r[0].to_radians());
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return false };
    if st.axis.geometry_too {
        // the node itself moves (with its geometry and children): local' = local * T * R
        let o = ax::axis_owner(d, n);
        let local = d.nodes[o].local * Mat4::from_translation(t) * Mat4::from_quat(q);
        let e = upfit_scene::edit_rig::set_local(d, o, local);
        finish(st, "Exact transform (geometry too)", Ok(Some(e)))
    } else {
        let delta = ax::AxisDelta { translate: t, rotate: q, space: upfit_mesh::xform::Axes::Local };
        let r = ax::move_axis(d, n, delta, opts());
        finish(st, "Exact transform (axes only)", r)
    }
}

// ------------------------------------------------------------------------- viewport

/// Display-space world matrix of the target's axis owner.
fn owner_world(st: &State) -> Option<(NodeId, Mat4)> {
    let o = owner(st)?;
    Some((o, st.scene.as_ref()?.nodes.get(o)?.world))
}

fn gizmo_axes(st: &State, w: Mat4) -> [Vec3; 3] {
    match st.gizmo.orient {
        crate::mesh_gizmo::Orient::World => crate::axes::frame([Vec3::X, Vec3::Y, Vec3::Z]),
        _ => {
            let f = |v: Vec3, d: Vec3| v.try_normalize().unwrap_or(d);
            crate::axes::frame([f(w.x_axis.truncate(), Vec3::X), f(w.y_axis.truncate(), Vec3::Y), f(w.z_axis.truncate(), Vec3::Z)])
        }
    }
}

fn ray(st: &State, p: Pos2) -> (Vec3, Vec3) {
    let r = st.viewport_rect;
    let nx = (p.x - r.left()) / r.width() * 2.0 - 1.0;
    let ny = 1.0 - (p.y - r.top()) / r.height() * 2.0;
    st.cam.ray(nx, ny, r.width() / r.height().max(1.0))
}

fn plane_hit(o: Vec3, d: Vec3, p0: Vec3, n: Vec3) -> Option<Vec3> {
    let den = d.dot(n);
    (den.abs() > 1e-8).then(|| o + d * ((p0 - o).dot(n) / den))
}

fn axis_plane(axis: Vec3, view: Vec3) -> Vec3 {
    axis.cross(view).cross(axis).try_normalize().unwrap_or(view)
}

fn snap(v: f32, step: f32) -> f32 {
    if step <= 0.0 {
        v
    } else {
        (v / step).round() * step
    }
}

/// Pointer input of the axis gizmo (before the mesh gizmo and selection). Returns true while it
/// owns the pointer.
pub fn input(st: &mut State, ui: &egui::Ui, rect: Rect) -> bool {
    if !axis_mode(st) {
        st.axis.drag = None;
        st.axis.handles.clear();
        st.axis.hot = None;
        return false;
    }
    let hover = ui.input(|i| i.pointer.hover_pos());
    let mut hot = st.axis.drag.as_ref().map(|d| d.handle);
    if hot.is_none() {
        if let Some(h) = hover.filter(|h| rect.contains(*h)) {
            let mut best: Option<(f32, AHandle)> = None;
            for (hd, r, pts) in &st.axis.handles {
                let d = match hd {
                    AHandle::Ring(_) => pts.windows(2).map(|w| seg(h, w[0], w[1])).fold(f32::MAX, f32::min),
                    AHandle::Axis(_) if r.contains(h) => r.center().distance(h) * 0.5,
                    _ => f32::MAX,
                };
                if d < 7.0 && best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, *hd));
                }
            }
            hot = best.map(|b| b.1);
        }
    }
    st.axis.hot = hot;
    let (pressed, down, pos, ctrl, alt) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos(), i.modifiers.command, i.modifiers.alt));
    let view = (st.cam.target - st.cam.eye()).normalize_or_zero();
    if pressed && !alt && st.axis.drag.is_none() {
        if let (Some(h), Some(p), Some((o, w0))) = (hot, pos, owner_world(st)) {
            let axes = gizmo_axes(st, w0);
            let origin = w0.w_axis.truncate();
            let n = match h {
                AHandle::Axis(k) => axis_plane(axes[k], view),
                AHandle::Ring(k) => axes[k],
            };
            let (ro, rd) = ray(st, p);
            let hit0 = plane_hit(ro, rd, origin, n).unwrap_or(origin);
            st.axis.drag = Some(ADrag { handle: h, node: o, w0, axes, hit0, xf: Mat4::IDENTITY, value: 0.0 });
        }
    }
    let Some(mut d) = st.axis.drag.take() else { return hot.is_some() && pressed };
    let origin = d.w0.w_axis.truncate();
    if let Some(p) = pos {
        let (ro, rd) = ray(st, p);
        match d.handle {
            AHandle::Axis(k) => {
                if let Some(h) = plane_hit(ro, rd, origin, axis_plane(d.axes[k], view)) {
                    let mut v = (h - d.hit0).dot(d.axes[k]);
                    if st.gizmo.snap_grid ^ ctrl {
                        v = snap(v, st.gizmo.grid);
                    }
                    d.value = v;
                    d.xf = Mat4::from_translation(d.axes[k] * v);
                }
            }
            AHandle::Ring(k) => {
                if let Some(h) = plane_hit(ro, rd, origin, d.axes[k]) {
                    let (a, b) = ((d.hit0 - origin).normalize_or_zero(), (h - origin).normalize_or_zero());
                    let mut ang = a.cross(b).dot(d.axes[k]).atan2(a.dot(b)).to_degrees();
                    if st.gizmo.snap_angle ^ ctrl {
                        ang = snap(ang, st.gizmo.angle);
                    }
                    d.value = ang;
                    d.xf = Mat4::from_translation(origin) * Mat4::from_quat(Quat::from_axis_angle(d.axes[k], ang.to_radians())) * Mat4::from_translation(-origin);
                }
            }
        }
        st.viewport_dirty = true;
    }
    if !down {
        // commit: new display axes -> document world -> core set_axis (one undo step)
        if d.xf != Mat4::IDENTITY {
            let f = flip(st);
            let to_doc = f * (d.xf * d.w0);
            let r = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|doc| ax::set_axis(doc, d.node, to_doc, opts()));
            let what = match d.handle {
                AHandle::Axis(k) => format!("Move axes {:+.4} m along {}", d.value, ["X", "Y", "Z"][k]),
                AHandle::Ring(k) => format!("Rotate axes {:+.1}° about {}", d.value, ["X", "Y", "Z"][k]),
            };
            if let Some(r) = r {
                finish(st, &what, r);
            }
        }
        return true;
    }
    st.axis.drag = Some(d);
    true
}

fn seg(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t).distance(p)
}

fn tripod(painter: &egui::Painter, pr: &Proj, w: Mat4, len: f32, width: f32, alpha: f32, label: Option<&str>) {
    let o = w.w_axis.truncate();
    let Some(po) = pr.screen(o) else { return };
    let cols = crate::theme::axes();
    for k in 0..3 {
        let a = Mat3::from_mat4(w).col(k).normalize_or_zero();
        if let Some(e) = pr.screen(o + a * len) {
            painter.line_segment([po, e], Stroke::new(width, cols[k].gamma_multiply(alpha)));
            if let Some(l) = label {
                let _ = l;
                painter.text(e + (e - po).normalized() * 8.0, Align2::CENTER_CENTER, ["x", "y", "z"][k], FontId::proportional(crate::theme::pt(10.5)), cols[k].gamma_multiply(alpha));
            }
        }
    }
    painter.circle_filled(po, width + 1.0, Color32::from_white_alpha((200.0 * alpha) as u8));
    if let Some(l) = label {
        crate::subsel::tag(painter, po + Vec2::new(-8.0, 8.0), Align2::RIGHT_TOP, l, Color32::from_white_alpha((235.0 * alpha) as u8));
    }
}

/// Tripods (target / all nodes) and, in Move-axis mode, the purple axis gizmo.
pub fn paint(st: &mut State, ui: &egui::Ui, rect: Rect) {
    st.axis.handles.clear();
    if st.lighting.stage_on {
        return;
    }
    let Some(s) = st.scene.as_ref() else { return };
    let pr = Proj::new(st);
    let painter = ui.painter_at(rect);
    let upp_at = |p: Vec3| {
        let d = pr.depth(p).max(1e-4);
        st.cam.world_per_px(d, rect.height())
    };
    if st.axis.show_all {
        for (i, n) in s.nodes.iter().enumerate() {
            if !st.vis.get(i).copied().unwrap_or(false) {
                continue;
            }
            let o = n.world.w_axis.truncate();
            tripod(&painter, &pr, n.world, upp_at(o) * 14.0, 1.0, 0.6, None);
        }
    }
    let ow = owner_world(st);
    if st.axis.show || st.axis.axis_mode {
        if let Some((o, w)) = ow {
            let name = s.nodes.get(o).map(|x| format!("{} axes", x.name)).unwrap_or_default();
            let p = w.w_axis.truncate();
            let len = upp_at(p) * if st.axis.axis_mode { 40.0 } else { 60.0 };
            match &st.axis.drag {
                Some(d) => {
                    tripod(&painter, &pr, d.w0, len, 1.5, 0.55, Some("axes before"));
                    tripod(&painter, &pr, d.xf * d.w0, len, 3.0, 1.0, Some(&name));
                }
                None => tripod(&painter, &pr, w, len, 2.5, 1.0, Some(&name)),
            }
        }
    }
    if !st.axis.axis_mode {
        return;
    }
    let Some((_, w0)) = ow else { return };
    let w = st.axis.drag.as_ref().map(|d| d.xf * d.w0).unwrap_or(w0);
    let origin = w.w_axis.truncate();
    let axes = st.axis.drag.as_ref().map(|d| d.axes).unwrap_or_else(|| gizmo_axes(st, w0));
    let Some(po) = pr.screen(origin) else { return };
    let upp = upp_at(origin);
    let hot = st.axis.hot;
    let hl = crate::theme::fit(Color32::from_rgb(0xFF, 0xE0, 0x6A));
    let tint = [crate::theme::fit(Color32::from_rgb(0xF0, 0x70, 0xD0)), crate::theme::fit(Color32::from_rgb(0xB0, 0x90, 0xFF)), crate::theme::fit(Color32::from_rgb(0x80, 0x70, 0xFF))];
    let mut handles = Vec::new();
    if st.gizmo.mode == GMode::Rotate {
        let r = upp * 80.0 * 0.9;
        for k in 0..3 {
            let (u, v) = axes[k].any_orthonormal_pair();
            let pts: Vec<Pos2> = (0..=64).filter_map(|i| {
                let t = i as f32 / 64.0 * std::f32::consts::TAU;
                pr.screen(origin + (u * t.cos() + v * t.sin()) * r)
            }).collect();
            if pts.len() > 2 {
                handles.push((AHandle::Ring(k), Rect::from_points(&pts), pts));
            }
        }
    } else {
        for k in 0..3 {
            let Some(e) = pr.screen(origin + axes[k] * upp * 80.0) else { continue };
            let d = e - po;
            if d.length() < 4.0 {
                continue;
            }
            handles.push((AHandle::Axis(k), Rect::from_center_size(po + d * 0.85, Vec2::splat(16.0)), vec![po, e]));
        }
    }
    for (hd, r, pts) in &handles {
        let is_hot = hot == Some(*hd);
        match *hd {
            AHandle::Axis(k) => {
                let c = if is_hot { hl } else { tint[k] };
                painter.line_segment([pts[0], pts[1]], Stroke::new(if is_hot { 3.5 } else { 2.5 }, c));
                let dd = (pts[1] - pts[0]).normalized();
                let nn = Vec2::new(-dd.y, dd.x);
                // hollow diamond tip: visibly not the solid arrow of the object gizmo
                painter.add(egui::Shape::closed_line(vec![pts[1] + dd * 8.0, pts[1] + nn * 5.0, pts[1] - dd * 2.0, pts[1] - nn * 5.0], Stroke::new(2.0, c)));
                crate::subsel::tag(&painter, pts[1] + dd * 20.0, Align2::CENTER_CENTER, &format!("{} axis", ["X", "Y", "Z"][k]), c);
            }
            AHandle::Ring(k) => {
                let c = if is_hot { hl } else { tint[k] };
                painter.add(egui::Shape::dashed_line(pts, Stroke::new(if is_hot { 3.0 } else { 2.0 }, c), 6.0, 3.0));
            }
        }
        let probe = match hd {
            AHandle::Ring(_) => Rect::from_center_size(pts[pts.len() / 8], Vec2::splat(4.0)),
            _ => *r,
        };
        crate::ui_script::probe(&hd.probe(), probe);
    }
    // the unmistakable label
    let txt = match &st.axis.drag {
        Some(d) => match d.handle {
            AHandle::Axis(k) => format!("MOVING AXES ONLY  {} {:+.4} m · geometry stays", ["X", "Y", "Z"][k], d.value),
            AHandle::Ring(k) => format!("ROTATING AXES ONLY  {} {:+.1}° · geometry stays", ["X", "Y", "Z"][k], d.value),
        },
        None => "AXIS MODE · the gizmo moves the object's axes, not the object".into(),
    };
    let g = painter.layout_no_wrap(txt, FontId::proportional(crate::theme::pt(12.5)), crate::theme::STRONG());
    // a fixed spot under the toolbars: never on top of the gizmo or its labels
    let _ = po;
    let at = egui::pos2(rect.center().x - g.size().x * 0.5, rect.top() + 122.0);
    let r = Rect::from_min_size(at, g.size()).expand(5.0);
    painter.rect_filled(r, 4.0, AXIS_COL().gamma_multiply(0.85));
    painter.galley(at, g, crate::theme::STRONG());
    st.axis.handles = handles;
}

// ---------------------------------------------------------------------------- panel

/// "LOCAL AXES" section of the Modify panel (ZModeler: Display > Local Axes).
pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    let small = |t: &str| RichText::new(t).size(crate::theme::pt(11.5));
    let target = target_node(st);
    let tname = target.and_then(|n| st.scene.as_ref().and_then(|s| s.nodes.get(n)).map(|x| x.name.clone()));
    let oname = owner(st).and_then(|n| st.scene.as_ref().and_then(|s| s.nodes.get(n)).map(|x| x.name.clone()));
    match (&tname, &oname) {
        (Some(t), Some(o)) if t != o => ui.label(RichText::new(format!("{t} → axes of its part {o}")).size(crate::theme::pt(11.0)).color(TEXT_DIM())),
        (Some(t), _) => ui.label(RichText::new(format!("Part: {t}")).size(crate::theme::pt(11.0)).color(TEXT_DIM())),
        _ => ui.label(RichText::new("Select an object, dummy / bone or [COL] part").size(crate::theme::pt(11.0)).color(TEXT_FAINT())),
    };
    ui.horizontal_wrapped(|ui| {
        let r = ui.checkbox(&mut st.axis.show, small("Show local axes"));
        crate::ui_script::probe("axis_show", r.rect);
        let r2 = ui.checkbox(&mut st.axis.show_all, small("all parts"));
        crate::ui_script::probe("axis_show_all", r2.rect);
        if r.changed() || r2.changed() {
            st.viewport_dirty = true;
        }
    });
    let en = target.is_some() && st.scene.as_ref().is_some_and(|s| s.doc.is_some());
    ui.horizontal_wrapped(|ui| {
        let mut b = egui::Button::new(RichText::new("Move axis").size(crate::theme::pt(11.5)).color(if st.axis.axis_mode { crate::theme::STRONG() } else { TEXT() }));
        if st.axis.axis_mode {
            b = b.fill(AXIS_COL());
        }
        let r = ui.add_enabled(en, b).on_hover_text("The gizmo (Move W / Rotate E) moves the object's own AXES; its geometry stays where it is. Purple gizmo = axis mode.");
        crate::ui_script::probe("axis_mode", r.rect);
        if r.clicked() {
            st.axis.axis_mode = !st.axis.axis_mode;
            st.axis.show |= st.axis.axis_mode;
            st.status = if st.axis.axis_mode { "Move axis mode: drag the purple gizmo to move the axes (geometry stays)".into() } else { "Move axis mode off".into() };
        }
        for (id, label, tip) in [
            ("axis_center_object", "Centre axes to object", "origin to the centre of the object's geometry (bounding box), orientation kept"),
            ("axis_center_selection", "Centre axes to selection", "origin to the centre of the selected vertices / edges / faces"),
            ("axis_to_pivot", "To pivot helper", "origin to the pivot helper (yellow diamond)"),
            ("axis_reset_world", "Reset to world", "axes parallel to the world and at the world origin (tick 'orientation only' to keep the origin)"),
            ("axis_reset_parent", "Reset to parent", "axes equal to the parent's"),
        ] {
            let r = ui.add_enabled(en, egui::Button::new(small(label))).on_hover_text(tip);
            crate::ui_script::probe(id, r.rect);
            if r.clicked() {
                match id {
                    "axis_center_object" => centre_to_object(st),
                    "axis_center_selection" => centre_to_selection(st),
                    "axis_to_pivot" => to_pivot_helper(st),
                    "axis_reset_world" => reset_world(st),
                    _ => reset_parent(st),
                };
            }
        }
        let mut b = egui::Button::new(small("Copy from…"));
        if st.axis.copy_pick {
            b = b.fill(crate::theme::ON());
        }
        let r = ui.add_enabled(en, b).on_hover_text("then click the object whose axes to copy");
        crate::ui_script::probe("axis_copy", r.rect);
        if r.clicked() {
            arm_copy(st);
        }
    });
    let r = ui.checkbox(&mut st.axis.reset_orientation_only, RichText::new("Reset to world: orientation only").size(crate::theme::pt(11.0)));
    crate::ui_script::probe("axis_reset_orient_only", r.rect);
    // typed values
    ui.horizontal(|ui| {
        ui.add_sized([46.0, 18.0], egui::Label::new(small("Move")));
        for k in 0..3 {
            let r = ui.add(egui::DragValue::new(&mut st.axis.num_move[k]).speed(0.001).prefix(["X ", "Y ", "Z "][k]).suffix(" m").max_decimals(4));
            crate::ui_script::probe(&format!("axis_num_move_{}", ["x", "y", "z"][k]), r.rect);
        }
    });
    ui.horizontal(|ui| {
        ui.add_sized([46.0, 18.0], egui::Label::new(small("Rotate")));
        for k in 0..3 {
            let r = ui.add(egui::DragValue::new(&mut st.axis.num_rot[k]).speed(0.5).prefix(["X ", "Y ", "Z "][k]).suffix("°").max_decimals(3));
            crate::ui_script::probe(&format!("axis_num_rot_{}", ["x", "y", "z"][k]), r.rect);
        }
    });
    ui.horizontal(|ui| {
        let r = ui.radio_value(&mut st.axis.geometry_too, false, small("axes only"));
        crate::ui_script::probe("axis_axes_only", r.rect);
        let r = ui.radio_value(&mut st.axis.geometry_too, true, small("geometry too"));
        crate::ui_script::probe("axis_geometry_too", r.rect);
        let b = ui.add_enabled(en, egui::Button::new(small("Apply")));
        crate::ui_script::probe("axis_apply", b.rect);
        if b.on_hover_text("values are in the part's own axes; one undo step").clicked() {
            apply_typed(st);
        }
    });
    if let Some(e) = &st.axis.last_error {
        ui.add(egui::Label::new(RichText::new(e).size(crate::theme::pt(11.0)).color(crate::theme::fit(Color32::from_rgb(0xFF, 0x70, 0x60)))).wrap());
    } else if !st.axis.last.is_empty() {
        ui.add(egui::Label::new(RichText::new(&st.axis.last).size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
    }
}

/// Esc cancels a pending copy pick / an axis drag.
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() {
        return;
    }
    if (st.axis.copy_pick || st.axis.drag.is_some()) && ctx.input_mut(|i| crate::keys::take(i, "cancel")) {
        st.axis.copy_pick = false;
        if st.axis.drag.take().is_some() {
            st.status = "Axis drag cancelled (Esc): nothing changed".into();
        } else {
            st.status = "Copy axes cancelled".into();
        }
        st.viewport_dirty = true;
    }
}

/// CLI: `--axis show,all,mode` (view options for scripted runs).
pub fn apply_cli(st: &mut State) {
    let Some(a) = st.args.local_axes.clone() else { return };
    for k in a.split(',').map(str::trim) {
        match k {
            "show" => st.axis.show = true,
            "all" => st.axis.show_all = true,
            "mode" => {
                st.axis.axis_mode = true;
                st.axis.show = true;
            }
            _ => {}
        }
    }
}

/// One line for `dump`: the target's axis owner, its local matrix and the world-space geometry
/// hash (quantised to 0.1 mm: an axes-only edit must leave it unchanged).
pub fn dump(st: &State) -> String {
    let d = st.scene.as_ref().and_then(|s| s.doc.as_ref());
    let o = owner(st);
    let local = o.and_then(|o| d.map(|d| d.nodes[o].local));
    let lbits = local.map(|m| {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        m.to_cols_array().map(f32::to_bits).hash(&mut h);
        h.finish()
    });
    let origin = o.and_then(|o| d.map(|d| d.world_transform(o).w_axis.truncate()));
    format!(
        "axis: target {:?} owner {:?} ({}) local-bits {:016x} origin {:?}; world-geometry hash {}; mode {} show {}; last {:?}; error {:?}",
        target_node(st),
        o,
        o.and_then(|o| d.map(|d| d.nodes[o].name.clone())).unwrap_or_default(),
        lbits.unwrap_or(0),
        origin.map(|p| [(p.x * 1e4).round() / 1e4, (p.y * 1e4).round() / 1e4, (p.z * 1e4).round() / 1e4]),
        world_hash(st),
        st.axis.axis_mode,
        st.axis.show,
        st.axis.last,
        st.axis.last_error
    )
}

/// World-space positions of the first dump of a run (baseline for [`world_hash`]).
static WORLD0: std::sync::Mutex<Option<Vec<Vec3>>> = std::sync::Mutex::new(None);

/// Every vertex position in WORLD space (document): a hash on a 0.1 mm grid and the largest
/// movement against the first dump of the run. An axes-only edit re-expresses the mesh in new
/// axes (float rounding moves a vertex by ~1e-6 m, which can flip a 0.1 mm grid cell and so the
/// hash), so the movement figure is the real check: it must stay at rounding level.
pub fn world_hash(st: &State) -> String {
    use std::hash::{Hash, Hasher};
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return "-".into() };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut pts: Vec<Vec3> = Vec::new();
    for (i, node) in d.nodes.iter().enumerate() {
        let Some(m) = node.mesh.and_then(|m| d.meshes.get(m)) else { continue };
        let w = d.world_transform(i);
        for p in &m.positions {
            let q = w.transform_point3(Vec3::from(*p));
            [(q.x * 1e4).round() as i64, (q.y * 1e4).round() as i64, (q.z * 1e4).round() as i64].hash(&mut h);
            pts.push(q);
        }
    }
    let mut g = WORLD0.lock().unwrap();
    let moved = match g.as_ref() {
        Some(p0) if p0.len() == pts.len() => format!("max world move vs first dump {:.6} mm", p0.iter().zip(&pts).map(|(a, b)| a.distance(*b)).fold(0.0f32, f32::max) * 1000.0),
        Some(_) => "vertex count changed since the first dump".into(),
        None => {
            *g = Some(pts.clone());
            "baseline".into()
        }
    };
    format!("{:016x} ({} world verts, 0.1 mm grid; {moved})", h.finish(), pts.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(snap(0.026, 0.01), 0.03);
        let n = axis_plane(Vec3::X, Vec3::new(0.0, 0.0, -1.0));
        assert!(n.dot(Vec3::X).abs() < 1e-6);
        assert!(plane_hit(Vec3::new(0.0, 2.0, 0.0), -Vec3::Y, Vec3::ZERO, Vec3::Y).unwrap().length() < 1e-6);
    }
}
