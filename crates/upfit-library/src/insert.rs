//! New project from base, insert asset into project (one undo step), update check.

use crate::asset::*;
use crate::credits::{UsedAsset, PROP_BASE, PROP_PARTS};
use crate::error::{Error, Result};
use crate::library::*;
use crate::sirens;
use glam::{EulerRot, Mat4, Quat, Vec3};
use std::path::Path;
use upfit_project::props::scene_prop_op;
use upfit_project::{ImportOptions, NodeId, Op, Project};
use upfit_scene::Scene;

pub(crate) fn used_asset(m: &AssetMeta, roots: Vec<String>) -> UsedAsset {
    UsedAsset {
        asset_id: m.id.clone(),
        name: m.name.clone(),
        section: m.section,
        version: m.version,
        content_hash: m.content_hash.clone(),
        category: m.category.clone(),
        credits: m.credits.clone(),
        provenance: m.provenance.clone(),
        used: upfit_project::time::now_rfc3339(),
        roots,
    }
}

pub(crate) fn new_project_from_base(lib: &Library, id: &AssetId, out: &Path) -> Result<Project> {
    let e = lib.get(id)?;
    if e.meta.section != Section::Base {
        return Err(Error::Other(format!("{} is not a base model ({})", e.meta.id, e.meta.section.label())));
    }
    // load = read-only; Project::create writes only below `out`
    let mut scene = crate::store::load_scene_dir(&e.dir)?;
    scene.props.retain(|(k, _)| k != PROP_BASE && k != PROP_PARTS);
    if let Some(n) = out.file_stem() {
        scene.name = n.to_string_lossy().into_owned();
    }
    let mut p = Project::create(out, scene)?;
    let rec = serde_json::to_string(&used_asset(&e.meta, vec![])).map_err(|e| Error::Other(e.to_string()))?;
    p.execute(Op::SetSceneProp { key: PROP_BASE.into(), from: None, to: Some(rec) })?;
    p.save()?;
    Ok(p)
}

fn find_node(scene: &Scene, name: &str) -> Option<usize> {
    scene.nodes.iter().position(|n| n.name == name).or_else(|| scene.nodes.iter().position(|n| n.name.eq_ignore_ascii_case(name)))
}

pub(crate) fn parts_of(scene: &Scene) -> Vec<UsedAsset> {
    scene.prop(PROP_PARTS).and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
}

/// A part ready to go into a scene: placed, sirens renumbered.
pub(crate) struct Prepared {
    pub meta: AssetMeta,
    pub part: Scene,
    /// Node of the target scene it goes under (None = top level).
    pub parent: Option<usize>,
    /// attached_to, placed_at, siren_map, warnings, label and virtual_point are filled.
    pub res: InsertResult,
    rows: std::collections::BTreeMap<u32, upfit_meta::carcols::SirenLight>,
    plan: Vec<(u32, u32)>,
    limit: u32,
}

/// Attach point, placement and siren rules of an insert, for the project insert below and the
/// add-on insert in `insert_edit`. `parent` = this node instead of a bone name; `origin` = world
/// point for the part's origin instead of the offset.
///
/// The seat is the node the part is placed at. A caller that names one (`opts.attach_bone` or
/// `parent`) gets the part under it; otherwise the asset's stored bone only says where, and the
/// part goes to the top level like a merge.
pub(crate) fn prepare(lib: &Library, target: &Scene, id: &AssetId, opts: &InsertOptions, parent: Option<usize>, origin: Option<Vec3>) -> Result<Prepared> {
    let e = lib.get(id)?;
    let meta = &e.meta;
    let mut part = crate::store::load_scene_dir(&e.dir)?;
    let mut res = InsertResult { label: format!("Insert {}", meta.name), ..Default::default() };

    // ---- attach point
    let stored = meta.attach.clone().unwrap_or_default();
    let under = parent.is_some() || opts.attach_bone.is_some();
    let place = if under { "attached to" } else { "placed at" };
    let mut bone = opts.attach_bone.clone().unwrap_or_else(|| stored.bone.clone());
    let mut offset = opts.offset.unwrap_or(stored.offset);
    let rot = opts.rotation_deg.unwrap_or(stored.rotation_deg);
    // virtual attach point (`roof`) when the project has no node of that name
    if parent.is_none() && crate::attach::is_virtual(&bone) && find_node(target, bone.trim()).is_none() {
        let chassis = find_node(target, "chassis");
        let bw = chassis.map(|c| target.world_transform(c)).unwrap_or(Mat4::IDENTITY);
        match (crate::attach::roof_point(target), crate::attach::bounds(&part, |i| crate::attach::lod0_visible(&part, i))) {
            _ if origin.is_some() => {}
            (Some(p), Some((mn, mx))) if opts.offset.is_none() => {
                offset = crate::attach::place_on(bw, p, mn, mx).to_array();
                res.virtual_point = Some(format!("roof ({:.2}, {:.2}, {:.2}) m", p.x, p.y, p.z));
            }
            (_, _) if opts.offset.is_some() => res.virtual_point = Some("roof (explicit offset)".into()),
            _ => res.virtual_point = Some("roof (no surface found: stored offset)".into()),
        }
        if let Some(v) = &res.virtual_point {
            // the light-bar wizard drops this line by the words "is virtual"
            res.warnings.push(match (under, chassis) {
                (true, Some(_)) => format!("attach point {:?} is virtual (no such bone): attached to chassis at {v}", bone.trim()),
                _ => format!("attach point {:?} is virtual (no such bone): placed at {v}, at the top level", bone.trim()),
            });
        }
        bone = if chassis.is_some() { "chassis".into() } else { String::new() };
    }
    let seat = if parent.is_some() {
        parent
    } else if bone.trim().is_empty() {
        None
    } else {
        match find_node(target, bone.trim()) {
            Some(i) => Some(i),
            None => {
                let fb = find_node(target, "chassis");
                if origin.is_none() {
                    let none = if under { "the scene root" } else { "the scene origin" };
                    res.warnings.push(format!("attach bone {:?} not in the project; {place} {}", bone.trim(), if fb.is_some() { "chassis" } else { none }));
                }
                fb
            }
        }
    };
    let seat_world = seat.map(|i| target.world_transform(i)).unwrap_or(Mat4::IDENTITY);
    if let Some(p) = origin {
        offset = seat_world.inverse().transform_point3(p).to_array();
    }
    let name = |i: usize| target.nodes[i].name.clone();
    res.placed_at = seat.map(name);
    let parent_idx = seat.filter(|_| under);
    res.attached_to = parent_idx.map(name);
    let top = opts.top.filter(|&i| !under && i < target.nodes.len());
    let base = if under { Mat4::IDENTITY } else { top.map_or(Mat4::IDENTITY, |i| target.world_transform(i).inverse()) * seat_world };
    let m = base * Mat4::from_translation(Vec3::from(offset)) * Mat4::from_quat(Quat::from_euler(EulerRot::XYZ, rot[0].to_radians(), rot[1].to_radians(), rot[2].to_radians()));
    if m != Mat4::IDENTITY {
        for &r in &part.roots.clone() {
            part.nodes[r].local = m * part.nodes[r].local;
        }
    }

    // ---- sirens
    let part_sirens = sirens::used_sirens(&part);
    let taken = sirens::used_sirens(target);
    let limit = sirens::limit(target);
    let plan = if opts.shift_sirens { sirens::shift_plan(&taken, &part_sirens) } else { part_sirens.iter().map(|&n| (n, n)).collect() };
    let over: Vec<u32> = plan.iter().map(|p| p.1).filter(|&t| t > limit.rows()).collect();
    if !over.is_empty() {
        let msg = format!(
            "{} needs siren slot(s) {:?} but the project's siren limit is {limit} ({} used){}",
            meta.name,
            over,
            taken.len(),
            limit.next().map(|n| format!("; set the siren limit to {n} if your players have the limit adjuster, or remove sirens")).unwrap_or_default()
        );
        if !opts.allow_over_limit {
            return Err(Error::Refused(msg));
        }
        res.warnings.push(msg);
    }
    if !opts.shift_sirens {
        let clash: Vec<u32> = part_sirens.iter().copied().filter(|n| taken.contains(n)).collect();
        if !clash.is_empty() {
            res.warnings.push(format!("siren numbers {clash:?} already used: the import renames the part's bones (sirenN_2); renumber in the Lighting tab"));
        }
    }
    let rows = sirens::carried_rows(&part, &part_sirens);
    let before: Vec<String> = part.nodes.iter().map(|n| n.name.clone()).collect();
    for (i, name) in sirens::renames(&part, &plan) {
        part.nodes[i].name = name;
    }
    let extras = if opts.shift_extras { crate::addon_data::shift_extras(target, &mut part) } else { crate::addon_data::plain_extras(target, &part) };
    for n in extras.iter().filter(|e| opts.shift_extras && e.1.is_none()).map(|e| e.0) {
        res.warnings.push(format!("extra {n} of the part has no free number in this project (1 to 12 are used): it is not an extra now"));
    }
    res.map = crate::PartMap { sirens: plan.iter().copied().collect(), extras, nodes: Default::default() };
    for (from, n) in before.into_iter().zip(&part.nodes) {
        res.map.nodes.entry(from).or_insert_with(|| n.name.clone());
    }
    res.siren_map = plan.iter().filter(|(a, b)| a != b).map(|(a, b)| (format!("siren{a}"), format!("siren{b}"))).collect();
    part.props.clear();
    if part.name.is_empty() {
        part.name = meta.name.clone();
    }
    Ok(Prepared { meta: e.meta.clone(), part, parent: parent_idx.or(top), res, rows, plan, limit: limit.rows() })
}

impl Prepared {
    /// `upfit.carcols.sirens` with the part's rows in it; None when the part brings none.
    pub(crate) fn siren_prop(&self, scene: &Scene) -> Result<Option<String>> {
        sirens::with_rows(scene, &self.rows, &self.plan, self.limit).map_err(Error::Other)
    }

    /// `PROP_PARTS` with this part added (credits).
    pub(crate) fn parts_prop(&self, scene: &Scene, roots: Vec<String>) -> Result<String> {
        let mut parts = parts_of(scene);
        parts.push(used_asset(&self.meta, roots));
        serde_json::to_string(&parts).map_err(|e| Error::Other(e.to_string()))
    }
}

pub(crate) fn insert_asset(lib: &Library, project: &mut Project, id: &AssetId, opts: &InsertOptions, props: &mut dyn FnMut(&Scene, &crate::PartMap) -> Vec<(String, String)>) -> Result<InsertResult> {
    let mut pre = prepare(lib, project.scene(), id, opts, None, None)?;
    let mut res = std::mem::take(&mut pre.res);
    let parent_id: Option<NodeId> = pre.parent.and_then(|i| project.node_id(i));

    // ---- import (blobs written, ids reserved; executed below as one batch)
    let (import_op, rep) = project.prepare_import(&pre.part, parent_id, ImportOptions { dedupe_materials: opts.merge_materials, ..Default::default() })?;
    let mut ops = vec![import_op.clone()];

    // siren rows move with their bones
    let scene = project.scene();
    if let Some(to) = pre.siren_prop(scene)? {
        ops.push(scene_prop_op(sirens::PROP_SIRENS, scene.prop(sirens::PROP_SIRENS), Some(&to)));
    }

    // provenance
    let roots: Vec<String> = match &import_op {
        Op::Import { fragment } => fragment.subtrees.iter().map(|s| s.nodes[0].name.clone()).collect(),
        _ => vec![],
    };
    if let Op::Import { fragment } = &import_op {
        res.roots = fragment.subtrees.iter().map(|s| s.root()).collect();
        res.nodes = fragment.subtrees.iter().flat_map(|s| s.nodes.iter().map(|n| n.id)).collect();
    }
    let from = scene.prop(PROP_PARTS).map(str::to_string);
    let to = pre.parts_prop(scene, roots)?;
    ops.push(Op::SetSceneProp { key: PROP_PARTS.into(), from, to: Some(to) });

    res.map = std::mem::take(&mut res.map).finish(scene, &rep);
    for (key, to) in props(scene, &res.map) {
        ops.push(scene_prop_op(&key, scene.prop(&key), Some(&to)));
    }

    res.undo_depth_before = project.undo_depth();
    project.execute(Op::Batch { label: res.label.clone(), ops })?;
    res.undo_depth_after = project.undo_depth();
    res.import = rep;
    Ok(res)
}

pub(crate) fn check_updates(lib: &Library, p: &Project) -> Vec<UpdateInfo> {
    let s = p.scene();
    let mut used: Vec<(UsedAsset, bool)> = vec![];
    if let Some(b) = s.prop(PROP_BASE).and_then(|t| serde_json::from_str::<UsedAsset>(t).ok()) {
        used.push((b, true));
    }
    used.extend(parts_of(s).into_iter().map(|u| (u, false)));
    let mut out: Vec<UpdateInfo> = vec![];
    for (u, is_base) in used {
        if out.iter().any(|o| o.asset_id == u.asset_id) {
            continue;
        }
        let Ok(e) = lib.get(&u.asset_id) else { continue };
        if e.meta.content_hash != u.content_hash {
            out.push(UpdateInfo {
                asset_id: u.asset_id.clone(),
                name: e.meta.name.clone(),
                is_base,
                project_version: u.version,
                project_hash: u.content_hash.clone(),
                library_version: e.meta.version,
                library_hash: e.meta.content_hash.clone(),
            });
        }
    }
    out
}
