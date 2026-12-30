//! `upfit-cli mesh primitive|polygon|fill-hole|bridge|break|connect|align|select-info` and
//! `upfit-cli node align|disable`: create geometry from nothing, patch holes,
//! align, find open edges, with the same code as the app (`upfit_mesh::{create, patch, align,
//! find}`, `upfit_scene::disabled`).
//!
//!   upfit-cli mesh primitive my.upfit --shape box|cylinder|cone|sphere|capsule|plane --parent NAME
//!       [--size X,Y,Z] [--radius R] [--radius-top R] [--height H] [--sides N] [--segments N|X,Y,Z]
//!       [--rings N] [--no-caps] [--centered] [--two-sided] [--at X,Y,Z] [--rotate X,Y,Z]
//!       [--material M] [--name N] [--uv-channels N] [--collision [--surface ID]] [--dry-run]
//!   upfit-cli mesh polygon my.upfit --node N --points "v12;0.1,0.2,0.3;v15" [--mode single|fan|strip]
//!       [--material M] [--flip] [--world]
//!   upfit-cli mesh fill-hole my.upfit --node N (--edges 3,7 | --vertices 4 | --all) [--max-non-planarity X] [--flat]
//!   upfit-cli mesh bridge my.upfit --node N --edge-a E --edge-b E
//!   upfit-cli mesh break my.upfit --node N --vertices 0-3
//!   upfit-cli mesh connect my.upfit --node N --a V --b V
//!   upfit-cli mesh align my.upfit --node N --vertices 0-9 (--axis y --value 0.8 | --line A:B | --plane P:N | --plane3 A:B:C)
//!       [--local] [--along X,Y,Z]
//!   upfit-cli mesh select-info my.upfit|car.z3d [--node N] [--list open-edges|loops|non-manifold|degenerate]
//!   upfit-cli node align my.upfit --node N (--to OTHER | --to-face OTHER:FACE) [--what both|position|orientation|x,y,z]
//!       [--up x|y|z] [--offset M]
//!   upfit-cli node disable my.upfit --node N [--clear] [--subtree]
//!
//! Vertex / edge ids are logical ids (`upfit_mesh::Topology::for_node`), as printed by
//! `select-info --list`. Every changing command is ONE undo step and saves the project.

use crate::axis_cmd::find_any_node;
use crate::mesh_cmd::{commit, find_node, open_project, usage};
use crate::out;
use anyhow::{bail, Context, Result};
use clap::Args;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::PathBuf;
use upfit_mesh::align::*;
use upfit_mesh::create::*;
use upfit_mesh::patch::*;
use upfit_mesh::{find, Topology};
use upfit_scene::glam::{EulerRot, Mat4, Quat, Vec3};
use upfit_scene::Scene;

fn vec3(s: &str, what: &str) -> Result<Vec3> {
    let v: Vec<f32> = s.split(',').map(|x| x.trim().parse::<f32>()).collect::<std::result::Result<_, _>>().with_context(|| format!("{what} {s:?}: want X,Y,Z"))?;
    match v.as_slice() {
        [x, y, z] if v.iter().all(|a| a.is_finite()) => Ok(Vec3::new(*x, *y, *z)),
        _ => bail!("{what} {s:?}: want three numbers X,Y,Z"),
    }
}

fn ids(s: &str, what: &str) -> Result<BTreeSet<u32>> {
    upfit_scene::vcol::decode_verts(s).map(|v| v.into_iter().collect()).with_context(|| format!("{what} {s:?}: want ranges like 0-4,9"))
}

fn axis(s: &str) -> Result<Axis3> {
    Ok(match s.to_ascii_lowercase().as_str() {
        "x" => Axis3::X,
        "y" => Axis3::Y,
        "z" => Axis3::Z,
        x => bail!("axis {x:?}: want x, y or z"),
    })
}

#[derive(Args)]
pub struct PrimitiveArgs {
    pub project: PathBuf,
    /// box | cylinder | cone | sphere | capsule | plane
    #[arg(long)]
    pub shape: String,
    /// parent node (name or #index); for --collision: the part
    #[arg(long)]
    pub parent: String,
    /// box size X,Y,Z (m; default 0.2,0.2,0.2); plane: X,_,Z
    #[arg(long)]
    pub size: Option<String>,
    /// radius (m; default 0.1); cone: bottom radius
    #[arg(long)]
    pub radius: Option<f32>,
    /// cone top radius (m; default 0 = a point)
    #[arg(long)]
    pub radius_top: Option<f32>,
    /// height (m; default 0.2; capsule: total length)
    #[arg(long)]
    pub height: Option<f32>,
    /// sides around (default 16)
    #[arg(long)]
    pub sides: Option<u32>,
    /// subdivisions: one number (height / plane both ways) or X,Y,Z (box)
    #[arg(long)]
    pub segments: Option<String>,
    /// sphere rings pole to pole (default 8); capsule rings per half (default 4)
    #[arg(long)]
    pub rings: Option<u32>,
    /// cylinder / cone without end caps (open tube)
    #[arg(long)]
    pub no_caps: bool,
    /// cylinder / cone centred on the origin (default: base at the origin)
    #[arg(long)]
    pub centered: bool,
    /// plane with back faces
    #[arg(long)]
    pub two_sided: bool,
    /// position relative to the parent X,Y,Z (m)
    #[arg(long)]
    pub at: Option<String>,
    /// rotation X,Y,Z in degrees (applied X then Y then Z)
    #[arg(long)]
    pub rotate: Option<String>,
    /// scene material index or name (default: the material most used under the parent)
    #[arg(long)]
    pub material: Option<String>,
    #[arg(long)]
    pub name: Option<String>,
    /// UV channels (default: what the material's shader samples)
    #[arg(long)]
    pub uv_channels: Option<u8>,
    /// make a [COL] collision mesh of the parent part instead of a render mesh
    #[arg(long)]
    pub collision: bool,
    /// collision material id (default: the part's vanilla default)
    #[arg(long)]
    pub surface: Option<u8>,
    #[arg(long)]
    pub dry_run: bool,
}

fn shape_of(a: &PrimitiveArgs) -> Result<PrimitiveShape> {
    let r = a.radius.unwrap_or(0.1);
    let h = a.height.unwrap_or(0.2);
    let sides = a.sides.unwrap_or(16);
    let seg: Vec<u32> = match &a.segments {
        Some(s) => s.split(',').map(|x| x.trim().parse::<u32>()).collect::<std::result::Result<_, _>>().with_context(|| format!("--segments {s:?}: want N or X,Y,Z"))?,
        None => vec![1],
    };
    let s1 = seg[0];
    Ok(match a.shape.to_ascii_lowercase().as_str() {
        "box" => {
            let size = a.size.as_deref().map(|s| vec3(s, "--size")).transpose()?.unwrap_or(Vec3::splat(0.2));
            let segments = if seg.len() == 3 { [seg[0], seg[1], seg[2]] } else { [s1; 3] };
            PrimitiveShape::Box { size, segments }
        }
        "cylinder" => PrimitiveShape::Cylinder { radius: r, height: h, sides, height_segments: s1, caps: !a.no_caps, centered: a.centered },
        "cone" => PrimitiveShape::Cone { radius_bottom: r, radius_top: a.radius_top.unwrap_or(0.0), height: h, sides, height_segments: s1, caps: !a.no_caps, centered: a.centered },
        "sphere" => PrimitiveShape::Sphere { radius: r, segments: sides, rings: a.rings.unwrap_or(8) },
        "capsule" => PrimitiveShape::Capsule { radius: r, height: a.height.unwrap_or(4.0 * r), sides, rings: a.rings.unwrap_or(4), height_segments: s1 },
        "plane" => {
            let size = a.size.as_deref().map(|s| vec3(s, "--size")).transpose()?.unwrap_or(Vec3::splat(0.2));
            let segments = if seg.len() >= 2 { [seg[0], seg[seg.len() - 1]] } else { [s1; 2] };
            PrimitiveShape::Plane { size: [size.x, size.z], segments, two_sided: a.two_sided }
        }
        x => bail!("--shape {x:?}: want box, cylinder, cone, sphere, capsule or plane"),
    })
}

fn material_of(s: &Scene, spec: &str) -> Result<usize> {
    crate::mesh_cmd::material_index(s, spec)
}

pub fn primitive(a: PrimitiveArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let built = (|| -> Result<PrimitiveOptions> {
        let shape = shape_of(&a)?;
        let parent = find_any_node(p.scene(), &a.parent)?;
        let mut o = PrimitiveOptions::new(shape, Some(parent));
        let at = a.at.as_deref().map(|s| vec3(s, "--at")).transpose()?.unwrap_or(Vec3::ZERO);
        let rot = a.rotate.as_deref().map(|s| vec3(s, "--rotate")).transpose()?.unwrap_or(Vec3::ZERO);
        o.transform = Mat4::from_rotation_translation(Quat::from_euler(EulerRot::XYZ, rot.x.to_radians(), rot.y.to_radians(), rot.z.to_radians()), at);
        if let Some(m) = &a.material {
            o.material = PrimitiveMaterial::Existing(material_of(p.scene(), m)?);
        }
        o.name = a.name.clone();
        o.uv_channels = a.uv_channels;
        if a.collision {
            o.target = PrimitiveTarget::Collision { surface: a.surface.map(|id| upfit_scene::edit_collision::Surface::new(id, 0)) };
        } else if a.surface.is_some() {
            bail!("--surface needs --collision");
        }
        Ok(o)
    })();
    let o = match built {
        Ok(o) => o,
        Err(e) => return usage(e),
    };
    let out = match add_primitive(p.scene(), &o) {
        Ok(x) => x,
        Err(e @ upfit_mesh::MeshError::Invalid(_)) => return usage(e.into()),
        Err(e) => return Err(e.into()),
    };
    for n in &out.notes {
        say!("note: {n}");
    }
    let parent = o.parent.unwrap_or(0);
    commit(&mut p, &a.project, parent, out.node, Some(out.edit.clone()), a.dry_run, json!({ "new_node": out.node, "name": out.name, "material": out.material, "triangles": out.triangles, "vertices": out.vertices, "notes": out.notes }))
}

#[derive(Args)]
pub struct PolygonArgs {
    pub project: PathBuf,
    #[command(flatten)]
    pub target: crate::mesh_cmd::Target,
    /// points separated by `;`: `vN` = existing vertex N, `X,Y,Z` = a new point (node space, or world with --world)
    #[arg(long, allow_hyphen_values = true)]
    pub points: String,
    /// single | fan | strip
    #[arg(long, default_value = "single")]
    pub mode: String,
    #[arg(long)]
    pub material: Option<String>,
    #[arg(long)]
    pub flip: bool,
    #[arg(long)]
    pub world: bool,
    #[arg(long)]
    pub dry_run: bool,
}

pub fn polygon(a: PolygonArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let parsed = (|| -> Result<(usize, Vec<PolyPoint>, PolygonOptions)> {
        let n = find_node(p.scene(), &a.target.node)?;
        let mut pts = Vec::new();
        for item in a.points.split(';').map(str::trim).filter(|x| !x.is_empty()) {
            if let Some(v) = item.strip_prefix('v') {
                pts.push(PolyPoint::Vertex(v.parse().with_context(|| format!("--points {item:?}: want vN"))?));
            } else {
                pts.push(PolyPoint::Point(vec3(item, "--points")?));
            }
        }
        let mode = match a.mode.to_ascii_lowercase().as_str() {
            "single" => PolyMode::Single,
            "fan" => PolyMode::Fan,
            "strip" => PolyMode::Strip,
            x => bail!("--mode {x:?}: want single, fan or strip"),
        };
        let material = a.material.as_deref().map(|m| material_of(p.scene(), m)).transpose()?;
        Ok((n, pts, PolygonOptions { mode, material, flip: a.flip, world: a.world }))
    })();
    let (n, pts, o) = match parsed {
        Ok(x) => x,
        Err(e) => return usage(e),
    };
    let out = match add_polygons(p.scene(), n, &pts, &o) {
        Ok(x) => x,
        Err(e @ upfit_mesh::MeshError::Invalid(_)) => return usage(e.into()),
        Err(e) => return Err(e.into()),
    };
    let faces: Vec<u32> = out.as_ref().map(|o| o.faces_after.iter().copied().collect()).unwrap_or_default();
    commit(&mut p, &a.project, n, n, out.map(|o| o.edit), a.dry_run, json!({ "new_faces": faces }))
}

#[derive(Args)]
pub struct FillArgs {
    pub project: PathBuf,
    #[command(flatten)]
    pub target: crate::mesh_cmd::Target,
    /// edges on the hole's rim (ranges)
    #[arg(long)]
    pub edges: Option<String>,
    /// vertices on the hole's rim (ranges)
    #[arg(long)]
    pub vertices: Option<String>,
    /// every hole of the node
    #[arg(long)]
    pub all: bool,
    #[arg(long)]
    pub material: Option<String>,
    /// refuse holes less flat than this (default 0.35; `inf` = always try)
    #[arg(long, default_value_t = 0.35)]
    pub max_non_planarity: f32,
    /// flat patch (hard border) instead of smooth where the angle allows
    #[arg(long)]
    pub flat: bool,
    #[arg(long)]
    pub dry_run: bool,
}

fn edges_from(t: &Topology, edges: Option<&str>, verts: Option<&str>, all: bool) -> Result<BTreeSet<u32>> {
    let picked = [edges.is_some(), verts.is_some(), all].iter().filter(|x| **x).count();
    if picked != 1 {
        bail!("choose the hole: one of --edges, --vertices, --all");
    }
    if all {
        return Ok(find::open_edges(t));
    }
    if let Some(e) = edges {
        let s = ids(e, "--edges")?;
        if let Some(bad) = s.iter().find(|&&x| x as usize >= t.edge_count()) {
            bail!("--edges: edge {bad} out of range (the mesh has {})", t.edge_count());
        }
        return Ok(s);
    }
    let vs = ids(verts.unwrap_or_default(), "--vertices")?;
    if let Some(bad) = vs.iter().find(|&&x| x as usize >= t.vertex_count()) {
        bail!("--vertices: vertex {bad} out of range (the mesh has {})", t.vertex_count());
    }
    Ok(vs.iter().flat_map(|&v| t.edges_of_vertex(v).iter().copied()).collect())
}

pub fn fill_hole_cmd(a: FillArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let parsed = (|| -> Result<(usize, BTreeSet<u32>, FillOptions)> {
        let n = find_node(p.scene(), &a.target.node)?;
        let (_, m) = upfit_mesh::node_mesh(p.scene(), n)?;
        let t = Topology::for_node(p.scene(), n, m);
        let es = edges_from(&t, a.edges.as_deref(), a.vertices.as_deref(), a.all)?;
        let material = a.material.as_deref().map(|m| material_of(p.scene(), m)).transpose()?;
        Ok((n, es, FillOptions { material, max_non_planarity: a.max_non_planarity, smooth: !a.flat, ..Default::default() }))
    })();
    let (n, es, o) = match parsed {
        Ok(x) => x,
        Err(e) => return usage(e),
    };
    let out = match fill_hole(p.scene(), n, &es, &o) {
        Ok(x) => x,
        Err(e @ upfit_mesh::MeshError::Invalid(_)) => {
            out::json(&json!({ "ok": false, "error": e.to_string() }));
            eprintln!("not done: {e}");
            return Ok(out::EXIT_FAILURE);
        }
        Err(e) => return Err(e.into()),
    };
    if let Some(f) = &out {
        for note in &f.notes {
            say!("note: {note}");
        }
        say!("filled {} hole(s): {} triangles, non-planarity {:.3}, smallest corner {:.1} deg{}", f.quality.loops, f.quality.triangles, f.quality.non_planarity, f.quality.min_angle_deg, if f.quality.fan_fallback { ", FAN FALLBACK" } else { "" });
    }
    let detail = out.as_ref().map(|f| json!({ "quality": f.quality, "notes": f.notes, "new_faces": f.outcome.faces_after.iter().collect::<Vec<_>>() }));
    commit(&mut p, &a.project, n, n, out.map(|f| f.outcome.edit), a.dry_run, detail.unwrap_or(json!(null)))
}

#[derive(Args)]
pub struct BridgeArgs {
    pub project: PathBuf,
    #[command(flatten)]
    pub target: crate::mesh_cmd::Target,
    /// an open edge of the first border loop
    #[arg(long)]
    pub edge_a: u32,
    /// an open edge of the second border loop
    #[arg(long)]
    pub edge_b: u32,
    #[arg(long)]
    pub material: Option<String>,
    #[arg(long)]
    pub dry_run: bool,
}

pub fn bridge(a: BridgeArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let n = match find_node(p.scene(), &a.target.node) {
        Ok(n) => n,
        Err(e) => return usage(e),
    };
    let material = match a.material.as_deref().map(|m| material_of(p.scene(), m)).transpose() {
        Ok(m) => m,
        Err(e) => return usage(e),
    };
    let out = match bridge_loops(p.scene(), n, &BTreeSet::from([a.edge_a]), &BTreeSet::from([a.edge_b]), &BridgeOptions { material }) {
        Ok(x) => x,
        Err(e @ upfit_mesh::MeshError::Invalid(_)) => return usage(e.into()),
        Err(e) => return Err(e.into()),
    };
    commit(&mut p, &a.project, n, n, out.map(|o| o.edit), a.dry_run, json!({}))
}

#[derive(Args)]
pub struct BreakArgs {
    pub project: PathBuf,
    #[command(flatten)]
    pub target: crate::mesh_cmd::Target,
    /// logical vertices (ranges)
    #[arg(long)]
    pub vertices: String,
    #[arg(long)]
    pub dry_run: bool,
}

pub fn break_cmd(a: BreakArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let parsed = find_node(p.scene(), &a.target.node).and_then(|n| Ok((n, ids(&a.vertices, "--vertices")?)));
    let (n, vs) = match parsed {
        Ok(x) => x,
        Err(e) => return usage(e),
    };
    let e = match break_vertices(p.scene(), n, &vs) {
        Ok(x) => x,
        Err(e @ upfit_mesh::MeshError::Invalid(_)) => return usage(e.into()),
        Err(e) => return Err(e.into()),
    };
    commit(&mut p, &a.project, n, n, e, a.dry_run, json!({ "vertices": vs.len() }))
}

#[derive(Args)]
pub struct ConnectArgs {
    pub project: PathBuf,
    #[command(flatten)]
    pub target: crate::mesh_cmd::Target,
    #[arg(long)]
    pub a: u32,
    #[arg(long)]
    pub b: u32,
    #[arg(long)]
    pub dry_run: bool,
}

pub fn connect(a: ConnectArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let n = match find_node(p.scene(), &a.target.node) {
        Ok(n) => n,
        Err(e) => return usage(e),
    };
    match connect_vertices(p.scene(), n, a.a, a.b) {
        Ok(out) => commit(&mut p, &a.project, n, n, out.map(|o| o.edit), a.dry_run, json!({})),
        Err(e @ upfit_mesh::MeshError::Invalid(_)) => {
            out::json(&json!({ "ok": false, "error": e.to_string() }));
            eprintln!("not done: {e}");
            Ok(out::EXIT_FAILURE)
        }
        Err(e) => Err(e.into()),
    }
}

#[derive(Args)]
pub struct AlignArgs {
    pub project: PathBuf,
    #[command(flatten)]
    pub target: crate::mesh_cmd::Target,
    /// logical vertices (ranges)
    #[arg(long)]
    pub vertices: String,
    /// x | y | z, with --value
    #[arg(long)]
    pub axis: Option<String>,
    #[arg(long, allow_hyphen_values = true)]
    pub value: Option<f32>,
    /// line through two points A:B (each X,Y,Z)
    #[arg(long, allow_hyphen_values = true)]
    pub line: Option<String>,
    /// plane P:N (point X,Y,Z : normal X,Y,Z)
    #[arg(long, allow_hyphen_values = true)]
    pub plane: Option<String>,
    /// plane through three points A:B:C
    #[arg(long, allow_hyphen_values = true)]
    pub plane3: Option<String>,
    /// target values are in the node's own space (default world)
    #[arg(long)]
    pub local: bool,
    /// slide along this direction X,Y,Z instead of the shortest way
    #[arg(long, allow_hyphen_values = true)]
    pub along: Option<String>,
    #[arg(long)]
    pub dry_run: bool,
}

pub fn align(a: AlignArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let parsed = (|| -> Result<(usize, BTreeSet<u32>, AlignTarget, AlignProjection)> {
        let n = find_node(p.scene(), &a.target.node)?;
        let vs = ids(&a.vertices, "--vertices")?;
        let space = if a.local { AlignSpace::Local } else { AlignSpace::World };
        let pts = |s: &str, k: usize, what: &str| -> Result<Vec<Vec3>> {
            let v: Vec<Vec3> = s.split(':').map(|x| vec3(x, what)).collect::<Result<_>>()?;
            if v.len() != k {
                bail!("{what} {s:?}: want {k} points separated by ':'");
            }
            Ok(v)
        };
        let given = [a.axis.is_some(), a.line.is_some(), a.plane.is_some(), a.plane3.is_some()].iter().filter(|x| **x).count();
        if given != 1 {
            bail!("choose one target: --axis (with --value), --line, --plane or --plane3");
        }
        let t = if let Some(ax) = &a.axis {
            AlignTarget::AxisValue { axis: axis(ax)?, value: a.value.context("--axis needs --value")?, space }
        } else if let Some(l) = &a.line {
            let v = pts(l, 2, "--line")?;
            AlignTarget::Line { a: v[0], b: v[1], space }
        } else if let Some(pl) = &a.plane {
            let v = pts(pl, 2, "--plane")?;
            AlignTarget::Plane { point: v[0], normal: v[1], space }
        } else {
            let v = pts(a.plane3.as_deref().unwrap_or_default(), 3, "--plane3")?;
            AlignTarget::Plane3 { a: v[0], b: v[1], c: v[2], space }
        };
        let how = match &a.along {
            Some(d) => AlignProjection::Along(vec3(d, "--along")?),
            None => AlignProjection::Nearest,
        };
        Ok((n, vs, t, how))
    })();
    let (n, vs, t, how) = match parsed {
        Ok(x) => x,
        Err(e) => return usage(e),
    };
    let out = match align_vertices(p.scene(), n, &vs, &t, how) {
        Ok(x) => x,
        Err(e @ upfit_mesh::MeshError::Invalid(_)) => return usage(e.into()),
        Err(e) => return Err(e.into()),
    };
    if out.skipped > 0 {
        say!("note: {} vertices cannot reach the target along that direction and stay", out.skipped);
    }
    commit(&mut p, &a.project, n, n, out.edit, a.dry_run, json!({ "moved": out.moved, "skipped": out.skipped, "max_distance": out.max_distance }))
}

#[derive(Args)]
pub struct SelectInfoArgs {
    /// project folder or .z3d
    pub input: PathBuf,
    #[arg(long)]
    pub node: Option<String>,
    /// with --node: print ids of open-edges | loops | non-manifold | degenerate | isolated
    #[arg(long)]
    pub list: Option<String>,
}

pub fn select_info(a: SelectInfoArgs) -> Result<i32> {
    let scene = crate::load_scene(&a.input)?;
    let nodes: Vec<usize> = match &a.node {
        Some(spec) => match find_node(&scene, spec) {
            Ok(n) => vec![n],
            Err(e) => return usage(e),
        },
        None => scene.nodes.iter().enumerate().filter(|(_, n)| n.mesh.is_some()).map(|(i, _)| i).collect(),
    };
    if a.list.is_some() && a.node.is_none() {
        return usage(anyhow::anyhow!("--list needs --node"));
    }
    let infos: Vec<find::SelectInfo> = nodes.iter().filter_map(|&n| find::select_info(&scene, n).ok()).collect();
    let findings: usize = infos.iter().map(|i| i.non_manifold_edges + i.degenerate_faces).sum();
    let mut list = serde_json::Value::Null;
    if let (Some(kind), Some(&n)) = (&a.list, nodes.first()) {
        let (_, m) = upfit_mesh::node_mesh(&scene, n)?;
        let t = Topology::for_node(&scene, n, m);
        let fmt = |s: &BTreeSet<u32>| upfit_scene::vcol::encode_verts(&s.iter().copied().collect::<Vec<_>>());
        list = match kind.as_str() {
            "open-edges" => json!(fmt(&find::open_edges(&t))),
            "non-manifold" => json!({ "edges": fmt(&find::non_manifold_edges(&t)), "vertices": fmt(&find::non_manifold_vertices(&t)) }),
            "degenerate" => json!(fmt(&find::degenerate_faces(&t, 1e-10))),
            "isolated" => json!(fmt(&find::isolated_vertices(&t))),
            "loops" => json!(boundary_loops(&scene, n)?),
            x => return usage(anyhow::anyhow!("--list {x:?}: want open-edges, loops, non-manifold, degenerate or isolated")),
        };
    }
    out::json(&json!({ "ok": true, "nodes": infos, "findings": findings, "list": list }));
    for i in &infos {
        say!("#{:<4} {:<28} {:>6} faces, {:>5} open edges in {:>3} loops, {:>3} non-manifold edges / {:>3} vertices, {:>3} degenerate, {:>3} isolated, {:>5} hard edges, {:>4} smoothing regions", i.node, i.name, i.faces, i.open_edges, i.boundary_loops, i.non_manifold_edges, i.non_manifold_vertices, i.degenerate_faces, i.isolated_vertices, i.hard_edges, i.smoothing_regions);
    }
    if !list.is_null() {
        say!("{}", serde_json::to_string(&list).unwrap_or_default());
    }
    Ok(out::findings_code(findings))
}

#[derive(Args)]
pub struct NodeAlignArgs {
    pub project: PathBuf,
    /// node to move (name or #index; a LOD slot moves its part)
    #[arg(long)]
    pub node: String,
    /// align to this node
    #[arg(long)]
    pub to: Option<String>,
    /// align to a face: OTHER:FACE
    #[arg(long)]
    pub to_face: Option<String>,
    /// both | position | orientation | world axes like x,z (position only on those axes)
    #[arg(long, default_value = "both")]
    pub what: String,
    /// with --to-face: the node axis put along the face normal
    #[arg(long, default_value = "y")]
    pub up: String,
    /// with --to-face: metres off the face along its normal
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    pub offset: f32,
    #[arg(long)]
    pub dry_run: bool,
}

pub fn node_align(a: NodeAlignArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let parsed = (|| -> Result<(usize, Option<upfit_scene::edit::SceneEdit>)> {
        let n = find_any_node(p.scene(), &a.node)?;
        let (axes, orient) = match a.what.to_ascii_lowercase().as_str() {
            "both" => ([true; 3], true),
            "position" => ([true; 3], false),
            "orientation" => ([false; 3], true),
            list => {
                let mut ax = [false; 3];
                for x in list.split(',') {
                    ax[axis(x.trim())?.index()] = true;
                }
                (ax, false)
            }
        };
        let e = match (&a.to, &a.to_face) {
            (Some(o), None) => {
                let o = find_any_node(p.scene(), o)?;
                align_object_axes(p.scene(), n, o, axes, orient)?
            }
            (None, Some(f)) => {
                let (o, face) = f.rsplit_once(':').context("--to-face: want OTHER:FACE")?;
                let o = find_node(p.scene(), o)?;
                let face: u32 = face.parse().context("--to-face: FACE must be a number")?;
                let what = ObjectAlign { position: axes.iter().any(|&x| x), orientation: orient };
                align_object_to_face(p.scene(), n, o, face, axis(&a.up)?, a.offset, what)?
            }
            _ => bail!("choose one of --to or --to-face"),
        };
        Ok((n, e))
    })();
    let (n, e) = match parsed {
        Ok(x) => x,
        Err(e) => return usage(e),
    };
    commit(&mut p, &a.project, n, n, e, a.dry_run, json!({}))
}

#[derive(Args)]
pub struct DisableArgs {
    pub project: PathBuf,
    #[arg(long)]
    pub node: String,
    /// enable again
    #[arg(long)]
    pub clear: bool,
    /// the whole subtree
    #[arg(long)]
    pub subtree: bool,
    #[arg(long)]
    pub dry_run: bool,
}

pub fn disable(a: DisableArgs) -> Result<i32> {
    let mut p = open_project(&a.project)?;
    let n = match crate::axis_cmd::find_any_node(p.scene(), &a.node) {
        Ok(n) => n,
        Err(e) => return usage(e),
    };
    let e = upfit_scene::disabled::set_disabled(p.scene(), n, !a.clear, a.subtree);
    let changed = e.is_some();
    let depth = p.undo_depth();
    if let (Some(e), false) = (&e, a.dry_run) {
        p.execute_scene_edit(e)?;
        p.save()?;
    }
    let disabled = upfit_scene::disabled::disabled_nodes(p.scene());
    out::json(&json!({ "ok": true, "changed": changed, "dry_run": a.dry_run, "undo_steps": p.undo_depth() - depth, "disabled_nodes": disabled }));
    say!("{}{}", e.as_ref().map_or("nothing to change".to_string(), |e| e.label()), if a.dry_run { " - dry run" } else { "" });
    Ok(0)
}
