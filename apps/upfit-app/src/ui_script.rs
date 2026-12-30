//! Scripted REAL input for dialogs (test harness, same idea as
//! `--siren-grid-script`): pointer / key events are injected through
//! `eframe::App::raw_input_hook`, so the dialogs' own button code runs (not a shortcut call).
//!
//! Widgets that can be driven register their screen rect every frame with [`probe`]
//! (`preset_apply`, `preset_cancel`, `batch_cancel`, `batch_start`). `--ui-script` items,
//! `;`-separated:
//!
//! * `wait:N` - N idle frames
//! * `click:NAME` - move + press + release on the centre of the probed widget (fails loudly when
//!   the widget is not on screen)
//! * `key:[ctrl+|shift+]NAME` - key press + release (`ctrl+z`, `ctrl+y`, `escape`, ...)
//! * `until:batch-finished=N` / `until:batch-done` / `until:health` / `until:health-runs=N` - wait
//!   (max 3000 frames)
//! * `dump` - one log line: app undo depth + label, project journal depth, document node /
//!   material counts, siren rows, open dialogs, batch phase, status line (+ selection
//!   counts, a hash of every mesh position / index, gizmo and Modify state)
//!
//! Viewport input (TARGET = a probe name or `@fx/fy`, a point as fractions of the
//! viewport rect; MODS = `shift` or `ctrl`):
//!
//! * `press:TARGET[,MODS]` / `move:DX,DY[,STEPS]` / `moveto:TARGET[,STEPS]` / `release` - a
//!   held drag in pieces (so `key:escape` can come in between)
//! * `drag:TARGET,DX,DY[,STEPS][,MODS]` - press, move by (DX, DY) pixels, release
//! * `rect:TARGET,TARGET[,MODS]` - rectangle drag from the first point to the second
//! * `clickat:TARGET[,MODS]` / `hover:TARGET` / `rclickat:TARGET` (right-click)
//! * `frames:start` / `frames:stop` - log UI frame intervals (count, avg, p99, max) in between
//! * TARGET `on@NODE`, `on@NODE/MATERIAL` or `on@PANE:NODE/MATERIAL` = a point where a
//!   click really meets that part, wherever the camera framed it; use it instead of a fixed `@fx/fy`
//!   when a check is about WHAT is clicked
//! * `orbit:YAW,PITCH` - set the camera angles (degrees) between steps (view setup only)
//!
//! Waits count frames, so a frame has to last as long on every machine. A run with a UI script does
//! not wait for the display (a virtual one that nobody watches gives about 4 frames a second); it
//! starts a frame every 1/60 s by itself ([`Pace`]). `--no-vsync` = as fast as possible, the
//! variable `UPFIT_SCRIPT_VSYNC` = wait for the display like a run without a script.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use eframe::egui::{self, Event as E, Key, Modifiers, PointerButton, Pos2, Rect};

use std::ops::Not;

use crate::app::State;

static PROBES: Mutex<Option<HashMap<String, Rect>>> = Mutex::new(None);

/// Register a drivable widget's rect for this frame.
pub fn probe(name: &str, r: Rect) {
    PROBES.lock().unwrap().get_or_insert_with(HashMap::new).insert(name.to_string(), r);
    FRAME_PROBES.lock().unwrap().get_or_insert_with(Default::default).insert(name.to_string());
}

/// A probe that also notes whether the panel cuts the control off, for `visible:NAME`.
pub fn probe_in(ui: &egui::Ui, name: &str, r: Rect) {
    probe_seen(name, r, ui.clip_rect().intersect(ui.ctx().content_rect()));
}

/// [`probe_in`] for a control whose visible area is known in another way.
pub fn probe_seen(name: &str, r: Rect, seen: Rect) {
    probe(name, r);
    let whole = seen.expand(0.5).contains_rect(r);
    VISIBLE.lock().unwrap().get_or_insert_with(HashMap::new).insert(name.to_string(), whole);
}
static VISIBLE: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);

/// The tool tip on screen (button, tool tip, text), noted by `icons::tip_text`.
static TIP: Mutex<Option<(Rect, Rect, String)>> = Mutex::new(None);

pub fn tip_shown(button: Rect, tip: Rect, text: String) {
    *TIP.lock().unwrap() = Some((button, tip, text));
}

/// `tipdump`: the tool tip shown since the last `hover`.
fn tip_dump() -> String {
    match TIP.lock().unwrap().as_ref() {
        Some((b, t, s)) => format!("tip: {s} || covers button {}", b.shrink(1.0).intersects(*t)),
        None => "tip: none".into(),
    }
}

/// Probes registered in the current frame / the last finished frame (`probes:` step
/// = proof that a control is NOT drawn, which the sticky `PROBES` map cannot give).
static FRAME_PROBES: Mutex<Option<std::collections::BTreeSet<String>>> = Mutex::new(None);
static LAST_FRAME_PROBES: Mutex<Option<std::collections::BTreeSet<String>>> = Mutex::new(None);

/// Values on screen by name, of the current frame and the last finished one (`shown:PREFIX`).
static SHOWN: Mutex<(BTreeMap<String, String>, BTreeMap<String, String>)> = Mutex::new((BTreeMap::new(), BTreeMap::new()));

/// Note the value a panel draws right now.
pub fn shown(name: &str, value: &dyn std::fmt::Display) {
    SHOWN.lock().unwrap().0.insert(name.to_string(), value.to_string());
}

fn shown_dump(prefix: &str) -> String {
    let s = SHOWN.lock().unwrap();
    let v: Vec<String> = s.1.iter().filter(|(k, _)| k.starts_with(prefix)).map(|(k, v)| format!("{k}={v}")).collect();
    format!("shown {prefix}: {} [{}]", v.len(), v.join("; "))
}

fn rotate_frame_probes() {
    let cur = FRAME_PROBES.lock().unwrap().take();
    *LAST_FRAME_PROBES.lock().unwrap() = cur;
    let mut s = SHOWN.lock().unwrap();
    s.1 = std::mem::take(&mut s.0);
}

fn frame_probes(prefix: &str) -> Vec<String> {
    LAST_FRAME_PROBES.lock().unwrap().as_ref().map(|s| s.iter().filter(|n| n.starts_with(prefix)).cloned().collect()).unwrap_or_default()
}

/// A probe the script wants scrolled into view (its panel grew taller than the window).
static WANT_SCROLL: Mutex<Option<String>> = Mutex::new(None);

/// Scrolling panels seen this run: content rect and visible (clip) rect, by panel id.
static SCROLL_VIEWS: Mutex<Option<HashMap<egui::Id, (Rect, Rect)>>> = Mutex::new(None);

/// True when a probe lies in a scrolling panel's content but outside its visible part (or
/// outside the window): it has to be scrolled into view before a click can reach it.
fn hidden_by_scroll(r: Rect, screen: Option<Rect>) -> bool {
    let c = r.center();
    if screen.is_some_and(|sr| !sr.contains(c)) {
        return true;
    }
    SCROLL_VIEWS.lock().unwrap().as_ref().is_some_and(|m| m.values().any(|(content, clip)| content.contains(c) && !clip.shrink(4.0).contains(c)))
}

fn views_text() -> String {
    SCROLL_VIEWS.lock().unwrap().as_ref().map(|m| m.values().map(|(c, k)| format!("content y {:.0}..{:.0} visible y {:.0}..{:.0}", c.top(), c.bottom(), k.top(), k.bottom())).collect::<Vec<_>>().join("; ")).unwrap_or_default()
}

/// Called by a scrolling panel after drawing its content: records its visible part and
/// scrolls a pending probe into view.
pub fn scroll_pending(ui: &egui::Ui) {
    SCROLL_VIEWS.lock().unwrap().get_or_insert_with(HashMap::new).insert(ui.scope_id(), (ui.min_rect(), ui.clip_rect()));
    let Some(n) = WANT_SCROLL.lock().unwrap().clone() else { return };
    if let Some(r) = probe_rect(&n) {
        // only a panel that really scrolls (content taller than its visible part) takes it
        if ui.min_rect().height() > ui.clip_rect().height() + 1.0 && ui.min_rect().contains(r.center()) {
            ui.scroll_to_rect(r, Some(egui::Align::Center));
            *WANT_SCROLL.lock().unwrap() = None;
        }
    }
}

pub fn probe_rect(name: &str) -> Option<Rect> {
    PROBES.lock().unwrap().as_ref().and_then(|m| m.get(name).copied())
}

/// Round 204: the space of the controls drawn in this frame whose name passes `want`.
pub fn drawn(want: impl Fn(&str) -> bool) -> Option<Rect> {
    let names: Vec<String> = FRAME_PROBES.lock().unwrap().iter().flatten().filter(|n| want(n)).cloned().collect();
    names.iter().filter_map(|n| probe_rect(n)).reduce(|a, b| a.union(b))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Wait(usize),
    Click(String),
    Key(Modifiers, Key),
    Until(String, usize),
    Dump,
    /// a side button of the mouse (1 / 2) over the active view
    Side(u8),
    /// typed text (form debounce test)
    Text(String),
    /// viewport input
    Press(Target, Modifiers),
    MoveBy(f32, f32, usize),
    MoveTo(Target, usize),
    Release,
    Drag(Target, f32, f32, usize, Modifiers),
    Rect(Target, Target, Modifiers),
    ClickAt(Target, Modifiers),
    /// right-click (cancels an armed tool)
    RClickAt(Target),
    Hover(Target),
    Frames(bool),
    /// camera yaw / pitch in degrees (view setup for a screenshot, not user input)
    Orbit(f32, f32),
    /// mouse wheel (points; + = zoom in) over a target
    Wheel(Target, f32),
    /// a short dump (undo, status, 3D selection, the UV editor line)
    UvDump,
    /// per-part triangle counts by LOD level (import round-trip checks)
    PartsDump,
    /// `kitdump`
    KitDump,
    /// `refdump` (reference images), `checkdump` (checks), `instdump` (instances),
    /// `bakedump` (AO bake)
    RefDump,
    CheckDump,
    /// wizard step-4 marked parts + their screen box in the active pane
    WizDump,
    InstDump,
    BakeDump,
    DocHash,
    /// `vmdump` (view menu, selection, undo, camera) and `rdrag:TARGET,DX,DY`
    /// (right-button drag = pan navigation)
    VmDump,
    RDrag(Target, f32, f32, Modifiers),
    /// middle drag; `wsdump` (workspace, answered by the app), `wsexport:` / `wsimport:PATH`
    MDrag(Target, f32, f32, Modifiers),
    WsDump,
    /// round 190: the rows of the tool strip and what waits behind its "more" button
    StripDump,
    /// `dummydump`
    DummyDump,
    /// `notesdump`
    NotesDump,
    /// `verifydump`
    VerifyDump,
    /// `launchdump` (start screen, product, presence), `aboutdump`
    LaunchDump,
    AboutDump,
    /// `updatedump`
    UpdateDump,
    /// `packdump`
    PackDump,
    /// `treedump`, every row of the scene tree with its kind
    TreeDump,
    WsExport(String),
    WsImport(String),
    /// `lockdump` (what is open, last refusal, export lock, batch rows);
    /// `dropfile:PATH` = a file dropped on the window (through egui's own drop input);
    /// `openfile:PATH` = File ▸ Open with that file picked (the Windows picker is not scriptable)
    LockDump,
    DropFile(String),
    OpenFile(String),
    /// `probes:PREFIX` = the controls with that probe prefix drawn in the last frame
    Probes(String),
    /// `shown:PREFIX` = values drawn in the last frame
    Shown(String),
    /// `importdump` = the last import report; `texdump` = the car's textures and the livery on it
    ImportDump,
    TexDump,
    /// text of the tool tip shown since the last `hover`
    TipDump,
    /// `rigdump` = joint of the selected part, slide preview, undo, document hash
    RigDump,
    LibDump,
    FleetDump,
    /// `sirendump` = pattern speed, measured step rate, lit lamps
    SirenDump,
    /// `motiondump` = direction, size and glow of every siren in the last frame
    MotionDump,
    /// `castdump` = the light the sirens cast in the last frame
    CastDump,
    /// `aimdump` = per siren: bone, delta, and where lens, glow and cast light point
    AimDump,
    CompareDump,
    LightDump,
    DoorDump,
    TemplateDump,
    /// `scriptsdump` = the question about add-on scripts, who is allowed, what was built
    ScriptsDump,
    /// `opendump` = the last folder or web page handed to Windows
    OpenDump,
    /// `visible:NAME` fails unless the control was drawn whole in the last frame
    Visible(String),
    /// `walk:...` (see `walk_ui::script`), `walkdump`
    Walk(crate::walk_ui::Scripted),
    WalkDump,
    /// `win:...`, the view in a window of its own (see `view_window::Scripted`)
    Window(crate::view_window::Scripted),
    /// `closewindow` = the window's X
    CloseWindow,
    /// `atools` = add-on tools: undo, document hash, overlays, findings by source
    AddonTools,
}

/// A pointer target: a probed widget or a point in the viewport (fractions).
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Probe(String),
    Viewport(f32, f32),
    /// fractions of a pane (index or view name)
    Pane(String, f32, f32),
    /// the first selected vertex as drawn in a pane
    SelVertex(String),
    /// `node@NAME` = where a node's origin is drawn in the active pane
    Node(String),
    /// `on@[PANE:]NODE[/MATERIAL]` = a point where the part (its faces of that material)
    /// is in front
    On(Option<String>, String, Option<String>),
}

fn parse_target(t: &str) -> Result<Target, String> {
    let t = t.trim();
    if let Some(p) = t.strip_prefix("node@") {
        return Ok(Target::Node(p.trim().to_string()));
    }
    if let Some(p) = t.strip_prefix("on@") {
        let (pane, p) = p.split_once(':').map_or((None, p), |(a, b)| (Some(a.trim().to_string()), b));
        let (node, mat) = p.split_once('/').map_or((p, None), |(a, b)| (a, Some(b.trim().to_string())));
        return if node.trim().is_empty() { Err(format!("{t}: expected on@[PANE:]NODE[/MATERIAL]")) } else { Ok(Target::On(pane, node.trim().to_string(), mat)) };
    }
    if let Some(p) = t.strip_prefix("selv@") {
        // where the first selected vertex is drawn in pane P
        return Ok(Target::SelVertex(p.trim().to_string()));
    }
    if let Some(v) = t.strip_prefix('@') {
        // `@PANE:fx/fy` = fractions of a pane (index 0..3 or a view name)
        let (pane, v) = match v.split_once(':') {
            Some((p, rest)) => (Some(p.trim().to_string()), rest),
            None => (None, v),
        };
        let (a, b) = v.split_once('/').ok_or(format!("{t}: expected @fx/fy"))?;
        let (fx, fy) = (a.trim().parse().map_err(|_| format!("{t}: bad number"))?, b.trim().parse().map_err(|_| format!("{t}: bad number"))?);
        Ok(match pane {
            Some(p) => Target::Pane(p, fx, fy),
            None => Target::Viewport(fx, fy),
        })
    } else if t.is_empty() {
        Err("empty target".into())
    } else {
        Ok(Target::Probe(t.to_string()))
    }
}

fn parse_mods(t: &str) -> Option<Modifiers> {
    let t = t.trim().to_ascii_lowercase();
    if let Some((a, b)) = t.split_once('+') {
        return Some(parse_mods(a)?.plus(parse_mods(b)?));
    }
    match t.as_str() {
        "shift" => Some(Modifiers::SHIFT),
        "ctrl" => Some(Modifiers::COMMAND),
        "alt" => Some(Modifiers::ALT),
        _ => None,
    }
}

/// Parse the viewport steps (None = not one of them).
fn parse_pointer(k: &str, v: &str, item: &str) -> Option<Result<Step, String>> {
    if !matches!(k, "press" | "move" | "moveto" | "release" | "drag" | "rect" | "clickat" | "rclickat" | "hover" | "frames" | "orbit" | "wheel" | "rdrag" | "mdrag") {
        return None;
    }
    let parts: Vec<&str> = v.split(',').map(str::trim).filter(|x| !x.is_empty()).collect();
    let mods = |i: usize| parts.get(i).and_then(|m| parse_mods(m)).unwrap_or(Modifiers::NONE);
    let num = |i: usize| -> Result<f32, String> { parts.get(i).ok_or(format!("{item}: missing number"))?.parse::<f32>().map_err(|_| format!("{item}: bad number")) };
    let tgt = |i: usize| -> Result<Target, String> { parse_target(parts.get(i).ok_or(format!("{item}: missing target"))?) };
    Some((|| -> Result<Step, String> {
        Ok(match k {
            "press" => Step::Press(tgt(0)?, mods(1)),
            "move" => Step::MoveBy(num(0)?, num(1)?, parts.get(2).and_then(|x| x.parse().ok()).unwrap_or(8)),
            "moveto" => Step::MoveTo(tgt(0)?, parts.get(1).and_then(|x| x.parse().ok()).unwrap_or(8)),
            "release" => Step::Release,
            "drag" => {
                let steps = parts.get(3).and_then(|x| x.parse().ok()).unwrap_or(10);
                let m = parts.iter().skip(3).find_map(|x| parse_mods(x)).unwrap_or(Modifiers::NONE);
                Step::Drag(tgt(0)?, num(1)?, num(2)?, steps, m)
            }
            "rect" => Step::Rect(tgt(0)?, tgt(1)?, mods(2)),
            "clickat" => Step::ClickAt(tgt(0)?, mods(1)),
            "rclickat" => Step::RClickAt(tgt(0)?),
            "hover" => Step::Hover(tgt(0)?),
            "orbit" => Step::Orbit(num(0)?, num(1)?),
            "wheel" => Step::Wheel(tgt(0)?, num(1)?),
            "rdrag" => Step::RDrag(tgt(0)?, num(1)?, num(2)?, mods(3)),
            "mdrag" => Step::MDrag(tgt(0)?, num(1)?, num(2)?, mods(3)),
            _ => Step::Frames(v.trim() != "stop"),
        })
    })())
}

/// Parse a script (`;`-separated items).
pub fn parse(script: &str) -> Result<Vec<Step>, String> {
    let mut out = vec![];
    for item in script.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let (k, v) = item.split_once(':').unwrap_or((item, ""));
        if let Some(r) = parse_pointer(k, v, item) {
            out.push(r?);
            continue;
        }
        out.push(match k {
            "wait" => Step::Wait(v.trim().parse::<usize>().map_err(|_| format!("{item}: bad number"))?.max(1)),
            "click" if !v.is_empty() => Step::Click(v.trim().to_string()),
            "key" => {
                let v = v.trim().to_ascii_lowercase();
                let (m, name) = match v.rsplit_once('+').and_then(|(m, n)| Some((parse_mods(m)?, n))) {
                    Some((m, n)) => (m, n.to_string()),
                    None => (Modifiers::NONE, v.clone()),
                };
                let key = match name.as_str() {
                    "escape" | "esc" => Key::Escape,
                    "enter" => Key::Enter,
                    "space" => Key::Space,
                    "tab" => Key::Tab,
                    "home" => Key::Home,
                    "delete" | "del" => Key::Delete,
                    "insert" => Key::Insert,
                    "up" => Key::ArrowUp,
                    "down" => Key::ArrowDown,
                    "left" => Key::ArrowLeft,
                    "right" => Key::ArrowRight,
                    "backspace" => Key::Backspace,
                    n if n.starts_with("numpad") => crate::keys::numpad_key(n).ok_or(format!("{item}: unknown key {n}"))?,
                    n => Key::from_name(&n.to_ascii_uppercase()).or_else(|| Key::from_name(n)).ok_or(format!("{item}: unknown key {n}"))?,
                };
                Step::Key(m, key)
            }
            "side" if matches!(v.trim(), "1" | "2") => Step::Side(v.trim().parse().unwrap()),
            "until" if !v.is_empty() => Step::Until(v.trim().to_string(), 3000),
            "dump" => Step::Dump,
            "uvdump" => Step::UvDump,
            "partsdump" => Step::PartsDump,
            "kitdump" => Step::KitDump,
            "refdump" => Step::RefDump,
            "checkdump" => Step::CheckDump,
            "wizdump" => Step::WizDump,
            "instdump" => Step::InstDump,
            "bakedump" => Step::BakeDump,
            "dochash" => Step::DocHash,
            "lockdump" => Step::LockDump,
            "dropfile" if !v.is_empty() => Step::DropFile(v.trim().to_string()),
            "openfile" if !v.is_empty() => Step::OpenFile(v.trim().to_string()),
            "vmdump" => Step::VmDump,
            "wsdump" => Step::WsDump,
            "stripdump" => Step::StripDump,
            "treedump" => Step::TreeDump,
            "dummydump" => Step::DummyDump,
            "notesdump" => Step::NotesDump,
            "verifydump" => Step::VerifyDump,
            "launchdump" => Step::LaunchDump,
            "aboutdump" => Step::AboutDump,
            "updatedump" => Step::UpdateDump,
            "packdump" => Step::PackDump,
            "wsexport" if !v.is_empty() => Step::WsExport(v.trim().to_string()),
            "wsimport" if !v.is_empty() => Step::WsImport(v.trim().to_string()),
            "atools" => Step::AddonTools,
            "walk" => Step::Walk(crate::walk_ui::script(v)?),
            "walkdump" => Step::WalkDump,
            "win" => Step::Window(crate::view_window::script(v)?),
            "closewindow" => Step::CloseWindow,
            "rigdump" => Step::RigDump,
            "libdump" => Step::LibDump,
            "fleetdump" => Step::FleetDump,
            "tipdump" => Step::TipDump,
            "sirendump" => Step::SirenDump,
            "motiondump" => Step::MotionDump,
            "castdump" => Step::CastDump,
            "aimdump" => Step::AimDump,
            "comparedump" => Step::CompareDump,
            "opendump" => Step::OpenDump,
            "lightdump" => Step::LightDump,
            "doordump" => Step::DoorDump,
            "templatedump" => Step::TemplateDump,
            "scriptsdump" => Step::ScriptsDump,
            "visible" if !v.is_empty() => Step::Visible(v.trim().to_string()),
            "probes" => Step::Probes(v.trim().to_string()),
            "shown" => Step::Shown(v.trim().to_string()),
            "importdump" => Step::ImportDump,
            "texdump" => Step::TexDump,
            "text" => Step::Text(v.to_string()),
            _ => return Err(format!("unknown ui-script item {item:?}")),
        });
    }
    Ok(out)
}

/// A scripted dropped file.
#[derive(Debug)]
struct ScriptDrop(std::path::PathBuf);

impl egui::DroppedFile for ScriptDrop {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[derive(Default)]
pub struct Runner {
    steps: Vec<Step>,
    /// queued raw-event frames of the current step
    frames: Vec<Vec<egui::Event>>,
    pub log: Vec<String>,
    started: bool,
    pub failed: bool,
    /// pointer position / held button + modifiers, frame-interval capture
    pointer: Option<Pos2>,
    held: Option<Modifiers>,
    timing: Option<Vec<std::time::Instant>>,
    /// scroll-into-view retries of the current click, and the probe rect seen at
    /// the previous retry (the click waits until it stops moving: egui animates scrolling)
    scrolls: u8,
    settle: Option<Rect>,
    /// input of the real mouse / keyboard that arrived while the script ran
    real: std::collections::BTreeMap<&'static str, usize>,
    real_told: bool,
    /// frames counted by the `UPFIT_SCRIPT_NOISE` test hook
    noise: usize,
    /// first scripted frame and the number of frames since, for the log
    first: Option<Instant>,
    count: u32,
}

/// A scripted run must not depend on where the user's mouse is. The window system
/// reports the real pointer (also when the window merely opens under it), key presses and the
/// focus to a scripted window like to any other; one real pointer move between a scripted press
/// and its release turns the click into a drag. Such events are taken out and counted by kind.
fn drop_real_input(events: &mut Vec<egui::Event>, count: &mut std::collections::BTreeMap<&'static str, usize>) {
    for e in events.drain(..) {
        let k = match e {
            E::PointerMoved(_) | E::MouseMoved(_) => "pointer moves",
            E::PointerButton { .. } => "buttons",
            E::PointerGone => "pointer left",
            E::MouseWheel { .. } | E::Zoom(_) | E::Rotate(_) | E::Touch { .. } => "wheel / touch",
            E::Key { .. } | E::Text(_) | E::Ime(_) | E::ModifiersChanged(_) | E::Copy | E::Cut | E::Paste(_) => "keys",
            _ => "other",
        };
        *count.entry(k).or_default() += 1;
    }
}

/// Does this run set its own frame rate instead of taking the display's? Only with a UI script.
pub fn own_pace(a: &crate::Args) -> bool {
    paced(a, std::env::var_os("UPFIT_SCRIPT_VSYNC").is_some())
}

fn paced(a: &crate::Args, wait_for_display: bool) -> bool {
    !a.ui_script.is_empty() && !a.no_vsync && !wait_for_display
}

/// Starts of the frames of a scripted run: 60 a second, like a common display.
#[derive(Default)]
struct Pace {
    /// planned start of the last frame
    last: Option<Instant>,
}

impl Pace {
    const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60);

    /// How long the frame that is ready at `now` has to wait. A late frame starts at once and the
    /// next one is counted from it: lost time is not made up with a burst of short frames.
    fn wait(&mut self, now: Instant) -> Duration {
        let start = self.last.map_or(now, |l| (l + Self::FRAME).max(now));
        self.last = Some(start);
        start - now
    }
}

static PACE: Mutex<Pace> = Mutex::new(Pace { last: None });

/// At the start of every frame: wait for its turn when the run keeps its own pace.
pub fn keep_pace(a: &crate::Args, raw: &mut egui::RawInput) {
    if own_pace(a) {
        let d = PACE.lock().unwrap().wait(Instant::now());
        std::thread::sleep(d);
        // the clock was read before the wait
        raw.time = raw.time.map(|t| t + d.as_secs_f64());
    }
}

static RUNNER: Mutex<Option<Runner>> = Mutex::new(None);

pub fn running() -> bool {
    RUNNER.lock().unwrap().as_ref().is_some_and(|r| !r.steps.is_empty() || !r.frames.is_empty())
}

pub fn take_log() -> Vec<String> {
    RUNNER.lock().unwrap().as_mut().map(|r| std::mem::take(&mut r.log)).unwrap_or_default()
}

fn until_met(st: &State, cond: &str) -> bool {
    let (c, n) = cond.split_once('=').unwrap_or((cond, ""));
    match c {
        "batch-finished" => {
            let want: usize = n.parse().unwrap_or(1);
            st.batch.q.jobs.iter().filter(|j| j.status.finished()).count() >= want
        }
        "batch-running" => st.batch.q.jobs.iter().any(|j| j.status == crate::batch_dialog::JobStatus::Running),
        "batch-done" => st.batch.q.phase == crate::batch_dialog::Phase::Done,
        "health" => st.health.report.is_some() && !st.health.busy(),
        "health-runs" => st.health.runs >= n.parse().unwrap_or(1) && !st.health.busy(),
        "preview" => st.library.presets.preview.is_some(),
        "topology" => !crate::subsel::busy(st),
        "mesh-idle" => !crate::modify_panel::busy(st) && !crate::subsel::busy(st),
        "fleet-idle" => !st.batch.fleet.running() && st.batch.fleet.last.is_some(),
        // was a second "batch-done" that could never be reached
        "batch-report" => st.batch.report.is_some() && !st.batch.busy(),
        "export-done" => st.export.idle(),
        // the import window has read its file and is waiting for an answer
        "import-ready" => st.import.job.is_none() && st.import.dlg.as_ref().is_some_and(|d| d.loaded.is_some()),
        "import-merged" => st.import.dlg.is_none() && st.import.merge.is_some(),
        "armed" => st.selmode.armed.is_some(),
        // AO bake worker
        "bake-done" => st.bake.job_running().not() && st.bake.done >= n.parse().unwrap_or(1),
        "bake-running" => st.bake.job_running(),
        "disarmed" => st.selmode.armed.is_none(),
        _ => crate::launcher::until(st, cond).or_else(|| crate::updates::until(st, cond)).or_else(|| crate::lod_panel::until(st, cond)).or_else(|| crate::addons_ui::until(st, cond)).or_else(|| crate::modkit_ui::until(st, cond)).or_else(|| crate::addon_tools::until(st, cond)).or_else(|| crate::verify_ui::until(st, cond)).or_else(|| crate::siren_speed::until(st, cond)).or_else(|| crate::compare_ui::until(st, cond)).or_else(|| crate::template_ui::until(st, cond)).or_else(|| crate::scripts_ui::until(st, cond)).or_else(|| crate::pack_ui::until(st, cond)).unwrap_or(true),
    }
}

pub fn dump(st: &State) -> String {
    let doc = st.scene.as_ref().and_then(|s| s.doc.as_ref());
    let sirens = doc
        .and_then(|d| d.prop("upfit.carcols.sirens"))
        .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
        .and_then(|v| v.get("sirens").and_then(|r| r.as_array()).map(|a| a.len()))
        .map(|n| n.to_string())
        .unwrap_or_else(|| "none".into());
    format!(
        "app undo depth {} ({}), redo {}; project journal depth {}; doc {} nodes / {} materials; siren rows {sirens}; preview open {}; batch {:?} {:?}; status {:?}",
        st.history.undo_depth(),
        st.history.undo_label().unwrap_or_default(),
        st.history.redo_depth(),
        st.project.as_ref().map(|p| p.undo_depth().to_string()).unwrap_or_else(|| "-".into()),
        doc.map(|d| d.nodes.len()).unwrap_or(0),
        doc.map(|d| d.materials.len()).unwrap_or(0),
        st.library.presets.preview.is_some(),
        st.batch.q.phase,
        st.batch.q.jobs.iter().map(|j| j.status.label()).collect::<Vec<_>>(),
        st.status
    )
}

/// Part of `dump`: selection counts, a hash of all mesh geometry (positions, normals,
/// indices, bit-exact: undo / redo must return to the same value), gizmo / Modify / feedback
/// state, and the slowest recent pick / drag / refresh timings.
pub fn mesh_dump(st: &State) -> String {
    use std::hash::{Hash, Hasher};
    let doc = st.scene.as_ref().and_then(|s| s.doc.as_ref());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let (mut nv, mut nt) = (0usize, 0usize);
    if let Some(d) = doc {
        for m in &d.meshes {
            for p in &m.positions {
                p.map(f32::to_bits).hash(&mut h);
            }
            m.indices.hash(&mut h);
            if let Some(n) = &m.normals {
                for x in n {
                    x.map(f32::to_bits).hash(&mut h);
                }
            }
            nv += m.positions.len();
            nt += m.indices.len() / 3;
        }
    }
    let (v, e, f) = st.sub.counts;
    let max = |v: &[f64]| v.iter().rev().take(400).copied().fold(0.0, f64::max);
    let of = |p: &str| -> Vec<f64> { st.sub.timing.iter().filter(|(w, _)| w.starts_with(p)).map(|x| x.1).collect() };
    let (pick, rect, topo) = (of("pick"), of("rect"), of("topology"));
    format!(
        "mesh: level {} sel v{v} e{e} f{f}; geometry hash {:016x} ({nv} verts, {nt} tris, {} nodes); {}; {}; {}; max ms: pick {:.2} ({} picks) rect {:.2} topology {:.2} drag-update {:.2} ({} updates) gradient {:.2} normals {:.2}",
        st.selection.mode.label(),
        h.finish(),
        doc.map(|d| d.nodes.len()).unwrap_or(0),
        crate::mesh_gizmo::dump(st),
        crate::modify_panel::dump(st),
        crate::mesh_edit::dump(st),
        max(&pick),
        pick.len(),
        max(&rect),
        max(&topo),
        max(&st.gizmo.drag_ms),
        st.gizmo.drag_ms.len(),
        max(&st.gizmo.gradient_ms),
        max(&st.modify.normals_ms),
    )
}

/// Hash of the stored selection (every level), so a script can prove a drag left
/// the selection alone.
pub fn sel_hash(st: &State) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    st.selection.nodes.hash(&mut h);
    st.selection.verts.hash(&mut h);
    st.selection.edges.hash(&mut h);
    st.selection.faces.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Hash of the whole document (props, node names / meshes / props, mesh geometry,
/// UVs, vertex colours, materials count): "nothing changed" / "undo restored it" checks.
pub fn doc_hash(st: &State) -> String {
    use std::hash::{Hash, Hasher};
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return "-".into() };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    d.props.hash(&mut h);
    for n in &d.nodes {
        n.name.hash(&mut h);
        n.mesh.hash(&mut h);
        n.parent.hash(&mut h);
        n.props.hash(&mut h);
    }
    for m in &d.meshes {
        for p in &m.positions {
            p.map(f32::to_bits).hash(&mut h);
        }
        m.indices.hash(&mut h);
        for u in &m.uvs {
            for x in u {
                x.map(f32::to_bits).hash(&mut h);
            }
        }
        m.colors.hash(&mut h);
    }
    d.materials.len().hash(&mut h);
    format!("{:016x}", h.finish())
}

/// The wizard's "parts that disappear" set and where it is on screen (box in the
/// active pane's image pixels: what `--screenshot` saves), for the measured see-through check.
pub fn wiz_dump(st: &State) -> String {
    let Some(s) = st.scene.as_ref() else { return "wizdump: no scene".into() };
    let set = &st.modkit.ghost;
    let (mut mn, mut mx) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
    for d in s.draws.iter().filter(|d| set.contains(&d.node)) {
        mn = mn.min(d.min);
        mx = mx.max(d.max);
    }
    let i = st.views.active;
    let r = st.views.panes[i].rect;
    let b = (mn.x <= mx.x).then(|| crate::views::projected_box(st, i, mn, mx)).flatten();
    let px = b.map(|b| format!("{:.0} {:.0} {:.0} {:.0}", b.left() - r.left(), b.top() - r.top(), b.right() - r.left(), b.bottom() - r.top())).unwrap_or_else(|| "-".into());
    let marked = s.draws.iter().filter(|d| set.contains(&d.node)).count();
    format!("wizdump: marked nodes {} draws {marked} | box px {px} | pane {:.0}x{:.0}", set.len(), r.width(), r.height())
}

/// From `raw_input_hook`: feed the next scripted frame. Returns true while running.
pub fn feed(st: &mut State, raw: &mut egui::RawInput) -> bool {
    rotate_frame_probes();
    // a scripted window is rarely the foreground one; text fields that keep their
    // buffer only while "focused" (Export tab: Title / Author) would drop the typed text
    if !st.args.ui_script.is_empty() {
        raw.focused = true;
    }
    let mut g = RUNNER.lock().unwrap();
    if g.is_none() {
        let mut r = Runner::default();
        for s in &st.args.ui_script {
            match parse(s) {
                Ok(v) => r.steps.extend(v),
                Err(e) => {
                    r.log.push(format!("ui-script: {e}"));
                    r.failed = true;
                }
            }
        }
        *g = Some(r);
    }
    let r = g.as_mut().unwrap();
    // only the script's own input reaches the app, until the run's picture is taken
    let busy = !r.steps.is_empty() || !r.frames.is_empty();
    if busy || !st.args.ui_script.is_empty() && (st.args.window_shot.is_some() || st.args.screenshot.is_some()) {
        // test hook: a hand on the mouse, as the window system would report it (every 3rd frame)
        if std::env::var_os("UPFIT_SCRIPT_NOISE").is_some() {
            r.noise += 1;
            if r.noise % 3 == 0 {
                let k = (r.noise / 3) as f32;
                raw.events.push(E::PointerMoved(Pos2::new(900.0 + (k % 7.0) * 15.0, 600.0 + (k % 5.0) * 11.0)));
            }
        }
        drop_real_input(&mut raw.events, &mut r.real);
    }
    if !busy {
        if !std::mem::replace(&mut r.real_told, true) && !st.args.ui_script.is_empty() {
            let n: usize = r.real.values().sum();
            let l = r.real.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", ");
            r.log.push(format!("real input while the script ran: {n} events kept away from the app [{l}]"));
            if let Some(t) = r.first {
                let s = t.elapsed().as_secs_f64();
                let how = if own_pace(&st.args) { "own pace" } else if st.args.no_vsync { "as fast as possible" } else { "pace of the display" };
                r.log.push(format!("script: {} frames in {s:.1} s, {:.1} ms each ({how})", r.count, s * 1000.0 / r.count.max(1) as f64));
            }
        }
        return false;
    }
    // wait for the app to settle (scene loaded, dialogs drawn) before the first step
    if !r.started {
        // also wait for the background sub-object topology (picking needs it)
        // an --open .yft waits in its file list (the script clicks Open)
        let waiting_dialog = st.import.dlg.is_some() || crate::pack_ui::active(st) || !st.import.reports.is_empty();
        if (st.scene.is_none() && st.args.open.is_some() && !waiting_dialog) || crate::subsel::busy(st) {
            return true;
        }
        r.started = true;
        r.steps.insert(0, Step::Wait(8));
    }
    r.first.get_or_insert_with(Instant::now);
    r.count += 1;
    if let Some(t) = r.timing.as_mut() {
        t.push(std::time::Instant::now());
    }
    if let Some(f) = (!r.frames.is_empty()).then(|| r.frames.remove(0)) {
        crate::view_window::route(f, raw);
        return true;
    }
    let step = r.steps.remove(0);
    match step {
        Step::Wait(n) => r.frames = vec![vec![]; n],
        Step::Click(name) => match probe_rect(&name) {
            // below / above the window (a long panel): scroll it into view, retry
            Some(rect) if hidden_by_scroll(rect, raw.screen_rect) && r.scrolls < 4 => {
                r.scrolls += 1;
                *WANT_SCROLL.lock().unwrap() = Some(name.clone());
                r.log.push(format!("click {name}: at ({:.0}, {:.0}), outside its panel's visible part - scrolling it into view (panels: {})", rect.center().x, rect.center().y, views_text()));
                r.settle = None;
                r.frames = vec![vec![]; 20];
                r.steps.insert(0, Step::Click(name));
            }
            // after a scroll: click only once the widget stopped moving
            Some(rect) if r.scrolls > 0 && r.scrolls < 12 && r.settle != Some(rect) => {
                r.scrolls += 1;
                r.settle = Some(rect);
                r.frames = vec![vec![]; 6];
                r.steps.insert(0, Step::Click(name));
            }
            Some(rect) => {
                r.scrolls = 0;
                r.settle = None;
                let p: Pos2 = rect.center();
                let btn = |down| E::PointerButton { pos: p, button: PointerButton::Primary, pressed: down, modifiers: Modifiers::NONE };
                r.frames = vec![vec![E::PointerMoved(p)], vec![btn(true)], vec![btn(false)], vec![], vec![]];
                r.log.push(format!("click {name} at ({:.0}, {:.0})", p.x, p.y));
            }
            None => {
                r.log.push(format!("click {name}: widget not on screen - step FAILED"));
                r.failed = true;
            }
        },
        Step::Side(n) => {
            let (p, button) = (st.viewport_rect.center(), if n == 1 { PointerButton::Extra1 } else { PointerButton::Extra2 });
            let b = |pressed| E::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE };
            r.frames = vec![vec![b(true)], vec![b(false)], vec![], vec![]];
            r.log.push(format!("mouse side button {n}"));
        }
        Step::Key(m, key) => {
            let press = |pressed| E::Key { key, physical_key: None, pressed, repeat: false, modifiers: m };
            // as egui does with the real keyboard: a clipboard event in place of the key press
            let ev = |pressed| match key {
                Key::C if pressed && m.command_only() => E::Copy,
                Key::X if pressed && m.command_only() => E::Cut,
                Key::V if pressed && m.command_only() => E::Paste("pasted".into()),
                _ => press(pressed),
            };
            r.frames = vec![vec![E::ModifiersChanged(m), ev(true)], vec![ev(false), E::ModifiersChanged(Modifiers::NONE)], vec![], vec![]];
            r.log.push(format!("key {}{key:?}", if m.command { "ctrl+" } else if m.shift { "shift+" } else if m.alt { "alt+" } else { "" }));
        }
        Step::Until(c, left) => {
            if !until_met(st, &c) {
                if left > 0 {
                    r.steps.insert(0, Step::Until(c, left - 1));
                } else {
                    r.log.push(format!("until {c}: timed out"));
                    r.failed = true;
                }
            } else {
                r.log.push(format!("until {c}: met"));
            }
        }
        Step::Dump => {
            // the UV editor's line (needs &mut: builds the UV topology cache)
            let uvd = if st.uv.parts.is_empty() && st.uv.canvas.iter().all(|r| !r.is_positive()) { "uv: -".to_string() } else { crate::uv_editor::dump(st) };
            r.log.push(format!(
                "dump: {} | {} | {} | {} | {} | {} | {} | sel-hash {} | dots: {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | status {:?}",
                dump(st),
                crate::lod_panel::dump(st),
                crate::addons_ui::dump(st),
                mesh_dump(st),
                crate::selected_mode::dump(st),
                crate::local_axis::dump(st),
                crate::pivot_helper::dump(st),
                sel_hash(st),
                st.sub.dots_info,
                crate::views::dump(st),
                crate::copy_ui::dump(st),
                uvd,
                crate::create_ui::dump(st),
                crate::lasso::dump(st),
                crate::patch_ui::dump(st),
                crate::disable::dump(st),
                crate::siren_number_ui::dump(st),
                crate::import_ui::dump(st),
                st.status
            ))
        }
        Step::PartsDump => r.log.push(crate::import_ui::parts_summary(st)),
        // mod kits + geometry hash + undo depth on one line
        Step::KitDump => r.log.push(format!("kitdump: undo {} ({}) | {} | {} | status {:?}", st.history.undo_depth(), st.history.undo_label().unwrap_or_default(), crate::modkit_ui::dump(st), mesh_dump(st).split(';').nth(1).unwrap_or("").trim(), st.status)),
        Step::WizDump => r.log.push(wiz_dump(st)),
        Step::TipDump => r.log.push(tip_dump()),
        Step::Shown(p) => r.log.push(shown_dump(&p)),
        Step::ImportDump => r.log.push(crate::import_ui::report_dump(st)),
        Step::TexDump => r.log.push(crate::meta_panel::texture_dump(st)),
        Step::Probes(p) => {
            let v = frame_probes(&p);
            r.log.push(format!("probes {p}: {} [{}] | modkits {} | undo {}", v.len(), v.join(", "), crate::modkit_ui::addon_dump(st), st.history.undo_depth()));
        }
        Step::VmDump => r.log.push(format!("{} | dochash {} | status {:?}", crate::view_menu::dump(st), doc_hash(st), st.status)),
        Step::LockDump => r.log.push(format!(
            "lockdump: {} | {} | batch {:?} [{}] batch-lock {} | undo {} ({})",
            crate::import_ui::lock_dump(st),
            crate::export_panel::lock_dump(st),
            st.batch.q.phase,
            st.batch.q.jobs.iter().map(|j| format!("{} {}{}", j.name, j.status.label(), if j.locked { " LOCKED" } else { "" })).collect::<Vec<_>>().join(", "),
            st.batch.lock,
            st.history.undo_depth(),
            st.history.undo_label().unwrap_or_default(),
        )),
        Step::DropFile(p) => {
            raw.dropped_files.push(std::sync::Arc::new(ScriptDrop(p.clone().into())));
            r.frames = vec![vec![]; 4];
            r.log.push(format!("drop file {p}"));
        }
        Step::NotesDump => {
            let l = crate::notes_ui::dump(st);
            r.log.push(l);
        }
        Step::VerifyDump => r.log.push(crate::verify_ui::dump(st)),
        Step::LaunchDump => r.log.push(crate::launcher::dump(st)),
        Step::AboutDump => r.log.push(crate::about::dump(st)),
        Step::UpdateDump => r.log.push(crate::updates::dump(st)),
        Step::PackDump => r.log.push(crate::pack_ui::dump(st)),
        Step::DummyDump => r.log.push(crate::dummy_ui::dump(st)),
        Step::TreeDump => {
            r.log.push(crate::tree::dump(st));
        }
        Step::StripDump => r.log.push(crate::strip::dump(st)),
        Step::WsDump => {
            st.ws.request = Some("wsdump");
            r.frames = vec![vec![]; 2];
        }
        Step::WsExport(p) => {
            st.ws.todo.push(crate::workspace::Todo::Export(p.into()));
            r.frames = vec![vec![]; 3];
        }
        Step::WsImport(p) => {
            st.ws.todo.push(crate::workspace::Todo::Import(p.into()));
            r.frames = vec![vec![]; 6];
        }
        Step::OpenFile(p) => {
            if let Some(ctx) = st.modify_ctx() {
                st.open(&ctx, p.clone().into());
            }
            r.frames = vec![vec![]; 4];
            r.log.push(format!("open file {p}"));
        }
        Step::LibDump => r.log.push(crate::library_panel::dump(st)),
        Step::FleetDump => r.log.push(crate::fleet::dump(st)),
        Step::SirenDump => r.log.push(crate::siren_speed::dump(st)),
        Step::MotionDump => r.log.push(crate::siren_motion::dump(st)),
        Step::CastDump => r.log.push(crate::siren_cast::dump(st)),
        Step::AimDump => r.log.extend(crate::siren_motion::aim_dump(st).lines().map(String::from)),
        Step::CompareDump => r.log.push(crate::compare_ui::dump(st)),
        Step::OpenDump => r.log.push(crate::shell::dump()),
        Step::LightDump => r.log.push(crate::light_tools::dump(st)),
        Step::DoorDump => r.log.push(crate::door_ui::dump(st)),
        Step::TemplateDump => r.log.push(crate::template_ui::dump(st)),
        Step::ScriptsDump => r.log.push(crate::scripts_ui::dump(st)),
        Step::Visible(n) => {
            let drawn = frame_probes(&n).contains(&n);
            let whole = VISIBLE.lock().unwrap().as_ref().and_then(|m| m.get(&n).copied()).unwrap_or(false);
            let ok = drawn && whole;
            r.failed |= !ok;
            r.log.push(format!("visible {n}: {}", if ok { "yes" } else if drawn { "cut off - step FAILED" } else { "not drawn - step FAILED" }));
        }
        Step::RigDump => {
            let l = crate::bones_panel::dump(st);
            r.log.push(l)
        }
        Step::Walk(w) => {
            w.run(st);
            r.frames = w.frames;
        }
        Step::Window(w) => {
            r.log.push(w.run(st, raw));
            r.frames = vec![vec![]; 4];
        }
        Step::WalkDump => r.log.push(crate::walk_ui::dump(st)),
        // the event the window library sends for the X, Alt+F4 and the taskbar's "Close window"
        Step::CloseWindow => raw.viewports.entry(raw.viewport_id).or_default().events.push(egui::ViewportEvent::Close),
        Step::AddonTools => r.log.push(crate::addon_tools::dump(st)),
        Step::DocHash => r.log.push(format!(
            "dochash: {} | nodes {} | meshes {} | undo {} ({}) | refimages {} | status {:?}",
            doc_hash(st),
            st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| d.nodes.len()).unwrap_or(0),
            st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| d.meshes.len()).unwrap_or(0),
            st.history.undo_depth(),
            st.history.undo_label().unwrap_or_default(),
            st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| crate::parity_api::ref_images(d).len()).unwrap_or(0),
            st.status
        )),
        Step::BakeDump => r.log.push(format!("{} | status {:?}", crate::bake_ui::dump(st), st.status)),
        Step::InstDump => {
            let l = format!("{} | {} | status {:?}", crate::instance_ui::dump(st), mesh_dump(st).split(';').nth(1).unwrap_or("").trim(), st.status);
            r.log.push(l)
        }
        Step::CheckDump => {
            let l = format!("{} | {} | status {:?}", crate::checks_ui::dump(st), mesh_dump(st).split(';').nth(1).unwrap_or("").trim(), st.status);
            r.log.push(l)
        }
        Step::RefDump => r.log.push(format!("{} | {} | status {:?}", crate::refimage_ui::dump(st), mesh_dump(st).split(';').nth(1).unwrap_or("").trim(), st.status)),
        Step::UvDump => {
            let uvd = crate::uv_editor::dump(st);
            let (v, e, f) = st.sub.counts;
            r.log.push(format!(
                "uvdump: undo {} ({}), redo {} | status {:?} | 3D level {} sel v{v} e{e} f{f} faces-by-node {:?} | views layout {} pair {} active {} | {uvd}",
                st.history.undo_depth(),
                st.history.undo_label().unwrap_or_default(),
                st.history.redo_depth(),
                st.status,
                st.selection.mode.label(),
                st.selection.faces.iter().map(|(n, s)| (*n, s.len())).collect::<Vec<_>>(),
                if st.views.quad { "split" } else { "single" },
                st.views.is_pair(),
                st.views.panes[st.views.active].kind.label(),
            ));
        }
        Step::Text(t) => {
            r.frames = vec![vec![E::Text(t.clone())], vec![], vec![]];
            r.log.push(format!("text {t:?}"));
        }
        step => pointer_step(st, r, step),
    }
    true
}

fn resolve(st: &State, t: &Target) -> Option<Pos2> {
    match t {
        Target::Probe(n) => probe_rect(n).map(|r| r.center()),
        Target::Viewport(fx, fy) => {
            let v = st.viewport_rect;
            (v.width() > 1.0).then(|| Pos2::new(v.left() + fx * v.width(), v.top() + fy * v.height()))
        }
        Target::Pane(p, fx, fy) => crate::views::pane_point(st, p, *fx, *fy),
        Target::SelVertex(p) => crate::views::sel_point(st, p),
        Target::Node(name) => {
            let s = st.scene.as_ref()?;
            let n = s.nodes.iter().position(|x| x.name == *name)?;
            crate::views::project(st, st.views.active, s.nodes[n].world.w_axis.truncate())
        }
        Target::On(pane, node, mat) => {
            let i = pane.as_ref().map_or(Some(st.views.active), |p| crate::views::pane_index(st, p))?;
            crate::views::part_point(st, i, node, mat.as_deref())
        }
    }
}

/// Viewport input: queue the raw-event frames of one pointer step.
fn pointer_step(st: &mut State, r: &mut Runner, step: Step) {
    let btn = |p: Pos2, down: bool, m: Modifiers| E::PointerButton { pos: p, button: PointerButton::Primary, pressed: down, modifiers: m };
    let path = |a: Pos2, b: Pos2, n: usize| -> Vec<Vec<egui::Event>> { (1..=n.max(1)).map(|k| vec![E::PointerMoved(a + (b - a) * (k as f32 / n.max(1) as f32))]).collect() };
    let fail = |r: &mut Runner, what: String| {
        r.log.push(format!("{what}: target not on screen - step FAILED"));
        r.failed = true;
    };
    match step {
        Step::Press(t, m) => match resolve(st, &t) {
            Some(p) => {
                r.frames = vec![vec![E::ModifiersChanged(m), E::PointerMoved(p)], vec![btn(p, true, m)], vec![]];
                r.pointer = Some(p);
                r.held = Some(m);
                r.log.push(format!("press {t:?} at ({:.0}, {:.0})", p.x, p.y));
            }
            None => fail(r, format!("press {t:?}")),
        },
        Step::MoveBy(dx, dy, n) => {
            let a = r.pointer.unwrap_or(st.viewport_rect.center());
            let b = a + egui::vec2(dx, dy);
            r.frames = path(a, b, n);
            r.frames.push(vec![]);
            r.pointer = Some(b);
            r.log.push(format!("move by ({dx}, {dy}) to ({:.0}, {:.0})", b.x, b.y));
        }
        Step::MoveTo(t, n) => match resolve(st, &t) {
            Some(b) => {
                let a = r.pointer.unwrap_or(b);
                r.frames = path(a, b, n);
                r.frames.push(vec![]);
                r.pointer = Some(b);
                r.log.push(format!("move to {t:?}"));
            }
            None => fail(r, format!("moveto {t:?}")),
        },
        Step::Release => {
            let p = r.pointer.unwrap_or(st.viewport_rect.center());
            let m = r.held.take().unwrap_or(Modifiers::NONE);
            r.frames = vec![vec![btn(p, false, m)], vec![E::ModifiersChanged(Modifiers::NONE)], vec![], vec![]];
            r.log.push("release".into());
        }
        Step::Drag(t, dx, dy, n, m) => match resolve(st, &t) {
            Some(a) => {
                let b = a + egui::vec2(dx, dy);
                let mut f = vec![vec![E::ModifiersChanged(m), E::PointerMoved(a)], vec![btn(a, true, m)]];
                f.extend(path(a, b, n));
                f.push(vec![btn(b, false, m)]);
                f.push(vec![E::ModifiersChanged(Modifiers::NONE)]);
                f.extend([vec![], vec![]]);
                r.frames = f;
                r.pointer = Some(b);
                r.log.push(format!("drag {t:?} by ({dx}, {dy}) from ({:.0}, {:.0})", a.x, a.y));
            }
            None => fail(r, format!("drag {t:?}")),
        },
        Step::Rect(ta, tb, m) => match (resolve(st, &ta), resolve(st, &tb)) {
            (Some(a), Some(b)) => {
                let mut f = vec![vec![E::ModifiersChanged(m), E::PointerMoved(a)], vec![btn(a, true, m)]];
                f.extend(path(a, b, 10));
                f.push(vec![btn(b, false, m)]);
                f.push(vec![E::ModifiersChanged(Modifiers::NONE)]);
                f.extend([vec![], vec![], vec![]]);
                r.frames = f;
                r.pointer = Some(b);
                r.log.push(format!("rect ({:.0}, {:.0}) -> ({:.0}, {:.0})", a.x, a.y, b.x, b.y));
            }
            _ => fail(r, format!("rect {ta:?} {tb:?}")),
        },
        Step::ClickAt(t, m) => match resolve(st, &t) {
            Some(p) => {
                r.frames = vec![vec![E::ModifiersChanged(m), E::PointerMoved(p)], vec![btn(p, true, m)], vec![btn(p, false, m)], vec![E::ModifiersChanged(Modifiers::NONE)], vec![], vec![]];
                r.pointer = Some(p);
                r.log.push(format!("click at {t:?} ({:.0}, {:.0})", p.x, p.y));
            }
            None => fail(r, format!("clickat {t:?}")),
        },
        Step::RClickAt(t) => match resolve(st, &t) {
            Some(p) => {
                let b = |down| E::PointerButton { pos: p, button: PointerButton::Secondary, pressed: down, modifiers: Modifiers::NONE };
                r.frames = vec![vec![E::PointerMoved(p)], vec![b(true)], vec![b(false)], vec![], vec![]];
                r.pointer = Some(p);
                r.log.push(format!("right-click at {t:?} ({:.0}, {:.0})", p.x, p.y));
            }
            None => fail(r, format!("rclickat {t:?}")),
        },
        step @ (Step::RDrag(..) | Step::MDrag(..)) => {
            let (button, t, dx, dy, m) = match step {
                Step::RDrag(t, x, y, m) => (PointerButton::Secondary, t, x, y, m),
                Step::MDrag(t, x, y, m) => (PointerButton::Middle, t, x, y, m),
                _ => unreachable!(),
            };
            match resolve(st, &t) {
            Some(a) => {
                let b = a + egui::vec2(dx, dy);
                let rb = |p: Pos2, down| E::PointerButton { pos: p, button, pressed: down, modifiers: m };
                let mut f = vec![vec![E::PointerMoved(a), E::ModifiersChanged(m)], vec![rb(a, true)]];
                f.extend(path(a, b, 10));
                f.push(vec![rb(b, false), E::ModifiersChanged(Modifiers::NONE)]);
                f.extend([vec![], vec![], vec![]]);
                r.frames = f;
                r.pointer = Some(b);
                r.log.push(format!("{} {t:?} by ({dx}, {dy})", if button == PointerButton::Middle { "middle-drag" } else { "right-drag" }));
            }
            None => fail(r, format!("rdrag {t:?}")),
            }
        }
        Step::Hover(t) => match resolve(st, &t) {
            Some(p) => {
                *TIP.lock().unwrap() = None;
                r.frames = vec![vec![E::PointerMoved(p)], vec![], vec![]];
                r.pointer = Some(p);
                r.log.push(format!("hover {t:?}"));
            }
            None => fail(r, format!("hover {t:?}")),
        },
        Step::Wheel(t, amount) => match resolve(st, &t) {
            Some(p) => {
                let wheel = E::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, amount), phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE, source: egui::MouseWheelSource::Wheel };
                r.frames = vec![vec![E::PointerMoved(p)], vec![wheel], vec![], vec![], vec![], vec![], vec![], vec![]];
                r.pointer = Some(p);
                r.log.push(format!("wheel {amount} at {t:?}"));
            }
            None => fail(r, format!("wheel {t:?}")),
        },
        Step::Orbit(y, p) => {
            st.cam.yaw = y.to_radians();
            st.cam.pitch = p.to_radians();
            st.viewport_dirty = true;
            r.frames = vec![vec![], vec![]];
            r.log.push(format!("orbit {y}, {p}"));
        }
        Step::Frames(true) => {
            r.timing = Some(Vec::new());
            r.log.push("frames: start".into());
        }
        Step::Frames(false) => {
            let t = r.timing.take().unwrap_or_default();
            let mut iv: Vec<f64> = t.windows(2).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).collect();
            iv.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let avg = iv.iter().sum::<f64>() / iv.len().max(1) as f64;
            let p99 = iv.get(((iv.len() as f64 - 1.0) * 0.99) as usize).copied().unwrap_or(0.0);
            r.log.push(format!("frames: {} intervals, avg {avg:.2} ms, p99 {p99:.2} ms, max {:.2} ms", iv.len(), iv.last().copied().unwrap_or(0.0)));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_parsing() {
        let s = parse("wait:3; click:preset_apply ;key:ctrl+z;key:escape;until:batch-finished=1;dump").unwrap();
        assert_eq!(s[0], Step::Wait(3));
        assert_eq!(s[1], Step::Click("preset_apply".into()));
        assert_eq!(s[2], Step::Key(Modifiers::COMMAND, Key::Z));
        assert_eq!(s[3], Step::Key(Modifiers::NONE, Key::Escape));
        assert_eq!(s[4], Step::Until("batch-finished=1".into(), 3000));
        assert_eq!(s[5], Step::Dump);
        assert!(parse("jump:3").is_err());
        // viewport steps
        let s = parse("rect:@0.3/0.4,@0.6/0.55,shift;drag:gizmo_axis_y,0,-40;press:gizmo_free;move:10,0,4;release;clickat:@0.5/0.5,ctrl;frames:start;frames:stop").unwrap();
        assert_eq!(s[0], Step::Rect(Target::Viewport(0.3, 0.4), Target::Viewport(0.6, 0.55), Modifiers::SHIFT));
        assert_eq!(s[1], Step::Drag(Target::Probe("gizmo_axis_y".into()), 0.0, -40.0, 10, Modifiers::NONE));
        assert_eq!(s[3], Step::MoveBy(10.0, 0.0, 4));
        assert_eq!(s[4], Step::Release);
        assert_eq!(s[5], Step::ClickAt(Target::Viewport(0.5, 0.5), Modifiers::COMMAND));
        assert_eq!(s[7], Step::Frames(false));
        assert_eq!(parse("rclickat:@0.5/0.5").unwrap()[0], Step::RClickAt(Target::Viewport(0.5, 0.5)));
        // the point is looked up on the part, names keep their spaces and brackets
        assert_eq!(parse("clickat:on@windscreen_L0").unwrap()[0], Step::ClickAt(Target::On(None, "windscreen_L0".into(), None), Modifiers::NONE));
        assert_eq!(parse("clickat:on@persp:[wheel_lf]/car_emissives 2,ctrl").unwrap()[0], Step::ClickAt(Target::On(Some("persp".into()), "[wheel_lf]".into(), Some("car_emissives 2".into())), Modifiers::COMMAND));
        assert!(parse("clickat:on@persp:").is_err());
        assert!(parse("rect:@0.3").is_err());
        assert!(parse("wait:x").is_err());
    }

    #[test]
    fn only_a_scripted_run_sets_its_own_pace() {
        let scripted = crate::Args { ui_script: vec!["wait:3".into()], ..Default::default() };
        assert!(paced(&scripted, false));
        assert!(!paced(&scripted, true));
        assert!(!paced(&crate::Args { no_vsync: true, ..scripted }, false));
        // a user's start, a bare screenshot and a benchmark take the display's rate
        assert!(!paced(&crate::Args::default(), false));
        assert!(!paced(&crate::Args { window_shot: Some("a.png".into()), bench: Some(4.0), ..Default::default() }, false));
    }

    #[test]
    fn frames_of_a_scripted_run_are_a_sixtieth_apart() {
        let (t, ms) = (Instant::now(), Duration::from_millis);
        let mut p = Pace::default();
        assert_eq!(p.wait(t), Duration::ZERO);
        // ready after 5 ms: waits for the rest
        assert_eq!(p.wait(t + ms(5)), Pace::FRAME - ms(5));
        // a slow frame starts at once, and the next one a full frame after it
        assert_eq!(p.wait(t + ms(100)), Duration::ZERO);
        assert_eq!(p.wait(t + ms(101)), Pace::FRAME - ms(1));
        // short frames add up to 60 a second
        let mut now = t + ms(200);
        for _ in 0..61 {
            now += p.wait(now) + ms(2);
        }
        assert!((now - ms(202) - t).abs_diff(ms(1000)) < ms(1));
    }

    #[test]
    fn real_input_never_reaches_a_scripted_app() {
        // a real pointer move between press and release made a drag of the click
        let key = E::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let mut ev = vec![E::PointerMoved(Pos2::ZERO), key, E::PointerGone, E::PointerMoved(Pos2::ZERO), E::WindowFocused(false)];
        let mut n = Default::default();
        drop_real_input(&mut ev, &mut n);
        assert!(ev.is_empty());
        assert_eq!((n["pointer moves"], n["keys"], n["pointer left"], n["other"]), (2, 1, 1, 1));
    }

    #[test]
    fn text_step_and_conditions() {
        // typed text for the form debounce test; LOD / add-on until-conditions
        let s = parse("click:addon_field_names;text:police5, police6;until:lod-done;until:addon-idle").unwrap();
        assert_eq!(s[1], Step::Text("police5, police6".into()));
        assert_eq!(s[2], Step::Until("lod-done".into(), 3000));
        assert_eq!(s[3], Step::Until("addon-idle".into(), 3000));
    }
}
