//! Cars in archives. All packs are built here from the box car of the repository.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use upfit_import::pack::{explain, import_from_pack, is_pack, Encryption, Pack, PackError};
use upfit_import::{detect, import_to_scene, FormatKind, ImportError, ImportOptions, ImportReport, Progress};
use upfit_rpf::{ArchiveWriter, Content, Existing, Store};
use upfit_scene::Scene;

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("pack_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn car(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../upfit-rage/tests/fixtures/box_car").join(name)).unwrap()
}
fn textures(name: &str) -> Vec<u8> {
    use upfit_rage::{Texture, TextureFormat, Ytd};
    Ytd::from_textures(vec![Texture::new(name, TextureFormat::DXT1, 4, 4, 1, vec![0x5A; 8]).unwrap()]).unwrap().write().unwrap()
}
fn vehicles(cars: &[(&str, &str)]) -> Vec<u8> {
    let items: String = cars.iter().map(|(m, t)| format!("<Item><modelName>{m}</modelName><txdName>{t}</txdName><handlingId>{m}</handlingId></Item>")).collect();
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CVehicleModelInfo__InitDataList><InitDatas>{items}</InitDatas><txdRelationships/></CVehicleModelInfo__InitDataList>").into_bytes()
}
fn handling(cars: &[(&str, &str)]) -> Vec<u8> {
    let items: String = cars.iter().map(|(m, mass)| format!("<Item type=\"CHandlingData\"><handlingName>{m}</handlingName><fMass value=\"{mass}\"/></Item>")).collect();
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CHandlingDataMgr><HandlingData>{items}</HandlingData></CHandlingDataMgr>").into_bytes()
}
fn write(at: &Path, files: &[(&str, Vec<u8>)]) -> PathBuf {
    let mut w = ArchiveWriter::new();
    for (p, b) in files {
        w.add(p, Content::Bytes(b.clone()), Store::Auto).unwrap();
    }
    w.write_to(at, Existing::Replace).unwrap();
    at.to_path_buf()
}
fn open(p: &Path) -> Pack {
    Pack::open(p, None, &Progress::none()).unwrap().unwrap()
}
fn import(pack: &Pack, name: &str) -> upfit_import::Result<(Scene, ImportReport)> {
    import_from_pack(pack, pack.car(name).unwrap(), &[], &ImportOptions::default(), &Progress::none())
}
fn prop<'a>(s: &'a Scene, key: &str) -> &'a str {
    s.props.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v)
}

/// The same car as loose files and in a pack: the same scene.
#[test]
fn a_car_in_a_pack_is_the_loose_car() {
    let t = Tmp::new("same");
    let files = [
        ("poccar.yft", car("poccar.yft")),
        ("poccar_hi.yft", car("poccar_hi.yft")),
        ("poccar.ytd", textures("sign")),
        ("vehicles.meta", vehicles(&[("poccar", "poccar")])),
        ("handling.meta", handling(&[("poccar", "1234.0")])),
    ];
    for (n, b) in &files {
        std::fs::write(t.0.join(n), b).unwrap();
    }
    let (loose, lr) = import_to_scene(&[t.0.join("poccar.yft")], &ImportOptions::default()).unwrap();
    let inside: Vec<(String, Vec<u8>)> = files.iter().map(|(n, b)| (if n.ends_with(".meta") { format!("data/{n}") } else { format!("x64/vehicles.rpf/{n}") }, b.clone())).collect();
    let p = write(&t.0.join("dlc.rpf"), &inside.iter().map(|(n, b)| (n.as_str(), b.clone())).collect::<Vec<_>>());
    let pack = open(&p);
    assert_eq!(pack.cars().len(), 1);
    assert!(pack.cars()[0].notes.is_empty());
    let (packed, pr) = import(&pack, "POCCAR").unwrap();
    assert_eq!(serde_json::to_value(&loose.nodes).unwrap(), serde_json::to_value(&packed.nodes).unwrap());
    assert_eq!(serde_json::to_value(&loose.meshes).unwrap(), serde_json::to_value(&packed.meshes).unwrap());
    assert_eq!(loose.textures.iter().map(|t| &t.name).collect::<Vec<_>>(), packed.textures.iter().map(|t| &t.name).collect::<Vec<_>>());
    assert_eq!((loose.name.as_str(), &loose.props), (packed.name.as_str(), &packed.props));
    assert!(prop(&packed, "upfit.meta.handling").contains("1234.0"), "{:?}", packed.props);
    assert_eq!((pr.counts, pr.format), (lr.counts, Some(FormatKind::Yft)));
    assert!(pr.files[0].ends_with("dlc.rpf/x64/vehicles.rpf/poccar.yft"), "{:?}", pr.files);
}

#[test]
fn several_cars_and_their_textures() {
    let t = Tmp::new("several");
    let p = write(
        &t.0.join("cars.bin"),
        &[
            ("x64/vehicles.rpf/alpha.yft", car("poccar.yft")),
            ("x64/vehicles.rpf/alpha_hi.yft", car("poccar_hi.yft")),
            ("x64/vehicles.rpf/alpha.ytd", textures("wrong")),
            ("x64/vehicles.rpf/shared.ytd", textures("right")),
            ("x64/vehicles.rpf/shared+hi.ytd", textures("right_large")),
            ("x64/vehicles.rpf/beta.yft", car("poccar.yft")),
            ("x64/vehicles.rpf/gamma.yft", car("poccar.yft")),
            ("x64/vehicles.rpf/gamma.ytd", textures("own")),
            ("data/vehicles.meta", vehicles(&[("ALPHA", "Shared"), ("gamma", "police")])),
            ("data/handling.meta", handling(&[("alpha", "1.0"), ("gamma", "2.0")])),
        ],
    );
    // by content: the name says nothing
    assert!(is_pack(&p) && detect(&p) == FormatKind::Rpf);
    let pack = open(&p);
    let list: Vec<_> = pack.cars().iter().map(|c| (c.name.as_str(), c.files.hi.is_some(), c.files.ytd.is_some())).collect();
    assert_eq!(list, [("alpha", true, true), ("beta", false, false), ("gamma", false, true)]);
    let (a, rep) = import(&pack, "alpha").unwrap();
    let names: Vec<_> = a.textures.iter().map(|t| t.name.as_str()).collect();
    assert!(names.contains(&"right") && names.contains(&"right_large") && !names.contains(&"wrong"), "txdName decides: {names:?}");
    assert!(rep.notes.iter().any(|n| n == "textures: Shared.ytd, as the car's vehicles.meta says"), "{:?}", rep.notes);
    let own = prop(&a, "upfit.meta.handling");
    assert!(own.contains("alpha") && !own.contains("gamma"), "only this car's entries: {own}");
    assert!(pack.car("gamma").unwrap().notes[0].contains("names police.ytd, which is not in the pack; gamma.ytd is used instead"));
    // left out by the user; and without a hi or a texture
    let c = pack.car("alpha").unwrap();
    let (few, _) = import_from_pack(&pack, c, &c.paths()[..1], &ImportOptions::default(), &Progress::none()).unwrap();
    assert!(few.textures.is_empty());
    assert!(import(&pack, "beta").is_ok());
    // a loose file added by the user
    std::fs::write(t.0.join("extra.ytd"), textures("extra")).unwrap();
    let (more, _) = import_from_pack(&pack, c, &[c.files.yft.clone(), t.0.join("extra.ytd")], &ImportOptions::default(), &Progress::none()).unwrap();
    assert_eq!(more.textures[0].name, "extra");
    // the loose route does not guess which car is meant
    assert!(matches!(import_to_scene(&[p], &ImportOptions::default()), Err(ImportError::Refused { .. })));
}

#[test]
fn packs_without_a_car() {
    let t = Tmp::new("none");
    let p = write(&t.0.join("map.rpf"), &[("a.xml", b"<a/>".to_vec()), ("b.xml", b"<b/>".to_vec()), ("c.ytd", textures("c")), ("readme", b"x".to_vec())]);
    let pack = open(&p);
    assert!(pack.cars().is_empty());
    assert_eq!(pack.no_car(), "There is no car in map.rpf. It holds 4 files: 2 .xml, 1 .ytd, 1 without an ending.");
    assert_eq!(open(&write(&t.0.join("empty.rpf"), &[])).no_car(), "There is no car in empty.rpf. The pack is empty.");
    // the archive with the cars is encrypted, the one around it is not
    let mut inner = std::fs::read(&p).unwrap();
    inner[12..16].copy_from_slice(&0x0FEF_FFFFu32.to_le_bytes());
    let outer = open(&write(&t.0.join("dlc.rpf"), &[("x64/vehicles.rpf", inner)]));
    assert!(outer.closed_inside(Encryption::Ng) && !outer.closed_inside(Encryption::Aes));
    assert!(outer.no_car().ends_with("An archive inside is encrypted and was not opened: x64/vehicles.rpf."), "{}", outer.no_car());
}

#[test]
fn archives_that_do_not_open() {
    let t = Tmp::new("closed");
    let good = std::fs::read(write(&t.0.join("good.rpf"), &[("x64/vehicles.rpf/a.yft", car("poccar.yft"))])).unwrap();
    let tell = |b: &[u8]| {
        let p = t.0.join("dlc.rpf");
        std::fs::write(&p, b).unwrap();
        let e = Pack::open(&p, None, &Progress::none()).unwrap_err();
        explain(&p, &e)
    };
    let marked = |m: u32| {
        let mut b = good.clone();
        b[12..16].copy_from_slice(&m.to_le_bytes());
        b
    };
    assert_eq!(tell(&marked(0x0FEF_FFFF)), "dlc.rpf is encrypted the way the game's own archives are (NG). Upfit cannot open the game's own archives.");
    assert_eq!(tell(&marked(0x0FFF_FFF9)), "dlc.rpf is encrypted (AES). Upfit can only open it with the key from your own copy of the game.");
    assert_eq!(tell(b"just text, and not a short one"), "dlc.rpf is not a GTA V archive.");
    assert!(tell(&good[..40]).starts_with("dlc.rpf is damaged or was not downloaded completely: "));
    // cut off in the model: the pack opens, the car does not
    let p = t.0.join("cut.rpf");
    std::fs::write(&p, &good[..good.len() - 1024]).unwrap();
    let pack = open(&p);
    assert!(pack.cars().is_empty() || pack.refusal(&pack.cars()[0]).is_some());
    for (e, start) in [(PackError::WrongKey, "dlc.rpf did not open with the key from your GTA5.exe."), (PackError::KeyNotFound, "Upfit did not find the key in this GTA5.exe.")] {
        assert!(explain(&t.0.join("dlc.rpf"), &e).starts_with(start));
    }
}

/// The lock belongs to the file, wherever the file is: the same refusal in a pack as beside it.
#[cfg(feature = "export-lock")]
#[test]
fn a_locked_car_is_refused_in_a_pack() {
    let t = Tmp::new("locked");
    let info = upfit_rage::lock::LockInfo::now(Some("Someone"));
    let seal = |n: &str| upfit_export::lock::seal(&upfit_rage::Yft::read(&car(n)).unwrap(), &info).unwrap();
    for (tag, base, hi) in [("model", seal("poccar.yft"), car("poccar_hi.yft")), ("hi", car("poccar.yft"), seal("poccar_hi.yft"))] {
        let d = t.0.join(tag);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.yft"), &base).unwrap();
        std::fs::write(d.join("a_hi.yft"), &hi).unwrap();
        let loose = import_to_scene(&[d.join("a.yft")], &ImportOptions::default()).unwrap_err();
        let pack = open(&write(&d.join("dlc.rpf"), &[("x64/vehicles.rpf/a.yft", base), ("x64/vehicles.rpf/a_hi.yft", hi)]));
        let said = |e: &ImportError| match e {
            ImportError::Protected { message, author, .. } => (message.clone(), author.clone()),
            e => panic!("{tag}: {e}"),
        };
        let want = said(&loose);
        assert_eq!(want.1.as_deref(), Some("Someone"));
        assert_eq!(said(&pack.refusal(&pack.cars()[0]).unwrap()), want, "{tag}: before");
        assert_eq!(said(&import(&pack, "a").unwrap_err()), want, "{tag}: while importing");
    }
}

/// A check of an add-on is asked as well.
#[test]
fn registered_checks_see_cars_in_packs() {
    use upfit_import::permission::{PermissionCheck, PermissionFile, PermissionVerdict};
    static ON: AtomicBool = AtomicBool::new(false);
    struct Never;
    impl PermissionCheck for Never {
        fn id(&self) -> &str {
            "pack-test"
        }
        fn check(&self, f: &PermissionFile<'_>) -> PermissionVerdict {
            // only the file of this test: other tests run at the same time
            if ON.load(Ordering::Relaxed) && f.bytes.ends_with(b"for the pack test") {
                return PermissionVerdict::RestrictedByAuthor { message: "No.".into(), author: None };
            }
            PermissionVerdict::NoOpinion
        }
    }
    let t = Tmp::new("addon");
    let marked = [car("poccar.yft"), b"for the pack test".to_vec()].concat();
    let pack = open(&write(&t.0.join("dlc.rpf"), &[("a.yft", marked)]));
    assert!(import(&pack, "a").is_ok());
    upfit_import::register_permission_check(std::sync::Arc::new(Never));
    ON.store(true, Ordering::Relaxed);
    let r = import(&pack, "a");
    upfit_import::unregister_permission_check("pack-test");
    assert!(matches!(r, Err(ImportError::Protected { .. })), "{r:?}");
}

/// A small archive can hold data files of any size: huge ones are left out, and so is what goes past the total.
#[test]
fn huge_data_files_are_left_out() {
    let t = Tmp::new("huge");
    let padded = |mib: usize| {
        let mut b = vehicles(&[("a", "other")]);
        b.resize(mib << 20, b' ');
        b
    };
    let ytd_with = |files: Vec<(&str, Vec<u8>)>| {
        let mut all = vec![("x64/a.yft", car("poccar.yft")), ("x64/a.ytd", textures("a")), ("x64/other.ytd", textures("other"))];
        all.extend(files);
        open(&write(&t.0.join("dlc.rpf"), &all)).cars()[0].files.ytd.clone().unwrap()
    };
    assert!(ytd_with(vec![("data/vehicles.meta", padded(1))]).ends_with("x64/other.ytd"), "a normal one counts");
    assert!(ytd_with(vec![("data/vehicles.meta", padded(33))]).ends_with("x64/a.ytd"), "too large");
    // nine of 30 MiB, one per car: eight fit into the total, whatever the order
    let mut all = vec![("x64/other.ytd".to_string(), textures("other"))];
    for i in 0..9 {
        let mut meta = vehicles(&[(&format!("c{i}"), "other")]);
        meta.resize(30 << 20, b' ');
        all.extend([(format!("x64/c{i}.yft"), car("poccar.yft")), (format!("data/{i}/vehicles.meta"), meta)]);
    }
    let pack = open(&write(&t.0.join("dlc.rpf"), &all.iter().map(|(n, b)| (n.as_str(), b.clone())).collect::<Vec<_>>()));
    assert_eq!(pack.cars().iter().filter(|c| c.files.ytd.is_some()).count(), 8, "past the total");
}

#[test]
fn cancel() {
    let t = Tmp::new("cancel");
    let p = write(&t.0.join("dlc.rpf"), &[("a.yft", car("poccar.yft"))]);
    let stop = AtomicBool::new(true);
    let progress = Progress { report: &|_, _| {}, cancel: Some(&stop) };
    assert!(Pack::open(&p, None, &progress).unwrap().is_none());
    let pack = open(&p);
    assert!(matches!(import_from_pack(&pack, &pack.cars()[0], &[], &ImportOptions::default(), &progress), Err(ImportError::Cancelled)));
}
