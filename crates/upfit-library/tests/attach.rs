//! Fold-ins: virtual `roof` attach point (CLI places parts like the app), part bounds in
//! `AssetStats`, exact undo depth from `insert_asset`, one "missing credit" rule.

use glam::Vec3;
use std::path::{Path, PathBuf};
use upfit_library::*;
use upfit_project::Project;
use upfit_scene::{Mesh, Node, NodeKind, Scene};

fn tmp(name: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("upfit-attach").join(format!("{name}-{}-{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Axis-aligned box mesh (8 verts, 12 tris).
fn boxm(name: &str, mn: [f32; 3], mx: [f32; 3]) -> Mesh {
    let p = |x: usize, y: usize, z: usize| [if x == 0 { mn[0] } else { mx[0] }, if y == 0 { mn[1] } else { mx[1] }, if z == 0 { mn[2] } else { mx[2] }];
    Mesh {
        name: name.into(),
        positions: vec![p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1), p(0, 1, 0), p(1, 1, 0), p(1, 1, 1), p(0, 1, 1)],
        normals: None,
        tangents: None,
        uvs: vec![],
        colors: vec![],
        indices: vec![0, 1, 2, 0, 2, 3, 4, 6, 5, 4, 7, 6, 0, 4, 5, 0, 5, 1, 1, 5, 6, 1, 6, 2, 2, 6, 7, 2, 7, 3, 3, 7, 4, 3, 4, 0],
        submeshes: vec![],
        source_id: None,
    }
}

fn mesh_node(s: &mut Scene, name: &str, m: Mesh, parent: Option<usize>) -> usize {
    s.meshes.push(m);
    let mut n = Node::new(name, NodeKind::Mesh);
    n.mesh = Some(s.meshes.len() - 1);
    s.add_node(n, parent)
}

#[test]
fn roof_virtual_point_bounds_and_undo_depth() {
    let d = tmp("roof");
    let lib = Library::create(d.join("lib"), "t").unwrap();
    // car: chassis at y=0.3, body box 2 x 1.5 x 4 (top at y = 0.3 + 1.2 = 1.5)
    let mut car = Scene { name: "car".into(), ..Default::default() };
    let mut ch = Node::new("chassis", NodeKind::Dummy);
    ch.local = glam::Mat4::from_translation(Vec3::new(0.0, 0.3, 0.0));
    let ch = car.add_node(ch, None);
    mesh_node(&mut car, "bodyshell", boxm("body", [-1.0, 0.0, -2.0], [1.0, 1.2, 2.0]), Some(ch));
    // part: a 1.2 x 0.1 x 0.3 bar whose own origin is at its centre
    let mut part = Scene { name: "bar".into(), ..Default::default() };
    mesh_node(&mut part, "lightbar", boxm("bar", [-0.6, -0.05, -0.15], [0.6, 0.05, 0.15]), None);
    let meta = lib
        .save_part(&part, &[0], AssetDraft { name: "Bar".into(), attach: Some(Attach { bone: "roof".into(), ..Default::default() }), credits: Credits { author: "A".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let b = meta.stats.bounds.expect("bounds stored");
    assert!((Vec3::from(b.size()) - Vec3::new(1.2, 0.1, 0.3)).length() < 1e-5, "{:?}", b);
    let mut p = Project::create(d.join("car.upfit"), car).unwrap();
    let depth = p.undo_depth();
    let r = lib.insert_asset(&mut p, &meta.id, &InsertOptions::default()).unwrap();
    assert_eq!((r.undo_depth_before, r.undo_depth_after), (depth, depth + 1));
    assert_eq!((r.attached_to.as_deref(), r.placed_at.as_deref()), (None, Some("chassis")), "top level, placed by its stored point");
    assert!(r.virtual_point.as_deref().unwrap().starts_with("roof (0.00, 1.50, 0.00)"), "{:?}", r.virtual_point);
    let s = p.scene();
    let i = s.nodes.iter().position(|n| n.name == "lightbar").unwrap();
    let (mn, _) = attach::bounds(s, |k| k == i).unwrap();
    assert!((mn.y - 1.5).abs() < 1e-5, "bottom on the roof: {mn}");
    // undo exactly this insert
    while p.undo_depth() > r.undo_depth_before {
        p.undo().unwrap();
    }
    assert!(!p.scene().nodes.iter().any(|n| n.name == "lightbar"));
    // a real `roof` node wins over the virtual point
    assert!(attach::is_virtual("Roof") && !attach::is_virtual("chassis"));
}

#[test]
fn one_missing_credit_rule() {
    let c = |a: &str, l: &str| Credits { author: a.into(), credit_line: l.into(), ..Default::default() };
    assert!(c("", "").credit_missing());
    assert!(c("Bob", "").credit_missing(), "author alone is not enough");
    assert!(c("", "Model by Bob").credit_missing());
    assert!(!c("Bob", "Model by Bob").credit_missing());
    let used = UsedAsset { name: "Bar".into(), credits: c("Bob", ""), ..Default::default() };
    let props = vec![(PROP_PARTS.to_string(), serde_json::to_string(&vec![used]).unwrap())];
    let r = credits_from_props(&props);
    assert!(r.warnings.iter().any(|w| w.contains("\"Bar\" has no credit line")), "{:?}", r.warnings);
}
