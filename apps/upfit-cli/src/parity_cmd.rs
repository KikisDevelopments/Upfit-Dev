//! `upfit-cli refimage | instance | bake`: background reference images, instances
//! (linked copies) and ambient-occlusion / render-to-texture baking, with the same code as the
//! app (`upfit_scene::refimg`, `upfit_mesh::instance`, `upfit-bake`).
//!
//!   upfit-cli refimage list      my.upfit
//!   upfit-cli refimage add       my.upfit side.png --view left [--width-m 4.9 | --scale M_PER_PX]
//!                                [--offset X,Y] [--rotation DEG] [--opacity 0.5] [--in-front] [--locked]
//!   upfit-cli refimage set       my.upfit --id N [same options] [--visible yes|no] [--locked yes|no]
//!   upfit-cli refimage calibrate my.upfit --id N --p1 X,Y --p2 X,Y --distance M   (points in image pixels)
//!   upfit-cli refimage remove    my.upfit --id N
//!   upfit-cli instance list      my.upfit
//!   upfit-cli instance of        my.upfit --node NAME
//!   upfit-cli instance unique    my.upfit --node NAME [--node ...]
//!   upfit-cli instance replace   my.upfit --node TARGET [--node ...] --with SOURCE
//!   upfit-cli bake ao            my.upfit|car.z3d --node NAME [--node ...] --out ao.png|ao.dds
//!                                [--vertex] [--keep] [--diffuse] [quality options]
//!
//! Every changing command is ONE undo step in the project journal and saves the project.

use crate::axis_cmd::find_any_node;
use crate::out;
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use upfit_bake::{AoOptions, Occluders, Progress};
use upfit_project::Project;
use upfit_scene::edit::SceneEdit;
use upfit_scene::refimg::{self, Depth, ImageFormat, Placement, ReferenceImage, ReferenceImages, ViewKind};

fn open_project(p: &Path) -> Result<Project> {
    if !crate::package_cmd::is_project(p) {
        bail!("{}: not an Upfit project folder (save the .z3d as a project first)", p.display());
    }
    Project::open(p).with_context(|| format!("opening project {}", p.display()))
}

fn commit(p: &mut Project, edit: &SceneEdit) -> Result<()> {
    p.execute_scene_edit(edit).with_context(|| format!("applying {}", edit.label()))?;
    p.save().context("saving the project")?;
    Ok(())
}

fn pair(s: &str, what: &str) -> Result<[f32; 2]> {
    let v: Vec<f32> = s.split(',').map(|x| x.trim().parse::<f32>()).collect::<std::result::Result<_, _>>().with_context(|| format!("{what} {s:?}: want X,Y"))?;
    match v.as_slice() {
        [x, y] if x.is_finite() && y.is_finite() => Ok([*x, *y]),
        _ => bail!("{what} {s:?}: want two numbers X,Y"),
    }
}

fn nums<const N: usize>(s: &str, what: &str) -> Result<[f32; N]> {
    let v: Vec<f32> = s.split(',').map(|x| x.trim().parse::<f32>()).collect::<std::result::Result<_, _>>().with_context(|| format!("{what} {s:?}: want {N} numbers"))?;
    v.try_into().map_err(|_| anyhow::anyhow!("{what} {s:?}: want {N} comma-separated numbers"))
}

fn yes_no(s: &str, what: &str) -> Result<bool> {
    match s.to_ascii_lowercase().as_str() {
        "yes" | "true" | "on" | "1" => Ok(true),
        "no" | "false" | "off" | "0" => Ok(false),
        x => bail!("{what} {x:?}: want yes or no"),
    }
}

// ------------------------------------------------------------------ refimage --

#[derive(Subcommand)]
pub enum RefimageCmd {
    /// List the project's background reference images (per view and free planes)
    List {
        project: PathBuf,
    },
    /// Add a reference image (PNG / JPEG / DDS) to a view or a free plane; one undo step.
    /// Stored in the project, never exported into the vehicle package
    Add(RefAddArgs),
    /// Change a reference image (placement refused while it is locked unless --locked no)
    Set(RefSetArgs),
    /// Set the scale from two points of the image (pixels) and their real distance (metres);
    /// the first point stays where it is in the view
    Calibrate {
        project: PathBuf,
        #[arg(long)]
        id: u32,
        /// first point, image pixels X,Y (from the top-left corner)
        #[arg(long)]
        p1: String,
        /// second point, image pixels X,Y
        #[arg(long)]
        p2: String,
        /// real distance between the two points, metres
        #[arg(long)]
        distance: f32,
    },
    /// Remove a reference image (the picture stays in the project's image store)
    Remove {
        project: PathBuf,
        #[arg(long)]
        id: u32,
    },
}

#[derive(Args, Clone, Default)]
pub struct RefPlace {
    /// view: front, back, left, right, top, bottom
    #[arg(long, conflicts_with = "plane")]
    pub view: Option<String>,
    /// free image plane: centre X,Y,Z (metres) and rotation quaternion QX,QY,QZ,QW as
    /// `X,Y,Z;QX,QY,QZ,QW`
    #[arg(long)]
    pub plane: Option<String>,
    /// metres per image pixel
    #[arg(long, conflicts_with = "width_m")]
    pub scale: Option<f32>,
    /// image width in metres (sets the scale)
    #[arg(long)]
    pub width_m: Option<f32>,
    /// image centre in the view, metres X,Y (view right, view up)
    #[arg(long)]
    pub offset: Option<String>,
    /// in-plane rotation, degrees counter-clockwise
    #[arg(long)]
    pub rotation: Option<f32>,
    /// 0..1
    #[arg(long)]
    pub opacity: Option<f32>,
    /// mirror the picture left / right
    #[arg(long)]
    pub flip: Option<String>,
    #[arg(long)]
    pub name: Option<String>,
}

#[derive(Args)]
pub struct RefAddArgs {
    pub project: PathBuf,
    /// the picture (PNG, JPEG or DDS)
    pub image: PathBuf,
    #[command(flatten)]
    pub place: RefPlace,
    /// draw over the model (default: behind)
    #[arg(long)]
    pub in_front: bool,
    #[arg(long)]
    pub locked: bool,
}

#[derive(Args)]
pub struct RefSetArgs {
    pub project: PathBuf,
    #[arg(long)]
    pub id: u32,
    #[command(flatten)]
    pub place: RefPlace,
    /// behind | in-front
    #[arg(long)]
    pub depth: Option<String>,
    /// yes | no
    #[arg(long)]
    pub visible: Option<String>,
    /// yes | no
    #[arg(long)]
    pub locked: Option<String>,
}

fn apply_place(img: &mut ReferenceImage, a: &RefPlace) -> Result<()> {
    if let Some(v) = &a.view {
        img.placement = Placement::View(ViewKind::parse(v).with_context(|| format!("--view {v:?}: want front, back, left, right, top or bottom"))?);
    }
    if let Some(p) = &a.plane {
        let (o, r) = p.split_once(';').context("--plane: want X,Y,Z;QX,QY,QZ,QW")?;
        img.placement = Placement::Plane { origin: nums::<3>(o, "--plane origin")?, rotation: nums::<4>(r, "--plane rotation")? };
    }
    if let Some(s) = a.scale {
        img.scale = s;
    }
    if let Some(w) = a.width_m {
        if img.width == 0 || !(w.is_finite() && w > 0.0) {
            bail!("--width-m needs a positive width and a picture with a known size");
        }
        img.scale = w / img.width as f32;
    }
    if let Some(o) = &a.offset {
        img.offset = pair(o, "--offset")?;
    }
    if let Some(r) = a.rotation {
        img.rotation_deg = r;
    }
    if let Some(o) = a.opacity {
        img.opacity = o;
    }
    if let Some(f) = &a.flip {
        img.flip_h = yes_no(f, "--flip")?;
    }
    if let Some(n) = &a.name {
        img.name = n.clone();
    }
    Ok(())
}

fn ref_json(i: &ReferenceImage) -> serde_json::Value {
    serde_json::to_value(i).unwrap_or_default()
}

fn describe(i: &ReferenceImage) -> String {
    let place = match i.placement {
        Placement::View(v) => v.label().to_string(),
        Placement::Plane { origin, .. } => format!("plane at {:.3},{:.3},{:.3}", origin[0], origin[1], origin[2]),
    };
    let sz = i.size_m();
    format!(
        "#{} {} [{place}] {}x{} px = {:.3} x {:.3} m, offset {:.3},{:.3}, rotation {}, opacity {:.2}, {}{}{}",
        i.id,
        i.name,
        i.width,
        i.height,
        sz[0],
        sz[1],
        i.offset[0],
        i.offset[1],
        i.rotation_deg,
        i.opacity,
        if i.depth == Depth::InFront { "in front" } else { "behind" },
        if i.visible { "" } else { ", hidden" },
        if i.locked { ", locked" } else { "" }
    )
}

pub fn refimage(cmd: RefimageCmd) -> Result<i32> {
    match cmd {
        RefimageCmd::List { project } => {
            let p = open_project(&project)?;
            let l = ReferenceImages::from_scene(p.scene())?;
            for i in &l.images {
                crate::say!("{}", describe(i));
            }
            if l.images.is_empty() {
                crate::say!("no reference images");
            }
            out::json(&json!({"images": l.images.iter().map(ref_json).collect::<Vec<_>>()}));
            Ok(0)
        }
        RefimageCmd::Add(a) => {
            let mut p = open_project(&a.project)?;
            let bytes = std::fs::read(&a.image).with_context(|| format!("reading {}", a.image.display()))?;
            let format = ImageFormat::sniff(&bytes).with_context(|| format!("{}: not a PNG, JPEG or DDS picture", a.image.display()))?;
            let px = upfit_bake::image::decode(&bytes).map_err(|e| anyhow::anyhow!("{}: cannot be decoded: {e}", a.image.display()))?;
            let blob = p.put_image_blob(&bytes)?;
            let mut img = ReferenceImage {
                name: a.image.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
                blob,
                format,
                width: px.width,
                height: px.height,
                depth: if a.in_front { Depth::InFront } else { Depth::Behind },
                locked: a.locked,
                ..Default::default()
            };
            if a.place.view.is_none() && a.place.plane.is_none() {
                bail!("give --view front|back|left|right|top|bottom or --plane X,Y,Z;QX,QY,QZ,QW");
            }
            apply_place(&mut img, &a.place)?;
            let (e, id) = refimg::add_edit(p.scene(), img)?;
            commit(&mut p, &e)?;
            let l = ReferenceImages::from_scene(p.scene())?;
            let i = l.get(id).context("added image")?;
            crate::say!("added {}", describe(i));
            out::json(&json!({"added": ref_json(i)}));
            Ok(0)
        }
        RefimageCmd::Set(a) => {
            let mut p = open_project(&a.project)?;
            let mut err = None;
            let e = refimg::set_edit(p.scene(), a.id, |img| {
                let r = (|| -> Result<()> {
                    apply_place(img, &a.place)?;
                    if let Some(d) = &a.depth {
                        img.depth = match d.to_ascii_lowercase().as_str() {
                            "behind" => Depth::Behind,
                            "in-front" | "front" | "in_front" => Depth::InFront,
                            x => bail!("--depth {x:?}: want behind or in-front"),
                        };
                    }
                    if let Some(v) = &a.visible {
                        img.visible = yes_no(v, "--visible")?;
                    }
                    if let Some(v) = &a.locked {
                        img.locked = yes_no(v, "--locked")?;
                    }
                    Ok(())
                })();
                err = r.err();
            })?;
            if let Some(e) = err {
                return Err(e);
            }
            match e {
                Some(e) => commit(&mut p, &e)?,
                None => crate::say!("nothing changed"),
            }
            let l = ReferenceImages::from_scene(p.scene())?;
            let i = l.get(a.id).context("image")?;
            crate::say!("{}", describe(i));
            out::json(&json!({"image": ref_json(i)}));
            Ok(0)
        }
        RefimageCmd::Calibrate { project, id, p1, p2, distance } => {
            let mut p = open_project(&project)?;
            let l = ReferenceImages::from_scene(p.scene())?;
            let img = l.get(id).with_context(|| format!("no reference image {id}"))?.clone();
            let (a, b) = (pair(&p1, "--p1")?, pair(&p2, "--p2")?);
            let cal = refimg::calibrate(&img, img.pixel_to_view(a), img.pixel_to_view(b), distance)?;
            let e = refimg::set_edit(p.scene(), id, |i| *i = cal.clone())?.context("the scale is already right")?;
            commit(&mut p, &e)?;
            crate::say!("scale {:.6} m per pixel (was {:.6}); {}", cal.scale, img.scale, describe(&cal));
            out::json(&json!({"image": ref_json(&cal), "previous_scale": img.scale}));
            Ok(0)
        }
        RefimageCmd::Remove { project, id } => {
            let mut p = open_project(&project)?;
            let e = refimg::remove_edit(p.scene(), id)?;
            commit(&mut p, &e)?;
            crate::say!("removed reference image {id}");
            out::json(&json!({"removed": id}));
            Ok(0)
        }
    }
}

// ------------------------------------------------------------------ instance --

#[derive(Subcommand)]
pub enum InstanceCmd {
    /// Meshes shared by several nodes (instance groups) and parts that are instances of each other
    List { project: PathBuf },
    /// Every node / part sharing geometry with this one ("select all instances of this")
    Of {
        project: PathBuf,
        #[arg(long)]
        node: String,
    },
    /// Give nodes / parts their own copy of shared geometry (LOD and collision slots included);
    /// one undo step
    Unique {
        project: PathBuf,
        /// repeatable
        #[arg(long, required = true)]
        node: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Replace the geometry of nodes / parts with an instance of another one (slots matched
    /// by LOD level); one undo step
    Replace {
        project: PathBuf,
        /// target(s), repeatable
        #[arg(long, required = true)]
        node: Vec<String>,
        /// the part whose geometry they will share
        #[arg(long)]
        with: String,
        #[arg(long)]
        dry_run: bool,
    },
}

fn names(s: &upfit_scene::Scene, v: &[usize]) -> Vec<String> {
    v.iter().map(|&i| s.nodes[i].name.clone()).collect()
}

fn find_node(s: &upfit_scene::Scene, spec: &str) -> Result<usize> {
    // exact node (a slot stays a slot here), else the axis-owner rule of the other commands
    if !spec.starts_with('#') {
        let hits: Vec<usize> = (0..s.nodes.len()).filter(|&i| s.nodes[i].name.eq_ignore_ascii_case(spec)).collect();
        if hits.len() == 1 {
            return Ok(hits[0]);
        }
    }
    find_any_node(s, spec)
}

pub fn instance(cmd: InstanceCmd) -> Result<i32> {
    use upfit_mesh::instance::*;
    match cmd {
        InstanceCmd::List { project } => {
            let p = open_project(&project)?;
            let s = p.scene();
            let g = instance_groups(s);
            let parts = part_groups(s);
            for x in &g {
                crate::say!("mesh {} ({}) shared by {}: {}", x.mesh, s.meshes[x.mesh].name, x.nodes.len(), names(s, &x.nodes).join(", "));
            }
            for x in &parts {
                crate::say!("parts sharing geometry: {}", names(s, x).join(", "));
            }
            if g.is_empty() {
                crate::say!("no shared meshes");
            }
            out::json(&json!({"groups": g.iter().map(|x| json!({"mesh": x.mesh, "nodes": names(s, &x.nodes)})).collect::<Vec<_>>(), "parts": parts.iter().map(|x| names(s, x)).collect::<Vec<_>>()}));
            Ok(0)
        }
        InstanceCmd::Of { project, node } => {
            let p = open_project(&project)?;
            let s = p.scene();
            let n = find_node(s, &node)?;
            let v = instances_of(s, n);
            crate::say!("{}", names(s, &v).join(", "));
            out::json(&json!({"node": s.nodes[n].name, "instances": names(s, &v)}));
            Ok(0)
        }
        InstanceCmd::Unique { project, node, dry_run } => {
            let mut p = open_project(&project)?;
            let ns = node.iter().map(|n| find_node(p.scene(), n)).collect::<Result<Vec<_>>>()?;
            let mu = make_unique(p.scene(), &ns)?;
            let changed: Vec<String> = mu.changed.iter().map(|c| p.scene().nodes[c.0].name.clone()).collect();
            for n in &mu.notes {
                crate::say!("{n}");
            }
            if let (Some(e), false) = (&mu.edit, dry_run) {
                commit(&mut p, e)?;
            }
            out::json(&json!({"changed": changed, "notes": mu.notes, "dry_run": dry_run}));
            Ok(0)
        }
        InstanceCmd::Replace { project, node, with, dry_run } => {
            let mut p = open_project(&project)?;
            let ns = node.iter().map(|n| find_node(p.scene(), n)).collect::<Result<Vec<_>>>()?;
            let src = find_node(p.scene(), &with)?;
            let r = replace_with_instance(p.scene(), &ns, src)?;
            let changed: Vec<String> = r.changed.iter().map(|c| p.scene().nodes[c.0].name.clone()).collect();
            crate::say!("{} node(s) now share {}'s geometry: {}", changed.len(), p.scene().nodes[src].name, changed.join(", "));
            for n in &r.notes {
                crate::say!("{n}");
            }
            if let (Some(e), false) = (&r.edit, dry_run) {
                commit(&mut p, e)?;
            }
            out::json(&json!({"changed": changed, "orphaned_meshes": r.orphaned, "notes": r.notes, "dry_run": dry_run}));
            Ok(0)
        }
    }
}

// ------------------------------------------------------------------ bake --

#[derive(Subcommand)]
pub enum BakeCmd {
    /// Ambient occlusion of parts into a texture (PNG / DDS, laid out by a UV channel) or, with
    /// --vertex, into the vertex colour channel that is safe for the part's shader (Colour0 red
    /// on generic vehicle shaders; refused otherwise)
    Ao(BakeArgs),
}

#[derive(Args)]
pub struct BakeArgs {
    /// project (.upfit) or any model the CLI opens (.z3d, .yft, ...; texture bakes only)
    pub input: PathBuf,
    /// part(s) to bake (name or #index; a compound part bakes its L0 slots); repeatable
    #[arg(long, required = true)]
    pub node: Vec<String>,
    /// write the picture here (.png or .dds); texture bakes
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// bake into vertex colours instead of a texture (project only; one undo step, saved)
    #[arg(long)]
    pub vertex: bool,
    /// keep the baked picture in the project (image store + list; one undo step, saved)
    #[arg(long)]
    pub keep: bool,
    /// render to texture: the part's diffuse texture multiplied by AO
    #[arg(long)]
    pub diffuse: bool,
    /// with --vertex: bake and report only, change nothing (works on any model the CLI opens)
    #[arg(long)]
    pub dry_run: bool,
    #[arg(long, default_value_t = 1024)]
    pub resolution: u32,
    /// UV channel the texture is laid out by
    #[arg(long, default_value_t = 0)]
    pub uv: usize,
    #[arg(long, default_value_t = 64)]
    pub samples: u32,
    /// metres; longer rays count as open sky
    #[arg(long, default_value_t = 0.5)]
    pub distance: f32,
    /// metres
    #[arg(long, default_value_t = 0.002)]
    pub bias: f32,
    /// edge dilation, pixels
    #[arg(long, default_value_t = 4)]
    pub padding: u32,
    /// selection | car | car-no-glass
    #[arg(long, default_value = "car")]
    pub occluders: String,
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    /// 0 = all cores
    #[arg(long, default_value_t = 0)]
    pub threads: usize,
    /// value of a fully occluded texel / vertex (0..255)
    #[arg(long, default_value_t = 0)]
    pub darkest: u8,
    /// bake even when UVs overlap (shared texels get the average)
    #[arg(long)]
    pub allow_overlap: bool,
}

pub fn bake(cmd: BakeCmd) -> Result<i32> {
    let BakeCmd::Ao(a) = cmd;
    let occluders = match a.occluders.to_ascii_lowercase().as_str() {
        "selection" => Occluders::Selection,
        "car" | "whole-car" => Occluders::WholeCar,
        "car-no-glass" | "no-glass" => Occluders::WholeCarWithoutGlass,
        x => bail!("--occluders {x:?}: want selection, car or car-no-glass"),
    };
    let opts = AoOptions {
        resolution: a.resolution,
        uv_channel: a.uv,
        samples: a.samples,
        max_distance: a.distance,
        bias: a.bias,
        padding: a.padding,
        occluders,
        seed: a.seed,
        threads: a.threads,
        darkest: a.darkest,
        allow_overlap: a.allow_overlap,
    };
    let is_project = crate::package_cmd::is_project(&a.input);
    if ((a.vertex && !a.dry_run) || a.keep) && !is_project {
        bail!("--vertex and --keep change the project: give a project folder (.upfit) (or --vertex --dry-run)");
    }
    if !a.vertex && a.out.is_none() && !a.keep {
        bail!("give --out ao.png|ao.dds, --keep, or --vertex");
    }
    let mut project = if is_project { Some(open_project(&a.input)?) } else { None };
    let scene_owned;
    let scene = match &project {
        Some(p) => p.scene(),
        None => {
            scene_owned = crate::load_scene(&a.input)?;
            &scene_owned
        }
    };
    let nodes = a.node.iter().map(|n| find_node(scene, n)).collect::<Result<Vec<_>>>()?;
    let cancel = AtomicBool::new(false);
    let last = std::sync::Mutex::new(-1i32);
    let report = |stage: &str, f: f32| {
        let pct = (f * 10.0) as i32;
        let mut l = last.lock().unwrap();
        if pct != *l {
            *l = pct;
            if !out::get().json && !out::get().quiet {
                eprintln!("  {stage} {:.0}%", f * 100.0);
            }
        }
    };
    let progress = Progress { report: &report, cancel: Some(&cancel) };
    if a.vertex {
        let vb = upfit_bake::bake_ao_vertex(scene, &nodes, &opts, &progress)?;
        let st = vb.stats.clone();
        for n in &vb.notes {
            crate::say!("{n}");
        }
        let per: Vec<serde_json::Value> = vb.per_node.iter().map(|(n, ch, v)| json!({"node": scene.nodes[*n].name, "channel": ch.label(), "vertices": v.len(), "mean": v.iter().map(|&x| x as f64).sum::<f64>() / v.len().max(1) as f64})).collect();
        if !a.dry_run {
            commit(project.as_mut().unwrap(), &vb.edit)?;
        }
        crate::say!("{}baked AO into {} part(s): {} vertices, {} rays, {:.0} ms (BVH {:.0} ms, {} occluder triangles, {} threads)", if a.dry_run { "(dry run) " } else { "" }, st.targets, st.points, st.rays, st.ms_total, st.ms_bvh, st.occluder_triangles, st.threads);
        out::json(&json!({"vertex": per, "stats": st, "notes": vb.notes}));
        return Ok(0);
    }
    let tb = if a.diffuse { upfit_bake::render_to_texture(scene, &nodes, &opts, &progress)? } else { upfit_bake::bake_ao_texture(scene, &nodes, &opts, &progress)? };
    let st = tb.stats.clone();
    for n in &tb.notes {
        crate::say!("{n}");
    }
    if let Some(o) = &a.out {
        let bytes = match o.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
            Some("png") => upfit_bake::image::encode_png(&tb.image).map_err(anyhow::Error::msg)?,
            Some("dds") => upfit_bake::image::encode_dds(&tb.image),
            _ => bail!("--out {}: want a .png or .dds file", o.display()),
        };
        if let Some(d) = o.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(o, bytes).with_context(|| format!("writing {}", o.display()))?;
        crate::say!("wrote {}", o.display());
    }
    let mut kept = None;
    if a.keep {
        let p = project.as_mut().unwrap();
        let name = format!("{} {}", if a.diffuse { "Diffuse x AO" } else { "AO" }, a.node.join(", "));
        let kind = if a.diffuse { upfit_bake::store::BakedKind::DiffuseTimesAo } else { upfit_bake::store::BakedKind::AmbientOcclusion };
        let (e, id) = upfit_bake::store::keep_image(p, &name, kind, &tb.image, &nodes, &opts).map_err(anyhow::Error::msg)?;
        commit(p, &e)?;
        crate::say!("kept in the project as baked image #{id}");
        kept = Some(id);
    }
    let covered = tb.covered.iter().filter(|&&c| c).count();
    crate::say!(
        "baked {}x{} ({} texels covered) for {} part(s): {} rays, {:.0} ms (BVH {:.0} ms, trace {:.0} ms, {} occluder triangles, {} threads)",
        tb.image.width,
        tb.image.height,
        covered,
        st.targets,
        st.rays,
        st.ms_total,
        st.ms_bvh,
        st.ms_trace,
        st.occluder_triangles,
        st.threads
    );
    out::json(&json!({"out": a.out, "width": tb.image.width, "height": tb.image.height, "covered": covered, "overlaps": tb.overlaps, "kept": kept, "stats": st, "notes": tb.notes}));
    Ok(out::findings_code(tb.overlaps.len()))
}
