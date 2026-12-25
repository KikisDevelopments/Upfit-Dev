//! One-click dummy rotations: set or add yaw / pitch / roll on the selected nodes'
//! OWN axes as one undoable edit, through the local-axis machinery (geometry and
//! children stay where they are in the world; an empty dummy simply turns).
//!
//! Facing convention (no Upfit code before this batch gave a dummy a "facing"; the siren editor
//! steers lights only through the carcols `delta`): a node FACES along its local GTA +Y axis,
//! which is the scene's local -Z (scene = ZModeler space: Y up, nose toward -Z, X mirrored
//! against GTA). A node with identity rotation therefore faces the car's nose = "Front".
//! Whether the game turns a siren by its bone's rotation as well as by `delta` is NOT verified:
//! check in game before relying on bone yaw for siren direction.
//!
//! Angles are in VEHICLE terms, measured in vehicle space whatever the parent's rotation:
//! * yaw: 0 = front, +90 = vehicle LEFT (driver side on a left-hand-drive car), -90 = right,
//!   180 = rear - the same sign as carcols `delta` (0 front, +pi/2 left, -pi/2 right);
//! * pitch: + = the facing tilts up;
//! * roll: about the facing axis, + = the node's top leans towards the driver side.
//! Absolute = `R = Ry(yaw) * Rx(pitch) * Rz(roll)` in vehicle axes (Y-X-Z Euler); setting one
//! angle keeps the other two. Relative yaw turns about the vehicle's up axis.

use glam::{EulerRot, Mat4, Quat, Vec3};
use upfit_scene::edit::SceneEdit;
use upfit_scene::{Scene, Space};

use crate::axis::{axis_owner, axis_world, set_axis_labeled, AxisOptions};
use crate::MeshError;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FacingOp {
    /// Absolute yaw in degrees (0 front, +90 left / driver side).
    SetYaw(f32),
    /// Turn by this many degrees about the vehicle's up axis (+ = towards the left).
    AddYaw(f32),
    SetPitch(f32),
    SetRoll(f32),
}

impl FacingOp {
    pub fn label(&self) -> String {
        match self {
            FacingOp::SetYaw(d) => format!("face {}", compass_name(*d)),
            FacingOp::AddYaw(d) => format!("turn {d:+}°"),
            FacingOp::SetPitch(d) => format!("pitch {d}°"),
            FacingOp::SetRoll(d) => format!("roll {d}°"),
        }
    }
}

/// The eight compass buttons: (key, label, yaw degrees, carcols `delta` text from the user's
/// cheat sheet - reference only, unverified).
pub const COMPASS: [(&str, &str, f32, &str); 8] = [
    ("front", "Front", 0.0, "0"),
    ("front_right", "Front-right", -45.0, "-0.78539816"),
    ("right", "Right", -90.0, "-1.57079633"),
    ("back_right", "Back-right", -135.0, "-2.35619449"),
    ("back", "Back", 180.0, "3.14159265"),
    ("back_left", "Back-left", 135.0, "2.35619449"),
    ("left", "Left", 90.0, "1.57079633"),
    ("front_left", "Front-left", 45.0, "0.78539816"),
];

pub fn compass_name(deg: f32) -> String {
    let n = norm(deg);
    COMPASS.iter().find(|c| (norm(c.2) - n).abs() < 0.01).map(|c| c.1.to_string()).unwrap_or_else(|| format!("{n:.0}°"))
}

fn norm(d: f32) -> f32 {
    let mut d = d % 360.0;
    if d > 180.0 {
        d -= 360.0;
    }
    if d <= -180.0 {
        d += 360.0;
    }
    d
}

/// +1 when the scene's +X is the vehicle's right (glTF), -1 when it is the left (ZModeler).
fn sgn(space: Space) -> f32 {
    match space {
        Space::ZModeler => -1.0,
        Space::GltfRightHanded => 1.0,
    }
}

/// Local facing axis in scene terms (GTA +Y).
pub const LOCAL_FACING: Vec3 = Vec3::NEG_Z;

/// World facing direction of `node`'s axes (its part's axes for a LOD slot child).
pub fn facing_dir(s: &Scene, node: usize) -> Vec3 {
    let (_, r, _) = axis_world(s, node).to_scale_rotation_translation();
    (r * LOCAL_FACING).normalize_or_zero()
}

/// World origin of `node`'s axes (its part's for a LOD slot child).
pub fn origin(s: &Scene, node: usize) -> Vec3 {
    axis_world(s, node).w_axis.truncate()
}

/// (yaw, pitch, roll) in degrees, vehicle convention.
pub fn angles(s: &Scene, node: usize) -> (f32, f32, f32) {
    let (_, r, _) = axis_world(s, node).to_scale_rotation_translation();
    let (y, p, rl) = r.to_euler(EulerRot::YXZ);
    let k = sgn(s.space);
    (norm((y * k).to_degrees()), norm(p.to_degrees()), norm((rl * k).to_degrees()))
}

/// The new world axes of `node` for `op`.
pub fn target_world(s: &Scene, node: usize, op: FacingOp) -> Mat4 {
    let w = axis_world(s, node);
    let (sc, r, t) = w.to_scale_rotation_translation();
    let k = sgn(s.space);
    let r2 = match op {
        FacingOp::AddYaw(d) => Quat::from_rotation_y((d * k).to_radians()) * r,
        _ => {
            let (y, p, rl) = r.to_euler(EulerRot::YXZ);
            let (mut y, mut p, mut rl) = (y, p, rl);
            match op {
                FacingOp::SetYaw(d) => y = (d * k).to_radians(),
                FacingOp::SetPitch(d) => p = d.to_radians(),
                FacingOp::SetRoll(d) => rl = (d * k).to_radians(),
                FacingOp::AddYaw(_) => unreachable!(),
            }
            Quat::from_euler(EulerRot::YXZ, y, p, rl)
        }
    };
    Mat4::from_scale_rotation_translation(sc, r2.normalize(), t)
}

/// ONE edit applying `op` to every node of `nodes` (LOD slot children act on their part; a part
/// listed twice is turned once). Geometry and children keep their world placement. `Ok(None)`
/// when every node already has that orientation.
pub fn facing_edit(s: &Scene, nodes: &[usize], op: FacingOp, opts: AxisOptions) -> Result<Option<SceneEdit>, MeshError> {
    let mut owners: Vec<usize> = vec![];
    for &n in nodes {
        if n >= s.nodes.len() {
            return Err(MeshError::Invalid(format!("node {n} does not exist")));
        }
        let o = axis_owner(s, n);
        if !owners.contains(&o) {
            owners.push(o);
        }
    }
    let mut work = s.clone_without_textures();
    let mut edits = vec![];
    for &o in &owners {
        let to = target_world(&work, o, op);
        if axis_world(&work, o).abs_diff_eq(to, 1e-6) {
            continue;
        }
        let e = set_axis_labeled(&work, o, to, opts, &op.label()).map_err(|e| MeshError::Invalid(format!("{}: {e}", s.nodes[o].name)))?;
        if let Some(e) = e {
            e.apply(&mut work).map_err(|e| MeshError::Invalid(e.0))?;
            edits.push(e);
        }
    }
    Ok(match edits.len() {
        0 => None,
        1 => edits.pop(),
        n => Some(SceneEdit::Batch { label: format!("Local axis: {} ({n} nodes)", op.label()), edits }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::vehicle_scene;
    use upfit_scene::{Node, NodeKind};

    fn find(s: &Scene, n: &str) -> usize {
        s.nodes.iter().position(|x| x.name == n).unwrap()
    }
    fn world_verts(s: &Scene, n: usize) -> Vec<Vec3> {
        let w = s.world_transform(n);
        s.meshes[s.nodes[n].mesh.unwrap()].positions.iter().map(|p| w.transform_point3(Vec3::from(*p))).collect()
    }

    #[test]
    fn compass_matches_cheat_sheet_signs() {
        for (_, _, deg, delta) in COMPASS {
            let d: f32 = delta.parse().unwrap();
            assert!((norm(deg).to_radians() - d).abs() < 1e-5 || (deg == 180.0 && (d - std::f32::consts::PI).abs() < 1e-5), "{deg} vs {delta}");
        }
    }

    #[test]
    fn empty_dummy_turns_in_vehicle_space_under_rotated_parent() {
        let mut s = Scene::default();
        let mut p = Node::new("chassis", NodeKind::Dummy);
        p.local = Mat4::from_rotation_translation(Quat::from_rotation_y(0.6) * Quat::from_rotation_x(0.2), Vec3::new(1.0, 2.0, 3.0));
        let root = s.add_node(p, None);
        let mut d = Node::new("siren1", NodeKind::Dummy);
        d.local = Mat4::from_translation(Vec3::new(0.2, 0.1, 0.0));
        let n = s.add_node(d, Some(root));
        let pos0 = s.world_transform(n).w_axis;
        // ZModeler space: left = +X, front = -Z
        for (deg, want) in [(0.0, Vec3::NEG_Z), (90.0, Vec3::X), (-90.0, Vec3::NEG_X), (180.0, Vec3::Z), (45.0, Vec3::new(1.0, 0.0, -1.0).normalize())] {
            let e = facing_edit(&s, &[n], FacingOp::SetYaw(deg), AxisOptions::default()).unwrap();
            let mut t = s.clone();
            if let Some(e) = e {
                e.apply(&mut t).unwrap();
            }
            let f = facing_dir(&t, n);
            // pitch / roll of the parent were kept, so compare the horizontal part
            let h = Vec3::new(f.x, 0.0, f.z).normalize();
            assert!(h.abs_diff_eq(want, 1e-4), "{deg}: {h} vs {want}");
            assert!((angles(&t, n).0 - norm(deg)).abs() < 0.01, "{deg}: {:?}", angles(&t, n));
            assert!(t.world_transform(n).w_axis.abs_diff_eq(pos0, 1e-5), "origin stays");
        }
        // absolute pitch / roll then relative yaw, all in one place each
        let mut t = s.clone();
        for op in [FacingOp::SetYaw(0.0), FacingOp::SetPitch(0.0), FacingOp::SetRoll(0.0), FacingOp::AddYaw(90.0)] {
            if let Some(e) = facing_edit(&t, &[n], op, AxisOptions::default()).unwrap() {
                e.apply(&mut t).unwrap();
            }
        }
        assert!(facing_dir(&t, n).abs_diff_eq(Vec3::X, 1e-4), "{}", facing_dir(&t, n));
        if let Some(e) = facing_edit(&t, &[n], FacingOp::SetPitch(90.0), AxisOptions::default()).unwrap() {
            e.apply(&mut t).unwrap();
        }
        assert!(facing_dir(&t, n).abs_diff_eq(Vec3::Y, 1e-4), "pitch +90 faces up: {}", facing_dir(&t, n));
        // glTF space: left = -X
        let mut g = s.clone();
        g.space = Space::GltfRightHanded;
        let e = facing_edit(&g, &[n], FacingOp::SetYaw(90.0), AxisOptions::default()).unwrap().unwrap();
        e.apply(&mut g).unwrap();
        let f = facing_dir(&g, n);
        assert!(Vec3::new(f.x, 0.0, f.z).normalize().abs_diff_eq(Vec3::NEG_X, 1e-4));
    }

    #[test]
    fn geometry_and_children_stay_put_and_undo_is_exact() {
        let mut s = vehicle_scene();
        let si = find(&s, "siren1");
        let mut child = Node::new("siren1_helper", NodeKind::Dummy);
        child.local = Mat4::from_translation(Vec3::new(0.0, 0.05, 0.0));
        let c = s.add_node(child, Some(si));
        let v0 = world_verts(&s, si);
        let c0 = s.world_transform(c);
        let before = s.clone();
        let e = facing_edit(&s, &[si, si], FacingOp::SetYaw(-90.0), AxisOptions::default()).unwrap().unwrap();
        e.apply(&mut s).unwrap();
        assert!((angles(&s, si).0 + 90.0).abs() < 0.01);
        for (a, b) in v0.iter().zip(world_verts(&s, si)) {
            assert!(a.abs_diff_eq(b, 1e-5), "geometry moved: {a} {b}");
        }
        assert!(s.world_transform(c).abs_diff_eq(c0, 1e-5), "child moved");
        // relative turn on two nodes = one edit
        let e2 = facing_edit(&s, &[si, c], FacingOp::AddYaw(45.0), AxisOptions::default()).unwrap().unwrap();
        e2.apply(&mut s).unwrap();
        assert!((angles(&s, si).0 + 45.0).abs() < 0.01, "{:?}", angles(&s, si));
        e2.invert().apply(&mut s).unwrap();
        e.invert().apply(&mut s).unwrap();
        assert_eq!(s.nodes[si].local, before.nodes[si].local);
        assert_eq!(s.meshes[s.nodes[si].mesh.unwrap()].positions, before.meshes[before.nodes[si].mesh.unwrap()].positions, "undo is bit-exact");
        // already facing that way -> nothing to do
        let mut z = Scene::default();
        let d = z.add_node(Node::new("d", NodeKind::Dummy), None);
        assert!(facing_edit(&z, &[d], FacingOp::SetYaw(0.0), AxisOptions::default()).unwrap().is_none());
    }
}
