//! `upfit-cli mesh`: scriptable mesh editing on a project, same code as the app
//! (`upfit_mesh`).
//!
//!   upfit-cli mesh info  my.upfit|car.z3d [--node NAME]
//!   upfit-cli mesh weld  my.upfit --node NAME [--tolerance 0.0001] [--faces 0-9,12 | --material M]
//!   upfit-cli mesh recalc-normals my.upfit --node NAME [--angle 45] [--weighting angle|area|uniform] [--faces ..]
//!   upfit-cli mesh flip  my.upfit --node NAME (--faces .. | --material M | --all)
//!   upfit-cli mesh detach my.upfit --node NAME (--faces .. | --material M) [--name NEW] [--copy]
//!   upfit-cli mesh attach my.upfit --node NAME --other NAME
//!   upfit-cli mesh axis center|reset-world|reset-parent|copy-from|set|to-dummy ...
//!   (`crate::axis_cmd`)
//!
//! Every changing command is ONE undo step in the project journal and saves the project
//! (`--dry-run`: compute and report only). Findings (for `--strict` -> exit 1): degenerate
//! triangles and non-manifold edges reported by `info`.

use crate::out;
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::json;
use std::path::{Path, PathBuf};
use upfit_mesh::*;
use upfit_project::Project;
use upfit_scene::Scene;

#[derive(Args, Clone, Default)]
pub struct Target {
    /// mesh node: its name (case-insensitive) or `#index`
    #[arg(long)]
    pub node: String,
}

#[derive(Args, Clone, Default)]
pub struct Faces {
    /// triangles of the node's mesh: ranges like `0-41,57`
    #[arg(long)]
    pub faces: Option<String>,
    /// every triangle using this material (scene material index or name)
    #[arg(long)]
    pub material: Option<String>,
    /// every triangle of the node
    #[arg(long)]
    pub all: bool,
}

#[derive(Subcommand)]
pub enum MeshCmd {
    /// Mesh statistics: render vs logical vertices (seams), edges, borders, non-manifold edges,
    /// hard edges, degenerate triangles, sub-meshes and attribute sets. Without --node: one line
    /// per mesh node (a .z3d works too)
    Info {
        input: PathBuf,
        #[arg(long)]
        node: Option<String>,
    },
    /// Weld vertices closer than --tolerance (default: the whole node). Render vertices are
    /// merged only where every attribute matches, so UV seams survive
    Weld {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        faces: Faces,
        /// metres
        #[arg(long, default_value_t = 0.0001)]
        tolerance: f32,
        #[arg(long)]
        dry_run: bool,
    },
    /// Recalculate normals from the geometry: smooth across edges flatter than --angle degrees,
    /// hard (split) across sharper ones (default: the whole node)
    RecalcNormals {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        faces: Faces,
        #[arg(long, default_value_t = 45.0)]
        angle: f32,
        /// angle | area | uniform
        #[arg(long, default_value = "angle")]
        weighting: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Flip triangles: winding reversed, normals negated
    Flip {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        faces: Faces,
        #[arg(long)]
        dry_run: bool,
    },
    /// Move triangles to a new mesh node next to the source (same parent, transform, LOD slot and
    /// materials)
    Detach {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        faces: Faces,
        /// name of the new node (default <node>_detached)
        #[arg(long)]
        name: Option<String>,
        /// keep the triangles in the source too
        #[arg(long)]
        copy: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Merge mesh node --other into --node (geometry moved into its space, materials kept,
    /// --other removed)
    Attach {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        #[arg(long)]
        other: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Local axes (pivot) of a node, moved WITHOUT moving its geometry: center,
    /// reset-world, reset-parent, copy-from, set, to-dummy
    Axis {
        #[command(subcommand)]
        cmd: crate::axis_cmd::AxisCmd,
    },
    /// Convert to Compound: package a mesh node (or the dummy Convert to Dummy
    /// made) into a compound part whose L0..L4 / collision slots hold the meshes
    ToCompound(crate::node_cmd::CompoundArgs),
    /// Add a primitive (box, cylinder, cone, sphere, capsule, plane) as a new mesh node under
    /// --parent, or with --collision as a [COL] mesh of that part
    Primitive(crate::create_cmd::PrimitiveArgs),
    /// Add hand-built faces from existing vertices (vN) and new points: one polygon, a fan or a
    /// strip
    Polygon(crate::create_cmd::PolygonArgs),
    /// Fill the open hole(s) touched by --edges / --vertices (or --all) with triangles
    /// (ear clipping); refuses holes that are far from flat
    FillHole(crate::create_cmd::FillArgs),
    /// Join two open border loops with a band of faces
    Bridge(crate::create_cmd::BridgeArgs),
    /// Break vertices: every face gets its own copy, so faces can be pulled apart
    Break(crate::create_cmd::BreakArgs),
    /// Connect two corners of one flat polygon with a new edge
    Connect(crate::create_cmd::ConnectArgs),
    /// Align vertices to an axis value, a line or a plane, the shortest way or --along a
    /// direction
    Align(crate::create_cmd::AlignArgs),
    /// Open (boundary) edges, holes, non-manifold edges / vertices, degenerate faces, isolated
    /// vertices, hard edges, smoothing regions; --list prints ids for fill-hole and others
    SelectInfo(crate::create_cmd::SelectInfoArgs),
}

/// A bad option value is a usage error (exit 2, like clap's own).
pub(crate) fn usage(e: anyhow::Error) -> Result<i32> {
    if out::get().json {
        println!("{}", serde_json::to_string_pretty(&json!({"ok": false, "error": format!("{e:#}")})).unwrap_or_default());
    }
    eprintln!("error: {e:#}");
    Ok(2)
}

pub(crate) fn open_project(p: &Path) -> Result<Project> {
    if !crate::package_cmd::is_project(p) {
        bail!("{}: not an Upfit project folder (save the .z3d as a project first, e.g. in the app or with `upfit-cli library new-project`)", p.display());
    }
    Project::open(p).with_context(|| format!("opening project {}", p.display()))
}

/// Node index from a name or `#index` (usage error when unknown / ambiguous).
pub fn find_node(s: &Scene, spec: &str) -> Result<usize> {
    if let Some(i) = spec.strip_prefix('#') {
        let i: usize = i.parse().with_context(|| format!("--node {spec:?}: not an index"))?;
        if i >= s.nodes.len() {
            bail!("--node {spec}: the scene has {} nodes", s.nodes.len());
        }
        return Ok(i);
    }
    let hits: Vec<usize> = s.nodes.iter().enumerate().filter(|(_, n)| n.mesh.is_some() && n.name.eq_ignore_ascii_case(spec)).map(|(i, _)| i).collect();
    match hits.len() {
        1 => Ok(hits[0]),
        0 => bail!("--node {spec:?}: no mesh node with that name"),
        _ => bail!("--node {spec:?}: {} mesh nodes have that name ({}); use #index", hits.len(), hits.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(", ")),
    }
}

pub(crate) fn material_index(s: &Scene, spec: &str) -> Result<usize> {
    if let Ok(i) = spec.parse::<usize>() {
        if i < s.materials.len() {
            return Ok(i);
        }
        bail!("--material {i}: the scene has {} materials", s.materials.len());
    }
    s.materials.iter().position(|m| m.name.eq_ignore_ascii_case(spec)).with_context(|| format!("--material {spec:?}: no material with that name"))
}

/// The face selection of `f` on node `n` (`default_all`: no option = every face).
pub(crate) fn selection(s: &Scene, n: usize, f: &Faces, default_all: bool) -> Result<SubSelection> {
    let (_, m) = node_mesh(s, n)?;
    let nf = (m.indices.len() / 3) as u32;
    let picked = [f.faces.is_some(), f.material.is_some(), f.all].iter().filter(|x| **x).count();
    if picked > 1 {
        bail!("use only one of --faces, --material, --all");
    }
    if let Some(r) = &f.faces {
        let v = upfit_scene::vcol::decode_verts(r).with_context(|| format!("--faces {r:?}: want ranges like 0-41,57"))?;
        if let Some(bad) = v.iter().find(|&&x| x >= nf) {
            bail!("--faces: triangle {bad} out of range (the mesh has {nf})");
        }
        return Ok(SubSelection::faces(v));
    }
    if let Some(mat) = &f.material {
        let mi = material_index(s, mat)?;
        let t = Topology::new(m);
        let sel = SubSelection::by_material(&t, m, mi);
        if sel.is_empty() {
            bail!("--material {mat:?}: the node has no triangles with that material");
        }
        return Ok(sel);
    }
    if f.all || default_all {
        return Ok(SubSelection::faces(0..nf));
    }
    bail!("choose the triangles: --faces, --material or --all")
}

fn info_json(i: &MeshInfo) -> serde_json::Value {
    serde_json::to_value(i).unwrap_or_default()
}

fn info_line(i: &MeshInfo) -> String {
    format!(
        "#{:<4} {:<28} {:>7} render / {:>7} logical vertices, {:>7} triangles, {:>6} border, {:>4} non-manifold, {:>5} hard edges, {:>3} degenerate",
        i.node, i.name, i.render_vertices, i.logical_vertices, i.faces, i.border_edges, i.non_manifold_edges, i.hard_edges, i.degenerate_faces
    )
}

/// Apply `edit` (ONE journaled step) and save, or only report with `dry_run`.
pub(crate) fn commit(p: &mut Project, path: &Path, node: usize, node_after: usize, edit: Option<upfit_scene::edit::SceneEdit>, dry_run: bool, extra: serde_json::Value) -> Result<i32> {
    let before = info(p.scene(), node).ok();
    let Some(edit) = edit else {
        out::json(&json!({ "ok": true, "changed": false, "node": node, "before": before.as_ref().map(info_json), "detail": extra }));
        say!("nothing to change");
        return Ok(0);
    };
    let label = edit.label();
    let mut payload = 0usize;
    let mut flat = vec![&edit];
    while let Some(e) = flat.pop() {
        match e {
            upfit_scene::edit::SceneEdit::Mesh(m) => payload += m.payload_bytes(),
            upfit_scene::edit::SceneEdit::Batch { edits, .. } => flat.extend(edits.iter()),
            _ => {}
        }
    }
    let depth = p.undo_depth();
    if !dry_run {
        p.execute_scene_edit(&edit).with_context(|| format!("applying {label}"))?;
        p.save().with_context(|| format!("saving {}", path.display()))?;
    }
    let after = if dry_run { None } else { info(p.scene(), node_after).ok() };
    out::json(&json!({
        "ok": true, "changed": true, "dry_run": dry_run, "label": label, "node": node,
        "undo_steps": p.undo_depth() - depth, "geometry_payload_bytes": payload,
        "before": before.as_ref().map(info_json), "after": after.as_ref().map(info_json), "detail": extra,
    }));
    say!("{label}{}", if dry_run { " - dry run, nothing written" } else { " - one undo step, project saved" });
    if let (Some(b), Some(a)) = (&before, &after) {
        say!("before {}", info_line(b));
        say!("after  {}", info_line(a));
    }
    Ok(0)
}

pub fn run(cmd: MeshCmd) -> Result<i32> {
    match cmd {
        MeshCmd::Info { input, node } => {
            let scene = crate::load_scene(&input)?;
            let nodes: Vec<usize> = match &node {
                Some(spec) => match find_node(&scene, spec) {
                    Ok(n) => vec![n],
                    Err(e) => return usage(e),
                },
                None => scene.nodes.iter().enumerate().filter(|(_, n)| n.mesh.is_some()).map(|(i, _)| i).collect(),
            };
            let infos: Vec<MeshInfo> = nodes.iter().filter_map(|&n| info(&scene, n).ok()).collect();
            let findings: usize = infos.iter().map(|i| i.degenerate_faces + i.non_manifold_edges).sum();
            out::json(&json!({ "ok": true, "nodes": infos.iter().map(info_json).collect::<Vec<_>>(), "findings": findings }));
            for i in &infos {
                say!("{}", info_line(i));
            }
            if node.is_some() {
                if let Some(i) = infos.first() {
                    say!("sub-meshes {}, uv sets {}, colour sets {}, normals {}, tangents {}, faces per material {:?}{}", i.submeshes, i.uv_sets, i.color_sets, i.has_normals, i.has_tangents, i.faces_per_material, if i.shared_with.is_empty() { String::new() } else { format!(", mesh shared with nodes {:?}", i.shared_with) });
                }
            }
            Ok(out::findings_code(findings))
        }
        MeshCmd::Weld { project, target, faces, tolerance, dry_run } => {
            if !(tolerance > 0.0) {
                return usage(anyhow::anyhow!("--tolerance must be > 0"));
            }
            let mut p = open_project(&project)?;
            let (n, sel) = match find_node(p.scene(), &target.node).and_then(|n| Ok((n, selection(p.scene(), n, &faces, true)?))) {
                Ok(x) => x,
                Err(e) => return usage(e),
            };
            let e = weld(p.scene(), n, &sel, WeldOptions { tolerance })?;
            commit(&mut p, &project, n, n, e, dry_run, json!({ "tolerance": tolerance }))
        }
        MeshCmd::RecalcNormals { project, target, faces, angle, weighting, dry_run } => {
            let w = match weighting.to_ascii_lowercase().as_str() {
                "angle" => upfit_mesh::normals::Weighting::Angle,
                "area" => upfit_mesh::normals::Weighting::Area,
                "uniform" => upfit_mesh::normals::Weighting::Uniform,
                x => return usage(anyhow::anyhow!("--weighting {x:?}: want angle, area or uniform")),
            };
            if !(0.0..=180.0).contains(&angle) {
                return usage(anyhow::anyhow!("--angle {angle}: want 0..180 degrees"));
            }
            let mut p = open_project(&project)?;
            let (n, sel) = match find_node(p.scene(), &target.node).and_then(|n| Ok((n, selection(p.scene(), n, &faces, true)?))) {
                Ok(x) => x,
                Err(e) => return usage(e),
            };
            let e = recalc_normals(p.scene(), n, &sel, RecalcOptions { angle_deg: angle, weighting: w })?;
            commit(&mut p, &project, n, n, e, dry_run, json!({ "angle": angle, "weighting": weighting }))
        }
        MeshCmd::Flip { project, target, faces, dry_run } => {
            let mut p = open_project(&project)?;
            let (n, sel) = match find_node(p.scene(), &target.node).and_then(|n| Ok((n, selection(p.scene(), n, &faces, false)?))) {
                Ok(x) => x,
                Err(e) => return usage(e),
            };
            let e = flip(p.scene(), n, &sel)?;
            commit(&mut p, &project, n, n, e, dry_run, json!({ "faces": sel.len() }))
        }
        MeshCmd::Detach { project, target, faces, name, copy, dry_run } => {
            let mut p = open_project(&project)?;
            let (n, sel) = match find_node(p.scene(), &target.node).and_then(|n| Ok((n, selection(p.scene(), n, &faces, false)?))) {
                Ok(x) => x,
                Err(e) => return usage(e),
            };
            let out = detach_with_outcome(p.scene(), n, &sel, &DetachOptions { name, keep_original: copy })?;
            let new_node = out.as_ref().and_then(|o| o.new_node);
            let r = commit(&mut p, &project, n, n, out.map(|o| o.edit), dry_run, json!({ "faces": sel.len(), "new_node": new_node }))?;
            if let (Some(nn), false) = (new_node, dry_run) {
                if let Ok(i) = info(p.scene(), nn) {
                    say!("new    {}", info_line(&i));
                }
            }
            Ok(r)
        }
        MeshCmd::Attach { project, target, other, dry_run } => {
            let mut p = open_project(&project)?;
            let (n, o) = match find_node(p.scene(), &target.node).and_then(|n| Ok((n, find_node(p.scene(), &other)?))) {
                Ok(x) => x,
                Err(e) => return usage(e),
            };
            let other_name = p.scene().nodes[o].name.clone();
            let e = attach(p.scene(), n, o)?;
            // the target's index shifts down when a node before it is removed
            let n_after = if o < n { n - 1 } else { n };
            commit(&mut p, &project, n, n_after, e, dry_run, json!({ "other": other_name }))
        }
        MeshCmd::Axis { cmd } => crate::axis_cmd::run(cmd),
        MeshCmd::ToCompound(a) => crate::node_cmd::to_compound(a),
        MeshCmd::Primitive(a) => crate::create_cmd::primitive(a),
        MeshCmd::Polygon(a) => crate::create_cmd::polygon(a),
        MeshCmd::FillHole(a) => crate::create_cmd::fill_hole_cmd(a),
        MeshCmd::Bridge(a) => crate::create_cmd::bridge(a),
        MeshCmd::Break(a) => crate::create_cmd::break_cmd(a),
        MeshCmd::Connect(a) => crate::create_cmd::connect(a),
        MeshCmd::Align(a) => crate::create_cmd::align(a),
        MeshCmd::SelectInfo(a) => crate::create_cmd::select_info(a),
    }
}
