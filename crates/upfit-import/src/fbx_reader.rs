//! FBX reader internals (see [`crate::fbx`]): binary + ASCII parser into a generic record
//! tree, object graph, transforms, mesh building.

use crate::fbx::FbxInfo;
use crate::{Axis, ImportError, ImportOptions, ImportReport, Result};
use glam::{DMat4, DQuat, DVec3, Mat4, Vec3};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use upfit_limits::{check_depth, Budget, Limits, DEFLATE_MAX_RATIO, MAX_FBX_DEPTH, MAX_POLYGON_WORK};
use upfit_scene::{Material, Mesh, Node, NodeKind, Scene, Space, SubMesh, TextureRef, TextureSlot};

// ------------------------------------------------------------------ record tree --

/// One property value of a record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Prop {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Raw(Vec<u8>),
    /// Numeric arrays (every element type widened; indices stay exact below 2^53).
    Arr(Vec<f64>),
}

impl Prop {
    fn as_i64(&self) -> Option<i64> {
        match self {
            Prop::Int(v) => Some(*v),
            Prop::Float(v) => Some(*v as i64),
            Prop::Bool(b) => Some(*b as i64),
            _ => None,
        }
    }
    fn as_f64(&self) -> Option<f64> {
        match self {
            Prop::Int(v) => Some(*v as f64),
            Prop::Float(v) => Some(*v),
            Prop::Bool(b) => Some(*b as i64 as f64),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Prop::Str(s) => Some(s),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Rec {
    pub name: String,
    pub props: Vec<Prop>,
    pub children: Vec<Rec>,
}

impl Rec {
    fn child(&self, name: &str) -> Option<&Rec> {
        self.children.iter().find(|c| c.name == name)
    }
    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Rec> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
    /// Numeric array of child `name` (binary: one array property; ASCII: `a:` values).
    fn arr(&self, name: &str) -> Option<Vec<f64>> {
        let c = self.child(name)?;
        match c.props.first() {
            Some(Prop::Arr(v)) => Some(v.clone()),
            _ => Some(c.props.iter().filter_map(Prop::as_f64).collect()),
        }
    }
    fn str_child(&self, name: &str) -> Option<&str> {
        self.child(name)?.props.first()?.as_str()
    }
    fn int_child(&self, name: &str) -> Option<i64> {
        self.child(name)?.props.first()?.as_i64()
    }
    /// `Properties70` entries: name -> values after the 4 header strings.
    fn p70(&self) -> HashMap<String, Vec<Prop>> {
        let mut m = HashMap::new();
        if let Some(p) = self.child("Properties70") {
            for e in p.all("P") {
                if let Some(Prop::Str(n)) = e.props.first() {
                    m.insert(n.clone(), e.props.iter().skip(4).cloned().collect());
                }
            }
        }
        m
    }
}

fn p_vec3(m: &HashMap<String, Vec<Prop>>, k: &str, def: DVec3) -> DVec3 {
    match m.get(k) {
        Some(v) if v.len() >= 3 => DVec3::new(v[0].as_f64().unwrap_or(def.x), v[1].as_f64().unwrap_or(def.y), v[2].as_f64().unwrap_or(def.z)),
        _ => def,
    }
}
fn p_num(m: &HashMap<String, Vec<Prop>>, k: &str) -> Option<f64> {
    m.get(k)?.first()?.as_f64()
}

/// A parsed file.
pub(crate) struct Doc {
    pub version: u32,
    pub ascii: bool,
    pub root: Rec,
}

fn mal(path: &Path, r: impl Into<String>) -> ImportError {
    ImportError::Malformed { path: path.to_path_buf(), format: "FBX", reason: r.into() }
}

const BIN_MAGIC: &[u8] = b"Kaydara FBX Binary  \0";

pub(crate) fn parse(path: &Path, bytes: &[u8]) -> Result<Doc> {
    if bytes.starts_with(BIN_MAGIC) {
        if bytes.len() < 27 {
            return Err(mal(path, "the file is truncated"));
        }
        let version = u32::from_le_bytes([bytes[23], bytes[24], bytes[25], bytes[26]]);
        check_version(path, version)?;
        let mut r = Bin { b: bytes, pos: 27, wide: version >= 7500, budget: Budget::new(Limits::MODEL, bytes.len()) };
        let mut root = Rec::default();
        while r.pos < bytes.len() {
            match r.record(0).map_err(|e| mal(path, e))? {
                Some(rec) => root.children.push(rec),
                None => break,
            }
        }
        if root.child("Objects").is_none() {
            return Err(mal(path, "no Objects section: the file is truncated or corrupt"));
        }
        return Ok(Doc { version, ascii: false, root });
    }
    let text = std::str::from_utf8(bytes).map_err(|_| mal(path, "neither a binary FBX nor readable text"))?;
    if text.contains("FBXVersion: 6") || text.trim_start().starts_with("; FBX 6") {
        return Err(ImportError::Refused { path: path.to_path_buf(), reason: "this is an FBX 6 (2011 or older) file; re-export it as FBX 7.x (2012 or newer)".into() });
    }
    let root = Ascii::new(text).document().map_err(|e| mal(path, e))?;
    let version = root.child("FBXHeaderExtension").and_then(|h| h.int_child("FBXVersion")).unwrap_or(0) as u32;
    if version == 0 {
        return Err(mal(path, "no FBX header (FBXHeaderExtension / FBXVersion) found"));
    }
    check_version(path, version)?;
    Ok(Doc { version, ascii: true, root })
}

fn check_version(path: &Path, v: u32) -> Result<()> {
    if v < 7000 {
        return Err(ImportError::Refused { path: path.to_path_buf(), reason: format!("FBX version {}.{} is too old: re-export it as FBX 7.x (2012 or newer)", v / 1000, v % 1000 / 100) });
    }
    if v >= 8000 {
        return Err(ImportError::Refused { path: path.to_path_buf(), reason: format!("FBX version {v} is newer than this reader knows (7.x)") });
    }
    Ok(())
}

struct Bin<'a> {
    b: &'a [u8],
    pos: usize,
    wide: bool,
    budget: Budget,
}

type R<T> = std::result::Result<T, String>;

impl Bin<'_> {
    fn take(&mut self, n: usize) -> R<&[u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.b.len()).ok_or("the file is truncated or corrupt")?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> R<u32> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn u64(&mut self) -> R<u64> {
        let s = self.take(8)?;
        Ok(u64::from_le_bytes(s.try_into().unwrap()))
    }
    fn off(&mut self) -> R<u64> {
        if self.wide {
            self.u64()
        } else {
            self.u32().map(u64::from)
        }
    }
    fn record(&mut self, depth: usize) -> R<Option<Rec>> {
        check_depth("FBX records", depth, MAX_FBX_DEPTH)?;
        let start = self.pos;
        let end = self.off()? as usize;
        let nprops = self.off()? as usize;
        let _plen = self.off()?;
        let nlen = self.u8()? as usize;
        if end == 0 {
            return Ok(None);
        }
        if end <= start || end > self.b.len() {
            return Err(format!("record at byte {start} points outside the file"));
        }
        let name = String::from_utf8_lossy(self.take(nlen)?).into_owned();
        let mut props = Vec::with_capacity(nprops.min(1 << 12));
        for _ in 0..nprops {
            props.push(self.prop()?);
        }
        let mut children = Vec::new();
        while self.pos < end {
            match self.record(depth + 1)? {
                Some(r) => children.push(r),
                None => break,
            }
        }
        self.pos = end;
        Ok(Some(Rec { name, props, children }))
    }
    fn prop(&mut self) -> R<Prop> {
        let t = self.u8()?;
        Ok(match t {
            b'Y' => {
                let s = self.take(2)?;
                Prop::Int(i16::from_le_bytes([s[0], s[1]]) as i64)
            }
            b'C' => Prop::Bool(self.u8()? != 0),
            b'I' => Prop::Int(self.u32()? as i32 as i64),
            b'F' => Prop::Float(f32::from_bits(self.u32()?) as f64),
            b'D' => Prop::Float(f64::from_bits(self.u64()?)),
            b'L' => Prop::Int(self.u64()? as i64),
            b'S' => {
                let n = self.u32()? as usize;
                Prop::Str(String::from_utf8_lossy(self.take(n)?).into_owned())
            }
            b'R' => {
                let n = self.u32()? as usize;
                Prop::Raw(self.take(n)?.to_vec())
            }
            b'f' | b'd' | b'l' | b'i' | b'b' => {
                let count = self.u32()? as usize;
                let enc = self.u32()?;
                let clen = self.u32()? as usize;
                self.budget.charge_items("FBX array", count as u64, std::mem::size_of::<f64>())?;
                let raw = self.take(clen)?;
                let elem = match t {
                    b'f' | b'i' => 4,
                    b'd' | b'l' => 8,
                    _ => 1,
                };
                let want = count.checked_mul(elem).ok_or("array too large")?;
                let data: std::borrow::Cow<[u8]> = match enc {
                    0 => raw.into(),
                    1 if want as u64 > (raw.len() as u64).saturating_mul(DEFLATE_MAX_RATIO) => return Err("an array is shorter than its declared length".into()),
                    1 => miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(raw, want.max(1)).map_err(|e| format!("a compressed array is corrupt ({:?})", e.status))?.into(),
                    e => return Err(format!("unknown array encoding {e}")),
                };
                if data.len() < want {
                    return Err("an array is shorter than its declared length".into());
                }
                let v: Vec<f64> = match t {
                    b'f' => data.chunks_exact(4).take(count).map(|c| f32::from_le_bytes(c.try_into().unwrap()) as f64).collect(),
                    b'd' => data.chunks_exact(8).take(count).map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect(),
                    b'i' => data.chunks_exact(4).take(count).map(|c| i32::from_le_bytes(c.try_into().unwrap()) as f64).collect(),
                    b'l' => data.chunks_exact(8).take(count).map(|c| i64::from_le_bytes(c.try_into().unwrap()) as f64).collect(),
                    _ => data.iter().take(count).map(|&c| (c != 0) as u8 as f64).collect(),
                };
                Prop::Arr(v)
            }
            x => return Err(format!("unknown property type {:?}", x as char)),
        })
    }
}

/// ASCII FBX: `Name: prop, prop, ... { children }`, `; comments`, `*N { a: v,v,v }` arrays.
struct Ascii<'a> {
    s: &'a [u8],
    pos: usize,
}

impl<'a> Ascii<'a> {
    fn new(t: &'a str) -> Self {
        Ascii { s: t.as_bytes(), pos: 0 }
    }
    fn skip_ws(&mut self) {
        while self.pos < self.s.len() {
            match self.s[self.pos] {
                b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
                b';' => {
                    while self.pos < self.s.len() && self.s[self.pos] != b'\n' {
                        self.pos += 1;
                    }
                }
                _ => break,
            }
        }
    }
    fn skip_inline(&mut self) {
        while self.pos < self.s.len() && matches!(self.s[self.pos], b' ' | b'\t' | b'\r') {
            self.pos += 1;
        }
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }
    fn document(&mut self) -> R<Rec> {
        let mut root = Rec::default();
        loop {
            self.skip_ws();
            if self.pos >= self.s.len() {
                break;
            }
            root.children.push(self.record(0)?);
        }
        Ok(root)
    }
    fn ident(&mut self) -> R<String> {
        let st = self.pos;
        while self.pos < self.s.len() && (self.s[self.pos].is_ascii_alphanumeric() || matches!(self.s[self.pos], b'_' | b'|' | b'-' | b'.')) {
            self.pos += 1;
        }
        if st == self.pos {
            return Err(format!("unexpected character {:?} at byte {}", self.peek().map(|c| c as char), self.pos));
        }
        Ok(String::from_utf8_lossy(&self.s[st..self.pos]).into_owned())
    }
    fn number_token(&mut self) -> String {
        let st = self.pos;
        while self.pos < self.s.len() && (self.s[self.pos].is_ascii_alphanumeric() || matches!(self.s[self.pos], b'-' | b'+' | b'.')) {
            self.pos += 1;
        }
        String::from_utf8_lossy(&self.s[st..self.pos]).into_owned()
    }
    fn record(&mut self, depth: usize) -> R<Rec> {
        check_depth("FBX records", depth, MAX_FBX_DEPTH)?;
        let name = self.ident()?;
        self.skip_inline();
        if self.peek() != Some(b':') {
            return Err(format!("expected ':' after {name:?} at byte {}", self.pos));
        }
        self.pos += 1;
        let mut rec = Rec { name, ..Default::default() };
        loop {
            self.skip_inline();
            match self.peek() {
                None | Some(b'\n') => break,
                Some(b';') => {
                    self.skip_ws();
                    break;
                }
                Some(b'{') => {
                    self.pos += 1;
                    loop {
                        self.skip_ws();
                        match self.peek() {
                            None => return Err("missing '}'".into()),
                            Some(b'}') => {
                                self.pos += 1;
                                break;
                            }
                            _ => rec.children.push(self.record(depth + 1)?),
                        }
                    }
                    break;
                }
                Some(b',') => self.pos += 1,
                Some(b'*') => {
                    self.pos += 1;
                    let _ = self.number_token();
                    self.skip_ws();
                    if self.peek() != Some(b'{') {
                        return Err("expected '{' after an array length".into());
                    }
                    self.pos += 1;
                    self.skip_ws();
                    let _ = self.ident()?; // a
                    self.skip_inline();
                    if self.peek() == Some(b':') {
                        self.pos += 1;
                    }
                    let mut v = Vec::new();
                    loop {
                        self.skip_ws();
                        match self.peek() {
                            Some(b'}') => {
                                self.pos += 1;
                                break;
                            }
                            Some(b',') => self.pos += 1,
                            None => return Err("unterminated array".into()),
                            _ => {
                                let t = self.number_token();
                                v.push(t.parse::<f64>().map_err(|_| format!("bad number {t:?} in an array"))?);
                            }
                        }
                    }
                    rec.props.push(Prop::Arr(v));
                }
                Some(b'"') => {
                    self.pos += 1;
                    let st = self.pos;
                    while self.pos < self.s.len() && self.s[self.pos] != b'"' {
                        self.pos += 1;
                    }
                    let s = String::from_utf8_lossy(&self.s[st..self.pos.min(self.s.len())]).into_owned();
                    self.pos += 1;
                    rec.props.push(Prop::Str(s.replace("&quot;", "\"")));
                }
                Some(c) if c == b'-' || c == b'+' || c == b'.' || c.is_ascii_digit() => {
                    let t = self.number_token();
                    match t.parse::<i64>() {
                        Ok(i) => rec.props.push(Prop::Int(i)),
                        Err(_) => rec.props.push(Prop::Float(t.parse::<f64>().map_err(|_| format!("bad number {t:?}"))?)),
                    }
                }
                Some(_) => {
                    let t = self.ident()?;
                    rec.props.push(Prop::Str(t));
                }
            }
        }
        Ok(rec)
    }
}

// ------------------------------------------------------------------ object graph --

struct Obj<'a> {
    id: i64,
    class: String,
    name: String,
    sub: String,
    rec: &'a Rec,
}

struct Graph<'a> {
    objs: BTreeMap<i64, Obj<'a>>,
    /// (child, parent, property)
    conns: Vec<(i64, i64, Option<String>)>,
}

fn object_name(s: &str) -> String {
    // binary "Name\0\x01Class", ASCII "Class::Name"
    if let Some(i) = s.find("\u{0}\u{1}") {
        return s[..i].to_string();
    }
    if let Some((_, n)) = s.split_once("::") {
        return n.to_string();
    }
    s.to_string()
}

impl<'a> Graph<'a> {
    fn new(root: &'a Rec) -> Graph<'a> {
        let mut objs = BTreeMap::new();
        if let Some(o) = root.child("Objects") {
            for r in &o.children {
                let id = r.props.first().and_then(Prop::as_i64).unwrap_or(0);
                let name = r.props.get(1).and_then(Prop::as_str).map(object_name).unwrap_or_default();
                let sub = r.props.get(2).and_then(Prop::as_str).unwrap_or("").to_string();
                objs.insert(id, Obj { id, class: r.name.clone(), name, sub, rec: r });
            }
        }
        let mut conns = Vec::new();
        if let Some(c) = root.child("Connections") {
            for r in c.all("C") {
                let kind = r.props.first().and_then(Prop::as_str).unwrap_or("OO");
                let (Some(a), Some(b)) = (r.props.get(1).and_then(Prop::as_i64), r.props.get(2).and_then(Prop::as_i64)) else { continue };
                let p = if kind == "OP" { r.props.get(3).and_then(Prop::as_str).map(str::to_string) } else { None };
                conns.push((a, b, p));
            }
        }
        Graph { objs, conns }
    }
    fn children_of(&self, parent: i64) -> Vec<(&Obj<'a>, Option<&str>)> {
        self.conns.iter().filter(|c| c.1 == parent).filter_map(|c| self.objs.get(&c.0).map(|o| (o, c.2.as_deref()))).collect()
    }
    fn parents_of(&self, child: i64) -> Vec<(&Obj<'a>, Option<&str>)> {
        self.conns.iter().filter(|c| c.0 == child).filter_map(|c| self.objs.get(&c.1).map(|o| (o, c.2.as_deref()))).collect()
    }
    fn count(&self, class: &str, sub: Option<&str>) -> usize {
        self.objs.values().filter(|o| o.class == class && sub.is_none_or(|s| o.sub == s)).count()
    }
}

// ------------------------------------------------------------------ settings --

struct Settings {
    unit_metres: f64,
    up: Option<Axis>,
    front: Option<Axis>,
    left_handed: bool,
    creator: String,
}

fn axis_of(i: i64, sign: i64) -> Option<Axis> {
    Some(match (i, sign >= 0) {
        (0, true) => Axis::PosX,
        (0, false) => Axis::NegX,
        (1, true) => Axis::PosY,
        (1, false) => Axis::NegY,
        (2, true) => Axis::PosZ,
        (2, false) => Axis::NegZ,
        _ => return None,
    })
}

fn neg(a: Axis) -> Axis {
    match a {
        Axis::PosX => Axis::NegX,
        Axis::NegX => Axis::PosX,
        Axis::PosY => Axis::NegY,
        Axis::NegY => Axis::PosY,
        Axis::PosZ => Axis::NegZ,
        Axis::NegZ => Axis::PosZ,
    }
}

fn settings(root: &Rec) -> Settings {
    let gs = root.child("GlobalSettings").map(|g| g.p70()).unwrap_or_default();
    let i = |k: &str| p_num(&gs, k).map(|v| v as i64);
    let unit = p_num(&gs, "UnitScaleFactor").filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
    let up = i("UpAxis").and_then(|a| axis_of(a, i("UpAxisSign").unwrap_or(1)));
    let front = i("FrontAxis").and_then(|a| axis_of(a, i("FrontAxisSign").unwrap_or(1)));
    let coord = i("CoordAxis").and_then(|a| axis_of(a, i("CoordAxisSign").unwrap_or(1)));
    let left_handed = match (up, front, coord) {
        (Some(u), Some(f), Some(c)) => Vec3::from(c.vector()).cross(Vec3::from(u.vector())).dot(Vec3::from(f.vector())) < 0.0,
        _ => false,
    };
    let hdr = root.child("FBXHeaderExtension");
    let app = hdr
        .and_then(|h| h.child("SceneInfo"))
        .map(|s| s.p70())
        .and_then(|m| m.get("Original|ApplicationName").and_then(|v| v.first()).and_then(|p| p.as_str().map(str::to_string)))
        .filter(|s| !s.is_empty());
    let creator = app.or_else(|| hdr.and_then(|h| h.str_child("Creator")).map(str::to_string)).or_else(|| root.str_child("Creator").map(str::to_string)).unwrap_or_default();
    Settings { unit_metres: unit * 0.01, up, front, left_handed, creator }
}

/// Upfit import options for the file's frame: units from `UnitScaleFactor` (centimetres per
/// unit); up = the file's up axis; the vehicle's nose is taken opposite to the file's FRONT
/// axis (the side facing the front camera) - the same convention as Upfit's glTF defaults
/// (+Y up, +Z front -> nose -Z), so an FBX and a glTF of the same model land in the same place.
fn suggested(s: &Settings) -> ImportOptions {
    let mut o = ImportOptions { scale: s.unit_metres as f32, ..Default::default() };
    if let (Some(u), Some(f)) = (s.up, s.front) {
        if Vec3::from(u.vector()).dot(Vec3::from(f.vector())).abs() < 0.5 {
            o.up = u;
            o.forward = neg(f);
            o.source_left_handed = s.left_handed;
        }
    }
    o
}

pub(crate) fn peek(path: &Path) -> Result<FbxInfo> {
    let bytes = std::fs::read(path).map_err(|e| ImportError::Io { path: path.to_path_buf(), msg: e.to_string() })?;
    let doc = parse(path, &bytes)?;
    let g = Graph::new(&doc.root);
    let s = settings(&doc.root);
    let cameras = g.count("NodeAttribute", Some("Camera")).max(g.count("Model", Some("Camera")));
    let lights = g.count("NodeAttribute", Some("Light")).max(g.count("Model", Some("Light")));
    Ok(FbxInfo {
        version: doc.version,
        ascii: doc.ascii,
        creator: s.creator.clone(),
        unit_metres: s.unit_metres as f32,
        up: s.up,
        front: s.front,
        left_handed: s.left_handed,
        models: g.count("Model", None),
        meshes: g.count("Geometry", Some("Mesh")),
        materials: g.count("Material", None),
        textures: g.count("Texture", None),
        skins: g.count("Deformer", Some("Skin")),
        animations: g.count("AnimationStack", None),
        cameras,
        lights,
        suggested: suggested(&s),
    })
}

// ------------------------------------------------------------------ transforms --

fn euler(order: i64, deg: DVec3) -> DQuat {
    let r = deg * (std::f64::consts::PI / 180.0);
    // FBX eEulerXYZ: X applied first -> M = Rz * Ry * Rx
    let (x, y, z) = (DQuat::from_rotation_x(r.x), DQuat::from_rotation_y(r.y), DQuat::from_rotation_z(r.z));
    match order {
        1 => y * z * x, // XZY
        2 => x * z * y, // YZX
        3 => z * x * y, // YXZ
        4 => y * x * z, // ZXY
        5 => x * y * z, // ZYX
        _ => z * y * x, // XYZ (and spheric)
    }
}

/// Local matrix of a Model (FBX SDK formula):
/// `T * Roff * Rp * Rpre * R * Rpost^-1 * Rp^-1 * Soff * Sp * S * Sp^-1`, and the geometric
/// transform (applies to the model's own geometry only).
fn model_matrices(rec: &Rec) -> (DMat4, DMat4) {
    let p = rec.p70();
    let t = p_vec3(&p, "Lcl Translation", DVec3::ZERO);
    let r = p_vec3(&p, "Lcl Rotation", DVec3::ZERO);
    let s = p_vec3(&p, "Lcl Scaling", DVec3::ONE);
    // pre / post rotation and the rotation order apply when RotationActive is set; files that do
    // not write the flag at all get them applied (lenient: exporters that omit the flag still
    // mean their pre-rotation)
    let active = p_num(&p, "RotationActive").map(|v| v != 0.0).unwrap_or(true);
    let pre = if active { p_vec3(&p, "PreRotation", DVec3::ZERO) } else { DVec3::ZERO };
    let post = if active { p_vec3(&p, "PostRotation", DVec3::ZERO) } else { DVec3::ZERO };
    let order = if active { p_num(&p, "RotationOrder").unwrap_or(0.0) as i64 } else { 0 };
    let roff = p_vec3(&p, "RotationOffset", DVec3::ZERO);
    let rp = p_vec3(&p, "RotationPivot", DVec3::ZERO);
    let soff = p_vec3(&p, "ScalingOffset", DVec3::ZERO);
    let sp = p_vec3(&p, "ScalingPivot", DVec3::ZERO);
    let m = DMat4::from_translation(t + roff + rp)
        * DMat4::from_quat(euler(0, pre))
        * DMat4::from_quat(euler(order, r))
        * DMat4::from_quat(euler(0, post)).inverse()
        * DMat4::from_translation(-rp + soff + sp)
        * DMat4::from_scale(s)
        * DMat4::from_translation(-sp);
    let gt = p_vec3(&p, "GeometricTranslation", DVec3::ZERO);
    let gr = p_vec3(&p, "GeometricRotation", DVec3::ZERO);
    let gs = p_vec3(&p, "GeometricScaling", DVec3::ONE);
    let g = DMat4::from_translation(gt) * DMat4::from_quat(euler(0, gr)) * DMat4::from_scale(gs);
    (m, g)
}

// ------------------------------------------------------------------ meshes --

/// One layer element read as per-polygon-vertex values.
fn layer_values(le: &Rec, data: &str, index: &str, width: usize, poly_vert: &[(usize, usize)]) -> R<Vec<Vec<f64>>> {
    let mapping = le.str_child("MappingInformationType").unwrap_or("ByPolygonVertex").to_string();
    let reference = le.str_child("ReferenceInformationType").unwrap_or("Direct").to_string();
    let vals = le.arr(data).ok_or_else(|| format!("{} without {data}", le.name))?;
    let idx: Option<Vec<f64>> = if reference == "IndexToDirect" || reference == "Index" { le.arr(index) } else { None };
    let n_items = vals.len() / width;
    let get = |k: usize| -> R<Vec<f64>> {
        let i = match &idx {
            Some(ix) => *ix.get(k).ok_or_else(|| format!("{}: index list too short", le.name))? as i64,
            None => k as i64,
        };
        if i < 0 || i as usize >= n_items {
            return Err(format!("{}: index {i} out of range", le.name));
        }
        Ok(vals[i as usize * width..i as usize * width + width].to_vec())
    };
    let mut out = Vec::with_capacity(poly_vert.len());
    for (k, &(poly, cp)) in poly_vert.iter().enumerate() {
        let key = match mapping.as_str() {
            "ByPolygonVertex" => k,
            "ByVertice" | "ByVertex" | "ByControlPoint" => cp,
            "ByPolygon" => poly,
            "AllSame" => 0,
            m => return Err(format!("{}: mapping {m} is not supported", le.name)),
        };
        out.push(get(key)?);
    }
    Ok(out)
}

/// Triangulate one polygon (points in order) by ear clipping in its best-fit plane; a fan for
/// shapes the clipper cannot finish (self-intersecting, degenerate).
fn triangulate(pts: &[DVec3]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    if n == 3 {
        return vec![[0, 1, 2]];
    }
    let mut nrm = DVec3::ZERO;
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        nrm += DVec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
    }
    if nrm.length_squared() < 1e-30 {
        return (1..n - 1).map(|i| [0, i, i + 1]).collect();
    }
    let nrm = nrm.normalize();
    let u = nrm.any_orthonormal_vector();
    let v = nrm.cross(u);
    let p2: Vec<(f64, f64)> = pts.iter().map(|p| (p.dot(u), p.dot(v))).collect();
    let cross = |a: usize, b: usize, c: usize| (p2[b].0 - p2[a].0) * (p2[c].1 - p2[a].1) - (p2[b].1 - p2[a].1) * (p2[c].0 - p2[a].0);
    let mut idx: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity(n - 2);
    let mut work = 0usize;
    while idx.len() > 3 && work < MAX_POLYGON_WORK {
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let (a, b, c) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            if cross(a, b, c) <= 1e-12 {
                continue;
            }
            work += m;
            let inside = idx.iter().any(|&q| q != a && q != b && q != c && cross(a, b, q) >= 0.0 && cross(b, c, q) >= 0.0 && cross(c, a, q) >= 0.0);
            if inside {
                continue;
            }
            out.push([a, b, c]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    for i in 1..idx.len() - 1 {
        out.push([idx[0], idx[i], idx[i + 1]]);
    }
    out
}

struct BuiltMesh {
    mesh: Mesh,
    normals_from: &'static str,
    ngons: usize,
}

/// Build a mesh from a Geometry record. `mats` = scene material per model material slot;
/// `geo` = geometric transform baked into the data.
fn build_mesh(geo_rec: &Rec, name: &str, mats: &[usize], default_mat: &mut dyn FnMut() -> usize, geo: DMat4, o: &ImportOptions, rep: &mut ImportReport) -> R<Option<BuiltMesh>> {
    let cps = geo_rec.arr("Vertices").ok_or("mesh without Vertices")?;
    let pvi = geo_rec.arr("PolygonVertexIndex").ok_or("mesh without PolygonVertexIndex")?;
    let ncp = cps.len() / 3;
    let cp: Vec<DVec3> = cps.chunks_exact(3).map(|c| geo.transform_point3(DVec3::new(c[0], c[1], c[2]))).collect();
    let mut polys: Vec<Vec<usize>> = Vec::new();
    let mut poly_vert: Vec<(usize, usize)> = Vec::with_capacity(pvi.len());
    let mut cur = Vec::new();
    for &v in &pvi {
        let v = v as i64;
        let (c, end) = if v < 0 { ((-v - 1) as usize, true) } else { (v as usize, false) };
        if c >= ncp {
            return Err(format!("polygon vertex {c} out of range ({ncp} control points)"));
        }
        cur.push(poly_vert.len());
        poly_vert.push((polys.len(), c));
        if end {
            polys.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        polys.push(cur);
    }
    let npoly = polys.len();
    if npoly == 0 {
        return Ok(None);
    }
    let layer = |name: &'static str| -> Option<&Rec> { geo_rec.all(name).find(|l| l.props.first().and_then(Prop::as_i64).unwrap_or(0) == 0).or_else(|| geo_rec.child(name)) };
    let normals = layer("LayerElementNormal").map(|le| layer_values(le, "Normals", "NormalsIndex", 3, &poly_vert)).transpose()?;
    let mut uv_layers: Vec<&Rec> = geo_rec.all("LayerElementUV").collect();
    uv_layers.sort_by_key(|l| l.props.first().and_then(Prop::as_i64).unwrap_or(0));
    let mut uvs: Vec<Vec<Vec<f64>>> = Vec::new();
    for le in uv_layers.iter().take(2) {
        uvs.push(layer_values(le, "UV", "UVIndex", 2, &poly_vert)?);
    }
    if uv_layers.len() > 2 {
        rep.drop_item("UV sets", format!("{name}: {} more", uv_layers.len() - 2), "only the first two UV sets are imported");
    }
    let colors = layer("LayerElementColor").map(|le| layer_values(le, "Colors", "ColorIndex", 4, &poly_vert)).transpose()?;
    let mat_idx: Option<Vec<f64>> = layer("LayerElementMaterial").and_then(|le| {
        let mapping = le.str_child("MappingInformationType").unwrap_or("AllSame");
        let m = le.arr("Materials")?;
        Some(if mapping == "AllSame" { vec![m.first().copied().unwrap_or(0.0); npoly] } else { m })
    });
    let smoothing: Option<Vec<i64>> = layer("LayerElementSmoothing").and_then(|le| {
        if le.str_child("MappingInformationType") == Some("ByPolygon") {
            le.arr("Smoothing").map(|v| v.into_iter().map(|x| x as i64).collect())
        } else {
            None
        }
    });
    let face_n: Vec<DVec3> = polys
        .iter()
        .map(|p| {
            let pts: Vec<DVec3> = p.iter().map(|&k| cp[poly_vert[k].1]).collect();
            let mut n = DVec3::ZERO;
            for i in 0..pts.len() {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                n += DVec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
            }
            n
        })
        .collect();
    let nmat = glam::DMat3::from_mat4(geo).inverse().transpose();
    let corner_normal: Vec<DVec3> = match (&normals, &smoothing) {
        (Some(ns), _) => ns.iter().map(|n| (nmat * DVec3::new(n[0], n[1], n[2])).normalize_or(DVec3::Y)).collect(),
        (None, Some(sg)) if sg.len() >= npoly => {
            let mut by_cp: Vec<Vec<usize>> = vec![Vec::new(); ncp];
            for (pi, p) in polys.iter().enumerate() {
                for &k in p {
                    by_cp[poly_vert[k].1].push(pi);
                }
            }
            poly_vert
                .iter()
                .map(|&(pi, c)| {
                    let gr = sg[pi];
                    let mut acc = face_n[pi];
                    if gr != 0 {
                        for &q in &by_cp[c] {
                            if q != pi && sg[q] & gr != 0 {
                                acc += face_n[q];
                            }
                        }
                    }
                    acc.normalize_or(DVec3::Y)
                })
                .collect()
        }
        _ => Vec::new(),
    };
    let normals_from = if normals.is_some() {
        "file"
    } else if !corner_normal.is_empty() {
        "smoothing groups"
    } else {
        "computed"
    };
    let mut mesh = Mesh { name: name.to_string(), ..Default::default() };
    mesh.uvs = vec![Vec::new(); uvs.len().max(1)];
    if colors.is_some() {
        mesh.colors = vec![Vec::new()];
    }
    let mut norm_out = Vec::new();
    let mut map: HashMap<Vec<u64>, u32> = HashMap::new();
    let mut corner_vertex = vec![0u32; poly_vert.len()];
    for (k, &(_, c)) in poly_vert.iter().enumerate() {
        let mut key: Vec<u64> = vec![c as u64];
        let n = corner_normal.get(k).copied();
        if let Some(n) = n {
            key.extend([n.x, n.y, n.z].map(|v| (v as f32).to_bits() as u64));
        }
        // FBX UV origin is bottom-left (OpenGL); GTA / DirectX is top-left
        let uvk: Vec<[f32; 2]> = uvs.iter().map(|u| [u[k][0] as f32, 1.0 - u[k][1] as f32]).collect();
        for uv in &uvk {
            key.extend(uv.map(|v| v.to_bits() as u64));
        }
        let col = colors.as_ref().map(|cs| [0, 1, 2, 3].map(|i| (cs[k].get(i).copied().unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8));
        if let Some(c) = col {
            key.push(u32::from_le_bytes(c) as u64);
        }
        let id = *map.entry(key).or_insert_with(|| {
            let id = mesh.positions.len() as u32;
            mesh.positions.push(cp[c].as_vec3().to_array());
            if let Some(n) = n {
                norm_out.push(n.as_vec3().to_array());
            }
            for (s, uv) in uvk.iter().enumerate() {
                mesh.uvs[s].push(*uv);
            }
            if uvs.is_empty() {
                mesh.uvs[0].push([0.0, 0.0]);
            }
            if let Some(c) = col {
                mesh.colors[0].push(c);
            }
            id
        });
        corner_vertex[k] = id;
    }
    let mut by_mat: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    let mut ngons = 0;
    for (pi, p) in polys.iter().enumerate() {
        if p.len() < 3 {
            continue;
        }
        if p.len() > 4 {
            ngons += 1;
        }
        let pts: Vec<DVec3> = p.iter().map(|&k| cp[poly_vert[k].1]).collect();
        let slot = mat_idx.as_ref().and_then(|m| m.get(pi)).map(|&x| x as i64).unwrap_or(0);
        let mat = if slot >= 0 && (slot as usize) < mats.len() { mats[slot as usize] } else { default_mat() };
        let e = by_mat.entry(mat).or_default();
        for t in triangulate(&pts) {
            e.extend(t.map(|i| corner_vertex[p[i]]));
        }
    }
    for (m, idx) in by_mat {
        mesh.submeshes.push(SubMesh { material: m, start: mesh.indices.len() as u32, count: idx.len() as u32 });
        mesh.indices.extend(idx);
    }
    if mesh.indices.is_empty() {
        return Ok(None);
    }
    if norm_out.len() == mesh.positions.len() {
        mesh.normals = Some(norm_out);
    } else {
        let tri: Vec<[u32; 3]> = mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
        let cn = crate::frame::smooth_normals(&mesh.positions, &tri, o.smoothing_angle_deg);
        let mut acc = vec![Vec3::ZERO; mesh.positions.len()];
        for (t, c) in tri.iter().zip(&cn) {
            for k in 0..3 {
                acc[t[k] as usize] += c[k];
            }
        }
        mesh.normals = Some(acc.iter().map(|v| v.normalize_or(Vec3::Y).to_array()).collect());
    }
    Ok(Some(BuiltMesh { mesh, normals_from, ngons }))
}

// ------------------------------------------------------------------ import --

fn raw_frame(o: &ImportOptions) -> ImportOptions {
    ImportOptions { scale: 1.0, up: Axis::PosY, forward: Axis::NegZ, source_left_handed: true, flip_winding: false, flip_v: false, ..o.clone() }
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

pub(crate) fn import(path: &Path, o: &ImportOptions) -> Result<(Scene, ImportReport)> {
    let bytes = std::fs::read(path).map_err(|e| ImportError::Io { path: path.to_path_buf(), msg: e.to_string() })?;
    let doc = match std::panic::catch_unwind(|| parse(path, &bytes)) {
        Ok(r) => r?,
        Err(_) => return Err(mal(path, "corrupt data")),
    };
    let g = Graph::new(&doc.root);
    let st = settings(&doc.root);
    let mut rep = ImportReport::default();
    rep.files.push(path.to_path_buf());
    rep.note(format!(
        "FBX {}.{} {} from {}; file units {} m per unit{}",
        doc.version / 1000,
        doc.version % 1000 / 100,
        if doc.ascii { "ASCII" } else { "binary" },
        if st.creator.is_empty() { "an unknown application" } else { st.creator.as_str() },
        st.unit_metres,
        match (st.up, st.front) {
            (Some(u), Some(f)) => format!(", up {}, front {}, {}", crate::frame::axis_label(u), crate::frame::axis_label(f), if st.left_handed { "left-handed" } else { "right-handed" }),
            _ => String::new(),
        }
    ));
    let sugg = suggested(&st);
    if (sugg.scale - o.scale).abs() > 1e-6 * sugg.scale.max(1.0) || sugg.up != o.up || sugg.forward != o.forward || sugg.source_left_handed != o.source_left_handed {
        rep.note(format!(
            "the file's own settings suggest scale {}, up {}, front (nose) {}{}; this import used scale {}, up {}, front {}",
            sugg.scale,
            crate::frame::axis_label(sugg.up),
            crate::frame::axis_label(sugg.forward),
            if sugg.source_left_handed { ", left-handed" } else { "" },
            o.scale,
            crate::frame::axis_label(o.up),
            crate::frame::axis_label(o.forward)
        ));
    }
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "model".into());
    let dict = format!("{stem}.ytd");
    let mut scene = Scene { name: stem.clone(), space: Space::ZModeler, ..Default::default() };

    // textures (on demand) and materials
    let mut tex_of: BTreeMap<i64, (Option<usize>, String)> = BTreeMap::new();
    let mut load_texture = |tid: i64, scene: &mut Scene, rep: &mut ImportReport| -> (Option<usize>, String) {
        if let Some(x) = tex_of.get(&tid) {
            return x.clone();
        }
        let Some(t) = g.objs.get(&tid) else { return (None, String::new()) };
        let rel = t.rec.str_child("RelativeFilename").unwrap_or("").replace('\\', "/");
        let abs = t.rec.str_child("FileName").unwrap_or("").replace('\\', "/");
        let fname = if rel.is_empty() { abs.clone() } else { rel.clone() };
        let tname = Path::new(&fname).file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| t.name.clone());
        let video = g.children_of(tid).into_iter().map(|(o, _)| o).find(|o| o.class == "Video");
        let content: Option<Vec<u8>> = video.and_then(|v| match v.rec.child("Content").and_then(|c| c.props.first()) {
            Some(Prop::Raw(b)) if !b.is_empty() => Some(b.clone()),
            Some(Prop::Str(s)) if !s.is_empty() => base64(s),
            _ => None,
        });
        let res = if let Err(e) = crate::tex::room(&scene.textures) {
            Err(e)
        } else if let Some(bytes) = content {
            crate::tex::from_bytes(&tname, &bytes, &dict).map_err(|e| format!("embedded image '{tname}': {e}"))
        } else {
            let found = [rel.as_str(), abs.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .find_map(|s| crate::tex::resolve(s, &dir, &o.texture_dirs).or_else(|| Path::new(s).file_name().and_then(|f| crate::tex::resolve(&f.to_string_lossy(), &dir, &o.texture_dirs))));
            match found {
                Some(p) => {
                    rep.files.push(p.clone());
                    crate::tex::load(&p, &dict)
                }
                None => Err(format!("texture file '{fname}' not found next to the model or in the texture folders")),
            }
        };
        let idx = match res {
            Ok(tx) => {
                scene.textures.push(tx);
                Some(scene.textures.len() - 1)
            }
            Err(e) => {
                rep.warn(format!("{e}: kept as a name only"));
                None
            }
        };
        tex_of.insert(tid, (idx, tname.clone()));
        (idx, tname)
    };
    let mut mat_of: BTreeMap<i64, usize> = BTreeMap::new();
    let mut lost_slots = 0usize;
    for (id, ob) in g.objs.iter().filter(|(_, o)| o.class == "Material") {
        let mut m = Material::named(if ob.name.is_empty() { format!("material{}", mat_of.len()) } else { ob.name.clone() });
        let p = ob.rec.p70();
        let dc = p_vec3(&p, "DiffuseColor", DVec3::splat(0.8));
        let df = p_num(&p, "DiffuseFactor").unwrap_or(1.0);
        let alpha = 1.0 - p_num(&p, "TransparencyFactor").unwrap_or(0.0);
        m.base_color = Some([(dc.x * df) as f32, (dc.y * df) as f32, (dc.z * df) as f32, alpha.clamp(0.0, 1.0) as f32]);
        for (child, prop) in g.children_of(*id) {
            if child.class != "Texture" {
                continue;
            }
            let slot = match prop.unwrap_or("") {
                "DiffuseColor" | "Diffuse" | "Maya|baseColor" | "base_color_map" => Some(TextureSlot::Diffuse),
                "NormalMap" | "Bump" | "Maya|normalCamera" => Some(TextureSlot::Normal),
                "SpecularColor" | "SpecularFactor" | "ShininessExponent" | "ReflectionFactor" => Some(TextureSlot::Specular),
                _ => None,
            };
            match slot {
                Some(slot) if !m.textures.iter().any(|t| t.slot == slot) => {
                    let (idx, name) = load_texture(child.id, &mut scene, &mut rep);
                    m.textures.push(TextureRef { slot, texture: idx, name });
                }
                Some(_) => {}
                None => lost_slots += 1,
            }
        }
        scene.materials.push(m);
        mat_of.insert(*id, scene.materials.len() - 1);
    }
    if lost_slots > 0 {
        rep.drop_item("material textures", format!("{lost_slots}"), "textures on channels other than diffuse / normal / specular have no GTA vehicle shader slot");
    }
    let mut default_mat: Option<usize> = None;

    // models and hierarchy, pre-order from the roots, children in connection order
    let parent_model = |id: i64| g.parents_of(id).into_iter().find(|(p, prop)| p.class == "Model" && prop.is_none()).map(|(p, _)| p.id);
    let mut stack: Vec<(i64, usize)> = g.objs.values().filter(|m| m.class == "Model" && parent_model(m.id).is_none()).map(|m| (m.id, 0)).collect();
    stack.reverse();
    let mut seen = std::collections::HashSet::new();
    let mut order: Vec<i64> = Vec::new();
    while let Some((id, depth)) = stack.pop() {
        if !seen.insert(id) || depth > 256 {
            continue;
        }
        order.push(id);
        let kids: Vec<i64> = g.children_of(id).into_iter().filter(|(c, p)| c.class == "Model" && p.is_none()).map(|(c, _)| c.id).collect();
        for k in kids.into_iter().rev() {
            stack.push((k, depth + 1));
        }
    }
    let mut node_of: BTreeMap<i64, usize> = BTreeMap::new();
    let (mut ngons, mut from_groups, mut computed) = (0usize, 0usize, 0usize);
    let mut shared_geo: BTreeMap<i64, usize> = BTreeMap::new();
    for id in order {
        let mo = &g.objs[&id];
        let (local, geo_m) = model_matrices(mo.rec);
        let name = if mo.name.is_empty() { format!("model{id}") } else { mo.name.clone() };
        let attrs: Vec<&Obj> = g.children_of(id).into_iter().filter(|(c, p)| p.is_none() && matches!(c.class.as_str(), "Geometry" | "NodeAttribute")).map(|(c, _)| c).collect();
        let geom = attrs.iter().find(|a| a.class == "Geometry" && a.sub == "Mesh").copied();
        let has_kids = g.children_of(id).iter().any(|(c, p)| c.class == "Model" && p.is_none());
        let mut node = Node::new(name.clone(), NodeKind::Dummy);
        node.local = Mat4::from_cols_array(&local.to_cols_array().map(|v| v as f32));
        if !node.local.is_finite() {
            node.local = Mat4::IDENTITY;
            rep.warn(format!("{name}: transform is not finite: reset"));
        }
        if mo.sub == "Camera" || attrs.iter().any(|a| a.sub == "Camera") {
            rep.drop_item("camera", name.clone(), "cameras are not imported (kept as an empty helper)");
        }
        if mo.sub == "Light" || attrs.iter().any(|a| a.sub == "Light") {
            rep.drop_item("light", name.clone(), "lights are not imported (kept as an empty helper)");
        }
        for a in attrs.iter().filter(|a| a.class == "Geometry" && a.sub != "Mesh") {
            rep.drop_item("geometry", format!("{name} ({})", a.sub), "only polygon meshes are imported (NURBS, patches, lines and shapes are not)");
        }
        if let Some(geom) = geom {
            let mats: Vec<usize> = g.children_of(id).into_iter().filter(|(c, p)| c.class == "Material" && p.is_none()).filter_map(|(c, _)| mat_of.get(&c.id).copied()).collect();
            let mut dm = || {
                *default_mat.get_or_insert_with(|| {
                    let mut m = Material::named("default");
                    m.base_color = Some([0.8, 0.8, 0.8, 1.0]);
                    scene.materials.push(m);
                    scene.materials.len() - 1
                })
            };
            match build_mesh(geom.rec, &name, &mats, &mut dm, geo_m, o, &mut rep) {
                Ok(Some(b)) => {
                    ngons += b.ngons;
                    match b.normals_from {
                        "smoothing groups" => from_groups += 1,
                        "computed" => computed += 1,
                        _ => {}
                    }
                    *shared_geo.entry(geom.id).or_default() += 1;
                    scene.meshes.push(b.mesh);
                    node.mesh = Some(scene.meshes.len() - 1);
                    node.kind = NodeKind::Mesh;
                }
                Ok(None) => rep.warn(format!("{name}: mesh has no polygons")),
                Err(e) => return Err(mal(path, format!("mesh '{name}': {e}"))),
            }
        } else if has_kids {
            node.kind = NodeKind::Group;
        }
        let parent = parent_model(id).and_then(|p| node_of.get(&p).copied());
        let idx = scene.add_node(node, parent);
        node_of.insert(id, idx);
    }
    if scene.meshes.is_empty() {
        return Err(mal(path, "no polygon meshes in the file"));
    }
    let skins = g.count("Deformer", Some("Skin"));
    if skins > 0 {
        rep.drop_item("skins", format!("{skins}"), "skinning is ignored: meshes stay in their bind pose, bones are plain helpers");
    }
    let shapes = g.count("Deformer", Some("BlendShape"));
    if shapes > 0 {
        rep.drop_item("blend shapes", format!("{shapes}"), "blend shapes (morph targets) are not imported (base shape kept)");
    }
    let anims = g.count("AnimationStack", None);
    if anims > 0 {
        rep.drop_item("animations", format!("{anims}"), "animations are not imported");
    }
    let instanced: usize = shared_geo.values().map(|&n| n.saturating_sub(1)).sum();
    if instanced > 0 {
        rep.note(format!("{instanced} mesh instance(s) copied (each node gets its own editable mesh)"));
    }
    if ngons > 0 {
        rep.note(format!("{ngons} polygon(s) with more than four corners triangulated (ear clipping)"));
    }
    if from_groups > 0 {
        rep.note(format!("{from_groups} mesh(es) had no normals: built from the file's smoothing groups"));
    }
    if computed > 0 {
        rep.note(format!("{computed} mesh(es) had no normals: computed (smoothing angle {} degrees)", o.smoothing_angle_deg));
    }
    let raw = raw_frame(o);
    match crate::dialog::reapply_options(&mut scene, &raw, o) {
        Ok(true) => {}
        Ok(false) => unreachable!("raw frame differs only in axes / scale / flips"),
        Err(e) => return Err(ImportError::Other(format!("{}: {e}", path.display()))),
    }
    let (_, reflect) = crate::frame::generic_to_zm(o).map_err(ImportError::Other)?;
    crate::obj::note_frame(&mut rep, o, reflect);
    Ok((scene, rep))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ear_clipping_concave() {
        let p = [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0)].map(|(x, y)| DVec3::new(x, y, 0.0));
        let t = triangulate(&p);
        assert_eq!(t.len(), 4);
        let area: f64 = t.iter().map(|t| (p[t[1]] - p[t[0]]).cross(p[t[2]] - p[t[0]]).z * 0.5).sum();
        assert!((area - 3.0).abs() < 1e-9, "area {area}");
    }

    #[test]
    fn euler_order_xyz() {
        let q = euler(0, DVec3::new(90.0, 0.0, 90.0));
        // X first: +Y -> +Z; then Z about +Z: stays +Z
        let v = q * DVec3::Y;
        assert!((v - DVec3::Z).length() < 1e-9, "{v}");
        // ZYX order: Z first: +Y -> -X; then X: -X stays -X
        let v = euler(5, DVec3::new(90.0, 0.0, 90.0)) * DVec3::Y;
        assert!((v - DVec3::NEG_X).length() < 1e-9, "{v}");
    }

    #[test]
    fn ascii_tokens() {
        let t = "; FBX 7.4.0 project file\nFBXHeaderExtension:  {\n\tFBXVersion: 7400\n}\nObjects:  {\n\tGeometry: 1, \"Geometry::a\", \"Mesh\" {\n\t\tVertices: *3 {\n\t\t\ta: 1,-2.5,3e1\n\t\t}\n\t\tShading: T\n\t}\n}\n";
        let d = Ascii::new(t).document().unwrap();
        let g = &d.child("Objects").unwrap().children[0];
        assert_eq!(g.arr("Vertices").unwrap(), vec![1.0, -2.5, 30.0]);
        assert_eq!(object_name(g.props[1].as_str().unwrap()), "a");
    }
}
