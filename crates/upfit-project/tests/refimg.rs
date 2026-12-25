//! Reference images through a real project: image blobs in the store, journaled
//! add / set / remove, save / reopen, undo / redo, crash replay.

mod common;

use upfit_project::{OpenOptions, Project};
use upfit_scene::refimg::{self, Depth, Placement, ReferenceImage, ReferenceImages, ViewKind};

fn png_bytes() -> Vec<u8> {
    // smallest valid-looking PNG header + payload is enough for the store (it does not decode)
    let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
    b.extend_from_slice(b"fake image payload for the store");
    b
}

#[test]
fn reference_images_survive_save_reopen_undo_redo() {
    let dir = common::tmp("refimg");
    let root = dir.join("p.upfit");
    let mut p = Project::create(&root, common::synthetic("refimg")).unwrap();
    let empty = serde_json::to_string(p.scene()).unwrap();
    let blob = p.put_image_blob(&png_bytes()).unwrap();
    assert!(p.has_image_blob(&blob));
    assert_eq!(p.image_blob(&blob).unwrap(), png_bytes());
    assert_eq!(p.put_image_blob(&png_bytes()).unwrap(), blob, "content-addressed");
    let img = ReferenceImage { name: "side blueprint".into(), blob: blob.clone(), width: 2000, height: 800, placement: Placement::View(ViewKind::Left), ..Default::default() };
    let (e, id) = refimg::add_edit(p.scene(), img).unwrap();
    p.execute_scene_edit(&e).unwrap();
    let added = serde_json::to_string(p.scene()).unwrap();
    let e = refimg::set_edit(p.scene(), id, |i| {
        i.opacity = 0.3;
        i.depth = Depth::InFront;
        i.offset = [0.1, 0.2];
    })
    .unwrap()
    .unwrap();
    p.execute_scene_edit(&e).unwrap();
    // calibrate: two points 600 px apart are 2.7 m
    let cur = ReferenceImages::from_scene(p.scene()).unwrap().get(id).unwrap().clone();
    let (a, b) = (cur.pixel_to_view([100.0, 400.0]), cur.pixel_to_view([700.0, 400.0]));
    let cal = refimg::calibrate(&cur, a, b, 2.7).unwrap();
    let e = refimg::set_edit(p.scene(), id, |i| *i = cal.clone()).unwrap().unwrap();
    p.execute_scene_edit(&e).unwrap();
    let calibrated = serde_json::to_string(p.scene()).unwrap();
    p.save().unwrap();
    drop(p);
    // reopen: same document, image readable
    let (mut p, _) = Project::open_with(&root, OpenOptions::default()).unwrap();
    assert_eq!(serde_json::to_string(p.scene()).unwrap(), calibrated);
    let l = ReferenceImages::from_scene(p.scene()).unwrap();
    assert_eq!(l.in_view(ViewKind::Left).len(), 1);
    assert!((l.get(id).unwrap().scale - 2.7 / 600.0).abs() < 1e-6);
    assert_eq!(p.image_blob(&l.get(id).unwrap().blob).unwrap(), png_bytes());
    // undo x3 -> empty, redo x1 -> added
    p.undo().unwrap();
    p.undo().unwrap();
    assert_eq!(serde_json::to_string(p.scene()).unwrap(), added);
    p.undo().unwrap();
    assert_eq!(serde_json::to_string(p.scene()).unwrap(), empty);
    p.redo().unwrap();
    assert_eq!(serde_json::to_string(p.scene()).unwrap(), added);
    // unsaved edits replay from the journal after a crash (no save before drop)
    let e = refimg::remove_edit(p.scene(), id).unwrap();
    p.execute_scene_edit(&e).unwrap();
    let removed = serde_json::to_string(p.scene()).unwrap();
    drop(p);
    let (p, rep) = Project::open_with(&root, OpenOptions::default()).unwrap();
    assert!(rep.replayed > 0);
    assert_eq!(serde_json::to_string(p.scene()).unwrap(), removed);
    assert!(ReferenceImages::from_scene(p.scene()).unwrap().images.is_empty());
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}
