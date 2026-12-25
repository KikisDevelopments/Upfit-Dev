//! Render-side scene: one flattened world-space VB/IB with draw ranges per (node, sub-mesh),
//! the node tree (with LOD tags and mesh info), materials (shader, texture slots, params,
//! display heuristics) and texture metadata.
//!
//! Two sources:
//! * `.z3d` -> `upfit_z3d` -> [`upfit_scene::Scene`] -> [`from_scene`] (the real path)
//! * `.glb` via the `gltf` crate (kept for the exported previews).
//!
//! ZModeler space is mirrored on X when flattening so the view matches the glTF exports
//! (and the game): positions/normals get `x = -x`; culling is off, so winding doesn't matter.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use glam::{Mat3, Mat4, Quat, Vec3};

use crate::textures::Prepared;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub nrm: [f32; 3],
    pub uv: [f32; 2],
    /// Vertex colour set 0 (RGBA8, white when absent).
    pub color: [u8; 4],
    /// UV channel 2 (channel 1 when the mesh has no other): the livery preview reads it.
    pub uv2: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatKind {
    Opaque,
    Glass,
    Emissive,
}

/// LOD tag of a node (own slot or inherited from the nearest tagged ancestor).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LodTag {
    L(u8),
    Col,
    Other(u32),
}

impl LodTag {
    pub fn label(&self) -> String {
        match self {
            LodTag::L(k) => format!("L{k}"),
            LodTag::Col => "COL".into(),
            LodTag::Other(m) => format!("M{m:#x}"),
        }
    }
    fn from_scene(l: &upfit_scene::LodSlot) -> Option<Self> {
        use upfit_scene::LodLevel;
        match l.level {
            LodLevel::None => None,
            LodLevel::L(k) => Some(LodTag::L(k)),
            LodLevel::Collision => Some(LodTag::Col),
            LodLevel::Other(m) => Some(LodTag::Other(m)),
        }
    }
    /// "vertex L2" / "bonnet_L2" / "body [COL]" style suffixes (GLB exports carry no slot masks).
    pub fn from_name(name: &str) -> Option<Self> {
        let n = name.trim();
        if n.to_ascii_uppercase().contains("[COL]") {
            return Some(LodTag::Col);
        }
        let b = n.as_bytes();
        if b.len() >= 3 && matches!(b[b.len() - 3], b' ' | b'_') && (b[b.len() - 2] == b'L' || b[b.len() - 2] == b'l') {
            let d = b[b.len() - 1];
            if d.is_ascii_digit() && d <= b'4' {
                return Some(LodTag::L(d - b'0'));
            }
        }
        None
    }
}

/// Viewport LOD filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LodFilter {
    L(u8),
    All,
}

impl LodFilter {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_lowercase();
        if s == "all" {
            return Some(LodFilter::All);
        }
        let d = s.strip_prefix('l').unwrap_or(&s);
        d.parse::<u8>().ok().filter(|k| *k <= 4).map(LodFilter::L)
    }
    pub fn label(&self) -> String {
        match self {
            LodFilter::L(k) => format!("L{k}"),
            LodFilter::All => "All".into(),
        }
    }
    pub fn shows(&self, tag: Option<LodTag>) -> bool {
        match (self, tag) {
            (_, None) => true,
            (LodFilter::All, _) => true,
            (LodFilter::L(k), Some(LodTag::L(j))) => *k == j,
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct TexSlot {
    /// "diffuse", "normal", "specular", ...
    pub slot: String,
    pub name: String,
    /// Index into [`Scene::textures`] when the texture is embedded.
    pub texture: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct Material {
    pub name: String,
    pub shader: String,
    pub kind: MatKind,
    /// Display colour, linear RGB (untextured fallback).
    pub color: [f32; 3],
    pub alpha: f32,
    /// 0..1 glossiness (spec power + strength)
    pub gloss: f32,
    /// Linear emissive colour (only for MatKind::Emissive).
    pub emissive: [f32; 3],
    pub tris: u32,
    pub slots: Vec<TexSlot>,
    pub params: Vec<(String, String)>,
    /// Embedded diffuse texture (index into [`Scene::textures`]) used for rendering.
    pub diffuse: Option<usize>,
    /// Multiplier applied to the diffuse map (paint colour for paint shaders, else white).
    pub tint: [f32; 3],
    /// Alpha-test the diffuse map (decal / cutout shaders).
    pub cutout: bool,
    /// The shader draws in an alpha or decal bucket in game (vanilla shader table,
    /// `upfit-rage/data/shader_rules.json`): with a texture, its texels are solid / see-through
    /// by the texture's alpha, as a layer over the surface under it.
    pub alpha_layer: bool,
    /// `diffuse` is a livery preview, sampled with UV channel 2
    pub on_uv2: bool,
    /// Normal / specular map use, from the shader's own sampler list
    /// (`shader_rules.json`) and the material's parameters.
    pub detail: Detail,
}

/// What the viewport's "Detail maps" shading uses for a material.
#[derive(Clone, Debug)]
pub struct Detail {
    /// normal map (the shader has `bumpsampler` and the slot holds an embedded texture)
    pub normal: Option<usize>,
    /// specular map (the shader has `SpecSampler`)
    pub spec: Option<usize>,
    /// `bumpiness` (1 when the shader has none)
    pub bump: f32,
    /// `specMapIntMask`: weights of the spec map's r, g, b for the intensity
    pub spec_mask: [f32; 3],
    /// `specularIntensityMult` (1 when absent)
    pub spec_mult: f32,
    /// the diffuse slot holds a placeholder (4x4 or smaller, e.g. vehshare `black.dds`): shade
    /// from the material colour instead of the texture
    pub placeholder: bool,
}

impl Default for Detail {
    fn default() -> Self {
        Detail { normal: None, spec: None, bump: 1.0, spec_mask: [1.0, 0.0, 0.0], spec_mult: 1.0, placeholder: false }
    }
}

/// The detail-map setup of a material, from the vanilla shader table (which samplers
/// / parameters the shader has) and the material's own parameter values.
fn detail_of(shader: &str, slots: &[TexSlot], params: &[(String, String)], textures: &[TexInfo], diffuse: Option<usize>) -> Detail {
    let rule = upfit_rage::validate::catalog::Catalog::get().shader(upfit_rage::joaat(&shader.to_lowercase()));
    let has = |p: &str| rule.is_some_and(|r| r.params.iter().any(|x| x.name.eq_ignore_ascii_case(p)));
    let num = |p: &str| -> Option<Vec<f32>> {
        params.iter().find(|(k, _)| k.eq_ignore_ascii_case(p)).map(|(_, v)| v.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<f32>>()).filter(|v| !v.is_empty())
    };
    let tex = |slot: &str| slots.iter().find(|s| s.slot == slot).and_then(|s| s.texture).filter(|t| textures[*t].prepared.is_some() || textures[*t].on_gpu);
    let mut d = Detail::default();
    if has("bumpsampler") {
        d.normal = tex("normal");
        d.bump = num("bumpiness").map(|v| v[0]).unwrap_or(1.0).clamp(0.0, 4.0);
    }
    if has("SpecSampler") {
        d.spec = tex("specular");
        if let Some(v) = num("specMapIntMask").filter(|v| v.len() >= 3) {
            d.spec_mask = [v[0], v[1], v[2]];
        }
        d.spec_mult = num("specularIntensityMult").map(|v| v[0]).unwrap_or(1.0).clamp(0.0, 4.0);
    }
    d.placeholder = diffuse.is_some_and(|t| textures.get(t).is_some_and(|x| x.width <= 4 && x.height <= 4));
    d
}

#[derive(Clone, Debug, Default)]
pub struct TexInfo {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub format: String,
    pub dictionary: String,
    /// Referenced as a diffuse slot by some material (only these are uploaded).
    pub diffuse_use: bool,
    /// Decoded data waiting for upload (taken by the uploader).
    pub prepared: Option<Prepared>,
    /// Upload path / problem ("BC3 native", "BC7 -> RGBA8 (CPU)", "unsupported: A8").
    pub note: String,
    pub on_gpu: bool,
    pub source_bytes: usize,
}

#[derive(Clone, Debug)]
pub struct Draw {
    pub node: usize,
    pub material: usize,
    pub first_index: u32,
    pub index_count: u32,
    pub min: Vec3,
    pub max: Vec3,
    /// (mesh, sub-mesh) of the document scene this draw renders (z3d/project sources).
    pub submesh: Option<(usize, usize)>,
}

#[derive(Clone, Debug, Default)]
pub struct MeshInfo {
    pub name: String,
    pub verts: u32,
    pub tris: u32,
    pub uv_sets: u32,
    pub color_sets: u32,
    pub tangents: bool,
    /// Bounds in the node's local space (source space).
    pub local_min: Vec3,
    pub local_max: Vec3,
    pub submeshes: u32,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub local: Mat4,
    pub world: Mat4,
    pub own_tris: u32,
    pub subtree_tris: u32,
    pub draws: Vec<usize>,
    pub has_mesh: bool,
    /// "Mesh", "Dummy", "Compound", "Layer", "Group", "Node"
    pub kind: &'static str,
    pub source_class: Option<String>,
    /// Own LOD slot (compound child) / name-derived tag.
    pub lod: Option<LodTag>,
    /// Raw slot mask when the source stores one.
    pub lod_mask: Option<u32>,
    /// Effective LOD (own or nearest tagged ancestor).
    pub eff_lod: Option<LodTag>,
    pub mesh: Option<MeshInfo>,
    pub props: Vec<(String, String)>,
}

pub struct Scene {
    #[allow(dead_code)]
    pub path: PathBuf,
    pub file_name: String,
    /// "z3d" | "glb"
    pub source: &'static str,
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    pub materials: Vec<Material>,
    pub textures: Vec<TexInfo>,
    pub draws: Vec<Draw>,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub min: Vec3,
    pub max: Vec3,
    pub total_tris: u32,
    pub has_vertex_colors: bool,
    /// LOD tags present (sorted), for the toolbar.
    pub lods: Vec<LodTag>,
    /// (stage, ms) timings of the load pipeline.
    pub timings: Vec<(String, f64)>,
    pub load_ms: f64,
    /// The editable document (z3d / project sources; None for GLB previews). Materials editor
    /// edits go here (through `upfit_scene::edit::History`); render materials are derived.
    pub doc: Option<upfit_scene::Scene>,
    /// Material count of the document (render materials = these + the synthetic default).
    pub doc_materials: usize,
    /// The open project when loaded from a `.upfit` folder (handed to the app state; the app
    /// journals every edit into it).
    pub project: Option<upfit_project::Project>,
    /// Journal entries replayed on open (unsaved edits recovered after a crash).
    pub journal_replayed: usize,
    /// Mesh face id (triangle index in the node's document mesh) of every flattened triangle
    /// (`indices[3t..3t+3]`); empty for GLB previews (no document, no polygon selection).
    pub tri_face: Vec<u32>,
    /// First flattened vertex of each node's mesh (`vertices[vbase + k]` = mesh vertex k, world).
    pub vbase: Vec<Option<u32>>,
}

fn srgb(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
fn srgb3(r: f32, g: f32, b: f32) -> [f32; 3] {
    [srgb(r), srgb(g), srgb(b)]
}

/// Display-colour heuristic for untextured materials: derived from the GTA shader name +
/// material name (+ diffuse texture name only; dirt slots are usually `black.dds`).
fn classify(
    name: &str,
    shader: &str,
    tex_hint: &str,
    blend: bool,
    base: [f32; 4],
    emissive_factor: [f32; 3],
) -> (MatKind, [f32; 3], f32, f32, [f32; 3]) {
    let n = name.to_lowercase();
    let s = shader.to_lowercase();
    let all = format!("{n} {s} {}", tex_hint.to_lowercase());
    let has = |k: &str| all.contains(k);
    // "red" as a whole word ("shared", "tired" are not red)
    let word = |k: &str| all.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == k);
    let red = has("taillight") || has("brake") || word("red");
    let amber = has("indicator") || has("amber") || has("orange");
    let blue = has("blue");

    if s.contains("lightsemissive") {
        let e = if red {
            [1.0, 0.08, 0.04]
        } else if amber {
            [1.0, 0.45, 0.05]
        } else if blue {
            [0.15, 0.35, 1.0]
        } else if emissive_factor.iter().any(|v| *v > 0.0) {
            srgb3(emissive_factor[0], emissive_factor[1], emissive_factor[2])
        } else {
            srgb3(1.0, 0.92, 0.8)
        };
        return (MatKind::Emissive, srgb3(0.9, 0.88, 0.85), 1.0, 0.8, e);
    }
    if blend || s.contains("glass") || has("glass") {
        let (c, a) = if red && !has("windows") {
            (srgb3(0.75, 0.05, 0.04), 0.55)
        } else if amber && !has("windows") {
            (srgb3(0.85, 0.4, 0.05), 0.5)
        } else if has("inner") || has("windows") || has("black") {
            (srgb3(0.06, 0.08, 0.10), 0.55)
        } else {
            (srgb3(0.55, 0.62, 0.68), 0.28)
        };
        return (MatKind::Glass, c, a, 1.0, [0.0; 3]);
    }
    let (c, gloss) = if s.contains("paint") || has("[paint:1]") {
        (srgb3(0.78, 0.79, 0.80), 0.85)
    } else if has("chrome") || has("silver") || has("hubcap") {
        (srgb3(0.72, 0.74, 0.77), 1.0)
    } else if s.contains("tire") || has("tyre") || has("rubber") {
        (srgb3(0.07, 0.07, 0.075), 0.15)
    } else if has("taillight") {
        (srgb3(0.55, 0.04, 0.03), 0.9)
    } else if has("black") {
        if has("gloss") {
            (srgb3(0.05, 0.05, 0.055), 0.9)
        } else {
            (srgb3(0.07, 0.07, 0.075), 0.35)
        }
    } else if has("plastic") || has("interior") || has("seat") || has("dash") {
        (srgb3(0.16, 0.16, 0.17), 0.3)
    } else if has("badge") || has("plate") || has("licenseplate") {
        (srgb3(0.78, 0.78, 0.80), 0.6)
    } else {
        // fall back to the source factor, toned down so 0.8 "untextured grey" reads as mid grey
        let f = 0.85;
        (srgb3(base[0] * f, base[1] * f, base[2] * f), 0.5)
    };
    (MatKind::Opaque, c, 1.0, gloss, [0.0; 3])
}

#[allow(clippy::too_many_arguments)]
fn make_material(
    name: String,
    shader: String,
    slots: Vec<TexSlot>,
    params: Vec<(String, String)>,
    blend: bool,
    base: [f32; 4],
    emissive_factor: [f32; 3],
    textures: &[TexInfo],
) -> Material {
    let diffuse_slot = slots.iter().find(|s| s.slot == "diffuse");
    let tex_hint = diffuse_slot.map(|s| s.name.as_str()).unwrap_or("");
    let (kind, color, alpha, gloss, emissive) = classify(&name, &shader, tex_hint, blend, base, emissive_factor);
    let sl = shader.to_lowercase();
    let diffuse = diffuse_slot.and_then(|s| s.texture).filter(|t| textures[*t].prepared.is_some() || textures[*t].on_gpu);
    // the paint colour multiplies the texture only on paint shaders / the primary
    // paint layer; other `[PAINT:n]` layers (dashboard dials: 2 / 4) keep their texture as is
    // (the editor does not know those colours and darkened the dials to black)
    let paint = sl.contains("paint") || name.to_lowercase().contains("[paint:1]");
    let tint = if paint && kind == MatKind::Opaque { color } else { [1.0; 3] };
    let bucket = upfit_rage::validate::catalog::Catalog::get().shader(upfit_rage::joaat(&sl)).and_then(|r| r.buckets.first().map(|b| b.0));
    // bucket 3 = cutout (alpha test, kept as before); 1 alpha / 2 decal = layers, emissive lights
    // included (vehicle_lightsemissive is an alpha-bucket shader: e.g. the reference car's button glow
    // texture is alpha 0 except the lit symbols, and used to cover the buttons as solid blocks)
    let alpha_layer = kind != MatKind::Glass && matches!(bucket, Some(1) | Some(2));
    let cutout = (sl.contains("decal") || sl.contains("cutout") || sl.contains("badges")) && !alpha_layer;
    let detail = detail_of(&shader, &slots, &params, textures, diffuse_slot.and_then(|s| s.texture));
    Material { name, shader, kind, color, alpha, gloss, emissive, tris: 0, slots, params, diffuse, tint, cutout, alpha_layer, on_uv2: false, detail }
}

/// Follow the blend state ZModeler stored in the .z3d material when there is one
/// (the shader-family rule stays the fallback, e.g. for .yft imports): "No alpha
/// blend" (One / Zero) draws opaque even when the texture has alpha; "Standard Alpha Blend"
/// (Source alpha / Inv. source alpha) on an opaque-kind material draws as a texture-alpha layer.
pub(crate) fn stored_blend(m: &mut Material, blend: Option<[u32; 3]>) {
    match blend {
        Some([2, 1, _]) if m.kind != MatKind::Glass => {
            m.alpha_layer = false;
            m.cutout = false;
        }
        Some([5, 6, _]) if m.kind == MatKind::Opaque => {
            m.alpha_layer = true;
            m.cutout = false;
        }
        _ => {}
    }
}

fn default_material() -> Material {
    Material {
        name: "<default>".into(),
        shader: String::new(),
        kind: MatKind::Opaque,
        color: srgb3(0.6, 0.6, 0.6),
        alpha: 1.0,
        gloss: 0.5,
        emissive: [0.0; 3],
        tris: 0,
        slots: vec![],
        params: vec![],
        diffuse: None,
        tint: [1.0; 3],
        cutout: false,
        alpha_layer: false,
        on_uv2: false,
        detail: Detail::default(),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Shared tail of both loaders: normals, subtree tris, effective LODs, bounds.
fn finish(mut s: Scene, order: &[usize]) -> Scene {
    for v in &mut s.vertices {
        let n = Vec3::from(v.nrm).normalize_or(Vec3::Y);
        v.nrm = n.into();
    }
    for &i in order.iter().rev() {
        let sum: u32 = s.nodes[i].children.iter().map(|c| s.nodes[*c].subtree_tris).sum();
        s.nodes[i].subtree_tris = s.nodes[i].own_tris + sum;
    }
    for &i in order {
        let inherited = s.nodes[i].parent.and_then(|p| s.nodes[p].eff_lod);
        s.nodes[i].eff_lod = s.nodes[i].lod.or(inherited);
    }
    let mut lods: Vec<LodTag> = s.nodes.iter().filter(|n| n.has_mesh).filter_map(|n| n.eff_lod).collect();
    lods.sort_by_key(|l| match l {
        LodTag::L(k) => *k as u32,
        LodTag::Col => 100,
        LodTag::Other(m) => 200 + *m,
    });
    lods.dedup();
    s.lods = lods;
    let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for d in &s.draws {
        min = min.min(d.min);
        max = max.max(d.max);
    }
    if s.draws.is_empty() {
        min = Vec3::splat(-1.0);
        max = Vec3::splat(1.0);
    }
    s.min = min;
    s.max = max;
    s.total_tris = (s.indices.len() / 3) as u32;
    s
}

/// Pre-order DFS from the roots.
pub(crate) fn dfs_order(nodes: &[Node], roots: &[usize]) -> Vec<usize> {
    let mut order = Vec::with_capacity(nodes.len());
    let mut stack: Vec<usize> = roots.iter().rev().copied().collect();
    while let Some(i) = stack.pop() {
        order.push(i);
        for c in nodes[i].children.iter().rev() {
            stack.push(*c);
        }
    }
    order
}

// ------------------------------------------------------------------------------------- z3d

/// Progress callback: (stage label, 0..1 overall fraction).
pub type Progress<'a> = &'a dyn Fn(&str, f32);

/// `.z3d` -> upfit_z3d -> upfit_scene::Scene -> render scene (+ decoded textures).
pub fn load_z3d(path: &Path, bc_supported: bool, progress: Progress) -> Result<Scene> {
    let t0 = Instant::now();
    let mut timings = vec![];
    let mut lap = {
        let mut t = Instant::now();
        move |timings: &mut Vec<(String, f64)>, label: &str| {
            timings.push((label.to_string(), t.elapsed().as_secs_f64() * 1000.0));
            t = Instant::now();
        }
    };
    progress("Reading file", 0.02);
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    lap(&mut timings, "read");
    progress("Inflating + parsing object graph", 0.12);
    let z = upfit_z3d::Z3dFile::from_bytes(&bytes, &path.to_string_lossy()).map_err(|e| anyhow::anyhow!("z3d: {e}"))?;
    drop(bytes);
    lap(&mut timings, "parse");
    progress("Decoding meshes, materials, textures", 0.40);
    let project = upfit_z3d::Project::load(&z);
    lap(&mut timings, "decode");
    progress("Building scene model", 0.55);
    let scene = upfit_z3d::project_to_scene(&z, &project);
    drop(project);
    drop(z);
    lap(&mut timings, "to_scene");
    progress("Decoding textures", 0.62);
    let mut s = from_scene(path, scene, bc_supported, &mut timings, progress)?;
    s.load_ms = t0.elapsed().as_secs_f64() * 1000.0;
    Ok(s)
}

fn slot_label(s: &upfit_scene::TextureSlot) -> String {
    use upfit_scene::TextureSlot as T;
    match s {
        T::Diffuse => "diffuse".into(),
        T::Diffuse2 => "diffuse2".into(),
        T::Normal => "normal".into(),
        T::Dirt => "dirt".into(),
        T::Specular => "specular".into(),
        T::Environment => "environment".into(),
        T::Other(b) => format!("slot {b:#x}"),
    }
}

/// Decode the DDS of every diffuse-used texture in parallel (scoped threads).
fn prepare_textures(src: &mut [upfit_scene::Texture], infos: &mut [TexInfo], bc_supported: bool) {
    let jobs: Vec<usize> = (0..infos.len()).filter(|i| infos[*i].diffuse_use && src[*i].dds.is_some()).collect();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8);
    let results: Vec<(usize, Result<Prepared>)> = std::thread::scope(|sc| {
        let chunks: Vec<Vec<usize>> = (0..threads).map(|t| jobs.iter().copied().skip(t).step_by(threads).collect()).collect();
        let src = &*src;
        let handles: Vec<_> = chunks
            .into_iter()
            .map(|c| {
                sc.spawn(move || {
                    c.into_iter()
                        .map(|i| (i, crate::textures::prepare(src[i].dds.as_deref().unwrap(), bc_supported)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    for (i, r) in results {
        match r {
            Ok(p) => {
                infos[i].note = p.path.clone();
                infos[i].prepared = Some(p);
            }
            Err(e) => infos[i].note = format!("not decoded: {e}"),
        }
    }
    for (i, t) in infos.iter_mut().enumerate() {
        if t.note.is_empty() {
            t.note = if src[i].dds.is_none() {
                format!("no DDS mapping for {}", t.format)
            } else {
                "not used as diffuse".into()
            };
        }
    }
}

/// [`Vertex::uv2`] of vertex `k`.
pub fn uv2_of(m: &upfit_scene::Mesh, k: usize) -> [f32; 2] {
    m.uvs.get(1).or(m.uvs.first()).and_then(|u| u.get(k)).copied().unwrap_or([0.0; 2])
}

/// Flatten an [`upfit_scene::Scene`] into render buffers.
pub fn from_scene(
    path: &Path,
    mut sc: upfit_scene::Scene,
    bc_supported: bool,
    timings: &mut Vec<(String, f64)>,
    progress: Progress,
) -> Result<Scene> {
    let mut t = Instant::now();
    let mut lap = |timings: &mut Vec<(String, f64)>, label: &str| {
        timings.push((label.to_string(), t.elapsed().as_secs_f64() * 1000.0));
        t = Instant::now();
    };
    // ---- textures (metadata + decode of diffuse-used ones)
    let mut textures: Vec<TexInfo> = sc
        .textures
        .iter()
        .map(|t| TexInfo {
            name: t.name.clone(),
            width: t.width,
            height: t.height,
            mips: t.mip_levels,
            format: t.format.clone(),
            dictionary: t.dictionary.clone(),
            source_bytes: t.dds.as_ref().map(|d| d.len()).unwrap_or(0),
            ..Default::default()
        })
        .collect();
    for m in &sc.materials {
        for r in &m.textures {
            // normal + specular maps are uploaded too (Detail maps shading)
            if matches!(r.slot, upfit_scene::TextureSlot::Diffuse | upfit_scene::TextureSlot::Normal | upfit_scene::TextureSlot::Specular) {
                if let Some(ti) = r.texture {
                    textures[ti].diffuse_use = true;
                }
            }
        }
    }
    prepare_textures(&mut sc.textures, &mut textures, bc_supported);
    lap(timings, "tex_decode");
    progress("Flattening geometry", 0.78);

    // ---- materials
    let mut materials: Vec<Material> = sc
        .materials
        .iter()
        .map(|m| {
            let slots = m
                .textures
                .iter()
                .map(|r| TexSlot { slot: slot_label(&r.slot), name: r.name.clone(), texture: r.texture })
                .collect();
            let base = m.base_color.unwrap_or([0.8, 0.8, 0.8, 1.0]);
            let mut mm = make_material(
                m.name.clone(),
                m.shader.clone().unwrap_or_default(),
                slots,
                m.params.clone(),
                false,
                base,
                [0.0; 3],
                &textures,
            );
            stored_blend(&mut mm, m.blend);
            mm
        })
        .collect();
    let default_mat = materials.len();
    materials.push(default_material());

    // ---- nodes
    let mut nodes: Vec<Node> = sc
        .nodes
        .iter()
        .map(|n| {
            use upfit_scene::NodeKind as K;
            let lod = n.lod.as_ref().and_then(LodTag::from_scene).or_else(|| LodTag::from_name(&n.name));
            Node {
                name: n.name.clone(),
                parent: n.parent,
                children: n.children.clone(),
                local: n.local,
                world: Mat4::IDENTITY,
                own_tris: 0,
                subtree_tris: 0,
                draws: vec![],
                has_mesh: n.mesh.is_some(),
                kind: match n.kind {
                    K::Layer => "Layer",
                    K::Group => "Group",
                    K::Dummy => "Dummy",
                    K::Mesh => "Mesh",
                    K::Compound => "Compound",
                },
                source_class: n.source_class.clone(),
                lod,
                lod_mask: n.lod.map(|l| l.mask),
                eff_lod: None,
                mesh: None,
                props: n.props.clone(),
            }
        })
        .collect();
    let roots = sc.roots.clone();
    let order = dfs_order(&nodes, &roots);
    let mirror = sc.space == upfit_scene::Space::ZModeler;
    let flip = if mirror { Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) } else { Mat4::IDENTITY };
    for &i in &order {
        let pw = nodes[i].parent.map(|p| nodes[p].world).unwrap_or(Mat4::IDENTITY);
        nodes[i].world = pw * nodes[i].local;
    }

    // ---- geometry
    let total_v: usize = order.iter().filter_map(|&i| sc.nodes[i].mesh).map(|m| sc.meshes[m].positions.len()).sum();
    let total_i: usize = order.iter().filter_map(|&i| sc.nodes[i].mesh).map(|m| sc.meshes[m].indices.len()).sum();
    let mut vertices: Vec<Vertex> = Vec::with_capacity(total_v);
    let _ = total_i;
    let mut vbase: Vec<Option<u32>> = vec![None; nodes.len()];
    let mut has_vc = false;
    for &ni in &order {
        let Some(mi) = sc.nodes[ni].mesh else { continue };
        let m = &sc.meshes[mi];
        let world = flip * nodes[ni].world;
        let nmat = Mat3::from_mat4(world).inverse().transpose();
        let base = vertices.len() as u32;
        let uv0 = m.uvs.first();
        let c0 = m.colors.first();
        has_vc |= c0.is_some();
        for (k, p) in m.positions.iter().enumerate() {
            let wp = world.transform_point3(Vec3::from(*p));
            let n = m
                .normals
                .as_ref()
                .and_then(|v| v.get(k))
                .map(|n| (nmat * Vec3::from(*n)).normalize_or_zero())
                .unwrap_or(Vec3::ZERO);
            vertices.push(Vertex {
                pos: wp.into(),
                nrm: n.into(),
                uv: uv0.and_then(|u| u.get(k)).copied().unwrap_or([0.0, 0.0]),
                color: c0.and_then(|c| c.get(k)).copied().unwrap_or([255; 4]),
                uv2: uv2_of(m, k),
            });
        }
        if m.normals.is_none() {
            for t in m.indices.as_chunks::<3>().0 {
                let [a, b, c] = [t[0] + base, t[1] + base, t[2] + base].map(|x| x as usize);
                let (pa, pb, pc) = (Vec3::from(vertices[a].pos), Vec3::from(vertices[b].pos), Vec3::from(vertices[c].pos));
                let f = (pb - pa).cross(pc - pa);
                for v in [a, b, c] {
                    vertices[v].nrm = (Vec3::from(vertices[v].nrm) + f).into();
                }
            }
        }
        let (lmin, lmax) = m.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
        nodes[ni].mesh = Some(MeshInfo {
            name: m.name.clone(),
            verts: m.positions.len() as u32,
            tris: (m.indices.len() / 3) as u32,
            uv_sets: m.uvs.len() as u32,
            color_sets: m.colors.len() as u32,
            tangents: m.tangents.is_some(),
            local_min: Vec3::from(lmin),
            local_max: Vec3::from(lmax),
            submeshes: m.submeshes.len() as u32,
        });
        vbase[ni] = Some(base);
    }
    // node.world in display (mirrored) space for the properties panel / framing
    if mirror {
        for n in &mut nodes {
            n.world = flip * n.world;
        }
    }
    lap(timings, "flatten");
    let s = Scene {
        path: path.to_path_buf(),
        file_name: file_name(path),
        source: "z3d",
        nodes,
        roots,
        materials,
        textures,
        draws: vec![],
        vertices,
        indices: vec![],
        min: Vec3::ZERO,
        max: Vec3::ZERO,
        total_tris: 0,
        has_vertex_colors: has_vc,
        lods: vec![],
        timings: std::mem::take(timings),
        load_ms: 0.0,
        doc_materials: sc.materials.len(),
        doc: None,
        tri_face: vec![],
        vbase,
        project: None,
        journal_replayed: 0,
    };
    let _ = default_mat;
    let mut s = s;
    s.flatten_draws(&sc, &crate::selection::FaceMap::new());
    let mut s = finish(s, &order);
    s.doc = Some(sc);
    s.apply_doc_materials(&PaintPreview::default());
    Ok(s)
}

// ------------------------------------------------------------------------------------- glb

pub fn load_glb(path: &Path) -> Result<Scene> {
    let t0 = Instant::now();
    let (doc, buffers, _images) = gltf::import(path).with_context(|| format!("reading {}", path.display()))?;
    let t_parse = t0.elapsed().as_secs_f64() * 1000.0;
    let t1 = Instant::now();

    // ---- materials
    let mut materials: Vec<Material> = Vec::new();
    for m in doc.materials() {
        let name = m.name().unwrap_or("<unnamed>").to_string();
        let mut shader = String::new();
        let mut slots = vec![];
        let mut params = vec![];
        if let Some(raw) = m.extras() {
            let v: serde_json::Value = serde_json::from_str(raw.get()).unwrap_or_default();
            shader = v.get("shader").and_then(|s| s.as_str()).unwrap_or("").to_string();
            if let Some(a) = v.get("textures").and_then(|t| t.as_array()) {
                for t in a {
                    slots.push(TexSlot {
                        slot: t.get("slot").and_then(|s| s.as_str()).unwrap_or("?").to_string(),
                        name: t.get("name").and_then(|s| s.as_str()).unwrap_or("").to_string(),
                        texture: None,
                    });
                }
            }
            let js = |x: &serde_json::Value| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string());
            if let Some(p) = v.get("params").and_then(|p| p.as_object()) {
                for (k, v) in p {
                    params.push((k.clone(), js(v)));
                }
            } else if let Some(a) = v.get("params").and_then(|p| p.as_array()) {
                for e in a {
                    if let Some(kv) = e.as_array() {
                        let s = |i: usize| kv.get(i).map(js).unwrap_or_default();
                        params.push((s(0), s(1)));
                    }
                }
            }
        }
        let blend = m.alpha_mode() == gltf::material::AlphaMode::Blend;
        let base = m.pbr_metallic_roughness().base_color_factor();
        materials.push(make_material(name, shader, slots, params, blend, base, m.emissive_factor(), &[]));
    }
    let default_mat = materials.len();
    materials.push(default_material());

    // ---- nodes (glTF node index == our node index)
    let gnodes: Vec<gltf::Node> = doc.nodes().collect();
    let mut nodes: Vec<Node> = gnodes
        .iter()
        .map(|n| {
            let name = n.name().map(str::to_string).unwrap_or_else(|| format!("node {}", n.index()));
            Node {
                lod: LodTag::from_name(&name),
                name,
                parent: None,
                children: n.children().map(|c| c.index()).collect(),
                local: Mat4::from_cols_array_2d(&n.transform().matrix()),
                world: Mat4::IDENTITY,
                own_tris: 0,
                subtree_tris: 0,
                draws: vec![],
                has_mesh: n.mesh().is_some(),
                kind: if n.mesh().is_some() { "Mesh" } else { "Node" },
                source_class: None,
                lod_mask: None,
                eff_lod: None,
                mesh: None,
                props: vec![],
            }
        })
        .collect();
    for i in 0..nodes.len() {
        for c in nodes[i].children.clone() {
            nodes[c].parent = Some(i);
        }
    }
    let roots: Vec<usize> = match doc.default_scene().or_else(|| doc.scenes().next()) {
        Some(s) => s.nodes().map(|n| n.index()).collect(),
        None => (0..nodes.len()).filter(|i| nodes[*i].parent.is_none()).collect(),
    };
    let order = dfs_order(&nodes, &roots);
    for &i in &order {
        let pw = nodes[i].parent.map(|p| nodes[p].world).unwrap_or(Mat4::IDENTITY);
        nodes[i].world = pw * nodes[i].local;
    }

    // ---- geometry: flatten into one world-space VB + u32 IB
    let mut vertices: Vec<Vertex> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut draws: Vec<Draw> = Vec::new();
    let mut has_vc = false;
    for &ni in &order {
        let gn = &gnodes[ni];
        let Some(mesh) = gn.mesh() else { continue };
        let world = nodes[ni].world;
        let nmat = Mat3::from_mat4(world).inverse().transpose();
        // ZModeler meshes share one vertex accessor across primitives -> cache base vertex
        let mut base_cache: HashMap<(usize, Option<usize>), u32> = HashMap::new();
        let mut info = MeshInfo { name: mesh.name().unwrap_or("").to_string(), ..Default::default() };
        let (mut lmin, mut lmax) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for prim in mesh.primitives() {
            if prim.mode() != gltf::mesh::Mode::Triangles {
                continue;
            }
            let Some(pos_acc) = prim.get(&gltf::Semantic::Positions) else { continue };
            let nrm_acc = prim.get(&gltf::Semantic::Normals).map(|a| a.index());
            let reader = prim.reader(|b| Some(&buffers[b.index()]));
            let key = (pos_acc.index(), nrm_acc);
            let base = if let Some(b) = base_cache.get(&key) {
                *b
            } else {
                let b = vertices.len() as u32;
                let pos: Vec<[f32; 3]> = reader.read_positions().map(|p| p.collect()).unwrap_or_default();
                let nrm: Option<Vec<[f32; 3]>> = reader.read_normals().map(|n| n.collect());
                let uv: Option<Vec<[f32; 2]>> = reader.read_tex_coords(0).map(|t| t.into_f32().collect());
                let col: Option<Vec<[u8; 4]>> = reader.read_colors(0).map(|c| c.into_rgba_u8().collect());
                has_vc |= col.is_some();
                info.verts += pos.len() as u32;
                info.uv_sets =
                    info.uv_sets.max((0..4).filter(|k| prim.get(&gltf::Semantic::TexCoords(*k)).is_some()).count() as u32);
                info.color_sets = info.color_sets.max(col.is_some() as u32);
                info.tangents |= prim.get(&gltf::Semantic::Tangents).is_some();
                for (k, p) in pos.iter().enumerate() {
                    lmin = lmin.min(Vec3::from(*p));
                    lmax = lmax.max(Vec3::from(*p));
                    let wp = world.transform_point3(Vec3::from(*p));
                    let n = nrm
                        .as_ref()
                        .and_then(|v| v.get(k))
                        .map(|n| (nmat * Vec3::from(*n)).normalize_or_zero())
                        .unwrap_or(Vec3::ZERO);
                    vertices.push(Vertex {
                        pos: wp.into(),
                        nrm: n.into(),
                        uv: uv.as_ref().and_then(|u| u.get(k)).copied().unwrap_or([0.0; 2]),
                        color: col.as_ref().and_then(|c| c.get(k)).copied().unwrap_or([255; 4]),
                        uv2: uv.as_ref().and_then(|u| u.get(k)).copied().unwrap_or([0.0; 2]),
                    });
                }
                base_cache.insert(key, b);
                b
            };
            let vcount = vertices.len() as u32 - base;
            let idx: Vec<u32> = match reader.read_indices() {
                Some(i) => i.into_u32().collect(),
                None => (0..vcount).collect(),
            };
            if idx.len() < 3 {
                continue;
            }
            let first = indices.len() as u32;
            let mut mn = Vec3::splat(f32::MAX);
            let mut mx = Vec3::splat(f32::MIN);
            for &i in &idx {
                let v = base + i;
                indices.push(v);
                let p = Vec3::from(vertices[v as usize].pos);
                mn = mn.min(p);
                mx = mx.max(p);
            }
            if nrm_acc.is_none() {
                for t in idx.as_chunks::<3>().0 {
                    let [a, b, c] = [t[0] + base, t[1] + base, t[2] + base].map(|x| x as usize);
                    let (pa, pb, pc) = (Vec3::from(vertices[a].pos), Vec3::from(vertices[b].pos), Vec3::from(vertices[c].pos));
                    let fnrm = (pb - pa).cross(pc - pa);
                    for v in [a, b, c] {
                        vertices[v].nrm = (Vec3::from(vertices[v].nrm) + fnrm).into();
                    }
                }
            }
            let mat = prim.material().index().unwrap_or(default_mat);
            let tris = (idx.len() / 3) as u32;
            materials[mat].tris += tris;
            nodes[ni].own_tris += tris;
            info.tris += tris;
            info.submeshes += 1;
            nodes[ni].draws.push(draws.len());
            draws.push(Draw { node: ni, material: mat, first_index: first, index_count: idx.len() as u32, min: mn, max: mx, submesh: None });
        }
        if info.verts > 0 {
            info.local_min = lmin;
            info.local_max = lmax;
        }
        nodes[ni].mesh = Some(info);
    }
    let s = Scene {
        path: path.to_path_buf(),
        file_name: file_name(path),
        source: "glb",
        nodes,
        roots,
        materials,
        textures: vec![],
        draws,
        vertices,
        indices,
        min: Vec3::ZERO,
        max: Vec3::ZERO,
        total_tris: 0,
        has_vertex_colors: has_vc,
        lods: vec![],
        timings: vec![("parse".into(), t_parse), ("flatten".into(), t1.elapsed().as_secs_f64() * 1000.0)],
        load_ms: 0.0,
        doc: None,
        doc_materials: 0,
        tri_face: vec![],
        vbase: vec![],
        project: None,
        journal_replayed: 0,
    };
    let mut s = finish(s, &order);
    s.load_ms = t0.elapsed().as_secs_f64() * 1000.0;
    Ok(s)
}

/// Load by extension (.z3d, .glb/.gltf, or a `<name>.upfit` project folder).
pub fn load_any(path: &Path, bc_supported: bool, progress: Progress) -> Result<Scene> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if ext == "upfit" || path.is_dir() {
        return load_project(path, bc_supported, progress);
    }
    match ext.as_str() {
        "z3d" => load_z3d(path, bc_supported, progress),
        "glb" | "gltf" => {
            progress("Parsing glTF", 0.1);
            load_glb(path)
        }
        _ => anyhow::bail!("unsupported file type: .{ext} (expected .z3d, .glb or a .upfit project folder)"),
    }
}

/// `<name>.upfit` project folder (upfit-project: journal replayed) -> render scene.
pub fn load_project(path: &Path, bc_supported: bool, progress: Progress) -> Result<Scene> {
    let t0 = Instant::now();
    progress("Opening project", 0.05);
    let (p, rep) = upfit_project::Project::open_with(path, upfit_project::OpenOptions::default()).map_err(|e| anyhow::anyhow!("project: {e}"))?;
    let mut timings = vec![("open".to_string(), t0.elapsed().as_secs_f64() * 1000.0)];
    if rep.replayed > 0 {
        log::warn!("{}: replayed {} unsaved journal entries", path.display(), rep.replayed);
    }
    // the app keeps the project open (journal-on-edit); the render scene gets its own copy
    let sc = p.scene().clone();
    progress("Decoding textures", 0.6);
    let mut s = from_scene(path, sc, bc_supported, &mut timings, progress)?;
    s.source = "project";
    s.journal_replayed = rep.replayed;
    s.project = Some(p);
    s.load_ms = t0.elapsed().as_secs_f64() * 1000.0;
    Ok(s)
}

/// Viewport colours of paint layers 1..7 (a test colour set; in game `carvariations.meta`
/// decides them). Linear RGB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaintPreview {
    pub layers: [[f32; 3]; 7],
}

/// Default test colours (sRGB): white primary, black secondary (a police two-tone), silver
/// pearl, dark wheels, (5 = not paintable: texture colour), dark interior/dash.
pub const LAYER_TEST_SRGB: [[f32; 3]; 7] = [[0.86, 0.87, 0.88], [0.05, 0.06, 0.08], [0.60, 0.63, 0.70], [0.20, 0.20, 0.22], [1.0, 1.0, 1.0], [0.16, 0.15, 0.14], [0.10, 0.10, 0.11]];

impl Default for PaintPreview {
    fn default() -> Self {
        PaintPreview { layers: LAYER_TEST_SRGB.map(|c| srgb3(c[0], c[1], c[2])) }
    }
}

/// Lower-case texture name as the exporter references it (path/extension stripped).
pub fn tex_key(n: &str) -> String {
    upfit_export::ytd::tex_name(n)
}

impl Scene {
    /// Rebuild the render materials of the document (shader, edited block, texture slots) and
    /// re-point every draw at its sub-mesh's current material. Preview mapping:
    /// matDiffuseColor paint layer -> test colour / literal RGB -> tint; emissiveMultiplier
    /// scales lit lenses (3.5 = vanilla default = 1x); DiffuseSampler of an edited material
    /// picks the project texture of that name. Returns texture indices that must be uploaded
    /// for the preview (newly referenced diffuse maps).
    pub fn apply_doc_materials(&mut self, pp: &PaintPreview) -> Vec<usize> {
        let Some(doc) = self.doc.as_ref() else { return vec![] };
        let n = doc.materials.len();
        let mut default = self.materials.pop().unwrap_or_else(default_material);
        default.tris = 0;
        let mut need = Vec::new();
        let mut mats = Vec::with_capacity(n + 1);
        for dm in &doc.materials {
            let slots: Vec<TexSlot> = dm.textures.iter().map(|r| TexSlot { slot: slot_label(&r.slot), name: r.name.clone(), texture: r.texture }).collect();
            let base = dm.base_color.unwrap_or([0.8, 0.8, 0.8, 1.0]);
            let shader = dm.shader.clone().unwrap_or_default();
            let mut m = make_material(dm.name.clone(), shader, slots, dm.params.clone(), false, base, [0.0; 3], &self.textures);
            stored_blend(&mut m, dm.blend);
            let block = upfit_export::material::effective_block(dm);
            let vec_of = |name: &str| {
                block.iter().find(|p| p.name.eq_ignore_ascii_case(name)).and_then(|p| match &p.value {
                    upfit_scene::ParamValue::Vectors(v) => v.first().copied(),
                    _ => None,
                })
            };
            // paint layer / literal tint
            if let Some(c) = vec_of("matDiffuseColor") {
                match upfit_export::paint::layer_of(c) {
                    Some(5) | None if c[0] == 2.0 => {}
                    Some(l) => {
                        let col = pp.layers[l as usize - 1];
                        if l != 5 && m.kind != MatKind::Emissive {
                            m.tint = col;
                            m.color = col;
                        }
                    }
                    None => {
                        let rgb = [c[0].clamp(0.0, 4.0), c[1].clamp(0.0, 4.0), c[2].clamp(0.0, 4.0)];
                        m.tint = [m.tint[0] * rgb[0], m.tint[1] * rgb[1], m.tint[2] * rgb[2]];
                        if m.kind == MatKind::Glass {
                            // glass renders its (dark) heuristic colour, not the map: show the tint's
                            // hue as a shift (a neutral grey such as ZModeler's 0.8 changes nothing)
                            let g = (rgb[0] + rgb[1] + rgb[2]) / 3.0;
                            m.color = [0, 1, 2].map(|k| (m.color[k] + (rgb[k] - g) * 0.5).max(0.0));
                        } else {
                            m.color = [m.color[0] * rgb[0], m.color[1] * rgb[1], m.color[2] * rgb[2]];
                        }
                    }
                }
            }
            if let Some(e) = vec_of("emissiveMultiplier") {
                if m.kind == MatKind::Emissive {
                    let k = (e[0] / 3.5).clamp(0.0, 8.0);
                    m.emissive = m.emissive.map(|x| x * k);
                }
            }
            // edited diffuse map: the project texture of that name (shared ones have no pixels here)
            if dm.shader_params.is_some() {
                let want = block.iter().find(|p| p.name.eq_ignore_ascii_case("DiffuseSampler")).and_then(|p| match &p.value {
                    upfit_scene::ParamValue::Texture(t) => t.clone(),
                    _ => None,
                });
                m.diffuse = want.and_then(|w| {
                    let k = tex_key(&w);
                    self.textures.iter().position(|t| tex_key(&t.name) == k)
                });
                if let Some(t) = m.diffuse {
                    if !self.textures[t].on_gpu && self.textures[t].prepared.is_none() {
                        need.push(t);
                    }
                }
            }
            mats.push(m);
        }
        mats.push(default);
        for d in &mut self.draws {
            if let Some((mi, si)) = d.submesh {
                let m = doc.meshes.get(mi).and_then(|x| x.submeshes.get(si)).map(|s| s.material).unwrap_or(n);
                d.material = m.min(n);
            }
            mats[d.material].tris += d.index_count / 3;
        }
        self.materials = mats;
        self.doc_materials = n;
        need.sort();
        need.dedup();
        need
    }

    /// Decode a document texture for the viewport (texture swap preview).
    pub fn prepare_texture(&mut self, ti: usize, bc_supported: bool) -> bool {
        let Some(dds) = self.doc.as_ref().and_then(|d| d.textures.get(ti)).and_then(|t| t.dds.as_ref()) else { return false };
        match crate::textures::prepare(dds, bc_supported) {
            Ok(p) => {
                self.textures[ti].note = p.path.clone();
                self.textures[ti].prepared = Some(p);
                self.textures[ti].diffuse_use = true;
                true
            }
            Err(e) => {
                self.textures[ti].note = format!("not decoded: {e}");
                false
            }
        }
    }
}

impl Scene {
    /// All node indices in the subtree rooted at `n` (inclusive).
    pub fn subtree(&self, n: usize) -> Vec<usize> {
        let mut out = vec![];
        let mut st = vec![n];
        while let Some(i) = st.pop() {
            out.push(i);
            st.extend(self.nodes[i].children.iter().copied());
        }
        out
    }

    /// Bounds of the visible draws under `n` (all draws when none is visible).
    pub fn subtree_bounds(&self, n: usize, visible: &[bool]) -> Option<(Vec3, Vec3)> {
        let acc = |only_visible: bool| {
            let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            let mut any = false;
            for i in self.subtree(n) {
                if only_visible && !visible.get(i).copied().unwrap_or(true) {
                    continue;
                }
                for d in &self.nodes[i].draws {
                    mn = mn.min(self.draws[*d].min);
                    mx = mx.max(self.draws[*d].max);
                    any = true;
                }
            }
            any.then_some((mn, mx))
        };
        acc(true).or_else(|| acc(false)).or_else(|| {
            let p = self.nodes[n].world.w_axis.truncate();
            Some((p - Vec3::splat(0.05), p + Vec3::splat(0.05)))
        })
    }

    /// (material index, tris) used anywhere under `n`.
    pub fn subtree_materials(&self, n: usize) -> Vec<(usize, u32)> {
        let mut m: Vec<(usize, u32)> = vec![];
        for i in self.subtree(n) {
            for d in &self.nodes[i].draws {
                let dr = &self.draws[*d];
                match m.iter_mut().find(|(k, _)| *k == dr.material) {
                    Some(e) => e.1 += dr.index_count / 3,
                    None => m.push((dr.material, dr.index_count / 3)),
                }
            }
        }
        m
    }

    pub fn decompose_local(&self, n: usize) -> (Vec3, Vec3, Vec3) {
        let (s, r, t): (Vec3, Quat, Vec3) = self.nodes[n].local.to_scale_rotation_translation();
        let (x, y, z) = r.to_euler(glam::EulerRot::XYZ);
        (t, Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees()), s)
    }

    /// (Re)build the flattened index buffer + draws from the document's sub-meshes (after a
    /// per-polygon material assign, or when faces are hidden). Vertices are untouched.
    /// `hidden` faces are left out (viewport-only hide/isolate).
    pub fn flatten_draws(&mut self, doc: &upfit_scene::Scene, hidden: &crate::selection::FaceMap) {
        let default_mat = self.materials.len() - 1;
        for m in &mut self.materials {
            m.tris = 0;
        }
        for n in &mut self.nodes {
            n.own_tris = 0;
            n.draws.clear();
        }
        self.indices.clear();
        self.draws.clear();
        self.tri_face.clear();
        let order = dfs_order(&self.nodes, &self.roots);
        for &ni in &order {
            let (Some(mi), Some(base)) = (doc.nodes.get(ni).and_then(|n| n.mesh), self.vbase.get(ni).copied().flatten()) else { continue };
            let m = &doc.meshes[mi];
            let hid = hidden.get(&ni);
            if let Some(info) = self.nodes[ni].mesh.as_mut() {
                info.tris = (m.indices.len() / 3) as u32;
                info.submeshes = m.submeshes.len() as u32;
            }
            for (smi, sm) in m.submeshes.iter().enumerate() {
                if sm.count < 3 {
                    continue;
                }
                let first = self.indices.len() as u32;
                let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                let f0 = sm.start / 3;
                for f in f0..f0 + sm.count / 3 {
                    if hid.is_some_and(|h| h.contains(&f)) {
                        continue;
                    }
                    for &ix in &m.indices[f as usize * 3..f as usize * 3 + 3] {
                        let v = base + ix;
                        self.indices.push(v);
                        let p = Vec3::from(self.vertices[v as usize].pos);
                        mn = mn.min(p);
                        mx = mx.max(p);
                    }
                    self.tri_face.push(f);
                }
                let count = self.indices.len() as u32 - first;
                if count == 0 {
                    continue;
                }
                let mat = if sm.material < default_mat { sm.material } else { default_mat };
                let tris = count / 3;
                self.materials[mat].tris += tris;
                self.nodes[ni].own_tris += tris;
                self.nodes[ni].draws.push(self.draws.len());
                self.draws.push(Draw { node: ni, material: mat, first_index: first, index_count: count, min: mn, max: mx, submesh: Some((mi, smi)) });
            }
        }
        for &i in order.iter().rev() {
            let sum: u32 = self.nodes[i].children.iter().map(|c| self.nodes[*c].subtree_tris).sum();
            self.nodes[i].subtree_tris = self.nodes[i].own_tris + sum;
        }
        self.total_tris = (self.indices.len() / 3) as u32;
    }

    /// Ray pick returning (draw index, mesh face id, distance); face ids need a document.
    pub fn pick_face(&self, origin: Vec3, dir: Vec3, visible: &[bool]) -> Option<(usize, u32, f32)> {
        let (di, t, dist) = self.pick_tri(origin, dir, visible)?;
        Some((di, self.tri_face.get(t as usize).copied().unwrap_or(t), dist))
    }

    /// Ray pick against visible draws. Returns (draw index, distance).
    #[allow(dead_code)]
    pub fn pick(&self, origin: Vec3, dir: Vec3, visible: &[bool]) -> Option<(usize, f32)> {
        self.pick_tri(origin, dir, visible).map(|(d, _, t)| (d, t))
    }

    /// Ray pick: (draw index, flattened triangle index, distance).
    pub fn pick_tri(&self, origin: Vec3, dir: Vec3, visible: &[bool]) -> Option<(usize, u32, f32)> {
        let inv = dir.recip();
        let mut best: Option<(usize, u32, f32)> = None;
        for (di, d) in self.draws.iter().enumerate() {
            if !visible[d.node] {
                continue;
            }
            let t1 = (d.min - origin) * inv;
            let t2 = (d.max - origin) * inv;
            let tmin = t1.min(t2).max_element();
            let tmax = t1.max(t2).min_element();
            if tmax < tmin.max(0.0) {
                continue;
            }
            if let Some((_, _, bt)) = best {
                if tmin > bt {
                    continue;
                }
            }
            let ix = &self.indices[d.first_index as usize..(d.first_index + d.index_count) as usize];
            for (k, t) in ix.as_chunks::<3>().0.iter().enumerate() {
                let a = Vec3::from(self.vertices[t[0] as usize].pos);
                let b = Vec3::from(self.vertices[t[1] as usize].pos);
                let c = Vec3::from(self.vertices[t[2] as usize].pos);
                if let Some(dist) = ray_tri(origin, dir, a, b, c) {
                    if best.is_none_or(|(_, _, bt)| dist < bt) {
                        best = Some((di, d.first_index / 3 + k as u32, dist));
                    }
                }
            }
        }
        best
    }
}

fn ray_tri(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let e1 = b - a;
    let e2 = c - a;
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 0.0).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;

    use crate::samples::file as sample;
    fn noprog(_: &str, _: f32) {}

    #[test]
    fn loads_car_glb_and_picks_center() {
        let Some(p) = sample("car.glb") else { return };
        let s = load_glb(&p).unwrap();
        assert_eq!(s.total_tris, 185_795);
        assert_eq!(s.draws.len(), 336);
        let mut cam = Camera::default();
        cam.radius = ((s.max - s.min).length() * 0.5).max(1e-4);
        cam.frame(s.min, s.max, 1.0);
        let (o, d) = cam.ray(0.0, 0.0, 1.0);
        let vis = vec![true; s.nodes.len()];
        assert!(s.pick(o, d, &vis).is_some(), "centre ray should hit the car");
        assert!(s.pick(o, -d, &vis).is_none());
    }

    /// Face pick returns the document face under the ray; per-polygon assign +
    /// re-flatten keeps the render draws consistent with the document sub-meshes, hidden faces
    /// drop out of the draws and the pick.
    #[test]
    fn face_pick_reflatten_and_hidden_faces() {
        let Some(p) = sample("car.z3d") else { return };
        let mut s = load_z3d(&p, false, &noprog).unwrap();
        let total = s.total_tris;
        let vis = vec![true; s.nodes.len()];
        let doc = s.doc.clone().unwrap();
        // aim at the centroid of a face of a big mesh node, from outside along its normal
        let (n, _) = s.nodes.iter().enumerate().filter(|(i, x)| x.own_tris > 0 && s.vbase[*i].is_some()).max_by_key(|(_, x)| x.own_tris).unwrap();
        let m = &doc.meshes[doc.nodes[n].mesh.unwrap()];
        let base = s.vbase[n].unwrap();
        let f = (m.indices.len() / 3 / 2) as u32;
        let pos = |k: usize| Vec3::from(s.vertices[(base + m.indices[f as usize * 3 + k]) as usize].pos);
        let (a, b, c) = (pos(0), pos(1), pos(2));
        let centre = (a + b + c) / 3.0;
        let nrm = (b - a).cross(c - a).normalize();
        let o = centre + nrm * 0.002;
        let hit = s.pick_face(o, -nrm, &vis).expect("ray hits");
        assert_eq!(s.draws[hit.0].node, n);
        assert_eq!(hit.1, f, "picked face id is the document face");
        // hide that face: it leaves the draws and the ray passes it
        let mut hidden = crate::selection::FaceMap::new();
        hidden.insert(n, [f].into_iter().collect());
        s.flatten_draws(&doc, &hidden);
        assert_eq!(s.total_tris, total - 1);
        assert_ne!(s.pick_face(o, -nrm, &vis).map(|h| (s.draws[h.0].node, h.1)), Some((n, f)));
        // assign that face to another material and re-flatten: draw triangles per material follow
        let mi = doc.nodes[n].mesh.unwrap();
        let target = (0..doc.materials.len()).find(|&k| !m.submeshes.iter().any(|x| x.material == k)).unwrap_or(0);
        let mut doc2 = doc.clone();
        let e = upfit_scene::edit_faces::set_face_material(&doc2, mi, &[f].into_iter().collect(), target).unwrap().unwrap();
        upfit_scene::edit::SceneEdit::SetFaceMaterial(Box::new(e.clone())).apply(&mut doc2).unwrap();
        s.flatten_draws(&doc2, &crate::selection::FaceMap::new());
        assert_eq!(s.total_tris, total);
        assert!(s.draws.iter().any(|d| d.node == n && d.material == target && d.index_count == 3));
        let moved = e.moved_after().start;
        let hit = s.pick_face(o, -nrm, &vis).unwrap();
        assert_eq!((s.draws[hit.0].node, hit.1, s.draws[hit.0].material), (n, moved, target));
    }

    #[test]
    fn lightbar_glb_materials_classified() {
        let Some(p) = sample("basevertex.glb") else { return };
        let s = load_glb(&p).unwrap();
        let kinds: Vec<MatKind> = s.materials.iter().filter(|m| m.tris > 0).map(|m| m.kind).collect();
        assert!(kinds.contains(&MatKind::Emissive));
        assert!(kinds.contains(&MatKind::Glass));
        assert!(kinds.contains(&MatKind::Opaque));
    }

    #[test]
    fn lightbar_z3d_textured_and_lods() {
        let Some(p) = sample("basevertex.z3d") else { return };
        for bc in [true, false] {
            let s = load_z3d(&p, bc, &noprog).unwrap();
            assert!(s.total_tris > 0);
            assert!(s.materials.iter().any(|m| m.diffuse.is_some()), "some material should be textured");
            assert!(
                s.textures.iter().filter(|t| t.diffuse_use).all(|t| t.prepared.is_some()),
                "{:?}",
                s.textures.iter().map(|t| (&t.name, &t.note)).collect::<Vec<_>>()
            );
            assert!(s.lods.contains(&LodTag::L(0)), "{:?}", s.lods);
        }
    }

    #[test]
    fn sample_car_z3d_matches_glb_l0() {
        let (Some(p), Some(g)) = (sample("car.z3d"), sample("car.glb")) else { return };
        let s = load_z3d(&p, true, &noprog).unwrap();
        let glb = load_glb(&g).unwrap();
        let l0 = LodFilter::L(0);
        let tris_l0: u32 = s.draws.iter().filter(|d| l0.shows(s.nodes[d.node].eff_lod)).map(|d| d.index_count / 3).sum();
        eprintln!("z3d: {} tris total, {} at L0; lods {:?}; timings {:?}", s.total_tris, tris_l0, s.lods, s.timings);
        assert_eq!(tris_l0, glb.total_tris, "L0 triangles must equal the L0 GLB export");
        // mirrored into glTF space: bounds agree
        assert!((s.min - glb.min).abs().max_element() < 0.1, "{:?} vs {:?}", s.min, glb.min);
    }

    /// Materials editor preview path: document edits re-derive the render
    /// materials (paint layer -> test colour, emissive scale, texture swap) and assignment
    /// edits re-point the draws.
    #[test]
    fn doc_edits_drive_render_materials() {
        use upfit_scene::edit::{History, SceneEdit};
        let Some(p) = sample("basevertex.z3d") else { return };
        let mut s = load_z3d(&p, true, &noprog).unwrap();
        let pp = PaintPreview::default();
        let doc = s.doc.as_ref().unwrap();
        assert_eq!(s.doc_materials, doc.materials.len());
        assert_eq!(s.materials.len(), doc.materials.len() + 1);
        let d0 = s.draws.iter().position(|d| d.submesh.is_some()).unwrap();
        let (mi, si) = s.draws[d0].submesh.unwrap();
        let m = s.draws[d0].material;
        let mut h = History::new();
        // paint layer 2 on the draw's material -> secondary test colour
        let from = Box::new(doc.materials[m].clone());
        let mut to = upfit_export::material::retemplate(&from, "vehicle_paint1").unwrap();
        to.set_param_value("matDiffuseColor", upfit_scene::ParamValue::Vectors(vec![[2.0, 2.0, 2.0, 0.0]]));
        h.apply(s.doc.as_mut().unwrap(), SceneEdit::SetMaterial { index: m, from, to: Box::new(to) }).unwrap();
        s.apply_doc_materials(&pp);
        assert_eq!(s.materials[m].tint, pp.layers[1]);
        // duplicate + assign the draw's sub-mesh to the copy
        let n = s.doc.as_ref().unwrap().materials.len();
        let dup = Box::new(s.doc.as_ref().unwrap().materials[m].clone());
        let e = SceneEdit::Batch { label: "dup".into(), edits: vec![SceneEdit::AddMaterial { index: n, material: dup }, SceneEdit::SetSubmeshMaterial { mesh: mi, submesh: si, from: m, to: n }] };
        h.apply(s.doc.as_mut().unwrap(), e).unwrap();
        s.apply_doc_materials(&pp);
        assert_eq!(s.draws[d0].material, n);
        assert_eq!(s.materials.len(), n + 2, "doc materials + <default>");
        assert!(s.materials[n].tris > 0);
        // undo both -> original assignment and colour
        h.undo(s.doc.as_mut().unwrap()).unwrap();
        h.undo(s.doc.as_mut().unwrap()).unwrap();
        s.apply_doc_materials(&pp);
        assert_eq!(s.draws[d0].material, m);
        assert_eq!(s.materials.len(), n + 1);
    }

    #[test]
    fn lod_parsing() {
        assert_eq!(LodTag::from_name("vertex L2"), Some(LodTag::L(2)));
        assert_eq!(LodTag::from_name("bonnet_L3"), Some(LodTag::L(3)));
        assert_eq!(LodTag::from_name("wheelmesh_lf_l1"), Some(LodTag::L(1)));
        assert_eq!(LodTag::from_name("body [COL]"), Some(LodTag::Col));
        assert_eq!(LodTag::from_name("chassis"), None);
        assert_eq!(LodFilter::parse("l3"), Some(LodFilter::L(3)));
        assert_eq!(LodFilter::parse("ALL"), Some(LodFilter::All));
        assert!(LodFilter::L(0).shows(None));
        assert!(!LodFilter::L(0).shows(Some(LodTag::Col)));
    }
}
