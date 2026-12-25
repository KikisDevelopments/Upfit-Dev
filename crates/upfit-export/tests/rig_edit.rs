//! Bones & rig: the exporter honours an edited rig.
//!
//! * `edited_rig_reaches_the_yft`: on the sample car, through the scene edit API (undo stack):
//!   add a `siren1` dummy at a chosen position, reparent `exhaust_2` under `bumper_r` (world kept),
//!   override `misc_a`'s flags, give `misc_b` a custom tag, rename `dashglow`; export, read both
//!   .yft back with upfit-rage and assert each bone's tag / parent / model-space position /
//!   flags; validator 0 errors; undo everything -> byte-identical export.
//! * `add_missing_then_export`: "Add missing" on the sample car creates the missing required
//!   bones at their suggested places; the export carries them under the palette parents.
//! * `findings_sample_car`: the live Rig findings for the user's car (printed for the report).
//!
//! Uses the private samples in samples/ (gitignored): skips when absent.

use std::path::{Path, PathBuf};

use glam::{Quat, Vec3};
use upfit_export::rig::{bone_tag, to_gta};
use upfit_export::rig_check::{self, Severity};
use upfit_export::{export_vehicle, ExportOptions};
use upfit_rage::validate::{validate_package, Severity as VSev};
use upfit_rage::Yft;
use upfit_scene::edit::History;
use upfit_scene::edit_rig::{self, PROP_BONE_FLAGS, PROP_BONE_TAG};
use upfit_scene::glam::Mat4;
use upfit_scene::Scene;
use upfit_z3d::{project_to_scene, Project, Z3dFile};

#[path = "../../upfit-limits/support/samples.rs"]
mod samples;

fn sample(rel: &str) -> Option<PathBuf> {
    samples::file(rel)
}

fn load(p: &Path) -> Scene {
    let z = Z3dFile::read(p).unwrap();
    let pr = Project::load(&z);
    project_to_scene(&z, &pr)
}

fn export(s: &Scene, name: &str) -> Vec<(String, Vec<u8>)> {
    export_vehicle(s, &ExportOptions { name: name.into(), ..Default::default() }).unwrap().files
}

/// (name, parent name, model-space position, tag, flags) of every bone of a .yft.
fn bones(bytes: &[u8]) -> Vec<(String, String, Vec3, u16, u16)> {
    let y = Yft::read(bytes).unwrap();
    let b = y.fragment.drawable.as_ref().unwrap().base.bones().to_vec();
    let mut world: Vec<(Quat, Vec3)> = Vec::new();
    let mut out = Vec::new();
    for (i, x) in b.iter().enumerate() {
        let q = Quat::from_array(x.rotation);
        let t = Vec3::from(x.translation);
        let w = if x.parent >= 0 {
            let (pq, pt) = world[x.parent as usize];
            (pq * q, pt + pq * t)
        } else {
            (q, t)
        };
        world.push(w);
        let parent = if x.parent >= 0 { b[x.parent as usize].name.clone() } else { String::new() };
        out.push((x.name.clone(), parent, world[i].1, x.tag, x.flags));
    }
    out
}

fn find<'a>(v: &'a [(String, String, Vec3, u16, u16)], n: &str) -> &'a (String, String, Vec3, u16, u16) {
    v.iter().find(|b| b.0 == n).unwrap_or_else(|| panic!("bone {n} missing"))
}

fn node(s: &Scene, n: &str) -> usize {
    edit_rig::find_by_name(s, n).unwrap_or_else(|| panic!("node {n}"))
}

#[test]
fn edited_rig_reaches_the_yft() {
    let Some(p) = sample("car.z3d") else { return };
    let mut scene = load(&p);
    let before = export(&scene, "mycar");
    let b0 = bones(&before[1].1);
    let mut h = History::new();
    let chassis = node(&scene, "chassis");
    // 1. add siren1 under chassis at a roof position (scene space: +Y up, -Z front)
    let roof = Vec3::new(0.35, 1.05, -0.25);
    let e = edit_rig::add_dummy(&scene, "siren1", Some(chassis), scene.world_transform(chassis).inverse() * Mat4::from_translation(roof));
    h.apply(&mut scene, e).unwrap();
    // 2. reparent exhaust_2 under bumper_r keeping its world transform
    let ex = node(&scene, "exhaust_2");
    let e = edit_rig::reparent_keep_world(&scene, ex, Some(node(&scene, "bumper_r"))).unwrap();
    h.apply(&mut scene, e).unwrap();
    // 3. flags override + custom tag + rename
    let ma = scene.nodes.iter().position(|n| n.name == "misc_a" && n.kind == upfit_scene::NodeKind::Compound).unwrap();
    let e = edit_rig::set_prop(&scene, ma, PROP_BONE_FLAGS, Some("0x1007".into())).unwrap();
    h.apply(&mut scene, e).unwrap();
    let mb = scene.nodes.iter().position(|n| n.name == "misc_b" && n.kind == upfit_scene::NodeKind::Compound).unwrap();
    let e = edit_rig::set_prop(&scene, mb, PROP_BONE_TAG, Some("4242".into())).unwrap();
    h.apply(&mut scene, e).unwrap();
    let e = edit_rig::rename(&scene, node(&scene, "dashglow"), "doorlight_lf");
    h.apply(&mut scene, e).unwrap();
    let after = export(&scene, "mycar");
    for (fi, (name, bytes)) in after.iter().enumerate().take(2) {
        let b = bones(bytes);
        let s1 = find(&b, "siren1");
        assert_eq!(s1.1, "chassis", "{name}: siren1 parent");
        assert_eq!(s1.3, bone_tag("siren1"), "{name}: siren1 tag");
        assert!((s1.2 - to_gta(roof)).length() < 1e-4, "{name}: siren1 at {} want {}", s1.2, to_gta(roof));
        let e2 = find(&b, "exhaust_2");
        assert_eq!(e2.1, "bumper_r", "{name}: exhaust_2 parent");
        let e2_0 = find(&b0, "exhaust_2");
        assert!((e2.2 - e2_0.2).length() < 1e-4, "{name}: exhaust_2 moved: {} vs {}", e2.2, e2_0.2);
        assert_eq!(find(&b, "misc_a").4, 0x1007, "{name}: misc_a flags");
        assert_eq!(find(&b, "misc_b").3, 4242, "{name}: misc_b tag");
        assert!(b.iter().all(|x| x.0 != "dashglow") && find(&b, "doorlight_lf").3 == bone_tag("doorlight_lf"));
        assert_eq!(b.len(), b0.len() + 1, "{name}: one bone added");
        eprintln!("file {fi} {name}: {} bones, siren1 tag {} at {:?}", b.len(), s1.3, s1.2);
    }
    let errs: Vec<String> = validate_package(&after).iter().flat_map(|r| r.findings.iter().filter(|f| f.severity == VSev::Error).map(move |f| format!("{}: {} {}", r.file, f.rule, f.message))).collect();
    // the custom tag is a deliberate violation of the ElfHash rule: the only error allowed
    assert!(errs.iter().all(|e| e.contains("14/bone tag hash") && e.contains("misc_b")), "{errs:?}");
    // undo everything -> the original bytes
    while h.undo(&mut scene).unwrap().is_some() {}
    let back = export(&scene, "mycar");
    assert_eq!(back.len(), before.len());
    for ((na, a), (_, b)) in before.iter().zip(&back) {
        assert!(a == b, "{na} differs after undo");
    }
}

#[test]
fn add_missing_then_export() {
    let Some(p) = sample("car.z3d") else { return };
    let mut scene = load(&p);
    let rep = rig_check::check(&scene);
    assert!(rep.is_car);
    eprintln!("missing required: {:?}\nmissing recommended: {:?}", rep.missing_required, rep.missing_recommended);
    let Some((e, lines)) = rig_check::add_missing_edit(&scene, &rep.missing_required) else {
        eprintln!("nothing missing");
        return;
    };
    for l in &lines {
        eprintln!("  + {l}");
    }
    e.apply(&mut scene).unwrap();
    let rep2 = rig_check::check(&scene);
    assert!(rep2.missing_required.is_empty(), "{:?}", rep2.missing_required);
    let out = export(&scene, "mycar");
    let b = bones(&out[1].1);
    let pal = upfit_rage::validate::rig::palette();
    for n in &rep.missing_required {
        let x = find(&b, n);
        let pb = pal.get(n).unwrap();
        assert!(pb.parents.contains(&x.1) || x.1 == "chassis", "{n} under {} (vanilla {:?})", x.1, pb.parents);
    }
    let errs = validate_package(&out).iter().map(|r| r.counts().0).sum::<usize>();
    assert_eq!(errs, 0, "validator errors after Add missing");
}

#[test]
fn findings_sample_car() {
    let Some(p) = sample("car.z3d") else { return };
    let scene = load(&p);
    let rep = rig_check::check(&scene);
    eprintln!("{} bones, car {}, {} E / {} W / {} I", rep.bones, rep.is_car, rep.count(Severity::Error), rep.count(Severity::Warn), rep.count(Severity::Info));
    for f in &rep.findings {
        eprintln!("  [{:?}] {} {}", f.severity, f.rule, f.message);
    }
    assert_eq!(rep.count(Severity::Error), 0);
    if let Some(p) = sample("reference.z3d") {
        let r = rig_check::check(&load(&p));
        eprintln!("reference car: {} bones, {} E / {} W / {} I", r.bones, r.count(Severity::Error), r.count(Severity::Warn), r.count(Severity::Info));
        for f in &r.findings {
            eprintln!("  [{:?}] {} {}", f.severity, f.rule, f.message);
        }
    }
    // basevertex (a lightbar) is not a car: no missing-bone findings
    if let Some(p) = sample("basevertex.z3d") {
        let r = rig_check::check(&load(&p));
        assert!(!r.is_car && r.missing_required.is_empty());
    }
}

/// A new dummy is turned like its parent, on the Rig panel's route too, and a scaled
/// parent does not change its size. The bone made from the other side's keeps the mirrored turn.
#[test]
fn a_new_dummy_is_turned_like_its_parent() {
    use glam::Quat;
    use upfit_scene::{Node, NodeKind};
    let turn = Quat::from_euler(glam::EulerRot::XYZ, 0.3, 0.7, -0.2);
    let mut s = Scene::default();
    let car = s.add_node(Node::new("car", NodeKind::Dummy), None);
    let mut c = Node::new("chassis", NodeKind::Dummy);
    c.local = Mat4::from_scale_rotation_translation(Vec3::splat(2.0), turn, Vec3::new(0.1, 0.4, 0.0));
    let chassis = s.add_node(c, Some(car));
    let mut l = Node::new("headlight_l", NodeKind::Dummy);
    l.local = Mat4::from_rotation_translation(Quat::from_rotation_y(0.4), Vec3::new(0.3, 0.0, 0.2));
    s.add_node(l, Some(chassis));
    s.materials.push(upfit_scene::Material::named("m"));
    s.meshes.push(upfit_scene::Mesh {
        positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: Some(vec![[0.0, 0.0, 1.0]; 3]),
        uvs: vec![vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]],
        indices: vec![0, 1, 2],
        submeshes: vec![upfit_scene::SubMesh { material: 0, start: 0, count: 3 }],
        ..Default::default()
    });
    let mut body = Node::new("bodyshell", NodeKind::Mesh);
    body.mesh = Some(0);
    s.add_node(body, Some(chassis));
    let at = Vec3::new(0.7, 1.2, -0.3);
    let (k, r, t) = (s.world_transform(chassis) * edit_rig::local_like_parent(&s, Some(chassis), at)).to_scale_rotation_translation();
    assert!(k.abs_diff_eq(Vec3::ONE, 1e-5) && t.abs_diff_eq(at, 1e-5) && r.angle_between(turn) < 1e-3, "{k} {t} {r}");
    assert!(edit_rig::local_like_parent(&s, None, at).abs_diff_eq(Mat4::from_translation(at), 1e-6));
    let rig = upfit_export::rig::Rig::build(&s);
    let aabb = Some((Vec3::splat(-1.0), Vec3::splat(1.0)));
    for name in ["siren1", "exhaust", "zz_unknown"] {
        let (p, local, how) = upfit_export::rig_check::suggest(&s, &rig, aabb, name);
        let w = (s.world_transform(p.unwrap()) * local).to_scale_rotation_translation();
        assert!(w.1.angle_between(turn) < 1e-3, "{name} ({how}): {}", w.1);
    }
    let (_, _, how) = upfit_export::rig_check::suggest(&s, &rig, aabb, "headlight_r");
    assert_eq!(how, "mirror of headlight_l");
}
