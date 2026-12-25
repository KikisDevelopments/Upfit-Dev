//! Unwrap: angle-preserving (conformal, LSCM) flattening of the selected faces, cut along seams,
//! respecting pinned UV vertices; plus a "smart project" automatic unwrap.

use std::collections::BTreeSet;

use serde::Serialize;
use upfit_scene::Scene;

use super::pack::PackOptions;
use super::UvEdit;
use crate::MeshError;

/// Unwrap method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnwrapMethod {
    /// Least-squares conformal map (Lévy et al. 2002), solved with conjugate gradients.
    #[default]
    Conformal,
    /// Angle-based flattening: NOT implemented (returns `MeshError::NotImplemented`).
    AngleBased,
}

/// Options for [`unwrap`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnwrapOptions {
    pub method: UnwrapMethod,
    /// Continuous mesh surface (ZModeler): ON = cut only along marked seams; OFF = also cut
    /// along the channel's existing UV splits.
    pub continuous: bool,
    /// Also cut along hard (normal-split) edges.
    pub cut_hard_edges: bool,
    /// Keep pinned UV vertices where they are (charts with 2+ pins are solved around them).
    pub use_pins: bool,
    /// Pack the resulting charts into 0..1 afterwards (None = each chart is scaled to its 3D size
    /// and placed where its faces' old UVs were). See [`UnwrapOptions::placement`]: with the
    /// default `Auto`, a PARTIAL unwrap (not every face of the mesh) is fitted back in place
    /// instead of packed.
    pub pack: Option<PackOptions>,
    /// Conjugate-gradient iteration cap per chart.
    pub max_iterations: u32,
    /// Where the unwrapped charts end up.
    pub placement: UnwrapPlacement,
}

/// Where unwrapped charts are placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnwrapPlacement {
    /// `InPlace(FitBounds)` when only part of the mesh is unwrapped (the other islands stay where
    /// they are and the new ones do not land on top of them); otherwise follow
    /// [`UnwrapOptions::pack`] (pack into 0..1, or leave each chart at its old UVs when `None`).
    #[default]
    Auto,
    /// Always follow [`UnwrapOptions::pack`] (the behaviour in older versions).
    Pack,
    /// Fit the unwrapped charts (packed together among themselves) back into the space their
    /// faces' old UVs occupied.
    InPlace(InPlaceFit),
}

/// How [`UnwrapPlacement::InPlace`] fits the new charts into the old space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InPlaceFit {
    /// Largest uniform scale that fits inside the old UV bounding box, centred in it (never
    /// leaves the old box; default).
    #[default]
    FitBounds,
    /// Same total UV area as before, centred on the old bounding box's centre (keeps texel
    /// density; can stick out of the old box when the new shape is less compact).
    SameArea,
}

impl Default for UnwrapOptions {
    fn default() -> Self {
        UnwrapOptions { method: UnwrapMethod::Conformal, continuous: false, cut_hard_edges: false, use_pins: true, pack: Some(PackOptions::default()), max_iterations: 4000, placement: UnwrapPlacement::Auto }
    }
}

/// Measured distortion of an unwrap / projection result.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Distortion {
    pub charts: usize,
    pub faces: usize,
    /// Faces with clockwise UV winding after the operation.
    pub flipped: usize,
    /// Area-weighted mean angle distortion (0..1, see `query::FaceStretch::angle`).
    pub mean_angle: f32,
    pub max_angle: f32,
    /// Area-weighted mean |ln(area ratio)| (0 = even texel density across the faces).
    pub mean_area_log: f32,
    /// Area-weighted mean conformal error (1 = perfect).
    pub mean_conformal: f32,
    /// Charts whose solver did not converge (result still applied).
    pub unconverged: usize,
}

/// Unwrap `faces` of `node` on `channel` (one undo step).
pub fn unwrap(scene: &Scene, node: usize, channel: u8, faces: &BTreeSet<u32>, opts: &UnwrapOptions) -> Result<UvEdit, MeshError> {
    super::unwrap_impl::unwrap(scene, node, channel, faces, opts)
}

/// Options for [`smart_project`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SmartOptions {
    /// Faces whose normals differ from a group's normal by more than this go to another group.
    pub angle_limit_deg: f32,
    /// Also cut at marked seams.
    pub use_seams: bool,
    pub pack: PackOptions,
}

impl Default for SmartOptions {
    fn default() -> Self {
        SmartOptions { angle_limit_deg: 66.0, use_seams: true, pack: PackOptions::default() }
    }
}

/// Smart project: group connected faces by normal angle, project each group along its average
/// normal, pack the groups (one undo step).
pub fn smart_project(scene: &Scene, node: usize, channel: u8, faces: &BTreeSet<u32>, opts: &SmartOptions) -> Result<UvEdit, MeshError> {
    super::unwrap_impl::smart_project(scene, node, channel, faces, opts)
}
