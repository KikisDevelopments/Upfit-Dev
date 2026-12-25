//! `upfit-cli batch | health | export`: batch re-export, model health, export of a
//! project or .z3d. Same library calls as the app's Batch export dialog / Model health panel.
//!
//!   upfit-cli batch cars/ more.upfit x.z3d --out out/batch [--force] [--threads 4] [--fivem-pack mypack]
//!   upfit-cli health my.upfit [--export] [--class VC_EMERGENCY] [--thresholds t.json] [--report h.json]
//!   upfit-cli health out/car/lml/car_ref/stream --name reference        # exported files only
//!   upfit-cli export my.upfit --out out/x [--name n]

use crate::out::{self, EXIT_FAILURE};
use crate::say;
use anyhow::{bail, Context, Result};
use clap::Args;
use serde_json::json;
use std::path::{Path, PathBuf};
use upfit_export::batch::{collect_inputs, run_batch, BatchOptions, BatchProgress, BatchStatus};
use upfit_export::health::{health_report, health_report_files, health_report_with_export, HealthOptions, Severity, Thresholds};

#[derive(Args)]
pub struct BatchArgs {
    /// .upfit projects, .z3d files, or folders (scanned recursively)
    #[arg(required = true)]
    pub inputs: Vec<PathBuf>,
    /// output root: every package goes to <out>/<name>/
    #[arg(long, default_value = "out/batch")]
    pub out: PathBuf,
    /// rebuild even when unchanged since the last build
    #[arg(long)]
    pub force: bool,
    /// worker threads (0 = min(4, cores); max 8)
    #[arg(long, default_value_t = 0)]
    pub threads: usize,
    /// also build one combined FiveM resource <out>/fivem-pack/<NAME>/ with every car
    #[arg(long, value_name = "NAME")]
    pub fivem_pack: Option<String>,
    /// package author override
    #[arg(long)]
    pub author: Option<String>,
    /// package version override
    #[arg(long = "pkg-version")]
    pub pkg_version: Option<String>,
    /// lock every model (off: each project's own "Lock model" setting decides): Upfit and ZModeler refuse to import the exported .yft files (a request
    /// to other people, not a protection: other tools can ignore or remove it)
    #[cfg(feature = "export-lock")]
    #[arg(long)]
    pub lock: bool,
    /// ignore add-on data of the projects (ULC, ELS ...); without it every package gets its add-on
    /// files as `package` writes them, and the pack one combined set
    #[arg(long)]
    pub no_addons: bool,
    /// add-ons folder (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)
    #[arg(long)]
    pub addons_dir: Option<PathBuf>,
    /// list what would be built and stop
    #[arg(long)]
    pub dry_run: bool,
}

pub fn batch(a: BatchArgs) -> Result<i32> {
    let inputs = collect_inputs(&a.inputs).map_err(anyhow::Error::msg)?;
    if inputs.is_empty() {
        bail!("no .upfit projects or .z3d files in {:?}", a.inputs);
    }
    if a.dry_run {
        out::json(&json!({"dry_run": true, "out_root": a.out, "inputs": inputs}));
        for i in &inputs {
            say!("would build {:?} {}", i.kind, i.path.display());
        }
        return Ok(0);
    }
    let o = out::get();
    // only projects that carry add-on data touch the add-ons root
    let has = |i: &upfit_export::batch::BatchInput| std::fs::read_to_string(i.path.join("scene.json")).is_ok_and(|t| t.contains(upfit_sdk::DATA_PROP_PREFIX));
    let addons = if !a.no_addons && inputs.iter().any(has) {
        let root = a.addons_dir.clone().unwrap_or_else(upfit_addons::AddonManager::default_root);
        let m = upfit_addons::AddonManager::open(&root).with_context(|| format!("add-ons root {}", root.display()))?;
        Some(upfit_addons::AddonBatch::hook(m))
    } else {
        None
    };
    #[cfg(feature = "export-lock")]
    let lock = a.lock;
    #[cfg(not(feature = "export-lock"))]
    let lock = false;
    let opts = BatchOptions { addons, force: a.force, threads: a.threads, fivem_pack: a.fivem_pack.clone(), author: a.author.clone(), version: a.pkg_version.clone(), lock, ..BatchOptions::new(&a.out) };
    let progress = move |e: &BatchProgress| {
        if o.json || o.quiet {
            return;
        }
        match e {
            BatchProgress::Started { index, total, name } => eprintln!("[{}/{total}] {name} ...", index + 1),
            BatchProgress::Finished { index, total, result } => eprintln!("[{}/{total}] {} {:?}{}", index + 1, result.name, result.status, result.reason.as_deref().map(|r| format!(": {r}")).unwrap_or_default()),
            BatchProgress::Pack { name } => eprintln!("merging FiveM pack {name} ..."),
            BatchProgress::Done { .. } => {}
        }
    };
    let rep = run_batch(&inputs, &opts, &progress);
    out::json(&serde_json::to_value(&rep)?);
    if !o.json && !o.quiet {
        print!("{}", rep.table());
        println!("report -> {}", a.out.join(upfit_export::batch::REPORT_FILE).display());
    }
    let warn = rep.items.iter().filter(|i| i.status == BatchStatus::Warnings).count();
    Ok(match rep.exit_class() {
        3 => EXIT_FAILURE,
        _ => out::code(0, warn),
    })
}

#[derive(Args)]
pub struct HealthArgs {
    /// .upfit project, .z3d, or a folder with exported <name>.yft / _hi.yft / .ytd / +hi.ytd
    pub input: PathBuf,
    /// model name (exported-files mode; default: the only <name>.yft in the folder)
    #[arg(long)]
    pub name: Option<String>,
    /// export in memory first: real geometry / vertex-buffer sizes, shader counts, file sizes
    #[arg(long)]
    pub export: bool,
    /// vehicle class for the vanilla medians (default: the project's vehicles.meta, else VC_EMERGENCY)
    #[arg(long)]
    pub class: Option<String>,
    /// thresholds override JSON (full or partial health::Thresholds)
    #[arg(long)]
    pub thresholds: Option<PathBuf>,
    /// also write the JSON report to this file
    #[arg(long)]
    pub report: Option<PathBuf>,
    /// print the default thresholds table as JSON and exit
    #[arg(long)]
    pub print_thresholds: bool,
}

fn single_yft(dir: &Path) -> Result<String> {
    let yft: Vec<String> = std::fs::read_dir(dir)?.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|f| f.ends_with(".yft") && !f.ends_with("_hi.yft")).collect();
    match yft.as_slice() {
        [one] => Ok(one.trim_end_matches(".yft").to_string()),
        _ => bail!("--name needed ({} .yft files in {})", yft.len(), dir.display()),
    }
}

pub fn health(a: HealthArgs) -> Result<i32> {
    if a.print_thresholds {
        let t = match &a.thresholds {
            Some(p) => Thresholds::load_json(p).map_err(anyhow::Error::msg)?,
            None => Thresholds::default(),
        };
        println!("{}", serde_json::to_string_pretty(&t)?);
        return Ok(0);
    }
    let thresholds = match &a.thresholds {
        Some(p) => Some(Thresholds::load_json(p).map_err(anyhow::Error::msg)?),
        None => None,
    };
    if let Some(c) = &a.class {
        let known = thresholds.clone().unwrap_or_default().classes;
        if !known.iter().any(|k| k.class.eq_ignore_ascii_case(c)) {
            bail!("--class {c}: no such vehicle class (known: {})", known.iter().map(|k| k.class.as_str()).collect::<Vec<_>>().join(", "));
        }
    }
    let opts = HealthOptions { class: a.class.clone(), thresholds };
    let input = &a.input;
    let rep = if crate::package_cmd::is_project(input) || input.extension().is_some_and(|e| e.eq_ignore_ascii_case("z3d")) {
        let scene = crate::load_scene(input)?;
        if a.export {
            let name = a.name.clone().or_else(|| upfit_meta::template::model_name(&upfit_meta::template::from_props(&scene.props))).unwrap_or_else(|| "upfithealth".into());
            let x = upfit_export::export_vehicle(&scene, &upfit_export::ExportOptions { name, ..Default::default() })?;
            health_report_with_export(&scene, &x, &opts)
        } else {
            health_report(&scene, &opts)
        }
    } else if input.is_dir() {
        let name = match &a.name {
            Some(n) => n.clone(),
            None => single_yft(input)?,
        };
        health_report_files(input, &name, &opts).map_err(anyhow::Error::msg)?
    } else {
        bail!("{}: not a project, .z3d or export folder", input.display());
    };
    if let Some(p) = &a.report {
        std::fs::write(p, rep.to_json()).with_context(|| format!("writing {}", p.display()))?;
    }
    out::json(&serde_json::to_value(&rep)?);
    if !out::get().json && !out::get().quiet {
        print!("{}", rep.text());
    }
    Ok(out::findings_code(rep.count(Severity::Warning) + rep.count(Severity::Severe)))
}

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
pub struct ExportArgs {
    /// other formats: `export obj ...`
    #[command(subcommand)]
    pub sub: Option<ExportSub>,
    /// .upfit project, .z3d, or a model upfit-cli can import (.yft, .obj, .gltf / .glb)
    #[arg(required = true)]
    pub input: Option<PathBuf>,
    /// output folder (default out/<name>)
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// model name (default: the project's vehicles.meta model, else the file stem)
    #[arg(long)]
    pub name: Option<String>,
    /// one geometry per (bone, shader) instead of per shader
    #[arg(long)]
    pub per_bone: bool,
    /// old placeholder collision
    #[arg(long)]
    pub box_collision: bool,
    /// lock the model: Upfit and ZModeler refuse to import the exported .yft files (a request
    /// to other people, not a protection: other tools can ignore or remove it)
    #[cfg(feature = "export-lock")]
    #[arg(long)]
    pub lock: bool,
}

#[derive(clap::Subcommand)]
pub enum ExportSub {
    /// Wavefront OBJ + MTL (+ textures as .dds) of the whole scene or chosen nodes
    Obj(crate::import_cmd::ObjOutArgs),
}

pub fn export(a: ExportArgs) -> Result<i32> {
    if let Some(ExportSub::Obj(o)) = a.sub {
        return crate::import_cmd::export_obj_cmd(o);
    }
    let input = a.input.clone().ok_or_else(|| anyhow::anyhow!("give the project / model to export"))?;
    let scene = crate::load_scene(&input)?;
    let stem = upfit_export::batch::collect_inputs(std::slice::from_ref(&input)).ok().and_then(|v| v.into_iter().next()).and_then(|i| upfit_export::batch::resolve_name(&i).ok()).unwrap_or_else(|| "vehicle".into());
    let name = a.name.clone().unwrap_or(stem);
    let outdir = a.out.clone().unwrap_or_else(|| PathBuf::from("out").join(&name));
    #[cfg(feature = "export-lock")]
    let lock = a.lock;
    #[cfg(not(feature = "export-lock"))]
    let lock = false;
    crate::export_scene_to(&scene, &outdir, &name, a.per_bone, a.box_collision, lock)
}
