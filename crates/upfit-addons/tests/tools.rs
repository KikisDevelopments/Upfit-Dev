//! The seven one-click tools (`addons/tool_*`), loaded from their repo folders and run
//! on the sample car the way the app runs them. Every change is one undo step in the scene history
//! and in a saved project, undo gives the same document, a refusal changes nothing.

mod common;

use std::collections::BTreeMap;
use std::f32::consts::PI;

use glam::{Mat4, Vec3};
use serde_json::{json, Value};
use upfit_addons::{AddonError, DocView, Limits, LoadedAddon, Outcome};
use upfit_meta::carcols::SirenSetting;
use upfit_project::Project;
use upfit_scene::edit::{History, SceneEdit};
use upfit_scene::{edit_rig, Node, NodeKind, Scene};
use upfit_sdk::{CommandPlace, PanelTree, UiEvent, Widget};

const TOOLS: [&str; 7] = ["tool_light_flash", "tool_delta_facing", "tool_siren_scale", "tool_siren_colour", "tool_lod_rename", "tool_scale_to_size", "tool_siren_materials"];

fn load(id: &str) -> LoadedAddon {
    let mut a = LoadedAddon::from_dir(&common::repo().join("addons").join(id), Limits::default()).unwrap_or_else(|e| panic!("{id}: {e}"));
    a.set_edit_allowed(true);
    a
}

fn hash(s: &Scene) -> String {
    upfit_project::BlobHash::of(&serde_json::to_vec(s).unwrap()).hex()
}

/// The sample without its texture bytes (the tools never look at them).
fn car() -> Option<Scene> {
    let path = common::sample("car.z3d")?;
    let z = upfit_z3d::Z3dFile::read(&path).unwrap();
    Some(upfit_z3d::project_to_scene(&z, &upfit_z3d::Project::load(&z)).clone_without_textures())
}

fn id(s: &Scene, n: &str) -> usize {
    s.nodes.iter().position(|x| x.name == n).unwrap_or_else(|| panic!("no {n}"))
}

fn part(s: &Scene, n: &str) -> usize {
    s.nodes.iter().position(|x| x.name == n && x.kind == NodeKind::Compound).unwrap_or_else(|| panic!("no part {n}"))
}

fn run(a: &LoadedAddon, s: &Scene, sel: &[usize], args: Value) -> Result<Outcome, AddonError> {
    a.run_command(DocView { scene: s, selection: sel, hidden: &[] }, "apply", &args, None)
}

/// Apply an outcome like the app does and check the undo contract; gives the changed document.
fn one_step(s: &Scene, o: &Outcome, label: &str) -> Scene {
    let e: SceneEdit = o.edit.clone().unwrap_or_else(|| panic!("{label}: no edit, {:?}", o.messages));
    assert_eq!(e.label(), label);
    let before = hash(s);
    let (mut d, mut h) = (s.clone(), History::new());
    h.apply(&mut d, e.clone()).unwrap();
    let after = hash(&d);
    assert_eq!(h.undo_depth(), 1);
    assert_ne!(before, after);
    h.undo(&mut d).unwrap();
    assert_eq!(hash(&d), before, "{label}: undo");
    h.redo(&mut d).unwrap();
    assert_eq!(hash(&d), after, "{label}: redo");
    let dir = common::tmp("tools82").join("car.upfit");
    let mut p = Project::create(&dir, s.clone()).unwrap();
    let depth = p.undo_depth();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!((p.undo_depth(), hash(p.scene())), (depth + 1, after.clone()));
    p.undo().unwrap();
    assert_eq!(hash(p.scene()), before, "{label}: project undo");
    p.redo().unwrap();
    p.save().unwrap();
    drop(p);
    assert_eq!(hash(Project::open(&dir).unwrap().scene()), after, "{label}: saved and opened");
    d
}

/// Nothing to apply, and the user is told why.
fn refused(o: &Outcome, needle: &str) {
    assert!(o.edit.is_none(), "changed something: {:?}", o.messages);
    assert!(o.messages.iter().any(|m| m.text.contains(needle)), "{needle}: {:?}", o.messages);
}

fn setting(s: &Scene) -> SirenSetting {
    serde_json::from_str(s.prop("upfit.carcols.sirens").expect("a siren setting")).unwrap()
}

fn set_setting(s: &mut Scene, t: &SirenSetting) {
    let v = serde_json::to_string(t).unwrap();
    match s.props.iter_mut().find(|p| p.0 == "upfit.carcols.sirens") {
        Some(p) => p.1 = v,
        None => s.props.push(("upfit.carcols.sirens".into(), v)),
    }
}

fn world(s: &Scene, n: usize) -> Vec<Vec3> {
    let w = s.world_transform(n);
    s.meshes[s.nodes[n].mesh.unwrap()].positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect()
}

fn far(a: &[Vec3], b: &[Vec3]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| x.distance(*y)).fold(0.0, f32::max)
}

fn yaw(s: &Scene, n: usize) -> f32 {
    upfit_mesh::facing::angles(s, n).0
}

fn face(s: &mut Scene, n: usize, deg: f32) {
    let e = upfit_mesh::facing::facing_edit(s, &[n], upfit_mesh::facing::FacingOp::SetYaw(deg), Default::default()).unwrap();
    if let Some(e) = e {
        e.apply(s).unwrap();
    }
}

fn dummy(s: &mut Scene, name: &str, at: Vec3) -> usize {
    let mut n = Node::new(name, NodeKind::Dummy);
    let c = part(s, "chassis");
    n.local = s.world_transform(c).inverse() * Mat4::from_translation(at);
    s.add_node(n, Some(c))
}

/// The car with siren1 (rear left indicator, back), siren2 (front left indicator, front).
fn with_sirens() -> Option<Scene> {
    let s = car()?;
    let o = run(&load("tool_light_flash"), &s, &[part(&s, "indicator_lr"), part(&s, "indicator_lf")], json!({})).unwrap();
    let mut d = s.clone();
    o.edit.unwrap().apply(&mut d).unwrap();
    Some(d)
}

fn findings(a: &LoadedAddon, s: &Scene) -> Vec<String> {
    a.check_findings(DocView::new(s)).unwrap().iter().map(|f| f.check.clone()).collect()
}

/// Press Fix on the first finding of `check`.
fn fix(a: &LoadedAddon, s: &Scene, check: &str) -> Outcome {
    let f = a.check_findings(DocView::new(s)).unwrap().into_iter().find(|f| f.check == check).unwrap_or_else(|| panic!("no {check}"));
    let x = a.fix_for(DocView::new(s), &f).unwrap().unwrap_or_else(|| panic!("{check}: no fix"));
    a.run_fix(DocView::new(s), &x).unwrap()
}

fn tree(a: &LoadedAddon, s: &Scene, sel: &[usize]) -> PanelTree {
    a.panel_tree(DocView { scene: s, selection: sel, hidden: &[] }, "main").unwrap()
}

fn rows(t: &PanelTree) -> Vec<String> {
    match t.find("rows") {
        Some(Widget::List { items, .. }) => items.iter().map(|i| format!("{} {}", i.label, i.detail)).collect(),
        x => panic!("no list: {x:?}"),
    }
}

fn event(a: &LoadedAddon, s: &Scene, sel: &[usize], e: UiEvent) -> Outcome {
    a.send_event(DocView { scene: s, selection: sel, hidden: &[] }, "main", &e).unwrap()
}

fn set(id: &str, value: Value) -> UiEvent {
    UiEvent::Changed { id: id.into(), value }
}

fn click(id: &str) -> UiEvent {
    UiEvent::Clicked { id: id.into() }
}

#[test]
fn the_shared_file_is_the_same_everywhere() {
    let read = |t: &str, f: &str| std::fs::read_to_string(common::repo().join("addons").join(t).join(f)).unwrap().replace("\r\n", "\n");
    for t in TOOLS {
        assert_eq!(read(t, "lib.lua"), read(TOOLS[0], "lib.lua"), "{t}");
        assert!(read(t, "README.md").len() > 300);
    }
}

#[test]
fn every_tool_is_offered_in_the_menus_and_opens() {
    let s = with_sirens().unwrap_or_else(|| common::police_scene("car"));
    // the made-up car has a plain node there
    let chassis = s.nodes.iter().position(|x| x.name == "chassis" && x.kind == NodeKind::Compound).unwrap_or_else(|| id(&s, "chassis"));
    for t in TOOLS {
        let a = load(t);
        let c = &a.commands()[0];
        for p in [CommandPlace::Tools, CommandPlace::Node, CommandPlace::Modify] {
            assert!(c.offered_in(p), "{t}");
        }
        assert!(c.keywords.len() > 3 && !c.help.is_empty());
        // the command line one is in no menu
        let quiet = &a.commands()[1];
        assert!(!quiet.offered_in(CommandPlace::Tools) && !quiet.offered_in(CommandPlace::Modify));
        assert!((0..s.nodes.len()).all(|n| !LoadedAddon::command_fits(quiet, &s, n)), "{t}");
        // with nothing selected: a window with the reason or the preview, never an error
        let o = a.run_command(DocView::new(&s), "open", &Value::Null, None).unwrap();
        assert_eq!((o.open, o.edit.is_none()), (vec!["main".to_string()], true));
        for sel in [vec![], vec![0], vec![chassis]] {
            a.open_panel(DocView { scene: &s, selection: &sel, hidden: &[] }, "main").unwrap();
            tree(&a, &s, &sel);
            a.viewport(DocView { scene: &s, selection: &sel, hidden: &[] }, "main").unwrap();
            let o = event(&a, &s, &sel, click("cancel"));
            assert_eq!((o.close, o.edit.is_none()), (vec!["main".to_string()], true));
        }
        // a project without sirens, lights or setting
        let bare = common::police_scene("car");
        a.open_panel(DocView::new(&bare), "main").unwrap();
        tree(&a, &bare, &[]);
        if !a.checks().is_empty() {
            a.check_findings(DocView::new(&bare)).unwrap();
        }
    }
}

#[test]
fn light_flash_makes_working_sirens() {
    let Some(s) = car() else { return };
    let a = load("tool_light_flash");
    let (rear, front) = (part(&s, "indicator_lr"), part(&s, "indicator_lf"));
    let o = run(&a, &s, &[rear, front], json!({"colour": "#0000FF"})).unwrap();
    let d = one_step(&s, &o, "Make this light flash: Make 2 lights flash");
    assert_eq!(o.select, Some(vec![id(&d, "siren1"), id(&d, "siren2")]));
    let t = setting(&d);
    assert_eq!((t.id, t.sirens.len()), (0, 20));
    for (n, src, turned) in [(1usize, rear, PI), (2, front, 0.0)] {
        let i = id(&d, &format!("siren{n}"));
        assert_eq!(d.nodes[i].parent, s.nodes[src].parent, "moves with what carried the light");
        let names: Vec<&str> = d.nodes[i].children.iter().map(|c| d.nodes[*c].name.as_str()).collect();
        assert_eq!(names, [0, 1, 2].map(|l| format!("siren{n}_L{l}")));
        assert!((d.world_transform(i).x_axis.length() - 0.01).abs() < 1e-5);
        assert!(yaw(&d, i).abs() < 1e-3, "the bone is straight");
        for &c in &d.nodes[i].children {
            let m = &d.meshes[d.nodes[c].mesh.unwrap()];
            assert!(m.submeshes.iter().all(|x| d.materials[x.material].shader.as_deref() == Some("vehicle_lightsemissive")), "no glass left");
            assert_eq!(edit_rig::prop(&d.nodes[c], "upfit.vertex_ids"), Some(format!("{}:0", m.vertex_count()).as_str()));
        }
        let r = &t.sirens[n - 1];
        assert_eq!((r.color, r.scale, r.scale_factor, r.flash, r.rotate), (0xFF00_00FF, true, 100, true, false));
        assert!((r.flashiness.delta - turned).abs() < 1e-4);
        assert_eq!(r.flashiness.sequencer, if n == 1 { 0xAAAA_AAAA } else { 0x5555_5555 });
        // what the game does with it (grow by scaleFactor, turn by delta about the bone) gives
        // the light it was made from, 2 mm further out
        let at = d.world_transform(i).w_axis.truncate();
        let back = Mat4::from_translation(at) * Mat4::from_rotation_y(-r.flashiness.delta) * Mat4::from_scale(Vec3::splat(r.scale_factor as f32)) * Mat4::from_translation(-at);
        let out = Vec3::new(0.0, 0.0, if n == 1 { 0.002 } else { -0.002 });
        let l0 = s.nodes[src].children.iter().copied().find(|c| s.nodes[*c].lod.is_some_and(|l| l.mask == 1)).unwrap();
        let orig = world(&s, l0);
        let worst = world(&d, d.nodes[i].children[0]).iter().map(|p| orig.iter().map(|q| (*q + out).distance(back.transform_point3(*p))).fold(f32::MAX, f32::min)).fold(0.0, f32::max);
        assert!(worst < 2e-4, "siren{n}: {worst} m off");
    }
    assert!(t.sirens[2..].iter().all(|r| r.flashiness.sequencer == 0), "the others stay dark");
    // the lights themselves are as before
    assert_eq!(far(&world(&s, id(&s, "indicator_lr_L1")), &world(&d, id(&d, "indicator_lr_L1"))), 0.0);
    assert!(upfit_export::export_vehicle(&d, &upfit_export::ExportOptions { name: "car".into(), ..Default::default() }).is_ok());

    // the next one gets the next number and leaves the rows of the first two alone
    let o = run(&a, &d, &[part(&d, "brakelight_l")], json!({"keep": "part", "size": "2", "aim": "left"})).unwrap();
    let e = one_step(&d, &o, "Make this light flash: Make brakelight_l flash");
    let t2 = setting(&e);
    assert_eq!((&t2.sirens[..2], t2.sirens[2].scale_factor), (&t.sirens[..2], 2));
    assert!((t2.sirens[2].flashiness.delta - PI / 2.0).abs() < 1e-4);
    assert_eq!(e.nodes.iter().filter(|n| n.name == "brakelight_l" && n.kind == NodeKind::Compound).count() + 1, d.nodes.iter().filter(|n| n.name == "brakelight_l" && n.kind == NodeKind::Compound).count());

    // refusals
    let start = hash(&d);
    for (sel, why) in [
        (vec![], "Select one or more"),
        (vec![part(&d, "bonnet")], "no light material"),
        (vec![id(&d, "siren1")], "it is siren1 already"),
        (vec![id(&d, "siren1_L1")], "it is siren1 already"),
        (vec![id(&d, "platelight")], "no lens of its own"),
        (vec![0], "nothing"),
    ] {
        let o = run(&a, &d, &sel, json!({})).unwrap();
        if why == "nothing" {
            assert!(o.edit.is_none());
        } else {
            refused(&o, why);
        }
    }
    let mut full = d.clone();
    for n in 3..=20 {
        dummy(&mut full, &format!("siren{n}"), Vec3::Y);
    }
    refused(&run(&a, &full, &[part(&full, "brakelight_l")], json!({})).unwrap(), "all 20 siren numbers");
    let mut vanilla = d.clone();
    let mut v = t.clone();
    v.id = 13;
    set_setting(&mut vanilla, &v);
    refused(&run(&a, &vanilla, &[part(&d, "brakelight_l")], json!({})).unwrap(), "game's own cars");
    assert_eq!(hash(&d), start);
}

#[test]
fn light_flash_window_and_finding() {
    let Some(s) = car() else { return };
    let a = load("tool_light_flash");
    let sel = [id(&s, "indicator_lr_L1"), part(&s, "bonnet")]; // a detail level stands for its part
    a.open_panel(DocView { scene: &s, selection: &sel, hidden: &[] }, "main").unwrap();
    let r = rows(&tree(&a, &s, &sel));
    assert!(r[0].contains("indicator_lr -> siren1, faces back, delta 3.1416, only the light faces"), "{r:?}");
    assert!(r[1].contains("bonnet no change: no light material"), "{r:?}");
    event(&a, &s, &sel, set("aim", json!("right")));
    event(&a, &s, &sel, set("colour", json!("#FFFFFF")));
    assert!(rows(&tree(&a, &s, &sel))[0].contains("faces right, delta -1.5708"));
    let o = event(&a, &s, &sel, click("apply"));
    let mut d = one_step(&s, &o, "Make this light flash: Make indicator_lr flash");
    assert_eq!((setting(&d).sirens[0].color, o.close), (0xFFFF_FFFF, vec!["main".to_string()]));

    assert!(findings(&a, &d).is_empty());
    let mut t = setting(&d);
    t.sirens[0].flashiness.sequencer = 0;
    set_setting(&mut d, &t);
    assert_eq!(findings(&a, &d), ["tool_light_flash/no_pattern"]);
    let e = one_step(&d, &fix(&a, &d, "tool_light_flash/no_pattern"), "Make this light flash: Write a starter pattern for siren1");
    assert_eq!(setting(&e).sirens[0].flashiness.sequencer, 0xAAAA_AAAA);
    assert!(findings(&a, &e).is_empty());
}

#[test]
fn delta_follows_the_facing() {
    let Some(mut s) = with_sirens() else { return };
    let a = load("tool_delta_facing");
    // siren1 lens turned to its real place again: bone and lens face the back, delta still 0
    let one = id(&s, "siren1");
    let e = edit_rig::set_local(&s, one, s.nodes[one].local * Mat4::from_rotation_y(PI));
    e.apply(&mut s).unwrap();
    assert!((yaw(&s, one).abs() - 180.0).abs() < 0.01);
    let mut t = setting(&s);
    t.sirens[0].flashiness.delta = 0.0;
    t.sirens[0].flashiness.start = 1.25;
    t.sirens[0].flashiness.speed = 3.0;
    t.sirens[3].rotate = true;
    t.sirens[3].rotation.delta = 0.5;
    set_setting(&mut s, &t);
    // bare dummies: siren3 left, siren4 a rotator facing right, siren5 diagonal
    for (n, deg) in [(3, 90.0), (4, -90.0), (5, -135.0)] {
        let k = dummy(&mut s, &format!("siren{n}"), Vec3::new(0.3 * n as f32 - 1.0, 1.0, 0.0));
        face(&mut s, k, deg);
    }
    let l0 = id(&s, "siren1_L0");
    let lens = world(&s, l0);

    // default: the siren with a lens is left alone and the user is asked
    let o = run(&a, &s, &[], json!({})).unwrap();
    let d = one_step(&s, &o, "Aim sirens (delta): Aim 2 sirens");
    assert!(o.messages[0].text.contains("say how the lens is modelled"), "{:?}", o.messages);
    let q = setting(&d);
    assert_eq!((&q.sirens[0], &q.sirens[1], &q.sirens[3]), (&t.sirens[0], &t.sirens[1], &t.sirens[3]));
    assert!((q.sirens[2].flashiness.delta - PI / 2.0).abs() < 1e-4 && (q.sirens[4].flashiness.delta + 0.75 * PI).abs() < 1e-4);
    assert!(yaw(&d, id(&d, "siren3")).abs() < 1e-3 && yaw(&d, id(&d, "siren5")).abs() < 1e-3);
    assert!((yaw(&d, id(&d, "siren4")) + 90.0).abs() < 1e-2, "the rotator's bone stays");
    assert!((yaw(&d, id(&d, "siren1")).abs() - 180.0).abs() < 1e-2);
    assert_eq!(world(&d, id(&d, "siren1_L0")), lens);

    // "modelled facing the front": bone straight, geometry stays
    let d = one_step(&s, &run(&a, &s, &[one], json!({"lens": "front"})).unwrap(), "Aim sirens (delta): Aim 1 siren");
    let q = setting(&d);
    assert!((q.sirens[0].flashiness.delta - PI).abs() < 1e-4);
    assert_eq!((q.sirens[0].flashiness.start, q.sirens[0].flashiness.speed, q.sirens[0].flashiness.sequencer), (1.25, 3.0, t.sirens[0].flashiness.sequencer));
    assert_eq!(q.sirens[0].rotation, t.sirens[0].rotation);
    assert_eq!(q.sirens[2], t.sirens[2], "only the selected siren");
    assert!(yaw(&d, one).abs() < 1e-3);
    assert!((d.world_transform(one).x_axis.length() - 0.01).abs() < 1e-5, "still shrunk");
    let moved = far(&world(&d, l0), &lens);
    assert!(moved < 1e-5, "{moved}");

    // "faces there already": the lens turns to the front; delta turns it back in the game
    let d = one_step(&s, &run(&a, &s, &[one], json!({"lens": "turn"})).unwrap(), "Aim sirens (delta): Aim 1 siren");
    let at = d.world_transform(one).w_axis.truncate();
    let r = Mat4::from_translation(at) * Mat4::from_rotation_y(-setting(&d).sirens[0].flashiness.delta) * Mat4::from_translation(-at);
    let game: Vec<Vec3> = world(&d, l0).iter().map(|p| r.transform_point3(*p)).collect();
    assert!(far(&game, &lens) < 1e-5 && far(&world(&d, l0), &lens) > 1e-4);
    assert!(yaw(&d, one).abs() < 1e-3 && (d.world_transform(one).x_axis.length() - 0.01).abs() < 1e-5);
    // done is done
    assert!(run(&a, &d, &[one], json!({"lens": "turn"})).unwrap().edit.is_none());

    // a direction from the list, on a straight bone
    let two = id(&s, "siren2");
    let d = one_step(&s, &run(&a, &s, &[two], json!({"aim": "front_left", "lens": "front"})).unwrap(), "Aim sirens (delta): Aim 1 siren");
    assert!((setting(&d).sirens[1].flashiness.delta - PI / 4.0).abs() < 1e-4);

    // the game's own spelling of "right" is kept
    let mut v = s.clone();
    let mut q = t.clone();
    q.sirens[1].flashiness.delta = 4.712389;
    set_setting(&mut v, &q);
    assert!(run(&a, &v, &[two], json!({"aim": "right", "lens": "front"})).unwrap().edit.is_none());

    // refusals
    q.id = 1;
    set_setting(&mut v, &q);
    refused(&run(&a, &v, &[], json!({"lens": "turn"})).unwrap(), "game's own cars");
    let mut twice = s.clone();
    let k = dummy(&mut twice, "Siren3", Vec3::Y);
    face(&mut twice, k, 180.0);
    let three = id(&twice, "siren3");
    refused(&run(&a, &twice, &[three], json!({})).unwrap(), "Nothing was changed");
    assert!(a.logs().iter().any(|l| l.contains("two parts are called siren3")));

    // Preflight: the turned bones that are not rotators; Fix only where there is no lens
    assert_eq!(findings(&a, &s).len(), 3);
    let f = a.check_findings(DocView::new(&s)).unwrap();
    assert!(a.fix_for(DocView::new(&s), &f[0]).unwrap().is_none(), "the lens question is not answered by a Fix");
    let x = a.fix_for(DocView::new(&s), &f[1]).unwrap().unwrap();
    let d = one_step(&s, &a.run_fix(DocView::new(&s), &x).unwrap(), "Aim sirens (delta): Aim siren3");
    assert_eq!(findings(&a, &d).len(), 2);

    // window: an answer for one siren only
    a.open_panel(DocView::new(&s), "main").unwrap();
    let r = rows(&tree(&a, &s, &[]));
    assert!(r[0].contains("siren1 Back no change: has a lens") && r[2].contains("siren3 Left delta 0 -> 1.5708, bone made straight") && r[3].contains("a rotator"), "{r:?}");
    event(&a, &s, &[], set("lens", json!("turn")));
    assert!(rows(&tree(&a, &s, &[]))[0].contains("delta 0 -> 3.1416, bone made straight, lens turned to the front"));
    let o = event(&a, &s, &[], click("apply"));
    let d = one_step(&s, &o, "Aim sirens (delta): Aim 3 sirens");
    assert!(findings(&a, &d).is_empty());
}

#[test]
fn siren_scale_keeps_both_numbers_together() {
    let Some(mut s) = with_sirens() else { return };
    let a = load("tool_siren_scale");
    let i = id(&s, "siren1");
    let l0 = id(&s, "siren1_L0");
    let lit = |s: &Scene| -> Vec<Vec3> {
        let (at, k) = (s.world_transform(i).w_axis.truncate(), setting(s).sirens[0].scale_factor as f32);
        world(s, l0).iter().map(|p| at + (*p - at) * k).collect()
    };
    let o = run(&a, &s, &[], json!({"times": 10})).unwrap();
    let d = one_step(&s, &o, "Siren flash size: Set 2 sirens to 1/10, scaleFactor 10");
    assert!((d.world_transform(i).x_axis.length() - 0.1).abs() < 1e-5);
    assert_eq!((setting(&d).sirens[0].scale_factor, setting(&d).sirens[1].scale_factor, setting(&d).sirens[2].scale_factor), (10, 10, 2));
    assert!(far(&lit(&s), &lit(&d)) < 1e-4, "the lit size is the same");
    assert!(run(&a, &d, &[], json!({"times": 10})).unwrap().edit.is_none());
    assert!(run(&a, &s, &[], json!({"times": 256})).is_err());

    // a mismatch is found; Fix touches carcols only
    assert!(findings(&a, &s).is_empty());
    let mut t = setting(&s);
    t.sirens[0].scale_factor = 2;
    set_setting(&mut s, &t);
    assert_eq!(findings(&a, &s), ["tool_siren_scale/mismatch"]);
    let d = one_step(&s, &fix(&a, &s, "tool_siren_scale/mismatch"), "Siren flash size: Set scaleFactor of siren1 to 100");
    assert_eq!((setting(&d).sirens[0].scale_factor, d.nodes[i].local), (100, s.nodes[i].local));
    assert!(findings(&a, &d).is_empty());

    // a lens below an unscaled dummy (tutorial style): the lens is scaled, a bare light is refused
    let k = dummy(&mut s, "siren3", Vec3::new(0.0, 1.0, 0.0));
    refused(&run(&a, &s, &[k], json!({"times": 10})).unwrap(), "Nothing was changed");
    let mut m = Node::new("my_lens", NodeKind::Mesh);
    m.mesh = s.nodes[id(&s, "indicator_lf_L0")].mesh;
    let m = s.add_node(m, Some(k));
    let d = one_step(&s, &run(&a, &s, &[k], json!({"times": 10})).unwrap(), "Siren flash size: Set 1 siren to 1/10, scaleFactor 10");
    assert!((d.nodes[m].local.x_axis.length() - 0.1).abs() < 1e-6 && d.nodes[k].local == s.nodes[k].local);

    let mut w = s.clone();
    t.id = 5;
    set_setting(&mut w, &t);
    refused(&run(&a, &w, &[], json!({})).unwrap(), "game's own cars");

    a.open_panel(DocView::new(&d), "main").unwrap();
    tree(&a, &d, &[]);
    event(&a, &d, &[], click("t2"));
    let t = tree(&a, &d, &[]);
    assert!(rows(&t)[2].contains("scale 0.1, scaleFactor 10  ->  0.5, 2"), "{:?}", rows(&t));
    let o = event(&a, &d, &[], click("apply"));
    assert_eq!(setting(&one_step(&d, &o, "Siren flash size: Set 3 sirens to 1/2, scaleFactor 2")).sirens[2].scale_factor, 2);
}

#[test]
fn siren_colour_through_the_tint() {
    let Some(mut s) = with_sirens() else { return };
    let a = load("tool_siren_colour");
    let mut t = setting(&s);
    t.sirens[0].color = 0xFF00_00FF;
    t.sirens[1].color = 0xFFFF_5000;
    set_setting(&mut s, &t);
    refused(&run(&a, &s, &[], json!({"rule": "none"})).unwrap(), "Nothing was changed");
    // this document came without texture bytes: the texture rule says so and changes nothing
    refused(&run(&a, &s, &[], json!({})).unwrap(), "2 sirens left alone");
    assert!(a.logs().iter().any(|l| l.contains("the texture's pixels are not available here")), "{:?}", a.logs());
    assert!(a.logs().iter().any(|l| l.contains(&format!("siren1: carcols #0000FF, material neutral, texture {}", common::car_tex("emissives")))), "{:?}", a.logs());
    // a neutral lens has no colour to give
    refused(&run(&a, &s, &[], json!({"rule": "tint", "way": "to_carcols"})).unwrap(), "2 sirens left alone");
    assert!(findings(&a, &s).is_empty());

    let back = json!({"rule": "tint", "way": "to_material"});
    let o = run(&a, &s, &[], back.clone()).unwrap();
    let d = one_step(&s, &o, "Siren colour sync: Match the colour of 2 sirens");
    let tint = |s: &Scene, node: &str| {
        let m = &s.meshes[s.nodes[id(s, node)].mesh.unwrap()];
        let v = s.materials[m.submeshes[0].material].param_vec("matDiffuseColor").unwrap();
        [v[0], v[1], v[2]].map(|x| (x * 255.0).round() as u32)
    };
    for l in 0..3 {
        assert_eq!((tint(&d, &format!("siren1_L{l}")), tint(&d, &format!("siren2_L{l}"))), ([0, 0, 255], [255, 80, 0]));
    }
    assert_eq!(d.materials.len(), s.materials.len() + 2);
    assert_eq!(serde_json::to_value(&d.materials[..s.materials.len()]).unwrap(), serde_json::to_value(&s.materials).unwrap(), "other lamps keep their material");
    assert!(run(&a, &d, &[], back.clone()).unwrap().edit.is_none(), "matched");

    // carcols changed since: finding, Fix, and the other direction as a command
    let mut e = d.clone();
    t.sirens[0].color = 0x80FF_0000;
    set_setting(&mut e, &t);
    assert_eq!(findings(&a, &e), ["tool_siren_colour/tint"]);
    let f = one_step(&e, &fix(&a, &e, "tool_siren_colour/tint"), "Siren colour sync: Match the colour of 1 siren");
    assert_eq!(setting(&f).sirens[0].color, 0x8000_00FF, "alpha stays");
    assert!(findings(&a, &f).is_empty());
    let g = one_step(&e, &run(&a, &e, &[], json!({"rule": "tint", "way": "to_carcols"})).unwrap(), "Siren colour sync: Match the colour of 1 siren");
    assert_eq!(hash(&f), hash(&g));

    // a white siren needs no tint
    t.sirens[0].color = 0xFFFF_FFFF;
    set_setting(&mut s, &t);
    assert!(run(&a, &s, &[id(&s, "siren1")], back).unwrap().edit.is_none());

    a.open_panel(DocView::new(&e), "main").unwrap();
    tree(&a, &e, &[]);
    event(&a, &e, &[], set("rule", json!("tint")));
    tree(&a, &e, &[]);
    event(&a, &e, &[], set("way", json!("to_material")));
    assert!(rows(&tree(&a, &e, &[]))[0].contains("carcols #FF0000, material #0000FF  ->  tint #FF0000"));
    let o = event(&a, &e, &[], click("apply"));
    assert_eq!(tint(&one_step(&e, &o, "Siren colour sync: Match the colour of 1 siren"), "siren1_L0"), [255, 0, 0]);
}

/// The lens texture decides: carcols follows it, a tint is only for a white one. The pixels come
/// from the document or, for a document without them (the app's), from a texture book.
#[test]
fn siren_colour_follows_the_texture() {
    use upfit_bake::image::{encode_dds, RgbaImage};
    let Some(mut s) = with_sirens() else { return };
    let a = load("tool_siren_colour");
    let paint = |s: &mut Scene, c: [u8; 3]| {
        let t = s.textures.iter_mut().find(|t| upfit_export::ytd::tex_name(&t.name) == common::car_tex("emissives")).unwrap();
        t.dds = Some(encode_dds(&RgbaImage::new(8, 8, [c[0], c[1], c[2], 255])));
    };
    let mut t = setting(&s);
    t.sirens[0].color = 0xFFFF_0000;
    t.sirens[1].color = 0x8000_00FF;
    set_setting(&mut s, &t);
    paint(&mut s, [10, 20, 120]);
    // siren1 is lit red, its lens is dark blue; siren2 is blue already and stays as it is
    assert_eq!(findings(&a, &s), ["tool_siren_colour/texture"]);
    let d = one_step(&s, &run(&a, &s, &[], json!({})).unwrap(), "Siren colour sync: Match the colour of 1 siren");
    assert_eq!((setting(&d).sirens[0].color, setting(&d).sirens[1].color), (0xFF00_00FF, 0x8000_00FF));
    assert_eq!(serde_json::to_value(&d.materials).unwrap(), serde_json::to_value(&s.materials).unwrap());
    assert!(findings(&a, &d).is_empty());
    assert_eq!(hash(&one_step(&s, &fix(&a, &s, "tool_siren_colour/texture"), "Siren colour sync: Match the colour of 1 siren")), hash(&d));
    // the other direction is refused on a coloured texture, by both rules
    for rule in ["texture", "tint"] {
        refused(&run(&a, &s, &[], json!({"rule": rule, "way": "to_material"})).unwrap(), "2 sirens left alone");
    }
    assert!(a.logs().iter().any(|l| l.contains("its texture is blue already")), "{:?}", a.logs());

    // the app's way: no pixels in the document, a book beside it
    let bare = s.clone_without_textures();
    assert!(findings(&a, &bare).is_empty());
    a.set_textures(upfit_addons::TextureBook::of(&s));
    let o = run(&a, &bare, &[], json!({})).unwrap();
    assert_eq!(hash(&one_step(&bare, &o, "Siren colour sync: Match the colour of 1 siren")), hash(&d));
    a.set_textures(Default::default());

    // white texture: nothing to give without a tint; carcols -> tint, and then back
    paint(&mut s, [235, 235, 240]);
    refused(&run(&a, &s, &[], json!({})).unwrap(), "2 sirens left alone");
    assert!(findings(&a, &s).is_empty());
    let mut w = one_step(&s, &run(&a, &s, &[], json!({"way": "to_material"})).unwrap(), "Siren colour sync: Match the colour of 2 sirens");
    t.sirens[0].color = 0xFFFF_5000;
    set_setting(&mut w, &t);
    assert_eq!(findings(&a, &w), ["tool_siren_colour/tint"]);
    let w = one_step(&w, &run(&a, &w, &[], json!({})).unwrap(), "Siren colour sync: Match the colour of 1 siren");
    assert_eq!(setting(&w).sirens[0].color, 0xFFFF_0000, "the tint is exact");

    // black says nothing
    paint(&mut s, [6, 0, 0]);
    refused(&run(&a, &s, &[], json!({})).unwrap(), "2 sirens left alone");
}

/// The sample car's own indicators, with the real texture.
#[test]
fn real_lens_textures_give_their_colour() {
    let Some(path) = common::sample("car.z3d") else { return };
    let z = upfit_z3d::Z3dFile::read(&path).unwrap();
    let full = upfit_z3d::project_to_scene(&z, &upfit_z3d::Project::load(&z));
    let a = load("tool_siren_colour");
    let book = upfit_addons::TextureBook::of(&full);
    a.set_textures(book);
    let mut s = with_sirens().unwrap();
    let t = std::time::Instant::now();
    run(&a, &s, &[], json!({"rule": "none"})).unwrap();
    println!("{:?}: {:#?}", t.elapsed(), a.logs());
    let mut c = setting(&s);
    c.sirens[0].color = 0xFF00_00FF;
    c.sirens[1].color = 0xFFFF_5000;
    set_setting(&mut s, &c);
    let d = one_step(&s, &run(&a, &s, &[], json!({})).unwrap(), "Siren colour sync: Match the colour of 1 siren");
    assert_eq!((setting(&d).sirens[0].color, setting(&d).sirens[1].color), (0xFFFF_5000, 0xFFFF_5000), "both are amber indicators");
}

#[test]
fn lod_names_follow_the_part() {
    let Some(s) = car() else { return };
    let a = load("tool_lod_rename");
    let n = findings(&a, &s).len();
    let o = run(&a, &s, &[], json!({})).unwrap();
    let d = one_step(&s, &o, "Fix detail level names: Fix 31 names");
    // every exported slot now has the name the importer gives it
    let mut slots = 0;
    for p in d.nodes.iter().filter(|p| p.kind == NodeKind::Compound && !p.name.contains("[COL]")) {
        let mut up = p.parent;
        while let Some(u) = up.filter(|u| d.nodes[*u].name != "Options") {
            up = d.nodes[u].parent;
        }
        if up.is_some() {
            continue;
        }
        for &c in &p.children {
            if let Some(l) = d.nodes[c].lod.filter(|l| matches!(l.mask, 1 | 2 | 4 | 8 | 16)) {
                assert_eq!(d.nodes[c].name, format!("{}_L{}", p.name.replace(['[', ']'], ""), l.mask.trailing_zeros()));
                slots += 1;
            }
        }
    }
    assert!(slots > 80, "{slots}");
    assert!(n > 10 && findings(&a, &d).is_empty(), "{n}");
    assert!(run(&a, &d, &[], json!({})).unwrap().edit.is_none());
    let bones = |s: &Scene| upfit_export::rig::Rig::build(s).bones.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(bones(&s), bones(&d));

    // one part, by Fix and by selection
    let e = one_step(&s, &fix(&a, &s, "tool_lod_rename/names"), &{
        let f = &a.check_findings(DocView::new(&s)).unwrap()[0];
        format!("Fix detail level names: {}", a.fix_for(DocView::new(&s), f).unwrap().unwrap().label)
    });
    assert_eq!(findings(&a, &e).len(), n - 1);
    let k = part(&s, "taillight_l");
    let d = one_step(&s, &run(&a, &s, &[k], json!({})).unwrap(), "Fix detail level names: Fix 1 name");
    assert_eq!(s.nodes.iter().zip(&d.nodes).filter(|(a, b)| a.name != b.name).map(|(a, b)| (a.name.as_str(), b.name.as_str())).collect::<Vec<_>>(), [("taillight_l_L2", "taillight_l_L1")]);

    // a name that is in use is refused, the rest goes through
    let mut c = s.clone();
    let other = c.add_node(Node::new("taillight_l_L1", NodeKind::Dummy), Some(k));
    refused(&run(&a, &c, &[k], json!({})).unwrap(), "1 not renamed");
    a.open_panel(DocView { scene: &c, selection: &[k], hidden: &[] }, "main").unwrap();
    let t = tree(&a, &c, &[k]);
    assert!(rows(&t)[0].contains("taillight_l_L2  ->  taillight_l_L1 not renamed: the name is used by another entry there"), "{:?}", rows(&t));
    event(&a, &c, &[k], set("all", json!(true)));
    tree(&a, &c, &[k]);
    let o = event(&a, &c, &[k], click("apply"));
    let d = one_step(&c, &o, "Fix detail level names: Fix 30 names");
    assert_eq!(d.nodes[other].name, "taillight_l_L1");
}

#[test]
fn generated_lods_survive_a_rename_and_warn_on_a_scale() {
    let Some(s) = car() else { return };
    // extra_2's L0 is called extra_1_L0: its generated levels point at that name
    let mut p = Project::create(common::tmp("tools82").join("lod.upfit"), s).unwrap();
    let opts = upfit_lod::LodOptions { levels: vec![4], ..Default::default() };
    let plan = upfit_lod::plan_lods(p.scene(), &opts).unwrap();
    upfit_lod::generate_lods(&mut p, &plan, &Default::default()).unwrap();
    let s = p.scene().clone();
    let autos = upfit_lod::auto_lods(&s);
    assert!(!autos.is_empty() && upfit_lod::stale_lods(&s).is_empty());
    let misnamed = autos.iter().filter(|a| a.l0_node.is_some_and(|l| s.nodes[l].name == "extralight_1_L0")).count();
    println!("{} generated levels, {misnamed} from an L0 with a wrong name", autos.len());
    let a = load("tool_lod_rename");
    let d = {
        let mut d = s.clone();
        run(&a, &s, &[], json!({})).unwrap().edit.unwrap().apply(&mut d).unwrap();
        d
    };
    let bad: Vec<_> = upfit_lod::auto_lods(&d).into_iter().filter(|a| a.l0_node.is_none() || a.stale).map(|a| (a.name, a.info.source, a.l0_node.map(|l| (s.nodes[l].name.clone(), d.nodes[l].name.clone())))).collect();
    assert!(bad.is_empty(), "{bad:?}");

    let k = s.nodes[autos[0].node].parent.unwrap();
    let o = run(&load("tool_scale_to_size"), &s, &[k], json!({"size": 1, "unit": "m"})).unwrap();
    assert!(o.messages[0].text.contains("generated detail level"), "{:?}", o.messages);
    let mut d = s.clone();
    o.edit.unwrap().apply(&mut d).unwrap();
    assert!(!upfit_lod::stale_lods(&d).is_empty(), "the warning is true");
}

#[test]
fn scale_to_size_hits_the_size() {
    let Some(s) = car() else { return };
    let a = load("tool_scale_to_size");
    let size = |s: &Scene, n: usize, deep: bool| {
        let mut todo = vec![n];
        let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
        while let Some(i) = todo.pop() {
            todo.extend(s.nodes[i].children.iter().filter(|c| deep || s.nodes[**c].lod.is_some()));
            if s.nodes[i].mesh.is_some() && !s.nodes[i].name.contains("[COL]") {
                for p in world(s, i) {
                    (lo, hi) = (lo.min(p), hi.max(p));
                }
            }
        }
        hi - lo
    };
    let lamp = part(&s, "indicator_lf");
    let was = size(&s, lamp, true);
    let mut want = BTreeMap::new();
    want.insert("longest", 0.2 / was.max_element());
    want.insert("length", 0.2 / was.z);
    want.insert("width", 0.2 / was.x);
    want.insert("height", 0.2 / was.y);
    for (axis, f) in want {
        for (v, unit) in [(20.0, "cm"), (0.2, "m")] {
            let o = run(&a, &s, &[lamp], json!({"size": v, "unit": unit, "axis": axis})).unwrap();
            let mut d = s.clone();
            o.edit.unwrap().apply(&mut d).unwrap();
            assert!((size(&d, lamp, true) - was * f).abs().max_element() < 1e-4, "{axis} {unit}");
            assert!(d.world_transform(lamp).w_axis.abs_diff_eq(s.world_transform(lamp).w_axis, 1e-6), "about its own point");
        }
    }
    let l = id(&s, "indicator_lf_L0");
    let o = run(&a, &s, &[l], json!({"size": 20})).unwrap();
    let e = o.edit.as_ref().unwrap().label();
    assert!(e.starts_with("Scale to size: Scale indicator_lf to 14."), "{e}");
    one_step(&s, &o, &e);

    // with and without the parts attached to it; the collision goes with the part
    let b = part(&s, "bumper_f");
    let kid = s.nodes[b].children.iter().copied().find(|c| s.nodes[*c].name == "extra_1" && s.nodes[*c].kind == NodeKind::Compound).unwrap();
    let kl = s.nodes[kid].children.iter().copied().find(|c| s.nodes[*c].mesh.is_some()).unwrap();
    for deep in [true, false] {
        let o = run(&a, &s, &[b], json!({"size": 1.5, "unit": "m", "axis": "width", "children": deep})).unwrap();
        assert!(o.messages[0].text.contains("collision"), "{:?}", o.messages);
        let d = one_step(&s, &o, &o.edit.as_ref().unwrap().label());
        assert!((size(&d, b, deep).x - 1.5).abs() < 1e-3, "{}", size(&d, b, deep).x);
        assert_eq!(far(&world(&s, kl), &world(&d, kl)) < 1e-5, !deep, "attached parts");
    }

    let two = with_sirens().unwrap();
    for (sel, args, why) in [
        (vec![], json!({"size": 20}), "Select the part"),
        (vec![lamp, b], json!({"size": 20}), "Select one part"),
        (vec![lamp], json!({"size": 0}), "above 0"),
        (vec![lamp], json!({"size": 20000, "unit": "m"}), "Is the unit right"),
        (vec![id(&two, "siren1")], json!({"size": 5}), "shrunk on purpose"),
        (vec![id(&two, "platelight")], json!({"size": 5}), "no geometry"),
        (vec![id(&two, "bonnet [COL]")], json!({"size": 5, "axis": "longest"}), ""),
    ] {
        let o = run(&a, &two, &sel, args).unwrap();
        if !why.is_empty() {
            refused(&o, why);
        }
    }

    a.open_panel(DocView { scene: &s, selection: &[lamp], hidden: &[] }, "main").unwrap();
    assert!(rows(&tree(&a, &s, &[lamp]))[1].contains("type a size"));
    event(&a, &s, &[lamp], set("size", json!(20)));
    let r = rows(&tree(&a, &s, &[lamp]));
    assert!(r[0].contains("Now 9.3 x 13.1 x 3.5 cm") && r[1].contains("After 14.2 x 20.0 x 5.3 cm"), "{r:?}");
    let o = event(&a, &s, &[lamp], click("apply"));
    assert_eq!(o.edit.unwrap().label(), "Scale to size: Scale indicator_lf to 14.2 x 20.0 x 5.3 cm");
}

#[test]
fn siren_materials_go_to_the_top() {
    let Some(s) = with_sirens() else { return };
    let a = load("tool_siren_materials");
    let names = |s: &Scene| s.materials.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
    // what every submesh is made of, by name: must not change
    let used = |s: &Scene| s.meshes.iter().map(|m| m.submeshes.iter().map(|x| s.materials[x.material].name.clone()).collect::<Vec<_>>()).collect::<Vec<_>>();
    let o = run(&a, &s, &[], json!({})).unwrap();
    let d = one_step(&s, &o, "Siren materials to top: Move 6 light materials to the top");
    assert_eq!(names(&d)[0], "Default Material");
    assert_eq!(names(&d)[1..7], ["emissives 1", "emissives 2", "gauges emis", "emissives_glow2", "emissives_glow3", "emissives_glow"].map(common::car_tex));
    let rest = |v: Vec<String>| v.into_iter().filter(|n| !n.contains("emis") || *n == common::car_tex("taillight_emis")).collect::<Vec<_>>();
    assert_eq!(rest(names(&d)), rest(names(&s)), "the others keep their order");
    assert_eq!(used(&s), used(&d));
    assert!(run(&a, &d, &[], json!({})).unwrap().edit.is_none());

    assert_eq!(findings(&a, &s).len(), 2);
    let e = one_step(&s, &fix(&a, &s, "tool_siren_materials/below_glass"), "Siren materials to top: Move 2 light materials to the top");
    assert!(findings(&a, &e).is_empty());
    assert_eq!((names(&e)[1..3].to_vec(), used(&e)), (names(&d)[1..3].to_vec(), used(&s)));

    let bare = common::police_scene("car");
    let o = run(&a, &bare, &[], json!({"which": "sirens"})).unwrap();
    refused(&o, "no light materials");

    a.open_panel(DocView::new(&s), "main").unwrap();
    assert_eq!(rows(&tree(&a, &s, &[]))[0], common::car_tex("emissives 1 siren, place 41 -> 2"));
    event(&a, &s, &[], set("which", json!("sirens")));
    assert_eq!(rows(&tree(&a, &s, &[])).len(), 2);
    let o = event(&a, &s, &[], click("apply"));
    assert_eq!(hash(&one_step(&s, &o, "Siren materials to top: Move 2 light materials to the top")), hash(&e));
}
