//! The action registry, the keymap and the mouse navigation style.
//!
//! * [`ACTIONS`] is the one list of everything a key can do: id, title, category, where it
//!   applies ([`Ctx`]) and the default keys in each preset (Upfit / ZModeler / Blender).
//! * [`Keymap`] = a preset plus the user's changes. [`take`] is the one place that turns a key
//!   press into an action; panels ask for an action id, never for a key.
//! * [`NavStyle`] = which mouse button + modifier orbits / pans / zooms, as data.
//!
//! The Upfit preset keeps the older rule "extra Shift / Alt are ignored" (`loose`), except that
//! a more specific binding of another action wins (Shift+G is the rectangle, not the grid). The
//! ZModeler and Blender presets match modifiers exactly.
//!
//! On a Mac the key called `Ctrl` here is Cmd, and texts say so ([`words`], [`Chord::show`]). A saved keymap always says
//! `Ctrl`, so the same file works on every system. The physical Ctrl key works too, and is the only way to the few keys
//! that macOS keeps for itself ([`mac_keeps`]).
//!
//! Sources: Blender 4.2 manual (`interface/keymap/blender_default.html`,
//! `editors/3dview/navigate/*.html`), ZModeler's own lesson pages (`zmodeler2.com/docs/program/
//! lessons/basics/les1_views.html`, `fulltutor/bf_step1.html`). The
//! ZModeler column follows the hotkey table of a ZModeler user wherever that names a key.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use eframe::egui::{self, Event, InputState, Key, Modifiers};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    #[default]
    Upfit,
    Zmodeler,
    Blender,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Upfit, Preset::Zmodeler, Preset::Blender];
    pub fn label(self) -> &'static str {
        ["Upfit", "ZModeler", "Blender"][self as usize]
    }
}

/// Where a binding applies. Two actions may share a key when their contexts never overlap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ctx {
    /// everywhere
    Global,
    /// the 3D views, at any selection level
    View,
    /// the 3D views at Object level only
    Object,
    /// the 3D views at vertex / edge / polygon / element level only
    Sub,
    /// while a tool is in progress (it sees the key first)
    Modal,
    /// pointer over the UV editor
    Uv,
    /// the siren pattern grid has the keyboard
    Siren,
}

impl Ctx {
    pub fn label(self) -> &'static str {
        match self {
            Ctx::Global => "Everywhere",
            Ctx::View => "3D views",
            Ctx::Object => "3D views, Object level",
            Ctx::Sub => "3D views, vertex / edge / face levels",
            Ctx::Modal => "While a tool is running",
            Ctx::Uv => "UV editor",
            Ctx::Siren => "Siren pattern grid",
        }
    }
    /// Can both be waiting for the same key press?
    pub fn overlaps(self, o: Ctx) -> bool {
        use Ctx::*;
        match (self, o) {
            (a, b) if a == b => true,
            (Modal, _) | (_, Modal) => false,
            (Global, _) | (_, Global) => true,
            (View, Object | Sub) | (Object | Sub, View) => true,
            _ => false,
        }
    }
}

pub struct Action {
    pub id: &'static str,
    pub title: &'static str,
    pub cat: &'static str,
    pub ctx: Ctx,
    /// default keys per preset, space-separated
    pub keys: [&'static str; 3],
    /// what it does, one short line (tool tip, command search, key editor)
    pub desc: &'static str,
}

mod actions;
pub use actions::ACTIONS;


pub fn index(id: &str) -> Option<usize> {
    ACTIONS.iter().position(|x| x.id == id)
}

pub fn action(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|x| x.id == id)
}

// ------------------------------------------------------------------------------ chords

/// One key with modifiers. Numpad keys are carried as F21..F34 (egui has no numpad keys, see
/// [`split_numpad`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

const MAC: bool = cfg!(target_os = "macos");

/// A text for the user that names keys: on a Mac "Ctrl" becomes "Cmd", elsewhere it stays as it is.
pub fn words(text: impl Into<String>) -> String {
    words_on(MAC, text.into())
}

fn words_on(mac: bool, text: String) -> String {
    if mac { text.replace("Ctrl", "Cmd") } else { text }
}

/// Cmd shortcuts that macOS or every Mac program uses for itself: hide, minimise, quit, close, Spotlight, the program
/// switcher, screenshots. With Cmd they are never Upfit's; with the physical Ctrl key they are.
/// Source: <https://support.apple.com/102650>.
fn mac_keeps(c: &Chord) -> bool {
    c.ctrl
        && match c.key {
            Key::Space | Key::Tab | Key::Q => true,
            Key::H | Key::M | Key::W => !c.shift,
            Key::Num3 | Key::Num4 | Key::Num5 => c.shift,
            _ => false,
        }
}

const NUMPAD: [(&str, Key); 14] = [
    ("Numpad0", Key::F21),
    ("Numpad1", Key::F22),
    ("Numpad2", Key::F23),
    ("Numpad3", Key::F24),
    ("Numpad4", Key::F25),
    ("Numpad5", Key::F26),
    ("Numpad6", Key::F27),
    ("Numpad7", Key::F28),
    ("Numpad8", Key::F29),
    ("Numpad9", Key::F30),
    ("NumpadPeriod", Key::F31),
    ("NumpadPlus", Key::F32),
    ("NumpadMinus", Key::F33),
    ("NumpadSlash", Key::F34),
];

pub fn numpad_key(name: &str) -> Option<Key> {
    NUMPAD.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|x| x.1)
}

/// The two side buttons of the mouse, carried as keys (see [`side_buttons`]).
const SIDE: [(&str, Key, egui::PointerButton); 2] = [("Mouse4", Key::F19, egui::PointerButton::Extra1), ("Mouse5", Key::F20, egui::PointerButton::Extra2)];

/// Mouse side buttons become key presses, so the keymap (and the key editor) can use them.
pub fn side_buttons(raw: &mut egui::RawInput) {
    for e in &mut raw.events {
        if let Event::PointerButton { button, pressed, modifiers, .. } = *e {
            if let Some(s) = SIDE.iter().find(|s| s.2 == button) {
                *e = Event::Key { key: s.1, physical_key: None, pressed, repeat: false, modifiers };
            }
        }
    }
}

fn is_numpad(k: Key) -> bool {
    NUMPAD.iter().any(|(_, x)| *x == k)
}

/// Symbols whose own glyph may need Shift on some keyboards: Shift is ignored for them.
fn symbol(k: Key) -> bool {
    matches!(k, Key::Plus | Key::Equals | Key::Minus | Key::Period | Key::Comma | Key::Slash | Key::OpenBracket | Key::CloseBracket)
}

impl Chord {
    pub fn parse(s: &str) -> Option<Chord> {
        let mut c = Chord { key: Key::A, ctrl: false, shift: false, alt: false };
        let parts: Vec<&str> = s.trim().split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
        let (name, mods) = parts.split_last()?;
        for m in mods {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" => c.ctrl = true,
                "shift" => c.shift = true,
                "alt" => c.alt = true,
                _ => return None,
            }
        }
        c.key = match *name {
            "Plus" => Key::Plus,
            "Equals" => Key::Equals,
            "Minus" => Key::Minus,
            "Period" => Key::Period,
            "Comma" => Key::Comma,
            "Slash" => Key::Slash,
            "OpenBracket" => Key::OpenBracket,
            "CloseBracket" => Key::CloseBracket,
            n => numpad_key(n).or_else(|| SIDE.iter().find(|s| s.0 == n).map(|s| s.1)).or_else(|| Key::from_name(n))?,
        };
        Some(c)
    }

    pub fn from_event(key: Key, m: Modifiers) -> Chord {
        let key = if key == TAB_ALIAS { Key::Tab } else { key };
        Chord { key, ctrl: m.command || m.ctrl, shift: m.shift && !symbol(key), alt: m.alt }
    }

    /// The chord of an event that presses a key.
    pub fn pressed(e: &Event) -> Option<Chord> {
        Chord::pressed_on(MAC, e)
    }

    fn pressed_on(mac: bool, e: &Event) -> Option<Chord> {
        let clipboard = |key| Some(Chord { key, ctrl: true, shift: false, alt: false });
        match e {
            Event::Key { key, pressed: true, modifiers, .. } => {
                let c = Chord::from_event(*key, *modifiers);
                (!(mac && modifiers.command && !modifiers.ctrl && mac_keeps(&c))).then_some(c)
            }
            // egui sends these instead of the key press, not in addition to it
            Event::Copy => clipboard(Key::C),
            Event::Cut => clipboard(Key::X),
            Event::Paste(_) | Event::PasteImage(_) => clipboard(Key::V),
            _ => None,
        }
    }

    fn mods(&self) -> u32 {
        self.ctrl as u32 + self.shift as u32 + self.alt as u32
    }

    /// Does a pressed key with these modifiers trigger the chord?
    fn hit(&self, ev: &Chord, loose: bool) -> bool {
        if self.key != ev.key || self.ctrl != ev.ctrl {
            return false;
        }
        if loose {
            (!self.shift || ev.shift) && (!self.alt || ev.alt)
        } else {
            self.shift == ev.shift && self.alt == ev.alt
        }
    }

    /// Text for menus and tooltips (`Ctrl+Shift+Z`, `Num 1`).
    pub fn show(&self) -> String {
        self.show_on(MAC)
    }

    fn show_on(&self, mac: bool) -> String {
        let k = match self.key {
            Key::Plus => "+".into(),
            Key::Equals => "=".into(),
            Key::Minus => "-".into(),
            Key::Period => ".".into(),
            Key::Comma => ",".into(),
            Key::Slash => "/".into(),
            Key::OpenBracket => "[".into(),
            Key::CloseBracket => "]".into(),
            Key::Escape => "Esc".into(),
            Key::Delete => "Del".into(),
            Key::Insert => "Ins".into(),
            Key::Backtick => "`".into(),
            Key::F19 => "Mouse 4".into(),
            Key::F20 => "Mouse 5".into(),
            k => match NUMPAD.iter().find(|(_, x)| *x == k) {
                Some((n, _)) => format!("Num {}", match n.trim_start_matches("Numpad") {
                    "Period" => ".",
                    "Plus" => "+",
                    "Minus" => "-",
                    "Slash" => "/",
                    d => d,
                }),
                None => k.name().to_string(),
            },
        };
        words_on(mac && !mac_keeps(self), self.with_mods(&k))
    }

    fn with_mods(&self, k: &str) -> String {
        format!("{}{}{}{k}", if self.ctrl { "Ctrl+" } else { "" }, if self.shift { "Shift+" } else { "" }, if self.alt { "Alt+" } else { "" })
    }
}

impl std::fmt::Display for Chord {
    /// The file form; `Chord::parse` reads it back.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let k = match self.key {
            Key::Plus => "Plus",
            Key::Equals => "Equals",
            Key::Minus => "Minus",
            Key::Period => "Period",
            Key::Comma => "Comma",
            Key::Slash => "Slash",
            Key::OpenBracket => "OpenBracket",
            Key::CloseBracket => "CloseBracket",
            k => NUMPAD.iter().find(|(_, x)| *x == k).map(|x| x.0).or_else(|| SIDE.iter().find(|s| s.1 == k).map(|s| s.0)).unwrap_or(k.name()),
        };
        write!(f, "{}", self.with_mods(k))
    }
}

fn parse_list(s: &str) -> Vec<Chord> {
    s.split_whitespace().filter_map(Chord::parse).collect()
}

// ------------------------------------------------------------------------------ keymap

#[derive(Clone, Debug, PartialEq)]
pub struct Keymap {
    pub base: Preset,
    /// the user's changes: action id -> keys (empty = unbound)
    pub changes: BTreeMap<String, Vec<Chord>>,
    binds: Vec<Vec<Chord>>,
}

impl Default for Keymap {
    fn default() -> Self {
        Keymap::preset(Preset::Upfit)
    }
}

impl Keymap {
    pub fn preset(base: Preset) -> Keymap {
        let mut k = Keymap { base, changes: BTreeMap::new(), binds: vec![] };
        k.rebuild();
        k
    }

    fn rebuild(&mut self) {
        self.binds = ACTIONS.iter().map(|x| self.changes.get(x.id).cloned().unwrap_or_else(|| parse_list(x.keys[self.base as usize]))).collect();
    }

    /// Set an action's keys; the preset's own keys again = no change recorded.
    pub fn set(&mut self, id: &str, keys: Vec<Chord>) {
        let Some(x) = action(id) else { return };
        if keys == parse_list(x.keys[self.base as usize]) {
            self.changes.remove(id);
        } else {
            self.changes.insert(id.to_string(), keys);
        }
        self.rebuild();
    }

    pub fn reset(&mut self, id: &str) {
        self.changes.remove(id);
        self.rebuild();
    }

    pub fn reset_all(&mut self) {
        self.changes.clear();
        self.rebuild();
    }

    pub fn keys(&self, id: &str) -> &[Chord] {
        index(id).map(|i| self.binds[i].as_slice()).unwrap_or(&[])
    }

    pub fn label(&self, id: &str) -> String {
        self.keys(id).first().map(Chord::show).unwrap_or_default()
    }

    fn loose(&self, ctx: Ctx) -> bool {
        self.base == Preset::Upfit || matches!(ctx, Ctx::Modal | Ctx::Siren)
    }

    /// Does this key press mean action `i`? A more specific binding of another action that can
    /// be waiting at the same time wins.
    fn matches(&self, i: usize, ev: &Chord) -> bool {
        let ctx = ACTIONS[i].ctx;
        let loose = self.loose(ctx);
        let Some(best) = self.binds[i].iter().filter(|c| c.hit(ev, loose)).map(Chord::mods).max() else { return false };
        !(loose && best < ev.mods() && self.binds.iter().enumerate().any(|(j, b)| j != i && ACTIONS[j].ctx.overlaps(ctx) && b.iter().any(|c| c.mods() > best && c.hit(ev, true))))
    }

    /// Other actions that answer to the same key at the same time as `id` does.
    pub fn conflicts(&self, id: &str) -> Vec<(Chord, &'static str)> {
        let Some(i) = index(id) else { return vec![] };
        let mut out = vec![];
        for c in &self.binds[i] {
            for (j, b) in self.binds.iter().enumerate() {
                if j != i && ACTIONS[j].ctx.overlaps(ACTIONS[i].ctx) && b.contains(c) {
                    out.push((*c, ACTIONS[j].id));
                }
            }
        }
        out
    }

    pub fn conflict_count(&self) -> usize {
        ACTIONS.iter().map(|x| self.conflicts(x.id).len()).sum::<usize>() / 2
    }

    fn uses_numpad(&self, c: &Chord) -> bool {
        self.binds.iter().flatten().any(|b| b.key == c.key && b.ctrl == c.ctrl)
    }

    pub fn to_file(&self) -> KeymapFile {
        KeymapFile { preset: self.base, changes: self.changes.iter().map(|(k, v)| (k.clone(), v.iter().map(Chord::to_string).collect())).collect() }
    }

    /// Unknown actions and unreadable keys are skipped and named in the second value.
    pub fn from_file(f: &KeymapFile) -> (Keymap, Vec<String>) {
        let mut k = Keymap::preset(f.preset);
        let mut skipped = vec![];
        for (id, keys) in &f.changes {
            let chords: Option<Vec<Chord>> = keys.iter().map(|s| Chord::parse(s)).collect();
            match (action(id), chords) {
                (Some(_), Some(c)) => {
                    k.changes.insert(id.clone(), c);
                }
                _ => skipped.push(format!("{id} = {}", keys.join(" "))),
            }
        }
        k.rebuild();
        (k, skipped)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct KeymapFile {
    #[serde(default)]
    pub preset: Preset,
    #[serde(default)]
    pub changes: BTreeMap<String, Vec<String>>,
}

// ------------------------------------------------------------------------------ resolver

thread_local! {
    static CURRENT: RefCell<Rc<Keymap>> = RefCell::new(Rc::new(Keymap::default()));
}

thread_local! {
    static INJECTED: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// Make the next frame see this action as if its key was pressed (buttons, command search).
pub fn inject(id: &'static str) {
    INJECTED.with(|v| v.borrow_mut().push(id));
}

/// Forget injected actions nobody took (after the keyboard handlers of a frame).
pub fn end_keyboard() {
    INJECTED.with(|v| v.borrow_mut().clear());
}

fn injected(id: &str, remove: bool) -> bool {
    INJECTED.with(|v| {
        let mut v = v.borrow_mut();
        match v.iter().position(|x| *x == id) {
            Some(p) => {
                if remove {
                    v.remove(p);
                }
                true
            }
            None => false,
        }
    })
}

pub fn install(k: &Keymap) {
    CURRENT.with(|c| *c.borrow_mut() = Rc::new(k.clone()));
}

fn current() -> Rc<Keymap> {
    CURRENT.with(|c| c.borrow().clone())
}

/// The preset the current keymap started from.
pub fn base() -> Preset {
    CURRENT.with(|c| c.borrow().base)
}

/// The first key of an action in the current keymap ("" when it has none).
pub fn label(id: &str) -> String {
    current().label(id)
}

/// What the action does, for the second line of its tool tip.
pub fn desc(id: &str) -> &'static str {
    action(id).map(|x| x.desc).unwrap_or("")
}

/// "Title (key)" for tooltips.
pub fn hint(id: &str) -> String {
    let k = label(id);
    let t = action(id).map(|x| x.title).unwrap_or(id);
    if k.is_empty() { t.to_string() } else { format!("{t}  ({k})") }
}

fn find(i: &InputState, id: &str) -> Option<Chord> {
    if !i.events.iter().any(|e| Chord::pressed(e).is_some()) {
        return None;
    }
    let km = current();
    let n = index(id)?;
    i.events.iter().filter_map(Chord::pressed).find(|c| km.matches(n, c))
}

/// Was the action's key pressed this frame? (the key stays visible to others)
pub fn hit(i: &InputState, id: &str) -> bool {
    injected(id, false) || find(i, id).is_some()
}

/// Was the action's key pressed this frame? Uses the key up; a clipboard event stays, selected text may want it too.
pub fn take(i: &mut InputState, id: &str) -> bool {
    if injected(id, true) {
        return true;
    }
    let Some(c) = find(i, id) else { return false };
    i.events.retain(|e| !matches!(e, Event::Key { .. }) || Chord::pressed(e) != Some(c));
    true
}

pub fn take_ctx(ctx: &egui::Context, id: &str) -> bool {
    ctx.input_mut(|i| take(i, id))
}

/// egui moves the keyboard focus on Tab before anyone else sees the key (into a filter box, which
/// then swallows the next keys). While no text field is being typed in, a Tab the keymap uses
/// travels under another name; [`Chord::from_event`] turns it back.
const TAB_ALIAS: Key = Key::F35;

pub fn shield_tab(raw: &mut egui::RawInput, typing: bool) {
    if typing || !current().binds.iter().flatten().any(|c| c.key == Key::Tab) {
        return;
    }
    for e in &mut raw.events {
        if let Event::Key { key, .. } = e {
            if *key == Key::Tab {
                *key = TAB_ALIAS;
            }
        }
    }
}

/// Turn numpad presses into their own keys when the keymap binds them (Blender's view keys),
/// from `raw_input_hook`. `down(vk)` tells whether a Windows virtual key is held: with NumLock
/// on, egui reports numpad 1 and the 1 of the number row as the same key.
pub fn split_numpad(raw: &mut egui::RawInput, down: impl Fn(i32) -> bool) {
    let km = current();
    for e in &mut raw.events {
        let Event::Key { key, physical_key, modifiers, .. } = e else { continue };
        if is_numpad(*key) {
            continue;
        }
        let digit = |k: Key| (Key::Num0 as usize..=Key::Num9 as usize).contains(&(k as usize)).then(|| k as usize - Key::Num0 as usize);
        let slot = match (*key, *physical_key) {
            (k, _) if digit(k).is_some() => digit(k).filter(|d| down(0x60 + *d as i32)),
            // NumLock off: the numpad sends End / arrows / Home with a digit as physical key
            (Key::End | Key::Home | Key::PageUp | Key::PageDown | Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Insert, Some(p)) => digit(p),
            (Key::Period, _) => down(0x6E).then_some(10),
            (Key::Plus, _) => down(0x6B).then_some(11),
            (Key::Minus, _) => down(0x6D).then_some(12),
            (Key::Slash, _) => down(0x6F).then_some(13),
            _ => None,
        };
        if let Some(s) = slot {
            let k = NUMPAD[s].1;
            if km.uses_numpad(&Chord::from_event(k, *modifiers)) {
                *key = k;
            }
        }
    }
}

#[cfg(windows)]
pub fn vk_down(vk: i32) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(vk: i32) -> i16;
    }
    // SAFETY: plain Win32 call without pointers
    let s = unsafe { GetAsyncKeyState(vk) };
    // held now, or pressed since the last call (a quick tap that is already over)
    s as u16 & 0x8001 != 0
}
#[cfg(not(windows))]
pub fn vk_down(_: i32) -> bool {
    false
}

// ------------------------------------------------------------------------------ navigation

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Btn {
    Left,
    Middle,
    Right,
    /// left and right held together
    Both,
}

/// A mouse button with modifiers, as `alt+left`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseBind {
    pub btn: Btn,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl MouseBind {
    pub const fn new(btn: Btn, ctrl: bool, shift: bool, alt: bool) -> MouseBind {
        MouseBind { btn, ctrl, shift, alt }
    }
    pub fn show(&self) -> String {
        let b = match self.btn {
            Btn::Left => "Left drag",
            Btn::Middle => "Middle drag",
            Btn::Right => "Right drag",
            Btn::Both => "Left + right drag",
        };
        words(format!("{}{}{}{b}", if self.ctrl { "Ctrl+" } else { "" }, if self.shift { "Shift+" } else { "" }, if self.alt { "Alt+" } else { "" }))
    }
    pub fn parse(s: &str) -> Option<MouseBind> {
        let mut b = MouseBind::new(Btn::Left, false, false, false);
        let parts: Vec<String> = s.split('+').map(|x| x.trim().to_ascii_lowercase()).collect();
        let (last, mods) = parts.split_last()?;
        for m in mods {
            match m.as_str() {
                "ctrl" => b.ctrl = true,
                "shift" => b.shift = true,
                "alt" => b.alt = true,
                _ => return None,
            }
        }
        b.btn = match last.as_str() {
            "left" => Btn::Left,
            "middle" => Btn::Middle,
            "right" => Btn::Right,
            "both" => Btn::Both,
            _ => return None,
        };
        Some(b)
    }
}

impl std::fmt::Display for MouseBind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let b = ["left", "middle", "right", "both"][self.btn as usize];
        write!(f, "{}{}{}{b}", if self.ctrl { "ctrl+" } else { "" }, if self.shift { "shift+" } else { "" }, if self.alt { "alt+" } else { "" })
    }
}

impl Serialize for MouseBind {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for MouseBind {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        MouseBind::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown mouse button {s:?}")))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Orbit,
    Pan,
    Zoom,
    Fov,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NavStyle {
    pub preset: Preset,
    pub orbit: Vec<MouseBind>,
    pub pan: Vec<MouseBind>,
    pub zoom: Vec<MouseBind>,
    /// field of view (ZModeler: Alt+Shift+right drag)
    pub fov: Vec<MouseBind>,
    /// the wheel zooms towards the cursor in orthographic views
    pub zoom_to_cursor: bool,
    pub invert_wheel: bool,
    pub invert_orbit: bool,
    /// orbit around the selection instead of the view's centre
    pub orbit_selection: bool,
    /// an orbit drag in a Front / Top / ... view turns it into a free view (Blender)
    pub orbit_leaves_fixed: bool,
    /// a plain right drag draws the selection rectangle (ZModeler)
    pub right_drag_selects: bool,
    /// Shift / Ctrl with the wheel = faster / slower (ZModeler)
    pub wheel_speed_keys: bool,
}

impl Default for NavStyle {
    fn default() -> Self {
        NavStyle::preset(Preset::Upfit)
    }
}

impl NavStyle {
    pub fn preset(p: Preset) -> NavStyle {
        use Btn::*;
        let m = MouseBind::new;
        let base = NavStyle {
            preset: p,
            orbit: vec![m(Middle, false, false, false), m(Left, false, false, true)],
            pan: vec![m(Middle, false, true, false), m(Right, false, false, false)],
            zoom: vec![],
            fov: vec![],
            zoom_to_cursor: true,
            invert_wheel: false,
            invert_orbit: false,
            orbit_selection: false,
            orbit_leaves_fixed: false,
            right_drag_selects: false,
            wheel_speed_keys: false,
        };
        match p {
            Preset::Upfit => base,
            Preset::Zmodeler => NavStyle {
                orbit: vec![m(Left, false, false, true)],
                pan: vec![m(Middle, false, false, false), m(Both, false, false, false)],
                zoom: vec![m(Right, false, false, true)],
                fov: vec![m(Right, false, true, true)],
                right_drag_selects: true,
                wheel_speed_keys: true,
                ..base
            },
            Preset::Blender => NavStyle {
                orbit: vec![m(Middle, false, false, false)],
                pan: vec![m(Middle, false, true, false)],
                zoom: vec![m(Middle, true, false, false)],
                orbit_leaves_fixed: true,
                ..base
            },
        }
    }

    /// What a drag with these buttons and modifiers does to the camera. The binding with the
    /// most modifiers wins; unlisted extra modifiers are ignored for the middle and right button.
    pub fn resolve(&self, left: bool, middle: bool, right: bool, m: Modifiers) -> Option<Nav> {
        let held = |b: Btn| match b {
            Btn::Left => left && !right,
            Btn::Middle => middle,
            Btn::Right => right && !left,
            Btn::Both => left && right,
        };
        let ctrl = m.command || m.ctrl;
        let mut best: Option<(u32, Nav)> = None;
        for (nav, list) in [(Nav::Pan, &self.pan), (Nav::Orbit, &self.orbit), (Nav::Zoom, &self.zoom), (Nav::Fov, &self.fov)] {
            for b in list {
                if held(b.btn) && (!b.ctrl || ctrl) && (!b.shift || m.shift) && (!b.alt || m.alt) {
                    let n = b.ctrl as u32 + b.shift as u32 + b.alt as u32;
                    if best.is_none_or(|(k, _)| n > k) {
                        best = Some((n, nav));
                    }
                }
            }
        }
        best.map(|x| x.1)
    }

    /// One line for the view's corner: which buttons do what.
    pub fn hint(&self) -> String {
        let short = |v: &[MouseBind]| v.iter().map(|b| b.show().replace(" drag", "").replace("Middle", "MMB").replace("Left + right", "LMB+RMB").replace("Left", "LMB").replace("Right", "RMB")).collect::<Vec<_>>().join("/");
        let mut p = vec![format!("{} orbit", short(&self.orbit)), format!("{} pan", short(&self.pan))];
        p.push(if self.zoom.is_empty() { "Wheel zoom".into() } else { format!("Wheel/{} zoom", short(&self.zoom)) });
        p.push(if self.right_drag_selects { "LMB pick · RMB drag select · RMB menu".into() } else { "LMB pick".into() });
        p.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_says_what_it_does() {
        for a in ACTIONS {
            let n = a.desc.split_whitespace().count();
            assert!((2..=13).contains(&n), "{}: {n} words", a.id);
            assert!(a.desc.ends_with('.') && a.desc.lines().count() == 1, "{}", a.id);
            assert_ne!(a.desc.trim_end_matches('.'), a.title, "{}", a.id);
        }
    }

    #[test]
    fn tab_does_not_move_the_focus_but_still_works() {
        assert!(NUMPAD.iter().all(|n| n.1 != TAB_ALIAS));
        let press = || egui::RawInput { events: vec![Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], ..Default::default() };
        install(&Keymap::preset(Preset::Blender));
        let mut raw = press();
        shield_tab(&mut raw, false);
        let Event::Key { key, modifiers, .. } = &raw.events[0] else { panic!() };
        assert_ne!(*key, Key::Tab);
        assert_eq!(Chord::from_event(*key, *modifiers), Chord::parse("Tab").unwrap());
        let mut raw = press();
        shield_tab(&mut raw, true);
        assert!(matches!(raw.events[0], Event::Key { key: Key::Tab, .. }));
        install(&Keymap::default());
    }

    fn ev(s: &str) -> Chord {
        Chord::parse(s).unwrap()
    }
    fn who(k: &Keymap, s: &str, ctx: Ctx) -> Vec<&'static str> {
        (0..ACTIONS.len()).filter(|&i| ACTIONS[i].ctx.overlaps(ctx) && k.matches(i, &ev(s))).map(|i| ACTIONS[i].id).collect()
    }

    #[test]
    fn every_default_key_parses_and_ids_are_unique() {
        let mut ids = std::collections::BTreeSet::new();
        for x in ACTIONS {
            assert!(ids.insert(x.id), "duplicate {}", x.id);
            for k in x.keys {
                assert_eq!(parse_list(k).len(), k.split_whitespace().count(), "{}: {k}", x.id);
                for c in parse_list(k) {
                    assert_eq!(Chord::parse(&c.to_string()), Some(c));
                }
            }
        }
    }

    #[test]
    fn presets_have_no_conflicts() {
        for p in Preset::ALL {
            let k = Keymap::preset(p);
            for x in ACTIONS {
                assert!(k.conflicts(x.id).is_empty(), "{p:?} {}: {:?}", x.id, k.conflicts(x.id));
            }
        }
    }

    #[test]
    fn same_key_means_different_things_per_preset() {
        let (u, z, b) = (Keymap::preset(Preset::Upfit), Keymap::preset(Preset::Zmodeler), Keymap::preset(Preset::Blender));
        assert_eq!(who(&u, "G", Ctx::View), ["view.grid"]);
        assert_eq!(who(&z, "G", Ctx::View), ["view.grid"]);
        assert_eq!(who(&b, "G", Ctx::View), ["transform.move"]);
        assert_eq!(who(&u, "1", Ctx::View), ["level.object"]);
        assert_eq!(who(&z, "1", Ctx::View), ["level.vertex"]);
        assert_eq!(who(&b, "Numpad1", Ctx::View), ["view.front"]);
        assert_eq!(who(&z, "W", Ctx::Sub), ["mesh.weld"]);
        assert_eq!(who(&u, "W", Ctx::Sub), ["tool.move"]);
        assert_eq!(who(&b, "Space", Ctx::View), Vec::<&str>::new());
    }

    /// The ZModeler hotkey table: key -> action. None = Upfit has no such command, the key is free.
    #[test]
    fn zmodeler_keys_follow_the_hotkey_table() {
        let z = Keymap::preset(Preset::Zmodeler);
        for (k, id) in [
            ("Ctrl+O", "file.open"), ("Ctrl+S", "file.save"), ("Alt+X", "app.exit"), ("Ctrl+I", "file.import"), ("Ctrl+E", "file.export"),
            ("Ctrl+Z", "edit.undo"), ("Ctrl+Y", "edit.redo"), ("Mouse4", "edit.undo"), ("Mouse5", "edit.redo"), ("Space", "mode.selected"),
            ("Z", "view.maximise"), ("X", "pivot.to_cursor"), ("1", "level.vertex"), ("2", "level.edge"), ("3", "level.polygon"), ("4", "level.object"),
            ("H", "view.hide"), ("Shift+A", "select.all"), ("Shift+D", "select.none"), ("Shift+I", "select.invert"), ("Shift+E", "level.element"),
            ("Shift+G", "select.box"), ("Shift+S", "tool.select"), ("Alt+S", "create.poly_strip"), ("Delete", "edit.delete"), ("F", "mesh.flip"),
            ("Alt+M", "tool.move"), ("W", "mesh.weld"), ("C", "mesh.recalc"),
            // his F3 is "Find next"; Upfit has no text search, so it finds commands
            ("F3", "app.search"),
        ] {
            assert_eq!(who(&z, k, Ctx::Sub), [id], "{k}");
        }
        for k in ["Ctrl+N", "Ctrl+F", "Ctrl+F3", "Shift+F3", "F5", "F1", "Tab", "5", "M", "Insert"] {
            assert!(who(&z, k, Ctx::View).is_empty(), "{k}: {:?}", who(&z, k, Ctx::View));
        }
    }

    #[test]
    fn side_buttons_are_keys() {
        let mut raw = egui::RawInput { events: vec![Event::PointerButton { pos: egui::Pos2::ZERO, button: egui::PointerButton::Extra1, pressed: true, modifiers: Modifiers::NONE }], ..Default::default() };
        side_buttons(&mut raw);
        let Event::Key { key, pressed: true, modifiers, .. } = &raw.events[0] else { panic!() };
        assert_eq!(Chord::from_event(*key, *modifiers), Chord::parse("Mouse4").unwrap());
    }

    #[test]
    fn upfit_ignores_extra_modifiers_but_the_specific_key_wins() {
        let u = Keymap::preset(Preset::Upfit);
        assert_eq!(who(&u, "Shift+W", Ctx::Sub), ["tool.move"]);
        assert_eq!(who(&u, "Shift+G", Ctx::View), ["select.box"]);
        assert_eq!(who(&u, "Shift+Tab", Ctx::View), ["view.prev"]);
        assert_eq!(who(&u, "Ctrl+Shift+Z", Ctx::View), ["edit.redo"]);
        assert_eq!(who(&u, "Alt+A", Ctx::Uv), ["uv.none"]);
        // Blender is exact
        let b = Keymap::preset(Preset::Blender);
        assert!(who(&b, "Shift+G", Ctx::View).is_empty());
        assert_eq!(who(&b, "Alt+A", Ctx::View), ["select.none"]);
    }

    #[test]
    fn rebind_conflict_reset_and_file_round_trip() {
        let mut k = Keymap::preset(Preset::Blender);
        k.set("view.grid", vec![ev("G")]);
        assert_eq!(k.conflicts("view.grid"), [(ev("G"), "transform.move")]);
        assert_eq!(k.conflict_count(), 1);
        // the UV editor's G is another context: no conflict with it
        k.set("select.lasso", vec![ev("Ctrl+Shift+L"), ev("NumpadPlus")]);
        let (back, skipped) = Keymap::from_file(&serde_json::from_str(&serde_json::to_string(&k.to_file()).unwrap()).unwrap());
        assert!(skipped.is_empty());
        assert_eq!(back, k);
        k.reset("view.grid");
        assert!(k.conflicts("view.grid").is_empty());
        // setting the preset's own key again records no change
        k.set("transform.move", vec![ev("G")]);
        assert!(!k.changes.contains_key("transform.move"));
        k.reset_all();
        assert_eq!(k, Keymap::preset(Preset::Blender));
        let bad = KeymapFile { preset: Preset::Upfit, changes: [("no.such".to_string(), vec!["A".to_string()]), ("view.grid".to_string(), vec!["Blah".to_string()])].into() };
        assert_eq!(Keymap::from_file(&bad).1.len(), 2);
    }

    fn key_event(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    /// egui turns the real Ctrl+C into `Event::Copy` and sends no key press.
    #[test]
    fn clipboard_events_are_their_keys() {
        install(&Keymap::default());
        for (e, id) in [(Event::Copy, "edit.copy"), (Event::Paste("x".into()), "edit.paste")] {
            let mut i = InputState::default();
            i.events = vec![e.clone()];
            assert!(take(&mut i, id), "{id}");
            assert_eq!(i.events, [e]);
            assert!(!take(&mut i, "edit.undo"));
        }
    }

    #[test]
    fn a_mac_says_and_uses_cmd() {
        let cmd = Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE };
        let ctrl = Modifiers { ctrl: true, ..Modifiers::NONE };
        let save = ev("Ctrl+S");
        assert_eq!((save.show_on(true), save.show_on(false)), ("Cmd+S".into(), "Ctrl+S".into()));
        for m in [cmd, ctrl] {
            assert_eq!(Chord::pressed_on(true, &key_event(Key::S, m)), Some(save));
        }
        assert_eq!(words_on(true, "Undo (Ctrl+Z)".into()), "Undo (Cmd+Z)");
        assert_eq!(words_on(false, "Undo (Ctrl+Z)".into()), "Undo (Ctrl+Z)");
        // macOS keeps Cmd+M: Ctrl+M does it there, and the menu says so
        let mirror = ev("Ctrl+M");
        assert_eq!(Chord::pressed_on(true, &key_event(Key::M, cmd)), None);
        assert_eq!(Chord::pressed_on(true, &key_event(Key::M, ctrl)), Some(mirror));
        assert_eq!(mirror.show_on(true), "Ctrl+M");
        // no difference on Windows
        let win = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        assert_eq!(Chord::pressed_on(false, &key_event(Key::M, win)), Some(mirror));
    }

    /// All of them. A new default key that macOS keeps should be a decision, not an accident.
    #[test]
    fn default_keys_that_macos_keeps() {
        let kept: Vec<_> = ACTIONS.iter().flat_map(|x| Preset::ALL.map(|p| (p, x))).flat_map(|(p, x)| parse_list(x.keys[p as usize]).into_iter().filter(mac_keeps).map(move |c| (p, x.id, c.to_string()))).collect();
        let is = |p, id, c: &str| (p, id, c.to_string());
        assert_eq!(kept, [
            is(Preset::Blender, "view.maximise_area", "Ctrl+Space"),
            is(Preset::Blender, "view.quad", "Ctrl+Alt+Q"),
            is(Preset::Zmodeler, "axis.next", "Ctrl+Tab"),
            is(Preset::Blender, "mesh.mirror", "Ctrl+M"),
        ]);
    }

    /// One file for all systems: it says `Ctrl`, whatever the texts on screen say.
    #[test]
    fn a_saved_keymap_is_the_same_on_every_system() {
        let mut k = Keymap::preset(Preset::Zmodeler);
        k.set("view.grid", vec![ev("Ctrl+Shift+G")]);
        let file = serde_json::to_string(&k.to_file()).unwrap();
        assert!(file.contains("Ctrl+Shift+G") && !file.contains("Cmd"), "{file}");
        assert_eq!(MouseBind::parse("ctrl+middle").unwrap().to_string(), "ctrl+middle");
        let (back, skipped) = Keymap::from_file(&serde_json::from_str(&file).unwrap());
        assert_eq!((back, skipped.len()), (k, 0));
    }

    #[test]
    fn numpad_keys_split_only_when_bound() {
        let press = |key, physical| Event::Key { key, physical_key: physical, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let key0 = |r: &egui::RawInput| match &r.events[0] {
            Event::Key { key, .. } => *key,
            _ => unreachable!(),
        };
        let run = |p: Preset, e: Event, held: bool| {
            install(&Keymap::preset(p));
            let mut r = egui::RawInput { events: vec![e], ..Default::default() };
            split_numpad(&mut r, |_| held);
            key0(&r)
        };
        assert_eq!(run(Preset::Blender, press(Key::Num1, Some(Key::Num1)), true), Key::F22);
        assert_eq!(run(Preset::Blender, press(Key::Num1, Some(Key::Num1)), false), Key::Num1);
        assert_eq!(run(Preset::Blender, press(Key::End, Some(Key::Num1)), false), Key::F22);
        assert_eq!(run(Preset::Blender, press(Key::ArrowLeft, Some(Key::ArrowLeft)), false), Key::ArrowLeft);
        // Upfit binds no numpad key: they stay the plain digits, as before
        assert_eq!(run(Preset::Upfit, press(Key::Num1, Some(Key::Num1)), true), Key::Num1);
        install(&Keymap::default());
    }

    #[test]
    fn navigation_styles() {
        let no = Modifiers::NONE;
        let u = NavStyle::preset(Preset::Upfit);
        assert_eq!(u.resolve(false, true, false, no), Some(Nav::Orbit));
        assert_eq!(u.resolve(false, true, false, Modifiers::SHIFT), Some(Nav::Pan));
        assert_eq!(u.resolve(false, false, true, no), Some(Nav::Pan));
        assert_eq!(u.resolve(true, false, false, Modifiers::ALT), Some(Nav::Orbit));
        assert_eq!(u.resolve(true, false, false, no), None);
        let z = NavStyle::preset(Preset::Zmodeler);
        assert_eq!(z.resolve(false, true, false, no), Some(Nav::Pan));
        assert_eq!(z.resolve(false, false, true, no), None);
        assert_eq!(z.resolve(false, false, true, Modifiers::ALT), Some(Nav::Zoom));
        assert_eq!(z.resolve(false, false, true, Modifiers::ALT | Modifiers::SHIFT), Some(Nav::Fov));
        assert_eq!(z.resolve(true, false, true, no), Some(Nav::Pan));
        let b = NavStyle::preset(Preset::Blender);
        assert_eq!(b.resolve(false, true, false, Modifiers::COMMAND), Some(Nav::Zoom));
        assert_eq!(b.resolve(false, false, true, no), None);
        let t = serde_json::to_string(&z).unwrap();
        assert_eq!(serde_json::from_str::<NavStyle>(&t).unwrap(), z);
    }
}
