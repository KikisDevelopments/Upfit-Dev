//! Materials editor: the Materials dock tab. Material list (multi-select) on top,
//! the editor of the primary selection below: name, shader (searchable, catalogue-driven),
//! paint1 preset, derived draw bucket, live validator findings, exposed parameters by section
//! (soft-range sliders, vanilla default + reset, preview/export-only marker), texture slots
//! (project/shared/unresolved picker with thumbnails, required marker), engine constants and
//! run-time values locked, viewport paint test colours. Every change is a `SceneEdit` on the
//! document through `State::apply_edit` (undo/redo, project persistence, viewport refresh).

use std::collections::{BTreeSet, HashSet};

use eframe::egui::{self, Align, Color32, FontId, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use upfit_export::material::{self as em, MatFinding, ParamSpec, Preview, Role, ShaderStatus, TexSource};
use upfit_rage::validate::Severity;
use upfit_scene::edit::SceneEdit;
use upfit_scene::{Material, ParamValue};

use crate::app::{State, Tab};
use crate::scene::{MatKind, PaintPreview, Scene, LAYER_TEST_SRGB};
use crate::theme::{self, ACCENT, BG_INPUT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::theme::{chip, section};

#[allow(non_snake_case)]

fn GREEN() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0x3F, 0xB9, 0x8A))

}
#[allow(non_snake_case)]
fn GOLD() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xE0, 0xB0, 0x4C))
}
#[allow(non_snake_case)]
fn RED() -> Color32 {
    crate::theme::error_or(Color32::from_rgb(0xF0, 0x5A, 0x4F))
}
#[allow(non_snake_case)]
fn SEL_FILL() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x1C, 0x2A, 0x45))
}

/// UI-only state of the editor (search boxes, rename buffer, drag grouping, findings cache).
#[derive(Default)]
pub struct EditorUi {
    pub shader_search: String,
    pub tex_search: String,
    pub custom_tex: String,
    pub name_buf: Option<(usize, String)>,
    /// Bumped when a slider drag (or text focus) starts: edits with the same key merge into one
    /// undo step.
    pub drag_seq: u64,
    /// (document revision, own texture names, findings per material)
    cache: Option<(u64, HashSet<String>, Vec<Vec<MatFinding>>)>,
    /// List filter: only materials no sub-mesh uses.
    pub unused_only: bool,
    /// Delete confirmation open (materials still used need a reassignment target).
    pub delete_prompt: bool,
    pub reassign: Option<usize>,
}

/// What the user asked for this frame (applied after the UI pass, outside the borrows).
enum Action {
    Select(usize, bool, bool),
    Frame(usize),
    SetParam { name: String, value: ParamValue, merge: Option<String> },
    SetShader(String),
    SetPreset(Option<String>),
    Rename(String),
    Duplicate,
    /// Save the selected materials as a library preset.
    SavePreset,
    /// Preview (then apply) a material preset on the selected materials.
    ApplyPreset(Box<upfit_library::presets::PresetEntry>),
    AssignToNode,
    MergeSelected,
    Revert,
    Preview(PaintPreview),
    /// Select the faces of the selected materials (Polygon mode).
    SelectFaces,
    /// Give the selected faces the primary material.
    AssignToFaces,
    /// Delete the selected materials (reassigning their geometry to the target, if any).
    Delete(Option<usize>),
}

fn sev_col(s: Severity) -> Color32 {
    match s {
        Severity::Error => RED(),
        Severity::Warn => ORANGE(),
        Severity::Info => TEXT_DIM(),
    }
}

fn to_srgb(c: [f32; 3]) -> Color32 {
    let f = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0).round() as u8
    };
    Color32::from_rgb(f(c[0]), f(c[1]), f(c[2]))
}

fn srgb_to_lin(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) })
}
fn lin_to_srgb(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.max(0.0).powf(1.0 / 2.4) - 0.055 })
}

pub fn swatch(ui: &mut egui::Ui, m: &crate::scene::Material, thumbs: &[(usize, egui::TextureId)], textures_on: bool, size: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let thumb = m.diffuse.and_then(|t| thumbs.iter().find(|(i, _)| *i == t)).map(|(_, id)| *id);
    match thumb {
        Some(id) if textures_on => {
            let tint = Color32::from_rgb(to_srgb(m.tint).r(), to_srgb(m.tint).g(), to_srgb(m.tint).b());
            ui.painter().image(id, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
        }
        _ => {
            let c = if m.kind == MatKind::Emissive { to_srgb(m.emissive) } else { to_srgb(m.color) };
            ui.painter().rect_filled(r, crate::theme::rad(3), c);
        }
    }
    ui.painter().rect_stroke(r, crate::theme::rad(3), Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
}

fn thumb_of(thumbs: &[(usize, egui::TextureId)], ti: usize) -> Option<egui::TextureId> {
    thumbs.iter().find(|(i, _)| *i == ti).map(|(_, id)| *id)
}

fn fmt_n(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn bucket_name(b: u8) -> &'static str {
    match b {
        0 => "opaque",
        1 => "alpha",
        2 => "decal",
        3 => "cutout",
        4 => "opaque, no splash",
        5 => "opaque, no water",
        _ => "?",
    }
}

fn vec_of(v: &ParamValue) -> Vec<[f32; 4]> {
    match v {
        ParamValue::Vectors(r) => r.clone(),
        ParamValue::Texture(_) => vec![],
    }
}

/// The tab.
/// Previews for the sampler rows. Only maps the viewport draws are on the graphics card; the rest
/// (a 16-bit livery sheet, dirt) get a small picture made here, one per frame.
fn all_thumbs(st: &mut State, ctx: &egui::Context) -> Vec<(usize, egui::TextureId)> {
    let mut out = st.thumbs.clone();
    let have: HashSet<usize> = out.iter().map(|x| x.0).collect();
    let n = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map_or(0, |d| d.textures.len());
    let mut budget = 1;
    for t in (0..n).filter(|t| !have.contains(t)) {
        if let Some(id) = crate::uv_editor::thumb(st, ctx, t, &mut budget) {
            out.push((t, id));
        }
    }
    out
}

pub fn materials_ui(st: &mut State, ui: &mut egui::Ui) {
    let thumbs = if st.sel_material.is_some() { all_thumbs(st, ui.ctx()) } else { vec![] };
    // material presets of the library, listed before the scene is borrowed
    let mat_presets = if st.sel_material.is_some() { crate::presets_ui::entries_for(st, upfit_library::presets::PresetKind::Material) } else { vec![] };
    let Some(scene) = st.scene.as_ref() else {
        ui.label(RichText::new("No scene loaded.").color(TEXT_FAINT()));
        return;
    };
    let mut actions: Vec<Action> = Vec::new();
    // findings cache (per document revision); taken out of the editor state for the frame
    let rev = st.history.revision;
    let cache = match (st.editor.cache.take(), scene.doc.as_ref()) {
        (Some(c), Some(_)) if c.0 == rev => c,
        (_, Some(doc)) => {
            let own = em::own_texture_names(doc);
            let f = doc.materials.iter().map(|m| em::check_material(m, &own)).collect();
            (rev, own, f)
        }
        (_, None) => (rev, HashSet::new(), Vec::new()),
    };
    let (_, own, findings) = &cache;

    let n_real = scene.materials.len() - 1;
    let used = scene.materials.iter().filter(|m| m.tris > 0).count();
    let edited = scene.doc.as_ref().map(|d| d.materials.iter().filter(|m| m.shader_params.is_some()).count()).unwrap_or(0);
    let doc_used = st.used_materials();
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{n_real} materials · {used} used · {edited} edited")).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        if scene.doc.is_none() {
            chip(ui, "READ-ONLY (GLB preview)", TEXT_FAINT());
        } else {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let unused = n_real.saturating_sub(doc_used.len());
                ui.checkbox(&mut st.editor.unused_only, RichText::new(format!("Unused only ({unused})")).size(crate::theme::pt(11.0))).on_hover_text("Show only materials no geometry uses (candidates for Delete)");
            });
        }
    });
    ui.add_space(3.0);
    ui.add(egui::TextEdit::singleline(&mut st.mat_filter).hint_text("Filter materials / shaders / textures…").desired_width(f32::INFINITY).margin(Margin::symmetric(6, 3)));
    ui.add_space(4.0);
    let filter = st.mat_filter.to_lowercase();
    let scroll_to = st.scroll_to_material > 0;
    if scroll_to {
        st.scroll_to_material -= 1;
        ui.ctx().request_repaint();
    }
    // ---------------------------------------------------------------- list
    let list_h = if st.sel_material.is_some() && scene.doc.is_some() { (ui.available_height() * 0.34).max(120.0) } else { ui.available_height() };
    egui::ScrollArea::vertical().id_salt("mat-list").max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        for (i, m) in scene.materials.iter().enumerate() {
            if i == n_real && m.tris == 0 {
                continue;
            }
            if !filter.is_empty() && !m.name.to_lowercase().contains(&filter) && !m.shader.to_lowercase().contains(&filter) && !m.slots.iter().any(|s| s.name.to_lowercase().contains(&filter)) {
                continue;
            }
            if st.editor.unused_only && (i >= n_real || doc_used.contains(&i)) {
                continue;
            }
            let primary = st.sel_material == Some(i);
            let selected = primary || st.sel_mats.contains(&i);
            let fill = if selected { SEL_FILL() } else { BG_RAISED() };
            let stroke = if primary { Stroke::new(1.0, crate::theme::FOCUS()) } else if selected { Stroke::new(1.0, crate::theme::fit(Color32::from_rgb(0x2E, 0x4E, 0x8A))) } else { Stroke::new(1.0, BORDER()) };
            let resp = egui::Frame::new().fill(fill).stroke(stroke).corner_radius(crate::theme::rad(5)).inner_margin(Margin::symmetric(7, 4)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    swatch(ui, m, &st.thumbs, st.textures_on, 22.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.horizontal(|ui| {
                            let col = if m.tris == 0 { TEXT_FAINT() } else { crate::theme::STRONG() };
                            ui.add(egui::Label::new(RichText::new(&m.name).font(FontId::new(crate::theme::pt(12.0), theme::bold())).color(col)).truncate());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let t = if m.tris == 0 { "unused".to_string() } else { format!("{} tris", fmt_n(m.tris)) };
                                ui.label(RichText::new(t).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
                            });
                        });
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(if m.shader.is_empty() { "—" } else { &m.shader }).monospace().size(crate::theme::pt(10.5)).color(crate::theme::NAME_TEXT()));
                            if let Some(dm) = scene.doc.as_ref().and_then(|d| d.materials.get(i)) {
                                if dm.shader_params.is_some() {
                                    chip(ui, "EDITED", ACCENT());
                                }
                                let b = em::effective_block(dm);
                                if let Some(c) = b.iter().find(|p| p.name == "matDiffuseColor").map(|p| vec_of(&p.value)).and_then(|v| v.first().copied()) {
                                    if let Some(n) = upfit_export::paint::layer_of(c) {
                                        let name = upfit_export::paint::layer_name(n).unwrap_or("?");
                                        chip(ui, &format!("PAINT {n} · {}", name.split(' ').next().unwrap_or(name).to_uppercase()), if n == 5 { TEXT_FAINT() } else { GOLD() });
                                    }
                                }
                                if let Some(f) = findings.get(i) {
                                    let e = f.iter().filter(|x| x.severity == Severity::Error).count();
                                    let w = f.iter().filter(|x| x.severity == Severity::Warn).count();
                                    if e > 0 {
                                        chip(ui, &format!("{e} E"), RED());
                                    }
                                    if w > 0 {
                                        chip(ui, &format!("{w} W"), ORANGE());
                                    }
                                }
                            }
                        });
                    });
                });
            });
            let head = ui.interact(resp.response.rect, ui.scope_id().with(("mat", i)), Sense::click());
            if head.clicked() {
                let (ctrl, shift) = ui.input(|x| (x.modifiers.command, x.modifiers.shift));
                actions.push(Action::Select(i, ctrl, shift));
            }
            if head.double_clicked() {
                actions.push(Action::Frame(i));
            }
            if primary && scroll_to {
                ui.scroll_to_rect_animation(resp.response.rect, Some(Align::Center), egui::style::ScrollAnimation::none());
            }
        }
    });
    // ---------------------------------------------------------------- editor
    if let (Some(p), Some(doc)) = (st.sel_material, scene.doc.as_ref()) {
        if p < doc.materials.len() {
            ui.add_space(4.0);
            ui.separator();
            let ctx = EdCtx {
                scene,
                doc_mat: &doc.materials[p],
                primary: p,
                sel: &st.sel_mats,
                own,
                findings: findings.get(p).map(|v| v.as_slice()).unwrap_or(&[]),
                thumbs: &thumbs,
                node_sel: st.selected.map(|n| scene.nodes[n].name.clone()),
                pp: st.paint_preview,
                faces_sel: st.selection.face_count(),
                used_sel: st.selected_materials().iter().filter(|m| doc_used.contains(m)).count(),
                n_doc: doc.materials.len(),
                presets: &mat_presets,
                project: st.project.is_some(),
            };
            egui::ScrollArea::vertical().id_salt("mat-editor").auto_shrink([false, false]).show(ui, |ui| {
                editor(ui, &ctx, &mut st.editor, &mut actions);
                crate::ui_script::scroll_pending(ui);
            });
        } else {
            ui.add_space(6.0);
            ui.label(RichText::new("<default> is the fallback for geometry without a material: assign a real material to edit it.").color(TEXT_FAINT()));
        }
    }
    st.editor.cache = Some(cache);
    apply_actions(st, actions);
}

struct EdCtx<'a> {
    /// Library material presets + whether a project is open.
    presets: &'a [upfit_library::presets::PresetEntry],
    project: bool,
    scene: &'a Scene,
    doc_mat: &'a Material,
    primary: usize,
    sel: &'a BTreeSet<usize>,
    own: &'a HashSet<String>,
    findings: &'a [MatFinding],
    thumbs: &'a [(usize, egui::TextureId)],
    node_sel: Option<String>,
    pp: PaintPreview,
    /// Selected faces (viewport polygon selection).
    faces_sel: usize,
    /// How many of the selected materials are used by geometry.
    used_sel: usize,
    n_doc: usize,
}

fn editor(ui: &mut egui::Ui, c: &EdCtx, eu: &mut EditorUi, out: &mut Vec<Action>) {
    let m = c.doc_mat;
    let sname = em::export_shader_name(m);
    let edited = m.shader_params.is_some();
    // ---- name + status
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let buf = match &mut eu.name_buf {
            Some((i, b)) if *i == c.primary => b,
            _ => {
                eu.name_buf = Some((c.primary, m.name.clone()));
                &mut eu.name_buf.as_mut().unwrap().1
            }
        };
        let r = ui.add(egui::TextEdit::singleline(buf).font(FontId::new(crate::theme::pt(14.0), theme::bold())).desired_width(ui.available_width() - 90.0).margin(Margin::symmetric(5, 3)));
        if r.lost_focus() && *buf != m.name && !buf.trim().is_empty() {
            out.push(Action::Rename(buf.clone()));
        }
        if !r.has_focus() && *buf != m.name && !r.lost_focus() {
            *buf = m.name.clone(); // undo/redo changed it
        }
        if edited {
            chip(ui, "EDITED", ACCENT()).on_hover_text("This material's parameter block is edited: the exporter writes it verbatim.");
        } else {
            chip(ui, "IMPORTED", TEXT_DIM()).on_hover_text("Values derived from the z3d (shader, user params, [PAINT:n] tag, texture slots) exactly as the exporter writes them. The first edit keeps all of them as starting values.");
        }
    });
    let others = c.sel.iter().filter(|&&i| i != c.primary).count();
    if others > 0 {
        egui::Frame::new().fill(crate::theme::fit(Color32::from_rgb(0x1A, 0x24, 0x38))).corner_radius(crate::theme::rad(4)).inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
            ui.label(RichText::new(format!("{} materials selected — edits apply to every selected material that has the parameter", others + 1)).size(crate::theme::pt(11.5)).color(TEXT()));
        });
    }
    // ---- presets: save / apply on the selected material(s)
    let tip = format!("Save the {} selected material(s) (shader, parameters, textures) into the library's presets", c.sel.len().max(1));
    match crate::presets_ui::entry_row(ui, upfit_library::presets::PresetKind::Material, c.presets, c.project, &tip) {
        Some(crate::presets_ui::EntryAction::Save) => out.push(Action::SavePreset),
        Some(crate::presets_ui::EntryAction::Apply(e)) => out.push(Action::ApplyPreset(Box::new(e))),
        None => {}
    }
    // ---- actions
    ui.horizontal_wrapped(|ui| {
        if ui.button("Duplicate").on_hover_text("Copy this material (new material at the end of the list)").clicked() {
            out.push(Action::Duplicate);
        }
        let assign = ui.add_enabled(c.faces_sel > 0 || c.node_sel.is_some(), egui::Button::new("Assign to selection")).on_hover_text(match (&c.node_sel, c.faces_sel) {
            (_, n) if n > 0 => format!("Give the {n} selected faces this material (faces move into this material's sub-mesh; one undo step)"),
            (Some(n), _) => format!("Assign this material to every sub-mesh under node '{n}' (Scene tree / viewport pick)"),
            _ => "Select faces (Polygon mode) or a node first".into(),
        });
        if assign.clicked() {
            out.push(if c.faces_sel > 0 { Action::AssignToFaces } else { Action::AssignToNode });
        }
        if ui.button("Select faces").on_hover_text("Select every visible face that uses the selected material(s) (Polygon mode)").clicked() {
            out.push(Action::SelectFaces);
        }
        let nsel = c.sel.len().max(1);
        if ui.button(if nsel > 1 { format!("Delete {nsel}") } else { "Delete".to_string() }).on_hover_text("Delete the selected material(s); used ones need a material to take their geometry").clicked() {
            if c.used_sel == 0 {
                out.push(Action::Delete(None));
            } else {
                eu.delete_prompt = true;
            }
        }
    });
    if eu.delete_prompt {
        egui::Frame::new().fill(crate::theme::fit(Color32::from_rgb(0x38, 0x1C, 0x1A))).corner_radius(crate::theme::rad(4)).inner_margin(Margin::symmetric(8, 5)).show(ui, |ui| {
            ui.label(RichText::new(format!("{} of the selected materials are used by geometry. Reassign their faces to:", c.used_sel)).size(crate::theme::pt(11.5)).color(TEXT()));
            ui.horizontal(|ui| {
                let cur = eu.reassign.filter(|r| *r < c.n_doc && !c.sel.contains(r) && *r != c.primary);
                let label = cur.and_then(|r| c.scene.materials.get(r)).map(|m| m.name.clone()).unwrap_or_else(|| "choose…".into());
                egui::ComboBox::from_id_salt("reassign").selected_text(label).width(220.0).show_ui(ui, |ui| {
                    for (i, m) in c.scene.materials.iter().enumerate().take(c.n_doc) {
                        if i == c.primary || c.sel.contains(&i) {
                            continue;
                        }
                        if ui.selectable_label(cur == Some(i), &m.name).clicked() {
                            eu.reassign = Some(i);
                        }
                    }
                });
                if ui.add_enabled(cur.is_some(), egui::Button::new("Reassign + delete")).clicked() {
                    out.push(Action::Delete(cur));
                    eu.delete_prompt = false;
                }
                if ui.button("Cancel").clicked() {
                    eu.delete_prompt = false;
                }
            });
        });
    }
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(others > 0, egui::Button::new("Merge selected → this")).on_hover_text("Re-point all geometry of the other selected materials to this one").clicked() {
            out.push(Action::MergeSelected);
        }
        if ui.add_enabled(edited, egui::Button::new("Revert to imported")).on_hover_text("Drop the edited block: values derived from the z3d again").clicked() {
            out.push(Action::Revert);
        }
        if ui.button("Frame").clicked() {
            out.push(Action::Frame(c.primary));
        }
    });
    // ---- shader
    section(ui, "Shader");
    shader_combo(ui, c, &sname, eu, out);
    let purpose = em::purpose(&sname);
    if !purpose.is_empty() {
        ui.label(RichText::new(purpose).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
    }
    let bucket = em::bucket_of(m);
    egui::Grid::new("shader-facts").num_columns(2).spacing([10.0, 3.0]).show(ui, |ui| {
        ui.label(RichText::new("Draw bucket").color(TEXT_DIM()));
        ui.label(RichText::new(format!("{bucket} · {}  (from the shader)", bucket_name(bucket))).monospace().size(crate::theme::pt(11.5)).color(TEXT())).on_hover_text("The draw bucket is a function of the shader (and of the vehicle_paint1 preset); it is not editable.");
        ui.end_row();
        if sname == "vehicle_paint1" {
            ui.label(RichText::new("Preset (.sps)").color(TEXT_DIM()));
            ui.horizontal(|ui| {
                let cur = em::preset_of(m);
                for (label, val, tip) in [("Standard", None, "vehicle_paint1.sps, bucket 0"), ("NOSPLASH", Some("nosplash"), "vehicle_nosplash.sps, bucket 4 (vanilla 81 instances)"), ("NOWATER", Some("nowater"), "vehicle_nowater.sps, bucket 5 (vanilla 49 instances)")] {
                    if ui.radio(cur == val, label).on_hover_text(tip).clicked() && cur != val {
                        out.push(Action::SetPreset(val.map(str::to_string)));
                    }
                }
            });
            ui.end_row();
        }
        let notes = em::shader_notes(&sname);
        if !notes.is_empty() {
            ui.label(RichText::new("Vertex data").color(TEXT_DIM()));
            ui.add(egui::Label::new(RichText::new(notes).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
            ui.end_row();
        }
    });
    // ---- findings
    let (e, w, i) = c.findings.iter().fold((0, 0, 0), |a, f| match f.severity {
        Severity::Error => (a.0 + 1, a.1, a.2),
        Severity::Warn => (a.0, a.1 + 1, a.2),
        Severity::Info => (a.0, a.1, a.2 + 1),
    });
    section(ui, "Live validation");
    if c.findings.is_empty() {
        ui.label(RichText::new("✔ no findings on this material").size(crate::theme::pt(11.5)).color(GREEN()));
    } else {
        ui.label(RichText::new(format!("{e} errors · {w} warnings · {i} infos")).size(crate::theme::pt(11.5)).color(if e > 0 { RED() } else if w > 0 { ORANGE() } else { TEXT_DIM() }));
        for f in c.findings {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(f.rule).monospace().size(crate::theme::pt(10.5)).color(sev_col(f.severity)));
                ui.add(egui::Label::new(RichText::new(&f.message).size(crate::theme::pt(11.0)).color(TEXT())).wrap());
            });
        }
    }
    // ---- parameters
    let Some(specs) = em::param_specs(&sname) else { return };
    let block = em::effective_block(m);
    let value_of = |name: &str| block.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.value.clone());
    let mut ordered: Vec<&ParamSpec> = specs.iter().collect();
    ordered.sort_by_key(|s| (em::section_rank(s.section), s.role != Role::Paint));
    let mut cur_section = "";
    for s in ordered.iter().filter(|s| matches!(s.role, Role::Exposed | Role::Paint)) {
        if s.section != cur_section {
            section(ui, s.section);
            cur_section = s.section;
        }
        let Some(v) = value_of(&s.name) else { continue };
        param_row(ui, c, s, &vec_of(&v), eu, out);
    }
    section(ui, "Textures");
    for s in ordered.iter().filter(|s| s.role == Role::Texture) {
        let cur = match value_of(&s.name) {
            Some(ParamValue::Texture(t)) => t,
            _ => None,
        };
        texture_row(ui, c, s, cur, eu, out);
    }
    ui.add_space(6.0);
    let locked: Vec<&&ParamSpec> = ordered.iter().filter(|s| s.role == Role::Locked).collect();
    let runtime: Vec<&&ParamSpec> = ordered.iter().filter(|s| s.role == Role::Runtime).collect();
    for (title, list, tip) in [
        ("🔒 Engine constants", locked, "Identical in every car of the game: written with the vanilla value, not editable."),
        ("🔒 Runtime-overwritten", runtime, "Overwritten by the game at run time (dirt colour/level, dimmers, UV animation): file values are fallbacks only."),
    ] {
        egui::CollapsingHeader::new(RichText::new(format!("{title} ({})", list.len())).size(crate::theme::pt(11.5)).color(TEXT_DIM())).id_salt(title).default_open(false).show(ui, |ui| {
            ui.label(RichText::new(tip).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            egui::Grid::new((title, "g")).num_columns(2).spacing([10.0, 2.0]).show(ui, |ui| {
                for s in list {
                    ui.label(RichText::new(&s.name).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                    let v = value_of(&s.name).map(|v| vec_of(&v)).unwrap_or_default();
                    let txt: Vec<String> = v.iter().map(|r| format!("({} {} {} {})", r[0], r[1], r[2], r[3])).collect();
                    let flagged = c.findings.iter().any(|f| f.param.as_deref() == Some(&s.name));
                    ui.label(RichText::new(txt.join(" ")).monospace().size(crate::theme::pt(10.5)).color(if flagged { ORANGE() } else { TEXT_FAINT() }));
                    ui.end_row();
                }
            });
        });
    }
    // ---- viewport paint test colours
    egui::CollapsingHeader::new(RichText::new("Viewport paint test colours").size(crate::theme::pt(11.5)).color(TEXT_DIM())).id_salt("pp").default_open(false).show(ui, |ui| {
        ui.label(RichText::new("Preview only (not exported): in game carvariations.meta colour sets fill the layers.").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
        let mut pp = c.pp;
        let mut changed = false;
        egui::Grid::new("pp-g").num_columns(2).spacing([10.0, 2.0]).show(ui, |ui| {
            for (k, name) in upfit_export::paint::LAYER_NAMES.iter().enumerate() {
                if k == 4 {
                    continue; // layer 5 = not paintable: texture colour
                }
                ui.label(RichText::new(format!("{} · {name}", k + 1)).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                let mut s = lin_to_srgb(pp.layers[k]);
                if ui.color_edit_button_rgb(&mut s).changed() {
                    pp.layers[k] = srgb_to_lin(s);
                    changed = true;
                }
                ui.end_row();
            }
        });
        if ui.small_button("Reset test colours").clicked() {
            pp = PaintPreview::default();
            changed = true;
        }
        if changed {
            out.push(Action::Preview(pp));
        }
    });
    ui.add_space(12.0);
}

fn shader_combo(ui: &mut egui::Ui, c: &EdCtx, sname: &str, eu: &mut EditorUi, out: &mut Vec<Action>) {
    let raw = c.doc_mat.shader.clone().unwrap_or_default();
    let shown = if raw.eq_ignore_ascii_case(sname) || raw.is_empty() { sname.to_string() } else { format!("{sname}  (from '{raw}')") };
    egui::ComboBox::from_id_salt("shader-combo").width(ui.available_width() - 4.0).height(420.0).selected_text(RichText::new(shown).monospace().color(crate::theme::NAME_TEXT())).show_ui(ui, |ui| {
        ui.add(egui::TextEdit::singleline(&mut eu.shader_search).hint_text("Search shaders…").desired_width(f32::INFINITY));
        let q = eu.shader_search.to_lowercase();
        for ch in em::shader_choices() {
            if !q.is_empty() && !ch.name.contains(&q) && !ch.purpose.to_lowercase().contains(&q) {
                continue;
            }
            if ch.status == ShaderStatus::NoVanillaGeometry && ch.name != sname {
                continue; // R13: not offered
            }
            let label = format!("{}   · bucket {} · {}×", ch.name, ch.buckets, ch.instances);
            match ch.status {
                ShaderStatus::EnhancedOnly => {
                    ui.add_enabled(false, egui::Button::selectable(false, RichText::new(format!("{}   · Enhanced only", ch.name)).color(TEXT_FAINT()))).on_disabled_hover_text(ch.purpose);
                }
                _ => {
                    let r = ui.add(egui::Button::selectable(ch.name == sname, RichText::new(label).monospace().size(crate::theme::pt(11.5)))).on_hover_text(ch.purpose);
                    if r.clicked() && ch.name != sname {
                        out.push(Action::SetShader(ch.name.clone()));
                        ui.close();
                    }
                }
            }
        }
    })
    .response
    .on_hover_text("Changing the shader re-templates the parameter block from the vanilla signature; parameters present in both keep their values.");
}

fn reset_button(ui: &mut egui::Ui, enabled: bool) -> bool {
    ui.add_enabled(enabled, egui::Button::new(RichText::new("↺").size(crate::theme::pt(12.0))).small().frame(false)).on_hover_text("Reset to the value most cars of the game have").clicked()
}

fn preview_chip(ui: &mut egui::Ui, p: Preview) {
    match p {
        Preview::ExportOnly => {
            chip(ui, "export-only", TEXT_FAINT()).on_hover_text("No viewport preview for this parameter: it is written to the .yft only.");
        }
        _ => {
            chip(ui, "preview", GREEN()).on_hover_text("The viewport shows this value.");
        }
    }
}

fn inline_findings(ui: &mut egui::Ui, c: &EdCtx, name: &str) {
    for f in c.findings.iter().filter(|f| f.param.as_deref() == Some(name)) {
        ui.add(egui::Label::new(RichText::new(format!("⚠ {}  {}", f.rule, f.message)).size(crate::theme::pt(10.5)).color(sev_col(f.severity))).wrap());
    }
}

fn param_row(ui: &mut egui::Ui, c: &EdCtx, s: &ParamSpec, v: &[[f32; 4]], eu: &mut EditorUi, out: &mut Vec<Action>) {
    let cur = v.first().copied().unwrap_or([0.0; 4]);
    let def = s.default0();
    let set = |out: &mut Vec<Action>, nv: [f32; 4], merge: Option<String>| {
        let mut regs = v.to_vec();
        if regs.is_empty() {
            regs.push(nv);
        } else {
            regs[0] = nv;
        }
        out.push(Action::SetParam { name: s.name.clone(), value: ParamValue::Vectors(regs), merge });
    };
    if s.role == Role::Paint {
        let layer = upfit_export::paint::layer_of(cur);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Paint layer").color(TEXT()));
            let text = match layer {
                Some(n) => format!("{n} · {}", upfit_export::paint::LAYER_NAMES[n as usize - 1]),
                None if cur[0] == 2.0 => format!("invalid (2,{},{})", cur[1], cur[2]),
                None => "Custom RGB tint".into(),
            };
            egui::ComboBox::from_id_salt("paint-layer").width(190.0).selected_text(text).show_ui(ui, |ui| {
                for n in 1..=7u8 {
                    let nm = upfit_export::paint::LAYER_NAMES[n as usize - 1];
                    if ui.selectable_label(layer == Some(n), format!("{n} · {nm}")).clicked() {
                        set(out, [2.0, n as f32, n as f32, 0.0], None);
                    }
                }
                if ui.selectable_label(layer.is_none(), "Custom RGB tint").clicked() && layer.is_some() {
                    set(out, [1.0, 1.0, 1.0, 0.0], None);
                }
            });
            if let Some(n) = layer {
                let col = if n == 5 { [1.0; 3] } else { c.pp.layers[n as usize - 1] };
                let (r, _) = ui.allocate_exact_size(Vec2::new(16.0, 16.0), Sense::hover());
                ui.painter().rect_filled(r, crate::theme::rad(3), to_srgb(col));
                ui.painter().rect_stroke(r, crate::theme::rad(3), Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
            }
            if reset_button(ui, cur != def) {
                set(out, def, None);
            }
            preview_chip(ui, s.preview);
        })
        .response
        .on_hover_text("matDiffuseColor: (2,n,n,0) selects paint layer n (carvariations colour set); any other value is a literal RGB tint. The viewport uses the test colours below.");
        if layer.is_none() && cur[0] != 2.0 {
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                let mut rgb = [cur[0].clamp(0.0, 1.0), cur[1].clamp(0.0, 1.0), cur[2].clamp(0.0, 1.0)];
                if ui.color_edit_button_rgb(&mut rgb).changed() {
                    set(out, [rgb[0], rgb[1], rgb[2], cur[3]], Some(format!("tint{}", eu.drag_seq)));
                }
                ui.label(RichText::new(format!("({:.3}, {:.3}, {:.3}, {:.0})", cur[0], cur[1], cur[2], cur[3])).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM()));
            });
        }
        inline_findings(ui, c, &s.name);
        return;
    }
    if s.name.eq_ignore_ascii_case("matDiffuseColor2") {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Livery tint (matDiffuseColor2)").color(TEXT()));
            let mut rgb = [cur[0].clamp(0.0, 1.0), cur[1].clamp(0.0, 1.0), cur[2].clamp(0.0, 1.0)];
            if ui.color_edit_button_rgb(&mut rgb).changed() {
                set(out, [rgb[0], rgb[1], rgb[2], cur[3]], Some(format!("tint2{}", eu.drag_seq)));
            }
            ui.label(RichText::new(format!("w {}", cur[3])).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM()));
            if reset_button(ui, cur != def) {
                set(out, def, None);
            }
            preview_chip(ui, s.preview);
        })
        .response
        .on_hover_text("Vanilla constant (1,1,1,1); ZModeler writes the z3d value (author export: (1,1,1,0)).");
        inline_findings(ui, c, &s.name);
        return;
    }
    let comps = s.varying_components();
    let flagged = c.findings.iter().any(|f| f.param.as_deref() == Some(&s.name) && f.severity >= Severity::Warn);
    ui.horizontal(|ui| {
        ui.label(RichText::new(&s.name).color(if flagged { ORANGE() } else { TEXT() }))
            .on_hover_text(format!("default {:?} (most cars of the game)\n{} range {}\nrange in all cars {}", def, em::export_shader_name(c.doc_mat), fmt_range(&s.min, &s.max), fmt_range(&s.global_min, &s.global_max)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            preview_chip(ui, s.preview);
            if reset_button(ui, cur != def) {
                set(out, def, None);
            }
        });
    });
    let multi = comps.len() > 1;
    for k in comps {
        let (lo, hi) = s.slider_range(k);
        let mut x = cur[k] as f64;
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            if multi {
                ui.label(RichText::new(["x", "y", "z", "w"][k.min(3)]).monospace().size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            }
            ui.spacing_mut().slider_width = (ui.available_width() - 90.0).max(80.0);
            let log = hi / lo.max(1e-6) > 200.0 && lo >= 0.0;
            let r = ui.add(egui::Slider::new(&mut x, lo..=hi).clamping(egui::SliderClamping::Never).logarithmic(log).max_decimals(4));
            if r.drag_started() || r.gained_focus() {
                eu.drag_seq += 1;
            }
            if r.changed() {
                let mut nv = cur;
                nv[k] = x as f32;
                set(out, nv, Some(format!("{}:{}:{}", s.name, k, eu.drag_seq)));
            }
            // vanilla default + shader range marker
            if (cur[k] - def[k]).abs() > 1e-6 {
                ui.label(RichText::new(format!("def {}", def[k])).size(crate::theme::pt(10.0)).color(TEXT_FAINT()));
            }
        });
    }
    inline_findings(ui, c, &s.name);
}

fn fmt_range(lo: &[f64], hi: &[f64]) -> String {
    lo.iter().zip(hi).map(|(a, b)| format!("{a}..{b}")).collect::<Vec<_>>().join("; ")
}

fn texture_row(ui: &mut egui::Ui, c: &EdCtx, s: &ParamSpec, cur: Option<String>, eu: &mut EditorUi, out: &mut Vec<Action>) {
    let textures = &c.scene.textures;
    let key = cur.as_deref().map(crate::scene::tex_key);
    let ti = key.as_ref().and_then(|k| textures.iter().position(|t| crate::scene::tex_key(&t.name) == *k));
    let src = cur.as_deref().map(|n| em::tex_source(n, c.own));
    egui::Frame::new().fill(BG_INPUT()).corner_radius(crate::theme::rad(4)).inner_margin(Margin::symmetric(6, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            // thumbnail
            let (r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            let pic = ti.and_then(|t| thumb_of(c.thumbs, t));
            crate::ui_script::probe(&format!("mat_tex_{}{}", s.name, if pic.is_some() { "" } else { "_nopicture" }), r);
            match pic {
                Some(id) => {
                    ui.painter().image(id, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    ui.painter().rect_filled(r, crate::theme::rad(3), crate::theme::fit(Color32::from_rgb(0x22, 0x24, 0x28)));
                    let t = if cur.is_none() { "∅" } else { "?" };
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, t, FontId::new(crate::theme::pt(12.0), egui::FontFamily::Proportional), TEXT_FAINT());
                }
            }
            ui.painter().rect_stroke(r, crate::theme::rad(3), Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&s.name).size(crate::theme::pt(11.5)).color(TEXT()));
                    if s.required {
                        chip(ui, "REQUIRED", GOLD()).on_hover_text("Every car of the game has a texture here with this shader");
                    }
                    if s.always_empty {
                        chip(ui, "ENGINE", TEXT_FAINT()).on_hover_text("Empty in every vanilla instance (engine-driven damage map): keep empty");
                    }
                    match &src {
                        Some(TexSource::Own) => {
                            let t = ti.map(|t| &textures[t]);
                            let info = t.map(|t| format!("OWN · {}×{} {}", t.width, t.height, t.format.trim_start_matches("DXGI:").trim_start_matches("D3D:"))).unwrap_or("OWN".into());
                            chip(ui, &info, GREEN()).on_hover_text(match t {
                                Some(t) => format!(
                                    "{}\n{}×{} · {} · {} mips · {:.0} KB · z3d dictionary {}\nrender path: {}\n{}",
                                    t.name,
                                    t.width,
                                    t.height,
                                    t.format,
                                    t.mips,
                                    t.source_bytes as f64 / 1024.0,
                                    if t.dictionary.is_empty() { "—" } else { &t.dictionary },
                                    t.note,
                                    if t.width.max(t.height) >= 512 { "exported to <name>.ytd minus the top mip, full size in <name>+hi.ytd (>= 512 px)" } else { "exported to <name>.ytd" }
                                ),
                                None => "embedded in <name>.ytd".into(),
                            });
                        }
                        Some(TexSource::Shared(d)) => {
                            chip(ui, &format!("SHARED · {d}"), crate::theme::NAME_TEXT()).on_hover_text("Resolved at run time from a vanilla shared dictionary");
                        }
                        Some(TexSource::Unresolved) => {
                            chip(ui, "UNRESOLVED", ORANGE()).on_hover_text("Not a project texture and not in a vanilla shared dictionary: renders missing in game");
                        }
                        None => {}
                    }
                    if s.preview == Preview::DiffuseTexture {
                        preview_chip(ui, s.preview);
                    }
                });
                let shown = cur.clone().unwrap_or_else(|| "(empty)".into());
                let cb = egui::ComboBox::from_id_salt(("tex", &s.name)).width(ui.available_width() - 4.0).height(360.0).selected_text(RichText::new(shown).monospace().size(crate::theme::pt(11.0))).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show_ui(ui, |ui| {
                    // a click into the search box closed the list
                    let before = out.len();
                    let r = ui.add(egui::TextEdit::singleline(&mut eu.tex_search).hint_text("Search project textures…").desired_width(f32::INFINITY));
                    crate::ui_script::probe("mat_tex_search", r.rect);
                    let set = |out: &mut Vec<Action>, v: Option<String>| out.push(Action::SetParam { name: s.name.clone(), value: ParamValue::Texture(v), merge: None });
                    if ui.selectable_label(cur.is_none(), RichText::new("(empty)").color(TEXT_DIM())).clicked() {
                        set(out, None);
                    }
                    if let Some(d) = &s.default_texture {
                        if ui.selectable_label(key.as_deref() == Some(d.as_str()), RichText::new(format!("{d}   · vanilla default")).monospace().size(crate::theme::pt(11.0))).clicked() {
                            set(out, Some(d.clone()));
                        }
                    }
                    ui.separator();
                    crate::theme::sub(ui, "Project textures (own .ytd)");
                    let q = eu.tex_search.to_lowercase();
                    for (k, t) in textures.iter().enumerate() {
                        if !q.is_empty() && !t.name.to_lowercase().contains(&q) {
                            continue;
                        }
                        let tk = crate::scene::tex_key(&t.name);
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                            if let Some(id) = thumb_of(c.thumbs, k) {
                                ui.painter().image(id, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                            } else {
                                ui.painter().rect_filled(r, crate::theme::rad(2), crate::theme::fit(Color32::from_rgb(0x22, 0x24, 0x28)));
                            }
                            let label = format!("{tk}   {}×{}", t.width, t.height);
                            let r = ui.selectable_label(key.as_deref() == Some(tk.as_str()), RichText::new(label).monospace().size(crate::theme::pt(11.0)));
                            crate::ui_script::probe(&format!("mat_tex_pick_{tk}"), r.rect);
                            if r.clicked() {
                                set(out, Some(tk.clone()));
                            }
                        });
                    }
                    ui.separator();
                    crate::theme::sub(ui, "By name (shared dictionary: vehshare, …)");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut eu.custom_tex).hint_text("texture name").desired_width(180.0));
                        let ok = !eu.custom_tex.trim().is_empty();
                        if ui.add_enabled(ok, egui::Button::new("Use")).clicked() {
                            set(out, Some(eu.custom_tex.trim().to_ascii_lowercase()));
                        }
                    });
                    if out.len() > before {
                        ui.close();
                    }
                });
                crate::ui_script::probe(&format!("mat_tex_menu_{}", s.name), cb.response.rect);
            });
        });
        inline_findings(ui, c, &s.name);
    });
    ui.add_space(2.0);
}

// ------------------------------------------------------------------------------------ actions

fn apply_actions(st: &mut State, actions: Vec<Action>) {
    for a in actions {
        match a {
            Action::Select(i, ctrl, shift) => {
                if ctrl {
                    if st.sel_mats.contains(&i) {
                        st.sel_mats.remove(&i);
                        if st.sel_material == Some(i) {
                            let next = st.sel_mats.iter().next().copied();
                            st.select_material(next, false);
                        }
                    } else {
                        st.sel_mats.insert(i);
                        st.select_material(Some(i), false);
                    }
                } else if shift {
                    let a = st.sel_material.unwrap_or(i);
                    let (lo, hi) = (a.min(i), a.max(i));
                    st.sel_mats.extend(lo..=hi);
                    st.select_material(Some(i), false);
                } else {
                    let again = st.sel_material == Some(i) && st.sel_mats.len() <= 1;
                    st.sel_mats.clear();
                    if again {
                        st.select_material(None, false);
                    } else {
                        st.sel_mats.insert(i);
                        st.select_material(Some(i), false);
                    }
                }
            }
            Action::Frame(i) => {
                st.select_material(Some(i), false);
                st.frame_material_pending = Some(i);
            }
            Action::SetParam { name, value, merge } => {
                let label = format!("Set {name}");
                st.edit_selected(&label, merge, |m| m.set_param_value(&name, value.clone()));
            }
            Action::SetShader(sh) => {
                let label = format!("Shader → {sh}");
                st.edit_selected_with(&label, None, |m| em::retemplate(m, &sh));
            }
            Action::SetPreset(p) => {
                st.edit_selected("Paint preset", None, |m| {
                    if em::export_shader_name(m) != "vehicle_paint1" {
                        return false;
                    }
                    m.preset = p.clone();
                    true
                });
            }
            Action::Rename(n) => {
                if let Some(p) = st.sel_material {
                    st.edit_materials(&[p], "Rename material", None, |m| {
                        let mut r = m.clone();
                        r.name = n.clone();
                        Some(r)
                    }, false);
                }
            }
            Action::Revert => {
                st.edit_selected_with("Revert to imported", None, |m| {
                    let mut r = m.clone();
                    r.shader_params = None;
                    r.preset = None;
                    Some(r)
                });
            }
            Action::Duplicate => st.duplicate_material(),
            Action::SavePreset => {
                let sel = st.selected_materials();
                crate::presets_ui::open_save(st, crate::presets_ui::EntryCtx::Materials(sel));
            }
            Action::ApplyPreset(e) => {
                let sel = st.selected_materials();
                crate::presets_ui::open_preview(st, *e, sel);
            }
            Action::AssignToNode => st.assign_to_selected_node(),
            Action::MergeSelected => st.merge_selected_materials(),
            Action::SelectFaces => {
                let mats = st.selected_materials();
                st.select_faces_by_material(&mats, crate::selection::Combine::Replace);
            }
            Action::AssignToFaces => {
                if let Some(p) = st.sel_material {
                    st.assign_material_to_faces(p);
                }
            }
            Action::Delete(re) => {
                let mut del = st.selected_materials();
                del.sort_unstable();
                st.delete_materials(&del, re);
            }
            Action::Preview(pp) => {
                st.paint_preview = pp;
                st.after_doc_change();
            }
        }
    }
}

/// Edits addressed to the materials: batch of SetMaterial (materialised first).
pub fn set_material_edits(doc: &upfit_scene::Scene, idxs: &[usize], materialize: bool, mut f: impl FnMut(&Material) -> Option<Material>) -> Vec<SceneEdit> {
    let mut edits = Vec::new();
    for &i in idxs {
        let Some(from) = doc.materials.get(i) else { continue };
        let mut base = from.clone();
        if materialize {
            em::materialize(&mut base);
        }
        if let Some(to) = f(&base) {
            edits.push(SceneEdit::SetMaterial { index: i, from: Box::new(from.clone()), to: Box::new(to) });
        }
    }
    edits
}

#[allow(dead_code)]
fn _tab(_: Tab) {}

#[allow(dead_code)]
const _UNUSED: [[f32; 3]; 7] = LAYER_TEST_SRGB;
