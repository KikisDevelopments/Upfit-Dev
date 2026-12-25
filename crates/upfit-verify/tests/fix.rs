//! Repairs on real files in a scratch folder: finding gone, original kept byte for byte, second
//! run changes nothing, files without a finding untouched.

use std::path::{Path, PathBuf};

use upfit_verify::{apply_fixes, fix, plan_fixes, plan_fixes_with, text, undo_fixes, verify, verify_with, Control, FixOptions, FixResult, Options, Platform, Scan, Stage};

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
fn put(root: &Path, p: &str, b: &[u8]) -> PathBuf {
    let f = root.join(p);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, b).unwrap();
    f
}
fn all(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut v = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() {
                todo.push(e.path());
            } else {
                v.push((e.path(), std::fs::read(e.path()).unwrap()));
            }
        }
    }
    v.sort();
    v
}
fn carcols(kit: u32, name: &str, siren: u32, light: u32) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<CVehicleModelInfoVarGlobal>\r\n <!-- keep me -->\r\n <Kits>\r\n  <Item>\r\n   <kitName>{name}</kitName>\r\n   <id value=\"{kit}\" />\r\n  </Item>\r\n </Kits>\r\n <Sirens>\r\n  <Item>\r\n   <id value=\"{siren}\"/>\r\n   <name>{name}</name>\r\n   <sequencerBpm value=\"{}\"/>\r\n  </Item>\r\n </Sirens>\r\n <Lights>\r\n  <Item>\r\n   <id value=\"{light}\"/>\r\n   <name>{name}</name>\r\n  </Item>\r\n </Lights>\r\n</CVehicleModelInfoVarGlobal>\r\n", 500 + name.len())
}
fn variations(model: &str, kits: &str, siren: u32, light: u32, content: &str) -> String {
    format!("<CVehicleModelInfoVariation>\n <variationData>\n  <Item>\n   <modelName>{model}</modelName>\n   <colors>\n    <Item>\n     <indices{content}>\n      0\n      1\n     </indices>\n    </Item>\n   </colors>\n   {kits}\n   <lightSettings value=\"{light}\" />\n   <sirenSettings value=\"{siren}\" />\n  </Item>\n </variationData>\n</CVehicleModelInfoVariation>\n")
}

#[test]
fn ids_are_repaired_in_every_file_and_the_originals_kept() {
    let t = scratch("ids");
    let root = t.0.join("cars");
    let bom = |s: String| [&[0xEF, 0xBB, 0xBF][..], s.as_bytes()].concat();
    // both use kit 2000, siren 180; the second also takes the game's light 3; the first has a BOM
    let a = put(&root, "one/data/carcols.meta", &bom(carcols(2000, "one_kit", 180, 230)));
    put(&root, "one/data/carvariations.meta", variations("onecar", "<kits><Item>one_kit</Item></kits>", 180, 230, " content=\"char_array\"").as_bytes());
    let b = put(&root, "two/data/carcols.meta", carcols(2000, "second_kit", 180, 3).as_bytes());
    let bv = put(&root, "two/data/carvariations.meta", variations("twocar", "<kits><Item>second_kit</Item></kits>", 180, 3, "").as_bytes());
    let before = all(&root);
    let opts = Options { platform: Some(Platform::Fivem), ..Default::default() };
    let paths = [root.clone()];
    let r = verify(&paths, &opts).unwrap();
    for id in ["id.kit.clash", "id.siren.clash", "id.light.game", "meta.array"] {
        assert!(r.findings.iter().any(|f| f.check == id && f.fixable), "{id}: {:#?}", r.findings);
    }

    // looking at the plan writes nothing
    let (_, plan) = plan_fixes(&Scan::from_paths(&paths).unwrap(), &opts);
    assert!(!plan.files.is_empty() && plan.files.iter().all(|f| !f.diff.is_empty()) && plan.refused.is_empty());
    assert_eq!(all(&root), before);

    let (after, done) = fix(&paths, &opts, &FixOptions::default()).unwrap();
    assert!(after.findings.iter().all(|f| !f.fixable), "{:#?}", after.findings);
    assert_eq!(done.written.len(), 2, "{:?}", done.written);
    for (file, copy) in &done.backups {
        let old = &before.iter().find(|(p, _)| p.to_string_lossy().replace('\\', "/").ends_with(file)).unwrap().1;
        assert_eq!(&std::fs::read(copy).unwrap(), old, "the copy is the original");
        assert!(copy.parent().unwrap().file_name().unwrap().to_string_lossy().starts_with("upfit-backup-"));
    }
    // the first pack had nothing wrong of its own: untouched, BOM included
    assert_eq!(std::fs::read(&a).unwrap(), before.iter().find(|(p, _)| *p == a).unwrap().1);
    // the second: ids changed together, nothing else
    let (s, v) = (std::fs::read_to_string(&b).unwrap(), std::fs::read_to_string(&bv).unwrap());
    let id = |s: &str, tag: &str| s.split(tag).nth(1).unwrap().split("value=\"").nth(1).unwrap().split('"').next().unwrap().parse::<u32>().unwrap();
    let (kit, siren, light) = (id(&s, "</kitName>"), id(&s, "<Sirens>"), id(&s, "<Lights>"));
    assert_eq!(s, carcols(kit, "second_kit", siren, light));
    assert_eq!(v, variations("twocar", "<kits><Item>second_kit</Item></kits>", siren, light, " content=\"char_array\""));
    assert!((1000..1024).contains(&kit) && (128..255).contains(&siren) && (218..255).contains(&light));

    // again: nothing to do, nothing written
    let now = all(&root);
    let (_, again) = fix(&paths, &opts, &FixOptions::default()).unwrap();
    assert!(again.written.is_empty() && again.backups.is_empty());
    assert_eq!(all(&root), now);
}

/// An id that is right with the limit adjuster was turned into a small one.
#[test]
fn an_adjuster_id_is_not_moved_unasked() {
    let t = scratch("adjuster");
    let root = t.0.join("cars");
    let col = put(&root, "one/data/carcols.meta", carcols(1001, "one_kit", 1500, 230).as_bytes());
    put(&root, "one/data/carvariations.meta", variations("onecar", "<kits><Item>one_kit</Item></kits>", 1500, 230, " content=\"char_array\"").as_bytes());
    let before = all(&root);
    let with = |l: Option<&str>| Options { platform: Some(Platform::Fivem), siren_limit: l.map(|l| l.parse().unwrap()), ..Default::default() };
    for l in [None, Some("32")] {
        let (r, done) = fix(&[root.clone()], &with(l), &FixOptions::default()).unwrap();
        assert!(done.written.is_empty() && done.changes.is_empty(), "{l:?}: {done:?}");
        assert_eq!(r.notes.iter().any(|n| n.contains("--siren-limit")), l.is_none());
        assert_eq!(all(&root), before);
    }
    // told that nobody has the adjuster: repaired in both files
    let (r, done) = fix(&[root.clone()], &with(Some("20")), &FixOptions::default()).unwrap();
    assert_eq!(done.written.len(), 2);
    assert!(r.findings.iter().all(|f| f.check != "id.siren.byte") && std::fs::read_to_string(&col).unwrap().contains("<id value=\"128\"/>"));
}

#[test]
fn lists_and_backup_folder() {
    let t = scratch("list");
    let f = put(&t.0, "g/dlclist.xml", b"<SMandatoryPacksData>\n\t<Paths>\n\t\t<Item>dlcpacks:/a/</Item>\n\t\t<Item>dlcpacks:/a/</Item>\n\t\t<Item>dlcpacks:/b</Item>\n\t</Paths>\n</SMandatoryPacksData>\n");
    let keep = t.0.join("keep");
    let (_, done) = fix(&[t.0.join("g")], &Options::default(), &FixOptions { backup_dir: Some(keep.clone()) }).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "<SMandatoryPacksData>\n\t<Paths>\n\t\t<Item>dlcpacks:/a/</Item>\n\t\t<Item>dlcpacks:/b/</Item>\n\t</Paths>\n</SMandatoryPacksData>\n");
    assert!(done.backups.len() == 1 && done.backups[0].1.starts_with(&keep) && std::fs::read_dir(t.0.join("g")).unwrap().count() == 1);
}

#[test]
fn a_broken_file_is_left_alone() {
    let t = scratch("broken");
    let f = put(&t.0, "p/carvariations.meta", variations("x", "<kits/>", 0, 1, "").replace(" </variationData>\n", "").as_bytes());
    let old = std::fs::read(&f).unwrap();
    let (_, done) = fix(&[t.0.join("p")], &Options::default(), &FixOptions::default()).unwrap();
    assert!(done.written.is_empty() && !done.refused.is_empty());
    assert_eq!(std::fs::read(&f).unwrap(), old);
}

/// One finding is repaired, the others and their files stay as they are; the repair
/// can be taken back, byte for byte.
#[test]
fn one_finding_is_repaired_and_taken_back() {
    let t = scratch("one");
    let root = t.0.join("cars");
    put(&root, "one/data/carcols.meta", carcols(2000, "one_kit", 180, 230).as_bytes());
    put(&root, "one/data/carvariations.meta", variations("onecar", "<kits><Item>one_kit</Item></kits>", 180, 230, " content=\"char_array\"").as_bytes());
    let col = put(&root, "two/data/carcols.meta", carcols(2000, "second_kit", 180, 3).as_bytes());
    let var = put(&root, "two/data/carvariations.meta", variations("twocar", "<kits><Item>second_kit</Item></kits>", 180, 3, "").as_bytes());
    let before = all(&root);
    let opts = Options { platform: Some(Platform::Fivem), ..Default::default() };
    let ctl = Control::default();
    let (scan, r) = verify_with(&[root.clone()], &opts, &ctl).unwrap().unwrap();
    assert_eq!(ctl.progress(), (Stage::Checking, 5, 5));
    let light = r.findings.iter().find(|f| f.check == "id.light.game").unwrap();
    assert_eq!(scan.disk(&light.file).unwrap(), col);

    let (_, plan) = plan_fixes_with(&scan, &opts, |f| f.same(light), &ctl).unwrap();
    assert_eq!((plan.changes.len(), plan.files.len()), (1, 2), "the light id in both files, nothing else: {plan:#?}");
    let mut done = FixResult::default();
    apply_fixes(&plan, &FixOptions::default(), &mut done).unwrap();
    let left = verify(&[root.clone()], &opts).unwrap();
    let ids = |r: &upfit_verify::Report| r.findings.iter().map(|f| f.check).collect::<Vec<_>>();
    assert!(!ids(&left).contains(&"id.light.game"));
    for id in ["id.kit.clash", "id.siren.clash", "meta.array"] {
        assert_eq!(ids(&left).iter().filter(|x| **x == id).count(), ids(&r).iter().filter(|x| **x == id).count(), "{id} is still there");
    }

    // back to the originals; the copies stay
    let u = undo_fixes(&done.saved);
    assert_eq!((u.restored.len(), u.refused.len()), (2, 0));
    assert!(done.saved.iter().all(|s| u.is_restored(s) && s.copy.is_file()));
    for (p, b) in &before {
        assert_eq!(&std::fs::read(p).unwrap(), b, "{}", p.display());
    }
    assert!(!all(&root).iter().any(|(p, _)| p.to_string_lossy().ends_with(".upfit-new")));

    // edited by hand after the repair: that file is left alone, the other one is restored
    let mut done = FixResult::default();
    apply_fixes(&plan, &FixOptions::default(), &mut done).unwrap();
    std::fs::write(&var, b"mine").unwrap();
    let u = undo_fixes(&done.saved);
    assert_eq!((u.restored.len(), u.refused.len()), (1, 1), "{u:?}");
    assert_eq!(std::fs::read(&var).unwrap(), b"mine");
    // and a damaged copy never replaces a file
    let mut done = FixResult::default();
    std::fs::write(&var, &before.iter().find(|(p, _)| *p == var).unwrap().1).unwrap();
    apply_fixes(&plan, &FixOptions::default(), &mut done).unwrap();
    let repaired = std::fs::read(&col).unwrap();
    std::fs::write(&done.saved.iter().find(|s| s.disk == col).unwrap().copy, b"broken").unwrap();
    assert_eq!(undo_fixes(&done.saved).refused.len(), 1);
    assert_eq!(std::fs::read(&col).unwrap(), repaired);

    // a file that changed after the plan was made is not written
    let (_, plan) = plan_fixes(&Scan::from_paths(&[root.clone()]).unwrap(), &opts);
    std::fs::write(&col, b"changed meanwhile").unwrap();
    assert!(apply_fixes(&plan, &FixOptions::default(), &mut FixResult::default()).is_err());
    assert_eq!(std::fs::read(&col).unwrap(), b"changed meanwhile");
}

/// Two folders of the same name: each file's own original is kept and comes back.
#[test]
fn folders_of_the_same_name_are_kept_apart() {
    let t = scratch("twins");
    let l = |n: &str| format!("<SMandatoryPacksData><Paths><Item>dlcpacks:/{n}</Item></Paths></SMandatoryPacksData>");
    let a = put(&t.0, "a/data/dlclist.xml", l("a").as_bytes());
    let b = put(&t.0, "b/data/dlclist.xml", l("b").as_bytes());
    for paths in [vec![t.0.join("a/data"), t.0.join("b/data")], vec![a.clone(), b.clone()]] {
        let (_, plan) = plan_fixes(&Scan::from_paths(&paths).unwrap(), &Options::default());
        assert_eq!(plan.files.iter().map(|f| f.file.as_str()).collect::<Vec<_>>(), ["data (2)/dlclist.xml", "data/dlclist.xml"]);
        let mut done = FixResult::default();
        apply_fixes(&plan, &FixOptions { backup_dir: Some(t.0.join("keep")) }, &mut done).unwrap();
        assert_eq!(done.saved.len(), 2);
        assert_eq!(undo_fixes(&done.saved).restored.len(), 2);
        assert_eq!((std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap()), (l("a").into_bytes(), l("b").into_bytes()));
    }
}

#[test]
fn a_run_can_be_cancelled() {
    let t = scratch("cancel");
    for i in 0..60 {
        put(&t.0, &format!("p/data/{i}/handling.meta"), b"<CHandlingDataMgr><HandlingData/></CHandlingDataMgr>");
    }
    // before it starts: nothing comes back
    let ctl = Control::default();
    ctl.cancel();
    assert!(verify_with(&[t.0.clone()], &Options::default(), &ctl).unwrap().is_none());
    // while it runs: 60 files at 50 ms would take seconds
    let ctl = std::sync::Arc::new(Control::default());
    ctl.slow(50);
    let (c2, p) = (ctl.clone(), t.0.clone());
    let w = std::thread::spawn(move || verify_with(&[p], &Options::default(), &c2).unwrap().is_none());
    while ctl.progress().1 < 3 {
        std::thread::yield_now();
    }
    let at = std::time::Instant::now();
    ctl.cancel();
    assert!(w.join().unwrap(), "cancelled");
    assert!(at.elapsed().as_millis() < 1500, "{:?}", at.elapsed());
}

#[test]
fn excerpts_are_bounded() {
    let t = scratch("excerpt");
    let f = put(&t.0, "a.meta", b"one\r\n\ttwo\r\nthree\r\nfour");
    let e = text::excerpt(&f, 2, 1, 1).unwrap();
    assert_eq!(e.lines, [(1, "one".to_string()), (2, " two".into()), (3, "three".into())]);
    assert_eq!(text::excerpt(&f, 0, 0, 1).unwrap().lines.len(), 1, "a finding about the whole file shows its start");
    assert!(text::excerpt(&f, 900, 1, 3).unwrap().lines.is_empty());
    let long = format!("{}HERE{}", "x".repeat(3_000_000), "y".repeat(3_000_000));
    let f = put(&t.0, "b.meta", long.as_bytes());
    let e = text::excerpt(&f, 1, 3_000_001, 4).unwrap();
    assert!(e.lines[0].1.contains("HERE") && e.lines[0].1.len() < 300);
    assert!(text::excerpt(&put(&t.0, "c.meta", b"RSC7\0\0\0\x01"), 1, 1, 1).is_err());
}
