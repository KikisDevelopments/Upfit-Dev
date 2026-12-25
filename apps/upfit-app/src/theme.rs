//! egui style of the app: Inter font, compact spacing, colours from the theme tokens
//! (`tokens.rs`).

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle, Vec2};
use std::sync::Arc;

pub use crate::tokens::*;

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "inter".into(),
        Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Inter-400.ttf"))),
    );
    fonts.font_data.insert(
        "inter-semibold".into(),
        Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Inter-600.ttf"))),
    );
    // Inter first; egui's default fonts stay as fallback for symbols/emoji.
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "inter".into());
    let mut b = vec!["inter-semibold".to_string()];
    b.extend(fonts.families[&FontFamily::Proportional].iter().skip(1).cloned());
    fonts.families.insert(bold(), b);
    ctx.set_fonts(fonts);
    install(ctx, &Theme::default());
}

/// Switch to a theme: fill the token table and restyle egui.
pub fn install(ctx: &egui::Context, t: &Theme) {
    fill(t);
    let (f, d) = (t.font_delta, t.density);
    let own = t.id != "upfit-dark";
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::new(11.0 + f, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(13.0 + f, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(13.0 + f, FontFamily::Proportional)),
            (TextStyle::Heading, FontId::new(16.0 + f, bold())),
            (TextStyle::Monospace, FontId::new(12.0 + f, FontFamily::Monospace)),
        ]
        .into();
        let sp = &mut s.spacing;
        sp.item_spacing = Vec2::new(6.0, 4.0) * d;
        sp.button_padding = Vec2::new(8.0, 3.0) * d;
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
        v.hyperlink_color = ACCENT();
        v.selection.bg_fill = ACCENT_DIM();
        v.selection.stroke = Stroke::new(1.0, if own { STRONG() } else { ACCENT() });
        v.override_text_color = None;
        v.window_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(140) };
        v.popup_shadow = egui::Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(120) };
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
        // Upfit Dark keeps its own in-between shades; other themes use their button colours
        w.hovered.bg_fill = if own { BTN_HOVER() } else { Color32::from_rgb(0x30, 0x33, 0x39) };
        w.hovered.weak_bg_fill = BTN_HOVER();
        w.hovered.bg_stroke = Stroke::new(1.0, if own { BORDER() } else { Color32::from_rgb(0x3C, 0x40, 0x48) });
        w.hovered.fg_stroke = Stroke::new(1.0, STRONG());
        w.hovered.corner_radius = r;
        w.hovered.expansion = 0.0;
        w.active.bg_fill = BTN_ACTIVE();
        w.active.weak_bg_fill = BTN_ACTIVE();
        w.active.bg_stroke = Stroke::new(1.0, ACCENT());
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
    d.separator.width = 2.0;
    d.separator.extra = 70.0;
    d.separator.color_idle = BG_DARK();
    d.separator.color_hovered = ACCENT_DIM();
    d.separator.color_dragged = ACCENT();
    d.tab_bar.bg_fill = BG_DARK();
    d.tab_bar.height = 26.0;
    d.tab_bar.hline_color = BORDER();
    d.tab_bar.corner_radius = CornerRadius::ZERO;
    d.tab.tab_body.bg_fill = BG();
    d.tab.tab_body.stroke = Stroke::NONE;
    d.tab.tab_body.inner_margin = Margin::same(0);
    d.tab.hline_below_active_tab_name = true;
    let tab = |bg: Color32, fg: Color32| egui_dock::TabInteractionStyle {
        outline_color: Color32::TRANSPARENT,
        corner_radius: CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 },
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
