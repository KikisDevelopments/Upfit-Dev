//! One test per check: it fires once on a made-up scene and stays quiet on the clean variant.

use glam::{Mat4, Quat, Vec3};
use upfit_meta::carcols::SirenSetting;
use upfit_scene::{Material, Mesh, Node, NodeKind, Scene, SubMesh, Texture, TextureRef, TextureSlot};

use super::*;

fn all_on() -> CheckSettings {
    let mut s = CheckSettings::default();
    for c in registry() {
        s.set_enabled(c.id, true);
    }
    s
}

fn quad(mats: &[usize], color: Option<[u8; 4]>) -> Mesh {
    let mut m = Mesh { name: "q".into(), ..Default::default() };
    for (k, &mat) in mats.iter().enumerate() {
        let o = k as f32;
        let b = m.positions.len() as u32;
        m.positions.extend([[o, 0.0, 0.0], [o + 1.0, 0.0, 0.0], [o + 1.0, 1.0, 0.0], [o, 1.0, 0.0]]);
        let start = m.indices.len() as u32;
        m.indices.extend([b, b + 1, b + 2, b, b + 2, b + 3]);
        m.submeshes.push(SubMesh { material: mat, start, count: 6 });
    }
    m.uvs = vec![vec![[0.0, 0.0]; m.positions.len()]];
    if let Some(c) = color {
        m.colors = vec![vec![c; m.positions.len()]];
    }
    m
}

fn cube(mat: usize) -> Mesh {
    let mut m = Mesh { name: "box".into(), ..Default::default() };
    for i in 0..8u32 {
        m.positions.push([(i & 1) as f32 * 0.5, ((i >> 1) & 1) as f32 * 0.3, ((i >> 2) & 1) as f32 * 0.8]);
    }
    m.indices = vec![0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5];
    m.submeshes.push(SubMesh { material: mat, start: 0, count: 36 });
    m.uvs = vec![vec![[0.0, 0.0]; 8]];
    m
}

fn mat(name: &str, shader: &str) -> Material {
    let mut m = Material::named(name);
    m.shader = if shader.is_empty() { None } else { Some(shader.into()) };
    m
}

/// Layer > group > `car` dummy > `chassis` mesh (material 0 = paint).
fn car() -> Scene {
    let mut s = Scene { name: "testcar".into(), ..Default::default() };
    s.materials.push(mat("paint", "vehicle_paint1"));
    let l = s.add_node(Node::new("Layer 0", NodeKind::Layer), None);
    let g = s.add_node(Node::new("#Root", NodeKind::Group), Some(l));
    let car = s.add_node(Node::new("car", NodeKind::Dummy), Some(g));
    add_mesh(&mut s, "chassis", car, quad(&[0], None));
    s
}

fn add_mesh(s: &mut Scene, name: &str, parent: usize, m: Mesh) -> usize {
    s.meshes.push(m);
    let mut n = Node::new(name, NodeKind::Mesh);
    n.mesh = Some(s.meshes.len() - 1);
    s.add_node(n, Some(parent))
}

fn chassis(s: &Scene) -> usize {
    s.nodes.iter().position(|n| n.name == "chassis").unwrap()
}

fn tex(s: &mut Scene, name: &str, w: u32, fmt: &str, mips: u32) -> usize {
    s.textures.push(Texture { name: name.into(), dds: None, width: w, height: w, mip_levels: mips, format: fmt.into(), dictionary: String::new(), source_id: None });
    s.textures.len() - 1
}

fn run(s: &Scene, id: &str) -> Vec<CheckFinding> {
    run_checks(s, &all_on()).into_iter().filter(|f| f.finding.id == id).collect()
}

fn run_cx(s: &Scene, cx: &CheckContext, id: &str) -> Vec<CheckFinding> {
    run_checks_with(s, cx, &all_on()).into_iter().filter(|f| f.finding.id == id).collect()
}

fn set_sirens(s: &mut Scene, st: &SirenSetting) {
    s.props.retain(|(k, _)| k != "upfit.carcols.sirens");
    s.props.push(("upfit.carcols.sirens".into(), serde_json::to_string(st).unwrap()));
}

fn police13() -> SirenSetting {
    upfit_meta::carcols::vanilla_presets().0.into_iter().find(|s| s.id == 13).unwrap()
}

fn with_siren(light: Option<u8>) -> (Scene, usize) {
    let mut s = car();
    s.materials.push(mat("light", "vehicle_lightsemissive"));
    let c = chassis(&s);
    let n = add_mesh(&mut s, "siren1", c, quad(&[1], Some([255, 255, 255, 255])));
    if let Some(id) = light {
        let ids = upfit_scene::edit_collision::encode_runs(&vec![id as u32; 4]);
        s.nodes[n].props.push((crate::mesh::VERTEX_ID_PROP.into(), ids));
    }
    let mut st = police13();
    st.id = 150;
    set_sirens(&mut s, &st);
    (s, n)
}

fn apply_fix(s: &mut Scene, f: &CheckFinding, cx: &CheckContext) {
    let fx = fix_for(s, f, cx).unwrap_or_else(|| panic!("no fix for {}", f.check));
    let before = s.clone();
    fx.edit.apply(s).unwrap();
    // one undo step restores the scene
    let mut back = s.clone();
    fx.edit.invert().apply(&mut back).unwrap();
    assert_eq!(serde_json::to_string(&back).unwrap(), serde_json::to_string(&before).unwrap());
}

#[test]
fn many_4k() {
    let mut s = car();
    for i in 0..5 {
        tex(&mut s, &format!("livery{i}"), 4096, "DXT5", 13);
    }
    let f = run(&s, "tex.count.4k");
    assert_eq!(f.len(), 1);
    // the export keeps 4096 and fills +hi.ytd itself
    assert!(f[0].hint.contains("up to 4096") && f[0].hint.contains("by itself"), "{}", f[0].hint);
    s.textures.pop();
    assert!(run(&s, "tex.count.4k").is_empty());
}

#[test]
fn siren_id_without_a_setting() {
    let mut s = car();
    let cv = |id| upfit_meta::carvariations::police_template("testcar", id);
    // a carcols.meta of its own with siren 210 only
    s.props.push((crate::own_metas::PROP_CARCOLS.into(), upfit_meta::template::carcols_fallback("testcar", 210)));
    s.props.push(("upfit.meta.carvariations".into(), cv(113)));
    let f = run(&s, "siren.id.undefined");
    assert_eq!(f.len(), 1);
    assert!(f[0].finding.severity == Severity::Severe && f[0].finding.message.contains("siren setting 113"), "{:?}", f[0]);
    // its own setting, a siren of the game, none
    for id in [210, 5, 0] {
        s.props.last_mut().unwrap().1 = cv(id);
        assert!(run(&s, "siren.id.undefined").is_empty(), "{id}");
    }
}

/// The project may be called something else than the car.
#[test]
fn the_model_name_comes_from_vehicles_meta() {
    let mut s = car();
    s.name = "police2".into();
    set_sirens(&mut s, &SirenSetting { id: 140, ..police13() });
    let set = upfit_meta::template::police_set("mycar", 140);
    for (f, key) in upfit_meta::template::PROP_FILES {
        s.props.push((key.to_string(), set[*f].clone()));
    }
    assert!(run(&s, "siren.id.carvariations_missing").is_empty());
    // a real mismatch is still found, under the car's name
    let other = upfit_meta::template::police_set("other", 140);
    s.props.iter_mut().find(|(k, _)| k == "upfit.meta.carvariations").unwrap().1 = other["carvariations.meta"].clone();
    let f = run(&s, "siren.id.carvariations_missing");
    assert!(f.len() == 1 && f[0].finding.message.contains("'mycar'"), "{f:?}");
}

#[test]
fn livery_gap() {
    let mut s = car();
    tex(&mut s, "car_sign_1", 512, "DXT1", 10);
    tex(&mut s, "car_sign_2", 512, "DXT1", 10);
    assert!(run(&s, "tex.livery_incomplete").is_empty());
    tex(&mut s, "car_sign_4", 512, "DXT1", 10);
    let f = run(&s, "tex.livery_incomplete");
    assert!(f.len() == 1 && f[0].finding.message.ends_with("missing 3."), "{f:?}");
}

#[test]
fn placeholder_material() {
    let mut s = car();
    s.materials[0].shader = None;
    let f = run(&s, "mat.placeholder");
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].targets.materials, vec![0]);
    s.materials[0].shader = Some("vehicle_paint1".into());
    assert!(run(&s, "mat.placeholder").is_empty());
    s.materials[0].name = "Default Material".into();
    assert_eq!(run(&s, "mat.placeholder").len(), 1);
}

#[test]
fn dirt_reuses_diffuse() {
    let mut s = car();
    tex(&mut s, "body", 512, "DXT1", 10);
    s.materials[0].textures.push(TextureRef { slot: TextureSlot::Diffuse, texture: None, name: "body".into() });
    s.materials[0].textures.push(TextureRef { slot: TextureSlot::Dirt, texture: None, name: "body".into() });
    assert_eq!(run(&s, "mat.dirt_reuses_diffuse").len(), 1);
    tex(&mut s, "dirt", 512, "DXT1", 10);
    s.materials[0].textures[1].name = "dirt".into();
    assert!(run(&s, "mat.dirt_reuses_diffuse").is_empty());
}

/// 64 x 64 A8R8G8B8 picture with a lighter patch in the given channels.
fn dds(rgb: impl Fn(usize) -> [u8; 3]) -> Vec<u8> {
    let mut b = vec![0u8; 128];
    b[..4].copy_from_slice(b"DDS ");
    for (o, v) in [(4, 124u32), (12, 64), (16, 64), (28, 1), (76, 32), (80, 0x41), (88, 32), (92, 0xFF_0000), (96, 0xFF00), (100, 0xFF), (104, 0xFF00_0000)] {
        b[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    for i in 0..64 * 64 {
        let [r, g, bl] = rgb(i);
        b.extend_from_slice(&[bl, g, r, 255]);
    }
    b
}

#[test]
fn dirt_map_channels() {
    let mut s = car();
    tex(&mut s, "dirt", 64, "D3D:A8R8G8B8", 1);
    s.materials[0].textures.push(TextureRef { slot: TextureSlot::Dirt, texture: None, name: "dirt".into() });
    let k = s.textures.len() - 1;
    let mut say = |s: &mut Scene, d: Option<Vec<u8>>| {
        s.textures[k].dds = d;
        run(s, "mat.dirt_channels").iter().map(|f| f.message().to_string()).collect::<Vec<_>>()
    };
    let v = |i: usize| (i % 200) as u8;
    // good: the same grey in all three; no pixels = nothing to say
    assert!(say(&mut s, Some(dds(|i| [v(i); 3]))).is_empty());
    assert!(say(&mut s, None).is_empty());
    let m = say(&mut s, Some(dds(|i| [v(i), v(i), 0])));
    assert!(m.len() == 1 && m[0].contains("nothing in blue (dirt on wet roads)"), "{m:?}");
    let m = say(&mut s, Some(dds(|i| [0, v(i), 0])));
    assert!(m.len() == 1 && m[0].contains("red (dirt on dry roads) and blue"), "{m:?}");
    let m = say(&mut s, Some(dds(|_| [128, 127, 250])));
    assert!(m.len() == 1 && m[0].contains("normal map"), "{m:?}");
    // the small black placeholder means "no dirt" on purpose
    s.textures[k].width = 4;
    s.textures[k].height = 4;
    assert!(say(&mut s, Some(dds(|_| [0; 3]))).is_empty());
}

#[test]
fn dirt_needs_a_second_uv_channel() {
    let mut s = car();
    tex(&mut s, "dirt", 512, "DXT1", 10);
    s.materials[0].shader = Some("vehicle_mesh".into());
    s.materials[0].textures.push(TextureRef { slot: TextureSlot::Dirt, texture: None, name: "dirt".into() });
    for m in &mut s.meshes {
        m.uvs = vec![vec![[0.0; 2]; m.positions.len()]];
    }
    let bad = run(&s, "mat.dirt_uv");
    assert!(!bad.is_empty() && bad[0].message().contains("only one UV channel"));
    // a shader that reads everything through UV 1
    s.materials[0].shader = Some("vehicle_paint2".into());
    assert!(run(&s, "mat.dirt_uv").is_empty());
    s.materials[0].shader = Some("vehicle_mesh".into());
    for m in &mut s.meshes {
        let u = m.uvs[0].clone();
        m.uvs.push(u);
    }
    assert!(run(&s, "mat.dirt_uv").is_empty());
}

#[test]
fn emissive_below_glass_and_fix() {
    let mut s = car();
    s.materials.push(mat("glass", "vehicle_vehglass"));
    s.materials.push(mat("light", "vehicle_lightsemissive"));
    let c = chassis(&s);
    add_mesh(&mut s, "headlight_l", c, quad(&[2, 1], None));
    let f = run(&s, "mat.emissive_below_glass");
    assert_eq!(f.len(), 1);
    apply_fix(&mut s, &f[0], &CheckContext::default());
    assert!(run(&s, "mat.emissive_below_glass").is_empty());
    assert_eq!(s.materials[1].name, "light");
}

fn vehicles_with(s: &mut Scene, field: &str, v: &str) {
    let mut m = upfit_meta::vehicles::VehiclesMeta::parse(&upfit_meta::vehicles::police_template("testcar")).unwrap();
    m.set(0, field, v);
    assert_eq!(m.get(0, field).as_deref(), Some(v));
    s.props.retain(|(k, _)| k != "upfit.meta.vehicles");
    s.props.push(("upfit.meta.vehicles".into(), m.to_string()));
}

#[test]
fn tint_grey_and_fix() {
    let mut s = car();
    vehicles_with(&mut s, "diffuseTint", "0xAA102030");
    let f = run(&s, "tint.diffuse_tint_grey");
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].meta[0].field, "diffuseTint");
    apply_fix(&mut s, &f[0], &CheckContext::default());
    assert!(run(&s, "tint.diffuse_tint_grey").is_empty());
    vehicles_with(&mut s, "diffuseTint", "0x00FFFFFF");
    assert!(run(&s, "tint.diffuse_tint_grey").is_empty());
}

#[test]
fn tint_without_tintable_glass() {
    let mut s = car();
    s.materials.push(mat("glass", "vehicle_vehglass"));
    let c = chassis(&s);
    let w = add_mesh(&mut s, "windscreen", c, quad(&[1], Some([0, 0, 0, 0])));
    vehicles_with(&mut s, "diffuseTint", "0x80000000");
    assert_eq!(run(&s, "tint.no_tint_glass").len(), 1);
    let m = s.nodes[w].mesh.unwrap();
    s.meshes[m].colors[0][0][3] = 255;
    assert!(run(&s, "tint.no_tint_glass").is_empty());
}

#[test]
fn dim_note_only_with_sirens() {
    assert!(run(&car(), "lights.dim_note").is_empty());
    let (s, _) = with_siren(None);
    assert_eq!(run(&s, "lights.dim_note").len(), 1);
}

#[test]
fn emissive_dark() {
    let mut s = car();
    s.materials.push(mat("light", "vehicle_lightsemissive"));
    let c = chassis(&s);
    let n = add_mesh(&mut s, "taillight_l", c, quad(&[1], Some([0, 0, 0, 3])));
    assert_eq!(run(&s, "lights.emissive_dark").len(), 1);
    let m = s.nodes[n].mesh.unwrap();
    s.meshes[m].colors[0] = vec![[200, 200, 200, 3]; 4];
    assert!(run(&s, "lights.emissive_dark").is_empty());
}

#[test]
fn bones_128() {
    let mut s = car();
    let c = chassis(&s);
    for i in 0..127 {
        add_mesh(&mut s, &format!("misc_{i}"), c, quad(&[0], None));
    }
    assert!(run(&s, "budget.bones_128").is_empty()); // 128 incl. chassis
    add_mesh(&mut s, "misc_x", c, quad(&[0], None));
    assert_eq!(run(&s, "budget.bones_128").len(), 1);
}

#[test]
fn siren_ids_and_fix() {
    let (mut s, _) = with_siren(None);
    assert!(run(&s, "siren.id.vanilla").is_empty() && run(&s, "siren.id.byte_range").is_empty());
    let mut st = police13();
    st.id = 5;
    set_sirens(&mut s, &st);
    let f = run(&s, "siren.id.vanilla");
    assert_eq!(f.len(), 1);
    let cx = CheckContext { other_siren_ids: Some(vec![(upfit_meta::carcols::package_ids("testcar", false).siren, "other.meta".into())]), ..Default::default() };
    apply_fix(&mut s, &f[0], &cx);
    let id = scene::siren_setting(&s).unwrap().id;
    assert!((128..=254).contains(&id) && id != upfit_meta::carcols::package_ids("testcar", false).siren);
    st.id = 300;
    set_sirens(&mut s, &st);
    let f = run(&s, "siren.id.byte_range");
    assert_eq!(f.len(), 1);
    s.props.push(("upfit.siren_limit".into(), "32".into()));
    assert!(run(&s, "siren.id.byte_range").is_empty());
}

/// 255 and 65535 are errors at every limit, wherever the id comes from; other ids are not.
#[test]
fn reserved_siren_id() {
    let (mut s, _) = with_siren(None);
    let mut st = police13();
    for limit in [None, Some("20"), Some("32"), Some("48")] {
        set_limit(&mut s, limit);
        for (id, n) in [(255, 1), (65535, 1), (0, 0), (128, 0), (254, 0), (256, 0), (1500, 0), (65534, 0)] {
            st.id = id;
            set_sirens(&mut s, &st);
            let f = run(&s, "siren.id.reserved");
            assert_eq!(f.len(), n, "id {id}, limit {limit:?}");
            assert!(f.iter().all(|f| f.finding.severity == Severity::Severe && f.finding.message.starts_with(&format!("siren setting id {id} is reserved"))), "{f:?}");
            assert!(run(&s, "siren.id.undefined").is_empty(), "id {id}");
        }
    }
    // from the car's own files, nothing in the Lighting tab
    let mut s = car();
    s.props.push((crate::own_metas::PROP_CARCOLS.into(), upfit_meta::template::carcols_fallback("testcar", 255)));
    s.props.push(("upfit.meta.carvariations".into(), upfit_meta::carvariations::police_template("testcar", 255)));
    assert_eq!(run(&s, "siren.id.reserved").len(), 1);
    // the setting alone, while the car points at one of the game
    s.props.last_mut().unwrap().1 = upfit_meta::carvariations::police_template("testcar", 5);
    assert_eq!(run(&s, "siren.id.reserved").len(), 1);
}

fn set_limit(s: &mut Scene, to: Option<&str>) {
    s.props.retain(|(k, _)| k != "upfit.siren_limit");
    s.props.extend(to.map(|t| ("upfit.siren_limit".to_string(), t.to_string())));
}

/// A note, whatever else is there: it never makes a car worse.
#[test]
fn author_note() {
    let mut s = car();
    for (author, n) in [(None, 1), (Some("  "), 1), (Some("Me"), 0)] {
        s.props.retain(|(k, _)| k != "upfit.meta.author");
        s.props.extend(author.map(|a| ("upfit.meta.author".to_string(), a.to_string())));
        let f = run(&s, "pkg.no_author");
        assert_eq!(f.len(), n, "{author:?}");
        assert!(f.iter().all(|f| f.finding.severity == Severity::Info && f.finding.message.contains("--author") && f.finding.message.contains("Export panel")));
    }
}

/// Fault 1: rows above the limit were written without a word.
#[test]
fn rows_above_the_limit() {
    let (mut s, _) = with_siren(None);
    let mut st = police13();
    st.id = 150;
    for (rows, limit, want) in [
        (20, None, None),
        (21, None, Some("row 21 is above it (1 too many)")),
        (32, Some("20"), Some("rows 21 to 32 are above it (12 too many)")),
        (32, Some("32"), None),
        (40, Some("32"), Some("rows 33 to 40 are above it (8 too many)")),
        (40, Some("48"), Some("siren limit is 32: rows 33 to 40")),
    ] {
        st.sirens = vec![police13().sirens[0].clone(); rows];
        set_sirens(&mut s, &st);
        set_limit(&mut s, limit);
        let f = run(&s, "siren.rows.over_limit");
        assert_eq!(f.len(), want.is_some() as usize, "{rows} rows, {limit:?}");
        let Some(want) = want else { continue };
        let m = &f[0].finding.message;
        assert!(f[0].finding.severity == Severity::Warning && m.contains(want), "{m}");
        // only what is known: the adjuster's readme says nothing about more than 32
        assert_eq!(m.contains("do not work"), limit.is_none() || limit == Some("20"), "{m}");
        assert_eq!(m.contains("not known"), rows == 40, "{m}");
    }
}

/// A limit only a newer Upfit knows: the largest known one, one note, wide ids stay right.
#[test]
fn a_limit_of_a_newer_version() {
    let (mut s, _) = with_siren(None);
    let mut st = police13();
    st.id = 1500;
    set_sirens(&mut s, &st);
    for (limit, note, narrow) in [(None, 0, 1), (Some("20"), 0, 1), (Some("32"), 0, 0), (Some("40"), 1, 0), (Some("48"), 1, 0), (Some("abc"), 0, 1)] {
        set_limit(&mut s, limit);
        let f = run(&s, "siren.limit.newer");
        assert_eq!((f.len(), run(&s, "siren.id.byte_range").len()), (note, narrow), "{limit:?}");
        assert!(f.iter().all(|f| f.finding.message.starts_with("This project was made with a newer Upfit for ") && f.finding.message.contains("this version handles 32")), "{f:?}");
    }
}

/// Fault 4: a project set to 32 was told that it needs the adjuster.
#[test]
fn rig_check_follows_the_limit() {
    let (mut s, _) = with_siren(None);
    let c = chassis(&s);
    add_mesh(&mut s, "siren21", c, quad(&[1], None));
    let said = |s: &Scene| crate::rig_check::check(s).findings.into_iter().map(|f| f.message).find(|m| m.contains("> siren"));
    assert_eq!(said(&s).as_deref(), Some("siren21 > siren20: needs the 32-siren limit adjuster"));
    for l in ["32", "48"] {
        set_limit(&mut s, Some(l));
        assert_eq!(said(&s), None, "{l}");
    }
    add_mesh(&mut s, "siren33", c, quad(&[1], None));
    assert_eq!(said(&s).as_deref(), Some("siren33 > siren32: above the 32 sirens the limit adjuster allows"));
}

/// Ids 14-20 (DLC police cars) and DLC light ids warn, a stored id stays until the fix.
#[test]
fn game_car_ids_warn_and_fix() {
    let (mut s, _) = with_siren(None);
    let mut st = police13();
    for id in 1..=21 {
        st.id = id;
        set_sirens(&mut s, &st);
        assert_eq!(run(&s, "siren.id.vanilla").len(), (id <= 20) as usize, "{id}");
    }
    let mut l = upfit_meta::carcols::vanilla_presets().1[0].clone();
    for (id, bad) in [(0, false), (76, true), (89, false), (150, true), (217, true), (230, false)] {
        l.id = id;
        s.props.retain(|(k, _)| k != "upfit.carcols.lights");
        s.props.push(("upfit.carcols.lights".into(), serde_json::to_string(&l).unwrap()));
        let f = run(&s, "light.id.vanilla");
        assert_eq!(f.len(), bad as usize, "{id}");
        if bad {
            apply_fix(&mut s, &f[0], &CheckContext::default());
            let new = scene::light_setting(&s).unwrap();
            assert!(!upfit_meta::carcols::is_game_light_id(new.id) && new.id != 0);
            assert_eq!(upfit_meta::carcols::LightSetting { id, ..new }, l, "only the id changes");
            assert!(run(&s, "light.id.vanilla").is_empty());
        }
    }
}

/// The fix for a kit id single player cannot hold.
#[test]
fn high_kit_id_fix_renames_the_link_too() {
    use upfit_meta::kits::{KitsData, ModKit, PROP_KITS};
    let mut s = car();
    let d = KitsData { format: 1, kits: vec![ModKit::new("1005_x_modkit", 1005), ModKit::new("5000_testcar_modkit", 5000)] };
    s.props.push((PROP_KITS.into(), d.to_prop()));
    let cv = "<CVehicleModelInfoVariation>\n  <variationData>\n    <Item>\n      <modelName>testcar</modelName>\n      <kits>\n        <Item>0_default_modkit</Item>\n        <Item>5000_testcar_modkit</Item>\n      </kits>\n    </Item>\n  </variationData>\n</CVehicleModelInfoVariation>\n";
    s.props.push((scene::PROP_CARVARIATIONS.into(), cv.into()));
    let f = CheckFinding { check: "63/K21".into(), finding: Finding { id: "63/K21".into(), severity: Severity::Warning, message: "m".into(), measured: 0.0, reference: 0.0, unit: String::new(), source: String::new(), subject: None }, hint: String::new(), targets: Default::default(), meta: vec![MetaTarget { file: "carcols".into(), field: "kits[1]".into(), siren_row: None }] };
    let cx = CheckContext { other_kit_ids: Some((1000..=1010).collect()), ..Default::default() };
    apply_fix(&mut s, &f, &cx);
    let d = KitsData::from_prop(s.prop(PROP_KITS)).unwrap();
    let k = &d.kits[1];
    assert!((1011..=1023).contains(&k.id), "{}", k.id);
    assert_eq!(k.kit_name, format!("{}_testcar_modkit", k.id));
    assert_eq!(d.kits[0].id, 1005, "the other kit keeps its id");
    assert_eq!(s.prop(scene::PROP_CARVARIATIONS).unwrap(), cv.replace("5000_testcar_modkit", &k.kit_name));
}

#[test]
fn k19_gets_the_same_fix() {
    let (s, _) = with_siren(None);
    let f = CheckFinding { check: "63/K19".into(), finding: Finding { id: "63/K19".into(), severity: Severity::Warning, message: "m".into(), measured: 0.0, reference: 0.0, unit: String::new(), source: String::new(), subject: None }, hint: String::new(), targets: Default::default(), meta: vec![] };
    let cx = CheckContext { other_siren_ids: Some(vec![(150, "x".into())]), ..Default::default() };
    let fx = fix_for(&s, &f, &cx).unwrap();
    assert!(fx.label.contains("was 150"));
}

#[test]
fn carvariations_missing() {
    let (mut s, _) = with_siren(None);
    s.props.push(("upfit.meta.carvariations".into(), upfit_meta::carvariations::police_template("othercar", 150)));
    assert_eq!(run(&s, "siren.id.carvariations_missing").len(), 1);
    s.props.retain(|(k, _)| k != "upfit.meta.carvariations");
    s.props.push(("upfit.meta.carvariations".into(), upfit_meta::carvariations::police_template("testcar", 150)));
    assert!(run(&s, "siren.id.carvariations_missing").is_empty());
}

#[test]
fn risky_fields_and_fix() {
    let (mut s, _) = with_siren(None);
    assert!(run(&s, "siren.fields.risky").is_empty());
    let mut st = scene::siren_setting(&s).unwrap();
    st.light_outer_cone_angle = 33.0;
    st.texture_name = "my_texture".into();
    set_sirens(&mut s, &st);
    let f = run(&s, "siren.fields.risky");
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].meta.len(), 2);
    apply_fix(&mut s, &f[0], &CheckContext::default());
    assert!(run(&s, "siren.fields.risky").is_empty());
}

#[test]
fn scale_factor() {
    let (mut s, n) = with_siren(None);
    s.nodes[n].local = Mat4::from_scale(Vec3::splat(0.1));
    let mut st = scene::siren_setting(&s).unwrap();
    st.sirens[0].scale_factor = 2;
    set_sirens(&mut s, &st);
    assert_eq!(run(&s, "siren.scale_factor").len(), 1);
    st.sirens[0].scale_factor = 10;
    st.sirens[0].scale = true;
    set_sirens(&mut s, &st);
    assert!(run(&s, "siren.scale_factor").is_empty());
}

#[test]
fn facing_front_rear_only() {
    let (mut s, n) = with_siren(None);
    let mut st = scene::siren_setting(&s).unwrap();
    st.sirens[0].rotate = false;
    st.sirens[0].flash = true;
    st.sirens[0].flashiness.delta = 0.0;
    set_sirens(&mut s, &st);
    // unturned bone: vanilla style, never judged
    assert!(run(&s, "siren.facing_delta").is_empty());
    s.nodes[n].local = Mat4::from_quat(Quat::from_rotation_y(std::f32::consts::PI));
    assert_eq!(run(&s, "siren.facing_delta").len(), 1);
    st.sirens[0].flashiness.delta = std::f32::consts::PI;
    set_sirens(&mut s, &st);
    assert!(run(&s, "siren.facing_delta").is_empty());
    // sideways: only the info note, never the warning
    s.nodes[n].local = Mat4::from_quat(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
    assert!(run(&s, "siren.facing_delta").is_empty());
    assert_eq!(run(&s, "siren.facing_side_note").len(), 1);
}

#[test]
fn light_id_leftover_and_fix() {
    let (mut s, _) = with_siren(Some(12));
    let f = run(&s, "siren.light_id_leftover");
    assert_eq!(f.len(), 1);
    apply_fix(&mut s, &f[0], &CheckContext::default());
    assert!(run(&s, "siren.light_id_leftover").is_empty());
    let (s, _) = with_siren(Some(0));
    assert!(run(&s, "siren.light_id_leftover").is_empty());
}

#[test]
fn colour_preset() {
    let (mut s, _) = with_siren(None);
    assert!(run(&s, "siren.colour_preset").is_empty());
    let mut st = scene::siren_setting(&s).unwrap();
    st.sirens[0].color = 0xFF123456;
    set_sirens(&mut s, &st);
    assert_eq!(run(&s, "siren.colour_preset").len(), 1);
    // off by default
    assert!(run_checks(&s, &CheckSettings::default()).iter().all(|f| f.finding.id != "siren.colour_preset"));
}

#[test]
fn rotator_preset() {
    let (mut s, _) = with_siren(None);
    let mut st = scene::siren_setting(&s).unwrap();
    st.sirens[0].rotate = true;
    st.sirens[0].flash = false;
    st.sirens[0].rotation.sequencer = 2290649224;
    set_sirens(&mut s, &st);
    assert!(run(&s, "siren.rotator_preset").is_empty());
    st.sirens[0].rotation.sequencer = 12345;
    set_sirens(&mut s, &st);
    assert_eq!(run(&s, "siren.rotator_preset").len(), 1);
}

#[test]
fn siren_rows() {
    let (mut s, _) = with_siren(None);
    let mut st = scene::siren_setting(&s).unwrap();
    for (i, l) in st.sirens.iter_mut().enumerate() {
        l.flash = true;
        l.rotate = false;
        l.flashiness.sequencer = if i < 2 { 0xAAAA_AAAA } else { 0 };
    }
    set_sirens(&mut s, &st);
    assert_eq!(run(&s, "siren.pattern_no_bone").len(), 1); // row 2
    assert!(run(&s, "siren.bone_no_pattern").is_empty());
    st.sirens[1].flashiness.sequencer = 0;
    st.sirens[0].flashiness.sequencer = 0;
    set_sirens(&mut s, &st);
    assert!(run(&s, "siren.pattern_no_bone").is_empty());
    assert_eq!(run(&s, "siren.bone_no_pattern").len(), 1);
}

#[test]
fn joint_without_collision_and_fix() {
    let mut s = car();
    let c = chassis(&s);
    let d = add_mesh(&mut s, "cargodoor", c, cube(0));
    s.nodes[d].props.push((upfit_scene::joint::PROP_JOINT.into(), "X,0,60".into()));
    let f = run(&s, "joint.no_collision");
    assert_eq!(f.len(), 1);
    apply_fix(&mut s, &f[0], &CheckContext::default());
    assert!(run(&s, "joint.no_collision").is_empty());
    // a door gets its physics piece from the mesh: not flagged
    let mut s = car();
    let c = chassis(&s);
    let d = add_mesh(&mut s, "door_dside_f", c, quad(&[0], None));
    s.nodes[d].props.push((upfit_scene::joint::PROP_JOINT.into(), "Z,-70,0".into()));
    assert!(run(&s, "joint.no_collision").is_empty());
}

#[test]
fn slide_option() {
    let mut s = car();
    let c = chassis(&s);
    let d = add_mesh(&mut s, "cargodoor", c, quad(&[0], None));
    assert!(run(&s, "joint.slide_not_exported").is_empty());
    s.nodes[d].props.push(("SlideZ".into(), "0.4".into()));
    assert_eq!(run(&s, "joint.slide_not_exported").len(), 1);
    // a slide of Upfit's own settles it; without a [COL] mesh it still cannot move
    s.nodes[d].props.push((upfit_scene::joint::PROP_JOINT.into(), "slide Y,-0.4,0".into()));
    assert!(run(&s, "joint.slide_not_exported").is_empty());
    let f = run(&s, "joint.no_collision");
    assert_eq!(f.len(), 1);
    assert!(f[0].message().contains("slide Y,-0.4,0"), "{}", f[0].message());
}

#[test]
fn layout_unknown() {
    let mut s = car();
    vehicles_with(&mut s, "layout", "LAYOUT_STANDRAD");
    assert_eq!(run(&s, "meta.layout_unknown").len(), 1);
    vehicles_with(&mut s, "layout", "LAYOUT_STANDARD");
    assert!(run(&s, "meta.layout_unknown").is_empty());
}

#[test]
fn game_name_rules() {
    let mut s = car();
    assert!(run(&s, "meta.game_name").is_empty(), "no vehicles.meta of its own");
    let model = s.name.clone();
    s.props.push(("upfit.meta.vehicles".into(), String::new()));
    let k = s.props.len() - 1;
    for (name, hits) in [("CAR2020", 0), ("", 1), ("ABCDEFGHIJKL", 1), ("RFS_CAT6", 1), ("MY_LONG_CAR_NAME", 2)] {
        let mut v = upfit_meta::vehicles::VehiclesMeta::parse(&upfit_meta::vehicles::police_template(&model)).unwrap();
        v.set(0, "gameName", name);
        s.props[k].1 = v.to_string();
        let f = run(&s, "meta.game_name");
        assert_eq!(f.len(), hits, "{name}");
        assert!(f.iter().all(|f| f.finding.severity == Severity::Info && f.meta[0].field == "gameName"));
    }
}

#[test]
fn package_parity() {
    let base = std::env::temp_dir().join(format!("upfit_checks_parity_{}", std::process::id()));
    let (a, b) = (base.join("lml"), base.join("fivem"));
    for d in [&a, &b] {
        std::fs::create_dir_all(d.join("stream")).unwrap();
        std::fs::create_dir_all(d.join("data")).unwrap();
        std::fs::write(d.join("stream/x.yft"), b"1234").unwrap();
        std::fs::write(d.join("data/vehicles.meta"), b"<x/>").unwrap();
    }
    let cx = CheckContext { package_dirs: Some((a.clone(), b.clone())), ..Default::default() };
    let s = car();
    assert!(run_cx(&s, &cx, "pkg.layout_parity").is_empty());
    std::fs::write(b.join("data/vehicles.meta"), b"<y/>").unwrap();
    std::fs::write(a.join("stream/x.ytd"), b"1").unwrap();
    let f = run_cx(&s, &cx, "pkg.layout_parity");
    std::fs::remove_dir_all(&base).unwrap();
    assert_eq!(f.len(), 1);
    assert!(f[0].finding.message.contains("data/vehicles.meta differs") && f[0].finding.message.contains("stream/x.ytd only in single-player"));
}

#[test]
fn settings_switch_off_and_regrade() {
    let mut s = car();
    s.materials[0].shader = None;
    let mut set = CheckSettings::default();
    assert_eq!(run_checks(&s, &set).iter().filter(|f| f.check == "mat.placeholder").count(), 1);
    set.set_severity("mat.placeholder", Some(Severity::Info));
    assert_eq!(run_checks(&s, &set).iter().find(|f| f.check == "mat.placeholder").unwrap().finding.severity, Severity::Info);
    set.set_enabled("mat.placeholder", false);
    assert!(run_checks(&s, &set).iter().all(|f| f.check != "mat.placeholder"));
}

#[test]
fn fix_all_is_one_step() {
    let mut s = car();
    s.materials.push(mat("glass", "vehicle_vehglass"));
    s.materials.push(mat("light", "vehicle_lightsemissive"));
    s.materials.push(mat("glass2", "vehicle_vehglass"));
    s.materials.push(mat("light2", "vehicle_lightsemissive"));
    let c = chassis(&s);
    add_mesh(&mut s, "headlight_l", c, quad(&[2, 1], None));
    add_mesh(&mut s, "headlight_r", c, quad(&[4, 3], None));
    assert_eq!(run(&s, "mat.emissive_below_glass").len(), 2);
    let fx = fix_all(&s, "mat.emissive_below_glass", &CheckContext::default(), &all_on()).unwrap();
    let before = serde_json::to_string(&s).unwrap();
    fx.edit.apply(&mut s).unwrap();
    assert!(run(&s, "mat.emissive_below_glass").is_empty());
    fx.edit.invert().apply(&mut s).unwrap();
    assert_eq!(serde_json::to_string(&s).unwrap(), before);
}

#[test]
fn every_new_check_has_a_test_here() {
    let src = include_str!("tests_checks.rs");
    for c in registry().iter().filter(|c| c.origin == Origin::Checks) {
        assert!(src.contains(&format!("\"{}\"", c.id)), "no test names {}", c.id);
    }
}
