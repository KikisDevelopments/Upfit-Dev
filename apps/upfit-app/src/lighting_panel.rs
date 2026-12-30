//! Lighting tab: the project's carcols siren setting + light setting, siren pattern
//! playback and the light-ID preview in the viewport, and the siren numbering tool.
//!
//! Data: `upfit.carcols.sirens` / `upfit.carcols.lights` document properties (JSON of
//! `upfit_meta::carcols::{SirenSetting, LightSetting}`), `upfit.siren_limit` (20 | 32). Every change
//! is a `SceneEdit::SetSceneProp` through `State::apply_edit` (undo stack + project journal; drags
//! merge into one step). Siren row N drives bone `sirenN`.
//!
//! Viewport preview (`renderer/lights.rs`): `vehicle_lightsemissive` triangles re-drawn per channel
//! (vertex light ID, or the siren row of the `sirenN` bone above the geometry) + coronas at the
//! siren bones; playback time -> step at `sequencerBpm x timeMultiplier`.

use std::collections::BTreeSet;
use std::time::Instant;

use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use glam::{Mat4, Vec3};
use upfit_meta::carcols::{self, LightSetting, SirenLight, SirenSetting, VehicleCorona, VehicleLight};
use upfit_scene::edit::SceneEdit;

use crate::app::State;
use crate::renderer::{LightVertex, LIGHT_CHANNELS, LIGHT_SIRENS, SIREN_BASE};
use crate::{siren_cast, siren_motion};
use crate::siren_tools::{self, Order, LIGHTS_PROP, LIMIT_PROP, SIRENS_PROP};
use upfit_export::bone_budget;
use upfit_meta::siren_limit::{SirenLimit, SIREN_LIMITS};
use upfit_meta::stock_cars;
use crate::theme::{BG_RAISED, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::theme::{card, chip, section};

#[allow(non_snake_case)]

fn RED() -> Color32 {

    crate::theme::error_or(Color32::from_rgb(0xE5, 0x48, 0x4D))

}
#[allow(non_snake_case)]
fn GREEN() -> Color32 {
    if crate::theme::depth() {
        return TEXT_DIM();
    }
    crate::theme::fit(Color32::from_rgb(0x3F, 0xB9, 0x8A))
}
#[allow(non_snake_case)]
fn WARN() -> Color32 {
    if crate::theme::depth() {
        return ORANGE();
    }
    crate::theme::fit(Color32::from_rgb(0xF5, 0xB3, 0x3C))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Sub {
    #[default]
    Sirens,
    Lights,
    Numbering,
}

/// Light-preview toggles (bit per light ID).
pub const TOGGLES: [(&str, &str, &[u8]); 11] = [
    ("head", "Headlights", &[1, 2]),
    ("tail", "Tail lights", &[3, 4]),
    ("brake", "Brake", &[9, 10, 11]),
    ("indicator_l", "Indicator L", &[5, 7]),
    ("indicator_r", "Indicator R", &[6, 8]),
    ("reverse", "Reverse", &[12, 13]),
    ("extra1", "Extralight 1", &[14]),
    ("extra2", "Extralight 2", &[15]),
    ("extra3", "Extralight 3", &[16]),
    ("extra4", "Extralight 4", &[17]),
    ("taxi", "Taxi", &[18]),
];

/// Halo and glow discs around lit lenses, a choice of the view. The lens itself is as bright in all three.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Glow {
    Off,
    Low,
    #[default]
    Normal,
}

impl Glow {
    pub const ALL: [(Glow, &str, &str); 3] = [(Glow::Off, "off", "Off"), (Glow::Low, "low", "Low"), (Glow::Normal, "normal", "Normal")];

    pub fn strength(self) -> f32 {
        match self {
            Glow::Off => 0.0,
            Glow::Low => 0.4,
            Glow::Normal => 1.0,
        }
    }
}

pub struct LightingUi {
    pub sub: Sub,
    /// Selected siren rows (0-based).
    pub sel: BTreeSet<usize>,
    pub expanded: BTreeSet<usize>,
    pub clipboard: Option<SirenLight>,
    /// Viewport preview on (siren playback + light toggles).
    pub preview: bool,
    pub playing: bool,
    /// see [`advance`]
    carry: f64,
    /// Sirens switched on (playback started / scrubbed / `--siren-play`): siren rows and the
    /// head/tail sequencers light only then, as in game.
    pub sirens_on: bool,
    pub time: f32,
    last_tick: Option<Instant>,
    /// Enabled light-preview toggles (names from [`TOGGLES`]); ID 0 ("always on") is lit too.
    pub toggles: BTreeSet<&'static str>,
    pub always_on: bool,
    /// Cached parse of the document's siren / light setting (source text, value).
    sirens: Option<(String, SirenSetting)>,
    lights: Option<(String, LightSetting)>,
    /// Why the siren setting was not deleted, and the setting it is about.
    not_deleted: Option<(String, String)>,
    /// Bone budget of the open model: what it was counted for, the result, how long it took.
    budget: Option<((u64, u64, usize), bone_budget::BoneBudget, f64)>,
    budget_runs: usize,
    /// Sirens whose meshes cannot light up, as a line for the tab, and what it was counted for.
    dark: Option<((u64, u64, usize), Option<String>)>,
    /// Emissive geometry key (doc revision, visibility hash) + per-vertex channel source.
    geom_key: u64,
    pub geom_tris: usize,
    /// Per siren number - 1: the node of its bone, and how far its lens reaches from there (as modelled).
    siren_nodes: Vec<Option<(usize, f32)>>,
    /// What the last frame showed of each siren that has a bone.
    pub motion: Vec<siren_motion::Shown>,
    /// What the last frame cast on the car and the ground.
    pub cast: siren_cast::Frame,
    /// View > Light preview > Ground under the car, Darker view.
    pub ground: bool,
    pub dusk: bool,
    /// View > Light preview > Glow
    pub glow: Glow,
    /// View > Light preview > Stage view while the pattern plays, and whether this frame shows it
    pub stage: bool,
    pub stage_on: bool,
    /// `--siren-stage hold`
    pub stage_hold: bool,
    pub preset: usize,
    /// The car it was picked by (model name), and what is typed in the list of cars.
    pub preset_car: Option<&'static str>,
    pub car_search: String,
    pub light_preset: usize,
    pub carcols_out: String,
    /// Siren pattern grid tab state.
    pub grid: crate::siren_grid_ui::GridUi,
    /// The BPM control.
    pub speed: crate::siren_speed::SpeedUi,
    pub tools: crate::light_tools::LightTools,
    /// Show the classic per-row strip list on the Siren setting page.
    pub show_list: bool,
    /// Add-on preview state: (siren numbers flashing per pattern, steady on); None =
    /// every row follows its pattern.
    pub siren_mask: Option<(BTreeSet<u32>, BTreeSet<u32>)>,
}

impl Default for LightingUi {
    fn default() -> Self {
        LightingUi {
            sub: Sub::Sirens,
            sel: BTreeSet::new(),
            expanded: BTreeSet::new(),
            clipboard: None,
            preview: false,
            playing: false,
            carry: 0.0,
            sirens_on: false,
            time: 0.0,
            last_tick: None,
            toggles: BTreeSet::new(),
            always_on: false,
            sirens: None,
            lights: None,
            not_deleted: None,
            budget: None,
            budget_runs: 0,
            dark: None,
            geom_key: 0,
            geom_tris: 0,
            siren_nodes: vec![],
            motion: vec![],
            cast: Default::default(),
            ground: true,
            dusk: true,
            glow: Glow::default(),
            stage: true,
            stage_on: false,
            stage_hold: false,
            preset: 13,
            preset_car: Some("police"),
            car_search: String::new(),
            light_preset: 1,
            carcols_out: String::new(),
            grid: Default::default(),
            speed: Default::default(),
            tools: Default::default(),
            show_list: false,
            siren_mask: None,
        }
    }
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// The siren limit of the open model.
fn limit_of(st: &State) -> SirenLimit {
    doc(st).map(siren_tools::limit).unwrap_or_default()
}

fn first_up(t: &str) -> String {
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// How many bones the car has, and how many more sirens fit. Counting builds the skeleton of
/// the export, so it is done again only for another model or after an edit.
/// `one_row`: cut off at the end instead of wrapped; pointing at it shows all of it.
fn bone_line(st: &mut State, ui: &mut egui::Ui, one_row: bool) {
    let Some(s) = st.scene.as_ref() else { return };
    let Some(d) = s.doc.as_ref() else { return };
    let key = (st.history.revision, s.load_ms.to_bits(), d.nodes.len());
    if st.lighting.budget.as_ref().is_none_or(|b| b.0 != key) {
        let t = Instant::now();
        let b = bone_budget::bone_budget(d);
        st.lighting.budget_runs += 1;
        st.lighting.budget = Some((key, b, t.elapsed().as_secs_f64() * 1000.0));
    }
    let Some((_, b, ms)) = &st.lighting.budget else { return };
    let line = b.line();
    crate::ui_script::shown("bones", &line);
    crate::ui_script::shown("bones counted", &format!("{} times, last {ms:.2} ms", st.lighting.budget_runs));
    let c = if b.over() > 0 { RED() } else { TEXT_DIM() };
    let label = egui::Label::new(RichText::new(line).size(crate::theme::pt(11.5)).color(c));
    let r = ui.add(if one_row { label.truncate() } else { label.wrap() });
    r.on_hover_text(format!("All bones count together: doors, wheels, extras, sirens. {}.", first_up(bone_budget::SOURCE)));
}

/// Names the sirens whose meshes cannot light up. Counted again after an edit only.
fn dark_note(st: &mut State, ui: &mut egui::Ui) {
    let Some(s) = st.scene.as_ref() else { return };
    let Some(d) = s.doc.as_ref() else { return };
    let key = (st.history.revision, s.load_ms.to_bits(), d.nodes.len());
    if st.lighting.dark.as_ref().is_none_or(|x| x.0 != key) {
        st.lighting.dark = Some((key, siren_tools::dark_line(&siren_tools::dark_sirens(d))));
    }
    if let Some((_, Some(line))) = &st.lighting.dark {
        crate::ui_script::shown("dark sirens", line);
        ui.add(egui::Label::new(RichText::new(line).size(crate::theme::pt(11.5)).color(WARN())).wrap());
    }
}

/// Says that the directions are still those of a game setting. One line, the rest in its tool tip: the
/// controls below must stay in sight.
pub fn preset_note(st: &State, ui: &mut egui::Ui, s: &SirenSetting) -> bool {
    let bones: Vec<u32> = (1..).zip(&st.lighting.siren_nodes).filter(|(_, n)| n.is_some()).map(|(i, _)| i).collect();
    let Some(line) = siren_tools::preset_line(s, &bones) else { return false };
    crate::ui_script::shown("preset directions", &line);
    ui.add(egui::Label::new(RichText::new(&line).size(crate::theme::pt(11.5)).color(TEXT_DIM())).truncate()).on_hover_text(format!("{line} Set the direction of each light under the pattern grid or in its row here."));
    true
}

/// What a stock setting needs to fit.
pub fn fit_hint(ui: &mut egui::Ui) {
    crate::ui_script::shown("stock hint", &stock_cars::FIT_HINT);
    ui.add(egui::Label::new(RichText::new(stock_cars::FIT_HINT).size(crate::theme::pt(11.5)).color(TEXT_DIM())).truncate()).on_hover_text(stock_cars::FIT_HINT);
}

/// Pick one of the game's siren settings by the car that has it, and the button that takes it over. The
/// same in the Lighting tab and in the Siren pattern tab without a setting; `tag` tells them apart for scripts.
pub fn stock_picker(st: &mut State, ui: &mut egui::Ui, tag: &str) {
    let l = &st.lighting;
    let sel = match l.preset_car.and_then(stock_cars::by_model) {
        Some(c) => c.label(),
        None => presets().0.iter().find(|s| s.id as usize == l.preset).map(preset_label).unwrap_or_default(),
    };
    crate::ui_script::shown(&format!("{tag}stock car"), &sel);
    let r = egui::ComboBox::from_id_salt("siren_preset").selected_text(sel).width(250.0).height(420.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show_ui(ui, |ui| {
        ui.set_min_width(330.0);
        let r = ui.add(egui::TextEdit::singleline(&mut st.lighting.car_search).hint_text("Search a car").desired_width(f32::INFINITY));
        crate::ui_script::probe("stock_search", r.rect);
        let typed = st.lighting.car_search.clone();
        let (mut pick, mut shown) = (None, 0);
        for g in stock_cars::Group::ALL {
            let mut cars = stock_cars::STOCK_CARS.iter().filter(|c| c.group == g && c.matches(&typed)).peekable();
            if cars.peek().is_some() {
                crate::theme::sub(ui, g.label());
            }
            for c in cars {
                shown += 1;
                let r = ui.selectable_label(st.lighting.preset_car == Some(c.model), c.label());
                crate::ui_script::probe(&format!("stock_{}", c.model), r.rect);
                let from = if c.update.is_empty() { String::new() } else { format!("Came with {}. ", c.update) };
                let name = presets().0.iter().find(|s| s.id == c.setting).map_or("", |s| s.name.as_str());
                if r.on_hover_text(format!("{from}Uses the game's siren setting {} ({name}).", c.setting)).clicked() {
                    pick = Some((c.setting, Some(c.model)));
                }
            }
        }
        // settings that no car has stay within reach
        let free: Vec<_> = presets().0.iter().filter(|s| !stock_cars::STOCK_CARS.iter().any(|c| c.setting == s.id) && format!("{} {}", s.id, s.name).to_lowercase().contains(&typed.to_lowercase())).collect();
        if !free.is_empty() {
            crate::theme::sub(ui, "Settings no car uses");
        }
        for s in free {
            shown += 1;
            let r = ui.selectable_label(st.lighting.preset_car.is_none() && st.lighting.preset == s.id as usize, format!("{} {}", s.id, s.name));
            crate::ui_script::probe(&format!("stock_setting_{}", s.id), r.rect);
            if r.clicked() {
                pick = Some((s.id, None));
            }
        }
        if shown == 0 {
            ui.label(RichText::new("No car of that name").color(TEXT_DIM()));
        }
        crate::ui_script::shown("stock rows", &shown);
        if let Some((id, car)) = pick {
            st.lighting.preset = id as usize;
            st.lighting.preset_car = car;
            st.lighting.car_search.clear();
            ui.close();
        }
        // library presets next to the vanilla ones (picking one opens the preview)
        crate::presets_ui::lighting_combo_rows(st, ui);
    });
    crate::ui_script::probe_in(ui, &format!("{tag}stock_cars"), r.response.rect);
    r.response.on_hover_text(stock_cars::FIT_HINT);
    let r = ui.button("Use this game setting");
    crate::ui_script::probe_in(ui, &format!("{tag}stock_use"), r.rect);
    if r.on_hover_text(format!("Take over the siren setting of this car, with an id of this model's own. One undo step.\n{}", stock_cars::FIT_HINT)).clicked() {
        if let Some(s) = siren_from_preset(st, st.lighting.preset as u32) {
            set_sirens(st, &s, None);
        }
    }
}

/// The document's siren setting (cached parse).
pub fn sirens(st: &mut State) -> Option<SirenSetting> {
    let Some(cur) = doc(st)?.prop(SIRENS_PROP).map(str::to_string) else {
        st.lighting.sirens = None;
        return None;
    };
    if st.lighting.sirens.as_ref().map(|c| c.0 != cur).unwrap_or(true) {
        let v: SirenSetting = serde_json::from_str(&cur).ok()?;
        st.lighting.sirens = Some((cur, v));
    }
    st.lighting.sirens.as_ref().map(|c| c.1.clone())
}

pub fn lights(st: &mut State) -> Option<LightSetting> {
    let cur = doc(st)?.prop(LIGHTS_PROP)?.to_string();
    if st.lighting.lights.as_ref().map(|c| c.0 != cur).unwrap_or(true) {
        let v: LightSetting = serde_json::from_str(&cur).ok()?;
        st.lighting.lights = Some((cur, v));
    }
    st.lighting.lights.as_ref().map(|c| c.1.clone())
}

fn prop_edit(st: &State, key: &str, to: Option<String>) -> Option<SceneEdit> {
    let from = doc(st)?.prop(key).map(str::to_string);
    (from != to).then(|| SceneEdit::SetSceneProp { key: key.into(), from, to })
}

/// Replace the siren setting (one undo step; `merge` collapses drags).
pub fn set_sirens(st: &mut State, s: &SirenSetting, merge: Option<String>) -> bool {
    let Some(e) = prop_edit(st, SIRENS_PROP, Some(serde_json::to_string(s).expect("siren json"))) else { return false };
    st.apply_edit(e, merge)
}

/// What a package gives the car once its siren setting is deleted, as the end of "A package now ...".
/// `Err` = why it is not deleted: the car's own files would bring the setting back, because its
/// carvariations.meta still points to it (a project that has no record of what the import handed to
/// this tab). Asked of the package itself, so it cannot say something else than the export does.
fn after_delete(d: &upfit_scene::Scene, model: &str) -> Result<String, String> {
    use upfit_export::{own_metas::PROP_CARCOLS, package};
    use upfit_meta::template::{CARCOLS, CARVARIATIONS};
    let props: Vec<(String, String)> = d.props.iter().filter(|p| p.0 != SIRENS_PROP).cloned().collect();
    let mut o = package::PackageOptions::new("unused", model);
    o.apply_scene_props(&props);
    let texts = package::data_texts(&o);
    let text = |f: &str| texts.iter().find(|t| t.0 == f).map(|t| t.1.as_str()).unwrap_or_default();
    let ids = |t: &str| carcols::CarcolsFile::parse(t).map(|f| package::setting_ids(&f, "Sirens")).unwrap_or_default();
    let id = upfit_meta::carvariations::CarVariationsMeta::parse(text(CARVARIATIONS)).ok().and_then(|c| c.variation(c.find(&o.name)?)).map_or(0, |v| v.siren_settings);
    if id == 0 {
        Ok("has no siren setting for this car: its emergency lights stay dark".into())
    } else if ids(d.prop(PROP_CARCOLS).unwrap_or_default()).contains(&id) {
        Err(format!("Not deleted: the car's carvariations.meta still points to siren setting {id}, and the carcols.meta that came with the car has it, so a package would bring the old setting back. Set sirenSettings to 0 in the Meta tab (Variations) first."))
    } else if ids(text(CARCOLS)).contains(&id) {
        Ok("gives the car a copy of the stock police car's siren setting".into())
    } else {
        Ok(format!("points the car at the game's own siren setting {id}"))
    }
}

/// Delete the project's siren setting: one undo step. A project has one at most, and may have none.
pub fn delete_sirens(st: &mut State) {
    let model = model_name(st);
    let Some(d) = doc(st).filter(|d| d.prop(SIRENS_PROP).is_some()) else { return };
    let now = d.prop(SIRENS_PROP).unwrap_or_default().to_string();
    match after_delete(d, &model) {
        Ok(then) => {
            let Some(e) = prop_edit(st, SIRENS_PROP, None) else { return };
            if st.apply_edit(SceneEdit::Batch { label: "Delete siren setting".into(), edits: vec![e] }, None) {
                st.lighting.sel.clear();
                st.status = format!("Siren setting deleted; Undo brings it back. A package now {then}.");
            }
        }
        Err(why) => {
            st.status = why.clone();
            st.lighting.not_deleted = Some((now, why));
        }
    }
}

pub fn set_lights(st: &mut State, l: &LightSetting, merge: Option<String>) -> bool {
    let Some(e) = prop_edit(st, LIGHTS_PROP, Some(serde_json::to_string(l).expect("light json"))) else { return false };
    st.apply_edit(e, merge)
}

fn presets() -> &'static (Vec<SirenSetting>, Vec<LightSetting>) {
    static P: std::sync::OnceLock<(Vec<SirenSetting>, Vec<LightSetting>)> = std::sync::OnceLock::new();
    P.get_or_init(carcols::vanilla_presets)
}

fn preset_label(s: &SirenSetting) -> String {
    let users = carcols::VANILLA_SIREN_USERS.iter().find(|(i, _)| *i == s.id).map(|(_, u)| *u).unwrap_or("-");
    format!("{:>2} {} ({users})", s.id, s.name)
}

/// Model name used for the package ids (file stem, lowercase alphanumerics).
pub fn model_name(st: &State) -> String {
    let n: String = st
        .scene
        .as_ref()
        .and_then(|s| s.path.file_stem().map(|x| x.to_string_lossy().to_ascii_lowercase()))
        .unwrap_or_else(|| "vehicle".into())
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    n.trim_end_matches(".upfit").to_string()
}

/// A new project siren setting from vanilla preset `id` (id = package id for this model).
pub fn siren_from_preset(st: &State, id: u32) -> Option<SirenSetting> {
    let mut s = presets().0.iter().find(|s| s.id == id)?.clone();
    let limit = doc(st).map(siren_tools::siren_limit).unwrap_or(20);
    let ids = carcols::package_ids(&model_name(st), limit_of(st).adjuster());
    s.name = format!("{} (from vanilla {} {})", model_name(st), id, s.name);
    s.id = ids.siren;
    s.resize(s.sirens.len().max(limit));
    Some(s)
}

pub fn light_from_preset(st: &State, id: u32) -> Option<LightSetting> {
    let mut l = presets().1.iter().find(|l| l.id == id)?.clone();
    let ids = carcols::package_ids(&model_name(st), false);
    l.name = model_name(st);
    l.id = ids.light;
    Some(l)
}

/// A blank siren setting for this model (limit rows, every pattern empty).
pub fn blank_setting(st: &State) -> SirenSetting {
    let limit = doc(st).map(siren_tools::siren_limit).unwrap_or(20);
    let ids = carcols::package_ids(&model_name(st), limit_of(st).adjuster());
    let mut s = SirenSetting { id: ids.siren, name: model_name(st), ..Default::default() };
    s.resize(limit);
    for r in &mut s.sirens {
        r.flashiness.sequencer = 0;
    }
    s
}

/// Play / pause the siren playback (viewport preview + sirens on).
pub fn toggle_play(st: &mut State) {
    st.lighting.playing = !st.lighting.playing;
    st.lighting.preview = true;
    st.lighting.sirens_on = true;
    st.lighting.last_tick = None;
    st.viewport_dirty = true;
}

// ------------------------------------------------------------------------------ colours

fn argb_to_c32(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn c32_to_argb(c: Color32, a: u8) -> u32 {
    (a as u32) << 24 | (c.r() as u32) << 16 | (c.g() as u32) << 8 | c.b() as u32
}

fn lin(v: u8) -> f32 {
    let v = v as f32 / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn argb_lin(c: u32) -> [f32; 3] {
    [lin((c >> 16) as u8), lin((c >> 8) as u8), lin(c as u8)]
}

// ------------------------------------------------------------------------------ widgets

/// 32-step sequencer strip. Click toggles a step, drag paints the value of the first step.
/// Returns the new sequencer when changed (and whether this is a continuing drag).
fn bit_strip(ui: &mut egui::Ui, id: egui::Id, seq: u32, on: Color32, cell: f32, playhead: Option<usize>) -> Option<u32> {
    let h = cell * 1.45;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(cell * 32.0 + 3.0 * 3.0, h), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let x_of = |k: usize| rect.left() + k as f32 * cell + (k / 8) as f32 * 3.0;
    for k in 0..32 {
        let r = Rect::from_min_size(Pos2::new(x_of(k) + 0.5, rect.top() + 1.0), Vec2::new(cell - 1.5, h - 2.0));
        let lit = carcols::seq_bit(seq, k);
        let fill = if lit { on } else { crate::theme::INK() };
        painter.rect_filled(r, crate::theme::rad(2), fill);
        if playhead == Some(k) {
            painter.rect_stroke(r.expand(0.5), crate::theme::rad(2), Stroke::new(1.5, crate::theme::STRONG()), egui::StrokeKind::Outside);
        }
    }
    let step_at = |p: Pos2| -> Option<usize> { (0..32).find(|&k| p.x >= x_of(k) && p.x < x_of(k) + cell) };
    let paint_id = id.with("paint");
    let mut out = None;
    if resp.drag_started() || resp.clicked() {
        if let Some(k) = resp.interact_pointer_pos().and_then(step_at) {
            let v = !carcols::seq_bit(seq, k);
            ui.data_mut(|d| d.insert_temp(paint_id, v));
            out = Some(carcols::seq_set(seq, k, v));
        }
    } else if resp.dragged() {
        if let (Some(k), Some(v)) = (resp.interact_pointer_pos().and_then(step_at), ui.data(|d| d.get_temp::<bool>(paint_id))) {
            if carcols::seq_bit(seq, k) != v {
                out = Some(carcols::seq_set(seq, k, v));
            }
        }
    }
    resp.on_hover_text(format!("{}\n{} (decimal)\nclick = toggle a step, drag = paint", carcols::seq_to_bits(seq), seq));
    out
}

fn drag_f(ui: &mut egui::Ui, label: &str, v: &mut f32, speed: f64, range: std::ops::RangeInclusive<f32>, tip: &str) -> bool {
    ui.label(RichText::new(label).color(TEXT_DIM()));
    ui.add(egui::DragValue::new(v).speed(speed).range(range).max_decimals(4)).on_hover_text(tip).changed()
}

fn drag_u8(ui: &mut egui::Ui, label: &str, v: &mut u8, tip: &str) -> bool {
    ui.label(RichText::new(label).color(TEXT_DIM()));
    ui.add(egui::DragValue::new(v).speed(0.1).range(0..=255)).on_hover_text(tip).changed()
}

fn color_edit(ui: &mut egui::Ui, argb: &mut u32) -> bool {
    let mut c = argb_to_c32(*argb);
    let a = (*argb >> 24) as u8;
    if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque).changed() {
        *argb = c32_to_argb(c, a);
        return true;
    }
    false
}

// ------------------------------------------------------------------------------ panel

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    if doc(st).is_none() {
        ui.label(RichText::new("Open a model or project to edit lighting.").color(TEXT_FAINT()));
        return;
    }
    ui.horizontal(|ui| {
        for (s, l) in [(Sub::Sirens, "Siren setting"), (Sub::Lights, "Light setting"), (Sub::Numbering, "Siren bones")] {
            if ui.selectable_label(st.lighting.sub == s, l).clicked() {
                st.lighting.sub = s;
            }
        }
    });
    // any light, sirens or not
    crate::light_tools::brightness_ui(st, ui);
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("lighting_scroll").show(ui, |ui| match st.lighting.sub {
        Sub::Sirens => sirens_ui(st, ui),
        Sub::Lights => lights_ui(st, ui),
        Sub::Numbering => numbering_ui(st, ui),
    });
}

/// The playback slider: a new time only when the user moved it. Its number is shortened for reading
/// only: with `max_decimals` egui wrote the shortened time back in every frame, and the
/// pattern ran 14 to 20 % too fast while the tab was open (measured with vsync on).
fn scrub(ui: &mut egui::Ui, time: f32, period: f32) -> Option<f32> {
    let mut t = time;
    let r = ui.add(egui::Slider::new(&mut t, 0.0..=period).text("s").custom_formatter(|v, _| format!("{v:.2}")));
    crate::ui_script::probe("lighting_scrub", r.rect);
    (r.on_hover_text("Scrub the playback time").changed() && t != time).then_some(t)
}

/// The playback time after `dt` more seconds. `carry` keeps what an f32 cannot hold: without it short
/// frames are rounded away once the pattern has been playing for long.
pub fn advance(time: f32, carry: &mut f64, dt: f64) -> f32 {
    let want = time as f64 + *carry + dt;
    let t = want as f32;
    *carry = want - t as f64;
    t
}

fn playback_ui(st: &mut State, ui: &mut egui::Ui, s: Option<&SirenSetting>) {
    let (bpm, tm) = s.map(|s| (s.sequencer_bpm, s.time_multiplier)).unwrap_or((220, 1.0));
    let bps = carcols::beats_per_second(bpm, tm).max(1e-3);
    let period = 32.0 / bps;
    ui.horizontal_wrapped(|ui| {
        let r = crate::siren_grid_ui::play_button(ui, st.lighting.playing, false);
        if r.on_hover_text("Play the pattern in the views (sirens + head/tail sequencers)").clicked() {
            toggle_play(st);
        }
        if ui.button("Step 1").on_hover_text("Back to step 1").clicked() {
            st.lighting.time = 0.0;
            st.viewport_dirty = true;
        }
        if ui.checkbox(&mut st.lighting.preview, "Show lights in the views").changed() {
            st.viewport_dirty = true;
        }
        if ui.checkbox(&mut st.lighting.sirens_on, "Sirens on").on_hover_text("Siren rows and the head/tail sequencers light only while the sirens are on. The view follows the car's siren settings: direction, rotation, size and glow of each light. A lens lights up in the colour of its own texture, the siren's colour is that of the glow and of the cast light. Lights with Light on also cast their colour on the car and on a plain ground, without shadows; the view gets darker for it (View > Light preview). It is an approximation; paused, a rotating light stands where its turn begins.").changed() {
            st.lighting.preview |= st.lighting.sirens_on;
            st.viewport_dirty = true;
        }
        let (step, _) = carcols::step_at(st.lighting.time, bpm, tm);
        ui.label(RichText::new(format!("Step {} of 32", step + 1)).color(TEXT_DIM()));
    });
    if let Some(t) = scrub(ui, st.lighting.time % period, period) {
        st.lighting.time = t;
        st.lighting.preview = true;
        st.lighting.sirens_on = true;
        st.viewport_dirty = true;
    }
}

fn sirens_ui(st: &mut State, ui: &mut egui::Ui) {
    let cur = sirens(st);
    let limit = doc(st).map(siren_tools::siren_limit).unwrap_or(20);
    // ---- presets / create
    // the tab above already says "Siren setting"
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            stock_picker(st, ui, "");
            if cur.is_some() {
                let r = ui.button("Delete");
                crate::ui_script::probe_in(ui, "siren_delete", r.rect);
                if r.on_hover_text("Delete the project's siren setting. One undo step.").clicked() {
                    delete_sirens(st);
                }
            }
            if cur.is_none() && ui.button("Blank").clicked() {
                let s = blank_setting(st);
                set_sirens(st, &s, None);
            }
        });
        if let Some((_, why)) = st.lighting.not_deleted.as_ref().filter(|n| doc(st).and_then(|d| d.prop(SIRENS_PROP)) == Some(n.0.as_str())) {
            crate::ui_script::shown("siren not deleted", why);
            ui.add(egui::Label::new(RichText::new(why).size(crate::theme::pt(11.5)).color(WARN())).wrap());
        }
        crate::presets_ui::entry(st, ui, crate::presets_ui::EntryCtx::Lighting);
        let mut beside = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Siren limit").color(TEXT_DIM()));
            // a larger limit of a newer Upfit is none of these: a click is the only thing that replaces it
            let newer = doc(st).and_then(upfit_library::sirens::limit_note);
            for l in SIREN_LIMITS.iter().map(|l| *l as usize) {
                let on = newer.is_none() && limit == l;
                let r = ui.radio(on, format!("{l}"));
                crate::ui_script::probe(&format!("siren_limit_{l}"), r.rect);
                crate::ui_script::shown(&format!("limit {l}"), &on);
                let tip = if l > SirenLimit::GAME.rows() as usize { format!("SirenSetting Limit Adjuster installed: siren1..siren{l}, siren ids up to 65535") } else { format!("Vanilla: siren1..siren{l}, siren ids 0..255") };
                if r.on_hover_text(tip).clicked() && !on {
                    set_limit(st, l);
                }
            }
            // on this row where there is space: a row more pushes the controls of the selected siren out of
            // the visible part in the Siren pattern workspace
            beside = ui.available_width() >= 400.0;
            if beside {
                bone_line(st, ui, true);
            }
        });
        if let Some(n) = doc(st).and_then(upfit_library::sirens::limit_note) {
            let n = first_up(&n);
            crate::ui_script::shown("limit note", &n);
            ui.add(egui::Label::new(RichText::new(n).size(crate::theme::pt(11.5)).color(WARN())).wrap());
        }
        if !beside {
            bone_line(st, ui, false);
        }
        dark_note(st, ui);
        // only while no siren is selected: a row more would push the controls of the selected one out of sight, and the
        // Siren pattern tab says it all the time
        if st.lighting.sel.is_empty() {
            // that line says what the hint says, about the setting in use
            if !cur.as_ref().is_some_and(|s| preset_note(st, ui, s)) {
                fit_hint(ui);
            }
        }
    });
    let Some(mut s) = cur else {
        ui.label(RichText::new("No siren setting in this project yet.").color(TEXT_FAINT()));
        return;
    };
    let orig = s.clone();
    {
        use crate::ui_script::shown;
        shown("siren name", &s.name);
        shown("siren id", &s.id);
        shown("siren bpm", &s.sequencer_bpm);
        shown("siren rows", &s.sirens.len());
        for (k, r) in s.sirens.iter().enumerate().take(2) {
            shown(&format!("siren row{}", k + 1), &format!("{} {:08X}", carcols::seq_to_bits(r.flashiness.sequencer), r.color));
        }
    }
    let mut merge: Option<String> = None;
    let mut changed = false;
    // ---- header
    card(ui, |ui| {
        // one row where there is space: the controls of the selected siren must stay in sight below
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Name").color(TEXT_DIM()));
            let mut name = s.name.clone();
            let w = (ui.clip_rect().right() - ui.cursor().left() - 260.0).clamp(90.0, 180.0);
            if ui.add_sized([w, 23.0], egui::TextEdit::singleline(&mut name)).changed() {
                s.name = name;
                changed = true;
                merge = Some("siren-name".into());
            }
            ui.label(RichText::new("Id").color(TEXT_DIM()));
            let max = if limit_of(st).adjuster() { 65535 } else { 255 };
            if ui.add(egui::DragValue::new(&mut s.id).range(0..=max)).on_hover_text("carvariations <sirenSettings value> of this model. The game's own cars use 0 to 20; ids above 255 wrap without the limit adjuster.").changed() {
                changed = true;
                merge = Some("siren-id".into());
            }
            if ui.small_button("auto").on_hover_text("An id made from the model name: the same name always gets the same id").clicked() {
                s.id = carcols::package_ids(&model_name(st), limit_of(st).adjuster()).siren;
                changed = true;
            }
            ui.label(RichText::new("Time x").color(TEXT_DIM()));
            if ui.add(egui::DragValue::new(&mut s.time_multiplier).range(0.0..=10.0).speed(0.01)).on_hover_text("timeMultiplier: multiplies the BPM (vanilla 0.5..1)").changed() {
                changed = true;
                merge = Some("siren-tm".into());
            }
        });
        // the same control as beside Play in the Siren pattern tab
        ui.horizontal_wrapped(|ui| {
            if let Some((v, m)) = crate::siren_speed::row(ui, &mut st.lighting.speed, s.sequencer_bpm, "panel", None) {
                s.sequencer_bpm = v;
                changed = true;
                merge = Some(m);
            }
        });
        egui::CollapsingHeader::new(RichText::new("Environment light (cast light of all sirens)").color(TEXT_DIM())).id_salt("siren_env").show(ui, |ui| {
            egui::Grid::new("siren_env_g").num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
                changed |= drag_f(ui, "Falloff max", &mut s.light_falloff_max, 0.1, 0.0..=500.0, "lightFalloffMax: how far the light reaches, in metres (vanilla 2.6..15)");
                changed |= drag_f(ui, "Falloff exp", &mut s.light_falloff_exponent, 0.1, 0.0..=500.0, "lightFalloffExponent: a larger number makes the light dimmer further away (vanilla 8..32)");
                ui.end_row();
                changed |= drag_f(ui, "Inner cone", &mut s.light_inner_cone_angle, 0.1, 0.0..=180.0, "lightInnerConeAngle, degrees: the bright middle of a spot light");
                changed |= drag_f(ui, "Outer cone", &mut s.light_outer_cone_angle, 0.1, 0.0..=180.0, "lightOuterConeAngle, degrees: the soft edge of a spot light");
                ui.end_row();
                changed |= drag_f(ui, "Offset", &mut s.light_offset, 0.01, -10.0..=10.0, "lightOffset: moves the source of a spot light away from the siren (vanilla 0 or 2). Only used while Spot light is on");
                ui.label(RichText::new("Texture").color(TEXT_DIM()));
                let mut t = s.texture_name.clone();
                if ui.add(egui::TextEdit::singleline(&mut t).desired_width(150.0)).changed() {
                    s.texture_name = t;
                    changed = true;
                }
                ui.end_row();
            });
            if ui.checkbox(&mut s.use_real_lights, "useRealLights (head/tail sequencers drive the real lamps)").changed() {
                changed = true;
            }
            if changed && merge.is_none() {
                merge = Some("siren-env".into());
            }
        });
    });
    // ---- playback
    section(ui, "Playback");
    card(ui, |ui| playback_ui(st, ui, Some(&s)));
    let (step, _) = carcols::step_at(st.lighting.time, s.sequencer_bpm, s.time_multiplier);
    let ph = st.lighting.preview.then_some(step);
    // ---- head / tail
    section(ui, "Headlights and tail lights");
    card(ui, |ui| {
        let rows: [(&str, u32, u8); 4] = [
            ("Head L", s.left_head_light, s.left_head_light_multiples),
            ("Head R", s.right_head_light, s.right_head_light_multiples),
            ("Tail L", s.left_tail_light, s.left_tail_light_multiples),
            ("Tail R", s.right_tail_light, s.right_tail_light_multiples),
        ];
        for (k, (label, seq, mult)) in rows.into_iter().enumerate() {
            ui.horizontal(|ui| {
                ui.add_sized([46.0, 16.0], egui::Label::new(RichText::new(label).color(TEXT_DIM())));
                let col = if k < 2 { crate::theme::fit(Color32::from_rgb(0xF4, 0xEE, 0xC8)) } else { crate::theme::fit(Color32::from_rgb(0xE5, 0x48, 0x4D)) };
                let cell = ((ui.available_width() - 60.0 - 9.0) / 32.0).clamp(4.0, 13.0);
                if let Some(n) = bit_strip(ui, ui.make_persistent_id(("ht", k)), seq, col, cell, ph) {
                    match k {
                        0 => s.left_head_light = n,
                        1 => s.right_head_light = n,
                        2 => s.left_tail_light = n,
                        _ => s.right_tail_light = n,
                    }
                    changed = true;
                    merge = Some(format!("ht-{k}"));
                }
                let mut m = mult;
                if ui.add(egui::DragValue::new(&mut m).range(0..=16).prefix("x")).on_hover_text("Multiples: flashes per beat").changed() {
                    match k {
                        0 => s.left_head_light_multiples = m,
                        1 => s.right_head_light_multiples = m,
                        2 => s.left_tail_light_multiples = m,
                        _ => s.right_tail_light_multiples = m,
                    }
                    changed = true;
                }
            });
        }
    });
    // ---- pattern grid + selected sirens (inspector)
    let gcx = crate::siren_grid_ui::context(st);
    section(ui, "Pattern");
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if let Some(cx) = &gcx {
                let mut all: Vec<String> = cx.attention.rows.iter().map(|(r, v)| format!("siren {}: {}", r + 1, v.join("; "))).collect();
                all.extend(cx.attention.global.iter().cloned());
                if !cx.attention.ready() {
                    crate::icons::show(ui, "status.warning", 16.0, WARN());
                }
                ui.label(RichText::new(if cx.attention.ready() { "Ready to export".to_string() } else { cx.attention.headline() }).color(TEXT()));
                if !all.is_empty() {
                    ui.label(RichText::new("(why?)").color(TEXT_DIM())).on_hover_text(all.join("\n"));
                }
            }
            if ui.button("Open pattern grid").on_hover_text("Siren pattern tab (bottom dock): columns = sirens left -> right, rows = the 32 steps").clicked() {
                st.props_tab_request = Some(crate::app::Tab::SirenGrid);
            }
            if ui.button("Focus").on_hover_text("Pattern grid fills the window (Tab / Esc to leave)").clicked() {
                st.lighting.grid.focus = true;
            }
        });
    });
    let order: Vec<usize> = gcx.as_ref().map(|c| c.cols.clone()).unwrap_or_else(|| (0..s.sirens.len()).collect());
    let mut picked: Vec<usize> = order.iter().copied().filter(|r| st.lighting.sel.contains(r)).collect();
    picked.extend(st.lighting.sel.iter().copied().filter(|r| !order.contains(r) && *r < s.sirens.len()));
    section(ui, &format!("Selected sirens ({})", picked.len()));
    if crate::light_tools::siren_menus(ui, &mut st.lighting.tools, &mut s, &picked) {
        changed = true;
    }
    if picked.is_empty() {
        ui.label(RichText::new("Click a column in the pattern grid, or a siren bone in a view or the Scene tree, to edit its details here.").size(crate::theme::pt(11.5)).color(TEXT_FAINT()));
    }
    let flip = gcx.as_ref().map(|c| c.layout.flip).unwrap_or(false);
    let bone_names: Vec<Option<String>> = (0..s.sirens.len()).map(|r| gcx.as_ref().and_then(|c| c.bone.get(r).copied().flatten()).and_then(|n| doc(st).map(|d| d.nodes[n].name.clone()))).collect();
    for (k, &i) in picked.iter().enumerate().take(8) {
        let attn = gcx.as_ref().and_then(|c| c.attention.rows.get(&i).cloned());
        let ch = card(ui, |ui| {
            let mut ch = false;
            let r = &mut s.sirens[i];
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Siren {}", i + 1)).strong().color(TEXT()));
                match &bone_names[i] {
                    Some(b) => ui.label(RichText::new(format!("bone {b}")).size(crate::theme::pt(11.0)).color(TEXT_DIM())),
                    None => ui.label(RichText::new("no bone on model").size(crate::theme::pt(11.0)).color(WARN())),
                };
                ch |= color_edit(ui, &mut r.color);
                let flags = |ui: &mut egui::Ui, v: &mut bool, t: &str, tip: &str| {
                    let resp = ui.add(egui::Button::selectable(*v, RichText::new(t).size(crate::theme::pt(10.5)).monospace())).on_hover_text(tip);
                    if resp.clicked() {
                        *v = !*v;
                    }
                    resp.clicked()
                };
                ch |= flags(ui, &mut r.flash, "F", "flash: follow the flashiness sequencer");
                ch |= flags(ui, &mut r.rotate, "R", "rotate: rotator (rotation sequencer + speed)");
                ch |= flags(ui, &mut r.light, "L", "light: casts environment light");
            });
            if let Some(a) = &attn {
                for x in a {
                    ui.label(RichText::new(format!("⚠ {x}")).size(crate::theme::pt(11.0)).color(WARN()));
                }
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("Faces").color(TEXT_DIM())).on_hover_text("Top view, front up. Writes flashiness.delta (rotation.delta for pure rotators): 0 front, 90 left/driver, -90 right, 180 rear");
                ui.spacing_mut().item_spacing.x = 2.0;
                let d = crate::siren_grid::facing(r);
                let (di, exact) = crate::siren_grid::nearest_direction(d);
                for (k, dir) in crate::siren_grid::DIRECTIONS.iter().enumerate() {
                    if crate::siren_grid_ui::arrow_button(ui, dir.2, k == di && exact, flip).on_hover_text(format!("{} ({:.0}°)", dir.1, dir.2)).clicked() {
                        crate::siren_grid::set_facing(r, dir.2.to_radians());
                        ch = true;
                    }
                }
                ui.add_space(4.0);
                ui.label(RichText::new(format!("{}{:.0}°", if exact { "" } else { "≈ " }, d.to_degrees())).size(crate::theme::pt(11.0)).color(if exact { TEXT_DIM() } else { WARN() }));
            });
            let open = k == 0 || st.lighting.expanded.contains(&i);
            egui::CollapsingHeader::new(RichText::new("Intensity, corona, flashiness, rotation, light group, scale").color(TEXT_DIM())).id_salt(("insp", i)).default_open(open).show(ui, |ui| {
                ch |= siren_details(ui, i, r);
            });
            ch
        });
        if ch {
            changed = true;
            merge.get_or_insert_with(|| format!("siren-row-{i}"));
        }
    }
    if picked.len() > 8 {
        ui.label(RichText::new(format!("+{} more selected (details of the first 8 shown)", picked.len() - 8)).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
    }
    ui.add_space(6.0);
    ui.checkbox(&mut st.lighting.show_list, "Classic row list (one 32-step strip per siren)").on_hover_text("The pre-grid editor: per-row strips, row tools, mirror L<->R");
    if st.lighting.show_list {
    // ---- tools for selected rows
    section(ui, &format!("Sirens ({} rows, {} selected)", s.sirens.len(), st.lighting.sel.len()));
    let bones = doc(st).map(siren_tools::siren_bones).unwrap_or_default();
    let positions: Vec<(u32, Vec3)> = bones.iter().filter(|b| b.canonical).map(|b| (b.number, b.pos)).collect();
    let space = doc(st).map(|d| d.space).unwrap_or_default();
    let sel: Vec<usize> = st.lighting.sel.iter().copied().filter(|&i| i < s.sirens.len()).collect();
    ui.horizontal_wrapped(|ui| {
        let any = !sel.is_empty();
        if ui.small_button("All").clicked() {
            st.lighting.sel = (0..s.sirens.len()).collect();
        }
        if ui.small_button("None").clicked() {
            st.lighting.sel.clear();
        }
        ui.separator();
        if ui.add_enabled(any, egui::Button::new("Copy").small()).on_hover_text("Copy the first selected siren (all settings)").clicked() {
            st.lighting.clipboard = sel.first().map(|&i| s.sirens[i].clone());
        }
        let has_clip = st.lighting.clipboard.is_some();
        if ui.add_enabled(any && has_clip, egui::Button::new("Paste pattern").small()).on_hover_text("Flash + rotation sequencers and multiples onto the selection").clicked() {
            let c = st.lighting.clipboard.clone().unwrap();
            for &i in &sel {
                let r = &mut s.sirens[i];
                r.flashiness.sequencer = c.flashiness.sequencer;
                r.flashiness.multiples = c.flashiness.multiples;
                r.rotation.sequencer = c.rotation.sequencer;
                r.rotation.multiples = c.rotation.multiples;
            }
            changed = true;
        }
        if ui.add_enabled(any && has_clip, egui::Button::new("Paste all").small()).on_hover_text("Every setting of the copied siren onto the selection").clicked() {
            let c = st.lighting.clipboard.clone().unwrap();
            for &i in &sel {
                s.sirens[i] = c.clone();
            }
            changed = true;
        }
        ui.separator();
        let pat = |f: &dyn Fn(u32) -> u32, s: &mut SirenSetting| {
            for &i in &sel {
                let r = &mut s.sirens[i];
                if !r.flash && r.rotate {
                    r.rotation.sequencer = f(r.rotation.sequencer);
                } else {
                    r.flashiness.sequencer = f(r.flashiness.sequencer);
                }
            }
        };
        if ui.add_enabled(any, egui::Button::new("Shift earlier").small()).on_hover_text("Pattern one step earlier").clicked() {
            pat(&|q| carcols::seq_shift(q, -1), &mut s);
            changed = true;
        }
        if ui.add_enabled(any, egui::Button::new("Shift later").small()).on_hover_text("Pattern one step later").clicked() {
            pat(&|q| carcols::seq_shift(q, 1), &mut s);
            changed = true;
        }
        if ui.add_enabled(any, egui::Button::new("Invert").small()).on_hover_text("On <-> off (wig-wag partner)").clicked() {
            pat(&|q| !q, &mut s);
            changed = true;
        }
        if ui.add_enabled(any, egui::Button::new("Reverse").small()).on_hover_text("Step 1 <-> step 32").clicked() {
            pat(&carcols::seq_reverse, &mut s);
            changed = true;
        }
        if ui.add_enabled(any, egui::Button::new("Clear").small()).clicked() {
            pat(&|_| 0, &mut s);
            changed = true;
        }
        if ui.add_enabled(any, egui::Button::new("Steady").small()).clicked() {
            pat(&|_| u32::MAX, &mut s);
            changed = true;
        }
        ui.separator();
        let mirror_tip = "Copy the selected sirens onto the siren bone mirrored across the car (left <-> right): same settings, direction (delta) mirrored";
        if ui.add_enabled(any && !positions.is_empty(), egui::Button::new("Mirror L↔R").small()).on_hover_text(mirror_tip).clicked() {
            let n = mirror_rows(&mut s, &sel, &positions, space, false);
            st.status = format!("Mirrored {n} siren(s) to the other side");
            changed |= n > 0;
        }
        if ui.add_enabled(any && !positions.is_empty(), egui::Button::new("Mirror alternating").small()).on_hover_text("As Mirror, with the pattern inverted on the other side (wig-wag)").clicked() {
            let n = mirror_rows(&mut s, &sel, &positions, space, true);
            st.status = format!("Mirrored {n} siren(s) (alternating)");
            changed |= n > 0;
        }
    });
    // ---- rows
    let cell = 10.0;
    for i in 0..s.sirens.len() {
        let n = i + 1;
        let has_bone = positions.iter().any(|(k, _)| *k as usize == n);
        let over = n > limit;
        let row_changed = card_row(ui, |ui| {
            let mut ch = false;
            ui.horizontal(|ui| {
                let mut on = st.lighting.sel.contains(&i);
                if ui.checkbox(&mut on, "").changed() {
                    if on {
                        st.lighting.sel.insert(i);
                    } else {
                        st.lighting.sel.remove(&i);
                    }
                }
                let col = if over { RED() } else if has_bone { TEXT() } else { TEXT_FAINT() };
                let lbl = ui.add_sized([30.0, 16.0], egui::Label::new(RichText::new(format!("{n}")).monospace().color(col)).sense(Sense::click()));
                lbl.on_hover_text(if over {
                    format!("row {n} > siren limit {limit}")
                } else if has_bone {
                    format!("drives bone siren{n}")
                } else {
                    format!("no bone siren{n} in the model: this row lights nothing")
                });
                let r = &mut s.sirens[i];
                ch |= color_edit(ui, &mut r.color);
                let rc = argb_to_c32(r.color);
                let flags = |ui: &mut egui::Ui, v: &mut bool, t: &str, tip: &str| {
                    let resp = ui.add(egui::Button::selectable(*v, RichText::new(t).size(crate::theme::pt(10.5)).monospace())).on_hover_text(tip);
                    if resp.clicked() {
                        *v = !*v;
                        true
                    } else {
                        false
                    }
                };
                ch |= flags(ui, &mut r.flash, "F", "flash: follow the flashiness sequencer");
                ch |= flags(ui, &mut r.rotate, "R", "rotate: rotator (rotation sequencer + speed)");
                ch |= flags(ui, &mut r.light, "L", "light: casts environment light");
                let open = st.lighting.expanded.contains(&i);
                if ui.small_button(if open { "▾" } else { "▸" }).on_hover_text("Corona, rotation, flashiness, light group, scale").clicked() {
                    if open {
                        st.lighting.expanded.remove(&i);
                    } else {
                        st.lighting.expanded.insert(i);
                    }
                }
                // the strip takes what is left after the flags (L used to clip at 1920x1080)
                let (seq, rot) = if !r.flash && r.rotate { (r.rotation.sequencer, true) } else { (r.flashiness.sequencer, false) };
                let cell = ((ui.available_width() - 9.0 - 6.0) / 32.0).clamp(3.0, cell);
                if let Some(nq) = bit_strip(ui, ui.make_persistent_id(("siren", i)), seq, rc, cell, ph) {
                    if rot {
                        r.rotation.sequencer = nq;
                    } else {
                        r.flashiness.sequencer = nq;
                    }
                    ch = true;
                }
            });
            if st.lighting.expanded.contains(&i) {
                ch |= siren_details(ui, i, &mut s.sirens[i]);
            }
            ch
        });
        if row_changed {
            changed = true;
            merge.get_or_insert_with(|| format!("siren-row-{i}"));
        }
    }
    } // classic row list
    if changed && s != orig {
        set_sirens(st, &s, merge);
    }
}

fn card_row(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> bool) -> bool {
    egui::Frame::new().fill(BG_RAISED()).corner_radius(crate::theme::rad(4)).inner_margin(egui::Margin::symmetric(4, 2)).show(ui, f).inner
}

/// Tips of Speed and Multiples: of the Rotation block, else of the Flashiness block. Numbers: modding-forum guide 18,
/// where BPM / 100 x 16 equals the synced behaviour. LiveLights calls `multiples` turns per step.
fn motion_tips(rotation: bool) -> [&'static str; 2] {
    if rotation {
        [
            "Used only while Sync to BPM is off. One turn then takes 9.6 seconds divided by this number. BPM / 100 x 16 is one turn per beat, as with Sync to BPM on. For a slower turn, use Rotator speed: it sets the fitting pattern too",
            "Turns per beat",
        ]
    } else {
        ["Used only while Sync to BPM is off. One flash then takes 9.6 seconds divided by this number. BPM / 100 x 16 is one flash per beat, as with Sync to BPM on", "Flashes per beat"]
    }
}

fn motion_ui(ui: &mut egui::Ui, id: &str, m: &mut carcols::SirenMotion, rotation: bool) -> bool {
    let [speed_tip, multiples_tip] = motion_tips(rotation);
    let mut ch = false;
    egui::Grid::new(id).num_columns(6).spacing([6.0, 3.0]).show(ui, |ui| {
        let mut deg = m.delta.to_degrees();
        ui.label(RichText::new("Delta °").color(TEXT_DIM()));
        if ui.add(egui::DragValue::new(&mut deg).speed(1.0).range(-360.0..=360.0).max_decimals(2)).on_hover_text("Direction (stored in radians): 0 front, 90 left/driver, -90 right, 180 rear").changed() {
            m.delta = deg.to_radians();
            ch = true;
        }
        let mut sdeg = m.start.to_degrees();
        ui.label(RichText::new("Start °").color(TEXT_DIM()));
        if ui.add(egui::DragValue::new(&mut sdeg).speed(1.0).range(-720.0..=720.0).max_decimals(2)).changed() {
            m.start = sdeg.to_radians();
            ch = true;
        }
        ch |= drag_f(ui, "Speed", &mut m.speed, 0.05, 0.0..=1000.0, speed_tip);
        ui.end_row();
        ch |= drag_u8(ui, "Multiples", &mut m.multiples, multiples_tip);
        ui.label("");
        ch |= ui.checkbox(&mut m.direction, "Direction").changed();
        ch |= ui.checkbox(&mut m.sync_to_bpm, "Sync to BPM").changed();
        ui.end_row();
    });
    ui.label(RichText::new(format!("sequencer {} = {}", carcols::seq_to_bits(m.sequencer), m.sequencer)).monospace().size(crate::theme::pt(10.0)).color(TEXT_FAINT()));
    ch
}

fn siren_details(ui: &mut egui::Ui, i: usize, r: &mut SirenLight) -> bool {
    let mut ch = false;
    ui.indent(("siren_det", i), |ui| {
        egui::Grid::new(("siren_det_g", i)).num_columns(6).spacing([6.0, 3.0]).show(ui, |ui| {
            ch |= drag_f(ui, "Intensity", &mut r.intensity, 0.01, 0.0..=100.0, "intensity (vanilla 0.5..4)");
            ch |= drag_u8(ui, "Light group", &mut r.light_group, "lightGroup (vanilla 0, 1, 3)");
            ch |= drag_u8(ui, "Scale factor", &mut r.scale_factor, "scaleFactor: how many times the lens grows when the light is on. Model it that much smaller: half size for 2 (used while Scale is on)");
            ui.end_row();
            ch |= ui.checkbox(&mut r.scale, "Scale").changed();
            ch |= ui.checkbox(&mut r.spot_light, "Spot light").on_hover_text("On: the light is cast as a cone, with the angles of the environment light. Off: over the whole half in front of the light").changed();
            ch |= ui.checkbox(&mut r.cast_shadows, "Cast shadows").on_hover_text("The view does not draw these shadows").changed();
            ui.end_row();
        });
        ui.label(RichText::new("Corona").color(TEXT_DIM()));
        egui::Grid::new(("siren_cor", i)).num_columns(6).spacing([6.0, 3.0]).show(ui, |ui| {
            ch |= drag_f(ui, "Intensity", &mut r.corona.intensity, 0.1, 0.0..=1000.0, "corona intensity (vanilla 1..50)");
            ch |= drag_f(ui, "Size", &mut r.corona.size, 0.01, 0.0..=50.0, "corona size (vanilla 0.1..7.55)");
            ch |= drag_f(ui, "Pull", &mut r.corona.pull, 0.01, 0.0..=10.0, "how far the corona is pulled toward the camera / visible through meshes (vanilla 0..0.2)");
            ui.end_row();
            ch |= ui.checkbox(&mut r.corona.face_camera, "Face camera").on_hover_text("On: the glow is seen from every side. Off: only from the side the light faces").changed();
            ui.end_row();
        });
        ui.label(RichText::new("Flashiness").color(TEXT_DIM()));
        ch |= motion_ui(ui, &format!("flash_{i}"), &mut r.flashiness, false);
        ui.label(RichText::new("Rotation").color(TEXT_DIM()));
        ch |= motion_ui(ui, &format!("rot_{i}"), &mut r.rotation, true);
    });
    ch
}

/// Copy selected rows to the rows of their mirrored bones. Returns the number of rows written.
fn mirror_rows(s: &mut SirenSetting, sel: &[usize], positions: &[(u32, Vec3)], space: upfit_scene::Space, alternate: bool) -> usize {
    let (left, _) = siren_tools::axes(space);
    let mut n = 0;
    for &i in sel {
        let Some(&(_, p)) = positions.iter().find(|(k, _)| *k as usize == i + 1) else { continue };
        let m = p - 2.0 * p.dot(left) * left;
        let Some(&(k, q)) = positions.iter().filter(|(k, _)| *k as usize != i + 1).min_by(|a, b| a.1.distance(m).partial_cmp(&b.1.distance(m)).unwrap_or(std::cmp::Ordering::Equal)) else { continue };
        let spread = positions.iter().map(|(_, x)| x.distance(p)).fold(0.0f32, f32::max).max(1e-3);
        if q.distance(m) > spread * 0.25 {
            continue; // no bone near the mirrored position
        }
        let j = k as usize - 1;
        if j >= s.sirens.len() || sel.contains(&j) && !alternate {
            continue;
        }
        let mut r = s.sirens[i].clone();
        r.flashiness.delta = -r.flashiness.delta;
        r.rotation.delta = -r.rotation.delta;
        if alternate {
            r.flashiness.sequencer = !r.flashiness.sequencer;
            r.rotation.sequencer = if r.rotate && !r.flash { !r.rotation.sequencer } else { r.rotation.sequencer };
        }
        s.sirens[j] = r;
        n += 1;
    }
    n
}

/// Change the siren limit (20 <-> 32) and the row count of the siren setting: one undo step.
/// Going down to 20 is refused while rows 21..32 hold a pattern.
pub fn set_limit(st: &mut State, limit: usize) {
    let mut edits = Vec::new();
    if let Some(e) = prop_edit(st, LIMIT_PROP, Some(limit.to_string())) {
        edits.push(e);
    }
    if let Some(mut s) = sirens(st) {
        if s.sirens.len() > limit {
            if s.sirens[limit..].iter().any(|r| r.flashiness.sequencer != 0 || (r.rotate && r.rotation.sequencer != 0)) {
                st.status = format!("Siren limit {limit}: rows {}..{} still hold patterns - clear them first", limit + 1, s.sirens.len());
                return;
            }
            s.sirens.truncate(limit);
        } else {
            s.resize(limit);
        }
        if let Some(e) = prop_edit(st, SIRENS_PROP, Some(serde_json::to_string(&s).expect("json"))) {
            edits.push(e);
        }
    }
    if !edits.is_empty() {
        st.apply_edit(SceneEdit::Batch { label: format!("Siren limit {limit}"), edits }, None);
    }
}

// ------------------------------------------------------------------------------ light setting

fn vlight_ui(ui: &mut egui::Ui, id: &str, l: &mut VehicleLight, van: Option<&VehicleLight>) -> bool {
    let mut ch = false;
    egui::Grid::new(id).num_columns(4).spacing([8.0, 3.0]).show(ui, |ui| {
        let hint = |f: Option<f32>| f.map(|v| format!("vanilla default: {}", carcols::fmt_f32(v))).unwrap_or_default();
        ch |= drag_f(ui, "Intensity", &mut l.intensity, 0.01, 0.0..=100.0, &hint(van.map(|v| v.intensity)));
        ch |= drag_f(ui, "Falloff max", &mut l.falloff_max, 0.1, 0.0..=500.0, &hint(van.map(|v| v.falloff_max)));
        ui.end_row();
        ch |= drag_f(ui, "Falloff exp", &mut l.falloff_exponent, 0.1, 0.0..=512.0, &hint(van.map(|v| v.falloff_exponent)));
        ch |= drag_f(ui, "Inner cone", &mut l.inner_cone_angle, 0.1, 0.0..=180.0, &hint(van.map(|v| v.inner_cone_angle)));
        ui.end_row();
        ch |= drag_f(ui, "Outer cone", &mut l.outer_cone_angle, 0.1, 0.0..=180.0, &hint(van.map(|v| v.outer_cone_angle)));
        ui.label(RichText::new("Colour").color(TEXT_DIM()));
        ch |= color_edit(ui, &mut l.color);
        ui.end_row();
        ui.label(RichText::new("Texture").color(TEXT_DIM()));
        let mut t = l.texture_name.clone();
        if ui.add(egui::TextEdit::singleline(&mut t).desired_width(170.0)).changed() {
            l.texture_name = t;
            ch = true;
        }
        ch |= ui.checkbox(&mut l.emmissive_boost, "Emissive boost").on_hover_text("emmissiveBoost in carcols.meta").changed();
        ch |= ui.checkbox(&mut l.mirror_texture, "Mirror texture").on_hover_text("mirrorTexture in carcols.meta").changed();
        ui.end_row();
    });
    if let Some(v) = van {
        if v != l && ui.small_button("Reset to vanilla").clicked() {
            *l = v.clone();
            ch = true;
        }
    }
    ch
}

fn corona_ui(ui: &mut egui::Ui, id: &str, c: &mut VehicleCorona, van: Option<&VehicleCorona>) -> bool {
    let mut ch = false;
    egui::Grid::new(id).num_columns(6).spacing([6.0, 3.0]).show(ui, |ui| {
        ch |= drag_f(ui, "Size", &mut c.size, 0.01, 0.0..=50.0, "");
        ch |= drag_f(ui, "Size far", &mut c.size_far, 0.01, 0.0..=50.0, "");
        ch |= drag_f(ui, "Z bias", &mut c.z_bias, 0.01, -5.0..=5.0, "");
        ui.end_row();
        ch |= drag_f(ui, "Intensity", &mut c.intensity, 0.01, 0.0..=100.0, "");
        ch |= drag_f(ui, "Int. far", &mut c.intensity_far, 0.01, 0.0..=100.0, "");
        ui.label(RichText::new("Colour").color(TEXT_DIM()));
        ch |= color_edit(ui, &mut c.color);
        ui.end_row();
        ch |= drag_u8(ui, "Coronas", &mut c.num_coronas, "numCoronas");
        ch |= drag_u8(ui, "Spacing", &mut c.dist_between_coronas, "distBetweenCoronas");
        ch |= drag_u8(ui, "Spacing far", &mut c.dist_between_coronas_far, "distBetweenCoronas_far");
        ui.end_row();
        ch |= drag_f(ui, "X rot", &mut c.x_rotation, 0.01, -10.0..=10.0, "");
        ch |= drag_f(ui, "Y rot", &mut c.y_rotation, 0.01, -10.0..=10.0, "");
        ch |= drag_f(ui, "Z rot", &mut c.z_rotation, 0.01, -10.0..=10.0, "");
        ui.end_row();
        ch |= ui.checkbox(&mut c.pull_corona_in, "pullCoronaIn").changed();
        ui.end_row();
    });
    if let Some(v) = van {
        if v != c && ui.small_button("Reset to vanilla").clicked() {
            *c = v.clone();
            ch = true;
        }
    }
    ch
}

fn toggles_ui(st: &mut State, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        if ui.selectable_label(st.lighting.always_on, "Always on (0)").clicked() {
            st.lighting.always_on = !st.lighting.always_on;
            st.lighting.preview = true;
            st.viewport_dirty = true;
        }
        for (key, label, ids) in TOGGLES {
            let on = st.lighting.toggles.contains(key);
            let tip = format!("Light IDs {}", ids.iter().map(|i| format!("{i} {}", crate::vertex_paint::LIGHT_ID_NAMES[*i as usize])).collect::<Vec<_>>().join(", "));
            if ui.selectable_label(on, label).on_hover_text(tip).clicked() {
                if on {
                    st.lighting.toggles.remove(key);
                } else {
                    st.lighting.toggles.insert(key);
                }
                st.lighting.preview = true;
                st.viewport_dirty = true;
            }
        }
    });
}

fn lights_ui(st: &mut State, ui: &mut egui::Ui) {
    section(ui, "Light preview (vehicle_lightsemissive vertices by light ID)");
    card(ui, |ui| {
        toggles_ui(st, ui);
        ui.horizontal(|ui| {
            if ui.checkbox(&mut st.lighting.preview, "Show lights in the views").changed() {
                st.viewport_dirty = true;
            }
            ui.label(RichText::new(format!("{} emissive triangles", st.lighting.geom_tris)).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
        });
    });
    let cur = lights(st);
    section(ui, "Light setting");
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let list = &presets().1;
            let lab = |l: &LightSetting| format!("{} {}", l.id, l.name);
            let sel = list.iter().find(|l| l.id as usize == st.lighting.light_preset).map(lab).unwrap_or_default();
            egui::ComboBox::from_id_salt("light_preset").selected_text(sel).width(200.0).show_ui(ui, |ui| {
                for l in list {
                    ui.selectable_value(&mut st.lighting.light_preset, l.id as usize, lab(l));
                }
            });
            if ui.button(if cur.is_some() { "Use this game setting" } else { "Create from preset" }).on_hover_text("Vanilla light settings used by emergency vehicles (1 = police/fbi, 0 = default)").clicked() {
                if let Some(l) = light_from_preset(st, st.lighting.light_preset as u32) {
                    set_lights(st, &l, None);
                }
            }
        });
    });
    let Some(mut l) = cur else {
        ui.label(RichText::new("No light setting in this project yet (carvariations then keeps lightSettings of the template).").color(TEXT_FAINT()));
        return;
    };
    let orig = l.clone();
    let van = presets().1.iter().find(|v| v.id == st.lighting.light_preset as u32).cloned();
    let mut changed = false;
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").color(TEXT_DIM()));
            let mut n = l.name.clone();
            if ui.add(egui::TextEdit::singleline(&mut n).desired_width(160.0)).changed() {
                l.name = n;
                changed = true;
            }
            ui.label(RichText::new("Id").color(TEXT_DIM()));
            changed |= ui.add(egui::DragValue::new(&mut l.id).range(0..=255)).on_hover_text("carvariations <lightSettings value> (0 to 255). The game's own cars use most ids up to 217; 218 to 247 are free.").changed();
            if ui.small_button("auto").on_hover_text("An id no car of the game uses, chosen from the model name").clicked() {
                l.id = carcols::package_ids(&model_name(st), false).light;
                changed = true;
            }
        });
    });
    for (block, label) in carcols::LIGHT_BLOCKS {
        egui::CollapsingHeader::new(RichText::new(label).color(TEXT())).id_salt(("lb", block)).default_open(block == "headLight").show(ui, |ui| {
            let v = van.as_ref().and_then(|v| v.light(block)).cloned();
            if let Some(x) = l.light_mut(block) {
                changed |= vlight_ui(ui, block, x, v.as_ref());
            }
        });
    }
    for (block, label) in carcols::CORONA_BLOCKS {
        egui::CollapsingHeader::new(RichText::new(label).color(TEXT_DIM())).id_salt(("cb", block)).show(ui, |ui| {
            let v = van.as_ref().and_then(|v| v.corona(block)).cloned();
            if let Some(x) = l.corona_mut(block) {
                changed |= corona_ui(ui, block, x, v.as_ref());
            }
        });
    }
    if changed && l != orig {
        set_lights(st, &l, Some("light-setting".into()));
    }
    export_ui(st, ui);
}

fn export_ui(st: &mut State, ui: &mut egui::Ui) {
    section(ui, "Package");
    card(ui, |ui| {
        let s = sirens(st);
        let l = lights(st);
        let ids = carcols::effective_ids(s.as_ref(), l.as_ref(), &model_name(st), limit_of(st).adjuster());
        ui.label(RichText::new(format!("carvariations: <sirenSettings value=\"{}\" /> <lightSettings value=\"{}\" />", ids.siren, ids.light)).monospace().size(crate::theme::pt(11.0)).color(TEXT_DIM()));
        for p in carcols::check_ids(ids, limit_of(st).adjuster()) {
            ui.label(RichText::new(p).size(crate::theme::pt(11.0)).color(WARN()));
        }
        ui.horizontal(|ui| {
            let path = if st.lighting.carcols_out.trim().is_empty() { crate::export_panel::default_out().join(model_name(st)).join("carcols.meta") } else { st.lighting.carcols_out.trim().into() };
            ui.add(egui::TextEdit::singleline(&mut st.lighting.carcols_out).hint_text(path.display().to_string()).desired_width(220.0));
            let r = ui.button("Write carcols.meta");
            crate::ui_script::probe("write_carcols", r.rect);
            if r.on_hover_text("Siren and light setting of this project as the carcols.meta of a package, with the ids above").clicked() {
                st.status = match write_carcols(st, &path) {
                    Ok(m) => m,
                    Err(e) => format!("carcols: {e}"),
                };
            }
        });
    });
}

/// Write the project's package `carcols.meta` (siren + light setting with their ids).
pub fn write_carcols(st: &mut State, path: &std::path::Path) -> anyhow::Result<String> {
    let s = sirens(st);
    let l = lights(st);
    if s.is_none() && l.is_none() {
        anyhow::bail!("the project has no siren or light setting");
    }
    let ssla = limit_of(st).adjuster();
    let ids = carcols::effective_ids(s.as_ref(), l.as_ref(), &model_name(st), ssla);
    // a car with its own carcols.meta keeps the rest of that file, as in a package
    let own = doc(st).filter(|d| d.prop(upfit_export::own_metas::PROP_CARCOLS).is_some()).and_then(|d| {
        let mut o = upfit_export::package::PackageOptions::new("unused", &model_name(st));
        o.apply_scene_props(&d.props);
        o.metadata.remove(upfit_meta::template::CARCOLS)
    });
    let text = own.unwrap_or_else(|| carcols::package_carcols(s.as_ref(), l.as_ref(), ids, None));
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, &text)?;
    Ok(format!("Wrote {} (siren id {}, light id {}, {} bytes)", path.display(), ids.siren, ids.light, text.len()))
}

// ------------------------------------------------------------------------------ numbering

fn numbering_ui(st: &mut State, ui: &mut egui::Ui) {
    let _ = sirens(st); // fill the cache for the row column
    let Some(d) = doc(st) else { return };
    let bones = siren_tools::siren_bones(d);
    let issues = siren_tools::issues(d);
    let limit = siren_tools::siren_limit(d);
    let (left, front) = siren_tools::axes(d.space);
    section(ui, &format!("Siren bones ({} of limit {limit})", bones.len()));
    bone_line(st, ui, false);
    let mut act: Option<Box<dyn FnOnce(&mut State)>> = None;
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if issues.is_empty() {
                chip(ui, if bones.is_empty() { "no siren bones" } else { "numbering OK" }, if bones.is_empty() { TEXT_FAINT() } else { GREEN() });
            }
            for is in &issues {
                chip(ui, &is.text(), if is.is_error() { RED() } else { WARN() });
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Renumber by position").on_hover_text("Front row first, each row left (driver) -> right; spelling fixed to sirenN; glass bones follow; carcols rows move with their bones. One undo step.").clicked() {
                act = Some(Box::new(|st: &mut State| renumber(st, Order::Position)));
            }
            if ui.button("Renumber mirror pairs").on_hover_text("Pairs front -> back, outer -> inner: left = odd, right = even (siren1/siren2 mirror each other)").clicked() {
                act = Some(Box::new(|st: &mut State| renumber(st, Order::MirrorPairs)));
            }
            if ui.add_enabled(st.selected.is_some(), egui::Button::new("Make siren from selected part")).on_hover_text("Adds the next sirenN dummy at the part's centre (under chassis) and puts the part under it").clicked() {
                let sel = st.selected;
                act = Some(Box::new(move |st: &mut State| {
                    if let Some(n) = sel {
                        let _ = make_siren(st, n);
                    }
                }));
            }
        });
        // number the selected lights in a chosen order + facing compass
        egui::CollapsingHeader::new(RichText::new("Number selected / face").size(crate::theme::pt(11.0))).id_salt("light_sirnum").default_open(false).show(ui, |ui| {
            crate::siren_number_ui::section(st, ui, "light_");
        });
        egui::Grid::new("siren_bones").num_columns(5).striped(true).spacing([10.0, 2.0]).show(ui, |ui| {
            for h in ["#", "bone", "side", "front", "row"] {
                ui.label(RichText::new(h).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            }
            ui.end_row();
            let rows = sirens_cached(st).map(|s| s.sirens.len()).unwrap_or(0);
            for b in &bones {
                let l = b.pos.dot(left);
                ui.label(RichText::new(format!("{}", b.number)).monospace());
                let col = if b.canonical { TEXT() } else { WARN() };
                if ui.add(egui::Label::new(RichText::new(&b.name).color(col)).sense(Sense::click())).clicked() {
                    let n = b.node;
                    act = Some(Box::new(move |st: &mut State| st.select(Some(n), true)));
                }
                ui.label(RichText::new(if l.abs() < 0.02 { "centre" } else if l > 0.0 { "left" } else { "right" }).color(TEXT_DIM()));
                ui.label(RichText::new(format!("{:.2}", b.pos.dot(front))).monospace().color(TEXT_DIM()));
                ui.label(RichText::new(if (b.number as usize) <= rows { "✓" } else { "-" }).color(if (b.number as usize) <= rows { GREEN() } else { TEXT_FAINT() }));
                ui.end_row();
            }
        });
    });
    if let Some(a) = act {
        a(st);
    }
}

fn sirens_cached(st: &State) -> Option<&SirenSetting> {
    doc(st)?.prop(SIRENS_PROP)?;
    st.lighting.sirens.as_ref().map(|c| &c.1)
}

pub fn renumber(st: &mut State, order: Order) {
    let Some(d) = doc(st) else { return };
    match siren_tools::renumber_edit(d, order) {
        Some((e, n)) => {
            if st.apply_edit(e, None) {
                st.status = format!("Renumbered sirens: {n} bone(s) renamed (one undo step)");
            }
        }
        None => st.status = "Siren numbering already in order".into(),
    }
}

fn over_limit(next: u32, limit: usize) -> String {
    let more = if limit < 32 { ", or set the limit to 32 if your players have the limit adjuster" } else { "" };
    format!("siren{next} is over the siren limit of {limit}. Remove a siren{more}.")
}

/// Add `siren<next>` at the centre of node `n`'s geometry (doc space) under `chassis` (or `n`'s
/// parent) and parent `n` to it, keeping its world transform. One undo step.
pub fn make_siren(st: &mut State, n: usize) -> Option<String> {
    let d = doc(st)?;
    let next = siren_tools::siren_bones(d).iter().map(|b| b.number).max().unwrap_or(0) + 1;
    let limit = siren_tools::siren_limit(d);
    if next as usize > limit {
        st.status = over_limit(next, limit);
        return None;
    }
    let name = format!("siren{next}");
    let world_n = d.world_transform(n);
    let centre = match d.nodes[n].mesh.map(|m| &d.meshes[m]) {
        Some(m) if !m.positions.is_empty() => {
            let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for p in &m.positions {
                let w = world_n.transform_point3(Vec3::from(*p));
                mn = mn.min(w);
                mx = mx.max(w);
            }
            (mn + mx) * 0.5
        }
        _ => world_n.w_axis.truncate(),
    };
    let parent = upfit_scene::edit_rig::find_by_name(d, "chassis").filter(|&c| c != n).or(d.nodes[n].parent);
    let pw = parent.map(|p| d.world_transform(p)).unwrap_or(Mat4::IDENTITY);
    let local = pw.inverse() * Mat4::from_translation(centre);
    let new_index = d.nodes.len();
    let add = upfit_scene::edit_rig::add_dummy(d, &name, parent, local);
    let cur = d.nodes[n].parent;
    let sibs: &Vec<usize> = match cur {
        Some(p) => &d.nodes[p].children,
        None => &d.roots,
    };
    let from_pos = sibs.iter().position(|&c| c == n)?;
    let dummy_world = pw * local;
    let to_local = dummy_world.inverse() * world_n;
    use upfit_scene::edit_rig::RigEdit;
    let e = SceneEdit::Batch {
        label: format!("Make {name} from {}", d.nodes[n].name),
        edits: vec![
            add,
            SceneEdit::Rig(Box::new(RigEdit::Reparent { node: n, from_parent: cur, from_pos, to_parent: Some(new_index), to_pos: 0 })),
            SceneEdit::Rig(Box::new(RigEdit::SetTransform { node: n, from: d.nodes[n].local, to: to_local })),
        ],
    };
    st.apply_edit(e, None).then_some(name)
}

/// Add `siren<next>` as a bare dummy at document position `pos` under `chassis` (the "Make
/// siren" path without a source node). One undo step; refused over the siren limit.
pub fn make_siren_at(st: &mut State, pos: Vec3) -> Option<String> {
    let d = doc(st)?;
    let next = siren_tools::siren_bones(d).iter().map(|b| b.number).max().unwrap_or(0) + 1;
    let limit = siren_tools::siren_limit(d);
    if next as usize > limit {
        st.status = over_limit(next, limit);
        return None;
    }
    let name = format!("siren{next}");
    let parent = upfit_scene::edit_rig::find_by_name(d, "chassis");
    let pw = parent.map(|p| d.world_transform(p)).unwrap_or(Mat4::IDENTITY);
    let local = pw.inverse() * Mat4::from_translation(pos);
    let add = upfit_scene::edit_rig::add_dummy(d, &name, parent, local);
    st.apply_edit(add, None).then_some(name)
}

/// `--siren-row n=12,y=roof,z=mid,width=1.2[,x=0][,segments=3][,gap=0.12]`: a synthetic row of
/// siren dummies (test rig for lightbar layouts). `y`: number or `roof[+-d]` (model top);
/// `z`: number or `mid|front|rear[+-d]` (document z of the model's centre / front / rear end).
pub fn siren_row(st: &mut State, spec: &str) -> Vec<String> {
    let mut log = Vec::new();
    let r = match crate::siren_grid::parse_row(spec) {
        Ok(r) => r,
        Err(e) => return vec![format!("--siren-row {spec}: {e}")],
    };
    let Some(scene) = st.scene.as_ref() else { return log };
    let (mn, mx) = (scene.min, scene.max);
    let space = doc(st).map(|d| d.space).unwrap_or_default();
    let (left, front) = siren_tools::axes(space);
    let kw = |v: &str, base: &dyn Fn(&str) -> Option<f32>| -> Option<f32> {
        if let Ok(x) = v.parse::<f32>() {
            return Some(x);
        }
        let split = v.find(['+', '-']).filter(|&i| i > 0);
        let (k, off) = match split {
            Some(i) => (&v[..i], v[i..].parse::<f32>().ok()?),
            None => (v, 0.0),
        };
        Some(base(k)? + off)
    };
    let y = kw(&r.y, &|k| (k == "roof" || k == "top").then_some(mx.y));
    let z = kw(&r.z, &|k| match k {
        "mid" | "centre" | "center" => Some((mn.z + mx.z) * 0.5),
        // front = the end of the model along the vehicle front axis
        "front" => Some(if front.z < 0.0 { mn.z } else { mx.z }),
        "rear" | "back" => Some(if front.z < 0.0 { mx.z } else { mn.z }),
        _ => None,
    });
    let (Some(y), Some(z)) = (y, z) else { return vec![format!("--siren-row {spec}: bad y/z")] };
    let lat = crate::siren_grid::row_laterals(&r);
    let mut made = Vec::new();
    for l in lat {
        let p = Vec3::new(0.0, y, z) + left * l;
        match make_siren_at(st, p) {
            Some(n) => made.push(n),
            None => {
                log.push(format!("--siren-row {spec}: stopped ({})", st.status));
                break;
            }
        }
    }
    log.push(format!("--siren-row {spec}: {} dummies at y {y:.3} z {z:.3} ({}) - model bounds {:.2?}..{:.2?}", made.len(), made.join(" "), mn, mx));
    log
}

// ------------------------------------------------------------------------------ viewport

/// Per frame: advance playback, rebuild the emissive geometry when the document/visibility
/// changed, push channel colours + coronas to the renderer.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    // a new speed carries on from the step the pattern is at
    if let Some(s) = sirens(st) {
        st.lighting.time *= st.lighting.speed.rescale(carcols::beats_per_second(s.sequencer_bpm, s.time_multiplier));
    }
    let active = st.lighting.preview && doc(st).is_some();
    st.lighting.stage_on = false;
    st.renderer.set_light_preview_active(active);
    if !active {
        st.lighting.last_tick = None;
        return;
    }
    if st.lighting.playing {
        let now = Instant::now();
        if let Some(t) = st.lighting.last_tick {
            let dt = (now - t).as_secs_f32();
            st.lighting.time = advance(st.lighting.time, &mut st.lighting.carry, (now - t).as_secs_f64());
            if let Some(s) = sirens(st) {
                let (step, _) = carcols::step_at(st.lighting.time, s.sequencer_bpm, s.time_multiplier);
                st.lighting.speed.count(step, dt);
            }
        }
        st.lighting.last_tick = Some(now);
        st.viewport_dirty = true;
        ctx.request_repaint();
    }
    rebuild_geometry(st);
    // a playing add-on pattern overrides the project's setting (preview only)
    let s = crate::addon_preview::siren_override(st).or_else(|| sirens(st));
    st.lighting.stage_on = s.is_some() && crate::siren_stage::wanted(st);
    let l = lights(st);
    let t = st.lighting.time;
    let mut ch = [[0.0f32; 4]; LIGHT_CHANNELS];
    // light IDs
    let col = |argb: u32, def: [f32; 3]| if argb >> 24 == 0 && argb & 0xFFFFFF == 0 { def } else { argb_lin(argb) };
    let head = l.as_ref().map(|l| col(l.head_light.color, [1.0, 0.95, 0.85])).unwrap_or([1.0, 0.95, 0.85]);
    let tail = l.as_ref().map(|l| col(l.tail_light.color, [1.0, 0.02, 0.01])).unwrap_or([1.0, 0.02, 0.01]);
    let ind = l.as_ref().map(|l| col(l.indicator.color, [1.0, 0.3, 0.0])).unwrap_or([1.0, 0.3, 0.0]);
    let rev = l.as_ref().map(|l| col(l.reversing_light.color, [1.0, 1.0, 1.0])).unwrap_or([1.0, 1.0, 1.0]);
    let id_col = |id: usize| -> [f32; 3] {
        match id {
            1 | 2 => head,
            3 | 4 | 9 | 10 | 11 => tail,
            5..=8 => ind,
            12 | 13 => rev,
            14..=17 => [0.95, 0.95, 1.0],
            18 => [1.0, 0.8, 0.2],
            _ => [1.0, 0.92, 0.8],
        }
    };
    for (id, c) in ch.iter_mut().enumerate().take(SIREN_BASE as usize) {
        let k = id_col(id);
        *c = [k[0], k[1], k[2], 0.0];
    }
    let mut lit = |id: usize, v: f32| ch[id][3] = ch[id][3].max(v);
    if st.lighting.always_on {
        lit(0, 0.6);
    }
    let blink = !st.lighting.playing || (t * 1.5).fract() < 0.5;
    for (key, _, ids) in TOGGLES {
        if st.lighting.toggles.contains(key) {
            let indicator = key.starts_with("indicator");
            if indicator && !blink {
                continue;
            }
            for &id in ids {
                let v = if matches!(id, 3 | 4) { 0.8 } else { 1.0 };
                lit(id as usize, v);
            }
        }
    }
    // siren head/tail sequencers flash the real lamps (IDs 1-4)
    let s = s.filter(|_| st.lighting.sirens_on);
    if let Some(s) = &s {
        let (bpm, tm) = (s.sequencer_bpm, s.time_multiplier);
        for (id, seq, m) in [(1, s.left_head_light, s.left_head_light_multiples), (2, s.right_head_light, s.right_head_light_multiples), (3, s.left_tail_light, s.left_tail_light_multiples), (4, s.right_tail_light, s.right_tail_light_multiples)] {
            if seq != 0 && carcols::seq_lit(seq, m, t, bpm, tm) {
                lit(id, 1.0);
            }
        }
    }
    // sirens (`siren_motion` has the rules)
    let mut coronas = Vec::new();
    let mut casts = Vec::new();
    let mut ground = None;
    let mut lenses = [siren_motion::Lens::default(); LIGHT_SIRENS];
    st.lighting.motion.clear();
    if let (Some(s), Some(scene)) = (&s, st.scene.as_ref()) {
        let car = ((scene.max - scene.min).length() * 0.5).max(0.1);
        let playing = st.lighting.playing;
        let mid = (scene.min + scene.max) * 0.5;
        ground = (st.lighting.ground || st.lighting.stage_on).then_some([mid.x, scene.min.y, mid.z, car * crate::siren_stage::FLOOR]);
        for (i, r) in s.sirens.iter().enumerate().take(LIGHT_SIRENS) {
            let c = argb_lin(r.color);
            let number = i as u32 + 1;
            let on = siren_motion::lit(st.lighting.siren_mask.as_ref(), number, r, t, s);
            ch[SIREN_BASE as usize + i] = [c[0], c[1], c[2], if on { siren_motion::lens_strength(r.intensity) } else { 0.0 }];
            let Some((node, reach)) = st.lighting.siren_nodes.get(i).copied().flatten() else { continue };
            let Some(n) = scene.nodes.get(node) else { continue };
            let lens = siren_motion::lens(r, n.world.w_axis.truncate(), on, playing, t, s);
            lenses[i] = lens;
            let shows = on && st.vis.get(node).copied().unwrap_or(true);
            let glow = shows.then(|| siren_motion::glow(r, &lens, car, c)).flatten().map(|g| siren_motion::beside_lens(g, reach));
            coronas.extend(glow);
            let cast = shows.then(|| siren_cast::cast(r, s, &lens, c)).flatten();
            casts.extend(cast.map(|l| (number, l)));
            st.lighting.motion.push(siren_motion::Shown { number, on, rotator: r.rotate, lens, reach, glow, cast: cast.map(|c| Vec3::from_slice(&c.dir[..3])), node });
        }
    }
    let radius = st.scene.as_ref().map(|s| ((s.max - s.min).length() * 0.5).max(0.1)).unwrap_or(1.0);
    if std::env::var_os("UPFIT_LIGHT_DEBUG").is_some() {
        let lit: Vec<usize> = (0..LIGHT_CHANNELS).filter(|&i| ch[i][3] > 0.0).collect();
        eprintln!("light preview: {} emissive tris, {} coronas, lit channels {lit:?}", st.lighting.geom_tris, coronas.len());
    }
    let wanted = casts.len();
    let shown = siren_cast::pick(casts, st.cam.eye(), siren_cast::MAX_CAST);
    let lamps = if s.is_some() && st.lighting.dusk && !st.lighting.stage_on { siren_cast::DUSK } else { 1.0 };
    st.renderer.set_light_glow(st.lighting.glow.strength());
    st.renderer.set_light_stage(st.lighting.stage_on);
    st.renderer.set_cast_light(&shown, ground, lamps);
    st.lighting.cast = siren_cast::Frame { shown, wanted, ground: ground.is_some(), lamps };
    st.renderer.set_light_state(&ch, s.is_some().then_some(&lenses), &coronas, 2.0e-5, radius * 0.01);
}

fn rebuild_geometry(st: &mut State) {
    use std::hash::{Hash, Hasher};
    let Some(scene) = st.scene.as_ref() else { return };
    let Some(d) = scene.doc.as_ref() else { return };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    st.history.revision.hash(&mut h);
    st.vis.hash(&mut h);
    scene.draws.len().hash(&mut h);
    scene.file_name.hash(&mut h);
    let key = h.finish() | 1;
    if key == st.lighting.geom_key {
        return;
    }
    // siren row of every doc node (nearest canonical sirenN ancestor-or-self)
    let mut siren_of: Vec<Option<u32>> = vec![None; d.nodes.len()];
    for i in 0..d.nodes.len() {
        let mut k = Some(i);
        while let Some(j) = k {
            if let Some((n, true)) = siren_tools::parse_siren(&d.nodes[j].name) {
                siren_of[i] = Some(n);
                break;
            }
            k = d.nodes[j].parent;
        }
    }
    let shader = |m: usize| -> String { d.materials.get(m).and_then(|m| m.shader.clone()).unwrap_or_default() };
    let mut nodes: Vec<Option<(usize, f32)>> = vec![None; LIGHT_SIRENS];
    for b in siren_tools::siren_bones(d).into_iter().filter(|b| b.canonical) {
        if let Some(n) = nodes.get_mut((b.number as usize).wrapping_sub(1)) {
            n.get_or_insert((b.node, 0.0));
        }
    }
    let mut lens_draws = vec![false; scene.draws.len()];
    // by material, so that each texture is bound once
    let mut by_mat: std::collections::BTreeMap<usize, Vec<LightVertex>> = Default::default();
    let mut eff_cache: std::collections::HashMap<usize, Vec<[u8; 4]>> = std::collections::HashMap::new();
    for (di, dr) in scene.draws.iter().enumerate() {
        if !st.vis.get(dr.node).copied().unwrap_or(false) {
            continue;
        }
        let Some((mi, si)) = dr.submesh else { continue };
        let Some(sub) = d.meshes.get(mi).and_then(|m| m.submeshes.get(si)) else { continue };
        let sh = shader(sub.material);
        let siren = siren_of.get(dr.node).copied().flatten().filter(|n| (1..=LIGHT_SIRENS as u32).contains(n));
        if !siren_tools::lights_up(&sh, siren.is_some()) {
            continue;
        }
        let Some(Some(vbase)) = scene.vbase.get(dr.node).copied() else { continue };
        let eff = eff_cache.entry(dr.node).or_insert_with(|| crate::vertex_paint::effective(d, dr.node));
        let tris = &scene.indices[dr.first_index as usize..(dr.first_index + dr.index_count) as usize];
        let mut bone = siren.and_then(|n| nodes[n as usize - 1].as_mut()).map(|(node, reach)| (scene.nodes[*node].world.w_axis.truncate(), reach));
        lens_draws[di] = true;
        let (has_tex, uv2) = scene.materials.get(dr.material).map_or((false, false), |m| (m.diffuse.is_some(), m.on_uv2));
        let verts = by_mat.entry(dr.material).or_default();
        for &v in tris {
            let Some(vx) = scene.vertices.get(v as usize) else { continue };
            let c = eff.get((v - vbase) as usize).copied().unwrap_or([255, 255, 255, 0]);
            let paint = siren_motion::painted_brightness(c);
            let channel = match siren {
                Some(n) => SIREN_BASE + n - 1,
                None => (c[3] as u32).min(SIREN_BASE - 1),
            };
            if let Some((at, reach)) = &mut bone {
                **reach = reach.max(at.distance(vx.pos.into()));
            }
            verts.push(LightVertex {
                pos: vx.pos,
                channel: channel.min(LIGHT_CHANNELS as u32 - 1),
                uv: if uv2 { vx.uv2 } else { vx.uv },
                color: [paint, paint, paint, if has_tex { 255 } else { 0 }],
            });
        }
    }
    let (mut verts, mut parts) = (Vec::new(), Vec::new());
    for (material, mut v) in by_mat {
        parts.push((material, verts.len() as u32, v.len() as u32));
        verts.append(&mut v);
    }
    st.lighting.geom_tris = verts.len() / 3;
    st.renderer.set_light_geometry(&verts, parts, lens_draws);
    st.lighting.siren_nodes = nodes;
    st.lighting.geom_key = key;
}

/// Viewport HUD: playback state + what is lit.
pub fn viewport_overlay(st: &mut State, ui: &mut egui::Ui, rect: Rect) {
    crate::ui_script::shown("stage", if st.lighting.stage_on { &"on" } else { &"off" });
    if !st.lighting.preview || doc(st).is_none() {
        return;
    }
    let s = crate::addon_preview::siren_override(st).or_else(|| sirens(st));
    let mut text = String::new();
    if let Some(s) = s.as_ref().filter(|_| st.lighting.sirens_on) {
        let (step, _) = carcols::step_at(st.lighting.time, s.sequencer_bpm, s.time_multiplier);
        let lit = s
            .sirens
            .iter()
            .enumerate()
            .filter(|(i, r)| siren_motion::lit(st.lighting.siren_mask.as_ref(), *i as u32 + 1, r, st.lighting.time, s))
            .count();
        text += &format!("{} {} BPM x{} · step {:>2}/32 · t {:.2} s · {lit} sirens lit", if st.lighting.playing { "Playing" } else { "Paused" }, s.sequencer_bpm, carcols::fmt_f32(s.time_multiplier), step + 1, st.lighting.time);
    }
    let on: Vec<&str> = TOGGLES.iter().filter(|t| st.lighting.toggles.contains(t.0)).map(|t| t.1).collect();
    if !on.is_empty() {
        if !text.is_empty() {
            text += "\n";
        }
        text += &format!("Light preview: {}", on.join(", "));
    }
    if text.is_empty() {
        text = "Light preview: no siren setting, no lights toggled".into();
    }
    let painter = ui.painter();
    let g = painter.layout(text, FontId::new(crate::theme::pt(11.5), crate::theme::bold()), crate::theme::STRONG(), 520.0);
    let br = Rect::from_min_size(Pos2::new(rect.left() + 58.0, rect.bottom() - g.size().y - 44.0), g.size() + Vec2::new(14.0, 8.0));
    painter.rect_filled(br, crate::theme::rad(4), crate::theme::float_bg(225));
    painter.rect_stroke(br, crate::theme::rad(4), Stroke::new(1.0, ORANGE().gamma_multiply(0.6)), egui::StrokeKind::Inside);
    painter.galley(br.min + Vec2::new(7.0, 4.0), g, crate::theme::STRONG());
}

/// Switch one group of lamps in the views on or off; the preview comes on with it.
fn toggle_light(st: &mut State, key: &'static str) {
    if !st.lighting.toggles.remove(key) {
        st.lighting.toggles.insert(key);
    }
    st.lighting.preview = true;
    st.viewport_dirty = true;
}

/// Commands `lights.*`: `lights.preview`, `lights.off`, or a key of [`TOGGLES`].
pub fn command(st: &mut State, id: &str) {
    match id {
        "lights.preview" => st.lighting.preview = !st.lighting.preview,
        "lights.off" => {
            st.lighting.toggles.clear();
            st.lighting.always_on = false;
            st.lighting.preview = false;
            st.lighting.playing = false;
            st.lighting.sirens_on = false;
        }
        "lights.indicators" => {
            let on = !(st.lighting.toggles.contains("indicator_l") && st.lighting.toggles.contains("indicator_r"));
            for k in ["indicator_l", "indicator_r"] {
                if on != st.lighting.toggles.contains(k) {
                    toggle_light(st, k);
                }
            }
        }
        _ => {
            if let Some(t) = TOGGLES.iter().find(|t| id.strip_prefix("lights.") == Some(t.0)) {
                toggle_light(st, t.0);
            }
        }
    }
    st.viewport_dirty = true;
}

/// View menu entry: which lamps are lit in the views (before, only the master switch
/// was here and the lamps were on the second page of the Lighting tab).
pub fn view_menu(st: &mut State, ui: &mut egui::Ui) {
    let on = st.lighting.preview;
    // stays open: one rarely wants to look at a single lamp
    let m = crate::menu::sub_open(ui, "tree.light", if on { "Light preview (on)" } else { "Light preview" }, |ui| {
        ui.set_min_width(190.0);
        let mut p = st.lighting.preview;
        let r = crate::menu::check(ui, "", &mut p, "Show lights in the views");
        crate::ui_script::probe("menu_lights_preview", r.rect);
        if crate::icons::tip(r, "lights.preview", None).changed() {
            command(st, "lights.preview");
        }
        for (key, label, tip, on) in [
            ("stage", "Stage view while the pattern plays", "While the siren pattern plays, the views show the car on a plain dark floor: no grid, axes, bone marks or selection colours. All of it is back when you pause, and while you edit in the view.", &mut st.lighting.stage),
            // what the light of the sirens falls on
            ("ground", "Ground under the car", "A plain ground while the sirens are on, so that their light falls on something. The stage view always has a floor.", &mut st.lighting.ground),
            ("dusk", "Darker view for sirens", "Turns the lamps of the view down while the sirens are on. In the bright view white paint hardly shows a colour. The stage view leaves the car as it is.", &mut st.lighting.dusk),
        ] {
            let r = crate::menu::check(ui, "", on, label);
            crate::ui_script::probe(&format!("menu_siren_{key}"), r.rect);
            if r.on_hover_text(tip).changed() {
                st.viewport_dirty = true;
            }
        }
        ui.horizontal(|ui| {
            ui.label("Glow around lit lenses");
            crate::ui_script::shown("glow", &format!("{:?}", st.lighting.glow));
            for (g, key, label) in Glow::ALL {
                let r = ui.selectable_label(st.lighting.glow == g, label);
                crate::ui_script::probe(&format!("menu_glow_{key}"), r.rect);
                if r.on_hover_text("How much a lit lens shines around itself in the views. The lens stays as bright. Off also hides the glow discs of the sirens.").clicked() {
                    st.lighting.glow = g;
                    st.viewport_dirty = true;
                }
            }
        });
        ui.separator();
        for (key, label, ids) in TOGGLES {
            let mut v = st.lighting.toggles.contains(key);
            let r = crate::menu::check(ui, "", &mut v, label);
            crate::ui_script::probe(&format!("menu_light_{key}"), r.rect);
            if r.on_hover_text(format!("Lamps with light ID {}", ids.iter().map(u8::to_string).collect::<Vec<_>>().join(", "))).changed() {
                toggle_light(st, key);
            }
        }
        ui.separator();
        let r = crate::menu::btn(ui, "", "Play / pause the sirens");
        crate::ui_script::probe("menu_lights_play", r.rect);
        if r.clicked() {
            toggle_play(st);
        }
        let r = crate::menu::btn(ui, "", "All lights off");
        crate::ui_script::probe("menu_lights_off", r.rect);
        if crate::icons::tip(r, "lights.off", None).clicked() {
            command(st, "lights.off");
        }
        let r = crate::menu::btn(ui, "panel.lighting", "Lighting panel");
        crate::ui_script::probe("menu_lights_panel", r.rect);
        if r.clicked() {
            st.props_tab_request = Some(crate::app::Tab::Lighting);
            ui.close();
        }
    });
    crate::ui_script::probe("menu_lights", m.response.rect);
}

// ------------------------------------------------------------------------------ automation

/// CLI: `--lighting-preset`, `--siren-limit`, `--siren-from`, `--siren-renumber`,
/// `--siren-seq`, `--siren-select`, `--light-preview`, `--siren-play`, `--write-carcols`.
pub fn apply_cli(st: &mut State) -> Vec<String> {
    let a = st.args.clone();
    let mut log = Vec::new();
    if doc(st).is_none() {
        return log;
    }
    if let Some(l) = a.siren_limit {
        set_limit(st, l.rows() as usize);
        log.push(format!("siren limit {l}"));
    }
    for spec in a.siren_from.iter().flat_map(|s| s.split(',')).map(str::trim).filter(|s| !s.is_empty()) {
        let hit = doc(st).and_then(|d| upfit_scene::edit_rig::find_by_name(d, spec).or_else(|| d.nodes.iter().position(|n| n.name.to_ascii_lowercase().contains(&spec.to_ascii_lowercase()))));
        match hit.and_then(|n| make_siren(st, n)) {
            Some(name) => log.push(format!("--siren-from {spec}: {name}")),
            None => log.push(format!("--siren-from {spec}: failed ({})", st.status)),
        }
    }
    for spec in &a.siren_row {
        log.extend(siren_row(st, spec));
    }
    if let Some(p) = &a.lighting_preset {
        if p == "blank" {
            let s = blank_setting(st);
            set_sirens(st, &s, None);
            log.push(format!("blank siren setting: id {} ({} rows)", s.id, s.sirens.len()));
        }
        // a number, the model name of a car, or part of a setting's name
        let id: u32 = p.parse().ok().or_else(|| stock_cars::by_model(p).map(|c| c.setting)).unwrap_or_else(|| presets().0.iter().find(|s| s.name.contains(p.as_str())).map(|s| s.id).unwrap_or(13));
        if let Some(s) = (p != "blank").then(|| siren_from_preset(st, id)).flatten() {
            set_sirens(st, &s, None);
            log.push(format!("siren setting from vanilla {id}: id {} ({} rows)", s.id, s.sirens.len()));
        }
        if lights(st).is_none() {
            if let Some(l) = light_from_preset(st, 1) {
                set_lights(st, &l, None);
                log.push(format!("light setting from vanilla 1: id {}", l.id));
            }
        }
    }
    if let Some(o) = &a.siren_renumber {
        renumber(st, if o.starts_with("pair") || o.starts_with("mirror") { Order::MirrorPairs } else { Order::Position });
        log.push(st.status.clone());
    }
    st.lighting.ground = a.siren_ground.as_deref() != Some("off");
    st.lighting.dusk = a.siren_dusk.as_deref() != Some("off");
    st.lighting.stage = a.siren_stage.as_deref() != Some("off");
    st.lighting.stage_hold = a.siren_stage.as_deref() == Some("hold");
    if let Some(g) = &a.siren_glow {
        match Glow::ALL.iter().find(|x| x.1 == g) {
            Some(x) => st.lighting.glow = x.0,
            None => log.push(format!("--siren-glow {g}: expected off, low or normal")),
        }
    }
    for spec in &a.siren_seq {
        // N=bits[,color=0xAARRGGBB][,scale=true|false][,corona=SIZE][,light=true|false][,spot=true|false][,intensity=X]
        let mut parts = spec.split(',');
        let Some((n, bits)) = parts.next().and_then(|x| x.split_once('=')) else { continue };
        let (Ok(n), Some(seq)) = (n.trim().parse::<usize>(), carcols::seq_from_bits(bits).or_else(|| carcols::parse_u32(bits))) else {
            log.push(format!("--siren-seq {spec}: expected N=bits"));
            continue;
        };
        if let Some(mut s) = sirens(st) {
            if n >= 1 && n <= s.sirens.len() {
                let r = &mut s.sirens[n - 1];
                r.flashiness.sequencer = seq;
                r.flash = true;
                for kv in parts {
                    if let Some(c) = kv.strip_prefix("color=").and_then(carcols::parse_u32) {
                        r.color = c;
                    }
                    if let Some(on) = kv.strip_prefix("scale=").and_then(|v| v.parse().ok()) {
                        r.scale = on;
                    }
                    if let Some(size) = kv.strip_prefix("corona=").and_then(|v| v.parse().ok()) {
                        r.corona.size = size;
                    }
                    if let Some(on) = kv.strip_prefix("light=").and_then(|v| v.parse().ok()) {
                        r.light = on;
                    }
                    if let Some(on) = kv.strip_prefix("spot=").and_then(|v| v.parse().ok()) {
                        r.spot_light = on;
                    }
                    if let Some(x) = kv.strip_prefix("intensity=").and_then(|v| v.parse().ok()) {
                        r.intensity = x;
                    }
                }
                set_sirens(st, &s, None);
                log.push(format!("siren {n} = {}", carcols::seq_to_bits(seq)));
            }
        }
    }
    if let Some(sel) = &a.siren_select {
        st.lighting.sel = sel.split(',').filter_map(|x| x.trim().parse::<usize>().ok()).filter(|n| *n >= 1).map(|n| n - 1).collect();
        st.lighting.expanded = st.lighting.sel.iter().take(1).copied().collect();
    }
    if let Some(list) = &a.light_preview {
        for k in list.split(',').map(str::trim) {
            if let Some(t) = TOGGLES.iter().find(|t| t.0 == k || (k == "indicators" && t.0.starts_with("indicator"))) {
                st.lighting.toggles.insert(t.0);
            }
            if k == "indicators" {
                st.lighting.toggles.insert("indicator_r");
            }
            if k == "none" {
                st.lighting.always_on = false;
            }
        }
        st.lighting.preview = true;
        st.lighting.sub = Sub::Lights;
    }
    if let Some(t) = a.siren_play {
        st.lighting.time = t;
        st.lighting.preview = true;
        st.lighting.sirens_on = true;
        st.lighting.playing = false;
    }
    match a.lighting_tab.as_deref() {
        Some("lights") => st.lighting.sub = Sub::Lights,
        Some("bones" | "numbering") => st.lighting.sub = Sub::Numbering,
        Some("list" | "sirens-list") => {
            st.lighting.sub = Sub::Sirens;
            st.lighting.show_list = true;
        }
        Some(_) => st.lighting.sub = Sub::Sirens,
        None => {}
    }
    if let Some(p) = &a.write_carcols {
        match write_carcols(st, p) {
            Ok(m) => log.push(m),
            Err(e) => log.push(format!("--write-carcols: {e}")),
        }
    }
    st.viewport_dirty = true;
    log
}

/// Project-sync ops for documents saved into an existing project folder (non-live save path).
pub fn project_sync_ops(cur: &upfit_scene::Scene, doc: &upfit_scene::Scene) -> Vec<upfit_project::Op> {
    let mut keys: Vec<&str> = cur.props.iter().map(|(k, _)| k.as_str()).chain(doc.props.iter().map(|(k, _)| k.as_str())).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter_map(|k| {
            let (a, b) = (cur.prop(k), doc.prop(k));
            (a != b).then(|| upfit_project::props::scene_prop_op(k, a, b))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tips said "Flashes per beat" for turns too, and that BPM / 100 x 16 is half a beat.
    #[test]
    fn speed_and_multiples_tips_fit_their_block() {
        let [speed, multiples] = motion_tips(true);
        assert_eq!(multiples, "Turns per beat");
        assert!(!speed.to_lowercase().contains("flash") && speed.contains("One turn then takes 9.6 seconds divided by"), "{speed}");
        let [flash, flashes] = motion_tips(false);
        assert_eq!(flashes, "Flashes per beat");
        assert!(!flash.contains("turn") && flash.contains("One flash then takes 9.6 seconds divided by"), "{flash}");
        assert!([speed, flash].iter().all(|t| t.contains("only while Sync to BPM is off") && t.contains("BPM / 100 x 16 is one") && !t.contains("half")));
        // the numbers in the text are the ones the preview turns by
        assert_eq!(carcols::SPEED_ONE_PER_SECOND, 9.6);
        assert_eq!(carcols::full_turn_speed(u32::MAX, 220, 1.0), Some(220.0 / 100.0 * 16.0));
    }

    /// Steps per second at every frame rate, with the playback slider on screen, also
    /// after the pattern has been playing for more than an hour.
    #[test]
    fn the_pattern_runs_at_its_bpm_at_any_frame_rate() {
        let ctx = egui::Context::default();
        for bpm in [90, 220, 600] {
            let bps = carcols::beats_per_second(bpm, 1.0);
            for fps in [6.0, 30.0, 60.0, 144.0, 1000.0f64] {
                for start in [0.0f32, 4000.0] {
                    let (mut t, mut carry, mut steps) = (start, 0.0, 0);
                    let mut last = carcols::step_at(t, bpm, 1.0).0;
                    for _ in 0..(20.0 * fps) as usize {
                        t = advance(t, &mut carry, 1.0 / fps);
                        let s = carcols::step_at(t, bpm, 1.0).0;
                        steps += (s + 32 - last) % 32;
                        last = s;
                        let _ = ctx.run_ui(Default::default(), |ui| {
                            if let Some(x) = scrub(ui, t % (32.0 / bps), 32.0 / bps) {
                                t = x;
                            }
                        });
                    }
                    let want = 20.0 * bps;
                    // one step is lost or won at the ends of the measurement
                    assert!((steps as f32 - want).abs() <= want * 0.02 + 1.0, "{bpm} BPM, {fps} fps from {start} s: {steps} steps, expected {want}");
                }
            }
        }
    }

    #[test]
    fn mirror_rows_copies_to_the_other_side() {
        let mut s = SirenSetting::default();
        s.sirens[0].flashiness.sequencer = 0xF000_0000;
        s.sirens[0].flashiness.delta = 1.0;
        s.sirens[0].color = 0xFFFF_0000;
        // siren1 left (+X in ZModeler space), siren2 right
        let pos = vec![(1, Vec3::new(0.5, 1.0, 0.0)), (2, Vec3::new(-0.5, 1.0, 0.0)), (3, Vec3::new(0.0, 1.0, 1.0))];
        assert_eq!(mirror_rows(&mut s, &[0], &pos, upfit_scene::Space::ZModeler, false), 1);
        assert_eq!(s.sirens[1].flashiness.sequencer, 0xF000_0000);
        assert_eq!(s.sirens[1].flashiness.delta, -1.0);
        assert_eq!(s.sirens[1].color, 0xFFFF_0000);
        assert_eq!(mirror_rows(&mut s, &[0], &pos, upfit_scene::Space::ZModeler, true), 1);
        assert_eq!(s.sirens[1].flashiness.sequencer, 0x0FFF_FFFF);
        // centre light has no partner
        assert_eq!(mirror_rows(&mut s, &[2], &pos, upfit_scene::Space::ZModeler, false), 0);
    }

    /// A package is asked what is left once the siren setting is deleted.
    #[test]
    fn deleting_the_siren_setting_says_what_a_package_then_has() {
        use upfit_export::own_metas::{PROP_CARCOLS, PROP_CARCOLS_SHOWN};
        let s = SirenSetting { id: 200, ..carcols::vanilla_presets().0.into_iter().find(|s| s.id == 13).unwrap() };
        let own = carcols::package_carcols(Some(&s), None, carcols::PackageIds { siren: 200, light: 1 }, None);
        let json = serde_json::to_string(&s).unwrap();
        let cv = |id| upfit_meta::carvariations::police_template("a", id);
        let scene = |props: &[(&str, &str)]| upfit_scene::Scene { props: props.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Default::default() };
        let set = (SIRENS_PROP, json.as_str());
        const CV: &str = "upfit.meta.carvariations";
        // made in Upfit, no files of its own: a package falls back to the stock police car
        let r = after_delete(&scene(&[set]), "a").unwrap();
        assert!(r.contains("copy of the stock police car"), "{r}");
        // opened with its own files
        let r = after_delete(&scene(&[set, (PROP_CARCOLS, &own), (PROP_CARCOLS_SHOWN, "siren"), (CV, &cv(200))]), "a").unwrap();
        assert!(r.contains("stay dark"), "{r}");
        // the same from an older project: the car still points to it and it would come back
        let e = after_delete(&scene(&[set, (PROP_CARCOLS, &own), (CV, &cv(200))]), "a").unwrap_err();
        assert!(e.contains("still points to siren setting 200") && e.contains("Set sirenSettings to 0"), "{e}");
        // ... and once the advice is followed
        let r = after_delete(&scene(&[set, (PROP_CARCOLS, &own), (CV, &cv(0))]), "a").unwrap();
        assert!(r.contains("stay dark"), "{r}");
        // the car points at a siren of the game
        let r = after_delete(&scene(&[set, (CV, &cv(5))]), "a").unwrap();
        assert!(r.ends_with("own siren setting 5"), "{r}");
    }

    /// Undo after Delete puts the very same text back (its place in the list may differ).
    #[test]
    fn undo_brings_the_same_siren_setting_back() {
        let mut s = upfit_scene::Scene { props: vec![(SIRENS_PROP.into(), "{\"id\":200}".into()), (LIGHTS_PROP.into(), "{}".into())], ..Default::default() };
        let before = s.props.clone();
        let e = SceneEdit::SetSceneProp { key: SIRENS_PROP.into(), from: s.prop(SIRENS_PROP).map(Into::into), to: None };
        e.apply(&mut s).unwrap();
        assert_eq!(s.prop(SIRENS_PROP), None);
        e.invert().apply(&mut s).unwrap();
        let sorted = |mut p: Vec<(String, String)>| {
            p.sort();
            p
        };
        assert_eq!(sorted(s.props), sorted(before));
    }

    #[test]
    fn colours() {
        assert_eq!(c32_to_argb(argb_to_c32(0xFF12_3456), 0xFF), 0xFF12_3456);
        let l = argb_lin(0xFFFF_0000);
        assert!((l[0] - 1.0).abs() < 1e-6 && l[1] == 0.0);
    }
}
