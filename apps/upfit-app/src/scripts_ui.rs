//! May an installed add-on put scripts into what is exported?
//!
//! The core leaves the scripts of an add-on out of a package until the user allows them
//! (`export.scripts`). Before a build, a batch or an install would do that, this
//! window says so: which add-on, which files, what a script can do, and three answers. Nothing is
//! written until every add-on has one, and nothing is stored when the answer is Cancel. It follows
//! the consent for add-ons that change the model (`addon_tools::consent_window`) and is
//! kept in the same file. Built-in add-ons never get here: the core allows them.

use std::collections::{BTreeSet, VecDeque};

use eframe::egui::{self, Color32, RichText, Stroke, Vec2};
use upfit_export::contrib::{ScriptKind, ScriptUse};
use upfit_export::package::PackageLayout;

use crate::app::State;
use crate::theme::{ACCENT, BG_INPUT, BORDER, ORANGE, TEXT, TEXT_DIM};
use crate::ui_script::probe_in;

/// What goes on once every add-on has an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    Build { plain_car: bool },
    Batch,
    /// Put the package that is already built into the game.
    #[cfg(windows)]
    Install,
}

/// One add-on and what it cannot ship yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub files: Vec<ScriptUse>,
    /// False: its addon.toml does not ask for the permission, so there is nothing to allow.
    pub can_allow: bool,
}

/// The open question.
pub struct Ask {
    then: Then,
    todo: VecDeque<Item>,
    total: usize,
    allow: BTreeSet<String>,
    left: Vec<Item>,
}

#[derive(Default)]
pub struct ScriptsUi {
    pub ask: Option<Ask>,
    /// Questions shown so far (scripts: one per add-on, not one per car).
    pub shown: u32,
    /// Line for the export / batch report: what the last answers left out.
    pub note: Option<String>,
    last: String,
}

/// Group by add-on, in the order they come.
pub fn group(uses: Vec<ScriptUse>, can_allow: impl Fn(&str) -> bool) -> VecDeque<Item> {
    let mut out: VecDeque<Item> = VecDeque::new();
    for u in uses {
        match out.iter_mut().find(|i| i.id == u.addon) {
            Some(i) => i.files.push(u),
            None => out.push_back(Item { can_allow: can_allow(&u.addon), id: u.addon.clone(), files: vec![u] }),
        }
    }
    out
}

/// `Name: a.lua, b.sql` of each add-on.
pub fn list(items: &[Item], name: impl Fn(&str) -> String) -> String {
    items.iter().map(|i| format!("{} ({})", name(&i.id), i.files.iter().map(|f| f.what.as_str()).collect::<Vec<_>>().join(", "))).collect::<Vec<_>>().join("; ")
}

pub fn addon_name(st: &State, id: &str) -> String {
    st.addons.mgr.as_ref().and_then(|m| m.get(id)).map(|a| a.manifest.name.clone()).unwrap_or_else(|| id.to_string())
}

/// Open the question. False = nothing to ask, go on.
pub fn ask(st: &mut State, then: Then, left_out: Vec<ScriptUse>) -> bool {
    st.scripts.note = None;
    if left_out.is_empty() {
        return false;
    }
    crate::addons_ui::ensure_manager(st);
    let todo = group(left_out, |id| st.addons.mgr.as_ref().is_some_and(|m| m.needs_script_consent(id)));
    st.scripts.shown += 1;
    st.scripts.ask = Some(Ask { then, total: todo.len(), todo, allow: Default::default(), left: vec![] });
    true
}

enum Answer {
    Allow,
    Leave,
    Cancel,
}

pub fn window(st: &mut State, ctx: &egui::Context) {
    let Some((item, then, nr, total)) = st.scripts.ask.as_ref().and_then(|a| a.todo.front().map(|i| (i.clone(), a.then, a.total - a.todo.len() + 1, a.total))) else { return };
    let info = st.addons.mgr.as_ref().and_then(|m| m.get(&item.id)).cloned();
    let name = addon_name(st, &item.id);
    let mut answer = None;
    egui::Modal::new(egui::Id::unique("addon_scripts")).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
        ui.set_width(540.0);
        let text = |ui: &mut egui::Ui, t: String, size: f32, c: Color32| ui.add(egui::Label::new(RichText::new(t).size(size).color(c)).wrap());
        let title = if item.can_allow { format!("May \"{name}\" put scripts into this export?") } else { format!("Scripts of \"{name}\" stay out of this export") };
        ui.add(egui::Label::new(RichText::new(title).size(crate::theme::pt(15.0)).strong().color(crate::theme::STRONG())).wrap());
        ui.add_space(4.0);
        let who = info.as_ref().map_or_else(String::new, |a| format!("Version {} by {}. ", a.manifest.version, if a.manifest.authors.is_empty() { "an unknown author".to_string() } else { a.manifest.authors.join(", ") }));
        let more = if total > 1 { format!(" Add-on {nr} of {total}.") } else { String::new() };
        text(ui, format!("{who}You installed this add-on; it is not part of Upfit.{more}"), 11.5, TEXT_DIM());
        ui.add_space(6.0);
        text(ui, "A script is a program, and Upfit cannot check what it does.".into(), 12.5, TEXT());
        if item.files.iter().any(|f| f.layout == PackageLayout::Lml) {
            text(ui, "In single player it runs inside the game, with the same rights as any program on your PC: it can read and change your files.".into(), 12.5, TEXT());
        }
        if item.files.iter().any(|f| f.layout == PackageLayout::Fivem) {
            text(ui, "On a FiveM server it runs on the server or on the PC of every player who joins. It can change the game for them and reach the server's data.".into(), 12.5, TEXT());
        }
        text(ui, if item.can_allow { "Allow it only if you trust the author." } else { "Its addon.toml does not ask for the permission to ship scripts, so you cannot allow it here. Only its author can change that." }.into(), 12.5, ORANGE());
        ui.add_space(6.0);
        text(ui, format!("Left out without your permission ({}):", item.files.len()), 11.5, TEXT_DIM());
        egui::Frame::new().fill(BG_INPUT()).stroke(Stroke::new(1.0, BORDER())).corner_radius(crate::theme::rad(4)).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().id_salt("scripts_files").max_height(150.0).auto_shrink([false, true]).show(ui, |ui| {
                for (k, f) in item.files.iter().enumerate() {
                    let r = ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&f.what).monospace().size(crate::theme::pt(11.5)).color(TEXT()));
                        ui.label(RichText::new(about(f, &item.files)).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                    });
                    probe_in(ui, &format!("scripts_file_{k}"), r.response.rect);
                }
            });
        });
        ui.add_space(4.0);
        let not_yet = match then {
            #[cfg(windows)]
            Then::Install => "Nothing has been copied into the game yet.",
            _ => "Nothing has been written yet.",
        };
        let kept = if item.can_allow { " Allow is remembered; you can take it back in the Add-ons window." } else { "" };
        text(ui, format!("{not_yet}{kept}"), 11.5, TEXT_DIM());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let size = Vec2::new(150.0, 26.0);
            if item.can_allow {
                let b = ui.add(egui::Button::new(RichText::new("Allow for this add-on").color(crate::theme::MAIN_TEXT())).fill(ACCENT()).min_size(size));
                probe_in(ui, "scripts_allow", b.rect);
                if b.clicked() {
                    answer = Some(Answer::Allow);
                }
            }
            let b = ui.add(egui::Button::new(if item.can_allow { "Leave them out this time" } else { "Go on without them" }).min_size(size));
            probe_in(ui, "scripts_leave", b.rect);
            if b.clicked() {
                answer = Some(Answer::Leave);
            }
            let b = ui.add(egui::Button::new("Cancel").min_size(Vec2::new(90.0, 26.0)));
            probe_in(ui, "scripts_cancel", b.rect);
            if b.clicked() {
                answer = Some(Answer::Cancel);
            }
        });
    });
    if answer.is_none() && ctx.input_mut(|i| crate::keys::take(i, "cancel")) {
        answer = Some(Answer::Cancel);
    }
    if let Some(a) = answer {
        take(st, ctx, a);
    }
}

/// Where a file goes and whether it runs.
fn about(f: &ScriptUse, all: &[ScriptUse]) -> &'static str {
    // left out with its manifest line, the core counts such a file as not loaded
    let loaded = f.kind == ScriptKind::NotLoaded && all.iter().any(|l| l.kind == ScriptKind::ManifestLine && l.what.contains(&f.what));
    match (f.kind, f.layout) {
        _ if loaded => "FiveM, runs as code",
        (ScriptKind::ManifestLine, _) => "FiveM, a line that loads code",
        (ScriptKind::NotLoaded, _) => "FiveM, code for you or another resource to run",
        (_, PackageLayout::Lml) => "single player",
        (_, PackageLayout::Fivem) => "FiveM",
    }
}

fn take(st: &mut State, ctx: &egui::Context, a: Answer) {
    let Some(q) = st.scripts.ask.as_mut() else { return };
    if matches!(a, Answer::Cancel) {
        let then = q.then;
        st.scripts.ask = None;
        st.scripts.last = format!("cancelled {then:?}");
        finish_cancelled(st, then);
        return;
    }
    let Some(item) = q.todo.pop_front() else { return };
    if matches!(a, Answer::Allow) {
        q.allow.insert(item.id);
    } else {
        q.left.push(item);
    }
    if !q.todo.is_empty() {
        st.scripts.shown += 1;
        return;
    }
    // every add-on has an answer: now it counts
    let q = st.scripts.ask.take().expect("checked above");
    for id in &q.allow {
        if let Err(e) = set_allowed(st, id, true) {
            // not remembered = not allowed: stop rather than ship without the answer
            st.scripts.last = format!("not saved {id}: {e}");
            st.status = format!("Your answer for {} could not be saved ({e}). Nothing was written.", addon_name(st, id));
            finish_cancelled(st, q.then);
            return;
        }
    }
    let allowed: Vec<String> = q.allow.iter().map(|id| addon_name(st, id)).collect();
    st.scripts.note = (!q.left.is_empty()).then(|| format!("Scripts left out: {}", list(&q.left, |id| addon_name(st, id))));
    st.scripts.last = format!("{:?} allow {:?} leave {:?}", q.then, q.allow, q.left.iter().map(|i| i.id.as_str()).collect::<Vec<_>>());
    let mut lines = vec![];
    if !allowed.is_empty() {
        lines.push(format!("scripts allowed for {}", allowed.join(", ")));
    }
    lines.extend(st.scripts.note.clone().map(|n| format!("{n} (your choice, this time)")));
    match q.then {
        Then::Build { plain_car } => {
            lines.into_iter().for_each(|l| crate::export_panel::log(st, l));
            crate::export_panel::build_answered(st, false, plain_car);
        }
        #[cfg(windows)]
        Then::Install => {
            lines.into_iter().for_each(|l| crate::export_panel::log(st, l));
            crate::export_panel::install_answered(st, !q.allow.is_empty());
        }
        Then::Batch => {
            st.batch.log.extend(lines);
            crate::batch_dialog::start_answered(st, ctx);
        }
    }
}

fn finish_cancelled(st: &mut State, then: Then) {
    let l = "cancelled at the question about scripts: nothing was written";
    match then {
        Then::Batch => st.batch.log.push(l.into()),
        _ => crate::export_panel::log(st, l),
    }
}

/// Store the answer where `upfit-cli addon allow-scripts` stores it.
pub fn set_allowed(st: &mut State, id: &str, yes: bool) -> Result<(), String> {
    if !crate::addons_ui::ensure_manager(st) {
        return Err(st.addons.mgr_err.clone().unwrap_or_default());
    }
    let m = st.addons.mgr.as_mut().expect("just opened");
    m.set_script_consent(id, yes).map_err(|e| e.to_string())
}

/// `scriptsdump`: the open question, the last answer, who may ship scripts.
pub fn dump(st: &State) -> String {
    let ask = st.scripts.ask.as_ref().and_then(|a| a.todo.front().map(|i| format!("{} {} of {} for {:?} allow-button {} files [{}]", i.id, a.total - a.todo.len() + 1, a.total, a.then, i.can_allow, i.files.iter().map(|f| f.what.as_str()).collect::<Vec<_>>().join(", ")))).unwrap_or_else(|| "-".into());
    let m = st.addons.mgr.as_ref();
    let ids = |f: &dyn Fn(&upfit_addons::AddonManager, &str) -> bool| m.map(|m| m.list().iter().filter(|a| a.source == upfit_addons::Source::User && f(m, a.id())).map(|a| a.id().to_string()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let r = st.export.report.as_ref();
    let uses = |v: Option<&Vec<ScriptUse>>| v.map(|v| v.iter().map(|u| u.what.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_else(|| "-".into());
    format!(
        "scriptsdump: ask {ask} | shown {} | last {} | allowed [{}] not allowed [{}] | built {} shipped [{}] left out [{}] | note {:?} | batch note {:?} | log {:?}",
        st.scripts.shown,
        st.scripts.last,
        ids(&|m, id| m.may_ship_scripts(id)),
        ids(&|m, id| m.needs_script_consent(id)),
        r.is_some(),
        uses(r.map(|r| &r.scripts)),
        uses(r.map(|r| &r.left_out)),
        st.scripts.note,
        st.batch.scripts_note,
        st.export.log.lock().unwrap().iter().rev().take(6).rev().collect::<Vec<_>>()
    )
}

pub fn until(st: &State, cond: &str) -> Option<bool> {
    match cond {
        "scripts-asked" => Some(st.scripts.ask.is_some()),
        "export-built" => Some(st.export.report.is_some() || st.export.error.is_some()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(addon: &str, what: &str) -> ScriptUse {
        ScriptUse { addon: addon.into(), layout: PackageLayout::Fivem, kind: ScriptKind::File, what: what.into() }
    }

    #[test]
    fn one_question_per_add_on() {
        let g = group(vec![u("a", "1.lua"), u("b", "2.lua"), u("a", "3.sql")], |id| id == "a");
        assert_eq!(g.iter().map(|i| (i.id.as_str(), i.files.len(), i.can_allow)).collect::<Vec<_>>(), [("a", 2, true), ("b", 1, false)]);
        assert_eq!(list(&g.into_iter().collect::<Vec<_>>(), str::to_uppercase), "A (1.lua, 3.sql); B (2.lua)");
    }

    #[test]
    fn nothing_left_out_asks_nothing() {
        assert!(group(vec![], |_| true).is_empty());
    }
}
