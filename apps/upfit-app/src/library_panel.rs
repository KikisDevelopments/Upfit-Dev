//! Asset Library tab: browse / search / filter the library folder, asset details
//! with the credits form, Insert + drag-to-viewport, "Save selection as part…", "Save as base…",
//! "New project from base…", zip import/export, offscreen thumbnails and the Export tab's
//! credits view. Everything library-side goes through the core crate `upfit-library`;
//! this file only holds UI state and app glue.
//!
//! * **Layout**: bottom dock tab next to Preflight (an engine-style content browser under the
//!   viewport; the right dock's tab bar is full at 1920x1080). Left: sections with counts +
//!   recent; middle: search/filter bar and the thumbnail grid (or list); right: details pane
//!   with an Info / Credits switch.
//! * **Insert** = `Library::insert_asset` on the open project (one journaled `Op::Batch`), then
//!   the document is refreshed from `project.scene()` and an empty marker step is pushed on the
//!   app's undo stack so Ctrl+Z / Ctrl+Y undo / redo the insert as ONE step
//!   ([`undo_hook`] / [`redo_hook`] replay the project's own undo).
//! * **roof** is a virtual attach point (vanilla has no `roof` bone): the part is attached to
//!   `chassis` with an offset that puts its bottom centre on the roof surface (downward ray
//!   through the body's centre).
//! * **Thumbnails**: the asset scene is rendered with a second [`ViewportRenderer`] (same
//!   shaders as the viewport) at 512x512, 3/4 front view framed to the L0 bounds, read back and
//!   handed to `Library::set_thumbnail` as PNG bytes; the grid loads `thumb.png` lazily as egui
//!   textures (a few per frame).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui::{self, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, Vec2};
use glam::{Mat4, Vec3};
use upfit_library::{self as ul, AssetDraft, AssetEntry, AssetId, AssetMeta, Attach, Credits, CreditsHeader, InsertOptions, Library, LibrarySettings, LicenseTerm, Query, Section, UsedAsset};
use upfit_scene::edit::SceneEdit;

use crate::app::State;
use crate::camera::Camera;
use crate::renderer::{DrawState, FrameParams, ViewportRenderer};
use crate::scene::LodFilter;
use crate::theme::{ACCENT, BG_INPUT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};

#[allow(non_snake_case)]

fn GREEN() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x6A))

}
#[allow(non_snake_case)]
fn RED() -> Color32 {
    crate::theme::error_or(Color32::from_rgb(0xE5, 0x4B, 0x4B))
}
#[allow(non_snake_case)]
fn VIOLET() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xB0, 0x8C, 0xFF))
}
/// Thumbnail edge in pixels (rendered square).
pub const THUMB_PX: u32 = 512;
/// Grid card thumbnail edge in points.
const CARD: f32 = 118.0;

// ------------------------------------------------------------------------------ state

/// Section filter of the browser (left column).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SectionFilter {
    #[default]
    All,
    Only(Section),
    Recent,
}

/// Search / filter state (turned into a core [`Query`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub text: String,
    pub section: SectionFilter,
    /// Exact category (empty = any).
    pub category: String,
    /// Comma / semicolon separated; every tag must match.
    pub tags: String,
    pub author: String,
    /// Only vehicle parts that fit the open project's base.
    pub fits_current: bool,
}

impl Filter {
    /// Core query for this filter (`current_base` = asset id of the project's base).
    pub fn query(&self, current_base: Option<&str>) -> Query {
        let opt = |s: &str| (!s.trim().is_empty()).then(|| s.trim().to_string());
        Query {
            text: self.text.trim().to_string(),
            section: match self.section {
                SectionFilter::Only(s) => Some(s),
                _ if self.fits_current => Some(Section::Vehicle),
                _ => None,
            },
            category: opt(&self.category),
            tags: parse_list(&self.tags),
            fits_base: if self.fits_current { current_base.map(str::to_string) } else { None },
            author: opt(&self.author),
        }
    }
    pub fn is_default(&self) -> bool {
        *self == Filter::default()
    }
}

/// Split `a, b; c` into trimmed non-empty items.
pub fn parse_list(s: &str) -> Vec<String> {
    s.split([',', ';']).map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
}

/// Keep / order entries for the Recent view (most recent first); other views unchanged.
pub fn apply_recent(entries: Vec<AssetEntry>, recent: &[AssetId], recent_only: bool) -> Vec<AssetEntry> {
    if !recent_only {
        return entries;
    }
    let mut out: Vec<AssetEntry> = recent.iter().filter_map(|id| entries.iter().find(|e| &e.meta.id == id).cloned()).collect();
    out.dedup_by(|a, b| a.meta.id == b.meta.id);
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Info,
    Credits,
}

/// What the last insert did (shown in the details pane + status line).
#[derive(Clone, Debug, Default)]
pub struct InsertReport {
    pub name: String,
    pub attached_to: Option<String>,
    pub virtual_point: Option<String>,
    pub siren_map: Vec<(String, String)>,
    pub warnings: Vec<String>,
    pub label: String,
    /// what became of the part's add-on data
    pub addons: Vec<upfit_addons::PartMerge>,
}

/// An insert on the app's undo stack (empty marker step + the project's journal depth).
#[derive(Clone, Debug)]
struct InsertMark {
    project: PathBuf,
    label: String,
    /// App undo depth right after the marker was pushed.
    app_depth: usize,
    /// Project undo depth before the insert.
    project_depth: usize,
    /// App redo depth right after the marker was undone.
    redo_depth: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    SavePart,
    SaveBase,
    NewProject,
}

/// Save part / save base / new project dialog.
#[derive(Clone, Debug)]
pub struct Dialog {
    pub kind: DialogKind,
    pub name: String,
    pub section: Section,
    pub category: String,
    pub tags: String,
    pub fits: String,
    pub bone: String,
    pub bone_suggested: String,
    pub description: String,
    pub credits: Credits,
    /// Document node indices (save part).
    pub nodes: Vec<usize>,
    /// Base to copy (new project).
    pub base: Option<AssetId>,
    pub out: String,
    pub error: Option<String>,
    /// Add-on data that belongs to the part, and which of it is stored.
    pub addons: upfit_addons::PartData,
    pub store: BTreeSet<String>,
}

struct Thumb {
    tex: Option<egui::TextureHandle>,
    stamp: Option<SystemTime>,
}

#[derive(Default)]
pub struct LibraryUi {
    /// Library folder override (`--library`): settings are not persisted then.
    pub dir_override: Option<PathBuf>,
    settings: Option<LibrarySettings>,
    pub lib: Option<Library>,
    /// Asset name + files of its zip that were not taken.
    pub skipped: Option<(String, Vec<String>)>,
    pub error: Option<String>,
    /// Folder shown when it holds no library yet.
    pub missing: Option<PathBuf>,
    pub entries: Vec<AssetEntry>,
    pub all: Vec<AssetEntry>,
    pub filter: Filter,
    searched: Option<(Filter, Option<String>)>,
    pub list_view: bool,
    pub selected: Option<AssetId>,
    pub page: Page,
    edit: Option<AssetMeta>,
    thumbs: HashMap<String, Thumb>,
    thumb_r: Option<ViewportRenderer>,
    pub bone_override: String,
    pub merge_materials: Option<bool>,
    pub last_insert: Option<InsertReport>,
    pub dialog: Option<Dialog>,
    marks: Vec<InsertMark>,
    redo_marks: Vec<InsertMark>,
    pub updates: Vec<ul::UpdateInfo>,
    updates_for: Option<u64>,
    pub log: Vec<String>,
    scroll_to_selected: bool,
    /// Add-on data each asset carries, (add-on id, name).
    pub carries: BTreeMap<String, Vec<(String, String)>>,
    /// Add-ons whose data stays out of the next inserts.
    pub leave_out: BTreeSet<String>,
    /// Frame the last insert (context metres) on the next viewport frame.
    frame_pending: Option<f32>,
    /// Last insert refused by the core (`Error::Refused`, e.g. siren limit): asset, bone, message.
    pub refused: Option<(AssetId, Option<String>, String)>,
    /// The next insert may exceed the siren limit ("Insert anyway").
    allow_over_once: bool,
    /// Presets section of the tab.
    pub presets: crate::presets_ui::PresetsUi,
}

impl LibraryUi {
    fn settings(&mut self) -> &mut LibrarySettings {
        self.settings.get_or_insert_with(upfit_export::game::load_library_settings)
    }
    fn persist(&mut self) {
        if self.dir_override.is_none() {
            if let Some(s) = &self.settings {
                let _ = upfit_export::game::save_library_settings(s);
            }
        }
    }
    fn merge(&mut self) -> bool {
        if self.merge_materials.is_none() {
            let m = self.settings().merge_materials;
            self.merge_materials = Some(m);
        }
        self.merge_materials.unwrap_or(true)
    }
    fn invalidate(&mut self) {
        self.searched = None;
    }
    fn entry(&self, id: &AssetId) -> Option<&AssetEntry> {
        self.all.iter().find(|e| &e.meta.id == id)
    }
}

fn log(st: &mut State, s: impl Into<String>) {
    st.library.log.push(s.into());
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// The project's base (`upfit.library.base`).
pub fn current_base(st: &State) -> Option<UsedAsset> {
    doc(st).and_then(|d| d.prop(ul::PROP_BASE)).and_then(|j| serde_json::from_str(j).ok())
}

// ------------------------------------------------------------------------------ library open

/// Open the configured library (never creates one in the default location by itself).
pub fn ensure_open(st: &mut State) {
    let lu = &mut st.library;
    if lu.lib.is_some() || lu.error.is_some() || lu.missing.is_some() {
        return;
    }
    let dir = match &lu.dir_override {
        Some(d) => d.clone(),
        None => lu.settings().library_dir.clone(),
    };
    if dir.join("library.json").is_file() {
        match Library::open(&dir) {
            Ok(l) => lu.lib = Some(l),
            Err(e) => lu.error = Some(format!("{}: {e}", dir.display())),
        }
    } else if lu.dir_override.is_some() {
        // automation / explicit folder: create it (scripts point this under target/)
        match Library::open_or_create(&dir) {
            Ok(l) => lu.lib = Some(l),
            Err(e) => lu.error = Some(format!("{}: {e}", dir.display())),
        }
    } else {
        lu.missing = Some(dir);
    }
    lu.invalidate();
}

fn set_folder(st: &mut State, dir: PathBuf, create: bool) {
    let lu = &mut st.library;
    lu.lib = None;
    lu.error = None;
    lu.missing = None;
    lu.thumbs.clear();
    lu.selected = None;
    lu.edit = None;
    let r = if create { Library::open_or_create(&dir) } else { Library::open(&dir) };
    match r {
        Ok(l) => {
            lu.lib = Some(l);
            if lu.dir_override.is_some() {
                lu.dir_override = Some(dir.clone());
            } else {
                lu.settings().library_dir = dir.clone();
                lu.persist();
            }
        }
        Err(e) => lu.error = Some(format!("{}: {e}", dir.display())),
    }
    lu.invalidate();
}

/// Re-run the search when the filter (or the base) changed.
fn refresh(st: &mut State, force: bool) {
    let base = current_base(st).map(|b| b.asset_id.0);
    let lu = &mut st.library;
    let Some(lib) = lu.lib.clone() else { return };
    let key = (lu.filter.clone(), base.clone());
    if !force && lu.searched.as_ref() == Some(&key) {
        return;
    }
    lu.all = lib.list();
    if force || lu.searched.is_none() {
        lu.carries = lu.all.iter().filter(|e| e.dir.join(ul::ADDON_DATA_FILE).is_file()).filter_map(|e| Some((e.meta.id.0.clone(), lib.addon_data(&e.meta.id).ok()?.into_iter().map(|(id, f)| (id, f.name)).collect()))).collect();
    }
    let found = lib.search(&lu.filter.query(base.as_deref()));
    let recent = lu.settings().recent.clone();
    lu.entries = apply_recent(found, &recent, lu.filter.section == SectionFilter::Recent);
    lu.searched = Some(key);
    if lu.selected.as_ref().is_some_and(|s| !lu.all.iter().any(|e| &e.meta.id == s)) {
        lu.selected = None;
        lu.edit = None;
    }
}

fn check_updates(st: &mut State) {
    let on = st.library.settings().check_updates;
    if !on {
        st.library.updates.clear();
        return;
    }
    let rev = st.history.revision;
    if st.library.updates_for == Some(rev) {
        return;
    }
    st.library.updates_for = Some(rev);
    let (Some(lib), Some(p)) = (st.library.lib.as_ref(), st.project.as_ref()) else {
        st.library.updates.clear();
        return;
    };
    st.library.updates = lib.check_updates(p);
}

// ------------------------------------------------------------------------------ widgets

fn section_title(ui: &mut egui::Ui, t: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(t).font(FontId::new(10.5, crate::theme::bold())).color(TEXT_FAINT()));
    ui.add_space(2.0);
}

fn card<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(BG_RAISED())
        .stroke(Stroke::new(1.0, BORDER()))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            f(ui)
        })
        .inner
}

/// Small rounded chip (as in the Lighting/Meta tabs); one widget, so wrapped rows wrap it.
fn chip(ui: &mut egui::Ui, t: &str, c: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(t.to_string(), FontId::new(10.0, crate::theme::bold()), c);
    let (r, resp) = ui.allocate_exact_size(g.size() + Vec2::new(10.0, 3.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(3), c.gamma_multiply(0.16));
    ui.painter().galley(r.min + Vec2::new(5.0, 1.5), g, c);
    resp
}

fn section_color(s: Section) -> Color32 {
    match s {
        Section::Base => ACCENT(),
        Section::Vehicle => VIOLET(),
        Section::Universal => GREEN(),
    }
}

fn section_short(s: Section) -> &'static str {
    match s {
        Section::Base => "BASE",
        Section::Vehicle => "VEHICLE",
        Section::Universal => "UNIVERSAL",
    }
}

/// Credit problems of an asset: (missing credit info, permission required but not obtained).
pub fn credit_flags(c: &Credits) -> (bool, bool) {
    (c.author.trim().is_empty() || c.credit_line.trim().is_empty(), c.permission_missing())
}

fn credit_chips(ui: &mut egui::Ui, c: &Credits) {
    let (missing, perm) = credit_flags(c);
    if missing {
        chip(ui, "MISSING CREDIT", ORANGE()).on_hover_text("No author or no credit line: the package CREDITS.txt will flag this asset");
    }
    if perm {
        chip(ui, "PERMISSION NOT OBTAINED", RED()).on_hover_text("Licence says permission required, no 'permission obtained' date recorded");
    }
    if c.has(LicenseTerm::NoFivem) {
        chip(ui, "NO FIVEM", TEXT_DIM());
    }
    if c.has(LicenseTerm::NoReupload) {
        chip(ui, "NO RE-UPLOAD", TEXT_DIM());
    }
}

fn label_dim(ui: &mut egui::Ui, t: &str) -> egui::Response {
    ui.label(RichText::new(t).color(TEXT_DIM()))
}

/// Credits form; returns true when something changed. Rows (not a Grid) so the terms wrap
/// inside the pane width. From 500 pt of width the form splits into two columns (who / where on
/// the left, terms / permission on the right) so every field fits the default bottom-dock height
/// (fix of rsapp_34b, where the last rows ran off the pane).
pub fn credits_form(ui: &mut egui::Ui, _id: &str, c: &mut Credits) -> bool {
    if ui.available_width() >= 500.0 {
        let mut ch = false;
        ui.columns(2, |cols| {
            ch |= credits_fields(&mut cols[0], c, CreditsPart::Who);
            ch |= credits_fields(&mut cols[0], c, CreditsPart::Donation);
            ch |= credits_fields(&mut cols[1], c, CreditsPart::Terms);
        });
        // full width: the date + "how / from whom" pair is unreadable in half a pane
        ch |= credits_fields(ui, c, CreditsPart::Permission);
        ch
    } else {
        let a = credits_fields(ui, c, CreditsPart::Who);
        let b = credits_fields(ui, c, CreditsPart::Terms);
        let d = credits_fields(ui, c, CreditsPart::Donation);
        a | b | d | credits_fields(ui, c, CreditsPart::Permission)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CreditsPart {
    /// author, credit line, source URL, terms text
    Who,
    /// licence term toggles
    Terms,
    /// donation link (when that term is on)
    Donation,
    /// permission date + note
    Permission,
}

fn credits_fields(ui: &mut egui::Ui, c: &mut Credits, part: CreditsPart) -> bool {
    const LBL: f32 = 86.0;
    let mut ch = false;
    let w = (ui.available_width() - LBL - 14.0).max(120.0);
    let row = |ui: &mut egui::Ui, label: &str, tip: &str, f: &mut dyn FnMut(&mut egui::Ui)| {
        ui.horizontal_top(|ui| {
            let r = ui.allocate_ui_with_layout(Vec2::new(LBL, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(LBL);
                ui.label(RichText::new(label).color(TEXT_DIM()))
            });
            if !tip.is_empty() {
                r.inner.on_hover_text(tip);
            }
            f(ui);
        });
    };
    if part == CreditsPart::Who {
        row(ui, "Author", "", &mut |ui| ch |= ui.add_sized([w, 20.0], egui::TextEdit::singleline(&mut c.author).hint_text("who made it")).changed());
        row(ui, "Credit line", "Copied verbatim into CREDITS.txt / README.md / the forum block", &mut |ui| {
            ch |= ui.add_sized([w, 36.0], egui::TextEdit::multiline(&mut c.credit_line).desired_rows(2).hint_text("exactly as the author wants it")).changed()
        });
        row(ui, "Source URL", "", &mut |ui| ch |= ui.add_sized([w, 20.0], egui::TextEdit::singleline(&mut c.source_url).hint_text("https://…")).changed());
        row(ui, "Terms text", "", &mut |ui| ch |= ui.add_sized([w, 20.0], egui::TextEdit::singleline(&mut c.terms_text).hint_text("licence wording, verbatim")).changed());
        return ch;
    }
    if part == CreditsPart::Donation {
        if c.has(LicenseTerm::Donation) {
            row(ui, "Donation link", "", &mut |ui| ch |= ui.add_sized([w, 20.0], egui::TextEdit::singleline(&mut c.donation_url).hint_text("https://…")).changed());
        }
        return ch;
    }
    if part == CreditsPart::Permission {
        row(ui, "Permission", "Date the author's permission was obtained + how / from whom", &mut |ui| {
            let a = (w * 0.42).max(90.0);
            ch |= ui.add_sized([a, 20.0], egui::TextEdit::singleline(&mut c.permission_obtained).hint_text("obtained YYYY-MM-DD")).changed();
            ch |= ui.add_sized([(w - a - 4.0).max(60.0), 20.0], egui::TextEdit::singleline(&mut c.permission_note).hint_text("how / from whom")).changed();
        });
        return ch;
    }
    row(ui, "Terms", "Licence / permission terms (several allowed)", &mut |ui| {
        ui.allocate_ui_with_layout(Vec2::new(w, 20.0), egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
            ui.set_max_width(w);
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            for t in LicenseTerm::ALL {
                let mut on = c.has(t);
                if ui.add(egui::Button::selectable(on, RichText::new(t.label()).size(11.0))).clicked() {
                    on = !on;
                    if on {
                        c.terms.push(t);
                        c.terms.sort();
                    } else {
                        c.terms.retain(|x| *x != t);
                    }
                    ch = true;
                }
            }
        });
    });
    ch
}

// ------------------------------------------------------------------------------ thumbnails

fn file_stamp(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// egui texture of an entry's thumb.png (loaded lazily, `budget` loads per frame).
fn thumb_tex(lu: &mut LibraryUi, ctx: &egui::Context, e: &AssetEntry, budget: &mut u32) -> Option<egui::TextureId> {
    let path = e.thumbnail.as_ref()?;
    let stamp = file_stamp(path);
    let key = e.meta.id.0.clone();
    if let Some(t) = lu.thumbs.get(&key) {
        if t.stamp == stamp {
            return t.tex.as_ref().map(|t| t.id());
        }
    }
    if *budget == 0 {
        ctx.request_repaint();
        return None;
    }
    *budget -= 1;
    let tex = std::fs::read(path).ok().and_then(|b| image::load_from_memory(&b).ok()).map(|img| {
        let rgba = img.to_rgba8();
        let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
        ctx.load_texture(format!("lib-thumb-{key}"), ci, egui::TextureOptions::LINEAR)
    });
    let id = tex.as_ref().map(|t| t.id());
    lu.thumbs.insert(key, Thumb { tex, stamp });
    id
}

/// Render `doc` offscreen (512 px, 3/4 front view, framed to the L0 bounds, dark background)
/// and return PNG bytes.
pub fn render_png(st: &mut State, doc: upfit_scene::Scene, path: &Path) -> anyhow::Result<Vec<u8>> {
    let mut timings = vec![];
    let mut sc = crate::scene::from_scene(path, doc, st.renderer.bc_supported, &mut timings, &|_, _| {})?;
    let rs = st.rs.clone();
    let r = st.library.thumb_r.get_or_insert_with(|| ViewportRenderer::new(&rs));
    let gs = r.uploader().upload(&mut sc);
    r.set_scene(Some(gs));
    // L0 (or untagged) render meshes only; collision and lower LODs hidden
    let lod = LodFilter::L(0);
    let n = sc.nodes.len();
    let mut vis = vec![true; n];
    let mut stack: Vec<(usize, bool)> = sc.roots.iter().map(|r| (*r, true)).collect();
    while let Some((i, pv)) = stack.pop() {
        let v = pv && lod.shows(sc.nodes[i].eff_lod);
        vis[i] = v;
        for c in &sc.nodes[i].children {
            stack.push((*c, v));
        }
    }
    let states: Vec<DrawState> = sc.draws.iter().map(|d| DrawState { visible: vis[d.node], selected: 0, ghost: false, dim: false, mark: false, tint: None }).collect();
    r.update_draws(&sc, &states);
    r.ensure_size(&rs, [THUMB_PX, THUMB_PX]);
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for d in sc.draws.iter().filter(|d| vis[d.node]) {
        mn = mn.min(d.min);
        mx = mx.max(d.max);
    }
    if mn.x > mx.x {
        (mn, mx) = (sc.min, sc.max);
    }
    let radius = ((mx - mn).length() * 0.5).max(1e-4);
    let mut cam = Camera { yaw: 145f32.to_radians(), pitch: 18f32.to_radians(), radius, ..Camera::default() };
    cam.frame(mn, mx, 1.0);
    // the bounding sphere leaves a wide margin around a car: tighten (corners stay inside)
    cam.dist *= 0.8;
    let fp = FrameParams {
        view: cam.view(),
        proj: cam.proj(1.0),
        eye: cam.eye(),
        radius,
        grid_spacing: 1.0,
        ground_y: mn.y,
        grid_center: [0.0, 0.0],
        grid_extent: 1.0,
        show_grid: false,
        glow: false,
        vertex_colors: false,
        textures: true,
        vcol_mode: 0,
        brush: None,
        wire: false,
        grid_plane: None,
        ref_images: vec![],
        detail: true,
    };
    r.render(&fp);
    let img = r.read_output().ok_or_else(|| anyhow::anyhow!("thumbnail readback failed"))?;
    r.set_scene(None);
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok(png)
}

/// Render and store an asset's thumbnail ("Refresh thumbnail", and after every save).
pub fn refresh_thumbnail(st: &mut State, id: &AssetId) -> Result<PathBuf, String> {
    let lib = st.library.lib.clone().ok_or("no library open")?;
    let t = std::time::Instant::now();
    let scene = lib.load_scene(id).map_err(|e| e.to_string())?;
    let dir = lib.get(id).map(|e| e.dir).unwrap_or_else(|_| lib.root().to_path_buf());
    let png = render_png(st, scene, &dir).map_err(|e| format!("{e:#}"))?;
    let p = lib.set_thumbnail(id, &png).map_err(|e| e.to_string())?;
    st.library.thumbs.remove(&id.0);
    st.library.invalidate();
    log(st, format!("thumbnail {} ({} KB, {:.0} ms)", id, png.len() / 1024, t.elapsed().as_secs_f64() * 1000.0));
    Ok(p)
}

// ------------------------------------------------------------------------------ attach logic

/// Bones a part may attach to that move independently (doors, bonnet, boot, bumpers, wings,
/// misc_*, extra_*): dropping onto them attaches there.
pub fn is_part_bone(name: &str) -> bool {
    const B: [&str; 12] = ["bonnet", "boot", "bumper_f", "bumper_r", "door_dside_f", "door_dside_r", "door_pside_f", "door_pside_r", "wing_lf", "wing_rf", "spoiler", "windscreen"];
    let n = name.trim().to_ascii_lowercase();
    B.contains(&n.as_str()) || n.starts_with("misc_") || n.starts_with("extra_")
}

/// Drop-target resolution: `chain` = names from the node under the cursor up to the root.
/// The asset's stored bone wins unless it is empty / `chassis` (generic), in which case a
/// moving part under the cursor (door, bonnet, bumper, misc_*, extra_*) is used. `force_hit`
/// (Alt held) always takes the part under the cursor.
pub fn resolve_drop(chain: &[&str], stored: &str, force_hit: bool) -> String {
    let stored = stored.trim();
    let generic = stored.is_empty() || stored.eq_ignore_ascii_case("chassis");
    if generic || force_hit {
        if let Some(b) = chain.iter().find(|n| is_part_bone(n)) {
            return b.to_string();
        }
    }
    if stored.is_empty() {
        "chassis".into()
    } else {
        stored.to_string()
    }
}

/// Default attach bone of a category (parts saved from a scene without a car).
pub fn category_bone(category: &str) -> &'static str {
    match category.trim().to_ascii_lowercase().as_str() {
        "lightbar" | "antenna" | "light" => "roof",
        "pushbar" => "bumper_f",
        "plate" => "bumper_r",
        _ => "chassis",
    }
}

/// "Attach bone = nearest standard bone" for Save selection as part.
/// * a moving part among the selection's ancestors (nearest first) wins;
/// * with a car (`bounds` of the body, Y up): selection centre in the top 18% of the height and
///   within the middle 70% of the width -> `roof` (virtual point);
/// * else the nearest part bone within 0.6 m, else `chassis`;
/// * no car in the scene -> [`category_bone`].
pub fn suggest_bone(category: &str, ancestors: &[&str], centre: Option<Vec3>, bounds: Option<(Vec3, Vec3)>, bones: &[(&str, Vec3)]) -> String {
    if let Some(a) = ancestors.iter().find(|n| is_part_bone(n)) {
        return a.to_string();
    }
    let (Some(c), Some((mn, mx))) = (centre, bounds) else { return category_bone(category).into() };
    let h = (mx.y - mn.y).max(1e-4);
    let w = (mx.x - mn.x).max(1e-4);
    let mid = (mn.x + mx.x) * 0.5;
    if (c.y - mn.y) / h >= 0.82 && (c.x - mid).abs() / w <= 0.35 {
        return "roof".into();
    }
    bones
        .iter()
        .filter(|(n, _)| is_part_bone(n))
        .map(|(n, p)| (n, p.distance(c)))
        .filter(|(_, d)| *d <= 0.6)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(n, _)| n.to_string())
        .unwrap_or_else(|| "chassis".into())
}

/// Offset (bone-local) that puts the part's bottom centre (`part_min/max`, part space, Y up)
/// on `surface` (document space) under a bone with world transform `bone_world`.
pub fn place_on(bone_world: Mat4, surface: Vec3, part_min: Vec3, part_max: Vec3) -> Vec3 {
    let local = bone_world.inverse().transform_point3(surface);
    let bottom = Vec3::new((part_min.x + part_max.x) * 0.5, part_min.y, (part_min.z + part_max.z) * 0.5);
    local - bottom
}

fn doc_bounds(d: &upfit_scene::Scene, filter: impl Fn(usize) -> bool) -> Option<(Vec3, Vec3)> {
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for (i, n) in d.nodes.iter().enumerate() {
        let Some(m) = n.mesh.and_then(|m| d.meshes.get(m)) else { continue };
        if !filter(i) {
            continue;
        }
        let w = d.world_transform(i);
        for p in &m.positions {
            let q = w.transform_point3(Vec3::from(*p));
            mn = mn.min(q);
            mx = mx.max(q);
        }
    }
    (mn.x <= mx.x).then_some((mn, mx))
}

fn lod0_or_untagged(d: &upfit_scene::Scene, i: usize) -> bool {
    let mut k = Some(i);
    while let Some(j) = k {
        if let Some(l) = d.nodes[j].lod {
            return matches!(l.level, upfit_scene::LodLevel::L(0));
        }
        let lname = d.nodes[j].name.to_ascii_lowercase();
        if lname.contains("[col]") || lname.ends_with("_l1") || lname.ends_with("_l2") || lname.ends_with("_l3") || lname.ends_with(" l1") || lname.ends_with(" l2") {
            return false;
        }
        k = d.nodes[j].parent;
    }
    true
}

/// Roof surface point (document space): downward ray through the centre of the visible body.
fn roof_point(st: &State) -> Option<Vec3> {
    let s = st.scene.as_ref()?;
    let d = s.doc.as_ref()?;
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for dr in s.draws.iter().filter(|dr| st.vis.get(dr.node).copied().unwrap_or(false)) {
        if s.nodes[dr.node].name.to_ascii_lowercase().contains("wheel") {
            continue;
        }
        mn = mn.min(dr.min);
        mx = mx.max(dr.max);
    }
    if mn.x > mx.x {
        return None;
    }
    let c = (mn + mx) * 0.5;
    let o = Vec3::new(c.x, mx.y + (mx.y - mn.y) + 1.0, c.z);
    let (_, t) = s.pick(o, Vec3::NEG_Y, &st.vis)?;
    let p = o + Vec3::NEG_Y * t;
    Some(if d.space == upfit_scene::Space::ZModeler { Vec3::new(-p.x, p.y, p.z) } else { p })
}

// ------------------------------------------------------------------------------ actions

/// Rebuild the render scene from the open project's scene (after an insert / its undo).
pub fn rebuild_from_project(st: &mut State) -> Result<(), String> {
    let Some(p) = st.project.as_ref() else { return Err("no project open".into()) };
    let doc = p.scene().clone();
    let path = st.scene.as_ref().map(|s| s.path.clone()).unwrap_or_else(|| p.root().to_path_buf());
    let mut timings = vec![];
    let mut sc = crate::scene::from_scene(&path, doc, st.renderer.bc_supported, &mut timings, &|_, _| {}).map_err(|e| format!("{e:#}"))?;
    sc.source = "project";
    let gs = st.renderer.uploader().upload(&mut sc);
    let old = std::mem::take(&mut st.thumbs);
    st.renderer.free_thumbnails(&st.rs, &old);
    st.renderer.set_scene(Some(gs));
    st.thumbs = st.renderer.register_thumbnails(&st.rs);
    let n = sc.nodes.len();
    st.hidden = vec![false; n];
    st.selected = None;
    st.selection = Default::default();
    st.hidden_faces = Default::default();
    st.layout_sig = sc.doc.as_ref().map(crate::selection_ui::layout_signature).unwrap_or(0);
    let expanded: Vec<usize> = st.expanded.iter().copied().filter(|&i| i < n).collect();
    st.expanded = expanded.into_iter().collect();
    st.scene = Some(sc);
    st.recompute_masks();
    crate::vertex_paint::on_scene_loaded(st);
    st.after_doc_change();
    Ok(())
}

/// Insert button, double click, drop on a view: a model that is not a saved project gets the
/// question first, and the insert goes on with the same part and attach point after the save.
pub fn insert_or_ask(st: &mut State, id: &AssetId, bone: Option<String>) {
    let allow_over = std::mem::take(&mut st.library.allow_over_once);
    if doc(st).is_none() {
        st.status = "Insert: open a model first".into();
    } else if crate::saved_project::ready(st) {
        insert_now(st, id, bone, allow_over);
    } else {
        let name = st.library.entry(id).map(|e| e.meta.name.clone()).unwrap_or_default();
        st.import.ask_error = None;
        st.import.ask_save = Some(crate::saved_project::Pending::Insert { id: id.clone(), name, bone, allow_over });
    }
}

pub fn insert_now(st: &mut State, id: &AssetId, bone: Option<String>, allow_over: bool) {
    st.library.allow_over_once = allow_over;
    if let Err(x) = insert(st, id, bone) {
        st.status = format!("Insert: {x}");
        log(st, format!("insert refused: {x}"));
    }
}

/// Insert an asset into the open project (the Insert button, drag-and-drop, `--library-insert`).
pub fn insert(st: &mut State, id: &AssetId, bone: Option<String>) -> Result<InsertReport, String> {
    let lib = st.library.lib.clone().ok_or("no library open")?;
    let entry = lib.get(id).map_err(|e| e.to_string())?;
    if st.project.is_none() {
        return Err("inserting needs a saved project: File ▸ Save project as… first".into());
    }
    if st.project_diverged {
        return Err("the project on disk is behind the open model: save the project first".into());
    }
    let stored = entry.meta.attach.as_ref().map(|a| a.bone.clone()).unwrap_or_default();
    let bone = bone.filter(|b| !b.trim().is_empty()).unwrap_or(if stored.is_empty() { "chassis".to_string() } else { stored });
    let merge = st.library.merge();
    let allow = std::mem::take(&mut st.library.allow_over_once);
    let mut opts = InsertOptions { merge_materials: merge, allow_over_limit: allow, ..Default::default() };
    let bone_arg = Some(bone.clone());
    let mut virtual_point = None;
    let has_node = doc(st).is_some_and(|d| upfit_scene::edit_rig::find_by_name(d, &bone).is_some());
    if bone.eq_ignore_ascii_case("roof") && !has_node {
        // virtual attach point: chassis + offset onto the roof surface
        let d = doc(st).ok_or("no document")?;
        let chassis = upfit_scene::edit_rig::find_by_name(d, "chassis");
        let bw = chassis.map(|c| d.world_transform(c)).unwrap_or(Mat4::IDENTITY);
        let part = lib.load_scene(id).map_err(|e| e.to_string())?;
        match (roof_point(st), doc_bounds(&part, |i| lod0_or_untagged(&part, i))) {
            (Some(p), Some((mn, mx))) => {
                let off = place_on(bw, p, mn, mx);
                opts.offset = Some(off.to_array());
                virtual_point = Some(format!("roof ({:.2}, {:.2}, {:.2}) m", p.x, p.y, p.z));
            }
            _ => virtual_point = Some("roof (no surface found: stored offset)".into()),
        }
        opts.attach_bone = Some(if chassis.is_some() { "chassis".into() } else { String::new() });
    } else {
        opts.attach_bone = Some(bone.clone());
    }
    let project_depth = st.project.as_ref().map(|p| p.undo_depth()).unwrap_or(0);
    // a part that carries add-on data brings it along, in the same undo step
    let carries = lib.addon_data(id).is_ok_and(|a| !a.is_empty()) && crate::addons_ui::ensure_manager(st);
    let res = {
        let p = st.project.as_mut().unwrap();
        match st.addons.mgr.as_ref().filter(|_| carries) {
            Some(m) => {
                let out: Vec<String> = st.library.leave_out.iter().cloned().collect();
                m.insert_part(&lib, p, id, &opts, &out).map_err(|e| match e {
                    upfit_addons::AddonError::Project(m) => m,
                    e => e.to_string(),
                })
            }
            None => lib.insert_asset(p, id, &opts).map(|r| (r, vec![])).map_err(|e| e.to_string()),
        }
    };
    let (res, addons) = match res {
        Ok(r) => r,
        // `Error::Refused` as text: the only kind the user can answer with "insert anyway"
        Err(e) => match e.strip_prefix("refused: ") {
            Some(m) => {
                st.library.refused = Some((id.clone(), bone_arg, m.to_string()));
                return Err(format!("refused, nothing changed: {m}"));
            }
            None => return Err(e),
        },
    };
    st.library.refused = None;
    rebuild_from_project(st)?;
    // one app undo step: an empty marker; undo_hook replays the project's undo
    let label = if res.label.is_empty() { format!("Insert {}", entry.meta.name) } else { res.label.clone() };
    if let Some(d) = st.scene.as_mut().and_then(|s| s.doc.as_mut()) {
        let _ = st.history.apply(d, SceneEdit::Batch { label: label.clone(), edits: vec![] });
    }
    let root = st.project.as_ref().map(|p| p.root().to_path_buf()).unwrap_or_default();
    st.library.marks.push(InsertMark { project: root, label: label.clone(), app_depth: st.history.undo_depth(), project_depth, redo_depth: 0 });
    st.library.redo_marks.clear();
    // select what was inserted
    let roots: Vec<usize> = st.project.as_ref().map(|p| res.roots.iter().filter_map(|r| p.node_index(*r)).collect()).unwrap_or_default();
    if !roots.is_empty() {
        st.selection.nodes = roots.clone();
        st.select(roots.last().copied(), true);
        st.selection_changed();
    }
    st.library.settings().touch_recent(id);
    st.library.persist();
    st.library.invalidate();
    st.library.updates_for = None;
    let rep = InsertReport {
        name: entry.meta.name.clone(),
        attached_to: res.attached_to.clone(),
        virtual_point,
        siren_map: res.siren_map.clone(),
        warnings: res.warnings.clone(),
        label,
        addons,
    };
    st.status = format!("Inserted {} on {}{}", rep.name, rep.virtual_point.as_deref().map(|_| "roof").or(rep.attached_to.as_deref()).unwrap_or("scene root"), siren_summary(&rep.siren_map).map(|s| format!(" · {s}")).unwrap_or_default());
    st.library.last_insert = Some(rep.clone());
    Ok(rep)
}

/// Frame the inserted part with `context` metres of surroundings (tiny parts on a car).
pub fn frame_insert(st: &mut State, context: f32) {
    let Some(s) = st.scene.as_ref() else { return };
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for &n in &st.selection.nodes {
        if let Some((a, b)) = s.subtree_bounds(n, &st.vis) {
            mn = mn.min(a);
            mx = mx.max(b);
        }
    }
    if mn.x > mx.x {
        return;
    }
    let c = (mn + mx) * 0.5;
    // context 0 = automatic: ~5x the part, at least 30 cm (a 6 cm beacon still shows its roof)
    let ctx = if context > 0.0 { context } else { ((mx - mn).length() * 2.5).max(0.3) };
    let half = ((mx - mn) * 0.5).max(Vec3::splat(ctx));
    let aspect = if st.viewport_rect.is_positive() { st.viewport_rect.width() / st.viewport_rect.height() } else { 1.6 };
    st.cam.frame(c - half, c + half, aspect);
    st.viewport_dirty = true;
}

/// `siren1–3 → siren5–7` style summary of a siren renumbering.
pub fn siren_summary(map: &[(String, String)]) -> Option<String> {
    if map.is_empty() {
        return None;
    }
    let num = |s: &str| s.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().ok();
    let pairs: Vec<(u32, u32)> = map.iter().filter_map(|(a, b)| Some((num(a)?, num(b)?))).collect();
    let contiguous = |v: Vec<u32>| v.windows(2).all(|w| w[1] == w[0] + 1);
    if pairs.len() == map.len() && pairs.len() > 1 && contiguous(pairs.iter().map(|p| p.0).collect()) && contiguous(pairs.iter().map(|p| p.1).collect()) {
        let (a0, b0) = pairs[0];
        let (a1, b1) = pairs[pairs.len() - 1];
        return Some(format!("siren{a0}–{a1} → siren{b0}–{b1}"));
    }
    Some(map.iter().map(|(a, b)| format!("{a} → {b}")).collect::<Vec<_>>().join(", "))
}

/// Put a core-performed project edit (an insert, a preset apply) on the app's undo stack as ONE
/// step: an empty labelled marker; [`undo_hook`] replays `Project::undo` back to
/// `project_depth` (the project's undo depth before the edit), [`redo_hook`] re-applies it.
pub fn push_project_mark(st: &mut State, label: &str, project_depth: usize) {
    if let Some(d) = st.scene.as_mut().and_then(|s| s.doc.as_mut()) {
        let _ = st.history.apply(d, SceneEdit::Batch { label: label.to_string(), edits: vec![] });
    }
    let root = st.project.as_ref().map(|p| p.root().to_path_buf()).unwrap_or_default();
    st.library.marks.push(InsertMark { project: root, label: label.to_string(), app_depth: st.history.undo_depth(), project_depth, redo_depth: 0 });
    st.library.redo_marks.clear();
}

/// Ctrl+Z on an insert marker: undo the insert in the project (one step for the user).
pub fn undo_hook(st: &mut State) -> bool {
    let Some(m) = st.library.marks.last().cloned() else { return false };
    let root = st.project.as_ref().map(|p| p.root().to_path_buf());
    if root.as_ref() != Some(&m.project) {
        st.library.marks.clear();
        st.library.redo_marks.clear();
        return false;
    }
    let is_marker = matches!(st.history.last(), Some(SceneEdit::Batch { label, edits }) if edits.is_empty() && *label == m.label);
    if st.history.undo_depth() != m.app_depth || !is_marker {
        if st.history.undo_depth() < m.app_depth {
            st.library.marks.pop();
        }
        return false;
    }
    let Some(d) = st.scene.as_mut().and_then(|s| s.doc.as_mut()) else { return false };
    let _ = st.history.undo(d);
    let p = st.project.as_mut().unwrap();
    while p.undo_depth() > m.project_depth {
        match p.undo() {
            Ok(true) => {}
            Ok(false) => break,
            Err(e) => {
                st.status = format!("Undo insert failed: {e}");
                break;
            }
        }
    }
    let _ = rebuild_from_project(st);
    let mut m = st.library.marks.pop().unwrap();
    m.redo_depth = st.history.redo_depth();
    st.status = format!("Undo: {}", m.label);
    if st.library.last_insert.as_ref().is_some_and(|r| r.label == m.label) {
        st.library.last_insert = None;
    }
    st.library.redo_marks.push(m);
    true
}

/// Ctrl+Y on an undone insert marker: redo the insert in the project.
pub fn redo_hook(st: &mut State) -> bool {
    let Some(m) = st.library.redo_marks.last().cloned() else { return false };
    if st.history.redo_depth() != m.redo_depth || st.history.redo_label().as_deref() != Some(m.label.as_str()) {
        if st.history.redo_depth() < m.redo_depth {
            st.library.redo_marks.clear();
        }
        return false;
    }
    let Some(d) = st.scene.as_mut().and_then(|s| s.doc.as_mut()) else { return false };
    let _ = st.history.redo(d);
    if let Some(p) = st.project.as_mut() {
        if let Err(e) = p.redo() {
            st.status = format!("Redo insert failed: {e}");
        }
    }
    let _ = rebuild_from_project(st);
    let mut m = st.library.redo_marks.pop().unwrap();
    m.app_depth = st.history.undo_depth();
    st.status = format!("Redo: {}", m.label);
    st.library.marks.push(m);
    true
}

fn now_date() -> String {
    upfit_project::time::now_rfc3339().chars().take(10).collect()
}

/// Node indices to save as a part: the object selection, else the primary selected node.
pub fn selection_nodes(st: &State) -> Vec<usize> {
    let mut v: Vec<usize> = st.selection.nodes.clone();
    if v.is_empty() {
        v.extend(st.selected);
    }
    v.sort_unstable();
    v.dedup();
    v
}

fn has_addon_data(st: &State) -> bool {
    doc(st).is_some_and(|d| d.props.iter().any(|(k, _)| k.starts_with(upfit_sdk::DATA_PROP_PREFIX)))
}

/// Pre-filled Save part / Save base dialog for the current document.
pub fn open_dialog(st: &mut State, kind: DialogKind) {
    let nodes = selection_nodes(st);
    let mut dl = Dialog {
        kind,
        name: String::new(),
        section: if kind == DialogKind::SaveBase { Section::Base } else { Section::Universal },
        category: if kind == DialogKind::SavePart { "lightbar".into() } else { String::new() },
        tags: String::new(),
        fits: current_base(st).map(|b| b.asset_id.0).unwrap_or_default(),
        bone: String::new(),
        bone_suggested: String::new(),
        description: String::new(),
        credits: Credits::default(),
        nodes: nodes.clone(),
        base: None,
        out: String::new(),
        error: None,
        addons: Default::default(),
        store: Default::default(),
    };
    if kind == DialogKind::SavePart && !nodes.is_empty() && has_addon_data(st) && crate::addons_ui::ensure_manager(st) {
        if let (Some(m), Some(d)) = (st.addons.mgr.as_ref(), doc(st)) {
            dl.addons = m.part_data(d, &nodes, &d.nodes[nodes[0]].name);
            dl.store = dl.addons.fragments.keys().cloned().collect();
        }
    }
    if let Some(d) = doc(st) {
        match kind {
            DialogKind::SavePart => {
                dl.name = nodes.last().map(|&n| d.nodes[n].name.clone()).unwrap_or_default();
                dl.bone_suggested = suggest_for(d, &nodes, &dl.category);
                dl.bone = dl.bone_suggested.clone();
            }
            DialogKind::SaveBase => {
                dl.name = st.scene.as_ref().map(|s| s.file_name.trim_end_matches(".z3d").trim_end_matches(".upfit").to_string()).unwrap_or_default();
                dl.credits.author = d.prop(upfit_meta::template::PROP_AUTHOR).unwrap_or("").to_string();
            }
            DialogKind::NewProject => {}
        }
    }
    st.library.dialog = Some(dl);
}

/// [`suggest_bone`] for document nodes.
pub fn suggest_for(d: &upfit_scene::Scene, nodes: &[usize], category: &str) -> String {
    let Some(&first) = nodes.first() else { return category_bone(category).into() };
    let mut anc: Vec<&str> = vec![];
    let mut k = d.nodes[first].parent;
    while let Some(j) = k {
        anc.push(d.nodes[j].name.as_str());
        k = d.nodes[j].parent;
    }
    let has_car = upfit_scene::edit_rig::find_by_name(d, "chassis").is_some();
    let sel: std::collections::HashSet<usize> = nodes.iter().flat_map(|&n| subtree(d, n)).collect();
    let centre = doc_bounds(d, |i| sel.contains(&i)).map(|(a, b)| (a + b) * 0.5);
    let body = if has_car { doc_bounds(d, |i| !sel.contains(&i) && lod0_or_untagged(d, i) && !d.nodes[i].name.to_ascii_lowercase().contains("wheel")) } else { None };
    let bones: Vec<(&str, Vec3)> = d.nodes.iter().enumerate().filter(|(_, n)| is_part_bone(&n.name)).map(|(i, n)| (n.name.as_str(), d.world_transform(i).w_axis.truncate())).collect();
    suggest_bone(category, &anc, centre, body, &bones)
}

fn subtree(d: &upfit_scene::Scene, n: usize) -> Vec<usize> {
    let mut out = vec![];
    let mut st = vec![n];
    while let Some(i) = st.pop() {
        out.push(i);
        st.extend(d.nodes[i].children.iter().copied());
    }
    out
}

fn draft_of(dl: &Dialog, st: &State) -> AssetDraft {
    let src = st.scene.as_ref().map(|s| s.file_name.clone()).unwrap_or_default();
    AssetDraft {
        name: dl.name.trim().to_string(),
        section: dl.section,
        category: dl.category.trim().to_string(),
        tags: parse_list(&dl.tags),
        fits_base: (dl.section == Section::Vehicle && !dl.fits.trim().is_empty()).then(|| dl.fits.trim().to_string()),
        attach: (dl.kind == DialogKind::SavePart).then(|| Attach { bone: dl.bone.trim().to_string(), ..Default::default() }),
        description: dl.description.clone(),
        credits: dl.credits.clone(),
        provenance: ul::Provenance { source_file: src, added_by: dl.credits.author.clone(), ..Default::default() },
        replace: None,
    }
}

/// Run a dialog (Save button / CLI). Returns the saved / created thing for the status line.
pub fn run_dialog(st: &mut State, ctx: &egui::Context, dl: &Dialog) -> Result<String, String> {
    let lib = st.library.lib.clone().ok_or("no library open")?;
    match dl.kind {
        DialogKind::SavePart | DialogKind::SaveBase => {
            if dl.name.trim().is_empty() {
                return Err("give the asset a name".into());
            }
            let d = doc(st).ok_or("open a .z3d or a project first")?;
            let draft = draft_of(dl, st);
            let meta = if dl.kind == DialogKind::SaveBase {
                lib.save_base(d, draft)
            } else {
                if dl.nodes.is_empty() {
                    return Err("select the part's node(s) first (Scene tree or viewport)".into());
                }
                let keep: ul::AddonFragments = dl.addons.fragments.iter().filter(|(id, _)| dl.store.contains(*id)).map(|(a, b)| (a.clone(), b.clone())).collect();
                if keep.is_empty() { lib.save_part(d, &dl.nodes, draft) } else { lib.save_part_with(d, &dl.nodes, draft, &keep) }
            }
            .map_err(|e| e.to_string())?;
            let thumb = refresh_thumbnail(st, &meta.id).err().map(|e| format!(" (thumbnail failed: {e})")).unwrap_or_default();
            st.library.selected = Some(meta.id.clone());
            st.library.scroll_to_selected = true;
            st.library.invalidate();
            let msg = format!("Saved {} \"{}\" ({}, {} tris){thumb}", if dl.kind == DialogKind::SaveBase { "base" } else { "part" }, meta.name, meta.id, meta.stats.triangles);
            Ok(msg)
        }
        DialogKind::NewProject => {
            let base = dl.base.clone().ok_or("pick a base")?;
            let out = PathBuf::from(dl.out.trim());
            if dl.out.trim().is_empty() {
                return Err("choose the new project folder".into());
            }
            let out = if out.extension().is_some_and(|e| e == "upfit") { out } else { out.with_extension("upfit") };
            let p = lib.new_project_from_base(&base, &out).map_err(|e| e.to_string())?;
            drop(p);
            st.library.settings().touch_recent(&base);
            st.library.persist();
            let msg = format!("New project {} from base {}", out.display(), base);
            st.open_new(ctx, out);
            Ok(msg)
        }
    }
}

// ------------------------------------------------------------------------------ panel

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    ensure_open(st);
    refresh(st, false);
    check_updates(st);
    header_ui(st, ui);
    if st.library.lib.is_none() {
        return;
    }
    let avail = ui.available_rect_before_wrap();
    let side_w = 150.0;
    // the Credits page gets a wider pane so its form runs in two columns
    let credits = if st.library.presets.mode { st.library.presets.credits_page && st.library.presets.selected.is_some() } else { st.library.page == Page::Credits && st.library.selected.is_some() };
    let detail_w = if credits { (avail.width() * 0.52).clamp(300.0, 640.0) } else { (avail.width() * 0.36).clamp(300.0, 380.0) };
    // separators + item spacing between the three columns (~2 x 17 pt)
    let grid_w = (avail.width() - side_w - detail_w - 40.0).max(150.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(side_w, avail.height()), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(side_w);
            sidebar_ui(st, ui);
        });
        ui.separator();
        ui.allocate_ui_with_layout(Vec2::new(grid_w, avail.height()), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(grid_w);
            if st.library.presets.mode {
                crate::presets_ui::browser(st, ui);
            } else {
                browser_ui(st, ui);
            }
        });
        ui.separator();
        // the details pane takes exactly what is left (never wider than the dock)
        let rest = ui.available_width().max(120.0);
        ui.allocate_ui_with_layout(Vec2::new(rest, avail.height()), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(rest);
            if st.library.presets.mode {
                crate::presets_ui::details(st, ui);
            } else {
                details_ui(st, ui);
            }
        });
    });
    dialog_ui(st, ui.ctx());
    skipped_window(st, ui.ctx());
}

/// Import an asset; files of the zip that are no part of an asset are listed.
fn import_zip(st: &mut State, zip: &Path) {
    let Some(lib) = st.library.lib.as_ref() else { return };
    match lib.import_zip_with(zip, false) {
        Ok((m, skipped)) => {
            st.status = format!("Imported {} ({}){}", m.name, m.id, if skipped.is_empty() { String::new() } else { format!(", {} file(s) of the zip left out", skipped.len()) });
            st.library.skipped = (!skipped.is_empty()).then(|| (m.name.clone(), skipped));
            st.library.selected = Some(m.id);
            st.library.invalidate();
        }
        Err(e) => st.status = format!("Import failed: {e}"),
    }
}

fn skipped_window(st: &mut State, ctx: &egui::Context) {
    let Some((name, files)) = st.library.skipped.clone() else { return };
    let mut close = false;
    egui::Modal::new(egui::Id::unique("lib_zip_skipped")).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
        ui.set_width(520.0);
        ui.add(egui::Label::new(RichText::new(format!("{name} is imported, but not every file of the zip")).size(15.0).strong().color(crate::theme::STRONG())).wrap());
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new("An asset holds a model, its textures, a picture and its data. Upfit does not take anything else from a zip, and these files were not unpacked.").size(12.0).color(TEXT())).wrap());
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
            for (k, f) in files.iter().enumerate() {
                let r = ui.add(egui::Label::new(RichText::new(f).size(11.5).color(TEXT_DIM())).wrap());
                crate::ui_script::probe_in(ui, &format!("lib_skipped_{k}"), r.rect);
            }
        });
        ui.add_space(8.0);
        let b = ui.add(egui::Button::new("OK").min_size(Vec2::new(90.0, 26.0)));
        crate::ui_script::probe_in(ui, "lib_skipped_ok", b.rect);
        close = b.clicked();
    });
    if close || ctx.input_mut(|i| crate::keys::take(i, "cancel")) {
        st.library.skipped = None;
    }
}

fn header_ui(st: &mut State, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("LIBRARY").font(FontId::new(10.5, crate::theme::bold())).color(TEXT_FAINT()));
        let root = st.library.lib.as_ref().map(|l| l.root().display().to_string()).or_else(|| st.library.missing.as_ref().map(|m| m.display().to_string())).unwrap_or_default();
        let w = (ui.available_width() - 850.0).clamp(60.0, 420.0);
        ui.add_sized([w, 16.0], egui::Label::new(RichText::new(&root).monospace().size(11.0).color(TEXT_DIM())).truncate()).on_hover_text(&root);
        if ui.small_button("Folder…").on_hover_text("Library folder (local or NAS / UNC path)").clicked() {
            if let Some(p) = rfd::FileDialog::new().set_title("Upfit library folder").pick_folder() {
                set_folder(st, p, false);
            }
        }
        if st.library.lib.is_some() {
            if ui.small_button("⟳").on_hover_text("Rescan the library folder").clicked() {
                st.library.thumbs.clear();
                refresh(st, true);
            }
            let r = ui.small_button("Import .zip…");
            crate::ui_script::probe("lib_import_zip", r.rect);
            if r.clicked() {
                // scripted runs name the file (`--library-zip`), the Windows picker cannot be driven
                if let Some(z) = st.args.library_zip.clone().or_else(|| rfd::FileDialog::new().add_filter("Upfit asset", &["zip"]).pick_file()) {
                    import_zip(st, &z);
                }
            }
            crate::presets_ui::header_buttons(st, ui);
            ui.separator();
            let has_doc = doc(st).is_some();
            let has_sel = !selection_nodes(st).is_empty();
            let r = ui.add_enabled(has_doc && has_sel, egui::Button::new("Save selection as part…").small());
            crate::ui_script::probe("lib_save_part", r.rect);
            if r.on_hover_text("The selected node(s) with their meshes, materials and textures").on_disabled_hover_text("Select the part's node(s) in the Scene tree or viewport").clicked() {
                open_dialog(st, DialogKind::SavePart);
            }
            if ui.add_enabled(has_doc, egui::Button::new("Save as base…").small()).on_hover_text("The whole car as a clean, read-only base model").clicked() {
                open_dialog(st, DialogKind::SaveBase);
            }
            let mut upd = st.library.settings().check_updates;
            if ui.checkbox(&mut upd, RichText::new("Update notices").size(11.5)).on_hover_text("Opt-in: flag parts in this project whose library copy is newer").changed() {
                st.library.settings().check_updates = upd;
                st.library.persist();
                st.library.updates_for = None;
            }
        }
    });
    if let Some(m) = st.library.missing.clone() {
        card(ui, |ui| {
            ui.label(RichText::new(format!("No library at {}", m.display())).color(TEXT()));
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Create library here").color(crate::theme::STRONG())).clicked() {
                    set_folder(st, m.clone(), true);
                }
                if ui.button("Choose another folder…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        set_folder(st, p, true);
                    }
                }
            });
        });
    }
    if let Some(e) = st.library.error.clone() {
        ui.label(RichText::new(e).color(RED()));
    }
    if !st.library.updates.is_empty() {
        ui.horizontal_wrapped(|ui| {
            chip(ui, "UPDATES", ACCENT());
            let names: Vec<String> = st.library.updates.iter().map(|u| format!("{} v{} → v{}", u.name, u.project_version, u.library_version)).collect();
            ui.label(RichText::new(format!("newer in library: {}", names.join(", "))).size(11.0).color(TEXT_DIM()));
        });
    }
}

fn sidebar_ui(st: &mut State, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical().id_salt("lib_sidebar").auto_shrink([false, false]).show(ui, |ui| {
        sidebar_assets(st, ui);
        crate::presets_ui::sidebar(st, ui);
    });
}

fn sidebar_assets(st: &mut State, ui: &mut egui::Ui) {
    let all = st.library.all.clone();
    let count = |s: Section| all.iter().filter(|e| e.meta.section == s).count();
    let recent_n = st.library.settings().recent.len();
    let rows: [(SectionFilter, String, usize); 5] = [
        (SectionFilter::All, "All assets".into(), all.len()),
        (SectionFilter::Only(Section::Base), Section::Base.label().into(), count(Section::Base)),
        (SectionFilter::Only(Section::Vehicle), "Vehicle parts".into(), count(Section::Vehicle)),
        (SectionFilter::Only(Section::Universal), "Universal parts".into(), count(Section::Universal)),
        (SectionFilter::Recent, "Recent".into(), recent_n),
    ];
    ui.add_space(4.0);
    for (f, label, n) in rows {
        let on = st.library.filter.section == f && !st.library.presets.mode;
        let b = egui::Button::selectable(on, RichText::new(label).size(12.0)).right_text(RichText::new(n.to_string()).size(11.0).color(if on { crate::theme::STRONG() } else { TEXT_FAINT() })).min_size(Vec2::new(ui.available_width(), 22.0));
        let r = ui.add(b);
        if r.clicked() {
            st.library.filter.section = f;
            st.library.presets.mode = false;
        }
    }
    // categories present (universal / vehicle parts)
    let mut cats: Vec<String> = all.iter().filter(|e| e.meta.section != Section::Base && !e.meta.category.is_empty()).map(|e| e.meta.category.clone()).collect();
    cats.sort();
    cats.dedup();
    if !cats.is_empty() {
        section_title(ui, "CATEGORY");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
            let any = st.library.filter.category.is_empty();
            if ui.add(egui::Button::selectable(any, RichText::new("any").size(11.0))).clicked() {
                st.library.filter.category.clear();
            }
            for c in cats {
                let on = st.library.filter.category == c;
                if ui.add(egui::Button::selectable(on, RichText::new(&c).size(11.0))).clicked() {
                    st.library.filter.category = if on { String::new() } else { c };
                }
            }
        });
    }
}

fn browser_ui(st: &mut State, ui: &mut egui::Ui) {
    // ---- search + filters
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 84.0).max(80.0);
        ui.add(egui::TextEdit::singleline(&mut st.library.filter.text).hint_text("🔍 Search name, tag, category, author…").desired_width(w));
        if seg(ui, !st.library.list_view, "Grid").on_hover_text("Thumbnail grid").clicked() {
            st.library.list_view = false;
        }
        if seg(ui, st.library.list_view, "List").on_hover_text("List view").clicked() {
            st.library.list_view = true;
        }
    });
    ui.horizontal(|ui| {
        let base = current_base(st);
        let tw = ((ui.available_width() - 190.0) * 0.5).max(60.0);
        ui.add(egui::TextEdit::singleline(&mut st.library.filter.tags).hint_text("tags a, b").desired_width(tw));
        ui.add(egui::TextEdit::singleline(&mut st.library.filter.author).hint_text("author").desired_width(tw));
        let tip = match &base {
            Some(b) => format!("Only vehicle parts made for {} (this project's base)", b.name),
            None => "This project was not created from a library base".into(),
        };
        let mut f = st.library.filter.fits_current;
        if ui.add_enabled(base.is_some(), egui::Checkbox::new(&mut f, RichText::new("Fits this base").size(11.5))).on_hover_text(tip.clone()).on_disabled_hover_text(tip).changed() {
            st.library.filter.fits_current = f;
        }
        if !st.library.filter.is_default() && ui.small_button("✕").on_hover_text("Clear filters").clicked() {
            st.library.filter = Filter::default();
        }
    });
    ui.add_space(2.0);
    let entries = st.library.entries.clone();
    if entries.is_empty() {
        ui.add_space(20.0);
        let msg = if st.library.all.is_empty() {
            "The library is empty. Open a car or a part, select nodes and use \"Save selection as part…\" or \"Save as base…\"."
        } else {
            "Nothing matches the search / filters."
        };
        ui.add(egui::Label::new(RichText::new(msg).color(TEXT_FAINT())).wrap());
        return;
    }
    let mut budget = 3u32;
    let ctx = ui.ctx().clone();
    egui::ScrollArea::vertical().id_salt("lib_grid").auto_shrink([false, false]).show(ui, |ui| {
        if st.library.list_view {
            for e in &entries {
                let tex = thumb_tex(&mut st.library, &ctx, e, &mut budget);
                list_row(st, ui, e, tex);
            }
        } else {
            let gap = 8.0;
            let cols = ((ui.available_width() + gap) / (CARD + 10.0 + gap)).floor().max(1.0) as usize;
            for row in entries.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for e in row {
                        let tex = thumb_tex(&mut st.library, &ctx, e, &mut budget);
                        grid_card(st, ui, e, tex);
                    }
                });
                ui.add_space(gap - 4.0);
            }
        }
    });
}

fn seg(ui: &mut egui::Ui, on: bool, t: &str) -> egui::Response {
    ui.add(egui::Button::selectable(on, RichText::new(t).size(11.5)).min_size(Vec2::new(34.0, 20.0)))
}

/// Drag payload: an asset dragged from the browser.
#[derive(Clone, Debug)]
pub struct DragAsset(pub AssetId, pub String);

fn grid_card(st: &mut State, ui: &mut egui::Ui, e: &AssetEntry, tex: Option<egui::TextureId>) {
    let size = Vec2::new(CARD + 10.0, CARD + 56.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let sel = st.library.selected.as_ref() == Some(&e.meta.id);
    let p = ui.painter_at(rect.expand(1.0));
    let fill = if sel { ACCENT().gamma_multiply(0.22) } else if resp.hovered() { crate::theme::fit(Color32::from_rgb(0x24, 0x26, 0x2A)) } else { BG_RAISED() };
    p.rect_filled(rect, CornerRadius::same(6), fill);
    p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, if sel { ACCENT() } else { BORDER() }), egui::StrokeKind::Inside);
    let img = Rect::from_min_size(rect.min + Vec2::new(5.0, 5.0), Vec2::splat(CARD));
    match tex {
        Some(t) => {
            p.image(t, img, Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            p.rect_filled(img, CornerRadius::same(4), BG_INPUT());
            p.text(img.center(), egui::Align2::CENTER_CENTER, if e.thumbnail.is_some() { "…" } else { "no thumbnail" }, FontId::proportional(10.5), TEXT_FAINT());
        }
    }
    // name
    let name_g = ui.painter().layout(e.meta.name.clone(), FontId::new(12.0, crate::theme::bold()), crate::theme::STRONG(), CARD);
    let name_g = if name_g.rows.len() > 1 {
        ui.painter().layout_job(egui::text::LayoutJob { wrap: egui::text::TextWrapping::truncate_at_width(CARD), ..egui::text::LayoutJob::simple_singleline(e.meta.name.clone(), FontId::new(12.0, crate::theme::bold()), crate::theme::STRONG()) })
    } else {
        name_g
    };
    p.galley(Pos(img.left(), img.bottom() + 4.0), name_g, crate::theme::STRONG());
    // chips: section + category
    let mut x = img.left();
    let y = img.bottom() + 21.0;
    // one chip: the category coloured by section (BASE for bases); the section is in the tooltip
    let chip_text = if e.meta.section == Section::Base || e.meta.category.is_empty() { section_short(e.meta.section).to_string() } else { e.meta.category.to_ascii_uppercase() };
    for (t, c) in [(chip_text, section_color(e.meta.section))] {
        if t.is_empty() {
            continue;
        }
        let g = ui.painter().layout_no_wrap(t, FontId::new(9.5, crate::theme::bold()), c);
        let r = Rect::from_min_size(Pos(x, y), g.size() + Vec2::new(8.0, 2.0));
        if r.right() > img.right() + 1.0 {
            break;
        }
        p.rect_filled(r, CornerRadius::same(3), c.gamma_multiply(0.16));
        p.galley(r.min + Vec2::new(4.0, 1.0), g, c);
        x = r.right() + 4.0;
    }
    if let Some(c) = st.library.carries.get(&e.meta.id.0) {
        // on the picture's corner, so a long category never hides it
        let g = ui.painter().layout_no_wrap(if c.len() == 1 { "ADD-ON".into() } else { format!("{} ADD-ONS", c.len()) }, FontId::new(9.5, crate::theme::bold()), crate::theme::STRONG());
        let r = Rect::from_min_size(img.min + Vec2::splat(4.0), g.size() + Vec2::new(8.0, 2.0));
        p.rect_filled(r, CornerRadius::same(3), ACCENT());
        p.galley(r.min + Vec2::new(4.0, 1.0), g, crate::theme::STRONG());
        crate::ui_script::probe(&format!("lib_badge_{}", e.meta.id.0), r);
    }
    let (missing, perm) = credit_flags(&e.meta.credits);
    if missing || perm {
        let c = if perm { RED() } else { ORANGE() };
        p.circle_filled(Pos(img.right() - 6.0, img.top() + 6.0), 4.0, c);
    }
    let author = if e.meta.credits.author.trim().is_empty() { "unknown author".to_string() } else { format!("by {}", e.meta.credits.author.trim()) };
    let ag = ui.painter().layout_job(egui::text::LayoutJob { wrap: egui::text::TextWrapping::truncate_at_width(CARD), ..egui::text::LayoutJob::simple_singleline(author, FontId::proportional(10.5), TEXT_FAINT()) });
    p.galley(Pos(img.left(), img.bottom() + 37.0), ag, TEXT_FAINT());
    card_interaction(st, &resp, e);
}

#[allow(non_snake_case)]
fn Pos(x: f32, y: f32) -> egui::Pos2 {
    egui::Pos2::new(x, y)
}

fn card_interaction(st: &mut State, resp: &egui::Response, e: &AssetEntry) {
    crate::ui_script::probe(&format!("lib_card_{}", e.meta.id.0), resp.rect);
    if resp.clicked() {
        st.library.selected = Some(e.meta.id.clone());
        st.library.edit = None;
    }
    if resp.double_clicked() && e.meta.section != Section::Base {
        let id = e.meta.id.clone();
        let bone = (!st.library.bone_override.trim().is_empty()).then(|| st.library.bone_override.clone());
        insert_or_ask(st, &id, bone);
    }
    if e.meta.section != Section::Base {
        resp.dnd_set_drag_payload(DragAsset(e.meta.id.clone(), e.meta.name.clone()));
    }
    let tip = format!("{}\n{} · {} tris{}\nclick = details · double-click = insert · drag onto the viewport = insert there", e.meta.name, e.meta.section.label(), e.meta.stats.triangles, e.meta.attach.as_ref().map(|a| format!(" · attaches to {}", a.bone)).unwrap_or_default());
    resp.clone().on_hover_text(tip);
}

fn list_row(st: &mut State, ui: &mut egui::Ui, e: &AssetEntry, tex: Option<egui::TextureId>) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click_and_drag());
    let sel = st.library.selected.as_ref() == Some(&e.meta.id);
    let p = ui.painter_at(rect);
    if sel || resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(4), if sel { ACCENT().gamma_multiply(0.22) } else { crate::theme::fit(Color32::from_rgb(0x22, 0x24, 0x28)) });
    }
    let img = Rect::from_min_size(rect.min + Vec2::new(3.0, 2.0), Vec2::splat(30.0));
    match tex {
        Some(t) => {
            p.image(t, img, Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            p.rect_filled(img, CornerRadius::same(3), BG_INPUT());
        }
    }
    let x0 = img.right() + 8.0;
    let name_w = (w * 0.42).max(80.0);
    let g = ui.painter().layout_job(egui::text::LayoutJob { wrap: egui::text::TextWrapping::truncate_at_width(name_w), ..egui::text::LayoutJob::simple_singleline(e.meta.name.clone(), FontId::new(12.0, crate::theme::bold()), crate::theme::STRONG()) });
    p.galley(Pos(x0, rect.top() + 3.0), g, crate::theme::STRONG());
    let author = if e.meta.credits.author.trim().is_empty() { "unknown author".to_string() } else { e.meta.credits.author.trim().to_string() };
    let sub = format!("{} · {} tris · {}", if e.meta.category.is_empty() { "—" } else { &e.meta.category }, e.meta.stats.triangles, author);
    let g = ui.painter().layout_job(egui::text::LayoutJob { wrap: egui::text::TextWrapping::truncate_at_width(name_w), ..egui::text::LayoutJob::simple_singleline(sub, FontId::proportional(10.5), TEXT_FAINT()) });
    p.galley(Pos(x0, rect.top() + 18.0), g, TEXT_FAINT());
    let c = section_color(e.meta.section);
    let g = ui.painter().layout_no_wrap(section_short(e.meta.section).to_string(), FontId::new(9.5, crate::theme::bold()), c);
    let r = Rect::from_min_size(Pos(x0 + name_w + 10.0, rect.center().y - 7.0), g.size() + Vec2::new(8.0, 2.0));
    if r.right() < rect.right() {
        p.rect_filled(r, CornerRadius::same(3), c.gamma_multiply(0.16));
        p.galley(r.min + Vec2::new(4.0, 1.0), g, c);
    }
    if let Some(c) = st.library.carries.get(&e.meta.id.0) {
        let g = ui.painter().layout_no_wrap(c.iter().map(|x| x.0.to_ascii_uppercase()).collect::<Vec<_>>().join(" "), FontId::new(9.5, crate::theme::bold()), ACCENT());
        let r2 = Rect::from_min_size(Pos(r.right() + 6.0, r.top()), g.size() + Vec2::new(8.0, 2.0));
        if r2.right() < rect.right() - 14.0 {
            p.rect_filled(r2, CornerRadius::same(3), ACCENT().gamma_multiply(0.16));
            p.galley(r2.min + Vec2::new(4.0, 1.0), g, ACCENT());
        }
    }
    let (missing, perm) = credit_flags(&e.meta.credits);
    if missing || perm {
        p.circle_filled(Pos(rect.right() - 8.0, rect.center().y), 4.0, if perm { RED() } else { ORANGE() });
    }
    card_interaction(st, &resp, e);
}

fn details_ui(st: &mut State, ui: &mut egui::Ui) {
    let Some(id) = st.library.selected.clone() else {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Select an asset").color(TEXT_FAINT()));
            ui.label(RichText::new("double-click inserts · drag onto the viewport").size(11.0).color(TEXT_FAINT()));
        });
        insert_result_ui(st, ui);
        return;
    };
    let Some(e) = st.library.entry(&id).cloned() else { return };
    if st.library.edit.as_ref().map(|m| &m.id) != Some(&id) {
        st.library.edit = Some(e.meta.clone());
    }
    ui.horizontal(|ui| {
        for (p, l) in [(Page::Info, "Info"), (Page::Credits, "Credits")] {
            if ui.selectable_label(st.library.page == p, l).clicked() {
                st.library.page = p;
            }
        }
        let (missing, perm) = credit_flags(&e.meta.credits);
        if missing || perm {
            ui.label(RichText::new("●").color(if perm { RED() } else { ORANGE() }));
        }
    });
    ui.separator();
    if st.library.page == Page::Credits {
        // name, chips and Save / Revert stay pinned above the (scrolling) form
        credits_header(st, ui, &e);
    }
    egui::ScrollArea::vertical().id_salt("lib_details").auto_shrink([false, false]).show(ui, |ui| match st.library.page {
        Page::Info => info_page(st, ui, &e),
        Page::Credits => credits_page(st, ui, &e),
    });
}

fn info_page(st: &mut State, ui: &mut egui::Ui, e: &AssetEntry) {
    let m = &e.meta;
    let ctx = ui.ctx().clone();
    let mut budget = 2;
    let tex = thumb_tex(&mut st.library, &ctx, e, &mut budget);
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(92.0), Sense::hover());
        match tex {
            Some(t) => {
                ui.painter().image(t, r, Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                ui.painter().rect_filled(r, CornerRadius::same(4), BG_INPUT());
            }
        }
        ui.vertical(|ui| {
            ui.add(egui::Label::new(RichText::new(&m.name).font(FontId::new(14.0, crate::theme::bold())).color(crate::theme::STRONG())).wrap());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
                chip(ui, section_short(m.section), section_color(m.section));
                if !m.category.is_empty() {
                    chip(ui, &m.category.to_ascii_uppercase(), TEXT_DIM());
                }
                chip(ui, &format!("v{}", m.version), TEXT_FAINT());
                if st.library.updates.iter().any(|u| u.asset_id == m.id) {
                    chip(ui, "NEWER IN LIBRARY", ACCENT());
                }
                credit_chips(ui, &m.credits);
            });
            let author = if m.credits.author.trim().is_empty() { "unknown author" } else { m.credits.author.trim() };
            ui.label(RichText::new(format!("by {author}")).size(11.0).color(TEXT_DIM()));
        });
    });
    ui.add_space(4.0);
    // ---- actions
    let is_base = m.section == Section::Base;
    card(ui, |ui| {
        if is_base {
            ui.horizontal_wrapped(|ui| {
                if ui.add(egui::Button::new(RichText::new("New project from base…").color(crate::theme::STRONG())).fill(ACCENT())).on_hover_text("COPIES the base into a new .upfit project (the library copy is never touched); its credits go with it").clicked() {
                    open_new_project(st, &m.id, &m.name);
                }
                if ui.button("Insert as part").on_hover_text("Insert the whole base into the open project (one undo step)").clicked() {
                    do_insert(st, &m.id);
                }
            });
        } else {
            let stored = m.attach.as_ref().map(|a| a.bone.clone()).unwrap_or_default();
            ui.horizontal(|ui| {
                let can = doc(st).is_some();
                let b = egui::Button::new(RichText::new("Insert").color(crate::theme::STRONG())).fill(ACCENT()).min_size(Vec2::new(70.0, 22.0));
                let r = ui.add_enabled(can, b);
                crate::ui_script::probe("lib_insert", r.rect);
                if r.on_hover_text("Insert into the open model at the attach bone (one undo step; sirens renumbered into free slots)").on_disabled_hover_text("Open a model first").clicked() {
                    do_insert(st, &m.id);
                }
                ui.label(RichText::new("on").color(TEXT_DIM()));
                let hint = if stored.is_empty() { "chassis".to_string() } else { stored.clone() };
                ui.add(egui::TextEdit::singleline(&mut st.library.bone_override).hint_text(hint).desired_width(96.0)).on_hover_text("Attach bone override (empty = the asset's stored bone; 'roof' = virtual point on the roof surface)");
                let mut merge = st.library.merge();
                if ui.checkbox(&mut merge, RichText::new("merge materials").size(11.5)).on_hover_text("On: reuse identical materials already in the project. Off: keep the part's materials separate").changed() {
                    st.library.merge_materials = Some(merge);
                    st.library.settings().merge_materials = merge;
                    st.library.persist();
                }
            });
        }
        if let Some(c) = st.library.carries.get(&m.id.0).cloned() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("With its settings for").size(11.5).color(TEXT_DIM())).on_hover_text("The part brings what these add-ons need to know about it. Settings your car already has are kept.");
                for (id, name) in c {
                    let mut on = !st.library.leave_out.contains(&id);
                    let r = ui.checkbox(&mut on, RichText::new(&name).size(11.5));
                    crate::ui_script::probe(&format!("lib_take_{id}"), r.rect);
                    if r.changed() {
                        if on {
                            st.library.leave_out.remove(&id);
                        } else {
                            st.library.leave_out.insert(id);
                        }
                    }
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Refresh thumbnail").clicked() {
                match refresh_thumbnail(st, &m.id) {
                    Ok(_) => st.status = format!("Thumbnail of {} rendered", m.name),
                    Err(x) => st.status = format!("Thumbnail: {x}"),
                }
            }
            if ui.small_button("Export .zip…").clicked() {
                if let Some(z) = rfd::FileDialog::new().set_file_name(format!("{}.zip", m.id)).add_filter("zip", &["zip"]).save_file() {
                    let r = st.library.lib.as_ref().map(|l| l.export_zip(&m.id, &z));
                    st.status = match r {
                        Some(Ok(p)) => format!("Exported {}", p.display()),
                        Some(Err(e)) => format!("Export failed: {e}"),
                        None => String::new(),
                    };
                }
            }
            if ui.small_button("Open folder").clicked() {
                let _ = crate::shell::file_manager().arg(&e.dir).spawn();
            }
        });
    });
    insert_result_ui(st, ui);
    // ---- facts
    section_title(ui, "DETAILS");
    egui::Grid::new("lib_facts").num_columns(2).spacing([10.0, 2.0]).show(ui, |ui| {
        let row = |ui: &mut egui::Ui, k: &str, v: String| {
            ui.label(RichText::new(k).size(11.0).color(TEXT_FAINT()));
            ui.add(egui::Label::new(RichText::new(v).size(11.0).color(TEXT())).wrap());
            ui.end_row();
        };
        row(ui, "Section", m.section.label().into());
        if !m.tags.is_empty() {
            row(ui, "Tags", m.tags.join(", "));
        }
        if let Some(f) = &m.fits_base {
            let name = st.library.all.iter().find(|x| x.meta.id.0 == *f).map(|x| x.meta.name.clone()).unwrap_or_else(|| f.clone());
            row(ui, "Fits", name);
        }
        if let Some(a) = &m.attach {
            row(ui, "Attach", if a.bone.is_empty() { "scene root".into() } else { a.bone.clone() });
        }
        row(ui, "Geometry", format!("{} tris · {} meshes · {} materials · {} textures", m.stats.triangles, m.stats.meshes, m.stats.materials, m.stats.textures));
        if !m.stats.sirens.is_empty() {
            row(ui, "Sirens", m.stats.sirens.iter().map(|n| format!("siren{n}")).collect::<Vec<_>>().join(", "));
        }
        let pv = &m.provenance;
        row(ui, "Source", format!("{}{}", if pv.source_file.is_empty() { "—" } else { &pv.source_file }, if pv.source_hash.is_empty() { String::new() } else { format!(" · {}", &pv.source_hash[..pv.source_hash.len().min(12)]) }));
        row(ui, "Added", format!("{}{}", pv.added.chars().take(10).collect::<String>(), if pv.added_by.is_empty() { String::new() } else { format!(" by {}", pv.added_by) }));
        row(ui, "Id", m.id.0.clone());
    });
    if !m.description.is_empty() {
        ui.add(egui::Label::new(RichText::new(&m.description).size(11.0).color(TEXT_DIM())).wrap());
    }
}

fn insert_result_ui(st: &mut State, ui: &mut egui::Ui) {
    if let Some((id, bone, msg)) = st.library.refused.clone() {
        ui.add_space(4.0);
        egui::Frame::new().fill(ORANGE().gamma_multiply(0.10)).stroke(Stroke::new(1.0, ORANGE().gamma_multiply(0.5))).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(format!("Insert refused, nothing changed: {msg}")).color(ORANGE())).wrap());
            ui.horizontal_wrapped(|ui| {
                if ui.button("Insert anyway (over the limit)").on_hover_text("Inserts and warns; raise the siren limit to 32 in Lighting if you run the limit adjuster").clicked() {
                    st.library.allow_over_once = true;
                    insert_or_ask(st, &id, bone.clone());
                }
                if ui.small_button("Dismiss").clicked() {
                    st.library.refused = None;
                }
            });
        });
    }
    let Some(r) = st.library.last_insert.clone() else { return };
    let mut undo = false;
    ui.add_space(4.0);
    egui::Frame::new().fill(GREEN().gamma_multiply(0.10)).stroke(Stroke::new(1.0, GREEN().gamma_multiply(0.5))).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let on = match (&r.virtual_point, &r.attached_to) {
            (Some(v), _) => v.clone(),
            (None, Some(b)) => b.clone(),
            (None, None) => "scene root".into(),
        };
        ui.add(egui::Label::new(RichText::new(format!("✓ Inserted {} on {on}", r.name)).color(GREEN())).wrap());
        if let Some(s) = siren_summary(&r.siren_map) {
            ui.horizontal_wrapped(|ui| {
                chip(ui, "SIRENS RENUMBERED", ACCENT());
                ui.label(RichText::new(s).monospace().size(11.0).color(TEXT()));
            });
        }
        for w in &r.warnings {
            ui.add(egui::Label::new(RichText::new(format!("⚠ {w}")).size(11.0).color(ORANGE())).wrap());
        }
        for a in &r.addons {
            merge_ui(ui, a);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(crate::keys::words(format!("one undo step (Ctrl+Z: {})", r.label))).size(10.5).color(TEXT_FAINT()));
            // only while the insert is the last thing done: then Undo means this insert
            if st.library.marks.last().is_some_and(|m| m.label == r.label && m.app_depth == st.history.undo_depth()) {
                let b = ui.small_button("Undo insert").on_hover_text("Takes the part and its add-on settings out again");
                crate::ui_script::probe("lib_undo_insert", b.rect);
                undo = b.clicked();
            }
        });
    });
    if undo {
        st.undo();
        return;
    }
    // make the inserted (still selected) part a mod shop option
    let sel = st.selected;
    crate::modkit_ui::library_offer(st, ui, sel);
}

/// What one add-on did with the settings the part brought along.
fn merge_ui(ui: &mut egui::Ui, a: &upfit_addons::PartMerge) {
    let r = ui.vertical(|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&a.name).size(11.5).strong().color(TEXT()));
            for (n, t, c) in [(a.filled.len(), "filled", GREEN()), (a.skipped.len(), "skipped", TEXT_DIM()), (a.conflicts.len(), "kept yours", ORANGE())] {
                if n > 0 {
                    chip(ui, &format!("{n} {t}"), c);
                }
            }
            if a.error.is_none() && a.filled.is_empty() && a.skipped.is_empty() && a.conflicts.is_empty() {
                ui.label(RichText::new("nothing to add").size(11.0).color(TEXT_FAINT()));
            }
        });
        let line = |ui: &mut egui::Ui, t: String, c: Color32| {
            ui.add(egui::Label::new(RichText::new(t).size(11.0).color(c)).wrap());
        };
        if let Some(e) = &a.error {
            line(ui, format!("Settings not used: {e}"), ORANGE());
        }
        for n in &a.filled {
            line(ui, format!("+ {}", n.message), TEXT_DIM());
        }
        for n in &a.skipped {
            line(ui, format!("Skipped: {}", n.message), TEXT_DIM());
        }
        for n in &a.conflicts {
            line(ui, n.message.clone(), ORANGE());
        }
    });
    crate::ui_script::probe(&format!("lib_merge_{}", a.addon), r.response.rect);
}

fn credits_header(st: &mut State, ui: &mut egui::Ui, e: &AssetEntry) {
    let Some(m) = st.library.edit.clone() else { return };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        ui.label(RichText::new(&m.name).strong().color(crate::theme::STRONG()));
        credit_chips(ui, &m.credits);
    });
    let dirty = m.credits != e.meta.credits;
    ui.horizontal(|ui| {
        let b = if dirty { egui::Button::new(RichText::new("Save credits").color(crate::theme::STRONG())).fill(ACCENT()) } else { egui::Button::new("Save credits") };
        if ui.add_enabled(dirty, b).clicked() {
            let r = st.library.lib.as_ref().map(|l| l.update_meta(&m));
            match r {
                Some(Ok(nm)) => {
                    st.status = format!("Credits of {} saved", nm.name);
                    st.library.edit = Some(nm);
                    st.library.invalidate();
                }
                Some(Err(x)) => st.status = format!("Save credits failed: {x}"),
                None => {}
            }
        }
        if dirty && ui.button("Revert").clicked() {
            st.library.edit = Some(e.meta.clone());
        }
        if m.credits.permission_obtained.trim().is_empty() && m.credits.has(LicenseTerm::PermissionRequired) && ui.small_button("Permission obtained today").clicked() {
            if let Some(ed) = st.library.edit.as_mut() {
                ed.credits.permission_obtained = now_date();
            }
        }
        if dirty {
            ui.label(RichText::new("● unsaved").size(11.0).color(ORANGE()));
        }
    });
    ui.add_space(2.0);
}

fn credits_page(st: &mut State, ui: &mut egui::Ui, _e: &AssetEntry) {
    let Some(mut m) = st.library.edit.clone() else { return };
    let changed = credits_form(ui, &m.id.0, &mut m.credits);
    if changed {
        st.library.edit = Some(m.clone());
    }
    ui.add_space(2.0);
    ui.label(RichText::new("Stored in asset.json; every project that uses the asset keeps a copy, and the package CREDITS.txt / README.md / forum block are built from it.").size(10.5).color(TEXT_FAINT()));
}

fn do_insert(st: &mut State, id: &AssetId) {
    let bone = (!st.library.bone_override.trim().is_empty()).then(|| st.library.bone_override.clone());
    insert_or_ask(st, id, bone);
}

fn open_new_project(st: &mut State, id: &AssetId, name: &str) {
    let stem: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    st.library.dialog = Some(Dialog {
        kind: DialogKind::NewProject,
        name: name.into(),
        section: Section::Base,
        category: String::new(),
        tags: String::new(),
        fits: String::new(),
        bone: String::new(),
        bone_suggested: String::new(),
        description: String::new(),
        credits: Credits::default(),
        nodes: vec![],
        base: Some(id.clone()),
        out: dirs_documents().join(format!("{stem}.upfit")).display().to_string(),
        error: None,
        addons: Default::default(),
        store: Default::default(),
    });
}

fn dirs_documents() -> PathBuf {
    upfit_export::game::home_dir().map(|h| h.join("Documents")).unwrap_or_else(|| PathBuf::from("."))
}

/// Which numbers of the part the settings speak about.
fn fragment_text(f: &ul::AddonFragment) -> String {
    let list = |what: &str, v: &[u32]| (!v.is_empty()).then(|| format!("{what} {}", v.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")));
    [list("extras", &f.extras), list("sirens", &f.sirens)].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// `libdump`: dialog, badges, last insert, undo depth.
pub fn dump(st: &State) -> String {
    let l = &st.library;
    let dl = l.dialog.as_ref().map(|d| format!("{:?} {:?} offers {:?} store {:?} notes {:?}", d.kind, d.name, d.addons.fragments.keys().collect::<Vec<_>>(), d.store, d.addons.notes));
    let ins = l.last_insert.as_ref().map(|r| {
        let a: Vec<String> = r.addons.iter().map(|a| format!("{} filled {:?} skipped {:?} kept {:?} error {:?}", a.addon, a.filled.iter().map(|n| &n.message).collect::<Vec<_>>(), a.skipped.iter().map(|n| &n.message).collect::<Vec<_>>(), a.conflicts.iter().map(|n| &n.message).collect::<Vec<_>>(), a.error)).collect();
        format!("{} [{}]", r.name, a.join("; "))
    });
    format!("libdump: skipped {:?} | selected {:?} | dialog {} | carries {:?} | leave out {:?} | insert {} | undo {} ({})", l.skipped, l.selected.as_ref().map(|i| &i.0), dl.unwrap_or("-".into()), l.carries, l.leave_out, ins.unwrap_or("-".into()), st.history.undo_depth(), st.history.undo_label().unwrap_or_default())
}

fn dialog_ui(st: &mut State, ctx: &egui::Context) {
    let Some(mut dl) = st.library.dialog.clone() else { return };
    let title = match dl.kind {
        DialogKind::SavePart => "Save selection as part",
        DialogKind::SaveBase => "Save as base model",
        DialogKind::NewProject => "New project from base",
    };
    let mut close = false;
    let mut run = false;
    let names: Vec<String> = doc(st).map(|d| dl.nodes.iter().filter_map(|&n| d.nodes.get(n).map(|x| x.name.clone())).collect()).unwrap_or_default();
    let bases: Vec<(String, String)> = st.library.all.iter().filter(|e| e.meta.section == Section::Base).map(|e| (e.meta.id.0.clone(), e.meta.name.clone())).collect();
    let resp = egui::Modal::new(egui::Id::unique("lib_dialog")).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
        ui.set_width(520.0);
        ui.label(RichText::new(title).font(FontId::new(15.0, crate::theme::bold())).color(crate::theme::STRONG()));
        ui.add_space(4.0);
        let w = 400.0;
        match dl.kind {
            DialogKind::NewProject => {
                ui.label(RichText::new(format!("Copies \"{}\" into a new project. The library base is never modified; its credits travel with the project.", dl.name)).size(11.5).color(TEXT_DIM()));
                ui.horizontal(|ui| {
                    label_dim(ui, "Project folder");
                    ui.add(egui::TextEdit::singleline(&mut dl.out).desired_width(330.0).font(egui::TextStyle::Monospace));
                    if ui.small_button("…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().set_file_name(PathBuf::from(&dl.out).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()).save_file() {
                            dl.out = p.display().to_string();
                        }
                    }
                });
            }
            _ => {
                if dl.kind == DialogKind::SavePart {
                    ui.horizontal_wrapped(|ui| {
                        label_dim(ui, "From selection:");
                        if names.is_empty() {
                            ui.label(RichText::new("nothing selected").color(RED()));
                        }
                        for n in &names {
                            chip(ui, n, TEXT());
                        }
                    });
                }
                egui::Grid::new("lib_dlg").num_columns(2).spacing([10.0, 5.0]).show(ui, |ui| {
                    label_dim(ui, "Name");
                    ui.add_sized([w, 18.0], egui::TextEdit::singleline(&mut dl.name));
                    ui.end_row();
                    if dl.kind == DialogKind::SavePart {
                        label_dim(ui, "Section");
                        ui.horizontal(|ui| {
                            for s in [Section::Universal, Section::Vehicle] {
                                if ui.radio(dl.section == s, s.label()).clicked() {
                                    dl.section = s;
                                }
                            }
                        });
                        ui.end_row();
                        label_dim(ui, "Category");
                        // a column of fixed width: wrapped rows then count for the grid's row height
                        ui.vertical(|ui| {
                            ui.set_width(w);
                            ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
                            for c in ul::CATEGORIES {
                                if ui.add(egui::Button::selectable(dl.category == *c, RichText::new(*c).size(11.0))).clicked() {
                                    let was_suggested = dl.bone == dl.bone_suggested;
                                    dl.category = c.to_string();
                                    if let Some(d) = doc(st) {
                                        dl.bone_suggested = suggest_for(d, &dl.nodes, &dl.category);
                                        if was_suggested {
                                            dl.bone = dl.bone_suggested.clone();
                                        }
                                    }
                                }
                            }
                            });
                        });
                        ui.end_row();
                        label_dim(ui, "Tags");
                        ui.add_sized([w, 18.0], egui::TextEdit::singleline(&mut dl.tags).hint_text("comma separated, e.g. federal, legacy, red/blue"));
                        ui.end_row();
                        if dl.section == Section::Vehicle {
                            label_dim(ui, "Fits base");
                            egui::ComboBox::from_id_salt("lib_fits").width(w).selected_text(bases.iter().find(|b| b.0 == dl.fits).map(|b| b.1.clone()).unwrap_or_else(|| if dl.fits.is_empty() { "choose a base…".into() } else { dl.fits.clone() })).show_ui(ui, |ui| {
                                for (id, n) in &bases {
                                    ui.selectable_value(&mut dl.fits, id.clone(), n);
                                }
                            });
                            ui.end_row();
                        }
                        label_dim(ui, "Attach bone");
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut dl.bone).desired_width(140.0));
                            if !dl.bone_suggested.is_empty() {
                                chip(ui, &format!("suggested: {}", dl.bone_suggested), ACCENT()).on_hover_text("Nearest standard bone to the selection ('roof' = virtual point on the roof surface)");
                            }
                        });
                        ui.end_row();
                    }
                    label_dim(ui, "Description");
                    ui.add_sized([w, 18.0], egui::TextEdit::singleline(&mut dl.description));
                    ui.end_row();
                });
                if !dl.addons.fragments.is_empty() || !dl.addons.notes.is_empty() {
                    section_title(ui, "ALSO STORE THE SETTINGS OF");
                    for (id, f) in &dl.addons.fragments {
                        let mut on = dl.store.contains(id);
                        ui.horizontal(|ui| {
                            let r = ui.checkbox(&mut on, RichText::new(&f.name).size(12.0));
                            crate::ui_script::probe(&format!("lib_store_{id}"), r.rect);
                            ui.label(RichText::new(fragment_text(f)).size(11.0).color(TEXT_FAINT()));
                        });
                        if on {
                            dl.store.insert(id.clone());
                        } else {
                            dl.store.remove(id);
                        }
                    }
                    for (id, n) in &dl.addons.notes {
                        ui.add(egui::Label::new(RichText::new(format!("{id}: {n}")).size(11.0).color(TEXT_FAINT())).wrap());
                    }
                }
                section_title(ui, "CREDITS");
                credits_form(ui, "dialog", &mut dl.credits);
                ui.horizontal_wrapped(|ui| credit_chips(ui, &dl.credits));
            }
        }
        if let Some(e) = &dl.error {
            ui.label(RichText::new(e).color(RED()));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let ok = match dl.kind {
                DialogKind::NewProject => "Create project",
                _ => "Save to library",
            };
            let r = ui.add(egui::Button::new(RichText::new(ok).color(crate::theme::STRONG())).fill(ACCENT()));
            crate::ui_script::probe("lib_dialog_ok", r.rect);
            if r.clicked() {
                run = true;
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
            if dl.kind != DialogKind::NewProject {
                ui.label(RichText::new("a 512 px thumbnail is rendered on save").size(10.5).color(TEXT_FAINT()));
            }
        });
    });
    if resp.should_close() {
        close = true;
    }
    if run {
        match run_dialog(st, ctx, &dl) {
            Ok(msg) => {
                st.status = msg;
                close = true;
            }
            Err(e) => dl.error = Some(e),
        }
    }
    st.library.dialog = if close { None } else { Some(dl) };
}

// ------------------------------------------------------------------------------ viewport drop

/// Viewport hook: hover hint while an asset is dragged; drop = insert at the resolved bone.
pub fn viewport_drop(st: &mut State, ui: &mut egui::Ui, rect: Rect) {
    if let Some(c) = st.library.frame_pending.take() {
        frame_insert(st, c);
    }
    let ctx = ui.ctx().clone();
    let Some(payload) = egui::DragAndDrop::payload::<DragAsset>(&ctx) else { return };
    let Some(pos) = ctx.pointer_latest_pos().filter(|p| rect.contains(*p)) else { return };
    let alt = ctx.input(|i| i.modifiers.alt);
    // node under the cursor
    let chain: Vec<String> = st
        .scene
        .as_ref()
        .and_then(|s| {
            let nx = (pos.x - rect.left()) / rect.width() * 2.0 - 1.0;
            let ny = 1.0 - (pos.y - rect.top()) / rect.height() * 2.0;
            let (o, d) = st.cam.ray(nx, ny, rect.width() / rect.height());
            let (di, _) = s.pick(o, d, &st.vis)?;
            let mut v = vec![];
            let mut k = Some(s.draws[di].node);
            while let Some(j) = k {
                v.push(s.nodes[j].name.clone());
                k = s.nodes[j].parent;
            }
            Some(v)
        })
        .unwrap_or_default();
    let stored = st.library.entry(&payload.0).and_then(|e| e.meta.attach.as_ref().map(|a| a.bone.clone())).unwrap_or_default();
    let chain_ref: Vec<&str> = chain.iter().map(String::as_str).collect();
    let bone = if st.library.bone_override.trim().is_empty() { resolve_drop(&chain_ref, &stored, alt) } else { st.library.bone_override.trim().to_string() };
    let p = ui.painter();
    p.rect_stroke(rect.shrink(2.0), CornerRadius::same(4), Stroke::new(2.0, ACCENT()), egui::StrokeKind::Inside);
    let txt = format!("Drop to insert {} on {bone}{}", payload.1, if crate::saved_project::ready(st) { "" } else { "  (asks to save as a project first)" });
    let g = p.layout_no_wrap(txt, FontId::new(13.0, crate::theme::bold()), crate::theme::STRONG());
    let r = Rect::from_min_size(pos + Vec2::new(14.0, 14.0), g.size() + Vec2::new(16.0, 8.0));
    p.rect_filled(r, CornerRadius::same(5), crate::theme::float_bg(235));
    p.rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, ACCENT()), egui::StrokeKind::Inside);
    p.galley(r.min + Vec2::new(8.0, 4.0), g, crate::theme::STRONG());
    if ctx.input(|i| i.pointer.any_released()) {
        if let Some(pl) = egui::DragAndDrop::take_payload::<DragAsset>(&ctx) {
            insert_or_ask(st, &pl.0, Some(bone));
        }
    }
}

// ------------------------------------------------------------------------------ export credits

/// Credits section of the Export tab (aggregated by the core: base first, then parts by author).
pub fn credits_ui(st: &mut State, ui: &mut egui::Ui) {
    let Some(d) = doc(st) else { return };
    let report = ul::credits_from_props(&d.props);
    let prop = |k: &str| d.prop(k).unwrap_or("").to_string();
    let header = CreditsHeader {
        name: d.prop("upfit.meta.model").unwrap_or("").to_string(),
        title: prop(upfit_meta::template::PROP_TITLE),
        version: String::new(),
        author: prop(upfit_meta::template::PROP_AUTHOR),
        extra: prop(upfit_meta::template::PROP_CREDITS).lines().map(str::to_string).filter(|l| !l.trim().is_empty()).collect(),
    };
    section_title(ui, "CREDITS");
    card(ui, |ui| {
        if report.is_empty() {
            ui.add(egui::Label::new(RichText::new("No library assets in this project yet. Parts inserted from the Library (and the base of a project created from one) are credited here and in CREDITS.txt / README.md.").size(11.0).color(TEXT_FAINT())).wrap());
        }
        for a in &report.authors {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&a.author).font(FontId::new(12.5, crate::theme::bold())).color(crate::theme::STRONG()));
                if a.base {
                    chip(ui, "BASE MODEL", ACCENT());
                }
                for t in &a.terms {
                    chip(ui, &t.label().to_ascii_uppercase(), if *t == LicenseTerm::PermissionRequired { ORANGE() } else { TEXT_DIM() });
                }
            });
            ui.indent(("cr", &a.author), |ui| {
                ui.label(RichText::new(a.assets.join(" · ")).size(11.0).color(TEXT_DIM()));
                for l in &a.credit_lines {
                    ui.add(egui::Label::new(RichText::new(format!("“{l}”")).size(11.5).color(TEXT())).wrap());
                }
                for u in a.urls.iter().chain(a.donation_urls.iter()) {
                    ui.label(RichText::new(u).monospace().size(10.5).color(ACCENT()));
                }
                for (asset, p) in &a.permissions {
                    ui.label(RichText::new(format!("permission for {asset}: {p}")).size(10.5).color(GREEN()));
                }
            });
            ui.add_space(3.0);
        }
        for w in &report.warnings {
            ui.add(egui::Label::new(RichText::new(format!("⚠ {w}")).size(11.0).color(ORANGE())).wrap());
        }
        for w in report.fivem_warnings() {
            ui.add(egui::Label::new(RichText::new(format!("⚠ {w}")).size(11.0).color(ORANGE())).wrap());
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let block = ul::render_forum_block(&report, &header);
            if ui.add(egui::Button::new(RichText::new("Copy forum block").color(crate::theme::STRONG())).fill(ACCENT())).on_hover_text("BBCode for lcpdfr.com / gta5-mods forum posts").clicked() {
                ui.ctx().copy_text(block.bbcode.clone());
                st.status = "Forum block (BBCode) copied".into();
            }
            if ui.button("Copy plain text").clicked() {
                ui.ctx().copy_text(block.plain.clone());
                st.status = "Credits (plain text) copied".into();
            }
            egui::CollapsingHeader::new(RichText::new("CREDITS.txt preview").size(11.0).color(TEXT_DIM())).id_salt("cr_prev").show(ui, |ui| {
                let t = ul::render_credits_txt(&report, &header);
                egui::Frame::new().fill(BG_INPUT()).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(t).monospace().size(10.5).color(TEXT_DIM())).wrap());
                });
            });
        });
    });
}

// ------------------------------------------------------------------------------ CLI

/// `key=value,key=value` with values that may contain commas: a token without `=` belongs to
/// the previous value ("credit=Model by A, edited by B" stays one value).
pub fn parse_kv(spec: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for tok in spec.split(',') {
        match tok.split_once('=') {
            Some((k, v)) if !k.trim().is_empty() && !k.contains(' ') => out.push((k.trim().to_ascii_lowercase(), v.trim().to_string())),
            _ => {
                if let Some(last) = out.last_mut() {
                    last.1.push(',');
                    last.1.push_str(tok);
                } else if !tok.trim().is_empty() {
                    out.push((String::new(), tok.trim().to_string()));
                }
            }
        }
    }
    out
}

/// `--library-insert ASSET[,bone=roof][,merge=0]` -> (asset, bone, merge).
pub fn parse_insert(spec: &str) -> (String, Option<String>, Option<bool>) {
    let kv = parse_kv(spec);
    let mut asset = String::new();
    let (mut bone, mut merge) = (None, None);
    for (k, v) in kv {
        match k.as_str() {
            "" | "asset" => asset = v,
            "bone" => bone = Some(v),
            "merge" => merge = Some(!matches!(v.as_str(), "0" | "false" | "no" | "keep")),
            _ => {}
        }
    }
    (asset, bone, merge)
}

/// Fill a dialog from `--library-save-part` / `--library-save-base` keys.
pub fn dialog_from_kv(dl: &mut Dialog, kv: &[(String, String)]) -> Vec<String> {
    let mut nodes = vec![];
    for (k, v) in kv {
        match k.as_str() {
            "node" | "nodes" => nodes = parse_list(v),
            "name" => dl.name = v.clone(),
            "section" => dl.section = Section::parse(v).unwrap_or(dl.section),
            "category" => dl.category = v.clone(),
            "tags" => dl.tags = v.replace(';', ","),
            "fits" => dl.fits = v.clone(),
            "bone" => dl.bone = v.clone(),
            "desc" | "description" => dl.description = v.clone(),
            "author" => dl.credits.author = v.clone(),
            "credit" => dl.credits.credit_line = v.clone(),
            "url" => dl.credits.source_url = v.clone(),
            "terms" => dl.credits.terms = parse_list(v).iter().filter_map(|t| LicenseTerm::parse(t)).collect(),
            "terms_text" => dl.credits.terms_text = v.clone(),
            "donation" => dl.credits.donation_url = v.clone(),
            "permission" => dl.credits.permission_obtained = v.clone(),
            "note" => dl.credits.permission_note = v.clone(),
            _ => {}
        }
    }
    nodes
}

/// Startup flags that need no document: `--library`, `--library-new-project BASE,OUT`.
pub fn startup(st: &mut State, ctx: &egui::Context) -> Vec<String> {
    let a = st.args.clone();
    let mut out = vec![];
    if let Some(d) = &a.library {
        st.library.dir_override = Some(d.clone());
    }
    if a.library_dialog.is_some() && (a.window_shot.is_some() || a.screenshot.is_some()) {
        // automation shots: no modal fade-in (the shot is taken a few frames after load)
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
    }

    if let Some(spec) = &a.library_new_project {
        ensure_open(st);
        let Some((base, dir)) = spec.rsplit_once(',') else {
            out.push(format!("--library-new-project {spec}: expected BASE,OUT.upfit"));
            return out;
        };
        let found = st.library.lib.as_ref().map(|l| l.find(base.trim()));
        match found {
            Some(Ok(e)) => {
                let dl = Dialog { kind: DialogKind::NewProject, name: e.meta.name.clone(), section: Section::Base, category: String::new(), tags: String::new(), fits: String::new(), bone: String::new(), bone_suggested: String::new(), description: String::new(), credits: Credits::default(), nodes: vec![], base: Some(e.meta.id.clone()), out: dir.trim().to_string(), error: None, addons: Default::default(), store: Default::default() };
                match run_dialog(st, ctx, &dl) {
                    Ok(m) => out.push(m),
                    Err(e) => out.push(format!("new project failed: {e}")),
                }
            }
            Some(Err(e)) => out.push(format!("--library-new-project: {e}")),
            None => out.push("--library-new-project: no library open (--library DIR)".into()),
        }
    }
    out.extend(std::mem::take(&mut st.library.log));
    out
}

/// Document-level library flags, run after the CLI edits (order: save base, save part, insert,
/// search/select, dialog).
pub fn apply_cli(st: &mut State, ctx: &egui::Context) -> Vec<String> {
    let a = st.args.clone();
    let any = a.library_undo_redo || a.library.is_some() || a.library_save_base.is_some() || a.library_save_part.is_some() || !a.library_insert.is_empty() || a.library_select.is_some() || a.library_search.is_some() || a.library_dialog.is_some();
    if !any {
        return vec![];
    }
    let mut out = vec![];
    ensure_open(st);
    if let Some(e) = &st.library.error {
        out.push(format!("library: {e}"));
    }
    if let Some(spec) = &a.library_save_base {
        open_dialog(st, DialogKind::SaveBase);
        let mut dl = st.library.dialog.take().unwrap();
        dialog_from_kv(&mut dl, &parse_kv(spec));
        out.push(run_dialog(st, ctx, &dl).unwrap_or_else(|e| format!("save base failed: {e}")));
    }
    if let Some(spec) = &a.library_save_part {
        let kv = parse_kv(spec);
        let mut tmp = Dialog { kind: DialogKind::SavePart, name: String::new(), section: Section::Universal, category: String::new(), tags: String::new(), fits: String::new(), bone: String::new(), bone_suggested: String::new(), description: String::new(), credits: Credits::default(), nodes: vec![], base: None, out: String::new(), error: None, addons: Default::default(), store: Default::default() };
        let names = dialog_from_kv(&mut tmp, &kv);
        if !names.is_empty() {
            if let Some(d) = doc(st) {
                let idx: Vec<usize> = names.iter().filter_map(|n| upfit_scene::edit_rig::find_by_name(d, n)).collect();
                if idx.len() != names.len() {
                    out.push(format!("--library-save-part: some of {names:?} not found"));
                }
                st.selection.nodes = idx.clone();
                st.selected = idx.last().copied();
            }
        }
        open_dialog(st, DialogKind::SavePart);
        let mut dl = st.library.dialog.take().unwrap();
        dialog_from_kv(&mut dl, &kv);
        let suggested = doc(st).map(|d| suggest_for(d, &dl.nodes, &dl.category)).unwrap_or_default();
        if !kv.iter().any(|(k, _)| k == "bone") {
            dl.bone = suggested.clone();
        }
        out.push(format!("save part: suggested attach bone {suggested:?}, using {:?}", dl.bone));
        out.push(run_dialog(st, ctx, &dl).unwrap_or_else(|e| format!("save part failed: {e}")));
    }
    for spec in &a.library_insert {
        let (asset, bone, merge) = parse_insert(spec);
        if let Some(m) = merge {
            st.library.merge_materials = Some(m);
        }
        let found = st.library.lib.as_ref().map(|l| l.find(&asset));
        match found {
            Some(Ok(e)) => match insert(st, &e.meta.id, bone) {
                Ok(r) => {
                    out.push(format!("inserted {} on {} (sirens {:?}, warnings {:?})", r.name, r.virtual_point.clone().or(r.attached_to.clone()).unwrap_or_default(), r.siren_map, r.warnings));
                    st.library.selected = Some(e.meta.id.clone());
                    if a.frame_selected {
                        // applied after the load's frame-all / --frame-selected (viewport hook)
                        st.library.frame_pending = Some(0.0);
                    }
                }
                Err(x) => out.push(format!("insert {asset} failed: {x}")),
            },
            Some(Err(e)) => out.push(format!("--library-insert {asset}: {e}")),
            None => out.push("--library-insert: no library open".into()),
        }
    }
    if a.library_undo_redo {
        // proof of the one-step undo: Ctrl+Z then Ctrl+Y through the app's undo entry points
        let count = |st: &State| (doc(st).map(|d| d.nodes.len()).unwrap_or(0), st.project.as_ref().map(|p| p.scene().nodes.len()).unwrap_or(0), st.history.undo_depth());
        let c0 = count(st);
        st.undo();
        let c1 = count(st);
        let s1 = st.status.clone();
        st.redo();
        let c2 = count(st);
        let s2 = st.status.clone();
        out.push(format!("undo/redo (doc nodes, project nodes, app undo depth): {c0:?} -> undo {c1:?} [{s1}] -> redo {c2:?} [{s2}]"));
    }
    if let Some(q) = &a.library_search {
        st.library.filter.text = q.clone();
    }
    if let Some(sec) = &a.library_section {
        st.library.filter.section = match sec.as_str() {
            "recent" => SectionFilter::Recent,
            "all" => SectionFilter::All,
            s => Section::parse(s).map(SectionFilter::Only).unwrap_or_default(),
        };
    }
    if let Some(v) = &a.library_view {
        st.library.list_view = v == "list";
    }
    if let Some(sel) = &a.library_select {
        let (name, page) = match sel.rsplit_once(',') {
            Some((n, "credits")) => (n, Page::Credits),
            _ => (sel.as_str(), Page::Info),
        };
        let found = st.library.lib.as_ref().map(|l| l.find(name));
        match found {
            Some(Ok(e)) => {
                st.library.selected = Some(e.meta.id);
                st.library.page = page;
            }
            Some(Err(e)) => out.push(format!("--library-select {name}: {e}")),
            None => {}
        }
    }
    if let Some(k) = &a.library_dialog {
        match k.as_str() {
            "save-part" => open_dialog(st, DialogKind::SavePart),
            "save-base" => open_dialog(st, DialogKind::SaveBase),
            other => out.push(format!("--library-dialog {other}: save-part|save-base")),
        }
        if let (Some(dl), Some(spec)) = (st.library.dialog.as_mut(), a.library_dialog_fill.as_ref()) {
            dialog_from_kv(dl, &parse_kv(spec));
        }
    }
    refresh(st, true);
    if a.tab.as_deref() == Some("library") {
        st.props_tab_request = Some(crate::app::Tab::Library);
    }
    let mut lines = std::mem::take(&mut st.library.log);
    lines.extend(out);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_to_query() {
        let mut f = Filter { text: " light ".into(), tags: "red, blue;federal".into(), author: " ".into(), ..Default::default() };
        let q = f.query(Some("car-1"));
        assert_eq!(q.text, "light");
        assert_eq!(q.tags, vec!["red", "blue", "federal"]);
        assert_eq!(q.author, None);
        assert_eq!(q.section, None);
        assert_eq!(q.fits_base, None);
        f.fits_current = true;
        let q = f.query(Some("car-1"));
        assert_eq!(q.fits_base.as_deref(), Some("car-1"));
        assert_eq!(q.section, Some(Section::Vehicle));
        f.section = SectionFilter::Only(Section::Universal);
        assert_eq!(f.query(None).section, Some(Section::Universal));
        assert!(!f.is_default());
        assert!(Filter::default().is_default());
    }

    fn entry(id: &str) -> AssetEntry {
        AssetEntry {
            meta: AssetMeta {
                format: 1,
                id: AssetId(id.into()),
                name: id.into(),
                section: Section::Universal,
                version: 1,
                content_hash: String::new(),
                category: String::new(),
                tags: vec![],
                fits_base: None,
                attach: None,
                description: String::new(),
                credits: Credits::default(),
                provenance: Default::default(),
                created: String::new(),
                modified: String::new(),
                stats: Default::default(),
            },
            dir: PathBuf::new(),
            thumbnail: None,
        }
    }

    #[test]
    fn recent_view_orders_by_recency() {
        let es = vec![entry("a"), entry("b"), entry("c")];
        let recent = vec![AssetId("c".into()), AssetId("x".into()), AssetId("a".into())];
        let v = apply_recent(es.clone(), &recent, true);
        assert_eq!(v.iter().map(|e| e.meta.id.0.as_str()).collect::<Vec<_>>(), ["c", "a"]);
        assert_eq!(apply_recent(es, &recent, false).len(), 3);
    }

    #[test]
    fn drop_target_resolution() {
        let chain = ["door_dside_f_L0", "door_dside_f", "chassis"];
        // generic stored bone: the moving part under the cursor wins
        assert_eq!(resolve_drop(&chain, "chassis", false), "door_dside_f");
        assert_eq!(resolve_drop(&chain, "", false), "door_dside_f");
        // a specific stored bone wins unless Alt
        assert_eq!(resolve_drop(&chain, "roof", false), "roof");
        assert_eq!(resolve_drop(&chain, "roof", true), "door_dside_f");
        // nothing under the cursor
        assert_eq!(resolve_drop(&[], "", false), "chassis");
        assert_eq!(resolve_drop(&["bodyshell", "chassis"], "bumper_f", true), "bumper_f");
        assert!(is_part_bone("misc_a") && is_part_bone("extra_ten") && !is_part_bone("chassis") && !is_part_bone("wheel_lf"));
    }

    #[test]
    fn attach_bone_suggestion() {
        let car = (Vec3::new(-1.0, 0.0, -2.5), Vec3::new(1.0, 1.8, 2.5));
        let bones = [("bumper_f", Vec3::new(0.0, 0.5, -2.3)), ("door_dside_f", Vec3::new(0.9, 0.8, -0.5))];
        // on the roof
        assert_eq!(suggest_bone("lightbar", &["chassis"], Some(Vec3::new(0.0, 1.7, 0.2)), Some(car), &bones), "roof");
        // pushbar near the front bumper
        assert_eq!(suggest_bone("pushbar", &["chassis"], Some(Vec3::new(0.0, 0.55, -2.6)), Some(car), &bones), "bumper_f");
        // a moving parent wins
        assert_eq!(suggest_bone("light", &["door_dside_f", "chassis"], Some(Vec3::new(0.9, 1.0, -0.5)), Some(car), &bones), "door_dside_f");
        // inside the cabin, far from part bones
        assert_eq!(suggest_bone("radio", &["chassis"], Some(Vec3::new(0.0, 0.9, 0.3)), Some(car), &bones), "chassis");
        // no car: category defaults
        assert_eq!(suggest_bone("lightbar", &[], None, None, &[]), "roof");
        assert_eq!(suggest_bone("pushbar", &[], None, None, &[]), "bumper_f");
        assert_eq!(suggest_bone("radio", &[], None, None, &[]), "chassis");
    }

    #[test]
    fn roof_placement_offset() {
        let bone = Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0));
        // part 0.2 m high, bottom at y=-0.1, centred at x=1 in its own space
        let off = place_on(bone, Vec3::new(0.0, 1.6, 0.1), Vec3::new(0.9, -0.1, -0.2), Vec3::new(1.1, 0.1, 0.2));
        assert!((off - Vec3::new(-1.0, 1.2, 0.1)).length() < 1e-5, "{off}");
    }

    #[test]
    fn cli_kv_parsing() {
        let kv = parse_kv("node=vertex L0;vertex L1,section=universal,category=lightbar,name=Beacon,author=A,credit=Model by A, edited by B,terms=permission-required;no-fivem");
        let get = |k: &str| kv.iter().find(|(a, _)| a == k).map(|x| x.1.clone());
        assert_eq!(get("node").as_deref(), Some("vertex L0;vertex L1"));
        assert_eq!(get("credit").as_deref(), Some("Model by A, edited by B"));
        let mut dl = Dialog { kind: DialogKind::SavePart, name: String::new(), section: Section::Base, category: String::new(), tags: String::new(), fits: String::new(), bone: String::new(), bone_suggested: String::new(), description: String::new(), credits: Credits::default(), nodes: vec![], base: None, out: String::new(), error: None, addons: Default::default(), store: Default::default() };
        let nodes = dialog_from_kv(&mut dl, &kv);
        assert_eq!(nodes, ["vertex L0", "vertex L1"]);
        assert_eq!(dl.section, Section::Universal);
        assert_eq!(dl.credits.terms, vec![LicenseTerm::PermissionRequired, LicenseTerm::NoFivem]);
        assert_eq!(parse_insert("Beacon lightbar,bone=roof,merge=0"), ("Beacon lightbar".into(), Some("roof".into()), Some(false)));
        assert_eq!(parse_insert("radio"), ("radio".into(), None, None));
    }

    #[test]
    fn cli_flags_parse() {
        use clap::Parser;
        let a = crate::Args::try_parse_from([
            "upfit", "--library", "target/x/lib", "--library-insert", "Beacon,bone=roof", "--library-insert", "Police radio",
            "--library-select", "Beacon,credits", "--library-save-part", "node=siren1,name=B,credit=a, b", "--library-new-project", "Base,out/p.upfit",
            "--library-dialog", "save-part", "--library-undo-redo", "--tab", "library",
        ])
        .unwrap();
        assert_eq!(a.library.as_deref(), Some(std::path::Path::new("target/x/lib")));
        assert_eq!(a.library_insert, ["Beacon,bone=roof", "Police radio"]);
        assert_eq!(a.library_select.as_deref(), Some("Beacon,credits"));
        assert!(a.library_undo_redo);
        let (base, out) = a.library_new_project.as_deref().unwrap().rsplit_once(',').unwrap();
        assert_eq!((base, out), ("Base", "out/p.upfit"));
        assert_eq!(parse_kv(a.library_save_part.as_deref().unwrap()).last().unwrap().1, "a, b");
    }

    #[test]
    fn siren_summary_ranges() {
        let m = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert_eq!(siren_summary(&m(&[("siren1", "siren5"), ("siren2", "siren6"), ("siren3", "siren7")])).unwrap(), "siren1–3 → siren5–7");
        assert_eq!(siren_summary(&m(&[("siren1", "siren3")])).unwrap(), "siren1 → siren3");
        assert_eq!(siren_summary(&[]), None);
    }

    #[test]
    fn credit_flag_chips() {
        let mut c = Credits { author: "A".into(), credit_line: "by A".into(), terms: vec![LicenseTerm::PermissionRequired], ..Default::default() };
        assert_eq!(credit_flags(&c), (false, true));
        c.permission_obtained = "2026-12-17".into();
        assert_eq!(credit_flags(&c), (false, false));
        c.credit_line.clear();
        assert_eq!(credit_flags(&c), (true, false));
    }
}
