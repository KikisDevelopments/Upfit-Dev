//! Add-on commands from the command line (`addon run`) and the shared findings list,
//! add-on checks included (`check`). Edits go through `Project::execute_scene_edit`, one undo
//! step per action, like every other command.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use clap::Args;
use serde_json::{json, Map, Value};
use upfit_addons::{AddonManager, DocView, LoadedAddon, Outcome};
use upfit_export::checks::{self, CheckContext, CheckFinding, CheckSettings, Severity as Sev};
use upfit_project::Project;
use upfit_scene::Scene;
use upfit_sdk::{Field, FieldKind, Severity};

use crate::axis_cmd::find_any_node;
use crate::out;

#[derive(Args)]
pub struct RunArgs {
    /// add-on id
    pub id: String,
    /// command id (`addon info <id>` lists them)
    pub command: String,
    /// project folder (.upfit); with --out also a .z3d or another model Upfit opens
    pub project: PathBuf,
    /// command argument NAME=VALUE (repeat); lists as JSON
    #[arg(long = "arg", value_name = "NAME=VALUE")]
    pub args: Vec<String>,
    /// node the command is run on, as from its right-click menu: name or #index
    #[arg(long)]
    pub node: Option<String>,
    /// selected node: name or #index (repeat)
    #[arg(long)]
    pub select: Vec<String>,
    /// save the result as this new project and leave the input alone (undo history starts fresh)
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// let an add-on that is not built in change the model, this time only
    #[arg(long)]
    pub allow_edit: bool,
    /// report what would change, write nothing
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args)]
pub struct CheckArgs {
    /// project folder, .z3d or another model Upfit opens (not needed with --list)
    #[arg(required_unless_present = "list")]
    pub input: Option<PathBuf>,
    /// add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)
    #[arg(long)]
    pub addons_dir: Option<PathBuf>,
    /// leave out the checks of add-ons
    #[arg(long)]
    pub no_addons: bool,
    /// apply the one-click fixes of this check id (project folders only) and save
    #[arg(long, value_name = "CHECK")]
    pub fix: Option<String>,
    /// let an add-on that is not built in change the model, this time only (with --fix)
    #[arg(long)]
    pub allow_edit: bool,
    /// list every check instead: id, on / off, level, title
    #[arg(long)]
    pub list: bool,
}

fn parse_arg(f: &Field, v: &str) -> Result<Value> {
    Ok(match &f.kind {
        FieldKind::Text { .. } | FieldKind::Enum { .. } | FieldKind::Color | FieldKind::Node { .. } => json!(v),
        FieldKind::Bool => json!(v.parse::<bool>().map_err(|_| anyhow!("--arg {}: want true or false", f.id))?),
        _ => serde_json::from_str(v).map_err(|_| anyhow!("--arg {}: `{v}` is not a {}", f.id, if matches!(f.kind, FieldKind::Extras | FieldKind::List { .. }) { "JSON list" } else { "number" }))?,
    })
}

fn sev(s: Severity) -> &'static str {
    match s {
        Severity::Info => "info",
        Severity::Warning => "warning",
        Severity::Error => "error",
    }
}

fn open_project(p: &Path) -> Result<Project> {
    if !crate::package_cmd::is_project(p) {
        bail!("{}: not an Upfit project folder (use --out to save a new one)", p.display());
    }
    Project::open(p).with_context(|| format!("opening project {}", p.display()))
}

/// One undo step in the project.
fn apply(p: &mut Project, o: &Outcome) -> Result<usize> {
    let depth = p.undo_depth();
    if let Some(e) = &o.edit {
        p.execute_scene_edit(e).with_context(|| format!("applying {}", e.label()))?;
    }
    Ok(p.undo_depth() - depth)
}

fn changes(s: &Scene, o: &Outcome) -> Value {
    let Some(e) = &o.edit else { return Value::Null };
    let c = e.changes(s);
    json!({"nodes_added": c.nodes_added.len(), "nodes_removed": c.nodes_removed.len(), "nodes_moved": c.nodes_moved.len(), "nodes_changed": c.nodes_changed.len(), "nodes_relinked": c.nodes_relinked.len(), "materials": c.materials.len(), "properties": c.scene_props})
}

pub fn addon_run(m: &AddonManager, a: &RunArgs) -> Result<i32> {
    let info = m.get(&a.id).with_context(|| format!("no add-on `{}`", a.id))?;
    if let Some(o) = a.out.as_ref().filter(|o| o.exists()) {
        bail!("{} already exists", o.display());
    }
    let mut project = match &a.out {
        Some(_) => None,
        None => Some(open_project(&a.project)?),
    };
    let scene = match &project {
        Some(p) => p.scene().clone(),
        None => crate::load_scene(&a.project)?,
    };
    if !m.is_enabled_for(&a.id, &scene) {
        bail!("the add-on `{}` is switched off (upfit-cli addon enable {})", a.id, a.id);
    }
    let mut x = m.load(&info.manifest.id)?;
    // the crate itself looks where Windows has the library's settings
    #[cfg(not(windows))]
    x.set_library_dir(Some(upfit_export::game::load_library_settings().library_dir));
    if a.allow_edit {
        x.set_edit_allowed(true);
    }
    let Some(cmd) = x.commands().iter().find(|c| c.id == a.command) else {
        bail!("`{}` has no command `{}` ({})", a.id, a.command, x.commands().iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(", "));
    };
    let mut args = Map::new();
    for kv in &a.args {
        let (k, v) = kv.split_once('=').ok_or_else(|| anyhow!("--arg {kv:?}: want NAME=VALUE"))?;
        let f = cmd.args.iter().find(|f| f.id == k).ok_or_else(|| anyhow!("`{}` has no argument `{k}`", a.command))?;
        args.insert(k.to_string(), parse_arg(f, v)?);
    }
    let node = a.node.as_deref().map(|n| find_any_node(&scene, n)).transpose()?;
    let selection = a.select.iter().map(|n| find_any_node(&scene, n)).collect::<Result<Vec<_>>>()?;
    let doc = DocView { scene: &scene, selection: &selection, hidden: &[] };
    let r = x.run_command(doc, &a.command, &Value::Object(args), node)?;

    let label = r.edit.as_ref().map(|e| e.label());
    let changed = changes(&scene, &r);
    let mut steps = 0;
    if !a.dry_run {
        if let Some(o) = &a.out {
            project = Some(Project::create(o, scene.clone()).with_context(|| format!("creating {}", o.display()))?);
        }
        if let Some(p) = project.as_mut() {
            steps = apply(p, &r)?;
            if steps > 0 {
                p.save().context("saving the project")?;
            }
        }
    }
    let saved = a.out.as_ref().unwrap_or(&a.project);
    out::json(&json!({
        "ok": true, "id": a.id, "command": a.command, "changed": r.edit.is_some(), "label": label, "dry_run": a.dry_run, "undo_steps": steps, "changes": changed,
        "select": r.select, "messages": r.messages.iter().map(|m| json!({"severity": sev(m.severity), "text": m.text})).collect::<Vec<_>>(),
        "opens": r.open, "project": saved, "log": x.logs(),
    }));
    for l in x.logs() {
        crate::say!("{l}");
    }
    for m in &r.messages {
        crate::say!("{}: {}", sev(m.severity), m.text);
    }
    match (&label, a.dry_run) {
        (None, _) => crate::say!("nothing changed"),
        (Some(l), true) => crate::say!("{l} - dry run, nothing written"),
        (Some(l), false) => crate::say!("{l} - one undo step, saved {}", saved.display()),
    }
    if !r.open.is_empty() {
        crate::say!("the command wants to open {} (panels show in the app only)", r.open.join(", "));
    }
    Ok(out::code(0, r.messages.iter().filter(|m| m.severity != Severity::Info).count()))
}

/// The list the app's Preflight shows: the scene checks, model health, then add-on checks.
fn collect(scene: &Scene, addons: &[LoadedAddon], set: &CheckSettings) -> (Vec<CheckFinding>, Vec<(String, String)>) {
    let mut all = checks::run_checks(scene, set);
    all.extend(set.apply(checks::from_health(&upfit_export::health::health_report(scene, &Default::default()))));
    let mut errors = vec![];
    for a in addons {
        match a.check_findings(DocView::new(scene)) {
            Ok(f) => all.extend(set.apply(f)),
            Err(e) => errors.push((a.id().to_string(), e.to_string())),
        }
    }
    (all, errors)
}

pub fn check(a: CheckArgs) -> Result<i32> {
    let mut project = match &a.input {
        Some(i) if a.fix.is_some() => Some(open_project(i).map_err(|_| anyhow!("{}: --fix needs a project folder", i.display()))?),
        _ => None,
    };
    let mut scene = match (&project, &a.input) {
        (Some(p), _) => p.scene().clone(),
        (None, Some(i)) => crate::load_scene(i)?,
        (None, None) => Scene::default(),
    };
    // like `kit`: reading the list never creates the add-ons root. Without one (a fresh
    // installation) the built-in add-ons check all the same
    let root = a.addons_dir.clone().unwrap_or_else(upfit_export::game::addons_dir);
    let (mut addons, mut errors) = (vec![], vec![]);
    if !a.no_addons {
        let m = AddonManager::open_read(&root).with_context(|| format!("add-ons root {}", root.display()))?;
        errors = m.sync_checks(&scene);
        for i in m.enabled_for(&scene).into_iter().filter(|i| i.manifest.has(upfit_sdk::Capability::Findings)) {
            if let Ok(mut x) = m.load(i.id()) {
                #[cfg(not(windows))]
                x.set_library_dir(Some(upfit_export::game::load_library_settings().library_dir));
                if a.allow_edit {
                    x.set_edit_allowed(true);
                }
                addons.push(x);
            }
        }
    }
    let set = CheckSettings::from_scene(&scene);
    if a.list {
        let rows: Vec<Value> = checks::registry()
            .iter()
            .map(|c| json!({"id": c.id, "title": c.title, "category": c.category, "on": set.enabled(c.id), "severity": set.severity(c.id, c.default_severity), "fix": c.one_click_fix, "source": c.source}))
            .collect();
        for c in checks::registry() {
            crate::say!("{:<34} {:<4} {:<8} {}", c.id, if set.enabled(c.id) { "on" } else { "off" }, format!("{:?}", set.severity(c.id, c.default_severity)).to_lowercase(), c.title);
        }
        out::json(&json!({"ok": true, "checks": rows}));
        return Ok(0);
    }

    let mut fixed: Vec<String> = vec![];
    if let (Some(id), Some(p)) = (&a.fix, project.as_mut()) {
        if checks::info(id).is_none_or(|c| !c.one_click_fix) {
            bail!("`{id}` is not a check with a one-click fix (see check --list)");
        }
        let edits_before = p.undo_depth();
        if let Some(x) = addons.iter().find(|x| id.strip_prefix(x.id()).is_some_and(|r| r.starts_with('/'))) {
            // a fix may solve several findings or none: look again after each one
            let mut last = usize::MAX;
            loop {
                let f: Vec<_> = x.findings(DocView::new(&scene))?.into_iter().filter(|f| x.check_id(&f.check) == *id).collect();
                let Some(fix) = f.iter().find_map(|f| f.fix.clone()).filter(|_| f.len() < last) else { break };
                last = f.len();
                let r = x.run_fix(DocView::new(&scene), &fix)?;
                if apply(p, &r)? == 0 {
                    break;
                }
                fixed.push(p.undo_label().unwrap_or_default());
                scene = p.scene().clone();
            }
        } else if let Some(f) = checks::fix_all(&scene, id, &CheckContext::default(), &set) {
            p.execute_scene_edit(&f.edit)?;
            fixed.push(f.label);
            scene = p.scene().clone();
        }
        if p.undo_depth() > edits_before {
            p.save().context("saving the project")?;
        }
        for l in &fixed {
            crate::say!("fixed: {l}");
        }
    }

    let (all, more) = collect(&scene, &addons, &set);
    errors.extend(more);
    let count = |s: Sev| all.iter().filter(|f| f.severity() == s).count();
    let (e, w, i) = (count(Sev::Severe), count(Sev::Warning), count(Sev::Info));
    for f in &all {
        crate::say!("{:<8} {}: {}", match f.severity() { Sev::Severe => "error", Sev::Warning => "warning", Sev::Info => "note" }, f.check, f.message());
        if !f.targets.nodes.is_empty() {
            crate::say!("         at {}", f.targets.nodes.iter().take(8).map(|n| format!("{} (#{})", n.name, n.node)).collect::<Vec<_>>().join(", "));
        }
    }
    for (id, m) in &errors {
        crate::say!("the checks of the add-on `{id}` did not run: {m}");
    }
    let budget = (!scene.nodes.is_empty()).then(|| upfit_export::bone_budget::bone_budget(&scene));
    if let Some(b) = &budget {
        crate::say!("{}", b.line());
    }
    crate::say!("{e} error(s), {w} warning(s), {i} note(s)");
    out::json(&json!({
        "bones": budget.map(|b| json!({"used": b.used, "cap": b.cap, "free": b.free(), "sirens": b.sirens, "siren_limit": b.limit.rows(), "more_sirens": b.more_sirens})),
        "ok": errors.is_empty(), "findings": all, "severe": e, "warnings": w, "infos": i, "fixed": fixed,
        "addon_errors": errors.iter().map(|(id, m)| json!({"id": id, "error": m})).collect::<Vec<_>>(),
    }));
    Ok(out::findings_code(e + w + errors.len()))
}
