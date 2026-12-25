//! Model health panel: how heavy is this car compared with vanilla and what will
//! hurt in game - the app face of `upfit_export::health`.
//!
//! * **Where**: bottom dock tab "Health" next to Preflight (the bottom split grows to the
//!   Siren-pattern height while it is active). Preflight shows a one-line health chip that
//!   jumps here.
//! * **Header**: overall grade chip (A-D = worst finding, from the core), severe / warning /
//!   info counts, the core's stutter heuristic (labelled as one), Recompute, Auto, timing,
//!   Copy report (plain text), Save report… (JSON).
//! * **Left**: every finding sorted by severity (one line each, click = select / isolate).
//! * **Right**: cards per area - Geometry per LOD (triangles / vertices vs the vanilla median,
//!   small bar; missing lower LODs flagged with "auto-LOD is not built yet"), Buffers, Materials
//!   & shaders, Textures (table sortable by memory / name / size, flags), Bones, Extras, Sirens vs
//!   limit, Collision, Exported files. Each card lists its own findings with measured /
//!   reference numbers and the plain-language line (source in the tooltip).
//! * **Selection**: a finding's subject maps to a scene node, a material or a texture
//!   ([`target_for`], unit-tested); clicking selects it, turns Isolate on and frames it.
//! * **Lazy**: nothing is computed before the Health tab is shown once (the Preflight chip then
//!   says "open to compute"); from then on edits recompute automatically.
//! * **Compute**: off the UI thread (`upfit-health` thread). The document snapshot is copied on
//!   the UI thread in slices of <= ~4 ms (structure + meshes, then DDS bytes, big textures in
//!   24 MB chunks; the sample car: ~28 ms over 6 frames, longest slice ~6 ms instead of one 30-75 ms
//!   hitch), then the worker runs `export_vehicle` + `health_report_with_export` (file sizes,
//!   real buffers; ~1.5 s), falling back to `health_report` when the export fails. Auto-recompute
//!   600 ms after the last edit (debounced; a run in flight is never doubled - a newer revision
//!   reruns when it lands).

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use eframe::egui::{self, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, Vec2};
use upfit_export::health::{self as uh, Finding, Grade, HealthOptions, HealthReport, Severity};

use crate::app::{State, Tab};
use crate::theme::{ACCENT, BG_INPUT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};

#[allow(non_snake_case)]

fn GREEN() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x6A))

}
#[allow(non_snake_case)]
fn RED() -> Color32 {
    crate::theme::error_or(Color32::from_rgb(0xE5, 0x4B, 0x4B))
}
/// Debounce after the last edit before an automatic recompute.
const DEBOUNCE_MS: u128 = 600;

// ------------------------------------------------------------------------------ pure logic

/// Area card a finding belongs to (from its stable id prefix).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Area {
    Geometry,
    Buffers,
    Materials,
    Textures,
    Bones,
    Extras,
    Sirens,
    Collision,
    Files,
    Other,
}

impl Area {
    pub fn title(self) -> &'static str {
        match self {
            Area::Geometry => "GEOMETRY PER LOD",
            Area::Buffers => "BUFFERS",
            Area::Materials => "MATERIALS & SHADERS",
            Area::Textures => "TEXTURES",
            Area::Bones => "BONES",
            Area::Extras => "EXTRAS",
            Area::Sirens => "SIRENS",
            Area::Collision => "COLLISION",
            Area::Files => "EXPORTED FILES",
            Area::Other => "OTHER",
        }
    }
    pub fn short(self) -> &'static str {
        match self {
            Area::Geometry => "LOD",
            Area::Buffers => "BUFFER",
            Area::Materials => "SHADER",
            Area::Textures => "TEXTURE",
            Area::Bones => "BONES",
            Area::Extras => "EXTRAS",
            Area::Sirens => "SIRENS",
            Area::Collision => "COLLISION",
            Area::Files => "FILES",
            Area::Other => "OTHER",
        }
    }
}

/// Area of a finding id (`lod.l0.triangles`, `vb.size`, `tex.npot`, `shaders.count`, ...).
pub fn area_of(id: &str) -> Area {
    let id = id.to_ascii_lowercase();
    let head = id.split(['.', '_', '/']).next().unwrap_or("");
    match head {
        "lod" | "lods" | "geometry" | "geo" | "mesh" | "meshes" | "triangles" | "tris" | "vertices" => Area::Geometry,
        "vb" | "ib" | "buffer" | "buffers" | "vertex" | "index" | "geometries" => Area::Buffers,
        "mat" | "material" | "materials" | "shader" | "shaders" | "drawable" => Area::Materials,
        "tex" | "texture" | "textures" | "ytd" => Area::Textures,
        "bone" | "bones" | "rig" | "skeleton" => Area::Bones,
        "extra" | "extras" => Area::Extras,
        "siren" | "sirens" => Area::Sirens,
        "col" | "collision" | "bound" | "bounds" => Area::Collision,
        "file" | "files" | "yft" | "size" | "export" => Area::Files,
        "stutter" => Area::Other,
        _ => Area::Other,
    }
}

/// What a click on a finding selects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Node(usize),
    Material(usize),
    /// Texture name + the (first) material that uses it.
    Texture(String, Option<usize>),
    /// A whole LOD level (switch the viewport LOD).
    Lod(u8),
    None,
}

/// Names the mapping needs (from the app scene; separate so it is unit-testable).
#[derive(Clone, Debug, Default)]
pub struct Names {
    pub nodes: Vec<String>,
    /// Per node: LOD level (None = untagged) and own triangles (for findings without a subject).
    pub node_lod: Vec<Option<u8>>,
    pub node_tris: Vec<u32>,
    /// (material name, shader name, texture names)
    pub materials: Vec<(String, String, Vec<String>)>,
}

/// LOD level in an id like `lod.l2.triangles` / `lod.2.missing`.
pub fn lod_of(id: &str) -> Option<u8> {
    let id = id.to_ascii_lowercase();
    let mut parts = id.split('.');
    if parts.next()? != "lod" {
        return None;
    }
    let p = parts.next()?;
    p.trim_start_matches('l').parse::<u8>().ok().filter(|k| *k <= 4)
}

/// Map a finding to the thing to select. Subject first (texture / node / material / shader in
/// a buffer description `<file> <slot> #<geometry> <shader>`), then the LOD of `lod.*` ids.
pub fn target_for(id: &str, subject: Option<&str>, names: &Names) -> Target {
    let area = area_of(id);
    let find_node = |s: &str| names.nodes.iter().position(|n| n.eq_ignore_ascii_case(s));
    let find_mat = |s: &str| names.materials.iter().position(|m| m.0.eq_ignore_ascii_case(s));
    let find_shader = |s: &str| names.materials.iter().position(|m| m.1.eq_ignore_ascii_case(s));
    let tex_user = |s: &str| names.materials.iter().position(|m| m.2.iter().any(|t| t.eq_ignore_ascii_case(s)));
    if let Some(s) = subject.map(str::trim).filter(|s| !s.is_empty()) {
        match area {
            Area::Textures => return Target::Texture(s.to_string(), tex_user(s)),
            Area::Buffers | Area::Materials => {
                if let Some(m) = find_mat(s) {
                    return Target::Material(m);
                }
                // buffer description: try each word as a shader name, then as a node
                for w in s.split_whitespace().rev() {
                    if let Some(m) = find_shader(w) {
                        return Target::Material(m);
                    }
                }
                for w in s.split_whitespace() {
                    if let Some(n) = find_node(w) {
                        return Target::Node(n);
                    }
                }
            }
            _ => {
                if let Some(n) = find_node(s) {
                    return Target::Node(n);
                }
                if let Some(m) = find_mat(s) {
                    return Target::Material(m);
                }
                if tex_user(s).is_some() {
                    return Target::Texture(s.to_string(), tex_user(s));
                }
            }
        }
    }
    // no subject (the core reports totals): point at the heaviest mesh of the LOD / of L0
    let heaviest = |lod: Option<u8>| {
        (0..names.nodes.len())
            .filter(|&i| names.node_tris.get(i).copied().unwrap_or(0) > 0 && (lod.is_none() || names.node_lod.get(i).copied().flatten() == lod))
            .max_by_key(|&i| names.node_tris[i])
    };
    let lower = id.to_ascii_lowercase();
    match lod_of(id) {
        Some(l) if !lower.ends_with(".missing") => heaviest(Some(l)).map(Target::Node).unwrap_or(Target::Lod(l)),
        Some(l) => Target::Lod(l),
        None if matches!(area, Area::Buffers) => heaviest(Some(0)).or_else(|| heaviest(None)).map(Target::Node).unwrap_or(Target::None),
        None => Target::None,
    }
}

pub fn grade_color(g: Grade) -> Color32 {
    match g {
        Grade::A => GREEN(),
        Grade::B => ACCENT(),
        Grade::C => ORANGE(),
        Grade::D => RED(),
    }
}

pub fn sev_color(s: Severity) -> Color32 {
    match s {
        Severity::Info => TEXT_DIM(),
        Severity::Warning => ORANGE(),
        Severity::Severe => RED(),
    }
}

pub fn sev_label(s: Severity) -> &'static str {
    match s {
        Severity::Info => "INFO",
        Severity::Warning => "WARNING",
        Severity::Severe => "SEVERE",
    }
}

/// `185,795`
pub fn fmt_n(n: f64) -> String {
    let v = n.round() as i64;
    let s = v.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if v < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// Bytes: decimal MB (as the core's messages and the batch dialog), KiB below 1 MB (the
/// 256 KiB vertex-buffer rule reads as written).
pub fn fmt_bytes(b: f64) -> String {
    if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1024.0 {
        format!("{:.0} KiB", b / 1024.0)
    } else {
        format!("{b:.0} B")
    }
}

/// A finding's number in its unit (`bytes` -> MB/KB, counts with thousands separators).
pub fn fmt_value(v: f64, unit: &str) -> String {
    match unit {
        "bytes" | "byte" => fmt_bytes(v),
        "" | "count" => fmt_n(v),
        "ratio" => format!("{v:.2}×"),
        u if v.fract() != 0.0 && v.abs() < 100.0 => format!("{v:.2} {u}"),
        u => format!("{} {u}", fmt_n(v)),
    }
}

/// `measured 312,004 triangles · reference 120,000 (vanilla median)` - the line under a finding.
pub fn numbers_line(f: &Finding) -> String {
    if f.reference > 0.0 {
        format!("measured {} · reference {}", fmt_value(f.measured, &f.unit), fmt_value(f.reference, &f.unit))
    } else {
        format!("measured {}", fmt_value(f.measured, &f.unit))
    }
}

/// Plain-text report (fallback when the core's `text()` is empty).
pub fn text_report(r: &HealthReport) -> String {
    let core = r.text();
    if !core.trim().is_empty() {
        return core;
    }
    fallback_text(r)
}

/// The app's own plain-text rendering (used while the core's `text()` is empty).
pub fn fallback_text(r: &HealthReport) -> String {
    let mut s = format!("Upfit model health: {} (class {}) - grade {:?}\n", r.name, r.class, r.grade);
    s.push_str(&format!("{} severe, {} warnings, {} info\n", r.count(Severity::Severe), r.count(Severity::Warning), r.count(Severity::Info)));
    for l in &r.lods {
        s.push_str(&format!(
            "  L{}: {}\n",
            l.level,
            if l.present { format!("{} tris / {} verts (vanilla median {} / {})", fmt_n(l.triangles as f64), fmt_n(l.vertices as f64), fmt_n(l.median_triangles), fmt_n(l.median_vertices)) } else { "missing".into() }
        ));
    }
    s.push_str(&format!("  materials {}, shaders {}, bones {}, extras {}, sirens {}/{}, collision {} bounds / {} polys, textures {} ({})\n", r.materials, r.shaders, r.bones, r.extras.len(), r.sirens, r.siren_limit, r.collision.bounds, r.collision.polygons, r.textures.len(), fmt_bytes(r.texture_bytes as f64)));
    let mut fs: Vec<&Finding> = r.findings.iter().collect();
    fs.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.id.cmp(&b.id)));
    for f in fs {
        s.push_str(&format!("[{}] {}: {} ({}{})\n", sev_label(f.severity), f.id, f.message, numbers_line(f), f.subject.as_ref().map(|x| format!(", {x}")).unwrap_or_default()));
    }
    if !r.stutter.explanation.is_empty() {
        s.push_str(&format!("{}\n", r.stutter.explanation));
    }
    s
}

/// Texture table sort.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TexSort {
    #[default]
    Memory,
    Name,
    Size,
}

pub fn sort_textures(t: &mut [uh::TextureHealth], by: TexSort, desc: bool) {
    t.sort_by(|a, b| {
        let o = match by {
            TexSort::Memory => a.bytes.cmp(&b.bytes),
            TexSort::Name => a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()),
            TexSort::Size => (a.width as u64 * a.height as u64).cmp(&(b.width as u64 * b.height as u64)),
        };
        if desc {
            o.reverse()
        } else {
            o
        }
    });
}

/// Should an automatic recompute start now? (debounce: `quiet_ms` since the last change).
pub fn debounce_ready(changed: bool, quiet_ms: u128, running: bool) -> bool {
    changed && !running && quiet_ms >= DEBOUNCE_MS
}

// ------------------------------------------------------------------------------ state

type Done = (u64, Result<HealthReport, String>, Timing);

#[derive(Clone, Copy, Debug, Default)]
pub struct Timing {
    /// Longest UI-thread slice of the snapshot (ms), its total and frame count.
    pub clone_ms: f64,
    pub clone_total_ms: f64,
    pub clone_frames: usize,
    pub export_ms: f64,
    pub health_ms: f64,
    pub with_export: bool,
}

pub struct HealthUi {
    pub report: Option<HealthReport>,
    pub error: Option<String>,
    pub timing: Timing,
    /// Key of the document the report is for.
    key: Option<u64>,
    /// Key last seen + when it changed (debounce).
    seen: Option<(u64, Instant)>,
    running: Option<(u64, Receiver<Done>, Instant)>,
    snap: Option<Snap>,
    pub auto: bool,
    /// The Health tab has been shown (computing is lazy: nothing runs in the background before
    /// the user looks at it once; afterwards edits recompute automatically).
    pub wanted: bool,
    pub tex_sort: TexSort,
    pub tex_desc: bool,
    pub selected: Option<String>,
    pub log: Vec<String>,
    pub runs: u32,
    /// CLI: select this finding (id / subject substring) once a report exists.
    pub cli_select: Option<String>,
}

impl Default for HealthUi {
    fn default() -> Self {
        HealthUi { report: None, error: None, timing: Timing::default(), key: None, seen: None, running: None, snap: None, auto: true, wanted: false, tex_sort: TexSort::Memory, tex_desc: true, selected: None, log: vec![], runs: 0, cli_select: None }
    }
}

impl HealthUi {
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.snap.is_some()
    }
}

/// Document key: scene identity + edit revision.
fn doc_key(st: &State) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let s = st.scene.as_ref()?;
    let d = s.doc.as_ref()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.path.hash(&mut h);
    s.load_ms.to_bits().hash(&mut h);
    st.history.revision.hash(&mut h);
    d.nodes.len().hash(&mut h);
    d.materials.len().hash(&mut h);
    Some(h.finish())
}

fn model_name(st: &State) -> String {
    st.scene
        .as_ref()
        .and_then(|s| s.path.file_stem().map(|x| x.to_string_lossy().to_ascii_lowercase()))
        .unwrap_or_else(|| "vehicle".into())
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

/// A document snapshot built over several frames: cloning the sample car's
/// document in one go costs 30-75 ms on the UI thread (30 MB of DDS), so frame 1 clones
/// everything but the texture bytes and later frames copy the DDS data within a time budget.
struct Snap {
    key: u64,
    doc: upfit_scene::Scene,
    next_tex: usize,
    /// the frame that cloned the geometry is over
    started: bool,
    /// texture bytes copied so far (chunked copy of a large DDS)
    partial: Option<Vec<u8>>,
    /// slowest single item copy (ms, what)
    slowest: (f64, String),
    /// UI-thread milliseconds spent per frame (the max is what the report quotes)
    frame_ms: Vec<f64>,
}

/// Per-frame UI budget for copying texture bytes into the snapshot.
const SNAP_BUDGET_MS: f64 = 4.0;
/// Largest piece of a DDS copied in one go.
const SNAP_CHUNK: usize = 24 << 20;

/// Start a recompute: snapshot the document over a few frames, then export + measure on the
/// `upfit-health` worker thread.
pub fn recompute(st: &mut State, ctx: &egui::Context) {
    let Some(key) = doc_key(st) else { return };
    if st.health.running.is_some() || st.health.snap.as_ref().is_some_and(|s| s.key == key) {
        return;
    }
    let t0 = Instant::now();
    let d = st.scene.as_ref().and_then(|s| s.doc.as_ref()).unwrap();
    let doc = upfit_scene::Scene {
        name: d.name.clone(),
        space: d.space.clone(),
        nodes: d.nodes.clone(),
        roots: d.roots.clone(),
        meshes: Vec::with_capacity(d.meshes.len()),
        materials: d.materials.clone(),
        textures: d.textures.iter().map(|t| upfit_scene::Texture { name: t.name.clone(), dds: None, width: t.width, height: t.height, mip_levels: t.mip_levels, format: t.format.clone(), dictionary: t.dictionary.clone(), source_id: t.source_id }).collect(),
        props: d.props.clone(),
    };
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    st.health.log.push(format!("health snapshot: structure clone {ms:.1} ms ({} nodes, {} materials, {} props)", d.nodes.len(), d.materials.len(), d.props.len()));
    st.health.snap = Some(Snap { key, doc, next_tex: 0, started: false, partial: None, slowest: (0.0, String::new()), frame_ms: vec![ms] });
    advance_snapshot(st, ctx);
}

/// Copy texture bytes into the snapshot within the frame budget; spawn the worker when done.
fn advance_snapshot(st: &mut State, ctx: &egui::Context) {
    let Some(mut snap) = st.health.snap.take() else { return };
    if doc_key(st) != Some(snap.key) {
        // the document changed under the snapshot: the debounce starts a fresh one
        return;
    }
    let t0 = Instant::now();
    let src = st.scene.as_ref().and_then(|s| s.doc.as_ref()).unwrap();
    let first = !snap.started;
    snap.started = true;
    let already = if first { snap.frame_ms[0] } else { 0.0 };
    let mut copied = 0;
    // meshes first (vertex data, ~12 MB on the sample car), then the DDS bytes
    while snap.doc.meshes.len() < src.meshes.len() {
        let spent = already + t0.elapsed().as_secs_f64() * 1000.0;
        if copied > 0 && spent > SNAP_BUDGET_MS {
            break;
        }
        let ti = Instant::now();
        snap.doc.meshes.push(src.meshes[snap.doc.meshes.len()].clone());
        let ms = ti.elapsed().as_secs_f64() * 1000.0;
        if ms > snap.slowest.0 {
            snap.slowest = (ms, format!("mesh {} ({} verts)", src.meshes[snap.doc.meshes.len() - 1].name, src.meshes[snap.doc.meshes.len() - 1].positions.len()));
        }
        copied += 1;
    }
    while snap.doc.meshes.len() == src.meshes.len() && snap.next_tex < src.textures.len() {
        let spent = already + t0.elapsed().as_secs_f64() * 1000.0;
        // at least one texture per frame (progress), except on the frame that already paid
        // for cloning the geometry beyond the budget
        if (copied > 0 || (first && already > SNAP_BUDGET_MS)) && spent > SNAP_BUDGET_MS {
            break;
        }
        let ti = Instant::now();
        // big DDS (the samples' 4096 px 64-bit sign texture is 175 MB) are copied in 24 MB chunks
        let done = match &src.textures[snap.next_tex].dds {
            Some(d) if d.len() > SNAP_CHUNK => {
                let buf = snap.partial.get_or_insert_with(|| Vec::with_capacity(d.len()));
                let end = (buf.len() + SNAP_CHUNK).min(d.len());
                buf.extend_from_slice(&d[buf.len()..end]);
                if buf.len() == d.len() {
                    snap.doc.textures[snap.next_tex].dds = snap.partial.take();
                    true
                } else {
                    false
                }
            }
            d => {
                snap.doc.textures[snap.next_tex].dds = d.clone();
                true
            }
        };
        let ms = ti.elapsed().as_secs_f64() * 1000.0;
        if !done {
            copied += 1;
            if ms > snap.slowest.0 {
                snap.slowest = (ms, format!("24 MB chunk of {}", src.textures[snap.next_tex].name));
            }
            continue;
        }
        if ms > snap.slowest.0 {
            let t = &src.textures[snap.next_tex];
            snap.slowest = (ms, format!("texture {} ({} KB)", t.name, t.dds.as_ref().map(|d| d.len() / 1024).unwrap_or(0)));
        }
        snap.next_tex += 1;
        copied += 1;
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    if first {
        snap.frame_ms[0] += ms;
    } else {
        snap.frame_ms.push(ms);
    }
    if snap.next_tex < src.textures.len() || snap.doc.meshes.len() < src.meshes.len() {
        st.health.snap = Some(snap);
        ctx.request_repaint();
        return;
    }
    // snapshot complete: export + measure off the UI thread
    let key = snap.key;
    let frames = snap.frame_ms.len();
    st.health.log.push(format!("health snapshot slices (ms): {:?} (first = nodes/materials/props clone + meshes); slowest single copy {:.1} ms = {}", snap.frame_ms.iter().map(|x| (x * 10.0).round() / 10.0).collect::<Vec<_>>(), snap.slowest.0, snap.slowest.1));
    let clone_ms = snap.frame_ms.iter().copied().fold(0.0, f64::max);
    let clone_total: f64 = snap.frame_ms.iter().sum();
    let doc = snap.doc;
    let name = model_name(st);
    let (tx, rx) = mpsc::channel::<Done>();
    let ctx2 = ctx.clone();
    std::thread::Builder::new()
        .name("upfit-health".into())
        .spawn(move || {
            let opts = HealthOptions::default();
            let t = Instant::now();
            let ex = upfit_export::export_vehicle(&doc, &upfit_export::ExportOptions { name, ..Default::default() });
            let export_ms = t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            let (rep, with_export) = match &ex {
                Ok(x) => (uh::health_report_with_export(&doc, x, &opts), true),
                Err(_) => (uh::health_report(&doc, &opts), false),
            };
            let health_ms = t.elapsed().as_secs_f64() * 1000.0;
            let _ = tx.send((key, Ok(rep), Timing { clone_ms, clone_total_ms: clone_total, clone_frames: frames, export_ms, health_ms, with_export }));
            ctx2.request_repaint();
        })
        .expect("spawn health thread");
    st.health.running = Some((key, rx, Instant::now()));
}

/// Per frame: poll the worker, debounce automatic recomputes, CLI selection.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    // finished?
    let mut landed = None;
    if let Some((_, rx, _)) = &st.health.running {
        if let Ok(d) = rx.try_recv() {
            landed = Some(d);
        }
    }
    if let Some((key, r, timing)) = landed {
        let wall = st.health.running.take().map(|x| x.2.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0);
        st.health.runs += 1;
        match r {
            Ok(rep) => {
                st.health.log.push(format!(
                    "health run {}: grade {:?}, {} severe / {} warnings / {} info; doc snapshot on the UI thread: longest slice {:.1} ms ({:.1} ms over {} frames); export {:.0} ms + health {:.1} ms (worker), wall {:.0} ms, with export {}",
                    st.health.runs,
                    rep.grade,
                    rep.count(Severity::Severe),
                    rep.count(Severity::Warning),
                    rep.count(Severity::Info),
                    timing.clone_ms,
                    timing.clone_total_ms,
                    timing.clone_frames,
                    timing.export_ms,
                    timing.health_ms,
                    wall,
                    timing.with_export
                ));
                st.health.report = Some(rep);
                // the Preflight checks list shows the health findings too
                st.checks.dirty = true;
                st.health.error = None;
            }
            Err(e) => st.health.error = Some(e),
        }
        st.health.timing = timing;
        st.health.key = Some(key);
    }
    advance_snapshot(st, ctx);
    if st.args.tab.as_deref() == Some("health") || st.args.health_select.is_some() || st.args.health_save.is_some() {
        st.health.wanted = true;
    }
    if !st.health.wanted {
        return;
    }
    // debounce
    let Some(key) = doc_key(st) else { return };
    let now = Instant::now();
    match st.health.seen {
        Some((k, _)) if k == key => {}
        _ => st.health.seen = Some((key, now)),
    }
    let changed = st.health.key != Some(key);
    let quiet = st.health.seen.map(|(_, t)| now.duration_since(t).as_millis()).unwrap_or(0);
    // first report of a document: no debounce
    let first = st.health.key.is_none() || st.health.report.is_none();
    if st.health.auto && changed && (first && !st.health.busy() || debounce_ready(changed, quiet, st.health.busy())) {
        recompute(st, ctx);
    } else if st.health.auto && changed && st.health.running.is_none() {
        ctx.request_repaint_after(std::time::Duration::from_millis((DEBOUNCE_MS - quiet.min(DEBOUNCE_MS)) as u64 + 5));
    }
    if st.health.report.is_some() && !st.health.busy() {
        if let Some(q) = st.health.cli_select.take() {
            let hit = st.health.report.as_ref().and_then(|r| {
                let ql = q.to_ascii_lowercase();
                r.findings.iter().find(|f| f.id.eq_ignore_ascii_case(&q)).or_else(|| r.findings.iter().find(|f| f.id.to_ascii_lowercase().contains(&ql) || f.subject.as_deref().is_some_and(|s| s.to_ascii_lowercase().contains(&ql)))).cloned()
            });
            match hit {
                Some(f) => {
                    let msg = select_finding(st, &f);
                    st.health.log.push(format!("--health-select {q}: {} -> {msg}", f.id));
                }
                None => st.health.log.push(format!("--health-select {q}: no finding matches")),
            }
        }
    }
}

fn names(st: &State) -> Names {
    let Some(s) = st.scene.as_ref() else { return Names::default() };
    Names {
        nodes: s.nodes.iter().map(|n| n.name.clone()).collect(),
        node_lod: s.nodes.iter().map(|n| match n.eff_lod {
            Some(crate::scene::LodTag::L(k)) => Some(k),
            _ => None,
        }).collect(),
        node_tris: s.nodes.iter().map(|n| if n.has_mesh { n.own_tris } else { 0 }).collect(),
        materials: s.materials.iter().map(|m| (m.name.clone(), m.shader.clone(), m.slots.iter().map(|t| t.name.clone()).collect())).collect(),
    }
}

/// Select / isolate / frame what a finding is about. Returns a status text.
pub fn select_finding(st: &mut State, f: &Finding) -> String {
    st.health.selected = Some(f.id.clone() + f.subject.as_deref().unwrap_or(""));
    // the core's structured targets (top meshes of a LOD, parts missing a level) win
    // over the heaviest-mesh guess, which stays as the fallback
    let n_nodes = st.scene.as_ref().map(|s| s.nodes.len()).unwrap_or(0);
    let structured = st.health.report.as_ref().and_then(|r| {
        let i = r.findings.iter().position(|x| x.id == f.id && x.subject == f.subject)?;
        r.targets_for(i).and_then(|t| t.nodes.first()).map(|n| n.node).filter(|&n| n < n_nodes)
    });
    if f.id.ends_with(".missing") || f.id.ends_with(".partial") {
        crate::lod_panel::open_tab(st);
    }
    let t = match structured {
        Some(n) => Target::Node(n),
        None => target_for(&f.id, f.subject.as_deref(), &names(st)),
    };
    let msg = match t.clone() {
        Target::Node(i) => {
            // show the LOD the node lives in
            if let Some(crate::scene::LodTag::L(k)) = st.scene.as_ref().and_then(|s| s.nodes.get(i)).and_then(|n| n.eff_lod) {
                st.set_lod(crate::scene::LodFilter::L(k));
            }
            st.select_material(None, false);
            st.select(Some(i), true);
            st.isolate = true;
            st.frame_sel_pending = true;
            let s = st.scene.as_ref().map(|s| (s.nodes[i].name.clone(), s.nodes[i].own_tris)).unwrap_or_default();
            format!("selected + isolated node {} ({} tris)", s.0, fmt_n(s.1 as f64))
        }
        Target::Material(m) => {
            st.select(None, false);
            st.select_material(Some(m), true);
            st.isolate = true;
            st.frame_material_pending = Some(m);
            format!("selected + isolated material {}", st.scene.as_ref().map(|s| s.materials[m].name.clone()).unwrap_or_default())
        }
        Target::Texture(t, Some(m)) => {
            st.select(None, false);
            st.select_material(Some(m), true);
            st.isolate = true;
            st.frame_material_pending = Some(m);
            format!("texture {t}: selected + isolated material {}", st.scene.as_ref().map(|s| s.materials[m].name.clone()).unwrap_or_default())
        }
        Target::Texture(t, None) => format!("texture {t} (no material uses it)"),
        Target::Lod(l) => {
            st.set_lod(crate::scene::LodFilter::L(l));
            st.frame_all_pending = true;
            format!("viewport switched to L{l}")
        }
        Target::None => "nothing to select for this finding".into(),
    };
    st.draws_dirty = true;
    st.status = format!("Health: {} - {msg}", f.id);
    msg
}

// ------------------------------------------------------------------------------ widgets

fn chip(ui: &mut egui::Ui, t: &str, c: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(t.to_string(), FontId::new(10.0, crate::theme::bold()), c);
    let (r, resp) = ui.allocate_exact_size(g.size() + Vec2::new(10.0, 3.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(3), c.gamma_multiply(0.16));
    ui.painter().galley(r.min + Vec2::new(5.0, 1.5), g, c);
    resp
}

fn grade_badge(ui: &mut egui::Ui, g: Grade) -> egui::Response {
    let c = grade_color(g);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(30.0, 26.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(5), c.gamma_multiply(0.22));
    ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, c.gamma_multiply(0.7)), egui::StrokeKind::Inside);
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, format!("{g:?}"), FontId::new(16.0, crate::theme::bold()), c);
    resp.on_hover_text("Overall grade = worst finding: A only info · B warnings · C 3+ warnings · D severe")
}

fn card<R>(ui: &mut egui::Ui, title: &str, right: Option<(String, Color32)>, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(BG_RAISED())
        .stroke(Stroke::new(1.0, BORDER()))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).font(FontId::new(10.5, crate::theme::bold())).color(TEXT_FAINT()));
                if let Some((t, c)) = right {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(t).size(11.0).color(c));
                    });
                }
            });
            f(ui)
        })
        .inner
}

/// Measured-vs-reference bar (reference = the tick; red past `warn_ratio`).
fn bar(ui: &mut egui::Ui, w: f32, measured: f64, reference: f64, color: Color32) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 8.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(3), BG_INPUT());
    if reference > 0.0 {
        let scale = (measured.max(reference) * 1.15).max(1.0);
        let fw = (measured / scale) as f32 * r.width();
        p.rect_filled(Rect::from_min_size(r.min, Vec2::new(fw.max(2.0), r.height())), CornerRadius::same(3), color);
        let x = r.left() + (reference / scale) as f32 * r.width();
        p.line_segment([egui::pos2(x, r.top() - 2.0), egui::pos2(x, r.bottom() + 2.0)], Stroke::new(1.5, TEXT()));
        resp.on_hover_text(format!("{} of the reference ({}); the white tick is the reference", if reference > 0.0 { format!("{:.0}%", measured / reference * 100.0) } else { "-".into() }, fmt_n(reference)));
    } else if measured > 0.0 {
        p.rect_filled(r, CornerRadius::same(3), color.gamma_multiply(0.5));
    }
}

/// One finding row; returns true when clicked.
fn finding_row(ui: &mut egui::Ui, f: &Finding, selected: bool, compact: bool) -> bool {
    let fill = if selected { ACCENT().gamma_multiply(0.16) } else { Color32::TRANSPARENT };
    let resp = egui::Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 14.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, sev_color(f.severity));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    if compact {
                        ui.horizontal_top(|ui| {
                            chip(ui, area_of(&f.id).short(), TEXT_DIM());
                            ui.add(egui::Label::new(RichText::new(&f.message).size(11.5).color(TEXT())).wrap());
                        });
                    } else {
                        ui.add(egui::Label::new(RichText::new(&f.message).size(11.5).color(TEXT())).wrap());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            chip(ui, sev_label(f.severity), sev_color(f.severity));
                            ui.label(RichText::new(numbers_line(f)).monospace().size(10.5).color(TEXT_DIM()));
                            if let Some(s) = &f.subject {
                                ui.label(RichText::new(s).monospace().size(10.5).color(crate::theme::MONO_ACCENT()));
                            }
                        });
                    }
                });
            });
        })
        .response;
    let r = ui.interact(resp.rect, ui.make_persistent_id(("health_f", &f.id, &f.subject, compact)), Sense::click());
    let hover = format!("{}\n{}\nreference source: {}\nid: {}\nclick: select / isolate it", f.message, numbers_line(f), if f.source.is_empty() { "-" } else { &f.source }, f.id);
    r.on_hover_text(hover).clicked()
}

// ------------------------------------------------------------------------------ panel

/// One-line chip for the Preflight tab (click opens Health).
pub fn summary_chip(st: &mut State, ui: &mut egui::Ui) {
    if st.scene.as_ref().and_then(|s| s.doc.as_ref()).is_none() {
        return;
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new("MODEL HEALTH").font(FontId::new(10.5, crate::theme::bold())).color(TEXT_FAINT()));
        let text = match (&st.health.report, st.health.busy()) {
            (Some(r), busy) => {
                let s = format!("{:?} · {} severe · {} warnings{}", r.grade, r.count(Severity::Severe), r.count(Severity::Warning), if busy { " · updating…" } else { "" });
                (s, grade_color(r.grade))
            }
            (None, true) => ("computing…".to_string(), TEXT_DIM()),
            (None, false) => ("open to compute".to_string(), TEXT_DIM()),
        };
        let b = egui::Button::new(RichText::new(format!("{}  ›", text.0)).size(11.5).color(text.1)).fill(text.1.gamma_multiply(0.12)).corner_radius(CornerRadius::same(4));
        if ui.add(b).on_hover_text("Open the Model health panel (polycount per LOD vs vanilla, buffers, textures, sirens, files)").clicked() {
            st.props_tab_request = Some(Tab::Health);
        }
    });
    ui.add_space(2.0);
}

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    if !st.health.wanted {
        st.health.wanted = true;
        ui.ctx().request_repaint();
    }
    if st.scene.as_ref().and_then(|s| s.doc.as_ref()).is_none() {
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Open a .z3d or a project to see its health").color(TEXT_FAINT()));
            ui.label(RichText::new("triangles per LOD vs vanilla · buffers · textures · sirens · file sizes").size(11.0).color(TEXT_FAINT()));
        });
        return;
    }
    header(st, ui);
    let Some(rep) = st.health.report.clone() else {
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            ui.add(egui::Spinner::new().size(16.0).color(ACCENT()));
            ui.label(RichText::new("Computing the health report (export + measure on a worker thread)…").color(TEXT_DIM()));
        });
        return;
    };
    let avail = ui.available_rect_before_wrap();
    let left_w = (avail.width() * 0.27).clamp(240.0, 400.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(left_w, avail.height()), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(left_w);
            findings_list(st, ui, &rep);
        });
        ui.separator();
        let rest = ui.available_width();
        ui.allocate_ui_with_layout(Vec2::new(rest, avail.height()), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(rest);
            egui::ScrollArea::vertical().id_salt("health_cards").auto_shrink([false, false]).show(ui, |ui| cards(st, ui, &rep));
        });
    });
}

fn header(st: &mut State, ui: &mut egui::Ui) {
    let rep = st.health.report.clone();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
        ui.label(RichText::new("MODEL HEALTH").font(FontId::new(10.5, crate::theme::bold())).color(TEXT_FAINT()));
        if let Some(r) = &rep {
            grade_badge(ui, r.grade);
            ui.label(RichText::new(if r.name.is_empty() { model_name(st) } else { r.name.clone() }).font(FontId::new(13.0, crate::theme::bold())).color(crate::theme::STRONG()));
            if !r.class.is_empty() {
                chip(ui, &r.class.to_ascii_uppercase(), TEXT_DIM()).on_hover_text("Vehicle class the vanilla medians come from");
            }
            for s in [Severity::Severe, Severity::Warning, Severity::Info] {
                let n = r.count(s);
                chip(ui, &format!("{n} {}", sev_label(s)), if n > 0 { sev_color(s) } else { TEXT_FAINT() });
            }
            if !r.stutter.explanation.is_empty() {
                let c = if r.stutter.likely { ORANGE() } else { TEXT_FAINT() };
                chip(ui, &format!("LOW-END LOAD {:.2}", r.stutter.score), c).on_hover_text(&r.stutter.explanation);
            }
        }
        ui.separator();
        let busy = st.health.busy();
        if ui.add_enabled(!busy, egui::Button::new("Recompute").small()).on_hover_text("Export in memory and measure again (worker thread)").clicked() {
            let ctx = ui.ctx().clone();
            st.health.key = None;
            recompute(st, &ctx);
        }
        ui.checkbox(&mut st.health.auto, RichText::new("Auto").size(11.5)).on_hover_text("Recompute 0.6 s after the last edit (off the UI thread)");
        if busy {
            ui.add(egui::Spinner::new().size(12.0).color(ACCENT()));
        }
        if let Some(r) = &rep {
            if ui.small_button("Copy report").on_hover_text("Plain text, for a forum post or a bug report").clicked() {
                ui.ctx().copy_text(text_report(r));
                st.status = "Health report copied".into();
            }
            if ui.small_button("Save report…").on_hover_text("JSON (same as upfit-cli health --json)").clicked() {
                if let Some(p) = rfd::FileDialog::new().set_file_name(format!("{}_health.json", model_name(st))).add_filter("JSON", &["json"]).save_file() {
                    st.status = match std::fs::write(&p, r.to_json()) {
                        Ok(()) => format!("Health report saved to {}", p.display()),
                        Err(e) => format!("Save health report: {e}"),
                    };
                }
            }
            let t = st.health.timing;
            ui.label(RichText::new(format!("export {:.0} ms + measure {:.0} ms on a worker · UI ≤ {:.1} ms/frame", t.export_ms, t.health_ms, t.clone_ms)).size(10.5).color(TEXT_FAINT()))
                .on_hover_text(format!("The document snapshot is copied on the UI thread in slices ({:.1} ms over {} frames, longest {:.1} ms); exporting + measuring runs on the upfit-health thread", t.clone_total_ms, t.clone_frames, t.clone_ms));
        }
    });
    if let Some(e) = &st.health.error {
        ui.label(RichText::new(e).color(RED()));
    }
    ui.add_space(3.0);
}

fn sorted_findings(rep: &HealthReport) -> Vec<Finding> {
    let mut v = rep.findings.clone();
    v.sort_by(|a, b| b.severity.cmp(&a.severity).then(area_of(&a.id).cmp(&area_of(&b.id))).then(a.id.cmp(&b.id)));
    v
}

fn is_sel(st: &State, f: &Finding) -> bool {
    st.health.selected.as_deref() == Some(&(f.id.clone() + f.subject.as_deref().unwrap_or("")))
}

fn findings_list(st: &mut State, ui: &mut egui::Ui, rep: &HealthReport) {
    let fs = sorted_findings(rep);
    ui.label(RichText::new(format!("FINDINGS ({})", fs.len())).font(FontId::new(10.5, crate::theme::bold())).color(TEXT_FAINT()));
    egui::ScrollArea::vertical().id_salt("health_findings").auto_shrink([false, false]).show(ui, |ui| {
        if fs.is_empty() {
            ui.label(RichText::new("✓ Nothing to report: every number is inside the vanilla envelope").color(GREEN()));
        }
        let mut click = None;
        for f in &fs {
            if finding_row(ui, f, is_sel(st, f), true) {
                click = Some(f.clone());
            }
        }
        if let Some(f) = click {
            select_finding(st, &f);
        }
    });
}

fn card_findings(st: &mut State, ui: &mut egui::Ui, rep: &HealthReport, area: Area) {
    let fs: Vec<Finding> = sorted_findings(rep).into_iter().filter(|f| area_of(&f.id) == area).collect();
    if fs.is_empty() {
        return;
    }
    ui.add_space(2.0);
    let mut click = None;
    for f in &fs {
        if finding_row(ui, f, is_sel(st, f), false) {
            click = Some(f.clone());
        }
    }
    if let Some(f) = click {
        select_finding(st, &f);
    }
}

fn worst(rep: &HealthReport, area: Area) -> Option<(String, Color32)> {
    let w = rep.findings.iter().filter(|f| area_of(&f.id) == area).map(|f| f.severity).max()?;
    let n = rep.findings.iter().filter(|f| area_of(&f.id) == area && f.severity == w).count();
    Some((format!("{n} {}", sev_label(w).to_ascii_lowercase()), sev_color(w)))
}

/// Fixed-width, left-aligned, clipped table cell (one painted widget).
fn cell(ui: &mut egui::Ui, w: f32, text: &str, font: FontId, color: Color32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w.max(8.0), 15.0), Sense::hover());
    let g = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let clipped = g.size().x > r.width();
    ui.painter().with_clip_rect(r).galley(egui::pos2(r.left(), r.center().y - g.size().y * 0.5), g, color);
    if clipped {
        resp.on_hover_text(text)
    } else {
        resp
    }
}

fn kv(ui: &mut egui::Ui, k: &str, v: String) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(k).size(11.5).color(TEXT_DIM()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(v).monospace().size(11.5).color(TEXT()));
        });
    });
}

fn cards(st: &mut State, ui: &mut egui::Ui, rep: &HealthReport) {
    // two columns (the card frames add 2 x 10 pt of margin + stroke to each column); the
    // textures table gets the wider right one
    let w = ui.available_width();
    let gap = 8.0;
    let lw = ((w - gap) * 0.43 - 20.0).floor();
    let cw = (w - gap - lw - 40.0).floor();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.allocate_ui_with_layout(Vec2::new(lw, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(lw);
            ui.spacing_mut().item_spacing.y = 6.0;
            geometry_card(st, ui, rep);
            small_cards(st, ui, rep);
        });
        ui.allocate_ui_with_layout(Vec2::new(cw, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(cw);
            ui.spacing_mut().item_spacing.y = 6.0;
            textures_card(st, ui, rep);
            files_card(st, ui, rep);
        });
    });
}

fn geometry_card(st: &mut State, ui: &mut egui::Ui, rep: &HealthReport) {
    card(ui, Area::Geometry.title(), worst(rep, Area::Geometry), |ui| {
        // one fixed-width row per LOD: label · triangles · bar (white tick = vanilla median) ·
        // ratio; the medians + vertex counts are in the tooltip (a wide row would widen the page)
        let w = ui.available_width();
        for l in &rep.lods {
            let label = match l.level {
                0 => "L0 _hi",
                1 => "L1 high",
                2 => "L2 med",
                3 => "L3 low",
                _ => "L4 vlow",
            };
            let tip = format!(
                "{label}: {} triangles / {} vertices in {} mesh(es)\nvanilla median ({}): {} triangles / {} vertices\nclick: show this LOD in the viewport",
                fmt_n(l.triangles as f64),
                fmt_n(l.vertices as f64),
                l.meshes,
                if rep.class.is_empty() { "all" } else { &rep.class },
                fmt_n(l.median_triangles),
                fmt_n(l.median_vertices)
            );
            let r = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add_sized([50.0, 16.0], egui::Label::new(RichText::new(label).size(11.5).color(TEXT())));
                    if l.present {
                        let ratio = if l.median_triangles > 0.0 { l.triangles as f64 / l.median_triangles } else { 0.0 };
                        let c = if ratio > 3.0 { RED() } else if ratio > 1.5 { ORANGE() } else { ACCENT() };
                        ui.add_sized([76.0, 16.0], egui::Label::new(RichText::new(fmt_n(l.triangles as f64)).monospace().size(11.0).color(TEXT())));
                        bar(ui, (w - 50.0 - 76.0 - 44.0 - 24.0).max(40.0), l.triangles as f64, l.median_triangles, c);
                        ui.label(RichText::new(if ratio > 0.0 { format!("{ratio:.1}×") } else { "-".into() }).monospace().size(10.5).color(if ratio > 1.5 { c } else { TEXT_FAINT() }));
                    } else {
                        chip(ui, "MISSING", if l.level == 0 { RED() } else { ORANGE() });
                        if l.level > 0 && ui.small_button("Generate LODs…").on_hover_text("Opens the LODs panel").clicked() {
                            crate::lod_panel::open_tab(st);
                        }
                    }
                })
                .response;
            if ui.interact(r.rect, ui.make_persistent_id(("health_lod", l.level)), Sense::click()).on_hover_text(tip).clicked() {
                st.set_lod(crate::scene::LodFilter::L(l.level));
                st.frame_all_pending = true;
            }
        }
        ui.label(RichText::new(format!("triangles vs the vanilla {} median (white tick)", if rep.class.is_empty() { "all-class".to_string() } else { rep.class.clone() })).size(10.5).color(TEXT_FAINT()));
        if rep.lods.iter().any(|l| !l.present && l.level > 0) {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("⚠ Missing lower LODs: the car pops / costs full detail at distance.").size(11.0).color(ORANGE()));
                if ui.button("Generate LODs…").clicked() {
                    crate::lod_panel::open_tab(st);
                }
            });
        }
        card_findings(st, ui, rep, Area::Geometry);
    });
}

fn small_cards(st: &mut State, ui: &mut egui::Ui, rep: &HealthReport) {
    card(ui, Area::Buffers.title(), worst(rep, Area::Buffers), |ui| {
        if rep.buffers.is_empty() {
            ui.label(RichText::new(format!("{} geometries (estimated from the scene; exact sizes after an export)", rep.geometries)).size(11.0).color(TEXT_DIM()));
        } else {
            let max_vb = rep.buffers.iter().map(|b| b.vertex_bytes).max().unwrap_or(0);
            let max_ib = rep.buffers.iter().map(|b| b.index_bytes).max().unwrap_or(0);
            kv(ui, "Geometries", rep.buffers.len().to_string());
            kv(ui, "Largest vertex buffer", fmt_bytes(max_vb as f64));
            ui.horizontal(|ui| {
                ui.label(RichText::new("vs 256 KiB").size(10.5).color(TEXT_FAINT()));
                bar(ui, ui.available_width() - 4.0, max_vb as f64, 262_144.0, if max_vb >= 262_144 { RED() } else { ACCENT() });
            });
            kv(ui, "Largest index buffer", fmt_bytes(max_ib as f64));
        }
        card_findings(st, ui, rep, Area::Buffers);
    });
    card(ui, Area::Materials.title(), worst(rep, Area::Materials), |ui| {
        kv(ui, "Materials", rep.materials.to_string());
        kv(ui, "Shaders (max per drawable)", rep.shaders.to_string());
        card_findings(st, ui, rep, Area::Materials);
    });
    card(ui, Area::Bones.title(), worst(rep, Area::Bones), |ui| {
        kv(ui, "Bones", rep.bones.to_string());
        card_findings(st, ui, rep, Area::Bones);
    });
    card(ui, Area::Extras.title(), worst(rep, Area::Extras), |ui| {
        kv(ui, "Extras", if rep.extras.is_empty() { "none".into() } else { format!("{} ({})", rep.extras.len(), rep.extras.join(", ")) });
        card_findings(st, ui, rep, Area::Extras);
    });
    card(ui, Area::Sirens.title(), worst(rep, Area::Sirens), |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} / {}", rep.sirens, rep.siren_limit)).monospace().size(11.5).color(TEXT()));
            let over = rep.sirens > rep.siren_limit;
            bar(ui, ui.available_width() - 4.0, rep.sirens as f64, rep.siren_limit as f64, if over { RED() } else { ACCENT() });
        });
        ui.label(RichText::new(if rep.siren_limit > 20 { "limit 32: SirenSetting Limit Adjuster" } else { "vanilla limit 20 (32 with the limit adjuster, Lighting tab)" }).size(10.5).color(TEXT_FAINT()));
        card_findings(st, ui, rep, Area::Sirens);
    });
    card(ui, Area::Collision.title(), worst(rep, Area::Collision), |ui| {
        kv(ui, "Bounds", rep.collision.bounds.to_string());
        kv(ui, "Polygons", fmt_n(rep.collision.polygons as f64));
        card_findings(st, ui, rep, Area::Collision);
    });
    let other: Vec<Finding> = rep.findings.iter().filter(|f| area_of(&f.id) == Area::Other).cloned().collect();
    if !other.is_empty() {
        card(ui, Area::Other.title(), worst(rep, Area::Other), |ui| card_findings(st, ui, rep, Area::Other));
    }
}

fn textures_card(st: &mut State, ui: &mut egui::Ui, rep: &HealthReport) {
    card(ui, Area::Textures.title(), Some((format!("{} · {}", rep.textures.len(), fmt_bytes(rep.texture_bytes as f64)), TEXT_DIM())), |ui| {
        let mut t = rep.textures.clone();
        sort_textures(&mut t, st.health.tex_sort, st.health.tex_desc);
        let w = ui.available_width();
        let cols = [(w - 268.0).max(60.0), 70.0, 56.0, 28.0, 56.0, 34.0];
        let mut hdr = |ui: &mut egui::Ui, i: usize, l: &str, s: Option<TexSort>| {
            let on = s.is_some_and(|s| s == st.health.tex_sort);
            let arrow = if on { if st.health.tex_desc { " ▼" } else { " ▲" } } else { "" };
            let r = cell(ui, cols[i], &format!("{l}{arrow}"), FontId::proportional(10.5), if on { ACCENT() } else { TEXT_FAINT() });
            let r = ui.interact(r.rect, ui.make_persistent_id(("tex_hdr", i)), if s.is_some() { Sense::click() } else { Sense::hover() });
            if let Some(s) = s {
                if r.on_hover_text("Sort").clicked() {
                    if st.health.tex_sort == s {
                        st.health.tex_desc = !st.health.tex_desc;
                    } else {
                        st.health.tex_sort = s;
                        st.health.tex_desc = s != TexSort::Name;
                    }
                }
            }
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            hdr(ui, 0, "Name", Some(TexSort::Name));
            hdr(ui, 1, "Size", Some(TexSort::Size));
            hdr(ui, 2, "Format", None);
            hdr(ui, 3, "Mips", None);
            hdr(ui, 4, "Memory", Some(TexSort::Memory));
            hdr(ui, 5, "Flags", None);
        });
        let max = t.iter().map(|x| x.bytes).max().unwrap_or(1).max(1);
        let tex_findings: Vec<Finding> = rep.findings.iter().filter(|f| area_of(&f.id) == Area::Textures).cloned().collect();
        let mut click = None;
        egui::ScrollArea::vertical().id_salt("health_tex").max_height(170.0).min_scrolled_height(170.0).auto_shrink([false, true]).show(ui, |ui| {
            for x in &t {
                let flagged = tex_findings.iter().find(|f| f.subject.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&x.name)));
                let resp = ui
                    .horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let nc = flagged.map(|f| sev_color(f.severity)).unwrap_or(TEXT());
                        cell(ui, cols[0], &x.name, FontId::proportional(11.0), nc);
                        cell(ui, cols[1], &format!("{}×{}", x.width, x.height), FontId::monospace(10.5), TEXT_DIM());
                        cell(ui, cols[2], x.format.trim_start_matches("D3DFMT_").trim_start_matches("DXGI_FORMAT_"), FontId::monospace(10.5), TEXT_DIM());
                        cell(ui, cols[3], &x.mips.to_string(), FontId::monospace(10.5), TEXT_DIM());
                        // memory with a tiny share bar underneath
                        let (r, _) = ui.allocate_exact_size(Vec2::new(cols[4], 15.0), Sense::hover());
                        let fw = (x.bytes as f32 / max as f32) * r.width();
                        ui.painter().rect_filled(Rect::from_min_size(egui::pos2(r.left(), r.bottom() - 2.0), Vec2::new(fw, 2.0)), CornerRadius::ZERO, ACCENT().gamma_multiply(0.6));
                        ui.painter().text(r.right_center() - Vec2::new(2.0, 1.0), egui::Align2::RIGHT_CENTER, fmt_bytes(x.bytes as f64), FontId::monospace(10.5), TEXT());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if x.oversized {
                                chip(ui, "4K", ORANGE()).on_hover_text("Larger than the texture size reference");
                            }
                            if x.non_power_of_two {
                                chip(ui, "NP2", ORANGE()).on_hover_text("Not a power of two: no mips / blurry or refused by the game");
                            }
                            if x.no_mips {
                                chip(ui, "1M", TEXT_DIM()).on_hover_text("No mips (single level): shimmering at distance, full memory at every distance");
                            }
                        });
                    })
                    .response;
                let r = ui.interact(resp.rect, ui.make_persistent_id(("health_tex", &x.name)), Sense::click());
                if r.on_hover_text(format!("{} · {}×{} {} · {} mips · {}\nclick: select the material that uses it", x.name, x.width, x.height, x.format, x.mips, fmt_bytes(x.bytes as f64))).clicked() {
                    click = Some(x.name.clone());
                }
            }
        });
        if let Some(name) = click {
            let f = tex_findings.iter().find(|f| f.subject.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&name))).cloned().unwrap_or(Finding {
                id: "tex.row".into(),
                severity: Severity::Info,
                message: format!("texture {name}"),
                measured: 0.0,
                reference: 0.0,
                unit: String::new(),
                source: String::new(),
                subject: Some(name),
            });
            select_finding(st, &f);
        }
        card_findings(st, ui, rep, Area::Textures);
    });
}

fn files_card(st: &mut State, ui: &mut egui::Ui, rep: &HealthReport) {
    card(ui, Area::Files.title(), worst(rep, Area::Files), |ui| {
        if rep.files.is_empty() {
            ui.label(RichText::new("No export measured (the in-memory export failed or was skipped): Recompute").size(11.0).color(TEXT_DIM()));
        } else {
            let total: u64 = rep.files.iter().map(|f| f.1).sum();
            for (n, b) in &rep.files {
                kv(ui, n, fmt_bytes(*b as f64));
            }
            ui.separator();
            kv(ui, "Total", fmt_bytes(total as f64));
        }
        card_findings(st, ui, rep, Area::Files);
    });
}

// ------------------------------------------------------------------------------ CLI

/// `--health-select` (after load; resolved once the first report lands), `--health-save`.
pub fn apply_cli(st: &mut State) -> Vec<String> {
    let mut out = vec![];
    if let Some(q) = st.args.health_select.clone() {
        st.health.cli_select = Some(q.clone());
        out.push(format!("health: will select finding {q:?} once the report lands"));
    }
    out
}

/// Everything automation waits for (report computed, selection applied).
pub fn busy(st: &State) -> bool {
    let wants = st.args.tab.as_deref() == Some("health") || st.args.health_select.is_some() || st.args.health_save.is_some();
    wants && st.scene.as_ref().is_some_and(|s| s.doc.is_some()) && (st.health.report.is_none() || st.health.busy() || st.health.cli_select.is_some())
}

/// `--health-save PATH` once the report exists (JSON) + `.txt` next to it.
pub fn save_cli(st: &mut State) -> Option<String> {
    let p: PathBuf = st.args.health_save.clone()?;
    let r = st.health.report.as_ref()?;
    st.args.health_save = None;
    let txt = p.with_extension("txt");
    let res = std::fs::write(&p, r.to_json()).and_then(|_| std::fs::write(&txt, text_report(r)));
    Some(match res {
        Ok(()) => format!("health report -> {} + {}", p.display(), txt.display()),
        Err(e) => format!("health report save failed: {e}"),
    })
}

pub fn take_log(st: &mut State) -> Vec<String> {
    let mut v = std::mem::take(&mut st.health.log);
    if let Some(l) = save_cli(st) {
        v.push(l);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Names {
        Names {
            nodes: vec!["chassis".into(), "wheel_lf".into(), "siren3".into(), "bodyshell_L0".into()],
            materials: vec![
                ("paint".into(), "vehicle_paint1".into(), vec!["body_d".into()]),
                ("lights".into(), "vehicle_lightsemissive".into(), vec!["lights_d".into(), "lights_n".into()]),
                ("glass".into(), "vehicle_vehglass".into(), vec![]),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn finding_areas() {
        assert_eq!(area_of("lod.l0.triangles"), Area::Geometry);
        assert_eq!(area_of("vb.size"), Area::Buffers);
        assert_eq!(area_of("tex.npot"), Area::Textures);
        assert_eq!(area_of("shaders.count"), Area::Materials);
        assert_eq!(area_of("sirens.over_limit"), Area::Sirens);
        assert_eq!(area_of("col.polygons"), Area::Collision);
        assert_eq!(area_of("files.ytd"), Area::Files);
        assert_eq!(area_of("bones.count"), Area::Bones);
        assert_eq!(area_of("geometries.count"), Area::Buffers);
        assert_eq!(area_of("export.unreadable"), Area::Files);
        assert_eq!(area_of("ytd.size"), Area::Textures);
        assert_eq!(area_of("stutter"), Area::Other);
    }

    #[test]
    fn finding_to_selection_target() {
        let n = names();
        // texture -> the material using it
        assert_eq!(target_for("tex.oversized", Some("LIGHTS_N"), &n), Target::Texture("LIGHTS_N".into(), Some(1)));
        assert_eq!(target_for("tex.npot", Some("unused_d"), &n), Target::Texture("unused_d".into(), None));
        // buffer description -> the shader's material
        assert_eq!(target_for("vb.size", Some("vsint_hi.yft high #3 vehicle_paint1"), &n), Target::Material(0));
        // material by name
        assert_eq!(target_for("shaders.unknown", Some("glass"), &n), Target::Material(2));
        // nodes for bones / sirens / collision
        assert_eq!(target_for("sirens.unlit", Some("siren3"), &n), Target::Node(2));
        assert_eq!(target_for("bones.flags", Some("WHEEL_LF"), &n), Target::Node(1));
        // LOD ids without a subject switch the LOD
        assert_eq!(target_for("lod.l2.triangles", None, &n), Target::Lod(2));
        assert_eq!(target_for("lod.3.missing", Some(""), &n), Target::Lod(3));
        // LOD with a mesh subject selects the mesh
        assert_eq!(target_for("lod.l0.triangles", Some("bodyshell_L0"), &n), Target::Node(3));
        assert_eq!(target_for("stutter", None, &n), Target::None);
    }

    #[test]
    fn totals_point_at_the_heaviest_mesh() {
        let mut n = names();
        n.nodes.push("body_L1".into());
        n.nodes.push("trim_L1".into());
        n.node_lod = vec![None, Some(0), None, Some(0), Some(1), Some(1)];
        n.node_tris = vec![0, 1200, 0, 90000, 30000, 4000];
        assert_eq!(target_for("lod.l1.triangles", None, &n), Target::Node(4));
        assert_eq!(target_for("lod.l0.triangles", None, &n), Target::Node(3));
        assert_eq!(target_for("lod.l3.triangles", None, &n), Target::Lod(3), "no mesh in L3");
        assert_eq!(target_for("lod.l1.missing", None, &n), Target::Lod(1));
        assert_eq!(target_for("vb.size", None, &n), Target::Node(3));
        assert_eq!(target_for("geometries.count", None, &n), Target::Node(3));
    }

    #[test]
    fn number_formatting() {
        assert_eq!(fmt_n(185795.0), "185,795");
        assert_eq!(fmt_n(999.0), "999");
        assert_eq!(fmt_value(262144.0, "bytes"), "256 KiB");
        assert_eq!(fmt_value(3.5e6, "bytes"), "3.5 MB");
        assert_eq!(fmt_value(46.0, "count"), "46");
        let f = Finding { id: "lod.l0.triangles".into(), severity: Severity::Warning, message: "m".into(), measured: 312004.0, reference: 120000.0, unit: "triangles".into(), source: "s".into(), subject: None };
        assert_eq!(numbers_line(&f), "measured 312,004 triangles · reference 120,000 triangles");
    }

    #[test]
    fn texture_sorting() {
        let t = |n: &str, w: u32, b: u64| uh::TextureHealth { name: n.into(), width: w, height: w, bytes: b, ..Default::default() };
        let mut v = vec![t("b", 512, 10), t("A", 2048, 300), t("c", 1024, 50)];
        sort_textures(&mut v, TexSort::Memory, true);
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["A", "c", "b"]);
        sort_textures(&mut v, TexSort::Name, false);
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["A", "b", "c"]);
        sort_textures(&mut v, TexSort::Size, false);
        assert_eq!(v[0].name, "b");
    }

    #[test]
    fn debounce_rules() {
        assert!(!debounce_ready(true, 100, false));
        assert!(debounce_ready(true, 650, false));
        assert!(!debounce_ready(true, 5000, true), "never doubles a running compute");
        assert!(!debounce_ready(false, 5000, false));
    }

    #[test]
    fn text_report_fallback_lists_findings() {
        let r = HealthReport {
            name: "vsint".into(),
            class: "VC_EMERGENCY".into(),
            grade: Grade::C,
            findings: vec![Finding { id: "tex.npot".into(), severity: Severity::Warning, message: "not a power of two".into(), measured: 1000.0, reference: 1024.0, unit: "px".into(), source: String::new(), subject: Some("sign_1".into()) }],
            ..Default::default()
        };
        let t = fallback_text(&r);
        assert!(t.contains("[WARNING] tex.npot: not a power of two"), "{t}");
        assert!(t.contains("sign_1"));
    }
}
