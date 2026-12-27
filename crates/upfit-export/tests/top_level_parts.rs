//! What the export makes of a part that is not under `chassis` but at the top of the
//! scene, where a merge without a parent and a library insert put it: the car stays as it is and
//! the part is fixed to its chassis. `-- --nocapture` prints the tables of the report.

use glam::{Mat4, Vec3};
use std::path::{Path, PathBuf};
use upfit_export::rig::Rig;
use upfit_export::{export_vehicle, ExportOptions};
use upfit_import::merge::merge_scene;
use upfit_import::{FormatKind, ImportReport, IntoProject};
use upfit_library::{AssetDraft, Attach, InsertOptions, Library};
use upfit_project::Project;
use upfit_scene::{LodSlot, Material, Mesh, Node, NodeKind, Scene, SubMesh};

#[path = "../../upfit-limits/support/samples.rs"]
mod samples;

fn tmp(name: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("top-level").join(format!("{name}-{}-{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A flat square of 4 vertices.
fn quad(name: &str) -> Mesh {
    Mesh {
        name: name.into(),
        positions: vec![[-0.5, 0.0, -0.5], [0.5, 0.0, -0.5], [0.5, 0.0, 0.5], [-0.5, 0.0, 0.5]],
        normals: Some(vec![[0.0, 1.0, 0.0]; 4]),
        tangents: None,
        uvs: vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]; 2],
        colors: vec![],
        indices: vec![0, 1, 2, 0, 2, 3],
        submeshes: vec![SubMesh { material: 0, start: 0, count: 6 }],
        source_id: None,
    }
}

fn node(s: &mut Scene, name: &str, kind: NodeKind, parent: Option<usize>, at: [f32; 3]) -> usize {
    let mut n = Node::new(name, kind);
    n.local = Mat4::from_translation(Vec3::from(at));
    if kind == NodeKind::Mesh {
        n.mesh = Some(s.meshes.len());
        s.meshes.push(quad(name));
    }
    s.add_node(n, parent)
}

fn paint(s: &mut Scene) {
    let mut m = Material::named("paint");
    m.shader = Some("vehicle_paint1".into());
    s.materials.push(m);
}

/// How the car's own nodes start, as the readers of Upfit make them.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Car {
    /// `.yft`, most `.z3d`: layer > root group > chassis.
    Layer,
    /// `.z3d` with ZModeler's model dummy: layer > root group > `car_hi` > chassis.
    LayerAndModel,
}

fn car(shape: Car) -> Scene {
    let mut s = Scene { name: "car".into(), ..Default::default() };
    paint(&mut s);
    let layer = node(&mut s, "Layer 0", NodeKind::Layer, None, [0.0; 3]);
    let mut top = node(&mut s, "#Root_0", NodeKind::Group, Some(layer), [0.0; 3]);
    if shape == Car::LayerAndModel {
        top = node(&mut s, "car_hi", NodeKind::Dummy, Some(top), [0.0; 3]);
    }
    let ch = node(&mut s, "chassis", NodeKind::Compound, Some(top), [0.0, 0.25, 0.0]);
    for (name, mask) in [("chassis L0", 1), ("chassis [COL]", 32)] {
        let m = node(&mut s, name, NodeKind::Mesh, Some(ch), [0.0; 3]);
        s.nodes[m].lod = Some(LodSlot::from_mask(mask));
    }
    node(&mut s, "bodyshell", NodeKind::Mesh, Some(ch), [0.0, 1.0, 0.0]);
    let door = node(&mut s, "door_dside_f", NodeKind::Mesh, Some(ch), [0.9, 0.5, -0.5]);
    node(&mut s, "handle_dside_f", NodeKind::Dummy, Some(door), [0.0, 0.1, 0.0]);
    node(&mut s, "seat_dside_f", NodeKind::Dummy, Some(ch), [0.4, 0.4, 0.0]);
    s
}

/// The three ways a part can be built.
fn part(kind: NodeKind) -> Scene {
    let mut s = Scene { name: "bar".into(), ..Default::default() };
    paint(&mut s);
    let top = node(&mut s, "lightbar", kind, None, [0.0; 3]);
    match kind {
        NodeKind::Compound => {
            for (i, l) in ["lightbar L0", "lightbar L1"].into_iter().enumerate() {
                let m = node(&mut s, l, NodeKind::Mesh, Some(top), [0.0; 3]);
                s.nodes[m].lod = Some(LodSlot::from_mask(1 << i));
            }
        }
        NodeKind::Dummy => {
            node(&mut s, "bar_body", NodeKind::Mesh, Some(top), [0.0; 3]);
        }
        _ => {}
    }
    node(&mut s, "siren1", NodeKind::Dummy, Some(top), [0.25, 0.125, 0.0]);
    s
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    Chassis,
    /// Beside the car's own top node, inside the layer (the app's "Scene root").
    BesideCar,
    /// No parent (the core's and the command line's default merge).
    NoParent,
}

/// (bone, parent bone) of the export, sorted, and the bones that have geometry.
fn bones(s: &Scene) -> (Vec<(String, String)>, Vec<String>) {
    let r = Rig::build(s);
    let mut b: Vec<_> = r.bones.iter().map(|b| (b.name.clone(), b.parent.map(|p| r.bones[p].name.clone()).unwrap_or_default())).collect();
    b.sort();
    let mut g: Vec<_> = r.parts.iter().map(|p| r.bones[p.bone].name.clone()).collect();
    g.sort();
    g.dedup();
    (b, g)
}

fn written(s: &Scene) -> usize {
    let o = export_vehicle(s, &ExportOptions { name: "toplevel".into(), ..Default::default() }).unwrap();
    // most detailed level of the `_hi` file
    o.report.files.iter().find(|f| f.file.contains("_hi")).unwrap().slots.iter().map(|s| s.vertices).max().unwrap()
}

fn merged(car: Scene, part: Scene, place: Place) -> Scene {
    let mut p = Project::create(tmp("m").join("car.upfit"), car).unwrap();
    let ch = p.scene().nodes.iter().position(|n| n.name == "chassis").unwrap();
    let parent = match place {
        Place::Chassis => Some(ch),
        Place::BesideCar => {
            let mut i = ch;
            while !matches!(p.scene().nodes[i].kind, NodeKind::Group | NodeKind::Layer) {
                i = p.scene().nodes[i].parent.unwrap();
            }
            Some(i)
        }
        Place::NoParent => None,
    };
    let into = IntoProject { parent: parent.and_then(|i| p.node_id(i)), ..Default::default() };
    merge_scene(&mut p, part, ImportReport { format: Some(FormatKind::Z3d), ..Default::default() }, &into).unwrap();
    p.scene().clone()
}

/// What is wrong with the export after the merge; empty = the car is as before and the part is in it.
fn faults(before: &Scene, after: &Scene, expect_vertices: Option<usize>) -> Vec<String> {
    let ((b0, _), (b1, g1)) = (bones(before), bones(after));
    let mut out = vec![];
    for (name, parent) in &b0 {
        match b1.iter().find(|b| b.0 == *name) {
            None => out.push(format!("the car's bone {name} is gone")),
            Some(b) if b.1 != *parent => out.push(format!("the car's bone {name} was under {parent:?}, now under {:?}", b.1)),
            _ => {}
        }
    }
    for n in ["lightbar", "siren1"] {
        if !b1.iter().any(|b| b.0 == n) {
            out.push(format!("no bone {n}"));
        }
    }
    if !g1.iter().any(|g| g == "lightbar" || g == "bar_body") {
        out.push("the part's geometry is not in the export".into());
    }
    for x in b1.iter().filter(|b| !b0.iter().any(|a| a.0 == b.0) && !["lightbar", "bar_body", "siren1"].contains(&b.0.as_str())) {
        out.push(format!("new bone {} under {:?}", x.0, x.1));
    }
    if let Some(e) = expect_vertices {
        let n = written(after);
        if n != e {
            out.push(format!("{n} vertices written, {e} expected"));
        }
    }
    out
}

fn table(places: &[Place]) -> Vec<String> {
    let mut bad = vec![];
    for shape in [Car::Layer, Car::LayerAndModel] {
        let base = car(shape);
        let v = written(&base);
        for &place in places {
            for kind in [NodeKind::Compound, NodeKind::Dummy, NodeKind::Mesh] {
                let after = merged(base.clone(), part(kind), place);
                let f = faults(&base, &after, Some(v + 4));
                println!("{shape:?} | {place:?} | {kind:?} | {} | the export says {:?}", if f.is_empty() { "ok".into() } else { f.join("; ") }, Rig::build(&after).warnings);
                if !f.is_empty() {
                    bad.push(format!("{shape:?} {place:?} {kind:?}: {}", f.join("; ")));
                }
            }
        }
    }
    bad
}

#[test]
fn a_part_under_the_chassis_is_exported() {
    let bad = table(&[Place::Chassis]);
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn a_part_without_a_parent_is_exported() {
    let bad = table(&[Place::NoParent]);
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn a_part_beside_the_chassis_is_exported() {
    let bad = table(&[Place::BesideCar]);
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The library's own insert at the root: `attach_bone: Some("")`, and a part saved without an
/// attach point, which goes there without being asked.
#[test]
fn a_library_part_at_the_root_is_exported() {
    let d = tmp("lib");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    let mut bad = vec![];
    for (what, attach, bone) in [("empty bone asked for", Some(Attach { bone: "chassis".into(), ..Default::default() }), Some(String::new())), ("no stored attach point", None, None)] {
        for kind in [NodeKind::Compound, NodeKind::Dummy, NodeKind::Mesh] {
            let base = car(Car::Layer);
            let v = written(&base);
            let id = lib.save_part(&part(kind), &[0], AssetDraft { name: format!("{what} {kind:?}"), attach: attach.clone(), ..Default::default() }).unwrap().id;
            let mut p = Project::create(d.join(format!("{what} {kind:?}.upfit")), base.clone()).unwrap();
            let r = lib.insert_asset(&mut p, &id, &InsertOptions { attach_bone: bone.clone(), ..Default::default() }).unwrap();
            assert_eq!(r.attached_to, None);
            let f = faults(&base, p.scene(), Some(v + 4));
            println!("library insert, {what} | {kind:?} | warnings {:?} | {}", r.warnings, f.join("; "));
            bad.extend(f);
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The same on real cars (skipped without them): bones only.
#[test]
fn real_cars_keep_their_chassis_and_get_the_part() {
    let mut bad = vec![];
    for name in ["car.z3d", "reference.z3d"] {
        let Some(f) = samples::file(name) else { continue };
        let z = upfit_z3d::Z3dFile::read(&f).unwrap();
        let base = upfit_z3d::project_to_scene(&z, &upfit_z3d::Project::load(&z)).clone_without_textures();
        let (b0, g0) = bones(&base);
        for place in [Place::Chassis, Place::BesideCar, Place::NoParent] {
            let after = merged(base.clone(), part(NodeKind::Compound), place);
            let (b1, g1) = bones(&after);
            let moved = b0.iter().filter(|b| !b1.contains(b)).count();
            let has = g1.iter().any(|g| g.starts_with("lightbar"));
            let roots: Vec<_> = b1.iter().filter(|b| b.1.is_empty() || b.0 == "chassis_part").collect();
            let col = Rig::build(&after).bones[0].collision_nodes.len();
            println!("{name} | {place:?} | collision meshes on the root bone {col} | bones {} -> {} | with geometry {} -> {} | the part's geometry exported: {has} | car bones gone or under another parent: {moved} | {roots:?}", b0.len(), b1.len(), g0.len(), g1.len());
            if !has || moved > 0 || col != Rig::build(&base).bones[0].collision_nodes.len() {
                bad.push(format!("{name} {place:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// Everything the skeleton says about the car's own bones, in order.
fn skeleton(s: &Scene, n: usize) -> Vec<String> {
    let r = Rig::build(s);
    r.bones[..n]
        .iter()
        .map(|b| {
            let col: Vec<&str> = b.collision_nodes.iter().map(|&i| s.nodes[i].name.as_str()).collect();
            let children = b.children.iter().filter(|&&c| c < n).count();
            format!("{} parent {:?} children {children} at {:?} {:?} tag {} flags {} props {:?} collision {col:?}", b.name, b.parent, b.world, b.rot, b.tag, b.flags, b.props)
        })
        .collect()
}

/// The car's bones are the same ones, in the same order, and the files are those of the same part
/// under the chassis, byte for byte.
#[test]
fn a_top_level_part_changes_nothing_about_the_car() {
    for shape in [Car::Layer, Car::LayerAndModel] {
        let base = car(shape);
        let n = Rig::build(&base).bones.len();
        let files = |s: &Scene| export_vehicle(s, &ExportOptions { name: "toplevel".into(), ..Default::default() }).unwrap().files;
        for kind in [NodeKind::Compound, NodeKind::Dummy, NodeKind::Mesh] {
            let under = files(&merged(base.clone(), part(kind), Place::Chassis));
            for place in [Place::BesideCar, Place::NoParent] {
                let after = merged(base.clone(), part(kind), place);
                assert_eq!(skeleton(&base, n), skeleton(&after, n), "{shape:?} {place:?} {kind:?}");
                let r = Rig::build(&after);
                let new = if kind == NodeKind::Dummy { 3 } else { 2 };
                assert_eq!((r.bones.len(), r.warnings.len()), (n + new, 0), "{:?}", r.warnings);
                assert_eq!(r.bones[r.find("lightbar").unwrap()].parent, Some(0));
                assert!(r.bones[0].collision_nodes.iter().any(|&i| after.nodes[i].name == "chassis [COL]"));
                assert!(files(&after) == under, "{shape:?} {place:?} {kind:?}: other files than under the chassis");
            }
        }
    }
}

/// A part saved from a file has its helpers beside it, not below it; taken siren numbers move.
#[test]
fn loose_sirens_keep_their_numbers_and_unknown_helpers_are_named() {
    let mut base = car(Car::LayerAndModel);
    let ch = base.nodes.iter().position(|n| n.name == "chassis").unwrap();
    node(&mut base, "siren1", NodeKind::Dummy, Some(ch), [0.0, 1.75, 0.0]);
    let mut p = Scene { name: "bar".into(), ..Default::default() };
    paint(&mut p);
    node(&mut p, "bar", NodeKind::Mesh, None, [0.0, 2.0, 0.0]);
    node(&mut p, "siren1", NodeKind::Dummy, None, [0.5, 2.0, 0.0]);
    node(&mut p, "siren2", NodeKind::Dummy, None, [-0.5, 2.0, 0.0]);
    node(&mut p, "my_marker", NodeKind::Dummy, None, [0.0; 3]);
    let s = merged(base, p, Place::NoParent);
    let r = Rig::build(&s);
    for (name, x) in [("siren1", 0.0), ("siren2", 0.5), ("siren3", -0.5), ("bar", 0.0)] {
        let b = &r.bones[r.find(name).unwrap_or_else(|| panic!("{name}"))];
        assert_eq!((b.parent, b.world), (Some(0), upfit_export::rig::to_gta(Vec3::new(x, 2.0, 0.0))), "{name}");
    }
    assert!(r.find("my_marker").is_none());
    let o = export_vehicle(&s, &ExportOptions { name: "toplevel".into(), ..Default::default() }).unwrap();
    assert_eq!(o.report.warnings.iter().filter(|w| w.contains("'my_marker'") && w.contains("not exported")).count(), 1, "{:?}", o.report.warnings);
}

/// A chassis without a node above it, one inside another part, and a part with a bone name of the
/// car.
#[test]
fn odd_trees() {
    // the chassis is itself a root: it keeps its place, and its helpers are bones
    let mut s = Scene { name: "car".into(), ..Default::default() };
    paint(&mut s);
    let ch = node(&mut s, "chassis", NodeKind::Dummy, None, [0.0, 0.3, 0.0]);
    node(&mut s, "bodyshell", NodeKind::Mesh, Some(ch), [0.0; 3]);
    node(&mut s, "siren1", NodeKind::Dummy, Some(ch), [0.0; 3]);
    let r = Rig::build(&s);
    assert_eq!((r.bones.len(), r.bones[0].node, r.warnings.len()), (3, Some(ch), 0), "{:?}", r.warnings);
    assert!(upfit_export::rig_check::check(&s).findings.iter().all(|f| !f.rule.contains("duplicate")));

    // the chassis below a part with geometry: it is the root, the part hangs on it, once each
    let mut s = Scene { name: "car".into(), ..Default::default() };
    paint(&mut s);
    let layer = node(&mut s, "Layer 0", NodeKind::Layer, None, [0.0; 3]);
    let root = node(&mut s, "#Root_0", NodeKind::Group, Some(layer), [0.0; 3]);
    let shell = node(&mut s, "shell", NodeKind::Mesh, Some(root), [0.0; 3]);
    let ch = node(&mut s, "chassis", NodeKind::Dummy, Some(shell), [0.0; 3]);
    node(&mut s, "bodyshell", NodeKind::Mesh, Some(ch), [0.0; 3]);
    let r = Rig::build(&s);
    let b: Vec<_> = r.bones.iter().map(|b| (b.name.as_str(), b.parent)).collect();
    assert_eq!((b, r.parts.len()), (vec![("chassis", None), ("bodyshell", Some(0)), ("shell", Some(0))], 2));

    // the same name as a door of the car: one bone, the car's settings, said aloud
    let mut s = car(Car::Layer);
    let before = Rig::build(&s);
    let door = node(&mut s, "door_dside_f", NodeKind::Compound, None, [0.0; 3]);
    s.nodes[door].props.push(("upfit.joint".into(), "none".into()));
    let m = node(&mut s, "door_dside_f L0", NodeKind::Mesh, Some(door), [0.0; 3]);
    s.nodes[m].lod = Some(LodSlot::from_mask(1));
    let r = Rig::build(&s);
    let i = r.find("door_dside_f").unwrap();
    assert_eq!((r.bones.len(), &r.bones[i].props, r.parts.len()), (before.bones.len(), &before.bones[i].props, before.parts.len() + 1));
    assert!(r.warnings.iter().any(|w| w.contains("'door_dside_f' at the top level has the name")), "{:?}", r.warnings);

    // no chassis at all: a single mesh is still exported, on a made-up one
    let mut s = Scene { name: "part".into(), ..Default::default() };
    paint(&mut s);
    node(&mut s, "box", NodeKind::Mesh, None, [0.0; 3]);
    let r = Rig::build(&s);
    assert_eq!((r.bones.len(), r.parts.len(), r.bones[0].node), (2, 1, None));
}
