//! Coordinate-frame conversion into ZModeler space (the space every Upfit scene uses) and small
//! geometry helpers shared by the importers.
//!
//! ZModeler space: Y up, the vehicle's nose toward -Z, and X mirrored against a right-handed
//! frame (a left-hand-drive steering wheel sits at +X). GTA space: Z up, nose toward +Y, right
//! handed. The exporter maps ZModeler -> GTA with `(x, y, z) -> (-x, -z, y)` (a reflection:
//! triangles are reversed and tangent handedness flips), so the reader side uses the inverse
//! [`from_gta`] and reverses triangles again.

use crate::{Axis, ImportOptions};
use glam::{Mat3, Mat4, Quat, Vec3};

/// GTA -> ZModeler (inverse of `upfit_export::rig::to_gta`).
pub fn from_gta(g: Vec3) -> Vec3 {
    Vec3::new(-g.x, g.z, -g.y)
}

/// GTA orientation -> ZModeler orientation (inverse of `upfit_export::rig::rot_to_gta`).
pub fn rot_from_gta(q: Quat) -> Mat3 {
    let c = Mat3::from_cols(Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, -1.0, 0.0));
    c.transpose() * Mat3::from_quat(q) * c
}

/// A ZModeler-space world matrix from a GTA bone pose.
pub fn zm_world(rot: Quat, t: Vec3) -> Mat4 {
    let r = rot_from_gta(rot);
    let mut m = Mat4::from_mat3(r);
    m.w_axis = from_gta(t).extend(1.0);
    m
}

/// Linear map from a generic file's frame (its up / forward axes and handedness) into ZModeler
/// space, plus whether it is a reflection (then triangles must be reversed to keep faces
/// pointing the same way).
///
/// Defaults (up +Y, forward -Z, right-handed) give exactly the inverse of Upfit's own glTF
/// export (mirror X, reverse winding), so an exported GLB / OBJ comes back in place.
pub fn generic_to_zm(o: &ImportOptions) -> Result<(Mat3, bool), String> {
    let up = Vec3::from(o.up.vector());
    let fwd = Vec3::from(o.forward.vector());
    if up.dot(fwd).abs() > 0.5 {
        return Err(format!("up axis {} and forward axis {} must be different axes", axis_label(o.up), axis_label(o.forward)));
    }
    let side = if o.source_left_handed { -up.cross(fwd) } else { up.cross(fwd) };
    // columns = the file's (up, forward, side) vectors; their images in ZModeler space
    let file = Mat3::from_cols(up, fwd, side);
    let zm = Mat3::from_cols(Vec3::Y, Vec3::NEG_Z, Vec3::X);
    let m = zm * file.transpose();
    Ok((m, m.determinant() < 0.0))
}

/// Unit normals per triangle corner computed with a smoothing angle: a corner takes the
/// area-weighted sum of the face normals of all faces around the same position whose normal is
/// within `angle_deg` of its own face.
pub fn smooth_normals(positions: &[[f32; 3]], tris: &[[u32; 3]], angle_deg: f32) -> Vec<[Vec3; 3]> {
    let fnorm: Vec<Vec3> = tris
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| Vec3::from(positions[i as usize]));
            (b - a).cross(c - a)
        })
        .collect();
    let key = |p: [f32; 3]| [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()];
    let mut by_pos: std::collections::HashMap<[u32; 3], Vec<usize>> = std::collections::HashMap::new();
    for (f, t) in tris.iter().enumerate() {
        for &v in t {
            let e = by_pos.entry(key(positions[v as usize])).or_default();
            if e.last() != Some(&f) {
                e.push(f);
            }
        }
    }
    let cos = angle_deg.clamp(0.0, 180.0).to_radians().cos();
    tris.iter()
        .enumerate()
        .map(|(f, t)| {
            let own = fnorm[f].normalize_or_zero();
            let mut out = [Vec3::Y; 3];
            for (k, &v) in t.iter().enumerate() {
                let mut acc = Vec3::ZERO;
                for &g in &by_pos[&key(positions[v as usize])] {
                    let n = fnorm[g];
                    if g == f || n.normalize_or_zero().dot(own) >= cos - 1e-6 {
                        acc += n;
                    }
                }
                let n = acc.normalize_or_zero();
                out[k] = if n != Vec3::ZERO {
                    n
                } else if own != Vec3::ZERO {
                    own
                } else {
                    Vec3::Y
                };
            }
            out
        })
        .collect()
}

/// Axis names for messages.
pub fn axis_label(a: Axis) -> &'static str {
    match a {
        Axis::PosX => "+X",
        Axis::NegX => "-X",
        Axis::PosY => "+Y",
        Axis::NegY => "-Y",
        Axis::PosZ => "+Z",
        Axis::NegZ => "-Z",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gta_round_trip() {
        let v = Vec3::new(1.0, 2.0, 3.0);
        let to_gta = |v: Vec3| Vec3::new(-v.x, -v.z, v.y);
        assert_eq!(from_gta(to_gta(v)), v);
        assert_eq!(to_gta(from_gta(v)), v);
        let q = Quat::from_rotation_z(0.3);
        let r = rot_from_gta(q);
        let c = Mat3::from_cols(Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, -1.0, 0.0));
        let back = Quat::from_mat3(&(c * r * c.transpose()));
        assert!(back.angle_between(q) < 1e-5);
    }

    #[test]
    fn generic_frames() {
        let (m, refl) = generic_to_zm(&ImportOptions::default()).unwrap();
        assert!(refl);
        assert!((m * Vec3::X - Vec3::NEG_X).length() < 1e-6);
        assert!((m * Vec3::Y - Vec3::Y).length() < 1e-6);
        assert!((m * Vec3::Z - Vec3::Z).length() < 1e-6);
        // Z up, +Y forward (GTA-style / many Blender car exports)
        let o = ImportOptions { up: Axis::PosZ, forward: Axis::PosY, ..Default::default() };
        let (m, refl) = generic_to_zm(&o).unwrap();
        assert!(refl);
        assert!((m * Vec3::Z - Vec3::Y).length() < 1e-6);
        assert!((m * Vec3::Y - Vec3::NEG_Z).length() < 1e-6);
        // left-handed default frame = ZModeler space itself
        let (m, refl) = generic_to_zm(&ImportOptions { source_left_handed: true, ..Default::default() }).unwrap();
        assert!(!refl);
        assert!((m * Vec3::X - Vec3::X).length() < 1e-6);
        assert!(generic_to_zm(&ImportOptions { up: Axis::PosY, forward: Axis::NegY, ..Default::default() }).is_err());
    }

    #[test]
    fn smoothing_angle_splits_hard_edges() {
        // two faces at 90 degrees sharing an edge
        let p = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let tris = [[0, 1, 2], [0, 3, 1]];
        let hard = smooth_normals(&p, &tris, 30.0);
        assert!((hard[0][0] - Vec3::Z).length() < 1e-6);
        let soft = smooth_normals(&p, &tris, 100.0);
        assert!((soft[0][0].dot(Vec3::Z) - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);
    }
}
