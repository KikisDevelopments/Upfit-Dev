//! Siren paint grid - pure logic: column order from the siren bones' physical
//! positions (clusters + spacers + group names), the view layout document property, pattern
//! operations over visual columns (paint / fill / invert / shift / copy-paste / mirror), the
//! one-colour-per-siren rule, pattern generators, export-readiness checks and CLI spec parsing.
//!
//! Conventions
//! - A COLUMN is one siren row of the carcols siren setting (row `r` 0-based = bone `siren{r+1}`);
//!   a STEP is one of the 32 sequencer beats (step 0 = most significant bit, `carcols::seq_bit`).
//! - Visual order = as seen from BEHIND the car: left of the screen = vehicle left = driver side
//!   (LHD), right = passenger. "View from front" mirrors the whole visual order.
//! - The layout (order, spacers, group names, flip) is a VIEW property stored in
//!   [`LAYOUT_PROP`]; it never renumbers sirens.
//! - The pattern edited per siren is [`SirenLight::pattern`]: flashiness for flashers, rotation
//!   for pure rotators (vanilla rotators keep their pattern there).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use upfit_meta::carcols::{self, SirenLight};

/// Document property holding the grid view layout (JSON of [`GridLayout`]).
pub const LAYOUT_PROP: &str = "upfit.siren_grid.layout";
pub const STEPS: usize = 32;

// ------------------------------------------------------------------------------ palette

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaletteColour {
    pub key: &'static str,
    pub label: &'static str,
    /// carcols ARGB written when this brush colours a siren (vanilla values where vanilla has one).
    pub argb: u32,
}

/// Keys 1..6. Red / blue / white / amber are the vanilla carcols values (police 13, globes).
pub const PALETTE: [PaletteColour; 6] = [
    PaletteColour { key: "red", label: "Red", argb: 0xFFFF_0300 },
    PaletteColour { key: "blue", label: "Blue", argb: 0xFF00_0AFF },
    PaletteColour { key: "amber", label: "Amber", argb: 0xFFFF_8000 },
    PaletteColour { key: "white", label: "White", argb: 0xFFFF_FFFF },
    PaletteColour { key: "green", label: "Green", argb: 0xFF00_E83A },
    PaletteColour { key: "purple", label: "Purple", argb: 0xFF9A_30FF },
];

/// Colour family of an ARGB value: index into [`PALETTE`], or `None` for black / unclassifiable.
/// Used for the one-colour rule: painting red on a column whose colour is vanilla red
/// `0xFFFF0A0A` is the SAME colour (no prompt, the exact value is kept).
pub fn colour_class(argb: u32) -> Option<usize> {
    let (r, g, b) = (((argb >> 16) & 255) as f32 / 255.0, ((argb >> 8) & 255) as f32 / 255.0, (argb & 255) as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max < 0.08 {
        return None;
    }
    let sat = (max - min) / max;
    if sat < 0.3 {
        return Some(3); // white (incl. warm white 0xFFFAEDBB)
    }
    let d = max - min;
    let mut h = if max == r {
        60.0 * ((g - b) / d)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    Some(match h {
        h if !(25.0..335.0).contains(&h) => 0, // red (vanilla 0xFFE11900 / 0xFFFF5500 are red-orange)
        h if h < 70.0 => 2,                    // amber
        h if h < 170.0 => 4,                   // green
        h if h < 265.0 => 1,                   // blue
        _ => 5,                                // purple
    })
}

/// Same colour for the one-colour rule (same family, or the exact value).
pub fn same_colour(a: u32, b: u32) -> bool {
    a & 0xFF_FFFF == b & 0xFF_FFFF || (colour_class(a).is_some() && colour_class(a) == colour_class(b))
}

/// What painting `brush` onto a siren does to its colour (carcols: ONE colour per siren).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColourCheck {
    /// Same colour family: just set the steps (the exact ARGB is kept).
    Same,
    /// Column has no lit step: its colour is simply set to the brush.
    SetEmpty,
    /// Column already shows another colour: the user must choose "Recolour column" or cancel.
    NeedsRecolour,
}

pub fn check_colour(row: &SirenLight, brush: u32) -> ColourCheck {
    if same_colour(row.color, brush) {
        ColourCheck::Same
    } else if row.pattern() == 0 {
        ColourCheck::SetEmpty
    } else {
        ColourCheck::NeedsRecolour
    }
}

/// HOOK (not implemented): split a column painted in
/// several colours into stacked sirens on the same bone position (one siren per colour). The grid
/// never produces multi-colour columns today; this returns `None` so callers fall back to the
/// "Recolour column / Cancel" choice.
pub fn split_multicolour_column(_row: &SirenLight, _wanted: &[(u32, u32)]) -> Option<Vec<SirenLight>> {
    None
}

// ------------------------------------------------------------------------------ pattern access

/// The pattern the grid shows / edits for a siren.
pub fn pattern(r: &SirenLight) -> u32 {
    r.pattern()
}

/// Write the edited pattern back. A light with neither `flash` nor `rotate` is steady in game
/// (it ignores the sequencer), so painting a pattern on it turns `flash` on.
pub fn set_pattern(r: &mut SirenLight, seq: u32) {
    if !r.flash && r.rotate {
        r.rotation.sequencer = seq;
    } else {
        r.flashiness.sequencer = seq;
        if !r.flash && !r.rotate {
            r.flash = true;
        }
    }
}

/// Steps lit in the grid for a siren: its pattern, or every step for a steady light.
pub fn shown_bits(r: &SirenLight) -> u32 {
    if !r.flash && !r.rotate { u32::MAX } else { r.pattern() }
}

// ------------------------------------------------------------------------------ pattern ops

/// Inclusive cell rectangle over VISUAL siren columns (spacers excluded) and steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellRect {
    pub c0: usize,
    pub c1: usize,
    pub s0: usize,
    pub s1: usize,
}

impl CellRect {
    pub fn new(a: (usize, usize), b: (usize, usize)) -> Self {
        CellRect { c0: a.0.min(b.0), c1: a.0.max(b.0), s0: a.1.min(b.1), s1: a.1.max(b.1) }
    }
    pub fn height(&self) -> usize {
        self.s1 - self.s0 + 1
    }
    /// Bit mask of the step range.
    pub fn mask(&self) -> u32 {
        step_mask(self.s0, self.s1)
    }
}

/// Mask of steps `s0..=s1` (step 0 = MSB).
pub fn step_mask(s0: usize, s1: usize) -> u32 {
    (s0..=s1.min(31)).fold(0u32, |m, s| m | 1 << (31 - s))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RectOp {
    Fill,
    Clear,
    Invert,
    /// Pattern one step earlier inside the step range (wraps inside the range).
    ShiftUp,
    /// One step later (wraps inside the range).
    ShiftDown,
    /// Mirror left <-> right: column c0+k swaps its steps with column c1-k.
    Mirror,
}

/// Apply a rectangle op to the visual column patterns. Returns the changed column indices.
pub fn rect_op(pats: &mut [u32], r: CellRect, op: RectOp) -> Vec<usize> {
    let before = pats.to_vec();
    let m = r.mask();
    let c1 = r.c1.min(pats.len().saturating_sub(1));
    match op {
        RectOp::Fill => (r.c0..=c1).for_each(|c| pats[c] |= m),
        RectOp::Clear => (r.c0..=c1).for_each(|c| pats[c] &= !m),
        RectOp::Invert => (r.c0..=c1).for_each(|c| pats[c] ^= m),
        RectOp::ShiftUp | RectOp::ShiftDown => {
            for p in pats.iter_mut().take(c1 + 1).skip(r.c0) {
                let mut bits: Vec<bool> = (r.s0..=r.s1).map(|s| carcols::seq_bit(*p, s)).collect();
                if op == RectOp::ShiftUp {
                    bits.rotate_left(1);
                } else {
                    bits.rotate_right(1);
                }
                for (k, b) in bits.into_iter().enumerate() {
                    *p = carcols::seq_set(*p, r.s0 + k, b);
                }
            }
        }
        RectOp::Mirror => {
            let w = c1 + 1 - r.c0;
            for k in 0..w / 2 {
                let (a, b) = (r.c0 + k, c1 - k);
                let (pa, pb) = (pats[a], pats[b]);
                pats[a] = (pa & !m) | (pb & m);
                pats[b] = (pb & !m) | (pa & m);
            }
        }
    }
    (0..pats.len()).filter(|&c| pats[c] != before[c]).collect()
}

/// A copied block: `w` columns, `h` steps, bits aligned at step 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub w: usize,
    pub h: usize,
    pub cols: Vec<u32>,
}

pub fn copy_block(pats: &[u32], r: CellRect) -> Block {
    let cols = (r.c0..=r.c1.min(pats.len().saturating_sub(1))).map(|c| (pats[c] & r.mask()) << r.s0).collect::<Vec<_>>();
    Block { w: cols.len(), h: r.height(), cols }
}

/// Paste with the block's top-left at (col, step); clipped at the grid edges (no wrap).
pub fn paste_block(pats: &mut [u32], col: usize, step: usize, b: &Block) -> Vec<usize> {
    let before = pats.to_vec();
    for (k, &bits) in b.cols.iter().enumerate() {
        let c = col + k;
        if c >= pats.len() {
            break;
        }
        for s in 0..b.h {
            let t = step + s;
            if t >= STEPS {
                break;
            }
            pats[c] = carcols::seq_set(pats[c], t, carcols::seq_bit(bits, s));
        }
    }
    (0..pats.len()).filter(|&c| pats[c] != before[c]).collect()
}

// ------------------------------------------------------------------------------ generators

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gen {
    WigWag,
    Alternate,
    DoubleFlash,
    TripleFlash,
    QuadFlash,
    Strobe,
    ChaseLeft,
    ChaseRight,
    ArrowLeft,
    ArrowRight,
    ArrowCentreOut,
    Steady,
}

pub const GENERATORS: [(Gen, &str, &str, &str); 12] = [
    (Gen::WigWag, "wigwag", "Wig-wag", "Left half / right half alternate every phase"),
    (Gen::Alternate, "alternate", "Alternating", "Odd / even columns alternate every phase"),
    (Gen::DoubleFlash, "double", "Double flash", "Two quick flashes per side, sides alternate"),
    (Gen::TripleFlash, "triple", "Triple flash", "Three quick flashes per side, sides alternate"),
    (Gen::QuadFlash, "quad", "Quad flash", "Four quick flashes per side, sides alternate"),
    (Gen::Strobe, "strobe", "Strobe", "Every column on every other step"),
    (Gen::ChaseLeft, "chase-left", "Chase ◀", "One light runs right -> left"),
    (Gen::ChaseRight, "chase-right", "Chase ▶", "One light runs left -> right"),
    (Gen::ArrowLeft, "arrow-left", "Arrow ◀", "Traffic advisor: builds toward the left, holds, off"),
    (Gen::ArrowRight, "arrow-right", "Arrow ▶", "Traffic advisor: builds toward the right, holds, off"),
    (Gen::ArrowCentreOut, "arrow-out", "Arrow ◀▶", "Traffic advisor: builds from the centre outwards"),
    (Gen::Steady, "steady", "All on", "Every step lit (steady burn)"),
];

/// Name on the button: words in the default theme (the typed arrows showed as emoji tiles).
pub fn gen_label(g: &(Gen, &'static str, &'static str, &'static str)) -> &'static str {
    match g.0 {
        Gen::ChaseLeft => "Chase left",
        Gen::ChaseRight => "Chase right",
        Gen::ArrowLeft => "Arrow left",
        Gen::ArrowRight => "Arrow right",
        Gen::ArrowCentreOut => "Arrow both ways",
        _ => g.2,
    }
}

pub fn gen_by_key(k: &str) -> Option<Gen> {
    let k = k.trim().to_ascii_lowercase().replace(['_', ' '], "-");
    let alias = match k.as_str() {
        "wig-wag" | "wigwag" => "wigwag",
        "alt" | "alternating" => "alternate",
        "double-flash" => "double",
        "triple-flash" => "triple",
        "quad-flash" => "quad",
        "chase-l" | "chaseleft" => "chase-left",
        "chase-r" | "chaseright" => "chase-right",
        "ta-left" | "arrowleft" | "traffic-left" => "arrow-left",
        "ta-right" | "arrowright" | "traffic-right" => "arrow-right",
        "ta-out" | "ta-centre" | "ta-center" | "centre-out" | "center-out" | "arrow-centre" | "arrow-center" => "arrow-out",
        "all-on" | "on" => "steady",
        x => x,
    };
    GENERATORS.iter().find(|g| g.1 == alias).map(|g| g.0)
}

/// Smallest power of two >= n (8..=32): cycles that divide 32 loop without a glitch.
fn cycle_for(n: usize) -> usize {
    n.next_power_of_two().clamp(8, 32)
}

fn bits_where(f: impl Fn(usize) -> bool) -> u32 {
    (0..STEPS).fold(0u32, |m, s| if f(s) { m | 1 << (31 - s) } else { m })
}

/// Patterns for `n` columns in visual order (left -> right). `phase` = steps per half cycle for
/// wig-wag / alternating (clamped 1..=16).
pub fn gen_columns(g: Gen, n: usize, phase: usize) -> Vec<u32> {
    let p = phase.clamp(1, 16);
    let half = n.div_ceil(2); // an odd centre column goes with the left half
    (0..n)
        .map(|i| match g {
            Gen::WigWag => {
                let left = i < half || n == 1;
                bits_where(|s| ((s / p) % 2 == 0) == left)
            }
            Gen::Alternate => bits_where(|s| ((s / p) % 2 == 0) == (i % 2 == 0)),
            Gen::DoubleFlash | Gen::TripleFlash | Gen::QuadFlash => {
                let k = match g {
                    Gen::DoubleFlash => 2,
                    Gen::TripleFlash => 3,
                    _ => 4,
                };
                let block = if k == 2 { 4 } else { 8 };
                let side = if i < half || n == 1 { 0 } else { 1 };
                bits_where(|s| {
                    let si = s % (2 * block);
                    let off = si % block;
                    si / block == side && off < 2 * k && off % 2 == 0
                })
            }
            Gen::Strobe => bits_where(|s| s % 2 == 0),
            Gen::ChaseLeft | Gen::ChaseRight => {
                let c = cycle_for(n);
                let idx = if g == Gen::ChaseRight { i } else { n - 1 - i };
                bits_where(|s| (s % c) * n / c == idx)
            }
            Gen::ArrowLeft | Gen::ArrowRight | Gen::ArrowCentreOut => {
                let (rank, ranks) = match g {
                    Gen::ArrowRight => (i, n),
                    Gen::ArrowLeft => (n - 1 - i, n),
                    _ => ((2 * i).abs_diff(n - 1) / 2, n.div_ceil(2)),
                };
                let c = cycle_for(ranks + 2);
                let off = (c / 4).max(2);
                let build = c - off;
                let start = if ranks <= 1 { 0 } else { rank * (build - 1) / (ranks - 1) };
                bits_where(|s| {
                    let si = s % c;
                    si < build && si >= start
                })
            }
            Gen::Steady => u32::MAX,
        })
        .collect()
}

/// Generator over target columns with their group ids (visual order). With `per_group` the
/// generator runs inside each group separately (e.g. a wig-wag per lightbar section).
pub fn generate(g: Gen, groups: &[usize], per_group: bool, phase: usize) -> Vec<u32> {
    if !per_group {
        return gen_columns(g, groups.len(), phase);
    }
    let mut out = vec![0u32; groups.len()];
    let mut seen: Vec<usize> = Vec::new();
    for &gid in groups {
        if !seen.contains(&gid) {
            seen.push(gid);
        }
    }
    for gid in seen {
        let idx: Vec<usize> = (0..groups.len()).filter(|&k| groups[k] == gid).collect();
        for (k, bits) in idx.iter().zip(gen_columns(g, idx.len(), phase)) {
            out[*k] = bits;
        }
    }
    out
}

// ------------------------------------------------------------------------------ layout

/// The grid view layout (document property [`LAYOUT_PROP`]).
///
/// `order` lists siren numbers (1-based) left -> right as seen from behind; `0` is a spacer.
/// Empty `order` = automatic layout from the bone positions. `groups[k]` names the k-th
/// spacer-separated span (missing / empty = unnamed). `flip` = view from the front.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GridLayout {
    #[serde(default)]
    pub order: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip: bool,
    /// Hide rows that have no bone and no pattern.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_unused: bool,
}

impl GridLayout {
    pub fn parse(s: Option<&str>) -> GridLayout {
        s.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("layout json")
    }
    pub fn is_auto(&self) -> bool {
        self.order.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// Siren row (0-based).
    Siren(usize),
    Spacer,
}

/// Resolved view: slots in visual order (flip applied) and one name per group span.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub slots: Vec<Slot>,
    pub groups: Vec<String>,
}

impl View {
    /// Siren rows in visual order (spacers removed).
    pub fn columns(&self) -> Vec<usize> {
        self.slots.iter().filter_map(|s| if let Slot::Siren(r) = s { Some(*r) } else { None }).collect()
    }
    /// Group id of every visual siren column.
    pub fn column_groups(&self) -> Vec<usize> {
        let mut g = 0;
        let mut out = Vec::new();
        for s in &self.slots {
            match s {
                Slot::Spacer => g += 1,
                Slot::Siren(_) => out.push(g),
            }
        }
        out
    }
    /// Store form (un-flipped siren numbers with 0 spacers) of this view.
    pub fn to_order(&self, flip: bool) -> (Vec<u32>, Vec<String>) {
        let mut slots = self.slots.clone();
        let mut groups = self.groups.clone();
        if flip {
            slots.reverse();
            groups.reverse();
        }
        (slots.iter().map(|s| if let Slot::Siren(r) = s { *r as u32 + 1 } else { 0 }).collect(), groups)
    }
}

/// A siren bone for the auto layout, in vehicle axes (document units).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BonePos {
    pub number: u32,
    /// + = vehicle left (driver side, LHD).
    pub lateral: f32,
    /// + = towards the front.
    pub front: f32,
    pub up: f32,
}

/// Vehicle extent in the same axes: (min, max) of lateral, front, up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    pub lateral: (f32, f32),
    pub front: (f32, f32),
    pub up: (f32, f32),
}

impl Extent {
    pub fn of(bones: &[BonePos]) -> Extent {
        let f = |g: fn(&BonePos) -> f32| bones.iter().map(g).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
        let e = Extent { lateral: f(|b| b.lateral), front: f(|b| b.front), up: f(|b| b.up) };
        if bones.is_empty() {
            Extent { lateral: (-1.0, 1.0), front: (-1.0, 1.0), up: (0.0, 1.0) }
        } else {
            e
        }
    }
    fn len(r: (f32, f32)) -> f32 {
        (r.1 - r.0).max(1e-4)
    }
}

fn zone_name(front_n: f32, up_n: f32) -> &'static str {
    let roof = up_n > 0.9;
    match (front_n, roof) {
        (f, true) if f > 0.35 => "Front roof",
        (f, true) if f < -0.35 => "Rear roof",
        (_, true) => "Lightbar",
        (f, false) if f > 0.35 => "Front",
        (f, false) if f < -0.35 => "Rear",
        _ => "Side",
    }
}

/// Automatic layout: rows with a bone clustered by longitudinal + height position (front cluster
/// first), each cluster ordered left (driver) -> right with spacers between clusters and at
/// large lateral gaps inside a cluster (driver | centre | passenger); rows without a bone go
/// last in a "No bone" group (number order). `rows` = siren rows of the setting.
pub fn auto_layout(bones: &[BonePos], rows: usize, ext: Option<Extent>) -> View {
    let mut with: Vec<(usize, BonePos)> = Vec::new();
    for r in 0..rows {
        if let Some(b) = bones.iter().find(|b| b.number as usize == r + 1) {
            with.push((r, *b));
        }
    }
    let ext = ext.unwrap_or_else(|| Extent::of(&with.iter().map(|w| w.1).collect::<Vec<_>>()));
    let (len_f, len_u, len_l) = (Extent::len(ext.front), Extent::len(ext.up), Extent::len(ext.lateral));
    let (tf, tu) = (len_f * 0.12, len_u * 0.15);
    // single-linkage clustering in (front, up)
    let n = with.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], i: usize) -> usize {
        let mut i = i;
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for a in 0..n {
        for b in a + 1..n {
            let (pa, pb) = (with[a].1, with[b].1);
            if (pa.front - pb.front).abs() <= tf && (pa.up - pb.up).abs() <= tu {
                let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                parent[ra] = rb;
            }
        }
    }
    let mut clusters: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        clusters.entry(r).or_default().push(i);
    }
    let mut cl: Vec<Vec<usize>> = clusters.into_values().collect();
    let mean = |c: &Vec<usize>, f: fn(&BonePos) -> f32| c.iter().map(|&i| f(&with[i].1)).sum::<f32>() / c.len() as f32;
    cl.sort_by(|a, b| {
        let (fa, fb) = (mean(a, |p| p.front), mean(b, |p| p.front));
        fb.partial_cmp(&fa).unwrap_or(std::cmp::Ordering::Equal).then(mean(b, |p| p.up).partial_cmp(&mean(a, |p| p.up)).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mid_f = (ext.front.0 + ext.front.1) * 0.5;
    let mid_l = (ext.lateral.0 + ext.lateral.1) * 0.5;
    let mut spans: Vec<(String, Vec<usize>)> = Vec::new();
    for c in cl {
        let mut c = c;
        c.sort_by(|&a, &b| with[b].1.lateral.partial_cmp(&with[a].1.lateral).unwrap_or(std::cmp::Ordering::Equal).then(with[a].0.cmp(&with[b].0)));
        let base = zone_name((mean(&c, |p| p.front) - mid_f) / (len_f * 0.5), (mean(&c, |p| p.up) - ext.up.0) / len_u);
        // split at large lateral gaps (driver | centre | passenger)
        let mut parts: Vec<Vec<usize>> = vec![vec![c[0]]];
        if c.len() >= 4 {
            let gaps: Vec<f32> = c.windows(2).map(|w| with[w[0]].1.lateral - with[w[1]].1.lateral).collect();
            let mut sorted = gaps.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let med = sorted[sorted.len() / 2];
            for (k, g) in gaps.iter().enumerate() {
                if *g > (med * 2.2).max(len_l * 0.06) {
                    parts.push(vec![]);
                }
                parts.last_mut().unwrap().push(c[k + 1]);
            }
        } else {
            parts[0].extend(c[1..].iter().copied());
        }
        let split = parts.len() > 1;
        for p in parts {
            let name = if split {
                let l = mean(&p, |b| b.lateral) - mid_l;
                let side = if l.abs() < len_l * 0.08 { "centre" } else if l > 0.0 { "driver" } else { "passenger" };
                format!("{base} · {side}")
            } else {
                base.to_string()
            };
            spans.push((name, p.into_iter().map(|i| with[i].0).collect()));
        }
    }
    let boneless: Vec<usize> = (0..rows).filter(|r| !with.iter().any(|w| w.0 == *r)).collect();
    if !boneless.is_empty() {
        spans.push(("No bone".to_string(), boneless));
    }
    // unique names
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (name, _) in spans.iter_mut() {
        let k = seen.entry(name.clone()).or_insert(0);
        *k += 1;
        if *k > 1 {
            *name = format!("{name} {k}");
        }
    }
    let mut v = View::default();
    for (k, (name, rows)) in spans.into_iter().enumerate() {
        if k > 0 {
            v.slots.push(Slot::Spacer);
        }
        v.groups.push(name);
        v.slots.extend(rows.into_iter().map(Slot::Siren));
    }
    v
}

/// Resolve the stored layout against the current rows: invalid / duplicate numbers dropped,
/// doubled / leading / trailing spacers collapsed, rows missing from the order appended to the
/// last group in auto order; then `flip` mirrors the visual order. `hidden` rows are removed
/// (unused rows when `hide_unused`).
pub fn resolve(layout: &GridLayout, rows: usize, auto: &View, hidden: &[usize]) -> View {
    let mut v = if layout.is_auto() {
        auto.clone()
    } else {
        let mut slots: Vec<Slot> = Vec::new();
        let mut seen = vec![false; rows];
        for &n in &layout.order {
            if n == 0 {
                slots.push(Slot::Spacer);
            } else if (n as usize) <= rows && !seen[n as usize - 1] {
                seen[n as usize - 1] = true;
                slots.push(Slot::Siren(n as usize - 1));
            }
        }
        // rows missing from the stored order: those with a bone join the last (non-empty) group,
        // bone-less ones (the auto layout's trailing "No bone" group) get their own group
        while slots.last() == Some(&Slot::Spacer) {
            slots.pop();
        }
        let boneless: Vec<usize> = match (auto.groups.last(), auto.slots.iter().rposition(|s| *s == Slot::Spacer)) {
            (Some(g), sp) if g == "No bone" => auto.slots[sp.map(|i| i + 1).unwrap_or(0)..].iter().filter_map(|s| if let Slot::Siren(r) = s { Some(*r) } else { None }).collect(),
            _ => vec![],
        };
        for r in auto.columns() {
            if !seen[r] && !boneless.contains(&r) {
                seen[r] = true;
                slots.push(Slot::Siren(r));
            }
        }
        let mut groups = layout.groups.clone();
        let spans = slots.iter().filter(|s| **s == Slot::Spacer).count() + 1;
        groups.resize(spans, String::new());
        let rest: Vec<usize> = boneless.into_iter().filter(|r| !seen[*r]).collect();
        if !rest.is_empty() {
            if !slots.is_empty() {
                slots.push(Slot::Spacer);
                groups.push("No bone".into());
            } else {
                groups = vec!["No bone".into()];
            }
            slots.extend(rest.into_iter().map(Slot::Siren));
        }
        View { slots, groups }
    };
    v.slots.retain(|s| !matches!(s, Slot::Siren(r) if hidden.contains(r)));
    normalise(&mut v);
    if layout.flip {
        v.slots.reverse();
        v.groups.reverse();
    }
    v
}

/// Collapse doubled / leading / trailing spacers; keep group names aligned with the spans.
fn normalise(v: &mut View) {
    let mut slots = Vec::new();
    let mut groups = Vec::new();
    let mut span = 0usize;
    let mut cur_has = false;
    for s in &v.slots {
        match s {
            Slot::Spacer => {
                if cur_has {
                    groups.push(v.groups.get(span).cloned().unwrap_or_default());
                    slots.push(Slot::Spacer);
                    cur_has = false;
                }
                span += 1;
            }
            Slot::Siren(_) => {
                cur_has = true;
                slots.push(*s);
            }
        }
    }
    if cur_has {
        groups.push(v.groups.get(span).cloned().unwrap_or_default());
    }
    if slots.last() == Some(&Slot::Spacer) {
        slots.pop();
    }
    if groups.is_empty() {
        groups.push(v.groups.first().cloned().unwrap_or_default());
    }
    v.slots = slots;
    v.groups = groups;
}

/// Layout edits on the VISUAL slot list (flip already applied); callers store
/// `View::to_order(flip)`.
pub fn move_slot(v: &mut View, from: usize, to: usize) {
    if from >= v.slots.len() {
        return;
    }
    let s = v.slots.remove(from);
    let to = if to > from { to - 1 } else { to }.min(v.slots.len());
    v.slots.insert(to, s);
    renormalise_groups(v);
}

/// Insert a spacer before visual slot `at` (splitting the group; the new right part is unnamed).
pub fn insert_spacer(v: &mut View, at: usize) {
    let at = at.min(v.slots.len());
    let g = v.slots[..at].iter().filter(|s| **s == Slot::Spacer).count();
    v.slots.insert(at, Slot::Spacer);
    v.groups.insert((g + 1).min(v.groups.len()), String::new());
    normalise(v);
}

/// Remove the spacer at visual slot `at` (the two groups merge; the left name is kept).
pub fn remove_spacer(v: &mut View, at: usize) {
    if v.slots.get(at) != Some(&Slot::Spacer) {
        return;
    }
    let g = v.slots[..at].iter().filter(|s| **s == Slot::Spacer).count();
    v.slots.remove(at);
    if g + 1 < v.groups.len() {
        let right = v.groups.remove(g + 1);
        if v.groups[g].is_empty() {
            v.groups[g] = right;
        }
    }
}

fn renormalise_groups(v: &mut View) {
    let spans = v.slots.iter().filter(|s| **s == Slot::Spacer).count() + 1;
    v.groups.resize(spans, String::new());
    normalise(v);
}

// ------------------------------------------------------------------------------ direction

/// 8-way facing arrows: (label, delta degrees). carcols `delta` (radians): 0 = front,
/// +90 = vehicle left (driver), -90 = right, 180 = rear (dwnstr delta table).
pub const DIRECTIONS: [(&str, &str, f32); 8] = [
    ("↑", "Front", 0.0),
    ("↖", "Front-left", 45.0),
    ("←", "Left (driver)", 90.0),
    ("↙", "Rear-left", 135.0),
    ("↓", "Rear", 180.0),
    ("↘", "Rear-right", -135.0),
    ("→", "Right (passenger)", -90.0),
    ("↗", "Front-right", -45.0),
];

/// The direction field the grid edits: flashiness.delta for flashers / steady lights,
/// rotation.delta for pure rotators.
pub fn facing(r: &SirenLight) -> f32 {
    if !r.flash && r.rotate { r.rotation.delta } else { r.flashiness.delta }
}

pub fn set_facing(r: &mut SirenLight, rad: f32) {
    if !r.flash && r.rotate {
        r.rotation.delta = rad;
    } else {
        r.flashiness.delta = rad;
    }
}

/// Nearest 8-way arrow for a delta (radians) and whether it is exact (within 0.5 degree).
pub fn nearest_direction(rad: f32) -> (usize, bool) {
    let deg = rad.to_degrees();
    let norm = |d: f32| {
        let mut d = d % 360.0;
        if d > 180.0 {
            d -= 360.0;
        }
        if d <= -180.0 {
            d += 360.0;
        }
        d
    };
    let (mut best, mut err) = (0, f32::MAX);
    for (k, d) in DIRECTIONS.iter().enumerate() {
        let e = norm(deg - d.2).abs();
        if e < err {
            best = k;
            err = e;
        }
    }
    (best, err < 0.5)
}

// ------------------------------------------------------------------------------ attention

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attention {
    /// Reasons per siren row (0-based), only rows that need attention.
    pub rows: BTreeMap<usize, Vec<String>>,
    /// Problems not tied to a row (bones beyond the rows, too many bones...).
    pub global: Vec<String>,
}

impl Attention {
    pub fn count(&self) -> usize {
        self.rows.len() + self.global.len()
    }
    pub fn ready(&self) -> bool {
        self.count() == 0
    }
    /// "Ready to export" / "N sirens need attention".
    pub fn headline(&self) -> String {
        match self.count() {
            0 => "Ready to export".into(),
            1 => "1 siren needs attention".into(),
            n => format!("{n} sirens need attention"),
        }
    }
}

/// Is a row unused (no bone and nothing lit)? Unused rows are dimmed / hideable, not problems.
pub fn unused(r: &SirenLight, has_bone: bool) -> bool {
    !has_bone && (r.flash || r.rotate) && r.pattern() == 0
}

/// Export-readiness checks. `bones` = canonical siren bone numbers on the model; `issues` =
/// the numbering checks of `siren_tools` (duplicates, spelling, over limit, too many).
pub fn attention(rows: &[SirenLight], bones: &[u32], limit: usize, issues: &[crate::siren_tools::Issue]) -> Attention {
    use crate::siren_tools::Issue;
    let mut a = Attention::default();
    let mut push = |r: usize, t: String| a.rows.entry(r).or_default().push(t);
    for (r, row) in rows.iter().enumerate() {
        let n = r + 1;
        let has_bone = bones.contains(&(n as u32));
        let lights = !(row.flash || row.rotate) || row.pattern() != 0;
        if !has_bone && lights {
            push(r, format!("no bone siren{n} on the model: this pattern lights nothing"));
        }
        if has_bone && !lights {
            push(r, "empty pattern: this siren never lights".into());
        }
        if n > limit {
            push(r, format!("row {n} is over the siren limit {limit}"));
        }
        if row.color >> 24 == 0 && row.color & 0xFF_FFFF == 0 && lights && has_bone {
            push(r, "colour is black / transparent".into());
        }
    }
    for is in issues {
        match is {
            Issue::Duplicate(n, _) if (*n as usize) >= 1 && (*n as usize) <= rows.len() => push(*n as usize - 1, is.text()),
            Issue::Spelling { canonical, .. } => {
                let n: usize = canonical.trim_start_matches("siren").parse().unwrap_or(0);
                if n >= 1 && n <= rows.len() {
                    push(n - 1, is.text());
                } else {
                    a.global.push(is.text());
                }
            }
            Issue::OverLimit { .. } | Issue::TooMany { .. } => a.global.push(is.text()),
            Issue::Duplicate(..) => a.global.push(is.text()),
            Issue::Gap(_) => {} // covered per row (no bone + pattern) or harmless (unused row)
        }
    }
    a
}

// ------------------------------------------------------------------------------ CLI specs

/// `1-4+7`, `1-4/7`, `3`, `all` -> 1-based inclusive values (sorted, unique) up to `max`.
pub fn parse_ranges(s: &str, max: usize) -> Option<Vec<usize>> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("all") || s == "*" {
        return Some((1..=max).collect());
    }
    let mut out = Vec::new();
    for part in s.split(['+', '/', ' ']).filter(|p| !p.is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a.trim().parse::<usize>().ok()?, b.trim().parse::<usize>().ok()?),
            None => {
                let v = part.trim().parse::<usize>().ok()?;
                (v, v)
            }
        };
        if a == 0 || b < a {
            return None;
        }
        out.extend(a..=b.min(max.max(a)));
    }
    out.sort();
    out.dedup();
    out.retain(|&v| v <= max);
    Some(out)
}

/// Brush by name / number / `0xAARRGGBB` (`erase`/`e`/`0` -> None = eraser).
pub fn parse_brush(s: &str) -> Option<Option<u32>> {
    let l = s.trim().to_ascii_lowercase();
    if matches!(l.as_str(), "erase" | "eraser" | "e" | "0" | "off") {
        return Some(None);
    }
    if let Ok(k) = l.parse::<usize>() {
        return PALETTE.get(k.checked_sub(1)?).map(|p| Some(p.argb));
    }
    if let Some(p) = PALETTE.iter().find(|p| p.key == l || (l == "orange" && p.key == "amber")) {
        return Some(Some(p.argb));
    }
    carcols::parse_u32(&l).map(Some)
}

/// One `--siren-paint` item: `col=3,steps=1-4[,color=blue|erase]` (cols = VISUAL columns,
/// 1-based, spacers not counted) or `siren=5,steps=...` (siren number).
#[derive(Clone, Debug, PartialEq)]
pub struct PaintSpec {
    pub cols: Vec<usize>,
    pub by_siren: bool,
    pub steps: Vec<usize>,
    /// Some(None) = erase, Some(Some(c)) = this colour, None = the current brush.
    pub brush: Option<Option<u32>>,
}

pub fn parse_paint(spec: &str, max_cols: usize) -> Result<Vec<PaintSpec>, String> {
    let mut out = Vec::new();
    for item in spec.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let mut p = PaintSpec { cols: vec![], by_siren: false, steps: vec![], brush: None };
        for kv in item.split(',') {
            let Some((k, v)) = kv.split_once('=') else { return Err(format!("{item}: expected key=value")) };
            match k.trim() {
                "col" | "cols" => p.cols = parse_ranges(v, max_cols).ok_or(format!("{item}: bad columns {v}"))?,
                "siren" | "sirens" => {
                    p.cols = parse_ranges(v, 64).ok_or(format!("{item}: bad sirens {v}"))?;
                    p.by_siren = true;
                }
                "steps" | "step" => p.steps = parse_ranges(v, STEPS).ok_or(format!("{item}: bad steps {v}"))?,
                "color" | "colour" | "brush" => p.brush = Some(parse_brush(v).ok_or(format!("{item}: bad colour {v}"))?),
                k => return Err(format!("{item}: unknown key {k}")),
            }
        }
        if p.cols.is_empty() || p.steps.is_empty() {
            return Err(format!("{item}: needs col= and steps="));
        }
        out.push(p);
    }
    Ok(out)
}

/// `--siren-generate wigwag[,cols=1-6][,phase=4][,per-group=1]`.
#[derive(Clone, Debug, PartialEq)]
pub struct GenSpec {
    pub gen: Gen,
    pub cols: Option<Vec<usize>>,
    pub phase: usize,
    pub per_group: bool,
}

pub fn parse_generate(spec: &str, max_cols: usize) -> Result<GenSpec, String> {
    let mut parts = spec.split(',');
    let name = parts.next().unwrap_or("").trim();
    let gen = gen_by_key(name).ok_or(format!("unknown generator {name:?} (wigwag alternate double triple quad strobe chase-left chase-right arrow-left arrow-right arrow-out steady)"))?;
    let mut g = GenSpec { gen, cols: None, phase: 4, per_group: false };
    for kv in parts {
        let Some((k, v)) = kv.split_once('=') else { return Err(format!("{kv}: expected key=value")) };
        match k.trim() {
            "cols" | "col" => g.cols = Some(parse_ranges(v, max_cols).ok_or(format!("bad columns {v}"))?),
            "phase" => g.phase = v.trim().parse().map_err(|_| format!("bad phase {v}"))?,
            "per-group" | "per_group" | "groups" => g.per_group = matches!(v.trim(), "1" | "true" | "yes" | "on"),
            k => return Err(format!("unknown key {k}")),
        }
    }
    Ok(g)
}

/// `--siren-grid-layout`: `auto`, `flip`, `front`, `hide-unused`, or
/// `order=1,3,5|2,4,6;names=Driver,Passenger[;flip=1]` (`|` = spacer).
pub fn parse_layout(spec: &str, cur: &GridLayout) -> Result<GridLayout, String> {
    let mut l = cur.clone();
    for item in spec.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let (k, v) = item.split_once('=').unwrap_or((item, ""));
        match k.trim() {
            "auto" => {
                l.order.clear();
                l.groups.clear();
            }
            "flip" | "front" => l.flip = v.is_empty() || matches!(v.trim(), "1" | "true" | "yes" | "on"),
            "back" | "rear" => l.flip = false,
            "hide-unused" => l.hide_unused = v.is_empty() || matches!(v.trim(), "1" | "true" | "yes" | "on"),
            "order" => {
                let mut o = Vec::new();
                for (k, span) in v.split('|').enumerate() {
                    if k > 0 {
                        o.push(0);
                    }
                    for n in span.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        o.push(n.parse::<u32>().map_err(|_| format!("bad siren number {n}"))?);
                    }
                }
                l.order = o;
            }
            "names" | "groups" => l.groups = v.split(',').map(|s| s.trim().to_string()).collect(),
            k => return Err(format!("unknown layout key {k}")),
        }
    }
    Ok(l)
}

/// `--siren-facing "15-18=rear;1-2=front;3=-45"`: visual columns -> direction (8-way name:
/// front, front-left, left, rear-left, rear, rear-right, right, front-right; or degrees).
pub fn parse_facing(spec: &str, max_cols: usize) -> Result<Vec<(Vec<usize>, f32)>, String> {
    let mut out = Vec::new();
    for item in spec.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((cols, d)) = item.split_once('=') else { return Err(format!("{item}: expected COLS=direction")) };
        let cols = parse_ranges(cols, max_cols).ok_or(format!("{item}: bad columns"))?;
        let d = d.trim().to_ascii_lowercase();
        let deg = match d.parse::<f32>() {
            Ok(v) => v,
            Err(_) => DIRECTIONS.iter().find(|x| x.1.to_ascii_lowercase().split(' ').next() == Some(d.as_str())).map(|x| x.2).ok_or(format!("{item}: unknown direction {d}"))?,
        };
        out.push((cols, deg));
    }
    Ok(out)
}

/// `--siren-row n=12,y=1.9,z=-0.3,width=1.2[,x=0][,segments=3][,gap=0.12]` -> lateral offsets
/// (vehicle left positive, centred on `x`), `y`/`z` as given (or keywords resolved by the app).
#[derive(Clone, Debug, PartialEq)]
pub struct RowSpec {
    pub n: usize,
    pub x: f32,
    pub y: String,
    pub z: String,
    pub width: f32,
    pub segments: usize,
    pub gap: f32,
}

pub fn parse_row(spec: &str) -> Result<RowSpec, String> {
    let mut r = RowSpec { n: 0, x: 0.0, y: "roof".into(), z: "0".into(), width: 1.0, segments: 1, gap: 0.0 };
    for kv in spec.split(',') {
        let Some((k, v)) = kv.split_once('=') else { return Err(format!("{kv}: expected key=value")) };
        let f = || v.trim().parse::<f32>().map_err(|_| format!("bad number {v}"));
        match k.trim() {
            "n" => r.n = v.trim().parse().map_err(|_| format!("bad n {v}"))?,
            "x" => r.x = f()?,
            "y" => r.y = v.trim().to_string(),
            "z" => r.z = v.trim().to_string(),
            "width" | "w" => r.width = f()?,
            "segments" | "seg" => r.segments = v.trim().parse().map_err(|_| format!("bad segments {v}"))?,
            "gap" => r.gap = f()?,
            k => return Err(format!("unknown key {k}")),
        }
    }
    if r.n == 0 || r.n > 32 {
        return Err("n must be 1..32".into());
    }
    Ok(r)
}

/// Lateral positions (left first) of a row of `n` lights over `width`, split into `segments`
/// separated by `gap` (each segment spaced evenly).
pub fn row_laterals(r: &RowSpec) -> Vec<f32> {
    if r.n == 1 {
        return vec![r.x];
    }
    let segs = r.segments.clamp(1, r.n);
    // width = (n - 1) x pitch + (segments - 1) x extra gap
    let pitch = ((r.width - r.gap * (segs - 1) as f32) / (r.n - 1) as f32).max(0.0);
    // lights per segment as even as possible (left segments take the remainder)
    let counts: Vec<usize> = (0..segs).map(|k| r.n / segs + usize::from(k < r.n % segs)).collect();
    let mut out = Vec::with_capacity(r.n);
    let mut pos = r.x + r.width * 0.5;
    for (k, c) in counts.iter().enumerate() {
        for i in 0..*c {
            if !out.is_empty() {
                pos -= pitch + if i == 0 && k > 0 { r.gap } else { 0.0 };
            }
            out.push(pos);
        }
    }
    out
}

// ------------------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::siren_tools::Issue;

    fn bp(n: u32, l: f32, f: f32, u: f32) -> BonePos {
        BonePos { number: n, lateral: l, front: f, up: u }
    }

    #[test]
    fn auto_layout_orders_left_to_right_and_clusters() {
        // roof bar (up 1.9, front 0): 6 lights, driver side +lateral, with a centre gap;
        // grille pair (front 2.3, up 0.8); rear deck pair (front -2.2, up 1.2); siren 11 no bone.
        let bones = vec![
            bp(1, 0.6, 0.0, 1.9),
            bp(2, -0.6, 0.0, 1.9),
            bp(3, 0.45, 0.0, 1.9),
            bp(4, -0.45, 0.0, 1.9),
            bp(5, 0.05, 0.0, 1.9),
            bp(6, -0.05, 0.0, 1.9),
            bp(7, 0.3, 2.3, 0.8),
            bp(8, -0.3, 2.3, 0.8),
            bp(9, 0.4, -2.2, 1.2),
            bp(10, -0.4, -2.2, 1.2),
        ];
        let ext = Extent { lateral: (-1.0, 1.0), front: (-2.4, 2.4), up: (0.0, 1.95) };
        let v = auto_layout(&bones, 11, Some(ext));
        let order: Vec<i32> = v.slots.iter().map(|s| if let Slot::Siren(r) = s { *r as i32 + 1 } else { 0 }).collect();
        // front cluster first, then the roof bar (driver | centre | passenger), rear, no bone
        assert_eq!(order, vec![7, 8, 0, 1, 3, 0, 5, 6, 0, 4, 2, 0, 9, 10, 0, 11]);
        assert_eq!(v.groups, vec!["Front", "Lightbar · driver", "Lightbar · centre", "Lightbar · passenger", "Rear", "No bone"]);
        assert_eq!(v.columns().len(), 11);
        assert_eq!(v.column_groups(), vec![0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5]);
        // the auto layout never renumbers: every row exactly once
        let mut c = v.columns();
        c.sort();
        assert_eq!(c, (0..11).collect::<Vec<_>>());
    }

    #[test]
    fn small_cluster_not_split_and_extent_fallback() {
        let v = auto_layout(&[bp(2, -0.5, 0.0, 1.0), bp(1, 0.5, 0.0, 1.0), bp(3, 0.0, 0.0, 1.0)], 3, None);
        assert_eq!(v.columns(), vec![0, 2, 1]);
        assert_eq!(v.groups.len(), 1);
        assert!(v.slots.iter().all(|s| *s != Slot::Spacer));
    }

    #[test]
    fn layout_roundtrip_resolve_flip_and_edits() {
        let auto = auto_layout(&[bp(1, 0.5, 0.0, 1.0), bp(2, -0.5, 0.0, 1.0)], 4, None);
        // stored order with a spacer + names; row 4 missing -> appended; 9 invalid -> dropped
        let l = GridLayout { order: vec![2, 0, 1, 9, 0, 0], groups: vec!["A".into(), "B".into()], flip: false, hide_unused: false };
        let back = GridLayout::parse(Some(&l.to_json()));
        assert_eq!(back, l);
        assert_eq!(GridLayout::parse(None), GridLayout::default());
        assert!(GridLayout::parse(Some("not json")).is_auto());
        let v = resolve(&l, 4, &auto, &[]);
        // rows 3, 4 have no bone: they keep their own trailing group
        assert_eq!(v.slots, vec![Slot::Siren(1), Slot::Spacer, Slot::Siren(0), Slot::Spacer, Slot::Siren(2), Slot::Siren(3)]);
        assert_eq!(v.groups, vec!["A", "B", "No bone"]);
        // a row WITH a bone missing from the order joins the last group
        let auto3 = auto_layout(&[bp(1, 0.5, 0.0, 1.0), bp(2, -0.5, 0.0, 1.0), bp(3, 0.0, 0.0, 1.0)], 3, None);
        let v3 = resolve(&GridLayout { order: vec![1, 0, 2], ..Default::default() }, 3, &auto3, &[]);
        assert_eq!(v3.slots, vec![Slot::Siren(0), Slot::Spacer, Slot::Siren(1), Slot::Siren(2)]);
        // flip mirrors the visual order, to_order un-mirrors
        let lf = GridLayout { flip: true, ..l.clone() };
        let vf = resolve(&lf, 4, &auto, &[]);
        assert_eq!(vf.columns(), vec![3, 2, 0, 1]);
        assert_eq!(vf.groups, vec!["No bone", "B", "A"]);
        assert_eq!(vf.to_order(true).0, vec![2, 0, 1, 0, 3, 4]);
        // hidden rows removed, an emptied span collapses with its name
        let vh = resolve(&l, 4, &auto, &[1]);
        assert_eq!(vh.slots, vec![Slot::Siren(0), Slot::Spacer, Slot::Siren(2), Slot::Siren(3)]);
        assert_eq!(vh.groups, vec!["B", "No bone"]);
        // edits
        let mut e = v.clone();
        move_slot(&mut e, 0, 5);
        assert_eq!(e.columns(), vec![0, 2, 1, 3]);
        let mut s = v.clone();
        insert_spacer(&mut s, 5);
        assert_eq!(s.slots, vec![Slot::Siren(1), Slot::Spacer, Slot::Siren(0), Slot::Spacer, Slot::Siren(2), Slot::Spacer, Slot::Siren(3)]);
        assert_eq!(s.groups, vec!["A", "B", "No bone", ""]);
        remove_spacer(&mut s, 1);
        assert_eq!(s.slots, vec![Slot::Siren(1), Slot::Siren(0), Slot::Spacer, Slot::Siren(2), Slot::Spacer, Slot::Siren(3)]);
        assert_eq!(s.groups, vec!["A", "No bone", ""]);
        // parse_layout
        let p = parse_layout("order=1,3|2,4;names=L,R;flip=1", &GridLayout::default()).unwrap();
        assert_eq!(p.order, vec![1, 3, 0, 2, 4]);
        assert_eq!(p.groups, vec!["L", "R"]);
        assert!(p.flip);
        assert!(parse_layout("auto", &p).unwrap().is_auto());
        assert!(parse_layout("bogus=1", &p).is_err());
    }

    #[test]
    fn paint_ops() {
        let mut p = vec![0u32; 4];
        let r = CellRect::new((2, 3), (1, 0)); // normalised
        assert_eq!((r.c0, r.c1, r.s0, r.s1), (1, 2, 0, 3));
        assert_eq!(rect_op(&mut p, r, RectOp::Fill), vec![1, 2]);
        assert_eq!(p[1], 0xF000_0000);
        rect_op(&mut p, CellRect::new((1, 2), (1, 5)), RectOp::Invert);
        assert_eq!(p[1], 0xCC00_0000);
        // shift down inside steps 0..=7 wraps inside the range
        let mut q = vec![carcols::seq_from_bits("10000001").unwrap()];
        rect_op(&mut q, CellRect::new((0, 0), (0, 7)), RectOp::ShiftDown);
        assert_eq!(carcols::seq_to_bits(q[0]), format!("11{}", "0".repeat(30)));
        rect_op(&mut q, CellRect::new((0, 0), (0, 7)), RectOp::ShiftUp);
        assert_eq!(q[0], carcols::seq_from_bits("10000001").unwrap());
        // mirror columns 0..=3 inside steps 0..=1
        let mut m = vec![0xC000_0000, 0, 0x4000_0000, 0x0000_0001];
        rect_op(&mut m, CellRect::new((0, 0), (3, 1)), RectOp::Mirror);
        assert_eq!(m, vec![0, 0x4000_0000, 0, 0xC000_0001]);
        // clear
        rect_op(&mut m, CellRect::new((0, 0), (3, 31)), RectOp::Clear);
        assert!(m.iter().all(|&x| x == 0));
        // copy / paste a block, clipped at the edges
        let src = vec![carcols::seq_from_bits("0110").unwrap(), carcols::seq_from_bits("0011").unwrap()];
        let b = copy_block(&src, CellRect::new((0, 1), (1, 3)));
        assert_eq!((b.w, b.h), (2, 3));
        assert_eq!(b.cols[0], carcols::seq_from_bits("110").unwrap());
        let mut dst = vec![0u32; 3];
        assert_eq!(paste_block(&mut dst, 2, 30, &b), vec![2]); // only one column fits, 2 steps
        assert_eq!(dst[2], 0b11);
        assert_eq!(step_mask(0, 1), 0xC000_0000);
    }

    #[test]
    fn one_colour_rule() {
        let mut r = SirenLight { color: 0xFFFF_0A0A, ..Default::default() };
        r.flashiness.sequencer = 0;
        // empty column: just set the colour
        assert_eq!(check_colour(&r, PALETTE[1].argb), ColourCheck::SetEmpty);
        r.flashiness.sequencer = 0xF000_0000;
        // vanilla red variant counts as red: no prompt
        assert_eq!(check_colour(&r, PALETTE[0].argb), ColourCheck::Same);
        assert_eq!(check_colour(&r, PALETTE[1].argb), ColourCheck::NeedsRecolour);
        assert_eq!(colour_class(0xFF00_0AFF), Some(1));
        assert_eq!(colour_class(0xFFE1_1900), Some(0));
        assert_eq!(colour_class(0xFFFF_8000), Some(2));
        assert_eq!(colour_class(0xFFFA_EDBB), Some(3));
        assert_eq!(colour_class(0xFF00_E83A), Some(4));
        assert_eq!(colour_class(0xFF9A_30FF), Some(5));
        assert_eq!(colour_class(0x0000_0000), None);
        for (k, p) in PALETTE.iter().enumerate() {
            assert_eq!(colour_class(p.argb), Some(k), "{}", p.key);
        }
        // split hook is not implemented yet
        assert!(split_multicolour_column(&r, &[]).is_none());
        // pattern access: rotators keep their pattern in rotation, steady lights become flashers
        let mut rot = SirenLight { flash: false, rotate: true, ..Default::default() };
        set_pattern(&mut rot, 7);
        assert_eq!((rot.rotation.sequencer, rot.flashiness.sequencer, rot.flash), (7, 0, false));
        let mut steady = SirenLight { flash: false, rotate: false, ..Default::default() };
        assert_eq!(shown_bits(&steady), u32::MAX);
        set_pattern(&mut steady, 5);
        assert!(steady.flash);
        assert_eq!(pattern(&steady), 5);
    }

    fn bits(v: u32) -> String {
        carcols::seq_to_bits(v)
    }

    #[test]
    fn generators() {
        let w = gen_columns(Gen::WigWag, 3, 4);
        assert_eq!(bits(w[0]), "11110000".repeat(4));
        assert_eq!(w[1], w[0]); // odd centre goes with the left half
        assert_eq!(bits(w[2]), "00001111".repeat(4));
        let a = gen_columns(Gen::Alternate, 4, 2);
        assert_eq!(bits(a[0]), "1100".repeat(8));
        assert_eq!(bits(a[1]), "0011".repeat(8));
        assert_eq!(a[2], a[0]);
        let d = gen_columns(Gen::DoubleFlash, 2, 4);
        assert_eq!(bits(d[0]), "10100000".repeat(4));
        assert_eq!(bits(d[1]), "00001010".repeat(4));
        let t = gen_columns(Gen::TripleFlash, 2, 4);
        assert_eq!(bits(t[0]), "1010100000000000".repeat(2));
        assert_eq!(bits(t[1]), "0000000010101000".repeat(2));
        let q = gen_columns(Gen::QuadFlash, 2, 4);
        assert_eq!(bits(q[0]), "1010101000000000".repeat(2));
        assert_eq!(bits(gen_columns(Gen::Strobe, 1, 4)[0]), "10".repeat(16));
        assert_eq!(gen_columns(Gen::Steady, 2, 4), vec![u32::MAX; 2]);
        // chase: 4 columns, cycle 8 -> each column 2 steps, left -> right
        let c = gen_columns(Gen::ChaseRight, 4, 4);
        assert_eq!(bits(c[0]), "11000000".repeat(4));
        assert_eq!(bits(c[3]), "00000011".repeat(4));
        let cl = gen_columns(Gen::ChaseLeft, 4, 4);
        assert_eq!(cl[0], c[3]);
        // chase: exactly one column lit per step, every column lit at least once
        for n in 1..=16 {
            let c = gen_columns(Gen::ChaseRight, n, 4);
            for s in 0..32 {
                assert_eq!(c.iter().filter(|&&x| carcols::seq_bit(x, s)).count(), 1, "n={n} s={s}");
            }
            assert!(c.iter().all(|&x| x != 0));
        }
        // traffic advisor ◀ on 6 columns: cycle 8, build 6, off 2; rightmost lights first
        let ta = gen_columns(Gen::ArrowLeft, 6, 4);
        assert_eq!(bits(ta[5]), "11111100".repeat(4));
        assert_eq!(bits(ta[0]), "00000100".repeat(4));
        let tr = gen_columns(Gen::ArrowRight, 6, 4);
        assert_eq!(tr[0], ta[5]);
        // centre out on 6: ranks 2 1 0 0 1 2
        let co = gen_columns(Gen::ArrowCentreOut, 6, 4);
        assert_eq!(co[2], co[3]);
        assert_eq!(co[0], co[5]);
        assert_eq!(bits(co[2]), "11111100".repeat(4));
        assert_eq!(bits(co[0]), "00000100".repeat(4));
        // per group: wig-wag inside each of two groups
        let g = generate(Gen::WigWag, &[0, 0, 1, 1], true, 4);
        assert_eq!(g[0], g[2]);
        assert_eq!(g[1], g[3]);
        assert_ne!(g[0], g[1]);
        let all = generate(Gen::WigWag, &[0, 0, 1, 1], false, 4);
        assert_eq!(all[0], all[1]);
        // every generator by key
        for (gen, key, _, _) in GENERATORS {
            assert_eq!(gen_by_key(key), Some(gen));
        }
        assert_eq!(gen_by_key("traffic_left"), Some(Gen::ArrowLeft));
        assert_eq!(gen_by_key("nope"), None);
    }

    #[test]
    fn directions() {
        assert_eq!(nearest_direction(0.0), (0, true));
        assert_eq!(nearest_direction(std::f32::consts::FRAC_PI_2), (2, true));
        assert_eq!(nearest_direction(-std::f32::consts::FRAC_PI_2), (6, true));
        assert_eq!(nearest_direction(std::f32::consts::PI), (4, true));
        assert_eq!(nearest_direction(-std::f32::consts::PI), (4, true));
        assert_eq!(nearest_direction(0.3), (0, false)); // ~17 deg: nearest front, approximate
        let mut r = SirenLight::default();
        set_facing(&mut r, 1.0);
        assert_eq!((r.flashiness.delta, facing(&r)), (1.0, 1.0));
        let mut rot = SirenLight { flash: false, rotate: true, ..Default::default() };
        set_facing(&mut rot, -1.0);
        assert_eq!((rot.rotation.delta, rot.flashiness.delta), (-1.0, 0.0));
    }

    #[test]
    fn attention_checks() {
        let mut rows = vec![SirenLight::default(); 4];
        rows[0].flashiness.sequencer = 0xF000_0000; // bone 1, fine
        rows[1].flashiness.sequencer = 0; // bone 2, empty
        rows[2].flashiness.sequencer = 0xFF; // no bone 3, pattern
        rows[3].flashiness.sequencer = 0; // no bone, empty -> unused, fine
        let a = attention(&rows, &[1, 2], 20, &[]);
        assert_eq!(a.rows.keys().copied().collect::<Vec<_>>(), vec![1, 2]);
        assert!(a.rows[&1][0].contains("empty pattern"));
        assert!(a.rows[&2][0].contains("no bone siren3"));
        assert_eq!(a.headline(), "2 sirens need attention");
        assert!(unused(&rows[3], false));
        // numbering issues from siren_tools
        let is = vec![Issue::Duplicate(1, vec![3, 4]), Issue::TooMany { count: 21, limit: 20 }, Issue::Gap(3)];
        let b = attention(&rows[..2], &[1, 2], 1, &is);
        assert!(b.rows[&0].iter().any(|t| t.contains("used by 2 bones")));
        assert!(b.rows[&1].iter().any(|t| t.contains("over the siren limit")));
        assert_eq!(b.global.len(), 1);
        rows[1].flashiness.sequencer = 1;
        let ok = attention(&rows[..2], &[1, 2], 20, &[]);
        assert!(ok.ready());
        assert_eq!(ok.headline(), "Ready to export");
    }

    #[test]
    fn cli_specs() {
        assert_eq!(parse_ranges("1-4+7", 20), Some(vec![1, 2, 3, 4, 7]));
        assert_eq!(parse_ranges("all", 3), Some(vec![1, 2, 3]));
        assert_eq!(parse_ranges("30-40", 32), Some(vec![30, 31, 32]));
        assert_eq!(parse_ranges("0", 5), None);
        assert_eq!(parse_ranges("x", 5), None);
        let p = parse_paint("col=3,steps=1-4;col=4,steps=5-8,color=blue", 20).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].cols, vec![3]);
        assert_eq!(p[0].steps, vec![1, 2, 3, 4]);
        assert_eq!(p[1].brush, Some(Some(PALETTE[1].argb)));
        assert!(parse_paint("siren=2,steps=all,color=erase", 20).unwrap()[0].by_siren);
        assert_eq!(parse_paint("siren=2,steps=all,color=erase", 20).unwrap()[0].brush, Some(None));
        assert!(parse_paint("col=1", 20).is_err());
        assert!(parse_paint("col=1,steps=1,foo=2", 20).is_err());
        assert_eq!(parse_brush("2"), Some(Some(PALETTE[1].argb)));
        assert_eq!(parse_brush("orange"), Some(Some(PALETTE[2].argb)));
        assert_eq!(parse_brush("0xFF112233"), Some(Some(0xFF11_2233)));
        assert_eq!(parse_brush("e"), Some(None));
        let g = parse_generate("wigwag,cols=1-6,phase=2,per-group=1", 20).unwrap();
        assert_eq!((g.gen, g.cols.clone(), g.phase, g.per_group), (Gen::WigWag, Some(vec![1, 2, 3, 4, 5, 6]), 2, true));
        assert_eq!(parse_generate("ta-out", 20).unwrap().gen, Gen::ArrowCentreOut);
        assert!(parse_generate("nope", 20).is_err());
        let r = parse_row("n=12,y=roof,z=-0.2,width=1.2,segments=3,gap=0.1").unwrap();
        assert_eq!((r.n, r.segments, r.y.as_str()), (12, 3, "roof"));
        let l = row_laterals(&r);
        assert_eq!(l.len(), 12);
        assert!(l.windows(2).all(|w| w[0] > w[1]), "left first: {l:?}");
        assert!((l[0] + l[11]).abs() < 1e-4, "centred: {l:?}");
        assert!((l[0] - l[11] - 1.2).abs() < 1e-3, "spans the width: {l:?}");
        // the segment gaps are larger than the in-segment pitch
        let d: Vec<f32> = l.windows(2).map(|w| w[0] - w[1]).collect();
        assert!(d[3] > d[0] * 1.5 && d[7] > d[0] * 1.5, "{d:?}");
        assert!(parse_row("n=0").is_err());
        let f = parse_facing("15-16=rear;1=front-left;2=-90", 20).unwrap();
        assert_eq!(f, vec![(vec![15, 16], 180.0), (vec![1], 45.0), (vec![2], -90.0)]);
        assert!(parse_facing("1=up", 20).is_err());
    }
}
