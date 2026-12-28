//! The light-bar install wizard (`addons/wizard_lightbar`), loaded from its repo folder
//! and driven like the app does it. The bars are made here (a box with eight lens quads); the car is
//! a box too, and the sample car where the sample is on disk.

mod common;

use std::f32::consts::PI;
use std::path::PathBuf;

use glam::{Mat4, Vec3};
use serde_json::{json, Value};
use upfit_addons::{AddonError, DocView, Limits, LoadedAddon, Outcome};
use upfit_library::{AssetDraft, Attach, Credits, Library, Section};
use upfit_meta::carcols::SirenSetting;
use upfit_project::Project;
use upfit_scene::edit::History;
use upfit_scene::{LodLevel, LodSlot, Material, Mesh, Node, NodeKind, Scene, Space, SubMesh};
use upfit_sdk::{CommandPlace, PanelTree, UiEvent, Widget};

fn load() -> LoadedAddon {
    let mut a = LoadedAddon::from_dir(&common::repo().join("addons/wizard_lightbar"), Limits::default()).unwrap();
    a.set_edit_allowed(true);
    a
}

fn hash(s: &Scene) -> String {
    upfit_project::BlobHash::of(&serde_json::to_vec(s).unwrap()).hex()
}

// ------------------------------------------------------------------------------- synthetic parts

fn mesh(name: &str, material: usize, quads: &[[[f32; 3]; 4]]) -> Mesh {
    let positions: Vec<[f32; 3]> = quads.iter().flatten().copied().collect();
    let indices: Vec<u32> = (0..quads.len() as u32).flat_map(|q| [0, 1, 2, 0, 2, 3].map(|k| q * 4 + k)).collect();
    Mesh { name: name.into(), submeshes: vec![SubMesh { material, start: 0, count: indices.len() as u32 }], positions, indices, ..Default::default() }
}

fn boxq(lo: [f32; 3], hi: [f32; 3]) -> Vec<[[f32; 3]; 4]> {
    let p = |i: usize| [[lo[0], hi[0]][i & 1], [lo[1], hi[1]][i >> 1 & 1], [lo[2], hi[2]][i >> 2]];
    [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]].iter().map(|q: &[usize; 4]| q.map(p)).collect()
}

/// Name, centre (+X = the car's left, -Z = front) and direction of the eight lenses.
const LENSES: [(&str, [f32; 3], f32); 8] = [
    ("lens_a", [0.36, 0.0, -0.152], 0.0),
    ("lens_b", [0.0, 0.0, -0.152], 0.0),
    ("lens_c", [-0.36, 0.0, -0.152], 0.0),
    ("lens_d", [0.36, 0.0, 0.152], PI),
    ("lens_e", [0.0, 0.0, 0.152], PI),
    ("lens_f", [-0.36, 0.0, 0.152], PI),
    ("lens_g", [0.602, 0.0, 0.0], PI / 2.0),
    ("lens_h", [-0.602, 0.0, 0.0], -PI / 2.0),
];

fn lens(c: [f32; 3]) -> [[f32; 3]; 4] {
    let [x, y, z] = c;
    if z.abs() > 0.1 {
        [[x - 0.13, y - 0.025, z], [x + 0.13, y - 0.025, z], [x + 0.13, y + 0.025, z], [x - 0.13, y + 0.025, z]]
    } else {
        [[x, y - 0.025, z - 0.1], [x, y - 0.025, z + 0.1], [x, y + 0.025, z + 0.1], [x, y + 0.025, z - 0.1]]
    }
}

fn materials() -> Vec<Material> {
    [("bar_paint", "vehicle_paint1"), ("bar_lens", "vehicle_lightsemissive")]
        .map(|(n, s)| {
            let mut m = Material::named(n);
            m.shader = Some(s.into());
            m
        })
        .to_vec()
}

fn add_mesh(s: &mut Scene, name: &str, m: Mesh, parent: Option<usize>) -> usize {
    s.meshes.push(m);
    s.add_node(Node { mesh: Some(s.meshes.len() - 1), ..Node::new(name, NodeKind::Mesh) }, parent)
}

/// `one` = all lenses in one mesh with two detail levels.
fn bar(one: bool) -> (Scene, usize) {
    let mut s = Scene { name: "bar".into(), space: Space::ZModeler, materials: materials(), ..Default::default() };
    let top = s.add_node(Node::new("test_bar", NodeKind::Dummy), None);
    add_mesh(&mut s, "bar_body", mesh("bar_body", 0, &boxq([-0.6, -0.045, -0.15], [0.6, 0.045, 0.15])), Some(top));
    if one {
        let part = s.add_node(Node::new("lenses", NodeKind::Compound), Some(top));
        for (l, name) in ["lenses_L0", "lenses_L1"].iter().enumerate() {
            // the lower level lists the lenses the other way round, so face numbers do not fit
            let mut q: Vec<_> = LENSES.iter().map(|x| lens(x.1)).collect();
            if l == 1 {
                q.reverse();
            }
            let n = add_mesh(&mut s, name, mesh(name, 1, &q), Some(part));
            s.nodes[n].lod = Some(LodSlot { mask: 1 << l, level: LodLevel::L(l as u8) });
        }
    } else {
        for (n, c, _) in LENSES {
            add_mesh(&mut s, n, mesh(n, 1, &[lens(c)]), Some(top));
        }
    }
    (s, top)
}

/// Chassis at the origin with a body whose roof is at `ROOF`, 0.4 m long bonnet lower down.
const ROOF: f32 = 1.4;
fn car() -> Scene {
    let mut s = Scene { name: "car".into(), space: Space::ZModeler, materials: materials(), ..Default::default() };
    let c = s.add_node(Node::new("chassis", NodeKind::Dummy), None);
    let mut q = boxq([-0.9, 0.0, -2.4], [0.9, 0.9, 2.4]);
    q.extend(boxq([-0.7, 0.9, -0.8], [0.7, ROOF, 1.4]));
    add_mesh(&mut s, "body", mesh("body", 0, &q), Some(c));
    s
}

/// A library with the plain bar, the one-mesh bar and a bar that brings two sirens in wrong order.
fn library() -> PathBuf {
    let dir = common::tmp("lib91").join("library");
    let lib = Library::create(&dir, "test").unwrap();
    let draft = |name: &str, bone: &str| AssetDraft {
        name: name.into(),
        section: Section::Universal,
        category: "lightbar".into(),
        attach: Some(Attach { bone: bone.into(), ..Default::default() }),
        credits: Credits { author: "Bar Author".into(), credit_line: format!("{name} by Bar Author"), ..Default::default() },
        ..Default::default()
    };
    let (s, top) = bar(false);
    lib.save_part(&s, &[top], draft("Eight", "roof")).unwrap();
    // the same without a top node: ten loose parts
    let mut loose = Scene { name: "loose".into(), space: Space::ZModeler, materials: s.materials.clone(), meshes: s.meshes.clone(), ..Default::default() };
    let roots: Vec<usize> = (1..s.nodes.len()).map(|i| loose.add_node(Node { mesh: s.nodes[i].mesh, ..Node::new(&s.nodes[i].name, NodeKind::Mesh) }, None)).collect();
    lib.save_part(&loose, &roots, draft("Loose", "chassis")).unwrap();
    let (s, top) = bar(true);
    lib.save_part(&s, &[top], draft("OneMesh", "chassis")).unwrap();
    let (mut s, top) = bar(false);
    for (n, to) in [("lens_a", "siren2"), ("lens_c", "siren1")] {
        let i = id(&s, n);
        s.nodes[i].name = to.into();
    }
    let mut t = SirenSetting::default();
    t.resize(20);
    (t.sirens[0].color, t.sirens[0].flashiness.sequencer) = (0xFF00_00FF, 7);
    (t.sirens[1].color, t.sirens[1].flashiness.sequencer) = (0xFFFF_0000, 9);
    set_setting(&mut s, &t);
    lib.save_part(&s, &[top], draft("WithSirens", "chassis")).unwrap();
    lib.save_part(&car(), &[0], AssetDraft { name: "Console".into(), section: Section::Universal, category: "console".into(), ..Default::default() }).unwrap();
    dir
}

// --------------------------------------------------------------------------------------- driving

fn id(s: &Scene, n: &str) -> usize {
    s.nodes.iter().position(|x| x.name == n).unwrap_or_else(|| panic!("no {n}: {:?}", s.nodes.iter().map(|n| &n.name).collect::<Vec<_>>()))
}

fn view<'a>(s: &'a Scene, sel: &'a [usize]) -> DocView<'a> {
    DocView { scene: s, selection: sel, hidden: &[] }
}

/// An open wizard on one document. Every step reads the panel and the view again, like the app.
struct Wiz<'a> {
    a: LoadedAddon,
    s: &'a Scene,
    sel: Vec<usize>,
}

impl<'a> Wiz<'a> {
    fn open(a: LoadedAddon, s: &'a Scene, node: Option<usize>) -> Wiz<'a> {
        let o = a.run_command(DocView::new(s), "open", &Value::Null, node).unwrap();
        assert_eq!((o.open, o.edit.is_none()), (vec!["main".to_string()], true));
        a.open_panel(DocView::new(s), "main").unwrap();
        let w = Wiz { a, s, sel: vec![] };
        w.tree();
        w
    }
    fn tree(&self) -> PanelTree {
        let t = self.a.panel_tree(view(self.s, &self.sel), "main").unwrap();
        self.a.viewport(view(self.s, &self.sel), "main").unwrap();
        t
    }
    fn send(&self, e: UiEvent) -> Result<Outcome, AddonError> {
        let r = self.a.send_event(view(self.s, &self.sel), "main", &e);
        if let Ok(o) = &r {
            if o.edit.is_none() {
                self.tree();
            }
        }
        r
    }
    fn set(&self, id: &str, value: Value) -> &Self {
        let o = self.send(UiEvent::Changed { id: id.into(), value }).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(o.edit.is_none(), "{id} changed the model");
        self
    }
    fn click(&self, id: &str) -> &Self {
        let o = self.send(UiEvent::Clicked { id: id.into() }).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(o.edit.is_none(), "{id} changed the model");
        self
    }
    fn pick(&self, id: &str, node: usize, p: [f32; 3]) -> &Self {
        let o = self.send(UiEvent::Picked { id: id.into(), node: Some(node), point: Some(p) }).unwrap();
        assert!(o.edit.is_none());
        self
    }
    fn apply(&self) -> Outcome {
        self.click("step5");
        self.send(UiEvent::Clicked { id: "apply".into() }).unwrap()
    }
    fn rows(&self) -> Vec<String> {
        match self.tree().find("rows") {
            Some(Widget::List { items, .. }) => items.iter().map(|i| format!("{}: {}", i.label, i.detail)).collect(),
            x => panic!("no list: {x:?}"),
        }
    }
    /// (key, label) of the rows
    fn keys(&self) -> Vec<(String, String)> {
        match self.tree().find("rows") {
            Some(Widget::List { items, .. }) => items.iter().map(|i| (i.id.clone(), i.label.clone())).collect(),
            x => panic!("no list: {x:?}"),
        }
    }
    fn texts(&self) -> String {
        self.tree().all().iter().map(|w| w.caption().to_string()).collect::<Vec<_>>().join("\n")
    }
    fn overlays(&self) -> Vec<Value> {
        let v = json!(self.a.viewport(view(self.s, &self.sel), "main").unwrap());
        v["overlays"].as_array().cloned().unwrap_or_default()
    }
    /// The green outline: lowest and highest corner.
    fn outline(&self) -> (Vec3, Vec3) {
        let p: Vec<Vec3> = self.overlays().iter().filter(|o| o["type"] == "line" && o["color"] == "#4CD07D").take(12).flat_map(|o| ["from", "to"].map(|k| v3(&o[k]["point"]))).collect();
        assert_eq!(p.len(), 24, "no outline");
        (p.iter().copied().reduce(Vec3::min).unwrap(), p.iter().copied().reduce(Vec3::max).unwrap())
    }
    /// The numbers in the view: text and place.
    fn labels(&self) -> Vec<(String, Vec3)> {
        self.overlays().iter().filter(|o| o["type"] == "label").map(|o| (o["text"].as_str().unwrap().to_string(), v3(&o["at"]["point"]))).collect()
    }
}

fn v3(v: &Value) -> Vec3 {
    Vec3::from(serde_json::from_value::<[f32; 3]>(v.clone()).unwrap())
}

/// Apply like the app does; one undo step with this label, undo and redo exact, also in a project.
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
    let dir = common::tmp("wiz91").join("car.upfit");
    let mut p = Project::create(&dir, s.clone()).unwrap();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!((p.undo_depth(), hash(p.scene())), (1, after.clone()));
    p.undo().unwrap();
    assert_eq!(hash(p.scene()), before, "{label}: project undo");
    p.redo().unwrap();
    p.save().unwrap();
    drop(p);
    assert_eq!(hash(Project::open(&dir).unwrap().scene()), after, "{label}: saved and opened");
    d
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

fn below(s: &Scene, n: usize) -> Vec<usize> {
    let mut v = vec![n];
    let mut i = 0;
    while i < v.len() {
        v.extend(&s.nodes[v[i]].children);
        i += 1;
    }
    v
}

fn is_col(s: &Scene, n: usize) -> bool {
    s.nodes[n].name.contains("[COL]")
}

fn bounds(s: &Scene, n: usize) -> (Vec3, Vec3) {
    let p: Vec<Vec3> = below(s, n).into_iter().filter(|&i| s.nodes[i].mesh.is_some() && !is_col(s, i)).flat_map(|i| world(s, i)).collect();
    (p.iter().copied().reduce(Vec3::min).unwrap(), p.iter().copied().reduce(Vec3::max).unwrap())
}

fn near(a: Vec3, b: Vec3, tol: f32, what: &str) {
    assert!(a.distance(b) < tol, "{what}: {a} is not {b}");
}

/// sirenN as the game shows it when lit (grown by scaleFactor, turned by delta about its bone) must be
/// the lens `c` of the bar whose middle is at `mid`.
fn lit_like(s: &Scene, n: usize, c: [f32; 3], mid: Vec3, out: f32) {
    let (i, r) = (id(s, &format!("siren{n}")), &setting(s).sirens[n - 1]);
    let at = s.world_transform(i).w_axis.truncate();
    assert!(upfit_mesh::facing::angles(s, i).0.abs() < 1e-3, "siren{n}: the bone is straight");
    let game = Mat4::from_translation(at) * Mat4::from_rotation_y(r.flashiness.delta) * Mat4::from_scale(Vec3::splat(r.scale_factor as f32)) * Mat4::from_translation(-at);
    let away = Vec3::new(r.flashiness.delta.sin(), 0.0, -r.flashiness.delta.cos()) * out;
    for k in s.nodes[i].children.iter().filter(|k| s.nodes[**k].mesh.is_some()) {
        let p: Vec<Vec3> = world(s, *k).iter().map(|p| game.transform_point3(*p)).collect();
        for q in lens(c) {
            let q = Vec3::from(q) + mid + away;
            let d = p.iter().map(|p| p.distance(q)).fold(f32::MAX, f32::min);
            assert!(d < 2e-4, "siren{n} {}: {d} m off", s.nodes[*k].name);
        }
    }
}

fn deltas(s: &Scene, n: usize) -> Vec<f32> {
    setting(s).sirens[..n].iter().map(|r| (r.flashiness.delta * 1e4).round() / 1e4).collect()
}

fn findings(a: &LoadedAddon, s: &Scene) -> Vec<String> {
    a.findings(DocView::new(s)).unwrap().into_iter().map(|f| f.check).collect()
}

fn export_ok(s: &Scene) {
    upfit_export::export_vehicle(s, &upfit_export::ExportOptions { name: "car".into(), ..Default::default() }).unwrap_or_else(|e| panic!("{e:?}"));
}

/// The wizard on `s` with the library asset `name` chosen.
fn from_library<'a>(dir: &PathBuf, s: &'a Scene, name: &str) -> Wiz<'a> {
    let mut a = load();
    a.set_library_dir(Some(dir.clone()));
    let w = Wiz::open(a, s, None);
    let key = match w.tree().find("assets") {
        Some(Widget::List { items, .. }) => items.iter().find(|i| i.label == name).unwrap_or_else(|| panic!("{name} not offered")).id.clone(),
        x => panic!("{x:?}"),
    };
    w.set("assets", json!([key]));
    w
}

/// The car with the plain bar on it, sirens made with the default choices. -> scene, bar
fn done(dir: &PathBuf) -> (Scene, usize) {
    let s = car();
    let o = from_library(dir, &s, "Eight").apply();
    let mut d = s.clone();
    o.edit.unwrap().apply(&mut d).unwrap();
    let b = id(&d, "test_bar");
    (d, b)
}

/// The car with a bar below the chassis, as parts nobody touched yet.
fn on_car(one: bool) -> (Scene, usize) {
    let (mut s, (b, _)) = (car(), bar(one));
    let first = s.nodes.len();
    for n in &b.nodes {
        let mut m = Node { mesh: n.mesh.map(|m| m + s.meshes.len()), lod: n.lod, ..Node::new(&n.name, n.kind.clone()) };
        m.local = n.local;
        let p = n.parent.map(|p| p + first).unwrap_or(0);
        s.add_node(m, Some(p));
    }
    s.meshes.extend(b.meshes);
    s.nodes[first].local = Mat4::from_translation(Vec3::new(0.0, 1.5, 0.3));
    (s, first)
}

// ----------------------------------------------------------------------------------------- tests

#[test]
fn copied_file_is_the_same() {
    let read = |p: &str| std::fs::read_to_string(common::repo().join("addons").join(p)).unwrap().replace("\r\n", "\n");
    let (own, source) = (read("wizard_lightbar/lib.lua"), read("tool_light_flash/lib.lua"));
    assert!(own.ends_with(&source), "copy addons/tool_light_flash/lib.lua again, below the two comment lines");
    assert!(read("wizard_lightbar/README.md").contains("Not tested in the game"));
}

#[test]
fn offered_and_harmless_everywhere() {
    let a = load();
    for p in [CommandPlace::Tools, CommandPlace::Node, CommandPlace::Modify] {
        assert!(a.commands()[0].offered_in(p));
    }
    assert!(!a.commands()[1].offered_in(CommandPlace::Tools));
    // no library, no bar, no chassis, no lights: a page with the reason on every step, never an error
    for s in [common::police_scene("car"), Scene::default(), car()] {
        let mut a = load();
        a.set_library_dir(Some(common::tmp("nolib")));
        let w = Wiz::open(a, &s, None);
        assert!(w.texts().contains("no Asset Library yet"), "{}", w.texts());
        for source in ["library", "scene"] {
            w.click("step1").set("source", json!(source));
            for i in 1..=5 {
                w.click(&format!("step{i}"));
            }
            assert!(!w.tree().find("apply").unwrap().enabled());
        }
    }
    let s = car();
    assert!(findings(&a, &s).is_empty() && findings(&a, &Scene::default()).is_empty());
}

#[test]
fn library_bar_end_to_end() {
    let dir = library();
    let s = car();
    let w = from_library(&dir, &s, "Eight");
    assert!(!w.texts().contains("Console") && w.texts().contains("1 other parts hidden"), "{}", w.texts());
    // step 2: the outline is on the roof, in the middle, before anything is changed
    w.click("next");
    let (lo, hi) = w.outline();
    near((lo + hi) * 0.5, Vec3::new(0.0, ROOF + 0.001 + 0.045, 0.0), 1e-3, "outline");
    near(hi - lo, Vec3::new(1.204, 0.09, 0.304), 1e-4, "outline size");
    assert!(w.labels().iter().any(|l| l.0 == "centre line") && w.labels().iter().any(|l| l.0 == "FRONT" && l.1.z < lo.z));
    w.click("step3");
    assert!(w.texts().contains("20 siren numbers of 20 free"), "{}", w.texts());
    let o = w.apply();
    let d = one_step(&s, &o, "Light-bar wizard: Eight");
    let b = id(&d, "test_bar");
    assert_eq!((d.nodes[b].parent, o.select.clone()), (Some(0), Some(vec![b])));

    // where the outline said (the lenses are shrunk now: compare the body)
    let (blo, bhi) = bounds(&d, id(&d, "bar_body"));
    let mid = (blo + bhi) * 0.5;
    near(mid, (lo + hi) * 0.5, 1e-3, "bar");
    assert!(mid.x.abs() < 1e-3 && (blo.y - ROOF - 0.001).abs() < 1e-3);

    // driver side to passenger side, front before back; directions by side
    for (n, l) in [6, 0, 3, 1, 4, 2, 5, 7].into_iter().enumerate() {
        lit_like(&d, n + 1, LENSES[l].1, mid, 0.0);
        assert!(!d.nodes.iter().any(|x| x.name == LENSES[l].0), "the lens is the siren now");
    }
    assert_eq!(deltas(&d, 9), [1.5708, 0.0, 3.1416, 0.0, 3.1416, 0.0, 3.1416, -1.5708, 0.0]);
    let t = setting(&d);
    assert_eq!(t.sirens[..8].iter().map(|r| r.color).collect::<Vec<_>>(), [0xFFFF_0000u32, 0xFFFF_0000, 0xFFFF_0000, 0xFFFF_0000, 0xFFFF_0000, 0xFF00_00FF, 0xFF00_00FF, 0xFF00_00FF]);
    assert_eq!((t.sirens[0].flashiness.sequencer, t.sirens[1].flashiness.sequencer, t.sirens[8].flashiness.sequencer), (0xAAAA_AAAA, 0x5555_5555, 0));

    // collision around the bar, credits kept, exports
    let col = d.nodes[b].children.iter().copied().find(|&c| is_col(&d, c)).expect("collision");
    let (clo, chi) = (world(&d, col).into_iter().reduce(Vec3::min).unwrap(), world(&d, col).into_iter().reduce(Vec3::max).unwrap());
    near(clo, lo, 1e-3, "collision");
    near(chi, hi, 1e-3, "collision");
    let credits = upfit_library::credits_from_props(&d.props);
    assert_eq!((credits.parts.len(), credits.authors[0].author.as_str()), (1, "Bar Author"));
    export_ok(&d);
    assert!(findings(&w.a, &d).is_empty(), "{:?}", w.a.findings(DocView::new(&d)));

    // the window goes on with the bar on the car: numbers in the list and in the view
    assert!(o.close.is_empty());
    let sel = o.select.unwrap();
    let w = Wiz { a: w.a, s: &d, sel };
    let r = w.rows();
    assert!(r.len() == 8 && r[0].starts_with("siren1  siren1: faces left, keeps its number") && r[7].starts_with("siren8"), "{r:?}");
    let l = w.labels();
    assert_eq!(l.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["1", "2", "3", "4", "5", "6", "7", "8"]);
    near(l[0].1, Vec3::from(LENSES[6].1) + mid, 1e-3, "label 1");
    // nothing chosen: a second Apply has nothing to do
    let again = w.apply();
    assert!(again.edit.is_none() && again.messages[0].text.contains("already like this"), "{:?}", again.messages);
}

#[test]
fn clicked_roof_nudged_and_turned() {
    let dir = library();
    let s = car();
    let w = from_library(&dir, &s, "Eight");
    let body = id(&s, "body");
    w.click("step2").click("pick_roof").pick("roof", body, [0.4, ROOF, 0.6]);
    w.set("gap", json!(1.5)).set("side", json!(2.0)).set("front", json!(10.0)).set("up", json!(0.5)).set("flip", json!(true)).set("tol", json!(2.5));
    let want = Vec3::new(0.02, ROOF + 0.02 + 0.045, 0.5);
    let (lo, hi) = w.outline();
    near((lo + hi) * 0.5, want, 1e-3, "outline");
    let o = w.apply();
    let d = one_step(&s, &o, "Light-bar wizard: Eight");
    let (blo, bhi) = bounds(&d, id(&d, "bar_body"));
    near((blo + bhi) * 0.5, want, 1e-3, "bar");
    // turned: lens_h is on the driver side now and faces there; numbers follow the new places
    assert_eq!(deltas(&d, 8), [1.5708, 0.0, 3.1416, 0.0, 3.1416, 0.0, 3.1416, -1.5708]);
    assert!(findings(&w.a, &d).is_empty(), "2 cm is within the 2.5 cm allowed");
    // not on the centre line: exactly where the click was; off the roof the bonnet carries it
    let w = from_library(&dir, &s, "Eight");
    w.click("step2").click("pick_roof").pick("roof", body, [0.3, 0.9, -1.6]).set("line", json!(false)).set("gap", json!(0));
    let (lo, hi) = w.outline();
    near((lo + hi) * 0.5, Vec3::new(0.3, 0.945, -1.6), 1e-3, "outline");
}

/// While a number is dragged the app asks for the outline of the value under the mouse. Nothing is kept of it.
#[test]
fn the_outline_follows_a_number_that_is_still_dragged() {
    let dir = library();
    let s = car();
    let w = from_library(&dir, &s, "Eight");
    w.click("step2").set("front", json!(5.0));
    let ask = |id: &str, v: Value| w.a.viewport_preview(view(&s, &w.sel), "main", id, &v);
    let kept = w.overlays();
    for (id, value) in [("gap", json!(12.5)), ("side", json!(-20)), ("front", json!(30.0)), ("up", json!(7.0))] {
        let now = json!(ask(id, value.clone()).unwrap())["overlays"].as_array().cloned().unwrap();
        assert_ne!(now, kept, "{id}: the outline moved");
        assert_eq!(w.overlays(), kept, "{id}: nothing was kept");
        // the same as when the value is really set
        let before = w.tree().find(id).unwrap().value().unwrap();
        w.set(id, value);
        assert_eq!(w.overlays(), now, "{id}");
        w.set(id, before);
        assert_eq!(w.overlays(), kept, "{id}: back");
    }
    assert!(ask("gap", json!(500)).is_err() && ask("gap", json!("x")).is_err() && ask("nothing", json!(1)).is_err());
}

#[test]
fn loose_parts_from_the_library_get_a_holder() {
    let dir = library();
    let s = car();
    let o = from_library(&dir, &s, "Loose").apply();
    let d = one_step(&s, &o, "Light-bar wizard: Loose");
    let b = id(&d, "lightbar");
    assert_eq!((d.nodes[b].parent, d.nodes[id(&d, "siren5")].parent), (Some(0), Some(b)));
    let (lo, hi) = bounds(&d, id(&d, "bar_body"));
    near((lo + hi) * 0.5, Vec3::new(0.0, ROOF + 0.046, 0.0), 1e-3, "bar");
    export_ok(&d);
}

#[test]
fn library_sirens_keep_their_settings() {
    let dir = library();
    let mut s = car();
    // siren1 is used by the car, with its own row
    s.add_node(Node::new("siren1", NodeKind::Dummy), Some(0));
    let mut t = SirenSetting { id: 4242, ..Default::default() };
    t.resize(20);
    t.sirens[0].flashiness.sequencer = 77;
    set_setting(&mut s, &t);
    let w = from_library(&dir, &s, "WithSirens");
    w.click("step3").set("order", json!("front"));
    let o = w.apply();
    let d = one_step(&s, &o, "Light-bar wizard: WithSirens");
    let t = setting(&d);
    assert_eq!((t.id, t.sirens[0].flashiness.sequencer), (4242, 77), "the car's own siren is not touched");
    // front row left to right = siren2 (red, 9), lens_b, siren1 of the bar (blue, 7)
    let row = |n: usize| (t.sirens[n - 1].color, t.sirens[n - 1].flashiness.sequencer);
    assert_eq!((row(2), row(4)), ((0xFFFF_0000, 9), (0xFF00_00FF, 7)));
    let x = |n: usize| d.world_transform(id(&d, &format!("siren{n}"))).w_axis.x + bounds(&d, id(&d, &format!("siren{n}"))).0.x;
    assert!(x(2) > 0.2 && x(4) < -0.2);
    assert_eq!(d.nodes.iter().filter(|n| n.kind == NodeKind::Compound || n.name.starts_with("siren")).filter(|n| n.lod.is_none() && n.name.starts_with("siren")).count(), 9);
}

#[test]
fn turning_a_finished_bar_turns_its_sirens() {
    let dir = library();
    let (s, b) = done(&dir);
    let w = Wiz::open(load(), &s, Some(b));
    w.click("step2").set("flip", json!(true));
    let o = w.apply();
    let d = one_step(&s, &o, "Light-bar wizard: test_bar");
    let (lo, hi) = bounds(&d, id(&d, "bar_body"));
    let mid = (lo + hi) * 0.5;
    for (n, l) in [6, 0, 3, 1, 4, 2, 5, 7].into_iter().enumerate() {
        lit_like(&d, n + 1, LENSES[l].1, mid, 0.0);
    }
    // colours stay on their lens, so the sides changed
    assert_eq!(setting(&d).sirens[0].color, 0xFF00_00FF);
}

#[test]
fn numbers_can_be_changed_before_applying() {
    let (s, b) = on_car(false);
    let before = hash(&s);
    let w = Wiz::open(load(), &s, Some(b));
    w.click("step3");
    let r = w.rows();
    assert_eq!(r[0], "siren1  lens_g: faces left, delta 1.5708, #FF0000");
    assert_eq!(r[2], "siren3  lens_d: faces back, delta 3.1416, #FF0000");
    // another order
    w.set("order", json!("clockwise"));
    let names = |w: &Wiz| w.keys().into_iter().map(|k| k.1.split_whitespace().last().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(&w), ["lens_b", "lens_c", "lens_h", "lens_f", "lens_e", "lens_d", "lens_g", "lens_a"]);
    w.set("order", json!("front"));
    assert_eq!(names(&w), ["lens_a", "lens_b", "lens_c", "lens_g", "lens_h", "lens_d", "lens_e", "lens_f"]);
    // one light up, one left out, one aimed by hand
    let key = |n: &str| w.keys().into_iter().find(|k| k.1.ends_with(n)).unwrap().0;
    w.set("rows", json!([key("lens_c")])).click("up").click("up");
    w.set("rows", json!([key("lens_e")])).click("skip");
    w.set("rows", json!([key("lens_g")])).set("aim", json!("front_left"));
    let r = w.rows();
    assert_eq!(r[0], "siren1  lens_c: faces front, delta 0, #0000FF");
    assert_eq!(r[3], "siren4  lens_g: faces front left, delta 0.7854, #FF0000");
    assert_eq!(r[6], "no siren  lens_e: stays a plain light");
    assert_eq!(w.labels().iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["1", "2", "3", "4", "5", "6", "-", "7"]);
    assert_eq!(hash(&s), before);
    let was = bounds(&s, b);
    let o = w.apply();
    assert_eq!(o.close, ["main"]);
    let d = one_step(&s, &o, "Light-bar wizard: test_bar");
    assert_eq!(bounds(&d, id(&d, "bar_body")).0, bounds(&s, id(&s, "bar_body")).0, "left where it was");
    let mid = (was.0 + was.1) * 0.5;
    for (n, l) in [2, 0, 1].into_iter().enumerate() {
        lit_like(&d, n + 1, LENSES[l].1, mid, 0.0);
    }
    assert_eq!(deltas(&d, 7), [0.0, 0.0, 0.0, 0.7854, -1.5708, 3.1416, 3.1416]);
    assert_eq!(world(&d, id(&d, "lens_e")), world(&s, id(&s, "lens_e")));
    assert!(findings(&w.a, &d).is_empty(), "own order and a light left out on purpose are no findings");
    // opened again, the own order is still there
    let again = Wiz::open(load(), &d, Some(id(&d, "test_bar")));
    again.click("step3");
    assert!(again.rows()[..7].iter().enumerate().all(|(i, r)| r.starts_with(&format!("siren{0}  siren{0}: faces", i + 1)) && r.contains("keeps its number")), "{:?}", again.rows());
}

#[test]
fn one_mesh_is_split_by_clicked_lenses() {
    let (s, b) = on_car(true);
    let mid = Vec3::new(0.0, 1.5, 0.3);
    let (l0, w) = (id(&s, "lenses_L0"), Wiz::open(load(), &s, Some(b)));
    w.click("step3");
    assert_eq!(w.rows().len(), 1);
    let at = |i: usize| (Vec3::from(LENSES[i].1) + mid + Vec3::Y * 0.01).to_array();
    w.click("split_pick").pick("lens", l0, at(6)).pick("lens", l0, at(1));
    // a second click on the same lens, and one on the housing, change nothing
    w.pick("lens", l0, at(1));
    assert!(w.texts().contains("split off already"));
    w.pick("lens", id(&s, "bar_body"), [0.0, 1.545, 0.3]);
    assert!(w.texts().contains("not on a light material"), "{}", w.texts());
    let r = w.rows();
    assert_eq!(r.len(), 3);
    assert!(r[0].starts_with("siren1  lenses lens 1: faces left") && r.iter().any(|r| r.contains("lenses (rest)")), "{r:?}");
    // all of them at once
    w.click("split_undo").click("split_auto");
    assert_eq!(w.rows().len(), 8);
    let o = w.apply();
    let d = one_step(&s, &o, "Light-bar wizard: test_bar");
    for (n, l) in [6, 0, 3, 1, 4, 2, 5, 7].into_iter().enumerate() {
        lit_like(&d, n + 1, LENSES[l].1, mid, 0.0); // both detail levels
        assert_eq!(d.nodes[id(&d, &format!("siren{}", n + 1))].children.len(), 2);
    }
    assert!(!d.nodes.iter().any(|n| n.name.starts_with("lenses") || n.name.starts_with("upfit_siren")), "nothing is left behind");
    export_ok(&d);

    // two clicked lenses, the rest left out, the light kept: the original stays whole
    let w = Wiz::open(load(), &s, Some(b));
    w.click("step3").set("keep", json!("copy")).click("split_pick").pick("lens", l0, at(6)).pick("lens", l0, at(1));
    let rest = w.keys().into_iter().find(|k| k.1.contains("rest")).unwrap().0;
    w.set("rows", json!([rest])).click("skip");
    let d = one_step(&s, &w.apply(), "Light-bar wizard: test_bar");
    lit_like(&d, 1, LENSES[6].1, mid, 0.002);
    lit_like(&d, 2, LENSES[1].1, mid, 0.002);
    assert_eq!(world(&d, id(&d, "lenses_L0")), world(&s, l0));
    assert!(!d.nodes.iter().any(|n| n.name == "siren3") && findings(&w.a, &d).is_empty());
}

#[test]
fn a_bar_that_is_one_mesh_works() {
    // housing and lenses in one mesh node
    let mut s = car();
    let mut m = mesh("bar", 0, &boxq([-0.6, 1.4, -0.15], [0.6, 1.49, 0.15]));
    let q = mesh("l", 1, &LENSES.map(|l| lens([l.1[0], 1.445, l.1[2]])));
    m.indices.extend(q.indices.iter().map(|i| i + 24));
    m.positions.extend(q.positions);
    m.submeshes.push(SubMesh { material: 1, start: 36, count: 48 });
    let b = add_mesh(&mut s, "bar", m, Some(0));
    let w = Wiz::open(load(), &s, Some(b));
    w.click("step3").click("split_auto").set("order", json!("front"));
    let k = w.keys()[0].0.clone();
    w.set("rows", json!([k])).set("aim", json!("front_left"));
    let d = one_step(&s, &w.apply(), "Light-bar wizard: bar");
    let mid = Vec3::new(0.0, 1.445, 0.0);
    for (n, l) in [1, 2, 6, 7, 3, 4, 5].into_iter().enumerate() {
        lit_like(&d, n + 2, LENSES[l].1, mid, 0.0);
    }
    assert_eq!(deltas(&d, 2), [0.7854, 0.0]);
    let b = id(&d, "bar");
    assert!((1..=8).all(|n| d.nodes[id(&d, &format!("siren{n}"))].parent == Some(b)));
    assert_eq!(d.nodes[b].children.iter().filter(|c| d.nodes[**c].mesh.is_some() && !is_col(&d, **c)).map(|c| d.meshes[d.nodes[*c].mesh.unwrap()].triangle_count()).sum::<usize>(), 12, "the housing keeps its faces only");
    assert!(findings(&w.a, &d).is_empty(), "{:?}", w.a.findings(DocView::new(&d)));
    export_ok(&d);
}

#[test]
fn refusals_change_nothing() {
    let dir = library();
    let mut full = car();
    for n in 1..=15 {
        full.add_node(Node::new(&format!("siren{n}"), NodeKind::Dummy), Some(0));
    }
    let start = hash(&full);
    // library bar without sirens: Upfit's own limit stops the whole action
    let w = from_library(&dir, &full, "Eight");
    w.click("step3");
    assert!(w.texts().contains("5 siren numbers of 20 free"), "{}", w.texts());
    w.click("step5");
    let e = w.send(UiEvent::Clicked { id: "apply".into() }).unwrap_err();
    assert!(matches!(e, AddonError::Refused { .. }), "a refusal, not a script error: {e:?}");
    assert!(e.to_string().contains("this project allows 20") && e.to_string().contains("Nothing was changed"), "{e}");
    assert_eq!(hash(&full), start);
    w.tree(); // the window is still usable
    // without sirens it can go on
    w.click("step3").set("lights", json!(false));
    assert!(w.apply().edit.is_some());

    // parts on the car: said before Apply, with the number that is free
    let (mut s, b) = on_car(false);
    for n in 1..=15 {
        s.add_node(Node::new(&format!("siren{n}"), NodeKind::Dummy), Some(0));
    }
    let w = Wiz::open(load(), &s, Some(b));
    w.click("step3");
    assert!(w.texts().contains("needs 8 siren numbers, only 5 of the 20 are free"), "{}", w.texts());
    w.click("step5");
    assert!(!w.tree().find("apply").unwrap().enabled());
    let o = w.a.run_command(view(&s, &[b]), "apply", &json!({"place": "stay"}), None).unwrap();
    assert!(o.edit.is_none() && o.messages[0].text.contains("only 5 of the 20 are free"), "{:?}", o.messages);
    // three lights fewer fit
    w.click("step3");
    for n in ["lens_a", "lens_b", "lens_c"] {
        let k = w.keys().into_iter().find(|k| k.1.ends_with(n)).unwrap().0;
        w.set("rows", json!([k])).click("skip");
    }
    assert!(w.rows().iter().any(|r| r.starts_with("siren20")));
    assert!(w.apply().edit.is_some());

    // 20 used: the bar with sirens is refused before Apply; the game's own setting id; the chassis
    for n in 16..=20 {
        full.add_node(Node::new(&format!("siren{n}"), NodeKind::Dummy), Some(0));
    }
    let run = |s: &Scene, sel: &[usize], args: Value| {
        let mut a = load();
        a.set_library_dir(Some(dir.clone()));
        a.run_command(view(s, sel), "apply", &args, None).unwrap()
    };
    let (ok, b) = on_car(false);
    let mut vanilla = ok.clone();
    let mut t = SirenSetting { id: 13, ..Default::default() };
    t.resize(20);
    set_setting(&mut vanilla, &t);
    for (s, sel, args, why) in [
        (&full, vec![], json!({"asset": "WithSirens"}), "only 0 of the 20"),
        (&full, vec![], json!({"asset": "Eight"}), "0 are free"),
        (&vanilla, vec![b], json!({"place": "stay"}), "game's own cars"),
        (&vanilla, vec![], json!({"asset": "Eight"}), "game's own cars"),
        (&ok, vec![0], json!({"place": "stay"}), "holds the whole car"),
        (&ok, vec![], json!({"place": "stay"}), "Pick the bar first"),
        (&ok, vec![], json!({"asset": "nope"}), "no part \"nope\""),
    ] {
        let before = hash(s);
        let o = run(s, &sel, args.clone());
        assert!(o.edit.is_none() && o.messages.iter().any(|m| m.text.contains(why)), "{args}: {:?}", o.messages);
        assert_eq!(hash(s), before);
    }
}

#[test]
fn findings_and_their_fixes() {
    let dir = library();
    let (mut s, b) = done(&dir);
    let a = load();
    assert!(findings(&a, &s).is_empty());
    // 5 cm to the side, no collision, two numbers swapped, one siren a plain light again
    s.nodes[b].local = Mat4::from_translation(Vec3::X * 0.05) * s.nodes[b].local;
    let col = s.nodes[b].children.iter().copied().find(|&c| is_col(&s, c)).unwrap();
    upfit_scene::edit_rig::delete_parts(&s, &[col]).unwrap().apply(&mut s).unwrap();
    let (x, y, z) = (id(&s, "siren2"), id(&s, "siren7"), id(&s, "siren8"));
    (s.nodes[x].name, s.nodes[y].name, s.nodes[z].name) = ("siren7".into(), "siren2".into(), "lens".into());
    let mut found = findings(&a, &s);
    found.sort();
    assert_eq!(found, ["no_collision", "not_siren", "off_center", "order"]);
    let f = a.findings(DocView::new(&s)).unwrap();
    assert!(f.iter().any(|f| f.message.contains("cm off the centre line, to the driver side")), "{f:?}");
    for (check, label) in [
        ("not_siren", "Turn lens into a siren"),
        ("order", "Number the sirens of test_bar again"),
        ("off_center", "Centre test_bar"),
        ("no_collision", "Add a collision box to test_bar"),
    ] {
        let f = a.findings(DocView::new(&s)).unwrap().into_iter().find(|f| f.check == check).unwrap();
        let o = a.run_fix(DocView::new(&s), &f.fix.unwrap()).unwrap();
        s = one_step(&s, &o, &format!("Light-bar wizard: {label}"));
        assert!(!findings(&a, &s).contains(&check.to_string()), "{check} is still there");
    }
    assert!(findings(&a, &s).is_empty());
    assert_eq!(deltas(&s, 8)[0], 1.5708);
    export_ok(&s);
    // a bar nobody made with the wizard: named like one, any straight order is fine
    let (mut s, b) = on_car(false);
    s.nodes[b].name = "lightbar".into();
    assert_eq!(findings(&a, &s).iter().filter(|c| *c == "not_siren").count(), 8);
    for (n, l) in ["lens_h", "lens_c", "lens_b", "lens_a", "lens_g"].iter().enumerate() {
        let i = id(&s, l);
        s.nodes[i].name = format!("siren{}", n + 1);
    }
    assert!(!findings(&a, &s).contains(&"order".to_string()));
    let (i, k) = (id(&s, "siren1"), id(&s, "siren3"));
    (s.nodes[i].name, s.nodes[k].name) = ("siren3".into(), "siren1".into());
    assert!(findings(&a, &s).contains(&"order".to_string()));
    // the name alone is not enough: without lights it is no light bar
    let mut s = car();
    s.add_node(Node::new("lightbar", NodeKind::Dummy), Some(0));
    assert!(findings(&a, &s).is_empty());
}

/// The sample has no light bar: its front light group stands in for one, with real lens meshes in
/// three detail levels, some of them mixed with housing. And the synthetic bar on its real roof.
#[test]
fn sample_car() {
    let Some(path) = common::sample("car.z3d") else { return };
    let z = upfit_z3d::Z3dFile::read(&path).unwrap();
    let s = upfit_z3d::project_to_scene(&z, &upfit_z3d::Project::load(&z)).clone_without_textures();
    let part = |s: &Scene, n: &str| s.nodes.iter().position(|x| x.name == n && x.kind == NodeKind::Compound).unwrap();
    let a = load();
    assert!(findings(&a, &s).is_empty(), "no light bar, no findings");
    let b = part(&s, "misc_h");
    let w = Wiz::open(a, &s, Some(b));
    w.click("step3");
    assert_eq!(w.rows().len(), 6);
    let d = one_step(&s, &w.apply(), "Light-bar wizard: misc_h");
    let x: Vec<f32> = (1..=6).map(|n| d.world_transform(id(&d, &format!("siren{n}"))).w_axis.x).collect();
    assert!(x.windows(2).all(|p| p[0] > p[1]), "driver side first: {x:?}");
    // the headlight housing stays, its lens is the siren
    let tris = |s: &Scene, n: usize| s.nodes[n].children.iter().filter(|c| s.nodes[**c].lod.is_some_and(|l| l.mask == 1)).map(|c| s.meshes[s.nodes[*c].mesh.unwrap()].triangle_count()).sum::<usize>();
    assert_eq!(tris(&d, part(&d, "headlight_l")) + tris(&d, id(&d, "siren1")), tris(&s, part(&s, "headlight_l")));
    export_ok(&d);

    let dir = library();
    let o = from_library(&dir, &s, "Eight").apply();
    let d = one_step(&s, &o, "Light-bar wizard: Eight");
    let (lo, hi) = bounds(&d, id(&d, "bar_body"));
    // the roof height the Library window finds with its own ray
    let roof = upfit_library::attach::roof_point(&s).unwrap();
    near(Vec3::new((lo.x + hi.x) * 0.5, lo.y, (lo.z + hi.z) * 0.5), roof + Vec3::Y * 0.001, 1e-3, "on the roof");
    export_ok(&d);
}
