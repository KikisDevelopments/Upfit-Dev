//! The only file that calls the v2 add-on host API (`upfit-addons`).
//!
//! * The declarations (widget tree, commands, viewport requests, findings) are `upfit-sdk` types;
//!   `addon_tools.rs` draws them and never calls a script itself.
//! * One worker thread per add-on owns its Lua state. A call gets a texture-less copy of the
//!   document ([`Snapshot`]) and answers with a [`Reply`], so a slow script never blocks
//!   painting; the host's own time limit ends it. The app applies the returned edit itself (one
//!   undo step), and only when the document did not change in the meantime.

use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use serde_json::Value;
use upfit_addons::{AddonError, DocView, Limits, LoadedAddon};
use upfit_export::checks::ExternalCheck;
use upfit_scene::Scene;
use upfit_sdk::{AddonFinding, CommandSpec, Overlay, PanelSpec, PanelTree, UiEvent, ViewportRequest};

/// What a script declared when it was loaded.
#[derive(Clone, Debug, Default)]
pub struct Info {
    pub panels: Vec<PanelSpec>,
    pub commands: Vec<CommandSpec>,
    /// entries for the shared check registry
    pub checks: Vec<ExternalCheck>,
}

/// One request to an add-on.
#[derive(Clone, Debug)]
pub enum Ask {
    Load,
    Open(String),
    Close(String),
    /// the tree + viewport request of an open panel or dialog
    Show(String),
    Event(String, UiEvent),
    /// what the panel would mark in the viewport with this value of a widget; changes nothing
    Preview { panel: String, id: String, value: Value },
    Command { id: String, title: String, node: Option<usize>, args: Value },
    Findings,
    /// the fix of one finding, or of every finding of its check: one undo step
    Fix { finding: AddonFinding, all: bool },
}

impl Ask {
    pub fn what(&self) -> String {
        match self {
            Ask::Load => "starting".into(),
            Ask::Open(_) | Ask::Close(_) | Ask::Show(_) => "its panel".into(),
            Ask::Event(_, UiEvent::Clicked { id } | UiEvent::Changed { id, .. }) => format!("\"{id}\""),
            Ask::Event(..) => "the picked part".into(),
            Ask::Preview { .. } => "the preview".into(),
            Ask::Command { title, .. } => format!("\"{title}\""),
            Ask::Findings => "its checks".into(),
            Ask::Fix { .. } => "the fix".into(),
        }
    }
}

/// The document as the script sees it (no texture bytes).
#[derive(Clone)]
pub struct Snapshot {
    pub scene: Arc<Scene>,
    pub selection: Vec<usize>,
    pub hidden: Vec<usize>,
    /// faces selected at Polygon / Element level: (node, face numbers)
    pub faces: Option<(usize, Vec<u32>)>,
    pub textures: upfit_addons::TextureBook,
    pub rev: u64,
}

/// Where each overlay goes, in document space (the second place is a line's end).
pub type Places = Vec<[Option<[f32; 3]>; 2]>;

#[derive(Debug)]
pub struct Shown {
    pub panel: String,
    pub tree: PanelTree,
    pub view: ViewportRequest,
    pub places: Places,
}

#[derive(Debug, Default)]
pub struct Answer {
    pub info: Option<Info>,
    /// a panel's new tree and what it wants in the viewport
    pub shown: Option<Shown>,
    /// the marks for a value that is still being dragged
    pub preview: Option<(ViewportRequest, Places)>,
    pub findings: Option<Vec<AddonFinding>>,
    /// a "Fix all": how it went
    pub fixed: Option<FixCount>,
    /// edit (one undo step), selection, messages, panels to open / close
    pub out: upfit_addons::Outcome,
}

/// What a "Fix all" did.
#[derive(Clone, Debug, Default)]
pub struct FixCount {
    pub fixed: usize,
    /// `<finding>: <why>` of every fix that was refused or failed
    pub failed: Vec<String>,
    pub timed_out: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Failure {
    pub text: String,
    /// Lua's call stack, for the author
    pub details: Option<String>,
    /// the host said no to one action; the script itself is fine
    pub refused: bool,
}

impl From<AddonError> for Failure {
    fn from(e: AddonError) -> Failure {
        let says = |text: &str| Failure { text: text.into(), ..Default::default() };
        match e {
            AddonError::Refused { message, .. } => Failure { text: message, refused: true, ..Default::default() },
            AddonError::Script { message, traceback, .. } => Failure { text: message, details: traceback, refused: false },
            AddonError::Data { message, .. } => says(&message),
            AddonError::Limit { what, .. } if what.contains("memory") => says("it was stopped because it used too much memory"),
            AddonError::Limit { .. } => says("it was stopped because it ran for too long"),
            e => says(&e.to_string()),
        }
    }
}

pub struct Reply {
    pub ask: Ask,
    pub rev: u64,
    pub ms: f64,
    pub result: Result<Answer, Failure>,
}

/// The worker thread of one add-on.
pub struct Worker {
    tx: Sender<(Ask, Snapshot)>,
    rx: Receiver<Reply>,
    pub inflight: Option<(Instant, String)>,
    /// the running call is a preview: the user is dragging, so nothing is greyed out for it
    preview: bool,
}

impl Worker {
    /// `edit_allowed` = the manager's `edit_allowed` (built-in, or the user agreed).
    pub fn start(files: BTreeMap<String, String>, limits: Limits, edit_allowed: bool, ctx: egui::Context) -> Worker {
        let (tx, wrx) = channel::<(Ask, Snapshot)>();
        let (wtx, rx) = channel::<Reply>();
        std::thread::spawn(move || {
            let mut addon: Option<LoadedAddon> = None;
            while let Ok((ask, snap)) = wrx.recv() {
                let t = Instant::now();
                let result = (|| {
                    if addon.is_none() {
                        let mut a = LoadedAddon::from_files(files.clone(), limits)?;
                        a.set_edit_allowed(edit_allowed);
                        // the crate itself looks where Windows has the library's settings
                        #[cfg(not(windows))]
                        a.set_library_dir(Some(upfit_export::game::load_library_settings().library_dir));
                        addon = Some(a);
                    }
                    run(addon.as_ref().unwrap(), &ask, &snap)
                })();
                let r = Reply { ask, rev: snap.rev, ms: t.elapsed().as_secs_f64() * 1000.0, result };
                if wtx.send(r).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Worker { tx, rx, inflight: None, preview: false }
    }

    /// What it has been working on for longer than `t`.
    pub fn slow(&self, t: std::time::Duration) -> Option<&str> {
        self.inflight.as_ref().filter(|(at, _)| !self.preview && at.elapsed() > t).map(|x| x.1.as_str())
    }

    pub fn send(&mut self, ask: Ask, snap: Snapshot) {
        self.inflight = Some((Instant::now(), ask.what()));
        self.preview = matches!(ask, Ask::Preview { .. });
        if self.tx.send((ask, snap)).is_err() {
            self.inflight = None;
        }
    }

    pub fn poll(&mut self) -> Option<Reply> {
        match self.rx.try_recv() {
            Ok(r) => {
                self.inflight = None;
                Some(r)
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.inflight = None;
                None
            }
        }
    }
}

fn places(scene: &Scene, view: &ViewportRequest) -> Places {
    let at = |x: &upfit_sdk::Anchor| upfit_addons::anchor_position(scene, x);
    view.overlays
        .iter()
        .map(|o| match o {
            Overlay::Line { from, to, .. } => [at(from), at(to)],
            Overlay::Ring { at: x, .. } | Overlay::Label { at: x, .. } | Overlay::Marker { at: x, .. } => [at(x), None],
        })
        .collect()
}

/// Every call of the v2 host API.
fn run(a: &LoadedAddon, ask: &Ask, snap: &Snapshot) -> Result<Answer, Failure> {
    let doc = DocView { scene: &snap.scene, selection: &snap.selection, hidden: &snap.hidden };
    a.set_face_selection(snap.faces.clone());
    a.set_textures(snap.textures.clone());
    let mut r = Answer::default();
    match ask {
        Ask::Load => r.info = Some(Info { panels: a.panels().to_vec(), commands: a.commands().to_vec(), checks: a.external_checks() }),
        Ask::Open(p) => r.out = a.open_panel(doc, p)?,
        Ask::Close(p) => r.out = a.close_panel(doc, p)?,
        Ask::Show(p) => {
            let (tree, view) = (a.panel_tree(doc, p)?, a.viewport(doc, p)?);
            let places = places(&snap.scene, &view);
            r.shown = Some(Shown { panel: p.clone(), tree, view, places });
        }
        Ask::Preview { panel, id, value } => {
            let view = a.viewport_preview(doc, panel, id, value)?;
            let places = places(&snap.scene, &view);
            r.preview = Some((view, places));
        }
        Ask::Event(p, e) => r.out = a.send_event(doc, p, e)?,
        Ask::Command { id, node, args, .. } => r.out = a.run_command(doc, id, args, *node)?,
        Ask::Findings => r.findings = Some(a.findings(doc)?),
        Ask::Fix { finding, all: false } => {
            // looked up again, so an old list cannot fix the wrong part
            let now = a.findings(doc)?.into_iter().find(|f| f == finding).and_then(|f| f.fix);
            let Some(fix) = now else { return Err(Failure { text: "this finding is gone or has no fix any more".into(), refused: true, ..Default::default() }) };
            r.out = a.run_fix(doc, &fix)?;
        }
        Ask::Fix { finding, all: true } => {
            let f = fix_all(a, doc, &finding.check)?;
            r.fixed = Some(FixCount { fixed: f.fixed, failed: f.failed.iter().map(|x| x.replace(&format!("add-on `{}`: ", a.id()), "")).collect(), timed_out: f.timed_out });
            r.out = f.outcome;
        }
    }
    Ok(r)
}

/// Every fix of one check as one edit. `AddonManager::fix_all` is this same core function with
/// add-ons it loads itself; called here so the window keeps painting for the up to 10 seconds.
fn fix_all(a: &LoadedAddon, doc: DocView<'_>, check: &str) -> Result<upfit_addons::FixAll, Failure> {
    let keep = |_: &LoadedAddon, _: DocView<'_>, f: &AddonFinding| f.check == check;
    Ok(upfit_addons::fix_all(&[a], doc, &keep, upfit_addons::FIX_ALL_TIME)?)
}
