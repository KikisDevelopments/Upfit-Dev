//! Baking for Upfit, UI-free.
//!
//! * [`bake_ao_texture`]: CPU ray-traced ambient occlusion of the selected parts into a texture
//!   laid out by one of their UV channels (BVH, multi-threaded, deterministic for a fixed seed,
//!   edge dilation, overlapping UVs detected and refused unless allowed).
//! * [`bake_ao_vertex`]: the same AO into vertex colours, only into a channel that is safe for
//!   the part's shader ([`safe_vertex_colour_channel`]: Colour0 red = AO on generic vehicle
//!   shaders); refused with the reason otherwise. Returns ONE undoable `SceneEdit`.
//! * [`render_to_texture`]: the part's diffuse texture multiplied by AO, through the same
//!   rasteriser (a new texture, nothing in the scene changes).
//! * [`texel`]: single texels of a DDS file and the average texture colour under a part's faces.
//! * [`store`]: keep a baked image in the project (image blob + the document list
//!   [`store::PROP`], one undo step, never exported) and [`image`]: PNG / DDS writers and a
//!   PNG / JPEG / DDS reader (reference images use it too).
//!
//! Every bake takes a [`Progress`] (stage text + fraction, cancel flag) and works on the scene
//! by shared reference: preview the result first, keep it with the returned edit.
#![forbid(unsafe_code)]

pub mod ao;
pub mod bvh;
pub mod image;
pub mod raster;
pub mod store;
pub mod texel;
pub mod vertex;

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

pub use image::RgbaImage;
pub use vertex::{safe_vertex_colour_channel, safe_vertices, VertexChannel};

/// Which other parts block AO rays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Occluders {
    /// Only the parts being baked.
    Selection,
    /// Every visible part of the car at L0 (default).
    #[default]
    WholeCar,
    /// Whole car without glass (`vehicle_vehglass*` materials, `[COL]`): the cabin is not
    /// darkened by its own windows.
    WholeCarWithoutGlass,
}

/// Options of an AO bake. Build with `..Default::default()`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AoOptions {
    /// Texture width = height in pixels (texture bakes; 16..=8192).
    pub resolution: u32,
    /// UV channel the texture is laid out by (texture bakes).
    pub uv_channel: usize,
    /// Rays per texel / vertex (1..=4096).
    pub samples: u32,
    /// Rays longer than this (metres) count as open sky.
    pub max_distance: f32,
    /// Ray start offset along the normal (metres), against self-hits.
    pub bias: f32,
    /// Edge dilation in pixels around every UV island (texture bakes).
    pub padding: u32,
    pub occluders: Occluders,
    /// Sample pattern seed: same seed + same input = byte-identical output.
    pub seed: u64,
    /// Worker threads (0 = all cores). The result does not depend on it.
    pub threads: usize,
    /// Value written for a fully occluded texel / vertex (0..=255; 255 = no darkening).
    pub darkest: u8,
    /// Bake texture bakes even when UVs of the baked parts overlap (texels shared by several
    /// faces get the average). Off = overlaps are reported as an error.
    pub allow_overlap: bool,
}

impl Default for AoOptions {
    fn default() -> Self {
        AoOptions {
            resolution: 1024,
            uv_channel: 0,
            samples: 64,
            max_distance: 0.5,
            bias: 0.002,
            padding: 4,
            occluders: Occluders::WholeCar,
            seed: 1,
            threads: 0,
            darkest: 0,
            allow_overlap: false,
        }
    }
}

/// Progress callback + cancel flag (call from a worker thread).
pub struct Progress<'a> {
    /// (stage text, fraction 0..1)
    pub report: &'a (dyn Fn(&str, f32) + Sync),
    pub cancel: Option<&'a AtomicBool>,
}

impl Progress<'_> {
    /// No reporting, no cancel.
    pub fn none() -> Progress<'static> {
        static NOOP: fn(&str, f32) = |_, _| {};
        Progress { report: &NOOP, cancel: None }
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::Relaxed))
    }
    /// Report a stage; `Err(Cancelled)` when the cancel flag is set.
    pub fn step(&self, stage: &str, fraction: f32) -> Result<(), BakeError> {
        (self.report)(stage, fraction.clamp(0.0, 1.0));
        if self.cancelled() {
            return Err(BakeError::Cancelled);
        }
        Ok(())
    }
}

/// Faces of one part whose UVs land on the same texels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UvOverlap {
    pub node: usize,
    pub name: String,
    /// Texels covered by more than one face.
    pub texels: usize,
    /// Up to 8 example (face, face) pairs (triangle indices of the node's mesh; faces of
    /// another baked node are reported on that node).
    pub examples: Vec<(u32, u32)>,
    /// Overlaps with OTHER baked nodes (their names).
    pub with: Vec<String>,
}

/// Timings and sizes of a bake.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BakeStats {
    pub targets: usize,
    pub occluder_triangles: usize,
    /// Texels or vertices that were traced.
    pub points: usize,
    pub rays: u64,
    pub threads: usize,
    pub ms_bvh: f64,
    pub ms_trace: f64,
    pub ms_total: f64,
}

/// Result of [`bake_ao_texture`] / [`render_to_texture`].
#[derive(Debug, Clone)]
pub struct TextureBake {
    /// The baked image (RGBA8; AO bakes are grey with alpha 255).
    pub image: RgbaImage,
    /// Texels covered by a face before dilation (row-major, `width * height`).
    pub covered: Vec<bool>,
    /// Overlaps found (empty unless [`AoOptions::allow_overlap`] let them through).
    pub overlaps: Vec<UvOverlap>,
    pub stats: BakeStats,
    pub notes: Vec<String>,
}

/// Result of [`bake_ao_vertex`].
#[derive(Debug, Clone)]
pub struct VertexBake {
    /// (node, channel written, value per vertex 0..=255) for preview.
    pub per_node: Vec<(usize, VertexChannel, Vec<u8>)>,
    /// ONE undo step writing the values (journal it with `Project::execute_scene_edit`).
    pub edit: SceneEdit,
    pub stats: BakeStats,
    pub notes: Vec<String>,
}

/// Why a bake did not run.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum BakeError {
    #[error("nothing to bake: select parts with geometry")]
    NoTargets,
    #[error("{name} has no UV channel {channel}")]
    NoUv { node: usize, name: String, channel: usize },
    #[error("UVs overlap on {}: the bake would mix several surfaces into the same texels (allow overlaps to bake anyway)", .0.iter().map(|o| o.name.as_str()).collect::<Vec<_>>().join(", "))]
    OverlappingUvs(Vec<UvOverlap>),
    #[error("{name} shares its geometry with {} other part(s): make it unique first", users - 1)]
    SharedMesh { node: usize, name: String, users: usize },
    #[error("{name}: no safe vertex colour channel for AO: {reason}")]
    UnsafeChannel { node: usize, name: String, reason: String },
    #[error("bake cancelled")]
    Cancelled,
    #[error("{0}")]
    Invalid(String),
}

/// Bake AO of `nodes` (mesh nodes; compound parts bake their L0 slots) into a texture laid out
/// by `opts.uv_channel`. Nothing in the scene changes; keep the image with
/// [`store::keep_image`].
pub fn bake_ao_texture(scene: &Scene, nodes: &[usize], opts: &AoOptions, progress: &Progress) -> Result<TextureBake, BakeError> {
    ao::bake_texture(scene, nodes, opts, progress, None)
}

/// Bake AO of `nodes` into each one's safe vertex colour channel ([`safe_vertex_colour_channel`]).
/// Refused (nothing baked) when any target has no safe channel or shares its mesh.
pub fn bake_ao_vertex(scene: &Scene, nodes: &[usize], opts: &AoOptions, progress: &Progress) -> Result<VertexBake, BakeError> {
    ao::bake_vertex(scene, nodes, opts, progress)
}

/// "Render to texture": `node`'s diffuse texture multiplied by AO, laid out by
/// `opts.uv_channel`, at `opts.resolution`. The diffuse is sampled with the part's own UV
/// channel 0 (where GTA vehicle shaders read the diffuse); texels without a diffuse source are
/// mid grey x AO.
pub fn render_to_texture(scene: &Scene, nodes: &[usize], opts: &AoOptions, progress: &Progress) -> Result<TextureBake, BakeError> {
    ao::bake_texture(scene, nodes, opts, progress, Some(ao::Diffuse))
}
