//! Collision panel logic: per-part collision stats and findings over the scene the
//! exporter sees, and "generate `[COL]`" for a part from its render mesh.
//!
//! A *part* is a bone that gets a physics child at export (`build::physics_part_names` present
//! with geometry, plus every other bone with a `[COL]` mesh); wheels (discs), `chassis_dummy`
//! (box) and `chassis_lowlod` (reuses the chassis bound) are left out. Findings use rule ids
//! `30/collision*`; severities follow the validator policy (what vanilla does is never worse
//! than Info).

use std::collections::BTreeMap;

use glam::Vec3;
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_collision::{self as ec, GenMode, Surface};
use upfit_scene::Scene;

use crate::rig::Rig;
use crate::rig_check::Severity;

/// Collision summary of one physics part.
#[derive(Debug, Clone)]
pub struct PartCol {
    pub bone: usize,
    pub name: String,
    /// Bone node (where a generated `[COL]` goes).
    pub node: Option<usize>,
    /// `[COL]` mesh nodes of the part.
    pub col_nodes: Vec<usize>,
    pub tris: usize,
    pub verts: usize,
    /// Effective surface -> triangle count.
    pub surfaces: BTreeMap<Surface, usize>,
    /// Triangles without a source surface (exporter uses the part default).
    pub defaulted: usize,
    /// Render triangles of the part (highest-detail level).
    pub render_tris: usize,
    /// Some generated `[COL]` (mode).
    pub generated: Option<String>,
}

impl PartCol {
    pub fn has_col(&self) -> bool {
        !self.col_nodes.is_empty()
    }
    /// The exporter writes a BVH above the vanilla geometry ceiling.
    pub fn bvh(&self) -> bool {
        self.tris > ec::MAX_GEOMETRY_POLYS
    }
    pub fn is_glass_part(&self) -> bool {
        self.name == "windscreen" || self.name == "windscreen_r" || self.name.starts_with("window_")
    }
}

#[derive(Debug, Clone)]
pub struct ColFinding {
    pub severity: Severity,
    pub rule: &'static str,
    pub message: String,
    pub part: String,
    pub node: Option<usize>,
}

/// Per-part collision summary (parts in rig order).
pub fn parts(scene: &Scene) -> Vec<PartCol> {
    let rig = Rig::build(scene);
    parts_of(scene, &rig)
}

pub fn parts_of(scene: &Scene, rig: &Rig) -> Vec<PartCol> {
    let names = crate::build::physics_part_names();
    let mut out = Vec::new();
    for (i, b) in rig.bones.iter().enumerate() {
        let n = b.name.as_str();
        if n.starts_with("wheel_") || n == "chassis_dummy" || n == "chassis_lowlod" && b.collision_nodes.is_empty() || b.child_drawable {
            continue;
        }
        let geo: Vec<&crate::rig::Part> = rig.parts.iter().filter(|p| p.bone == i).collect();
        let listed = i == 0 || names.contains(&n);
        if !(listed && !geo.is_empty() || !b.collision_nodes.is_empty()) {
            continue;
        }
        let lvl = geo.iter().map(|p| p.level).min();
        let render_tris = geo.iter().filter(|p| Some(p.level) == lvl).filter_map(|p| scene.nodes[p.node].mesh).map(|m| scene.meshes[m].triangle_count()).sum();
        let mut pc = PartCol { bone: i, name: b.name.clone(), node: b.node, col_nodes: b.collision_nodes.clone(), tris: 0, verts: 0, surfaces: BTreeMap::new(), defaulted: 0, render_tris, generated: None };
        for &cn in &b.collision_nodes {
            let Some(mi) = scene.nodes[cn].mesh else { continue };
            pc.tris += scene.meshes[mi].triangle_count();
            pc.verts += scene.meshes[mi].vertex_count();
            let words = ec::node_surface_words(scene, cn);
            let def = ec::default_surface(&b.name);
            for w in words {
                let s = Surface::from_word(w).unwrap_or_else(|| {
                    pc.defaulted += 1;
                    def
                });
                *pc.surfaces.entry(s).or_default() += 1;
            }
            if let Some((_, g)) = scene.nodes[cn].props.iter().find(|(k, _)| k == ec::COL_GENERATED_PROP) {
                pc.generated = Some(g.clone());
            }
        }
        out.push(pc);
    }
    out
}

/// Live collision findings.
pub fn findings(scene: &Scene) -> Vec<ColFinding> {
    let rig = Rig::build(scene);
    let mut out = Vec::new();
    let known: Vec<u8> = ec::VEHICLE_SURFACES.iter().map(|(s, _)| s.id).collect();
    for p in parts_of(scene, &rig) {
        let mut f = |severity, rule, message: String| out.push(ColFinding { severity, rule, message, part: p.name.clone(), node: p.col_nodes.first().copied().or(p.node) });
        if !p.has_col() {
            f(Severity::Warn, "30/collision", format!("{}: no [COL] mesh -> the exporter writes a 12-triangle box around the render mesh; Generate a hull or shell", p.name));
            continue;
        }
        if p.is_glass_part() {
            let non_glass: usize = p.surfaces.iter().filter(|(s, _)| !s.is_glass()).map(|(_, n)| *n).sum();
            if non_glass > 0 {
                f(Severity::Warn, "30/collision glass", format!("{}: {non_glass} of {} [COL] triangles are not glass (120-123): the part gets no VehicleGlassWindows record and will not shatter", p.name, p.tris));
            }
        } else if p.surfaces.keys().any(|s| s.is_glass()) && p.surfaces.keys().any(|s| !s.is_glass()) {
            f(Severity::Info, "30/collision glass", format!("{}: mixes glass and non-glass surfaces (vanilla misc_a: 22 of 334 bounds)", p.name));
        }
        let unknown: Vec<String> = p.surfaces.keys().filter(|s| !known.contains(&s.id)).map(|s| s.label()).collect();
        if !unknown.is_empty() {
            f(Severity::Warn, "30/collision material", format!("{}: material ids not used on vanilla vehicles: {}", p.name, unknown.join(", ")));
        }
        if p.surfaces.len() > 1 && !p.is_glass_part() {
            let ids: Vec<u8> = p.surfaces.keys().map(|s| s.id).collect();
            if !ids.iter().all(|i| [116, 117, 142].contains(i)) {
                f(Severity::Info, "30/collision material", format!("{}: mixed materials {}", p.name, p.surfaces.keys().map(|s| s.id.to_string()).collect::<Vec<_>>().join("/")));
            }
        }
        if p.defaulted > 0 {
            f(Severity::Info, "30/collision material", format!("{}: {} triangles without a surface id -> {} at export", p.name, p.defaulted, ec::default_surface(&p.name).label()));
        }
        if p.tris > ec::MAX_GEOMETRY_POLYS {
            f(Severity::Info, "30/collision size", format!("{}: {} triangles > {} -> exported as a BVH bound (vanilla: chassis of big vehicles only)", p.name, p.tris, ec::MAX_GEOMETRY_POLYS));
        } else if p.verts > ec::MAX_GEOMETRY_VERTS {
            f(Severity::Info, "30/collision size", format!("{}: {} vertices > {} (vanilla geometry ceiling; welded vertices may still fit)", p.name, p.verts, ec::MAX_GEOMETRY_VERTS));
        }
    }
    out
}

/// World-space (scene) points + triangles of a part's highest-detail render meshes.
fn render_geometry(scene: &Scene, rig: &Rig, bone: usize) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let parts: Vec<&crate::rig::Part> = rig.parts.iter().filter(|p| p.bone == bone).collect();
    let lvl = parts.iter().map(|p| p.level).min();
    let (mut pts, mut tris) = (Vec::new(), Vec::new());
    for p in parts.iter().filter(|p| Some(p.level) == lvl) {
        let Some(mi) = scene.nodes[p.node].mesh else { continue };
        let w = scene.world_transform(p.node);
        let base = pts.len() as u32;
        let m = &scene.meshes[mi];
        pts.extend(m.positions.iter().map(|v| w.transform_point3(Vec3::from(*v))));
        tris.extend(m.indices.chunks_exact(3).map(|t| [t[0] + base, t[1] + base, t[2] + base]));
    }
    (pts, tris)
}

/// "Generate [COL]" for part `name`: hull or decimated shell of its render mesh within
/// `max_tris`, every triangle the vanilla default surface for the part; the node goes under the
/// bone node. Returns the edit + a one-line summary.
pub fn generate_edit(scene: &Scene, name: &str, mode: GenMode, max_tris: usize) -> Result<(SceneEdit, String), String> {
    let rig = Rig::build(scene);
    let b = rig.find(name).ok_or_else(|| format!("no bone {name}"))?;
    let parent = rig.bones[b].node.ok_or_else(|| format!("{name} has no scene node"))?;
    let (pts, tris) = render_geometry(scene, &rig, b);
    if pts.len() < 4 {
        return Err(format!("{name}: no render geometry to build collision from"));
    }
    let (v, t) = ec::generate(&pts, &tris, mode, max_tris).ok_or_else(|| format!("{name}: could not build a {} within {max_tris} triangles", mode.as_str()))?;
    let inv = scene.world_transform(parent).inverse();
    let local: Vec<Vec3> = v.iter().map(|p| inv.transform_point3(*p)).collect();
    let surface = ec::default_surface(name);
    let e = ec::add_col_mesh_edit(scene, parent, name, &local, &t, surface, mode).ok_or("could not build the edit")?;
    Ok((e, format!("{name} [COL]: {} {} triangles / {} vertices from {} render triangles, {}", mode.as_str(), t.len(), v.len(), tris.len(), surface.label())))
}

fn ray_tri(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let t0 = o - a;
    let u = t0.dot(p) * inv;
    if !(-1e-4..=1.0 + 1e-4).contains(&u) {
        return None;
    }
    let q = t0.cross(e1);
    let v = d.dot(q) * inv;
    if v < -1e-4 || u + v > 1.0 + 1e-4 {
        return None;
    }
    let t = e2.dot(q) * inv;
    Some(t)
}

/// Faces of a part's `[COL]` that a door or a glass part covers: a ray from the face centroid along
/// its normal (both directions, up to `max_dist` m) hits a door's or a glass part's `[COL]`
/// (world space).
/// This is the vanilla / ZModeler use of 142 PHYS_CAR_VOID on the chassis: the chassis faces
/// behind doors, windows and screens are void so shots and peds reach the part in front (the
/// reference car: 54 of 130 chassis faces, all under doors/glass).
pub fn covered_faces(scene: &Scene, name: &str, max_dist: f32) -> Vec<(usize, Vec<u32>)> {
    let rig = Rig::build(scene);
    let Some(b) = rig.find(name) else { return Vec::new() };
    let world_tris = |n: usize| -> Vec<[Vec3; 3]> {
        let Some(mi) = scene.nodes[n].mesh else { return Vec::new() };
        let w = scene.world_transform(n);
        let m = &scene.meshes[mi];
        m.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|k| w.transform_point3(Vec3::from(m.positions[t[k] as usize])))).collect()
    };
    let others: Vec<[Vec3; 3]> = rig
        .bones
        .iter()
        .enumerate()
        .filter(|(i, x)| *i != b && (x.name.starts_with("door_") || x.collision_nodes.iter().any(|&n| ec::node_surfaces(scene, n, &x.name).iter().any(|s| s.is_glass()))))
        .flat_map(|(_, x)| x.collision_nodes.iter().flat_map(|&n| world_tris(n)).collect::<Vec<_>>())
        .collect();
    let mut out = Vec::new();
    for &n in &rig.bones[b].collision_nodes {
        let tris = world_tris(n);
        let mut faces = Vec::new();
        for (fi, t) in tris.iter().enumerate() {
            let nrm = (t[1] - t[0]).cross(t[2] - t[0]);
            if nrm.length() < 1e-12 {
                continue;
            }
            let nrm = nrm.normalize();
            let o = (t[0] + t[1] + t[2]) / 3.0;
            let hit = others.iter().any(|u| ray_tri(o, nrm, u[0], u[1], u[2]).is_some_and(|d| d.abs() <= max_dist));
            if hit {
                faces.push(fi as u32);
            }
        }
        out.push((n, faces));
    }
    out
}

/// Inner (enclosed) faces of every `[COL]` node of a part: (node, faces).
pub fn inner_faces(scene: &Scene, name: &str) -> Vec<(usize, Vec<u32>)> {
    let rig = Rig::build(scene);
    let Some(b) = rig.find(name) else { return Vec::new() };
    rig.bones[b].collision_nodes.iter().filter_map(|&n| Some((n, ec::inner_faces(&scene.meshes[scene.nodes[n].mesh?])))).collect()
}
