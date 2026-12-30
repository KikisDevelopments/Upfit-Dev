//! `upfit-cli import` / `upfit-cli export obj`: model import without the app.
//!
//!   upfit-cli import info <file>                         what is inside, nothing written
//!   upfit-cli import yft  <car.yft> [companions..] --out new.upfit
//!   upfit-cli import obj  <part.obj> --into car.upfit [--parent chassis] [axis / scale options]
//!   upfit-cli import gltf <part.glb> --out new.upfit
//!   upfit-cli import fbx  <part.fbx> --out new.upfit     units / axes from the file unless --manual-axes
//!   upfit-cli export obj  <car.upfit|car.z3d|car.yft|..> --out part.obj [--node bonnet]
//!
//! `--out` creates a new project from the model; `--into` merges it into an existing project
//! under `--parent` as ONE undo step (journaled, saved afterwards), through the Asset Library's
//! merge path (unique names, texture dedupe). Findings for `--strict` (exit 1): import warnings.

use crate::out;
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::json;
use std::path::{Path, PathBuf};
use upfit_import::pack::import_from_pack as from_pack;
use upfit_import::*;
use upfit_project::Project;
use upfit_scene::Scene;

fn import_from_pack(p: &pack::Pack, c: &pack::PackCar, paths: &[PathBuf], o: &ImportOptions) -> upfit_import::Result<(Scene, ImportReport)> {
    from_pack(p, c, paths, o, &Progress::none())
}

#[derive(Args, Clone, Default)]
pub struct GenericArgs {
    /// file units -> metres (0.01 = centimetres, 0.0254 = inches)
    #[arg(long, default_value_t = 1.0)]
    pub scale: f32,
    /// file axis pointing up: +x -x +y -y +z -z
    #[arg(long, default_value = "+y")]
    pub up: String,
    /// file axis pointing to the vehicle's front (nose)
    #[arg(long, default_value = "-z")]
    pub forward: String,
    /// the file is left-handed (no mirror into ZModeler space)
    #[arg(long)]
    pub left_handed: bool,
    /// reverse every triangle (faces pointing inward)
    #[arg(long)]
    pub flip_winding: bool,
    /// flip V on every UV channel
    #[arg(long)]
    pub flip_v: bool,
    /// smoothing angle (degrees) for normals the file does not have
    #[arg(long, default_value_t = 45.0)]
    pub smoothing: f32,
    /// extra folder searched for textures; repeatable
    #[arg(long = "texture-dir")]
    pub texture_dirs: Vec<PathBuf>,
    /// per-material choice: `SOURCE=shader:vehicle_paint1` or `SOURCE=existing:NAME`; repeatable
    #[arg(long = "material")]
    pub materials: Vec<String>,
}

impl GenericArgs {
    pub fn options(&self) -> Result<ImportOptions> {
        let ax = |s: &str, what: &str| Axis::parse(s).with_context(|| format!("--{what} {s:?}: want one of +x -x +y -y +z -z"));
        let mut map = Vec::new();
        for m in &self.materials {
            let (src, choice) = m.split_once('=').with_context(|| format!("--material {m:?}: want SOURCE=shader:NAME or SOURCE=existing:NAME"))?;
            let choice = match choice.split_once(':') {
                Some(("shader", n)) => MaterialChoice::Shader(n.trim().into()),
                Some(("existing", n)) => MaterialChoice::Existing(n.trim().into()),
                _ => bail!("--material {m:?}: want SOURCE=shader:NAME or SOURCE=existing:NAME"),
            };
            map.push(MaterialMap { source: src.trim().into(), choice });
        }
        if !(self.scale.is_finite() && self.scale > 0.0) {
            bail!("--scale must be a positive number");
        }
        Ok(ImportOptions {
            scale: self.scale,
            up: ax(&self.up, "up")?,
            forward: ax(&self.forward, "forward")?,
            source_left_handed: self.left_handed,
            flip_winding: self.flip_winding,
            flip_v: self.flip_v,
            smoothing_angle_deg: self.smoothing,
            texture_dirs: self.texture_dirs.clone(),
            material_map: map,
            no_own_metas: false,
        })
    }
}

#[derive(Args, Clone, Default)]
pub struct Target {
    /// create this new project folder (.upfit) from the model
    #[arg(long, conflicts_with = "into")]
    pub out: Option<PathBuf>,
    /// merge into this existing project (one undo step, saved)
    #[arg(long)]
    pub into: Option<PathBuf>,
    /// with --into: parent node name (default: top level; exported fixed to the chassis)
    #[arg(long, requires = "into")]
    pub parent: Option<String>,
    /// with --into: every imported face uses this project material
    #[arg(long, requires = "into")]
    pub use_material: Option<String>,
    /// print what would be imported, write nothing
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Subcommand, Clone)]
pub enum ImportCmd {
    /// What is inside a model file (format, companions, counts, materials, what would be dropped); writes nothing
    Info {
        file: PathBuf,
        #[command(flatten)]
        generic: GenericArgs,
    },
    /// GTA V vehicle: <name>.yft (+ <name>_hi.yft, <name>.ytd, <name>+hi.ytd found next to it or given).
    /// The car's own vehicles.meta, handling.meta, carvariations.meta and carcols.meta are read too: from
    /// the folder of the .yft, a data folder in it, or the data folder of the package it is in.
    /// A dlc.rpf or vehicles.rpf in place of the .yft works too: the files then come out of the archive
    Yft {
        /// the .yft (companions are found next to it; extra paths override), or one .rpf archive
        files: Vec<PathBuf>,
        /// which car of the .rpf, needed when it has several
        #[arg(long, value_name = "NAME")]
        car: Option<String>,
        /// folder of your GTA V, only for a .rpf with AES encryption: the key is read from its GTA5.exe and not saved
        #[arg(long)]
        gta: Option<PathBuf>,
        /// a .meta file of the car, or a folder with them; repeatable (then no other folder is searched)
        #[arg(long = "meta", value_name = "FILE_OR_FOLDER")]
        metas: Vec<PathBuf>,
        /// do not look for the car's own .meta files
        #[arg(long, conflicts_with = "metas")]
        no_own_meta: bool,
        #[command(flatten)]
        target: Target,
    },
    /// Wavefront OBJ (+ .mtl and textures)
    Obj {
        file: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        generic: GenericArgs,
    },
    /// glTF 2.0 (.gltf / .glb)
    Gltf {
        file: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        generic: GenericArgs,
    },
    /// Autodesk FBX 7.x, binary or ASCII: units and axes come from the file's own
    /// settings unless --manual-axes (then --scale / --up / --forward / --left-handed apply);
    /// skins, animations, cameras and lights are listed as not imported
    Fbx {
        file: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        generic: GenericArgs,
        /// ignore the file's unit scale and axis system; use --scale / --up / --forward
        #[arg(long)]
        manual_axes: bool,
    },
}

fn report_json(rep: &ImportReport) -> serde_json::Value {
    serde_json::to_value(rep).unwrap_or_default()
}

fn print_report(rep: &ImportReport) {
    for l in rep.to_text().lines() {
        crate::say!("{l}");
    }
}

pub fn run(cmd: ImportCmd) -> Result<i32> {
    crate::register_addon_checks()?;
    match cmd {
        ImportCmd::Info { file, generic } => {
            let o = if detect(&file) == FormatKind::Fbx && file.is_file() { fbx_options(&file, &generic, false).unwrap_or(generic.options()?) } else { generic.options()? };
            info(&file, &o)
        }
        ImportCmd::Yft { mut files, car, gta, metas, no_own_meta, target } => {
            if files.is_empty() {
                bail!("give the .yft to import");
            }
            let o = ImportOptions { no_own_metas: no_own_meta, ..Default::default() };
            if pack::is_pack(&files[0]) {
                let (p, car) = crate::rpf_cmd::pack_and_car(&files[0], gta.as_deref(), car.as_deref())?;
                let c = p.car(&car).context("car")?;
                // a .ytd given beside the pack is used in place of the one in it
                let mut paths = c.paths();
                for f in &files[1..] {
                    want(f, &[FormatKind::Yft, FormatKind::Ytd])?;
                }
                paths.extend(files[1..].iter().cloned());
                paths.extend(check_metas(&metas)?);
                return import_with(&c.files.yft, &|o| import_from_pack(&p, c, &paths, o), &o, &target);
            }
            if car.is_some() || gta.is_some() {
                bail!("--car and --gta are for .rpf archives; {} is none", files[0].display());
            }
            want(&files[0], &[FormatKind::Yft])?;
            files.extend(check_metas(&metas)?);
            import(&files, &o, &target)
        }
        ImportCmd::Obj { file, target, generic } => {
            want(&file, &[FormatKind::Obj])?;
            import(&[file], &generic.options()?, &target)
        }
        ImportCmd::Gltf { file, target, generic } => {
            want(&file, &[FormatKind::Gltf, FormatKind::Glb])?;
            import(&[file], &generic.options()?, &target)
        }
        ImportCmd::Fbx { file, target, generic, manual_axes } => {
            want(&file, &[FormatKind::Fbx])?;
            let o = fbx_options(&file, &generic, manual_axes)?;
            import(&[file], &o, &target)
        }
    }
}

/// Options for an FBX: the file's own units / axes (from its global settings) with the generic
/// flags that are not about the frame (smoothing, textures, flips, material map), or the generic
/// flags alone with `--manual-axes`.
fn fbx_options(file: &Path, g: &GenericArgs, manual: bool) -> Result<ImportOptions> {
    let o = g.options()?;
    if manual {
        return Ok(o);
    }
    let info = fbx::peek(file).with_context(|| format!("reading {}", file.display()))?;
    crate::say!(
        "{}: FBX {}.{} {}, {} m per unit, up {}, front {} (from the file; --manual-axes to override)",
        file.display(),
        info.version / 1000,
        info.version % 1000 / 100,
        if info.ascii { "ASCII" } else { "binary" },
        info.unit_metres,
        info.up.map(|a| format!("{a:?}")).unwrap_or("?".into()),
        info.front.map(|a| format!("{a:?}")).unwrap_or("?".into())
    );
    let s = info.suggested;
    Ok(ImportOptions { scale: s.scale, up: s.up, forward: s.forward, source_left_handed: s.source_left_handed, ..o })
}

/// The `--meta` paths, checked: a .meta file or a folder that exists.
pub fn check_metas(metas: &[PathBuf]) -> Result<Vec<PathBuf>> {
    for m in metas {
        if !m.exists() {
            bail!("--meta {}: file not found", m.display());
        }
        if m.is_file() && !m.extension().is_some_and(|e| e.eq_ignore_ascii_case("meta")) {
            bail!("--meta {}: not a .meta file", m.display());
        }
    }
    Ok(metas.to_vec())
}

fn want(file: &Path, kinds: &[FormatKind]) -> Result<()> {
    let k = detect(file);
    if !file.is_file() {
        bail!("{}: file not found", file.display());
    }
    if !kinds.contains(&k) {
        bail!("{}: this is a {} file, not {}", file.display(), k.label(), kinds.iter().map(|k| k.label()).collect::<Vec<_>>().join(" / "));
    }
    Ok(())
}

fn info(file: &Path, o: &ImportOptions) -> Result<i32> {
    let p = probe(file);
    let comp: Vec<serde_json::Value> = p.companions.iter().map(|c| json!({"path": c.path, "role": c.role, "exists": c.exists})).collect();
    crate::say!("{}: {}", file.display(), p.format.label());
    for c in &p.companions {
        crate::say!("  {:?}: {}{}", c.role, c.path.display(), if c.exists { "" } else { " (missing)" });
    }
    if let Some(r) = &p.refusal {
        out::json(&json!({"file": file, "format": p.format, "companions": comp, "refusal": r, "refusal_kind": p.refusal_kind}));
        bail!("{}: {r}", file.display());
    }
    let (scene, rep) = import_to_scene(&[file.to_path_buf()], o).with_context(|| format!("reading {}", file.display()))?;
    let pv = preview(&scene, 0);
    crate::say!("size {:.3} x {:.3} x {:.3} m (width x height x length)", pv.size[0], pv.size[1], pv.size[2]);
    for m in &pv.materials {
        crate::say!("  material {}: {} triangles, shader {}{}", m.name, m.triangles, m.default_shader, if m.textures.is_empty() { String::new() } else { format!(", textures {}", m.textures.join(", ")) });
    }
    print_report(&rep);
    out::json(&json!({"file": file, "format": p.format, "companions": comp, "size": pv.size, "min": pv.min, "max": pv.max, "materials": pv.materials, "report": report_json(&rep)}));
    Ok(out::findings_code(rep.warnings.len()))
}

fn import(files: &[PathBuf], o: &ImportOptions, t: &Target) -> Result<i32> {
    import_with(&files[0], &|o| import_to_scene(files, o), o, t)
}

/// `read` gets the model (from files or out of an archive); `file` is its name in messages.
fn import_with(file: &Path, read: &dyn Fn(&ImportOptions) -> upfit_import::Result<(Scene, ImportReport)>, o: &ImportOptions, t: &Target) -> Result<i32> {
    if t.out.is_none() && t.into.is_none() && !t.dry_run {
        bail!("give --out <new.upfit> (new project) or --into <project.upfit> (merge), or --dry-run");
    }
    if let Some(into) = &t.into {
        let mut p = Project::open(into).with_context(|| format!("opening project {}", into.display()))?;
        let parent = match &t.parent {
            Some(n) => {
                let s = p.scene();
                let i = s.nodes.iter().position(|x| x.name == *n).or_else(|| s.nodes.iter().position(|x| x.name.eq_ignore_ascii_case(n))).with_context(|| format!("--parent {n:?}: no such node in {}", into.display()))?;
                Some(p.node_id(i).context("node id")?)
            }
            None => None,
        };
        let label = Some(format!("Import {}", file.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()));
        let into_opts = IntoProject { label, parent, materials: t.use_material.clone().map(MaterialPolicy::UseExisting).unwrap_or_default(), material_map: o.material_map.clone(), ..Default::default() };
        let (scene, rep) = read(o)?;
        if t.dry_run {
            print_report(&rep);
            out::json(&json!({"dry_run": true, "into": into, "nodes": scene.nodes.len(), "report": report_json(&rep)}));
            return Ok(out::findings_code(rep.warnings.len()));
        }
        let r = upfit_import::merge::merge_scene(&mut p, scene, rep, &into_opts)?;
        p.save().with_context(|| format!("saving {}", into.display()))?;
        let s = p.scene();
        let roots: Vec<String> = r.roots.iter().filter_map(|id| p.node_index(*id)).map(|i| s.nodes[i].name.clone()).collect();
        crate::say!("imported into {}: {} node(s) under {}, roots {}; undo depth {} -> {}", into.display(), r.nodes.len(), t.parent.as_deref().unwrap_or("the scene root (exported fixed to the chassis)"), roots.join(", "), r.undo_depth_before, r.undo_depth_after);
        print_report(&r.report);
        out::json(&json!({"into": into, "roots": roots, "nodes": r.nodes.len(), "undo_depth": [r.undo_depth_before, r.undo_depth_after], "textures_reused": r.merge.textures_reused, "materials_reused": r.merge.materials_reused, "report": report_json(&r.report)}));
        return Ok(out::findings_code(r.report.warnings.len()));
    }
    let (scene, rep) = read(o)?;
    if t.dry_run {
        print_report(&rep);
        out::json(&json!({"dry_run": true, "nodes": scene.nodes.len(), "report": report_json(&rep)}));
        return Ok(out::findings_code(rep.warnings.len()));
    }
    let dir = t.out.clone().unwrap();
    if dir.exists() && std::fs::read_dir(&dir).map(|mut d| d.next().is_some()).unwrap_or(true) {
        bail!("{}: already exists and is not empty", dir.display());
    }
    let mut p = Project::create(&dir, scene).with_context(|| format!("creating {}", dir.display()))?;
    p.save()?;
    crate::say!("created {} from {}", dir.display(), file.display());
    print_report(&rep);
    out::json(&json!({"out": dir, "report": report_json(&rep)}));
    Ok(out::findings_code(rep.warnings.len()))
}

#[derive(Args, Clone)]
pub struct ObjOutArgs {
    /// .upfit project, .z3d, .yft, .obj or .gltf/.glb
    pub input: PathBuf,
    /// the .obj to write (a .mtl and the textures go next to it)
    #[arg(long)]
    pub out: PathBuf,
    /// export only this node and its children; repeatable (default: the whole scene)
    #[arg(long)]
    pub node: Vec<String>,
    /// metres -> file units (100 = centimetres)
    #[arg(long, default_value_t = 1.0)]
    pub scale: f32,
    #[arg(long, default_value = "+y")]
    pub up: String,
    #[arg(long, default_value = "-z")]
    pub forward: String,
    /// write a left-handed file (no X mirror out of ZModeler space)
    #[arg(long)]
    pub left_handed: bool,
    #[arg(long)]
    pub flip_v: bool,
    /// l0 (L0 + plain meshes, default) or all (every LOD slot and collision)
    #[arg(long, default_value = "l0")]
    pub lods: String,
    /// reference textures by name only (do not write .dds files)
    #[arg(long)]
    pub no_textures: bool,
}

pub fn export_obj_cmd(a: ObjOutArgs) -> Result<i32> {
    let scene = crate::load_scene(&a.input)?;
    let mut roots = Vec::new();
    for n in &a.node {
        roots.push(scene.nodes.iter().position(|x| x.name == *n).or_else(|| scene.nodes.iter().position(|x| x.name.eq_ignore_ascii_case(n))).with_context(|| format!("--node {n:?}: no such node"))?);
    }
    let ax = |s: &str, what: &str| Axis::parse(s).with_context(|| format!("--{what} {s:?}: want one of +x -x +y -y +z -z"));
    let o = ObjExportOptions {
        scale: a.scale,
        up: ax(&a.up, "up")?,
        forward: ax(&a.forward, "forward")?,
        right_handed: !a.left_handed,
        flip_v: a.flip_v,
        copy_textures: !a.no_textures,
        lods: match a.lods.to_ascii_lowercase().as_str() {
            "l0" => ObjLods::L0,
            "all" => ObjLods::All,
            x => bail!("--lods {x:?}: want l0 or all"),
        },
    };
    if let Some(d) = a.out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    let r = export_obj(&scene, &roots, &a.out, &o)?;
    crate::say!("{}: {} object(s), {} vertices, {} triangles, {} material(s), {} texture file(s)", a.out.display(), r.objects, r.vertices, r.triangles, r.materials, r.textures.len());
    for w in &r.warnings {
        crate::say!("warning: {w}");
    }
    out::json(&serde_json::to_value(&r).unwrap_or_default());
    Ok(out::findings_code(r.warnings.len()))
}
