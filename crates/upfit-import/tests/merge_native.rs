//! Merging a ZModeler file or an Upfit project into the open project: one undo step, the place of
//! the parts, clashing names, sirens, materials, detail levels, and what is reported instead of
//! merged. The scenes are made here; the tests with real files skip themselves without them.

use std::path::{Path, PathBuf};

use glam::{Mat4, Vec3};
use upfit_import::merge::merge_scene;
use upfit_import::*;
use upfit_mesh::fixtures::{cube_split, vehicle_scene};
use upfit_project::doc::NodeDoc;
use upfit_project::{OpenOptions, Project};
use upfit_scene::{LodSlot, Material, Node, NodeKind, Scene};

#[path = "../../upfit-limits/support/samples.rs"]
mod samples;

struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn tmp(name: &str) -> Tmp {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-import").join(format!("native_{name}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Tmp(d)
}

/// Everything of the document, for exact comparisons.
fn doc(p: &Project) -> String {
    let (s, ids) = (p.scene(), p.node_ids());
    let mut out = format!("{:?}\n", s.props);
    for (i, n) in s.nodes.iter().enumerate() {
        out += &format!("{}\n", serde_json::to_string(&NodeDoc::from_node(n, ids[i], ids)).unwrap());
    }
    for m in &s.meshes {
        out += &format!("mesh {} {}\n", m.name, upfit_project::BlobHash::of(&upfit_project::blob::encode_payload(m)));
    }
    for m in &s.materials {
        out += &format!("{m:?}\n");
    }
    for t in &s.textures {
        out += &format!("tex {} {}x{} {:?}\n", t.name, t.width, t.height, t.dds.as_ref().map(|d| upfit_project::BlobHash::of(d)));
    }
    out
}

fn at(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

fn mesh(s: &mut Scene, name: &str, parent: usize, mask: Option<u32>, local: Mat4) -> usize {
    let mut n = Node::new(name, NodeKind::Mesh);
    n.mesh = Some(s.meshes.len());
    n.lod = mask.map(LodSlot::from_mask);
    n.local = local;
    s.meshes.push(cube_split());
    s.add_node(n, Some(parent))
}

fn dummy(s: &mut Scene, name: &str, parent: usize, local: Mat4) -> usize {
    let mut n = Node::new(name, NodeKind::Dummy);
    n.local = local;
    s.add_node(n, Some(parent))
}

/// The dummy with a compound's properties: ZModeler gives it the compound's name.
fn slot_dummy(s: &mut Scene, name: &str, parent: usize) {
    let i = dummy(s, name, parent, Mat4::IDENTITY);
    s.nodes[i].lod = Some(LodSlot::from_mask(0));
}

fn compound(s: &mut Scene, name: &str, parent: usize, local: Mat4) -> usize {
    let mut n = Node::new(name, NodeKind::Compound);
    n.local = local;
    s.add_node(n, Some(parent))
}

/// A part file as ZModeler writes it: a layer and its root node, then `parts` below `chassis`
/// (when `own_chassis`), and an unused material.
fn part_file(own_chassis: bool, parts: impl Fn(&mut Scene, usize)) -> Scene {
    let mut s = Scene { name: "part".into(), ..Default::default() };
    for (i, n) in ["paint", "glass", "never_used"].into_iter().enumerate() {
        let mut m = Material::named(n);
        // numbers of another file: they never agree between two files
        m.source_id = Some(900 + i as u32);
        s.materials.push(m);
    }
    let layer = s.add_node(Node::new("Layer 0", NodeKind::Layer), None);
    let mut top = s.add_node(Node::new("#Root_0", NodeKind::Group), Some(layer));
    if own_chassis {
        top = dummy(&mut s, "chassis", top, at(0.0, 0.5, 0.0));
    }
    parts(&mut s, top);
    s
}

fn z3d() -> ImportReport {
    ImportReport { format: Some(FormatKind::Z3d), ..Default::default() }
}

fn find(s: &Scene, n: &str) -> usize {
    s.nodes.iter().position(|x| x.name == n).unwrap_or_else(|| panic!("no {n} in {:?}", names(s)))
}
fn names(s: &Scene) -> Vec<&str> {
    s.nodes.iter().map(|n| n.name.as_str()).collect()
}
fn id(p: &Project, n: &str) -> Option<upfit_project::NodeId> {
    p.node_id(find(p.scene(), n))
}

/// Count, parent, place, materials; one undo gives the exact document back; redo, a crash and
/// save / reopen give the merged one.
#[test]
fn one_step_that_can_be_undone_exactly() {
    let d = tmp("step");
    let dir = d.0.join("car.upfit");
    let mut p = Project::create(&dir, vehicle_scene()).unwrap();
    let before = doc(&p);
    let (n0, m0) = (p.scene().nodes.len(), p.scene().materials.len());
    let part = part_file(false, |s, top| {
        let c = compound(s, "pushbar", top, at(0.2, 0.7, -2.5));
        slot_dummy(s, "pushbar", c);
        mesh(s, "pushbar L0", c, Some(1), Mat4::IDENTITY);
        mesh(s, "pushbar L1", c, Some(2), Mat4::IDENTITY);
        mesh(s, "pushbar[COL]", c, Some(32), Mat4::IDENTITY);
    });
    let chassis = id(&p, "chassis");
    let r = merge_scene(&mut p, part, z3d(), &IntoProject { parent: chassis, label: Some("Merge part.z3d".into()), ..Default::default() }).unwrap();
    assert_eq!((r.undo_depth_after - r.undo_depth_before, r.roots.len(), r.nodes.len()), (1, 1, 5));
    let s = p.scene();
    assert_eq!(s.nodes.len(), n0 + 5, "the layer and its root node are not parts");
    let bar = p.node_index(r.roots[0]).unwrap();
    assert_eq!(s.nodes[bar].parent, Some(find(s, "chassis")));
    // the chassis of the car is turned and moved, the push bar is where its own file had it
    let w = s.world_transform(bar);
    assert!((w.w_axis.truncate() - Vec3::new(0.2, 0.7, -2.5)).length() < 1e-5, "{w}");
    assert!((w.x_axis.truncate() - Vec3::X).length() < 1e-5, "no turning, no scaling: {w}");
    assert!(names(s).contains(&"pushbar L1") && !names(s).contains(&"pushbar_2"), "names inside one part stay: {:?}", names(s));
    // identical but for the number in the file: reused; the unused one is reported, not merged
    assert_eq!((s.materials.len(), r.merge.materials_reused), (m0, 2));
    assert!(r.report.dropped.iter().any(|d| d.reason.contains("never_used")), "{:?}", r.report.dropped);
    let merged = doc(&p);

    assert!(p.undo().unwrap());
    assert_eq!(doc(&p), before, "undo");
    assert!(p.redo().unwrap());
    assert_eq!(doc(&p), merged, "redo");
    std::mem::forget(p);
    let (mut p, _) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(doc(&p), merged, "after a crash");
    p.save().unwrap();
    drop(p);
    let mut p = Project::open(&dir).unwrap();
    assert_eq!(doc(&p), merged, "saved and opened");
    assert!(p.undo().unwrap());
    assert_eq!(doc(&p), before, "undo after opening");
}

/// Taken names are changed on the bone name; levels, slots and brackets stay readable, and the
/// parts the game knows by name are named in a warning.
#[test]
fn names_that_are_taken() {
    let d = tmp("names");
    let mut p = Project::create(d.0.join("car.upfit"), vehicle_scene()).unwrap();
    let part = part_file(false, |s, top| {
        let b = compound(s, "Bonnet", top, Mat4::IDENTITY);
        slot_dummy(s, "Bonnet", b);
        mesh(s, "Bonnet L0", b, Some(1), Mat4::IDENTITY);
        mesh(s, "bonnet[COL]", b, Some(32), Mat4::IDENTITY);
        mesh(s, "shared_a_L0", top, None, Mat4::IDENTITY);
        mesh(s, "shared_a_L1", top, None, Mat4::IDENTITY);
        mesh(s, "[wheel_lf]", top, None, Mat4::IDENTITY);
        mesh(s, "bracket", top, None, Mat4::IDENTITY);
    });
    let r = merge_scene(&mut p, part, z3d(), &IntoProject::default()).unwrap();
    let new: Vec<&str> = r.nodes.iter().map(|n| p.scene().nodes[p.node_index(*n).unwrap()].name.as_str()).collect();
    assert_eq!(new, ["Bonnet_2", "Bonnet_2", "Bonnet_2 L0", "Bonnet_2[COL]", "shared_a_2_L0", "shared_a_2_L1", "[wheel_lf_2]", "bracket"]);
    let bones: std::collections::BTreeSet<String> = r.nodes.iter().map(|n| &p.scene().nodes[p.node_index(*n).unwrap()]).map(upfit_export::rig::bone_name).collect();
    assert!(bones.contains("shared_a_2") && bones.contains("wheel_lf_2"), "{bones:?}");
    let known = r.report.warnings.iter().find(|w| w.contains("knows these parts by their name")).expect("warning");
    assert!(known.contains("Bonnet (now Bonnet_2)") && known.contains("[wheel_lf]") && !known.contains("bracket"), "{known}");
    assert!(r.report.notes.iter().any(|n| n.contains("'shared_a_L1' renamed to 'shared_a_2_L1'")), "{:?}", r.report.notes);
}

/// An empty chassis is left out and its parts come in; one with geometry is an ordinary part.
#[test]
fn a_file_with_its_own_chassis() {
    let d = tmp("chassis");
    let mut p = Project::create(d.0.join("car.upfit"), vehicle_scene()).unwrap();
    let parent = id(&p, "chassis");
    let into = IntoProject { parent, ..Default::default() };
    let n0 = p.scene().nodes.len();
    let part = part_file(true, |s, ch| {
        mesh(s, "rack", ch, None, at(0.0, 1.0, 0.0));
    });
    let r = merge_scene(&mut p, part, z3d(), &into).unwrap();
    let s = p.scene();
    assert_eq!(s.nodes.len(), n0 + 1);
    let rack = find(s, "rack");
    assert_eq!(s.nodes[rack].parent, Some(find(s, "chassis")));
    assert!((s.world_transform(rack).w_axis.truncate() - Vec3::new(0.0, 1.5, 0.0)).length() < 1e-5, "place in its own file");
    assert!(r.report.approximated.iter().any(|a| a.what == "chassis" && a.reason.contains("merged without it")), "{:?}", r.report);

    let part = part_file(false, |s, top| {
        let c = compound(s, "chassis", top, Mat4::IDENTITY);
        mesh(s, "chassis L0", c, Some(1), Mat4::IDENTITY);
        mesh(s, "rack", c, None, Mat4::IDENTITY);
    });
    let r = merge_scene(&mut p, part, z3d(), &into).unwrap();
    let s = p.scene();
    assert_eq!((r.nodes.len(), s.nodes[find(s, "rack_2")].parent), (3, Some(find(s, "chassis_2"))));
    assert!(r.report.approximated.iter().any(|a| a.reason.contains("ordinary part with another name")), "{:?}", r.report);
    // without a chassis in the open model the file's own one stays what it is
    let mut p = Project::create(d.0.join("empty.upfit"), Scene { name: "e".into(), ..Default::default() }).unwrap();
    let r = merge_scene(&mut p, part_file(true, |s, ch| { mesh(s, "rack", ch, None, Mat4::IDENTITY); }), z3d(), &IntoProject::default()).unwrap();
    assert_eq!((names(p.scene()), r.report.approximated.len()), (vec!["chassis", "rack"], 0));
}

/// Taken siren numbers move, their light settings with them; above the limit it asks.
#[test]
fn sirens_and_extras_move_to_free_numbers() {
    use upfit_export::sirens::{siren_setting, PROP_SIRENS};
    let d = tmp("sirens");
    let mut car = vehicle_scene();
    let ch = find(&car, "chassis");
    for n in 1..=2 {
        dummy(&mut car, &format!("extra_{n}"), ch, Mat4::IDENTITY);
    }
    let mut p = Project::create(d.0.join("car.upfit"), car).unwrap();
    let mut part = part_file(false, |s, top| {
        for n in 1..=2 {
            let c = compound(s, &format!("siren{n}"), top, at(n as f32, 2.0, 0.0));
            mesh(s, &format!("siren{n} L0"), c, Some(1), Mat4::IDENTITY);
        }
        dummy(s, "siren_glass2", top, Mat4::IDENTITY);
        dummy(s, "extra_1", top, Mat4::IDENTITY);
    });
    let mut set = upfit_meta::carcols::vanilla_presets().0.remove(0);
    set.resize(20);
    set.sirens[1].color = 0xFF12_3456;
    part.props.push((PROP_SIRENS.into(), serde_json::to_string(&set).unwrap()));
    part.props.push(("upfit.meta.author".into(), "someone".into()));
    let rep = ImportReport { format: Some(FormatKind::Project), ..Default::default() };
    let before = doc(&p);
    let r = merge_scene(&mut p, part.clone(), rep, &IntoProject::default()).unwrap();
    let s = p.scene();
    // the car has siren1, so both move: 1 -> 2, 2 -> 3
    for n in ["siren2", "siren3", "siren_glass3", "extra_3"] {
        find(s, n);
    }
    assert_eq!(siren_setting(s).unwrap().sirens[2].color, 0xFF12_3456, "the row of the file's siren2 is siren3's now");
    assert!(r.report.notes.iter().any(|n| n.contains("siren1 is now siren2, siren2 is now siren3")), "{:?}", r.report.notes);
    assert!(r.report.dropped.iter().any(|x| x.what == "project settings" && x.reason.contains("author")), "{:?}", r.report.dropped);
    assert_eq!(s.prop("upfit.meta.author"), None);
    assert!(p.undo().unwrap());
    assert_eq!(doc(&p), before, "one undo takes back the parts and the light settings");

    // 19 more sirens than fit: refused with the reason, nothing changed; then merged all the same
    let many = part_file(false, |s, top| {
        for n in 1..=20 {
            dummy(s, &format!("siren{n}"), top, Mat4::IDENTITY);
        }
        mesh(s, "bar", top, None, Mat4::IDENTITY);
    });
    let e = merge_scene(&mut p, many.clone(), z3d(), &IntoProject::default()).unwrap_err().to_string();
    assert!(e.contains("siren limit is 20") && e.contains("siren21"), "{e}");
    assert_eq!(doc(&p), before);
    let r = merge_scene(&mut p, many, z3d(), &IntoProject { allow_over_siren_limit: true, ..Default::default() }).unwrap();
    find(p.scene(), "siren21");
    assert!(r.report.warnings.iter().any(|w| w.contains("above the limit")) && r.report.warnings.iter().any(|w| w.contains("no colours or flash patterns")), "{:?}", r.report.warnings);
}

/// Same name, different material: both stay, the merged part uses its own.
#[test]
fn materials_that_differ_are_both_kept() {
    let d = tmp("materials");
    let mut p = Project::create(d.0.join("car.upfit"), vehicle_scene()).unwrap();
    let mut part = part_file(false, |s, top| { mesh(s, "bar", top, None, Mat4::IDENTITY); });
    part.materials[0].shader = Some("vehicle_paint4".into());
    let r = merge_scene(&mut p, part, z3d(), &IntoProject::default()).unwrap();
    let s = p.scene();
    let m: Vec<(&str, Option<&str>)> = s.materials.iter().map(|m| (m.name.as_str(), m.shader.as_deref())).collect();
    assert_eq!(m, [("paint", None), ("glass", None), ("paint_2", Some("vehicle_paint4"))]);
    let used: Vec<usize> = s.meshes[s.nodes[find(s, "bar")].mesh.unwrap()].submeshes.iter().map(|x| x.material).collect();
    assert_eq!(used, [1, 2]);
    assert!(r.report.notes.iter().any(|n| n.contains("material 'paint' renamed to 'paint_2'")), "{:?}", r.report.notes);
}

#[test]
fn levels_alternatives_and_layers_are_reported() {
    let d = tmp("levels");
    let mut p = Project::create(d.0.join("car.upfit"), vehicle_scene()).unwrap();
    let mut part = part_file(false, |s, top| {
        mesh(s, "bar", top, None, Mat4::IDENTITY);
        let o = dummy(s, "Options", top, Mat4::IDENTITY);
        mesh(s, "other_bar", o, None, Mat4::IDENTITY);
    });
    let l = part.add_node(Node::new("Layer 1", NodeKind::Layer), None);
    let g = part.add_node(Node::new("#Root_1", NodeKind::Group), Some(l));
    let c = compound(&mut part, "mount", g, Mat4::IDENTITY);
    for (n, m) in [("mount L0", 1), ("mount L1", 2), ("mount L3", 8)] {
        mesh(&mut part, n, c, Some(m), Mat4::IDENTITY);
    }
    let r = merge_scene(&mut p, part, z3d(), &IntoProject::default()).unwrap();
    assert_eq!(r.nodes.len(), 5);
    let t = r.report.to_text();
    assert!(t.contains("detail level(s) L1, these merged parts do not: bar."), "{t}");
    assert!(t.contains("detail level(s) L3, which the open model has not"), "{t}");
    assert!(t.contains("alternative parts (Options)") && !names(p.scene()).contains(&"other_bar"), "{t}");
    assert!(t.contains("the parts of 2 layers"), "{t}");
    // nothing but alternatives: refused, nothing changed
    let before = doc(&p);
    let only = part_file(false, |s, top| { let o = dummy(s, "Options", top, Mat4::IDENTITY); mesh(s, "x", o, None, Mat4::IDENTITY); });
    assert!(merge_scene(&mut p, only, z3d(), &IntoProject::default()).unwrap_err().to_string().contains("nothing in this file"));
    assert_eq!(doc(&p), before);
}

/// A project folder is read as it was saved, and not one byte of it is written.
#[test]
fn a_project_folder_is_only_read() {
    let d = tmp("folder");
    let src = d.0.join("bar.upfit");
    let mut b = Project::create(&src, part_file(false, |s, top| { mesh(s, "bar", top, None, Mat4::IDENTITY); })).unwrap();
    // an edit that was never saved
    b.execute(upfit_project::Op::SetSceneProp { key: "x".into(), from: None, to: Some("y".into()) }).unwrap();
    drop(b);
    let files = |r: &Path| -> Vec<(PathBuf, Vec<u8>)> {
        let mut v = vec![];
        let mut st = vec![r.to_path_buf()];
        while let Some(x) = st.pop() {
            for e in std::fs::read_dir(&x).unwrap().flatten() {
                if e.path().is_dir() { st.push(e.path()) } else { v.push((e.path(), std::fs::read(e.path()).unwrap())) }
            }
        }
        v.sort();
        v
    };
    let before = files(&src);
    assert_eq!(detect(&src), FormatKind::Project);
    assert!(probe(&src).refusal.is_none());
    let mut p = Project::create(d.0.join("car.upfit"), vehicle_scene()).unwrap();
    let r = import_into_project(&mut p, std::slice::from_ref(&src), &ImportOptions::default(), &IntoProject::default()).unwrap();
    assert_eq!((r.nodes.len(), r.report.counts.meshes), (1, 1));
    assert!(r.report.warnings.iter().any(|w| w.contains("never saved")), "{:?}", r.report.warnings);
    assert!(before == files(&src));
    assert!(import_to_scene(&[d.0.join("nothing.z3d")], &ImportOptions::default()).is_err());
}

// ------------------------------------------------------------------ real files

/// (severe + error lines) of an exported car.
fn errors(s: &Scene) -> Vec<String> {
    use upfit_rage::validate::{validate_package, Severity};
    let x = upfit_export::export_vehicle(s, &upfit_export::ExportOptions { name: "merged".into(), ..Default::default() }).unwrap();
    let mut v: Vec<String> = validate_package(&x.files).iter().flat_map(|r| r.findings.iter()).filter(|f| f.severity >= Severity::Error).map(|f| format!("{f:?}")).collect();
    v.sort();
    v
}

/// A real .z3d into a real car: every node arrives, a second copy reuses every material and
/// texture, undo is exact, and the export of the merged car has no error the car did not have.
#[test]
fn a_real_z3d_into_a_real_car() {
    let (Some(part), Some(car)) = (samples::file("radio.z3d"), samples::repo_file("docs/dev/reports/raw/lore-police2/police2.yft")) else { return };
    let d = tmp("real");
    let (scene, _) = import_to_scene(&[car], &ImportOptions::default()).unwrap();
    let old = errors(&scene);
    let mut p = Project::create(d.0.join("car.upfit"), scene).unwrap();
    let (n0, before) = (p.scene().nodes.len(), doc(&p));
    let into = IntoProject { parent: id(&p, "chassis"), ..Default::default() };
    let r = import_into_project(&mut p, std::slice::from_ref(&part), &ImportOptions::default(), &into).unwrap();
    eprintln!("{}", r.report.to_text());
    assert_eq!(p.scene().nodes.len(), n0 + r.nodes.len());
    assert!(!r.nodes.is_empty() && r.merge.materials_added > 0);
    let (mats, tex) = (p.scene().materials.len(), p.scene().textures.len());
    let r2 = import_into_project(&mut p, std::slice::from_ref(&part), &ImportOptions::default(), &into).unwrap();
    assert_eq!(r2.nodes.len(), r.nodes.len());
    assert_eq!((p.scene().materials.len(), p.scene().textures.len()), (mats, tex), "the second copy brings no second material: {:?}", r2.merge);
    assert_eq!(errors(p.scene()), old);
    assert!(p.undo().unwrap() && p.undo().unwrap());
    assert_eq!(doc(&p), before);
}
