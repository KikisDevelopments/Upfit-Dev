//! Malformed game resources. Every input is built here from
//! a tracked fixture; each must give an ordinary error and little memory, never a panic or hang.

#[path = "../../upfit-limits/support/hostile.rs"]
mod hostile;

use hostile::{mutate, peak, rounds, smoke, Rng};
use upfit_rage::validate::{validate_package, validate_yft, Severity, YftKind};
use upfit_rage::{lock, Error, PageFlags, Resource, Rsc7Header, Ybn, Ydr, Yft, Ytd, ROOT};

const MIB: usize = 1 << 20;

/// Taken first by every test of this file. The counter behind [`peak`] sees the whole program, and what a test allocates
/// beside its measured calls would be counted in those of another. `peak` has a lock of its own, which cannot be taken
/// around a test that calls it.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ONE_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE_TEST.lock().unwrap_or_else(|e| e.into_inner())
}

/// A cube with a chassis, exported by Upfit itself: geometry, bones and collision.
fn car_file(n: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/box_car/{n}.yft", env!("CARGO_MANIFEST_DIR"))).unwrap()
}
fn car() -> Resource {
    Resource::from_bytes(&car_file("poccar")).unwrap()
}
fn put(res: &mut Resource, addr: u64, v: &[u8]) {
    let o = (addr & 0x0FFF_FFFF) as usize;
    let seg = if addr >= 0x6000_0000 { &mut res.graphics } else { &mut res.system };
    seg[o..o + v.len()].copy_from_slice(v);
}
fn empty(system: Vec<u8>, version: u32) -> Resource {
    let f = PageFlags::for_size(system.len() as u64, version >> 4).unwrap();
    let mut system = system;
    system.resize(f.size() as usize, 0);
    Resource { header: Rsc7Header { magic: 0x3743_5352, version, system_flags: f, graphics_flags: PageFlags(0) }, system, graphics: vec![] }
}

/// S8: a 30-byte file whose page flags ask for gigabytes.
#[test]
fn s8_page_flags_are_checked_before_allocating() {
    let _alone = alone();
    let mut b = Rsc7Header { magic: 0x3743_5352, version: 162, system_flags: PageFlags(0x0FFF_FFFF), graphics_flags: PageFlags(0x0FFF_FFFF) }.to_bytes().to_vec();
    b.extend([3, 0]);
    let (r, mem) = peak(|| Resource::from_bytes(&b));
    assert!(matches!(r, Err(Error::Limit(_))), "{r:?}");
    assert!(mem < MIB, "{mem}");
    // the same through every reader and the validator
    assert!(Yft::read(&b).is_err() && Ytd::read(&b).is_err() && Ydr::read(&b).is_err() && Ybn::read(&b).is_err());
    let rep = validate_package(&[("car.yft".into(), b.clone()), ("car.ytd".into(), b)]);
    assert!(rep.iter().all(|r| r.findings[0].rule == "parse"), "{rep:?}");
}

/// S8: a real compressed bomb is stopped by the size limit, not by memory.
#[test]
fn s8_bomb_over_the_total_is_refused() {
    let _alone = alone();
    let one_gib = PageFlags::for_size(1 << 30, 0).unwrap();
    let mut b = Rsc7Header { magic: 0x3743_5352, version: 13, system_flags: one_gib, graphics_flags: PageFlags(0) }.to_bytes().to_vec();
    b.resize(20 * MIB, 0);
    let (r, mem) = peak(|| Resource::from_bytes(&b));
    let e = r.unwrap_err().to_string();
    assert!(e.contains("limit of 512 MiB"), "{e}");
    assert!(mem < MIB, "{mem}");
}

/// S15: a vertex index past the vertex buffer.
#[test]
fn s15_vertex_index_out_of_range_is_a_finding() {
    let _alone = alone();
    let mut res = car();
    let y = Yft::from_resource(res.clone()).unwrap();
    let g = &y.drawable().unwrap().lod_models(0)[0].geometries[0];
    let ib = g.index_buffer.as_ref().unwrap();
    assert!(g.vertex_buffer.as_ref().unwrap().read_attribute(3).is_some(), "the rule needs normals");
    put(&mut res, ib.indices_ptr, &65535u16.to_le_bytes());
    let y = Yft::from_resource(res).unwrap();
    let f = validate_yft(&y, YftKind::Base);
    assert!(f.iter().any(|f| f.severity == Severity::Error && f.message.contains("index out of range")), "{f:?}");
}

/// S15 class: other numbers the reader and the rules used as an index or a shift.
#[test]
fn s15_other_file_values_do_not_panic() {
    let _alone = alone();
    let y = Yft::from_resource(car()).unwrap();
    let vb = y.drawable().unwrap().lod_models(0)[0].geometries[0].vertex_buffer.clone().unwrap();
    // stride smaller than the declared layout
    let mut res = car();
    put(&mut res, vb.addr + 8, &4u16.to_le_bytes());
    let y2 = Yft::from_resource(res).unwrap();
    assert!(y2.drawable().unwrap().lod_models(0)[0].geometries[0].vertex_buffer.as_ref().unwrap().read_attribute(3).is_none());
    validate_yft(&y2, YftKind::Base);
    // stride 0 with four billion vertices
    let mut res = car();
    put(&mut res, vb.addr + 8, &0u16.to_le_bytes());
    put(&mut res, vb.addr + 0x18, &u32::MAX.to_le_bytes());
    let (r, mem) = peak(|| Yft::from_resource(res));
    assert!(r.is_err() && mem < 8 * MIB, "{mem}");
    // physics group names without groups
    if let Some(l) = y.fragment.physics.as_ref().and_then(|p| p.lods[0].as_ref()) {
        let mut res = car();
        put(&mut res, l.addr + 0xC8, &0u64.to_le_bytes());
        let _ = Yft::from_resource(res).map(|y| validate_yft(&y, YftKind::Base));
    }
    // bone pointer below the segment
    let sk = y.drawable().unwrap().skeleton.as_ref().unwrap().addr;
    let mut res = car();
    put(&mut res, sk + 0x20, &8u64.to_le_bytes());
    assert!(Yft::from_resource(res).is_err());
}

fn composite(self_children: u16) -> Vec<u8> {
    let mut b = vec![0u8; 0x100 + 8 * self_children as usize];
    b[0x10] = 10;
    b[0x70..0x78].copy_from_slice(&(ROOT + 0x100).to_le_bytes());
    b[0xA0..0xA2].copy_from_slice(&self_children.to_le_bytes());
    for i in 0..self_children as usize {
        b[0x100 + 8 * i..0x108 + 8 * i].copy_from_slice(&ROOT.to_le_bytes());
    }
    b
}

/// Self-referencing offsets: one child gives a depth error; many children per level would be
/// 1000^16 reads without the read budget.
#[test]
fn cyclic_bounds_are_an_error() {
    let _alone = alone();
    let e = Ybn::from_resource(empty(composite(1), 43)).unwrap_err().to_string();
    assert!(e.contains("limit of 16"), "{e}");
    let t = std::time::Instant::now();
    // the cycle starts one level above the deepest, so breadth and not depth is what counts
    let mut b = composite(1000);
    b.extend_from_slice(&[0; 0x100]);
    let (r, mem) = peak(|| Ybn::from_resource(empty(b, 43)));
    assert!(matches!(r, Err(Error::Limit(_))), "{r:?}");
    assert!(t.elapsed().as_secs() < 5 && mem < 600 * MIB, "{:?} {mem}", t.elapsed());
}

/// Breadth without depth: 16 levels of composites whose children all name the next level.
#[test]
fn shared_bounds_do_not_multiply() {
    let _alone = alone();
    let (levels, n) = (15usize, 60usize);
    let step = 0x100 + 8 * n;
    let mut b = vec![0u8; step * levels + 0x70];
    for l in 0..levels {
        let o = l * step;
        b[o + 0x10] = 10;
        b[o + 0x70..o + 0x78].copy_from_slice(&(ROOT + (o + 0x100) as u64).to_le_bytes());
        b[o + 0xA0..o + 0xA2].copy_from_slice(&(n as u16).to_le_bytes());
        for i in 0..n {
            b[o + 0x100 + 8 * i..o + 0x108 + 8 * i].copy_from_slice(&(ROOT + (o + step) as u64).to_le_bytes());
        }
    }
    let t = std::time::Instant::now();
    let r = Ybn::from_resource(empty(b, 43));
    assert!(matches!(r, Err(Error::Limit(_))), "{:?}", r.err());
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
}

#[test]
fn cyclic_bone_tags_are_an_error() {
    let _alone = alone();
    let y = Yft::from_resource(car()).unwrap();
    let sk = y.drawable().unwrap().skeleton.as_ref().unwrap();
    let e = sk.bone_tag_buckets.iter().flatten().next().expect("a bone tag").addr;
    let mut res = car();
    put(&mut res, e + 8, &e.to_le_bytes());
    let err = Yft::from_resource(res).unwrap_err().to_string();
    assert!(err.contains("cyclic"), "{err}");
}

/// A file full of lock record headers must not make the lock search quadratic.
#[test]
fn lock_search_is_linear() {
    let _alone = alone();
    let mut one = lock::upfit_record(&lock::LockInfo::default())[..16].to_vec();
    one[8..10].copy_from_slice(&[0, 1]);
    let d = one.repeat(MIB / 2);
    let t = std::time::Instant::now();
    let _ = (upfit_lockmark::detect_segments(&d, &[]), lock::find_upfit(&d));
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
}

fn seeds() -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = ["poccar", "poccar_hi"].iter().map(|n| (n.to_string(), car_file(n))).collect();
    if let Some(d) = samples::repo_file("crates/upfit-rage/tests/fixtures/zmod_lock") {
        let zm = ["capsule_unlocked_1", "cone_unlocked_1", "cone_locked_2", "test_unlocked_1", "test_locked_3"];
        v.extend(zm.iter().map(|n| (n.to_string(), std::fs::read(d.join(format!("{n}.yft"))).unwrap())));
    }
    v
}

/// Everything a parsed `.yft` goes through when it is opened, checked or written.
fn use_yft(y: &Yft) {
    for k in [YftKind::Base, YftKind::Hi] {
        validate_yft(y, k);
    }
    let _ = y.coverage();
    let _ = y.write_preserving_resource();
    let _ = y.write_resource();
    if let Some(d) = y.drawable() {
        for l in 0..4 {
            for g in d.lod_models(l).iter().flat_map(|m| &m.geometries) {
                for s in 0..16 {
                    let _ = g.vertex_buffer.as_ref().map(|v| (v.read_attribute(s), v.read_bytes4(s)));
                }
            }
        }
    }
}

#[test]
fn mutations_container() {
    let _alone = alone();
    smoke("rsc7", &seeds(), rounds(400), |b| b, |b| {
        let _ = Yft::read(b).map(|y| use_yft(&y));
        let _ = Ytd::read(b);
        let _ = Resource::from_bytes(b).map(|r| (upfit_lockmark::detect_segments(&r.system, &r.graphics), lock::find_upfit(&r.system)));
    });
}

/// Mutations of the inflated bytes: these get past the deflate checksum-free container and into
/// the struct readers and rules.
#[test]
fn mutations_inflated() {
    let _alone = alone();
    for (name, file) in seeds() {
        let h = Rsc7Header::parse(&file).unwrap();
        let raw = Resource::from_bytes(&file).unwrap().decompressed();
        let size = raw.len();
        let seed = [(name, raw)];
        let grow = move |mut b: Vec<u8>| {
            b.resize(size, 0);
            b
        };
        smoke("yft structs", &seed, rounds(1500), grow, |b| {
            let res = || Resource::from_decompressed(h, b).unwrap();
            let _ = Yft::from_resource(res()).map(|y| use_yft(&y));
            let _ = Ytd::from_resource(res()).map(|t| t.write());
            let _ = Ydr::from_resource(res());
            let _ = Ybn::from_resource(res());
            let _ = (upfit_lockmark::detect_segments(b, &[]), lock::find_upfit(b));
        });
    }
}

#[test]
fn mutations_ytd() {
    let _alone = alone();
    use upfit_rage::{Texture, TextureFormat};
    let t = Texture::new("paint", TextureFormat::DXT1, 16, 16, 4, vec![0x55u8; 128 + 32 + 8 + 8]).unwrap();
    let t2 = Texture::new("other", TextureFormat::A8R8G8B8, 2, 2, 1, vec![1u8; 16]).unwrap();
    let file = Ytd::from_textures(vec![t, t2]).unwrap().write().unwrap();
    let h = Rsc7Header::parse(&file).unwrap();
    let raw = Resource::from_bytes(&file).unwrap().decompressed();
    let size = raw.len();
    let grow = move |mut b: Vec<u8>| {
        b.resize(size, 0);
        b
    };
    smoke("ytd structs", &[("ytd".into(), raw)], rounds(4000), grow, |b| {
        let Ok(y) = Ytd::from_resource(Resource::from_decompressed(h, b).unwrap()) else { return };
        upfit_rage::validate::envelope::check_ytd(&y, false, true);
        for t in &y.dictionary.textures {
            t.to_dds();
        }
        let _ = y.write();
    });
}

#[path = "../../upfit-limits/support/samples.rs"]
mod samples;

/// Damaged copies of the sample cars (read only, changed in memory): cut short and with
/// changed bytes. A few by default; `UPFIT_MUTATIONS=200` for a long run.
#[test]
fn mutations_samples() {
    let _alone = alone();
    for n in ["reference.yft", "trd/unlocked/trd.yft"] {
        let Some(p) = samples::file(n) else { continue };
        let file = std::fs::read(p).unwrap();
        for cut in [0, 3, 15, 16, 17, 1000, file.len() / 2, file.len() / 10 * 9] {
            assert!(Yft::read(&file[..cut]).is_err(), "{n} cut to {cut} bytes");
        }
        let h = Rsc7Header::parse(&file).unwrap();
        let raw = Resource::from_bytes(&file).unwrap().decompressed();
        let size = raw.len();
        let grow = move |mut b: Vec<u8>| {
            b.resize(size, 0);
            b
        };
        smoke(n, &[(n.to_string(), raw)], rounds(12), grow, |b| {
            let _ = Yft::from_resource(Resource::from_decompressed(h, b).unwrap()).map(|y| use_yft(&y));
        });
    }
}

/// Mutations of real files, only where the vanilla index is on disk and only on request:
/// `UPFIT_MUTATIONS=200 cargo test ... -- --ignored`.
#[test]
#[ignore]
fn mutations_vanilla() {
    let _alone = alone();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/dev/reports/raw/vanilla/all/rsc");
    for n in ["base__police.yft", "base__police_hi.yft", "base__adder.yft"] {
        let Ok(file) = std::fs::read(dir.join(n)) else { continue };
        let h = Rsc7Header::parse(&file).unwrap();
        let raw = Resource::from_bytes(&file).unwrap().decompressed();
        let size = raw.len();
        let grow = move |mut b: Vec<u8>| {
            b.resize(size, 0);
            b
        };
        smoke(n, &[(n.to_string(), raw)], rounds(200), grow, |b| {
            let _ = Yft::from_resource(Resource::from_decompressed(h, b).unwrap()).map(|y| use_yft(&y));
        });
    }
    let _ = mutate(&[0; 16], &mut Rng::new(1));
}
