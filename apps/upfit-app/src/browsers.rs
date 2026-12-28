//! The Material Browser and the Textures Browser as windows, arranged like the ones of
//! ZModeler (screenshots z09, z12): groups on the left, tiles or a list next to them, the picture
//! and its uses on the right. They only look and pick; editing stays in the Materials panel.
//! A tile shows the material's picture or colour (Upfit renders no preview balls).

use std::collections::BTreeSet;

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};

use crate::app::State;
use crate::theme::{ACCENT, BG_RAISED, BORDER, STRONG, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::ui_script::probe;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum MatGroup {
    #[default]
    All,
    Shader(String),
    /// materials of the selected part
    Scene,
    Unused,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum TexGroup {
    #[default]
    All,
    Dict(String),
    Unused,
    /// named by a material, not in the file
    Missing,
}

pub struct Browsers {
    pub materials: bool,
    pub textures: bool,
    mat_group: MatGroup,
    tex_group: TexGroup,
    mat_search: String,
    tex_search: String,
    mat_size: f32,
    tex_size: f32,
    tex: Option<usize>,
}

impl Default for Browsers {
    fn default() -> Self {
        Browsers { materials: false, textures: false, mat_group: MatGroup::All, tex_group: TexGroup::All, mat_search: String::new(), tex_search: String::new(), mat_size: 150.0, tex_size: 48.0, tex: None }
    }
}

/// Textures some material names (index), and the names no texture of the file has.
fn uses(s: &crate::scene::Scene) -> (BTreeSet<usize>, BTreeSet<String>) {
    let (mut used, mut missing) = (BTreeSet::new(), BTreeSet::new());
    for t in s.materials.iter().flat_map(|m| &m.slots) {
        match t.texture {
            Some(i) => {
                used.insert(i);
            }
            None if !t.name.is_empty() => {
                missing.insert(t.name.clone());
            }
            None => {}
        }
    }
    (used, missing)
}

/// Materials of a group, in file order.
fn materials_of(st: &State, g: &MatGroup) -> Vec<usize> {
    let Some(s) = &st.scene else { return vec![] };
    let used = st.used_materials();
    let on_part: BTreeSet<usize> = if *g == MatGroup::Scene { st.selection.nodes.iter().copied().chain(st.selected).flat_map(|n| s.subtree_materials(n)).map(|m| m.0).collect() } else { BTreeSet::new() };
    (0..s.doc_materials)
        .filter(|i| match g {
            MatGroup::All => true,
            MatGroup::Shader(n) => s.materials[*i].shader == *n,
            MatGroup::Scene => on_part.contains(i),
            MatGroup::Unused => !used.contains(i),
        })
        .collect()
}

fn group(ui: &mut egui::Ui, on: bool, indent: f32, text: &str, count: usize, id: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 21.0), Sense::click());
    if on || resp.hovered() {
        ui.painter().rect_filled(r, crate::theme::rad(3), if on { ACCENT().gamma_multiply(0.55) } else { BG_RAISED() });
    }
    let c = if on { STRONG() } else { TEXT() };
    let n = ui.painter().text(Pos2::new(r.right() - 6.0, r.center().y), egui::Align2::RIGHT_CENTER, count.to_string(), egui::FontId::proportional(crate::theme::pt(11.0)), TEXT_FAINT());
    let clip = Rect::from_min_max(r.min, Pos2::new(n.left() - 4.0, r.bottom()));
    ui.painter().with_clip_rect(clip.intersect(ui.clip_rect())).text(Pos2::new(r.left() + 6.0 + indent, r.center().y), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(crate::theme::pt(12.0)), c);
    probe(id, r);
    resp.clicked()
}

/// "Quick search" and "Tiles size", as in both of his windows.
fn head(ui: &mut egui::Ui, search: &mut String, size: &mut f32, range: std::ops::RangeInclusive<f32>, id: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Quick search:").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        let w = (ui.available_width() - 190.0).max(80.0);
        let r = ui.add(egui::TextEdit::singleline(search).desired_width(w));
        probe(&format!("{id}_search"), r.rect);
        ui.label(RichText::new("Tiles size:").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        ui.spacing_mut().slider_width = 90.0;
        let r = ui.add(egui::Slider::new(size, range).show_value(false));
        probe(&format!("{id}_size"), r.rect);
    });
    ui.add_space(4.0);
}

fn picture(ui: &egui::Ui, r: Rect, id: Option<egui::TextureId>, none: Color32) {
    match id {
        Some(id) => {
            ui.painter().image(id, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            ui.painter().rect_filled(r, crate::theme::rad(3), none);
        }
    }
    ui.painter().rect_stroke(r, crate::theme::rad(3), Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
}

fn columns(ui: &mut egui::Ui, shares: &[f32]) -> Vec<egui::Ui> {
    let r = ui.available_rect_before_wrap();
    ui.allocate_rect(r, Sense::hover());
    let mut x = r.left();
    shares
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let c = Rect::from_min_max(Pos2::new(x, r.top()), Pos2::new(x + r.width() * s - 8.0, r.bottom()));
            x += r.width() * s;
            let mut u = ui.new_child(egui::UiBuilder::new().max_rect(c).id_salt(("browser_col", k)));
            u.set_clip_rect(c.intersect(ui.clip_rect()));
            u
        })
        .collect()
}

pub fn windows(st: &mut State, ctx: &egui::Context) {
    if st.ws.browsers.materials {
        let mut open = true;
        // his window: 1130 x 762 of 1914 x 1033
        egui::Window::new("Material Browser").open(&mut open).default_size([900.0, 600.0]).min_width(520.0).default_pos(Pos2::new(330.0, 170.0)).collapsible(false).show(ctx, |ui| materials(st, ui));
        st.ws.browsers.materials = open;
    }
    if st.ws.browsers.textures {
        let mut open = true;
        egui::Window::new("Textures Browser").open(&mut open).default_size([1000.0, 620.0]).min_width(620.0).default_pos(Pos2::new(280.0, 150.0)).collapsible(false).show(ctx, |ui| textures(st, ui));
        st.ws.browsers.textures = open;
    }
}

fn materials(st: &mut State, ui: &mut egui::Ui) {
    if st.scene.is_none() {
        ui.label(RichText::new("Open a vehicle to see its materials.").color(TEXT_DIM()));
        return;
    }
    let mut cols = columns(ui, &[0.24, 0.76]);
    let mut pick = None;
    {
        let ui = &mut cols[0];
        let now = st.ws.browsers.mat_group.clone();
        let mut to = None;
        let count = |g: &MatGroup| materials_of(st, g).len();
        let shaders: BTreeSet<String> = st.scene.as_ref().map(|s| s.materials[..s.doc_materials].iter().map(|m| m.shader.clone()).filter(|n| !n.is_empty()).collect()).unwrap_or_default();
        egui::ScrollArea::vertical().id_salt("mb_groups").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            if group(ui, now == MatGroup::All, 0.0, "All Materials", count(&MatGroup::All), "mb_all") {
                to = Some(MatGroup::All);
            }
            ui.label(RichText::new("  Shaders").size(crate::theme::pt(12.0)).color(TEXT_DIM()));
            for n in &shaders {
                let g = MatGroup::Shader(n.clone());
                if group(ui, now == g, 12.0, n, count(&g), &format!("mb_shader_{n}")) {
                    to = Some(g);
                }
            }
            for (g, t, id) in [(MatGroup::Scene, "Scene Selection", "mb_scene"), (MatGroup::Unused, "Unused Materials", "mb_unused")] {
                if group(ui, now == g, 0.0, t, count(&g), id) {
                    to = Some(g);
                }
            }
        });
        if let Some(g) = to {
            st.ws.browsers.mat_group = g;
        }
    }
    let ui = &mut cols[1];
    let b = &mut st.ws.browsers;
    head(ui, &mut b.mat_search, &mut b.mat_size, 90.0..=260.0, "mb");
    let (find, size) = (b.mat_search.to_lowercase(), b.mat_size);
    let list = materials_of(st, &st.ws.browsers.mat_group);
    let Some(s) = &st.scene else { return };
    let list: Vec<usize> = list.into_iter().filter(|i| find.is_empty() || s.materials[*i].name.to_lowercase().contains(&find) || s.materials[*i].shader.to_lowercase().contains(&find)).collect();
    let foot = 30.0;
    egui::ScrollArea::vertical().id_salt("mb_tiles").max_height((ui.available_height() - foot).max(80.0)).auto_shrink([false, false]).show(ui, |ui| {
        if list.is_empty() {
            ui.label(RichText::new("No material here.").color(TEXT_DIM()));
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
            for i in list {
                let m = &s.materials[i];
                let (r, resp) = ui.allocate_exact_size(Vec2::new(size, size * 0.72 + 40.0), Sense::click());
                probe(&format!("mb_mat_{i}"), r);
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let on = st.sel_material == Some(i) || st.sel_mats.contains(&i);
                ui.painter().rect(r, crate::theme::rad(4), if on { ACCENT().gamma_multiply(0.35) } else { BG_RAISED() }, Stroke::new(1.0, if on || resp.hovered() { crate::theme::FOCUS() } else { BORDER() }), egui::StrokeKind::Inside);
                let side = size * 0.66;
                let pr = Rect::from_center_size(Pos2::new(r.center().x, r.top() + 6.0 + side * 0.5), Vec2::splat(side));
                let mut pu = ui.new_child(egui::UiBuilder::new().max_rect(pr));
                crate::materials_editor::swatch(&mut pu, m, &st.thumbs, true, side);
                let p = ui.painter().with_clip_rect(r.shrink(4.0).intersect(ui.clip_rect()));
                p.text(Pos2::new(r.left() + 6.0, r.bottom() - 32.0), egui::Align2::LEFT_CENTER, &m.name, egui::FontId::new(crate::theme::pt(12.0), crate::theme::bold()), STRONG());
                p.text(Pos2::new(r.left() + 6.0, r.bottom() - 14.0), egui::Align2::LEFT_CENTER, &m.shader, egui::FontId::proportional(crate::theme::pt(11.0)), TEXT_DIM());
                if resp.clicked() || resp.double_clicked() {
                    pick = Some((i, resp.double_clicked()));
                }
                resp.on_hover_text(format!("{}\nShader {}\n{} triangles", m.name, m.shader, m.tris));
            }
        });
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let r = ui.add_enabled(st.sel_material.is_some(), egui::Button::new("Edit"));
        probe("mb_edit", r.rect);
        if r.on_hover_text("Opens the selected material in the Materials panel.").clicked() {
            st.props_tab_request = Some(crate::app::Tab::Materials);
        }
        ui.label(RichText::new("Click selects, double-click also shows it on the car").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
    });
    if let Some((i, twice)) = pick {
        st.sel_mats.clear();
        st.select_material(Some(i), true);
        if twice {
            st.frame_material_pending = Some(i);
        }
    }
}

fn textures(st: &mut State, ui: &mut egui::Ui) {
    let Some((used, missing)) = st.scene.as_ref().map(uses) else {
        ui.label(RichText::new("Open a vehicle to see its textures.").color(TEXT_DIM()));
        return;
    };
    // (name, size, format, dictionary) of every texture in the file
    let all: Vec<(String, String, String, String)> = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| d.textures.iter().map(|t| (t.name.clone(), format!("{}x{}", t.width, t.height), t.format.clone(), t.dictionary.clone())).collect()).unwrap_or_default();
    let dicts: BTreeSet<&String> = all.iter().map(|t| &t.3).filter(|d| !d.is_empty()).collect();
    let mut cols = columns(ui, &[0.32, 0.36, 0.32]);
    {
        let ui = &mut cols[0];
        let now = st.ws.browsers.tex_group.clone();
        let mut to = None;
        egui::ScrollArea::vertical().id_salt("tb_groups").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            if group(ui, now == TexGroup::All, 0.0, "All textures", all.len(), "tb_all") {
                to = Some(TexGroup::All);
            }
            for d in &dicts {
                let g = TexGroup::Dict(d.to_string());
                if group(ui, now == g, 12.0, d, all.iter().filter(|t| t.3 == **d).count(), &format!("tb_dict_{d}")) {
                    to = Some(g);
                }
            }
            if group(ui, now == TexGroup::Unused, 0.0, "Unused", all.len() - used.len().min(all.len()), "tb_unused") {
                to = Some(TexGroup::Unused);
            }
            if group(ui, now == TexGroup::Missing, 0.0, "Missing", missing.len(), "tb_missing") {
                to = Some(TexGroup::Missing);
            }
        });
        if let Some(g) = to {
            st.ws.browsers.tex_group = g;
        }
    }
    {
        let ui = &mut cols[1];
        let b = &mut st.ws.browsers;
        head(ui, &mut b.tex_search, &mut b.tex_size, 28.0..=96.0, "tb");
        let (find, size, g) = (b.tex_search.to_lowercase(), b.tex_size, b.tex_group.clone());
        egui::ScrollArea::vertical().id_salt("tb_list").auto_shrink([false, false]).show(ui, |ui| {
            if g == TexGroup::Missing {
                ui.label(RichText::new("Named by a material, not in this file. The game's shared textures are listed here too.").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                for n in missing.iter().filter(|n| find.is_empty() || n.to_lowercase().contains(&find)) {
                    ui.label(RichText::new(n).size(crate::theme::pt(12.0)));
                }
                return;
            }
            let mut budget = 1;
            for (i, (name, dim, fmt, dict)) in all.iter().enumerate() {
                let here = match &g {
                    TexGroup::Dict(d) => dict == d,
                    TexGroup::Unused => !used.contains(&i),
                    _ => true,
                };
                if !here || !(find.is_empty() || name.to_lowercase().contains(&find)) {
                    continue;
                }
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), size + 6.0), Sense::click());
                probe(&format!("tb_tex_{i}"), r);
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let on = st.ws.browsers.tex == Some(i);
                ui.painter().rect_filled(r, crate::theme::rad(4), if on { ACCENT().gamma_multiply(0.35) } else { BG_RAISED() });
                let id = st.thumbs.iter().find(|t| t.0 == i).map(|t| t.1).or_else(|| crate::uv_editor::thumb(st, ui.ctx(), i, &mut budget));
                picture(ui, Rect::from_min_size(r.min + Vec2::splat(3.0), Vec2::splat(size)), id, BORDER());
                let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                let x = r.left() + size + 12.0;
                p.text(Pos2::new(x, r.center().y - 8.0), egui::Align2::LEFT_CENTER, name, egui::FontId::new(crate::theme::pt(12.0), crate::theme::bold()), STRONG());
                p.text(Pos2::new(x, r.center().y + 8.0), egui::Align2::LEFT_CENTER, format!("Size {dim}   Type {fmt}"), egui::FontId::proportional(crate::theme::pt(11.0)), TEXT_DIM());
                if resp.clicked() {
                    st.ws.browsers.tex = Some(i);
                }
            }
        });
    }
    let ui = &mut cols[2];
    let Some((i, t)) = st.ws.browsers.tex.and_then(|i| Some((i, all.get(i)?))) else {
        ui.label(RichText::new("Pick a texture to see it here.").color(TEXT_DIM()));
        return;
    };
    let w = ui.available_width();
    let box_ = Rect::from_min_size(ui.cursor().min, Vec2::new(w, (ui.available_height() * 0.6).min(w)));
    ui.allocate_rect(box_, Sense::hover());
    probe("tb_preview", box_);
    ui.painter().rect_filled(box_, crate::theme::rad(4), crate::theme::BG_DARK());
    if let Some((id, [tw, th])) = crate::uv_editor::bg_texture(st, ui.ctx(), i) {
        let k = (box_.width() / tw.max(1) as f32).min(box_.height() / th.max(1) as f32);
        picture(ui, Rect::from_center_size(box_.center(), Vec2::new(tw as f32 * k, th as f32 * k)), Some(id), BORDER());
    } else {
        ui.painter().text(box_.center(), egui::Align2::CENTER_CENTER, "No picture for this format", egui::FontId::proportional(crate::theme::pt(12.0)), TEXT_DIM());
    }
    ui.add(egui::Label::new(RichText::new(&t.0).size(crate::theme::pt(12.0)).strong().color(STRONG())).truncate());
    ui.label(RichText::new(format!("{} · {}", t.1, t.2)).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
    ui.separator();
    ui.label(RichText::new("Used in materials").size(crate::theme::pt(12.0)).color(TEXT_DIM()));
    let users: Vec<(usize, String)> = st.scene.as_ref().map(|s| s.materials[..s.doc_materials].iter().enumerate().filter(|(_, m)| m.slots.iter().any(|x| x.texture == Some(i))).map(|(k, m)| (k, m.name.clone())).collect()).unwrap_or_default();
    egui::ScrollArea::vertical().id_salt("tb_users").auto_shrink([false, false]).show(ui, |ui| {
        if users.is_empty() {
            ui.label(RichText::new("None").size(crate::theme::pt(11.5)).color(TEXT_FAINT()));
        }
        for (k, n) in users {
            let r = ui.selectable_label(st.sel_material == Some(k), RichText::new(n).size(crate::theme::pt(12.0)));
            probe(&format!("tb_user_{k}"), r.rect);
            if r.clicked() {
                st.sel_mats.clear();
                st.select_material(Some(k), true);
            }
        }
    });
}

/// For scripts.
pub fn dump(st: &State) -> String {
    let b = &st.ws.browsers;
    let (used, missing) = st.scene.as_ref().map(uses).unwrap_or_default();
    format!(
        "browsers materials {} {:?} {} shown | textures {} {:?} pick {:?} used {} missing {} | material {:?}",
        b.materials, b.mat_group, materials_of(st, &b.mat_group).len(), b.textures, b.tex_group, b.tex, used.len(), missing.len(),
        st.sel_material.and_then(|m| st.scene.as_ref().map(|s| s.materials[m].name.clone())),
    )
}
