//! `upfit-cli mesh axis`: move / centre / reset / copy a node's own local axes
//! (its pivot) WITHOUT moving its geometry, same code as the app (`upfit_mesh::axis`).
//!
//!   upfit-cli mesh axis center       my.upfit --node NAME [--mode bounds|average] [--faces 0-9]
//!   upfit-cli mesh axis reset-world  my.upfit --node NAME [--orientation-only]
//!   upfit-cli mesh axis reset-parent my.upfit --node NAME
//!   upfit-cli mesh axis copy-from    my.upfit --node NAME --from OTHER
//!   upfit-cli mesh axis set          my.upfit --node NAME [--to X,Y,Z] [--move DX,DY,DZ] [--rotate RX,RY,RZ] [--space local|world]
//!   upfit-cli mesh axis to-dummy     my.upfit --node NAME [--discard-mesh]
//!
//! Every changing command is ONE undo step in the project journal and saves the project
//! (`--dry-run`: print what would happen). The plan's notes say what else moves (a siren's
//! light source, a door's hinge point, a wheel's axle).

use crate::out;
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::json;
use std::path::{Path, PathBuf};
use upfit_mesh::axis::*;
use upfit_project::Project;
use upfit_scene::glam;
use upfit_scene::Scene;

#[derive(Args, Clone)]
pub struct Common {
    /// the project folder (.upfit)
    pub project: PathBuf,
    /// node: its name (case-insensitive) or `#index`; a LOD / collision slot stands for its part
    #[arg(long)]
    pub node: String,
    /// hinge rule when the axes rotate: `keep` (the door still opens about the same world
    /// axis; upfit.joint is rewritten) or `follow` (the hinge turns with the axes)
    #[arg(long, default_value = "keep")]
    pub hinge: String,
    /// compute and report only, write nothing
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Subcommand)]
pub enum AxisCmd {
    /// Centre to Object: origin to the centre of the part's geometry (orientation kept)
    Center {
        #[command(flatten)]
        c: Common,
        /// bounds = bounding-box centre (ZModeler's Center to Object), average = vertex average
        #[arg(long, default_value = "bounds")]
        mode: String,
        /// centre on these triangles of the node's mesh instead (ranges like 0-41,57)
        #[arg(long)]
        faces: Option<String>,
    },
    /// Reset to World: axes = world axes at the world origin (or keep the origin with
    /// --orientation-only)
    ResetWorld {
        #[command(flatten)]
        c: Common,
        #[arg(long)]
        orientation_only: bool,
    },
    /// Reset to Parent: axes = the parent's axes
    ResetParent {
        #[command(flatten)]
        c: Common,
    },
    /// Copy: axes = another node's axes
    CopyFrom {
        #[command(flatten)]
        c: Common,
        /// node to copy the axes from (name or #index)
        #[arg(long)]
        from: String,
    },
    /// Exact transform of the axes only: put the origin at a world point and / or move and
    /// rotate the axes
    Set {
        #[command(flatten)]
        c: Common,
        /// new origin, world coordinates X,Y,Z (metres)
        #[arg(long)]
        to: Option<String>,
        /// offset DX,DY,DZ (metres) in --space axes
        #[arg(long = "move")]
        offset: Option<String>,
        /// rotation RX,RY,RZ in degrees (applied X, then Y, then Z) about the origin, in --space axes
        #[arg(long)]
        rotate: Option<String>,
        /// local = the node's current axes, world = world axes
        #[arg(long, default_value = "local")]
        space: String,
    },
    /// Convert to Dummy: an empty helper takes the node's name, axes, children and bone
    /// properties; the mesh becomes the child `<name>_mesh` (or is removed with --discard-mesh)
    ToDummy {
        #[command(flatten)]
        c: Common,
        #[arg(long)]
        discard_mesh: bool,
    },
}

fn usage(e: anyhow::Error) -> Result<i32> {
    if out::get().json {
        println!("{}", serde_json::to_string_pretty(&json!({"ok": false, "error": format!("{e:#}")})).unwrap_or_default());
    }
    eprintln!("error: {e:#}");
    Ok(2)
}

/// The edit was refused (shared mesh, degenerate axes, ...): exit 3 with the reason.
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

/// Any node (not only mesh nodes) by name or `#index`. Several nodes with one name are fine
/// when they belong to the same part (a compound and its slots).
pub fn find_any_node(s: &Scene, spec: &str) -> Result<usize> {
    if let Some(i) = spec.strip_prefix('#') {
        let i: usize = i.parse().with_context(|| format!("{spec:?}: not an index"))?;
        if i >= s.nodes.len() {
            bail!("{spec}: the scene has {} nodes", s.nodes.len());
        }
        return Ok(i);
    }
    let hits: Vec<usize> = s.nodes.iter().enumerate().filter(|(_, n)| n.name.eq_ignore_ascii_case(spec)).map(|(i, _)| i).collect();
    let mut owners: Vec<usize> = hits.iter().map(|&h| axis_owner(s, h)).collect();
    owners.dedup();
    match (hits.len(), owners.len()) {
        (0, _) => bail!("{spec:?}: no node with that name"),
        (_, 1) => Ok(owners[0]),
        _ => bail!("{spec:?}: {} nodes have that name ({}); use #index", hits.len(), hits.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(", ")),
    }
}

fn vec3(s: &str, what: &str) -> Result<glam::Vec3> {
    let v: Vec<f32> = s.split(',').map(|x| x.trim().parse::<f32>()).collect::<std::result::Result<_, _>>().with_context(|| format!("{what} {s:?}: want X,Y,Z"))?;
    match v.as_slice() {
        [x, y, z] if v.iter().all(|a| a.is_finite()) => Ok(glam::Vec3::new(*x, *y, *z)),
        _ => bail!("{what} {s:?}: want three numbers X,Y,Z"),
    }
}

fn opts(c: &Common) -> Result<AxisOptions> {
    Ok(AxisOptions {
        hinge: match c.hinge.to_ascii_lowercase().as_str() {
            "keep" => HingeRule::KeepWorldHinge,
            "follow" => HingeRule::FollowAxes,
            x => bail!("--hinge {x:?}: want keep or follow"),
        },
    })
}

fn mat_json(m: &glam::Mat4) -> serde_json::Value {
    json!({ "origin": m.w_axis.truncate().to_array(), "x": m.x_axis.truncate().to_array(), "y": m.y_axis.truncate().to_array(), "z": m.z_axis.truncate().to_array() })
}

/// Apply (ONE journaled step, auto LODs kept fresh) and save, or report with `dry_run`.
fn commit(p: &mut Project, path: &Path, node: usize, edit: Option<upfit_scene::edit::SceneEdit>, plan: Option<AxisPlan>, dry_run: bool) -> Result<i32> {
    let name = p.scene().nodes[node].name.clone();
    let notes = plan.as_ref().map(|x| x.notes.clone()).unwrap_or_default();
    let Some(edit) = edit else {
        out::json(&json!({ "ok": true, "changed": false, "node": node, "name": name }));
        say!("{name}: the axes are already there - nothing to change");
        return Ok(0);
    };
    let edit = upfit_lod::keep_fresh_after_axis_edit(p.scene(), edit);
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
    out::json(&json!({
        "ok": true, "changed": true, "dry_run": dry_run, "label": label, "node": node, "name": name,
        "undo_steps": p.undo_depth() - depth, "geometry_payload_bytes": payload,
        "plan": plan.as_ref().map(|x| json!({
            "owner": x.owner, "from": mat_json(&x.from_world), "to": mat_json(&x.to_world),
            "meshes": x.meshes.iter().map(|(m, us)| json!({"mesh": m, "nodes": us})).collect::<Vec<_>>(),
            "children": x.children, "joint": x.joint.as_ref().map(|(f, t)| json!({"from": f, "to": t})),
        })),
        "notes": notes,
    }));
    say!("{label}{}", if dry_run { " - dry run, nothing written" } else { " - one undo step, project saved" });
    if let Some(x) = &plan {
        let o0 = x.from_world.w_axis.truncate();
        let o1 = x.to_world.w_axis.truncate();
        say!("origin ({:.4}, {:.4}, {:.4}) -> ({:.4}, {:.4}, {:.4}); {} mesh(es) re-expressed, {} child(ren) kept in place", o0.x, o0.y, o0.z, o1.x, o1.y, o1.z, x.meshes.len(), x.children.len());
    }
    for n in &notes {
        say!("  {n}");
    }
    Ok(0)
}

pub fn run(cmd: AxisCmd) -> Result<i32> {
    let c = match &cmd {
        AxisCmd::Center { c, .. } | AxisCmd::ResetWorld { c, .. } | AxisCmd::ResetParent { c } | AxisCmd::CopyFrom { c, .. } | AxisCmd::Set { c, .. } | AxisCmd::ToDummy { c, .. } => c.clone(),
    };
    let o = match opts(&c) {
        Ok(o) => o,
        Err(e) => return usage(e),
    };
    let mut p = open_project(&c.project)?;
    let n = match find_any_node(p.scene(), &c.node) {
        Ok(n) => n,
        Err(e) => return usage(e.context("--node")),
    };
    let s = p.scene();
    // the target world axes (None = not an axis-set command)
    let target: Option<glam::Mat4> = match &cmd {
        AxisCmd::Center { mode, faces, .. } => {
            let mode = match mode.to_ascii_lowercase().as_str() {
                "bounds" => CenterMode::BoundsCenter,
                "average" => CenterMode::VertexAverage,
                x => return usage(anyhow::anyhow!("--mode {x:?}: want bounds or average")),
            };
            let owner = axis_owner(s, n);
            let centre = match faces {
                Some(f) => {
                    let Ok(v) = upfit_scene::vcol::decode_verts(f).context("--faces: want ranges like 0-41,57") else { return usage(anyhow::anyhow!("--faces {f:?}: want ranges like 0-41,57")) };
                    let g = match upfit_mesh::node_geometry(s, n) {
                        Ok(g) => g,
                        Err(e) => return usage(anyhow::anyhow!("--faces needs a mesh node: {e}")),
                    };
                    if v.is_empty() || v.iter().any(|&x| x as usize >= g.topo.faces.len()) {
                        return usage(anyhow::anyhow!("--faces: empty or out of range (the mesh has {} triangles)", g.topo.faces.len()));
                    }
                    let verts = upfit_mesh::SubSelection::faces(v).vertex_set(&g.topo);
                    let lo = verts.iter().map(|&x| g.topo.positions[x as usize]).fold(glam::Vec3::INFINITY, glam::Vec3::min);
                    let hi = verts.iter().map(|&x| g.topo.positions[x as usize]).fold(glam::Vec3::NEG_INFINITY, glam::Vec3::max);
                    Some(g.world.transform_point3((lo + hi) * 0.5))
                }
                None => geometry_center(s, n, mode),
            };
            let Some(centre) = centre else { return usage(anyhow::anyhow!("{} has no geometry to centre on", s.nodes[owner].name)) };
            let mut m = s.world_transform(owner);
            m.w_axis = centre.extend(1.0);
            Some(m)
        }
        AxisCmd::ResetWorld { orientation_only, .. } => {
            let owner = axis_owner(s, n);
            Some(if *orientation_only { glam::Mat4::from_translation(s.world_transform(owner).w_axis.truncate()) } else { glam::Mat4::IDENTITY })
        }
        AxisCmd::ResetParent { .. } => {
            let owner = axis_owner(s, n);
            Some(s.nodes[owner].parent.map(|q| s.world_transform(q)).unwrap_or(glam::Mat4::IDENTITY))
        }
        AxisCmd::CopyFrom { from, .. } => match find_any_node(s, from) {
            Ok(f) => Some(s.world_transform(f)),
            Err(e) => return usage(e.context("--from")),
        },
        AxisCmd::Set { to, offset, rotate, space, .. } => {
            let parse = |v: &Option<String>, what: &str| v.as_deref().map(|x| vec3(x, what)).transpose();
            let (to, off, rot) = match (parse(to, "--to"), parse(offset, "--move"), parse(rotate, "--rotate")) {
                (Ok(a), Ok(b), Ok(c)) => (a, b, c),
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => return usage(e),
            };
            if to.is_none() && off.is_none() && rot.is_none() {
                return usage(anyhow::anyhow!("give --to, --move and / or --rotate"));
            }
            let space = match space.to_ascii_lowercase().as_str() {
                "local" => upfit_mesh::Axes::Local,
                "world" => upfit_mesh::Axes::World,
                x => return usage(anyhow::anyhow!("--space {x:?}: want local or world")),
            };
            let owner = axis_owner(s, n);
            let mut w = s.world_transform(owner);
            if let Some(t) = to {
                w.w_axis = t.extend(1.0);
            }
            let r = rot.map(|r| glam::Quat::from_euler(glam::EulerRot::ZYX, r.z.to_radians(), r.y.to_radians(), r.x.to_radians())).unwrap_or(glam::Quat::IDENTITY);
            let off = off.unwrap_or(glam::Vec3::ZERO);
            Some(match space {
                upfit_mesh::Axes::Local => w * glam::Mat4::from_translation(off) * glam::Mat4::from_quat(r),
                upfit_mesh::Axes::World => {
                    let origin = w.w_axis.truncate() + off;
                    let mut lin = w;
                    lin.w_axis = glam::Vec4::W;
                    let mut m = glam::Mat4::from_quat(r) * lin;
                    m.w_axis = origin.extend(1.0);
                    m
                }
            })
        }
        AxisCmd::ToDummy { .. } => None,
    };
    match (&cmd, target) {
        (AxisCmd::ToDummy { discard_mesh, .. }, _) => {
            let mode = if *discard_mesh { DummyMesh::Discard } else { DummyMesh::KeepAsChild };
            match convert_to_dummy(s, n, mode) {
                Ok(e) => commit(&mut p, &c.project, n, Some(e), None, c.dry_run),
                Err(e) => refused(e),
            }
        }
        (_, Some(to)) => {
            let plan = match plan_axis(s, n, to, o) {
                Ok(x) => x,
                Err(e) => return refused(e),
            };
            let verb = match &cmd {
                AxisCmd::Center { .. } => "Centre".to_string(),
                AxisCmd::ResetWorld { .. } => "Reset to world".into(),
                AxisCmd::ResetParent { .. } => "Reset to parent".into(),
                AxisCmd::CopyFrom { from, .. } => format!("Copy from {from} to"),
                _ => "Set".into(),
            };
            let e = upfit_mesh::axis::set_axis_labeled(s, n, to, o, &verb).map_err(|e| anyhow::anyhow!("{e}"))?;
            let owner = plan.owner;
            commit(&mut p, &c.project, owner, e, Some(plan), c.dry_run)
        }
        _ => unreachable!("every axis-set command has a target"),
    }
}
