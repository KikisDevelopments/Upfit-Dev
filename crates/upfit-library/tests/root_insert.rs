//! An insert puts a part at the top level, like a merge, exactly where the insert
//! under the stored bone put it; a bone or parent the caller names is still its parent.

use glam::{EulerRot, Mat4, Quat, Vec3};
use std::path::{Path, PathBuf};
use upfit_library::*;
use upfit_project::Project;
use upfit_scene::{LodSlot, Mesh, Node, NodeKind, Scene};

fn tmp(name: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-root-insert").join(format!("{name}-{}-{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Two crossed squares, `h` high.
fn mesh(name: &str, w: f32, h: f32) -> Mesh {
    Mesh {
        name: name.into(),
        positions: vec![[-w, 0.0, -w], [w, 0.0, -w], [w, 0.0, w], [-w, 0.0, w], [-w, h, -w], [w, h, -w], [w, h, w], [-w, h, w]],
        indices: vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7],
        ..Default::default()
    }
}

fn add(s: &mut Scene, name: &str, kind: NodeKind, parent: Option<usize>, local: Mat4) -> usize {
    let mut n = Node::new(name, kind);
    n.local = local;
    if kind == NodeKind::Mesh {
        n.mesh = Some(s.meshes.len());
        s.meshes.push(mesh(name, 0.3, 0.1));
    }
    s.add_node(n, parent)
}

fn turned(x: f32, y: f32, z: f32, at: [f32; 3]) -> Mat4 {
    Mat4::from_rotation_translation(Quat::from_euler(EulerRot::XYZ, x, y, z), Vec3::from(at))
}

/// Layer > root group > turned chassis with a turned, scaled door and four sirens.
fn car() -> Scene {
    let mut s = Scene { name: "car".into(), ..Default::default() };
    let l = add(&mut s, "Layer 0", NodeKind::Layer, None, Mat4::IDENTITY);
    let g = add(&mut s, "#Root_0", NodeKind::Group, Some(l), Mat4::IDENTITY);
    let ch = add(&mut s, "chassis", NodeKind::Dummy, Some(g), turned(0.1, 0.4, -0.2, [0.3, 0.5, -0.2]));
    let body = add(&mut s, "bodyshell", NodeKind::Mesh, Some(ch), Mat4::IDENTITY);
    s.meshes[0] = mesh("bodyshell", 2.0, 1.2);
    s.nodes[body].mesh = Some(0);
    add(&mut s, "door_dside_f", NodeKind::Mesh, Some(ch), turned(0.0, 0.7, 0.0, [0.9, 0.4, -0.5]) * Mat4::from_scale(Vec3::new(1.0, 1.25, 0.8)));
    for i in 1..=4 {
        add(&mut s, &format!("siren{i}"), NodeKind::Dummy, Some(ch), Mat4::IDENTITY);
    }
    s
}

/// A compound with its levels and a siren, and a loose mesh and siren beside it.
fn part() -> Scene {
    let mut s = Scene { name: "bar".into(), ..Default::default() };
    let c = add(&mut s, "lightbar", NodeKind::Compound, None, turned(0.0, 0.2, 0.0, [0.1, 0.0, 0.0]));
    let l0 = add(&mut s, "lightbar L0", NodeKind::Mesh, Some(c), Mat4::IDENTITY);
    s.nodes[l0].lod = Some(LodSlot::from_mask(1));
    add(&mut s, "siren1", NodeKind::Dummy, Some(c), turned(0.0, 0.0, 0.3, [0.2, 0.05, 0.0]));
    let foot = add(&mut s, "foot", NodeKind::Mesh, None, turned(0.3, 0.0, 0.0, [-0.4, 0.0, 0.1]));
    add(&mut s, "siren2", NodeKind::Dummy, Some(foot), Mat4::IDENTITY);
    s
}

fn worlds(s: &Scene, nodes: impl IntoIterator<Item = usize>) -> Vec<(String, Mat4)> {
    nodes.into_iter().map(|i| (s.nodes[i].name.clone(), s.world_transform(i))).collect()
}

fn same_place(a: &[(String, Mat4)], b: &[(String, Mat4)], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    for ((n, x), (m, y)) in a.iter().zip(b) {
        assert_eq!(n, m, "{what}");
        assert!(x.abs_diff_eq(*y, 1e-5), "{what}, {n}:\n{x}\n{y}");
    }
}

/// `attach_bone` naming the stored bone is the insert as it was before.
#[test]
fn every_node_stays_where_the_insert_under_the_bone_put_it() {
    let d = tmp("place");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    for (bone, offset) in [("chassis", [0.1, 1.3, 0.2]), ("door_dside_f", [0.0, 0.2, 0.1]), ("roof", [0.0; 3]), ("no_such_bone", [0.2, 0.0, 0.0]), ("", [1.0, 2.0, 3.0])] {
        let attach = Attach { bone: bone.into(), offset, rotation_deg: [10.0, -35.0, 5.0] };
        let id = lib.save_part(&part(), &[0, 3], AssetDraft { name: format!("Bar {bone}"), attach: Some(attach), ..Default::default() }).unwrap().id;
        let project = |n: &str| Project::create(d.join(format!("{n}{bone}.upfit")), car()).unwrap();
        let (mut a, mut b) = (project("under"), project("top"));
        let ra = lib.insert_asset(&mut a, &id, &InsertOptions { attach_bone: Some(bone.into()), ..Default::default() }).unwrap();
        let depth = b.undo_depth();
        let rb = lib.insert_asset(&mut b, &id, &InsertOptions::default()).unwrap();
        let of = |p: &Project, r: &InsertResult| worlds(p.scene(), r.nodes.iter().map(|&n| p.node_index(n).unwrap()));
        let (wa, wb) = (of(&a, &ra), of(&b, &rb));
        assert_eq!(wa.len(), 5);
        same_place(&wa, &wb, bone);

        let seat = match bone {
            "" => None,
            "door_dside_f" => Some("door_dside_f"),
            _ => Some("chassis"),
        };
        assert_eq!((ra.attached_to.as_deref(), ra.placed_at.as_deref()), (seat, seat));
        assert_eq!((rb.attached_to.as_deref(), rb.placed_at.as_deref()), (None, seat));
        for &r in &rb.roots {
            let i = b.node_index(r).unwrap();
            assert!(b.scene().nodes[i].parent.is_none() && b.scene().roots.contains(&i));
        }
        assert_eq!(rb.siren_map, [("siren1".to_string(), "siren5".to_string()), ("siren2".into(), "siren6".into())]);
        assert_eq!((b.undo_depth(), credits_for(&b).parts.len()), (depth + 1, 1));
        assert!(rb.warnings.iter().all(|w| !w.contains("attached to")), "{:?}", rb.warnings);
        assert_eq!(rb.warnings.len(), usize::from(matches!(bone, "roof" | "no_such_bone")), "{:?}", rb.warnings);
        assert_eq!(rb.virtual_point, ra.virtual_point);

        // the add-on way: the same document, also after undo and redo
        let mut c = project("edit");
        let n0 = c.scene().nodes.len();
        let e = lib.insert_edit(c.scene(), &id, &InsertOptions::default(), InsertAt::default()).unwrap();
        c.execute_scene_edit(&e.edit).unwrap();
        let tree = |p: &Project| p.scene().nodes.iter().map(|n| (n.name.clone(), n.parent, n.children.clone(), n.mesh, n.local)).collect::<Vec<_>>();
        assert_eq!((tree(&c), &c.scene().roots, e.attached_to), (tree(&b), &b.scene().roots, None));
        assert_eq!(e.roots.iter().map(|&i| c.scene().nodes[i].name.as_str()).collect::<Vec<_>>(), ["lightbar", "foot"]);
        let after = tree(&c);
        c.undo().unwrap();
        assert_eq!((c.scene().nodes.len(), c.scene().roots.len(), c.scene().meshes.len()), (n0, 1, 2));
        c.redo().unwrap();
        assert_eq!(tree(&c), after);
        // journaled, never saved: replayed on open
        drop(c);
        assert_eq!(tree(&Project::open(d.join(format!("edit{bone}.upfit"))).unwrap()), after);
        b.undo().unwrap();
        assert_eq!((b.scene().nodes.len(), b.scene().prop(PROP_PARTS)), (n0, None));
    }
}

/// `top`: inside the file's scene layer, as the app does it; still the top level, in the same place.
#[test]
fn the_top_level_can_be_inside_a_layer() {
    let d = tmp("layer");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    let mut s = car();
    // a layer root that is moved must not move the part
    s.nodes[1].local = turned(0.0, 0.3, 0.0, [0.5, 0.0, 1.0]);
    for bone in ["chassis", "door_dside_f", "roof", ""] {
        let attach = Attach { bone: bone.into(), offset: [0.1, 0.2, 0.3], rotation_deg: [10.0, -35.0, 5.0] };
        let id = lib.save_part(&part(), &[0, 3], AssetDraft { name: format!("Bar {bone}"), attach: Some(attach), ..Default::default() }).unwrap().id;
        let run = |n: &str, opts: InsertOptions| {
            let mut p = Project::create(d.join(format!("{n}{bone}.upfit")), s.clone()).unwrap();
            let r = lib.insert_asset(&mut p, &id, &opts).unwrap();
            let w = worlds(p.scene(), r.nodes.iter().map(|&n| p.node_index(n).unwrap()));
            (p, r, w)
        };
        let (_, _, none) = run("none", InsertOptions::default());
        let (mut p, r, layer) = run("layer", InsertOptions { top: Some(1), ..Default::default() });
        same_place(&none, &layer, bone);
        assert_eq!(r.attached_to, None);
        assert!(r.roots.iter().all(|&n| p.scene().nodes[p.node_index(n).unwrap()].parent == Some(1)));
        p.undo().unwrap();
        assert_eq!(p.scene().nodes.len(), s.nodes.len());
        // a bone the caller names wins
        let (p, r, _) = run("bone", InsertOptions { top: Some(1), attach_bone: Some("chassis".into()), ..Default::default() });
        assert_eq!(r.attached_to.as_deref(), Some("chassis"));
        assert!(r.roots.iter().all(|&n| p.scene().nodes[p.node_index(n).unwrap()].parent == Some(2)));
    }
}

/// `position` is a world point for the part's origin, whatever it is placed at; `parent` is kept.
#[test]
fn a_position_and_a_parent_of_the_caller() {
    let d = tmp("at");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    let mut one = Scene { name: "box".into(), ..Default::default() };
    add(&mut one, "box", NodeKind::Mesh, None, Mat4::IDENTITY);
    let s = car();
    let door = s.nodes.iter().position(|n| n.name == "door_dside_f").unwrap();
    for bone in ["chassis", "roof", "gone"] {
        let attach = Attach { bone: bone.into(), offset: [5.0; 3], rotation_deg: [0.0, 90.0, 0.0] };
        let id = lib.save_part(&one, &[0], AssetDraft { name: format!("Box {bone}"), attach: Some(attach), ..Default::default() }).unwrap().id;
        let run = |at: InsertAt| {
            let e = lib.insert_edit(&s, &id, &InsertOptions::default(), at).unwrap();
            let mut w = s.clone();
            e.edit.apply(&mut w).unwrap();
            (w.nodes[e.roots[0]].parent, w.world_transform(e.roots[0]), e)
        };
        let (parent, w, e) = run(InsertAt { position: Some([1.0, 2.0, 3.0]), ..Default::default() });
        assert!(parent.is_none() && w.w_axis.truncate().abs_diff_eq(Vec3::new(1.0, 2.0, 3.0), 1e-5), "{bone}: {w}");
        // turned like the bone it is made for, as before
        let ch = s.world_transform(s.nodes.iter().position(|n| n.name == "chassis").unwrap());
        assert!(glam::Mat3::from_mat4(w).abs_diff_eq(glam::Mat3::from_mat4(ch) * glam::Mat3::from_rotation_y(90f32.to_radians()), 1e-5));
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
        let (parent, w, e) = run(InsertAt { parent: Some(door), position: Some([1.0, 2.0, 3.0]) });
        assert_eq!((parent, e.attached_to.as_deref()), (Some(door), Some("door_dside_f")));
        assert!(w.w_axis.truncate().abs_diff_eq(Vec3::new(1.0, 2.0, 3.0), 1e-5), "{w}");
    }
}
