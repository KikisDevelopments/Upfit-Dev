//! Project files that claim sizes or nest without end.

#[path = "../../upfit-limits/support/hostile.rs"]
mod hostile;

use hostile::{peak, rounds, smoke};
use upfit_project::blob::{decode_payload, encode_payload, pack, unpack, MeshCodec};
use upfit_project::doc::SceneDoc;
use upfit_project::{NodeId, Project};
use upfit_scene::{Mesh, Node, NodeKind, Scene};

const MIB: usize = 1 << 20;
const CODECS: [MeshCodec; 3] = [MeshCodec::None, MeshCodec::Lz4, MeshCodec::Zstd { level: 3 }];

fn mesh() -> Mesh {
    Mesh { positions: (0..60).map(|i| [i as f32, 0.5, -1.0]).collect(), uvs: vec![vec![[0.0, 1.0]; 60]], indices: (0..60).collect(), ..Default::default() }
}

#[test]
fn s8_blob_length_is_a_claim() {
    let payload = encode_payload(&mesh());
    for c in CODECS {
        let good = pack(&payload, c);
        assert_eq!(unpack(&good).unwrap(), payload);
        for claim in [0u64, 1, payload.len() as u64 - 1, payload.len() as u64 + 1, 1 << 29, 1 << 32, u64::MAX] {
            let mut b = good.clone();
            b[8..16].copy_from_slice(&claim.to_le_bytes());
            let (r, mem) = peak(|| unpack(&b));
            assert!(r.is_err(), "{c:?} {claim}");
            assert!(mem < 4 * MIB, "{c:?} {claim}: {} MiB", mem / MIB);
        }
    }
}

/// 600 MiB of zeros in a few hundred bytes: refused by the declared size, and a stream that
/// declares less stops there.
#[test]
fn s8_blob_bomb() {
    // built under the same lock as the measured calls, so that it is not counted there
    let (mut b, _) = peak(|| pack(&vec![0u8; 600 * MIB], MeshCodec::Zstd { level: 1 }));
    let (r, mem) = peak(|| unpack(&b));
    assert!(r.unwrap_err().contains("over the size limit of 512 MiB"));
    assert!(mem < MIB);
    b[8..16].copy_from_slice(&1000u64.to_le_bytes());
    let (r, mem) = peak(|| unpack(&b));
    assert!(r.unwrap_err().contains("header says 1000"));
    assert!(mem < 16 * MIB, "{} MiB", mem / MIB);
}

#[test]
fn mutations_of_blobs() {
    let payload = encode_payload(&mesh());
    let seeds: Vec<_> = CODECS.iter().map(|c| (format!("{c:?}"), pack(&payload, *c))).collect();
    smoke("blob", &seeds, rounds(1000), |b| b, |b| drop(unpack(b).and_then(|p| decode_payload(&p))));
    smoke("payload", &[("mesh".into(), payload)], rounds(1000), |b| b, |b| drop(decode_payload(b)));
}

/// S7: a project whose nodes nest deeper than the limit does not open, and says why. One at the
/// limit saves and opens.
///
/// Its projects take more than 50 MiB, and the counter behind [`peak`] sees the whole program: run
/// beside `s8_blob_bomb` without the lock, they are counted there. So it runs under the same lock.
#[test]
fn s7_scene_depth() {
    peak(scene_depth);
}

fn scene_depth() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("project112_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = Scene::default();
    let mut parent = None;
    for i in 0..1025 {
        parent = Some(s.add_node(Node::new(format!("n{i}"), NodeKind::Group), parent));
    }
    Project::create(&dir, s).unwrap().save().unwrap();
    Project::open(&dir).unwrap();
    let f = dir.join("scene.json");
    let doc: SceneDoc = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    for more in [1, 60_000] {
        let mut d = doc.clone();
        for _ in 0..more {
            let mut n = d.nodes.last().unwrap().clone();
            n.parent = Some(n.id);
            n.id = NodeId(d.next_node_id);
            d.next_node_id += 1;
            d.nodes.last_mut().unwrap().children = vec![n.id];
            d.nodes.push(n);
        }
        std::fs::write(&f, serde_json::to_vec(&d).unwrap()).unwrap();
        let e = Project::open(&dir).err().expect("too deep").to_string();
        assert!(e.contains("nested deeper than the limit of 1024"), "{more}: {e}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
