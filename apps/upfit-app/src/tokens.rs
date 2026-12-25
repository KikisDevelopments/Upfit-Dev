//! Theme tokens = every colour the app uses, by meaning, switchable at runtime.
//!
//! The colour names are functions (`ACCENT()`), read from one table that `theme::install` fills.
//! "Upfit Dark" is the look the app always had: its 3D-view colours keep the shader's own exact
//! values ([`renderer_colors`]), so nothing changes by a rounding step.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};

macro_rules! tokens {
    ($($fun:ident $key:literal $label:literal $group:literal $def:literal;)*) => {
        #[derive(Clone, Copy)]
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        enum T { $($fun),* }
        /// (key in files, label, group, Upfit Dark value)
        pub const TOKENS: &[(&str, &str, &str, u32)] = &[$(($key, $label, $group, $def)),*];
        static TABLE: [AtomicU32; TOKENS.len()] = [$(AtomicU32::new($def)),*];
        $(
            #[allow(non_snake_case, dead_code)]
            #[inline]
            pub fn $fun() -> Color32 {
                rgb(TABLE[T::$fun as usize].load(Relaxed))
            }
        )*
    };
}

tokens! {
    BG "background" "Panels" "Window" 0x161719;
    BG_DARK "background_dark" "Menu, tab and status bars" "Window" 0x101113;
    BG_RAISED "raised" "Cards and windows" "Window" 0x1E2023;
    BG_INPUT "input" "Text fields" "Window" 0x0E0F11;
    BG_STRIPE "stripe" "Striped rows" "Window" 0x1A1B1E;
    BORDER "border" "Lines and borders" "Window" 0x2A2C31;
    TEXT "text" "Text" "Text" 0xD4D6DB;
    TEXT_DIM "text_dim" "Secondary text" "Text" 0x8A8F98;
    TEXT_FAINT "text_faint" "Faint text" "Text" 0x5E636B;
    STRONG "text_strong" "Highlighted text" "Text" 0xFFFFFF;
    ACCENT "accent" "Accent" "Accents" 0x4C8DFF;
    ACCENT_DIM "accent_dim" "Selected rows" "Accents" 0x244A8C;
    MONO_ACCENT "accent_soft" "Soft accent" "Accents" 0x6FA8FF;
    ORANGE "warning" "Warnings and running tools" "Accents" 0xFF8A2A;
    ERROR "error" "Errors" "Accents" 0xE54B4B;
    BTN "button" "Buttons" "Buttons" 0x222428;
    BTN_STRONG "button_strong" "Sliders and checkboxes" "Buttons" 0x25272B;
    BTN_HOVER "button_hover" "Button under the pointer" "Buttons" 0x2E3137;
    BTN_ACTIVE "button_active" "Pressed button" "Buttons" 0x383C44;
    TAB_HOVER "tab_hover" "Tab under the pointer" "Buttons" 0x1C1D20;
    VIEW_TOP "view_top" "View background, top" "3D views" 0x242528;
    VIEW_BOTTOM "view_bottom" "View background, bottom" "3D views" 0x131315;
    GRID "grid" "Grid" "3D views" 0x6B6F78;
    WIRE "wire" "Wireframe" "3D views" 0x7C8490;
    SELECT_MESH "select_mesh" "Selected object" "3D views" 0xFF9A32;
    SELECT_FACE "select_face" "Selected faces" "3D views" 0xFF6A1A;
    SELECT_EDGE "select_edge" "Selected edges, selection text" "3D views" 0xFFC07A;
    AXIS_X "axis_x" "Axis X" "3D views" 0xE84A4A;
    AXIS_Y "axis_y" "Axis Y" "3D views" 0x5CD05C;
    AXIS_Z "axis_z" "Axis Z" "3D views" 0x4C8DFF;
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

static LIGHT: AtomicBool = AtomicBool::new(false);

fn light() -> bool {
    LIGHT.load(Relaxed)
}

/// Fill the table (`theme::install` restyles egui with it).
pub fn fill(t: &Theme) {
    for (i, tok) in TOKENS.iter().enumerate() {
        TABLE[i].store(t.value(tok.0), Relaxed);
    }
    LIGHT.store(t.light, Relaxed);
}

/// The three axis colours.
pub fn axes() -> [Color32; 3] {
    [AXIS_X(), AXIS_Y(), AXIS_Z()]
}

/// A light film over a dark surface (a dark one in a light theme): hover fills, hairlines.
pub fn over(alpha: u8) -> Color32 {
    let v = if light() { 0 } else { 255 };
    Color32::from_rgba_unmultiplied(v, v, v, alpha)
}

/// Fill of the toolbars and labels that float over a view.
pub fn float_bg(alpha: u8) -> Color32 {
    let c = BG_DARK();
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

/// A panel's own red while the theme keeps the built-in error colour, else the theme's.
pub fn error_or(own: Color32) -> Color32 {
    if TABLE[T::ERROR as usize].load(Relaxed) == TOKENS[T::ERROR as usize].3 { own } else { ERROR() }
}

/// A fixed colour picked for the dark look, made readable on a light theme (unchanged on dark).
pub fn fit(c: Color32) -> Color32 {
    if !light() {
        return c;
    }
    let mut h = egui::epaint::Hsva::from(c);
    if h.s < 0.25 {
        h.v = (1.05 - h.v).clamp(0.0, 1.0);
    } else if h.v < 0.45 {
        h.s *= 0.25;
        h.v = 0.93;
    } else {
        h.s = (h.s * 1.2).min(1.0);
        h.v *= 0.62;
    }
    Color32::from(h)
}

// ------------------------------------------------------------------------------ themes

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    /// `upfit-dark`, `zmodeler`, `blender`, `light` or a user theme's name
    pub id: String,
    pub name: String,
    pub light: bool,
    /// token -> `#RRGGBB`; missing tokens keep the Upfit Dark value
    pub colors: BTreeMap<String, String>,
    /// added to every text size (points)
    pub font_delta: f32,
    pub ui_scale: f32,
    /// spacing factor: 0.8 compact .. 1.25 roomy
    pub density: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Theme { id: "upfit-dark".into(), name: "Upfit Dark".into(), light: false, colors: BTreeMap::new(), font_delta: 0.0, ui_scale: 1.0, density: 1.0 }
    }
}

fn hex(s: &str) -> Option<u32> {
    let s = s.trim().strip_prefix('#')?;
    (s.len() == 6 && s.is_ascii()).then(|| u32::from_str_radix(s, 16).ok()).flatten()
}

impl Theme {
    pub const BUILTIN: [&'static str; 4] = ["upfit-dark", "zmodeler", "blender", "light"];

    pub fn builtin(id: &str) -> Option<Theme> {
        // values in TOKENS order, "" = as in Upfit Dark
        let mk = |id: &str, name: &str, light: bool, v: &str| {
            let colors = TOKENS.iter().zip(v.split_whitespace()).filter(|(_, h)| *h != "-").map(|(t, h)| (t.0.to_string(), format!("#{h}"))).collect();
            Theme { id: id.into(), name: name.into(), light, colors, ..Default::default() }
        };
        Some(match id {
            "upfit-dark" => Theme::default(),
            "zmodeler" => mk("zmodeler", "Slate (ZModeler-like)", false,
                "2B2D31 222428 35383E 1D1F22 2F3136 44484F  D9DCE1 A0A6B0 7C828C -  3D84C6 2F5A85 7FB4E4 - -
                 3A3E44 41454C 484D55 555B64 303338  3A3D43 34373C 8A909A C4CAD4 E8483A E23B2E FF9C8E - - -"),
            "blender" => mk("blender", "Graphite (Blender-like)", false,
                "2E2E30 1B1B1D 38383B 1E1E20 323234 444448  E1E1E3 A5A5AA 808086 -  4A76BC 34517F 86AEE8 EE9130 -
                 4A4A4E 505055 5B5B60 68686E 343437  404043 3A3A3D 808085 A9A9AF F2922C F08A24 FFC27C E4505A 86B932 3E88E2"),
            "light" => mk("light", "Light", true,
                "F1F2F4 DFE1E5 FBFBFC FFFFFF E9EBEE C3C7CE  24272C 565C66 7B818B 0B0D10  4A88E8 BCD4F8 1F5FBF B25600 B3261E
                 DDE0E5 CDD1D8 CFD4DB BEC4CD E8EAED  C9CDD4 B7BCC5 7F8590 3B424E E8691A E65F0E A34700 C9302C 2F8F2F 1F5FD0"),
            _ => return None,
        })
    }

    pub fn color(&self, key: &str) -> Color32 {
        rgb(self.value(key))
    }

    fn value(&self, key: &str) -> u32 {
        self.colors.get(key).and_then(|h| hex(h)).or_else(|| TOKENS.iter().find(|t| t.0 == key).map(|t| t.3)).unwrap_or(0)
    }

    pub fn set(&mut self, key: &str, c: Color32) {
        self.colors.insert(key.to_string(), format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b()));
    }

    /// Numbers inside their limits, unreadable colours dropped; the dropped entries are returned.
    pub fn sanitise(&mut self) -> Vec<String> {
        let num = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.font_delta = num(self.font_delta, -2.0, 6.0, 0.0);
        self.ui_scale = num(self.ui_scale, 0.6, 2.5, 1.0);
        self.density = num(self.density, 0.6, 1.6, 1.0);
        let good = |k: &str, v: &str| hex(v).is_some() && TOKENS.iter().any(|t| t.0 == k);
        let bad: Vec<String> = self.colors.iter().filter(|(k, v)| !good(k, v)).map(|(k, v)| format!("{k} = {v}")).collect();
        self.colors.retain(|k, v| good(k, v));
        bad
    }
}

/// Colours for the 3D views in linear light: background top, bottom, grid (w = 1: the shader's
/// own two greys), wire, selected mesh, accent, axes X / Y / Z. A token at its Upfit Dark value
/// gives the shader's original constant.
pub fn renderer_colors() -> [[f32; 4]; 9] {
    let lin = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let pick = |t: T, own: [f32; 3], k: f32| {
        let v = TABLE[t as usize].load(Relaxed);
        if v == TOKENS[t as usize].3 {
            return [own[0], own[1], own[2], 1.0];
        }
        let c = rgb(v);
        [lin(c.r()) * k, lin(c.g()) * k, lin(c.b()) * k, 0.0]
    };
    [
        pick(T::VIEW_TOP, [0.0175, 0.0185, 0.0215], 1.0),
        pick(T::VIEW_BOTTOM, [0.0060, 0.0064, 0.0074], 1.0),
        pick(T::GRID, [0.15, 0.16, 0.19], 1.0),
        pick(T::WIRE, [0.20, 0.23, 0.28], 1.0),
        pick(T::SELECT_MESH, [1.0, 0.32, 0.03], 1.0),
        pick(T::ACCENT, [0.07, 0.27, 1.0], 1.0),
        pick(T::AXIS_X, [0.60, 0.08, 0.07], 0.75),
        pick(T::AXIS_Y, [0.10, 0.45, 0.12], 0.75),
        pick(T::AXIS_Z, [0.07, 0.17, 0.65], 0.75),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_themes_are_complete() {
        for id in Theme::BUILTIN {
            let mut t = Theme::builtin(id).unwrap();
            assert_eq!(t.id, id);
            assert!(t.sanitise().is_empty(), "{id}");
        }
        let l = Theme::builtin("light").unwrap();
        assert_eq!(l.colors.len(), TOKENS.len());
        assert_eq!(l.color("axis_z"), Color32::from_rgb(0x1F, 0x5F, 0xD0));
        assert_eq!(Theme::builtin("zmodeler").unwrap().color("select_edge"), Color32::from_rgb(0xFF, 0x9C, 0x8E));
        assert!(Theme::builtin("nope").is_none());
    }

    #[test]
    fn sanitise_drops_bad_values_and_round_trips() {
        let mut t = Theme::builtin("blender").unwrap();
        t.colors.insert("accent".into(), "red".into());
        t.colors.insert("no_such".into(), "#112233".into());
        t.ui_scale = f32::NAN;
        t.density = 99.0;
        assert_eq!(t.sanitise().len(), 2);
        assert_eq!((t.ui_scale, t.density), (1.0, 1.6));
        let back: Theme = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!(back, t);
        t.set("accent", Color32::from_rgb(1, 2, 3));
        assert_eq!(t.color("accent"), Color32::from_rgb(1, 2, 3));
    }
}
