//! Merging a ZModeler file (`.z3d`) or an Upfit project into the open project: what
//! [`crate::merge::merge_scene`] does before the common merge when the incoming file is of the
//! project's own kind.
//!
//! Such a file is already in the project's space and units, its materials are vehicle materials
//! and its nodes are the parts, bones and detail levels of a car. So nothing is converted; what
//! has to be decided is what happens where both files have the same thing:
//!
//! * scene layers and their root nodes are containers: their content is merged, they are not;
//! * the parts keep the place they have in their own file, whatever node they go under;
//! * an empty `chassis` of the file gives its children to the chosen parent; one with geometry
//!   comes in as an ordinary part with a new name;
//! * siren and extra numbers that are taken move to free ones (the Asset Library's rules), and the
//!   light settings a project has for its sirens move with them;
//! * every other name that is taken gets `_2`, `_3`, ... on the BONE name, so `part_L1` becomes
//!   `part_2_L1` and stays a level of `part_2`; slots of a compound follow its name;
//! * materials are reused when they are identical, else both are kept (the common merge does it).
//!
//! What cannot be merged is written into the report.

use crate::{FormatKind, ImportError, ImportReport, Progress, Result};
use glam::Mat4;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use upfit_export::{rig, sirens};
use upfit_scene::{LodLevel, NodeKind, Scene, Space};

/// The file is of the project's own kind (see the module docs).
pub fn is_native(k: Option<FormatKind>) -> bool {
    matches!(k, Some(FormatKind::Z3d | FormatKind::Project))
}

/// Read a `.z3d`.
pub(crate) fn read_z3d(path: &Path, progress: &Progress) -> Result<(Scene, ImportReport)> {
    let bad = |reason: String| ImportError::Malformed { path: path.to_path_buf(), format: "z3d", reason };
    let bytes = std::fs::read(path).map_err(|e| ImportError::Io { path: path.to_path_buf(), msg: e.to_string() })?;
    progress.step("reading the ZModeler file", 0.15)?;
    let z = upfit_z3d::Z3dFile::from_bytes(&bytes, &path.to_string_lossy()).map_err(|e| bad(e.to_string()))?;
    drop(bytes);
    progress.step("decoding meshes, materials and textures", 0.5)?;
    let p = upfit_z3d::Project::load(&z);
    progress.step("building the scene", 0.8)?;
    let mut rep = ImportReport { files: vec![path.to_path_buf()], ..Default::default() };
    for e in &p.errors {
        rep.drop_item("object", String::new(), format!("could not be read from the .z3d: {e}"));
    }
    Ok((upfit_z3d::project_to_scene(&z, &p), rep))
}

/// Read an Upfit project as it was last saved. Nothing is written into its folder.
pub(crate) fn read_project(dir: &Path, progress: &Progress) -> Result<(Scene, ImportReport)> {
    use upfit_project::{journal, store};
    let bad = |reason: String| ImportError::Malformed { path: dir.to_path_buf(), format: "Upfit project", reason };
    progress.step("reading the project", 0.15)?;
    let doc = store::read_doc(&dir.join(store::SCENE_FILE)).map_err(|e| bad(e.to_string()))?;
    let l = store::load_scene(dir, &doc, true);
    if !l.problems.is_empty() {
        return Err(bad(format!("{} of its files are missing or damaged; open the project by itself to see which", l.problems.len())));
    }
    let mut rep = ImportReport { files: vec![dir.to_path_buf()], ..Default::default() };
    if let Ok(b) = std::fs::read(store::journal_path(dir)) {
        if journal::parse(&b).entries.iter().any(|e| e.0.seq() > doc.state.journal_seq) {
            rep.warn("That project has changes that were never saved. They are not merged: open it, save it, and merge it again to bring them.");
        }
    }
    Ok((l.scene, rep))
}

/// Sirens of a merge: where they go and which are above the project's limit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SirenPlan {
    /// (number in the file, number in the project), every siren of the file.
    pub moves: Vec<(u32, u32)>,
    /// Numbers in the project that are above `limit`.
    pub over: Vec<u32>,
    pub limit: u32,
    /// How many the project uses now.
    pub used: usize,
}

impl SirenPlan {
    pub fn of(part: &Scene, target: &Scene) -> SirenPlan {
        let taken = sirens::used_sirens(target);
        let moves = sirens::shift_plan(&taken, &sirens::used_sirens(part));
        let limit = sirens::siren_limit(target);
        SirenPlan { over: moves.iter().map(|m| m.1).filter(|&n| n > limit).collect(), moves, limit, used: taken.len() }
    }

    /// The question to ask when the project's limit is exceeded.
    pub fn problem(&self) -> Option<String> {
        (!self.over.is_empty()).then(|| {
            format!(
                "The open model uses {} siren(s) and its siren limit is {}. The file brings {} more, so {} would be above the limit and would not work without raising it (Lighting tab).",
                self.used,
                self.limit,
                self.moves.len(),
                self.over.iter().map(|n| format!("siren{n}")).collect::<Vec<_>>().join(", ")
            )
        })
    }
}

fn is_col(name: &str) -> bool {
    name.to_ascii_lowercase().contains("[col]")
}

/// A child of a compound that sits in one of its slots (detail level, property dummy, collision).
fn is_slot(s: &Scene, i: usize) -> bool {
    s.nodes[i].lod.is_some() && s.nodes[i].parent.is_some_and(|p| s.nodes[p].kind == NodeKind::Compound)
}

/// The exporter makes a bone of this node.
fn is_bone(s: &Scene, i: usize) -> bool {
    let n = &s.nodes[i];
    matches!(n.kind, NodeKind::Compound | NodeKind::Mesh | NodeKind::Dummy) && !is_col(&n.name) && !is_slot(s, i)
}

/// Not a part of the car: a layer, or the root node ZModeler makes for it.
fn is_frame(s: &Scene, i: usize) -> bool {
    let n = &s.nodes[i];
    n.kind == NodeKind::Layer || n.kind == NodeKind::Group && n.parent.is_some_and(|p| s.nodes[p].kind == NodeKind::Layer)
}

fn count(s: &Scene, i: usize) -> usize {
    1 + s.nodes[i].children.iter().map(|&c| count(s, c)).sum::<usize>()
}

/// Up to 12 names, then how many more.
fn list<S: AsRef<str>>(v: &[S]) -> String {
    let mut t = v.iter().take(12).map(|s| s.as_ref()).collect::<Vec<_>>().join(", ");
    if v.len() > 12 {
        t += &format!(" and {} more", v.len() - 12);
    }
    t
}

/// The top parts of the file, without its containers, its alternatives and an empty chassis.
fn tops(s: &Scene, target: &Scene, rep: &mut ImportReport) -> Vec<usize> {
    let mut stack: Vec<usize> = s.roots.iter().rev().copied().collect();
    let (mut out, mut layers) = (vec![], 0);
    while let Some(i) = stack.pop() {
        if is_frame(s, i) {
            layers += usize::from(s.nodes[i].kind == NodeKind::Layer && count(s, i) > 2);
            stack.extend(s.nodes[i].children.iter().rev());
        } else if s.nodes[i].name.trim().eq_ignore_ascii_case("options") && s.nodes[i].mesh.is_none() {
            rep.drop_item("alternative parts", s.nodes[i].name.clone(), format!("{} node(s) in ZModeler's 'Options' are not part of the exported car, so they are not merged", count(s, i) - 1));
        } else {
            out.push(i);
        }
    }
    if layers > 1 {
        rep.approx("scene layers", String::new(), format!("the parts of {layers} layers are all merged; which layer they were in is not kept"));
    }
    if !(0..target.nodes.len()).any(|i| is_bone(target, i) && rig::bone_name(&target.nodes[i]) == "chassis") {
        return out;
    }
    let inside = |mut i: usize| loop {
        if out.contains(&i) {
            return true;
        }
        match s.nodes[i].parent {
            Some(p) => i = p,
            None => return false,
        }
    };
    let Some(ch) = (0..s.nodes.len()).find(|&i| is_bone(s, i) && rig::bone_name(&s.nodes[i]) == "chassis" && inside(i)) else { return out };
    // the nodes from the top part down to the chassis
    let mut path = vec![ch];
    while !out.contains(path.last().unwrap()) {
        path.push(s.nodes[*path.last().unwrap()].parent.unwrap());
    }
    path.reverse();
    let empty = path[..path.len() - 1].iter().all(|&i| s.nodes[i].mesh.is_none() && matches!(s.nodes[i].kind, NodeKind::Dummy | NodeKind::Group)) && s.nodes[ch].mesh.is_none() && s.nodes[ch].children.iter().all(|&c| !is_slot(s, c) || s.nodes[c].mesh.is_none());
    if !empty {
        rep.approx("chassis", s.nodes[ch].name.clone(), "a car has one chassis. The file's own one has geometry, so it is merged as an ordinary part with another name, with its parts under it");
        return out;
    }
    let at = out.iter().position(|&i| i == path[0]).unwrap();
    let mut new = vec![];
    for w in path.windows(2) {
        new.extend(s.nodes[w[0]].children.iter().copied().filter(|&c| c != w[1]));
    }
    new.extend(s.nodes[ch].children.iter().copied().filter(|&c| !is_slot(s, c)));
    let gone: Vec<&str> = path.iter().map(|&i| s.nodes[i].name.as_str()).collect();
    rep.approx("chassis", gone.join(" > "), format!("the open model has a chassis already: the {} part(s) of the file's own, empty one were merged without it", new.len()));
    out.splice(at..=at, new);
    out
}

/// Bone name with `_k`, put where the exporter still reads the detail level and the brackets.
fn numbered(name: &str, kind: NodeKind, k: usize) -> String {
    let t = name.trim();
    if t.starts_with('[') && t.ends_with(']') {
        return format!("{}_{k}]", &t[..t.len() - 1]);
    }
    if kind != NodeKind::Dummy && rig::name_level(t).is_some() {
        let (a, b) = t.split_at(t.len() - 3);
        return format!("{a}_{k}{b}");
    }
    format!("{t}_{k}")
}

/// Give bones of `part` that `target` has already another name.
fn free_names(part: &mut Scene, target: &Scene, rep: &mut ImportReport) {
    let names = |s: &Scene| -> BTreeSet<String> { (0..s.nodes.len()).filter(|&i| is_bone(s, i)).map(|i| rig::bone_name(&s.nodes[i])).collect() };
    let (theirs, ours) = (names(target), names(part));
    let mut used: BTreeSet<String> = theirs.union(&ours).cloned().collect();
    let mut new: BTreeMap<String, usize> = BTreeMap::new();
    for n in ours.intersection(&theirs) {
        let k = (2..).find(|k| !used.contains(&format!("{n}_{k}"))).unwrap();
        used.insert(format!("{n}_{k}"));
        new.insert(n.clone(), k);
    }
    let old: Vec<String> = part.nodes.iter().map(|n| n.name.clone()).collect();
    let mut known = vec![];
    for i in 0..part.nodes.len() {
        if !is_bone(part, i) {
            continue;
        }
        let bone = rig::bone_name(&part.nodes[i]);
        let Some(&k) = new.get(&bone) else { continue };
        part.nodes[i].name = numbered(&old[i], part.nodes[i].kind, k);
        rep.note(format!("node '{}' renamed to '{}' (name already used in the project)", old[i], part.nodes[i].name));
        if upfit_rage::validate::rig::palette().get(&bone).is_some() || matches!(upfit_rage::validate::rig::role(&bone), "siren" | "siren_glass" | "extra" | "misc") {
            known.push(format!("{} (now {})", old[i], part.nodes[i].name));
        }
    }
    // detail levels, property dummies and collision follow the part they belong to
    for i in 0..part.nodes.len() {
        if is_bone(part, i) {
            continue;
        }
        let Some(p) = part.nodes[i].parent.filter(|&p| part.nodes[p].name != old[p]) else { continue };
        let (was, now) = (old[p].trim(), part.nodes[p].name.clone());
        let n = &old[i];
        if n.get(..was.len()).is_some_and(|h| h.eq_ignore_ascii_case(was)) {
            part.nodes[i].name = format!("{now}{}", &n[was.len()..]);
        }
    }
    if !known.is_empty() {
        known.dedup();
        rep.warn(format!("The game knows these parts by their name, and the open model already has one of each: {}. The merged ones have a new name, so the game treats them as plain parts: they do not open, turn or light up. To replace a part, delete the old one and give the new one its name.", list(&known)));
    }
}

/// Detail levels of each part with geometry, by bone name.
fn levels(s: &Scene) -> BTreeMap<String, BTreeSet<u8>> {
    let mut out: BTreeMap<String, BTreeSet<u8>> = BTreeMap::new();
    for (i, n) in s.nodes.iter().enumerate() {
        if n.mesh.is_none() || is_col(&n.name) {
            continue;
        }
        let l = match n.lod.map(|l| l.level) {
            Some(LodLevel::L(k)) => k,
            Some(LodLevel::Collision | LodLevel::Other(_)) => continue,
            Some(LodLevel::None) | None => rig::name_level(&n.name).unwrap_or(0),
        };
        let bone = if is_slot(s, i) { rig::bone_name(&s.nodes[n.parent.unwrap()]) } else { rig::bone_name(n) };
        out.entry(bone).or_default().insert(l);
    }
    out
}

fn report_levels(part: &Scene, target: &Scene, rep: &mut ImportReport) {
    let (ours, theirs) = (levels(part), levels(target).into_values().flatten().collect::<BTreeSet<u8>>());
    let text = |v: &BTreeSet<u8>| v.iter().map(|k| format!("L{k}")).collect::<Vec<_>>().join(", ");
    let mut miss: BTreeMap<BTreeSet<u8>, Vec<String>> = BTreeMap::new();
    for (n, l) in &ours {
        let m: BTreeSet<u8> = theirs.difference(l).copied().collect();
        if !m.is_empty() {
            miss.entry(m).or_default().push(n.clone());
        }
    }
    for (m, parts) in miss {
        rep.warn(format!("The open model has the detail level(s) {}, these merged parts do not: {}. Nothing was made up for them; the LODs tab can make missing levels.", text(&m), list(&parts)));
    }
    let more: BTreeSet<u8> = ours.into_values().flatten().collect::<BTreeSet<u8>>().difference(&theirs).copied().collect();
    if !more.is_empty() && !theirs.is_empty() {
        rep.note(format!("the file has the detail level(s) {}, which the open model has not: merged as they are", text(&more)));
    }
}

/// What the settings of another project are called for the user.
fn setting_name(key: &str) -> &str {
    let starts = |p: &str| key.starts_with(p);
    match key {
        _ if starts("upfit.meta.") => "metadata, title, author and credits",
        _ if starts("upfit.carcols.lights") => "headlight and indicator settings",
        _ if starts("upfit.carcols.sirens") => "siren settings of the car (speed, textures, other lights)",
        _ if starts("upfit.siren") => "siren limit and pattern layout",
        _ if starts("upfit.kit") => "mod kits",
        _ if starts("upfit.addon") => "add-on settings",
        _ if starts("upfit.lod") => "detail level settings",
        _ if starts("upfit.checks") => "check settings",
        _ if starts("upfit.reference") => "reference images",
        _ if starts("upfit.library") => "Asset Library credits",
        _ => key,
    }
}

/// Turn `scene` into what goes under `parent` of `target` (node indices). Returns the scene
/// settings `(key, new value)` that change with it, for the same undo step.
pub(crate) fn prepare(scene: &mut Scene, target: &Scene, parent: Option<usize>, allow_over_limit: bool, rep: &mut ImportReport) -> Result<Vec<(String, String)>> {
    if scene.space != Space::ZModeler || target.space != Space::ZModeler {
        return Err(ImportError::Other("The two models use different axes, so they cannot be merged.".into()));
    }
    let at = parent.map(|p| target.world_transform(p)).unwrap_or(Mat4::IDENTITY);
    if !at.inverse().is_finite() {
        return Err(ImportError::Other(format!("The part '{}' has a size of zero in one direction, so nothing can go under it. Choose another part.", parent.map(|p| target.nodes[p].name.clone()).unwrap_or_default())));
    }
    let top = tops(scene, target, rep);
    if top.is_empty() {
        return Err(ImportError::Other("There is nothing in this file that could be merged: it has no parts.".into()));
    }
    let mut part = upfit_export::subset::extract(scene, &top, at, &scene.name);
    let unused = |all: Vec<&String>, kept: Vec<&String>| -> Vec<String> {
        let mut n: HashMap<&String, i64> = HashMap::new();
        kept.into_iter().for_each(|k| *n.entry(k).or_default() += 1);
        all.into_iter().filter(|k| { let e = n.entry(k).or_default(); *e -= 1; *e < 0 }).cloned().collect()
    };
    for (what, v) in [
        ("material", unused(scene.materials.iter().map(|m| &m.name).collect(), part.materials.iter().map(|m| &m.name).collect())),
        ("texture", unused(scene.textures.iter().map(|m| &m.name).collect(), part.textures.iter().map(|m| &m.name).collect())),
    ] {
        if !v.is_empty() {
            rep.drop_item(&format!("{} {what}(s)", v.len()), String::new(), format!("no merged part uses them: {}", list(&v)));
        }
    }

    // mod kits belong to their project
    let mut kit = vec![];
    for n in &mut part.nodes {
        let before = n.props.len();
        n.props.retain(|(k, _)| !k.starts_with("upfit.kit."));
        if n.props.len() != before {
            kit.push(n.name.clone());
        }
    }
    if !kit.is_empty() {
        rep.approx("mod kit part", list(&kit), "mod kits are not merged: these are ordinary parts of the car now");
    }

    // ---- sirens and extras: the Asset Library's rules
    let mut props = vec![];
    let plan = SirenPlan::of(&part, target);
    if let Some(p) = plan.problem() {
        if !allow_over_limit {
            return Err(ImportError::Other(p));
        }
        rep.warn(p);
    }
    let rows = sirens::carried_rows(scene, &plan.moves.iter().map(|m| m.0).collect::<Vec<_>>());
    for (i, name) in sirens::renames(&part, &plan.moves) {
        part.nodes[i].name = name;
    }
    let moved: Vec<String> = plan.moves.iter().filter(|(a, b)| a != b).map(|(a, b)| format!("siren{a} is now siren{b}")).collect();
    if !moved.is_empty() {
        rep.note(format!("siren numbers the open model uses already: {}", moved.join(", ")));
    }
    if let Some(v) = sirens::with_rows(target, &rows, &plan.moves, plan.limit).map_err(ImportError::Other)? {
        rep.note(format!("the light settings of {} siren(s) came with them", rows.len()));
        props.push((sirens::PROP_SIRENS.to_string(), v));
    }
    let bare: Vec<String> = plan.moves.iter().filter(|m| !rows.contains_key(&m.0)).map(|m| format!("siren{}", m.1)).collect();
    if !bare.is_empty() {
        rep.warn(format!("The file has no colours or flash patterns for {}: set them in the Lighting tab.", list(&bare)));
    }
    for (from, to) in upfit_export::shift_extras(target, &mut part) {
        match to {
            Some(to) if to != from => rep.note(format!("extra {from} is now extra {to} (the open model has an extra {from})")),
            Some(_) => {}
            None => rep.approx("extra", from.to_string(), "all twelve extras are used in the open model: it is an ordinary part now"),
        }
    }

    free_names(&mut part, target, rep);
    report_levels(&part, target, rep);

    // ---- settings of a project
    let mut left: Vec<&str> = scene.props.iter().filter(|(_, v)| !v.is_empty()).map(|(k, _)| setting_name(k)).collect();
    left.sort_unstable();
    left.dedup();
    if !left.is_empty() {
        rep.drop_item("project settings", String::new(), format!("the open model keeps its own: {}", left.join("; ")));
    }
    if rep.format == Some(FormatKind::Project) {
        rep.note("notes and saved views of that project stay in it");
    }
    rep.note(match parent.map(|p| &target.nodes[p].name).filter(|n| !n.starts_with("#Root_")) {
        Some(p) => format!("{} part(s) went under '{p}', in the place they have in their own file", part.roots.len()),
        None => format!("{} part(s) went to the top level, in the place they have in their own file", part.roots.len()),
    });
    *scene = part;
    rep.count(scene);
    Ok(props)
}
