//! Island packing, fit to 0..1 and average island scale.

use std::collections::BTreeSet;

use upfit_scene::Scene;

use super::UvEdit;
use crate::MeshError;

/// Options for [`pack`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PackOptions {
    /// Gap between islands and to the square's border, in texture pixels.
    pub margin_px: f32,
    /// Texture size the margin refers to (square side in pixels; use the larger side).
    pub texture_px: u32,
    /// Allow 90-degree steps and turning each island to its smallest bounding rectangle.
    pub rotate: bool,
    /// Keep island sizes (relative AND absolute): only move (and rotate) them; islands that do
    /// not fit are reported in the notes and placed outside the square.
    pub keep_scale: bool,
    /// Scale islands to the same texel density first (average island scale).
    pub average_scale: bool,
}

impl Default for PackOptions {
    fn default() -> Self {
        PackOptions { margin_px: 4.0, texture_px: 1024, rotate: true, keep_scale: false, average_scale: true }
    }
}

/// Pack the islands `islands` (ids of `UvTopology::build(scene, node, channel)`; None = all)
/// into the 0..1 square without overlaps (bounding-box shelf packing), one undo step. Pinned
/// islands are packed too (pins do not restrict packing).
pub fn pack(scene: &Scene, node: usize, channel: u8, islands: Option<&BTreeSet<u32>>, opts: &PackOptions) -> Result<UvEdit, MeshError> {
    super::pack_impl::pack(scene, node, channel, islands, opts)
}

/// Scale + move each island (`islands`, None = all) to fill 0..1 on its own.
pub fn fit_islands(scene: &Scene, node: usize, channel: u8, islands: Option<&BTreeSet<u32>>, keep_aspect: bool) -> Result<UvEdit, MeshError> {
    super::pack_impl::fit_islands(scene, node, channel, islands, keep_aspect)
}

/// Rescale islands (about their own centres) so they all have the same texel density (UV area
/// per 3D area); total UV area is kept.
pub fn average_island_scale(scene: &Scene, node: usize, channel: u8, islands: Option<&BTreeSet<u32>>) -> Result<UvEdit, MeshError> {
    super::pack_impl::average_island_scale(scene, node, channel, islands)
}
