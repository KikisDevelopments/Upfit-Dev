//! `upfit-cli library ...` end to end on the radio sample (skipped when absent). Uses `--lib`
//! and `init --no-remember` only: never touches the user's settings or Documents folder.

use std::path::{Path, PathBuf};
use std::process::Command;

fn cli(args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_upfit-cli")).args(args).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

#[test]
fn library_cli_end_to_end() {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/radio.z3d");
    if !sample.is_file() {
        eprintln!("SKIP: {} not present", sample.display());
        return;
    }
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli_lib_{}_{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    // deleted at the end even when an assertion fails
    struct Rm(PathBuf);
    impl Drop for Rm {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _rm = Rm(d.clone());
    let lib = d.join("lib");
    let lib = lib.to_str().unwrap();
    let s = sample.to_str().unwrap();
    let ok = |a: &[&str]| {
        let (ok, out, err) = cli(a);
        assert!(ok, "{a:?}\n{out}\n{err}");
        (out, err)
    };
    ok(&["library", "init", lib, "--no-remember"]);
    ok(&["library", "--lib", lib, "add-base", s, "--name", "Radio car", "--author", "A", "--credit", "Base by A"]);
    ok(&["library", "--lib", lib, "add-part", s, "--name", "Radio", "--category", "radio", "--tags", "dash,comms", "--attach-bone", "chassis", "--author", "B", "--credit", "Radio by B", "--license", "no-fivem"]);
    let (out, _) = ok(&["library", "--lib", lib, "list", "--json", "--tag", "dash"]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert_eq!(v[0]["format"], 1);
    assert_eq!(v[0]["credits"]["terms"][0], "no-fivem");
    let proj = d.join("Car.upfit");
    let proj = proj.to_str().unwrap();
    ok(&["library", "--lib", lib, "new-project", "Radio car", proj]);
    let (out, _) = ok(&["library", "--lib", lib, "insert", proj, "Radio"]);
    assert!(out.contains("inserted Radio at the top level (fixed to the body)"), "{out}");
    let (out, _) = ok(&["library", "--lib", lib, "insert", proj, "Radio", "--attach-bone", "Radio mesh"]);
    assert!(out.contains("inserted Radio under "), "{out}");
    let (out, err) = ok(&["library", "--lib", lib, "credits", proj, "--format", "txt"]);
    assert!(out.find("Base by A").unwrap() < out.find("Radio by B").unwrap(), "{out}");
    assert!(err.contains("no-FiveM"), "{err}");
    let zip = d.join("radio.zip");
    ok(&["library", "--lib", lib, "export-zip", "Radio", zip.to_str().unwrap()]);
    let lib2 = d.join("lib2");
    ok(&["library", "init", lib2.to_str().unwrap(), "--no-remember"]);
    let (out, _) = ok(&["library", "--lib", lib2.to_str().unwrap(), "import-zip", zip.to_str().unwrap()]);
    assert!(out.contains("Radio"), "{out}");
    // bad input is an error, not a panic
    let (okk, _, err) = cli(&["library", "--lib", lib, "insert", proj, "no-such-asset"]);
    assert!(!okk && err.contains("not found"), "{err}");
}
