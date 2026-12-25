//! Batch re-export. Three projects incl. one broken -> 2 built + 1 failed, report
//! JSON schema, skip-unchanged second run does no work, `force` redoes, combined FiveM pack with
//! siren id clash detection, single-project batch output byte-identical to the single package
//! path. Uses samples/basevertex.z3d (gitignored; skipped when absent). Scratch only below
//! CARGO_TARGET_TMPDIR.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use upfit_export::batch::*;
use upfit_export::package::{build_package, PackageOptions};
use upfit_project::Project;
use upfit_scene::Scene;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn scratch(tag: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("batch_{tag}_{}_{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sample() -> Option<Scene> {
    let f = root().join("samples/basevertex.z3d");
    if !f.is_file() {
        eprintln!("skip: {} missing", f.display());
        return None;
    }
    let z = upfit_z3d::Z3dFile::read(&f).unwrap();
    let p = upfit_z3d::Project::load(&z);
    Some(upfit_z3d::project_to_scene(&z, &p))
}

fn siren_json(id: u32, bpm: u32) -> String {
    let s = upfit_meta::carcols::SirenSetting { id, name: format!("s{id}_{bpm}"), sequencer_bpm: bpm, ..Default::default() };
    serde_json::to_string(&s).unwrap()
}

/// A saved project named `<name>.upfit` whose metadata model is `name`.
fn project(dir: &Path, name: &str, scene: &Scene, siren: Option<String>) -> PathBuf {
    let path = dir.join(format!("{name}.upfit"));
    let mut p = Project::create(&path, scene.clone()).unwrap();
    p.ensure_metadata(name, 130).unwrap();
    if let Some(s) = siren {
        p.execute(upfit_project::Op::SetSceneProp { key: "upfit.carcols.sirens".into(), from: None, to: Some(s) }).unwrap();
    }
    p.save().unwrap();
    path
}

/// relative path -> bytes for every file below `dir` (parked/ and the stamp excluded).
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    fn rec(base: &Path, d: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            if rel.starts_with("parked") || rel == STAMP_FILE {
                continue;
            }
            if p.is_dir() {
                rec(base, &p, out);
            } else {
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    rec(dir, dir, &mut out);
    out
}

fn mtimes(dir: &Path) -> BTreeMap<String, std::time::SystemTime> {
    files(dir).keys().map(|k| (k.clone(), std::fs::metadata(dir.join(k)).unwrap().modified().unwrap())).collect()
}

#[test]
fn batch_three_projects_skip_force_and_report() {
    let Some(scene) = sample() else { return };
    let d = scratch("three");
    let inputs_dir = d.join("cars");
    std::fs::create_dir_all(&inputs_dir).unwrap();
    project(&inputs_dir, "bvone", &scene, Some(siren_json(0, 200)));
    project(&inputs_dir, "bvtwo", &scene, Some(siren_json(0, 240)));
    // deliberately broken: a project folder whose scene.json is garbage
    let broken = inputs_dir.join("broken.upfit");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("scene.json"), b"{ not json").unwrap();
    let inputs = collect_inputs(&[inputs_dir.clone()]).unwrap();
    assert_eq!(inputs.len(), 3);
    assert!(inputs.iter().all(|i| i.kind == BatchInputKind::Project));
    let out = d.join("out");
    let events = std::sync::Mutex::new(vec![]);
    let opts = BatchOptions { threads: 2, fivem_pack: Some("upfitpack".into()), ..BatchOptions::new(&out) };
    let rep = run_batch(&inputs, &opts, &|e| events.lock().unwrap().push(e.clone()));
    println!("{}", rep.table());
    let built: Vec<&BatchItemResult> = rep.items.iter().filter(|i| matches!(i.status, BatchStatus::Ok | BatchStatus::Warnings)).collect();
    assert_eq!(built.len(), 2, "{:#?}", rep.items);
    assert_eq!(rep.counts.failed, 1);
    let bad = rep.items.iter().find(|i| i.status == BatchStatus::Failed).unwrap();
    assert!(bad.input.ends_with("broken.upfit") && bad.reason.as_deref().unwrap().contains("scene.json"), "{bad:?}");
    for b in &built {
        assert_eq!(b.validator_errors, 0);
        assert!(b.total_bytes > 0 && b.files.iter().any(|f| f.0 == format!("stream/{}.yft", b.name)));
        assert!(b.out_dir.join("lml").join(&b.name).join("install.xml").is_file());
        assert!(b.out_dir.join("fivem").join(&b.name).join("fxmanifest.lua").is_file());
        assert!(b.out_dir.join(STAMP_FILE).is_file());
    }
    // progress: a Finished per item + Pack + Done
    let ev = events.lock().unwrap();
    assert_eq!(ev.iter().filter(|e| matches!(e, BatchProgress::Finished { .. })).count(), 3);
    assert!(matches!(ev.last(), Some(BatchProgress::Done { .. })));
    drop(ev);
    // report schema
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(out.join(REPORT_FILE)).unwrap()).unwrap();
    assert_eq!(v["format"], BATCH_REPORT_FORMAT);
    assert_eq!(v["exporter_version"], EXPORTER_VERSION);
    for k in ["started", "duration_ms", "out_root", "threads", "counts", "items"] {
        assert!(v.get(k).is_some(), "batch-report.json lacks {k}");
    }
    for it in v["items"].as_array().unwrap() {
        for k in ["input", "kind", "name", "status", "preflight", "validator_errors", "out_dir", "files", "total_bytes", "duration_ms", "hash", "warnings"] {
            assert!(it.get(k).is_some(), "item lacks {k}: {it}");
        }
        assert!(["ok", "warnings", "failed", "skipped"].contains(&it["status"].as_str().unwrap()));
    }
    assert_eq!(v["counts"]["failed"], 1);
    // combined pack: both cars, auto siren ids differ -> no clash
    let pack = rep.fivem_pack.as_ref().unwrap();
    assert!(pack.ok, "{:?}", pack.clashes);
    assert_eq!(pack.cars.len(), 2);
    let pv = std::fs::read_to_string(pack.dir.join("data/vehicles.meta")).unwrap();
    assert!(pv.contains("<modelName>bvone</modelName>") && pv.contains("<modelName>bvtwo</modelName>"));
    assert!(upfit_meta::vehicles::VehiclesMeta::parse(&pv).unwrap().model_names().len() == 2);
    let cc = std::fs::read_to_string(pack.dir.join("data/carcols.meta")).unwrap();
    assert_eq!(upfit_meta::carcols::CarcolsFile::parse(&cc).unwrap().sirens().unwrap().len(), 2);
    assert!(pack.dir.join("stream/bvone.yft").is_file() && pack.dir.join("stream/bvtwo_hi.yft").is_file());

    // second run: unchanged -> skipped, nothing rewritten
    let m1 = mtimes(&out.join("bvone"));
    let rep2 = run_batch(&inputs, &BatchOptions { threads: 2, ..BatchOptions::new(&out) }, &|_| {});
    assert_eq!(rep2.counts.skipped, 2, "{}", rep2.table());
    assert_eq!(rep2.counts.failed, 1);
    assert_eq!(mtimes(&out.join("bvone")), m1, "skip did no work");
    // force: rebuilt
    let rep3 = run_batch(&inputs, &BatchOptions { force: true, threads: 1, ..BatchOptions::new(&out) }, &|_| {});
    assert_eq!(rep3.counts.skipped, 0);
    assert_eq!(rep3.items.iter().filter(|i| matches!(i.status, BatchStatus::Ok | BatchStatus::Warnings)).count(), 2);
    assert!(out.join("bvone/parked").is_dir(), "earlier build parked, never deleted");
    // an edit invalidates the stamp of that project only
    let mut p = Project::open(inputs_dir.join("bvtwo.upfit")).unwrap();
    p.execute(upfit_project::Op::SetSceneProp { key: "upfit.meta.title".into(), from: None, to: Some("edited".into()) }).unwrap();
    p.save().unwrap();
    let rep4 = run_batch(&inputs, &BatchOptions::new(&out), &|_| {});
    let st = |n: &str| rep4.items.iter().find(|i| i.name == n).unwrap().status;
    assert_eq!(st("bvone"), BatchStatus::Skipped);
    assert_ne!(st("bvtwo"), BatchStatus::Skipped);
    assert_eq!(rep4.exit_class(), 3, "a failed item -> exit class 3");
}

#[test]
fn batch_fivem_pack_keeps_every_cars_names() {
    let Some(scene) = sample() else { return };
    let d = scratch("names");
    let car = |name: &str, display: &str| {
        let mut s = scene.clone();
        if !display.is_empty() {
            s.props.push((upfit_meta::template::PROP_DISPLAY_NAME.into(), display.into()));
        }
        BatchInput { path: project(&d, name, &s, None), kind: BatchInputKind::Project, name: None }
    };
    let inputs = [car("bnone", "First"), car("bntwo", "Second"), car("bnthree", "")];
    let rep = run_batch(&inputs, &BatchOptions { fivem_pack: Some("namepack".into()), ..BatchOptions::new(d.join("out")) }, &|_| {});
    let dir = rep.fivem_pack.unwrap().dir;
    assert!(std::fs::read_to_string(dir.join("vehicle_names_bnone.lua")).unwrap().contains("AddTextEntry('BNONE', 'First')"));
    assert!(std::fs::read_to_string(dir.join("vehicle_names_bntwo.lua")).unwrap().contains("AddTextEntry('BNTWO', 'Second')"));
    let fx = std::fs::read_to_string(dir.join("fxmanifest.lua")).unwrap();
    assert!(fx.ends_with("\nclient_script 'vehicle_names_bnone.lua'\nclient_script 'vehicle_names_bntwo.lua'\n"), "{fx}");
    assert!(!dir.join("vehicle_names_bnthree.lua").exists());
}

#[test]
fn batch_fivem_pack_detects_siren_id_clash() {
    let Some(scene) = sample() else { return };
    let d = scratch("clash");
    // both cars claim siren setting id 150 with different content
    let a = project(&d, "clasha", &scene, Some(siren_json(150, 200)));
    let b = project(&d, "clashb", &scene, Some(siren_json(150, 260)));
    let inputs: Vec<BatchInput> = [a, b].into_iter().map(|path| BatchInput { path, kind: BatchInputKind::Project, name: None }).collect();
    let rep = run_batch(&inputs, &BatchOptions { fivem_pack: Some("clashpack".into()), ..BatchOptions::new(d.join("out")) }, &|_| {});
    assert_eq!(rep.counts.failed, 0, "{}", rep.table());
    let pack = rep.fivem_pack.unwrap();
    assert!(!pack.ok);
    assert!(pack.clashes.iter().any(|c| c.contains("siren setting id 150") && c.contains("clasha") && c.contains("clashb")), "{:?}", pack.clashes);
    // the first definition is kept, the clashing one is not merged twice
    let cc = std::fs::read_to_string(pack.dir.join("data/carcols.meta")).unwrap();
    assert_eq!(cc.matches("<id value=\"150\"").count(), 1);
    // two inputs resolving to the same name: the second fails instead of overwriting
    let dup = vec![inputs[0].clone(), BatchInput { name: Some("clasha".into()), ..inputs[1].clone() }];
    let r = run_batch(&dup, &BatchOptions::new(d.join("out2")), &|_| {});
    assert_eq!(r.counts.failed, 1);
    assert!(r.items[1].reason.as_deref().unwrap().contains("already built"));
}

#[test]
fn batch_single_project_matches_single_package_path() {
    let Some(scene) = sample() else { return };
    let d = scratch("single");
    let path = project(&d, "bvsingle", &scene, Some(siren_json(0, 220)));
    // single path (what `upfit-cli package <project> --out X` does)
    let single = d.join("single");
    let proj = Project::open(&path).unwrap();
    let x = upfit_export::export_vehicle(proj.scene(), &upfit_export::ExportOptions { name: "bvsingle".into(), ..Default::default() }).unwrap();
    std::fs::create_dir_all(&single).unwrap();
    for (n, b) in &x.files {
        std::fs::write(single.join(n), b).unwrap();
    }
    let mut o = PackageOptions::new(&single, "bvsingle");
    o.out_dir = single.clone();
    o.apply_scene_props(&proj.scene().props);
    build_package(&o).unwrap();
    // batch
    let inputs = collect_inputs(&[path]).unwrap();
    let rep = run_batch(&inputs, &BatchOptions::new(d.join("batch")), &|_| {});
    assert_eq!(rep.items[0].name, "bvsingle");
    let a = files(&single);
    let b = files(&d.join("batch/bvsingle"));
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    for (k, v) in &a {
        assert!(v == &b[k], "{k} differs");
    }
    // a bare .z3d input builds too (name = file stem)
    let z = collect_inputs(&[root().join("samples/basevertex.z3d")]).unwrap();
    assert_eq!(z[0].kind, BatchInputKind::Z3d);
    let r = run_batch(&z, &BatchOptions::new(d.join("z3d")), &|_| {});
    assert_eq!(r.items[0].name, "basevertex");
    assert_ne!(r.items[0].status, BatchStatus::Failed, "{}", r.table());
    assert!(collect_inputs(&[d.join("nope")]).is_err());
}

/// Without the run-wide lock each project's own `upfit.meta.lock` decides, and an
/// older unlocked build of a locked project does not count as up to date.
#[cfg(feature = "export-lock")]
#[test]
fn batch_honours_each_projects_lock() {
    let Some(mut scene) = sample() else { return };
    let d = scratch("lock");
    let open = project(&d, "bvopen", &scene, None);
    scene.props.push(("upfit.meta.lock".into(), "1".into()));
    let own = project(&d, "bvlocked", &scene, None);
    let inputs = collect_inputs(&[open, own]).unwrap();
    let locked = |out: &Path, name: &str| {
        let y = upfit_rage::Yft::read(&std::fs::read(out.join(name).join("lml").join(name).join("stream").join(format!("{name}.yft"))).unwrap()).unwrap();
        matches!(upfit_rage::lock::find_upfit(&y.resource.system), upfit_rage::lock::Found::Record(_))
    };
    let status = |r: &BatchReport, n: &str| r.items.iter().find(|i| i.name == n).unwrap().status;
    let out = d.join("out");
    let mut opts = BatchOptions::new(&out);
    run_batch(&inputs, &opts, &|_| {});
    assert_eq!((locked(&out, "bvopen"), locked(&out, "bvlocked")), (false, true));
    let r = run_batch(&inputs, &opts, &|_| {});
    assert!(r.items.iter().all(|i| i.status == BatchStatus::Skipped));
    // lock all: only the project that was open is built again
    opts.lock = true;
    let r = run_batch(&inputs, &opts, &|_| {});
    assert_eq!(status(&r, "bvlocked"), BatchStatus::Skipped);
    assert_ne!(status(&r, "bvopen"), BatchStatus::Skipped);
    assert!(locked(&out, "bvopen"));
}
