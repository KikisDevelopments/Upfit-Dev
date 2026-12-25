//! UV follow-ups: unwrap in place (N1), stretch range (N2), other LODs' UVs (N3).

use std::collections::BTreeSet;

use upfit_mesh::fixtures::{cube_scene, scene_with, uv_grid, vehicle_scene};
use upfit_mesh::uv::{self, InPlaceFit, UnwrapOptions, UnwrapPlacement, UvTopology};

/// Cube whose six sides sit in six separate cells of a 3 x 2 UV layout (channel 0).
fn cube_cells() -> upfit_scene::Scene {
    let mut s = cube_scene();
    let m = &mut s.meshes[0];
    for v in 0..m.positions.len() {
        let side = v / 4;
        let (cx, cy) = ((side % 3) as f32 / 3.0, (side / 3) as f32 / 2.0);
        let uv = m.uvs[0][v];
        m.uvs[0][v] = [cx + 0.02 + uv[0] * 0.25, cy + 0.02 + uv[1] * 0.4];
    }
    s
}

fn bounds(t: &UvTopology, faces: &BTreeSet<u32>) -> ([f32; 2], [f32; 2]) {
    t.bounds(faces.iter().flat_map(|&f| t.faces[f as usize])).unwrap()
}

#[test]
fn partial_unwrap_stays_in_its_old_box() {
    let s = cube_cells();
    let side0: BTreeSet<u32> = BTreeSet::from([0, 1]);
    let t0 = UvTopology::build(&s, 1, 0).unwrap();
    let (lo, hi) = bounds(&t0, &side0);
    // skew the side's UVs first so the unwrap has something to do
    let mut s = s;
    {
        let m = &mut s.meshes[0];
        m.uvs[0][2][0] += 0.05;
    }
    let t1 = UvTopology::build(&s, 1, 0).unwrap();
    let (lo1, hi1) = bounds(&t1, &side0);
    let e = uv::unwrap(&s, 1, 0, &side0, &UnwrapOptions::default()).unwrap();
    assert!(e.notes.iter().any(|n| n.contains("in place")), "{:?}", e.notes);
    let mut s2 = s.clone();
    e.edit.as_ref().unwrap().apply(&mut s2).unwrap();
    let t2 = UvTopology::build(&s2, 1, 0).unwrap();
    let (lo2, hi2) = bounds(&t2, &side0);
    for k in 0..2 {
        assert!(lo2[k] >= lo1[k] - 1e-6 && hi2[k] <= hi1[k] + 1e-6, "inside the old box {lo1:?}..{hi1:?}: {lo2:?}..{hi2:?}");
    }
    assert!(uv::overlaps(&t2).is_empty(), "off the other islands");
    // the other sides did not move
    for f in 2..12u32 {
        for k in 0..3 {
            let r = s.meshes[0].indices[f as usize * 3 + k] as usize;
            assert_eq!(s.meshes[0].uvs[0][r], s2.meshes[0].uvs[0][r]);
        }
    }
    let _ = (lo, hi);
    // the old behaviour on request: packed over the whole square
    let e = uv::unwrap(&s, 1, 0, &side0, &UnwrapOptions { placement: UnwrapPlacement::Pack, ..Default::default() }).unwrap();
    let mut s3 = s.clone();
    e.edit.as_ref().unwrap().apply(&mut s3).unwrap();
    let t3 = UvTopology::build(&s3, 1, 0).unwrap();
    let (lo3, hi3) = bounds(&t3, &side0);
    assert!(hi3[0] - lo3[0] > 0.5 || hi3[1] - lo3[1] > 0.5, "packed fills the square");
    // same-area fit keeps the UV area
    let e = uv::unwrap(&s, 1, 0, &side0, &UnwrapOptions { placement: UnwrapPlacement::InPlace(InPlaceFit::SameArea), ..Default::default() }).unwrap();
    let mut s4 = s.clone();
    e.edit.as_ref().unwrap().apply(&mut s4).unwrap();
    let t4 = UvTopology::build(&s4, 1, 0).unwrap();
    let area = |t: &UvTopology| side0.iter().map(|&f| t.face_area_uv(f).abs()).sum::<f32>();
    assert!((area(&t4) - area(&t1)).abs() < 1e-4 * area(&t1).max(1e-6) + 1e-6, "{} vs {}", area(&t4), area(&t1));
    // whole-mesh unwrap keeps packing (Auto)
    let all: BTreeSet<u32> = (0..12).collect();
    let e = uv::unwrap(&s, 1, 0, &all, &UnwrapOptions::default()).unwrap();
    assert!(!e.notes.iter().any(|n| n.contains("in place")));
}

#[test]
fn stretch_range_numbers() {
    let s = scene_with(vec![uv_grid(4, 2.0, 0.5, 0.3)]);
    let t = UvTopology::build(&s, 1, 0).unwrap();
    let st = uv::face_stretch(&t);
    let r = uv::stretch_range(&st, 0..t.face_count() as u32);
    assert_eq!(r.faces, 32);
    assert_eq!(r.degenerate, 0);
    for p in [r.angle, r.area, r.area_log, r.conformal] {
        assert!(p.min <= p.p05 && p.p05 <= p.p25 && p.p25 <= p.median && p.median <= p.p75 && p.p75 <= p.p95 && p.p95 <= p.max, "{p:?}");
    }
    assert!(r.conformal.min > 1.05, "sheared map: every face sheared {:?}", r.conformal);
    // an unsheared grid: perfect
    let s = scene_with(vec![uv_grid(4, 2.0, 0.5, 0.0)]);
    let t = UvTopology::build(&s, 1, 0).unwrap();
    let r = uv::stretch_range(&uv::face_stretch(&t), 0..t.face_count() as u32);
    assert!(r.conformal.max < 1.0001 && r.angle.max < 1e-4 && (r.area.median - 1.0).abs() < 1e-4);
}

#[test]
fn other_lod_uvs() {
    let s = vehicle_scene();
    let l0 = s.nodes.iter().position(|n| n.name == "bonnet_L0").unwrap();
    let l1 = s.nodes.iter().position(|n| n.name == "bonnet_L1").unwrap();
    let r = uv::lod_uvs(&s, l0, 0).unwrap();
    assert_eq!(r.len(), 1, "L1 only ([COL] is not a LOD)");
    assert_eq!((r[0].node, r[0].level, r[0].has_channel, r[0].triangles.len()), (l1, 1, true, 12));
    let r = uv::lod_uvs(&s, l1, 0).unwrap();
    assert_eq!(r[0].node, l0);
    assert!(uv::lod_uvs(&s, l0, 5).unwrap().iter().all(|x| !x.has_channel && x.triangles.is_empty()));
    // by name: a plain mesh `wheel_lf_L1` next to `wheel_lf`
    let mut s = s;
    let w = s.nodes.iter().position(|n| n.name == "wheel_lf").unwrap();
    let mut n = s.nodes[w].clone();
    n.name = "wheel_lf_L1".into();
    n.children.clear();
    let p = n.parent;
    s.add_node(n, p);
    let r = uv::lod_uvs(&s, w, 0).unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].level, 1);
}
