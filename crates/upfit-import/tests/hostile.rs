//! Model files made to harm. S6: references that point away from the model; S7:
//! nesting; S8: sizes that are only claimed; damaged copies of real files.
//! Nothing here contacts another machine: UNC references use names that must not be opened.

#[path = "../../upfit-limits/support/hostile.rs"]
mod hostile;

use hostile::{peak, rounds, smoke};
use std::path::{Path, PathBuf};
use upfit_import::fbx_fixture::{binary, write_sample, Sample, N, P};
use upfit_import::*;

const MIB: usize = 1 << 20;

struct Tmp(PathBuf);
impl Tmp {
    fn new(name: &str) -> Tmp {
        let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("import112_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    fn put(&self, n: &str, b: impl AsRef<[u8]>) -> PathBuf {
        let p = self.0.join(n);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b).unwrap();
        p
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn png(side: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, side, side);
    e.set_color(png::ColorType::Grayscale);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&vec![9u8; (side * side) as usize]).unwrap();
    out
}

/// A PNG that says it is `side` x `side` (checksum right) and holds a few bytes.
fn png_claiming(side: u32) -> Vec<u8> {
    let mut b = png(2);
    b[16..20].copy_from_slice(&side.to_be_bytes());
    b[20..24].copy_from_slice(&side.to_be_bytes());
    let mut crc = !0u32;
    for &x in &b[12..29] {
        crc ^= x as u32;
        for _ in 0..8 {
            crc = if crc & 1 == 1 { crc >> 1 ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    b[29..33].copy_from_slice(&(!crc).to_be_bytes());
    b
}

fn load(p: &Path) -> Result<(upfit_scene::Scene, ImportReport)> {
    import_to_scene(&[p.to_path_buf()], &ImportOptions::default())
}

const TRI: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl m\nf 1 2 3\n";

fn obj_with(t: &Tmp, reference: &str) -> PathBuf {
    t.put("m/a.mtl", format!("newmtl m\nmap_Kd {reference}\n"));
    t.put("m/a.obj", format!("mtllib a.mtl\n{TRI}"))
}

fn gltf_with(t: &Tmp, image: &str) -> PathBuf {
    // one triangle: 3 positions as a data URI, and one image
    let img = image.replace('\\', "\\\\");
    t.put(
        "m/a.gltf",
        format!(
            r#"{{"asset":{{"version":"2.0"}},"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],
"materials":[{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}}}}],"textures":[{{"source":0}}],"images":[{{"uri":"{img}"}}],
"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"bufferViews":[{{"buffer":0,"byteLength":36}}],
"buffers":[{{"byteLength":36,"uri":"data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA"}}]}}"#
        ),
    )
}

/// S6: an absolute path is not opened, through OBJ, glTF, FBX or the look before the import. The
/// same image next to the model is found by its name.
#[test]
fn s6_absolute_references_are_not_opened() {
    let t = Tmp::new("s6");
    let secret = t.put("elsewhere/secret.png", png(4));
    let abs = secret.canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let admin = format!(r"\\localhost\{}", abs.replacen(':', "$", 1));
    for r in [abs.as_str(), admin.as_str(), "//host.invalid/share/secret.png", r"\\?\UNC\host.invalid\s\secret.png"] {
        for p in [obj_with(&t, r), gltf_with(&t, r)] {
            let (s, rep) = load(&p).unwrap();
            assert!(s.textures.is_empty(), "{r}: opened through {}", p.display());
            assert!(!rep.files.contains(&secret), "{r}");
            for c in probe(&p).companions {
                assert!(c.path.starts_with(t.0.join("m")), "{r}: the look before the import names {}", c.path.display());
            }
        }
        let lib = t.put("m/lib.obj", format!("mtllib {r}\n{TRI}"));
        for c in probe(&lib).companions {
            assert!(c.path.starts_with(t.0.join("m")), "{r}: {}", c.path.display());
        }
        load(&lib).unwrap();
    }
    t.put("m/secret.png", png(4));
    for p in [obj_with(&t, &abs), gltf_with(&t, &abs)] {
        assert_eq!(load(&p).unwrap().0.textures.len(), 1, "found by name next to the model");
    }
}

/// A `%` in front of a letter with an accent ended the program.
#[test]
fn gltf_names_with_a_percent_sign() {
    let t = Tmp::new("percent");
    for u in ["%é.png", "a%", "%4", "%zz.png", "%C3%A9.png", "%+1.png"] {
        let p = gltf_with(&t, u);
        probe(&p);
        assert!(load(&p).unwrap().0.textures.is_empty());
    }
    t.put("m/é.png", png(2));
    assert_eq!(load(&gltf_with(&t, "%C3%A9.png")).unwrap().0.textures.len(), 1);
}

fn fbx(objects: Vec<N>) -> Vec<u8> {
    binary(&[N { name: "Objects".into(), props: vec![], kids: objects }], 7500)
}

/// S7: one level over the limit is an error, 10,000 levels too.
#[test]
fn s7_fbx_nesting() {
    let t = Tmp::new("s7");
    let nested = |n: usize| {
        // written from the inside: `binary` itself would use one stack frame per level
        let mut body: Vec<u8> = vec![];
        let head = |end: usize| {
            let mut h = (end as u32).to_le_bytes().to_vec();
            h.extend([0u8; 8]);
            h.push(1);
            h.push(b'a');
            h
        };
        for level in 0..n {
            // this record starts after the records around it (14 bytes each) and the file header
            let start = 27 + (n - 1 - level) * 14;
            let mut r = head(start + 14 + body.len());
            r.append(&mut body);
            body = r;
        }
        let mut f = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
        f.extend(7400u32.to_le_bytes());
        f.extend(body);
        f
    };
    for (n, deep) in [(60, false), (66, true), (10_000, true)] {
        let e = load(&t.put("n.fbx", nested(n))).unwrap_err().to_string();
        assert_eq!(e.contains("nested deeper than the limit of 64"), deep, "{n}: {e}");
    }
}

/// S8: an FBX array of 256 million numbers in 261 KB.
#[test]
fn s8_fbx_array_bomb() {
    let t = Tmp::new("s8fbx");
    // built under the same lock as the measured calls, so that it is not counted there
    let (mut f, _) = peak(|| fbx(vec![N { name: "Vertices".into(), props: vec![P::Ai(vec![0; 40 * MIB])], kids: vec![] }]));
    assert!(f.len() < MIB);
    let p = t.put("a.fbx", &f);
    // 40 Mi numbers of 8 bytes stay below the floor of a small file: allowed, but only once
    let at = f.windows(8).position(|w| w == b"Vertices").unwrap() + 9;
    f[at..at + 4].copy_from_slice(&(256u32 << 20).to_le_bytes());
    let q = t.put("b.fbx", &f);
    assert!(peak(|| load(&p)).0.is_err(), "no meshes in it");
    let (r, mem) = peak(|| load(&q));
    let e = r.unwrap_err().to_string();
    assert!(e.contains("over the size limit") || e.contains("over its limit"), "{e}");
    assert!(mem < 16 * MIB, "{} MiB", mem / MIB);
}

/// S8: images that only claim to be large, as files and through a model.
#[test]
fn s8_image_sizes_are_claims() {
    let t = Tmp::new("s8img");
    let mut dds = vec![0u8; 128];
    dds[..4].copy_from_slice(b"DDS ");
    dds[80] = 4;
    dds[84..88].copy_from_slice(b"DXT1");
    dds[12..20].fill(0x7F);
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 8, 0xFF, 0xFF, 0xFF, 0xFF, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0];
    jpeg.extend([0xFF, 0xDA, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 63, 0, 1, 2, 3, 0xFF, 0xD9]);
    for (n, b) in [("png 8000", png_claiming(8000)), ("png 30000", png_claiming(30_000)), ("png 65536", png_claiming(65_536)), ("dds", dds), ("jpeg", jpeg)] {
        let (r, mem) = peak(|| tex::from_bytes("x", &b, "d"));
        assert!(r.is_err(), "{n}");
        assert!(mem < 8 * MIB, "{n}: {} MiB", mem / MIB);
    }
    t.put("m/big.png", png_claiming(30_000));
    let (s, rep) = load(&obj_with(&t, "big.png")).unwrap();
    assert!(s.textures.is_empty() && rep.to_text().contains("30000 x 30000 pixels is over the limit"), "{}", rep.to_text());
    // a real image of the largest size in use passes
    assert_eq!(peak(|| tex::from_bytes("x", &png(4096), "d").unwrap().width).0, 4096);
}

/// An accessor without data whose count is four thousand million.
#[test]
fn s8_gltf_count_without_data() {
    let t = Tmp::new("s8gltf");
    let p = gltf_with(&t, "x.png");
    let s = std::fs::read_to_string(&p).unwrap();
    for with in [r#""count":4000000000"#, r#""count":2000000000"#] {
        let q = t.put("m/b.gltf", s.replace(r#""bufferView":0,"componentType""#, r#""componentType""#).replace(r#""count":3"#, with));
        let (r, mem) = peak(|| load(&q));
        assert!(r.is_err());
        assert!(mem < 8 * MIB, "{} MiB", mem / MIB);
    }
}

/// Truncated and changed copies of small files of every format.
#[test]
fn mutations_of_model_files() {
    let t = Tmp::new("mut");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let read = |n: &str| std::fs::read(dir.join(n)).unwrap();
    let mut fbxs = vec![];
    for (n, version, ascii) in [("b74", 7400, false), ("b75", 7500, false), ("a74", 7400, true)] {
        let p = t.0.join(format!("{n}.fbx"));
        write_sample(&p, &Sample { version, ascii, ..Default::default() }).unwrap();
        fbxs.push((n.to_string(), std::fs::read(&p).unwrap()));
    }
    let gltf = std::fs::read(gltf_with(&t, "x.png")).unwrap();
    for (ext, seeds, n) in [
        ("fbx", fbxs, 400),
        ("obj", vec![("box".to_string(), read("box.obj")), ("ngon".to_string(), read("ngon.obj"))], 400),
        ("gltf", vec![("quad".to_string(), read("quad.gltf")), ("tri".to_string(), gltf)], 400),
        ("yft", vec![("car".to_string(), std::fs::read(dir.join("../../../upfit-rage/tests/fixtures/box_car/poccar.yft")).unwrap())], 200),
        ("png", vec![("png".to_string(), png(16))], 400),
    ] {
        let p = t.0.join(format!("m.{ext}"));
        smoke(ext, &seeds, rounds(n), |b| b, |b| {
            if ext == "png" {
                let _ = tex::from_bytes("x", b, "d");
                return;
            }
            std::fs::write(&p, b).unwrap();
            probe(&p);
            let _ = load(&p);
        });
    }
}

/// Inflated content of a real `.yft` changed, so that the damage gets past the compression.
#[test]
fn mutations_inside_a_yft() {
    use upfit_rage::rsc::Resource;
    let t = Tmp::new("mutyft");
    let file = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../upfit-rage/tests/fixtures/box_car/poccar.yft")).unwrap();
    let r = Resource::from_bytes(&file).unwrap();
    let (raw, h) = (r.decompressed(), r.header);
    let used = raw.len() - raw.iter().rev().take_while(|b| **b == 0).count();
    let size = raw.len();
    let wrap = |mut b: Vec<u8>| {
        b.resize(size, 0);
        Resource::from_decompressed(h, &b).unwrap().to_bytes()
    };
    let p = t.0.join("car.yft");
    smoke("yft inside", &[("car".into(), raw[..used].to_vec())], rounds(400), wrap, |b| {
        std::fs::write(&p, b).unwrap();
        probe(&p);
        let _ = load(&p);
    });
}
