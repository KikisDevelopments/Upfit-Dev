//! Kit edits. Each function returns ONE `SceneEdit` (undo step) or a plain-words refusal.

use std::collections::BTreeSet;

use upfit_meta::kits::{is_mod_bone_name, is_visible_mod_type, kit_name_for, KIT_ID_MAX};
use upfit_meta::carcols::CarcolsFile;
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;

use crate::naming;
use crate::{kits, mod_of, mod_parts, KitsData, LinkMod, ModKit, VisibleMod, NODE_PROP_MOD, PROP_KITS};

/// Node prop with the part root's offset from its attachment bone (scene units, scene axes;
/// `x y z`), written when a part is marked as a mod. Informational: export re-derives it.
pub const NODE_PROP_OFFSET: &str = "upfit.kit.offset";
/// Scene prop of the project's carvariations.meta text.
pub const PROP_CARVARIATIONS: &str = "upfit.meta.carvariations";

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum KitError {
    #[error("the project's kit data cannot be read: {0}")]
    BadData(String),
    #[error("there is no kit number {0}")]
    NoKit(usize),
    #[error("kit {0} has no entry number {1}")]
    NoEntry(usize, usize),
    #[error("kit id {0} is already used by another kit in this project: pick another id")]
    DuplicateId(u32),
    #[error("kit id {0} cannot be used: ids go from 1 to {max} (65535 means 'no kit' to the game)", max = KIT_ID_MAX)]
    BadId(u32),
    #[error("model name '{0}' is not usable: {1}")]
    BadName(String, String),
    #[error("model name '{0}' is already used by another mod in this project")]
    DuplicateModel(String),
    #[error("select at least one part to turn into a mod")]
    NoNodes,
    #[error("node {0} does not exist")]
    BadNode(usize),
    #[error("'{node}' is already part of mod '{model}': turn that back into a normal part first")]
    AlreadyMod { node: String, model: String },
    #[error("'{0}' is not a slot type a model can use (use one of VMT_SPOILER .. VMT_LIGHTBAR)")]
    BadType(String),
    #[error("bone '{0}': {1}")]
    BadBone(String, String),
    #[error("{0}")]
    Meta(String),
    #[error("nothing to change")]
    Unchanged,
}

fn prop_edit(scene: &Scene, data: &KitsData) -> Option<SceneEdit> {
    let cur = scene.prop(PROP_KITS).map(str::to_string);
    let to = if data.kits.is_empty() { None } else { Some(data.to_prop()) };
    (cur != to).then(|| SceneEdit::SetSceneProp { key: PROP_KITS.into(), from: cur, to })
}

fn node_prop_edit(scene: &Scene, node: usize, key: &str, to: Option<String>) -> Option<SceneEdit> {
    let cur = scene.nodes[node].props.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    (cur != to).then(|| SceneEdit::SetNodeProp { node, key: key.into(), from: cur, to })
}

/// Clear the kit props of a node with a byte-identical inverse: when they are the node's
/// LAST properties they are removed from the end backwards (undo re-appends them in their
/// original order); otherwise their values are set to "" (= not a mod), since removing a
/// property from the middle would re-add it at the end on undo.
fn clear_props(scene: &Scene, node: usize) -> Vec<SceneEdit> {
    let props = &scene.nodes[node].props;
    let keys = [NODE_PROP_MOD, NODE_PROP_OFFSET];
    let mut pos: Vec<usize> = props.iter().enumerate().filter(|(_, (k, _))| keys.contains(&k.as_str())).map(|(i, _)| i).collect();
    pos.sort_unstable();
    let tail = pos.iter().enumerate().all(|(j, &p)| p == props.len() - pos.len() + j);
    let mut out = vec![];
    if tail {
        for &p in pos.iter().rev() {
            out.push(SceneEdit::SetNodeProp { node, key: props[p].0.clone(), from: Some(props[p].1.clone()), to: None });
        }
    } else {
        for &p in &pos {
            if !props[p].1.is_empty() {
                out.push(SceneEdit::SetNodeProp { node, key: props[p].0.clone(), from: Some(props[p].1.clone()), to: Some(String::new()) });
            }
        }
    }
    out
}

fn batch(label: String, edits: Vec<SceneEdit>) -> Result<SceneEdit, KitError> {
    match edits.len() {
        0 => Err(KitError::Unchanged),
        _ => Ok(SceneEdit::Batch { label, edits }),
    }
}

fn commit(scene: &Scene, label: String, data: &KitsData, mut extra: Vec<SceneEdit>) -> Result<SceneEdit, KitError> {
    let mut edits: Vec<SceneEdit> = prop_edit(scene, data).into_iter().collect();
    edits.append(&mut extra);
    batch(label, edits)
}

fn check_id(data: &KitsData, id: u32, except: Option<usize>) -> Result<(), KitError> {
    if id == 0 || id > KIT_ID_MAX {
        return Err(KitError::BadId(id));
    }
    if data.kits.iter().enumerate().any(|(i, k)| k.id == id && Some(i) != except) {
        return Err(KitError::DuplicateId(id));
    }
    Ok(())
}

fn kit_mut(data: &mut KitsData, k: usize) -> Result<&mut ModKit, KitError> {
    data.kits.get_mut(k).ok_or(KitError::NoKit(k))
}

/// A new empty kit for `vehicle` named by Rockstar's convention `<id>_<vehicle>_modkit`.
pub fn new_kit(vehicle: &str, id: u32) -> ModKit {
    ModKit::new(&kit_name_for(id, vehicle), id)
}

/// Add a kit at the end.
pub fn add_kit(scene: &Scene, kit: ModKit) -> Result<SceneEdit, KitError> {
    let mut d = kits(scene)?;
    check_id(&d, kit.id, None)?;
    let label = format!("Add mod kit {}", kit.kit_name);
    d.kits.push(kit);
    commit(scene, label, &d, vec![])
}

/// Remove a kit; the parts of its mods become normal parts again (unless another kit lists
/// the same model name).
pub fn remove_kit(scene: &Scene, k: usize) -> Result<SceneEdit, KitError> {
    let mut d = kits(scene)?;
    if k >= d.kits.len() {
        return Err(KitError::NoKit(k));
    }
    let gone = d.kits.remove(k);
    let still: BTreeSet<String> = d.model_names().into_iter().map(|(_, m)| m).collect();
    let mut unflag = vec![];
    for m in gone.visible_mods.iter().map(|m| &m.model_name).chain(gone.link_mods.iter().map(|l| &l.model_name)) {
        if !still.contains(m) {
            unflag.extend(unflag_model(scene, m));
        }
    }
    commit(scene, format!("Remove mod kit {}", gone.kit_name), &d, unflag)
}

/// Move a kit to another position (the order kits are written in carcols / carvariations).
pub fn move_kit(scene: &Scene, from: usize, to: usize) -> Result<SceneEdit, KitError> {
    let mut d = kits(scene)?;
    if from >= d.kits.len() {
        return Err(KitError::NoKit(from));
    }
    if to >= d.kits.len() {
        return Err(KitError::NoKit(to));
    }
    let k = d.kits.remove(from);
    d.kits.insert(to, k);
    commit(scene, "Reorder mod kits".into(), &d, vec![])
}

/// Kit header fields.
#[derive(Debug, Clone, PartialEq)]
pub struct KitHeader {
    pub kit_name: String,
    pub id: u32,
    pub kit_type: String,
}

/// Change a kit's name / id / type. When the name followed the convention for the old id it
/// is NOT renamed automatically: pass the new name (see [`upfit_meta::kits::kit_name_for`]).
pub fn set_kit_header(scene: &Scene, k: usize, h: &KitHeader) -> Result<SceneEdit, KitError> {
    let mut d = kits(scene)?;
    check_id(&d, h.id, Some(k))?;
    if h.kit_name.trim().is_empty() {
        return Err(KitError::Meta("the kit needs a name (Rockstar uses <id>_<vehicle>_modkit)".into()));
    }
    if !upfit_meta::kits::KIT_TYPES.contains(&h.kit_type.as_str()) {
        return Err(KitError::Meta(format!("kit type '{}' is not one the game uses (MKT_STANDARD, MKT_SPORT, MKT_SUV, MKT_SPECIAL)", h.kit_type)));
    }
    let kit = kit_mut(&mut d, k)?;
    kit.kit_name = h.kit_name.clone();
    kit.id = h.id;
    kit.kit_type = h.kit_type.clone();
    commit(scene, format!("Edit mod kit {}", h.kit_name), &d, vec![])
}

/// Add an entry (no parts yet; use [`mark_as_mod`] to make one from scene parts).
pub fn add_entry(scene: &Scene, k: usize, entry: VisibleMod, at: Option<usize>) -> Result<SceneEdit, KitError> {
    let mut d = kits(scene)?;
    check_entry(&d, &entry, None)?;
    let kit = kit_mut(&mut d, k)?;
    let at = at.unwrap_or(kit.visible_mods.len()).min(kit.visible_mods.len());
    let label = format!("Add mod {}", entry.model_name);
    kit.visible_mods.insert(at, entry);
    commit(scene, label, &d, vec![])
}

fn check_entry(d: &KitsData, e: &VisibleMod, except: Option<(usize, usize)>) -> Result<(), KitError> {
    naming::check_model_name(&e.model_name).map_err(|why| KitError::BadName(e.model_name.clone(), why))?;
    if !is_visible_mod_type(&e.mod_type) {
        return Err(KitError::BadType(e.mod_type.clone()));
    }
    for (ki, kit) in d.kits.iter().enumerate() {
        for (ei, m) in kit.visible_mods.iter().enumerate() {
            if Some((ki, ei)) != except && m.model_name.eq_ignore_ascii_case(&e.model_name) {
                return Err(KitError::DuplicateModel(e.model_name.clone()));
            }
        }
    }
    Ok(())
}

/// Remove an entry. `keep_parts` = leave its parts flagged (they stay out of the base car);
/// otherwise they become normal parts again in the same undo step.
pub fn remove_entry(scene: &Scene, k: usize, e: usize, keep_parts: bool) -> Result<SceneEdit, KitError> {
    let mut d = kits(scene)?;
    let kit = kit_mut(&mut d, k)?;
    if e >= kit.visible_mods.len() {
        return Err(KitError::NoEntry(k, e));
    }
    let gone = kit.visible_mods.remove(e);
    // link mods only this entry used go too
    let used: BTreeSet<String> = kit.visible_mods.iter().flat_map(|m| m.linked_models.iter().cloned()).collect();
    let dropped_links: Vec<String> = gone.linked_models.iter().filter(|l| !used.contains(*l)).cloned().collect();
    kit.link_mods.retain(|l| !dropped_links.contains(&l.model_name));
    let mut extra = vec![];
    if !keep_parts {
        extra.extend(unflag_model(scene, &gone.model_name));
        for l in &dropped_links {
            extra.extend(unflag_model(scene, l));
        }
    }
    commit(scene, format!("Remove mod {}", gone.model_name), &d, extra)
}

/// Move an entry inside its kit. NOTE: within one slot type the order IS the mod index the
/// game uses (`SET_VEHICLE_MOD(veh, type, index)`).
pub fn move_entry(scene: &Scene, k: usize, from: usize, to: usize) -> Result<SceneEdit, KitError> {
    let mut d = kits(scene)?;
    let kit = kit_mut(&mut d, k)?;
    let n = kit.visible_mods.len();
    if from >= n {
        return Err(KitError::NoEntry(k, from));
    }
    if to >= n {
        return Err(KitError::NoEntry(k, to));
    }
    let m = kit.visible_mods.remove(from);
    kit.visible_mods.insert(to, m);
    commit(scene, "Reorder mods".into(), &d, vec![])
}

/// Replace an entry's fields. A changed `model_name` re-labels its parts (and links) in the same step.
pub fn set_entry(scene: &Scene, k: usize, e: usize, entry: VisibleMod) -> Result<SceneEdit, KitError> {
    let mut d = kits(scene)?;
    check_entry(&d, &entry, Some((k, e)))?;
    for b in entry.turn_off_bones.iter().chain(std::iter::once(&entry.bone)) {
        if !is_mod_bone_name(b) {
            return Err(KitError::BadBone(b.clone(), "the game does not know this bone name for mods".into()));
        }
    }
    let kit = kit_mut(&mut d, k)?;
    let cur = kit.visible_mods.get(e).cloned().ok_or(KitError::NoEntry(k, e))?;
    let mut extra = vec![];
    if cur.model_name != entry.model_name {
        for (_, roots) in mod_parts(scene).iter().filter(|(m, _)| **m == cur.model_name) {
            for &r in roots {
                extra.extend(node_prop_edit(scene, r, NODE_PROP_MOD, Some(entry.model_name.clone())));
            }
        }
    }
    let label = format!("Edit mod {}", entry.model_name);
    kit.visible_mods[e] = entry;
    commit(scene, label, &d, extra)
}

/// Replace a kit's link mods list (models attached with a visible mod that lists them).
pub fn set_link_mods(scene: &Scene, k: usize, links: Vec<LinkMod>) -> Result<SceneEdit, KitError> {
    let mut d = kits(scene)?;
    for l in &links {
        naming::check_model_name(&l.model_name).map_err(|why| KitError::BadName(l.model_name.clone(), why))?;
    }
    kit_mut(&mut d, k)?.link_mods = links;
    commit(scene, "Edit linked models".into(), &d, vec![])
}

/// What [`mark_as_mod`] turns into a mod entry.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MarkRequest {
    /// Kit to add the entry to.
    pub kit: usize,
    /// Selected scene nodes; each becomes (the root of) a part of the mod. A node inside
    /// another selected node's subtree is folded into it.
    pub nodes: Vec<usize>,
    /// Vehicle model name (prefix of the generated model name).
    pub vehicle: String,
    /// `VMT_*` slot.
    pub mod_type: String,
    /// Attachment bone (a vehicle bone the game's mod-bone list knows, e.g. `chassis`).
    pub bone: String,
    /// `collisionBone`; None = same as `bone`.
    pub collision_bone: Option<String>,
    /// Game-text label shown in the mod shop (`modShopLabel`).
    pub label: String,
    /// Explicit model name; None = next free `<vehicle>_<slot><n>` ([`naming::suggest_model_name`]).
    pub model_name: Option<String>,
    /// Short slot word used for the generated name (`lbar`, `pbar`): None = from the type.
    pub slot_word: Option<String>,
    /// Stock bones hidden while this mod is fitted.
    pub turn_off_bones: Vec<String>,
    /// Scene nodes to export as linked models of this entry (each its own model + linkMods row).
    pub linked: Vec<usize>,
}

/// Bone names present in the (non-mod part of the) scene, as the exporter names them.
pub fn scene_bone_names(scene: &Scene) -> BTreeSet<String> {
    (0..scene.nodes.len()).filter(|&i| mod_of(scene, i).is_none()).map(|i| upfit_export::rig::bone_name(&scene.nodes[i])).collect()
}

fn fold_nodes(scene: &Scene, nodes: &[usize]) -> Result<Vec<usize>, KitError> {
    let set: BTreeSet<usize> = nodes.iter().copied().collect();
    let mut out = vec![];
    for &n in &set {
        if n >= scene.nodes.len() {
            return Err(KitError::BadNode(n));
        }
        let mut p = scene.nodes[n].parent;
        let mut inside = false;
        while let Some(q) = p {
            if set.contains(&q) {
                inside = true;
                break;
            }
            p = scene.nodes[q].parent;
        }
        if !inside {
            out.push(n);
        }
    }
    Ok(out)
}

fn bone_node(scene: &Scene, bone: &str) -> Option<usize> {
    (0..scene.nodes.len()).find(|&i| mod_of(scene, i).is_none() && upfit_export::rig::bone_name(&scene.nodes[i]) == bone)
}

fn offset_text(scene: &Scene, node: usize, bone: Option<usize>) -> String {
    let p = scene.world_transform(node).w_axis.truncate();
    let b = bone.map(|b| scene.world_transform(b).w_axis.truncate()).unwrap_or(glam::Vec3::ZERO);
    let d = p - b;
    format!("{} {} {}", fmt(d.x), fmt(d.y), fmt(d.z))
}

fn fmt(v: f32) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    if s == "-0" { "0".into() } else { s }
}

/// Turn selected scene parts into a new mod entry of a kit (one undo step): validates and
/// picks the model name, records the attachment bone and each part's offset from it, flags
/// the parts so the base car export leaves them out and the mod export writes them.
/// Returns the edit and the model name used.
pub fn mark_as_mod(scene: &Scene, r: &MarkRequest) -> Result<(SceneEdit, String), KitError> {
    let mut d = kits(scene)?;
    if r.kit >= d.kits.len() {
        return Err(KitError::NoKit(r.kit));
    }
    let nodes = fold_nodes(scene, &r.nodes)?;
    if nodes.is_empty() {
        return Err(KitError::NoNodes);
    }
    let linked = fold_nodes(scene, &r.linked)?;
    for &n in nodes.iter().chain(linked.iter()) {
        if let Some(m) = mod_of(scene, n) {
            return Err(KitError::AlreadyMod { node: scene.nodes[n].name.clone(), model: m.to_string() });
        }
    }
    if let Some(&n) = linked.iter().find(|n| nodes.contains(n)) {
        return Err(KitError::Meta(format!("'{}' is selected both as the mod and as a linked model", scene.nodes[n].name)));
    }
    if !is_visible_mod_type(&r.mod_type) {
        return Err(KitError::BadType(r.mod_type.clone()));
    }
    let bones = scene_bone_names(scene);
    let check_bone = |b: &str, what: &str| -> Result<(), KitError> {
        if !is_mod_bone_name(b) {
            return Err(KitError::BadBone(b.into(), format!("{what}: the game does not know this bone name for mods (use chassis, bumper_f, misc_a.., mod_col_1.. etc.)")));
        }
        if !bones.contains(b) {
            return Err(KitError::BadBone(b.into(), format!("{what}: the car has no bone with this name (add it in the Rig tab or pick another)")));
        }
        Ok(())
    };
    check_bone(&r.bone, "attachment bone")?;
    let cb = r.collision_bone.clone().unwrap_or_else(|| r.bone.clone());
    if cb != r.bone {
        check_bone(&cb, "collision bone")?;
    }
    for b in &r.turn_off_bones {
        check_bone(b, "turn-off bone")?;
    }
    let taken: BTreeSet<String> = d.model_names().into_iter().map(|(_, m)| m.to_ascii_lowercase()).chain(scene.nodes.iter().map(|n| n.name.to_ascii_lowercase())).collect();
    let word = r.slot_word.clone().unwrap_or_else(|| naming::slot_word(&r.mod_type).to_string());
    let model = match &r.model_name {
        Some(m) => m.clone(),
        None => naming::suggest_model_name(&r.vehicle, &word, &taken),
    };
    naming::check_model_name(&model).map_err(|why| KitError::BadName(model.clone(), why))?;
    if d.model_names().iter().any(|(_, m)| m.eq_ignore_ascii_case(&model)) {
        return Err(KitError::DuplicateModel(model));
    }
    let mut vm = VisibleMod::new(&model, &r.mod_type, &r.bone);
    vm.collision_bone = cb;
    vm.mod_shop_label = r.label.clone();
    vm.turn_off_bones = r.turn_off_bones.clone();
    let bn = bone_node(scene, &r.bone);
    let mut extra = vec![];
    for &n in &nodes {
        extra.extend(node_prop_edit(scene, n, NODE_PROP_MOD, Some(model.clone())));
        extra.extend(node_prop_edit(scene, n, NODE_PROP_OFFSET, Some(offset_text(scene, n, bn))));
    }
    let mut taken2 = taken.clone();
    taken2.insert(model.to_ascii_lowercase());
    for &n in &linked {
        let lname = naming::suggest_model_name(&model, "l", &taken2);
        naming::check_model_name(&lname).map_err(|why| KitError::BadName(lname.clone(), why))?;
        taken2.insert(lname.clone());
        vm.linked_models.push(lname.clone());
        d.kits[r.kit].link_mods.push(LinkMod { model_name: lname.clone(), bone: r.bone.clone(), turn_off_extra: false, extra: vec![] });
        extra.extend(node_prop_edit(scene, n, NODE_PROP_MOD, Some(lname)));
        extra.extend(node_prop_edit(scene, n, NODE_PROP_OFFSET, Some(offset_text(scene, n, bn))));
    }
    d.kits[r.kit].visible_mods.push(vm);
    let e = commit(scene, format!("Make mod {model}"), &d, extra)?;
    Ok((e, model))
}

fn unflag_model(scene: &Scene, model: &str) -> Vec<SceneEdit> {
    let mut v = vec![];
    if let Some(roots) = mod_parts(scene).get(model) {
        for &r in roots {
            v.extend(clear_props(scene, r));
        }
    }
    v
}

/// Several [`mark_as_mod`] requests as ONE undo step (the wizard's "Make several"). Each
/// request sees the result of the previous ones (names stay unique). Returns the model names.
pub fn mark_many(scene: &Scene, reqs: &[MarkRequest]) -> Result<(SceneEdit, Vec<String>), KitError> {
    let mut work = scene.clone_without_textures();
    let mut edits = vec![];
    let mut names = vec![];
    for r in reqs {
        let (e, m) = mark_as_mod(&work, r)?;
        e.apply(&mut work).map_err(|x| KitError::Meta(x.to_string()))?;
        edits.push(e);
        names.push(m);
    }
    let e = batch(format!("Make {} mods", names.len()), edits)?;
    Ok((e, names))
}

/// Assign scene parts to an EXISTING entry or link model (e.g. after importing a kit whose
/// model names matched nothing): flags `nodes` with `model`. One undo step.
pub fn assign_parts(scene: &Scene, model: &str, nodes: &[usize]) -> Result<SceneEdit, KitError> {
    let d = kits(scene)?;
    let bone = d
        .kits
        .iter()
        .find_map(|k| k.visible_mods.iter().find(|m| m.model_name == model).map(|m| m.bone.clone()).or_else(|| k.link_mods.iter().find(|l| l.model_name == model).map(|l| l.bone.clone())))
        .ok_or_else(|| KitError::Meta(format!("no kit lists a mod called '{model}'")))?;
    let nodes = fold_nodes(scene, nodes)?;
    if nodes.is_empty() {
        return Err(KitError::NoNodes);
    }
    let bn = bone_node(scene, &bone);
    let mut edits = vec![];
    for &n in &nodes {
        if let Some(m) = mod_of(scene, n) {
            return Err(KitError::AlreadyMod { node: scene.nodes[n].name.clone(), model: m.to_string() });
        }
        edits.extend(node_prop_edit(scene, n, NODE_PROP_MOD, Some(model.to_string())));
        edits.extend(node_prop_edit(scene, n, NODE_PROP_OFFSET, Some(offset_text(scene, n, bn))));
    }
    batch(format!("Use parts for {model}"), edits)
}

/// [`naming::check_model_name`] plus uniqueness in this project (`except` = the entry's own
/// current name when renaming). `None` = fine.
pub fn check_model_name_in(scene: &Scene, name: &str, except: Option<&str>) -> Option<String> {
    if let Err(why) = naming::check_model_name(name) {
        return Some(why);
    }
    let d = kits(scene).ok()?;
    if d.model_names().iter().any(|(_, m)| m.eq_ignore_ascii_case(name) && Some(m.as_str()) != except) {
        return Some("another mod in this project already uses this name".into());
    }
    None
}

/// Suggested model name for a new entry of `mod_type` (or a template's `slot_word`).
pub fn suggest_name(scene: &Scene, vehicle: &str, word: &str) -> String {
    let d = kits(scene).unwrap_or_default();
    let taken: BTreeSet<String> = d.model_names().into_iter().map(|(_, m)| m.to_ascii_lowercase()).chain(scene.nodes.iter().map(|n| n.name.to_ascii_lowercase())).collect();
    naming::suggest_model_name(vehicle, word, &taken)
}

/// Turn parts back into normal parts (one undo step). Each node must be the flagged root of
/// a mod part. An entry left without parts is removed from its kit (and its link mods with it);
/// a link model left without parts is removed from `linkMods` / `linkedModels`.
pub fn unmark(scene: &Scene, nodes: &[usize]) -> Result<SceneEdit, KitError> {
    let mut d = kits(scene)?;
    let mut extra = vec![];
    let mut touched = BTreeSet::new();
    for &n in nodes {
        let nd = scene.nodes.get(n).ok_or(KitError::BadNode(n))?;
        let Some((_, m)) = nd.props.iter().find(|(k, v)| k == NODE_PROP_MOD && !v.is_empty()) else {
            return Err(KitError::Meta(format!("'{}' is not the top part of a mod", nd.name)));
        };
        touched.insert(m.clone());
        extra.extend(clear_props(scene, n));
    }
    let parts = mod_parts(scene);
    let unflagged: BTreeSet<usize> = nodes.iter().copied().collect();
    let empty: Vec<String> = touched.into_iter().filter(|m| parts.get(m).map(|r| r.iter().all(|x| unflagged.contains(x))).unwrap_or(true)).collect();
    for kit in &mut d.kits {
        kit.visible_mods.retain(|m| !empty.contains(&m.model_name));
        for m in &mut kit.visible_mods {
            m.linked_models.retain(|l| !empty.contains(l));
        }
        let used: BTreeSet<String> = kit.visible_mods.iter().flat_map(|m| m.linked_models.iter().cloned()).collect();
        let removed_entries: Vec<String> = kit.link_mods.iter().map(|l| l.model_name.clone()).filter(|l| empty.contains(l) || !used.contains(l)).collect();
        // unflag link parts whose owner entry went away
        for l in &removed_entries {
            if !empty.contains(l) {
                extra.extend(unflag_model(scene, l));
            }
        }
        kit.link_mods.retain(|l| !removed_entries.contains(&l.model_name));
    }
    commit(scene, "Back to normal part".into(), &d, extra)
}

/// Import kits from a carcols file text (all, or only `ids`). Kits keep their source text
/// (lossless re-export). Refuses ids already in the project.
pub fn import_carcols(scene: &Scene, carcols: &str, ids: Option<&[u32]>) -> Result<SceneEdit, KitError> {
    let f = CarcolsFile::parse(carcols).map_err(|e| KitError::Meta(e.to_string()))?;
    let found = f.kits().map_err(|e| KitError::Meta(e.to_string()))?;
    let mut d = kits(scene)?;
    let mut n = 0;
    for k in found {
        if ids.map(|l| l.contains(&k.id)).unwrap_or(true) {
            if d.kits.iter().any(|x| x.id == k.id) {
                return Err(KitError::DuplicateId(k.id));
            }
            d.kits.push(k);
            n += 1;
        }
    }
    if n == 0 {
        return Err(KitError::Meta("the file has no kits to import (or none with the chosen ids)".into()));
    }
    commit(scene, format!("Import {n} mod kit(s)"), &d, vec![])
}

/// carvariations.meta text with every project kit name listed in `model`'s `<kits>` (project
/// kits first, in order, then the entries already there). None when there is no such item or
/// nothing changes.
pub fn link_carvariations(carvariations: &str, model: &str, data: &KitsData) -> Result<Option<String>, KitError> {
    let names: Vec<String> = data.kits.iter().map(|k| k.kit_name.clone()).collect();
    upfit_meta::kits::link_kits(carvariations, model, &names).map_err(|e| KitError::Meta(e.to_string()))
}

/// One undo step that writes the kit links into the project's own carvariations.meta
/// (scene prop `upfit.meta.carvariations`). The package build also links them, so this is
/// for users who want the Meta tab to show it.
pub fn link_edit(scene: &Scene, model: &str) -> Result<SceneEdit, KitError> {
    let d = kits(scene)?;
    let Some(cur) = scene.prop(PROP_CARVARIATIONS) else {
        return Err(KitError::Meta("the project has no carvariations.meta yet (create the metadata in the Meta tab first)".into()));
    };
    match link_carvariations(cur, model, &d)? {
        Some(t) => Ok(SceneEdit::SetSceneProp { key: PROP_CARVARIATIONS.into(), from: Some(cur.to_string()), to: Some(t) }),
        None => Err(KitError::Unchanged),
    }
}
