//! Tools > Colour template for the livery. The core (`upfit_mesh::uv::template`) draws every
//! painted face of the exported car onto the livery sheet, coloured by the way it faces; three PNG
//! files for the painter. The model is only read.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, FontId, RichText, Vec2};

use crate::app::State;
use crate::theme::{ACCENT, ORANGE, STRONG, TEXT_DIM, TEXT_FAINT};
use crate::ui_script::probe;

type Done = Result<(Vec<PathBuf>, usize, f32), String>;

pub struct TemplateUi {
    pub open: bool,
    path: String,
    size: u32,
    rx: Option<Receiver<Done>>,
    result: Option<Done>,
}

impl Default for TemplateUi {
    fn default() -> Self {
        TemplateUi { open: false, path: String::new(), size: 4096, rx: None, result: None }
    }
}

/// L0 meshes that are exported (ZModeler's "Options" variants are not).
fn nodes(d: &upfit_scene::Scene) -> Vec<usize> {
    upfit_export::rig::Rig::build(d).parts.iter().filter(|p| p.level == 0 && d.nodes[p.node].mesh.is_some()).map(|p| p.node).collect()
}

pub fn open(st: &mut State) {
    let dir = match &st.project_dir {
        Some(d) => d.join("exports").join("uv"),
        None => upfit_export::game::folders().data.join("uv_layouts"),
    };
    st.template.path = dir.join(format!("{}_livery.png", crate::lighting_panel::model_name(st))).display().to_string();
    st.template.result = None;
    st.template.open = true;
}

/// `<name>.png`, `<name>_wire.png`, `<name>_normal.png`
fn files(p: &Path) -> [PathBuf; 3] {
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "livery".into());
    ["", "_wire", "_normal"].map(|x| p.with_file_name(format!("{stem}{x}.png")))
}

fn start(st: &mut State, ctx: &egui::Context) {
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let (d, size, path) = (d.clone_without_textures(), st.template.size, PathBuf::from(st.template.path.trim().trim_matches('"')));
    let (tx, rx) = mpsc::channel();
    st.template.rx = Some(rx);
    st.template.result = None;
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let go = || -> Done {
            let t = upfit_mesh::uv::template::colour_template(&d, &nodes(&d), size).map_err(|e| e.to_string())?;
            if t.faces == 0 {
                return Err("no part has a livery material (vehicle_paint3 to vehicle_paint9)".into());
            }
            if let Some(p) = path.parent() {
                std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
            }
            let out = files(&path);
            for (f, px) in out.iter().zip([&t.combined, &t.wire, &t.normals]) {
                let b = upfit_mesh::uv::template::png_bytes(px, size).map_err(|e| e.to_string())?;
                std::fs::write(f, b).map_err(|e| format!("{}: {e}", f.display()))?;
            }
            Ok((out.to_vec(), t.faces, t.covered))
        };
        let _ = tx.send(go());
        ctx.request_repaint();
    });
}

pub fn window(st: &mut State, ctx: &egui::Context) {
    if let Some(r) = st.template.rx.as_ref().and_then(|r| r.try_recv().ok()) {
        st.template.rx = None;
        st.status = match &r {
            Ok((f, n, _)) => format!("Colour template of {n} faces saved: {}", f[0].display()),
            Err(e) => format!("Colour template not saved: {e}"),
        };
        st.template.result = Some(r);
    }
    if !st.template.open {
        return;
    }
    let mut open = true;
    let r = egui::Window::new(RichText::new("Colour template for the livery").font(FontId::new(crate::theme::pt(14.0), crate::theme::bold())).color(STRONG()))
        .id(egui::Id::unique("template_window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .fade_in(false)
        .fade_out(false)
        .default_pos(ctx.content_rect().center() - Vec2::new(240.0, 130.0))
        .show(ctx, |ui| {
            ui.set_width(480.0);
            ui.add(egui::Label::new(RichText::new("The livery sheet as a picture to paint on: every painted face in the colour of the way it faces (blue = up), with the wireframe on top.").size(crate::theme::pt(12.0)).color(TEXT_DIM())).wrap());
            ui.add_space(4.0);
            let t = &mut st.template;
            ui.horizontal(|ui| {
                ui.label("Size");
                for s in [1024, 2048, 4096] {
                    let r = ui.selectable_label(t.size == s, format!("{s} x {s}"));
                    probe(&format!("template_size_{s}"), r.rect);
                    if r.clicked() {
                        t.size = s;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Save as");
                let r = ui.add(egui::TextEdit::singleline(&mut t.path).desired_width(330.0));
                probe("template_path", r.rect);
                if ui.button("Browse…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("PNG", &["png"]).set_file_name("livery.png").save_file() {
                        t.path = p.display().to_string();
                    }
                }
            });
            ui.label(RichText::new("Three files: the template, _wire (lines only) and _normal (colours only). Existing files of these names are replaced.").size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
            ui.add_space(4.0);
            let busy = t.rx.is_some();
            let mut go = false;
            let mut show = None;
            ui.horizontal(|ui| {
                let r = ui.add_enabled(!busy && !t.path.trim().is_empty(), egui::Button::new(RichText::new("Save").color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
                probe("template_save", r.rect);
                go = r.clicked();
                if busy {
                    ui.spinner();
                }
                if let Some(Ok((f, _, _))) = &t.result {
                    let r = ui.button("Open its folder");
                    probe("template_folder", r.rect);
                    show = r.clicked().then(|| f[0].clone());
                }
            });
            match &t.result {
                Some(Ok((_, n, c))) => {
                    ui.label(RichText::new(format!("Saved: {n} faces, {:.0} % of the sheet is used.", c * 100.0)).size(crate::theme::pt(12.0)));
                }
                Some(Err(e)) => {
                    ui.add(egui::Label::new(RichText::new(format!("Not saved: {e}.")).size(crate::theme::pt(12.0)).color(ORANGE())).wrap());
                }
                None => {}
            }
            if go {
                start(st, ui.ctx());
            }
            if let Some(p) = show {
                crate::shell::show_in_folder(&p);
            }
        });
    if let Some(r) = r {
        probe("template_window", r.response.rect);
    }
    st.template.open = open;
}

/// `until:template-done`
pub fn working(st: &State) -> bool {
    st.template.rx.is_some()
}

pub fn until(st: &State, cond: &str) -> Option<bool> {
    (cond == "template-done").then(|| st.template.rx.is_none() && st.template.result.is_some())
}

pub fn dump(st: &State) -> String {
    let r = match &st.template.result {
        None => "none".into(),
        Some(Err(e)) => format!("error {e}"),
        Some(Ok((f, n, c))) => format!("saved {} files faces {n} covered {:.1}", f.iter().filter(|p| p.is_file()).count(), c * 100.0),
    };
    format!("templatedump: open {} size {} | {r} | undo {}", st.template.open, st.template.size, st.history.undo_depth())
}
