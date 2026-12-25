//! Mod kit parts in the export.
//!
//! A scene node carrying `upfit.kit.mod = <model>` ([`NODE_PROP_MOD`]) is the root of a mod
//! part subtree. The car's own export leaves such subtrees out ([`crate::rig`] skips them);
//! [`export_mod_part`] writes each model as `<model>.yft`, placed relative to the vehicle
//! bone the kit attaches it to (vanilla mod files hold their geometry in the attachment
//! bone's space: VERIFIED on the 17 base-game `sultan_mods.rpf` files, e.g. bonnets extend
//! forward from the bonnet hinge, centred on x).
//!
//! File shape (VERIFIED, 76 vanilla mod .yft): one fragment with a single root bone (75/76),
//! one physics group with a bound, High (+ Med + Low) drawables, never VLow, no `_hi.yft`;
//! textures either embedded (38/76) or taken from dictionaries the game already has loaded.
//! Upfit does not embed textures: a mod part's textures are written into the VEHICLE's
//! `.ytd` (UNVERIFIED in game that the mod drawable resolves them there: in-game checklist).

use std::collections::BTreeSet;

use glam::Mat4;
use upfit_meta::kits::{KitsData, NODE_PROP_MOD, PROP_KITS};
use upfit_scene::{Node, NodeKind, Scene};

use crate::build::{export_impl, ExportError, ExportOptions, ExportOutput, Mode};
use crate::rig::Rig;

/// Validator rules every vanilla mod part file "fails" because the validator checks whole
/// vehicles (VERIFIED: all 17 base-game `sultan_mods.rpf` files hit exactly these): a mod
/// part has one unskinned root bone `<model>_ng`, no bone palette, no BVH, no VLow slot.
/// The package preflight reports them as Info for mod files.
pub const MOD_PART_EXPECTED_RULES: &[&str] = &["19/R4", "R12", "R5", "R7", "R8", "bone tags", "R6", "physics"];

/// True when `rule` (a validator rule id / name) is one vanilla mod parts trip by design.
pub fn mod_part_rule_expected(rule: &str) -> bool {
    MOD_PART_EXPECTED_RULES.iter().any(|r| rule == *r || rule.starts_with(&format!("{r} ")))
}

/// The node is the flagged root of a mod part.
pub fn is_mod_root(n: &Node) -> bool {
    n.props.iter().any(|(k, v)| k == NODE_PROP_MOD && !v.is_empty())
}

fn mod_value(n: &Node) -> Option<&str> {
    n.props.iter().find(|(k, v)| k == NODE_PROP_MOD && !v.is_empty()).map(|(_, v)| v.as_str())
}

/// A mod part name (`upfit.kit.mod`) becomes `<model>.yft`: one plain model name, or an error.
pub(crate) fn check_mod_name(model: &str) -> Result<(), ExportError> {
    crate::package::check_name("mod part name (upfit.kit.mod)", model).map_err(ExportError::Name)
}

/// Model names that have flagged parts, sorted.
pub fn flagged_models(scene: &Scene) -> Vec<String> {
    let s: BTreeSet<String> = scene.nodes.iter().filter_map(|n| mod_value(n).map(str::to_string)).collect();
    s.into_iter().collect()
}

/// Attachment bone of `model` from the project's kits (visible mod, else link mod).
pub fn attach_bone(scene: &Scene, model: &str) -> Option<String> {
    let d = KitsData::from_prop(scene.prop(PROP_KITS)).ok()?;
    for k in &d.kits {
        if let Some(m) = k.visible_mods.iter().find(|m| m.model_name.eq_ignore_ascii_case(model)) {
            return Some(m.bone.clone());
        }
        if let Some(l) = k.link_mods.iter().find(|l| l.model_name.eq_ignore_ascii_case(model)) {
            return Some(l.bone.clone());
        }
    }
    None
}

/// The scene node a bone name resolves to in the car (not inside a mod part).
pub fn bone_node(scene: &Scene, bone: &str) -> Option<usize> {
    let inside_mod = |mut i: usize| loop {
        if is_mod_root(&scene.nodes[i]) {
            return true;
        }
        match scene.nodes[i].parent {
            Some(p) => i = p,
            None => return false,
        }
    };
    (0..scene.nodes.len()).find(|&i| !inside_mod(i) && crate::rig::bone_name(&scene.nodes[i]) == bone.to_ascii_lowercase())
}

/// A stand-alone scene holding only `model`'s parts, expressed in the attachment bone's space
/// (texture pixels left out: a mod file writes no `.ytd`). Returns the scene and notes.
pub fn mod_scene(scene: &Scene, model: &str) -> Option<(Scene, Vec<String>)> {
    let roots: Vec<usize> = (0..scene.nodes.len()).filter(|&i| mod_value(&scene.nodes[i]) == Some(model)).collect();
    if roots.is_empty() {
        return None;
    }
    let mut notes = vec![];
    let bone = attach_bone(scene, model);
    let bw = match bone.as_deref().and_then(|b| bone_node(scene, b)) {
        Some(b) => scene.world_transform(b),
        None => {
            notes.push(format!("attachment bone {:?} not found in the car: part kept at the car origin", bone));
            Mat4::IDENTITY
        }
    };
    let inv = bw.inverse();
    let base = scene.clone_without_textures();
    let mut out = Scene { name: model.to_string(), space: base.space, nodes: vec![], roots: vec![], meshes: vec![], materials: base.materials.clone(), textures: base.textures.clone(), props: vec![] };
    let mut layer = Node::new("Layer 0", NodeKind::Layer);
    layer.children = vec![1];
    let mut group = Node::new(model, NodeKind::Group);
    group.parent = Some(0);
    out.nodes.push(layer);
    out.nodes.push(group);
    out.roots.push(0);
    let mut mesh_map = std::collections::HashMap::new();
    fn copy(src: &Scene, dst: &mut Scene, n: usize, parent: usize, local: Option<Mat4>, mesh_map: &mut std::collections::HashMap<usize, usize>) {
        let mut nd = src.nodes[n].clone();
        nd.parent = Some(parent);
        nd.children = vec![];
        nd.props.retain(|(k, _)| !k.starts_with("upfit.kit."));
        if let Some(l) = local {
            nd.local = l;
        }
        if let Some(m) = nd.mesh {
            let next = dst.meshes.len();
            let id = *mesh_map.entry(m).or_insert(next);
            if id == next {
                dst.meshes.push(src.meshes[m].clone());
            }
            nd.mesh = Some(id);
        }
        let me = dst.nodes.len();
        dst.nodes.push(nd);
        dst.nodes[parent].children.push(me);
        for &c in &src.nodes[n].children {
            copy(src, dst, c, me, None, mesh_map);
        }
    }
    for r in roots {
        let local = inv * scene.world_transform(r);
        copy(&base, &mut out, r, 1, Some(local), &mut mesh_map);
    }
    Some((out, notes))
}

/// What a package build writes for the project's kits (the same
/// functions the package writer uses). Identical for both layouts: the FiveM resource and the
/// LML package both stream loose files from `stream/` and both carry `data/carcols.meta` +
/// `data/carvariations.meta`.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct KitPackagePlan {
    /// `stream/<model>.yft` per mod / link model (sorted, unique).
    pub files: Vec<String>,
    /// The `<Kits>` section as written into carcols.meta (empty when there are no kits).
    pub carcols_kits: String,
    /// Kit names listed first in the model's carvariations `<kits>`.
    pub carvariations_kits: Vec<String>,
}

/// [`KitPackagePlan`] for a scene.
pub fn package_plan(scene: &Scene) -> KitPackagePlan {
    let Ok(d) = KitsData::from_prop(scene.prop(PROP_KITS)) else { return KitPackagePlan::default() };
    if d.kits.is_empty() {
        return KitPackagePlan::default();
    }
    let files: BTreeSet<String> = d.model_names().into_iter().map(|(_, m)| format!("stream/{m}.yft")).collect();
    let empty = upfit_meta::carcols::CarcolsFile::new_empty().to_string();
    let merged = upfit_meta::kits::merge_kits(&empty, &d).unwrap_or_default();
    let carcols_kits = upfit_meta::carcols::CarcolsFile::parse(&merged).ok().and_then(|f| f.doc.root().child("Kits").map(|k| k.to_xml())).unwrap_or_default();
    KitPackagePlan { files: files.into_iter().collect(), carcols_kits, carvariations_kits: d.kits.iter().map(|k| k.kit_name.clone()).collect() }
}

/// Export `model` as `<model>.yft`. Returns the output (one file) and the texture names its
/// shaders use (to be written into the vehicle's `.ytd`).
pub fn export_mod_part(scene: &Scene, model: &str) -> Result<(ExportOutput, BTreeSet<String>), ExportError> {
    export_mod_part_with(scene, model, &ExportOptions::default())
}

/// [`export_mod_part`] with the lock settings of `base` (its other options do not apply).
pub fn export_mod_part_with(scene: &Scene, model: &str, base: &ExportOptions) -> Result<(ExportOutput, BTreeSet<String>), ExportError> {
    check_mod_name(model)?;
    let (sub, notes) = mod_scene(scene, model).ok_or_else(|| ExportError::Empty(format!("no parts marked as mod {model}")))?;
    let mut rig = Rig::build(&sub);
    // vanilla mod files have ONE bone, named `<model>_ng`, and unskinned geometry (VERIFIED,
    // 17 base-game sultan mods: root `sultan_bumf_1_ng`, no blend weights / indices, bone
    // palette 0): every part and collision mesh goes on the root, other bones are dropped
    rig.warnings.retain(|w| !w.contains("synthetic 'chassis' root"));
    if !rig.bones.is_empty() {
        let mut cn = vec![];
        let mut cp = vec![];
        for b in &rig.bones[1..] {
            cn.extend(b.collision_nodes.iter().copied());
            cp.extend(b.collision_props.iter().cloned());
        }
        rig.bones.truncate(1);
        let root = &mut rig.bones[0];
        root.children.clear();
        root.parent = None;
        root.collision_nodes.extend(cn);
        root.collision_props.extend(cp);
        root.name = format!("{}_ng", model.to_ascii_lowercase());
        root.tag = 0;
        root.world = glam::Vec3::ZERO;
        root.rot = glam::Quat::IDENTITY;
        for p in &mut rig.parts {
            p.bone = 0;
        }
    }
    let opts = ExportOptions { name: model.to_string(), lock: base.lock, lock_author: base.lock_author.clone(), ..Default::default() };
    let mut out = export_impl(&sub, &opts, rig, Mode::ModPart)?;
    out.report.notes.extend(notes);
    let used: BTreeSet<String> = out.report.textures_written.iter().cloned().collect();
    Ok((out, used))
}
