//! `upfit-cli node copy|mirror` and `upfit-cli mesh to-compound`: copy objects
//! (with children, compound parts as one, mirrored copies), mirror objects in place, and
//! ZModeler's Convert to Compound, with the same code as the app (`upfit_mesh::copy`,
//! `upfit_mesh::compound`).
//!
//!   upfit-cli node copy   my.upfit --node NAME [--with-children] [--name NEW] [--parent P | --top-level]
//!                         [--offset X,Y,Z] [--mirror x|y|z] [--mirror-base world|node|parent|X,Y,Z]
//!                         [--mirror-what both|geometry|axes] [--no-affect-children] [--instance]
//!                         [--suffix _b] [--dry-run]
//!   upfit-cli node mirror my.upfit --node NAME [--axis x|y|z] [--base ...] [--what ...] [--no-affect-children]
//!   upfit-cli mesh to-compound my.upfit --node NAME [--slot NODE=L1 ...] [--dry-run]
//!
//! Every changing command is ONE undo step in the project journal and saves the project.

use crate::axis_cmd::find_any_node;
use crate::out;
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::json;
use std::path::{Path, PathBuf};
use upfit_mesh::compound::{plan_compound, CompoundOptions};
use upfit_mesh::copy::*;
use upfit_mesh::{MirrorAxis, PlaneBase};
use upfit_project::Project;
use upfit_scene::edit::SceneEdit;
use upfit_scene::{glam, LodLevel};

#[derive(Subcommand)]
pub enum NodeCmd {
    /// Copy a node (ZModeler Create > Copy): same parent and world place (plus --offset), a
    /// compound part always with its LOD / collision slots, --with-children for the whole
    /// subtree, --mirror for a mirrored copy (right-hand part from a left-hand one). Names:
    /// --name, else the left/right counterpart (mirrored), the next free number (siren1 ->
    /// siren2) or `_copy`
    Copy(CopyArgs),
    /// Mirror a node in place (ZModeler Mirror at object level): geometry and / or axes,
    /// children included unless --no-affect-children
    Mirror(MirrorArgs),
    /// Align a node to another node (position / orientation / chosen world axes) or onto a face
    /// of a mesh
    Align(crate::create_cmd::NodeAlignArgs),
    /// Disable a node (still drawn, not selectable in the app; ZModeler Display > Disable) or
    /// enable it again with --clear; --subtree for all children
    Disable(crate::create_cmd::DisableArgs),
}

#[derive(Args, Clone)]
pub struct MirrorOpts {
    /// mirror axis = the plane's normal (x = left / right)
    #[arg(long = "axis", default_value = "x")]
    pub axis: String,
    /// plane position: world (the car's centre line), node (the node's own origin and axes),
    /// parent (the parent's origin and axes) or a world point X,Y,Z (ZModeler Base to pivot)
    #[arg(long = "base", default_value = "world")]
    pub base: String,
    /// both = shape and axes (default), geometry = the shape only (axes stay), axes = the
    /// axes only (the part moves to the mirror place unreflected: symmetric parts)
    #[arg(long = "what", default_value = "both")]
    pub what: String,
    /// leave the children where they are (default: mirror the whole subtree)
    #[arg(long)]
    pub no_affect_children: bool,
}

#[derive(Args)]
pub struct CopyArgs {
    /// the project folder (.upfit)
    pub project: PathBuf,
    /// node to copy: its name (case-insensitive) or `#index`; a LOD / collision slot stands for its part
    #[arg(long)]
    pub node: String,
    /// copy the whole subtree (ZModeler `With children`)
    #[arg(long)]
    pub with_children: bool,
    /// name of the copy (must be free; GTA bone names are unique)
    #[arg(long)]
    pub name: Option<String>,
    /// naming suffix instead of the automatic rule (e.g. `_b` -> `bonnet_b`, `siren1_b`)
    #[arg(long)]
    pub suffix: Option<String>,
    /// parent of the copy (name or #index); default: the original's parent (a mirrored copy
    /// goes under the parent's left/right counterpart when there is one)
    #[arg(long, conflicts_with = "top_level")]
    pub parent: Option<String>,
    /// put the copy at the top level
    #[arg(long)]
    pub top_level: bool,
    /// world offset DX,DY,DZ (metres) added after placing (and mirroring) the copy
    #[arg(long)]
    pub offset: Option<String>,
    /// linked copy sharing the mesh (ZModeler `Instance`); refused with a mirrored shape
    #[arg(long)]
    pub instance: bool,
    /// mirrored copy across this axis (x / y / z); see --mirror-base / --mirror-what
    #[arg(long)]
    pub mirror: Option<String>,
    /// with --mirror: world | node | parent | X,Y,Z
    #[arg(long, default_value = "world")]
    pub mirror_base: String,
    /// with --mirror: both | geometry | axes
    #[arg(long, default_value = "both")]
    pub mirror_what: String,
    /// with --mirror: mirror only the top node, children keep their world place
    #[arg(long)]
    pub no_affect_children: bool,
    /// compute and report only, write nothing
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args)]
pub struct MirrorArgs {
    /// the project folder (.upfit)
    pub project: PathBuf,
    /// node to mirror (name or #index)
    #[arg(long)]
    pub node: String,
    #[command(flatten)]
    pub m: MirrorOpts,
    #[arg(long)]
    pub dry_run: bool,
}

/// `mesh to-compound` arguments.
#[derive(Args)]
pub struct CompoundArgs {
    /// the project folder (.upfit)
    pub project: PathBuf,
    /// the mesh node (becomes slot L0 of a new compound of the same name) or the dummy
    /// (becomes the compound; its `<name>_mesh` child is L0) or an existing compound (add slots)
    #[arg(long)]
    pub node: String,
    /// explicit slot: NODE=L0..L4 or NODE=COL (repeat); default: the node's own mesh / its mesh
    /// child as L0 and meshes named `<name>_L1`..`_L4`, `<name> [COL]` next to it
    #[arg(long = "slot")]
    pub slots: Vec<String>,
    #[arg(long)]
    pub dry_run: bool,
}

fn usage(e: anyhow::Error) -> Result<i32> {
    if out::get().json {
        println!("{}", serde_json::to_string_pretty(&json!({"ok": false, "error": format!("{e:#}")})).unwrap_or_default());
    }
    eprintln!("error: {e:#}");
    Ok(2)
}

fn refused(e: impl std::fmt::Display) -> Result<i32> {
    if out::get().json {
        println!("{}", serde_json::to_string_pretty(&json!({"ok": false, "error": e.to_string()})).unwrap_or_default());
    }
    eprintln!("error: {e}");
    Ok(out::EXIT_FAILURE)
}

fn open_project(p: &Path) -> Result<Project> {
    if !crate::package_cmd::is_project(p) {
        bail!("{}: not an Upfit project folder (save the .z3d as a project first, e.g. in the app or with `upfit-cli library new-project`)", p.display());
    }
    Project::open(p).with_context(|| format!("opening project {}", p.display()))
}

fn vec3(s: &str, what: &str) -> Result<glam::Vec3> {
    let v: Vec<f32> = s.split(',').map(|x| x.trim().parse::<f32>()).collect::<std::result::Result<_, _>>().with_context(|| format!("{what} {s:?}: want X,Y,Z"))?;
    match v.as_slice() {
        [x, y, z] if v.iter().all(|a| a.is_finite()) => Ok(glam::Vec3::new(*x, *y, *z)),
        _ => bail!("{what} {s:?}: want three numbers X,Y,Z"),
    }
}

fn mirror_spec(axis: &str, base: &str, what: &str, no_children: bool) -> Result<MirrorSpec> {
    let axis = match axis.to_ascii_lowercase().as_str() {
        "x" => MirrorAxis::X,
        "y" => MirrorAxis::Y,
        "z" => MirrorAxis::Z,
        x => bail!("mirror axis {x:?}: want x, y or z"),
    };
    let base = match base.to_ascii_lowercase().as_str() {
        "world" => PlaneBase::World,
        "node" => PlaneBase::NodeOrigin,
        "parent" => PlaneBase::ParentOrigin,
        p => PlaneBase::WorldAt(vec3(p, "mirror base").context("want world, node, parent or X,Y,Z")?),
    };
    let (geometry, matrix) = match what.to_ascii_lowercase().as_str() {
        "both" => (true, true),
        "geometry" => (true, false),
        "axes" | "matrix" => (false, true),
        x => bail!("mirror what {x:?}: want both, geometry or axes"),
    };
    Ok(MirrorSpec { axis, base, geometry, matrix, affect_children: !no_children })
}

/// Apply (ONE journaled step) and save, or report with `dry_run`.
fn commit(p: &mut Project, path: &Path, edit: SceneEdit, dry_run: bool, extra: serde_json::Value, notes: &[String]) -> Result<i32> {
    let label = edit.label();
    let ch = edit.changes(p.scene());
    let depth = p.undo_depth();
    if !dry_run {
        p.execute_scene_edit(&edit).with_context(|| format!("applying {label}"))?;
        p.save().with_context(|| format!("saving {}", path.display()))?;
    }
    out::json(&json!({
        "ok": true, "changed": true, "dry_run": dry_run, "label": label,
        "undo_steps": p.undo_depth() - depth,
        "changes": {
            "nodes_added": ch.nodes_added, "nodes_removed": ch.nodes_removed, "meshes_added": ch.meshes_added,
            "meshes_changed": ch.meshes_changed, "nodes_moved": ch.nodes_moved, "nodes_changed": ch.nodes_changed,
            "renumbered": !ch.is_incremental(),
        },
        "result": extra,
        "notes": notes,
    }));
    say!("{label}{}", if dry_run { " - dry run, nothing written" } else { " - one undo step, project saved" });
    for n in notes {
        say!("  {n}");
    }
    Ok(0)
}

pub fn run(cmd: NodeCmd) -> Result<i32> {
    match cmd {
        NodeCmd::Copy(a) => copy(a),
        NodeCmd::Mirror(a) => mirror(a),
        NodeCmd::Align(a) => crate::create_cmd::node_align(a),
        NodeCmd::Disable(a) => crate::create_cmd::disable(a),
    }
}

fn copy(a: CopyArgs) -> Result<i32> {
    let mirror = match &a.mirror {
        Some(ax) => match mirror_spec(ax, &a.mirror_base, &a.mirror_what, a.no_affect_children) {
            Ok(m) => Some(m),
            Err(e) => return usage(e),
        },
        None => None,
    };
    let offset = match a.offset.as_deref().map(|o| vec3(o, "--offset")).transpose() {
        Ok(o) => o.unwrap_or(glam::Vec3::ZERO),
        Err(e) => return usage(e),
    };
    let mut p = open_project(&a.project)?;
    let s = p.scene();
    let n = match find_any_node(s, &a.node) {
        Ok(n) => n,
        Err(e) => return usage(e.context("--node")),
    };
    let parent = match (&a.parent, a.top_level) {
        (Some(x), _) => match find_any_node(s, x) {
            Ok(i) => CopyParent::Node(i),
            Err(e) => return usage(e.context("--parent")),
        },
        (None, true) => CopyParent::TopLevel,
        (None, false) => CopyParent::Same,
    };
    let opts = CopyOptions {
        with_children: a.with_children,
        parent,
        offset,
        name: a.name.clone(),
        naming: a.suffix.clone().map_or(CopyNaming::Auto, CopyNaming::Suffix),
        mesh: if a.instance { CopyMesh::Instance } else { CopyMesh::Deep },
        mirror,
    };
    let o = match copy_node(s, n, &opts) {
        Ok(o) => o,
        Err(e) => return refused(e),
    };
    let edit = upfit_lod::keep_fresh_after_copy(s, o.edit.clone(), &o.nodes);
    let extra = json!({
        "top": { "index": o.top, "name": o.names[0].1 },
        "nodes": o.names.iter().zip(&o.nodes).map(|((f, t), (_, i))| json!({"from": f, "to": t, "index": i})).collect::<Vec<_>>(),
        "meshes_added": o.meshes_added,
        "mirrored": mirror.is_some(),
        "instance": a.instance,
    });
    let names: Vec<String> = o.names.iter().map(|(f, t)| format!("{f} -> {t}")).collect();
    let mut notes = vec![format!("copied: {}", names.join(", "))];
    notes.extend(o.notes.iter().cloned());
    commit(&mut p, &a.project, edit, a.dry_run, extra, &notes)
}

fn mirror(a: MirrorArgs) -> Result<i32> {
    let spec = match mirror_spec(&a.m.axis, &a.m.base, &a.m.what, a.m.no_affect_children) {
        Ok(m) => m,
        Err(e) => return usage(e),
    };
    let mut p = open_project(&a.project)?;
    let n = match find_any_node(p.scene(), &a.node) {
        Ok(n) => n,
        Err(e) => return usage(e.context("--node")),
    };
    match mirror_object(p.scene(), n, &spec) {
        Ok(Some(e)) => commit(&mut p, &a.project, e, a.dry_run, json!({"node": n}), &[]),
        Ok(None) => {
            out::json(&json!({"ok": true, "changed": false}));
            say!("nothing to mirror");
            Ok(0)
        }
        Err(e) => refused(e),
    }
}

/// `upfit-cli mesh to-compound`.
pub fn to_compound(a: CompoundArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let s = p.scene();
    let n = match find_any_node(s, &a.node) {
        Ok(n) => n,
        Err(e) => return usage(e.context("--node")),
    };
    // the slot spec names the node itself or slots of it: a plain name lookup, not the part owner
    let mut slots = Vec::new();
    for x in &a.slots {
        let Some((node, lvl)) = x.rsplit_once('=') else { return usage(anyhow::anyhow!("--slot {x:?}: want NODE=L0..L4 or NODE=COL")) };
        let level = match lvl.trim().to_ascii_uppercase().as_str() {
            "COL" | "COLLISION" => LodLevel::Collision,
            l if l.len() == 2 && l.starts_with('L') && (b'0'..=b'4').contains(&l.as_bytes()[1]) => LodLevel::L(l.as_bytes()[1] - b'0'),
            l => return usage(anyhow::anyhow!("--slot {x:?}: level {l:?} is not L0..L4 or COL")),
        };
        let i = if let Some(k) = node.strip_prefix('#') {
            match k.parse::<usize>() {
                Ok(i) if i < s.nodes.len() => i,
                _ => return usage(anyhow::anyhow!("--slot {x:?}: bad index")),
            }
        } else {
            match s.nodes.iter().position(|q| q.name.eq_ignore_ascii_case(node)) {
                Some(i) => i,
                None => return usage(anyhow::anyhow!("--slot {x:?}: no node named {node:?}")),
            }
        };
        slots.push((i, level));
    }
    let opts = CompoundOptions { slots };
    let plan = match plan_compound(s, n, &opts) {
        Ok(x) => x,
        Err(e) => return refused(e),
    };
    let e = match upfit_mesh::compound::convert_to_compound(s, n, &opts) {
        Ok(e) => e,
        Err(e) => return refused(e),
    };
    let extra = json!({
        "part": { "index": plan.part, "name": plan.name },
        "slots": plan.slots.iter().map(|(i, l, nm)| json!({"index": i, "level": format!("{l:?}"), "name": nm})).collect::<Vec<_>>(),
        "reexpressed": plan.reexpressed,
    });
    let mut notes: Vec<String> = plan.slots.iter().map(|(_, l, nm)| format!("{nm}: slot {}", match l { LodLevel::L(k) => format!("L{k}"), _ => "COL".into() })).collect();
    notes.extend(plan.notes.iter().cloned());
    commit(&mut p, &a.project, e, a.dry_run, extra, &notes)
}
