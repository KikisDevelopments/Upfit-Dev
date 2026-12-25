//! The ONE place the app talks to the mod-kit core (`upfit-kits`).
//!
//! The panel, the wizard, the preview and the preflight / export hooks only use the plain view
//! types below; every fact and every edit comes from `upfit_kits` (data model, edits, naming,
//! templates, slot labels, field help, attach bones, preview visibility, validation, id scan,
//! package plan). Presentation only lives here: the kit-level help texts and the app's wording
//! of some entry fields, and conversion of the core's types into rows the panel can draw.
//!
//! No stand-ins are left.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use upfit_kits::{self as kc, ModKit, VisibleMod};
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

/// One kit as the panel shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kit {
    pub name: String,
    pub id: u32,
    pub entries: Vec<Entry>,
}

/// One mod entry (carcols `visibleMods` item).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// Slot / mod type, raw carcols spelling (`VMT_ROOF`).
    pub slot: String,
    /// Mod shop label (`modShopLabel`).
    pub label: String,
    /// Mod part model name (`modelName`).
    pub model: String,
    /// Scene parts (top node names) flagged as this mod.
    pub nodes: Vec<String>,
    /// Attachment bone (`bone`).
    pub bone: String,
    /// Linked model names (`linkedModels`).
    pub linked: Vec<String>,
    /// Scene parts of the linked models (node names).
    pub linked_nodes: Vec<String>,
    /// Stock bones hidden while it is fitted (`turnOffBones`).
    pub hides: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct SlotInfo {
    pub raw: String,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct Template {
    pub id: String,
    pub name: String,
    pub blurb: String,
    pub slot: String,
    pub bone: String,
    pub word: String,
    pub hides: Vec<String>,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub level: Level,
    pub rule: String,
    pub message: String,
    pub hint: String,
    pub kit: Option<usize>,
    pub entry: Option<usize>,
    #[allow(dead_code)]
    pub nodes: Vec<usize>,
}

/// One id found by a folder scan.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct FoundId {
    pub id: u32,
    pub name: String,
    pub file: String,
}

/// A folder scan (serialisable: cached per project by the app).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Scan {
    pub folder: String,
    pub files_read: usize,
    pub kits: Vec<FoundId>,
    pub sirens: Vec<FoundId>,
    pub notes: Vec<String>,
}

/// What an import of a carcols file read (nothing applied yet).
#[derive(Clone, Debug, Default)]
pub struct ImportResult {
    pub text: String,
    pub kits: Vec<Kit>,
    /// (kit index, entry index) of entries whose model matched no scene part
    pub unmatched: Vec<(usize, usize)>,
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    FiveM,
    SinglePlayer,
}

/// One file / section the export will write.
#[derive(Clone, Debug)]
pub struct Planned {
    pub path: String,
    pub what: String,
}

/// A request to turn parts into one mod entry.
#[derive(Clone, Debug, Default)]
pub struct MakeReq {
    pub nodes: Vec<usize>,
    pub slot: String,
    pub bone: String,
    pub label: String,
    pub model: Option<String>,
    pub word: Option<String>,
    pub hides: Vec<String>,
    pub linked: Vec<usize>,
}

fn err(e: impl std::fmt::Display) -> String {
    let s = e.to_string();
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => s,
    }
}

// ------------------------------------------------------------------------------ reading

fn data(doc: &Scene) -> kc::KitsData {
    kc::kits(doc).unwrap_or_default()
}

/// Problem reading the kit data, if any.
pub fn data_error(doc: &Scene) -> Option<String> {
    kc::kits(doc).err().map(err)
}

fn view(doc: &Scene, k: &ModKit, parts: &std::collections::BTreeMap<String, Vec<usize>>) -> Kit {
    let names = |m: &str| -> Vec<String> { parts.get(m).map(|v| v.iter().filter_map(|&i| doc.nodes.get(i).map(|n| n.name.clone())).collect()).unwrap_or_default() };
    Kit {
        name: k.kit_name.clone(),
        id: k.id,
        entries: k
            .visible_mods
            .iter()
            .map(|m| Entry {
                slot: m.mod_type.clone(),
                label: m.mod_shop_label.clone(),
                model: m.model_name.clone(),
                nodes: names(&m.model_name),
                bone: m.bone.clone(),
                linked: m.linked_models.clone(),
                linked_nodes: m.linked_models.iter().flat_map(|l| names(l)).collect(),
                hides: m.turn_off_bones.clone(),
            })
            .collect(),
    }
}

pub fn kits(doc: &Scene) -> Vec<Kit> {
    let parts = kc::mod_parts(doc);
    data(doc).kits.iter().map(|k| view(doc, k, &parts)).collect()
}

/// Cheap change key of the kit data + node flags (cache key for the panel / tree marker).
pub fn key(doc: &Scene) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    doc.prop(kc::PROP_KITS).hash(&mut h);
    for (i, n) in doc.nodes.iter().enumerate() {
        if let Some((_, v)) = n.props.iter().find(|(k, _)| k == kc::NODE_PROP_MOD) {
            (i, v).hash(&mut h);
        }
    }
    doc.nodes.len().hash(&mut h);
    h.finish() | 1
}

/// Mod model a node belongs to (own flag or an ancestor's).
pub fn mod_of(doc: &Scene, node: usize) -> Option<String> {
    kc::mod_of(doc, node).map(str::to_string)
}

// ------------------------------------------------------------------------- presentation

/// Plain words for a `VMT_*` slot (presentation; the core has the raw names).
/// Plain slot name: the core's `info::mod_type_label` (it returns the raw name when unknown).
fn plain_slot(raw: &str) -> String {
    kc::info::mod_type_label(raw).to_string()
}

/// Field help: (raw carcols name, plain words).
pub fn field_help(field: &str) -> (&'static str, &'static str) {
    let raw = match field {
        "label" => "modShopLabel",
        "model" => "modelName",
        "slot" => "type",
        "bone" => "bone",
        "linked" => "linkedModels",
        "hides" => "turnOffBones",
        _ => "",
    };
    if let Some(f) = kc::info::fields().iter().find(|f| !raw.is_empty() && f.carcols == raw) {
        return (f.carcols, f.help);
    }
    match field {
        "kit_name" => ("kitName", "The kit's name. carvariations.meta links the car to its kit by this name."),
        "kit_id" => ("id", "The kit's number. No other car you have installed may use it, or both cars show the wrong parts in the mod shop."),
        "slot" => ("type", "Which mod shop menu the part is listed in. Within one menu, the order below is the option number the game uses."),
        "label" => ("modShopLabel", "The name shown in the mod shop list (a game-text key or plain text)."),
        "model" => ("modelName", "The mod part's own file name: it is exported as <name>.yft beside the car."),
        "bone" => ("bone", "The bone of the car the part is attached to; it moves with that bone."),
        "linked" => ("linkedModels", "Extra parts (their own files) that are fitted together with this one."),
        "hides" => ("turnOffBones", "Stock parts (bones) that disappear while this mod is fitted."),
        "nodes" => ("", "The parts in this scene that make up the mod. They are left out of the base car and written as the mod's own file."),
        _ => ("", ""),
    }
}

pub fn slots() -> Vec<SlotInfo> {
    upfit_meta::kits::MOD_TYPES[..upfit_meta::kits::VISIBLE_MOD_TYPE_COUNT].iter().map(|r| SlotInfo { raw: r.to_string(), label: plain_slot(r) }).collect()
}

pub fn slot_label(raw: &str) -> String {
    plain_slot(raw)
}

/// Bones a mod part can attach to on this car (present in the scene AND known to the game).
pub fn bones(doc: &Scene) -> Vec<String> {
    kc::info::attach_bones(doc)
}

/// The exporter's bone name of a node (picking a stock part = its bone).
pub fn bone_of(doc: &Scene, node: usize) -> Option<String> {
    doc.nodes.get(node).map(upfit_export::rig::bone_name)
}

pub fn is_mod_bone(name: &str) -> bool {
    upfit_meta::kits::is_mod_bone_name(name)
}

pub fn templates() -> Vec<Template> {
    kc::templates()
        .iter()
        .map(|t| Template {
            id: t.key.into(),
            name: t.title.into(),
            blurb: format!("{} menu · attached to {}", plain_slot(t.mod_type), t.bone),
            slot: t.mod_type.into(),
            bone: t.bone.into(),
            word: t.slot_word.into(),
            hides: t.turn_off_bones.iter().map(|s| s.to_string()).collect(),
            label: t.label.into(),
        })
        .collect()
}

/// A plain-words problem with a model name (rules + duplicates), or None when it is fine.
pub fn check_model_name(doc: &Scene, name: &str, skip: Option<(usize, usize)>) -> Option<String> {
    if let Err(why) = kc::naming::check_model_name(name) {
        return Some(format!("Not usable: {why}."));
    }
    for (k, kit) in data(doc).kits.iter().enumerate() {
        for (e, m) in kit.visible_mods.iter().enumerate() {
            if Some((k, e)) != skip && m.model_name.eq_ignore_ascii_case(name) {
                return Some(format!("Another mod already uses {name}."));
            }
        }
    }
    None
}

/// Next free `<vehicle>_<word><n>` (core naming rule), skipping `extra` names too.
pub fn suggest_model_name(doc: &Scene, vehicle: &str, word: &str, extra: &[String]) -> String {
    let taken: BTreeSet<String> = data(doc).model_names().into_iter().map(|(_, m)| m.to_ascii_lowercase()).chain(doc.nodes.iter().map(|n| n.name.to_ascii_lowercase())).chain(extra.iter().map(|s| s.to_ascii_lowercase())).collect();
    kc::naming::suggest_model_name(vehicle, word, &taken)
}

// -------------------------------------------------------------------------------- edits

pub fn add_kit(doc: &Scene, vehicle: &str, id: u32) -> Result<SceneEdit, String> {
    kc::edit::add_kit(doc, kc::edit::new_kit(vehicle, id)).map_err(err)
}

pub fn remove_kit(doc: &Scene, k: usize) -> Result<SceneEdit, String> {
    kc::edit::remove_kit(doc, k).map_err(err)
}

pub fn set_kit_header(doc: &Scene, k: usize, name: &str, id: u32) -> Result<SceneEdit, String> {
    let d = data(doc);
    let kit = d.kits.get(k).ok_or("no such kit")?;
    kc::edit::set_kit_header(doc, k, &kc::edit::KitHeader { kit_name: name.to_string(), id, kit_type: kit.kit_type.clone() }).map_err(err)
}

/// New id for a kit; a name that followed Rockstar's `<id>_<vehicle>_modkit` convention for the
/// old id follows the new id (the core leaves renaming to the caller).
pub fn set_kit_id(doc: &Scene, k: usize, id: u32, vehicle: &str) -> Result<SceneEdit, String> {
    let d = data(doc);
    let kit = d.kits.get(k).ok_or("no such kit")?;
    let name = if kit.kit_name.eq_ignore_ascii_case(&upfit_meta::kits::kit_name_for(kit.id, vehicle)) { upfit_meta::kits::kit_name_for(id, vehicle) } else { kit.kit_name.clone() };
    set_kit_header(doc, k, &name, id)
}

pub fn remove_entry(doc: &Scene, k: usize, e: usize) -> Result<SceneEdit, String> {
    kc::edit::remove_entry(doc, k, e, false).map_err(err)
}

pub fn move_entry(doc: &Scene, k: usize, from: usize, to: usize) -> Result<SceneEdit, String> {
    kc::edit::move_entry(doc, k, from, to).map_err(err)
}

/// Change fields of an entry (the closure edits the core's own entry).
pub fn set_entry(doc: &Scene, k: usize, e: usize, f: impl FnOnce(&mut VisibleMod)) -> Result<SceneEdit, String> {
    let d = data(doc);
    let mut m = d.kits.get(k).and_then(|x| x.visible_mods.get(e)).cloned().ok_or("no such entry")?;
    f(&mut m);
    kc::edit::set_entry(doc, k, e, m).map_err(err)
}

/// A part back to a normal part (an entry left without parts is removed by the core).
pub fn unmark(doc: &Scene, nodes: &[usize]) -> Result<SceneEdit, String> {
    kc::edit::unmark(doc, nodes).map_err(err)
}

/// Flag `nodes` as parts of an existing mod model (import: a part for an unmatched entry).
pub fn assign_parts(doc: &Scene, model: &str, nodes: &[usize]) -> Result<SceneEdit, String> {
    kc::edit::assign_parts(doc, model, nodes).map_err(err)
}

type Step<'a> = Box<dyn FnOnce(&Scene) -> Result<SceneEdit, String> + 'a>;

/// Apply edits one after the other on a texture-less copy (each core call sees the result of
/// the one before) and return them as ONE undo step.
fn chain(doc: &Scene, label: String, steps: Vec<Step<'_>>) -> Result<SceneEdit, String> {
    let mut work = doc.clone_without_textures();
    let mut edits = vec![];
    for s in steps {
        let e = s(&work)?;
        e.apply(&mut work).map_err(|x| x.to_string())?;
        edits.push(e);
    }
    Ok(SceneEdit::Batch { label, edits })
}

/// Make one entry per request in kit `kit` (or in a new kit with id `new_kit`), as ONE undo
/// step. Returns the edit and the model names used.
pub fn make_entries(doc: &Scene, kit: Option<usize>, new_kit: Option<u32>, vehicle: &str, reqs: &[MakeReq], label: String) -> Result<(SceneEdit, Vec<String>), String> {
    let n_kits = data(doc).kits.len();
    let ki = match kit {
        Some(k) if k < n_kits => k,
        _ => n_kits,
    };
    let models = std::cell::RefCell::new(Vec::<String>::new());
    let mut steps: Vec<Step<'_>> = vec![];
    if ki == n_kits {
        let id = new_kit.ok_or("no kit to add to")?;
        steps.push(Box::new(move |s: &Scene| add_kit(s, vehicle, id)));
    }
    for r in reqs {
        let models = &models;
        steps.push(Box::new(move |s: &Scene| {
            let m = kc::MarkRequest {
                kit: ki,
                nodes: r.nodes.clone(),
                vehicle: vehicle.to_string(),
                mod_type: r.slot.clone(),
                bone: r.bone.clone(),
                collision_bone: None,
                label: r.label.clone(),
                model_name: r.model.clone(),
                slot_word: r.word.clone(),
                turn_off_bones: r.hides.clone(),
                linked: r.linked.clone(),
            };
            let (e, name) = kc::edit::mark_as_mod(s, &m).map_err(err)?;
            models.borrow_mut().push(name);
            Ok(e)
        }));
    }
    let e = chain(doc, label, steps)?;
    Ok((e, models.into_inner()))
}

// ------------------------------------------------------------------------------ preview

/// Document nodes the mod-shop preview hides for `choice` (slot -> 0-based option); an empty
/// choice = the stock car (every mod part hidden).
pub fn preview_hidden(doc: &Scene, kit: usize, choice: &std::collections::BTreeMap<String, usize>) -> BTreeSet<usize> {
    let Some(k) = data(doc).kits.into_iter().nth(kit) else { return BTreeSet::new() };
    kc::preview_visibility(doc, &k, choice).hidden().into_iter().collect()
}

/// Stock nodes a list of turn-off bones hides (the wizard dims them while picking), through
/// the core's preview rule.
pub fn hidden_by_bones(doc: &Scene, bones: &[String]) -> BTreeSet<usize> {
    let mut k = kc::edit::new_kit("x", 1);
    let mut m = VisibleMod::new("x_preview1", "VMT_ROOF", "chassis");
    m.turn_off_bones = bones.to_vec();
    k.visible_mods.push(m);
    let choice: std::collections::BTreeMap<String, usize> = [("VMT_ROOF".to_string(), 0usize)].into_iter().collect();
    let mods: BTreeSet<usize> = kc::mod_nodes(doc).into_iter().collect();
    kc::preview_visibility(doc, &k, &choice).hidden().into_iter().filter(|i| !mods.contains(i)).collect()
}

// ------------------------------------------------------------------------------ checks

fn to_core_scan(s: &Scan) -> kc::IdScan {
    kc::IdScan {
        files: vec![],
        kits: s.kits.iter().map(|f| kc::UsedId { id: f.id, name: f.name.clone(), file: PathBuf::from(&f.file) }).collect(),
        sirens: s.sirens.iter().map(|f| kc::UsedId { id: f.id, name: f.name.clone(), file: PathBuf::from(&f.file) }).collect(),
        errors: vec![],
    }
}

pub fn findings(doc: &Scene, model: &str, scan: Option<&Scan>) -> Vec<Finding> {
    let cs = scan.map(to_core_scan);
    let ctx = kc::ValidateContext { model: Some(model), scan: cs.as_ref(), ..Default::default() };
    kc::validate(doc, &ctx)
        .into_iter()
        .map(|f| Finding {
            level: match f.severity {
                kc::Severity::Error => Level::Error,
                kc::Severity::Warning => Level::Warn,
                kc::Severity::Info => Level::Info,
            },
            rule: f.code.to_string(),
            message: f.message,
            hint: f.hint,
            kit: f.kit,
            entry: f.entry,
            nodes: f.nodes,
        })
        .collect()
}

/// Siren ids other cars in the scanned folder use (the checks core's context, so the
/// siren-id fixes pick a free id).
pub fn other_siren_ids(scan: &Scan) -> Vec<(u32, String)> {
    upfit_kits::checks::context_from_scan(&to_core_scan(scan))
}

/// True for a finding about the kit id clashing with another car / kit.
pub fn is_clash(f: &Finding) -> bool {
    matches!(f.rule.as_str(), "63/K02" | "63/K04")
}

pub fn scan_folder(dir: &Path) -> Result<Scan, String> {
    let s = kc::scan_ids(dir).map_err(err)?;
    let mut notes: Vec<String> = s.errors.iter().map(|(p, e)| format!("Could not read {}: {e}", p.display())).collect();
    for (id, users) in s.kit_clashes() {
        notes.push(format!("Kit id {id} is already used twice in this folder: {}", users.iter().map(|u| format!("{} ({})", u.name, u.file.display())).collect::<Vec<_>>().join(", ")));
    }
    Ok(Scan {
        folder: dir.display().to_string(),
        files_read: s.files.len(),
        kits: s.kits.iter().map(|u| FoundId { id: u.id, name: u.name.clone(), file: u.file.display().to_string() }).collect(),
        sirens: s.sirens.iter().map(|u| FoundId { id: u.id, name: u.name.clone(), file: u.file.display().to_string() }).collect(),
        notes,
    })
}

/// Kit ids in use: the project's other kits and the scanned folder.
fn used_ids(doc: &Scene, except: Option<usize>, scan: Option<&Scan>) -> BTreeSet<u32> {
    data(doc).kits.iter().enumerate().filter(|(i, _)| Some(*i) != except).map(|(_, k)| k.id).chain(scan.into_iter().flat_map(|s| s.kits.iter().map(|f| f.id))).collect()
}

/// A free kit id single player and FiveM both take (1023 at most).
pub fn pick_free_id(doc: &Scene, except: Option<usize>, scan: Option<&Scan>, seed: &str) -> u32 {
    kc::scan::free_kit_id_single_player(&used_ids(doc, except, scan), seed).unwrap_or(*kc::scan::default_range().start())
}

/// A free id above 1023: FiveM, or single player with a kit limit adjuster.
pub fn pick_high_id(doc: &Scene, except: Option<usize>, scan: Option<&Scan>, seed: &str) -> u32 {
    kc::free_id(&used_ids(doc, except, scan), kc::scan::high_range(), seed).unwrap_or(*kc::scan::high_range().start())
}

/// Kit ids of the scanned folder, for the checks core's one-click fix.
pub fn other_kit_ids(scan: &Scan) -> BTreeSet<u32> {
    scan.kits.iter().map(|k| k.id).collect()
}

/// `f` in the checks core's shape when that core has a one-click fix for it.
pub fn fixable(f: &Finding) -> Option<upfit_export::checks::CheckFinding> {
    if f.rule != "63/K21" {
        return None;
    }
    let core = kc::Finding { code: "63/K21", severity: kc::Severity::Warning, message: f.message.clone(), hint: f.hint.clone(), kit: f.kit, entry: None, nodes: vec![] };
    kc::checks::from_kits(&Scene::default(), &[core]).pop()
}

// ------------------------------------------------------------------------------ import

/// Read a carcols file's kits (nothing applied). An entry matches a scene part when a part
/// already carries the model's flag or is named like the model.
pub fn read_carcols(doc: &Scene, text: &str) -> Result<ImportResult, String> {
    let f = upfit_meta::carcols::CarcolsFile::parse(text).map_err(err)?;
    let found = f.kits().map_err(err)?;
    if found.is_empty() {
        return Err("the file has no <Kits> entries".into());
    }
    let parts = kc::mod_parts(doc);
    let mut r = ImportResult { text: text.to_string(), ..Default::default() };
    let have: BTreeSet<u32> = data(doc).kits.iter().map(|k| k.id).collect();
    for (ki, k) in found.iter().enumerate() {
        if have.contains(&k.id) {
            r.notes.push(format!("Kit id {} is already in this project: importing would be refused (remove or renumber the project's kit first).", k.id));
        }
        let mut v = view(doc, k, &parts);
        for (ei, e) in v.entries.iter_mut().enumerate() {
            if e.nodes.is_empty() {
                if let Some(n) = doc.nodes.iter().find(|n| n.name.eq_ignore_ascii_case(&e.model)) {
                    e.nodes = vec![n.name.clone()];
                } else {
                    r.unmatched.push((ki, ei));
                }
            }
        }
        if !k.link_mods.is_empty() {
            r.notes.push(format!("Kit {}: {} linked model(s) read; their parts stay unassigned.", k.kit_name, k.link_mods.len()));
        }
        r.kits.push(v);
    }
    Ok(r)
}

/// Import the kits and flag the matched / assigned parts, as ONE undo step.
pub fn apply_import(doc: &Scene, r: &ImportResult) -> Result<SceneEdit, String> {
    let text = r.text.clone();
    let mut steps: Vec<Step<'_>> = vec![Box::new(move |s: &Scene| kc::edit::import_carcols(s, &text, None).map_err(err))];
    for k in &r.kits {
        for e in &k.entries {
            if e.nodes.is_empty() {
                continue;
            }
            let model = e.model.clone();
            let names = e.nodes.clone();
            steps.push(Box::new(move |s: &Scene| {
                let idx: Vec<usize> = names.iter().filter_map(|n| s.nodes.iter().position(|x| x.name.eq_ignore_ascii_case(n))).collect();
                assign_parts(s, &model, &idx)
            }));
        }
    }
    chain(doc, format!("Import {} mod kit(s)", r.kits.len()), steps)
}

// ------------------------------------------------------------------------------ export

/// The mod files + meta sections the package build writes for the kits, per layout: the core's
/// `upfit_export::kits::package_plan` (the same functions the package writer uses), under the
/// layout's folder (`fivem/<name>/` or `lml/<name>/`, as `build_package` names them). A file
/// whose model has no flagged scene part is marked: the export cannot write it.
pub fn planned_files(doc: &Scene, model: &str, layout: Layout) -> Option<Vec<Planned>> {
    let plan = upfit_export::kits::package_plan(doc);
    if plan.files.is_empty() && plan.carvariations_kits.is_empty() {
        return Some(vec![]);
    }
    let root = match layout {
        Layout::FiveM => format!("fivem/{model}/"),
        Layout::SinglePlayer => format!("lml/{model}/"),
    };
    let flagged: BTreeSet<String> = upfit_export::kits::flagged_models(doc).into_iter().map(|m| format!("stream/{}.yft", m.to_ascii_lowercase())).collect();
    let mut out = vec![];
    for f in &plan.files {
        let what = if flagged.contains(&f.to_ascii_lowercase()) { "mod part file (from its flagged scene parts)".to_string() } else { "NOT written: the kit lists it but no scene part is flagged as this mod".to_string() };
        out.push(Planned { path: format!("{root}{f}"), what });
    }
    let n_kits = plan.carvariations_kits.len();
    out.push(Planned { path: format!("{root}data/carcols.meta"), what: format!("<Kits>: {n_kits} kit(s) merged in ({} lines)", plan.carcols_kits.lines().count()) });
    out.push(Planned { path: format!("{root}data/carvariations.meta"), what: format!("<kits>: {} linked to {model}", plan.carvariations_kits.join(", ")) });
    Some(out)
}

/// Mod model files the core's export writes (lower-case `<model>.yft`), for the export check.
pub fn exported_mod_files(doc: &Scene) -> BTreeSet<String> {
    let names: BTreeSet<String> = data(doc).model_names().into_iter().map(|(_, m)| m.to_ascii_lowercase()).collect();
    upfit_export::kits::flagged_models(doc).into_iter().filter(|m| names.contains(&m.to_ascii_lowercase())).map(|m| format!("{}.yft", m.to_ascii_lowercase())).collect()
}

// ------------------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use upfit_mesh::create::{add_primitive, PrimitiveOptions, PrimitiveShape};
    use upfit_scene::glam::{Mat4, Vec3};
    use upfit_scene::{Node, NodeKind};

    /// Layer > chassis > bumper_f (stock part the push bar hides), lbar_a, lbar_b, pbar (boxes).
    fn scene() -> Scene {
        let mut s = Scene { name: "kitui".into(), ..Default::default() };
        let mut layer = Node::new("Layer 0", NodeKind::Layer);
        layer.children = vec![1];
        let mut ch = Node::new("chassis", NodeKind::Dummy);
        ch.parent = Some(0);
        s.nodes = vec![layer, ch];
        s.roots = vec![0];
        for (name, y, z) in [("bodyshell", 0.5, 0.0), ("bumper_f", 0.3, -2.0), ("lbar_a", 1.5, 0.0), ("lbar_b", 1.55, 0.0), ("pbar", 0.4, -2.3)] {
            let mut o = PrimitiveOptions::new(PrimitiveShape::Box { size: Vec3::new(1.0, 0.1, 0.2), segments: [1; 3] }, Some(1));
            o.transform = Mat4::from_translation(Vec3::new(0.0, y, z));
            o.name = Some(name.into());
            add_primitive(&s, &o).unwrap().edit.apply(&mut s).unwrap();
        }
        s
    }

    fn n(s: &Scene, name: &str) -> usize {
        s.nodes.iter().position(|x| x.name == name).unwrap()
    }

    fn state(s: &Scene) -> String {
        let mut o = format!("{:?}\n", s.props);
        for x in &s.nodes {
            o += &format!("{} {:?}\n", x.name, x.props);
        }
        o
    }

    fn req(s: &Scene, parts: &[&str], slot: &str, label: &str, hides: &[&str]) -> MakeReq {
        MakeReq { nodes: parts.iter().map(|p| n(s, p)).collect(), slot: slot.into(), bone: "chassis".into(), label: label.into(), model: None, word: None, hides: hides.iter().map(|h| h.to_string()).collect(), linked: vec![] }
    }

    #[test]
    fn make_several_is_one_step_and_undo_restores() {
        let mut s = scene();
        let before = state(&s);
        let reqs = vec![req(&s, &["lbar_a"], "VMT_ROOF", "LIGHTBAR_1", &[]), req(&s, &["lbar_b"], "VMT_ROOF", "LIGHTBAR_2", &[])];
        let (e, models) = make_entries(&s, None, Some(1500), "kitui", &reqs, "Make 2".into()).unwrap();
        assert_eq!(models, vec!["kitui_roof1", "kitui_roof2"]);
        assert!(matches!(e, SceneEdit::Batch { .. }));
        e.apply(&mut s).unwrap();
        let k = kits(&s);
        assert_eq!(k.len(), 1);
        assert_eq!(k[0].id, 1500);
        assert_eq!(k[0].entries.iter().map(|x| (x.label.as_str(), x.nodes.clone())).collect::<Vec<_>>(), vec![("LIGHTBAR_1", vec!["lbar_a".to_string()]), ("LIGHTBAR_2", vec!["lbar_b".to_string()])]);
        e.invert().apply(&mut s).unwrap();
        assert_eq!(state(&s), before, "one undo restores props + node flags");
    }

    #[test]
    fn preview_is_the_cores_rule() {
        let mut s = scene();
        let reqs = vec![req(&s, &["lbar_a"], "VMT_ROOF", "L1", &[]), req(&s, &["lbar_b"], "VMT_ROOF", "L2", &[]), req(&s, &["pbar"], "VMT_BUMPER_F", "PB", &["bumper_f"])];
        make_entries(&s, None, Some(1500), "kitui", &reqs, "x".into()).unwrap().0.apply(&mut s).unwrap();
        let core = kc::kits(&s).unwrap().kits[0].clone();
        for choice in [vec![], vec![("VMT_ROOF", 0)], vec![("VMT_ROOF", 1), ("VMT_BUMPER_F", 0)]] {
            let c: std::collections::BTreeMap<String, usize> = choice.iter().map(|(a, b)| (a.to_string(), *b)).collect();
            let want: BTreeSet<usize> = kc::preview_visibility(&s, &core, &c).hidden().into_iter().collect();
            assert_eq!(preview_hidden(&s, 0, &c), want);
        }
        let opt1: std::collections::BTreeMap<String, usize> = [("VMT_ROOF".to_string(), 0)].into_iter().collect();
        let names: BTreeSet<String> = preview_hidden(&s, 0, &opt1).into_iter().map(|i| s.nodes[i].name.clone()).collect();
        assert!(names.contains("lbar_b") && names.contains("pbar") && !names.contains("lbar_a") && !names.contains("bumper_f"), "{names:?}");
        let opt2: std::collections::BTreeMap<String, usize> = [("VMT_BUMPER_F".to_string(), 0)].into_iter().collect();
        assert!(preview_hidden(&s, 0, &opt2).contains(&n(&s, "bumper_f")));
        // the wizard's dimmed set for "hide bumper_f" = the stock bumper, never a mod part
        assert_eq!(hidden_by_bones(&s, &["bumper_f".into()]), [n(&s, "bumper_f")].into_iter().collect());
    }

    #[test]
    fn listing_matches_flagged_models() {
        let mut s = scene();
        let reqs = vec![req(&s, &["lbar_a"], "VMT_ROOF", "L1", &[])];
        make_entries(&s, None, Some(1500), "kitui", &reqs, "x".into()).unwrap().0.apply(&mut s).unwrap();
        let f: Vec<String> = planned_files(&s, "kitui", Layout::FiveM).unwrap().into_iter().map(|p| p.path).collect();
        assert_eq!(f, vec!["fivem/kitui/stream/kitui_roof1.yft", "fivem/kitui/data/carcols.meta", "fivem/kitui/data/carvariations.meta"]);
        let sp: Vec<String> = planned_files(&s, "kitui", Layout::SinglePlayer).unwrap().into_iter().map(|p| p.path).collect();
        assert!(sp[0].starts_with("lml/kitui/stream/"));
        assert_eq!(exported_mod_files(&s), ["kitui_roof1.yft".to_string()].into_iter().collect());
    }

    #[test]
    fn ids_scan_and_free_id() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kits/server");
        let sc = scan_folder(&dir).unwrap();
        assert_eq!(sc.files_read, 2);
        assert_eq!(sc.kits.iter().map(|k| k.id).collect::<Vec<_>>(), vec![1500, 2201]);
        assert_eq!(sc.sirens.len(), 3);
        let mut s = scene();
        add_kit(&s, "kitui", 1500).unwrap().apply(&mut s).unwrap();
        let f = findings(&s, "kitui", Some(&sc));
        assert!(f.iter().any(|x| x.rule == "63/K04" && x.level == Level::Error && is_clash(x)), "{f:?}");
        let free = pick_free_id(&s, Some(0), Some(&sc), "kitui");
        assert!((1000..=1023).contains(&free), "{free}");
        assert!(pick_high_id(&s, Some(0), Some(&sc), "kitui") > 1023);
        // 1500 is also too high for single player, and the core offers its fix
        let high = f.iter().find(|x| x.rule == "63/K21").expect("K21");
        let cx = upfit_export::checks::CheckContext { model: Some("kitui".into()), other_kit_ids: Some(other_kit_ids(&sc)), ..Default::default() };
        let mut t = s.clone();
        upfit_export::checks::fix_for(&t, &fixable(high).unwrap(), &cx).unwrap().edit.apply(&mut t).unwrap();
        assert!(!findings(&t, "kitui", Some(&sc)).iter().any(|x| x.rule == "63/K21" || is_clash(x)));
        set_kit_header(&s, 0, "1500_kitui_modkit", free).unwrap().apply(&mut s).unwrap();
        assert!(!findings(&s, "kitui", Some(&sc)).iter().any(is_clash));
    }

    #[test]
    fn import_matches_by_name_and_assigns() {
        let mut s = scene();
        // the fixture's first entry is named like a scene part
        let pb = n(&s, "pbar");
        s.nodes[pb].name = "pushbar_a".into();
        let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/kits/import_carcols.meta")).unwrap();
        let before = state(&s);
        let mut r = read_carcols(&s, &text).unwrap();
        assert_eq!(r.kits[0].entries[0].nodes, vec!["pushbar_a".to_string()]);
        assert_eq!(r.unmatched, vec![(0, 1)]);
        r.kits[0].entries[1].nodes = vec!["lbar_b".into()];
        let e = apply_import(&s, &r).unwrap();
        e.apply(&mut s).unwrap();
        let k = kits(&s);
        assert_eq!(k[0].id, 1777);
        assert_eq!(k[0].entries[1].nodes, vec!["lbar_b".to_string()]);
        e.invert().apply(&mut s).unwrap();
        assert_eq!(state(&s), before);
    }
}
