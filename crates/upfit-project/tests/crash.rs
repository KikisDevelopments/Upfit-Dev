//! Crash simulation: kill the save at every step via the fault injector
//! and prove the project still opens (strictly) at the previous or the new
//! consistent state, never a mix. Plus corruption detection.

mod common;
use common::*;
use glam::{Mat4, Vec3};
use upfit_project::*;

/// State A (saved), then B = unjournaled data edits (new mesh, new texture,
/// changed geometry, changed material) + one journaled rename.
fn make_b(p: &mut Project) {
    {
        let s = p.scene_mut();
        s.meshes.push(quad_mesh("new_mesh", 1, 7.0, true));
        s.textures.push(upfit_scene::Texture {
            name: "new_tex".into(),
            dds: Some(fake_dds(42, 7000)),
            width: 8,
            height: 8,
            mip_levels: 1,
            format: "DXT1".into(),
            dictionary: "d.ytd".into(),
            source_id: None,
        });
        s.meshes[0].positions[0][1] = 123.0;
        s.materials[0].params.push(("newParam".into(), "1".into()));
        let mut n = upfit_scene::Node::new("new_node", upfit_scene::NodeKind::Mesh);
        n.mesh = Some(3);
        let root = s.roots[0];
        s.add_node(n, Some(root));
    }
    let id = p.node_id(2).unwrap();
    p.rename(id, "chassis_renamed").unwrap();
}

#[test]
fn crash_at_every_save_step_leaves_a_consistent_project() {
    // reference states
    let dir = tmp("crash_ref.upfit");
    let mut p = Project::create(&dir, synthetic("crash")).unwrap();
    let state_a = p.scene().clone();
    make_b(&mut p);
    let state_b = p.scene().clone();
    // A + only the journaled part of B (what replay recovers before commit)
    let mut a_plus = state_a.clone();
    a_plus.nodes[2].name = "chassis_renamed".into();

    // count steps with a recorder
    let rec = FaultInjector::recorder();
    p.set_fault_injector(rec.clone());
    p.save().unwrap();
    let steps = rec.steps();
    let commit = steps.iter().position(|s| s == "rename:scene.json").expect("commit step");
    eprintln!("save has {} fault points, commit = #{commit}:\n  {}", steps.len(), steps.join("\n  "));
    assert!(steps.len() >= 15, "expected blob/manifest/scene/snapshot/journal steps");
    drop(p);

    let mut pre = 0;
    let mut post = 0;
    #[allow(clippy::needless_range_loop)]
    for k in 0..steps.len() {
        let dir = tmp(&format!("crash_{k}.upfit"));
        let mut p = Project::create(&dir, synthetic("crash")).unwrap();
        make_b(&mut p);
        let f = FaultInjector::fail_at(k);
        p.set_fault_injector(f.clone());
        let r = p.save();
        assert!(f.fired(), "step {k} fired");
        if k <= commit {
            assert!(matches!(r, Err(Error::InjectedFault { .. })), "step {k}: save must report the crash, got {r:?}");
        }
        std::mem::forget(p); // a killed process runs no destructors

        // 1) default open (replay on): journaled edits made after the last good
        //    save come back
        let (q, _) = Project::open_with(&dir, OpenOptions::default())
            .unwrap_or_else(|e| panic!("step {k} ({}): project does not open: {e}", steps[k]));
        if k <= commit {
            assert_same(&a_plus, q.scene(), &format!("replay after crash at #{k}"));
        } else {
            assert_same(&state_b, q.scene(), &format!("replay after crash at #{k}"));
        }
        drop(q);
        // 2) the committed state, strictly verified, without journal replay
        let (q, rep) = Project::open_with(&dir, OpenOptions { replay_journal: false, ..Default::default() })
            .unwrap_or_else(|e| panic!("step {k} ({}): project does not open: {e}", steps[k]));
        assert!(rep.integrity.is_ok());
        if k <= commit {
            assert_same(&state_a, q.scene(), &format!("crash before commit at #{k} {}", steps[k]));
            pre += 1;
        } else {
            assert_same(&state_b, q.scene(), &format!("crash after commit at #{k} {}", steps[k]));
            post += 1;
        }
        drop(q);
        // no temp debris survives an open
        for sub in ["", "meshes", "textures", "history"] {
            let d = dir.join(sub);
            if let Ok(rd) = std::fs::read_dir(&d) {
                for e in rd.flatten() {
                    assert!(!e.file_name().to_string_lossy().contains(".tmp-"), "step {k}: leftover {:?}", e.path());
                }
            }
        }
        // 3) the next save works and verifies
        let mut q = Project::open(&dir).unwrap();
        q.save().unwrap();
        drop(q);
        assert!(Project::verify(&dir).unwrap().is_ok());
    }
    eprintln!("crash simulation: {pre} pre-commit + {post} post-commit fault points, all consistent");
}

#[test]
fn torn_temp_file_and_debris_are_ignored() {
    let dir = tmp("crash_debris.upfit");
    let p = Project::create(&dir, synthetic("d")).unwrap();
    let a = p.scene().clone();
    drop(p);
    // debris a crash could leave: torn temp files next to every file
    std::fs::write(dir.join(".scene.json.tmp-999-1"), b"{\"format\": \"upfit-sc").unwrap();
    std::fs::write(dir.join("meshes/.deadbeef.bin.tmp-999-2"), b"UPMB\x01").unwrap();
    let (p, rep) = Project::open_with(&dir, OpenOptions::default()).unwrap();
    assert_eq!(rep.temp_files_removed, 2);
    assert_same(&a, p.scene(), "after debris");
}

#[test]
fn corrupt_and_missing_blobs_are_reported_precisely() {
    let dir = tmp("corrupt.upfit");
    let p = Project::create(&dir, synthetic("c")).unwrap();
    let a = p.scene().clone();
    drop(p);
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("scene.json")).unwrap()).unwrap();
    let mesh1 = doc["meshes"][1]["blob"].as_str().unwrap().to_string();
    let tex0 = doc["textures"][0]["blob"].as_str().unwrap().to_string();
    // delete a mesh blob (keep a copy), flip one byte of a texture
    let mpath = dir.join(format!("meshes/{mesh1}.bin"));
    let mcopy = std::fs::read(&mpath).unwrap();
    std::fs::remove_file(&mpath).unwrap();
    let tpath = dir.join(format!("textures/{tex0}.dds"));
    let mut t = std::fs::read(&tpath).unwrap();
    let tgood = t.clone();
    t[100] ^= 1;
    std::fs::write(&tpath, &t).unwrap();

    let err = match Project::open(&dir) {
        Err(e) => e,
        Ok(_) => panic!("corruption must be detected"),
    };
    let Error::Integrity(rep) = &err else { panic!("{err}") };
    eprintln!("{err}");
    assert_eq!(rep.problems.len(), 2);
    let m = rep.problems.iter().find(|p| p.kind == BlobKind::Mesh).unwrap();
    assert_eq!((m.index, m.name.as_str(), m.problem.clone()), (1, "glass_mesh", BlobProblemKind::Missing));
    let tx = rep.problems.iter().find(|p| p.kind == BlobKind::Texture).unwrap();
    assert_eq!(tx.index, 0);
    assert!(matches!(tx.problem, BlobProblemKind::HashMismatch { .. }));
    assert!(err.to_string().contains("glass_mesh") && err.to_string().contains(&mesh1));

    // best effort: everything else loads
    let (mut p, rep) = Project::open_with(&dir, OpenOptions::best_effort()).unwrap();
    assert_eq!(rep.integrity.problems.len(), 2);
    assert!(p.scene().meshes[1].positions.is_empty());
    assert!(p.scene().textures[0].dds.is_none());
    assert_eq!(p.scene().meshes[0].positions, a.meshes[0].positions);
    assert_eq!(p.scene().nodes.len(), a.nodes.len());
    // saving a best-effort project keeps the references (no silent data loss)
    let id = p.node_id(1).unwrap();
    p.rename(id, "renamed").unwrap();
    p.save().unwrap();
    drop(p);
    let txt = std::fs::read_to_string(dir.join("scene.json")).unwrap();
    assert!(txt.contains(&mesh1) && txt.contains(&tex0));
    // restore the files (e.g. from git / a backup) -> strict open works again
    std::fs::write(&mpath, &mcopy).unwrap();
    std::fs::write(&tpath, &tgood).unwrap();
    let p = Project::open(&dir).unwrap();
    let mut want = a.clone();
    want.nodes[1].name = "renamed".into();
    assert_same(&want, p.scene(), "after restoring blobs");
}

#[test]
fn truncated_mesh_blob_is_corrupt_not_a_crash() {
    let dir = tmp("trunc.upfit");
    drop(Project::create(&dir, synthetic("t")).unwrap());
    let f = std::fs::read_dir(dir.join("meshes")).unwrap().next().unwrap().unwrap().path();
    let b = std::fs::read(&f).unwrap();
    std::fs::write(&f, &b[..b.len() / 2]).unwrap();
    match Project::open(&dir) {
        Err(Error::Integrity(r)) => assert!(matches!(r.problems[0].problem, BlobProblemKind::Corrupt(_)), "{r}"),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("truncation must be detected"),
    }
}

#[test]
fn unreadable_scene_json_points_to_recovery() {
    let dir = tmp("badscene.upfit");
    let mut p = Project::create(&dir, synthetic("b")).unwrap();
    p.set_transform(p.node_id(1).unwrap(), Mat4::from_translation(Vec3::X)).unwrap();
    p.save().unwrap();
    let want = p.scene().clone();
    drop(p);
    std::fs::write(dir.join("scene.json"), b"{\"format\": \"upfit-scene\", \"format_ver").unwrap();
    let e = Project::open(&dir).err().expect("must fail");
    assert!(e.to_string().contains("\"history\" folder"), "{e}");
    let snaps = Project::snapshots(&dir);
    assert!(snaps.len() >= 2 && snaps.iter().all(|s| s.error.is_none()));
    let (mut p, _) = Project::recover(&dir, &snaps[0].name, OpenOptions::default()).unwrap();
    assert_same(&want, p.scene(), "recovered newest save snapshot");
    assert!(p.is_dirty());
    p.save().unwrap();
    drop(p);
    assert_same(&want, Project::open(&dir).unwrap().scene(), "after re-save");
}

#[test]
fn newer_format_is_refused_clearly() {
    let dir = tmp("newer.upfit");
    drop(Project::create(&dir, synthetic("n")).unwrap());
    let path = dir.join("scene.json");
    let txt = std::fs::read_to_string(&path).unwrap().replacen("\"format_version\": 1", "\"format_version\": 99", 1);
    std::fs::write(&path, txt).unwrap();
    assert!(matches!(Project::open(&dir), Err(Error::TooNew { found: 99, .. })));
}

#[test]
fn invalid_scene_is_never_saved() {
    let dir = tmp("invalid.upfit");
    let mut p = Project::create(&dir, synthetic("i")).unwrap();
    let before = std::fs::read(dir.join("scene.json")).unwrap();
    p.scene_mut().nodes[3].mesh = Some(999); // dangling mesh index
    let e = p.save().unwrap_err();
    assert!(e.to_string().contains("mesh index 999"), "{e}");
    assert_eq!(std::fs::read(dir.join("scene.json")).unwrap(), before, "scene.json untouched");
}
