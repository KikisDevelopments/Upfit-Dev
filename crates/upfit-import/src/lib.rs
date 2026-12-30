//! Model import for Upfit, UI-free.
//!
//! * [`detect`] sniffs a file (magic bytes first, extension second) and names its [`FormatKind`].
//! * [`import_to_scene`] turns one model (a `.yft` with its optional `_hi.yft` / `.ytd` /
//!   `+hi.ytd` siblings, an `.obj` + `.mtl`, a `.gltf` / `.glb`) into an Upfit [`Scene`] plus an
//!   [`ImportReport`] that lists everything that was read, approximated or dropped.
//! * [`import_into_project`] merges such a scene into an open project under a chosen parent as
//!   ONE journaled undo step (the Asset Library's merge path: unique names, texture dedupe).
//! * [`export_obj`] writes a node / subtree / the whole scene as `.obj` + `.mtl`.
//!
//! Space convention: every importer produces geometry in [`upfit_scene::Space::ZModeler`]
//! (Y up, car nose toward -Z, X mirrored against a right-handed frame), the same space the
//! `.z3d` path produces, so the exporter and the editor treat imported data like a z3d scene.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use upfit_project::{NodeId, Project};
use upfit_scene::Scene;

/// What kind of file a path holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatKind {
    /// GTA V fragment (`.yft`, RSC7 resource type 162).
    Yft,
    /// GTA V texture dictionary (`.ytd`, RSC7 type 13).
    Ytd,
    /// GTA V drawable (`.ydr`): recognised, not importable yet.
    Ydr,
    /// Wavefront OBJ.
    Obj,
    /// glTF 2.0 JSON (`.gltf`).
    Gltf,
    /// glTF 2.0 binary (`.glb`).
    Glb,
    /// Autodesk FBX (binary or ASCII).
    Fbx,
    /// ZModeler 3 scene (`.z3d`).
    Z3d,
    /// Archive (`.rpf`): its cars are read with [`pack`].
    Rpf,
    /// Upfit project folder (`.upfit`).
    Project,
    /// Anything else (including unreadable files).
    Unknown,
}

impl FormatKind {
    pub fn label(self) -> &'static str {
        match self {
            FormatKind::Yft => "yft",
            FormatKind::Ytd => "ytd",
            FormatKind::Ydr => "ydr",
            FormatKind::Obj => "obj",
            FormatKind::Gltf => "gltf",
            FormatKind::Glb => "glb",
            FormatKind::Fbx => "fbx",
            FormatKind::Z3d => "z3d",
            FormatKind::Rpf => "rpf",
            FormatKind::Project => "upfit",
            FormatKind::Unknown => "unknown",
        }
    }
}

/// Sniff `path`: magic bytes first (RSC7 resource type, `glTF`, `ZM3S`, FBX header), then the
/// extension. Never panics; unreadable files are [`FormatKind::Unknown`].
pub fn detect(path: &Path) -> FormatKind {
    detect::detect(path)
}

/// A signed axis of the SOURCE file's coordinate frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl Axis {
    pub fn vector(self) -> [f32; 3] {
        match self {
            Axis::PosX => [1.0, 0.0, 0.0],
            Axis::NegX => [-1.0, 0.0, 0.0],
            Axis::PosY => [0.0, 1.0, 0.0],
            Axis::NegY => [0.0, -1.0, 0.0],
            Axis::PosZ => [0.0, 0.0, 1.0],
            Axis::NegZ => [0.0, 0.0, -1.0],
        }
    }
    /// Parse `+x`, `x`, `-y`, `posz`, `neg_z`, ... (case-insensitive).
    pub fn parse(s: &str) -> Option<Axis> {
        let t = s.trim().to_ascii_lowercase().replace(['_', ' '], "");
        Some(match t.as_str() {
            "x" | "+x" | "posx" => Axis::PosX,
            "-x" | "negx" => Axis::NegX,
            "y" | "+y" | "posy" => Axis::PosY,
            "-y" | "negy" => Axis::NegY,
            "z" | "+z" | "posz" => Axis::PosZ,
            "-z" | "negz" => Axis::NegZ,
            _ => return None,
        })
    }
}

/// Options for generic formats (OBJ / glTF / FBX). `.yft` import ignores the axis / scale /
/// flip options (the game's frame is fixed) but uses `texture_dirs`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportOptions {
    /// Multiplier from file units to metres (1.0 = the file is in metres, 0.01 = centimetres,
    /// 0.0254 = inches).
    pub scale: f32,
    /// Which source axis points UP. Default `+Y` (OBJ / glTF / Blender's OBJ export).
    pub up: Axis,
    /// Which source axis points toward the FRONT of the vehicle (its nose). Default `-Z`
    /// (glTF's "forward", Blender's OBJ export default).
    pub forward: Axis,
    /// The source is left-handed (mirrored): skip the X mirror that a right-handed file needs
    /// to land in ZModeler space.
    pub source_left_handed: bool,
    /// Reverse every triangle after conversion (for files whose faces point inward).
    pub flip_winding: bool,
    /// `v -> 1 - v` on every UV channel (OBJ and glTF use opposite V origins from DirectX;
    /// the importers already apply the right default, this flips once more).
    pub flip_v: bool,
    /// Normals are computed for vertices the file gives none for; faces meeting at more than
    /// this angle (degrees) get a hard edge.
    pub smoothing_angle_deg: f32,
    /// Extra folders searched for texture files (after the model's own folder).
    pub texture_dirs: Vec<PathBuf>,
    /// Per incoming material (by its name in the file): use an existing project material or a
    /// new material with a chosen GTA shader. Materials not listed get the default
    /// ([`MaterialPolicy::Convert`]: `vehicle_mesh` unless the file names a vehicle shader).
    pub material_map: Vec<MaterialMap>,
    /// `.yft` only: do not look for the car's own `.meta` files. Files the caller names are read
    /// all the same.
    pub no_own_metas: bool,
}

/// One entry of [`ImportOptions::material_map`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialMap {
    /// Material name as it appears in the file (`usemtl` name, glTF material name, yft
    /// material name after import).
    pub source: String,
    pub choice: MaterialChoice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialChoice {
    /// Use the project material with this name (import into a project only; ignored with a
    /// note when importing to a new scene).
    Existing(String),
    /// New material with this GTA vehicle shader (e.g. `vehicle_paint1`).
    Shader(String),
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions {
            scale: 1.0,
            up: Axis::PosY,
            forward: Axis::NegZ,
            source_left_handed: false,
            flip_winding: false,
            flip_v: false,
            smoothing_angle_deg: 45.0,
            texture_dirs: Vec::new(),
            material_map: Vec::new(),
            no_own_metas: false,
        }
    }
}

/// Something from the source that did not make it into the scene (or only approximately).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dropped {
    /// What kind of data (`"skin"`, `"animation"`, `"texture"`, `"shader parameter"`, ...).
    pub what: String,
    /// Which item (name, index) - may be empty.
    pub item: String,
    /// Why, in one plain sentence.
    pub reason: String,
}

/// Counts of what the importer produced.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportCounts {
    pub nodes: usize,
    pub meshes: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub materials: usize,
    pub textures: usize,
    /// Compound parts (LOD containers).
    pub parts: usize,
    /// Bones (yft only).
    pub bones: usize,
    /// Collision `[COL]` meshes.
    pub collision_meshes: usize,
}

/// What an import read, approximated and dropped. Nothing unsupported is lost silently:
/// it is either in `dropped` or in `approximated`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportReport {
    pub format: Option<FormatKind>,
    /// Every file that was read (model + companions such as `.mtl`, `_hi.yft`, `.ytd`, textures).
    pub files: Vec<PathBuf>,
    pub counts: ImportCounts,
    /// Plain-language facts about the import ("L0 taken from _hi.yft", "normals computed").
    pub notes: Vec<String>,
    /// Data that was read but stored only approximately.
    pub approximated: Vec<Dropped>,
    /// Data that was not imported at all.
    pub dropped: Vec<Dropped>,
    /// Problems the user should look at (missing texture files, degenerate faces, ...).
    pub warnings: Vec<String>,
}

impl ImportReport {
    pub fn note(&mut self, s: impl Into<String>) {
        self.notes.push(s.into());
    }
    pub fn warn(&mut self, s: impl Into<String>) {
        self.warnings.push(s.into());
    }
    pub fn drop_item(&mut self, what: &str, item: impl Into<String>, reason: impl Into<String>) {
        self.dropped.push(Dropped { what: what.into(), item: item.into(), reason: reason.into() });
    }
    pub fn approx(&mut self, what: &str, item: impl Into<String>, reason: impl Into<String>) {
        self.approximated.push(Dropped { what: what.into(), item: item.into(), reason: reason.into() });
    }
    /// Plain-text rendering ("copy to clipboard"): counts, notes, approximated, dropped, warnings.
    pub fn to_text(&self) -> String {
        use std::fmt::Write as _;
        let mut s = String::new();
        let c = &self.counts;
        let _ = writeln!(s, "Import report ({})", self.format.map(|f| f.label()).unwrap_or("?"));
        for f in &self.files {
            let _ = writeln!(s, "  file: {}", upfit_export::shown_path(f));
        }
        let _ = writeln!(
            s,
            "Counts: {} nodes, {} meshes, {} parts, {} bones, {} vertices, {} triangles, {} materials, {} textures, {} collision meshes",
            c.nodes, c.meshes, c.parts, c.bones, c.vertices, c.triangles, c.materials, c.textures, c.collision_meshes
        );
        let section = |s: &mut String, title: &str, items: Vec<String>| {
            if !items.is_empty() {
                let _ = writeln!(s, "{title}:");
                for i in items {
                    let _ = writeln!(s, "  - {i}");
                }
            }
        };
        let item = |d: &Dropped| if d.item.is_empty() { format!("{}: {}", d.what, d.reason) } else { format!("{} ({}): {}", d.what, d.item, d.reason) };
        section(&mut s, "Notes", self.notes.clone());
        section(&mut s, "Approximated", self.approximated.iter().map(item).collect());
        section(&mut s, "Not imported", self.dropped.iter().map(item).collect());
        section(&mut s, "Warnings", self.warnings.clone());
        s
    }
    /// Fill [`ImportReport::counts`] from the finished scene.
    pub fn count(&mut self, scene: &Scene) {
        let st = scene.stats();
        self.counts.nodes = st.nodes;
        self.counts.meshes = st.meshes;
        self.counts.vertices = st.vertices;
        self.counts.triangles = st.triangles;
        self.counts.materials = st.materials;
        self.counts.textures = st.textures;
        self.counts.parts = scene.nodes.iter().filter(|n| n.kind == upfit_scene::NodeKind::Compound).count();
        self.counts.collision_meshes =
            scene.nodes.iter().filter(|n| n.mesh.is_some() && n.lod.map(|l| l.level == upfit_scene::LodLevel::Collision).unwrap_or(false)).count();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{path}: {msg}")]
    Io { path: PathBuf, msg: String },
    /// The file is not what its name says, is truncated or malformed.
    #[error("{path}: not a valid {format} file: {reason}")]
    Malformed { path: PathBuf, format: &'static str, reason: String },
    /// The file is valid but this importer will not open it (encrypted / locked / unsupported).
    #[error("{path}: refused: {reason}")]
    Refused { path: PathBuf, reason: String },
    /// The author locked the file. `message` is a complete sentence.
    #[error("{path}: protected: {message}")]
    Protected { path: PathBuf, message: String, author: Option<String> },
    /// A permission check could not read what it found, so the file is not opened.
    #[error("{path}: not opened: {reason}")]
    Unverified { path: PathBuf, reason: String },
    #[error("{0}")]
    Other(String),
    /// The caller's cancel flag was set ([`import_to_scene_with`]).
    #[error("import cancelled")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, ImportError>;

/// Progress callback + cancel flag for long imports (call from a worker thread).
pub struct Progress<'a> {
    /// (stage text, fraction 0..1)
    pub report: &'a (dyn Fn(&str, f32) + Sync),
    pub cancel: Option<&'a std::sync::atomic::AtomicBool>,
}

impl Progress<'_> {
    /// No reporting, no cancel.
    pub fn none() -> Progress<'static> {
        static NOOP: fn(&str, f32) = |_, _| {};
        Progress { report: &NOOP, cancel: None }
    }
    /// Report a stage; `Err(Cancelled)` when the cancel flag is set.
    pub fn step(&self, stage: &str, fraction: f32) -> Result<()> {
        (self.report)(stage, fraction.clamp(0.0, 1.0));
        if self.cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
            return Err(ImportError::Cancelled);
        }
        Ok(())
    }
}

/// Import one model. `paths[0]` is the model; further paths are companions the caller wants
/// used (`_hi.yft`, `.ytd`, `+hi.ytd`, `.mtl`, a car's `.meta` files or a folder with them) -
/// companions next to the model are found automatically when not given.
pub fn import_to_scene(paths: &[PathBuf], options: &ImportOptions) -> Result<(Scene, ImportReport)> {
    import_to_scene_with(paths, options, &Progress::none())
}

/// [`import_to_scene`] with progress reporting and cancel.
pub fn import_to_scene_with(paths: &[PathBuf], options: &ImportOptions, progress: &Progress) -> Result<(Scene, ImportReport)> {
    let first = paths.first().ok_or_else(|| ImportError::Other("import: no file given".into()))?;
    progress.step("reading", 0.0)?;
    let kind = detect(first);
    let (mut scene, mut rep) = match kind {
        FormatKind::Yft => yft::import_with(paths, options, progress)?,
        FormatKind::Obj => obj::import(first, options)?,
        FormatKind::Gltf | FormatKind::Glb => gltf_in::import(first, options)?,
        FormatKind::Ytd => {
            return Err(ImportError::Refused { path: first.clone(), reason: "a .ytd holds only textures; open the .yft next to it".into() })
        }
        FormatKind::Fbx => {
            progress.step("reading FBX", 0.05)?;
            fbx::import(first, options)?
        }
        FormatKind::Z3d => native::read_z3d(first, progress)?,
        FormatKind::Project => native::read_project(first, progress)?,
        FormatKind::Rpf => return Err(ImportError::Refused { path: first.clone(), reason: "an .rpf archive can hold several cars; choose one of them".into() }),
        FormatKind::Ydr => return Err(ImportError::Refused { path: first.clone(), reason: ".ydr drawables are not importable yet".into() }),
        FormatKind::Unknown => return Err(ImportError::Refused { path: first.clone(), reason: "unknown file type".into() }),
    };
    if kind == FormatKind::Yft {
        if options.no_own_metas && yft::metas_given(paths).is_empty() {
            rep.note(upfit_export::own_metas::NOT_READ);
        } else {
            yft::read_metas(&mut scene, &mut rep, paths)?;
        }
    }
    finish_import(scene, rep, kind, first, options, progress)
}

/// The end of every import: name, material choices, counts.
fn finish_import(mut scene: Scene, mut rep: ImportReport, kind: FormatKind, first: &Path, options: &ImportOptions, progress: &Progress) -> Result<(Scene, ImportReport)> {
    rep.format = Some(kind);
    if scene.name.is_empty() {
        scene.name = first.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    progress.step("materials", 0.95)?;
    apply_material_shaders(&mut scene, options, &mut rep);
    rep.count(&scene);
    progress.step("done", 1.0)?;
    Ok((scene, rep))
}

/// [`MaterialChoice::Shader`] entries of the material map (Existing ones are applied by the
/// project merge).
fn apply_material_shaders(scene: &mut Scene, options: &ImportOptions, rep: &mut ImportReport) {
    for mm in &options.material_map {
        let Some(m) = scene.materials.iter_mut().find(|m| m.name == mm.source) else {
            rep.warn(format!("material map: no material '{}' in the file", mm.source));
            continue;
        };
        if let MaterialChoice::Shader(sh) = &mm.choice {
            let sh = sh.trim().to_ascii_lowercase();
            if upfit_export::templates::templates().shader(&sh).is_none() {
                rep.warn(format!("material map: '{sh}' is not a GTA vehicle shader: '{}' keeps its default", mm.source));
                continue;
            }
            if m.shader.as_deref() != Some(sh.as_str()) {
                m.shader = Some(sh);
                m.shader_params = None;
                m.preset = None;
            }
        }
    }
}

/// How a merged import treats its materials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MaterialPolicy {
    /// Keep the file's materials; any material without a GTA shader gets a default the
    /// exporter's preflight accepts (`vehicle_mesh` with the file's diffuse texture/colour).
    #[default]
    Convert,
    /// Use this existing project material for every imported face.
    UseExisting(String),
}

/// Options for [`import_into_project`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct IntoProject {
    /// New parts are placed under this node (None = scene root).
    pub parent: Option<NodeId>,
    pub materials: MaterialPolicy,
    /// Undo label (default "Import <file name>").
    pub label: Option<String>,
    /// Per-material choices (merged with [`ImportOptions::material_map`] by
    /// [`import_into_project`]); [`MaterialChoice::Existing`] entries win over `materials`.
    pub material_map: Vec<MaterialMap>,
    /// `.z3d` and projects: merge although sirens end up above the project's siren limit
    /// ([`native::SirenPlan::problem`]).
    pub allow_over_siren_limit: bool,
}

/// Result of [`import_into_project`].
#[derive(Debug, Clone, Default)]
pub struct ProjectImport {
    /// Ids of the imported top-level nodes.
    pub roots: Vec<NodeId>,
    /// Ids of every imported node.
    pub nodes: Vec<NodeId>,
    pub report: ImportReport,
    /// Project-level merge facts (renames, texture / material reuse).
    pub merge: upfit_project::ImportReport,
    pub undo_depth_before: usize,
    pub undo_depth_after: usize,
}

/// Import a model and merge it into `project` as ONE undo step (journaled).
pub fn import_into_project(project: &mut Project, paths: &[PathBuf], options: &ImportOptions, into: &IntoProject) -> Result<ProjectImport> {
    merge::import_into_project(project, paths, options, into)
}

/// Options for [`export_obj`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjExportOptions {
    /// Multiplier from metres to the file's units.
    pub scale: f32,
    /// Axis of the written file that points up / to the vehicle's front.
    pub up: Axis,
    pub forward: Axis,
    /// Write a right-handed file (mirror X out of ZModeler space). Default true.
    pub right_handed: bool,
    pub flip_v: bool,
    /// Copy the texture files next to the `.mtl` (as `.dds` / `.png`); false = reference names only.
    pub copy_textures: bool,
    /// Which LOD slots of compound parts to write (default L0 + non-LOD).
    pub lods: ObjLods,
}

/// LOD slots [`export_obj`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ObjLods {
    /// L0 slots, non-LOD slots and plain meshes (no L1..L4, no `[COL]`).
    #[default]
    L0,
    /// Everything, each slot as its own object.
    All,
}

impl Default for ObjExportOptions {
    fn default() -> Self {
        ObjExportOptions {
            scale: 1.0,
            up: Axis::PosY,
            forward: Axis::NegZ,
            right_handed: true,
            flip_v: false,
            copy_textures: true,
            lods: ObjLods::L0,
        }
    }
}

/// What [`export_obj`] wrote.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ObjExportReport {
    pub obj: PathBuf,
    pub mtl: Option<PathBuf>,
    pub textures: Vec<PathBuf>,
    pub objects: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub materials: usize,
    pub warnings: Vec<String>,
}

/// Write `roots` (node indices of `scene` with their subtrees; empty = whole scene) to
/// `path` (`.obj`) plus a `.mtl` next to it.
pub fn export_obj(scene: &Scene, roots: &[usize], path: &Path, options: &ObjExportOptions) -> Result<ObjExportReport> {
    obj_out::export(scene, roots, path, options)
}

mod detect;
pub mod dialog;
pub use dialog::{file_options, preview, probe, reapply_options, Preview, Probe, RefusalKind};
pub mod fbx;
#[doc(hidden)]
pub mod fbx_fixture;
mod fbx_reader;
pub mod frame;
pub mod gltf_in;
pub mod merge;
pub mod native;
pub mod obj;
pub mod obj_out;
pub mod pack;
pub mod permission;
pub use permission::{check_import_permission, register_permission_check, unregister_permission_check, ImportPermission};
pub mod tex;
pub mod yft;
