//! Add-ons UI on `upfit-addons` / `upfit-sdk`:
//!
//! * **Add-ons manager** window (Tools ▸ Add-ons…): built-in + user add-ons with name, version,
//!   author, licence, status chip (enabled / disabled / error / incompatible), description, error
//!   details; Install from folder / .zip, Enable / Disable per user and per project (project
//!   override = one undo step), Uninstall (the core parks the folder, never deletes).
//! * **Add-ons dock tab**: per enabled add-on its declared FORMS rendered generically
//!   ([`crate::addon_forms`]), ACTIONS as buttons, VALIDATOR findings as chips (click = focus the
//!   field, select the extra / siren bone it names), EXPORT PREVIEW (files per layout, read-only,
//!   Copy), Import existing config (file picker -> the add-on's importer), and PREVIEW STATES
//!   (e.g. ULC buttons / park / horn) driving the EXISTING extras toggles + siren preview.
//! * Export tab line per enabled add-on (files contributed to LML / FiveM + warnings).
//!
//! Form edits commit through `LoadedAddon::set_data_edit` -> `State::apply_edit` = ONE undo step
//! per commit (typing debounced, see [`crate::addon_forms::Debounce`]). Script calls (validate,
//! preview states, export) run when the document revision changes and are timed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Instant;

use eframe::egui::{self, Color32, FontId, RichText, Sense, Stroke, Vec2};
use serde_json::Value;
use upfit_addons::{AddonInfo, AddonManager, InstallOptions, LoadedAddon, Source, Status};
use upfit_sdk::{ExportFile, Finding, FieldKind, Layout, PreviewState, Severity};

use crate::addon_forms::{self as forms, chip, Debounce, Issues, ModelLists, GREEN, RED};
use crate::app::{State, Tab};
use crate::theme::{ACCENT, BG_INPUT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};

// ======================================================================= preview mapping

/// What a preview state does to the viewport (pure, unit-tested).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviewPlan {
    /// extra number -> shown
    pub extras: BTreeMap<u32, bool>,
    pub lit: BTreeSet<u32>,
    pub steady: BTreeSet<u32>,
    /// the siren preview runs (some siren lit or steady)
    pub sirens_on: bool,
    /// numbers the state names that the model does not have
    pub missing_extras: Vec<u32>,
    pub missing_sirens: Vec<u32>,
}

/// Map a state onto the model: listed extras on / off (unlisted ones keep their toggle, except
/// that a state listing only `extras_on` is exclusive for the extras the add-on manages = all
/// extras it names in any state); sirens lit (pattern) / steady (always on).
pub fn plan_preview(s: &PreviewState, model_extras: &[u32], model_sirens: &[u32], managed: &BTreeSet<u32>) -> PreviewPlan {
    let mut p = PreviewPlan::default();
    for &e in managed {
        if model_extras.contains(&e) {
            p.extras.insert(e, false);
        }
    }
    for &e in &s.extras_off {
        if model_extras.contains(&e) {
            p.extras.insert(e, false);
        } else {
            p.missing_extras.push(e);
        }
    }
    for &e in &s.extras_on {
        if model_extras.contains(&e) {
            p.extras.insert(e, true);
        } else {
            p.missing_extras.push(e);
        }
    }
    for &n in &s.sirens_lit {
        p.lit.insert(n);
        if !model_sirens.contains(&n) {
            p.missing_sirens.push(n);
        }
    }
    for &n in &s.sirens_steady {
        p.steady.insert(n);
        p.lit.remove(&n);
        if !model_sirens.contains(&n) {
            p.missing_sirens.push(n);
        }
    }
    p.missing_extras.sort_unstable();
    p.missing_extras.dedup();
    p.missing_sirens.sort_unstable();
    p.missing_sirens.dedup();
    p.sirens_on = !p.lit.is_empty() || !p.steady.is_empty();
    p
}

/// Extras an add-on's states talk about (they are switched off unless the state turns them on).
pub fn managed_extras(states: &[PreviewState]) -> BTreeSet<u32> {
    states.iter().flat_map(|s| s.extras_on.iter().chain(s.extras_off.iter()).copied()).collect()
}

/// Status chip of an add-on in the manager.
pub fn status_chip(info: &AddonInfo, enabled_here: bool) -> (&'static str, Color32) {
    match &info.status {
        Status::Incompatible(_) => ("INCOMPATIBLE", ORANGE()),
        Status::Broken(_) => ("ERROR", RED()),
        Status::Ok if enabled_here => ("ENABLED", GREEN()),
        Status::Ok => ("DISABLED", TEXT_DIM()),
    }
}

// ======================================================================= state

pub struct Loaded {
    pub addon: LoadedAddon,
    pub name: String,
    /// working copy of the data (form edits land here first)
    pub data: Value,
    /// prop text the working copy was loaded from / last committed
    committed: Option<String>,
    pub debounce: Debounce,
    pub findings: Vec<Finding>,
    pub states: Vec<PreviewState>,
    pub files: Vec<ExportFile>,
    /// (message, Lua's call stack) of every script function that failed
    pub errors: Vec<(String, Option<String>)>,
    pub messages: Vec<Finding>,
    /// document revision the script results are for
    key: Option<u64>,
    pub script_ms: f64,
    pub commits: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Form,
    Export,
}

#[derive(Default)]
pub struct AddonsUi {
    pub mgr: Option<AddonManager>,
    pub mgr_err: Option<String>,
    /// the Add-ons tab or window was opened in this run
    asked: bool,
    pub root: Option<PathBuf>,
    pub manager_open: bool,
    pub sel: Option<String>,
    pub loaded: BTreeMap<String, Loaded>,
    /// enabled set the `loaded` map was built for
    pub loaded_for: Option<(Vec<String>, u64)>,
    pub tab_addon: Option<String>,
    pub view: View,
    pub file_sel: usize,
    pub active_state: Option<(String, String)>,
    pub msg: Option<(String, Color32)>,
    pub log: Vec<String>,
    pub focus_path: Option<String>,
    pub lists: ModelLists,
    lists_key: Option<u64>,
    pub cli_done: bool,
    /// v1.1 pattern being played on the model.
    pub playback: Option<crate::addon_preview::Playback>,
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

pub fn take_log(st: &mut State) -> Vec<String> {
    std::mem::take(&mut st.addons.log)
}

/// Read the manager on the CLI root / `UPFIT_ADDONS_DIR` / the default root (lazily). The folder is
/// created when something is installed or a switch is saved, not here.
pub fn ensure_manager(st: &mut State) -> bool {
    if st.addons.mgr.is_some() {
        return true;
    }
    if st.addons.mgr_err.is_some() {
        return false;
    }
    let root = st.args.addon_root.clone().unwrap_or_else(upfit_export::game::addons_dir);
    match AddonManager::open_read(&root) {
        Ok(m) => {
            st.addons.log.push(format!("manager: root {} · {} add-ons ({})", root.display(), m.list().len(), m.list().iter().map(|a| format!("{} {}", a.id(), a.manifest.version)).collect::<Vec<_>>().join(", ")));
            st.addons.mgr = Some(m);
            st.addons.root = Some(root);
            true
        }
        Err(e) => {
            st.addons.mgr_err = Some(format!("{}: {e}", root.display()));
            false
        }
    }
}

/// Add-ons are in use: the user opened their tab or window, installed one, or the project has data of one
/// (or the command line named a root). Only then the scripts behind forms and export files run after every
/// edit, on the UI thread. The checks and commands of the built-in tools do not need this.
fn in_use(st: &State) -> bool {
    st.addons.asked
        || st.args.addon_root.is_some()
        || st.addons.mgr.as_ref().is_some_and(|m| m.list().iter().any(|a| a.dir.is_some()))
        || doc(st).is_some_and(|d| d.props.iter().any(|(k, _)| k.starts_with(upfit_sdk::DATA_PROP_PREFIX)))
}

/// Package hook: enabled add-ons with data contribute files + findings to the build.
pub fn contributors(st: &mut State) -> Vec<std::sync::Arc<dyn upfit_export::package::PackageContributor>> {
    if !in_use(st) || !ensure_manager(st) {
        return vec![];
    }
    match (st.addons.mgr.as_ref(), doc(st)) {
        (Some(m), Some(d)) => m.contributor(d),
        _ => vec![],
    }
}

fn enabled_ids(st: &State) -> Vec<String> {
    match (&st.addons.mgr, doc(st)) {
        (Some(m), Some(d)) => m.enabled_for(d).iter().filter(|a| !m.needs_edit_consent(a.id())).map(|a| a.id().to_string()).collect(),
        _ => vec![],
    }
}

fn prop_text(st: &State, id: &str) -> Option<String> {
    doc(st).and_then(|d| d.prop(&upfit_sdk::data_prop_key(id))).map(str::to_string)
}

/// Load / drop the enabled add-ons for the open document; resync working copies after undo.
fn sync_loaded(st: &mut State) {
    if !ensure_manager(st) || doc(st).is_none() {
        return;
    }
    let ids = enabled_ids(st);
    let file_key = st.scene.as_ref().map(|s| s.load_ms.to_bits()).unwrap_or(0);
    if st.addons.loaded_for.as_ref() != Some(&(ids.clone(), file_key)) {
        let keep: Vec<String> = st.addons.loaded.keys().filter(|k| !ids.contains(k)).cloned().collect();
        for k in keep {
            st.addons.loaded.remove(&k);
        }
        let reload = st.addons.loaded_for.as_ref().is_some_and(|(_, f)| *f != file_key);
        if reload {
            st.addons.loaded.clear();
        }
        for id in &ids {
            if st.addons.mgr.as_ref().and_then(|m| m.get(id)).is_some_and(|a| a.native) {
                continue; // native built-ins have no script to load
            }
            if st.addons.loaded.contains_key(id) {
                continue;
            }
            let mgr = st.addons.mgr.as_ref().unwrap();
            let name = mgr.get(id).map(|a| a.manifest.name.clone()).unwrap_or_else(|| id.clone());
            let t = Instant::now();
            match mgr.load(id) {
                Ok(a) => {
                    let data = a.data(doc(st).unwrap());
                    st.addons.log.push(format!("load {id}: {} form(s), {:.1} ms", a.forms().len(), t.elapsed().as_secs_f64() * 1000.0));
                    let committed = prop_text(st, id);
                    st.addons.loaded.insert(id.clone(), Loaded { addon: a, name, data, committed, debounce: Debounce::default(), findings: vec![], states: vec![], files: vec![], errors: vec![], messages: vec![], key: None, script_ms: 0.0, commits: 0 });
                }
                Err(e) => st.addons.log.push(format!("load {id} failed: {e}")),
            }
        }
        st.addons.loaded_for = Some((ids, file_key));
        if st.addons.tab_addon.as_ref().is_none_or(|t| !st.addons.loaded.contains_key(t)) {
            st.addons.tab_addon = st.addons.loaded.keys().next().cloned();
        }
    }
    // undo / redo / import changed the stored data: reload the working copy
    let ids: Vec<String> = st.addons.loaded.keys().cloned().collect();
    for id in ids {
        let cur = prop_text(st, &id);
        let d = st.scene.as_ref().and_then(|s| s.doc.as_ref()).unwrap();
        let l = st.addons.loaded.get_mut(&id).unwrap();
        if !l.debounce.pending() && l.committed != cur {
            l.data = l.addon.data(d);
            l.committed = cur;
        }
    }
}

/// What form fields offer and show (extras, sirens, node names, read-only texts), once per revision.
pub fn ensure_lists(st: &mut State) {
    let rev = st.history.revision ^ st.scene.as_ref().map(|s| s.load_ms.to_bits()).unwrap_or(0);
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()).filter(|_| st.addons.lists_key != Some(rev)) else { return };
    let ctx = upfit_addons::context::build(d);
    let mut seen = std::collections::HashSet::new();
    st.addons.lists = ModelLists {
        extras: ctx.extras.iter().map(|e| (e.number, format!("extra_{} · {}{}", e.number, e.bone, if e.has_light { " · light" } else { "" }))).collect(),
        sirens: ctx.sirens.iter().map(|s| (s.number, format!("siren {}{}{}", s.number, if s.has_bone { " · bone" } else { "" }, s.color.as_deref().map(|c| format!(" · {c}")).unwrap_or_default()))).collect(),
        nodes: ctx.nodes.iter().filter(|n| n.kind != "layer" && !crate::tree::root_name(&n.name)).filter(|n| seen.insert(n.name.clone())).map(|n| n.name.clone()).collect(),
        ctx: Some(std::sync::Arc::new(ctx)),
        texts: Default::default(),
    };
    st.addons.lists_key = Some(rev);
}

/// Re-run validator / preview states / exporters when the document changed (timed).
fn refresh_scripts(st: &mut State) {
    let rev = st.history.revision ^ st.scene.as_ref().map(|s| s.load_ms.to_bits()).unwrap_or(0);
    ensure_lists(st);
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let mut log = vec![];
    for (id, l) in st.addons.loaded.iter_mut() {
        if l.key == Some(rev) || l.debounce.pending() {
            continue;
        }
        let t = Instant::now();
        l.errors.clear();
        let m = l.addon.manifest().clone();
        l.findings = match l.addon.validate(d) {
            Ok(f) => f,
            Err(e) => {
                l.errors.push(script_error("validate", e));
                vec![]
            }
        };
        l.states = if m.has(upfit_sdk::Capability::Preview) {
            l.addon.preview_states(d).unwrap_or_else(|e| {
                l.errors.push(script_error("preview_states", e));
                vec![]
            })
        } else {
            vec![]
        };
        l.files.clear();
        if m.has(upfit_sdk::Capability::Export) {
            for lay in [Layout::Lml, Layout::Fivem] {
                match l.addon.export_files(d, lay) {
                    Ok(f) => l.files.extend(f),
                    Err(e) => l.errors.push(script_error(&format!("export {lay:?}"), e)),
                }
            }
        }
        l.script_ms = t.elapsed().as_secs_f64() * 1000.0;
        l.key = Some(rev);
        log.push(format!("{id}: scripts (validate + preview_states + export) {:.1} ms on the UI thread; {} findings, {} states, {} files{}", l.script_ms, l.findings.len(), l.states.len(), l.files.len(), if l.errors.is_empty() { String::new() } else { format!("; errors {:?}", l.errors.iter().map(|e| &e.0).collect::<Vec<_>>()) }));
    }
    st.addons.log.extend(log);
}

/// Commit a working copy as ONE undo step.
fn commit(st: &mut State, id: &str, what: &str) -> bool {
    let Some(d) = doc(st) else { return false };
    let Some(l) = st.addons.loaded.get(id) else { return false };
    let e = match l.addon.set_data_edit(d, &l.data) {
        Ok(Some(e)) => e,
        Ok(None) => {
            st.addons.loaded.get_mut(id).unwrap().debounce.clear();
            return false;
        }
        Err(e) => {
            st.addons.msg = Some((format!("{id}: {e}"), RED()));
            return false;
        }
    };
    let label = format!("{} form: {what}", l.name);
    let e = match e {
        upfit_scene::edit::SceneEdit::SetSceneProp { .. } => upfit_scene::edit::SceneEdit::Batch { label, edits: vec![e] },
        other => other,
    };
    let ok = st.apply_edit(e, None);
    let text = prop_text(st, id);
    let depth = st.history.undo_depth();
    if let Some(l) = st.addons.loaded.get_mut(id) {
        l.debounce.clear();
        if ok {
            l.committed = text;
            l.commits += 1;
            st.addons.log.push(format!("{id}: committed ({what}) as one undo step, app undo depth {depth}"));
        }
    }
    ok
}

/// Per frame: manager, loaded add-ons, debounced commits, script refresh, CLI follow-ups.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    crate::addon_preview::tick(st);
    if st.scene.is_none() || !(st.addons.manager_open || in_use(st)) {
        return;
    }
    sync_loaded(st);
    let now = Instant::now();
    let interacting = ctx.input(|i| i.pointer.any_down());
    let ready: Vec<String> = st.addons.loaded.iter().filter(|(_, l)| l.debounce.ready(now, interacting)).map(|(k, _)| k.clone()).collect();
    for id in ready {
        commit(st, &id, "edit");
    }
    if st.addons.loaded.values().any(|l| l.debounce.pending()) {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    refresh_scripts(st);
    cli_followups(st);
}

// ======================================================================= preview states

pub fn apply_state(st: &mut State, id: &str, state_id: &str) -> Result<String, String> {
    let l = st.addons.loaded.get(id).ok_or(format!("add-on {id} is not enabled / loaded"))?;
    let s = l.states.iter().find(|s| s.id.eq_ignore_ascii_case(state_id) || s.label.eq_ignore_ascii_case(state_id)).cloned().ok_or(format!("{id}: no preview state {state_id} (have {})", l.states.iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join(", ")))?;
    let managed = managed_extras(&l.states);
    let d = doc(st).ok_or("no document")?;
    let model_extras: Vec<u32> = crate::meta_panel::extra_bones(d).iter().map(|b| b.n).collect();
    let model_sirens: Vec<u32> = crate::siren_tools::siren_bones(d).into_iter().filter(|b| b.canonical).map(|b| b.number).collect();
    let p = plan_preview(&s, &model_extras, &model_sirens, &managed);
    for (e, on) in &p.extras {
        st.meta.extras_on.insert(*e, *on);
    }
    crate::meta_panel::apply_extras_preview(st);
    st.lighting.siren_mask = Some((p.lit.clone(), p.steady.clone()));
    if p.sirens_on {
        st.lighting.preview = true;
        st.lighting.sirens_on = true;
        if st.args.siren_play.is_none() {
            st.lighting.playing = true;
        }
    } else {
        st.lighting.sirens_on = false;
    }
    // v1.1: a time-varying pattern plays through the lighting preview
    match s.pattern.clone() {
        Some(pat) => {
            let project = crate::lighting_panel::sirens(st);
            crate::addon_preview::start(st, id, &s.id, pat, project.as_ref());
        }
        None => crate::addon_preview::stop(st),
    }
    st.draws_dirty = true;
    st.viewport_dirty = true;
    st.addons.active_state = Some((id.to_string(), s.id.clone()));
    let msg = format!(
        "{} · {}: extras on {:?} off {:?} · sirens lit {:?} steady {:?}{}{}",
        l_name(st, id),
        s.label,
        p.extras.iter().filter(|e| *e.1).map(|e| *e.0).collect::<Vec<_>>(),
        p.extras.iter().filter(|e| !*e.1).map(|e| *e.0).collect::<Vec<_>>(),
        p.lit,
        p.steady,
        if p.missing_extras.is_empty() { String::new() } else { format!(" · not in the model: extras {:?}", p.missing_extras) },
        if p.missing_sirens.is_empty() { String::new() } else { format!(" · sirens without a bone {:?}", p.missing_sirens) }
    );
    st.status = format!("Add-on preview: {msg}");
    Ok(msg)
}

fn l_name(st: &State, id: &str) -> String {
    st.addons.loaded.get(id).map(|l| l.name.clone()).unwrap_or_else(|| id.to_string())
}

pub fn clear_state(st: &mut State) {
    st.addons.active_state = None;
    crate::addon_preview::stop(st);
    st.status = "Add-on preview cleared: extras back to their toggles, sirens off".into();
    st.lighting.siren_mask = None;
    st.lighting.sirens_on = false;
    st.lighting.playing = false;
    st.meta.extras_on.clear();
    crate::meta_panel::apply_extras_preview(st);
    st.draws_dirty = true;
    st.viewport_dirty = true;
}

/// Viewport HUD line of the active preview state.
pub fn viewport_overlay(st: &State, ui: &mut egui::Ui, rect: egui::Rect) {
    let Some((id, sid)) = &st.addons.active_state else { return };
    let label = st.addons.loaded.get(id).and_then(|l| l.states.iter().find(|s| &s.id == sid)).map(|s| s.label.clone()).unwrap_or_else(|| sid.clone());
    let mut t = format!("{} preview: {label}", l_name(st, id));
    if let Some(h) = crate::addon_preview::hud(st) {
        t += &format!("\n{h}");
    }
    let g = ui.painter().layout_no_wrap(t, FontId::new(crate::theme::pt(12.0), crate::theme::bold()), crate::theme::STRONG());
    let r = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top() + 86.0), g.size() + Vec2::new(16.0, 8.0));
    ui.painter().rect_filled(r, crate::theme::rad(4), crate::theme::float_bg(225));
    ui.painter().rect_stroke(r, crate::theme::rad(4), Stroke::new(1.0, crate::theme::FOCUS()), egui::StrokeKind::Inside);
    ui.painter().galley(r.min + Vec2::new(8.0, 4.0), g, crate::theme::STRONG());
}

// ======================================================================= dock tab

fn small_head(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).font(FontId::new(crate::theme::pt(10.5), crate::theme::bold())).color(TEXT_FAINT()));
}

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    st.addons.asked = true;
    if !ensure_manager(st) {
        ui.label(RichText::new(format!("Add-ons could not start: {}", st.addons.mgr_err.clone().unwrap_or_default())).color(RED()));
        return;
    }
    if doc(st).is_none() {
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Add-ons").font(FontId::new(crate::theme::pt(15.0), crate::theme::bold())).color(TEXT()));
            ui.label(RichText::new("Open a model or project: every enabled add-on (e.g. ULC for FiveM) shows its forms, checks, export preview and preview states here.").color(TEXT_DIM()));
        });
        return;
    }
    sync_loaded(st);
    // ---- header: add-on switcher + manager button
    ui.horizontal_wrapped(|ui| {
        crate::theme::sub(ui, "Add-ons");
        let ids: Vec<(String, String, usize)> = st.addons.loaded.iter().map(|(k, l)| (k.clone(), l.name.clone(), l.findings.iter().filter(|f| f.severity != Severity::Info).count())).collect();
        for (id, name, n) in &ids {
            let on = st.addons.tab_addon.as_deref() == Some(id.as_str());
            let r = ui.add(egui::Button::new(RichText::new(if *n > 0 { format!("{name}  ⚠{n}") } else { name.clone() }).size(crate::theme::pt(12.0)).color(if on { crate::theme::STRONG() } else { TEXT() })).fill(if on { crate::theme::ON() } else { BG_INPUT() }));
            crate::ui_script::probe(&format!("addon_tab_{id}"), r.rect);
            if r.clicked() {
                st.addons.tab_addon = Some(id.clone());
            }
        }
        if ids.is_empty() {
            ui.label(RichText::new("No add-on is enabled for this project.").color(TEXT_DIM()));
        }
        if ui.button("Manage add-ons…").clicked() {
            st.addons.manager_open = true;
        }
    });
    let Some(id) = st.addons.tab_addon.clone().filter(|t| st.addons.loaded.contains_key(t)) else { return };
    ui.add_space(2.0);
    toolbar(st, ui, &id);
    states_row(st, ui, &id);
    findings_row(st, ui, &id);
    if let Some((m, c)) = st.addons.msg.clone() {
        ui.add(egui::Label::new(RichText::new(m).size(crate::theme::pt(11.0)).color(c)).wrap());
    }
    ui.separator();
    match st.addons.view {
        View::Form => form_view(st, ui, &id),
        View::Export => export_view(st, ui, &id),
    }
}

fn toolbar(st: &mut State, ui: &mut egui::Ui, id: &str) {
    let l = &st.addons.loaded[id];
    let man = l.addon.manifest().clone();
    let importers = l.addon.spec().importers.clone();
    let actions = l.addon.spec().actions.clone();
    let pending = l.debounce.pending();
    let (commits, ms) = (l.commits, l.script_ms);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (v, t) in [(View::Form, "Form"), (View::Export, "Export preview")] {
            let on = st.addons.view == v;
            let r = ui.add(egui::Button::new(RichText::new(t).size(crate::theme::pt(11.5)).color(if on { crate::theme::STRONG() } else { TEXT() })).fill(if on { crate::theme::ON() } else { BG_INPUT() }));
            crate::ui_script::probe(&format!("addon_view_{}", t.split(' ').next().unwrap().to_ascii_lowercase()), r.rect);
            if r.clicked() {
                st.addons.view = v;
            }
        }
        ui.add_space(6.0);
        for imp in &importers {
            let r = ui.button(RichText::new(format!("⤓ {}…", imp.label)).size(crate::theme::pt(11.5)));
            crate::ui_script::probe(&format!("addon_import_{}", imp.id), r.rect);
            if r.on_hover_text(if imp.help.is_empty() { "import an existing config file" } else { &imp.help }).clicked() {
                let mut dlg = rfd::FileDialog::new().set_title(&imp.label);
                if !imp.extensions.is_empty() {
                    dlg = dlg.add_filter(&imp.label, &imp.extensions);
                }
                if let Some(p) = dlg.pick_file() {
                    let r = import_file(st, id, &imp.id, &p);
                    st.addons.msg = Some(match r {
                        Ok(m) => (m, GREEN()),
                        Err(e) => (e, RED()),
                    });
                }
            }
        }
        for a in &actions {
            if a.form.is_some() {
                continue;
            }
            if ui.button(RichText::new(&a.label).size(crate::theme::pt(11.5))).on_hover_text(&a.help).clicked() {
                run_action(st, id, &a.id);
            }
        }
        ui.label(RichText::new(format!("{} {} · {}{}", man.name, man.version, if pending { "● editing (commits when you pause)" } else { "saved in the project" }, if commits > 0 { format!(" · {commits} commit(s)") } else { String::new() })).size(crate::theme::pt(10.5)).color(if pending { ORANGE() } else { TEXT_FAINT() }))
            .on_hover_text(format!("scripts {ms:.1} ms (validate + preview states + export, UI thread)"));
    });
}

pub fn import_file(st: &mut State, id: &str, importer: &str, path: &std::path::Path) -> Result<String, String> {
    let text = upfit_addons::LoadedAddon::read_import(path)?;
    let d = st.scene.as_ref().and_then(|s| s.doc.as_ref()).ok_or("no document")?;
    let l = st.addons.loaded.get_mut(id).ok_or("add-on not loaded")?;
    let before = l.addon.logs().len();
    let data = l.addon.import(importer, &text, d).map_err(|e| format!("import failed: {e}"))?;
    l.data = data;
    let notes = l.addon.logs().len() - before;
    let ok = commit(st, id, &format!("import {}", path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()));
    let notes = match notes {
        0 => String::new(),
        n => format!(". {n} note{} on what was changed or left out: see the form", if n == 1 { "" } else { "s" }),
    };
    Ok(format!("Imported {} ({}){notes}", path.display(), if ok { "one undo step" } else { "no change" }))
}

fn run_action(st: &mut State, id: &str, action: &str) {
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let Some(l) = st.addons.loaded.get_mut(id) else { return };
    match l.addon.run_action(action, d) {
        Ok(r) => {
            l.messages = r.messages;
            if let Some(data) = r.data {
                l.data = data;
                commit(st, id, &format!("action {action}"));
            }
        }
        Err(e) => st.addons.msg = Some((format!("{action}: {e}"), RED())),
    }
}

fn states_row(st: &mut State, ui: &mut egui::Ui, id: &str) {
    let states = st.addons.loaded[id].states.clone();
    if states.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
        small_head(ui, "Preview on the model");
        for s in &states {
            let on = st.addons.active_state.as_ref().is_some_and(|(a, b)| a == id && b == &s.id);
            let r = state_button(ui, on, &s.label);
            crate::ui_script::probe(&format!("addon_state_{id}_{}", s.id), r.rect);
            let tip = format!("{}\nextras on {:?} · off {:?}\nsirens lit {:?} · steady {:?}", if s.help.is_empty() { &s.label } else { &s.help }, s.extras_on, s.extras_off, s.sirens_lit, s.sirens_steady);
            if r.on_hover_text(tip).clicked() {
                if on {
                    clear_state(st);
                } else {
                    match apply_state(st, id, &s.id) {
                        Ok(m) => st.addons.log.push(format!("state {m}")),
                        Err(e) => st.addons.msg = Some((e, RED())),
                    }
                }
            }
        }
        if st.addons.active_state.is_some() && ui.add(egui::Button::new(RichText::new("Clear").size(crate::theme::pt(11.0))).fill(BG_INPUT())).clicked() {
            clear_state(st);
        }
    });
}

fn state_button(ui: &mut egui::Ui, on: bool, t: &str) -> egui::Response {
    let col = if on { crate::theme::STRONG() } else { TEXT() };
    let g = ui.painter().layout_no_wrap(t.to_string(), FontId::new(crate::theme::pt(11.5), crate::theme::bold()), col);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 18.0, 22.0), Sense::click());
    let fill = if on { crate::theme::ON() } else if resp.hovered() { Color32::from_white_alpha(22) } else { BG_INPUT() };
    ui.painter().rect_filled(r, crate::theme::rad(11), fill);
    ui.painter().rect_stroke(r, crate::theme::rad(11), Stroke::new(1.0, if on { crate::theme::FOCUS() } else { BORDER() }), egui::StrokeKind::Inside);
    ui.painter().galley(r.center() - g.size() * 0.5, g, col);
    resp
}

fn script_error(what: &str, e: upfit_addons::AddonError) -> (String, Option<String>) {
    match e {
        upfit_addons::AddonError::Script { message, traceback, .. } => (format!("{what}: {message}"), traceback),
        e => (format!("{what}: {e}"), None),
    }
}

/// Script errors in full, the call stack folded away.
fn script_errors_ui(ui: &mut egui::Ui, id: &str, errors: &[(String, Option<String>)]) {
    for (i, (e, d)) in errors.iter().enumerate() {
        ui.add(egui::Label::new(RichText::new(e).monospace().size(crate::theme::pt(11.0)).color(RED())).wrap());
        if let Some(d) = d {
            crate::addon_tools::details_ui(ui, &format!("{id}_{i}"), "Details", d);
        }
    }
}

fn findings_row(st: &mut State, ui: &mut egui::Ui, id: &str) {
    let l = &st.addons.loaded[id];
    let mut fs: Vec<Finding> = l.findings.iter().chain(l.messages.iter()).cloned().collect();
    fs.sort_by_key(|f| std::cmp::Reverse(f.severity));
    let errs = l.errors.clone();
    if fs.is_empty() && errs.is_empty() {
        ui.horizontal(|ui| {
            small_head(ui, "Checks");
            chip(ui, "ALL GOOD", GREEN());
        });
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
        small_head(ui, "Checks");
        for (e, _) in &errs {
            chip(ui, "SCRIPT ERROR", RED()).on_hover_text(e);
        }
        for f in fs.iter().take(12) {
            let short: String = f.message.chars().take(64).collect();
            let t = format!("{}{}", short, if f.message.chars().count() > 64 { "…" } else { "" });
            let r = chip(ui, &t, forms::sev_color(f.severity)).on_hover_text(format!("{} {}\n{}\nform {:?} field {:?} row {:?}\nclick: go to the field", f.code, match f.severity { Severity::Error => "error", Severity::Warning => "warning", Severity::Info => "info" }, f.message, f.form, f.field, f.item.map(|i| i + 1)));
            if r.clicked() {
                focus_finding(st, id, f);
            }
        }
        if fs.len() > 12 {
            ui.label(RichText::new(format!("+{} more", fs.len() - 12)).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
        }
    });
}

/// A finding chip was clicked: show the form, remember the field to highlight, select the
/// extra / siren bone named by that field's value.
pub fn focus_finding(st: &mut State, id: &str, f: &Finding) -> String {
    st.addons.view = View::Form;
    let Some(field) = f.field.clone() else { return "form-level finding".into() };
    st.addons.focus_path = Some(forms::path(&field, f.item, None));
    forms::request_scroll(&field);
    let l = &st.addons.loaded[id];
    let form = l.addon.forms().iter().find(|x| Some(&x.id) == f.form.as_ref()).or_else(|| l.addon.forms().first());
    let Some(form) = form else { return String::new() };
    let fdata = l.data.get(&form.id).cloned().unwrap_or(Value::Null);
    // the value to follow: the field itself, else the first extra / siren cell of the row
    let mut target: Option<(bool, u32)> = None;
    if let Some(spec) = form.field(&field) {
        let v = fdata.get(&field).cloned().unwrap_or(Value::Null);
        match &spec.kind {
            FieldKind::Extra => target = v.as_u64().map(|n| (true, n as u32)),
            FieldKind::Siren => target = v.as_u64().map(|n| (false, n as u32)),
            FieldKind::Extras => target = v.as_array().and_then(|a| a.first()).and_then(|x| x.as_u64()).map(|n| (true, n as u32)),
            FieldKind::List { fields, .. } => {
                if let Some(row) = f.item.and_then(|i| v.get(i)) {
                    for sf in fields {
                        let c = row.get(&sf.id).cloned().unwrap_or(Value::Null);
                        let t = match sf.kind {
                            FieldKind::Extra => c.as_u64().map(|n| (true, n as u32)),
                            FieldKind::Siren => c.as_u64().map(|n| (false, n as u32)),
                            _ => None,
                        };
                        if t.is_some() {
                            target = t;
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let Some((is_extra, n)) = target else { return format!("field {field}") };
    let node = doc(st).and_then(|d| {
        if is_extra {
            crate::meta_panel::extra_bones(d).into_iter().find(|b| b.n == n).map(|b| b.node)
        } else {
            crate::siren_tools::siren_bones(d).into_iter().find(|b| b.number == n && b.canonical).map(|b| b.node)
        }
    });
    match node {
        Some(i) => {
            st.select(Some(i), true);
            st.frame_sel_pending = true;
            format!("selected {} {n}", if is_extra { "extra" } else { "siren" })
        }
        None => format!("{} {n} has no bone in the model", if is_extra { "extra" } else { "siren" }),
    }
}

fn form_view(st: &mut State, ui: &mut egui::Ui, id: &str) {
    let lists = st.addons.lists.clone();
    let focus = st.addons.focus_path.clone();
    let mut changed = forms::Changed::default();
    let mut form_actions: Vec<(String, String)> = vec![];
    egui::ScrollArea::vertical().id_salt(("addon_form", id)).auto_shrink([false, false]).show(ui, |ui| {
        let l = st.addons.loaded.get_mut(id).unwrap();
        let specs = l.addon.forms().to_vec();
        let actions = l.addon.spec().actions.clone();
        for (k, form) in specs.iter().enumerate() {
            let mut issues: Issues = forms::host_issues(form, l.data.get(&form.id).unwrap_or(&Value::Null));
            forms::add_findings(&mut issues, &form.id, k == 0, &l.findings.iter().filter(|f| f.code != "HOST/FORM").cloned().collect::<Vec<_>>());
            if let Some(fp) = &focus {
                if let Some(v) = issues.get_mut(fp) {
                    for i in v.iter_mut() {
                        i.text = format!("▶ {}", i.text.trim_start_matches("▶ "));
                    }
                }
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(&form.title).font(FontId::new(crate::theme::pt(13.0), crate::theme::bold())).color(TEXT()));
                chip(ui, match form.scope {
                    upfit_sdk::Scope::Vehicle => "THIS VEHICLE",
                    upfit_sdk::Scope::Project => "PROJECT",
                }, TEXT_DIM());
                for a in actions.iter().filter(|a| a.form.as_deref() == Some(form.id.as_str())) {
                    if ui.small_button(&a.label).on_hover_text(&a.help).clicked() {
                        form_actions.push((id.to_string(), a.id.clone()));
                    }
                }
            });
            let obj = l.data.as_object_mut().map(|o| o.entry(form.id.clone()).or_insert_with(|| form.defaults()));
            if let Some(fd) = obj {
                let c = forms::form_ui(ui, form, fd, &issues, &lists, id);
                changed.any |= c.any;
                changed.discrete |= c.discrete;
                changed.interacting |= c.interacting;
            }
            ui.add_space(8.0);
        }
    });
    if changed.any {
        let l = st.addons.loaded.get_mut(id).unwrap();
        l.debounce.touch(Instant::now(), changed.discrete);
    }
    for (a, act) in form_actions {
        run_action(st, &a, &act);
    }
}

fn layout_name(l: Layout) -> &'static str {
    match l {
        Layout::Lml => "LML",
        Layout::Fivem => "FiveM",
    }
}

fn export_view(st: &mut State, ui: &mut egui::Ui, id: &str) {
    let l = &st.addons.loaded[id];
    let files = l.files.clone();
    let errs = l.errors.clone();
    if files.is_empty() {
        ui.label(RichText::new("This add-on writes no files for the current data (fill the form, or it targets the other layout).").color(TEXT_DIM()));
        script_errors_ui(ui, &format!("files_{id}"), &errs);
        return;
    }
    st.addons.file_sel = st.addons.file_sel.min(files.len() - 1);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        small_head(ui, "Files");
        for (i, f) in files.iter().enumerate() {
            let on = st.addons.file_sel == i;
            let t = format!("{} · {}  {} lines", layout_name(f.layout), f.path, f.contents.lines().count());
            if ui.add(egui::Button::new(RichText::new(t).size(crate::theme::pt(11.5)).color(if on { crate::theme::STRONG() } else { TEXT() })).fill(if on { crate::theme::ON() } else { BG_INPUT() })).clicked() {
                st.addons.file_sel = i;
            }
        }
    });
    let f = &files[st.addons.file_sel];
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{}/{}", if f.layout == Layout::Fivem { "fivem/<resource>" } else { "lml/<package>" }, f.path)).monospace().size(crate::theme::pt(11.0)).color(crate::theme::MONO_ACCENT()));
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(f.contents.clone());
            st.addons.msg = Some((format!("Copied {} ({} bytes)", f.path, f.contents.len()), GREEN()));
        }
        if !f.fxmanifest.is_empty() {
            chip(ui, &format!("fxmanifest + {}", f.fxmanifest.len()), TEXT_DIM()).on_hover_text(f.fxmanifest.join("\n"));
        }
    });
    egui::Frame::new().fill(BG_INPUT()).stroke(Stroke::new(1.0, BORDER())).corner_radius(crate::theme::rad(4)).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
        egui::ScrollArea::both().id_salt(("addon_file", id, st.addons.file_sel)).auto_shrink([false, false]).show(ui, |ui| {
            let mut t = f.contents.as_str();
            ui.add(egui::TextEdit::multiline(&mut t).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).code_editor());
        });
    });
}

// ======================================================================= manager window

pub fn tools_menu(st: &mut State, ui: &mut egui::Ui) {
    let r = crate::menu::btn(ui, "panel.addons", "Add-ons…");
    crate::ui_script::probe_in(ui, "menu_addons", r.rect);
    if r.on_hover_text("Install, enable and manage add-ons (ULC for FiveM, …)").clicked() {
        st.addons.manager_open = true;
        ensure_manager(st);
        ui.close();
    }
    let r = crate::menu::btn(ui, "panel.lods", "Auto-LOD…");
    crate::ui_script::probe_in(ui, "menu_lods", r.rect);
    if r.on_hover_text("Plan, generate and review L1-L4").clicked() {
        crate::lod_panel::open_tab(st);
        ui.close();
    }
}

pub fn manager_window(st: &mut State, ctx: &egui::Context) {
    if !st.addons.manager_open {
        return;
    }
    st.addons.asked = true;
    ensure_manager(st);
    let mut open = true;
    let screen = ctx.content_rect();
    let size = Vec2::new(860.0f32.min(screen.width() - 40.0), 560.0f32.min(screen.height() - 80.0));
    egui::Window::new(RichText::new("Add-ons").font(FontId::new(crate::theme::pt(14.0), crate::theme::bold())))
        .id(egui::Id::unique("addons_manager"))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size(size)
        .default_pos(screen.center() - size * 0.5)
        .fade_in(false)
        .show(ctx, |ui| manager_ui(st, ui));
    st.addons.manager_open &= open;
}

fn manager_ui(st: &mut State, ui: &mut egui::Ui) {
    let Some(mgr) = st.addons.mgr.as_ref() else {
        ui.label(RichText::new(st.addons.mgr_err.clone().unwrap_or_default()).color(RED()));
        return;
    };
    let list: Vec<AddonInfo> = mgr.list().to_vec();
    let root = mgr.root().to_path_buf();
    let scene_overrides = doc(st).map(upfit_addons::manager::project_overrides).unwrap_or_default();
    let enabled_here: BTreeSet<String> = doc(st).map(|d| mgr.enabled_for(d).iter().filter(|a| !mgr.needs_edit_consent(a.id())).map(|a| a.id().to_string()).collect()).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        if ui.button("Install from folder…").clicked() {
            if let Some(p) = rfd::FileDialog::new().set_title("Add-on folder (with addon.toml)").pick_folder() {
                install(st, &p);
            }
        }
        if ui.button("Install from .zip…").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("Add-on zip", &["zip"]).pick_file() {
                install(st, &p);
            }
        }
        if ui.button("Rescan").clicked() {
            if let Some(m) = st.addons.mgr.as_mut() {
                let _ = m.rescan();
            }
            st.addons.loaded_for = None;
            crate::addon_tools::restart_all(st);
        }
        // a Close button (scripted runs close the window with a real click)
        let c = ui.button("Close");
        crate::ui_script::probe("addons_close", c.rect);
        if c.clicked() {
            st.addons.manager_open = false;
        }
        ui.label(RichText::new(format!("folder {}", root.display())).monospace().size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
    });
    if let Some((m, c)) = st.addons.msg.clone() {
        ui.add(egui::Label::new(RichText::new(m).size(crate::theme::pt(11.0)).color(c)).wrap());
    }
    ui.separator();
    kept_off_ui(st, ui, "manager");
    if st.addons.sel.as_ref().is_none_or(|s| !list.iter().any(|a| a.id() == s)) {
        st.addons.sel = list.first().map(|a| a.id().to_string());
    }
    let h = ui.available_height();
    ui.horizontal_top(|ui| {
        // list
        ui.allocate_ui_with_layout(Vec2::new(300.0, h), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(300.0);
            egui::ScrollArea::vertical().id_salt("addon_list").auto_shrink([false, false]).show(ui, |ui| {
                for a in &list {
                    let on = st.addons.sel.as_deref() == Some(a.id());
                    let (t, c) = status_chip(a, enabled_here.contains(a.id()));
                    let resp = egui::Frame::new()
                        .fill(if on { ACCENT().gamma_multiply(0.18) } else { BG_RAISED() })
                        .stroke(Stroke::new(1.0, if on { crate::theme::FOCUS() } else { BORDER() }))
                        .corner_radius(crate::theme::rad(5))
                        .inner_margin(egui::Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                crate::icons::show(ui, &format!("addon.{}", a.id()), 20.0, if on { TEXT() } else { TEXT_DIM() });
                                ui.add(egui::Label::new(RichText::new(&a.manifest.name).font(FontId::new(crate::theme::pt(12.5), crate::theme::bold())).color(TEXT())).truncate());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    chip(ui, t, c);
                                });
                            });
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("v{} · {}", a.manifest.version, if a.source == Source::BuiltIn { "built-in" } else { "installed" })).size(crate::theme::pt(10.5)).color(TEXT_DIM()));
                                if let Some(v) = scene_overrides.get(a.id()) {
                                    chip(ui, if *v { "PROJECT: ON" } else { "PROJECT: OFF" }, ACCENT());
                                }
                            });
                        })
                        .response;
                    crate::ui_script::probe(&format!("addon_row_{}", a.id()), resp.rect);
                    if ui.interact(resp.rect, ui.make_persistent_id(("addon_row", a.id())), Sense::click()).clicked() {
                        st.addons.sel = Some(a.id().to_string());
                    }
                    ui.add_space(3.0);
                }
                if list.is_empty() {
                    ui.label(RichText::new("No add-ons found.").color(TEXT_DIM()));
                }
            });
        });
        ui.separator();
        // details
        ui.vertical(|ui| {
            let Some(a) = list.iter().find(|a| Some(a.id()) == st.addons.sel.as_deref()).cloned() else { return };
            details(st, ui, &a, enabled_here.contains(a.id()), scene_overrides.get(a.id()).copied());
        });
    });
}

fn details(st: &mut State, ui: &mut egui::Ui, a: &AddonInfo, here: bool, project: Option<bool>) {
    let m = &a.manifest;
    let (t, c) = status_chip(a, here);
    ui.horizontal_wrapped(|ui| {
        crate::icons::show(ui, &format!("addon.{}", a.id()), 24.0, TEXT());
        ui.label(RichText::new(&m.name).font(FontId::new(crate::theme::pt(16.0), crate::theme::bold())).color(TEXT()));
        chip(ui, t, c);
        chip(ui, if a.source == Source::BuiltIn { "BUILT-IN" } else { "INSTALLED" }, TEXT_DIM());
        if a.shadows_builtin {
            chip(ui, "OVERRIDES BUILT-IN", ORANGE());
        }
    });
    egui::Grid::new("addon_facts").num_columns(2).spacing([12.0, 3.0]).show(ui, |ui| {
        let kv = |ui: &mut egui::Ui, k: &str, v: String| {
            ui.label(RichText::new(k).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
            ui.add(egui::Label::new(RichText::new(v).size(crate::theme::pt(11.5)).color(TEXT())).truncate());
            ui.end_row();
        };
        kv(ui, "id", m.id.clone());
        kv(ui, "version", m.version.clone());
        kv(ui, "author", if m.authors.is_empty() { "-".into() } else { m.authors.join(", ") });
        kv(ui, "licence", if m.licence.is_empty() { "-".into() } else { m.licence.clone() });
        kv(ui, "host API", if a.native { "built into Upfit (Rust code, no script)".into() } else { m.upfit_api.clone() });
        if a.native {
            // Rust code inside Upfit, no script
            kv(ui, "uses", "own panel, menus, tree, viewport, checks, export step".into());
        }
        if let Some(d) = &a.dir {
            kv(ui, "folder", d.display().to_string());
        }
    });
    if !m.description.is_empty() {
        ui.add(egui::Label::new(RichText::new(&m.description).size(crate::theme::pt(12.0)).color(TEXT_DIM())).wrap());
    }
    // what the add-on may do, in plain words (orange = changes the model)
    if !a.native {
        ui.add_space(4.0);
        small_head(ui, "What it can do");
        let r = ui.scope(|ui| crate::addon_tools::capability_rows(ui, m)).response;
        crate::ui_script::probe(&format!("addon_caps_{}", a.id()), r.rect);
        if crate::addon_tools::needs_consent(st, a) {
            ui.add(egui::Label::new(RichText::new("Not allowed yet: Upfit asks you once when you switch it on.").size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
        }
    }
    scripts_row(st, ui, a);
    // a project holding kits while Mod kits is off gets the host's one notice here
    if a.id() == upfit_addons::native::MODKITS {
        ui.add_space(4.0);
        crate::modkit_ui::off_notice_card(st, ui, "addon_modkits_switch_on");
    }
    if let Status::Incompatible(e) | Status::Broken(e) = &a.status {
        egui::Frame::new().fill(RED().gamma_multiply(0.1)).corner_radius(crate::theme::rad(4)).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Error details").font(FontId::new(crate::theme::pt(11.0), crate::theme::bold())).color(RED()));
            ui.add(egui::Label::new(RichText::new(e).monospace().size(crate::theme::pt(11.0)).color(TEXT())).wrap());
        });
    }
    if let Some(l) = st.addons.loaded.get(a.id()) {
        script_errors_ui(ui, &format!("manager_{}", a.id()), &l.errors);
    }
    ui.add_space(6.0);
    let ok = a.is_ok();
    ui.horizontal_wrapped(|ui| {
        small_head(ui, "For me (all projects)");
        let label = if a.enabled { "Disable" } else { "Enable" };
        let r = ui.add_enabled(ok, egui::Button::new(label));
        crate::ui_script::probe(&format!("addon_toggle_{}", a.id()), r.rect);
        if r.clicked() {
            set_user_enabled(st, a.id(), !a.enabled);
        }
    });
    ui.horizontal_wrapped(|ui| {
        small_head(ui, "This project");
        let has_doc = doc(st).is_some();
        for (v, t) in [(None, "follow my setting"), (Some(true), "on"), (Some(false), "off")] {
            let r = ui.add_enabled(ok && has_doc, egui::Button::selectable(project == v, t));
            crate::ui_script::probe(&format!("addon_project_{}_{}", if v.is_none() { "follow" } else { t }, a.id()), r.rect);
            if r.on_hover_text("stored in the project (one undo step)").clicked() && (project != v || v == Some(true) && crate::addon_tools::needs_consent(st, a)) {
                set_project_enabled(st, a.id(), v);
            }
        }
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.add_enabled(a.source == Source::User, egui::Button::new("Uninstall (park)")).on_hover_text("moves the folder to <add-ons>/parked/ (never deleted)").clicked() {
            let id = a.id().to_string();
            let r = st.addons.mgr.as_mut().map(|m| m.uninstall(&id));
            st.addons.msg = Some(match r {
                Some(Ok(p)) => (format!("Uninstalled {id}: parked at {}", p.display()), GREEN()),
                Some(Err(e)) => (format!("Uninstall {id}: {e}"), RED()),
                None => ("no manager".into(), RED()),
            });
            st.addons.loaded_for = None;
        }
        // scriptable add-ons have their own tab
        if crate::addon_tools::has_panel(st, a.id()) {
            let r = ui.button("Open its panel");
            crate::ui_script::probe(&format!("addon_open_panel_{}", a.id()), r.rect);
            if r.clicked() {
                crate::addon_tools::open_panel(st, a.id());
            }
        }
        if a.is_ok() && here && st.addons.loaded.get(a.id()).is_some_and(|l| crate::addon_tools::uses_forms(l.addon.manifest())) && ui.button("Open in the Add-ons tab").clicked() {
            st.addons.tab_addon = Some(a.id().to_string());
            st.props_tab_request = Some(Tab::Addons);
        }
    });
}

/// Add-ons the open project switches on although the user switched them off. They stay
/// off; this says so and offers the switch. Drawn where add-ons are listed.
fn kept_off_ui(st: &mut State, ui: &mut egui::Ui, place: &str) {
    let ids = match (&st.addons.mgr, doc(st)) {
        (Some(m), Some(d)) => m.kept_off(d),
        _ => return,
    };
    for id in ids {
        let name = crate::scripts_ui::addon_name(st, &id);
        let r = egui::Frame::new().fill(ORANGE().gamma_multiply(0.1)).corner_radius(crate::theme::rad(4)).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::Label::new(RichText::new(format!("This project wants {name}, but you switched it off, so it does nothing here.")).size(crate::theme::pt(11.5)).color(TEXT())).wrap());
                let b = ui.button("Switch it on");
                crate::ui_script::probe(&format!("kept_off_on_{place}_{id}"), b.rect);
                if b.on_hover_text("For all your projects, like Enable in the Add-ons window").clicked() {
                    set_user_enabled(st, &id, true);
                }
            });
        });
        crate::ui_script::probe(&format!("kept_off_{place}_{id}"), r.response.rect);
        ui.add_space(3.0);
    }
}

/// May its scripts go into exports? With a way to take the permission back.
fn scripts_row(st: &mut State, ui: &mut egui::Ui, a: &AddonInfo) {
    if a.native || !a.is_ok() || !a.manifest.has(upfit_sdk::Capability::ExportScripts) {
        return;
    }
    let allowed = st.addons.mgr.as_ref().is_some_and(|m| m.may_ship_scripts(a.id()));
    ui.add_space(4.0);
    small_head(ui, "Scripts in exports");
    let text = match (a.source == Source::BuiltIn, allowed) {
        (true, _) => "Allowed: it is part of Upfit.",
        (_, true) => "Allowed by you: its scripts go into the packages you build.",
        (_, false) => "Not allowed yet: Upfit asks before an export that would contain its scripts.",
    };
    ui.horizontal_wrapped(|ui| {
        let r = ui.add(egui::Label::new(RichText::new(text).size(crate::theme::pt(11.5)).color(if allowed { TEXT() } else { TEXT_DIM() })).wrap());
        crate::ui_script::probe(&format!("addon_scripts_{}_{}", if allowed { "yes" } else { "no" }, a.id()), r.rect);
        if allowed && a.source == Source::User {
            let b = ui.button("Take back");
            crate::ui_script::probe(&format!("addon_scripts_revoke_{}", a.id()), b.rect);
            if b.on_hover_text("The next export asks again. Packages that are already built are not changed.").clicked() {
                st.addons.msg = Some(match crate::scripts_ui::set_allowed(st, a.id(), false) {
                    Ok(()) => (format!("{} may no longer put scripts into exports.", a.manifest.name), GREEN()),
                    Err(e) => (format!("{}: the change could not be saved ({e})", a.manifest.name), RED()),
                });
            }
        }
    });
}

pub fn install(st: &mut State, p: &std::path::Path) {
    let r = st.addons.mgr.as_mut().map(|m| m.install_with(p, InstallOptions { replace: true, allow_downgrade: false }));
    let installed = r.as_ref().and_then(|r| r.as_ref().ok()).map(|i| i.0.id().to_string());
    st.addons.msg = Some(match r {
        Some(Ok((info, skipped))) => {
            st.addons.sel = Some(info.id().to_string());
            let t = format!("Installed {} {} from {}", info.manifest.name, info.manifest.version, p.display());
            // say what of the zip is not there
            if skipped.is_empty() {
                (t, GREEN())
            } else {
                let more = if skipped.len() > 8 { format!(" and {} more", skipped.len() - 8) } else { String::new() };
                (format!("{t}. Not installed, because an add-on is text files only: {}{more}", skipped.iter().take(8).cloned().collect::<Vec<_>>().join(", ")), ORANGE())
            }
        }
        Some(Err(e)) => (format!("Install from {} failed: {e}", p.display()), RED()),
        None => ("no manager".into(), RED()),
    });
    st.addons.log.push(st.addons.msg.as_ref().unwrap().0.clone());
    st.addons.loaded_for = None;
    // a fresh install is switched on by the core; one that changes the model waits
    // for the user's answer first
    if let Some(id) = installed {
        if crate::addon_tools::ask_consent(st, &id, false) {
            if let Some(m) = st.addons.mgr.as_mut() {
                let _ = m.set_enabled(&id, false);
            }
        }
        crate::addon_tools::restart_all(st);
    }
}

/// The answer to "This add-on can change your model": Allow is remembered and switches it on,
/// Keep off leaves it off.
pub fn finish_consent(st: &mut State, id: &str, allow: bool, project: bool) {
    let name = st.addons.mgr.as_ref().and_then(|m| m.get(id)).map(|a| a.manifest.name.clone()).unwrap_or_else(|| id.to_string());
    if !allow {
        st.addons.msg = Some((format!("{name} stays off."), TEXT_DIM()));
        return;
    }
    let saved = st.addons.mgr.as_mut().map(|m| m.set_edit_consent(id, true));
    if let Some(Err(e)) = saved {
        st.addons.msg = Some((format!("{name}: your answer could not be saved ({e})"), RED()));
        return;
    }
    if project {
        set_project_enabled(st, id, Some(true));
    } else {
        set_user_enabled(st, id, true);
    }
    // the user's own switch wins over the project's
    let off = project && doc(st).zip(st.addons.mgr.as_ref()).is_some_and(|(d, m)| m.kept_off(d).iter().any(|k| k == id));
    st.addons.msg = Some(if off { (format!("{name} is allowed, but it is switched off for all your projects."), TEXT_DIM()) } else { (format!("{name} is on."), GREEN()) });
}

pub fn set_user_enabled(st: &mut State, id: &str, on: bool) {
    // an installed add-on that changes the model is confirmed once
    if on && crate::addon_tools::ask_consent(st, id, false) {
        return;
    }
    let r = st.addons.mgr.as_mut().map(|m| m.set_enabled(id, on));
    if let Some(Err(e)) = r {
        st.addons.msg = Some((format!("{id}: {e}"), RED()));
    }
    st.addons.loaded_for = None;
}

pub fn set_project_enabled(st: &mut State, id: &str, v: Option<bool>) {
    if v == Some(true) && crate::addon_tools::ask_consent(st, id, true) {
        return;
    }
    let e = doc(st).and_then(|d| upfit_addons::project_enable_edit(d, id, v));
    if let Some(e) = e {
        st.apply_edit(e, None);
        st.addons.loaded_for = None;
    }
}

// ======================================================================= export tab

/// Export tab: one line per enabled add-on with the files it contributes + warnings.
pub fn export_lines(st: &mut State, ui: &mut egui::Ui) {
    if !in_use(st) || !ensure_manager(st) {
        return;
    }
    kept_off_ui(st, ui, "export");
    if st.addons.loaded.is_empty() {
        sync_loaded(st);
        refresh_scripts(st);
    }
    if st.addons.loaded.is_empty() {
        return;
    }
    crate::theme::sub(ui, "Add-ons");
    let rows: Vec<(String, String, Vec<ExportFile>, usize, usize, bool)> = st
        .addons
        .loaded
        .iter()
        .map(|(id, l)| (id.clone(), l.name.clone(), l.files.clone(), l.findings.iter().filter(|f| f.severity == Severity::Error).count(), l.findings.iter().filter(|f| f.severity == Severity::Warning).count(), prop_text(st, id).is_some()))
        .collect();
    for (id, name, files, e, w, has_data) in rows {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new(&name).size(crate::theme::pt(12.0)).color(TEXT()));
            for lay in [Layout::Lml, Layout::Fivem] {
                let fs: Vec<&ExportFile> = files.iter().filter(|f| f.layout == lay).collect();
                if !fs.is_empty() {
                    chip(ui, &format!("{} +{}", layout_name(lay), fs.len()), ACCENT()).on_hover_text(fs.iter().map(|f| f.path.clone()).collect::<Vec<_>>().join("\n"));
                }
            }
            if files.is_empty() {
                chip(ui, "NO FILES", TEXT_DIM());
            } else if !has_data {
                chip(ui, "NOT SET UP", TEXT_DIM()).on_hover_text("Nothing is written yet. Open the add-on and fill in its form.");
            }
            if e > 0 {
                chip(ui, &format!("{e} ERROR{}", if e == 1 { "" } else { "S" }), RED());
            }
            if w > 0 {
                chip(ui, &format!("{w} WARNING{}", if w == 1 { "" } else { "S" }), ORANGE());
            }
            if ui.small_button("Open").clicked() {
                st.addons.tab_addon = Some(id.clone());
                st.addons.view = View::Export;
                st.props_tab_request = Some(Tab::Addons);
            }
        });
    }
}

// ======================================================================= CLI

/// At load: install / enable / project enable, open manager; form sets + states + views.
pub fn apply_cli(st: &mut State) -> Vec<String> {
    let a = st.args.clone();
    let mut out = vec![];
    for spec in &a.rig_parent {
        out.push(rig_parent(st, spec).unwrap_or_else(|e| format!("--rig-parent {spec}: {e}")));
    }
    let any = a.addon_root.is_some() || a.addons_manager || !a.addon_enable.is_empty() || !a.addon_set.is_empty() || !a.addon_state.is_empty() || a.tab.as_deref() == Some("addons");
    if !any {
        return out;
    }
    st.addons.asked = true;
    if !ensure_manager(st) {
        out.push(format!("manager: {}", st.addons.mgr_err.clone().unwrap_or_default()));
        return out;
    }
    for p in &a.addon_install {
        install(st, p);
        out.push(st.addons.msg.as_ref().map(|m| m.0.clone()).unwrap_or_default());
    }
    for id in &a.addon_enable {
        set_user_enabled(st, id, true);
        out.push(format!("enable {id}: {}", if st.addons.mgr.as_ref().and_then(|m| m.get(id)).is_some_and(|x| x.enabled) { "on" } else { "FAILED" }));
    }
    for id in &a.addon_project_off {
        set_project_enabled(st, id, Some(false));
        out.push(format!("project override {id}: off"));
    }
    st.addons.manager_open |= a.addons_manager;
    if let Some(s) = &a.addon_select {
        st.addons.sel = Some(s.clone());
        st.addons.tab_addon = Some(s.clone());
    }
    sync_loaded(st);
    for spec in &a.addon_set {
        out.push(match cli_set(st, spec) {
            Ok(m) => m,
            Err(e) => format!("--addon-set {spec}: {e}"),
        });
    }
    for spec in &a.addon_import {
        let r = (|| -> Result<String, String> {
            let (id, rest) = spec.split_once(':').ok_or("expected ID:IMPORTER=PATH")?;
            let (imp, path) = rest.split_once('=').ok_or("expected ID:IMPORTER=PATH")?;
            import_file(st, id, imp, std::path::Path::new(path))
        })();
        out.push(r.unwrap_or_else(|e| format!("--addon-import {spec}: {e}")));
    }
    refresh_scripts(st);
    out.push(format!("model extras {:?} · sirens {:?}", st.addons.lists.extras.iter().map(|e| e.1.clone()).collect::<Vec<_>>(), st.addons.lists.sirens.iter().map(|e| e.0).collect::<Vec<_>>()));
    for spec in &a.addon_state {
        let r = spec.split_once(':').ok_or("expected ID:STATE".to_string()).and_then(|(id, s)| apply_state(st, id, s));
        out.push(r.map(|m| format!("state {m}")).unwrap_or_else(|e| format!("--addon-state {spec}: {e}")));
    }
    match a.addon_view.as_deref() {
        Some("export") => st.addons.view = View::Export,
        Some("form") | None => {}
        Some(v) => out.push(format!("--addon-view {v}: expected form|export")),
    }
    if let Some(f) = a.addon_file {
        st.addons.file_sel = f;
    }
    if let Some(f) = &a.addon_focus {
        forms::request_scroll(f);
    }
    if a.tab.as_deref() == Some("addons") {
        st.props_tab_request = Some(Tab::Addons);
    }
    for (id, l) in &st.addons.loaded {
        out.push(format!("{id}: {} findings ({}), {} states ({}), files {}", l.findings.len(), l.findings.iter().map(|f| f.code.clone()).collect::<Vec<_>>().join(" "), l.states.len(), l.states.iter().map(|s| s.id.clone()).collect::<Vec<_>>().join(", "), l.files.iter().map(|f| format!("{}:{}", layout_name(f.layout), f.path)).collect::<Vec<_>>().join(", ")));
    }
    st.addons.cli_done = true;
    out
}

/// `ID:FIELD=VALUE` / `ID:FORM.FIELD=VALUE` / `ID:list[i].sub=VALUE` -> one commit.
pub fn cli_set(st: &mut State, spec: &str) -> Result<String, String> {
    let (id, rest) = spec.split_once(':').ok_or("expected ID:FIELD=VALUE")?;
    let (field, value) = rest.split_once('=').ok_or("expected ID:FIELD=VALUE")?;
    let l = st.addons.loaded.get_mut(id).ok_or(format!("add-on {id} is not enabled"))?;
    let forms_ = l.addon.forms().to_vec();
    let (form, fname) = match field.split_once('.') {
        Some((f, x)) if forms_.iter().any(|s| s.id == f) => (forms_.iter().find(|s| s.id == f).unwrap(), x),
        _ => {
            let top = field.split('[').next().unwrap_or(field);
            (forms_.iter().find(|s| s.field(top).is_some()).ok_or(format!("no form of {id} has field {top}"))?, field)
        }
    };
    if !l.data.is_object() {
        l.data = Value::Object(Default::default());
    }
    let fd = l.data.as_object_mut().unwrap().entry(form.id.clone()).or_insert_with(|| form.defaults());
    forms::set_from_text(form, fd, fname, value)?;
    let ok = commit(st, id, &format!("{fname} = {value}"));
    Ok(format!("set {id}:{fname} = {value} ({}; undo depth {})", if ok { "one undo step" } else { "no change" }, st.history.undo_depth()))
}

fn cli_followups(_st: &mut State) {}

/// Test rig for the preview shots (`--rig-parent "siren1-8=extra_1"`): reparent nodes keeping
/// their world placement (one undo step each), so ULC sees sirens under an extra.
pub fn rig_parent(st: &mut State, spec: &str) -> Result<String, String> {
    use upfit_scene::edit::SceneEdit;
    use upfit_scene::edit_rig::{find_by_name, RigEdit};
    let (nodes, parent) = spec.split_once('=').ok_or("expected NODES=PARENT")?;
    let mut names = vec![];
    for n in nodes.split([';', ',']).map(str::trim).filter(|x| !x.is_empty()) {
        // `siren1-8` range
        let digits = n.trim_start_matches(|c: char| !c.is_ascii_digit());
        let stem = &n[..n.len() - digits.len()];
        match digits.split_once('-') {
            Some((a, b)) => {
                let (a, b): (u32, u32) = (a.parse().map_err(|_| "bad range")?, b.parse().map_err(|_| "bad range")?);
                names.extend((a..=b).map(|k| format!("{stem}{k}")));
            }
            None => names.push(n.to_string()),
        }
    }
    let mut done = 0;
    for name in &names {
        let d = st.scene.as_ref().and_then(|s| s.doc.as_ref()).ok_or("no document")?;
        let p = find_by_name(d, parent).ok_or(format!("no node {parent}"))?;
        let n = find_by_name(d, name).ok_or(format!("no node {name}"))?;
        let cur = d.nodes[n].parent;
        let sibs = match cur {
            Some(c) => &d.nodes[c].children,
            None => &d.roots,
        };
        let from_pos = sibs.iter().position(|&c| c == n).ok_or("bad tree")?;
        let to_local = d.world_transform(p).inverse() * d.world_transform(n);
        let e = SceneEdit::Batch {
            label: format!("Parent {name} to {parent}"),
            edits: vec![
                SceneEdit::Rig(Box::new(RigEdit::Reparent { node: n, from_parent: cur, from_pos, to_parent: Some(p), to_pos: 0 })),
                SceneEdit::Rig(Box::new(RigEdit::SetTransform { node: n, from: d.nodes[n].local, to: to_local })),
            ],
        };
        if st.apply_edit(e, None) {
            done += 1;
        }
    }
    Ok(format!("--rig-parent {spec}: {done}/{} reparented", names.len()))
}

/// `until:` conditions of `--ui-script`.
pub fn until(st: &State, cond: &str) -> Option<bool> {
    let (c, v) = cond.split_once('=').unwrap_or((cond, ""));
    Some(match c {
        "addon-committed" => st.addons.loaded.values().map(|l| l.commits).sum::<usize>() >= v.parse().unwrap_or(1),
        "addon-idle" => !st.addons.loaded.values().any(|l| l.debounce.pending()),
        _ => return None,
    })
}

pub fn dump(st: &State) -> String {
    let parts: Vec<String> = st
        .addons
        .loaded
        .iter()
        .map(|(id, l)| {
            let stored = prop_text(st, id).map(|t| t.len()).unwrap_or(0);
            format!("{id}: commits {}, pending {}, stored {} bytes, findings {}, active state {:?}", l.commits, l.debounce.pending(), stored, l.findings.len(), st.addons.active_state.as_ref().filter(|s| &s.0 == id).map(|s| s.1.clone()))
        })
        .collect();
    format!("addons: {}; extras_on {:?}; siren mask {:?}", parts.join(" | "), st.meta.extras_on, st.lighting.siren_mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(on: &[u32], off: &[u32], lit: &[u32], steady: &[u32]) -> PreviewState {
        PreviewState { id: "s".into(), label: "S".into(), extras_on: on.to_vec(), extras_off: off.to_vec(), sirens_lit: lit.to_vec(), sirens_steady: steady.to_vec(), help: String::new(), pattern: None }
    }

    #[test]
    fn preview_state_maps_to_extras_and_sirens() {
        let model_extras = [1, 2, 3, 5];
        let model_sirens = [1, 2, 3, 4];
        let stage2 = state(&[1, 2], &[5], &[1, 2, 3], &[4]);
        let park = state(&[3], &[], &[], &[4]);
        let horn = state(&[7], &[], &[], &[]);
        let managed = managed_extras(&[stage2.clone(), park.clone(), horn.clone()]);
        assert_eq!(managed, BTreeSet::from([1, 2, 3, 5, 7]));
        let p = plan_preview(&stage2, &model_extras, &model_sirens, &managed);
        assert_eq!(p.extras, BTreeMap::from([(1, true), (2, true), (3, false), (5, false)]));
        assert_eq!(p.lit, BTreeSet::from([1, 2, 3]));
        assert_eq!(p.steady, BTreeSet::from([4]));
        assert!(p.sirens_on);
        assert!(p.missing_extras.is_empty() && p.missing_sirens.is_empty());
        let p = plan_preview(&park, &model_extras, &model_sirens, &managed);
        assert_eq!(p.extras.get(&3), Some(&true));
        assert_eq!(p.extras.get(&1), Some(&false), "managed extras the state does not turn on are off");
        assert!(p.lit.is_empty() && p.steady == BTreeSet::from([4]));
        // a state naming an extra / siren the model lacks reports it, lights nothing
        let p = plan_preview(&horn, &model_extras, &[], &managed);
        assert_eq!(p.missing_extras, vec![7]);
        assert!(!p.sirens_on);
        let p = plan_preview(&state(&[], &[], &[9], &[9]), &model_extras, &model_sirens, &BTreeSet::new());
        assert!(p.lit.is_empty(), "steady wins over lit");
        assert_eq!(p.steady, BTreeSet::from([9]));
        assert_eq!(p.missing_sirens, vec![9]);
        assert!(p.extras.is_empty(), "no managed extras: untouched");
    }

    #[test]
    fn manager_status_chips() {
        let m = upfit_sdk::Manifest { id: "x1".into(), name: "X".into(), version: "1.0.0".into(), authors: vec![], licence: "MIT".into(), description: String::new(), upfit_api: "1".into(), entry: "main.lua".into(), capabilities: vec![], homepage: None };
        let mut a = AddonInfo { manifest: m, source: Source::User, dir: None, enabled: true, status: Status::Ok, shadows_builtin: false, native: false };
        assert_eq!(status_chip(&a, true).0, "ENABLED");
        assert_eq!(status_chip(&a, false).0, "DISABLED");
        a.status = Status::Incompatible("api 2".into());
        assert_eq!(status_chip(&a, true).0, "INCOMPATIBLE");
        a.status = Status::Broken("syntax".into());
        assert_eq!(status_chip(&a, true).0, "ERROR");
    }
}
