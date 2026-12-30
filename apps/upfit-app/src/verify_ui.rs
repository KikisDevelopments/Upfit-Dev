//! The window "Upfit Check" (once "Verify files") on the engine (`upfit_verify`): pick files, packs
//! or folders of packs that Upfit did not make, see what is wrong with them, repair what can be
//! repaired and take a repair back.
//!
//! Everything that opens a file runs on a worker thread: checking, planning a repair, writing it,
//! undoing it, and reading the lines around a finding. The window only draws results. Nothing is
//! written before the changed lines were shown and "Write" was pressed.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use upfit_meta::SirenLimit;
use upfit_verify::{self as v, text::Excerpt, Control, Finding, FixOptions, FixPlan, FixResult, KeySource, Options, Platform, Saved, Severity, Stage, UndoResult};

use crate::app::State;
use crate::theme::{ACCENT, BG_INPUT, BG_RAISED, BORDER, ORANGE, STRONG, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::ui_script::probe;

/// Lines shown before and after the line of a finding.
const AROUND: u32 = 4;
/// Changed lines listed in the preview (the rest is counted).
const MAX_DIFF: usize = 5000;

/// Files that are checked together: links and clashes are looked for inside one group.
#[derive(Clone, Debug, PartialEq)]
struct Group {
    /// Shown in front of the file names when there is more than one.
    label: String,
    paths: Vec<PathBuf>,
    platform: Option<Platform>,
    adjuster: Option<SirenLimit>,
}

struct Row {
    group: usize,
    finding: Finding,
    /// Lower-case text the filter looks in.
    hay: String,
}

/// Result of a run over every group.
struct Found {
    rows: Vec<Row>,
    /// errors, warnings, infos
    counts: [usize; 3],
    checked: usize,
    packs: usize,
    /// (how many, why, one example)
    not_read: Vec<(usize, String, String)>,
    notes: Vec<String>,
    ms: u64,
    /// the same as text, for "Save report"
    text: String,
    disk: HashMap<(usize, String), PathBuf>,
}

/// One line of the list: a file with its findings below it.
#[derive(Clone, Debug, PartialEq)]
enum Line {
    File { group: usize, file: String, counts: [usize; 3] },
    Finding(usize),
}

/// A repair that waits for "Write".
struct Preview {
    title: String,
    plans: Vec<FixPlan>,
    lines: Vec<(char, String)>,
    more: usize,
    in_game: bool,
}

struct Repair {
    files: usize,
    saved: Vec<Saved>,
    undone: bool,
}

enum Msg {
    Found(Result<Option<Found>, String>),
    Plan(Result<Option<Preview>, String>),
    Applied(FixResult, Option<String>),
    Undone(usize, UndoResult),
    /// The key for encrypted archives, from the user's own game.
    Key(Result<KeySource, String>),
}

struct Job {
    rx: Receiver<Msg>,
    ctl: Arc<Control>,
    what: &'static str,
    /// Writing is never stopped half way.
    can_cancel: bool,
}

type Lines = Result<Excerpt, String>;

#[derive(Default)]
pub struct VerifyUi {
    pub open: bool,
    paths: Vec<PathBuf>,
    typed: String,
    platform: Option<Platform>,
    /// Whether players have the SirenSetting Limit Adjuster. `None` = not sure.
    adjuster: Option<SirenLimit>,
    /// The files are the package Upfit just built: repairs belong in the project, not in them.
    export: bool,
    /// The chosen folder is the installed game; its result always says something about
    /// the number of add-on cars.
    game: bool,
    groups: Vec<Group>,
    job: Option<Job>,
    found: Option<Found>,
    error: Option<String>,
    said: Option<String>,
    hide: [bool; 3],
    filter: String,
    /// `lines` was made for this filter, these switches and this run.
    lines_for: Option<(String, [bool; 3], u32)>,
    lines: Vec<Line>,
    runs: u32,
    sel: Option<usize>,
    excerpt: Option<(usize, Lines)>,
    excerpt_rx: Option<(usize, Receiver<Lines>)>,
    preview: Option<Preview>,
    repairs: Vec<Repair>,
    /// drawn as the page of Upfit Check, not as a window over the editor
    page: bool,
}

#[allow(non_snake_case)]
fn RED() -> Color32 {
    crate::theme::error_or(Color32::from_rgb(0xE5, 0x48, 0x4D))
}
#[allow(non_snake_case)]
fn GREEN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x8A))
}

fn level(s: Severity) -> usize {
    match s {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
    }
}

fn color(k: usize) -> Color32 {
    [RED(), ORANGE(), crate::theme::fit(Color32::from_rgb(0x8F, 0xA6, 0xC8))][k]
}

const ICON: [&str; 3] = ["status.error", "status.warning", "status.info"];
const NAMES: [(&str, &str); 3] = [("error", "errors"), ("warning", "warnings"), ("note", "notes")];

fn count(n: usize, k: usize) -> String {
    format!("{n} {}", if n == 1 { NAMES[k].0 } else { NAMES[k].1 })
}

fn files(n: usize) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

fn wrapped(ui: &mut egui::Ui, t: RichText) -> egui::Response {
    ui.add(egui::Label::new(t).wrap())
}

// ------------------------------------------------------------------------------- the work

fn start(st: &mut State, what: &'static str, can_cancel: bool, work: impl FnOnce(&Control) -> Msg + Send + 'static) {
    let ctl = Arc::new(Control::default());
    // test hook of the scripts: time to press Cancel
    if let Some(ms) = std::env::var("UPFIT_VERIFY_SLOW").ok().and_then(|s| s.parse().ok()) {
        ctl.slow(ms);
    }
    let (tx, rx) = mpsc::channel();
    let c2 = ctl.clone();
    let repaint = st.modify_ctx();
    let r = std::thread::Builder::new().name("upfit-verify".into()).spawn(move || {
        let _ = tx.send(work(&c2));
        if let Some(c) = repaint {
            c.request_repaint();
        }
    });
    match r {
        Ok(_) => st.verify.job = Some(Job { rx, ctl, what, can_cancel }),
        Err(e) => st.verify.error = Some(format!("The check could not start: {e}")),
    }
}

fn options(g: &Group, key: Option<&KeySource>) -> Options {
    Options { platform: g.platform, siren_limit: g.adjuster, key: key.cloned(), ..Default::default() }
}

/// The engine writes for the command line; here a button does the repair and a choice answers the question.
fn in_app(t: &str) -> String {
    t.replace("(--fix can do this)", "(Upfit can repair this)").replace("(command line: --siren-limit 20 without it, 32 with it)", "(choice \"Players have the limit adjuster\")")
}

fn check_groups(groups: &[Group], key: Option<&KeySource>, ctl: &Control) -> Result<Option<Found>, String> {
    let mut f = Found { rows: vec![], counts: [0; 3], checked: 0, packs: 0, not_read: vec![], notes: vec![], ms: 0, text: String::new(), disk: HashMap::new() };
    for (g, group) in groups.iter().enumerate() {
        let Some((scan, r)) = v::verify_with(&group.paths, &options(group, key), ctl).map_err(|e| e.to_string())? else { return Ok(None) };
        let named: BTreeSet<&str> = r.findings.iter().map(|x| x.file.as_str()).collect();
        for e in scan.entries.iter().filter(|e| named.contains(e.path.as_str())) {
            if let v::Body::Disk(p) = &e.body {
                f.disk.insert((g, e.path.clone()), p.clone());
            }
        }
        if groups.len() > 1 {
            f.text += &format!("== {} ==\n\n", group.label);
        }
        f.text += &in_app(&v::text_report(&r, Severity::Info));
        f.text.push('\n');
        f.counts = [f.counts[0] + r.counts.errors, f.counts[1] + r.counts.warnings, f.counts[2] + r.counts.infos];
        f.checked += r.checked.len();
        f.packs += r.packs.len();
        f.ms += r.elapsed_ms;
        f.not_read.extend(r.not_read.iter().map(|n| (n.count, n.reason.to_string(), n.examples.first().cloned().unwrap_or_default())));
        f.notes.extend(r.notes.iter().map(|n| in_app(n)));
        f.rows.extend(r.findings.into_iter().map(|x| {
            let hay = format!("{} {} {} {} {} {} {}", x.file, x.pack, x.subject.as_deref().unwrap_or(""), x.message, x.effect, x.hint, x.check).to_lowercase();
            Row { group: g, finding: x, hay }
        }));
    }
    // the same reason and note from two groups is one line
    let mut merged: Vec<(usize, String, String)> = vec![];
    for (n, why, eg) in f.not_read.drain(..) {
        match merged.iter_mut().find(|m| m.1 == why) {
            Some(m) => m.0 += n,
            None => merged.push((n, why, eg)),
        }
    }
    f.not_read = merged;
    f.notes.sort();
    f.notes.dedup();
    Ok(Some(f))
}

/// Plan the repair of one finding (`one`) or of every finding that has one.
fn plan_groups(groups: &[Group], one: Option<(usize, Finding)>, title: String, key: Option<&KeySource>, ctl: &Control) -> Result<Option<Preview>, String> {
    let mut plans = vec![];
    for (g, group) in groups.iter().enumerate() {
        if one.as_ref().is_some_and(|o| o.0 != g) {
            continue;
        }
        let Some(scan) = v::Scan::from_paths_and_key(&group.paths, key, ctl).map_err(|e| e.to_string())? else { return Ok(None) };
        let Some((_, plan)) = v::plan_fixes_with(&scan, &options(group, key), |f| one.as_ref().is_none_or(|o| f.same(&o.1)), ctl) else { return Ok(None) };
        plans.push(plan);
    }
    if plans.iter().all(|p| p.files.is_empty() && p.refused.is_empty()) {
        return Err("The files changed since the check, so there is nothing to repair here any more. Press Check again.".into());
    }
    let mut lines = vec![];
    let mut more = 0;
    for f in plans.iter().flat_map(|p| &p.files) {
        for (k, l) in std::iter::once(('#', f.file.clone())).chain(f.diff.iter().map(|l| (l.chars().next().unwrap_or(' '), l.clone()))) {
            if lines.len() < MAX_DIFF {
                // a changed line can be megabytes long
                let cut = l.chars().take(400).map(|c| if c == '\t' { ' ' } else { c }).collect::<String>();
                lines.push((k, if cut.len() < l.len() { format!("{cut}…") } else { cut }));
            } else {
                more += 1;
            }
        }
    }
    let in_game = upfit_export::game::INSTALLED_GAME && plans.iter().flat_map(|p| &p.files).filter_map(|f| f.disk.as_deref()).any(in_game_folder);
    Ok(Some(Preview { title, plans, lines, more, in_game }))
}

/// Inside the installed game (repairs are allowed there too, the window says so).
fn in_game_folder(p: &Path) -> bool {
    let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    p.ancestors().skip(1).any(|d| d.join("GTA5.exe").is_file())
}

fn apply_plans(plans: &[FixPlan]) -> Msg {
    let mut r = FixResult::default();
    for p in plans {
        if let Err(e) = v::apply_fixes(p, &FixOptions::default(), &mut r) {
            // what was written so far is in `r` and can be undone
            return Msg::Applied(r, Some(e.to_string()));
        }
    }
    Msg::Applied(r, None)
}

fn check(st: &mut State) {
    let w = &mut st.verify;
    if w.job.is_some() || w.groups.is_empty() {
        return;
    }
    w.error = None;
    w.preview = None;
    let groups = w.groups.clone();
    let key = crate::pack_ui::key(st);
    start(st, "Checking", true, move |ctl| Msg::Found(check_groups(&groups, key.as_ref(), ctl)));
}

/// Check the files the user chose.
fn check_chosen(st: &mut State) {
    let w = &mut st.verify;
    w.export = false;
    w.game = false;
    w.said = None;
    w.groups = if w.paths.is_empty() { vec![] } else { vec![Group { label: String::new(), paths: w.paths.clone(), platform: w.platform, adjuster: w.adjuster }] };
    if w.groups.is_empty() {
        w.found = None;
        w.sel = None;
        w.preview = None;
    }
    check(st);
}

pub fn add_paths(st: &mut State, add: Vec<PathBuf>) {
    if add.is_empty() {
        return;
    }
    if st.verify.job.is_some() {
        st.status = "Upfit Check: wait for the running check, or cancel it, before adding files".into();
        st.verify.said = Some("Wait for the running check, or cancel it, before adding files.".into());
        return;
    }
    let mut new = false;
    for p in add {
        if !st.verify.paths.contains(&p) {
            st.verify.paths.push(p);
            new = true;
        }
    }
    if new || st.verify.export {
        check_chosen(st);
    }
}

/// The GTA V folder: the one of the Export tab, else the one found on this PC.
fn game_folder(set: &Path, find: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    if set.join("GTA5.exe").is_file() { Some(set.to_path_buf()) } else { find() }
}

/// "Check my GTA V folder": the installed game instead of the files chosen before.
fn check_game(st: &mut State) {
    let Some(d) = game_folder(&crate::export_panel::gta_dir(st), upfit_export::game::detect_gta_dir) else {
        st.verify.error = Some("Upfit did not find GTA V on this PC. Press \"Choose folder…\" and pick the folder with GTA5.exe.".into());
        return;
    };
    st.verify.paths = vec![d];
    check_chosen(st);
    st.verify.game = true;
}

/// The check id of "too many add-on cars" (`upfit_verify`).
const ADDON_CARS: &str = "game.addon_cars";

/// The line above the findings after [`check_game`]: silence would read as "all is well".
fn game_note(f: &Found) -> String {
    let seen = "Upfit counts the cars in lml and the packs in dlcpacks. It does not count the cars inside a pack.";
    if f.rows.iter().any(|r| r.finding.check == ADDON_CARS) {
        format!("See the finding about add-on cars in the list. {seen}")
    } else if let Some(n) = f.notes.iter().find(|n| n.contains("add-on") && n.contains("gameconfig.xml")) {
        format!("Add-on cars: {n}")
    } else {
        format!("Add-on cars: Upfit saw no more than the plain game has room for. {seen}")
    }
}

pub fn open(st: &mut State) {
    st.verify.open = true;
}

/// "Check this car's package": the two layouts Upfit wrote last.
pub fn open_export(st: &mut State) {
    let Some(r) = &st.export.report else {
        st.status = "Check this car's package: build the package first (Export tab)".into();
        return;
    };
    let groups: Vec<Group> = [("Single player package", &r.lml_dir, Platform::Sp), ("FiveM resource", &r.fivem_dir, Platform::Fivem)]
        .into_iter()
        .filter(|x| x.1.is_dir())
        .map(|(label, dir, p)| Group { label: label.into(), paths: vec![dir.clone()], platform: Some(p), adjuster: st.verify.adjuster })
        .collect();
    let w = &mut st.verify;
    w.open = true;
    if w.job.is_some() {
        return;
    }
    w.export = true;
    w.game = false;
    w.said = None;
    w.groups = groups;
    check(st);
}

fn poll(st: &mut State) {
    let w = &mut st.verify;
    if let Some((i, rx)) = &w.excerpt_rx {
        match rx.try_recv() {
            Ok(r) => {
                w.excerpt = Some((*i, r));
                w.excerpt_rx = None;
            }
            Err(mpsc::TryRecvError::Disconnected) => w.excerpt_rx = None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
    let Some(j) = &w.job else { return };
    let msg = match j.rx.try_recv() {
        Ok(m) => m,
        Err(mpsc::TryRecvError::Empty) => return,
        Err(mpsc::TryRecvError::Disconnected) => {
            w.job = None;
            w.error = Some("The check stopped unexpectedly. Nothing was written. Please report the files that caused it.".into());
            return;
        }
    };
    w.job = None;
    match msg {
        Msg::Found(Ok(Some(f))) => {
            if w.game {
                w.said = Some(game_note(&f));
            }
            w.found = Some(f);
            w.runs += 1;
            w.sel = None;
            w.excerpt = None;
            w.excerpt_rx = None;
        }
        Msg::Plan(Ok(Some(p))) => w.preview = Some(p),
        Msg::Found(Ok(None)) | Msg::Plan(Ok(None)) => w.said = Some("Cancelled. Nothing was changed.".into()),
        Msg::Found(Err(e)) => {
            w.found = None;
            w.error = Some(format!("The files could not be checked: {e}"));
        }
        Msg::Plan(Err(e)) => w.error = Some(e),
        Msg::Applied(r, e) => {
            w.preview = None;
            let n = r.written.len();
            if !r.saved.is_empty() {
                w.repairs.push(Repair { files: n, saved: r.saved, undone: false });
            }
            w.said = None;
            check(st);
            // after `check`, which clears the last error
            if let Some(e) = e {
                st.verify.error = Some(format!("The repair stopped after {}: {e}", files(n)));
            }
        }
        Msg::Key(Ok(k)) => {
            crate::pack_ui::set_key(st, k);
            check(st);
        }
        Msg::Key(Err(e)) => w.error = Some(e),
        Msg::Undone(i, r) => {
            if let Some(x) = w.repairs.get_mut(i) {
                x.saved.retain(|s| !r.is_restored(s));
                x.undone = x.saved.is_empty();
            }
            w.said = Some(format!("{} put back as before the repair.", files(r.restored.len())));
            check(st);
            if !r.refused.is_empty() {
                st.verify.error = Some(format!("Left alone: {}", r.refused.join(" ")));
            }
        }
    }
}

fn select(st: &mut State, i: usize) {
    let w = &mut st.verify;
    w.sel = Some(i);
    let Some(r) = w.found.as_ref().and_then(|f| f.rows.get(i)) else { return };
    if w.excerpt.as_ref().is_some_and(|e| e.0 == i) {
        return;
    }
    w.excerpt = None;
    let Some(path) = w.found.as_ref().and_then(|f| f.disk.get(&(r.group, r.finding.file.clone()))).cloned() else {
        w.excerpt_rx = None;
        return;
    };
    let (line, col) = (r.finding.line, r.finding.column);
    let (tx, rx) = mpsc::channel();
    w.excerpt_rx = Some((i, rx));
    let ctx = st.modify_ctx();
    // no thread, no lines: the finding itself is still shown
    let _ = std::thread::Builder::new().name("upfit-verify-lines".into()).spawn(move || {
        let _ = tx.send(v::text::excerpt(&path, line, col, AROUND).map_err(|e| e.to_string()));
        if let Some(c) = ctx {
            c.request_repaint();
        }
    });
}

// ------------------------------------------------------------------------------- the list

fn build_lines(f: &Found, filter: &str, hide: [bool; 3]) -> Vec<Line> {
    let words: Vec<String> = filter.to_lowercase().split_whitespace().map(str::to_string).collect();
    let mut out: Vec<Line> = vec![];
    let mut head = 0;
    let mut order: Vec<usize> = (0..f.rows.len()).filter(|&i| !hide[level(f.rows[i].finding.severity)] && words.iter().all(|w| f.rows[i].hay.contains(w))).collect();
    // file by file; in a file the serious ones first
    order.sort_by(|&a, &b| {
        let k = |i: usize| (f.rows[i].group, &f.rows[i].finding.file, level(f.rows[i].finding.severity), f.rows[i].finding.line);
        k(a).cmp(&k(b))
    });
    for i in order {
        let (r, k) = (&f.rows[i], level(f.rows[i].finding.severity));
        if !matches!(out.get(head), Some(Line::File { group, file, .. }) if *group == r.group && *file == r.finding.file) {
            head = out.len();
            out.push(Line::File { group: r.group, file: r.finding.file.clone(), counts: [0; 3] });
        }
        if let Line::File { counts, .. } = &mut out[head] {
            counts[k] += 1;
        }
        out.push(Line::Finding(i));
    }
    out
}

fn icon(ui: &egui::Ui, at: Pos2, k: usize) {
    crate::icons::paint(ui.painter(), ICON[k], at, 16.0, color(k));
}

fn text_in(ui: &egui::Ui, r: Rect, t: &str, size: f32, c: Color32) {
    text_font(ui, r, t, FontId::proportional(crate::theme::pt(size)), c);
}

fn text_font(ui: &egui::Ui, r: Rect, t: &str, font: FontId, c: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(t.to_string(), font, c);
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width().max(10.0));
    let g = ui.painter().layout_job(job);
    ui.painter().galley(Pos2::new(r.left(), r.center().y - g.size().y * 0.5), g, c);
}

/// The end of a path says more than its start.
pub fn tail(t: &str, chars: usize) -> String {
    let n = t.chars().count();
    if n <= chars {
        t.to_string()
    } else {
        format!("…{}", t.chars().skip(n - chars).collect::<String>())
    }
}

fn list(st: &mut State, ui: &mut egui::Ui) -> Option<usize> {
    let mut pick = None;
    let w = &mut st.verify;
    let Some(f) = &w.found else { return None };
    let key = (w.filter.clone(), w.hide, w.runs);
    if w.lines_for.as_ref() != Some(&key) {
        w.lines = build_lines(f, &w.filter, w.hide);
        w.lines_for = Some(key);
    }
    if f.rows.is_empty() {
        let (t, c) = if f.checked == 0 { ("Nothing was checked: no file here is of a kind Upfit knows.", ORANGE()) } else { ("None of the known mistakes were found.", GREEN()) };
        wrapped(ui, RichText::new(t).size(crate::theme::pt(13.0)).color(c));
        return None;
    }
    if w.lines.is_empty() {
        wrapped(ui, RichText::new("No finding matches the filter.").color(TEXT_DIM()));
        return None;
    }
    let h: f32 = 26.0;
    egui::ScrollArea::vertical().id_salt("verify_list").auto_shrink([false, false]).show_rows(ui, h, w.lines.len(), |ui, range| {
        for n in range {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
            match &w.lines[n] {
                Line::File { group, file, counts } => {
                    ui.painter().rect_filled(r.shrink2(Vec2::new(0.0, 1.0)), crate::theme::rad(4), BG_RAISED());
                    let mut x = r.right() - 6.0;
                    for k in (0..3).rev().filter(|&k| counts[k] > 0) {
                        let g = ui.painter().text(Pos2::new(x, r.center().y), egui::Align2::RIGHT_CENTER, counts[k].to_string(), FontId::proportional(crate::theme::pt(11.5)), color(k));
                        icon(ui, Pos2::new(g.left() - 10.0, r.center().y), k);
                        x = g.left() - 26.0;
                    }
                    let label = &w.groups.get(*group).map(|g| g.label.clone()).unwrap_or_default();
                    let t = if label.is_empty() { file.clone() } else { format!("{label}: {file}") };
                    let area = Rect::from_min_max(Pos2::new(r.left() + 7.0, r.top()), Pos2::new(x, r.bottom()));
                    text_font(ui, area, &tail(&t, (area.width() / 6.8) as usize), FontId::new(crate::theme::pt(12.0), crate::theme::bold()), STRONG());
                    resp.on_hover_text(t);
                }
                Line::Finding(i) => {
                    let x = &f.rows[*i].finding;
                    let on = w.sel == Some(*i);
                    if on || resp.hovered() {
                        ui.painter().rect_filled(r, CornerRadius::ZERO, if on { crate::theme::ACCENT_DIM() } else { crate::theme::over(12) });
                        if on {
                            ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(3.0, r.height())), CornerRadius::ZERO, crate::theme::FOCUS());
                        }
                    }
                    icon(ui, Pos2::new(r.left() + 18.0, r.center().y), level(x.severity));
                    let place = if x.line > 0 { format!("line {}", x.line) } else { "file".into() };
                    text_in(ui, Rect::from_min_max(Pos2::new(r.left() + 32.0, r.top()), Pos2::new(r.left() + 90.0, r.bottom())), &place, 12.0, TEXT_FAINT());
                    text_in(ui, Rect::from_min_max(Pos2::new(r.left() + 92.0, r.top()), Pos2::new(r.right() - 6.0, r.bottom())), &x.message, 12.0, if on { STRONG() } else { TEXT() });
                    probe(&format!("verify_row_{n}"), r);
                    probe(&format!("verify_find_{}", x.check.replace('.', "_")), r);
                    if resp.clicked() {
                        pick = Some(*i);
                    }
                }
            }
        }
    });
    pick
}

enum Do {
    Fix(usize),
    FixAll,
    Write,
    Back,
    Undo(usize),
    Folder(PathBuf),
}

/// A line of a file or a path.
fn file_text(t: String) -> RichText {
    RichText::new(t).monospace()
}

fn detail(st: &State, ui: &mut egui::Ui) -> Option<Do> {
    let w = &st.verify;
    let mut act = None;
    let Some((i, row)) = w.sel.and_then(|i| Some((i, w.found.as_ref()?.rows.get(i)?))) else {
        if w.found.as_ref().is_some_and(|f| !f.rows.is_empty()) {
            wrapped(ui, RichText::new("Click a finding to see what it does in game and how to fix it.").color(TEXT_FAINT()));
        }
        return None;
    };
    let f = &row.finding;
    let k = level(f.severity);
    egui::ScrollArea::vertical().id_salt("verify_detail").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
            icon(ui, r.center(), k);
            ui.label(RichText::new(["Error", "Warning", "Note"][k]).strong().color(TEXT()));
            if let Some(s) = f.subject.as_deref().filter(|s| !s.is_empty()) {
                ui.add(egui::Label::new(crate::theme::plain(s).color(TEXT_DIM())).truncate());
            }
        });
        ui.set_max_width(ui.available_width().min(640.0));
        let r = wrapped(ui, RichText::new(&f.message).font(FontId::new(crate::theme::pt(16.0), crate::theme::bold())).color(STRONG()));
        probe("verify_message", r.rect);
        let head = |ui: &mut egui::Ui, t: &str| {
            ui.add_space(10.0);
            ui.label(RichText::new(t).font(FontId::new(crate::theme::pt(13.0), crate::theme::bold())).color(STRONG()));
        };
        head(ui, "What happens in game");
        wrapped(ui, RichText::new(&f.effect).color(TEXT()));
        let r = wrapped(ui, RichText::new(format!("How sure this is: {}.", f.evidence.words())).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        r.on_hover_text(f.source);
        head(ui, "How to fix");
        wrapped(ui, RichText::new(&f.hint).color(TEXT()));
        if f.fixable && !w.export {
            let b = egui::Button::new(RichText::new("Fix this…").color(crate::theme::MAIN_TEXT())).fill(ACCENT());
            let r = ui.add_enabled(w.job.is_none(), b);
            probe("verify_fix", r.rect);
            if r.on_hover_text("Shows the changed lines first. Nothing is written yet.").clicked() {
                act = Some(Do::Fix(i));
            }
        } else if w.export {
            wrapped(ui, RichText::new("Fix it in the project and build again: a repair in the built files would be gone after the next build.").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        }
        head(ui, "Where");
        let place = if f.line > 0 { format!("{}, line {}, column {}", f.file, f.line, f.column) } else { f.file.clone() };
        wrapped(ui, file_text(place).color(TEXT()));
        if let Some(p) = w.found.as_ref().and_then(|x| x.disk.get(&(row.group, f.file.clone()))) {
            let r = ui.button("Open its folder");
            probe("verify_folder", r.rect);
            if r.on_hover_text(p.display().to_string()).clicked() {
                act = Some(Do::Folder(p.clone()));
            }
        }
        excerpt_ui(w, ui, i, f, k);
        wrapped(ui, RichText::new(format!("Check {}", f.check)).size(crate::theme::pt(10.5)).color(TEXT_FAINT())).on_hover_text(f.source);
    });
    act
}

/// File lines stand on black.
fn lines_frame() -> egui::Frame {
    egui::Frame::new().fill(crate::theme::INK()).inner_margin(egui::Margin::symmetric(8, 7))
}

fn excerpt_ui(w: &VerifyUi, ui: &mut egui::Ui, i: usize, f: &Finding, k: usize) {
    let e = match &w.excerpt {
        Some((n, Ok(e))) if *n == i && !e.lines.is_empty() => e,
        Some((n, Err(e))) if *n == i => {
            wrapped(ui, RichText::new(format!("The lines cannot be shown: {e}.")).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            return;
        }
        _ => return,
    };
    let r = lines_frame().show(ui, |ui| {
        egui::ScrollArea::horizontal().id_salt("verify_lines").auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (n, t) in &e.lines {
                let hit = *n == f.line;
                let c = STRONG();
                let r = ui.add(egui::Label::new(file_text(format!("{n:>4}  {t}")).color(c).background_color(if hit { color(k).gamma_multiply(0.28) } else { Color32::TRANSPARENT })).extend());
                if hit {
                    probe("verify_line", r.rect);
                }
            }
        });
    });
    r.response.on_hover_text("For reading only");
}

// ------------------------------------------------------------------------------- the preview

fn preview_ui(p: &Preview, busy: bool, ui: &mut egui::Ui) -> Option<Do> {
    let mut act = None;
    let changed: usize = p.plans.iter().map(|p| p.files.len()).sum();
    let r = wrapped(ui, RichText::new(&p.title).size(crate::theme::pt(14.0)).color(STRONG()));
    probe("verify_preview", r.rect);
    if changed > 0 {
        wrapped(ui, RichText::new("Nothing is written yet. First each original is copied into a new folder \"upfit-backup-<date>\" beside the file; Undo puts it back.").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
    }
    if p.in_game {
        let r = wrapped(ui, RichText::new("These files are inside your GTA V folder. Close the game first.").size(crate::theme::pt(11.5)).color(ORANGE()));
        probe("verify_in_game", r.rect);
    }
    ui.horizontal(|ui| {
        if changed > 0 {
            let b = egui::Button::new(RichText::new(format!("Write {}", files(changed))).color(crate::theme::MAIN_TEXT())).fill(ACCENT());
            let r = ui.add_enabled(!busy, b);
            probe("verify_write", r.rect);
            if r.clicked() {
                act = Some(Do::Write);
            }
        }
        let r = ui.add_enabled(!busy, egui::Button::new("Back, change nothing"));
        probe("verify_back", r.rect);
        if r.clicked() {
            act = Some(Do::Back);
        }
    });
    ui.add_space(4.0);
    let texts: Vec<(&String, Color32)> = p.plans.iter().flat_map(|p| p.changes.iter().map(|c| (c, TEXT())).chain(p.refused.iter().map(|c| (c, ORANGE())))).collect();
    if !texts.is_empty() {
        let h = (ui.available_height() * 0.4).clamp(60.0, 190.0);
        egui::ScrollArea::vertical().id_salt("verify_changes").max_height(h).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, (t, c)) in texts.iter().take(500).enumerate() {
                let t = format!("{}{t}", if *c == TEXT() { "Change: " } else { "Left alone: " });
                crate::ui_script::shown(&format!("verify plan {i}"), &t);
                wrapped(ui, RichText::new(t).size(crate::theme::pt(11.5)).color(*c));
            }
            if texts.len() > 500 {
                ui.label(RichText::new(format!("and {} more", texts.len() - 500)).color(TEXT_FAINT()));
            }
        });
        ui.add_space(4.0);
    }
    if p.lines.is_empty() {
        return act;
    }
    lines_frame().show(ui, |ui| {
        let n = p.lines.len() + (p.more > 0) as usize;
        egui::ScrollArea::both().id_salt("verify_diff").auto_shrink([false, false]).show_rows(ui, 17.0, n, |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in range {
                let (t, c) = match p.lines.get(i) {
                    Some(('-', t)) => (t.clone(), RED()),
                    Some(('+', t)) => (t.clone(), GREEN()),
                    Some(('#', t)) => (t.clone(), STRONG()),
                    Some((_, t)) => (t.clone(), TEXT_DIM()),
                    None => (format!("and {} more lines", p.more), TEXT_FAINT()),
                };
                let r = ui.add(egui::Label::new(file_text(t).color(c)).extend());
                probe(&format!("verify_diff_{i}"), r.rect);
            }
        });
    });
    act
}

// ------------------------------------------------------------------------------- the window

fn choose_ui(st: &mut State, ui: &mut egui::Ui, hovering: bool) {
    let busy = st.verify.job.is_some();
    let mut add: Vec<PathBuf> = vec![];
    let mut game = false;
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!busy, |ui| {
            let r = ui.button("Choose files…");
            probe("verify_pick_files", r.rect);
            if r.clicked() {
                add.extend(rfd::FileDialog::new().add_filter("Game and add-on files", &["meta", "xml", "lua", "rpf"]).add_filter("All files", &["*"]).pick_files().unwrap_or_default());
            }
            let r = ui.button("Choose folder…");
            probe("verify_pick_folder", r.rect);
            if r.on_hover_text("One car pack or FiveM resource, or a folder with many of them. Clashes between packs show only when they are checked together.").clicked() {
                add.extend(rfd::FileDialog::new().pick_folder());
            }
            if upfit_export::game::INSTALLED_GAME {
                let r = ui.button("Check my GTA V folder");
                crate::ui_script::probe_in(ui, "verify_pick_game", r.rect);
                game = r.on_hover_text("Looks through the installed game, also for more add-on cars than it has room for. It warns about cars in the lml folder when it sees no bigger gameconfig.xml there. For packs installed with OpenIV it can only give a note: it does not read update.rpf. Nothing is changed.").clicked();
            }
            let r = ui.add(egui::TextEdit::singleline(&mut st.verify.typed).hint_text("or paste a path and press Enter").desired_width((ui.available_width() - 330.0).clamp(120.0, 520.0)));
            probe("verify_path", r.rect);
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let t = std::mem::take(&mut st.verify.typed);
                let p = PathBuf::from(t.trim().trim_matches('"'));
                if p.exists() {
                    add.push(p);
                } else if !t.trim().is_empty() {
                    st.verify.error = Some(format!("There is no file or folder {}", p.display()));
                    st.verify.typed = t;
                }
            }
            ui.label(RichText::new("For").color(TEXT_DIM()));
            let mut to = st.verify.platform;
            for (p, t, name, tip) in [
                (None, "Auto", "auto", "Upfit decides for each pack from its files"),
                (Some(Platform::Sp), "Single player", "sp", "Every pack is checked for single player (LSPDFR)"),
                (Some(Platform::Fivem), "FiveM", "fivem", "Every pack is checked as a FiveM resource"),
            ] {
                let r = ui.selectable_label(to == p, t);
                probe(&format!("verify_for_{name}"), r.rect);
                if r.on_hover_text(tip).clicked() {
                    to = p;
                }
            }
            if to != st.verify.platform {
                st.verify.platform = to;
                if !st.verify.export {
                    check_chosen(st);
                }
            }
        });
    });
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!busy, |ui| {
            ui.label(RichText::new("Players have the limit adjuster:").color(TEXT_DIM())).on_hover_text("The SirenSetting Limit Adjuster. With it siren ids from 256 to 65534 and up to 32 lights work, without it they do not.");
            let mut to = st.verify.adjuster;
            for (l, t, name, tip) in [
                (None, "not sure", "unsure", "Siren ids above 255 are listed, but no change is offered for them"),
                (Some(SirenLimit::GAME), "no", "no", "Siren ids above 255 are wrong, and Upfit offers to change them"),
                (Some(SirenLimit::LARGEST), "yes", "yes", "Siren ids up to 65534 and up to 32 lights are fine"),
            ] {
                let r = ui.selectable_label(to == l, t);
                probe(&format!("verify_adjuster_{name}"), r.rect);
                if r.on_hover_text(tip).clicked() {
                    to = l;
                }
            }
            if to != st.verify.adjuster {
                st.verify.adjuster = to;
                // the files stay the same, also when they are Upfit's own package
                st.verify.groups.iter_mut().for_each(|g| g.adjuster = to);
                st.verify.said = None;
                check(st);
            }
        });
    });
    if hovering {
        ui.label(RichText::new("Drop the files or folders to check them").strong().color(TEXT()));
    }
    if st.verify.export {
        ui.horizontal(|ui| {
            ui.label(RichText::new("The package Upfit built last:").color(TEXT_DIM()));
            let t = st.verify.groups.iter().map(|g| g.label.as_str()).collect::<Vec<_>>().join(" and ");
            ui.label(RichText::new(t).color(STRONG()));
        });
    } else if st.verify.paths.is_empty() {
        wrapped(ui, RichText::new("Checks car packs, FiveM resources and add-on files made with any tool: .meta, .xml, .lua, and .rpf archives with such files in them. You can also drop files and folders on this window. Checking changes nothing.").color(TEXT_DIM()));
    } else {
        let mut out = None;
        egui::ScrollArea::vertical().id_salt("verify_paths").max_height(62.0).auto_shrink([false, true]).show(ui, |ui| {
            for (i, p) in st.verify.paths.iter().enumerate() {
                ui.horizontal(|ui| {
                    let r = ui.add_enabled(!busy, egui::Button::new(RichText::new("Remove").size(crate::theme::pt(10.5))).small());
                    probe(&format!("verify_drop_{i}"), r.rect);
                    if r.on_hover_text("Take it off the list. The file itself stays.").clicked() {
                        out = Some(i);
                    }
                    ui.add(egui::Label::new(file_text(p.display().to_string()).color(TEXT())).truncate());
                });
            }
        });
        if let Some(i) = out {
            st.verify.paths.remove(i);
            check_chosen(st);
        }
    }
    if game {
        check_game(st);
    } else {
        add_paths(st, add);
    }
}

/// What the running job does, with Cancel. True = shown.
fn job_ui(st: &mut State, ui: &mut egui::Ui) {
    let Some(j) = &st.verify.job else { return };
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
    let (stage, done, total) = j.ctl.progress();
    let (text, part) = match stage {
        Stage::Finding => (format!("{}: looking for files, {done} so far", j.what), 0.02),
        Stage::Reading => (format!("{}: file {done} of {total}", j.what), 0.02 + 0.9 * done as f32 / total.max(1) as f32),
        Stage::Checking => (format!("{}: comparing the files", j.what), 0.92 + 0.08 * done as f32 / total.max(1) as f32),
    };
    let mut stop = false;
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 90.0).max(80.0);
        let r = ui.add(egui::ProgressBar::new(part).desired_width(w).text(RichText::new(text).size(crate::theme::pt(11.5)).color(STRONG())));
        probe("verify_progress", r.rect);
        if j.can_cancel {
            let r = ui.button("Cancel");
            probe("verify_cancel", r.rect);
            stop = r.clicked();
        }
    });
    if stop {
        // the worker stops at its next file; its answer is not waited for
        j.ctl.cancel();
        let what = j.what;
        st.verify.job = None;
        st.verify.said = Some(format!("{what} was cancelled. Nothing was changed."));
    }
}

/// Switch for one kind of finding: only its icon has the colour.
fn filter_key(ui: &mut egui::Ui, on: bool, t: &str, k: usize) -> egui::Response {
    let g = ui.painter().layout_no_wrap(t.to_string(), FontId::proportional(crate::theme::pt(13.0)), if on { STRONG() } else { TEXT_DIM() });
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 34.0, 22.0), Sense::click());
    let fill = if on { crate::theme::ON() } else if resp.hovered() { crate::theme::BTN_HOVER() } else { crate::theme::BTN() };
    ui.painter().rect(r, crate::theme::rad(3), fill, Stroke::new(1.0, if on { crate::theme::ON_EDGE() } else { Color32::TRANSPARENT }), egui::StrokeKind::Inside);
    icon(ui, Pos2::new(r.left() + 14.0, r.center().y), k);
    ui.painter().galley(Pos2::new(r.left() + 26.0, r.center().y - g.size().y * 0.5), g, TEXT());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, t));
    resp
}

fn result_bar(st: &mut State, ui: &mut egui::Ui) -> Option<Do> {
    let mut act = None;
    let w = &mut st.verify;
    let busy = w.job.is_some();
    let mut again = false;
    let mut save = false;
    if let Some(f) = &w.found {
        ui.horizontal_wrapped(|ui| {
            let n: usize = f.counts.iter().sum();
            ui.label(RichText::new(if n == 1 { "1 finding".to_string() } else { format!("{n} findings") }).font(FontId::new(crate::theme::pt(21.0), crate::theme::bold())).color(STRONG()));
            ui.add_space(8.0);
            for k in 0..3 {
                let on = !w.hide[k];
                let r = filter_key(ui, on, &count(f.counts[k], k), k);
                probe(&format!("verify_show_{}", NAMES[k].0), r.rect);
                if r.on_hover_text("Show or hide these").clicked() {
                    w.hide[k] = !w.hide[k];
                }
            }
            let r = ui.add(egui::TextEdit::singleline(&mut w.filter).hint_text("Filter: file, car, words").desired_width(200.0));
            probe("verify_filter", r.rect);
            let r = ui.add_enabled(!busy, egui::Button::new("Check again"));
            probe("verify_again", r.rect);
            again = r.clicked();
            let n = f.rows.iter().filter(|r| r.finding.fixable).count();
            if n > 0 && !w.export {
                let r = ui.add_enabled(!busy, egui::Button::new(format!("Fix all safe ({n})…")));
                probe("verify_fix_all", r.rect);
                if r.on_hover_text("Shows every changed line first. Nothing is written yet.").clicked() {
                    act = Some(Do::FixAll);
                }
            }
            let r = ui.add_enabled(!busy, egui::Button::new("Save report…"));
            probe("verify_save_report", r.rect);
            save = r.on_hover_text("Everything that was found, and what was not checked, as a text file").clicked();
            ui.label(RichText::new(format!("{} checked in {} pack{}", files(f.checked), f.packs, if f.packs == 1 { "" } else { "s" })).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
        });
    }
    // repairs of this session, the last one first
    let n = w.repairs.len();
    if w.repairs.iter().any(|r| !r.undone) {
        egui::ScrollArea::vertical().id_salt("verify_repairs").max_height(48.0).auto_shrink([false, true]).show(ui, |ui| {
            for i in (0..n).rev().filter(|&i| !w.repairs[i].undone) {
                let r = &w.repairs[i];
                ui.horizontal(|ui| {
                    let b = ui.add_enabled(!busy, egui::Button::new("Undo").small());
                    probe(&format!("verify_undo_{i}"), b.rect);
                    if b.on_hover_text("Puts the originals back, byte for byte").clicked() {
                        act = Some(Do::Undo(i));
                    }
                    let dirs: BTreeSet<&Path> = r.saved.iter().filter_map(|s| s.copy.parent()).collect();
                    let at = dirs.first().map(|d| d.display().to_string()).unwrap_or_default();
                    let more = if dirs.len() > 1 { format!(" and {} more folders", dirs.len() - 1) } else { String::new() };
                    let t = format!("{} repaired. Originals in {at}{more}", files(r.files));
                    let all = dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join("\n");
                    let l = ui.add(egui::Label::new(RichText::new(t).size(crate::theme::pt(11.5)).color(GREEN())).truncate()).on_hover_text(all);
                    probe("verify_repaired", l.rect);
                });
            }
        });
    }
    if again {
        w.said = None;
        check(st);
    }
    if save {
        save_report(st);
    }
    act
}

/// The findings as a text file.
fn save_report(st: &mut State) {
    let Some(text) = st.verify.found.as_ref().map(|f| f.text.clone()) else { return };
    let picked = st.args.check_report.clone().or_else(|| rfd::FileDialog::new().set_title("Save the report").set_file_name("upfit-check-report.txt").add_filter("Text", &["txt"]).save_file());
    let Some(p) = picked else { return };
    st.verify.error = None;
    match write_report(&p, &text) {
        Ok(()) => st.verify.said = Some(format!("Report saved: {}", p.display())),
        Err(e) => st.verify.error = Some(format!("The report was not saved: {e}")),
    }
}

/// A link is not followed: the report would replace a file somewhere else.
fn write_report(p: &Path, text: &str) -> Result<(), String> {
    if std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_file()) {
        return Err(format!("{} is a link or a folder. Choose another name.", p.display()));
    }
    std::fs::write(p, text).map_err(|e| e.to_string())
}

fn footer(f: &Found, ui: &mut egui::Ui) {
    let n: usize = f.not_read.iter().map(|x| x.0).sum();
    ui.separator();
    let r = {
        ui.horizontal(|ui| {
            if n > 0 {
                crate::icons::show(ui, ICON[1], 16.0, color(1));
            }
            let t = if n == 0 { "Every file was checked".to_string() } else { format!("{} {} not checked", files(n), if n == 1 { "was" } else { "were" }) };
            ui.label(RichText::new(t).font(FontId::new(crate::theme::pt(13.0), crate::theme::bold())).color(STRONG()));
        })
        .response
    };
    probe("verify_not_read", r.rect);
    egui::ScrollArea::vertical().id_salt("verify_not_read").max_height((ui.available_height() - 28.0).max(16.0)).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        for (n, why, eg) in &f.not_read {
            ui.add(egui::Label::new(RichText::new(format!("{n}{}{why}{}", " ", if eg.is_empty() { String::new() } else { format!(", such as {}", tail(eg, 50)) })).size(crate::theme::pt(11.5)).color(TEXT_DIM())).truncate());
        }
        for (i, n) in f.notes.iter().enumerate() {
            crate::ui_script::shown(&format!("verify note {i}"), n);
            wrapped(ui, RichText::new(n).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        }
    });
    promise(ui);
}

/// Always on screen, also before the first check.
fn promise(ui: &mut egui::Ui) {
    let r = wrapped(ui, RichText::new(v::PROMISE).size(crate::theme::pt(11.5)).color(TEXT()));
    probe("verify_promise", r.rect);
}

/// An archive with AES encryption was left closed: the offer of File > Open, for the same key of the same session.
fn key_ui(st: &mut State, ui: &mut egui::Ui) {
    let closed = |f: &Found| f.not_read.iter().any(|n| n.1 == v::AES_CLOSED);
    if !st.verify.found.as_ref().is_some_and(closed) || st.verify.job.is_some() {
        return;
    }
    let t = format!("An archive here is encrypted (AES). The key to open it is in every copy of the game. {} {}", crate::pack_ui::HOW_KEY, crate::pack_ui::NOT_TRIED);
    crate::ui_script::shown("verify key text", &t);
    wrapped(ui, RichText::new(t).color(ORANGE()));
    let r = ui.button("Read the key and check again");
    probe("verify_key", r.rect);
    if r.clicked() {
        let pick = || rfd::FileDialog::new().set_title("Choose GTA5.exe of your game").add_filter("GTA5.exe", &["exe"]).pick_file();
        if let Some(exe) = crate::pack_ui::game_exe(st).or_else(pick) {
            st.verify.error = None;
            start(st, "Reading the key", false, move |_| Msg::Key(KeySource::from_game_exe(&exe).map_err(|e| upfit_import::pack::explain(&exe, &e))));
        }
    }
}

fn body(st: &mut State, ui: &mut egui::Ui, hovering: bool) {
    ui.spacing_mut().item_spacing.y = 5.0;
    choose_ui(st, ui, hovering);
    job_ui(st, ui);
    if let Some(e) = &st.verify.error {
        let r = wrapped(ui, RichText::new(e).color(RED()));
        probe("verify_error", r.rect);
    }
    if let Some(t) = &st.verify.said {
        let r = wrapped(ui, RichText::new(t).color(TEXT_DIM()));
        probe("verify_said", r.rect);
    }
    key_ui(st, ui);
    let mut act = result_bar(st, ui);
    let foot = st.verify.found.as_ref().map_or(40.0, |f| 78.0 + 19.0 * (f.not_read.len() + f.notes.len()).clamp(0, 5) as f32);
    let area = ui.available_rect_before_wrap();
    let main = Rect::from_min_max(area.min, Pos2::new(area.right(), (area.bottom() - foot).max(area.top() + 60.0)));
    let child = |ui: &mut egui::Ui, r: Rect, name: &str| {
        let mut u = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(name).layout(egui::Layout::top_down(egui::Align::Min)));
        u.set_clip_rect(r.expand(1.0).intersect(ui.clip_rect()));
        u
    };
    let mut pick = None;
    if let Some(p) = &st.verify.preview {
        act = preview_ui(p, st.verify.job.is_some(), &mut child(ui, main, "verify_preview")).or(act);
    } else if st.verify.found.is_some() {
        let x = main.left() + main.width() * 0.47;
        let main = Rect::from_min_max(main.min + Vec2::new(0.0, 4.0), main.max);
        let (a, b) = (Rect::from_min_max(main.min, Pos2::new(x - 5.0, main.bottom())), Rect::from_min_max(Pos2::new(x + 5.0, main.top()), main.max));
        probe("verify_list", a);
        probe("verify_detail", b);
        crate::theme::panel_on_page(ui.painter(), a);
        crate::theme::panel_on_page(ui.painter(), b);
        pick = list(st, &mut child(ui, a.shrink(8.0), "verify_left"));
        act = detail(st, &mut child(ui, b.shrink2(Vec2::new(16.0, 12.0)), "verify_right")).or(act);
    } else if st.verify.page && st.verify.job.is_none() {
        // Upfit Check before the first files
        let r = Rect::from_min_max(Pos2::new(main.left(), main.top() + 6.0), main.max);
        ui.painter().rect(r, crate::theme::rad(8), if hovering { BG_RAISED() } else { BG_INPUT() }, Stroke::new(1.0, if hovering { crate::theme::FOCUS() } else { BORDER() }), egui::StrokeKind::Inside);
        let c = r.center();
        ui.painter().text(c - Vec2::new(0.0, 12.0), egui::Align2::CENTER_CENTER, "Drop car packs, FiveM resources or single files here", FontId::proportional(crate::theme::pt(19.0)), STRONG());
        ui.painter().text(c + Vec2::new(0.0, 14.0), egui::Align2::CENTER_CENTER, "Folders with many packs are fine: clashes between them are found too.", FontId::proportional(crate::theme::pt(13.0)), TEXT_DIM());
        probe("verify_drop_here", r);
    }
    let mut low = child(ui, Rect::from_min_max(Pos2::new(area.left(), main.bottom() + 4.0), area.max), "verify_foot");
    if st.verify.found.is_some() {
        probe("verify_foot", low.max_rect());
    }
    match &st.verify.found {
        Some(f) => footer(f, &mut low),
        None => promise(&mut low),
    }
    ui.allocate_rect(area, Sense::hover());
    if let Some(i) = pick {
        select(st, i);
    }
    match act {
        None => {}
        Some(Do::Folder(p)) => crate::shell::show_in_folder(&p),
        Some(Do::Back) => st.verify.preview = None,
        Some(Do::Write) => {
            if let Some(p) = st.verify.preview.take() {
                st.verify.error = None;
                start(st, "Writing", false, move |_| apply_plans(&p.plans));
            }
        }
        Some(Do::Undo(i)) => {
            let saved = st.verify.repairs[i].saved.clone();
            st.verify.error = None;
            st.verify.preview = None;
            start(st, "Undoing", false, move |_| Msg::Undone(i, v::undo_fixes(&saved)));
        }
        Some(x @ (Do::Fix(_) | Do::FixAll)) => {
            let w = &mut st.verify;
            let Some(f) = &w.found else { return };
            let one = match x {
                Do::Fix(i) => f.rows.get(i).map(|r| (r.group, r.finding.clone())),
                _ => None,
            };
            let title = one.as_ref().map_or("Fix everything that can be repaired safely".to_string(), |o| format!("Fix: {}", o.1.message));
            w.error = None;
            w.said = None;
            let groups = w.groups.clone();
            let key = crate::pack_ui::key(st);
            start(st, "Preparing the repair", true, move |ctl| Msg::Plan(plan_groups(&groups, one, title, key.as_ref(), ctl)));
        }
    }
}

/// Has the user given it something to check?
pub fn in_use(st: &State) -> bool {
    st.verify.job.is_some() || !st.verify.groups.is_empty()
}

/// The same contents as [`window`], as the page of Upfit Check.
pub fn page(st: &mut State, ui: &mut egui::Ui) {
    poll(st);
    st.verify.page = true;
    let dropped: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
    add_paths(st, dropped);
    let hovering = ui.input(|i| !i.raw.hovered_files.is_empty());
    probe("verify_page", ui.max_rect());
    body(st, ui, hovering);
}

pub fn window(st: &mut State, ctx: &egui::Context) {
    poll(st);
    st.verify.page = false;
    if !st.verify.open {
        return;
    }
    // files dropped while the window is open are for it (the batch window comes first)
    if !st.batch.open {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        add_paths(st, dropped);
    }
    let hovering = !st.batch.open && ctx.input(|i| !i.raw.hovered_files.is_empty());
    let screen = ctx.content_rect();
    let size = Vec2::new((screen.width() - 60.0).min(1180.0), (screen.height() - 90.0).min(760.0));
    let mut open = true;
    let r = egui::Window::new(RichText::new("Upfit Check").font(FontId::new(crate::theme::pt(14.0), crate::theme::bold())).color(STRONG()))
        .id(egui::Id::unique("verify_files_window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .fade_in(false)
        .fade_out(false)
        .default_pos(screen.center() - size * 0.5)
        .default_size(size)
        .min_size([720.0, 420.0])
        .constrain(true)
        .show(ctx, |ui| body(st, ui, hovering));
    if let Some(r) = r {
        probe("verify_window", r.response.rect);
    }
    st.verify.open = open;
}

pub fn tools_menu(st: &mut State, ui: &mut egui::Ui) {
    for (id, name) in [("door.wizard", "menu_door_wizard"), ("livery.template", "menu_livery_template"), ("tools.verify_files", "menu_verify_files"), ("tools.verify_export", "menu_verify_export")] {
        let why = crate::commands::blocked(st, id);
        let title = crate::keys::action(id).map(|a| a.title).unwrap_or(id);
        let r = crate::menu::add(ui, why.is_none(), id, title, |b| b.shortcut_text(crate::keys::label(id)));
        crate::ui_script::probe_in(ui, name, r.rect);
        if crate::icons::tip(r, id, why.as_deref()).clicked() {
            crate::commands::run(st, id);
            ui.close();
        }
    }
}

// ------------------------------------------------------------------------------- scripts

/// `until:verify-idle`, `until:verify-running`, `until:verify-reading=N`.
pub fn until(st: &State, cond: &str) -> Option<bool> {
    let (c, n) = cond.split_once('=').unwrap_or((cond, ""));
    let w = &st.verify;
    Some(match c {
        "verify-idle" => w.job.is_none() && w.excerpt_rx.is_none(),
        "verify-running" => w.job.is_some(),
        "verify-reading" => w.job.as_ref().is_some_and(|j| matches!(j.ctl.progress(), (Stage::Reading, d, _) if d >= n.parse().unwrap_or(1))),
        _ => return None,
    })
}

/// `verifydump`: everything a script asserts, on one line.
pub fn dump(st: &State) -> String {
    let w = &st.verify;
    let found = w.found.as_ref().map_or("none".into(), |f| {
        let n: usize = f.not_read.iter().map(|x| x.0).sum();
        let mut ids: Vec<String> = f.rows.iter().map(|r| format!("{}:{}{}", ["E", "W", "I"][level(r.finding.severity)], r.finding.check, if r.finding.fixable { "+fix" } else { "" })).collect();
        ids.sort();
        ids.truncate(40);
        format!("E {} W {} I {} | checked {} packs {} | not read {n} [{}] notes {} | found [{}]", f.counts[0], f.counts[1], f.counts[2], f.checked, f.packs, f.not_read.iter().map(|x| format!("{} x {}", x.0, x.1.chars().take(28).collect::<String>())).collect::<Vec<_>>().join(", "), f.notes.len(), ids.join(" "))
    });
    let sel = w.sel.and_then(|i| w.found.as_ref()?.rows.get(i)).map_or("-".into(), |r| format!("{} {}:{}", r.finding.check, r.finding.file, r.finding.line));
    let line = w.sel.and_then(|i| {
        let r = w.found.as_ref()?.rows.get(i)?;
        let (n, Ok(e)) = w.excerpt.as_ref()? else { return None };
        (*n == i).then(|| format!("{} lines, hit {:?}", e.lines.len(), e.lines.iter().find(|l| l.0 == r.finding.line).map(|l| l.1.trim()).unwrap_or("")))
    });
    format!(
        "verifydump: open {} job {} export {} platform {:?} paths {} | {found} | rows {} of {} | selected {sel} | text {} | preview {} | repairs [{}] | error {:?} said {:?} | host {}",
        w.open,
        w.job.as_ref().map_or("-", |j| j.what),
        w.export,
        w.platform,
        w.paths.len(),
        w.lines.iter().filter(|l| matches!(l, Line::Finding(_))).count(),
        w.found.as_ref().map_or(0, |f| f.rows.len()),
        line.unwrap_or("-".into()),
        w.preview.as_ref().map_or("-".into(), |p| format!("files {} lines {} changes {} refused {} in game {}", p.plans.iter().map(|p| p.files.len()).sum::<usize>(), p.lines.len(), p.plans.iter().map(|p| p.changes.len()).sum::<usize>(), p.plans.iter().map(|p| p.refused.len()).sum::<usize>(), p.in_game)),
        w.repairs.iter().map(|r| format!("{} files undone {}", r.files, r.undone)).collect::<Vec<_>>().join(", "),
        w.error,
        w.said,
        if w.page { "page" } else if w.open { "window" } else { "-" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn scratch(tag: &str) -> Tmp {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("upfit_verify_ui_{tag}_{}_{t}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    /// A list with one line twice and one without its last slash (both have a repair).
    const LIST: &str = "<SMandatoryPacksData>\n\t<Paths>\n\t\t<Item>dlcpacks:/a/</Item>\n\t\t<Item>dlcpacks:/a/</Item>\n\t\t<Item>dlcpacks:/b</Item>\n\t</Paths>\n</SMandatoryPacksData>\n";

    fn group(label: &str, p: &Path) -> Group {
        Group { label: label.into(), paths: vec![p.to_path_buf()], platform: None, adjuster: None }
    }

    /// What each answer proposes for a small id, one that needs the adjuster and a reserved one.
    #[test]
    fn the_adjuster_choice_decides_what_is_proposed() {
        let t = scratch("adjuster");
        for id in [128, 1500, 255] {
            let d = t.0.join(format!("p{id}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("carcols.meta"), format!("<CVehicleModelInfoVarGlobal>\n  <Sirens>\n    <Item>\n      <id value=\"{id}\" />\n      <name>x</name>\n    </Item>\n  </Sirens>\n</CVehicleModelInfoVarGlobal>\n")).unwrap();
        }
        let ids = |adjuster| {
            let g = [Group { adjuster, ..group("", &t.0) }];
            let f = check_groups(&g, None, &Control::default()).unwrap().unwrap();
            assert!(!f.text.contains("--") && f.notes.iter().all(|n| !n.contains("--")), "{}", f.text);
            let p = plan_groups(&g, None, String::new(), None, &Control::default()).unwrap().unwrap();
            let changed: Vec<&str> = p.lines.iter().filter(|l| l.0 == '-').filter_map(|l| l.1.split('"').nth(1)).collect();
            (changed.join(" "), f.notes.iter().filter(|n| n.contains("Players have the limit adjuster")).count())
        };
        assert_eq!(ids(None), ("255".to_string(), 1));
        assert_eq!(ids(Some(SirenLimit::GAME)), ("1500 255".to_string(), 0));
        assert_eq!(ids(Some(SirenLimit::LARGEST)), ("255".to_string(), 0));
    }

    #[test]
    fn groups_are_checked_and_repaired_apart() {
        let t = scratch("groups");
        for g in ["x", "y"] {
            std::fs::create_dir_all(t.0.join(g).join("car")).unwrap();
            std::fs::write(t.0.join(g).join("car/dlclist.xml"), LIST).unwrap();
            std::fs::write(t.0.join(g).join("car/dlc.rpf"), b"RPF7").unwrap();
        }
        // both groups show the same file name: `car/dlclist.xml`
        let groups = [group("one", &t.0.join("x/car")), group("two", &t.0.join("y/car"))];
        let f = check_groups(&groups, None, &Control::default()).unwrap().unwrap();
        let fixable: Vec<&Row> = f.rows.iter().filter(|r| r.finding.fixable).collect();
        assert_eq!(fixable.len(), 4);
        assert_eq!(f.not_read, [(2, f.not_read[0].1.clone(), "car/dlc.rpf".to_string())], "one line per reason");
        assert_eq!(f.disk[&(1, "car/dlclist.xml".to_string())], t.0.join("y/car/dlclist.xml"));

        // one finding of the second group: only its file is planned
        let r = fixable.iter().find(|r| r.group == 1).unwrap();
        let p = plan_groups(&groups, Some((1, r.finding.clone())), "t".into(), None, &Control::default()).unwrap().unwrap();
        let planned: Vec<&PathBuf> = p.plans.iter().flat_map(|p| &p.files).map(|f| f.disk.as_ref().unwrap()).collect();
        assert_eq!(planned, [&t.0.join("y/car/dlclist.xml")]);
        assert!(p.lines.iter().any(|l| l.0 == '-') && !p.in_game);
        let Msg::Applied(done, None) = apply_plans(&p.plans) else { panic!() };
        assert_eq!(std::fs::read_to_string(t.0.join("x/car/dlclist.xml")).unwrap(), LIST, "the other group is untouched");
        assert_ne!(std::fs::read_to_string(t.0.join("y/car/dlclist.xml")).unwrap(), LIST);
        // the same finding again: gone, and said so
        assert!(plan_groups(&groups, Some((1, r.finding.clone())), "t".into(), None, &Control::default()).err().unwrap().contains("Check again"));
        assert_eq!(v::undo_fixes(&done.saved).restored.len(), 1);
        assert_eq!(std::fs::read_to_string(t.0.join("y/car/dlclist.xml")).unwrap(), LIST);
        // next to the game's exe the preview says so, on the system the game runs on
        std::fs::write(t.0.join("GTA5.exe"), b"").unwrap();
        assert!(plan_groups(&groups, None, "t".into(), None, &Control::default()).unwrap().unwrap().in_game == upfit_export::game::INSTALLED_GAME);
    }

    #[test]
    fn the_list_groups_by_file_and_filters() {
        let t = scratch("list");
        std::fs::create_dir_all(t.0.join("p")).unwrap();
        std::fs::write(t.0.join("p/dlclist.xml"), LIST).unwrap();
        std::fs::write(t.0.join("p/handling.meta"), "<CHandlingDataMgr><HandlingData><Item></HandlingData></CHandlingDataMgr>").unwrap();
        let f = check_groups(&[group("", &t.0.join("p"))], None, &Control::default()).unwrap().unwrap();
        let all = build_lines(&f, "", [false; 3]);
        assert_eq!(all.iter().filter(|l| matches!(l, Line::Finding(_))).count(), f.rows.len());
        let heads: Vec<_> = all.iter().filter_map(|l| if let Line::File { file, counts, .. } = l { Some((file.as_str(), counts.iter().sum::<usize>())) } else { None }).collect();
        assert_eq!(heads.iter().map(|h| h.0).collect::<Vec<_>>(), ["p/dlclist.xml", "p/handling.meta"]);
        assert_eq!(heads.iter().map(|h| h.1).sum::<usize>(), f.rows.len(), "the counts of the files add up");
        // hidden levels and words that match nothing leave no empty file headings
        assert!(build_lines(&f, "", [true; 3]).is_empty());
        assert!(build_lines(&f, "no such words", [false; 3]).is_empty());
        let some = build_lines(&f, "HANDLING tag", [false; 3]);
        assert!(!some.is_empty() && some.len() < all.len(), "every word has to match, in any case");
        let no_errors = build_lines(&f, "", [true, false, false]);
        assert!(no_errors.iter().all(|l| !matches!(l, Line::Finding(i) if f.rows[*i].finding.severity == Severity::Error)));
        assert!(no_errors.len() < all.len());
    }

    #[test]
    fn the_report_has_every_group_and_never_replaces_a_folder() {
        let t = scratch("report");
        for g in ["x", "y"] {
            std::fs::create_dir_all(t.0.join(g)).unwrap();
            std::fs::write(t.0.join(g).join("dlclist.xml"), LIST).unwrap();
        }
        let f = check_groups(&[group("one", &t.0.join("x")), group("two", &t.0.join("y"))], None, &Control::default()).unwrap().unwrap();
        assert!(f.text.contains("== one ==") && f.text.contains("== two ==") && f.text.contains("dlclist.xml"), "{}", f.text);
        assert!(f.text.contains("Upfit can repair this") && !f.text.contains("--fix"));
        let p = t.0.join("r.txt");
        write_report(&p, &f.text).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), f.text);
        assert!(write_report(&t.0.join("x"), "t").unwrap_err().contains("folder"));
    }

    /// What the button shows for a made-up game folder: too many cars in lml, few enough,
    /// a raised limit, and packs whose archives are closed.
    #[test]
    fn the_game_folder_is_checked_for_too_many_cars() {
        let t = scratch("game");
        let game = t.0.join("Grand Theft Auto V");
        let lml = game.join("lml");
        std::fs::create_dir_all(&lml).unwrap();
        std::fs::write(game.join("GTA5.exe"), b"").unwrap();
        let mods = |off: &str| {
            let list: String = (1..=4).map(|i| format!("<Mod folder=\"car{i}\"><Enabled>{}</Enabled></Mod>", format!("car{i}") != off)).collect();
            std::fs::write(lml.join("mods.xml"), format!("<ModsManager><Mods>{list}</Mods></ModsManager>")).unwrap();
        };
        for i in 1..=4 {
            let d = lml.join(format!("car{i}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("install.xml"), "<EasyInstall><Name>x</Name></EasyInstall>").unwrap();
            std::fs::write(d.join("vehicles.meta"), format!("<CVehicleModelInfo__InitDataList><InitDatas><Item><modelName>upfit{i}</modelName></Item></InitDatas></CVehicleModelInfo__InitDataList>")).unwrap();
        }
        let look = || {
            let f = check_groups(&[group("", &game)], None, &Control::default()).unwrap().unwrap();
            let hit: Vec<Severity> = f.rows.iter().filter(|r| r.finding.check == ADDON_CARS).map(|r| r.finding.severity).collect();
            (hit, game_note(&f))
        };
        mods("");
        let (hit, note) = look();
        assert_eq!(hit, [Severity::Warning]);
        assert!(note.starts_with("See the finding") && note.contains("does not count the cars inside a pack"), "{note}");
        mods("car4");
        let (hit, note) = look();
        assert!(hit.is_empty() && note.contains("saw no more than"), "{note}");
        // an update.rpf of a mod folder can hold a bigger gameconfig.xml: a note, no warning
        mods("");
        std::fs::create_dir_all(game.join("mods/update")).unwrap();
        std::fs::write(game.join("mods/update/update.rpf"), b"").unwrap();
        assert_eq!(look().0, [Severity::Info]);
        // a package that raises the limit: no finding, and the line says why
        let d = lml.join("car1");
        std::fs::write(d.join("install.xml"), "<EasyInstall><Name>x</Name><GamePath>update:/common/data/gameconfig.xml</GamePath></EasyInstall>").unwrap();
        std::fs::write(d.join("gameconfig.xml"), "<fwAllConfigs><ConfigArray><Item><Config type=\"CGameConfig\"><ConfigModelInfo><MaxExtraVehicleModelInfos value=\"2000\"/></ConfigModelInfo></Config></Item></ConfigArray></fwAllConfigs>").unwrap();
        let (hit, note) = look();
        assert!(hit.is_empty() && note.starts_with("Add-on cars: ") && note.contains("changes gameconfig.xml"), "{note}");

        // the folder of the Export tab first; one without the game is not used
        assert_eq!(game_folder(&game, || None), Some(game.clone()));
        assert_eq!(game_folder(&t.0, || Some(game.clone())), Some(game.clone()));
        assert_eq!(game_folder(Path::new(""), || None), None);
    }

    #[test]
    fn long_paths_keep_their_end() {
        assert_eq!(tail("a/b/carcols.meta", 40), "a/b/carcols.meta");
        assert_eq!(tail("resources/[cars]/police/carcols.meta", 12), "…carcols.meta");
        assert_eq!(count(1, 0), "1 error");
        assert_eq!(count(0, 2), "0 notes");
    }
}
