//! Locked exports: every `.yft` carries Upfit's record and the lock ZModeler looks for, the model is the
//! same, and a file that cannot be locked is an error. Package and batch options. The parts on the sample car and on game files
//! skip without them; the small test car is in the repository.
#![cfg(feature = "export-lock")]

use std::path::{Path, PathBuf};

use upfit_export::batch::{run_batch, BatchInput, BatchInputKind, BatchOptions, BatchStatus};
use upfit_export::package::{build_package, PackageOptions};
use upfit_export::{export_vehicle, ExportOptions};
use upfit_lockmark::{Evidence, LockState};
use upfit_rage::lock::{find_upfit, Found, LockInfo, UpfitRecord};
use upfit_rage::validate::{summary, validate_paths};
use upfit_rage::Yft;

struct TmpDir(PathBuf);
impl TmpDir {
    fn new(tag: &str) -> TmpDir {
        let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("lock_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        TmpDir(d)
    }
}
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[path = "../../upfit-limits/support/samples.rs"]
mod samples;

fn sample() -> Option<PathBuf> {
    samples::file("car.z3d")
}
fn records(bytes: &[u8]) -> (Found<UpfitRecord>, LockState) {
    let d = upfit_rage::Resource::from_bytes(bytes).unwrap().decompressed();
    (find_upfit(&d), upfit_lockmark::detect(bytes))
}
/// Both marks or none. The second one is read from the file itself, without Upfit's record.
fn is_locked(bytes: &[u8]) -> bool {
    match records(bytes) {
        (Found::Record(r), LockState::Locked { evidence }) if r.locked => {
            assert!(matches!(evidence[..], [Evidence::Flag { .. }, Evidence::ZeroedCounts { .. }]), "{evidence:?}");
            true
        }
        (Found::None, LockState::NotLocked) => false,
        r => panic!("only one of the two marks: {r:?}"),
    }
}
/// Blocks as (kind, bytes), sorted, without what a lock changes: addresses, the page table and the two counts of a geometry.
fn contents(y: &Yft) -> Vec<(&'static str, Vec<u8>)> {
    let g = y.block_graph().unwrap();
    let mut v: Vec<_> = g
        .blocks
        .iter()
        .filter(|b| b.kind != "pages info")
        .map(|b| {
            let (seg, o) = y.resource.resolve(b.addr).unwrap();
            let mut d = seg[o..o + b.len as usize].to_vec();
            for p in b.ptrs.iter().map(|p| *p as usize).filter(|p| p + 8 <= b.len as usize) {
                d[p..p + 8].fill(0);
            }
            if b.kind == "Geometry" {
                d[0x5C..0x62].fill(0);
            }
            (b.kind, d)
        })
        .collect();
    v.sort();
    v
}
/// Seal one file and compare it with the same file written open.
fn seals(y: &Yft, what: &str) -> Result<(), String> {
    let info = LockInfo { author: Some("Test UP".into()), time: 5 };
    let Ok(plain) = y.write() else { return Ok(()) };
    let locked = upfit_export::lock::seal(y, &info).map_err(|e| e.to_string())?;
    assert!(is_locked(&locked), "{what}");
    let (l, p) = (Yft::read(&locked).unwrap(), Yft::read(&plain).unwrap());
    assert!(matches!(records(&locked).0, Found::Record(r) if r.author.as_deref() == Some("Test UP") && r.time == 5), "{what}");
    assert!(contents(&l) == contents(&p), "{what}: content differs");
    let kind = upfit_rage::validate::YftKind::from_file_name(what);
    let sum = |y: &Yft| summary(&upfit_rage::validate::validate_yft(y, kind));
    assert_eq!(sum(&l), sum(&p), "{what}");
    Ok(())
}
fn write_all(dir: &Path, files: &[(String, Vec<u8>)]) -> Vec<PathBuf> {
    std::fs::create_dir_all(dir).unwrap();
    files
        .iter()
        .map(|(n, b)| {
            std::fs::write(dir.join(n), b).unwrap();
            dir.join(n)
        })
        .collect()
}

fn test_car(f: &str) -> Yft {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../upfit-rage/tests/fixtures/box_car").join(f);
    Yft::read(&std::fs::read(p).unwrap()).unwrap()
}

#[test]
fn test_car_locks() {
    for f in ["poccar.yft", "poccar_hi.yft"] {
        seals(&test_car(f), f).unwrap();
    }
}

/// A file the lock cannot be put on: no bytes come back, and the message says so.
#[test]
fn a_file_that_cannot_be_locked_is_an_error() {
    let y = test_car("poccar.yft");
    let g = y.block_graph().unwrap();
    let mut res = y.resource.clone();
    let at = g.blocks.iter().find(|b| b.kind == "Geometry").map(|b| res.resolve(b.addr).unwrap().1).unwrap();
    res.system[at + 0x5C..at + 0x62].fill(0);
    let y = Yft::from_resource(res).unwrap();
    assert!(y.write().is_ok(), "open, it can be written");
    let e = upfit_export::lock::seal(&y, &LockInfo::default()).unwrap_err().to_string();
    eprintln!("{e}");
    assert!(e.contains("could not be locked") && e.contains("No locked file was written"), "{e}");
}

/// Every kind of page layout the game's own cars lead to.
#[test]
fn game_cars_lock() {
    let Some(dir) = samples::repo_file("docs/dev/reports/raw/vanilla/all/rsc") else { return };
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "yft")).collect();
    files.sort();
    let step = if std::env::var_os("UPFIT_ALL_FILES").is_some() { 1 } else { files.len() / 40 + 1 };
    let some: Vec<_> = files.iter().step_by(step).collect();
    let one = |p: &PathBuf| {
        let n = p.file_name().unwrap().to_string_lossy().into_owned();
        seals(&Yft::read(&std::fs::read(p).unwrap()).unwrap(), &n).err()
    };
    let bad: Vec<String> = std::thread::scope(|t| {
        let jobs: Vec<_> = some.chunks(some.len().div_ceil(8)).map(|c| t.spawn(move || c.iter().filter_map(|p| one(p)).collect::<Vec<_>>())).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
    });
    eprintln!("game files: {} of {} cannot be locked", bad.len(), some.len());
    bad.iter().for_each(|b| eprintln!("  {b}"));
    assert!(some.len() > 20 && bad.is_empty(), "{bad:?}");
}

#[test]
fn locked_sample_car() {
    let Some(z3d) = sample() else { return };
    let z = upfit_z3d::Z3dFile::read(&z3d).unwrap();
    let scene = upfit_z3d::project_to_scene(&z, &upfit_z3d::Project::load(&z));
    let ex = |lock: bool, author: Option<&str>| {
        export_vehicle(&scene, &ExportOptions { name: "car".into(), lock, lock_author: author.map(str::to_string), ..Default::default() }).unwrap().files
    };
    let plain = ex(false, None);
    // the author alone, without the lock, changes nothing
    assert_eq!(plain, ex(false, Some("Nobody")));
    let locked = ex(true, Some("Jane Doe"));
    let mut yfts = 0;
    for ((n, a), (m, b)) in plain.iter().zip(&locked) {
        assert_eq!(n, m);
        if !n.ends_with(".yft") {
            assert_eq!(a, b, "{n}: only .yft files carry the lock");
            continue;
        }
        yfts += 1;
        assert!(!is_locked(a) && is_locked(b), "{n}");
        let (y, p) = (Yft::read(b).unwrap(), Yft::read(a).unwrap());
        let Found::Record(u) = find_upfit(&y.resource.system) else { panic!() };
        assert_eq!(u.author.as_deref(), Some("Jane Doe"));
        let len = upfit_rage::lock::upfit_record(&LockInfo { author: u.author.clone(), time: u.time }).len();
        // page flags describe the segment
        assert_eq!(y.header.system_flags.size() as usize, y.resource.system.len());
        assert_eq!(y.resource.graphics.len(), 0);
        // no block of the model touches the Upfit record or the block of the other lock
        let LockState::Locked { evidence } = upfit_lockmark::detect(b) else { panic!() };
        let Evidence::Flag { block_offset } = evidence[0] else { panic!() };
        let base = upfit_rage::rsc::SYSTEM_BASE as usize;
        for s in &y.block_graph().unwrap().blocks {
            let (o, e) = (s.addr as usize - base, s.end() as usize - base);
            assert!((e <= block_offset || o >= block_offset + 14) && (e <= u.offset || o >= u.offset + len), "{n}: {} at {o:#x}", s.kind);
        }
        assert!(contents(&y) == contents(&p), "{n}: the model is not the same");
        // measurements do not fall for the hidden counts
        let slots = |b: &[u8]| upfit_export::health::measure::measure_yft(b, n).unwrap().slots;
        assert_eq!(slots(a), slots(b), "{n}");
        eprintln!("{n}: system {:#x} -> {:#x}, Upfit record at {:#x}", p.resource.system.len(), y.resource.system.len(), u.offset);
    }
    assert_eq!(yfts, 2);

    // the validator says the same about both, without errors
    let d = TmpDir::new("export");
    let counts = |sub: &str, fs: &[(String, Vec<u8>)]| {
        let r = validate_paths(&write_all(&d.0.join(sub), fs)).unwrap();
        r.iter().map(|r| summary(&r.findings)).collect::<Vec<_>>()
    };
    let (a, b) = (counts("plain", &plain), counts("locked", &locked));
    eprintln!("validator (errors, warnings, infos): plain {a:?} locked {b:?}");
    assert_eq!(a, b);
    assert!(b.iter().all(|c| c.0 == 0));

    // package: locks what the export folder has open, leaves the folder alone
    let stream = |o: &PackageOptions, f: &str| std::fs::read(o.out_dir.join("lml/car/stream").join(f)).unwrap();
    let mut o = PackageOptions::new(d.0.join("plain"), "car");
    build_package(&o).unwrap();
    assert_eq!(stream(&o, "car.yft"), plain[0].1, "no lock: a plain copy");
    o.lock = true;
    let rep = build_package(&o).unwrap();
    assert_eq!(rep.preflight.0, 0);
    for f in ["car.yft", "car_hi.yft"] {
        assert!(is_locked(&stream(&o, f)), "{f}");
        assert!(matches!(records(&stream(&o, f)).0, Found::Record(r) if r.author.is_none()), "the default package author is not an author");
        assert_eq!(stream(&o, f), std::fs::read(o.out_dir.join("fivem/car/stream").join(f)).unwrap());
    }
    assert_eq!(std::fs::read(d.0.join("plain/car.yft")).unwrap(), plain[0].1);
    // files that are locked already are shipped as they are
    let mut o = PackageOptions::new(d.0.join("locked"), "car");
    o.lock = true;
    o.author = "Somebody Else".into();
    build_package(&o).unwrap();
    assert_eq!(stream(&o, "car.yft"), locked[0].1);
    // so is a file locked in ZModeler, with a note
    let Some(fx) = samples::repo_file("crates/upfit-rage/tests/fixtures/zmod_lock/cone_locked_1.yft") else { return };
    let fx = std::fs::read(fx).unwrap();
    std::fs::write(d.0.join("plain/car_hi.yft"), &fx).unwrap();
    let mut o = PackageOptions::new(d.0.join("plain"), "car");
    o.lock = true;
    let rep = build_package(&o).unwrap();
    assert_eq!(stream(&o, "car_hi.yft"), fx);
    assert!(rep.warnings.iter().any(|w| w.contains("already locked in ZModeler")), "{:?}", rep.warnings);
}

#[test]
fn batch_lock_rebuilds_and_locks() {
    let Some(z3d) = sample() else { return };
    let d = TmpDir::new("batch");
    let inputs = [BatchInput { path: z3d, kind: BatchInputKind::Z3d, name: Some("bcar".into()) }];
    let run = |lock: bool| run_batch(&inputs, &BatchOptions { lock, threads: 1, ..BatchOptions::new(&d.0) }, &|_| {}).items.remove(0).status;
    let file = || std::fs::read(d.0.join("bcar/lml/bcar/stream/bcar.yft")).unwrap();
    assert_ne!(run(false), BatchStatus::Failed);
    assert!(!is_locked(&file()));
    assert_eq!(run(false), BatchStatus::Skipped);
    // switching the lock on is a change
    assert!(!matches!(run(true), BatchStatus::Failed | BatchStatus::Skipped));
    assert!(is_locked(&file()));
    assert_eq!(run(true), BatchStatus::Skipped);
}
