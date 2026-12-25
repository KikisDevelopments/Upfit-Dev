//! Display names in packages: what the FiveM resource gets when a project sets a
//! display name or a make, and that nothing changes when it sets neither.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use upfit_export::package::{build_package, ContributedFile, Contribution, Contributors, PackageContributor, PackageLayout, PackageOptions};
use upfit_meta::template::{PROP_DISPLAY_NAME, PROP_MAKE_NAME};

fn scratch(tag: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("names_{tag}_{}_{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(base, &p, out)
            } else {
                out.push((p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&p).unwrap()))
            }
        }
    }
    let mut v = vec![];
    walk(dir, dir, &mut v);
    v.sort();
    v
}

/// Options for a stub export of `veh`, output in a new folder.
fn opts(tag: &str, props: &[(&str, &str)]) -> (PackageOptions, Vec<String>) {
    let exp = scratch("exp");
    for f in ["veh.yft", "veh_hi.yft", "veh.ytd"] {
        std::fs::write(exp.join(f), b"stub").unwrap();
    }
    let mut o = PackageOptions::new(&exp, "veh");
    o.out_dir = scratch(tag);
    let notes = o.apply_scene_props(&props.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>());
    (o, notes)
}

const NAMES: &[(&str, &str)] = &[(PROP_DISPLAY_NAME, "Cruiser '20"), (PROP_MAKE_NAME, "Acme")];

#[test]
fn fivem_resource_registers_the_names() {
    let (plain, _) = opts("plain", &[]);
    build_package(&plain).unwrap();
    let (named, notes) = opts("named", NAMES);
    build_package(&named).unwrap();
    let f = named.out_dir.join("fivem/veh");
    let read = |p: &str| std::fs::read_to_string(f.join(p)).unwrap();
    assert_eq!(
        read("vehicle_names.lua"),
        "-- Written by Upfit: the names the game shows for this car.\n-- Keys: gameName and vehicleMakeName in data/vehicles.meta.\nCreateThread(function()\n    AddTextEntry('VEH', 'Cruiser \\'20')\n    AddTextEntry('ACME', 'Acme')\nend)\n"
    );
    let plain_fx = std::fs::read_to_string(plain.out_dir.join("fivem/veh/fxmanifest.lua")).unwrap();
    assert_eq!(read("fxmanifest.lua"), format!("{plain_fx}\nclient_script 'vehicle_names.lua'\n"));
    assert!(read("data/vehicles.meta").contains("<gameName>VEH</gameName>") && read("data/vehicles.meta").contains("<vehicleMakeName>ACME</vehicleMakeName>"));
    assert!(notes.iter().any(|n| n.contains("single player")), "{notes:?}");
    // single player: same vehicles.meta, no script; every other file as without names
    assert!(!named.out_dir.join("lml/veh/vehicle_names.lua").exists());
    let (a, b) = (tree(&plain.out_dir), tree(&named.out_dir));
    let changed: Vec<&str> = b.iter().filter(|x| !a.contains(x)).map(|x| x.0.as_str()).collect();
    assert_eq!(changed, ["fivem/veh/data/vehicles.meta", "fivem/veh/fxmanifest.lua", "fivem/veh/vehicle_names.lua", "lml/veh/data/vehicles.meta"]);
}

#[test]
fn projects_without_names_are_byte_identical() {
    let (plain, _) = opts("none", &[]);
    build_package(&plain).unwrap();
    // empty and blank texts count as not set
    let (blank, notes) = opts("blank", &[(PROP_DISPLAY_NAME, ""), (PROP_MAKE_NAME, "  ")]);
    build_package(&blank).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert!(tree(&plain.out_dir) == tree(&blank.out_dir));
    // keys typed in the meta form without a text stay as typed and add no script
    let meta = upfit_meta::vehicles::police_template("veh").replace("<vehicleMakeName />", "<vehicleMakeName>ACME</vehicleMakeName>");
    let (keys, _) = opts("keys", &[("upfit.meta.vehicles", &meta)]);
    build_package(&keys).unwrap();
    assert_eq!(std::fs::read_to_string(keys.out_dir.join("fivem/veh/data/vehicles.meta")).unwrap(), meta);
    assert!(!keys.out_dir.join("fivem/veh/vehicle_names.lua").exists());
}

struct OwnScript;
impl PackageContributor for OwnScript {
    fn label(&self) -> String {
        "own".into()
    }
    fn contribute(&self, _: &PackageOptions) -> Result<Contribution, String> {
        Ok(Contribution { files: vec![ContributedFile { layout: PackageLayout::Fivem, path: "vehicle_names.lua".into(), contents: b"-- mine".to_vec() }], fxmanifest_lines: vec!["client_script 'vehicle_names.lua'".into(), "file 'x'".into()], scripts_allowed: true, ..Default::default() })
    }
}

#[test]
fn an_addon_script_of_the_same_name() {
    // without names the add-on's file is used, as before (it runs, so the add-on needs the flag)
    let (mut o, _) = opts("addon", &[]);
    o.contributors = Contributors(vec![Arc::new(OwnScript)]);
    build_package(&o).unwrap();
    assert_eq!(std::fs::read(o.out_dir.join("fivem/veh/vehicle_names.lua")).unwrap(), b"-- mine");
    // with names the project's file wins and is listed once
    let (mut o, _) = opts("addon2", NAMES);
    o.contributors = Contributors(vec![Arc::new(OwnScript)]);
    let r = build_package(&o).unwrap();
    let f = o.out_dir.join("fivem/veh");
    assert!(std::fs::read_to_string(f.join("vehicle_names.lua")).unwrap().contains("AddTextEntry"));
    let fx = std::fs::read_to_string(f.join("fxmanifest.lua")).unwrap();
    assert!(fx.matches("vehicle_names.lua").count() == 1 && fx.contains("file 'x'"), "{fx}");
    assert!(r.warnings.iter().any(|w| w.contains("left out")));
}
