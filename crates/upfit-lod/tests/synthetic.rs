//! Synthetic meshes with known answers for the auto-LOD simplifier.
//! * grid plane with a UV seam: target hit, seam preserved, no degenerates, deterministic
//! * two parts sharing a border: no crack (shared border vertices still coincide)
//! * a painted region boundary (light IDs): ID outline locked, IDs bit-identical on survivors,
//!   no triangle mixes IDs that were not adjacent before
//! * a skinned two-bone strip: each LOD node stays on its part's bone (exporter rig)

use upfit_lod::metrics::{degenerate_triangles, unused_vertices};
use upfit_lod::simplify::{remap_ids, simplify_mesh_ids, SimplifyParams};
use upfit_lod::*;
use upfit_scene::*;

/// n x n quads in the XZ plane at `x0`, two materials split at column `split` (if any), a UV
/// seam at column n/2 (vertices duplicated with u = 0 / 1).
fn grid(name: &str, n: usize, x0: f32, seam: bool, split: Option<usize>) -> Mesh {
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    let mut normals = Vec::new();
    let mut colors = Vec::new();
    let half = n / 2;
    // vertex (i, j) for i in 0..=n; at the seam column a second copy
    let mut idx = vec![vec![[0u32; 2]; n + 1]; n + 1];
    for j in 0..=n {
        for i in 0..=n {
            let p = [x0 + i as f32 / n as f32, 0.0, j as f32 / n as f32];
            // gentle bump (a function of the world position, so neighbouring grids match)
            let y = 0.02 * ((p[0] * 11.0).sin() * (p[2] * 8.0).cos());
            let p = [p[0], y, p[2]];
            // left UV island 0.5..1.0 up to the seam column, right island 0..0.5 from it
            let u = if seam && i > half { (i - half) as f32 / n as f32 } else { i as f32 / n as f32 + 0.5 };
            idx[j][i][0] = positions.len() as u32;
            positions.push(p);
            uvs.push([u, j as f32 / n as f32]);
            normals.push([0.0, 1.0, 0.0]);
            colors.push([200, 255, 255, 255]);
            idx[j][i][1] = idx[j][i][0];
            if seam && i == half {
                idx[j][i][1] = positions.len() as u32;
                positions.push(p);
                uvs.push([0.0, j as f32 / n as f32]);
                normals.push([0.0, 1.0, 0.0]);
                colors.push([200, 255, 255, 255]);
            }
        }
    }
    let mut tris: [Vec<u32>; 2] = [Vec::new(), Vec::new()];
    for j in 0..n {
        for i in 0..n {
            // left of the seam uses copy 0, right uses copy 1 at the seam column
            let c = |jj: usize, ii: usize| -> u32 { if seam && ii == half && i >= half { idx[jj][ii][1] } else { idx[jj][ii][0] } };
            let m = usize::from(split.is_some_and(|s| i >= s));
            tris[m].extend([c(j, i), c(j + 1, i), c(j + 1, i + 1), c(j, i), c(j + 1, i + 1), c(j, i + 1)]);
        }
    }
    let mut indices = tris[0].clone();
    let mut submeshes = vec![SubMesh { material: 0, start: 0, count: tris[0].len() as u32 }];
    if !tris[1].is_empty() {
        submeshes.push(SubMesh { material: 1, start: indices.len() as u32, count: tris[1].len() as u32 });
        indices.extend(&tris[1]);
    }
    submeshes.retain(|s| s.count > 0);
    Mesh { name: name.into(), positions, normals: Some(normals), tangents: None, uvs: vec![uvs], colors: vec![colors], indices, submeshes, source_id: None }
}

fn key(p: &[f32; 3]) -> [u32; 3] {
    p.map(f32::to_bits)
}

#[test]
fn grid_with_uv_seam_hits_target_and_keeps_the_seam() {
    let m = grid("g", 32, 0.0, true, None);
    let src_tris = m.triangle_count();
    let target = src_tris / 8;
    let p = SimplifyParams { target_triangles: target, ..Default::default() };
    let o = simplify_mesh_ids(&m, None, &p).unwrap();
    let t = o.mesh.triangle_count();
    println!("grid {src_tris} -> {t} (target {target}), err {:.4}", o.error);
    assert!(t as f32 <= target as f32 * 1.25 && t as f32 >= target as f32 * 0.5, "{t} vs {target}");
    assert_eq!(degenerate_triangles(&o.mesh), 0);
    assert_eq!(unused_vertices(&o.mesh), 0);
    // the seam: every output vertex at x = 0.5 exists with both UV copies (u = 0 and u = 1)
    let at_seam: Vec<usize> = (0..o.mesh.positions.len()).filter(|&v| o.mesh.positions[v][0] == 0.5).collect();
    assert!(!at_seam.is_empty());
    for &v in &at_seam {
        let u = o.mesh.uvs[0][v][0];
        let twin = at_seam.iter().any(|&w| w != v && key(&o.mesh.positions[w]) == key(&o.mesh.positions[v]) && o.mesh.uvs[0][w][0] != u);
        assert!(twin, "seam vertex {v} lost its twin");
    }
    // triangles never straddle the seam with mixed UV islands: left triangles (x < 0.5) use u >= 0.5
    for tri in o.mesh.indices.chunks_exact(3) {
        let xs: Vec<f32> = tri.iter().map(|&i| o.mesh.positions[i as usize][0]).collect();
        let us: Vec<f32> = tri.iter().map(|&i| o.mesh.uvs[0][i as usize][0]).collect();
        if xs.iter().all(|&x| x <= 0.5) && xs.iter().any(|&x| x < 0.5) {
            assert!(us.iter().all(|&u| u >= 0.5), "left triangle uses the right UV island: {xs:?} {us:?}");
        }
    }
    // attributes copied verbatim
    for (k, &s) in o.vertex_map.iter().enumerate() {
        assert_eq!(o.mesh.uvs[0][k], m.uvs[0][s as usize]);
        assert_eq!(o.mesh.colors[0][k], m.colors[0][s as usize]);
    }
    // determinism: same input, same bytes
    let o2 = simplify_mesh_ids(&m, None, &p).unwrap();
    assert_eq!(format!("{:?}", o.mesh), format!("{:?}", o2.mesh));
}

#[test]
fn material_boundary_survives_and_triangles_keep_their_material() {
    let m = grid("g", 24, 0.0, false, Some(12));
    let o = simplify_mesh_ids(&m, None, &SimplifyParams { target_triangles: m.triangle_count() / 6, ..Default::default() }).unwrap();
    assert_eq!(o.material_mismatch, 0);
    assert_eq!(o.mesh.submeshes.len(), 2);
    // material 0 left of x = 0.5, material 1 right: the boundary did not move
    for sm in &o.mesh.submeshes {
        for t in o.mesh.indices[sm.start as usize..(sm.start + sm.count) as usize].chunks_exact(3) {
            for &i in t {
                let x = o.mesh.positions[i as usize][0];
                if sm.material == 0 {
                    assert!(x <= 0.5 + 1e-6);
                } else {
                    assert!(x >= 0.5 - 1e-6);
                }
            }
        }
    }
}

#[test]
fn painted_id_region_is_locked_and_ids_are_exact() {
    let m = grid("g", 24, 0.0, false, None);
    // light IDs: a square region 6..14 x 6..14 = id 3, rest 0
    let n = 24;
    let ids: Vec<u32> = m.positions.iter().map(|p| {
        let (i, j) = ((p[0] * n as f32).round() as i32, (p[2] * n as f32).round() as i32);
        if (6..=14).contains(&i) && (6..=14).contains(&j) { 3 } else { 0 }
    }).collect();
    let o = simplify_mesh_ids(&m, Some(&ids), &SimplifyParams { target_triangles: m.triangle_count() / 10, ..Default::default() }).unwrap();
    let out_ids = remap_ids(&ids, &o.vertex_map);
    // survivors carry their exact ID
    for (k, &s) in o.vertex_map.iter().enumerate() {
        assert_eq!(out_ids[k], ids[s as usize]);
        assert_eq!(key(&o.mesh.positions[k]), key(&m.positions[s as usize]));
    }
    // the region outline (vertices of id 3 with an id-0 neighbour, and vice versa) is all there
    let mut boundary = std::collections::BTreeSet::new();
    for t in m.indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (t[k] as usize, t[(k + 1) % 3] as usize);
            if ids[a] != ids[b] {
                boundary.insert(key(&m.positions[a]));
                boundary.insert(key(&m.positions[b]));
            }
        }
    }
    let present: std::collections::BTreeSet<[u32; 3]> = o.mesh.positions.iter().map(key).collect();
    assert!(boundary.iter().all(|b| present.contains(b)), "ID region outline moved");
    // no triangle spans two regions without touching the (fixed) boundary band: a triangle with
    // an id-3 and an id-0 vertex only uses boundary vertices (no blend across the region)
    for t in o.mesh.indices.chunks_exact(3) {
        let v: Vec<u32> = t.iter().map(|&i| out_ids[i as usize]).collect();
        if v.contains(&3) && v.contains(&0) {
            assert!(t.iter().all(|&i| boundary.contains(&key(&o.mesh.positions[i as usize]))), "triangle blends across the ID region");
        }
    }
    assert!(o.mesh.triangle_count() < m.triangle_count() / 2, "still reduced: {}", o.mesh.triangle_count());
}

/// Scene: chassis compound with two parts (bodyshell + a second part on its own bone) whose
/// grids share the border x = 1.0.
fn two_part_scene(second_bone: &str) -> Scene {
    let mut s = Scene::default();
    s.materials.push(Material::named("paint"));
    s.materials.push(Material::named("trim"));
    let layer = s.add_node(Node::new("Layer 0", NodeKind::Layer), None);
    let root = s.add_node(Node::new("#Root_0", NodeKind::Group), Some(layer));
    let model = s.add_node(Node::new("car_hi", NodeKind::Dummy), Some(root));
    let chassis = s.add_node(Node::new("chassis", NodeKind::Compound), Some(model));
    for (k, (bone, x0)) in [("bodyshell", 0.0f32), (second_bone, 1.0)].into_iter().enumerate() {
        let c = s.add_node(Node::new(bone, NodeKind::Compound), Some(chassis));
        let mut d = Node::new(bone, NodeKind::Dummy);
        d.lod = Some(LodSlot::from_mask(0));
        s.add_node(d, Some(c));
        let mut n = Node::new(format!("{bone}_L0"), NodeKind::Mesh);
        n.lod = Some(LodSlot::from_mask(1));
        n.mesh = Some(s.meshes.len());
        s.meshes.push(grid(&format!("{bone}_L0"), 16, x0, false, None));
        s.add_node(n, Some(c));
        let _ = k;
    }
    s
}

#[test]
fn two_parts_sharing_a_border_do_not_crack() {
    let s = two_part_scene("bumper_r");
    let opts = LodOptions { budgets: [None, Some(Budget::Ratio(0.2)), Some(Budget::Ratio(0.1)), Some(Budget::Ratio(0.05)), Some(Budget::Ratio(0.02))], ..LodOptions::default() };
    let plan = plan_lods(&s, &opts).unwrap();
    let gen = compute_lods(&s, &plan, &Control::none()).unwrap();
    let mut t = s.clone();
    gen.edit.apply(&mut t).unwrap();
    for lv in 1..=3u8 {
        // the shared border x = 1.0: every L0 border vertex of both parts is still in both LODs
        let lod = |bone: &str| -> &Mesh {
            let n = t.nodes.iter().position(|n| n.name == format!("{bone}_L{lv}")).expect("lod node");
            &t.meshes[t.nodes[n].mesh.unwrap()]
        };
        let border = |m: &Mesh| -> std::collections::BTreeSet<[u32; 3]> { m.positions.iter().filter(|p| p[0] == 1.0).map(key).collect() };
        let (a, b) = (border(lod("bodyshell")), border(lod("bumper_r")));
        if lv >= 2 {
            // reduced as one surface: the border may get simpler and move a little, but both
            // parts still have the same one
            let edge = |m: &Mesh| -> Vec<[f32; 3]> { m.positions.iter().filter(|p| (p[0] - 1.0).abs() < 0.03).copied().collect() };
            let (a, b) = (edge(lod("bodyshell")), edge(lod("bumper_r")));
            assert!(a.len() >= 2 && b.len() >= 2, "{a:?} {b:?}");
            let near = |p: &[f32; 3], m: &[[f32; 3]]| m.iter().any(|q| (0..3).all(|k| (p[k] - q[k]).abs() < 1e-5));
            assert!(a.iter().all(|p| near(p, &b)) && b.iter().all(|p| near(p, &a)), "L{lv}: {a:?} {b:?}");
            continue;
        }
        assert_eq!(a, b, "L{lv}: shared border differs");
        assert_eq!(a.len(), 17, "L{lv}: shared border lost vertices");
        let r = gen.result.levels.iter().find(|l| l.level == lv).unwrap();
        assert_eq!(r.crack.shared_moved, 0);
        assert!(r.crack.shared_vertices >= 34, "{:?}", r.crack);
    }
}

#[test]
fn skinned_two_bone_strip_keeps_bones_and_is_deterministic() {
    let s = two_part_scene("door_dside_f");
    let plan = plan_lods(&s, &LodOptions::default()).unwrap();
    let g1 = compute_lods(&s, &plan, &Control::none()).unwrap();
    let g2 = compute_lods(&s, &plan, &Control::none()).unwrap();
    let (mut a, mut b) = (s.clone(), s.clone());
    g1.edit.apply(&mut a).unwrap();
    g2.edit.apply(&mut b).unwrap();
    assert_eq!(format!("{:?}", a.meshes), format!("{:?}", b.meshes), "two runs differ");
    assert_eq!(format!("{:?}", a.nodes.iter().map(|n| (&n.name, &n.props, n.parent, n.lod)).collect::<Vec<_>>()), format!("{:?}", b.nodes.iter().map(|n| (&n.name, &n.props, n.parent, n.lod)).collect::<Vec<_>>()));
    // every generated LOD resolves to the same bone as its L0 in the exporter's rig
    let rig = upfit_export::rig::Rig::build(&a);
    let bone_of = |name: &str| rig.parts.iter().find(|p| a.nodes[p.node].name == name).map(|p| rig.bones[p.bone].name.clone());
    let mut checked = 0;
    for al in auto_lods(&a) {
        assert_eq!(bone_of(&al.name), bone_of(&al.info.source), "{} changed bone", al.name);
        assert!(al.name.ends_with(&format!("_L{}", al.info.level)));
        checked += 1;
    }
    assert!(checked >= 6, "{checked} auto LODs");
    // no degenerate triangles / unused vertices anywhere
    for al in auto_lods(&a) {
        let m = &a.meshes[a.nodes[al.node].mesh.unwrap()];
        assert_eq!(degenerate_triangles(m), 0);
        assert_eq!(unused_vertices(m), 0);
    }
}

#[test]
fn cancel_changes_nothing() {
    let s = two_part_scene("bonnet");
    let plan = plan_lods(&s, &LodOptions::default()).unwrap();
    let flag = std::sync::atomic::AtomicBool::new(true);
    let r = compute_lods(&s, &plan, &Control { progress: None, cancel: Some(&flag) });
    assert!(matches!(r, Err(LodError::Cancelled)));
    let n = std::sync::atomic::AtomicUsize::new(0);
    let cb = |p: &Progress| {
        assert!(p.done <= p.total);
        n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    };
    let g = compute_lods(&s, &plan, &Control { progress: Some(&cb), cancel: None }).unwrap();
    assert_eq!(n.load(std::sync::atomic::Ordering::Relaxed), g.result.parts.iter().filter(|p| p.node.is_some()).count());
}

/// The `Merge` action, through the same plan -> compute path the app uses: every
/// non-glass / non-emissive sub-mesh of the part ends up in its dominant material.
#[test]
fn merge_action_merges_into_the_dominant_material() {
    let mut s = two_part_scene("bumper_r");
    // bodyshell: two materials, material 0 on 12 of 16 columns (dominant)
    let n = s.nodes.iter().position(|n| n.name == "bodyshell_L0").unwrap();
    let mi = s.nodes[n].mesh.unwrap();
    s.meshes[mi] = grid("bodyshell_L0", 16, 0.0, false, Some(12));
    assert_eq!(s.meshes[mi].submeshes.len(), 2);
    let mut rules = LodRules::default();
    let mut o = PartOverride::default();
    o.levels[0] = Some(LevelRule::new(LodAction::Merge { weight: 1.0 }));
    rules.parts.insert("bodyshell_L0".into(), o);
    let opts = LodOptions { rules: Some(rules), levels: vec![1], budgets: [None, Some(Budget::Ratio(0.3)), None, None, None], ..LodOptions::default() };
    let plan = plan_lods(&s, &opts).unwrap();
    let pl = &plan.parts.iter().find(|p| p.name == "bodyshell_L0").unwrap().lods[0];
    assert_eq!(pl.action, LodAction::Merge { weight: 1.0 });
    let g = compute_lods(&s, &plan, &Control::none()).unwrap();
    let mut t = s.clone();
    g.edit.apply(&mut t).unwrap();
    let l1 = t.nodes.iter().position(|n| n.name == "bodyshell_L1").expect("merged L1");
    let m = &t.meshes[t.nodes[l1].mesh.unwrap()];
    assert_eq!(m.submeshes.len(), 1, "{:?}", m.submeshes);
    assert_eq!(m.submeshes[0].material, 0, "dominant material");
    assert!(m.triangle_count() < s.meshes[mi].triangle_count());
    // a glass (protected) material is never merged
    let p = SimplifyParams { target_triangles: 100, merge_into: Some(0), protected_materials: vec![1], ..Default::default() };
    let o = simplify_mesh_ids(&s.meshes[mi], None, &p).unwrap();
    assert_eq!(o.mesh.submeshes.iter().map(|s| s.material).collect::<Vec<_>>(), vec![0, 1]);
}

/// Normals of a decimated mesh are recomputed (the bumped grid's stored normals are all
/// +Y; the coarse faces are tilted), unit length, never pointing against the stored normal's
/// hemisphere, and a hard edge (split vertices with different stored normals) stays split.
#[test]
fn normals_are_recomputed_and_hard_edges_stay() {
    let m = grid("g", 32, 0.0, false, None);
    let p = SimplifyParams { target_triangles: m.triangle_count() / 10, recompute_normals: true, ..Default::default() };
    let o = simplify_mesh_ids(&m, None, &p).unwrap();
    let ns = o.mesh.normals.as_ref().unwrap();
    let changed = ns.iter().filter(|n| **n != [0.0, 1.0, 0.0]).count();
    assert!(changed > 0, "no normal recomputed");
    for n in ns {
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        assert!((l - 1.0).abs() < 1e-4 && n[1] > 0.0, "{n:?}");
    }
    // UVs / colours still verbatim copies
    for (k, &s) in o.vertex_map.iter().enumerate() {
        assert_eq!(o.mesh.uvs[0][k], m.uvs[0][s as usize]);
        assert_eq!(o.mesh.colors[0][k], m.colors[0][s as usize]);
    }
    // hard edge: a roof ridge made of two planes with split vertices (different stored normals)
    let s2 = 0.5f32.sqrt();
    let positions = vec![[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.5, 0.5, 0.0], [0.5, 0.5, 1.0], [0.5, 0.5, 0.0], [0.5, 0.5, 1.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0]];
    let normals = vec![[-s2, s2, 0.0], [-s2, s2, 0.0], [-s2, s2, 0.0], [-s2, s2, 0.0], [s2, s2, 0.0], [s2, s2, 0.0], [s2, s2, 0.0], [s2, s2, 0.0]];
    let mut roof = Mesh { name: "roof".into(), positions, normals: Some(normals.clone()), tangents: None, uvs: vec![], colors: vec![], indices: vec![0, 1, 3, 0, 3, 2, 4, 5, 7, 4, 7, 6], submeshes: vec![SubMesh { material: 0, start: 0, count: 12 }], source_id: None };
    upfit_lod::simplify::recompute_normals(&mut roof);
    let r = roof.normals.unwrap();
    // each side keeps its own plane normal (within the keep angle: bit-exact)
    assert_eq!(r, normals, "hard edge smoothed away");
}

/// A sheet of `nu` x `nv` squares from `o`; its front faces `u` x `v`.
fn sheet(o: [f32; 3], u: [f32; 3], v: [f32; 3], nu: usize, nv: usize, mat: usize) -> Mesh {
    let (o, u, v) = (glam::Vec3::from(o), glam::Vec3::from(u), glam::Vec3::from(v));
    let mut m = Mesh { name: "s".into(), positions: vec![], normals: Some(vec![]), tangents: None, uvs: vec![vec![]], colors: vec![vec![]], indices: vec![], submeshes: vec![], source_id: None };
    for j in 0..=nv {
        for i in 0..=nu {
            let (a, b) = (i as f32 / nu as f32, j as f32 / nv as f32);
            m.positions.push((o + u * a + v * b).to_array());
            m.normals.as_mut().unwrap().push(u.cross(v).normalize().to_array());
            m.uvs[0].push([a, b]);
            m.colors[0].push([200, 80, 0, 255]);
        }
    }
    let w = nu as u32 + 1;
    for j in 0..nv as u32 {
        for i in 0..nu as u32 {
            let a = j * w + i;
            m.indices.extend([a, a + 1, a + w + 1, a, a + w + 1, a + w]);
        }
    }
    m.submeshes = vec![SubMesh { material: mat, start: 0, count: m.indices.len() as u32 }];
    m
}

/// A closed car-sized box: panels 4 mm apart with finely cut edges, as real panels have them, a
/// sill behind a door, a lamp with a light ID and a window on the roof.
fn box_car() -> Scene {
    let mut s = Scene::default();
    for (name, shader) in [("paint", "vehicle_paint1"), ("lamp", "vehicle_lightsemissive"), ("glass", "vehicle_vehglass")] {
        let mut m = Material::named(name);
        m.shader = Some(shader.into());
        s.materials.push(m);
    }
    let layer = s.add_node(Node::new("Layer 0", NodeKind::Layer), None);
    let root = s.add_node(Node::new("#Root_0", NodeKind::Group), Some(layer));
    let model = s.add_node(Node::new("car_hi", NodeKind::Dummy), Some(root));
    let (g, x, y, z) = (0.004, 3.992, 1.392, 1.792);
    let mut body = sheet([g, 0.0, g], [x, 0.0, 0.0], [0.0, 0.0, z], 200, 4, 0);
    let sill = sheet([0.5, 0.2, 1.75], [3.0, 0.0, 0.0], [0.0, 0.6, 0.0], 20, 4, 0);
    let n = body.positions.len() as u32;
    body.positions.extend(&sill.positions);
    body.normals.as_mut().unwrap().extend(sill.normals.as_ref().unwrap());
    body.uvs[0].extend(&sill.uvs[0]);
    body.colors[0].extend(&sill.colors[0]);
    body.indices.extend(sill.indices.iter().map(|i| i + n));
    body.submeshes[0].count = body.indices.len() as u32;
    let lamp = sheet([-0.004, 0.6, 0.3], [0.0, 0.0, 0.2], [0.0, 0.1, 0.0], 12, 6, 1);
    let ids = vec![3u32; lamp.positions.len()];
    let all = [
        ("bodyshell", body),
        ("wing_lf", sheet([g, g, 0.0], [0.0, y, 0.0], [x, 0.0, 0.0], 4, 200, 0)),
        ("door_dside_f", sheet([g, g, 1.8], [x, 0.0, 0.0], [0.0, y, 0.0], 200, 4, 0)),
        ("bumper_f", sheet([0.0, g, g], [0.0, 0.0, z], [0.0, y, 0.0], 200, 4, 0)),
        ("bumper_r", sheet([4.0, g, g], [0.0, y, 0.0], [0.0, 0.0, z], 4, 200, 0)),
        ("wing_rf", sheet([g, 1.4, g], [0.0, 0.0, z], [x, 0.0, 0.0], 4, 200, 0)),
        ("headlight_l", lamp),
        ("window_lf", sheet([1.0, 1.404, 0.5], [0.0, 0.0, 0.8], [2.0, 0.0, 0.0], 10, 20, 2)),
    ];
    for (bone, mesh) in all {
        let c = s.add_node(Node::new(bone, NodeKind::Compound), Some(model));
        let mut n = Node::new(format!("{bone}_L0"), NodeKind::Mesh);
        n.lod = Some(LodSlot::from_mask(1));
        n.mesh = Some(s.meshes.len());
        if bone == "headlight_l" {
            n.props.push((workflow::VERTEX_ID_PROP.into(), upfit_scene::edit_collision::encode_runs(&ids)));
        }
        s.meshes.push(mesh);
        s.add_node(n, Some(c));
    }
    s
}

/// L2 meets its target. Every part on its own ended 1.7 times above it on this box and on the
/// sample cars alike, because it had to hold its whole outline. The lamp and the window are what
/// they are when nothing else is made, and nothing opens up, also with the door open.
#[test]
fn l2_meets_its_target_and_leaves_lamps_and_glass_alone() {
    let s = box_car();
    let opts = LodOptions { levels: vec![2], ..Default::default() };
    let make = |o: &LodOptions| {
        let g = compute_lods(&s, &plan_lods(&s, o).unwrap(), &Control::none()).unwrap();
        let mut t = s.clone();
        g.edit.apply(&mut t).unwrap();
        (g.result, t)
    };
    let (r, t) = make(&opts);
    let l = &r.levels[0];
    let ratio = l.triangles_after as f32 / l.target as f32;
    println!("L2 {} for {} ({ratio:.2}), seams {:?}", l.triangles_after, l.target, l.seams);
    assert!((0.9..=1.05).contains(&ratio), "{} for {}", l.triangles_after, l.target);
    assert!(l.seams.p95_gap <= workflow::FAR_PIXEL[2], "{:?}", l.seams);
    assert!(l.max_error <= workflow::LEVEL_ERROR_CAP[2] * 1.5, "{}", l.max_error);

    let find = |t: &Scene, n: &str| t.nodes.iter().position(|x| x.name == n).unwrap();
    let mut rules = LodRules::default();
    for p in ["bodyshell", "wing_lf", "wing_rf", "door_dside_f", "bumper_f", "bumper_r"] {
        rules.parts.insert(format!("{p}_L0"), PartOverride { exclude: true, ..Default::default() });
    }
    let (_, alone) = make(&LodOptions { rules: Some(rules), ..opts.clone() });
    for n in ["headlight_l_L2", "window_lf_L2"] {
        let (a, b) = (find(&t, n), find(&alone, n));
        assert_eq!(format!("{:?}", t.meshes[t.nodes[a].mesh.unwrap()]), format!("{:?}", alone.meshes[alone.nodes[b].mesh.unwrap()]), "{n}");
        assert_eq!(t.nodes[a].props.iter().find(|p| p.0 == workflow::VERTEX_ID_PROP), alone.nodes[b].props.iter().find(|p| p.0 == workflow::VERTEX_ID_PROP), "{n}");
    }

    let faces = |level: u8, door: bool| -> Vec<[glam::Vec3; 3]> {
        (0..t.nodes.len()).filter(|n| workflow::node_level(&t, *n) == Some(level) && (door || !t.nodes[*n].name.starts_with("door"))).flat_map(|n| seams::world_tris(&t, n, &t.meshes[t.nodes[n].mesh.unwrap()])).collect()
    };
    for door in [true, false] {
        let holes = far::see_through(&faces(0, door), &faces(2, door), 0.02);
        assert!(holes <= 0.001, "door there: {door}, {holes}");
    }
}

/// A hand-made L2 door stays as it is, and the parts made around it close up to it.
#[test]
fn l2_fits_a_hand_made_neighbour() {
    let mut s = box_car();
    let opts = LodOptions { levels: vec![2], ..Default::default() };
    let make = |s: &Scene| compute_lods(s, &plan_lods(s, &opts).unwrap(), &Control::none()).unwrap();
    make(&s).edit.apply(&mut s).unwrap();
    let door = s.nodes.iter().position(|n| n.name == "door_dside_f_L2").unwrap();
    s.nodes[door].props.retain(|p| p.0 != PROP_AUTO);
    reject_edit(&s, &LodSelection::Level(2)).unwrap().apply(&mut s).unwrap();
    let mesh = |s: &Scene| {
        let n = s.nodes.iter().position(|n| n.name == "door_dside_f_L2").unwrap();
        format!("{:?}", s.meshes[s.nodes[n].mesh.unwrap()])
    };
    let was = mesh(&s);
    let g = make(&s);
    assert_eq!(g.result.added, 7);
    g.edit.apply(&mut s).unwrap();
    assert!(mesh(&s) == was, "the hand-made door changed");
    let faces = |level: u8| -> Vec<[glam::Vec3; 3]> { (0..s.nodes.len()).filter(|n| workflow::node_level(&s, *n) == Some(level)).flat_map(|n| seams::world_tris(&s, n, &s.meshes[s.nodes[n].mesh.unwrap()])).collect() };
    let holes = far::see_through(&faces(0), &faces(2), 0.02);
    assert!(holes <= 0.001, "{holes}");
}
