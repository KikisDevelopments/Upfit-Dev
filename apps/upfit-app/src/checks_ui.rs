//! The checks UI on the checks core (`upfit_export::checks`).
//!
//! * Preflight panel: a CHECKS section above the export findings: counts per severity, a filter
//!   box, findings grouped by category with a severity icon, the plain message, the fix hint,
//!   "Go to" (part / material / texture / meta field), "Fix" when the core offers one (one undo
//!   step; the list is re-checked after every document change), "Fix all N" (one undo step for
//!   the whole kind), and "Don't show this check again" (switches the check off for this
//!   project: one undo step).
//! * The "Checks" settings window (Preflight header + Tools > Checks settings…): every check in
//!   the registry grouped by category with on / off, severity override, explanation, source
//!   and a "game files" / "community advice" tag; search; only changed / only off; reset to
//!   defaults. Settings live in the project (scene prop, journaled), so they survive reopen.
//!
//! Every call into the core goes through the small adapter functions at the top of this file.

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use upfit_export::checks::{self as core, Category, CheckFinding, CheckInfo, CheckSettings, Severity, Verified};
use upfit_scene::edit::SceneEdit;

use crate::app::{State, Tab};
use crate::theme::{ACCENT, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::theme::chip;

#[allow(non_snake_case)]

fn RED() -> Color32 {

    crate::theme::error_or(Color32::from_rgb(0xE5, 0x48, 0x4D))

}
#[allow(non_snake_case)]
fn GREEN() -> Color32 {
    if crate::theme::depth() {
        return TEXT();
    }
    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x8A))
}

// ------------------------------------------------------------------------------- adapter

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

pub fn settings(st: &State) -> CheckSettings {
    doc(st).map(CheckSettings::from_scene).unwrap_or_default()
}

fn context(st: &State) -> core::CheckContext {
    // siren ids used by other cars in the folder the mod kit section scanned
    // (that scan belongs to the Mod kits add-on)
    let other_siren_ids = st.modkit.scan.as_ref().filter(|_| crate::modkit_ui::on(st)).map(crate::kit_api::other_siren_ids);
    let other_kit_ids = st.modkit.scan.as_ref().map(crate::kit_api::other_kit_ids);
    core::CheckContext { other_kit_ids, model: Some(crate::meta_panel::default_name(st)), other_siren_ids, ..Default::default() }
}

/// (finding, one-click fix label) for the scene as it is now.
fn run(st: &State) -> Vec<(CheckFinding, Option<String>)> {
    let Some(d) = doc(st) else { return vec![] };
    let s = CheckSettings::from_scene(d);
    let cx = context(st);
    let mut all = core::run_checks_with(d, &cx, &s);
    // the Model health panel's last report (texture memory, LOD triangles, buffer sizes ...):
    // same settings, so those checks can be switched off / re-graded here too
    if let Some(rep) = st.health.report.as_ref() {
        all.extend(s.apply(core::from_health(rep)));
    }
    all.into_iter()
        .map(|f| {
            let fix = core::info(&f.check).filter(|c| c.one_click_fix).and_then(|_| core::fix_for(d, &f, &cx)).map(|x| x.label);
            (f, fix)
        })
        // what the switched-on add-ons found (they are in the registry like any check)
        .chain(crate::addon_tools::findings(st).into_iter().filter_map(|(f, fix)| Some((s.apply(vec![f]).pop()?, fix))))
        .collect()
}

/// Checks that belong to an add-on: its script finds and fixes.
fn of_addon(id: &str) -> bool {
    core::info(id).is_some_and(|c| c.origin == core::Origin::Addon)
}

fn sev_label(s: Severity) -> &'static str {
    match s {
        Severity::Severe => "Error",
        Severity::Warning => "Warning",
        Severity::Info => "Note",
    }
}

fn sev_color(s: Severity) -> Color32 {
    match s {
        Severity::Severe => RED(),
        Severity::Warning => ORANGE(),
        Severity::Info => crate::theme::fit(Color32::from_rgb(0x8F, 0xA6, 0xC8)),
    }
}

/// A severity icon painted as one widget (the UI font has no warning glyphs): red disc with a
/// cross, orange triangle with "!", blue-grey disc with "i".
fn sev_icon(ui: &mut egui::Ui, s: Severity) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    let id = match s {
        Severity::Severe => "status.error",
        Severity::Warning => "status.warning",
        Severity::Info => "status.info",
    };
    crate::icons::paint(ui.painter(), id, r.center(), 16.0, sev_color(s));
    resp.on_hover_text(sev_label(s))
}

/// Store new settings = one undo step.
fn store(st: &mut State, s: &CheckSettings, label: &str) -> bool {
    let Some(e) = doc(st).and_then(|d| s.edit(d)) else { return false };
    let e = SceneEdit::Batch { label: label.to_string(), edits: vec![e] };
    let ok = st.apply_edit(e, None);
    st.checks.dirty = true;
    ok
}

// ------------------------------------------------------------------------------- state

#[derive(Default)]
pub struct ChecksUi {
    /// findings of the last run + fix labels; recomputed when `dirty`
    cache: Vec<(CheckFinding, Option<String>)>,
    pub dirty: bool,
    pub runs: u32,
    pub last_ms: f64,
    pub filter: String,
    /// severities hidden in the Preflight list
    pub hide: [bool; 3],
    /// the settings window
    pub window: bool,
    /// the window's Close button was pressed
    pub close_req: bool,
    pub search: String,
    /// 0 = every check, 1 = only changed, 2 = only switched off
    pub show: u8,
    /// categories opened in the settings window (by label)
    pub open_cats: std::collections::BTreeSet<String>,
    /// confirm for Reset to defaults
    confirm_reset: bool,
}

pub fn after_doc_change(st: &mut State) {
    st.checks.dirty = true;
}

fn ensure(st: &mut State) {
    if !st.checks.dirty && st.checks.runs > 0 {
        return;
    }
    let t = std::time::Instant::now();
    let v = run(st);
    st.checks.last_ms = t.elapsed().as_secs_f64() * 1000.0;
    st.checks.cache = v;
    st.checks.dirty = false;
    st.checks.runs += 1;
}

fn counts(v: &[(CheckFinding, Option<String>)]) -> [usize; 3] {
    let mut c = [0; 3];
    for (f, _) in v {
        c[match f.severity() {
            Severity::Severe => 0,
            Severity::Warning => 1,
            Severity::Info => 2,
        }] += 1;
    }
    c
}

/// Errors, warnings and notes of the switched-on checks right now.
pub fn counts_now(st: &mut State) -> [usize; 3] {
    // the checks of add-ons run on their own worker and are counted once they answered
    st.tools.want_findings = true;
    ensure(st);
    counts(&st.checks.cache)
}

/// A finding as a checklist item keeps it: (check, subject, message).
pub fn links(st: &mut State) -> Vec<(String, String, String)> {
    ensure(st);
    st.checks.cache.iter().map(|(f, _)| (f.check.to_string(), f.finding.subject.clone().unwrap_or_default(), f.message())).map(|(a, b, c)| (a, b, c.to_string())).collect()
}

pub fn find(st: &mut State, check: &str, subject: &str) -> Option<CheckFinding> {
    ensure(st);
    st.checks.cache.iter().map(|x| &x.0).find(|f| f.check == check && f.finding.subject.as_deref().unwrap_or_default() == subject).cloned()
}

// ------------------------------------------------------------------------------- actions

/// Apply the core's one-click fix of the `i`-th listed finding (recomputed on the scene as it is).
pub fn fix_one(st: &mut State, f: &CheckFinding) -> bool {
    if of_addon(&f.check) {
        return crate::addon_tools::fix(st, &f.check, Some(f)) > 0;
    }
    let cx = context(st);
    let Some(fix) = doc(st).and_then(|d| core::fix_for(d, f, &cx)) else {
        st.status = "This finding has no one-click fix any more (the scene changed): re-check".into();
        st.checks.dirty = true;
        return false;
    };
    let label = fix.label.clone();
    let e = SceneEdit::Batch { label: format!("Fix: {label}"), edits: vec![fix.edit] };
    if st.apply_edit(e, None) {
        st.checks.dirty = true;
        ensure(st);
        let left = st.checks.cache.iter().filter(|(x, _)| x.check == f.check).count();
        st.status = format!("Fixed: {label} (one undo step; {left} finding(s) of this kind left)");
        true
    } else {
        false
    }
}

/// Fix every finding of check `id`: fixes are computed one after another on a working copy
/// (each on the scene the previous one left) and committed as ONE undo step.
pub fn fix_all(st: &mut State, id: &str) -> usize {
    if of_addon(id) {
        return crate::addon_tools::fix(st, id, None);
    }
    let Some(d) = doc(st) else { return 0 };
    let mut work = d.clone_without_textures();
    let s = CheckSettings::from_scene(d);
    let cx = context(st);
    let mut edits = vec![];
    let mut tried = std::collections::BTreeSet::new();
    for _ in 0..500 {
        let all = core::run_checks_with(&work, &cx, &s);
        let next = all.iter().filter(|f| f.check == id).find_map(|f| {
            let key = format!("{}|{}|{:?}", f.finding.id, f.finding.message, f.finding.subject);
            if tried.contains(&key) {
                return None;
            }
            tried.insert(key);
            core::fix_for(&work, f, &cx)
        });
        let Some(fix) = next else { break };
        if fix.edit.apply(&mut work).is_err() {
            break;
        }
        edits.push(fix.edit);
    }
    let n = edits.len();
    if n == 0 {
        st.status = "Nothing to fix for this check".into();
        return 0;
    }
    let title = core::info(id).map(|c| c.title).unwrap_or(id);
    if st.apply_edit(SceneEdit::Batch { label: format!("Fix all: {title} ({n})"), edits }, None) {
        st.checks.dirty = true;
        st.status = format!("Fixed {n} finding(s) of \"{title}\" in one undo step");
    }
    n
}

pub fn switch_off(st: &mut State, id: &str) {
    let mut s = settings(st);
    s.set_enabled(id, false);
    let title = core::info(id).map(|c| c.title).unwrap_or(id).to_string();
    if store(st, &s, &format!("Switch off check: {title}")) {
        st.status = crate::keys::words(format!("\"{title}\" is switched off for this project. Turn it back on in Checks settings (Ctrl+Z also brings it back)."));
    }
}

/// Go to what a finding points at: parts (selected + framed), material, texture, meta field.
pub fn goto(st: &mut State, f: &CheckFinding) {
    if let Some(n) = f.targets.nodes.first() {
        let ids: Vec<usize> = f.targets.nodes.iter().map(|t| t.node).collect();
        let n = n.node;
        if st.scene.as_ref().is_some_and(|s| n < s.nodes.len()) {
            st.selection.nodes = ids.iter().copied().filter(|i| st.scene.as_ref().is_some_and(|s| *i < s.nodes.len())).collect();
            st.select(Some(n), true);
            st.frame_sel_pending = true;
            st.status = format!("Go to: {} part(s), first {}", ids.len(), f.targets.nodes[0].name);
            return;
        }
    }
    if let Some(&m) = f.targets.materials.first() {
        st.select_material(Some(m), true);
        st.frame_material_pending = Some(m);
        st.props_tab_request = Some(Tab::Materials);
        st.status = format!("Go to: material {m}");
        return;
    }
    if let Some(t) = f.targets.textures.first() {
        let hit = st.scene.as_ref().and_then(|s| s.materials.iter().position(|m| m.slots.iter().any(|x| x.name.eq_ignore_ascii_case(t))));
        match hit {
            Some(i) => {
                st.select_material(Some(i), true);
                st.props_tab_request = Some(Tab::Materials);
                st.status = format!("Go to: the material that uses texture {t}");
            }
            None => st.status = format!("Go to: no material uses texture {t}"),
        }
        return;
    }
    if let Some(m) = f.meta.first() {
        match m.file.as_str() {
            "carcols" => {
                st.props_tab_request = Some(Tab::Lighting);
                if let Some(r) = m.siren_row {
                    st.lighting.sel = [r].into_iter().collect();
                    st.lighting.expanded = [r].into_iter().collect();
                }
                st.status = format!("Go to: carcols {}{}", m.field, m.siren_row.map(|r| format!(" (siren row {})", r + 1)).unwrap_or_default());
            }
            file => {
                st.props_tab_request = Some(Tab::Meta);
                st.meta.section = match file {
                    "carvariations" => crate::meta_panel::Section::Variations,
                    "handling" => crate::meta_panel::Section::Handling,
                    _ => crate::meta_panel::Section::Vehicle,
                };
                st.status = format!("Go to: {file}.meta field {}", m.field);
            }
        }
        return;
    }
    st.status = "This finding is about the whole car (nothing to go to)".into();
}

// ------------------------------------------------------------------------------- Preflight

fn small(t: impl Into<String>) -> RichText {
    RichText::new(t).size(crate::theme::pt(11.0)).color(TEXT_DIM())
}

/// Category label of a finding (registry entry; unknown ids under "Other").
fn cat_of(f: &CheckFinding) -> (u8, &'static str) {
    core::info(&f.check).map(|c| (c.category as u8, c.category.label())).unwrap_or((255, "Other"))
}

pub fn preflight_section(st: &mut State, ui: &mut egui::Ui) {
    if doc(st).is_none() {
        return;
    }
    // add-on checks run on their own worker; the list follows when they answer
    st.tools.want_findings = true;
    ensure(st);
    for (name, e) in crate::addon_tools::finding_errors(st) {
        let r = ui.add(egui::Label::new(RichText::new(format!("The checks of the add-on {name} stopped with an error and are not listed: {}", e.text)).size(crate::theme::pt(11.5)).color(ORANGE())).wrap());
        crate::ui_script::probe("checks_addon_error", r.rect);
        if let Some(d) = &e.details {
            crate::addon_tools::details_ui(ui, &format!("checks_{name}"), "Details", d);
        }
    }
    crate::addon_tools::fix_result(st, ui);
    let all = st.checks.cache.clone();
    let c = counts(&all);
    let plural = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    let head = RichText::new(format!("{}, {}, {}", plural(c[0], "error"), plural(c[1], "warning"), plural(c[2], "note"))).font(egui::FontId::new(crate::theme::pt(16.0), crate::theme::bold()));
    let mut act: Option<Box<dyn FnOnce(&mut State)>> = None;
    egui::CollapsingHeader::new(head.color(TEXT()))
        .id_salt("preflight_checks")
        .default_open(true)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let r = ui.add(egui::TextEdit::singleline(&mut st.checks.filter).hint_text("Filter findings…").desired_width(170.0));
                crate::ui_script::probe("checks_filter", r.rect);
                for (k, s) in [Severity::Severe, Severity::Warning, Severity::Info].into_iter().enumerate() {
                    let on = !st.checks.hide[k];
                    let r = ui.selectable_label(on, RichText::new(format!("{} {}", c[k], match s { Severity::Severe => "errors", Severity::Warning => "warnings", Severity::Info => "notes" })).size(crate::theme::pt(11.5)).color(if on { TEXT() } else { TEXT_DIM() }));
                    crate::ui_script::probe(&format!("checks_show_{}", sev_label(s).to_ascii_lowercase()), r.rect);
                    if r.on_hover_text("Show / hide this severity in the list").clicked() {
                        st.checks.hide[k] = !st.checks.hide[k];
                    }
                }
                let r = ui.button(RichText::new("Re-check").size(crate::theme::pt(11.5)));
                crate::ui_script::probe("checks_recheck", r.rect);
                if r.on_hover_text("Run every switched-on check again").clicked() {
                    st.checks.dirty = true;
                }
                let r = ui.button(RichText::new("Checks settings…").size(crate::theme::pt(11.5)));
                crate::ui_script::probe("checks_settings_open", r.rect);
                if r.on_hover_text("Switch checks on / off and change how serious each one is (saved with the project)").clicked() {
                    st.checks.window = true;
                }
                });
            if all.is_empty() {
                ui.label(RichText::new("No findings from the switched-on checks.").size(crate::theme::pt(11.5)).color(GREEN()));
                return;
            }
            let flt = st.checks.filter.trim().to_ascii_lowercase();
            let shown: Vec<(usize, &(CheckFinding, Option<String>))> = all
                .iter()
                .enumerate()
                .filter(|(_, (f, _))| {
                    let k = match f.severity() {
                        Severity::Severe => 0,
                        Severity::Warning => 1,
                        Severity::Info => 2,
                    };
                    !st.checks.hide[k]
                })
                .filter(|(_, (f, _))| flt.is_empty() || format!("{} {} {} {} {}", f.check, f.message(), f.hint, f.finding.subject.clone().unwrap_or_default(), core::info(&f.check).map(|c| c.title).unwrap_or("")).to_ascii_lowercase().contains(&flt))
                .collect();
            if shown.is_empty() {
                ui.label(small("No finding matches the filter."));
            }
            // per kind: how many share the check (for "Fix all N")
            let mut per_kind: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
            for (f, fx) in &all {
                let e = per_kind.entry(f.check.as_str()).or_default();
                e.0 += 1;
                e.1 += fx.is_some() as usize;
            }
            // group by category (registry order)
            let mut groups: BTreeMap<(u8, &'static str), Vec<(usize, &(CheckFinding, Option<String>))>> = BTreeMap::new();
            for x in shown {
                groups.entry(cat_of(&x.1 .0)).or_default().push(x);
            }
            let msg_w = (ui.available_width() - 90.0).max(240.0);
            for ((_, cat), rows) in groups {
                egui::CollapsingHeader::new(RichText::new(format!("{cat}   {}", rows.len())).font(egui::FontId::new(crate::theme::pt(13.0), crate::theme::bold())).color(TEXT()))
                    .id_salt(("checks_cat", cat))
                    .default_open(true)
                    .show(ui, |ui| surface(ui, |ui| {
                        for (i, (f, fix)) in rows {
                            let title = core::info(&f.check).map(|c| c.title).unwrap_or("");
                            ui.horizontal_top(|ui| {
                                {
                                    let source = if of_addon(&f.check) { format!(", {}", f.finding.source) } else { String::new() };
                                    let r = sev_icon(ui, f.severity());
                                    r.on_hover_text(format!("{title} ({}{source})", f.finding.id));
                                }
                                ui.allocate_ui_with_layout(Vec2::new(msg_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                                    ui.set_width(msg_w);
                                    let (text, hint) = in_app(&f.check, f.message(), &f.hint);
                                    ui.add(egui::Label::new(RichText::new(text).size(crate::theme::pt(12.0)).color(TEXT())).wrap());
                                    if !hint.is_empty() {
                                        ui.add(egui::Label::new(RichText::new(format!("Fix: {hint}")).color(TEXT_DIM())).wrap());
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        learn_links(ui, &f.check, &format!("check_learn_{i}"));
                                        let has_target = !f.targets.nodes.is_empty() || !f.targets.materials.is_empty() || !f.targets.textures.is_empty() || !f.meta.is_empty();
                                        if has_target {
                                            let r = ui.small_button("Go to");
                                            crate::ui_script::probe(&format!("check_goto_{i}"), r.rect);
                                            if r.on_hover_text(goto_tip(f)).clicked() {
                                                let f = f.clone();
                                                act = Some(Box::new(move |st| goto(st, &f)));
                                            }
                                        }
                                        if let Some(l) = fix {
                                            let b = ui.add(egui::Button::new(RichText::new("Fix").size(crate::theme::pt(11.0)).color(crate::theme::STRONG())).fill(crate::theme::soft(0.75)).small());
                                            crate::ui_script::probe(&format!("check_fix_{i}"), b.rect);
                                            if b.on_hover_text(format!("{l} (one undo step)")).clicked() {
                                                let f = f.clone();
                                                act = Some(Box::new(move |st| {
                                                    fix_one(st, &f);
                                                }));
                                            }
                                            let (n, nf) = per_kind.get(f.check.as_str()).copied().unwrap_or((0, 0));
                                            if nf > 1 {
                                                let b = ui.small_button(format!("Fix all {n}"));
                                                crate::ui_script::probe(&format!("check_fixall_{i}"), b.rect);
                                                if b.on_hover_text(format!("Fix every \"{title}\" finding in one undo step")).clicked() {
                                                    let id = f.check.clone();
                                                    act = Some(Box::new(move |st| {
                                                        fix_all(st, &id);
                                                    }));
                                                }
                                            }
                                        }
                                        let b = ui.small_button(RichText::new("Don't show this check again").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                                        crate::ui_script::probe(&format!("check_off_{i}"), b.rect);
                                        if b.on_hover_text(crate::keys::words("Switch this check off for this project (Checks settings turns it back on; Ctrl+Z too)")).clicked() {
                                            let id = f.check.clone();
                                            act = Some(Box::new(move |st| switch_off(st, &id)));
                                        }
                                    });
                                });
                            });
                            ui.add_space(3.0);
                        }
                    }));
            }
        });
    ui.add_space(4.0);
    if let Some(a) = act {
        a(st);
    }
}

/// A card in the default theme, nothing in the others.
fn surface(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui)) {
    crate::theme::card(ui, f)
}

fn goto_tip(f: &CheckFinding) -> String {
    if !f.targets.nodes.is_empty() {
        let names: Vec<&str> = f.targets.nodes.iter().take(4).map(|t| t.name.as_str()).collect();
        return format!("Select and frame {}", names.join(", "));
    }
    if !f.targets.materials.is_empty() {
        return "Open the material in the Materials tab".into();
    }
    if let Some(t) = f.targets.textures.first() {
        return format!("Open the material that uses {t}");
    }
    if let Some(m) = f.meta.first() {
        return format!("Open {}.meta at {}", m.file, m.field);
    }
    String::new()
}

// ------------------------------------------------------------------------------- settings window

fn matches(c: &CheckInfo, q: &str) -> bool {
    q.is_empty() || format!("{} {} {} {} {} {}", c.id, c.title, c.category.label(), c.explanation, c.source, c.fix_hint).to_ascii_lowercase().contains(q)
}

pub fn window(st: &mut State, ctx: &egui::Context) {
    if !st.checks.window {
        return;
    }
    let mut open = true;
    let mut s = settings(st);
    let before = s.clone();
    let mut label = String::new();
    let reg = core::registry();
    let q = st.checks.search.trim().to_ascii_lowercase();
    let mut reset = false;
    if std::mem::take(&mut st.checks.close_req) {
        open = false;
    }
    egui::Window::new("Checks")
        .open(&mut open)
        .default_size([760.0, 640.0])
        .default_pos([300.0, 90.0])
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.label(RichText::new("Every check Upfit runs on this car. Switch off the ones you don't want, or change how serious they are. Saved with the project; each change is one undo step.").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            ui.add_space(4.0);
            let on = reg.iter().filter(|c| s.enabled(c.id)).count();
            let changed = s.checks.len();
            ui.horizontal_wrapped(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut st.checks.search).hint_text("Search checks (name, id, words in the explanation)…").desired_width(300.0));
                crate::ui_script::probe("checks_search", r.rect);
                for (k, t) in [(0u8, "All"), (1, "Changed"), (2, "Switched off")] {
                    let r = ui.selectable_label(st.checks.show == k, RichText::new(t).size(crate::theme::pt(11.5)));
                    crate::ui_script::probe(&format!("checks_view_{k}"), r.rect);
                    if r.clicked() {
                        st.checks.show = k;
                    }
                }
                ui.label(small(format!("{} checks · {on} on · {changed} changed", reg.len())));
                if st.checks.confirm_reset {
                    ui.label(RichText::new("Reset every check?").size(crate::theme::pt(11.5)).color(ORANGE()));
                    let r = ui.button("Yes, reset");
                    crate::ui_script::probe("checks_reset_yes", r.rect);
                    if r.clicked() {
                        reset = true;
                        st.checks.confirm_reset = false;
                    }
                    if ui.button("No").clicked() {
                        st.checks.confirm_reset = false;
                    }
                } else {
                    let r = ui.add_enabled(changed > 0, egui::Button::new(RichText::new("Reset to defaults").size(crate::theme::pt(11.5))));
                    crate::ui_script::probe("checks_reset", r.rect);
                    let c = ui.button(RichText::new("Close").size(crate::theme::pt(11.5)));
                    crate::ui_script::probe("checks_close", c.rect);
                    if c.clicked() {
                        st.checks.close_req = true;
                    }
                    if r.on_hover_text("Every check back to its own on / off and severity (one undo step)").clicked() {
                        st.checks.confirm_reset = true;
                    }
                }
            });
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                chip(ui, "game files", GREEN());
                ui.label(small("= measured on the game's own cars (or proven in game)"));
                chip(ui, "community advice", ORANGE());
                ui.label(small("= a modding-guide convention the game files do not confirm"));
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                // checks owned by the Mod kits add-on are hidden while it is off
                let kits_on = crate::modkit_ui::on(st);
                let hidden = reg.iter().filter(|c| c.origin == core::Origin::Kits).count();
                if !kits_on && hidden > 0 {
                    ui.label(small(format!("{hidden} check(s) belong to the Mod kits add-on, which is off: they are hidden and do not run.")));
                    ui.add_space(4.0);
                }
                let mut cats: Vec<Category> = reg.iter().filter(|c| kits_on || c.origin != core::Origin::Kits).map(|c| c.category).collect();
                cats.sort();
                cats.dedup();
                let row_w = ui.available_width() - 8.0;
                let mut any = false;
                for cat in cats {
                    let rows: Vec<&CheckInfo> = reg
                        .iter()
                        .filter(|c| c.category == cat && matches(c, &q))
                        .filter(|c| kits_on || c.origin != core::Origin::Kits)
                        .filter(|c| match st.checks.show {
                            1 => s.checks.contains_key(c.id),
                            2 => !s.enabled(c.id),
                            _ => true,
                        })
                        .collect();
                    if rows.is_empty() {
                        continue;
                    }
                    any = true;
                    let n_on = rows.iter().filter(|c| s.enabled(c.id)).count();
                    let key = cat.label().to_string();
                    let opened = !q.is_empty() || st.checks.show != 0 || st.checks.open_cats.contains(&key);
                    let hdr = egui::CollapsingHeader::new(RichText::new(format!("{}   {n_on} of {} on", cat.label(), rows.len())).strong().size(crate::theme::pt(12.5)))
                        .id_salt(("checks_win_cat", cat as u8, !q.is_empty() || st.checks.show != 0))
                        .open(Some(opened))
                        .show(ui, |ui| {
                            for c in rows {
                                row(ui, &mut s, c, row_w, &mut label);
                                ui.add_space(5.0);
                            }
                        });
                    crate::ui_script::probe(&format!("checks_cat_{}", format!("{cat:?}").to_ascii_lowercase()), hdr.header_response.rect);
                    if hdr.header_response.clicked() && q.is_empty() && st.checks.show == 0 {
                        if !st.checks.open_cats.remove(&key) {
                            st.checks.open_cats.insert(key);
                        }
                    }
                }
                if !any {
                    ui.label(small("No check matches."));
                }
                crate::ui_script::scroll_pending(ui);
            });
        });
    if !open {
        st.checks.window = false;
    }
    if reset {
        s.reset();
        label = "Reset every check to its default".into();
    }
    if s != before {
        store(st, &s, if label.is_empty() { "Change check settings" } else { &label });
    }
}

fn row(ui: &mut egui::Ui, s: &mut CheckSettings, c: &CheckInfo, w: f32, label: &mut String) {
    let probe_id = c.id.replace(['.', '/', '*'], "_");
    ui.horizontal(|ui| {
        let mut on = s.enabled(c.id);
        let r = ui.checkbox(&mut on, "");
        crate::ui_script::probe(&format!("check_on_{probe_id}"), r.rect);
        if r.on_hover_text(if on { "On: this check runs (untick to switch it off for this project)" } else { "Off for this project" }).changed() {
            s.set_enabled(c.id, on);
            *label = format!("{} check: {}", if on { "Switch on" } else { "Switch off" }, c.title);
        }
        ui.label(RichText::new(c.title).size(crate::theme::pt(12.5)).strong().color(if on { crate::theme::STRONG() } else { TEXT_FAINT() }));
        ui.label(RichText::new(c.id).monospace().size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let cur = s.checks.get(c.id).and_then(|x| x.severity);
            let txt = match cur {
                Some(v) => sev_label(v).to_string(),
                None => format!("{} (default)", sev_label(c.default_severity)),
            };
            let cb = egui::ComboBox::from_id_salt(("check_sev", c.id)).selected_text(RichText::new(txt).size(crate::theme::pt(11.5)).color(sev_color(cur.unwrap_or(c.default_severity)))).width(128.0).show_ui(ui, |ui| {
                let mut pick: Option<Option<Severity>> = None;
                let r = ui.selectable_label(cur.is_none(), format!("Default ({})", sev_label(c.default_severity)));
                crate::ui_script::probe(&format!("check_sev_{probe_id}_default"), r.rect);
                if r.clicked() {
                    pick = Some(None);
                }
                for v in [Severity::Severe, Severity::Warning, Severity::Info] {
                    let r = ui.selectable_label(cur == Some(v), RichText::new(sev_label(v)).color(sev_color(v)));
                    crate::ui_script::probe(&format!("check_sev_{probe_id}_{}", sev_label(v).to_ascii_lowercase()), r.rect);
                    if r.clicked() {
                        pick = Some(Some(v));
                    }
                }
                if let Some(p) = pick {
                    s.set_severity(c.id, p);
                    *label = format!("Severity of {}: {}", c.title, p.map(sev_label).unwrap_or("default"));
                }
            });
            crate::ui_script::probe(&format!("check_sev_{probe_id}"), cb.response.rect);
            cb.response.on_hover_text("How serious a finding of this check is shown (Error blocks nothing by itself; it is a strong warning)");
            if c.one_click_fix {
                chip(ui, "one-click fix", ACCENT());
            }
            match c.verified {
                Verified::Verified => chip(ui, "game files", GREEN()).on_hover_text(c.evidence),
                Verified::Unverified => chip(ui, "community advice", ORANGE()).on_hover_text(c.evidence),
            };
        });
    });
    ui.indent(("ci", c.id), |ui| {
        ui.set_max_width(w - 30.0);
        ui.add(egui::Label::new(RichText::new(c.explanation).size(crate::theme::pt(11.5)).color(TEXT())).wrap());
        ui.add(egui::Label::new(RichText::new(format!("Where the rule comes from: {}", c.source)).size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
        ui.horizontal_wrapped(|ui| learn_links(ui, c.id, &format!("rule_learn_{}", c.id)));
    });
}

/// "Learn more": the pages the rule comes from, opened in the user's browser on a click.
fn learn_links(ui: &mut egui::Ui, check: &str, p: &str) {
    let Some(c) = core::info(check) else { return };
    for (k, l) in c.learn.iter().enumerate() {
        let r = ui.add(egui::Link::new(RichText::new(format!("Learn more: {}", l.title)).size(crate::theme::pt(10.5))));
        crate::ui_script::probe_in(ui, &if k == 0 { p.to_string() } else { format!("{p}_{k}") }, r.rect);
        if r.on_hover_text(format!("Opens in your browser: {}", l.url)).clicked() {
            crate::shell::web(ui.ctx(), l.url);
        }
    }
}

// ------------------------------------------------------------------------------- automation

/// `checkdump` line: undo, settings, findings (check / severity / fixable), scene hash.
pub fn dump(st: &mut State) -> String {
    ensure(st);
    let c = counts(&st.checks.cache);
    let list: Vec<String> = st.checks.cache.iter().take(30).map(|(f, fx)| format!("{}={}{}", f.finding.id, if f.severity() == Severity::Info { "Info" } else { sev_label(f.severity()) }, if fx.is_some() { "+fix" } else { "" })).collect();
    let s = settings(st);
    format!(
        "checkdump: undo {} ({}) | settings {} | findings {} ({} E, {} W, {} I) [{}] | window {} search {:?}",
        st.history.undo_depth(),
        st.history.undo_label().unwrap_or_default(),
        if s.checks.is_empty() { "defaults".into() } else { s.to_json() },
        st.checks.cache.len(),
        c[0],
        c[1],
        c[2],
        list.join(", "),
        st.checks.window,
        st.checks.search
    )
}

pub fn tools_menu(st: &mut State, ui: &mut egui::Ui) {
    let r = crate::menu::btn(ui, "panel.preflight", "Checks settings…");
    crate::ui_script::probe_in(ui, "menu_checks_settings", r.rect);
    if r.on_hover_text("Switch preflight checks on / off and change their severity (saved with the project)").clicked() {
        st.checks.window = true;
        ui.close();
    }
}

/// (finding, hint) in the words of this window: the text of the core also names a switch of the command line.
fn in_app<'a>(check: &str, message: &'a str, hint: &'a str) -> (&'a str, &'a str) {
    if check == "pkg.no_author" {
        ("The package names no author.", "Fill in Author in the Export tab.")
    } else {
        (message, hint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registry_entry_has_text_for_the_window() {
        for c in core::registry() {
            assert!(!c.title.is_empty() && !c.explanation.is_empty(), "{}", c.id);
            assert!(!c.category.label().is_empty());
        }
    }

    #[test]
    fn switching_a_check_off_is_one_prop_edit_and_reset_removes_it() {
        let mut scene = upfit_scene::Scene::default();
        let id = core::registry().iter().find(|c| c.default_enabled).map(|c| c.id).unwrap();
        let mut s = CheckSettings::from_scene(&scene);
        s.set_enabled(id, false);
        let e = s.edit(&scene).expect("an edit");
        e.apply(&mut scene).unwrap();
        assert!(!CheckSettings::from_scene(&scene).enabled(id));
        let mut back = CheckSettings::from_scene(&scene);
        back.reset();
        back.edit(&scene).unwrap().apply(&mut scene).unwrap();
        assert!(CheckSettings::from_scene(&scene).enabled(id));
        assert!(scene.prop(core::PROP_SETTINGS).is_none());
    }
}
