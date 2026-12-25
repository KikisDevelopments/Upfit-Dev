//! Host API v2: scene read / edit as one undo step, commands, panels, viewport
//! requests, findings, permissions, limits and speed.

mod common;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use upfit_addons::{AddonError, AddonManager, DocView, Limits, LoadedAddon, Outcome};
use upfit_export::checks::{self, CheckSettings};
use upfit_project::Project;
use upfit_scene::edit::{History, SceneEdit};
use upfit_scene::{Material, Scene};
use upfit_sdk::{UiEvent, Widget};

const ALL: &str = "\"scene.read\", \"scene.edit\", \"commands\", \"panel\", \"viewport\", \"findings\"";

fn load(caps: &str, main: &str) -> Result<LoadedAddon, AddonError> {
    let mut f = BTreeMap::new();
    f.insert("addon.toml".to_string(), format!("id = \"tt\"\nname = \"Test\"\nversion = \"1.0.0\"\nupfit_api = 2\ncapabilities = [{caps}]\n"));
    f.insert("main.lua".to_string(), main.to_string());
    LoadedAddon::from_files(f, Limits::default())
}

/// An add-on whose command `go` runs `body` (`s` = upfit.scene) and logs what it returns.
fn tool(caps: &str, body: &str) -> LoadedAddon {
    let mut a = load(caps, &format!("local s = upfit.scene\nreturn {{ commands = {{ {{ id = 'go', title = 'Go' }} }}, command = function(id, args, node)\n{body}\nend }}")).unwrap();
    a.set_edit_allowed(true);
    a
}

/// Everything in a document except texture bytes.
fn hash(s: &Scene) -> String {
    upfit_project::BlobHash::of(&serde_json::to_vec(s).unwrap()).hex()
}

fn scene() -> Scene {
    let mut s = common::police_scene("car");
    let mut m = Material::named("bare");
    m.shader = None;
    s.materials.push(m);
    s.props.push(("upfit.meta.vehicles".into(), upfit_meta::vehicles::police_template("car")));
    s.props.push(("upfit.meta.author".into(), "me".into()));
    s.props.push(("zz".into(), "last".into()));
    s
}

fn run(a: &LoadedAddon, s: &Scene) -> Result<Outcome, AddonError> {
    a.run_command(DocView::new(s), "go", &Value::Null, None)
}

/// Value of a read expression.
fn read(s: &Scene, expr: &str) -> Value {
    let a = tool(ALL, &format!("local function j(v) if type(v) == 'table' then local o = {{}} for k, x in pairs(v) do o[#o + 1] = tostring(k) .. '=' .. j(x) end table.sort(o) return '{{' .. table.concat(o, ',') .. '}}' end return tostring(v) end\nupfit.log(j({expr}))"));
    run(&a, s).unwrap_or_else(|e| panic!("{expr}: {e}"));
    json!(a.logs()[0].trim_start_matches("[tt] info: "))
}

fn id(s: &Scene, n: &str) -> usize {
    s.nodes.iter().position(|x| x.name == n).unwrap()
}

/// Run `body` as one action and check the undo contract in the scene history and in a project.
fn one_step(body: &str, check: impl Fn(&Scene, &Outcome)) {
    let mut s = scene();
    let before = hash(&s);
    let out = run(&tool(ALL, body), &s).unwrap_or_else(|e| panic!("{body}: {e}"));
    assert_eq!(hash(&s), before, "the call itself changes nothing");
    let e = out.edit.clone().unwrap_or_else(|| panic!("{body}: no edit"));
    assert_eq!(e.label(), "Test: Go");

    let mut h = History::new();
    h.apply(&mut s, e.clone()).unwrap();
    assert_eq!(h.undo_depth(), 1, "{body}");
    let after = hash(&s);
    assert_ne!(after, before, "{body}");
    check(&s, &out);
    h.undo(&mut s).unwrap();
    assert_eq!(hash(&s), before, "{body}: undo");
    h.redo(&mut s).unwrap();
    assert_eq!(hash(&s), after, "{body}: redo");

    // the journaled path
    let dir = common::tmp("v2").join("p.upfit");
    let mut p = Project::create(&dir, scene()).unwrap();
    let d0 = p.undo_depth();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!((p.undo_depth(), hash(p.scene())), (d0 + 1, after.clone()), "{body}: project");
    assert_eq!(p.undo_label().as_deref(), Some("Test: Go"), "{body}");
    p.undo().unwrap();
    assert_eq!(hash(p.scene()), before, "{body}: project undo");
    p.redo().unwrap();
    p.save().unwrap();
    drop(p);
    assert_eq!(hash(Project::open(&dir).unwrap().scene()), after, "{body}: saved and opened");
}

/// `body` fails, says `needle`, and hands back nothing to apply.
fn refused(body: &str, needle: &str) {
    let s = scene();
    let before = hash(&s);
    let e = run(&tool(ALL, body), &s).expect_err(body).to_string();
    assert!(e.contains(needle), "{body}: {e}");
    assert_eq!(hash(&s), before);
}

#[test]
fn reads_match_the_scene() {
    let s = scene();
    let e1 = id(&s, "extra_1");
    assert_eq!(read(&s, "s.info().nodes"), json!(s.nodes.len().to_string()));
    assert_eq!(read(&s, "s.find('extra_1')"), json!(e1.to_string()));
    assert_eq!(read(&s, "s.find('chassis/extra_1/siren2')"), json!(id(&s, "siren2").to_string()));
    assert_eq!(read(&s, "s.find('nope')"), json!("nil"));
    assert_eq!(read(&s, "s.node(s.find('siren1')).path"), json!("chassis/extra_1/siren1"));
    assert_eq!(read(&s, "s.node(s.find('siren1')).parent"), json!(e1.to_string()));
    assert_eq!(read(&s, "#s.node(s.find('extra_1')).children"), json!("2"));
    // siren1 is at extra_1 + its own offset
    let w = s.world_transform(id(&s, "siren1")).w_axis;
    let p = read(&s, "s.node(s.find('siren1')).world.position[2]").as_str().unwrap().parse::<f32>().unwrap();
    assert!((p - w.y).abs() < 1e-5);
    assert_eq!(read(&s, "s.nodes({name = 'siren*'}).total"), json!("5"));
    assert_eq!(read(&s, "s.nodes({kind = 'mesh'}).total"), json!("2"));
    assert_eq!(read(&s, "s.mesh(s.find('bar_lens')).triangles"), json!("2"));
    assert_eq!(read(&s, "s.mesh(s.find('bar_lens')).submeshes[1].material"), json!("1"));
    assert_eq!(read(&s, "s.mesh(s.find('siren1'))"), json!("nil"));
    let size = read(&s, "s.bounds(s.find('extra_5')).size[1]").as_str().unwrap().parse::<f32>().unwrap();
    assert!((size - 0.1).abs() < 1e-5);
    assert_eq!(read(&s, "s.materials({shader = '*emissive'}).items[1].name"), json!("lights"));
    assert_eq!(read(&s, "s.material(0).shader"), json!("vehicle_paint1"));
    assert_eq!(read(&s, "s.context().api"), json!("2"));
    assert_eq!(read(&s, "s.context().sirens[1].number"), json!("1"));
    assert_eq!(read(&s, "s.meta('vehicles', 'modelName')"), json!("car"));
    assert_eq!(read(&s, "s.meta('project', 'author')"), json!("me"));
    assert_eq!(read(&s, "s.name_taken('Siren1')"), json!("true"));
    assert_eq!(read(&s, "s.unique_name('siren1')"), json!("siren6"));
    let bones = upfit_export::rig::Rig::build(&s).bones.len();
    assert_eq!(read(&s, "#s.bones()"), json!(bones.to_string()));
    // selection and visibility come from the caller
    let a = tool(ALL, "upfit.log(#s.selection(), s.selection()[1], s.node(4).visible, s.node(3).visible)");
    a.run_command(DocView { scene: &s, selection: &[3], hidden: &[4] }, "go", &Value::Null, None).unwrap();
    assert_eq!(a.logs()[0], "[tt] info: 1 3 false true");
}

#[test]
fn every_edit_is_one_step_with_exact_undo() {
    one_step("s.rename(s.find('extra_1'), 'extra_7')", |s, _| assert!(s.nodes.iter().any(|n| n.name == "extra_7")));
    one_step("s.reparent(s.find('siren5'), s.find('extra_2'))", |s, _| {
        assert_eq!(s.nodes[id(s, "siren5")].parent, Some(id(s, "extra_2")));
        assert!((s.world_transform(id(s, "siren5")).w_axis.z - 1.0).abs() < 1e-5, "stays in place");
    });
    one_step("s.reparent(s.find('siren5'), s.find('extra_2'), {keep_world = false})", |s, _| assert!((s.world_transform(id(s, "siren5")).w_axis.z - 2.2).abs() < 1e-5));
    one_step("s.set_transform(s.find('siren5'), {position = {1, 2, 3}, rotation = {0, 90, 0}, scale = {2, 2, 2}})", |s, _| {
        let (sc, r, t) = s.nodes[id(s, "siren5")].local.to_scale_rotation_translation();
        assert!((sc.x - 2.0).abs() < 1e-5 && (t.z - 3.0).abs() < 1e-5 && (r * glam::Vec3::Z).x > 0.999);
    });
    one_step("s.move(s.find('siren1'), {0, 0, 0.5})", |s, _| assert!((s.world_transform(id(s, "siren1")).w_axis.z - 3.55).abs() < 1e-5));
    one_step("s.move_to(s.find('siren1'), {4, 5, 6})", |s, _| assert!((s.world_transform(id(s, "siren1")).w_axis.y - 5.0).abs() < 1e-5));
    one_step("s.rotate(s.find('siren1'), 'z', 90, 'world')", |s, _| assert!((s.world_transform(id(s, "siren1")).transform_vector3(glam::Vec3::X).y - 1.0).abs() < 1e-5));
    one_step("s.scale(s.find('siren1'), 0.01)", |s, _| assert!((s.nodes[id(s, "siren1")].local.x_axis.x - 0.01).abs() < 1e-7));
    one_step("s.set_facing(s.find('siren1'), 180) upfit.log(s.facing(s.find('siren1')).yaw)", |s, _| assert!((upfit_mesh::facing::angles(s, id(s, "siren1")).0.abs() - 180.0).abs() < 1e-3));
    one_step("s.set_prop(3, 'upfit.light_id', '4') s.set_prop(3, 'b', 'x') s.set_prop(3, 'upfit.light_id', nil)", |s, _| assert_eq!(s.nodes[3].props, [("b".to_string(), "x".to_string())]));
    one_step("local d = s.create_dummy({name = 'bar', position = {0, 1, 1}}) s.reparent(s.find('siren5'), d) s.select({d})", |s, o| {
        assert_eq!(s.nodes[id(s, "bar")].parent, Some(id(s, "chassis")));
        assert_eq!(s.nodes[id(s, "siren5")].parent, Some(id(s, "bar")));
        assert_eq!(o.select.as_deref(), Some(&[id(s, "bar")][..]));
    });
    one_step("local new, map = s.duplicate(s.find('extra_5'), {offset = {0, 1, 0}}) assert(#map == 2 and map[1].to == new) s.rename(new, 'extra_8')", |s, _| {
        assert_eq!(s.meshes.len(), 3);
        assert!(s.nodes[id(s, "extra_8")].children.len() == 1);
    });
    // ids keep meaning the same node while deletes shift the indices
    one_step("local a, b, c = s.find('extra_1'), s.find('siren5'), s.find('extra_5') s.delete({a, c}) assert(s.node(b).name == 'siren5') s.rename(b, 'siren1') s.select({b}) assert(not pcall(s.node, a))", |s, o| {
        assert!(!s.nodes.iter().any(|n| n.name == "extra_1" || n.name == "bar_lens" || n.name == "siren2"));
        assert_eq!(s.meshes.len(), 1);
        assert_eq!(o.select.as_deref(), Some(&[id(s, "siren1")][..]));
    });
    one_step("local p = s.make_compound(s.find('bar_lens')) assert(s.node(p).kind == 'compound')", |s, _| assert!(s.nodes.iter().any(|n| n.kind == upfit_scene::NodeKind::Compound)));
    one_step("s.set_param(1, 'emissiveMultiplier', 3) s.set_param(0, 'DiffuseSampler', 'paint_d')", |s, _| {
        assert_eq!(s.materials[1].param_vec("emissiveMultiplier").unwrap()[0], 3.0);
        assert_eq!(s.materials[0].param_value("DiffuseSampler"), Some(&upfit_scene::ParamValue::Texture(Some("paint_d".into()))));
    });
    one_step("s.set_shader(2, 'vehicle_mesh') s.assign_material(s.find('body_l0'), 2)", |s, _| assert_eq!((s.materials[2].shader.as_deref(), s.meshes[0].submeshes[0].material), (Some("vehicle_mesh"), 2)));
    one_step("local m = s.duplicate_material(1, 'lights2') s.assign_material(s.find('bar_lens'), m, 1)", |s, _| assert_eq!(s.materials[s.meshes[1].submeshes[0].material].name, "lights2"));
    one_step("assert(s.move_material(1, 0) == 0)", |s, _| {
        assert_eq!(s.materials.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["lights", "paint", "bare"]);
        assert_eq!((s.meshes[0].submeshes[0].material, s.meshes[1].submeshes[0].material), (1, 0));
    });
    one_step("s.set_meta('vehicles', 'wheelScale', 0.3) s.set_meta('project', 'author', '')", |s, _| {
        let v = upfit_meta::vehicles::VehiclesMeta::parse(s.prop("upfit.meta.vehicles").unwrap()).unwrap();
        assert_eq!(v.get(0, "wheelScale").as_deref(), Some("0.3"));
        assert_eq!(s.prop("upfit.meta.author").unwrap_or(""), "");
    });
    one_step("local t = upfit.vanilla_siren(1) t.sirens[1].flashiness.delta = 1.5 s.set_siren_setting(t)", |s, _| {
        let v: upfit_meta::carcols::SirenSetting = serde_json::from_str(s.prop("upfit.carcols.sirens").unwrap()).unwrap();
        assert_eq!(v.sirens[0].flashiness.delta, 1.5);
    });
}

#[test]
fn a_failing_action_changes_nothing() {
    let first = "s.rename(s.find('siren1'), 'x') s.delete(s.find('extra_2')) ";
    refused(&format!("{first} error('boom')"), "boom");
    refused(&format!("{first} s.delete(s.find('chassis'))"), "top-level");
    refused(&format!("{first} s.rename(s.find('chassis'), 'y')"), "root bone");
    refused(&format!("{first} while true do end"), "limit");
    // a refused change cannot be swallowed
    refused(&format!("{first} pcall(s.scale, s.find('siren5'), 0)"), "must not be 0");
    refused("s.reparent(s.find('extra_1'), s.find('siren1'))", "inside it");
    refused("s.create_dummy({name = 'SIREN1'})", "already exists");
    refused("s.create_dummy({name = 'a', colour = 1})", "no option `colour`");
    refused("s.rename(999, 'a')", "no node with the id 999");
    refused("s.set_param(1, 'nope', 1)", "no parameter `nope`");
    refused("s.set_param(2, 'DiffuseSampler', 'a')", "set_shader first");
    refused("s.set_shader(0, 'nope')", "not a vehicle shader");
    refused("s.set_meta('vehicles', 'wheelScale', 'wide')", "not a value");
    refused("s.set_meta('vehicles', 'nope', 1)", "no field `nope`");
    refused("s.set_meta('handling', 'fMass', 1)", "no handling.meta yet");
    refused("s.set_siren_setting({sirens = 5})", "not a siren setting");
    refused("s.set_prop(3, 'upfit.joint', 'garbage')", "not a joint setting");
    refused("upfit.ui.open('nope')", "no panel `nope`");
    // the chassis inside a deleted group
    let mut s = Scene::default();
    let l = s.add_node(upfit_scene::Node::new("L", upfit_scene::NodeKind::Layer), None);
    let g = s.add_node(upfit_scene::Node::new("car", upfit_scene::NodeKind::Dummy), Some(l));
    s.add_node(upfit_scene::Node::new("chassis", upfit_scene::NodeKind::Dummy), Some(g));
    assert!(run(&tool(ALL, "s.delete(1)"), &s).unwrap_err().to_string().contains("the chassis"));
    // nothing done = nothing to undo
    assert!(run(&tool(ALL, "s.rename(0, s.node(0).name) s.move(3, {0, 0, 0})"), &s).is_err(), "node 3 does not exist here");
    assert!(run(&tool(ALL, "s.rename(0, s.node(0).name) s.move(1, {0, 0, 0})"), &s).unwrap().edit.is_none());
}

#[test]
fn capabilities_and_consent() {
    let s = scene();
    let fails = |caps: &str, body: &str, needle: &str| {
        let e = run(&tool(caps, body), &s).unwrap_err().to_string();
        assert!(e.contains(needle) && e.contains("capability"), "{e}");
    };
    fails("\"commands\"", "s.info()", "`scene.read`");
    fails("\"commands\", \"scene.read\"", "s.rename(3, 'a')", "`scene.edit`");
    fails("\"commands\", \"scene.edit\"", "s.node(3)", "`scene.read`");
    fails("\"commands\"", "upfit.ui.open('x')", "`panel`");
    // declarations need theirs, too
    for (key, cap) in [("commands", "commands"), ("panels", "panel"), ("checks", "findings")] {
        let e = load("", &format!("return {{ {key} = {{}} }}")).unwrap_err().to_string();
        assert!(e.contains(&format!("`{cap}`")), "{e}");
    }
    let a = load("\"scene.read\"", "return { findings = function() end, command = function() end }").unwrap();
    assert!(a.findings(DocView::new(&s)).unwrap_err().to_string().contains("`findings`"));
    assert!(run(&a, &s).unwrap_err().to_string().contains("`commands`"));
    // no consent: reads work, edits do not
    let mut a = tool(ALL, "s.rename(3, 'a')");
    a.set_edit_allowed(false);
    assert!(run(&a, &s).unwrap_err().to_string().contains("--allow-edit"));
    // panel(), viewport(), findings() may only read; load time has no document at all
    let mut a = load(ALL, "return { panels = {{id = 'p', title = 'P'}}, panel = function() upfit.scene.rename(3, 'a') end }").unwrap();
    a.set_edit_allowed(true);
    a.open_panel(DocView::new(&s), "p").unwrap();
    assert!(a.panel_tree(DocView::new(&s), "p").unwrap_err().to_string().contains("may only read"));
    assert!(load(ALL, "upfit.scene.info() return {}").unwrap_err().to_string().contains("works only inside"));
    // v1 add-ons see the v1 table
    let v1 = LoadedAddon::from_dir(&common::example_dir(), Limits::default()).unwrap();
    assert_eq!(v1.eval("return {upfit.api, upfit.scene == nil, upfit.ui == nil}").unwrap(), json!([1, true, true]));
}

#[test]
fn consent_is_stored_and_asked_again_after_a_replace() {
    let root = common::tmp("consent");
    let src = common::repo().join("addons/_example_tools");
    let mut m = AddonManager::open(&root).unwrap();
    m.install(&src, Default::default()).unwrap();
    assert!(m.needs_edit_consent("tidy_names") && !m.edit_allowed("tidy_names"));
    assert!(!m.needs_edit_consent("ulc") && !m.edit_allowed("ulc"));
    m.set_edit_consent("tidy_names", true).unwrap();
    let mut m = AddonManager::open(&root).unwrap();
    assert!(!m.needs_edit_consent("tidy_names") && m.edit_allowed("tidy_names"));
    m.install(&src, upfit_addons::InstallOptions { replace: true, allow_downgrade: false }).unwrap();
    assert!(m.needs_edit_consent("tidy_names"));
}

#[test]
fn v2_sandbox_stays_closed() {
    let a = load(ALL, "return {}").unwrap();
    for name in ["io", "os", "debug", "package", "coroutine", "load", "loadfile", "dofile", "collectgarbage"] {
        assert_eq!(a.eval(&format!("return {name} == nil")).unwrap(), json!(true), "{name}");
    }
    assert!(a.eval("return require('socket')").is_err());
    // every name in the new tables is one the docs list, and all are plain functions
    let names = a.eval("local t = {} for _, k in ipairs({'scene', 'ui'}) do for n, f in pairs(upfit[k]) do assert(type(f) == 'function') t[#t + 1] = n end end table.sort(t) return t").unwrap();
    let mut want: Vec<&str> = upfit_addons::scene_api::names().into_iter().chain(upfit_addons::host2::UI.iter().map(|u| u.0)).collect();
    want.sort();
    assert_eq!(names, json!(want));
    // a path is only text to the host
    let s = scene();
    assert!(run(&tool(ALL, "s.set_meta('../../x', 'a', 'b')"), &s).is_err());
}

#[test]
fn limits() {
    let mut s = scene();
    let far = upfit_scene::Node::new("n", upfit_scene::NodeKind::Dummy);
    for _ in 0..3000 {
        s.add_node(far.clone(), Some(0));
    }
    assert_eq!(read(&s, "#s.nodes({limit = 100000}).items"), json!("1000"));
    assert_eq!(read(&s, "s.nodes().next"), json!("201"));
    assert_eq!(read(&s, "(function() local n, at = 0, 1 while at do local p = s.nodes({offset = at}) n = n + #p.items at = p.next end return n end)()"), json!(s.nodes.len().to_string()));
    s.nodes[3].props.push(("big".into(), "x".repeat(10_000)));
    assert_eq!(read(&s, "s.node(3).props.big"), json!("nil"));
    assert_eq!(read(&s, "s.node(3).long_props.big"), json!("10000"));
    assert_eq!(read(&s, "#s.prop(3, 'big')"), json!("10000"));
    refused("s.set_prop(3, 'a', string.rep('x', 2000000))", "at most 1048576");
    refused("for i = 1, 6000 do s.set_prop(3, 'a', tostring(i)) end", "more than 5000 changes");
    refused("s.rename(3, string.rep('x', 200))", "1-100 bytes");
    // host work counts against the time limit even though no Lua instruction runs meanwhile
    let mut a = tool(ALL, "for i = 1, 100000 do s.bones() end");
    a.set_limits(Limits { time: Duration::from_millis(200), ..Limits::default() });
    let t = Instant::now();
    assert!(matches!(run(&a, &s), Err(AddonError::Limit { .. })));
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());

    let panel = |tree: &str| {
        let a = load(ALL, &format!("return {{ panels = {{{{id = 'p', title = 'P'}}}}, panel = function() local w = {{}} {tree} return {{widgets = w}} end }}")).unwrap();
        a.open_panel(DocView::new(&s), "p").unwrap();
        a.panel_tree(DocView::new(&s), "p").unwrap_err().to_string()
    };
    assert!(panel("for i = 1, 1001 do w[i] = {type = 'separator'} end").contains("at most 1000"));
    assert!(panel("w = {{type = 'button', id = 'a', text = ''}, {type = 'text', id = 'a'}}").contains("two widgets"));
    assert!(panel("w = {{type = 'image', path = 'x'}}").contains("unknown variant"));
    assert!(panel("w = {{type = 'label', text = 'a', font = 'b'}}").contains("unknown field"));
    assert!(panel("local c = w for i = 1, 9 do c[1] = {type = 'group', title = '', children = {}} c = c[1].children end").contains("nested deeper"));
    assert!(panel("w = {{type = 'slider', id = 'a', min = 1, max = 1}}").contains("min must be below max"));
    assert!(panel("w = {{type = 'node_picker', id = 'a', value = 999999}}").contains("does not exist"));

    let view = |v: &str| {
        let a = load(ALL, &format!("return {{ panels = {{{{id = 'p', title = 'P'}}}}, viewport = function() local o = {{}} {v} return {{overlays = o}} end }}")).unwrap();
        a.open_panel(DocView::new(&s), "p").unwrap();
        a.viewport(DocView::new(&s), "p").unwrap_err().to_string()
    };
    assert!(view("for i = 1, 501 do o[i] = {type = 'marker', at = {node = 1}} end").contains("at most 500"));
    assert!(view("o = {{type = 'marker', at = {node = 1, bone = 'x'}}}").contains("exactly one"));
    assert!(view("o = {{type = 'marker', at = {node = 999999}}}").contains("does not exist"));
    assert!(view("o = {{type = 'marker', at = {node = 1}, color = 'red'}}").contains("#RRGGBB"));
}

#[test]
fn widgets_keep_and_check_values() {
    let s = scene();
    let a = load(
        ALL,
        "local M = { panels = {{id = 'p', title = 'P'}, {id = 'd', title = 'D', kind = 'dialog'}} }
         function M.panel(id, st)
           return { widgets = {
             {type = 'text', id = 'name', label = 'Name'}, {type = 'slider', id = 'size', min = 0, max = 2}, {type = 'number', id = 'n', integer = true},
             {type = 'checkbox', id = 'on', label = 'On'}, {type = 'dropdown', id = 'side', options = {{value = 'l', label = 'Left'}, {value = 'r', label = 'Right'}}},
             {type = 'group', title = 'More', children = {{type = 'node_picker', id = 'part', filter = {name = 'siren*'}}, {type = 'color', id = 'col', value = '#FF0000'}}},
             {type = 'list', id = 'rows', items = st.on and {{id = 1, label = 'one'}} or {{id = 1, label = 'one'}, {id = 2, label = 'two'}}},
             {type = 'button', id = 'off', text = 'Off', enabled = false}, {type = 'progress', value = 0.5}, {type = 'notice', text = 'hi', severity = 'warning'} } }
         end
         function M.event(id, ev, st)
           upfit.log(ev.kind, ev.id, ev.value ~= nil and tostring(st[ev.id]) or '')
           if ev.id == 'n' then error('no') end
           if ev.id == 'side' then upfit.ui.open('d') upfit.ui.notify('look', 'warning') end
         end
         return M",
    )
    .unwrap();
    let doc = DocView::new(&s);
    assert!(a.panel_tree(doc, "p").unwrap_err().to_string().contains("not open"));
    a.open_panel(doc, "p").unwrap();
    a.panel_tree(doc, "p").unwrap();
    let set = |id: &str, v: Value| a.send_event(doc, "p", &UiEvent::Changed { id: id.into(), value: v });
    set("name", json!("abc")).unwrap();
    set("size", json!(1.5)).unwrap();
    set("part", json!(id(&s, "siren1"))).unwrap();
    set("rows", json!(["2"])).unwrap();
    for (w, v) in [("size", json!(3)), ("size", json!("a")), ("side", json!("x")), ("part", json!(0)), ("rows", json!(["9"])), ("rows", json!(["1", "2"])), ("col", json!("red")), ("off", json!(1)), ("gone", json!(1)), ("n", json!(0.5))] {
        assert!(set(w, v.clone()).is_err(), "{w} = {v}");
    }
    let t = a.panel_tree(doc, "p").unwrap();
    let val = |t: &upfit_sdk::PanelTree, id: &str| t.find(id).unwrap().value().unwrap();
    assert_eq!((val(&t, "name"), val(&t, "size"), val(&t, "rows"), val(&t, "col")), (json!("abc"), json!(1.5), json!(["2"]), json!("#FF0000")));
    // a failing event keeps the old value
    assert!(set("n", json!(4)).unwrap_err().to_string().contains("no"));
    assert!(val(&a.panel_tree(doc, "p").unwrap(), "n").is_null());
    // a selected row that disappears is no longer selected
    set("on", json!(true)).unwrap();
    assert!(val(&a.panel_tree(doc, "p").unwrap(), "rows").is_null());
    assert!(a.send_event(doc, "p", &UiEvent::Clicked { id: "off".into() }).is_err());
    let o = set("side", json!("r")).unwrap();
    assert_eq!((o.open, o.messages[0].text.as_str(), o.edit.is_none()), (vec!["d".to_string()], "look", true));
    a.close_panel(doc, "p").unwrap();
    a.open_panel(doc, "p").unwrap();
    assert!(val(&a.panel_tree(doc, "p").unwrap(), "name").is_null(), "opened fresh");
}

fn example() -> LoadedAddon {
    let mut a = LoadedAddon::from_dir(&common::repo().join("addons/_example_tools"), Limits::default()).unwrap();
    a.set_edit_allowed(true);
    a
}

/// Apply an outcome the way the app does: history on the document, journal in the project.
fn apply(s: &mut Scene, h: &mut History, p: &mut Project, o: &Outcome) {
    let e: SceneEdit = o.edit.clone().expect("an edit");
    h.apply(s, e.clone()).unwrap();
    p.execute_scene_edit(&e).unwrap();
    assert_eq!(hash(s), hash(p.scene()));
}

/// The example driven without the app on the real car.
#[test]
fn example_tools_end_to_end_on_the_sample_car() {
    let Some(path) = common::sample("car.z3d") else { return };
    let z = upfit_z3d::Z3dFile::read(&path).unwrap();
    let mut s = upfit_z3d::project_to_scene(&z, &upfit_z3d::Project::load(&z));
    let a = example();
    let clean = a.findings(DocView::new(&s)).unwrap().len();
    let (door, misc) = (id(&s, "handle_dside_f"), id(&s, "handle_dside_r"));
    s.nodes[door].name = "Door Handle.001".into();
    s.nodes[misc].name = "handle dside r".into();
    let mut p = Project::create(common::tmp("tools").join("car.upfit"), s.clone()).unwrap();
    let mut h = History::new();
    let start = hash(&s);

    // panel: the list shows both, picking the part in the view chooses it
    a.open_panel(DocView::new(&s), "main").unwrap();
    let t = a.panel_tree(DocView::new(&s), "main").unwrap();
    let Some(Widget::List { items, .. }) = t.find("list") else { panic!() };
    assert_eq!(items.len(), clean + 2);
    assert!(a.viewport(DocView::new(&s), "main").unwrap().is_empty());
    let click = |s: &Scene, id: &str| {
        let doc = DocView::new(s);
        a.panel_tree(doc, "main").unwrap();
        a.send_event(doc, "main", &UiEvent::Clicked { id: id.into() })
    };
    assert!(click(&s, "rename").unwrap_err().to_string().contains("switched off"));
    assert!(click(&s, "pick").unwrap().edit.is_none());
    let v = a.viewport(DocView::new(&s), "main").unwrap();
    assert_eq!(v.pick.as_ref().unwrap().id, "part");
    let pick = |n: usize| UiEvent::Picked { id: "part".into(), node: Some(n), point: None };
    assert!(a.send_event(DocView::new(&s), "main", &pick(0)).is_err(), "a layer is filtered out");
    a.send_event(DocView::new(&s), "main", &pick(door)).unwrap();
    let v = a.viewport(DocView::new(&s), "main").unwrap();
    assert!(v.pick.is_none());
    assert_eq!(v.overlays.len(), 2);
    let upfit_sdk::Overlay::Label { at, text, .. } = &v.overlays[1] else { panic!() };
    assert_eq!((at.node, text.as_str()), (Some(door), "Door Handle.001"));
    assert!(upfit_addons::anchor_position(&s, at).is_some());

    // button -> one undo step
    assert_eq!(a.panel_tree(DocView::new(&s), "main").unwrap().find("name").unwrap().value().unwrap(), json!("door_handle_001"));
    let o = click(&s, "rename").unwrap();
    assert_eq!(o.edit.as_ref().unwrap().label(), "Tidy names (example): Rename Door Handle.001");
    assert_eq!(o.select, Some(vec![door]));
    apply(&mut s, &mut h, &mut p, &o);
    assert_eq!((s.nodes[door].name.as_str(), h.undo_depth(), p.undo_depth()), ("door_handle_001", 1, 1));
    h.undo(&mut s).unwrap();
    p.undo().unwrap();
    assert_eq!((hash(&s), hash(p.scene())), (start.clone(), start.clone()));

    // move under a new dummy: two changes, one step
    a.panel_tree(DocView::new(&s), "main").unwrap();
    a.send_event(DocView::new(&s), "main", &UiEvent::Changed { id: "list".into(), value: json!([door.to_string()]) }).unwrap();
    let o = click(&s, "gather").unwrap();
    apply(&mut s, &mut h, &mut p, &o);
    assert_eq!(s.nodes[s.nodes[door].parent.unwrap()].name, "to_check");
    assert_eq!(h.undo_depth(), 1);
    h.undo(&mut s).unwrap();
    p.undo().unwrap();
    assert_eq!(hash(&s), start);

    // finding -> Fix
    let f = a.check_findings(DocView::new(&s)).unwrap();
    assert_eq!(f.len(), clean + 2);
    let mine = f.iter().find(|f| f.targets.nodes[0].node == misc).unwrap();
    assert_eq!(mine.check, "tidy_names/untidy");
    let fix = a.fix_for(DocView::new(&s), mine).unwrap().unwrap();
    let o = a.run_fix(DocView::new(&s), &fix).unwrap();
    assert_eq!(o.edit.as_ref().unwrap().label(), "Tidy names (example): Rename to handle_dside_r");
    apply(&mut s, &mut h, &mut p, &o);
    assert_eq!(a.check_findings(DocView::new(&s)).unwrap().len(), clean + 1);
    assert!(a.fix_for(DocView::new(&s), mine).unwrap().is_none(), "the finding is gone");
    h.undo(&mut s).unwrap();
    assert_eq!(hash(&s), start);

    // command on a node and on everything
    let cmd = &a.commands()[0];
    assert!(LoadedAddon::command_fits(cmd, &s, door) && !LoadedAddon::command_fits(cmd, &s, 0));
    let o = a.run_command(DocView::new(&s), "tidy", &json!({"prefix": "my_"}), Some(door)).unwrap();
    h.apply(&mut s, o.edit.clone().unwrap()).unwrap();
    assert_eq!(s.nodes[door].name, "my_door_handle_001");
    assert!(a.run_command(DocView::new(&s), "tidy", &json!({"prefx": "a"}), None).unwrap_err().to_string().contains("no argument `prefx`"));
    assert!(a.run_command(DocView::new(&s), "tidy", &json!({}), Some(0)).unwrap_err().to_string().contains("does not work on"));
}

#[test]
fn checks_join_the_shared_registry() {
    let root = common::tmp("checks");
    let mut m = AddonManager::open(&root).unwrap();
    m.install(&common::repo().join("addons/_example_tools"), Default::default()).unwrap();
    let mut s = scene();
    s.nodes[3].name = "Siren 1".into();
    let builtin = checks::registry().len();
    assert_eq!(m.sync_checks(&s), vec![]);
    let info = checks::info("tidy_names/untidy").expect("registered");
    // the built-in one-click tools register their checks in the same sync
    assert!(checks::registry().len() > builtin);
    let with_tidy = checks::registry().len();
    assert_eq!((info.origin, info.one_click_fix, info.source), (checks::Origin::Addon, true, "add-on Tidy names (example)"));
    let mut set = CheckSettings::default();
    let run = |m: &AddonManager, set: &CheckSettings, s: &Scene| {
        let mut f = m.addon_findings(DocView::new(s), set);
        f.findings.retain(|c| c.check.starts_with("tidy_names/"));
        f
    };
    let f = run(&m, &set, &s);
    assert_eq!((f.findings.len(), f.errors.len(), f.findings[0].severity()), (1, 0, checks::Severity::Info));
    set.set_severity("tidy_names/untidy", Some(checks::Severity::Warning));
    assert_eq!(run(&m, &set, &s).findings[0].severity(), checks::Severity::Warning);
    set.set_enabled("tidy_names/untidy", false);
    assert!(run(&m, &set, &s).findings.is_empty());
    // off for this project: gone from the registry and from the findings
    upfit_addons::project_enable_edit(&s, "tidy_names", Some(false)).unwrap().apply(&mut s).unwrap();
    m.sync_checks(&s);
    assert!(checks::info("tidy_names/untidy").is_none() && checks::registry().len() == with_tidy - 1);
    assert!(run(&m, &CheckSettings::default(), &s).findings.is_empty());
    // an add-on cannot take a built-in id
    let c = checks::ExternalCheck { id: "19/x".into(), title: "t".into(), category: checks::Category::Rig, default_severity: checks::Severity::Info, default_enabled: true, explanation: "e".into(), fix_hint: String::new(), source: "s".into(), one_click_fix: false, replaces: vec![] };
    assert!(checks::register_external("19", vec![c.clone()]).is_err());
    assert!(checks::register_external("other", vec![c]).is_err());
}

/// Real numbers for the report (`--nocapture`); the bound is the brief's 100 ms per call.
#[test]
fn reading_the_sample_car_is_fast() {
    let Some(path) = common::sample("car.z3d") else { return };
    let z = upfit_z3d::Z3dFile::read(&path).unwrap();
    let s = upfit_z3d::project_to_scene(&z, &upfit_z3d::Project::load(&z));
    let st = s.stats();
    println!("{} nodes, {} triangles", st.nodes, st.triangles);
    for (what, body) in [
        ("empty call", ""),
        ("info()", "s.info()"),
        ("nodes(), all", "s.nodes({limit = 1000})"),
        ("node(id)", "s.node(s.find('bodyshell_L0'))"),
        ("node() on every node", "for _, n in ipairs(s.nodes({limit = 1000}).items) do s.node(n.id) end"),
        ("bounds(chassis)", "s.bounds(s.find('chassis'))"),
        ("bones()", "s.bones()"),
        ("materials(), all", "s.materials({limit = 1000})"),
        ("material(0)", "s.material(0)"),
        ("context()", "s.context()"),
        ("rename (first edit: working copy)", "s.rename(s.find('handle_dside_f'), 'x')"),
        ("delete a door", "s.delete(s.find('door_pside_r'))"),
    ] {
        let a = tool(ALL, body);
        run(&a, &s).unwrap();
        let ms = (0..5)
            .map(|_| {
                let t = Instant::now();
                run(&a, &s).unwrap();
                t.elapsed().as_secs_f64() * 1e3
            })
            .fold(0.0, f64::max);
        println!("{what}: {ms:.2} ms (slowest of 5)");
        if !body.starts_with("for") {
            assert!(ms < 100.0, "{what}: {ms} ms");
        }
    }
}

#[test]
fn axis_and_detach_edits() {
    one_step("local n = s.find('bar_lens') s.move(n, {1, 0, 0}) s.scale(n, 2) local b = s.bounds(n) s.reset_axis(n) s.center_axis(n) local c = s.bounds(n) for i = 1, 3 do assert(math.abs(b.min[i] - c.min[i]) < 1e-4) end", |s, _| {
        let (sc, _, t) = s.world_transform(id(s, "bar_lens")).to_scale_rotation_translation();
        assert!((sc.x - 1.0).abs() < 1e-5);
        let m = &s.meshes[s.nodes[id(s, "bar_lens")].mesh.unwrap()];
        let (lo, hi) = m.bounds().unwrap();
        assert!((lo[0] + hi[0]).abs() < 1e-4, "origin at the centre: {t}");
    });
    one_step("local d = s.detach(s.find('bar_lens'), 1, {name = 'copy', keep = true}) assert(s.mesh(d).triangles == 2)", |s, _| assert_eq!(s.nodes[id(s, "copy")].parent, s.nodes[id(s, "bar_lens")].parent));
    refused("s.detach(s.find('bar_lens'), 7)", "no submesh 7");
}

/// Can the next batch's one-click tools be written? The core steps of each one, as Lua, on the
/// real car (not the tools themselves).
#[test]
fn one_click_tools_can_be_written() {
    let Some(path) = common::sample("car.z3d") else { return };
    let z = upfit_z3d::Z3dFile::read(&path).unwrap();
    let base = upfit_z3d::project_to_scene(&z, &upfit_z3d::Project::load(&z));
    let go = |s: &Scene, body: &str| {
        let t = Instant::now();
        let o = run(&tool(ALL, body), s).unwrap_or_else(|e| panic!("{e}"));
        let mut d = s.clone();
        o.edit.unwrap().apply(&mut d).unwrap();
        println!("  {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
        d
    };
    let setting = |s: &Scene| serde_json::from_str::<upfit_meta::carcols::SirenSetting>(s.prop("upfit.carcols.sirens").unwrap()).unwrap();

    println!("make this light flash (+ scale / scaleFactor + delta from facing)");
    let flash = "
      local src = s.find('misc_h/indicator_lf')
      local new, map = s.duplicate(src, {name = 'siren1', offset = {0, 0, -0.002}})
      for _, c in ipairs(s.node(new).children) do
        local n = s.node(c)
        if n.level ~= 'L0' then s.delete(c) else s.set_prop(c, 'upfit.vertex_ids', n.vertices .. ':0') end
      end
      s.reset_axis(new) s.center_axis(new)
      s.set_facing(new, 90)
      s.scale(new, 0.01)
      local t = upfit.vanilla_siren(1)
      t.sirens[1].scale, t.sirens[1].scale_factor = true, 100
      t.sirens[1].flashiness.delta = math.rad(s.facing(new).yaw)
      s.set_siren_setting(t)
      s.select({new})";
    let d = go(&base, flash);
    let n = id(&d, "siren1");
    assert_eq!((d.nodes[n].parent, d.nodes[n].children.len()), (base.nodes[base.nodes.iter().position(|x| x.name == "indicator_lf").unwrap()].parent, 1));
    let l0 = d.nodes[n].children[0];
    assert!(upfit_scene::edit_rig::prop(&d.nodes[l0], "upfit.vertex_ids").unwrap().ends_with(":0"));
    assert!((d.world_transform(n).x_axis.length() - 0.01).abs() < 1e-5);
    assert!((setting(&d).sirens[0].flashiness.delta - std::f32::consts::FRAC_PI_2).abs() < 1e-3);
    assert!(upfit_export::export_vehicle(&d, &upfit_export::ExportOptions { name: "car".into(), ..Default::default() }).is_ok(), "still exports");

    println!("siren colour sync (carcols colour -> material)");
    let d2 = go(&d, "local m = s.mesh(s.node(s.find('siren1')).children[1]).submeshes[1].material local c = s.duplicate_material(m, 'siren1_red') s.assign_material(s.node(s.find('siren1')).children[1], c) local t = s.context().siren_setting_full t.sirens[1].color = 0xFFFF0000 s.set_siren_setting(t)");
    assert_eq!(setting(&d2).sirens[0].color, 0xFFFF0000);

    println!("auto LOD rename");
    let d = go(&base, "for _, p in ipairs(s.nodes({kind = 'compound', limit = 1000}).items) do for _, c in ipairs(s.node(p.id).children) do local n = s.node(c) if n.kind == 'mesh' and n.level and n.level ~= 'COL' then s.rename(c, p.name .. '_' .. n.level) end end end");
    assert!(d.nodes.iter().any(|n| n.name == "extralight_1_L1"));

    println!("scale to target size");
    let d = go(&base, "local n = s.find('misc_h/indicator_lf') s.scale(n, 0.5 / s.bounds(n).size[1]) s.reset_axis(n) assert(math.abs(s.bounds(n).size[1] - 0.5) < 1e-3)");
    assert!(d.nodes.len() == base.nodes.len());

    println!("siren materials to top");
    let d = go(&base, "local at = 0 for _, m in ipairs(s.materials({shader = '*emissive*', limit = 1000}).items) do s.move_material(m.id, at) at = at + 1 end");
    let first = d.materials[0].shader.clone().unwrap_or_default();
    assert!(first.contains("emissive"), "{first}");

    println!("drawer: dummy with a joint setting, part below it (joints only rotate: no sliding one)");
    let d = go(&base, &format!("local b = s.bounds(s.find('boot')) local n = s.create_dummy({{name = 'drawer', position = b.center, props = {{['upfit.joint'] = '{}'}}}}) s.reparent(s.find('misc_c'), n)", upfit_scene::joint::JointSetting::None.format()));
    assert_eq!(d.nodes[id(&d, "misc_c")].parent, Some(id(&d, "drawer")));
}
