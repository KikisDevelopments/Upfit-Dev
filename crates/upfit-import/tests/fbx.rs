//! FBX import on hand-made fixtures written by `upfit_import::fbx_fixture` (binary 7.4 / 7.5
//! with compressed arrays, ASCII 7.4): hierarchy, transforms (pre-rotation, geometric
//! translation), unit scale, axes, n-gons, normals / smoothing groups, two UV sets, vertex
//! colours, materials with embedded and external textures, skipped content, refusals, and the
//! same model as glTF landing on the same geometry.

use glam::Vec3;
use std::path::{Path, PathBuf};
use upfit_import::fbx_fixture::{write_sample, Sample};
use upfit_import::*;
use upfit_scene::Scene;

/// Per-test scratch folder, deleted when dropped.
struct Tmp(PathBuf);
impl Tmp {
    fn new(name: &str) -> Tmp {
        let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("upfit-fbx-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    fn join(&self, s: &str) -> PathBuf {
        self.0.join(s)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn node(s: &Scene, n: &str) -> usize {
    s.nodes.iter().position(|x| x.name == n).unwrap_or_else(|| panic!("no node {n}"))
}

fn world_points(s: &Scene, i: usize) -> Vec<Vec3> {
    let w = s.world_transform(i);
    s.meshes[s.nodes[i].mesh.unwrap()].positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect()
}

fn bounds(ps: &[Vec3]) -> (Vec3, Vec3) {
    ps.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)))
}

fn area(s: &Scene, i: usize) -> f32 {
    let w = world_points(s, i);
    s.meshes[s.nodes[i].mesh.unwrap()].indices.chunks_exact(3).map(|t| (w[t[1] as usize] - w[t[0] as usize]).cross(w[t[2] as usize] - w[t[0] as usize]).length() * 0.5).sum()
}

fn png_2x2() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, 2, 2);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&[255u8; 16]).unwrap();
    }
    out
}

fn import_sample(dir: &Tmp, name: &str, o: &Sample) -> (Scene, ImportReport, fbx::FbxInfo) {
    let p = dir.join(name);
    write_sample(&p, o).unwrap();
    assert_eq!(detect(&p), FormatKind::Fbx);
    let info = fbx::peek(&p).unwrap();
    let (s, rep) = import_to_scene(&[p], &info.suggested).unwrap();
    (s, rep, info)
}

#[test]
fn binary_74_facts() {
    let t = Tmp::new("b74");
    std::fs::write(t.join("body_n.png"), png_2x2()).unwrap();
    let o = Sample { diffuse_png: Some(png_2x2()), normal_file: Some("body_n.png".into()), ..Default::default() };
    let (s, rep, info) = import_sample(&t, "sample.fbx", &o);
    assert_eq!(info.version, 7400);
    assert!(!info.ascii);
    assert_eq!((info.unit_metres, info.up, info.front), (1.0, Some(Axis::PosY), Some(Axis::PosZ)));
    assert_eq!((info.suggested.up, info.suggested.forward, info.suggested.scale), (Axis::PosY, Axis::NegZ, 1.0));
    assert_eq!(rep.format, Some(FormatKind::Fbx));
    // hierarchy
    let (car, bx, plate) = (node(&s, "car"), node(&s, "box"), node(&s, "plate"));
    assert_eq!(s.nodes[bx].parent, Some(car));
    assert_eq!(s.nodes[plate].parent, Some(bx));
    assert_eq!(s.nodes[car].kind, upfit_scene::NodeKind::Group);
    // triangles: cube 6 quads = 12, plate hexagon = 4
    let m = &s.meshes[s.nodes[bx].mesh.unwrap()];
    assert_eq!(m.triangle_count(), 12);
    assert_eq!(s.meshes[s.nodes[plate].mesh.unwrap()].triangle_count(), 4);
    assert_eq!(m.uvs.len(), 2, "two UV sets");
    assert_eq!(m.colors.len(), 1);
    assert_eq!(m.colors[0][0], [255, 128, 64, 255]);
    assert!(m.normals.is_some());
    assert_eq!(m.vertex_count(), 24, "split per face (normals differ)");
    // cube 2 x 1 x 4, pre-rotated 90 deg about Y -> 4 wide (X), 1 high, 2 long; lifted 0.5
    let (mn, mx) = bounds(&world_points(&s, bx));
    assert!((mx - mn - Vec3::new(4.0, 1.0, 2.0)).length() < 1e-4, "{mn} {mx}");
    assert!((mn.y - 0.0).abs() < 1e-5 && (mx.y - 1.0).abs() < 1e-5);
    // plate: geometric +1 Y in box's frame -> world y = 0.5 + 1
    let (pmn, pmx) = bounds(&world_points(&s, plate));
    assert!((pmn.y - 1.5).abs() < 1e-5 && (pmx.y - 1.5).abs() < 1e-5, "{pmn} {pmx}");
    assert!((area(&s, plate) - 3.0).abs() < 1e-4, "n-gon area kept");
    // material + textures (embedded diffuse, external normal map)
    let mat = &s.materials[m.submeshes[0].material];
    assert_eq!(mat.name, "paint");
    let slots: Vec<_> = mat.textures.iter().map(|t| (t.slot, t.texture.is_some(), t.name.as_str())).collect();
    assert!(slots.contains(&(upfit_scene::TextureSlot::Diffuse, true, "body_d")), "{slots:?}");
    assert!(slots.contains(&(upfit_scene::TextureSlot::Normal, true, "body_n")), "{slots:?}");
    assert!(rep.files.iter().any(|f| f.ends_with("body_n.png")));
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    // dialog helpers
    assert_eq!(file_options(&t.join("sample.fbx")), Some(info.suggested.clone()));
    assert!(probe(&t.join("sample.fbx")).refusal.is_none());
    let pv = preview(&s, 1000);
    assert_eq!(pv.triangles, 16);
}

#[test]
fn binary_75_compressed_ascii_and_units() {
    let t = Tmp::new("b75");
    let (a, _, ia) = import_sample(&t, "a.fbx", &Sample { version: 7500, ..Default::default() });
    let (b, _, ib) = import_sample(&t, "b.fbx", &Sample { ascii: true, ..Default::default() });
    assert_eq!(ia.version, 7500);
    assert!(ib.ascii);
    for s in [&a, &b] {
        assert_eq!(s.stats().triangles, 16);
        assert_eq!(s.meshes[s.nodes[node(s, "box")].mesh.unwrap()].uvs.len(), 2);
    }
    assert_eq!(world_points(&a, node(&a, "box")), world_points(&b, node(&b, "box")), "binary 7.5 == ASCII 7.4");
    // centimetres: UnitScaleFactor 1 -> 0.01 m per unit
    let (c, rep, ic) = import_sample(&t, "cm.fbx", &Sample { unit_cm: 1.0, ..Default::default() });
    assert!((ic.unit_metres - 0.01).abs() < 1e-9);
    let (mn, mx) = bounds(&world_points(&c, node(&c, "box")));
    assert!((mx - mn - Vec3::new(0.04, 0.01, 0.02)).length() < 1e-6, "{mn} {mx}");
    assert!(rep.notes.iter().any(|n| n.contains("0.01 m per unit")), "{:?}", rep.notes);
}

#[test]
fn smoothing_groups_extras_and_report() {
    let t = Tmp::new("sg");
    let (s, rep, info) = import_sample(&t, "x.fbx", &Sample { normals: false, extras: true, ..Default::default() });
    assert_eq!((info.skins, info.animations, info.cameras, info.lights), (1, 1, 1, 1));
    let m = &s.meshes[s.nodes[node(&s, "box")].mesh.unwrap()];
    // every face its own group -> flat faces: each vertex normal is its face's axis
    let ns = m.normals.as_ref().unwrap();
    assert!(ns.iter().all(|n| n.iter().map(|v| v.abs()).fold(0.0, f32::max) > 0.999), "flat normals from smoothing groups");
    assert!(rep.notes.iter().any(|n| n.contains("smoothing groups")), "{:?}", rep.notes);
    let dropped: Vec<&str> = rep.dropped.iter().map(|d| d.what.as_str()).collect();
    for w in ["skins", "animations", "camera", "light"] {
        assert!(dropped.contains(&w), "{w} missing in {dropped:?}");
    }
    let text = rep.to_text();
    assert!(text.contains("Not imported"));
}

#[test]
fn refusals_in_plain_words() {
    let t = Tmp::new("bad");
    let good = upfit_import::fbx_fixture::binary(&upfit_import::fbx_fixture::sample(&Sample::default()), 7400);
    // truncated
    let p = t.join("trunc.fbx");
    std::fs::write(&p, &good[..good.len() / 2]).unwrap();
    let e = import_to_scene(&[p.clone()], &ImportOptions::default()).unwrap_err().to_string();
    assert!(e.contains("not a valid FBX file"), "{e}");
    assert!(probe(&p).refusal.is_some());
    // FBX 6
    let mut old = good.clone();
    old[23..27].copy_from_slice(&6100u32.to_le_bytes());
    let p6 = t.join("old.fbx");
    std::fs::write(&p6, &old).unwrap();
    let e = import_to_scene(&[p6.clone()], &ImportOptions::default()).unwrap_err().to_string();
    assert!(e.contains("too old") && e.contains("7.x"), "{e}");
    // corrupt compressed array
    let mut z = upfit_import::fbx_fixture::binary(&upfit_import::fbx_fixture::sample(&Sample::default()), 7500);
    let at = z.windows(8).position(|w| w == b"Vertices").unwrap() + 8 + 13;
    z[at + 4] ^= 0xFF;
    z[at + 5] ^= 0xFF;
    let pz = t.join("z.fbx");
    std::fs::write(&pz, &z).unwrap();
    assert!(import_to_scene(&[pz], &ImportOptions::default()).is_err());
    // text that is not FBX
    let pt = t.join("text.fbx");
    std::fs::write(&pt, "hello: world").unwrap();
    assert!(import_to_scene(&[pt], &ImportOptions::default()).is_err());
}

/// The same model as glTF (hand-written JSON, embedded buffer) imports to the same world-space
/// geometry as the FBX with the file's suggested options.
#[test]
fn gltf_and_fbx_of_the_same_model_agree() {
    let t = Tmp::new("same");
    let (f, _, _) = import_sample(&t, "m.fbx", &Sample::default());
    // build the glTF: cube (24 vertices, per face), plate (6 vertices, fan = convex? use ear result-independent area)
    let h = upfit_import::fbx_fixture::CUBE_HALF;
    let pts = upfit_import::fbx_fixture::cube_points();
    let mut pos: Vec<f32> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    for q in upfit_import::fbx_fixture::CUBE_QUADS {
        let b = (pos.len() / 3) as u32;
        for c in q {
            pos.extend([pts[c * 3] as f32, pts[c * 3 + 1] as f32, pts[c * 3 + 2] as f32]);
        }
        idx.extend([b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    let _ = h;
    // plate (L-shape) as 4 explicit triangles
    let pp = upfit_import::fbx_fixture::plate_points();
    let mut ppos: Vec<f32> = pp.iter().map(|v| *v as f32).collect();
    let pidx: Vec<u32> = vec![0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 5];
    let mut bin: Vec<u8> = Vec::new();
    let push = |bin: &mut Vec<u8>, b: &[u8]| {
        let off = bin.len();
        bin.extend_from_slice(b);
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        off
    };
    let f32b = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let u32b = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let o_pos = push(&mut bin, &f32b(&pos));
    let o_idx = push(&mut bin, &u32b(&idx));
    let o_ppos = push(&mut bin, &f32b(&ppos));
    let o_pidx = push(&mut bin, &u32b(&pidx));
    ppos.clear();
    let mm = |v: &[f32]| {
        let (mut a, mut b) = ([f32::MAX; 3], [f32::MIN; 3]);
        for c in v.chunks(3) {
            for k in 0..3 {
                a[k] = a[k].min(c[k]);
                b[k] = b[k].max(c[k]);
            }
        }
        (a, b)
    };
    let (cmin, cmax) = mm(&pos);
    let pf: Vec<f32> = pp.iter().map(|v| *v as f32).collect();
    let (pmin, pmax) = mm(&pf);
    let b64 = {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in bin.chunks(3) {
            let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            for k in 0..4 {
                s.push(if k <= c.len() { T[(v >> (18 - 6 * k) & 63) as usize] as char } else { '=' });
            }
        }
        s
    };
    let s45 = std::f32::consts::FRAC_1_SQRT_2;
    let json = serde_json::json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [
            {"name": "car", "children": [1]},
            {"name": "box", "mesh": 0, "translation": [0.0, 0.5, 0.0], "rotation": [0.0, s45, 0.0, s45], "children": [2]},
            {"name": "plate", "mesh": 1, "translation": [0.0, 1.0, 0.0]}
        ],
        "meshes": [
            {"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]},
            {"primitives": [{"attributes": {"POSITION": 2}, "indices": 3}]}
        ],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": pos.len() / 3, "type": "VEC3", "min": cmin, "max": cmax},
            {"bufferView": 1, "componentType": 5125, "count": idx.len(), "type": "SCALAR"},
            {"bufferView": 2, "componentType": 5126, "count": 6, "type": "VEC3", "min": pmin, "max": pmax},
            {"bufferView": 3, "componentType": 5125, "count": pidx.len(), "type": "SCALAR"}
        ],
        "bufferViews": [
            {"buffer": 0, "byteOffset": o_pos, "byteLength": pos.len() * 4},
            {"buffer": 0, "byteOffset": o_idx, "byteLength": idx.len() * 4},
            {"buffer": 0, "byteOffset": o_ppos, "byteLength": 6 * 12},
            {"buffer": 0, "byteOffset": o_pidx, "byteLength": pidx.len() * 4}
        ],
        "buffers": [{"byteLength": bin.len(), "uri": format!("data:application/octet-stream;base64,{b64}")}]
    });
    let gp = t.join("m.gltf");
    std::fs::write(&gp, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    let (g, _) = import_to_scene(&[gp], &ImportOptions::default()).unwrap();
    for name in ["box", "plate"] {
        let (a, b) = (node(&f, name), node(&g, name));
        let (fa, fb) = bounds(&world_points(&f, a));
        let (ga, gb) = bounds(&world_points(&g, b));
        assert!((fa - ga).length() < 1e-5 && (fb - gb).length() < 1e-5, "{name}: fbx {fa} {fb} vs gltf {ga} {gb}");
        let key = |v: &Vec3| [(v.x * 1e4).round() as i64, (v.y * 1e4).round() as i64, (v.z * 1e4).round() as i64];
        let mut pf: Vec<_> = world_points(&f, a).iter().map(key).collect();
        let mut pg: Vec<_> = world_points(&g, b).iter().map(key).collect();
        pf.sort();
        pf.dedup();
        pg.sort();
        pg.dedup();
        assert_eq!(pf, pg, "{name}: same corner positions");
        assert!((area(&f, a) - area(&g, b)).abs() < 1e-4, "{name}: same surface area");
        assert_eq!(f.meshes[f.nodes[a].mesh.unwrap()].triangle_count(), g.meshes[g.nodes[b].mesh.unwrap()].triangle_count());
        // faces point the same way: compare summed world-space triangle normals
        let sum = |s: &Scene, i: usize| {
            let w = world_points(s, i);
            s.meshes[s.nodes[i].mesh.unwrap()].indices.chunks_exact(3).map(|t| (w[t[1] as usize] - w[t[0] as usize]).cross(w[t[2] as usize] - w[t[0] as usize])).fold(Vec3::ZERO, |a, b| a + b)
        };
        assert!((sum(&f, a) - sum(&g, b)).length() < 1e-3, "{name}: winding agrees");
    }
}
