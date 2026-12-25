//! Keeping baked images in a project.
//!
//! A baked image is stored as a PNG in the project's image store
//! (`upfit_project::Project::put_image_blob`) and listed in the document property [`PROP`]
//! (JSON). Adding / removing an entry is ONE journaled `SetSceneProp` step, so undo restores the
//! previous document byte for byte, and the image is never part of the vehicle package (the
//! exporter does not read this property). Export the picture with [`crate::image::encode_png`] /
//! [`crate::image::encode_dds`] (CLI `upfit-cli bake ao --out x.png|x.dds`).

use crate::{AoOptions, RgbaImage};
use serde::{Deserialize, Serialize};
use upfit_project::Project;
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

/// Document property holding the baked image list.
pub const PROP: &str = "upfit.baked_images";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BakedKind {
    AmbientOcclusion,
    /// Diffuse x AO ("render to texture").
    DiffuseTimesAo,
}

/// One kept bake.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakedImage {
    pub id: u32,
    pub name: String,
    pub kind: BakedKind,
    /// Hash of the PNG in the project's image store.
    pub blob: String,
    pub width: u32,
    pub height: u32,
    /// Names of the baked nodes.
    pub nodes: Vec<String>,
    pub options: AoOptions,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BakedImages {
    pub next_id: u32,
    pub images: Vec<BakedImage>,
}

impl BakedImages {
    pub fn from_scene(scene: &Scene) -> Result<BakedImages, String> {
        match scene.prop(PROP) {
            None => Ok(BakedImages::default()),
            Some(t) => serde_json::from_str(t).map_err(|e| format!("baked image list unreadable: {e}")),
        }
    }
}

fn edit(scene: &Scene, list: &BakedImages, label: String) -> SceneEdit {
    let from = scene.prop(PROP).map(str::to_string);
    let to = Some(serde_json::to_string(list).expect("baked images serialise"));
    SceneEdit::Batch { label, edits: vec![SceneEdit::SetSceneProp { key: PROP.into(), from, to }] }
}

/// Write `image` (as PNG) into the project's image store and return the edit that lists it
/// (one undo step; apply it with `Project::execute_scene_edit`) plus the new entry's id.
pub fn keep_image(project: &mut Project, name: &str, kind: BakedKind, image: &RgbaImage, nodes: &[usize], options: &AoOptions) -> Result<(SceneEdit, u32), String> {
    let png = crate::image::encode_png(image)?;
    let blob = project.put_image_blob(&png).map_err(|e| e.to_string())?;
    let scene = project.scene();
    let mut list = BakedImages::from_scene(scene)?;
    let id = list.next_id.max(1);
    list.next_id = id + 1;
    let names = nodes.iter().filter_map(|&n| scene.nodes.get(n)).map(|n| n.name.clone()).collect();
    list.images.push(BakedImage { id, name: name.to_string(), kind, blob, width: image.width, height: image.height, nodes: names, options: options.clone() });
    Ok((edit(scene, &list, format!("Bake {name}")), id))
}

/// Remove entry `id` (one undo step; the PNG stays in the store).
pub fn remove_edit(scene: &Scene, id: u32) -> Result<SceneEdit, String> {
    let mut list = BakedImages::from_scene(scene)?;
    let pos = list.images.iter().position(|i| i.id == id).ok_or_else(|| format!("no baked image {id}"))?;
    let gone = list.images.remove(pos);
    Ok(edit(scene, &list, format!("Remove baked image {}", gone.name)))
}

/// Pixels of a kept bake.
pub fn load_image(project: &Project, entry: &BakedImage) -> Result<RgbaImage, String> {
    let bytes = project.image_blob(&entry.blob).map_err(|e| e.to_string())?;
    crate::image::decode(&bytes)
}
