//! Preflight dock panel: runs `upfit_rage::validate` on the project's would-be export (in-memory
//! `upfit_export::export_vehicle` of the open .z3d) or on exported files picked via
//! File > Check model files…, and lists the findings by level. The status line
//! ("N errors, M warnings") is what the future Export action gates on.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use eframe::egui::{self, Color32, RichText};
use upfit_rage::validate::{FileReport, Severity, Target};

use crate::theme::{ACCENT, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};

#[allow(non_snake_case)]

fn RED() -> Color32 {

    crate::theme::error_or(Color32::from_rgb(0xE5, 0x48, 0x4D))

}

/// Shader name + texture names per shader index of each validated .yft (to map a finding's
/// shader index back to an app material).
#[derive(Clone, Debug, Default)]
pub struct ShaderInfo {
    pub name: String,
    pub textures: Vec<String>,
}

pub struct RunResult {
    pub source: String,
    pub reports: Vec<FileReport>,
    /// per file name: shader infos
    pub shaders: Vec<(String, Vec<ShaderInfo>)>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Preflight {
    pub result: Option<RunResult>,
    pub running: Option<(String, Receiver<RunResult>)>,
    pub show_info: bool,
    /// set when a run finishes (for automation)
    pub done_runs: u32,
}

/// What a click on a finding should select in the app.
pub enum Pick {
    Bone(String),
    Material { shader: String, textures: Vec<String> },
    Texture(String),
}

impl Preflight {
    pub fn counts(&self) -> Option<(usize, usize, usize)> {
        let r = self.result.as_ref()?;
        let mut c = (0, 0, 0);
        for f in r.reports.iter().flat_map(|r| r.findings.iter()) {
            match f.severity {
                Severity::Error => c.0 += 1,
                Severity::Warn => c.1 += 1,
                Severity::Info => c.2 += 1,
            }
        }
        Some(c)
    }

    /// The gate the Export action will use: `Some(true)` when the last run had no errors.
    #[allow(dead_code)]
    pub fn export_allowed(&self) -> Option<bool> {
        self.counts().map(|c| c.0 == 0 && self.result.as_ref().is_some_and(|r| r.error.is_none()))
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn poll(&mut self) -> bool {
        let Some((_, rx)) = &self.running else { return false };
        match rx.try_recv() {
            Ok(r) => {
                self.result = Some(r);
                self.running = None;
                self.done_runs += 1;
                true
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.running = None;
                false
            }
            Err(_) => false,
        }
    }

    fn spawn(&mut self, ctx: &egui::Context, label: String, job: impl FnOnce() -> RunResult + Send + 'static) {
        if self.running.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::Builder::new()
            .name("upfit-preflight".into())
            .spawn(move || {
                let _ = tx.send(job());
                ctx2.request_repaint();
            })
            .expect("spawn preflight thread");
        self.running = Some((label, rx));
    }

    /// Export an in-memory document (edited materials included) and validate the package.
    pub fn run_scene(&mut self, ctx: &egui::Context, label: String, scene: upfit_scene::Scene, name: String) {
        let label = format!("{IN_MEMORY}{label}");
        let l2 = label.clone();
        self.spawn(ctx, label, move || {
            let t = Instant::now();
            let res = (|| -> anyhow::Result<Vec<(String, Vec<u8>)>> {
                let opts = upfit_export::ExportOptions { name, ..Default::default() };
                Ok(upfit_export::export_vehicle(&scene, &opts)?.files)
            })();
            finish(l2, res, t)
        });
    }

    /// Export the open .z3d in memory and validate the package.
    #[allow(dead_code)]
    pub fn run_project(&mut self, ctx: &egui::Context, z3d: PathBuf) {
        let label = format!("{IN_MEMORY}{}", z3d.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        let l2 = label.clone();
        self.spawn(ctx, label, move || {
            let t = Instant::now();
            let res = (|| -> anyhow::Result<Vec<(String, Vec<u8>)>> {
                let bytes = std::fs::read(&z3d)?;
                let z = upfit_z3d::Z3dFile::from_bytes(&bytes, &z3d.to_string_lossy()).map_err(|e| anyhow::anyhow!("z3d: {e}"))?;
                let project = upfit_z3d::Project::load(&z);
                let scene = upfit_z3d::project_to_scene(&z, &project);
                let name: String = z3d
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_else(|| "vehicle".into())
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                let opts = upfit_export::ExportOptions { name, ..Default::default() };
                let out = upfit_export::export_vehicle(&scene, &opts)?;
                Ok(out.files)
            })();
            finish(l2, res, t)
        });
    }

    /// Validate files on disk (each .yft picks up its sibling .ytd files).
    pub fn run_files(&mut self, ctx: &egui::Context, files: Vec<PathBuf>) {
        let label = if files.len() == 1 {
            files[0].display().to_string()
        } else {
            format!("{} files in {}", files.len(), files[0].parent().map(|p| p.display().to_string()).unwrap_or_default())
        };
        let l2 = label.clone();
        self.spawn(ctx, label, move || {
            let t = Instant::now();
            let res = (|| -> anyhow::Result<Vec<(String, Vec<u8>)>> {
                let mut set = files.clone();
                for p in &files {
                    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("yft")) {
                        let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
                        let stem = stem.trim_end_matches("_hi").to_string();
                        if let Some(dir) = p.parent() {
                            for n in [format!("{stem}.ytd"), format!("{stem}+hi.ytd")] {
                                let q = dir.join(n);
                                if q.exists() && !set.contains(&q) {
                                    set.push(q);
                                }
                            }
                        }
                    }
                }
                set.iter()
                    .map(|p| Ok((p.file_name().unwrap_or_default().to_string_lossy().into_owned(), std::fs::read(p)?)))
                    .collect()
            })();
            finish(l2, res, t)
        });
    }
}

fn finish(source: String, files: anyhow::Result<Vec<(String, Vec<u8>)>>, t: Instant) -> RunResult {
    match files {
        Ok(files) => {
            let reports = upfit_rage::validate::validate_package(&files);
            let cat = upfit_rage::validate::catalog::Catalog::get();
            let shaders = files
                .iter()
                .filter(|f| f.0.to_ascii_lowercase().ends_with(".yft"))
                .filter_map(|(n, b)| {
                    let y = upfit_rage::Yft::read(b).ok()?;
                    let d = y.drawable()?;
                    let infos = d
                        .shaders()
                        .iter()
                        .map(|s| ShaderInfo {
                            name: cat.shader(s.name_hash).map(|r| r.name.clone()).unwrap_or_else(|| format!("{:08x}", s.name_hash)),
                            textures: s.params.iter().filter_map(|p| p.texture_name().map(|t| t.to_ascii_lowercase())).collect(),
                        })
                        .collect();
                    Some((n.clone(), infos))
                })
                .collect();
            log::info!("checked {source} in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
            RunResult { source, reports, shaders, error: None }
        }
        Err(e) => RunResult { source, reports: vec![], shaders: vec![], error: Some(format!("{e:#}")) },
    }
}

fn sev_color(s: Severity) -> Color32 {
    match s {
        Severity::Error => RED(),
        Severity::Warn => ORANGE(),
        Severity::Info => TEXT_DIM(),
    }
}

/// How the source of a trial export begins.
const IN_MEMORY: &str = "trial export of ";

/// One-line status: "N errors, M warnings".
pub fn status_text(p: &Preflight) -> Option<(String, Color32)> {
    if let Some((l, _)) = &p.running {
        return Some((format!("Preflight running ({l})…"), TEXT_DIM()));
    }
    let r = p.result.as_ref()?;
    if let Some(e) = &r.error {
        return Some((format!("Preflight failed: {e}"), RED()));
    }
    let (e, w, _) = p.counts()?;
    let c = if e > 0 { RED() } else if w > 0 { ORANGE() } else { crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x8A)) };
    Some((format!("{e} error{}, {w} warning{}", if e == 1 { "" } else { "s" }, if w == 1 { "" } else { "s" }), c))
}

/// Draw the panel. Returns what to select when a finding was clicked, and whether the user asked
/// to (re)run on the project / pick files.
pub fn ui(p: &mut Preflight, ui: &mut egui::Ui, have_project: bool) -> (Option<Pick>, bool, bool) {
    let (mut pick, mut run_project, mut pick_files) = (None, false, false);
    ui.horizontal(|ui| {
        let r = ui.add_enabled(have_project && !p.is_running(), egui::Button::new("Check a trial export"));
        crate::ui_script::probe("preflight_run", r.rect);
        if r.on_hover_text("Exports the open car in memory and checks the result. No file is written.").clicked() {
            run_project = true;
        }
        if ui.add_enabled(!p.is_running(), egui::Button::new("Check model files…")).clicked() {
            pick_files = true;
        }
        ui.checkbox(&mut p.show_info, "Show notes");
        if p.is_running() {
            ui.add(egui::Spinner::new().size(crate::theme::pt(12.0)));
        }
    });
    ui.add_space(4.0);
    match status_text(p) {
        Some((s, c)) => {
            // the checks of the project stand above with numbers of their own: say what these are about
            let what = p.result.as_ref().filter(|r| r.error.is_none() && !p.is_running()).map(|r| if r.source.starts_with(IN_MEMORY) { "Trial export: " } else { "Model files: " });
            let s = format!("{}{s}", what.unwrap_or_default());
            crate::ui_script::shown("preflight result", &s);
            ui.label(RichText::new(s).size(crate::theme::pt(15.0)).strong().color(c));
        }
        None => {
            ui.label(RichText::new("No trial export checked yet. Press \"Check a trial export\", or check .yft and .ytd files you already have.").color(TEXT_FAINT()));
        }
    }
    let Some(r) = p.result.as_ref() else { return (pick, run_project, pick_files) };
    ui.label(RichText::new(format!("{} · {} file{}", crate::theme::sentence_start(&r.source), r.reports.len(), if r.reports.len() == 1 { "" } else { "s" })).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
    ui.add_space(6.0);
    let shader_info = |file: &str, i: usize| -> Option<ShaderInfo> { r.shaders.iter().find(|(n, _)| n == file).and_then(|(_, v)| v.get(i).cloned()) };
    // the caller's panel scrolls
    ui.push_id("preflight_rows", |ui| {
        for sev in [Severity::Error, Severity::Warn, Severity::Info] {
            if sev == Severity::Info && !p.show_info {
                continue;
            }
            let rows: Vec<(&str, &upfit_rage::validate::Finding)> = r.reports.iter().flat_map(|fr| fr.findings.iter().filter(move |f| f.severity == sev).map(move |f| (fr.file.as_str(), f))).collect();
            let title = match sev {
                Severity::Error => "Errors",
                Severity::Warn => "Warnings",
                Severity::Info => "Notes",
            };
            egui::CollapsingHeader::new(RichText::new(format!("{title} ({})", rows.len())).color(sev_color(sev)).strong())
                .id_salt(("preflight", title))
                .default_open(sev != Severity::Info)
                .show(ui, |ui| {
                    egui::Grid::new(("preflight-grid", title)).num_columns(3).striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
                        ui.label(RichText::new("Rule").color(TEXT_DIM()).size(crate::theme::pt(11.5)));
                        ui.label(RichText::new("File").color(TEXT_DIM()).size(crate::theme::pt(11.5)));
                        ui.label(RichText::new("Finding (click to select)").color(TEXT_DIM()).size(crate::theme::pt(11.5)));
                        ui.end_row();
                        for (file, f) in rows.iter().take(500) {
                            ui.label(RichText::new(f.rule).monospace().size(crate::theme::pt(11.5)).color(sev_color(sev)));
                            let short = file.rsplit(['/', '\\']).next().unwrap_or(file);
                            ui.label(RichText::new(short).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
                            let target = match &f.target {
                                Target::Bone(b) => Some(Pick::Bone(b.clone())),
                                Target::Texture(t) => Some(Pick::Texture(t.clone())),
                                Target::Shader(i) | Target::Geometry { shader: i, .. } => {
                                    shader_info(file, *i).map(|s| Pick::Material { shader: s.name, textures: s.textures })
                                }
                                Target::File => None,
                            };
                            let text = RichText::new(&f.message).size(crate::theme::pt(12.0)).color(if target.is_some() { TEXT() } else { TEXT_DIM() });
                            let resp = ui.add(egui::Label::new(text).wrap().sense(egui::Sense::click()));
                            if target.is_some() && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                pick = target;
                            }
                            ui.end_row();
                        }
                    });
                    if rows.len() > 500 {
                        ui.label(RichText::new(format!("… {} more", rows.len() - 500)).color(TEXT_FAINT()));
                    }
                });
        }
    });
    let _ = ACCENT();
    (pick, run_project, pick_files)
}
