//! `LodOptions::compound` - a plain mesh becomes a compound in the same step that
//! generates its LODs, with exactly the content of converting by hand and then generating.

use upfit_lod::*;
use upfit_project::{OpenOptions, Project};
use upfit_scene::*;

fn grid(name: &str, n: usize, x0: f32) -> Mesh {
    let (mut positions, mut uvs, mut normals, mut colors, mut indices) = (vec![], vec![], vec![], vec![], vec![]);
    for j in 0..=n {
        for i in 0..=n {
            let (x, z) = (x0 + i as f32 / n as f32, j as f32 / n as f32);
            positions.push([x, 0.02 * ((x * 11.0).sin() * (z * 8.0).cos()), z]);
            uvs.push([i as f32 / n as f32, z]);
            normals.push([0.0, 1.0, 0.0]);
            colors.push([200, 255, 255, 255]);
        }
    }
    let w = (n + 1) as u32;
    for j in 0..n as u32 {
        for i in 0..n as u32 {
            let a = j * w + i;
            indices.extend([a, a + w, a + w + 1, a, a + w + 1, a + 1]);
        }
    }
    let count = indices.len() as u32;
    Mesh { name: name.into(), positions, normals: Some(normals), tangents: None, uvs: vec![uvs], colors: vec![colors], indices, submeshes: vec![SubMesh { material: 0, start: 0, count }], source_id: None }
}

/// chassis > bodyshell (a compound already), `second` (plain mesh, moved off the origin)
fn scene(second: &str) -> Scene {
    let mut s = Scene::default();
    s.materials.push(Material::named("paint"));
    let layer = s.add_node(Node::new("Layer 0", NodeKind::Layer), None);
    let root = s.add_node(Node::new("#Root_0", NodeKind::Group), Some(layer));
    let model = s.add_node(Node::new("car_hi", NodeKind::Dummy), Some(root));
    let chassis = s.add_node(Node::new("chassis", NodeKind::Compound), Some(model));
    let body = s.add_node(Node::new("bodyshell", NodeKind::Compound), Some(chassis));
    let mut n = Node::new("bodyshell_L0", NodeKind::Mesh);
    n.lod = Some(LodSlot::from_mask(1));
    n.mesh = Some(0);
    s.meshes.push(grid("bodyshell_L0", 24, 0.0));
    s.add_node(n, Some(body));
    let mut n = Node::new(second, NodeKind::Mesh);
    n.local = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, 1.5));
    n.mesh = Some(1);
    s.meshes.push(grid(second, 24, 0.0));
    s.add_node(n, Some(chassis));
    s
}

fn opts(compound: bool) -> LodOptions {
    LodOptions { compound, ..Default::default() }
}

fn generate(s: &Scene, o: &LodOptions) -> (Scene, LodGeneration) {
    let g = compute_lods(s, &plan_lods(s, o).unwrap(), &Control::none()).unwrap();
    let mut t = s.clone();
    g.edit.apply(&mut t).unwrap();
    (t, g)
}

fn content(s: &Scene) -> String {
    format!("{:?}\n{:?}\n{:?}\n{:?}", s.roots, s.nodes, s.meshes, s.props)
}

fn exported(s: &Scene) -> Vec<(String, Vec<u8>)> {
    upfit_export::export_vehicle(s, &upfit_export::ExportOptions { name: "car".into(), ..Default::default() }).unwrap().files
}

fn at(s: &Scene, name: &str) -> usize {
    s.nodes.iter().position(|n| n.name == name).unwrap_or_else(|| panic!("no {name}: {:?}", s.nodes.iter().map(|n| &n.name).collect::<Vec<_>>()))
}

#[test]
fn same_as_converting_by_hand_and_then_generating() {
    let s = scene("boot");
    let (auto, g) = generate(&s, &opts(true));
    assert_eq!(g.result.compounds, ["boot"], "only the plain mesh is converted");

    let mut hand = s.clone();
    let e = upfit_mesh::compound::convert_to_compound(&hand, at(&s, "boot"), &Default::default()).unwrap();
    e.apply(&mut hand).unwrap();
    let (hand, _) = generate(&hand, &opts(false));
    assert_eq!(content(&auto), content(&hand));
    let (a, b) = (exported(&auto), exported(&hand));
    assert!(!a.is_empty());
    assert_eq!(a.iter().map(|f| &f.0).collect::<Vec<_>>(), b.iter().map(|f| &f.0).collect::<Vec<_>>());
    assert!(a == b, "exported bytes differ");

    // one part with a slot per level
    let part = at(&auto, "boot");
    assert_eq!(auto.nodes[part].kind, NodeKind::Compound);
    let masks: Vec<u32> = auto.nodes[part].children.iter().filter_map(|&c| auto.nodes[c].lod.map(|l| l.mask)).collect();
    assert!(masks.len() > 1 && masks[0] == 1, "{masks:?}");
    assert_eq!(auto.world_transform(at(&auto, "boot_L0")), s.world_transform(at(&s, "boot")));
}

#[test]
fn off_keeps_suffixed_parts() {
    let s = scene("boot");
    let (t, g) = generate(&s, &opts(false));
    assert!(g.result.compounds.is_empty());
    assert_eq!(t.nodes[at(&t, "boot")].kind, NodeKind::Mesh);
    let l1 = &t.nodes[at(&t, "boot_L1")];
    assert_eq!((l1.parent, l1.lod), (t.nodes[at(&t, "boot")].parent, None));
}

#[test]
fn a_suffixed_name_and_its_overrides_are_kept() {
    let mut s = scene("boot_L0");
    let mut rules = LodRules::default();
    let mut o = PartOverride::default();
    o.levels[1] = Some(LevelRule::new(LodAction::Drop));
    rules.parts.insert("boot_L0".into(), o.clone());
    rules.parts.insert("bodyshell_L0".into(), o);
    rules_edit(&s, &rules).unwrap().apply(&mut s).unwrap();
    let (t, _) = generate(&s, &opts(true));
    assert_eq!(t.nodes[at(&t, "boot")].kind, NodeKind::Compound);
    at(&t, "boot_L0");
    at(&t, "boot_L1");
    assert!(!t.nodes.iter().any(|n| n.name == "boot_L2" || n.name == "boot_L0_L0"));

    // without the suffix the mesh is renamed, and its override goes along
    let mut s = scene("boot");
    let o = rules.parts.remove("boot_L0").unwrap();
    rules.parts.insert("boot".into(), o);
    rules_edit(&s, &rules).unwrap().apply(&mut s).unwrap();
    let (t, _) = generate(&s, &opts(true));
    assert!(!t.nodes.iter().any(|n| n.name == "boot_L2"), "override lost");
    assert!(LodRules::from_scene(&t).unwrap().parts.contains_key("boot_L0"));
}

#[test]
fn one_undo_step_in_a_project_file() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("compound-{}.upfit", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = scene("boot");
    // a second plain mesh: two compounds are inserted in one step
    let chassis = at(&s, "chassis");
    let mut n = Node::new("bonnet", NodeKind::Mesh);
    n.mesh = Some(2);
    s.meshes.push(grid("bonnet", 24, 3.0));
    s.add_node(n, Some(chassis));
    let mut p = Project::create(&dir, s).unwrap();
    let before = content(p.scene());
    let depth = p.undo_depth();
    let plan = plan_lods(p.scene(), &opts(true)).unwrap();
    let r = generate_lods(&mut p, &plan, &Control::none()).unwrap();
    assert_eq!(r.compounds.len(), 2, "{r:?}");
    assert_eq!(p.undo_depth(), depth + 1);
    let after = content(p.scene());
    assert!(p.undo().unwrap());
    assert_eq!(content(p.scene()), before);
    assert!(p.redo().unwrap());
    assert_eq!(content(p.scene()), after);
    p.save().unwrap();
    drop(p);
    let (p, _) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(content(p.scene()), after, "save / reopen");
    // running again has nothing left to convert
    let again = compute_lods(p.scene(), &plan_lods(p.scene(), &opts(true)).unwrap(), &Control::none()).unwrap();
    assert!(again.result.compounds.is_empty() && again.result.added == 0);
}
