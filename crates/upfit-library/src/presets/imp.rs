//! Presets implementation: storage, save from project, plan (= dry run), apply, zip.

use super::*;
use crate::error::Error;
use crate::sirens;
use crate::store;
use crate::zipio;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::Write;
use upfit_meta::carcols::{LightSetting, SirenLight, SirenSetting};
use upfit_meta::template::{self, CARVARIATIONS, HANDLING, VEHICLES};
use upfit_meta::xml::Element;
use upfit_project::doc::MaterialDoc;
use upfit_project::{BlobHash, ImportOptions, Op};
use upfit_scene::Scene;

/// Rig preset keys (bone properties edited in the Rig panel).
pub(crate) const RIG_KEYS: &[&str] = &["upfit.joint", "upfit.bone_flags", "upfit.bone_tag"];
pub(crate) const EXTRA_KEY: &str = "upfit.extra_flags";
pub(crate) const PROP_LIGHTS: &str = "upfit.carcols.lights";
pub(crate) const PROP_GRID: &str = "upfit.siren_grid.layout";
const PARKED: &str = "parked";
/// Size limits of a preset zip: preset.json, and all textures together (they are held in memory).
const MAX_PRESET: u64 = 64 << 20;
const MAX_PRESET_TEXTURES: u64 = 1 << 30;

fn other(e: impl std::fmt::Display) -> Error {
    Error::Other(e.to_string())
}

// ------------------------------------------------------------------ storage --

fn kind_dir(lib: &Library, k: PresetKind) -> PathBuf {
    lib.presets_dir().join(k.dir_name())
}

fn tex_dir(lib: &Library) -> PathBuf {
    lib.presets_dir().join(PRESET_TEXTURES_DIR)
}

fn read_preset(dir: &Path) -> Result<Preset> {
    let p = dir.join(PRESET_FILE);
    let t = fs::read_to_string(&p).map_err(|e| Error::io(&p, e))?;
    let pr: Preset = serde_json::from_str(&t).map_err(|e| Error::Format { path: p.clone(), msg: e.to_string() })?;
    if pr.meta.format > PRESET_FORMAT {
        return Err(Error::Format { path: p, msg: format!("preset format {} is newer than this Upfit ({PRESET_FORMAT})", pr.meta.format) });
    }
    Ok(pr)
}

pub(super) fn body_hash(b: &PresetBody) -> String {
    BlobHash::of(&serde_json::to_vec(b).unwrap_or_default()).hex()
}

fn scan(lib: &Library) -> Vec<PresetEntry> {
    let mut out = vec![];
    for k in PresetKind::ALL {
        let Ok(rd) = fs::read_dir(kind_dir(lib, k)) else { continue };
        let mut dirs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).filter(|e| e.path().is_dir() && !e.file_name().to_string_lossy().starts_with('.')).map(|e| e.path()).collect();
        dirs.sort();
        for d in dirs {
            if let Ok(p) = read_preset(&d) {
                if p.meta.kind == k {
                    out.push(PresetEntry { preset: p, dir: d });
                }
            }
        }
    }
    out
}

pub(super) fn search(lib: &Library, q: &PresetQuery) -> Vec<PresetEntry> {
    let mut v: Vec<PresetEntry> = scan(lib)
        .into_iter()
        .filter(|e| {
            let m = &e.preset.meta;
            if q.kind.is_some_and(|k| k != m.kind) {
                return false;
            }
            if !q.tags.iter().filter(|t| !t.trim().is_empty()).all(|t| m.tags.iter().any(|x| x.eq_ignore_ascii_case(t.trim()))) {
                return false;
            }
            let fields = [m.name.as_str(), m.description.as_str(), m.credits.author.as_str(), m.id.as_str(), m.source.as_str()];
            q.text.split_whitespace().all(|w| {
                let w = w.to_lowercase();
                fields.iter().any(|f| f.to_lowercase().contains(&w)) || m.tags.iter().any(|t| t.to_lowercase().contains(&w))
            })
        })
        .collect();
    v.sort_by(|a, b| (a.preset.meta.kind, a.preset.meta.name.to_lowercase(), &a.preset.meta.id).cmp(&(b.preset.meta.kind, b.preset.meta.name.to_lowercase(), &b.preset.meta.id)));
    v
}

use store::valid_id;

pub(super) fn get(lib: &Library, id: &PresetId) -> Result<PresetEntry> {
    if !valid_id(&id.0) {
        return Err(Error::NotFound(id.0.clone()));
    }
    for k in PresetKind::ALL {
        let d = kind_dir(lib, k).join(&id.0);
        if d.join(PRESET_FILE).is_file() {
            return Ok(PresetEntry { preset: read_preset(&d)?, dir: d });
        }
    }
    Err(Error::NotFound(id.0.clone()))
}

pub(super) fn find(lib: &Library, s: &str) -> Result<PresetEntry> {
    if let Ok(e) = get(lib, &PresetId(s.trim().into())) {
        return Ok(e);
    }
    let hits: Vec<PresetEntry> = scan(lib).into_iter().filter(|e| e.preset.meta.name.eq_ignore_ascii_case(s.trim())).collect();
    match hits.len() {
        1 => Ok(hits.into_iter().next().unwrap()),
        0 => Err(Error::NotFound(s.into())),
        n => Err(Error::Other(format!("{n} presets are named {s:?}; use the id ({})", hits.iter().map(|e| e.preset.meta.id.0.as_str()).collect::<Vec<_>>().join(", ")))),
    }
}

/// Write `<presets>/textures/<hash>.dds` (content-addressed; existing = deduped). Returns the hash.
fn store_texture(lib: &Library, dds: &[u8]) -> Result<String> {
    let h = BlobHash::of(dds).hex();
    let p = tex_dir(lib).join(format!("{h}.dds"));
    if p.is_file() && fs::read(&p).map(|b| BlobHash::of(&b).hex() == h).unwrap_or(false) {
        return Ok(h);
    }
    fs::create_dir_all(tex_dir(lib)).map_err(|e| Error::io(tex_dir(lib), e))?;
    store::write_bytes_atomic(&p, dds)?;
    Ok(h)
}

fn load_texture(lib: &Library, hash: &str) -> Result<Vec<u8>> {
    // the hash is a text from preset.json: a path there would be opened, even on another computer
    if !store::is_blob_name(hash) {
        return Err(other(format!("preset texture `{}` is not a content hash", hash.escape_debug())));
    }
    let p = tex_dir(lib).join(format!("{hash}.dds"));
    let b = fs::read(&p).map_err(|e| Error::io(&p, e))?;
    if BlobHash::of(&b).hex() != hash {
        return Err(Error::Format { path: p, msg: "texture content does not match its hash".into() });
    }
    Ok(b)
}

/// temp folder -> preset.json -> verify -> rename (replace = old folder parked).
fn write_preset(lib: &Library, mut preset: Preset, replace: Option<&PresetId>) -> Result<PresetMeta> {
    let old = match replace {
        Some(id) => Some(get(lib, id)?),
        None => None,
    };
    if let Some(o) = &old {
        if o.preset.meta.kind != preset.meta.kind {
            return Err(Error::Other(format!("{} is a {} preset; cannot replace it with a {} preset", o.preset.meta.id, o.preset.meta.kind.label(), preset.meta.kind.label())));
        }
        preset.meta.id = o.preset.meta.id.clone();
        preset.meta.created = o.preset.meta.created.clone();
        preset.meta.version = if o.preset.meta.content_hash == preset.meta.content_hash { o.preset.meta.version } else { o.preset.meta.version + 1 };
    }
    let kd = kind_dir(lib, preset.meta.kind);
    fs::create_dir_all(&kd).map_err(|e| Error::io(&kd, e))?;
    let final_dir = kd.join(&preset.meta.id.0);
    if old.is_none() && final_dir.exists() {
        return Err(Error::Other(format!("{} already exists", final_dir.display())));
    }
    let tmp = store::temp_dir_for(&final_dir);
    fs::create_dir_all(&tmp).map_err(|e| Error::io(&tmp, e))?;
    store::write_json_atomic(&tmp.join(PRESET_FILE), &preset)?;
    let back = read_preset(&tmp)?;
    if back != preset || body_hash(&back.body) != preset.meta.content_hash {
        let p = park_dir(lib, &tmp)?;
        return Err(Error::Other(format!("preset did not read back equal (moved to {})", p.display())));
    }
    if let Some(o) = &old {
        park_dir(lib, &o.dir)?;
    }
    fs::rename(&tmp, &final_dir).map_err(|e| Error::io(&tmp, e))?;
    Ok(preset.meta)
}

fn park_dir(lib: &Library, dir: &Path) -> Result<PathBuf> {
    let parked = lib.presets_dir().join(PARKED);
    fs::create_dir_all(&parked).map_err(|e| Error::io(&parked, e))?;
    let base = dir.file_name().map(|s| s.to_string_lossy().trim_start_matches('.').to_string()).unwrap_or_default();
    let mut k = 0;
    let dst = loop {
        let d = parked.join(format!("{base}_{k}"));
        if !d.exists() {
            break d;
        }
        k += 1;
    };
    fs::rename(dir, &dst).map_err(|e| Error::io(dir, e))?;
    Ok(dst)
}

pub(super) fn park(lib: &Library, id: &PresetId) -> Result<PathBuf> {
    let e = get(lib, id)?;
    park_dir(lib, &e.dir)
}

pub(super) fn update_meta(lib: &Library, m: &PresetMeta) -> Result<PresetMeta> {
    let cur = get(lib, &m.id)?;
    let mut p = cur.preset.clone();
    if !m.name.trim().is_empty() {
        p.meta.name = m.name.trim().to_string();
    }
    p.meta.description = m.description.clone();
    p.meta.tags = crate::save::normalize_tags(&m.tags);
    p.meta.credits = m.credits.clone();
    p.meta.source = m.source.clone();
    p.meta.modified = upfit_project::time::now_rfc3339();
    store::write_json_atomic(&cur.dir.join(PRESET_FILE), &p)?;
    Ok(p.meta)
}

// ---------------------------------------------------------------------- save --

fn nodes_named(s: &Scene, name: &str) -> Vec<usize> {
    s.nodes.iter().enumerate().filter(|(_, n)| n.name.eq_ignore_ascii_case(name)).map(|(i, _)| i).collect()
}

fn node_prop<'a>(s: &'a Scene, i: usize, key: &str) -> Option<&'a str> {
    s.nodes[i].props.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Props `keys` of bone `name` (first node of that name carrying each key).
fn bone_props(s: &Scene, name: &str, keys: &[&str]) -> Vec<(String, String)> {
    let nodes = nodes_named(s, name);
    let mut out = vec![];
    for k in keys {
        if let Some(v) = nodes.iter().find_map(|&i| node_prop(s, i, k)) {
            out.push((k.to_string(), v.to_string()));
        }
    }
    out
}

fn is_extra_bone(name: &str) -> bool {
    upfit_meta::vehicles::extra_index(name).is_some()
}

/// Meta field defaults for a meta preset with no explicit selection.
pub(crate) const DEFAULT_META_FIELDS: &[(&str, &str)] = &[
    (VEHICLES, "vehicleClass"),
    (VEHICLES, "lodDistances"),
    (VEHICLES, "audioNameHash"),
    (VEHICLES, "wheelScale"),
    (VEHICLES, "wheelScaleRear"),
    (HANDLING, "fMass"),
    (HANDLING, "fInitialDragCoeff"),
    (HANDLING, "fPercentSubmerged"),
    (HANDLING, "fDriveBiasFront"),
    (HANDLING, "nInitialDriveGears"),
    (HANDLING, "fInitialDriveForce"),
    (HANDLING, "fDriveInertia"),
    (HANDLING, "fInitialDriveMaxFlatVel"),
    (HANDLING, "fBrakeForce"),
    (HANDLING, "fBrakeBiasFront"),
    (HANDLING, "fHandBrakeForce"),
    (HANDLING, "fSteeringLock"),
    (HANDLING, "fTractionCurveMax"),
    (HANDLING, "fTractionCurveMin"),
    (HANDLING, "fTractionCurveLateral"),
    (HANDLING, "fSuspensionForce"),
    (HANDLING, "fSuspensionCompDamp"),
    (HANDLING, "fSuspensionReboundDamp"),
    (HANDLING, "fAntiRollBarForce"),
];

/// A parsed project metadata file with the item of the project's model.
enum MetaFile {
    V(upfit_meta::vehicles::VehiclesMeta, usize),
    H(upfit_meta::handling::HandlingMeta, usize),
    C(upfit_meta::carvariations::CarVariationsMeta, usize),
}

fn el_get(it: &Element, f: &str) -> Option<String> {
    let c = it.child(f)?;
    Some(c.attr("value").map(str::to_string).unwrap_or_else(|| c.text_trim()))
}

fn el_set(it: &mut Element, f: &str, v: &str) -> bool {
    let Some(c) = it.child_mut(f) else { return false };
    if c.attr("value").is_some() {
        c.set_attr("value", v);
    } else {
        c.set_text(v);
    }
    true
}

impl MetaFile {
    fn open(set: &BTreeMap<String, String>, file: &str) -> std::result::Result<MetaFile, String> {
        let text = set.get(file).ok_or_else(|| format!("the project has no {file} yet (create the metadata in the Meta tab first)"))?;
        let model = template::model_name(set).unwrap_or_default();
        Ok(match file {
            VEHICLES => {
                let v = upfit_meta::vehicles::VehiclesMeta::parse(text).map_err(|e| e.to_string())?;
                let i = v.model_names().iter().position(|m| m.eq_ignore_ascii_case(&model)).unwrap_or(0);
                MetaFile::V(v, i)
            }
            HANDLING => {
                let h = upfit_meta::handling::HandlingMeta::parse(text).map_err(|e| e.to_string())?;
                let hid = set.get(VEHICLES).and_then(|t| upfit_meta::vehicles::VehiclesMeta::parse(t).ok()).and_then(|v| v.get(0, "handlingId"));
                let i = hid.and_then(|h_id| h.find(&h_id)).unwrap_or(0);
                MetaFile::H(h, i)
            }
            CARVARIATIONS => {
                let c = upfit_meta::carvariations::CarVariationsMeta::parse(text).map_err(|e| e.to_string())?;
                let i = c.find(&model).unwrap_or(0);
                MetaFile::C(c, i)
            }
            f => return Err(format!("{f}: meta presets cover vehicles.meta, handling.meta and carvariations.meta")),
        })
    }
    fn get(&self, field: &str) -> Option<String> {
        match self {
            MetaFile::V(v, i) => v.get(*i, field).or_else(|| v.items().get(*i).and_then(|it| el_get(it, field))),
            MetaFile::H(h, i) => h.get(*i, field).or_else(|| h.items().get(*i).and_then(|it| el_get(it, field))),
            MetaFile::C(c, i) => c.items().get(*i).and_then(|it| el_get(it, field)),
        }
    }
    fn set(&mut self, field: &str, value: &str) -> bool {
        match self {
            MetaFile::V(v, i) => upfit_meta::vehicles::spec(field).is_some() && v.set(*i, field, value) || v.item_mut(*i).is_some_and(|it| el_set(it, field, value)),
            MetaFile::H(h, i) => upfit_meta::handling::spec(field).is_some() && h.set(*i, field, value) || h.item_mut(*i).is_some_and(|it| el_set(it, field, value)),
            MetaFile::C(c, i) => c.item_mut(*i).is_some_and(|it| el_set(it, field, value)),
        }
    }
    fn text(&self) -> String {
        match self {
            MetaFile::V(v, _) => v.to_string(),
            MetaFile::H(h, _) => h.to_string(),
            MetaFile::C(c, _) => c.to_string(),
        }
    }
}

fn extras_tokens(set: &BTreeMap<String, String>) -> (Vec<String>, Vec<String>) {
    let Ok(m) = MetaFile::open(set, VEHICLES) else { return (vec![], vec![]) };
    let MetaFile::V(v, i) = &m else { return (vec![], vec![]) };
    let mut flags: Vec<String> = vec![];
    for f in v.flags(*i).into_iter().filter(|f| f.starts_with("FLAG_EXTRAS")) {
        if !flags.contains(&f) {
            flags.push(f);
        }
    }
    let req = v.get(*i, "requiredExtras").map(|s| s.split_whitespace().map(str::to_string).collect()).unwrap_or_default();
    (flags, req)
}

pub(super) fn save_from_project(lib: &Library, project: &Project, kind: PresetKind, sel: &PresetSelection, d: PresetDraft) -> Result<PresetMeta> {
    let s = project.scene();
    let body = match kind {
        PresetKind::Material => {
            let idx: Vec<usize> = if sel.materials.is_empty() { (0..s.materials.len()).collect() } else { sel.materials.clone() };
            if idx.is_empty() {
                return Err(Error::Other("material preset: the project has no materials".into()));
            }
            let mut mp = MaterialPreset::default();
            let mut tex_map: HashMap<usize, usize> = HashMap::new();
            for &mi in &idx {
                let m = s.materials.get(mi).ok_or_else(|| Error::Other(format!("material {mi} does not exist ({} materials)", s.materials.len())))?;
                let doc = MaterialDoc::from_material(m);
                let mut refs = vec![];
                for tr in &doc.textures {
                    let slot = serde_json::to_value(tr).map_err(other)?["slot"].clone();
                    let texture = match tr.texture {
                        Some(ti) if ti < s.textures.len() => Some(match tex_map.get(&ti) {
                            Some(&k) => k,
                            None => {
                                let t = &s.textures[ti];
                                let blob = match &t.dds {
                                    Some(dds) => Some(store_texture(lib, dds)?),
                                    None => None,
                                };
                                mp.textures.push(PresetTexture { name: t.name.clone(), blob, width: t.width, height: t.height, mip_levels: t.mip_levels, format: t.format.clone(), dictionary: t.dictionary.clone() });
                                tex_map.insert(ti, mp.textures.len() - 1);
                                mp.textures.len() - 1
                            }
                        }),
                        _ => None,
                    };
                    refs.push(PresetTextureRef { slot, texture, name: tr.name.clone() });
                }
                let mut v = serde_json::to_value(&doc).map_err(other)?;
                if let Some(o) = v.as_object_mut() {
                    o.remove("textures");
                    o.remove("source_id");
                }
                mp.materials.push(PresetMaterial { material: v, textures: refs });
            }
            PresetBody::Material(mp)
        }
        PresetKind::Lighting => {
            let any = sel.sirens || sel.lights || sel.grid_layout;
            let (si, li, gl) = if any { (sel.sirens, sel.lights, sel.grid_layout) } else { (true, true, true) };
            let parse = |k: &str| s.prop(k).and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok());
            let lp = LightingPreset {
                sirens: if si { parse(sirens::PROP_SIRENS) } else { None },
                lights: if li { parse(PROP_LIGHTS) } else { None },
                siren_grid_layout: if gl { s.prop(PROP_GRID).map(str::to_string) } else { None },
                siren_limit: Some(sirens::siren_limit(s)),
            };
            if lp.sirens.is_none() && lp.lights.is_none() && lp.siren_grid_layout.is_none() {
                return Err(Error::Other("lighting preset: the project has no siren / light setting yet (Lighting tab)".into()));
            }
            PresetBody::Lighting(lp)
        }
        PresetKind::Rig | PresetKind::Extras => {
            let keys: &[&str] = if kind == PresetKind::Rig { RIG_KEYS } else { &[EXTRA_KEY] };
            let mut names: Vec<String> = if sel.bones.is_empty() {
                let mut seen = BTreeSet::new();
                s.nodes
                    .iter()
                    .filter(|n| if kind == PresetKind::Extras { is_extra_bone(&n.name) } else { n.props.iter().any(|(k, _)| keys.contains(&k.as_str())) })
                    .filter(|n| seen.insert(n.name.to_ascii_lowercase()))
                    .map(|n| n.name.clone())
                    .collect()
            } else {
                sel.bones.clone()
            };
            names.retain(|n| !n.trim().is_empty());
            let mut bones = vec![];
            for n in &names {
                if nodes_named(s, n).is_empty() {
                    return Err(Error::Other(format!("bone {n} is not in the project")));
                }
                let props = bone_props(s, n, keys);
                if !props.is_empty() || kind == PresetKind::Extras {
                    bones.push(BoneProps { bone: n.clone(), props });
                }
            }
            if kind == PresetKind::Rig {
                if bones.is_empty() {
                    return Err(Error::Other("rig preset: no bone carries joint / bone flag / tag properties".into()));
                }
                PresetBody::Rig(RigPreset { bones })
            } else {
                let (flags, required_extras) = extras_tokens(&template::from_props(&s.props));
                if bones.is_empty() && flags.is_empty() && required_extras.is_empty() {
                    return Err(Error::Other("extras preset: the project has no extra bones and no extras flags".into()));
                }
                PresetBody::Extras(ExtrasPreset { bones, flags, required_extras })
            }
        }
        PresetKind::Meta => {
            let set = template::from_props(&s.props);
            let wanted: Vec<(String, String)> = if sel.meta_fields.is_empty() { DEFAULT_META_FIELDS.iter().map(|(f, x)| (f.to_string(), x.to_string())).collect() } else { sel.meta_fields.clone() };
            let mut fields = vec![];
            let mut files: BTreeMap<String, MetaFile> = BTreeMap::new();
            for (file, field) in wanted {
                if !files.contains_key(&file) {
                    match MetaFile::open(&set, &file) {
                        Ok(m) => {
                            files.insert(file.clone(), m);
                        }
                        Err(e) if !sel.meta_fields.is_empty() => return Err(Error::Other(e)),
                        Err(_) => continue,
                    }
                }
                match files[&file].get(&field) {
                    Some(value) => fields.push(MetaField { file: file.clone(), field, value }),
                    None if !sel.meta_fields.is_empty() => return Err(Error::Other(format!("{file} has no field {field}"))),
                    None => {}
                }
            }
            if fields.is_empty() {
                return Err(Error::Other("meta preset: the project has no metadata yet (Meta tab)".into()));
            }
            PresetBody::Meta(MetaPreset { fields })
        }
    };
    let now = upfit_project::time::now_rfc3339();
    let name = if d.name.trim().is_empty() { format!("{} {}", project.scene().name, kind.label()) } else { d.name.trim().to_string() };
    let meta = PresetMeta {
        format: PRESET_FORMAT,
        id: PresetId(store::new_id(&name).0),
        kind,
        name,
        version: 1,
        content_hash: body_hash(&body),
        description: d.description.clone(),
        tags: crate::save::normalize_tags(&d.tags),
        credits: d.credits.clone(),
        source: if d.source.is_empty() { project.scene().name.clone() } else { d.source.clone() },
        created: now.clone(),
        modified: now,
    };
    write_preset(lib, Preset { meta, body }, d.replace.as_ref())
}

// ------------------------------------------------------------------ plan/apply --

/// Material import work (blobs are only written at apply time).
struct MaterialWork {
    frag: Scene,
    /// (frag material index, project material index) to replace; the rest are added.
    replace: Vec<(usize, usize)>,
}

pub(super) struct Plan {
    pub preview: ApplyPreview,
    ops: Vec<Op>,
    material: Option<MaterialWork>,
}

fn change(kind: &str, target: String, from: Option<String>, to: Option<String>) -> PresetChange {
    PresetChange { target_kind: kind.into(), target, from, to }
}

fn conflict(kind: &str, message: String, blocking: bool) -> PresetConflict {
    PresetConflict { kind: kind.into(), message, blocking }
}

fn short(s: &str) -> String {
    if s.chars().count() > 80 {
        format!("{}... ({} chars)", s.chars().take(77).collect::<String>(), s.chars().count())
    } else {
        s.to_string()
    }
}

fn mat_summary(m: &MaterialDoc) -> String {
    format!("shader {} | {} param(s) | {} texture(s){}", m.shader.as_deref().unwrap_or("-"), m.params.len() + m.shader_params.as_ref().map(|p| p.len()).unwrap_or(0), m.textures.len(), m.preset.as_ref().map(|p| format!(" | preset {p}")).unwrap_or_default())
}

fn prop_op(scene: &Scene, key: &str, to: Option<String>, label: &str, p: &mut Plan) {
    let from = scene.prop(key).map(str::to_string);
    if from == to {
        return;
    }
    p.preview.changes.push(change("scene_prop", format!("{label} ({key})"), from.as_deref().map(short), to.as_deref().map(short)));
    // whole-text op: undo restores the exact original text
    p.ops.push(Op::SetSceneProp { key: key.into(), from, to });
}

/// Rows that differ from a default row, counted to the last one (how many sirens the setting drives).
fn used_rows(s: &SirenSetting) -> usize {
    let d = SirenLight::default();
    s.sirens.iter().rposition(|r| *r != d).map(|i| i + 1).unwrap_or(0)
}

fn node_ops(project: &Project, bones: &[BoneProps], what: &str, p: &mut Plan) {
    let s = project.scene();
    for b in bones {
        let nodes = nodes_named(s, &b.bone);
        if nodes.is_empty() {
            p.preview.conflicts.push(conflict("missing_bone", format!("{what}: the project has no bone {}; skipped", b.bone), false));
            continue;
        }
        for (k, v) in &b.props {
            let target = nodes.iter().copied().find(|&i| node_prop(s, i, k).is_some()).unwrap_or(nodes[0]);
            let from = node_prop(s, target, k).map(str::to_string);
            if from.as_deref() == Some(v.as_str()) {
                continue;
            }
            let Some(id) = project.node_id(target) else { continue };
            p.preview.changes.push(change("node_prop", format!("node {} {k}", s.nodes[target].name), from.clone(), Some(v.clone())));
            p.ops.push(Op::SetNodeProp { node: id, key: k.clone(), from, to: Some(v.clone()) });
        }
    }
}

pub(super) fn plan(lib: Option<&Library>, project: &Project, preset: &Preset, opts: &ApplyOptions) -> Result<Plan> {
    let s = project.scene();
    // a one-off change of the command line (`detached_preset`) is no preset to the user
    let label = if preset.meta.id.0.is_empty() { preset.meta.name.clone() } else { format!("Apply preset {}", preset.meta.name) };
    let mut p = Plan { preview: ApplyPreview { label, ..Default::default() }, ops: vec![], material: None };
    if preset.meta.format > PRESET_FORMAT {
        p.preview.conflicts.push(conflict("bad_preset", format!("preset format {} is newer than this Upfit", preset.meta.format), true));
        return Ok(p);
    }
    match &preset.body {
        PresetBody::Material(mp) => match lib {
            Some(lib) => plan_material(lib, s, mp, opts, &mut p),
            None => p.preview.conflicts.push(conflict("bad_preset", "material presets need their library (textures live in <library>/presets/textures)".into(), true)),
        },
        PresetBody::Lighting(lp) => {
            let project = sirens::limit(s);
            let limit = project.rows() as usize;
            let (do_s, do_l) = match (opts.sirens_only, opts.lights_only) {
                (true, false) => (true, false),
                (false, true) => (false, true),
                _ => (true, true),
            };
            if let (true, Some(v)) = (do_s, &lp.sirens) {
                match serde_json::from_value::<SirenSetting>(v.clone()) {
                    Err(e) => p.preview.conflicts.push(conflict("bad_preset", format!("siren setting unreadable: {e}"), true)),
                    Ok(mut st) => {
                        let used = used_rows(&st);
                        if used > limit {
                            let msg = format!("the preset drives {used} sirens but the project's siren limit is {limit}{}", project.next().map(|n| format!(" (set it to {n} if your players have the limit adjuster, or apply anyway to drop the extra rows)")).unwrap_or_default());
                            if opts.allow_over_limit {
                                p.preview.conflicts.push(conflict("siren_limit", format!("{msg}; rows {}..{used} dropped", limit + 1), false));
                                st.sirens.truncate(limit);
                            } else {
                                p.preview.conflicts.push(conflict("siren_limit", msg, true));
                            }
                        }
                        if st.sirens.len() > limit {
                            st.sirens.truncate(limit);
                        }
                        // never renumber: the project's own id / name stay (0 = automatic package id)
                        let cur: Option<SirenSetting> = s.prop(sirens::PROP_SIRENS).and_then(|t| serde_json::from_str(t).ok());
                        st.id = cur.as_ref().map(|c| c.id).unwrap_or(0);
                        if let Some(c) = cur.as_ref().filter(|c| !c.name.trim().is_empty()) {
                            st.name = c.name.clone();
                        }
                        let to = serde_json::to_string(&st).map_err(other)?;
                        prop_op(s, sirens::PROP_SIRENS, Some(to), "siren setting", &mut p);
                    }
                }
            }
            if let (true, Some(v)) = (do_l, &lp.lights) {
                match serde_json::from_value::<LightSetting>(v.clone()) {
                    Err(e) => p.preview.conflicts.push(conflict("bad_preset", format!("light setting unreadable: {e}"), true)),
                    Ok(mut ls) => {
                        let cur: Option<LightSetting> = s.prop(PROP_LIGHTS).and_then(|t| serde_json::from_str(t).ok());
                        ls.id = cur.as_ref().map(|c| c.id).unwrap_or(0);
                        if let Some(c) = cur.as_ref().filter(|c| !c.name.trim().is_empty()) {
                            ls.name = c.name.clone();
                        }
                        let to = serde_json::to_string(&ls).map_err(other)?;
                        prop_op(s, PROP_LIGHTS, Some(to), "light setting", &mut p);
                    }
                }
            }
            if let (true, Some(g)) = (do_s, &lp.siren_grid_layout) {
                let over: Vec<u32> = g.split(|c: char| !c.is_ascii_digit()).filter_map(|t| t.parse().ok()).filter(|&n| n as usize > limit).collect();
                if !over.is_empty() {
                    p.preview.conflicts.push(conflict("siren_limit", format!("the siren grid layout names siren(s) {over:?} above the project's limit {limit}; they show as empty columns"), false));
                }
                prop_op(s, PROP_GRID, Some(g.clone()), "siren grid layout", &mut p);
            }
        }
        PresetBody::Rig(rp) => node_ops(project, &rp.bones, "rig preset", &mut p),
        PresetBody::Extras(ep) => {
            node_ops(project, &ep.bones, "extras preset", &mut p);
            if !ep.flags.is_empty() || !ep.required_extras.is_empty() {
                let set = template::from_props(&s.props);
                match MetaFile::open(&set, VEHICLES) {
                    Err(e) => p.preview.conflicts.push(conflict("missing_meta", format!("extras flags not applied: {e}"), false)),
                    Ok(mut m) => {
                        if let MetaFile::V(v, i) = &mut m {
                            let mut flags: Vec<String> = v.flags(*i).into_iter().filter(|f| !f.starts_with("FLAG_EXTRAS")).collect();
                            for f in &ep.flags {
                                if !flags.contains(f) {
                                    flags.push(f.clone());
                                }
                            }
                            v.set_flags(*i, &flags);
                            let req = ep.required_extras.join(" ");
                            if v.get(*i, "requiredExtras").unwrap_or_default() != req {
                                v.set(*i, "requiredExtras", &req);
                            }
                        }
                        let to = m.text();
                        let key = template::prop_key(VEHICLES).unwrap();
                        if s.prop(key) != Some(to.as_str()) {
                            p.preview.changes.push(change("meta_field", "vehicles.meta flags (FLAG_EXTRAS_*) + requiredExtras".into(), Some(extras_tokens(&set).0.join(" ") + " | " + &extras_tokens(&set).1.join(" ")), Some(ep.flags.join(" ") + " | " + &ep.required_extras.join(" "))));
                            p.ops.push(Op::SetSceneProp { key: key.into(), from: s.prop(key).map(str::to_string), to: Some(to) });
                        }
                    }
                }
            }
        }
        PresetBody::Meta(mp) => {
            let set = template::from_props(&s.props);
            let mut files: BTreeMap<String, Option<MetaFile>> = BTreeMap::new();
            for f in &mp.fields {
                let slot = files.entry(f.file.clone()).or_insert_with(|| match MetaFile::open(&set, &f.file) {
                    Ok(m) => Some(m),
                    Err(e) => {
                        p.preview.conflicts.push(conflict("missing_meta", format!("{}: {e}; its fields are skipped", f.file), false));
                        None
                    }
                });
                let Some(m) = slot else { continue };
                let cur = m.get(&f.field);
                if cur.as_deref() == Some(f.value.as_str()) {
                    continue;
                }
                if cur.is_none() {
                    p.preview.conflicts.push(conflict("missing_meta", format!("{} has no field {}; skipped", f.file, f.field), false));
                    continue;
                }
                if m.set(&f.field, &f.value) {
                    p.preview.changes.push(change("meta_field", format!("{} {}", f.file, f.field), cur, Some(f.value.clone())));
                } else {
                    p.preview.warnings.push(format!("{} {}: value {:?} not accepted", f.file, f.field, f.value));
                }
            }
            for (file, m) in files {
                let Some(m) = m else { continue };
                let key = template::prop_key(&file).unwrap();
                let to = m.text();
                if s.prop(key) != Some(to.as_str()) {
                    p.ops.push(Op::SetSceneProp { key: key.into(), from: s.prop(key).map(str::to_string), to: Some(to) });
                }
            }
        }
    }
    p.preview.warnings.extend(p.preview.conflicts.iter().filter(|c| !c.blocking).map(|c| c.message.clone()));
    Ok(p)
}

fn plan_material(lib: &Library, s: &Scene, mp: &MaterialPreset, opts: &ApplyOptions, p: &mut Plan) {
    // textures: load + dedupe against the project (same rule as the importer: DDS content hash)
    let have: HashMap<String, usize> = s.textures.iter().enumerate().filter_map(|(i, t)| t.dds.as_ref().map(|d| (BlobHash::of(d).hex(), i))).collect();
    let mut frag = Scene { name: "preset".into(), ..Default::default() };
    for t in &mp.textures {
        let dds = match &t.blob {
            Some(h) => match load_texture(lib, h) {
                Ok(b) => Some(b),
                Err(e) => {
                    p.preview.conflicts.push(conflict("bad_preset", format!("texture {}: {e}", t.name), true));
                    None
                }
            },
            None => None,
        };
        let reused = t.blob.as_ref().and_then(|h| have.get(h)).copied();
        match reused {
            Some(i) => p.preview.warnings.push(format!("texture {} already in the project as {} (reused)", t.name, s.textures[i].name)),
            None => p.preview.changes.push(change("texture", format!("texture {}", t.name), None, Some(format!("{}x{} {} ({} mips)", t.width, t.height, t.format, t.mip_levels)))),
        }
        frag.textures.push(upfit_scene::Texture { name: t.name.clone(), dds, width: t.width, height: t.height, mip_levels: t.mip_levels, format: t.format.clone(), dictionary: t.dictionary.clone(), source_id: None });
    }
    let mut work = MaterialWork { frag, replace: vec![] };
    let mut taken: BTreeSet<usize> = BTreeSet::new();
    for (fi, pm) in mp.materials.iter().enumerate() {
        let mut v = pm.material.clone();
        let refs: Vec<serde_json::Value> = pm.textures.iter().map(|r| serde_json::json!({"slot": r.slot, "texture": r.texture, "name": r.name})).collect();
        if let Some(o) = v.as_object_mut() {
            o.insert("textures".into(), serde_json::Value::Array(refs));
        }
        let doc: MaterialDoc = match serde_json::from_value(v) {
            Ok(d) => d,
            Err(e) => {
                p.preview.conflicts.push(conflict("bad_preset", format!("material {fi}: {e}"), true));
                continue;
            }
        };
        if doc.textures.iter().any(|t| t.texture.is_some_and(|i| i >= mp.textures.len())) {
            p.preview.conflicts.push(conflict("bad_preset", format!("material {}: texture index out of range", doc.name), true));
            continue;
        }
        let explicit = opts.material_targets.iter().find(|(n, _)| n.eq_ignore_ascii_case(&doc.name)).map(|x| x.1);
        let target = match explicit {
            Some(t) if t >= s.materials.len() => {
                p.preview.conflicts.push(conflict("missing_material", format!("target material #{t} for {} does not exist; added instead", doc.name), false));
                None
            }
            Some(t) => Some(t),
            None if opts.material_mode == MaterialMode::ReplaceByName => s.materials.iter().position(|m| m.name.eq_ignore_ascii_case(&doc.name)),
            None => None,
        };
        let target = target.filter(|t| taken.insert(*t));
        match target {
            Some(t) => {
                let cur = MaterialDoc::from_material(&s.materials[t]);
                p.preview.changes.push(change("material", format!("material {} (#{t})", s.materials[t].name), Some(mat_summary(&cur)), Some(mat_summary(&doc))));
                work.replace.push((fi, t));
            }
            None => p.preview.changes.push(change("material", format!("material {} (new)", doc.name), None, Some(mat_summary(&doc)))),
        }
        work.frag.materials.push(doc.to_material());
    }
    p.material = Some(work);
}

pub(super) fn apply(lib: Option<&Library>, project: &mut Project, preset: &Preset, opts: &ApplyOptions) -> Result<ApplyResult> {
    let plan = plan(lib, project, preset, opts)?;
    if plan.preview.is_blocked() {
        let msgs: Vec<String> = plan.preview.conflicts.iter().filter(|c| c.blocking).map(|c| c.message.clone()).collect();
        return Err(Error::Refused(msgs.join("; ")));
    }
    let before = project.undo_depth();
    let mut ops: Vec<Op> = vec![];
    if let Some(w) = plan.material {
        if !w.frag.textures.is_empty() || !w.frag.materials.is_empty() {
            let (op, _rep) = project.prepare_import(&w.frag, None, ImportOptions { dedupe_materials: false, ..Default::default() })?;
            let Op::Import { mut fragment } = op else { return Err(Error::Other("import did not produce an import op".into())) };
            let scene = project.scene();
            let mut sets = vec![];
            for &(fi, t) in &w.replace {
                let mut to = fragment.materials[fi].clone();
                to.name = scene.materials[t].name.clone();
                let from = MaterialDoc::from_material(&scene.materials[t]);
                if from != to {
                    sets.push(Op::SetMaterial { material: t, from: Box::new(from), to: Box::new(to) });
                }
            }
            let mut drop: Vec<usize> = w.replace.iter().map(|x| x.0).collect();
            drop.sort_unstable();
            for fi in drop.into_iter().rev() {
                fragment.materials.remove(fi);
            }
            if !fragment.textures.is_empty() || !fragment.materials.is_empty() {
                ops.push(Op::Import { fragment });
            }
            ops.extend(sets);
        }
    }
    ops.extend(plan.ops);
    let label = plan.preview.label.clone();
    if !ops.is_empty() {
        project.execute(Op::Batch { label: label.clone(), ops })?;
    }
    let after = project.undo_depth();
    Ok(ApplyResult { label: if after > before { label } else { String::new() }, preview: plan.preview, undo_depth_before: before, undo_depth_after: after })
}

// ------------------------------------------------------------------------ zip --

pub(super) fn export_zip(lib: &Library, id: &PresetId, zip_path: &Path) -> Result<PathBuf> {
    let e = get(lib, id)?;
    let mut files: Vec<(String, Vec<u8>)> = vec![(format!("{}/{PRESET_FILE}", id.0), fs::read(e.dir.join(PRESET_FILE)).map_err(|x| Error::io(&e.dir, x))?)];
    if let PresetBody::Material(mp) = &e.preset.body {
        let mut seen = BTreeSet::new();
        for t in &mp.textures {
            if let Some(h) = &t.blob {
                if seen.insert(h.clone()) {
                    files.push((format!("{}/{PRESET_TEXTURES_DIR}/{h}.dds", id.0), load_texture(lib, h)?));
                }
            }
        }
    }
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        for (n, b) in &files {
            let o = zip::write::SimpleFileOptions::default()
                .compression_method(if n.ends_with(".dds") { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated })
                .last_modified_time(zip::DateTime::default())
                .unix_permissions(0o644);
            zw.start_file(n.as_str(), o).map_err(other)?;
            zw.write_all(b).map_err(|x| Error::io(zip_path, x))?;
        }
        zw.finish().map_err(other)?;
    }
    if let Some(d) = zip_path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(d).map_err(|x| Error::io(d, x))?;
    }
    store::write_bytes_atomic(zip_path, &buf.into_inner())?;
    Ok(zip_path.to_path_buf())
}

pub(super) fn import_zip(lib: &Library, zip_path: &Path, replace: bool) -> Result<PresetMeta> {
    let bad = |msg: String| Error::Format { path: zip_path.into(), msg };
    let mut za = zipio::open(zip_path)?;
    let mut preset: Option<Preset> = None;
    let mut textures: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut total = 0u64;
    for i in 0..za.len() {
        let mut z = za.by_index(i).map_err(|e| bad(e.to_string()))?;
        if z.is_dir() {
            continue;
        }
        let rel = zipio::entry_name(&z).map_err(bad)?;
        // real bytes are counted; other files are not even unpacked
        if rel.ends_with(&format!("/{PRESET_FILE}")) || rel == PRESET_FILE {
            let b = zipio::read_limited(&mut z, &rel, MAX_PRESET).map_err(bad)?;
            preset = Some(serde_json::from_slice(&b).map_err(|e| bad(format!("{PRESET_FILE}: {e}")))?);
        } else if let Some(h) = rel.rsplit('/').next().and_then(|n| n.strip_suffix(".dds")) {
            let b = zipio::read_limited(&mut z, &rel, zipio::MAX_BLOB.min(MAX_PRESET_TEXTURES - total)).map_err(bad)?;
            total += b.len() as u64;
            if BlobHash::of(&b).hex() != h {
                return Err(bad(format!("texture {h}.dds does not match its hash")));
            }
            textures.insert(h.to_string(), b);
        }
    }
    let mut p = preset.ok_or_else(|| Error::Format { path: zip_path.into(), msg: format!("no {PRESET_FILE} in the zip") })?;
    if p.meta.format > PRESET_FORMAT {
        return Err(Error::Format { path: zip_path.into(), msg: format!("preset format {} is newer than this Upfit", p.meta.format) });
    }
    if body_hash(&p.body) != p.meta.content_hash {
        return Err(Error::Format { path: zip_path.into(), msg: "preset content hash mismatch".into() });
    }
    if let PresetBody::Material(mp) = &p.body {
        for t in &mp.textures {
            if let Some(h) = &t.blob {
                if !store::is_blob_name(h) {
                    return Err(bad(format!("texture {}: `{}` is not a content hash", t.name.escape_debug(), h.escape_debug())));
                }
                let have = tex_dir(lib).join(format!("{h}.dds")).is_file();
                match textures.get(h) {
                    Some(b) => {
                        store_texture(lib, b)?;
                    }
                    None if have => {}
                    None => return Err(Error::Format { path: zip_path.into(), msg: format!("texture {} ({h}) missing from the zip", t.name) }),
                }
            }
        }
    }
    if !valid_id(&p.meta.id.0) {
        p.meta.id = PresetId(store::new_id(&p.meta.name).0);
    }
    let mut repl = None;
    if let Ok(ex) = get(lib, &p.meta.id) {
        if ex.preset.meta.content_hash == p.meta.content_hash {
            return Ok(ex.preset.meta);
        }
        if replace && ex.preset.meta.kind == p.meta.kind {
            repl = Some(ex.preset.meta.id.clone());
        } else {
            p.meta.id = PresetId(store::new_id(&p.meta.name).0);
        }
    }
    write_preset(lib, p, repl.as_ref())
}

/// Current value of a metadata field of the project's model (None = file or field missing).
pub(super) fn meta_get(s: &Scene, file: &str, field: &str) -> std::result::Result<Option<String>, String> {
    let set = template::from_props(&s.props);
    Ok(MetaFile::open(&set, file)?.get(field))
}
