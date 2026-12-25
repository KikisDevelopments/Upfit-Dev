//! Zips from somebody else, texts that name files, and credits
//! with markup.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use upfit_library::*;

fn tmp(name: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("library112_{name}-{}-{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A one-part asset exported as a zip, as (name, bytes).
fn asset_zip(d: &Path) -> Vec<(String, Vec<u8>)> {
    let lib = Library::create(d.join("from"), "L").unwrap();
    let mut s = upfit_scene::Scene { name: "part".into(), ..Default::default() };
    s.materials.push(upfit_scene::Material::named("m"));
    s.meshes.push(upfit_scene::Mesh {
        name: "tri".into(),
        positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        indices: vec![0, 1, 2],
        submeshes: vec![upfit_scene::SubMesh { material: 0, start: 0, count: 3 }],
        ..Default::default()
    });
    let mut n = upfit_scene::Node::new("lamp", upfit_scene::NodeKind::Mesh);
    n.mesh = Some(0);
    s.add_node(n, None);
    let m = lib.save_part(&s, &s.roots, AssetDraft { name: "Lamp".into(), section: Section::Universal, category: "lightbar".into(), ..Default::default() }).unwrap();
    let p = lib.export_zip(&m.id, d.join("good.zip")).unwrap();
    let mut z = zip::ZipArchive::new(std::fs::File::open(p).unwrap()).unwrap();
    (0..z.len())
        .map(|i| {
            let mut e = z.by_index(i).unwrap();
            let mut b = vec![];
            e.read_to_end(&mut b).unwrap();
            (e.name().unwrap().into_owned(), b)
        })
        .collect()
}

fn write(d: &Path, files: &[(String, Vec<u8>)]) -> PathBuf {
    let p = d.join("x.zip");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    for (n, b) in files {
        z.start_file(n.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap();
    p
}

fn names(d: &Path) -> Vec<String> {
    let mut v = vec![];
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        v.push(e.file_name().to_string_lossy().into_owned());
        if e.file_type().unwrap().is_dir() {
            v.extend(names(&e.path()));
        }
    }
    v
}

/// S14: files that are no part of an asset are named and left out.
#[test]
fn s14_only_asset_files_are_taken() {
    let d = tmp("s14");
    let mut f = asset_zip(&d);
    let top = f.iter().find_map(|x| x.0.strip_suffix("asset.json")).unwrap().to_string();
    let junk = ["x.exe", "readme.lnk", "desktop.ini", "scene.upfit/run.bat", "scene.upfit/meshes/evil.bin", "scene.upfit/history/x.json"];
    for n in junk {
        f.push((format!("{top}{n}"), b"MZ".to_vec()));
    }
    f.push(("autorun.inf".into(), b"x".to_vec()));
    let lib = Library::create(d.join("to"), "L").unwrap();
    let (m, skipped) = lib.import_zip_with(write(&d, &f), false).unwrap();
    assert_eq!(m.name, "Lamp");
    assert_eq!(skipped.len(), junk.len() + 1, "{skipped:?}");
    let have = names(&d.join("to"));
    for n in junk.iter().map(|n| n.rsplit('/').next().unwrap()).chain(["autorun.inf"]) {
        assert!(!have.iter().any(|h| h == n), "{n} was stored");
    }
    lib.load_scene(&m.id).unwrap();
}

/// S13 and names: refused, and the library stays as it was.
#[test]
fn s13_hostile_zips_change_nothing() {
    let d = tmp("s13");
    let good = asset_zip(&d);
    let lib = Library::create(d.join("to"), "L").unwrap();
    let top = good.iter().find_map(|x| x.0.strip_suffix("asset.json")).unwrap().to_string();
    let with = |n: &str, b: Vec<u8>| {
        let mut f = good.clone();
        f.retain(|x| x.0 != n);
        f.push((n.to_string(), b));
        f
    };
    for (what, f) in [
        ("asset.json of 5 MiB", with(&format!("{top}asset.json"), vec![b' '; 5 << 20])),
        ("addons.json of 5 MiB", with(&format!("{top}addons.json"), vec![b' '; 5 << 20])),
        ("thumb of 17 MiB", with(&format!("{top}thumb.png"), [b"\x89PNG\r\n\x1a\n".to_vec(), vec![0; 17 << 20]].concat())),
        ("parent folder", with("../esc.txt", vec![])),
        ("device", with(&format!("{top}scene.upfit/textures/nul.dds"), vec![])),
        ("same file twice", with(&format!("{top}Scene.upfit/SCENE.json"), vec![]).into_iter().chain([(format!("{top}ASSET.json"), vec![])]).collect()),
        ("no asset", vec![("x.txt".into(), vec![])]),
    ] {
        let before = names(&d.join("to"));
        let r = lib.import_zip(write(&d, &f), false);
        // a second spelling of a file is no asset file, so it is skipped, not stored
        assert!(r.is_err() || what == "same file twice", "{what}");
        if r.is_err() {
            assert_eq!(names(&d.join("to")), before, "{what}");
        }
    }
    // the directory of the zip lies about the size
    let p = write(&d, &with(&format!("{top}asset.json"), vec![b' '; 5 << 20]));
    let mut b = std::fs::read(&p).unwrap();
    let size = (5u32 << 20).to_le_bytes();
    let hits: Vec<usize> = (0..b.len() - 4).filter(|&i| b[i..i + 4] == size).collect();
    for i in hits {
        b[i..i + 4].copy_from_slice(&10u32.to_le_bytes());
    }
    std::fs::write(&p, b).unwrap();
    assert!(lib.import_zip(&p, false).is_err());
    assert!(!d.join("esc.txt").exists());
}
