//! The consolidated CLI end to end. Every new command with `--json` parsed here, exit
//! codes (0 ok / 1 strict findings / 2 usage / 3 failure), `launch-test` stays a stub, and
//! `docs/cli.md` is in sync with the built-in help (every subcommand documented). Uses
//! samples/basevertex.z3d (gitignored; the sample parts skip when absent). Scratch only below
//! CARGO_TARGET_TMPDIR; the library is always passed with --lib (never the user's settings).

use std::path::{Path, PathBuf};
use std::process::Command;

fn cli(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_upfit-cli")).args(args).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

/// Run with --json, expect `code`, parse stdout.
fn js(args: &[&str], code: i32) -> serde_json::Value {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    let (c, out, err) = cli(&a);
    assert_eq!(c, code, "{a:?}\nstdout: {out}\nstderr: {err}");
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{a:?}: stdout is not one JSON document ({e}):\n{out}"))
}

fn scratch(tag: &str) -> TmpDir {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli36_{tag}_{}_{t}", std::process::id()));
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


fn sample() -> Option<PathBuf> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/basevertex.z3d");
    if p.is_file() {
        Some(p)
    } else {
        eprintln!("SKIP: {} not present", p.display());
        None
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// docs/cli.md describes the default build on Windows. Elsewhere `install` and `uninstall` are left out.
#[cfg(all(windows, feature = "export-lock"))]
#[test]
fn cli_docs_in_sync() {
    let (c, out, _) = cli(&["gen-docs"]);
    assert_eq!(c, 0);
    let doc = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/cli.md")).expect("docs/cli.md");
    assert_eq!(doc.replace("\r\n", "\n"), out.replace("\r\n", "\n"), "docs/cli.md is stale: run `upfit-cli gen-docs > docs/cli.md`");
    // every (visible) subcommand, at every level, has a section
    for path in [
        "export", "export-vehicle", "validate", "verify", "package", "batch", "health", "library", "library insert", "install", "uninstall",
        "preset list", "preset show", "preset save", "preset preview", "preset apply", "preset export-zip", "preset import-zip", "preset park",
        "meta show", "meta get", "meta set", "meta init", "lighting show", "lighting export-carcols", "lighting import-carcols", "lighting apply-preset",
        "project info", "project history", "project undo-to", "project notes", "z3d dump", "export-glb",
    ] {
        assert!(doc.contains(&format!("`upfit-cli {path}`")), "docs/cli.md lacks `upfit-cli {path}`");
    }
    // developer commands work, but no help and no reference shows them
    let (_, help, _) = cli(&["--help"]);
    for dev in ["launch-test", "verdict", "bisect-build", "gta_run_test", "STUB"] {
        assert!(!doc.contains(dev) && !help.contains(dev), "{dev} is public");
    }
    // walk the help tree itself: nothing undocumented
    let (_, top, _) = cli(&["--help"]);
    let cmds: Vec<String> = top.lines().skip_while(|l| !l.starts_with("Commands:")).skip(1).take_while(|l| l.starts_with("  ")).filter_map(|l| l.split_whitespace().next().map(str::to_string)).filter(|c| c != "help").collect();
    assert!(cmds.len() >= 18, "{cmds:?}");
    for c in cmds {
        assert!(doc.contains(&format!("`upfit-cli {c}`")), "docs/cli.md lacks {c}");
    }
}

#[test]
fn cli_exit_codes_and_errors() {
    assert_eq!(cli(&["no-such-command"]).0, 2, "usage error");
    assert_eq!(cli(&["batch"]).0, 2, "missing required argument");
    let d = scratch("exit");
    let v = js(&["project", "info", "--no-such-flag"], 2);
    assert!(v["ok"] == false && v["error"].as_str().unwrap().contains("--no-such-flag"), "{v}");
    let v = js(&["project", "info", &s(&d.join("missing.upfit"))], 3);
    assert_eq!(v["ok"], false);
    assert!(v["error"].as_str().unwrap().contains("missing.upfit"));
    #[cfg(windows)]
    launch_test_is_a_stub(&d);
}

#[cfg(windows)]
fn launch_test_is_a_stub(d: &Path) {
    // launch-test is a stub: prints the harness command, ran = false, nothing installed
    let gta = d.join("fakegta");
    std::fs::create_dir_all(gta.join("lml")).unwrap();
    std::fs::write(gta.join("GTA5.exe"), b"").unwrap();
    let pkg = d.join("pkg/lml/carx");
    std::fs::create_dir_all(pkg.join("stream")).unwrap();
    std::fs::write(pkg.join("install.xml"), "<EasyInstall/>").unwrap();
    let v = js(&["launch-test", &s(&pkg), "--spawn", "carx", "--gta", &s(&gta), "--park-dir", &s(&d.join("parked")), "--auto-spawn"], 0);
    assert_eq!((v["stub"].as_bool(), v["ran"].as_bool()), (Some(true), Some(false)));
    assert!(v["harness"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("gta_run_test.sh")));
    assert!(!gta.join("lml/carx").exists(), "launch-test installed nothing");
}

#[test]
fn cli_new_commands_end_to_end() {
    let Some(z) = sample() else { return };
    let d = scratch("e2e");
    let z = s(&z);
    // export (new name) + alias
    let v = js(&["export", &z, "--out", &s(&d.join("exp")), "--name", "bvcli"], 0);
    assert_eq!(v["validation"]["errors"], 0);
    assert!(v["files"].as_array().unwrap().iter().any(|f| f["file"] == "bvcli.yft"));
    let (c, out, _) = cli(&["export-vehicle", &z, &s(&d.join("exp_old")), "--name", "bvold"]);
    assert_eq!(c, 0, "{out}");
    assert!(d.join("exp_old/bvold_hi.yft").is_file());
    // validate --json
    let v = js(&["validate", &s(&d.join("exp"))], 0);
    assert!(v["files"].as_array().unwrap().len() >= 3);
    let w = v["warnings"].as_u64().unwrap();
    assert_eq!(cli(&["--strict", "validate", &s(&d.join("exp"))]).0, if w > 0 { 1 } else { 0 });

    // a project to work on: library base -> new project
    let lib = s(&d.join("lib"));
    js(&["library", "init", &lib, "--no-remember"], 0);
    js(&["library", "--lib", &lib, "add-base", &z, "--name", "Bar car", "--author", "A", "--credit", "Base by A"], 0);
    let proj = s(&d.join("Car.upfit"));
    js(&["library", "--lib", &lib, "new-project", "Bar car", &proj], 0);
    let proj2 = s(&d.join("Car2.upfit"));
    js(&["library", "--lib", &lib, "new-project", "Bar car", &proj2], 0);

    // meta init / get / set (one undo step) / show
    let v = js(&["meta", "init", &proj, "--name", "bvproj"], 0);
    assert_eq!(v["created"], true);
    js(&["meta", "init", &proj2, "--name", "bvproj2"], 0);
    // display names: one undo step, empty text = not set
    let v = js(&["meta", "names", &proj2, "--display", "Cruiser", "--make", "Acme"], 0);
    assert_eq!((v["display"].as_str(), v["make_key"].as_str(), v["game_name"].as_str()), (Some("Cruiser"), Some("ACME"), Some("BVPROJ2")));
    let depth = v["undo_depth_after"].as_u64().unwrap();
    let v = js(&["meta", "names", &proj2, "--display", "", "--make", ""], 0);
    assert_eq!((v["display"].as_str(), v["make_key"].as_str(), v["undo_depth_after"].as_u64()), (Some(""), Some(""), Some(depth + 1)));
    let v = js(&["meta", "get", &proj, "handling.meta", "fMass"], 0);
    assert!(v["value"].as_str().is_some());
    let v = js(&["meta", "set", &proj, "handling.meta", "fMass", "2222.000000"], 0);
    assert_eq!(v["changes"].as_array().unwrap().len(), 1);
    assert_eq!(js(&["meta", "get", &proj, "handling.meta", "fMass"], 0)["value"], "2222.000000");
    assert_eq!(js(&["meta", "set", &proj, "handling.meta", "fNoSuchField", "1"], 3)["ok"], false);
    let v = js(&["meta", "show", &proj, "--file", "vehicles.meta"], 0);
    assert!(v["vehicles.meta"].as_str().unwrap().contains("bvproj"));

    // project info / history / undo-to
    let v = js(&["project", "info", &proj], 0);
    assert_eq!(v["model"], "bvproj");
    assert_eq!(v["library_base"], "Bar car");
    let h = js(&["project", "history", &proj], 0);
    let depth = h["undo_depth"].as_u64().unwrap();
    assert!(depth >= 3, "{h}");
    assert!(h["undo"].as_array().unwrap().last().unwrap().as_str().unwrap().contains("fMass"));
    let v = js(&["project", "undo-to", &proj, &(depth - 1).to_string()], 0);
    assert_eq!(v["steps"], -1);
    assert_ne!(js(&["meta", "get", &proj, "handling.meta", "fMass"], 0)["value"], "2222.000000", "undo-to took the fMass edit back");
    js(&["project", "undo-to", &proj, &depth.to_string()], 0);
    assert_eq!(js(&["meta", "get", &proj, "handling.meta", "fMass"], 0)["value"], "2222.000000", "and redo restores it");

    // lighting: import a carcols setting, show, export
    let cc = d.join("carcols.meta");
    std::fs::write(&cc, upfit_meta::template::carcols_fallback("bvproj", 140)).unwrap();
    let v = js(&["lighting", "import-carcols", &proj, &s(&cc)], 0);
    assert!(v["preview"]["changes"].as_array().unwrap().iter().any(|c| c["target_kind"] == "scene_prop"));
    let v = js(&["lighting", "show", &proj], 0);
    assert_eq!(v["siren_setting"]["id"], 0, "imported rows, project id stays automatic (0)");
    assert_eq!(v["siren_limit"], 20);
    let out = d.join("out_carcols.meta");
    js(&["lighting", "export-carcols", &proj, "--out", &s(&out)], 0);
    assert!(upfit_meta::carcols::CarcolsFile::parse(&std::fs::read_to_string(&out).unwrap()).unwrap().sirens().unwrap().len() == 1);

    // presets: save (lighting + meta) -> list -> preview -> apply -> zip round trip
    let v = js(&["preset", "--lib", &lib, "save", &proj, "--kind", "lighting", "--name", "Bar lights", "--author", "A", "--credit", "Lights by A"], 0);
    assert_eq!(v["kind"], "lighting");
    js(&["preset", "--lib", &lib, "save", &proj, "--kind", "meta", "--name", "Heavy", "--fields", "handling.meta:fMass"], 0);
    let v = js(&["preset", "--lib", &lib, "list"], 0);
    assert_eq!(v.as_array().unwrap().len(), 2);
    assert_eq!(js(&["preset", "--lib", &lib, "list", "--kind", "meta"], 0).as_array().unwrap().len(), 1);
    let pv = js(&["preset", "--lib", &lib, "preview", &proj2, "Heavy"], 0);
    assert_eq!(pv["changes"].as_array().unwrap().len(), 1);
    let ap = js(&["preset", "--lib", &lib, "apply", &proj2, "Heavy"], 0);
    assert_eq!(ap["preview"]["changes"], pv["changes"], "preview == apply");
    assert_eq!(ap["undo_depth_after"].as_u64().unwrap(), ap["undo_depth_before"].as_u64().unwrap() + 1);
    assert_eq!(js(&["meta", "get", &proj2, "handling.meta", "fMass"], 0)["value"], "2222.000000");
    js(&["lighting", "apply-preset", &proj2, "Bar lights", "--lib", &lib], 0);
    let zip = s(&d.join("lights.zip"));
    js(&["preset", "--lib", &lib, "export-zip", "Bar lights", &zip], 0);
    let lib2 = s(&d.join("lib2"));
    js(&["library", "init", &lib2, "--no-remember"], 0);
    let v = js(&["preset", "--lib", &lib2, "import-zip", &zip], 0);
    assert_eq!(v["name"], "Bar lights");
    assert_eq!(js(&["preset", "--lib", &lib2, "show", "Bar lights"], 0)["kind"], "lighting");

    // health: --json, --export, --strict, thresholds override
    let v = js(&["health", &proj], 0);
    assert!(v["findings"].as_array().unwrap().iter().all(|f| f["source"].as_str().is_some_and(|x| !x.is_empty())));
    let v = js(&["health", &proj, "--export"], 0);
    assert!(!v["buffers"].as_array().unwrap().is_empty() && !v["files"].as_array().unwrap().is_empty());
    let n_warn = v["findings"].as_array().unwrap().iter().filter(|f| f["severity"] != "info").count();
    assert_eq!(cli(&["--strict", "--quiet", "health", &proj]).0, if n_warn > 0 { 1 } else { 0 });
    let th = d.join("th.json");
    std::fs::write(&th, r#"{"bones_max": {"value": 1, "source": "test"}}"#).unwrap();
    let v = js(&["health", &proj, "--thresholds", &s(&th)], 0);
    let b = v["findings"].as_array().unwrap().iter().find(|f| f["id"] == "bones.count").unwrap().clone();
    assert_eq!((b["reference"].as_f64(), b["source"].as_str(), b["severity"].as_str()), (Some(1.0), Some("test"), Some("warning")));
    js(&["health", &s(&d.join("exp")), "--name", "bvcli"], 0);

    // package + batch: same bytes for one project
    js(&["package", &proj, "--out", &s(&d.join("pkg"))], 0);
    let v = js(&["batch", &proj, "--out", &s(&d.join("batch"))], 0);
    assert_eq!(v["counts"]["failed"], 0);
    assert_eq!(v["items"][0]["name"], "bvproj");
    for f in ["lml/bvproj/stream/bvproj.yft", "lml/bvproj/data/carcols.meta", "fivem/bvproj/fxmanifest.lua", "lml/bvproj/install.xml", "bvproj_hi.yft"] {
        assert_eq!(std::fs::read(d.join("pkg").join(f)).unwrap(), std::fs::read(d.join("batch/bvproj").join(f)).unwrap(), "{f}");
    }
    let v = js(&["batch", &proj, "--out", &s(&d.join("batch"))], 0);
    assert_eq!(v["counts"]["skipped"], 1, "second run skips");
    let v = js(&["batch", &proj, &proj2, "--out", &s(&d.join("batch")), "--force", "--fivem-pack", "pack"], 0);
    assert_eq!(v["counts"]["skipped"], 0);
    assert_eq!(v["fivem_pack"]["cars"].as_array().unwrap().len(), 2);
    // a broken input: exit 3, the others still built
    let broken = d.join("broken.upfit");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("scene.json"), "nope").unwrap();
    let v = js(&["batch", &proj, &s(&broken), "--out", &s(&d.join("batch2"))], 3);
    assert_eq!((v["counts"]["failed"].as_u64(), v["items"].as_array().unwrap().len()), (Some(1), 2));
    // library insert on the virtual roof point
    js(&["library", "--lib", &lib, "add-part", &z, "--name", "Bar", "--attach-bone", "roof", "--author", "B", "--credit", "Bar by B"], 0);
    let v = js(&["library", "--lib", &lib, "insert", &proj, "Bar"], 0);
    assert_eq!(v["undo_depth_after"].as_u64().unwrap(), v["undo_depth_before"].as_u64().unwrap() + 1);
    assert!(v["virtual_point"].as_str().is_some_and(|p| p.starts_with("roof")), "{v}");
}

/// `carcols.meta` of car `name` with a scaleFactor its format cannot hold in the first siren.
fn odd_carcols(name: &str) -> String {
    let t = upfit_meta::template::carcols_fallback(name, 140);
    let a = t.find("<scaleFactor value=\"").unwrap() + 20;
    let b = a + t[a..].find('"').unwrap();
    format!("{}0.01{}", &t[..a], &t[b..])
}

/// A siren value Upfit had to adjust is said once by every command that takes the file, and the file stays as it is.
#[test]
fn an_adjusted_siren_value_is_said_once() {
    let Some(z) = sample() else { return };
    let z = s(&z);
    let d = scratch("notes");
    let cc = d.join("carcols.meta");
    let odd = odd_carcols("bvnote");
    std::fs::write(&cc, &odd).unwrap();
    let once = |what: &str, args: &[&str], file: &str| {
        let (c, out, err) = cli(args);
        assert_eq!(c, 0, "{what}\n{out}\n{err}");
        let said: Vec<&str> = out.lines().chain(err.lines()).filter(|l| l.contains("scaleFactor is \"0.01\"")).collect();
        assert_eq!(said.len(), 1, "{what}: {said:?}");
        assert!(said[0].contains("warning: ") && said[0].contains(file) && said[0].contains("siren setting 140, siren 1: "), "{what}: {}", said[0]);
    };

    let lib = s(&d.join("lib"));
    js(&["library", "init", &lib, "--no-remember"], 0);
    js(&["library", "--lib", &lib, "add-base", &z, "--name", "Bar car", "--author", "A", "--credit", "Base by A"], 0);
    let proj = s(&d.join("Car.upfit"));
    js(&["library", "--lib", &lib, "new-project", "Bar car", &proj], 0);
    once("lighting import-carcols", &["lighting", "import-carcols", &proj, &s(&cc)], &s(&cc));

    once("package of a .z3d with --meta", &["package", &z, "--name", "bvnote", "--meta", &s(&cc), "--out", &s(&d.join("z3d"))], "carcols.meta");
    let car = d.join("car");
    js(&["export", &z, "--out", &s(&car), "--name", "bvnote"], 0);
    std::fs::write(car.join("carcols.meta"), &odd).unwrap();
    once("package of an exported folder", &["package", &s(&car), "--out", &s(&d.join("folder"))], "carcols.meta");
    // through the import: the same route, not a second line
    once("package of a .yft", &["package", &s(&car.join("bvnote.yft")), "--out", &s(&d.join("yft"))], "carcols.meta");
    assert_eq!(std::fs::read_to_string(&cc).unwrap(), odd, "the user's file");
}
