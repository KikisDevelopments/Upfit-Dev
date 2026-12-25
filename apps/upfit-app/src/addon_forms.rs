//! Generic add-on form renderer: draws any [`upfit_sdk::FormSpec`] over its JSON data
//! (sections, text / bool / int / float / enum / extra / extras / siren / colour fields, lists as
//! tables or row cards with add / remove / duplicate / reorder), per-field help, inline
//! validation (host-side type/range checks + the add-on validator's findings mapped onto the
//! field / list row they name). Pure helpers (row ops, issue mapping, item labels, the commit
//! debounce) are unit-tested; the add-on never draws widgets itself.
//!
//! Commit model: widgets edit a working copy; discrete changes (checkbox, combo, row ops) commit
//! at once, typing / dragging commits after [`QUIET_MS`] without changes (or on focus loss) -> one
//! undo step per commit (the caller turns the whole data object into one `SetSceneProp`).

use std::collections::BTreeMap;
use std::time::Instant;

use eframe::egui::{self, Color32, CornerRadius, FontId, RichText, Sense, Stroke, Vec2};
use serde_json::{json, Value};
use upfit_sdk::{Field, FieldKind, FormSpec, Severity};

use crate::theme::{ACCENT, BG_INPUT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};

#[allow(non_snake_case)]

pub fn RED() -> Color32 {

    crate::theme::error_or(Color32::from_rgb(0xFF, 0x5A, 0x52))

}
#[allow(non_snake_case)]
pub fn GREEN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x8A))
}

/// Typing / dragging is committed this long after the last change.
pub const QUIET_MS: u128 = 600;

/// Model lists the extra / siren pickers offer (from the host context).
#[derive(Clone, Debug, Default)]
pub struct ModelLists {
    /// (number, label) e.g. (1, "extra_1 · light")
    pub extras: Vec<(u32, String)>,
    pub sirens: Vec<(u32, String)>,
    /// v1.1 `node` fields: every node name, scene order (duplicates removed).
    pub nodes: Vec<String>,
    /// what `readonly` fields look their text up in
    pub ctx: Option<std::sync::Arc<upfit_sdk::VehicleContext>>,
    /// texts already looked up, by path
    pub texts: std::sync::Arc<std::sync::Mutex<BTreeMap<String, String>>>,
}

impl ModelLists {
    /// Text of a `readonly` field.
    pub fn read_only(&self, path: &str) -> String {
        let Some(c) = &self.ctx else { return String::new() };
        self.texts.lock().unwrap().entry(path.to_string()).or_insert_with(|| upfit_addons::read_only(c, path)).clone()
    }
}

/// The stored value of a field; a `readonly` field has none and must not leave one behind.
fn slot<'a>(obj: &'a mut serde_json::Map<String, Value>, f: &Field, none: &'a mut Value) -> &'a mut Value {
    if f.stored() {
        obj.entry(f.id.clone()).or_insert_with(|| f.default_value())
    } else {
        none
    }
}

// ------------------------------------------------------------------------------------- pure

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowOp {
    Add,
    Remove(usize),
    Up(usize),
    Down(usize),
    Duplicate(usize),
}

/// Apply a list-row operation. `new_item` is the row a fresh Add starts with; `max` caps Add /
/// Duplicate, `min` protects Remove. Returns true when the list changed.
pub fn row_op(rows: &mut Vec<Value>, op: RowOp, new_item: &Value, min: Option<usize>, max: Option<usize>) -> bool {
    let full = max.is_some_and(|m| rows.len() >= m);
    match op {
        RowOp::Add if !full => {
            rows.push(new_item.clone());
            true
        }
        RowOp::Duplicate(i) if !full && i < rows.len() => {
            let r = rows[i].clone();
            rows.insert(i + 1, r);
            true
        }
        RowOp::Remove(i) if i < rows.len() && !min.is_some_and(|m| rows.len() <= m) => {
            rows.remove(i);
            true
        }
        RowOp::Up(i) if i > 0 && i < rows.len() => {
            rows.swap(i - 1, i);
            true
        }
        RowOp::Down(i) if i + 1 < rows.len() => {
            rows.swap(i, i + 1);
            true
        }
        _ => false,
    }
}

/// Row title from a list's `item_label` template (`"Stage {key}: {label}"`); empty -> "Row N".
pub fn item_label(template: &str, row: &Value, index: usize) -> String {
    if template.trim().is_empty() {
        return format!("Row {}", index + 1);
    }
    let mut out = String::new();
    let mut rest = template;
    while let Some(a) = rest.find('{') {
        out.push_str(&rest[..a]);
        match rest[a..].find('}') {
            Some(b) => {
                let key = &rest[a + 1..a + b];
                let v = row.get(key).map(value_text).unwrap_or_default();
                out.push_str(&v);
                rest = &rest[a + b + 1..];
            }
            None => {
                out.push_str(&rest[a..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    let t = out.trim().to_string();
    if t.is_empty() { format!("Row {}", index + 1) } else { t }
}

/// Short text of a JSON value for labels.
pub fn value_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(value_text).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// One inline message under a field / list row.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub severity: Severity,
    pub text: String,
    /// validator code (`ULC/E1`), empty for host checks
    pub code: String,
}

/// Issues keyed by field path: `field`, `field[3]` (a list row), `field[3].sub` (a cell);
/// `""` = form level (validator findings without a field).
pub type Issues = BTreeMap<String, Vec<Issue>>;

pub fn path(field: &str, item: Option<usize>, sub: Option<&str>) -> String {
    match (item, sub) {
        (Some(i), Some(s)) => format!("{field}[{i}].{s}"),
        (Some(i), None) => format!("{field}[{i}]"),
        _ => field.to_string(),
    }
}

/// Host-side checks (type / range / required / row count) placed on the exact cell.
pub fn host_issues(form: &FormSpec, data: &Value) -> Issues {
    let mut out = Issues::new();
    let mut push = |p: String, text: String| out.entry(p).or_default().push(Issue { severity: Severity::Error, text, code: String::new() });
    for f in form.fields() {
        let v = data.get(&f.id).cloned().unwrap_or_else(|| f.default_value());
        match (&f.kind, v.as_array()) {
            (FieldKind::List { fields, min, max, .. }, Some(rows)) => {
                if min.is_some_and(|m| rows.len() < m) || max.is_some_and(|m| rows.len() > m) {
                    push(f.id.clone(), format!("{} rows (allowed {}..{})", rows.len(), min.unwrap_or(0), max.map(|x| x.to_string()).unwrap_or_default()));
                }
                for (i, row) in rows.iter().enumerate() {
                    for sf in fields {
                        for p in sf.check(row.get(&sf.id).unwrap_or(&Value::Null)) {
                            push(path(&f.id, Some(i), Some(&sf.id)), strip_label(&p, &sf.label));
                        }
                    }
                }
            }
            _ => {
                for p in f.check(&v) {
                    push(f.id.clone(), strip_label(&p, &f.label));
                }
            }
        }
    }
    out
}

fn strip_label(p: &str, label: &str) -> String {
    p.strip_prefix(&format!("{label}: ")).unwrap_or(p).to_string()
}

/// Merge the add-on validator's findings for `form_id` into `issues` (field / row / form level).
pub fn add_findings(issues: &mut Issues, form_id: &str, first_form: bool, findings: &[upfit_sdk::Finding]) {
    for f in findings {
        let mine = match &f.form {
            Some(x) => x == form_id,
            // findings without a form belong to the first form of the add-on
            None => first_form,
        };
        if !mine {
            continue;
        }
        let p = match &f.field {
            Some(fd) => path(fd, f.item, None),
            None => String::new(),
        };
        issues.entry(p).or_default().push(Issue { severity: f.severity, text: f.message.clone(), code: f.code.clone() });
    }
}

/// Commit debounce: discrete changes commit on the next tick, continuous ones (typing,
/// dragging) after [`QUIET_MS`] of no change while not interacting.
#[derive(Clone, Debug, Default)]
pub struct Debounce {
    pub since: Option<Instant>,
    pub immediate: bool,
}

impl Debounce {
    pub fn touch(&mut self, now: Instant, discrete: bool) {
        self.since = Some(now);
        self.immediate |= discrete;
    }
    pub fn pending(&self) -> bool {
        self.since.is_some()
    }
    /// `interacting` = a pointer drag is in progress on a form widget.
    pub fn ready(&self, now: Instant, interacting: bool) -> bool {
        match self.since {
            None => false,
            Some(_) if self.immediate => true,
            Some(t) => !interacting && now.duration_since(t).as_millis() >= QUIET_MS,
        }
    }
    pub fn clear(&mut self) {
        *self = Debounce::default();
    }
}

/// `#RRGGBB` -> rgb.
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([p(0)?, p(2)?, p(4)?])
}

pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

// --------------------------------------------------------------------------------- widgets

/// What a render pass changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    pub any: bool,
    /// a discrete change (commit now)
    pub discrete: bool,
    /// a pointer drag / text focus is active on a form widget (hold the commit)
    pub interacting: bool,
}

impl Changed {
    fn mark(&mut self, r: &egui::Response, discrete: bool) {
        if r.changed() {
            self.any = true;
            self.discrete |= discrete;
        }
        if r.dragged() || r.has_focus() {
            self.interacting = true;
        }
        if r.lost_focus() && self.any {
            self.discrete = true;
        }
    }
}

pub fn chip(ui: &mut egui::Ui, t: &str, c: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(t.to_string(), FontId::new(10.0, crate::theme::bold()), c);
    let (r, resp) = ui.allocate_exact_size(g.size() + Vec2::new(10.0, 3.0), Sense::click());
    ui.painter().rect_filled(r, CornerRadius::same(3), c.gamma_multiply(0.16));
    ui.painter().galley(r.min + Vec2::new(5.0, 1.5), g, c);
    resp
}

pub fn sev_color(s: Severity) -> Color32 {
    match s {
        Severity::Error => RED(),
        Severity::Warning => ORANGE(),
        Severity::Info => TEXT_DIM(),
    }
}

fn help_mark(ui: &mut egui::Ui, help: &str) {
    if help.is_empty() {
        return;
    }
    let (r, resp) = ui.allocate_exact_size(Vec2::new(13.0, 13.0), Sense::hover());
    ui.painter().circle_stroke(r.center(), 5.5, Stroke::new(1.0, TEXT_FAINT()));
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "?", FontId::new(9.0, crate::theme::bold()), TEXT_DIM());
    resp.on_hover_text(help);
}

fn issue_lines(ui: &mut egui::Ui, list: Option<&Vec<Issue>>) {
    let Some(list) = list else { return };
    for i in list {
        let code = if i.code.is_empty() { String::new() } else { format!("{} · ", i.code) };
        ui.add(egui::Label::new(RichText::new(format!("{}{code}{}", if i.severity == Severity::Error { "✖ " } else if i.severity == Severity::Warning { "⚠ " } else { "ℹ " }, i.text)).size(10.5).color(sev_color(i.severity))).wrap());
    }
}

/// Width of the widget column for the field layout at `w` (two columns from 440 pt).
fn label_width(w: f32) -> Option<f32> {
    (w >= 440.0).then(|| (w * 0.32).clamp(130.0, 220.0))
}

thread_local! {
    /// Field id the next form pass scrolls to (finding chip / `--addon-focus`).
    /// (field id, passes left): repeated for a few passes because the first layout pass does not
    /// know the full content height yet.
    static SCROLL_TO: std::cell::RefCell<Option<(String, u32)>> = const { std::cell::RefCell::new(None) };
}

/// Ask the form renderer to scroll field `id` (a top-level field id) into view once.
pub fn request_scroll(id: &str) {
    SCROLL_TO.with(|s| *s.borrow_mut() = Some((id.to_string(), 8)));
}

/// Render one form over `data` (an object; missing fields shown with their defaults).
pub fn form_ui(ui: &mut egui::Ui, form: &FormSpec, data: &mut Value, issues: &Issues, lists: &ModelLists, salt: &str) -> Changed {
    let mut ch = Changed::default();
    if !data.is_object() {
        *data = json!({});
    }
    if let Some(list) = issues.get("") {
        egui::Frame::new().fill(RED().gamma_multiply(0.08)).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            issue_lines(ui, Some(list));
        });
        ui.add_space(4.0);
    }
    if !form.help.is_empty() {
        ui.add(egui::Label::new(RichText::new(&form.help).size(11.0).color(TEXT_DIM())).wrap());
        ui.add_space(2.0);
    }
    for sec in &form.sections {
        let id = ui.make_persistent_id((salt, &form.id, &sec.id));
        let mut section = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, !sec.collapsed);
        // a finding that points into a closed section opens it
        if SCROLL_TO.with(|s| s.borrow().as_ref().is_some_and(|(want, _)| sec.fields.iter().any(|f| f.id == *want))) {
            section.set_open(true);
        }
        section
            .show_header(ui, |ui| {
                ui.label(RichText::new(sec.title.to_uppercase()).font(FontId::new(10.5, crate::theme::bold())).color(TEXT_FAINT()));
                help_mark(ui, &sec.help);
                let n: usize = sec.fields.iter().map(|f| count_issues(issues, &f.id)).sum();
                if n > 0 {
                    chip(ui, &format!("{n}"), RED());
                }
            })
            .body(|ui| {
                if !sec.help.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&sec.help).size(10.5).color(TEXT_FAINT())).wrap());
                }
                for f in &sec.fields {
                    let hit = SCROLL_TO.with(|s| {
                        let mut b = s.borrow_mut();
                        match b.as_mut() {
                            Some((id, n)) if *id == f.id => {
                                *n -= 1;
                                if *n == 0 {
                                    *b = None;
                                }
                                true
                            }
                            _ => false,
                        }
                    });
                    if hit {
                        ui.scroll_to_cursor_animation(Some(egui::Align::TOP), egui::style::ScrollAnimation::none());
                        ui.ctx().request_repaint();
                    }
                    let obj = data.as_object_mut().unwrap();
                    let mut none = Value::Null;
                    let v = slot(obj, f, &mut none);
                    field_ui(ui, f, v, issues, lists, &mut ch, &format!("{salt}/{}/{}", form.id, f.id));
                    ui.add_space(3.0);
                }
            });
        ui.add_space(4.0);
    }
    ch
}

fn count_issues(issues: &Issues, field: &str) -> usize {
    issues.iter().filter(|(k, _)| *k == field || k.starts_with(&format!("{field}["))).map(|(_, v)| v.len()).sum()
}

fn field_ui(ui: &mut egui::Ui, f: &Field, v: &mut Value, issues: &Issues, lists: &ModelLists, ch: &mut Changed, salt: &str) {
    if let FieldKind::List { .. } = f.kind {
        list_ui(ui, f, v, issues, lists, ch, salt);
        return;
    }
    let w = ui.available_width();
    let lw = label_width(w);
    let label = |ui: &mut egui::Ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let t = if f.required { format!("{} *", f.label) } else { f.label.clone() };
            ui.add(egui::Label::new(RichText::new(t).size(12.0).color(TEXT())).truncate()).on_hover_text(if f.help.is_empty() { f.id.as_str() } else { f.help.as_str() });
            help_mark(ui, &f.help);
        });
    };
    match lw {
        Some(lw) => {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(lw, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_width(lw);
                    label(ui);
                });
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    value_ui(ui, f, v, lists, ch, salt);
                    issue_lines(ui, issues.get(&f.id));
                });
            });
        }
        None => {
            label(ui);
            value_ui(ui, f, v, lists, ch, salt);
            issue_lines(ui, issues.get(&f.id));
        }
    }
}

/// The editing widget of one (non-list) field, filling the available width.
fn value_ui(ui: &mut egui::Ui, f: &Field, v: &mut Value, lists: &ModelLists, ch: &mut Changed, salt: &str) {
    let w = ui.available_width().clamp(60.0, 520.0);
    ui.push_id(salt, |ui| match &f.kind {
        FieldKind::Text { max_len, multiline, placeholder } => {
            let mut s = v.as_str().unwrap_or_default().to_string();
            let mut te = if *multiline { egui::TextEdit::multiline(&mut s).desired_rows(3) } else { egui::TextEdit::singleline(&mut s) };
            te = te.hint_text(RichText::new(placeholder).color(TEXT_FAINT()));
            if let Some(m) = max_len {
                te = te.char_limit(*m);
            }
            let r = ui.add_sized([w, if *multiline { 54.0 } else { 20.0 }], te);
            crate::ui_script::probe(&format!("addon_field_{}", f.id), r.rect);
            if r.changed() {
                *v = json!(s);
            }
            ch.mark(&r, false);
        }
        FieldKind::Bool => {
            let mut b = v.as_bool().unwrap_or(false);
            let txt = RichText::new(if b { "on" } else { "off" }).size(11.5).color(TEXT_DIM());
            let r = ui.checkbox(&mut b, txt);
            crate::ui_script::probe(&format!("addon_field_{}", f.id), r.rect);
            if r.changed() {
                *v = json!(b);
            }
            ch.mark(&r, true);
        }
        FieldKind::Int { min, max, step } => {
            let mut n = v.as_i64().unwrap_or(0);
            let mut d = egui::DragValue::new(&mut n).speed(step.unwrap_or(1).max(1) as f64 * 0.2);
            if min.is_some() || max.is_some() {
                d = d.range(min.unwrap_or(i64::MIN)..=max.unwrap_or(i64::MAX));
            }
            let r = ui.add_sized([w.min(120.0), 20.0], d);
            if r.changed() {
                *v = json!(n);
            }
            ch.mark(&r, false);
        }
        FieldKind::Float { min, max, step } => {
            let mut n = v.as_f64().unwrap_or(0.0);
            let mut d = egui::DragValue::new(&mut n).speed(step.unwrap_or(0.01) * 0.5).max_decimals(4);
            if min.is_some() || max.is_some() {
                d = d.range(min.unwrap_or(f64::MIN)..=max.unwrap_or(f64::MAX));
            }
            let r = ui.add_sized([w.min(120.0), 20.0], d);
            if r.changed() {
                *v = json!(n);
            }
            ch.mark(&r, false);
        }
        FieldKind::Enum { options } => {
            let cur = v.as_str().unwrap_or_default().to_string();
            let shown = options.iter().find(|o| o.value == cur).map(|o| o.label.clone()).unwrap_or_else(|| if cur.is_empty() { "—".into() } else { format!("{cur} (unknown)") });
            let mut pick = None;
            egui::ComboBox::from_id_salt("enum").width(w.min(260.0)).truncate().selected_text(shown).show_ui(ui, |ui| {
                for o in options {
                    if ui.selectable_label(o.value == cur, &o.label).clicked() {
                        pick = Some(o.value.clone());
                    }
                }
            });
            if let Some(p) = pick.filter(|p| *p != cur) {
                *v = json!(p);
                ch.any = true;
                ch.discrete = true;
            }
        }
        FieldKind::Extra | FieldKind::Siren => {
            let (items, what) = if matches!(f.kind, FieldKind::Extra) { (&lists.extras, "extra") } else { (&lists.sirens, "siren") };
            let cur = v.as_u64().map(|x| x as u32);
            let shown = match cur {
                None => "none".to_string(),
                Some(n) => items.iter().find(|(k, _)| *k == n).map(|(_, l)| l.clone()).unwrap_or_else(|| format!("{what} {n} (not in the model)")),
            };
            let mut pick: Option<Option<u32>> = None;
            egui::ComboBox::from_id_salt("pick").width(w.min(220.0)).truncate().selected_text(shown).show_ui(ui, |ui| {
                if ui.selectable_label(cur.is_none(), "none").clicked() {
                    pick = Some(None);
                }
                for (n, l) in items {
                    if ui.selectable_label(cur == Some(*n), l).clicked() {
                        pick = Some(Some(*n));
                    }
                }
                if items.is_empty() {
                    ui.label(RichText::new(format!("the model has no {what}s")).color(TEXT_FAINT()));
                }
            });
            if let Some(p) = pick.filter(|p| *p != cur) {
                *v = p.map(|n| json!(n)).unwrap_or(Value::Null);
                ch.any = true;
                ch.discrete = true;
            }
        }
        FieldKind::Extras => {
            let mut set: Vec<u32> = v.as_array().map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as u32)).collect()).unwrap_or_default();
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
                let mut nums: Vec<u32> = lists.extras.iter().map(|e| e.0).collect();
                for n in &set {
                    if !nums.contains(n) {
                        nums.push(*n);
                    }
                }
                nums.sort_unstable();
                for n in nums {
                    let on = set.contains(&n);
                    let known = lists.extras.iter().any(|e| e.0 == n);
                    if toggle_chip(ui, on, &format!("{n}"), known).on_hover_text(lists.extras.iter().find(|e| e.0 == n).map(|e| e.1.clone()).unwrap_or_else(|| format!("extra_{n} is not in the model"))).clicked() {
                        if on {
                            set.retain(|x| *x != n);
                        } else {
                            set.push(n);
                            set.sort_unstable();
                        }
                        changed = true;
                    }
                }
                if lists.extras.is_empty() && set.is_empty() {
                    ui.label(RichText::new("the model has no extra_N bones").size(11.0).color(TEXT_FAINT()));
                }
            });
            if changed {
                *v = json!(set);
                ch.any = true;
                ch.discrete = true;
            }
        }
        FieldKind::Color => {
            let s = v.as_str().unwrap_or("#FFFFFF").to_string();
            let mut c = parse_hex(&s).unwrap_or([255, 255, 255]);
            ui.horizontal(|ui| {
                let r = ui.color_edit_button_srgb(&mut c);
                if r.changed() {
                    *v = json!(hex(c));
                }
                ch.mark(&r, false);
                let mut t = s.clone();
                let r = ui.add_sized([78.0, 20.0], egui::TextEdit::singleline(&mut t).font(egui::TextStyle::Monospace));
                if r.changed() && parse_hex(&t).is_some() {
                    *v = json!(t.trim().to_uppercase());
                }
                ch.mark(&r, false);
            });
        }
        FieldKind::Node { filter } => {
            // v1.1: model node by name, searchable combo
            let cur = v.as_str().unwrap_or_default().to_string();
            let mut pick: Option<Option<String>> = None;
            let shown = if cur.is_empty() { "none".to_string() } else if lists.nodes.iter().any(|n| *n == cur) { cur.clone() } else { format!("{cur} (not in the model)") };
            egui::ComboBox::from_id_salt("node").width(w.min(220.0)).truncate().selected_text(shown).height(320.0).show_ui(ui, |ui| {
                if ui.selectable_label(cur.is_empty(), "none").clicked() {
                    pick = Some(None);
                }
                let fl = filter.to_ascii_lowercase();
                for n in lists.nodes.iter().filter(|n| fl.is_empty() || n.to_ascii_lowercase().contains(&fl)) {
                    if ui.selectable_label(*n == cur, n).clicked() {
                        pick = Some(Some(n.clone()));
                    }
                }
            });
            if let Some(p) = pick {
                let nv = p.map(|s| json!(s)).unwrap_or(Value::Null);
                if nv != *v {
                    *v = nv;
                    ch.any = true;
                    ch.discrete = true;
                }
            }
        }
        FieldKind::List { .. } => {}
        FieldKind::ReadOnly { value } => read_only_ui(ui, &f.id, &json!(lists.read_only(value))),
        // a kind this version cannot edit is shown, never a panic
        #[allow(unreachable_patterns)]
        _ => read_only_ui(ui, &f.id, v),
    });
}

/// Label column + this: the value as text that can be selected and copied, not changed.
fn read_only_ui(ui: &mut egui::Ui, id: &str, v: &Value) {
    // a row: the text sits at the height of its label and of the input boxes
    let r = ui.horizontal(|ui| {
        ui.set_min_height(20.0);
        ui.add(egui::Label::new(RichText::new(plain(v)).size(12.0).color(TEXT_DIM())).wrap().selectable(true))
    });
    crate::ui_script::probe(&format!("addon_field_{id}"), r.inner.rect);
}

/// A value as a person reads it.
fn plain(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::String(s) if s.trim().is_empty() => "-".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::Array(a) => a.iter().map(plain).collect::<Vec<_>>().join(", "),
        v => v.to_string(),
    }
}

fn toggle_chip(ui: &mut egui::Ui, on: bool, t: &str, known: bool) -> egui::Response {
    let col = if on { crate::theme::STRONG() } else if known { TEXT() } else { RED() };
    let g = ui.painter().layout_no_wrap(t.to_string(), FontId::new(11.0, crate::theme::bold()), col);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x.max(12.0) + 14.0, 20.0), Sense::click());
    let fill = if on { ACCENT() } else if resp.hovered() { Color32::from_white_alpha(22) } else { BG_INPUT() };
    ui.painter().rect_filled(r, CornerRadius::same(4), fill);
    ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, if on { ACCENT() } else { BORDER() }), egui::StrokeKind::Inside);
    ui.painter().galley(r.center() - g.size() * 0.5, g, col);
    resp
}

fn small_btn(ui: &mut egui::Ui, t: &str, enabled: bool, tip: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(RichText::new(t).size(11.0)).min_size(Vec2::new(20.0, 18.0)).fill(BG_INPUT())).on_hover_text(tip).clicked()
}

/// Column width of a sub-field in table mode.
fn col_width(f: &Field) -> f32 {
    match &f.kind {
        FieldKind::Bool => 46.0,
        FieldKind::Int { .. } | FieldKind::Float { .. } => 70.0,
        FieldKind::Color => 120.0,
        FieldKind::Extras => 150.0,
        FieldKind::Extra | FieldKind::Siren => 110.0,
        // widest option label decides (labels longer than ~30 characters are truncated)
        FieldKind::Enum { options } => (options.iter().map(|o| o.label.chars().count()).max().unwrap_or(8) as f32 * 6.6 + 34.0).clamp(90.0, 230.0),
        FieldKind::Text { multiline: true, .. } => 200.0,
        _ => 130.0,
    }
}

const ROW_TOOLS_W: f32 = 104.0;

/// A `list` field: table (all columns fit) or one card per row (narrow docks).
fn list_ui(ui: &mut egui::Ui, f: &Field, v: &mut Value, issues: &Issues, lists: &ModelLists, ch: &mut Changed, salt: &str) {
    let FieldKind::List { fields, min, max, item_label: tmpl, fixed } = &f.kind else { return };
    let fixed = *fixed;
    if !v.is_array() {
        *v = json!([]);
    }
    let new_item = f.new_item();
    let n = v.as_array().map(|a| a.len()).unwrap_or(0);
    let full = max.is_some_and(|m| n >= m);
    let mut op = None;
    egui::Frame::new().fill(BG_RAISED()).stroke(Stroke::new(1.0, BORDER())).corner_radius(CornerRadius::same(5)).inner_margin(egui::Margin::symmetric(7, 5)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&f.label).font(FontId::new(12.0, crate::theme::bold())).color(TEXT()));
            help_mark(ui, &f.help);
            chip(ui, &format!("{n} row{}", if n == 1 { "" } else { "s" }), TEXT_DIM());
            if !fixed {
                if let Some(m) = max {
                    ui.label(RichText::new(format!("max {m}")).size(10.5).color(TEXT_FAINT()));
                }
                let add = ui.add_enabled(!full, egui::Button::new(RichText::new("+ Add row").size(11.5)).fill(ACCENT().gamma_multiply(0.25)));
                crate::ui_script::probe(&format!("addon_add_{}", f.id), add.rect);
                if add.on_hover_text(if full { "the list is full" } else { "append a row with the default values" }).clicked() {
                    op = Some(RowOp::Add);
                }
            }
        });
        // v1.1 fixed tables: row heads from item_label, no row tools
        let head_w = if fixed {
            let rows_now = v.as_array().cloned().unwrap_or_default();
            let longest = rows_now.iter().enumerate().map(|(i, r)| item_label(tmpl, r, i).chars().count()).max().unwrap_or(6);
            (longest as f32 * 7.2 + 18.0).clamp(60.0, 140.0)
        } else {
            26.0
        };
        let tools_w = if fixed { 0.0 } else { ROW_TOOLS_W };
        issue_lines(ui, issues.get(&f.id));
        let need: f32 = head_w + fields.iter().map(col_width).sum::<f32>() + tools_w + fields.len() as f32 * 6.0;
        let table = ui.available_width() >= need && !fields.iter().any(|s| matches!(s.kind, FieldKind::Text { multiline: true, .. }));
        let rows = v.as_array_mut().unwrap();
        if rows.is_empty() {
            ui.label(RichText::new("No rows yet - press + Add row.").size(11.0).color(TEXT_FAINT()));
        }
        // row-level issues of the table are listed under it (a Grid cell is too narrow to wrap them)
        let mut row_notes: Vec<(String, Vec<Issue>)> = vec![];
        if table && !rows.is_empty() {
            egui::Grid::new(ui.make_persistent_id((salt, "tbl"))).num_columns(fields.len() + if fixed { 1 } else { 2 }).spacing([6.0, 3.0]).striped(true).show(ui, |ui| {
                ui.label(RichText::new(if fixed { "" } else { "#" }).size(10.5).color(TEXT_FAINT()));
                for sf in fields {
                    ui.horizontal(|ui| {
                        ui.set_width(col_width(sf));
                        ui.add(egui::Label::new(RichText::new(&sf.label).size(10.5).color(TEXT_FAINT())).truncate());
                        help_mark(ui, &sf.help);
                    });
                }
                if !fixed {
                    ui.label("");
                }
                ui.end_row();
                let len = rows.len();
                for (i, row) in rows.iter_mut().enumerate() {
                    let row_issues = issues.get(&path(&f.id, Some(i), None));
                    let head_col = if row_issues.is_some_and(|l| l.iter().any(|x| x.severity == Severity::Error)) { RED() } else if row_issues.is_some() { ORANGE() } else if fixed { TEXT() } else { TEXT_DIM() };
                    let head = if fixed { item_label(tmpl, row, i) } else { format!("{}", i + 1) };
                    let r = ui.add_sized([head_w, 18.0], egui::Label::new(RichText::new(if row_issues.is_some() { format!("{head} !") } else { head.clone() }).size(11.0).color(head_col)).truncate());
                    let tip = row_issues.map(|l| l.iter().map(|x| x.text.clone()).collect::<Vec<_>>().join("\n")).unwrap_or_else(|| item_label(tmpl, row, i));
                    r.on_hover_text(tip);
                    if let Some(l) = row_issues {
                        row_notes.push((if fixed { head } else { format!("Row {head}") }, l.clone()));
                    }
                    for sf in fields {
                        if !row.is_object() {
                            *row = json!({});
                        }
                        let mut none = Value::Null;
                        let cell = slot(row.as_object_mut().unwrap(), sf, &mut none);
                        let p = path(&f.id, Some(i), Some(&sf.id));
                        ui.vertical(|ui| {
                            ui.set_width(col_width(sf));
                            value_ui(ui, sf, cell, lists, ch, &format!("{salt}/{i}/{}", sf.id));
                            issue_lines(ui, issues.get(&p));
                        });
                    }
                    if !fixed {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if let Some(o) = row_tools(ui, i, len, full, *min) {
                                op = Some(o);
                            }
                        });
                    }
                    ui.end_row();
                }
            });
            for (head, list) in &row_notes {
                let tagged: Vec<Issue> = list.iter().map(|x| Issue { text: if x.text.starts_with(head.as_str()) { x.text.clone() } else { format!("{head}: {}", x.text) }, ..x.clone() }).collect();
                issue_lines(ui, Some(&tagged));
            }
        } else {
            let len = rows.len();
            for (i, row) in rows.iter_mut().enumerate() {
                egui::Frame::new().fill(BG_INPUT()).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::symmetric(6, 4)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let head = if fixed { item_label(tmpl, row, i) } else { format!("#{}   {}", i + 1, item_label(tmpl, row, i)) };
                        ui.add(egui::Label::new(RichText::new(head).font(FontId::new(11.5, crate::theme::bold())).color(TEXT())).truncate());
                        if fixed {
                            return;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            // right-to-left: draw in reverse order
                            if let Some(o) = row_tools_rtl(ui, i, len, full, *min) {
                                op = Some(o);
                            }
                        });
                    });
                    issue_lines(ui, issues.get(&path(&f.id, Some(i), None)));
                    if !row.is_object() {
                        *row = json!({});
                    }
                    for sf in fields {
                        let mut none = Value::Null;
                        let cell = slot(row.as_object_mut().unwrap(), sf, &mut none);
                        let mut sub = Issues::new();
                        if let Some(l) = issues.get(&path(&f.id, Some(i), Some(&sf.id))) {
                            sub.insert(sf.id.clone(), l.clone());
                        }
                        field_ui(ui, sf, cell, &sub, lists, ch, &format!("{salt}/{i}/{}", sf.id));
                    }
                });
                ui.add_space(3.0);
            }
        }
    });
    if let Some(o) = op {
        if let Some(rows) = v.as_array_mut() {
            if row_op(rows, o, &new_item, *min, *max) {
                ch.any = true;
                ch.discrete = true;
            }
        }
    }
}

fn row_tools(ui: &mut egui::Ui, i: usize, len: usize, full: bool, min: Option<usize>) -> Option<RowOp> {
    let mut op = None;
    if small_btn(ui, "↑", i > 0, "move up") {
        op = Some(RowOp::Up(i));
    }
    if small_btn(ui, "↓", i + 1 < len, "move down") {
        op = Some(RowOp::Down(i));
    }
    if small_btn(ui, "⧉", !full, "duplicate row") {
        op = Some(RowOp::Duplicate(i));
    }
    if small_btn(ui, "✕", !min.is_some_and(|m| len <= m), "remove row") {
        op = Some(RowOp::Remove(i));
    }
    op
}

fn row_tools_rtl(ui: &mut egui::Ui, i: usize, len: usize, full: bool, min: Option<usize>) -> Option<RowOp> {
    let mut op = None;
    if small_btn(ui, "✕", !min.is_some_and(|m| len <= m), "remove row") {
        op = Some(RowOp::Remove(i));
    }
    if small_btn(ui, "⧉", !full, "duplicate row") {
        op = Some(RowOp::Duplicate(i));
    }
    if small_btn(ui, "↓", i + 1 < len, "move down") {
        op = Some(RowOp::Down(i));
    }
    if small_btn(ui, "↑", i > 0, "move up") {
        op = Some(RowOp::Up(i));
    }
    op
}

/// Set `form.field` (or `form.list[i].sub` via `field=list[i].sub`) from CLI text, typed by the
/// field's kind. Returns an error text when the field is unknown or the value does not parse.
pub fn set_from_text(form: &FormSpec, data: &mut Value, field: &str, text: &str) -> Result<(), String> {
    let (top, rest) = match field.split_once('[') {
        Some((a, b)) => (a, Some(b)),
        None => (field, None),
    };
    let f = form.field(top).ok_or_else(|| format!("form {} has no field {top}", form.id))?;
    if !data.is_object() {
        *data = json!({});
    }
    let obj = data.as_object_mut().unwrap();
    if !f.stored() {
        return Err(format!("{} is read-only", f.id));
    }
    let slot = obj.entry(f.id.clone()).or_insert_with(|| f.default_value());
    match (rest, &f.kind) {
        (Some(r), FieldKind::List { fields, .. }) => {
            let (idx, sub) = r.split_once("].").ok_or("expected list[i].field")?;
            let i: usize = idx.parse().map_err(|_| "bad row index")?;
            let sf = fields.iter().find(|x| x.id == sub).ok_or_else(|| format!("list {top} has no field {sub}"))?;
            if !slot.is_array() {
                *slot = json!([]);
            }
            let rows = slot.as_array_mut().unwrap();
            while rows.len() <= i {
                rows.push(f.new_item());
            }
            let cell = rows[i].as_object_mut().ok_or("row is not an object")?;
            cell.insert(sf.id.clone(), typed(sf, text)?);
            Ok(())
        }
        (None, _) => {
            *slot = typed(f, text)?;
            Ok(())
        }
        _ => Err(format!("{top} is not a list")),
    }
}

/// Parse CLI text into a field value.
pub fn typed(f: &Field, t: &str) -> Result<Value, String> {
    let t = t.trim();
    Ok(match &f.kind {
        FieldKind::Text { .. } => json!(t),
        FieldKind::Bool => json!(matches!(t.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")),
        FieldKind::Int { .. } => json!(t.parse::<i64>().map_err(|_| format!("{}: not a whole number: {t}", f.id))?),
        FieldKind::Float { .. } => json!(t.parse::<f64>().map_err(|_| format!("{}: not a number: {t}", f.id))?),
        FieldKind::Enum { .. } => json!(t),
        FieldKind::Extra | FieldKind::Siren => {
            if t.is_empty() || t == "none" {
                Value::Null
            } else {
                json!(t.parse::<u32>().map_err(|_| format!("{}: not a number: {t}", f.id))?)
            }
        }
        FieldKind::Extras => json!(t.split(|c| c == ';' || c == ' ' || c == '+').filter(|s| !s.is_empty()).map(|s| s.parse::<u32>().map_err(|_| format!("{}: bad extra {s}", f.id))).collect::<Result<Vec<_>, _>>()?),
        FieldKind::Color => json!(t.to_uppercase()),
        FieldKind::Node { .. } => {
            if t.is_empty() {
                Value::Null
            } else {
                json!(t)
            }
        }
        FieldKind::List { .. } => serde_json::from_str(t).map_err(|e| format!("{}: list value must be JSON: {e}", f.id))?,
        #[allow(unreachable_patterns)]
        _ => return Err(format!("{} cannot be set", f.id)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Whatever value a field kind unknown to this version carries is readable text.
    #[test]
    fn values_as_plain_text() {
        for (v, t) in [(json!(null), "-"), (json!("a b"), "a b"), (json!(true), "yes"), (json!([1, "x"]), "1, x"), (json!(2.5), "2.5"), (json!({ "a": 1 }), "{\"a\":1}")] {
            assert_eq!(plain(&v), t);
        }
    }

    fn spec() -> FormSpec {
        serde_json::from_value(json!({
            "id": "main", "title": "Main",
            "sections": [{ "id": "s", "title": "S", "fields": [
                { "id": "name", "label": "Name", "type": "text", "required": true, "max_len": 5 },
                { "id": "on", "label": "On", "type": "bool" },
                { "id": "n", "label": "N", "type": "int", "min": 1, "max": 9 },
                { "id": "f", "label": "F", "type": "float", "min": 0.0, "max": 1.0 },
                { "id": "mode", "label": "Mode", "type": "enum", "options": [{ "value": "a", "label": "A" }, { "value": "b", "label": "B" }] },
                { "id": "x", "label": "Extra", "type": "extra" },
                { "id": "xs", "label": "Extras", "type": "extras" },
                { "id": "c", "label": "Colour", "type": "color" },
                { "id": "stages", "label": "Stages", "type": "list", "max": 3, "item_label": "Stage {key}: {label}", "fields": [
                    { "id": "key", "label": "Key", "type": "int", "min": 1, "max": 9, "default": 1 },
                    { "id": "label", "label": "Label", "type": "text", "required": true }
                ]}
            ]}]
        }))
        .unwrap()
    }

    #[test]
    fn field_types_defaults_and_cli_text() {
        let s = spec();
        let mut d = s.defaults();
        assert_eq!(d["on"], json!(false));
        assert_eq!(d["n"], json!(1));
        assert_eq!(d["mode"], json!("a"));
        assert_eq!(d["x"], Value::Null);
        assert_eq!(d["xs"], json!([]));
        assert_eq!(d["c"], json!("#FFFFFF"));
        set_from_text(&s, &mut d, "on", "true").unwrap();
        set_from_text(&s, &mut d, "n", "4").unwrap();
        set_from_text(&s, &mut d, "f", "0.25").unwrap();
        set_from_text(&s, &mut d, "x", "2").unwrap();
        set_from_text(&s, &mut d, "xs", "1;3").unwrap();
        set_from_text(&s, &mut d, "c", "#ff0000").unwrap();
        set_from_text(&s, &mut d, "stages[1].label", "Park").unwrap();
        assert_eq!(d["on"], json!(true));
        assert_eq!(d["n"], json!(4));
        assert_eq!(d["xs"], json!([1, 3]));
        assert_eq!(d["c"], json!("#FF0000"));
        assert_eq!(d["stages"].as_array().unwrap().len(), 2, "row 1 created with a default row 0");
        assert_eq!(d["stages"][1]["label"], json!("Park"));
        assert_eq!(d["stages"][0]["key"], json!(1));
        assert!(set_from_text(&s, &mut d, "n", "x").is_err());
        assert!(set_from_text(&s, &mut d, "nope", "1").is_err());
        assert!(set_from_text(&s, &mut d, "stages[0].zzz", "1").is_err());
        assert_eq!(parse_hex("#4C8DFF"), Some([0x4C, 0x8D, 0xFF]));
        assert_eq!(hex([0x4C, 0x8D, 0xFF]), "#4C8DFF");
        assert_eq!(parse_hex("4C8DFF"), None);
    }

    #[test]
    fn list_row_ops() {
        let item = json!({"key": 1, "label": ""});
        let mut rows = vec![json!({"key": 1, "label": "a"}), json!({"key": 2, "label": "b"})];
        assert!(row_op(&mut rows, RowOp::Down(0), &item, None, Some(3)));
        assert_eq!(rows[0]["label"], json!("b"));
        assert!(row_op(&mut rows, RowOp::Up(1), &item, None, Some(3)));
        assert_eq!(rows[0]["label"], json!("a"));
        assert!(!row_op(&mut rows, RowOp::Up(0), &item, None, Some(3)));
        assert!(!row_op(&mut rows, RowOp::Down(1), &item, None, Some(3)));
        assert!(row_op(&mut rows, RowOp::Duplicate(0), &item, None, Some(3)));
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1]["label"], json!("a"));
        assert!(!row_op(&mut rows, RowOp::Add, &item, None, Some(3)), "max 3");
        assert!(row_op(&mut rows, RowOp::Remove(1), &item, Some(1), Some(3)));
        assert!(row_op(&mut rows, RowOp::Remove(1), &item, Some(1), Some(3)));
        assert!(!row_op(&mut rows, RowOp::Remove(0), &item, Some(1), Some(3)), "min 1");
        assert!(row_op(&mut rows, RowOp::Add, &item, Some(1), Some(3)));
        assert_eq!(rows[1], item);
        assert!(!row_op(&mut rows, RowOp::Remove(7), &item, None, None));
        assert_eq!(item_label("Stage {key}: {label}", &json!({"key": 2, "label": "Park"}), 0), "Stage 2: Park");
        assert_eq!(item_label("", &json!({}), 4), "Row 5");
        assert_eq!(item_label("{label}", &json!({"label": ""}), 0), "Row 1");
        assert_eq!(item_label("Open {brace", &json!({}), 0), "Open {brace");
    }

    #[test]
    fn validation_maps_to_cells_and_findings() {
        let s = spec();
        let mut d = s.defaults();
        set_from_text(&s, &mut d, "name", "toolongname").unwrap();
        set_from_text(&s, &mut d, "n", "12").unwrap();
        set_from_text(&s, &mut d, "c", "red").unwrap();
        set_from_text(&s, &mut d, "stages[0].key", "3").unwrap();
        let mut iss = host_issues(&s, &d);
        assert!(iss["name"][0].text.contains("longer than 5"), "{iss:?}");
        assert!(iss["n"][0].text.contains("outside 1..9"));
        assert!(iss["c"][0].text.contains("#RRGGBB"));
        assert_eq!(iss["stages[0].label"][0].text, "required");
        assert!(!iss.contains_key("on"));
        let f = |form: Option<&str>, field: Option<&str>, item: Option<usize>| upfit_sdk::Finding { severity: Severity::Warning, code: "T/1".into(), message: "m".into(), form: form.map(Into::into), field: field.map(Into::into), item };
        add_findings(&mut iss, "main", true, &[f(Some("main"), Some("stages"), Some(0)), f(None, None, None), f(Some("other"), Some("n"), None), f(Some("main"), Some("x"), None)]);
        assert_eq!(iss["stages[0]"][0].code, "T/1");
        assert_eq!(iss[""].len(), 1, "form-level finding");
        assert_eq!(iss["n"].len(), 1, "other form's finding not merged");
        assert_eq!(iss["x"][0].severity, Severity::Warning);
        assert_eq!(count_issues(&iss, "stages"), 2);
    }

    #[test]
    fn debounce_gives_one_commit_per_burst() {
        let t0 = Instant::now();
        let mut d = Debounce::default();
        assert!(!d.ready(t0, false));
        // typing: 5 changes 100 ms apart
        let mut commits = 0;
        for k in 0..5u64 {
            let now = t0 + Duration::from_millis(k * 100);
            d.touch(now, false);
            if d.ready(now, false) {
                commits += 1;
                d.clear();
            }
        }
        assert_eq!(commits, 0, "no commit while typing");
        let later = t0 + Duration::from_millis(400 + QUIET_MS as u64);
        assert!(!d.ready(later, true), "held while dragging");
        assert!(d.ready(later, false));
        d.clear();
        assert!(!d.pending());
        d.touch(later, true);
        assert!(d.ready(later, true), "discrete change commits at once");
    }
}
