//! Behaviour tests of every mesh operation on synthetic meshes.

use std::collections::BTreeSet;

use glam::{Mat4, Quat, Vec3};
use upfit_mesh::build::VERTEX_ID_PROP;
use upfit_mesh::fixtures::{cube_scene, scene_with, strip_scene};
use upfit_mesh::xform::{moved_positions, nearest_vertex, snap_angle, snap_grid, soft_weights};
use upfit_mesh::*;
use upfit_scene::edit::{History, SceneEdit};
use upfit_scene::edit_collision::{decode_runs, encode_runs, COL_SURFACE_PROP};
use upfit_scene::{Mesh, Scene};

fn dump(s: &Scene) -> String {
    format!("{:?}|{:?}|{:?}", s.nodes, s.meshes, s.props)
}

/// Apply through a History, check undo gives the exact original and redo the exact result.
fn apply(s: &mut Scene, e: SceneEdit) -> String {
    let before = dump(s);
    let mut h = History::new();
    h.apply(s, e).expect("edit applies");
    let after = dump(s);
    h.undo(s).unwrap();
    assert_eq!(dump(s), before, "undo restores the document exactly");
    h.redo(s).unwrap();
    assert_eq!(dump(s), after, "redo gives the same result");
    after
}

/// Full record of a render vertex (bits).
fn rec(m: &Mesh, v: usize) -> String {
    format!(
        "{:?}{:?}{:?}{:?}{:?}",
        m.positions[v].map(f32::to_bits),
        m.normals.as_ref().map(|n| n[v].map(f32::to_bits)),
        m.tangents.as_ref().map(|n| n[v].map(f32::to_bits)),
        m.uvs.iter().map(|u| u[v].map(f32::to_bits)).collect::<Vec<_>>(),
        m.colors.iter().map(|c| c[v]).collect::<Vec<_>>()
    )
}

fn records(m: &Mesh) -> Vec<String> {
    (0..m.positions.len()).map(|v| rec(m, v)).collect()
}

/// Signed volume (positive for a closed mesh wound outwards).
fn volume(m: &Mesh) -> f32 {
    m.indices.chunks_exact(3).map(|t| {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        a.dot(b.cross(c)) / 6.0
    }).sum()
}

fn closed(s: &Scene, node: usize) -> bool {
    let i = info(s, node).unwrap();
    i.border_edges == 0 && i.non_manifold_edges == 0
}

fn prop_len(s: &Scene, node: usize, key: &str) -> Option<usize> {
    s.nodes[node].props.iter().find(|(k, _)| k == key).and_then(|(_, v)| decode_runs(v)).map(|v| v.len())
}

fn mesh(s: &Scene, node: usize) -> &Mesh {
    &s.meshes[s.nodes[node].mesh.unwrap()]
}

// ---------------------------------------------------------------- transforms --

#[test]
fn moving_a_corner_moves_every_seam_copy_and_keeps_hard_edges() {
    let mut s = cube_scene();
    let g = node_geometry(&s, 1).unwrap();
    let corner = g.topo.vert_of[0];
    let members = g.topo.members(corner).to_vec();
    assert_eq!(members.len(), 3, "a cube corner is three render vertices (one per side)");
    let before = mesh(&s, 1).clone();
    let e = transform_edit(&s, 1, &SubSelection::vertices([corner]), &Transform::translate(Vec3::new(0.0, 0.0, 0.5))).unwrap().unwrap();
    apply(&mut s, e);
    let m = mesh(&s, 1);
    for &r in &members {
        assert_eq!(Vec3::from(m.positions[r as usize]) - Vec3::from(before.positions[r as usize]), Vec3::new(0.0, 0.0, 0.5));
    }
    // corner normals still differ per side: the box edges stay hard
    let ns: BTreeSet<[u32; 3]> = members.iter().map(|&r| m.normals.as_ref().unwrap()[r as usize].map(f32::to_bits)).collect();
    assert_eq!(ns.len(), 3);
    // the opposite side (not touching the corner) is bit-identical
    let touching: BTreeSet<u32> = g.topo.faces_of_vertex(corner).iter().flat_map(|&f| before.indices[f as usize * 3..f as usize * 3 + 3].to_vec()).collect();
    for v in 0..24 {
        if !touching.contains(&(v as u32)) {
            assert_eq!(rec(m, v), rec(&before, v), "vertex {v} untouched");
        }
    }
    // UVs / colours of the moved vertices too
    for &r in &members {
        assert_eq!(m.uvs[0][r as usize], before.uvs[0][r as usize]);
        assert_eq!(m.colors[1][r as usize], before.colors[1][r as usize]);
    }
    assert!(closed(&s, 1));
}

#[test]
fn soft_selection_weights_fall_off_along_the_surface_and_by_distance() {
    let s = strip_scene(8);
    let g = node_geometry(&s, 1).unwrap();
    let t = &g.topo;
    // logical vertex at (0,0,0)
    let v0 = (0..t.vertex_count() as u32).find(|&v| t.positions[v as usize] == Vec3::ZERO).unwrap();
    let sel: BTreeSet<u32> = [v0].into();
    let soft = SoftSelection { radius: 3.0, falloff: Falloff::Linear, metric: SoftMetric::Surface };
    let w = soft_weights(t, &sel, Some(&soft));
    let at = |x: f32, z: f32| (0..t.vertex_count() as u32).find(|&v| t.positions[v as usize] == Vec3::new(x, 0.0, z)).unwrap();
    assert_eq!(w[&v0].0, 1.0);
    assert!((w[&at(1.0, 0.0)].0 - 2.0 / 3.0).abs() < 1e-5);
    assert!((w[&at(2.0, 0.0)].0 - 1.0 / 3.0).abs() < 1e-5);
    assert!(!w.contains_key(&at(3.0, 0.0)));
    // along edges (0,0)->(1,1) is a diagonal edge of length sqrt 2 or two edges
    let d = soft_weights(t, &sel, Some(&SoftSelection { metric: SoftMetric::Distance, ..soft }));
    assert!((d[&at(1.0, 1.0)].0 - (1.0 - 2f32.sqrt() / 3.0)).abs() < 1e-5);
    // moving with soft selection moves neighbours partially, the seam column as one
    let tr = Transform { soft: Some(soft), ..Transform::translate(Vec3::Y) };
    let moved = moved_positions(t, g.world, &SubSelection::vertices([v0]), &tr);
    assert!((moved[&at(1.0, 0.0)].y - 2.0 / 3.0).abs() < 1e-5);
}

#[test]
fn world_axes_pivots_and_snapping() {
    let mut s = cube_scene();
    // rotate the cube node 90 degrees about Y: world +X = local +Z
    s.nodes[1].local = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let g = node_geometry(&s, 1).unwrap();
    let all = SubSelection::all(&g.topo, ElementKind::Vertex);
    let tr = Transform { axes: Axes::World, ..Transform::translate(Vec3::X) };
    let moved = moved_positions(&g.topo, g.world, &all, &tr);
    for (v, p) in &moved {
        let d = *p - g.topo.positions[*v as usize];
        assert!((d - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5 || (d - Vec3::Z).length() < 1e-5, "world X is local +-Z: {d}");
        assert!((g.world.transform_vector3(d) - Vec3::X).length() < 1e-5);
    }
    // scale 2x about the selection centre (origin) doubles every coordinate
    let moved = moved_positions(&g.topo, g.world, &all, &Transform::scale(Vec3::splat(2.0)));
    for (v, p) in &moved {
        assert!((*p - g.topo.positions[*v as usize] * 2.0).length() < 1e-5);
    }
    // individual origins: two faces of opposite sides scaled about their own centres stay on their planes
    let two = SubSelection::faces([0, 1, 2, 3]); // +X and -X sides
    let tr = Transform { pivot: Pivot::IndividualOrigins, ..Transform::scale(Vec3::splat(0.5)) };
    let moved = moved_positions(&g.topo, g.world, &two, &tr);
    for (v, p) in &moved {
        assert_eq!(p.x.abs(), 1.0, "vertex {v} stays on its side plane");
    }
    // rotation about a world point
    let tr = Transform { pivot: Pivot::World(Vec3::ZERO), axes: Axes::World, ..Transform::rotate(Quat::from_rotation_y(std::f32::consts::PI)) };
    let moved = moved_positions(&g.topo, g.world, &all, &tr);
    for (v, p) in &moved {
        let q = g.topo.positions[*v as usize];
        assert!((*p - Vec3::new(-q.x, q.y, -q.z)).length() < 1e-5);
    }
    assert_eq!(snap_grid(Vec3::new(0.26, -0.24, 1.0), 0.25), Vec3::new(0.25, -0.25, 1.0));
    assert!((snap_angle(0.4, 15.0) - 30f32.to_radians()).abs() < 1e-6);
    let near = nearest_vertex(&g.topo, g.world, g.world.transform_point3(Vec3::splat(1.02)), 0.1, &BTreeSet::new()).unwrap();
    assert!((near.1 - g.world.transform_point3(Vec3::ONE)).length() < 1e-5);
}

// -------------------------------------------------------------------- delete --

#[test]
fn delete_faces_keeps_every_other_vertex_record_and_props_aligned() {
    let mut s = cube_scene();
    let before = mesh(&s, 1).clone();
    let e = delete(&s, 1, &SubSelection::faces([0, 1]), DeleteOptions::default()).unwrap().unwrap();
    apply(&mut s, e);
    let m = mesh(&s, 1);
    assert_eq!(m.triangle_count(), 10);
    assert_eq!(m.vertex_count(), 20, "the +X side's 4 vertices are cleaned up");
    assert_eq!(m.submeshes.len(), 1, "sub-mesh of material 1 emptied and dropped");
    assert_eq!(records(m), records(&before)[4..].to_vec(), "all other vertices bit-identical, in order");
    assert_eq!(prop_len(&s, 1, VERTEX_ID_PROP), Some(20));
    let ids = decode_runs(&s.nodes[1].props[0].1).unwrap();
    assert_eq!(ids, (4..24u32).map(|v| v % 5).collect::<Vec<_>>(), "light ids follow their vertices");
    // without cleanup the vertices stay
    let mut s2 = cube_scene();
    let e = delete(&s2, 1, &SubSelection::faces([0, 1]), DeleteOptions { cleanup_unused: false }).unwrap().unwrap();
    apply(&mut s2, e);
    assert_eq!(mesh(&s2, 1).vertex_count(), 24);
    // deleting a vertex deletes the faces using it
    let mut s3 = cube_scene();
    let e = delete(&s3, 1, &SubSelection::vertices([0]), DeleteOptions::default()).unwrap().unwrap();
    apply(&mut s3, e);
    assert!(mesh(&s3, 1).triangle_count() < 12);
}

// ----------------------------------------------------------------- duplicate --

#[test]
fn duplicate_makes_an_independent_copy() {
    let mut s = cube_scene();
    let out = duplicate_with_outcome(&s, 1, &SubSelection::faces([0, 1])).unwrap().unwrap();
    apply(&mut s, out.edit.clone());
    let m = mesh(&s, 1).clone();
    assert_eq!(m.triangle_count(), 14);
    assert_eq!(m.vertex_count(), 28);
    assert_eq!(m.submeshes[0].count, 12, "copies join the material-1 sub-mesh");
    assert_eq!(out.faces_after, [2, 3].into());
    let i = info(&s, 1).unwrap();
    assert_eq!(i.logical_vertices, 12, "the copy is separate (split group), not welded to the original");
    // moving the copy leaves the original alone
    let e = transform_edit(&s, 1, &SubSelection::faces(out.faces_after.clone()), &Transform::translate(Vec3::X)).unwrap().unwrap();
    apply(&mut s, e);
    let m2 = mesh(&s, 1);
    for v in 0..24 {
        assert_eq!(m2.positions[v], m.positions[v], "original vertex {v} did not move");
    }
    assert!(m2.positions[24..].iter().all(|p| p[0] == 2.0));
}

// ------------------------------------------------------------------- extrude --

#[test]
fn extrude_keeps_a_closed_mesh_closed_and_outward() {
    let mut s = cube_scene();
    assert!((volume(mesh(&s, 1)) - 8.0).abs() < 1e-4);
    let out = extrude_with_outcome(&s, 1, &SubSelection::faces([0, 1]), ExtrudeOptions { distance: 0.5, direction: ExtrudeDirection::RegionNormal }).unwrap().unwrap();
    apply(&mut s, out.edit.clone());
    let m = mesh(&s, 1);
    assert_eq!(m.triangle_count(), 20, "12 + 4 side quads");
    assert!(closed(&s, 1), "extrude of a closed mesh stays closed");
    assert!((volume(m) - 10.0).abs() < 1e-4, "volume 8 + 2x2x0.5, winding outward: {}", volume(m));
    assert_eq!(info(&s, 1).unwrap().logical_vertices, 12);
    for &f in &out.faces_after {
        for k in 0..3 {
            assert_eq!(m.positions[m.indices[f as usize * 3 + k] as usize][0], 1.5, "cap face {f} lifted");
        }
    }
    // side faces: flat normals pointing away from the cap axis, material of the source face
    assert_eq!(m.submeshes[0], upfit_scene::SubMesh { material: 1, start: 0, count: 30 });
    assert_eq!(prop_len(&s, 1, VERTEX_ID_PROP), Some(m.vertex_count()));
    // a vector extrude of a vertex-normal kind on a strip (open mesh)
    let mut s2 = strip_scene(4);
    let all = SubSelection::all(&node_geometry(&s2, 1).unwrap().topo, ElementKind::Face);
    let e = extrude(&s2, 1, &all, ExtrudeOptions { distance: 0.2, direction: ExtrudeDirection::VertexNormals }).unwrap().unwrap();
    apply(&mut s2, e);
    assert!(mesh(&s2, 1).positions.iter().any(|p| (p[1] - 0.2).abs() < 1e-6));
}

// --------------------------------------------------------------- weld / split --

#[test]
fn split_then_weld_restores_the_logical_vertex_count() {
    let mut s = strip_scene(4);
    let i0 = info(&s, 1).unwrap();
    let g = node_geometry(&s, 1).unwrap();
    let mid: Vec<u32> = (0..g.topo.vertex_count() as u32).filter(|&v| g.topo.positions[v as usize].x == 2.0).collect();
    assert_eq!(mid.len(), 2, "the UV-seam column is two logical vertices (one per row)");
    let e = split(&s, 1, &SubSelection::vertices(mid.clone())).unwrap().unwrap();
    apply(&mut s, e);
    let i1 = info(&s, 1).unwrap();
    assert!(i1.logical_vertices > i0.logical_vertices, "split makes the faces at the column independent");
    // weld everything back within 1 mm
    let g = node_geometry(&s, 1).unwrap();
    let all = SubSelection::all(&g.topo, ElementKind::Vertex);
    let e = weld(&s, 1, &all, WeldOptions { tolerance: 0.001 }).unwrap().unwrap();
    apply(&mut s, e);
    let i2 = info(&s, 1).unwrap();
    assert_eq!(i2.logical_vertices, i0.logical_vertices);
    assert_eq!(i2.faces, i0.faces);
    assert_eq!(i2.border_edges, i0.border_edges);
    // UV seam survives the weld: render vertices with different UVs stay separate
    assert!(mesh(&s, 1).vertex_count() >= mesh(&strip_scene(4), 1).vertex_count());
}

#[test]
fn split_faces_and_edges() {
    let mut s = strip_scene(4);
    let e = split(&s, 1, &SubSelection::faces([0, 1])).unwrap().unwrap();
    apply(&mut s, e);
    let i = info(&s, 1).unwrap();
    assert_eq!(i.logical_vertices, 12, "first quad's two shared corners are now separate");
    let mut s = strip_scene(4);
    let g = node_geometry(&s, 1).unwrap();
    // the vertical edge at x = 1
    let a = (0..g.topo.vertex_count() as u32).find(|&v| g.topo.positions[v as usize] == Vec3::new(1.0, 0.0, 0.0)).unwrap();
    let b = (0..g.topo.vertex_count() as u32).find(|&v| g.topo.positions[v as usize] == Vec3::new(1.0, 0.0, 1.0)).unwrap();
    let e_id = g.topo.edge_between(a, b).unwrap();
    let e = split(&s, 1, &SubSelection::edges([e_id])).unwrap().unwrap();
    apply(&mut s, e);
    assert_eq!(info(&s, 1).unwrap().logical_vertices, 12, "cut along one edge: its two ends doubled");
}

#[test]
fn target_weld_and_collapse() {
    let mut s = strip_scene(2);
    let g = node_geometry(&s, 1).unwrap();
    let at = |x: f32, z: f32| (0..g.topo.vertex_count() as u32).find(|&v| g.topo.positions[v as usize] == Vec3::new(x, 0.0, z)).unwrap();
    let e = weld_target(&s, 1, at(1.0, 1.0), at(1.0, 0.0)).unwrap().unwrap();
    apply(&mut s, e);
    let i = info(&s, 1).unwrap();
    assert_eq!(i.logical_vertices, 5);
    assert_eq!(i.faces, 2, "the two triangles using the collapsed edge are gone");
    assert!(mesh(&s, 1).positions.iter().all(|p| *p != [1.0, 0.0, 1.0]));
    let mut s = strip_scene(2);
    let g = node_geometry(&s, 1).unwrap();
    let e = collapse(&s, 1, &SubSelection::faces([0])).unwrap().unwrap();
    apply(&mut s, e);
    let i = info(&s, 1).unwrap();
    assert_eq!(i.logical_vertices, g.topo.vertex_count() - 2);
    assert!(i.faces < 4);
}

// -------------------------------------------------------------------- normals --

#[test]
fn flip_twice_is_the_identity_and_reverses_winding() {
    let mut s = cube_scene();
    let orig = dump(&s);
    let v0 = volume(mesh(&s, 1));
    let e = flip(&s, 1, &SubSelection::faces([0, 1])).unwrap().unwrap();
    apply(&mut s, e);
    let m = mesh(&s, 1);
    assert!((volume(m) - (v0 - 2.0 * 8.0 / 6.0)).abs() < 1e-4, "the +X side now winds inwards");
    assert_eq!(m.normals.as_ref().unwrap()[0], [-1.0, 0.0, 0.0]);
    assert_eq!(m.tangents.as_ref().unwrap()[0][3], -1.0);
    let e = flip(&s, 1, &SubSelection::faces([0, 1])).unwrap().unwrap();
    apply(&mut s, e);
    assert_eq!(dump(&s), orig);
}

#[test]
fn recalc_normals_smooth_and_hard_edges() {
    let mut s = cube_scene();
    // 45 degrees: every box edge is 90 -> all hard: normals stay the face normals
    let e = recalc_normals(&s, 1, &SubSelection::default(), RecalcOptions::default()).unwrap();
    if let Some(e) = e {
        apply(&mut s, e);
    }
    assert_eq!(info(&s, 1).unwrap().hard_edges, 12);
    // 180 degrees: everything smooth (corner normals point diagonally)
    let e = recalc_normals(&s, 1, &SubSelection::default(), RecalcOptions { angle_deg: 180.0, ..Default::default() }).unwrap().unwrap();
    apply(&mut s, e);
    let m = mesh(&s, 1);
    assert_eq!(info(&s, 1).unwrap().hard_edges, 0);
    let n = Vec3::from(m.normals.as_ref().unwrap()[0]);
    assert!((n.abs() - Vec3::splat(1.0 / 3f32.sqrt())).length() < 1e-5);
    assert_eq!(m.vertex_count(), 24, "UV seams keep their render vertices");
    for v in 0..24 {
        let t = m.tangents.as_ref().unwrap()[v];
        assert!(Vec3::new(t[0], t[1], t[2]).dot(Vec3::from(m.normals.as_ref().unwrap()[v])).abs() < 1e-5, "tangent re-orthogonalised");
    }
    // a single hard edge inside a closed fan changes nothing at its ends (it needs a loop)
    let g = node_geometry(&s, 1).unwrap();
    let side: Vec<u32> = SubSelection::faces([0, 1]).edge_set(&g.topo, FaceRule::Full).into_iter().filter(|&e| {
        let [a, b] = g.topo.edges[e as usize];
        (g.topo.positions[a as usize] - g.topo.positions[b as usize]).length() == 2.0
    }).collect();
    assert_eq!(side.len(), 4);
    assert!(set_edge_hardness(&s, 1, &SubSelection::edges([side[0]]), true).unwrap().is_none());
    // the loop of 4 edges around the +X side: hard
    let e = set_edge_hardness(&s, 1, &SubSelection::edges(side.clone()), true).unwrap().unwrap();
    apply(&mut s, e);
    assert_eq!(info(&s, 1).unwrap().hard_edges, 4);
    let m = mesh(&s, 1);
    assert_eq!(m.normals.as_ref().unwrap()[0], [1.0, 0.0, 0.0], "the +X side is flat again");
    // and soft again
    let g = node_geometry(&s, 1).unwrap();
    let side: Vec<u32> = SubSelection::faces([0, 1]).edge_set(&g.topo, FaceRule::Full).into_iter().collect();
    let e = set_edge_hardness(&s, 1, &SubSelection::edges(side), false).unwrap().unwrap();
    apply(&mut s, e);
    assert_eq!(info(&s, 1).unwrap().hard_edges, 0);
}

// --------------------------------------------------------------------- mirror --

#[test]
fn mirror_twice_returns_the_positions_and_copy_welds_the_seam() {
    let mut s = strip_scene(2);
    let orig = mesh(&s, 1).clone();
    let all = SubSelection::faces(0..4);
    let opts = MirrorOptions { plane: Plane { point: Vec3::new(0.5, 0.0, 0.0), normal: Vec3::X, world: false }, copy: false, weld_seam: None };
    for _ in 0..2 {
        let e = mirror(&s, 1, &all, opts).unwrap().unwrap();
        apply(&mut s, e);
    }
    let m = mesh(&s, 1);
    assert_eq!(m.vertex_count(), orig.vertex_count());
    for v in 0..m.vertex_count() {
        assert!((Vec3::from(m.positions[v]) - Vec3::from(orig.positions[v])).length() < 1e-5);
    }
    assert_eq!(m.indices, orig.indices, "winding reversed twice");
    // mirrored copy across x = 0 with the seam welded
    let mut s = strip_scene(2);
    let e = mirror(&s, 1, &all, MirrorOptions { plane: Plane::LOCAL_YZ, copy: true, weld_seam: Some(1e-4) }).unwrap().unwrap();
    apply(&mut s, e);
    let i = info(&s, 1).unwrap();
    assert_eq!(i.faces, 8);
    assert_eq!(i.logical_vertices, 10, "6 + 6 - 2 shared on the plane");
    let m = mesh(&s, 1);
    for t in m.indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        assert!((b - a).cross(c - a).y > 0.0, "mirrored faces still face up");
    }
    // without welding the seam stays open
    let mut s = strip_scene(2);
    let e = mirror(&s, 1, &all, MirrorOptions { plane: Plane::LOCAL_YZ, copy: true, weld_seam: None }).unwrap().unwrap();
    apply(&mut s, e);
    assert_eq!(info(&s, 1).unwrap().logical_vertices, 12);
}

// -------------------------------------------------------------- detach / attach --

#[test]
fn detach_and_attach_round_trip() {
    let mut s = cube_scene();
    let out = detach_with_outcome(&s, 1, &SubSelection::faces([0, 1]), &DetachOptions::default()).unwrap().unwrap();
    apply(&mut s, out.edit.clone());
    let nn = out.new_node.unwrap();
    assert_eq!(s.nodes[nn].name, "cube_detached");
    assert_eq!(s.nodes[nn].parent, Some(0));
    assert_eq!(s.nodes[0].children, vec![1, nn]);
    let d = mesh(&s, nn);
    assert_eq!((d.vertex_count(), d.triangle_count()), (4, 2));
    assert_eq!(d.submeshes[0].material, 1);
    assert_eq!(prop_len(&s, nn, VERTEX_ID_PROP), Some(4));
    assert_eq!(mesh(&s, 1).triangle_count(), 10);
    // attach it back: one node, all 12 faces, node removed
    let e = attach(&s, 1, nn).unwrap().unwrap();
    apply(&mut s, e);
    assert_eq!(s.nodes.len(), 2);
    let m = mesh(&s, 1);
    assert_eq!(m.triangle_count(), 12);
    assert_eq!(m.submeshes.iter().find(|x| x.material == 1).unwrap().count, 6);
    assert!((volume(m) - 8.0).abs() < 1e-4);
    assert_eq!(prop_len(&s, 1, VERTEX_ID_PROP), Some(24));
}

#[test]
fn attach_transforms_into_the_target_space() {
    let mut s = scene_with(vec![upfit_mesh::fixtures::cube_split(), upfit_mesh::fixtures::cube_split()]);
    s.nodes[2].local = Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0)) * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    s.nodes[1].local = Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0));
    let e = attach(&s, 1, 2).unwrap().unwrap();
    apply(&mut s, e);
    let m = mesh(&s, 1);
    assert_eq!(m.triangle_count(), 24);
    assert!((volume(m) - 16.0).abs() < 1e-3, "mirrored source: winding fixed, volume {}", volume(m));
    assert!(m.positions[24..].iter().all(|p| p[0] >= 3.0 - 1e-5 && p[0] <= 5.0 + 1e-5));
}

// ---------------------------------------------------------------- collision --

#[test]
fn collision_surfaces_follow_their_faces() {
    let mut s = cube_scene();
    let surf: Vec<u32> = (0..12).map(|f| 0x0001_0000 * (f + 1)).collect();
    s.nodes[1].props.push((COL_SURFACE_PROP.to_string(), encode_runs(&surf)));
    let e = delete(&s, 1, &SubSelection::faces([4, 5]), DeleteOptions::default()).unwrap().unwrap();
    apply(&mut s, e);
    let got = decode_runs(&s.nodes[1].props.iter().find(|(k, _)| k == COL_SURFACE_PROP).unwrap().1).unwrap();
    let want: Vec<u32> = (0..12).filter(|f| *f != 4 && *f != 5).map(|f| surf[f as usize]).collect();
    assert_eq!(got, want);
    let e = extrude(&s, 1, &SubSelection::faces([0]), ExtrudeOptions { distance: 0.1, direction: ExtrudeDirection::RegionNormal }).unwrap().unwrap();
    apply(&mut s, e);
    let got = decode_runs(&s.nodes[1].props.iter().find(|(k, _)| k == COL_SURFACE_PROP).unwrap().1).unwrap();
    assert_eq!(got.len(), mesh(&s, 1).triangle_count());
    assert_eq!(&got[2..8], &[surf[0]; 6], "side faces take the surface of the face they rise from");
}

// ------------------------------------------------------------------ journal --

#[test]
fn edits_serialise_compactly_and_replay() {
    let s = cube_scene();
    let e = extrude(&s, 1, &SubSelection::faces([0, 1]), ExtrudeOptions { distance: 0.5, direction: ExtrudeDirection::RegionNormal }).unwrap().unwrap();
    let SceneEdit::Batch { edits, .. } = &e else { panic!("extrude with props is a batch") };
    let SceneEdit::Mesh(me) = &edits[0] else { panic!() };
    let j = serde_json::to_string(&**me).unwrap();
    let back: upfit_scene::edit_mesh::MeshEdit = serde_json::from_str(&j).unwrap();
    assert_eq!(&back, &**me);
    let mut a = s.clone();
    let mut b = s.clone();
    SceneEdit::Mesh(Box::new(back)).apply(&mut a).unwrap();
    edits[0].apply(&mut b).unwrap();
    assert_eq!(dump(&a), dump(&b));
    assert!(j.len() < 6000, "journal line {} bytes", j.len());
    // a gizmo drag merges into one undo step
    let mut s = cube_scene();
    let mut h = History::new();
    for k in 1..=3 {
        let g = node_geometry(&s, 1).unwrap();
        let _ = g;
        let e = transform_edit(&s, 1, &SubSelection::vertices([0]), &Transform::translate(Vec3::Y * 0.1 * k as f32)).unwrap().unwrap();
        h.apply_merge(&mut s, e, Some("drag")).unwrap();
    }
    assert_eq!(h.undo_depth(), 1);
    h.undo(&mut s).unwrap();
    assert_eq!(dump(&s), dump(&cube_scene()));
}

#[test]
fn stubs_report_not_implemented() {
    let s = cube_scene();
    assert!(matches!(bevel(&s, 1, &SubSelection::faces([0]), 0.1), Err(MeshError::NotImplemented(_))));
    assert!(matches!(info(&s, 0), Err(MeshError::NoMesh(0))));
}
