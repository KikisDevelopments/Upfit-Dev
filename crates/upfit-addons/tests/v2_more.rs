//! Host API v2 additions. Every edit is checked like in `v2.rs`: one undo step, undo
//! gives the same document hash, a refusal changes nothing, a missing capability is an error.

mod common;

use std::collections::BTreeMap;

use glam::{Mat4, Vec3};
use serde_json::Value;
use upfit_addons::{fix_all, AddonError, DocView, Limits, LoadedAddon, Outcome, FIX_ALL_TIME};
use upfit_library::{AssetDraft, Attach, Credits, Library, Section};
use upfit_project::Project;
use upfit_scene::edit::History;
use upfit_scene::edit_collision as ec;
use upfit_scene::{Material, Mesh, Node, NodeKind, Scene, SubMesh, Texture, TextureRef, TextureSlot};

const ALL: &str = "\"scene.read\", \"scene.edit\", \"commands\", \"panel\", \"viewport\", \"findings\"";

fn load(api: u32, caps: &str, main: &str) -> Result<LoadedAddon, AddonError> {
    let mut f = BTreeMap::new();
    f.insert("addon.toml".to_string(), format!("id = \"tt\"\nname = \"Test\"\nversion = \"1.0.0\"\nupfit_api = {api}\ncapabilities = [{caps}]\n"));
    f.insert("main.lua".to_string(), main.to_string());
    LoadedAddon::from_files(f, Limits::default())
}

/// An add-on whose command `go` runs `body` (`s` = upfit.scene).
fn tool(caps: &str, body: &str) -> LoadedAddon {
    let mut a = load(2, caps, &format!("local s = upfit.scene\nreturn {{ commands = {{ {{ id = 'go', title = 'Go' }} }}, command = function(id, args, node)\n{body}\nend }}")).unwrap();
    a.set_edit_allowed(true);
    a
}

fn run(a: &LoadedAddon, s: &Scene) -> Result<Outcome, AddonError> {
    a.run_command(DocView::new(s), "go", &Value::Null, None)
}

/// Run `body`, which checks with `assert`.
fn ok(s: &Scene, body: &str) {
    run(&tool(ALL, body), s).unwrap_or_else(|e| panic!("{body}: {e}"));
}

#[test]
fn identity_is_what_the_package_carries() {
    // no vehicles.meta yet: the template's texts
    let mut s = common::police_scene("Car");
    ok(&s, "local i = s.identity() assert(i.from_template and i.model_name == 'car' and i.game_name == 'CAR' and i.make_name == '' and i.siren_id == 113 and #i.game_name_problems == 0)");
    // the project's own
    let mut v = upfit_meta::vehicles::VehiclesMeta::parse(&upfit_meta::vehicles::police_template("car")).unwrap();
    v.set(0, "gameName", "MY_LONG_NAME");
    v.set(0, "vehicleMakeName", "ACME");
    s.props.push(("upfit.meta.vehicles".into(), v.to_string()));
    let check = "assert(not i.from_template and i.game_name == 'MY_LONG_NAME' and i.make_name == 'ACME' and i.txd_name == 'car' and i.handling_id == 'CAR')
                 assert(i.audio_name_hash == 'police' and i.vehicle_type == 'VEHICLE_TYPE_CAR' and i.vehicle_class == 'VC_EMERGENCY')
                 assert(#i.game_name_problems == 2 and i.game_name_problems[1].code == 'too_long' and i.game_name_problems[2].code == 'characters')";
    ok(&s, &format!("local i = s.identity() {check}"));
    // the siren id follows the lighting editor, like the package
    let st = upfit_meta::carcols::SirenSetting { id: 200, ..Default::default() };
    s.props.push(("upfit.carcols.sirens".into(), serde_json::to_string(&st).unwrap()));
    ok(&s, "assert(s.identity().siren_id == 200)");
    let mut o = upfit_export::package::PackageOptions::new("x", "car");
    o.apply_scene_props(&s.props);
    let cv = upfit_meta::carvariations::CarVariationsMeta::parse(&o.metadata["carvariations.meta"]).unwrap();
    assert_eq!(cv.variation(0).unwrap().siren_settings, 200);
    // validate() / export() of a v2 add-on get the same table in ctx; v1 add-ons do not
    let script = |c: &str| format!("return {{ validate = function(ctx) {c} return {{}} end }}");
    load(2, "\"validate\"", &script(&format!("local i = ctx.identity {check}"))).unwrap().validate(&s).unwrap();
    load(1, "\"validate\"", &script("assert(ctx.identity == nil)")).unwrap().validate(&s).unwrap();
    let e = run(&tool("\"commands\"", "s.identity()"), &s).unwrap_err().to_string();
    assert!(e.contains("`scene.read`"), "{e}");
}

/// Add-on files and the package have to name the same siren setting, whatever the project's
/// limit says. A number above the largest known limit comes from a newer Upfit and counts as the largest.
#[test]
fn the_siren_limit_is_the_packages() {
    let mut wrong = vec![];
    for (text, rows) in [(None, 20), (Some("20"), 20), (Some("32"), 32), (Some(" 32 "), 32), (Some("48"), 32), (Some("40"), 32), (Some("abc"), 20), (Some("25"), 20)] {
        let mut s = common::police_scene("police2");
        // id 0 = the package picks one
        let mut st = upfit_meta::carcols::SirenSetting { id: 0, ..Default::default() };
        st.resize(20);
        s.props.push(("upfit.carcols.sirens".into(), serde_json::to_string(&st).unwrap()));
        s.props.extend(text.map(|t| ("upfit.siren_limit".to_string(), t.to_string())));
        let mut o = upfit_export::package::PackageOptions::new("x", "police2");
        o.apply_scene_props(&s.props);
        let package = upfit_meta::carvariations::CarVariationsMeta::parse(&o.metadata["carvariations.meta"]).unwrap().variation(0).unwrap().siren_settings;
        let addon = upfit_addons::context::identity(&s).siren_id;
        let limit = upfit_addons::context::build(&s).siren_setting.unwrap().limit;
        // 25 lights fit only with 32
        let set = run(&tool(ALL, "local t = s.context().siren_setting_full for i = 21, 25 do t.sirens[i] = t.sirens[1] end s.set_siren_setting(t)"), &s);
        let set = match &set {
            Ok(_) => 32,
            Err(e) if e.to_string().contains("25 sirens, this project allows 20") => 20,
            Err(e) => panic!("{text:?}: {e}"),
        };
        if (addon, limit, set) != (package, rows, rows) {
            wrong.push(format!("{text:?}: package id {package}, add-on id {addon}, limit {limit} and {set} instead of {rows}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `body` as one action: one undo step named "Test: Go" in the history and in a saved project,
/// undo and redo exact. Returns the scene after it.
fn one_step(s: &Scene, caps: &str, body: &str) -> Scene {
    let before = hash(s);
    let out = run(&tool(caps, body), s).unwrap_or_else(|e| panic!("{body}: {e}"));
    let e = out.edit.unwrap_or_else(|| panic!("{body}: no edit"));
    assert_eq!(e.label(), "Test: Go");
    let mut d = s.clone();
    let mut h = History::new();
    h.apply(&mut d, e.clone()).unwrap();
    assert_eq!(h.undo_depth(), 1, "{body}");
    let after = hash(&d);
    assert_ne!(after, before, "{body}");
    h.undo(&mut d).unwrap();
    assert_eq!(hash(&d), before, "{body}: undo");
    h.redo(&mut d).unwrap();
    assert_eq!(hash(&d), after, "{body}: redo");
    let dir = common::tmp("v2more").join("p.upfit");
    let mut p = Project::create(&dir, s.clone()).unwrap();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!((p.undo_depth(), hash(p.scene())), (1, after.clone()), "{body}: project");
    p.undo().unwrap();
    assert_eq!(hash(p.scene()), before, "{body}: project undo");
    p.redo().unwrap();
    p.save().unwrap();
    drop(p);
    assert_eq!(hash(Project::open(&dir).unwrap().scene()), after, "{body}: saved and opened");
    d
}

fn hash(s: &Scene) -> String {
    upfit_project::BlobHash::of(&serde_json::to_vec(s).unwrap()).hex()
}

#[test]
fn display_names_from_an_addon() {
    let s = common::police_scene("mycar");
    let d = one_step(&s, ALL, "s.set_meta('project', 'display_name', 'Cruiser') s.set_meta('project', 'make_name', 'Acme') local i = s.identity() assert(i.display_name == 'Cruiser' and i.display_make == 'Acme' and i.make_name == 'ACME' and i.game_name == 'MYCAR')");
    let mut o = upfit_export::package::PackageOptions::new("x", "mycar");
    o.apply_scene_props(&d.props);
    assert_eq!(o.names.unwrap().display, "Cruiser");
}

#[test]
fn names_in_brackets_are_found() {
    let mut s = common::police_scene("car");
    let n = s.nodes.iter().position(|n| n.name == "extra_5").unwrap();
    s.nodes[n].name = "[wheel_lf]".into();
    ok(&s, &format!("assert(s.find('wheel_lf') == {n} and s.find('[Wheel_LF]') == {n} and s.find('[siren1]') == s.find('siren1') and s.find('wheel') == nil)"));
    let at = upfit_sdk::Anchor { bone: Some("wheel_lf".into()), ..Default::default() };
    assert_eq!(upfit_addons::anchor_position(&s, &at), Some(s.world_transform(n).w_axis.truncate().to_array()));
    // an exact name still wins over a bracketed one
    s.add_node(upfit_scene::Node::new("wheel_lf", upfit_scene::NodeKind::Dummy), Some(0));
    ok(&s, &format!("assert(s.find('wheel_lf') == {})", s.nodes.len() - 1));
}

// ------------------------------------------------------------ collision, faces, library, fix all

/// A box of `size` with its lowest corner at `at` (12 triangles, closed).
fn boxm(name: &str, at: [f32; 3], size: [f32; 3]) -> Mesh {
    let p = |i: usize| [at[0] + size[0] * (i & 1) as f32, at[1] + size[1] * (i >> 1 & 1) as f32, at[2] + size[2] * (i >> 2) as f32];
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let indices: Vec<u32> = quads.iter().flat_map(|q| [q[0], q[1], q[2], q[0], q[2], q[3]]).collect();
    Mesh { name: name.into(), positions: (0..8).map(p).collect(), submeshes: vec![SubMesh { material: 0, start: 0, count: indices.len() as u32 }], indices, ..Default::default() }
}

/// Two boxes in one mesh: faces 0-11 at the origin, 12-23 two metres to the right.
fn two_boxes() -> Mesh {
    let (mut a, b) = (boxm("drawers", [0.0; 3], [1.0; 3]), boxm("b", [2.0, 0.0, 0.0], [1.0; 3]));
    a.indices.extend(b.indices.iter().map(|i| i + 8));
    a.positions.extend(b.positions);
    a.submeshes[0].count = 72;
    a
}

/// The police scene with a `misc_a` bone (turned 90 degrees, 1 m up) holding `mesh` as `drawers`.
fn scene_with(mesh: Mesh) -> (Scene, usize, usize) {
    let mut s = common::police_scene("mycar");
    let mut n = Node::new("misc_a", NodeKind::Dummy);
    n.local = Mat4::from_translation(Vec3::Z) * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
    let bone = s.add_node(n, Some(0));
    s.meshes.push(mesh);
    let part = s.add_node(Node { mesh: Some(s.meshes.len() - 1), ..Node::new("drawers", NodeKind::Mesh) }, Some(bone));
    (s, bone, part)
}

/// The action is refused with `needle` and nothing comes back to apply.
fn refused(s: &Scene, caps: &str, body: &str, needle: &str) {
    let before = hash(s);
    let e = run(&tool(caps, body), s).expect_err(body).to_string();
    assert!(e.contains(needle), "{body}: {e}");
    assert_eq!(hash(s), before);
}

#[test]
fn collision_shapes() {
    let (s, bone, part) = scene_with(boxm("drawers", [0.0; 3], [1.0, 2.0, 0.5]));
    let world = |d: &Scene| {
        let n = d.nodes.last().unwrap();
        let w = d.world_transform(d.nodes.len() - 1);
        let p: Vec<Vec3> = d.meshes[n.mesh.unwrap()].positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect();
        (p.iter().copied().reduce(Vec3::min).unwrap(), p.iter().copied().reduce(Vec3::max).unwrap())
    };
    let near = |a: Vec3, b: [f32; 3]| assert!((a - Vec3::from(b)).length() < 1e-4, "{a} {b:?}");
    // a free-standing mesh is a bone of its own; the tests below use the bone above it
    ok(&s, &format!("local _, bone = s.add_collision({part}) assert(bone == 'drawers')"));
    let part = bone;
    // fitted: the turned part covers x -2..0, y 0..1, z 1..1.5
    let d = one_step(&s, ALL, &format!("local id, bone = s.add_collision({part}) assert(bone == 'misc_a' and s.node(id).level == 'COL')"));
    let (lo, hi) = world(&d);
    near(lo, [-2.0, 0.0, 1.0]);
    near(hi, [0.0, 1.0, 1.5]);
    let col = d.nodes.len() - 1;
    assert_eq!((d.nodes[col].parent, d.meshes.last().unwrap().triangle_count()), (Some(bone), 12));
    assert_eq!(ec::node_surfaces(&d, col, "misc_a"), vec![ec::Surface::new(116, 0); 12]);
    // closed, facing outwards in the world, like the shapes the Collision panel makes
    let (m, w) = (d.meshes.last().unwrap(), d.world_transform(col));
    let volume: f32 = m.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|k| w.transform_point3(Vec3::from(m.positions[t[k] as usize])))).map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum();
    assert!((volume - 1.0).abs() < 1e-3, "{volume}");
    // the exporter builds the part's collision from it
    let p = upfit_export::collision_edit::parts(&d).into_iter().find(|p| p.name == "misc_a").unwrap();
    assert_eq!((p.col_nodes, p.tris, p.generated.as_deref()), (vec![col], 12, Some("box")));
    // given size, place and surface; offset follows the part's axes (its x is the world's y)
    let d = one_step(&s, ALL, &format!("s.add_collision({part}, {{size = {{0.2, 0.4, 0.6}}, center = {{1, 1, 1}}, offset = {{0.5, 0, 0}}, surface = 'car_plastic'}})"));
    let (lo, hi) = world(&d);
    near(lo, [0.8, 1.4, 0.7]);
    near(hi, [1.2, 1.6, 1.3]);
    assert_eq!(ec::node_surfaces(&d, d.nodes.len() - 1, "misc_a")[0].id, 117);
    let d = one_step(&s, ALL, &format!("s.add_collision({part}, {{shape = 'hull', max_triangles = 20, surface = 142}})"));
    assert!(d.meshes.last().unwrap().triangle_count() <= 20);
    refused(&s, ALL, &format!("s.add_collision({part}, {{surface = 'CHEESE'}})"), "not a vehicle surface");
    refused(&s, ALL, &format!("s.add_collision({part}, {{size = {{1, 0, 1}}}})"), "0.001 to 50");
    refused(&s, ALL, &format!("s.rename({part}, 'x') s.add_collision({part}, {{shape = 'ball'}})"), "not box or hull");
    refused(&s, ALL, &format!("s.add_collision(s.create_dummy({{name = 'misc_b', parent = {part}}}))"), "give a `size`");
    // outside the exported model
    let mut t = s.clone();
    let o = t.add_node(Node::new("Options", NodeKind::Dummy), None);
    t.add_node(Node { mesh: Some(0), ..Node::new("spare", NodeKind::Mesh) }, Some(o));
    refused(&t, ALL, "s.add_collision(s.find('spare'))", "belongs to no bone");
    refused(&s, "\"scene.read\", \"commands\"", &format!("s.add_collision({part})"), "`scene.edit`");
}

#[test]
fn split_by_faces() {
    let (s, bone, part) = scene_with(two_boxes());
    // the second box covers x -1..0, y 2..3, z 1..2 in the world
    ok(&s, &format!("local f, d = s.face_at({part}, {{-0.5, 3.5, 1.5}}) assert(f >= 12 and math.abs(d - 0.5) < 1e-4) local l = s.faces({part}, {{linked_to = f}}) assert(#l == 12 and l[1] == 12)
                     assert(#s.faces({part}) == 24 and #s.faces({part}, {{submesh = 1, max = {{9, 1.5, 9}}}}) == 12 and #s.faces({part}, {{min = {{50, 0, 0}}}}) == 0 and s.selected_faces() == nil)"));
    let d = one_step(&s, ALL, &format!("local id = s.detach({part}, s.faces({part}, {{linked_to = (s.face_at({part}, {{-0.5, 3.5, 1.5}}))}}), {{name = 'drawer_2'}}) assert(s.mesh(id).triangles == 12 and s.mesh({part}).triangles == 12)"));
    let new = d.nodes.iter().position(|n| n.name == "drawer_2").unwrap();
    assert_eq!(d.nodes[new].parent, Some(bone));
    let xs: Vec<f32> = d.meshes[d.nodes[new].mesh.unwrap()].positions.iter().map(|p| p[0]).collect();
    assert!(xs.len() == 8 && xs.iter().all(|x| *x >= 2.0), "{xs:?}");
    let d = one_step(&s, ALL, &format!("s.detach({part}, {{0, 1}}, {{keep = true}})"));
    assert_eq!(d.meshes[s.nodes[part].mesh.unwrap()].triangle_count(), 24);
    // the app's face selection
    let a = tool(ALL, "local f = s.selected_faces() s.detach(f.node, f.faces)");
    a.set_face_selection(Some((part, vec![0, 1, 2, 999])));
    let mut d = s.clone();
    run(&a, &s).unwrap().edit.unwrap().apply(&mut d).unwrap();
    assert_eq!(d.meshes[s.nodes[part].mesh.unwrap()].triangle_count(), 21);
    refused(&s, ALL, &format!("s.detach({part}, {{0, 24}})"), "has no face 24");
    refused(&s, ALL, &format!("s.detach({part}, {{}})"), "no faces given");
    refused(&s, ALL, &format!("s.detach({bone}, {{0}})"), "no geometry of its own");
    refused(&s, "\"scene.read\", \"commands\"", &format!("s.detach({part}, {{0}})"), "`scene.edit`");
}

/// A drawer from parts: split off, given a bone, collision and a slide, in one undo step.
#[test]
fn sliding_joint() {
    let (s, bone, part) = scene_with(two_boxes());
    let d = one_step(&s, ALL, &format!("local b = s.create_dummy({{name = 'cargodoor', parent = {bone}}}) local d = s.detach({part}, s.faces({part}, {{linked_to = 12}}), {{name = 'drawer'}}) s.reparent(d, b)
        s.add_collision(b) s.set_joint(b, {{type = 'slide', axis = 'Y', min = -0.5}})
        for _, x in ipairs(s.bones()) do if x.name == 'cargodoor' then assert(x.joint == 'slide Y,-0.5,0' and x.joint_source == 'prop') end end"));
    let n = d.nodes.iter().position(|n| n.name == "cargodoor").unwrap();
    assert_eq!(upfit_scene::edit_rig::prop(&d.nodes[n], "upfit.joint"), Some("slide Y,-0.5,0"));
    let get = |body: &str| {
        let d = one_step(&s, ALL, body);
        upfit_scene::edit_rig::prop(&d.nodes[bone], "upfit.joint").map(str::to_string)
    };
    assert_eq!(get(&format!("s.set_joint({bone}, {{axis = 'z', min = -72}})")).as_deref(), Some("Z,-72,0"));
    assert_eq!(get(&format!("s.set_joint({bone}, {{type = 'none'}})")).as_deref(), Some("none"));
    assert_eq!(get(&format!("s.set_joint({bone}, {{type = 'none'}}) s.set_joint({bone}, nil) s.rename({bone}, 'misc_z')")), None);
    refused(&s, ALL, &format!("s.set_joint({bone}, {{type = 'slide', axis = 'Q', max = 1}})"), "not X, Y or Z");
    refused(&s, ALL, &format!("s.set_joint({bone}, {{type = 'slide', axis = 'Y'}})"), "`min` must be below `max`");
    refused(&s, ALL, &format!("s.set_joint({bone}, {{type = 'slide', axis = 'Y', max = 50}})"), "at most 20 metres");
    refused(&s, ALL, &format!("s.set_joint({bone}, {{type = 'wobble', axis = 'Y', max = 1}})"), "not hinge, slide or none");
    refused(&s, "\"scene.read\", \"commands\"", &format!("s.set_joint({bone}, nil)"), "`scene.edit`");
}

/// A library with a light bar (siren1, siren2, one textured mesh) and a whole car.
fn library() -> (std::path::PathBuf, String, String) {
    let dir = common::tmp("lib").join("library");
    let lib = Library::create(&dir, "test").unwrap();
    let mut s = Scene { name: "bar".into(), ..Default::default() };
    let mut m = Material::named("bar_paint");
    m.shader = Some("vehicle_paint1".into());
    m.textures.push(TextureRef { slot: TextureSlot::Diffuse, texture: Some(0), name: "bar_skin".into() });
    s.materials.push(m);
    s.textures.push(Texture { name: "bar_skin".into(), dds: Some(vec![7; 300]), width: 4, height: 4, mip_levels: 1, format: "DXT5".into(), dictionary: String::new(), source_id: None });
    s.meshes.push(boxm("bar", [-0.5, -0.1, 0.0], [1.0, 0.2, 0.1]));
    let top = s.add_node(Node::new("lightbar", NodeKind::Dummy), None);
    s.add_node(Node { mesh: Some(0), ..Node::new("bar_mesh", NodeKind::Mesh) }, Some(top));
    s.add_node(Node::new("siren1", NodeKind::Dummy), Some(top));
    s.add_node(Node::new("siren2", NodeKind::Dummy), Some(top));
    let credits = Credits { author: "Bar Author".into(), credit_line: "Bar by Bar Author".into(), ..Default::default() };
    let attach = Some(Attach { bone: "chassis".into(), offset: [0.0, 0.0, 1.5], ..Default::default() });
    let bar = lib.save_part(&s, &[top], AssetDraft { name: "Test bar".into(), section: Section::Universal, category: "lightbar".into(), attach, credits: credits.clone(), ..Default::default() }).unwrap();
    let base = lib.save_base(&s, AssetDraft { name: "Car".into(), credits, ..Default::default() }).unwrap();
    (dir, bar.id.0, base.id.0)
}

#[test]
fn library_parts() {
    let (dir, bar, base) = library();
    let s = common::police_scene("mycar"); // siren1..siren5 in use
    let caps = "\"scene.read\", \"scene.edit\", \"commands\", \"library\"";
    let with = |caps: &str, body: &str| {
        let mut a = tool(caps, body);
        a.set_library_dir(Some(dir.clone()));
        a
    };
    let check = format!("local l = upfit.library.list({{category = 'lightbar'}}) assert(l.total == 1 and upfit.library.list().total == 2 and upfit.library.list({{section = 'base'}}).total == 1)
        local i = l.items[1] assert(i.id == '{bar}' and i.author == 'Bar Author' and i.attach_bone == 'chassis' and #i.sirens == 2 and math.abs(i.size[1] - 1) < 1e-4 and i.triangles == 12)");
    assert!(run(&with(caps, &check), &s).unwrap().edit.is_none());

    // top level, placed by the stored attach point; free siren numbers, credits; one step together with another edit
    let body = format!("local id, r = upfit.library.insert('{bar}') assert(r.attached_to == nil and s.node(id).parent == nil and #r.nodes == 4 and r.roots[1] == id and r.siren_map[1].from == 'siren1' and r.siren_map[1].to == 'siren6')
        assert(s.node(id).name == 'lightbar' and s.find('siren7')) s.rename(id, 'my_bar') s.create_dummy({{name = 'x', parent = id}})");
    let o = run(&with(caps, &body), &s).unwrap();
    let (before, e) = (hash(&s), o.edit.unwrap());
    let mut p = Project::create(common::tmp("libp").join("p.upfit"), s.clone()).unwrap();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!(p.undo_depth(), 1);
    let after = hash(p.scene());
    let top = p.scene().nodes.iter().position(|n| n.name == "my_bar").unwrap();
    assert_eq!((p.scene().nodes[top].parent, p.scene().world_transform(top).w_axis.z), (None, 1.5));
    assert_eq!(p.scene().textures.last().unwrap().dds, Some(vec![7; 300]), "pixels arrive in the project");
    assert_eq!(upfit_library::credits_for(&p).parts.len(), 1);
    p.undo().unwrap();
    assert_eq!((hash(p.scene()), p.scene().textures.len()), (before, 0));
    p.redo().unwrap();
    assert_eq!(hash(p.scene()), after);
    let mut d = s.clone();
    let mut h = History::new();
    h.apply(&mut d, e).unwrap();
    assert_eq!(hash(&d), after, "app document = project");
    h.undo(&mut d).unwrap();
    assert_eq!(hash(&d), hash(&s));

    // twice more in one action: still one texture and one material of the bar
    let twice = format!("upfit.library.insert('{bar}', {{position = {{1, 2, 3}}}}) local id, r = upfit.library.insert('{bar}', {{parent = s.find('extra_5'), offset = {{0, 0, 0}}}}) assert(#r.warnings == 0 and r.attached_to == 'extra_5')");
    let e = run(&with(caps, &twice), p.scene()).unwrap().edit.unwrap();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!((p.scene().textures.len(), p.scene().materials.len(), p.scene().meshes.len()), (1, 3, 5));
    let at = p.scene().nodes.iter().position(|n| n.name == "lightbar").unwrap();
    assert_eq!(p.scene().world_transform(at).w_axis.truncate(), Vec3::new(1.0, 2.0, 3.0));
    // the app hands out documents without pixels: the texture cannot be compared, so it is added
    // under a new name and the script is told
    let e = format!("local _, r = upfit.library.insert('{bar}') assert(r.warnings[1]:find('bar_skin')) assert(s.textures().total == 2)");
    run(&with(caps, &e), &p.scene().clone_without_textures()).unwrap();

    let no = |caps: &str, body: &str, needle: &str| {
        let e = run(&with(caps, body), &s).expect_err(body).to_string();
        assert!(e.contains(needle), "{body}: {e}");
    };
    no(caps, &format!("upfit.library.insert('{base}')"), "whole car");
    no(caps, "s.rename(1, 'y') upfit.library.insert('nope')", "no asset with the id");
    no(caps, &format!("upfit.library.insert('{bar}', {{position = {{0,0,0}}, offset = {{0,0,0}}}})"), "not both");
    no("\"scene.edit\", \"commands\"", "upfit.library.list()", "`library`");
    no("\"library\", \"commands\"", &format!("upfit.library.insert('{bar}')"), "`scene.edit`");
    let mut a = tool(caps, "upfit.library.list()");
    a.set_library_dir(Some(dir.join("none")));
    assert!(run(&a, &s).unwrap_err().to_string().contains("no Asset Library yet"));
    // insert from findings() is refused like every edit
    let mut a = load(2, "\"library\", \"scene.edit\", \"findings\"", &format!("return {{ findings = function() upfit.library.insert('{bar}') return {{}} end }}")).unwrap();
    a.set_library_dir(Some(dir.clone()));
    a.set_edit_allowed(true);
    assert!(a.findings(DocView::new(&s)).unwrap_err().to_string().contains("may only read"));
}

/// Checks `names` (lower-case siren names, one fix each) and `never` (its fix is refused).
const FIXER: &str = "local s = upfit.scene
return {
  checks = { {id = 'names', title = 'N', category = 'files', explanation = 'x', fix = true}, {id = 'never', title = 'R', category = 'files', explanation = 'x', fix = true} },
  findings = function()
    local out = {}
    for _, n in ipairs(s.nodes({name = 'siren*'}).items) do
      if n.name ~= n.name:upper() then out[#out + 1] = {check = 'names', message = n.name, nodes = {n.id}, fix = {label = 'Upper case', action = 'up', args = {id = n.id}}} end
    end
    out[#out + 1] = {check = 'never', message = 'cannot', fix = {label = 'No', action = 'no'}}
    return out
  end,
  fix = function(action, a) if action == 'up' then s.rename(a.id, s.node(a.id).name:upper()) else s.rename(0, 'x') end end,
}";

#[test]
fn fix_all_is_one_step() {
    let s = common::police_scene("mycar");
    let caps = "\"scene.read\", \"scene.edit\", \"findings\"";
    let mut a = load(2, caps, FIXER).unwrap();
    a.set_edit_allowed(true);
    let (before, all) = (hash(&s), |_: &LoadedAddon, _: DocView<'_>, _: &upfit_sdk::AddonFinding| true);
    let r = fix_all(&[&a], DocView::new(&s), &all, FIX_ALL_TIME).unwrap();
    assert_eq!((r.fixed, r.failed.len(), r.timed_out), (5, 1, false), "{r:?}");
    assert!(r.failed[0].starts_with("cannot: ") && r.failed[0].contains("chassis"), "{:?}", r.failed);
    let e = r.outcome.edit.unwrap();
    assert_eq!(e.label(), "Test: 5 fixes");
    let (mut d, mut h) = (s.clone(), History::new());
    h.apply(&mut d, e).unwrap();
    assert_eq!((h.undo_depth(), d.nodes.iter().filter(|n| n.name.starts_with("SIREN")).count()), (1, 5));
    h.undo(&mut d).unwrap();
    assert_eq!(hash(&d), before);
    // no time: nothing done, and said so
    let r = fix_all(&[&a], DocView::new(&s), &all, std::time::Duration::ZERO).unwrap();
    assert!(r.timed_out && r.fixed == 0 && r.outcome.edit.is_none());
    // through the manager: all, one check only, unknown add-on
    let mut m = upfit_addons::AddonManager::open_with(common::tmp("fixall"), false).unwrap();
    let mut f = BTreeMap::new();
    f.insert("addon.toml".to_string(), format!("id = \"tt\"\nname = \"Test\"\nversion = \"1.0.0\"\nupfit_api = 2\ncapabilities = [{caps}]\n"));
    f.insert("main.lua".to_string(), FIXER.to_string());
    m.install_files(f, Default::default()).unwrap();
    m.set_edit_consent("tt", true).unwrap();
    m.sync_checks(&s);
    let on = upfit_export::checks::CheckSettings::default();
    let r = m.fix_all(DocView::new(&s), &on, None, None, FIX_ALL_TIME).unwrap();
    assert_eq!((r.fixed, r.failed.len()), (5, 1));
    let r = m.fix_all(DocView::new(&s), &on, Some("tt"), Some("tt/names"), FIX_ALL_TIME).unwrap();
    assert_eq!((r.fixed, r.failed.len()), (5, 0));
    assert!(m.fix_all(DocView::new(&s), &on, Some("nope"), None, FIX_ALL_TIME).is_err());
    upfit_export::checks::unregister_external("tt");
}

#[test]
fn script_errors_have_a_plain_message() {
    let s = common::police_scene("mycar");
    let parts = |body: &str| match run(&tool(ALL, body), &s).unwrap_err() {
        AddonError::Script { message, traceback, .. } => (message, traceback),
        e => panic!("{e:?}"),
    };
    let (m, t) = parts("local x = nil\nreturn x.y");
    assert_eq!(m, "main.lua:4: attempt to index a nil value (local 'x')");
    assert!(t.as_deref().is_some_and(|t| t.contains("main.lua:4") && !t.starts_with("stack traceback")), "{t:?}");
    let (m, _) = parts("error('no bar found')");
    assert_eq!(m, "main.lua:3: no bar found");
    // a host call that says no to a read
    let (m, t) = parts("s.node(9999)");
    assert!(m.contains("there is no node with the id 9999") && !m.contains("traceback") && !m.contains('\n') && t.is_some(), "{m}");
    // syntax errors at load
    let Err(AddonError::Script { message, .. }) = load(2, ALL, "return {") else { panic!() };
    assert!(message.contains("main.lua:1:") && !message.contains("traceback"), "{message}");
}
