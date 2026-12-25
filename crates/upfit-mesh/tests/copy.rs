//! Copy object / mirror object / Convert to Compound on synthetic scenes.

use glam::{Mat3, Mat4, Vec3};
use upfit_mesh::axis::{center_axis, convert_to_dummy, reset_axis_to_world, AxisOptions, AxisReset, CenterMode, DummyMesh};
use upfit_mesh::compound::{convert_to_compound, plan_compound, CompoundOptions};
use upfit_mesh::copy::*;
use upfit_mesh::fixtures::vehicle_scene;
use upfit_mesh::{MirrorAxis, PlaneBase};
use upfit_scene::edit::{History, SceneEdit};
use upfit_scene::{LodLevel, NodeKind, Scene};

fn find(s: &Scene, name: &str) -> usize {
    s.nodes.iter().position(|n| n.name == name).unwrap_or_else(|| panic!("no node {name}: {:?}", s.nodes.iter().map(|n| &n.name).collect::<Vec<_>>()))
}

fn fp(s: &Scene) -> String {
    format!("{s:?}")
}

fn world_points(s: &Scene, n: usize) -> Vec<Vec3> {
    let w = s.world_transform(n);
    s.meshes[s.nodes[n].mesh.unwrap()].positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect()
}

/// Every face's winding agrees with its vertex normals (in world space).
fn winding_ok(s: &Scene, n: usize) -> bool {
    let w = s.world_transform(n);
    let nm = Mat3::from_mat4(w).inverse().transpose();
    let m = &s.meshes[s.nodes[n].mesh.unwrap()];
    let p = world_points(s, n);
    let ns = m.normals.as_ref().unwrap();
    m.indices.chunks_exact(3).all(|t| {
        let g = (p[t[1] as usize] - p[t[0] as usize]).cross(p[t[2] as usize] - p[t[0] as usize]);
        let avg: Vec3 = t.iter().map(|&i| nm * Vec3::from(ns[i as usize])).sum();
        g.dot(avg) > 0.0
    })
}

fn apply(s: &mut Scene, h: &mut History, e: SceneEdit) {
    h.apply(s, e).unwrap();
}

fn check_links(s: &Scene) {
    for (i, n) in s.nodes.iter().enumerate() {
        for &c in &n.children {
            assert_eq!(s.nodes[c].parent, Some(i), "child {c} of {i}");
        }
        match n.parent {
            Some(p) => assert!(s.nodes[p].children.contains(&i)),
            None => assert!(s.roots.contains(&i)),
        }
        if let Some(m) = n.mesh {
            assert!(m < s.meshes.len());
        }
    }
}

#[test]
fn copy_compound_part_with_lods_and_collision() {
    let mut s = vehicle_scene();
    let before = fp(&s);
    let (n0, m0, mats) = (s.nodes.len(), s.meshes.len(), s.materials.len());
    let mut h = History::new();
    // copying a slot copies its part; without children only the slots come along
    let o = copy_node(&s, find(&s, "bonnet_L1"), &CopyOptions { offset: Vec3::new(0.0, 0.0, 0.5), ..Default::default() }).unwrap();
    assert_eq!(o.names.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["bonnet_copy", "bonnet_copy_L0", "bonnet_copy_L1", "bonnet_copy [COL]"]);
    assert_eq!(o.top, n0);
    let ch = o.edit.changes(&s);
    assert_eq!(ch.nodes_added, (n0..n0 + 4).collect::<Vec<_>>());
    assert_eq!(ch.meshes_added, (m0..m0 + 3).collect::<Vec<_>>());
    assert!(ch.node_map.is_none() && ch.mesh_map.is_none(), "appended: nothing renumbered");
    apply(&mut s, &mut h, o.edit.clone());
    check_links(&s);
    assert_eq!(h.undo_depth(), 1);
    assert_eq!(s.materials.len(), mats, "materials are shared, not duplicated");
    let (b, c) = (find(&s, "bonnet"), find(&s, "bonnet_copy"));
    assert_eq!(s.nodes[c].kind, NodeKind::Compound);
    assert_eq!(s.nodes[c].parent, s.nodes[b].parent);
    let parent = s.nodes[b].parent.unwrap();
    let pos = s.nodes[parent].children.iter().position(|&x| x == b).unwrap();
    assert_eq!(s.nodes[parent].children[pos + 1], c, "the copy sits right after the original");
    for (orig, copy) in [("bonnet_L0", "bonnet_copy_L0"), ("bonnet_L1", "bonnet_copy_L1"), ("bonnet [COL]", "bonnet_copy [COL]")] {
        let (a, k) = (find(&s, orig), find(&s, copy));
        assert_eq!(s.nodes[k].lod, s.nodes[a].lod, "{copy} keeps its slot");
        assert_eq!(s.nodes[k].local, Mat4::IDENTITY, "{copy} sits at its part");
        assert_eq!(s.nodes[k].props, s.nodes[a].props, "{copy} keeps collision surfaces etc.");
        let (ma, mk) = (&s.meshes[s.nodes[a].mesh.unwrap()], &s.meshes[s.nodes[k].mesh.unwrap()]);
        assert_ne!(s.nodes[a].mesh, s.nodes[k].mesh, "deep copy");
        assert_eq!(ma.positions, mk.positions);
        assert_eq!(ma.submeshes, mk.submeshes, "same materials");
        for (p, q) in world_points(&s, a).iter().zip(world_points(&s, k)) {
            assert!((q - *p - Vec3::new(0.0, 0.0, 0.5)).length() < 1e-5, "offset applied in world space");
        }
    }
    assert!(s.nodes.iter().all(|n| n.name != "bonnet_handle_copy"), "children only with_children");
    h.undo(&mut s).unwrap();
    assert_eq!(fp(&s), before, "undo is exact");
    h.redo(&mut s).unwrap();
    // with children: the handle comes too, same local transform
    let o = copy_node(&s, find(&s, "bonnet"), &CopyOptions { with_children: true, ..Default::default() }).unwrap();
    apply(&mut s, &mut h, o.edit);
    let hc = find(&s, "bonnet_copy2_handle");
    assert_eq!(s.nodes[hc].local, s.nodes[find(&s, "bonnet_handle")].local);
    assert_eq!(s.nodes[s.nodes[hc].parent.unwrap()].name, "bonnet_copy2");
    check_links(&s);
    h.undo(&mut s).unwrap();
    h.undo(&mut s).unwrap();
    assert_eq!(fp(&s), before);
}

#[test]
fn mirrored_copy_of_a_door_with_children() {
    let mut s = vehicle_scene();
    let before = fp(&s);
    let mut h = History::new();
    let door = find(&s, "door_dside_f");
    let o = mirrored_copy(&s, door, &CopyOptions { with_children: true, ..Default::default() }).unwrap();
    assert_eq!(o.names, [("door_dside_f".to_string(), "door_pside_f".to_string()), ("window_lf".into(), "window_rf".into())]);
    assert!(o.notes.iter().any(|n| n.contains("door_pside_f: hinge written as Z,0,72")), "{:?}", o.notes);
    apply(&mut s, &mut h, o.edit);
    check_links(&s);
    let (d, c) = (find(&s, "door_dside_f"), find(&s, "door_pside_f"));
    assert_eq!(upfit_scene::edit_rig::prop(&s.nodes[c], "upfit.joint"), Some("Z,0,72"), "mirrored hinge opens the other way");
    for (a, b) in [(d, c), (find(&s, "window_lf"), find(&s, "window_rf"))] {
        let (pa, pb) = (world_points(&s, a), world_points(&s, b));
        for (p, q) in pa.iter().zip(&pb) {
            assert!((*q - Vec3::new(-p.x, p.y, p.z)).length() < 1e-5, "{} {p} -> {q}", s.nodes[b].name);
        }
        assert!(winding_ok(&s, a) && winding_ok(&s, b), "faces still face outwards");
        assert!(s.world_transform(b).determinant() > 0.0, "bone frames stay proper rotations");
    }
    assert_eq!(s.nodes[find(&s, "window_rf")].parent, Some(c));
    h.undo(&mut s).unwrap();
    assert_eq!(fp(&s), before);
    // the counterpart exists now? mirror again -> name continues from the counterpart
    h.redo(&mut s).unwrap();
    let o = mirrored_copy(&s, door, &CopyOptions::default()).unwrap();
    assert_eq!(o.names[0].1, "door_pside_f_copy");
}

#[test]
fn naming_rules_and_reserved_names() {
    let mut s = vehicle_scene();
    let mut h = History::new();
    let si = find(&s, "siren1");
    assert_eq!(copy_name(&s, "siren1", false, &CopyNaming::Auto), "siren2");
    let o = copy_node(&s, si, &CopyOptions::default()).unwrap();
    assert_eq!(o.names[0].1, "siren2");
    assert!(o.notes.iter().any(|n| n.contains("siren2 is a GTA bone name")), "{:?}", o.notes);
    assert!(o.notes.iter().any(|n| n.contains("siren setting")), "{:?}", o.notes);
    apply(&mut s, &mut h, o.edit);
    assert_eq!(copy_node(&s, si, &CopyOptions::default()).unwrap().names[0].1, "siren3");
    assert_eq!(copy_name(&s, "bonnet", false, &CopyNaming::Auto), "bonnet_copy");
    assert_eq!(copy_name(&s, "siren1", false, &CopyNaming::Suffix("_b".into())), "siren1_b");
    assert_eq!(copy_name(&s, "door_dside_f", true, &CopyNaming::Auto), "door_pside_f");
    assert_eq!(copy_name(&s, "bonnet_L1", false, &CopyNaming::Auto), "bonnet_copy_L1", "LOD suffix kept");
    // explicit names must be free in the exporter's sense (case, LOD suffix ignored)
    for bad in ["SIREN2", "siren2", "bonnet"] {
        assert!(copy_node(&s, si, &CopyOptions { name: Some(bad.into()), ..Default::default() }).is_err(), "{bad}");
    }
    let o = copy_node(&s, si, &CopyOptions { name: Some("lightbar_lens".into()), ..Default::default() }).unwrap();
    assert_eq!(o.names[0].1, "lightbar_lens");
    // bone tag override dropped, vanilla-default hinge written explicitly on a renamed door copy
    let door = find(&s, "door_dside_f");
    s.nodes[door].props.retain(|(k, _)| k != "upfit.joint");
    s.nodes[door].props.push(("upfit.bone_tag".into(), "1234".into()));
    let o = copy_node(&s, door, &CopyOptions::default()).unwrap();
    apply(&mut s, &mut h, o.edit);
    let c = find(&s, "door_dside_f_copy");
    assert_eq!(upfit_scene::edit_rig::prop(&s.nodes[c], "upfit.joint"), Some("Z,-72,0"));
    assert_eq!(upfit_scene::edit_rig::prop(&s.nodes[c], "upfit.bone_tag"), None);
}

#[test]
fn instance_copy_shares_the_mesh_and_undoes() {
    let mut s = vehicle_scene();
    let before = fp(&s);
    let mut h = History::new();
    let w = find(&s, "wheel_lf");
    let o = copy_node(&s, w, &CopyOptions { mesh: CopyMesh::Instance, offset: Vec3::new(0.0, 0.0, 2.6), ..Default::default() }).unwrap();
    assert!(o.meshes_added.is_empty());
    apply(&mut s, &mut h, o.edit);
    let c = find(&s, "wheel_lf_copy");
    assert_eq!(s.nodes[c].mesh, s.nodes[w].mesh, "linked copy");
    assert_eq!(upfit_mesh::mesh_users(&s, s.nodes[w].mesh.unwrap()).len(), 2);
    h.undo(&mut s).unwrap();
    assert_eq!(fp(&s), before, "removing an instance node is allowed and exact");
    let spec = MirrorSpec::default();
    assert!(copy_node(&s, w, &CopyOptions { mesh: CopyMesh::Instance, mirror: Some(spec), ..Default::default() }).is_err(), "instance + mirrored shape refused");
    let axes_only = MirrorSpec { geometry: false, ..spec };
    assert!(copy_node(&s, w, &CopyOptions { mesh: CopyMesh::Instance, mirror: Some(axes_only), ..Default::default() }).is_ok());
}

#[test]
fn mirror_in_place_geometry_matrix_children() {
    let s0 = vehicle_scene();
    let door = find(&s0, "door_dside_f");
    let win = find(&s0, "window_lf");
    let (pd, pw) = (world_points(&s0, door), world_points(&s0, win));
    for (geometry, matrix, children) in [(true, true, true), (true, false, true), (false, true, true), (true, true, false)] {
        let mut s = s0.clone();
        let spec = MirrorSpec { geometry, matrix, affect_children: children, ..Default::default() };
        let e = mirror_object(&s, door, &spec).unwrap().unwrap();
        let mut h = History::new();
        apply(&mut s, &mut h, e);
        let qd = world_points(&s, door);
        if geometry {
            // the shape lands on the mirrored world points (both with and without the axes)
            for (p, q) in pd.iter().zip(&qd) {
                assert!((*q - Vec3::new(-p.x, p.y, p.z)).length() < 1e-5, "{geometry} {matrix}");
            }
        } else {
            // axes only: placed at the mirror position, shape not reflected (mirrored set of
            // points only up to the part's own symmetry): the centre is mirrored
            let ca: Vec3 = pd.iter().copied().sum::<Vec3>() / pd.len() as f32;
            let cb: Vec3 = qd.iter().copied().sum::<Vec3>() / qd.len() as f32;
            assert!((cb - Vec3::new(-ca.x, ca.y, ca.z)).length() < 1e-4);
        }
        assert!(winding_ok(&s, door), "{geometry} {matrix} winding");
        let qw = world_points(&s, win);
        if children {
            if geometry {
                for (p, q) in pw.iter().zip(&qw) {
                    assert!((*q - Vec3::new(-p.x, p.y, p.z)).length() < 1e-5);
                }
            }
        } else {
            for (p, q) in pw.iter().zip(&qw) {
                assert!((*q - *p).length() < 1e-5, "children left out keep their place");
            }
        }
        if matrix {
            assert_eq!(upfit_scene::edit_rig::prop(&s.nodes[door], "upfit.joint"), Some("Z,0,72"));
        }
        h.undo(&mut s).unwrap();
        assert_eq!(fp(&s), fp(&s0), "undo exact ({geometry} {matrix} {children})");
    }
    // a mirror through the node's own origin keeps it in place
    let mut s = s0.clone();
    let e = mirror_object(&s, door, &MirrorSpec { base: PlaneBase::NodeOrigin, axis: MirrorAxis::X, ..Default::default() }).unwrap().unwrap();
    e.apply(&mut s).unwrap();
    assert!((s.world_transform(door).w_axis - s0.world_transform(door).w_axis).length() < 1e-5);
    // shared mesh refused
    let a = find(&s0, "shared_a");
    assert!(mirror_object(&s0, a, &MirrorSpec::default()).is_err());
}

#[test]
fn siren_recipe_copy_reset_centre_dummy_compound() {
    let mut s = vehicle_scene();
    let before = fp(&s);
    let mut h = History::new();
    let ao = AxisOptions::default();
    // 3. copy the lens mesh (siren1 -> siren2)
    let o = copy_node(&s, find(&s, "siren1"), &CopyOptions::default()).unwrap();
    apply(&mut s, &mut h, o.edit);
    let n = find(&s, "siren2");
    let w0 = world_points(&s, n);
    assert_eq!(upfit_scene::edit_rig::prop(&s.nodes[n], "upfit.vertex_ids"), Some("24:0"), "per-vertex light ids copied");
    // 4. reset to world, centre
    let e = reset_axis_to_world(&s, n, AxisReset::Full, ao).unwrap().unwrap();
    apply(&mut s, &mut h, e);
    let e = center_axis(&s, n, CenterMode::BoundsCenter, ao).unwrap().unwrap();
    apply(&mut s, &mut h, e);
    // 5. convert to dummy (mesh kept as siren2_mesh)
    let e = convert_to_dummy(&s, n, DummyMesh::KeepAsChild).unwrap();
    apply(&mut s, &mut h, e);
    let d = find(&s, "siren2");
    assert_eq!(s.nodes[d].kind, NodeKind::Dummy);
    // 9. convert to compound: the mesh child becomes the L0 slot
    let plan = plan_compound(&s, d, &CompoundOptions::default()).unwrap();
    assert_eq!(plan.part, d, "a dummy becomes the compound in place");
    assert_eq!(plan.slots.iter().map(|x| (x.1, x.2.as_str())).collect::<Vec<_>>(), [(LodLevel::L(0), "siren2_L0")]);
    let e = convert_to_compound(&s, d, &CompoundOptions::default()).unwrap();
    let ch = e.changes(&s);
    assert!(ch.is_incremental(), "nothing renumbered: {ch:?}");
    apply(&mut s, &mut h, e);
    check_links(&s);
    assert_eq!(s.nodes[d].kind, NodeKind::Compound);
    let l0 = find(&s, "siren2_L0");
    assert_eq!(s.nodes[l0].lod.unwrap().level, LodLevel::L(0));
    assert_eq!(s.nodes[l0].local, Mat4::IDENTITY);
    for (p, q) in w0.iter().zip(world_points(&s, l0)) {
        assert!((q - *p).length() < 1e-5, "the lens never moved in the world");
    }
    // Convert to Dummy on the compound gives back a dummy with a `siren2_L0` mesh child
    let e = convert_to_dummy(&s, d, DummyMesh::KeepAsChild).unwrap();
    let mut t = s.clone();
    e.apply(&mut t).unwrap();
    assert_eq!(t.nodes[d].kind, NodeKind::Dummy);
    assert_eq!(t.nodes[l0].lod, None);
    assert_eq!(t.nodes[l0].name, "siren2_L0");
    let e = convert_to_dummy(&s, d, DummyMesh::Discard).unwrap();
    let mut t = s.clone();
    e.apply(&mut t).unwrap();
    assert!(t.nodes.iter().all(|n| n.name != "siren2_L0"), "discarded");
    assert_eq!(t.nodes[find(&t, "siren2")].kind, NodeKind::Dummy);
    for _ in 0..5 {
        h.undo(&mut s).unwrap();
    }
    assert_eq!(fp(&s), before, "five steps undone exactly");
}

#[test]
fn mesh_node_to_compound_with_lower_lod_sibling() {
    let mut s = vehicle_scene();
    let before = fp(&s);
    // a plain mesh "siren1" with a plain sibling "siren1_L1" placed elsewhere (own transform)
    let si = find(&s, "siren1");
    let o = copy_node(&s, si, &CopyOptions { name: Some("siren1_L1".into()), offset: Vec3::new(0.0, 0.1, 0.0), ..Default::default() }).unwrap();
    o.edit.apply(&mut s).unwrap();
    let l1 = find(&s, "siren1_L1");
    let w1 = world_points(&s, l1);
    let w0 = world_points(&s, si);
    let snap = fp(&s);
    let plan = plan_compound(&s, si, &CompoundOptions::default()).unwrap();
    assert_eq!(plan.part, s.nodes.len(), "a mesh node gets a new compound");
    assert_eq!(plan.slots.iter().map(|x| x.1).collect::<Vec<_>>(), [LodLevel::L(0), LodLevel::L(1)]);
    assert_eq!(plan.reexpressed, [l1], "the L1 mesh is re-expressed in the part's axes");
    let e = convert_to_compound(&s, si, &CompoundOptions::default()).unwrap();
    let mut h = History::new();
    apply(&mut s, &mut h, e);
    check_links(&s);
    let c = find(&s, "siren1");
    assert_eq!(s.nodes[c].kind, NodeKind::Compound);
    assert_eq!(upfit_scene::edit_rig::prop(&s.nodes[c], "upfit.light_id"), Some("0"), "bone props move to the part");
    assert_eq!(s.nodes[si].name, "siren1_L0");
    assert_eq!(upfit_scene::edit_rig::prop(&s.nodes[si], "upfit.light_id"), None);
    assert_eq!(upfit_scene::edit_rig::prop(&s.nodes[si], "upfit.vertex_ids"), Some("24:0"), "mesh data props stay with the mesh");
    for (a, b) in [(si, &w0), (l1, &w1)] {
        for (p, q) in b.iter().zip(world_points(&s, a)) {
            assert!((q - *p).length() < 1e-5, "geometry stays in the world");
        }
    }
    h.undo(&mut s).unwrap();
    assert_eq!(fp(&s), snap);
    let _ = before;
    // refusals
    assert!(plan_compound(&s, find(&s, "bonnet_L0"), &CompoundOptions::default()).is_err(), "already a slot");
    assert!(plan_compound(&s, find(&s, "bonnet"), &CompoundOptions::default()).is_err(), "nothing to add");
    let w = find(&s, "wheel_lf");
    assert!(plan_compound(&s, find(&s, "bonnet"), &CompoundOptions { slots: vec![(w, LodLevel::L(1))] }).is_err(), "L1 taken");
    let ok = plan_compound(&s, find(&s, "bonnet"), &CompoundOptions { slots: vec![(w, LodLevel::L(2))] }).unwrap();
    assert_eq!(ok.slots[0].2, "bonnet_L2");
}

#[test]
fn edit_changes_and_face_maps() {
    use upfit_mesh::select::SubSelection;
    let s = vehicle_scene();
    // detach: one node + mesh appended, source faces renumbered
    let door = find(&s, "door_dside_f");
    let sel = SubSelection::faces([0u32, 1, 5]);
    let o = upfit_mesh::detach_with_outcome(&s, door, &sel, &Default::default()).unwrap().unwrap();
    let fm = o.face_map.clone().expect("detach renumbers the source's faces");
    assert_eq!(fm.map.len(), 12);
    assert_eq!((fm.map[0], fm.map[1], fm.map[5]), (None, None, None));
    assert_eq!(fm.map.iter().flatten().count(), 9);
    assert_eq!(fm.faces_after, 9);
    let mut t = s.clone();
    let tris_before: Vec<[u32; 3]> = s.meshes[s.nodes[door].mesh.unwrap()].indices.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
    o.edit.apply(&mut t).unwrap();
    let mb = &s.meshes[s.nodes[door].mesh.unwrap()];
    let ma = &t.meshes[t.nodes[door].mesh.unwrap()];
    for (old, new) in fm.map.iter().enumerate() {
        if let Some(nw) = new {
            // same corner positions
            let pos = |m: &upfit_scene::Mesh, f: usize| (0..3).map(|k| m.positions[m.indices[f * 3 + k] as usize]).collect::<Vec<_>>();
            assert_eq!(pos(mb, old), pos(ma, *nw as usize), "face {old} -> {nw}");
        }
    }
    let _ = tris_before;
    let ch = o.edit.changes(&s);
    assert_eq!(ch.nodes_added, [s.nodes.len()]);
    assert_eq!(ch.meshes_added, [s.meshes.len()]);
    assert_eq!(ch.meshes_changed, [s.nodes[door].mesh.unwrap()]);
    assert!(ch.is_incremental());
    // attach removes a node: the node map says how indices moved
    let a = find(&t, "window_lf");
    let new_node = o.new_node.unwrap();
    let e = upfit_mesh::attach(&t, new_node, a).unwrap();
    let e = e.unwrap_or_else(|| panic!("attach"));
    let _ = e;
    let sh = find(&t, "siren1");
    let e = upfit_mesh::attach(&t, sh, find(&t, "wheel_lf")).unwrap().unwrap();
    let ch = e.changes(&t);
    let wheel = find(&t, "wheel_lf");
    assert_eq!(ch.nodes_removed, [wheel]);
    let map = ch.node_map.clone().unwrap();
    let mut u = t.clone();
    e.apply(&mut u).unwrap();
    for (i, m) in map.iter().enumerate() {
        match m {
            Some(j) => assert_eq!(u.nodes[*j].name, t.nodes[i].name),
            None => assert_eq!(i, wheel),
        }
    }
    assert_eq!(e.node_remap(t.nodes.len()), Some(map), "node_remap agrees for LOD-node edits");
}
