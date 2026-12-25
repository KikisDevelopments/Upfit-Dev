//! Projections ("Generate New"): planar (view direction or axis), box, cylinder, sphere, each
//! with fit-to-bounds / keep-aspect, applied to the selected faces of one channel.

use std::collections::BTreeSet;

use glam::Vec3;
use upfit_scene::Scene;

use super::UvEdit;
use crate::MeshError;

/// How UVs are generated from 3D positions (directions / centres in mesh-local space).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Projection {
    /// Project along `normal` (the view direction: looking along it). `up` = the direction that
    /// becomes +V (None = world-up-like choice: +Y unless parallel to `normal`, then -Z).
    Planar { normal: Vec3, up: Option<Vec3> },
    /// Each face projects along the box side its normal points to most (cube projection).
    Box,
    /// Around `axis` through `center` (None = selection bounds centre): U = angle, V = height.
    /// The U seam sits behind `-front` ... at angle 0 = +X-ish of the axis frame.
    Cylinder { axis: Vec3, center: Option<Vec3> },
    /// Around `center` with poles on `axis`: U = longitude, V = latitude.
    Sphere { axis: Vec3, center: Option<Vec3> },
}

/// Options for [`project`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectOptions {
    /// Scale + move the result into the 0..1 square.
    pub fit: bool,
    /// With `fit`: keep the aspect ratio (same scale on U and V).
    pub keep_aspect: bool,
    /// Without `fit`: UV units per metre (1.0 = one texture repeat per metre).
    pub scale: f32,
    /// Continuous mesh surface (ZModeler): ON = the selection is projected as one surface (only
    /// the projection's own cuts, e.g. box sides and the cylinder wrap, split it); OFF (with
    /// `fit`) = each existing UV island of the selection stays a separate chart: projected the
    /// same way, then the charts are packed side by side into 0..1 (no rotation).
    pub continuous: bool,
}

impl Default for ProjectOptions {
    fn default() -> Self {
        ProjectOptions { fit: true, keep_aspect: true, scale: 1.0, continuous: true }
    }
}

/// Generate new UVs on `channel` for `faces` of `node` (one undo step). Faces outside the set
/// keep their UVs; shared render vertices at the selection border are split.
pub fn project(scene: &Scene, node: usize, channel: u8, faces: &BTreeSet<u32>, proj: Projection, opts: ProjectOptions) -> Result<UvEdit, MeshError> {
    super::edit_impl::project(scene, node, channel, faces, proj, opts)
}
