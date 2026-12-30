//! What the workspaces draw around the views (ZModeler's top bar and command tabs,
//! Blender's header, shelf and sidebar), the Workspace menu, the command search and the
//! Settings window.

use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Key, Layout as Lay, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2};

use crate::app::State;
use crate::commands;
use crate::icons::{self, Labels};
use crate::keys::{self, Btn, Chord, Ctx, Keymap, MouseBind, NavStyle, Preset};
use crate::layout::{self, Area, Layout, WorkspaceFile};
use crate::mesh_gizmo::{GMode, Orient};
use crate::theme::{self, ACCENT, BG, BG_DARK, BG_RAISED, BORDER, ORANGE, STRONG, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::tokens::{Theme, TOKENS};
use crate::ui_script::probe;
use crate::workspace::Todo;

// ------------------------------------------------------------------------------ buttons

/// ZModeler's command tabs: name + the commands Upfit has for them; "|" = a gap.
const RIBBON: &[(&str, &[&str])] = &[
    ("Create", &["create.box", "create.cylinder", "create.cone", "create.sphere", "create.capsule", "create.plane", "|", "create.dummy", "|", "create.poly_single", "create.poly_strip", "create.poly_fan", "|", "object.copy", "object.mirror_copy", "object.to_dummy"]),
    ("Display", &["view.frame_all", "view.frame_sel", "view.isolate", "|", "view.hide", "view.unhide", "edit.disable", "display.enable_all", "|", "display.bones", "display.collision", "|", "axes.centre", "axes.reset_world", "axes.reset_parent", "axes.pivot"]),
    ("Modify", &["mesh.attach", "mesh.break", "edit.delete", "mesh.flip", "mesh.mirror", "tool.move", "tool.rotate", "tool.scale", "|", "mesh.extrude", "mesh.detach", "mesh.weld", "mesh.split", "mesh.collapse", "mesh.recalc"]),
    ("Rigging", &["panel.rig", "display.bones", "create.dummy", "object.to_dummy", "object.to_compound", "|", "axes.centre", "axes.reset_parent", "axes.copy", "axes.pivot", "|", "panel.collision"]),
    ("Select", &["tool.select", "mode.selected", "|", "select.box", "select.circle", "select.lasso", "|", "select.all", "select.none", "select.invert", "select.grow", "select.shrink", "select.connected", "select.loop"]),
    ("Surface", &["uv.edit", "panel.materials", "panel.vpaint", "|", "mesh.flip", "mesh.recalc", "mesh.hard", "mesh.soft"]),
    ("Upfit", &["panel.sirens", "panel.lods", "panel.library", "panel.preflight", "file.export", "|", "panel.modify", "mesh.connect", "mesh.fill", "mesh.bridge", "mesh.target_weld"]),
];

/// Left tool column.
const SHELF: &[&str] = &["tool.select", "tool.move", "tool.rotate", "tool.scale", "|", "mesh.extrude", "mesh.weld", "mesh.fill", "mesh.break", "mesh.connect", "mesh.detach", "mesh.attach", "mesh.mirror", "|", "create.poly_single", "uv.edit"];
/// The order of ZModeler's column on our reference screenshots, then what Upfit has besides. Knife,
/// Insert, Separated, Horizontal and Vertical have no Upfit command.
const SHELF_ZMOD: &[&str] = &["tool.move", "tool.rotate", "tool.scale", "mesh.mirror", "mesh.attach", "mesh.extrude", "mesh.detach", "level.element", "|", "tool.select", "mesh.weld", "mesh.fill", "mesh.break", "mesh.connect", "create.poly_single", "uv.edit"];
/// Blender's column. Object Mode: select, move, rotate, scale, add; Edit Mode adds the mesh tools
/// in his order (extrude, poly build, rip), then Upfit's others.
const SHELF_BLENDER: &[&str] = &["tool.select", "|", "tool.move", "tool.rotate", "tool.scale", "|", "create.box"];
const SHELF_BLENDER_EDIT: &[&str] = &["|", "mesh.extrude", "create.poly_single", "mesh.break", "|", "mesh.weld", "mesh.fill", "mesh.connect", "mesh.detach", "mesh.mirror", "uv.edit"];

fn shelf_ids(st: &State) -> Vec<&'static str> {
    match st.ws.preset.as_str() {
        "zmodeler" => SHELF_ZMOD.to_vec(),
        "blender" if st.selection.mode.is_sub() => [SHELF_BLENDER, SHELF_BLENDER_EDIT].concat(),
        "blender" => SHELF_BLENDER.to_vec(),
        _ => SHELF.to_vec(),
    }
}

#[cfg(test)]
pub fn button_ids() -> Vec<&'static str> {
    RIBBON.iter().flat_map(|r| r.1).chain(SHELF).chain(SHELF_ZMOD).chain(SHELF_BLENDER).chain(SHELF_BLENDER_EDIT).copied().filter(|i| *i != "|").collect()
}

fn short(id: &str) -> &'static str {
    match id {
        "tool.select" => "Select",
        "tool.move" => "Move",
        "tool.rotate" => "Rotate",
        "tool.scale" => "Scale",
        "level.element" => "Element",
        "mode.selected" => "Selected",
        "view.frame_all" => "Frame all",
        "view.frame_sel" => "Frame sel.",
        "view.isolate" => "Isolate",
        "view.hide" => "Hide",
        "view.unhide" => "Unhide",
        "edit.disable" => "Disable",
        "edit.delete" => "Delete",
        "select.box" => "Rectangle",
        "select.circle" => "Circle",
        "select.lasso" => "Polyline",
        "select.all" => "All",
        "select.none" => "None",
        "select.invert" => "Invert",
        "select.grow" => "Grow",
        "select.shrink" => "Shrink",
        "select.connected" => "Connected",
        "mesh.recalc" => "Normals",
        "mesh.flip" => "Flip",
        "object.mirror_copy" => "Mirror copy",
        "panel.modify" => "All tools",
        "file.export" => "Export",
        "axes.centre" => "Centre axes",
        _ => keys::action(id).map(|a| a.title).unwrap_or(""),
    }
}

/// A command button: name, its key small underneath; greyed with the reason when it cannot run.
fn cmd_button(st: &mut State, ui: &mut egui::Ui, id: &'static str, size: Vec2, from: &str) {
    let why = commands::blocked(st, id);
    let on = commands::is_on(st, id);
    // Delete means the object at Object level
    let id = if id == "edit.delete" && !st.selection.mode.is_sub() { "edit.delete_object" } else { id };
    let name = if id == "edit.delete_object" { "Delete" } else { short(id) };
    let key = keys::label(id);
    let (r, resp) = ui.allocate_exact_size(size, if why.is_none() { Sense::click() } else { Sense::hover() });
    probe(&format!("{from}_{}", id.replace('.', "_")), r);
    let fill = if on {
        ACCENT()
    } else if why.is_none() && resp.hovered() {
        theme::BTN_HOVER()
    } else {
        theme::BTN().gamma_multiply(if why.is_none() { 1.0 } else { 0.45 })
    };
    let icon = labels(st).icons() && icons::has(id);
    let bare = from == "shelf" && labels(st).bare(id);
    let p = ui.painter();
    p.rect_filled(r, crate::theme::rad(4), fill);
    let col = if on { STRONG() } else if why.is_some() { TEXT_FAINT() } else { TEXT() };
    if bare {
        icons::paint(p, id, r.center(), 20.0, col);
    } else {
        let mut font = FontId::proportional(if icon { 10.5 } else { 11.5 });
        let mut g = p.layout_no_wrap(name.to_string(), font.clone(), col);
        while g.size().x > r.width() - 4.0 && font.size > 8.5 {
            font.size -= 0.5;
            g = p.layout_no_wrap(name.to_string(), font.clone(), col);
        }
        // the icon takes the place of the key, which the tool tip names
        let dy = if icon { 9.0 } else if key.is_empty() { 0.0 } else { -6.0 };
        p.galley(r.center() - g.size() * 0.5 + Vec2::new(0.0, dy), g, col);
        probe(&format!("label_{}", id.replace('.', "_")), r);
        if icon {
            icons::paint(p, id, r.center() - Vec2::new(0.0, 7.0), 16.0, col);
        } else if !key.is_empty() {
            p.text(r.center() + Vec2::new(0.0, 8.0), egui::Align2::CENTER_CENTER, key, FontId::proportional(crate::theme::pt(9.5)), if on { STRONG() } else { TEXT_FAINT() });
        }
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, why.is_none(), on, name));
    let resp = icons::tip(resp, id, why.as_deref());
    if resp.clicked() {
        commands::run(st, id);
    }
}

/// "Toolbar labels" of the current workspace.
pub fn labels(st: &State) -> Labels {
    Labels::parse(&st.ws.layout.labels)
}

/// Small on / off button of the bars; `id` names its icon and its tool tip.
fn chip(st: &State, ui: &mut egui::Ui, on: bool, text: &str, id: &str, name: &str) -> egui::Response {
    let b = icons::Button { id, text, labels: labels(st), strip: false, on, enabled: true, height: 21.0, font: FontId::proportional(crate::theme::pt(11.5)), rest: theme::BTN() };
    let r = b.show(ui);
    probe(name, r.rect);
    r
}

fn act_chip(st: &mut State, ui: &mut egui::Ui, id: &'static str, text: &str, from: &str) {
    let r = chip(st, ui, commands::is_on(st, id), text, id, &format!("{from}_{}", id.replace('.', "_")));
    if icons::tip(r, id, None).clicked() {
        commands::run(st, id);
    }
}

fn faint(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).size(crate::theme::pt(10.0)).color(TEXT_FAINT()));
}

/// Free axes (X / Y / Z, then ZModeler's H / V = along the screen).
fn axis_chips(st: &mut State, ui: &mut egui::Ui, from: &str) {
    let screen = st.gizmo.orient == Orient::Screen;
    for (k, n) in ["X", "Y", "Z"].into_iter().enumerate() {
        let on = !screen && st.gizmo.lock[k];
        let t = RichText::new(n).size(crate::theme::pt(11.5)).strong().color(if on { theme::axes()[k] } else { TEXT_FAINT() });
        let r = ui.add(egui::Button::new(t).fill(if on { theme::BTN_ACTIVE() } else { theme::BTN() }).min_size(Vec2::new(22.0, 21.0)));
        probe(&format!("{from}_axis_{}", n.to_lowercase()), r.rect);
        if icons::tip(r, ["axis.x", "axis.y", "axis.z"][k], None).clicked() {
            if screen {
                st.gizmo.orient = Orient::World;
                st.gizmo.lock = [k == 0, k == 1, k == 2];
            } else {
                st.gizmo.lock[k] = !on;
                if !st.gizmo.lock.iter().any(|x| *x) {
                    st.gizmo.lock = [true; 3];
                }
            }
            st.viewport_dirty = true;
        }
    }
    for (k, n, t, tip) in [(0usize, "H", "Horizontal", "Tools work left and right on the screen."), (1, "V", "Vertical", "Tools work up and down on the screen.")] {
        let on = screen && st.gizmo.lock[k];
        let r = chip(st, ui, on, n, "", &format!("{from}_axis_{}", n.to_lowercase()));
        if icons::tip_text(r, t, tip, None).clicked() {
            if !screen {
                st.gizmo.orient = Orient::Screen;
                st.gizmo.lock = [k == 0, k == 1, false];
            } else {
                st.gizmo.lock[k] = !on;
                st.gizmo.lock[2] = false;
                if !st.gizmo.lock[0] && !st.gizmo.lock[1] {
                    st.gizmo.orient = Orient::World;
                    st.gizmo.lock = [true; 3];
                }
            }
            st.viewport_dirty = true;
        }
    }
}

fn snap_chips(st: &mut State, ui: &mut egui::Ui, from: &str) {
    let (grid, angle) = (format!("Moves in steps of {} m.", st.gizmo.grid), format!("Turns in steps of {}°.", st.gizmo.angle));
    for (k, t, tip, n) in [(0, "Grid", grid.as_str(), "grid"), (1, "Angle", angle.as_str(), "angle"), (2, "Vertex", "The moved point lands on the point under the cursor.", "vertex")] {
        let on = [st.gizmo.snap_grid, st.gizmo.snap_angle, st.gizmo.snap_vertex][k];
        let r = chip(st, ui, on, t, &format!("snap.{n}"), &format!("{from}_snap_{n}"));
        if icons::tip_text(r, &format!("Snap: {}", t.to_lowercase()), tip, None).clicked() {
            let g = &mut st.gizmo;
            *[&mut g.snap_grid, &mut g.snap_angle, &mut g.snap_vertex][k] = !on;
        }
    }
}

// ------------------------------------------------------------------------------ ZModeler bars

/// The bars under the menu (before the dock takes its space).
pub fn bars(st: &mut State, ui: &mut egui::Ui) {
    if st.ws.layout.top_bar {
        egui::Panel::top("ws_top_bar").frame(egui::Frame::new().fill(BG_DARK()).inner_margin(Margin::symmetric(8, 3))).show(ui, |ui| top_bar(st, ui));
    }
    if st.ws.layout.ribbon {
        egui::Panel::top("ws_ribbon").frame(egui::Frame::new().fill(BG()).inner_margin(Margin::symmetric(8, 3))).show(ui, |ui| ribbon(st, ui));
    }
}

fn top_bar(st: &mut State, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
        ui.spacing_mut().button_padding = Vec2::new(7.0, 1.0);
        // small screens: no captions, so it stays one row
        let wide = ui.available_width() > 1500.0;
        let faint = |ui: &mut egui::Ui, t: &str| if wide { faint(ui, t) };
        let gap = if wide { 8.0 } else { 4.0 };
        // ZModeler's order: axes, editing levels, snapping, primitives (each group can
        // be switched off in View > ToolBars), then what Upfit has besides
        let off = st.ws.layout.bars_off.clone();
        let shown = |g: &str| !off.iter().any(|x| x == g);
        if shown("axes") {
            faint(ui, "Axes");
            axis_chips(st, ui, "bar");
            ui.add_space(gap);
        }
        if shown("levels") {
            faint(ui, "Level");
            for (id, t) in [("level.vertex", "Vertices"), ("level.edge", "Edges"), ("level.polygon", "Polygons"), ("level.object", "Objects")] {
                let k = keys::label(id);
                act_chip(st, ui, id, &if k.is_empty() { t.to_string() } else { format!("{t} {k}") }, "bar");
            }
            ui.add_space(gap);
        }
        if shown("snapping") {
            faint(ui, "Snap");
            snap_chips(st, ui, "bar");
            act_chip(st, ui, "tool.soft", "Soft", "bar");
            ui.add_space(gap);
        }
        if shown("primitives") {
            for (id, t) in [("create.box", "Box"), ("create.cylinder", "Cylinder"), ("create.dummy", "Dummy"), ("create.sphere", "Sphere"), ("create.cone", "Cone")] {
                act_chip(st, ui, id, t, "bar");
            }
            ui.add_space(gap);
        }
        ui.separator();
        for (id, t) in [("tool.move", "Move"), ("tool.rotate", "Rotate"), ("tool.scale", "Scale")] {
            act_chip(st, ui, id, t, "bar");
        }
        ui.add_space(gap);
        for (id, t) in [("view.wire", "Wire"), ("view.solid", "Solid"), ("view.textured", "Textured")] {
            act_chip(st, ui, id, t, "bar");
        }
        ui.add_space(gap);
        if !st.ws.layout.lods_right {
            faint(ui, "LOD");
            lod_box(st, ui, "bar_lod");
            ui.add_space(gap);
        }
        for (id, t) in [("edit.undo", "Undo"), ("edit.redo", "Redo")] {
            let can = if id == "edit.undo" { st.history.can_undo() } else { st.history.can_redo() };
            let b = icons::Button { id, text: t, labels: labels(st), strip: false, on: false, enabled: can, height: 21.0, font: FontId::proportional(crate::theme::pt(11.5)), rest: Color32::TRANSPARENT };
            let r = b.show(ui);
            probe(&format!("bar_{}", id.replace('.', "_")), r.rect);
            if icons::tip(r, id, (!can).then_some("nothing to do")).clicked() {
                commands::run(st, id);
            }
        }
    });
}

fn lod_box(st: &mut State, ui: &mut egui::Ui, name: &str) {
    use crate::scene::LodFilter;
    let cb = egui::ComboBox::from_id_salt(name).width(48.0).selected_text(RichText::new(st.lod.label()).size(crate::theme::pt(11.5))).show_ui(ui, |ui| {
        for l in [LodFilter::L(0), LodFilter::L(1), LodFilter::L(2), LodFilter::L(3), LodFilter::L(4), LodFilter::All] {
            if ui.selectable_label(st.lod == l, l.label()).clicked() {
                st.set_lod(l);
            }
        }
    });
    probe(name, cb.response.rect);
}

fn ribbon(st: &mut State, ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
    ui.horizontal(|ui| {
        for (i, (name, _)) in RIBBON.iter().enumerate() {
            let on = st.ws.ribbon_tab == i;
            let r = ui.add(egui::Button::new(RichText::new(*name).size(crate::theme::pt(12.0)).strong().color(if on { STRONG() } else { TEXT_DIM() })).fill(if on { BG_RAISED() } else { Color32::TRANSPARENT }).min_size(Vec2::new(58.0, 20.0)));
            if on {
                ui.painter().line_segment([r.rect.left_bottom(), r.rect.right_bottom()], Stroke::new(2.0, crate::theme::FOCUS()));
            }
            probe(&format!("ribbon_tab_{}", name.to_lowercase()), r.rect);
            if r.clicked() {
                st.ws.ribbon_tab = i;
            }
        }
    });
    let tab = st.ws.ribbon_tab.min(RIBBON.len() - 1);
    ui.horizontal(|ui| {
        let ids = RIBBON[tab].1;
        // typed values for the chosen transform tool, at the right end
        let values = tab == 2 && ui.available_width() > 1500.0;
        let gaps = ids.iter().filter(|i| **i == "|").count() as f32 * 9.0;
        let n = ids.iter().filter(|i| **i != "|").count() as f32;
        let room = ui.available_width() - gaps - if values { 330.0 } else { 0.0 };
        let w = (room / n - 3.0).clamp(44.0, 78.0);
        for id in ids {
            if *id == "|" {
                ui.add_space(6.0);
            } else {
                cmd_button(st, ui, id, Vec2::new(w, 36.0), "rib");
            }
        }
        if values {
            ui.with_layout(Lay::right_to_left(Align::Center), |ui| {
                let m = st.gizmo.mode;
                let sub = st.selection.mode.is_sub();
                let r = ui.add_enabled(sub, egui::Button::new(RichText::new("Apply").size(crate::theme::pt(11.5))));
                probe("rib_value_apply", r.rect);
                if r.on_hover_text(format!("{} the selection by these values (one undo step)", m.label())).clicked() {
                    crate::mesh_gizmo::apply_numeric(st, m);
                }
                for k in (0..3).rev() {
                    value(st, ui, m, k, &format!("rib_value_{k}"));
                }
                faint(ui, match m {
                    GMode::Move => "OFFSET",
                    GMode::Rotate => "ANGLE",
                    GMode::Scale => "SCALE",
                });
            });
        }
    });
}

fn value(st: &mut State, ui: &mut egui::Ui, m: GMode, k: usize, name: &str) {
    let (unit, speed) = match m {
        GMode::Move => (" m", 0.001),
        GMode::Rotate => ("°", 0.5),
        GMode::Scale => ("%", 0.5),
    };
    let r = ui.add(egui::DragValue::new(&mut st.gizmo.num[m as usize][k]).speed(speed).prefix(["X ", "Y ", "Z "][k]).suffix(unit).max_decimals(4));
    probe(name, r.rect);
}

// ------------------------------------------------------------------------------ around the view

/// Header row, tool shelf and sidebar inside the Viewport panel; returns what is left for the
/// views.
pub fn around_views(st: &mut State, ui: &mut egui::Ui, area: Rect) -> Rect {
    let mut a = area;
    let l = &st.ws.layout;
    let (header, shelf, side) = (l.header, l.shelf, l.sidebar);
    let strip = |ui: &mut egui::Ui, r: Rect, salt: &str| {
        ui.painter().rect_filled(r, CornerRadius::ZERO, BG());
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(Vec2::new(5.0, 3.0))).id_salt(salt.to_string()));
        c.set_clip_rect(r.intersect(ui.clip_rect()));
        c
    };
    if header && a.height() > 120.0 {
        // two rows when one does not hold everything
        let h = if a.width() < 900.0 { 52.0 } else { 27.0 };
        let r = Rect::from_min_size(a.min, Vec2::new(a.width(), h));
        a.min.y = r.bottom();
        let mut c = strip(ui, r, "ws_header");
        header_row(st, &mut c, h > 30.0);
    }
    if shelf && a.width() > 400.0 {
        let r = Rect::from_min_max(a.min, Pos2::new(a.left() + 62.0, a.bottom()));
        a.min.x = r.right();
        let mut c = strip(ui, r, "ws_shelf");
        egui::ScrollArea::vertical().id_salt("ws_shelf_scroll").show(&mut c, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for id in shelf_ids(st) {
                if id == "|" {
                    ui.add_space(5.0);
                } else {
                    cmd_button(st, ui, id, Vec2::new(52.0, 32.0), "shelf");
                }
            }
        });
    }
    if side && a.width() > 560.0 {
        let r = Rect::from_min_max(Pos2::new(a.right() - 196.0, a.top()), a.max);
        a.max.x = r.left();
        let mut c = strip(ui, r, "ws_side");
        egui::ScrollArea::vertical().id_salt("ws_side_scroll").show(&mut c, |ui| sidebar(st, ui));
    }
    a
}

/// One entry of a header menu: command + the name Blender gives it.
enum Item {
    Do(&'static str, &'static str),
    Line,
    Sub(&'static str, &'static [Item]),
}
use Item::{Do, Line, Sub};

// Blender's menus (his screenshots b29-b37) in his order and under his names, with the
// entries Upfit has a command for. After the last line of a menu: what only Upfit has.
const VIEW_MENU: &[Item] = &[
    Do("panel.shelf", "Toolbar"),
    Do("panel.sidebar", "Sidebar"),
    Line,
    Do("view.frame_sel", "Frame Selected"),
    Do("view.frame_all", "Frame All"),
    Do("view.persp_toggle", "Perspective/Orthographic"),
    Do("view.isolate", "Local View"),
    Line,
    Sub("Viewpoint", &[Do("view.top", "Top"), Do("view.bottom", "Bottom"), Line, Do("view.front", "Front"), Do("view.back", "Back"), Line, Do("view.right", "Right"), Do("view.left", "Left")]),
    Sub(
        "Navigation",
        &[
            Do("view.orbit_left", "Orbit Left"),
            Do("view.orbit_right", "Orbit Right"),
            Do("view.orbit_up", "Orbit Up"),
            Do("view.orbit_down", "Orbit Down"),
            Do("view.opposite", "Orbit Opposite"),
            Line,
            Do("view.pan_left", "Pan Left"),
            Do("view.pan_right", "Pan Right"),
            Do("view.pan_up", "Pan Up"),
            Do("view.pan_down", "Pan Down"),
            Line,
            Do("view.zoom_in", "Zoom In"),
            Do("view.zoom_out", "Zoom Out"),
            Line,
            Do("view.walk", "Walk Navigation"),
        ],
    ),
    Line,
    Sub("Area", &[Do("view.split_below", "Horizontal Split"), Do("view.split_right", "Vertical Split"), Do("view.close", "Close Area"), Do("view.window", "View in Its Own Window"), Line, Do("view.quad", "Toggle Quad View"), Do("view.maximise_area", "Toggle Maximize Area")]),
    Line,
    Do("view.uv", "UV editor in this view"),
    Do("view.ref_image", "Reference images"),
    Do("display.scene_layers", "Scene layers in the outliner"),
];
const SELECT_MENU: &[Item] = &[
    Do("select.all", "All"),
    Do("select.none", "None"),
    Do("select.invert", "Invert"),
    Line,
    Do("select.box", "Box Select"),
    Do("select.circle", "Circle Select"),
    Do("select.lasso", "Lasso Select"),
];
const SELECT_EDIT: &[Item] = &[Line, Sub("More/Less", &[Do("select.grow", "More"), Do("select.shrink", "Less")]), Sub("Select Loops", &[Do("select.loop", "Edge Loops")]), Do("select.connected", "Select Linked")];
const ADD_MENU: &[Item] = &[
    Sub("Mesh", &[Do("create.plane", "Plane"), Do("create.box", "Cube"), Do("create.sphere", "UV Sphere"), Do("create.cylinder", "Cylinder"), Do("create.cone", "Cone"), Line, Do("create.capsule", "Capsule")]),
    Line,
    Do("create.dummy", "Empty"),
    Line,
    Do("create.poly_single", "Polygon"),
    Do("create.poly_strip", "Polygon strip"),
    Do("create.poly_fan", "Polygon fan"),
];
const SHOW_HIDE: Item = Sub("Show/Hide", &[Do("view.unhide", "Show Hidden Objects"), Do("view.hide", "Hide Selected"), Do("select.isolate", "Hide Unselected")]);
const OBJECT_MENU: &[Item] = &[
    Sub("Transform", &[Do("transform.move", "Move"), Do("transform.rotate", "Rotate")]),
    Sub("Set Origin", &[Do("axes.centre", "Origin to Geometry"), Do("axes.pivot", "Origin to pivot helper")]),
    Sub("Clear", &[Do("axes.reset_world", "Axes to world"), Do("axes.reset_parent", "Axes to parent")]),
    Line,
    Do("transform.duplicate", "Duplicate Objects"),
    Do("mesh.attach", "Join"),
    Line,
    Do("edit.copy", "Copy Objects"),
    Do("edit.paste", "Paste Objects"),
    Line,
    Sub("Convert", &[Do("object.to_dummy", "To dummy"), Do("object.to_compound", "To compound")]),
    SHOW_HIDE,
    Line,
    Do("edit.delete_object", "Delete"),
    Line,
    Do("object.mirror", "Mirror"),
    Do("object.mirror_copy", "Mirrored copy"),
];
const MESH_MENU: &[Item] = &[
    Sub("Transform", &[Do("transform.move", "Move"), Do("transform.rotate", "Rotate"), Do("transform.scale", "Scale")]),
    Do("mesh.mirror", "Mirror"),
    Line,
    Do("transform.duplicate", "Duplicate"),
    Do("transform.extrude", "Extrude"),
    Line,
    Do("mesh.weld", "Merge"),
    Do("mesh.split", "Split"),
    Do("mesh.detach", "Separate"),
    Line,
    Sub("Normals", &[Do("mesh.flip", "Flip"), Do("mesh.recalc", "Recalculate Outside")]),
    SHOW_HIDE,
    Line,
    Do("edit.delete", "Delete"),
    Line,
    Do("mesh.target_weld", "Target weld"),
    Do("mesh.collapse", "Collapse"),
];
const VERTEX_MENU: &[Item] = &[Do("transform.extrude", "Extrude Vertices"), Line, Do("mesh.fill", "New Edge/Face from Vertices"), Do("mesh.connect", "Connect Vertex Path"), Line, Do("mesh.break", "Rip Vertices")];
const EDGE_MENU: &[Item] = &[Do("transform.extrude", "Extrude Edges"), Do("mesh.bridge", "Bridge Edge Loops"), Line, Do("mesh.hard", "Mark Sharp"), Do("mesh.soft", "Clear Sharp")];
const FACE_MENU: &[Item] = &[Do("transform.extrude", "Extrude Faces"), Line, Do("mesh.fill", "Fill"), Line, Do("mesh.duplicate", "Duplicate faces")];
const UV_MENU: &[Item] = &[Do("uv.edit", "Open in the UV editor")];

#[cfg(test)]
pub fn menu_ids() -> Vec<&'static str> {
    fn walk(m: &[Item], out: &mut Vec<&'static str>) {
        for x in m {
            match x {
                Do(id, _) => out.push(id),
                Sub(_, m) => walk(m, out),
                Line => {}
            }
        }
    }
    let mut v = vec![];
    for m in [VIEW_MENU, SELECT_MENU, SELECT_EDIT, ADD_MENU, OBJECT_MENU, MESH_MENU, VERTEX_MENU, EDGE_MENU, FACE_MENU, UV_MENU] {
        walk(m, &mut v);
    }
    v
}

fn menu_items(st: &mut State, ui: &mut egui::Ui, items: &[Item]) {
    ui.set_min_width(210.0);
    for x in items {
        let (id, title) = match x {
            Do(id, t) => (*id, *t),
            Line => {
                ui.separator();
                continue;
            }
            Sub(t, m) => {
                let r = crate::menu::sub(ui, "", *t, |ui| menu_items(st, ui, m));
                probe(&format!("hsub_{}", t.to_lowercase().replace(['/', ' '], "_")), r.response.rect);
                continue;
            }
        };
        let why = commands::blocked(st, id);
        let r = {
            let lit = matches!(id, "panel.shelf" | "panel.sidebar" | "view.isolate" | "display.scene_layers") && commands::is_on(st, id);
            crate::menu::add(ui, why.is_none(), id, title, |b| b.selected(lit).frame_when_inactive(lit).frame(true).shortcut_text(keys::label(id)))
        };
        probe(&format!("hm_{}", id.replace('.', "_")), r.rect);
        if icons::tip(r, id, why.as_deref()).clicked() {
            ui.close();
            commands::run(st, id);
        }
    }
}

fn header_row(st: &mut State, ui: &mut egui::Ui, two: bool) {
    ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
    ui.spacing_mut().button_padding = Vec2::new(6.0, 1.0);
    let sub = st.selection.mode.is_sub();
    let first = |st: &mut State, ui: &mut egui::Ui| {
        let r = ui.add(egui::Button::new(RichText::new(if sub { "Edit Mode" } else { "Object Mode" }).size(crate::theme::pt(11.5)).color(STRONG())).min_size(Vec2::new(88.0, 20.0)));
        probe("header_mode", r.rect);
        if icons::tip(r, "level.toggle_edit", None).clicked() {
            commands::run(st, "level.toggle_edit");
        }
        if sub {
            for (id, t) in [("level.vertex", "Vertex"), ("level.edge", "Edge"), ("level.polygon", "Face")] {
                act_chip(st, ui, id, t, "header");
            }
        }
        let mut menus: Vec<(&str, Vec<&'static [Item]>)> = vec![("View", vec![VIEW_MENU]), ("Select", if sub { vec![SELECT_MENU, SELECT_EDIT] } else { vec![SELECT_MENU] }), ("Add", vec![ADD_MENU])];
        if sub {
            menus.extend([("Mesh", vec![MESH_MENU]), ("Vertex", vec![VERTEX_MENU]), ("Edge", vec![EDGE_MENU]), ("Face", vec![FACE_MENU]), ("UV", vec![UV_MENU])]);
        } else {
            menus.push(("Object", vec![OBJECT_MENU]));
        }
        for (name, parts) in menus {
            let m = ui.menu_button(RichText::new(name).size(crate::theme::pt(12.0)), |ui| parts.iter().for_each(|p| menu_items(st, ui, p)));
            probe(&format!("header_{}", name.to_lowercase()), m.response.rect);
        }
    };
    let second = |st: &mut State, ui: &mut egui::Ui| {
        let o = egui::ComboBox::from_id_salt("header_orient").width(62.0).selected_text(RichText::new(st.gizmo.orient.label()).size(crate::theme::pt(11.5))).show_ui(ui, |ui| {
            for o in [Orient::World, Orient::Local, Orient::Screen] {
                if ui.selectable_label(st.gizmo.orient == o, o.label()).clicked() {
                    st.gizmo.orient = o;
                    st.viewport_dirty = true;
                }
            }
        });
        probe("header_orient", o.response.rect);
        let any = st.gizmo.snap_grid || st.gizmo.snap_vertex;
        let m = ui.menu_button(RichText::new("Snap").size(crate::theme::pt(11.5)).color(if any { theme::MONO_ACCENT() } else { TEXT() }), |ui| {
            crate::menu::check(ui, "snap.grid", &mut st.gizmo.snap_grid, "To the grid step");
            crate::menu::check(ui, "snap.vertex", &mut st.gizmo.snap_vertex, "To vertices");
            crate::menu::check(ui, "snap.angle", &mut st.gizmo.snap_angle, "Angle steps");
        });
        probe("header_snap", m.response.rect);
        if sub {
            act_chip(st, ui, "tool.soft", "Proportional", "header");
        }
        lod_box(st, ui, "header_lod");
        // in a split every pane has these in its own header
        if !st.views.quad {
            ui.separator();
            let i = st.views.main_active();
            crate::views::bar_contents(st, ui, i, true);
        }
    };
    if two {
        ui.horizontal(|ui| first(st, ui));
        ui.horizontal(|ui| second(st, ui));
    } else {
        ui.horizontal(|ui| {
            first(st, ui);
            ui.separator();
            second(st, ui);
        });
    }
}

fn kv(ui: &mut egui::Ui, k: &str, v: String) {
    ui.horizontal(|ui| {
        ui.add_sized([58.0, 16.0], egui::Label::new(RichText::new(k).size(crate::theme::pt(11.0)).color(TEXT_DIM())));
        ui.add(egui::Label::new(RichText::new(v).size(crate::theme::pt(11.5))).truncate());
    });
}

fn sidebar(st: &mut State, ui: &mut egui::Ui) {
    ui.set_width(182.0);
    ui.label(RichText::new("Item").size(crate::theme::pt(12.0)).strong());
    let item = st.selected.and_then(|n| {
        let s = st.scene.as_ref()?;
        let x = s.nodes.get(n)?;
        Some((x.name.clone(), crate::axes::show(x.world.w_axis.truncate())))
    });
    let Some((name, w)) = item else {
        ui.label(RichText::new("Nothing selected").size(crate::theme::pt(11.5)).color(TEXT_FAINT()));
        return;
    };
    kv(ui, "Part", name);
    for (k, v) in [("X", w.x), ("Y", w.y), ("Z", w.z)] {
        kv(ui, k, format!("{v:.4} m"));
    }
    ui.separator();
    ui.label(RichText::new("Selection").size(crate::theme::pt(12.0)).strong());
    kv(ui, "Level", st.selection.mode.label().to_string());
    if !st.selection.mode.is_sub() {
        kv(ui, "Objects", crate::view_menu::targets(st).len().to_string());
        return;
    }
    let (v, e, f) = st.sub.counts;
    kv(ui, "Vertices", v.to_string());
    kv(ui, "Edges", e.to_string());
    kv(ui, "Faces", f.to_string());
    for m in [GMode::Move, GMode::Rotate, GMode::Scale] {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} by", m.label())).size(crate::theme::pt(12.0)).strong());
            ui.with_layout(Lay::right_to_left(Align::Center), |ui| {
                let r = ui.small_button("Apply");
                probe(&format!("side_{}_apply", m.label().to_lowercase()), r.rect);
                if r.on_hover_text("As one undo step").clicked() {
                    crate::mesh_gizmo::apply_numeric(st, m);
                }
            });
        });
        for k in 0..3 {
            value(st, ui, m, k, &format!("side_{}_{}", m.label().to_lowercase(), ["x", "y", "z"][k]));
        }
    }
}

/// ZModeler's switches at the right end of the status bar + the cursor position.
pub fn status_switches(st: &mut State, ui: &mut egui::Ui) {
    // right to left
    if let Some(p) = cursor(st, ui).map(crate::axes::show) {
        ui.add_sized([190.0, 16.0], egui::Label::new(RichText::new(format!("Cursor {:.3}, {:.3}, {:.3}", p.x, p.y, p.z)).size(crate::theme::pt(11.5)).color(TEXT_DIM())));
        ui.separator();
    }
    let r = ui.add(egui::Button::new(RichText::new("Pivot").size(crate::theme::pt(11.0)).color(if st.gizmo.pivot_helper { STRONG() } else { TEXT() })).small().fill(if st.gizmo.pivot_helper { crate::theme::ON() } else { theme::over(18) }));
    probe("status_pivot", r.rect);
    if icons::tip_text(r, "Pivot", "Turns and resizes around the pivot helper, not the selection's middle.", None).clicked() {
        st.gizmo.pivot_helper = !st.gizmo.pivot_helper;
        if st.gizmo.pivot_helper {
            st.pivot.shown = true;
        }
        st.viewport_dirty = true;
    }
    let on = st.selmode.on;
    let r = ui.add(egui::Button::new(RichText::new(crate::selected_mode::chip_text(st)).size(crate::theme::pt(11.0)).strong().color(if on { STRONG() } else { TEXT() })).small().fill(if on { theme::SELECT_FACE() } else { theme::over(18) }));
    probe("status_sel", r.rect);
    if icons::tip(r, "mode.selected", None).clicked() {
        crate::selected_mode::toggle(st);
    }
    ui.separator();
}

/// The point under the cursor: on the view's plane (Front, Top, ...) or on the ground.
fn cursor(st: &State, ui: &egui::Ui) -> Option<glam::Vec3> {
    let p = ui.input(|i| i.pointer.hover_pos())?;
    let r = st.viewport_rect;
    if st.scene.is_none() || !r.contains(p) {
        return None;
    }
    let (o, d) = st.cam.ray((p.x - r.left()) / r.width() * 2.0 - 1.0, 1.0 - (p.y - r.top()) / r.height() * 2.0, r.width() / r.height().max(1.0));
    let (n, at) = if st.cam.ortho { (st.cam.forward(), st.cam.target) } else { (glam::Vec3::Y, glam::Vec3::ZERO) };
    let k = d.dot(n);
    let t = (at - o).dot(n) / k;
    (k.abs() > 1e-5 && (st.cam.ortho || t > 0.0)).then(|| o + d * t)
}

/// ZModeler's View menu (his screenshots z05-z08): ToolBars, Floaters, Status Bar,
/// Layout, the two browsers. Redraw All is missing on purpose: Upfit redraws by itself.
pub fn view_menu_zmod(st: &mut State, ui: &mut egui::Ui) {
    use crate::app::Tab;
    ui.set_min_width(200.0);
    let m = crate::menu::sub(ui, "", "ToolBars", |ui| {
        ui.set_min_width(170.0);
        for (g, t) in [("axes", "Axes Mode"), ("primitives", "Primitives"), ("levels", "Editing Levels"), ("snapping", "Snapping")] {
            let mut on = st.ws.layout.top_bar && !st.ws.layout.bars_off.iter().any(|x| x == g);
            let r = crate::menu::check(ui, "", &mut on, t);
            probe(&format!("zview_bar_{g}"), r.rect);
            if r.changed() {
                let l = &mut st.ws.layout;
                l.bars_off.retain(|x| x != g);
                if on {
                    l.top_bar = true;
                } else {
                    l.bars_off.push(g.into());
                }
                st.ws.changed = true;
            }
        }
        let r = crate::menu::check(ui, "panel.shelf", &mut st.ws.layout.shelf, "Toolbox");
        probe("zview_bar_toolbox", r.rect);
        st.ws.changed |= r.changed();
    });
    probe("zview_toolbars", m.response.rect);
    let m = crate::menu::sub(ui, "", "Floaters", |ui| {
        ui.set_min_width(170.0);
        let r = crate::menu::check(ui, "", &mut st.ws.layout.ribbon, "Commands Bar");
        probe("zview_commands", r.rect);
        st.ws.changed |= r.changed();
        let mut on = st.ws.bottom_front == Some(Tab::Messages) && !st.ws.layout.bottom_closed;
        let r = crate::menu::check(ui, "panel.messages", &mut on, "Messaging Bar");
        probe("zview_messaging", r.rect);
        if r.changed() {
            if on {
                st.props_tab_request = Some(Tab::Messages);
            } else {
                st.ws.layout.bottom_closed = true;
            }
            st.ws.changed = true;
        }
        let mut on = st.ws.open_panels.contains(&"scene");
        let r = crate::menu::check(ui, "panel.scene", &mut on, "Scene nodes browser");
        probe("zview_scene", r.rect);
        if r.changed() {
            st.ws.todo.push(Todo::Panel(Tab::Scene, on));
        }
    });
    probe("zview_floaters", m.response.rect);
    let r = crate::menu::check(ui, "", &mut st.ws.layout.status_bar, "Status Bar");
    probe("zview_status", r.rect);
    st.ws.changed |= r.changed();
    let m = crate::menu::sub(ui, "", "Layout", |ui| {
        ui.set_min_width(190.0);
        let r = crate::menu::btn(ui, "", "Create Floating View");
        probe("zview_float", r.rect);
        if icons::tip(r, "view.float", None).clicked() {
            commands::run(st, "view.float");
            ui.close();
        }
        crate::view_window::menu_item(st, ui, "zview_window");
        let m = crate::menu::sub(ui, "", "Split top-level", |ui| {
            for (id, t) in [("view.top_cross", "Four panes cross"), ("view.top_horizontal", "Horizontally"), ("view.top_vertical", "Vertically")] {
                let r = crate::menu::btn(ui, "", t);
                probe(&format!("zview_{}", id.trim_start_matches("view.")), r.rect);
                if icons::tip(r, id, None).clicked() {
                    commands::run(st, id);
                    ui.close();
                }
            }
        });
        probe("zview_split", m.response.rect);
    });
    probe("zview_layout", m.response.rect);
    ui.separator();
    for (id, on) in [("panel.material_browser", st.ws.browsers.materials), ("panel.texture_browser", st.ws.browsers.textures)] {
        let r = crate::menu::sel(ui, id, on, keys::action(id).map(|a| a.title).unwrap_or(id));
        probe(&format!("zview_{}", id.trim_start_matches("panel.")), r.rect);
        if icons::tip(r, id, None).clicked() {
            commands::run(st, id);
            ui.close();
        }
    }
}

/// Blender's workspace tabs that mean something for a vehicle. The mode goes with the tab, as in
/// Blender: Layout is Object Mode, the two others Edit Mode.
pub const BLENDER_TABS: [(&str, &str, &str); 3] = [
    ("layout", "Layout", "One large view in Object Mode."),
    ("modeling", "Modeling", "One large view in Edit Mode with the mesh tools."),
    ("uv", "UV Editing", "UV editor on the left, 3D view on the right, in Edit Mode."),
];

pub fn blender_tabs(st: &mut State, ui: &mut egui::Ui) {
    for (id, t, tip) in BLENDER_TABS {
        let on = st.ws.layout.blender_tab == id;
        let r = ui.add(egui::Button::new(RichText::new(t).size(crate::theme::pt(12.0)).color(if on { STRONG() } else { TEXT_DIM() })).fill(if on { theme::BTN_ACTIVE() } else { Color32::TRANSPARENT }));
        probe(&format!("bltab_{id}"), r.rect);
        if r.on_hover_text(tip).clicked() {
            blender_tab(st, id);
        }
    }
}

pub fn blender_tab(st: &mut State, id: &str) {
    use crate::viewtree::ViewTree;
    use crate::views::ViewKind;
    st.ws.layout.blender_tab = id.into();
    st.ws.changed = true;
    crate::views::store(st);
    if id == "uv" {
        if st.views.panes[1].kind != ViewKind::Uv {
            crate::views::set_view(st, 1, ViewKind::Uv);
        }
        if !st.views.panes[3].kind.is_3d() {
            crate::views::set_view(st, 3, ViewKind::Perspective);
        }
        st.views.tree = ViewTree::row(0.5, 1, 3);
        st.views.quad = true;
    } else {
        st.views.quad = false;
        // the button beside the view's name brings Blender's quad view
        st.views.tree = ViewTree::cross([0.5, 0.5]);
        if !st.views.panes[3].kind.is_3d() {
            crate::views::set_view(st, 3, ViewKind::Perspective);
        }
        if st.views.panes[1].kind == ViewKind::Uv {
            crate::views::set_view(st, 1, ViewKind::Left);
        }
    }
    crate::views::activate(st, 3);
    st.views.panes.iter_mut().for_each(|p| {
        p.dirty = true;
        p.keep = None;
    });
    st.views.frame_all_views = st.scene.is_some();
    let sub = st.selection.mode.is_sub();
    if st.scene.is_some() && sub == (id == "layout") {
        commands::run(st, "level.toggle_edit");
    }
}

/// Blender's properties editor: a vertical strip of tabs left of the panel. The names
/// are Blender's where it has the tab; Upfit's own panels follow under a line.
pub fn props_strip(st: &mut State, ui: &mut egui::Ui, front: crate::app::Tab) {
    use crate::app::Tab;
    const NAMES: &[(Tab, &str, &str)] = &[
        (Tab::Modify, "Tool", "Tool: every mesh tool with its settings."),
        (Tab::Properties, "Object", "Object: name, parent, position and shape of the selected object."),
        (Tab::Lods, "LODs", "Modifiers: Upfit has one, the generator for levels of detail."),
        (Tab::VertexPaint, "Data", "Data: vertex colours of the mesh."),
        (Tab::Materials, "Material", "Material: shader, colours and textures of the selected material."),
    ];
    let own: Vec<Tab> = st.ws.props_tabs.iter().copied().filter(|t| !NAMES.iter().any(|n| n.0 == *t)).collect();
    egui::Panel::left("props_strip").resizable(false).exact_size(72.0).frame(egui::Frame::new().fill(BG_DARK()).inner_margin(Margin::symmetric(3, 5))).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt("props_strip_scroll").show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let tab = |st: &mut State, ui: &mut egui::Ui, t: Tab, name: &str, tip: &str| {
                let on = t == front;
                let r = ui.add_sized([66.0, 25.0], egui::Button::new(RichText::new(name).size(crate::theme::pt(11.0)).color(if on { STRONG() } else { TEXT_DIM() })).fill(if on { BG() } else { Color32::TRANSPARENT }));
                if on {
                    ui.painter().rect_filled(Rect::from_min_size(r.rect.min, Vec2::new(2.0, r.rect.height())), CornerRadius::ZERO, ACCENT());
                }
                probe(&format!("tab_{t:?}"), r.rect);
                if r.on_hover_text(tip).clicked() {
                    st.props_tab_request = Some(t);
                }
            };
            for (t, name, tip) in NAMES {
                if st.ws.props_tabs.contains(t) {
                    tab(st, ui, *t, name, tip);
                }
            }
            ui.separator();
            for t in own {
                let title = layout::PANELS.iter().find(|p| p.1 == t).map(|p| p.2).unwrap_or("Add-on");
                tab(st, ui, t, title, title);
            }
        });
    });
}

pub fn messages_ui(st: &mut State, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for m in &st.ws.messages {
            ui.add(egui::Label::new(RichText::new(m).size(crate::theme::pt(11.5)).color(TEXT_DIM())).truncate());
        }
    });
}

// ------------------------------------------------------------------------------ menu

pub fn menu(st: &mut State, ui: &mut egui::Ui) {
    ui.set_min_width(230.0);
    for (id, title, tip) in layout::BUILTIN {
        let r = crate::menu::radio(ui, "", st.ws.preset == *id && st.ws.name == *title, *title);
        probe(&format!("ws_{id}"), r.rect);
        if r.on_hover_text(*tip).clicked() {
            ui.close();
            st.ws.todo.push(Todo::Apply(Box::new(layout::builtin(id).unwrap())));
        }
    }
    let saved = st.ws.saved.clone();
    if !saved.is_empty() {
        ui.separator();
        faint(ui, "Saved");
        for (name, path) in saved {
            let r = crate::menu::radio(ui, "", st.ws.name == name, &name);
            probe(&format!("ws_saved_{name}"), r.rect);
            if r.clicked() {
                ui.close();
                st.ws.todo.push(Todo::Import(path));
            }
        }
    }
    ui.separator();
    let title = layout::title_of(&st.ws.preset);
    let r = crate::menu::btn(ui, "", format!("Reset to {title}"));
    probe("ws_reset", r.rect);
    if r.on_hover_text("Panels, keys, mouse and colours back to the built-in workspace this one started from").clicked() {
        ui.close();
        st.ws.todo.push(Todo::Apply(Box::new(layout::builtin(&st.ws.preset).unwrap_or_else(|| layout::builtin("upfit").unwrap()))));
    }
    let m = crate::menu::sub(ui, "", "Panels", |ui| panels_menu(st, ui));
    probe("ws_panels", m.response.rect);
    ui.separator();
    let r = crate::menu::btn(ui, "", "Settings…");
    probe("ws_settings", r.rect);
    if r.on_hover_text("Workspaces, colours, keys, mouse, start screen and Discord").clicked() {
        ui.close();
        st.ws.prefs.open = true;
    }
}

fn panels_menu(st: &mut State, ui: &mut egui::Ui) {
    let kits = crate::modkit_ui::on(st);
    for (n, t, title) in layout::PANELS {
        if *n == "viewport" || (*n == "mod_kits" && !kits) {
            continue;
        }
        let mut on = st.ws.open_panels.contains(n);
        let r = crate::menu::check(ui, layout::tab_about(t).0, &mut on, *title);
        probe(&format!("ws_panel_{n}"), r.rect);
        if r.changed() {
            st.ws.todo.push(Todo::Panel(*t, on));
        }
    }
    ui.separator();
    let l = &mut st.ws.layout;
    for (v, t, n) in [
        (&mut l.view_rows, "Tool rows over the views", "rows"),
        (&mut l.header, "Header row in the view", "header"),
        (&mut l.shelf, "Tool column on the left", "shelf"),
        (&mut l.sidebar, "Transform column on the right", "sidebar"),
        (&mut l.top_bar, "Tool bar under the menu", "top_bar"),
        (&mut l.ribbon, "Command tabs", "ribbon"),
    ] {
        let r = crate::menu::check(ui, "", v, t);
        probe(&format!("ws_bar_{n}"), r.rect);
    }
}

// ------------------------------------------------------------------------------ search

#[derive(Default)]
pub struct Search {
    pub on: bool,
    text: String,
    fresh: bool,
}

impl Search {
    pub fn open(&mut self, filter: &str) {
        self.on = true;
        self.fresh = true;
        self.text = filter.to_string();
    }
}

/// Commands whose name or group holds every word; after them those whose description does.
fn search_hits(q: &str) -> Vec<&'static keys::Action> {
    let has = |t: &str| {
        let t = t.to_lowercase();
        q.split_whitespace().all(|w| t.contains(w))
    };
    let mut v: Vec<(bool, &'static keys::Action)> = keys::ACTIONS
        .iter()
        .filter(|a| !matches!(a.ctx, Ctx::Modal | Ctx::Uv | Ctx::Siren) && a.id != "app.search")
        .filter_map(|a| {
            let name = has(&format!("{} {}", a.title, a.cat));
            (name || has(&format!("{} {} {}", a.title, a.cat, a.desc))).then_some((!name, a))
        })
        .collect();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

fn search_window(st: &mut State, ctx: &egui::Context) {
    if !st.ws.search.on {
        return;
    }
    let mut chosen = None;
    let mut chosen_addon = None;
    let (esc, enter) = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, Key::Escape), i.consume_key(egui::Modifiers::NONE, Key::Enter)));
    egui::Window::new("Search commands").id(egui::Id::unique("ws_search")).title_bar(false).resizable(false).fixed_size([360.0, 330.0]).anchor(egui::Align2::CENTER_TOP, [0.0, 140.0]).show(ctx, |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.ws.search.text).hint_text("Search commands").desired_width(f32::INFINITY));
        probe("search_text", r.rect);
        if std::mem::take(&mut st.ws.search.fresh) {
            r.request_focus();
        }
        let q = st.ws.search.text.to_lowercase();
        let hits = search_hits(&q);
        // the add-ons' commands too (one-click tools, wizards)
        let addon = crate::addon_tools::search_commands(st, &q);
        egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(280.0).show(ui, |ui| {
            for (n, a) in hits.iter().enumerate() {
                let icon = labels(st).icons();
                let text = format!("{}{}  ·  {}", if icon { "\u{a0}".repeat(6) } else { String::new() }, a.title, a.cat);
                let r = ui.add_sized([ui.available_width(), 20.0], egui::Button::new(text).selected(n == 0).shortcut_text(keys::label(a.id)));
                probe(&format!("search_{}", a.id.replace('.', "_")), r.rect);
                if icon && ui.is_rect_visible(r.rect) {
                    icons::paint(ui.painter(), a.id, Pos2::new(r.rect.left() + 13.0, r.rect.center().y), 16.0, if n == 0 { STRONG() } else { TEXT_DIM() });
                }
                // why it cannot run now, asked only for the row under the pointer
                let why = if r.hovered() { commands::blocked(st, a.id) } else { None };
                if icons::tip(r, a.id, why.as_deref()).clicked() || (enter && n == 0) {
                    chosen = Some(a.id);
                }
            }
            for (n, c) in addon.iter().enumerate() {
                let first = hits.is_empty() && n == 0;
                let r = ui.add_sized([ui.available_width(), 20.0], egui::Button::new(format!("{}  ·  {}", c.title, c.name)).selected(first));
                probe(&format!("search_acmd_{}_{}", c.addon, c.id), r.rect);
                let r = if c.help.is_empty() { r } else { r.on_hover_text(&c.help) };
                if r.clicked() || (enter && first) {
                    chosen_addon = Some((c.addon.clone(), c.id.clone()));
                }
            }
            if hits.is_empty() && addon.is_empty() {
                ui.label(RichText::new("No command with that name").color(TEXT_FAINT()));
            }
        });
    });
    if esc || chosen.is_some() || chosen_addon.is_some() {
        st.ws.search.on = false;
        ctx.memory_mut(|m| m.stop_text_input());
    }
    if let Some((addon, id)) = chosen_addon {
        let sel = st.selected;
        crate::addon_tools::run_command(st, &addon, &id, sel);
    }
    if let Some(id) = chosen {
        match commands::blocked(st, id) {
            Some(w) => st.status = format!("{}: {w}", keys::action(id).map(|a| a.title).unwrap_or(id)),
            None => commands::run(st, id),
        }
    }
}

// ------------------------------------------------------------------------------ settings window

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Workspaces,
    Colours,
    Keys,
    Mouse,
    General,
}

#[derive(Default)]
pub struct Prefs {
    pub open: bool,
    page: Page,
    name: String,
    theme_name: String,
    themes: Vec<Theme>,
    themes_read: bool,
    key_filter: String,
    /// waiting for the new key of this action (true = add to its keys, false = replace them)
    pub capture: Option<(&'static str, bool)>,
}

/// The next key press belongs to the key editor. First keyboard handler of the frame.
pub fn capture_key(st: &mut State, ctx: &egui::Context) {
    let Some((id, add)) = st.ws.prefs.capture else { return };
    let got = ctx.input_mut(|i| {
        let k = i.events.iter().find_map(Chord::pressed);
        i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)));
        k
    });
    let Some(c) = got else { return };
    st.ws.prefs.capture = None;
    if c.key == Key::Escape {
        st.status = "Key not changed".into();
        return;
    }
    let mut v = if add { st.ws.keymap.keys(id).to_vec() } else { vec![] };
    if !v.contains(&c) {
        v.push(c);
    }
    st.ws.keymap.set(id, v);
    keys::install(&st.ws.keymap);
    let title = keys::action(id).map(|a| a.title).unwrap_or(id);
    let clash: Vec<&str> = st.ws.keymap.conflicts(id).iter().filter(|x| x.0 == c).filter_map(|x| keys::action(x.1)).map(|a| a.title).collect();
    st.status = if clash.is_empty() { format!("{title}: {}", c.show()) } else { format!("{title}: {} is also used by {}", c.show(), clash.join(", ")) };
    st.ws.changed = true;
}

/// What happened to a settings file or a workspace, on every screen.
pub fn notice(st: &mut State, ctx: &egui::Context) {
    if let Some(n) = crate::settings_file::notices() {
        st.ws.notice = Some(st.ws.notice.take().map_or(n.clone(), |old| format!("{old}\n\n{n}")));
    }
    if let Some(n) = st.ws.notice.clone() {
        let mut close = false;
        egui::Window::new("Workspace").id(egui::Id::unique("ws_notice")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_max_width(440.0);
            ui.label(n);
            ui.add_space(6.0);
            let r = ui.button("OK");
            probe("ws_notice_ok", r.rect);
            close = r.clicked();
        });
        if close {
            st.ws.notice = None;
        }
    }
}

pub fn windows(st: &mut State, ctx: &egui::Context) {
    search_window(st, ctx);
    notice(st, ctx);
    if !st.ws.prefs.open {
        st.ws.prefs.capture = None;
        return;
    }
    if !st.ws.prefs.themes_read {
        st.ws.prefs.themes = crate::workspace::user_themes();
        st.ws.prefs.themes_read = true;
    }
    let mut open = true;
    let screen = ctx.content_rect();
    let size = Vec2::new(880.0, 720.0).min(screen.size() - Vec2::new(60.0, 90.0));
    egui::Window::new("Settings").id(egui::Id::unique("ws_prefs")).open(&mut open).collapsible(false).default_pos(screen.center() - size * 0.5).default_size(size).max_width(size.x).show(ctx, |ui| {
        ui.horizontal(|ui| {
            for (p, t, n) in [(Page::Workspaces, "Workspaces", "workspaces"), (Page::Colours, "Colours", "colours"), (Page::Keys, "Keys", "keys"), (Page::Mouse, "Mouse", "mouse"), (Page::General, "Start and Discord", "general")] {
                let r = ui.selectable_label(st.ws.prefs.page == p, RichText::new(t).size(crate::theme::pt(13.0)).strong());
                probe(&format!("prefs_{n}"), r.rect);
                if r.clicked() {
                    st.ws.prefs.page = p;
                    st.ws.prefs.capture = None;
                }
            }
        });
        ui.separator();
        match st.ws.prefs.page {
            Page::Workspaces => page_workspaces(st, ui),
            Page::Colours => page_colours(st, ui),
            Page::Keys => page_keys(st, ui),
            Page::Mouse => page_mouse(st, ui),
            Page::General => page_general(st, ui),
        }
    });
    st.ws.prefs.open = open;
}

/// A small drawing of a workspace: panels as boxes, bars as strips, in its own colours.
fn preview(ui: &mut egui::Ui, f: &WorkspaceFile, size: Vec2, on: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let t = &f.theme;
    let p = ui.painter_at(r);
    p.rect_filled(r, crate::theme::rad(4), t.color("background_dark"));
    let mut a = r.shrink(3.0);
    a.min.y += 5.0;
    let l = &f.layout;
    for on in [l.top_bar, l.ribbon] {
        if on {
            p.rect_filled(Rect::from_min_size(a.min, Vec2::new(a.width(), 5.0)), CornerRadius::ZERO, t.color("button_active"));
            a.min.y += 7.0;
        }
    }
    fn area(p: &egui::Painter, a: &Area, r: Rect, l: &Layout, t: &Theme) {
        match a {
            Area::Tabs { tabs, .. } => {
                let r = r.shrink(0.75);
                if !tabs.iter().any(|x| x == "viewport") {
                    p.rect_filled(r, CornerRadius::ZERO, t.color("background"));
                    p.rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width(), 3.0)), CornerRadius::ZERO, t.color("border"));
                    for k in 1..((r.height() / 6.0) as usize) {
                        let y = r.top() + 2.0 + k as f32 * 6.0;
                        p.line_segment([Pos2::new(r.left() + 3.0, y), Pos2::new(r.left() + r.width() * 0.7, y)], Stroke::new(1.0, t.color("text_faint")));
                    }
                    return;
                }
                p.rect_filled(r, CornerRadius::ZERO, t.color("view_top"));
                let mut v = r;
                if l.header {
                    p.rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width(), 4.0)), CornerRadius::ZERO, t.color("button_active"));
                    v.min.y += 4.0;
                }
                if l.shelf {
                    p.rect_filled(Rect::from_min_size(v.min, Vec2::new(5.0, v.height())), CornerRadius::ZERO, t.color("button_active"));
                    v.min.x += 5.0;
                }
                if l.sidebar {
                    p.rect_filled(Rect::from_min_max(Pos2::new(v.right() - 12.0, v.top()), v.max), CornerRadius::ZERO, t.color("raised"));
                    v.max.x -= 12.0;
                }
                let s = Stroke::new(1.0, t.color("wire"));
                let car = |r: Rect, c: Stroke| {
                    let q = Rect::from_center_size(r.center(), r.size() * Vec2::new(0.55, 0.3));
                    p.rect_stroke(q, crate::theme::rad(2), c, egui::StrokeKind::Inside);
                };
                if l.views.quad {
                    let c = v.center();
                    p.line_segment([Pos2::new(c.x, v.top()), Pos2::new(c.x, v.bottom())], Stroke::new(1.5, t.color("background_dark")));
                    p.line_segment([Pos2::new(v.left(), c.y), Pos2::new(v.right(), c.y)], Stroke::new(1.5, t.color("background_dark")));
                    for q in [Rect::from_min_max(v.min, c), Rect::from_min_max(Pos2::new(c.x, v.top()), Pos2::new(v.right(), c.y)), Rect::from_min_max(Pos2::new(v.left(), c.y), Pos2::new(c.x, v.bottom()))] {
                        car(q, s);
                    }
                    car(Rect::from_min_max(c, v.max), Stroke::new(2.0, t.color("select_mesh")));
                } else {
                    car(v, Stroke::new(2.0, t.color("select_mesh")));
                }
            }
            Area::LeftRight { at, a, b } => {
                let x = r.left() + r.width() * at;
                area(p, a, Rect::from_min_max(r.min, Pos2::new(x, r.bottom())), l, t);
                area(p, b, Rect::from_min_max(Pos2::new(x, r.top()), r.max), l, t);
            }
            Area::TopBottom { at, a, b } => {
                let y = r.top() + r.height() * at;
                area(p, a, Rect::from_min_max(r.min, Pos2::new(r.right(), y)), l, t);
                area(p, b, Rect::from_min_max(Pos2::new(r.left(), y), r.max), l, t);
            }
        }
    }
    area(&p, &l.dock, a, l, t);
    let c = if on { ACCENT() } else if resp.hovered() { TEXT_DIM() } else { BORDER() };
    p.rect_stroke(r, crate::theme::rad(4), Stroke::new(if on { 2.0 } else { 1.0 }, c), egui::StrokeKind::Inside);
    resp
}

fn page_workspaces(st: &mut State, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        // rows counted here: a wrapped row does not break before a column, and made the window wider than its title bar
        let per_row = (((ui.available_width() + 8.0) / 238.0) as usize).max(1);
        for row in layout::BUILTIN.chunks(per_row) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (id, title, tip) in row {
                    let f = layout::builtin(id).unwrap();
                    let on = st.ws.preset == *id;
                    ui.vertical(|ui| {
                        ui.set_width(230.0);
                        let r = preview(ui, &f, Vec2::new(224.0, 126.0), on);
                        probe(&format!("prefs_ws_{id}"), r.rect);
                        if r.clicked() {
                            st.ws.todo.push(Todo::Apply(Box::new(f)));
                        }
                        ui.label(RichText::new(*title).strong());
                        ui.add(egui::Label::new(RichText::new(*tip).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
                        ui.add_space(6.0);
                    });
                }
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Toolbar labels").strong());
            for (l, id, t) in Labels::ALL {
                let r = ui.radio(labels(st) == l, t);
                probe(&format!("prefs_labels_{id}"), r.rect);
                if r.clicked() {
                    st.ws.layout.labels = id.into();
                    st.ws.changed = true;
                }
            }
        });
        ui.label(RichText::new("Icons only applies to the tool column and the view headers; everything else keeps its names.").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
        ui.separator();
        ui.label(RichText::new("Your workspaces").strong());
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut st.ws.prefs.name).hint_text("Name").desired_width(200.0));
            probe("prefs_name", r.rect);
            let name = st.ws.prefs.name.trim().to_string();
            let r = ui.add_enabled(!name.is_empty(), egui::Button::new("Save current as"));
            probe("prefs_save", r.rect);
            if r.on_hover_text("Panels, views, keys, mouse and colours as they are now").clicked() {
                st.ws.todo.push(Todo::SaveAs(name));
            }
        });
        for (name, path) in st.ws.saved.clone() {
            ui.horizontal(|ui| {
                let r = ui.button("Use");
                probe(&format!("prefs_use_{name}"), r.rect);
                if r.clicked() {
                    st.ws.todo.push(Todo::Import(path.clone()));
                }
                ui.label(name);
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Import file…").clicked() {
                if let Some(p) = rfd::FileDialog::new().set_title("Import a workspace").add_filter("Upfit workspace", &["upfit-workspace"]).pick_file() {
                    st.ws.todo.push(Todo::Import(p));
                }
            }
            if ui.button("Export file…").on_hover_text("One file with panels, keys, mouse and colours, to share").clicked() {
                if let Some(p) = rfd::FileDialog::new().set_title("Export this workspace").add_filter("Upfit workspace", &["upfit-workspace"]).set_file_name(format!("{}.upfit-workspace", st.ws.name)).save_file() {
                    st.ws.todo.push(Todo::Export(p));
                }
            }
        });
    });
}

fn page_colours(st: &mut State, ui: &mut egui::Ui) {
    let mut t = st.ws.theme.clone();
    ui.horizontal_wrapped(|ui| {
        faint(ui, "Theme");
        for id in Theme::BUILTIN {
            let b = Theme::builtin(id).unwrap();
            let r = ui.selectable_label(t.id == id, &b.name);
            probe(&format!("theme_{id}"), r.rect);
            if r.clicked() {
                t = b;
            }
        }
        for b in &st.ws.prefs.themes {
            let r = ui.selectable_label(t.id == b.id, &b.name);
            probe(&format!("theme_user_{}", b.name), r.rect);
            if r.clicked() {
                t = b.clone();
            }
        }
    });
    ui.horizontal(|ui| {
        ui.add(egui::Slider::new(&mut t.ui_scale, 0.8..=1.6).step_by(0.05).text("Size of everything").update_while_editing(false));
        ui.add(egui::Slider::new(&mut t.font_delta, -1.0..=3.0).step_by(0.5).text("Text"));
        ui.add(egui::Slider::new(&mut t.density, 0.7..=1.4).step_by(0.05).text("Spacing"));
        ui.checkbox(&mut t.light, "Light");
    });
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut st.ws.prefs.theme_name).hint_text("Theme name").desired_width(160.0));
        let name = st.ws.prefs.theme_name.trim().to_string();
        let r = ui.add_enabled(!name.is_empty(), egui::Button::new("Save theme"));
        probe("theme_save", r.rect);
        if r.clicked() {
            t.name = name.clone();
            t.id = format!("user-{name}");
            st.status = match crate::workspace::save_theme(&t) {
                Ok(p) => format!("Theme saved to {}", p.display()),
                Err(e) => e,
            };
            st.ws.prefs.themes_read = false;
        }
    });
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let mut group = "";
        ui.columns(2, |cols| {
            let mut col = 0;
            for (key, label, g, _) in TOKENS {
                if *g != group {
                    group = g;
                    col = usize::from(matches!(*g, "Buttons" | "3D views"));
                    cols[col].add_space(4.0);
                    cols[col].label(RichText::new(*g).strong());
                }
                cols[col].horizontal(|ui| {
                    let mut c = t.color(key);
                    let r = ui.color_edit_button_srgba(&mut c);
                    probe(&format!("token_{key}"), r.rect);
                    if r.changed() {
                        t.set(key, c.to_opaque());
                    }
                    ui.label(*label);
                    if st.ws.theme.colors.get(*key) != base_theme(&t).colors.get(*key) && ui.small_button("Reset").clicked() {
                        match base_theme(&t).colors.get(*key) {
                            Some(v) => t.colors.insert(key.to_string(), v.clone()),
                            None => t.colors.remove(*key),
                        };
                    }
                });
            }
        });
    });
    if t != st.ws.theme {
        st.ws.theme = t;
        st.ws.theme_changed = true;
        st.ws.changed = true;
    }
}

fn base_theme(t: &Theme) -> Theme {
    Theme::builtin(&t.id).unwrap_or_default()
}

fn page_keys(st: &mut State, ui: &mut egui::Ui) {
    let mut km: Keymap = st.ws.keymap.clone();
    ui.horizontal(|ui| {
        faint(ui, "Keys of");
        for p in Preset::ALL {
            let r = ui.selectable_label(km.base == p, p.label());
            probe(&format!("keys_base_{}", p.label().to_lowercase()), r.rect);
            if r.clicked() && km.base != p {
                km = Keymap::preset(p);
            }
        }
        ui.separator();
        let r = ui.add(egui::TextEdit::singleline(&mut st.ws.prefs.key_filter).hint_text("Search commands or keys").desired_width(190.0));
        probe("keys_filter", r.rect);
        let r = ui.add_enabled(!km.changes.is_empty(), egui::Button::new("Reset all"));
        probe("keys_reset_all", r.rect);
        if r.clicked() {
            km.reset_all();
        }
        let n = km.conflict_count();
        if n > 0 {
            ui.label(RichText::new(format!("{n} key{} used twice", if n == 1 { "" } else { "s" })).color(ORANGE()));
        }
    });
    ui.separator();
    let q = st.ws.prefs.key_filter.to_lowercase();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let mut cat = "";
        for a in keys::ACTIONS {
            let list = km.keys(a.id).iter().map(Chord::show).collect::<Vec<_>>().join("   ");
            if !q.split_whitespace().all(|w| a.title.to_lowercase().contains(w) || a.cat.to_lowercase().contains(w) || list.to_lowercase().split_whitespace().any(|k| k == w)) {
                continue;
            }
            if a.cat != cat {
                cat = a.cat;
                ui.add_space(6.0);
                ui.label(RichText::new(cat).strong());
            }
            let id = a.id.replace('.', "_");
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 20.0;
                let start = ui.cursor().min;
                cell(ui, 230.0, RichText::new(a.title));
                let r = ui.interact(Rect::from_min_size(start, Vec2::new(230.0, 20.0)), egui::Id::unique(("keytip", a.id)), Sense::hover());
                probe(&format!("keyname_{id}"), r.rect);
                icons::tip(r, a.id, None);
                let waiting = st.ws.prefs.capture == Some((a.id, false)) || st.ws.prefs.capture == Some((a.id, true));
                let t = if waiting { "Press a key…".to_string() } else if list.is_empty() { "–".into() } else { list };
                let r = ui.add_sized([150.0, 20.0], egui::Button::new(RichText::new(t).color(if waiting { STRONG() } else { TEXT() })).fill(if waiting { crate::theme::ON() } else { theme::BTN() }).truncate());
                probe(&format!("key_{id}"), r.rect);
                if r.on_hover_text("Click, then press the new key (Esc keeps the old one)").clicked() {
                    st.ws.prefs.capture = Some((a.id, false));
                }
                let r = ui.small_button("+");
                probe(&format!("keyadd_{id}"), r.rect);
                if r.on_hover_text("Add another key").clicked() {
                    st.ws.prefs.capture = Some((a.id, true));
                }
                let r = ui.add_enabled(!km.keys(a.id).is_empty(), egui::Button::new("Clear").small());
                probe(&format!("keyclear_{id}"), r.rect);
                if r.clicked() {
                    km.set(a.id, vec![]);
                }
                let mine = km.changes.contains_key(a.id);
                let r = ui.add_enabled(mine, egui::Button::new("Reset").small());
                probe(&format!("keyreset_{id}"), r.rect);
                if r.clicked() {
                    km.reset(a.id);
                }
                let clash = km.conflicts(a.id);
                if clash.is_empty() {
                    ui.label(RichText::new(if mine { "your key".to_string() } else { format!("{} · {}", km.base.label(), a.ctx.label()) }).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
                } else {
                    let t = clash.iter().map(|(c, o)| format!("{} is also {}", c.show(), keys::action(o).map(|x| x.title).unwrap_or(o))).collect::<Vec<_>>().join("; ");
                    let r = ui.add(egui::Label::new(RichText::new(t).size(crate::theme::pt(11.0)).color(ORANGE())).truncate());
                    probe(&format!("keyclash_{id}"), r.rect);
                }
            });
        }
    });
    if km != st.ws.keymap {
        st.ws.keymap = km;
        keys::install(&st.ws.keymap);
        st.ws.changed = true;
    }
}

fn cell(ui: &mut egui::Ui, w: f32, t: RichText) {
    ui.allocate_ui_with_layout(Vec2::new(w, 20.0), Lay::left_to_right(Align::Center), |ui| {
        ui.set_width(w);
        ui.add(egui::Label::new(t).truncate());
    });
}

fn page_general(st: &mut State, ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.label(RichText::new("When Upfit starts").strong());
    ui.horizontal(|ui| crate::launcher::start_setting(st, ui, "prefs"));
    ui.label(RichText::new("File > Start screen brings the start screen back at any time.").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
    ui.add_space(8.0);
    ui.separator();
    ui.label(RichText::new("Discord").strong());
    crate::presence::setting(st, ui);
    crate::updates::setting(st, ui);
    ui.allocate_space(ui.available_size());
}

fn page_mouse(st: &mut State, ui: &mut egui::Ui) {
    let mut n = st.ws.nav.clone();
    ui.horizontal(|ui| {
        faint(ui, "Mouse of");
        for p in Preset::ALL {
            let r = ui.selectable_label(n == NavStyle::preset(p), p.label());
            probe(&format!("nav_{}", p.label().to_lowercase()), r.rect);
            if r.clicked() {
                n = NavStyle::preset(p);
            }
        }
    });
    ui.separator();
    for (label, list) in [("Turn the view", &mut n.orbit), ("Move the view", &mut n.pan), ("Zoom (besides the wheel)", &mut n.zoom), ("Field of view", &mut n.fov)] {
        ui.horizontal_wrapped(|ui| {
            cell(ui, 170.0, RichText::new(label));
            let mut gone = None;
            for (i, b) in list.iter_mut().enumerate() {
                ui.push_id((label, i), |ui| {
                    ui.checkbox(&mut b.ctrl, crate::keys::words("Ctrl"));
                    ui.checkbox(&mut b.shift, "Shift");
                    ui.checkbox(&mut b.alt, "Alt");
                    egui::ComboBox::from_id_salt("btn").width(120.0).selected_text(MouseBind::new(b.btn, false, false, false).show()).show_ui(ui, |ui| {
                        for x in [Btn::Left, Btn::Middle, Btn::Right, Btn::Both] {
                            ui.selectable_value(&mut b.btn, x, MouseBind::new(x, false, false, false).show());
                        }
                    });
                    if ui.small_button("Remove").clicked() {
                        gone = Some(i);
                    }
                    if *b == MouseBind::new(Btn::Left, false, false, false) {
                        ui.label(RichText::new("A plain left drag also selects and moves things").size(crate::theme::pt(11.0)).color(ORANGE()));
                    }
                });
                ui.add_space(8.0);
            }
            if let Some(i) = gone {
                list.remove(i);
            }
            if list.len() < 4 && ui.small_button("Add").clicked() {
                list.push(MouseBind::new(Btn::Middle, false, false, false));
            }
        });
    }
    ui.separator();
    for (v, t) in [
        (&mut n.zoom_to_cursor, "Zoom towards the cursor (Front, Top, ... views)"),
        (&mut n.invert_wheel, "Turn the wheel direction around"),
        (&mut n.invert_orbit, "Turn the orbit direction around"),
        (&mut n.orbit_selection, "Orbit around the selection"),
        (&mut n.orbit_leaves_fixed, "Orbiting in a Front, Top, ... view turns it into a free view"),
        (&mut n.right_drag_selects, "A right drag draws the selection shape (a right-click still opens the menu)"),
        (&mut n.wheel_speed_keys, "Shift / Ctrl with the wheel: faster / slower"),
    ] {
        ui.checkbox(v, crate::keys::words(t));
    }
    if n != st.ws.nav {
        st.ws.nav = n;
        st.ws.changed = true;
    }
}
