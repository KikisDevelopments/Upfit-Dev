//! Vertex paint persistence: colour deltas, colour-set creation and light-ID node
//! properties are journaled ops (compact deltas, not buffers), replay after a crash, survive
//! save/reopen, undo through the persisted stack, and old projects/journals still load.

mod common;
use common::*;
use upfit_project::ops::VcolDeltaDoc;
use upfit_project::*;
use upfit_scene::edit::SceneEdit;
use upfit_scene::vcol::VcolDelta;

fn big_mesh(n: usize) -> upfit_scene::Mesh {
    let mut m = quad_mesh("big", 0, 4.0, true);
    m.positions = (0..n).map(|i| [i as f32 * 0.01, 0.0, 0.0]).collect();
    m.normals = None;
    m.tangents = None;
    m.uvs = vec![];
    m.colors = vec![vec![[255, 255, 255, 255]; n]];
    m
}

#[test]
fn vertex_paint_persists_replays_and_undoes() {
    let dir = tmp("vcol.upfit");
    let mut scene = synthetic("v");
    scene.meshes.push(big_mesh(20_000));
    let big = scene.meshes.len() - 1;
    let mut n = upfit_scene::Node::new("big_node", upfit_scene::NodeKind::Mesh);
    n.mesh = Some(big);
    let root = scene.roots[0];
    scene.add_node(n, Some(root));
    let mut p = Project::create(&dir, scene).unwrap();
    let original = canonical(&p);
    let journal = dir.join("history").join("journal.log");
    let j0 = std::fs::metadata(&journal).map(|m| m.len()).unwrap_or(0);

    // 1. a stroke on the big mesh: 3 vertices, G channel (deformation) to 12
    let c = &p.scene().meshes[big].colors[0];
    let d = VcolDelta::between(c, [(10, [255, 12, 255, 255]), (11, [255, 12, 255, 255]), (19_999, [255, 12, 255, 255])]);
    let e = SceneEdit::SetVertexColors { mesh: big, set: 0, delta: d };
    let op = p.op_from_scene_edit(&e);
    p.execute(op).unwrap();
    let j1 = std::fs::metadata(&journal).unwrap().len();
    assert!(j1 - j0 < 600, "journal line must be a compact delta, grew {} bytes", j1 - j0);

    // 2. paint light ID 3 into the alpha of the glass mesh, which has no colour set yet, and record
    //    the per-vertex ID property on its node (as the app does for ID shaders)
    let glass_node = p.scene().nodes.iter().position(|n| n.name == "windscreen").unwrap();
    let nverts = p.scene().meshes[1].positions.len();
    assert!(p.scene().meshes[1].colors.is_empty());
    let fill = [255u8; 4];
    let d = VcolDelta::between(&vec![fill; nverts], (0..nverts as u32).map(|v| (v, [255, 255, 255, 3])));
    let e = SceneEdit::Batch {
        label: "Fill alpha 3".into(),
        edits: vec![
            SceneEdit::AddColorSet { mesh: 1, set: 0, fill },
            SceneEdit::SetVertexColors { mesh: 1, set: 0, delta: d },
            SceneEdit::SetNodeProp { node: glass_node, key: "upfit.vertex_ids".into(), from: None, to: Some(format!("{nverts}:3")) },
        ],
    };
    let op = p.op_from_scene_edit(&e);
    p.execute(op).unwrap();
    let after = canonical(&p);
    assert_ne!(after, original);
    // a stale delta is refused (precondition), the scene is unchanged
    let stale = Op::SetVertexColors { mesh: big, set: 0, delta: VcolDeltaDoc::from_delta(&VcolDelta { verts: vec![5], from: vec![[0, 0, 0, 0]], to: vec![[1, 1, 1, 1]] }) };
    assert!(p.execute(stale).is_err());
    assert!(p.execute(Op::RemoveColorSet { mesh: 1, set: 0, fill }).is_err(), "painted set cannot be removed");
    assert_eq!(canonical(&p), after);
    std::mem::forget(p); // crash without saving

    // journal replay restores both strokes and the undo stack
    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 2, "{rep:?}");
    assert_eq!(canonical(&q), after);
    assert_eq!(q.scene().meshes[big].colors[0][11], [255, 12, 255, 255]);
    assert_eq!(q.scene().meshes[1].colors[0][0], [255, 255, 255, 3]);
    let gn = q.scene().nodes.iter().position(|n| n.name == "windscreen").unwrap();
    assert!(q.scene().nodes[gn].props.iter().any(|(k, v)| k == "upfit.vertex_ids" && v == &format!("{nverts}:3")));

    // save + clean reopen: colours are in the mesh blobs now, nothing to replay
    q.save().unwrap();
    drop(q);
    let (mut q, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.replayed, 0);
    assert_eq!(canonical(&q), after);
    // undo after reopen: both steps, back to the original (colour set removed again)
    assert_eq!(q.undo_label().as_deref(), Some("Fill alpha 3"));
    assert!(q.undo().unwrap());
    assert!(q.scene().meshes[1].colors.is_empty());
    assert!(q.undo().unwrap());
    assert_eq!(canonical(&q), original);
    assert!(q.redo().unwrap());
    assert_eq!(q.scene().meshes[big].colors[0][19_999], [255, 12, 255, 255]);
    // and the undo itself is journaled: crash now, reopen, same state
    let mid = canonical(&q);
    std::mem::forget(q);
    let (q, _) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(canonical(&q), mid);
}

#[test]
fn old_journals_and_new_op_shapes() {
    // ops written in older versions still parse; the new ops have a stable, compact JSON shape
    let old = r##"{"op":"rename","node":3,"from":"a","to":"b"}"##;
    let _: Op = serde_json::from_str(old).unwrap();
    let d = VcolDelta { verts: vec![0, 1, 2, 9], from: vec![[255; 4]; 4], to: vec![[255, 255, 255, 0]; 4] };
    let op = Op::SetVertexColors { mesh: 4, set: 0, delta: VcolDeltaDoc::from_delta(&d) };
    let s = serde_json::to_string(&op).unwrap();
    assert_eq!(s, r##"{"op":"set_vertex_colors","mesh":4,"set":0,"delta":{"n":4,"verts":"0-2,9","from":"4*ffffffff","to":"4*ffffff00"}}"##);
    let back: Op = serde_json::from_str(&s).unwrap();
    assert_eq!(back, op);
    match back.invert() {
        Op::SetVertexColors { delta, .. } => assert_eq!(delta.to_delta().unwrap(), d.invert()),
        _ => unreachable!(),
    }
    // a corrupt delta is an error, not a panic
    let bad = Op::SetVertexColors { mesh: 0, set: 0, delta: VcolDeltaDoc { n: 2, verts: "0".into(), from: "1*ffffffff".into(), to: "1*00000000".into() } };
    let dir = tmp("vcol_bad.upfit");
    let mut p = Project::create(&dir, synthetic("b")).unwrap();
    assert!(p.execute(bad).is_err());
}
