//! Texture colours and texture identity for scripts, add-on checks that replace a core
//! check. (The check registry is shared by the whole process: these tests have a file of their own.)

mod common;

use serde_json::json;
use std::collections::BTreeMap;
use upfit_addons::{AddonManager, DocView, Limits, LoadedAddon, TextureBook};
use upfit_bake::image::{encode_dds, RgbaImage};
use upfit_export::checks::{self, CheckSettings};
use upfit_library::{AssetDraft, Attach, Library, Section};
use upfit_scene::*;

fn addon(id: &str, caps: &str, main: &str) -> BTreeMap<String, String> {
    let toml = format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\nupfit_api = 2\ncapabilities = [{caps}]\n");
    BTreeMap::from([("addon.toml".to_string(), toml), ("main.lua".to_string(), main.to_string())])
}

/// An add-on whose one command runs `body`.
fn tool(body: &str) -> LoadedAddon {
    let main = format!("local s = upfit.scene\nreturn {{ commands = {{ {{ id = 'go', title = 'Go' }} }}, command = function() {body} end }}");
    let mut a = LoadedAddon::from_files(addon("tt", "\"scene.read\", \"scene.edit\", \"commands\", \"library\"", &main), Limits::default()).unwrap();
    a.set_edit_allowed(true);
    a
}

fn go(a: &LoadedAddon, s: &Scene) -> upfit_addons::Outcome {
    a.run_command(DocView::new(s), "go", &json!({}), None).unwrap()
}

/// A plate: left half `left`, right half `right`; one material, or two with a texture for each.
fn plate() -> Scene {
    let mut s = Scene { name: "plate".into(), ..Default::default() };
    for (i, c) in [[255u8, 0, 0, 255], [0, 0, 255, 255]].into_iter().enumerate() {
        let name = format!("tex_{i}.dds");
        let mut m = Material::named(format!("mat_{i}"));
        m.shader = Some("vehicle_lightsemissive".into());
        m.textures.push(TextureRef { slot: TextureSlot::Diffuse, texture: Some(i), name: name.clone() });
        s.materials.push(m);
        s.textures.push(Texture { name, dds: Some(encode_dds(&RgbaImage::new(4, 4, c))), width: 4, height: 4, mip_levels: 1, format: "D3D:A8R8G8B8".into(), dictionary: String::new(), source_id: None });
    }
    let v = [[0.0, 0.0], [3.0, 0.0], [3.0, 1.0], [0.0, 1.0], [4.0, 0.0], [4.0, 1.0]];
    s.meshes.push(Mesh {
        positions: v.iter().map(|p| [p[0], p[1], 0.0]).collect(),
        uvs: vec![vec![[0.5, 0.5]; 6]],
        indices: vec![0, 1, 2, 0, 2, 3, 1, 4, 5, 1, 5, 2],
        submeshes: vec![SubMesh { material: 0, start: 0, count: 6 }, SubMesh { material: 1, start: 6, count: 6 }],
        ..Default::default()
    });
    let top = s.add_node(Node::new("chassis", NodeKind::Dummy), None);
    s.add_node(Node { mesh: Some(0), ..Node::new("plate", NodeKind::Mesh) }, Some(top));
    s
}

const READ: &str = "local c = s.texture_colors(1) assert(#c == 2, #c)
    assert(c[1].color == '#FF0000' and c[1].texture == 'tex_0.dds' and c[1].material == 0 and math.abs(c[1].share - 0.75) < 1e-5 and c[1].alpha == 1 and not c[1].partial, c[1].color)
    assert(c[2].color == '#0000FF' and c[2].rgb[3] == 1 and c[2].samples == 2048)
    local one = s.texture_colors({ 1 }, { submesh = 2 }) assert(#one == 1 and one[1].color == '#0000FF' and one[1].share == 1)
    assert(#s.texture_colors(0) == 0 and #s.texture_colors(0, { below = true }) == 2)
    assert(s.texture_colors(1, { slot = 'NoSuchSampler' })[1].problem:find('no texture in NoSuchSampler'))
    assert(not pcall(s.texture_colors, 1, { wrong = 1 }) and not pcall(s.texture_colors, 99))";

#[test]
fn texture_colours() {
    let s = plate();
    assert!(go(&tool(READ), &s).edit.is_none());
    // inside an action, after an edit: the working copy has no pixels of its own
    go(&tool(&format!("s.rename(1, 'x') {READ}")), &s);
    // a document without pixels: said so, unless the host gave them
    let bare = s.clone_without_textures();
    go(&tool("local c = s.texture_colors(1) assert(c[1].color == nil and c[1].problem:find('not available') and c[1].texture == 'tex_0.dds')"), &bare);
    let a = tool(&format!("s.rename(1, 'x') {READ}"));
    a.set_textures(TextureBook::of(&s));
    go(&a, &bare);
}

/// With a texture book, inserting the same part into a document without
/// pixels does not add its textures again.
#[test]
fn the_same_part_twice_keeps_one_texture() {
    let dir = common::tmp("lib88").join("library");
    let lib = Library::create(&dir, "test").unwrap();
    let src = plate();
    let id = lib.save_part(&src, &[1], AssetDraft { name: "Plate".into(), section: Section::Universal, attach: Some(Attach { bone: "chassis".into(), ..Default::default() }), ..Default::default() }).unwrap().id;
    let mut s = common::police_scene("mycar");
    let mut book = TextureBook::default();
    for n in 1..=2 {
        let mut a = tool(&format!("local _, r = upfit.library.insert('{id}') assert(#r.warnings == 0, r.warnings[1])"));
        a.set_library_dir(Some(dir.clone()));
        book = book.update(&s);
        a.set_textures(book.clone());
        let e = go(&a, &s.clone_without_textures()).edit.unwrap();
        e.apply(&mut s).unwrap();
        assert_eq!((s.textures.len(), s.materials.len(), s.nodes.iter().filter(|x| x.name.starts_with("plate")).count()), (2, 4, n));
    }
}

/// The siren tools do the work of two core checks: those are hidden while the tool's check is on.
#[test]
fn add_on_checks_replace_core_checks() {
    let mut s = common::police_scene("mycar");
    s.space = Space::ZModeler;
    let k = s.nodes.iter().position(|n| n.name == "siren1").unwrap();
    // the exporter makes a bone only of a part with geometry
    s.meshes.push(s.meshes[0].clone());
    s.nodes[k].mesh = Some(s.meshes.len() - 1);
    upfit_mesh::facing::facing_edit(&s, &[k], upfit_mesh::facing::FacingOp::SetYaw(180.0), Default::default()).unwrap().unwrap().apply(&mut s).unwrap();
    let mut st = upfit_meta::carcols::SirenSetting::default();
    st.id = 200;
    st.resize(5);
    s.props.push(("upfit.carcols.sirens".into(), serde_json::to_string(&st).unwrap()));
    let core = |set: &CheckSettings, s: &Scene| checks::run_checks(s, set).into_iter().filter(|f| f.check == "siren.facing_delta").count();
    let mut on = CheckSettings::default();
    assert_eq!(core(&on, &s), 1);

    let m = AddonManager::open(common::tmp("replace")).unwrap();
    assert_eq!(m.sync_checks(&s), vec![]);
    assert_eq!(on.replaced("siren.facing_delta").as_deref(), Some("tool_delta_facing/turned_bone"));
    assert_eq!(on.replaced("siren.scale_factor").as_deref(), Some("tool_siren_scale/mismatch"));
    assert_eq!(core(&on, &s), 0);
    let mine = |on: &CheckSettings, s: &Scene| m.addon_findings(DocView::new(s), on).findings.into_iter().filter(|f| f.check == "tool_delta_facing/turned_bone").count();
    assert_eq!(mine(&on, &s), 1, "the tool reports it instead");
    // also for a setting with one of the game's own ids, where the tool has no fix
    let mut v = s.clone();
    v.props[0].1 = serde_json::to_string(&upfit_meta::carcols::SirenSetting { id: 1, ..st.clone() }).unwrap();
    assert_eq!(mine(&on, &v), 1);

    // the tool's check switched off for the project, or the tool itself: the core check is back
    on.set_enabled("tool_delta_facing/turned_bone", false);
    assert_eq!((core(&on, &s), mine(&on, &s)), (1, 0));
    on.reset();
    upfit_addons::project_enable_edit(&s, "tool_delta_facing", Some(false)).unwrap().apply(&mut s).unwrap();
    m.sync_checks(&s);
    assert_eq!(core(&on, &s), 1);

    let bad = "return { checks = { { id = 'x', title = 'X', category = 'files', explanation = 'x', replaces = { 'nope' } } }, findings = function() return {} end }";
    let mut m = m;
    m.install_files(addon("badly", "\"scene.read\", \"findings\"", bad), Default::default()).unwrap();
    assert!(m.sync_checks(&s)[0].1.contains("not a built-in check"));
}
