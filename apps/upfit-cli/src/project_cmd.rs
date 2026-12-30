//! `upfit-cli preset | meta | lighting | project`: presets in the Asset Library,
//! metadata fields, carcols import/export, project info / history / undo-to. Every edit goes
//! through the journaled project ops as one undo step and the project is saved afterwards.
//!
//!   upfit-cli preset --lib L list [--kind material] [--search paint]
//!   upfit-cli preset --lib L save my.upfit --kind lighting --name "Slicktop 24" --author A --credit "by A"
//!   upfit-cli preset --lib L preview other.upfit "Slicktop 24" [--allow-over-limit]
//!   upfit-cli preset --lib L apply other.upfit "Slicktop 24"
//!   upfit-cli meta get my.upfit handling.meta fMass ; upfit-cli meta set my.upfit handling.meta fMass 2100.0
//!   upfit-cli lighting export-carcols my.upfit --out carcols.meta ; lighting import-carcols my.upfit x.meta --siren-id 13
//!   upfit-cli project info|history my.upfit ; upfit-cli project undo-to my.upfit 3

use crate::library_cmd::CreditArgs;
use crate::out;
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::json;
use std::path::{Path, PathBuf};
use upfit_library::presets::*;
use upfit_library::Library;
use upfit_project::Project;

fn open_project(p: &Path) -> Result<Project> {
    Project::open(p).with_context(|| format!("opening project {}", p.display()))
}

fn open_lib(lib: &Option<PathBuf>) -> Result<Library> {
    let dir = lib.clone().unwrap_or_else(|| upfit_export::game::load_library_settings().library_dir);
    Library::open(&dir).with_context(|| format!("no library at {} (run `upfit-cli library init <dir>` or pass --lib)", dir.display()))
}

fn kind(s: &str) -> Result<PresetKind> {
    PresetKind::parse(s).with_context(|| format!("unknown preset kind {s:?} (material, lighting, extras, rig, meta)"))
}

fn list(s: &str) -> Vec<String> {
    s.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
}

// ------------------------------------------------------------------------ preset --

#[derive(Args)]
pub struct PresetArgs {
    /// library folder (default: the one in library_settings.json)
    #[arg(long, global = true)]
    pub lib: Option<PathBuf>,
    #[command(subcommand)]
    pub cmd: PresetCmd,
}

#[derive(Args, Clone, Default)]
pub struct ApplyArgs {
    /// material presets: always add as new materials (default: replace same-named materials)
    #[arg(long)]
    pub add_new: bool,
    /// material presets: explicit target, `presetmaterial=projectindex` (repeatable)
    #[arg(long)]
    pub target: Vec<String>,
    /// lighting presets: apply even above the project's siren limit (extra rows dropped)
    #[arg(long)]
    pub allow_over_limit: bool,
    /// lighting presets: only the siren setting (+ grid layout)
    #[arg(long)]
    pub sirens_only: bool,
    /// lighting presets: only the light setting
    #[arg(long)]
    pub lights_only: bool,
}

impl ApplyArgs {
    pub fn options(&self) -> Result<ApplyOptions> {
        let mut t = vec![];
        for x in &self.target {
            let (n, i) = x.split_once('=').with_context(|| format!("--target {x:?}: want name=index"))?;
            t.push((n.trim().to_string(), i.trim().parse::<usize>().with_context(|| format!("--target {x:?}: index"))?));
        }
        Ok(ApplyOptions { material_mode: if self.add_new { MaterialMode::AddNew } else { MaterialMode::ReplaceByName }, material_targets: t, allow_over_limit: self.allow_over_limit, sirens_only: self.sirens_only, lights_only: self.lights_only })
    }
}

#[derive(Subcommand)]
pub enum PresetCmd {
    /// List presets (by kind / search words)
    List {
        #[arg(long)]
        kind: Option<String>,
        #[arg(long, default_value = "")]
        search: String,
        /// comma list, all must match
        #[arg(long, default_value = "")]
        tags: String,
    },
    /// Print a preset's preset.json
    Show { preset: String },
    /// Save a preset from a project
    Save {
        project: PathBuf,
        /// material | lighting | extras | rig | meta
        #[arg(long)]
        kind: String,
        #[arg(long, default_value = "")]
        name: String,
        #[arg(long, default_value = "")]
        description: String,
        #[arg(long, default_value = "")]
        tags: String,
        /// material: material indices, comma list (default all)
        #[arg(long, default_value = "")]
        materials: String,
        /// rig / extras: bone names, comma list (default all that carry the properties)
        #[arg(long, default_value = "")]
        bones: String,
        /// meta: file:field comma list, e.g. handling.meta:fMass,vehicles.meta:lodDistances
        #[arg(long, default_value = "")]
        fields: String,
        /// lighting: leave out the siren setting / light setting / grid layout
        #[arg(long)]
        no_sirens: bool,
        #[arg(long)]
        no_lights: bool,
        #[arg(long)]
        no_grid: bool,
        /// re-save over this preset id (version + 1)
        #[arg(long)]
        replace: Option<String>,
        #[command(flatten)]
        credits: CreditArgs,
    },
    /// Dry run: what applying the preset to the project would change (writes nothing)
    Preview {
        project: PathBuf,
        preset: String,
        #[command(flatten)]
        apply: ApplyArgs,
    },
    /// Apply a preset to a project (ONE undo step) and save the project
    Apply {
        project: PathBuf,
        preset: String,
        #[command(flatten)]
        apply: ApplyArgs,
    },
    /// Export one preset (+ its textures) as a .zip
    ExportZip { preset: String, out: PathBuf },
    /// Import a preset .zip
    ImportZip {
        zip: PathBuf,
        #[arg(long)]
        replace: bool,
    },
    /// Remove a preset: it moves to presets/parked, nothing is deleted
    Park { preset: String },
}

fn preview_json(p: &ApplyPreview) -> serde_json::Value {
    serde_json::to_value(p).unwrap_or_default()
}

fn print_preview(p: &ApplyPreview) {
    say!("{}: {} change(s), {} conflict(s)", p.label, p.changes.len(), p.conflicts.len());
    for c in &p.changes {
        say!("  {} {}: {} -> {}", c.target_kind, c.target, c.from.as_deref().unwrap_or("(none)"), c.to.as_deref().unwrap_or("(removed)"));
    }
    for c in &p.conflicts {
        say!("  {} {}: {}", if c.blocking { "BLOCKED" } else { "skipped" }, c.kind, c.message);
    }
}

fn meta_line(m: &PresetMeta) -> String {
    format!("{:<36} {:<9} v{:<3} {:<28} by {} tags=[{}]", m.id.0, m.kind.dir_name(), m.version, m.name, if m.credits.author.is_empty() { "?" } else { &m.credits.author }, m.tags.join(","))
}

pub fn preset(a: PresetArgs) -> Result<i32> {
    let lib = open_lib(&a.lib)?;
    match a.cmd {
        PresetCmd::List { kind: k, search, tags } => {
            let q = PresetQuery { kind: k.as_deref().map(kind).transpose()?, text: search, tags: list(&tags) };
            let hits = lib.search_presets(&q);
            out::json(&json!(hits.iter().map(|e| &e.preset.meta).collect::<Vec<_>>()));
            for e in &hits {
                say!("{}", meta_line(&e.preset.meta));
            }
            say!("{} preset(s)", hits.len());
        }
        PresetCmd::Show { preset } => {
            let e = lib.find_preset(&preset)?;
            out::json(&serde_json::to_value(&e.preset)?);
            if !out::get().json {
                println!("{}", std::fs::read_to_string(e.dir.join(PRESET_FILE))?);
            }
        }
        PresetCmd::Save { project, kind: k, name, description, tags, materials, bones, fields, no_sirens, no_lights, no_grid, replace, credits } => {
            let p = open_project(&project)?;
            let k = kind(&k)?;
            let mut sel = PresetSelection { sirens: !no_sirens, lights: !no_lights, grid_layout: !no_grid, bones: list(&bones), ..Default::default() };
            for m in list(&materials) {
                sel.materials.push(m.parse().with_context(|| format!("--materials: {m:?} is not an index"))?);
            }
            for f in list(&fields) {
                let (file, field) = f.split_once(':').with_context(|| format!("--fields {f:?}: want file:field"))?;
                sel.meta_fields.push((file.trim().to_string(), field.trim().to_string()));
            }
            let draft = PresetDraft { name, description, tags: list(&tags), credits: credits.credits()?, source: String::new(), replace: replace.map(PresetId) };
            let m = lib.save_preset_from_project(&p, k, &sel, draft)?;
            out::json(&serde_json::to_value(&m)?);
            say!("{}", meta_line(&m));
            if m.credits.credit_missing() {
                eprintln!("warning: no author / credit line recorded (--author, --credit)");
            }
        }
        PresetCmd::Preview { project, preset, apply } => {
            let p = open_project(&project)?;
            let pr = lib.find_preset(&preset)?.preset;
            let v = lib.preview_apply(&p, &pr, &apply.options()?)?;
            out::json(&preview_json(&v));
            print_preview(&v);
            if v.is_blocked() {
                // a dry run that would be refused is a finding, with or without --strict
                return Ok(out::EXIT_FINDINGS);
            }
            return Ok(out::findings_code(v.conflicts.len()));
        }
        PresetCmd::Apply { project, preset, apply } => {
            let mut p = open_project(&project)?;
            let pr = lib.find_preset(&preset)?.preset;
            let r = lib.apply_preset(&mut p, &pr, &apply.options()?)?;
            p.save()?;
            out::json(&json!({"preview": preview_json(&r.preview), "label": r.label, "undo_depth_before": r.undo_depth_before, "undo_depth_after": r.undo_depth_after}));
            print_preview(&r.preview);
            say!("applied as one undo step {:?} (depth {} -> {}); saved {}", r.label, r.undo_depth_before, r.undo_depth_after, project.display());
            return Ok(out::findings_code(r.preview.conflicts.len()));
        }
        PresetCmd::ExportZip { preset, out: o } => {
            let e = lib.find_preset(&preset)?;
            let z = lib.export_preset_zip(&e.preset.meta.id, &o)?;
            let n = std::fs::metadata(&z)?.len();
            out::json(&json!({"zip": z, "bytes": n, "id": e.preset.meta.id}));
            say!("{} ({n} bytes)", z.display());
        }
        PresetCmd::ImportZip { zip, replace } => {
            let m = lib.import_preset_zip(&zip, replace)?;
            out::json(&serde_json::to_value(&m)?);
            say!("{}", meta_line(&m));
        }
        PresetCmd::Park { preset } => {
            let e = lib.find_preset(&preset)?;
            let d = lib.park_preset(&e.preset.meta.id)?;
            out::json(&json!({"parked": d}));
            say!("removed. It is now in {}", d.display());
        }
    }
    Ok(0)
}

// -------------------------------------------------------------------------- meta --

#[derive(Subcommand)]
pub enum MetaCmd {
    /// Print the project's metadata files (or one of them)
    Show {
        project: PathBuf,
        /// vehicles.meta | handling.meta | carvariations.meta | carcols.meta
        #[arg(long)]
        file: Option<String>,
    },
    /// Print one field of the project's model
    Get {
        project: PathBuf,
        /// vehicles.meta | handling.meta | carvariations.meta
        file: String,
        /// field name as in the file, e.g. fMass
        field: String,
    },
    /// Set one field of the project's model (one undo step) and save
    Set {
        project: PathBuf,
        /// vehicles.meta | handling.meta | carvariations.meta
        file: String,
        /// field name as in the file, e.g. fMass
        field: String,
        value: String,
    },
    /// Create the missing metadata files from the vanilla police template (one undo step)
    Init {
        project: PathBuf,
        #[arg(long)]
        name: String,
        #[arg(long, default_value_t = upfit_meta::template::DEFAULT_SIREN_ID)]
        siren_id: u32,
    },
    /// Show or set the names the game shows: car and make (one undo step). The FiveM package
    /// registers them; without options the current ones are printed
    Names {
        project: PathBuf,
        /// the car, e.g. "Cruiser Utility" ("" = not set)
        #[arg(long)]
        display: Option<String>,
        /// the make, e.g. "Vapid" ("" = not set)
        #[arg(long)]
        make: Option<String>,
    },
}

/// `handling` and `Handling.meta` mean handling.meta. Errors name the way on.
fn meta_file(p: &Project, project: &Path, file: &str) -> Result<String> {
    use upfit_meta::template::{CARCOLS, PROP_FILES};
    let f = file.to_ascii_lowercase();
    let f = if f.ends_with(".meta") { f } else { format!("{f}.meta") };
    if f == CARCOLS {
        bail!("carcols.meta has no single fields here: use `upfit-cli lighting show | export-carcols | import-carcols`");
    }
    if !PROP_FILES.iter().any(|(n, _)| *n == f) {
        bail!("{file:?} is not one of vehicles.meta, handling.meta, carvariations.meta");
    }
    if !p.metadata().contains_key(&f) {
        bail!("the project has no {f} yet: run `upfit-cli meta init {} --name mycar` first", project.display());
    }
    Ok(f)
}

pub fn meta(cmd: MetaCmd) -> Result<i32> {
    match cmd {
        MetaCmd::Names { project, display, make } => {
            use upfit_meta::template::{PROP_DISPLAY_NAME, PROP_MAKE_NAME};
            let mut p = open_project(&project)?;
            let mut edits = vec![];
            for (key, v) in [(PROP_DISPLAY_NAME, display), (PROP_MAKE_NAME, make)] {
                let Some(v) = v else { continue };
                let from = p.scene().prop(key).map(str::to_string);
                let to = Some(v.trim().to_string()).filter(|t| !t.is_empty());
                if from != to {
                    edits.push(upfit_scene::edit::SceneEdit::SetSceneProp { key: key.into(), from, to });
                }
            }
            if !edits.is_empty() {
                p.execute_scene_edit(&upfit_scene::edit::SceneEdit::Batch { label: "Set display names".into(), edits })?;
                p.save()?;
            }
            let get = |k: &str| p.scene().prop(k).unwrap_or("").to_string();
            let (display, make) = (get(PROP_DISPLAY_NAME), get(PROP_MAKE_NAME));
            let id = upfit_addons::context::identity(p.scene());
            out::json(&json!({"display": display, "make": make, "game_name": id.game_name, "make_key": id.make_name, "undo_depth_after": p.undo_depth()}));
            let shown = |t: &str| if t.is_empty() { "(not set)".to_string() } else { t.to_string() };
            say!("car: {} (gameName {})", shown(&display), id.game_name);
            say!("make: {} (vehicleMakeName {})", shown(&make), shown(&id.make_name));
        }
        MetaCmd::Show { project, file } => {
            let p = open_project(&project)?;
            let set = upfit_project::meta::metadata(p.scene());
            let set: std::collections::BTreeMap<String, String> = set.into_iter().filter(|(f, _)| file.as_ref().is_none_or(|x| x == f)).collect();
            out::json(&json!(set));
            if !out::get().json {
                for (f, t) in &set {
                    println!("==== {f}\n{t}");
                }
                if set.is_empty() {
                    eprintln!("no metadata (run `upfit-cli meta init <project> --name <model>`)");
                }
            }
        }
        MetaCmd::Get { project, file, field } => {
            let p = open_project(&project)?;
            let file = meta_file(&p, &project, &file)?;
            let v = meta_field(p.scene(), &file, &field).map_err(anyhow::Error::msg)?;
            out::json(&json!({"file": file, "field": field, "value": v}));
            match v {
                Some(v) => say!("{v}"),
                None => bail!("{file} has no field {field}"),
            }
        }
        MetaCmd::Set { project, file, field, value } => {
            let mut p = open_project(&project)?;
            let file = meta_file(&p, &project, &file)?;
            let pr = detached_preset(&format!("Set {file} {field}"), PresetBody::Meta(MetaPreset { fields: vec![MetaField { file: file.clone(), field: field.clone(), value }] }));
            let r = apply_detached(&mut p, &pr, &ApplyOptions::default())?;
            if let Some(c) = r.preview.conflicts.first() {
                bail!("{}", c.message);
            }
            p.save()?;
            out::json(&json!({"changes": r.preview.changes, "label": r.label, "undo_depth_after": r.undo_depth_after}));
            print_preview(&r.preview);
        }
        MetaCmd::Init { project, name, siren_id } => {
            let mut p = open_project(&project)?;
            let created = p.ensure_metadata(&name, siren_id)?;
            p.save()?;
            out::json(&json!({"created": created, "model": name}));
            say!("{}", if created { format!("metadata created for {name}") } else { "metadata already present".into() });
        }
    }
    Ok(0)
}

// ---------------------------------------------------------------------- lighting --

#[derive(Subcommand)]
pub enum LightingCmd {
    /// Siren limit, siren / light setting summary, grid layout
    Show { project: PathBuf },
    /// Write the carcols.meta the package would ship (lighting editor data, else the template)
    ExportCarcols {
        project: PathBuf,
        /// output file (default: stdout)
        #[arg(long)]
        out: Option<PathBuf>,
        /// model name (default: the project's vehicles.meta model)
        #[arg(long)]
        name: Option<String>,
    },
    /// Take a siren / light setting from a carcols.meta into the project (one undo step, project ids kept)
    ImportCarcols {
        project: PathBuf,
        carcols: PathBuf,
        /// siren setting id in the file (default: the first one)
        #[arg(long)]
        siren_id: Option<u32>,
        /// light setting id in the file (default: the first one; none = keep the project's)
        #[arg(long)]
        light_id: Option<u32>,
        #[arg(long)]
        allow_over_limit: bool,
    },
    /// Apply a lighting preset from the library (same as `preset apply`)
    ApplyPreset {
        project: PathBuf,
        preset: String,
        #[arg(long)]
        lib: Option<PathBuf>,
        #[command(flatten)]
        apply: ApplyArgs,
    },
}

pub fn lighting(cmd: LightingCmd) -> Result<i32> {
    use upfit_meta::carcols::{CarcolsFile, LightSetting, SirenSetting};
    match cmd {
        LightingCmd::Show { project } => {
            let p = open_project(&project)?;
            let s = p.scene();
            let sir: Option<SirenSetting> = s.prop("upfit.carcols.sirens").and_then(|t| serde_json::from_str(t).ok());
            let li: Option<LightSetting> = s.prop("upfit.carcols.lights").and_then(|t| serde_json::from_str(t).ok());
            let limit = upfit_library::sirens::siren_limit(s);
            let bones = upfit_library::sirens::used_sirens(s);
            let v = json!({
                "siren_limit": limit,
                "siren_bones": bones,
                "siren_setting": sir.as_ref().map(|x| json!({"id": x.id, "name": x.name, "bpm": x.sequencer_bpm, "rows": x.sirens.len()})),
                "light_setting": li.as_ref().map(|x| json!({"id": x.id, "name": x.name})),
                "grid_layout": s.prop("upfit.siren_grid.layout"),
            });
            out::json(&v);
            say!("siren limit {limit} | siren bones {:?}", bones);
            if let Some(n) = upfit_library::sirens::limit_note(s) {
                say!("note: {n}");
            }
            say!("siren setting: {}", sir.as_ref().map(|x| format!("id {} {:?}, {} BPM, {} rows", x.id, x.name, x.sequencer_bpm, x.sirens.len())).unwrap_or_else(|| "none (package uses the vanilla copy)".into()));
            say!("light setting: {}", li.as_ref().map(|x| format!("id {} {:?}", x.id, x.name)).unwrap_or_else(|| "none".into()));
            say!("grid layout: {}", s.prop("upfit.siren_grid.layout").unwrap_or("(automatic)"));
        }
        LightingCmd::ExportCarcols { project, out: o, name } => {
            let p = open_project(&project)?;
            let props = p.scene().props.clone();
            let name = name.or_else(|| upfit_meta::template::model_name(&upfit_meta::template::from_props(&props))).with_context(|| format!("the car has no name yet: add --name mycar, or run `upfit-cli meta init {} --name mycar` once", project.display()))?;
            let mut opts = upfit_export::package::PackageOptions::new(".", &name);
            let notes = opts.apply_scene_props(&props);
            let text = upfit_export::package::data_texts(&opts).into_iter().find(|t| t.0 == upfit_meta::template::CARCOLS).map(|t| t.1).unwrap_or_default();
            match &o {
                Some(f) => {
                    std::fs::write(f, &text)?;
                    say!("{} ({} bytes)", f.display(), text.len());
                }
                None if !out::get().json => print!("{text}"),
                None => {}
            }
            out::json(&json!({"file": o, "notes": notes, "carcols": if o.is_none() { Some(&text) } else { None }}));
        }
        LightingCmd::ImportCarcols { project, carcols, siren_id, light_id, allow_over_limit } => {
            let text = std::fs::read_to_string(&carcols).with_context(|| format!("reading {}", carcols.display()))?;
            let f = CarcolsFile::parse(&text).map_err(|e| anyhow::anyhow!("{}: {e}", carcols.display()))?;
            let sirens = f.sirens().map_err(|e| anyhow::anyhow!("{e}"))?;
            for n in f.siren_notes() {
                eprintln!("warning: {}: {n}", carcols.display());
            }
            let lights = f.lights().map_err(|e| anyhow::anyhow!("{e}"))?;
            let s = match siren_id {
                Some(id) => Some(sirens.iter().find(|x| x.id == id).cloned().with_context(|| format!("no siren setting {id} in {}", carcols.display()))?),
                None => sirens.first().cloned(),
            };
            let l = match light_id {
                Some(id) => Some(lights.iter().find(|x| x.id == id).cloned().with_context(|| format!("no light setting {id} in {}", carcols.display()))?),
                None => lights.first().cloned(),
            };
            if s.is_none() && l.is_none() {
                bail!("{} has no siren or light setting", carcols.display());
            }
            let body = LightingPreset { sirens: s.map(|x| serde_json::to_value(x)).transpose()?, lights: l.map(|x| serde_json::to_value(x)).transpose()?, siren_grid_layout: None, siren_limit: None };
            let mut p = open_project(&project)?;
            let pr = detached_preset(&format!("Import {}", carcols.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()), PresetBody::Lighting(body));
            let r = apply_detached(&mut p, &pr, &ApplyOptions { allow_over_limit, ..Default::default() })?;
            p.save()?;
            out::json(&json!({"preview": preview_json(&r.preview), "label": r.label}));
            print_preview(&r.preview);
            return Ok(out::findings_code(r.preview.conflicts.len()));
        }
        LightingCmd::ApplyPreset { project, preset, lib, apply } => {
            let l = open_lib(&lib)?;
            let pr = l.find_preset(&preset)?.preset;
            if pr.meta.kind != PresetKind::Lighting {
                bail!("{} is a {} preset, not lighting", pr.meta.name, pr.meta.kind.label());
            }
            let mut p = open_project(&project)?;
            let r = l.apply_preset(&mut p, &pr, &apply.options()?)?;
            p.save()?;
            out::json(&json!({"preview": preview_json(&r.preview), "label": r.label}));
            print_preview(&r.preview);
            return Ok(out::findings_code(r.preview.conflicts.len()));
        }
    }
    Ok(0)
}

// ----------------------------------------------------------------------- project --

#[derive(Subcommand)]
pub enum ProjectCmd {
    /// Name, counts, metadata model, siren limit, library provenance, undo / redo depth
    Info { project: PathBuf },
    /// Undo / redo stack labels
    History { project: PathBuf },
    /// Undo (or redo) until the undo depth is DEPTH, then save
    UndoTo { project: PathBuf, depth: usize },
    /// Print the project's notes, to-do list and last session; add or tick items. Close the
    /// project in Upfit first: the app writes its own notes when it saves
    Notes {
        project: PathBuf,
        /// add an item to the to-do list (repeatable)
        #[arg(long)]
        add: Vec<String>,
        /// tick item N of the list, counted from 1 (repeatable)
        #[arg(long)]
        done: Vec<usize>,
    },
}

pub fn project(cmd: ProjectCmd) -> Result<i32> {
    match cmd {
        ProjectCmd::Info { project } => {
            let p = open_project(&project)?;
            let s = p.scene();
            let st = s.stats();
            let model = upfit_meta::template::model_name(&upfit_meta::template::from_props(&s.props));
            let c = upfit_library::credits_for(&p);
            let v = json!({
                "root": p.root(),
                "name": s.name,
                "nodes": st.nodes, "meshes": st.meshes, "triangles": st.triangles, "vertices": st.vertices,
                "materials": st.materials, "textures": st.textures,
                "model": model,
                "siren_limit": upfit_library::sirens::siren_limit(s),
                "sirens": upfit_library::sirens::used_sirens(s),
                "props": s.props.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
                "library_base": c.base.as_ref().map(|b| b.name.clone()),
                "library_parts": c.parts.iter().map(|x| x.name.clone()).collect::<Vec<_>>(),
                "undo_depth": p.undo_depth(), "redo_depth": p.redo_depth(),
            });
            out::json(&v);
            say!("{} ({}): {} nodes, {} meshes, {} tris, {} materials, {} textures", s.name, p.root().display(), st.nodes, st.meshes, st.triangles, st.materials, st.textures);
            say!("model {} | siren limit {} | sirens {:?}", model.as_deref().unwrap_or("(no metadata)"), upfit_library::sirens::siren_limit(s), upfit_library::sirens::used_sirens(s));
            if let Some(n) = upfit_library::sirens::limit_note(s) {
                say!("note: {n}");
            }
            say!("library base {} | {} part(s) | undo {} / redo {}", c.base.as_ref().map(|b| b.name.as_str()).unwrap_or("-"), c.parts.len(), p.undo_depth(), p.redo_depth());
        }
        ProjectCmd::History { project } => {
            let p = open_project(&project)?;
            let (undo, redo) = p.history();
            out::json(&json!({"undo": undo, "redo": redo, "undo_depth": undo.len()}));
            for (i, l) in undo.iter().enumerate() {
                say!("{:>4}  {l}", i + 1);
            }
            say!("---- current depth {} ----", undo.len());
            for (i, l) in redo.iter().enumerate() {
                say!("{:>4}  (redo) {l}", undo.len() + i + 1);
            }
        }
        ProjectCmd::UndoTo { project, depth } => {
            let mut p = open_project(&project)?;
            let before = p.undo_depth();
            let n = p.undo_to(depth)?;
            p.save()?;
            out::json(&json!({"from": before, "to": p.undo_depth(), "steps": n}));
            say!("undo depth {before} -> {} ({n:+} step(s)); saved", p.undo_depth());
            if p.undo_depth() != depth {
                bail!("depth {depth} is out of range (reached {})", p.undo_depth());
            }
        }
        ProjectCmd::Notes { project, add, done } => {
            use upfit_project::notes::{self, Item, Link};
            if !project.join("project.json").is_file() {
                bail!("{} is not an Upfit project (no project.json)", project.display());
            }
            let mut n = notes::load(&project).map_err(anyhow::Error::msg)?;
            if let Some(bad) = add.iter().find(|t| t.trim().is_empty()) {
                bail!("--add {bad:?}: the item has no text");
            }
            n.items.extend(add.iter().map(|t| Item { text: t.trim().into(), ..Default::default() }));
            for &k in &done {
                let len = n.items.len();
                let it = k.checked_sub(1).and_then(|k| n.items.get_mut(k)).with_context(|| format!("--done {k}: the list has {len} item(s)"))?;
                it.done = true;
            }
            if !add.is_empty() || !done.is_empty() {
                notes::save(&project, &n).map_err(anyhow::Error::msg)?;
            }
            let changes = n.session.as_ref().map(|s| notes::summarise(&s.changes)).unwrap_or_default();
            let link = |l: &Link| match l {
                Link::Part { name, .. } => format!("part {name}"),
                Link::Finding { message, .. } => format!("finding: {message}"),
            };
            out::json(&json!({
                "text": n.text,
                "items": n.items.iter().enumerate().map(|(i, x)| json!({"n": i + 1, "text": x.text, "done": x.done, "link": x.link})).collect::<Vec<_>>(),
                "last_session": n.session.as_ref().map(|s| json!({"worked_at": s.worked_at, "machine": s.machine, "changes": changes, "selected": s.selected.as_ref().map(|p| &p.name)})),
            }));
            if !n.text.trim().is_empty() {
                say!("{}\n", n.text.trim_end());
            }
            for (i, x) in n.items.iter().enumerate() {
                say!("{:>3} [{}] {}{}", i + 1, if x.done { "x" } else { " " }, x.text, x.link.as_ref().map(|l| format!("  ({})", link(l))).unwrap_or_default());
            }
            say!("{} item(s), {} open", n.items.len(), n.items.iter().filter(|x| !x.done).count());
            if let Some(s) = n.session.as_ref().filter(|s| !s.worked_at.is_empty()) {
                say!("last worked on {} on {}: {}", s.worked_at, s.machine, if changes.is_empty() { "no changes".into() } else { changes.join("; ") });
            }
        }
    }
    Ok(0)
}
