//! Circle (brush) and polyline / lasso selection, ZModeler's Select tab "Circle" and
//! "Polyline" next to the rectangle, in every selection level, in every 3D view
//! and in the UV editor.
//!
//! * The selection SHAPE is global (like ZModeler's select mode): Rectangle (Shift+G), Circle
//!   (Shift+C) or Lasso (Shift+L). Buttons sit in the SELECT row of the viewport and in the UV
//!   editor's toolbar.
//! * Circle: a brush of adjustable radius ([ / ] or the field next to the button). Drag paints:
//!   everything the brush passes over is selected when the button is released (Shift adds,
//!   Ctrl removes, plain replaces). A ring follows the pointer while the circle shape is on.
//! * Lasso: drag draws a free-hand loop, released = closed and selected. Or click point by
//!   point (a polyline, ZModeler's way): Enter, right-click, a double-click or a click on the
//!   first point closes it; Backspace removes the last point; Esc cancels.
//! * The test is the rectangle's own rule (projected vertices / face centres, Through, hidden
//!   faces, Disabled nodes skipped), so the three shapes always agree.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke};

use crate::app::State;
use crate::selection::Combine;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Shape {
    #[default]
    Rect,
    Circle,
    Lasso,
}

impl Shape {
    pub fn label(self) -> &'static str {
        match self {
            Shape::Rect => "Rect",
            Shape::Circle => "Circle",
            Shape::Lasso => "Lasso",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Shape::Rect => "rect",
            Shape::Circle => "circle",
            Shape::Lasso => "lasso",
        }
    }
    pub fn shortcut(self) -> String {
        crate::keys::label(match self {
            Shape::Rect => "select.box",
            Shape::Circle => "select.circle",
            Shape::Lasso => "select.lasso",
        })
    }
}

/// A screen-space selection region.
#[derive(Clone, Debug, PartialEq)]
pub enum Region {
    Rect(Rect),
    /// brush: the swept path (centres) with a radius
    Brush(Vec<Pos2>, f32),
    Poly(Vec<Pos2>),
}

impl Region {
    pub fn contains(&self, p: Pos2) -> bool {
        match self {
            Region::Rect(r) => r.contains(p),
            Region::Brush(path, rad) => {
                if path.len() == 1 {
                    return path[0].distance(p) <= *rad;
                }
                path.windows(2).any(|w| seg_dist(p, w[0], w[1]) <= *rad)
            }
            Region::Poly(pts) => point_in_poly(p, pts),
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Region::Rect(_) => "Rectangle",
            Region::Brush(..) => "Circle",
            Region::Poly(_) => "Lasso",
        }
    }
}

fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t).distance(p)
}

/// Even-odd point in polygon (closed implicitly).
pub fn point_in_poly(p: Pos2, pts: &[Pos2]) -> bool {
    if pts.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Where a region is being drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// a 3D pane (index)
    View(usize),
    /// UV canvas (0 = pane, 1 = dock tab)
    Uv(usize),
}

pub struct LassoUi {
    pub shape: Shape,
    /// brush radius in screen points
    pub radius: f32,
    /// points of the stroke / polyline in progress
    pub pts: Vec<Pos2>,
    pub surface: Option<Surface>,
    pub how: Combine,
    /// a drag is drawing (free-hand lasso / brush), else clicks build a polyline
    pub dragging: bool,
    pub last: String,
}

impl Default for LassoUi {
    fn default() -> Self {
        LassoUi { shape: Shape::Rect, radius: 30.0, pts: Vec::new(), surface: None, how: Combine::Replace, dragging: false, last: String::new() }
    }
}

pub fn set_shape(st: &mut State, s: Shape) {
    cancel(st);
    st.lasso.shape = s;
    st.status = format!("Select shape: {} ({})", s.label(), s.shortcut());
}

pub fn cancel(st: &mut State) {
    if !st.lasso.pts.is_empty() {
        st.status = "Lasso cancelled".into();
    }
    st.lasso.pts.clear();
    st.lasso.surface = None;
    st.lasso.dragging = false;
}

/// True while a polyline (click by click) is being built.
pub fn polyline_active(st: &State) -> bool {
    st.lasso.shape == Shape::Lasso && !st.lasso.pts.is_empty() && !st.lasso.dragging
}

fn finish(st: &mut State) {
    let Some(surf) = st.lasso.surface else { return cancel(st) };
    let pts = std::mem::take(&mut st.lasso.pts);
    st.lasso.surface = None;
    st.lasso.dragging = false;
    let reg = match st.lasso.shape {
        Shape::Circle if !pts.is_empty() => Region::Brush(pts, st.lasso.radius),
        Shape::Lasso if pts.len() >= 3 => Region::Poly(pts),
        _ => {
            st.status = "Lasso: needs at least 3 points".into();
            return;
        }
    };
    let how = st.lasso.how;
    match surf {
        Surface::View(i) => {
            crate::views::activate(st, i);
            st.region_select(&reg, how);
        }
        Surface::Uv(ci) => crate::uv_editor::region_select(st, ci, &reg, how),
    }
    let n = match &reg {
        Region::Poly(p) => format!("{} points", p.len()),
        Region::Brush(p, r) => format!("{} brush stamps, radius {r:.0} px", p.len()),
        Region::Rect(_) => String::new(),
    };
    st.lasso.last = format!("{} ({n}, {:?}) on {:?}: {}", reg.label(), how, surf, st.status);
}

fn add_point(st: &mut State, p: Pos2) {
    if st.lasso.pts.last().is_none_or(|q| q.distance(p) > 2.5) {
        st.lasso.pts.push(p);
    }
}

/// Start a brush stroke / free-hand lasso at `p` (the UV canvas calls this when its own drag
/// handling decided the drag is a selection drag).
pub fn begin(st: &mut State, p: Pos2, surf: Surface, how: Combine) {
    st.lasso.pts = vec![p];
    st.lasso.surface = Some(surf);
    st.lasso.how = how;
    st.lasso.dragging = true;
}

/// Pointer input on a selection surface. `drag_ok` = a plain LMB drag may select (no gizmo /
/// tool owns it). Returns true when the shape tool used the input (the caller then skips its
/// rectangle / click handling).
pub fn input(st: &mut State, ui: &egui::Ui, resp: &egui::Response, surf: Surface, drag_ok: bool) -> bool {
    if st.lasso.shape == Shape::Rect {
        return false;
    }
    let (hover, mods, prim) = ui.input(|i| (i.pointer.hover_pos(), i.modifiers, i.pointer.primary_down()));
    // the right button draws the shape too when the navigation style says so
    let rs = st.ws.nav.right_drag_selects && matches!(surf, Surface::View(_));
    let right = rs && ui.input(|i| i.pointer.secondary_down());
    let mine = st.lasso.surface.is_none_or(|s| s == surf);
    if !mine {
        return false;
    }
    // drag: brush stroke / free-hand lasso
    if (resp.drag_started_by(egui::PointerButton::Primary) || (rs && resp.drag_started_by(egui::PointerButton::Secondary))) && drag_ok && !polyline_active(st) {
        let p = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()).unwrap_or_default();
        st.lasso.pts = vec![p];
        st.lasso.surface = Some(surf);
        st.lasso.how = Combine::from_modifiers(mods.shift || right, mods.command);
        st.lasso.dragging = true;
    }
    if st.lasso.dragging {
        if let Some(p) = hover {
            add_point(st, p);
        }
        if !prim && !right {
            finish(st);
        }
        return true;
    }
    if st.lasso.shape != Shape::Lasso {
        return false;
    }
    // polyline: clicks add points; a click near the first point / double-click closes
    if resp.double_clicked() && polyline_active(st) {
        finish(st);
        return true;
    }
    if resp.clicked() {
        let Some(p) = resp.interact_pointer_pos() else { return false };
        if st.lasso.pts.is_empty() {
            st.lasso.surface = Some(surf);
            st.lasso.how = Combine::from_modifiers(mods.shift, mods.command);
            st.lasso.pts.push(p);
            st.status = "Lasso: click the next points; Enter / right-click / a click on the first point closes it, Backspace removes a point, Esc cancels".into();
        } else if st.lasso.pts.len() >= 3 && st.lasso.pts[0].distance(p) < 9.0 {
            finish(st);
        } else {
            add_point(st, p);
        }
        return true;
    }
    if resp.secondary_clicked() && polyline_active(st) {
        finish(st);
        return true;
    }
    polyline_active(st)
}

pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() || st.scene.is_none() {
        return;
    }
    let (rect, circ, las, enter, esc, back, grow, shrink) = ctx.input_mut(|i| {
        let poly = polyline_active(st);
        (
            crate::keys::take(i, "select.box"),
            crate::keys::take(i, "select.circle"),
            crate::keys::take(i, "select.lasso"),
            poly && crate::keys::take(i, "confirm"),
            !st.lasso.pts.is_empty() && crate::keys::take(i, "cancel"),
            poly && crate::keys::take(i, "step_back"),
            st.lasso.shape == Shape::Circle && crate::keys::take(i, "select.brush_up"),
            st.lasso.shape == Shape::Circle && crate::keys::take(i, "select.brush_down"),
        )
    });
    if rect {
        set_shape(st, Shape::Rect);
    }
    if circ {
        set_shape(st, Shape::Circle);
    }
    if las {
        set_shape(st, Shape::Lasso);
    }
    if enter {
        finish(st);
    }
    if esc {
        cancel(st);
    }
    if back {
        st.lasso.pts.pop();
        if st.lasso.pts.is_empty() {
            cancel(st);
        }
    }
    if grow || shrink {
        st.lasso.radius = (st.lasso.radius * if grow { 1.2 } else { 1.0 / 1.2 }).clamp(4.0, 400.0);
        st.status = format!("Brush radius {:.0} px", st.lasso.radius);
    }
}

/// Draw the stroke / polyline in progress and the brush ring (when the pointer is over `area`).
pub fn paint(st: &State, painter: &egui::Painter, surf: Surface, area: Rect, hover: Option<Pos2>) {
    let col = crate::theme::SELECT_EDGE();
    let fill = Color32::from_rgba_unmultiplied(255, 106, 26, 26);
    let on_me = st.lasso.surface == Some(surf);
    match st.lasso.shape {
        Shape::Rect => {}
        Shape::Circle => {
            if on_me {
                for w in st.lasso.pts.windows(2) {
                    painter.line_segment([w[0], w[1]], Stroke::new(st.lasso.radius * 2.0, fill));
                }
                for p in &st.lasso.pts {
                    painter.circle_filled(*p, st.lasso.radius, fill);
                }
            }
            if let Some(h) = hover.filter(|h| area.contains(*h)) {
                painter.circle_stroke(h, st.lasso.radius, Stroke::new(1.5, col));
                painter.circle_filled(h, 1.5, col);
            }
        }
        Shape::Lasso => {
            if on_me && !st.lasso.pts.is_empty() {
                let mut pts = st.lasso.pts.clone();
                if !st.lasso.dragging {
                    if let Some(h) = hover {
                        pts.push(h);
                    }
                }
                painter.add(egui::Shape::line(pts.clone(), Stroke::new(1.5, col)));
                if pts.len() >= 3 {
                    // closing segment, dashed look via a fainter stroke
                    painter.line_segment([*pts.last().unwrap(), pts[0]], Stroke::new(1.0, col.gamma_multiply(0.5)));
                }
                if !st.lasso.dragging {
                    for (k, p) in st.lasso.pts.iter().enumerate() {
                        painter.circle_filled(*p, if k == 0 { 4.5 } else { 3.0 }, col);
                    }
                }
            }
        }
    }
}

/// The shape buttons (SELECT row / UV toolbar). `prefix` keeps probe names unique.
pub fn shape_buttons(st: &mut State, ui: &mut egui::Ui, prefix: &str) {
    for s in [Shape::Rect, Shape::Circle, Shape::Lasso] {
        let on = st.lasso.shape == s;
        let txt = egui::RichText::new(s.label()).size(11.0).color(if on { crate::theme::STRONG() } else { crate::theme::TEXT() });
        let mut b = egui::Button::new(txt).small();
        if on {
            b = b.fill(crate::theme::ACCENT_DIM());
        }
        let r = crate::icons::tip(ui.add(b), &format!("select.{}", if s == Shape::Rect { "box" } else { s.key() }), None);
        crate::ui_script::probe(&format!("{prefix}shape_{}", s.key()), r.rect);
        if r.clicked() {
            set_shape(st, s);
        }
    }
    if st.lasso.shape == Shape::Circle {
        let r = ui.add(egui::DragValue::new(&mut st.lasso.radius).range(4.0..=400.0).speed(0.5).suffix(" px")).on_hover_text("Brush radius ([ / ])");
        crate::ui_script::probe(&format!("{prefix}brush_radius"), r.rect);
    }
}

pub fn dump(st: &State) -> String {
    format!("lasso: shape {} radius {:.0} pts {} surface {:?} dragging {} | last {}", st.lasso.shape.label(), st.lasso.radius, st.lasso.pts.len(), st.lasso.surface, st.lasso.dragging, st.lasso.last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Vec2;

    #[test]
    fn regions_contain() {
        let sq = vec![Pos2::new(0.0, 0.0), Pos2::new(10.0, 0.0), Pos2::new(10.0, 10.0), Pos2::new(0.0, 10.0)];
        assert!(Region::Poly(sq.clone()).contains(Pos2::new(5.0, 5.0)));
        assert!(!Region::Poly(sq).contains(Pos2::new(15.0, 5.0)));
        // an L-shaped (concave) lasso: the notch is outside
        let l = vec![Pos2::new(0.0, 0.0), Pos2::new(10.0, 0.0), Pos2::new(10.0, 4.0), Pos2::new(4.0, 4.0), Pos2::new(4.0, 10.0), Pos2::new(0.0, 10.0)];
        assert!(Region::Poly(l.clone()).contains(Pos2::new(2.0, 8.0)));
        assert!(!Region::Poly(l).contains(Pos2::new(8.0, 8.0)));
        let b = Region::Brush(vec![Pos2::new(0.0, 0.0), Pos2::new(100.0, 0.0)], 5.0);
        assert!(b.contains(Pos2::new(50.0, 4.0)) && !b.contains(Pos2::new(50.0, 6.0)));
        assert!(Region::Rect(Rect::from_min_size(Pos2::ZERO, Vec2::splat(3.0))).contains(Pos2::new(1.0, 1.0)));
    }
}
