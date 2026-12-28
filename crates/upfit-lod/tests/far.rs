//! The far levels on small made-up shapes with known answers (no sample cars needed).
use std::sync::atomic::AtomicBool;
use upfit_lod::far::*;
use upfit_lod::metrics::{border_edges, degenerate_triangles, unused_vertices};
use upfit_scene::glam::{Mat4, Vec3};
use upfit_scene::{Mesh, SubMesh};

/// A sheet of `n` x `n` squares from `o` along `u` and `v`; its front faces `u` x `v`.
fn sheet(o: Vec3, u: Vec3, v: Vec3, n: usize, mat: usize, uv0: [f32; 2]) -> Mesh {
    let mut m = Mesh { name: "s".into(), positions: vec![], normals: Some(vec![]), tangents: None, uvs: vec![vec![]], colors: vec![vec![]], indices: vec![], submeshes: vec![], source_id: None };
    for j in 0..=n {
        for i in 0..=n {
            let (a, b) = (i as f32 / n as f32, j as f32 / n as f32);
            m.positions.push((o + u * a + v * b).to_array());
            m.normals.as_mut().unwrap().push(u.cross(v).normalize().to_array());
            m.uvs[0].push([uv0[0] + a * 0.4, uv0[1] + b * 0.4]);
            m.colors[0].push([200, 80, 0, 255]);
        }
    }
    let w = n as u32 + 1;
    for j in 0..n as u32 {
        for i in 0..n as u32 {
            let a = j * w + i;
            m.indices.extend([a, a + 1, a + w + 1, a, a + w + 1, a + w]);
        }
    }
    m.submeshes = vec![SubMesh { material: mat, start: 0, count: m.indices.len() as u32 }];
    m
}

fn part(mesh: Mesh) -> FarPart {
    FarPart { mesh, ids: None, world: Mat4::IDENTITY, detachable: false, opens: false, lamp: false, weight: 1.0, stays: None }
}

const L: Vec3 = Vec3::new(4.0, 1.4, 1.8);

/// The six sides of a closed car-sized box, each its own part, kept `gap` apart at every edge.
fn body(n: usize, gap: f32) -> Vec<FarPart> {
    let (x, y, z) = (Vec3::X * (L.x - 2.0 * gap), Vec3::Y * (L.y - 2.0 * gap), Vec3::Z * (L.z - 2.0 * gap));
    let g = Vec3::splat(gap);
    let side = |o: Vec3, flat: Vec3, u: Vec3, v: Vec3| part(sheet(o + g - g * flat, u, v, n, 0, [0.0, 0.0]));
    vec![
        side(Vec3::ZERO, Vec3::Z, y, x),
        side(Vec3::Z * L.z, Vec3::Z, x, y),
        side(Vec3::ZERO, Vec3::X, z, y),
        side(Vec3::X * L.x, Vec3::X, y, z),
        side(Vec3::ZERO, Vec3::Y, x, z),
        side(Vec3::Y * L.y, Vec3::Y, z, x),
    ]
}

fn params(target: usize) -> FarParams {
    FarParams { target, pixel: 0.064, weld: 0.002, stitch: 0.012, max_error: 0.12, hide: true, clear: false, families: vec![Family::Paint, Family::Emissive, Family::Other, Family::Glass], core: None }
}

fn world(p: &FarPart, m: &Mesh) -> Vec<[Vec3; 3]> {
    let turned = p.world.determinant() < 0.0;
    m.indices.chunks_exact(3).map(|t| if turned { [t[0], t[2], t[1]] } else { [t[0], t[1], t[2]] }.map(|v| p.world.transform_point3(Vec3::from(m.positions[v as usize])))).collect()
}

fn total(o: &FarOut) -> usize {
    o.parts.iter().map(|p| p.mesh.triangle_count()).sum()
}

fn all(parts: &[FarPart], o: &FarOut) -> Vec<[Vec3; 3]> {
    parts.iter().zip(&o.parts).flat_map(|(p, o)| world(p, &o.mesh)).collect()
}

/// Every open edge of a part must have its twin in a neighbour: put together, nothing is open.
fn open_edges(tris: &[[Vec3; 3]]) -> usize {
    let round = |p: Vec3| (p * 1e4).round().to_array();
    let positions: Vec<[f32; 3]> = tris.iter().flatten().map(|p| round(*p)).collect();
    let indices = (0..positions.len() as u32).collect();
    border_edges(&Mesh { name: String::new(), positions, normals: None, tangents: None, uvs: vec![], colors: vec![], indices, submeshes: vec![], source_id: None }).len()
}

#[test]
fn panels_with_gaps_become_one_closed_body_at_the_target() {
    let parts = body(16, 0.004);
    let before: Vec<[Vec3; 3]> = parts.iter().flat_map(|p| world(p, &p.mesh)).collect();
    assert!(open_edges(&before) > 300, "the panels do not touch at L0");
    let o = simplify_far(&parts, &params(60), None).unwrap();
    let t = total(&o);
    assert!((12..=63).contains(&t) && o.floor.is_none(), "{t} {:?}", o.floor);
    let after = all(&parts, &o);
    assert_eq!(open_edges(&after), 0, "a seam is open");
    assert_eq!(see_through(&before, &after, 0.02), 0.0);
    for p in &o.parts {
        assert!(p.mesh.triangle_count() >= 1 && p.error < 0.02, "{}", p.error);
        assert_eq!((degenerate_triangles(&p.mesh), unused_vertices(&p.mesh)), (0, 0));
        for n in p.mesh.normals.as_ref().unwrap() {
            assert!((Vec3::from(*n).length() - 1.0).abs() < 1e-3);
        }
    }
}

#[test]
fn the_hole_count_sees_a_missing_and_a_flipped_face() {
    let parts = body(4, 0.0);
    let full: Vec<[Vec3; 3]> = parts.iter().flat_map(|p| world(p, &p.mesh)).collect();
    assert_eq!(see_through(&full, &full, 0.02), 0.0);
    // the far side shows its back, which is not drawn
    let mut gone = full.clone();
    gone.truncate(full.len() - 8);
    let mut turned = full.clone();
    turned.iter_mut().rev().take(8).for_each(|t| t.swap(1, 2));
    assert!(see_through(&full, &gone, 0.02) > 0.01 && see_through(&full, &turned, 0.02) > 0.01);
}

#[test]
fn hidden_things_go_and_extras_hide_nothing() {
    let mut parts = body(8, 0.0);
    // a seat inside; an extra plate just above the roof
    parts.push(part(sheet(Vec3::new(1.0, 0.5, 0.5), Vec3::Z * 0.6, Vec3::X * 0.6, 8, 2, [0.0; 2])));
    let mut plate = part(sheet(Vec3::new(0.5, L.y + 0.03, 0.2), Vec3::Z * 1.4, Vec3::X * 3.0, 8, 2, [0.0; 2]));
    plate.detachable = true;
    parts.push(plate);
    let o = simplify_far(&parts, &params(100), None).unwrap();
    assert!(o.parts[6].used.iter().all(|u| !u), "the seat was seen");
    assert!(o.parts[6].mesh.triangle_count() <= 4, "but a part never vanishes: {}", o.parts[6].mesh.triangle_count());
    assert!(o.parts[6].mesh.triangle_count() > 0);
    assert!(o.parts[5].used.iter().all(|u| *u), "the roof below an extra must stay: the extra can be switched off");
    assert!(o.parts[7].used.iter().all(|u| *u));
}

#[test]
fn the_lip_inside_a_panel_gap_is_hidden_but_a_wide_opening_is_not() {
    for (gap, seen) in [(0.008, false), (0.3, true)] {
        // two plates with a gap and a floor 5 cm down
        let y = Vec3::Y * 0.05;
        let mut t = world(&part(sheet(y, Vec3::Z, Vec3::X, 8, 0, [0.0; 2])), &sheet(y, Vec3::Z, Vec3::X, 8, 0, [0.0; 2]));
        let b = sheet(y + Vec3::X * (1.0 + gap), Vec3::Z, Vec3::X, 8, 0, [0.0; 2]);
        t.extend(world(&part(b.clone()), &b));
        let n = t.len();
        let f = sheet(Vec3::X + Vec3::Z * 0.2, Vec3::Z * 0.6, Vec3::X * gap, 8, 0, [0.0; 2]);
        t.extend(world(&part(f.clone()), &f));
        let v = visibility(&t, &vec![true; t.len()], 0.01, true);
        assert!(v[..n].iter().all(|s| *s == Seen::Yes));
        assert_eq!(v[n..].iter().any(|s| *s == Seen::Yes), seen, "gap {gap}");
        // without closing slits the lip shows
        assert!(visibility(&t, &vec![true; t.len()], 0.002, false)[n..].iter().any(|s| *s == Seen::Yes));
    }
}

#[test]
fn lamps_keep_their_material_and_light_ids() {
    let mut parts = body(8, 0.0);
    // two lamps in one part (light IDs 3 and 5), a few centimetres in size, on the front
    let mut m = sheet(Vec3::new(-0.004, 0.6, 0.3), Vec3::Z * 0.08, Vec3::Y * 0.05, 6, 1, [0.0; 2]);
    let b = sheet(Vec3::new(-0.004, 0.6, 1.4), Vec3::Z * 0.08, Vec3::Y * 0.05, 6, 1, [0.0; 2]);
    let n = m.positions.len() as u32;
    m.indices.extend(b.indices.iter().map(|i| i + n));
    m.positions.extend(&b.positions);
    m.normals.as_mut().unwrap().extend(b.normals.as_ref().unwrap());
    m.uvs[0].extend(&b.uvs[0]);
    m.colors[0].extend(&b.colors[0]);
    m.submeshes[0].count *= 2;
    let mut lamp = part(m);
    lamp.lamp = true;
    lamp.ids = Some((0..2 * n).map(|v| if v < n { 3 } else { 5 }).collect());
    parts.push(lamp);
    let o = simplify_far(&parts, &params(20), None).unwrap();
    let l = &o.parts[6];
    let ids = l.ids.as_ref().unwrap();
    assert_eq!(ids.len(), l.mesh.positions.len());
    assert!(l.mesh.submeshes.iter().all(|s| s.material == 1));
    for (id, z) in [(3, 0.34), (5, 1.44)] {
        assert!(ids.contains(&id), "light {id} is gone: {ids:?}");
        for (p, _) in l.mesh.positions.iter().zip(ids).filter(|x| *x.1 == id) {
            assert!((p[2] - z).abs() < 0.2, "light {id} moved to {p:?}");
        }
    }
    for t in l.mesh.indices.chunks_exact(3) {
        assert!(t.iter().all(|v| ids[*v as usize] == ids[t[0] as usize]), "a face mixes two lights");
    }
}

#[test]
fn textures_never_bleed_from_one_chart_into_another() {
    // one flat panel, two charts far apart in the texture
    let a = sheet(Vec3::ZERO, Vec3::X, Vec3::Y, 12, 0, [0.0, 0.0]);
    let b = sheet(Vec3::X, Vec3::X, Vec3::Y, 12, 0, [0.6, 0.6]);
    let mut m = a.clone();
    let n = a.positions.len() as u32;
    m.positions.extend(&b.positions);
    m.normals.as_mut().unwrap().extend(b.normals.as_ref().unwrap());
    m.uvs[0].extend(&b.uvs[0]);
    m.colors[0].extend(&b.colors[0]);
    m.indices.extend(b.indices.iter().map(|i| i + n));
    m.submeshes[0].count *= 2;
    m.tangents = Some(vec![[1.0, 0.0, 0.0, 1.0]; m.positions.len()]);
    let o = simplify_far(&[part(m)], &params(12), None).unwrap();
    let r = &o.parts[0].mesh;
    assert!(r.triangle_count() <= 14, "{}", r.triangle_count());
    assert_eq!(r.tangents.as_ref().map(Vec::len), Some(r.positions.len()));
    for t in r.indices.chunks_exact(3) {
        let u: Vec<f32> = t.iter().map(|v| r.uvs[0][*v as usize][0]).collect();
        assert!(u.iter().all(|x| *x <= 0.41) || u.iter().all(|x| *x >= 0.59), "{u:?}");
        assert!(t.iter().all(|v| r.colors[0][*v as usize] == [200, 80, 0, 255]));
    }
}

#[test]
fn a_mirrored_part_stays_right_side_out() {
    let mut parts = body(8, 0.0);
    // the same roof, stored mirrored
    let flip = Mat4::from_scale(Vec3::new(1.0, 1.0, -1.0));
    let roof = &mut parts[5];
    roof.mesh.positions.iter_mut().for_each(|p| p[2] = -p[2]);
    roof.mesh.indices.chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
    roof.world = flip;
    let before: Vec<[Vec3; 3]> = parts.iter().flat_map(|p| world(p, &p.mesh)).collect();
    let o = simplify_far(&parts, &params(40), None).unwrap();
    assert_eq!(see_through(&before, &all(&parts, &o), 0.02), 0.0);
    let r = &o.parts[5].mesh;
    assert!(r.normals.as_ref().unwrap().iter().all(|n| n[1] > 0.5), "normals of the mirrored roof");
}

#[test]
fn the_filling_stays_inside_and_leaves_an_open_box_open() {
    let mut p = params(400);
    p.core = Some((0, 2, [0.5, 0.5]));
    let closed = body(8, 0.0);
    let o = simplify_far(&closed, &p, None).unwrap();
    let dark = o.parts[0].mesh.submeshes.iter().find(|s| s.material == 2).expect("a filling");
    assert!(dark.count / 3 >= 12 && total(&o) <= 400);
    for i in &o.parts[0].mesh.indices[dark.start as usize..(dark.start + dark.count) as usize] {
        let q = Vec3::from(o.parts[0].mesh.positions[*i as usize]);
        assert!(q.cmpgt(Vec3::splat(0.02)).all() && q.cmplt(L - Vec3::splat(0.02)).all(), "{q}");
        assert_eq!(o.parts[0].mesh.uvs[0][*i as usize], [0.5, 0.5]);
    }
    // no roof, and the sides have insides: nothing may block the view into it
    let mut open = body(8, 0.0);
    open.remove(5);
    let backs: Vec<FarPart> = open.iter().map(|p| { let mut p = p.clone(); p.mesh.indices.chunks_exact_mut(3).for_each(|t| t.swap(1, 2)); p }).collect();
    open.extend(backs);
    let o = simplify_far(&open, &p, None).unwrap();
    let high = o.parts[0].mesh.submeshes.iter().filter(|s| s.material == 2).flat_map(|s| &o.parts[0].mesh.indices[s.start as usize..(s.start + s.count) as usize]).map(|i| o.parts[0].mesh.positions[*i as usize][1]).fold(0.0, f32::max);
    assert!(high < 0.2, "filled up to {high} m");
}

#[test]
fn specks_go_and_the_result_is_repeatable_and_can_be_cancelled() {
    let mut parts = body(12, 0.003);
    // forty screws on the roof in one part with the roof
    let roof = &mut parts[5].mesh;
    for k in 0..40 {
        let s = sheet(Vec3::new(0.2 + 0.09 * k as f32, L.y + 0.01, 0.5), Vec3::Z * 0.01, Vec3::X * 0.01, 1, 0, [0.0; 2]);
        let n = roof.positions.len() as u32;
        roof.positions.extend(&s.positions);
        roof.normals.as_mut().unwrap().extend(s.normals.as_ref().unwrap());
        roof.uvs[0].extend(&s.uvs[0]);
        roof.colors[0].extend(&s.colors[0]);
        roof.indices.extend(s.indices.iter().map(|i| i + n));
        roof.submeshes[0].count += s.indices.len() as u32;
    }
    let a = simplify_far(&parts, &params(40), None).unwrap();
    assert!(total(&a) <= 43, "{}", total(&a));
    let b = simplify_far(&parts, &params(40), None).unwrap();
    assert_eq!(format!("{:?}", a.parts), format!("{:?}", b.parts));
    assert!(simplify_far(&body(40, 0.003), &params(40), Some(&AtomicBool::new(true))).is_none());
}

/// L2: a finished window in the roof comes back as it went in, and the roof still meets its edge.
#[test]
fn finished_faces_are_untouched_and_the_rest_fits_them() {
    let mut parts = body(20, 0.0);
    // the middle of the roof is glass: the L0 has it in 8 x 8 squares, finished it is 4 x 4
    let roof = parts.remove(5).mesh;
    let hole = |p: &[f32; 3]| p[0] > 1.0 && p[0] < 3.0 && p[2] > 0.5 && p[2] < 1.3;
    let mut frame = roof.clone();
    frame.indices = roof.indices.chunks_exact(3).filter(|t| !hole(&[0, 1, 2].map(|k| t.iter().map(|v| roof.positions[*v as usize][k]).sum::<f32>() / 3.0))).flatten().copied().collect();
    let n = frame.indices.len() as u32;
    frame.submeshes[0].count = n;
    let xs: Vec<f32> = frame.indices.iter().map(|v| roof.positions[*v as usize]).filter(|p| p[2] > 0.6 && p[2] < 1.2).map(|p| p[0]).collect();
    let zs: Vec<f32> = frame.indices.iter().map(|v| roof.positions[*v as usize]).filter(|p| p[0] > 1.2 && p[0] < 2.8).map(|p| p[2]).collect();
    let edge = |v: &[f32], mid: f32| (v.iter().copied().filter(|x| *x < mid).fold(0.0, f32::max), v.iter().copied().filter(|x| *x > mid).fold(9.0, f32::min));
    let ((x0, x1), (z0, z1)) = (edge(&xs, 2.0), edge(&zs, 0.9));
    let pane = |n: usize| sheet(Vec3::new(x0, L.y, z0), Vec3::Z * (z1 - z0), Vec3::X * (x1 - x0), n, 3, [0.0; 2]);
    let rough = pane(8);
    let base = frame.positions.len() as u32;
    frame.positions.extend(&rough.positions);
    frame.normals.as_mut().unwrap().extend(rough.normals.as_ref().unwrap());
    frame.uvs[0].extend(&rough.uvs[0]);
    frame.colors[0].extend(&rough.colors[0]);
    frame.indices.extend(rough.indices.iter().map(|i| i + base));
    frame.submeshes.push(SubMesh { material: 3, start: n, count: rough.indices.len() as u32 });
    let mut top = part(frame);
    let glass = pane(4);
    top.stays = Some((glass.clone(), None));
    parts.push(top);
    let mut before: Vec<[Vec3; 3]> = parts[..5].iter().flat_map(|p| world(p, &p.mesh)).collect();
    before.extend(world(&parts[5], &parts[5].mesh));
    let p = FarParams { clear: true, pixel: 0.027, weld: 0.0008, stitch: 0.005, max_error: 0.04, ..params(200) };
    let o = simplify_far(&parts, &p, None).unwrap();
    let pane = &o.parts[5].mesh;
    let g = pane.submeshes.iter().find(|s| s.material == 3).expect("the window");
    let corner = |m: &Mesh, v: u32| (m.positions[v as usize], m.uvs[0][v as usize], m.normals.as_ref().unwrap()[v as usize], m.colors[0][v as usize]);
    let now: Vec<_> = pane.indices[g.start as usize..(g.start + g.count) as usize].iter().map(|v| corner(pane, *v)).collect();
    assert_eq!(now, glass.indices.iter().map(|v| corner(&glass, *v)).collect::<Vec<_>>(), "the window changed");
    // it does not count: the rest alone meets the target
    let rest = total(&o) - 32;
    assert!((100..=206).contains(&rest), "{rest}");
    assert_eq!(see_through(&before, &all(&parts, &o), 0.02), 0.0);
}

/// L2 is close enough to look into the car: a seat behind a window and the sill behind a door stay,
/// a box nobody can see goes.
#[test]
fn what_shows_through_windows_and_open_doors_stays_when_asked() {
    let mut parts = body(8, 0.0);
    parts[5].mesh.submeshes[0].material = 3; // a glass roof
    parts[1].opens = true; // the side at z = L.z is a door
    let seat = part(sheet(Vec3::new(1.0, 0.5, 0.5), Vec3::Z * 0.6, Vec3::X * 0.6, 8, 2, [0.0; 2]));
    let sill = part(sheet(Vec3::new(0.5, 0.2, L.z - 0.05), Vec3::X * 3.0, Vec3::Y * 0.6, 8, 2, [0.0; 2]));
    // between the floor and a second one
    let lost = part(sheet(Vec3::new(1.0, 0.03, 0.5), Vec3::Z * 0.6, Vec3::X * 0.6, 8, 2, [0.0; 2]));
    let floor = part(sheet(Vec3::Y * 0.1, Vec3::Z * L.z, Vec3::X * L.x, 8, 0, [0.0; 2]));
    parts.extend([seat, sill, lost, floor]);
    for clear in [true, false] {
        let o = simplify_far(&parts, &FarParams { clear, ..params(600) }, None).unwrap();
        let seen = [6, 7, 8].map(|k| o.parts[k].used.iter().filter(|u| **u).count());
        assert_eq!(seen, if clear { [128, 128, 0] } else { [0; 3] }, "clear {clear}");
    }
}
