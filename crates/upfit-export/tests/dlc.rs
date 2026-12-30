//! The add-on pack made of a finished package, read back with the importer.

use std::path::{Path, PathBuf};

use upfit_export::dlc::{build, content_xml, setup2_xml, target, Existing};
use upfit_import::pack::{import_from_pack, Pack};
use upfit_import::{ImportOptions, Progress};

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("dlc_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A package folder with the box car in it.
fn package(t: &Tmp) -> PathBuf {
    let lml = t.0.join("lml/poccar");
    std::fs::create_dir_all(lml.join("stream")).unwrap();
    std::fs::create_dir_all(lml.join("data")).unwrap();
    let car = Path::new(env!("CARGO_MANIFEST_DIR")).join("../upfit-rage/tests/fixtures/box_car");
    for f in ["poccar.yft", "poccar_hi.yft"] {
        std::fs::copy(car.join(f), lml.join("stream").join(f)).unwrap();
    }
    std::fs::copy(car.join("poccar.yft"), lml.join("stream/part.yft")).unwrap();
    let vehicles = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CVehicleModelInfo__InitDataList><InitDatas><Item><modelName>poccar</modelName><txdName>poccar</txdName><handlingId>POCCAR</handlingId></Item></InitDatas></CVehicleModelInfo__InitDataList>";
    for (f, text) in [("vehicles.meta", vehicles), ("carcols.meta", "<CVehicleModelInfoVarGlobal/>"), ("extra.meta", "<x/>")] {
        std::fs::write(lml.join("data").join(f), text).unwrap();
    }
    for f in ["install.xml", "README.md", "CREDITS.txt", ".upfit_package.json", "from_addon.lua"] {
        std::fs::write(lml.join(f), "x").unwrap();
    }
    lml
}

#[test]
fn a_package_becomes_a_pack() {
    let t = Tmp::new("build");
    let lml = package(&t);
    let done = build(&lml, &t.0, "poccar", &["part.yft".into()], Existing::Refuse).unwrap();
    assert_eq!(done.path, t.0.join("dlc/poccar/dlcpacks/poccar/dlc.rpf"));
    let a = upfit_rpf::Archive::open(&done.path).unwrap();
    let mut files: Vec<&str> = a.entries().iter().filter(|e| e.is_file()).map(|e| e.path.as_str()).collect();
    files.sort();
    assert_eq!(
        files,
        [
            "content.xml",
            "data/carcols.meta",
            "data/vehicles.meta",
            "setup2.xml",
            "x64/vehiclemods/poccar_mods.rpf",
            "x64/vehiclemods/poccar_mods.rpf/part.yft",
            "x64/vehicles.rpf",
            "x64/vehicles.rpf/poccar.yft",
            "x64/vehicles.rpf/poccar_hi.yft"
        ]
    );
    let text = |p: &str| String::from_utf8(a.read(a.find(p).unwrap()).unwrap()).unwrap();
    let content = text("content.xml");
    // every file that is listed is in the pack, and every one is switched on
    let names = |tag: &str| content.split(&format!("<{tag}>dlc_poccar:/")).skip(1).map(|s| s.split('<').next().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names("filename"), ["data/vehicles.meta", "data/carcols.meta", "%PLATFORM%/vehicles.rpf", "%PLATFORM%/vehiclemods/poccar_mods.rpf"]);
    assert_eq!(names("filename"), names("Item"));
    for n in names("filename") {
        assert!(a.find(&n.replace("%PLATFORM%", "x64")).is_some(), "{n}");
    }
    assert!(content.contains("<changeSetName>poccar_AUTOGEN</changeSetName>") && text("setup2.xml").contains("<Item>poccar_AUTOGEN</Item>"));
    assert_eq!(a.read(a.find("x64/vehicles.rpf/poccar.yft").unwrap()).unwrap(), std::fs::read(lml.join("stream/poccar.yft")).unwrap());
    let notes = done.notes.join("\n");
    assert!(notes.contains("data/extra.meta is not in the pack") && notes.contains("from_addon.lua") && notes.contains("no text file"), "{notes}");
    let readme = std::fs::read_to_string(t.0.join("dlc/poccar/README.md")).unwrap();
    assert!(readme.contains("Tried in story mode on one PC: the packs loaded and the cars spawned.") && readme.contains("<Item>dlcpacks:/poccar/</Item>"));

    // and it opens again; the part of the mod kit is not a car
    let pack = Pack::open(&done.path, None, &Progress::none()).unwrap().unwrap();
    assert_eq!(pack.cars().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["poccar"]);
    assert!(import_from_pack(&pack, pack.car("poccar").unwrap(), &[], &ImportOptions::default(), &Progress::none()).is_ok());
}

#[test]
fn a_pack_is_replaced_only_when_told() {
    let t = Tmp::new("replace");
    let lml = package(&t);
    let at = target(&t.0, "poccar").unwrap();
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(&at, "somebody's pack").unwrap();
    assert!(build(&lml, &t.0, "poccar", &[], Existing::Refuse).is_err());
    assert_eq!(std::fs::read(&at).unwrap(), b"somebody's pack");
    // a file that cannot be packed: the old one stays, also with the permission
    std::fs::write(lml.join("stream/bad.yft"), "no model").unwrap();
    assert!(build(&lml, &t.0, "poccar", &[], Existing::Replace).is_err());
    assert_eq!(std::fs::read(&at).unwrap(), b"somebody's pack");
    std::fs::remove_file(lml.join("stream/bad.yft")).unwrap();
    build(&lml, &t.0, "poccar", &[], Existing::Replace).unwrap();
    assert!(upfit_rpf::Archive::open(&at).is_ok());
    for bad in ["", "../x", "My Car", "con"] {
        assert!(target(&t.0, bad).is_err(), "{bad}");
    }
}

/// Both lists are XML, also for a pack without files.
#[test]
fn the_two_lists_are_xml() {
    for s in [setup2_xml("a_b"), content_xml("a_b", &[("data/vehicles.meta".into(), "VEHICLE_METADATA_FILE")]), content_xml("a_b", &[])] {
        upfit_meta::xml::Document::parse(&s).unwrap_or_else(|e| panic!("{e:?}\n{s}"));
    }
}
