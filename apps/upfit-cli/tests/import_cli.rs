//! `upfit-cli import info|yft|obj|gltf|fbx` and `upfit-cli export obj` (JSON
//! documents, exit codes 0 / 3, one undo step per merge), plus the end-to-end on the sample car
//! sample (skips when samples/ is absent): an OBJ box imported under the chassis, exported,
//! validated (0 errors), warnings compared with the untouched car; and a yft round trip through
//! the CLI.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

fn cli(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_upfit-cli")).args(args).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

fn js(args: &[&str], code: i32) -> serde_json::Value {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    let (c, out, err) = cli(&a);
    assert_eq!(c, code, "{a:?}\nstdout: {out}\nstderr: {err}");
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{a:?}: stdout is not one JSON document ({e}):\n{out}"))
}

fn scratch(tag: &str) -> TmpDir {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("import_cli_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    TmpDir(d)
}
/// Scratch folder deleted when the test ends (test helpers no longer leak folders
/// under the target's tmp dir).
struct TmpDir(PathBuf);
impl std::ops::Deref for TmpDir {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}
impl AsRef<std::path::Path> for TmpDir {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}


fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn fixture(n: &str) -> String {
    s(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/upfit-import/tests/fixtures").join(n))
}

#[test]
fn import_and_export_obj_commands() {
    let d = scratch("cmds");
    // info: nothing written
    let v = js(&["import", "info", &fixture("box.obj")], 0);
    assert_eq!(v["format"], "obj");
    assert_eq!(v["report"]["counts"]["triangles"], 12);
    assert_eq!(v["materials"].as_array().unwrap().len(), 2);
    // new project from an OBJ, then into a project under a parent (one undo step)
    let p = d.join("car.upfit");
    upfit_project::Project::create(&p, upfit_mesh::fixtures::vehicle_scene()).unwrap();
    let depth0 = upfit_project::Project::open(&p).unwrap().undo_depth();
    let v = js(&["import", "obj", &fixture("box.obj"), "--into", &s(&p), "--parent", "chassis", "--scale", "0.5"], 0);
    assert_eq!(v["roots"][0], "box");
    assert_eq!(v["undo_depth"][1].as_u64().unwrap(), depth0 as u64 + 1);
    let pr = upfit_project::Project::open(&p).unwrap();
    let sc = pr.scene();
    let b = sc.nodes.iter().position(|n| n.name == "box").unwrap();
    assert_eq!(sc.nodes[sc.nodes[b].parent.unwrap()].name, "chassis");
    drop(pr);
    // a second time: unique names
    let v = js(&["import", "gltf", &fixture("quad.gltf"), "--into", &s(&p), "--use-material", "paint"], 0);
    assert_eq!(v["roots"][0], "root");
    let v = js(&["import", "obj", &fixture("box.obj"), "--into", &s(&p)], 0);
    assert_eq!(v["roots"][0], "box_2");
    // no --parent: outside the chassis in the tree, fixed to it in the export; the car is untouched
    let pr = upfit_project::Project::open(&p).unwrap();
    let sc = pr.scene();
    let (r0, r1) = (upfit_export::rig::Rig::build(&upfit_mesh::fixtures::vehicle_scene()), upfit_export::rig::Rig::build(sc));
    let n = sc.nodes.iter().position(|n| n.name == "box_2").unwrap();
    assert_eq!(sc.nodes[n].parent, None);
    // an OBJ object with groups is a group of meshes: each mesh is a bone on the chassis
    assert_eq!(sc.nodes[n].children.len(), 2);
    for &c in &sc.nodes[n].children {
        let part = r1.parts.iter().find(|p| p.node == c).expect("its geometry is exported");
        assert_eq!(r1.bones[part.bone].parent, Some(0));
    }
    assert_eq!(r1.bones[0].node.map(|c| sc.nodes[c].name.as_str()), Some("chassis"));
    let parent = |r: &upfit_export::rig::Rig, i: usize| r.bones[i].parent.map(|p| r.bones[p].name.clone());
    for (i, x) in r0.bones.iter().enumerate() {
        let k = r1.find(&x.name).unwrap_or_else(|| panic!("{} is gone", x.name));
        assert_eq!(parent(&r1, k), parent(&r0, i), "{}", x.name);
    }
    // the .gltf above also brought an empty joint: the export says that it leaves it out
    assert!(r1.warnings.len() == 1 && r1.warnings[0].starts_with("'lonely_joint' at the top level is not exported"), "{:?}", r1.warnings);
    drop(pr);
    // --dry-run writes nothing
    let before = std::fs::read_dir(&p).unwrap().count();
    js(&["import", "obj", &fixture("box.obj"), "--into", &s(&p), "--dry-run"], 0);
    assert_eq!(std::fs::read_dir(&p).unwrap().count(), before);
    // new project
    let np = d.join("new.upfit");
    let v = js(&["import", "gltf", &fixture("quad.gltf"), "--out", &s(&np), "--up", "+z", "--forward", "+y"], 0);
    assert_eq!(v["report"]["format"], "gltf");
    assert!(np.join("project.json").exists() || std::fs::read_dir(&np).unwrap().count() > 0);
    // export obj of one node, re-import
    let o = d.join("out").join("box.obj");
    let v = js(&["export", "obj", &s(&p), "--out", &s(&o), "--node", "box"], 0);
    assert_eq!(v["triangles"], 12);
    assert!(o.with_extension("mtl").is_file());
    let v = js(&["import", "info", &s(&o)], 0);
    assert_eq!(v["report"]["counts"]["triangles"], 12);
    // the plain `export <input>` form still works (usage error without input)
    let (c, _, _) = cli(&["export"]);
    assert_eq!(c, 2);
    // refusals: exit 3 with a reason
    let (c, _, e) = cli(&["import", "fbx", &fixture("box.obj"), "--out", &s(&d.join("x.upfit"))]);
    assert_eq!(c, 3);
    assert!(e.contains("not fbx"), "{e}"); // FBX itself is read (tests/parity_cli.rs)
    let (c, _, e) = cli(&["import", "yft", &fixture("box.obj"), "--out", &s(&d.join("y.upfit"))]);
    assert_eq!(c, 3);
    assert!(e.contains("not yft"), "{e}");
    std::fs::write(d.join("locked.yft"), b"\x8f\x13\x00\x7a garbage that is not RSC7").unwrap();
    let (c, _, e) = cli(&["import", "info", &s(&d.join("locked.yft"))]);
    assert_eq!(c, 3);
    assert!(e.contains("encrypted"), "{e}");
    let (c, _, e) = cli(&["import", "obj", &fixture("box.obj"), "--into", &s(&p), "--parent", "nope"]);
    assert_eq!(c, 3);
    assert!(e.contains("nope"), "{e}");
    let (c, _, _) = cli(&["import", "obj", &fixture("box.obj"), "--up", "+q", "--dry-run"]);
    assert_eq!(c, 3);
    // --strict: the box's missing texture is a warning -> exit 1
    let (c, _, _) = cli(&["--strict", "import", "info", &fixture("box.obj")]);
    assert_eq!(c, 1);
}

#[path = "../../../crates/upfit-limits/support/samples.rs"]
mod samples;

fn sample(rel: &str) -> Option<PathBuf> {
    samples::file(rel)
}

fn warnings(files: &[(String, Vec<u8>)]) -> (usize, BTreeMap<String, usize>) {
    let mut errors = 0;
    let mut w = BTreeMap::new();
    for r in upfit_rage::validate::validate_package(files) {
        for f in r.findings {
            match f.severity {
                upfit_rage::validate::Severity::Error => {
                    eprintln!("ERROR {} {}", f.rule, f.message);
                    errors += 1;
                }
                upfit_rage::validate::Severity::Warn => *w.entry(format!("{}: {}", f.rule, f.message)).or_insert(0) += 1,
                _ => {}
            }
        }
    }
    (errors, w)
}

#[test]
fn sample_car_with_imported_obj_part_exports_clean() {
    let Some(z) = sample("car.z3d") else { return };
    let d = scratch("e2e");
    let zf = upfit_z3d::Z3dFile::read(&z).unwrap();
    let zp = upfit_z3d::Project::load(&zf);
    let scene = upfit_z3d::project_to_scene(&zf, &zp);
    let base = upfit_export::export_vehicle(&scene, &upfit_export::ExportOptions { name: "vsimp".into(), ..Default::default() }).unwrap().files;
    let (e0, w0) = warnings(&base);
    assert_eq!(e0, 0);
    let p = d.join("int.upfit");
    upfit_project::Project::create(&p, scene).unwrap();
    // a 30 cm box (e.g. a push-bar block) under the chassis
    let v = js(&["import", "obj", &fixture("box.obj"), "--into", &s(&p), "--parent", "chassis", "--scale", "0.3"], 0);
    assert_eq!(v["roots"][0], "box");
    let pr = upfit_project::Project::open(&p).unwrap();
    let files = upfit_export::export_vehicle(pr.scene(), &upfit_export::ExportOptions { name: "vsimp".into(), ..Default::default() }).unwrap().files;
    let (e1, w1) = warnings(&files);
    assert_eq!(e1, 0, "validator errors after the import");
    let new: Vec<&String> = w1.keys().filter(|k| !w0.contains_key(*k)).collect();
    eprintln!("baseline warnings {w0:?}\nnew warnings after the OBJ part: {new:?}");
    // the box's triangles are in the export (L0 of the chassis = _hi High)
    let tris = |fs: &[(String, Vec<u8>)]| -> usize {
        fs.iter()
            .filter(|f| f.0.ends_with("_hi.yft"))
            .map(|f| {
                let y = upfit_rage::Yft::read(&f.1).unwrap();
                y.fragment.drawable.as_ref().unwrap().base.lod_models(0).iter().flat_map(|m| m.geometries.iter()).map(|g| g.index_count as usize / 3).sum::<usize>()
            })
            .sum()
    };
    assert_eq!(tris(&files), tris(&base) + 12);

    // yft round trip through the CLI: export -> import yft --out -> export -> 0 errors
    let out = d.join("pkg");
    std::fs::create_dir_all(&out).unwrap();
    for (n, b) in &files {
        std::fs::write(out.join(n), b).unwrap();
    }
    let np = d.join("from_yft.upfit");
    let v = js(&["import", "yft", &s(&out.join("vsimp.yft")), "--out", &s(&np)], 0);
    assert!(v["report"]["counts"]["bones"].as_u64().unwrap() > 20);
    let pr = upfit_project::Project::open(&np).unwrap();
    let again = upfit_export::export_vehicle(pr.scene(), &upfit_export::ExportOptions { name: "vsimp".into(), ..Default::default() }).unwrap().files;
    let (e2, _) = warnings(&again);
    assert_eq!(e2, 0);
    assert_eq!(tris(&again), tris(&files));
    let _ = std::fs::remove_dir_all(&d);
}
