//! `upfit-cli verify` end to end: exit codes, --json, --fix with a backup, --dry-run.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn scratch(tag: &str) -> Tmp {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("verify_{tag}_{}_{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    Tmp(d)
}
fn cli(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_upfit-cli")).args(args).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}
fn js(args: &[&str], code: i32) -> serde_json::Value {
    let mut a = vec!["--json"];
    a.extend(args);
    let (c, o, e) = cli(&a);
    assert_eq!(c, code, "{a:?}\n{o}\n{e}");
    serde_json::from_str(&o).unwrap_or_else(|x| panic!("{x}: {o}"))
}
fn put(d: &Path, n: &str, t: &str) -> String {
    let p = d.join(n);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, t).unwrap();
    p.to_string_lossy().into_owned()
}
const GOOD: &str = "<CHandlingDataMgr>\n <HandlingData>\n  <Item type=\"CHandlingData\">\n   <handlingName>MYCAR</handlingName>\n   <fMass value=\"1800.0\" />\n  </Item>\n </HandlingData>\n</CHandlingDataMgr>\n";
const LIST: &str = "<SMandatoryPacksData>\n <Paths>\n  <Item>dlcpacks:/a</Item>\n </Paths>\n</SMandatoryPacksData>\n";

#[test]
fn exit_codes_and_json() {
    let t = scratch("codes");
    let good = put(&t.0, "good/handling.meta", GOOD);
    let warn = put(&t.0, "warn/handling.meta", &GOOD.replace("1800.0", "heavy"));
    let bad = put(&t.0, "bad/handling.meta", &GOOD.replace("</handlingName>", "</handlingNam>"));
    let r = js(&["verify", &good], 0);
    assert_eq!(r["counts"], serde_json::json!({"errors": 0, "warnings": 0, "infos": 0}));
    assert!(r["promise"].as_str().unwrap().contains("does not mean the game cannot crash"));
    js(&["verify", &warn], 0);
    js(&["--strict", "verify", &warn], 1);
    let r = js(&["verify", &bad], 2);
    let f = &r["findings"][0];
    assert_eq!((f["check"].as_str(), f["severity"].as_str(), f["line"].as_u64()), (Some("file.tree_strict"), Some("error"), Some(4)));
    // hiding a level or a check
    assert!(js(&["verify", &warn, "--min-severity", "error"], 0)["findings"].as_array().unwrap().is_empty());
    js(&["verify", &bad, "--skip", "file.*"], 0);
    js(&["verify", &bad, "--only", "link.*"], 0);
    assert_eq!(cli(&["verify", &bad, "--only", "no.such"]).0, 3);
    assert_eq!(cli(&["verify"]).0, 2);
    assert_eq!(cli(&["verify", &t.0.join("none").to_string_lossy()]).0, 3);
    // words for people
    let (c, o, _) = cli(&["verify", &bad]);
    assert!(c == 2 && ["ERROR line 4", "In game:", "Fix:", "Upfit research", "does not mean the game cannot crash"].iter().all(|w| o.contains(w)), "{o}");
    let (c, o, _) = cli(&["--quiet", "verify", &good]);
    assert!(c == 0 && o.is_empty(), "{o}");
    // an archive is never an error, but it is mentioned
    put(&t.0, "rpf/dlc.rpf", "RPF7");
    let (c, o, _) = cli(&["verify", &t.0.join("rpf").to_string_lossy()]);
    assert!(c == 0 && o.contains("NOTHING WAS CHECKED") && o.contains("packed archives (.rpf) that are damaged, or no GTA V archives: not read"), "{o}");
}

#[test]
fn lists_every_check() {
    let r = js(&["verify", "--list-checks"], 0);
    assert!(r["checks"].as_array().unwrap().len() > 50 && !r["not_covered"].as_array().unwrap().is_empty());
}

#[test]
fn dry_run_then_fix() {
    let t = scratch("fix");
    let f = put(&t.0, "p/dlclist.xml", LIST);
    let dir = t.0.join("p").to_string_lossy().into_owned();
    let (_, o, _) = cli(&["verify", &dir, "--dry-run"]);
    assert!(o.contains("Would change") && o.contains("+    3   <Item>dlcpacks:/a/</Item>"), "{o}");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), LIST);
    let r = js(&["verify", &dir, "--fix"], 0);
    assert_eq!(r["fix"]["result"]["written"].as_array().unwrap().len(), 1);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), LIST.replace("/a<", "/a/<"));
    assert_eq!(std::fs::read_to_string(r["fix"]["result"]["backups"][0][1].as_str().unwrap()).unwrap(), LIST);
    assert!(js(&["verify", &dir, "--fix"], 0)["fix"]["result"]["written"].as_array().unwrap().is_empty());
}

/// A made-up game folder; nothing in it is changed.
#[test]
fn too_many_addon_cars_in_a_game_folder() {
    let t = scratch("room");
    put(&t.0, "gta/GTA5.exe", "");
    let car = |n: usize| {
        put(&t.0, &format!("gta/lml/car{n}/install.xml"), "<EasyInstall/>");
        put(&t.0, &format!("gta/lml/car{n}/data/vehicles.meta"), &format!("<CVehicleModelInfo__InitDataList><InitDatas><Item><modelName>mycar{n}</modelName></Item></InitDatas></CVehicleModelInfo__InitDataList>"));
    };
    (0..3).for_each(car);
    let game = t.0.join("gta").to_string_lossy().into_owned();
    let args = ["verify", game.as_str(), "--only", "game.addon_cars"];
    assert!(js(&args, 0)["findings"].as_array().unwrap().is_empty());
    car(3);
    let r = js(&args, 0);
    assert_eq!((r["counts"]["warnings"].as_u64(), r["findings"][0]["file"].as_str()), (Some(1), Some("gta/")));
    js(&[&["--strict"], &args[..]].concat(), 1);
    let (_, o, _) = cli(&args);
    assert!(["WARNING whole folder", "4 add-on cars in lml", "room for about 3", "rule of thumb"].iter().all(|w| o.contains(w)), "{o}");
    // even --fix leaves the game alone
    assert!(js(&[&args[..], &["--fix"]].concat(), 0)["fix"]["result"]["written"].as_array().unwrap().is_empty());
}

/// A `dlc.rpf` is checked like the folder it was made from. Nothing is written into it.
#[test]
fn a_dlc_rpf_gets_findings() {
    let t = scratch("rpf");
    let bad = GOOD.replace("</handlingName>", "</handlingNam>");
    put(&t.0, "in/data/handling.meta", &GOOD.replace("1800.0", "heavy"));
    put(&t.0, "in/x64/inner.rpf/handling.meta", &bad);
    put(&t.0, "in/dlclist.xml", LIST);
    let (dir, rpf) = (t.0.join("in").to_string_lossy().into_owned(), t.0.join("p/dlc.rpf"));
    std::fs::create_dir_all(rpf.parent().unwrap()).unwrap();
    let at = rpf.to_string_lossy().into_owned();
    assert_eq!(cli(&["rpf", "build", &dir, "--out", &at]).0, 0);
    let before = std::fs::read(&rpf).unwrap();
    let checks = |r: &serde_json::Value| r["findings"].as_array().unwrap().iter().map(|f| f["check"].as_str().unwrap().to_string()).collect::<std::collections::BTreeSet<_>>();
    let folder = t.0.join("p").to_string_lossy().into_owned();
    for path in [&at, &folder] {
        let r = js(&["verify", path], 2);
        assert_eq!(checks(&r), checks(&js(&["verify", &dir], 2)));
        let files: Vec<&str> = r["findings"].as_array().unwrap().iter().filter_map(|f| f["file"].as_str()).collect();
        assert!(files.contains(&"p/dlc.rpf/x64/inner.rpf/handling.meta") && files.contains(&"p/dlc.rpf/data/handling.meta"), "{files:?}");
    }
    let (c, o, _) = cli(&["verify", &at]);
    assert!(c == 2 && o.contains("p/dlc.rpf/x64/inner.rpf/handling.meta") && o.contains("3 files checked") && !o.contains(".rpf): not read"), "{o}");
    let r = js(&["verify", &folder, "--fix"], 2);
    assert!(r["fix"]["result"]["written"].as_array().unwrap().is_empty() && std::fs::read(&rpf).unwrap() == before);
    // encrypted: left out, with what to do about it
    let mut b = before;
    b[12..16].copy_from_slice(&0x0FFF_FFF9u32.to_le_bytes());
    std::fs::write(&rpf, b).unwrap();
    let (c, o, _) = cli(&["verify", &at]);
    assert!(c == 0 && o.contains("encrypted with AES") && o.contains("add --gta"), "{o}");
    assert_eq!(cli(&["verify", &at, "--gta", &folder]).0, 3, "no GTA5.exe there");
}
