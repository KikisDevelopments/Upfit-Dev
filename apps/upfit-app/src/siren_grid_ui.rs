//! Siren pattern tab: the full-size paint grid. Columns = sirens in physical order
//! (as seen from behind the car, driver side left), rows = the 32 sequencer steps (top = step 1),
//! a glowing lamp strip driven by the existing playback clock, spacers + group labels, a colour
//! palette brush, generators, rectangle tools, focus mode and an export-readiness line.
//!
//! Everything is a view over `upfit.carcols.sirens`: each edit is `lighting_panel::set_sirens`
//! (a `SetSceneProp` through `State::apply_edit` -> undo stack + project journal); a paint stroke
//! merges into ONE undo step. The view layout (order / spacers / group names / flip / hide
//! unused) is the `upfit.siren_grid.layout` property (same journaled path). Pure logic lives in
//! `siren_grid.rs`.

use std::collections::BTreeSet;

use eframe::egui::{self, Color32, CornerRadius, FontId, Key, Modifiers, PointerButton, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use glam::Vec3;
use upfit_meta::carcols::{self, SirenSetting};
use upfit_scene::edit::SceneEdit;

use crate::app::State;
use crate::lighting_panel as lp;
use crate::siren_grid::{self as g, CellRect, Gen, GridLayout, RectOp, Slot, View};
use crate::siren_tools;
use crate::theme::{ACCENT, ACCENT_DIM, BG, BG_INPUT, BG_RAISED, BORDER, TEXT, TEXT_DIM, TEXT_FAINT};

#[allow(non_snake_case)]

fn WARN() -> Color32 {
    if crate::theme::depth() {
        return crate::theme::ORANGE();
    }
    crate::theme::fit(Color32::from_rgb(0xF5, 0xB3, 0x3C))

}
#[allow(non_snake_case)]
fn RED() -> Color32 {
    crate::theme::error_or(Color32::from_rgb(0xE5, 0x48, 0x4D))
}
#[allow(non_snake_case)]
fn CELL_OFF() -> Color32 {
    if crate::theme::depth() {
        return crate::theme::STEP_OFF();
    }
    crate::theme::fit(Color32::from_rgb(0x0B, 0x0C, 0x0E))
}
#[allow(non_snake_case)]
fn CANVAS() -> Color32 {
    crate::theme::INK()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brush {
    /// Index into `siren_grid::PALETTE` (keys 1..6).
    Colour(usize),
    /// Key 7: the custom colour.
    Custom,
    /// E / 0.
    Erase,
}

/// Pending "Recolour column / Cancel" choice (one-colour rule).
#[derive(Clone, Debug)]
pub struct Prompt {
    pub row: usize,
    pub argb: u32,
    /// Steps the user tried to light (applied on Recolour).
    pub steps: BTreeSet<usize>,
    pub anchor: Pos2,
}

#[derive(Clone, Debug)]
enum Drag {
    Paint { on: bool, last: (usize, usize) },
    Select { anchor: (usize, usize) },
    Rows { anchor: usize },
    Reorder { from: usize },
}

/// Something the canvas wants done after drawing (needs `&mut State` + the frame's context).
enum Act {
    SelectCols(Vec<usize>, bool),
    Paint(Vec<(usize, usize)>, bool),
    Layout(View),
    Rows(Vec<(usize, Box<dyn Fn(&mut carcols::SirenLight)>)>, String, Option<String>),
    Rename(usize, Pos2),
}

pub struct GridUi {
    pub brush: Brush,
    pub custom: u32,
    /// Focus mode: the grid fills the window (Tab / Esc).
    pub focus: bool,
    /// The grid has keyboard focus (last click was inside it).
    pub kb: bool,
    /// Cursor (visual column, step).
    pub cursor: (usize, usize),
    pub rect: Option<CellRect>,
    drag: Option<Drag>,
    stroke: u64,
    pub clip: Option<g::Block>,
    pub prompt: Option<Prompt>,
    hover_gen: Option<Gen>,
    pub per_group: bool,
    pub phase: usize,
    /// Scene selection last mirrored into the column selection.
    last_selected: Option<Option<usize>>,
    rename: Option<(usize, String, Pos2)>,
    /// Drawn this frame / last frame (keyboard routing).
    pub shown: bool,
    pub shown_prev: bool,
    grid_rect: Rect,
    /// Last frame's cell geometry (scripted input + tests): column centres, header centre y,
    /// first cell row y, row height.
    pub probe: Option<Probe>,
    /// `--siren-grid-script` items not yet expanded, and the expanded per-frame input events.
    pub script: std::collections::VecDeque<String>,
    frames: std::collections::VecDeque<Vec<egui::Event>>,
    /// Lines for the app log (script dumps).
    pub script_log: Vec<String>,
    /// Tab pressed while the grid is on screen (taken out of the raw input, see `script_input`).
    tab_pending: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub col_x: Vec<f32>,
    pub head_y: f32,
    pub cells_y: f32,
    pub row_h: f32,
}

impl Default for GridUi {
    fn default() -> Self {
        GridUi {
            brush: Brush::Colour(0),
            custom: 0xFFFF_FFFF,
            focus: false,
            kb: false,
            cursor: (0, 0),
            rect: None,
            drag: None,
            stroke: 0,
            clip: None,
            prompt: None,
            hover_gen: None,
            per_group: false,
            phase: 4,
            last_selected: None,
            rename: None,
            shown: false,
            shown_prev: false,
            grid_rect: Rect::NOTHING,
            probe: None,
            script: Default::default(),
            frames: Default::default(),
            script_log: vec![],
            tab_pending: false,
        }
    }
}

impl GridUi {
    pub fn brush_argb(&self) -> Option<u32> {
        match self.brush {
            Brush::Colour(k) => Some(g::PALETTE[k].argb),
            Brush::Custom => Some(self.custom),
            Brush::Erase => None,
        }
    }
}

fn c32(argb: u32) -> Color32 {
    Color32::from_rgb((argb >> 16) as u8, (argb >> 8) as u8, argb as u8)
}

fn colour_name(argb: u32) -> String {
    match g::colour_class(argb) {
        Some(k) => g::PALETTE[k].label.to_string(),
        None => carcols::fmt_color(argb),
    }
}

// ------------------------------------------------------------------------------ frame context

/// Everything the grid needs this frame (owned: the UI then mutates `State`).
pub struct Ctx {
    pub s: SirenSetting,
    pub limit: usize,
    pub layout: GridLayout,
    pub view: View,
    /// Siren rows in visual order.
    pub cols: Vec<usize>,
    pub col_groups: Vec<usize>,
    /// Visual slot index of each visual column.
    pub col_slot: Vec<usize>,
    /// Bone node per row (canonical `sirenN`).
    pub bone: Vec<Option<usize>>,
    pub attention: g::Attention,
    pub step: usize,
    pub t: f32,
}

impl Ctx {
    pub fn vis_col_of_row(&self, row: usize) -> Option<usize> {
        self.cols.iter().position(|&r| r == row)
    }
    pub fn patterns(&self) -> Vec<u32> {
        self.cols.iter().map(|&r| g::shown_bits(&self.s.sirens[r])).collect()
    }
}

/// Vehicle-axis bone positions + extent from the document / scene bounds.
fn bone_positions(st: &State) -> (Vec<g::BonePos>, Option<g::Extent>, Vec<(u32, usize)>) {
    let Some(scene) = st.scene.as_ref() else { return (vec![], None, vec![]) };
    let Some(d) = scene.doc.as_ref() else { return (vec![], None, vec![]) };
    let (left, front) = siren_tools::axes(d.space);
    let up = Vec3::Y;
    let bones: Vec<siren_tools::SirenBone> = siren_tools::siren_bones(d).into_iter().filter(|b| b.canonical).collect();
    let pos = bones.iter().map(|b| g::BonePos { number: b.number, lateral: b.pos.dot(left), front: b.pos.dot(front), up: b.pos.dot(up) }).collect();
    let (mn, mx) = (scene.min, scene.max);
    let mut e = g::Extent { lateral: (f32::MAX, f32::MIN), front: (f32::MAX, f32::MIN), up: (f32::MAX, f32::MIN) };
    for i in 0..8 {
        let p = Vec3::new(if i & 1 == 0 { mn.x } else { mx.x }, if i & 2 == 0 { mn.y } else { mx.y }, if i & 4 == 0 { mn.z } else { mx.z });
        let (l, f, u) = (p.dot(left), p.dot(front), p.dot(up));
        e.lateral = (e.lateral.0.min(l), e.lateral.1.max(l));
        e.front = (e.front.0.min(f), e.front.1.max(f));
        e.up = (e.up.0.min(u), e.up.1.max(u));
    }
    let nodes = bones.iter().map(|b| (b.number, b.node)).collect();
    (pos, (mx.x > mn.x).then_some(e), nodes)
}

pub fn context(st: &mut State) -> Option<Ctx> {
    let s = lp::sirens(st)?;
    let d = st.scene.as_ref()?.doc.as_ref()?;
    let limit = siren_tools::siren_limit(d);
    let layout = GridLayout::parse(d.prop(g::LAYOUT_PROP));
    let issues = siren_tools::issues(d);
    let (pos, ext, nodes) = bone_positions(st);
    let rows = s.sirens.len();
    let bone: Vec<Option<usize>> = (0..rows).map(|r| nodes.iter().find(|(n, _)| *n as usize == r + 1).map(|x| x.1)).collect();
    let auto = g::auto_layout(&pos, rows, ext);
    let hidden: Vec<usize> = if layout.hide_unused { (0..rows).filter(|&r| g::unused(&s.sirens[r], bone[r].is_some())).collect() } else { vec![] };
    let view = g::resolve(&layout, rows, &auto, &hidden);
    let cols = view.columns();
    let col_groups = view.column_groups();
    let col_slot = view.slots.iter().enumerate().filter(|(_, s)| matches!(s, Slot::Siren(_))).map(|(i, _)| i).collect();
    let numbers: Vec<u32> = nodes.iter().map(|x| x.0).collect();
    let attention = g::attention(&s.sirens, &numbers, limit, &issues);
    let t = st.lighting.time;
    let (step, _) = carcols::step_at(t, s.sequencer_bpm, s.time_multiplier);
    Some(Ctx { s, limit, layout, view, cols, col_groups, col_slot, bone, attention, step, t })
}

// ------------------------------------------------------------------------------ edits

fn set_prop(st: &mut State, key: &str, to: Option<String>, merge: Option<String>) -> bool {
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return false };
    let from = d.prop(key).map(str::to_string);
    if from == to {
        return false;
    }
    st.apply_edit(SceneEdit::SetSceneProp { key: key.into(), from, to }, merge)
}

fn store_layout(st: &mut State, cx: &Ctx, v: &View) {
    let (order, groups) = v.to_order(cx.layout.flip);
    let l = GridLayout { order, groups, flip: cx.layout.flip, hide_unused: cx.layout.hide_unused };
    set_prop(st, g::LAYOUT_PROP, Some(l.to_json()), None);
}

pub fn set_layout(st: &mut State, l: &GridLayout) -> bool {
    set_prop(st, g::LAYOUT_PROP, Some(l.to_json()), None)
}

/// Paint `cells` (visual column, step) on/off with the brush. Columns that would need another
/// colour raise the Recolour prompt instead (first one only); everything else is applied.
fn paint(st: &mut State, cx: &Ctx, cells: &[(usize, usize)], on: bool, merge: Option<String>, anchor: Pos2) -> bool {
    let argb = st.lighting.grid.brush_argb();
    let on = on && argb.is_some();
    let mut s = cx.s.clone();
    let mut blocked: Option<(usize, BTreeSet<usize>)> = None;
    for &(c, step) in cells {
        let Some(&row) = cx.cols.get(c) else { continue };
        let r = &mut s.sirens[row];
        if on {
            let a = argb.unwrap();
            match g::check_colour(r, a) {
                g::ColourCheck::Same => {}
                g::ColourCheck::SetEmpty => r.color = a | 0xFF00_0000,
                g::ColourCheck::NeedsRecolour => {
                    // HOOK (open item): a multi-colour column would become stacked sirens here;
                    // `split_multicolour_column` returns None in batch 35 -> ask instead.
                    if g::split_multicolour_column(r, &[(r.color, g::pattern(r)), (a, 1 << (31 - step))]).is_some() {
                        continue;
                    }
                    match &mut blocked {
                        None => blocked = Some((row, [step].into())),
                        Some((br, st)) if *br == row => {
                            st.insert(step);
                        }
                        _ => {}
                    }
                    continue;
                }
            }
        }
        let p = g::shown_bits(r);
        let n = carcols::seq_set(p, step, on);
        if n != p || (!r.flash && !r.rotate) {
            g::set_pattern(r, n);
        }
    }
    if let Some((row, steps)) = blocked {
        let gu = &mut st.lighting.grid;
        match &mut gu.prompt {
            Some(p) if p.row == row => p.steps.extend(steps),
            None => gu.prompt = Some(Prompt { row, argb: argb.unwrap_or(0), steps, anchor }),
            _ => {}
        }
    }
    if s != cx.s {
        lp::set_sirens(st, &s, merge)
    } else {
        false
    }
}

/// Resolve the Recolour prompt: recolour the column and light the pending steps (one undo step).
pub fn recolour(st: &mut State, accept: bool) {
    let Some(p) = st.lighting.grid.prompt.take() else { return };
    if !accept {
        st.status = format!("Kept siren {} {} (carcols: one colour per siren)", p.row + 1, st.lighting.grid.brush_argb().map(|_| "unchanged").unwrap_or(""));
        return;
    }
    let Some(mut s) = lp::sirens(st) else { return };
    let Some(r) = s.sirens.get_mut(p.row) else { return };
    let old = r.color;
    r.color = p.argb | 0xFF00_0000;
    let mut q = g::shown_bits(r);
    for &k in &p.steps {
        q = carcols::seq_set(q, k, true);
    }
    g::set_pattern(r, q);
    if lp::set_sirens(st, &s, None) {
        st.status = format!("Recoloured siren {}: {} -> {} (whole column; one undo step)", p.row + 1, colour_name(old), colour_name(p.argb));
    }
}

/// Target columns of a tool: rectangle columns, else selected columns, else every column with
/// a bone (all columns when none has one). Visual indices.
fn targets(st: &State, cx: &Ctx) -> Vec<usize> {
    if let Some(r) = st.lighting.grid.rect {
        return (r.c0..=r.c1.min(cx.cols.len().saturating_sub(1))).collect();
    }
    let sel: Vec<usize> = (0..cx.cols.len()).filter(|&c| st.lighting.sel.contains(&cx.cols[c])).collect();
    if !sel.is_empty() {
        return sel;
    }
    let boned: Vec<usize> = (0..cx.cols.len()).filter(|&c| cx.bone[cx.cols[c]].is_some()).collect();
    if boned.is_empty() { (0..cx.cols.len()).collect() } else { boned }
}

/// Generator result for the target columns (visual index -> pattern), masked to the rectangle's
/// steps when a rectangle is selected.
fn gen_preview(st: &State, cx: &Ctx, gen: Gen) -> Vec<(usize, u32)> {
    let t = targets(st, cx);
    let groups: Vec<usize> = t.iter().map(|&c| cx.col_groups[c]).collect();
    let bits = g::generate(gen, &groups, st.lighting.grid.per_group, st.lighting.grid.phase);
    let mask = st.lighting.grid.rect.map(|r| r.mask()).unwrap_or(u32::MAX);
    t.into_iter()
        .zip(bits)
        .map(|(c, b)| {
            let old = g::shown_bits(&cx.s.sirens[cx.cols[c]]);
            (c, (old & !mask) | (b & mask))
        })
        .collect()
}

pub fn apply_generator(st: &mut State, cx: &Ctx, gen: Gen) -> usize {
    let res = gen_preview(st, cx, gen);
    let mut s = cx.s.clone();
    for &(c, b) in &res {
        g::set_pattern(&mut s.sirens[cx.cols[c]], b);
    }
    let name = g::GENERATORS.iter().find(|x| x.0 == gen).map(|x| x.2).unwrap_or("");
    if s != cx.s && lp::set_sirens(st, &s, None) {
        st.status = format!("{name} on {} column(s) (one undo step)", res.len());
    }
    res.len()
}

/// Rectangle (or selected columns) tool. Fill follows the one-colour rule like painting.
pub fn apply_rect(st: &mut State, cx: &Ctx, op: RectOp) {
    let r = st.lighting.grid.rect.or_else(|| {
        let t = targets(st, cx);
        Some(CellRect { c0: *t.first()?, c1: *t.last()?, s0: 0, s1: 31 })
    });
    let Some(r) = r else { return };
    if op == RectOp::Fill {
        let cells: Vec<(usize, usize)> = (r.c0..=r.c1).flat_map(|c| (r.s0..=r.s1).map(move |s| (c, s))).collect();
        paint(st, cx, &cells, true, None, Pos2::ZERO);
        return;
    }
    let mut pats = cx.patterns();
    let changed = g::rect_op(&mut pats, r, op);
    let mut s = cx.s.clone();
    for c in changed {
        g::set_pattern(&mut s.sirens[cx.cols[c]], pats[c]);
    }
    if op == RectOp::Mirror {
        // mirrored columns keep their own colour (one colour per siren)
    }
    if s != cx.s {
        lp::set_sirens(st, &s, None);
    }
}

fn copy(st: &mut State, cx: &Ctx) {
    if let Some(r) = st.lighting.grid.rect {
        let b = g::copy_block(&cx.patterns(), r);
        st.status = format!("Copied {}x{} cells", b.w, b.h);
        st.lighting.grid.clip = Some(b);
    }
}

fn paste(st: &mut State, cx: &Ctx) {
    let Some(b) = st.lighting.grid.clip.clone() else { return };
    let (c, s0) = st.lighting.grid.rect.map(|r| (r.c0, r.s0)).unwrap_or(st.lighting.grid.cursor);
    let mut pats = cx.patterns();
    let changed = g::paste_block(&mut pats, c, s0, &b);
    let mut s = cx.s.clone();
    for k in changed {
        g::set_pattern(&mut s.sirens[cx.cols[k]], pats[k]);
    }
    if s != cx.s && lp::set_sirens(st, &s, None) {
        st.lighting.grid.rect = Some(CellRect { c0: c, c1: (c + b.w - 1).min(cx.cols.len() - 1), s0, s1: (s0 + b.h - 1).min(31) });
        st.status = format!("Pasted {}x{} cells", b.w, b.h);
    }
}

/// Select visual columns (rows into `lighting.sel`); a single column with a bone also selects
/// the bone in the scene (tree + viewport).
fn select_cols(st: &mut State, cx: &Ctx, cols: &[usize], add: bool) {
    if !add {
        st.lighting.sel.clear();
    }
    for &c in cols {
        if let Some(&r) = cx.cols.get(c) {
            st.lighting.sel.insert(r);
        }
    }
    if let [c] = cols {
        if let Some(Some(n)) = cx.cols.get(*c).map(|&r| cx.bone[r]) {
            st.select(Some(n), true);
            st.lighting.grid.last_selected = Some(st.selected);
        }
    }
}

/// Scene selection -> column: a `sirenN` bone (or a node under one) selects column N.
fn sync_from_scene(st: &mut State, cx: &Ctx) {
    if st.lighting.grid.last_selected == Some(st.selected) {
        return;
    }
    st.lighting.grid.last_selected = Some(st.selected);
    let Some(mut k) = st.selected else { return };
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    loop {
        if let Some((n, true)) = d.nodes.get(k).and_then(|x| siren_tools::parse_siren(&x.name)) {
            let row = n as usize - 1;
            if row < cx.s.sirens.len() {
                st.lighting.sel = [row].into();
                if let Some(c) = cx.vis_col_of_row(row) {
                    st.lighting.grid.cursor.0 = c;
                }
            }
            return;
        }
        match d.nodes.get(k).and_then(|x| x.parent) {
            Some(p) => k = p,
            None => return,
        }
    }
}

// ------------------------------------------------------------------------------ painted bits

/// 8-way facing arrow (top view, front up). `flip` = view from the front (mirrored).
pub fn paint_arrow(p: &egui::Painter, c: Pos2, r: f32, delta: f32, flip: bool, col: Color32, rotator: bool) {
    let sx = if flip { 1.0 } else { -1.0 };
    let d = Vec2::new(sx * delta.sin(), -delta.cos());
    let tip = c + d * r;
    let tail = c - d * r * 0.8;
    let st = Stroke::new(1.6, col);
    p.line_segment([tail, tip], st);
    let n = Vec2::new(-d.y, d.x);
    p.line_segment([tip, tip - d * r * 0.55 + n * r * 0.45], st);
    p.line_segment([tip, tip - d * r * 0.55 - n * r * 0.45], st);
    if rotator {
        p.circle_stroke(c, r * 1.15, Stroke::new(1.0, col.gamma_multiply(0.5)));
    }
}

/// Clickable 8-way arrow button (inspector).
pub fn arrow_button(ui: &mut egui::Ui, delta_deg: f32, selected: bool, flip: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let bg = if selected { ACCENT_DIM() } else if resp.hovered() { crate::theme::fit(Color32::from_rgb(0x30, 0x33, 0x39)) } else { BG_INPUT() };
    ui.painter().rect_filled(rect, crate::theme::rad(4), bg);
    paint_arrow(ui.painter(), rect.center(), 6.5, delta_deg.to_radians(), flip, if selected { crate::theme::STRONG() } else { TEXT_DIM() }, false);
    resp
}

/// A glowing lamp (layered translucent discs = soft bloom). `max_r` caps the outer bloom ring
/// (the lamp band's half height + a hair) so the glow never covers the group labels above or
/// the column numbers below.
fn lamp(p: &egui::Painter, c: Pos2, r: f32, max_r: f32, col: Color32, lit: bool, dim: bool) {
    if lit {
        let a = if dim { 0.5 } else { 1.0 };
        // ring step: 0.42 r per ring unless that would leave the band
        let step = (((max_r / r.max(0.1)) - 1.0) / 6.0).clamp(0.12, 0.42);
        for k in (1..=6).rev() {
            let f = k as f32;
            let alpha = (0.075 * (7.0 - f) / 6.0 * 2.2 * a * 255.0) as u8;
            p.circle_filled(c, r * (1.0 + f * step), Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), alpha));
        }
        p.circle_filled(c, r, col.gamma_multiply(a));
        let hot = egui::lerp(egui::Rgba::from(col)..=egui::Rgba::WHITE, 0.65);
        p.circle_filled(c, r * 0.55, Color32::from(hot).gamma_multiply(a));
    } else {
        p.circle_filled(c, r, crate::theme::fit(Color32::from_rgb(0x0D, 0x0E, 0x10)));
        p.circle_filled(c, r * 0.8, col.gamma_multiply(if dim { 0.06 } else { 0.13 }));
        p.circle_stroke(c, r, Stroke::new(1.0, crate::theme::fit(Color32::from_rgb(0x2A, 0x2C, 0x31))));
    }
}

/// One painted palette swatch (number key in the corner).
fn swatch(ui: &mut egui::Ui, col: Option<Color32>, key: &str, selected: bool, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0, 22.0), Sense::click());
    let p = ui.painter();
    let r = rect.shrink(2.0);
    match col {
        Some(c) => {
            p.rect_filled(r, crate::theme::rad(4), c);
        }
        None => {
            p.rect_filled(r, crate::theme::rad(4), CELL_OFF());
            p.line_segment([r.left_bottom() + Vec2::new(4.0, -4.0), r.right_top() + Vec2::new(-4.0, 4.0)], Stroke::new(1.5, RED()));
        }
    }
    if selected {
        p.rect_stroke(r.expand(1.5), crate::theme::rad(5), Stroke::new(2.0, crate::theme::STRONG()), StrokeKind::Outside);
    } else if resp.hovered() {
        p.rect_stroke(r, crate::theme::rad(4), Stroke::new(1.0, TEXT_DIM()), StrokeKind::Outside);
    }
    let txt = col.map(|c| if c.r() as u32 + c.g() as u32 + c.b() as u32 > 500 { Color32::BLACK } else { Color32::WHITE }).unwrap_or(TEXT());
    p.text(r.right_bottom() + Vec2::new(-2.0, 0.0), egui::Align2::RIGHT_BOTTOM, key, FontId::proportional(crate::theme::pt(9.0)), txt);
    resp.on_hover_text(tip)
}

/// Play / pause with the icon of the set instead of a typed symbol. `main` = the panel's one white button.
pub fn play_button(ui: &mut egui::Ui, playing: bool, main: bool) -> egui::Response {
    let text = if playing { "Pause" } else { "Play" };
    let col = if main { crate::theme::MAIN_TEXT() } else { TEXT() };
    let (r, resp) = ui.allocate_exact_size(Vec2::new(76.0, 22.0), Sense::click());
    let fill = match (main, resp.hovered()) {
        (true, false) => ACCENT(),
        // darker, so that the white words on it stay readable
        (true, true) => ACCENT().lerp_to_gamma(Color32::BLACK, 0.18),
        (false, false) => crate::theme::BTN(),
        (false, true) => crate::theme::BTN_HOVER(),
    };
    let p = ui.painter();
    p.rect_filled(r, crate::theme::rad(3), fill);
    if resp.has_focus() {
        p.rect_stroke(r.expand(2.0), crate::theme::rad(3), Stroke::new(2.0, crate::theme::FOCUS()), StrokeKind::Outside);
    }
    crate::icons::paint(p, "siren.play", Pos2::new(r.left() + 16.0, r.center().y), 16.0, col);
    p.text(Pos2::new(r.left() + 30.0, r.center().y), egui::Align2::LEFT_CENTER, text, FontId::proportional(crate::theme::pt(13.0)), col);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    resp
}

// ------------------------------------------------------------------------------ tab UI

/// The Siren pattern tab (bottom dock) or the focus-mode window.
pub fn grid_ui(st: &mut State, ui: &mut egui::Ui) {
    st.lighting.grid.shown = true;
    if st.scene.as_ref().and_then(|s| s.doc.as_ref()).is_none() {
        ui.label(RichText::new("Open a model or project to paint siren patterns.").color(TEXT_FAINT()));
        return;
    }
    let Some(cx) = context(st) else {
        no_setting_ui(st, ui);
        return;
    };
    sync_from_scene(st, &cx);
    let focus = st.lighting.grid.focus;
    let sidebar_w = 138.0;
    let h = ui.available_height();
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(sidebar_w, h), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(sidebar_w);
            egui::ScrollArea::vertical().id_salt("grid_side").auto_shrink([false, false]).show(ui, |ui| sidebar_ui(st, ui, &cx));
        });
        ui.add_space(2.0);
        ui.vertical(|ui| {
            toolbar_ui(st, ui, &cx, focus);
            if let Some(s) = lp::sirens(st) {
                lp::preset_note(st, ui, &s);
            }
            ui.add_space(2.0);
            canvas_ui(st, ui, &cx, focus);
        });
    });
    prompt_ui(st, ui.ctx(), &cx);
    rename_ui(st, ui.ctx(), &cx);
}

fn no_setting_ui(st: &mut State, ui: &mut egui::Ui) {
    ui.add_space(20.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new("No siren setting in this project yet").size(crate::theme::pt(15.0)).color(TEXT()));
        ui.label(RichText::new("Start from the setting of one of the game's cars or a blank grid; the Lighting tab holds the setting-level fields.").color(TEXT_DIM()));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space((ui.available_width() - 520.0).max(0.0) / 2.0);
            if ui.button("Blank grid").clicked() {
                let s = lp::blank_setting(st);
                lp::set_sirens(st, &s, None);
            }
            // by car, as on the Lighting tab
            lp::stock_picker(st, ui, "grid_");
        });
        lp::fit_hint(ui);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space((ui.available_width() - 760.0).max(0.0) / 2.0);
            crate::siren_speed::no_setting_row(st, ui);
        });
    });
}

fn sidebar_ui(st: &mut State, ui: &mut egui::Ui, cx: &Ctx) {
    let head = |ui: &mut egui::Ui, t: &str| {
        ui.add_space(4.0);
        ui.label(RichText::new(crate::theme::sentence(t)).font(FontId::new(crate::theme::pt(13.0), crate::theme::bold())).color(TEXT()));
    };
    head(ui, "Ready-made patterns");
    let n = targets(st, cx).len();
    let scope = if st.lighting.grid.rect.is_some() { format!("For {n} marked columns") } else if (0..cx.cols.len()).any(|c| st.lighting.sel.contains(&cx.cols[c])) { format!("For {n} selected columns") } else { format!("For all {n} with a bone") };
    ui.label(RichText::new(scope).size(crate::theme::pt(10.0)).color(TEXT_DIM()));
    let mut hovered = None;
    let w = ui.available_width();
    for e in g::GENERATORS {
        let (gen, _, _, tip) = e;
        let label = g::gen_label(&e);
        let r = ui.add_sized([w, 20.0], egui::Button::new(RichText::new(label).size(crate::theme::pt(12.0)))).on_hover_text(format!("{tip}\nApplied to: selected rectangle / columns, else every column with a bone. One undo step. Hover = preview."));
        if r.hovered() {
            hovered = Some(gen);
        }
        if r.clicked() {
            apply_generator(st, cx, gen);
        }
    }
    st.lighting.grid.hover_gen = hovered;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Phase").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
        ui.add(egui::DragValue::new(&mut st.lighting.grid.phase).range(1..=16).suffix(" st")).on_hover_text("Steps per half cycle (wig-wag, alternating)");
    });
    ui.checkbox(&mut st.lighting.grid.per_group, RichText::new("Per group").size(crate::theme::pt(12.0))).on_hover_text("Run the generator inside each spacer-separated group");
    head(ui, "Selection");
    let any = st.lighting.grid.rect.is_some() || !st.lighting.sel.is_empty();
    let half = (w - 4.0) / 2.0;
    let mut act: Option<RectOp> = None;
    let mut cp = (false, false);
    for row in [[("Fill", Some(RectOp::Fill), "Light the cells with the brush colour"), ("Clear", Some(RectOp::Clear), "Delete")], [("Invert", Some(RectOp::Invert), "On <-> off"), ("Mirror", Some(RectOp::Mirror), "Mirror left <-> right inside the rectangle")], [("Shift up", Some(RectOp::ShiftUp), "One step earlier (wraps inside the rectangle)"), ("Shift down", Some(RectOp::ShiftDown), "One step later")], [("Copy", None, "Ctrl+C"), ("Paste", None, "Ctrl+V at the rectangle / cursor")]] {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (l, op, tip) in row {
                let en = match l {
                    "Copy" => st.lighting.grid.rect.is_some(),
                    "Paste" => st.lighting.grid.clip.is_some(),
                    _ => any,
                };
                if ui.add_enabled(en, egui::Button::new(RichText::new(l).size(crate::theme::pt(12.0))).min_size(Vec2::new(half, 20.0))).on_hover_text(crate::keys::words(tip)).clicked() {
                    match op {
                        Some(o) => act = Some(o),
                        None if l == "Copy" => cp.0 = true,
                        None => cp.1 = true,
                    }
                }
            }
        });
    }
    if let Some(o) = act {
        apply_rect(st, cx, o);
    }
    if cp.0 {
        copy(st, cx);
    }
    if cp.1 {
        paste(st, cx);
    }
    if ui.add_enabled(any, egui::Button::new(RichText::new("Deselect").size(crate::theme::pt(12.0))).min_size(Vec2::new(w, 20.0))).on_hover_text("Esc").clicked() {
        st.lighting.grid.rect = None;
        st.lighting.sel.clear();
    }
    ui.add_space(6.0);
    ui.label(RichText::new("Keyboard shortcuts (hover)").size(crate::theme::pt(11.0)).color(TEXT_DIM())).on_hover_text(crate::keys::words("1-6 colour · 7 custom · E / 0 eraser\nSpace play / pause · arrows move (Shift extends)\nEnter paint at cursor · Del clear selection\nCtrl+C / Ctrl+V block · Ctrl+Z / Ctrl+Y undo / redo\nCtrl+drag rectangle · right-drag erase\nTab focus mode · Esc deselect / leave focus"));
}

fn toolbar_ui(st: &mut State, ui: &mut egui::Ui, cx: &Ctx, focus: bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (k, p) in g::PALETTE.iter().enumerate() {
            let sel = st.lighting.grid.brush == Brush::Colour(k);
            if swatch(ui, Some(c32(p.argb)), &format!("{}", k + 1), sel, &format!("{} brush ({}) - key {}", p.label, carcols::fmt_color(p.argb), k + 1)).clicked() {
                st.lighting.grid.brush = Brush::Colour(k);
            }
        }
        let sel = st.lighting.grid.brush == Brush::Custom;
        let custom = st.lighting.grid.custom;
        if swatch(ui, Some(c32(custom)), "7", sel, "Custom colour brush - key 7 (right-click to pick)").clicked() {
            st.lighting.grid.brush = Brush::Custom;
        }
        let mut c = c32(custom);
        if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque).on_hover_text("Pick the custom colour").changed() {
            st.lighting.grid.custom = 0xFF00_0000 | (c.r() as u32) << 16 | (c.g() as u32) << 8 | c.b() as u32;
            st.lighting.grid.brush = Brush::Custom;
        }
        ui.add_space(2.0);
        if swatch(ui, None, "E", st.lighting.grid.brush == Brush::Erase, "Eraser - key E or 0 (right-drag erases with any brush)").clicked() {
            st.lighting.grid.brush = Brush::Erase;
        }
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let fl = if focus { "Leave focus" } else { "Focus" };
            if ui.button(fl).on_hover_text("Tab - the pattern fills the window (Esc / Tab to leave)").clicked() {
                st.lighting.grid.focus = !focus;
            }
            let mut layout = cx.layout.clone();
            // library presets: save this pattern / apply one (preview diff first)
            ui.menu_button("Presets", |ui| {
                ui.set_min_width(240.0);
                let can = st.project.is_some();
                if ui.add_enabled(can, egui::Button::new("Save pattern as preset…")).on_disabled_hover_text("Presets need a .upfit project").clicked() {
                    crate::presets_ui::open_save(st, crate::presets_ui::EntryCtx::Lighting);
                    ui.close();
                }
                crate::presets_ui::picker(st, ui, &crate::presets_ui::EntryCtx::Lighting, can);
            });
            ui.menu_button("Layout", |ui| {
                if ui.button("Automatic (from bone positions)").on_hover_text("Clusters front -> rear, each left (driver) -> right, spacers between clusters").clicked() {
                    layout.order.clear();
                    layout.groups.clear();
                    set_layout(st, &layout);
                    ui.close();
                }
                if ui.checkbox(&mut layout.hide_unused, "Hide unused rows (no bone, no pattern)").changed() {
                    set_layout(st, &layout);
                }
                ui.separator();
                ui.label(RichText::new("Drag a column header to reorder; right-click a header for spacers / group names. Layout never renumbers sirens.").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            });
            let lbl = if cx.layout.flip { "Seen from front" } else { "Seen from rear" };
            if ui.selectable_label(cx.layout.flip, lbl).on_hover_text("Rear view: driver (L) on the left, as standing behind the car. Front view mirrors the columns.").clicked() {
                layout.flip = !cx.layout.flip;
                set_layout(st, &layout);
            }
            if focus {
                ui.label(RichText::new("Tab or Esc to leave").size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
            }
        });
    });
    // playback and speed in a row of their own (the BPM used to be a read-only chip
    // here, dropped in narrow windows)
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let r = play_button(ui, st.lighting.playing, true);
        crate::ui_script::probe_in(ui, "grid_play", r.rect);
        if r.on_hover_text("Space - plays the pattern here and on the model in the views").clicked() {
            lp::toggle_play(st);
        }
        if ui.button("Step 1").on_hover_text("Back to step 1").clicked() {
            st.lighting.time = 0.0;
            st.viewport_dirty = true;
        }
        // fixed width: the row must not jump while the pattern plays
        ui.add_sized([86.0, 20.0], egui::Label::new(RichText::new(format!("Step {} of 32", cx.step + 1)).color(TEXT_DIM())));
        ui.add_space(8.0);
        crate::siren_speed::grid_row(st, ui, &cx.s);
    });
}

/// Canvas geometry.
struct Geo {
    origin: Pos2,
    gutter: f32,
    col_w: f32,
    slot_x: Vec<(f32, f32)>,
    group_y: (f32, f32),
    lamp_y: (f32, f32),
    head_y: (f32, f32),
    cells_y: f32,
    row_h: f32,
    foot_y: (f32, f32),
    size: Vec2,
}

impl Geo {
    fn col_x(&self, cx: &Ctx, c: usize) -> (f32, f32) {
        self.slot_x[cx.col_slot[c]]
    }
    fn cell(&self, cx: &Ctx, c: usize, s: usize) -> Rect {
        let (x0, x1) = self.col_x(cx, c);
        let y = self.cells_y + s as f32 * self.row_h;
        Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1, y + self.row_h))
    }
    fn cells_rect(&self) -> Rect {
        let x0 = self.slot_x.first().map(|x| x.0).unwrap_or(self.origin.x + self.gutter);
        let x1 = self.slot_x.last().map(|x| x.1).unwrap_or(x0);
        Rect::from_min_max(Pos2::new(x0, self.cells_y), Pos2::new(x1, self.cells_y + 32.0 * self.row_h))
    }
    fn hit_cell(&self, cx: &Ctx, p: Pos2, clamp: bool) -> Option<(usize, usize)> {
        let r = self.cells_rect();
        if !clamp && !r.contains(p) {
            return None;
        }
        let s = (((p.y - self.cells_y) / self.row_h).floor().max(0.0) as usize).min(31);
        // nearest column (spacers resolve to the nearer neighbour)
        let mut best = None;
        let mut bd = f32::MAX;
        for c in 0..cx.cols.len() {
            let (a, b) = self.col_x(cx, c);
            let d = if p.x < a { a - p.x } else if p.x > b { p.x - b } else { 0.0 };
            if d < bd {
                bd = d;
                best = Some(c);
            }
        }
        if !clamp && bd > 0.0 {
            return None;
        }
        best.map(|c| (c, s))
    }
}

fn geometry(cx: &Ctx, origin: Pos2, avail: Vec2, focus: bool) -> Geo {
    let n = cx.cols.len().max(1) as f32;
    let nsp = cx.view.slots.iter().filter(|s| **s == Slot::Spacer).count() as f32;
    let gutter = 30.0;
    let right = 16.0;
    let sp_w = if focus { 18.0 } else { 12.0 };
    let col_w = ((avail.x - gutter - right - nsp * sp_w) / n).clamp(18.0, if focus { 72.0 } else { 56.0 }).floor();
    let group_h = 18.0;
    // docked: a shorter lamp band (glow capped to it) leaves the step rows a little more height
    let lamp_h = (col_w * 0.85).clamp(26.0, if focus { 60.0 } else { 36.0 });
    let head_h = if focus { 30.0 } else { 28.0 };
    let foot_h = 30.0;
    let row_h = ((avail.y - group_h - lamp_h - head_h - foot_h - 12.0) / 32.0).clamp(9.0, if focus { 30.0 } else { 24.0 }).floor();
    let mut x = origin.x + gutter;
    let mut slot_x = Vec::new();
    for s in &cx.view.slots {
        let w = if *s == Slot::Spacer { sp_w } else { col_w };
        slot_x.push((x, x + w));
        x += w;
    }
    let mut y = origin.y;
    let group_y = (y, y + group_h);
    y += group_h + 3.0;
    let lamp_y = (y, y + lamp_h);
    y += lamp_h + 3.0;
    let head_y = (y, y + head_h);
    y += head_h + 2.0;
    let cells_y = y;
    y += 32.0 * row_h + 4.0;
    let foot_y = (y, y + foot_h);
    y += foot_h + 2.0;
    Geo { origin, gutter, col_w, slot_x, group_y, lamp_y, head_y, cells_y, row_h, foot_y, size: Vec2::new(x - origin.x + right, y - origin.y) }
}

fn canvas_ui(st: &mut State, ui: &mut egui::Ui, cx: &Ctx, focus: bool) {
    let status_h = 22.0;
    let avail = ui.available_size() - Vec2::new(0.0, status_h);
    let mut acts: Vec<Act> = Vec::new();
    egui::ScrollArea::both().id_salt("grid_canvas").auto_shrink([false, false]).max_height(avail.y).show(ui, |ui| {
        let origin = ui.cursor().min;
        let geo = geometry(cx, origin, Vec2::new(avail.x, avail.y), focus);
        let (canvas, _) = ui.allocate_exact_size(geo.size, Sense::hover());
        st.lighting.grid.grid_rect = canvas;
        st.lighting.grid.probe = Some(Probe {
            col_x: (0..cx.cols.len()).map(|c| {
                let (a, b) = geo.col_x(cx, c);
                (a + b) * 0.5
            }).collect(),
            head_y: (geo.head_y.0 + geo.head_y.1) * 0.5,
            cells_y: geo.cells_y,
            row_h: geo.row_h,
        });
        draw_and_interact(st, ui, cx, &geo, canvas, &mut acts);
    });
    // apply deferred actions (each on a fresh context: earlier acts of this frame changed the doc)
    for a in acts {
        let fresh = context(st);
        let cx = fresh.as_ref().unwrap_or(cx);
        match a {
            Act::SelectCols(c, add) => select_cols(st, cx, &c, add),
            Act::Paint(cells, on) => {
                let merge = Some(format!("grid-stroke-{}", st.lighting.grid.stroke));
                let anchor = ui.ctx().pointer_latest_pos().unwrap_or_default();
                paint(st, cx, &cells, on, merge, anchor);
            }
            Act::Layout(v) => store_layout(st, cx, &v),
            Act::Rows(edits, label, merge) => {
                let mut s = cx.s.clone();
                for (r, f) in &edits {
                    if let Some(x) = s.sirens.get_mut(*r) {
                        f(x);
                    }
                }
                if s != cx.s && lp::set_sirens(st, &s, merge) {
                    st.status = label;
                }
            }
            Act::Rename(group, pos) => {
                let cur = cx.view.groups.get(group).cloned().unwrap_or_default();
                st.lighting.grid.rename = Some((group, cur, pos));
            }
        }
    }
    status_line(st, ui, cx);
}

fn draw_and_interact(st: &mut State, ui: &mut egui::Ui, cx: &Ctx, geo: &Geo, canvas: Rect, acts: &mut Vec<Act>) {
    let painter = ui.painter_at(canvas.expand(2.0));
    let gu = &st.lighting.grid;
    let flip = cx.layout.flip;
    painter.rect_filled(canvas, CornerRadius::same(6), CANVAS());
    if crate::theme::depth() {
        painter.rect_stroke(canvas, CornerRadius::same(6), Stroke::new(1.0, BORDER()), StrokeKind::Inside);
    }
    let playing_view = st.lighting.preview || st.lighting.sirens_on || st.lighting.playing;
    let sel_rows = st.lighting.sel.clone();
    let preview: Vec<(usize, u32)> = gu.hover_gen.map(|g| gen_preview(st, cx, g)).unwrap_or_default();
    // ---- group band + L/R markers
    let fnt = |s: f32| FontId::proportional(s);
    let gy = geo.group_y;
    let (lt, rt) = if flip { ("R", "L") } else { ("L", "R") };
    painter.text(Pos2::new(geo.origin.x + geo.gutter * 0.5, (gy.0 + gy.1) * 0.5), egui::Align2::CENTER_CENTER, lt, FontId::new(crate::theme::pt(11.0), crate::theme::bold()), TEXT_DIM());
    if let Some(&(_, x1)) = geo.slot_x.last() {
        painter.text(Pos2::new(x1 + 8.0, (gy.0 + gy.1) * 0.5), egui::Align2::CENTER_CENTER, rt, FontId::new(crate::theme::pt(11.0), crate::theme::bold()), TEXT_DIM());
    }
    let mut gstart = 0usize;
    let mut gid = 0usize;
    let ns = cx.view.slots.len();
    for i in 0..=ns {
        if i == ns || cx.view.slots[i] == Slot::Spacer {
            if i > gstart {
                let (x0, x1) = (geo.slot_x[gstart].0, geo.slot_x[i - 1].1);
                let r = Rect::from_min_max(Pos2::new(x0 + 1.0, gy.0), Pos2::new(x1 - 1.0, gy.1));
                let name = cx.view.groups.get(gid).cloned().unwrap_or_default();
                painter.line_segment([Pos2::new(r.left(), r.bottom() - 2.0), Pos2::new(r.right(), r.bottom() - 2.0)], Stroke::new(1.0, BORDER()));
                let shown = if name.is_empty() { String::new() } else { name.clone() };
                // a label may use half of the neighbouring spacers; else the first word; else "…"
                let room = r.width() + 12.0;
                let mut gal = painter.layout_no_wrap(shown.clone(), fnt(crate::theme::pt(11.0)), TEXT_DIM());
                if gal.size().x > room {
                    let first = shown.split([' ', '·']).next().unwrap_or("").to_string();
                    gal = painter.layout_no_wrap(first, fnt(crate::theme::pt(11.0)), TEXT_DIM());
                    if gal.size().x > room {
                        gal = painter.layout_no_wrap(String::from("…"), fnt(crate::theme::pt(11.0)), TEXT_DIM());
                    }
                }
                let tp = Pos2::new(r.center().x - gal.size().x * 0.5, r.top());
                painter.rect_filled(Rect::from_min_size(tp - Vec2::new(4.0, 0.0), gal.size() + Vec2::new(8.0, 0.0)), CornerRadius::ZERO, CANVAS());
                painter.galley(tp, gal, TEXT_DIM());
                let resp = ui.interact(r, ui.make_persistent_id(("grp", gid)), Sense::click()).on_hover_text(format!("Group: {}\nDouble-click or right-click to rename", if name.is_empty() { "(unnamed)" } else { &name }));
                let g2 = gid;
                if resp.double_clicked() {
                    acts.push(Act::Rename(g2, r.left_bottom()));
                }
                resp.context_menu(|ui| {
                    if ui.button("Rename group…").clicked() {
                        acts.push(Act::Rename(g2, r.left_bottom()));
                        ui.close();
                    }
                });
            }
            gstart = i + 1;
            gid += 1;
        }
    }
    // ---- per column: lamps, header, column band, footer
    let patterns: Vec<u32> = cx.cols.iter().map(|&r| g::shown_bits(&cx.s.sirens[r])).collect();
    let n = cx.cols.len();
    let mut reorder_target: Option<usize> = None;
    for c in 0..n {
        let row = cx.cols[c];
        let r = &cx.s.sirens[row];
        let (x0, x1) = geo.col_x(cx, c);
        let xc = (x0 + x1) * 0.5;
        let col = c32(r.color);
        let has_bone = cx.bone[row].is_some();
        let unused = g::unused(r, has_bone);
        let dim = !has_bone;
        let selected = sel_rows.contains(&row);
        if selected {
            painter.rect_filled(Rect::from_min_max(Pos2::new(x0, geo.lamp_y.0), Pos2::new(x1, geo.foot_y.1)), crate::theme::rad(4), ACCENT().gamma_multiply(0.10));
        }
        // lamp
        let lit = if st.lighting.sirens_on || st.lighting.playing { r.lit_at(cx.t, cx.s.sequencer_bpm, cx.s.time_multiplier) } else { carcols::seq_bit(patterns[c], cx.step) };
        let lr = ((geo.lamp_y.1 - geo.lamp_y.0) * 0.30).min(geo.col_w * 0.30);
        let lc = Pos2::new(xc, (geo.lamp_y.0 + geo.lamp_y.1) * 0.5);
        let glow_max = ((geo.lamp_y.1 - geo.lamp_y.0) * 0.5 + 2.0).min(geo.col_w * 0.62);
        lamp(&painter, lc, lr, glow_max, col, lit && !unused, dim);
        let lamp_rect = Rect::from_min_max(Pos2::new(x0, geo.lamp_y.0), Pos2::new(x1, geo.lamp_y.1));
        let lresp = ui.interact(lamp_rect, ui.make_persistent_id(("lamp", row)), Sense::click());
        // header
        let hr = Rect::from_min_max(Pos2::new(x0 + 1.0, geo.head_y.0), Pos2::new(x1 - 1.0, geo.head_y.1));
        if selected {
            painter.rect_filled(hr, crate::theme::rad(4), ACCENT_DIM());
        }
        let over = row + 1 > cx.limit;
        let tcol = if over { RED() } else if dim { TEXT_FAINT() } else { TEXT() };
        painter.text(Pos2::new(xc, hr.top() + 10.0), egui::Align2::CENTER_CENTER, format!("{}", row + 1), FontId::new(if geo.col_w < 24.0 { 10.5 } else { 12.5 }, crate::theme::bold()), tcol);
        let sw = Rect::from_min_max(Pos2::new(x0 + 4.0, hr.bottom() - 9.0), Pos2::new(x1 - 4.0, hr.bottom() - 4.0));
        painter.rect_filled(sw, crate::theme::rad(2), if unused { col.gamma_multiply(0.25) } else { col });
        let att = cx.attention.rows.get(&row);
        if att.is_some() {
            // only a column that needs attention carries a mark
            crate::icons::paint(&painter, "status.warning", Pos2::new((xc + 15.0).min(hr.right() - 5.0), hr.top() + 10.0), 12.0, WARN());
        }
        let hresp = ui.interact(hr, ui.make_persistent_id(("head", row)), Sense::click_and_drag());
        crate::ui_script::probe_in(ui, &format!("grid_head_{}", row + 1), hr);
        if let Some(p) = st.lighting.grid.prompt.as_mut().filter(|p| p.row == row && p.anchor == Pos2::ZERO) {
            p.anchor = hr.left_bottom();
        }
        let tip = column_tip(cx, row);
        let hresp = hresp.on_hover_text(&tip);
        lresp.on_hover_text(&tip).clicked().then(|| {
            let shift = ui.input(|i| i.modifiers.shift);
            acts.push(Act::SelectCols(vec![c], shift));
        });
        if hresp.clicked() {
            let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
            let anchor = st.lighting.grid.cursor.0.min(n - 1);
            let cols: Vec<usize> = if shift { (anchor.min(c)..=anchor.max(c)).collect() } else { vec![c] };
            if !shift {
                st.lighting.grid.cursor.0 = c;
            }
            st.lighting.grid.rect = Some(CellRect { c0: *cols.first().unwrap(), c1: *cols.last().unwrap(), s0: 0, s1: 31 });
            st.lighting.grid.kb = true;
            acts.push(Act::SelectCols(cols, ctrl));
        }
        if hresp.drag_started() {
            st.lighting.grid.drag = Some(Drag::Reorder { from: cx.col_slot[c] });
        }
        let slot = cx.col_slot[c];
        let brush = st.lighting.grid.brush_argb();
        let bone = cx.bone[row];
        hresp.context_menu(|ui| {
            ui.label(RichText::new(format!("Siren {} · {}", row + 1, if has_bone { "bone siren".to_string() + &(row + 1).to_string() } else { "no bone on model".into() })).color(TEXT_DIM()));
            if let (Some(b), true) = (bone, has_bone) {
                if ui.button("Select bone in scene").clicked() {
                    acts.push(Act::SelectCols(vec![c], false));
                    let _ = b;
                    ui.close();
                }
            }
            if let Some(a) = brush {
                if !g::same_colour(r.color, a) && ui.button(format!("Recolour column to {}", colour_name(a))).clicked() {
                    acts.push(Act::Rows(vec![(row, Box::new(move |x: &mut carcols::SirenLight| x.color = a | 0xFF00_0000))], format!("Recoloured siren {}", row + 1), None));
                    ui.close();
                }
            }
            if ui.button("Clear column").clicked() {
                acts.push(Act::Rows(vec![(row, Box::new(|x: &mut carcols::SirenLight| g::set_pattern(x, 0)))], format!("Cleared siren {}", row + 1), None));
                ui.close();
            }
            ui.separator();
            let mut v = cx.view.clone();
            if ui.button("Insert spacer left").clicked() {
                g::insert_spacer(&mut v, slot);
                acts.push(Act::Layout(v.clone()));
                ui.close();
            }
            if ui.button("Insert spacer right").clicked() {
                g::insert_spacer(&mut v, slot + 1);
                acts.push(Act::Layout(v.clone()));
                ui.close();
            }
            if slot > 0 && cx.view.slots[slot - 1] == Slot::Spacer && ui.button("Remove spacer left").clicked() {
                g::remove_spacer(&mut v, slot - 1);
                acts.push(Act::Layout(v.clone()));
                ui.close();
            }
            if cx.view.slots.get(slot + 1) == Some(&Slot::Spacer) && ui.button("Remove spacer right").clicked() {
                g::remove_spacer(&mut v, slot + 1);
                acts.push(Act::Layout(v.clone()));
                ui.close();
            }
            if ui.button("Rename group…").clicked() {
                acts.push(Act::Rename(cx.col_groups[c], hr.left_bottom()));
                ui.close();
            }
            // multi-colour split: see siren_grid::split_multicolour_column (not in batch 35)
        });
        // footer: facing arrow + intensity
        let fr = Rect::from_min_max(Pos2::new(x0 + 2.0, geo.foot_y.0), Pos2::new(x1 - 2.0, geo.foot_y.0 + 17.0));
        let delta = g::facing(r);
        let (di, exact) = g::nearest_direction(delta);
        paint_arrow(&painter, fr.center(), (fr.height() * 0.36).min(fr.width() * 0.3), delta, flip, if exact { TEXT_DIM() } else { WARN() }, r.rotate && !r.flash);
        let dresp = ui.interact(fr, ui.make_persistent_id(("dir", row)), Sense::click()).on_hover_text(format!(
            "Faces {} ({}{:.0}°{})\nclick = turn 45° clockwise (top view), right-click = pick\nwrites {} delta",
            g::DIRECTIONS[di].1,
            if exact { "" } else { "≈ " },
            delta.to_degrees(),
            if exact { "" } else { ", not on the 8-way grid" },
            if !r.flash && r.rotate { "rotation" } else { "flashiness" }
        ));
        if dresp.clicked() {
            let next = (di + 7) % 8;
            let rad = g::DIRECTIONS[next].2.to_radians();
            acts.push(Act::Rows(vec![(row, Box::new(move |x: &mut carcols::SirenLight| g::set_facing(x, rad)))], format!("Siren {} faces {}", row + 1, g::DIRECTIONS[next].1), None));
        }
        dresp.context_menu(|ui| {
            for (k, d) in g::DIRECTIONS.iter().enumerate() {
                if ui.selectable_label(k == di && exact, format!("{} {} ({:.0}°)", d.0, d.1, d.2)).clicked() {
                    let rad = d.2.to_radians();
                    acts.push(Act::Rows(vec![(row, Box::new(move |x: &mut carcols::SirenLight| g::set_facing(x, rad)))], format!("Siren {} faces {}", row + 1, d.1), None));
                    ui.close();
                }
            }
        });
        let ir = Rect::from_min_max(Pos2::new(x0 + 3.0, geo.foot_y.0 + 21.0), Pos2::new(x1 - 3.0, geo.foot_y.0 + 27.0));
        painter.rect_filled(ir, crate::theme::rad(2), BG_INPUT());
        let frac = (r.intensity / 4.0).clamp(0.0, 1.0);
        painter.rect_filled(Rect::from_min_size(ir.min, Vec2::new(ir.width() * frac, ir.height())), crate::theme::rad(2), col.gamma_multiply(if dim { 0.35 } else { 0.8 }));
        let iresp = ui.interact(ir.expand2(Vec2::new(0.0, 2.0)), ui.make_persistent_id(("int", row)), Sense::click_and_drag()).on_hover_text(format!("Intensity {} (drag to change, double-click = 1)", carcols::fmt_f32(r.intensity)));
        if iresp.dragged() {
            let d = iresp.drag_delta();
            let v = ((r.intensity + (d.x - d.y) * 0.02) * 100.0).round() / 100.0;
            let v = v.clamp(0.0, 10.0);
            acts.push(Act::Rows(vec![(row, Box::new(move |x: &mut carcols::SirenLight| x.intensity = v))], format!("Siren {} intensity {v}", row + 1), Some(format!("grid-int-{row}"))));
        }
        if iresp.double_clicked() {
            acts.push(Act::Rows(vec![(row, Box::new(|x: &mut carcols::SirenLight| x.intensity = 1.0))], format!("Siren {} intensity 1", row + 1), None));
        }
    }
    // spacer slots: right-click removes
    for (i, s) in cx.view.slots.iter().enumerate() {
        if *s == Slot::Spacer {
            let (x0, x1) = geo.slot_x[i];
            let r = Rect::from_min_max(Pos2::new(x0, geo.lamp_y.0), Pos2::new(x1, geo.foot_y.1));
            painter.line_segment([Pos2::new((x0 + x1) * 0.5, r.top() + 4.0), Pos2::new((x0 + x1) * 0.5, r.bottom() - 4.0)], Stroke::new(1.0, crate::theme::fit(Color32::from_rgb(0x22, 0x24, 0x28))));
            let resp = ui.interact(r, ui.make_persistent_id(("spacer", i)), Sense::click()).on_hover_text("Spacer (view only). Right-click to remove");
            resp.context_menu(|ui| {
                if ui.button("Remove spacer").clicked() {
                    let mut v = cx.view.clone();
                    g::remove_spacer(&mut v, i);
                    acts.push(Act::Layout(v));
                    ui.close();
                }
            });
        }
    }
    // ---- step gutter
    let gutter_r = Rect::from_min_max(Pos2::new(geo.origin.x, geo.cells_y), Pos2::new(geo.origin.x + geo.gutter - 2.0, geo.cells_y + 32.0 * geo.row_h));
    let every = if geo.row_h >= 11.0 { 1 } else { 4 };
    for s in 0..32 {
        let y = geo.cells_y + (s as f32 + 0.5) * geo.row_h;
        let on_head = playing_view && s == cx.step;
        if s % every == 0 || on_head {
            painter.text(Pos2::new(gutter_r.right() - 3.0, y), egui::Align2::RIGHT_CENTER, format!("{}", s + 1), FontId::proportional(if geo.row_h >= 12.0 { 11.0 } else { 9.0 }), if on_head { ACCENT() } else if s % 8 == 0 { TEXT_DIM() } else { TEXT_FAINT() });
        }
    }
    let gresp = ui.interact(gutter_r, ui.make_persistent_id("gutter"), Sense::click_and_drag()).on_hover_text("Click = select the whole step across all columns, Shift = range");
    // ---- cells
    let cells_r = geo.cells_rect();
    if playing_view {
        let y = geo.cells_y + cx.step as f32 * geo.row_h;
        painter.rect_filled(Rect::from_min_max(Pos2::new(geo.origin.x + 2.0, y), Pos2::new(cells_r.right() + 6.0, y + geo.row_h)), crate::theme::rad(2), ACCENT().gamma_multiply(0.20));
    }
    let px = (geo.col_w * 0.09).clamp(1.5, 5.0);
    let py = (geo.row_h * 0.13).clamp(1.0, 3.0);
    let rad = CornerRadius::same(((geo.row_h - 2.0 * py) * 0.28).clamp(1.0, 4.0) as u8);
    for c in 0..n {
        let row = cx.cols[c];
        let r = &cx.s.sirens[row];
        let col = c32(r.color);
        let dim = cx.bone[row].is_none();
        let prev = preview.iter().find(|p| p.0 == c).map(|p| p.1);
        for s in 0..32 {
            let cr = geo.cell(cx, c, s).shrink2(Vec2::new(px, py));
            let on = carcols::seq_bit(patterns[c], s);
            let head = playing_view && s == cx.step;
            if on {
                let a = if prev.is_some() { 0.25 } else if dim { 0.45 } else { 1.0 };
                painter.rect_filled(cr.expand(1.6), CornerRadius::same(rad.nw + 2), Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), (if head { 110.0 } else { 55.0 } * a) as u8));
                let fill = if head { Color32::from(egui::lerp(egui::Rgba::from(col)..=egui::Rgba::WHITE, 0.35)) } else { col };
                painter.rect_filled(cr, rad, fill.gamma_multiply(a));
            } else {
                painter.rect_filled(cr, rad, if head { crate::theme::fit(Color32::from_rgb(0x1A, 0x1F, 0x2A)) } else { CELL_OFF() });
            }
            if let Some(p) = prev {
                if carcols::seq_bit(p, s) {
                    painter.rect_stroke(cr.shrink(0.5), rad, Stroke::new(1.5, col), StrokeKind::Inside);
                }
            }
        }
    }
    // 8-step separators
    for k in 1..4 {
        let y = geo.cells_y + (k * 8) as f32 * geo.row_h;
        painter.line_segment([Pos2::new(cells_r.left(), y), Pos2::new(cells_r.right(), y)], Stroke::new(1.0, crate::theme::fit(Color32::from_rgb(0x2A, 0x2C, 0x31))));
    }
    // selection rectangle + cursor
    let gu = &st.lighting.grid;
    if let Some(rc) = gu.rect.filter(|r| r.c0 < n) {
        let a = geo.cell(cx, rc.c0, rc.s0);
        let b = geo.cell(cx, rc.c1.min(n - 1), rc.s1);
        let rr = Rect::from_min_max(a.min, b.max).expand(1.0);
        painter.rect_filled(rr, crate::theme::rad(3), ACCENT().gamma_multiply(0.10));
        painter.rect_stroke(rr, crate::theme::rad(3), Stroke::new(1.5, crate::theme::FOCUS()), StrokeKind::Outside);
    }
    if gu.kb && gu.cursor.0 < n {
        painter.rect_stroke(geo.cell(cx, gu.cursor.0, gu.cursor.1).shrink(0.5), crate::theme::rad(3), Stroke::new(1.2, crate::theme::STRONG()), StrokeKind::Inside);
    }
    // reorder insertion marker
    if let Some(Drag::Reorder { from }) = &gu.drag {
        if let Some(p) = ui.ctx().pointer_latest_pos() {
            let mut best = (0usize, f32::MAX);
            for i in 0..=ns {
                let x = if i < ns { geo.slot_x[i].0 } else { geo.slot_x[ns - 1].1 };
                if (x - p.x).abs() < best.1 {
                    best = (i, (x - p.x).abs());
                }
            }
            let x = if best.0 < ns { geo.slot_x[best.0].0 } else { geo.slot_x[ns - 1].1 };
            painter.line_segment([Pos2::new(x, geo.head_y.0 - 4.0), Pos2::new(x, cells_r.bottom())], Stroke::new(2.5, crate::theme::FOCUS()));
            reorder_target = Some(best.0);
            let _ = from;
        }
    }
    // ---- interaction: cells / gutter
    let cresp = ui.interact(cells_r, ui.make_persistent_id("cells"), Sense::click_and_drag());
    let (pressed_p, pressed_s, down_p, down_s, released, mods, pos) = ui.input(|i| {
        (
            i.pointer.button_pressed(PointerButton::Primary),
            i.pointer.button_pressed(PointerButton::Secondary),
            i.pointer.button_down(PointerButton::Primary),
            i.pointer.button_down(PointerButton::Secondary),
            i.pointer.any_released(),
            i.modifiers,
            i.pointer.interact_pos(),
        )
    });
    if (pressed_p || pressed_s) && !canvas.contains(pos.unwrap_or_default()) {
        st.lighting.grid.kb = false;
    }
    let cs = cx.patterns();
    if (pressed_p || pressed_s) && cresp.hovered() {
        if let Some((c, s)) = pos.and_then(|p| geo.hit_cell(cx, p, false)) {
            let gu = &mut st.lighting.grid;
            gu.kb = true;
            if pressed_p && (mods.command || mods.alt) {
                gu.drag = Some(Drag::Select { anchor: (c, s) });
                gu.rect = Some(CellRect::new((c, s), (c, s)));
            } else if pressed_p && mods.shift {
                gu.rect = Some(CellRect::new(gu.cursor, (c, s)));
                gu.drag = Some(Drag::Select { anchor: gu.cursor });
            } else {
                gu.cursor = (c, s);
                gu.stroke += 1;
                let lit = carcols::seq_bit(cs[c], s);
                let same = gu.brush_argb().map(|a| g::same_colour(cx.s.sirens[cx.cols[c]].color, a)).unwrap_or(false);
                let on = pressed_p && gu.brush_argb().is_some() && !(lit && same);
                gu.drag = Some(Drag::Paint { on, last: (c, s) });
                acts.push(Act::Paint(vec![(c, s)], on));
            }
        }
    }
    if (pressed_p) && gresp.hovered() {
        if let Some(p) = pos {
            let s = (((p.y - geo.cells_y) / geo.row_h).floor().max(0.0) as usize).min(31);
            let gu = &mut st.lighting.grid;
            gu.kb = true;
            let a = if mods.shift { gu.cursor.1 } else { s };
            gu.cursor.1 = if mods.shift { gu.cursor.1 } else { s };
            gu.rect = Some(CellRect { c0: 0, c1: n.saturating_sub(1), s0: a.min(s), s1: a.max(s) });
            gu.drag = Some(Drag::Rows { anchor: a });
        }
    }
    let gu = &mut st.lighting.grid;
    match gu.drag.clone() {
        Some(Drag::Paint { on, last }) if down_p || down_s => {
            if let Some((c, s)) = pos.and_then(|p| geo.hit_cell(cx, p, false)) {
                if (c, s) != last {
                    // every cell on the line from the last one (fast drags skip cells otherwise)
                    let (dc, ds) = (c as i64 - last.0 as i64, s as i64 - last.1 as i64);
                    let n = dc.abs().max(ds.abs()).max(1);
                    let line: Vec<(usize, usize)> = (1..=n)
                        .map(|k| ((last.0 as i64 + dc * k / n) as usize, (last.1 as i64 + ds * k / n) as usize))
                        .filter(|&(c2, s2)| carcols::seq_bit(cs[c2], s2) != on)
                        .collect();
                    gu.drag = Some(Drag::Paint { on, last: (c, s) });
                    gu.cursor = (c, s);
                    if !line.is_empty() {
                        acts.push(Act::Paint(line, on));
                    }
                }
            }
        }
        Some(Drag::Select { anchor }) if down_p => {
            if let Some(h) = pos.and_then(|p| geo.hit_cell(cx, p, true)) {
                gu.rect = Some(CellRect::new(anchor, h));
                gu.cursor = h;
            }
        }
        Some(Drag::Rows { anchor }) if down_p => {
            if let Some(p) = pos {
                let s = (((p.y - geo.cells_y) / geo.row_h).floor().max(0.0) as usize).min(31);
                gu.rect = Some(CellRect { c0: 0, c1: n.saturating_sub(1), s0: anchor.min(s), s1: anchor.max(s) });
            }
        }
        Some(Drag::Reorder { from }) if !down_p || released => {
            gu.drag = None;
            if let Some(to) = reorder_target {
                if to != from && to != from + 1 {
                    let mut v = cx.view.clone();
                    g::move_slot(&mut v, from, to);
                    acts.push(Act::Layout(v));
                }
            }
        }
        Some(Drag::Reorder { .. }) => {}
        Some(_) if !down_p && !down_s => gu.drag = None,
        _ => {}
    }
    if cresp.hovered() && gu.drag.is_none() {
        if let Some((c, s)) = pos.and_then(|p| geo.hit_cell(cx, p, false)) {
            let row = cx.cols[c];
            cresp.on_hover_text_at_pointer(format!("siren {} · step {}{}", row + 1, s + 1, if carcols::seq_bit(cs[c], s) { " · lit" } else { "" }));
        }
    }
}

fn column_tip(cx: &Ctx, row: usize) -> String {
    let r = &cx.s.sirens[row];
    let mode = if r.flash { format!("flash ×{}", r.flashiness.multiples) } else if r.rotate { format!("rotator ×{}", r.rotation.multiples) } else { "steady (flash/rotate off)".into() };
    let bone = if cx.bone[row].is_some() { format!("bone siren{}", row + 1) } else { "no bone on model (dimmed)".into() };
    let mut t = crate::keys::words(format!("Siren {} · {}\n{} {} · {} · intensity {}\nclick = select · Shift = range · Ctrl = add · drag = reorder · right-click = menu", row + 1, bone, colour_name(r.color), carcols::fmt_color(r.color), mode, carcols::fmt_f32(r.intensity)));
    if let Some(a) = cx.attention.rows.get(&row) {
        t += "\n\nNeeds attention:";
        for x in a {
            t += &format!("\n• {x}");
        }
    }
    t
}

fn status_line(st: &mut State, ui: &mut egui::Ui, cx: &Ctx) {
    ui.horizontal(|ui| {
        let a = &cx.attention;
        let mut all: Vec<String> = a.rows.iter().map(|(r, v)| format!("siren {}: {}", r + 1, v.join("; "))).collect();
        all.extend(a.global.iter().cloned());
        let tip = if all.is_empty() { "Every siren with a bone has a pattern, numbering is clean, nothing over the limit".to_string() } else { all.join("\n") };
        if !a.ready() {
            crate::icons::show(ui, "status.warning", 16.0, WARN());
        }
        ui.label(RichText::new(if a.ready() { "Ready to export".to_string() } else { a.headline() }).color(TEXT())).on_hover_text(tip);
        // compact reason summary
        let mut kinds: Vec<(String, usize)> = Vec::new();
        for v in a.rows.values() {
            for x in v {
                let k = if x.starts_with("no bone") { "no bone".to_string() } else if x.starts_with("empty") { "empty pattern".to_string() } else if x.contains("limit") { "over the limit".to_string() } else if x.contains("used by") { "duplicate number".to_string() } else { "other".to_string() };
                match kinds.iter_mut().find(|k2| k2.0 == k) {
                    Some(e) => e.1 += 1,
                    None => kinds.push((k, 1)),
                }
            }
        }
        if !a.global.is_empty() {
            kinds.push(("numbering".into(), a.global.len()));
        }
        let summary = kinds.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", ");
        if !summary.is_empty() {
            ui.label(RichText::new(summary).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let sel = st.lighting.sel.len();
            ui.label(RichText::new(format!("{} columns, {}", cx.cols.len(), if sel == 0 { "none selected".to_string() } else { format!("{sel} selected") })).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
        });
    });
}

fn prompt_ui(st: &mut State, ctx: &egui::Context, cx: &Ctx) {
    let Some(p) = st.lighting.grid.prompt.clone() else { return };
    let Some(r) = cx.s.sirens.get(p.row) else {
        st.lighting.grid.prompt = None;
        return;
    };
    let mut choice = None;
    egui::Area::new(egui::Id::unique("grid_recolour")).order(egui::Order::Foreground).fade_in(false).fixed_pos(p.anchor + Vec2::new(12.0, 8.0)).show(ctx, |ui| {
        egui::Frame::new().fill(BG_RAISED()).stroke(Stroke::new(1.0, WARN().gamma_multiply(0.7))).corner_radius(crate::theme::rad(6)).inner_margin(egui::Margin::same(10)).shadow(egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(150) }).show(ui, |ui| {
            ui.set_max_width(300.0);
            ui.horizontal(|ui| {
                let (sw, _) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), Sense::hover());
                ui.painter().rect_filled(sw, crate::theme::rad(3), c32(r.color));
                ui.label(RichText::new("→").color(TEXT_DIM()));
                let (sw2, _) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), Sense::hover());
                ui.painter().rect_filled(sw2, crate::theme::rad(3), c32(p.argb));
                ui.label(RichText::new(format!("Siren {} is {}", p.row + 1, colour_name(r.color))).strong().color(TEXT()));
            });
            ui.label(RichText::new(format!("In carcols a siren has ONE colour for all 32 steps. Painting {} here recolours the whole column ({} lit steps).", colour_name(p.argb), g::shown_bits(r).count_ones())).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new(format!("Recolour column to {}", colour_name(p.argb))).color(crate::theme::STRONG())).fill(ACCENT_DIM())).on_hover_text("Enter").clicked() {
                    choice = Some(true);
                }
                if ui.button("Cancel").on_hover_text("Esc").clicked() {
                    choice = Some(false);
                }
            });
        });
    });
    if choice.is_none() {
        let (enter, esc) = ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        if enter {
            choice = Some(true);
        } else if esc {
            choice = Some(false);
        }
    }
    if let Some(c) = choice {
        recolour(st, c);
    }
}

fn rename_ui(st: &mut State, ctx: &egui::Context, cx: &Ctx) {
    let Some((gid, mut text, pos)) = st.lighting.grid.rename.clone() else { return };
    let mut done = None;
    egui::Area::new(egui::Id::unique("grid_rename")).order(egui::Order::Foreground).fade_in(false).fixed_pos(pos + Vec2::new(0.0, 4.0)).show(ctx, |ui| {
        egui::Frame::new().fill(BG_RAISED()).stroke(Stroke::new(1.0, BORDER())).corner_radius(crate::theme::rad(6)).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
            ui.label(RichText::new("Group name").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(180.0));
            r.request_focus();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    done = Some(false);
                }
            });
        });
    });
    match done {
        Some(true) => {
            st.lighting.grid.rename = None;
            let mut v = cx.view.clone();
            if gid < v.groups.len() {
                v.groups[gid] = text.trim().to_string();
                store_layout(st, cx, &v);
            }
        }
        Some(false) => st.lighting.grid.rename = None,
        None => st.lighting.grid.rename = Some((gid, text, pos)),
    }
}

// ------------------------------------------------------------------------------ keyboard

/// Grid keys, before the global shortcuts (they consume their keys). Active in focus mode, or
/// when the grid tab was drawn last frame and the last click was inside it.
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    let gu = &mut st.lighting.grid;
    gu.shown_prev = gu.shown;
    gu.shown = false;
    if ctx.text_edit_focused() || gu.prompt.is_some() || gu.rename.is_some() {
        gu.tab_pending = false;
        return;
    }
    let visible = gu.shown_prev || gu.focus;
    if !visible {
        gu.tab_pending = false;
        return;
    }
    if std::mem::take(&mut gu.tab_pending) {
        gu.focus = !gu.focus;
        gu.kb = true;
        return;
    }
    if gu.focus && !gu.kb {
        gu.kb = true;
    }
    if !gu.kb {
        return;
    }
    // a non-text widget focused by earlier keyboard navigation would eat Space / Enter
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    let Some(cx) = context(st) else { return };
    let n = cx.cols.len();
    if n == 0 {
        return;
    }
    let mut brush = None;
    let keys = ["siren.colour1", "siren.colour2", "siren.colour3", "siren.colour4", "siren.colour5", "siren.colour6"];
    // taken out: they are not also for the selected object (`copy_ui::keyboard`)
    let (copy_ev, paste_ev) = ctx.input_mut(|i| {
        let had = (i.events.iter().any(|e| matches!(e, egui::Event::Copy)), i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
        i.events.retain(|e| !matches!(e, egui::Event::Copy | egui::Event::Paste(_)));
        had
    });
    ctx.input_mut(|i| {
        for (k, key) in keys.iter().enumerate() {
            if crate::keys::take(i, key) {
                brush = Some(Brush::Colour(k));
            }
        }
        if crate::keys::take(i, "siren.custom") {
            brush = Some(Brush::Custom);
        }
        if crate::keys::take(i, "siren.erase") {
            brush = Some(Brush::Erase);
        }
    });
    if let Some(b) = brush {
        st.lighting.grid.brush = b;
    }
    let (space, enter, del, esc, l, r, u, d, shift) = ctx.input_mut(|i| {
        let sh = i.modifiers.shift;
        (
            crate::keys::take(i, "siren.play"),
            crate::keys::take(i, "siren.paint"),
            crate::keys::take(i, "siren.clear"),
            crate::keys::take(i, "siren.cancel"),
            crate::keys::take(i, "siren.left"),
            crate::keys::take(i, "siren.right"),
            crate::keys::take(i, "siren.up"),
            crate::keys::take(i, "siren.down"),
            sh,
        )
    });
    if space {
        lp::toggle_play(st);
    }
    let gu = &mut st.lighting.grid;
    let (mut c, mut s) = gu.cursor;
    c = c.min(n - 1);
    let old = (c, s);
    if l {
        c = c.saturating_sub(1);
    }
    if r {
        c = (c + 1).min(n - 1);
    }
    if u {
        s = s.saturating_sub(1);
    }
    if d {
        s = (s + 1).min(31);
    }
    if (c, s) != old || l || r || u || d {
        if shift {
            let anchor = gu.rect.map(|rc| if (rc.c0, rc.s0) == old { (rc.c1, rc.s1) } else { (rc.c0, rc.s0) }).unwrap_or(old);
            gu.rect = Some(CellRect::new(anchor, (c, s)));
        }
        gu.cursor = (c, s);
    }
    if esc {
        if gu.rect.is_some() {
            gu.rect = None;
        } else if gu.focus {
            gu.focus = false;
        } else {
            st.lighting.sel.clear();
        }
    }
    if enter {
        let lit = carcols::seq_bit(g::shown_bits(&cx.s.sirens[cx.cols[c]]), s);
        let on = st.lighting.grid.brush_argb().is_some() && !lit;
        st.lighting.grid.stroke += 1;
        paint(st, &cx, &[(c, s)], on, None, Pos2::ZERO);
    }
    if del {
        apply_rect(st, &cx, RectOp::Clear);
    }
    if copy_ev {
        copy(st, &cx);
        if st.lighting.grid.rect.is_some() {
            // with an empty clipboard egui reports no Ctrl+V at all
            ctx.copy_text(st.status.clone());
        }
    }
    if paste_ev {
        paste(st, &cx);
    }
}

/// Focus mode: the grid fills the window (menu bar and dock hidden).
pub fn focus_ui(st: &mut State, ui: &mut egui::Ui) {
    crate::lighting_panel::tick(st, ui.ctx());
    egui::CentralPanel::default().frame(egui::Frame::new().fill(BG()).inner_margin(egui::Margin::same(12))).show(ui, |ui| grid_ui(st, ui));
}

// ------------------------------------------------------------------------------ scripted input

/// Expand one `--siren-grid-script` item into per-frame raw input events (real pointer / key
/// events, so the grid's own interaction code runs). Items (visual columns / steps 1-based):
/// `stroke:C,S0-S1[,C2]` (left drag), `erase:C,S0-S1[,C2]` (right drag),
/// `select:C0-C1,S0-S1` (Ctrl+drag), `head:C` (header click, `shead:C` with Shift),
/// `key:[ctrl+|shift+]NAME` (tab space escape enter delete e 0..7 z y left right up down),
/// `copy`, `paste`, `wait:N`, `dump` (log the patterns + undo depth).
fn expand(item: &str, p: &Probe) -> Result<Vec<Vec<egui::Event>>, String> {
    use egui::Event as E;
    let (k, v) = item.split_once(':').unwrap_or((item, ""));
    let cell = |c: usize, s: usize| -> Result<Pos2, String> {
        let x = *p.col_x.get(c.wrapping_sub(1)).ok_or(format!("{item}: no column {c}"))?;
        Ok(Pos2::new(x, p.cells_y + (s as f32 - 0.5) * p.row_h))
    };
    let btn = |pos: Pos2, b: PointerButton, down: bool, m: Modifiers| E::PointerButton { pos, button: b, pressed: down, modifiers: m };
    let num = |s: &str| s.trim().parse::<usize>().map_err(|_| format!("{item}: bad number {s}"));
    let range = |s: &str| -> Result<(usize, usize), String> {
        match s.split_once('-') {
            Some((a, b)) => Ok((num(a)?, num(b)?)),
            None => Ok((num(s)?, num(s)?)),
        }
    };
    let drag = |a: Pos2, b: Pos2, button: PointerButton, m: Modifiers, n: usize| -> Vec<Vec<egui::Event>> {
        let mut f = vec![vec![E::ModifiersChanged(m), E::PointerMoved(a)], vec![btn(a, button, true, m)]];
        for i in 1..=n {
            let t = i as f32 / n as f32;
            f.push(vec![E::PointerMoved(a + (b - a) * t)]);
        }
        f.push(vec![btn(b, button, false, m)]);
        f.push(vec![E::ModifiersChanged(Modifiers::NONE)]);
        f.push(vec![]);
        f
    };
    Ok(match k {
        "stroke" | "erase" => {
            let parts: Vec<&str> = v.split(',').collect();
            let c0 = num(parts.first().copied().unwrap_or(""))?;
            let (s0, s1) = range(parts.get(1).copied().unwrap_or(""))?;
            let c1 = parts.get(2).map(|x| num(x)).transpose()?.unwrap_or(c0);
            let b = if k == "erase" { PointerButton::Secondary } else { PointerButton::Primary };
            // few move frames: fast drags must still paint every cell (line interpolation)
            drag(cell(c0, s0)?, cell(c1, s1)?, b, Modifiers::NONE, 3)
        }
        "select" => {
            let (cs, ss) = v.split_once(',').ok_or(format!("{item}: select:C0-C1,S0-S1"))?;
            let ((c0, c1), (s0, s1)) = (range(cs)?, range(ss)?);
            drag(cell(c0, s0)?, cell(c1, s1)?, PointerButton::Primary, Modifiers::COMMAND, 4)
        }
        "head" | "shead" => {
            let c = num(v)?;
            let x = *p.col_x.get(c.wrapping_sub(1)).ok_or(format!("{item}: no column {c}"))?;
            let pos = Pos2::new(x, p.head_y);
            let m = if k == "shead" { Modifiers::SHIFT } else { Modifiers::NONE };
            vec![vec![E::ModifiersChanged(m), E::PointerMoved(pos)], vec![btn(pos, PointerButton::Primary, true, m)], vec![btn(pos, PointerButton::Primary, false, m)], vec![E::ModifiersChanged(Modifiers::NONE)], vec![]]
        }
        "key" => {
            let (m, name) = match v.split_once('+') {
                Some(("ctrl", n)) => (Modifiers::COMMAND, n),
                Some(("shift", n)) => (Modifiers::SHIFT, n),
                _ => (Modifiers::NONE, v),
            };
            let key = match name {
                "tab" => Key::Tab,
                "space" => Key::Space,
                "escape" | "esc" => Key::Escape,
                "enter" => Key::Enter,
                "delete" | "del" => Key::Delete,
                "left" => Key::ArrowLeft,
                "right" => Key::ArrowRight,
                "up" => Key::ArrowUp,
                "down" => Key::ArrowDown,
                n => Key::from_name(&n.to_ascii_uppercase()).or_else(|| Key::from_name(n)).ok_or(format!("{item}: unknown key {n}"))?,
            };
            let ev = |pressed| E::Key { key, physical_key: None, pressed, repeat: false, modifiers: m };
            vec![vec![E::ModifiersChanged(m), ev(true)], vec![ev(false), E::ModifiersChanged(Modifiers::NONE)], vec![]]
        }
        "copy" => vec![vec![E::Copy], vec![]],
        "paste" => vec![vec![E::Paste(String::new())], vec![]],
        "wait" => vec![vec![]; num(v)?.max(1)],
        "dump" => vec![],
        _ => return Err(format!("unknown script item {item}")),
    })
}

/// Called from `eframe::App::raw_input_hook`: feeds the next scripted frame. Returns true while
/// the script runs (the screenshot automation waits for it). Also takes Tab away from egui's
/// focus navigation while the grid is on screen (egui moves focus in `begin_pass`, before any
/// widget code could consume the key; a focused button would then eat Space).
pub fn script_input(st: &mut State, ctx: &egui::Context, raw: &mut egui::RawInput) -> bool {
    let running = script_feed(st, raw);
    let gu = &mut st.lighting.grid;
    if (gu.shown || gu.focus) && !ctx.text_edit_focused() {
        let presses = raw.events.iter().filter(|e| matches!(e, egui::Event::Key { key: Key::Tab, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none())).count();
        raw.events.retain(|e| !matches!(e, egui::Event::Key { key: Key::Tab, modifiers, .. } if modifiers.is_none()));
        if presses > 0 {
            gu.tab_pending = true;
        }
    }
    running
}

fn script_feed(st: &mut State, raw: &mut egui::RawInput) -> bool {
    loop {
        if let Some(f) = st.lighting.grid.frames.pop_front() {
            raw.events.extend(f);
            return true;
        }
        let Some(item) = st.lighting.grid.script.front().cloned() else { return false };
        let Some(p) = st.lighting.grid.probe.clone() else { return true }; // grid not drawn yet
        st.lighting.grid.script.pop_front();
        if item == "dump" {
            let line = dump(st);
            st.lighting.grid.script_log.push(line);
            continue;
        }
        match expand(&item, &p) {
            Ok(f) => {
                st.lighting.grid.script_log.push(format!("script {item}"));
                st.lighting.grid.frames.extend(f);
            }
            Err(e) => st.lighting.grid.script_log.push(format!("script: {e}")),
        }
    }
}

pub fn script_running(st: &State) -> bool {
    !st.lighting.grid.script.is_empty() || !st.lighting.grid.frames.is_empty()
}

/// One log line: undo depth + last undo label, brush, selection, prompt, focus, every column's
/// pattern (visual order) and colour.
fn dump(st: &mut State) -> String {
    let undo = format!("undo depth {} ({})", st.history.undo_depth(), st.history.undo_label().unwrap_or_default());
    let gu = &st.lighting.grid;
    let head = format!(
        "{undo}; brush {:?}; focus {}; rect {:?}; cursor {:?}; prompt {:?}; playing {}",
        gu.brush,
        gu.focus,
        gu.rect.map(|r| (r.c0 + 1, r.c1 + 1, r.s0 + 1, r.s1 + 1)),
        (gu.cursor.0 + 1, gu.cursor.1 + 1),
        gu.prompt.as_ref().map(|p| (p.row + 1, carcols::fmt_color(p.argb), p.steps.iter().map(|s| s + 1).collect::<Vec<_>>())),
        st.lighting.playing
    );
    let sel: Vec<usize> = st.lighting.sel.iter().map(|r| r + 1).collect();
    let Some(cx) = context(st) else { return head };
    let cols: Vec<String> = cx.cols.iter().take(6).map(|&r| format!("s{}={} {}", r + 1, carcols::seq_to_bits(g::shown_bits(&cx.s.sirens[r])), colour_name(cx.s.sirens[r].color))).collect();
    format!("dump: {head}; selected sirens {sel:?}; first columns {}", cols.join(" | "))
}

// ------------------------------------------------------------------------------ automation

/// CLI: `--siren-grid-layout`, `--siren-col-colour`, `--siren-brush`,
/// `--siren-generate`, `--siren-paint`, `--siren-grid-select`, `--siren-grid-focus`.
pub fn apply_cli(st: &mut State) -> Vec<String> {
    let a = st.args.clone();
    let mut log = Vec::new();
    if st.scene.as_ref().and_then(|s| s.doc.as_ref()).is_none() {
        return log;
    }
    if let Some(spec) = &a.siren_grid_layout {
        let cur = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| GridLayout::parse(d.prop(g::LAYOUT_PROP))).unwrap_or_default();
        match g::parse_layout(spec, &cur) {
            Ok(l) => {
                set_layout(st, &l);
                log.push(format!("grid layout {}", l.to_json()));
            }
            Err(e) => log.push(format!("--siren-grid-layout: {e}")),
        }
    }
    if let Some(b) = &a.siren_brush {
        match g::parse_brush(b) {
            Some(None) => st.lighting.grid.brush = Brush::Erase,
            Some(Some(c)) => match g::PALETTE.iter().position(|p| p.argb == c) {
                Some(k) => st.lighting.grid.brush = Brush::Colour(k),
                None => {
                    st.lighting.grid.custom = c;
                    st.lighting.grid.brush = Brush::Custom;
                }
            },
            None => log.push(format!("--siren-brush {b}: unknown colour")),
        }
    }
    for spec in &a.siren_col_colour {
        // "1-6=red;7-12=blue" (visual columns)
        let Some(cx) = context(st) else { break };
        let mut s = cx.s.clone();
        for item in spec.split(';').map(str::trim).filter(|x| !x.is_empty()) {
            let Some((cols, c)) = item.split_once('=') else { continue };
            match (g::parse_ranges(cols, cx.cols.len()), g::parse_brush(c)) {
                (Some(v), Some(Some(argb))) => {
                    for k in v {
                        s.sirens[cx.cols[k - 1]].color = argb;
                    }
                }
                _ => log.push(format!("--siren-col-colour {item}: expected COLS=colour")),
            }
        }
        if s != cx.s {
            lp::set_sirens(st, &s, None);
            log.push(format!("column colours {spec}"));
        }
    }
    for spec in &a.siren_facing {
        let Some(cx) = context(st) else { break };
        match g::parse_facing(spec, cx.cols.len()) {
            Ok(items) => {
                let mut s = cx.s.clone();
                for (cols, deg) in items {
                    for k in cols {
                        g::set_facing(&mut s.sirens[cx.cols[k - 1]], deg.to_radians());
                    }
                }
                if s != cx.s {
                    lp::set_sirens(st, &s, None);
                }
                log.push(format!("facing {spec}"));
            }
            Err(e) => log.push(format!("--siren-facing: {e}")),
        }
    }
    for spec in &a.siren_generate {
        let Some(cx) = context(st) else { break };
        match g::parse_generate(spec, cx.cols.len()) {
            Ok(gs) => {
                st.lighting.grid.phase = gs.phase;
                st.lighting.grid.per_group = gs.per_group;
                let saved = (st.lighting.grid.rect, st.lighting.sel.clone());
                if let Some(cols) = &gs.cols {
                    st.lighting.grid.rect = None;
                    st.lighting.sel = cols.iter().filter_map(|&k| cx.cols.get(k - 1).copied()).collect();
                }
                let n = apply_generator(st, &cx, gs.gen);
                if gs.cols.is_some() {
                    (st.lighting.grid.rect, st.lighting.sel) = saved;
                }
                log.push(format!("generator {spec}: {n} columns"));
            }
            Err(e) => log.push(format!("--siren-generate {spec}: {e}")),
        }
    }
    for spec in &a.siren_paint {
        let Some(cx) = context(st) else { break };
        match g::parse_paint(spec, cx.cols.len()) {
            Ok(items) => {
                for it in items {
                    let Some(cx) = context(st) else { break };
                    let saved = st.lighting.grid.brush;
                    let saved_c = st.lighting.grid.custom;
                    if let Some(b) = it.brush {
                        match b {
                            None => st.lighting.grid.brush = Brush::Erase,
                            Some(c) => {
                                st.lighting.grid.custom = c;
                                st.lighting.grid.brush = Brush::Custom;
                            }
                        }
                    }
                    let cols: Vec<usize> = if it.by_siren { it.cols.iter().filter_map(|&n| cx.vis_col_of_row(n - 1)).collect() } else { it.cols.iter().map(|&k| k - 1).filter(|&k| k < cx.cols.len()).collect() };
                    let cells: Vec<(usize, usize)> = cols.iter().flat_map(|&c| it.steps.iter().map(move |&s| (c, s - 1))).collect();
                    let on = st.lighting.grid.brush_argb().is_some();
                    st.lighting.grid.stroke += 1;
                    let anchor = Pos2::ZERO; // placed at the column header when drawn
                    paint(st, &cx, &cells, on, None, anchor);
                    if let Some(p) = &st.lighting.grid.prompt {
                        log.push(format!("--siren-paint {spec}: siren {} needs 'Recolour column' ({} -> {})", p.row + 1, colour_name(cx.s.sirens[p.row].color), colour_name(p.argb)));
                    }
                    if it.brush.is_some() {
                        st.lighting.grid.brush = saved;
                        st.lighting.grid.custom = saved_c;
                    }
                }
                log.push(format!("painted {spec}"));
            }
            Err(e) => log.push(format!("--siren-paint: {e}")),
        }
    }
    if let Some(spec) = &a.siren_grid_select {
        // "cols=1-4,steps=1-8" (visual columns; steps default all)
        if let Some(cx) = context(st) {
            let mut cols = (1..=cx.cols.len()).collect::<Vec<_>>();
            let mut steps = (1..=32).collect::<Vec<_>>();
            for kv in spec.split(',') {
                if let Some((k, v)) = kv.split_once('=') {
                    match k.trim() {
                        "cols" | "col" => cols = g::parse_ranges(v, cx.cols.len()).unwrap_or(cols),
                        "steps" => steps = g::parse_ranges(v, 32).unwrap_or(steps),
                        _ => {}
                    }
                }
            }
            if let (Some(&c0), Some(&c1), Some(&s0), Some(&s1)) = (cols.first(), cols.last(), steps.first(), steps.last()) {
                st.lighting.grid.rect = Some(CellRect { c0: c0 - 1, c1: c1 - 1, s0: s0 - 1, s1: s1 - 1 });
                st.lighting.grid.cursor = (c0 - 1, s0 - 1);
                st.lighting.grid.kb = true;
                log.push(format!("grid selection cols {c0}-{c1} steps {s0}-{s1}"));
            }
        }
    }
    if a.siren_grid_focus {
        st.lighting.grid.focus = true;
    }
    for s in &a.siren_grid_script {
        st.lighting.grid.script.extend(s.split(';').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string));
    }
    if let Some(cx) = context(st) {
        log.push(format!("grid: {} columns ({} spacers), {}", cx.cols.len(), cx.view.slots.len() - cx.cols.len(), cx.attention.headline()));
        let order: Vec<String> = cx.view.slots.iter().map(|s| match s {
            Slot::Siren(r) => format!("{}", r + 1),
            Slot::Spacer => "|".into(),
        }).collect();
        log.push(format!("grid order (seen from {}): {} groups {:?}", if cx.layout.flip { "front" } else { "rear" }, order.join(" "), cx.view.groups));
    }
    log
}
