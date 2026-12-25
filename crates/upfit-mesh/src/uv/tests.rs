use std::collections::BTreeSet;

use super::*;
use crate::fixtures::{cube_split, scene_with, strip, uv_cylinder, uv_grid};
use crate::select::{ElementKind, SubSelection};
use upfit_scene::{Mesh, Scene};

/// Bitwise fingerprint of a mesh (all streams + indices + sub-meshes).
fn fp(m: &Mesh) -> String {
    let mut s = String::new();
    let b3 = |v: &[[f32; 3]]| v.iter().flatten().map(|x| format!("{:08x}", x.to_bits())).collect::<String>();
    s += &b3(&m.positions);
    s += "|";
    s += &m.normals.as_deref().map(b3).unwrap_or_default();
    s += "|";
    for t in m.tangents.iter().flatten() {
        s += &t.iter().map(|x| format!("{:08x}", x.to_bits())).collect::<String>();
    }
    for u in &m.uvs {
        s += "|U";
        s += &u.iter().flatten().map(|x| format!("{:08x}", x.to_bits())).collect::<String>();
    }
    for c in &m.colors {
        s += "|C";
        s += &format!("{c:?}");
    }
    s += &format!("|{:?}|{:?}", m.indices, m.submeshes);
    s
}

fn doc(s: &Scene) -> String {
    format!("{}\n{:?}", s.meshes.iter().map(fp).collect::<Vec<_>>().join("\n"), s.nodes.iter().map(|n| n.props.clone()).collect::<Vec<_>>())
}

/// Apply `e`, check that its inverse restores the scene bit-for-bit and that a JSON round trip of
/// the edit applies identically. Returns the edited scene.
fn apply(s: &Scene, e: &UvEdit) -> Scene {
    let edit = e.edit.clone().expect("edit");
    let mut a = s.clone();
    edit.apply(&mut a).unwrap();
    let mut b = a.clone();
    edit.invert().apply(&mut b).unwrap();
    assert_eq!(doc(&b), doc(s), "undo is exact");
    a
}

/// Streams other than UV channel `ch` (positions, normals, colours, other channels) and props
/// other than pins / seams, per LOGICAL corner: the mesh may be re-split, so compare per face
/// corner values.
fn corner_attrs(m: &Mesh, skip_uv: Option<usize>, skip_tangents: bool) -> Vec<String> {
    m.indices
        .iter()
        .map(|&r| {
            let r = r as usize;
            let mut s = format!("{:?}{:?}", m.positions[r].map(f32::to_bits), m.normals.as_ref().map(|n| n[r].map(f32::to_bits)));
            if !skip_tangents {
                s += &format!("{:?}", m.tangents.as_ref().map(|t| t[r].map(f32::to_bits)));
            }
            for (k, u) in m.uvs.iter().enumerate() {
                if Some(k) != skip_uv {
                    s += &format!("{:?}", u[r].map(f32::to_bits));
                }
            }
            for c in &m.colors {
                s += &format!("{:?}", c[r]);
            }
            s
        })
        .collect()
}

fn grid_scene() -> Scene {
    scene_with(vec![uv_grid(8, 2.0, 0.5, 0.3)])
}

#[test]
fn cube_topology_islands_seams_loops() {
    // side squares moved apart (the raw fixture stacks all six on 0..1: corners shared by two
    // sides then coincide in UV and count as one UV vertex, Blender's "shared location")
    let mut m = cube_split();
    for (v, uv) in m.uvs[0].iter_mut().enumerate() {
        uv[0] += (v / 4) as f32 * 2.0;
    }
    let s = scene_with(vec![m]);
    let t = UvTopology::build(&s, 1, 0).unwrap();
    assert_eq!(t.face_count(), 12);
    assert_eq!(t.vertex_count(), 24);
    assert_eq!(t.island_count(), 6);
    assert_eq!(t.seam_edges().len(), 12, "every box edge is a UV split");
    for i in 0..6 {
        let loops = t.boundary_loops(i);
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].len(), 4);
    }
    assert!(overlaps(&t).is_empty());
    // the raw fixture: all six squares sit on 0..1 and overlap
    let raw = scene_with(vec![cube_split()]);
    let tr = UvTopology::build(&raw, 1, 0).unwrap();
    assert!(tr.vertex_count() < 24);
    assert!(!overlaps(&tr).is_empty());
    let st = island_stats(&t, 0, Some([256, 256])).unwrap();
    assert!((st.area_uv - 1.0).abs() < 1e-6 && (st.area_3d - 4.0).abs() < 1e-5);
    assert!((st.texel_density.unwrap() - 128.0).abs() < 1e-3);
}

#[test]
fn strip_seam_and_selection_sync() {
    let s = scene_with(vec![strip(4)]);
    let t = UvTopology::build(&s, 1, 0).unwrap();
    assert_eq!(t.island_count(), 2);
    assert_eq!(t.seam_edges().len(), 1);
    // logical vertex on the seam has 2 UV vertices
    let seam_l = t.topo.edges[*t.seam_edges().iter().next().unwrap() as usize][0];
    let u = uv_from_3d(&t, &SubSelection::vertices([seam_l]));
    assert_eq!(u.items.len(), 2);
    let back = uv_to_3d(&t, &u, ElementKind::Vertex);
    assert_eq!(back.items, BTreeSet::from([seam_l]));
    let f = uv_to_3d(&t, &UvSelection::islands([0]), ElementKind::Face);
    assert_eq!(f.items.len(), 4);
    // edge sync
    let e = uv_from_3d(&t, &SubSelection::edges(t.seam_edges()));
    assert_eq!(e.items.len(), 2, "two UV edges on the seam");
}

#[test]
fn transform_keeps_everything_else_and_undoes() {
    let s = grid_scene();
    let t = UvTopology::build(&s, 1, 1).unwrap();
    let before = corner_attrs(&s.meshes[0], Some(1), false);
    let e = transform(&s, 1, 1, &UvSelection::all(&t), &UvTransform { motion: UvMotion::Translate([0.5, -0.25]), pivot: UvPivot::SelectionCenter }).unwrap();
    let a = apply(&s, &e);
    assert_eq!(corner_attrs(&a.meshes[0], Some(1), false), before, "only channel 1 changed");
    assert_eq!(a.meshes[0].uvs[1][0], [0.75, 0.5]);
    assert_eq!(e.split_vertices, 0);
    assert_eq!(e.tangents_recomputed, 0, "channel 1 never touches tangents");
    // preview == result
    let p = preview_transform(&t, &UvSelection::all(&t), &UvTransform { motion: UvMotion::Rotate(0.3), pivot: UvPivot::Point([0.0, 0.0]) });
    assert_eq!(p.len(), t.vertex_count());
}

#[test]
fn rotate_uv0_recomputes_tangents_only_where_changed() {
    let mut m = cube_split();
    for (v, uv) in m.uvs[0].iter_mut().enumerate() {
        uv[0] += (v / 4) as f32 * 2.0;
    }
    let s = scene_with(vec![m]);
    let t = UvTopology::build(&s, 1, 0).unwrap();
    // rotate the +X side (island of face 0) by 90 degrees
    let isl = t.island_of_face[0];
    let e = rotate90(&s, 1, 0, &UvSelection::islands([isl]), false, UvPivot::BoundsCenter).unwrap();
    assert_eq!(e.tangents_recomputed, 4);
    let a = apply(&s, &e);
    let (m0, m1) = (&s.meshes[0], &a.meshes[0]);
    let moved: BTreeSet<u32> = t.islands[isl as usize].verts.iter().flat_map(|&u| t.members(u).iter().copied()).collect();
    for v in 0..24 {
        let (t0, t1) = (m0.tangents.as_ref().unwrap()[v], m1.tangents.as_ref().unwrap()[v]);
        if moved.contains(&(v as u32)) {
            let n = glam::Vec3::from(m1.normals.as_ref().unwrap()[v]);
            let tv = glam::Vec3::new(t1[0], t1[1], t1[2]);
            assert!((tv.length() - 1.0).abs() < 1e-5 && tv.dot(n).abs() < 1e-5);
            assert!(glam::Vec3::new(t0[0], t0[1], t0[2]).dot(tv).abs() < 1e-5, "rotated 90 degrees");
        } else {
            assert_eq!(t0.map(f32::to_bits), t1.map(f32::to_bits));
        }
    }
    // exact 90-degree steps: four of them are the identity
    let mut x = s.clone();
    for _ in 0..4 {
        let t = UvTopology::build(&x, 1, 0).unwrap();
        let e = rotate90(&x, 1, 0, &UvSelection::islands([t.island_of_face[0]]), false, UvPivot::BoundsCenter).unwrap();
        x = apply(&x, &e);
    }
    assert_eq!(x.meshes[0].uvs, s.meshes[0].uvs);
}

#[test]
fn stitch_split_weld_pins() {
    let lit = scene_with(vec![strip(4)]);
    let mut s = lit.clone();
    s.nodes[1].props.clear(); // no per-vertex light ids: the seam copies are identical but for UV
    let t = UvTopology::build(&s, 1, 0).unwrap();
    let nv = s.meshes[0].positions.len();
    // stitch along the seam: the second island moves onto the first and the seam column merges
    let seam = t.seam_edges();
    let sel = uv_from_3d(&t, &SubSelection::edges(seam.iter().copied()));
    let e = stitch(&s, 1, 0, &sel, StitchMode::MoveIsland).unwrap();
    let a = apply(&s, &e);
    assert_eq!(e.merged_vertices, 2);
    assert_eq!(a.meshes[0].positions.len(), nv - 2);
    // with different light ids the copies stay separate render vertices (still one island)
    let el = stitch(&lit, 1, 0, &sel, StitchMode::MoveIsland).unwrap();
    assert_eq!(el.merged_vertices, 0);
    let al = apply(&lit, &el);
    assert_eq!(UvTopology::build(&al, 1, 0).unwrap().island_count(), 1);
    let t2 = UvTopology::build(&a, 1, 0).unwrap();
    assert_eq!(t2.island_count(), 1);
    assert!(t2.seam_edges().is_empty());
    // the fixture's seam column is displaced by +0.5 on the right side, so its first quad is
    // folded; stitching moves the island rigidly and keeps that
    let before_flipped = clockwise_faces(&t).len();
    assert_eq!(clockwise_faces(&t2).len(), before_flipped);
    // split the first two faces off again
    let e = split(&a, 1, 0, &UvSelection::faces([0, 1]), [0.0, 2.0]).unwrap();
    let b = apply(&a, &e);
    assert_eq!(e.split_vertices, 2);
    let t3 = UvTopology::build(&b, 1, 0).unwrap();
    assert_eq!(t3.island_count(), 2);
    assert!(split(&a, 1, 0, &UvSelection::faces([0]), [0.0, 0.0]).is_err());
    // pins: pin island 0, split it again; pins follow the copies
    let isl0: BTreeSet<u32> = t3.islands[t3.island_of_face[0] as usize].verts.iter().copied().collect();
    let e = set_pins(&b, 1, 0, &isl0, true).unwrap();
    let c = apply(&b, &e);
    let t4 = UvTopology::build(&c, 1, 0).unwrap();
    assert_eq!(t4.pinned.iter().filter(|&&p| p).count(), isl0.len());
    let e = split(&c, 1, 0, &UvSelection::faces([1]), [3.0, 0.0]).unwrap();
    let d = apply(&c, &e);
    let t5 = UvTopology::build(&d, 1, 0).unwrap();
    assert_eq!(t5.pinned.iter().filter(|&&p| p).count(), isl0.len() + 2, "split copies of pinned vertices stay pinned");
    // weld the split back by distance after moving it home
    let e = weld_to(&d, 1, 0, &UvSelection::vertices([0]), [0.5, 0.5]).unwrap();
    assert!(e.edit.is_some());
}

#[test]
fn channels_add_copy_remove_exact() {
    let s = scene_with(vec![cube_split()]);
    let before = corner_attrs(&s.meshes[0], None, false);
    let e = add_channel(&s, 1, None, ChannelInit::CopyOf(0)).unwrap();
    let a = apply(&s, &e);
    assert_eq!(a.meshes[0].uvs.len(), 3);
    assert_eq!(a.meshes[0].uvs[2], s.meshes[0].uvs[0]);
    // copy channel 0 onto 1: channel 1 differs per corner? (it is per side) -> no splits needed
    let e = copy_channel(&s, 1, 0, 1, None).unwrap();
    let b = apply(&s, &e);
    assert_eq!(b.meshes[0].uvs[1], s.meshes[0].uvs[0]);
    assert_eq!(corner_attrs(&b.meshes[0], Some(1), false), corner_attrs(&s.meshes[0], Some(1), false));
    // pins of channel 1 move to 2 when a channel is inserted at 0
    let t = UvTopology::build(&s, 1, 1).unwrap();
    let p = apply(&s, &set_pins(&s, 1, 1, &BTreeSet::from([0, 1]), true).unwrap());
    let q = apply(&p, &add_channel(&p, 1, Some(0), ChannelInit::Zero).unwrap());
    assert!(q.nodes[1].props.iter().any(|(k, _)| k == &pin_prop(2)));
    let pin1 = |s: &Scene| s.nodes[1].props.iter().find(|(k, _)| k == &pin_prop(1)).map(|(_, v)| v.clone());
    assert_eq!(pin1(&q).as_deref(), Some(""), "channel 1's pins moved to 2 (emptied, not removed: undo keeps prop order)");
    assert_eq!(t.vertex_count(), 24);
    let r = apply(&q, &remove_channel(&q, 1, 0).unwrap());
    assert_eq!(r.meshes[0].uvs, p.meshes[0].uvs, "remove undoes the insert");
    assert_eq!(pin1(&r), pin1(&p));
    assert_eq!(corner_attrs(&r.meshes[0], None, false), before);
    // the only channel cannot be removed
    let one = scene_with(vec![strip(2)]);
    assert!(remove_channel(&one, 1, 0).is_err());
    // copy to a new channel
    let n = apply(&one, &copy_channel(&one, 1, 0, 1, None).unwrap());
    assert_eq!(n.meshes[0].uvs[1], one.meshes[0].uvs[0]);
}

#[test]
fn copy_channel_with_seams_splits_vertices() {
    // grid channel 1 is one constant; copying a cube-like split channel would need splits: build
    // it with a projection on channel 0 first (box splits the faces), then copy 0 -> 1 on a
    // mesh where channel 1 was shared
    let s = scene_with(vec![uv_grid(2, 1.0, 1.0, 0.0)]);
    let all: BTreeSet<u32> = (0..8).collect();
    let a = apply(&s, &project(&s, 1, 0, &BTreeSet::from([0, 1]), Projection::Planar { normal: glam::Vec3::Y, up: None }, ProjectOptions::default()).unwrap());
    let nv = a.meshes[0].positions.len();
    assert!(nv > s.meshes[0].positions.len(), "projecting part of the grid splits its border");
    let b = apply(&a, &copy_channel(&a, 1, 0, 1, Some(&all)).unwrap());
    assert_eq!(b.meshes[0].uvs[1], b.meshes[0].uvs[0]);
}

#[test]
fn pack_no_overlap_inside_margin() {
    let s = scene_with(vec![cube_split()]);
    let opts = PackOptions { margin_px: 8.0, texture_px: 256, rotate: true, keep_scale: false, average_scale: true };
    let e = pack(&s, 1, 0, None, &opts).unwrap();
    let a = apply(&s, &e);
    let t = UvTopology::build(&a, 1, 0).unwrap();
    assert_eq!(t.island_count(), 6);
    assert!(overlaps(&t).is_empty(), "{:?}", overlaps(&t));
    let m = 8.0 / 256.0;
    let boxes: Vec<([f32; 2], [f32; 2])> = (0..6).map(|i| t.bounds(t.islands[i].verts.iter().copied()).unwrap()).collect();
    for (lo, hi) in &boxes {
        assert!(lo[0] >= m - 1e-5 && lo[1] >= m - 1e-5 && hi[0] <= 1.0 - m + 1e-5 && hi[1] <= 1.0 - m + 1e-5, "{lo:?} {hi:?}");
    }
    for i in 0..6 {
        for j in i + 1..6 {
            let (a, b) = (boxes[i], boxes[j]);
            let gap = (b.0[0] - a.1[0]).max(a.0[0] - b.1[0]).max(b.0[1] - a.1[1]).max(a.0[1] - b.1[1]);
            assert!(gap >= m - 1e-5, "islands {i} {j} gap {gap}");
        }
    }
    // equal sides -> equal sizes; the packing uses a good share of the square
    let area: f32 = boxes.iter().map(|(lo, hi)| (hi[0] - lo[0]) * (hi[1] - lo[1])).sum();
    assert!(area > 0.35, "packed area {area}");
    // fit + average scale run
    let f = apply(&a, &fit_islands(&a, 1, 0, Some(&BTreeSet::from([0])), true).unwrap());
    let t = UvTopology::build(&f, 1, 0).unwrap();
    let (lo, hi) = t.bounds(t.islands[0].verts.iter().copied()).unwrap();
    assert!((lo[0]).abs() < 1e-6 && (hi[0] - 1.0).abs() < 1e-6);
    let _ = average_island_scale(&f, 1, 0, None).unwrap();
}

#[test]
fn unwrap_flat_grid_is_distortion_free() {
    let s = grid_scene();
    let before = corner_attrs(&s.meshes[0], Some(0), true);
    let all: BTreeSet<u32> = (0..128).collect();
    let e = unwrap(&s, 1, 0, &all, &UnwrapOptions { pack: None, ..Default::default() }).unwrap();
    let d = e.distortion.unwrap();
    assert_eq!(d.charts, 1);
    assert_eq!(d.flipped, 0);
    assert!(d.mean_angle < 1e-4 && (d.mean_conformal - 1.0).abs() < 1e-3 && d.mean_area_log < 1e-3, "{d:?}");
    let a = apply(&s, &e);
    assert_eq!(corner_attrs(&a.meshes[0], Some(0), true), before);
    assert!(e.tangents_recomputed > 0);
    let t = UvTopology::build(&a, 1, 0).unwrap();
    let st = face_stretch(&t);
    assert!(st.iter().all(|x| x.angle < 1e-3));
    // old UV area kept (no pack)
    let st0 = island_stats(&UvTopology::build(&s, 1, 0).unwrap(), 0, None).unwrap();
    let st1 = island_stats(&t, 0, None).unwrap();
    assert!((st0.area_uv - st1.area_uv).abs() < 0.1 * st0.area_uv, "{} {}", st0.area_uv, st1.area_uv);
}

#[test]
fn unwrap_respects_pins() {
    let s = grid_scene();
    let t = UvTopology::build(&s, 1, 0).unwrap();
    // pin two corners at chosen places
    let c0 = t.uv_of_render[0];
    let c1 = t.uv_of_render[80];
    let p = apply(&s, &set_pins(&s, 1, 0, &BTreeSet::from([c0, c1]), true).unwrap());
    let all: BTreeSet<u32> = (0..128).collect();
    let e = unwrap(&p, 1, 0, &all, &UnwrapOptions::default()).unwrap();
    let a = apply(&p, &e);
    assert_eq!(a.meshes[0].uvs[0][0], s.meshes[0].uvs[0][0]);
    assert_eq!(a.meshes[0].uvs[0][80], s.meshes[0].uvs[0][80]);
    assert_eq!(e.distortion.unwrap().flipped, 0);
    assert!(e.distortion.unwrap().mean_angle < 1e-3);
}

#[test]
fn unwrap_cylinder_with_one_seam_is_a_rectangle() {
    let s = scene_with(vec![uv_cylinder(24, 6)]);
    let nf = s.meshes[0].indices.len() as u32 / 3;
    let all: BTreeSet<u32> = (0..nf).collect();
    // scramble the UVs first so the unwrap has work to do (keeps the seam split)
    let e0 = transform(&s, 1, 0, &UvSelection::all(&UvTopology::build(&s, 1, 0).unwrap()), &UvTransform { motion: UvMotion::Scale([0.3, 2.0]), pivot: UvPivot::Point([0.0, 0.0]) }).unwrap();
    let s = apply(&s, &e0);
    let e = unwrap(&s, 1, 0, &all, &UnwrapOptions { pack: None, ..Default::default() }).unwrap();
    let d = e.distortion.unwrap();
    assert_eq!(d.charts, 1);
    assert_eq!(d.flipped, 0);
    assert!(d.mean_angle < 1e-3 && (d.mean_conformal - 1.0).abs() < 1e-3, "{d:?}");
    let a = apply(&s, &e);
    let t = UvTopology::build(&a, 1, 0).unwrap();
    assert_eq!(t.island_count(), 1);
    // rectangle sides from its boundary length P and area A: W + H = P / 2, W * H = A
    let lp = t.boundary_loops(0);
    assert_eq!(lp.len(), 1, "one boundary loop: a disc");
    let per: f32 = (0..lp[0].len()).map(|i| {
        let (p, q) = (t.uv[lp[0][i] as usize], t.uv[lp[0][(i + 1) % lp[0].len()] as usize]);
        ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()
    }).sum();
    let st = island_stats(&t, 0, None).unwrap();
    let half = per as f64 / 2.0;
    let disc = (half * half - 4.0 * st.area_uv as f64).max(0.0).sqrt();
    let (w, h) = (((half + disc) / 2.0) as f32, ((half - disc) / 2.0) as f32);
    let circumference = 24.0 * 2.0 * 0.5 * (std::f32::consts::PI / 24.0).sin();
    assert!((w / h - circumference / 1.0).abs() < 0.01 * circumference, "aspect {} vs {}", w / h, circumference);
    // ABF is not implemented
    assert!(matches!(unwrap(&s, 1, 0, &all, &UnwrapOptions { method: UnwrapMethod::AngleBased, ..Default::default() }), Err(crate::MeshError::NotImplemented(_))));
}

#[test]
fn projections_and_smart_project() {
    let s = scene_with(vec![cube_split()]);
    let all: BTreeSet<u32> = (0..12).collect();
    let e = project(&s, 1, 0, &all, Projection::Box, ProjectOptions::default()).unwrap();
    let a = apply(&s, &e);
    let t = UvTopology::build(&a, 1, 0).unwrap();
    assert_eq!(t.island_count(), 6, "box projection gives one island per side");
    let (lo, hi) = t.bounds(0..t.vertex_count() as u32).unwrap();
    assert!(lo[0] >= -1e-6 && hi[0] <= 1.0 + 1e-6 && lo[1] >= -1e-6 && hi[1] <= 1.0 + 1e-6);
    let g = grid_scene();
    let gall: BTreeSet<u32> = (0..128).collect();
    let e = project(&g, 1, 0, &gall, Projection::Planar { normal: glam::Vec3::NEG_Y, up: Some(glam::Vec3::Z) }, ProjectOptions::default()).unwrap();
    let ga = apply(&g, &e);
    let t = UvTopology::build(&ga, 1, 0).unwrap();
    assert!(face_stretch(&t).iter().all(|x| x.angle < 1e-4));
    let old_flipped = flipped_faces(&UvTopology::build(&g, 1, 0).unwrap()).len();
    assert_eq!(flipped_faces(&t).len(), old_flipped, "projection keeps the part's UV winding");
    let c = scene_with(vec![uv_cylinder(16, 4)]);
    let call: BTreeSet<u32> = (0..128).collect();
    for p in [Projection::Cylinder { axis: glam::Vec3::Y, center: None }, Projection::Sphere { axis: glam::Vec3::Y, center: None }] {
        let e = project(&c, 1, 0, &call, p, ProjectOptions::default()).unwrap();
        let ca = apply(&c, &e);
        let t = UvTopology::build(&ca, 1, 0).unwrap();
        assert!(flipped_faces(&t).len() == 0 || flipped_faces(&t).len() == 128);
    }
    let e = smart_project(&s, 1, 0, &all, &SmartOptions::default()).unwrap();
    let a = apply(&s, &e);
    let t = UvTopology::build(&a, 1, 0).unwrap();
    assert_eq!(t.island_count(), 6);
    assert!(overlaps(&t).is_empty());
    assert_eq!(e.distortion.unwrap().flipped, 0);
}

#[test]
fn seams_mark_clear_from_islands_and_angle() {
    let s = scene_with(vec![cube_split()]);
    let e = seams_from_islands(&s, 1, 0, true).unwrap();
    let a = apply(&s, &e);
    assert_eq!(marked_seams(&a, 1).unwrap().len(), 12);
    let one: BTreeSet<u32> = marked_seams(&a, 1).unwrap().into_iter().take(1).collect();
    let b = apply(&a, &mark_seams(&a, 1, &one, false).unwrap());
    assert_eq!(marked_seams(&b, 1).unwrap().len(), 11);
    let c = apply(&b, &clear_all_seams(&b, 1).unwrap());
    assert!(marked_seams(&c, 1).unwrap().is_empty());
    let d = apply(&c, &seams_from_angle(&c, 1, 30.0, false).unwrap());
    assert_eq!(marked_seams(&d, 1).unwrap().len(), 12);
    // seams follow a geometry edit (property is per triangle)
    let topo = UvTopology::build(&d, 1, 0).unwrap();
    assert_eq!(topo.marked_seams.len(), 12);
}

#[test]
fn align_straighten_snap_relax_reset() {
    let s = grid_scene();
    let t = UvTopology::build(&s, 1, 0).unwrap();
    let row: BTreeSet<u32> = (0..9).map(|r| t.uv_of_render[r]).collect();
    let e = align(&s, 1, 0, &UvSelection::vertices(row.iter().copied()), UvAxis::U, AlignMode::Max).unwrap();
    let a = apply(&s, &e);
    let ta = UvTopology::build(&a, 1, 0).unwrap();
    let _ = ta;
    let us: BTreeSet<u32> = (0..9).map(|r| a.meshes[0].uvs[0][r][0].to_bits()).collect();
    assert_eq!(us.len(), 1, "row aligned on U");
    let e = straighten(&s, 1, 0, &UvSelection::vertices(row.iter().copied())).unwrap();
    assert!(e.edit.is_none(), "an already straight row stays");
    let e = snap_to_pixels(&s, 1, 0, &UvSelection::all(&t), [64, 64], PixelSnap::Corner).unwrap();
    let b = apply(&s, &e);
    assert!(b.meshes[0].uvs[0].iter().flatten().all(|x| ((x * 64.0).round() - x * 64.0).abs() < 1e-4));
    let e = relax(&s, 1, 0, &UvSelection::all(&t), 10).unwrap();
    if e.edit.is_some() {
        apply(&s, &e);
    }
    let e = reset_faces(&s, 1, 0, &BTreeSet::from([0, 1])).unwrap();
    apply(&s, &e);
}

#[test]
fn layout_png_and_svg() {
    let s = scene_with(vec![cube_split()]);
    let opts = LayoutOptions { size: [64, 32], ..Default::default() };
    let png = layout_png(&s, &[1], 0, &opts).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    let px = layout_rgba(&s, &[1], 0, &opts).unwrap();
    assert_eq!(px.len(), 64 * 32 * 4);
    assert!(px.chunks_exact(4).filter(|p| p[3] > 0).count() > 100);
    let svg = layout_svg(&s, &[1], 0, &LayoutOptions { material: Some(1), ..opts }).unwrap();
    assert!(svg.starts_with("<svg") && svg.contains("<path"));
}

#[test]
fn channel_meaning_per_shader() {
    let p1 = shader_uv("vehicle_paint1").unwrap();
    assert_eq!(p1.exported, 2);
    assert!(p1.on_channel(1).any(|s| s.2 == UvRole::Dirt));
    assert!(p1.on_channel(0).any(|s| s.2 == UvRole::Diffuse));
    let p3 = shader_uv("vehicle_paint3").unwrap();
    assert!(p3.on_channel(1).any(|s| s.2 == UvRole::Livery));
    assert!(p3.on_channel(0).any(|s| s.2 == UvRole::Dirt));
    let p9 = shader_uv("VEHICLE_PAINT9").unwrap();
    assert_eq!(p9.exported, 3);
    assert!(p9.on_channel(2).any(|s| s.2 == UvRole::Diffuse));
    assert!(shader_uv("nonsense").is_none());
    // node level
    let mut s = scene_with(vec![strip(2)]);
    s.materials[0].shader = Some("vehicle_paint3".into());
    let ch = node_channels(&s, 1).unwrap();
    assert_eq!(ch.len(), 2);
    assert!(ch[0].present && !ch[1].present && ch[1].exported);
    assert!(ch[1].label.contains("Livery"), "{}", ch[1].label);
    let f = channel_requirements(&s, 1).unwrap();
    assert!(f.iter().any(|x| x.rule == "uv/missing" && x.channel == 1 && x.severity == "warn"));
}

#[test]
fn exported_sets_match_shader_rules() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../upfit-rage/data/shader_rules.json");
    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut checked = 0;
    for sh in j["shaders"].as_array().unwrap() {
        let name = sh["name"].as_str().unwrap();
        let decls: Vec<u64> = sh["decls"].as_array().unwrap().iter().map(|d| d.as_u64().unwrap()).collect();
        let Some(u) = shader_uv(name) else { continue };
        if decls.is_empty() {
            continue;
        }
        let sets = decls.iter().map(|d| ((d >> 6) & 0xff).count_ones() as u8).max().unwrap();
        assert_eq!(u.exported, sets, "{name}");
        let samplers: Vec<&str> = sh["params"].as_array().unwrap().iter().filter(|p| p["type"] == 0).map(|p| p["name"].as_str().unwrap()).collect();
        let ours: Vec<&str> = u.samplers.iter().map(|s| s.0).collect();
        assert_eq!(ours, samplers, "{name}");
        checked += 1;
    }
    assert!(checked >= 40, "{checked}");
}

/// With a face mask only those faces' UVs change, although the island runs on into
/// the others; one edit, exact undo.
#[test]
fn face_mask_keeps_the_uvs_of_other_faces() {
    let s = grid_scene();
    let before = UvTopology::build(&s, 1, 0).unwrap();
    assert_eq!(before.island_count(), 1);
    let half: BTreeSet<u32> = (0..64).collect();
    let mv = UvTransform { motion: UvMotion::Translate([0.25, 0.0]), pivot: UvPivot::default() };
    let e = with_faces(Some(half.clone()), || transform(&s, 1, 0, &UvSelection::islands([0]), &mv)).unwrap();
    let a = apply(&s, &e);
    let after = UvTopology::build(&a, 1, 0).unwrap();
    for f in 0..before.face_count() {
        for k in 0..3 {
            let (o, n) = (before.uv[before.faces[f][k] as usize], after.uv[after.faces[f][k] as usize]);
            let du = if half.contains(&(f as u32)) { 0.25 } else { 0.0 };
            assert!((n[0] - o[0] - du).abs() < 1e-5 && n[1] == o[1], "face {f}: {o:?} -> {n:?}");
        }
    }
    // the mask ends with the call
    let e = transform(&s, 1, 0, &UvSelection::islands([0]), &mv).unwrap();
    assert_eq!(UvTopology::build(&apply(&s, &e), 1, 0).unwrap().island_count(), 1);
}
