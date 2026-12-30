//! `upfit-cli package | install | uninstall | launch-test | verdict`: the same
//! code paths as the app's Export panel (`upfit_export::package`, `upfit_export::game`).
//!
//!   upfit-cli package out/mycar --name mycar            # export dir -> lml/ + fivem/
//!   upfit-cli package my.upfit [--out out/x]                           # project: export + its metadata
//!   upfit-cli package samples/car.z3d --name vsint --out out/x # z3d: export + templates
//!   upfit-cli package police2.yft --name mycar                 # a finished car: import + export + its own metas
//!   upfit-cli install out/mycar/lml/mycar [--dry-run]
//!   upfit-cli uninstall [--no-restore] [--dry-run]
//!   upfit-cli launch-test out/mycar/lml/mycar --spawn mycar   # STUB: prints the plan + harness command, runs nothing
//!   upfit-cli verdict --name mycar
//!
//! Everything but `package` needs an installed GTA V and exists only on Windows.

use anyhow::{bail, Context, Result};
use clap::Args;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use upfit_export::game::{self, ActionReport, GameSettings};
use upfit_export::package::{build_package, PackageOptions, PackageReport};

#[derive(Args)]
pub struct PackageArgs {
    /// an Upfit project folder (*.upfit), a finished car (.yft), a .z3d, or a folder with an exported car (<name>.yft ...)
    pub input: PathBuf,
    /// model / package name (default: the project's vehicles.meta model name, or the .yft's name)
    #[arg(long)]
    pub name: Option<String>,
    /// output dir for lml/<name> and fivem/<name> (default: out/<name>, or the folder itself for an exported car)
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// text shown after the name, e.g. "Cruiser Utility" (default: none)
    #[arg(long)]
    pub title: Option<String>,
    /// who made the car (default: the project's author; nobody is named without one)
    #[arg(long)]
    pub author: Option<String>,
    /// the car's own .meta file, or a folder with them; repeatable. Without it the metas in a project,
    /// or beside a .yft, are used
    #[arg(long = "meta", value_name = "FILE_OR_FOLDER")]
    pub metas: Vec<PathBuf>,
    /// do not look for .meta files beside a .yft or in the folder of an exported car (what a project
    /// holds is still used)
    #[arg(long, conflicts_with = "metas")]
    pub no_own_meta: bool,
    /// CREDITS.txt line (repeatable)
    #[arg(long)]
    pub credit: Vec<String>,
    /// siren setting id for a car without carvariations.meta and carcols.meta of its own
    #[arg(long, default_value_t = upfit_meta::template::DEFAULT_SIREN_ID)]
    pub siren_id: u32,
    /// ship whatever model and texture files exist, also when some are missing
    #[arg(long)]
    pub any_stream: bool,
    /// add-ons root for add-on contributions (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)
    #[arg(long)]
    pub addons_dir: Option<PathBuf>,
    /// leave add-on files / findings out of the package
    #[arg(long)]
    pub no_addons: bool,
    /// the project holds mod kits but the Mod kits add-on is off - build it anyway
    /// as a plain car (mod parts are left out and no kits are written). Without this flag
    /// such a build is refused.
    #[arg(long)]
    pub plain_car: bool,
    /// lock the model: Upfit and ZModeler refuse to import the exported .yft files (a request
    /// to other people, not a protection: other tools can ignore or remove it)
    #[cfg(feature = "export-lock")]
    #[arg(long)]
    pub lock: bool,
}

#[cfg(windows)]
#[derive(Args, Clone)]
pub struct GameArgs {
    /// GTA V folder (default: saved settings, else the Steam libraries and the usual Rockstar and Epic folders)
    #[arg(long)]
    pub gta: Option<PathBuf>,
    /// where replaced/uninstalled packages are moved (never deleted)
    #[arg(long)]
    pub park_dir: Option<PathBuf>,
    /// print the steps instead of doing them
    #[arg(long)]
    pub dry_run: bool,
}

#[cfg(windows)]
impl GameArgs {
    pub fn settings(&self) -> GameSettings {
        let mut s = GameSettings::load_or_detect();
        if let Some(g) = &self.gta {
            s.gta_dir = g.clone();
        }
        if let Some(p) = &self.park_dir {
            s.park_dir = p.clone();
        }
        s
    }
}

#[cfg(windows)]
#[derive(Args)]
pub struct InstallArgs {
    pub package: PathBuf,
    /// also move every other package aside, so that only this car is loaded
    #[arg(long)]
    pub park_others: bool,
    #[command(flatten)]
    pub game: GameArgs,
}

#[cfg(windows)]
#[derive(Args)]
pub struct UninstallArgs {
    /// do not put back what the install had moved out
    #[arg(long)]
    pub no_restore: bool,
    #[command(flatten)]
    pub game: GameArgs,
}

#[cfg(windows)]
#[derive(Args)]
pub struct LaunchArgs {
    pub package: PathBuf,
    #[arg(long)]
    pub spawn: Option<String>,
    /// launch through Steam only (no RAGEPluginHook)
    #[arg(long)]
    pub no_rph: bool,
    #[arg(long)]
    pub park_others: bool,
    /// accepted for compatibility: launch-test only PRINTS the tools/gta_run_test.sh command
    #[arg(long)]
    pub auto_spawn: bool,
    #[arg(long, default_value = "cli")]
    pub label: String,
    #[command(flatten)]
    pub game: GameArgs,
}

#[cfg(windows)]
#[derive(Args)]
pub struct VerdictArgs {
    #[arg(long)]
    pub name: String,
    #[command(flatten)]
    pub game: GameArgs,
}

#[cfg(windows)]
pub fn print_action(what: &str, r: &ActionReport) {
    if crate::out::get().json || crate::out::get().quiet {
        return;
    }
    println!("{what}{}:", if r.dry_run { " (dry run)" } else { "" });
    for s in &r.steps {
        println!("  {s}");
    }
    for w in &r.warnings {
        println!("  warning: {w}");
    }
}

#[cfg(windows)]
fn action_json(r: &ActionReport) -> serde_json::Value {
    serde_json::json!({"dry_run": r.dry_run, "steps": r.steps, "warnings": r.warnings})
}

pub fn package_json(r: &PackageReport) -> serde_json::Value {
    serde_json::json!({
        "verdict": r.verdict(), "preflight": {"errors": r.preflight.0, "warnings": r.preflight.1, "infos": r.preflight.2},
        "lml_dir": r.lml_dir, "fivem_dir": r.fivem_dir,
        "files": r.files.iter().map(|(f, n)| serde_json::json!({"file": f, "bytes": n})).collect::<Vec<_>>(),
        "total_bytes": r.total_bytes(), "template_files": r.template_files, "parked": r.parked, "warnings": r.warnings, "notes": r.notes, "preflight_lines": r.preflight_lines,
        "scripts": r.scripts, "left_out": r.left_out,
    })
}

pub fn print_package(r: &PackageReport) {
    if crate::out::get().json || crate::out::get().quiet {
        return;
    }
    println!("verdict {} | preflight {} E / {} W / {} I", r.verdict(), r.preflight.0, r.preflight.1, r.preflight.2);
    for (f, n) in &r.files {
        println!("  {f:<28} {n:>10} bytes");
    }
    println!("  total {:.1} MB -> {} and {}", r.total_bytes() as f64 / 1e6, upfit_export::shown_path(&r.lml_dir), upfit_export::shown_path(&r.fivem_dir));
    if !r.template_files.is_empty() {
        println!("  no own {}: the values of the game's stock police car were used", r.template_files.join(", "));
    }
    for p in &r.parked {
        println!("  earlier build moved to {}", upfit_export::shown_path(p));
    }
    for s in &r.scripts {
        println!("  runs code: {s}");
    }
    for w in &r.warnings {
        println!("  warning: {w}");
    }
    for l in &r.preflight_lines {
        println!("  preflight: {l}");
    }
    for n in &r.notes {
        println!("  note: {n}");
    }
}

pub fn is_project(p: &Path) -> bool {
    p.is_dir() && (p.join("project.json").is_file() || p.join("scene.json").is_file())
}

/// Metas the user named, or the ones beside an exported car: scene properties, after saying what was
/// found.
fn own_metas(yft: &Path, name: &str, given: &[PathBuf]) -> Result<Vec<(String, String)>> {
    let c = upfit_export::own_metas::read(yft, name, &crate::import_cmd::check_metas(given)?).map_err(anyhow::Error::msg)?;
    for n in &c.notes {
        crate::say!("note: {n}");
    }
    for w in &c.warnings {
        eprintln!("warning: {w}");
    }
    Ok(c.props)
}

/// The export must not land on the files it was made from.
fn not_over_source(input: &Path, out: &Path) -> Result<()> {
    let full = |p: &Path| p.canonicalize().ok();
    let dir = input.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if full(dir).is_some_and(|d| full(out) == Some(d)) {
        bail!("--out {}: this is the folder of {}, whose files would be overwritten. Give another folder", out.display(), input.display());
    }
    Ok(())
}

pub fn package(a: PackageArgs) -> Result<i32> {
    let input = &a.input;
    if !input.exists() {
        bail!("{}: file not found", input.display());
    }
    if let Some(o) = a.out.as_ref().filter(|o| o.is_file()) {
        bail!("--out {}: this is a file, give a folder", o.display());
    }
    #[cfg(feature = "export-lock")]
    let want_lock = a.lock;
    #[cfg(not(feature = "export-lock"))]
    let want_lock = false;
    let lock = want_lock.then(|| a.author.clone());
    let mut addon_scene: Option<upfit_scene::Scene> = None;
    let mut plain_note: Option<String> = None;
    let (export_dir, name, props) = if is_project(input) {
        let proj = upfit_project::Project::open(input).with_context(|| format!("opening project {}", input.display()))?;
        let mut props = proj.scene().props.clone();
        let name = a
            .name
            .clone()
            .or_else(|| upfit_meta::template::model_name(&upfit_meta::template::from_props(&props)))
            .with_context(|| format!("the car has no name yet: add --name mycar, or run `upfit-cli meta init {} --name mycar` once", input.display()))?;
        if !a.metas.is_empty() {
            let own = own_metas(input, &name, &a.metas)?;
            props.retain(|(k, _)| !own.iter().any(|(o, _)| o == k));
            props.extend(own);
        }
        let out = a.out.clone().unwrap_or_else(|| PathBuf::from("out").join(&name));
        // Mod kits add-on off + kits in the project -> refuse unless --plain-car
        let root = a.addons_dir.clone().unwrap_or_else(upfit_export::game::addons_dir);
        let on = upfit_addons::native::enabled_for(upfit_addons::native::MODKITS, upfit_addons::native::user_flag(&root, upfit_addons::native::MODKITS), Some(proj.scene()));
        match upfit_addons::native::kit_export(proj.scene(), on, a.plain_car) {
            upfit_addons::native::KitExport::Normal => export_scene_with(proj.scene(), &name, &out, false, lock)?,
            upfit_addons::native::KitExport::Refused(m) => bail!("{} (CLI: add --plain-car for the second choice, or `upfit-cli addon enable modkits`)", m),
            upfit_addons::native::KitExport::PlainCar(n) => {
                export_scene_with(proj.scene(), &name, &out, true, lock)?;
                plain_note = Some(n);
            }
        }
        addon_scene = Some(proj.into_scene());
        (out, name, props)
    } else if input.extension().is_some_and(|e| e.eq_ignore_ascii_case("z3d")) {
        let name = a.name.clone().context("a .z3d needs a model name: add --name mycar")?;
        let z = upfit_z3d::Z3dFile::read(input)?;
        let p = upfit_z3d::Project::load(&z);
        let scene = upfit_z3d::project_to_scene(&z, &p);
        let out = a.out.clone().unwrap_or_else(|| PathBuf::from("out").join(&name));
        not_over_source(input, &out)?;
        export_scene_with(&scene, &name, &out, false, lock)?;
        let props = if a.metas.is_empty() { vec![] } else { own_metas(input, &name, &a.metas)? };
        (out, name, props)
    } else if upfit_import::detect(input) == upfit_import::FormatKind::Yft {
        // a finished car: import, export, package in one go
        crate::register_addon_checks()?;
        let mut files = vec![input.clone()];
        files.extend(crate::import_cmd::check_metas(&a.metas)?);
        let (scene, rep) = upfit_import::import_to_scene(&files, &upfit_import::ImportOptions { no_own_metas: a.no_own_meta, ..Default::default() })?;
        let name = a.name.clone().unwrap_or_else(|| scene.name.clone());
        let out = a.out.clone().unwrap_or_else(|| PathBuf::from("out").join(&name));
        not_over_source(input, &out)?;
        for n in rep.notes.iter().filter(|n| n.starts_with(upfit_export::own_metas::TAG)) {
            crate::say!("note: {n}");
        }
        for w in &rep.warnings {
            eprintln!("import warning: {w}");
        }
        export_scene_with(&scene, &name, &out, false, lock)?;
        crate::say!("note: to change the car first, make a project of it: upfit-cli import yft \"{}\" --out {name}.upfit", input.display());
        (out, name, scene.props)
    } else if input.is_dir() {
        let name = match a.name.clone() {
            Some(n) => n,
            None => {
                let yft: Vec<String> = std::fs::read_dir(input)?
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .filter(|f| f.ends_with(".yft") && !f.ends_with("_hi.yft"))
                    .collect();
                match yft.as_slice() {
                    [one] => one.trim_end_matches(".yft").to_string(),
                    [] => bail!("{}: no exported car (.yft) and no Upfit project in this folder", input.display()),
                    _ => bail!("{} holds {} cars ({}): add --name to pick one", input.display(), yft.len(), yft.join(", ")),
                }
            }
        };
        let props = if a.no_own_meta {
            crate::say!("note: {}", upfit_export::own_metas::NOT_READ);
            vec![]
        } else {
            own_metas(&input.join(format!("{name}.yft")), &name, &a.metas)?
        };
        (input.clone(), name, props)
    } else {
        bail!("{}: `package` takes an Upfit project (.upfit), a .yft, a .z3d or a folder with an exported car. Other models become a project first: upfit-cli import --help", input.display());
    };
    let mut o = PackageOptions::new(&export_dir, &name);
    if let Some(out) = &a.out {
        o.out_dir = out.clone();
    }
    o.siren_id = a.siren_id;
    o.any_stream = a.any_stream;
    o.lock = want_lock;
    for n in o.apply_scene_props(&props) {
        if plain_note.is_some() && n.starts_with("mod kits:") {
            continue; // a plain-car build writes no kits
        }
        crate::say!("note: {n}");
    }
    if plain_note.is_some() {
        o.kits = None;
    }
    if let Some(t) = a.title {
        o.title = t;
    }
    if let Some(au) = a.author {
        o.author = au;
    }
    o.credits.extend(a.credit);
    // add-ons: only projects that carry add-on data touch the add-ons root
    if let Some(scene) = addon_scene.filter(|s| !a.no_addons && s.props.iter().any(|(k, _)| k.starts_with(upfit_sdk::DATA_PROP_PREFIX))) {
        let root = a.addons_dir.clone().unwrap_or_else(upfit_export::game::addons_dir);
        let m = upfit_addons::AddonManager::open(&root).with_context(|| format!("add-ons root {}", root.display()))?;
        o.contributors = upfit_export::package::Contributors(m.contributor(&scene));
        for id in m.kept_off(&scene) {
            eprintln!("note: this project wants the add-on `{id}`, but you switched it off, so it adds nothing (`upfit-cli addon enable {id}` switches it on)");
        }
    }
    let mut r = build_package(&o).map_err(anyhow::Error::msg)?;
    if let Some(n) = plain_note {
        r.warnings.push(n);
    }
    crate::out::json(&package_json(&r));
    print_package(&r);
    if r.preflight.0 > 0 {
        bail!("{} preflight error(s)", r.preflight.0);
    }
    Ok(crate::out::code(0, r.preflight.1 + r.warnings.len()))
}

/// `lock`: Some = lock the files, with this author (None = the project's).
fn export_scene_with(scene: &upfit_scene::Scene, name: &str, out: &Path, plain_car: bool, lock: Option<Option<String>>) -> Result<()> {
    let opts = upfit_export::ExportOptions { name: name.to_string(), grouping: upfit_export::mesh::Grouping::PerShader, box_collision: false, lock: lock.is_some(), lock_author: lock.flatten() };
    let x = if plain_car { upfit_export::export_vehicle_plain(scene, &opts)? } else { upfit_export::export_vehicle(scene, &opts)? };
    for w in x.report.warnings.iter().filter(|w| w.starts_with("mod ")) {
        crate::say!("warning: {w}");
    }
    std::fs::create_dir_all(out)?;
    for (n, b) in &x.files {
        std::fs::write(out.join(n), b)?;
        crate::say!("exported {} ({} bytes)", upfit_export::shown_path(&out.join(n)), b.len());
    }
    Ok(())
}

#[cfg(windows)]
fn installed_json(s: &GameSettings) -> serde_json::Value {
    serde_json::json!(game::installed(s).into_iter().map(|m| serde_json::json!({"folder": m.folder, "upfit": m.upfit, "enabled": m.enabled, "exists": m.exists, "in_mods_xml": m.in_mods_xml, "name": m.name})).collect::<Vec<_>>())
}

#[cfg(windows)]
fn print_installed(s: &GameSettings) {
    if crate::out::get().json || crate::out::get().quiet {
        return;
    }
    println!("installed in {}:", s.lml().display());
    let all = game::installed(s);
    let stale = all.iter().filter(|m| !m.exists).count();
    for m in all.into_iter().filter(|m| m.exists) {
        println!(
            "  {:<24} {}{}{}{}",
            m.folder,
            if m.upfit { "[upfit] " } else { "" },
            if m.enabled { "" } else { "[disabled] " },
            if m.exists { "" } else { "[missing folder] " },
            if m.in_mods_xml { m.name } else { "(not in mods.xml)".into() }
        );
    }
    if stale > 0 {
        println!("  (+{stale} in mods.xml without a folder - moved out by earlier test runs)");
    }
}

#[cfg(windows)]
pub fn install(a: InstallArgs) -> Result<i32> {
    let s = a.game.settings();
    let r = game::install(&s, &a.package, a.park_others, a.game.dry_run).map_err(anyhow::Error::msg)?;
    crate::out::json(&serde_json::json!({"install": action_json(&r), "installed": installed_json(&s)}));
    print_action("install", &r);
    print_installed(&s);
    Ok(crate::out::code(0, r.warnings.len()))
}

#[cfg(windows)]
pub fn uninstall(a: UninstallArgs) -> Result<i32> {
    let s = a.game.settings();
    let r = game::uninstall(&s, !a.no_restore, a.game.dry_run).map_err(anyhow::Error::msg)?;
    crate::out::json(&serde_json::json!({"uninstall": action_json(&r), "installed": installed_json(&s)}));
    print_action("uninstall", &r);
    print_installed(&s);
    Ok(crate::out::code(0, r.warnings.len()))
}

/// A documented STUB. Prints what an in-game test would do (install plan and launch
/// steps as a dry run) and the harness command (`tools/gta_run_test.sh`), and never runs any of
/// it: game launches stay a deliberate, user-present action (the app's Launch button, or the
/// harness by hand).
#[cfg(windows)]
pub fn launch_test(a: LaunchArgs) -> Result<i32> {
    let s = a.game.settings();
    let spawn = a.spawn.clone().unwrap_or_else(|| a.package.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    let repo = std::env::current_dir()?;
    let cmd = game::auto_spawn_command(&repo, &a.package, &spawn, &a.label);
    let install = game::install(&s, &a.package, a.park_others, true).map_err(anyhow::Error::msg)?;
    let launch = game::launch(&s, !a.no_rph, true).map_err(anyhow::Error::msg)?;
    crate::out::json(&serde_json::json!({"stub": true, "ran": false, "install_plan": action_json(&install), "launch_plan": action_json(&launch), "harness": cmd, "spawn": spawn, "verdict_command": format!("upfit-cli verdict --name {spawn}")}));
    print_action("install", &install);
    print_action("launch", &launch);
    crate::say!("harness (not run by upfit-cli): {}", cmd.join(" "));
    crate::say!("launch-test is a stub: it never installs, launches or kills anything. Run the harness yourself, then: upfit-cli verdict --name {spawn}");
    if a.auto_spawn || !a.game.dry_run {
        eprintln!("note: launch-test never runs the game or the harness; --auto-spawn / no --dry-run only change nothing");
    }
    Ok(0)
}

#[cfg(windows)]
pub fn verdict_text(s: &GameSettings, name: &str) -> String {
    let v = game::verdict(s, name);
    let mut t = format!("VERDICT: {}\n  game running {} | RPH running {} | our files streamed {}\n", v.verdict, v.game_running, v.rph_running, v.ours_streamed);
    for l in &v.open_bulk {
        t.push_str(&format!("  openBulk {l}\n"));
    }
    for c in &v.crash_hints {
        t.push_str(&format!("  crash hint: {c}\n"));
    }
    t.push_str(&format!("  last OpenIV.log line: {}\n", v.last_line));
    t
}

#[cfg(windows)]
pub fn verdict(a: VerdictArgs) -> Result<i32> {
    let s = a.game.settings();
    if crate::out::get().json {
        let v = game::verdict(&s, &a.name);
        crate::out::json(&serde_json::json!({"verdict": v.verdict, "game_running": v.game_running, "rph_running": v.rph_running, "ours_streamed": v.ours_streamed, "open_bulk": v.open_bulk, "crash_hints": v.crash_hints, "last_line": v.last_line, "installed": installed_json(&s)}));
        return Ok(0);
    }
    if !crate::out::get().quiet {
        print!("{}", verdict_text(&s, &a.name));
    }
    print_installed(&s);
    Ok(0)
}
