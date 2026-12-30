//! `carcols.meta` (`CVehicleModelInfoVarGlobal`): siren settings + light settings, typed, on the
//! lossless [`crate::xml`] DOM (owned by the lighting editor).
//!
//! * [`CarcolsFile`] keeps the whole document (Kits, plates, colours, wheels... pass through
//!   untouched); `Document::parse(s).to_string() == s` for every vanilla/modder file.
//! * [`SirenSetting`] = one `<Sirens><Item>` (`sirenSettings`), [`LightSetting`] = one
//!   `<Lights><Item>` (`vehicleLightSettings`). `from_element` / `to_element` convert; children
//!   the schema does not know are kept verbatim in `extra` and written back at the end.
//! * [`CarcolsFile::upsert_siren`] / [`CarcolsFile::upsert_light`] replace the item with the same
//!   id only when its typed value differs (an unchanged item keeps its raw bytes) or append.
//!
//! Schema (field names, order, types) = the game's `.meta`/`.ymt` dialect as CodeWalker's
//! `CarColsFile.cs` reads it (read-only oracle: `sirenSettings`, `sirenLight`, `vehicleLightSettings`,
//! `vehicleLight`, `vehicleCorona`), measured against the vanilla `carcols.ymt` (base + update,
//! 14 siren settings x 20 lights, 77 light settings; `tools/carcols_corpus_report.py`).
//!
//! Sequencers are 32-bit; step 1 (the first beat) is the most significant bit, as every community
//! guide and editor writes the binary string left to right ([`seq_bit`]). The file stores them as
//! unsigned decimal (`.meta`) or signed (`-1`, CodeWalker's ymt XML); both parse, we write unsigned.
//!
//! **Id contract for packaging:** `carvariations.meta` `<sirenSettings value>` /
//! `<lightSettings value>` refer to these ids. Both are bytes in vanilla (CodeWalker
//! `CVehicleModelInfoVariation`: `byte lightSettings/sirenSettings`; ids > 255 wrap and collide);
//! the SirenSetting Limit Adjuster widens siren ids to 65535 and the lights per setting to 32.
//! [`package_ids`] picks deterministic ids from the model name outside the vanilla ranges;
//! [`package_carcols`] writes the file and [`set_carvariations_ids`] patches a carvariations
//! document. The metadata/export sibling (`vehicles`/`carvariations`) calls these.

use crate::siren_limit::{reserved_siren_text, SirenLimit};
use crate::xml::{Document, Element, Node, Result, XmlError};
use serde::{Deserialize, Serialize};

/// Vanilla siren lights per setting.
pub const VANILLA_SIREN_LIMIT: usize = SirenLimit::GAME.rows() as usize;
/// Siren setting ids the game uses. Measured on the installed game with
/// `tools/measure_game_ids.py` over all its carcols and carvariations files (base, update, every
/// DLC): 0..13 are in the base `carcols.ymt`, 14..20 in DLC `carcols.meta` files (riot2, pbus2,
/// the 2023 to 2025 police cars). A DLC with new police cars can add more: run the script again.
pub const VANILLA_SIREN_IDS: std::ops::RangeInclusive<u32> = 0..=20;
/// Light setting ids of the base + update `carcols.ymt` only. DLC cars use many more: see
/// [`GAME_LIGHT_IDS`] / [`is_game_light_id`].
#[deprecated(note = "base files only; use GAME_LIGHT_IDS / is_game_light_id")]
pub const VANILLA_LIGHT_IDS: std::ops::RangeInclusive<u32> = 0..=76;
/// Light setting ids the game's own cars use, first..=last (208 ids, up to 217). Measured like
/// [`VANILLA_SIREN_IDS`]; every id a carvariations file refers to is in the list.
pub const GAME_LIGHT_IDS: [(u32, u32); 7] = [(0, 88), (90, 114), (116, 196), (198, 198), (202, 202), (205, 207), (210, 217)];
/// Light setting ids Upfit picks from: the ones no game car uses, without 248 (a common hand-picked
/// value, ZModeler templates) and 255 (the highest byte, not tried).
pub const FREE_LIGHT_IDS: [(u32, u32); 8] = [(89, 89), (115, 115), (197, 197), (199, 201), (203, 204), (208, 209), (218, 247), (249, 254)];

/// A game car already has this light setting id.
pub fn is_game_light_id(id: u32) -> bool {
    in_ranges(&GAME_LIGHT_IDS, id)
}

pub(crate) fn in_ranges(r: &[(u32, u32)], id: u32) -> bool {
    r.iter().any(|&(a, b)| (a..=b).contains(&id))
}

fn meta_err<T>(msg: impl Into<String>) -> Result<T> {
    Err(XmlError::Meta(msg.into()))
}

// ------------------------------------------------------------------ scalars --

/// Parse a sequencer / colour: unsigned or signed decimal (`-1`) or `0x` hex -> u32 bits.
pub fn parse_u32(s: &str) -> Option<u32> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u32::from_str_radix(h, 16).ok();
    }
    if let Ok(v) = s.parse::<u32>() {
        return Some(v);
    }
    s.parse::<i64>().ok().filter(|v| *v >= i32::MIN as i64 && *v < 0).map(|v| v as i32 as u32)
}

fn parse_f32(s: &str) -> Option<f32> {
    s.trim().parse::<f32>().ok()
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.trim() {
        "true" | "True" | "1" => Some(true),
        "false" | "False" | "0" => Some(false),
        _ => None,
    }
}

/// Shortest text that parses back to the same f32 (`1`, `2.29061`, `0.1`).
pub fn fmt_f32(v: f32) -> String {
    let s = format!("{v}");
    if s == "-0" { "0".into() } else { s }
}

/// `0xAARRGGBB`
pub fn fmt_color(c: u32) -> String {
    format!("0x{c:08X}")
}

// --------------------------------------------------------------- sequencers --

/// Bit for `step` (0 = first beat = most significant bit).
pub fn seq_bit(seq: u32, step: usize) -> bool {
    seq >> (31 - (step % 32)) & 1 == 1
}

/// `seq` with `step` set to `on`.
pub fn seq_set(seq: u32, step: usize, on: bool) -> u32 {
    let m = 1u32 << (31 - (step % 32));
    if on { seq | m } else { seq & !m }
}

/// `"1010..."` (32 chars, step 1 first).
pub fn seq_to_bits(seq: u32) -> String {
    format!("{seq:032b}")
}

/// Parse a binary string (shorter strings are left-aligned: `"1100"` = steps 1-2 on).
pub fn seq_from_bits(s: &str) -> Option<u32> {
    let b: String = s.chars().filter(|c| !c.is_whitespace() && *c != '_').collect();
    if b.is_empty() || b.len() > 32 || !b.chars().all(|c| c == '0' || c == '1') {
        return None;
    }
    let v = u32::from_str_radix(&b, 2).ok()?;
    Some(v << (32 - b.len()))
}

/// Pattern later in time by `n` steps (wraps).
pub fn seq_shift(seq: u32, n: i32) -> u32 {
    seq.rotate_right(n.rem_euclid(32) as u32)
}

/// Step order reversed (step 1 <-> step 32).
pub fn seq_reverse(seq: u32) -> u32 {
    seq.reverse_bits()
}

/// Beats per second of a setting (`sequencerBpm` x `timeMultiplier`; dwnstr docs: timeMultiplier
/// multiplies the BPM).
pub fn beats_per_second(bpm: u32, time_multiplier: f32) -> f32 {
    bpm as f32 * time_multiplier.max(0.0) / 60.0
}

/// Step (0..32) and the fraction through it at time `t` seconds after the pattern started.
pub fn step_at(t: f32, bpm: u32, time_multiplier: f32) -> (usize, f32) {
    let b = (t.max(0.0) * beats_per_second(bpm, time_multiplier)) as f64;
    ((b.floor() as u64 % 32) as usize, b.fract() as f32)
}

/// Preview of one sequencer channel at time `t`: on when the step's bit is set; with
/// `multiples` > 1 the beat flashes that many times (on for the first half of each sub-beat;
/// community docs: "how often the light flashes for each beat"; the game's exact fade is not
/// reproduced).
pub fn seq_lit(seq: u32, multiples: u8, t: f32, bpm: u32, time_multiplier: f32) -> bool {
    let (step, frac) = step_at(t, bpm, time_multiplier);
    if !seq_bit(seq, step) {
        return false;
    }
    let m = multiples.max(1) as f32;
    m <= 1.0 || (frac * m).fract() < 0.5
}

/// `speed` that makes one cycle (one flash, one turn) last one second when `syncToBpm` is off.
/// modding-forum guides 18 and 20: `BPM / 100 x 16` gives one cycle per beat, half of it one cycle in two
/// beats, and so on; `timeMultiplier` does not affect it. So a cycle lasts `9.6 / speed` seconds at any BPM.
pub const SPEED_ONE_PER_SECOND: f32 = 9.6;

/// Beats from one set step to the next when they are evenly spaced, also across the end of the pattern
/// (`10001000...` = 4, all ones = 1). None for an empty or uneven pattern.
pub fn beats_between_steps(seq: u32) -> Option<u32> {
    let gap = 32u32.checked_div(seq.count_ones())?;
    (gap * seq.count_ones() == 32 && seq.rotate_right(gap) == seq).then_some(gap)
}

/// `rotation.speed` with which a rotator that is not synced makes one whole turn from each set step of `seq` to the
/// next. `BPM / 100 x 16` is a turn per beat, and half, a quarter ... of it for set steps 2, 4 ... beats apart
/// (modding-forum guides 18 and 20: x 8, 4, 2, 1 for the four slow patterns). The beats follow `timeMultiplier`,
/// the speed does not, so it is part of the value. None when no speed does that: an uneven pattern, no beat.
pub fn full_turn_speed(seq: u32, bpm: u32, time_multiplier: f32) -> Option<f32> {
    let gap = beats_between_steps(seq)?;
    // 0.16 = 16 / 100; in f64, so that the file gets 2.2 and not 2.2000003
    let v = (0.16 * f64::from(bpm) * f64::from(time_multiplier) / f64::from(gap)) as f32;
    (v.is_finite() && v > 0.0).then_some(v)
}

// ------------------------------------------------------------------- schema --

/// `rotation` / `flashiness` block of a siren light.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SirenMotion {
    /// Direction of the light (radians; 0 = front, pi/2 = left/driver, -pi/2 = right).
    pub delta: f32,
    /// Start angle (radians).
    pub start: f32,
    /// Speed (used when `sync_to_bpm` is false).
    pub speed: f32,
    pub sequencer: u32,
    /// Flashes (`flashiness`) or turns (`rotation`) per beat.
    pub multiples: u8,
    pub direction: bool,
    pub sync_to_bpm: bool,
}

impl Default for SirenMotion {
    fn default() -> Self {
        SirenMotion { delta: 0.0, start: 0.0, speed: 1.0, sequencer: 0, multiples: 1, direction: false, sync_to_bpm: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SirenCorona {
    pub intensity: f32,
    pub size: f32,
    pub pull: f32,
    pub face_camera: bool,
}

impl Default for SirenCorona {
    fn default() -> Self {
        SirenCorona { intensity: 50.0, size: 0.8, pull: 0.15, face_camera: false }
    }
}

/// One `<sirens><Item>` (`sirenLight`): drawn at bone `siren<N>` (N = 1-based row).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SirenLight {
    pub rotation: SirenMotion,
    pub flashiness: SirenMotion,
    pub corona: SirenCorona,
    /// ARGB.
    pub color: u32,
    pub intensity: f32,
    pub light_group: u8,
    pub rotate: bool,
    pub scale: bool,
    pub scale_factor: u8,
    pub flash: bool,
    pub light: bool,
    pub spot_light: bool,
    pub cast_shadows: bool,
    /// Unknown child elements (verbatim XML), written after the known ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<String>,
}

impl Default for SirenLight {
    fn default() -> Self {
        SirenLight {
            rotation: SirenMotion { sync_to_bpm: true, ..Default::default() },
            flashiness: SirenMotion::default(),
            corona: SirenCorona::default(),
            color: 0xFFFF_0000,
            intensity: 1.0,
            light_group: 0,
            rotate: false,
            scale: true,
            scale_factor: 2,
            flash: true,
            light: true,
            spot_light: true,
            cast_shadows: false,
            extra: vec![],
        }
    }
}

impl SirenLight {
    /// The pattern the editor shows for this light: flashiness for flashers, rotation for
    /// rotators (vanilla rotators carry the pattern in `rotation`).
    pub fn pattern(&self) -> u32 {
        if !self.flash && self.rotate { self.rotation.sequencer } else { self.flashiness.sequencer }
    }

    /// Lit at time `t` (preview): flashers follow the flashiness sequencer, rotators the rotation
    /// sequencer, a light with neither flag set is steady. A rotator with `syncToBpm` off stays lit for the
    /// whole turn that a set step starts (guide 20: slow rotators use patterns like `1000...` for that).
    pub fn lit_at(&self, t: f32, bpm: u32, tm: f32) -> bool {
        if self.flash {
            seq_lit(self.flashiness.sequencer, self.flashiness.multiples, t, bpm, tm)
        } else if self.rotate && !self.rotation.sync_to_bpm && self.rotation.speed > 0.0 {
            let (step, frac) = step_at(t, bpm, tm);
            // beats that one turn takes; the small extra closes the seam to the next set step
            let turn = SPEED_ONE_PER_SECOND / self.rotation.speed * beats_per_second(bpm, tm) + 1e-3;
            (0..32).take_while(|&k| k as f32 + frac < turn).any(|k| seq_bit(self.rotation.sequencer, step + 32 - k))
        } else if self.rotate {
            seq_lit(self.rotation.sequencer, self.rotation.multiples, t, bpm, tm)
        } else {
            true
        }
    }

    /// Direction of the light (radians): `flashiness.delta` for flashers and steady lights, `rotation.delta`
    /// for pure rotators. ASSUMPTION for a light with both flags: `flashiness.delta` (no source was found,
    /// and in the game's files that value is 0 for all of them).
    pub fn facing(&self) -> f32 {
        if !self.flash && self.rotate { self.rotation.delta } else { self.flashiness.delta }
    }

    /// Where the light points while nothing moves: `facing`, and for a rotator plus its `start` angle (LiveLights:
    /// "Starting rotation angle"). A flasher's `start` does not turn it: vanilla siren1 has delta 90, start 270 and
    /// sits on the left side.
    pub fn rest_heading(&self) -> f32 {
        if self.rotate { self.facing() + self.rotation.start } else { self.facing() }
    }

    /// Turns per second of a rotator. Synced to the BPM: `multiples` turns per beat (LiveLights: "How many times
    /// the corona rotates for each sequence step the light is on"), and `speed` does nothing (guide 18). Not synced:
    /// `speed` alone, see [`SPEED_ONE_PER_SECOND`].
    pub fn turns_per_second(&self, bpm: u32, tm: f32) -> f32 {
        let r = &self.rotation;
        if !self.rotate {
            0.0
        } else if r.sync_to_bpm {
            beats_per_second(bpm, tm) * r.multiples.max(1) as f32
        } else {
            r.speed.max(0.0) / SPEED_ONE_PER_SECOND
        }
    }

    /// Heading at time `t` (radians, + = towards the driver's side): a rotator turns, every other light stays at
    /// its direction. `direction` flips the way it spins; that `false` spins towards the driver's side first is an
    /// ASSUMPTION, no source names the side.
    pub fn heading_at(&self, t: f32, bpm: u32, tm: f32) -> f32 {
        // whole turns are dropped in f64, so the angle stays exact after hours of playing
        let turns = (t.max(0.0) as f64 * self.turns_per_second(bpm, tm) as f64).fract() as f32;
        let dir = if self.rotation.direction { -1.0 } else { 1.0 };
        self.rest_heading() + dir * turns * std::f32::consts::TAU
    }

    /// Size of the lens mesh against the size it is modelled at: with `scale` set it is modelled small, stays so
    /// while the light is off and grows `scaleFactor` times when it is on (guide 18: "a model scale of 0.5, and
    /// therefore a scale multiplier of 2"; Dawnstar docs: modelled at 0.01, factor 100).
    pub fn lens_scale(&self, on: bool) -> f32 {
        if self.scale && on { self.scale_factor as f32 } else { 1.0 }
    }
}

/// One `<Sirens><Item>` (`sirenSettings`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SirenSetting {
    pub id: u32,
    pub name: String,
    pub time_multiplier: f32,
    pub light_falloff_max: f32,
    pub light_falloff_exponent: f32,
    pub light_inner_cone_angle: f32,
    pub light_outer_cone_angle: f32,
    pub light_offset: f32,
    pub texture_name: String,
    pub sequencer_bpm: u32,
    pub left_head_light: u32,
    pub right_head_light: u32,
    pub left_tail_light: u32,
    pub right_tail_light: u32,
    pub left_head_light_multiples: u8,
    pub right_head_light_multiples: u8,
    pub left_tail_light_multiples: u8,
    pub right_tail_light_multiples: u8,
    pub use_real_lights: bool,
    pub sirens: Vec<SirenLight>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<String>,
}

impl Default for SirenSetting {
    fn default() -> Self {
        SirenSetting {
            id: 0,
            name: String::new(),
            time_multiplier: 1.0,
            light_falloff_max: 10.0,
            light_falloff_exponent: 10.0,
            light_inner_cone_angle: 2.29061,
            light_outer_cone_angle: 70.0,
            light_offset: 0.0,
            texture_name: "VehicleLight_sirenlight".into(),
            sequencer_bpm: 220,
            left_head_light: 0,
            right_head_light: 0,
            left_tail_light: 0,
            right_tail_light: 0,
            left_head_light_multiples: 1,
            right_head_light_multiples: 1,
            left_tail_light_multiples: 1,
            right_tail_light_multiples: 1,
            use_real_lights: true,
            sirens: vec![SirenLight::default(); VANILLA_SIREN_LIMIT],
            extra: vec![],
        }
    }
}

/// `vehicleLight` (indicator, tailLight, headLight, reversingLight).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VehicleLight {
    pub intensity: f32,
    pub falloff_max: f32,
    pub falloff_exponent: f32,
    pub inner_cone_angle: f32,
    pub outer_cone_angle: f32,
    /// Rockstar's spelling (`emmissiveBoost`).
    pub emmissive_boost: bool,
    pub color: u32,
    pub texture_name: String,
    pub mirror_texture: bool,
}

/// `vehicleCorona` (`*Corona` blocks).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VehicleCorona {
    pub size: f32,
    pub size_far: f32,
    pub intensity: f32,
    pub intensity_far: f32,
    pub color: u32,
    pub num_coronas: u8,
    pub dist_between_coronas: u8,
    pub dist_between_coronas_far: u8,
    pub x_rotation: f32,
    pub y_rotation: f32,
    pub z_rotation: f32,
    pub z_bias: f32,
    pub pull_corona_in: bool,
}

/// One `<Lights><Item>` (`vehicleLightSettings`). There is no `neon` block in the Legacy schema
/// (CodeWalker's `vehicleLightSettings` and all 77 vanilla items); unknown blocks survive in `extra`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LightSetting {
    pub id: u32,
    pub indicator: VehicleLight,
    pub rear_indicator_corona: VehicleCorona,
    pub front_indicator_corona: VehicleCorona,
    pub tail_light: VehicleLight,
    pub tail_light_corona: VehicleCorona,
    pub tail_light_middle_corona: VehicleCorona,
    pub head_light: VehicleLight,
    pub head_light_corona: VehicleCorona,
    pub reversing_light: VehicleLight,
    pub reversing_light_corona: VehicleCorona,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<String>,
}

/// The `VehicleLight` blocks of a light setting, in file order: (xml name, label).
pub const LIGHT_BLOCKS: [(&str, &str); 4] =
    [("indicator", "Indicators"), ("tailLight", "Tail lights"), ("headLight", "Headlights"), ("reversingLight", "Reversing lights")];
/// The `VehicleCorona` blocks: (xml name, label).
pub const CORONA_BLOCKS: [(&str, &str); 6] = [
    ("rearIndicatorCorona", "Rear indicator corona"),
    ("frontIndicatorCorona", "Front indicator corona"),
    ("tailLightCorona", "Tail light corona"),
    ("tailLightMiddleCorona", "Tail light middle corona"),
    ("headLightCorona", "Headlight corona"),
    ("reversingLightCorona", "Reversing light corona"),
];

impl LightSetting {
    pub fn light(&self, block: &str) -> Option<&VehicleLight> {
        Some(match block {
            "indicator" => &self.indicator,
            "tailLight" => &self.tail_light,
            "headLight" => &self.head_light,
            "reversingLight" => &self.reversing_light,
            _ => return None,
        })
    }
    pub fn light_mut(&mut self, block: &str) -> Option<&mut VehicleLight> {
        Some(match block {
            "indicator" => &mut self.indicator,
            "tailLight" => &mut self.tail_light,
            "headLight" => &mut self.head_light,
            "reversingLight" => &mut self.reversing_light,
            _ => return None,
        })
    }
    pub fn corona(&self, block: &str) -> Option<&VehicleCorona> {
        Some(match block {
            "rearIndicatorCorona" => &self.rear_indicator_corona,
            "frontIndicatorCorona" => &self.front_indicator_corona,
            "tailLightCorona" => &self.tail_light_corona,
            "tailLightMiddleCorona" => &self.tail_light_middle_corona,
            "headLightCorona" => &self.head_light_corona,
            "reversingLightCorona" => &self.reversing_light_corona,
            _ => return None,
        })
    }
    pub fn corona_mut(&mut self, block: &str) -> Option<&mut VehicleCorona> {
        Some(match block {
            "rearIndicatorCorona" => &mut self.rear_indicator_corona,
            "frontIndicatorCorona" => &mut self.front_indicator_corona,
            "tailLightCorona" => &mut self.tail_light_corona,
            "tailLightMiddleCorona" => &mut self.tail_light_middle_corona,
            "headLightCorona" => &mut self.head_light_corona,
            "reversingLightCorona" => &mut self.reversing_light_corona,
            _ => return None,
        })
    }
}

// ---------------------------------------------------------- element reading --

struct Rd<'a> {
    e: &'a Element,
    what: &'static str,
}

impl<'a> Rd<'a> {
    fn el(&self, name: &str) -> Result<&'a Element> {
        match self.e.child(name) {
            Some(c) => Ok(c),
            None => meta_err(format!("{}: missing <{name}>", self.what)),
        }
    }
    fn val(&self, name: &str) -> Result<&'a str> {
        let c = self.el(name)?;
        match c.value() {
            Some(v) => Ok(v),
            None => meta_err(format!("{}: <{name}> has no value attribute", self.what)),
        }
    }
    fn f(&self, name: &str) -> Result<f32> {
        let v = self.val(name)?;
        parse_f32(v).map_or_else(|| meta_err(format!("{}: <{name}> = {v:?} is not a number", self.what)), Ok)
    }
    fn u(&self, name: &str) -> Result<u32> {
        let v = self.val(name)?;
        parse_u32(v).map_or_else(|| meta_err(format!("{}: <{name}> = {v:?} is not a 32-bit value", self.what)), Ok)
    }
    fn b8(&self, name: &str) -> Result<u8> {
        let v = self.u(name)?;
        u8::try_from(v).map_or_else(|_| meta_err(format!("{}: <{name}> = {v} out of 0..255", self.what)), Ok)
    }
    /// A byte that hand-written files also hold as another number or as text (guide 20 itself tells people to write
    /// `scaleFactor` 0.01). The nearest value a byte can hold is used, 0 for text, and `notes` says so. That the game
    /// ends up with the same value is an ASSUMPTION.
    fn b8_near(&self, name: &str, notes: &mut Vec<String>) -> Result<u8> {
        let text = self.el(name)?.value().unwrap_or_default().trim();
        // `parse_u32` for hex; it would wrap a negative number
        let n = parse_u32(text).filter(|_| !text.starts_with('-')).map(f64::from).or_else(|| text.parse::<f64>().ok());
        // `as` keeps to 0..=255 and makes 0 of "nan"
        let v = n.unwrap_or(0.0).round() as u8;
        if n != Some(f64::from(v)) {
            let short: String = text.chars().take(20).collect();
            notes.push(format!("{name} is \"{short}\", but it has to be a whole number from 0 to 255. Upfit uses {v}"));
        }
        Ok(v)
    }
    fn b(&self, name: &str) -> Result<bool> {
        let v = self.val(name)?;
        parse_bool(v).map_or_else(|| meta_err(format!("{}: <{name}> = {v:?} is not a bool", self.what)), Ok)
    }
    fn t(&self, name: &str) -> Result<String> {
        Ok(self.el(name)?.text_trim())
    }
    fn sub(&self, name: &str, what: &'static str) -> Result<Rd<'a>> {
        Ok(Rd { e: self.el(name)?, what })
    }
    /// Verbatim XML of child elements not in `known`.
    fn extra(&self, known: &[&str]) -> Vec<String> {
        self.e.elements().filter(|c| !known.contains(&c.name.as_str())).map(Element::to_xml).collect()
    }
}

const SIREN_LIGHT_KEYS: [&str; 13] =
    ["rotation", "flashiness", "corona", "color", "intensity", "lightGroup", "rotate", "scale", "scaleFactor", "flash", "light", "spotLight", "castShadows"];
const SIREN_KEYS: [&str; 20] = [
    "id",
    "name",
    "timeMultiplier",
    "lightFalloffMax",
    "lightFalloffExponent",
    "lightInnerConeAngle",
    "lightOuterConeAngle",
    "lightOffset",
    "textureName",
    "sequencerBpm",
    "leftHeadLight",
    "rightHeadLight",
    "leftTailLight",
    "rightTailLight",
    "leftHeadLightMultiples",
    "rightHeadLightMultiples",
    "leftTailLightMultiples",
    "rightTailLightMultiples",
    "useRealLights",
    "sirens",
];
const VLIGHT_KEYS: [&str; 9] = ["intensity", "falloffMax", "falloffExponent", "innerConeAngle", "outerConeAngle", "emmissiveBoost", "color", "textureName", "mirrorTexture"];
const CORONA_KEYS: [&str; 13] = [
    "size",
    "size_far",
    "intensity",
    "intensity_far",
    "color",
    "numCoronas",
    "distBetweenCoronas",
    "distBetweenCoronas_far",
    "xRotation",
    "yRotation",
    "zRotation",
    "zBias",
    "pullCoronaIn",
];
const LIGHT_KEYS: [&str; 12] = [
    "id",
    "indicator",
    "rearIndicatorCorona",
    "frontIndicatorCorona",
    "tailLight",
    "tailLightCorona",
    "tailLightMiddleCorona",
    "headLight",
    "headLightCorona",
    "reversingLight",
    "reversingLightCorona",
    "name",
];

impl SirenMotion {
    /// The block `name` of a siren light; one that is missing does nothing (its pattern is empty).
    fn read(light: &Rd, name: &str, what: &'static str, notes: &mut Vec<String>) -> Result<Self> {
        if light.e.child(name).is_none() {
            notes.push(format!("the {name} block is missing. Upfit uses one with an empty pattern"));
            return Ok(SirenMotion::default());
        }
        let r = light.sub(name, what)?;
        let mut own = vec![];
        let multiples = r.b8_near("multiples", &mut own)?;
        notes.extend(own.into_iter().map(|n| format!("{name} {n}")));
        Ok(SirenMotion {
            delta: r.f("delta")?,
            start: r.f("start")?,
            speed: r.f("speed")?,
            sequencer: r.u("sequencer")?,
            multiples,
            direction: r.b("direction")?,
            sync_to_bpm: r.b("syncToBpm")?,
        })
    }
    fn write(&self, name: &str) -> Element {
        block(
            name,
            vec![
                v("delta", fmt_f32(self.delta)),
                v("start", fmt_f32(self.start)),
                v("speed", fmt_f32(self.speed)),
                v("sequencer", self.sequencer.to_string()),
                v("multiples", self.multiples.to_string()),
                v("direction", self.direction.to_string()),
                v("syncToBpm", self.sync_to_bpm.to_string()),
            ],
        )
    }
}

impl SirenLight {
    fn read(e: &Element, notes: &mut Vec<String>) -> Result<Self> {
        let r = Rd { e, what: "siren light" };
        let corona = if r.e.child("corona").is_some() {
            let c = r.sub("corona", "siren corona")?;
            SirenCorona { intensity: c.f("intensity")?, size: c.f("size")?, pull: c.f("pull")?, face_camera: c.b("faceCamera")? }
        } else {
            // not the editor's default: that one would add a bright glow the file does not ask for
            notes.push("the corona block is missing. Upfit uses one without a glow".into());
            SirenCorona { intensity: 0.0, size: 0.0, pull: 0.0, face_camera: false }
        };
        Ok(SirenLight {
            rotation: SirenMotion::read(&r, "rotation", "siren rotation", notes)?,
            flashiness: SirenMotion::read(&r, "flashiness", "siren flashiness", notes)?,
            corona,
            color: r.u("color")?,
            intensity: r.f("intensity")?,
            light_group: r.b8_near("lightGroup", notes)?,
            rotate: r.b("rotate")?,
            scale: r.b("scale")?,
            scale_factor: r.b8_near("scaleFactor", notes)?,
            flash: r.b("flash")?,
            light: r.b("light")?,
            spot_light: r.b("spotLight")?,
            cast_shadows: r.b("castShadows")?,
            extra: r.extra(&SIREN_LIGHT_KEYS),
        })
    }

    pub fn to_element(&self) -> Element {
        let mut kids = vec![
            self.rotation.write("rotation"),
            self.flashiness.write("flashiness"),
            block(
                "corona",
                vec![
                    v("intensity", fmt_f32(self.corona.intensity)),
                    v("size", fmt_f32(self.corona.size)),
                    v("pull", fmt_f32(self.corona.pull)),
                    v("faceCamera", self.corona.face_camera.to_string()),
                ],
            ),
            v("color", fmt_color(self.color)),
            v("intensity", fmt_f32(self.intensity)),
            v("lightGroup", self.light_group.to_string()),
            v("rotate", self.rotate.to_string()),
            v("scale", self.scale.to_string()),
            v("scaleFactor", self.scale_factor.to_string()),
            v("flash", self.flash.to_string()),
            v("light", self.light.to_string()),
            v("spotLight", self.spot_light.to_string()),
            v("castShadows", self.cast_shadows.to_string()),
        ];
        kids.extend(extra_elements(&self.extra));
        block("Item", kids)
    }
}

/// `1, 2 and 5`
fn and_list(v: &[usize]) -> String {
    let s: Vec<String> = v.iter().map(usize::to_string).collect();
    match s.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => s.concat(),
    }
}

impl SirenSetting {
    /// [`SirenSetting::read`] without its notes.
    pub fn from_element(e: &Element) -> Result<Self> {
        Self::read(e).map(|r| r.0)
    }

    /// The setting, and what had to be adjusted to read it: a number that does not fit its field, a light without its
    /// `rotation`, `flashiness` or `corona` block. No note = the values are exactly those of the file.
    pub fn read(e: &Element) -> Result<(Self, Vec<String>)> {
        let mut notes = vec![];
        // the same fault in many lights is one note
        let mut by_text: Vec<(String, Vec<usize>)> = vec![];
        let r = Rd { e, what: "siren setting" };
        let seq = |n: &str| -> Result<u32> { r.sub(n, "head/tail light sequencer")?.u("sequencer") };
        let mut sirens = vec![];
        for (i, item) in r.el("sirens")?.children_named("Item").enumerate() {
            let mut own = vec![];
            sirens.push(SirenLight::read(item, &mut own)?);
            for n in own {
                match by_text.iter_mut().find(|x| x.0 == n) {
                    Some(x) => x.1.push(i + 1),
                    None => by_text.push((n, vec![i + 1])),
                }
            }
        }
        let s = SirenSetting {
            id: r.u("id")?,
            name: r.t("name")?,
            time_multiplier: r.f("timeMultiplier")?,
            light_falloff_max: r.f("lightFalloffMax")?,
            light_falloff_exponent: r.f("lightFalloffExponent")?,
            light_inner_cone_angle: r.f("lightInnerConeAngle")?,
            light_outer_cone_angle: r.f("lightOuterConeAngle")?,
            light_offset: r.f("lightOffset")?,
            texture_name: r.t("textureName")?,
            sequencer_bpm: r.u("sequencerBpm")?,
            left_head_light: seq("leftHeadLight")?,
            right_head_light: seq("rightHeadLight")?,
            left_tail_light: seq("leftTailLight")?,
            right_tail_light: seq("rightTailLight")?,
            left_head_light_multiples: r.b8_near("leftHeadLightMultiples", &mut notes)?,
            right_head_light_multiples: r.b8_near("rightHeadLightMultiples", &mut notes)?,
            left_tail_light_multiples: r.b8_near("leftTailLightMultiples", &mut notes)?,
            right_tail_light_multiples: r.b8_near("rightTailLightMultiples", &mut notes)?,
            use_real_lights: r.b("useRealLights")?,
            sirens,
            extra: r.extra(&SIREN_KEYS),
        };
        notes.extend(by_text.into_iter().map(|(n, at)| format!("siren{} {}: {n}", if at.len() > 1 { "s" } else { "" }, and_list(&at))));
        Ok((s, notes))
    }

    /// A fresh `<Item>` in Rockstar's layout (one element per line, `indent` per level).
    pub fn to_element(&self) -> Element {
        let s = |n: &str, seq: u32| block(n, vec![v("sequencer", seq.to_string())]);
        let mut kids = vec![
            v("id", self.id.to_string()),
            Element::with_text("name", &self.name),
            v("timeMultiplier", fmt_f32(self.time_multiplier)),
            v("lightFalloffMax", fmt_f32(self.light_falloff_max)),
            v("lightFalloffExponent", fmt_f32(self.light_falloff_exponent)),
            v("lightInnerConeAngle", fmt_f32(self.light_inner_cone_angle)),
            v("lightOuterConeAngle", fmt_f32(self.light_outer_cone_angle)),
            v("lightOffset", fmt_f32(self.light_offset)),
            Element::with_text("textureName", &self.texture_name),
            v("sequencerBpm", self.sequencer_bpm.to_string()),
            s("leftHeadLight", self.left_head_light),
            s("rightHeadLight", self.right_head_light),
            s("leftTailLight", self.left_tail_light),
            s("rightTailLight", self.right_tail_light),
            v("leftHeadLightMultiples", self.left_head_light_multiples.to_string()),
            v("rightHeadLightMultiples", self.right_head_light_multiples.to_string()),
            v("leftTailLightMultiples", self.left_tail_light_multiples.to_string()),
            v("rightTailLightMultiples", self.right_tail_light_multiples.to_string()),
            v("useRealLights", self.use_real_lights.to_string()),
            block("sirens", self.sirens.iter().map(SirenLight::to_element).collect()),
        ];
        kids.extend(extra_elements(&self.extra));
        block("Item", kids)
    }

    /// Resize the light list to `n` rows (new rows = default light with an empty pattern).
    pub fn resize(&mut self, n: usize) {
        let blank = SirenLight { flashiness: SirenMotion { sequencer: 0, ..SirenMotion::default() }, ..SirenLight::default() };
        self.sirens.resize(n, blank);
    }
}

impl VehicleLight {
    fn read(r: Rd) -> Result<Self> {
        Ok(VehicleLight {
            intensity: r.f("intensity")?,
            falloff_max: r.f("falloffMax")?,
            falloff_exponent: r.f("falloffExponent")?,
            inner_cone_angle: r.f("innerConeAngle")?,
            outer_cone_angle: r.f("outerConeAngle")?,
            emmissive_boost: r.b("emmissiveBoost")?,
            color: r.u("color")?,
            texture_name: r.t("textureName")?,
            mirror_texture: r.b("mirrorTexture")?,
        })
    }
    fn write(&self, name: &str) -> Element {
        block(
            name,
            vec![
                v("intensity", fmt_f32(self.intensity)),
                v("falloffMax", fmt_f32(self.falloff_max)),
                v("falloffExponent", fmt_f32(self.falloff_exponent)),
                v("innerConeAngle", fmt_f32(self.inner_cone_angle)),
                v("outerConeAngle", fmt_f32(self.outer_cone_angle)),
                v("emmissiveBoost", self.emmissive_boost.to_string()),
                v("color", fmt_color(self.color)),
                Element::with_text("textureName", &self.texture_name),
                v("mirrorTexture", self.mirror_texture.to_string()),
            ],
        )
    }
}

impl VehicleCorona {
    fn read(r: Rd) -> Result<Self> {
        Ok(VehicleCorona {
            size: r.f("size")?,
            size_far: r.f("size_far")?,
            intensity: r.f("intensity")?,
            intensity_far: r.f("intensity_far")?,
            color: r.u("color")?,
            num_coronas: r.b8("numCoronas")?,
            dist_between_coronas: r.b8("distBetweenCoronas")?,
            dist_between_coronas_far: r.b8("distBetweenCoronas_far")?,
            x_rotation: r.f("xRotation")?,
            y_rotation: r.f("yRotation")?,
            z_rotation: r.f("zRotation")?,
            z_bias: r.f("zBias")?,
            pull_corona_in: r.b("pullCoronaIn")?,
        })
    }
    fn write(&self, name: &str) -> Element {
        block(
            name,
            vec![
                v("size", fmt_f32(self.size)),
                v("size_far", fmt_f32(self.size_far)),
                v("intensity", fmt_f32(self.intensity)),
                v("intensity_far", fmt_f32(self.intensity_far)),
                v("color", fmt_color(self.color)),
                v("numCoronas", self.num_coronas.to_string()),
                v("distBetweenCoronas", self.dist_between_coronas.to_string()),
                v("distBetweenCoronas_far", self.dist_between_coronas_far.to_string()),
                v("xRotation", fmt_f32(self.x_rotation)),
                v("yRotation", fmt_f32(self.y_rotation)),
                v("zRotation", fmt_f32(self.z_rotation)),
                v("zBias", fmt_f32(self.z_bias)),
                v("pullCoronaIn", self.pull_corona_in.to_string()),
            ],
        )
    }
}

impl LightSetting {
    pub fn from_element(e: &Element) -> Result<Self> {
        let r = Rd { e, what: "light setting" };
        let l = |n: &str| -> Result<VehicleLight> { VehicleLight::read(r.sub(n, "vehicle light")?) };
        let c = |n: &str| -> Result<VehicleCorona> { VehicleCorona::read(r.sub(n, "vehicle corona")?) };
        let _ = (VLIGHT_KEYS, CORONA_KEYS);
        Ok(LightSetting {
            id: r.u("id")?,
            indicator: l("indicator")?,
            rear_indicator_corona: c("rearIndicatorCorona")?,
            front_indicator_corona: c("frontIndicatorCorona")?,
            tail_light: l("tailLight")?,
            tail_light_corona: c("tailLightCorona")?,
            tail_light_middle_corona: c("tailLightMiddleCorona")?,
            head_light: l("headLight")?,
            head_light_corona: c("headLightCorona")?,
            reversing_light: l("reversingLight")?,
            reversing_light_corona: c("reversingLightCorona")?,
            name: r.t("name")?,
            extra: r.extra(&LIGHT_KEYS),
        })
    }

    pub fn to_element(&self) -> Element {
        let mut kids = vec![
            v("id", self.id.to_string()),
            self.indicator.write("indicator"),
            self.rear_indicator_corona.write("rearIndicatorCorona"),
            self.front_indicator_corona.write("frontIndicatorCorona"),
            self.tail_light.write("tailLight"),
            self.tail_light_corona.write("tailLightCorona"),
            self.tail_light_middle_corona.write("tailLightMiddleCorona"),
            self.head_light.write("headLight"),
            self.head_light_corona.write("headLightCorona"),
            self.reversing_light.write("reversingLight"),
            self.reversing_light_corona.write("reversingLightCorona"),
            Element::with_text("name", &self.name),
        ];
        kids.extend(extra_elements(&self.extra));
        block("Item", kids)
    }
}

// ---------------------------------------------------------- element writing --

fn v(name: &str, val: String) -> Element {
    Element::with_value(name, val)
}

/// Unformatted container; [`indent`] lays it out.
fn block(name: &str, kids: Vec<Element>) -> Element {
    let mut e = Element::new(name);
    e.children = kids.into_iter().map(Node::Element).collect();
    if e.children.is_empty() {
        e = Element::empty(name);
    }
    e
}

fn extra_elements(extra: &[String]) -> Vec<Element> {
    extra.iter().filter_map(|x| Document::parse(x).ok().map(|d| d.root().clone())).collect()
}

/// Lay out an unformatted element tree: one child element per line, `step` per level
/// (existing whitespace children are replaced). `level` = indentation of `e` itself.
pub fn indent(e: &mut Element, level: &str, step: &str, nl: &str) {
    if e.elements().next().is_none() {
        return;
    }
    let child_level = format!("{level}{step}");
    let mut kids: Vec<Element> = e.elements().cloned().collect();
    for k in &mut kids {
        indent(k, &child_level, step, nl);
    }
    e.set_element_children(kids, level, &child_level, nl);
}

// ------------------------------------------------------------------- file --

/// A parsed `carcols.meta` / carcols ymt XML.
#[derive(Debug, Clone)]
pub struct CarcolsFile {
    pub doc: Document,
}

impl CarcolsFile {
    pub fn parse(src: &str) -> Result<CarcolsFile> {
        let doc = Document::parse(src)?;
        if doc.root().name != "CVehicleModelInfoVarGlobal" {
            return meta_err(format!("carcols: root is <{}>, expected <CVehicleModelInfoVarGlobal>", doc.root().name));
        }
        Ok(CarcolsFile { doc })
    }

    /// A new file in Rockstar's DLC layout: declaration, `<Kits />`, `<Lights />`, `<Sirens />`.
    pub fn new_empty() -> CarcolsFile {
        let src = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CVehicleModelInfoVarGlobal>\n  <Kits />\n  <Lights />\n  <Sirens />\n</CVehicleModelInfoVarGlobal>\n";
        CarcolsFile::parse(src).expect("static carcols skeleton")
    }

    fn items(&self, list: &str) -> Vec<&Element> {
        self.doc.root().child(list).map(|l| l.children_named("Item").collect()).unwrap_or_default()
    }

    pub fn sirens(&self) -> Result<Vec<SirenSetting>> {
        self.items("Sirens").into_iter().map(SirenSetting::from_element).collect()
    }

    /// What [`CarcolsFile::sirens`] had to adjust, one line each (see [`SirenSetting::read`]). Empty for a sound file.
    pub fn siren_notes(&self) -> Vec<String> {
        let read = self.items("Sirens").into_iter().filter_map(|e| SirenSetting::read(e).ok());
        read.flat_map(|(s, notes)| notes.into_iter().map(move |n| format!("siren setting {}, {n}", s.id))).collect()
    }

    pub fn lights(&self) -> Result<Vec<LightSetting>> {
        self.items("Lights").into_iter().map(LightSetting::from_element).collect()
    }

    pub fn siren(&self, id: u32) -> Option<SirenSetting> {
        self.items("Sirens").into_iter().find(|e| item_id(e) == Some(id)).and_then(|e| SirenSetting::from_element(e).ok())
    }

    pub fn light(&self, id: u32) -> Option<LightSetting> {
        self.items("Lights").into_iter().find(|e| item_id(e) == Some(id)).and_then(|e| LightSetting::from_element(e).ok())
    }

    /// Indentation of the root's children and one level step, taken from the file.
    fn layout(&self) -> (String, String) {
        let root = self.doc.root();
        let l1 = root.child_indent().unwrap_or_else(|| "  ".into());
        // step = indentation of a list item minus the list's own indent
        let step = ["Sirens", "Lights", "Kits"]
            .iter()
            .filter_map(|n| root.child(n))
            .find_map(|l| l.child_indent())
            .and_then(|ci| ci.strip_prefix(l1.as_str()).map(str::to_string))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| if l1.starts_with('\t') { "\t".into() } else { "  ".into() });
        (l1, step)
    }

    fn list_mut(&mut self, list: &str) -> &mut Element {
        let nl = self.doc.newline();
        if self.doc.root().child(list).is_none() {
            self.doc.root_mut().insert_element_after(None, Element::empty(list), nl);
        }
        self.doc.root_mut().child_mut(list).expect("just inserted")
    }

    fn upsert(&mut self, list: &str, id: u32, mut el: Element, same: impl Fn(&Element) -> bool) -> bool {
        let nl = self.doc.newline();
        let (l1, step) = self.layout();
        let item_level = format!("{l1}{step}");
        indent(&mut el, &item_level, &step, nl);
        let l = self.list_mut(list);
        let pos = l.children.iter().position(|n| matches!(n, Node::Element(e) if e.name == "Item" && item_id(e) == Some(id)));
        match pos {
            Some(p) => {
                let Node::Element(cur) = &l.children[p] else { unreachable!() };
                if same(cur) {
                    return false;
                }
                l.children[p] = Node::Element(el);
            }
            None => {
                if l.elements().next().is_none() {
                    // empty list (`<Sirens />` or whitespace only): lay out from scratch
                    l.set_element_children(vec![el], &l1, &item_level, nl);
                } else {
                    l.insert_element_after(None, el, nl);
                }
            }
        }
        true
    }

    /// Replace the siren setting with the same id (only if its value differs: an unchanged item
    /// keeps its source bytes) or append it. An item that could only be read with an adjustment is replaced too, so
    /// that the file holds the values the editor shows. Returns true when the document changed.
    pub fn upsert_siren(&mut self, s: &SirenSetting) -> bool {
        self.upsert("Sirens", s.id, s.to_element(), |cur| SirenSetting::read(cur).is_ok_and(|(old, notes)| notes.is_empty() && old == *s))
    }

    /// As [`CarcolsFile::upsert_siren`] for a light setting.
    pub fn upsert_light(&mut self, l: &LightSetting) -> bool {
        self.upsert("Lights", l.id, l.to_element(), |cur| LightSetting::from_element(cur).ok().as_ref() == Some(l))
    }

    /// Remove an item by id from `Sirens` or `Lights`.
    pub fn remove(&mut self, list: &str, id: u32) -> bool {
        let Some(l) = self.doc.root_mut().child_mut(list) else { return false };
        let Some(p) = l.children.iter().position(|n| matches!(n, Node::Element(e) if e.name == "Item" && item_id(e) == Some(id))) else { return false };
        l.children.remove(p);
        if p > 0 && matches!(&l.children[p - 1], Node::Text(t) if t.trim().is_empty()) {
            l.children.remove(p - 1);
        }
        true
    }
}

impl std::fmt::Display for CarcolsFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.doc.fmt(f)
    }
}

fn item_id(e: &Element) -> Option<u32> {
    e.child("id").and_then(|i| i.value()).and_then(parse_u32)
}

// ------------------------------------------------------------------ presets --

/// Vanilla siren settings (all 14 of base + update carcols.ymt) and the light settings vanilla
/// emergency vehicles use, in `.meta` form (`data/vanilla_carcols.meta`, generated by the test
/// `vanilla_presets_file_in_sync` from the extracted game files).
pub const VANILLA_PRESETS_META: &str = include_str!("../data/vanilla_carcols.meta");

/// Siren settings 14 to 20, which came with updates of GTA Online (generated by the test
/// `dlc_presets_file_in_sync` from the carcols.meta files of those updates).
pub const VANILLA_DLC_PRESETS_META: &str = include_str!("../data/vanilla_carcols_dlc.meta");

/// Parsed [`VANILLA_PRESETS_META`] and [`VANILLA_DLC_PRESETS_META`]: siren settings 0 to 20.
pub fn vanilla_presets() -> (Vec<SirenSetting>, Vec<LightSetting>) {
    let f = CarcolsFile::parse(VANILLA_PRESETS_META).expect("embedded vanilla carcols parses");
    let dlc = CarcolsFile::parse(VANILLA_DLC_PRESETS_META).expect("embedded DLC carcols parses");
    let mut sirens = f.sirens().expect("vanilla sirens");
    sirens.extend(dlc.sirens().expect("DLC sirens"));
    (sirens, f.lights().expect("vanilla lights"))
}

/// Which vanilla models use a vanilla siren setting (carvariations.ymt, base + update + DLC). With their names:
/// `stock_cars`.
pub const VANILLA_SIREN_USERS: [(u32, &str); 21] = [
    (0, "-"),
    (1, "fbi, fbi2, police2, police4, pranger, riot, sheriff2"),
    (2, "police3"),
    (3, "-"),
    (4, "ambulance"),
    (5, "policeold1, policet"),
    (6, "policeb"),
    (7, "firetruk"),
    (8, "policeold2"),
    (9, "airtug, boxville, towtruck, towtruck2"),
    (10, "lguard"),
    (11, "-"),
    (12, "-"),
    (13, "police, sheriff"),
    (14, "riot2"),
    (15, "pbus2"),
    (16, "polbuffalo, polbuffalo6, polcaracara, polcoquette4, polgauntlet, police5, polignus, polterminus"),
    (17, "polfaction2, polgreenwood, polimpaler6"),
    (18, "poldominator10"),
    (19, "poldorado, polimpaler5"),
    (20, "policeb2"),
];

/// `sequencerBpm` of the game's siren settings 0 to 20, measured on the installed game
/// (`tools/measure_siren_bpm.py docs/dev/reports/raw/verify106/vanilla`; base 0-13, DLC 14-20).
pub const VANILLA_SIREN_BPM: [u32; 21] = [200, 220, 200, 160, 180, 150, 200, 220, 150, 150, 150, 150, 200, 220, 220, 300, 300, 90, 210, 210, 240];

// ---------------------------------------------------------------- packaging --

/// Ids a package uses for one model (see the module doc's id contract).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageIds {
    pub siren: u32,
    pub light: u32,
}

fn fnv1a(s: &str) -> u32 {
    s.to_ascii_lowercase().bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

/// Deterministic ids for `model`: siren 128..=254 (the game uses 0..=20; > 255 wraps without SSLA),
/// or 1000..=60999 when `ssla` (the adjuster's range, community advice 1000-40000 avoided only
/// for collisions); light one of [`FREE_LIGHT_IDS`]. In older versions the light id came from
/// 128..=247, where most ids belong to DLC cars: a project keeps an id it has stored
/// ([`effective_ids`]) and the check `light.id.vanilla` offers a free one.
pub fn package_ids(model: &str, ssla: bool) -> PackageIds {
    let h = fnv1a(model);
    let siren = auto_siren_id(h, ssla);
    let light = free_light_ids((h >> 8) as usize).next().expect("FREE_LIGHT_IDS is not empty");
    PackageIds { siren, light }
}

/// `hash` folded into [`SirenLimit::auto_ids`], so it can never be a reserved id.
fn auto_siren_id(hash: u32, ssla: bool) -> u32 {
    let ids = id_rules(ssla).auto_ids();
    ids.start() + hash % (ids.end() - ids.start() + 1)
}

/// The id rules depend only on whether an adjuster is there, not on the number of lights.
fn id_rules(ssla: bool) -> SirenLimit {
    if ssla { SirenLimit::LARGEST } else { SirenLimit::GAME }
}

/// Every id of [`FREE_LIGHT_IDS`], starting at the `start`-th (wraps).
fn free_light_ids(start: usize) -> impl Iterator<Item = u32> {
    let all: Vec<u32> = FREE_LIGHT_IDS.iter().flat_map(|&(a, b)| a..=b).collect();
    let n = all.len();
    (0..n).map(move |k| all[(start + k) % n])
}

/// A light setting id neither a game car nor anyone in `used` has; starts at the one
/// [`package_ids`]`(seed)` gives.
pub fn free_light_id(used: &std::collections::BTreeSet<u32>, seed: &str) -> Option<u32> {
    free_light_ids((fnv1a(seed) >> 8) as usize).find(|id| !used.contains(id))
}

/// A siren setting id no one in `used` has (one-click fix): 128..=254 without the
/// limit adjuster (a byte, above the game's 0..=20), 1000..=60999 with it; the search starts at
/// [`package_ids`]`(seed)` so a project keeps a stable choice. None when the range is full.
pub fn free_siren_id(used: &std::collections::BTreeSet<u32>, ssla: bool, seed: &str) -> Option<u32> {
    let (lo, hi) = id_rules(ssla).auto_ids().into_inner();
    let start = package_ids(seed, ssla).siren.clamp(lo, hi);
    let span = hi - lo + 1;
    (0..span).map(|k| lo + (start - lo + k) % span).find(|id| !used.contains(id) && !VANILLA_SIREN_IDS.contains(id))
}

/// Ids a package writes for a project: the siren / light setting's own `id`
/// (shown and editable in the Lighting tab, initialised from [`package_ids`] of the model) when
/// set (non-zero), else [`package_ids`]`(model, ssla)`.
pub fn effective_ids(siren: Option<&SirenSetting>, light: Option<&LightSetting>, model: &str, ssla: bool) -> PackageIds {
    let auto = package_ids(model, ssla);
    PackageIds {
        siren: siren.map(|s| s.id).filter(|&i| i != 0).unwrap_or(auto.siren),
        light: light.map(|l| l.id).filter(|&i| i != 0).unwrap_or(auto.light),
    }
}

/// Problems with ids a package is about to write (empty = fine).
pub fn check_ids(ids: PackageIds, ssla: bool) -> Vec<String> {
    let mut out = Vec::new();
    let smax = id_rules(ssla).max_id();
    if ids.siren > smax {
        out.push(format!("siren setting id {} > {smax}: {}", ids.siren, if ssla { "out of range" } else { "wraps to a byte without the SirenSetting Limit Adjuster" }));
    }
    // 0 belongs to the game as well: said below
    out.extend(reserved_siren_text(ids.siren, id_rules(ssla)));
    if VANILLA_SIREN_IDS.contains(&ids.siren) {
        let who = VANILLA_SIREN_USERS.iter().find(|u| u.0 == ids.siren).map(|u| u.1).filter(|u| *u != "-").map(|u| format!(" (used by {u})")).unwrap_or_default();
        out.push(format!("siren setting id {} belongs to the game{who}: this package would replace it", ids.siren));
    }
    if ids.light > 255 {
        out.push(format!("light setting id {} > 255 (carvariations stores a byte)", ids.light));
    }
    if is_game_light_id(ids.light) {
        out.push(format!("light setting id {} belongs to a car of the game: this package would replace that car's light setting (free ones: 218 to 247)", ids.light));
    }
    out
}

/// A complete `carcols.meta` for a package: empty `<Kits />` (or `kits_from`'s `Kits` block),
/// the light setting and the siren setting with their ids set to `ids`.
pub fn package_carcols(siren: Option<&SirenSetting>, light: Option<&LightSetting>, ids: PackageIds, kits_from: Option<&CarcolsFile>) -> String {
    let mut f = CarcolsFile::new_empty();
    if let Some(k) = kits_from.and_then(|c| c.doc.root().child("Kits")) {
        let nl = f.doc.newline();
        let root = f.doc.root_mut();
        root.remove_element("Kits");
        let _ = nl;
        let p = root.node_index("Lights").unwrap_or(0);
        root.children.insert(p, Node::Element(k.clone()));
        root.children.insert(p + 1, Node::Text("\n  ".into()));
    }
    if let Some(l) = light {
        f.upsert_light(&LightSetting { id: ids.light, ..l.clone() });
    }
    if let Some(s) = siren {
        f.upsert_siren(&SirenSetting { id: ids.siren, ..s.clone() });
    }
    f.to_string()
}

/// Set `<lightSettings value>` / `<sirenSettings value>` of `model`'s variation item in a
/// `carvariations.meta` text (other bytes untouched). Returns None when the model is absent.
pub fn set_carvariations_ids(carvariations: &str, model: &str, ids: PackageIds) -> Result<Option<String>> {
    let mut d = Document::parse(carvariations)?;
    let Some(list) = d.root_mut().child_mut("variationData") else { return Ok(None) };
    let Some(item) = list.elements_mut().find(|e| e.child("modelName").map(|m| m.text_trim().eq_ignore_ascii_case(model)).unwrap_or(false)) else {
        return Ok(None);
    };
    let nl = "\n";
    for (k, val) in [("lightSettings", ids.light), ("sirenSettings", ids.siren)] {
        match item.child_mut(k) {
            Some(e) => e.set_attr("value", &val.to_string()),
            None => {
                item.insert_element_after(None, Element::with_value(k, val.to_string()), nl);
            }
        }
    }
    Ok(Some(d.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequencer_encode_decode() {
        assert_eq!(seq_from_bits("11110000111100001111000011110000"), Some(4042322160));
        assert_eq!(seq_from_bits("10101010101010101010101010101010"), Some(2863311530));
        assert_eq!(seq_to_bits(1431655765), "01010101010101010101010101010101");
        assert_eq!(seq_from_bits("1"), Some(0x8000_0000));
        assert_eq!(seq_from_bits("2"), None);
        assert_eq!(parse_u32("-1"), Some(u32::MAX));
        assert_eq!(parse_u32("-1431655766"), Some(2863311530));
        assert_eq!(parse_u32("4294967295"), Some(u32::MAX));
        assert_eq!(parse_u32("0xFFFF0000"), Some(0xFFFF0000));
        assert!(seq_bit(0x8000_0000, 0) && !seq_bit(0x8000_0000, 1) && seq_bit(1, 31));
        let s = seq_set(0, 3, true);
        assert_eq!(seq_to_bits(s), "00010000000000000000000000000000");
        assert_eq!(seq_shift(0x8000_0000, 1), 0x4000_0000);
        assert_eq!(seq_shift(1, 1), 0x8000_0000);
        assert_eq!(seq_shift(seq_shift(0x1234_5678, 5), -5), 0x1234_5678);
        assert_eq!(seq_reverse(0x8000_0000), 1);
        // timing: 240 bpm x 1 = 4 beats/s -> step 2 at t = 0.5 s; 32 steps = 8 s
        assert_eq!(step_at(0.5, 240, 1.0).0, 2);
        assert_eq!(step_at(8.25, 240, 1.0).0, 1);
        assert_eq!(step_at(0.5, 240, 0.5).0, 1);
        let alt = 2863311530; // 1010...
        assert!(seq_lit(alt, 1, 0.1, 240, 1.0));
        assert!(!seq_lit(alt, 1, 0.3, 240, 1.0));
        // multiples 2: first quarter of the beat on, second quarter off
        assert!(seq_lit(alt, 2, 0.05, 240, 1.0));
        assert!(!seq_lit(alt, 2, 0.08, 240, 1.0));
    }

    fn rotator(sync: bool, speed: f32, sequencer: u32) -> SirenLight {
        let rotation = SirenMotion { sync_to_bpm: sync, speed, sequencer, ..Default::default() };
        SirenLight { flash: false, rotate: true, scale: false, rotation, ..Default::default() }
    }

    /// Turns per beat, the way round, start angle, time multiplier; `speed` only without the sync.
    #[test]
    fn rotators_turn_with_the_beat_or_by_speed() {
        use std::f32::consts::{FRAC_PI_2, PI, TAU};
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-3, "{a} is not {b}");
        // 60 BPM: one beat, one turn a second, whatever `speed` says
        let mut r = rotator(true, 3.0, u32::MAX);
        near(r.heading_at(0.25, 60, 1.0), FRAC_PI_2);
        near(r.heading_at(0.25, 60, 2.0), PI);
        near(r.heading_at(0.25, 120, 1.0), PI);
        r.rotation.multiples = 2;
        near(r.heading_at(0.25, 60, 1.0), PI);
        r.rotation.multiples = 1;
        r.rotation.direction = true;
        near(r.heading_at(0.25, 60, 1.0), -FRAC_PI_2);
        (r.rotation.delta, r.rotation.start) = (0.5, 0.25);
        near(r.rest_heading(), 0.75);
        near(r.heading_at(0.0, 60, 1.0), 0.75);
        // guide 18 / 20: BPM / 100 x 16 = a turn per beat, x 8 = a turn in two beats; not the time multiplier
        for (k, beats) in [(16.0, 1.0), (8.0, 2.0), (4.0, 4.0), (2.0, 8.0)] {
            let r = rotator(false, 220.0 / 100.0 * k, u32::MAX);
            let beat = 60.0 / 220.0;
            for tm in [0.5, 1.0, 2.0] {
                near(r.turns_per_second(220, tm) * beats * beat, 1.0);
                near(r.heading_at(beats * beat / 4.0, 220, tm), FRAC_PI_2);
            }
        }
        // a flasher keeps its direction, and its `start` does not turn it
        let mut f = SirenLight::default();
        (f.flashiness.delta, f.flashiness.start) = (FRAC_PI_2, 4.712389);
        for t in [0.0, 0.3, 5.0] {
            assert_eq!(f.heading_at(t, 220, 1.0), FRAC_PI_2);
        }
        // still a clean angle after an hour
        let r = rotator(true, 0.0, u32::MAX);
        assert!((0.0..TAU).contains(&r.heading_at(3600.1, 220, 1.0)));
    }

    /// Guide 20: with these patterns and speeds one turn ends where the next begins, so the light never goes out.
    #[test]
    fn slow_rotators_stay_lit_for_the_whole_turn() {
        for (seq, k) in [(2863311530u32, 8.0f32), (2290649224, 4.0), (2155905152, 2.0), (2147516416, 1.0)] {
            let r = rotator(false, 220.0 / 100.0 * k, seq);
            assert!((0..2000).all(|i| r.lit_at(i as f32 * 0.01, 220, 1.0)), "{seq}");
        }
        // twice the speed: lit for half of the time; synced: by the step
        let share = |r: SirenLight| (0..3200).filter(|&i| r.lit_at(i as f32 * 0.01, 60, 1.0)).count() as f32 / 3200.0;
        assert!((share(rotator(false, 9.6, 2863311530)) - 0.5).abs() < 0.01);
        assert!((share(rotator(true, 9.6, 2290649224)) - 0.25).abs() < 0.01);
        assert_eq!(share(rotator(false, 4.8, 0)), 0.0);
    }

    #[test]
    fn a_lens_grows_only_while_it_is_on() {
        let mut r = SirenLight { scale: true, scale_factor: 5, ..Default::default() };
        assert_eq!((r.lens_scale(false), r.lens_scale(true)), (1.0, 5.0));
        r.scale = false;
        assert_eq!((r.lens_scale(false), r.lens_scale(true)), (1.0, 1.0));
    }

    /// Guide 20's table (BPM / 100 x 8, 4, 2, 1 for set steps 2, 4, 8, 16 beats apart), guide 18's x 16 for every beat.
    #[test]
    fn the_speed_of_a_full_turn_follows_the_pattern() {
        for (seq, gap, k) in [(u32::MAX, 1, 16.0f32), (2863311530, 2, 8.0), (2290649224, 4, 4.0), (2155905152, 8, 2.0), (2147516416, 16, 1.0), (0x8000_0000, 32, 0.5), (0x4444_4444, 4, 4.0)] {
            assert_eq!(beats_between_steps(seq), Some(gap), "{seq}");
            assert_eq!(full_turn_speed(seq, 220, 1.0), Some(220.0 / 100.0 * k), "{seq}");
            assert_eq!(full_turn_speed(seq, 200, 0.5), Some(k), "the beats follow the time multiplier");
            // one turn from set step to set step, in the preview's own terms
            let r = rotator(false, full_turn_speed(seq, 180, 0.8).unwrap(), seq);
            let secs = gap as f32 / beats_per_second(180, 0.8);
            assert!((r.turns_per_second(180, 0.8) * secs - 1.0).abs() < 1e-5, "{seq}");
        }
        for seq in [0, 0b111, 0xC000_0000, 0x8000_8001, 0xAAAA_AAA8] {
            assert_eq!(full_turn_speed(seq, 220, 1.0), None, "{seq}");
        }
        assert_eq!((full_turn_speed(u32::MAX, 0, 1.0), full_turn_speed(u32::MAX, 220, 0.0)), (None, None));
    }

    /// `carcols.meta` with setting 200: siren row `row` of the police setting changed by `edit`.
    fn police_with(row: usize, edit: impl Fn(&mut Element)) -> (SirenSetting, CarcolsFile) {
        let s = SirenSetting { id: 200, ..vanilla_presets().0.into_iter().find(|s| s.id == 13).unwrap() };
        let mut f = CarcolsFile::new_empty();
        f.upsert_siren(&s);
        let sirens = f.list_mut("Sirens").child_mut("Item").unwrap().child_mut("sirens").unwrap();
        edit(sirens.elements_mut().nth(row).unwrap());
        // through the text, as from a disk
        (s, CarcolsFile::parse(&f.to_string()).unwrap())
    }

    /// Guide 20 tells people to write `scaleFactor` 0.01, other files have 1000: the rest of the setting must still open.
    #[test]
    fn odd_scale_factors_are_read_and_said() {
        for (text, want, said) in [
            ("0.01", 0, true),
            ("1000", 255, true),
            ("-3", 0, true),
            ("2.6", 3, true),
            ("big", 0, true),
            ("", 0, true),
            ("0x1FF", 255, true),
            ("2.000000", 2, false),
            ("0x0A", 10, false),
            ("255", 255, false),
        ] {
            let (mut s, f) = police_with(2, |e| e.child_mut("scaleFactor").unwrap().set_attr("value", text));
            let src = f.to_string();
            s.sirens[2].scale_factor = want;
            assert_eq!(f.sirens().unwrap(), [s.clone()], "{text}: every other value is intact");
            assert_eq!(f.siren(200), Some(s.clone()));
            let notes = f.siren_notes();
            if said {
                assert_eq!(notes, [format!("siren setting 200, siren 3: scaleFactor is \"{text}\", but it has to be a whole number from 0 to 255. Upfit uses {want}")]);
            } else {
                assert!(notes.is_empty(), "{notes:?}");
            }
            // reading changes nothing; writing the setting puts the adjusted value into the file, and nothing else
            assert_eq!(f.to_string(), src);
            let mut g = f.clone();
            assert_eq!(g.upsert_siren(&s), said, "{text}");
            assert_eq!(g.sirens().unwrap(), [s]);
            assert!(g.siren_notes().is_empty());
        }
    }

    #[test]
    fn a_missing_block_does_not_lose_the_setting() {
        for (name, note) in [("rotation", "Upfit uses one with an empty pattern"), ("flashiness", "Upfit uses one with an empty pattern"), ("corona", "Upfit uses one without a glow")] {
            let (mut s, f) = police_with(4, |e| {
                e.remove_element(name);
            });
            match name {
                "rotation" => s.sirens[4].rotation = SirenMotion::default(),
                "flashiness" => s.sirens[4].flashiness = SirenMotion::default(),
                _ => s.sirens[4].corona = SirenCorona { intensity: 0.0, size: 0.0, pull: 0.0, face_camera: false },
            }
            assert_eq!(f.sirens().unwrap(), [s], "{name}");
            assert_eq!(f.siren_notes(), [format!("siren setting 200, siren 5: the {name} block is missing. {note}")]);
        }
        // a light that is no light at all is still refused
        let (_, f) = police_with(4, |e| e.children.clear());
        assert!(f.sirens().is_err());
    }

    #[test]
    fn one_note_for_the_same_fault_in_several_lights() {
        let (_, mut f) = police_with(0, |_| {});
        let item = f.list_mut("Sirens").child_mut("Item").unwrap();
        item.child_mut("leftHeadLightMultiples").unwrap().set_attr("value", "300");
        let mut rows: Vec<&mut Element> = item.child_mut("sirens").unwrap().elements_mut().collect();
        for i in [0, 3, 7] {
            rows[i].child_mut("scaleFactor").unwrap().set_attr("value", "1000");
        }
        rows[1].child_mut("rotation").unwrap().child_mut("multiples").unwrap().set_attr("value", "0.5");
        let notes = f.siren_notes();
        assert_eq!(notes.len(), 3, "{notes:?}");
        assert!(notes[0].starts_with("siren setting 200, leftHeadLightMultiples is \"300\""), "{notes:?}");
        assert!(notes[1].starts_with("siren setting 200, sirens 1, 4 and 8: scaleFactor is \"1000\""), "{notes:?}");
        assert!(notes[2].starts_with("siren setting 200, siren 2: rotation multiples is \"0.5\"") && notes[2].ends_with("Upfit uses 1"), "{notes:?}");
    }

    #[test]
    fn floats_format_shortest() {
        for x in [1.0f32, 2.29061, 0.1, 70.0, -0.392699, 4.712389, 3.141593] {
            assert_eq!(parse_f32(&fmt_f32(x)), Some(x));
        }
        assert_eq!(fmt_f32(1.0), "1");
        assert_eq!(fmt_color(0xFFFF0000), "0xFFFF0000");
    }

    #[test]
    fn siren_setting_roundtrip_and_upsert() {
        let mut s = SirenSetting { id: 200, name: "test & co".into(), ..Default::default() };
        s.sirens[0].flashiness.sequencer = 0xF0F0_F0F0;
        s.sirens[3].color = 0xFF00_00FF;
        s.extra.push("<futureField value=\"1\" />".into());
        let mut f = CarcolsFile::new_empty();
        assert!(f.upsert_siren(&s));
        let text = f.to_string();
        let g = CarcolsFile::parse(&text).unwrap();
        assert_eq!(g.to_string(), text);
        assert_eq!(g.siren(200).unwrap(), s);
        // unchanged upsert keeps the bytes
        let mut h = g.clone();
        assert!(!h.upsert_siren(&s));
        assert_eq!(h.to_string(), text);
        // change one bit -> only that item rewritten
        s.sirens[1].flashiness.sequencer = 1;
        assert!(h.upsert_siren(&s));
        assert_eq!(h.siren(200).unwrap(), s);
        assert!(text.contains("\n      <sirens>\n        <Item>\n          <rotation>"), "{text}");
    }

    #[test]
    fn package_ids_and_carvariations_patch() {
        let ids = package_ids("upfcar", false);
        assert!((128..=254).contains(&ids.siren) && !is_game_light_id(ids.light));
        assert!(check_ids(ids, false).is_empty());
        assert_eq!(package_ids("UPFCAR", false), ids);
        assert!(package_ids("x", true).siren >= 1000);
        assert!(!check_ids(PackageIds { siren: 13, light: 300 }, false).is_empty());
        let cv = "<CVehicleModelInfoVariation>\n  <variationData>\n    <Item>\n      <modelName>upfcar</modelName>\n      <lightSettings value=\"1\" />\n      <sirenSettings value=\"13\" />\n    </Item>\n  </variationData>\n</CVehicleModelInfoVariation>\n";
        let out = set_carvariations_ids(cv, "UPFCAR", PackageIds { siren: 150, light: 160 }).unwrap().unwrap();
        assert!(out.contains("<lightSettings value=\"160\" />") && out.contains("<sirenSettings value=\"150\" />"), "{out}");
        assert_eq!(set_carvariations_ids(cv, "nope", ids).unwrap(), None);
        let s7 = SirenSetting { id: 7, ..Default::default() };
        assert_eq!(effective_ids(Some(&s7), None, "upfcar", false), PackageIds { siren: 7, light: ids.light });
        assert_eq!(effective_ids(None, None, "upfcar", false), ids);
        let (sirens, lights) = vanilla_presets();
        let pkg = package_carcols(sirens.iter().find(|s| s.id == 13), lights.first(), PackageIds { siren: 150, light: 160 }, None);
        let p = CarcolsFile::parse(&pkg).unwrap();
        assert_eq!(p.sirens().unwrap()[0].id, 150);
        assert_eq!(p.lights().unwrap()[0].id, 160);
        assert_eq!(p.sirens().unwrap()[0].sirens, sirens.iter().find(|s| s.id == 13).unwrap().sirens);
    }

    /// No id Upfit picks belongs to a game car, and a typed one that does is named.
    #[test]
    fn picked_ids_stay_clear_of_the_game() {
        let mut lights = std::collections::BTreeSet::new();
        for i in 0..3000 {
            for ssla in [false, true] {
                let ids = package_ids(&format!("car{i}"), ssla);
                assert!(check_ids(ids, ssla).is_empty(), "{ids:?}");
                assert!(ids.light < 255 && ids.light != 248);
                lights.insert(ids.light);
            }
        }
        assert_eq!(lights.len(), 46, "every free id is used");
        for id in 0..=255 {
            assert!(!(is_game_light_id(id) && in_ranges(&FREE_LIGHT_IDS, id)), "{id}");
        }
        for (siren, who) in [(1, "police2"), (14, "riot2"), (20, "policeb2")] {
            let w = check_ids(PackageIds { siren, light: 230 }, false);
            assert!(w.len() == 1 && w[0].contains(who), "{w:?}");
        }
        assert!(check_ids(PackageIds { siren: 21, light: 230 }, false).is_empty());
        assert_eq!(check_ids(PackageIds { siren: 200, light: 150 }, false).len(), 1, "a DLC car's light id");
        let first = package_ids("abc", false).light;
        assert_eq!(free_light_id(&Default::default(), "abc"), Some(first));
        assert_ne!(free_light_id(&[first].into(), "abc"), Some(first));
        // an id stored in a project is never renumbered
        let l = LightSetting { id: 150, ..vanilla_presets().1[0].clone() };
        assert_eq!(effective_ids(None, Some(&l), "abc", false).light, 150);
        assert!(VANILLA_SIREN_USERS.iter().map(|u| u.0).eq(VANILLA_SIREN_IDS));
    }

    /// Fault 3: 255 and 65535 were accepted, and no automatic id may ever be one of them.
    #[test]
    fn reserved_siren_ids() {
        let said = |siren, ssla| check_ids(PackageIds { siren, light: 230 }, ssla).iter().any(|m| m.contains("is reserved by the SirenSetting Limit Adjuster"));
        for ssla in [false, true] {
            assert!(said(255, ssla) && said(65535, ssla));
            assert!(!said(254, ssla) && !said(256, ssla) && !said(65534, ssla));
            // 0 = the game's own setting 0: named as such
            assert_eq!(check_ids(PackageIds { siren: 0, light: 230 }, ssla).len(), 1);
            // the id depends on the hash only through its remainder: this is every id there is
            let (lo, hi) = id_rules(ssla).auto_ids().into_inner();
            let span = hi - lo + 1;
            let all: std::collections::BTreeSet<u32> = (0..span).chain([u32::MAX, u32::MAX - 1, 0x8000_0000]).map(|h| auto_siren_id(h, ssla)).collect();
            assert_eq!((all.len() as u32, *all.first().unwrap(), *all.last().unwrap()), (span, lo, hi));
            assert!(all.iter().all(|i| !crate::siren_limit::RESERVED_SIREN_IDS.contains(i) && !VANILLA_SIREN_IDS.contains(i)));
            // the search stays in the same range, from any start, until nothing is left
            let mut used = all.clone();
            assert_eq!(free_siren_id(&used, ssla, "abc"), None);
            for last in [lo, hi, lo + span / 2] {
                used.remove(&last);
                assert_eq!(free_siren_id(&used, ssla, "abc"), Some(last));
                used.insert(last);
            }
        }
    }

    #[test]
    fn vanilla_presets_parse() {
        let (s, l) = vanilla_presets();
        assert!(s.iter().map(|x| x.id).eq(VANILLA_SIREN_IDS));
        assert!(s.iter().all(|x| x.sirens.len() == 20));
        for t in [VANILLA_PRESETS_META, VANILLA_DLC_PRESETS_META] {
            assert!(CarcolsFile::parse(t).unwrap().siren_notes().is_empty());
        }
        assert!(l.iter().any(|x| x.id == 0) && l.iter().any(|x| x.id == 1));
        let police = s.iter().find(|x| x.id == 13).unwrap();
        assert_eq!(police.name, "police dual lightbar");
        assert_eq!(police.sequencer_bpm, 220);
        for s in &vanilla_presets().0 {
            assert_eq!(s.sequencer_bpm, VANILLA_SIREN_BPM[s.id as usize], "siren setting {}", s.id);
        }
    }
}
