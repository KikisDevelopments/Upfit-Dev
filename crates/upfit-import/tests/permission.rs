//! Import permission: every way a `.yft` becomes a scene refuses a locked file
//! before building geometry, unreadable lock information is refused as "unverified", damaged
//! files are "malformed", and registered checks take part.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use upfit_import::permission::{PermissionCheck, PermissionFile, PermissionVerdict};
use upfit_import::*;
use upfit_rage::Resource;

struct TmpDir(PathBuf);
impl TmpDir {
    fn new(tag: &str) -> TmpDir {
        let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("permission_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        TmpDir(d)
    }
    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[path = "../../upfit-limits/support/samples.rs"]
mod samples;

const ZMOD: &str = "crates/upfit-rage/tests/fixtures/zmod_lock";
/// A real ZModeler export of a simple shape (only the maintainers have them).
fn fixture(n: &str) -> Option<Vec<u8>> {
    samples::repo_file(&format!("{ZMOD}/{n}")).map(|p| std::fs::read(p).unwrap())
}
/// A car made of a box, written by Upfit, open.
fn open_car() -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../upfit-rage/tests/fixtures/box_car/poccar.yft")).unwrap()
}
fn patched(bytes: &[u8], at: usize, xor: u8) -> Vec<u8> {
    let mut r = Resource::from_bytes(bytes).unwrap();
    r.system[at] ^= xor;
    r.to_bytes()
}
fn import(p: &Path) -> Result<(upfit_scene::Scene, ImportReport)> {
    import_to_scene(&[p.to_path_buf()], &ImportOptions::default())
}

/// The error kind and the probe agree.
fn refused(p: &Path, kind: RefusalKind) {
    let e = import(p).err().unwrap_or_else(|| panic!("{} was imported", p.display()));
    let ok = match kind {
        RefusalKind::Protected => matches!(e, ImportError::Protected { .. }),
        RefusalKind::Unverified => matches!(e, ImportError::Unverified { .. }),
        RefusalKind::Malformed => matches!(e, ImportError::Malformed { .. }),
        RefusalKind::Unsupported => matches!(e, ImportError::Refused { .. }),
    };
    assert!(ok, "{}: {e:?}", p.display());
    let pr = probe(p);
    assert_eq!(pr.refusal_kind, Some(kind), "{}: {pr:?}", p.display());
    assert!(pr.refusal.is_some_and(|r| !r.is_empty()));
}

#[test]
fn fixtures_through_every_entry_point() {
    let Some(dir) = samples::repo_file(ZMOD) else { return };
    let csv = std::fs::read_to_string(dir.join("manifest.csv")).unwrap();
    let (mut locked, mut open) = (0, 0);
    for l in csv.lines().skip(1) {
        let (name, rest) = l.split_once(',').unwrap();
        let p = dir.join(name);
        let v = check_import_permission(&std::fs::read(&p).unwrap());
        if rest.starts_with("locked") {
            assert!(matches!(v, ImportPermission::Protected { .. }), "{name}: {v:?}");
            refused(&p, RefusalKind::Protected);
            locked += 1;
        } else {
            assert_eq!(v, ImportPermission::Allowed, "{name}");
            assert_eq!(probe(&p).refusal, None, "{name}");
            // these are single primitives; whatever the importer thinks of them, it is not a lock
            match import(&p) {
                Ok((s, _)) => assert!(!s.meshes.is_empty(), "{name}"),
                Err(e) => assert!(matches!(e, ImportError::Refused { .. }), "{name}: {e:?}"),
            }
            open += 1;
        }
    }
    assert_eq!((locked, open), (9, 9));
}

#[test]
fn unreadable_lock_information_is_refused() {
    let d = TmpDir::new("tamper");
    for (i, f) in ["cone_locked_1.yft", "cone_unlocked_1.yft"].iter().enumerate() {
        let Some(f) = fixture(f) else { return };
        for (k, (at, x)) in [(0x14A + 8 + 5, 0x40u8), (0x14A + 6, 0x80), (0x14A, 0x10)].into_iter().enumerate() {
            let p = d.file(&format!("t{i}{k}.yft"), &patched(&f, at, x));
            refused(&p, RefusalKind::Unverified);
        }
    }
}

#[test]
fn empty_and_truncated_files_are_malformed() {
    let d = TmpDir::new("short");
    let good = open_car();
    let mut cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty.yft", vec![]),
        ("three.yft", good[..3].to_vec()),
        ("eight.yft", good[..8].to_vec()),
        ("fifteen.yft", good[..15].to_vec()),
        ("header_only.yft", good[..16].to_vec()),
        ("some_data.yft", good[..200].to_vec()),
        ("half.yft", good[..good.len() / 2].to_vec()),
    ];
    if let Some(locked) = fixture("cone_locked_1.yft") {
        cases.push(("half_locked.yft", locked[..locked.len() / 2].to_vec()));
    }
    // the container is whole, the model in it is not: damaged, not "maybe locked"
    let mut r = Resource::from_bytes(&good).unwrap();
    r.system[0x30..0x38].fill(0x77);
    cases.push(("bad_pointer.yft", r.to_bytes()));
    for (n, b) in cases {
        assert!(matches!(check_import_permission(&b), ImportPermission::Malformed { .. }), "{n}: {:?}", check_import_permission(&b));
        refused(&d.file(n, &b), RefusalKind::Malformed);
    }
    // foreign data under a .yft name is not "allowed" either
    assert!(matches!(check_import_permission(b"v 0 0 0\nv 1 0 0\nv 0 1 0\n"), ImportPermission::Malformed { .. }));
}

#[test]
fn no_vanilla_vehicle_is_refused() {
    let Some(dir) = samples::repo_file("docs/dev/reports/raw/vanilla/all/rsc") else { return };
    let files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "yft")).collect();
    let bad: Vec<_> = files.iter().filter(|p| !check_import_permission(&std::fs::read(p).unwrap()).is_allowed()).collect();
    eprintln!("vanilla: {} files, {} refused", files.len(), bad.len());
    assert!(bad.is_empty(), "{bad:?}");
}

/// A check that reacts to one marker only, so it cannot disturb the other tests here.
struct Marker(&'static str, &'static [u8], PermissionVerdict);
impl PermissionCheck for Marker {
    fn id(&self) -> &str {
        self.0
    }
    fn check(&self, f: &PermissionFile<'_>) -> PermissionVerdict {
        if !f.inflated.ends_with(self.1) {
            return PermissionVerdict::NoOpinion;
        }
        if self.1 == b"PANIC!" {
            panic!("on purpose");
        }
        self.2.clone()
    }
}

#[test]
fn registered_checks_take_part() {
    let d = TmpDir::new("hook");
    let with = |name: &str, base: &[u8], tail: &[u8]| {
        let mut r = Resource::from_bytes(base).unwrap();
        let n = r.system.len();
        r.system[n - tail.len()..].copy_from_slice(tail);
        d.file(name, &r.to_bytes())
    };
    let restrict = |m: &str| PermissionVerdict::RestrictedByAuthor { message: m.into(), author: Some("Ann".into()) };
    register_permission_check(Arc::new(Marker("a", b"STOP-A", restrict("old"))));
    register_permission_check(Arc::new(Marker("a", b"STOP-A", restrict("Ann says no."))));
    register_permission_check(Arc::new(Marker("b", b"ODD--B", PermissionVerdict::Unknown { reason: "odd".into() })));
    register_permission_check(Arc::new(Marker("c", b"PANIC!", PermissionVerdict::Allowed)));
    register_permission_check(Arc::new(Marker("d", b"OPEN-D", PermissionVerdict::Allowed)));

    let open = open_car();
    let a = with("a.yft", &open, b"STOP-A");
    match import(&a) {
        Err(ImportError::Protected { message, author, .. }) => assert_eq!((message.as_str(), author.as_deref()), ("Ann says no.", Some("Ann"))),
        r => panic!("{:?}", r.err()),
    }
    refused(&with("b.yft", &open, b"ODD--B"), RefusalKind::Unverified);
    refused(&with("c.yft", &open, b"PANIC!"), RefusalKind::Unverified);
    // an add-on's "allowed" does not lift the built-in refusal
    if let Some(locked) = fixture("cone_locked_1.yft") {
        refused(&with("d.yft", &locked, b"OPEN-D"), RefusalKind::Protected);
        refused(&with("e.yft", &locked, b"------"), RefusalKind::Protected);
    }
    // built-in checks cannot be unregistered
    assert!(!unregister_permission_check("zmodeler-lock") && !unregister_permission_check("upfit-lock"));
    assert!(unregister_permission_check("a") && !unregister_permission_check("a"));
    assert_eq!(probe(&a).refusal, None);
}

/// Export of the sample car with and without a lock, back through the importer.
#[cfg(feature = "export-lock")]
#[test]
fn locked_export_is_refused_and_unlocked_is_not() {
    let Some(z3d) = samples::file("car.z3d") else { return };
    let z = upfit_z3d::Z3dFile::read(&z3d).unwrap();
    let mut scene = upfit_z3d::project_to_scene(&z, &upfit_z3d::Project::load(&z));
    scene.props.push(("upfit.meta.author".into(), "Jane Doe".into()));
    let export = |lock: bool| upfit_export::export_vehicle(&scene, &upfit_export::ExportOptions { name: "car".into(), lock, ..Default::default() }).unwrap().files;
    let (open, locked) = (export(false), export(true));
    let get = |fs: &[(String, Vec<u8>)], n: &str| fs.iter().find(|f| f.0 == n).unwrap().1.clone();
    let d = TmpDir::new("export");

    let o = d.0.join("open");
    let l = d.0.join("locked");
    // base open + _hi locked: the import must not go on with half the model
    let m = d.0.join("mixed");
    for p in [&o, &l, &m] {
        std::fs::create_dir_all(p).unwrap();
    }
    for f in ["car.yft", "car_hi.yft"] {
        std::fs::write(o.join(f), get(&open, f)).unwrap();
        std::fs::write(l.join(f), get(&locked, f)).unwrap();
    }
    std::fs::write(m.join("car.yft"), get(&open, "car.yft")).unwrap();
    std::fs::write(m.join("car_hi.yft"), get(&locked, "car_hi.yft")).unwrap();

    let (s, _) = import(&o.join("car.yft")).unwrap();
    assert!(!s.meshes.is_empty());
    assert_eq!(probe(&o.join("car.yft")).refusal, None);
    for p in [l.join("car.yft"), l.join("car_hi.yft"), m.join("car.yft"), m.join("car_hi.yft")] {
        refused(&p, RefusalKind::Protected);
    }
    match import(&l.join("car.yft")) {
        Err(ImportError::Protected { author, message, .. }) => assert!(author.as_deref() == Some("Jane Doe") && message.contains("Jane Doe")),
        _ => unreachable!(),
    }
    // merging into a project: refused, nothing added
    let mut p = upfit_project::Project::create(d.0.join("p.upfit"), upfit_scene::Scene::default()).unwrap();
    let r = import_into_project(&mut p, &[l.join("car.yft")], &ImportOptions::default(), &IntoProject::default());
    assert!(matches!(r, Err(ImportError::Protected { .. })));
    assert_eq!(p.scene().nodes.len(), 0);
    // without Upfit's record the file still reads as locked, by the mark ZModeler looks for
    let zm_only = {
        let mut r = Resource::from_bytes(&get(&locked, "car.yft")).unwrap();
        let upfit_rage::lock::Found::Record(u) = upfit_rage::lock::find_upfit(&r.system) else { panic!() };
        r.system[u.offset..u.offset + 4].fill(0);
        r.to_bytes()
    };
    assert!(matches!(check_import_permission(&zm_only), ImportPermission::Protected { message, author: None } if message.contains("in ZModeler")));
}
