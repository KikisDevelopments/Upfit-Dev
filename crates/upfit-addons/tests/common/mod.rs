#![allow(dead_code)]
//! Shared helpers for the add-on tests: scratch dirs under CARGO_TARGET_TMPDIR (never the
//! user's real %LOCALAPPDATA%), a synthetic police scene with extras and sirens.

use glam::{Mat4, Vec3};
use std::path::{Path, PathBuf};
use upfit_scene::*;

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf()
}

/// New, empty directory (unique per call) under cargo's per-test tmp dir. The folders of earlier runs stay there and
/// Windows gives process numbers out again, so a name that exists already belongs to another run: take the next one.
pub fn tmp(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-addons");
    std::fs::create_dir_all(&base).unwrap();
    loop {
        let d = base.join(format!("{name}_{}_{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        match std::fs::create_dir(&d) {
            Ok(()) => return d,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => panic!("{}: {e}", d.display()),
        }
    }
}

pub fn example_dir() -> PathBuf {
    repo().join("addons/_example")
}

pub fn ulc_dir() -> PathBuf {
    repo().join("addons/ulc")
}

#[path = "../../../upfit-limits/support/samples.rs"]
pub mod samples;

/// Name of a texture or material of the sample car (`car.z3d`): they all start with the same word.
pub fn car_tex(rest: &str) -> String {
    format!("{}_{rest}", samples::name("car.prefix"))
}

pub fn sample(name: &str) -> Option<PathBuf> {
    samples::file(name)
}

fn quad(name: &str, material: usize) -> Mesh {
    Mesh {
        name: name.into(),
        positions: vec![[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.1, 0.1, 0.0], [0.0, 0.1, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        submeshes: vec![SubMesh { material, start: 0, count: 6 }],
        ..Default::default()
    }
}

fn dummy(s: &mut Scene, name: &str, parent: Option<usize>, at: [f32; 3]) -> usize {
    let mut n = Node::new(name, NodeKind::Dummy);
    n.local = Mat4::from_translation(Vec3::from(at));
    s.add_node(n, parent)
}

/// Police car stand-in: chassis; extra_1 { siren1, siren2 }, extra_2 { siren3 },
/// extra_ten { siren4 }, extra_5 { emissive mesh, unused by the tests' ULC data },
/// siren5 loose under the chassis; materials paint + lightsemissive.
pub fn police_scene(name: &str) -> Scene {
    let mut s = Scene { name: name.into(), ..Default::default() };
    let mut paint = Material::named("paint");
    paint.shader = Some("vehicle_paint1".into());
    let mut lit = Material::named("lights");
    lit.shader = Some("vehicle_lightsemissive".into());
    s.materials = vec![paint, lit];
    s.meshes = vec![quad("body", 0), quad("bar_lens", 1)];
    let chassis = dummy(&mut s, "chassis", None, [0.0, 0.0, 0.0]);
    let body = s.add_node(Node { mesh: Some(0), ..Node::new("body_l0", NodeKind::Mesh) }, Some(chassis));
    let _ = body;
    let e1 = dummy(&mut s, "extra_1", Some(chassis), [0.0, -0.2, 1.5]);
    dummy(&mut s, "siren1", Some(e1), [-0.5, -0.2, 1.55]);
    dummy(&mut s, "siren2", Some(e1), [0.5, -0.2, 1.55]);
    let e2 = dummy(&mut s, "extra_2", Some(chassis), [0.0, -2.0, 1.2]);
    dummy(&mut s, "siren3", Some(e2), [0.0, -2.1, 1.2]);
    let e10 = dummy(&mut s, "extra_ten", Some(chassis), [0.0, 2.0, 0.6]);
    dummy(&mut s, "siren4", Some(e10), [0.0, 2.1, 0.6]);
    let e5 = dummy(&mut s, "extra_5", Some(chassis), [0.0, 1.0, 1.0]);
    s.add_node(Node { mesh: Some(1), ..Node::new("bar_lens", NodeKind::Mesh) }, Some(e5));
    dummy(&mut s, "siren5", Some(chassis), [0.0, 0.0, 1.0]);
    s
}

/// Export dir with fake stream files so `build_package` runs without a real export.
pub fn fake_export(name: &str) -> PathBuf {
    let d = tmp("export");
    for f in [format!("{name}.yft"), format!("{name}_hi.yft"), format!("{name}.ytd")] {
        std::fs::write(d.join(f), b"not a real resource").unwrap();
    }
    d
}

/// Every file under `dir` (relative path -> bytes), sorted.
pub fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                out.push((p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&p).unwrap()));
            }
        }
    }
    let mut v = vec![];
    if dir.exists() {
        walk(dir, dir, &mut v);
    }
    v.sort();
    v
}
