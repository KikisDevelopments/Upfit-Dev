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
    BG "background" "Panels" "Window" 0x1D1D1E;
    BG_DARK "background_dark" "Menu, tab and status bars" "Window" 0x101011;
    BG_RAISED "raised" "Cards and windows" "Window" 0x29292B;
    BG_INPUT "input" "Text fields" "Window" 0x121213;
    BG_STRIPE "stripe" "Striped rows" "Window" 0x242426;
    BORDER "border" "Lines and borders" "Window" 0x3B3B3E;
    TEXT "text" "Text" "Text" 0xDEDEE0;
    TEXT_DIM "text_dim" "Secondary text" "Text" 0xABABAF;
    TEXT_FAINT "text_faint" "Faint text" "Text" 0x9C9CA1;
    STRONG "text_strong" "Highlighted text" "Text" 0xFFFFFF;
    ACCENT "accent" "Accent" "Accents" 0x2E6CE0;
    ACCENT_DIM "accent_dim" "Selected rows" "Accents" 0x24508F;
    MONO_ACCENT "accent_soft" "Soft accent" "Accents" 0x82B2FF;
    ORANGE "warning" "Warnings and running tools" "Accents" 0xFFC233;
    ERROR "error" "Errors" "Accents" 0xFF7A70;
    BTN "button" "Buttons" "Buttons" 0x37373A;
    BTN_STRONG "button_strong" "Sliders and checkboxes" "Buttons" 0x37373A;
    BTN_HOVER "button_hover" "Button under the pointer" "Buttons" 0x454549;
    BTN_ACTIVE "button_active" "Pressed button" "Buttons" 0x505055;
    TAB_HOVER "tab_hover" "Tab under the pointer" "Buttons" 0x262628;
    VIEW_TOP "view_top" "View background, top" "3D views" 0x262628;
    VIEW_BOTTOM "view_bottom" "View background, bottom" "3D views" 0x141415;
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
static DEPTH: AtomicBool = AtomicBool::new(true);

/// Upfit's own look: surface levels, blue kept for the selection, the main button, links and focus.
/// The ZModeler-like and Blender-like themes keep the colours people know from the originals; they and
/// the themes saved from them bring (nearly) every colour with them, which is how they are told apart.
pub fn depth() -> bool {
    DEPTH.load(Relaxed)
}

fn own_palette(t: &Theme) -> bool {
    !t.light && t.colors.len() >= 20
}

/// Dark look / light look / a theme with its own palette.
fn by_look(dark: u32, light_look: u32, palette: Color32) -> Color32 {
    if !depth() { palette } else if light() { rgb(light_look) } else { rgb(dark) }
}

/// Fill of something that is switched on or chosen.
#[allow(non_snake_case)]
pub fn ON() -> Color32 {
    by_look(0x55555A, 0xC4C4C9, ACCENT())
}

/// Edge of the same.
#[allow(non_snake_case)]
pub fn ON_EDGE() -> Color32 {
    by_look(0x94949A, 0x77777D, Color32::TRANSPARENT)
}

/// Edge of a button.
#[allow(non_snake_case)]
pub fn KEY_EDGE() -> Color32 {
    by_look(0x4A4A4E, 0xB2B2B8, Color32::TRANSPARENT)
}

/// The ground of a page of its own, darker than the panels that stand on it.
#[allow(non_snake_case)]
pub fn PAGE() -> Color32 {
    by_look(0x151516, 0xDCDCDF, BG_DARK())
}

/// Ground of the siren pattern and of file lines: black, so that the colours on it are true.
#[allow(non_snake_case)]
pub fn INK() -> Color32 {
    by_look(0x000000, 0xE4E4E7, BG_INPUT())
}

/// A step of the siren pattern at which the light is off.
#[allow(non_snake_case)]
pub fn STEP_OFF() -> Color32 {
    by_look(0x1A1A1A, 0xCBCBD0, BG_INPUT())
}

/// Text on the main button.
#[allow(non_snake_case)]
pub fn MAIN_TEXT() -> Color32 {
    if !light() {
        return STRONG();
    }
    // a light theme's strong text is dark; a deep accent needs white
    let a = ACCENT();
    if a.r() as u32 * 3 + a.g() as u32 * 6 + a.b() as u32 > 1300 { STRONG() } else { Color32::WHITE }
}

/// Greyed out.
#[allow(non_snake_case)]
pub fn OFF_TEXT() -> Color32 {
    by_look(0x707070, 0x7C7C82, TEXT_FAINT())
}

/// What is selected, in words (orange in the themes with their own palette).
#[allow(non_snake_case)]
pub fn SEL_TEXT() -> Color32 {
    if depth() { TEXT_DIM() } else { SELECT_EDGE() }
}

/// Words that lead somewhere or belong to a running tool.
#[allow(non_snake_case)]
pub fn LINK() -> Color32 {
    if depth() { MONO_ACCENT() } else { ACCENT() }
}

/// Names of shaders and dictionaries: no link, so no blue where blue means something.
#[allow(non_snake_case)]
pub fn NAME_TEXT() -> Color32 {
    if depth() { TEXT_DIM() } else { MONO_ACCENT() }
}

/// Icons of the scene tree: light blue with a mesh, orange without.
pub fn tree_icon(mesh: bool) -> Color32 {
    if mesh { by_look(0x6FA8FF, 0x2A62C4, MONO_ACCENT()) } else { by_look(0xFF8A2A, 0xC25A0A, ORANGE()) }
}

/// Keyboard focus, drop targets, the mark of the selected row: 3 to 1 on every surface.
#[allow(non_snake_case)]
pub fn FOCUS() -> Color32 {
    by_look(0x5B9BFF, 0x2460D0, ACCENT())
}

/// Second-rank buttons that were a weaker blue: ordinary buttons now.
pub fn soft(k: f32) -> Color32 {
    if depth() { BTN() } else { ACCENT().gamma_multiply(k) }
}

/// Black for a shadow: a light page needs much less of it.
pub fn shade(alpha: u8) -> Color32 {
    Color32::from_black_alpha(if light() { (alpha as u32 * 2 / 5) as u8 } else { alpha })
}

/// Light along the upper edge of a raised surface.
pub fn lit() -> Color32 {
    if !depth() { Color32::TRANSPARENT } else { Color32::from_white_alpha(if light() { 190 } else { 16 }) }
}

fn light() -> bool {
    LIGHT.load(Relaxed)
}

/// Fill the table (`theme::install` restyles egui with it).
pub fn fill(t: &Theme) {
    for (i, tok) in TOKENS.iter().enumerate() {
        TABLE[i].store(t.value(tok.0), Relaxed);
    }
    LIGHT.store(t.light, Relaxed);
    DEPTH.store(!own_palette(t), Relaxed);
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

/// The built-in Light theme up to 0.1.0 beta 1.1, in [`TOKENS`] order. Workspace files hold all its colours:
/// one that is still as delivered follows the built-in theme, one the user changed stays.
const OLD_LIGHT: &str = "F1F2F4 DFE1E5 FBFBFC FFFFFF E9EBEE C3C7CE 24272C 565C66 7B818B 0B0D10 4A88E8 BCD4F8 1F5FBF B25600 B3261E DDE0E5 CDD1D8 CFD4DB BEC4CD E8EAED C9CDD4 B7BCC5 7F8590 3B424E E8691A E65F0E A34700 C9302C 2F8F2F 1F5FD0";

const OLD_ERROR: u32 = 0xE54B4B;

/// A panel's own red while the theme keeps the built-in error colour, else the theme's.
pub fn error_or(own: Color32) -> Color32 {
    if TABLE[T::ERROR as usize].load(Relaxed) == OLD_ERROR { own } else { ERROR() }
}

/// A fixed colour picked for the dark look, made readable on a light theme (unchanged on dark).
pub fn fit(c: Color32) -> Color32 {
    if !light() {
        if depth() {
            // no blue tint in greys: near-blacks, and the pale blue-greys of notes and marks
            let h = egui::epaint::Hsva::from(c);
            if h.v < 0.45 || h.s < 0.35 && (0.45..0.75).contains(&h.h) {
                let y = (c.r() as u32 * 3 + c.g() as u32 * 6 + c.b() as u32) / 10;
                return Color32::from_gray(y as u8);
            }
        }
        return c;
    }
    let mut h = egui::epaint::Hsva::from(c);
    if h.s < 0.25 {
        h.s = 0.0;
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
                "2B2D31 222428 35383E 1D1F22 2F3136 44484F D9DCE1 A0A6B0 7C828C FFFFFF 3D84C6 2F5A85 7FB4E4 FF8A2A E54B4B 3A3E44 41454C 484D55 555B64 303338 3A3D43 34373C 8A909A C4CAD4 E8483A E23B2E FF9C8E - - -"),
            "blender" => mk("blender", "Graphite (Blender-like)", false,
                "2E2E30 1B1B1D 38383B 1E1E20 323234 444448 E1E1E3 A5A5AA 808086 FFFFFF 4A76BC 34517F 86AEE8 EE9130 E54B4B 4A4A4E 505055 5B5B60 68686E 343437 404043 3A3A3D 808085 A9A9AF F2922C F08A24 FFC27C E4505A 86B932 3E88E2"),
            "light" => mk("light", "Light", true,
                "EDEDEF D5D5D8 FAFAFB E1E1E4 E5E5E8 BDBDC2  1E1E20 48484D 55555A 0B0B0D  2A66D8 BFD5F7 1F58B8 7A4A00 A3231C
                 E4E4E7 D3D3D7 D8D8DC C6C6CB DFDFE2  C9CDD4 B7BCC5 7F8590 3B424E E8691A E65F0E A34700 C9302C 2F8F2F 1F5FD0"),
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
        if self.id == "light" {
            let new = Theme::builtin("light").unwrap_or_default();
            for (t, old) in TOKENS.iter().zip(OLD_LIGHT.split_whitespace()) {
                if self.colors.get(t.0).is_some_and(|v| v.trim_start_matches('#').eq_ignore_ascii_case(old)) {
                    self.colors.insert(t.0.into(), new.colors[t.0].clone());
                }
            }
        }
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
        pick(T::VIEW_TOP, [0.0188, 0.0188, 0.0188], 1.0),
        pick(T::VIEW_BOTTOM, [0.0065, 0.0065, 0.0065], 1.0),
        pick(T::GRID, [0.165, 0.165, 0.165], 1.0),
        pick(T::WIRE, [0.23, 0.23, 0.23], 1.0),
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
    fn an_untouched_old_light_theme_follows_the_new_one() {
        let new = Theme::builtin("light").unwrap();
        let mut t = new.clone();
        for (tok, v) in TOKENS.iter().zip(OLD_LIGHT.split_whitespace()) {
            t.colors.insert(tok.0.into(), format!("#{v}"));
        }
        let mut mine = t.clone();
        mine.set("accent", Color32::from_rgb(200, 30, 90));
        assert!(t.sanitise().is_empty());
        assert_eq!(t, new);
        mine.sanitise();
        assert_eq!((mine.color("accent"), mine.color("raised")), (Color32::from_rgb(200, 30, 90), new.color("raised")));
        // a theme saved under a name of its own is the user's
        let mut own = Theme { id: "user-Office".into(), ..t.clone() };
        own.set("background", Color32::from_rgb(0xF1, 0xF2, 0xF4));
        let before = own.clone();
        own.sanitise();
        assert_eq!(own, before);
    }

    #[test]
    fn which_themes_have_depth() {
        let d = |t: &Theme| !own_palette(t);
        assert!(d(&Theme::default()) && d(&Theme::builtin("light").unwrap()));
        assert!(!d(&Theme::builtin("zmodeler").unwrap()) && !d(&Theme::builtin("blender").unwrap()));
        let mut t = Theme { id: "user-Rust".into(), ..Default::default() };
        t.set("accent", Color32::RED);
        assert!(d(&t));
        let t = Theme { id: "user-Slate".into(), ..Theme::builtin("zmodeler").unwrap() };
        assert!(!d(&t));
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
