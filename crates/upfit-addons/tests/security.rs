//! What an add-on file, a project and the add-ons folder cannot do to Upfit.

mod common;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use upfit_addons::{project_enable_edit, AddonError, AddonManager, InstallOptions};

fn manifest(id: &str) -> String {
    format!("id = \"{id}\"\nname = \"X\"\nversion = \"1.0.0\"\nupfit_api = \"1\"\ncapabilities = [\"forms\"]\n")
}

fn zip_of(dir: &Path, entries: &[(&str, &[u8])]) -> PathBuf {
    let p = dir.join("a.zip");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (n, b) in entries {
        z.start_file(*n, o).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap();
    p
}

/// Everything below `d`.
fn tree(d: &Path) -> Vec<PathBuf> {
    let mut v = vec![];
    for e in std::fs::read_dir(d).unwrap().flatten() {
        v.push(e.path());
        if e.file_type().unwrap().is_dir() {
            v.extend(tree(&e.path()));
        }
    }
    v.sort();
    v
}

/// S12: a project cannot switch on what the user switched off; it can still switch off.
#[test]
fn s12_a_project_cannot_switch_an_addon_back_on() {
    let mut m = AddonManager::open(common::tmp("s12")).unwrap();
    m.install(&common::example_dir(), InstallOptions::default()).unwrap();
    let mut s = common::police_scene("p");
    for id in ["hello", "ulc", "els"] {
        project_enable_edit(&s, id, Some(true)).unwrap().apply(&mut s).unwrap();
        s.props.push((upfit_sdk::data_prop_key(id), "{}".into()));
    }
    assert!(m.is_enabled_for("hello", &s) && m.is_enabled_for("ulc", &s));
    assert!(m.is_enabled_for("els", &s), "never switched by the user: the project may");
    assert!(m.kept_off(&s).is_empty());
    for id in ["hello", "ulc", "els"] {
        m.set_enabled(id, false).unwrap();
        assert!(!m.is_enabled_for(id, &s), "{id}");
    }
    assert_eq!(m.kept_off(&s), ["els", "hello", "ulc"]);
    assert!(m.enabled_for(&s).iter().all(|e| !["hello", "ulc", "els"].contains(&e.id())));
    assert!(m.contributor(&s).is_empty() && m.forms_for(&s).is_empty());
    m.set_enabled("hello", true).unwrap();
    project_enable_edit(&s, "hello", Some(false)).unwrap().apply(&mut s).unwrap();
    assert!(!m.is_enabled_for("hello", &s));
}

/// S13: the size in the zip's directory says 10 bytes, the file unpacks to 64 MiB.
#[test]
fn s13_a_false_size_in_a_zip() {
    let d = common::tmp("s13");
    let mut m = AddonManager::open(d.join("root")).unwrap();
    let before = tree(&d.join("root"));
    let big = vec![b' '; 64 << 20];
    let p = zip_of(&d, &[("addon.toml", manifest("xx").as_bytes()), ("main.lua", b"return {}"), ("big.txt", &big)]);
    let honest = m.install(&p, InstallOptions::default()).unwrap_err();
    assert!(honest.to_string().contains("exceed 4 MiB"), "{honest}");
    let mut b = std::fs::read(&p).unwrap();
    let size = (big.len() as u32).to_le_bytes();
    let hits: Vec<usize> = (0..b.len() - 4).filter(|&i| b[i..i + 4] == size).collect();
    assert!(!hits.is_empty());
    for i in hits {
        b[i..i + 4].copy_from_slice(&10u32.to_le_bytes());
    }
    std::fs::write(&p, b).unwrap();
    assert!(m.install(&p, InstallOptions::default()).is_err());
    assert_eq!(tree(&d.join("root")), before, "nothing left behind");
}

#[test]
fn s13_too_many_entries() {
    let d = common::tmp("s13many");
    let mut m = AddonManager::open(d.join("root")).unwrap();
    let names: Vec<String> = (0..5001).map(|i| format!("p/{i}.png")).collect();
    let e: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
    let err = m.install(&zip_of(&d, &e), InstallOptions::default()).unwrap_err().to_string();
    assert!(err.contains("more than 5000"), "{err}");
}

/// S17 and the zip names of the review: refused before anything is written, inside the add-ons
/// folder or outside it.
#[test]
fn s17_names_and_ids() {
    let d = common::tmp("s17");
    let mut m = AddonManager::open(d.join("root")).unwrap();
    let before = tree(&d.join("root"));
    for id in ["con", "com1", "nul", "aux", "parked", "staging"] {
        let f = BTreeMap::from([("addon.toml".to_string(), manifest(id)), ("main.lua".to_string(), "return {}".to_string())]);
        let e = m.install_files(f, InstallOptions::default()).unwrap_err();
        assert!(matches!(&e, AddonError::Install(t) if t.contains("add-on")), "{id}: {e}");
    }
    let ok = [("addon.toml".to_string(), manifest("xx")), ("main.lua".to_string(), "return {}".to_string())];
    for n in ["../esc.txt", "/abs.txt", "C:/abs.txt", "a:b.txt", "..\\esc.txt", "//localhost/x/y.txt", "CON.txt", "sub/nul.lua", "dir./x.txt", "x.txt.", "x .txt /y.txt", "sub/.. /y.txt", "MAIN.LUA", "FOLDER~1/x.txt"] {
        let mut f = BTreeMap::from(ok.clone());
        f.insert(n.into(), "x".into());
        assert!(matches!(m.install_files(f.clone(), InstallOptions::default()), Err(AddonError::Install(_))), "{n}");
        let e: Vec<(&str, &[u8])> = f.iter().map(|(a, b)| (a.as_str(), b.as_bytes())).collect();
        assert!(m.install(&zip_of(&d, &e), InstallOptions::default()).is_err(), "zip: {n}");
    }
    assert_eq!(tree(&d.join("root")), before);
    assert!(!d.join("esc.txt").exists());
    m.install_files(BTreeMap::from(ok), InstallOptions::default()).unwrap();
}
