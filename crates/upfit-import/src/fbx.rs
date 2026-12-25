//! Autodesk FBX -> Scene. Upfit's own reader (MIT, no dependency besides the zlib
//! inflater `miniz_oxide`, already in the workspace): binary FBX 7.x (32- and 64-bit record
//! headers, zlib-compressed arrays) and ASCII FBX 7.x.
//!
//! Read: the object graph (`Objects` + `Connections`), Model nodes with their full transform
//! (translation, pre-rotation, rotation with rotation order, post-rotation, rotation / scaling
//! pivots and offsets, scaling, geometric transform baked into the mesh), Geometry meshes
//! (n-gon polygons triangulated as fans, normals by polygon-vertex / by control point, direct
//! or index-to-direct, up to two UV sets, vertex colours, per-polygon materials, smoothing
//! groups used for normals when the file has none), Materials with diffuse / normal /
//! specular textures (embedded `Video` content or external files), and the file's
//! `GlobalSettings` (unit scale, up / front axes, handedness) which pre-fill the import options
//! ([`peek`], [`suggested_options`]).
//!
//! Skipped with a line in the import report: skins / clusters (meshes stay in bind pose),
//! blend shapes, animation stacks / curves, cameras, lights, NURBS / patches / lines.
//! Refused in plain words: FBX older than 7.0 (6.x), files that are not FBX, truncated /
//! corrupt files.

use crate::{Axis, ImportOptions, ImportReport, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use upfit_scene::Scene;

/// What [`peek`] finds in a file without building the scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct FbxInfo {
    /// FBX version number (7400 = 7.4, 7500 = 7.5, ...).
    pub version: u32,
    /// ASCII (true) or binary file.
    pub ascii: bool,
    /// Writing application (`Creator` / `OriginalApplicationName`).
    pub creator: String,
    /// Metres per file unit (`UnitScaleFactor` is centimetres per unit: 1.0 -> 0.01).
    pub unit_metres: f32,
    /// Up axis and front axis of the file (`UpAxis` / `FrontAxis` with signs).
    pub up: Option<Axis>,
    pub front: Option<Axis>,
    /// `CoordAxis` handedness: true when the file's frame is left-handed.
    pub left_handed: bool,
    pub models: usize,
    pub meshes: usize,
    pub materials: usize,
    pub textures: usize,
    pub skins: usize,
    pub animations: usize,
    pub cameras: usize,
    pub lights: usize,
    /// Import options pre-filled from the file (scale, up / forward, handedness).
    pub suggested: ImportOptions,
}

/// Cheap look at an FBX: version, global settings, object counts, suggested options.
pub fn peek(path: &Path) -> Result<FbxInfo> {
    crate::fbx_reader::peek(path)
}

/// Import options pre-filled from the file's global settings (None when unreadable).
pub fn suggested_options(path: &Path) -> Option<ImportOptions> {
    peek(path).ok().map(|i| i.suggested)
}

/// Import an FBX file (the generic options apply exactly as for OBJ / glTF; pass
/// [`suggested_options`] to use the file's own units and axes).
pub fn import(path: &Path, o: &ImportOptions) -> Result<(Scene, ImportReport)> {
    crate::fbx_reader::import(path, o)
}
