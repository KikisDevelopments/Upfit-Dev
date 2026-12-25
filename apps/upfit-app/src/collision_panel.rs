//! Collision panel + viewport overlay: view the `[COL]` meshes coloured by surface
//! material, assign surfaces to the face selection, select by surface / covered faces / part,
//! generate a hull or shell `[COL]` for parts that have none, per-part stats and findings.
//!
//! Every change is a document edit through `State::apply_edit` (undo stack + project journal):
//! surface assignments are `SetNodeProp(upfit.col_surfaces)` per collision node (one batch =
//! one undo step), generated meshes are `SceneEdit::Collision` (node + mesh appended).
//!
//! Viewport: View > Collision (`--show-collision`). Collision draws are hidden from the main
//! passes and drawn by the overlay instead (translucent per-surface colour + edges); render
//! meshes are ghosted (or hidden: "Hide render meshes", `--col-hide-render`) and not pickable,
//! so a polygon-mode click / rectangle selects collision faces.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{self, Color32, FontId, RichText, Stroke};
use glam::{Mat4, Vec3};
use upfit_export::collision_edit::{self, ColFinding, PartCol};
use upfit_export::rig_check::Severity;
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_collision::{self as ec, flags, GenMode, Surface};

use crate::app::State;
use crate::renderer::ColVertex;
use crate::scene::LodTag;
use crate::selection::{Combine, FaceMap, SelectMode};
use crate::theme::{ACCENT, BG_RAISED, BORDER, TEXT, TEXT_DIM, TEXT_FAINT};

#[allow(non_snake_case)]

fn RED() -> Color32 {

    crate::theme::error_or(Color32::from_rgb(0xE5, 0x4B, 0x4B))

}
#[allow(non_snake_case)]
fn WARN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xE0, 0xB0, 0x4C))
}

pub struct ColUi {
    /// View > Collision.
    pub show: bool,
    /// Hide the render meshes (else they are ghosted).
    pub hide_render: bool,
    pub edges: bool,
    /// Dim every surface except this material id.
    pub highlight: Option<u8>,
    /// Surface the Assign button writes.
    pub surface: Surface,
    pub gen_part: String,
    pub gen_mode: GenMode,
    pub gen_max: usize,
    /// Covered-face test distance (m).
    pub cover_dist: f32,
    pub parts: Vec<PartCol>,
    pub findings: Vec<ColFinding>,
    pub last: String,
    key: Option<(u64, usize, bool, bool, Option<u8>)>,
    stats_key: Option<(u64, usize)>,
}

impl Default for ColUi {
    fn default() -> Self {
        ColUi {
            show: false,
            hide_render: false,
            edges: true,
            highlight: None,
            surface: Surface::new(116, 0),
            gen_part: String::new(),
            gen_mode: GenMode::Hull,
            gen_max: 64,
            cover_dist: 0.2,
            parts: Vec::new(),
            findings: Vec::new(),
            last: String::new(),
            key: None,
            stats_key: None,
        }
    }
}

/// Overlay colour of a surface (sRGB).
pub fn surface_color(s: Surface) -> Color32 {
    match s.id {
        116 => crate::theme::fit(Color32::from_rgb(0x9A, 0xAE, 0xC6)),
        117 => crate::theme::fit(Color32::from_rgb(0xD8, 0xB2, 0x6A)),
        118 | 119 => crate::theme::fit(Color32::from_rgb(0xD8, 0x7A, 0xB0)),
        120 => crate::theme::fit(Color32::from_rgb(0x6F, 0xE0, 0xF0)),
        121 => crate::theme::fit(Color32::from_rgb(0x46, 0xB4, 0xF0)),
        122 => crate::theme::fit(Color32::from_rgb(0x3A, 0x7C, 0xF0)),
        123 => crate::theme::fit(Color32::from_rgb(0xA0, 0x78, 0xF0)),
        124 => crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0xA6)),
        142 => crate::theme::fit(Color32::from_rgb(0xF0, 0x4E, 0x3E)),
        172 => crate::theme::fit(Color32::from_rgb(0xF0, 0xD0, 0x40)),
        93 | 94 => crate::theme::fit(Color32::from_rgb(0x50, 0x50, 0x58)),
        _ => crate::theme::fit(Color32::from_rgb(0xFF, 0x30, 0xFF)),
    }
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

fn is_col_render_node(s: &crate::scene::Scene, node: usize) -> bool {
    s.nodes.get(node).is_some_and(|n| n.eff_lod == Some(LodTag::Col))
}

/// Main-pass visibility of a draw of `node` under the collision view (collision draws are the
/// overlay's job; render meshes hidden on request).
pub fn draw_visible(st: &State, s: &crate::scene::Scene, node: usize) -> bool {
    if !st.col.show {
        return true;
    }
    if is_col_render_node(s, node) {
        return false;
    }
    !st.col.hide_render
}

/// Render meshes are ghosted under the collision view.
pub fn ghost(st: &State, s: &crate::scene::Scene, node: usize) -> bool {
    st.col.show && !is_col_render_node(s, node)
}

/// Visibility of a node in the collision view (collision nodes shown whatever the LOD filter).
pub fn shows_col(st: &State, s: &crate::scene::Scene, node: usize) -> bool {
    st.col.show && is_col_render_node(s, node)
}

/// After the draw states: render meshes are not pickable under the collision view.
pub fn restrict_pick(st: &mut State) {
    if !st.col.show {
        return;
    }
    let Some(s) = &st.scene else { return };
    for i in 0..s.nodes.len().min(st.vis.len()) {
        if s.nodes[i].mesh.is_some() && !is_col_render_node(s, i) {
            st.vis[i] = false;
        }
    }
}

fn refresh_stats(st: &mut State) {
    let Some(d) = doc(st) else {
        st.col.parts.clear();
        st.col.findings.clear();
        return;
    };
    let key = (st.history.revision, d.nodes.len());
    if st.col.stats_key == Some(key) {
        return;
    }
    let (parts, findings) = (collision_edit::parts(d), collision_edit::findings(d));
    st.col.parts = parts;
    st.col.findings = findings;
    st.col.stats_key = Some(key);
}

/// Rebuild the overlay when the document / view settings changed (called every viewport frame).
pub fn sync_overlay(st: &mut State) {
    if !st.col.show {
        if st.col.key.is_some() {
            st.renderer.set_collision_overlay(&[], &[]);
            st.col.key = None;
            st.viewport_dirty = true;
        }
        return;
    }
    let Some(d) = doc(st) else { return };
    let key = (st.history.revision, d.nodes.len(), st.col.hide_render, st.col.edges, st.col.highlight);
    if st.col.key == Some(key) {
        return;
    }
    refresh_stats(st);
    let d = doc(st).unwrap();
    let flip = if d.space == upfit_scene::Space::ZModeler { Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) } else { Mat4::IDENTITY };
    let part_of: BTreeMap<usize, String> = st.col.parts.iter().flat_map(|p| p.col_nodes.iter().map(move |&n| (n, p.name.clone()))).collect();
    let (mut fill, mut edges) = (Vec::new(), Vec::new());
    for (n, node) in d.nodes.iter().enumerate() {
        if !ec::is_col_node(node) || st.hidden.get(n).copied().unwrap_or(false) {
            continue;
        }
        let Some(mi) = node.mesh else { continue };
        let m = &d.meshes[mi];
        let w = flip * d.world_transform(n);
        let part = part_of.get(&n).cloned().unwrap_or_default();
        let surf = ec::node_surfaces(d, n, &part);
        let pos: Vec<[f32; 3]> = m.positions.iter().map(|p| w.transform_point3(Vec3::from(*p)).to_array()).collect();
        for (f, t) in m.indices.chunks_exact(3).enumerate() {
            let s = surf.get(f).copied().unwrap_or(Surface::new(116, 0));
            let c = surface_color(s);
            let dim = st.col.highlight.is_some_and(|h| h != s.id);
            let a = if dim { 30 } else if st.col.hide_render { 150 } else { 120 };
            let fc = [c.r(), c.g(), c.b(), a];
            let ec_ = [(c.r() as u16 * 3 / 5) as u8, (c.g() as u16 * 3 / 5) as u8, (c.b() as u16 * 3 / 5) as u8, if dim { 40 } else { 230 }];
            let v = [pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]];
            fill.extend(v.iter().map(|p| ColVertex { pos: *p, color: fc }));
            if st.col.edges {
                for k in 0..3 {
                    edges.push(ColVertex { pos: v[k], color: ec_ });
                    edges.push(ColVertex { pos: v[(k + 1) % 3], color: ec_ });
                }
            }
        }
    }
    st.renderer.set_collision_overlay(&fill, &edges);
    st.col.key = Some(key);
    st.viewport_dirty = true;
}

/// Toggle the view (recomputes draw states).
pub fn set_show(st: &mut State, on: bool) {
    st.col.show = on;
    st.draws_dirty = true;
    st.viewport_dirty = true;
    if on && st.selection.mode != SelectMode::Polygon {
        st.selection.mode = SelectMode::Polygon;
        st.selection_changed();
    }
}

// ------------------------------------------------------------------------------------- actions

/// Faces of a part's collision nodes: `all`, `covered` (doors/glass in front -> 142 candidates),
/// `inner` (enclosed) or `id=N`.
pub fn part_faces(st: &State, part: &str, how: &str) -> FaceMap {
    let mut out = FaceMap::new();
    let Some(d) = doc(st) else { return out };
    let Some(pc) = st.col.parts.iter().find(|p| p.name == part).cloned().or_else(|| collision_edit::parts(d).into_iter().find(|p| p.name == part)) else { return out };
    let mut put = |n: usize, f: Vec<u32>| {
        if !f.is_empty() {
            out.entry(n).or_insert_with(BTreeSet::new).extend(f);
        }
    };
    match how {
        "covered" => collision_edit::covered_faces(d, part, st.col.cover_dist).into_iter().for_each(|(n, f)| put(n, f)),
        "inner" => collision_edit::inner_faces(d, part).into_iter().for_each(|(n, f)| put(n, f)),
        h if h.starts_with("id=") => {
            let id: u8 = h[3..].trim().parse().unwrap_or(0);
            for &n in &pc.col_nodes {
                put(n, ec::faces_with_id(d, n, part, id));
            }
        }
        _ => {
            for &n in &pc.col_nodes {
                let k = d.nodes[n].mesh.map(|m| d.meshes[m].triangle_count()).unwrap_or(0) as u32;
                put(n, (0..k).collect());
            }
        }
    }
    out
}

/// Faces with a material id over every collision node.
pub fn faces_with_surface(st: &State, id: u8) -> FaceMap {
    let mut out = FaceMap::new();
    let Some(d) = doc(st) else { return out };
    for p in &st.col.parts {
        for &n in &p.col_nodes {
            let f = ec::faces_with_id(d, n, &p.name, id);
            if !f.is_empty() {
                out.insert(n, f.into_iter().collect());
            }
        }
    }
    out
}

pub fn select_faces(st: &mut State, map: FaceMap, how: Combine) {
    st.selection.mode = SelectMode::Polygon;
    st.selection.combine_faces(map, how);
    st.selection_changed();
}

/// Selected faces that belong to collision nodes.
fn selected_col_faces(st: &State) -> FaceMap {
    let Some(d) = doc(st) else { return FaceMap::new() };
    st.selection.faces.iter().filter(|(n, f)| !f.is_empty() && d.nodes.get(**n).is_some_and(ec::is_col_node)).map(|(n, f)| (*n, f.clone())).collect()
}

/// Assign `surface` to the selected collision faces (one undo step). Returns the face count.
pub fn assign(st: &mut State, surface: Surface) -> usize {
    let sel = selected_col_faces(st);
    let Some(d) = doc(st) else { return 0 };
    let mut edits = Vec::new();
    let mut n_faces = 0;
    for (n, faces) in &sel {
        n_faces += faces.len();
        if let Some(e) = ec::set_face_surfaces(d, *n, faces.iter().copied(), surface) {
            edits.push(e);
        }
    }
    if edits.is_empty() {
        st.status = if sel.is_empty() { "Assign surface: select collision faces first (Polygon mode, View > Collision)".into() } else { "Assign surface: nothing changes".into() };
        return 0;
    }
    let e = if edits.len() == 1 { edits.pop().unwrap() } else { SceneEdit::Batch { label: format!("Collision surface {}", surface.label()), edits } };
    if st.apply_edit(e, None) {
        st.status = format!("{n_faces} collision faces -> {}", surface.label());
        st.col.last = st.status.clone();
        n_faces
    } else {
        0
    }
}

/// Generate a `[COL]` for `part` (one undo step).
pub fn generate(st: &mut State, part: &str, mode: GenMode, max: usize) -> bool {
    let Some(d) = doc(st) else { return false };
    match collision_edit::generate_edit(d, part, mode, max) {
        Ok((e, msg)) => {
            let idx = d.nodes.len();
            if st.apply_edit(e, None) {
                // the render scene gets a placeholder node for the new index: tag it as collision
                if let Some(s) = st.scene.as_mut() {
                    if let Some(n) = s.nodes.get_mut(idx) {
                        n.lod = Some(LodTag::Col);
                        n.eff_lod = Some(LodTag::Col);
                        n.lod_mask = Some(32);
                    }
                }
                st.draws_dirty = true;
                st.status = msg.clone();
                st.col.last = msg;
                return true;
            }
            false
        }
        Err(e) => {
            st.status = format!("Generate [COL]: {e}");
            st.col.last = st.status.clone();
            false
        }
    }
}

fn parse_kv(s: &str) -> BTreeMap<String, String> {
    s.split(',').filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))).collect()
}

fn parse_u16(s: &str) -> Option<u16> {
    let t = s.trim();
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(h) => u16::from_str_radix(h, 16).ok(),
        None => t.parse().ok(),
    }
}

/// CLI automation: `--show-collision`, `--col-hide-render`,
/// `--col-generate part=wing_lf,mode=hull,max=64`, `--col-select part=chassis,how=covered|all|inner|id=142`
/// (`surface=142` selects that id everywhere), `--col-assign surface=142[,flags=0x0c]`
/// (vanilla flags of the id when omitted), `--col-highlight 142`. Applied in that order; each
/// select/assign pair in argument order.
pub fn apply_cli(st: &mut State) {
    let a = st.args.clone();
    if a.show_collision || a.col_hide_render || a.tab.as_deref() == Some("collision") {
        set_show(st, a.show_collision || a.col_hide_render || st.col.show);
        st.col.hide_render = a.col_hide_render;
    }
    for g in &a.col_generate {
        let kv = parse_kv(g);
        let part = kv.get("part").cloned().unwrap_or_else(|| g.trim().to_string());
        let mode = kv.get("mode").and_then(|m| GenMode::parse(m)).unwrap_or(GenMode::Hull);
        let max = kv.get("max").and_then(|m| m.parse().ok()).unwrap_or(64);
        let ok = generate(st, &part, mode, max);
        println!("collision: generate {part} {} -> {ok}: {}", mode.as_str(), st.status);
    }
    refresh_stats(st);
    // --col-select / --col-assign pairs in order
    let n = a.col_select.len().max(a.col_assign.len());
    for i in 0..n {
        if let Some(sel) = a.col_select.get(i) {
            let kv = parse_kv(sel);
            let map = if let Some(id) = kv.get("surface").and_then(|v| v.parse::<u8>().ok()) {
                faces_with_surface(st, id)
            } else {
                part_faces(st, kv.get("part").map(String::as_str).unwrap_or("chassis"), kv.get("how").map(String::as_str).unwrap_or("all"))
            };
            let k: usize = map.values().map(|f| f.len()).sum();
            select_faces(st, map, Combine::Replace);
            println!("collision: selected {k} faces ({sel})");
        }
        if let Some(asg) = a.col_assign.get(i) {
            let kv = parse_kv(asg);
            let id: u8 = kv.get("surface").and_then(|v| v.parse().ok()).unwrap_or(116);
            let fl = kv.get("flags").and_then(|v| parse_u16(v)).unwrap_or_else(|| ec::VEHICLE_SURFACES.iter().find(|(s, _)| s.id == id).map(|(s, _)| s.flags).unwrap_or(0));
            let k = assign(st, Surface::new(id, fl));
            println!("collision: assigned {} to {k} faces", Surface::new(id, fl).label());
        }
    }
    if let Some(h) = a.col_highlight {
        st.col.highlight = Some(h);
    }
    refresh_stats(st);
    if st.col.show {
        let (w, e) = (st.col.findings.iter().filter(|f| f.severity == Severity::Warn).count(), st.col.findings.iter().filter(|f| f.severity == Severity::Error).count());
        println!("collision: {} parts, {} with [COL], {e} E / {w} W / {} I", st.col.parts.len(), st.col.parts.iter().filter(|p| p.has_col()).count(), st.col.findings.len() - w - e);
    }
}

// ------------------------------------------------------------------------------------- panel

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).font(FontId::new(10.5, crate::theme::bold())).color(TEXT_FAINT()));
    ui.add_space(2.0);
}

fn card<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(BG_RAISED())
        .stroke(Stroke::new(1.0, BORDER()))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            f(ui)
        })
        .inner
}

fn chip(ui: &mut egui::Ui, text: &str, c: Color32) {
    ui.label(RichText::new(text).font(FontId::new(10.0, crate::theme::bold())).color(c));
}

fn swatch(ui: &mut egui::Ui, c: Color32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().rect_filled(r, egui::CornerRadius::same(2), c);
}

fn sev_color(s: Severity) -> Color32 {
    match s {
        Severity::Error => RED(),
        Severity::Warn => WARN(),
        Severity::Info => TEXT_DIM(),
    }
}

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    if doc(st).is_none() {
        ui.label(RichText::new("Open a .z3d or a project to edit collision.").color(TEXT_FAINT()));
        return;
    }
    refresh_stats(st);
    let mut actions: Vec<Box<dyn FnOnce(&mut State)>> = Vec::new();
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("col_scroll").show(ui, |ui| {
        // ---- header
        let n_parts = st.col.parts.len();
        let with = st.col.parts.iter().filter(|p| p.has_col()).count();
        let tris: usize = st.col.parts.iter().map(|p| p.tris).sum();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{with}/{n_parts} parts with [COL]")).font(FontId::new(14.0, crate::theme::bold())).color(crate::theme::STRONG()));
            chip(ui, &format!("{tris} TRIS"), TEXT_DIM());
            let w = st.col.findings.iter().filter(|f| f.severity == Severity::Warn).count();
            chip(ui, &format!("{w} W"), if w > 0 { WARN() } else { TEXT_FAINT() });
        });
        ui.horizontal_wrapped(|ui| {
            let mut show = st.col.show;
            if ui.checkbox(&mut show, "Show collision").on_hover_text("View > Collision: [COL] meshes coloured by surface; render meshes ghosted and not pickable; polygon clicks select collision faces").changed() {
                actions.push(Box::new(move |st: &mut State| set_show(st, show)));
            }
            let mut hide = st.col.hide_render;
            if ui.add_enabled(st.col.show, egui::Checkbox::new(&mut hide, "Hide render meshes")).changed() {
                actions.push(Box::new(move |st: &mut State| {
                    st.col.hide_render = hide;
                    st.draws_dirty = true;
                }));
            }
            ui.checkbox(&mut st.col.edges, "Edges");
        });
        // ---- assign
        section(ui, "SURFACE");
        card(ui, |ui| {
            let sel = selected_col_faces(st);
            let nsel: usize = sel.values().map(|f| f.len()).sum();
            for (s, note) in ec::VEHICLE_SURFACES {
                ui.horizontal(|ui| {
                    swatch(ui, surface_color(*s));
                    let on = st.col.surface == *s;
                    if ui.selectable_label(on, RichText::new(s.label()).monospace().size(11.0)).on_hover_text(format!("record {:#x}", s.record())).clicked() {
                        st.col.surface = *s;
                    }
                    ui.label(RichText::new(*note).size(10.5).color(TEXT_FAINT()));
                });
            }
            egui::CollapsingHeader::new(RichText::new(format!("Flags {:#06x}", st.col.surface.flags)).color(TEXT_DIM())).id_salt("col_flags").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (bit, name) in flags::NAMES {
                        let mut on = st.col.surface.flags & bit != 0;
                        if ui.checkbox(&mut on, RichText::new(name).size(10.5)).changed() {
                            st.col.surface.flags = if on { st.col.surface.flags | bit } else { st.col.surface.flags & !bit };
                        }
                    }
                });
                ui.label(RichText::new("Vanilla: glass 0x84 (SEE_THROUGH|SHOOT_THROUGH_FX), 142 0x0C, 123 0x04, NOT_CLIMBABLE / NO_RAGDOLL on some 116").size(10.5).color(TEXT_FAINT()));
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let s = st.col.surface;
                let b = egui::Button::new(RichText::new(format!("Assign to {nsel} selected faces")).color(crate::theme::STRONG())).fill(ACCENT());
                if ui.add_enabled(nsel > 0, b).on_hover_text("One undo step; journaled in an open project").clicked() {
                    actions.push(Box::new(move |st: &mut State| {
                        assign(st, s);
                    }));
                }
                if ui.button(format!("Select {}", s.id)).on_hover_text("Select every collision face with this material id").clicked() {
                    actions.push(Box::new(move |st: &mut State| {
                        let m = faces_with_surface(st, s.id);
                        select_faces(st, m, Combine::Replace);
                    }));
                }
                let mut hl = st.col.highlight == Some(s.id);
                if ui.checkbox(&mut hl, "highlight").on_hover_text("Dim every other surface in the viewport").changed() {
                    st.col.highlight = hl.then_some(s.id);
                }
            });
            if !st.col.last.is_empty() {
                ui.label(RichText::new(&st.col.last).size(11.0).color(TEXT_DIM()));
            }
        });
        // ---- parts
        section(ui, "PARTS");
        card(ui, |ui| {
            egui::Grid::new("col_parts").num_columns(5).spacing([8.0, 3.0]).striped(true).show(ui, |ui| {
                for h in ["part", "tris / verts", "surfaces", "", ""] {
                    ui.label(RichText::new(h).size(10.5).color(TEXT_FAINT()));
                }
                ui.end_row();
                for p in st.col.parts.clone() {
                    let name = p.name.clone();
                    ui.label(RichText::new(&p.name).monospace().size(11.0).color(if p.has_col() { TEXT() } else { WARN() }));
                    if p.has_col() {
                        let over = p.tris > ec::MAX_GEOMETRY_POLYS || p.verts > ec::MAX_GEOMETRY_VERTS;
                        ui.label(RichText::new(format!("{} / {}{}", p.tris, p.verts, if p.bvh() { " BVH" } else { "" })).size(11.0).color(if over { WARN() } else { TEXT_DIM() }))
                            .on_hover_text(format!("vanilla geometry ceiling {} polys / {} verts; above -> BVH", ec::MAX_GEOMETRY_POLYS, ec::MAX_GEOMETRY_VERTS));
                        ui.horizontal(|ui| {
                            for (s, n) in &p.surfaces {
                                swatch(ui, surface_color(*s));
                                ui.label(RichText::new(format!("{} ×{n}", s.id)).size(10.5).color(TEXT_DIM())).on_hover_text(s.label());
                            }
                            if let Some(g) = &p.generated {
                                chip(ui, &format!("GEN {}", g.to_uppercase()), ACCENT());
                            }
                        });
                        if ui.small_button("select").on_hover_text("Select every [COL] face of the part").clicked() {
                            let n2 = name.clone();
                            actions.push(Box::new(move |st: &mut State| {
                                let m = part_faces(st, &n2, "all");
                                select_faces(st, m, Combine::Replace);
                            }));
                        }
                        if ui.small_button("covered").on_hover_text("Select faces behind doors / glass (vanilla gives them 142 PHYS_CAR_VOID; matches 36 of 36 chassis faces of a car made by hand)").clicked() {
                            let n2 = name.clone();
                            actions.push(Box::new(move |st: &mut State| {
                                let m = part_faces(st, &n2, "covered");
                                select_faces(st, m, Combine::Replace);
                            }));
                        }
                    } else {
                        ui.label(RichText::new(format!("box fallback · {} render tris", p.render_tris)).size(11.0).color(WARN()));
                        ui.label("");
                        if ui.small_button("generate").on_hover_text("Generate a [COL] from the render mesh (settings below)").clicked() {
                            let (n2, m, x) = (name.clone(), st.col.gen_mode, st.col.gen_max);
                            actions.push(Box::new(move |st: &mut State| {
                                generate(st, &n2, m, x);
                            }));
                        }
                        ui.label("");
                    }
                    ui.end_row();
                }
            });
        });
        // ---- generate
        section(ui, "GENERATE [COL]");
        card(ui, |ui| {
            let missing: Vec<String> = st.col.parts.iter().filter(|p| !p.has_col()).map(|p| p.name.clone()).collect();
            let rig_parts: Vec<String> = st.col.parts.iter().map(|p| p.name.clone()).collect();
            if st.col.gen_part.is_empty() {
                st.col.gen_part = missing.first().cloned().unwrap_or_default();
            }
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("col_gen_part").selected_text(if st.col.gen_part.is_empty() { "part…".to_string() } else { st.col.gen_part.clone() }).width(130.0).show_ui(ui, |ui| {
                    for n in missing.iter().chain(rig_parts.iter().filter(|n| !missing.contains(n))) {
                        ui.selectable_value(&mut st.col.gen_part, n.clone(), n);
                    }
                });
                ui.selectable_value(&mut st.col.gen_mode, GenMode::Hull, "Convex hull").on_hover_text("Closed convex hull of the render vertices (doors, bonnet, boot, bumpers)");
                ui.selectable_value(&mut st.col.gen_mode, GenMode::Shell, "Decimated shell").on_hover_text("Vertex-clustered render mesh: follows concave parts (wings, arches)");
                ui.add(egui::DragValue::new(&mut st.col.gen_max).range(12..=254).prefix("≤ ").suffix(" tris")).on_hover_text("Triangle budget (vanilla part medians 20-68, geometry ceiling 254)");
                let (p, m, x) = (st.col.gen_part.clone(), st.col.gen_mode, st.col.gen_max);
                let b = egui::Button::new(RichText::new("Generate").color(crate::theme::STRONG())).fill(ACCENT());
                if ui.add_enabled(!p.is_empty(), b).clicked() {
                    actions.push(Box::new(move |st: &mut State| {
                        generate(st, &p, m, x);
                    }));
                }
            });
            ui.label(RichText::new("New mesh gets the part's vanilla default surface (glass for windscreens/windows, else 116); undo removes it.").size(10.5).color(TEXT_FAINT()));
        });
        // ---- findings
        section(ui, "FINDINGS");
        card(ui, |ui| {
            if st.col.findings.is_empty() {
                ui.label(RichText::new("No findings").color(TEXT_FAINT()));
            }
            for f in st.col.findings.clone() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{} {}", f.rule, f.message)).size(11.0).color(sev_color(f.severity)));
                    if f.message.contains("no [COL] mesh") && ui.small_button("Generate").clicked() {
                        let (n2, m, x) = (f.part.clone(), st.col.gen_mode, st.col.gen_max);
                        actions.push(Box::new(move |st: &mut State| {
                            generate(st, &n2, m, x);
                        }));
                    }
                });
            }
        });
    });
    for a in actions {
        a(st);
    }
}
