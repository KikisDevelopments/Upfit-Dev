//! Which letter an axis has. The document is Y-up with the front at -Z, and so is the
//! view space. Under the Blender keys the letters are Blender's: X right, Y front, Z up (also the
//! game's own axes). Only names, signs and typed values change, never the document.
//!
//! The gizmo and the mouse-following transforms work in the *shown* frame ([`frame`]), so their
//! locks, typed values and labels are indexed by letter. Places that print a position use
//! [`show`]; choices of a document axis (mirror, projection) list [`ORDER`]-ed letters.

use glam::Vec3;

use crate::keys::{self, Preset};

pub fn z_up() -> bool {
    keys::base() == Preset::Blender
}

/// The axes X, Y, Z of the current preset, from those of a Y-up frame.
pub fn frame(a: [Vec3; 3]) -> [Vec3; 3] {
    if z_up() { [a[0], -a[2], a[1]] } else { a }
}

/// A view-space position / offset as the current preset writes it.
pub fn show(v: Vec3) -> Vec3 {
    if z_up() { Vec3::new(v.x, -v.z, v.y) } else { v }
}

/// Back from [`show`].
pub fn unshow(v: Vec3) -> Vec3 {
    if z_up() { Vec3::new(v.x, v.z, -v.y) } else { v }
}

/// (document axis, letter) in the order X, Y, Z: for choices where the sign does not matter.
pub fn letters() -> [(usize, &'static str); 3] {
    if z_up() { [(0, "X"), (2, "Y"), (1, "Z")] } else { [(0, "X"), (1, "Y"), (2, "Z")] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Keymap;

    #[test]
    fn letters_follow_the_preset() {
        let v = Vec3::new(1.0, 2.0, -3.0);
        let doc = [Vec3::X, Vec3::Y, Vec3::Z];
        for p in Preset::ALL {
            keys::install(&Keymap::preset(p));
            assert_eq!(unshow(show(v)), v);
            let f = frame(doc);
            // a rotation, not a mirror image; and the same rule for axes and positions
            assert_eq!(f[0].cross(f[1]), f[2]);
            assert_eq!(show(v), Vec3::new(v.dot(f[0]), v.dot(f[1]), v.dot(f[2])));
            for (n, (k, _)) in letters().into_iter().enumerate() {
                assert_eq!(f[n].abs(), doc[k]);
            }
        }
        keys::install(&Keymap::preset(Preset::Blender));
        // 2 up, 3 to the front
        assert_eq!(show(v), Vec3::new(1.0, 3.0, 2.0));
        keys::install(&Keymap::default());
        assert_eq!(show(v), v);
    }
}
