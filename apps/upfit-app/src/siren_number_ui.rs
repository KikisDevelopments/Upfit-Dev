//! Number sirens + one-click facing (UI on `upfit_library::siren_numbering` and
//! `upfit_mesh::facing`).
//!
//! * "Number sirens" window (Modify ▸ SIRENS, Lighting tab, tree right-click): order dropdown,
//!   first number, "also move the others up", a live `old -> new` preview, numbered badges on
//!   the selected nodes in every view while the window is open, Apply = one undo step, "Close
//!   gaps", refusals / limit warnings in plain words (all from the core).
//! * Facing compass (Modify ▸ SIRENS and the Lighting tab): eight absolute yaw buttons, +/-45
//!   and +/-90 turns, pitch / roll presets, on the whole selection, one undo step each; an arrow
//!   on every selected node shows where it faces; each direction shows the carcols `delta` from
//!   the cheat sheet (reference only, nothing is written to carcols here).

use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Stroke, Vec2};
use glam::{Mat4, Vec3};
use upfit_library::siren_numbering::{self as sn, NumberOptions, NumberOrder};
use upfit_mesh::axis::AxisOptions;
use upfit_mesh::facing::{self as fc, FacingOp, COMPASS};
use upfit_scene::Scene;

use crate::app::State;
use crate::subsel::Proj;
use crate::theme::{ACCENT, TEXT, TEXT_DIM, TEXT_FAINT};

#[allow(non_snake_case)]

fn RED() -> Color32 {

    crate::theme::error_or(Color32::from_rgb(0xFF, 0x8B, 0x8B))

}
#[allow(non_snake_case)]
fn WARN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xFF, 0xC1, 0x5C))
}
#[allow(non_snake_case)]
fn ARROW() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xFF, 0xB0, 0x30))
}

pub struct SirenNumUi {
    pub open: bool,
    pub order: NumberOrder,
    pub start: u32,
    pub shift: bool,
    /// draw facing arrows on the selected nodes (switched on by the first compass click)
    pub arrows: bool,
    pub last: String,
    pub log: Vec<String>,
}

impl Default for SirenNumUi {
    fn default() -> Self {
        SirenNumUi { open: false, order: NumberOrder::DriverToPassenger, start: 1, shift: false, arrows: false, last: String::new(), log: vec![] }
    }
}

fn doc(st: &State) -> Option<&Scene> {
    st.scene.as_ref()?.doc.as_ref()
}

/// Display = F * document (ZModeler files are drawn with X flipped, see local_axis.rs).
fn flip(st: &State) -> Mat4 {
    match doc(st).map(|d| d.space) {
        Some(upfit_scene::Space::ZModeler) => Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)),
        _ => Mat4::IDENTITY,
    }
}

/// The job: selected objects in click order (when the active node is one of them), else the
/// single active node.
pub fn job_nodes(st: &State) -> Vec<usize> {
    let n = doc(st).map(|d| d.nodes.len()).unwrap_or(0);
    let mut v: Vec<usize> = st.selection.nodes.iter().copied().filter(|&i| i < n).collect();
    if v.is_empty() || st.selected.is_some_and(|s| !v.contains(&s)) {
        v = st.selected.filter(|&i| i < n).into_iter().collect();
    }
    v
}

fn opts(st: &State) -> NumberOptions {
    NumberOptions { order: st.sirnum.order, start: st.sirnum.start.max(1), shift_others: st.sirnum.shift }
}

pub fn plan(st: &State) -> Option<Result<sn::NumberPlan, sn::Refusal>> {
    let d = doc(st)?;
    Some(sn::plan_numbering(d, &job_nodes(st), opts(st)))
}

pub fn open(st: &mut State) {
    st.sirnum.open = true;
    st.viewport_dirty = true;
}

fn select_nodes(st: &mut State, v: Vec<usize>) {
    st.selection.nodes = v.clone();
    st.select(v.first().copied(), false);
    st.selection_changed();
}

/// Select every `sirenN` part (sorted by number).
pub fn select_all_sirens(st: &mut State) {
    let Some(d) = doc(st) else { return };
    let mut v: Vec<(u32, usize)> = (0..d.nodes.len()).filter(|&i| d.nodes[i].lod.is_none()).filter_map(|i| upfit_library::sirens::siren_number(&d.nodes[i].name).map(|k| (k, i))).collect();
    v.sort();
    let n = v.len();
    select_nodes(st, v.into_iter().map(|x| x.1).collect());
    st.status = format!("Selected {n} siren{}", if n == 1 { "" } else { "s" });
}

fn apply_plan(st: &mut State, p: Result<sn::NumberPlan, sn::Refusal>, label: &str) -> bool {
    let p = match p {
        Ok(p) => p,
        Err(r) => {
            st.status = crate::app::not_done(label, &r.reason);
            st.sirnum.last = st.status.clone();
            st.sirnum.log.push(st.status.clone());
            return false;
        }
    };
    let Some(e) = doc(st).and_then(|d| sn::numbering_edit(d, &p, label)) else {
        st.status = format!("{label}: the names are already in that order (nothing to change)");
        st.sirnum.last = st.status.clone();
        st.sirnum.log.push(st.status.clone());
        return false;
    };
    let ok = st.apply_edit(e, None);
    if ok {
        let mut s = format!("{label}: {} renamed (one undo step)", p.renamed());
        for w in p.warnings.iter().chain(p.notes.iter()) {
            s += &format!("; {w}");
        }
        st.status = s;
    }
    st.sirnum.last = st.status.clone();
    st.sirnum.log.push(st.status.clone());
    st.viewport_dirty = true;
    ok
}

pub fn apply(st: &mut State) -> bool {
    let Some(p) = plan(st) else { return false };
    apply_plan(st, p, "Number sirens")
}

pub fn close_gaps(st: &mut State) -> bool {
    let Some(p) = doc(st).map(sn::plan_close_gaps) else { return false };
    apply_plan(st, p, "Close gaps")
}

pub fn facing(st: &mut State, op: FacingOp) -> bool {
    let nodes = job_nodes(st);
    let what = format!("Face: {}", op.label());
    if nodes.is_empty() {
        st.status = format!("{what}: select the dummies / lights first");
        st.sirnum.log.push(st.status.clone());
        return false;
    }
    st.sirnum.arrows = true;
    st.viewport_dirty = true;
    let Some(d) = doc(st) else { return false };
    match fc::facing_edit(d, &nodes, op, AxisOptions::default()) {
        Ok(Some(e)) => {
            // auto LODs stay fresh: the world geometry did not move
            let e = upfit_lod::keep_fresh_after_axis_edit(d, e);
            let ok = st.apply_edit(e, None);
            if ok {
                st.status = format!("{what} on {}: one undo step (the shape and what hangs under it stay in place)", crate::selection::objects(nodes.len()));
            }
            st.sirnum.log.push(st.status.clone());
            ok
        }
        Ok(None) => {
            st.status = format!("{what}: already facing that way");
            st.sirnum.log.push(st.status.clone());
            false
        }
        Err(e) => {
            st.status = crate::app::not_done(&what, &e);
            st.sirnum.log.push(st.status.clone());
            false
        }
    }
}

// ------------------------------------------------------------------------------ panels

fn small(t: &str) -> RichText {
    RichText::new(t).size(crate::theme::pt(11.5))
}

/// Modify panel / Lighting tab block: Number sirens button + compass.
pub fn section(st: &mut State, ui: &mut egui::Ui, probe_prefix: &str) {
    ui.horizontal_wrapped(|ui| {
        let r = ui.button(small("Number sirens…")).on_hover_text("Name the selected lights siren1, siren2 … in a chosen order (one undo step; carcols rows follow)");
        crate::ui_script::probe(&format!("{probe_prefix}sirnum_open"), r.rect);
        if r.clicked() {
            open(st);
        }
        let r = ui.button(small("Close gaps")).on_hover_text("Renumber every sirenN to 1..K, keeping their current order");
        crate::ui_script::probe(&format!("{probe_prefix}sirnum_close_gaps"), r.rect);
        if r.clicked() {
            close_gaps(st);
        }
    });
    compass(st, ui, probe_prefix);
}

/// The facing compass on the whole selection.
pub fn compass(st: &mut State, ui: &mut egui::Ui, probe_prefix: &str) {
    let nodes = job_nodes(st);
    let cur = doc(st).and_then(|d| nodes.first().map(|&n| fc::angles(d, n)));
    ui.label(RichText::new(format!("FACE  ·  {} selected  ·  seen from above, nose up", nodes.len())).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
    let w = ((ui.available_width() - 12.0) / 3.0).clamp(70.0, 110.0);
    let mut act: Option<FacingOp> = None;
    let cell = |ui: &mut egui::Ui, k: usize, act: &mut Option<FacingOp>| {
        let (key, label, deg, delta) = COMPASS[k];
        let on = cur.is_some_and(|c| (c.0 - deg).abs() < 0.05 || (c.0.abs() > 179.95 && deg == 180.0));
        let arrow = ["↑", "↗", "→", "↘", "↓", "↙", "←", "↖"][k];
        let txt = RichText::new(format!("{arrow} {label}\nδ {delta}")).size(crate::theme::pt(10.5)).color(if on { crate::theme::STRONG() } else { TEXT() });
        let mut b = egui::Button::new(txt);
        if on {
            b = b.fill(if crate::theme::depth() { crate::theme::ON() } else { ACCENT().gamma_multiply(0.7) });
        }
        let r = ui.add_enabled_ui(!nodes.is_empty(), |ui| ui.add_sized([w, 34.0], b)).inner.on_hover_text(format!("Face {label} (yaw {deg}° in vehicle space). carcols delta for this direction: {delta} rad (cheat-sheet reference, not written here)"));
        crate::ui_script::probe(&format!("{probe_prefix}face_{key}"), r.rect);
        if r.clicked() {
            *act = Some(FacingOp::SetYaw(deg));
        }
    };
    egui::Grid::new(format!("{probe_prefix}compass")).spacing([4.0, 4.0]).show(ui, |ui| {
        cell(ui, 7, &mut act);
        cell(ui, 0, &mut act);
        cell(ui, 1, &mut act);
        ui.end_row();
        cell(ui, 6, &mut act);
        let t = match cur {
            Some((y, p, r)) => format!("yaw {y:.0}°\npitch {p:.0}°  roll {r:.0}°"),
            None => "no selection".into(),
        };
        ui.add_sized([w, 34.0], egui::Label::new(RichText::new(t).size(crate::theme::pt(10.0)).color(TEXT_DIM())));
        cell(ui, 2, &mut act);
        ui.end_row();
        cell(ui, 5, &mut act);
        cell(ui, 4, &mut act);
        cell(ui, 3, &mut act);
        ui.end_row();
    });
    let en = !nodes.is_empty();
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Turn").size(crate::theme::pt(11.0)).color(TEXT_DIM())).on_hover_text("+ = counter-clockwise seen from above (towards the driver side)");
        for (id, t, d) in [("p45", "+45°", 45.0), ("m45", "−45°", -45.0), ("p90", "+90°", 90.0), ("m90", "−90°", -90.0)] {
            let r = ui.add_enabled(en, egui::Button::new(small(t)));
            crate::ui_script::probe(&format!("{probe_prefix}face_turn_{id}"), r.rect);
            if r.clicked() {
                act = Some(FacingOp::AddYaw(d));
            }
        }
    });
    for (axis, tip) in [("Pitch", "+ = tilts the facing up"), ("Roll", "about the facing axis; + = top leans to the driver side")] {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(axis).size(crate::theme::pt(11.0)).color(TEXT_DIM())).on_hover_text(tip);
            for (id, t, d) in [("0", "0°", 0.0), ("p90", "+90°", 90.0), ("m90", "−90°", -90.0), ("180", "180°", 180.0)] {
                let r = ui.add_enabled(en, egui::Button::new(small(t)));
                crate::ui_script::probe(&format!("{probe_prefix}face_{}_{id}", axis.to_ascii_lowercase()), r.rect);
                if r.clicked() {
                    act = Some(if axis == "Pitch" { FacingOp::SetPitch(d) } else { FacingOp::SetRoll(d) });
                }
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        let r = ui.checkbox(&mut st.sirnum.arrows, small("Show facing arrows"));
        crate::ui_script::probe(&format!("{probe_prefix}face_arrows"), r.rect);
        if r.changed() {
            st.viewport_dirty = true;
        }
    });
    ui.add(egui::Label::new(RichText::new("Turns the part's own axes (geometry and children stay). Facing = the part's GTA +Y axis; δ = carcols delta from the cheat sheet, for reference: the game's use of bone yaw for sirens is not verified.").size(crate::theme::pt(10.0)).color(TEXT_FAINT())).wrap());
    if let Some(op) = act {
        facing(st, op);
    }
}

/// The Number sirens window.
pub fn window(st: &mut State, ctx: &egui::Context) {
    if !st.sirnum.open || doc(st).is_none() {
        return;
    }
    let mut open = true;
    let p = plan(st);
    let names: Vec<String> = doc(st).map(|d| job_nodes(st).iter().map(|&n| d.nodes[n].name.clone()).collect()).unwrap_or_default();
    let mut do_apply = false;
    let mut do_close = false;
    let mut do_all = false;
    let mut changed = false;
    egui::Window::new("Number sirens")
        .id(egui::Id::unique("upfit_sirnum_window"))
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .fade_in(false)
        .fade_out(false)
        .default_width(380.0)
        .default_pos(egui::pos2(1010.0, 200.0))
        .show(ctx, |ui| {
            crate::ui_script::probe("sirnum_window", ui.max_rect());
            ui.horizontal_wrapped(|ui| {
                ui.label(small(&format!("{} selected", names.len())).color(TEXT_DIM()));
                let r = ui.button(small("Select all sirenN"));
                crate::ui_script::probe("sirnum_select_all", r.rect);
                do_all = r.clicked();
            });
            let s = &mut st.sirnum;
            egui::Grid::new("sirnum_opts").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(small("Order"));
                let r = egui::ComboBox::from_id_salt("sirnum_order").width(270.0).selected_text(small(s.order.label())).show_ui(ui, |ui| {
                    for o in NumberOrder::ALL {
                        let r = ui.selectable_value(&mut s.order, o, small(o.label()));
                        crate::ui_script::probe(&format!("sirnum_order_{}", o.key()), r.rect);
                        changed |= r.changed();
                    }
                });
                crate::ui_script::probe("sirnum_order", r.response.rect);
                ui.end_row();
                ui.label(small("First number"));
                let r = ui.add(egui::DragValue::new(&mut s.start).range(1..=32).prefix("siren"));
                crate::ui_script::probe("sirnum_start", r.rect);
                changed |= r.changed();
                ui.end_row();
            });
            let r = ui.checkbox(&mut s.shift, small("Also move the other sirens up behind them (otherwise a clash stops it)"));
            crate::ui_script::probe("sirnum_shift", r.rect);
            changed |= r.changed();
            ui.label(RichText::new("Left = driver side on a left-hand-drive car (vehicle +X in ZModeler space). Positions are measured on the car, not on screen.").size(crate::theme::pt(10.0)).color(TEXT_FAINT()));
            ui.separator();
            match &p {
                Some(Ok(p)) => {
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        egui::Grid::new("sirnum_preview").num_columns(3).striped(true).spacing([10.0, 2.0]).show(ui, |ui| {
                            for r in &p.rows {
                                ui.label(RichText::new(&r.old).monospace().size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                                ui.label(RichText::new("→").color(TEXT_FAINT()));
                                let col = if r.old == r.new { TEXT_DIM() } else if r.follower { WARN() } else { crate::theme::STRONG() };
                                ui.label(RichText::new(format!("{}{}", r.new, if r.follower { "  (follows)" } else { "" })).monospace().size(crate::theme::pt(11.0)).color(col));
                                ui.end_row();
                            }
                        });
                    });
                    for w in &p.warnings {
                        ui.add(egui::Label::new(RichText::new(format!("⚠ {w}")).size(crate::theme::pt(11.0)).color(WARN())).wrap());
                    }
                    for n in &p.notes {
                        ui.add(egui::Label::new(RichText::new(format!("• {n}")).size(crate::theme::pt(10.5)).color(if n.starts_with("NOT") { WARN() } else { TEXT_DIM() })).wrap());
                    }
                }
                Some(Err(r)) => {
                    ui.add(egui::Label::new(RichText::new(format!("Cannot number: {}", r.reason)).size(crate::theme::pt(11.5)).color(RED())).wrap());
                }
                None => {}
            }
            ui.separator();
            ui.horizontal(|ui| {
                let can = matches!(&p, Some(Ok(p)) if p.renamed() > 0);
                let r = ui.add_enabled(can, egui::Button::new(RichText::new("Apply").size(crate::theme::pt(11.5)).strong().color(crate::theme::STRONG())).fill(crate::theme::soft(0.7)));
                crate::ui_script::probe("sirnum_apply", r.rect);
                do_apply = r.clicked();
                let r = ui.button(small("Close gaps")).on_hover_text("Renumber every sirenN to 1..K keeping their current order");
                crate::ui_script::probe("sirnum_close_gaps", r.rect);
                do_close = r.clicked();
            });
            if !st.sirnum.last.is_empty() {
                ui.add(egui::Label::new(RichText::new(&st.sirnum.last).size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
            }
        });
    if changed {
        st.viewport_dirty = true;
    }
    if do_all {
        select_all_sirens(st);
    }
    if do_apply {
        apply(st);
    }
    if do_close {
        close_gaps(st);
    }
    if !open {
        st.sirnum.open = false;
        st.viewport_dirty = true;
    }
}

// ------------------------------------------------------------------------------ viewport

/// Numbered badges (window open) and facing arrows (selected nodes).
pub fn paint(st: &State, ui: &egui::Ui, rect: Rect) {
    let Some(d) = doc(st) else { return };
    let show_numbers = st.sirnum.open;
    if !show_numbers && !st.sirnum.arrows {
        return;
    }
    let pr = Proj::new(st);
    let painter = ui.painter_at(rect);
    let f = flip(st);
    if show_numbers {
        if let Some(Ok(p)) = plan(st) {
            for r in &p.rows {
                if r.new.contains("glass") {
                    continue;
                }
                let pos = f.transform_point3(sn::order_position(d, r.node));
                let Some(s) = pr.screen(pos) else { continue };
                if !rect.contains(s) {
                    continue;
                }
                let num = r.new.trim_start_matches("siren");
                let col = if r.follower { WARN() } else { ACCENT() };
                let g = painter.layout_no_wrap(num.to_string(), FontId::proportional(crate::theme::pt(13.0)), crate::theme::STRONG());
                let rad = (g.size().x * 0.5 + 5.0).max(10.0);
                let c = s + Vec2::new(0.0, -14.0);
                painter.circle(c, rad, col, Stroke::new(1.5, crate::theme::fit(Color32::from_rgb(16, 17, 19))));
                painter.galley(c - g.size() * 0.5, g, crate::theme::STRONG());
                painter.line_segment([c + Vec2::new(0.0, rad), s], Stroke::new(1.0, col));
            }
        }
    }
    if st.sirnum.arrows {
        if let Ok(mut g) = SCREEN_ARROWS.lock() {
            g.clear();
        }
        let job = job_nodes(st);
        let many = job.len() > 2;
        for n in job {
            let o = fc::origin(d, n);
            let dir = fc::facing_dir(d, n);
            let (o, dir) = (f.transform_point3(o), f.transform_vector3(dir));
            let len = st.cam.world_per_px(pr.depth(o).max(1e-4), rect.height()) * 55.0;
            let (Some(a), Some(b)) = (pr.screen(o), pr.screen(o + dir * len)) else { continue };
            let v = b - a;
            painter.circle_filled(a, 3.5, ARROW());
            if v.length() < 4.0 {
                // looking straight along the arrow
                painter.circle_stroke(a, 9.0, Stroke::new(2.0, ARROW()));
            } else {
                let u = v.normalized();
                if let Ok(mut g) = SCREEN_ARROWS.lock() {
                    g.push((d.nodes[fc_owner(d, n)].name.clone(), u.y.atan2(u.x).to_degrees()));
                }
                let side = Vec2::new(-u.y, u.x);
                painter.line_segment([a, b], Stroke::new(2.5, ARROW()));
                painter.line_segment([b, b - u * 10.0 + side * 6.0], Stroke::new(2.5, ARROW()));
                painter.line_segment([b, b - u * 10.0 - side * 6.0], Stroke::new(2.5, ARROW()));
            }
            let (y, _, _) = fc::angles(d, n);
            // names only for a small selection (close lights would overlap their labels)
            let txt = if many { fc::compass_name(y) } else { format!("{} {}", d.nodes[fc_owner(d, n)].name, fc::compass_name(y)) };
            crate::subsel::tag(&painter, b + Vec2::new(4.0, -4.0), Align2::LEFT_BOTTOM, &txt, ARROW());
        }
    }
}

fn fc_owner(d: &Scene, n: usize) -> usize {
    upfit_mesh::axis::axis_owner(d, n)
}

/// The screen angle (degrees, egui y down) of every facing arrow drawn last frame,
/// so a script can check that parts facing the same way also LOOK the same on screen.
static SCREEN_ARROWS: std::sync::Mutex<Vec<(String, f32)>> = std::sync::Mutex::new(Vec::new());

/// Check: (same world direction for every selected node, largest world angle between
/// them in degrees, largest screen-angle spread in degrees). Parallel 3D arrows converge a little
/// in perspective, so the screen spread is only expected to be small, not zero.
pub fn facing_check(st: &State) -> String {
    let Some(d) = doc(st) else { return "facing check: -".into() };
    let dirs: Vec<glam::Vec3> = job_nodes(st).iter().map(|&n| fc::facing_dir(d, n)).collect();
    let mut wmax = 0f32;
    for a in &dirs {
        for b in &dirs {
            wmax = wmax.max(a.angle_between(*b).to_degrees());
        }
    }
    let scr = SCREEN_ARROWS.lock().map(|g| g.clone()).unwrap_or_default();
    let mut smax = 0f32;
    for a in &scr {
        for b in &scr {
            let mut dd = (a.1 - b.1).abs() % 360.0;
            if dd > 180.0 {
                dd = 360.0 - dd;
            }
            smax = smax.max(dd);
        }
    }
    let list: Vec<String> = scr.iter().map(|(n, a)| format!("{n} {a:.1}")).collect();
    format!("facing check: {} nodes, world spread {wmax:.2} deg ({}), screen arrows [{}] spread {smax:.1} deg ({})", dirs.len(), if wmax < 0.5 { "SAME" } else { "DIFFERENT" }, list.join(", "), if smax < 12.0 { "parallel" } else { "NOT parallel" })
}

pub fn dump(st: &State) -> String {
    let Some(d) = doc(st) else { return "sirnum: -".into() };
    let plan = match plan(st) {
        Some(Ok(p)) => p.rows.iter().map(|r| format!("{}->{}", r.old, r.new)).collect::<Vec<_>>().join(","),
        Some(Err(r)) => format!("REFUSED {}", r.reason),
        None => "-".into(),
    };
    let faces: Vec<String> = job_nodes(st).iter().map(|&n| {
        let (y, p, r) = fc::angles(d, n);
        let o = fc_owner(d, n);
        let fd = fc::facing_dir(d, n);
        let det = upfit_mesh::axis::axis_world(d, n).determinant();
        format!("{} yaw {y:.1} pitch {p:.1} roll {r:.1} at {:.4?} dir {:.3?} det {det:.2}", d.nodes[o].name, fc::origin(d, n).to_array(), fd.to_array())
    }).collect();
    let sirens: Vec<&str> = d.nodes.iter().filter(|n| upfit_library::sirens::siren_number(&n.name).is_some()).map(|n| n.name.as_str()).collect();
    format!("sirnum: open {} plan [{plan}] | sirens [{}] | facing [{}] | {}", st.sirnum.open, sirens.join(","), faces.join("; "), facing_check(st))
}


#[cfg(test)]
mod tests {
    use glam::{Mat4, Quat, Vec3};
    use upfit_mesh::axis::AxisOptions;
    use upfit_mesh::facing::{facing_dir, facing_edit, FacingOp};
    use upfit_scene::{Node, NodeKind, Scene};

    /// Two dummies, one of them MIRRORED (negative scale on
    /// X, then on Z), set to the same compass direction must face the same world direction, and
    /// the arrow the app draws (`facing_dir`) must be where the node's local facing axis really
    /// points after its full world matrix (scale sign included).
    #[test]
    fn same_compass_direction_same_world_direction_for_mirrored_parts() {
        for flip in [Vec3::new(-1.0, 1.0, 1.0), Vec3::new(1.0, 1.0, -1.0), Vec3::new(-1.0, -1.0, 1.0)] {
            let mut s = Scene::default();
            let root = s.add_node(Node::new("chassis", NodeKind::Dummy), None);
            let mut a = Node::new("siren1", NodeKind::Dummy);
            a.local = Mat4::from_translation(Vec3::new(0.6, 0.1, -2.0));
            let a = s.add_node(a, Some(root));
            let mut b = Node::new("siren2", NodeKind::Dummy);
            b.local = Mat4::from_scale_rotation_translation(flip, Quat::from_rotation_y(0.3), Vec3::new(-0.6, 0.1, -2.0));
            let b = s.add_node(b, Some(root));
            for deg in [45.0f32, -90.0, 180.0, 0.0] {
                let mut t = s.clone();
                if let Some(e) = facing_edit(&t, &[a, b], FacingOp::SetYaw(deg), AxisOptions::default()).unwrap() {
                    e.apply(&mut t).unwrap();
                }
                let (da, db) = (facing_dir(&t, a), facing_dir(&t, b));
                assert!(da.angle_between(db).to_degrees() < 0.5, "flip {flip} yaw {deg}: {da} vs {db}");
                // the drawn arrow = the real image of the local facing axis (-Z) under the world matrix
                let real = t.world_transform(b).transform_vector3(Vec3::NEG_Z).normalize();
                assert!(db.angle_between(real).to_degrees() < 0.5, "flip {flip} yaw {deg}: arrow {db} vs axis {real}");
            }
        }
    }
}
