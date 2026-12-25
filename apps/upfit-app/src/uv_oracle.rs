//! The UV editor measured against the 3D viewport (the oracle).
//!
//! The renderer decides, for every face, which texture it samples (`Material::diffuse` of the
//! draw the face is in) and at which UV (`Vertex::uv`, repeat wrap). The UV editor is right when
//! the point of its background under a face is the same texel of the same texture.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{Pos2, Rect};
use upfit_mesh::uv::{self as core, UvTopology};

use crate::scene::{LodFilter, Scene};
use crate::uv_editor::{Bg, View2D};
use crate::uv_mats;

/// What the renderer samples for each document face of `node`: (material, texture, centroid UV).
pub fn rendered_faces(s: &Scene, node: usize) -> BTreeMap<u32, (usize, Option<usize>, [f32; 2])> {
    let mut out = BTreeMap::new();
    for &di in &s.nodes[node].draws {
        let d = &s.draws[di];
        for t in d.first_index / 3..(d.first_index + d.index_count) / 3 {
            let uv = [0, 1, 2].map(|k| s.vertices[s.indices[t as usize * 3 + k] as usize].uv);
            let c = [(uv[0][0] + uv[1][0] + uv[2][0]) / 3.0, (uv[0][1] + uv[1][1] + uv[2][1]) / 3.0];
            out.insert(s.tri_face[t as usize], (d.material, s.materials[d.material].diffuse, c));
        }
    }
    out
}

/// The background rule of the UV editor in older versions (kept for the before / after numbers):
/// every texture any material of the part reads on the channel, placeholders last, diffuse /
/// livery first, then the biggest; looked up by NAME.
fn old_backgrounds(s: &Scene, node: usize, channel: u8) -> Vec<(usize, String)> {
    let d = s.doc.as_ref().unwrap();
    let mut out: Vec<(usize, String)> = Vec::new();
    for ch in core::node_channels(d, node).unwrap_or_default().iter().filter(|c| c.channel == channel) {
        for u in &ch.uses {
            let Some(t) = &u.texture else { continue };
            let key = crate::scene::tex_key(t);
            if let Some(ti) = s.textures.iter().position(|x| crate::scene::tex_key(&x.name) == key) {
                if !out.iter().any(|(i, _)| *i == ti) {
                    out.push((ti, format!("{} ({})", s.textures[ti].name, u.role.label())));
                }
            }
        }
    }
    out.sort_by_key(|(ti, label)| {
        let px = s.textures[*ti].width as u64 * s.textures[*ti].height as u64;
        let rank = if label.contains("(Diffuse)") || label.contains("(Livery)") { 0 } else { 1 };
        (px <= 64, rank, std::cmp::Reverse(px))
    });
    out
}

fn sample() -> Option<Scene> {
    crate::samples::file("car.z3d").map(|p| crate::scene::load_z3d(&p, false, &|_, _| {}).unwrap())
}

fn l0_parts(s: &Scene) -> Vec<usize> {
    (0..s.nodes.len()).filter(|&n| !s.nodes[n].draws.is_empty() && LodFilter::L(0).shows(s.nodes[n].eff_lod)).collect()
}

const R: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(800.0, 600.0) };

/// What the editor shows by default for each material of `node` on channel 1, checked face by
/// face with the canvas centred on the face (no tolerance from zooming out). Returns (faces
/// checked, disagreements).
fn check_part(s: &Scene, node: usize) -> (usize, usize) {
    let t = UvTopology::build(s.doc.as_ref().unwrap(), node, 0).unwrap();
    let r = uv_mats::rendered_faces(s, node);
    let (mut n, mut bad) = (0, 0);
    for m in uv_mats::part_materials(s, &[node]) {
        let bg = uv_mats::default_background(s, m.material, 0).bg;
        let faces = uv_mats::faces_of(s, node, m.material);
        assert_eq!(faces.len(), m.faces, "{}", m.name);
        for f in faces {
            let (tex, want) = r[&f];
            let e = t.faces[f as usize].map(|u| t.uv[u as usize]);
            let at = [(e[0][0] + e[1][0] + e[2][0]) / 3.0, (e[0][1] + e[1][1] + e[2][1]) / 3.0];
            let v = View2D { center: at, zoom: 400.0, fitted: true };
            n += 1;
            bad += !uv_mats::on_texel(s, tex, want, at, bg, true, &v, R) as usize;
        }
    }
    (n, bad)
}

/// 8 x 8 picture, every pixel different: red = column, green = row, blue = `blue`.
fn picture(name: &str, blue: u8) -> upfit_scene::Texture {
    let mut dds = b"DDS ".to_vec();
    let mut h = [0u32; 31];
    (h[0], h[1], h[2], h[3], h[4]) = (124, 0x100F, 8, 8, 32);
    // pixel format: size, RGB + alpha, no fourcc, 32 bits, masks R G B A
    h[18..26].copy_from_slice(&[32, 0x41, 0, 32, 0x00FF_0000, 0xFF00, 0xFF, 0xFF00_0000]);
    h[26] = 0x1000;
    dds.extend(h.iter().flat_map(|x| x.to_le_bytes()));
    for y in 0..8u8 {
        for x in 0..8u8 {
            dds.extend([blue, y * 30, x * 30, 255]);
        }
    }
    upfit_scene::Texture { name: name.into(), dds: Some(dds), width: 8, height: 8, mip_levels: 1, format: "D3D:A8R8G8B8".into(), dictionary: String::new(), source_id: None }
}

/// One part, four triangles: 0 = lamp inside the square, 1 = lamp outside it (U 3.x, V -1.x),
/// 2 and 3 = paint with its livery on channel 2.
fn hand_made() -> Scene {
    use upfit_scene::{Material, Mesh, Node, NodeKind, SubMesh, TextureRef, TextureSlot};
    let mut d = upfit_scene::Scene { textures: vec![picture("paint", 10), picture("lamp", 100), picture("livery", 200)], ..Default::default() };
    let tex = |slot, texture: usize, name: &str| TextureRef { slot, texture: Some(texture), name: name.into() };
    let mut lamp = Material::named("lamp mat");
    lamp.shader = Some("vehicle_mesh".into());
    lamp.textures = vec![tex(TextureSlot::Diffuse, 1, "lamp")];
    let mut paint = Material::named("paint mat");
    paint.shader = Some("vehicle_paint3".into());
    paint.textures = vec![tex(TextureSlot::Diffuse, 0, "paint"), tex(TextureSlot::Diffuse2, 2, "livery")];
    let mut plain = Material::named("no picture");
    plain.shader = Some("vehicle_mesh".into());
    let mut plate = Material::named("plate");
    plate.shader = Some("vehicle_licenseplate".into());
    plate.textures = vec![tex(TextureSlot::Diffuse, 1, "lamp")];
    d.materials = vec![lamp, paint, plain, plate];
    let tri = |u: f32, v: f32| [[u, v], [u + 0.09, v], [u, v + 0.09]];
    let uv0 = [tri(0.15, 0.65), tri(3.4, -1.85), tri(0.4, 0.15), tri(0.65, 0.4)].concat();
    let uv1 = [tri(0.0, 0.0), tri(0.0, 0.0), tri(0.65, 0.9), tri(0.15, 0.28)].concat();
    d.meshes = vec![Mesh {
        name: "m".into(),
        positions: (0..12).map(|i| [i as f32, (i % 3) as f32, (i % 2) as f32]).collect(),
        uvs: vec![uv0, uv1],
        indices: (0..12).collect(),
        submeshes: vec![SubMesh { material: 0, start: 0, count: 6 }, SubMesh { material: 1, start: 6, count: 6 }],
        ..Default::default()
    }];
    let mut n = Node::new("part", NodeKind::Mesh);
    n.mesh = Some(0);
    d.add_node(n, None);
    crate::scene::from_scene(std::path::Path::new("hand.z3d"), d, false, &mut vec![], &|_, _| {}).unwrap()
}

/// Pixel at a wrapped UV of a document texture, decoded the way the editor's background is.
fn pixel(s: &Scene, t: usize, uv: [f32; 2]) -> [u8; 4] {
    let (w, h, px) = crate::uv_editor::decode_background(&s.doc.as_ref().unwrap().textures[t]).unwrap();
    let k = |x: f32, n: u32| ((x.rem_euclid(1.0) * n as f32) as u32).min(n - 1);
    let o = ((k(uv[1], h) * w + k(uv[0], w)) * 4) as usize;
    px[o..o + 4].try_into().unwrap()
}

#[test]
fn every_material_lies_on_the_texels_the_3d_view_samples() {
    let s = hand_made();
    let mats = uv_mats::part_materials(&s, &[0]);
    assert_eq!(mats.iter().map(|m| (m.name.as_str(), m.faces)).collect::<Vec<_>>(), [("lamp mat", 2), ("paint mat", 2)]);
    assert_eq!(uv_mats::default_background(&s, 0, 0).bg, Bg::Texture(1));
    assert_eq!(uv_mats::default_background(&s, 1, 0).bg, Bg::Texture(0));
    assert_eq!(check_part(&s, 0), (4, 0));
    // colours, spelled out: the lamp's first face is on column 1, row 5 of "lamp"; its second
    // face, 3 tiles right and 2 up, on column 3, row 1
    let r = uv_mats::rendered_faces(&s, 0);
    assert_eq!(pixel(&s, r[&0].0.unwrap(), r[&0].1), [30, 150, 100, 255]);
    assert_eq!(pixel(&s, r[&1].0.unwrap(), r[&1].1), [90, 30, 100, 255]);
}

#[test]
fn oracle_sees_each_kind_of_mistake() {
    let s = hand_made();
    let t = UvTopology::build(s.doc.as_ref().unwrap(), 0, 0).unwrap();
    let v = View2D { center: [0.5, 0.5], zoom: 100.0, fitted: true };
    let lamp = uv_mats::faces_of(&s, 0, 0);
    let run = |t: &UvTopology, shown: Option<&BTreeSet<u32>>, bg, repeat| uv_mats::oracle(&s, 0, t, shown, bg, repeat, &v, R);
    assert_eq!(run(&t, Some(&lamp), Bg::Texture(1), true), (2, 0));
    assert_eq!(run(&t, Some(&lamp), Bg::Texture(0), true), (2, 2), "another material's sheet");
    assert_eq!(run(&t, None, Bg::Texture(1), true), (4, 2), "all materials over one sheet");
    assert_eq!(run(&t, Some(&lamp), Bg::Texture(1), false), (2, 1), "nothing drawn outside the square");
    let mut flipped = UvTopology::build(s.doc.as_ref().unwrap(), 0, 0).unwrap();
    flipped.uv.iter_mut().for_each(|p| p[1] = 1.0 - p[1]);
    assert_eq!(run(&flipped, Some(&lamp), Bg::Texture(1), true), (2, 2), "V upside down");
    let other = UvTopology::build(s.doc.as_ref().unwrap(), 0, 1).unwrap();
    assert_eq!(run(&other, Some(&lamp), Bg::Texture(1), true), (2, 2), "the other channel");
    assert_eq!(uv_mats::island_counts(&t, Some(&lamp)), (2, 1));
}

#[test]
fn channel_changes_the_background_and_no_picture_shows_the_checker() {
    let s = hand_made();
    // the livery is on channel 2, and only there
    assert_eq!(uv_mats::default_background(&s, 1, 1).bg, Bg::Texture(2));
    assert!(uv_mats::candidates(&s, 1, 0).iter().all(|c| c.texture != Some(2)));
    let t = UvTopology::build(s.doc.as_ref().unwrap(), 0, 1).unwrap();
    let c = t.faces[2].map(|u| t.uv[u as usize]);
    let c = [(c[0][0] + c[1][0] + c[2][0]) / 3.0, (c[0][1] + c[1][1] + c[2][1]) / 3.0];
    assert_eq!(pixel(&s, 2, c), [150, 210, 200, 255], "column 5, row 7 of the livery");
    assert_eq!(uv_mats::default_background(&s, 3, 0).bg, Bg::Texture(1), "a licence plate shows its picture");
    let none = uv_mats::default_background(&s, 2, 0);
    assert_eq!(none.bg, Bg::Checker);
    assert!(none.note.is_some());
}

/// Every material of every L0 part of the sample car (skipped when the sample is not there).
#[test]
fn sample_car_every_material_of_every_part() {
    let Some(s) = sample() else { return };
    let (mut n, mut bad, mut wrong) = (0, 0, vec![]);
    for p in l0_parts(&s) {
        let (a, b) = check_part(&s, p);
        n += a;
        bad += b;
        if b > 0 {
            wrong.push(format!("{} {b} of {a}", s.nodes[p].name));
        }
    }
    println!("{n} faces, {bad} disagree {wrong:?}");
    assert_eq!((n, bad), (185_795, 0), "{wrong:?}");
}

fn outside(c: [f32; 2]) -> bool {
    c.iter().any(|x| !(0.0..=1.0).contains(x))
}

/// Prints the measurement (run with `--ignored --nocapture`).
/// `UV100_PARTS=a,b` = full per-material dump of these parts (else one line per L0 part).
#[test]
#[ignore]
fn measure() {
    let Some(s) = sample() else { return };
    let d = s.doc.as_ref().unwrap();
    // names shared by several textures (identity mix-ups by name)
    let mut names: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, t) in s.textures.iter().enumerate() {
        names.entry(crate::scene::tex_key(&t.name)).or_default().push(i);
    }
    println!("textures {} | duplicate names {:?}", s.textures.len(), names.iter().filter(|x| x.1.len() > 1).collect::<Vec<_>>());
    let want: Vec<String> = std::env::var("UV100_PARTS").unwrap_or_default().split(',').filter(|x| !x.is_empty()).map(str::to_string).collect();
    let (mut all_f, mut all_bad, mut all_span) = (0usize, 0usize, 0usize);
    for n in l0_parts(&s) {
        let name = &s.nodes[n].name;
        let Ok(t) = UvTopology::build(d, n, 0) else {
            println!("{name}: no channel 0");
            continue;
        };
        let r = rendered_faces(&s, n);
        let bgs = old_backgrounds(&s, n, 0);
        let bg = bgs.first().map(|b| b.0);
        let mats: BTreeSet<usize> = r.values().map(|x| x.0).collect();
        let sheets: BTreeSet<Option<usize>> = r.values().map(|x| x.1).collect();
        let (mut wrong_sheet, mut wrong_pos, mut off_square) = (0usize, 0usize, 0usize);
        for (f, (_, tex, c)) in &r {
            let e = t.faces[*f as usize].map(|u| t.uv[u as usize]);
            let ec = [(e[0][0] + e[1][0] + e[2][0]) / 3.0, (e[0][1] + e[1][1] + e[2][1]) / 3.0];
            wrong_pos += ((ec[0] - c[0]).abs() > 1e-4 || (ec[1] - c[1]).abs() > 1e-4) as usize;
            wrong_sheet += (*tex != bg) as usize;
            off_square += outside(ec) as usize;
        }
        let bad = r.iter().filter(|(_, x)| x.1 != bg || outside(x.2)).count();
        let span = t.islands.iter().filter(|i| i.faces.iter().filter_map(|f| r.get(f)).map(|x| x.0).collect::<BTreeSet<_>>().len() > 1).count();
        all_f += r.len();
        all_bad += bad;
        all_span += span;
        println!(
            "PART {n} {name} | faces {} | materials {} | sheets {} | islands {} (spanning materials {span}) | old background {} | wrong sheet {wrong_sheet} | wrong uv {wrong_pos} | centroid outside square {off_square} | disagree {bad}",
            r.len(),
            mats.len(),
            sheets.len(),
            t.islands.len(),
            bg.map(|b| s.textures[b].name.clone()).unwrap_or("-".into())
        );
        if !want.iter().any(|w| w == name) {
            continue;
        }
        println!("  old menu: {:?}", bgs.iter().map(|b| format!("{} {}x{}", b.1, s.textures[b.0].width, s.textures[b.0].height)).collect::<Vec<_>>());
        for mi in mats {
            let m = &d.materials[mi];
            let fs: Vec<u32> = r.iter().filter(|x| x.1 .0 == mi).map(|x| *x.0).collect();
            let isl: BTreeSet<u32> = fs.iter().map(|&f| t.island_of_face[f as usize]).collect();
            println!("  MATERIAL {mi} {:?} shader {:?} faces {} islands {} | edited block {} | rendered with {:?}", m.name, m.shader, fs.len(), isl.len(), m.shader_params.is_some(), s.materials[mi].diffuse.map(|t| &s.textures[t].name));
            if let Some(sh) = m.shader.as_deref().and_then(core::shader_uv) {
                for (smp, ch, role) in &sh.samplers {
                    if matches!(role, core::UvRole::Damage | core::UvRole::Snow) {
                        continue;
                    }
                    let u = core::node_channels(d, n).unwrap_or_default().iter().flat_map(|c| c.uses.clone()).find(|u| u.material == mi && u.sampler == *smp);
                    let tex = u.and_then(|u| u.texture);
                    let ti = tex.as_ref().and_then(|t| names.get(&crate::scene::tex_key(t))).map(|v| v[0]);
                    println!("    {smp} ({}) UV{ch} = {} {}", role.label(), tex.unwrap_or("(none)".into()), ti.map(|t| format!("{}x{}", s.textures[t].width, s.textures[t].height)).unwrap_or("not in file".into()));
                }
            }
            let mesh = &d.meshes[d.nodes[n].mesh.unwrap()];
            for (c, uvs) in mesh.uvs.iter().enumerate() {
                let (mut lo, mut hi, mut out, mut neg, mut tot) = ([f32::MAX; 2], [f32::MIN; 2], 0, 0, 0);
                for &f in &fs {
                    for k in 0..3 {
                        let uv = uvs[mesh.indices[f as usize * 3 + k] as usize];
                        tot += 1;
                        out += uv.iter().any(|x| !(-1e-4..=1.0001).contains(x)) as usize;
                        neg += uv.iter().any(|x| *x < -1e-4) as usize;
                        for a in 0..2 {
                            lo[a] = lo[a].min(uv[a]);
                            hi[a] = hi[a].max(uv[a]);
                        }
                    }
                }
                println!("    UV{c}: U {:.3}..{:.3} V {:.3}..{:.3} | corners outside 0..1 {:.1} % | negative {:.1} %", lo[0], hi[0], lo[1], hi[1], 100.0 * out as f32 / tot as f32, 100.0 * neg as f32 / tot as f32);
            }
        }
    }
    println!("TOTAL faces {all_f} | disagree {all_bad} ({:.1} %) | islands spanning materials {all_span}", 100.0 * all_bad as f32 / all_f as f32);
}

// ---------------------------------------------------------------- the livery channel

/// A material with a livery sheet opens on the livery's channel over that sheet; the marker is the
/// sheet's own pixels (every one has another colour). The others stay on channel 1.
#[test]
fn a_material_with_a_livery_opens_on_it() {
    let s = hand_made();
    assert_eq!([0, 1, 2, 3].map(|m| uv_mats::default_channel(&s, m, &[0])), [0, 1, 0, 0]);
    assert_eq!(uv_mats::default_background(&s, 1, 1), uv_mats::Background { bg: Bg::Texture(2), note: None });
    let t = UvTopology::build(s.doc.as_ref().unwrap(), 0, 1).unwrap();
    let c = |c: [[f32; 2]; 3]| [0, 1].map(|k| (c[0][k] + c[1][k] + c[2][k]) / 3.0);
    let faces = uv_mats::faces_of(&s, 0, 1).into_iter().map(|f| t.faces[f as usize].map(|u| t.uv[u as usize]));
    let marks: Vec<[u8; 4]> = faces.map(|x| pixel(&s, 2, c(x))).collect();
    assert_eq!(marks, [[150, 210, 200, 255], [30, 60, 200, 255]], "column 5 row 7, column 1 row 2");
    // the part opens on the paint although the lamp comes first in the list
    assert_eq!(uv_mats::part_materials(&s, &[0])[0].material, 0);
    assert_eq!(uv_mats::default_material(&s, &[0]), Some(1));
    // what the 3D livery preview samples is the same place
    let v = |k: usize| s.vertices[s.indices[k] as usize].uv2;
    assert_eq!(pixel(&s, 2, c([v(6), v(7), v(8)])), marks[0]);

    // a mesh without the livery's channel, a flat livery, a livery without pixels: channel 1
    let again = |f: &dyn Fn(&mut upfit_scene::Scene)| {
        let mut d = hand_made().doc.unwrap();
        f(&mut d);
        uv_mats::default_channel(&crate::scene::from_scene(std::path::Path::new("hand.z3d"), d, false, &mut vec![], &|_, _| {}).unwrap(), 1, &[0])
    };
    assert_eq!(again(&|d| d.meshes[0].uvs.truncate(1)), 0);
    assert_eq!(again(&|d| (d.textures[2].width, d.textures[2].height) = (4, 4)), 0);
    assert_eq!(again(&|d| d.textures[2].dds = None), 0);
}

/// The background menu: the livery is listed on both channels, the vehicle's other sheets too,
/// and only for a material with a livery.
#[test]
fn the_menu_offers_every_livery_sheet() {
    let mut d = hand_made().doc.unwrap();
    d.textures[2].name = "car_sign_1.png".into();
    d.textures.extend([picture("car_sign_3.png", 60), picture("car_sign_2.png", 50), picture("signal", 40)]);
    d.materials[1].textures[1].name = "car_sign_1.png".into();
    let s = crate::scene::from_scene(std::path::Path::new("hand.z3d"), d, false, &mut vec![], &|_, _| {}).unwrap();
    let list = |m, c| uv_mats::sheets(&s, m, c).into_iter().map(|x| (x.label, x.texture, x.channel)).collect::<Vec<_>>();
    let row = |l: &str, t, c| (l.to_string(), t, c);
    let two = list(1, 1);
    for x in [row("car_sign_1.png (Livery)", 2, 1), row("car_sign_2.png (Livery 2)", 4, 1), row("car_sign_3.png (Livery 3)", 3, 1), row("paint (Diffuse, channel 1)", 0, 0)] {
        assert_eq!(two.iter().filter(|y| **y == x).count(), 1, "{x:?} in {two:?}");
    }
    assert_eq!(two[0].1, 2);
    let one = list(1, 0);
    assert_eq!(one[0], row("paint (Diffuse)", 0, 0));
    for x in [row("car_sign_1.png (Livery, channel 2)", 2, 1), row("car_sign_2.png (Livery 2, channel 2)", 4, 1)] {
        assert_eq!(one.iter().filter(|y| **y == x).count(), 1, "{x:?} in {one:?}");
    }
    assert!(list(0, 0).iter().all(|x| !x.0.contains("sign")), "no livery sampler, no livery sheets");
}

/// Channel 2 has no 3D oracle, so ask the sheet: its panels are drawn, the space between them is
/// black. Share of the paint's UV area on (or 3 of 2048 pixels beside) a drawn pixel, against the
/// same faces on the wrong channel and upside down.
#[test]
fn sample_car_paint_lies_on_the_template() {
    let Some(s) = sample() else { return };
    let m = (0..s.doc_materials).find(|&m| uv_mats::livery(&s, m).is_some()).unwrap();
    let l = uv_mats::livery(&s, m).unwrap();
    assert_eq!((s.materials[m].name.as_str(), l.name.as_deref(), l.channel), ("vehicle_generic_smallspecmap [PAINT:1]", Some(format!("{}_sign_1.png", crate::samples::name("car.prefix")).as_str()), 1));
    let (w, h, px) = crate::uv_editor::decode_background(&s.doc.as_ref().unwrap().textures[l.texture.unwrap()]).unwrap();
    let drawn = |x: i64, y: i64| {
        let o = ((y.rem_euclid(h as i64) * w as i64 + x.rem_euclid(w as i64)) * 4) as usize;
        px[o..o + 3].iter().any(|&c| c > 24)
    };
    // the panels carry thin black mesh lines: 3 pixels beside a drawn one still counts
    let near = |u: f32, v: f32| {
        let (x, y) = ((u * w as f32) as i64, (v * h as f32) as i64);
        (-3..=3).any(|j| (-3..=3).any(|i| drawn(x + i, y + j)))
    };
    let share = |p: usize, channel: u8, flip: bool| -> (f64, f64) {
        let t = UvTopology::build(s.doc.as_ref().unwrap(), p, channel).unwrap();
        let (mut on, mut all) = (0.0, 0.0);
        for f in uv_mats::faces_of(&s, p, m) {
            let c = t.faces[f as usize].map(|u| t.uv[u as usize]).map(|q| if flip { [q[0], 1.0 - q[1]] } else { q });
            let area = t.face_area_uv(f).abs() as f64 / 16.0;
            for (i, j) in (0..4).flat_map(|i| (0..4).map(move |j| (i, j))) {
                let (mut a, mut b) = ((i as f32 + 0.5) / 4.0, (j as f32 + 0.5) / 4.0);
                if a + b > 1.0 {
                    (a, b) = (1.0 - a, 1.0 - b);
                }
                let q = [0, 1].map(|k| c[0][k] + (c[1][k] - c[0][k]) * a + (c[2][k] - c[0][k]) * b);
                all += area;
                on += if near(q[0], q[1]) { area } else { 0.0 };
            }
        }
        (on, all)
    };
    let mut sum = [(0.0, 0.0); 3];
    for p in l0_parts(&s).into_iter().filter(|&p| !uv_mats::faces_of(&s, p, m).is_empty()) {
        assert_eq!(uv_mats::default_channel(&s, m, &[p]), 1, "{}", s.nodes[p].name);
        let r = [share(p, 1, false), share(p, 0, false), share(p, 1, true)];
        println!("{}: {}", s.nodes[p].name, r.map(|(a, b)| format!("{:.1} %", 100.0 * a / b)).join(" | "));
        for (t, x) in sum.iter_mut().zip(r) {
            *t = (t.0 + x.0, t.1 + x.1);
        }
    }
    let [two, one, flipped] = sum.map(|(a, b)| a / b);
    println!("all: channel 2 {:.1} %, channel 1 {:.1} %, upside down {:.1} %", two * 100.0, one * 100.0, flipped * 100.0);
    assert!(two > 0.95 && two > one + 0.1 && two > flipped + 0.1, "{two} {one} {flipped}");
}
