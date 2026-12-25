//! What the add-ons will do in a batch with a combined FiveM pack, before it runs.
//!
//! [`check`] reads the queued projects (never writes) and asks the core the same questions the
//! batch itself asks: `AddonBatch` for the pack's files and clashes, and each add-on's own
//! `export_pack` for "one file for the pack or one per car". It runs on a worker thread; the
//! window asks for it again when the list, a project on disk or the pack's name changes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Instant, SystemTime};

use upfit_addons::pack::PackCar;
use upfit_addons::{AddonBatch, AddonManager};
use upfit_export::batch::{self as ub, BatchHook, BatchInput, BatchInputKind};
use upfit_sdk::{Capability, Layout, PackInfo};

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub addon: String,
    pub name: String,
    /// One set of files for the whole pack; false = every car writes its own.
    pub combined: bool,
    /// Single-player files (`export_fleet`), one set for all cars, with or without a pack.
    pub single_player: bool,
    pub cars: Vec<String>,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Check {
    pub rows: Vec<Row>,
    /// (true = clash, text)
    pub findings: Vec<(bool, String)>,
    pub cars: usize,
    pub ms: u128,
}

type Key = (Vec<(PathBuf, Option<SystemTime>)>, String);

#[derive(Default)]
pub struct FleetUi {
    key: Option<Key>,
    looked: Option<Instant>,
    rx: Option<Receiver<Check>>,
    pub last: Option<Check>,
}

impl FleetUi {
    pub fn running(&self) -> bool {
        self.rx.is_some()
    }
}

fn scene_file(i: &BatchInput) -> PathBuf {
    if i.kind == BatchInputKind::Project { i.path.join(upfit_project::store::SCENE_FILE) } else { i.path.clone() }
}

/// Does the project hold data of an add-on? Only then the add-ons folder is touched (as in the CLI).
fn has_data(i: &BatchInput) -> bool {
    i.kind == BatchInputKind::Project && std::fs::read_to_string(scene_file(i)).is_ok_and(|t| t.contains(upfit_sdk::DATA_PROP_PREFIX))
}

/// The batch's add-on part for one run; None when no project has add-on data.
pub fn hook(root: &std::path::Path, inputs: &[BatchInput]) -> Result<Option<BatchHook>, String> {
    if !inputs.iter().any(has_data) {
        return Ok(None);
    }
    AddonManager::open(root).map(|m| Some(AddonBatch::hook(m))).map_err(|e| format!("add-ons folder {}: {e}", root.display()))
}

/// Two or more cars with the same value of `what`.
pub fn shared(values: &[(String, String)]) -> Vec<(String, Vec<String>)> {
    let mut by: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    for (car, v) in values.iter().filter(|x| !x.1.trim().is_empty()) {
        by.entry(v.trim().to_ascii_lowercase()).or_insert_with(|| (v.trim().to_string(), vec![])).1.push(car.clone());
    }
    by.into_values().filter(|(_, c)| c.len() > 1).collect()
}

pub fn check(root: &std::path::Path, inputs: &[BatchInput], pack: &str) -> Check {
    let t = Instant::now();
    let mut out = Check { cars: inputs.len(), ..Default::default() };
    let (mut names, mut games, mut cars) = (vec![], vec![], vec![]);
    for i in inputs {
        // with its folder: two projects may have the same file name
        let file = i.path.components().rev().take(2).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/");
        let name = match ub::resolve_name(i) {
            Ok(n) => n,
            Err(e) => {
                out.findings.push((true, format!("{file}: {e}")));
                continue;
            }
        };
        // the batch builds only the first of two cars with one name
        let again = names.iter().any(|(_, n): &(String, String)| n.eq_ignore_ascii_case(&name));
        names.push((file, name.clone()));
        if again || i.kind != BatchInputKind::Project {
            continue;
        }
        let Ok(d) = upfit_project::store::read_doc(&scene_file(i)) else { continue };
        let game = d.props.iter().find(|(k, _)| Some(k.as_str()) == upfit_meta::template::prop_key(upfit_meta::template::VEHICLES)).and_then(|(_, v)| upfit_meta::vehicles::VehiclesMeta::parse(v).ok()).and_then(|m| m.get(0, "gameName"));
        games.push((name.clone(), game.unwrap_or_default()));
        if d.props.iter().any(|(k, _)| k.starts_with(upfit_sdk::DATA_PROP_PREFIX)) {
            cars.push((name, upfit_project::store::load_scene(&i.path, &d, false).scene));
        }
    }
    for (n, files) in shared(&names) {
        out.findings.push((true, format!("Spawn name {n} is used by {}: only the first one is built. Give each car its own model name.", files.join(" and "))));
    }
    let same_game = shared(&games);
    for (g, c) in &same_game {
        out.findings.push((false, format!("gameName {g} is shared by {}: the game shows them under one name, and LVC cannot tell them apart.", c.join(", "))));
    }
    if !cars.is_empty() {
        let info = PackInfo { name: pack.to_string(), cars: names.iter().map(|n| n.1.clone()).collect() };
        match AddonManager::open(root) {
            Err(e) => out.findings.push((true, format!("add-ons folder: {e}"))),
            Ok(m) => {
                rows(&m, &info, &cars, &mut out);
                fleet_rows(&m, &info, &cars, &mut out);
                // the very code of the run
                let h = AddonBatch::hook(m);
                for (n, s) in &cars {
                    h.0.car(n, s);
                }
                let p = h.0.pack(pack, &info.cars);
                out.findings.extend(p.clashes.into_iter().map(|x| (true, x)));
                // the shared gameName is said above, once
                out.findings.extend(p.warnings.into_iter().filter(|w| same_game.is_empty() || !w.contains("gameName")).map(|x| (false, x)));
            }
        }
    }
    out.ms = t.elapsed().as_millis();
    out
}

fn rows(m: &AddonManager, info: &PackInfo, cars: &[(String, upfit_scene::Scene)], out: &mut Check) {
    for e in m.list().iter().filter(|e| !e.native && e.manifest.has(Capability::Export)) {
        let mine: Vec<_> = cars.iter().filter(|(_, s)| s.prop(&upfit_sdk::data_prop_key(e.id())).is_some() && m.is_enabled_for(e.id(), s)).collect();
        if mine.is_empty() {
            continue;
        }
        let mut row = Row { addon: e.id().into(), name: e.manifest.name.clone(), combined: false, single_player: false, cars: mine.iter().map(|c| c.0.clone()).collect(), files: vec![] };
        let Ok(a) = m.load(e.id()) else { continue };
        let data: Vec<_> = mine.iter().map(|c| a.data(&c.1)).collect();
        let list: Vec<PackCar<'_>> = mine
            .iter()
            .zip(&data)
            .map(|(c, data)| {
                let mut ctx = upfit_addons::context::build(&c.1);
                ctx.package.name = Some(c.0.clone());
                ctx.pack = Some(info.clone());
                PackCar { name: &c.0, ctx, data }
            })
            .collect();
        // a failing script is named by the batch code itself (its warnings)
        match a.export_pack(info, &list, Layout::Fivem) {
            Ok(Some(x)) => {
                row.combined = true;
                row.files = x.files.into_iter().map(|f| f.path).collect();
            }
            Ok(None) => row.files = list.iter().filter_map(|c| a.export_files_with(&c.ctx, c.data, Layout::Fivem).ok()).flatten().map(|f| f.path).collect(),
            Err(_) => {}
        }
        out.rows.push(row);
    }
}

/// Add-ons that write one set of single-player files for all cars, asked the way the
/// run asks them (only when more than one car is built).
fn fleet_rows(m: &AddonManager, info: &PackInfo, cars: &[(String, upfit_scene::Scene)], out: &mut Check) {
    let all: BTreeSet<String> = info.cars.iter().map(|c| c.to_ascii_lowercase()).collect();
    if all.len() < 2 {
        return;
    }
    let fleet = upfit_sdk::FleetInfo { cars: info.cars.clone() };
    for e in m.list().iter().filter(|e| !e.native && e.manifest.has(Capability::Export)) {
        let mine: Vec<_> = cars.iter().filter(|(_, s)| s.prop(&upfit_sdk::data_prop_key(e.id())).is_some() && m.is_enabled_for(e.id(), s)).collect();
        let Ok(a) = m.load(e.id()) else { continue };
        if mine.is_empty() {
            continue;
        }
        let data: Vec<_> = mine.iter().map(|c| a.data(&c.1)).collect();
        let list: Vec<PackCar<'_>> = mine
            .iter()
            .zip(&data)
            .map(|(c, data)| {
                let mut ctx = upfit_addons::context::build(&c.1);
                ctx.package.name = Some(c.0.clone());
                PackCar { name: &c.0, ctx, data }
            })
            .collect();
        match a.export_fleet(&fleet, &list, Layout::Lml) {
            Ok(Some(x)) if mine.iter().any(|c| c.0 == x.car) => {
                out.findings.extend(x.findings.iter().filter(|f| f.severity != upfit_sdk::Severity::Info).map(|f| (false, format!("{}: {}: {}", e.manifest.name, f.code, f.message))));
                out.rows.push(Row { addon: e.id().into(), name: e.manifest.name.clone(), combined: true, single_player: true, cars: mine.iter().map(|c| c.0.clone()).collect(), files: x.files.into_iter().map(|f| format!("{} (in the package of {})", f.path, x.car)).collect() });
            }
            Ok(None) => {}
            Ok(Some(x)) => out.findings.push((false, format!("{}: one set of files for all cars is not possible, every car gets its own: `{}` is no car of this export", e.manifest.name, x.car.escape_debug()))),
            Err(e2) => out.findings.push((false, format!("{}: one set of files for all cars is not possible, every car gets its own: {e2}", e.manifest.name))),
        }
    }
}

/// Per frame while the window shows the pack section: start a check when something changed.
pub fn tick(f: &mut FleetUi, ctx: &eframe::egui::Context, root: PathBuf, inputs: Vec<BatchInput>, pack: String) {
    if let Some(r) = f.rx.as_ref().and_then(|r| r.try_recv().ok()) {
        f.last = Some(r);
        f.rx = None;
    }
    if f.rx.is_some() || f.looked.is_some_and(|t| t.elapsed().as_millis() < 1000) {
        return;
    }
    f.looked = Some(Instant::now());
    let key = (inputs.iter().map(|i| (i.path.clone(), std::fs::metadata(scene_file(i)).and_then(|m| m.modified()).ok())).collect(), pack.clone());
    if f.key.as_ref() == Some(&key) {
        return;
    }
    f.key = Some(key);
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    let run = std::thread::Builder::new().name("upfit-fleet-check".into()).spawn(move || {
        let _ = tx.send(check(&root, &inputs, &pack));
        ctx.request_repaint();
    });
    f.rx = run.is_ok().then_some(rx);
}

/// One line for scripts.
pub fn dump(st: &crate::app::State) -> String {
    let f = &st.batch.fleet;
    let b = &st.batch;
    let c = f.last.clone().unwrap_or_default();
    let rows: Vec<String> = c.rows.iter().map(|r| format!("{} {} for {} [{}]", r.addon, if r.single_player { "one single-player set" } else if r.combined { "one set" } else { "per car" }, r.cars.join("+"), r.files.join(" "))).collect();
    let find: Vec<String> = c.findings.iter().map(|(e, t)| format!("{}: {t}", if *e { "clash" } else { "note" })).collect();
    let pack = b.report.as_ref().and_then(|r| r.fivem_pack.clone());
    format!(
        "fleetdump: checking {} cars {} | rows {} {:?} | findings {} {:?} | phase {:?} | pack {}",
        f.running(), c.cars, rows.len(), rows, find.len(), find, b.q.phase,
        pack.map(|p| format!("{} ok {} files {:?} clashes {:?} warnings {:?}", p.name, p.ok, p.addon_files, p.clashes, p.warnings)).unwrap_or("-".into())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_names_ignore_case_and_empty_ones() {
        let v: Vec<(String, String)> = [("a", "Police"), ("b", "police "), ("c", ""), ("d", ""), ("e", "fbi")].map(|(a, b)| (a.to_string(), b.to_string())).to_vec();
        assert_eq!(shared(&v), [("Police".to_string(), vec!["a".to_string(), "b".to_string()])]);
    }

    /// No project with add-on data: the add-ons folder is not even created.
    #[test]
    fn without_addon_data_nothing_is_opened() {
        let root = std::env::temp_dir().join(format!("upfit_fleet_{}", std::process::id()));
        let i = BatchInput { path: PathBuf::from("nowhere.z3d"), kind: BatchInputKind::Z3d, name: None };
        assert!(hook(&root, std::slice::from_ref(&i)).unwrap().is_none());
        let c = check(&root, &[i.clone(), i], "fleet");
        assert!(c.rows.is_empty() && c.findings.len() == 1 && c.findings[0].0, "{c:?}");
        assert!(!root.exists());
    }
}
