//! `upfit-cli addon ...`: add-on manager + runtime from the command line.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::json;
use upfit_addons::{project_enable_edit, AddonInfo, AddonManager, InstallOptions, Status};
use upfit_sdk::{Layout, Severity};

#[derive(Args)]
pub struct AddonArgs {
    /// add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)
    #[arg(long, global = true)]
    pub addons_dir: Option<PathBuf>,
    #[command(subcommand)]
    pub cmd: AddonCmd,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum LayoutArg {
    Fivem,
    Lml,
    Both,
}

#[derive(Subcommand)]
pub enum AddonCmd {
    /// List built-in and installed add-ons (id, version, source, enabled, status)
    List,
    /// Manifest, files, forms, actions and importers of one add-on
    Info { id: String },
    /// Install from a folder or a .zip (manifest + API version checked, script loaded in the sandbox first)
    Install {
        path: PathBuf,
        /// replace an installed add-on with the same id (the old copy moves to <addons-dir>/parked/)
        #[arg(long)]
        replace: bool,
        /// with --replace: allow an older version
        #[arg(long)]
        allow_downgrade: bool,
    },
    /// Uninstall a user add-on: its folder moves to <addons-dir>/parked/, nothing is deleted
    Uninstall { id: String },
    /// Switch on for this user, or for one project with --project (one undo step)
    Enable {
        id: String,
        /// project folder: set the project's override instead of the user setting
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// Switch off for this user, or for one project with --project (one undo step)
    Disable {
        id: String,
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// Run an add-on's command on a project without the app and save it (one undo step). An
    /// add-on that is not built in may change the model only after you allowed it in the app or
    /// with --allow-edit
    Run(crate::tools_cmd::RunArgs),
    /// Run an add-on's exporter on a project / .z3d and write (or list) the files it returns
    RunExport {
        id: String,
        /// project folder or .z3d
        input: PathBuf,
        #[arg(long, value_enum, default_value_t = LayoutArg::Both)]
        layout: LayoutArg,
        /// write the files below <out>/<layout>/ (default: only list them)
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Let an installed add-on change models from now on (what the app asks when you switch it on)
    AllowEdit {
        id: String,
        /// take the permission back
        #[arg(long)]
        revoke: bool,
    },
    /// Let an installed add-on put scripts into the packages you build (`export.scripts`). Scripts
    /// run on the game or server that gets the package; without this they are left out
    AllowScripts {
        id: String,
        /// take the permission back
        #[arg(long)]
        revoke: bool,
    },
    /// Run an add-on's validators (form checks + script) on a project / .z3d
    Validate {
        id: String,
        input: PathBuf,
    },
    /// List an add-on's preview states (extras on/off, sirens lit) for a project / .z3d
    PreviewStates {
        id: String,
        input: PathBuf,
    },
    /// Print an add-on's data for a project (stored values + defaults)
    Data {
        id: String,
        input: PathBuf,
    },
    /// Run an importer on a file and store the result in the project (one undo step)
    Import {
        id: String,
        /// project folder
        project: PathBuf,
        /// file to import (its text is passed to the add-on)
        file: PathBuf,
        /// importer id (default: the add-on's first importer)
        #[arg(long)]
        importer: Option<String>,
    },
    /// Scaffold a new add-on folder from the hello-world example
    New {
        id: String,
        /// target folder (must not exist or be empty)
        dir: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
}

fn manager(a: &AddonArgs) -> Result<AddonManager> {
    let root = a.addons_dir.clone().unwrap_or_else(upfit_export::game::addons_dir);
    AddonManager::open(&root).with_context(|| format!("add-ons root {}", root.display()))
}

fn info_json(i: &AddonInfo) -> serde_json::Value {
    let (state, message) = match &i.status {
        Status::Ok => ("ok", String::new()),
        Status::Incompatible(m) => ("incompatible", m.clone()),
        Status::Broken(m) => ("broken", m.clone()),
    };
    json!({
        "id": i.manifest.id, "name": i.manifest.name, "version": i.manifest.version, "upfit_api": i.manifest.upfit_api,
        "source": i.source, "enabled": i.enabled, "status": state, "message": message, "dir": i.dir, "shadows_builtin": i.shadows_builtin,
        "capabilities": i.manifest.capabilities, "authors": i.manifest.authors, "licence": i.manifest.licence, "description": i.manifest.description,
    })
}

fn open_project(p: &Path) -> Result<upfit_project::Project> {
    if !crate::package_cmd::is_project(p) {
        bail!("{}: not an Upfit project folder", p.display());
    }
    upfit_project::Project::open(p).with_context(|| format!("opening project {}", p.display()))
}

pub fn run(a: AddonArgs) -> Result<i32> {
    match &a.cmd {
        AddonCmd::List => {
            let m = manager(&a)?;
            let list: Vec<_> = m.list().iter().map(info_json).collect();
            crate::out::json(&json!({"ok": true, "root": m.root(), "addons": list}));
            for i in m.list() {
                let st = match &i.status {
                    Status::Ok => "ok".to_string(),
                    Status::Incompatible(x) | Status::Broken(x) => x.clone(),
                };
                crate::say!("{:<16} {:<10} {:<8} {:<8} {}", i.manifest.id, i.manifest.version, format!("{:?}", i.source).to_lowercase(), if i.enabled { "enabled" } else { "disabled" }, st);
            }
            Ok(0)
        }
        AddonCmd::Info { id } => {
            let m = manager(&a)?;
            let i = m.get(id).with_context(|| format!("no add-on `{id}`"))?.clone();
            let files: Vec<String> = m.files(id).map(|f| f.keys().cloned().collect()).unwrap_or_default();
            let mut j = info_json(&i);
            match m.load(id) {
                Ok(x) => {
                    j["forms"] = serde_json::to_value(x.forms())?;
                    j["actions"] = serde_json::to_value(&x.spec().actions)?;
                    j["importers"] = serde_json::to_value(&x.spec().importers)?;
                    j["commands"] = serde_json::to_value(x.commands())?;
                    j["panels"] = serde_json::to_value(x.panels())?;
                    j["checks"] = serde_json::to_value(x.checks())?;
                    j["load_error"] = serde_json::Value::Null;
                }
                Err(e) => j["load_error"] = json!(e.to_string()),
            }
            j["needs_edit_consent"] = json!(m.needs_edit_consent(id));
            j["needs_script_consent"] = json!(m.needs_script_consent(id));
            j["files"] = json!(files);
            crate::out::json(&json!({"ok": true, "addon": j}));
            crate::say!("{} {} ({}) - {}", i.manifest.id, i.manifest.version, i.manifest.name, i.manifest.description);
            crate::say!("source {:?}, {}, api {}, capabilities {:?}", i.source, if i.enabled { "enabled" } else { "disabled" }, i.manifest.upfit_api, i.manifest.capabilities);
            for c in &i.manifest.capabilities {
                crate::say!("  {:<11} {}", c.name(), c.describe());
            }
            if m.needs_edit_consent(id) {
                crate::say!("  not allowed to change models yet: `addon allow-edit {id}`, or --allow-edit for one run");
            }
            if m.needs_script_consent(id) {
                crate::say!("  not allowed to put scripts into packages yet: `addon allow-scripts {id}`");
            }
            for c in j["commands"].as_array().into_iter().flatten() {
                crate::say!("command {}: {}", c["id"].as_str().unwrap_or(""), c["title"].as_str().unwrap_or(""));
            }
            crate::say!("files: {}", files.join(", "));
            if let Some(e) = j["load_error"].as_str() {
                crate::say!("load error: {e}");
            }
            Ok(0)
        }
        AddonCmd::Install { path, replace, allow_downgrade } => {
            let mut m = manager(&a)?;
            let i = m.install(path, InstallOptions { replace: *replace, allow_downgrade: *allow_downgrade })?;
            crate::out::json(&json!({"ok": true, "installed": info_json(&i)}));
            crate::say!("installed {} {} into {}", i.manifest.id, i.manifest.version, i.dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default());
            Ok(0)
        }
        AddonCmd::Uninstall { id } => {
            let mut m = manager(&a)?;
            let p = m.uninstall(id)?;
            crate::out::json(&json!({"ok": true, "parked": p}));
            crate::say!("{id} uninstalled. Its folder is now {}", p.display());
            Ok(0)
        }
        AddonCmd::Enable { id, project } | AddonCmd::Disable { id, project } => {
            let on = matches!(a.cmd, AddonCmd::Enable { .. });
            let mut m = manager(&a)?;
            if m.get(id).is_none() {
                bail!("no add-on `{id}`");
            }
            match project {
                Some(pdir) => {
                    let mut p = open_project(pdir)?;
                    let changed = match project_enable_edit(p.scene(), id, Some(on)) {
                        Some(e) => {
                            p.execute_scene_edit(&e)?;
                            p.save()?;
                            true
                        }
                        None => false,
                    };
                    crate::out::json(&json!({"ok": true, "id": id, "enabled": on, "scope": "project", "project": pdir, "changed": changed}));
                    crate::say!("{id} {} for project {}", if on { "enabled" } else { "disabled" }, pdir.display());
                }
                None => {
                    m.set_enabled(id, on)?;
                    crate::out::json(&json!({"ok": true, "id": id, "enabled": on, "scope": "user"}));
                    crate::say!("{id} {}", if on { "enabled" } else { "disabled" });
                }
            }
            Ok(0)
        }
        AddonCmd::Run(r) => crate::tools_cmd::addon_run(&manager(&a)?, r),
        AddonCmd::AllowEdit { id, revoke } => {
            let mut m = manager(&a)?;
            m.set_edit_consent(id, !revoke)?;
            crate::out::json(&json!({"ok": true, "id": id, "edit_allowed": m.edit_allowed(id)}));
            crate::say!("{id} {} change models", if m.edit_allowed(id) { "may" } else { "may not" });
            Ok(0)
        }
        AddonCmd::AllowScripts { id, revoke } => {
            let mut m = manager(&a)?;
            m.set_script_consent(id, !revoke)?;
            let may = m.may_ship_scripts(id);
            crate::out::json(&json!({"ok": true, "id": id, "scripts_allowed": may}));
            crate::say!("{id} {} put scripts into packages{}", if may { "may" } else { "may not" }, if !may && !revoke { ": its addon.toml does not ask for `export.scripts`" } else { "" });
            Ok(0)
        }
        AddonCmd::RunExport { id, input, layout, out } => {
            let m = manager(&a)?;
            let x = m.load(id)?;
            let scene = crate::load_scene(input)?;
            let layouts: &[Layout] = match layout {
                LayoutArg::Fivem => &[Layout::Fivem],
                LayoutArg::Lml => &[Layout::Lml],
                LayoutArg::Both => &[Layout::Lml, Layout::Fivem],
            };
            let mut files = vec![];
            for l in layouts {
                for f in x.export_files(&scene, *l)? {
                    if !upfit_export::package::contributed_path_ok(&f.path) {
                        bail!("add-on returned an unsafe path `{}`", f.path);
                    }
                    let lname = if *l == Layout::Lml { "lml" } else { "fivem" };
                    let written = match out {
                        Some(o) => {
                            let p = upfit_library::safe_path::contained_join(&o.join(lname), &f.path).map_err(anyhow::Error::msg)?;
                            std::fs::create_dir_all(p.parent().unwrap())?;
                            std::fs::write(&p, &f.contents)?;
                            Some(p)
                        }
                        None => None,
                    };
                    crate::say!("{lname}/{} ({} bytes){}", f.path, f.contents.len(), written.as_ref().map(|p| format!(" -> {}", p.display())).unwrap_or_default());
                    files.push(json!({"layout": lname, "path": f.path, "bytes": f.contents.len(), "contents": f.contents, "fxmanifest": f.fxmanifest, "written": written}));
                }
            }
            crate::out::json(&json!({"ok": true, "id": id, "files": files}));
            Ok(0)
        }
        AddonCmd::Validate { id, input } => {
            let m = manager(&a)?;
            let x = m.load(id)?;
            let scene = crate::load_scene(input)?;
            let f = x.validate(&scene)?;
            let errors = f.iter().filter(|x| x.severity == Severity::Error).count();
            let warnings = f.iter().filter(|x| x.severity == Severity::Warning).count();
            crate::out::json(&json!({"ok": errors == 0, "id": id, "errors": errors, "warnings": warnings, "findings": f}));
            for x in &f {
                crate::say!("{:?} {}: {}", x.severity, x.code, x.message);
            }
            crate::say!("{errors} error(s), {warnings} warning(s)");
            Ok(crate::out::code(errors, warnings))
        }
        AddonCmd::PreviewStates { id, input } => {
            let m = manager(&a)?;
            let x = m.load(id)?;
            let scene = crate::load_scene(input)?;
            let ps = x.preview_states(&scene)?;
            crate::out::json(&json!({"ok": true, "id": id, "states": ps}));
            for s in &ps {
                crate::say!("{:<14} {:<24} on {:?} off {:?} sirens {:?}", s.id, s.label, s.extras_on, s.extras_off, s.sirens_lit);
            }
            Ok(0)
        }
        AddonCmd::Data { id, input } => {
            let m = manager(&a)?;
            let x = m.load(id)?;
            let scene = crate::load_scene(input)?;
            let d = x.data(&scene);
            crate::out::json(&json!({"ok": true, "id": id, "stored": scene.prop(&upfit_sdk::data_prop_key(id)).is_some(), "data": d}));
            crate::say!("{}", serde_json::to_string_pretty(&d)?);
            Ok(0)
        }
        AddonCmd::Import { id, project, file, importer } => {
            let m = manager(&a)?;
            let x = m.load(id)?;
            let imp = match importer {
                Some(i) => i.clone(),
                None => x.spec().importers.first().map(|i| i.id.clone()).context("this add-on has no importer")?,
            };
            let text = upfit_addons::LoadedAddon::read_import(file).map_err(anyhow::Error::msg)?;
            let mut p = open_project(project)?;
            let d = x.import(&imp, &text, p.scene())?;
            let changed = x.commit_data(&mut p, &d)?;
            p.save()?;
            for l in x.logs() {
                crate::say!("{l}");
            }
            crate::out::json(&json!({"ok": true, "id": id, "importer": imp, "changed": changed, "data": d, "log": x.logs()}));
            crate::say!("imported {} into {} ({})", file.display(), project.display(), if changed { "1 undo step" } else { "no change" });
            Ok(0)
        }
        AddonCmd::New { id, dir, name } => {
            if !upfit_sdk::manifest::valid_id(id) {
                bail!("`{id}`: ids are 2-64 chars of a-z 0-9 _ - starting with a letter or digit");
            }
            if dir.exists() && std::fs::read_dir(dir)?.next().is_some() {
                bail!("{} exists and is not empty", dir.display());
            }
            std::fs::create_dir_all(dir)?;
            let name = name.clone().unwrap_or_else(|| id.clone());
            let toml = EXAMPLE_TOML.replace("id = \"hello\"", &format!("id = \"{id}\"")).replace("name = \"Hello example\"", &format!("name = {}", toml_str(&name))).replace("version = \"1.0.0\"", "version = \"0.1.0\"");
            // the example's author and description are not the new add-on's
            let toml: String = toml
                .lines()
                .map(|l| match l.split(' ').next() {
                    Some("authors") => "authors = []  # your name, e.g. [\"Me\"]\n".to_string(),
                    Some("description") => "description = \"\"  # one sentence: what it does\n".to_string(),
                    _ => format!("{l}\n"),
                })
                .collect();
            let files = [("addon.toml", toml), ("main.lua", EXAMPLE_LUA.to_string()), ("README.md", format!("# {name}\n\nUpfit add-on `{id}`, scaffolded from the hello example. See docs/addons.md.\n"))];
            for (n, t) in &files {
                std::fs::write(dir.join(n), t)?;
            }
            // must load cleanly
            upfit_addons::LoadedAddon::from_dir(dir, Default::default())?;
            crate::out::json(&json!({"ok": true, "id": id, "dir": dir, "files": files.iter().map(|f| f.0).collect::<Vec<_>>()}));
            crate::say!("created {} ({})", dir.display(), files.iter().map(|f| f.0).collect::<Vec<_>>().join(", "));
            Ok(0)
        }
    }
}

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

const EXAMPLE_TOML: &str = include_str!("../../../addons/_example/addon.toml");
const EXAMPLE_LUA: &str = include_str!("../../../addons/_example/main.lua");
