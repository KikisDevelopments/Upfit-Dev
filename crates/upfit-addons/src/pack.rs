//! Add-ons in a batch export: every car's own package gets its add-on files, as with
//! `upfit-cli package`, and a pack of several cars gets one combined set. An add-on with the hook
//! `export_pack` writes that set itself; for one without it the cars' own files are put side by
//! side, and two cars that want the same file are reported.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use upfit_export::batch::{BatchAddons, BatchHook, PackContribution, PackPart};
use upfit_export::package::PackageContributor;
use upfit_library::safe_path::same_file_key;
use upfit_scene::Scene;
use upfit_sdk::{Capability, FleetExport, FleetInfo, Layout, PackExport, PackInfo, Severity, VehicleContext};

use crate::error::Result;
use crate::manager::{AddonContributor, AddonManager};
use crate::runtime::{empty_seq, LoadedAddon};

/// `BatchOptions::addons` for one run: `BatchOptions { addons: Some(AddonBatch::hook(manager)), .. }`.
pub struct AddonBatch {
    manager: AddonManager,
    cars: Mutex<BTreeMap<String, Vec<Arc<AddonContributor>>>>,
    /// (add-on id, car) -> its part of the fleet's files
    fleet: Mutex<BTreeMap<(String, String), FleetShare>>,
}

impl AddonBatch {
    pub fn hook(manager: AddonManager) -> BatchHook {
        BatchHook(Arc::new(AddonBatch { manager, cars: Default::default(), fleet: Default::default() }))
    }
}

/// One car of a pack as `export_pack` gets it.
pub struct PackCar<'a> {
    /// Package (spawn) name.
    pub name: &'a str,
    pub ctx: VehicleContext,
    pub data: &'a Value,
}

impl LoadedAddon {
    /// The script's `export_pack(pack, cars, layout)`; None when it has no such hook.
    pub fn export_pack(&self, pack: &PackInfo, cars: &[PackCar<'_>], layout: Layout) -> Result<Option<PackExport>> {
        match self.for_several("export_pack", json!(pack), cars, layout)? {
            None => Ok(None),
            Some(v) if v.is_null() => Ok(Some(Default::default())),
            Some(v) => self.typed("export_pack", v).map(Some),
        }
    }

    /// The script's `export_fleet(fleet, cars, layout)`; None when it has no such hook
    /// or leaves every car its own files.
    pub fn export_fleet(&self, fleet: &FleetInfo, cars: &[PackCar<'_>], layout: Layout) -> Result<Option<FleetExport>> {
        match self.for_several("export_fleet", json!(fleet), cars, layout)?.filter(|v| !v.is_null()) {
            None => Ok(None),
            Some(v) => self.typed("export_fleet", v).map(Some),
        }
    }

    fn for_several(&self, hook: &str, first: Value, cars: &[PackCar<'_>], layout: Layout) -> Result<Option<Value>> {
        let cars: Vec<Value> = cars.iter().map(|c| json!({"name": c.name, "ctx": self.ctx_value(&c.ctx), "data": c.data})).collect();
        let Some(mut v) = self.call(hook, vec![first, json!(cars), json!(layout)])? else { return Ok(None) };
        if v.is_null() {
            return Ok(Some(v));
        }
        for k in ["files", "findings"] {
            if let Some(x) = v.get_mut(k) {
                *x = empty_seq(x.take());
            }
        }
        for f in v.get_mut("files").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(x) = f.get_mut("fxmanifest") {
                *x = empty_seq(x.take());
            }
        }
        Ok(Some(v))
    }
}

/// What `export_fleet` of one add-on decided for one car: these files instead of the car's own
/// single-player files.
#[derive(Clone, Default)]
pub(crate) struct FleetShare {
    pub files: Vec<(String, String)>,
    pub warnings: Vec<String>,
    /// The hook failed: the car keeps its own files.
    pub own: bool,
}

impl AddonBatch {
    /// Ask every add-on with the hook once, for all cars that have its data.
    fn fleet_shares(&self, all: &[String], cars: &BTreeMap<String, Vec<Arc<AddonContributor>>>) -> BTreeMap<(String, String), FleetShare> {
        let mut out = BTreeMap::new();
        let info = FleetInfo { cars: all.to_vec() };
        let having: Vec<(&String, &Arc<AddonContributor>)> = all.iter().flat_map(|n| cars.get(n).into_iter().flatten().map(move |c| (n, c))).collect();
        let ids: BTreeSet<&str> = having.iter().map(|c| c.1.id.as_str()).collect();
        for id in ids {
            let mine: Vec<_> = having.iter().filter(|c| c.1.id == id).collect();
            let Some(first) = &mine[0].1.addon else { continue };
            let a = first.lock().unwrap_or_else(|e| e.into_inner());
            if !a.manifest().has(Capability::Export) {
                continue;
            }
            let list: Vec<PackCar<'_>> = mine.iter().map(|(n, c)| PackCar { name: n, ctx: c.ctx_as(n), data: &c.data }).collect();
            let mut give = |car: &str, s: FleetShare| {
                out.insert((id.to_string(), car.to_string()), s);
            };
            let failed = |why: String| FleetShare { own: true, warnings: vec![format!("one set of files for all cars was not possible, every car has its own: {why}")], ..Default::default() };
            match a.export_fleet(&info, &list, Layout::Lml) {
                Ok(None) => {}
                Ok(Some(x)) if mine.iter().any(|(n, _)| **n == x.car) => {
                    for (n, _) in &mine {
                        give(n, FleetShare::default());
                    }
                    let warnings = x.findings.iter().filter(|f| f.severity != Severity::Info).map(|f| format!("{}: {}", f.code, f.message)).collect();
                    give(&x.car, FleetShare { files: x.files.into_iter().map(|f| (f.path, f.contents)).collect(), warnings, own: false });
                }
                Ok(Some(x)) => give(mine[0].0, failed(format!("`{}` is no car of this export with data of the add-on", x.car.escape_debug()))),
                Err(e) => give(mine[0].0, failed(e.to_string())),
            }
        }
        out
    }
}

impl BatchAddons for AddonBatch {
    fn wants_fleet(&self, props: &[(String, String)]) -> bool {
        let has_data = |id: &str| props.iter().any(|(k, _)| *k == upfit_sdk::data_prop_key(id));
        self.manager.list().iter().filter(|e| !e.native && e.manifest.has(Capability::Export) && has_data(e.id())).any(|e| self.manager.load(e.id()).is_ok_and(|a| a.has_function("export_fleet")))
    }

    fn fleet_car(&self, name: &str, scene: &Scene) {
        let c = self.manager.contributors(scene);
        self.cars.lock().unwrap().insert(name.to_string(), c);
    }

    fn fleet_ready(&self, cars: &[String]) {
        let shares = self.fleet_shares(cars, &self.cars.lock().unwrap());
        *self.fleet.lock().unwrap() = shares;
    }

    fn car(&self, name: &str, scene: &Scene) -> Vec<Arc<dyn PackageContributor>> {
        let c = self.manager.contributors(scene);
        let fleet = self.fleet.lock().unwrap();
        for c in &c {
            if let Some(s) = fleet.get(&(c.id.clone(), name.to_string())) {
                let _ = c.fleet.set(s.clone());
            }
        }
        drop(fleet);
        self.cars.lock().unwrap().insert(name.to_string(), c.clone());
        c.into_iter().map(|c| c as Arc<dyn PackageContributor>).collect()
    }

    fn fingerprint(&self, name: &str) -> String {
        let cars = self.cars.lock().unwrap();
        let hash = |id: &str| upfit_project::BlobHash::of(format!("{:?}", self.manager.files(id).unwrap_or_default()).as_bytes()).hex();
        cars.get(name).into_iter().flatten().map(|c| format!("{}:{}{}", c.id, hash(&c.id), if c.scripts { "+scripts" } else { "" }) + &c.fleet.get().map(|s| format!("+fleet{}", upfit_project::BlobHash::of(format!("{:?}{:?}{}", s.files, s.warnings, s.own).as_bytes()).hex())).unwrap_or_default()).collect::<Vec<_>>().join(",")
    }

    fn pack(&self, pack: &str, cars: &[String]) -> PackContribution {
        let known = self.cars.lock().unwrap();
        let info = PackInfo { name: pack.into(), cars: cars.to_vec() };
        let mut out = PackContribution::default();
        let mut lines = BTreeSet::new();
        // path as Windows sees it -> (who, contents)
        let mut written: BTreeMap<String, (String, String)> = BTreeMap::new();
        let having: Vec<(&String, &Arc<AddonContributor>)> = cars.iter().flat_map(|n| known.get(n).into_iter().flatten().map(move |c| (n, c))).collect();
        let ids: BTreeSet<&str> = having.iter().map(|c| c.1.id.as_str()).collect();
        for id in ids {
            let mine: Vec<_> = having.iter().filter(|c| c.1.id == id).collect();
            let Some(first) = &mine[0].1.addon else {
                out.warnings.push(format!("add-on {id} failed: {}", mine[0].1.error.clone().unwrap_or_default()));
                continue;
            };
            let a = first.lock().unwrap_or_else(|e| e.into_inner());
            if !a.manifest().has(Capability::Export) {
                continue;
            }
            let in_pack = |name: &str, c: &AddonContributor| VehicleContext { pack: Some(info.clone()), ..c.ctx_as(name) };
            let list: Vec<PackCar<'_>> = mine.iter().map(|(n, c)| PackCar { name: n, ctx: in_pack(n, c), data: &c.data }).collect();
            let mut files: Vec<(String, String, String, Vec<String>)> = vec![];
            match a.export_pack(&info, &list, Layout::Fivem) {
                Err(e) => out.warnings.push(format!("add-on {id} failed: {e}")),
                Ok(Some(x)) => {
                    for f in x.findings.into_iter().filter(|f| f.severity != Severity::Info) {
                        let to = if f.severity == Severity::Error { &mut out.clashes } else { &mut out.warnings };
                        to.push(format!("add-on {id}: {}: {}", f.code, f.message));
                    }
                    files.extend(x.files.into_iter().map(|f| (id.to_string(), f.path, f.contents, f.fxmanifest)));
                }
                Ok(None) => {
                    for c in &list {
                        match a.export_files_with(&c.ctx, c.data, Layout::Fivem) {
                            Ok(f) => files.extend(f.into_iter().map(|f| (c.name.to_string(), f.path, f.contents, f.fxmanifest))),
                            Err(e) => out.warnings.push(format!("add-on {id} failed for {}: {e}", c.name)),
                        }
                    }
                }
            }
            // files and lines keep their owner: the script permission is per add-on
            let mut part = PackPart { addon: id.to_string(), scripts_allowed: mine[0].1.scripts, ..Default::default() };
            for (who, path, text, fx) in files {
                match written.get(&same_file_key(&path)) {
                    Some((_, t)) if *t == text => {}
                    Some((other, _)) => {
                        out.clashes.push(format!("add-on {id}: {other} and {who} both write {path}; only the file of {other} is in the pack"));
                        continue;
                    }
                    None => {
                        written.insert(same_file_key(&path), (who, text.clone()));
                        part.files.push((path, text.into_bytes()));
                    }
                }
                part.fxmanifest_lines.extend(fx.into_iter().filter(|l| lines.insert((part.scripts_allowed, l.clone()))));
            }
            out.parts.push(part);
        }
        out
    }
}
