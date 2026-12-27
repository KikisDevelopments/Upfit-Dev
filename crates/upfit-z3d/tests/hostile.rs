//! `.z3d` files that claim sizes, nest streams, or are damaged.

#[path = "../../upfit-limits/support/hostile.rs"]
mod hostile;

use hostile::{peak, rounds, smoke};
use std::path::Path;
use upfit_z3d::container::{zlib_compress, MAGIC, ZIP_CLASS};
use upfit_z3d::{project_to_scene, Project, Z3dFile};

const MIB: usize = 1 << 20;

/// Taken first by every test of this file. The counter behind [`peak`] sees the whole program, and what a test allocates
/// beside its measured calls would be counted in those of another. `peak` has a lock of its own, which cannot be taken
/// around a test that calls it.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ONE_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE_TEST.lock().unwrap_or_else(|e| e.into_inner())
}

fn chunk(tag: &[u8; 4], oid: u32, body: &[u8]) -> Vec<u8> {
    let mut b = tag.to_vec();
    b.extend(oid.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend((body.len() as u32).to_le_bytes());
    b.extend(body);
    b
}

fn sbst(size: u32, z: &[u8]) -> Vec<u8> {
    let mut b = (ZIP_CLASS.len() as u32).to_le_bytes().to_vec();
    b.extend(ZIP_CLASS);
    b.extend(size.to_le_bytes());
    b.extend(z);
    chunk(b"SBST", 0, &b)
}

fn file(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut b = MAGIC.to_vec();
    b.extend([1, 0, 3, 3, 0, 0, 0, 0]);
    chunks.iter().for_each(|c| b.extend(c));
    b
}

fn open(b: &[u8]) -> Result<(), String> {
    let z = Z3dFile::from_bytes(b, "x.z3d").map_err(|e| e.to_string())?;
    let _ = project_to_scene(&z, &Project::load(&z));
    let _ = z.to_bytes();
    Ok(())
}

#[test]
fn s8_stream_size_is_a_claim() {
    let _alone = alone();
    let z = zlib_compress(&[0; 100]).unwrap();
    for size in [u32::MAX, 1 << 30, 1 << 20] {
        let (r, mem) = peak(|| open(&file(&[sbst(size, &z)])));
        assert!(r.unwrap_err().contains("only"), "{size}");
        assert!(mem < MIB, "{size}: {mem}");
    }
}

/// Real streams of 300 MiB each: the fourth one goes over the limit for the whole file.
#[test]
fn s8_bombs_add_up() {
    let _alone = alone();
    // built under the same lock as the measured calls, so that it is not counted there
    let (one, _) = peak(|| {
        let body = vec![0u8; 300 * MIB];
        let raw = chunk(b"DATA", 1, &body);
        sbst(raw.len() as u32, &zlib_compress(&raw).unwrap())
    });
    let f = file(&[one.clone(), one.clone(), one.clone(), one]);
    assert!(f.len() < 2 * MIB);
    let e = peak(|| open(&f)).0.unwrap_err();
    assert!(e.contains("over its limit of 1024 MiB"), "{e}");
}

/// Streams inside streams: one is refused, so there is no depth to run out of.
#[test]
fn s7_nested_streams() {
    let _alone = alone();
    let mut inner = chunk(b"DATA", 1, &[]);
    for _ in 0..3 {
        inner = sbst(inner.len() as u32, &zlib_compress(&inner).unwrap());
    }
    assert!(open(&file(&[inner])).unwrap_err().contains("inside an SBST stream"));
}

/// S7: the scene tree of one layer, `depth` nodes deep.
#[test]
fn s7_scene_tree_depth() {
    let _alone = alone();
    let tree = |depth: u32| {
        let mut b = vec![];
        for v in [1u32, 0, 7, 0] {
            b.extend(v.to_le_bytes());
        }
        for i in 0..=depth {
            b.extend((100 + i).to_le_bytes());
            b.extend(((i < depth) as u32).to_le_bytes());
        }
        upfit_z3d::nodes::decode_scene(&b)
    };
    assert_eq!(tree(256).unwrap().len(), 1);
    for d in [257, 9_000, 200_000] {
        assert!(tree(d).unwrap_err().to_string().contains("too deep"), "{d}");
    }
}

/// A run-length property of a project node is text from a file.
#[test]
fn run_lists_do_not_expand_without_end() {
    let _alone = alone();
    let (r, mem) = peak(|| (upfit_z3d::to_scene::decode_runs("4000000000:1"), upfit_z3d::to_scene::decode_runs(&"16000000:1,".repeat(100))));
    assert_eq!(r, (None, None));
    assert!(mem < 200 * MIB, "{}", mem / MIB);
    assert_eq!(upfit_z3d::to_scene::decode_runs("2:a,1:0"), Some(vec![10, 10, 0]));
}

/// Damaged copies of a sample (read only, changed in memory): the container, and the objects
/// inside its stream.
#[test]
fn mutations() {
    let _alone = alone();
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/basevertex.z3d");
    let Ok(good) = std::fs::read(&p) else {
        eprintln!("SKIP: {} is not on this machine", p.display());
        return;
    };
    assert!(open(&good).is_ok());
    for cut in [0, 3, 11, 12, 20, good.len() / 2] {
        let _ = open(&good[..cut]);
    }
    smoke("z3d", &[("basevertex".into(), good.clone())], rounds(200), |b| b, |b| drop(open(b)));

    let z = Z3dFile::from_bytes(&good, "x").unwrap();
    let raw = z.chunks.iter().filter_map(|c| c.sbst.as_ref()).map(|s| s.inner_bytes().unwrap()).max_by_key(Vec::len).unwrap();
    // each object on its own, so that small ones are hit as often as the large meshes
    let mut objects: Vec<_> = z.object_chunks().map(|(at, c)| (at, c.clone())).filter(|(_, c)| c.body.len() >= 8).collect();
    objects.sort_by_key(|(_, c)| std::cmp::Reverse(c.body.len()));
    assert!(raw.len() > 1000 && objects.len() > 20);
    for (at, c) in objects.iter().take(300) {
        let seed = [(format!("{:?} {}", at, c.body.len()), c.body.clone())];
        for (k, body) in changed(&seed[0].1, 12).into_iter().enumerate() {
            let mut zz = z.clone();
            zz.chunk_mut(*at).body = body;
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if zz.reindex().is_ok() {
                    let _ = project_to_scene(&zz, &Project::load(&zz));
                }
            }));
            assert!(r.is_ok(), "{} #{k}", seed[0].0);
        }
    }
}

fn changed(b: &[u8], n: u64) -> Vec<Vec<u8>> {
    (0..n * rounds(1) as u64).map(|k| hostile::mutate(b, &mut hostile::Rng::new(k + 1))).collect()
}
