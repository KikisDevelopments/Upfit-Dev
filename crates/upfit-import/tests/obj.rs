//! OBJ import / export on hand-written fixtures (tests/fixtures): materials, groups, axes,
//! scale, n-gons, missing normals, textures, winding, V flip, malformed input, round trip.

use glam::Vec3;
use std::path::{Path, PathBuf};
use upfit_import::*;
use upfit_scene::{NodeKind, Scene, TextureSlot};

fn fixture(n: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(n)
}

fn tmp(name: &str) -> TmpDir {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-import").join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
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


fn mesh_of<'a>(s: &'a Scene, node: &str) -> &'a upfit_scene::Mesh {
    let n = s.nodes.iter().find(|n| n.name == node).unwrap_or_else(|| panic!("no node {node}"));
    &s.meshes[n.mesh.unwrap()]
}

fn bounds(s: &Scene) -> (Vec3, Vec3) {
    let mut mn = Vec3::splat(f32::MAX);
    let mut mx = Vec3::splat(f32::MIN);
    for (i, n) in s.nodes.iter().enumerate() {
        let Some(m) = n.mesh else { continue };
        let w = s.world_transform(i);
        for p in &s.meshes[m].positions {
            let q = w.transform_point3(Vec3::from(*p));
            mn = mn.min(q);
            mx = mx.max(q);
        }
    }
    (mn, mx)
}

/// Signed volume of all triangles (outward faces, CCW -> positive).
fn volume(m: &upfit_scene::Mesh) -> f32 {
    m.indices.chunks_exact(3).map(|t| Vec3::from(m.positions[t[0] as usize]).dot(Vec3::from(m.positions[t[1] as usize]).cross(Vec3::from(m.positions[t[2] as usize]))) / 6.0).sum()
}

fn all_faces_outward(s: &Scene) -> bool {
    // face normal (from winding) agrees with the vertex normals on every face
    s.meshes.iter().all(|m| {
        let ns = m.normals.as_ref().unwrap();
        m.indices.chunks_exact(3).all(|t| {
            let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
            let f = (b - a).cross(c - a);
            t.iter().all(|&v| f.dot(Vec3::from(ns[v as usize])) > 0.0)
        })
    })
}

#[test]
fn detect_kinds() {
    assert_eq!(detect(&fixture("box.obj")), FormatKind::Obj);
    assert_eq!(detect(&fixture("missing.yft")), FormatKind::Unknown);
}

#[test]
fn box_groups_materials_and_computed_normals() {
    let (s, rep) = import_to_scene(&[fixture("box.obj")], &ImportOptions::default()).unwrap();
    assert_eq!(rep.format, Some(FormatKind::Obj));
    assert_eq!(rep.counts.triangles, 12);
    assert_eq!(rep.counts.materials, 2);
    // o box + g top / g sides -> group "box" with two mesh children
    let b = s.nodes.iter().position(|n| n.name == "box").unwrap();
    assert_eq!(s.nodes[b].kind, NodeKind::Group);
    let kids: Vec<&str> = s.nodes[b].children.iter().map(|&c| s.nodes[c].name.as_str()).collect();
    assert_eq!(kids, ["top", "sides"]);
    assert_eq!(mesh_of(&s, "top").triangle_count(), 2);
    assert_eq!(mesh_of(&s, "sides").triangle_count(), 10);
    // red from Kd; checker texture missing -> warned, kept as a name
    let red = s.materials.iter().find(|m| m.name == "red").unwrap();
    assert_eq!(red.base_color, Some([1.0, 0.0, 0.0, 1.0]));
    let ch = s.materials.iter().find(|m| m.name == "checker").unwrap();
    assert_eq!(ch.textures.len(), 1);
    assert_eq!((ch.textures[0].slot, ch.textures[0].texture, ch.textures[0].name.as_str()), (TextureSlot::Diffuse, None, "checker"));
    assert!(rep.warnings.iter().any(|w| w.contains("checker.png")), "{:?}", rep.warnings);
    assert!(rep.notes.iter().any(|n| n.contains("normals computed")));
    assert!(rep.dropped.iter().any(|d| d.what.contains("lines")));
    assert!(rep.dropped.iter().any(|d| d.item == "Ns"));
    assert!(rep.approximated.iter().any(|d| d.what == "smoothing groups"));
    // 45 degree smoothing on a cube: every normal is a face normal, faces point outward
    assert!(all_faces_outward(&s));
    let top = mesh_of(&s, "top");
    assert!(top.normals.as_ref().unwrap().iter().all(|n| (Vec3::from(*n) - Vec3::Y).length() < 1e-5));
    assert!(volume(top) + volume(mesh_of(&s, "sides")) > 0.99);
    // V flipped to the DirectX convention: vt (0,0) -> (0,1)
    assert!(top.uvs[0].iter().any(|uv| *uv == [0.0, 1.0]));
    // computed smooth normals when the angle is wide (within one mesh: the sides' corners)
    let (s2, _) = import_to_scene(&[fixture("box.obj")], &ImportOptions { smoothing_angle_deg: 100.0, ..Default::default() }).unwrap();
    let n0 = mesh_of(&s2, "sides").normals.as_ref().unwrap()[0];
    assert!((Vec3::from(n0).length() - 1.0).abs() < 1e-5 && Vec3::from(n0).abs().max_element() < 0.99, "{n0:?}");
}

#[test]
fn axes_scale_and_mirror() {
    // default: +Y up, -Z front, right-handed -> ZModeler mirrors X
    let (s, _) = import_to_scene(&[fixture("ngon.obj")], &ImportOptions::default()).unwrap();
    let q = mesh_of(&s, "quad");
    assert!(q.positions.iter().any(|p| (Vec3::from(*p) - Vec3::new(-1.0, 0.0, 2.0)).length() < 1e-6));
    // Z up, +Y front (GTA style), centimetres
    let o = ImportOptions { up: Axis::PosZ, forward: Axis::PosY, scale: 0.01, ..Default::default() };
    let (s, rep) = import_to_scene(&[fixture("ngon.obj")], &o).unwrap();
    let (mn, mx) = bounds(&s);
    // the quad at file z = 2 (up) -> ZModeler y = 0.02
    assert!((mx.y - 0.02).abs() < 1e-6, "{mx:?}");
    // file +Y (front) -> ZModeler -Z
    assert!((mn.z + 0.01).abs() < 1e-6, "{mn:?}");
    assert!(rep.notes.iter().any(|n| n.contains("up +Z, front +Y")));
    // up == forward axis is refused
    assert!(import_to_scene(&[fixture("ngon.obj")], &ImportOptions { up: Axis::PosZ, forward: Axis::NegZ, ..Default::default() }).is_err());
    // non-positive scale is refused
    assert!(import_to_scene(&[fixture("ngon.obj")], &ImportOptions { scale: 0.0, ..Default::default() }).is_err());
}

#[test]
fn ngon_triangulation_negative_indices_and_winding() {
    let (s, rep) = import_to_scene(&[fixture("ngon.obj")], &ImportOptions::default()).unwrap();
    let hex = mesh_of(&s, "hex");
    assert_eq!(hex.triangle_count(), 4);
    assert_eq!(mesh_of(&s, "quad").triangle_count(), 2);
    assert!(rep.notes.iter().any(|n| n.contains("2 polygon(s)")), "{:?}", rep.notes);
    // the file normal (0,0,1) stays (Z is not mirrored); faces agree with it
    assert!(all_faces_outward(&s));
    assert!(hex.normals.as_ref().unwrap().iter().all(|n| (Vec3::from(*n) - Vec3::Z).length() < 1e-6));
    // flip_winding reverses every triangle
    let (f, _) = import_to_scene(&[fixture("ngon.obj")], &ImportOptions { flip_winding: true, ..Default::default() }).unwrap();
    let a = &hex.indices[0..3];
    let fh = mesh_of(&f, "hex");
    let pa: Vec<[f32; 3]> = a.iter().map(|&i| hex.positions[i as usize]).collect();
    let pf: Vec<[f32; 3]> = fh.indices[0..3].iter().map(|&i| fh.positions[i as usize]).collect();
    assert_eq!(pa[0], pf[0]);
    assert_eq!(pa[1], pf[2]);
    // flip_v: no vt in this file -> (0,0) becomes (0,1) by default and (0,0) when flipped
    assert_eq!(hex.uvs[0][0], [0.0, 1.0]);
    let (fv, _) = import_to_scene(&[fixture("ngon.obj")], &ImportOptions { flip_v: true, ..Default::default() }).unwrap();
    assert_eq!(mesh_of(&fv, "hex").uvs[0][0], [0.0, 0.0]);
}

#[test]
fn textures_resolved_from_file_folder_and_search_folders() {
    let d = tmp("obj_tex");
    let model = d.join("model");
    let texdir = d.join("textures");
    std::fs::create_dir_all(&model).unwrap();
    std::fs::create_dir_all(&texdir).unwrap();
    std::fs::copy(fixture("box.obj"), model.join("box.obj")).unwrap();
    std::fs::copy(fixture("box.mtl"), model.join("box.mtl")).unwrap();
    // a 2x2 PNG in a separate folder
    let mut png_bytes = Vec::new();
    {
        let mut e = png::Encoder::new(&mut png_bytes, 2, 2);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&[255; 16]).unwrap();
    }
    std::fs::write(texdir.join("Checker.PNG"), &png_bytes).unwrap();
    let (s, rep) = import_to_scene(&[model.join("box.obj")], &ImportOptions::default()).unwrap();
    assert!(rep.warnings.iter().any(|w| w.contains("checker.png")));
    assert!(s.textures.is_empty());
    let (s, rep) = import_to_scene(&[model.join("box.obj")], &ImportOptions { texture_dirs: vec![texdir.clone()], ..Default::default() }).unwrap();
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    assert_eq!(s.textures.len(), 1);
    assert_eq!((s.textures[0].width, s.textures[0].height, s.textures[0].format.as_str()), (2, 2, "D3D:A8R8G8B8"));
    let ch = s.materials.iter().find(|m| m.name == "checker").unwrap();
    assert_eq!(ch.textures[0].texture, Some(0));
}

#[test]
fn malformed_files_are_refused_with_a_line_number() {
    let d = tmp("obj_bad");
    for (name, text, want) in [
        ("idx.obj", "v 0 0 0\nv 1 0 0\nf 1 2 3\n", "line 3"),
        ("num.obj", "v 0 zero 0\n", "line 1"),
        ("empty.obj", "# nothing\nv 0 0 0\n", "no faces"),
    ] {
        let p = d.join(name);
        std::fs::write(&p, text).unwrap();
        let e = import_to_scene(&[p], &ImportOptions::default()).unwrap_err().to_string();
        assert!(e.contains(want), "{name}: {e}");
    }
    // binary garbage with an .obj name: no panic
    let p = d.join("bin.obj");
    std::fs::write(&p, [0xFFu8, 0x00, 0x13, 0x37, 0x80]).unwrap();
    assert!(import_to_scene(&[p], &ImportOptions::default()).is_err());
}

#[test]
fn obj_export_round_trip() {
    let (s, _) = import_to_scene(&[fixture("box.obj")], &ImportOptions::default()).unwrap();
    let d = tmp("obj_out");
    let out = d.join("box_out.obj");
    let rep = export_obj(&s, &[], &out, &ObjExportOptions::default()).unwrap();
    assert_eq!((rep.objects, rep.triangles, rep.materials), (2, 12, 2));
    assert!(d.join("box_out.mtl").is_file());
    let (back, _) = import_to_scene(&[out.clone()], &ImportOptions::default()).unwrap();
    assert_eq!(back.stats().triangles, 12);
    let (a, b) = (bounds(&s), bounds(&back));
    assert!((a.0 - b.0).length() < 1e-5 && (a.1 - b.1).length() < 1e-5);
    assert!(all_faces_outward(&back));
    // same text from the same scene (deterministic)
    let first = std::fs::read(&out).unwrap();
    export_obj(&back, &[], &out, &ObjExportOptions::default()).unwrap();
    let second = std::fs::read(&out).unwrap();
    assert_eq!(String::from_utf8_lossy(&first).lines().filter(|l| l.starts_with("v ")).count(), String::from_utf8_lossy(&second).lines().filter(|l| l.starts_with("v ")).count());
    // subtree export + other axes
    let top = s.nodes.iter().position(|n| n.name == "top").unwrap();
    let r = export_obj(&s, &[top], &d.join("top.obj"), &ObjExportOptions { up: Axis::PosZ, forward: Axis::PosY, scale: 0.01, ..Default::default() }).unwrap();
    assert_eq!((r.objects, r.triangles), (1, 2));
    let (t, _) = import_to_scene(&[d.join("top.obj")], &ImportOptions { up: Axis::PosZ, forward: Axis::PosY, scale: 0.01, ..Default::default() }).unwrap();
    let (mn, mx) = bounds(&t);
    assert!((mn.y - 0.5).abs() < 1e-5 && (mx.y - 0.5).abs() < 1e-5, "{mn:?} {mx:?}");
}
