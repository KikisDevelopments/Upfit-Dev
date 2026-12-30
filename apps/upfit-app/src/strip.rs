//! The strip of tools above the 3D views (round 190): one raised row of icons in a wide window, two in a
//! narrow one. What does not fit waits behind the "more" button at its end, never outside the window.
//! Every tool names itself, with its key in the current key layout, in its tool tip.

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Response, RichText, Sense, Stroke, Vec2};

use crate::app::State;
use crate::icons::{self, Labels};
use crate::keys;
use crate::lasso::Shape;
use crate::mesh_gizmo::{GMode, Orient};
use crate::scene::{LodFilter, LodTag};
use crate::selection::SelectMode;
use crate::selection_ui::SelOp;
use crate::theme::{self, STRONG, TEXT, TEXT_DIM};
use crate::ui_script::{probe, probe_in};
use crate::views::Shading;

/// A tool is a square of this size, `STEP` apart from the next; a group adds its margin.
const KEY: f32 = 24.0;
const STEP: f32 = 25.0;
const H: f32 = 28.0;
const PAD: f32 = 3.0;
const GAP: f32 = 5.0;
const EDGE: f32 = 5.0;
const MORE: f32 = KEY + 2.0 * PAD;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Level,
    Shape,
    Tool,
    Axes,
    Pivot,
    Ops,
    Grow,
    Hide,
    View,
    Show,
    Lod,
    Frame,
}

/// Object level: everything that shows the car first; growing a selection means nothing there.
const OBJECT: &[Group] = &[Group::Level, Group::Shape, Group::Ops, Group::Hide, Group::View, Group::Show, Group::Lod, Group::Frame, Group::Grow];
/// Vertex to element level: the tools that move what is selected come first.
const MESH: &[Group] = &[Group::Level, Group::Shape, Group::Tool, Group::Axes, Group::Pivot, Group::Grow, Group::Ops, Group::Hide, Group::View, Group::Show, Group::Lod, Group::Frame];
const NO_DOC: &[Group] = &[Group::View, Group::Show, Group::Lod, Group::Frame];

/// What the width of a group depends on.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    pub mesh_level: bool,
    pub no_doc: bool,
    pub split: bool,
    pub brush: bool,
    pub soft: bool,
    pub names: bool,
}

const VALUE: f32 = 50.0;
const FALLOFF: f32 = 84.0;
const PICKER: f32 = 44.0;

impl Group {
    fn width(self, f: &Facts) -> f32 {
        let (keys, more) = match self {
            Group::Level => (5, 0.0),
            Group::Shape => (4, if f.brush { VALUE + 1.0 } else { 0.0 }),
            Group::Tool => (4, 0.0),
            Group::Axes => (8, 0.0),
            Group::Pivot => (7, VALUE + 1.0 + if f.soft { VALUE + FALLOFF + STEP + 2.0 } else { 0.0 }),
            Group::Ops => (3, 0.0),
            Group::Grow => (4, 0.0),
            Group::Hide => (3, 0.0),
            Group::View => (5, PICKER + 1.0),
            Group::Show => (4, 0.0),
            Group::Lod => (6, 0.0),
            Group::Frame => (3, 0.0),
        };
        // names instead of icons (Settings, "Toolbar labels"): about three times as wide
        let step = if f.names { 74.0 } else { STEP };
        keys as f32 * step - 1.0 + more + 2.0 * PAD
    }
}

/// Where each group stands: the rows from left to right, and what waits behind "more".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub rows: Vec<Vec<(Group, f32)>>,
    pub more: Vec<Group>,
    /// left edge of the "more" button in the last row
    pub more_at: f32,
}

/// One row in a wide window, two in a narrow one.
pub fn rows_for(window: f32) -> usize {
    if window >= 1600.0 { 1 } else { 2 }
}

pub fn plan(f: &Facts, room: f32, rows: usize) -> Plan {
    let order = if f.no_doc { NO_DOC } else if f.mesh_level { MESH } else { OBJECT };
    let order: Vec<Group> = order.iter().copied().filter(|g| !(f.split && *g == Group::View)).collect();
    let lay = |reserve: f32| {
        let mut p = Plan { rows: vec![vec![]; rows], ..Default::default() };
        let mut x = vec![0.0f32; rows];
        for &g in &order {
            let w = g.width(f);
            // the first row with room, so that a short group fills the end of a row
            match (0..rows).find(|&r| x[r] + w <= room - if r + 1 == rows { reserve } else { 0.0 }) {
                Some(r) => {
                    p.rows[r].push((g, x[r]));
                    x[r] += w + GAP;
                }
                None => p.more.push(g),
            }
        }
        while p.rows.len() > 1 && p.rows.last().is_some_and(Vec::is_empty) {
            p.rows.pop();
        }
        p.more_at = x[p.rows.len() - 1];
        p
    };
    let p = lay(0.0);
    if p.more.is_empty() { p } else { lay(MORE + GAP) }
}

pub fn height(rows: usize) -> f32 {
    EDGE * 2.0 + rows as f32 * H + rows.saturating_sub(1) as f32 * GAP
}

fn facts(st: &State) -> Facts {
    Facts {
        mesh_level: st.selection.mode.is_sub(),
        no_doc: st.scene.as_ref().is_none_or(|s| s.doc.is_none()),
        split: st.views.quad,
        brush: st.lasso.shape == Shape::Circle,
        soft: st.gizmo.soft,
        names: Labels::parse(&st.ws.layout.labels) == Labels::Text,
    }
}

fn plan_of(st: &State, ctx: &egui::Context, width: f32) -> Plan {
    plan(&facts(st), width - 2.0 * EDGE, rows_for(ctx.content_rect().width()))
}

/// Height the strip needs in a view area this wide.
pub fn measure(st: &State, ctx: &egui::Context, width: f32) -> f32 {
    height(plan_of(st, ctx, width).rows.len())
}

/// One line for scripts: `stripdump`.
pub fn dump(st: &State) -> String {
    let p = &st.views.strip;
    let names = |v: &[(Group, f32)]| v.iter().map(|g| format!("{:?}", g.0)).collect::<Vec<_>>().join(" ");
    format!("strip: {} rows [{}] more [{}] open {}", p.rows.len(), p.rows.iter().map(|r| names(r)).collect::<Vec<_>>().join(" / "), p.more.iter().map(|g| format!("{g:?}")).collect::<Vec<_>>().join(" "), st.views.strip_more)
}

// ------------------------------------------------------------------------------ drawing

/// The raised surface of a group, to be filled in behind what is drawn next.
fn surface(ui: &egui::Ui, r: Rect) {
    let f = theme::raised();
    ui.painter().add(f.shadow.as_shape(r, f.corner_radius));
    ui.painter().rect(r, f.corner_radius, f.fill, f.stroke, egui::StrokeKind::Inside);
    theme::lit_edge(ui.painter(), r);
}

fn group_at(st: &mut State, ui: &mut egui::Ui, g: Group, at: Pos2, f: &Facts) {
    let r = Rect::from_min_size(at, Vec2::new(g.width(f), H));
    surface(ui, r);
    let inner = Rect::from_min_max(r.min + Vec2::new(PAD, 2.0), r.max - Vec2::new(PAD, 2.0));
    let mut u = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt(("strip", g as u8)).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let s = u.spacing_mut();
    s.item_spacing = Vec2::new(STEP - KEY, 0.0);
    s.button_padding = Vec2::new(4.0, 2.0);
    s.interact_size.y = KEY - 2.0;
    draw(st, &mut u, g);
}

pub fn show(st: &mut State, ui: &mut egui::Ui, strip: Rect) {
    ui.painter().rect_filled(strip, CornerRadius::ZERO, theme::BG());
    let ctx = ui.ctx().clone();
    let (f, p) = (facts(st), plan_of(st, &ctx, strip.width()));
    let mut u = ui.new_child(egui::UiBuilder::new().max_rect(strip).id_salt("view_strip"));
    u.set_clip_rect(strip.intersect(ui.clip_rect()));
    let min = strip.min + Vec2::splat(EDGE);
    for (k, row) in p.rows.iter().enumerate() {
        for &(g, x) in row {
            group_at(st, &mut u, g, min + Vec2::new(x, k as f32 * (H + GAP)), &f);
        }
    }
    probe("strip", strip);
    if p.more.is_empty() {
        st.views.strip_more = false;
    } else {
        let at = min + Vec2::new(p.more_at, (p.rows.len() - 1) as f32 * (H + GAP));
        let r = Rect::from_min_size(at, Vec2::new(MORE, H));
        surface(&u, r);
        let kr = Rect::from_min_size(at + Vec2::new(PAD, 2.0), Vec2::splat(KEY));
        let resp = u.interact(kr, u.scope_id().with("more"), Sense::click());
        let open = st.views.strip_more;
        face(&u, kr, &resp, open, false, true);
        for k in -1..=1 {
            u.painter().circle_filled(kr.center() + Vec2::new(k as f32 * 5.0, 0.0), 1.6, if open { STRONG() } else { TEXT() });
        }
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, "More tools"));
        probe_in(&u, "strip_more", kr);
        let resp = icons::tip_text(resp, "More tools", "The tools that do not fit beside each other at this width.", None);
        if resp.clicked() {
            st.views.strip_more = !open;
        }
        if st.views.strip_more {
            more_panel(st, &ctx, strip, &p, &f, kr, !open);
        }
    }
    st.views.strip = p;
}

/// The tools without a place in the rows, on a panel under the strip. It stays open while tools on it
/// are used and closes with a click beside it.
fn more_panel(st: &mut State, ctx: &egui::Context, strip: Rect, p: &Plan, f: &Facts, button: Rect, just: bool) {
    let room = (strip.width() - 24.0).max(200.0);
    let (mut at, mut spots, mut wide) = (Vec2::ZERO, vec![], 0.0f32);
    for &g in &p.more {
        let w = g.width(f);
        if at.x > 0.0 && at.x + w > room {
            at = Vec2::new(0.0, at.y + H + GAP);
        }
        spots.push((g, at));
        at.x += w + GAP;
        wide = wide.max(at.x - GAP);
    }
    let size = Vec2::new(wide, at.y + H);
    let left = (button.right() - size.x - 16.0).clamp(strip.left() + 4.0, (strip.right() - size.x - 20.0).max(strip.left() + 4.0));
    let out = egui::Area::new(egui::Id::unique("strip_more_panel")).order(egui::Order::Middle).fixed_pos(Pos2::new(left, strip.bottom() + 2.0)).show(ctx, |ui| {
        egui::Frame::new()
            .fill(theme::BG())
            .stroke(Stroke::new(1.0, theme::BORDER()))
            .corner_radius(CornerRadius::same(6))
            .shadow(egui::Shadow { offset: [0, 5], blur: 14, spread: 0, color: theme::shade(150) })
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                for (g, d) in spots {
                    group_at(st, ui, g, r.min + d, f);
                }
            });
    });
    if just {
        ctx.move_to_top(out.response.layer_id);
    }
    probe("strip_more_panel", out.response.rect);
    let beside = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()).is_some_and(|p| !out.response.rect.contains(p) && !button.contains(p));
    if beside && !egui::Popup::is_any_open(ctx) {
        st.views.strip_more = false;
    }
}

/// The field behind a tool.
fn face(ui: &egui::Ui, r: Rect, resp: &Response, on: bool, main: bool, enabled: bool) {
    let fill = if on && main {
        theme::ACCENT()
    } else if on {
        theme::ON()
    } else if enabled && resp.hovered() {
        theme::BTN_HOVER()
    } else {
        Color32::TRANSPARENT
    };
    let edge = if resp.has_focus() {
        Stroke::new(2.0, theme::FOCUS())
    } else {
        Stroke::new(1.0, if on && !main { theme::ON_EDGE() } else { Color32::TRANSPARENT })
    };
    ui.painter().rect(r, theme::rad(4), fill, edge, egui::StrokeKind::Inside);
}

struct Key<'a> {
    icon: &'a str,
    name: &'a str,
    on: bool,
    /// the selection level: the one blue tool
    main: bool,
    enabled: bool,
    col: Option<Color32>,
}

impl<'a> Key<'a> {
    fn new(icon: &'a str, name: &'a str, on: bool) -> Self {
        Key { icon, name, on, main: false, enabled: true, col: None }
    }

    fn show(self, st: &State, ui: &mut egui::Ui, id: &str) -> Response {
        let sense = if self.enabled { Sense::click() } else { Sense::hover() };
        let col = if self.on && self.main {
            theme::MAIN_TEXT()
        } else if !self.enabled {
            theme::OFF_TEXT()
        } else if let Some(c) = self.col.filter(|_| self.on) {
            c
        } else if self.on {
            STRONG()
        } else {
            TEXT()
        };
        let resp = if Labels::parse(&st.ws.layout.labels) == Labels::Text {
            let g = ui.painter().layout_no_wrap(self.name.to_string(), egui::FontId::proportional(theme::pt(12.0)), col);
            let (r, resp) = ui.allocate_exact_size(Vec2::new((g.size().x + 10.0).max(KEY), KEY), sense);
            face(ui, r, &resp, self.on, self.main, self.enabled);
            ui.painter().galley(r.center() - g.size() * 0.5, g, col);
            resp
        } else {
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(KEY), sense);
            face(ui, r, &resp, self.on, self.main, self.enabled);
            icons::paint(ui.painter(), self.icon, r.center(), 16.0, col);
            resp
        };
        let (name, on, enabled) = (self.name.to_string(), self.on, self.enabled);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, &name));
        if !id.is_empty() {
            probe_in(ui, id, resp.rect);
        }
        resp
    }
}

/// "Name  (key)" with the key of the current key layout.
fn title(name: &str, action: &str) -> String {
    let k = keys::label(action);
    if k.is_empty() { name.into() } else { format!("{name}  ({k})") }
}

fn draw(st: &mut State, ui: &mut egui::Ui, g: Group) {
    match g {
        Group::Level => levels(st, ui),
        Group::Shape => shapes(st, ui),
        Group::Tool => tools(st, ui),
        Group::Axes => axes(st, ui),
        Group::Pivot => pivot(st, ui),
        Group::Ops => ops(st, ui, 0..3),
        Group::Grow => ops(st, ui, 3..6),
        Group::Hide => ops(st, ui, 6..9),
        Group::View => view(st, ui),
        Group::Show => shown(st, ui),
        Group::Lod => lods(st, ui),
        Group::Frame => crate::views::strip_frames(st, ui),
    }
}

/// A tool of an action: its name, key and explanation come from the key table.
pub fn action(st: &State, ui: &mut egui::Ui, id: &str, name: &str, on: bool, probe: &str) -> Response {
    icons::tip(Key::new(id, name, on).show(st, ui, probe), id, None)
}

fn levels(st: &mut State, ui: &mut egui::Ui) {
    for m in SelectMode::ALL {
        let k = Key { main: true, ..Key::new(m.action(), m.label(), st.selection.mode == m) };
        let r = icons::tip(k.show(st, ui, &format!("level_{}", m.label().to_lowercase())), m.action(), None);
        if r.clicked() {
            crate::selection_ui::set_mode(st, m);
        }
    }
}

fn shapes(st: &mut State, ui: &mut egui::Ui) {
    for s in [Shape::Rect, Shape::Circle, Shape::Lasso] {
        let id = format!("select.{}", if s == Shape::Rect { "box" } else { s.key() });
        if action(st, ui, &id, s.label(), st.lasso.shape == s, &format!("shape_{}", s.key())).clicked() {
            crate::lasso::set_shape(st, s);
        }
    }
    if st.lasso.shape == Shape::Circle {
        let r = ui.add_sized([VALUE, KEY - 4.0], egui::DragValue::new(&mut st.lasso.radius).range(4.0..=400.0).speed(0.5).suffix(" px")).on_hover_text("Brush radius ([ / ])");
        probe_in(ui, "brush_radius", r.rect);
    }
    let r = Key::new("object.copy", "Through", st.sub.through).show(st, ui, "select_through");
    if icons::tip_text(r, "Through", "Select through: rectangles also take back-facing vertices / edges / faces (off = ignore back faces)", None).clicked() {
        st.sub.through = !st.sub.through;
    }
}

fn ops(st: &mut State, ui: &mut egui::Ui, part: std::ops::Range<usize>) {
    let polygon = st.selection.mode.uses_faces();
    let vertex = st.selection.mode == SelectMode::Vertex;
    const OPS: [(SelOp, &str, &str); 9] = [
        (SelOp::All, "All", "select.all"),
        (SelOp::None, "None", "select.none"),
        (SelOp::Invert, "Invert", "select.invert"),
        (SelOp::Grow, "Grow", "select.grow"),
        (SelOp::Shrink, "Shrink", "select.shrink"),
        (SelOp::Connected, "Connected", "select.connected"),
        (SelOp::HideSelected, "Hide", "view.hide"),
        (SelOp::UnhideAll, "Unhide", "view.unhide"),
        (SelOp::IsolateSelected, "Isolate", "select.isolate"),
    ];
    let with_loop = part.start == 3;
    for (op, name, id) in &OPS[part] {
        let enabled = match op {
            SelOp::Grow | SelOp::Connected => polygon || vertex,
            SelOp::Shrink => polygon,
            SelOp::HideSelected | SelOp::IsolateSelected => polygon || st.selection.mode == SelectMode::Object,
            _ => true,
        };
        let r = ui.add_enabled_ui(enabled, |ui| Key { enabled, ..Key::new(id, name, false) }.show(st, ui, &format!("sel_{}", name.to_lowercase()))).inner;
        if icons::tip(r, id, (!enabled).then_some("not at this level")).clicked() {
            st.sel_op(*op);
        }
    }
    if with_loop {
        // edge loop (the core's SubSelection::edge_loop)
        let enabled = st.selection.mode == SelectMode::Edge;
        let r = ui.add_enabled_ui(enabled, |ui| Key { enabled, ..Key::new("select.loop", "Loop", false) }.show(st, ui, "sel_loop")).inner;
        if icons::tip(r, "select.loop", (!enabled).then_some("switch to the edge level first")).clicked() {
            crate::subsel::edge_loop(st);
        }
    }
}

fn shown(st: &mut State, ui: &mut egui::Ui) {
    let r = Key::new("tree.light", "Emissive glow", st.glow).show(st, ui, "show_glow");
    if icons::tip_text(r, "Emissive glow", "Lets lamps and other glowing materials shine in the views.", None).clicked() {
        st.glow = !st.glow;
        st.viewport_dirty = true;
    }
    let has_vc = st.scene.as_ref().is_some_and(|s| s.has_vertex_colors);
    let r = Key::new("panel.vpaint", "Tint by vertex colours", st.vertex_colors).show(st, ui, "show_vcol");
    if icons::tip_text(r, "Tint by vertex colours", if has_vc { "Shows the first set of vertex colours over the textures. Also in the View menu." } else { "This file has no vertex colours" }, None).clicked() {
        st.vertex_colors = !st.vertex_colors;
        st.viewport_dirty = true;
    }
    let r = Key::new("view.isolate", "Isolate", st.isolate).show(st, ui, "show_isolate");
    if icons::tip_text(r, &title("Isolate", "view.isolate"), "Ghost everything outside the selection", None).clicked() {
        st.isolate = !st.isolate;
        st.draws_dirty = true;
    }
    let r = Key::new("mode.selected", "Selected mode", st.selmode.on).show(st, ui, "sel_toggle");
    if icons::tip_text(r, &title("Selected mode", "mode.selected"), "On: tools act on the whole selection, wherever you click or drag. Off (as ZModeler starts): tools act on the vertex / edge / face / object under the cursor; Modify buttons arm a tool for the next click.", None).clicked() {
        crate::selected_mode::toggle(st);
    }
}

fn lods(st: &mut State, ui: &mut egui::Ui) {
    let have: Vec<LodTag> = st.scene.as_ref().map(|s| s.lods.clone()).unwrap_or_default();
    for (l, icon) in [(LodFilter::L(0), "tree.l0"), (LodFilter::L(1), "tree.l1"), (LodFilter::L(2), "tree.l2"), (LodFilter::L(3), "tree.l3"), (LodFilter::L(4), "tree.l4"), (LodFilter::All, "panel.lods")] {
        let present = match l {
            LodFilter::L(k) => have.contains(&LodTag::L(k)),
            LodFilter::All => true,
        };
        let name = l.label();
        // an empty level can still be chosen, as before: it only looks quiet
        let k = Key::new(icon, &name, st.lod == l);
        let r = if present || st.lod == l { k.show(st, ui, &format!("lod_{}", name.to_lowercase())) } else { quiet(k, st, ui, &format!("lod_{}", name.to_lowercase())) };
        let (t, d) = if l == LodFilter::All { ("All levels of detail".to_string(), "Show the meshes of every LOD slot") } else { (format!("Level of detail {name}"), if present { "Show this level only (compound LOD slots)" } else { "no meshes in this LOD slot" }) };
        if icons::tip_text(r, &t, d, None).clicked() {
            st.set_lod(l);
        }
    }
}

/// Works, but there is nothing behind it.
fn quiet(k: Key, st: &State, ui: &mut egui::Ui, id: &str) -> Response {
    ui.scope(|ui| {
        ui.multiply_opacity(0.45);
        k.show(st, ui, id)
    })
    .inner
}

fn view(st: &mut State, ui: &mut egui::Ui) {
    let i = st.views.main_active();
    crate::views::strip_picker(st, ui, i, PICKER);
    if !st.views.panes[i].kind.is_3d() {
        return;
    }
    let sh = st.views.panes[i].shading;
    for (s, id) in [(Shading::Wire, "view.wire"), (Shading::Solid, "view.solid"), (Shading::Textured, "view.textured")] {
        if action(st, ui, id, s.label(), sh == s, &format!("shade_{i}_{}", s.key())).clicked() {
            crate::views::set_shading(st, i, s);
            crate::views::activate(st, i);
        }
    }
    if action(st, ui, "view.grid", "Grid", st.views.panes[i].grid, &format!("grid_{i}")).clicked() {
        crate::views::toggle_grid(st, i);
    }
    let n = crate::refimage_ui::count(st, st.views.panes[i].kind);
    let r = Key::new("view.ref_image", "Reference images", n > 0).show(st, ui, &format!("ref_menu_{i}"));
    egui::Popup::menu(&r).show(|ui| {
        ui.set_min_width(200.0);
        let k = st.views.panes[i].kind;
        crate::refimage_ui::menu_items(st, ui, k);
    });
    icons::tip_text(r, &if n > 0 { format!("Reference images ({n})") } else { "Reference images".into() }, "Reference images (blueprints) of this view", None);
}

/// Gizmo mode: what a plain drag does.
fn tools(st: &mut State, ui: &mut egui::Ui) {
    use crate::selected_mode::Tool;
    let select = st.selmode.tool == Tool::Select;
    let r = Key::new("tool.select", "Select", select).show(st, ui, "tool_select");
    if icons::tip_text(r, &title("Select tool", "tool.select"), "Click selects, drag draws a rectangle. The gizmo handles still move the selection.", None).clicked() {
        st.selmode.tool = Tool::Select;
    }
    for (m, id) in [(GMode::Move, "tool.move"), (GMode::Rotate, "tool.rotate"), (GMode::Scale, "tool.scale")] {
        let low = m.label().to_lowercase();
        let r = Key::new(id, m.label(), st.gizmo.mode == m && !select).show(st, ui, &format!("gizmo_mode_{low}"));
        if st.gizmo.mode == m && select {
            // the gizmo handles still show this mode
            ui.painter().hline(r.rect.shrink(5.0).x_range(), r.rect.bottom() - 2.5, Stroke::new(1.5, TEXT()));
        }
        if icons::tip_text(r, &title(&format!("{} tool", m.label()), id), &format!("Drag the selection (Selected mode on) or the element under the cursor (off); the gizmo shows {low} handles"), None).clicked() {
            st.gizmo.mode = m;
            st.selmode.tool = Tool::Transform;
        }
    }
}

/// Orientation of the gizmo and its axis locks.
fn axes(st: &mut State, ui: &mut egui::Ui) {
    for (o, icon, what) in [(Orient::World, "axes.reset_world", "The gizmo turns with the world's axes"), (Orient::Local, "axes.pivot", "The gizmo turns with the object's own axes"), (Orient::Screen, "panel.viewport", "The gizmo faces the screen")] {
        let r = Key::new(icon, o.label(), st.gizmo.orient == o).show(st, ui, &format!("orient_{}", o.label().to_lowercase()));
        if icons::tip_text(r, &format!("{} axes", o.label()), what, None).clicked() {
            st.gizmo.orient = o;
        }
    }
    let cols = theme::axes();
    for k in 0..3 {
        let (n, id) = (["X", "Y", "Z"][k], ["axis.x", "axis.y", "axis.z"][k]);
        let on = st.gizmo.lock[k];
        let r = Key { col: theme::depth().then_some(cols[k]), ..Key::new(id, n, on) }.show(st, ui, &format!("lock_{}", n.to_lowercase()));
        let only = keys::label(["axis.only_x", "axis.only_y", "axis.only_z"][k]);
        let planes = keys::label("axis.planes");
        let mut more = String::from("The drag may move along this axis.");
        if !only.is_empty() {
            more += &format!(" {only} = only this axis.");
        }
        if !planes.is_empty() {
            more += &format!(" {planes} cycles planes.");
        }
        if icons::tip_text(r, &title(&format!("Axis lock {n}"), id), &more, None).clicked() {
            st.gizmo.lock[k] = !on;
            if !st.gizmo.lock.iter().any(|x| *x) {
                st.gizmo.lock = [true; 3];
            }
        }
    }
    // ZModeler's H / V axis buttons = screen horizontal / vertical (Screen orientation with the
    // X / Y screen axis free) - follow the view the drag starts in, so an ortho Front view's H is world X,
    // its V world Y
    for (k, name, icon, tip) in [(0usize, "H", "uv.lock_u", "Screen-horizontal axis of the view you drag in (ZModeler H)"), (1, "V", "uv.lock_v", "Screen-vertical axis of the view you drag in (ZModeler V)")] {
        let on = st.gizmo.orient == Orient::Screen && st.gizmo.lock[k];
        let r = Key::new(icon, name, on).show(st, ui, &format!("lock_{}", name.to_lowercase()));
        if icons::tip_text(r, name, tip, None).clicked() {
            if st.gizmo.orient != Orient::Screen {
                st.gizmo.orient = Orient::Screen;
                st.gizmo.lock = [k == 0, k == 1, false];
            } else {
                st.gizmo.lock[k] = !on;
                st.gizmo.lock[2] = false;
                if !st.gizmo.lock[0] && !st.gizmo.lock[1] {
                    st.gizmo.lock = [true, true, false];
                }
            }
        }
    }
}

/// Pivot, snapping, soft selection.
fn pivot(st: &mut State, ui: &mut egui::Ui) {
    let r = Key::new("axes.centre", "Centre", st.gizmo.pivot_point.is_none() && !st.gizmo.pivot_helper).show(st, ui, "pivot_centre");
    if icons::tip_text(r, "Pivot: centre", "The pivot is the centre of the selection", None).clicked() {
        st.gizmo.pivot_point = None;
        st.gizmo.pivot_helper = false;
    }
    let r = Key::new("pivot.to_cursor", "Pick", !st.gizmo.pivot_helper && (st.gizmo.picking_pivot || st.gizmo.pivot_point.is_some())).show(st, ui, "pivot_pick");
    if icons::tip_text(r, "Pivot: pick", "Click, then click a vertex / surface point to put the pivot there", None).clicked() {
        st.gizmo.picking_pivot = true;
        st.gizmo.pivot_helper = false;
        st.status = "Pick pivot: click a vertex or a surface point".into();
    }
    let r = Key::new("pivot.helper", "Helper", st.gizmo.pivot_helper).show(st, ui, "pivot_use_helper");
    if icons::tip_text(r, "Pivot: helper", "The pivot helper (yellow diamond; ZModeler's 'Base to pivot'). Move it in the Modify panel or drag it.", None).clicked() {
        st.gizmo.pivot_helper = !st.gizmo.pivot_helper;
        if st.gizmo.pivot_helper {
            st.pivot.shown = true;
        }
    }
    let r = Key::new("snap.grid", "Snap to grid", st.gizmo.snap_grid).show(st, ui, "snap_grid");
    if icons::tip_text(r, "Snap: grid", &keys::words(format!("Move in {} m steps, scale in 10 % steps (Ctrl while dragging flips it)", st.gizmo.grid)), None).clicked() {
        st.gizmo.snap_grid = !st.gizmo.snap_grid;
    }
    ui.add_sized([VALUE, KEY - 4.0], egui::DragValue::new(&mut st.gizmo.grid).speed(0.001).range(0.0001..=1.0).max_decimals(4)).on_hover_text("Step of the grid, in metres");
    let r = Key::new("snap.angle", "Snap angle", st.gizmo.snap_angle).show(st, ui, "snap_angle");
    if icons::tip_text(r, "Snap: angle", &format!("Rotate in {}° steps", st.gizmo.angle), None).clicked() {
        st.gizmo.snap_angle = !st.gizmo.snap_angle;
    }
    let r = Key::new("snap.vertex", "Snap to vertex", st.gizmo.snap_vertex).show(st, ui, "snap_vertex");
    if icons::tip_text(r, "Snap: vertex", "Move: the pivot lands on the vertex under the cursor", None).clicked() {
        st.gizmo.snap_vertex = !st.gizmo.snap_vertex;
    }
    let r = Key::new("tool.soft", "Soft", st.gizmo.soft).show(st, ui, "soft_toggle");
    if icons::tip_text(r, &title("Soft selection", "tool.soft"), "Nearby vertices follow with a falloff; the gradient shows the weights", None).clicked() {
        st.gizmo.soft = !st.gizmo.soft;
    }
    if !st.gizmo.soft {
        return;
    }
    ui.add_sized([VALUE, KEY - 4.0], egui::DragValue::new(&mut st.gizmo.radius).speed(0.005).range(0.001..=5.0).suffix(" m").max_decimals(2)).on_hover_text("Soft radius");
    egui::ComboBox::from_id_salt("soft_falloff").width(FALLOFF - 8.0).selected_text(RichText::new(format!("{:?}", st.gizmo.falloff)).size(theme::pt(11.0)).color(TEXT_DIM())).show_ui(ui, |ui| {
        for f in [upfit_mesh::Falloff::Smooth, upfit_mesh::Falloff::Linear, upfit_mesh::Falloff::Sharp, upfit_mesh::Falloff::Root, upfit_mesh::Falloff::Constant] {
            ui.selectable_value(&mut st.gizmo.falloff, f, format!("{f:?}"));
        }
    });
    let surf = st.gizmo.metric == upfit_mesh::SoftMetric::Surface;
    let r = Key::new("uv.linked", "Along the surface", surf).show(st, ui, "soft_surface");
    if icons::tip_text(r, "Along the surface", "Distance measured along the mesh edges (stays on connected geometry); off = straight through space", None).clicked() {
        st.gizmo.metric = if surf { upfit_mesh::SoftMetric::Distance } else { upfit_mesh::SoftMetric::Surface };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Width of the view area with the panels of the Upfit workspace, measured on screen.
    const AT_1920: f32 = 1006.0;
    const AT_1366: f32 = 702.0;
    const AT_1280: f32 = 656.0;

    fn all(p: &Plan) -> Vec<Group> {
        p.rows.iter().flatten().map(|g| g.0).chain(p.more.iter().copied()).collect()
    }

    fn check(f: &Facts, width: f32, window: f32) -> Plan {
        let room = width - 2.0 * EDGE;
        let p = plan(f, room, rows_for(window));
        for (k, row) in p.rows.iter().enumerate() {
            let last = k + 1 == p.rows.len();
            for w in row.windows(2) {
                assert!(w[0].1 + w[0].0.width(f) < w[1].1, "{p:?}");
            }
            if let Some(&(g, x)) = row.last() {
                let end = x + g.width(f);
                assert!(end <= room, "{g:?} leaves the strip: {p:?}");
                assert!(!last || p.more.is_empty() || p.more_at + MORE <= room, "no place for \"more\": {p:?}");
            }
        }
        // nothing is lost and nothing stands there twice
        let order = if f.no_doc { NO_DOC } else if f.mesh_level { MESH } else { OBJECT };
        let mut want: Vec<Group> = order.iter().copied().filter(|g| !(f.split && *g == Group::View)).collect();
        let mut have = all(&p);
        want.sort_by_key(|g| *g as u8);
        have.sort_by_key(|g| *g as u8);
        assert_eq!(have, want);
        p
    }

    #[test]
    fn one_row_at_1920_two_at_most_below() {
        let object = Facts::default();
        let p = check(&object, AT_1920, 1920.0);
        assert_eq!((p.rows.len(), &p.more[..]), (1, &[Group::Grow][..]), "only what is greyed out at this level waits behind \"more\"");
        for f in [object, Facts { mesh_level: true, ..object }, Facts { mesh_level: true, soft: true, brush: true, ..object }, Facts { split: true, ..object }, Facts { no_doc: true, ..object }] {
            assert_eq!(check(&f, AT_1920, 1920.0).rows.len(), 1);
            assert!(check(&f, AT_1366, 1366.0).rows.len() <= 2);
            assert!(check(&f, AT_1280, 1280.0).rows.len() <= 2);
        }
        assert!(check(&object, AT_1366, 1366.0).more.is_empty());
        assert!(check(&object, AT_1280, 1280.0).more.is_empty());
    }

    #[test]
    fn the_tools_that_move_things_never_wait_behind_more() {
        let f = Facts { mesh_level: true, ..Default::default() };
        for (w, win) in [(AT_1920, 1920.0), (AT_1366, 1366.0), (AT_1280, 1280.0)] {
            let p = check(&f, w, win);
            for g in [Group::Level, Group::Shape, Group::Tool, Group::Axes, Group::Pivot] {
                assert!(!p.more.contains(&g), "{g:?} at {win}");
            }
        }
    }

    #[test]
    fn a_very_narrow_view_keeps_the_more_button() {
        for w in [60.0, 150.0, 200.0, 320.0] {
            let p = plan(&Facts::default(), w, 2);
            assert!(!p.more.is_empty() && p.more_at + MORE <= w.max(MORE), "{w}: {p:?}");
        }
    }

    #[test]
    fn every_tool_has_its_icon() {
        for id in ["object.copy", "tree.light", "panel.vpaint", "view.isolate", "mode.selected", "tree.l0", "tree.l1", "tree.l2", "tree.l3", "tree.l4", "panel.lods", "view.ref_image", "tool.select", "tool.move", "tool.rotate", "tool.scale", "axes.reset_world", "axes.pivot", "panel.viewport", "axis.x", "axis.y", "axis.z", "uv.lock_u", "uv.lock_v", "axes.centre", "pivot.to_cursor", "pivot.helper", "snap.grid", "snap.angle", "snap.vertex", "tool.soft", "uv.linked", "view.frame_all", "view.frame_sel", "view.quad", "view.wire", "view.solid", "view.textured", "view.grid", "select.box", "select.circle", "select.lasso", "select.loop"] {
            assert!(icons::has(id), "{id}");
        }
        for m in SelectMode::ALL {
            assert!(icons::has(m.action()));
        }
    }
}
