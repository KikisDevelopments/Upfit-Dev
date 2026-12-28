//! Free-floating pivot helper (ZModeler's "Pivot helper"): a visible, draggable
//! reference point that Rotate / Scale / Mirror can use as their centre ("Base to pivot", next to
//! the gizmo's Centre / Pick choice). UI state only: it is not part of the document and not
//! journaled (moving it is not an edit).
//!
//! Position is kept in DISPLAY space (what the viewport draws; ZModeler files are shown with X
//! flipped). [`doc_point`] converts it for core calls that take document world points.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};
use glam::Vec3;

use crate::app::State;
use crate::subsel::Proj;

#[allow(non_snake_case)]

fn COL() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0xFF, 0xC8, 0x3C))

}

#[derive(Default)]
pub struct PivotHelper {
    /// display-space position
    pub pos: Vec3,
    pub shown: bool,
    /// next viewport click places it on the surface point under the cursor
    pub placing: bool,
    /// drag in progress: (position at start, start hit on the drag plane, plane normal)
    drag: Option<(Vec3, Vec3, Vec3)>,
    pub last: String,
}

pub fn placing(st: &State) -> bool {
    st.pivot.placing
}

/// The helper in document world space (core calls: mirror plane, axis to point).
pub fn doc_point(st: &State) -> Vec3 {
    let p = st.pivot.pos;
    match st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| d.space) {
        Some(upfit_scene::Space::ZModeler) => Vec3::new(-p.x, p.y, p.z),
        _ => p,
    }
}

fn set(st: &mut State, p: Vec3, why: &str) {
    st.pivot.pos = p;
    st.pivot.shown = true;
    st.pivot.last = format!("pivot helper {why}: ({:.4}, {:.4}, {:.4})", p.x, p.y, p.z);
    st.status = format!("Pivot helper moved {why}");
    st.viewport_dirty = true;
}

/// Move to the centre of the sub-selection (or of the selected object's bounds).
pub fn to_selection_centre(st: &mut State) {
    let c = crate::mesh_gizmo::selection_bounds(st).map(|(lo, hi)| (lo + hi) * 0.5).or_else(|| {
        let n = st.selected?;
        let (lo, hi) = st.scene.as_ref()?.subtree_bounds(n, &st.vis)?;
        Some((lo + hi) * 0.5)
    });
    match c {
        Some(c) => set(st, c, "to the selection centre"),
        None => st.status = "Pivot helper: nothing selected".into(),
    }
}

/// Move to the selected object's own axes (its origin).
pub fn to_object_axes(st: &mut State) {
    let n = crate::local_axis::target_node(st);
    let p = n.and_then(|n| st.scene.as_ref().and_then(|s| s.nodes.get(n)).map(|x| x.world.w_axis.truncate()));
    match p {
        Some(p) => set(st, p, "to the object's axes"),
        None => st.status = "Pivot helper: select an object first".into(),
    }
}

pub fn to_world_origin(st: &mut State) {
    set(st, Vec3::ZERO, "to the world origin");
}

/// Viewport click while placing: the helper goes to the surface point under the cursor.
pub fn place_click(st: &mut State, pos: Pos2) -> bool {
    if !st.pivot.placing {
        return false;
    }
    st.pivot.placing = false;
    let r = st.viewport_rect;
    let nx = (pos.x - r.left()) / r.width() * 2.0 - 1.0;
    let ny = 1.0 - (pos.y - r.top()) / r.height() * 2.0;
    let (o, d) = st.cam.ray(nx, ny, r.width() / r.height().max(1.0));
    match st.scene.as_ref().and_then(|s| s.pick_face(o, d, &st.vis)).map(|(_, _, t)| o + d * t) {
        Some(p) => set(st, p, "to the clicked point"),
        None => st.status = "Pivot helper: nothing under the cursor".into(),
    }
    true
}

/// Drag the helper (press within 9 px of it): moves in the screen plane through it. Call before
/// the viewport's own selection input; returns true while it owns the pointer.
pub fn input(st: &mut State, ui: &egui::Ui, rect: Rect) -> bool {
    if !st.pivot.shown || st.scene.is_none() {
        st.pivot.drag = None;
        return false;
    }
    let pr = Proj::new(st);
    let Some(sp) = pr.screen(st.pivot.pos) else { return false };
    crate::ui_script::probe("pivot_helper", Rect::from_center_size(sp, Vec2::splat(6.0)));
    let (pressed, down, pos, alt) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos(), i.modifiers.alt));
    let ray = |p: Pos2| {
        let nx = (p.x - rect.left()) / rect.width() * 2.0 - 1.0;
        let ny = 1.0 - (p.y - rect.top()) / rect.height() * 2.0;
        st.cam.ray(nx, ny, rect.width() / rect.height().max(1.0))
    };
    let view = (st.cam.target - st.cam.eye()).normalize_or_zero();
    if pressed && !alt && st.pivot.drag.is_none() {
        if let Some(p) = pos.filter(|p| p.distance(sp) <= 9.0 && rect.contains(*p)) {
            let (o, d) = ray(p);
            let hit = plane(o, d, st.pivot.pos, view).unwrap_or(st.pivot.pos);
            st.pivot.drag = Some((st.pivot.pos, hit, view));
            return true;
        }
    }
    let Some((p0, h0, n)) = st.pivot.drag else { return false };
    if let Some(p) = pos {
        let (o, d) = ray(p);
        if let Some(h) = plane(o, d, p0, n) {
            st.pivot.pos = p0 + (h - h0);
            st.viewport_dirty = true;
        }
    }
    if !down {
        st.pivot.drag = None;
        let q = st.pivot.pos;
        st.pivot.last = format!("pivot helper dragged to ({:.4}, {:.4}, {:.4})", q.x, q.y, q.z);
        st.status = "Pivot helper moved (drag)".into();
    }
    true
}

fn plane(o: Vec3, d: Vec3, p0: Vec3, n: Vec3) -> Option<Vec3> {
    let den = d.dot(n);
    (den.abs() > 1e-8).then(|| o + d * ((p0 - o).dot(n) / den))
}

/// Draw the helper: a yellow diamond with short world axes and a "PIVOT" tag.
pub fn paint(st: &State, ui: &egui::Ui, rect: Rect) {
    if !st.pivot.shown || st.scene.is_none() {
        return;
    }
    let pr = Proj::new(st);
    let Some(c) = pr.screen(st.pivot.pos) else { return };
    if !rect.expand(20.0).contains(c) {
        return;
    }
    let painter = ui.painter_at(rect);
    let upp = {
        let d = pr.depth(st.pivot.pos).max(1e-4);
        st.cam.world_per_px(d, rect.height())
    };
    for (k, col) in [(0usize, crate::theme::fit(Color32::from_rgb(0xE8, 0x4A, 0x4A))), (1, crate::theme::fit(Color32::from_rgb(0x5C, 0xD0, 0x5C))), (2, crate::theme::fit(Color32::from_rgb(0x4C, 0x8D, 0xFF)))] {
        let mut a = Vec3::ZERO;
        a[k] = upp * 26.0;
        if let Some(e) = pr.screen(st.pivot.pos + a) {
            painter.line_segment([c, e], Stroke::new(1.5, col.gamma_multiply(0.9)));
        }
    }
    let hot = st.pivot.drag.is_some();
    let r = if hot { 8.0 } else { 6.5 };
    let pts = vec![c + Vec2::new(0.0, -r), c + Vec2::new(r, 0.0), c + Vec2::new(0.0, r), c + Vec2::new(-r, 0.0)];
    painter.add(egui::Shape::convex_polygon(pts, COL().gamma_multiply(0.85), Stroke::new(1.5, Color32::BLACK)));
    let _ = FontId::proportional(crate::theme::pt(10.5));
    crate::subsel::tag(&painter, c + Vec2::new(10.0, 9.0), Align2::LEFT_TOP, "PIVOT", COL());
}

/// Modify panel section: show / place / move-to buttons and the position read-out.
pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    use crate::theme::TEXT_DIM;
    use egui::RichText;
    ui.horizontal_wrapped(|ui| {
        let r = ui.checkbox(&mut st.pivot.shown, RichText::new("Show pivot helper").size(crate::theme::pt(11.5)));
        crate::ui_script::probe("pivot_show", r.rect);
        if r.changed() {
            st.viewport_dirty = true;
        }
        let r = ui.selectable_label(st.pivot.placing, RichText::new("Place…").size(crate::theme::pt(11.5))).on_hover_text("then click a surface point in the viewport");
        crate::ui_script::probe("pivot_place", r.rect);
        if r.clicked() {
            st.pivot.placing = !st.pivot.placing;
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("move to").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
        let b = ui.small_button("selection centre");
        crate::ui_script::probe("pivot_to_selection", b.rect);
        if b.clicked() {
            to_selection_centre(st);
        }
        let b = ui.small_button("object axes");
        crate::ui_script::probe("pivot_to_object", b.rect);
        if b.clicked() {
            to_object_axes(st);
        }
        let b = ui.small_button("world origin");
        crate::ui_script::probe("pivot_to_world", b.rect);
        if b.clicked() {
            to_world_origin(st);
        }
    });
    if st.pivot.shown {
        let p = crate::axes::show(st.pivot.pos);
        ui.label(RichText::new(format!("at ({:.3}, {:.3}, {:.3}) m · drag the yellow diamond to move it", p.x, p.y, p.z)).size(crate::theme::pt(10.5)).color(TEXT_DIM()));
    }
}

pub fn dump(st: &State) -> String {
    let p = st.pivot.pos;
    format!("pivot helper shown {} at ({:.4}, {:.4}, {:.4}) base-to-pivot {}; {}", st.pivot.shown, p.x, p.y, p.z, st.gizmo.pivot_helper, st.pivot.last)
}
