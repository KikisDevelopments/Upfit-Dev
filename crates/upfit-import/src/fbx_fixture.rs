//! A tiny FBX 7.x WRITER for hand-made test fixtures: binary (7.4 with 32-bit
//! record headers, 7.5 with 64-bit headers and zlib-compressed arrays) and ASCII. Not a general
//! exporter: it writes exactly the records the reader's tests need. Hidden from the docs; used by
//! this crate's tests and the CLI tests (no third-party models are ever committed).

use std::io::Write;

/// Property value.
#[derive(Debug, Clone)]
pub enum P {
    I(i32),
    L(i64),
    D(f64),
    S(String),
    R(Vec<u8>),
    Ad(Vec<f64>),
    Ai(Vec<i32>),
}

/// Record.
#[derive(Debug, Clone)]
pub struct N {
    pub name: String,
    pub props: Vec<P>,
    pub kids: Vec<N>,
}

pub fn n(name: &str, props: Vec<P>, kids: Vec<N>) -> N {
    N { name: name.into(), props, kids }
}
pub fn s(v: &str) -> P {
    P::S(v.into())
}

/// Object name in the file's form: binary `name\0\x01Class`, ASCII `Class::name`.
pub fn oname(class: &str, name: &str, ascii: bool) -> P {
    if ascii {
        P::S(format!("{class}::{name}"))
    } else {
        P::S(format!("{name}\u{0}\u{1}{class}"))
    }
}

/// `P: "name", "type", "label", "flags", values...`
pub fn p(name: &str, ty: &str, vals: Vec<P>) -> N {
    let mut props = vec![s(name), s(ty), s(""), s("A")];
    props.extend(vals);
    n("P", props, vec![])
}

pub fn p70(entries: Vec<N>) -> N {
    n("Properties70", vec![], entries)
}

fn write_prop(out: &mut Vec<u8>, p: &P, compress: bool) {
    let arr = |out: &mut Vec<u8>, t: u8, count: usize, raw: Vec<u8>| {
        out.push(t);
        out.extend((count as u32).to_le_bytes());
        if compress {
            let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
            out.extend(1u32.to_le_bytes());
            out.extend((z.len() as u32).to_le_bytes());
            out.extend(z);
        } else {
            out.extend(0u32.to_le_bytes());
            out.extend((raw.len() as u32).to_le_bytes());
            out.extend(raw);
        }
    };
    match p {
        P::I(v) => {
            out.push(b'I');
            out.extend(v.to_le_bytes());
        }
        P::L(v) => {
            out.push(b'L');
            out.extend(v.to_le_bytes());
        }
        P::D(v) => {
            out.push(b'D');
            out.extend(v.to_le_bytes());
        }
        P::S(v) => {
            out.push(b'S');
            out.extend((v.len() as u32).to_le_bytes());
            out.extend(v.as_bytes());
        }
        P::R(v) => {
            out.push(b'R');
            out.extend((v.len() as u32).to_le_bytes());
            out.extend(v);
        }
        P::Ad(v) => arr(out, b'd', v.len(), v.iter().flat_map(|x| x.to_le_bytes()).collect()),
        P::Ai(v) => arr(out, b'i', v.len(), v.iter().flat_map(|x| x.to_le_bytes()).collect()),
    }
}

fn write_rec(out: &mut Vec<u8>, r: &N, wide: bool, compress: bool) {
    let start = out.len();
    let hdr = if wide { 24 } else { 12 };
    out.extend(std::iter::repeat_n(0u8, hdr));
    out.push(r.name.len() as u8);
    out.extend(r.name.as_bytes());
    let ps = out.len();
    for p in &r.props {
        write_prop(out, p, compress);
    }
    let plen = out.len() - ps;
    for k in &r.kids {
        write_rec(out, k, wide, compress);
    }
    if !r.kids.is_empty() || r.props.is_empty() {
        out.extend(std::iter::repeat_n(0u8, hdr + 1));
    }
    let end = out.len();
    if wide {
        out[start..start + 8].copy_from_slice(&(end as u64).to_le_bytes());
        out[start + 8..start + 16].copy_from_slice(&(r.props.len() as u64).to_le_bytes());
        out[start + 16..start + 24].copy_from_slice(&(plen as u64).to_le_bytes());
    } else {
        out[start..start + 4].copy_from_slice(&(end as u32).to_le_bytes());
        out[start + 4..start + 8].copy_from_slice(&(r.props.len() as u32).to_le_bytes());
        out[start + 8..start + 12].copy_from_slice(&(plen as u32).to_le_bytes());
    }
}

/// Binary FBX bytes (`version` 7400 = 32-bit headers, >= 7500 = 64-bit headers + compressed arrays).
pub fn binary(top: &[N], version: u32) -> Vec<u8> {
    let wide = version >= 7500;
    let mut out = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
    out.extend(version.to_le_bytes());
    for r in top {
        write_rec(&mut out, r, wide, wide);
    }
    out.extend(std::iter::repeat_n(0u8, if wide { 25 } else { 13 }));
    out
}

fn ascii_prop(p: &P) -> String {
    let num = |v: f64| if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") };
    match p {
        P::I(v) => v.to_string(),
        P::L(v) => v.to_string(),
        P::D(v) => num(*v),
        P::S(v) => format!("\"{v}\""),
        P::R(v) => format!("\"{}\"", base64(v)),
        P::Ad(v) => format!("*{} {{\n a: {}\n}}", v.len(), v.iter().map(|x| num(*x)).collect::<Vec<_>>().join(",")),
        P::Ai(v) => format!("*{} {{\n a: {}\n}}", v.len(), v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")),
    }
}

fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in b.chunks(3) {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= c.len() {
                s.push(T[(v >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

fn write_ascii_rec(out: &mut String, r: &N, depth: usize) {
    let ind = "\t".repeat(depth);
    let props = r.props.iter().map(ascii_prop).collect::<Vec<_>>().join(", ");
    out.push_str(&format!("{ind}{}: {props}", r.name));
    if r.kids.is_empty() {
        out.push('\n');
        return;
    }
    out.push_str(" {\n");
    for k in &r.kids {
        write_ascii_rec(out, k, depth + 1);
    }
    out.push_str(&format!("{ind}}}\n"));
}

/// ASCII FBX text.
pub fn ascii(top: &[N], version: u32) -> String {
    let mut out = format!("; FBX {}.{}.0 project file\n; written by Upfit's test fixture writer\n\n", version / 1000, version % 1000 / 100);
    for r in top {
        write_ascii_rec(&mut out, r, 0);
    }
    out
}

/// Options of the sample model.
#[derive(Debug, Clone)]
pub struct Sample {
    pub ascii: bool,
    pub version: u32,
    /// Write per-polygon-vertex normals (else smoothing groups only).
    pub normals: bool,
    /// `UnitScaleFactor` (centimetres per unit).
    pub unit_cm: f64,
    /// Extra content the importer must skip (skin, animation, camera, light).
    pub extras: bool,
    /// Embedded PNG for the diffuse texture (bytes) and an external file name for the normal map.
    pub diffuse_png: Option<Vec<u8>>,
    pub normal_file: Option<String>,
}

impl Default for Sample {
    fn default() -> Self {
        Sample { ascii: false, version: 7400, normals: true, unit_cm: 100.0, extras: false, diffuse_png: None, normal_file: None }
    }
}

/// Cube corners (half size 1 x 0.5 x 2, centred) and its 6 quads, CCW seen from outside in a
/// right-handed frame.
pub const CUBE_HALF: [f64; 3] = [1.0, 0.5, 2.0];

pub fn cube_points() -> Vec<f64> {
    let h = CUBE_HALF;
    let mut v = Vec::new();
    for i in 0..8 {
        v.extend([if i & 1 != 0 { h[0] } else { -h[0] }, if i & 2 != 0 { h[1] } else { -h[1] }, if i & 4 != 0 { h[2] } else { -h[2] }]);
    }
    v
}

/// Quads as corner indices (outward CCW).
pub const CUBE_QUADS: [[usize; 4]; 6] = [[1, 3, 7, 5], [0, 4, 6, 2], [2, 6, 7, 3], [0, 1, 5, 4], [4, 5, 7, 6], [0, 2, 3, 1]];
pub const CUBE_NORMALS: [[f64; 3]; 6] = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];

/// The L-shaped hexagon "plate" (an n-gon, 4 triangles after triangulation), in the XZ plane.
pub fn plate_points() -> Vec<f64> {
    [(0.0, 0.0), (2.0, 0.0), (2.0, -1.0), (1.0, -1.0), (1.0, -2.0), (0.0, -2.0)].iter().flat_map(|&(x, z)| [x, 0.0, z]).collect()
}

/// The sample scene: `car` (Null) -> `box` (Mesh, cube, translated +0.5 Y and pre-rotated 90
/// degrees about Y, two UV sets, vertex colours, material `paint`) -> `plate` (Mesh, n-gon with
/// a geometric translation of +1 Y). With `extras`: a skin deformer, an animation stack, a camera
/// and a light.
pub fn sample(o: &Sample) -> Vec<N> {
    let a = o.ascii;
    let mut objects = Vec::new();
    let mut conns = Vec::new();
    let oo = |c: i64, p: i64| n("C", vec![s("OO"), P::L(c), P::L(p)], vec![]);
    // models
    let model = |id: i64, name: &str, ty: &str, props: Vec<N>| n("Model", vec![P::L(id), oname("Model", name, a), s(ty)], vec![n("Version", vec![P::I(232)], vec![]), p70(props)]);
    objects.push(model(100, "car", "Null", vec![]));
    objects.push(model(
        101,
        "box",
        "Mesh",
        vec![
            p("RotationActive", "bool", vec![P::I(1)]),
            p("PreRotation", "Vector3D", vec![P::D(0.0), P::D(90.0), P::D(0.0)]),
            p("Lcl Translation", "Lcl Translation", vec![P::D(0.0), P::D(0.5), P::D(0.0)]),
        ],
    ));
    objects.push(model(102, "plate", "Mesh", vec![p("GeometricTranslation", "Vector3D", vec![P::D(0.0), P::D(1.0), P::D(0.0)])]));
    conns.push(oo(100, 0));
    conns.push(oo(101, 100));
    conns.push(oo(102, 101));
    // cube geometry
    let mut pvi = Vec::new();
    let mut nrm = Vec::new();
    let mut uv0 = Vec::new();
    let mut uv0i = Vec::new();
    let mut uv1 = Vec::new();
    let mut col = Vec::new();
    for (f, q) in CUBE_QUADS.iter().enumerate() {
        for (k, &c) in q.iter().enumerate() {
            pvi.push(if k == 3 { -(c as i32) - 1 } else { c as i32 });
            nrm.extend(CUBE_NORMALS[f]);
            uv0i.push(k as i32);
            uv1.extend([f as f64 / 6.0 + if k == 1 || k == 2 { 1.0 / 6.0 } else { 0.0 }, if k >= 2 { 1.0 } else { 0.0 }]);
            col.extend([1.0, 0.5, 0.25, 1.0]);
        }
    }
    uv0.extend([0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]);
    let le = |name: &str, idx: i32, mapping: &str, reference: &str, mut kids: Vec<N>| {
        let mut v = vec![n("Version", vec![P::I(101)], vec![]), n("Name", vec![s("")], vec![]), n("MappingInformationType", vec![s(mapping)], vec![]), n("ReferenceInformationType", vec![s(reference)], vec![])];
        v.append(&mut kids);
        n(name, vec![P::I(idx)], v)
    };
    let mut geo = vec![n("Vertices", vec![P::Ad(cube_points())], vec![]), n("PolygonVertexIndex", vec![P::Ai(pvi)], vec![]), n("GeometryVersion", vec![P::I(124)], vec![])];
    if o.normals {
        geo.push(le("LayerElementNormal", 0, "ByPolygonVertex", "Direct", vec![n("Normals", vec![P::Ad(nrm)], vec![])]));
    } else {
        geo.push(le("LayerElementSmoothing", 0, "ByPolygon", "Direct", vec![n("Smoothing", vec![P::Ai(vec![1, 2, 4, 8, 16, 32])], vec![])]));
    }
    geo.push(le("LayerElementUV", 0, "ByPolygonVertex", "IndexToDirect", vec![n("UV", vec![P::Ad(uv0)], vec![]), n("UVIndex", vec![P::Ai(uv0i)], vec![])]));
    geo.push(le("LayerElementUV", 1, "ByPolygonVertex", "Direct", vec![n("UV", vec![P::Ad(uv1)], vec![])]));
    geo.push(le("LayerElementColor", 0, "ByPolygonVertex", "Direct", vec![n("Colors", vec![P::Ad(col)], vec![])]));
    geo.push(le("LayerElementMaterial", 0, "AllSame", "IndexToDirect", vec![n("Materials", vec![P::Ai(vec![0])], vec![])]));
    objects.push(n("Geometry", vec![P::L(200), oname("Geometry", "box", a), s("Mesh")], geo));
    conns.push(oo(200, 101));
    // plate geometry: one hexagon, no normals, no UVs
    let plate = vec![n("Vertices", vec![P::Ad(plate_points())], vec![]), n("PolygonVertexIndex", vec![P::Ai(vec![0, 1, 2, 3, 4, -6])], vec![])];
    objects.push(n("Geometry", vec![P::L(201), oname("Geometry", "plate", a), s("Mesh")], plate));
    conns.push(oo(201, 102));
    // material + textures
    objects.push(n("Material", vec![P::L(300), oname("Material", "paint", a), s("")], vec![p70(vec![p("DiffuseColor", "Color", vec![P::D(0.8), P::D(0.1), P::D(0.1)])])]));
    conns.push(oo(300, 101));
    if let Some(png) = &o.diffuse_png {
        objects.push(n("Texture", vec![P::L(400), oname("Texture", "diffuse", a), s("")], vec![n("FileName", vec![s("C:/nowhere/body_d.png")], vec![]), n("RelativeFilename", vec![s("body_d.png")], vec![])]));
        objects.push(n("Video", vec![P::L(401), oname("Video", "body_d", a), s("Clip")], vec![n("Content", vec![P::R(png.clone())], vec![])]));
        conns.push(oo(401, 400));
        conns.push(n("C", vec![s("OP"), P::L(400), P::L(300), s("DiffuseColor")], vec![]));
    }
    if let Some(f) = &o.normal_file {
        objects.push(n("Texture", vec![P::L(402), oname("Texture", "normal", a), s("")], vec![n("FileName", vec![s(f)], vec![]), n("RelativeFilename", vec![s(f)], vec![])]));
        conns.push(n("C", vec![s("OP"), P::L(402), P::L(300), s("NormalMap")], vec![]));
    }
    if o.extras {
        objects.push(n("Deformer", vec![P::L(500), oname("Deformer", "skin", a), s("Skin")], vec![]));
        conns.push(oo(500, 200));
        objects.push(n("AnimationStack", vec![P::L(501), oname("AnimStack", "Take 001", a), s("")], vec![]));
        objects.push(model(502, "cam", "Camera", vec![]));
        objects.push(n("NodeAttribute", vec![P::L(503), oname("NodeAttribute", "cam", a), s("Camera")], vec![]));
        conns.push(oo(502, 100));
        conns.push(oo(503, 502));
        objects.push(model(504, "lamp", "Light", vec![]));
        conns.push(oo(504, 100));
    }
    let global = n(
        "GlobalSettings",
        vec![],
        vec![
            n("Version", vec![P::I(1000)], vec![]),
            p70(vec![
                p("UpAxis", "int", vec![P::I(1)]),
                p("UpAxisSign", "int", vec![P::I(1)]),
                p("FrontAxis", "int", vec![P::I(2)]),
                p("FrontAxisSign", "int", vec![P::I(1)]),
                p("CoordAxis", "int", vec![P::I(0)]),
                p("CoordAxisSign", "int", vec![P::I(1)]),
                p("UnitScaleFactor", "double", vec![P::D(o.unit_cm)]),
            ]),
        ],
    );
    vec![
        n("FBXHeaderExtension", vec![], vec![n("FBXHeaderVersion", vec![P::I(1003)], vec![]), n("FBXVersion", vec![P::I(o.version as i32)], vec![]), n("Creator", vec![s("Upfit fixture writer")], vec![])]),
        global,
        n("Objects", vec![], objects),
        n("Connections", vec![], conns),
    ]
}

/// Write the sample model to `path` (binary or ASCII per `o`).
pub fn write_sample(path: &std::path::Path, o: &Sample) -> std::io::Result<()> {
    let top = sample(o);
    let mut f = std::fs::File::create(path)?;
    if o.ascii {
        f.write_all(ascii(&top, o.version).as_bytes())
    } else {
        f.write_all(&binary(&top, o.version))
    }
}
