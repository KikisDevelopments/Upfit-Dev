//! Mod kit builder core.
//!
//! Project data: the kits are a [`KitsData`] (carcols `<Kits>` items, `upfit_meta::kits`)
//! stored as JSON in scene prop [`PROP_KITS`]; the scene parts that make up a mod are the
//! subtrees whose root carries node prop [`NODE_PROP_MOD`] = the mod's `modelName`. Every
//! edit here is ONE `SceneEdit` (a `Batch` of `SetSceneProp` + `SetNodeProp`), so it is one
//! undo step in the app's History and one journaled `Op` through
//! `Project::execute_scene_edit` (byte-identical after undo / redo / replay / reopen: the
//! whole prop text is swapped).
//!
//! Modules: [`edit`] (kit / entry edits, mark parts as mods, import from carcols),
//! [`naming`] (model-name rules), [`preview`] (mod-shop visibility), [`validate`]
//! (preflight findings), [`scan`] (kit / siren ids used in a folder, free id), [`templates`]
//! (police equipment slots).

pub mod checks;
pub mod edit;
pub mod info;
pub mod naming;
pub mod preview;
pub mod scan;
pub mod templates;
pub mod validate;

pub use edit::{KitError, MarkRequest};
pub use preview::{preview_visibility, ModChoice, PreviewState};
pub use scan::{free_id, scan_ids, IdScan, UsedId};
pub use templates::{templates, KitTemplate};
pub use upfit_meta::kits::{KitsData, LinkMod, ModKit, StatMod, VisibleMod, NODE_PROP_MOD, PROP_KITS};
pub use validate::{validate, Finding, Severity, ValidateContext};

use upfit_scene::Scene;

/// The project's kits (empty when the prop is absent; an unreadable prop is an error).
pub fn kits(scene: &Scene) -> Result<KitsData, KitError> {
    KitsData::from_prop(scene.prop(PROP_KITS)).map_err(KitError::BadData)
}

/// The mod model a node belongs to: its own [`NODE_PROP_MOD`] or the nearest ancestor's.
pub fn mod_of(scene: &Scene, node: usize) -> Option<&str> {
    let mut i = Some(node);
    while let Some(n) = i {
        let nd = scene.nodes.get(n)?;
        if let Some((_, v)) = nd.props.iter().find(|(k, v)| k == NODE_PROP_MOD && !v.is_empty()) {
            return Some(v.as_str());
        }
        i = nd.parent;
    }
    None
}

/// Roots of mod part subtrees per model name (scene order).
pub fn mod_parts(scene: &Scene) -> std::collections::BTreeMap<String, Vec<usize>> {
    let mut m: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    for (i, n) in scene.nodes.iter().enumerate() {
        if let Some((_, v)) = n.props.iter().find(|(k, v)| k == NODE_PROP_MOD && !v.is_empty()) {
            m.entry(v.clone()).or_default().push(i);
        }
    }
    m
}

/// Every node in a flagged subtree (scene order) - what the base car export leaves out.
pub fn mod_nodes(scene: &Scene) -> Vec<usize> {
    (0..scene.nodes.len()).filter(|&i| mod_of(scene, i).is_some()).collect()
}
