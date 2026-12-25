//! `upfit-cli import fbx|info` on generated FBX fixtures, `refimage`, `instance` and
//! `bake ao` end to end (JSON documents, exit codes, one undo step each, save / reopen). Scratch
//! folders live under CARGO_TARGET_TMPDIR and are deleted at the end.

use std::path::{Path, PathBuf};
use std::process::Command;
use upfit_import::fbx_fixture::{write_sample, Sample};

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

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("parity_cli_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&vec![200u8; (w * h * 4) as usize]).unwrap();
    }
    out
}

#[test]
fn fbx_refimage_instance_bake() {
    let t = Tmp::new("all");
    let fbx = t.0.join("car.fbx");
    write_sample(&fbx, &Sample { unit_cm: 1.0, extras: true, ..Default::default() }).unwrap();
    // import info: units from the file (centimetres), skipped content listed
    let v = js(&["import", "info", &s(&fbx)], 0);
    assert_eq!(v["format"], "fbx");
    assert_eq!(v["report"]["counts"]["triangles"], 16);
    let size = v["size"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect::<Vec<_>>();
    assert!(size.iter().all(|&x| x < 0.1), "centimetre file -> a few cm: {size:?}");
    let dropped: Vec<String> = v["report"]["dropped"].as_array().unwrap().iter().map(|d| d["what"].as_str().unwrap().to_string()).collect();
    assert!(dropped.contains(&"skins".to_string()) && dropped.contains(&"camera".to_string()), "{dropped:?}");
    // --manual-axes: the generic flags win
    let p = t.0.join("car.upfit");
    let v = js(&["import", "fbx", &s(&fbx), "--out", &s(&p), "--manual-axes", "--scale", "1", "--material", "paint=shader:vehicle_paint1"], 0);
    assert!(v["report"]["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("suggest")));
    let pr = upfit_project::Project::open(&p).unwrap();
    assert_eq!(pr.scene().stats().triangles, 16);
    drop(pr);

    // reference images
    let img = t.0.join("side.png");
    std::fs::write(&img, png(400, 100)).unwrap();
    let v = js(&["refimage", "add", &s(&p), &s(&img), "--view", "left", "--width-m", "4", "--opacity", "0.4"], 0);
    let id = v["added"]["id"].as_u64().unwrap().to_string();
    assert!((v["added"]["scale"].as_f64().unwrap() - 0.01).abs() < 1e-6);
    let v = js(&["refimage", "set", &s(&p), "--id", &id, "--locked", "yes", "--depth", "in-front"], 0);
    assert_eq!(v["image"]["locked"], true);
    let (c, _, e) = cli(&["refimage", "set", &s(&p), "--id", &id, "--offset", "1,1"]);
    assert_eq!(c, 3, "locked image refuses placement");
    assert!(e.contains("locked"), "{e}");
    let v = js(&["refimage", "set", &s(&p), "--id", &id, "--locked", "no", "--offset", "0.5,0.2"], 0);
    assert_eq!(v["image"]["offset"][0], 0.5);
    let v = js(&["refimage", "calibrate", &s(&p), "--id", &id, "--p1", "0,50", "--p2", "200,50", "--distance", "1"], 0);
    assert!((v["image"]["scale"].as_f64().unwrap() - 0.005).abs() < 1e-6);
    let v = js(&["refimage", "list", &s(&p)], 0);
    assert_eq!(v["images"].as_array().unwrap().len(), 1);
    let pr = upfit_project::Project::open(&p).unwrap();
    let depth = pr.undo_depth();
    drop(pr);
    js(&["refimage", "remove", &s(&p), "--id", &id], 0);
    assert_eq!(js(&["refimage", "list", &s(&p)], 0)["images"].as_array().unwrap().len(), 0);
    let mut pr = upfit_project::Project::open(&p).unwrap();
    assert_eq!(pr.undo_depth(), depth + 1, "one undo step");
    pr.undo().unwrap();
    pr.save().unwrap();
    drop(pr);
    assert_eq!(js(&["refimage", "list", &s(&p)], 0)["images"].as_array().unwrap().len(), 1);

    // instances: an instance copy of the plate, then make it unique
    js(&["node", "copy", &s(&p), "--node", "plate", "--instance", "--name", "plate2"], 0);
    let v = js(&["instance", "list", &s(&p)], 0);
    assert_eq!(v["groups"][0]["nodes"], serde_json::json!(["plate", "plate2"]));
    let v = js(&["instance", "of", &s(&p), "--node", "plate2"], 0);
    assert_eq!(v["instances"], serde_json::json!(["plate", "plate2"]));
    let v = js(&["instance", "unique", &s(&p), "--node", "plate2"], 0);
    assert_eq!(v["changed"], serde_json::json!(["plate2"]));
    assert_eq!(js(&["instance", "list", &s(&p)], 0)["groups"].as_array().unwrap().len(), 0);
    let v = js(&["instance", "replace", &s(&p), "--node", "plate2", "--with", "plate"], 0);
    assert_eq!(v["orphaned_meshes"].as_array().unwrap().len(), 1);

    // bake: texture to PNG + kept in the project, vertex colours (one undo step)
    let out = t.0.join("ao.png");
    // UV0 of the fixture maps every face onto the same square: refused (overlap), UV1 is unique
    let (c, _, e) = cli(&["bake", "ao", &s(&p), "--node", "box", "--out", &s(&out), "--resolution", "64", "--samples", "16"]);
    assert_eq!(c, 3);
    assert!(e.contains("UVs overlap"), "{e}");
    let v = js(&["bake", "ao", &s(&p), "--node", "box", "--uv", "1", "--out", &s(&out), "--resolution", "64", "--samples", "16", "--keep"], 0);
    assert_eq!(v["width"], 64);
    assert!(v["kept"].as_u64().is_some());
    assert!(out.is_file());
    let dds = t.0.join("ao.dds");
    js(&["bake", "ao", &s(&p), "--node", "box", "--uv", "1", "--out", &s(&dds), "--resolution", "32", "--samples", "8"], 0);
    assert_eq!(std::fs::read(&dds).unwrap().len(), 128 + 32 * 32 * 4);
    let v = js(&["bake", "ao", &s(&p), "--node", "box", "--vertex", "--samples", "16"], 0);
    assert_eq!(v["vertex"][0]["channel"], "Colour0 R");
    // the plate is shared with plate2 again: refused until it is unique
    let (c, _, e) = cli(&["bake", "ao", &s(&p), "--node", "plate", "--vertex"]);
    assert_eq!(c, 3);
    assert!(e.contains("make it unique"), "{e}");
    js(&["instance", "unique", &s(&p), "--node", "plate2"], 0);
    // the plate has no GTA shader: refused with the reason
    let (c, _, e) = cli(&["bake", "ao", &s(&p), "--node", "plate", "--vertex"]);
    assert_eq!(c, 3);
    assert!(e.contains("no safe vertex colour channel"), "{e}");
    // a .z3d-style input (not a project) cannot be changed
    let (c, _, _) = cli(&["bake", "ao", &s(&fbx), "--node", "box", "--vertex"]);
    assert_eq!(c, 3);
    // dry run on the raw FBX: its material has no GTA shader yet -> refused with that reason
    let (c, _, e) = cli(&["bake", "ao", &s(&fbx), "--node", "box", "--vertex", "--dry-run", "--samples", "8"]);
    assert_eq!(c, 3);
    assert!(e.contains("no GTA shader"), "{e}");
    let v = js(&["bake", "ao", &s(&fbx), "--node", "box", "--uv", "1", "--out", &s(&t.0.join("raw.png")), "--resolution", "32", "--samples", "8"], 0);
    assert!(v["stats"]["points"].as_u64().unwrap() > 0);
}

fn files_of(d: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![d.to_path_buf()];
    while let Some(x) = stack.pop() {
        for e in std::fs::read_dir(&x).unwrap() {
            let e = e.unwrap().path();
            if e.is_dir() {
                stack.push(e);
            } else {
                out.push((e.strip_prefix(d).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&e).unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// Reference images and kept bakes live in the project only: the package of a project that has
/// them is byte-identical to the package of the untouched project.
#[test]
fn reference_images_and_bakes_never_reach_the_package() {
    let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../samples/basevertex.z3d");
    if !sample.is_file() {
        eprintln!("SKIP: samples/basevertex.z3d not present");
        return;
    }
    let t = Tmp::new("pkg");
    let z = upfit_z3d::Z3dFile::read(&sample).unwrap();
    let pz = upfit_z3d::Project::load(&z);
    let scene = upfit_z3d::project_to_scene(&z, &pz);
    let proj = t.0.join("bv.upfit");
    upfit_project::Project::create(&proj, scene).unwrap().save().unwrap();
    let ps = s(&proj);
    let a = t.0.join("a");
    js(&["package", &ps, "--name", "bv", "--out", &s(&a), "--no-addons"], 0);
    let img = t.0.join("front.png");
    std::fs::write(&img, png(64, 32)).unwrap();
    js(&["refimage", "add", &ps, &s(&img), "--view", "front", "--width-m", "2"], 0);
    let part = upfit_project::Project::open(&proj).unwrap().scene().nodes.iter().find(|n| n.mesh.is_some() && n.name.ends_with("_L0")).map(|n| n.name.clone());
    if let Some(part) = part {
        js(&["bake", "ao", &ps, "--node", &part, "--resolution", "32", "--samples", "4", "--keep", "--allow-overlap"], 0);
    }
    let b = t.0.join("b");
    js(&["package", &ps, "--name", "bv", "--out", &s(&b), "--no-addons"], 0);
    let (fa, fb) = (files_of(&a), files_of(&b));
    assert!(!fa.is_empty());
    assert_eq!(fa.iter().map(|x| &x.0).collect::<Vec<_>>(), fb.iter().map(|x| &x.0).collect::<Vec<_>>());
    for (x, y) in fa.iter().zip(&fb) {
        assert!(x.1 == y.1, "{} differs", x.0);
    }
}
