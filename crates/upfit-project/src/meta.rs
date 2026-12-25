//! Project-owned vehicle metadata: `vehicles.meta`, `carvariations.meta` and
//! `handling.meta` live in `Scene::props` under `upfit.meta.*` (see
//! `upfit_meta::template::PROP_FILES`) as the files' text. Every change is one
//! `SceneEdit::SetSceneProp` -> journaled `Op::SetSceneProp` (whole text: the files are a
//! few KB and not JSON), so metadata edits undo/redo, survive a crash (journal replay) and
//! save atomically with scene.json. The lighting editor's carcols data sits next to it
//! (`upfit.carcols.*`).
//!
//! The scene-level builders ([`init_edit`], [`set_edit`]) are what the app uses on its
//! document; [`Project::ensure_metadata`] / [`Project::set_metadata`] are the same on a
//! project directly.

use std::collections::BTreeMap;

use upfit_meta::template;
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

use crate::error::Result;
use crate::project::Project;

/// The project's metadata files (file name -> text).
pub fn metadata(scene: &Scene) -> BTreeMap<String, String> {
    template::from_props(&scene.props)
}

/// One undo step that creates the missing metadata files from the vanilla police template
/// renamed to `name` (None when everything exists).
pub fn init_edit(scene: &Scene, name: &str, siren_id: u32) -> Option<SceneEdit> {
    let set = template::police_set(name, siren_id);
    let edits: Vec<SceneEdit> = template::PROP_FILES
        .iter()
        .filter(|(_, k)| scene.prop(k).is_none())
        .map(|(f, k)| SceneEdit::SetSceneProp { key: k.to_string(), from: None, to: Some(set[*f].clone()) })
        .collect();
    match edits.len() {
        0 => None,
        1 => edits.into_iter().next(),
        _ => Some(SceneEdit::Batch { label: format!("Create metadata ({name})"), edits }),
    }
}

/// Replace metadata file `file` with `text` (None when unchanged / unknown file).
pub fn set_edit(scene: &Scene, file: &str, text: &str) -> Option<SceneEdit> {
    let key = template::prop_key(file)?;
    let cur = scene.prop(key);
    (cur != Some(text)).then(|| SceneEdit::SetSceneProp { key: key.to_string(), from: cur.map(str::to_string), to: Some(text.to_string()) })
}

/// Set a plain document setting (author/title/credits); empty removes it.
pub fn setting_edit(scene: &Scene, key: &str, value: &str) -> Option<SceneEdit> {
    let cur = scene.prop(key);
    let to = (!value.is_empty()).then(|| value.to_string());
    (cur.map(str::to_string) != to).then(|| SceneEdit::SetSceneProp { key: key.to_string(), from: cur.map(str::to_string), to })
}

/// Rename the model in every metadata file (one undo step).
pub fn rename_edit(scene: &Scene, new: &str) -> Option<SceneEdit> {
    let cur = metadata(scene);
    let next = template::rename(&cur, new);
    let edits: Vec<SceneEdit> = next.iter().filter_map(|(f, t)| set_edit(scene, f, t)).collect();
    (!edits.is_empty()).then(|| SceneEdit::Batch { label: format!("Rename model to {new}"), edits })
}

impl Project {
    /// Create missing metadata (journaled, one undo step). Returns true when anything was created.
    pub fn ensure_metadata(&mut self, name: &str, siren_id: u32) -> Result<bool> {
        match init_edit(self.scene(), name, siren_id) {
            Some(e) => self.execute_scene_edit(&e).map(|_| true),
            None => Ok(false),
        }
    }

    /// Replace one metadata file (journaled). Returns false when unchanged.
    pub fn set_metadata(&mut self, file: &str, text: &str) -> Result<bool> {
        match set_edit(self.scene(), file, text) {
            Some(e) => self.execute_scene_edit(&e).map(|_| true),
            None => Ok(false),
        }
    }

    pub fn metadata(&self) -> BTreeMap<String, String> {
        metadata(self.scene())
    }
}
