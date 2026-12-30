//! The select helpers of ZModeler's Select tab (open edges, non-manifold, by
//! smoothing, degenerate), the Align popup (Modify ▸ Align: vertices to an axis value / a line /
//! a plane, objects to an object / a face) and the Display ▸ Disable buttons, all on the core's
//! `upfit_mesh::{find, align}` and `upfit_scene::disabled`. Break / Connect / Fill
//! hole / Bridge are `modify_panel::Op`s (they reuse its arming, worker and undo plumbing).
//!
//! Coordinates typed or shown here are DOCUMENT world coordinates (ZModeler's own numbers);
//! the viewport shows X mirrored (scene.rs), so a display point converts with [`to_doc`].

use std::collections::BTreeSet;

use eframe::egui::{self, Color32, RichText, Vec2};
use glam::Vec3;
use upfit_mesh::align::{AlignProjection, AlignSpace, AlignTarget, Axis3, ObjectAlign};

use crate::app::State;
use crate::modify_panel::Op;
use crate::selection::{Combine, EdgeMap, FaceMap, NodeId, SelectMode, VertMap};
use crate::theme::{ACCENT, TEXT, TEXT_DIM, TEXT_FAINT};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Find {
    OpenEdges,
    NonManifoldEdges,
    NonManifoldVerts,
    BySmoothing,
    Degenerate,
    HardEdges,
}

impl Find {
    pub const ALL: [Find; 6] = [Find::OpenEdges, Find::NonManifoldEdges, Find::NonManifoldVerts, Find::BySmoothing, Find::Degenerate, Find::HardEdges];
    pub fn label(self) -> &'static str {
        match self {
            Find::OpenEdges => "Open edges (holes, borders)",
            Find::NonManifoldEdges => "Non-manifold edges",
            Find::NonManifoldVerts => "Non-manifold vertices",
            Find::BySmoothing => "By smoothing (from selected faces)",
            Find::Degenerate => "Degenerate faces",
            Find::HardEdges => "Hard edges",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Find::OpenEdges => "open_edges",
            Find::NonManifoldEdges => "non_manifold_edges",
            Find::NonManifoldVerts => "non_manifold_verts",
            Find::BySmoothing => "by_smoothing",
            Find::Degenerate => "degenerate",
            Find::HardEdges => "hard_edges",
        }
    }
    fn tip(self) -> &'static str {
        match self {
            Find::OpenEdges => "Edges used by one face only: the borders of holes and open sheets (Edge level)",
            Find::NonManifoldEdges => "Edges shared by three or more faces (Edge level)",
            Find::NonManifoldVerts => "Vertices on non-manifold edges or where two pieces touch at one corner (Vertex level)",
            Find::BySmoothing => "Grow the selected faces over every face reached without crossing a hard edge (ZModeler's by smoothing group; Polygon level)",
            Find::Degenerate => "Faces with (near) zero area or a repeated corner (Polygon level)",
            Find::HardEdges => "Edges where the shading splits (Edge level)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AlignKind {
    #[default]
    Axis,
    Line,
    Plane,
}

pub struct PatchUi {
    pub align_open: bool,
    pub kind: AlignKind,
    pub axis: Axis3,
    pub value: f32,
    pub local: bool,
    pub line: [Vec3; 2],
    pub plane_pt: Vec3,
    pub plane_n: Vec3,
    /// object align: the target node and what changes
    pub obj_target: Option<NodeId>,
    pub obj_pos: bool,
    pub obj_rot: bool,
    pub face_up: Axis3,
    pub face_offset: f32,
    pub last: String,
    pub log: Vec<String>,
    /// Break feedback (when, display positions, label)
    pub flash: Option<(std::time::Instant, Vec<Vec3>, String)>,
    /// an Align that would flatten faces to lines waits for a second click here
    pub align_confirm: Option<String>,
}

impl Default for PatchUi {
    fn default() -> Self {
        PatchUi {
            align_open: false,
            kind: AlignKind::Axis,
            axis: Axis3::Y,
            value: 0.0,
            local: false,
            line: [Vec3::ZERO, Vec3::X],
            plane_pt: Vec3::ZERO,
            plane_n: Vec3::Y,
            obj_target: None,
            obj_pos: true,
            obj_rot: false,
            face_up: Axis3::Y,
            face_offset: 0.0,
            last: String::new(),
            log: Vec::new(),
            flash: None,
            align_confirm: None,
        }
    }
}

/// What Break did, drawn as markers in every view for [`FLASH_SECS`].
pub const FLASH_SECS: f32 = 2.5;

/// (logical vertices, copies Break will make, display positions) of the vertices of
/// `work` (copies = faces around each vertex minus one: every face gets its own copy).
pub fn break_preview(st: &mut State, work: &[(NodeId, upfit_mesh::SubSelection)]) -> (usize, usize, Vec<Vec3>) {
    let (mut nv, mut copies, mut pts) = (0usize, 0usize, Vec::new());
    for (n, sub) in work {
        let Some(t) = crate::subsel::topo(st, *n) else { continue };
        let Some(s) = st.scene.as_ref() else { break };
        let base = s.vbase.get(*n).copied().flatten();
        for l in sub.vertex_set(&t.core) {
            nv += 1;
            copies += t.core.faces_of_vertex(l).len().saturating_sub(1);
            if let Some(p) = base.and_then(|b| t.members.get(l as usize).and_then(|m| m.first()).and_then(|&r| s.vertices.get(b as usize + r as usize))) {
                pts.push(Vec3::from(p.pos));
            }
        }
    }
    (nv, copies, pts)
}

/// Markers on the vertices Break just split (fade out after [`FLASH_SECS`]).
pub fn paint_flash(st: &State, ui: &egui::Ui, i: usize, area: egui::Rect) {
    let Some((t0, pts, label)) = &st.patch.flash else { return };
    let age = t0.elapsed().as_secs_f32();
    if age > FLASH_SECS {
        return;
    }
    let a = (1.0 - age / FLASH_SECS).clamp(0.0, 1.0);
    let painter = ui.painter().with_clip_rect(area);
    let col = crate::theme::fit(egui::Color32::from_rgb(0xFF, 0x9F, 0x1C)).gamma_multiply(a.max(0.25));
    let mut first = None;
    for p in pts.iter().take(2000) {
        if let Some(q) = crate::views::project(st, i, *p) {
            if !area.contains(q) {
                continue;
            }
            first.get_or_insert(q);
            painter.circle_stroke(q, 6.0 + 6.0 * (1.0 - a), egui::Stroke::new(2.0, col));
            painter.circle_filled(q, 2.5, col);
        }
    }
    if let Some(q) = first {
        let g = painter.layout_no_wrap(label.clone(), egui::FontId::proportional(crate::theme::pt(12.0)), crate::theme::STRONG());
        let r = egui::Rect::from_min_size(q + egui::vec2(14.0, -24.0), g.size()).expand(3.0);
        painter.rect_filled(r, 3.0, egui::Color32::from_black_alpha((190.0 * a.max(0.3)) as u8));
        painter.galley(r.min + egui::vec2(3.0, 3.0), g, crate::theme::STRONG());
    }
    ui.ctx().request_repaint();
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// Display (viewport) point -> document world point.
pub fn to_doc(st: &State, p: Vec3) -> Vec3 {
    if doc(st).is_some_and(|d| d.space == upfit_scene::Space::ZModeler) {
        Vec3::new(-p.x, p.y, p.z)
    } else {
        p
    }
}

// ------------------------------------------------------------------------------ select helpers

/// Select `what` on the edited objects; the count goes to the status bar.
pub fn find(st: &mut State, what: Find) {
    let nodes = crate::modify_panel::op_nodes(st);
    if nodes.is_empty() {
        st.status = format!("{}: select an object (or its vertices / edges / faces) first", what.label());
        return;
    }
    let Some(d) = doc(st) else { return };
    let _ = d;
    let mut verts = VertMap::new();
    let mut edges = EdgeMap::new();
    let mut faces = FaceMap::new();
    let mut total = 0usize;
    let mut per = Vec::new();
    let seeds_by_node: FaceMap = st.selection.faces.clone();
    for n in nodes {
        let Some(t) = crate::subsel::topo(st, n) else { continue };
        let Some(m) = doc(st).and_then(|d| crate::selection::node_mesh(d, n)) else { continue };
        let core = &t.core;
        let name = st.scene.as_ref().map(|s| s.nodes[n].name.clone()).unwrap_or_default();
        match what {
            Find::OpenEdges | Find::NonManifoldEdges | Find::HardEdges => {
                let set = match what {
                    Find::OpenEdges => upfit_mesh::find::open_edges(core),
                    Find::NonManifoldEdges => upfit_mesh::find::non_manifold_edges(core),
                    _ => upfit_mesh::find::hard_edges(core, m),
                };
                total += set.len();
                per.push(format!("{name} {}", set.len()));
                let raw: BTreeSet<(u32, u32)> = set.iter().filter_map(|&e| t.edge_raw.get(e as usize)).flat_map(|v| v.iter().copied()).collect();
                if !raw.is_empty() {
                    edges.insert(n, raw);
                }
            }
            Find::NonManifoldVerts => {
                let set = upfit_mesh::find::non_manifold_vertices(core);
                total += set.len();
                per.push(format!("{name} {}", set.len()));
                let raw: BTreeSet<u32> = set.iter().filter_map(|&l| t.members.get(l as usize)).flat_map(|v| v.iter().copied()).collect();
                if !raw.is_empty() {
                    verts.insert(n, raw);
                }
            }
            Find::Degenerate | Find::BySmoothing => {
                let set = if what == Find::Degenerate {
                    upfit_mesh::find::degenerate_faces(core, 1e-10)
                } else {
                    let seeds = seeds_by_node.get(&n).cloned().unwrap_or_default();
                    if seeds.is_empty() {
                        continue;
                    }
                    upfit_mesh::find::by_smoothing(core, m, &seeds)
                };
                total += set.len();
                per.push(format!("{name} {}", set.len()));
                if !set.is_empty() {
                    faces.insert(n, set);
                }
            }
        }
    }
    if what == Find::BySmoothing && per.is_empty() {
        st.status = "By smoothing: select one or more faces first (Polygon level, key 3)".into();
        return;
    }
    let (mode, unit) = match what {
        Find::OpenEdges | Find::NonManifoldEdges | Find::HardEdges => (SelectMode::Edge, "edges"),
        Find::NonManifoldVerts => (SelectMode::Vertex, "vertices"),
        _ => (SelectMode::Polygon, "faces"),
    };
    crate::selection_ui::set_mode(st, mode);
    match mode {
        SelectMode::Edge => st.selection.combine_edges(edges, Combine::Replace),
        SelectMode::Vertex => st.selection.combine_verts(verts, Combine::Replace),
        _ => st.selection.combine_faces(faces, Combine::Replace),
    }
    st.selection_changed();
    let msg = format!("{}: {total} {unit} ({})", what.label(), per.join(", "));
    st.patch.last = msg.clone();
    st.patch.log.push(msg.clone());
    st.status = msg;
}

/// Entries for the top Select menu.
pub fn select_helpers_menu(st: &mut State, ui: &mut egui::Ui) {
    ui.label(RichText::new("Select by topology").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
    for f in Find::ALL {
        let r = crate::menu::btn(ui, "", f.label()).on_hover_text(f.tip());
        crate::ui_script::probe(&format!("menu_find_{}", f.id()), r.rect);
        if r.clicked() {
            find(st, f);
            ui.close();
        }
    }
}

/// Modify panel: SELECT and DISPLAY groups.
/// The Modify panel's SELECT group (open edges / non-manifold / smoothing / degenerate).
pub fn select_section(st: &mut State, ui: &mut egui::Ui, w: f32) {
    let none = crate::modify_panel::op_nodes(st).is_empty();
    ui.horizontal_wrapped(|ui| {
        for (f, short) in [(Find::OpenEdges, "Open edges"), (Find::NonManifoldEdges, "Non-manifold"), (Find::BySmoothing, "By smoothing"), (Find::Degenerate, "Degenerate")] {
            let reason = if none {
                Some("Select an object (or its vertices / edges / faces) first")
            } else if f == Find::BySmoothing && st.selection.faces.values().all(|s| s.is_empty()) {
                Some("Select one or more faces first (Polygon level, key 3)")
            } else {
                None
            };
            let r = ui.add_enabled(reason.is_none(), egui::Button::new(RichText::new(short).size(crate::theme::pt(12.0))).min_size(Vec2::new(w, 22.0)));
            crate::ui_script::probe(&format!("find_{}", f.id()), r.rect);
            let r = match reason {
                Some(why) => r.on_disabled_hover_text(format!("{}\n\nNot available: {why}", f.tip())),
                None => r.on_hover_text(f.tip()),
            };
            if r.clicked() {
                find(st, f);
            }
        }
    });
    if !st.patch.last.is_empty() {
        ui.add(egui::Label::new(RichText::new(&st.patch.last).size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
    }
}

/// The Modify panel's DISPLAY ▸ Disable group.
pub fn display_section(st: &mut State, ui: &mut egui::Ui, w: f32) {
    ui.horizontal_wrapped(|ui| {
        let any = !st.selection.nodes.is_empty() || st.selected.is_some();
        let r = ui.add_enabled(any, egui::Button::new(RichText::new("Disable / Enable").size(crate::theme::pt(12.0))).min_size(Vec2::new(w * 1.4, 22.0)));
        crate::ui_script::probe("display_disable", r.rect);
        let r = if any { r.on_hover_text(format!("Disabled objects stay visible (dimmed) but clicks, rectangles and lassos pass through them ({})", crate::disable::SHORTCUT)) } else { r.on_disabled_hover_text("Select an object first") };
        if r.clicked() {
            crate::disable::toggle_selected(st);
        }
        let n = doc(st).map(|d| upfit_scene::disabled::disabled_nodes(d).len()).unwrap_or(0);
        let r = ui.add_enabled(n > 0, egui::Button::new(RichText::new(format!("Enable all ({n})")).size(crate::theme::pt(12.0))).min_size(Vec2::new(w, 22.0)));
        crate::ui_script::probe("display_enable_all", r.rect);
        if r.on_disabled_hover_text("Nothing is disabled").clicked() {
            crate::disable::enable_all(st);
        }
    });
}

// ------------------------------------------------------------------------------ align

/// Why Align cannot run now (None = it can).
fn align_reason(st: &State) -> Option<&'static str> {
    if doc(st).is_none() {
        return Some("Open a model or project");
    }
    if !st.selmode.on {
        return Some("Align works on the selection (as in ZModeler): turn Selected mode on (Space)");
    }
    None
}

pub fn align_button(st: &mut State, ui: &mut egui::Ui, w: f32) {
    let reason = align_reason(st);
    let mut b = egui::Button::new(RichText::new("Align…").size(crate::theme::pt(12.0)).color(if st.patch.align_open { crate::theme::STRONG() } else { TEXT() }));
    if st.patch.align_open {
        b = b.fill(crate::theme::ON());
    }
    let r = ui.add_enabled(reason.is_none(), b.min_size(Vec2::new(w, 22.0)));
    crate::ui_script::probe("op_align", r.rect);
    let r = match reason {
        Some(why) => r.on_disabled_hover_text(format!("Align vertices to an axis value, a line or a plane; objects to an object or a face\n\nNot available: {why}")),
        None => r.on_hover_text("Align vertices to an axis value, a line or a plane; objects to an object or a face (opens the Align window)"),
    };
    if r.clicked() {
        st.patch.align_open = !st.patch.align_open;
        if st.patch.align_open {
            seed_from_selection(st);
        }
    }
}

/// Selected vertices in document world space (display positions converted).
fn selected_doc_points(st: &mut State) -> Vec<Vec3> {
    let mv = crate::subsel::moving_vertices(st);
    let Some(s) = st.scene.as_ref() else { return vec![] };
    let mut out = Vec::new();
    for (n, vs) in mv {
        let Some(base) = s.vbase.get(n).copied().flatten() else { continue };
        for v in vs {
            if let Some(x) = s.vertices.get(base as usize + v as usize) {
                out.push(Vec3::from(x.pos));
            }
        }
    }
    out.into_iter().map(|p| to_doc(st, p)).collect()
}

/// Fill the form from the selection: axis value = centre, line = first two points, plane =
/// first three points.
fn seed_from_selection(st: &mut State) {
    let pts = selected_doc_points(st);
    if pts.is_empty() {
        return;
    }
    let c = pts.iter().fold(Vec3::ZERO, |a, p| a + *p) / pts.len() as f32;
    st.patch.value = c[st.patch.axis.index()];
    if pts.len() >= 2 {
        st.patch.line = [pts[0], pts[pts.len() - 1]];
    }
    if pts.len() >= 3 {
        let (a, b, cc) = (pts[0], pts[pts.len() / 2], pts[pts.len() - 1]);
        let n = (b - a).cross(cc - a);
        if n.length() > 1e-9 {
            st.patch.plane_pt = a;
            st.patch.plane_n = n.normalize();
        }
    }
    st.patch.plane_pt = if pts.len() < 3 { c } else { st.patch.plane_pt };
}

fn vec_edit(ui: &mut egui::Ui, v: &mut Vec3, probe: &str) {
    for (k, a) in ["X", "Y", "Z"].iter().enumerate() {
        ui.label(RichText::new(*a).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
        let mut s = crate::axes::show(*v);
        let r = ui.add(egui::DragValue::new(&mut s[k]).speed(0.001).max_decimals(4));
        if r.changed() {
            *v = crate::axes::unshow(s);
        }
        crate::ui_script::probe(&format!("{probe}_{}", a.to_lowercase()), r.rect);
    }
}

/// The Align window (opened from the Modify panel).
pub fn window(st: &mut State, ctx: &egui::Context) {
    if !st.patch.align_open {
        return;
    }
    let mut open = true;
    let mut apply_v = false;
    let mut apply_obj = false;
    let mut apply_face = false;
    let mut seed = false;
    let names: Vec<(NodeId, String)> = doc(st).map(|d| d.nodes.iter().enumerate().filter(|(_, n)| n.mesh.is_some() || !n.children.is_empty()).map(|(i, n)| (i, n.name.clone())).collect()).unwrap_or_default();
    egui::Window::new("Align")
        .id(egui::Id::unique("upfit_align_window"))
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .fade_in(false)
        .fade_out(false)
        .default_width(360.0)
        .default_pos(egui::pos2(1010.0, 230.0))
        .show(ctx, |ui| {
            crate::ui_script::probe("align_window", ui.max_rect());
            let p = &mut st.patch;
            crate::theme::sub(ui, "Vertices (Vertex / Edge / Polygon selection)");
            ui.horizontal(|ui| {
                for (k, t) in [(AlignKind::Axis, "Axis value"), (AlignKind::Line, "Line"), (AlignKind::Plane, "Plane")] {
                    let r = ui.selectable_label(p.kind == k, t);
                    crate::ui_script::probe(&format!("align_kind_{}", t.split(' ').next().unwrap_or(t).to_lowercase()), r.rect);
                    if r.clicked() {
                        p.kind = k;
                    }
                }
                ui.separator();
                let r = ui.checkbox(&mut p.local, "object's own axes");
                crate::ui_script::probe("align_local", r.rect);
            });
            match p.kind {
                AlignKind::Axis => {
                    ui.horizontal(|ui| {
                        for (a, t) in crate::axes::letters().map(|(k, t)| ([Axis3::X, Axis3::Y, Axis3::Z][k], t)) {
                            let r = ui.selectable_label(p.axis == a, t);
                            crate::ui_script::probe(&format!("align_axis_{}", t.to_lowercase()), r.rect);
                            if r.clicked() {
                                p.axis = a;
                                seed = true;
                            }
                        }
                        ui.label(RichText::new("=").size(crate::theme::pt(12.0)));
                        // under the Blender keys Y runs to the front, the document's Z to the rear
                        let sign = if crate::axes::z_up() && p.axis == Axis3::Z { -1.0 } else { 1.0 };
                        let mut x = p.value * sign;
                        let r = ui.add(egui::DragValue::new(&mut x).speed(0.001).max_decimals(4).suffix(" m"));
                        if r.changed() {
                            p.value = x * sign;
                        }
                        crate::ui_script::probe("align_value", r.rect);
                    });
                    ui.label(RichText::new("Every selected vertex moves along the axis to that value (a lumpy edge becomes flat). The value starts at the selection's centre.").size(crate::theme::pt(10.5)).color(TEXT_DIM()));
                }
                AlignKind::Line => {
                    ui.horizontal(|ui| {
                        ui.label("A");
                        vec_edit(ui, &mut p.line[0], "align_line_a");
                    });
                    ui.horizontal(|ui| {
                        ui.label("B");
                        vec_edit(ui, &mut p.line[1], "align_line_b");
                    });
                    ui.label(RichText::new("Vertices move to the nearest point of the line through A and B (filled from the first and last selected vertex).").size(crate::theme::pt(10.5)).color(TEXT_DIM()));
                }
                AlignKind::Plane => {
                    ui.horizontal(|ui| {
                        ui.label("point");
                        vec_edit(ui, &mut p.plane_pt, "align_plane_pt");
                    });
                    ui.horizontal(|ui| {
                        ui.label("normal");
                        vec_edit(ui, &mut p.plane_n, "align_plane_n");
                    });
                    ui.label(RichText::new("Vertices move onto the plane (filled from three selected vertices).").size(crate::theme::pt(10.5)).color(TEXT_DIM()));
                }
            }
            ui.horizontal(|ui| {
                let r = ui.button("From selection");
                crate::ui_script::probe("align_seed", r.rect);
                if r.on_hover_text("Fill the numbers from the selected vertices again").clicked() {
                    seed = true;
                }
                let r = ui.add(egui::Button::new(RichText::new("Align vertices").color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
                crate::ui_script::probe("align_apply", r.rect);
                if r.clicked() {
                    apply_v = true;
                }
            });
            // the flatten warning right under the button (a second click confirms)
            if p.align_confirm.is_some() {
                egui::Frame::new().fill(crate::theme::fit(Color32::from_rgb(0xFF, 0x9F, 0x1C)).gamma_multiply(0.15)).corner_radius(4.0).inner_margin(6.0).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(&p.last).size(crate::theme::pt(11.5)).color(crate::theme::fit(Color32::from_rgb(0xFF, 0xC0, 0x60)))).wrap());
                });
            }
            ui.separator();
            crate::theme::sub(ui, "Object (moves the selected object; children follow)");
            ui.horizontal(|ui| {
                let r = ui.checkbox(&mut p.obj_pos, "position");
                crate::ui_script::probe("align_obj_pos", r.rect);
                let r = ui.checkbox(&mut p.obj_rot, "orientation");
                crate::ui_script::probe("align_obj_rot", r.rect);
            });
            ui.label(RichText::new("To object: the object picked below. To face: the face selected (Polygon level) on another object.").size(crate::theme::pt(10.5)).color(TEXT_DIM()));
            object_rows(ui, p, &names, &mut apply_obj, &mut apply_face);
        });
    if seed {
        seed_from_selection(st);
    }
    if apply_v {
        align_vertices(st);
    }
    if apply_obj {
        align_object(st, false);
    }
    if apply_face {
        align_object(st, true);
    }
    if !open {
        st.patch.align_open = false;
    }
}

/// Object rows of the Align window: target object + face options + buttons.
fn object_rows(ui: &mut egui::Ui, p: &mut PatchUi, names: &[(NodeId, String)], to_obj: &mut bool, to_face: &mut bool) {
    {
        {
            ui.horizontal(|ui| {
                ui.label(RichText::new("target").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                let cur = p.obj_target.and_then(|t| names.iter().find(|x| x.0 == t)).map(|x| x.1.clone()).unwrap_or_else(|| "pick an object…".into());
                let cb = egui::ComboBox::from_id_salt("align_target").selected_text(cur).width(180.0).height(300.0).show_ui(ui, |ui| {
                    for (i, n) in names {
                        let r = ui.selectable_label(p.obj_target == Some(*i), n);
                        crate::ui_script::probe(&format!("align_target_{n}"), r.rect);
                        if r.clicked() {
                            p.obj_target = Some(*i);
                        }
                    }
                });
                crate::ui_script::probe("align_target_menu", cb.response.rect);
                let r = ui.button("To object");
                crate::ui_script::probe("align_to_object", r.rect);
                if r.clicked() {
                    *to_obj = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("face: up axis").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                for (a, t) in crate::axes::letters().map(|(k, t)| ([Axis3::X, Axis3::Y, Axis3::Z][k], t)) {
                    if ui.selectable_label(p.face_up == a, t).clicked() {
                        p.face_up = a;
                    }
                }
                ui.label(RichText::new("offset").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                ui.add(egui::DragValue::new(&mut p.face_offset).speed(0.001).max_decimals(3).suffix(" m"));
                let r = ui.button("To face");
                crate::ui_script::probe("align_to_face", r.rect);
                if r.clicked() {
                    *to_face = true;
                }
            });
            if !p.last.is_empty() && p.align_confirm.is_none() {
                ui.add(egui::Label::new(RichText::new(&p.last).size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
            }
        }
    }
}

fn axis_target(p: &PatchUi) -> AlignTarget {
    let space = if p.local { AlignSpace::Local } else { AlignSpace::World };
    match p.kind {
        AlignKind::Axis => AlignTarget::AxisValue { axis: p.axis, value: p.value, space },
        AlignKind::Line => AlignTarget::Line { a: p.line[0], b: p.line[1], space },
        AlignKind::Plane => AlignTarget::Plane { point: p.plane_pt, normal: p.plane_n.normalize_or(Vec3::Y), space },
    }
}

/// How many faces of `nodes` the edits would newly turn degenerate (zero area),
/// measured with the core's own `find::degenerate_faces` on a texture-free document copy.
pub fn collapse_count(d: &upfit_scene::Scene, edits: &[upfit_scene::edit::SceneEdit], nodes: &[NodeId]) -> usize {
    fn degen(d: &upfit_scene::Scene, n: NodeId) -> usize {
        upfit_mesh::node_mesh(d, n).ok().map(|(_, m)| upfit_mesh::find::degenerate_faces(&upfit_mesh::Topology::for_node(d, n, m), 1e-10).len()).unwrap_or(0)
    }
    let before: usize = nodes.iter().map(|&n| degen(d, n)).sum();
    let mut c = d.clone_without_textures();
    for e in edits {
        if e.apply(&mut c).is_err() {
            return 0;
        }
    }
    let after: usize = nodes.iter().map(|&n| degen(&c, n)).sum();
    after.saturating_sub(before)
}

/// Align the selected vertices (one undo step for every object involved).
pub fn align_vertices(st: &mut State) {
    if let Some(r) = align_reason(st) {
        st.status = format!("Align: {r}");
        return;
    }
    if !st.selection.mode.is_sub() {
        st.status = "Align vertices: select vertices, edges or faces first (Vertex / Edge / Polygon level)".into();
        return;
    }
    let target = axis_target(&st.patch);
    let nodes = crate::mesh_api::selected_nodes(&st.selection);
    let mut edits = Vec::new();
    let (mut moved, mut skipped, mut maxd) = (0usize, 0usize, 0f32);
    for n in nodes {
        let Some(t) = crate::subsel::topo(st, n) else { continue };
        let verts = crate::mesh_api::sub_selection(&st.selection, n, &t).vertex_set(&t.core);
        if verts.is_empty() {
            continue;
        }
        let Some(d) = doc(st) else { return };
        match upfit_mesh::align::align_vertices(d, n, &verts, &target, AlignProjection::Nearest) {
            Ok(o) => {
                moved += o.moved;
                skipped += o.skipped;
                maxd = maxd.max(o.max_distance);
                edits.extend(o.edit);
            }
            Err(e) => {
                st.status = crate::app::not_done("Align", &e);
                st.patch.last = st.status.clone();
                return;
            }
        }
    }
    let n = edits.len();
    // warn before an align flattens faces into lines (zero area); a second Apply
    // with the same target and selection goes ahead
    if n > 0 {
        let sig = format!("{:?} {}", target, crate::ui_script::sel_hash(st));
        let nodes = crate::mesh_api::selected_nodes(&st.selection);
        let flat = doc(st).map(|d| collapse_count(d, &edits, &nodes)).unwrap_or(0);
        if flat > 0 && st.patch.align_confirm.as_deref() != Some(sig.as_str()) {
            st.patch.align_confirm = Some(sig);
            st.status = format!("Align warning: this would flatten {flat} face(s) into a line (zero area). Click Align vertices again to do it anyway, or pick another axis / target.");
            st.patch.last = st.status.clone();
            st.patch.log.push(st.status.clone());
            return;
        }
    }
    st.patch.align_confirm = None;
    let edit = match n {
        0 => {
            st.status = "Align: nothing moved (the vertices are already there)".into();
            st.patch.last = st.status.clone();
            return;
        }
        1 => edits.pop().unwrap(),
        _ => upfit_scene::edit::SceneEdit::Batch { label: format!("Align vertices ({n} objects)"), edits },
    };
    if st.apply_edit(edit, None) {
        st.status = format!("Align: {moved} vertices moved (largest move {:.1} mm){} - one undo step", maxd * 1000.0, if skipped > 0 { format!(", {skipped} could not reach the target") } else { String::new() });
        st.patch.last = st.status.clone();
        st.patch.log.push(st.status.clone());
    }
}

/// Object align: the selected object onto the picked object, or onto the face selected on
/// another object.
pub fn align_object(st: &mut State, face: bool) {
    let Some(node) = st.selected.or_else(|| st.selection.nodes.first().copied()) else {
        st.status = "Align object: select the object to move first".into();
        return;
    };
    let what = ObjectAlign { position: st.patch.obj_pos, orientation: st.patch.obj_rot };
    if !what.position && !what.orientation {
        st.status = "Align object: tick position and / or orientation".into();
        return;
    }
    let Some(d) = doc(st) else { return };
    let r = if face {
        let Some((&other, fs)) = st.selection.faces.iter().find(|(n, f)| **n != node && !f.is_empty()) else {
            st.status = "Align to face: select a face on ANOTHER object (Polygon level), keep the object to move as the tree selection".into();
            st.patch.last = st.status.clone();
            return;
        };
        let f = *fs.iter().next().unwrap();
        upfit_mesh::align::align_object_to_face(d, node, other, f, st.patch.face_up, st.patch.face_offset, what)
    } else {
        let Some(other) = st.patch.obj_target else {
            st.status = "Align to object: pick the target object first".into();
            st.patch.last = st.status.clone();
            return;
        };
        upfit_mesh::align::align_object_to_node(d, node, other, what)
    };
    match r {
        Ok(Some(e)) => {
            if st.apply_edit(e, None) {
                st.status = format!("Aligned {} to {} (one undo step)", st.scene.as_ref().map(|s| s.nodes[node].name.clone()).unwrap_or_default(), if face { "the selected face" } else { "the target object" });
            }
        }
        Ok(None) => st.status = "Align object: nothing changes (already aligned)".into(),
        Err(e) => st.status = crate::app::not_done("Align object", &e),
    }
    st.patch.last = st.status.clone();
    st.patch.log.push(st.status.clone());
}

pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() || st.scene.is_none() {
        return;
    }
    // ZModeler: Ins = Break (its shortcut table)
    if ctx.input_mut(|i| crate::keys::take(i, "mesh.break")) {
        crate::modify_panel::run(st, Op::Break);
    }
}

pub fn dump(st: &State) -> String {
    // the selected object's topology counts (open edges = holes) from the core
    let info = st
        .selected
        .and_then(|n| doc(st).and_then(|d| upfit_mesh::find::select_info(d, n).ok()))
        .map(|i| format!("{} faces {} open edges {} loops {} non-manifold e{} v{} degenerate {}", i.name, i.faces, i.open_edges, i.boundary_loops, i.non_manifold_edges, i.non_manifold_vertices, i.degenerate_faces))
        .unwrap_or_else(|| "-".into());
    format!("patch: align open {} kind {:?} axis {:?} value {:.4} | topo {info} | last find/align {:?}", st.patch.align_open, st.patch.kind, st.patch.axis, st.patch.value, st.patch.last)
}

#[allow(dead_code)]
fn _colors() -> Color32 {
    TEXT()
}
