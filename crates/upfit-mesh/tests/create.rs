//! Primitives, hand-built polygons, patch tools, align, select helpers, Disabled flag,
//! UV follow-ups — behaviour on synthetic meshes with known answers, plus a journaled project
//! (undo / redo / crash replay / save-reopen byte-identical).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use glam::{Mat4, Quat, Vec3};
use upfit_mesh::align::*;
use upfit_mesh::create::*;
use upfit_mesh::find;
use upfit_mesh::fixtures::{cube_scene, strip_scene, uv_grid, vehicle_scene};
use upfit_mesh::patch::*;
use upfit_mesh::*;
use upfit_project::doc::{MaterialDoc, NodeDoc};
use upfit_project::Project;
use upfit_scene::{Mesh, Scene};

fn dbg_scene(s: &Scene) -> String {
    format!("{:?}{:?}{:?}{:?}", s.nodes, s.meshes, s.materials, s.roots)
}

fn apply(s: &mut Scene, e: &upfit_scene::edit::SceneEdit) {
    e.apply(s).unwrap();
}

/// Signed volume of a closed triangle mesh (positive = outward winding).
fn volume(m: &Mesh) -> f32 {
    m.indices.chunks_exact(3).map(|t| {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        a.dot(b.cross(c)) / 6.0
    }).sum()
}

fn check_shape(shape: PrimitiveShape, tris: usize) -> Mesh {
    let m = primitive_mesh(&shape, 2, true, 0).unwrap();
    assert_eq!(m.indices.len() / 3, tris, "{shape:?} triangle count");
    upfit_scene::edit_mesh::check_mesh(&m).unwrap();
    // UVs inside 0..1, both channels equal
    assert!(m.uvs[0].iter().all(|uv| (0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1])), "{shape:?} UVs inside 0..1");
    assert_eq!(m.uvs[0], m.uvs[1]);
    // stored normals agree with the face winding (right-hand rule), unit length
    let ns = m.normals.as_ref().unwrap();
    for t in m.indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        let fnrm = (b - a).cross(c - a).normalize();
        for &v in t {
            let n = Vec3::from(ns[v as usize]);
            assert!((n.length() - 1.0).abs() < 1e-4);
            assert!(n.dot(fnrm) > 0.0, "{shape:?}: normal against the winding");
        }
    }
    if shape.is_closed() {
        assert_eq!(open_edge_count(&m), 0, "{shape:?} closed");
        assert!(volume(&m) > 0.0, "{shape:?} outward");
        // convex shapes: every face looks away from the centre
        let c = m.positions.iter().map(|p| Vec3::from(*p)).sum::<Vec3>() / m.positions.len() as f32;
        for t in m.indices.chunks_exact(3) {
            let [a, b, cc] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
            assert!((b - a).cross(cc - a).dot((a + b + cc) / 3.0 - c) > 0.0, "{shape:?} face points inwards");
        }
    }
    m
}

#[test]
fn primitives_closed_outward_uvs_counts() {
    let m = check_shape(PrimitiveShape::Box { size: Vec3::new(2.0, 1.0, 0.5), segments: [1, 1, 1] }, 12);
    assert!((volume(&m) - 1.0).abs() < 1e-5);
    assert_eq!(m.positions.len(), 24, "hard box edges: 4 vertices per side");
    check_shape(PrimitiveShape::Box { size: Vec3::ONE, segments: [2, 3, 1] }, 2 * (2 * 3 + 2 * 1 + 3 * 1) * 2);
    let m = check_shape(PrimitiveShape::Cylinder { radius: 0.5, height: 2.0, sides: 16, height_segments: 1, caps: true, centered: false }, 64);
    let poly_area = 0.5 * 16.0 * 0.25 * (std::f32::consts::TAU / 16.0).sin();
    assert!((volume(&m) - poly_area * 2.0).abs() < 1e-4, "cylinder volume {}", volume(&m));
    check_shape(PrimitiveShape::Cylinder { radius: 0.5, height: 2.0, sides: 8, height_segments: 3, caps: false, centered: true }, 48);
    check_shape(PrimitiveShape::Cone { radius_bottom: 0.5, radius_top: 0.0, height: 1.0, sides: 16, height_segments: 1, caps: true, centered: false }, 32);
    check_shape(PrimitiveShape::Cone { radius_bottom: 0.5, radius_top: 0.2, height: 1.0, sides: 12, height_segments: 2, caps: true, centered: true }, 12 * 4 + 24);
    let m = check_shape(PrimitiveShape::Sphere { radius: 1.0, segments: 16, rings: 8 }, 16 * 2 * 6 + 32);
    assert!(volume(&m) > 3.5 && volume(&m) < 4.19, "sphere volume {}", volume(&m));
    check_shape(PrimitiveShape::Capsule { radius: 0.2, height: 1.0, sides: 12, rings: 4, height_segments: 1 }, 192);
    check_shape(PrimitiveShape::Capsule { radius: 0.5, height: 1.0, sides: 8, rings: 3, height_segments: 2 }, 8 * 2 * 4 + 16);
    let m = check_shape(PrimitiveShape::Plane { size: [1.0, 2.0], segments: [2, 3], two_sided: false }, 12);
    assert_eq!(open_edge_count(&m), 10);
    check_shape(PrimitiveShape::Plane { size: [1.0, 1.0], segments: [1, 1], two_sided: true }, 4);
    // refusals
    assert!(primitive_mesh(&PrimitiveShape::Box { size: Vec3::new(0.0, 1.0, 1.0), segments: [1; 3] }, 1, false, 0).is_err());
    assert!(primitive_mesh(&PrimitiveShape::Capsule { radius: 1.0, height: 1.0, sides: 8, rings: 2, height_segments: 1 }, 1, false, 0).is_err());
}

#[test]
fn smooth_and_hard_shading() {
    // cylinder side: smooth (shared normals around), rim: hard (caps have their own vertices)
    let m = primitive_mesh(&PrimitiveShape::Cylinder { radius: 1.0, height: 1.0, sides: 8, height_segments: 1, caps: true, centered: false }, 1, false, 0).unwrap();
    let t = Topology::new(&m);
    let hard = find::hard_edges(&t, &m);
    assert_eq!(hard.len(), 16, "two rims of 8 edges");
    let sphere = primitive_mesh(&PrimitiveShape::Sphere { radius: 1.0, segments: 12, rings: 6 }, 1, false, 0).unwrap();
    let t = Topology::new(&sphere);
    assert!(find::hard_edges(&t, &sphere).is_empty(), "a sphere has no creases");
    let bx = primitive_mesh(&PrimitiveShape::Box { size: Vec3::ONE, segments: [1; 3] }, 1, false, 0).unwrap();
    let t = Topology::new(&bx);
    assert_eq!(find::hard_edges(&t, &bx).len(), 12);
    assert_eq!(find::by_smoothing(&t, &bx, &BTreeSet::from([0])).len(), 2, "one box side");
}

#[test]
fn add_primitive_names_material_undo() {
    let mut s = vehicle_scene();
    let before = dbg_scene(&s);
    let chassis = 0;
    let mut o = PrimitiveOptions::new(PrimitiveShape::Box { size: Vec3::splat(0.1), segments: [1; 3] }, Some(chassis));
    o.transform = Mat4::from_translation(Vec3::new(0.0, 1.5, 0.2));
    let out = add_primitive(&s, &o).unwrap();
    assert_eq!(out.name, "box");
    assert_eq!(out.triangles, 12);
    apply(&mut s, &out.edit);
    assert_eq!(s.nodes[out.node].parent, Some(chassis));
    assert_eq!(s.nodes[out.node].mesh, Some(out.mesh));
    assert_eq!(s.meshes[out.mesh].submeshes[0].material, out.material);
    // second box: unique name
    let out2 = add_primitive(&s, &o).unwrap();
    assert_eq!(out2.name, "box_2");
    apply(&mut s, &out2.edit);
    // a name that is a bone name elsewhere is never reused
    o.name = Some("bonnet".into());
    let out3 = add_primitive(&s, &o).unwrap();
    assert_eq!(out3.name, "bonnet_2");
    // existing material + shader channels
    s.materials[1].shader = Some("vehicle_paint3".into());
    o.material = PrimitiveMaterial::Existing(1);
    o.name = None;
    let out4 = add_primitive(&s, &o).unwrap();
    apply(&mut s, &out4.edit);
    assert_eq!(s.meshes[out4.mesh].uvs.len(), 2, "paint3 samples UV1 (livery)");
    assert!(add_primitive(&s, &PrimitiveOptions { material: PrimitiveMaterial::Existing(99), ..o.clone() }).is_err());
    // undo all
    for e in [out4.edit, out2.edit, out.edit] {
        e.invert().apply(&mut s).unwrap();
    }
    s.materials[1].shader = None;
    assert_eq!(before, dbg_scene(&s));
}

#[test]
fn collision_primitive() {
    let mut s = vehicle_scene();
    let n0 = s.nodes.len();
    let mut o = PrimitiveOptions::new(PrimitiveShape::Cylinder { radius: 0.2, height: 0.4, sides: 10, height_segments: 1, caps: true, centered: true }, Some(1));
    o.target = PrimitiveTarget::Collision { surface: None };
    let out = add_primitive(&s, &o).unwrap();
    apply(&mut s, &out.edit);
    let n = &s.nodes[out.node];
    assert!(upfit_scene::edit_collision::is_col_node(n), "a [COL] slot");
    assert_eq!(n.name, "bonnet cylinder1 [COL]", "the part already has 'bonnet [COL]'");
    let m = &s.meshes[out.mesh];
    assert_eq!(m.positions.len(), 22, "welded: 2 rims + 2 centres");
    assert_eq!(open_edge_count(m), 0);
    assert!(volume(m) > 0.0);
    assert_eq!(upfit_scene::edit_collision::node_surface_words(&s, out.node).len(), m.indices.len() / 3);
    out.edit.invert().apply(&mut s).unwrap();
    assert_eq!(s.nodes.len(), n0);
}

#[test]
fn polygons_single_fan_strip() {
    let mut s = strip_scene(4);
    let before = s.meshes[0].clone();
    let g = node_geometry(&s, 1).unwrap();
    // strip border: z = 0 row; pick logical vertices at (0,0,0) and (1,0,0), new point below
    let find_v = |p: Vec3| (0..g.topo.vertex_count() as u32).find(|&l| (g.topo.positions[l as usize] - p).length() < 1e-5).unwrap();
    let a = find_v(Vec3::new(0.0, 0.0, 0.0));
    let b = find_v(Vec3::new(1.0, 0.0, 0.0));
    let pts = [PolyPoint::Vertex(a), PolyPoint::Vertex(b), PolyPoint::Point(Vec3::new(0.5, 0.0, -1.0))];
    let out = add_polygons(&s, 1, &pts, &PolygonOptions::default()).unwrap().unwrap();
    apply(&mut s, &out.edit);
    let m = &s.meshes[0];
    assert_eq!(m.indices.len() / 3, before.indices.len() / 3 + 1);
    // untouched vertices bit-for-bit
    for v in 0..before.positions.len() {
        assert_eq!(m.positions[v], before.positions[v]);
        assert_eq!(m.normals.as_ref().unwrap()[v], before.normals.as_ref().unwrap()[v]);
        assert_eq!(m.uvs[0][v], before.uvs[0][v]);
    }
    // winding follows the neighbours (normal +Y), new face is in faces_after
    let f = *out.faces_after.iter().next().unwrap();
    let t = Topology::for_node(&s, 1, m);
    assert!(t.face_normal(f).y > 0.99, "same side as the strip");
    // the shared edge is now manifold (2 faces)
    let e = t.edge_between(t.vert_of[m.indices[f as usize * 3] as usize], t.vert_of[m.indices[f as usize * 3 + 1] as usize]).unwrap();
    assert_eq!(t.faces_of_edge(e).len(), 2);
    // UV of the new point: affine fit needs 3 existing points; with 2 it is copied from the nearest
    out.edit.invert().apply(&mut s).unwrap();
    assert_eq!(format!("{:?}", s.meshes[0]), format!("{:?}", before));
    // fan / strip of new points only: winding as given (right-hand rule)
    let quad = [Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 1.0), Vec3::new(1.0, 1.0, 1.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.5, 1.0, -0.5)];
    let pts: Vec<PolyPoint> = quad.iter().map(|&p| PolyPoint::Point(p)).collect();
    let fan = add_polygons(&s, 1, &pts, &PolygonOptions { mode: PolyMode::Fan, ..Default::default() }).unwrap().unwrap();
    assert_eq!(fan.faces_after.len(), 3);
    let strip = add_polygons(&s, 1, &pts, &PolygonOptions { mode: PolyMode::Strip, ..Default::default() }).unwrap().unwrap();
    assert_eq!(strip.faces_after.len(), 3);
    let single = add_polygons(&s, 1, &pts, &PolygonOptions { mode: PolyMode::Single, material: Some(1), ..Default::default() }).unwrap().unwrap();
    assert_eq!(single.faces_after.len(), 3);
    let mut s2 = s.clone();
    apply(&mut s2, &single.edit);
    assert!(s2.meshes[0].submeshes.iter().any(|x| x.material == 1), "given material -> new sub-mesh");
    // refusals
    assert!(add_polygons(&s, 1, &pts[..2], &PolygonOptions::default()).is_err());
    let line: Vec<PolyPoint> = (0..3).map(|k| PolyPoint::Point(Vec3::new(k as f32, 2.0, 0.0))).collect();
    assert!(add_polygons(&s, 1, &line, &PolygonOptions::default()).is_err());
}

#[test]
fn polygon_uvs_projected_from_neighbours() {
    // flat 2 m grid with a known UV map u = x / 2, v = z / 2: a new point beyond the grid gets
    // the UV that map gives it (affine fit through the existing points of the polygon)
    let mut s = upfit_mesh::fixtures::scene_with(vec![uv_grid(2, 2.0, 1.0, 0.0)]);
    let g = node_geometry(&s, 1).unwrap();
    let at = |p: Vec3| (0..g.topo.vertex_count() as u32).find(|&l| (g.topo.positions[l as usize] - p).length() < 1e-5).unwrap();
    let pts = [PolyPoint::Vertex(at(Vec3::new(2.0, 0.0, 0.0))), PolyPoint::Point(Vec3::new(3.0, 0.0, 1.0)), PolyPoint::Vertex(at(Vec3::new(2.0, 0.0, 2.0))), PolyPoint::Vertex(at(Vec3::new(1.0, 0.0, 1.0)))];
    let out = add_polygons(&s, 1, &pts, &PolygonOptions::default()).unwrap().unwrap();
    assert_eq!(out.faces_after.len(), 2);
    apply(&mut s, &out.edit);
    let m = &s.meshes[0];
    let new_v = (0..m.positions.len()).find(|&v| m.positions[v] == [3.0, 0.0, 1.0]).unwrap();
    let got = m.uvs[0][new_v];
    assert!((got[0] - 1.5).abs() < 1e-4 && (got[1] - 0.5).abs() < 1e-4, "{got:?}");
    // channel 1 is constant 0.25, 0.75 everywhere: the fit reproduces it
    assert!((m.uvs[1][new_v][0] - 0.25).abs() < 1e-4 && (m.uvs[1][new_v][1] - 0.75).abs() < 1e-4);
    // tangents re-orthogonalised against the new normal; colour copied from the nearest point
    let n = Vec3::from(m.normals.as_ref().unwrap()[new_v]);
    let tg = m.tangents.as_ref().unwrap()[new_v];
    assert!(n.dot(Vec3::new(tg[0], tg[1], tg[2])).abs() < 1e-5);
}

/// Cube with its +Z side (faces 8, 9) deleted.
fn holed_cube() -> Scene {
    let mut s = cube_scene();
    let e = delete(&s, 1, &SubSelection::faces([8, 9]), DeleteOptions::default()).unwrap().unwrap();
    apply(&mut s, &e);
    s
}

#[test]
fn fill_hole_closes_the_cube() {
    let mut s = holed_cube();
    let before = s.clone();
    let info = find::select_info(&s, 1).unwrap();
    assert_eq!((info.open_edges, info.boundary_loops), (4, 1));
    let loops = boundary_loops(&s, 1).unwrap();
    assert_eq!(loops.len(), 1);
    assert_eq!(loops[0].len(), 4);
    let t = Topology::for_node(&s, 1, &s.meshes[0]);
    let edge = *find::open_edges(&t).iter().next().unwrap();
    let out = fill_hole(&s, 1, &BTreeSet::from([edge]), &FillOptions::default()).unwrap().unwrap();
    assert_eq!(out.quality.triangles, 2);
    assert_eq!(out.quality.against_surface, 0);
    assert!(out.quality.min_angle_deg > 44.0);
    apply(&mut s, &out.outcome.edit);
    let info = find::select_info(&s, 1).unwrap();
    assert_eq!(info.open_edges, 0, "closed again");
    assert!((volume(&s.meshes[0]) - 8.0).abs() < 1e-4, "volume {}", volume(&s.meshes[0]));
    // the box side is at 90 degrees to its neighbours: hard border -> new vertices with +Z normal
    let m = &s.meshes[0];
    for &f in &out.outcome.faces_after {
        for k in 0..3 {
            let n = m.normals.as_ref().unwrap()[m.indices[f as usize * 3 + k] as usize];
            assert!(n[2] > 0.99, "{n:?}");
        }
    }
    // undo exact
    out.outcome.edit.invert().apply(&mut s).unwrap();
    assert_eq!(format!("{:?}{:?}", s.meshes, s.nodes), format!("{:?}{:?}", before.meshes, before.nodes));
    // no hole near a closed cube
    let c = cube_scene();
    assert!(fill_hole(&c, 1, &BTreeSet::from([0]), &FillOptions::default()).is_err());
}

#[test]
fn fill_refuses_non_planar_and_reports_quality() {
    // an open cylinder (no caps) has two flat rim holes; a twisted ring is refused
    let mut s = upfit_mesh::fixtures::scene_with(vec![primitive_mesh(&PrimitiveShape::Cylinder { radius: 0.5, height: 1.0, sides: 12, height_segments: 1, caps: false, centered: false }, 1, false, 0).unwrap()]);
    let t = Topology::for_node(&s, 1, &s.meshes[0]);
    let open = find::open_edges(&t);
    let out = fill_hole(&s, 1, &open, &FillOptions::default()).unwrap().unwrap();
    assert_eq!(out.quality.loops, 2);
    assert_eq!(out.quality.triangles, 20);
    assert!(out.quality.non_planarity < 1e-4);
    apply(&mut s, &out.outcome.edit);
    assert_eq!(find::select_info(&s, 1).unwrap().open_edges, 0);
    assert!(volume(&s.meshes[0]) > 0.7, "outward fill: {}", volume(&s.meshes[0]));
    // saddle: a ring whose vertices go up and down
    let mut pts = Vec::new();
    let n = 8;
    for i in 0..n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        pts.push(Vec3::new(a.cos(), if i % 2 == 0 { 0.6 } else { -0.6 }, a.sin()));
    }
    let mut m = Mesh { normals: Some(Vec::new()), uvs: vec![Vec::new()], ..Default::default() };
    // a band of quads outside the ring so the ring is a hole border
    for (i, p) in pts.iter().enumerate() {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        m.positions.push(p.to_array());
        m.positions.push((*p + Vec3::new(a.cos(), 0.0, a.sin())).to_array());
        m.normals.as_mut().unwrap().extend([[0.0, 1.0, 0.0]; 2]);
        m.uvs[0].extend([[0.0, 0.0]; 2]);
    }
    for i in 0..n as u32 {
        let (a, b, c, d) = (2 * i, 2 * i + 1, 2 * ((i + 1) % n as u32) + 1, 2 * ((i + 1) % n as u32));
        m.indices.extend([a, d, c, a, c, b]);
    }
    m.submeshes = vec![upfit_scene::SubMesh { material: 0, start: 0, count: m.indices.len() as u32 }];
    let s2 = upfit_mesh::fixtures::scene_with(vec![m]);
    let t = Topology::for_node(&s2, 1, &s2.meshes[0]);
    let open = find::open_edges(&t);
    assert!(fill_hole(&s2, 1, &open, &FillOptions::default()).is_err(), "saddle refused");
    let forced = fill_hole(&s2, 1, &open, &FillOptions { max_non_planarity: f32::INFINITY, ..Default::default() }).unwrap().unwrap();
    assert!(forced.quality.non_planarity > 0.35);
}

#[test]
fn break_and_connect() {
    // break a cube corner: 3 faces of the corner... the corner vertex has 6 face users (2 per side)
    let s = cube_scene();
    let g = node_geometry(&s, 1).unwrap();
    let corner = g.topo.vert_of[0];
    let e = break_vertices(&s, 1, &BTreeSet::from([corner])).unwrap().unwrap();
    let mut s2 = s.clone();
    apply(&mut s2, &e);
    let t2 = Topology::for_node(&s2, 1, &s2.meshes[0]);
    assert_eq!(t2.vertex_count(), g.topo.vertex_count() + g.topo.faces_of_vertex(corner).len() - 1);
    assert_eq!(s2.meshes[0].positions.len() >= s.meshes[0].positions.len(), true);
    // connect: the other diagonal of a strip quad
    let mut s = strip_scene(2);
    let g = node_geometry(&s, 1).unwrap();
    let t = &g.topo;
    let at = |x: f32, z: f32| (0..t.vertex_count() as u32).find(|&l| (t.positions[l as usize] - Vec3::new(x, 0.0, z)).length() < 1e-5).unwrap();
    // quad 0 corners (0,0) (0,1) (1,0) (1,1); its diagonal joins (0,1)-(1,0)
    let (p, q) = (at(0.0, 0.0), at(1.0, 1.0));
    assert!(t.edge_between(p, q).is_none());
    let out = connect_vertices(&s, 1, p, q).unwrap().unwrap();
    let nf = s.meshes[0].indices.len();
    apply(&mut s, &out.edit);
    assert_eq!(s.meshes[0].indices.len(), nf, "same number of triangles");
    let t2 = Topology::for_node(&s, 1, &s.meshes[0]);
    assert!(t2.edge_between(p, q).is_some(), "new edge");
    assert!(t2.edge_between(at(0.0, 1.0), at(1.0, 0.0)).is_none(), "old diagonal gone");
    for f in 0..t2.face_count() as u32 {
        assert!(t2.face_normal(f).y > 0.99, "winding kept");
    }
    // refusals: already joined, far apart (no shared polygon on a cube's different sides)
    assert!(connect_vertices(&s, 1, p, q).is_err());
    let c = cube_scene();
    let gc = node_geometry(&c, 1).unwrap();
    let a = gc.topo.vert_of[0];
    let far = (0..gc.topo.vertex_count() as u32).max_by(|&x, &y| (gc.topo.positions[x as usize] - gc.topo.positions[a as usize]).length().total_cmp(&(gc.topo.positions[y as usize] - gc.topo.positions[a as usize]).length())).unwrap();
    assert!(connect_vertices(&c, 1, a, far).is_err());
}

#[test]
fn bridge_two_rims() {
    // two coaxial open tubes with a gap: bridging the facing rims makes one tube
    let tube = |y0: f32| {
        let mut m = primitive_mesh(&PrimitiveShape::Cylinder { radius: 0.5, height: 1.0, sides: 8, height_segments: 1, caps: false, centered: false }, 1, false, 0).unwrap();
        for p in m.positions.iter_mut() {
            p[1] += y0;
        }
        m
    };
    let (mut m, b) = (tube(0.0), tube(1.5));
    let off = m.positions.len() as u32;
    m.positions.extend(b.positions);
    m.normals.as_mut().unwrap().extend(b.normals.unwrap());
    m.uvs[0].extend(b.uvs[0].iter().copied());
    m.indices.extend(b.indices.iter().map(|i| i + off));
    m.submeshes[0].count = m.indices.len() as u32;
    let mut s = upfit_mesh::fixtures::scene_with(vec![m]);
    let t = Topology::for_node(&s, 1, &s.meshes[0]);
    assert_eq!(boundary_loops(&s, 1).unwrap().len(), 4);
    let open = find::open_edges(&t);
    let rim = |y: f32| -> BTreeSet<u32> { open.iter().copied().filter(|&e| t.edges[e as usize].iter().all(|&v| (t.positions[v as usize].y - y).abs() < 1e-4)).take(1).collect() };
    assert!(bridge_loops(&s, 1, &rim(1.0), &rim(1.0), &BridgeOptions::default()).is_err(), "same loop refused");
    let out = bridge_loops(&s, 1, &rim(1.0), &rim(1.5), &BridgeOptions::default()).unwrap().unwrap();
    assert_eq!(out.faces_after.len(), 16);
    apply(&mut s, &out.edit);
    let info = find::select_info(&s, 1).unwrap();
    assert_eq!((info.open_edges, info.boundary_loops, info.non_manifold_edges), (16, 2, 0));
    // the bridge faces look outwards like the tubes
    let t = Topology::for_node(&s, 1, &s.meshes[0]);
    for &f in &out.faces_after {
        let c = t.face_center(f);
        assert!(t.face_normal(f).dot(Vec3::new(c.x, 0.0, c.z)) > 0.0);
    }
}

#[test]
fn align_vertices_to_targets() {
    let mut s = strip_scene(3);
    // node 1 sits under the root (identity): local == world
    let g = node_geometry(&s, 1).unwrap();
    let all: BTreeSet<u32> = (0..g.topo.vertex_count() as u32).collect();
    let out = align_vertices(&s, 1, &all, &AlignTarget::AxisValue { axis: Axis3::Y, value: 0.25, space: AlignSpace::World }, AlignProjection::Nearest).unwrap();
    assert_eq!(out.moved, all.len());
    apply(&mut s, out.edit.as_ref().unwrap());
    assert!(s.meshes[0].positions.iter().all(|p| (p[1] - 0.25).abs() < 1e-6));
    // to a tilted plane along -Y: x stays, z stays, y = x
    let out = align_vertices(&s, 1, &all, &AlignTarget::Plane3 { a: Vec3::ZERO, b: Vec3::new(1.0, 1.0, 0.0), c: Vec3::new(0.0, 0.0, 1.0), space: AlignSpace::Local }, AlignProjection::Along(Vec3::NEG_Y)).unwrap();
    apply(&mut s, out.edit.as_ref().unwrap());
    for p in &s.meshes[0].positions {
        assert!((p[1] - p[0]).abs() < 1e-5, "{p:?}");
    }
    // onto a line (the X axis): nearest point = (x, 0, 0)
    let out = align_vertices(&s, 1, &all, &AlignTarget::Line { a: Vec3::ZERO, b: Vec3::X, space: AlignSpace::World }, AlignProjection::Nearest).unwrap();
    apply(&mut s, out.edit.as_ref().unwrap());
    for p in &s.meshes[0].positions {
        assert!(p[1].abs() < 1e-5 && p[2].abs() < 1e-5);
    }
    // a direction parallel to the plane is skipped
    let s = strip_scene(1);
    let out = align_vertices(&s, 1, &BTreeSet::from([0]), &AlignTarget::AxisValue { axis: Axis3::Y, value: 1.0, space: AlignSpace::World }, AlignProjection::Along(Vec3::X)).unwrap();
    assert_eq!((out.moved, out.skipped), (0, 1));
    assert!(align_vertices(&s, 1, &BTreeSet::from([0]), &AlignTarget::Plane3 { a: Vec3::ZERO, b: Vec3::X, c: Vec3::X * 2.0, space: AlignSpace::World }, AlignProjection::Nearest).is_err());
}

#[test]
fn align_vertices_world_space_on_a_rotated_node() {
    let s = vehicle_scene();
    let door = s.nodes.iter().position(|n| n.name == "door_dside_f").unwrap();
    let g = node_geometry(&s, door).unwrap();
    let all: BTreeSet<u32> = (0..g.topo.vertex_count() as u32).collect();
    let out = align_vertices(&s, door, &all, &AlignTarget::AxisValue { axis: Axis3::Y, value: 1.0, space: AlignSpace::World }, AlignProjection::Nearest).unwrap();
    let mut s2 = s.clone();
    apply(&mut s2, out.edit.as_ref().unwrap());
    let g2 = node_geometry(&s2, door).unwrap();
    assert!(g2.world_positions.iter().all(|p| (p.y - 1.0).abs() < 1e-4), "world Y = 1 although the chassis is rotated");
}

#[test]
fn align_objects() {
    let mut s = vehicle_scene();
    let siren = s.nodes.iter().position(|n| n.name == "siren1").unwrap();
    let wheel = s.nodes.iter().position(|n| n.name == "wheel_lf").unwrap();
    let e = align_object_to_node(&s, siren, wheel, ObjectAlign::BOTH).unwrap().unwrap();
    let before = s.clone();
    apply(&mut s, &e);
    let (_, r1, t1) = s.world_transform(siren).to_scale_rotation_translation();
    let (_, r2, t2) = s.world_transform(wheel).to_scale_rotation_translation();
    assert!((t1 - t2).length() < 1e-5 && r1.dot(r2).abs() > 0.99999);
    e.invert().apply(&mut s).unwrap();
    assert_eq!(dbg_scene(&s), dbg_scene(&before));
    // to a face of the door: siren's Y axis along the face normal, sitting 1 cm off the face
    let door = s.nodes.iter().position(|n| n.name == "door_dside_f").unwrap();
    let g = node_geometry(&s, door).unwrap();
    let e = align_object_to_face(&s, siren, door, 0, Axis3::Y, 0.01, ObjectAlign::BOTH).unwrap().unwrap();
    apply(&mut s, &e);
    let [a, b, c] = g.face_world(0);
    let n = (b - a).cross(c - a).normalize();
    let w = s.world_transform(siren);
    assert!((w.transform_vector3(Vec3::Y).normalize() - n).length() < 1e-4);
    assert!((w.transform_point3(Vec3::ZERO) - ((a + b + c) / 3.0 + n * 0.01)).length() < 1e-4);
    // a LOD slot moves its compound part; a part cannot align to itself
    let bl0 = s.nodes.iter().position(|n| n.name == "bonnet_L0").unwrap();
    assert!(align_object_to_node(&s, bl0, 1, ObjectAlign::BOTH).is_err());
    let e = align_object_to_node(&s, bl0, wheel, ObjectAlign::POSITION).unwrap().unwrap();
    let mut s3 = s.clone();
    apply(&mut s3, &e);
    assert_ne!(s3.nodes[1].local, s.nodes[1].local, "the bonnet compound moved");
    assert_eq!(s3.nodes[bl0].local, s.nodes[bl0].local);
    let _ = Quat::IDENTITY;
}

#[test]
fn select_helpers_known_answers() {
    let s = cube_scene();
    let i = find::select_info(&s, 1).unwrap();
    assert_eq!((i.open_edges, i.non_manifold_edges, i.non_manifold_vertices, i.degenerate_faces, i.isolated_vertices, i.hard_edges, i.smoothing_regions), (0, 0, 0, 0, 0, 12, 6));
    let s = strip_scene(4);
    let i = find::select_info(&s, 1).unwrap();
    assert_eq!(i.open_edges, 2 * 4 + 2);
    assert_eq!(i.boundary_loops, 1);
    assert_eq!(i.smoothing_regions, 1);
    // a degenerate face, an isolated vertex, a fin (non-manifold edge) and a bow-tie
    let mut m = upfit_mesh::fixtures::strip(1);
    let nv = m.positions.len() as u32;
    m.positions.push([5.0, 5.0, 5.0]); // isolated
    m.normals.as_mut().unwrap().push([0.0, 1.0, 0.0]);
    m.uvs[0].push([0.0, 0.0]);
    m.colors[0].push([0; 4]);
    m.positions.push([0.5, 1.0, 0.5]); // fin apex over the diagonal
    m.normals.as_mut().unwrap().push([1.0, 0.0, 0.0]);
    m.uvs[0].push([0.0, 0.0]);
    m.colors[0].push([0; 4]);
    let (a, b) = (m.indices[1], m.indices[2]);
    m.indices.extend([a, b, nv + 1]); // third face on the diagonal edge
    m.indices.extend([a, a, b]); // degenerate
    m.submeshes[0].count = m.indices.len() as u32;
    let s = upfit_mesh::fixtures::scene_with(vec![m]);
    let i = find::select_info(&s, 1).unwrap();
    assert_eq!(i.isolated_vertices, 1);
    assert_eq!(i.degenerate_faces, 1);
    assert_eq!(i.non_manifold_edges, 1);
    assert!(i.non_manifold_vertices >= 2);
    // bow-tie: two triangles touching at one corner
    let mut m = Mesh { positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], [0.0, 0.0, -1.0]], indices: vec![0, 2, 1, 0, 4, 3], ..Default::default() };
    m.submeshes = vec![upfit_scene::SubMesh { material: 0, start: 0, count: 6 }];
    let t = Topology::new(&m);
    assert_eq!(find::non_manifold_vertices(&t), BTreeSet::from([t.vert_of[0]]));
}

#[test]
fn disabled_flag_is_an_undoable_prop() {
    use upfit_scene::disabled::*;
    let mut s = vehicle_scene();
    let before = dbg_scene(&s);
    let e = set_disabled(&s, 0, true, true).unwrap();
    apply(&mut s, &e);
    assert_eq!(disabled_nodes(&s).len(), s.nodes.len());
    let e2 = set_disabled(&s, 1, false, false).unwrap();
    apply(&mut s, &e2);
    assert!(!is_disabled(&s.nodes[1]) && !is_disabled_effective(&s, 1) || is_disabled_effective(&s, 1), "parent still disabled");
    assert!(is_disabled_effective(&s, 1), "chassis is disabled, so the bonnet stays unpickable");
    e2.invert().apply(&mut s).unwrap();
    e.invert().apply(&mut s).unwrap();
    assert_eq!(dbg_scene(&s), before);
}

fn tmp(name: &str) -> TmpDir {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-mesh").join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.parent().unwrap()).unwrap();
    TmpDir(d)
}
/// Scratch folder deleted when the test ends (test helpers no longer leak folders
/// under the target's tmp dir).
struct TmpDir(PathBuf);
impl std::ops::Deref for TmpDir {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}
impl AsRef<std::path::Path> for TmpDir {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}


fn doc(p: &Project) -> String {
    let s = p.scene();
    let ids = p.node_ids();
    let mut out = format!("roots {:?}\n", s.roots.iter().map(|&r| ids[r]).collect::<Vec<_>>());
    for (i, n) in s.nodes.iter().enumerate() {
        out += &serde_json::to_string(&NodeDoc::from_node(n, ids[i], ids)).unwrap();
        out.push('\n');
    }
    for m in &s.meshes {
        out += &format!("mesh {} {} {:?}\n", m.name, upfit_project::BlobHash::of(&upfit_project::blob::encode_payload(m)), m.submeshes);
    }
    for m in &s.materials {
        out += &serde_json::to_string(&MaterialDoc::from_material(m)).unwrap();
        out.push('\n');
    }
    out += &format!("props {:?}\n", s.props);
    out
}

#[test]
fn create_and_patch_journal_replay_save_reopen_undo() {
    let dir = tmp("create58.upfit");
    let mut p = Project::create(&dir, vehicle_scene()).unwrap();
    let mut docs = vec![doc(&p)];
    let step = |p: &mut Project, e: &upfit_scene::edit::SceneEdit, docs: &mut Vec<String>| {
        let d = p.undo_depth();
        p.execute_scene_edit(e).unwrap();
        assert_eq!(p.undo_depth(), d + 1, "one undo step");
        docs.push(doc(p));
    };
    // 1 box under the chassis, 2 cylinder, 3 collision capsule on the bonnet
    let mut o = PrimitiveOptions::new(PrimitiveShape::Box { size: Vec3::new(0.2, 0.1, 0.3), segments: [1; 3] }, Some(0));
    o.transform = Mat4::from_translation(Vec3::new(0.0, 1.6, 0.0));
    let bx = add_primitive(p.scene(), &o).unwrap();
    step(&mut p, &bx.edit, &mut docs);
    o.shape = PrimitiveShape::Cylinder { radius: 0.03, height: 0.2, sides: 12, height_segments: 1, caps: true, centered: false };
    let cy = add_primitive(p.scene(), &o).unwrap();
    step(&mut p, &cy.edit, &mut docs);
    let mut oc = PrimitiveOptions::new(PrimitiveShape::Capsule { radius: 0.1, height: 0.5, sides: 8, rings: 2, height_segments: 1 }, Some(1));
    oc.target = PrimitiveTarget::Collision { surface: None };
    let col = add_primitive(p.scene(), &oc).unwrap();
    step(&mut p, &col.edit, &mut docs);
    // 4 delete two box faces, 5 fill the hole
    let e = delete(p.scene(), bx.node, &SubSelection::faces([0, 1]), DeleteOptions::default()).unwrap().unwrap();
    step(&mut p, &e, &mut docs);
    let t = Topology::for_node(p.scene(), bx.node, &p.scene().meshes[bx.mesh]);
    let fill = fill_hole(p.scene(), bx.node, &find::open_edges(&t), &FillOptions::default()).unwrap().unwrap();
    step(&mut p, &fill.outcome.edit, &mut docs);
    // 6 polygon on the cylinder, 7 break a vertex, 8 align vertices, 9 align object, 10 disable
    let t = Topology::for_node(p.scene(), cy.node, &p.scene().meshes[cy.mesh]);
    let rim: Vec<u32> = (0..t.vertex_count() as u32).filter(|&l| t.positions[l as usize].y > 0.19 && t.positions[l as usize].length() > 0.01).take(2).collect();
    let poly = add_polygons(p.scene(), cy.node, &[PolyPoint::Vertex(rim[0]), PolyPoint::Vertex(rim[1]), PolyPoint::Point(Vec3::new(0.0, 0.3, 0.0))], &PolygonOptions::default()).unwrap().unwrap();
    step(&mut p, &poly.edit, &mut docs);
    let br = break_vertices(p.scene(), cy.node, &BTreeSet::from([rim[0]])).unwrap().unwrap();
    step(&mut p, &br, &mut docs);
    let al = align_vertices(p.scene(), bx.node, &BTreeSet::from([0, 1, 2]), &AlignTarget::AxisValue { axis: Axis3::Y, value: 1.7, space: AlignSpace::World }, AlignProjection::Nearest).unwrap();
    step(&mut p, al.edit.as_ref().unwrap(), &mut docs);
    let ao = align_object_to_node(p.scene(), cy.node, 1, ObjectAlign::POSITION).unwrap().unwrap();
    step(&mut p, &ao, &mut docs);
    let dis = upfit_scene::disabled::set_disabled(p.scene(), bx.node, true, true).unwrap();
    step(&mut p, &dis, &mut docs);
    let n = docs.len() - 1;
    // undo / redo walk
    for k in (0..n).rev() {
        p.undo().unwrap();
        assert_eq!(doc(&p), docs[k], "undo to step {k}");
    }
    for k in 1..=n {
        p.redo().unwrap();
        assert_eq!(doc(&p), docs[k], "redo to step {k}");
    }
    // crash replay (no save) and save / reopen
    std::mem::forget(p); // a crash: no save, no clean shutdown
    let p = Project::open(&dir).unwrap();
    assert_eq!(doc(&p), docs[n], "crash replay");
    let mut p = p;
    p.save().unwrap();
    drop(p);
    let mut p = Project::open(&dir).unwrap();
    assert_eq!(doc(&p), docs[n], "save / reopen");
    for k in (0..n).rev() {
        p.undo().unwrap();
        assert_eq!(doc(&p), docs[k], "undo after reopen to step {k}");
    }
}

/// The user's ZModeler cars run their faces clockwise (normals against the right-hand rule):
/// new geometry follows the scene's measured convention.
#[test]
fn mirrored_winding_convention_is_followed() {
    let mut s = cube_scene();
    for t in s.meshes[0].indices.chunks_exact_mut(3) {
        t.swap(1, 2);
    }
    assert_eq!(winding_sign(&s, Some(1)), -1.0);
    assert_eq!(winding_sign(&s, None), -1.0);
    // a primitive in a clockwise scene is clockwise too, normals still outward
    let out = add_primitive(&s, &PrimitiveOptions::new(PrimitiveShape::Sphere { radius: 0.5, segments: 8, rings: 4 }, Some(0))).unwrap();
    let mut s2 = s.clone();
    apply(&mut s2, &out.edit);
    assert_eq!(winding_sign(&s2, Some(out.node)), -1.0);
    assert!(volume(&s2.meshes[out.mesh]) < 0.0, "clockwise = negative right-hand volume");
    // fill a hole of the clockwise cube: the patch shades outward (+Z) and matches the border
    let e = delete(&s, 1, &SubSelection::faces([8, 9]), DeleteOptions::default()).unwrap().unwrap();
    apply(&mut s, &e);
    let t = Topology::for_node(&s, 1, &s.meshes[0]);
    let fill = fill_hole(&s, 1, &find::open_edges(&t), &FillOptions::default()).unwrap().unwrap();
    assert_eq!(fill.quality.against_surface, 0);
    apply(&mut s, &fill.outcome.edit);
    assert_eq!(winding_sign(&s, Some(1)), -1.0);
    let m = &s.meshes[0];
    for &f in &fill.outcome.faces_after {
        let n = m.normals.as_ref().unwrap()[m.indices[f as usize * 3] as usize];
        assert!(n[2] > 0.99, "{n:?}");
    }
    // a free polygon: points counter-clockwise seen from +Y shade toward +Y
    let pts: Vec<PolyPoint> = [Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 2.0, 1.0), Vec3::new(1.0, 2.0, 1.0)].iter().map(|&p| PolyPoint::Point(p)).collect();
    let pv = polygon_preview(&s, 1, &pts, &PolygonOptions::default()).unwrap();
    assert!(pv.normal.y > 0.99, "{:?}", pv.normal);
    let s3 = strip_scene(1);
    let pv = polygon_preview(&s3, 1, &pts, &PolygonOptions::default()).unwrap();
    assert!(pv.normal.y > 0.99, "same meaning in a counter-clockwise mesh: {:?}", pv.normal);
}
