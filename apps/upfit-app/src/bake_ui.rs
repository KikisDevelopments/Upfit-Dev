//! "Bake ambient occlusion" dialog on the parity core's `upfit-bake` (through
//! `parity_api`).
//!
//! Entry points: Modify panel group BAKE (also found by the tool filter: "bake", "ao",
//! "shadow"), the UV editor's Tools menu, Tools > Bake ambient occlusion….
//!
//! * Target: a texture (UV channel picked by what the part's shader uses it for, resolution,
//!   quality presets with the raw ray count shown small, max distance, padding, what casts
//!   shadow) or vertex colour (offered only when the core says the part has a safe channel;
//!   otherwise greyed with the reason).
//! * Runs on a worker thread: progress bar + Cancel, the UI never blocks.
//! * The result shows on the car (the baked texture replaces the part's colour map in the
//!   viewport) and behind the UVs in the UV editor, with Keep (one undo step) / Discard
//!   (nothing changes) and Save as PNG / DDS….
//! * Overlapping UVs are reported in plain words with "Open in the UV editor" for that part
//!   and an opt-in "bake anyway".

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, RichText, Vec2};

use crate::app::State;
use crate::parity_api::{self as api, AoOptions, BakeError, BakeOut, Occluders, TexResult};
use crate::theme::{ORANGE, TEXT, TEXT_DIM};

#[allow(non_snake_case)]

fn RED() -> Color32 {

    crate::theme::error_or(Color32::from_rgb(0xE5, 0x48, 0x4D))

}
#[allow(non_snake_case)]
fn GREEN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x8A))
}

/// Quality presets: (label, rays per texel / vertex).
pub const QUALITY: [(&str, u32); 4] = [("Draft", 16), ("Normal", 64), ("High", 256), ("Best", 1024)];
pub const RESOLUTIONS: [u32; 5] = [256, 512, 1024, 2048, 4096];

struct Job {
    rx: Receiver<Result<BakeOut, BakeError>>,
    progress: Arc<Mutex<(String, f32)>>,
    cancel: Arc<AtomicBool>,
    t0: std::time::Instant,
    frames: u32,
    max_frame: f64,
    last: std::time::Instant,
}

pub enum Outcome {
    Texture(TexResult),
    Vertex(api::VertResult),
}

pub struct BakeUi {
    pub open: bool,
    pub vertex: bool,
    pub channel: usize,
    pub resolution: u32,
    pub quality: usize,
    pub max_distance: f32,
    pub padding: u32,
    pub occluders: Occluders,
    pub allow_overlap: bool,
    /// parts the dialog bakes (taken from the selection when it opens / on "Use selection")
    pub nodes: Vec<usize>,
    job: Option<Job>,
    pub result: Option<Outcome>,
    pub error: Option<String>,
    pub overlaps: Vec<api::UvOverlap>,
    pub log: Vec<String>,
    /// the preview is on the GPU (viewport) for these draws
    preview_on: bool,
    uv_tex: Option<(egui::TextureHandle, u64)>,
    pub last_ui_max_ms: f64,
    pub done: u32,
}

impl Default for BakeUi {
    fn default() -> Self {
        BakeUi {
            open: false,
            vertex: false,
            channel: 0,
            resolution: 1024,
            quality: 1,
            max_distance: 0.5,
            padding: 4,
            occluders: Occluders::WholeCar,
            allow_overlap: false,
            nodes: vec![],
            job: None,
            result: None,
            error: None,
            overlaps: vec![],
            log: vec![],
            preview_on: false,
            uv_tex: None,
            last_ui_max_ms: 0.0,
            done: 0,
        }
    }
}

impl BakeUi {
    pub fn job_running(&self) -> bool {
        self.job.is_some()
    }
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

fn names(st: &State, nodes: &[usize]) -> Vec<String> {
    doc(st).map(|d| nodes.iter().filter_map(|&n| d.nodes.get(n).map(|x| x.name.clone())).collect()).unwrap_or_default()
}

pub fn open(st: &mut State) {
    st.bake.open = true;
    take_selection(st);
}

fn take_selection(st: &mut State) {
    let mut v: Vec<usize> = st.selection.nodes.iter().copied().collect();
    if v.is_empty() {
        v.extend(st.selected);
    }
    st.bake.nodes = v;
}

fn options(st: &State) -> AoOptions {
    let b = &st.bake;
    AoOptions { resolution: b.resolution, uv_channel: b.channel, samples: QUALITY[b.quality.min(3)].1, max_distance: b.max_distance, padding: b.padding, occluders: b.occluders, allow_overlap: b.allow_overlap, ..Default::default() }
}

/// The mesh node a part bakes through: itself, else its first slot / child with geometry
/// (a compound part's L0).
fn mesh_node(d: &upfit_scene::Scene, n: usize) -> usize {
    if d.nodes.get(n).is_some_and(|x| x.mesh.is_some()) {
        return n;
    }
    let mut stack: Vec<usize> = d.nodes.get(n).map(|x| x.children.clone()).unwrap_or_default();
    stack.reverse();
    while let Some(c) = stack.pop() {
        if d.nodes[c].mesh.is_some() {
            return c;
        }
        let mut k = d.nodes[c].children.clone();
        k.reverse();
        stack.extend(k);
    }
    n
}

/// Why vertex colour is not offered (None = every target has a safe channel); plus the labels.
fn vertex_reason(st: &State) -> Result<Vec<String>, String> {
    let Some(d) = doc(st) else { return Err("nothing open".into()) };
    if st.bake.nodes.is_empty() {
        return Err("select a part first".into());
    }
    let mut labels = vec![];
    for &n in &st.bake.nodes {
        let name = d.nodes.get(n).map(|x| x.name.clone()).unwrap_or_default();
        match api::vertex_channel(d, mesh_node(d, n)) {
            Ok(l) => labels.push(format!("{name}: {l}")),
            Err(e) => return Err(format!("{name}: {e}")),
        }
    }
    Ok(labels)
}

pub fn start(st: &mut State, ctx: &egui::Context) {
    if st.bake.job.is_some() {
        return;
    }
    discard_preview(st);
    st.bake.result = None;
    st.bake.error = None;
    st.bake.overlaps.clear();
    let Some(d) = doc(st) else { return };
    if st.bake.nodes.is_empty() {
        st.bake.error = Some("Select the parts to bake first (then press Use selection).".into());
        return;
    }
    let scene = d.clone_without_textures();
    let nodes = st.bake.nodes.clone();
    let opts = options(st);
    let vertex = st.bake.vertex;
    let (tx, rx) = mpsc::channel();
    let progress = Arc::new(Mutex::new(("starting".to_string(), 0.0f32)));
    let cancel = Arc::new(AtomicBool::new(false));
    let (p2, c2, ctx2) = (progress.clone(), cancel.clone(), ctx.clone());
    std::thread::Builder::new()
        .name("upfit-bake".into())
        .spawn(move || {
            let report = |s: &str, f: f32| {
                *p2.lock().unwrap() = (s.to_string(), f);
                ctx2.request_repaint();
            };
            let r = api::bake(&scene, &nodes, &opts, vertex, &report, &c2);
            let _ = tx.send(r);
            ctx2.request_repaint();
        })
        .expect("spawn bake thread");
    st.bake.log.push(format!("bake started: {} part(s), {} rays, {} px, channel {}", st.bake.nodes.len(), QUALITY[st.bake.quality.min(3)].1, st.bake.resolution, st.bake.channel + 1));
    st.bake.job = Some(Job { rx, progress, cancel, t0: std::time::Instant::now(), frames: 0, max_frame: 0.0, last: std::time::Instant::now() });
    st.status = "Baking ambient occlusion… (the app stays usable; Cancel stops it)".into();
}

pub fn cancel(st: &mut State) {
    if let Some(j) = &st.bake.job {
        j.cancel.store(true, Ordering::Relaxed);
    }
}

/// Every frame: poll the worker.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    let Some(job) = st.bake.job.as_mut() else { return };
    let now = std::time::Instant::now();
    job.frames += 1;
    job.max_frame = job.max_frame.max((now - job.last).as_secs_f64() * 1000.0);
    job.last = now;
    let r = match job.rx.try_recv() {
        Ok(r) => r,
        Err(mpsc::TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
            return;
        }
        Err(mpsc::TryRecvError::Disconnected) => Err(BakeError::Invalid("the bake stopped because of an error in Upfit. Please report it".into())),
    };
    let job = st.bake.job.take().unwrap();
    st.bake.last_ui_max_ms = job.max_frame;
    st.bake.done += 1;
    let secs = job.t0.elapsed().as_secs_f64();
    st.bake.log.push(format!("bake finished in {secs:.1} s; UI frames {} longest interval {:.1} ms", job.frames, job.max_frame));
    match r {
        Ok(BakeOut::Texture(t)) => {
            st.status = format!("AO baked: {}x{} px, {:.0} % of the texture covered, {:.1} s. Keep it or Discard.", t.width, t.height, t.covered * 100.0, secs);
            st.bake.overlaps = t.overlaps.clone();
            st.bake.result = Some(Outcome::Texture(t));
            show_preview(st);
        }
        Ok(BakeOut::Vertex(v)) => {
            st.status = format!("AO baked into vertex colours of {} part(s) ({:.1} s). Keep it or Discard.", v.per_node.len(), secs);
            st.bake.result = Some(Outcome::Vertex(v));
        }
        Err(BakeError::Cancelled) => {
            st.status = "Bake cancelled - nothing was changed".into();
            st.bake.error = Some("Cancelled. Nothing was changed.".into());
        }
        Err(BakeError::OverlappingUvs(o)) => {
            st.bake.overlaps = o;
            st.bake.error = Some("Some UVs overlap: those parts would bake several surfaces into the same pixels.".into());
            st.status = "Bake stopped: overlapping UVs (see the bake window)".into();
        }
        Err(e) => {
            st.bake.error = Some(plain(&e));
            st.status = crate::app::not_done("Bake", &plain(&e));
        }
    }
}

fn plain(e: &BakeError) -> String {
    match e {
        BakeError::NoTargets => "Nothing to bake: select parts that have geometry.".into(),
        BakeError::NoUv { name, channel, .. } => format!("{name} has no UV channel {} (pick another channel, or add one in the UV editor).", channel + 1),
        BakeError::SharedMesh { name, users, .. } => format!("{name} shares its shape with {} other part(s): use Make unique first (Modify > INSTANCES).", users - 1),
        BakeError::UnsafeChannel { name, reason, .. } => format!("{name}: no vertex colour channel is safe for ambient occlusion ({reason})."),
        e => e.to_string(),
    }
}

fn draws_of(st: &State, nodes: &[usize]) -> Vec<bool> {
    let Some(s) = st.scene.as_ref() else { return vec![] };
    let set: std::collections::BTreeSet<usize> = nodes.iter().flat_map(|&n| s.subtree(n)).collect();
    s.draws.iter().map(|d| set.contains(&d.node)).collect()
}

fn show_preview(st: &mut State) {
    let Some(Outcome::Texture(t)) = &st.bake.result else { return };
    let mask = draws_of(st, &st.bake.nodes);
    let (w, h, px) = (t.width, t.height, t.rgba.clone());
    st.renderer.set_preview_texture(&mask, Some((w, h, &px)));
    st.bake.preview_on = true;
    st.bake.uv_tex = None;
    st.draws_dirty = true;
    st.viewport_dirty = true;
}

fn discard_preview(st: &mut State) {
    if st.bake.preview_on {
        st.renderer.set_preview_texture(&[], None);
        st.bake.preview_on = false;
        st.draws_dirty = true;
        st.viewport_dirty = true;
    }
    st.bake.uv_tex = None;
}

pub fn keep(st: &mut State) -> bool {
    let nodes = st.bake.nodes.clone();
    let opts = options(st);
    let ok = match st.bake.result.take() {
        Some(Outcome::Texture(t)) => {
            let name = format!("AO {}", names(st, &nodes).join(", "));
            let e = match st.scene.as_ref().and_then(|s| s.doc.as_ref()) {
                Some(_) => api::keep_texture(st.project.as_mut(), &name, &t, &nodes, &opts),
                None => Err("nothing open".into()),
            };
            match e {
                Ok(e) => {
                    let ok = st.apply_edit(e, None);
                    if ok {
                        st.status = format!("Kept the AO bake \"{name}\" in the project (one undo step). Save as PNG / DDS to use it in a texture.");
                    }
                    ok
                }
                Err(e) => {
                    st.status = format!("Keep: {e}");
                    st.bake.result = Some(Outcome::Texture(t));
                    return false;
                }
            }
        }
        Some(Outcome::Vertex(v)) => {
            let ok = st.apply_edit(v.edit.clone(), None);
            if ok {
                st.status = format!("AO written into vertex colours of {} part(s) (one undo step). View > Vertex colour > R shows it.", v.per_node.len());
            }
            ok
        }
        None => false,
    };
    discard_preview(st);
    ok
}

pub fn discard(st: &mut State) {
    st.bake.result = None;
    discard_preview(st);
    st.status = "AO bake discarded - nothing was changed".into();
}

/// Save the texture result: `--bake-export-dir` (scripted runs) or a file picker.
pub fn save(st: &mut State, dds: bool) {
    let Some(Outcome::Texture(t)) = &st.bake.result else { return };
    let stem = format!("ao_{}", names(st, &st.bake.nodes).first().cloned().unwrap_or_else(|| "bake".into()));
    let ext = if dds { "dds" } else { "png" };
    let path = match &st.args.bake_export_dir {
        Some(d) => Some(d.join(format!("{stem}.{ext}"))),
        None => rfd::FileDialog::new().set_file_name(format!("{stem}.{ext}")).add_filter(if dds { "DDS image" } else { "PNG image" }, &[ext]).save_file(),
    };
    let Some(p) = path else { return };
    let bytes = if dds { Ok(api::encode_dds(t)) } else { api::encode_png(t) };
    st.status = match bytes.and_then(|b| std::fs::write(&p, &b).map(|_| b.len()).map_err(|e| e.to_string())) {
        Ok(n) => format!("Saved the AO bake as {} ({} KB)", p.display(), n / 1024),
        Err(e) => format!("Could not save {}: {e}", p.display()),
    };
    st.bake.log.push(st.status.clone());
}

/// UV editor background while a texture result is shown.
pub fn uv_backdrop(st: &mut State, ctx: &egui::Context) -> Option<egui::TextureId> {
    let Some(Outcome::Texture(t)) = &st.bake.result else { return None };
    if !st.uv.parts.iter().any(|p| st.bake.nodes.contains(p)) || st.uv.channel as usize != st.bake.channel {
        return None;
    }
    let key = api::hash_bytes(&t.rgba[..t.rgba.len().min(4096)]) ^ t.width as u64;
    if st.bake.uv_tex.as_ref().map(|x| x.1) != Some(key) {
        let img = egui::ColorImage::from_rgba_unmultiplied([t.width as usize, t.height as usize], &t.rgba);
        st.bake.uv_tex = Some((ctx.load_texture("bake_uv", img, egui::TextureOptions::LINEAR), key));
    }
    st.bake.uv_tex.as_ref().map(|x| x.0.id())
}

// ------------------------------------------------------------------------------- UI

/// Modify panel group BAKE.
pub fn modify_section(st: &mut State, ui: &mut egui::Ui) {
    ui.label(RichText::new("Shadow in corners and gaps (ambient occlusion) baked into a texture or the vertex colours of the selected parts.").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
    let b = ui.add(egui::Button::new(RichText::new("Bake ambient occlusion…").color(crate::theme::STRONG())).fill(crate::theme::soft(0.7)));
    crate::ui_script::probe("bake_open", b.rect);
    if b.clicked() {
        open(st);
    }
}

pub fn tools_menu_item(st: &mut State, ui: &mut egui::Ui, probe: &str) {
    let r = crate::menu::btn(ui, "", "Bake ambient occlusion…");
    crate::ui_script::probe_in(ui, probe, r.rect);
    if r.on_hover_text("Bake shadow in corners and gaps of the selected parts (texture or vertex colour)").clicked() {
        open(st);
        ui.close();
    }
}

fn small(t: impl Into<String>) -> RichText {
    RichText::new(t).size(crate::theme::pt(10.5)).color(TEXT_DIM())
}

pub fn window(st: &mut State, ctx: &egui::Context) {
    tick(st, ctx);
    if !st.bake.open {
        return;
    }
    let mut open = true;
    let mut act: Option<Box<dyn FnOnce(&mut State, &egui::Context)>> = None;
    let running = st.bake.job.is_some();
    let vreason = vertex_reason(st);
    let chans: Vec<(usize, String)> = doc(st)
        .and_then(|d| st.bake.nodes.first().and_then(|&n| upfit_mesh::uv::channels::node_channels(d, mesh_node(d, n)).ok()))
        .map(|v| v.iter().map(|c| (c.channel as usize, crate::uv_tools::channel_label(c))).collect())
        .unwrap_or_default();
    egui::Window::new(RichText::new("Bake ambient occlusion").size(crate::theme::pt(14.0)).strong().color(crate::theme::STRONG()))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(470.0)
        .default_pos([1180.0, 120.0])
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
            let nm = names(st, &st.bake.nodes);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(if nm.is_empty() { "No parts chosen.".to_string() } else { format!("Parts: {}", nm.join(", ")) }).size(crate::theme::pt(12.0)).color(TEXT()));
                let r = ui.small_button("Use selection");
                crate::ui_script::probe("bake_use_sel", r.rect);
                if r.clicked() {
                    act = Some(Box::new(|st, _| take_selection(st)));
                }
            });
            ui.separator();
            ui.add_enabled_ui(!running, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Bake into").size(crate::theme::pt(12.0)).strong());
                    let r = ui.radio(!st.bake.vertex, "a texture");
                    crate::ui_script::probe("bake_to_texture", r.rect);
                    if r.clicked() {
                        st.bake.vertex = false;
                    }
                    let vr = ui.add_enabled(vreason.is_ok(), egui::RadioButton::new(st.bake.vertex, "vertex colour"));
                    crate::ui_script::probe("bake_to_vertex", vr.rect);
                    let vr = match &vreason {
                        Ok(l) => vr.on_hover_text(format!("Writes AO into: {}", l.join("; "))),
                        Err(e) => vr.on_disabled_hover_text(format!("Not offered: {e}")),
                    };
                    if vr.clicked() {
                        st.bake.vertex = true;
                    }
                });
                if let Err(e) = &vreason {
                    ui.label(small(format!("Vertex colour is not offered: {e}")));
                    if st.bake.vertex {
                        st.bake.vertex = false;
                    }
                }
                if !st.bake.vertex {
                    egui::Grid::new("bake_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label("UV channel");
                        let cur = chans.iter().find(|c| c.0 == st.bake.channel).map(|c| c.1.clone()).unwrap_or_else(|| format!("Channel {}", st.bake.channel + 1));
                        let cb = egui::ComboBox::from_id_salt("bake_channel").selected_text(RichText::new(cur).size(crate::theme::pt(11.5))).width(300.0).show_ui(ui, |ui| {
                            for (c, l) in &chans {
                                let r = ui.selectable_label(*c == st.bake.channel, l);
                                crate::ui_script::probe(&format!("bake_channel_{c}"), r.rect);
                                if r.clicked() {
                                    st.bake.channel = *c;
                                }
                            }
                        });
                        crate::ui_script::probe("bake_channel", cb.response.rect);
                        ui.end_row();
                        ui.label("Size");
                        ui.horizontal(|ui| {
                            for r in RESOLUTIONS {
                                let b = ui.selectable_label(st.bake.resolution == r, format!("{r}"));
                                crate::ui_script::probe(&format!("bake_res_{r}"), b.rect);
                                if b.clicked() {
                                    st.bake.resolution = r;
                                }
                            }
                            ui.label(small("px"));
                        });
                        ui.end_row();
                        ui.label("Padding");
                        ui.add(egui::DragValue::new(&mut st.bake.padding).range(0..=64).suffix(" px")).on_hover_text("How far each UV island's edge colour is stretched outwards (stops dark seams on the car)");
                        ui.end_row();
                    });
                }
                egui::Grid::new("bake_grid2").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("Quality");
                    ui.horizontal(|ui| {
                        for (k, (l, n)) in QUALITY.iter().enumerate() {
                            let b = ui.selectable_label(st.bake.quality == k, *l);
                            crate::ui_script::probe(&format!("bake_q_{}", l.to_ascii_lowercase()), b.rect);
                            if b.on_hover_text(format!("{n} rays per point")).clicked() {
                                st.bake.quality = k;
                            }
                        }
                        ui.label(small(format!("{} rays", QUALITY[st.bake.quality.min(3)].1)));
                    });
                    ui.end_row();
                    ui.label("Shadow reach");
                    ui.add(egui::DragValue::new(&mut st.bake.max_distance).speed(0.01).range(0.01..=5.0).suffix(" m").max_decimals(2)).on_hover_text("Things farther away than this cast no shadow (open sky)");
                    ui.end_row();
                    ui.label("Shadow from");
                    ui.horizontal(|ui| {
                        for (o, l, p) in [(Occluders::Selection, "these parts", "bake_occ_sel"), (Occluders::WholeCar, "whole car", "bake_occ_car"), (Occluders::WholeCarWithoutGlass, "whole car without glass", "bake_occ_noglass")] {
                            let b = ui.selectable_label(st.bake.occluders == o, l);
                            crate::ui_script::probe(p, b.rect);
                            if b.clicked() {
                                st.bake.occluders = o;
                            }
                        }
                    });
                    ui.end_row();
                });
                if !st.bake.vertex {
                    let r = ui.checkbox(&mut st.bake.allow_overlap, RichText::new("Bake even where UVs overlap (overlapping pixels get the average)").size(crate::theme::pt(11.5)));
                    crate::ui_script::probe("bake_allow_overlap", r.rect);
                }
            });
            ui.separator();
            // ---- run / progress
            if let Some(j) = &st.bake.job {
                let (s, f) = j.progress.lock().unwrap().clone();
                ui.add(egui::ProgressBar::new(f).show_percentage().text(format!("{s}  {:.0} %", f * 100.0)));
                let r = ui.button("Cancel");
                crate::ui_script::probe("bake_cancel", r.rect);
                if r.clicked() {
                    act = Some(Box::new(|st, _| cancel(st)));
                }
            } else {
                let b = ui.add_enabled(!st.bake.nodes.is_empty(), egui::Button::new(RichText::new("Bake").strong().color(crate::theme::STRONG())).fill(crate::theme::soft(0.8)).min_size(Vec2::new(120.0, 26.0)));
                crate::ui_script::probe("bake_go", b.rect);
                if b.clicked() {
                    act = Some(Box::new(|st, ctx| start(st, ctx)));
                }
            }
            if let Some(e) = &st.bake.error {
                ui.add(egui::Label::new(RichText::new(e).size(crate::theme::pt(12.0)).color(if st.bake.overlaps.is_empty() { ORANGE() } else { RED() })).wrap());
            }
            // ---- overlaps in plain words
            if !st.bake.overlaps.is_empty() {
                for (k, o) in st.bake.overlaps.clone().into_iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        let with = if o.with.is_empty() { String::new() } else { format!(" (also with {})", o.with.join(", ")) };
                        ui.label(RichText::new(format!("{}: {} pixels are covered by more than one face{with}.", o.name, o.texels)).size(crate::theme::pt(11.5)).color(TEXT()));
                        let r = ui.small_button("Open in the UV editor");
                        crate::ui_script::probe(&format!("bake_overlap_uv_{k}"), r.rect);
                        if r.on_hover_text("Show this part's UVs (Overlays > overlap shows where)").clicked() {
                            let (n, c) = (o.node, st.bake.channel as u8);
                            act = Some(Box::new(move |st, _| {
                                crate::uv_editor::open_for(st, Some(n), Some(c));
                                st.uv.ov.overlap = true;
                            }));
                        }
                    });
                }
            }
            // ---- result
            match &st.bake.result {
                Some(Outcome::Texture(t)) => {
                    ui.label(RichText::new(format!("Result: {}x{} px · {:.0} % covered · {:.1} s · {} rays. Shown on the car and in the UV editor.", t.width, t.height, t.covered * 100.0, t.ms / 1000.0, t.rays)).size(crate::theme::pt(11.5)).color(GREEN()));
                    if st.bake.channel != 0 {
                        ui.label(small("The car preview lays the image out by the part's first UV channel; the UV editor shows it on the baked channel."));
                    }
                    for n in &t.notes {
                        ui.label(small(n.clone()));
                    }
                }
                Some(Outcome::Vertex(v)) => {
                    for (_, name, vals) in &v.per_node {
                        let (mn, mx) = (vals.iter().min().copied().unwrap_or(0), vals.iter().max().copied().unwrap_or(0));
                        let mean = vals.iter().map(|x| *x as f64).sum::<f64>() / vals.len().max(1) as f64;
                        ui.label(RichText::new(format!("{name}: {} vertices, darkest {mn}, lightest {mx}, average {mean:.0} (0 = fully shaded, 255 = open)", vals.len())).size(crate::theme::pt(11.5)).color(TEXT()));
                    }
                    for n in &v.notes {
                        ui.label(small(n.clone()));
                    }
                    ui.label(small(format!("Baked in {:.1} s. Vertex colours change only when you press Keep (one undo step).", v.ms / 1000.0)));
                }
                None => {}
            }
            if st.bake.result.is_some() {
                ui.horizontal(|ui| {
                    let b = ui.add(egui::Button::new(RichText::new("Keep").strong().color(crate::theme::STRONG())).fill(GREEN().gamma_multiply(0.6)).min_size(Vec2::new(90.0, 24.0)));
                    crate::ui_script::probe("bake_keep", b.rect);
                    if b.on_hover_text("Keep the result in the project (one undo step)").clicked() {
                        act = Some(Box::new(|st, _| {
                            keep(st);
                        }));
                    }
                    let b = ui.add(egui::Button::new("Discard").min_size(Vec2::new(90.0, 24.0)));
                    crate::ui_script::probe("bake_discard", b.rect);
                    if b.on_hover_text("Throw the result away (nothing changes)").clicked() {
                        act = Some(Box::new(|st, _| discard(st)));
                    }
                    if matches!(st.bake.result, Some(Outcome::Texture(_))) {
                        let b = ui.button("Save as PNG…");
                        crate::ui_script::probe("bake_save_png", b.rect);
                        if b.clicked() {
                            act = Some(Box::new(|st, _| save(st, false)));
                        }
                        let b = ui.button("Save as DDS…");
                        crate::ui_script::probe("bake_save_dds", b.rect);
                        if b.clicked() {
                            act = Some(Box::new(|st, _| save(st, true)));
                        }
                    }
                });
            }
        });
    if !open {
        st.bake.open = false;
        if st.bake.result.is_some() && st.bake.job.is_none() {
            discard(st);
        }
    }
    if let Some(a) = act {
        a(st, ctx);
    }
}

/// `bakedump` line.
pub fn dump(st: &State) -> String {
    let state = match (&st.bake.job, &st.bake.result) {
        (Some(j), _) => {
            let (s, f) = j.progress.lock().unwrap().clone();
            format!("running {s} {:.0} %", f * 100.0)
        }
        (None, Some(Outcome::Texture(t))) => {
            let mean = t.rgba.chunks_exact(4).map(|p| p[0] as f64).sum::<f64>() / (t.rgba.len() / 4).max(1) as f64;
            format!("texture result {}x{} covered {:.1} % mean {mean:.1}", t.width, t.height, t.covered * 100.0)
        }
        (None, Some(Outcome::Vertex(v))) => format!("vertex result {} part(s)", v.per_node.len()),
        _ => "idle".into(),
    };
    format!(
        "bakedump: undo {} ({}) | {state} | parts {:?} | vertex {} channel {} res {} rays {} occluders {:?} | overlaps {} | error {:?} | kept {} | preview {} | ui max frame {:.1} ms | doc hash {}",
        st.history.undo_depth(),
        st.history.undo_label().unwrap_or_default(),
        names(st, &st.bake.nodes),
        st.bake.vertex,
        st.bake.channel + 1,
        st.bake.resolution,
        QUALITY[st.bake.quality.min(3)].1,
        st.bake.occluders,
        st.bake.overlaps.len(),
        st.bake.error,
        doc(st).map(api::kept_bakes).unwrap_or(0),
        st.bake.preview_on,
        st.bake.last_ui_max_ms,
        crate::ui_script::doc_hash(st)
    )
}
