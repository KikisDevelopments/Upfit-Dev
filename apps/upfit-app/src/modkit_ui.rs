//! Mod kits panel, the "Make a mod part" wizard, the mod-shop preview, kit ids /
//! folder scan, import of existing kits, export listing and kit findings in Preflight.
//!
//! Every kit fact (slots, bones, templates, naming, validation, preview visibility, scan,
//! import, edits) comes from the core through [`crate::kit_api`]; this file is only UI.
//! Every change is ONE undo step (one `SceneEdit` through `State::apply_edit`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use upfit_scene::edit::SceneEdit;

use crate::app::{State, Tab};
use crate::kit_api::{self as ka, Kit, Layout, Level, Scan};
use crate::theme::{ACCENT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::theme::{card, section};

#[allow(non_snake_case)]

fn RED() -> Color32 {

    crate::theme::error_or(Color32::from_rgb(0xE5, 0x4B, 0x4B))

}
#[allow(non_snake_case)]
fn GREEN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x6A))
}
/// Mod-part marker colour (tree icon, preview badge, bone ring).
#[allow(non_snake_case)]
pub fn MOD() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xE0, 0x9A, 0x2E))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PickFor {
    #[default]
    None,
    Hides,
    Linked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PreviewMode {
    /// per-slot choice (stepper)
    #[default]
    Choice,
    /// every mod part shown, nothing hidden
    All,
    /// every mod part hidden
    Stock,
}

#[derive(Clone, Debug, Default)]
pub struct Wizard {
    pub step: usize,
    /// node indices of the parts (click order)
    pub parts: Vec<usize>,
    pub several: bool,
    pub template: Option<String>,
    pub slot: String,
    pub bone: String,
    pub word: String,
    pub label: String,
    pub model: String,
    /// turn-off bones
    pub hides: Vec<String>,
    /// linked parts (node indices)
    pub linked: Vec<usize>,
    pub picking: PickFor,
    /// selection seen last frame while picking (a change adds the newly picked part)
    seen: Option<usize>,
    /// target kit (None = a new kit is made)
    pub kit: Option<usize>,
    pub error: Option<String>,
}

pub const STEPS: [&str; 5] = ["What is it", "Where", "Name", "Hide / link", "Check"];

#[derive(Default)]
pub struct ImportWin {
    pub file: String,
    pub result: Option<ka::ImportResult>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct ModKitUi {
    pub kit: usize,
    pub entry: Option<usize>,
    pub wizard: Option<Wizard>,
    pub preview: bool,
    pub mode: PreviewMode,
    /// slot -> chosen option (0 = stock, n = n-th entry of that slot)
    pub choice: BTreeMap<String, usize>,
    pub tint: bool,
    /// document nodes hidden by the preview
    pub hidden: BTreeSet<usize>,
    /// nodes drawn see-through by the wizard's "disappear" list
    pub ghost: BTreeSet<usize>,
    /// node -> marker tooltip (top nodes of mod parts)
    pub mod_nodes: BTreeMap<usize, String>,
    /// every node inside a mod part (tint)
    pub in_mod: BTreeSet<usize>,
    cache_key: u64,
    cache: Vec<Kit>,
    pub scan: Option<Scan>,
    scan_for: Option<String>,
    pub scan_err: Option<String>,
    pub import: Option<ImportWin>,
    pub layout_fivem: bool,
    /// the panel was drawn this frame (leaving it ends the preview)
    drawn: bool,
    /// the panel was drawn last frame (the tint only shows while the panel is open)
    live: bool,
    pub log: Vec<String>,
    /// a "go to" asked to scroll to this entry
    scroll_to: Option<(usize, usize)>,
    /// visibility hash before the preview started (restore check)
    pub vis_before: Option<u64>,
    /// The Mod kits add-on is switched off (user setting or project override).
    /// Default false = on, as before.
    pub addon_off: bool,
    /// the user switch read from `<add-ons root>/addons.json` while the manager is closed
    user_flag: Option<Option<bool>>,
    /// the Mod kits dock tab exists (written by the app each frame; script dumps)
    pub tab_present: bool,
}

/// Hash of the stored kit data only: the `upfit.kits` text and every node's mod flag
/// (proof that switching the add-on never changes it).
pub fn kit_data_hash(st: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Some(d) = doc(st) {
        d.prop(upfit_meta::kits::PROP_KITS).hash(&mut h);
        for n in &d.nodes {
            n.props.iter().filter(|(k, _)| k == upfit_meta::kits::NODE_PROP_MOD).for_each(|p| p.hash(&mut h));
        }
    }
    h.finish()
}

/// `probes:` dump tail: switch, tab, notice, kit data hash, kit counts.
pub fn addon_dump(st: &State) -> String {
    let s = doc(st).and_then(upfit_addons::native::kit_summary).unwrap_or_default();
    format!(
        "{} | tab {} | notice {} | kit-data {:016x} ({} kit(s), {} option(s), {} mod part(s)) | wizard {} | preview {} | last build {}",
        if on(st) { "ON" } else { "OFF" },
        if st.modkit.tab_present { "shown" } else { "absent" },
        usize::from(off_notice(st).is_some()),
        kit_data_hash(st),
        s.kits,
        s.options,
        s.mod_parts,
        if st.modkit.wizard.is_some() { "open" } else { "closed" },
        st.modkit.preview,
        st.export.report.as_ref().map(|r| format!("{} file(s), report: {:?}", r.files.len(), r.warnings.iter().find(|w| w.contains("plain car")))).unwrap_or_else(|| "-".into())
    )
}

// ------------------------------------------------------------------- add-on switch

/// The Mod kits add-on is on (every entry point checks this).
pub fn on(st: &State) -> bool {
    !st.modkit.addon_off
}

/// Effective switch now: project override, else the user setting, else on.
fn compute_on(st: &mut State) -> bool {
    use upfit_addons::native::{self, MODKITS};
    let user = match st.addons.mgr.as_ref() {
        Some(m) => m.get(MODKITS).map(|e| e.enabled),
        None => *st.modkit.user_flag.get_or_insert_with(|| {
            let root = st.args.addon_root.clone().unwrap_or_else(upfit_export::game::addons_dir);
            native::user_flag(&root, MODKITS)
        }),
    };
    native::enabled_for(MODKITS, user, doc(st))
}

/// Follow the switch: going off ends the preview, closes the wizard / import window and drops
/// every marker; kit data in the project is never touched.
pub fn follow_switch(st: &mut State) {
    let on = compute_on(st);
    if on != st.modkit.addon_off {
        return;
    }
    st.modkit.addon_off = !on;
    if !on {
        stop_preview(st);
        st.modkit.wizard = None;
        st.modkit.import = None;
        st.modkit.ghost.clear();
    }
    st.draws_dirty = true;
    st.modkit.log.push(format!("Mod kits add-on switched {}", if on { "on" } else { "off" }));
}

/// "Switch Mod kits on": drop this project's "off" override; if the user setting is off as
/// well, switch that on too.
pub fn switch_addon_on(st: &mut State) {
    use upfit_addons::native::MODKITS;
    if doc(st).is_some_and(|d| upfit_addons::project_overrides(d).get(MODKITS) == Some(&false)) {
        crate::addons_ui::set_project_enabled(st, MODKITS, None);
    }
    if !compute_on(st) && crate::addons_ui::ensure_manager(st) {
        crate::addons_ui::set_user_enabled(st, MODKITS, true);
        if doc(st).is_some_and(|d| upfit_addons::project_overrides(d).get(MODKITS) == Some(&false)) {
            crate::addons_ui::set_project_enabled(st, MODKITS, Some(true));
        }
    }
    follow_switch(st);
    st.status = if on(st) { "Mod kits add-on is on: your kits are back".into() } else { "Mod kits add-on could not be switched on (see Tools > Add-ons)".into() };
}

/// The host's notice for a project that holds kits while the add-on is off (None otherwise).
pub fn off_notice(st: &State) -> Option<String> {
    if on(st) {
        return None;
    }
    doc(st).and_then(|d| upfit_addons::native::off_finding(d, false)).map(|f| f.message)
}

/// The notice card with its "Switch Mod kits on" button (Add-ons panel entry, Preflight,
/// Export). Drawn by the host: it is not one of the add-on's own findings.
pub fn off_notice_card(st: &mut State, ui: &mut egui::Ui, probe: &str) {
    let Some(msg) = off_notice(st) else { return };
    let mut go = false;
    egui::Frame::new().fill(ACCENT().gamma_multiply(0.12)).stroke(Stroke::new(1.0, crate::theme::FOCUS().gamma_multiply(0.6))).corner_radius(crate::theme::rad(5)).inner_margin(egui::Margin::symmetric(10, 7)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Mod kits add-on is off").font(FontId::new(crate::theme::pt(13.0), crate::theme::bold())).color(crate::theme::STRONG()));
        ui.add(egui::Label::new(RichText::new(&msg).size(crate::theme::pt(12.0)).color(TEXT())).wrap());
        ui.add_space(3.0);
        let r = ui.add(egui::Button::new(RichText::new("Switch Mod kits on").color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
        crate::ui_script::probe(probe, r.rect);
        go = r.clicked();
    });
    if go {
        switch_addon_on(st);
    }
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// Vehicle model name (what the export uses).
pub fn vehicle(st: &State) -> String {
    crate::meta_panel::current(st).and_then(|(s, _)| upfit_meta::template::model_name(&s)).unwrap_or_else(|| crate::meta_panel::default_name(st))
}

/// The kits of the open document (cached until the document changes).
pub fn kits(st: &mut State) -> Vec<Kit> {
    refresh(st);
    st.modkit.cache.clone()
}

/// Refresh the kit cache + mod-part markers when the document changed.
pub fn refresh(st: &mut State) {
    let Some(d) = doc(st) else {
        st.modkit.cache.clear();
        st.modkit.mod_nodes.clear();
        st.modkit.in_mod.clear();
        st.modkit.cache_key = 0;
        return;
    };
    let key = ka::key(d);
    if key == st.modkit.cache_key {
        return;
    }
    let k = ka::kits(d);
    let mut marks = BTreeMap::new();
    let mut inside = BTreeSet::new();
    for (i, _) in d.nodes.iter().enumerate() {
        if let Some(m) = ka::mod_of(d, i) {
            inside.insert(i);
            let top = d.nodes[i].parent.map(|p| ka::mod_of(d, p).as_deref() != Some(m.as_str())).unwrap_or(true);
            if top {
                let what = k
                    .iter()
                    .find_map(|kit| {
                        kit.entries.iter().find(|e| e.model == m).map(|e| format!("Mod part \"{}\" ({})\nkit {} · id {}\nslot {} · {}", e.label, m, kit.name, kit.id, ka::slot_label(&e.slot), e.slot)).or_else(|| kit.entries.iter().find(|e| e.linked.contains(&m)).map(|e| format!("Linked part {m} of \"{}\"\nkit {} · id {}", e.label, kit.name, kit.id)))
                    })
                    .unwrap_or_else(|| format!("Mod part {m} (not listed in a kit)"));
                marks.insert(i, what);
            }
        }
    }
    st.modkit.cache = k;
    st.modkit.mod_nodes = marks;
    st.modkit.in_mod = inside;
    st.modkit.cache_key = key;
}

/// Apply a core edit as one undo step (or show the core's refusal).
fn commit(st: &mut State, e: Result<SceneEdit, String>, what: &str) -> bool {
    match e {
        Ok(e) => {
            let label = match &e {
                SceneEdit::Batch { label, .. } => label.clone(),
                _ => what.to_string(),
            };
            let ok = st.apply_edit(e, None);
            if ok {
                st.status = label;
                refresh(st);
                refresh_preview(st);
            }
            ok
        }
        Err(m) => {
            st.status = format!("{what}: {m}");
            false
        }
    }
}

fn node_index(st: &State, name: &str) -> Option<usize> {
    doc(st)?.nodes.iter().position(|n| n.name.eq_ignore_ascii_case(name))
}

fn node_name(st: &State, i: usize) -> String {
    doc(st).and_then(|d| d.nodes.get(i)).map(|n| n.name.clone()).unwrap_or_else(|| format!("#{i}"))
}

/// Select + frame a scene part.
fn select_node(st: &mut State, i: usize) {
    st.select(Some(i), true);
    st.selection.nodes = vec![i];
    st.selection_changed();
    st.frame_sel_pending = true;
    st.status = format!("Mod kits: selected {}", node_name(st, i));
}

fn select_part(st: &mut State, name: &str) {
    match node_index(st, name) {
        Some(i) => select_node(st, i),
        None => st.status = format!("Mod kits: no scene part named {name}"),
    }
}

/// Object-selected nodes (click order), else the active node.
pub fn selected_nodes(st: &State) -> Vec<usize> {
    let mut v: Vec<usize> = st.selection.nodes.clone();
    if v.is_empty() {
        v.extend(st.selected);
    }
    v
}

// ------------------------------------------------------------------------------ per frame

/// Called once per frame before the dock: ends the preview when the panel is not shown,
/// follows viewport / tree picks of the wizard, keeps the wizard's dimmed set current.
pub fn tick(st: &mut State) {
    // follow the add-on switch first; off = nothing of the tool runs
    follow_switch(st);
    if !on(st) {
        st.modkit.drawn = false;
        st.modkit.live = false;
        return;
    }
    if st.modkit.preview && !st.modkit.drawn {
        stop_preview(st);
    }
    if st.modkit.live != st.modkit.drawn {
        st.modkit.live = st.modkit.drawn;
        if st.modkit.tint {
            st.draws_dirty = true;
        }
    }
    st.modkit.drawn = false;
    let picked = st.selected;
    let mut msg = None;
    if let Some(mut w) = st.modkit.wizard.take() {
        if w.picking != PickFor::None && picked != w.seen {
            w.seen = picked;
            if let (Some(i), Some(d)) = (picked, doc(st)) {
                match w.picking {
                    PickFor::Hides => match ka::bone_of(d, i) {
                        Some(b) if ka::is_mod_bone(&b) => {
                            if !w.hides.contains(&b) {
                                w.hides.push(b);
                            }
                        }
                        Some(b) => msg = Some(format!("{} (bone {b}) cannot be hidden by a mod: the game only hides bones from its mod-bone list", d.nodes[i].name)),
                        None => {}
                    },
                    PickFor::Linked => {
                        if !w.linked.contains(&i) && !w.parts.contains(&i) {
                            w.linked.push(i);
                        }
                    }
                    PickFor::None => {}
                }
            }
        }
        st.modkit.wizard = Some(w);
    }
    if let Some(m) = msg {
        st.status = m;
    }
    let ghost: BTreeSet<usize> = match (&st.modkit.wizard, doc(st)) {
        (Some(w), Some(d)) if w.step == 3 && !w.hides.is_empty() => ka::hidden_by_bones(d, &w.hides),
        _ => BTreeSet::new(),
    };
    if ghost != st.modkit.ghost {
        st.modkit.ghost = ghost;
        st.draws_dirty = true;
    }
}

/// Draw-state hooks for `State::recompute_masks`.
pub fn hides(st: &State, i: usize) -> bool {
    on(st) && st.modkit.preview && st.modkit.hidden.contains(&i)
}
pub fn ghost(st: &State, i: usize) -> bool {
    on(st) && st.modkit.ghost.contains(&i)
}
pub fn tinted(st: &State, i: usize) -> bool {
    on(st) && st.modkit.tint && st.modkit.live && st.modkit.in_mod.contains(&i)
}

/// Tree marker of a mod part (None when the add-on is off).
pub fn tree_mark(st: &State, i: usize) -> Option<&String> {
    if !on(st) {
        return None;
    }
    st.modkit.mod_nodes.get(&i)
}

fn refresh_preview(st: &mut State) {
    if !st.modkit.preview {
        return;
    }
    refresh(st);
    let Some(d) = doc(st) else { return };
    let hidden = match st.modkit.mode {
        PreviewMode::All => BTreeSet::new(),
        PreviewMode::Stock => ka::preview_hidden(d, st.modkit.kit, &BTreeMap::new()),
        PreviewMode::Choice => {
            let choice: BTreeMap<String, usize> = st.modkit.choice.iter().filter(|(_, &c)| c > 0).map(|(s, &c)| (s.clone(), c - 1)).collect();
            ka::preview_hidden(d, st.modkit.kit, &choice)
        }
    };
    st.modkit.hidden = hidden;
    st.draws_dirty = true;
}

pub fn start_preview(st: &mut State) {
    if !on(st) {
        st.status = "The Mod kits add-on is off (Tools > Add-ons)".into();
        return;
    }
    st.modkit.vis_before = Some(vis_hash(st));
    st.modkit.preview = true;
    st.modkit.drawn = true;
    refresh_preview(st);
    st.status = "Mod shop preview on: hidden parts are only hidden, nothing is deleted".into();
}

pub fn stop_preview(st: &mut State) {
    if !st.modkit.preview {
        return;
    }
    st.modkit.preview = false;
    st.modkit.hidden.clear();
    st.draws_dirty = true;
    st.status = "Mod shop preview off: normal visibility is back".into();
}

/// Hash of the user's own hide flags + what is drawn (restore check of the preview).
pub fn vis_hash(st: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    st.hidden.hash(&mut h);
    st.vis.hash(&mut h);
    h.finish()
}

// ---------------------------------------------------------------------------------- widgets

fn small(t: impl Into<String>) -> RichText {
    RichText::new(t.into()).size(crate::theme::pt(11.0)).color(TEXT_DIM())
}

fn btn(ui: &mut egui::Ui, probe: &str, text: &str, tip: &str) -> bool {
    let r = ui.add(egui::Button::new(RichText::new(text).size(crate::theme::pt(12.0)))).on_hover_text(tip);
    crate::ui_script::probe(probe, r.rect);
    r.clicked()
}

fn accent_btn(ui: &mut egui::Ui, probe: &str, text: &str, tip: &str, enabled: bool) -> bool {
    let b = egui::Button::new(RichText::new(text).size(crate::theme::pt(12.0)).color(crate::theme::MAIN_TEXT())).fill(ACCENT());
    let r = ui.add_enabled(enabled, b).on_hover_text(tip);
    crate::ui_script::probe(probe, r.rect);
    r.clicked()
}

/// Field label with the raw carcols name small + plain help under it.
fn field_label(ui: &mut egui::Ui, plain: &str, field: &str) {
    let (raw, help) = ka::field_help(field);
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(plain).size(crate::theme::pt(12.0)).strong().color(TEXT())).on_hover_text(help);
        if !raw.is_empty() {
            ui.label(RichText::new(raw).monospace().size(crate::theme::pt(10.0)).color(TEXT_FAINT())).on_hover_text(format!("carcols.meta field <{raw}>"));
        }
    });
    if !help.is_empty() {
        ui.add(egui::Label::new(RichText::new(help).size(crate::theme::pt(10.5)).color(TEXT_FAINT())).wrap());
    }
}

/// Single-line text that commits on Enter / focus loss.
fn text_commit(ui: &mut egui::Ui, id: egui::Id, cur: &str, width: f32, probe: &str) -> Option<String> {
    let mut buf: String = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| cur.to_string());
    let r = ui.add(egui::TextEdit::singleline(&mut buf).id(id).desired_width(width));
    crate::ui_script::probe(probe, r.rect);
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, buf.clone()));
        None
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
        (r.lost_focus() && buf.trim() != cur.trim()).then(|| buf.trim().to_string())
    }
}

/// A chip painted as one widget (never splits across lines). Returns (body clicked, x clicked).
fn chip(ui: &mut egui::Ui, text: &str, col: Color32, closable: bool, probe: &str, tip: &str) -> (bool, bool) {
    let font = FontId::new(crate::theme::pt(11.0), egui::FontFamily::Proportional);
    let g = ui.painter().layout_no_wrap(text.to_string(), font, TEXT());
    let xw = if closable { 14.0 } else { 0.0 };
    let size = Vec2::new(g.size().x + 12.0 + xw, 18.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    crate::ui_script::probe(probe, r);
    let resp = if tip.is_empty() { resp } else { resp.on_hover_text(tip) };
    let p = ui.painter();
    p.rect(r, crate::theme::rad(4), col.gamma_multiply(if resp.hovered() { 0.35 } else { 0.2 }), Stroke::new(1.0, col.gamma_multiply(0.7)), egui::StrokeKind::Inside);
    p.galley(Pos2::new(r.left() + 6.0, r.center().y - g.size().y * 0.5), g, TEXT());
    let mut x = false;
    if closable {
        let xr = Rect::from_center_size(Pos2::new(r.right() - 9.0, r.center().y), Vec2::splat(12.0));
        p.text(xr.center(), egui::Align2::CENTER_CENTER, "✕", FontId::new(crate::theme::pt(9.5), egui::FontFamily::Proportional), TEXT_DIM());
        crate::ui_script::probe(&format!("{probe}_x"), xr);
        if resp.clicked() && resp.interact_pointer_pos().is_some_and(|q| xr.expand(2.0).contains(q)) {
            x = true;
        }
    }
    (resp.clicked() && !x, x)
}

fn short_path(p: &str) -> String {
    let parts: Vec<&str> = p.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    if parts.len() <= 3 {
        p.to_string()
    } else {
        format!("…/{}", parts[parts.len() - 3..].join("/"))
    }
}

/// Slots of a kit in first-seen order with their entry indices.
fn slots_of(kit: &Kit) -> Vec<(String, Vec<usize>)> {
    let mut out: Vec<(String, Vec<usize>)> = vec![];
    for (i, e) in kit.entries.iter().enumerate() {
        match out.iter_mut().find(|(s, _)| *s == e.slot) {
            Some((_, v)) => v.push(i),
            None => out.push((e.slot.clone(), vec![i])),
        }
    }
    out
}

fn findings_now(st: &State) -> Vec<ka::Finding> {
    let mut f = doc(st).map(|d| ka::findings(d, &vehicle(st), st.modkit.scan.as_ref())).unwrap_or_default();
    // someone who only builds for FiveM switches the single-player limit off
    if !crate::checks_ui::settings(st).enabled("63/K21") {
        f.retain(|f| f.rule != "63/K21");
    }
    f
}

// ---------------------------------------------------------------------------------- panel

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    if !on(st) {
        // the tab is removed when the add-on goes off; this covers the frame in between
        off_notice_card(st, ui, "modkits_tab_switch_on");
        return;
    }
    st.modkit.drawn = true;
    if doc(st).is_none() {
        ui.label(RichText::new("Open a model or project to build mod kits.").color(TEXT_FAINT()));
        return;
    }
    load_scan_cache(st);
    let kits = kits(st);
    if st.modkit.kit >= kits.len() {
        st.modkit.kit = kits.len().saturating_sub(1);
    }
    let finds = findings_now(st);
    ui.horizontal_wrapped(|ui| {
        if accent_btn(ui, "kit_make", "Make a mod part…", "Turn the selected part into a mod shop option, step by step", true) {
            open_wizard(st, false);
        }
        if btn(ui, "kit_several", "Make several…", "One mod option per selected part (for example five light bars), numbered") {
            open_wizard(st, true);
        }
        if btn(ui, "kit_import", "Import kits from a carcols.meta…", "Read the <Kits> of an existing carcols.meta and match them to parts in this scene") {
            start_import(st);
        }
    });
    if let Some(e) = doc(st).and_then(ka::data_error) {
        ui.label(RichText::new(e).color(RED()));
    }
    let kit = kits.get(st.modkit.kit).cloned();
    if ui.available_width() >= 820.0 {
        // wide (bottom dock): kits + ids + checks on the left, preview + entries on the right
        let h = ui.available_height();
        let wl = (ui.available_width() * 0.42).clamp(360.0, 520.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(Vec2::new(wl, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("modkit_scroll_l").show(ui, |ui| {
                    kits_list(st, ui, &kits, &finds);
                    if let Some(kit) = &kit {
                        kit_card(st, ui, kit, &finds);
                    }
                    scan_ui(st, ui);
                    checks_ui(ui, &finds);
                    crate::ui_script::scroll_pending(ui);
                });
            });
            ui.add_space(8.0);
            ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), h), egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("modkit_scroll_r").show(ui, |ui| {
                    if let Some(kit) = &kit {
                        preview_card(st, ui, kit);
                        entries_ui(st, ui, kit, &finds);
                    }
                    crate::ui_script::scroll_pending(ui);
                });
            });
        });
        return;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("modkit_scroll").show(ui, |ui| {
        kits_list(st, ui, &kits, &finds);
        if let Some(kit) = &kit {
            kit_card(st, ui, kit, &finds);
            preview_card(st, ui, kit);
            entries_ui(st, ui, kit, &finds);
        }
        scan_ui(st, ui);
        checks_ui(ui, &finds);
        crate::ui_script::scroll_pending(ui);
    });
}

fn kits_list(st: &mut State, ui: &mut egui::Ui, kits: &[Kit], finds: &[ka::Finding]) {
    section(ui, "Kits");
    if kits.is_empty() {
        ui.add(egui::Label::new(small("No mod kit yet. Select a part (a light bar, a push bar…) and press \"Make a mod part…\": the wizard makes the kit too.")).wrap());
    }
    for (i, k) in kits.iter().enumerate() {
        let clash = finds.iter().any(|f| f.kit == Some(i) && ka::is_clash(f));
        let on = i == st.modkit.kit;
        let w = ui.available_width();
        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click());
        crate::ui_script::probe(&format!("kit_row_{i}"), r);
        let p = ui.painter();
        p.rect_filled(r, crate::theme::rad(4), if on { crate::theme::ACCENT_DIM() } else if resp.hovered() { Color32::from_white_alpha(10) } else { Color32::TRANSPARENT });
        let right = r.right() - 8.0;
        let cnt = format!("{} entr{}", k.entries.len(), if k.entries.len() == 1 { "y" } else { "ies" });
        let gc = p.layout_no_wrap(cnt, FontId::new(crate::theme::pt(11.0), egui::FontFamily::Proportional), TEXT_DIM());
        let cx = right - gc.size().x;
        p.galley(Pos2::new(cx, r.center().y - gc.size().y * 0.5), gc, TEXT_DIM());
        let gid = p.layout_no_wrap(format!("id {}", k.id), FontId::new(crate::theme::pt(11.5), egui::FontFamily::Monospace), if clash { RED() } else { TEXT_DIM() });
        let mut ix = cx - 14.0 - gid.size().x;
        if clash {
            let gcl = p.layout_no_wrap("Clash".into(), FontId::new(crate::theme::pt(9.5), crate::theme::bold()), crate::theme::STRONG());
            let br = Rect::from_min_size(Pos2::new(cx - 14.0 - gcl.size().x - 8.0, r.center().y - 7.0), Vec2::new(gcl.size().x + 8.0, 14.0));
            p.rect_filled(br, crate::theme::rad(3), RED());
            p.galley(br.center() - gcl.size() * 0.5, gcl, crate::theme::STRONG());
            ix = br.left() - 6.0 - gid.size().x;
        }
        p.galley(Pos2::new(ix, r.center().y - gid.size().y * 0.5), gid, TEXT_DIM());
        p.with_clip_rect(Rect::from_min_max(r.min, Pos2::new(ix - 6.0, r.bottom()))).text(Pos2::new(r.left() + 8.0, r.center().y), egui::Align2::LEFT_CENTER, &k.name, FontId::new(crate::theme::pt(12.5), crate::theme::bold()), TEXT());
        if resp.clicked() && !on {
            st.modkit.kit = i;
            st.modkit.entry = None;
            st.modkit.choice.clear();
            refresh_preview(st);
        }
    }
    ui.horizontal(|ui| {
        if btn(ui, "kit_new", "+ New kit", "Add an empty kit with a free id (one undo step)") {
            let veh = vehicle(st);
            let r = doc(st).map(|d| {
                let id = ka::pick_free_id(d, None, st.modkit.scan.as_ref(), &veh);
                ka::add_kit(d, &veh, id)
            });
            if let Some(r) = r {
                if commit(st, r, "Add mod kit") {
                    st.modkit.kit = kits.len();
                }
            }
        }
    });
}

fn kit_card(st: &mut State, ui: &mut egui::Ui, kit: &Kit, finds: &[ka::Finding]) {
    let ki = st.modkit.kit;
    section(ui, "Selected kit");
    card(ui, |ui| {
        field_label(ui, "Kit name", "kit_name");
        if let Some(v) = text_commit(ui, egui::Id::unique(("kit_name", ki)), &kit.name, ui.available_width().min(320.0), "kit_name") {
            let r = doc(st).map(|d| ka::set_kit_header(d, ki, &v, kit.id));
            if let Some(r) = r {
                commit(st, r, "Rename mod kit");
            }
        }
        field_label(ui, "Kit id", "kit_id");
        ui.horizontal_wrapped(|ui| {
            let id = egui::Id::unique(("kit_id", ki));
            let mut v: u32 = ui.data_mut(|d| d.get_temp::<u32>(id)).unwrap_or(kit.id);
            let r = ui.add_sized([80.0, 20.0], egui::DragValue::new(&mut v).range(1..=65534).speed(1.0));
            crate::ui_script::probe("kit_id", r.rect);
            let r = r.on_hover_text("Every kit in the game needs its own id. Single player has room for 0 to 1023, and the game's own cars use most ids up to 640 and 999, so 1000 to 1023 suits both single player and FiveM. A higher id needs FiveM, or a kit limit adjuster in single player.");
            if r.dragged() || r.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, v));
            } else {
                ui.data_mut(|d| d.remove::<u32>(id));
                if (r.drag_stopped() || r.lost_focus() || r.changed()) && v != kit.id {
                    let veh = vehicle(st);
                    let r = doc(st).map(|d| ka::set_kit_id(d, ki, v, &veh));
                    if let Some(r) = r {
                        commit(st, r, "Set mod kit id");
                    }
                }
            }
            if btn(ui, "kit_free_id", "Pick a free id", "Choose an id from 1000 to 1023 that no other kit of this project and no car in the scanned folder uses. Works in single player and FiveM.") {
                let veh = vehicle(st);
                let r = doc(st).map(|d| {
                    let free = ka::pick_free_id(d, Some(ki), st.modkit.scan.as_ref(), &veh);
                    ka::set_kit_id(d, ki, free, &veh)
                });
                if let Some(r) = r {
                    commit(st, r, "Pick a free kit id");
                }
            }
            if btn(ui, "kit_high_id", "Id above 1023 (FiveM / limit adjuster)", "Choose a free id from the large range. FiveM takes it; single player needs a kit limit adjuster, without one the kit does not work.") {
                let veh = vehicle(st);
                let r = doc(st).map(|d| ka::set_kit_id(d, ki, ka::pick_high_id(d, Some(ki), st.modkit.scan.as_ref(), &veh), &veh));
                if let Some(r) = r {
                    commit(st, r, "Pick a high kit id");
                }
            }
            if btn(ui, "kit_scan", "Scan a folder…", "Choose your server resources / mods folder: lists every kit id and siren id in use there") {
                start_scan(st);
            }
        });
        for f in finds.iter().filter(|f| f.kit == Some(ki) && f.entry.is_none()) {
            let c = match f.level {
                Level::Error => RED(),
                Level::Warn => ORANGE(),
                Level::Info => TEXT_DIM(),
            };
            ui.add(egui::Label::new(RichText::new(&f.message).size(crate::theme::pt(11.5)).color(c)).wrap());
            if !f.hint.is_empty() {
                ui.add(egui::Label::new(small(format!("Fix: {}", f.hint))).wrap());
            }
        }
        if !finds.iter().any(|f| f.kit == Some(ki) && ka::is_clash(f)) {
            let txt = match &st.modkit.scan {
                Some(s) => format!("✔ No clash with the {} kit id(s) found in {}", s.kits.len(), short_path(&s.folder)),
                None => "Not compared with your other cars yet: Scan a folder… to check.".into(),
            };
            ui.add(egui::Label::new(RichText::new(txt).size(crate::theme::pt(11.0)).color(if st.modkit.scan.is_some() { GREEN() } else { TEXT_FAINT() })).wrap());
        }
        ui.add_space(4.0);
        if btn(ui, "kit_remove", "Remove kit", "Remove this kit; its parts become normal parts again (one undo step)") {
            let r = doc(st).map(|d| ka::remove_kit(d, ki));
            if let Some(r) = r {
                commit(st, r, "Remove mod kit");
            }
        }
    });
}

fn preview_card(st: &mut State, ui: &mut egui::Ui, kit: &Kit) {
    section(ui, "Mod shop preview");
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let on = st.modkit.preview;
            let r = ui.add(egui::Button::new(RichText::new(if on { "Stop preview" } else { "Preview like the mod shop" }).size(crate::theme::pt(12.0)).color(if on { Color32::BLACK } else { TEXT() })).fill(if on { MOD() } else { crate::theme::BG_INPUT() }));
            crate::ui_script::probe("kit_prev", r.rect);
            if r.on_hover_text("Show the car as the in-game mod shop would: one option per slot. Leaving this panel ends the preview.").clicked() {
                if on {
                    stop_preview(st);
                } else {
                    start_preview(st);
                }
            }
            for (m, txt, probe, tip) in [(PreviewMode::All, "Show everything", "kit_prev_all", "Every mod part shown, no stock part hidden"), (PreviewMode::Stock, "Stock only", "kit_prev_stock", "Every mod part hidden: the car as it leaves the factory")] {
                let r = ui.selectable_label(st.modkit.preview && st.modkit.mode == m, RichText::new(txt).size(crate::theme::pt(11.5))).on_hover_text(tip);
                crate::ui_script::probe(probe, r.rect);
                if r.clicked() {
                    st.modkit.mode = if st.modkit.mode == m && st.modkit.preview { PreviewMode::Choice } else { m };
                    if !st.modkit.preview {
                        start_preview(st);
                    }
                    refresh_preview(st);
                }
            }
            let r = ui.checkbox(&mut st.modkit.tint, RichText::new("Tint mod parts").size(crate::theme::pt(11.5))).on_hover_text("Draw every mod part with the highlight tint in the viewport while this panel is open");
            crate::ui_script::probe("kit_tint", r.rect);
            if r.changed() {
                st.draws_dirty = true;
            }
        });
        if kit.entries.is_empty() {
            ui.label(small("No entries yet."));
            return;
        }
        ui.add_space(2.0);
        egui::Grid::new("kit_prev_grid").num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
            for (slot, idx) in slots_of(kit) {
                let n = idx.len();
                let cur = st.modkit.choice.get(&slot).copied().unwrap_or(0).min(n);
                ui.label(RichText::new(ka::slot_label(&slot)).size(crate::theme::pt(12.0)).color(TEXT())).on_hover_text(&slot);
                let r = ui.small_button(" < ");
                crate::ui_script::probe(&format!("kit_prev_prev_{slot}"), r.rect);
                let mut nv = None;
                if r.clicked() {
                    nv = Some(if cur == 0 { n } else { cur - 1 });
                }
                let txt = if cur == 0 { format!("Stock  (0/{n})") } else { format!("{}  ({cur}/{n})", kit.entries[idx[cur - 1]].label) };
                ui.add_sized([170.0, 18.0], egui::Label::new(RichText::new(txt).size(crate::theme::pt(12.0)).color(if cur == 0 { TEXT_DIM() } else { MOD() })).truncate());
                let r = ui.small_button(" > ");
                crate::ui_script::probe(&format!("kit_prev_next_{slot}"), r.rect);
                if r.clicked() {
                    nv = Some((cur + 1) % (n + 1));
                }
                if let Some(v) = nv {
                    st.modkit.choice.insert(slot.clone(), v);
                    st.modkit.mode = PreviewMode::Choice;
                    if !st.modkit.preview {
                        start_preview(st);
                    }
                    refresh_preview(st);
                }
                ui.end_row();
            }
        });
        if st.modkit.preview {
            ui.add(egui::Label::new(RichText::new(format!("Preview on · {} part(s) hidden for now · nothing is deleted · leaving this panel ends it", st.modkit.hidden.len())).size(crate::theme::pt(11.0)).color(MOD())).wrap());
        }
    });
}

fn entries_ui(st: &mut State, ui: &mut egui::Ui, kit: &Kit, finds: &[ka::Finding]) {
    let ki = st.modkit.kit;
    section(ui, "Entries by mod shop slot");
    if kit.entries.is_empty() {
        ui.add(egui::Label::new(small("No entries. Select a part and press \"Make a mod part…\".")).wrap());
        return;
    }
    for (slot, idx) in slots_of(kit) {
        let head = format!("{}  ·  {}  ({})", ka::slot_label(&slot), slot, idx.len());
        egui::CollapsingHeader::new(RichText::new(head).size(crate::theme::pt(12.0)).strong().color(TEXT())).id_salt(("kit_slot", ki, slot.clone())).default_open(true).show(ui, |ui| {
            for (pos, &e) in idx.iter().enumerate() {
                let en = &kit.entries[e];
                let open = st.modkit.entry == Some(e);
                let bad = finds.iter().filter(|f| f.kit == Some(ki) && f.entry == Some(e)).map(|f| f.level).min();
                let w = ui.available_width();
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::click());
                crate::ui_script::probe(&format!("kit_entry_{e}"), r);
                if st.modkit.scroll_to == Some((ki, e)) {
                    ui.scroll_to_rect(r, Some(egui::Align::Center));
                    st.modkit.scroll_to = None;
                }
                let p = ui.painter();
                p.rect_filled(r, crate::theme::rad(3), if open { crate::theme::ACCENT_DIM() } else if resp.hovered() { Color32::from_white_alpha(10) } else { Color32::TRANSPARENT });
                let dot = match bad {
                    Some(Level::Error) => RED(),
                    Some(Level::Warn) => ORANGE(),
                    _ => MOD(),
                };
                p.circle_filled(Pos2::new(r.left() + 8.0, r.center().y), 3.5, dot);
                let mid = r.left() + (w * 0.42).max(120.0);
                p.with_clip_rect(Rect::from_min_max(r.min, Pos2::new(mid - 6.0, r.bottom()))).text(Pos2::new(r.left() + 18.0, r.center().y), egui::Align2::LEFT_CENTER, format!("{}. {}", pos + 1, en.label), FontId::new(crate::theme::pt(12.5), egui::FontFamily::Proportional), TEXT());
                p.with_clip_rect(Rect::from_min_max(Pos2::new(mid, r.top()), Pos2::new(r.right() - 72.0, r.bottom()))).text(Pos2::new(mid, r.center().y), egui::Align2::LEFT_CENTER, &en.model, FontId::new(crate::theme::pt(11.0), egui::FontFamily::Monospace), TEXT_DIM());
                let mut act = None;
                for (k, (g, tip)) in [("▲", "Move up (earlier in this mod shop menu: the option number changes)"), ("▼", "Move down"), ("✕", "Remove this entry; its parts become normal parts again")].iter().enumerate() {
                    let br = Rect::from_center_size(Pos2::new(r.right() - 56.0 + k as f32 * 22.0, r.center().y), Vec2::splat(18.0));
                    let bresp = ui.interact(br, ui.scope_id().with(("kit_btn", e, k)), Sense::click()).on_hover_text(*tip);
                    crate::ui_script::probe(&format!("kit_entry_{e}_{}", ["up", "down", "del"][k]), br);
                    ui.painter().text(br.center(), egui::Align2::CENTER_CENTER, *g, FontId::new(crate::theme::pt(11.0), egui::FontFamily::Proportional), if bresp.hovered() { TEXT() } else { TEXT_FAINT() });
                    if bresp.clicked() {
                        act = Some(k);
                    }
                }
                let res = match act {
                    Some(0) if pos > 0 => doc(st).map(|d| ka::move_entry(d, ki, e, idx[pos - 1])),
                    Some(1) if pos + 1 < idx.len() => doc(st).map(|d| ka::move_entry(d, ki, e, idx[pos + 1])),
                    Some(2) => doc(st).map(|d| ka::remove_entry(d, ki, e)),
                    _ => None,
                };
                if let Some(res) = res {
                    st.modkit.entry = None;
                    commit(st, res, "Mod entry");
                    return;
                }
                if resp.clicked() {
                    st.modkit.entry = if open { None } else { Some(e) };
                }
                if open {
                    entry_editor(st, ui, kit, ki, e, finds);
                }
            }
        });
    }
}

fn entry_editor(st: &mut State, ui: &mut egui::Ui, kit: &Kit, ki: usize, e: usize, finds: &[ka::Finding]) {
    let en = kit.entries[e].clone();
    let bones = doc(st).map(ka::bones).unwrap_or_default();
    let slots = ka::slots();
    let mut res: Option<Result<SceneEdit, String>> = None;
    egui::Frame::new().inner_margin(egui::Margin { left: 18, right: 4, top: 2, bottom: 8 }).show(ui, |ui| {
        for f in finds.iter().filter(|f| f.kit == Some(ki) && f.entry == Some(e)) {
            let c = if f.level == Level::Error { RED() } else { ORANGE() };
            ui.add(egui::Label::new(RichText::new(&f.message).size(crate::theme::pt(11.0)).color(c)).wrap());
            ui.add(egui::Label::new(small(format!("Fix: {}", f.hint))).wrap());
        }
        field_label(ui, "Shown in the mod shop as", "label");
        if let Some(v) = text_commit(ui, egui::Id::unique(("kit_label", ki, e)), &en.label, ui.available_width().min(300.0), "kit_f_label") {
            res = doc(st).map(|d| ka::set_entry(d, ki, e, |m| m.mod_shop_label = v));
        }
        field_label(ui, "Model name", "model");
        if let Some(v) = text_commit(ui, egui::Id::unique(("kit_model", ki, e)), &en.model, ui.available_width().min(300.0), "kit_f_model") {
            res = doc(st).map(|d| ka::set_entry(d, ki, e, |m| m.model_name = v));
        }
        field_label(ui, "Mod shop slot", "slot");
        egui::ComboBox::from_id_salt(("kit_slot_cb", ki, e)).width(240.0).selected_text(format!("{}  ·  {}", ka::slot_label(&en.slot), en.slot)).height(320.0).show_ui(ui, |ui| {
            for s in &slots {
                if ui.selectable_label(s.raw == en.slot, format!("{}  ·  {}", s.label, s.raw)).clicked() && s.raw != en.slot {
                    let raw = s.raw.clone();
                    res = doc(st).map(|d| ka::set_entry(d, ki, e, |m| m.mod_type = raw));
                }
            }
        });
        field_label(ui, "Scene parts used", "nodes");
        ui.horizontal_wrapped(|ui| {
            for (i, n) in en.nodes.iter().enumerate() {
                let (c, x) = chip(ui, n, MOD(), true, &format!("kit_f_nodes_{i}"), "Click: select and frame it · ✕: make it a normal part again");
                if c {
                    select_part(st, n);
                }
                if x {
                    if let Some(idx) = node_index(st, n) {
                        res = doc(st).map(|d| ka::unmark(d, &[idx]));
                    }
                }
            }
            if en.nodes.is_empty() {
                ui.label(RichText::new("none: this entry has no part yet").size(crate::theme::pt(11.0)).color(ORANGE()));
            }
            let sel = selected_nodes(st);
            let r = ui.add_enabled(!sel.is_empty(), egui::Button::new(RichText::new("+ selected").size(crate::theme::pt(11.0)))).on_hover_text("Add the parts selected in the viewport / tree to this mod");
            crate::ui_script::probe("kit_f_nodes_add", r.rect);
            if r.clicked() {
                res = doc(st).map(|d| ka::assign_parts(d, &en.model, &sel));
            }
        });
        field_label(ui, "Attached to bone", "bone");
        egui::ComboBox::from_id_salt(("kit_bone_cb", ki, e)).width(240.0).selected_text(RichText::new(&en.bone).monospace()).height(320.0).show_ui(ui, |ui| {
            for b in &bones {
                if ui.selectable_label(*b == en.bone, RichText::new(b).monospace()).clicked() && *b != en.bone {
                    let b = b.clone();
                    res = doc(st).map(|d| ka::set_entry(d, ki, e, |m| m.bone = b));
                }
            }
        });
        field_label(ui, "Parts that appear with it", "linked");
        ui.horizontal_wrapped(|ui| {
            for (i, l) in en.linked.iter().enumerate() {
                let (c, x) = chip(ui, l, MOD(), true, &format!("kit_f_linked_{i}"), "Click: select its part · ✕: no longer fitted with this mod");
                if c {
                    if let Some(i) = doc(st).and_then(|d| (0..d.nodes.len()).find(|&i| ka::mod_of(d, i).as_deref() == Some(l.as_str()))) {
                        select_node(st, i);
                    }
                }
                if x {
                    let l = l.clone();
                    res = doc(st).map(|d| ka::set_entry(d, ki, e, |m| m.linked_models.retain(|x| *x != l)));
                }
            }
            if en.linked.is_empty() {
                ui.label(small("none (add linked parts in the wizard)"));
            }
        });
        field_label(ui, "Stock parts it hides", "hides");
        ui.horizontal_wrapped(|ui| {
            for (i, b) in en.hides.iter().enumerate() {
                let (c, x) = chip(ui, b, ORANGE(), true, &format!("kit_f_hides_{i}"), "Click: select that part · ✕: no longer hidden");
                if c {
                    select_part(st, b);
                }
                if x {
                    let b = b.clone();
                    res = doc(st).map(|d| ka::set_entry(d, ki, e, |m| m.turn_off_bones.retain(|x| *x != b)));
                }
            }
            if en.hides.is_empty() {
                ui.label(small("none"));
            }
            let sel: Vec<String> = selected_nodes(st).into_iter().filter_map(|i| doc(st).and_then(|d| ka::bone_of(d, i))).filter(|b| ka::is_mod_bone(b)).collect();
            let r = ui.add_enabled(!sel.is_empty(), egui::Button::new(RichText::new("+ selected").size(crate::theme::pt(11.0)))).on_hover_text("Hide the selected stock part(s) while this mod is fitted (only bones the game can hide)");
            crate::ui_script::probe("kit_f_hides_add", r.rect);
            if r.clicked() {
                res = doc(st).map(|d| {
                    ka::set_entry(d, ki, e, |m| {
                        for b in sel {
                            if !m.turn_off_bones.contains(&b) {
                                m.turn_off_bones.push(b);
                            }
                        }
                    })
                });
            }
        });
    });
    if let Some(r) = res {
        commit(st, r, "Edit mod entry");
    }
}

fn checks_ui(ui: &mut egui::Ui, finds: &[ka::Finding]) {
    section(ui, "Checks");
    if finds.is_empty() {
        ui.label(RichText::new("✔ No problems found in the mod kits.").size(crate::theme::pt(11.5)).color(GREEN()));
        return;
    }
    for f in finds {
        let c = match f.level {
            Level::Error => RED(),
            Level::Warn => ORANGE(),
            Level::Info => TEXT_DIM(),
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&f.rule).monospace().size(crate::theme::pt(10.5)).color(c));
            ui.add(egui::Label::new(RichText::new(&f.message).size(crate::theme::pt(11.5)).color(TEXT())).wrap());
        });
        if !f.hint.is_empty() {
            ui.add(egui::Label::new(small(format!("Fix: {}", f.hint))).wrap());
        }
    }
}

// ------------------------------------------------------------------------------- go to

/// Preflight "go to": open the panel on this kit / entry.
pub fn goto(st: &mut State, kit: Option<usize>, entry: Option<usize>, nodes: &[usize]) {
    if let Some(k) = kit {
        st.modkit.kit = k;
    }
    st.modkit.entry = entry;
    if let (Some(k), Some(e)) = (kit, entry) {
        st.modkit.scroll_to = Some((k, e));
        let first = kits(st).get(k).and_then(|x| x.entries.get(e)).and_then(|x| x.nodes.first()).cloned();
        if let Some(n) = first {
            select_part(st, &n);
        }
    } else if let Some(&n) = nodes.first() {
        select_node(st, n);
    }
    st.props_tab_request = Some(Tab::ModKits);
}

// --------------------------------------------------------------------------- id scanning

fn scan_cache_path(st: &State) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let p = st.project_dir.as_ref().map(|p| p.display().to_string()).or_else(|| st.scene.as_ref().map(|s| s.path.display().to_string()))?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.to_ascii_lowercase().hash(&mut h);
    Some(upfit_export::game::folders().cache.join("kit_scans").join(format!("{:016x}.json", h.finish())))
}

/// Load this project's cached scan once.
fn load_scan_cache(st: &mut State) {
    let Some(p) = scan_cache_path(st) else { return };
    let key = p.display().to_string();
    if st.modkit.scan_for.as_deref() == Some(key.as_str()) {
        return;
    }
    st.modkit.scan_for = Some(key);
    st.modkit.scan = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok());
}

fn start_scan(st: &mut State) {
    let dir = match st.args.kits_scan_dir.clone() {
        Some(d) => Some(d),
        None => rfd::FileDialog::new().set_title("Folder with your server resources / mods").pick_folder(),
    };
    let Some(dir) = dir else { return };
    run_scan(st, &dir);
}

pub fn run_scan(st: &mut State, dir: &std::path::Path) {
    match ka::scan_folder(dir) {
        Ok(s) => {
            st.status = format!("Scanned {}: {} carcols file(s), {} kit id(s), {} siren id(s)", short_path(&s.folder), s.files_read, s.kits.len(), s.sirens.len());
            if let Some(p) = scan_cache_path(st) {
                if let Some(dir) = p.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&p, serde_json::to_string_pretty(&s).unwrap_or_default());
                st.modkit.scan_for = Some(p.display().to_string());
            }
            st.modkit.scan = Some(s);
            st.modkit.scan_err = None;
        }
        Err(e) => st.modkit.scan_err = Some(e),
    }
}

fn scan_ui(st: &mut State, ui: &mut egui::Ui) {
    if let Some(e) = &st.modkit.scan_err {
        ui.label(RichText::new(format!("Scan failed: {e}")).size(crate::theme::pt(11.5)).color(RED()));
    }
    let Some(s) = st.modkit.scan.clone() else { return };
    section(ui, "Ids in use in the scanned folder");
    crate::ui_script::probe("kit_scan_head", ui.min_rect().with_min_y(ui.cursor().top() - 16.0).with_max_y(ui.cursor().top()));
    card(ui, |ui| {
        ui.add(egui::Label::new(small(format!("{} · {} carcols file(s) read · remembered for this project", s.folder, s.files_read))).wrap());
        let own: BTreeSet<u32> = st.modkit.cache.iter().map(|k| k.id).collect();
        for (title, list, kits) in [("Kit ids", &s.kits, true), ("Siren ids", &s.sirens, false)] {
            ui.add_space(3.0);
            ui.label(RichText::new(format!("{title} ({})", list.len())).size(crate::theme::pt(11.5)).strong().color(TEXT()));
            egui::Grid::new(("kit_scan_grid", title)).num_columns(3).striped(true).spacing([10.0, 2.0]).show(ui, |ui| {
                for f in list.iter().take(200) {
                    let clash = kits && own.contains(&f.id);
                    ui.label(RichText::new(f.id.to_string()).monospace().size(crate::theme::pt(11.0)).color(if clash { RED() } else { TEXT() }));
                    ui.label(RichText::new(if f.name.is_empty() { "-" } else { f.name.as_str() }).size(crate::theme::pt(11.0)).color(if clash { RED() } else { TEXT_DIM() }));
                    ui.add(egui::Label::new(RichText::new(short_path(&f.file)).size(crate::theme::pt(10.5)).color(TEXT_FAINT())).truncate()).on_hover_text(&f.file);
                    ui.end_row();
                }
            });
        }
        for n in &s.notes {
            ui.add(egui::Label::new(RichText::new(n).size(crate::theme::pt(11.0)).color(ORANGE())).wrap());
        }
    });
}

// ---------------------------------------------------------------------------------- import

fn start_import(st: &mut State) {
    let file = match st.args.kits_import.clone() {
        Some(f) => Some(f),
        None => rfd::FileDialog::new().add_filter("carcols.meta", &["meta", "xml"]).pick_file(),
    };
    let Some(file) = file else { return };
    let mut w = ImportWin { file: file.display().to_string(), ..Default::default() };
    match std::fs::read_to_string(&file) {
        Ok(t) => match doc(st).map(|d| ka::read_carcols(d, &t)) {
            Some(Ok(r)) => w.result = Some(r),
            Some(Err(e)) => w.error = Some(e),
            None => w.error = Some("no document open".into()),
        },
        Err(e) => w.error = Some(format!("could not read the file: {e}")),
    }
    st.modkit.import = Some(w);
}

fn import_window(st: &mut State, ctx: &egui::Context) {
    let Some(mut w) = st.modkit.import.take() else { return };
    let mut keep = true;
    let mut apply = false;
    let screen = ctx.content_rect();
    egui::Window::new("Import mod kits")
        .id(egui::Id::unique("kit_import_win"))
        .collapsible(false)
        .resizable(false)
        .fade_in(false)
        .fade_out(false)
        .fixed_size(Vec2::new(660.0, 420.0))
        .default_pos(Pos2::new(screen.center().x - 330.0, screen.top() + 120.0))
        .show(ctx, |ui| {
            ui.add(egui::Label::new(small(format!("From {}", w.file))).wrap());
            if let Some(e) = &w.error {
                ui.label(RichText::new(format!("Nothing was imported: {e}")).color(RED()));
            }
            let sel = selected_nodes(st);
            if let Some(r) = w.result.as_mut() {
                let n: usize = r.kits.iter().map(|k| k.entries.len()).sum();
                ui.add(egui::Label::new(RichText::new(format!("Read {} kit(s) with {n} entr{}. {} could not be matched to a part in this scene: select the right part, then press \"use selected part\" on its row.", r.kits.len(), if n == 1 { "y" } else { "ies" }, r.unmatched.len())).size(crate::theme::pt(12.0)).color(TEXT())).wrap());
                egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                    for ki in 0..r.kits.len() {
                        let k = r.kits[ki].clone();
                        ui.add_space(4.0);
                        ui.label(RichText::new(format!("{}  ·  id {}", k.name, k.id)).strong().color(TEXT()));
                        egui::Grid::new(("kit_imp_grid", ki)).num_columns(4).striped(true).spacing([10.0, 3.0]).show(ui, |ui| {
                            for h in ["Slot", "Label", "Model", "Scene part"] {
                                ui.label(RichText::new(h).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                            }
                            ui.end_row();
                            for (ei, e) in k.entries.iter().enumerate() {
                                ui.label(RichText::new(ka::slot_label(&e.slot)).size(crate::theme::pt(11.5)));
                                ui.label(RichText::new(&e.label).size(crate::theme::pt(11.5)));
                                ui.label(RichText::new(&e.model).monospace().size(crate::theme::pt(11.0)));
                                if r.unmatched.contains(&(ki, ei)) {
                                    ui.horizontal(|ui| {
                                        let assigned = !e.nodes.is_empty();
                                        ui.label(RichText::new(if assigned { format!("assigned: {}", e.nodes.join(", ")) } else { "not found".into() }).size(crate::theme::pt(11.0)).color(if assigned { GREEN() } else { ORANGE() }));
                                        let b = ui.add_enabled(!sel.is_empty(), egui::Button::new(RichText::new("use selected part").size(crate::theme::pt(11.0)))).on_hover_text("Select the matching part in the viewport or tree, then click here");
                                        crate::ui_script::probe(&format!("kit_imp_assign_{ki}_{ei}"), b.rect);
                                        if b.clicked() {
                                            if let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) {
                                                r.kits[ki].entries[ei].nodes = sel.iter().filter_map(|&i| d.nodes.get(i).map(|n| n.name.clone())).collect();
                                            }
                                        }
                                    });
                                } else {
                                    ui.label(RichText::new(format!("✔ {}", e.nodes.join(", "))).size(crate::theme::pt(11.0)).color(GREEN()));
                                }
                                ui.end_row();
                            }
                        });
                    }
                    for n in &r.notes {
                        ui.add(egui::Label::new(small(n)).wrap());
                    }
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                let ok = w.result.as_ref().is_some_and(|r| !r.kits.is_empty());
                if accent_btn(ui, "kit_imp_go", "Add these kits", "Add the kits to the project and flag the matched parts as their mods (one undo step); entries without a part stay without one", ok) {
                    apply = true;
                }
                if btn(ui, "kit_imp_close", "Close", "Close without importing") {
                    keep = false;
                }
            });
        });
    if apply {
        if let Some(r) = &w.result {
            let before = st.modkit.cache.len();
            let res = doc(st).map(|d| ka::apply_import(d, r));
            if let Some(res) = res {
                if commit(st, res, "Import mod kits") {
                    st.modkit.kit = before;
                    keep = false;
                }
            }
        }
    }
    if keep {
        st.modkit.import = Some(w);
    }
}

// ---------------------------------------------------------------------------------- wizard

pub fn open_wizard(st: &mut State, several: bool) {
    if !on(st) {
        st.status = "The Mod kits add-on is off: switch it on in Tools > Add-ons to make mod parts".into();
        return;
    }
    refresh(st);
    let parts: Vec<usize> = selected_nodes(st).into_iter().filter(|&i| doc(st).is_some_and(|d| ka::mod_of(d, i).is_none())).collect();
    let mut w = Wizard { several, parts, kit: (!st.modkit.cache.is_empty()).then_some(st.modkit.kit), ..Default::default() };
    if let Some(t) = ka::templates().into_iter().next() {
        apply_template(st, &mut w, &t.id);
    }
    w.template = None;
    st.status = format!("{}: {} part(s) selected", if several { "Make several mod parts" } else { "Make a mod part" }, w.parts.len());
    st.modkit.wizard = Some(w);
    st.props_tab_request = Some(Tab::ModKits);
}

fn apply_template(st: &State, w: &mut Wizard, id: &str) {
    let Some(t) = ka::templates().into_iter().find(|t| t.id == id) else { return };
    w.template = Some(t.id.clone());
    w.slot = t.slot.clone();
    w.bone = t.bone.clone();
    w.word = t.word.clone();
    w.hides = t.hides.clone();
    w.label = t.label.clone();
    w.model = doc(st).map(|d| ka::suggest_model_name(d, &vehicle(st), &t.word, &[])).unwrap_or_default();
}

fn numbered(label: &str, n: usize) -> String {
    if label.contains(' ') {
        format!("{label} {n}")
    } else {
        format!("{label}_{n}")
    }
}

/// The entries the wizard would create: (label, model, part nodes).
fn planned(st: &State, w: &Wizard) -> Vec<(String, String, Vec<usize>)> {
    let Some(d) = doc(st) else { return vec![] };
    if w.several && w.parts.len() > 1 {
        let mut taken: Vec<String> = vec![];
        w.parts
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                let m = ka::suggest_model_name(d, &vehicle(st), &w.word, &taken);
                taken.push(m.clone());
                (numbered(&w.label, i + 1), m, vec![p])
            })
            .collect()
    } else {
        vec![(w.label.clone(), w.model.clone(), w.parts.clone())]
    }
}

/// Problems that block Finish (plain words).
fn wizard_problems(st: &State, w: &Wizard) -> Vec<String> {
    let mut v = vec![];
    if w.parts.is_empty() {
        v.push("Choose the part(s) the mod is made of: select them, then \"Use the selection\".".into());
    }
    if w.label.trim().is_empty() {
        v.push("Give it a name for the mod shop.".into());
    }
    if let Some(d) = doc(st) {
        if !ka::bones(d).contains(&w.bone) {
            v.push(format!("The car has no bone '{}' a mod can attach to: pick another bone.", w.bone));
        }
        for (_, m, _) in planned(st, w) {
            if let Some(p) = ka::check_model_name(d, &m, None) {
                v.push(format!("Model name {m}: {p}"));
            }
        }
    }
    v
}

fn finish_wizard(st: &mut State) {
    let Some(w) = st.modkit.wizard.clone() else { return };
    let probs = wizard_problems(st, &w);
    if !probs.is_empty() {
        st.status = format!("Not finished: {}", probs[0]);
        return;
    }
    let plan = planned(st, &w);
    let n = plan.len();
    let reqs: Vec<ka::MakeReq> = plan
        .into_iter()
        .map(|(label, model, nodes)| ka::MakeReq { nodes, slot: w.slot.clone(), bone: w.bone.clone(), label, model: Some(model), word: Some(w.word.clone()), hides: w.hides.clone(), linked: w.linked.clone() })
        .collect();
    let veh = vehicle(st);
    let label = if n == 1 { format!("Make mod part \"{}\"", w.label) } else { format!("Make {n} mod parts \"{}\"", numbered(&w.label, 1)) + &format!(" .. {n}") };
    let kit = w.kit.filter(|&k| k < st.modkit.cache.len());
    let new_id = kit.is_none().then(|| doc(st).map(|d| ka::pick_free_id(d, None, st.modkit.scan.as_ref(), &veh)).unwrap_or(1000));
    let res = doc(st).map(|d| ka::make_entries(d, kit, new_id, &veh, &reqs, label.clone()));
    match res {
        Some(Ok((e, models))) => {
            let first = kit.map(|k| st.modkit.cache[k].entries.len()).unwrap_or(0);
            if commit(st, Ok(e), &label) {
                st.modkit.kit = kit.unwrap_or(st.modkit.cache.len().saturating_sub(1));
                st.modkit.entry = Some(first);
                st.modkit.wizard = None;
                st.modkit.log.push(format!("{label}: {}", models.join(", ")));
                st.status = crate::keys::words(format!("{label}: {} (Ctrl+Z removes it)", models.join(", ")));
            }
        }
        Some(Err(m)) => {
            if let Some(w) = st.modkit.wizard.as_mut() {
                w.error = Some(m.clone());
            }
            st.status = format!("Not finished: {m}");
        }
        None => {}
    }
}

fn wizard_window(st: &mut State, ctx: &egui::Context) {
    let Some(mut w) = st.modkit.wizard.take() else { return };
    let mut close = false;
    let mut finish = false;
    let screen = ctx.content_rect();
    egui::Window::new(if w.several { "Make several mod parts" } else { "Make a mod part" })
        .id(egui::Id::unique("kit_wizard"))
        .collapsible(false)
        .resizable(false)
        .fade_in(false)
        .fade_out(false)
        // over the right dock: the car in the viewport stays visible (bone ring, dimmed parts)
        .fixed_size(Vec2::new(500.0, 520.0))
        .default_pos(Pos2::new(screen.right() - 520.0, screen.top() + 60.0))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (i, s) in STEPS.iter().enumerate() {
                    let on = i == w.step;
                    let done = i < w.step;
                    let txt = format!("{} {s}", i + 1);
                    let r = ui.add(egui::Button::new(RichText::new(txt).size(crate::theme::pt(11.5)).color(if on { crate::theme::STRONG() } else if done { TEXT() } else { TEXT_DIM() })).fill(if on { crate::theme::ON() } else { Color32::TRANSPARENT }).frame(on));
                    crate::ui_script::probe(&format!("wiz_step_{i}"), r.rect);
                    if r.clicked() && i <= w.step {
                        w.step = i;
                        w.picking = PickFor::None;
                    }
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, false]).id_salt("wiz_body").show(ui, |ui| {
                match w.step {
                    0 => step_what(st, ui, &mut w),
                    1 => step_where(st, ui, &mut w),
                    2 => step_name(st, ui, &mut w),
                    3 => step_hide(st, ui, &mut w),
                    _ => step_check(st, ui, &w),
                }
                crate::ui_script::scroll_pending(ui);
            });
            ui.separator();
            ui.horizontal(|ui| {
                if btn(ui, "wiz_cancel", "Cancel", "Close the wizard; nothing is changed") {
                    close = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if w.step + 1 < STEPS.len() {
                        if accent_btn(ui, "wiz_next", "Next  >", "Next step", true) {
                            w.step += 1;
                            w.picking = PickFor::None;
                        }
                    } else {
                        let probs = wizard_problems(st, &w);
                        if accent_btn(ui, "wiz_finish", "Finish", "Create the mod entr(ies) as one undo step", probs.is_empty()) {
                            finish = true;
                        }
                    }
                    if w.step > 0 && btn(ui, "wiz_back", "<  Back", "Previous step") {
                        w.step -= 1;
                        w.picking = PickFor::None;
                    }
                });
            });
        });
    if !close {
        st.modkit.wizard = Some(w);
    } else {
        st.status = "Make a mod part: cancelled, nothing changed".into();
    }
    if finish {
        finish_wizard(st);
    }
}

fn parts_line(st: &mut State, ui: &mut egui::Ui, w: &mut Wizard) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(if w.parts.len() == 1 { "Part:" } else { "Parts:" }).size(crate::theme::pt(12.0)).strong().color(TEXT()));
        let mut rm = None;
        for (i, &p) in w.parts.iter().enumerate() {
            let name = node_name(st, p);
            let (c, x) = chip(ui, &name, MOD(), true, &format!("wiz_part_{i}"), "Click: select and frame it · ✕: leave it out");
            if c {
                select_node(st, p);
            }
            if x {
                rm = Some(i);
            }
        }
        if let Some(i) = rm {
            w.parts.remove(i);
        }
        if w.parts.is_empty() {
            ui.label(RichText::new("none yet: select the part in the viewport or the tree").size(crate::theme::pt(11.5)).color(ORANGE()));
        }
        if btn(ui, "wiz_use_sel", "Use the selection", "Take the parts selected in the viewport / tree") {
            w.parts = selected_nodes(st).into_iter().filter(|&i| doc(st).is_some_and(|d| ka::mod_of(d, i).is_none())).collect();
        }
    });
}

fn step_what(st: &mut State, ui: &mut egui::Ui, w: &mut Wizard) {
    parts_line(st, ui, w);
    if w.several {
        ui.label(small(format!("One mod option is made for each of the {} parts, numbered 1..{}.", w.parts.len(), w.parts.len().max(1))));
    }
    ui.add_space(6.0);
    ui.label(RichText::new("What is it?").size(crate::theme::pt(13.0)).strong().color(TEXT()));
    ui.label(small("A template fills in the slot, the bone and a name; you can change all of them in the next steps."));
    let tpls = ka::templates();
    let cw = ((ui.available_width() - 22.0) / 2.0).floor();
    let mut pick = None;
    for row in tpls.chunks(2) {
        ui.horizontal(|ui| {
            for t in row {
                let on = w.template.as_deref() == Some(t.id.as_str());
                let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, 46.0), Sense::click());
                crate::ui_script::probe(&format!("wiz_tpl_{}", t.id), r);
                let p = ui.painter();
                p.rect(r, crate::theme::rad(6), if on { crate::theme::ACCENT_DIM() } else if resp.hovered() { Color32::from_white_alpha(12) } else { BG_RAISED() }, Stroke::new(if on { 1.5 } else { 1.0 }, if on { crate::theme::FOCUS() } else { BORDER() }), egui::StrokeKind::Inside);
                let clip = p.with_clip_rect(r.shrink(3.0));
                clip.text(Pos2::new(r.left() + 10.0, r.top() + 14.0), egui::Align2::LEFT_CENTER, &t.name, FontId::new(crate::theme::pt(12.5), crate::theme::bold()), TEXT());
                clip.text(Pos2::new(r.left() + 10.0, r.top() + 32.0), egui::Align2::LEFT_CENTER, &t.blurb, FontId::new(crate::theme::pt(11.0), egui::FontFamily::Proportional), TEXT_DIM());
                if resp.clicked() {
                    pick = Some(t.id.clone());
                }
            }
        });
    }
    ui.horizontal(|ui| {
        let on = w.template.as_deref() == Some("custom");
        let r = ui.selectable_label(on, RichText::new("Custom: something else (choose the slot yourself)").size(crate::theme::pt(12.0)));
        crate::ui_script::probe("wiz_tpl_custom", r.rect);
        if r.clicked() {
            w.template = Some("custom".into());
            w.word = "mod".into();
            w.label = "MOD".into();
            w.model = doc(st).map(|d| ka::suggest_model_name(d, &vehicle(st), "mod", &[])).unwrap_or_default();
            w.step = 1;
        }
    });
    if let Some(id) = pick {
        apply_template(st, w, &id);
    }
}

fn step_where(st: &mut State, ui: &mut egui::Ui, w: &mut Wizard) {
    let slots = ka::slots();
    ui.label(RichText::new("Where does it go?").size(crate::theme::pt(13.0)).strong().color(TEXT()));
    field_label(ui, "Mod shop slot", "slot");
    let r = egui::ComboBox::from_id_salt("wiz_slot").width(280.0).selected_text(format!("{}  ·  {}", ka::slot_label(&w.slot), w.slot)).height(320.0).show_ui(ui, |ui| {
        for s in &slots {
            let r = ui.selectable_label(s.raw == w.slot, format!("{}  ·  {}", s.label, s.raw));
            crate::ui_script::probe(&format!("wiz_slot_{}", s.raw), r.rect);
            if r.clicked() {
                w.slot = s.raw.clone();
            }
        }
    });
    crate::ui_script::probe("wiz_slot", r.response.rect);
    let same: usize = st.modkit.cache.get(w.kit.unwrap_or(usize::MAX)).map(|k| k.entries.iter().filter(|e| e.slot == w.slot).count()).unwrap_or(0);
    ui.label(small(if same == 0 { "This will be option 1 in that menu.".to_string() } else { format!("The kit already has {same} option(s) in that menu: this one comes after them.") }));
    field_label(ui, "Attached to bone", "bone");
    let bones = doc(st).map(ka::bones).unwrap_or_default();
    let r = egui::ComboBox::from_id_salt("wiz_bone").width(280.0).selected_text(RichText::new(&w.bone).monospace()).height(320.0).show_ui(ui, |ui| {
        for b in &bones {
            let r = ui.selectable_label(*b == w.bone, RichText::new(b).monospace());
            crate::ui_script::probe(&format!("wiz_bone_{b}"), r.rect);
            if r.clicked() {
                w.bone = b.clone();
            }
        }
    });
    crate::ui_script::probe("wiz_bone", r.response.rect);
    let found = bones.contains(&w.bone);
    ui.add(egui::Label::new(RichText::new(if found { "The bone is marked on the car with an orange ring." } else { "The car has no bone with this name that a mod can use: pick one from the list." }).size(crate::theme::pt(11.0)).color(if found { MOD() } else { RED() })).wrap());
    if !st.modkit.cache.is_empty() {
        ui.add_space(6.0);
        ui.label(RichText::new("Kit").size(crate::theme::pt(12.0)).strong().color(TEXT()));
        let cur = w.kit.and_then(|k| st.modkit.cache.get(k)).map(|k| format!("{} (id {})", k.name, k.id)).unwrap_or_else(|| "a new kit".into());
        egui::ComboBox::from_id_salt("wiz_kit").width(280.0).selected_text(cur).show_ui(ui, |ui| {
            for (i, k) in st.modkit.cache.iter().enumerate() {
                if ui.selectable_label(w.kit == Some(i), format!("{} (id {})", k.name, k.id)).clicked() {
                    w.kit = Some(i);
                }
            }
            if ui.selectable_label(w.kit.is_none(), "a new kit (free id)").clicked() {
                w.kit = None;
            }
        });
    }
}

fn step_name(st: &mut State, ui: &mut egui::Ui, w: &mut Wizard) {
    ui.label(RichText::new("What is it called?").size(crate::theme::pt(13.0)).strong().color(TEXT()));
    field_label(ui, "Shown in the mod shop as", "label");
    let r = ui.add(egui::TextEdit::singleline(&mut w.label).desired_width(300.0));
    crate::ui_script::probe("wiz_label", r.rect);
    if w.several && w.parts.len() > 1 {
        ui.add_space(6.0);
        ui.label(small("Each part gets its own numbered entry and file:"));
        egui::Grid::new("wiz_several").num_columns(3).striped(true).spacing([10.0, 2.0]).show(ui, |ui| {
            for (l, m, nodes) in planned(st, w) {
                ui.label(RichText::new(&l).size(crate::theme::pt(11.5)));
                ui.label(RichText::new(&m).monospace().size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                ui.label(RichText::new(nodes.iter().map(|&n| node_name(st, n)).collect::<Vec<_>>().join(", ")).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                ui.end_row();
            }
        });
        return;
    }
    field_label(ui, "Model name", "model");
    let r = ui.add(egui::TextEdit::singleline(&mut w.model).desired_width(300.0).font(egui::TextStyle::Monospace));
    crate::ui_script::probe("wiz_model", r.rect);
    let msg = doc(st).and_then(|d| ka::check_model_name(d, &w.model, None));
    match msg {
        Some(m) => ui.add(egui::Label::new(RichText::new(m).size(crate::theme::pt(11.5)).color(RED())).wrap()),
        None => ui.label(RichText::new(format!("✔ Free and valid: the file will be {}.yft", w.model)).size(crate::theme::pt(11.5)).color(GREEN())),
    };
}

fn step_hide(st: &mut State, ui: &mut egui::Ui, w: &mut Wizard) {
    ui.label(RichText::new("What else changes on the car when it is fitted?").size(crate::theme::pt(13.0)).strong().color(TEXT()));
    for pf in [PickFor::Hides, PickFor::Linked] {
        let (title, field, probe) = if pf == PickFor::Hides { ("Stock parts that disappear", "hides", "wiz_hides") } else { ("Parts that appear with it", "linked", "wiz_linked") };
        field_label(ui, title, field);
        ui.horizontal_wrapped(|ui| {
            let mut rm = None;
            let items: Vec<String> = if pf == PickFor::Hides { w.hides.clone() } else { w.linked.iter().map(|&i| node_name(st, i)).collect() };
            for (i, n) in items.iter().enumerate() {
                let (c, x) = chip(ui, n, if pf == PickFor::Hides { ORANGE() } else { MOD() }, true, &format!("{probe}_{i}"), "");
                if c {
                    select_part(st, n);
                }
                if x {
                    rm = Some(i);
                }
            }
            if let Some(i) = rm {
                if pf == PickFor::Hides {
                    w.hides.remove(i);
                } else {
                    w.linked.remove(i);
                }
            }
            if items.is_empty() {
                ui.label(small("none"));
            }
        });
        ui.horizontal(|ui| {
            let on = w.picking == pf;
            let r = ui.add(egui::Button::new(RichText::new(if on { "Stop picking" } else { "Pick in the viewport / tree" }).size(crate::theme::pt(11.5)).color(if on { crate::theme::STRONG() } else { TEXT() })).fill(if on { crate::theme::ON() } else { crate::theme::BG_INPUT() }));
            crate::ui_script::probe(&format!("{probe}_pick"), r.rect);
            if r.on_hover_text("While on, every part you click is added to this list").clicked() {
                w.picking = if on { PickFor::None } else { pf };
                w.seen = st.selected;
            }
            let r = ui.add_enabled(!selected_nodes(st).is_empty(), egui::Button::new(RichText::new("+ selected").size(crate::theme::pt(11.5))));
            crate::ui_script::probe(&format!("{probe}_add"), r.rect);
            if r.clicked() {
                for i in selected_nodes(st) {
                    if w.parts.contains(&i) {
                        continue;
                    }
                    if pf == PickFor::Hides {
                        if let Some(b) = doc(st).and_then(|d| ka::bone_of(d, i)).filter(|b| ka::is_mod_bone(b)) {
                            if !w.hides.contains(&b) {
                                w.hides.push(b);
                            }
                        } else {
                            st.status = format!("{} cannot be hidden by a mod: the game only hides bones from its mod-bone list", node_name(st, i));
                        }
                    } else if !w.linked.contains(&i) {
                        w.linked.push(i);
                    }
                }
            }
        });
    }
    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new("Parts that disappear are drawn dark with red stripes on the car while this step is open. Only bones from the game's mod-bone list can be hidden (bumpers, bonnet, boot, misc_a.., extras…).").size(crate::theme::pt(11.0)).color(TEXT_FAINT())).wrap());
}

fn step_check(st: &mut State, ui: &mut egui::Ui, w: &Wizard) {
    let plan = planned(st, w);
    let kit_txt = match w.kit.and_then(|k| st.modkit.cache.get(k)) {
        Some(k) => format!("in kit {} (id {})", k.name, k.id),
        None => "in a new kit (a free id is picked for it)".into(),
    };
    ui.label(RichText::new("Check").size(crate::theme::pt(13.0)).strong().color(TEXT()));
    for (l, m, nodes) in &plan {
        let mut s = format!("\"{l}\" in the {} menu of the mod shop, {kit_txt}. It is made of {} and attached to the {} bone; it is exported as its own file {m}.yft and left out of the base car.", ka::slot_label(&w.slot), nodes.iter().map(|&n| node_name(st, n)).collect::<Vec<_>>().join(", "), w.bone);
        if !w.hides.is_empty() {
            s.push_str(&format!(" While it is fitted, {} disappear(s).", w.hides.join(", ")));
        }
        if !w.linked.is_empty() {
            s.push_str(&format!(" {} come(s) with it as linked part(s).", w.linked.iter().map(|&n| node_name(st, n)).collect::<Vec<_>>().join(", ")));
        }
        ui.add(egui::Label::new(RichText::new(s).size(crate::theme::pt(12.0)).color(TEXT())).wrap());
        ui.add_space(3.0);
    }
    for p in wizard_problems(st, w) {
        ui.add(egui::Label::new(RichText::new(p).size(crate::theme::pt(11.5)).color(RED())).wrap());
    }
    if let Some(e) = &w.error {
        ui.add(egui::Label::new(RichText::new(e).size(crate::theme::pt(11.5)).color(RED())).wrap());
    }
    ui.add_space(6.0);
    ui.label(RichText::new("What the export will write").size(crate::theme::pt(12.0)).strong().color(TEXT()));
    let veh = vehicle(st);
    for (root, name) in [(format!("fivem/{veh}/"), "FiveM resource"), (format!("lml/{veh}/"), "Single player (LML package)")] {
        ui.label(small(name));
        for (l, m, _) in &plan {
            ui.add(egui::Label::new(RichText::new(format!("  {root}stream/{m}.yft  ·  new mod part \"{l}\"")).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
        }
        ui.add(egui::Label::new(RichText::new(format!("  {root}data/carcols.meta  ·  the kit in <Kits>")).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
        ui.add(egui::Label::new(RichText::new(format!("  {root}data/carvariations.meta  ·  kit name linked in <kits>")).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
    }
    ui.add_space(4.0);
    ui.label(small(crate::keys::words("Finish makes this one undo step (Ctrl+Z removes it again).")));
}

// ---------------------------------------------------------------------------------- windows

pub fn windows(st: &mut State, ctx: &egui::Context) {
    if !on(st) {
        return;
    }
    wizard_window(st, ctx);
    import_window(st, ctx);
}

// ------------------------------------------------------------------------------- viewport

/// Bone ring of the wizard's "Where" step, and the preview badge.
pub fn viewport_overlay(st: &State, ui: &egui::Ui, rect: Rect) {
    if !on(st) {
        return;
    }
    let painter = ui.painter_at(rect);
    if let Some(w) = st.modkit.wizard.as_ref().filter(|w| w.step == 1) {
        let bi = doc(st).and_then(|d| (0..d.nodes.len()).find(|&i| ka::mod_of(d, i).is_none() && ka::bone_of(d, i).as_deref() == Some(w.bone.as_str())));
        if let (Some(i), Some(s)) = (bi, st.scene.as_ref()) {
            if let Some(n) = s.nodes.get(i) {
                let pr = crate::subsel::Proj::new(st);
                let p = n.world.w_axis.truncate();
                if let Some(q) = pr.screen(p).filter(|q| rect.contains(*q)) {
                    painter.circle_stroke(q, 16.0, Stroke::new(3.0, MOD()));
                    painter.circle_stroke(q, 24.0, Stroke::new(1.5, MOD().gamma_multiply(0.6)));
                    painter.circle_filled(q, 3.5, MOD());
                    let g = painter.layout_no_wrap(format!("bone {}", w.bone), FontId::new(crate::theme::pt(13.0), crate::theme::bold()), Color32::BLACK);
                    let br = Rect::from_min_size(q + Vec2::new(28.0, -22.0), g.size() + Vec2::new(10.0, 6.0));
                    painter.rect_filled(br, crate::theme::rad(4), MOD());
                    painter.galley(br.min + Vec2::new(5.0, 3.0), g, Color32::BLACK);
                }
            }
        }
    }
    if st.modkit.preview {
        let txt = match st.modkit.mode {
            PreviewMode::All => "MOD SHOP PREVIEW · everything shown".to_string(),
            PreviewMode::Stock => format!("MOD SHOP PREVIEW · stock car · {} part(s) hidden, not deleted", st.modkit.hidden.len()),
            PreviewMode::Choice => {
                let fitted: Vec<String> = st.modkit.choice.iter().filter(|(_, &c)| c > 0).filter_map(|(s, &c)| st.modkit.cache.get(st.modkit.kit).and_then(|k| k.entries.iter().filter(|e| e.slot == *s).nth(c - 1)).map(|e| e.label.clone())).collect();
                format!("MOD SHOP PREVIEW · {} · {} part(s) hidden, not deleted", if fitted.is_empty() { "stock".to_string() } else { fitted.join(" + ") }, st.modkit.hidden.len())
            }
        };
        let g = painter.layout_no_wrap(txt, FontId::new(crate::theme::pt(13.5), crate::theme::bold()), Color32::BLACK);
        // below the viewport's toolbar rows (they are drawn over the top ~130 px)
        let r = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + (rect.height() * 0.22).clamp(150.0, 190.0)), g.size() + Vec2::new(24.0, 12.0));
        painter.rect_filled(r, crate::theme::rad(6), MOD());
        painter.galley(r.center() - g.size() * 0.5, g, Color32::BLACK);
    }
}

// ------------------------------------------------------------------------------- menus

/// Main menu entries (Tools).
pub fn tools_menu(st: &mut State, ui: &mut egui::Ui) {
    if !on(st) {
        return;
    }
    let r = crate::menu::btn(ui, "panel.modkits", "Mod kits…");
    crate::ui_script::probe_in(ui, "menu_modkits", r.rect);
    if r.clicked() {
        st.props_tab_request = Some(Tab::ModKits);
        ui.close();
    }
    let r = crate::menu::btn(ui, "", "Make a mod part…");
    crate::ui_script::probe_in(ui, "menu_make_mod", r.rect);
    if r.clicked() {
        open_wizard(st, false);
        ui.close();
    }
}

/// Tree context menu entries: 0 = Make a mod part from this…, 1 = Show in the Mod kits panel,
/// 2 = Make it a normal part again (the last two only on mod parts).
pub fn tree_menu(ui: &mut egui::Ui, name: &str, is_mod: bool) -> Option<u8> {
    let mut out = None;
    if is_mod {
        let r = crate::menu::btn(ui, "panel.modkits", "Show in the Mod kits panel");
        crate::ui_script::probe(&format!("tree_show_mod_{name}"), r.rect);
        if r.clicked() {
            out = Some(1);
        }
        let r = crate::menu::btn(ui, "", "Make it a normal part again").on_hover_text("It stops being a mod option and goes back into the base car (one undo step)");
        crate::ui_script::probe(&format!("tree_unmark_mod_{name}"), r.rect);
        if r.clicked() {
            out = Some(2);
        }
    } else {
        let r = crate::menu::btn(ui, "", "Make a mod part from this…");
        crate::ui_script::probe(&format!("tree_make_mod_{name}"), r.rect);
        if r.clicked() {
            out = Some(0);
        }
    }
    if out.is_some() {
        ui.close();
    }
    out
}

/// Tree "Show in the Mod kits panel": the kit + entry using this node (or its mod ancestor).
pub fn show_node(st: &mut State, i: usize) {
    let Some(model) = doc(st).and_then(|d| ka::mod_of(d, i)) else { return };
    let kits = kits(st);
    let hit = kits.iter().enumerate().find_map(|(k, kit)| kit.entries.iter().position(|e| e.model == model || e.linked.contains(&model)).map(|e| (k, e)));
    match hit {
        Some((k, e)) => goto(st, Some(k), Some(e), &[]),
        None => {
            st.status = format!("{model} is flagged as a mod part but no kit lists it");
            st.props_tab_request = Some(Tab::ModKits);
        }
    }
}

/// Tree "Make it a normal part again": unflag the mod part's top node.
pub fn unmark_node(st: &mut State, i: usize) {
    let Some(d) = doc(st) else { return };
    let Some(model) = ka::mod_of(d, i) else { return };
    // the flagged top node of this part
    let mut top = i;
    while let Some(p) = d.nodes[top].parent {
        if ka::mod_of(d, p).as_deref() == Some(model.as_str()) {
            top = p;
        } else {
            break;
        }
    }
    let r = ka::unmark(d, &[top]);
    commit(st, r, "Back to a normal part");
}

/// Modify panel group body.
pub fn modify_section(st: &mut State, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        if btn(ui, "mod_make", "Make a mod part…", "Turn the selected part into a mod shop option") {
            open_wizard(st, false);
        }
        if btn(ui, "mod_several", "Make several…", "One mod option per selected part") {
            open_wizard(st, true);
        }
        if btn(ui, "mod_panel", "Mod kits panel", "Open the Mod kits panel") {
            st.props_tab_request = Some(Tab::ModKits);
        }
    });
}

/// Library: after an insert, offer to make the inserted part a mod option.
pub fn library_offer(st: &mut State, ui: &mut egui::Ui, part: Option<usize>) {
    if !on(st) {
        return;
    }
    let Some(i) = part else { return };
    let Some(name) = doc(st).and_then(|d| d.nodes.get(i)).map(|n| n.name.clone()) else { return };
    if doc(st).is_some_and(|d| ka::mod_of(d, i).is_some()) {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if btn(ui, "lib_add_mod", "Add as a mod option…", "Make the part you just inserted a mod shop option (wizard)") {
            select_node(st, i);
            open_wizard(st, false);
        }
        ui.label(small(format!("for {name}")));
    });
}

// ---------------------------------------------------------------------------- preflight

/// Kit findings section in the Preflight panel (fix hint + Go to).
pub fn preflight_section(st: &mut State, ui: &mut egui::Ui) {
    if doc(st).is_none() {
        return;
    }
    if !on(st) {
        // no kit findings; the host's single notice instead (only when kits exist)
        if off_notice(st).is_some() {
            off_notice_card(st, ui, "preflight_modkits_switch_on");
            ui.add_space(4.0);
        }
        return;
    }
    let kits = kits(st);
    if kits.is_empty() {
        return;
    }
    load_scan_cache(st);
    let finds = findings_now(st);
    let (mut go, mut fix) = (None, None);
    let (e, w) = (finds.iter().filter(|f| f.level == Level::Error).count(), finds.iter().filter(|f| f.level == Level::Warn).count());
    let col = if e > 0 { RED() } else if w > 0 { ORANGE() } else { GREEN() };
    egui::CollapsingHeader::new(RichText::new(format!("Mod kits: {e} error(s), {w} warning(s), {} note(s)", finds.len() - e - w)).strong().color(col)).id_salt("preflight_kits").default_open(true).show(ui, |ui| {
        if finds.is_empty() {
            ui.label(RichText::new("✔ No problems in the mod kits.").size(crate::theme::pt(11.5)).color(GREEN()));
        }
        // rows by hand (a wrapped label inside a Grid cell never gets the full width)
        let msg_w = (ui.available_width() - 190.0).max(220.0);
        for (i, f) in finds.iter().enumerate() {
            let c = match f.level {
                Level::Error => RED(),
                Level::Warn => ORANGE(),
                Level::Info => TEXT_DIM(),
            };
            ui.horizontal_top(|ui| {
                ui.add_sized([62.0, 18.0], egui::Label::new(RichText::new(&f.rule).monospace().size(crate::theme::pt(11.5)).color(c)));
                ui.allocate_ui_with_layout(Vec2::new(msg_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(msg_w);
                    ui.add(egui::Label::new(RichText::new(&f.message).size(crate::theme::pt(12.0)).color(TEXT())).wrap());
                    if !f.hint.is_empty() {
                        ui.add(egui::Label::new(small(format!("Fix: {}", f.hint))).wrap());
                    }
                });
                if let Some(c) = ka::fixable(f) {
                    let r = ui.small_button("Fix").on_hover_text("Give the kit a free id single player can use (one undo step)");
                    crate::ui_script::probe(&format!("preflight_kit_fix_{i}"), r.rect);
                    if r.clicked() {
                        fix = Some(c);
                    }
                }
                let r = ui.small_button("Go to");
                crate::ui_script::probe(&format!("preflight_kit_goto_{i}"), r.rect);
                if r.on_hover_text("Open the Mod kits panel on this kit / entry").clicked() {
                    go = Some((f.kit, f.entry, f.nodes.clone()));
                }
            });
            ui.add_space(3.0);
        }
    });
    ui.add_space(4.0);
    if let Some((k, e, n)) = go {
        goto(st, k, e, &n);
    }
    if let Some(f) = fix {
        crate::checks_ui::fix_one(st, &f);
        refresh_preview(st);
    }
}

// ---------------------------------------------------------------------------------- export

/// Export panel: the mod files + meta sections the chosen layout will write.
pub fn export_section(st: &mut State, ui: &mut egui::Ui, model: &str) {
    if !on(st) {
        if off_notice(st).is_some() {
            section(ui, "Mod kits");
            off_notice_card(st, ui, "export_modkits_switch_on");
        }
        return;
    }
    let kits = kits(st);
    if kits.is_empty() {
        return;
    }
    section(ui, "Mod kits in the package");
    card(ui, |ui| {
        ui.horizontal(|ui| {
            for (on, txt, probe) in [(true, "FiveM", "export_kits_fivem"), (false, "Single player", "export_kits_sp")] {
                let r = ui.selectable_label(st.modkit.layout_fivem == on, RichText::new(txt).size(crate::theme::pt(11.5)));
                crate::ui_script::probe(probe, r.rect);
                if r.clicked() {
                    st.modkit.layout_fivem = on;
                }
            }
            ui.label(small(format!("{} kit(s), {} entr(ies)", kits.len(), kits.iter().map(|k| k.entries.len()).sum::<usize>())));
        });
        let lay = if st.modkit.layout_fivem { Layout::FiveM } else { Layout::SinglePlayer };
        match doc(st).and_then(|d| ka::planned_files(d, model, lay)) {
            Some(files) => {
                for f in &files {
                    ui.add(egui::Label::new(RichText::new(&f.path).monospace().size(crate::theme::pt(10.5)).color(if f.what.starts_with("NOT") { ORANGE() } else { TEXT() })).wrap());
                    ui.add(egui::Label::new(small(format!("      {}", f.what))).wrap());
                }
                // after a build: compare with what the package really holds
                if let Some((ok, msg)) = export_check(st) {
                    ui.add(egui::Label::new(RichText::new(msg).size(crate::theme::pt(11.0)).color(if ok { GREEN() } else { ORANGE() })).wrap());
                }
            }
            None => {
                for k in &kits {
                    ui.label(RichText::new(format!("{} (id {})", k.name, k.id)).size(crate::theme::pt(11.5)).color(TEXT()));
                    for e in &k.entries {
                        ui.label(RichText::new(format!("   {}.yft  ·  {} · {}", e.model, e.label, ka::slot_label(&e.slot))).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM()));
                    }
                }
                ui.add(egui::Label::new(small("The exporter does not write mod kits yet: this is the kit data that will go into the package.")).wrap());
            }
        }
    });
}

// ---------------------------------------------------------------------------------- script

/// After a package build: do the mod files in the package equal the planned list?
pub fn export_check(st: &State) -> Option<(bool, String)> {
    let rep = st.export.report.as_ref()?;
    let d = doc(st)?;
    let want = ka::exported_mod_files(d);
    let got: BTreeSet<String> = rep.files.iter().filter_map(|(f, _)| f.strip_prefix("stream/")).map(|f| f.to_ascii_lowercase()).filter(|f| want.contains(f)).collect();
    let missing: Vec<&String> = want.difference(&got).collect();
    Some(if missing.is_empty() {
        (true, format!("✔ The last build wrote all {} mod part file(s) listed above ({}).", want.len(), want.iter().cloned().collect::<Vec<_>>().join(", ")))
    } else {
        (false, format!("The last build is missing {}: build the package again.", missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")))
    })
}

/// Hash of the whole document state the kit edits touch: scene props, every node's name +
/// props (mod flags), and the geometry (positions / indices). Undo must return to it.
pub fn scene_hash(st: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Some(d) = doc(st) {
        d.props.hash(&mut h);
        for n in &d.nodes {
            n.name.hash(&mut h);
            n.props.hash(&mut h);
            n.parent.hash(&mut h);
        }
        for m in &d.meshes {
            for p in &m.positions {
                p.map(f32::to_bits).hash(&mut h);
            }
            m.indices.hash(&mut h);
        }
    }
    h.finish()
}

pub fn dump(st: &State) -> String {
    let k = &st.modkit.cache;
    let entries: usize = k.iter().map(|x| x.entries.len()).sum();
    let finds = findings_now(st);
    let d = doc(st);
    format!(
        "scene-hash {:016x}; sel {:?}; kits: {} kit(s) {} entr(ies) [{}]; planned {:?}; export-check {:?}; preview {} mode {:?} choice {:?} hidden {:?}; vis-hash {:016x} (before preview {}); wizard {}; findings {} [{}]; scan {}",
        scene_hash(st),
        selected_nodes(st).iter().map(|&i| node_name(st, i)).collect::<Vec<_>>(),
        k.len(),
        entries,
        k.iter().map(|x| format!("{}#{}: {}", x.name, x.id, x.entries.iter().map(|e| format!("{}={}{:?} hides{:?}", e.label, e.model, e.nodes, e.hides)).collect::<Vec<_>>().join(", "))).collect::<Vec<_>>().join(" | "),
        d.and_then(|d| ka::planned_files(d, &vehicle(st), Layout::FiveM)).unwrap_or_default().iter().map(|p| p.path.clone()).collect::<Vec<_>>(),
        export_check(st).map(|x| x.1),
        st.modkit.preview,
        st.modkit.mode,
        st.modkit.choice,
        st.modkit.hidden.iter().filter_map(|&i| d.and_then(|d| d.nodes.get(i)).map(|n| n.name.clone())).collect::<Vec<_>>(),
        vis_hash(st),
        st.modkit.vis_before.map(|h| format!("{h:016x}")).unwrap_or_else(|| "-".into()),
        st.modkit.wizard.as_ref().map(|w| format!("step {} parts {:?} slot {} bone {} label {:?} model {} hides {:?} linked {:?} ghost {}", w.step + 1, w.parts.iter().map(|&i| node_name(st, i)).collect::<Vec<_>>(), w.slot, w.bone, w.label, w.model, w.hides, w.linked.iter().map(|&i| node_name(st, i)).collect::<Vec<_>>(), st.modkit.ghost.len())).unwrap_or_else(|| "closed".into()),
        finds.len(),
        finds.iter().map(|f| format!("{}{}", f.rule, if f.level == Level::Error { "(E)" } else { "" })).collect::<Vec<_>>().join(","),
        st.modkit.scan.as_ref().map(|s| format!("{} kit ids {:?} / {} siren ids", s.kits.len(), s.kits.iter().map(|f| f.id).collect::<Vec<_>>(), s.sirens.len())).unwrap_or_else(|| "-".into()),
    )
}

pub fn until(st: &State, cond: &str) -> Option<bool> {
    match cond {
        "modkits-on" => Some(on(st)),
        "modkits-off" => Some(!on(st)),
        "wizard-closed" => Some(st.modkit.wizard.is_none()),
        "kit-preview" => Some(st.modkit.preview),
        "export-built" => Some(st.export.report.is_some()),
        _ => None,
    }
}

/// Keep the cache + preview current when the document changes (undo of a kit edit, ...).
pub fn after_doc_change(st: &mut State) {
    refresh(st);
    refresh_preview(st);
}
