//! Animated add-on preview: an add-on preview state carrying a
//! [`upfit_sdk::PreviewPattern`] plays on the model through the lighting editor's EXISTING
//! siren playback (same clock `st.lighting.time`, same emissive / corona renderer):
//!
//! * the pattern's siren part becomes a temporary siren-setting override the lighting preview
//!   plays instead of the project's (the project data is never touched);
//! * per-extra tracks switch extras on / off at the pattern's steps (ELS switches extras).
//!
//! Pure parts ([`override_setting`], [`extras_at`]) are unit-tested.

use upfit_meta::carcols::{SirenLight, SirenMotion, SirenSetting};
use upfit_sdk::{seq_bit, PreviewPattern};

use crate::app::State;

/// The pattern being played.
#[derive(Clone, Debug)]
#[allow(dead_code)] // addon / state: identification for logs and future UI
pub struct Playback {
    pub addon: String,
    pub state: String,
    pub pattern: PreviewPattern,
    /// Siren setting the lighting preview plays while this is active.
    pub setting: Option<SirenSetting>,
    /// Step the extras were last switched for.
    pub last_step: Option<usize>,
}

fn hex_rgb(s: &str) -> Option<u32> {
    let h = s.strip_prefix('#')?;
    (h.len() == 6).then(|| u32::from_str_radix(h, 16).ok()).flatten()
}

/// The siren setting a pattern plays: its own `siren_setting`, else the project's (else a blank
/// one); with siren tracks, every row without a track is dark and tracked rows flash their
/// sequencer (colour override optional). `None` when the pattern has no siren part.
pub fn override_setting(p: &PreviewPattern, project: Option<&SirenSetting>) -> Option<SirenSetting> {
    if p.siren_setting.is_none() && p.sirens.is_empty() {
        return None;
    }
    let mut s: SirenSetting = p
        .siren_setting
        .as_ref()
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .or_else(|| project.cloned())
        .unwrap_or_else(|| {
            let mut b = SirenSetting::default();
            b.resize(20);
            b
        });
    if !p.sirens.is_empty() {
        for r in &mut s.sirens {
            r.flashiness.sequencer = 0;
            r.rotation.sequencer = 0;
            r.flash = true;
            r.rotate = false;
        }
        for t in &p.sirens {
            if t.id == 0 || t.id > 64 {
                continue;
            }
            let i = t.id as usize - 1;
            if s.sirens.len() <= i {
                s.sirens.resize(i + 1, SirenLight { flashiness: SirenMotion { sequencer: 0, ..SirenMotion::default() }, ..SirenLight::default() });
            }
            let r = &mut s.sirens[i];
            r.flash = true;
            r.rotate = false;
            r.flashiness.sequencer = t.sequencer;
            r.flashiness.multiples = t.multiples.max(1);
            if let Some(c) = t.color.as_deref().and_then(hex_rgb) {
                r.color = 0xFF00_0000 | c;
            }
        }
    }
    if p.bpm > 0 {
        s.sequencer_bpm = p.bpm;
    }
    if p.time_multiplier > 0.0 {
        s.time_multiplier = p.time_multiplier;
    }
    Some(s)
}

/// Extra number -> shown, at `step`.
pub fn extras_at(p: &PreviewPattern, step: usize) -> Vec<(u32, bool)> {
    p.extras.iter().map(|t| (t.id, seq_bit(t.sequencer, step))).collect()
}

/// Step of the pattern at the lighting clock.
pub fn step(st: &State, p: &PreviewPattern) -> usize {
    let bpm = st.addons.playback.as_ref().and_then(|b| b.setting.as_ref()).map(|s| s.sequencer_bpm).unwrap_or(220);
    p.step_at(st.lighting.time, bpm)
}

/// Siren setting override for the lighting preview (`lighting_panel::tick` / overlay).
pub fn siren_override(st: &State) -> Option<SirenSetting> {
    st.addons.playback.as_ref().and_then(|b| b.setting.clone())
}

/// Start playing `p` (called by `addons_ui::apply_state`).
pub fn start(st: &mut State, addon: &str, state: &str, p: PreviewPattern, project: Option<&SirenSetting>) {
    let setting = override_setting(&p, project);
    st.addons.playback = Some(Playback { addon: addon.into(), state: state.into(), pattern: p, setting, last_step: None });
    st.lighting.preview = true;
    st.lighting.sirens_on = true;
    if st.args.siren_play.is_none() {
        st.lighting.playing = true;
    }
    st.viewport_dirty = true;
    tick(st);
}

pub fn stop(st: &mut State) {
    st.addons.playback = None;
}

/// Per frame: switch the pattern's extras when the step changes.
pub fn tick(st: &mut State) {
    let Some(pb) = st.addons.playback.as_ref() else { return };
    if pb.pattern.extras.is_empty() {
        return;
    }
    let p = pb.pattern.clone();
    let s = step(st, &p);
    if st.addons.playback.as_ref().and_then(|b| b.last_step) == Some(s) {
        return;
    }
    for (e, on) in extras_at(&p, s) {
        st.meta.extras_on.insert(e, on);
    }
    crate::meta_panel::apply_extras_preview(st);
    if let Some(b) = st.addons.playback.as_mut() {
        b.last_step = Some(s);
    }
    st.draws_dirty = true;
    st.viewport_dirty = true;
}

/// HUD text of the playing pattern (step + note).
pub fn hud(st: &State) -> Option<String> {
    let pb = st.addons.playback.as_ref()?;
    let s = step(st, &pb.pattern);
    let bpm = pb.setting.as_ref().map(|x| x.sequencer_bpm).unwrap_or(if pb.pattern.bpm == 0 { 220 } else { pb.pattern.bpm });
    let mut t = format!("pattern step {:>2}/32 · {bpm} BPM", s + 1);
    if !pb.pattern.extras.is_empty() {
        let on: Vec<String> = extras_at(&pb.pattern, s).into_iter().filter(|x| x.1).map(|x| x.0.to_string()).collect();
        t += &format!(" · extras lit [{}]", on.join(" "));
    }
    if !pb.pattern.note.is_empty() {
        t += &format!(" · {}", pb.pattern.note);
    }
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use upfit_sdk::PatternTrack;

    #[test]
    fn tracks_override_the_project_setting() {
        let mut proj = SirenSetting::default();
        proj.resize(4);
        proj.sirens[3].flashiness.sequencer = 0xFFFF_FFFF;
        let p = PreviewPattern { bpm: 480, sirens: vec![PatternTrack { id: 2, sequencer: 0xCCCC_CCCC, multiples: 0, color: Some("#0000FF".into()) }, PatternTrack { id: 6, sequencer: 1, ..Default::default() }], ..Default::default() };
        let s = override_setting(&p, Some(&proj)).unwrap();
        assert_eq!(s.sequencer_bpm, 480);
        assert_eq!(s.sirens.len(), 6, "rows grow for a track beyond the setting");
        assert_eq!(s.sirens[1].flashiness.sequencer, 0xCCCC_CCCC);
        assert_eq!(s.sirens[1].flashiness.multiples, 1);
        assert_eq!(s.sirens[1].color, 0xFF00_00FF);
        assert_eq!(s.sirens[3].flashiness.sequencer, 0, "untracked rows dark");
        // lit on step 0, dark on step 2 at 480 BPM (8 steps/s)
        assert!(s.sirens[1].lit_at(0.01, s.sequencer_bpm, s.time_multiplier));
        assert!(!s.sirens[1].lit_at(2.0 / 8.0 + 0.01, s.sequencer_bpm, s.time_multiplier));
        // a full setting (DLS stage) plays as is
        let mut stage = SirenSetting::default();
        stage.sequencer_bpm = 300;
        let p2 = PreviewPattern { siren_setting: Some(serde_json::to_value(&stage).unwrap()), ..Default::default() };
        assert_eq!(override_setting(&p2, Some(&proj)).unwrap(), stage);
        assert!(override_setting(&PreviewPattern::default(), Some(&proj)).is_none());
    }

    #[test]
    fn extras_follow_their_sequencers() {
        let p = PreviewPattern { bpm: 600, extras: vec![PatternTrack { id: 1, sequencer: 0xCCCC_CCCC, ..Default::default() }, PatternTrack { id: 2, sequencer: 0x3333_3333, ..Default::default() }], ..Default::default() };
        assert_eq!(extras_at(&p, 0), [(1, true), (2, false)]);
        assert_eq!(extras_at(&p, 2), [(1, false), (2, true)]);
        assert_eq!(p.step_at(0.0, 220), 0);
        assert_eq!(p.step_at(0.25, 220), 2, "600 BPM = 10 steps/s");
    }
}
