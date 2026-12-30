//! Presets / templates UI on `upfit_library::presets`.
//!
//! * **Library tab ▸ PRESETS** (sidebar group under the asset sections): All presets + one row
//!   per kind (Material, Lighting, Extras plan, Rig / joints, Metadata) with counts; the browser
//!   shows preset cards (kind tile + summary) or a list with search; the details pane has Info
//!   (summary, tags, source, version, Apply to project…, Export .zip…, Remove) and Credits (the
//!   same credits form as assets, `update_preset_meta`). Header: Import preset .zip….
//! * **Contextual entry points** ([`entry`]): Materials editor (selected materials), Lighting tab
//!   and the Siren pattern grid toolbar, Meta tab (vehicle / variations / handling sections),
//!   Meta ▸ Extras (extras planner), Rig tab (joints / limits). Each offers "Save as preset…"
//!   (save dialog: name, description, tags, what to include, credits form) and "Apply my preset ▾"
//!   (searchable list of the presets of that kind; the Lighting tab also lists them next to
//!   the vanilla presets).
//! * **Apply always previews first** ([`PreviewDlg`]): the core's dry run (`preview_apply`) as a
//!   diff (`+` added, `~` changed `from → to`, `-` removed) grouped by target kind, conflicts
//!   (blocking in red, skipped in orange: "24 sirens in preset, project limit 20", "bone X not in
//!   this car"), warnings, options (material: replace by name / add new; lighting: allow over the
//!   limit), Apply / Cancel. Apply = `apply_preset` = ONE journaled `Op::Batch`; the app pushes a
//!   marker step on its own undo stack and Ctrl+Z replays the project's undo back to the core's
//!   `undo_depth_before` (same pattern as the library insert, `library_panel::push_project_mark`).
//! * Presets need a `.upfit` project (they read / write the journaled project); a bare `.z3d`
//!   shows "save as a project first".

use std::path::PathBuf;

use eframe::egui::{self, Color32, FontId, RichText, Sense, Stroke, Vec2};
use upfit_library::presets::{ApplyOptions, ApplyPreview, MaterialMode, PresetBody, PresetDraft, PresetEntry, PresetId, PresetKind, PresetMeta, PresetQuery, PresetSelection};
use upfit_library::{Credits, Error as LibError};

use crate::app::State;
use crate::theme::{ACCENT, BG_INPUT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::theme::chip;

#[allow(non_snake_case)]

fn GREEN() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x6A))

}
#[allow(non_snake_case)]
fn RED() -> Color32 {
    crate::theme::error_or(Color32::from_rgb(0xE5, 0x4B, 0x4B))
}
#[allow(non_snake_case)]
fn VIOLET() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xB0, 0x8C, 0xFF))
}
#[allow(non_snake_case)]
fn TEAL() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x3F, 0xC8, 0xC0))
}
#[allow(non_snake_case)]
fn PINK() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xF0, 0x6E, 0xAA))
}
/// Preset card content width (frame adds 2 x 6 margin).
const CARD_W: f32 = 168.0;

// ------------------------------------------------------------------------------ pure logic

pub fn kind_color(k: PresetKind) -> Color32 {
    match k {
        PresetKind::Material => VIOLET(),
        PresetKind::Lighting => RED(),
        PresetKind::Extras => TEAL(),
        PresetKind::Rig => ORANGE(),
        PresetKind::Meta => PINK(),
    }
}

pub fn kind_short(k: PresetKind) -> &'static str {
    match k {
        PresetKind::Material => "MATERIAL",
        PresetKind::Lighting => "LIGHTING",
        PresetKind::Extras => "EXTRAS",
        PresetKind::Rig => "RIG",
        PresetKind::Meta => "META",
    }
}

/// Search state of the preset browser.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PresetFilter {
    pub text: String,
    pub kind: Option<PresetKind>,
    /// comma / semicolon separated
    pub tags: String,
}

impl PresetFilter {
    pub fn query(&self) -> PresetQuery {
        PresetQuery { kind: self.kind, text: self.text.trim().to_string(), tags: crate::library_panel::parse_list(&self.tags) }
    }
}

/// Counts per kind (sidebar): `[all, material, lighting, extras, rig, meta]`.
pub fn kind_counts(all: &[PresetEntry]) -> [usize; 6] {
    let mut c = [0usize; 6];
    c[0] = all.len();
    for e in all {
        let i = PresetKind::ALL.iter().position(|k| *k == e.preset.meta.kind).unwrap_or(0);
        c[i + 1] += 1;
    }
    c
}

/// One-line summary of a preset body (card / list / picker).
pub fn summary(body: &PresetBody) -> String {
    match body {
        PresetBody::Material(m) => {
            let names: Vec<String> = m.materials.iter().filter_map(|x| x.material.get("name").and_then(|n| n.as_str()).map(str::to_string)).collect();
            let shown = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            format!("{} material{}{} · {} texture{}", m.materials.len(), if m.materials.len() == 1 { "" } else { "s" }, if shown.is_empty() { String::new() } else { format!(" ({shown}{})", if names.len() > 3 { ", …" } else { "" }) }, m.textures.len(), if m.textures.len() == 1 { "" } else { "s" })
        }
        PresetBody::Lighting(l) => {
            let mut parts = vec![];
            if let Some(s) = &l.sirens {
                let rows = s.get("sirens").and_then(|r| r.as_array()).map(|a| a.len()).unwrap_or(0);
                let bpm = s.get("sequencer_bpm").and_then(|b| b.as_u64());
                parts.push(format!("{rows} siren rows{}", bpm.map(|b| format!(" · {b} BPM")).unwrap_or_default()));
            }
            if l.lights.is_some() {
                parts.push("light setting".into());
            }
            if l.siren_grid_layout.is_some() {
                parts.push("grid layout".into());
            }
            if let Some(lim) = l.siren_limit {
                parts.push(format!("made for limit {lim}"));
            }
            if parts.is_empty() {
                "empty".into()
            } else {
                parts.join(" · ")
            }
        }
        PresetBody::Extras(x) => format!("{} extra bone{} · {} flag{}{}", x.bones.len(), if x.bones.len() == 1 { "" } else { "s" }, x.flags.len(), if x.flags.len() == 1 { "" } else { "s" }, if x.required_extras.is_empty() { String::new() } else { format!(" · required {}", x.required_extras.join(" ")) }),
        PresetBody::Rig(r) => {
            let names: Vec<&str> = r.bones.iter().map(|b| b.bone.as_str()).take(4).collect();
            format!("{} bone{} ({}{})", r.bones.len(), if r.bones.len() == 1 { "" } else { "s" }, names.join(", "), if r.bones.len() > 4 { ", …" } else { "" })
        }
        PresetBody::Meta(m) => {
            let mut files: Vec<&str> = m.fields.iter().map(|f| f.file.as_str()).collect();
            files.sort();
            files.dedup();
            format!("{} field{} ({})", m.fields.len(), if m.fields.len() == 1 { "" } else { "s" }, files.join(", "))
        }
    }
}

/// Lamp colours of a lighting preset (ARGB) for the card tile.
pub fn lighting_colors(body: &PresetBody) -> Vec<u32> {
    let PresetBody::Lighting(l) = body else { return vec![] };
    let Some(rows) = l.sirens.as_ref().and_then(|s| s.get("sirens")).and_then(|r| r.as_array()) else { return vec![] };
    rows.iter().filter_map(|r| r.get("color").and_then(|c| c.as_u64())).map(|c| c as u32).collect()
}

/// A line of the preview diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffLine {
    /// Group header: target kind + count.
    Header(String, usize),
    /// `+` added / `~` changed / `-` removed: target, was, now (one line each, already summarised).
    Change(char, String, Option<String>, Option<String>),
    /// Conflict: blocking (apply refuses) or skipped with a warning.
    Conflict { blocking: bool, text: String },
    Warning(String),
}

fn group_title(kind: &str) -> String {
    match kind {
        "material" => "Materials".into(),
        "texture" => "Textures".into(),
        "scene_prop" => "Project settings".into(),
        "node_prop" => "Bones / parts".into(),
        "meta_field" => "Metadata fields".into(),
        k => k.replace('_', " "),
    }
}

fn clip(s: &str, n: usize) -> String {
    let one = s.replace(['\n', '\r'], " ");
    if one.chars().count() > n {
        format!("{}…", one.chars().take(n).collect::<String>())
    } else {
        one
    }
}

/// The preview as diff lines: conflicts first, then the changes grouped by target kind (in the
/// core's order), then warnings. Values are shown as the core wrote them (clipped to one line).
pub fn diff_lines(p: &ApplyPreview) -> Vec<DiffLine> {
    diff_lines_with(p, &|_, v| clip(v, 110))
}

/// [`diff_lines`] with a value describer `(change, raw value) -> one line` (the dialog turns
/// siren / light setting JSON into "name · 24 rows · 220 BPM").
pub fn diff_lines_with(p: &ApplyPreview, describe: &dyn Fn(&upfit_library::presets::PresetChange, &str) -> String) -> Vec<DiffLine> {
    let mut out = vec![];
    let mut cs: Vec<_> = p.conflicts.iter().collect();
    cs.sort_by_key(|c| !c.blocking);
    for c in cs {
        out.push(DiffLine::Conflict { blocking: c.blocking, text: c.message.clone() });
    }
    let mut kinds: Vec<&str> = vec![];
    for c in &p.changes {
        if !kinds.contains(&c.target_kind.as_str()) {
            kinds.push(&c.target_kind);
        }
    }
    for k in kinds {
        let group: Vec<_> = p.changes.iter().filter(|c| c.target_kind == k).collect();
        out.push(DiffLine::Header(group_title(k), group.len()));
        for c in group {
            let sym = match (&c.from, &c.to) {
                (None, Some(_)) => '+',
                (Some(_), None) => '-',
                _ => '~',
            };
            out.push(DiffLine::Change(sym, c.target.clone(), c.from.as_deref().map(|v| describe(c, v)), c.to.as_deref().map(|v| describe(c, v))));
        }
    }
    for w in &p.warnings {
        out.push(DiffLine::Warning(w.clone()));
    }
    out
}

/// One-line summary of a siren / light setting JSON (full or the core's clipped form).
pub fn describe_value(raw: &str) -> String {
    let t = raw.trim();
    if t.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(t) {
            let name = v.get("name").and_then(|n| n.as_str()).map(|n| format!("\"{}\"", clip(n, 40)));
            let mut parts: Vec<String> = name.into_iter().collect();
            if let Some(rows) = v.get("sirens").and_then(|r| r.as_array()) {
                parts.push(format!("{} rows", rows.len()));
                if let Some(b) = v.get("sequencer_bpm").and_then(|b| b.as_u64()) {
                    parts.push(format!("{b} BPM"));
                }
            } else if let Some(o) = v.as_object() {
                parts.push(format!("{} fields", o.len()));
            }
            if let Some(id) = v.get("id").and_then(|i| i.as_u64()) {
                parts.push(format!("id {id}"));
            }
            return parts.join(" · ");
        }
        // the core clips long JSON: keep the name and the size note
        let name = t.split("\"name\":\"").nth(1).and_then(|r| r.split('"').next()).map(|n| format!("\"{}\" · ", clip(n, 40))).unwrap_or_default();
        let size = t.rfind('(').map(|i| t[i..].trim_end_matches(')').trim_start_matches('(').to_string()).filter(|x| x.contains("char")).map(|x| format!("JSON, {x}")).unwrap_or_else(|| "JSON".into());
        return format!("{name}{size}");
    }
    clip(t, 110)
}

/// Plain text of the diff (log / clipboard).
pub fn diff_text(lines: &[DiffLine]) -> String {
    lines
        .iter()
        .map(|l| match l {
            DiffLine::Header(t, n) => format!("{t} ({n})"),
            DiffLine::Change(s, t, f, n) => format!(
                "  {s} {t}{}",
                match (f, n) {
                    (Some(f), Some(n)) => format!(": {f} → {n}"),
                    (None, Some(n)) => format!(": {n}"),
                    (Some(f), None) => format!(": {f}"),
                    (None, None) => String::new(),
                }
            ),
            DiffLine::Conflict { blocking: true, text } => format!("BLOCKED: {text}"),
            DiffLine::Conflict { blocking: false, text } => format!("SKIPPED: {text}"),
            DiffLine::Warning(w) => format!("warning: {w}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Explicit material targets for "Apply preset… on the selected materials": one preset material
/// -> every selected material; as many as selected -> pairwise in order; else none (by name).
pub fn material_targets(preset_names: &[String], selected: &[usize]) -> Vec<(String, usize)> {
    match (preset_names.len(), selected.len()) {
        (_, 0) | (0, _) => vec![],
        (1, _) => selected.iter().map(|&i| (preset_names[0].clone(), i)).collect(),
        (a, b) if a == b => preset_names.iter().cloned().zip(selected.iter().copied()).collect(),
        _ => vec![],
    }
}

pub fn preset_material_names(body: &PresetBody) -> Vec<String> {
    match body {
        PresetBody::Material(m) => m.materials.iter().map(|x| x.material.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string()).collect(),
        _ => vec![],
    }
}

/// `--preset-apply ID[,preview][,mode=add][,over]` -> (id, preview only, options)
pub fn parse_apply(spec: &str) -> (String, bool, ApplyOptions) {
    let mut it = spec.split(',');
    let id = it.next().unwrap_or("").trim().to_string();
    let mut preview = false;
    let mut o = ApplyOptions::default();
    for p in it.map(str::trim) {
        match p {
            "preview" => preview = true,
            "mode=add" | "add" => o.material_mode = MaterialMode::AddNew,
            "mode=replace" => o.material_mode = MaterialMode::ReplaceByName,
            "over" | "allow-over-limit" => o.allow_over_limit = true,
            "sirens-only" => o.sirens_only = true,
            "lights-only" => o.lights_only = true,
            _ => {}
        }
    }
    (id, preview, o)
}

// ------------------------------------------------------------------------------ state

/// Where an entry point lives (decides kind + what "Save as preset" includes).
#[derive(Clone, Debug, PartialEq)]
pub enum EntryCtx {
    /// selected material indices
    Materials(Vec<usize>),
    Lighting,
    Extras,
    /// selected bone (None = every bone with rig props)
    Rig(Option<String>),
    /// meta section label + its fields
    Meta(String, Vec<(String, String)>),
}

impl EntryCtx {
    pub fn kind(&self) -> PresetKind {
        match self {
            EntryCtx::Materials(_) => PresetKind::Material,
            EntryCtx::Lighting => PresetKind::Lighting,
            EntryCtx::Extras => PresetKind::Extras,
            EntryCtx::Rig(_) => PresetKind::Rig,
            EntryCtx::Meta(..) => PresetKind::Meta,
        }
    }
    fn selection(&self) -> PresetSelection {
        let mut s = PresetSelection::all();
        match self {
            EntryCtx::Materials(m) => s.materials = m.clone(),
            EntryCtx::Rig(Some(b)) => s.bones = vec![b.clone()],
            EntryCtx::Meta(_, f) => s.meta_fields = f.clone(),
            _ => {}
        }
        s
    }
    fn describe(&self, st: &State) -> String {
        match self {
            EntryCtx::Materials(m) => {
                let names: Vec<String> = m.iter().filter_map(|&i| st.scene.as_ref().and_then(|s| s.materials.get(i)).map(|x| x.name.clone())).collect();
                if names.is_empty() {
                    "every material of the project".into()
                } else {
                    format!("{} selected material{}: {}", names.len(), if names.len() == 1 { "" } else { "s" }, names.join(", "))
                }
            }
            EntryCtx::Lighting => "siren setting + light setting + siren grid layout".into(),
            EntryCtx::Extras => "extra bones (upfit.extra_flags) + FLAG_EXTRAS_* + requiredExtras".into(),
            EntryCtx::Rig(Some(b)) => format!("bone {b} (joint limit, flags, light id)"),
            EntryCtx::Rig(None) => "every bone with rig properties (joints, flags, light ids)".into(),
            EntryCtx::Meta(l, f) => format!("{l}: {} field{}", f.len(), if f.len() == 1 { "" } else { "s" }),
        }
    }
}

pub struct SaveDialog {
    pub ctx: EntryCtx,
    pub name: String,
    pub description: String,
    pub tags: String,
    pub credits: Credits,
    pub sirens: bool,
    pub lights: bool,
    pub grid_layout: bool,
    pub error: Option<String>,
}

pub struct PreviewDlg {
    pub entry: PresetEntry,
    pub opts: ApplyOptions,
    pub preview: Result<ApplyPreview, String>,
    /// selected materials when opened from the Materials editor
    #[allow(dead_code)]
    pub targets: Vec<usize>,
    pub note: String,
}

#[derive(Default)]
pub struct PresetsUi {
    /// The Library browser shows presets (instead of assets).
    pub mode: bool,
    pub filter: PresetFilter,
    searched: Option<PresetFilter>,
    pub entries: Vec<PresetEntry>,
    pub all: Vec<PresetEntry>,
    pub list_view: bool,
    pub selected: Option<PresetId>,
    pub credits_page: bool,
    edit: Option<PresetMeta>,
    pub save: Option<SaveDialog>,
    pub preview: Option<PreviewDlg>,
    pub last_apply: Option<String>,
    pub log: Vec<String>,
}

impl PresetsUi {
    pub fn invalidate(&mut self) {
        self.searched = None;
    }
}

fn lib(st: &mut State) -> Option<upfit_library::Library> {
    crate::library_panel::ensure_open(st);
    st.library.lib.clone()
}

fn refresh(st: &mut State) {
    let Some(lib) = lib(st) else { return };
    let pu = &mut st.library.presets;
    if pu.searched.as_ref() == Some(&pu.filter) {
        return;
    }
    pu.all = lib.list_presets(None);
    pu.entries = lib.search_presets(&pu.filter.query());
    pu.searched = Some(pu.filter.clone());
    if pu.selected.as_ref().is_some_and(|s| !pu.all.iter().any(|e| &e.preset.meta.id == s)) {
        pu.selected = None;
        pu.edit = None;
    }
}

fn entries_of(st: &mut State, kind: PresetKind) -> Vec<PresetEntry> {
    refresh(st);
    st.library.presets.all.iter().filter(|e| e.preset.meta.kind == kind).cloned().collect()
}

fn need_project(st: &State) -> Result<(), String> {
    if st.project.is_none() {
        return Err("presets work on a .upfit project: File ▸ Save project as… first".into());
    }
    if st.project_diverged {
        return Err("save the project first, then try again".into());
    }
    Ok(())
}

// ------------------------------------------------------------------------------ actions

pub fn open_save(st: &mut State, ctx: EntryCtx) {
    let author = st.scene.as_ref().and_then(|s| s.doc.as_ref()).and_then(|d| d.prop(upfit_meta::template::PROP_AUTHOR)).unwrap_or("").to_string();
    let base = st.scene.as_ref().map(|s| s.file_name.trim_end_matches(".z3d").trim_end_matches(".upfit").to_string()).unwrap_or_default();
    let name = match &ctx {
        EntryCtx::Materials(m) if m.len() == 1 => st.scene.as_ref().and_then(|s| s.materials.get(m[0])).map(|x| x.name.clone()).unwrap_or_default(),
        EntryCtx::Lighting => format!("{base} lighting"),
        EntryCtx::Extras => format!("{base} extras"),
        EntryCtx::Rig(Some(b)) => format!("{b} joint"),
        EntryCtx::Rig(None) => format!("{base} rig"),
        EntryCtx::Meta(l, _) => format!("{base} {}", l.to_ascii_lowercase()),
        _ => String::new(),
    };
    st.library.presets.save = Some(SaveDialog { ctx, name, description: String::new(), tags: String::new(), credits: Credits { author, ..Default::default() }, sirens: true, lights: true, grid_layout: true, error: None });
}

/// Save (dialog Save button / CLI). Returns the saved preset meta.
pub fn run_save(st: &mut State) -> Result<PresetMeta, String> {
    need_project(st)?;
    let lib = lib(st).ok_or("no library open (Library tab ▸ Create library)")?;
    let dl = st.library.presets.save.as_ref().ok_or("no save dialog")?;
    if dl.name.trim().is_empty() {
        return Err("give the preset a name".into());
    }
    let mut sel = dl.ctx.selection();
    if dl.ctx.kind() == PresetKind::Lighting {
        sel.sirens = dl.sirens;
        sel.lights = dl.lights;
        sel.grid_layout = dl.grid_layout;
    }
    let draft = PresetDraft {
        name: dl.name.trim().to_string(),
        description: dl.description.clone(),
        tags: crate::library_panel::parse_list(&dl.tags),
        credits: dl.credits.clone(),
        source: st.scene.as_ref().map(|s| s.file_name.clone()).unwrap_or_default(),
        replace: None,
    };
    let kind = dl.ctx.kind();
    let p = st.project.as_ref().unwrap();
    let meta = lib.save_preset_from_project(p, kind, &sel, draft).map_err(|e| e.to_string())?;
    st.library.presets.invalidate();
    st.library.presets.selected = Some(meta.id.clone());
    st.status = format!("Saved {} preset \"{}\" ({})", kind.label().to_ascii_lowercase(), meta.name, meta.id);
    st.library.presets.log.push(st.status.clone());
    Ok(meta)
}

/// Open the preview for a preset (from the library, a picker or the CLI).
pub fn open_preview(st: &mut State, entry: PresetEntry, targets: Vec<usize>) {
    let mut opts = ApplyOptions::default();
    let note = if entry.preset.meta.kind == PresetKind::Material && !targets.is_empty() {
        let names = preset_material_names(&entry.preset.body);
        opts.material_targets = material_targets(&names, &targets);
        if opts.material_targets.is_empty() {
            format!("{} preset materials vs {} selected: matched by name", names.len(), targets.len())
        } else {
            format!("onto the {} selected material{}", targets.len(), if targets.len() == 1 { "" } else { "s" })
        }
    } else {
        String::new()
    };
    let mut dl = PreviewDlg { entry, opts, preview: Err(String::new()), targets, note };
    dl.preview = compute_preview(st, &dl);
    st.library.presets.preview = Some(dl);
}

fn compute_preview(st: &mut State, dl: &PreviewDlg) -> Result<ApplyPreview, String> {
    need_project(st)?;
    let lib = lib(st).ok_or("no library open")?;
    let p = st.project.as_ref().unwrap();
    lib.preview_apply(p, &dl.entry.preset, &dl.opts).map_err(|e| e.to_string())
}

/// Apply the previewed preset (one undo step). Returns a status line.
pub fn run_apply(st: &mut State) -> Result<String, String> {
    need_project(st)?;
    let lib = lib(st).ok_or("no library open")?;
    let dl = st.library.presets.preview.take().ok_or("nothing to apply")?;
    let keep_mats = st.selected_materials();
    let res = {
        let p = st.project.as_mut().unwrap();
        match lib.apply_preset(p, &dl.entry.preset, &dl.opts) {
            Ok(r) => r,
            Err(LibError::Refused(m)) => {
                let msg = format!("not done, nothing was changed: {m}");
                st.library.presets.preview = Some(dl);
                return Err(msg);
            }
            Err(e) => {
                let msg = e.to_string();
                st.library.presets.preview = Some(dl);
                return Err(msg);
            }
        }
    };
    if res.label.is_empty() || res.undo_depth_after == res.undo_depth_before {
        let m = format!("Preset {}: nothing to change", dl.entry.preset.meta.name);
        st.status = m.clone();
        return Ok(m);
    }
    crate::library_panel::rebuild_from_project(st)?;
    crate::library_panel::push_project_mark(st, &res.label, res.undo_depth_before);
    // keep the material selection the user applied onto
    if let Some(&m) = keep_mats.first() {
        st.select_material(Some(m), false);
        st.sel_mats = keep_mats.iter().copied().collect();
    }
    let n = res.preview.changes.len();
    let skipped = res.preview.conflicts.len();
    let msg = format!("Applied preset {} ({n} change{}{}) · one undo step: {}", dl.entry.preset.meta.name, if n == 1 { "" } else { "s" }, if skipped > 0 { format!(", {skipped} skipped") } else { String::new() }, res.label);
    st.status = msg.clone();
    st.library.presets.last_apply = Some(msg.clone());
    st.library.presets.log.push(format!("{msg}; project undo depth {} -> {}", res.undo_depth_before, res.undo_depth_after));
    Ok(msg)
}

// ------------------------------------------------------------------------------ widgets

fn c32(argb: u32) -> Color32 {
    Color32::from_rgb((argb >> 16) as u8, (argb >> 8) as u8, argb as u8)
}

/// Kind tile: tinted square with a glyph (lighting: its lamp colours).
fn tile(ui: &mut egui::Ui, e: &PresetEntry, size: f32) -> egui::Response {
    let k = e.preset.meta.kind;
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click_and_drag());
    let p = ui.painter();
    p.rect_filled(r, crate::theme::rad(6), kind_color(k).gamma_multiply(0.14));
    p.rect_stroke(r, crate::theme::rad(6), Stroke::new(1.0, kind_color(k).gamma_multiply(0.45)), egui::StrokeKind::Inside);
    match k {
        PresetKind::Lighting => {
            let all = lighting_colors(&e.preset.body);
            // up to 12 lamps sampled evenly over the rows (a 24-row red/blue bar shows both)
            let n = all.len().clamp(1, 12);
            let cols: Vec<u32> = (0..all.len().min(12)).map(|i| all[i * all.len() / n]).collect();
            let w = (r.width() - 14.0) / n as f32;
            for (i, c) in cols.iter().enumerate() {
                let x = r.left() + 7.0 + (i as f32 + 0.5) * w;
                p.circle_filled(egui::pos2(x, r.center().y), (w * 0.36).clamp(2.0, 8.0), c32(*c));
            }
            if cols.is_empty() {
                p.text(r.center(), egui::Align2::CENTER_CENTER, "✹", FontId::proportional(size * 0.4), kind_color(k));
            }
        }
        _ => {
            let g = match k {
                PresetKind::Material => "◐",
                PresetKind::Extras => "⊞",
                PresetKind::Rig => "⟲",
                _ => "≡",
            };
            p.text(r.center() - Vec2::new(0.0, 6.0), egui::Align2::CENTER_CENTER, g, FontId::proportional(size * 0.36), kind_color(k));
        }
    }
    p.text(r.center_bottom() - Vec2::new(0.0, 10.0), egui::Align2::CENTER_CENTER, kind_short(k), FontId::new(crate::theme::pt(9.5), crate::theme::bold()), kind_color(k));
    resp
}

// ------------------------------------------------------------------------------ library tab

/// Sidebar group (under the asset sections). Returns true when a preset row was clicked.
pub fn sidebar(st: &mut State, ui: &mut egui::Ui) -> bool {
    refresh(st);
    let c = kind_counts(&st.library.presets.all);
    ui.add_space(6.0);
    ui.label(RichText::new("Presets").font(FontId::new(crate::theme::pt(10.5), crate::theme::bold())).color(TEXT_FAINT()));
    ui.add_space(2.0);
    let mut clicked = false;
    let rows: Vec<(Option<PresetKind>, &str, usize)> = std::iter::once((None, "All presets", c[0])).chain(PresetKind::ALL.iter().enumerate().map(|(i, k)| (Some(*k), k.label(), c[i + 1]))).collect();
    for (k, label, n) in rows {
        let on = st.library.presets.mode && st.library.presets.filter.kind == k;
        let b = egui::Button::selectable(on, RichText::new(label).size(crate::theme::pt(12.0))).right_text(RichText::new(n.to_string()).size(crate::theme::pt(11.0)).color(if on { crate::theme::STRONG() } else { TEXT_FAINT() })).min_size(Vec2::new(ui.available_width(), 21.0));
        if ui.add(b).clicked() {
            st.library.presets.mode = true;
            st.library.presets.filter.kind = k;
            clicked = true;
        }
    }
    clicked
}

/// Header buttons while the presets view is on.
pub fn header_buttons(st: &mut State, ui: &mut egui::Ui) {
    if ui.small_button("Import preset .zip…").clicked() {
        if let Some(z) = rfd::FileDialog::new().add_filter("Upfit preset", &["zip"]).pick_file() {
            let r = lib(st).map(|l| l.import_preset_zip(&z, false));
            match r {
                Some(Ok(m)) => {
                    st.status = format!("Imported preset {} ({})", m.name, m.id);
                    st.library.presets.selected = Some(m.id);
                    st.library.presets.invalidate();
                }
                Some(Err(e)) => st.status = format!("Import preset failed: {e}"),
                None => {}
            }
        }
    }
}

pub fn browser(st: &mut State, ui: &mut egui::Ui) {
    refresh(st);
    let pu = &mut st.library.presets;
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 110.0).max(120.0);
        let r = ui.add_sized([w * 0.62, 20.0], egui::TextEdit::singleline(&mut pu.filter.text).hint_text("🔍 search name, tag, author…"));
        let r2 = ui.add_sized([w * 0.38 - 6.0, 20.0], egui::TextEdit::singleline(&mut pu.filter.tags).hint_text("tags a, b"));
        if r.changed() || r2.changed() {
            pu.invalidate();
        }
        if ui.add(egui::Button::selectable(!pu.list_view, "Grid")).clicked() {
            pu.list_view = false;
        }
        if ui.add(egui::Button::selectable(pu.list_view, "List")).clicked() {
            pu.list_view = true;
        }
    });
    ui.add_space(4.0);
    let entries = st.library.presets.entries.clone();
    if entries.is_empty() {
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            let k = st.library.presets.filter.kind.map(|k| k.label().to_ascii_lowercase()).unwrap_or_else(|| "".into());
            ui.label(RichText::new(if st.library.presets.all.is_empty() { "No presets yet".to_string() } else { format!("No {k} presets match") }).color(TEXT_DIM()));
            ui.label(RichText::new("Save one where you work: Materials ▸ Save as preset…, Lighting / Siren pattern, Meta, Rig, Extras").size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
        });
        return;
    }
    egui::ScrollArea::vertical().id_salt("preset_browser").auto_shrink([false, false]).show(ui, |ui| {
        if st.library.presets.list_view {
            for e in &entries {
                list_row(st, ui, e);
            }
        } else {
            // explicit rows: a card is a Frame (several widgets), which horizontal_wrapped would not
            // move to the next line (it widens the page instead)
            let per = ((ui.available_width() + 8.0) / (CARD_W + 12.0 + 8.0)).floor().max(1.0) as usize;
            for row in entries.chunks(per) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    for e in row {
                        grid_card(st, ui, e);
                    }
                });
                ui.add_space(4.0);
            }
        }
    });
}

fn select(st: &mut State, e: &PresetEntry) {
    if st.library.presets.selected.as_ref() != Some(&e.preset.meta.id) {
        st.library.presets.selected = Some(e.preset.meta.id.clone());
        st.library.presets.edit = None;
    }
}

fn grid_card(st: &mut State, ui: &mut egui::Ui, e: &PresetEntry) {
    let sel = st.library.presets.selected.as_ref() == Some(&e.preset.meta.id);
    let w = CARD_W;
    let resp = egui::Frame::new()
        .fill(if sel { ACCENT().gamma_multiply(0.14) } else { BG_RAISED() })
        .stroke(Stroke::new(1.0, if sel { crate::theme::FOCUS() } else { BORDER() }))
        .corner_radius(crate::theme::rad(6))
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(w);
            ui.horizontal_top(|ui| {
                let t = tile(ui, e, 46.0);
                if t.double_clicked() {
                    open_preview(st, e.clone(), vec![]);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(RichText::new(&e.preset.meta.name).strong().size(crate::theme::pt(12.0)).color(crate::theme::STRONG())).truncate());
                    ui.add(egui::Label::new(RichText::new(summary(&e.preset.body)).size(crate::theme::pt(10.5)).color(TEXT_DIM())).truncate());
                    let a = &e.preset.meta.credits.author;
                    ui.add(egui::Label::new(RichText::new(if a.is_empty() { format!("v{}", e.preset.meta.version) } else { format!("by {a} · v{}", e.preset.meta.version) }).size(crate::theme::pt(10.5)).color(TEXT_FAINT())).truncate());
                });
            });
        })
        .response;
    let r = ui.interact(resp.rect, ui.make_persistent_id(("preset_card", &e.preset.meta.id)), Sense::click());
    if r.clicked() {
        select(st, e);
    }
    if r.double_clicked() {
        open_preview(st, e.clone(), vec![]);
    }
    r.on_hover_text(format!("{}\n{}\nclick: details · double-click: Apply (preview first)", e.preset.meta.name, summary(&e.preset.body)));
}

fn list_row(st: &mut State, ui: &mut egui::Ui, e: &PresetEntry) {
    let sel = st.library.presets.selected.as_ref() == Some(&e.preset.meta.id);
    let r = ui
        .horizontal(|ui| {
            chip(ui, kind_short(e.preset.meta.kind), kind_color(e.preset.meta.kind));
            ui.label(RichText::new(&e.preset.meta.name).color(if sel { crate::theme::STRONG() } else { TEXT() }));
            ui.add(egui::Label::new(RichText::new(summary(&e.preset.body)).size(crate::theme::pt(11.0)).color(TEXT_DIM())).truncate());
        })
        .response;
    let r = ui.interact(r.rect, ui.make_persistent_id(("preset_row", &e.preset.meta.id)), Sense::click());
    if sel {
        ui.painter().rect_stroke(r.rect.expand(1.0), crate::theme::rad(3), Stroke::new(1.0, crate::theme::FOCUS()), egui::StrokeKind::Outside);
    }
    if r.clicked() {
        select(st, e);
    }
    if r.double_clicked() {
        open_preview(st, e.clone(), vec![]);
    }
}

pub fn details(st: &mut State, ui: &mut egui::Ui) {
    let Some(id) = st.library.presets.selected.clone() else {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Select a preset").color(TEXT_FAINT()));
            ui.label(RichText::new("double-click applies (a preview diff comes first)").size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
        });
        if let Some(m) = &st.library.presets.last_apply {
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(format!("✓ {m}")).size(crate::theme::pt(11.0)).color(GREEN())).wrap());
        }
        return;
    };
    let Some(e) = st.library.presets.all.iter().find(|x| x.preset.meta.id == id).cloned() else { return };
    if st.library.presets.edit.as_ref().map(|m| &m.id) != Some(&id) {
        st.library.presets.edit = Some(e.preset.meta.clone());
    }
    ui.horizontal(|ui| {
        if ui.selectable_label(!st.library.presets.credits_page, "Info").clicked() {
            st.library.presets.credits_page = false;
        }
        if ui.selectable_label(st.library.presets.credits_page, "Credits").clicked() {
            st.library.presets.credits_page = true;
        }
    });
    ui.separator();
    if st.library.presets.credits_page {
        credits_page(st, ui, &e);
        return;
    }
    egui::ScrollArea::vertical().id_salt("preset_details").auto_shrink([false, false]).show(ui, |ui| {
        let m = &e.preset.meta;
        ui.horizontal_top(|ui| {
            tile(ui, &e, 64.0);
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(&m.name).font(FontId::new(crate::theme::pt(14.0), crate::theme::bold())).color(crate::theme::STRONG())).wrap());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
                    chip(ui, kind_short(m.kind), kind_color(m.kind));
                    chip(ui, &format!("v{}", m.version), TEXT_FAINT());
                    for t in &m.tags {
                        chip(ui, t, TEXT_DIM());
                    }
                });
                let a = if m.credits.author.trim().is_empty() { "unknown author" } else { m.credits.author.trim() };
                ui.label(RichText::new(format!("by {a}")).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            });
        });
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(summary(&e.preset.body)).size(crate::theme::pt(11.5)).color(TEXT())).wrap());
        if !m.description.is_empty() {
            ui.add(egui::Label::new(RichText::new(&m.description).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let can = st.project.is_some();
            let b = egui::Button::new(RichText::new("Apply to project…").color(crate::theme::MAIN_TEXT())).fill(ACCENT());
            if ui.add_enabled(can, b).on_hover_text("Shows what will change first (preview diff), then Apply = one undo step").on_disabled_hover_text("Presets apply to a .upfit project (File ▸ Save project as…)").clicked() {
                open_preview(st, e.clone(), vec![]);
            }
            if ui.small_button("Export .zip…").clicked() {
                if let Some(z) = rfd::FileDialog::new().set_file_name(format!("{}.zip", m.id)).add_filter("zip", &["zip"]).save_file() {
                    let r = lib(st).map(|l| l.export_preset_zip(&m.id, &z));
                    st.status = match r {
                        Some(Ok(p)) => format!("Exported preset {}", p.display()),
                        Some(Err(x)) => format!("Export preset failed: {x}"),
                        None => String::new(),
                    };
                }
            }
            if ui.small_button("Remove").on_hover_text("Moves the preset to the folder presets/parked. Nothing is deleted.").clicked() {
                let r = lib(st).map(|l| l.park_preset(&m.id));
                if let Some(r) = r {
                    st.status = match r {
                        Ok(p) => format!("Preset removed. It is now in {}", p.display()),
                        Err(x) => format!("Preset not removed: {x}"),
                    };
                    st.library.presets.selected = None;
                    st.library.presets.invalidate();
                }
            }
            if ui.small_button("Open folder").clicked() {
                let _ = crate::shell::file_manager().arg(&e.dir).spawn();
            }
        });
        if let Some(msg) = &st.library.presets.last_apply {
            ui.add(egui::Label::new(RichText::new(format!("✓ {msg}")).size(crate::theme::pt(11.0)).color(GREEN())).wrap());
        }
        ui.add_space(4.0);
        egui::Grid::new("preset_facts").num_columns(2).spacing([10.0, 2.0]).show(ui, |ui| {
            let row = |ui: &mut egui::Ui, k: &str, v: String| {
                ui.label(RichText::new(k).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
                ui.add(egui::Label::new(RichText::new(v).size(crate::theme::pt(11.0)).color(TEXT())).wrap());
                ui.end_row();
            };
            row(ui, "Kind", m.kind.label().into());
            if !m.source.is_empty() {
                row(ui, "Saved from", m.source.clone());
            }
            row(ui, "Created", m.created.chars().take(10).collect());
            if !m.modified.is_empty() && m.modified != m.created {
                row(ui, "Modified", m.modified.chars().take(10).collect());
            }
            row(ui, "Id", m.id.0.clone());
        });
    });
}

fn credits_page(st: &mut State, ui: &mut egui::Ui, e: &PresetEntry) {
    let Some(mut m) = st.library.presets.edit.clone() else { return };
    let dirty = m.credits != e.preset.meta.credits;
    ui.horizontal(|ui| {
        ui.label(RichText::new(&m.name).strong().color(crate::theme::STRONG()));
        let b = if dirty { egui::Button::new(RichText::new("Save credits").color(crate::theme::MAIN_TEXT())).fill(ACCENT()) } else { egui::Button::new("Save credits") };
        if ui.add_enabled(dirty, b).clicked() {
            let r = lib(st).map(|l| l.update_preset_meta(&m));
            match r {
                Some(Ok(nm)) => {
                    st.status = format!("Credits of preset {} saved", nm.name);
                    st.library.presets.edit = Some(nm);
                    st.library.presets.invalidate();
                }
                Some(Err(x)) => st.status = format!("Save preset credits failed: {x}"),
                None => {}
            }
        }
        if dirty && ui.button("Revert").clicked() {
            st.library.presets.edit = Some(e.preset.meta.clone());
        }
    });
    egui::ScrollArea::vertical().id_salt("preset_credits").auto_shrink([false, false]).show(ui, |ui| {
        if crate::library_panel::credits_form(ui, &m.id.0, &mut m.credits) {
            st.library.presets.edit = Some(m.clone());
        }
        ui.label(RichText::new("Stored in preset.json and shared with its zip.").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
    });
}

// ------------------------------------------------------------------------------ entry points

/// What an entry row asked for.
pub enum EntryAction {
    Save,
    Apply(PresetEntry),
}

/// The presets of a kind (for panels that render [`entry_row`] while holding a scene borrow).
pub fn entries_for(st: &mut State, kind: PresetKind) -> Vec<PresetEntry> {
    entries_of(st, kind)
}

/// "Save as preset…" + "Apply my preset ▾" row without touching the app state (the caller acts on
/// the returned [`EntryAction`]).
pub fn entry_row(ui: &mut egui::Ui, kind: PresetKind, list: &[PresetEntry], can: bool, save_tip: &str) -> Option<EntryAction> {
    let mut act = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(RichText::new("Presets").font(FontId::new(crate::theme::pt(10.0), crate::theme::bold())).color(TEXT_FAINT()));
        let save_label = if kind == PresetKind::Lighting { "Save pattern as preset…" } else { "Save as preset…" };
        if ui.add_enabled(can, egui::Button::new(save_label).small()).on_hover_text(save_tip).on_disabled_hover_text("Presets need a .upfit project (File ▸ Save project as…)").clicked() {
            act = Some(EntryAction::Save);
        }
        if let Some(e) = picker_menu(ui, kind, list, can) {
            act = Some(EntryAction::Apply(e));
        }
    });
    act
}

/// "Save as preset…" + "Apply my preset ▾" where the user works.
pub fn entry(st: &mut State, ui: &mut egui::Ui, ctx: EntryCtx) {
    let kind = ctx.kind();
    let list = entries_of(st, kind);
    let can = st.project.is_some();
    let tip = format!("Save {} into the library's presets", ctx.describe(st));
    match entry_row(ui, kind, &list, can, &tip) {
        Some(EntryAction::Save) => open_save(st, ctx),
        Some(EntryAction::Apply(e)) => {
            let targets = if let EntryCtx::Materials(m) = &ctx { m.clone() } else { vec![] };
            open_preview(st, e, targets);
        }
        None => {}
    }
}

/// "Apply my preset ▾" menu with the presets of the kind (searchable); for menus that already
/// have `st` (the Siren pattern toolbar).
pub fn picker(st: &mut State, ui: &mut egui::Ui, ctx: &EntryCtx, enabled: bool) {
    let list = entries_of(st, ctx.kind());
    if let Some(e) = picker_menu(ui, ctx.kind(), &list, enabled) {
        let targets = if let EntryCtx::Materials(m) = ctx { m.clone() } else { vec![] };
        open_preview(st, e, targets);
    }
}

fn picker_menu(ui: &mut egui::Ui, kind: PresetKind, list: &[PresetEntry], enabled: bool) -> Option<PresetEntry> {
    let label = format!("Apply my preset ▾{}", if list.is_empty() { String::new() } else { format!(" ({})", list.len()) });
    let mut pick = None;
    ui.add_enabled_ui(enabled, |ui| {
        ui.menu_button(RichText::new(label).size(crate::theme::pt(12.0)), |ui| {
            ui.set_min_width(260.0);
            if list.is_empty() {
                ui.label(RichText::new(format!("No {} presets in the library yet", kind.label().to_ascii_lowercase())).color(TEXT_DIM()));
                return;
            }
            let fid = egui::Id::unique(("preset_picker_filter", kind.dir_name()));
            let mut q: String = ui.data_mut(|d| d.get_temp::<String>(fid).unwrap_or_default());
            if list.len() > 6 && ui.add(egui::TextEdit::singleline(&mut q).hint_text("filter…").desired_width(240.0)).changed() {
                ui.data_mut(|d| d.insert_temp(fid, q.clone()));
            }
            let ql = q.to_ascii_lowercase();
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for e in list.iter().filter(|e| ql.is_empty() || e.preset.meta.name.to_ascii_lowercase().contains(&ql) || e.preset.meta.tags.iter().any(|t| t.to_ascii_lowercase().contains(&ql))) {
                    let r = ui.add(egui::Button::new(RichText::new(&e.preset.meta.name).color(TEXT())).right_text(RichText::new(summary(&e.preset.body)).size(crate::theme::pt(10.5)).color(TEXT_FAINT())).min_size(Vec2::new(250.0, 20.0)));
                    if r.on_hover_text("Preview the changes, then Apply (one undo step)").clicked() {
                        pick = Some(e.clone());
                    }
                }
            });
            if pick.is_some() {
                ui.close();
            }
        })
        .response
        .on_hover_text(format!("{} presets from the library (preview diff before anything changes)", kind.label()));
    });
    pick
}

/// Preset names next to the vanilla presets (Lighting tab): selectable rows inside its combo.
pub fn lighting_combo_rows(st: &mut State, ui: &mut egui::Ui) {
    let list = entries_of(st, PresetKind::Lighting);
    if list.is_empty() {
        return;
    }
    ui.separator();
    crate::theme::sub(ui, "Library presets (preview, then apply)");
    let mut pick = None;
    for e in &list {
        if ui.selectable_label(false, RichText::new(format!("★ {}  ·  {}", e.preset.meta.name, summary(&e.preset.body))).color(crate::theme::LINK())).clicked() {
            pick = Some(e.clone());
        }
    }
    if let Some(e) = pick {
        open_preview(st, e, vec![]);
    }
}

/// Meta-tab fields per section (vehicle / handling: the schema minus identity; variations: the
/// lighting / colour entries).
pub fn meta_fields(section: &str) -> Vec<(String, String)> {
    use upfit_meta::field::Kind;
    match section {
        "Handling" => upfit_meta::handling::FIELDS.iter().filter(|f| f.group != "Identity").map(|f| ("handling.meta".to_string(), f.name.to_string())).collect(),
        "Vehicle" => upfit_meta::vehicles::FIELDS.iter().filter(|f| f.group != "Identity" && !matches!(f.kind, Kind::Complex)).map(|f| ("vehicles.meta".to_string(), f.name.to_string())).collect(),
        "Variations" => ["colors", "kits", "lightSettings", "sirenSettings", "liveries", "windowsWithExposedEdges", "plateProbabilities"].iter().map(|f| ("carvariations.meta".to_string(), f.to_string())).collect(),
        _ => vec![],
    }
}

/// [`meta_fields`] limited to the fields the project's metadata actually has (the core refuses
/// a field the file lacks, e.g. `fDownforceModifier` in an older handling.meta).
pub fn meta_fields_for(st: &State, section: &str) -> Vec<(String, String)> {
    let Some((set, _)) = crate::meta_panel::current(st) else { return vec![] };
    present_fields(meta_fields(section), &set)
}

/// Keep `(file, field)` pairs whose element appears in the file text.
pub fn present_fields(fields: Vec<(String, String)>, files: &std::collections::BTreeMap<String, String>) -> Vec<(String, String)> {
    fields
        .into_iter()
        .filter(|(f, k)| files.get(f).is_some_and(|t| t.contains(&format!("<{k}>")) || t.contains(&format!("<{k} ")) || t.contains(&format!("<{k}/"))))
        .collect()
}

// ------------------------------------------------------------------------------ dialogs

/// Save dialog + preview modal (every frame, from the app).
pub fn dialogs(st: &mut State, ctx: &egui::Context) {
    save_dialog(st, ctx);
    preview_dialog(st, ctx);
}

fn save_dialog(st: &mut State, ctx: &egui::Context) {
    if st.library.presets.save.is_none() {
        return;
    }
    let mut close = false;
    let mut save = false;
    let desc = st.library.presets.save.as_ref().map(|d| d.ctx.describe(st)).unwrap_or_default();
    let modal = egui::Modal::new(egui::Id::unique("preset_save")).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
        ui.set_width(560.0);
        let dl = st.library.presets.save.as_mut().unwrap();
        let kind = dl.ctx.kind();
        ui.horizontal(|ui| {
            chip(ui, kind_short(kind), kind_color(kind));
            ui.label(RichText::new(format!("Save {} preset", kind.label().to_ascii_lowercase())).font(FontId::new(crate::theme::pt(15.0), crate::theme::bold())).color(crate::theme::STRONG()));
        });
        ui.label(RichText::new(format!("From this project: {desc}")).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        ui.add_space(6.0);
        let lw = 86.0;
        let w = ui.available_width() - lw - 14.0;
        let row = |ui: &mut egui::Ui, l: &str, f: &mut dyn FnMut(&mut egui::Ui)| {
            ui.horizontal(|ui| {
                ui.add_sized([lw, 20.0], egui::Label::new(RichText::new(l).color(TEXT_DIM())));
                f(ui);
            });
        };
        row(ui, "Name", &mut |ui| {
            ui.add_sized([w, 20.0], egui::TextEdit::singleline(&mut dl.name).hint_text("e.g. Wig-wag 13"));
        });
        row(ui, "Tags", &mut |ui| {
            ui.add_sized([w, 20.0], egui::TextEdit::singleline(&mut dl.tags).hint_text("comma separated: lspd, slicktop"));
        });
        row(ui, "Description", &mut |ui| {
            ui.add_sized([w, 36.0], egui::TextEdit::multiline(&mut dl.description).desired_rows(2));
        });
        if kind == PresetKind::Lighting {
            row(ui, "Include", &mut |ui| {
                ui.checkbox(&mut dl.sirens, "siren setting (pattern)");
                ui.checkbox(&mut dl.lights, "light setting");
                ui.checkbox(&mut dl.grid_layout, "grid layout");
            });
        }
        ui.add_space(4.0);
        crate::theme::sub(ui, "Credits");
        crate::library_panel::credits_form(ui, "preset_save", &mut dl.credits);
        if let Some(e) = &dl.error {
            ui.label(RichText::new(e).color(RED()));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new(RichText::new("Save to library").color(crate::theme::MAIN_TEXT())).fill(ACCENT()).min_size(Vec2::new(110.0, 24.0))).clicked() {
                save = true;
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
            ui.label(RichText::new("stored under <library>/presets; never touches the project").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
        });
    });
    if modal.should_close() {
        close = true;
    }
    if save {
        match run_save(st) {
            Ok(_) => close = true,
            Err(e) => {
                if let Some(d) = st.library.presets.save.as_mut() {
                    d.error = Some(e);
                }
            }
        }
    }
    if close {
        st.library.presets.save = None;
    }
}

fn preview_dialog(st: &mut State, ctx: &egui::Context) {
    if st.library.presets.preview.is_none() {
        return;
    }
    let mut close = false;
    let mut apply = false;
    let mut recompute = false;
    let screen = ctx.content_rect();
    let doc_props: Vec<(String, String)> = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| d.props.iter().filter(|(k, _)| k.starts_with("upfit.carcols.")).cloned().collect()).unwrap_or_default();
    let modal = egui::Modal::new(egui::Id::unique("preset_preview")).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
        ui.set_width(640.0);
        let dl = st.library.presets.preview.as_mut().unwrap();
        let m = dl.entry.preset.meta.clone();
        ui.horizontal(|ui| {
            chip(ui, kind_short(m.kind), kind_color(m.kind));
            ui.label(RichText::new(format!("Apply preset \"{}\"", m.name)).font(FontId::new(crate::theme::pt(15.0), crate::theme::bold())).color(crate::theme::STRONG()));
        });
        ui.label(RichText::new(format!("{} · nothing changes until you press Apply", summary(&dl.entry.preset.body))).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        if !dl.note.is_empty() {
            ui.label(RichText::new(&dl.note).size(crate::theme::pt(11.5)).color(crate::theme::LINK()));
        }
        // options
        match m.kind {
            PresetKind::Material => {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Materials").color(TEXT_DIM()));
                    if ui.radio(dl.opts.material_mode == MaterialMode::ReplaceByName, "replace by name").on_hover_text("Project materials with the same name are replaced; the rest is added").clicked() {
                        dl.opts.material_mode = MaterialMode::ReplaceByName;
                        recompute = true;
                    }
                    if ui.radio(dl.opts.material_mode == MaterialMode::AddNew, "add as new").clicked() {
                        dl.opts.material_mode = MaterialMode::AddNew;
                        recompute = true;
                    }
                });
            }
            PresetKind::Lighting => {
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut dl.opts.allow_over_limit, "Apply even over the siren limit (rows above the limit are dropped)").changed() {
                        recompute = true;
                    }
                });
            }
            _ => {}
        }
        ui.add_space(4.0);
        let max_h = (screen.height() - 330.0).clamp(160.0, 420.0);
        match &dl.preview {
            Err(e) => {
                ui.label(RichText::new(format!("Preview failed: {e}")).color(RED()));
            }
            Ok(p) => {
                // describe siren / light setting values from the full JSON (the core clips them):
                // "now" = the preset body, "was" = the project's current property
                let body = dl.entry.preset.body.clone();
                let doc_props = doc_props.clone();
                let lines = diff_lines_with(p, &|c, v| {
                    let key = if c.target.contains("upfit.carcols.sirens") { Some(("upfit.carcols.sirens", true)) } else if c.target.contains("upfit.carcols.lights") { Some(("upfit.carcols.lights", false)) } else { None };
                    if let Some((k, sirens)) = key {
                        let full = if Some(v) == c.to.as_deref() {
                            match &body {
                                PresetBody::Lighting(l) => if sirens { l.sirens.as_ref() } else { l.lights.as_ref() }.map(|j| j.to_string()),
                                _ => None,
                            }
                        } else {
                            doc_props.iter().find(|(pk, _)| pk == k).map(|(_, pv)| pv.clone())
                        };
                        if let Some(f) = full {
                            return describe_value(&f);
                        }
                    }
                    describe_value(v)
                });
                let n_changes = p.changes.len();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    chip(ui, &format!("{n_changes} CHANGE{}", if n_changes == 1 { "" } else { "S" }), ACCENT());
                    let blocking = p.conflicts.iter().filter(|c| c.blocking).count();
                    let skipped = p.conflicts.len() - blocking;
                    if blocking > 0 {
                        chip(ui, &format!("{blocking} BLOCKING"), RED());
                    }
                    if skipped > 0 {
                        chip(ui, &format!("{skipped} SKIPPED"), ORANGE());
                    }
                    if !p.warnings.is_empty() {
                        chip(ui, &format!("{} WARNING{}", p.warnings.len(), if p.warnings.len() == 1 { "" } else { "S" }), ORANGE());
                    }
                    if !p.label.is_empty() {
                        ui.label(RichText::new(format!("undo step: {}", p.label)).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
                    }
                });
                egui::Frame::new().fill(BG_INPUT()).stroke(Stroke::new(1.0, BORDER())).corner_radius(crate::theme::rad(6)).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical().id_salt("preset_diff").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                        if lines.is_empty() {
                            ui.label(RichText::new("Nothing would change: the project already matches this preset").color(TEXT_DIM()));
                        }
                        for l in &lines {
                            diff_row(ui, l);
                        }
                    });
                });
            }
        }
        ui.add_space(6.0);
        let blocked = dl.preview.as_ref().map(|p| p.is_blocked()).unwrap_or(true);
        let empty = dl.preview.as_ref().map(|p| p.changes.is_empty()).unwrap_or(true);
        ui.horizontal(|ui| {
            let b = egui::Button::new(RichText::new("Apply").color(crate::theme::MAIN_TEXT())).fill(if blocked { TEXT_FAINT() } else { ACCENT() }).min_size(Vec2::new(90.0, 24.0));
            let r = ui.add_enabled(!blocked && !empty, b).on_disabled_hover_text(if blocked { "A blocking conflict: change the options above or fix the project" } else { "Nothing to change" });
            crate::ui_script::probe("preset_apply", r.rect);
            if r.clicked() {
                apply = true;
            }
            let c = ui.button("Cancel");
            crate::ui_script::probe("preset_cancel", c.rect);
            if c.clicked() {
                close = true;
            }
            ui.label(RichText::new(crate::keys::words("Apply = one undo step (Ctrl+Z restores everything above)")).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
        });
    });
    if modal.should_close() {
        close = true;
    }
    if recompute {
        if let Some(dl) = st.library.presets.preview.take() {
            let mut dl = dl;
            dl.preview = compute_preview(st, &dl);
            st.library.presets.preview = Some(dl);
        }
    }
    if apply {
        if let Err(e) = run_apply(st) {
            st.status = format!("Apply preset: {e}");
            if let Some(dl) = st.library.presets.preview.as_mut() {
                dl.preview = Err(e);
            }
        }
    } else if close {
        st.library.presets.preview = None;
        st.status = "Preset not applied (cancelled)".into();
    }
}

fn diff_row(ui: &mut egui::Ui, l: &DiffLine) {
    match l {
        DiffLine::Header(t, n) => {
            ui.add_space(3.0);
            ui.label(RichText::new(format!("{} ({n})", t.to_ascii_uppercase())).font(FontId::new(crate::theme::pt(10.0), crate::theme::bold())).color(TEXT_FAINT()));
        }
        DiffLine::Change(sym, target, from, to) => {
            let c = match sym {
                '+' => GREEN(),
                '-' => RED(),
                _ => ACCENT(),
            };
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(sym.to_string()).monospace().strong().color(c));
                ui.add(egui::Label::new(RichText::new(target).monospace().size(crate::theme::pt(11.5)).color(TEXT())).wrap());
            });
            let line = |ui: &mut egui::Ui, tag: &str, v: &str, col: Color32| {
                ui.horizontal_top(|ui| {
                    ui.add_space(16.0);
                    ui.add_sized([30.0, 14.0], egui::Label::new(RichText::new(tag).size(crate::theme::pt(10.0)).color(TEXT_FAINT())));
                    ui.add(egui::Label::new(RichText::new(v).monospace().size(crate::theme::pt(11.0)).color(col)).wrap());
                });
            };
            if let Some(f) = from {
                line(ui, "was", f, if to.is_some() { TEXT_DIM() } else { RED() });
            }
            if let Some(t) = to {
                line(ui, "now", t, if from.is_some() { TEXT() } else { GREEN() });
            }
        }
        DiffLine::Conflict { blocking, text } => {
            let (c, tag) = if *blocking { (RED(), "BLOCKED") } else { (ORANGE(), "SKIPPED") };
            egui::Frame::new().fill(c.gamma_multiply(0.10)).corner_radius(crate::theme::rad(4)).inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    chip(ui, tag, c);
                    ui.add(egui::Label::new(RichText::new(text).size(crate::theme::pt(11.5)).color(c)).wrap());
                });
            });
        }
        DiffLine::Warning(w) => {
            ui.add(egui::Label::new(RichText::new(format!("⚠ {w}")).size(crate::theme::pt(11.0)).color(ORANGE())).wrap());
        }
    }
}

// ------------------------------------------------------------------------------ CLI

/// `--preset-save kind=..,name=..,tags=a;b,author=..,credit=..,desc=..,materials=a;b,bone=..,section=Handling`
/// and `--preset-apply ID[,preview][,mode=add][,over]` (preview keeps the modal open for a shot).
pub fn apply_cli(st: &mut State, ctx: &egui::Context) -> Vec<String> {
    let mut out = vec![];
    let a = st.args.clone();
    if a.window_shot.is_some() && (a.preset_apply.is_some() || !a.preset_save.is_empty()) {
        // a Modal captured mid fade-in looks translucent
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
    }
    for spec in &a.preset_save {
        let kv = crate::library_panel::parse_kv(spec);
        let get = |k: &str| kv.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone());
        let Some(kind) = get("kind").as_deref().and_then(PresetKind::parse) else {
            out.push(format!("--preset-save {spec}: kind= material|lighting|extras|rig|meta required"));
            continue;
        };
        let ctx = match kind {
            PresetKind::Material => {
                let names = get("materials").map(|s| crate::library_panel::parse_list(&s)).unwrap_or_default();
                let idx: Vec<usize> = match st.scene.as_ref() {
                    Some(s) if !names.is_empty() => names.iter().filter_map(|n| s.materials.iter().position(|m| m.name.eq_ignore_ascii_case(n))).collect(),
                    _ => st.selected_materials(),
                };
                EntryCtx::Materials(idx)
            }
            PresetKind::Lighting => EntryCtx::Lighting,
            PresetKind::Extras => EntryCtx::Extras,
            PresetKind::Rig => EntryCtx::Rig(get("bone")),
            PresetKind::Meta => {
                let sec = get("section").unwrap_or_else(|| "Handling".into());
                let f = meta_fields_for(st, &sec);
                EntryCtx::Meta(sec, f)
            }
        };
        open_save(st, ctx);
        if let Some(d) = st.library.presets.save.as_mut() {
            if let Some(v) = get("name") {
                d.name = v;
            }
            if let Some(v) = get("tags") {
                d.tags = v.replace(';', ", ");
            }
            if let Some(v) = get("desc") {
                d.description = v;
            }
            if let Some(v) = get("author") {
                d.credits.author = v;
            }
            if let Some(v) = get("credit") {
                d.credits.credit_line = v;
            }
            if let Some(v) = get("url") {
                d.credits.source_url = v;
            }
            if let Some(v) = get("terms") {
                d.credits.terms = crate::library_panel::parse_list(&v.replace(';', ",")).iter().filter_map(|t| upfit_library::LicenseTerm::ALL.into_iter().find(|x| x.label().eq_ignore_ascii_case(t) || format!("{x:?}").eq_ignore_ascii_case(&t.replace('-', "")))).collect();
            }
        }
        let keep_open = get("dialog").is_some();
        if keep_open {
            out.push(format!("--preset-save: dialog left open for {}", kind.label()));
            continue;
        }
        match run_save(st) {
            Ok(m) => out.push(format!("saved {} preset {:?} -> {} (v{})", kind.label(), m.name, m.id, m.version)),
            Err(e) => out.push(format!("--preset-save {spec}: {e}")),
        }
        st.library.presets.save = None;
    }
    if let Some(spec) = &a.preset_apply {
        let (id, preview, opts) = parse_apply(spec);
        let found = lib(st).map(|l| l.find_preset(&id));
        match found {
            Some(Ok(e)) => {
                let targets = if e.preset.meta.kind == PresetKind::Material { st.selected_materials() } else { vec![] };
                open_preview(st, e, targets);
                if let Some(dl) = st.library.presets.preview.as_mut() {
                    let o = &mut dl.opts;
                    o.material_mode = opts.material_mode;
                    o.allow_over_limit |= opts.allow_over_limit;
                    o.sirens_only |= opts.sirens_only;
                    o.lights_only |= opts.lights_only;
                }
                if let Some(dl) = st.library.presets.preview.take() {
                    let mut dl = dl;
                    dl.preview = compute_preview(st, &dl);
                    if let Ok(p) = &dl.preview {
                        out.push(format!("preview of {}:\n{}", dl.entry.preset.meta.name, diff_text(&diff_lines(p))));
                    } else if let Err(e) = &dl.preview {
                        out.push(format!("preview failed: {e}"));
                    }
                    st.library.presets.preview = Some(dl);
                }
                if !preview {
                    let depth = st.history.undo_depth();
                    match run_apply(st) {
                        Ok(m) => out.push(format!("{m}; app undo depth {depth} -> {}", st.history.undo_depth())),
                        Err(e) => out.push(format!("apply failed: {e}")),
                    }
                }
            }
            Some(Err(e)) => out.push(format!("--preset-apply {id}: {e}")),
            None => out.push("--preset-apply: no library (--library DIR)".into()),
        }
    }
    if let Some(v) = &a.library_presets {
        st.library.presets.mode = true;
        st.library.presets.filter.kind = PresetKind::parse(v);
        st.library.presets.invalidate();
    }
    if let Some(sel) = &a.preset_select {
        let (q, credits) = match sel.split_once(',') {
            Some((q, r)) => (q.to_string(), r.trim() == "credits"),
            None => (sel.clone(), false),
        };
        match lib(st).map(|l| l.find_preset(&q)) {
            Some(Ok(e)) => {
                st.library.presets.mode = true;
                st.library.presets.selected = Some(e.preset.meta.id.clone());
                st.library.presets.credits_page = credits;
            }
            Some(Err(e)) => out.push(format!("--preset-select {q}: {e}")),
            None => {}
        }
    }
    out.append(&mut st.library.presets.log);
    out
}

pub fn take_log(st: &mut State) -> Vec<String> {
    std::mem::take(&mut st.library.presets.log)
}

#[allow(dead_code)]
fn _unused(_: PathBuf) {}

#[cfg(test)]
mod tests {
    use super::*;
    use upfit_library::presets::{ExtrasPreset, LightingPreset, MetaField, MetaPreset, PresetChange, PresetConflict};

    #[test]
    fn filter_to_query_and_counts() {
        let f = PresetFilter { text: "  wig wag ".into(), kind: Some(PresetKind::Lighting), tags: "lspd; slick ,".into() };
        let q = f.query();
        assert_eq!(q.text, "wig wag");
        assert_eq!(q.kind, Some(PresetKind::Lighting));
        assert_eq!(q.tags, vec!["lspd".to_string(), "slick".to_string()]);
        assert!(PresetFilter::default().query().kind.is_none());
        assert_eq!(kind_counts(&[]), [0; 6]);
    }

    fn preview() -> ApplyPreview {
        ApplyPreview {
            label: "Apply preset Wig-wag".into(),
            changes: vec![
                PresetChange { target_kind: "scene_prop".into(), target: "upfit.carcols.sirens".into(), from: Some("Vanilla 13".into()), to: Some("Wig-wag (24 rows)".into()) },
                PresetChange { target_kind: "scene_prop".into(), target: "upfit.siren_grid.layout".into(), from: None, to: Some("order=1,2|3,4".into()) },
                PresetChange { target_kind: "node_prop".into(), target: "node extra_1 upfit.extra_flags".into(), from: Some("x".into()), to: None },
            ],
            conflicts: vec![
                PresetConflict { kind: "missing_bone".into(), message: "bone siren21 not in this car".into(), blocking: false },
                PresetConflict { kind: "siren_limit".into(), message: "24 sirens in preset, project limit 20".into(), blocking: true },
            ],
            warnings: vec!["light setting kept".into()],
        }
    }

    #[test]
    fn preview_diff_formatting() {
        let l = diff_lines(&preview());
        // blocking conflict first, then the skipped one
        assert_eq!(l[0], DiffLine::Conflict { blocking: true, text: "24 sirens in preset, project limit 20".into() });
        assert!(matches!(&l[1], DiffLine::Conflict { blocking: false, .. }));
        assert_eq!(l[2], DiffLine::Header("Project settings".into(), 2));
        assert_eq!(l[3], DiffLine::Change('~', "upfit.carcols.sirens".into(), Some("Vanilla 13".into()), Some("Wig-wag (24 rows)".into())));
        assert_eq!(l[4].clone(), DiffLine::Change('+', "upfit.siren_grid.layout".into(), None, Some("order=1,2|3,4".into())));
        assert_eq!(l[5], DiffLine::Header("Bones / parts".into(), 1));
        assert!(matches!(&l[6], DiffLine::Change('-', _, Some(_), None)));
        assert_eq!(l.last().unwrap(), &DiffLine::Warning("light setting kept".into()));
        let t = diff_text(&l);
        assert!(t.starts_with("BLOCKED: 24 sirens in preset, project limit 20"), "{t}");
        assert!(t.contains("  ~ upfit.carcols.sirens: Vanilla 13 → Wig-wag (24 rows)"));
        // long values are clipped to one line
        let mut p = preview();
        p.changes[0].to = Some("x".repeat(200) + "\nsecond line");
        let l = diff_lines(&p);
        if let DiffLine::Change(_, _, _, Some(d)) = &l[3] {
            assert!(d.chars().count() < 120 && !d.contains('\n'));
        } else {
            panic!()
        }
    }

    #[test]
    fn json_value_summaries() {
        let full = r#"{"id":0,"name":"Roof bar","sequencer_bpm":220,"sirens":[{"color":1},{"color":2}]}"#;
        assert_eq!(describe_value(full), "\"Roof bar\" · 2 rows · 220 BPM · id 0");
        let clipped = r#"{"id":0,"name":"cruiser (from vanilla 13)","time_multiplier":1.0,"lig… (9939 chars)"#;
        assert_eq!(describe_value(clipped), "\"cruiser (from vanilla 13)\" · JSON, 9939 chars");
        assert_eq!(describe_value("vehicle_paint3"), "vehicle_paint3");
    }

    #[test]
    fn material_target_mapping() {
        let one = vec!["paint".to_string()];
        assert_eq!(material_targets(&one, &[3, 5]), vec![("paint".into(), 3), ("paint".into(), 5)]);
        let two = vec!["a".to_string(), "b".to_string()];
        assert_eq!(material_targets(&two, &[7, 9]), vec![("a".into(), 7), ("b".into(), 9)]);
        assert!(material_targets(&two, &[1, 2, 3]).is_empty(), "ambiguous -> by name");
        assert!(material_targets(&one, &[]).is_empty());
    }

    #[test]
    fn summaries() {
        let l = PresetBody::Lighting(LightingPreset { sirens: Some(serde_json::json!({"sequencer_bpm": 220, "sirens": [{"color": 0xFFFF0000u32}, {"color": 0xFF0000FFu32}]})), lights: None, siren_grid_layout: Some("x".into()), siren_limit: Some(20) });
        assert_eq!(summary(&l), "2 siren rows · 220 BPM · grid layout · made for limit 20");
        assert_eq!(lighting_colors(&l), vec![0xFFFF0000, 0xFF0000FF]);
        let m = PresetBody::Meta(MetaPreset { fields: vec![MetaField { file: "handling.meta".into(), field: "fMass".into(), value: "2000".into() }] });
        assert_eq!(summary(&m), "1 field (handling.meta)");
        let x = PresetBody::Extras(ExtrasPreset { bones: vec![], flags: vec!["FLAG_EXTRAS_REQUIRE".into()], required_extras: vec![] });
        assert_eq!(summary(&x), "0 extra bones · 1 flag");
    }

    #[test]
    fn apply_spec_parsing() {
        let (id, prev, o) = parse_apply("wig-wag-1a2b3c4d,preview,over");
        assert_eq!(id, "wig-wag-1a2b3c4d");
        assert!(prev && o.allow_over_limit);
        let (_, prev, o) = parse_apply("Paint, mode=add");
        assert!(!prev && o.material_mode == MaterialMode::AddNew);
    }

    #[test]
    fn meta_field_sets() {
        let h = meta_fields("Handling");
        assert!(h.iter().any(|(f, x)| f == "handling.meta" && x == "fMass"));
        assert!(!h.iter().any(|(_, x)| x == "handlingName"), "identity never travels in a preset");
        assert!(meta_fields("Vehicle").iter().all(|(_, x)| x != "modelName"));
        assert!(meta_fields("Xml").is_empty());
        let mut files = std::collections::BTreeMap::new();
        files.insert("handling.meta".to_string(), "<Item><fMass value=\"2000\" /><fInitialDragCoeff value=\"8\"/></Item>".to_string());
        let kept = present_fields(meta_fields("Handling"), &files);
        assert_eq!(kept, vec![("handling.meta".to_string(), "fMass".to_string()), ("handling.meta".to_string(), "fInitialDragCoeff".to_string())]);
    }
}
