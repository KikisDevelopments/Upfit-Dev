//! `upfit-cli uv info|channels|add-channel|copy-channel|remove-channel|project|unwrap|
//! pack|seams|export-layout` on a synthetic project (fixture cube): `--json` documents, exit codes
//! (0 ok / 1 strict findings / 2 usage / 3 failure), one undo step per changing command,
//! `--dry-run` writes nothing.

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
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("uv_cli_{tag}_{}_{t}", std::process::id()));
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

fn project(tag: &str) -> Proj {
    let g = scratch(tag);
    let d = g.join("cube.upfit");
    let mut sc = upfit_mesh::fixtures::cube_scene();
    sc.materials[0].shader = Some("vehicle_paint3".into());
    sc.materials[1].shader = Some("vehicle_vehglass".into());
    upfit_project::Project::create(&d, sc).unwrap();
    Proj(g, d)
}
/// A project path that keeps its scratch folder alive (deleted with it).
struct Proj(#[allow(dead_code)] TmpDir, PathBuf);
impl std::ops::Deref for Proj {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.1
    }
}
impl AsRef<Path> for Proj {
    fn as_ref(&self) -> &Path {
        &self.1
    }
}


#[test]
fn uv_cli_usage_and_failure_codes() {
    let d = scratch("codes");
    let p = project("codes");
    let ps = s(&p);
    assert_eq!(cli(&["uv"]).0, 2, "missing subcommand");
    assert_eq!(js(&["uv", "info", &ps, "--node", "nope"], 2)["ok"], false);
    assert_eq!(js(&["uv", "info", &ps, "--node", "cube", "--channel", "7"], 2)["ok"], false, "no such channel");
    assert_eq!(cli(&["uv", "project", &ps, "--node", "cube", "--method", "conical"]).0, 2);
    assert_eq!(cli(&["uv", "project", &ps, "--node", "cube", "--method", "planar", "--direction", "1,2"]).0, 2);
    assert_eq!(cli(&["uv", "remove-channel", &ps, "--node", "cube", "--channel", "5"]).0, 2);
    assert_eq!(cli(&["uv", "copy-channel", &ps, "--node", "cube", "--from", "0", "--to", "6"]).0, 2);
    assert_eq!(cli(&["uv", "seams", &ps, "--node", "cube"]).0, 2, "seams needs a choice");
    assert_eq!(cli(&["uv", "export-layout", &ps, "--node", "cube", "--out", &s(&d.join("x.png")), "--size", "0"]).0, 2);
    assert_eq!(cli(&["uv", "export-layout", &ps, "--node", "cube", "--out", &s(&d.join("x.png")), "--outline", "zz"]).0, 2);
    let v = js(&["uv", "pack", &s(&d.join("car.z3d")), "--node", "x"], 3);
    assert!(v["error"].as_str().unwrap().contains("not an Upfit project"), "{v}");
}

#[test]
fn uv_cli_end_to_end_on_a_cube_project() {
    let p = project("e2e");
    let ps = s(&p);
    let d = p.parent().unwrap().to_path_buf();
    // the six sides overlap on 0..1: info reports it, --strict turns it into exit 1
    let v = js(&["uv", "info", &ps, "--node", "cube"], 0);
    assert_eq!(v["faces"], 12);
    assert!(v["overlaps"].as_array().unwrap().len() > 0);
    js(&["--strict", "uv", "info", &ps, "--node", "cube"], 1);
    // channels: paint3 reads UV1 for the livery; the fixture has 2 channels -> no missing finding
    let v = js(&["uv", "channels", &ps, "--node", "cube"], 0);
    assert!(v["channels"][1]["label"].as_str().unwrap().contains("Livery"), "{v}");
    assert_eq!(v["findings"].as_array().unwrap().len(), 0, "{v}");

    // dry run writes nothing
    let v = js(&["uv", "pack", &ps, "--node", "cube", "--dry-run"], 0);
    assert_eq!(v["changed"], true);
    assert_eq!(v["undo_steps"], 0);
    assert!(js(&["uv", "info", &ps, "--node", "cube"], 0)["overlaps"].as_array().unwrap().len() > 0);

    let v = js(&["uv", "pack", &ps, "--node", "cube", "--margin", "8", "--texture-size", "512"], 0);
    assert_eq!(v["undo_steps"], 1);
    let v = js(&["--strict", "uv", "info", &ps, "--node", "cube"], 0);
    assert_eq!(v["overlaps"].as_array().unwrap().len(), 0);

    let v = js(&["uv", "copy-channel", &ps, "--node", "cube", "--from", "0", "--to", "1"], 0);
    assert_eq!(v["label"], "Copy UV0 to UV1");
    let v = js(&["uv", "add-channel", &ps, "--node", "cube", "--copy-of", "1"], 0);
    assert_eq!(v["after"]["uv_sets"], 3);
    let v = js(&["uv", "remove-channel", &ps, "--node", "cube", "--channel", "2"], 0);
    assert_eq!(v["after"]["uv_sets"], 2);

    let v = js(&["uv", "project", &ps, "--node", "cube", "--channel", "1", "--method", "box"], 0);
    assert_eq!(v["undo_steps"], 1);
    let v = js(&["uv", "project", &ps, "--node", "cube", "--channel", "1", "--method", "planar", "--direction", "0,0,-1", "--faces", "8-9", "--no-fit"], 0);
    assert_eq!(v["changed"], true);

    let v = js(&["uv", "seams", &ps, "--node", "cube", "--from-islands"], 0);
    assert_eq!(v["changed"], true);
    let v = js(&["uv", "unwrap", &ps, "--node", "cube", "--continuous"], 0);
    assert_eq!(v["detail"]["distortion"]["flipped"], 0, "{v}");
    assert_eq!(v["detail"]["distortion"]["charts"], 6, "the cube cut at every edge = 6 flat charts: {v}");
    assert!(v["detail"]["distortion"]["mean_angle"].as_f64().unwrap() < 1e-4, "{v}");
    let v = js(&["uv", "unwrap", &ps, "--node", "cube", "--smart", "--channel", "1"], 0);
    assert_eq!(v["detail"]["distortion"]["charts"], 6, "{v}");

    // layout PNG + SVG
    let png = d.join("layout.png");
    let v = js(&["uv", "export-layout", &ps, "--node", "cube", "--out", &s(&png), "--size", "256x128"], 0);
    assert_eq!(v["format"], "png");
    let b = std::fs::read(&png).unwrap();
    assert_eq!(&b[1..4], b"PNG");
    let svg = d.join("layout.svg");
    js(&["uv", "export-layout", &ps, "--node", "#1", "--out", &s(&svg), "--material", "glass", "--no-fill"], 0);
    assert!(std::fs::read_to_string(&svg).unwrap().starts_with("<svg"));

    // the project journal holds one step per changing command
    let (pr, _) = upfit_project::Project::open_with(&p, upfit_project::OpenOptions::default()).unwrap();
    assert_eq!(pr.undo_depth(), 9);
}
