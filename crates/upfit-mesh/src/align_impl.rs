//! Bodies of [`crate::align`].

use std::collections::BTreeSet;

use glam::{Mat3, Mat4, Quat, Vec3};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_rig::RigEdit;
use upfit_scene::{NodeKind, Scene};

use crate::align::*;
use crate::{node_mesh, MeshError, Topology};

fn inv(s: impl Into<String>) -> MeshError {
    MeshError::Invalid(s.into())
}

/// Target as a plane or a line in mesh-local space.
enum Local {
    Plane { q: Vec3, n: Vec3 },
    Line { a: Vec3, d: Vec3 },
}

fn to_local(target: &AlignTarget, world: Mat4) -> Result<Local, MeshError> {
    let inv_w = world.inverse();
    let wt = Mat3::from_mat4(world).transpose();
    let pt = |p: Vec3, s: AlignSpace| if s == AlignSpace::World { inv_w.transform_point3(p) } else { p };
    let nrm = |n: Vec3, s: AlignSpace| if s == AlignSpace::World { wt * n } else { n };
    let plane = |q: Vec3, n: Vec3, s: AlignSpace| -> Result<Local, MeshError> {
        let n = nrm(n, s).try_normalize().ok_or_else(|| inv("the plane's normal is zero"))?;
        Ok(Local::Plane { q: pt(q, s), n })
    };
    match *target {
        AlignTarget::AxisValue { axis, value, space } => plane(axis.unit() * value, axis.unit(), space),
        AlignTarget::Plane { point, normal, space } => plane(point, normal, space),
        AlignTarget::Plane3 { a, b, c, space } => {
            let n = (b - a).cross(c - a);
            if n.length() <= 1e-9 * (b - a).length().max(1e-9) * (c - a).length().max(1e-9) {
                return Err(inv("the three points lie on one line: they do not define a plane"));
            }
            plane(a, n, space)
        }
        AlignTarget::Line { a, b, space } => {
            let (a, b) = (pt(a, space), pt(b, space));
            let d = (b - a).try_normalize().ok_or_else(|| inv("the line's two points are the same"))?;
            Ok(Local::Line { a, d })
        }
    }
}

pub fn align_vertices(scene: &Scene, node: usize, verts: &BTreeSet<u32>, target: &AlignTarget, how: AlignProjection) -> Result<AlignOutcome, MeshError> {
    let (_, m) = node_mesh(scene, node)?;
    let t = Topology::for_node(scene, node, m);
    if let Some(&bad) = verts.iter().find(|&&v| v as usize >= t.vertex_count()) {
        return Err(inv(format!("vertex {bad} does not exist (the mesh has {} vertices)", t.vertex_count())));
    }
    let world = scene.world_transform(node);
    let tl = to_local(target, world)?;
    let space = match *target {
        AlignTarget::AxisValue { space, .. } | AlignTarget::Line { space, .. } | AlignTarget::Plane { space, .. } | AlignTarget::Plane3 { space, .. } => space,
    };
    let dir = match how {
        AlignProjection::Nearest => None,
        AlignProjection::Along(d) => {
            let d = if space == AlignSpace::World { world.inverse().transform_vector3(d) } else { d };
            Some(d.try_normalize().ok_or_else(|| inv("the projection direction is zero"))?)
        }
    };
    let mut moves = Vec::new();
    let (mut skipped, mut max_d) = (0usize, 0.0f32);
    for &v in verts {
        let p = t.positions[v as usize];
        let np = match (&tl, dir) {
            (Local::Plane { q, n }, None) => Some(p - *n * n.dot(p - *q)),
            (Local::Plane { q, n }, Some(d)) => {
                let den = n.dot(d);
                (den.abs() > 1e-6).then(|| p + d * (n.dot(*q - p) / den))
            }
            (Local::Line { a, d: ld }, None) => Some(*a + *ld * (p - *a).dot(*ld)),
            (Local::Line { a, d: ld }, Some(d)) => {
                // point on p + s d closest to the line a + u ld
                let w0 = p - *a;
                let (b, dd, e) = (d.dot(*ld), d.dot(w0), ld.dot(w0));
                let den = 1.0 - b * b;
                (den.abs() > 1e-6).then(|| p + d * ((b * e - dd) / den))
            }
        };
        match np {
            Some(np) if (np - p).length() > 0.0 => {
                max_d = max_d.max((world.transform_point3(np) - world.transform_point3(p)).length());
                moves.push((t.members(v)[0], np.to_array()));
            }
            Some(_) => {}
            None => skipped += 1,
        }
    }
    let moved = moves.len();
    let edit = if moves.is_empty() { None } else { crate::xform::set_positions_edit(scene, node, &moves)? };
    let edit = edit.map(|e| match e {
        SceneEdit::Batch { edits, .. } => SceneEdit::Batch { label: format!("Align {moved} vertices"), edits },
        e => SceneEdit::Batch { label: format!("Align {moved} vertices"), edits: vec![e] },
    });
    Ok(AlignOutcome { edit, moved, skipped, max_distance: max_d })
}

/// A LOD / collision slot moves with its compound part.
fn part_of(scene: &Scene, node: usize) -> usize {
    let n = &scene.nodes[node];
    match n.parent {
        Some(p) if n.lod.is_some() && scene.nodes[p].kind == NodeKind::Compound => p,
        _ => node,
    }
}

fn set_world(scene: &Scene, node: usize, rot: Quat, pos: Vec3, label: String) -> Option<SceneEdit> {
    let n = &scene.nodes[node];
    let (scale, _, _) = scene.world_transform(node).to_scale_rotation_translation();
    let new_world = Mat4::from_scale_rotation_translation(scale, rot, pos);
    let pw = n.parent.map_or(Mat4::IDENTITY, |p| scene.world_transform(p));
    let local = pw.inverse() * new_world;
    if local.abs_diff_eq(n.local, 1e-7) {
        return None;
    }
    Some(SceneEdit::Batch { label, edits: vec![SceneEdit::Rig(Box::new(RigEdit::SetTransform { node, from: n.local, to: local }))] })
}

pub fn align_object_to_node(scene: &Scene, node: usize, other: usize, what: ObjectAlign) -> Result<Option<SceneEdit>, MeshError> {
    align_object_axes(scene, node, other, [what.position; 3], what.orientation)
}

pub fn align_object_axes(scene: &Scene, node: usize, other: usize, axes: [bool; 3], orientation: bool) -> Result<Option<SceneEdit>, MeshError> {
    if node >= scene.nodes.len() {
        return Err(MeshError::NoNode(node));
    }
    if other >= scene.nodes.len() {
        return Err(MeshError::NoNode(other));
    }
    let node = part_of(scene, node);
    if node == part_of(scene, other) {
        return Err(inv("a part cannot be aligned to itself"));
    }
    let mut a = other;
    while let Some(p) = scene.nodes[a].parent {
        if p == node {
            return Err(inv("the target is inside the node being moved: it would move away with it"));
        }
        a = p;
    }
    if !axes.iter().any(|&a| a) && !orientation {
        return Ok(None);
    }
    let (_, r0, t0) = scene.world_transform(node).to_scale_rotation_translation();
    let (_, r1, t1) = scene.world_transform(other).to_scale_rotation_translation();
    let rot = if orientation { r1 } else { r0 };
    let pos = Vec3::new(if axes[0] { t1.x } else { t0.x }, if axes[1] { t1.y } else { t0.y }, if axes[2] { t1.z } else { t0.z });
    Ok(set_world(scene, node, rot, pos, format!("Align {} to {}", scene.nodes[node].name, scene.nodes[other].name)))
}

pub fn align_object_to_face(scene: &Scene, node: usize, other: usize, face: u32, up: Axis3, offset: f32, what: ObjectAlign) -> Result<Option<SceneEdit>, MeshError> {
    if node >= scene.nodes.len() {
        return Err(MeshError::NoNode(node));
    }
    let g = crate::node_geometry(scene, other)?;
    if face as usize >= g.topo.face_count() {
        return Err(inv(format!("face {face} does not exist (the mesh has {} faces)", g.topo.face_count())));
    }
    let node = part_of(scene, node);
    if node == part_of(scene, other) {
        return Err(inv("a part cannot be aligned to one of its own faces"));
    }
    let [a, b, c] = g.face_world(face);
    let n = (b - a).cross(c - a).try_normalize().ok_or_else(|| inv("that face has no area (degenerate)"))?;
    let centre = (a + b + c) / 3.0;
    let (_, r0, t0) = scene.world_transform(node).to_scale_rotation_translation();
    let cur_up = r0 * up.unit();
    let rot = if what.orientation { Quat::from_rotation_arc(cur_up.normalize_or(Vec3::Y), n) * r0 } else { r0 };
    let pos = if what.position { centre + n * offset } else { t0 };
    Ok(set_world(scene, node, rot, pos, format!("Align {} to a face of {}", scene.nodes[node].name, scene.nodes[other].name)))
}
