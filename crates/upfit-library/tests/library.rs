//! Asset Library core: base copy-on-create (base never touched), part insert as ONE
//! undo step (undo byte-identical, redo, crash replay, save/reopen), texture dedupe, siren
//! auto-shift + rows, zip round trip, search. Samples (gitignored) are skipped when absent.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use upfit_library::*;
use upfit_project::Project;
use upfit_scene::{Node, NodeKind, Scene};

fn tmp(name: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-library").join(format!("{name}-{}-{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[path = "../../upfit-limits/support/samples.rs"]
mod samples;

fn sample(name: &str) -> Option<Scene> {
    let p = samples::file(name)?;
    let z = upfit_z3d::Z3dFile::read(&p).unwrap();
    let pr = upfit_z3d::Project::load(&z);
    Some(upfit_z3d::project_to_scene(&z, &pr))
}

/// relative path -> bytes hash for every file below `dir`.
fn tree(dir: &Path) -> BTreeMap<String, u128> {
    let mut out = BTreeMap::new();
    fn rec(base: &Path, d: &Path, out: &mut BTreeMap<String, u128>) {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                rec(base, &p, out);
            } else {
                let b = std::fs::read(&p).unwrap();
                out.insert(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"), xxhash_rust::xxh3::xxh3_128(&b));
            }
        }
    }
    rec(dir, dir, &mut out);
    out
}

/// scene.json after a save, without the journal state / id counter (which legitimately move on).
fn doc(p: &mut Project) -> String {
    p.save().unwrap();
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(p.root().join("scene.json")).unwrap()).unwrap();
    let o = v.as_object_mut().unwrap();
    o.remove("state");
    o.remove("next_node_id");
    serde_json::to_string_pretty(&v).unwrap()
}

fn credits(author: &str, line: &str) -> Credits {
    Credits { author: author.into(), credit_line: line.into(), source_url: format!("https://example.com/{author}"), terms: vec![LicenseTerm::Free], ..Default::default() }
}

fn lightbar_draft() -> AssetDraft {
    AssetDraft {
        name: "Basevertex lightbar".into(),
        section: Section::Universal,
        category: "lightbar".into(),
        tags: vec!["LED".into(), "slicktop, roof".into()],
        attach: Some(Attach { bone: "chassis".into(), offset: [0.0, -0.2, 1.45], rotation_deg: [0.0, 0.0, 0.0] }),
        credits: credits("Bar Author", "Lightbar by Bar Author — do not reupload"),
        ..Default::default()
    }
}

#[test]
fn base_is_copied_never_touched() {
    let Some(car) = sample("car.z3d") else { return };
    let dir = tmp("base");
    let lib = Library::create(dir.join("lib"), "test").unwrap();
    let base = lib
        .save_base(&car, AssetDraft { name: "Cruiser".into(), credits: credits("Car Author", "Acme Cruiser by Car Author"), provenance: Provenance { source_file: "car.z3d".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    assert_eq!((base.section, base.version, base.format), (Section::Base, 1, 1));
    assert_eq!(base.stats.nodes, car.nodes.len());
    let entry = lib.get(&base.id).unwrap();
    let before = tree(&entry.dir);
    // asset.json is human-readable, versioned
    let text = std::fs::read_to_string(entry.dir.join("asset.json")).unwrap();
    assert!(text.contains("\"format\": 1") && text.contains("\"credit_line\": \"Acme Cruiser by Car Author\""), "{text}");

    let mut p = lib.new_project_from_base(&base.id, dir.join("Car.upfit")).unwrap();
    assert_eq!(p.scene().nodes.len(), car.nodes.len());
    let rec: UsedAsset = serde_json::from_str(p.scene().prop(PROP_BASE).unwrap()).unwrap();
    assert_eq!((rec.asset_id.clone(), rec.credits.author.as_str()), (base.id.clone(), "Car Author"));
    // the base credit undoes like any edit, and comes back with redo
    assert!(p.can_undo());
    // edit the project hard: rename, delete, insert, save, gc
    let id0 = p.node_id(1).unwrap();
    p.rename(id0, "renamed_in_project").unwrap();
    p.delete_node(p.node_id(2).unwrap()).unwrap();
    p.save().unwrap();
    p.gc().unwrap();
    drop(p);
    let p2 = Project::open(dir.join("Car.upfit")).unwrap();
    assert_eq!(credits_for(&p2).base.unwrap().asset_id, base.id);
    // the base folder is byte-unchanged and still loads
    assert_eq!(tree(&entry.dir), before, "base folder modified by a project operation");
    assert_eq!(lib.load_scene(&base.id).unwrap().nodes.len(), car.nodes.len());
    // a second project from the same base is independent
    let p3 = lib.new_project_from_base(&base.id, dir.join("Car2.upfit")).unwrap();
    assert_eq!(p3.scene().nodes[1].name, car.nodes[1].name);
    assert_eq!(tree(&entry.dir), before);
    // a part is not a base
    assert!(lib.search(&Query { section: Some(Section::Base), ..Default::default() }).len() == 1);
}

#[test]
fn insert_part_is_one_undo_step() {
    let (Some(car), Some(bar)) = (sample("car.z3d"), sample("basevertex.z3d")) else { return };
    let dir = tmp("insert");
    let lib = Library::create(dir.join("lib"), "test").unwrap();
    let base = lib.save_base(&car, AssetDraft { name: "Cruiser".into(), credits: credits("Car Author", "CAR"), ..Default::default() }).unwrap();
    let all: Vec<usize> = bar.roots.clone();
    let part = lib.save_part(&bar, &all, lightbar_draft()).unwrap();
    assert_eq!(part.tags, vec!["led", "slicktop", "roof"]);
    assert_eq!(part.section, Section::Universal);
    let part_dir = lib.get(&part.id).unwrap().dir;
    let part_before = tree(&part_dir);
    let base_before = tree(&lib.get(&base.id).unwrap().dir);
    // search / filter
    assert_eq!(lib.search(&Query { text: "lightbar".into(), ..Default::default() }).len(), 1);
    assert_eq!(lib.search(&Query { tags: vec!["roof".into()], category: Some("lightbar".into()), ..Default::default() }).len(), 1);
    assert_eq!(lib.search(&Query { author: Some("bar".into()), section: Some(Section::Universal), ..Default::default() }).len(), 1);
    assert_eq!(lib.search(&Query { text: "lightbar nosuchword".into(), ..Default::default() }).len(), 0);

    let proj = dir.join("Car.upfit");
    let mut p = lib.new_project_from_base(&base.id, &proj).unwrap();
    let doc0 = doc(&mut p);
    let depth0 = p.undo_depth();
    let nodes0 = p.scene().nodes.len();
    let res = lib.insert_asset(&mut p, &part.id, &InsertOptions::default()).unwrap();
    assert_eq!(p.undo_depth(), depth0 + 1, "insert must be ONE undo step");
    assert_eq!(p.undo_label().as_deref(), Some(res.label.as_str()));
    assert_eq!((res.attached_to.as_deref(), res.placed_at.as_deref()), (None, Some("chassis")));
    assert!(!res.roots.is_empty() && res.nodes.len() == p.scene().nodes.len() - nodes0);
    eprintln!("insert: {} nodes, {} meshes, {} materials (+{} reused), {} textures (+{} reused), {} blob bytes", res.import.nodes_added, res.import.meshes_added, res.import.materials_added, res.import.materials_reused, res.import.textures_added, res.import.textures_reused, res.import.blob_bytes_written);
    // at the top level, where the stored offset from the chassis puts it
    let ri = p.node_index(res.roots[0]).unwrap();
    let chassis = p.scene().nodes.iter().position(|n| n.name == "chassis").unwrap();
    assert_eq!(p.scene().nodes[ri].parent, None);
    let put = p.scene().world_transform(chassis).transform_point3(glam::Vec3::new(0.0, -0.2, 1.45));
    let own = lib.load_scene(&part.id).unwrap();
    let first = own.roots.iter().flat_map(|&r| if own.nodes[r].kind == NodeKind::Layer { own.nodes[r].children.clone() } else { vec![r] }).next().unwrap();
    assert!((p.scene().world_transform(ri).w_axis.truncate() - put - own.world_transform(first).w_axis.truncate()).length() < 1e-4);
    let t = p.scene().nodes[ri].local.w_axis;
    eprintln!("lightbar root local translation {t:?}");
    let parts: Vec<UsedAsset> = serde_json::from_str(p.scene().prop(PROP_PARTS).unwrap()).unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].asset_id, part.id);
    let doc1 = doc(&mut p);
    assert_ne!(doc0, doc1);

    // undo -> byte-identical scene doc; redo -> the inserted state again
    assert!(p.undo().unwrap());
    assert_eq!(doc(&mut p), doc0, "undo must restore the scene doc");
    assert!(p.redo().unwrap());
    assert_eq!(doc(&mut p), doc1);

    // crash replay: undo + redo + an unsaved insert, then drop without saving
    p.undo().unwrap();
    p.save().unwrap();
    p.redo().unwrap(); // journaled, not saved
    drop(p);
    let (mut p, rep) = Project::open_with(&proj, upfit_project::OpenOptions::default()).unwrap();
    eprintln!("reopen: replayed {:?}", rep.replayed);
    assert_eq!(doc(&mut p), doc1, "journal replay restores the insert");
    drop(p);
    let mut p = Project::open(&proj).unwrap();
    assert_eq!(doc(&mut p), doc1, "save/reopen");

    // second insert: no new texture blobs, materials merged
    let tex_dir = proj.join("textures");
    let blobs = std::fs::read_dir(&tex_dir).map(|r| r.count()).unwrap_or(0);
    let res2 = lib.insert_asset(&mut p, &part.id, &InsertOptions::default()).unwrap();
    assert_eq!(res2.import.textures_added, 0, "textures dedupe");
    assert_eq!(res2.import.materials_added, 0, "identical materials reused");
    assert_eq!(std::fs::read_dir(&tex_dir).map(|r| r.count()).unwrap_or(0), blobs);
    assert_eq!(res2.import.blob_bytes_written, 0, "mesh + texture blobs all deduped");
    // keep-separate materials
    let res3 = lib.insert_asset(&mut p, &part.id, &InsertOptions { merge_materials: false, ..Default::default() }).unwrap();
    assert!(res3.import.materials_added > 0);
    // a missing attach bone falls back to chassis with a warning
    let res4 = lib.insert_asset(&mut p, &part.id, &InsertOptions { attach_bone: Some("roof".into()), ..Default::default() }).unwrap();
    assert_eq!(res4.attached_to.as_deref(), Some("chassis"));
    assert!(res4.warnings.iter().any(|w| w.contains("roof")), "{:?}", res4.warnings);
    let c = credits_for(&p);
    assert_eq!(c.parts.len(), 1, "same asset credited once");
    // nothing in the library was written by any of this
    assert_eq!(tree(&part_dir), part_before);
    assert_eq!(tree(&lib.get(&base.id).unwrap().dir), base_before);
    // update check: re-save the part with different content -> project sees a newer version
    assert!(lib.check_updates(&p).is_empty());
    let mut d = lightbar_draft();
    d.replace = Some(part.id.clone());
    let v2 = lib.save_part(&bar, &bar.roots[..1], d).unwrap();
    assert_eq!((v2.id.clone(), v2.version), (part.id.clone(), 2));
    let ups = lib.check_updates(&p);
    assert_eq!(ups.len(), 1);
    assert_eq!((ups[0].project_version, ups[0].library_version), (1, 2));
    // the old version was parked, not deleted
    assert!(std::fs::read_dir(lib.root().join("parked")).unwrap().count() >= 1);
}

/// The insert as a `SceneEdit` gives the same document as the project insert, is one
/// journaled step, and survives undo / redo / replay / reopen.
#[test]
fn insert_edit_equals_the_project_insert() {
    let (Some(car), Some(bar)) = (sample("car.z3d"), sample("basevertex.z3d")) else { return };
    let dir = tmp("insert_edit");
    let lib = Library::create(dir.join("lib"), "test").unwrap();
    let part = lib.save_part(&bar, &bar.roots.clone(), lightbar_draft()).unwrap();
    let mut a = Project::create(dir.join("a.upfit"), car.clone()).unwrap();
    let mut b = Project::create(dir.join("b.upfit"), car.clone()).unwrap();
    // everything except the credits, which carry the time of the insert
    let plain = |p: &mut Project| {
        let parts: Vec<UsedAsset> = serde_json::from_str(p.scene().prop(PROP_PARTS).unwrap()).unwrap();
        let who: Vec<_> = parts.into_iter().map(|u| (u.asset_id, u.content_hash, u.roots)).collect();
        let t: Vec<String> = doc(p).lines().filter(|l| !l.contains("asset_id")).map(str::to_string).collect();
        (who, t)
    };
    for round in 0..2 {
        let before = doc(&mut b);
        let r = lib.insert_asset(&mut a, &part.id, &InsertOptions::default()).unwrap();
        let e = lib.insert_edit(b.scene(), &part.id, &InsertOptions::default(), InsertAt::default()).unwrap();
        let depth = b.undo_depth();
        b.execute_scene_edit(&e.edit).unwrap();
        assert_eq!(b.undo_depth(), depth + 1);
        assert_eq!((r.nodes.len(), r.roots.len(), &r.attached_to), (e.nodes.len(), e.roots.len(), &e.attached_to));
        assert!(plain(&mut a) == plain(&mut b), "round {round}: same document");
        assert!(a.scene().textures.iter().zip(&b.scene().textures).all(|(x, y)| x.dds == y.dds));
        let after = doc(&mut b);
        b.undo().unwrap();
        assert!(doc(&mut b) == before, "undo");
        b.redo().unwrap();
        assert!(doc(&mut b) == after, "redo");
        // journaled, not saved: replayed when the project is opened again
        b.undo().unwrap();
        b.save().unwrap();
        b.redo().unwrap();
        drop(b);
        b = Project::open(dir.join("b.upfit")).unwrap();
        assert!(doc(&mut b) == after, "replay");
        assert!(b.scene().textures.iter().zip(&a.scene().textures).all(|(x, y)| x.dds == y.dds));
    }
    // a world position under a chosen node
    let s = b.scene();
    let door = s.nodes.iter().position(|n| n.name.starts_with("door_dside_f")).unwrap();
    let e = lib.insert_edit(s, &part.id, &InsertOptions { rotation_deg: Some([0.0; 3]), ..Default::default() }, InsertAt { parent: Some(door), position: Some([1.0, 2.0, 3.0]) }).unwrap();
    let mut w = s.clone();
    e.edit.apply(&mut w).unwrap();
    assert!(e.roots.iter().all(|&r| w.nodes[r].parent == Some(door)));
    // the same part at the world origin differs by exactly that point
    let e0 = lib.insert_edit(s, &part.id, &InsertOptions { rotation_deg: Some([0.0; 3]), ..Default::default() }, InsertAt { parent: Some(door), position: Some([0.0; 3]) }).unwrap();
    let mut w0 = s.clone();
    e0.edit.apply(&mut w0).unwrap();
    let d = w.world_transform(e.roots[0]).w_axis - w0.world_transform(e0.roots[0]).w_axis;
    assert!((d.truncate() - glam::Vec3::new(1.0, 2.0, 3.0)).length() < 1e-3, "{d}");
}

fn add(scene: &mut Scene, name: &str, parent: Option<usize>) -> usize {
    scene.add_node(Node::new(name, NodeKind::Dummy), parent)
}

fn siren_setting(n: usize, color_base: u32) -> upfit_meta::carcols::SirenSetting {
    let mut s = upfit_meta::carcols::SirenSetting::default();
    s.resize(n);
    for (i, r) in s.sirens.iter_mut().enumerate() {
        r.color = color_base + i as u32;
    }
    s
}

#[test]
fn sirens_shift_into_free_slots() {
    let Some(bar) = sample("basevertex.z3d") else { return };
    let dir = tmp("sirens");
    let lib = Library::create(dir.join("lib"), "test").unwrap();
    // part: the lightbar + siren1..3 (+ glass for 2) with its own rows (colours 0xAA000000+)
    let mut src = bar.clone();
    let top = src.roots[0];
    for n in ["siren1", "siren2", "siren3", "siren_glass2"] {
        add(&mut src, n, Some(top));
    }
    src.props.push(("upfit.carcols.sirens".into(), serde_json::to_string(&siren_setting(20, 0xAA00_0000)).unwrap()));
    let part = lib.save_part(&src, &[top], AssetDraft { name: "bar3".into(), ..lightbar_draft() }).unwrap();
    assert_eq!(part.stats.sirens, vec![1, 2, 3]);
    assert!(lib.load_scene(&part.id).unwrap().prop("upfit.library.siren_rows").is_some());

    // project: chassis + siren1..4, rows coloured 0xBB000000+
    let mut car = Scene { name: "car".into(), ..Default::default() };
    let ch = add(&mut car, "chassis", None);
    for i in 1..=4 {
        add(&mut car, &format!("siren{i}"), Some(ch));
    }
    car.props.push(("upfit.carcols.sirens".into(), serde_json::to_string(&siren_setting(20, 0xBB00_0000)).unwrap()));
    let mut p = Project::create(dir.join("car.upfit"), car.clone()).unwrap();
    let d0 = doc(&mut p);
    let res = lib.insert_asset(&mut p, &part.id, &InsertOptions::default()).unwrap();
    assert_eq!(res.siren_map, vec![("siren1".into(), "siren5".into()), ("siren2".into(), "siren6".into()), ("siren3".into(), "siren7".into())]);
    let names: Vec<&str> = p.scene().nodes.iter().map(|n| n.name.as_str()).collect();
    for n in ["siren5", "siren6", "siren7", "siren_glass6", "siren1", "siren4"] {
        assert!(names.contains(&n), "{n} missing: {names:?}");
    }
    assert!(!names.contains(&"siren1_2"));
    let s: upfit_meta::carcols::SirenSetting = serde_json::from_str(p.scene().prop("upfit.carcols.sirens").unwrap()).unwrap();
    let colors: Vec<u32> = s.sirens.iter().take(8).map(|r| r.color).collect();
    assert_eq!(colors, vec![0xBB00_0000, 0xBB00_0001, 0xBB00_0002, 0xBB00_0003, 0xAA00_0000, 0xAA00_0001, 0xAA00_0002, 0xBB00_0007], "rows moved with their bones");
    assert_eq!(p.undo_depth(), 1);
    p.undo().unwrap();
    assert_eq!(doc(&mut p), d0, "undo restores bones + rows");

    // over the limit: 18 used + 3 -> refused at 20, allowed at 32 / with allow_over_limit
    let mut full = Scene { name: "full".into(), ..Default::default() };
    let ch = add(&mut full, "chassis", None);
    for i in 1..=18 {
        add(&mut full, &format!("siren{i}"), Some(ch));
    }
    let mut p = Project::create(dir.join("full.upfit"), full.clone()).unwrap();
    let d0 = doc(&mut p);
    let e = lib.insert_asset(&mut p, &part.id, &InsertOptions::default()).unwrap_err();
    assert!(matches!(e, Error::Refused(_)), "{e}");
    assert!(e.to_string().contains("limit is 20"), "{e}");
    assert_eq!(doc(&mut p), d0, "a refused insert changes nothing");
    assert_eq!(p.undo_depth(), 0);
    let r = lib.insert_asset(&mut p, &part.id, &InsertOptions { allow_over_limit: true, ..Default::default() }).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("siren limit")), "{:?}", r.warnings);
    full.props.push(("upfit.siren_limit".into(), "32".into()));
    let mut p32 = Project::create(dir.join("full32.upfit"), full).unwrap();
    let r = lib.insert_asset(&mut p32, &part.id, &InsertOptions::default()).unwrap();
    assert_eq!(r.siren_map.last().unwrap().1, "siren21");
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
}

#[test]
fn zip_round_trip() {
    let Some(radio) = sample("radio.z3d") else { return };
    let dir = tmp("zip");
    let a = Library::create(dir.join("a"), "A").unwrap();
    let b = Library::create(dir.join("b"), "B").unwrap();
    let mut d = AssetDraft { name: "Radio".into(), section: Section::Universal, category: "radio".into(), credits: credits("Radio Guy", "radio"), ..Default::default() };
    d.credits.terms = vec![LicenseTerm::PermissionRequired, LicenseTerm::NoFivem];
    d.credits.permission_obtained = "2026-12-01".into();
    let m = a.save_part(&radio, &radio.roots, d).unwrap();
    let png = b"\x89PNG\r\n\x1a\nfake-png-for-test".to_vec();
    a.set_thumbnail(&m.id, &png).unwrap();
    assert!(a.set_thumbnail(&m.id, b"not a png").is_err());
    let z = a.export_zip(&m.id, dir.join("radio.zip")).unwrap();
    let got = b.import_zip(&z, false).unwrap();
    assert_eq!(got, m, "asset.json round trip");
    let ea = a.get(&m.id).unwrap();
    let eb = b.get(&m.id).unwrap();
    let strip = |t: BTreeMap<String, u128>| t.into_iter().filter(|(k, _)| !k.starts_with("scene.upfit/history/")).collect::<BTreeMap<_, _>>();
    assert_eq!(strip(tree(&eb.dir)), strip(tree(&ea.dir)), "files byte-equal (history not shared)");
    assert_eq!(std::fs::read(eb.thumbnail.unwrap()).unwrap(), png);
    let sa = a.load_scene(&m.id).unwrap();
    let sb = b.load_scene(&m.id).unwrap();
    assert_eq!(format!("{:?}", sa.nodes), format!("{:?}", sb.nodes));
    assert_eq!(sa.textures.iter().map(|t| t.dds.clone()).collect::<Vec<_>>(), sb.textures.iter().map(|t| t.dds.clone()).collect::<Vec<_>>());
    // importing the same zip again is a no-op
    assert_eq!(b.import_zip(&z, false).unwrap().id, m.id);
    assert_eq!(b.list().len(), 1);
    eprintln!("zip {} bytes", std::fs::metadata(&z).unwrap().len());
}

#[test]
fn settings_and_library_folder() {
    let dir = tmp("settings");
    let s = LibrarySettings { library_dir: dir.join("nas").join("Upfit Library"), check_updates: true, ..Default::default() };
    let f = dir.join("upfit").join("library_settings.json");
    s.save_to(&f).unwrap();
    assert_eq!(LibrarySettings::load_from(&f), s);
    assert!(default_library_dir().ends_with("Documents/Upfit Library") || default_library_dir().ends_with("Documents\\Upfit Library"));
    let lib = Library::open_or_create(&s.library_dir).unwrap();
    for d in ["bases", "vehicle-parts", "universal-parts", "presets", "library.json"] {
        assert!(lib.root().join(d).exists(), "{d}");
    }
    assert!(Library::open(dir.join("nothing")).is_err());
    assert!(lib.list().is_empty());
}
