//! UV layout export (the livery "template"): PNG / SVG / raw RGBA at a chosen size with island
//! outlines and optional fill, per material or whole part, several nodes at once.

use std::collections::BTreeSet;

use upfit_scene::Scene;

use crate::MeshError;

/// Options for the layout image.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutOptions {
    /// Image size in pixels (width, height).
    pub size: [u32; 2],
    /// Background RGBA (`[0,0,0,0]` = transparent).
    pub background: [u8; 4],
    /// Face fill RGBA (None = outlines only).
    pub fill: Option<[u8; 4]>,
    /// Edge colour RGBA.
    pub outline: [u8; 4],
    /// Seam (island border) colour RGBA; None = same as `outline`.
    pub seam: Option<[u8; 4]>,
    /// Draw every triangle edge (true) or only island borders (false).
    pub all_edges: bool,
    /// Only faces using this material (scene material index).
    pub material: Option<usize>,
    /// Only these faces (applies when ONE node is exported); None = all faces.
    pub faces: Option<BTreeSet<u32>>,
    /// Flip V so V=0 is the image's bottom row (OpenGL convention). GTA / DirectX textures have
    /// V=0 at the top, which is the default (false).
    pub flip_v: bool,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        LayoutOptions { size: [2048, 2048], background: [0, 0, 0, 0], fill: Some([76, 141, 255, 48]), outline: [255, 255, 255, 255], seam: Some([255, 64, 64, 255]), all_edges: true, material: None, faces: None, flip_v: false }
    }
}

/// Render the layout of `channel` of `nodes` to RGBA8 (`w * h * 4` bytes, rows top-down).
pub fn layout_rgba(scene: &Scene, nodes: &[usize], channel: u8, opts: &LayoutOptions) -> Result<Vec<u8>, MeshError> {
    super::edit_impl::layout_rgba(scene, nodes, channel, opts)
}

/// [`layout_rgba`] encoded as PNG.
pub fn layout_png(scene: &Scene, nodes: &[usize], channel: u8, opts: &LayoutOptions) -> Result<Vec<u8>, MeshError> {
    super::edit_impl::layout_png(scene, nodes, channel, opts)
}

/// The layout as an SVG document (one polygon per face, island borders as a separate path).
pub fn layout_svg(scene: &Scene, nodes: &[usize], channel: u8, opts: &LayoutOptions) -> Result<String, MeshError> {
    super::edit_impl::layout_svg(scene, nodes, channel, opts)
}
