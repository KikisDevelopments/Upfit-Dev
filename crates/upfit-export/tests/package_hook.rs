//! Package hook: contributors add files / fxmanifest lines / warnings; unsafe or
//! core paths are refused; a contributor error is a warning; no contributor = unchanged output.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use upfit_export::package::{build_package, contributed_path_ok, ContributedFile, Contribution, Contributors, PackageContributor, PackageLayout, PackageOptions};

fn scratch(tag: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("pkghook_{tag}_{}_{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn export_dir() -> PathBuf {
    let d = scratch("exp");
    for f in ["veh.yft", "veh_hi.yft", "veh.ytd"] {
        std::fs::write(d.join(f), b"stub").unwrap();
    }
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

struct Fake;
impl PackageContributor for Fake {
    fn label(&self) -> String {
        "fake".into()
    }
    fn contribute(&self, o: &PackageOptions) -> Result<Contribution, String> {
        let f = |l, p: &str, c: &str| ContributedFile { layout: l, path: p.into(), contents: c.as_bytes().to_vec() };
        Ok(Contribution {
            files: vec![
                f(PackageLayout::Fivem, "ulc.lua", &format!("-- {}\n", o.name)),
                f(PackageLayout::Lml, "plugins/x.ini", "x=1\n"),
                f(PackageLayout::Fivem, "../escape.txt", "no"),
                f(PackageLayout::Fivem, "fxmanifest.lua", "no"),
                f(PackageLayout::Lml, "data/vehicles.meta", "no"),
                f(PackageLayout::Fivem, "ULC.lua", "duplicate (case-insensitive)"),
            ],
            fxmanifest_lines: vec!["file 'ulc.lua'".into()],
            warnings: vec!["looks fine".into()],
            scripts_allowed: true, // `ulc.lua` is code
            ..Default::default()
        })
    }
}

struct Broken;
impl PackageContributor for Broken {
    fn label(&self) -> String {
        "broken".into()
    }
    fn contribute(&self, _: &PackageOptions) -> Result<Contribution, String> {
        Err("no".into())
    }
}

#[test]
fn path_rules() {
    for ok in ["ulc.lua", "data/ulc.lua", "plugins/a/b.ini"] {
        assert!(contributed_path_ok(ok), "{ok}");
    }
    for bad in ["", "/abs", "C:/x", "a\\b", "../x", "a/../b", "a//b", "./x", "stream/x.yft", "install.xml", "FXMANIFEST.lua", "data/carcols.meta", "CREDITS.txt", "README.md", ".upfit_package.json"] {
        assert!(!contributed_path_ok(bad), "{bad}");
    }
}

#[test]
fn contributions_land_and_core_is_untouched() {
    let exp = export_dir();
    let mut plain = PackageOptions::new(&exp, "veh");
    plain.out_dir = scratch("plain");
    build_package(&plain).unwrap();
    let mut empty = plain.clone();
    empty.out_dir = scratch("empty");
    empty.contributors = Contributors(vec![]);
    build_package(&empty).unwrap();
    assert!(tree(&plain.out_dir) == tree(&empty.out_dir), "empty contributor list changes nothing");

    let mut o = plain.clone();
    o.out_dir = scratch("with");
    o.contributors = Contributors(vec![Arc::new(Fake), Arc::new(Broken)]);
    let r = build_package(&o).unwrap();
    let f = o.out_dir.join("fivem/veh");
    assert_eq!(std::fs::read_to_string(f.join("ulc.lua")).unwrap(), "-- veh\n");
    assert_eq!(std::fs::read_to_string(o.out_dir.join("lml/veh/plugins/x.ini")).unwrap(), "x=1\n");
    assert!(!o.out_dir.join("fivem/escape.txt").exists());
    let fx = std::fs::read_to_string(f.join("fxmanifest.lua")).unwrap();
    let fx0 = std::fs::read_to_string(plain.out_dir.join("fivem/veh/fxmanifest.lua")).unwrap();
    assert_eq!(fx, format!("{fx0}\nfile 'ulc.lua'\n"));
    assert!(r.files.iter().any(|(p, n)| p == "plugins/x.ini" && *n == 4));
    for w in ["add-on fake: looks fine", "add-on broken failed: no", "add-on fake: refused file path `../escape.txt`", "add-on fake: refused file path `fxmanifest.lua`", "add-on fake: refused file path `data/vehicles.meta`", "add-on fake: refused file path `ULC.lua`"] {
        assert!(r.warnings.iter().any(|x| x.starts_with(w)), "missing warning {w:?} in {:?}", r.warnings);
    }
    // every core file is byte-identical to the plain build (fxmanifest aside)
    for kind in ["lml", "fivem"] {
        let a = tree(&plain.out_dir.join(kind));
        let b: Vec<_> = tree(&o.out_dir.join(kind)).into_iter().filter(|x| a.iter().any(|y| y.0 == x.0)).collect();
        let a: Vec<_> = a.into_iter().filter(|x| !x.0.ends_with("fxmanifest.lua")).collect();
        let b: Vec<_> = b.into_iter().filter(|x| !x.0.ends_with("fxmanifest.lua")).collect();
        assert!(a == b, "{kind}");
    }
}
