//! Mod-shop style preview: which scene nodes are visible for a kit and a
//! choice per slot.
//!
//! Rules (game behaviour as documented by the data, UNVERIFIED in game where noted):
//! * stock car: every mod part subtree is hidden (they are separate models in game);
//! * a chosen entry shows its own parts and the parts of every model in its `linkedModels`;
//! * every bone in a chosen entry's `turnOffBones` is hidden with everything under it
//!   (stock geometry of that bone; mod parts that are fitted stay visible);
//! * one entry per slot type (the game's `SET_VEHICLE_MOD(veh, type, index)` model): the
//!   index counts entries of that type in kit order.
//!
//! `turnOffExtra` is not modelled (its exact effect is UNVERIFIED).

use std::collections::{BTreeMap, BTreeSet};

use upfit_scene::Scene;

use crate::{mod_of, ModKit};

/// Chosen entry per slot type: `VMT_*` -> index among that type's entries (0-based, kit
/// order). A type that is absent = stock.
pub type ModChoice = BTreeMap<String, usize>;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PreviewState {
    /// Per scene node: drawn or not.
    pub visible: Vec<bool>,
    /// Model names fitted (chosen entries + their linked models).
    pub fitted: Vec<String>,
    /// Stock bones hidden by the fitted mods.
    pub hidden_bones: Vec<String>,
    /// Choices that point past the entries of their type (ignored).
    pub ignored: Vec<String>,
}

impl PreviewState {
    /// Indices of hidden nodes.
    pub fn hidden(&self) -> Vec<usize> {
        self.visible.iter().enumerate().filter(|(_, v)| !**v).map(|(i, _)| i).collect()
    }
}

/// Visibility for the plain stock car (no mod fitted).
pub fn preview_stock(scene: &Scene, kit: &ModKit) -> PreviewState {
    preview_visibility(scene, kit, &ModChoice::new())
}

/// Every node visible (the editing view: mod parts and stock parts together).
pub fn preview_all(scene: &Scene) -> PreviewState {
    PreviewState { visible: vec![true; scene.nodes.len()], ..Default::default() }
}

/// Visibility of every scene node for `kit` with `choice` fitted.
pub fn preview_visibility(scene: &Scene, kit: &ModKit, choice: &ModChoice) -> PreviewState {
    let mut st = PreviewState::default();
    let mut fitted: BTreeSet<String> = BTreeSet::new();
    let mut off: BTreeSet<String> = BTreeSet::new();
    for (t, &ix) in choice {
        let of_type = kit.entries_of_type(t);
        match of_type.get(ix) {
            Some(&e) => {
                let m = &kit.visible_mods[e];
                fitted.insert(m.model_name.clone());
                fitted.extend(m.linked_models.iter().cloned());
                off.extend(m.turn_off_bones.iter().map(|b| b.to_ascii_lowercase()));
            }
            None => st.ignored.push(format!("{t} #{ix}")),
        }
    }
    let n = scene.nodes.len();
    let mut vis = vec![true; n];
    // turn-off bones: hide the stock node and its subtree
    let mut hide_root = vec![false; n];
    for i in 0..n {
        if mod_of(scene, i).is_none() && off.contains(&upfit_export::rig::bone_name(&scene.nodes[i])) {
            hide_root[i] = true;
        }
    }
    for i in 0..n {
        let mut p = Some(i);
        while let Some(q) = p {
            if hide_root[q] {
                vis[i] = false;
                break;
            }
            p = scene.nodes[q].parent;
        }
        if let Some(m) = mod_of(scene, i) {
            vis[i] = fitted.contains(m);
        }
    }
    st.visible = vis;
    st.fitted = fitted.into_iter().collect();
    st.hidden_bones = off.into_iter().collect();
    st
}
