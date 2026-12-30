//! egui style of the app: typeface, compact spacing, colours from the theme tokens
//! (`tokens.rs`).

use eframe::egui::class::HasClasses as _;
use eframe::egui::theme::{DefaultStyle, StyleProvider};
use eframe::egui::widget_style::{ButtonStyle, CheckboxStyle, StyleArgs, TextEditStyle, WidgetState};
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle, Vec2};
use std::sync::Arc;

pub use crate::tokens::*;

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// Medium weight: names in lists that carry a second line.
pub fn medium() -> FontFamily {
    FontFamily::Name("medium".into())
}

/// The type scale: 12 second lines, 14 everything, 16 headings of a part, 20 name of the selected thing,
/// 24 page heading (11 only for the numbers inside the siren pattern). Hand-set sizes land on one of them.
pub fn pt(old: f32) -> f32 {
    let k = [10.0, 11.4, 14.5, 17.0, 20.0].iter().filter(|x| old >= **x).count();
    [11.0, 12.0, 14.0, 16.0, 20.0, 24.0][k]
}

/// Corners by size of the thing: 4 for what is pressed or filled in, 6 for cards and bars, 8 for windows.
pub fn rad(old: u8) -> CornerRadius {
    CornerRadius::same(if old <= 2 { old } else if old <= 5 { 4 } else { 6 })
}

pub fn apply(ctx: &egui::Context) {
    ctx.replace_widget_theme::<ButtonStyle>(Look);
    ctx.replace_widget_theme::<CheckboxStyle>(Look);
    ctx.replace_widget_theme::<TextEditStyle>(Look);
    ctx.set_fonts(fonts());
    install(ctx, &Theme::default());
}

/// Barlow for words and numbers, Cascadia Mono for file lines. What they lack comes from Upfit's own
/// signs (`symbols.py`), then from Inter, then from egui's fonts, glyph by glyph.
pub fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, data: &'static [u8]| {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
    };
    add("barlow", include_bytes!("../assets/fonts/Barlow-Regular.ttf"));
    add("barlow-medium", include_bytes!("../assets/fonts/Barlow-Medium.ttf"));
    add("barlow-semibold", include_bytes!("../assets/fonts/Barlow-SemiBold.ttf"));
    add("signs", include_bytes!("../assets/fonts/UpfitSigns.ttf"));
    add("inter", include_bytes!("../assets/fonts/Inter-400.ttf"));
    add("inter-semibold", include_bytes!("../assets/fonts/Inter-600.ttf"));
    add("cascadia", include_bytes!("../assets/fonts/CascadiaMono-Regular.ttf"));
    let rest = fonts.families[&FontFamily::Proportional].clone();
    let own = |first: &str, inter: &str| [first, "signs", inter].into_iter().map(String::from).chain(rest.iter().cloned()).collect::<Vec<_>>();
    let (regular, medium_, semibold) = (own("barlow", "inter"), own("barlow-medium", "inter"), own("barlow-semibold", "inter-semibold"));
    fonts.families.insert(FontFamily::Proportional, regular);
    fonts.families.insert(medium(), medium_);
    fonts.families.insert(bold(), semibold);
    let mono = fonts.families.entry(FontFamily::Monospace).or_default();
    mono.splice(0..0, ["cascadia".into(), "signs".into()]);
    fonts
}

// ------------------------------------------------------------------------------ widgets

/// egui's own widget look with a little depth (`tokens::depth`): buttons are keys with an edge and a
/// short shadow, a chosen one is lighter with a pale edge (blue is for the selection, not for every
/// switch), number and text fields are sunk into the surface, an empty tick box can be seen.
struct Look;

impl StyleProvider<ButtonStyle> for Look {
    fn style(&mut self, m: &StyleArgs<'_>) -> ButtonStyle {
        let mut s: ButtonStyle = DefaultStyle.style(m);
        if depth() {
            let f = &mut s.atom_layout.frame;
            if m.classes.has_class(&egui::Button::CLASS_SELECTED) {
                *f = f.fill(ON()).stroke(Stroke::new(1.0, ON_EDGE()));
            } else if m.classes.has_class(&egui::DragValue::CLASS) {
                let hot = m.state != WidgetState::Inactive;
                *f = f.fill(BG_INPUT()).stroke(Stroke::new(1.0, if hot { ON_EDGE() } else { BORDER() }));
            } else if f.fill == BTN() {
                *f = f.stroke(Stroke::new(1.0, KEY_EDGE())).shadow(egui::Shadow { offset: [0, 1], blur: 2, spread: 0, color: shade(100) });
            }
        }
        s
    }
}

impl StyleProvider<CheckboxStyle> for Look {
    fn style(&mut self, m: &StyleArgs<'_>) -> CheckboxStyle {
        let mut s: CheckboxStyle = DefaultStyle.style(m);
        if depth() {
            s.checkbox_frame = s.checkbox_frame.fill(BG_INPUT()).stroke(Stroke::new(1.0, ON_EDGE()));
        }
        s
    }
}

impl StyleProvider<TextEditStyle> for Look {
    fn style(&mut self, m: &StyleArgs<'_>) -> TextEditStyle {
        let mut s: TextEditStyle = DefaultStyle.style(m);
        if depth() && !m.classes.has_class(&egui::TextEdit::CLASS_READ_ONLY) && m.state != WidgetState::Active {
            s.atom_layout.frame = s.atom_layout.frame.stroke(Stroke::new(1.0, if m.state == WidgetState::Hovered { ON_EDGE() } else { BORDER() }));
        }
        s
    }
}

// ------------------------------------------------------------------------------ shared pieces of every panel

/// "TRANSFORM (LOCAL)" -> "Transform (local)". Words with a digit or `_` and known short names stay.
pub fn sentence(t: &str) -> String {
    const KEEP: [&str; 24] = ["LOD", "LODs", "UV", "UVs", "BPM", "ID", "XML", "COL", "GPU", "CPU", "LML", "GTA", "AO", "DDS", "RAM", "HUD", "PNG", "ELS", "DLS", "L", "R", "BVH", "OBJ", "MB"];
    let mut out = String::new();
    for w in t.split_inclusive(|c: char| c == ' ' || c == '/' || c == '(' || c == '-') {
        let core = w.trim_matches(|c: char| !c.is_alphanumeric());
        let caps = core.len() > 1 && core.chars().all(|c| c.is_uppercase()) && !KEEP.contains(&core);
        out.push_str(&if core == "FIVEM" { w.replace("FIVEM", "FiveM") } else if core == "ZMODELER" { w.replace("ZMODELER", "ZModeler") } else if caps || (core == "A" && !out.is_empty()) { w.to_lowercase() } else { w.to_string() });
    }
    let mut c = out.chars();
    match c.next() {
        Some(f) if t.starts_with(|c: char| c.is_uppercase()) => f.to_uppercase().collect::<String>() + c.as_str(),
        _ => out,
    }
}

/// The first letter as a capital, the rest as it is.
pub fn sentence_start(t: &str) -> String {
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// A heading and what stands quietly beside it: "SUBTREE (2)", "MATERIALS  ·  click" are cut there.
fn split_heading(t: &str) -> (String, String) {
    for (cut, end) in [(" — ", ""), ("  ·  ", ""), (" · ", ""), ("  (", ")"), (" (", ")")] {
        if let Some((a, b)) = t.split_once(cut) {
            let b = b.strip_suffix(end).unwrap_or(b);
            return (sentence(a.trim()), sentence(b.trim()).to_string());
        }
    }
    (sentence(t), String::new())
}

/// Heading of a part of a panel. One style everywhere, above the card it names.
pub fn section(ui: &mut egui::Ui, t: &str) {
    let (a, b) = split_heading(t);
    let mut c = b.chars();
    let b = match (c.next(), b.chars().nth(1)) {
        (Some(f), Some(s)) if s.is_lowercase() => f.to_lowercase().collect::<String>() + c.as_str(),
        _ => b,
    };
    heading(ui, &a, &b);
}

pub fn heading(ui: &mut egui::Ui, t: &str, beside: &str) {
    // the first heading of a panel needs no air above it
    if ui.min_rect().height() > 6.0 {
        ui.add_space(8.0);
    }
    line(ui, t, beside, pt(15.0), 20.0);
}

/// Heading inside a card, a window or a menu.
pub fn sub(ui: &mut egui::Ui, t: &str) {
    if ui.min_rect().height() > 6.0 {
        ui.add_space(4.0);
    }
    let (a, b) = split_heading(t);
    line(ui, &a, &b, pt(13.0), 18.0);
}

fn line(ui: &mut egui::Ui, t: &str, beside: &str, size: f32, h: f32) {
    ui.horizontal(|ui| {
        ui.set_min_height(h);
        ui.label(egui::RichText::new(t).font(FontId::new(size, bold())).color(STRONG()));
        if !beside.is_empty() {
            ui.label(egui::RichText::new(beside).size(pt(11.0)).color(TEXT_DIM()));
        }
    });
}

/// Name of a group of entries in a menu.
pub fn menu_head(ui: &mut egui::Ui, t: &str) -> egui::Response {
    ui.label(egui::RichText::new(t).size(pt(11.0)).color(TEXT_FAINT()))
}

/// The raised surface: lighter than the panel, a fine border, light on its upper edge, a short shadow.
pub fn raised() -> egui::Frame {
    let f = egui::Frame::new().fill(BG_RAISED()).stroke(Stroke::new(1.0, BORDER())).corner_radius(CornerRadius::same(6));
    if depth() { f.shadow(egui::Shadow { offset: [0, 2], blur: 5, spread: 0, color: shade(90) }) } else { f }
}

/// A panel standing on [`PAGE`].
pub fn panel_on_page(p: &egui::Painter, r: egui::Rect) {
    let f = raised();
    p.add(f.shadow.as_shape(r, f.corner_radius));
    p.rect(r, f.corner_radius, BG(), f.stroke, egui::StrokeKind::Inside);
    lit_edge(p, r);
}

/// Light along the upper edge of a raised surface.
pub fn lit_edge(p: &egui::Painter, r: egui::Rect) {
    p.hline(r.left() + 5.0..=r.right() - 5.0, r.top() + 1.0, Stroke::new(1.0, lit()));
}

/// A group of rows on a raised surface.
pub fn card<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let r = raised().inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        f(ui)
    });
    lit_edge(ui.painter(), r.response.rect);
    ui.add_space(2.0);
    r.inner
}

/// What used to be a coloured label: a quiet word, only an error or a warning keeps its colour. A theme
/// with its own palette keeps the coloured label. One widget, so a wrapped row moves it as a whole.
pub fn chip(ui: &mut egui::Ui, t: &str, c: Color32) -> egui::Response {
    let t = sentence(t);
    if depth() {
        let col = if c == ERROR() || c == ORANGE() { c } else { TEXT_DIM() };
        return ui.label(egui::RichText::new(t).size(pt(11.0)).color(col));
    }
    let g = ui.painter().layout_no_wrap(t, FontId::new(pt(11.0), bold()), c);
    let (r, resp) = ui.allocate_exact_size(g.size() + Vec2::new(10.0, 2.0), egui::Sense::hover());
    ui.painter().rect_filled(r, rad(3), c.gamma_multiply(0.16));
    ui.painter().galley(r.min + Vec2::new(5.0, 1.0), g, c);
    resp
}

/// Numbers and names of a panel stand in the text face; monospace is for file lines.
pub fn plain(t: impl Into<String>) -> egui::RichText {
    egui::RichText::new(t)
}

/// Switch to a theme: fill the token table and restyle egui.
pub fn install(ctx: &egui::Context, t: &Theme) {
    fill(t);
    let size = |old: f32| pt(old) + t.font_delta;
    let (f, d) = (t.font_delta, t.density);
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::new(size(11.0), FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(size(13.0), FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(size(13.0), FontFamily::Proportional)),
            (TextStyle::Heading, FontId::new(size(16.0), bold())),
            (TextStyle::Monospace, FontId::new(13.0 + f, FontFamily::Monospace)),
        ]
        .into();
        let sp = &mut s.spacing;
        sp.item_spacing = Vec2::new(6.0, 4.0) * d;
        // the edge line counts to the height of a button: with it a row is as high as without
        sp.button_padding = Vec2::new(8.0, if depth() { 2.0 } else { 3.0 }) * d;
        sp.interact_size = Vec2::new(24.0, 22.0 * d);
        sp.indent = 14.0;
        sp.menu_margin = Margin::same(6);
        sp.window_margin = Margin::same(8);
        sp.scroll.bar_width = 6.0;
        sp.scroll.floating = true;

        let v = &mut s.visuals;
        *v = if t.light { egui::Visuals::light() } else { egui::Visuals::dark() };
        v.panel_fill = BG();
        v.window_fill = BG_RAISED();
        v.window_stroke = Stroke::new(1.0, BORDER());
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(6);
        v.extreme_bg_color = BG_INPUT();
        v.faint_bg_color = BG_STRIPE();
        v.hyperlink_color = LINK();
        v.selection.bg_fill = ACCENT_DIM();
        v.selection.stroke = Stroke::new(1.0, STRONG());
        v.override_text_color = None;
        v.window_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: shade(170) };
        v.popup_shadow = egui::Shadow { offset: [0, 5], blur: 14, spread: 0, color: shade(150) };
        let r = CornerRadius::same(4);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = BG();
        w.noninteractive.weak_bg_fill = BG();
        w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER());
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT());
        w.noninteractive.corner_radius = r;
        w.inactive.bg_fill = BTN_STRONG();
        w.inactive.weak_bg_fill = BTN();
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT());
        w.inactive.corner_radius = r;
        w.hovered.bg_fill = BTN_HOVER();
        w.hovered.weak_bg_fill = BTN_HOVER();
        w.hovered.bg_stroke = Stroke::new(1.0, if depth() { over(48) } else { BORDER() });
        w.hovered.fg_stroke = Stroke::new(1.0, STRONG());
        w.hovered.corner_radius = r;
        w.hovered.expansion = 0.0;
        w.active.bg_fill = BTN_ACTIVE();
        w.active.weak_bg_fill = BTN_ACTIVE();
        w.active.bg_stroke = Stroke::new(1.0, FOCUS());
        w.active.fg_stroke = Stroke::new(1.0, STRONG());
        w.active.corner_radius = r;
        w.active.expansion = 0.0;
        w.open = w.active;
    });
}

/// egui_dock style matched to the theme.
pub fn dock_style(style: &egui::Style) -> egui_dock::Style {
    let mut d = egui_dock::Style::from_egui(style);
    d.main_surface_border_stroke = Stroke::NONE;
    d.dock_area_padding = None;
    // with depth the panels stand apart as surfaces on the darker ground
    d.separator.width = if depth() { 6.0 } else { 2.0 };
    d.separator.extra = 70.0;
    d.separator.color_idle = BG_DARK();
    d.separator.color_hovered = ACCENT_DIM();
    d.separator.color_dragged = ACCENT();
    d.tab_bar.bg_fill = BG_DARK();
    d.tab_bar.height = 26.0;
    d.tab_bar.hline_color = if depth() { BG_DARK() } else { BORDER() };
    d.tab_bar.corner_radius = CornerRadius::ZERO;
    // the list at the end of the bar leads to every tab (`App::tab_lists`)
    d.tab_bar.show_scroll_bar_on_overflow = false;
    d.tab.tab_body.bg_fill = BG();
    d.tab.tab_body.stroke = Stroke::NONE;
    d.tab.tab_body.inner_margin = Margin::same(0);
    d.tab.hline_below_active_tab_name = !depth();
    let tab = |bg: Color32, fg: Color32| egui_dock::TabInteractionStyle {
        outline_color: Color32::TRANSPARENT,
        corner_radius: CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 },
        bg_fill: bg,
        text_color: fg,
    };
    d.tab.active = tab(BG(), TEXT());
    d.tab.focused = tab(BG(), STRONG());
    d.tab.inactive = tab(BG_DARK(), TEXT_DIM());
    d.tab.hovered = tab(TAB_HOVER(), TEXT());
    d.tab.active_with_kb_focus = d.tab.active.clone();
    d.tab.inactive_with_kb_focus = d.tab.inactive.clone();
    d.tab.focused_with_kb_focus = d.tab.focused.clone();
    d.buttons.close_tab_color = TEXT_FAINT();
    d.buttons.close_tab_active_color = TEXT();
    d.buttons.close_tab_bg_fill = fit(Color32::from_rgb(0x30, 0x33, 0x39));
    d
}


#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let l = |c: Color32| {
            let f = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        let (a, b) = (l(a), l(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Every pair of colours the panels put together, in both themes with Upfit's own look.
    #[test]
    fn text_of_upfits_own_themes_can_be_read() {
        for id in ["upfit-dark", "light"] {
            let t = Theme::builtin(id).unwrap();
            assert_eq!(t.id, id);
            for fg in ["text", "text_strong", "text_dim", "text_faint", "warning", "error", "accent_soft"] {
                for bg in ["background", "background_dark", "raised", "input"] {
                    let c = contrast(t.color(fg), t.color(bg));
                    assert!(c >= 4.5, "{id}: {fg} on {bg}: {c:.1}");
                }
            }
            for (fg, bg) in [("text", "accent_dim"), ("text_strong", "accent_dim"), ("text_dim", "button"), ("text", "button")] {
                let c = contrast(t.color(fg), t.color(bg));
                assert!(c >= 4.5, "{id}: {fg} on {bg}: {c:.1}");
            }
        }
    }

    /// The same for the colours that are worked out from the theme. In a process of its own: the table of
    /// colours is shared, and other tests draw with it at the same time.
    #[test]
    fn worked_out_colours_can_be_read_in_every_theme() {
        if std::env::var_os("UPFIT_TEST_THEMES").is_none() {
            let o = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "theme::tests::worked_out_colours_can_be_read_in_every_theme", "--nocapture"])
                .env("UPFIT_TEST_THEMES", "1")
                .output()
                .unwrap();
            let t = String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr);
            assert!(o.status.success() && t.contains("1 passed"), "{t}");
            return;
        }
        let ctx = egui::Context::default();
        for id in ["light", "upfit-dark"] {
            install(&ctx, &Theme::builtin(id).unwrap());
            for (what, a, b, least) in [
                ("main button", MAIN_TEXT(), ACCENT(), 4.5),
                ("switched on", STRONG(), ON(), 4.5),
                ("page", TEXT_DIM(), PAGE(), 4.5),
                ("file lines", TEXT(), INK(), 4.5),
                ("focus ring", FOCUS(), BG(), 3.0),
                ("focus ring on a button", FOCUS(), BTN(), 3.0),
                ("part icon", tree_icon(false), BG(), 3.0),
                ("mesh icon", tree_icon(true), BG(), 3.0),
                // greyed out must still be legible, and look weaker than hints
                ("greyed out", OFF_TEXT(), BG_DARK(), 2.5),
            ] {
                let c = contrast(a, b);
                assert!(c >= least, "{id}: {what}: {c:.1}");
            }
        }
    }

    /// The themes with the colours of the originals: only what they had is held to a floor.
    #[test]
    fn text_of_the_other_themes_did_not_get_worse() {
        for id in ["zmodeler", "blender"] {
            let t = Theme::builtin(id).unwrap();
            for bg in ["background", "raised", "input"] {
                for (fg, least) in [("text", 4.5), ("text_strong", 4.5), ("text_dim", 3.0)] {
                    let c = contrast(t.color(fg), t.color(bg));
                    assert!(c >= least, "{id}: {fg} on {bg}: {c:.1}");
                }
            }
            // the main button, also the one of the start screen
            let c = contrast(t.color("text_strong"), t.color("accent"));
            assert!(c >= 3.9, "{id}: main button: {c:.1}");
        }
    }

    /// Characters in the texts of the program: every string of the app's sources.
    fn used() -> std::collections::BTreeSet<char> {
        let mut v = std::collections::BTreeSet::new();
        for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
            let f = f.unwrap().path();
            if f.extension().is_none_or(|x| x != "rs") {
                continue;
            }
            let t = std::fs::read_to_string(f).unwrap();
            for l in t.split("#[cfg(test)]").next().unwrap().lines().filter(|l| !l.trim_start().starts_with("//")) {
                v.extend(l.split('"').skip(1).step_by(2).flat_map(str::chars).filter(|c| !c.is_control()));
            }
        }
        v.remove(&'\u{feff}');
        v
    }

    /// No boxes: each character the program writes has a glyph in every face it is written in. Those
    /// Barlow lacks come from Upfit's own signs or Inter, never from egui's fonts.
    #[test]
    fn every_character_has_a_glyph_of_ours() {
        let has = |keep: &[&str], c: char| {
            let mut f = fonts();
            for v in f.families.values_mut() {
                v.retain(|n| keep.contains(&n.as_str()));
            }
            let ctx = egui::Context::default();
            ctx.set_fonts(f);
            let mut ok = false;
            let _ = ctx.run_ui(Default::default(), |ui| {
                ok = ui.ctx().fonts_mut(|f| [FontFamily::Proportional, medium(), bold()].into_iter().all(|x| f.has_glyph(&FontId::new(14.0, x), c)));
            });
            ok
        };
        let chars = used();
        assert!(chars.contains(&'…') && chars.contains(&'▸'), "the scan found nothing");
        let ours = ["barlow", "barlow-medium", "barlow-semibold", "signs", "inter", "inter-semibold"];
        let barlow = ["barlow", "barlow-medium", "barlow-semibold"];
        let (mut missing, mut borrowed) = (vec![], vec![]);
        for &c in chars.iter().filter(|c| !c.is_ascii()) {
            if !has(&ours, c) {
                missing.push(c);
            } else if !has(&barlow, c) {
                borrowed.push(c);
            }
        }
        assert!(missing.is_empty(), "no glyph for {missing:?}; not in Barlow: {borrowed:?}");
        for c in ('!'..='~').chain(['×', '…', '°', '·', '–', '—', '≤', '≥', '€', 'é', 'ü']) {
            assert!(has(&barlow, c), "Barlow lost {c:?}");
        }
    }

    #[test]
    fn digits_are_equally_wide() {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts());
        let _ = ctx.run_ui(Default::default(), |ui| {
            for fam in [FontFamily::Proportional, medium(), bold()] {
                let w: Vec<f32> = ('0'..='9').map(|c| ui.ctx().fonts_mut(|f| f.glyph_width(&FontId::new(14.0, fam.clone()), c))).collect();
                assert!(w.iter().all(|x| (x - w[0]).abs() < 0.01), "{fam:?} {w:?}");
            }
        });
    }

    #[test]
    fn headings_in_sentence_case() {
        assert_eq!(sentence("SIREN SETTING"), "Siren setting");
        assert_eq!(split_heading("TRANSFORM (LOCAL)"), ("Transform".into(), "Local".into()));
        assert_eq!(split_heading("SELECTED SIRENS (3)"), ("Selected sirens".into(), "3".into()));
        assert_eq!(sentence("LOD SLOTS"), "LOD slots");
        assert_eq!(sentence("FLAG_LAW_ENFORCEMENT"), "FLAG_LAW_ENFORCEMENT".to_string());
        assert_eq!(sentence("step 3/32"), "step 3/32");
    }
}
