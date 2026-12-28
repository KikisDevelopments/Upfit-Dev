//! The drawer / tray wizard (`addons/wizard_drawer`), loaded from its repo folder and
//! run on the sample car with a drawer and a tool case in the cargo area. After Apply the scene has
//! the structure of the `cargodoor` recipe, the exported `.yft` carries the joint record,
//! one action is one undo step, refusals change nothing, findings appear and Fix clears them.

mod common;

use glam::{Mat4, Vec3};
use serde_json::{json, Value};
use upfit_addons::{DocView, Limits, LoadedAddon, Outcome};
use upfit_project::Project;
use upfit_scene::edit::History;
use upfit_scene::edit_rig::prop;
use upfit_scene::{Mesh, Node, NodeKind, Scene, SubMesh};
use upfit_sdk::{CommandPlace, Overlay, PanelTree, UiEvent, Widget};

const ID: &str = "wizard_drawer";

fn load() -> LoadedAddon {
    let mut a = LoadedAddon::from_dir(&common::repo().join("addons").join(ID), Limits::default()).unwrap();
    a.set_edit_allowed(true);
    a
}

fn hash(s: &Scene) -> String {
    upfit_project::BlobHash::of(&serde_json::to_vec(s).unwrap()).hex()
}

fn id(s: &Scene, n: &str) -> usize {
    s.nodes.iter().position(|x| x.name == n).unwrap_or_else(|| panic!("no {n}"))
}

fn part(s: &Scene, n: &str) -> usize {
    s.nodes.iter().position(|x| x.name == n && x.kind == NodeKind::Compound).unwrap_or_else(|| panic!("no part {n}"))
}

/// A closed box of `size` with its middle at its own origin.
fn block(s: &mut Scene, name: &str, size: Vec3, parent: usize, at: Vec3) -> usize {
    let h = size * 0.5;
    let positions: Vec<[f32; 3]> = (0..8).map(|k| [if k & 1 == 0 { -h.x } else { h.x }, if k & 2 == 0 { -h.y } else { h.y }, if k & 4 == 0 { -h.z } else { h.z }]).collect();
    let indices = vec![0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5];
    let normals = Some(positions.iter().map(|p| Vec3::from(*p).normalize().to_array()).collect());
    let n = positions.len();
    // a material the car really exports with
    let material = s.meshes[s.nodes[part(s, "misc_g")].children.iter().find_map(|c| s.nodes[*c].mesh).unwrap()].submeshes[0].material;
    s.meshes.push(Mesh { name: name.into(), positions, normals, uvs: vec![vec![[0.0, 0.0]; n]; 2], submeshes: vec![SubMesh { material, start: 0, count: 36 }], indices, ..Default::default() });
    let mesh = Some(s.meshes.len() - 1);
    let local = s.world_transform(parent).inverse() * Mat4::from_translation(at);
    s.add_node(Node { mesh, local, ..Node::new(name, NodeKind::Mesh) }, Some(parent))
}

/// The sample car with `drawer_box` (90 x 22 x 70 cm) and `drawer_kit` in it. Also the two ids.
fn car() -> Option<(Scene, usize, usize)> {
    let path = common::sample("car.z3d")?;
    let z = upfit_z3d::Z3dFile::read(&path).unwrap();
    let mut s = upfit_z3d::project_to_scene(&z, &upfit_z3d::Project::load(&z)).clone_without_textures();
    let c = part(&s, "chassis");
    let a = block(&mut s, "drawer_box", Vec3::new(0.9, 0.22, 0.7), c, Vec3::new(0.0, 0.05, 1.75));
    let b = block(&mut s, "drawer_kit", Vec3::new(0.3, 0.1, 0.3), c, Vec3::new(0.2, 0.2, 1.7));
    Some((s, a, b))
}

fn view<'a>(s: &'a Scene, sel: &'a [usize]) -> DocView<'a> {
    DocView { scene: s, selection: sel, hidden: &[] }
}

fn run(a: &LoadedAddon, s: &Scene, sel: &[usize], args: Value) -> Outcome {
    a.run_command(view(s, sel), "apply", &args, None).unwrap()
}

/// Apply like the app does: one labelled undo step, undo gives the same document, also in a saved
/// and reopened project.
fn one_step(s: &Scene, o: &Outcome, label: &str) -> Scene {
    let e = o.edit.clone().unwrap_or_else(|| panic!("{label}: no edit, {:?}", o.messages));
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
    let dir = common::tmp("drawer90").join("car.upfit");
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

fn refused(o: &Outcome, needle: &str) {
    assert!(o.edit.is_none(), "{needle}: changed something, {:?}", o.messages);
    assert!(o.messages.iter().any(|m| m.text.contains(needle)), "{needle}: {:?}", o.messages);
}

fn world(s: &Scene, n: usize) -> Vec<Vec3> {
    let w = s.world_transform(n);
    s.meshes[s.nodes[n].mesh.unwrap()].positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect()
}

fn far(a: &[Vec3], b: &[Vec3]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| x.distance(*y)).fold(0.0, f32::max)
}

fn col(s: &Scene, d: usize) -> Vec<usize> {
    s.nodes[d].children.iter().copied().filter(|c| s.nodes[*c].name.contains("[COL]")).collect()
}

fn joint(s: &Scene, n: usize) -> Option<&str> {
    prop(&s.nodes[n], "upfit.joint")
}

/// Raw deflate (RFC 1951). This crate's tests have no `.yft` reader and no inflate at hand, and the
/// joint has to be read from the file that was written, not from the exporter's own report.
fn inflate(src: &[u8]) -> Vec<u8> {
    struct Bits<'a>(&'a [u8], usize);
    impl Bits<'_> {
        fn take(&mut self, n: usize) -> usize {
            (0..n).fold(0, |v, k| {
                let b = self.0[self.1 >> 3] >> (self.1 & 7) & 1;
                self.1 += 1;
                v | (b as usize) << k
            })
        }
    }
    /// (codes per length, symbols in code order)
    fn table(len: &[usize]) -> ([usize; 16], Vec<usize>) {
        let mut count = [0; 16];
        len.iter().for_each(|l| count[*l] += 1);
        count[0] = 0;
        let sym = (1..16).flat_map(|l| len.iter().enumerate().filter(move |x| *x.1 == l).map(|x| x.0)).collect();
        (count, sym)
    }
    fn code(b: &mut Bits, t: &([usize; 16], Vec<usize>)) -> usize {
        let (mut code, mut first, mut index) = (0usize, 0usize, 0usize);
        for n in &t.0[1..] {
            code |= b.take(1);
            if code < first + n {
                return t.1[index + code - first];
            }
            index += n;
            first = (first + n) << 1;
            code <<= 1;
        }
        panic!("bad code")
    }
    const LEN: [usize; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
    const DIST: [usize; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
    let (mut b, mut out) = (Bits(src, 0), Vec::new());
    loop {
        let last = b.take(1) == 1;
        let kind = b.take(2);
        if kind == 0 {
            let at = b.1.div_ceil(8);
            let n = u16::from_le_bytes([src[at], src[at + 1]]) as usize;
            out.extend_from_slice(&src[at + 4..at + 4 + n]);
            b.1 = (at + 4 + n) * 8;
        } else {
            let (lit, dist) = if kind == 1 {
                let l: Vec<usize> = (0..288).map(|k| if k < 144 { 8 } else if k < 256 { 9 } else if k < 280 { 7 } else { 8 }).collect();
                (table(&l), table(&[5; 30]))
            } else {
                let (nl, nd, nc) = (b.take(5) + 257, b.take(5) + 1, b.take(4) + 4);
                let mut l = vec![0; 19];
                for k in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15].into_iter().take(nc) {
                    l[k] = b.take(3);
                }
                let t = table(&l);
                let mut l: Vec<usize> = vec![];
                while l.len() < nl + nd {
                    let (v, n) = match code(&mut b, &t) {
                        16 => (*l.last().unwrap(), 3 + b.take(2)),
                        17 => (0, 3 + b.take(3)),
                        18 => (0, 11 + b.take(7)),
                        v => (v, 1),
                    };
                    l.extend(std::iter::repeat_n(v, n));
                }
                (table(&l[..nl]), table(&l[nl..]))
            };
            loop {
                match code(&mut b, &lit) {
                    256 => break,
                    c @ 0..=255 => out.push(c as u8),
                    c => {
                        let k = c - 257;
                        let n = LEN[k] + b.take(if (8..28).contains(&k) { k / 4 - 1 } else { 0 });
                        let k = code(&mut b, &dist);
                        let d = DIST[k] + b.take(if k > 3 { k / 2 - 1 } else { 0 });
                        for _ in 0..n {
                            out.push(out[out.len() - d]);
                        }
                    }
                }
            }
        }
        if last {
            return out;
        }
    }
}

/// What the written `.yft` says about a bone: min / max of its slide (metres) and of its hinge
/// (degrees), and whether it has a physics piece.
struct Record {
    slide: Option<([f32; 3], [f32; 3])>,
    hinge: Option<([f32; 3], [f32; 3])>,
    child: bool,
}

/// Base file and `_hi`. Record layout: slide (64 bytes, all 0 but tag, min, max) and hinge
/// (192 bytes, fixed words 1 and 3 after the tag).
fn exported(s: &Scene, bone: &str) -> Vec<Record> {
    let out = upfit_export::export_vehicle(s, &upfit_export::ExportOptions { name: "car".into(), ..Default::default() }).unwrap();
    let tag = upfit_export::rig::bone_tag(bone) as u32;
    let word = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let vec = |b: &[u8], o: usize| [0, 4, 8].map(|k| f32::from_bits(word(b, o + k)));
    out.files
        .iter()
        .filter(|x| x.0.ends_with(".yft"))
        .map(|(file, bytes)| {
            assert_eq!(&bytes[..4], b"RSC7");
            let b = inflate(&bytes[16..]);
            let mut r = Record { slide: None, hinge: None, child: false };
            for o in (0..b.len().saturating_sub(192)).step_by(16) {
                if word(&b, o) != 0 || word(&b, o + 4) != 0 || word(&b, o + 8) != tag {
                    continue;
                }
                let zero = (0..64).step_by(4).filter(|k| *k != 8 && !(0x20..0x2C).contains(k) && !(0x30..0x3C).contains(k)).all(|k| word(&b, o + k) == 0);
                let (lo, hi) = (vec(&b, o + 0x20), vec(&b, o + 0x30));
                if zero && lo != hi {
                    assert!(r.slide.replace((lo, hi)).is_none(), "two slides");
                } else if (word(&b, o + 0xC), word(&b, o + 0x10)) == (1, 3) {
                    let deg = |v: [f32; 3]| v.map(|x| (x.to_degrees() * 100.0).round() / 100.0 + 0.0);
                    assert!(r.hinge.replace((deg(vec(&b, o + 0x5C)), deg(vec(&b, o + 0x68)))).is_none(), "two hinges");
                }
            }
            let stats = out.report.files.iter().find(|f| f.file.trim_end_matches(".yft") == file.trim_end_matches(".yft")).unwrap();
            r.child = stats.physics_children.iter().any(|c| c.starts_with(&format!("{bone} (")));
            r
        })
        .collect()
}

fn findings(a: &LoadedAddon, s: &Scene) -> Vec<String> {
    a.check_findings(DocView::new(s)).unwrap().iter().map(|f| f.check.trim_start_matches("wizard_drawer/").to_string()).collect()
}

/// Press Fix on the only finding.
fn fix(a: &LoadedAddon, s: &Scene, label: &str) -> Scene {
    let f = a.check_findings(DocView::new(s)).unwrap();
    assert_eq!(f.len(), 1, "{:?}", f.iter().map(|x| &x.check).collect::<Vec<_>>());
    let x = a.fix_for(DocView::new(s), &f[0]).unwrap().expect("a fix");
    one_step(s, &a.run_fix(DocView::new(s), &x).unwrap(), &format!("Drawer wizard: {label}"))
}

fn set_joint(s: &mut Scene, n: usize, v: Option<&str>) {
    s.nodes[n].props.retain(|p| p.0 != "upfit.joint");
    if let Some(v) = v {
        s.nodes[n].props.push(("upfit.joint".into(), v.into()));
    }
}

#[test]
fn a_drawer_has_the_structure_of_the_recipe_and_exports_a_slide() {
    let Some((s, a, b)) = car() else { return };
    let w = load();
    assert!(findings(&w, &s).is_empty(), "nothing to say about a car without a drawer");
    let o = run(&w, &s, &[a, b], json!({"cm": 45}));
    let d = one_step(&s, &o, "Drawer wizard: drawer_box");
    let g = id(&d, "cargodoor");
    assert_eq!(o.select, Some(vec![g]));
    assert_eq!((d.nodes[g].kind, d.nodes[g].parent), (NodeKind::Dummy, Some(part(&d, "chassis"))));
    let c = col(&d, g);
    assert_eq!((c.len(), d.nodes[c[0]].name.as_str()), (1, "cargodoor [COL]"));
    assert_eq!((d.nodes[a].parent, d.nodes[b].parent, d.nodes[g].children.len()), (Some(g), Some(g), 3));
    assert_eq!(joint(&d, g), Some("slide Y,-0.45,0"));
    // nothing moved, the dummy is straight and in the middle, the box is round both parts
    for n in [a, b] {
        assert!(far(&world(&s, n), &world(&d, n)) < 1e-5);
    }
    let m = d.world_transform(g);
    assert!(m.abs_diff_eq(Mat4::from_translation(Vec3::new(0.0, 0.095, 1.75)), 1e-4), "{m}");
    let p = world(&d, c[0]);
    let (lo, hi) = p.iter().fold((Vec3::MAX, Vec3::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    assert!(lo.abs_diff_eq(Vec3::new(-0.45, -0.06, 1.4), 1e-4) && hi.abs_diff_eq(Vec3::new(0.45, 0.25, 2.1), 1e-4), "{lo} {hi}");
    let r = exported(&d, "cargodoor");
    assert_eq!(r.len(), 2, "base and _hi");
    for r in r {
        assert_eq!(r.slide, Some(([0.0, -0.45, 0.0], [0.0; 3])));
        assert!(r.hinge.is_none() && r.child);
    }
    assert!(findings(&w, &d).is_empty());
}

#[test]
fn every_way_and_hinge_gives_the_joint_it_says() {
    let Some((s, a, _)) = car() else { return };
    let w = load();
    let made = |args: Value| {
        let mut d = s.clone();
        run(&w, &s, &[a], args).edit.unwrap().apply(&mut d).unwrap();
        let g = id(&d, "cargodoor");
        (joint(&d, g).unwrap().to_string(), d.world_transform(g).w_axis.truncate())
    };
    for (way, j) in [("rear", "slide Y,-0.5,0"), ("front", "slide Y,0,0.5"), ("left", "slide X,-0.5,0"), ("right", "slide X,0,0.5"), ("up", "slide Z,0,0.5"), ("down", "slide Z,-0.5,0"), ("part", "slide Y,0,0.5")] {
        assert_eq!(made(json!({"way": way})).0, j, "{way}");
    }
    let b = exported(&s, "boot");
    assert_eq!(b[0].hinge, Some(([-75.0, 0.0, 0.0], [0.0; 3])), "the reader finds the car's own boot hinge");
    // the box is 0.9 x 0.22 x 0.7 round (0, 0.05, 1.75); left = the driver's side = +X here
    for (axis, edge, j, at) in [
        ("X", "rear_bottom", "X,0,90", [0.0, -0.06, 2.1]),
        ("X", "front_top", "X,-90,0", [0.0, 0.16, 1.4]),
        ("Z", "rear_left", "Z,-90,0", [0.45, 0.05, 2.1]),
        ("Z", "front_right", "Z,0,90", [-0.45, 0.05, 1.4]),
        ("Y", "left_bottom", "Y,-90,0", [0.45, -0.06, 1.75]),
        ("Z", "middle", "Z,0,90", [0.0, 0.05, 1.75]),
    ] {
        let (got, p) = made(json!({"motion": "swing", "axis": axis, "edge": edge}));
        assert!(p.abs_diff_eq(Vec3::from(at), 1e-4), "{axis} {edge}: {p}");
        assert_eq!(got, j, "{axis} {edge}: out or up");
        // the choice of the user wins
        assert_eq!(made(json!({"motion": "swing", "axis": axis, "edge": edge, "turn": "neg", "deg": 30})).0, format!("{axis},-30,0"));
    }
}

#[test]
fn a_tray_exports_a_hinge() {
    let Some((s, a, _)) = car() else { return };
    let w = load();
    let d = one_step(&s, &run(&w, &s, &[a], json!({"motion": "swing", "axis": "Z", "edge": "rear_left", "deg": 80})), "Drawer wizard: drawer_box");
    assert_eq!(joint(&d, id(&d, "cargodoor")), Some("Z,-80,0"));
    for r in exported(&d, "cargodoor") {
        assert!(r.slide.is_none() && r.child);
        assert_eq!(r.hinge, Some(([0.0, 0.0, -80.0], [0.0; 3])));
    }
}

#[test]
fn a_second_run_edits_and_remove_gives_the_parts_back() {
    let Some((s, a, b)) = car() else { return };
    let w = load();
    let d = one_step(&s, &run(&w, &s, &[a], json!({})), "Drawer wizard: drawer_box");
    let nodes = d.nodes.len();
    // from the part, the dummy or its collision
    let g = id(&d, "cargodoor");
    for sel in [a, g, col(&d, g)[0]] {
        let e = one_step(&d, &run(&w, &d, &[sel], json!({"cm": 80})), "Drawer wizard: drawer_box");
        assert_eq!((e.nodes.len(), joint(&e, id(&e, "cargodoor"))), (nodes, Some("slide Y,-0.8,0")));
        assert_eq!(e.nodes.iter().filter(|n| n.name.starts_with("cargodoor")).count(), 2);
    }
    // slide -> swing moves the axis point only
    let e = one_step(&d, &run(&w, &d, &[g], json!({"motion": "swing", "axis": "X", "edge": "front_bottom", "deg": 60})), "Drawer wizard: drawer_box");
    let h = id(&e, "cargodoor");
    assert!(e.world_transform(h).w_axis.truncate().abs_diff_eq(Vec3::new(0.0, -0.06, 1.4), 1e-4));
    assert!(far(&world(&d, a), &world(&e, a)) < 1e-5);
    assert!(far(&world(&d, col(&d, g)[0]), &world(&e, col(&e, h)[0])) < 1e-4);
    assert_eq!((joint(&e, h), col(&e, h).len()), (Some("X,-60,0"), 1));

    // a second drawer: refused, then added to the first
    refused(&run(&w, &d, &[b], json!({})), "already has a cargodoor");
    let j = one_step(&d, &run(&w, &d, &[b], json!({"join": true})), "Drawer wizard: drawer_box");
    let g2 = id(&j, "cargodoor");
    assert_eq!((j.nodes[b].parent, col(&j, g2).len(), joint(&j, g2)), (Some(g2), 1, Some("slide Y,-0.5,0")));

    // remove: plain parts under the old parent, nothing of the wizard left
    let o = w.run_command(view(&j, &[g2]), "remove", &Value::Null, None).unwrap();
    let r = one_step(&j, &o, "Drawer wizard: Remove drawer_box");
    assert_eq!(r.nodes.len(), s.nodes.len());
    assert!(!r.nodes.iter().any(|n| n.name.starts_with("cargodoor") || n.props.iter().any(|p| p.0.starts_with("upfit.drawer"))));
    for n in ["drawer_box", "drawer_kit"] {
        let (x, y) = (id(&s, n), id(&r, n));
        assert_eq!(r.nodes[y].parent, Some(part(&r, "chassis")));
        assert!(far(&world(&s, x), &world(&r, y)) < 1e-5);
    }
}

#[test]
fn it_refuses_what_cannot_be_a_drawer() {
    let Some((s, a, b)) = car() else { return };
    let w = load();
    let before = hash(&s);
    refused(&run(&w, &s, &[], json!({})), "Select the equipment");
    refused(&run(&w, &s, &[part(&s, "boot")], json!({})), "the car's own boot");
    refused(&run(&w, &s, &[a, part(&s, "chassis")], json!({})), "the car's own chassis");
    refused(&run(&w, &s, &[part(&s, "misc_h")], json!({})), "holds the car's own");
    refused(&run(&w, &s, &[id(&s, "platelight")], json!({})), "has no geometry");
    refused(&run(&w, &s, &[part(&s, "misc_d Bug Deflector")], json!({})), "not part of the exported car");
    refused(&run(&w, &s, &[a], json!({"trigger": "door_dside_r"})), "already has a door_dside_r");
    refused(&run(&w, &s, &[a], json!({"cm": 0})), "distance between");
    refused(&run(&w, &s, &[a], json!({"motion": "swing", "deg": 0})), "angle between");
    refused(&w.run_command(view(&s, &[a]), "remove", &Value::Null, None).unwrap(), "Select the drawer first");
    let mut full = s.clone();
    let c = part(&full, "chassis");
    let mut k = 0;
    while upfit_export::rig::Rig::build(&full).bones.len() < 128 {
        full.add_node(Node::new(format!("spare_{k}"), NodeKind::Dummy), Some(c));
        k += 1;
    }
    refused(&run(&w, &full, &[a, b], json!({})), "128");
    assert_eq!(hash(&s), before);
}

#[test]
fn detail_levels_axes_and_a_part_on_the_boot() {
    let Some((s, a, _)) = car() else { return };
    let w = load();
    // misc_c hangs on the boot: it goes under the chassis, else the boot carries it along
    let m = part(&s, "misc_c");
    assert_eq!(s.nodes[m].parent, Some(part(&s, "boot")));
    let d = one_step(&s, &run(&w, &s, &[a, m], json!({})), "Drawer wizard: drawer_box");
    let levels = |s: &Scene, n: usize| s.nodes[n].children.iter().filter(|c| s.nodes[**c].mesh.is_some()).count();
    assert_eq!((levels(&d, m), d.nodes[m].parent), (3, Some(id(&d, "cargodoor"))));
    assert!(findings(&w, &d).is_empty());
    let r = w.run_command(view(&d, &[m]), "remove", &Value::Null, None).unwrap();
    let r = one_step(&d, &r, "Drawer wizard: Remove drawer_box");
    assert_eq!(r.nodes[part(&r, "misc_c")].parent, Some(part(&r, "boot")), "back on the boot");
    // contents keep only L0, the axes go to the middle, geometry stays
    let l0 = |s: &Scene, n: usize| *s.nodes[n].children.iter().find(|c| s.nodes[**c].lod.is_some_and(|l| l.mask == 1)).unwrap();
    let e = one_step(&s, &run(&w, &s, &[a, m], json!({"lods": "contents", "straighten": true})), "Drawer wizard: drawer_box");
    let n = part(&e, "misc_c");
    assert_eq!(levels(&e, n), 1);
    assert!(far(&world(&s, l0(&s, m)), &world(&e, l0(&e, n))) < 1e-4);
    assert!(e.world_transform(n).w_axis.truncate().distance(Vec3::new(-0.614, 0.116, 2.52)) < 0.01);
    // left where it is: carried by the boot, which is a finding with a safe fix
    let k = one_step(&s, &run(&w, &s, &[m], json!({"hang": "keep"})), "Drawer wizard: misc_c");
    assert_eq!(findings(&w, &k), ["structure"]);
    let k2 = fix(&w, &k, "Hang cargodoor on the chassis");
    assert!(findings(&w, &k2).is_empty());
    assert_eq!(k2.nodes[id(&k2, "cargodoor")].parent, Some(part(&k2, "chassis")));
}

#[test]
fn findings_and_their_fixes() {
    let Some((s, a, _)) = car() else { return };
    let w = load();
    let mut d = s.clone();
    run(&w, &s, &[a], json!({})).edit.unwrap().apply(&mut d).unwrap();
    let g = id(&d, "cargodoor");

    let mut x = d.clone();
    x.nodes[g].name = "tray_one".into();
    assert_eq!(findings(&w, &x), ["name"]);
    assert!(findings(&w, &fix(&w, &x, "Rename tray_one to cargodoor")).is_empty());

    // no collision: added, and only then it is exported as a moving piece
    let o = run(&w, &s, &[a], json!({"col": "none"}));
    let mut x = s.clone();
    o.edit.unwrap().apply(&mut x).unwrap();
    assert_eq!(findings(&w, &x), ["structure"]);
    assert!(exported(&x, "cargodoor").iter().all(|r| r.slide.is_none() && !r.child));
    let y = fix(&w, &x, "Collision box for cargodoor");
    assert!(findings(&w, &y).is_empty());
    assert!(exported(&y, "cargodoor").iter().all(|r| r.slide.is_some() && r.child));

    for v in [None, Some("slide Y,0,0"), Some("X,0,0")] {
        let mut x = d.clone();
        set_joint(&mut x, g, v);
        assert_eq!(findings(&w, &x), ["travel"], "{v:?}");
        let f = &w.check_findings(DocView::new(&x)).unwrap()[0];
        assert!(w.fix_for(DocView::new(&x), f).unwrap().is_none(), "no safe distance to guess");
    }

    // 4 degrees off is fine; 20 is not, and Fix gives what the export wrote before
    for (deg, axis) in [(4.0f32, false), (20.0, true), (160.0, true)] {
        let mut x = d.clone();
        x.nodes[g].local *= Mat4::from_rotation_y(deg.to_radians());
        assert_eq!(findings(&w, &x), if axis { vec!["axis"] } else { vec![] }, "{deg}");
        if axis {
            let y = fix(&w, &x, "Set the axes of cargodoor straight");
            assert!(findings(&w, &y).is_empty());
            assert!(far(&world(&x, a), &world(&y, a)) < 1e-4, "the equipment stays");
            let (p, q) = (exported(&x, "cargodoor"), exported(&y, "cargodoor"));
            for (p, q) in p.iter().zip(&q) {
                assert_eq!(p.slide, q.slide, "{deg}");
            }
            assert_eq!(joint(&y, id(&y, "cargodoor")), Some(if deg < 90.0 { "slide Y,-0.5,0" } else { "slide Y,0,0.5" }));
        }
    }

    // a dummy without equipment
    let mut x = s.clone();
    let c = part(&x, "chassis");
    let mut n = Node::new("cargodoor", NodeKind::Dummy);
    n.props.push(("upfit.joint".into(), "slide Y,-0.5,0".into()));
    let e = x.add_node(n, Some(c));
    assert_eq!(findings(&w, &x), ["structure"]);
    // the recipe by hand: the wizard takes it over, but does not take it apart
    let t = one_step(&x, &run(&w, &x, &[e, a], json!({"cm": 30})), "Drawer wizard: cargodoor");
    assert_eq!((t.nodes[a].parent, joint(&t, e), col(&t, e).len()), (Some(e), Some("slide Y,-0.3,0"), 1));
    assert!(findings(&w, &t).is_empty());
    refused(&w.run_command(view(&t, &[e]), "remove", &Value::Null, None).unwrap(), "not made by this wizard");
}

fn tree(a: &LoadedAddon, s: &Scene, sel: &[usize]) -> PanelTree {
    a.panel_tree(view(s, sel), "main").unwrap()
}

/// The host refuses a button that the last drawn window had switched off, so draw it first.
fn click(a: &LoadedAddon, s: &Scene, sel: &[usize], id: &str) -> Outcome {
    tree(a, s, sel);
    a.send_event(view(s, sel), "main", &UiEvent::Clicked { id: id.into() }).unwrap()
}

fn set(a: &LoadedAddon, s: &Scene, sel: &[usize], id: &str, v: Value) {
    tree(a, s, sel);
    a.send_event(view(s, sel), "main", &UiEvent::Changed { id: id.into(), value: v }).unwrap();
}

fn text(t: &PanelTree) -> String {
    serde_json::to_string(t).unwrap()
}

#[test]
fn the_window_walks_through_the_steps() {
    let Some((s, a, b)) = car() else { return };
    let w = load();
    let c = &w.commands()[0];
    for p in [CommandPlace::Tools, CommandPlace::Node, CommandPlace::Modify] {
        assert!(c.offered_in(p));
    }
    assert!((0..s.nodes.len()).all(|n| !LoadedAddon::command_fits(&w.commands()[2], &s, n)), "the command line one is in no menu");
    let open = |s: &Scene, sel: &[usize]| {
        assert_eq!(w.run_command(view(s, sel), "open", &Value::Null, None).unwrap().open, ["main"]);
        w.open_panel(view(s, sel), "main").unwrap();
    };
    // nothing selected: the reason, and no way on
    open(&s, &[]);
    assert!(text(&tree(&w, &s, &[])).contains("Step 1 of 5"));
    assert!(matches!(tree(&w, &s, &[]).find("next"), Some(Widget::Button { enabled: false, .. })));

    let sel = [a, b];
    open(&s, &sel);
    assert!(text(&tree(&w, &s, &sel)).contains("70 x 90 x 22 cm"));
    click(&w, &s, &sel, "next");
    assert!(text(&tree(&w, &s, &sel)).contains("door_dside_r) - in use"));
    set(&w, &s, &sel, "trigger", json!("boot"));
    assert!(matches!(tree(&w, &s, &sel).find("next"), Some(Widget::Button { enabled: false, .. })), "a used name goes no further");
    set(&w, &s, &sel, "trigger", json!("cargodoor"));
    click(&w, &s, &sel, "next");
    set(&w, &s, &sel, "cm", json!(60));
    // from here on another selection changes nothing
    let other = [part(&s, "boot")];
    assert!(text(&tree(&w, &s, &other)).contains("Step 3 of 5: How does it move? - drawer_box"));
    let v = w.viewport(view(&s, &other), "main").unwrap();
    // the blue box is the grey one 60 cm further back (+Z here)
    let ends = |c: &str| -> Vec<Vec3> { v.overlays.iter().filter_map(|o| if let Overlay::Line { from, color, .. } = o { (color == c).then(|| Vec3::from(from.point.unwrap())) } else { None }).collect() };
    let (shut, out) = (ends("#B8C0CC"), ends("#4C8DFF"));
    assert_eq!((shut.len(), out.len()), (12, 12));
    assert!(shut.iter().zip(&out).all(|(p, q)| q.abs_diff_eq(*p + Vec3::new(0.0, 0.0, 0.6), 1e-4)));
    assert!(v.display.iter().all(|d| d.ghost && d.node != a && d.node != b));
    // a distance that is still being dragged: the blue box is there already, and nothing of it is kept
    let drag = w.viewport_preview(view(&s, &other), "main", "cm", &json!(85)).unwrap();
    let at = |v: &upfit_sdk::ViewportRequest| -> Vec<Vec3> { v.overlays.iter().filter_map(|o| if let Overlay::Line { from, color, .. } = o { (color == "#4C8DFF").then(|| Vec3::from(from.point.unwrap())) } else { None }).collect() };
    assert!(shut.iter().zip(&at(&drag)).all(|(p, q)| q.abs_diff_eq(*p + Vec3::new(0.0, 0.0, 0.85), 1e-4)));
    assert_eq!((at(&w.viewport(view(&s, &other), "main").unwrap()), &drag.display), (out, &v.display));
    assert!(w.viewport_preview(view(&s, &other), "main", "cm", &json!(-5)).is_err());
    set(&w, &s, &sel, "motion", json!("swing"));
    set(&w, &s, &sel, "axis", json!("Z"));
    let t = text(&tree(&w, &s, &sel));
    assert!(t.contains("Rear left corner") && !t.contains("Rear edge, top"), "{t}");
    // a point picked in the view becomes the hinge
    click(&w, &s, &sel, "pick");
    assert!(w.viewport(view(&s, &sel), "main").unwrap().pick.is_some());
    w.send_event(view(&s, &sel), "main", &UiEvent::Picked { id: "point".into(), node: None, point: Some([0.4, 0.0, 2.0]) }).unwrap();
    assert!(w.viewport(view(&s, &sel), "main").unwrap().pick.is_none());
    click(&w, &s, &sel, "next");
    tree(&w, &s, &sel);
    click(&w, &s, &sel, "next");
    let t = text(&tree(&w, &s, &sel));
    for x in ["New dummy cargodoor", "Attach drawer_box", "Attach drawer_kit", "Collision box", "Joint"] {
        assert!(t.contains(x), "{x}: {t}");
    }
    let o = click(&w, &s, &sel, "apply");
    let d = one_step(&s, &o, "Drawer wizard: drawer_box");
    assert_eq!(o.close, ["main"]);
    let g = id(&d, "cargodoor");
    assert!(d.world_transform(g).w_axis.truncate().abs_diff_eq(Vec3::new(0.4, 0.0, 2.0), 1e-4));

    // opened on a finished drawer: its values, straight at the motion
    let sel = [a];
    open(&d, &sel);
    let t = tree(&w, &d, &sel);
    assert!(text(&t).contains("Step 3 of 5"));
    assert_eq!((t.find("axis").unwrap().value(), t.find("deg").unwrap().value(), t.find("edge").unwrap().value()), (Some(json!("Z")), Some(json!(90.0)), Some(json!("keep"))));
    set(&w, &d, &sel, "deg", json!(45));
    click(&w, &d, &sel, "next");
    click(&w, &d, &sel, "next");
    let e = one_step(&d, &click(&w, &d, &sel, "apply"), "Drawer wizard: drawer_box");
    assert_eq!(e.nodes.len(), d.nodes.len());
    open(&d, &sel);
    one_step(&d, &click(&w, &d, &sel, "remove"), "Drawer wizard: Remove drawer_box");

    // another part, name taken: the button adds it to the drawer
    let mut one = s.clone();
    run(&w, &s, &[a], json!({})).edit.unwrap().apply(&mut one).unwrap();
    let sel = [b];
    open(&one, &sel);
    click(&w, &one, &sel, "next");
    assert!(tree(&w, &one, &sel).find("join").is_some());
    click(&w, &one, &sel, "join");
    let t = text(&tree(&w, &one, &sel));
    assert!(t.contains("Step 3 of 5"), "{t}");
    let r = one_step(&one, &{ click(&w, &one, &sel, "next"); click(&w, &one, &sel, "next"); click(&w, &one, &sel, "apply") }, "Drawer wizard: drawer_box");
    assert_eq!(r.nodes[b].parent, r.nodes[a].parent);
}
