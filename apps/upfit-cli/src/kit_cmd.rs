//! `upfit-cli kit ...`: mod kits as project data, with the same code as the app
//! (`upfit_kits`). Export is part of the normal export / package (mod parts become
//! `<model>.yft`, kits go into carcols.meta, the link into carvariations.meta).
//!
//!   upfit-cli kit list       my.upfit
//!   upfit-cli kit add        my.upfit [--id N] [--name NAME] [--type MKT_STANDARD] [--scan DIR]
//!   upfit-cli kit add-entry  my.upfit --node lightbar [--node ...] [--template lightbar] [--type VMT_ROOF]
//!                            [--bone chassis] [--label TEXT] [--model-name NAME] [--hide-bone misc_a]
//!                            [--linked NODE] [--collision-bone mod_col_1] [--kit 0]
//!   upfit-cli kit unmark     my.upfit --node lightbar
//!   upfit-cli kit remove     my.upfit --kit 0 [--entry 1] [--keep-parts]
//!   upfit-cli kit set        my.upfit --kit 0 [--entry 1] --set label=LIGHTBAR --set bone=chassis ...
//!   upfit-cli kit import     my.upfit carcols.meta [--id 1500]
//!   upfit-cli kit link       my.upfit
//!   upfit-cli kit preview    my.upfit [--kit 0] [--fit VMT_ROOF=0 ...]
//!   upfit-cli kit validate   my.upfit [--scan DIR]
//!   upfit-cli kit scan-ids   DIR
//!   upfit-cli kit free-id    [--scan DIR] [--project my.upfit] [--seed NAME]
//!   upfit-cli kit templates
//!
//! Every changing command is ONE undo step in the project journal and saves the project.

use crate::axis_cmd::find_any_node;
use crate::out;
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use upfit_kits::edit::{self, KitHeader, MarkRequest};
use upfit_kits::{kits, mod_parts, scan, templates, validate, KitError, ModChoice};
use upfit_project::Project;
use upfit_scene::edit::SceneEdit;

#[derive(Subcommand)]
pub enum KitCmd {
    /// Kits of the project with their mods, the parts each mod uses and the finding counts
    List(ProjectArg),
    /// Add an empty kit (id: --id, else a free id above every vanilla id, avoiding the ids
    /// found by --scan; name: Rockstar's <id>_<vehicle>_modkit unless --name)
    Add(AddArgs),
    /// Turn scene parts into a mod of a kit (one undo step): picks the model name
    /// (<vehicle>_<word><n>), records the attachment bone, leaves the parts out of the car's
    /// own .yft and exports them as <model>.yft. --template fills slot / bone / label / word
    AddEntry(AddEntryArgs),
    /// Turn mod parts back into normal parts (the mod is removed when it has no parts left)
    Unmark(UnmarkArgs),
    /// Remove a kit, or one mod of it (--entry); its parts become normal parts unless --keep-parts
    Remove(RemoveArgs),
    /// Set kit fields (name, id, type) or, with --entry, mod fields (label, type, bone,
    /// collision-bone, model-name, hide-bones, linked, weight, audio-apply, turn-off-extra,
    /// disable-bonnet-camera, allow-bonnet-slide, camera-pos)
    Set(SetArgs),
    /// Import the <Kits> of a carcols.meta into the project (kept byte-for-byte on export);
    /// mods whose model name matches a part's name are listed, use `kit add-entry` / the app
    /// to assign the others
    Import(ImportArgs),
    /// Write the kit names into the project's carvariations.meta <kits> list (the package
    /// build does this too)
    Link(LinkArgs),
    /// Which parts are visible with chosen mods fitted (mod-shop preview): --fit VMT_ROOF=0
    Preview(PreviewArgs),
    /// Kit findings (ids, names, bones, labels, links; --scan DIR adds id clashes with the
    /// carcols files found there)
    Validate(ValidateArgs),
    /// List kit ids and siren setting ids used by every carcols file under a folder (your
    /// FiveM server's resources or your mods folder) and the ids used twice
    ScanIds(ScanArgs),
    /// Print a free kit id (above every vanilla id, not used in --scan DIR or the project)
    FreeId(FreeIdArgs),
    /// Built-in templates for police equipment slots and how well each is grounded
    Templates,
}

#[derive(Args)]
pub struct ProjectArg {
    /// the project folder (.upfit)
    pub project: PathBuf,
}

#[derive(Args)]
pub struct AddArgs {
    /// the project folder (.upfit)
    pub project: PathBuf,
    /// kit id (1..65534); default: a free id from 1000 to 1023, then a free one below 999
    #[arg(long)]
    pub id: Option<u32>,
    /// pick an id above 1023 (FiveM / limit adjuster): single player needs a kit limit adjuster for it
    #[arg(long, conflicts_with = "id")]
    pub high_id: bool,
    /// kit name; default <id>_<vehicle>_modkit
    #[arg(long)]
    pub name: Option<String>,
    /// MKT_STANDARD (default), MKT_SPORT, MKT_SUV or MKT_SPECIAL
    #[arg(long = "type", default_value = "MKT_STANDARD")]
    pub kit_type: String,
    /// vehicle model name (default: from the project's vehicles.meta)
    #[arg(long)]
    pub vehicle: Option<String>,
    /// folder to scan for ids already in use (FiveM resources / mods folder)
    #[arg(long)]
    pub scan: Option<PathBuf>,
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args)]
pub struct AddEntryArgs {
    /// the project folder (.upfit)
    pub project: PathBuf,
    /// kit index (see `kit list`)
    #[arg(long, default_value_t = 0)]
    pub kit: usize,
    /// part(s) that make up the mod: name or #index (repeat)
    #[arg(long = "node", required = true)]
    pub nodes: Vec<String>,
    /// template key (see `kit templates`): fills type, bone, label, name word
    #[arg(long)]
    pub template: Option<String>,
    /// slot type (VMT_ROOF, VMT_BUMPER_F, ...)
    #[arg(long = "type")]
    pub mod_type: Option<String>,
    /// attachment bone (default: template's, else chassis)
    #[arg(long)]
    pub bone: Option<String>,
    /// collision bone (default: same as --bone)
    #[arg(long)]
    pub collision_bone: Option<String>,
    /// mod shop label
    #[arg(long)]
    pub label: Option<String>,
    /// explicit model name (default <vehicle>_<word><n>)
    #[arg(long)]
    pub model_name: Option<String>,
    /// word in the generated model name (lbar, pbar, ...)
    #[arg(long)]
    pub word: Option<String>,
    /// stock bone hidden while the mod is fitted (repeat)
    #[arg(long = "hide-bone")]
    pub hide_bones: Vec<String>,
    /// part exported as a linked model of this mod (repeat)
    #[arg(long = "linked")]
    pub linked: Vec<String>,
    /// vehicle model name (default: from the project's vehicles.meta)
    #[arg(long)]
    pub vehicle: Option<String>,
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args)]
pub struct UnmarkArgs {
    pub project: PathBuf,
    /// top part of a mod (repeat)
    #[arg(long = "node", required = true)]
    pub nodes: Vec<String>,
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args)]
pub struct RemoveArgs {
    pub project: PathBuf,
    #[arg(long)]
    pub kit: usize,
    /// remove only this mod of the kit
    #[arg(long)]
    pub entry: Option<usize>,
    /// keep the parts flagged (they stay out of the car)
    #[arg(long)]
    pub keep_parts: bool,
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args)]
pub struct SetArgs {
    pub project: PathBuf,
    #[arg(long)]
    pub kit: usize,
    #[arg(long)]
    pub entry: Option<usize>,
    /// FIELD=VALUE (repeat); lists are comma separated
    #[arg(long = "set", required = true)]
    pub sets: Vec<String>,
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args)]
pub struct ImportArgs {
    pub project: PathBuf,
    /// carcols.meta to read the <Kits> from
    pub carcols: PathBuf,
    /// import only these kit ids (repeat); default all
    #[arg(long = "id")]
    pub ids: Vec<u32>,
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args)]
pub struct LinkArgs {
    pub project: PathBuf,
    #[arg(long)]
    pub vehicle: Option<String>,
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args)]
pub struct PreviewArgs {
    pub project: PathBuf,
    #[arg(long, default_value_t = 0)]
    pub kit: usize,
    /// VMT_TYPE=INDEX: fit the INDEX-th mod of that slot (repeat); none = stock car
    #[arg(long = "fit")]
    pub fit: Vec<String>,
}

#[derive(Args)]
pub struct ValidateArgs {
    pub project: PathBuf,
    /// folder with other cars' carcols files (id clash check)
    #[arg(long)]
    pub scan: Option<PathBuf>,
    #[arg(long)]
    pub vehicle: Option<String>,
}

#[derive(Args)]
pub struct ScanArgs {
    /// folder to scan recursively (*.meta / *.xml with <CVehicleModelInfoVarGlobal>)
    pub folder: PathBuf,
}

#[derive(Args)]
pub struct FreeIdArgs {
    #[arg(long)]
    pub scan: Option<PathBuf>,
    /// also avoid this project's kit ids; its vehicle name seeds the pick
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// name that seeds the pick (so two cars rarely land on the same number)
    #[arg(long)]
    pub seed: Option<String>,
    /// lowest id to consider (up to 1023, or with --high-id above it); default: 1000 to 1023, then a
    /// free one below 999
    #[arg(long)]
    pub min: Option<u32>,
    /// pick an id above 1023 (FiveM / limit adjuster): single player needs a kit limit adjuster for it
    #[arg(long)]
    pub high_id: bool,
}

fn usage(e: anyhow::Error) -> Result<i32> {
    if out::get().json {
        println!("{}", serde_json::to_string_pretty(&json!({"ok": false, "error": format!("{e:#}")})).unwrap_or_default());
    }
    eprintln!("error: {e:#}");
    Ok(2)
}

fn refused(e: impl std::fmt::Display) -> Result<i32> {
    if out::get().json {
        println!("{}", serde_json::to_string_pretty(&json!({"ok": false, "error": e.to_string()})).unwrap_or_default());
    }
    eprintln!("error: {e}");
    Ok(out::EXIT_FAILURE)
}

fn open_project(p: &Path) -> Result<Project> {
    if !crate::package_cmd::is_project(p) {
        bail!("{}: not an Upfit project folder", p.display());
    }
    Project::open(p).with_context(|| format!("opening project {}", p.display()))
}

fn vehicle_of(p: &Project, given: Option<&str>) -> String {
    if let Some(v) = given {
        return v.to_ascii_lowercase();
    }
    upfit_meta::template::model_name(&upfit_meta::template::from_props(&p.scene().props)).unwrap_or_else(|| p.scene().name.to_ascii_lowercase()).to_ascii_lowercase()
}

fn commit(p: &mut Project, path: &Path, edit: SceneEdit, dry_run: bool, extra: serde_json::Value) -> Result<i32> {
    let label = edit.label();
    let depth = p.undo_depth();
    if !dry_run {
        p.execute_scene_edit(&edit).with_context(|| format!("applying {label}"))?;
        p.save().with_context(|| format!("saving {}", path.display()))?;
    }
    out::json(&json!({"ok": true, "changed": true, "dry_run": dry_run, "label": label, "undo_steps": p.undo_depth() - depth, "result": extra}));
    say!("{label}{}", if dry_run { " - dry run, nothing written" } else { " - one undo step, project saved" });
    Ok(0)
}

fn kit_err(e: KitError) -> Result<i32> {
    match e {
        KitError::Unchanged => {
            out::json(&json!({"ok": true, "changed": false}));
            say!("nothing to change");
            Ok(0)
        }
        e => refused(e),
    }
}

/// Project folder a kit command works on (None: folder scans, templates, free-id without one).
fn project_of(cmd: &KitCmd) -> Option<&Path> {
    Some(match cmd {
        KitCmd::List(a) => &a.project,
        KitCmd::Add(a) => &a.project,
        KitCmd::AddEntry(a) => &a.project,
        KitCmd::Unmark(a) => &a.project,
        KitCmd::Remove(a) => &a.project,
        KitCmd::Set(a) => &a.project,
        KitCmd::Import(a) => &a.project,
        KitCmd::Link(a) => &a.project,
        KitCmd::Preview(a) => &a.project,
        KitCmd::Validate(a) => &a.project,
        KitCmd::FreeId(a) => return a.project.as_deref(),
        KitCmd::ScanIds(_) | KitCmd::Templates => return None,
    })
}

/// `kit` commands belong to the Mod kits add-on. When it is off (for this user in
/// `<add-ons root>/addons.json`, or for the project) they refuse with a plain sentence unless
/// `--even-if-addon-off` is given. Reading the switch never creates the add-ons folder.
pub fn run_gated(cmd: KitCmd, addons_dir: Option<PathBuf>, even_if_off: bool) -> Result<i32> {
    if !even_if_off {
        let root = addons_dir.unwrap_or_else(upfit_addons::AddonManager::default_root);
        let user = upfit_addons::native::user_flag(&root, upfit_addons::native::MODKITS);
        let scene = match project_of(&cmd) {
            Some(p) if crate::package_cmd::is_project(p) => Some(open_project(p)?.into_scene()),
            _ => None,
        };
        if !upfit_addons::native::enabled_for(upfit_addons::native::MODKITS, user, scene.as_ref()) {
            let whose = if scene.as_ref().is_some_and(|s| upfit_addons::project_overrides(s).contains_key(upfit_addons::native::MODKITS)) { "for this project" } else { "in your add-on settings" };
            return refused(format!(
                "the Mod kits add-on is switched off {whose}, so `kit` commands are not available. Switch it on (`upfit-cli addon enable modkits`, add `--project <project>` if it was switched off for the project) or add --even-if-addon-off to run this command anyway. Kit data in the project is kept either way."
            ));
        }
    }
    match cmd {
        KitCmd::List(a) => list(a),
        KitCmd::Add(a) => add(a),
        KitCmd::AddEntry(a) => add_entry(a),
        KitCmd::Unmark(a) => unmark(a),
        KitCmd::Remove(a) => remove(a),
        KitCmd::Set(a) => set(a),
        KitCmd::Import(a) => import(a),
        KitCmd::Link(a) => link(a),
        KitCmd::Preview(a) => preview(a),
        KitCmd::Validate(a) => validate_cmd(a),
        KitCmd::ScanIds(a) => scan_ids(a),
        KitCmd::FreeId(a) => free_id(a),
        KitCmd::Templates => list_templates(),
    }
}

fn list(a: ProjectArg) -> Result<i32> {
    let p = open_project(&a.project)?;
    let s = p.scene();
    let d = match kits(s) {
        Ok(d) => d,
        Err(e) => return refused(e),
    };
    let parts = mod_parts(s);
    let names = |m: &str| parts.get(m).map(|v| v.iter().map(|&i| s.nodes[i].name.clone()).collect::<Vec<_>>()).unwrap_or_default();
    let f = validate(s, &upfit_kits::ValidateContext { model: Some(&vehicle_of(&p, None)), ..Default::default() });
    let errors = f.iter().filter(|x| x.severity == upfit_kits::Severity::Error).count();
    let j: Vec<_> = d
        .kits
        .iter()
        .map(|k| {
            json!({"name": k.kit_name, "id": k.id, "type": k.kit_type,
                "mods": k.visible_mods.iter().map(|m| json!({"model": m.model_name, "type": m.mod_type, "label": m.mod_shop_label, "bone": m.bone, "hide_bones": m.turn_off_bones, "linked": m.linked_models, "parts": names(&m.model_name)})).collect::<Vec<_>>(),
                "link_mods": k.link_mods.iter().map(|l| json!({"model": l.model_name, "bone": l.bone, "parts": names(&l.model_name)})).collect::<Vec<_>>()})
        })
        .collect();
    out::json(&json!({"ok": true, "kits": j, "findings": {"errors": errors, "total": f.len()}}));
    if d.kits.is_empty() {
        say!("no mod kits");
    }
    for (ki, k) in d.kits.iter().enumerate() {
        say!("kit {ki}: {} (id {}, {}), {} mod(s)", k.kit_name, k.id, k.kit_type, k.visible_mods.len());
        for (ei, m) in k.visible_mods.iter().enumerate() {
            let pn = names(&m.model_name);
            say!("  {ei}: {} [{}] '{}' on {} parts {:?}{}", m.model_name, m.mod_type, m.mod_shop_label, m.bone, pn, if m.turn_off_bones.is_empty() { String::new() } else { format!(" hides {:?}", m.turn_off_bones) });
        }
    }
    say!("{} finding(s), {errors} error(s) (see `kit validate`)", f.len());
    Ok(out::code(0, f.len()))
}

fn used_ids(scan: Option<&Path>) -> Result<(BTreeSet<u32>, Option<upfit_kits::IdScan>)> {
    match scan {
        Some(d) => {
            let s = upfit_kits::scan_ids(d).with_context(|| format!("scanning {}", d.display()))?;
            Ok((s.kit_ids(), Some(s)))
        }
        None => Ok((BTreeSet::new(), None)),
    }
}

fn add(a: AddArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let vehicle = vehicle_of(&p, a.vehicle.as_deref());
    let (mut used, _) = match used_ids(a.scan.as_deref()) {
        Ok(x) => x,
        Err(e) => return usage(e),
    };
    used.extend(kits(p.scene()).map(|d| d.kits.iter().map(|k| k.id).collect::<Vec<_>>()).unwrap_or_default());
    let id = match a.id {
        Some(i) => i,
        None => match scan::new_id(&used, a.high_id, &vehicle) {
            Some(i) => i,
            None => return refused(NO_ID),
        },
    };
    if a.id.is_some() && used.contains(&id) && a.scan.is_some() {
        say!("warning: kit id {id} is already used in {}", a.scan.as_ref().unwrap().display());
    }
    let mut k = edit::new_kit(&vehicle, id);
    if let Some(n) = &a.name {
        k.kit_name = n.clone();
    }
    k.kit_type = a.kit_type.clone();
    if !upfit_meta::kits::KIT_TYPES.contains(&k.kit_type.as_str()) {
        return usage(anyhow::anyhow!("--type {}: want MKT_STANDARD, MKT_SPORT, MKT_SUV or MKT_SPECIAL", a.kit_type));
    }
    let name = k.kit_name.clone();
    match edit::add_kit(p.scene(), k) {
        Ok(e) => commit(&mut p, &a.project, e, a.dry_run, json!({"name": name, "id": id})),
        Err(e) => kit_err(e),
    }
}

fn add_entry(a: AddEntryArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let s = p.scene();
    let tpl = match &a.template {
        Some(t) => match templates::template(t) {
            Some(t) => Some(t),
            None => return usage(anyhow::anyhow!("--template {t}: unknown (see `kit templates`)")),
        },
        None => None,
    };
    let mut nodes = vec![];
    for n in &a.nodes {
        match find_any_node(s, n) {
            Ok(i) => nodes.push(i),
            Err(e) => return usage(e.context("--node")),
        }
    }
    let mut linked = vec![];
    for n in &a.linked {
        match find_any_node(s, n) {
            Ok(i) => linked.push(i),
            Err(e) => return usage(e.context("--linked")),
        }
    }
    let Some(mod_type) = a.mod_type.clone().or(tpl.map(|t| t.mod_type.to_string())) else { return usage(anyhow::anyhow!("--type or --template is required")) };
    let mut hide = a.hide_bones.clone();
    if hide.is_empty() {
        hide = tpl.map(|t| t.turn_off_bones.iter().map(|b| b.to_string()).collect()).unwrap_or_default();
    }
    let req = MarkRequest {
        kit: a.kit,
        nodes,
        vehicle: vehicle_of(&p, a.vehicle.as_deref()),
        mod_type,
        bone: a.bone.clone().or(tpl.map(|t| t.bone.to_string())).unwrap_or_else(|| "chassis".into()),
        collision_bone: a.collision_bone.clone(),
        label: a.label.clone().or(tpl.map(|t| t.label.to_string())).unwrap_or_default(),
        model_name: a.model_name.clone(),
        slot_word: a.word.clone().or(tpl.map(|t| t.slot_word.to_string())),
        turn_off_bones: hide,
        linked,
    };
    match edit::mark_as_mod(p.scene(), &req) {
        Ok((e, m)) => {
            say!("mod {m}: {} part(s), slot {}, bone {}", req.nodes.len(), req.mod_type, req.bone);
            commit(&mut p, &a.project, e, a.dry_run, json!({"model": m}))
        }
        Err(e) => kit_err(e),
    }
}

fn unmark(a: UnmarkArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let mut nodes = vec![];
    for n in &a.nodes {
        match find_any_node(p.scene(), n) {
            Ok(i) => nodes.push(i),
            Err(e) => return usage(e.context("--node")),
        }
    }
    match edit::unmark(p.scene(), &nodes) {
        Ok(e) => commit(&mut p, &a.project, e, a.dry_run, json!({})),
        Err(e) => kit_err(e),
    }
}

fn remove(a: RemoveArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let r = match a.entry {
        Some(e) => edit::remove_entry(p.scene(), a.kit, e, a.keep_parts),
        None => edit::remove_kit(p.scene(), a.kit),
    };
    match r {
        Ok(e) => commit(&mut p, &a.project, e, a.dry_run, json!({})),
        Err(e) => kit_err(e),
    }
}

fn parse_bool(k: &str, v: &str) -> Result<bool> {
    match v.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => bail!("{k}={v}: want true or false"),
    }
}

fn list_of(v: &str) -> Vec<String> {
    v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

fn set(a: SetArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let d = match kits(p.scene()) {
        Ok(d) => d,
        Err(e) => return refused(e),
    };
    let Some(k) = d.kits.get(a.kit) else { return refused(KitError::NoKit(a.kit)) };
    let mut pairs = vec![];
    for x in &a.sets {
        let Some((key, val)) = x.split_once('=') else { return usage(anyhow::anyhow!("--set {x:?}: want FIELD=VALUE")) };
        pairs.push((key.trim().to_ascii_lowercase().replace('_', "-"), val.trim().to_string()));
    }
    let r = match a.entry {
        None => {
            let mut h = KitHeader { kit_name: k.kit_name.clone(), id: k.id, kit_type: k.kit_type.clone() };
            for (key, val) in &pairs {
                match key.as_str() {
                    "name" => h.kit_name = val.clone(),
                    "id" => h.id = match val.parse() {
                        Ok(i) => i,
                        Err(_) => return usage(anyhow::anyhow!("id={val}: not a number")),
                    },
                    "type" => h.kit_type = val.clone(),
                    _ => return usage(anyhow::anyhow!("kit field {key:?}: want name, id or type")),
                }
            }
            edit::set_kit_header(p.scene(), a.kit, &h)
        }
        Some(ei) => {
            let Some(cur) = k.visible_mods.get(ei) else { return refused(KitError::NoEntry(a.kit, ei)) };
            let mut m = cur.clone();
            for (key, val) in &pairs {
                let r: Result<()> = (|| {
                    match key.as_str() {
                        "label" => m.mod_shop_label = val.clone(),
                        "type" => m.mod_type = val.clone(),
                        "bone" => m.bone = val.clone(),
                        "collision-bone" => m.collision_bone = val.clone(),
                        "model-name" => m.model_name = val.clone(),
                        "hide-bones" => m.turn_off_bones = list_of(val),
                        "linked" => m.linked_models = list_of(val),
                        "weight" => m.weight = val.clone(),
                        "audio-apply" => m.audio_apply = val.clone(),
                        "camera-pos" => m.camera_pos = val.clone(),
                        "turn-off-extra" => m.turn_off_extra = parse_bool(key, val)?,
                        "disable-bonnet-camera" => m.disable_bonnet_camera = parse_bool(key, val)?,
                        "allow-bonnet-slide" => m.allow_bonnet_slide = parse_bool(key, val)?,
                        _ => bail!("mod field {key:?} is not one of label, type, bone, collision-bone, model-name, hide-bones, linked, weight, audio-apply, camera-pos, turn-off-extra, disable-bonnet-camera, allow-bonnet-slide"),
                    }
                    Ok(())
                })();
                if let Err(e) = r {
                    return usage(e);
                }
            }
            edit::set_entry(p.scene(), a.kit, ei, m)
        }
    };
    match r {
        Ok(e) => commit(&mut p, &a.project, e, a.dry_run, json!({})),
        Err(e) => kit_err(e),
    }
}

fn import(a: ImportArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let text = std::fs::read_to_string(&a.carcols).with_context(|| format!("reading {}", a.carcols.display()))?;
    let pv = match upfit_kits::info::import_preview(p.scene(), &text) {
        Ok(x) => x,
        Err(e) => return refused(e),
    };
    let ids = (!a.ids.is_empty()).then_some(a.ids.as_slice());
    for k in pv.kits.iter().filter(|k| ids.map(|l| l.contains(&k.id)).unwrap_or(true)) {
        let matched = k.entries.iter().filter(|e| e.2.is_some()).count();
        say!("kit {} (id {}): {} mod(s), {matched} named like a part of this model", k.name, k.id, k.entries.len());
    }
    match edit::import_carcols(p.scene(), &text, ids) {
        Ok(e) => commit(&mut p, &a.project, e, a.dry_run, serde_json::to_value(&pv).unwrap_or_default()),
        Err(e) => kit_err(e),
    }
}

fn link(a: LinkArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let v = vehicle_of(&p, a.vehicle.as_deref());
    match edit::link_edit(p.scene(), &v) {
        Ok(e) => commit(&mut p, &a.project, e, a.dry_run, json!({"vehicle": v})),
        Err(e) => kit_err(e),
    }
}

fn preview(a: PreviewArgs) -> Result<i32> {
    let p = open_project(&a.project)?;
    let s = p.scene();
    let d = match kits(s) {
        Ok(d) => d,
        Err(e) => return refused(e),
    };
    let Some(k) = d.kits.get(a.kit) else { return refused(KitError::NoKit(a.kit)) };
    let mut ch = ModChoice::new();
    for f in &a.fit {
        let Some((t, i)) = f.split_once('=') else { return usage(anyhow::anyhow!("--fit {f:?}: want VMT_TYPE=INDEX")) };
        let Ok(i) = i.trim().parse::<usize>() else { return usage(anyhow::anyhow!("--fit {f:?}: index is not a number")) };
        ch.insert(t.trim().to_ascii_uppercase(), i);
    }
    let st = upfit_kits::preview_visibility(s, k, &ch);
    let hidden: Vec<String> = st.hidden().iter().map(|&i| s.nodes[i].name.clone()).collect();
    out::json(&json!({"ok": true, "fitted": st.fitted, "hidden_bones": st.hidden_bones, "hidden_nodes": hidden, "ignored": st.ignored}));
    say!("fitted: {:?}", st.fitted);
    say!("hidden stock bones: {:?}", st.hidden_bones);
    say!("{} node(s) hidden: {}", hidden.len(), hidden.join(", "));
    for i in &st.ignored {
        say!("ignored: {i} (no such mod)");
    }
    Ok(0)
}

fn validate_cmd(a: ValidateArgs) -> Result<i32> {
    let p = open_project(&a.project)?;
    let sc = match a.scan.as_deref().map(upfit_kits::scan_ids).transpose() {
        Ok(x) => x,
        Err(e) => return usage(anyhow::anyhow!(e).context("--scan")),
    };
    let v = vehicle_of(&p, a.vehicle.as_deref());
    let siren = p.scene().prop("upfit.carcols.sirens").and_then(|t| serde_json::from_str::<upfit_meta::carcols::SirenSetting>(t).ok()).map(|s| s.id).filter(|i| *i != 0);
    let f = validate(p.scene(), &upfit_kits::ValidateContext { model: Some(&v), scan: sc.as_ref(), siren_id: siren, ..Default::default() });
    let errors = f.iter().filter(|x| x.severity == upfit_kits::Severity::Error).count();
    out::json(&json!({"ok": errors == 0, "findings": f}));
    for x in &f {
        say!("{:?} {}: {}\n    fix: {}", x.severity, x.code, x.message, x.hint);
    }
    say!("{} finding(s), {errors} error(s)", f.len());
    Ok(out::code(errors, f.len()))
}

fn scan_ids(a: ScanArgs) -> Result<i32> {
    let s = match upfit_kits::scan_ids(&a.folder) {
        Ok(s) => s,
        Err(e) => return usage(anyhow::anyhow!(e)),
    };
    let clashes = s.kit_clashes();
    out::json(&json!({"ok": true, "scan": s, "kit_id_clashes": clashes.iter().map(|(id, u)| json!({"id": id, "files": u.iter().map(|x| x.file.display().to_string()).collect::<Vec<_>>()})).collect::<Vec<_>>()}));
    say!("{} carcols file(s): {} kit id(s), {} siren id(s)", s.files.len(), s.kit_ids().len(), s.siren_ids().len());
    for u in &s.kits {
        say!("  kit {} {} ({})", u.id, u.name, u.file.display());
    }
    say!("  siren ids: {:?}", s.siren_ids());
    for (id, u) in &clashes {
        say!("  CLASH kit id {id}: {}", u.iter().map(|x| x.file.display().to_string()).collect::<Vec<_>>().join(", "));
    }
    for (p, e) in &s.errors {
        say!("  unreadable {}: {e}", p.display());
    }
    Ok(out::findings_code(clashes.len()))
}

/// Nothing left at or below 1023 (or, with --high-id, above it).
const NO_ID: &str = "no free kit id left in the range; --high-id picks one above 1023 (FiveM / limit adjuster)";

fn free_id(a: FreeIdArgs) -> Result<i32> {
    let (mut used, _) = match used_ids(a.scan.as_deref()) {
        Ok(x) => x,
        Err(e) => return usage(e),
    };
    let mut seed = a.seed.clone().unwrap_or_default();
    if let Some(pp) = &a.project {
        let p = open_project(pp)?;
        used.extend(kits(p.scene()).map(|d| d.kits.iter().map(|k| k.id).collect::<Vec<_>>()).unwrap_or_default());
        if seed.is_empty() {
            seed = vehicle_of(&p, None);
        }
    }
    let top = if a.high_id { *scan::high_range().end() } else { *scan::default_range().end() };
    if a.min.is_some_and(|m| m > top) {
        return usage(anyhow::anyhow!("--min {}: ids go up to {top}{}", a.min.unwrap_or_default(), if a.high_id { "" } else { "; add --high-id for FiveM or a limit adjuster" }));
    }
    let id = match a.min {
        None => scan::new_id(&used, a.high_id, &seed),
        Some(m) => upfit_kits::free_id(&used, m.max(if a.high_id { *scan::high_range().start() } else { 1 })..=top, &seed),
    };
    match id {
        Some(i) => {
            out::json(&json!({"ok": true, "id": i, "avoided": used.len()}));
            say!("{i}");
            Ok(0)
        }
        None => refused(NO_ID),
    }
}

fn list_templates() -> Result<i32> {
    let t = templates::templates();
    out::json(&json!({"ok": true, "templates": t.iter().map(|t| json!({"key": t.key, "title": t.title, "type": t.mod_type, "bone": t.bone, "word": t.slot_word, "label": t.label, "hide_bones": t.turn_off_bones, "grounding": t.grounding})).collect::<Vec<_>>()}));
    for t in t {
        say!("{:<12} {:<32} {:<14} bone {:<8} word {:<6} label {}", t.key, t.title, t.mod_type, t.bone, t.slot_word, t.label);
        say!("             {}", t.grounding);
    }
    Ok(0)
}
