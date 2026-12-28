//! Everything of a scriptable add-on (host API v2) that the user sees.
//!
//! * One dock tab per add-on that declares a panel: a generic renderer for the declarative widget
//!   tree ([`widgets_ui`]); every change goes back to the script as an event, and the tree is
//!   asked for again after each event and whenever the document revision or the selection moved
//!   (never per frame). Dialogs / wizards use the same renderer in a modal.
//! * Commands in the Tools menu, the view and tree right-click menus and the Modify panel.
//! * Pick mode, overlays and per-node tint / hide / ghost through the same draw-state hooks and
//!   screen projection the mod kit preview uses.
//! * Findings for the Preflight CHECKS list.
//! * The one-time consent for add-ons that change the model.
//!
//! Scripts run on a worker ([`crate::addon_host`]); this file only sends requests and applies
//! answers. While an add-on is off, its [`Tool`] does not exist, so nothing of it can show.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use serde_json::{json, Value};
use upfit_export::checks::{CheckFinding, Finding, FindingTargets, Severity as CheckSeverity, TargetNode};
use upfit_scene::Scene;
use upfit_sdk::{AddonFinding, Capability, CommandPlace, CommandSpec, LabelStyle, NodeFilter, Overlay, PanelKind, PanelTree, PickKind, PickRequest, Severity, UiEvent, ViewportRequest, Widget};

use crate::addon_forms as forms;
use crate::addon_host::{self as host, Ask, Info, Snapshot, Worker};
use crate::app::{State, Tab};
use crate::theme::{ACCENT, BG_INPUT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::ui_script::probe;

/// Typing / dragging is sent to the script this long after the last change (or on focus loss).
const QUIET: Duration = Duration::from_millis(350);
/// A call that takes longer than this shows "working…" and greys the panel.
const SLOW: Duration = Duration::from_millis(150);

type Key = (u64, u64);
/// Edited widget values the add-on has not confirmed with a new tree yet.
type Values = BTreeMap<String, Value>;

/// One panel or dialog of an add-on.
#[derive(Default)]
struct PanelUi {
    tree: Option<PanelTree>,
    /// document revision + selection the tree is for
    key: Option<Key>,
    values: Values,
    view: ViewportRequest,
    /// place of each overlay (document space)
    places: Vec<[Option<[f32; 3]>; 2]>,
}

/// A typed / dragged value waiting for the quiet period.
struct Pending {
    panel: String,
    id: String,
    value: Value,
    at: Instant,
    /// the view shows this value already (see [`LIVE`])
    previewed: bool,
}

/// Add-ons whose marks in the 3D view follow a number while it is dragged: the two wizards, which draw an outline
/// from it. The script is only asked what it would draw ([`Ask::Preview`]). The value itself is sent once, when the
/// drag ends, as before.
const LIVE: [&str; 2] = ["wizard_drawer", "wizard_lightbar"];

pub struct Tool {
    pub id: String,
    pub name: String,
    pub slot: u16,
    /// installed version this tool was started from (a re-install restarts it)
    version: String,
    worker: Worker,
    pub info: Option<Info>,
    /// the dock tab is open
    pub open: bool,
    /// dock panel shown in the tab (an add-on may declare several)
    dock: String,
    pub dialog: Option<String>,
    panels: BTreeMap<String, PanelUi>,
    pub error: Option<host::Failure>,
    messages: Vec<(Severity, String)>,
    pending: Option<Pending>,
    /// a cancelled pick the script keeps asking for: ignored until it stops asking
    ignore_pick: Option<(String, String)>,
    queue: VecDeque<Ask>,
    findings: Vec<AddonFinding>,
    find_key: Option<u64>,
    find_error: Option<host::Failure>,
    pub calls: u32,
    last_ms: f64,
    /// previews of a dragged value shown so far, and the time the last one took
    previews: (u32, f64),
}

impl Tool {
    /// Panels on screen: the dock tab's and the dialog.
    fn visible(&self) -> Vec<String> {
        let mut v = vec![];
        if self.open && !self.dock.is_empty() {
            v.push(self.dock.clone());
        }
        v.extend(self.dialog.clone());
        v
    }
    /// What the open panels ask the viewport for (nothing once they are closed).
    fn views(&self) -> impl Iterator<Item = &ViewportRequest> {
        self.shown().map(|p| &p.view)
    }
    fn shown(&self) -> impl Iterator<Item = &PanelUi> {
        let dock = Some(&self.dock).filter(|_| self.open);
        dock.into_iter().chain(self.dialog.iter()).filter_map(|p| self.panels.get(p))
    }
    fn dock_panels(&self) -> Vec<(String, String)> {
        self.info.iter().flat_map(|i| &i.panels).filter(|p| p.kind == PanelKind::Dock).map(|p| (p.id.clone(), p.title.clone())).collect()
    }
    fn has_dock(&self) -> bool {
        self.info.iter().flat_map(|i| &i.panels).any(|p| p.kind == PanelKind::Dock)
    }
    fn is_dialog(&self, panel: &str) -> bool {
        self.info.iter().flat_map(|i| &i.panels).any(|p| p.id == panel && p.kind == PanelKind::Dialog)
    }
    fn title(&self, panel: &str) -> String {
        let own = self.panels.get(panel).and_then(|p| p.tree.as_ref()).and_then(|t| t.title.clone());
        own.or_else(|| self.info.iter().flat_map(|i| &i.panels).find(|p| p.id == panel).map(|p| p.title.clone())).unwrap_or_else(|| self.name.clone())
    }
    fn flush(&mut self) {
        if let Some(p) = self.pending.take() {
            self.queue.push_back(Ask::Event(p.panel, UiEvent::Changed { id: p.id, value: p.value }));
        }
    }
    /// The next preview of a value that is being dragged. One is asked for at a time, and only for a value that was not
    /// shown yet: a slow script gives fewer steps, never a queue. Only numbers move an outline (a colour is not seen in it).
    fn preview(&mut self) -> Option<Ask> {
        let p = self.pending.as_mut().filter(|p| !p.previewed && p.value.is_number())?;
        if !LIVE.contains(&self.id.as_str()) || self.panels.get(&p.panel).is_none_or(|u| u.view.overlays.is_empty()) {
            return None;
        }
        p.previewed = true;
        Some(Ask::Preview { panel: p.panel.clone(), id: p.id.clone(), value: p.value.clone() })
    }
    fn show(&mut self, panel: &str) {
        if self.is_dialog(panel) {
            self.dialog = Some(panel.to_string());
        } else {
            self.dock = panel.to_string();
            self.open = true;
        }
        self.panels.insert(panel.to_string(), PanelUi::default());
        self.queue.push_back(Ask::Open(panel.to_string()));
    }
    /// Close a panel: its marks, overrides and pick go with it.
    fn hide(&mut self, panel: &str) {
        self.flush();
        if self.dialog.as_deref() == Some(panel) {
            self.dialog = None;
        } else if self.open && self.dock == panel {
            self.open = false;
        } else {
            return;
        }
        self.panels.remove(panel);
        self.queue.push_back(Ask::Close(panel.to_string()));
    }
    fn clear_views(&mut self) {
        self.panels.values_mut().for_each(|p| p.view = ViewportRequest::default());
    }
}

struct ArgsDlg {
    addon: String,
    cmd: CommandSpec,
    form: upfit_sdk::FormSpec,
    node: Option<usize>,
    data: Value,
}

/// A message card at the bottom of the window.
struct Note {
    severity: Severity,
    title: String,
    text: String,
    /// Lua's call stack, folded away
    details: Option<String>,
}

impl Note {
    fn new(severity: Severity, title: impl Into<String>, text: impl Into<String>) -> Option<Note> {
        Some(Note { severity, title: title.into(), text: text.into(), details: None })
    }
}

/// Result line of the last "Fix all", shown in Preflight until the model changes again.
struct FixDone {
    addon: String,
    count: host::FixCount,
    rev: u64,
}

#[derive(Default)]
pub struct ToolsUi {
    fix_done: Option<FixDone>,
    pub tools: BTreeMap<String, Tool>,
    /// add-on id of each tab slot (never shrinks, so a slot keeps its meaning)
    slots: Vec<String>,
    doc_key: Option<u64>,
    snap: Option<(u64, Arc<Scene>, Arc<Vec<String>>)>,
    /// texture bytes for the scripts, whose documents come without them (only changes are copied)
    book: upfit_addons::TextureBook,
    /// error / message card of a command that has no open panel to show it
    notice: Option<Note>,
    args: Option<ArgsDlg>,
    /// add-on waiting for the "can change your model" answer (true = asked by the project switch)
    pub consent: Option<(String, bool)>,
    pub consents_shown: u32,
    /// the Preflight checks list was drawn since the last tick
    pub want_findings: bool,
    pub last_pick: String,
    root_checked: bool,
    pub log: Vec<String>,
}

fn doc(st: &State) -> Option<&Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

fn doc_key(st: &State) -> u64 {
    st.scene.as_ref().map(|s| s.load_ms.to_bits()).unwrap_or(0)
}

fn rev(st: &State) -> u64 {
    st.history.revision ^ doc_key(st)
}

fn sel_ids(st: &State) -> Vec<usize> {
    let n = doc(st).map(|d| d.nodes.len()).unwrap_or(0);
    crate::view_menu::targets(st).into_iter().filter(|&i| i < n).collect()
}

/// The faces scripts get from `selected_faces()`: only at Polygon / Element level, and of one part
/// (the host API takes one): the selected part, else the first one with faces.
fn face_sel(st: &State) -> Option<(usize, &BTreeSet<u32>)> {
    use crate::selection::SelectMode as M;
    if !matches!(st.selection.mode, M::Polygon | M::Element) {
        return None;
    }
    let f = &st.selection.faces;
    let of = |n: usize| f.get(&n).filter(|s| !s.is_empty()).map(|s| (n, s));
    st.selected.and_then(of).or_else(|| f.keys().find_map(|&n| of(n)))
}

fn key(st: &State) -> Key {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    sel_ids(st).hash(&mut h);
    if let Some((n, f)) = face_sel(st) {
        (n, f.len(), f.iter().fold(0u64, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64 + 1))).hash(&mut h);
    }
    (rev(st), h.finish())
}

fn snapshot(st: &mut State) -> Option<Snapshot> {
    let r = rev(st);
    if st.tools.snap.as_ref().is_none_or(|s| s.0 != r) {
        let d = doc(st)?;
        let names = Arc::new(d.nodes.iter().map(|n| n.name.clone()).collect());
        let scene = Arc::new(d.clone_without_textures());
        let book = st.tools.book.update(d);
        st.tools.book = book;
        st.tools.snap = Some((r, scene, names));
    }
    let scene = st.tools.snap.as_ref()?.1.clone();
    let hidden = st.hidden.iter().enumerate().filter(|(_, h)| **h).map(|(i, _)| i).collect();
    let faces = face_sel(st).map(|(n, f)| (n, f.iter().copied().collect()));
    Some(Snapshot { scene, selection: sel_ids(st), hidden, faces, textures: st.tools.book.clone(), rev: r })
}

pub fn take_log(st: &mut State) -> Vec<String> {
    std::mem::take(&mut st.tools.log)
}

// ------------------------------------------------------------------------------- life cycle

/// The built-in add-ons have checks and commands too, so the manager is read with the first model, whether
/// or not the user has a folder with add-ons. Reading creates nothing.
fn open_manager(st: &mut State) {
    if st.tools.root_checked || st.addons.mgr.is_some() {
        return;
    }
    st.tools.root_checked = true;
    let scripted = !st.args.ui_script.is_empty() || st.args.window_shot.is_some() || st.args.screenshot.is_some();
    // as with the other settings: a scripted run reads the user's folder only when it was given one of its own
    if scripted && st.args.addon_root.is_none() && std::env::var_os("UPFIT_CONFIG_DIR").is_none() {
        return;
    }
    crate::addons_ui::ensure_manager(st);
}

fn start(st: &State, id: &str, slot: u16, ctx: &egui::Context) -> Option<Tool> {
    let m = st.addons.mgr.as_ref()?;
    let a = m.get(id)?;
    let worker = Worker::start(m.files(id).ok()?, m.limits(), m.edit_allowed(id), ctx.clone());
    Some(Tool {
        id: id.to_string(),
        name: a.manifest.name.clone(),
        slot,
        version: a.manifest.version.clone(),
        worker,
        info: None,
        open: false,
        dock: String::new(),
        dialog: None,
        panels: BTreeMap::new(),
        error: None,
        messages: vec![],
        pending: None,
        ignore_pick: None,
        queue: VecDeque::from([Ask::Load]),
        findings: vec![],
        find_key: None,
        find_error: None,
        calls: 0,
        last_ms: 0.0,
        previews: (0, 0.0),
    })
}

fn slot_of(st: &mut State, id: &str) -> u16 {
    match st.tools.slots.iter().position(|s| s == id) {
        Some(i) => i as u16,
        None => {
            st.tools.slots.push(id.to_string());
            (st.tools.slots.len() - 1) as u16
        }
    }
}

fn drop_all(st: &mut State) {
    for id in std::mem::take(&mut st.tools.tools).into_keys() {
        let _ = upfit_export::checks::unregister_external(&id);
    }
    st.checks.dirty = true;
    st.draws_dirty = true;
    st.viewport_dirty = true;
}

/// A re-install / rescan: every script starts again from the files on disk.
pub fn restart_all(st: &mut State) {
    let open: BTreeSet<String> = st.tools.tools.values().filter(|t| t.open).map(|t| t.id.clone()).collect();
    drop_all(st);
    if let Some(ctx) = st.modify_ctx() {
        sync(st, &ctx);
    }
    for t in st.tools.tools.values_mut() {
        t.open = open.contains(&t.id);
    }
}

/// Start the add-ons that are on, drop the ones that are off. Dropping a [`Tool`] removes its
/// tab, menu items, overlays, pick mode, dialog and findings at once; the document is not touched.
fn sync(st: &mut State, ctx: &egui::Context) {
    let want: Vec<(String, String)> = match (&st.addons.mgr, doc(st)) {
        (Some(m), Some(d)) => m.enabled_for(d).into_iter().filter(|a| is_tool(a) && !needs_consent(st, a)).map(|a| (a.id().to_string(), a.manifest.version.clone())).collect(),
        _ => vec![],
    };
    let gone: Vec<String> = st.tools.tools.values().filter(|t| !want.iter().any(|w| w.0 == t.id && w.1 == t.version)).map(|t| t.id.clone()).collect();
    for id in gone {
        st.tools.tools.remove(&id);
        let _ = upfit_export::checks::unregister_external(&id);
        st.tools.log.push(format!("{id}: off (tab, commands, overlays, findings removed)"));
        if st.tools.args.as_ref().is_some_and(|a| a.addon == id) {
            st.tools.args = None;
        }
        st.checks.dirty = true;
        st.draws_dirty = true;
        st.viewport_dirty = true;
    }
    for (id, _) in want {
        if !st.tools.tools.contains_key(&id) {
            let slot = slot_of(st, &id);
            if let Some(t) = start(st, &id, slot, ctx) {
                st.tools.tools.insert(id, t);
            }
        }
    }
}

/// An add-on that changes models and was never allowed to (copied into the folder by hand, or
/// replaced by another version) is off, not half on: nothing of it runs until the user says yes.
fn hold_unallowed(st: &mut State) {
    let Some(m) = st.addons.mgr.as_mut() else { return };
    let ids: Vec<String> = m.list().iter().filter(|a| a.enabled && m.needs_edit_consent(a.id())).map(|a| a.id().to_string()).collect();
    for id in ids {
        match m.set_enabled(&id, false) {
            Ok(()) => st.tools.log.push(format!("{id}: off until it is allowed to change the model")),
            Err(e) => st.tools.log.push(format!("{id}: {e}")),
        }
        st.addons.loaded_for = None;
    }
}

/// Every frame: follow the switches, take answers, send the next request.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    if st.tools.consent.is_none() {
        hold_unallowed(st);
    }
    if doc(st).is_none() {
        if !st.tools.tools.is_empty() {
            drop_all(st);
        }
        st.tools.args = None;
        st.tools.snap = None;
        return;
    }
    open_manager(st);
    let dk = doc_key(st);
    if st.tools.doc_key != Some(dk) {
        // another document: scripts start fresh, nothing they showed or remembered carries over
        st.tools.doc_key = Some(dk);
        st.tools.snap = None;
        st.tools.args = None;
        restart_all(st);
    }
    sync(st, ctx);
    // a tool of the app was armed meanwhile: it owns the clicks from now on
    if picking(st).is_some() && crate::view_menu::other_tool_active(st) {
        cancel_pick(st, "another tool was started");
    }
    let ids: Vec<String> = st.tools.tools.keys().cloned().collect();
    for id in &ids {
        while let Some(r) = st.tools.tools.get_mut(id).and_then(|t| t.worker.poll()) {
            take_reply(st, id, r);
        }
    }
    let now = Instant::now();
    let (down, typing) = (ctx.input(|i| i.pointer.any_down()), ctx.egui_wants_keyboard_input());
    let k = key(st);
    let want_findings = std::mem::take(&mut st.tools.want_findings);
    for id in &ids {
        let Some(t) = st.tools.tools.get_mut(id) else { continue };
        if let Some(p) = &t.pending {
            if !down && (now.duration_since(p.at) > QUIET || !typing) {
                t.flush();
            } else {
                ctx.request_repaint_after(QUIET);
            }
        }
        if t.worker.inflight.is_some() {
            ctx.request_repaint_after(SLOW);
            continue;
        }
        let has_checks = t.info.as_ref().is_some_and(|i| !i.checks.is_empty());
        let next = if let Some(a) = t.queue.pop_front() {
            a
        } else if let Some(a) = down.then(|| t.preview()).flatten() {
            a
        } else if t.info.is_none() || t.error.is_some() || t.pending.is_some() || down {
            continue;
        } else if let Some(p) = t.visible().into_iter().find(|p| t.panels.get(p).is_none_or(|x| x.key != Some(k))) {
            let u = t.panels.entry(p.clone()).or_default();
            u.key = Some(k);
            Ask::Show(p)
        } else if want_findings && has_checks && t.find_key != Some(k.0) {
            t.find_key = Some(k.0);
            Ask::Findings
        } else {
            continue;
        };
        send(st, id, next);
    }
}

fn send(st: &mut State, id: &str, a: Ask) {
    let Some(s) = snapshot(st) else { return };
    if let Some(t) = st.tools.tools.get_mut(id) {
        t.calls += !matches!(a, Ask::Preview { .. }) as u32;
        t.worker.send(a, s);
    }
}

fn sev_name(s: Severity) -> &'static str {
    match s {
        Severity::Info => "info",
        Severity::Warning => "warning",
        Severity::Error => "error",
    }
}

fn take_reply(st: &mut State, id: &str, r: host::Reply) {
    let now_rev = rev(st);
    let Some(t) = st.tools.tools.get_mut(id) else { return };
    if let Ask::Preview { panel, .. } = &r.ask {
        // no answer: the outline stays where it is, and the end of the drag says what is wrong
        if let (Some(u), Ok(host::Answer { preview: Some((view, places)), .. })) = (t.panels.get_mut(panel), r.result) {
            t.previews = (t.previews.0 + 1, r.ms);
            u.view.overlays = view.overlays;
            u.places = places;
            if u.view.display != view.display {
                u.view.display = view.display;
                st.draws_dirty = true;
                st.viewport_dirty = true;
            }
        }
        return;
    }
    t.last_ms = r.ms;
    let name = t.name.clone();
    st.tools.log.push(format!("{id}: {} {:.1} ms{}", r.ask.what(), r.ms, r.result.as_ref().err().map(|e| format!(" - error: {}", e.text)).unwrap_or_default()));
    let is_action = matches!(r.ask, Ask::Open(_) | Ask::Close(_) | Ask::Event(..) | Ask::Command { .. } | Ask::Fix { .. });
    if is_action {
        // the script's own state may have changed: ask for the open panels again
        t.panels.values_mut().for_each(|p| p.key = None);
        t.messages.clear();
    }
    let o = match r.result {
        Ok(o) => o,
        Err(e) => {
            failed(st, id, &name, &r.ask, e);
            return;
        }
    };
    if let Some(i) = o.info {
        let _ = upfit_export::checks::unregister_external(id);
        if let Err(e) = upfit_export::checks::register_external(id, i.checks.clone()) {
            t.find_error = Some(host::Failure { text: e, ..Default::default() });
        }
        t.info = Some(i);
        if !t.dock_panels().iter().any(|p| p.0 == t.dock) {
            t.dock = t.dock_panels().first().map(|p| p.0.clone()).unwrap_or_default();
        }
        // a restarted add-on gets its open tab back
        if std::mem::take(&mut t.open) && t.has_dock() {
            t.show(&t.dock.clone());
        }
        st.checks.dirty = true;
    }
    if let Some(f) = o.findings {
        t.findings = f;
        t.find_error = None;
        st.checks.dirty = true;
    }
    if let Some(host::Shown { panel, tree, mut view, places }) = o.shown {
        // a cancelled pick stays cancelled until the script stops asking for it
        let asks = view.pick.as_ref().map(|p| (panel.clone(), p.id.clone()));
        if t.ignore_pick.is_some() && t.ignore_pick == asks {
            view.pick = None;
        } else if t.ignore_pick.as_ref().is_some_and(|i| i.0 == panel) {
            t.ignore_pick = None;
        }
        let typing = t.pending.as_ref().filter(|p| p.panel == panel).map(|p| p.id.clone());
        if let Some(u) = t.panels.get_mut(&panel) {
            u.values.retain(|k, _| Some(k) == typing.as_ref());
            u.tree = Some(tree);
            if u.places != places {
                u.places = places;
                st.viewport_dirty = true;
            }
            if u.view != view {
                u.view = view;
                st.draws_dirty = true;
                st.viewport_dirty = true;
            }
        }
    }
    let out = o.out;
    for p in &out.close {
        t.hide(p);
        st.draws_dirty = true;
        st.viewport_dirty = true;
    }
    for p in &out.open {
        t.show(p);
        if !t.is_dialog(p) {
            st.props_tab_request = Some(Tab::AddonPanel(t.slot));
        }
    }
    let shown_in_panel = t.open || t.dialog.is_some();
    let fix_all = o.fixed;
    if !out.messages.is_empty() {
        t.messages = out.messages.iter().map(|m| (m.severity, m.text.clone())).collect();
        let worst = out.messages.iter().map(|m| m.severity).max().unwrap_or(Severity::Info);
        let text = out.messages.iter().map(|m| m.text.clone()).collect::<Vec<_>>().join("\n");
        st.status = format!("{name}: {}", text.lines().next().unwrap_or_default());
        if !shown_in_panel && worst != Severity::Info {
            st.tools.notice = Note::new(worst, name.clone(), text);
        }
    }
    let silent = fix_all.is_none();
    if let Some(e) = out.edit {
        if r.rev != now_rev {
            // the edit was made for a model that no longer exists
            let m = "The model changed while the add-on was working, so nothing was changed. Try again.";
            st.status = format!("{name}: {m}");
            st.tools.notice = Note::new(Severity::Warning, name, m);
            return;
        }
        let label = e.label();
        if st.apply_edit(e, None) {
            st.status = if out.messages.is_empty() { format!("{label} (one undo step)") } else { st.status.clone() };
            st.recompute_masks();
        } else {
            let why = st.status.clone();
            st.tools.notice = Note::new(Severity::Error, name, format!("Nothing was changed. {why}"));
            return;
        }
    } else if matches!(r.ask, Ask::Command { .. } | Ask::Fix { .. }) && silent && out.messages.is_empty() && out.open.is_empty() && out.select.is_none() {
        st.status = format!("{name}: {} had nothing to change", r.ask.what());
    }
    if let Some(count) = fix_all {
        st.status = format!("{name}: {} (one undo step)", fix_text(&count));
        st.tools.fix_done = Some(FixDone { addon: name.clone(), count, rev: rev(st) });
    }
    if let Some(sel) = out.select {
        let n = doc(st).map(|d| d.nodes.len()).unwrap_or(0);
        let sel: Vec<usize> = sel.into_iter().filter(|&i| i < n).collect();
        st.selection.mode = crate::selection::SelectMode::Object;
        st.selection.clear();
        st.selection.nodes = sel.clone();
        st.select(sel.last().copied(), true);
        st.selection_changed();
    }
}

fn fix_text(c: &host::FixCount) -> String {
    let mut t = format!("{} fixed, {} skipped", c.fixed, c.failed.len());
    if c.timed_out {
        t += ", stopped after 10 seconds: press Fix all again for the rest";
    }
    t
}

/// Preflight: how the last "Fix all" of an add-on went.
pub fn fix_result(st: &mut State, ui: &mut egui::Ui) {
    let now = rev(st);
    let Some(f) = st.tools.fix_done.as_ref().filter(|f| f.rev == now) else { return };
    let bad = !f.count.failed.is_empty() || f.count.timed_out;
    let text = format!("Fix all, {}: {}. One undo step.", f.addon, fix_text(&f.count));
    let r = notice_card(ui, if bad { Severity::Warning } else { Severity::Info }, "", &text);
    probe("checks_fix_result", r);
    if !f.count.failed.is_empty() {
        details_ui(ui, "fix_result", "Skipped", &f.count.failed.join("\n"));
    }
    ui.add_space(3.0);
}

/// Text for the author of an add-on (Lua's call stack), folded away.
pub fn details_ui(ui: &mut egui::Ui, id: &str, title: &str, text: &str) {
    let r = egui::CollapsingHeader::new(RichText::new(title).size(crate::theme::pt(11.5)).color(TEXT_DIM())).id_salt(("addon_details", id)).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt(("addon_details_s", id)).max_height(140.0).auto_shrink([false, true]).show(ui, |ui| {
            let r = ui.add(egui::Label::new(RichText::new(text).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap().selectable(true));
            probe(&format!("details_text_{id}"), r.rect);
        });
    });
    probe(&format!("details_{id}"), r.header_response.rect);
}

/// A call failed: nothing was applied. A refused action or a failed command is a message; a
/// script error in the panel itself stops the panel until Reload.
fn failed(st: &mut State, id: &str, name: &str, ask: &Ask, e: host::Failure) {
    let Some(t) = st.tools.tools.get_mut(id) else { return };
    match ask {
        Ask::Findings => {
            t.findings.clear();
            t.find_error = Some(e);
            st.checks.dirty = true;
        }
        Ask::Close(_) => {}
        Ask::Command { .. } | Ask::Fix { .. } => {
            let what = ask.what();
            st.status = format!("{name}: {what} did not work, nothing was changed");
            st.tools.notice = Some(Note { severity: Severity::Error, title: format!("{name}: {what} did not work"), text: format!("Nothing was changed. {}", e.text), details: e.details });
        }
        Ask::Event(p, _) if e.refused => {
            if let Some(u) = t.panels.get_mut(p) {
                u.values.clear();
            }
            t.messages = vec![(Severity::Error, e.text.clone())];
            st.status = format!("{name}: {}", e.text);
        }
        _ => {
            t.clear_views();
            t.dialog = None;
            t.pending = None;
            t.queue.clear();
            if !t.open {
                st.tools.notice = Some(Note { severity: Severity::Error, title: format!("{name} stopped with an error"), text: e.text.clone(), details: e.details.clone() });
            }
            t.error = Some(e);
            st.draws_dirty = true;
            st.viewport_dirty = true;
        }
    }
}

/// Node numbers moved (a structural edit / undo): marks of the old numbering must not stay for
/// the frames until the script answers again.
pub fn after_doc_change(st: &mut State) {
    let n = doc(st).map(|d| d.nodes.len()).unwrap_or(0);
    let before = st.tools.snap.as_ref().map(|s| s.2.len());
    if before.is_some_and(|b| b != n) {
        for p in st.tools.tools.values_mut().flat_map(|t| t.panels.values_mut()) {
            p.view.overlays.clear();
            p.view.display.clear();
        }
        st.draws_dirty = true;
    }
}

/// An add-on with a v2 surface (everything else is the form host).
fn is_tool(a: &upfit_addons::AddonInfo) -> bool {
    !a.native && a.manifest.api_major() >= 2 && [Capability::Commands, Capability::Panel, Capability::Findings].iter().any(|c| a.manifest.has(*c))
}

pub fn has_panel(st: &State, id: &str) -> bool {
    st.tools.tools.get(id).is_some_and(|t| t.has_dock())
}

/// The add-on has something to show in the Add-ons tab (forms, files, preview states).
pub fn uses_forms(m: &upfit_sdk::Manifest) -> bool {
    [Capability::Forms, Capability::Export, Capability::Import, Capability::Preview, Capability::Actions, Capability::Validate].iter().any(|c| m.has(*c))
}

// ------------------------------------------------------------------------------- consent

/// A non-built-in add-on that changes the model and has not been allowed yet.
pub fn needs_consent(st: &State, a: &upfit_addons::AddonInfo) -> bool {
    st.addons.mgr.as_ref().is_some_and(|m| m.needs_edit_consent(a.id()))
}

/// Called before an add-on is switched on: true = the question is open, do not switch on yet.
pub fn ask_consent(st: &mut State, id: &str, project: bool) -> bool {
    let need = st.addons.mgr.as_ref().and_then(|m| m.get(id)).is_some_and(|a| a.is_ok() && needs_consent(st, a));
    if need {
        st.tools.consent = Some((id.to_string(), project));
        st.tools.consents_shown += 1;
        st.tools.log.push(format!("{id}: asked whether it may change the model"));
    }
    need
}

fn consent_window(st: &mut State, ctx: &egui::Context) {
    let Some((id, project)) = st.tools.consent.clone() else { return };
    let Some(a) = st.addons.mgr.as_ref().and_then(|m| m.get(&id)).cloned() else {
        st.tools.consent = None;
        return;
    };
    let (mut yes, mut no) = (false, false);
    egui::Modal::new(egui::Id::unique("addon_consent")).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.add(egui::Label::new(RichText::new(format!("Switch on \"{}\"?", a.manifest.name)).size(crate::theme::pt(15.0)).strong().color(crate::theme::STRONG())).wrap());
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new("This add-on can change your model. Every change is one undo step.").size(crate::theme::pt(12.5)).color(TEXT())).wrap());
        ui.add_space(4.0);
        let who = if a.manifest.authors.is_empty() { "an unknown author".to_string() } else { a.manifest.authors.join(", ") };
        ui.label(RichText::new(format!("Version {} by {who}. It asks for:", a.manifest.version)).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        capability_rows(ui, &a.manifest);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let b = ui.add(egui::Button::new(RichText::new("Allow").color(crate::theme::MAIN_TEXT())).fill(ACCENT()).min_size(Vec2::new(130.0, 26.0)));
            probe("consent_allow", b.rect);
            yes = b.clicked();
            let b = ui.add(egui::Button::new("Keep off").min_size(Vec2::new(130.0, 26.0)));
            probe("consent_keep_off", b.rect);
            no = b.clicked();
        });
    });
    no |= !yes && ctx.input_mut(|i| crate::keys::take(i, "cancel"));
    if yes || no {
        st.tools.consent = None;
        crate::addons_ui::finish_consent(st, &id, yes, project);
    }
}

/// The add-on's capabilities in plain words, one line each.
pub fn capability_rows(ui: &mut egui::Ui, m: &upfit_sdk::Manifest) {
    for c in &m.capabilities {
        let edits = matches!(c, Capability::SceneEdit | Capability::ExportScripts);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 14.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 2.5, if edits { ORANGE() } else { TEXT_DIM() });
            ui.add(egui::Label::new(RichText::new(c.describe()).size(crate::theme::pt(11.5)).color(if edits { ORANGE() } else { TEXT() })).wrap());
        });
    }
    if m.capabilities.is_empty() {
        ui.label(RichText::new("nothing").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
    }
}

// ------------------------------------------------------------------------------- widgets

/// What the renderer needs besides the tree.
struct Draw<'a> {
    addon: &'a str,
    panel: &'a str,
    values: &'a mut Values,
    pending: &'a mut Option<Pending>,
    out: Vec<UiEvent>,
    /// the document the tree was made for (node picker)
    doc: Option<&'a Scene>,
    selected: Option<usize>,
}

impl Draw<'_> {
    fn probe(&self, id: &str, r: Rect) {
        probe(&format!("aw_{}_{id}", self.addon), r);
    }
    /// What the user entered, else what the script gave.
    fn value(&self, id: &str, w: &Widget) -> Value {
        self.values.get(id).cloned().or_else(|| w.value()).unwrap_or(Value::Null)
    }
    /// A finished change (tick, choice): sent now.
    fn now(&mut self, id: &str, v: Value) {
        self.flush();
        self.values.insert(id.into(), v.clone());
        self.out.push(UiEvent::Changed { id: id.into(), value: v });
    }
    /// A change in progress (typing, dragging): sent when it pauses.
    fn later(&mut self, id: &str, v: Value) {
        if self.pending.as_ref().is_some_and(|p| p.id != id || p.panel != self.panel) {
            self.flush();
        }
        self.values.insert(id.into(), v.clone());
        *self.pending = Some(Pending { panel: self.panel.into(), id: id.into(), value: v, at: Instant::now(), previewed: false });
    }
    /// Unsent typing goes first, so a button sees what was typed before it.
    fn flush(&mut self) {
        if let Some(p) = self.pending.take() {
            self.out.push(UiEvent::Changed { id: p.id, value: p.value });
        }
    }
}

fn dim(t: impl Into<String>) -> RichText {
    RichText::new(t).size(crate::theme::pt(11.0)).color(TEXT_DIM())
}

fn sev_color(s: Severity) -> Color32 {
    match s {
        Severity::Info => ACCENT(),
        Severity::Warning => ORANGE(),
        Severity::Error => forms::RED(),
    }
}

fn notice_card(ui: &mut egui::Ui, s: Severity, title: &str, text: &str) -> Rect {
    let c = sev_color(s);
    egui::Frame::new()
        .fill(c.gamma_multiply(0.12))
        .stroke(Stroke::new(1.0, c.gamma_multiply(0.6)))
        .corner_radius(crate::theme::rad(5))
        .inner_margin(egui::Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !title.is_empty() {
                ui.add(egui::Label::new(RichText::new(title).size(crate::theme::pt(12.0)).strong().color(c)).wrap());
            }
            if !text.is_empty() {
                ui.add(egui::Label::new(RichText::new(text).size(crate::theme::pt(11.5)).color(TEXT())).wrap());
            }
        })
        .response
        .rect
}

/// Label column + widget column; in a row the label sits right before a compact widget.
fn field(ui: &mut egui::Ui, label: &str, help: &str, in_row: bool, f: impl FnOnce(&mut egui::Ui, f32)) {
    let lab = |ui: &mut egui::Ui| {
        if !label.is_empty() {
            let r = ui.add(egui::Label::new(RichText::new(label).size(crate::theme::pt(12.0)).color(TEXT())).truncate());
            if !help.is_empty() {
                r.on_hover_text(help);
            }
        }
    };
    if in_row {
        lab(ui);
        f(ui, 120.0);
        return;
    }
    let full = ui.available_width();
    if label.is_empty() {
        f(ui, full.min(420.0));
    } else if full < 260.0 {
        lab(ui);
        f(ui, full);
    } else {
        ui.horizontal(|ui| {
            let lw = (full * 0.34).clamp(90.0, 190.0);
            ui.allocate_ui_with_layout(Vec2::new(lw, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(lw);
                lab(ui);
            });
            let left = ui.available_width().min(420.0);
            f(ui, left);
        });
    }
}

fn tip(r: egui::Response, help: &str) -> egui::Response {
    if help.is_empty() {
        r
    } else {
        r.on_hover_text(help)
    }
}

fn unit_text(unit: &str) -> String {
    if unit.is_empty() {
        String::new()
    } else {
        format!(" {unit}")
    }
}

fn widgets_ui(ui: &mut egui::Ui, ws: &[Widget], d: &mut Draw, in_row: bool) {
    for (i, w) in ws.iter().enumerate() {
        ui.push_id((i, w.id()), |ui| {
            if w.enabled() {
                widget_ui(ui, w, d, in_row, i);
            } else {
                ui.add_enabled_ui(false, |ui| widget_ui(ui, w, d, in_row, i));
            }
        });
    }
}

fn widget_ui(ui: &mut egui::Ui, w: &Widget, d: &mut Draw, in_row: bool, index: usize) {
    match w {
        Widget::Label { text, style } => {
            let t = RichText::new(text).size(crate::theme::pt(12.0)).color(TEXT());
            let t = match style {
                LabelStyle::Normal => t,
                LabelStyle::Title => t.size(crate::theme::pt(14.0)).font(FontId::new(crate::theme::pt(14.0), crate::theme::bold())),
                LabelStyle::Strong => t.strong(),
                LabelStyle::Dim => t.color(TEXT_DIM()),
            };
            let l = egui::Label::new(t);
            ui.add(if in_row { l } else { l.wrap() });
        }
        Widget::Button { id, text, primary, help, .. } => {
            let mut b = egui::Button::new(RichText::new(text).size(crate::theme::pt(12.0)).color(if *primary { crate::theme::MAIN_TEXT() } else { TEXT() }));
            if *primary {
                b = b.fill(ACCENT());
            }
            let r = tip(ui.add(b), help);
            d.probe(id, r.rect);
            if r.clicked() {
                d.flush();
                d.out.push(UiEvent::Clicked { id: id.clone() });
            }
        }
        Widget::Text { id, label, placeholder, multiline, help, .. } => field(ui, label, help, in_row, |ui, width| {
            let mut s = d.value(id, w).as_str().unwrap_or_default().to_string();
            let te = if *multiline { egui::TextEdit::multiline(&mut s).desired_rows(3) } else { egui::TextEdit::singleline(&mut s) };
            let te = te.char_limit(upfit_sdk::limits::TEXT_VALUE / 4).hint_text(RichText::new(placeholder).color(TEXT_FAINT()));
            let r = ui.add_sized([width, if *multiline { 54.0 } else { 20.0 }], te);
            d.probe(id, r.rect);
            if r.changed() {
                d.later(id, json!(s));
            }
            if r.lost_focus() && d.pending.as_ref().is_some_and(|p| p.id == *id) {
                d.flush();
            }
        }),
        Widget::Number { id, label, min, max, step, integer, unit, help, .. } => field(ui, label, help, in_row, |ui, width| {
            let mut n = d.value(id, w).as_f64().unwrap_or(0.0);
            let st = step.unwrap_or(if *integer { 1.0 } else { 0.01 });
            let v = egui::DragValue::new(&mut n).speed(st * 0.5).range(min.unwrap_or(f64::MIN)..=max.unwrap_or(f64::MAX)).suffix(unit_text(unit));
            let v = if *integer { v.fixed_decimals(0) } else { v.max_decimals(4) };
            let r = tip(ui.add_sized([width.min(110.0), 20.0], v), help);
            d.probe(id, r.rect);
            if r.changed() {
                d.later(id, if *integer { json!(n.round() as i64) } else { json!(n) });
            }
        }),
        Widget::Slider { id, label, min, max, step, unit, help, .. } => field(ui, label, help, in_row, |ui, width| {
            let mut n = d.value(id, w).as_f64().unwrap_or(*min);
            ui.spacing_mut().slider_width = (width - 90.0).clamp(60.0, 260.0);
            let mut s = egui::Slider::new(&mut n, *min..=*max).max_decimals(3).suffix(unit_text(unit));
            if let Some(x) = step.filter(|x| *x > 0.0) {
                s = s.step_by(x);
            }
            let r = tip(ui.add(s), help);
            d.probe(id, r.rect);
            if r.changed() {
                d.later(id, json!(n));
            }
        }),
        Widget::Checkbox { id, label, help, .. } => {
            let mut b = d.value(id, w).as_bool().unwrap_or(false);
            let r = tip(ui.checkbox(&mut b, RichText::new(label).size(crate::theme::pt(12.0))), help);
            d.probe(id, r.rect);
            if r.changed() {
                d.now(id, json!(b));
            }
        }
        Widget::Dropdown { id, label, options, help, .. } => field(ui, label, help, in_row, |ui, width| {
            let cur = d.value(id, w).as_str().unwrap_or_default().to_string();
            let shown = options.iter().find(|o| o.value == cur).map(|o| o.label.clone()).unwrap_or_else(|| "choose…".into());
            let mut pick = None;
            let r = egui::ComboBox::from_id_salt("dd").width(width.min(240.0)).truncate().selected_text(shown).show_ui(ui, |ui| {
                for o in options {
                    let r = ui.selectable_label(o.value == cur, &o.label);
                    d.probe(&format!("{id}={}", o.value), r.rect);
                    if r.clicked() {
                        pick = Some(o.value.clone());
                    }
                }
            });
            d.probe(id, r.response.rect);
            if let Some(p) = pick.filter(|p| *p != cur) {
                d.now(id, json!(p));
            }
        }),
        Widget::List { id, label, items, multi, empty, .. } => {
            if !label.is_empty() {
                ui.label(dim(label));
            }
            let cur: Vec<String> = d.value(id, w).as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
            let mut pick = None;
            let r = egui::Frame::new().fill(BG_INPUT()).stroke(Stroke::new(1.0, BORDER())).corner_radius(crate::theme::rad(4)).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                ui.set_width(ui.available_width().min(560.0));
                if items.is_empty() {
                    ui.label(dim(if empty.is_empty() { "(empty)" } else { empty }));
                }
                egui::ScrollArea::vertical().id_salt("list").max_height(150.0).auto_shrink([false, true]).show_rows(ui, 18.0, items.len(), |ui, rows| {
                    for it in &items[rows] {
                        let on = cur.contains(&it.id);
                        let text = if it.detail.is_empty() { it.label.clone() } else { format!("{}   {}", it.label, it.detail) };
                        let r = ui.add(egui::Button::selectable(on, RichText::new(text).size(crate::theme::pt(11.5)).color(if on { crate::theme::STRONG() } else { TEXT() })).truncate().min_size(Vec2::new(ui.available_width(), 18.0)));
                        d.probe(&format!("{id}={}", it.id), r.rect);
                        if r.clicked() {
                            let mut v = if *multi { cur.clone() } else { vec![] };
                            if on {
                                v.retain(|x| *x != it.id);
                            } else {
                                v.push(it.id.clone());
                            }
                            pick = Some(v);
                        }
                    }
                });
            });
            d.probe(id, r.response.rect);
            if let Some(p) = pick {
                d.now(id, json!(p));
            }
        }
        Widget::NodePicker { id, label, filter, help, .. } => field(ui, label, help, in_row, |ui, width| {
            let Some(doc) = d.doc else { return };
            let cur = d.value(id, w).as_u64().map(|n| n as usize).filter(|&n| n < doc.nodes.len());
            let shown = cur.map(|n| doc.nodes[n].name.clone()).unwrap_or_else(|| "none".into());
            let mut pick: Option<Option<usize>> = None;
            let r = egui::ComboBox::from_id_salt("node").width((width - 100.0).clamp(80.0, 240.0)).truncate().height(300.0).selected_text(shown).show_ui(ui, |ui| {
                let key = ui.make_persistent_id("node_search");
                let mut q: String = ui.data_mut(|m| m.get_temp(key)).unwrap_or_default();
                if ui.add(egui::TextEdit::singleline(&mut q).hint_text("search…").desired_width(180.0)).changed() {
                    ui.data_mut(|m| m.insert_temp(key, q.clone()));
                }
                let q = q.to_lowercase();
                if ui.selectable_label(cur.is_none(), "none").clicked() {
                    pick = Some(None);
                }
                let hits = doc.nodes.iter().enumerate().filter(|(i, n)| node_ok(filter, doc, *i) && n.name.to_lowercase().contains(&q));
                for (i, n) in hits.take(200) {
                    let r = ui.selectable_label(cur == Some(i), &n.name);
                    d.probe(&format!("{id}={}", n.name), r.rect);
                    if r.clicked() {
                        pick = Some(Some(i));
                    }
                }
            });
            d.probe(id, r.response.rect);
            let sel = d.selected.filter(|&i| node_ok(filter, doc, i));
            let b = ui.add_enabled(sel.is_some(), egui::Button::new(RichText::new("use selected").size(crate::theme::pt(11.0))).small());
            d.probe(&format!("{id}_sel"), b.rect);
            if b.on_hover_text("Take the part that is selected in the scene").clicked() {
                pick = Some(sel);
            }
            if let Some(p) = pick.filter(|p| *p != cur) {
                d.now(id, p.map(|n| json!(n)).unwrap_or(Value::Null));
            }
        }),
        Widget::Color { id, label, help, .. } => field(ui, label, help, in_row, |ui, _| {
            let mut c = d.value(id, w).as_str().and_then(forms::parse_hex).unwrap_or([255, 255, 255]);
            let r = tip(ui.color_edit_button_srgb(&mut c), help);
            d.probe(id, r.rect);
            if r.changed() {
                d.later(id, json!(forms::hex(c)));
            }
            ui.label(RichText::new(forms::hex(c)).monospace().size(crate::theme::pt(11.0)).color(TEXT_DIM()));
        }),
        Widget::Group { title, collapsed, children } => {
            let r = egui::CollapsingHeader::new(RichText::new(title).size(crate::theme::pt(12.0)).strong().color(TEXT())).id_salt(("grp", index)).default_open(!collapsed).show(ui, |ui| widgets_ui(ui, children, d, false));
            d.probe(&format!("group_{index}"), r.header_response.rect);
        }
        Widget::Row { children } => {
            ui.horizontal_wrapped(|ui| widgets_ui(ui, children, d, true));
        }
        Widget::Separator => {
            ui.separator();
        }
        Widget::Progress { value, text } => {
            let f = (*value as f32).clamp(0.0, 1.0);
            let t = if text.is_empty() { format!("{:.0} %", f * 100.0) } else { text.clone() };
            let r = ui.add(egui::ProgressBar::new(f).desired_width(ui.available_width().min(420.0)).desired_height(16.0).fill(ACCENT()).text(RichText::new(t).size(crate::theme::pt(10.5))));
            d.probe(&format!("progress_{index}"), r.rect);
        }
        Widget::Notice { text, severity } => {
            let r = notice_card(ui, *severity, "", text);
            d.probe(&format!("notice_{index}"), r);
        }
    }
}

/// The host API's kind name of a node.
fn kind_name(n: &upfit_scene::Node) -> &'static str {
    use upfit_scene::NodeKind as K;
    match n.kind {
        K::Dummy => "bone",
        K::Mesh => "mesh",
        K::Group => "group",
        K::Layer => "layer",
        K::Compound => "compound",
    }
}

fn node_ok(f: &NodeFilter, d: &Scene, i: usize) -> bool {
    d.nodes.get(i).is_some_and(|n| f.matches(kind_name(n), &n.name, n.mesh.is_some()))
}

// ------------------------------------------------------------------------------- panel + dialog

/// Draw the tree of a panel / dialog and queue what the user did.
fn tree_ui(st: &mut State, ui: &mut egui::Ui, id: &str, panel: &str) {
    let doc = st.tools.snap.as_ref().map(|s| s.1.clone());
    let selected = st.selected;
    let Some(t) = st.tools.tools.get_mut(id) else { return };
    let busy = t.worker.slow(SLOW).is_some();
    let Some(u) = t.panels.get_mut(panel) else { return };
    let Some(tree) = &u.tree else {
        if !busy {
            ui.label(dim("loading…"));
        }
        return;
    };
    let mut d = Draw { addon: id, panel, values: &mut u.values, pending: &mut t.pending, out: vec![], doc: doc.as_deref(), selected };
    ui.add_enabled_ui(!busy, |ui| widgets_ui(ui, &tree.widgets, &mut d, false));
    let out = d.out;
    t.queue.extend(out.into_iter().map(|e| Ask::Event(panel.to_string(), e)));
}

pub fn slot_name(st: &State, slot: u16) -> String {
    st.tools.slots.get(slot as usize).map(|id| st.tools.tools.get(id).map(|t| t.name.clone()).unwrap_or_else(|| id.clone())).unwrap_or_default()
}

pub fn slot_id(st: &State, slot: u16) -> String {
    st.tools.slots.get(slot as usize).cloned().unwrap_or_default()
}

/// Tab slots that should be in the dock now.
pub fn open_slots(st: &State) -> Vec<u16> {
    st.tools.tools.values().filter(|t| t.open).map(|t| t.slot).collect()
}

/// Open an add-on's dock tab (its first panel, or the one used last).
pub fn open_panel(st: &mut State, id: &str) {
    if let Some(t) = st.tools.tools.get_mut(id).filter(|t| t.has_dock()) {
        if !t.open {
            t.show(&t.dock.clone());
        }
        let s = t.slot;
        st.props_tab_request = Some(Tab::AddonPanel(s));
        st.draws_dirty = true;
    }
}

/// The tab was closed: overlays, overrides and pick mode of the panel go with it.
pub fn close_panel(st: &mut State, slot: u16) {
    let id = slot_id(st, slot);
    if let Some(t) = st.tools.tools.get_mut(&id) {
        t.hide(&t.dock.clone());
        t.messages.clear();
        st.draws_dirty = true;
        st.viewport_dirty = true;
    }
}

fn reload(st: &mut State, id: &str) {
    let (Some(old), Some(ctx)) = (st.tools.tools.get(id), st.modify_ctx()) else { return };
    let (slot, open, dock) = (old.slot, old.open, old.dock.clone());
    if let Some(m) = st.addons.mgr.as_mut() {
        let _ = m.rescan();
    }
    if let Some(mut t) = start(st, id, slot, &ctx) {
        t.open = open;
        t.dock = dock;
        st.tools.tools.insert(id.to_string(), t);
    }
    st.checks.dirty = true;
    st.draws_dirty = true;
    st.tools.log.push(format!("{id}: reloaded"));
}

fn error_card(ui: &mut egui::Ui, id: &str, name: &str, e: &host::Failure) -> bool {
    let r = notice_card(ui, Severity::Error, &format!("{name} stopped with an error"), "Your model was not changed by it. Reload starts the add-on again from its files; if the error comes back, tell its author:");
    probe(&format!("atool_error_{id}"), r);
    ui.add_space(3.0);
    ui.add(egui::Label::new(RichText::new(&e.text).monospace().size(crate::theme::pt(11.0)).color(TEXT())).wrap().selectable(true));
    if let Some(d) = &e.details {
        details_ui(ui, id, "Details", d);
    }
    ui.add_space(4.0);
    let b = ui.button("Reload");
    probe(&format!("atool_reload_{id}"), b.rect);
    b.clicked()
}

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui, slot: u16) {
    let id = slot_id(st, slot);
    let Some(t) = st.tools.tools.get(&id) else {
        ui.label(dim("This add-on is off."));
        return;
    };
    let (name, err, msgs, panel) = (t.name.clone(), t.error.clone(), t.messages.clone(), t.dock.clone());
    let slow = t.worker.slow(SLOW).map(str::to_string);
    let hover = format!("{name} · last call {:.1} ms", t.last_ms);
    let title = t.title(&panel);
    let docks = t.dock_panels();
    let mut go = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new(title.as_str()).font(FontId::new(crate::theme::pt(15.0), crate::theme::bold())).color(crate::theme::STRONG())).on_hover_text(hover);
        if docks.len() > 1 {
            for (p, l) in &docks {
                let r = ui.selectable_label(*p == panel, RichText::new(l).size(crate::theme::pt(11.5)));
                probe(&format!("atool_panel_{id}_{p}"), r.rect);
                if r.clicked() && *p != panel {
                    go = Some(p.clone());
                }
            }
        }
        if let Some(w) = &slow {
            let r = ui.label(RichText::new(format!("working… ({w})")).size(crate::theme::pt(11.0)).color(ORANGE()));
            probe(&format!("atool_working_{id}"), r.rect);
        }
    });
    if let Some(p) = go {
        let t = st.tools.tools.get_mut(&id).unwrap();
        t.hide(&panel);
        t.show(&p);
        st.draws_dirty = true;
        return;
    }
    egui::ScrollArea::vertical().id_salt(("addon_panel", &id)).auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(760.0));
        for (s, m) in &msgs {
            let r = notice_card(ui, *s, "", m);
            probe(&format!("atool_message_{id}_{}", sev_name(*s)), r);
        }
        match err {
            Some(e) => {
                if error_card(ui, &id, &name, &e) {
                    reload(st, &id);
                }
            }
            None => tree_ui(st, ui, &id, &panel),
        }
        crate::ui_script::scroll_pending(ui);
    });
}

fn dialog_window(st: &mut State, ctx: &egui::Context) {
    // one dialog at a time; hidden while its add-on waits for a click in the viewport
    let Some((id, panel, title, name, msgs)) = st.tools.tools.values().find(|t| t.dialog.is_some() && t.views().all(|v| v.pick.is_none())).map(|t| {
        let p = t.dialog.clone().unwrap();
        (t.id.clone(), p.clone(), t.title(&p), t.name.clone(), if t.open { vec![] } else { t.messages.clone() })
    }) else {
        return;
    };
    let mut close = false;
    let shown = egui::Modal::new(egui::Id::unique(("addon_dialog", &id))).backdrop_color(Color32::from_black_alpha(120)).show(ctx, |ui| {
        ui.set_width(480.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(crate::theme::pt(15.0)).strong().color(crate::theme::STRONG()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let b = ui.small_button("✕");
                probe(&format!("adlg_close_{id}"), b.rect);
                close = b.clicked();
                ui.label(RichText::new(&name).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            });
        });
        ui.separator();
        for (s, m) in &msgs {
            notice_card(ui, *s, "", m);
        }
        egui::ScrollArea::vertical().max_height((ctx.content_rect().height() * 0.7).max(200.0)).auto_shrink([false, true]).show(ui, |ui| {
            tree_ui(st, ui, &id, &panel);
            crate::ui_script::scroll_pending(ui);
        });
    });
    probe(&format!("adlg_{id}"), shown.response.rect);
    if close || (ctx.memory(|m| m.focused().is_none()) && ctx.input_mut(|i| crate::keys::take(i, "cancel"))) {
        if let Some(t) = st.tools.tools.get_mut(&id) {
            t.hide(&panel);
        }
        st.draws_dirty = true;
        st.viewport_dirty = true;
    }
}

fn args_window(st: &mut State, ctx: &egui::Context) {
    let Some(mut a) = st.tools.args.take() else { return };
    let form = a.form.clone();
    let name = st.tools.tools.get(&a.addon).map(|t| t.name.clone()).unwrap_or_default();
    let issues = forms::host_issues(&form, &a.data);
    crate::addons_ui::ensure_lists(st);
    let lists = st.addons.lists.clone();
    let (mut run, mut cancel) = (false, false);
    egui::Modal::new(egui::Id::unique("addon_command_args")).backdrop_color(Color32::from_black_alpha(120)).show(ctx, |ui| {
        ui.set_width(480.0);
        ui.label(RichText::new(format!("{name}: {}", a.cmd.title)).size(crate::theme::pt(15.0)).strong().color(crate::theme::STRONG()));
        if !a.cmd.help.is_empty() {
            ui.add(egui::Label::new(dim(&a.cmd.help)).wrap());
        }
        if let Some(q) = &a.cmd.confirm {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(q).size(crate::theme::pt(12.5)).color(TEXT())).wrap());
        }
        ui.separator();
        if !a.cmd.args.is_empty() {
            forms::form_ui(ui, &form, &mut a.data, &issues, &lists, "addon_cmd_args");
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let b = ui.add_enabled(issues.is_empty(), egui::Button::new(RichText::new("Run").color(crate::theme::MAIN_TEXT())).fill(ACCENT()).min_size(Vec2::new(120.0, 26.0)));
            probe("acmd_args_run", b.rect);
            run = b.on_disabled_hover_text("Fix the marked fields first").clicked();
            let b = ui.add(egui::Button::new("Cancel").min_size(Vec2::new(120.0, 26.0)));
            probe("acmd_args_cancel", b.rect);
            cancel = b.clicked();
        });
    });
    cancel |= !run && ctx.memory(|m| m.focused().is_none()) && ctx.input_mut(|i| crate::keys::take(i, "cancel"));
    if run {
        queue_command(st, &a.addon, &a.cmd, a.node, a.data);
    } else if !cancel {
        st.tools.args = Some(a);
    }
}

fn notice_window(st: &mut State, ctx: &egui::Context) {
    let Some(Note { severity: s, title, text, details }) = st.tools.notice.as_ref() else { return };
    let s = *s;
    let mut close = false;
    egui::Area::new(egui::Id::unique("addon_notice")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -46.0)).show(ctx, |ui| {
        egui::Frame::new().fill(BG_RAISED()).stroke(Stroke::new(1.0, sev_color(s))).corner_radius(crate::theme::rad(6)).inner_margin(egui::Margin::symmetric(12, 9)).show(ui, |ui| {
            ui.set_width(460.0);
            ui.add(egui::Label::new(RichText::new(title).size(crate::theme::pt(12.5)).strong().color(sev_color(s))).wrap());
            ui.add(egui::Label::new(RichText::new(text).size(crate::theme::pt(11.5)).color(TEXT())).wrap());
            if let Some(d) = details {
                details_ui(ui, "notice", "Details", d);
            }
            ui.add_space(3.0);
            let b = ui.button("OK");
            probe("atool_notice_ok", b.rect);
            close = b.clicked();
        });
    });
    if close {
        st.tools.notice = None;
    }
}

pub fn windows(st: &mut State, ctx: &egui::Context) {
    dialog_window(st, ctx);
    args_window(st, ctx);
    consent_window(st, ctx);
    notice_window(st, ctx);
}

// ------------------------------------------------------------------------------- commands

fn queue_command(st: &mut State, addon: &str, c: &CommandSpec, node: Option<usize>, args: Value) {
    if let Some(t) = st.tools.tools.get_mut(addon) {
        st.tools.notice = None;
        t.flush();
        t.queue.push_back(Ask::Command { id: c.id.clone(), title: c.title.clone(), node, args });
    }
}

/// Run a command; asks for its arguments / its confirmation first when it has any.
pub fn run_command(st: &mut State, addon: &str, id: &str, node: Option<usize>) {
    let Some(cmd) = st.tools.tools.get(addon).and_then(|t| t.info.as_ref()).and_then(|i| i.commands.iter().find(|c| c.id == id)).cloned() else { return };
    if cmd.args.is_empty() && cmd.confirm.is_none() {
        queue_command(st, addon, &cmd, node, Value::Null);
        return;
    }
    // the add-on form renderer asks for the values
    let form = upfit_sdk::FormSpec {
        id: "args".into(),
        title: cmd.title.clone(),
        help: String::new(),
        scope: Default::default(),
        sections: vec![upfit_sdk::Section { id: "args".into(), title: "Options".into(), help: String::new(), collapsed: false, fields: cmd.args.clone() }],
    };
    let data = form.defaults();
    st.tools.args = Some(ArgsDlg { addon: addon.into(), cmd, form, node, data });
}

/// Title in a menu / on a button ("…" = asks something first).
fn cmd_text(c: &CommandSpec) -> String {
    if c.args.is_empty() && c.confirm.is_none() {
        c.title.clone()
    } else {
        format!("{}…", c.title.trim_end_matches('…'))
    }
}

/// Add-on, command id, menu text, help.
pub type MenuCmd = (String, String, String, String);

/// Commands whose node filter accepts `node`, for the right-click menus.
pub fn node_commands(st: &State, node: usize) -> Vec<MenuCmd> {
    let Some(d) = doc(st).filter(|d| node < d.nodes.len()) else { return vec![] };
    st.tools
        .tools
        .values()
        .flat_map(|t| t.info.iter().flat_map(|i| &i.commands).filter(|c| upfit_addons::LoadedAddon::command_fits(c, d, node)).map(|c| (t.id.clone(), c.id.clone(), format!("{}: {}", t.name, cmd_text(c)), c.help.clone())))
        .collect()
}

/// The add-on section of a right-click menu. Returns the index of the clicked entry.
pub fn node_menu(ui: &mut egui::Ui, cmds: &[MenuCmd], prefix: &str) -> Option<usize> {
    if cmds.is_empty() {
        return None;
    }
    ui.separator();
    crate::theme::menu_head(ui, "Add-ons");
    let mut out = None;
    for (i, (a, c, text, help)) in cmds.iter().enumerate() {
        let r = crate::menu::btn(ui, &format!("addon.{a}"), RichText::new(text).size(crate::theme::pt(12.0)));
        probe(&format!("{prefix}_acmd_{a}_{c}"), r.rect);
        let r = if help.is_empty() { r } else { r.on_hover_text(help) };
        if r.clicked() {
            out = Some(i);
            ui.close();
        }
    }
    out
}

/// Tools menu: one group per add-on (its panel, then its commands).
pub fn tools_menu(st: &mut State, ui: &mut egui::Ui) {
    let groups: Vec<(String, String, bool, Vec<CommandSpec>)> = st
        .tools
        .tools
        .values()
        .filter_map(|t| t.info.as_ref().map(|i| (t.id.clone(), t.name.clone(), t.has_dock(), i.commands.iter().filter(|c| c.offered_in(CommandPlace::Tools)).cloned().collect::<Vec<_>>())))
        .filter(|g| g.2 || !g.3.is_empty())
        .collect();
    if groups.is_empty() {
        return;
    }
    ui.separator();
    let sel = st.selected;
    let m = crate::menu::sub(ui, "panel.addons", "Add-on tools", |ui| {
        // beside each other when they would not fit under each other: all of them in sight in a low window too
        let heights: Vec<f32> = groups.iter().map(|g| 30.0 + 27.0 * (g.3.len() + g.2 as usize) as f32).collect();
        let cols = columns_in(&heights, column_width(ui, &groups), ui.ctx().content_rect().size());
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let mut it = groups.into_iter();
        let entries = |ui: &mut egui::Ui| {
            for (c, n) in cols.into_iter().enumerate() {
                if c > 0 {
                    ui.separator();
                }
                ui.vertical(|ui| {
                    for (k, (id, name, panel, cmds)) in it.by_ref().take(n).enumerate() {
                        if k > 0 {
                            ui.add_space(8.0);
                        }
                        crate::theme::menu_head(ui, &name);
                        if panel {
                            let r = crate::menu::btn(ui, &format!("addon.{id}"), format!("Open the {name} panel"));
                            crate::ui_script::probe_in(ui, &format!("menu_atool_{id}"), r.rect);
                            if r.clicked() {
                                open_panel(st, &id);
                                ui.close();
                            }
                        }
                        for c in cmds {
                            let r = crate::menu::btn(ui, &format!("addon.{id}"), cmd_text(&c));
                            crate::ui_script::probe_in(ui, &format!("menu_acmd_{id}_{}", c.id), r.rect);
                            let r = if c.help.is_empty() { r } else { r.on_hover_text(&c.help) };
                            if r.clicked() {
                                run_command(st, &id, &c.id, sel);
                                ui.close();
                            }
                        }
                    }
                });
            }
        };
        crate::menu::scrolled(ui, "addon_tools_menu", |ui| ui.horizontal_top(entries));
    });
    crate::ui_script::probe_in(ui, "menu_addon_tools", m.response.rect);
}

/// One column of the sub-menu: the longest entry with its icon, its padding and the line beside it.
fn column_width(ui: &egui::Ui, groups: &[(String, String, bool, Vec<CommandSpec>)]) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let wide = |t: String| ui.painter().layout_no_wrap(t, font.clone(), TEXT()).size().x;
    let entries = groups.iter().flat_map(|g| g.3.iter().map(cmd_text).chain(g.2.then(|| format!("Open the {} panel", g.1))));
    entries.map(wide).fold(0.0, f32::max) + 50.0
}

/// [`columns`] for a window of this size: half its height, more when the columns would be wider than the window
/// together. The menu scrolls when that is higher than the window.
fn columns_in(heights: &[f32], width: f32, screen: Vec2) -> Vec<usize> {
    let most = (((screen.x - 24.0) / width.max(1.0)) as usize).max(1);
    let mut room = (screen.y * 0.5).max(50.0);
    loop {
        let v = columns(heights, room);
        if v.len() <= most {
            return v;
        }
        room *= 1.1;
    }
}

/// How many of the groups stand in each column so that none is higher than `room` (a single higher group aside).
fn columns(heights: &[f32], room: f32) -> Vec<usize> {
    let (mut v, mut h) = (vec![0], 0.0);
    for x in heights {
        if h + x > room && h > 0.0 {
            v.push(0);
            h = 0.0;
        }
        *v.last_mut().unwrap() += 1;
        h += x;
    }
    v
}

/// A command of an add-on in the command search.
pub struct FoundCmd {
    pub addon: String,
    pub name: String,
    pub id: String,
    pub title: String,
    pub help: String,
}

/// Commands of the add-ons that are on, from the Tools menu, holding every word of `q`.
pub fn search_commands(st: &State, q: &str) -> Vec<FoundCmd> {
    let mut v = vec![];
    for t in st.tools.tools.values() {
        let Some(i) = t.info.as_ref() else { continue };
        for c in i.commands.iter().filter(|c| c.offered_in(CommandPlace::Tools)) {
            let text = format!("{} {} {} {}", c.title, t.name, c.help, c.keywords.join(" ")).to_lowercase();
            if q.split_whitespace().all(|w| text.contains(w)) {
                v.push(FoundCmd { addon: t.id.clone(), name: t.name.clone(), id: c.id.clone(), title: cmd_text(c), help: c.help.clone() });
            }
        }
    }
    v
}

/// (add-on id, name, filter keywords, commands) of each Modify panel group.
pub fn modify_groups(st: &State) -> Vec<(String, String, String, Vec<CommandSpec>)> {
    st.tools
        .tools
        .values()
        .filter_map(|t| {
            let cmds: Vec<CommandSpec> = t.info.as_ref()?.commands.iter().filter(|c| c.offered_in(CommandPlace::Modify)).cloned().collect();
            let keys = cmds.iter().map(|c| format!("{} {}", c.title, c.keywords.join(" "))).collect::<Vec<_>>().join(" ");
            (!cmds.is_empty()).then(|| (t.id.clone(), t.name.clone(), keys.to_lowercase(), cmds))
        })
        .collect()
}

pub fn modify_section(st: &mut State, ui: &mut egui::Ui, addon: &str, cmds: &[CommandSpec]) {
    let sel = st.selected;
    ui.horizontal_wrapped(|ui| {
        for c in cmds {
            let r = ui.button(RichText::new(cmd_text(c)).size(crate::theme::pt(12.0)));
            probe(&format!("modify_acmd_{addon}_{}", c.id), r.rect);
            let r = if c.help.is_empty() { r } else { r.on_hover_text(&c.help) };
            if r.clicked() {
                run_command(st, addon, &c.id, sel);
            }
        }
    });
}

// ------------------------------------------------------------------------------- viewport

/// A per-node override of an open panel accepted by `f` covers node `i`.
fn display(st: &State, i: usize, f: fn(&upfit_sdk::NodeDisplay) -> bool) -> bool {
    st.tools.tools.values().flat_map(|t| t.views()).flat_map(|v| &v.display).filter(|d| f(d)).any(|d| d.node == i || d.subtree && inside(st, i, d.node))
}

fn inside(st: &State, i: usize, top: usize) -> bool {
    let Some(s) = st.scene.as_ref() else { return false };
    let mut p = s.nodes.get(i).and_then(|n| n.parent);
    while let Some(k) = p {
        if k == top {
            return true;
        }
        p = s.nodes[k].parent;
    }
    false
}

pub fn hides(st: &State, i: usize) -> bool {
    display(st, i, |d| d.hide)
}
pub fn ghost(st: &State, i: usize) -> bool {
    display(st, i, |d| d.ghost)
}
/// Colour (linear rgb) an add-on gives node `i`.
pub fn tint(st: &State, i: usize) -> Option<[f32; 3]> {
    let hit = |d: &&upfit_sdk::NodeDisplay| d.tint.is_some() && (d.node == i || d.subtree && inside(st, i, d.node));
    let c = st.tools.tools.values().flat_map(|t| t.views()).flat_map(|v| &v.display).find(hit)?.tint.as_deref().and_then(forms::parse_hex)?;
    let c = egui::Rgba::from(Color32::from_rgb(c[0], c[1], c[2]));
    Some([c.r(), c.g(), c.b()])
}

/// The pick an add-on is waiting for: (add-on id, name, pick).
pub fn picking(st: &State) -> Option<(&str, &str, &PickRequest)> {
    st.tools.tools.values().find_map(|t| t.views().find_map(|v| v.pick.as_ref()).map(|p| (t.id.as_str(), t.name.as_str(), p)))
}

/// Status bar hint while an add-on waits for a click.
pub fn pick_text(st: &State) -> Option<String> {
    let (_, name, p) = picking(st)?;
    let what = if p.kind == PickKind::Point { "Click a point on a part" } else { "Click a part" };
    Some(format!("{what} - Esc to cancel  ·  {name}: {}", p.prompt))
}

fn finish_pick(st: &mut State, cancelled: bool, event: impl FnOnce(String) -> UiEvent) {
    let Some(id) = picking(st).map(|p| p.0.to_string()) else { return };
    let t = st.tools.tools.get_mut(&id).unwrap();
    let Some(panel) = t.visible().into_iter().find(|p| t.panels.get(p).is_some_and(|u| u.view.pick.is_some())) else { return };
    let p = t.panels.get_mut(&panel).unwrap().view.pick.take().unwrap();
    if cancelled {
        t.ignore_pick = Some((panel.clone(), p.id.clone()));
    }
    t.queue.push_back(Ask::Event(panel, event(p.id)));
}

pub fn cancel_pick(st: &mut State, why: &str) {
    finish_pick(st, true, |id| UiEvent::PickCancelled { id });
    st.tools.last_pick = "cancelled".into();
    st.status = format!("Pick cancelled ({why})");
}

/// Viewport click while an add-on waits for a part / point.
pub fn pick_click(st: &mut State, pos: Pos2) {
    let r = st.viewport_rect;
    let nx = (pos.x - r.left()) / r.width() * 2.0 - 1.0;
    let ny = 1.0 - (pos.y - r.top()) / r.height() * 2.0;
    let (o, d) = st.cam.ray(nx, ny, r.width() / r.height().max(1.0));
    let hit = st.scene.as_ref().and_then(|s| s.pick_face(o, d, &crate::disable::pick_mask(st)).map(|(di, _, t)| (s.draws[di].node, o + d * t)));
    match hit {
        Some((n, p)) => {
            let p = flip(st, p).to_array();
            pick_node(st, n, Some(p));
        }
        None => st.status = "No part under the cursor: click a part, or press Esc to cancel".into(),
    }
}

/// A part was picked (viewport click, or a click on its scene tree row).
pub fn pick_node(st: &mut State, n: usize, point: Option<[f32; 3]>) {
    let Some((_, _, p)) = picking(st) else { return };
    let (kind, filter) = (p.kind, p.filter.clone());
    let Some(d) = doc(st).filter(|d| n < d.nodes.len()) else { return };
    let name = d.nodes[n].name.clone();
    if !node_ok(&filter, d, n) {
        st.status = format!("{name} is not the kind of part the add-on asks for: click another one, or press Esc to cancel");
        return;
    }
    if kind == PickKind::Point && point.is_none() {
        st.status = "The add-on needs a point on the model: click the part in the 3D view".into();
        return;
    }
    finish_pick(st, false, |id| UiEvent::Picked { id, node: Some(n), point });
    st.tools.last_pick = format!("{n} {name}");
    st.status = format!("Picked {name}");
}

pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if picking(st).is_some() && !ctx.egui_wants_keyboard_input() && ctx.input_mut(|i| crate::keys::take(i, "cancel")) {
        cancel_pick(st, "Esc");
    }
}

/// Between document space (what scripts read and write) and the viewport, which shows ZModeler
/// models mirrored in X (`scene.rs`). The same step both ways.
fn flip(st: &State, p: glam::Vec3) -> glam::Vec3 {
    if doc(st).is_some_and(|d| d.space == upfit_scene::Space::ZModeler) {
        glam::Vec3::new(-p.x, p.y, p.z)
    } else {
        p
    }
}

/// Ring / marker / label / line marks at their screen position (the mod kit wizard's bone ring).
pub fn viewport_overlay(st: &State, ui: &egui::Ui, rect: Rect) {
    if st.tools.tools.values().flat_map(|t| t.views()).all(|v| v.overlays.is_empty()) {
        return;
    }
    let painter = ui.painter_at(rect);
    let pr = crate::subsel::Proj::new(st);
    let world = |p: Option<[f32; 3]>| p.map(|p| flip(st, glam::Vec3::from_array(p)));
    let at = |p: Option<[f32; 3]>| world(p).and_then(|p| pr.screen(p));
    let tag = |q: Pos2, text: &str, col: Color32| {
        if text.is_empty() {
            return;
        }
        let g = painter.layout_no_wrap(text.to_string(), FontId::new(crate::theme::pt(12.5), crate::theme::bold()), Color32::BLACK);
        let r = Rect::from_min_size(q, g.size() + Vec2::new(10.0, 6.0));
        painter.rect_filled(r, crate::theme::rad(4), col);
        painter.galley(r.min + Vec2::new(5.0, 3.0), g, Color32::BLACK);
    };
    for t in st.tools.tools.values() {
        // for scripts: where the marks are, and what they say
        let (mut all, mut texts) = (Rect::NOTHING, vec![]);
        for (k, (o, pl)) in t.shown().flat_map(|p| p.view.overlays.iter().zip(&p.places)).enumerate() {
            let rgb = |c: &String| forms::parse_hex(c).map(|c| Color32::from_rgb(c[0], c[1], c[2])).unwrap_or(ACCENT());
            let seen = match o {
                Overlay::Line { color, .. } => match (at(pl[0]), at(pl[1])) {
                    (Some(p), Some(q)) => {
                        painter.line_segment([p, q], Stroke::new(2.5, rgb(color)));
                        Some(Rect::from_two_pos(p, q))
                    }
                    _ => None,
                },
                Overlay::Ring { radius, color, .. } => world(pl[0]).and_then(|w| Some((w, pr.screen(w)?))).map(|(w, q)| {
                    // a radius in metres is drawn as large as it looks at that distance
                    let up = st.cam.view().inverse().y_axis.truncate();
                    let px = radius.and_then(|m| pr.screen(w + up * m)).map(|e| e.distance(q));
                    painter.circle_stroke(q, px.unwrap_or(16.0), Stroke::new(3.0, rgb(color)));
                    if px.is_none() {
                        painter.circle_stroke(q, 24.0, Stroke::new(1.5, rgb(color).gamma_multiply(0.6)));
                    }
                    Rect::from_center_size(q, Vec2::splat(2.0 * px.unwrap_or(24.0)))
                }),
                Overlay::Label { text, color, .. } => at(pl[0]).map(|q| {
                    tag(q + Vec2::new(28.0, -22.0), text, rgb(color));
                    texts.push(text.as_str());
                    Rect::from_center_size(q, Vec2::splat(12.0))
                }),
                Overlay::Marker { color, .. } => at(pl[0]).map(|q| {
                    painter.circle_filled(q, 5.0, rgb(color));
                    painter.circle_stroke(q, 6.5, Stroke::new(1.5, Color32::BLACK));
                    Rect::from_center_size(q, Vec2::splat(13.0))
                }),
            };
            if let Some(r) = seen.filter(|r| rect.intersects(*r)) {
                probe(&format!("aov_{}_{k}", t.id), r);
                all = all.union(r);
            }
        }
        if all.is_finite() {
            let (a, b, (n, ms)) = (all.min, all.max, t.previews);
            crate::ui_script::shown(&format!("outline {}", t.id), &format!("{:.1},{:.1} to {:.1},{:.1} ({}) previews {n} last {ms:.1} ms", a.x, a.y, b.x, b.y, texts.join(" / ")));
        }
    }
}

// ------------------------------------------------------------------------------- findings

/// Every add-on finding in the shape of the built-in ones + its fix label (unfiltered: the
/// caller applies the project's check settings). Ids are the registry's, `<add-on id>/<check>`.
pub fn findings(st: &State) -> Vec<(CheckFinding, Option<String>)> {
    let Some(d) = doc(st) else { return vec![] };
    let mut out = vec![];
    for t in st.tools.tools.values() {
        for f in &t.findings {
            let id = check_id(&t.id, f);
            let Some(c) = t.info.as_ref().and_then(|i| i.checks.iter().find(|c| c.id == id)) else { continue };
            let severity = match f.severity {
                None => c.default_severity,
                Some(Severity::Error) => CheckSeverity::Severe,
                Some(Severity::Warning) => CheckSeverity::Warning,
                Some(Severity::Info) => CheckSeverity::Info,
            };
            let nodes: Vec<TargetNode> = f.nodes.iter().filter_map(|&n| d.nodes.get(n).map(|x| TargetNode { node: n, name: x.name.clone(), ..Default::default() })).collect();
            let finding = Finding { id: id.clone(), severity, message: f.message.clone(), measured: 0.0, reference: 0.0, unit: String::new(), source: c.source.clone(), subject: nodes.first().map(|n| n.name.clone()) };
            let targets = FindingTargets { id: id.clone(), nodes, materials: f.materials.clone(), ..Default::default() };
            out.push((CheckFinding { check: id, finding, hint: c.fix_hint.clone(), targets, meta: vec![] }, f.fix.as_ref().map(|x| x.label.clone())));
        }
    }
    out
}

fn check_id(addon: &str, f: &AddonFinding) -> String {
    format!("{addon}/{}", f.check)
}

/// Add-ons whose checks failed to run: (name, error).
pub fn finding_errors(st: &State) -> Vec<(String, host::Failure)> {
    st.tools.tools.values().filter_map(|t| t.find_error.clone().map(|e| (t.name.clone(), e))).collect()
}

/// Run the add-on's fix of finding `only`, or of every finding of `check`: one undo step.
pub fn fix(st: &mut State, check: &str, only: Option<&CheckFinding>) -> usize {
    let same = |f: &AddonFinding| only.is_none_or(|o| o.finding.message == f.message && f.nodes.iter().eq(o.targets.nodes.iter().map(|n| &n.node)));
    for t in st.tools.tools.values_mut() {
        let v: Vec<AddonFinding> = t.findings.iter().filter(|f| f.fix.is_some() && format!("{}/{}", t.id, f.check) == check && same(f)).cloned().collect();
        if let Some(f) = v.first() {
            t.queue.push_back(Ask::Fix { finding: f.clone(), all: only.is_none() });
            return v.len();
        }
    }
    0
}

// ------------------------------------------------------------------------------- automation

/// Nothing is running, waiting or out of date.
pub fn idle(st: &State) -> bool {
    let k = key(st);
    st.tools.tools.values().all(|t| {
        let current = t.error.is_some() || t.info.is_some() && t.visible().iter().all(|p| t.panels.get(p).is_some_and(|u| u.key == Some(k)));
        t.queue.is_empty() && t.pending.is_none() && t.worker.inflight.is_none() && current
    })
}

pub fn until(st: &State, cond: &str) -> Option<bool> {
    match cond {
        "atools-idle" => Some(idle(st)),
        "atools-working" => Some(st.tools.tools.values().any(|t| t.worker.slow(SLOW).is_some())),
        "atools-findings" => Some(st.tools.tools.values().all(|t| t.find_key == Some(rev(st)) && t.worker.inflight.is_none() || t.info.as_ref().is_some_and(|i| i.checks.is_empty()) || t.error.is_some())),
        _ => None,
    }
}

/// Everything an add-on could have changed: names, parents, transforms, props, geometry,
/// materials.
pub fn full_hash(st: &State) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    crate::ui_script::doc_hash(st).hash(&mut h);
    if let Some(d) = doc(st) {
        for n in &d.nodes {
            n.local.to_cols_array().map(f32::to_bits).hash(&mut h);
        }
        for m in &d.materials {
            format!("{m:?}").hash(&mut h);
        }
    }
    format!("{:016x}", h.finish())
}

/// `atools` line: undo, document hash, selection, overlays / overrides, tabs, findings by source.
pub fn dump(st: &State) -> String {
    let views = || st.tools.tools.values().flat_map(|t| t.views());
    let n = |f: fn(&upfit_sdk::NodeDisplay) -> bool| views().flat_map(|v| &v.display).filter(|d| f(d)).count();
    let finds: Vec<String> = st.tools.tools.values().filter(|t| !t.findings.is_empty()).map(|t| format!("{} {}", t.id, t.findings.len())).collect();
    let names: Vec<String> = sel_ids(st).iter().filter_map(|&i| doc(st).map(|d| d.nodes[i].name.clone())).take(5).collect();
    let more = |d: &Option<String>| d.as_ref().map_or(0, |d| d.lines().count());
    let last = |s: &Option<Note>| s.as_ref().map(|n| format!("{}: {} | {} (details {})", sev_name(n.severity), n.title, n.text.replace('\n', " / "), more(&n.details))).unwrap_or_else(|| "-".into());
    format!(
        "atools: undo {} ({}) redo {} | hash {} | nodes {} | sel {:?} | overlays {} tint {} hide {} ghost {} | tools [{}] | tabs [{}] | pick {} last-pick {} | dialog {:?} | findings [{}] | errors [{}] | consent {:?} shown {} | notice {} | faces {} | fix-all {} | status {:?}",
        st.history.undo_depth(),
        st.history.undo_label().unwrap_or_default(),
        st.history.redo_depth(),
        full_hash(st),
        doc(st).map(|d| d.nodes.len()).unwrap_or(0),
        names,
        views().map(|v| v.overlays.len()).sum::<usize>(),
        n(|d| d.tint.is_some()),
        n(|d| d.hide),
        n(|d| d.ghost),
        st.tools.tools.values().map(|t| format!("{} calls {}", t.id, t.calls)).collect::<Vec<_>>().join(", "),
        st.tools.tools.values().filter(|t| t.open).map(|t| t.id.clone()).collect::<Vec<_>>().join(", "),
        picking(st).map(|p| p.0.to_string()).unwrap_or_else(|| "-".into()),
        if st.tools.last_pick.is_empty() { "-" } else { &st.tools.last_pick },
        st.tools.tools.values().find_map(|t| t.dialog.as_ref().map(|d| t.title(d))),
        finds.join(", "),
        st.tools.tools.values().filter_map(|t| t.error.as_ref().map(|e| format!("{}: {} (details {})", t.id, e.text, more(&e.details)))).collect::<Vec<_>>().join(", "),
        st.tools.consent.as_ref().map(|c| &c.0),
        st.tools.consents_shown,
        last(&st.tools.notice),
        face_sel(st).map_or("-".into(), |(n, f)| format!("{} of node {n}", f.len())),
        st.tools.fix_done.as_ref().map_or("-".into(), |f| fix_text(&f.count)),
        st.status
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every widget kind draws headless, and a real click on a button becomes one event that
    /// comes after the typing that was still waiting.
    #[test]
    fn groups_of_the_tools_menu_break_into_columns() {
        assert_eq!(columns(&[80.0; 9], 540.0), [6, 3]);
        assert_eq!(columns(&[80.0; 9], 360.0), [4, 4, 1]);
        assert_eq!(columns(&[80.0; 3], 360.0), [3]);
        assert_eq!(columns(&[900.0, 80.0], 360.0), [1, 1]);
        // 1280 x 720 as always; the same window at 150 % has no room for the fourth column
        let g = [84.0, 84.0, 84.0, 84.0, 84.0, 84.0, 111.0, 84.0];
        assert_eq!(columns(&g, 240.0), [2, 2, 2, 2], "what did not fit");
        assert_eq!(columns_in(&g, 265.0, Vec2::new(1280.0, 720.0)), columns(&g, 360.0));
        let small = columns_in(&g, 265.0, Vec2::new(853.0, 480.0));
        assert_eq!((small.len(), small.iter().sum::<usize>()), (3, 8));
        // a window narrower than one column still gets every group
        assert_eq!(columns_in(&g, 265.0, Vec2::new(200.0, 300.0)), [8]);
    }

    /// A dragged number asks for one preview, the next change for the next one; a colour or another add-on for none.
    #[test]
    fn only_a_dragged_number_of_a_wizard_is_previewed() {
        let tool = |id: &str, value: Value| {
            let mut view = ViewportRequest::default();
            view.overlays.push(serde_json::from_value(json!({ "type": "marker", "at": { "point": [0.0, 0.0, 0.0] } })).unwrap());
            Tool {
                id: id.into(),
                name: id.into(),
                slot: 0,
                version: String::new(),
                worker: Worker::start(BTreeMap::new(), Default::default(), false, egui::Context::default()),
                info: None,
                open: true,
                dock: "main".into(),
                dialog: None,
                panels: BTreeMap::from([("main".to_string(), PanelUi { view, ..Default::default() })]),
                error: None,
                messages: vec![],
                pending: Some(Pending { panel: "main".into(), id: "x".into(), value, at: Instant::now(), previewed: false }),
                ignore_pick: None,
                queue: VecDeque::new(),
                findings: vec![],
                find_key: None,
                find_error: None,
                calls: 0,
                last_ms: 0.0,
                previews: (0, 0.0),
            }
        };
        for id in LIVE {
            let mut t = tool(id, json!(12.5));
            assert!(matches!(t.preview(), Some(Ask::Preview { value, .. }) if value == json!(12.5)), "{id}");
            assert!(t.preview().is_none(), "{id}: the same value once");
            // the end of the drag still sends the value, as one event
            t.flush();
            assert!(matches!(t.queue.make_contiguous(), [Ask::Event(_, UiEvent::Changed { .. })]) && t.preview().is_none(), "{id}");
            assert!(tool(id, json!("#FF0000")).preview().is_none(), "{id}: a colour");
        }
        assert!(tool("tool_scale_to_size", json!(12.5)).preview().is_none());
        let mut t = tool(LIVE[0], json!(1));
        t.clear_views();
        assert!(t.preview().is_none(), "nothing is drawn that could move");
    }

    #[test]
    fn every_widget_draws_and_a_click_flushes_typing_first() {
        let tree: PanelTree = serde_json::from_value(json!({ "widgets": [
            { "type": "row", "children": [{ "type": "button", "id": "go", "text": "Go", "primary": true }] },
            { "type": "label", "text": "a title", "style": "title" },
            { "type": "text", "id": "t", "label": "Text", "value": "abc" },
            { "type": "number", "id": "n", "label": "Number", "value": 3, "integer": true, "unit": "m" },
            { "type": "checkbox", "id": "c", "label": "Check", "value": true },
            { "type": "dropdown", "id": "d", "label": "Drop", "options": [{ "value": "a", "label": "A" }] },
            { "type": "list", "id": "li", "items": [{ "id": "a", "label": "A", "detail": "more" }], "value": ["a"] },
            { "type": "node_picker", "id": "np", "label": "Part" },
            { "type": "group", "title": "Group", "children": [
                { "type": "slider", "id": "sl", "min": 0, "max": 1, "value": 0.5 },
                { "type": "color", "id": "col", "value": "#FF0000" } ] },
            { "type": "separator" },
            { "type": "progress", "value": 0.4 },
            { "type": "notice", "text": "Look out", "severity": "warning" }
        ] }))
        .unwrap();
        tree.validate().unwrap();
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut values = Values::new();
        let mut pending = Some(Pending { panel: "main".into(), id: "t".into(), value: json!("abcd"), at: Instant::now(), previewed: false });
        let doc = Scene::default();
        let mut events = vec![];
        let mut at = Pos2::ZERO;
        for step in 0..5 {
            let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 900.0))), ..Default::default() };
            match step {
                2 => input.events.push(egui::Event::PointerMoved(at)),
                3 | 4 => input.events.push(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: step == 3, modifiers: Default::default() }),
                _ => {}
            }
            let _ = ctx.run_ui(input, |ui| {
                let mut d = Draw { addon: "unit", panel: "main", values: &mut values, pending: &mut pending, out: vec![], doc: Some(&doc), selected: None };
                widgets_ui(ui, &tree.widgets, &mut d, false);
                events.extend(d.out);
            });
            at = crate::ui_script::probe_rect("aw_unit_go").expect("the button is drawn").center();
        }
        for id in ["t", "n", "c", "d", "li", "li=a", "np", "sl", "col", "progress_10", "notice_11"] {
            assert!(crate::ui_script::probe_rect(&format!("aw_unit_{id}")).is_some(), "{id} is drawn");
        }
        assert_eq!(events, vec![UiEvent::Changed { id: "t".into(), value: json!("abcd") }, UiEvent::Clicked { id: "go".into() }]);
        assert!(pending.is_none());
    }
}
