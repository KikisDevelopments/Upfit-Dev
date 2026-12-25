//! Local axis edits: geometry, children, hinges, LOD / collision slots stay where
//! they are in the world; undo is exact; refusals say why.

use glam::{Mat4, Quat, Vec3};
use upfit_mesh::axis::*;
use upfit_mesh::*;
use upfit_scene::edit::{History, SceneEdit};
use upfit_scene::joint::{Axis, JointSetting, PROP_JOINT};
use upfit_scene::{NodeKind, Scene};

/// World-space tolerance for an axis-only edit (metres). Measured worst case is reported by
/// `max_world_error`; f32 storage of a re-expressed vertex costs ~1 ulp of its new coordinate.
const TOL: f32 = 2e-6;

fn vehicle() -> Scene {
    upfit_mesh::fixtures::vehicle_scene()
}

fn find(s: &Scene, name: &str) -> usize {
    s.nodes.iter().position(|n| n.name == name).unwrap_or_else(|| panic!("no node {name}"))
}

/// Exact document text (nodes + meshes + props; floats as shortest round-trip text).
fn snapshot(s: &Scene) -> String {
    serde_json::to_string(&(&s.nodes, &s.roots, &s.meshes, &s.props)).unwrap()
}

/// Every node's world transform and, for mesh nodes, world positions / normals.
struct World {
    xf: Vec<(String, Mat4)>,
    pts: Vec<(String, Vec<Vec3>, Vec<Vec3>)>,
}

fn world(s: &Scene) -> World {
    let mut xf = Vec::new();
    let mut pts = Vec::new();
    for (i, n) in s.nodes.iter().enumerate() {
        let w = s.world_transform(i);
        xf.push((n.name.clone(), w));
        if let Some(mi) = n.mesh {
            let m = &s.meshes[mi];
            let nm = w.inverse().transpose();
            let p = m.positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect();
            let nr = m.normals.iter().flatten().map(|v| nm.transform_vector3(Vec3::from(*v)).normalize()).collect();
            pts.push((n.name.clone(), p, nr));
        }
    }
    World { xf, pts }
}

/// Max world-position error over all mesh nodes present in both (by name), and max normal
/// angle error (radians).
fn max_world_error(a: &World, b: &World) -> (f32, f32) {
    let mut e = 0f32;
    let mut en = 0f32;
    for (name, p, n) in &a.pts {
        let Some((_, q, m)) = b.pts.iter().find(|x| &x.0 == name) else { continue };
        assert_eq!(p.len(), q.len(), "{name}");
        for (x, y) in p.iter().zip(q) {
            e = e.max((*x - *y).abs().max_element());
        }
        for (x, y) in n.iter().zip(m) {
            en = en.max(x.angle_between(*y));
        }
    }
    (e, en)
}

fn xf_of<'a>(w: &'a World, name: &str) -> &'a Mat4 {
    &w.xf.iter().find(|x| x.0 == name).unwrap().1
}

/// Apply through a History, check the world is unchanged (except the owner's axes), undo exact,
/// redo exact. Returns the scene after the edit.
fn apply_checked(s: &mut Scene, e: SceneEdit) -> Scene {
    let before = snapshot(s);
    let w0 = world(s);
    let mut h = History::new();
    h.apply(s, e).unwrap();
    assert_eq!(h.undo_depth(), 1, "one undo step");
    let w1 = world(s);
    let (ep, en) = max_world_error(&w0, &w1);
    assert!(ep <= TOL, "world positions moved by {ep}");
    assert!(en <= 1e-5, "world normals turned by {en}");
    let after = snapshot(s);
    h.undo(s).unwrap();
    assert_eq!(snapshot(s), before, "undo restores the exact document");
    h.redo(s).unwrap();
    assert_eq!(snapshot(s), after, "redo restores the exact edited document");
    s.clone()
}

#[test]
fn center_bonnet_compensates_every_slot_and_child() {
    let mut s = vehicle();
    let l0 = find(&s, "bonnet_L0");
    let bonnet = find(&s, "bonnet");
    assert_eq!(axis_owner(&s, l0), bonnet, "a LOD slot's axes belong to its part");
    let c = geometry_center(&s, l0, CenterMode::BoundsCenter).unwrap();
    let plan = plan_axis(&s, l0, { let mut m = s.world_transform(bonnet); m.w_axis = c.extend(1.0); m }, AxisOptions::default()).unwrap();
    assert_eq!(plan.owner, bonnet);
    assert_eq!(plan.meshes.len(), 3, "L0, L1 and collision compensated together");
    assert_eq!(plan.children, vec![find(&s, "bonnet_handle")]);
    assert!(plan.notes.iter().any(|n| n.contains("hinge point moves")), "{:?}", plan.notes);
    let w0 = world(&s);
    let e = center_axis(&s, l0, CenterMode::BoundsCenter, AxisOptions::default()).unwrap().unwrap();
    assert!(e.label().starts_with("Local axis: Centre bonnet"));
    assert!(upfit_scene::edit_axis::is_axis_edit(&e));
    // compact: the journal carries matrices, not the meshes
    let mut ms = Vec::new();
    e.geometry_meshes(&mut ms);
    assert_eq!(ms.len(), 3);
    let s1 = apply_checked(&mut s, e);
    let w1 = world(&s1);
    assert!((xf_of(&w1, "bonnet").w_axis.truncate() - c).length() < 1e-5, "origin at the bounding-box centre");
    // slots keep identity locals, the handle keeps its world transform
    assert_eq!(s1.nodes[l0].local, Mat4::IDENTITY);
    assert!(xf_of(&w1, "bonnet_handle").abs_diff_eq(*xf_of(&w0, "bonnet_handle"), 1e-5));
    // collision surfaces untouched
    let col = find(&s1, "bonnet [COL]");
    assert_eq!(s1.nodes[col].props, vec![("upfit.col_surfaces".to_string(), "12:00070000".to_string())]);
    // centring again is a no-op
    assert!(center_axis(&s1, bonnet, CenterMode::BoundsCenter, AxisOptions::default()).unwrap().is_none_or(|e| {
        let mut x = s1.clone();
        e.apply(&mut x).unwrap();
        (x.world_transform(bonnet).w_axis - s1.world_transform(bonnet).w_axis).length() < 1e-6
    }));
}

#[test]
fn vertex_average_differs_from_bounds_centre() {
    let mut s = vehicle();
    let w = find(&s, "wheel_lf");
    // pull the average: duplicate a few vertices far on one side
    let mi = s.nodes[w].mesh.unwrap();
    let m = &mut s.meshes[mi];
    for _ in 0..30 {
        m.positions.push([0.12, 0.36, 0.35]);
        m.normals.as_mut().unwrap().push([0.0, 1.0, 0.0]);
        m.tangents.as_mut().unwrap().push([1.0, 0.0, 0.0, 1.0]);
        m.uvs.iter_mut().for_each(|u| u.push([0.0, 0.0]));
        m.colors.iter_mut().for_each(|c| c.push([0; 4]));
    }
    let b = geometry_center(&s, w, CenterMode::BoundsCenter).unwrap();
    let a = geometry_center(&s, w, CenterMode::VertexAverage).unwrap();
    assert!((a - b).length() > 0.05, "{a} {b}");
    let e = center_axis(&s, w, CenterMode::VertexAverage, AxisOptions::default()).unwrap().unwrap();
    let s1 = apply_checked(&mut s, e);
    assert!((s1.world_transform(w).w_axis.truncate() - a).length() < 1e-5);
}

/// World direction of a node's hinge (GTA axis mapped to ZModeler node axes) times the sign of
/// its range, so "same hinge" = same vector.
fn hinge_world(s: &Scene, node: usize) -> (Vec3, f32, f32) {
    let JointSetting::Limit(l) = upfit_scene::joint::node_setting(&s.nodes[node]).unwrap() else { panic!() };
    let v = match l.axis {
        Axis::X => Vec3::X,
        Axis::Y => Vec3::Z,
        Axis::Z => Vec3::NEG_Y,
    };
    let w = s.world_transform(node);
    let r = glam::Mat3::from_mat4(w);
    let d = (r * v).normalize();
    // canonical: positive range direction
    (d, l.min, l.max)
}

/// World travel of a slide: its GTA axis as a plain vector in ZModeler node axes, times the end
/// that is not 0.
fn slide_world(s: &Scene, node: usize) -> Vec3 {
    let l = upfit_scene::joint::node_setting(&s.nodes[node]).unwrap().slide().unwrap();
    let v = match l.axis {
        Axis::X => Vec3::NEG_X,
        Axis::Y => Vec3::NEG_Z,
        Axis::Z => Vec3::Y,
    };
    s.world_transform(node).transform_vector3(v) * (l.min + l.max)
}

#[test]
fn slide_keeps_its_world_direction() {
    let mut s = vehicle();
    let door = find(&s, "door_dside_f");
    for text in ["slide X,0,0.5", "slide Y,-0.5,0", "slide Z,0,0.5"] {
        for q in [Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2), Quat::from_rotation_z(std::f32::consts::PI)] {
            s.nodes[door].props.retain(|p| p.0 != PROP_JOINT);
            s.nodes[door].props.push((PROP_JOINT.into(), text.into()));
            let before = slide_world(&s, door);
            let delta = AxisDelta { translate: Vec3::ZERO, rotate: q, space: Axes::Local };
            let e = move_axis(&s, door, delta, AxisOptions::default()).unwrap().unwrap();
            let s1 = apply_checked(&mut s.clone(), e);
            assert!((slide_world(&s1, door) - before).length() < 1e-4, "{text}: {before} -> {} {:?}", slide_world(&s1, door), s1.nodes[door].props);
        }
        // a mirrored copy slides the mirrored way
        let o = upfit_mesh::copy::CopyOptions { mirror: Some(upfit_mesh::copy::MirrorSpec::default()), ..Default::default() };
        let c = upfit_mesh::copy::copy_node(&s, door, &o).unwrap();
        let mut s1 = s.clone();
        c.edit.apply(&mut s1).unwrap();
        let want = slide_world(&s, door) * Vec3::new(-1.0, 1.0, 1.0);
        assert!((slide_world(&s1, c.top) - want).length() < 1e-4, "{text} mirrored: {want} {}", slide_world(&s1, c.top));
    }
}

#[test]
fn door_hinge_moves_with_axis_origin_and_keeps_world_direction() {
    let mut s = vehicle();
    let door = find(&s, "door_dside_f");
    let win = find(&s, "window_lf");
    let (d0, mn0, mx0) = hinge_world(&s, door);
    // move the hinge point 5 cm forward and turn the axes 90 degrees about the door's X
    let delta = AxisDelta { translate: Vec3::new(0.0, 0.0, -0.05), rotate: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), space: Axes::Local };
    let plan = plan_axis(&s, door, s.world_transform(door) * Mat4::from_translation(delta.translate) * Mat4::from_quat(delta.rotate), AxisOptions::default()).unwrap();
    assert!(plan.joint.is_some(), "the joint text is rewritten: {:?}", plan.notes);
    let w0 = world(&s);
    let e = move_axis(&s, door, delta, AxisOptions::default()).unwrap().unwrap();
    let s1 = apply_checked(&mut s, e);
    let (d1, mn1, mx1) = hinge_world(&s1, door);
    // same world hinge: either the same direction with the same range or the opposite one with
    // the range negated
    let same = (d1 - d0).length() < 1e-4 && (mn1 - mn0).abs() < 1e-4 && (mx1 - mx0).abs() < 1e-4;
    let flipped = (d1 + d0).length() < 1e-4 && (mn1 + mx0).abs() < 1e-4 && (mx1 + mn0).abs() < 1e-4;
    assert!(same || flipped, "{d0} [{mn0},{mx0}] -> {d1} [{mn1},{mx1}] ({:?})", upfit_scene::edit_rig::prop(&s1.nodes[door], PROP_JOINT));
    // the hinge point (bone origin) moved 5 cm on purpose
    let o0 = xf_of(&w0, "door_dside_f").w_axis.truncate();
    let o1 = s1.world_transform(door).w_axis.truncate();
    assert!(((o1 - o0).length() - 0.05).abs() < 1e-5);
    // the window keeps its world transform
    assert!(s1.world_transform(win).abs_diff_eq(*xf_of(&w0, "window_lf"), 1e-5));

    // FollowAxes leaves the joint text alone (the hinge turns with the axes, ZModeler style)
    let mut s2 = vehicle();
    let e = move_axis(&s2, door, delta, AxisOptions { hinge: HingeRule::FollowAxes }).unwrap().unwrap();
    let s2b = apply_checked(&mut s2, e);
    assert_eq!(upfit_scene::edit_rig::prop(&s2b.nodes[door], PROP_JOINT), Some("Z,-72,0"));

    // a pure move keeps the joint text
    let mut s3 = vehicle();
    let e = axis_to_point(&s3, door, Vec3::new(1.0, 1.0, -1.0), AxisOptions::default()).unwrap().unwrap();
    let s3b = apply_checked(&mut s3, e);
    assert_eq!(upfit_scene::edit_rig::prop(&s3b.nodes[door], PROP_JOINT), Some("Z,-72,0"));
    assert!((s3b.world_transform(door).w_axis.truncate() - Vec3::new(1.0, 1.0, -1.0)).length() < 1e-5);
}

#[test]
fn vanilla_default_hinge_is_written_when_axes_rotate() {
    let mut s = vehicle();
    let door = find(&s, "door_dside_f");
    s.nodes[door].props.clear(); // the exporter would use the vanilla Z,-72,0
    let e = move_axis(&s, door, AxisDelta { translate: Vec3::ZERO, rotate: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), space: Axes::Local }, AxisOptions::default()).unwrap().unwrap();
    let s1 = apply_checked(&mut s, e);
    // rotating about the hinge's own line (ZM Y) keeps axis Z
    assert_eq!(upfit_scene::edit_rig::prop(&s1.nodes[door], PROP_JOINT), None);
    let e = move_axis(&s1, door, AxisDelta { translate: Vec3::ZERO, rotate: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), space: Axes::Local }, AxisOptions::default()).unwrap().unwrap();
    let mut s2 = s1.clone();
    let s2 = apply_checked(&mut s2, e);
    assert!(upfit_scene::edit_rig::prop(&s2.nodes[door], PROP_JOINT).is_some_and(|j| j.starts_with('Y')), "{:?}", s2.nodes[door].props);
}

#[test]
fn siren_reset_to_world_moves_the_light_source() {
    let mut s = vehicle();
    let si = find(&s, "siren1");
    let plan = plan_axis(&s, si, Mat4::IDENTITY, AxisOptions::default()).unwrap();
    assert!(plan.notes.iter().any(|n| n.contains("siren light source moves")), "{:?}", plan.notes);
    let e = reset_axis_to_world(&s, si, AxisReset::Full, AxisOptions::default()).unwrap().unwrap();
    let s1 = apply_checked(&mut s, e);
    assert!(s1.world_transform(si).abs_diff_eq(Mat4::IDENTITY, 1e-6));
    // light ids per vertex untouched
    assert!(s1.nodes[si].props.contains(&("upfit.vertex_ids".to_string(), "24:0".to_string())));
    // the recipe: reset to world, then centre -> light source at the lens centre, world axes
    let c = geometry_center(&s1, si, CenterMode::BoundsCenter).unwrap();
    let e = center_axis(&s1, si, CenterMode::BoundsCenter, AxisOptions::default()).unwrap().unwrap();
    let mut s2 = s1.clone();
    let s2 = apply_checked(&mut s2, e);
    let w = s2.world_transform(si);
    assert!((w.w_axis.truncate() - c).length() < 1e-5);
    assert!(glam::Mat3::from_mat4(w).abs_diff_eq(glam::Mat3::IDENTITY, 1e-6));
    // orientation-only reset keeps the origin
    let mut s3 = vehicle();
    let o = s3.world_transform(si).w_axis;
    let e = reset_axis_to_world(&s3, si, AxisReset::Orientation, AxisOptions::default()).unwrap().unwrap();
    let s3 = apply_checked(&mut s3, e);
    assert!((s3.world_transform(si).w_axis - o).length() < 1e-5);
}

#[test]
fn reset_to_parent_copy_and_world_move() {
    let mut s = vehicle();
    let si = find(&s, "siren1");
    let wheel = find(&s, "wheel_lf");
    let chassis = find(&s, "chassis");
    let e = reset_axis_to_parent(&s, si, AxisOptions::default()).unwrap().unwrap();
    let s1 = apply_checked(&mut s, e);
    assert!(s1.nodes[si].local.abs_diff_eq(Mat4::IDENTITY, 1e-6));
    assert!(s1.world_transform(si).abs_diff_eq(s1.world_transform(chassis), 1e-6));
    let mut s2 = vehicle();
    let e = copy_axis_from(&s2, wheel, si, AxisOptions::default()).unwrap().unwrap();
    let s2b = apply_checked(&mut s2, e);
    assert!(s2b.world_transform(wheel).abs_diff_eq(s2b.world_transform(si), 1e-5));
    assert!(copy_axis_from(&s2b, wheel, si, AxisOptions::default()).unwrap().is_none_or(|e| {
        let mut x = s2b.clone();
        e.apply(&mut x).unwrap();
        x.world_transform(wheel).abs_diff_eq(s2b.world_transform(wheel), 1e-6)
    }));
    // world-space move: +10 cm world Y regardless of the node's rotation
    let mut s3 = vehicle();
    let o = s3.world_transform(si).w_axis.truncate();
    let e = move_axis(&s3, si, AxisDelta { translate: Vec3::new(0.0, 0.1, 0.0), rotate: Quat::IDENTITY, space: Axes::World }, AxisOptions::default()).unwrap().unwrap();
    let s3 = apply_checked(&mut s3, e);
    assert!((s3.world_transform(si).w_axis.truncate() - o - Vec3::new(0.0, 0.1, 0.0)).length() < 1e-5);
    // wheel: centring puts the wheel bone (axle) at the tyre centre
    let mut s4 = vehicle();
    let c = geometry_center(&s4, wheel, CenterMode::BoundsCenter).unwrap();
    let plan = plan_axis(&s4, wheel, { let mut m = s4.world_transform(wheel); m.w_axis = c.extend(1.0); m }, AxisOptions::default()).unwrap();
    assert!(plan.notes.iter().any(|n| n.contains("wheel centre")), "{:?}", plan.notes);
    let e = center_axis(&s4, wheel, CenterMode::BoundsCenter, AxisOptions::default()).unwrap().unwrap();
    let s4 = apply_checked(&mut s4, e);
    assert!((s4.world_transform(wheel).w_axis.truncate() - c).length() < 1e-5);
}

#[test]
fn shared_mesh_is_refused_with_the_reason() {
    let s = vehicle();
    let a = find(&s, "shared_a");
    // typed: the UI offers "make unique and continue"
    let err = center_axis(&s, a, CenterMode::BoundsCenter, AxisOptions::default()).unwrap_err();
    assert!(matches!(err, upfit_mesh::MeshError::SharedMesh { users: 2, .. }), "{err}");
    let b = find(&s, "shared_b");
    assert_eq!(upfit_mesh::instance::instances_of(&s, a), vec![a.min(b), a.max(b)]);
    assert!(err.to_string().contains("make it unique"), "{err}");
}

#[test]
fn center_on_selection_and_bounds_follow() {
    let mut s = vehicle();
    let si = find(&s, "siren1");
    // face 0-1 = the +X side of the cube
    let g = node_geometry(&s, si).unwrap();
    let sel = SubSelection::faces([0, 1]);
    let verts = sel.vertex_set(&g.topo);
    let lo = verts.iter().map(|&v| g.world_positions[v as usize]).fold(Vec3::INFINITY, Vec3::min);
    let hi = verts.iter().map(|&v| g.world_positions[v as usize]).fold(Vec3::NEG_INFINITY, Vec3::max);
    let e = center_axis_on(&s, si, &sel, AxisOptions::default()).unwrap().unwrap();
    let s1 = apply_checked(&mut s, e);
    let o = s1.world_transform(si).w_axis.truncate();
    // centre of the side (bounding box in the node's axes = the side's centre for a flat side)
    let mid = (lo + hi) * 0.5;
    assert!((o - mid).length() < 1e-5, "{o} {mid}");
    // the mesh bounds (node space) are recomputed from the data: now centred near the side
    let (blo, bhi) = s1.meshes[s1.nodes[si].mesh.unwrap()].bounds().unwrap();
    assert!(blo[0] < 0.0 && bhi[0] <= 1e-6, "{blo:?} {bhi:?}");
}

#[test]
fn degenerate_axes_refused() {
    let s = vehicle();
    let si = find(&s, "siren1");
    assert!(set_axis(&s, si, Mat4::ZERO, AxisOptions::default()).is_err());
    assert!(axis_to_point(&s, si, Vec3::NAN, AxisOptions::default()).is_err());
    assert!(matches!(set_axis(&s, 999, Mat4::IDENTITY, AxisOptions::default()), Err(MeshError::NoNode(999))));
}

#[test]
fn convert_to_dummy_keep_and_discard() {
    for mode in [DummyMesh::KeepAsChild, DummyMesh::Discard] {
        let mut s = vehicle();
        let si = find(&s, "siren1");
        let w_si = s.world_transform(si);
        let n0 = s.nodes.len();
        let before = snapshot(&s);
        let e = convert_to_dummy(&s, si, mode).unwrap();
        let mut h = History::new();
        h.apply(&mut s, e).unwrap();
        let d = find(&s, "siren1");
        assert_eq!(s.nodes[d].kind, NodeKind::Dummy);
        assert!(s.world_transform(d).abs_diff_eq(w_si, 1e-6), "the dummy sits at the old axes");
        assert!(s.nodes[d].props.contains(&("upfit.light_id".to_string(), "0".to_string())), "bone props move to the dummy");
        match mode {
            DummyMesh::KeepAsChild => {
                assert_eq!(s.nodes.len(), n0 + 1);
                let m = find(&s, "siren1_mesh");
                assert_eq!(s.nodes[m].parent, Some(d));
                assert_eq!(s.nodes[m].props, vec![("upfit.vertex_ids".to_string(), "24:0".to_string())]);
                assert!(s.world_transform(m).abs_diff_eq(w_si, 1e-6), "geometry unchanged");
            }
            DummyMesh::Discard => {
                assert_eq!(s.nodes.len(), n0);
                assert!(s.nodes.iter().all(|n| n.name != "siren1_mesh"));
                assert!(s.nodes[d].children.is_empty());
            }
        }
        for (i, n) in s.nodes.iter().enumerate() {
            for &c in &n.children {
                assert_eq!(s.nodes[c].parent, Some(i));
            }
        }
        h.undo(&mut s).unwrap();
        assert_eq!(snapshot(&s), before, "undo restores the exact document ({mode:?})");
    }
    // children of the converted node move to the dummy and keep their world transforms
    let mut s = vehicle();
    let door = find(&s, "door_dside_f");
    let ww = s.world_transform(find(&s, "window_lf"));
    let e = convert_to_dummy(&s, door, DummyMesh::Discard).unwrap();
    e.apply(&mut s).unwrap();
    let d = find(&s, "door_dside_f");
    let w = find(&s, "window_lf");
    assert_eq!(s.nodes[w].parent, Some(d));
    assert!(s.world_transform(w).abs_diff_eq(ww, 1e-6));
    assert_eq!(upfit_scene::edit_rig::prop(&s.nodes[d], PROP_JOINT), Some("Z,-72,0"));
    // refusals
    let s = vehicle();
    assert!(convert_to_dummy(&s, find(&s, "bonnet_L0"), DummyMesh::KeepAsChild).is_err());
    assert!(convert_to_dummy(&s, find(&s, "chassis"), DummyMesh::KeepAsChild).is_err());
    assert!(convert_to_dummy(&s, find(&s, "shared_a"), DummyMesh::Discard).unwrap_err().to_string().contains("shared"));
}

#[test]
fn affine_journal_is_compact() {
    let s = vehicle();
    let si = find(&s, "siren1");
    let e = reset_axis_to_world(&s, si, AxisReset::Full, AxisOptions::default()).unwrap().unwrap();
    let SceneEdit::Batch { edits, .. } = &e else { panic!() };
    let mesh_json: usize = edits
        .iter()
        .filter_map(|x| match x {
            SceneEdit::Mesh(m) => Some(serde_json::to_string(&**m).unwrap().len()),
            _ => None,
        })
        .sum();
    let whole = serde_json::to_string(&s.meshes[s.nodes[si].mesh.unwrap()]).unwrap().len();
    assert!(mesh_json < whole, "journal {mesh_json} B vs mesh {whole} B");
}

#[test]
fn mirror_across_world_and_parent_planes() {
    let s = vehicle();
    let si = find(&s, "siren1");
    let chassis = find(&s, "chassis");
    let g = node_geometry(&s, si).unwrap();
    let all = SubSelection::all(&g.topo, ElementKind::Face);
    for (base, point, normal) in [
        (PlaneBase::World, Vec3::ZERO, Vec3::X),
        (PlaneBase::WorldAt(Vec3::new(0.2, 0.0, 0.0)), Vec3::new(0.2, 0.0, 0.0), Vec3::X),
        (PlaneBase::ParentOrigin, s.world_transform(chassis).w_axis.truncate(), s.world_transform(chassis).transform_vector3(Vec3::X).normalize()),
    ] {
        let plane = Plane::across(&s, si, MirrorAxis::X, base);
        assert!(plane.world);
        assert!((plane.point - point).length() < 1e-6 && (plane.normal - normal).length() < 1e-6);
        let e = mirror(&s, si, &all, MirrorOptions { plane, copy: false, weld_seam: None }).unwrap().unwrap();
        let mut s1 = s.clone();
        e.apply(&mut s1).unwrap();
        let g1 = node_geometry(&s1, si).unwrap();
        // every mirrored world point reflects an original one across the plane
        for p in &g1.world_positions {
            let r = *p - 2.0 * (*p - point).dot(normal) * normal;
            assert!(g.world_positions.iter().any(|q| (*q - r).length() < 1e-4), "{p} has no mirror source");
        }
    }
    let p = Plane::across(&s, si, MirrorAxis::Y, PlaneBase::NodeOrigin);
    assert!(!p.world && p.normal == Vec3::Y);
}

#[test]
fn extrude_preview_matches_extrude() {
    let s = upfit_mesh::fixtures::cube_scene();
    let opts = ExtrudeOptions { distance: 0.3, direction: ExtrudeDirection::RegionNormal };
    let sel = SubSelection::faces([4, 5]);
    let pv = extrude_preview(&s, 1, &sel, opts).unwrap().unwrap();
    let out = extrude_with_outcome(&s, 1, &sel, opts).unwrap().unwrap();
    let mut s1 = s.clone();
    out.edit.apply(&mut s1).unwrap();
    let m = &s1.meshes[1 - 1];
    assert_eq!(serde_json::to_string(&pv.mesh.positions).unwrap(), serde_json::to_string(&m.positions).unwrap());
    assert_eq!(pv.mesh.indices, m.indices);
    assert_eq!(serde_json::to_string(&pv.mesh.uvs).unwrap(), serde_json::to_string(&m.uvs).unwrap());
    assert_eq!(pv.faces_after, out.faces_after);
    assert!(extrude_preview(&s, 1, &SubSelection::faces([]), opts).unwrap().is_none());
}

#[test]
fn extrude_side_walls_unroll_uvs() {
    let s = upfit_mesh::fixtures::cube_scene();
    let opts = ExtrudeOptions { distance: 0.5, direction: ExtrudeDirection::RegionNormal };
    let sel = SubSelection::faces([4, 5]);
    let n_old = s.meshes[0].positions.len();
    for side in [SideUvs::Unroll, SideUvs::Stretch] {
        let out = extrude_with_uvs(&s, 1, &sel, opts, side).unwrap().unwrap();
        let mut s1 = s.clone();
        out.edit.apply(&mut s1).unwrap();
        let m = &s1.meshes[0];
        // the side walls are the new triangles not in the cap; their bottom row lies at the old
        // border height (cube top y = 1), the top row at 1.5
        let caps = &out.faces_after;
        let mut checked = 0;
        for f in 0..m.indices.len() / 3 {
            if caps.contains(&(f as u32)) || m.indices[f * 3..f * 3 + 3].iter().all(|&v| (v as usize) < n_old) {
                continue;
            }
            let tri = &m.indices[f * 3..f * 3 + 3];
            let bottom: Vec<u32> = tri.iter().copied().filter(|&v| (m.positions[v as usize][1] - 1.0).abs() < 1e-5).collect();
            let top: Vec<u32> = tri.iter().copied().filter(|&v| (m.positions[v as usize][1] - 1.5).abs() < 1e-5).collect();
            assert_eq!(bottom.len() + top.len(), 3);
            for &b in &bottom {
                // the top-row vertex above it (same x, z)
                let above = (0..m.positions.len()).find(|&t| (m.positions[t][1] - 1.5).abs() < 1e-5 && (m.positions[t][0] - m.positions[b as usize][0]).abs() < 1e-6 && (m.positions[t][2] - m.positions[b as usize][2]).abs() < 1e-6 && top.contains(&(t as u32))).or_else(|| (0..m.positions.len()).find(|&t| (m.positions[t][1] - 1.5).abs() < 1e-5 && (m.positions[t][0] - m.positions[b as usize][0]).abs() < 1e-6 && (m.positions[t][2] - m.positions[b as usize][2]).abs() < 1e-6 && t >= n_old));
                let Some(t) = above else { continue };
                let d = (glam::Vec2::from(m.uvs[0][b as usize]) - glam::Vec2::from(m.uvs[0][t])).length();
                match side {
                    // cube side UV square = 1 UV unit over 2 m -> 0.5 m of wall = 0.25 UV
                    SideUvs::Unroll => {
                        assert!((d - 0.25).abs() < 1e-4, "unrolled wall height in UV {d}");
                        let u = m.uvs[0][b as usize];
                        assert!(u[0] < -1e-4 || u[0] > 1.0 + 1e-4 || u[1] < -1e-4 || u[1] > 1.0 + 1e-4, "bottom row unrolls outside the cap's UV square: {u:?}");
                    }
                    SideUvs::Stretch => assert!(d < 1e-6, "stretch keeps the border UVs"),
                }
                checked += 1;
            }
        }
        assert!(checked >= 8, "{side:?}: {checked} wall vertices checked");
    }
}

#[test]
fn clone_without_textures_keeps_everything_else() {
    let mut s = vehicle();
    s.textures.push(upfit_scene::Texture { name: "t".into(), dds: Some(vec![1, 2, 3]), width: 4, height: 4, mip_levels: 1, format: "DXT1".into(), dictionary: "x.ytd".into(), source_id: Some(3) });
    let c = s.clone_without_textures();
    assert_eq!(snapshot(&c), snapshot(&s));
    assert!(c.textures[0].dds.is_none());
    assert_eq!(c.textures[0].name, "t");
}
