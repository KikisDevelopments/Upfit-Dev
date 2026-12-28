//! The speed of the siren pattern (`sequencerBpm`), as a control that can be found.
//!
//! One row, drawn beside Play in the Siren pattern tab and in the Lighting tab: a slider over the
//! usual range, the number (typing reaches the full range) and a few speeds of the game's own cars.
//! Both places edit the one field of the project's siren setting.

use eframe::egui::{self, RichText, Vec2};
use upfit_meta::carcols::{self, VANILLA_SIREN_BPM, VANILLA_SIREN_USERS};

use crate::app::{State, Tab};
use crate::lighting_panel as lp;
use crate::theme::{TEXT_DIM, TEXT_FAINT};
use crate::ui_script::probe_in;

/// What the slider covers: the game's own settings run from 90 to 300.
pub const SLIDER: std::ops::RangeInclusive<u32> = 30..=600;
/// What can be typed (the range of the old field).
pub const TYPED: std::ops::RangeInclusive<u32> = 1..=2000;
/// Speeds offered as buttons, out of [`VANILLA_SIREN_BPM`].
pub const PRESETS: [u32; 7] = [90, 150, 180, 200, 220, 240, 300];

#[derive(Default)]
pub struct SpeedUi {
    /// one per mouse press or typed value, so every change is one undo step
    gesture: u64,
    /// the command "Siren speed" puts the cursor into the number
    pub focus: bool,
    last_bps: f32,
    last_step: Option<usize>,
    /// steps the preview went through while playing, and how long it played
    pub steps: u64,
    pub seconds: f64,
}

impl SpeedUi {
    /// Count what the preview really shows (for the script's `sirendump`).
    pub fn count(&mut self, step: usize, dt: f32) {
        if let Some(l) = self.last_step {
            self.steps += ((step + 32 - l) % 32) as u64;
        }
        self.last_step = Some(step);
        self.seconds += dt as f64;
    }

    /// The pattern runs on from the step it is at when the speed changes: factor for the time.
    pub fn rescale(&mut self, bps: f32) -> f32 {
        let was = std::mem::replace(&mut self.last_bps, bps);
        if was > 0.0 && bps > 0.0 { was / bps } else { 1.0 }
    }
}

/// Cars of the game whose siren setting runs at `bpm`.
pub fn users(bpm: u32) -> String {
    let v: Vec<&str> = VANILLA_SIREN_USERS.iter().zip(VANILLA_SIREN_BPM).filter(|(u, b)| *b == bpm && u.1 != "-").map(|(u, _)| u.1).collect();
    v.join(", ")
}

/// The control. Returns the new speed and the undo merge key when it was changed.
/// `reason` = why it cannot be used now (greyed out).
pub fn row(ui: &mut egui::Ui, sp: &mut SpeedUi, bpm: u32, place: &str, reason: Option<&str>) -> Option<(u32, String)> {
    if ui.input(|i| i.pointer.any_pressed()) {
        sp.gesture += 1;
    }
    let mut out = None;
    let on = reason.is_none();
    let tip = |r: egui::Response| crate::icons::tip(r, "siren.bpm", reason);
    let l = ui.add_enabled(on, egui::Label::new(RichText::new("BPM").size(crate::theme::pt(12.0)).strong().color(TEXT_DIM())));
    probe_in(ui, &format!("bpm_label_{place}"), l.rect);
    tip(l);
    // slider
    let mut v = bpm;
    ui.spacing_mut().slider_width = if place != "grid" { 100.0 } else { 150.0 };
    let r = ui.add_enabled(on, egui::Slider::new(&mut v, SLIDER).show_value(false).clamping(egui::SliderClamping::Edits));
    probe_in(ui, &format!("bpm_slider_{place}"), r.rect);
    if r.changed() {
        out = Some(v);
    }
    tip(r);
    // number
    let mut v = bpm;
    let r = ui.add_enabled_ui(on, |ui| ui.add_sized([48.0, 20.0], egui::DragValue::new(&mut v).range(TYPED).speed(1.0).update_while_editing(false))).inner;
    probe_in(ui, &format!("bpm_value_{place}"), r.rect);
    if on && place == "grid" && std::mem::take(&mut sp.focus) {
        r.request_focus();
        // typing replaces the number (egui selects it only when the user clicked it)
        let mut t = egui::TextEdit::load_state(ui.ctx(), r.id).unwrap_or_default();
        t.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(&bpm.to_string())));
        t.store(ui.ctx(), r.id);
    }
    if r.changed() {
        if !r.dragged() {
            sp.gesture += 1;
        }
        out = Some(v);
    }
    tip(r);
    // the game's own speeds
    let button = |ui: &mut egui::Ui, b: u32| {
        let r = ui.add_enabled(on, egui::Button::new(RichText::new(b.to_string()).size(crate::theme::pt(11.5))).selected(on && b == bpm).min_size(Vec2::new(32.0, 20.0)));
        probe_in(ui, &format!("bpm_preset_{place}_{b}"), r.rect);
        crate::icons::tip_text(r, &format!("{b} BPM"), &format!("Speed of the game's {}.", users(b)), reason).clicked()
    };
    let need = PRESETS.len() as f32 * (34.0 + ui.spacing().item_spacing.x) + 44.0;
    if ui.available_width() > need {
        ui.add_space(4.0);
        ui.label(RichText::new("Game:").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
        for b in PRESETS {
            if button(ui, b) {
                out = Some(b);
            }
        }
    } else {
        let m = ui.add_enabled_ui(on, |ui| {
            ui.menu_button("Game speeds ▾", |ui| {
                for b in PRESETS {
                    if button(ui, b) {
                        out = Some(b);
                        ui.close();
                    }
                }
            })
        });
        probe_in(ui, &format!("bpm_presets_{place}"), m.response.rect);
    }
    out.filter(|v| *v != bpm).map(|v| (v, format!("siren-bpm-{}", sp.gesture)))
}

/// "3.67 steps/s, all 32 in 8.7 s", when there is room for it.
pub fn read_out(ui: &mut egui::Ui, bpm: u32, tm: f32) {
    let bps = carcols::beats_per_second(bpm, tm).max(1e-3);
    if ui.available_width() > 220.0 {
        ui.label(RichText::new(format!("{bps:.2} steps a second, all 32 in {:.1} s", 32.0 / bps)).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
    }
}

/// The row in the Siren pattern tab, where no other field of the setting is edited.
pub fn grid_row(st: &mut State, ui: &mut egui::Ui, s: &carcols::SirenSetting) {
    let new = row(ui, &mut st.lighting.speed, s.sequencer_bpm, "grid", None);
    if let Some((v, merge)) = new {
        let mut n = s.clone();
        n.sequencer_bpm = v;
        if lp::set_sirens(st, &n, Some(merge)) {
            st.status = format!("Siren speed: {v} BPM");
        }
    }
    read_out(ui, s.sequencer_bpm, s.time_multiplier);
}

/// Before the project has a siren setting there is nothing to set: shown greyed, with the reason.
pub fn no_setting_row(st: &mut State, ui: &mut egui::Ui) {
    st.lighting.speed.focus = false;
    ui.horizontal(|ui| {
        row(ui, &mut st.lighting.speed, 220, "grid", Some("the project has no siren setting yet; start one above"));
        ui.label(RichText::new("the pattern's speed, once there is a siren setting").size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
    });
}

/// Command "Siren speed (BPM)": the tab with the control, the cursor in the number.
pub fn open(st: &mut State) {
    st.props_tab_request = Some(Tab::SirenGrid);
    st.lighting.speed.focus = true;
}

/// `until:siren-played=N`: the pattern has been playing for N seconds since the last `sirendump`.
pub fn until(st: &State, cond: &str) -> Option<bool> {
    cond.strip_prefix("siren-played=").map(|n| st.lighting.speed.seconds >= n.parse().unwrap_or(1.0))
}

/// `sirendump`: the field, and the step rate the preview had since the last dump.
pub fn dump(st: &mut State) -> String {
    let s = lp::sirens(st);
    let l = &mut st.lighting;
    let (n, t) = (std::mem::take(&mut l.speed.steps), std::mem::take(&mut l.speed.seconds));
    let rate = if t > 0.0 { format!("{:.2}", n as f64 / t) } else { "-".into() };
    let (step, bpm) = s.map(|s| (carcols::step_at(l.time, s.sequencer_bpm, s.time_multiplier).0 + 1, s.sequencer_bpm.to_string())).unwrap_or((0, "none".into()));
    let lights: Vec<&str> = lp::TOGGLES.iter().filter(|t| l.toggles.contains(t.0)).map(|t| t.0).collect();
    format!("sirendump: bpm {bpm} step {step} playing {} steps/s {rate} over {t:.2} s | preview {} lights [{}] | undo {}", l.playing, l.preview, lights.join(","), st.history.undo_depth())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_speeds_of_the_game() {
        for b in PRESETS {
            assert!(!users(b).is_empty(), "{b}");
            assert!(SLIDER.contains(&b));
        }
        for b in VANILLA_SIREN_BPM {
            assert!(SLIDER.contains(&b));
        }
        assert!(users(220).contains("police, sheriff"));
    }

    #[test]
    fn a_new_speed_keeps_the_step() {
        let mut sp = SpeedUi::default();
        let bps = |b| carcols::beats_per_second(b, 1.0);
        let mut t = 5.0f32;
        t *= sp.rescale(bps(220));
        assert_eq!(t, 5.0);
        let before = carcols::step_at(t, 220, 1.0).0;
        t *= sp.rescale(bps(90));
        assert_eq!(carcols::step_at(t, 90, 1.0).0, before);
        assert!(t > 12.0);
    }

    #[test]
    fn counted_steps_wrap() {
        let mut sp = SpeedUi::default();
        for s in [30, 31, 0, 1] {
            sp.count(s, 0.1);
        }
        assert_eq!(sp.steps, 3);
    }
}
