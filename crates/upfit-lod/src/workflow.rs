//! Plan / generate / stale / accept / reject.

use crate::classify::classify_part;
use crate::rules::{LevelRule, LodAction, LodRules};
use crate::simplify::{remap_ids, simplify_mesh_ids, SimplifyParams};
use crate::*;
use std::cmp::Reverse;
use std::time::Instant;
use upfit_project::Project;
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_collision::{decode_runs, encode_runs};
use upfit_scene::edit_lod::{LodNodeEntry, LodNodesEdit};
use upfit_scene::{LodSlot, Mesh, Node, NodeKind, Scene};

/// Vertex-ID node property (z3d importer / exporter `VERTEX_ID_PROP`).
pub const VERTEX_ID_PROP: &str = "upfit.vertex_ids";
/// L0 node property: levels at which the rules drop the part on purpose (`"3,4"`); model health
/// does not report those levels as missing.
pub const PROP_DROPPED: &str = "upfit.lod.dropped";

/// One auto LOD node found in a scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoLod {
    pub node: usize,
    pub name: String,
    pub info: AutoLodInfo,
    /// Current L0 sibling (None = gone).
    pub l0_node: Option<usize>,
    pub stale: bool,
}

// ------------------------------------------------------------------ names --

/// Exporter bone-name rule (`upfit_export::rig::clean_name`, duplicated to avoid the dependency).
pub(crate) fn clean_name(n: &str) -> String {
    let mut s = n.trim().replace(['[', ']'], "");
    let b = s.as_bytes();
    if b.len() >= 3 {
        let l = b.len();
        if (b[l - 3] == b' ' || b[l - 3] == b'_') && (b[l - 2] == b'L' || b[l - 2] == b'l') && (b'0'..=b'4').contains(&b[l - 1]) {
            s.truncate(l - 3);
        }
    }
    s.trim().to_ascii_lowercase().replace(' ', "_")
}

/// LOD level from a name suffix (` L0`, `_L3`) - exporter `rig::name_level`.
fn name_level(n: &str) -> Option<u8> {
    let b = n.trim().as_bytes();
    let l = b.len();
    if l >= 3 && (b[l - 3] == b' ' || b[l - 3] == b'_') && (b[l - 2] == b'L' || b[l - 2] == b'l') && (b'0'..=b'4').contains(&b[l - 1]) {
        Some(b[l - 1] - b'0')
    } else {
        None
    }
}

/// Name of the level-`level` sibling of an L0 node: same base and separator (`bodyshell_L0` ->
/// `bodyshell_L3`, `grille L0` -> `grille L3`, `badge` -> `badge_L3`).
pub fn lod_name(l0_name: &str, level: u8) -> String {
    let t = l0_name.trim_end();
    if name_level(t).is_some() {
        let b = t.as_bytes();
        let sep = b[b.len() - 3] as char;
        let l = if b[b.len() - 2] == b'l' { 'l' } else { 'L' };
        format!("{}{sep}{l}{level}", &t[..t.len() - 3])
    } else {
        format!("{t}_L{level}")
    }
}

// ------------------------------------------------------------------ parts --

/// A part: its L0 mesh node and the nodes in its L1..L4 slots.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    pub l0: usize,
    pub bone: String,
    /// Compound (slot children with masks) or free mesh siblings (name suffixes).
    pub compound: bool,
    pub parent: usize,
    pub slots: [Option<usize>; 5],
}

fn is_col(name: &str) -> bool {
    name.to_ascii_lowercase().contains("[col]")
}

/// Model nodes as the exporter sees them (`upfit_export::rig::model_nodes`).
fn model_nodes(scene: &Scene) -> Vec<usize> {
    fn has_mesh(s: &Scene, n: usize) -> bool {
        s.nodes[n].mesh.is_some() || s.nodes[n].children.iter().any(|&c| has_mesh(s, c))
    }
    let mut cands = Vec::new();
    for &r in &scene.roots {
        let groups: Vec<usize> = if scene.nodes[r].kind == NodeKind::Layer { scene.nodes[r].children.clone() } else { vec![r] };
        for g in groups {
            for &c in &scene.nodes[g].children {
                if scene.nodes[c].name.trim().eq_ignore_ascii_case("options") {
                    continue;
                }
                if has_mesh(scene, c) {
                    cands.push(c);
                }
            }
        }
    }
    if cands.len() == 1 && scene.nodes[cands[0]].kind == NodeKind::Dummy && !scene.nodes[cands[0]].children.is_empty() {
        scene.nodes[cands[0]].children.clone()
    } else {
        cands
    }
}

/// Per scene node: outside the exported vehicle. The exporter and auto-LOD only use
/// the model nodes ([`model_nodes`]: the `Options` subtree of alternative bumpers / wheels /
/// badges is skipped), so anything that is neither inside a model node's subtree nor one of
/// their ancestors is never exported. The app hides these in LOD review so the viewport and the
/// per-LOD totals match what export writes.
pub fn not_exported(scene: &Scene) -> Vec<bool> {
    let mut keep = vec![false; scene.nodes.len()];
    for m in model_nodes(scene) {
        let mut st = vec![m];
        while let Some(i) = st.pop() {
            keep[i] = true;
            st.extend(scene.nodes[i].children.iter().copied());
        }
        let mut p = scene.nodes[m].parent;
        while let Some(i) = p {
            keep[i] = true;
            p = scene.nodes[i].parent;
        }
    }
    keep.iter().map(|k| !k).collect()
}

/// Level of a mesh node as the exporter sees it (slot mask, else name suffix, else L0); None for
/// collision / non-mesh / non-LOD slots.
pub fn node_level(scene: &Scene, n: usize) -> Option<u8> {
    let node = &scene.nodes[n];
    node.mesh?;
    if is_col(&node.name) {
        return None;
    }
    // LOD masks are inherited from compound slot ancestors
    let mut c = Some(n);
    while let Some(i) = c {
        match scene.nodes[i].lod.map(|l| l.mask) {
            Some(m @ (1 | 2 | 4 | 8 | 16)) => return Some(m.trailing_zeros() as u8),
            Some(0) | None => {}
            Some(_) => return None,
        }
        c = scene.nodes[i].parent;
    }
    Some(name_level(&node.name).unwrap_or(0))
}

/// Whole-vehicle triangles per level, split into (exported model, not exported e.g. `Options`).
pub fn level_triangles(scene: &Scene) -> ([usize; 5], [usize; 5]) {
    let out = not_exported(scene);
    let (mut e, mut o) = ([0usize; 5], [0usize; 5]);
    for n in 0..scene.nodes.len() {
        if let Some(l) = node_level(scene, n) {
            let t = tris_of(scene, n);
            if out[n] {
                o[l as usize] += t;
            } else {
                e[l as usize] += t;
            }
        }
    }
    (e, o)
}

/// Every part of the vehicle (exporter traversal order).
pub(crate) fn parts(scene: &Scene) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    // free meshes: (parent, bone) -> part index
    fn visit(s: &Scene, n: usize, out: &mut Vec<Part>) {
        let node = &s.nodes[n];
        if is_col(&node.name) {
            return;
        }
        match node.kind {
            NodeKind::Compound => {
                let bone = clean_name(&node.name);
                let mut slots: [Option<usize>; 5] = [None; 5];
                for &c in &node.children {
                    let cn = &s.nodes[c];
                    match cn.lod.map(|l| l.mask) {
                        Some(m @ (1 | 2 | 4 | 8 | 16)) => {
                            if cn.mesh.is_some() && !is_col(&cn.name) {
                                let k = m.trailing_zeros() as usize;
                                slots[k].get_or_insert(c);
                            }
                        }
                        Some(_) => {}
                        None => visit(s, c, out),
                    }
                }
                if let Some(l0) = slots[0] {
                    out.push(Part { l0, bone, compound: true, parent: n, slots });
                }
            }
            NodeKind::Mesh => {
                let level = node.lod.and_then(|l| match l.mask {
                    1 | 2 | 4 | 8 | 16 => Some(l.mask.trailing_zeros() as u8),
                    _ => None,
                });
                let level = level.or_else(|| name_level(&node.name)).unwrap_or(0) as usize;
                let bone = clean_name(&node.name);
                let parent = node.parent.unwrap_or(usize::MAX);
                match out.iter_mut().find(|p| !p.compound && p.parent == parent && p.bone == bone) {
                    Some(p) => {
                        p.slots[level].get_or_insert(n);
                    }
                    None => {
                        let mut slots = [None; 5];
                        slots[level] = Some(n);
                        out.push(Part { l0: usize::MAX, bone, compound: false, parent, slots });
                    }
                }
                for &c in &node.children {
                    visit(s, c, out);
                }
            }
            NodeKind::Dummy | NodeKind::Group | NodeKind::Layer => {
                for &c in &node.children {
                    visit(s, c, out);
                }
            }
        }
    }
    for n in model_nodes(scene) {
        visit(scene, n, &mut out);
    }
    out.retain_mut(|p| {
        if let Some(l0) = p.slots[0] {
            p.l0 = l0;
        }
        p.slots[0].is_some() && p.parent != usize::MAX && scene.nodes[p.l0].mesh.is_some()
    });
    out
}

fn tris_of(scene: &Scene, node: usize) -> usize {
    scene.nodes[node].mesh.map(|m| scene.meshes[m].triangle_count()).unwrap_or(0)
}
fn verts_of(scene: &Scene, node: usize) -> usize {
    scene.nodes[node].mesh.map(|m| scene.meshes[m].vertex_count()).unwrap_or(0)
}

fn prop<'a>(n: &'a Node, key: &str) -> Option<&'a str> {
    n.props.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

pub(crate) fn auto_info(n: &Node) -> Option<AutoLodInfo> {
    prop(n, PROP_AUTO).and_then(AutoLodInfo::parse)
}

pub(crate) fn part_hash(scene: &Scene, node: usize) -> String {
    use xxhash_rust::xxh3::Xxh3;
    let mut h = Xxh3::new();
    let n = &scene.nodes[node];
    for c in scene.world_transform(node).to_cols_array() {
        h.update(&c.to_le_bytes());
    }
    if let Some(mi) = n.mesh {
        let m = &scene.meshes[mi];
        let f3 = |h: &mut Xxh3, v: &[[f32; 3]]| v.iter().flatten().for_each(|x| h.update(&x.to_le_bytes()));
        h.update(b"P");
        f3(&mut h, &m.positions);
        h.update(b"N");
        if let Some(ns) = &m.normals {
            f3(&mut h, ns);
        }
        h.update(b"T");
        if let Some(ts) = &m.tangents {
            ts.iter().flatten().for_each(|x| h.update(&x.to_le_bytes()));
        }
        for u in &m.uvs {
            h.update(b"U");
            u.iter().flatten().for_each(|x| h.update(&x.to_le_bytes()));
        }
        for c in &m.colors {
            h.update(b"C");
            c.iter().for_each(|x| h.update(x));
        }
        h.update(b"I");
        m.indices.iter().for_each(|i| h.update(&i.to_le_bytes()));
        for s in &m.submeshes {
            h.update(&(s.material as u64).to_le_bytes());
            h.update(&s.start.to_le_bytes());
            h.update(&s.count.to_le_bytes());
        }
    }
    h.update(b"V");
    if let Some(v) = prop(n, VERTEX_ID_PROP) {
        h.update(v.as_bytes());
    }
    format!("{:032x}", h.digest128())
}

// ------------------------------------------------------------------ class --

fn detect_class(scene: &Scene) -> String {
    for (k, v) in &scene.props {
        if !k.starts_with("upfit.meta.") {
            continue;
        }
        if let Some(i) = v.find("<vehicleClass>") {
            let rest = &v[i + "<vehicleClass>".len()..];
            if let Some(j) = rest.find('<') {
                let c = rest[..j].trim().to_ascii_lowercase();
                if crate::targets::vanilla().classes.contains_key(&c) {
                    return c;
                }
            }
        }
    }
    if scene.nodes.iter().any(|n| clean_name(&n.name).starts_with("siren")) {
        return "vc_emergency".into();
    }
    "all".into()
}

fn resolve_class(scene: &Scene, opt: &Option<String>) -> String {
    let v = crate::targets::vanilla();
    match opt {
        Some(c) => {
            let c = c.trim().to_ascii_lowercase();
            if v.classes.contains_key(&c) {
                c
            } else if v.classes.contains_key(&format!("vc_{c}")) {
                format!("vc_{c}")
            } else {
                "all".into()
            }
        }
        None => detect_class(scene),
    }
}

// ------------------------------------------------------------------- plan --

fn existing(scene: &Scene, slot: Option<usize>, l0_hash: &str) -> Existing {
    let Some(n) = slot else { return Existing::None };
    let triangles = tris_of(scene, n);
    match auto_info(&scene.nodes[n]) {
        Some(i) => Existing::Auto { node: n, triangles, stale: i.l0_hash != l0_hash, accepted: i.accepted },
        None => Existing::Manual { node: n, triangles },
    }
}

/// Plan generation: per part x level action, target and estimate. Pure, fast (no decimation).
pub fn plan_lods(scene: &Scene, options: &LodOptions) -> Result<LodPlan, LodError> {
    let rules = match &options.rules {
        Some(r) => r.clone(),
        None => LodRules::from_scene(scene).unwrap_or_default(),
    };
    let class = resolve_class(scene, &options.class);
    let stats = crate::targets::class_stats(&class);
    let ps = parts(scene);
    if ps.is_empty() {
        return Err(LodError::NoL0);
    }
    let mut levels: Vec<u8> = options.levels.iter().copied().filter(|l| (1..=4).contains(l)).collect();
    levels.sort_unstable();
    levels.dedup();
    let mut warnings = Vec::new();
    let mut plans: Vec<PartPlan> = ps
        .iter()
        .map(|p| {
            let name = scene.nodes[p.l0].name.clone();
            let (cat, why) = classify_part(scene, p.l0, &p.bone);
            let category = rules.category_of(&name, cat);
            let category_source = if category != cat { format!("override (classified {why})") } else { why };
            PartPlan {
                l0_node: p.l0,
                name,
                bone: p.bone.clone(),
                category,
                category_source,
                l0_triangles: tris_of(scene, p.l0),
                l0_vertices: verts_of(scene, p.l0),
                l0_hash: part_hash(scene, p.l0),
                lods: Vec::new(),
            }
        })
        .collect();
    let l0_total: usize = plans.iter().map(|p| p.l0_triangles).sum();
    let mut level_plans = Vec::new();
    // previous level's estimate per part (monotone targets)
    let mut prev: Vec<usize> = plans.iter().map(|p| p.l0_triangles).collect();
    for &lv in &levels {
        let li = lv as usize;
        let ratio = stats.map(|s| s.median_ratio[li]);
        let target_total = match options.budgets[li] {
            Some(Budget::Triangles(t)) => t as usize,
            Some(Budget::Ratio(r)) => (r.clamp(0.0, 1.0) as f64 * l0_total as f64).round() as usize,
            None => {
                let r = ratio.unwrap_or(match lv {
                    1 => 0.3,
                    2 => 0.14,
                    3 => 0.06,
                    _ => 0.012,
                }) * options.preset.factor();
                (r.min(1.0) as f64 * l0_total as f64).round() as usize
            }
        };
        // per part: rule + existing + decision
        struct Row {
            rule: LevelRule,
            ex: Existing,
            keep_existing: Option<String>,
            pool_w: f32,
            fixed: usize,
        }
        let mut rows: Vec<Row> = Vec::new();
        for (k, p) in ps.iter().enumerate() {
            let pp = &plans[k];
            let rule = rules.rule(&pp.name, pp.category, lv);
            let ex = existing(scene, p.slots[li], &pp.l0_hash);
            let excluded = rules.excluded(&pp.name);
            let keep_existing = match &ex {
                _ if excluded => Some("part excluded by rule".to_string()),
                Existing::Manual { .. } if !options.overwrite_manual => Some("manual LOD kept".into()),
                Existing::Auto { accepted: true, stale: false, .. } if !options.replace_accepted => Some("accepted auto LOD kept".into()),
                _ => None,
            };
            let l0 = pp.l0_triangles as f32;
            // kept LODs keep their actual count (reported) but the budget is split as if every
            // part were generated, so one heavy manual LOD does not starve the missing ones
            let (pool_w, fixed) = {
                match rule.action {
                    LodAction::Auto { weight } | LodAction::Merge { weight } => (weight.max(0.0) * l0, 0),
                    LodAction::Ratio { ratio } | LodAction::Sloppy { ratio } => (0.0, (ratio.clamp(0.0, 1.0) * l0).round() as usize),
                    LodAction::Keep => (0.0, pp.l0_triangles),
                    LodAction::Drop => (0.0, 0),
                }
            };
            rows.push(Row { rule, ex, keep_existing, pool_w, fixed });
        }
        // L4 hull: body shell + panels + bumpers + glass become ONE mesh on the
        // largest body-shell part (vanilla VLow is a closed hull); the others are dropped at L4
        // and their budget share goes to the hull.
        let mut hull_of: Vec<Vec<usize>> = vec![Vec::new(); ps.len()];
        let mut hull_member: Vec<Option<usize>> = vec![None; ps.len()];
        if lv == 4 && options.l4_hull {
            use crate::classify::PartCategory as C;
            let cand: Vec<usize> = (0..ps.len())
                .filter(|&k| {
                    let pp = &plans[k];
                    matches!(pp.category, C::BodyShell | C::Panel | C::Bumper | C::Glass)
                        && rows[k].keep_existing.is_none()
                        && rules.parts.get(&pp.name).and_then(|o| o.levels[3]).is_none()
                        && (pp.category != C::BodyShell || matches!(rows[k].rule.action, LodAction::Auto { .. }))
                })
                .collect();
            let owner = cand.iter().copied().filter(|&k| plans[k].category == C::BodyShell).max_by_key(|&k| (plans[k].l0_triangles, std::cmp::Reverse(k)));
            if let Some(owner) = owner {
                let mut members = vec![owner];
                members.extend(cand.iter().copied().filter(|&k| k != owner));
                let w_owner = match rows[owner].rule.action {
                    LodAction::Auto { weight } => weight,
                    _ => 1.0,
                };
                let pool: f32 = members.iter().map(|&k| if plans[k].category == C::BodyShell { w_owner } else { crate::rules::l4_weight(plans[k].category) } * plans[k].l0_triangles as f32).sum();
                for &m in &members[1..] {
                    rows[m].rule.action = LodAction::Drop;
                    rows[m].pool_w = 0.0;
                    rows[m].fixed = 0;
                    hull_member[m] = Some(owner);
                }
                rows[owner].pool_w = pool;
                hull_of[owner] = members;
            }
        }
        // water-filling: s * w * L0 capped at min(L0, previous level)
        let cap: Vec<f32> = (0..ps.len())
            .map(|k| {
                if hull_of[k].is_empty() {
                    prev[k].min(plans[k].l0_triangles) as f32
                } else {
                    hull_of[k].iter().map(|&m| prev[m].min(plans[m].l0_triangles)).sum::<usize>() as f32
                }
            })
            .collect();
        let mut capped = vec![false; ps.len()];
        let mut s = 0.0f32;
        for _ in 0..16 {
            let fixed: f32 = rows.iter().map(|r| r.fixed as f32).sum::<f32>() + (0..ps.len()).filter(|&k| capped[k]).map(|k| cap[k]).sum::<f32>();
            let pool: f32 = (0..ps.len()).filter(|&k| !capped[k]).map(|k| rows[k].pool_w).sum();
            s = if pool > 0.0 { ((target_total as f32 - fixed) / pool).max(0.0) } else { 0.0 };
            let mut changed = false;
            for k in 0..ps.len() {
                if !capped[k] && rows[k].pool_w > 0.0 && s * rows[k].pool_w > cap[k] {
                    capped[k] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut lp = LevelPlan { level: lv, l0_triangles: l0_total, target: target_total, vanilla_median: stats.map(|s| s.median_tris[li]), vanilla_ratio: ratio, estimate: 0, kept: 0 };
        for (k, r) in rows.into_iter().enumerate() {
            let pp = &plans[k];
            let l0 = pp.l0_triangles;
            let (write, target, estimate, reason) = if let Some(why) = r.keep_existing {
                let t = match &r.ex {
                    Existing::Manual { triangles, .. } | Existing::Auto { triangles, .. } => *triangles,
                    Existing::None => 0,
                };
                lp.kept += t;
                (false, t, t, why)
            } else {
                let target = match r.rule.action {
                    LodAction::Auto { .. } | LodAction::Merge { .. } => {
                        if capped[k] {
                            cap[k] as usize
                        } else {
                            ((s * r.pool_w).round() as usize).min(cap[k] as usize).max(l0.min(2))
                        }
                    }
                    LodAction::Ratio { .. } | LodAction::Sloppy { .. } => r.fixed.min(prev[k]).max(l0.min(2)),
                    LodAction::Keep => l0,
                    LodAction::Drop => 0,
                };
                match (&r.ex, r.rule.action) {
                    (Existing::None, LodAction::Drop) => (false, 0, 0, "rule: drop (nothing there)".to_string()),
                    (Existing::Auto { .. }, LodAction::Drop) => (true, 0, 0, "rule: drop (removes the auto LOD)".to_string()),
                    (Existing::Manual { .. }, LodAction::Drop) => (true, 0, 0, "rule: drop (overwrite_manual removes the manual LOD)".to_string()),
                    (Existing::Auto { node, triangles, stale: false, .. }, a) if auto_info(&scene.nodes[*node]).is_some_and(|i| i.action == a && i.target == target && i.generator == generator_of(lv) && (lv != 3 || i.no_interior == options.l3_no_interior)) => {
                        (false, target, *triangles, "auto LOD up to date".to_string())
                    }
                    (Existing::Auto { stale: true, .. }, _) => (true, target, target, "auto LOD stale: regenerate".to_string()),
                    (Existing::Auto { .. }, _) => (true, target, target, "auto LOD: regenerate (settings changed)".to_string()),
                    (Existing::Manual { .. }, _) => (true, target, target, "overwrite manual LOD".to_string()),
                    (Existing::None, _) => (true, target, target, "missing: generate".to_string()),
                }
            };
            // monotone per part on TARGETS (not estimates: a re-run must plan the same numbers)
            if target > 0 {
                prev[k] = target;
            }
            lp.estimate += estimate;
            let reason = match hull_member[k] {
                Some(o) => format!("merged into the L4 hull on {} (one closed mesh, like vanilla VLow)", plans[o].name),
                None if !hull_of[k].is_empty() && write => format!("L4 hull: {} parts merged into one closed mesh ({reason})", hull_of[k].len()),
                None => reason,
            };
            plans[k].lods.push(PartLevelPlan { level: lv, action: r.rule.action, existing: r.ex, write, target, estimate, reason, hull: hull_of[k].clone() });
        }
        if lp.estimate as f32 > lp.target as f32 * 1.25 && lp.target > 0 {
            warnings.push(format!("L{lv}: kept/fixed parts already need {} of {} target triangles", lp.estimate, lp.target));
        }
        level_plans.push(lp);
    }
    Ok(LodPlan { class, preset: options.preset, options: options.clone(), rules, levels: level_plans, parts: plans, warnings })
}

// ---------------------------------------------------------------- compute --

/// Default error bound of sloppy clustering (fraction of the part's extent).
pub const SLOPPY_MAX_ERROR: f32 = 0.02;

/// Largest join gap (metres) an L4 part may open (L4 is drawn from ~120 m: 5 cm < 0.5 px at
/// 1080p / 60 degrees). The crack metric reports every opened join.
pub const L4_JOIN_GAP: f32 = 0.05;
/// Largest join gap (metres) at L3 (drawn from ~60 m: one 1080p / 60 degree pixel ~ 6.4 cm, 2 cm ~ 0.3 px).
pub const L3_JOIN_GAP: f32 = 0.02;
/// Spacing of the locked seam anchors at L3: about one 1080p pixel at 60 m.
pub const SEAM_ANCHOR_SPACING: f32 = 0.06;

/// Join tolerance between parts (world units = metres).
pub const SHARED_EPS: f32 = 0.0005;

/// Per plan part, per L0 vertex: does it coincide (within [`SHARED_EPS`], world space) with a
/// vertex of another part's L0? (= a join where a crack could open.)
pub fn shared_vertices(scene: &Scene, plan: &LodPlan, level: u8) -> Vec<Vec<bool>> {
    use std::collections::HashMap;
    let q = |v: glam::Vec3| -> [i64; 3] { [0, 1, 2].map(|k| (v[k] / SHARED_EPS).floor() as i64) };
    let world: Vec<Vec<glam::Vec3>> = plan
        .parts
        .iter()
        .map(|pp| {
            let w = scene.world_transform(pp.l0_node);
            let m = &scene.meshes[scene.nodes[pp.l0_node].mesh.expect("part mesh")];
            m.positions.iter().map(|p| w.transform_point3(glam::Vec3::from(*p))).collect()
        })
        .collect();
    // parts present at this level (not dropped)
    let present: Vec<bool> = plan.parts.iter().map(|pp| pp.lods.iter().find(|l| l.level == level).is_none_or(|l| !l.action.is_drop() || !l.write && !matches!(l.existing, Existing::None))).collect();
    let mut grid: HashMap<[i64; 3], Vec<(u32, glam::Vec3)>> = HashMap::new();
    for (k, ps) in world.iter().enumerate() {
        if !present[k] {
            continue;
        }
        for p in ps {
            grid.entry(q(*p)).or_default().push((k as u32, *p));
        }
    }
    world
        .iter()
        .enumerate()
        .map(|(k, ps)| {
            // only open-border vertices can be joins (interior vertices that coincide with another
            // part are overlaps, e.g. duplicated extras, not seams a crack could open along)
            let m = &scene.meshes[scene.nodes[plan.parts[k].l0_node].mesh.expect("part mesh")];
            let weld = crate::metrics::weld_by_position(&m.positions);
            let mut on_border = vec![false; ps.len()];
            for (a, b) in crate::metrics::border_edges(m) {
                on_border[a as usize] = true;
                on_border[b as usize] = true;
            }
            ps.iter()
                .enumerate()
                .map(|(vi, p)| {
                    if !on_border[weld[vi] as usize] {
                        return false;
                    }
                    let c = q(*p);
                    for dz in -1..=1 {
                        for dy in -1..=1 {
                            for dx in -1..=1 {
                                if let Some(v) = grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) {
                                    if v.iter().any(|(o, x)| *o as usize != k && x.distance(*p) <= SHARED_EPS) {
                                        return true;
                                    }
                                }
                            }
                        }
                    }
                    false
                })
                .collect()
        })
        .collect()
}

/// Parts present (with geometry) at `level` in the plan.
pub fn present_at(plan: &LodPlan, level: u8) -> Vec<bool> {
    plan.parts.iter().map(|pp| pp.lods.iter().find(|l| l.level == level).is_none_or(|l| !l.action.is_drop() || !l.write && !matches!(l.existing, Existing::None))).collect()
}

/// Seam vertices ([`crate::seams`]) of every plan part at `level`.
pub fn level_seams(scene: &Scene, plan: &LodPlan, level: u8) -> Vec<Vec<bool>> {
    let nodes: Vec<usize> = plan.parts.iter().map(|p| p.l0_node).collect();
    crate::seams::seam_vertices(scene, &nodes, &present_at(plan, level), crate::seams::SEAM_DIST)
}

/// Material indices with a glass shader (colour0 alpha = tint switch).
fn glass_materials(scene: &Scene) -> Vec<usize> {
    scene.materials.iter().enumerate().filter(|(_, m)| m.shader.clone().unwrap_or_default().to_ascii_lowercase().contains("glass")).map(|(i, _)| i).collect()
}

/// Material indices whose shader is glass or emissive (never merged).
fn protected_materials(scene: &Scene) -> Vec<usize> {
    scene
        .materials
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            let s = m.shader.clone().unwrap_or_default().to_ascii_lowercase();
            s.contains("glass") || s.contains("emissive")
        })
        .map(|(i, _)| i)
        .collect()
}

struct Job {
    part: usize,
    level: u8,
    action: LodAction,
    target: usize,
    max_error: Option<f32>,
    allow_sloppy: bool,
    /// L4 hull: plan part indices merged into this job's mesh (owner first), else empty.
    hull: Vec<usize>,
}

/// Absolute geometric error cap per level (metres). About two 1080p pixels at the
/// police template's switch distances 10 / 25 / 60 / 120 m (60 degree view: one pixel ~ 1.07 /
/// 2.7 / 6.4 / 12.8 cm). The simplifier stops before exceeding it, even above the target: the
/// dents, melted grille and missing edges were collapses of 7-35 cm at L1.
pub const LEVEL_ERROR_CAP: [f32; 5] = [0.0, 0.02, 0.04, 0.12, 0.15];
/// Attribute weight multiplier (normals / UVs / colours vs geometry; measured: the
/// first weights spent most of a small error budget on attribute smoothness).
pub const ATTR_SCALE: f32 = 0.25;
/// Error cap of the L4 hull. Rendered variants (20 / 12 cm, attribute weights 0 /
/// 0.25, sloppy, prune): 20 cm or positions-only caved the bonnet and crumpled the front; 12 cm
/// with the normal attribute weights gave the cleanest closed shell (about 2x the vanilla
/// target on the sample car - the rest is reported as the level's floor).
pub const HULL_ERROR_CAP: f32 = 0.12;

/// The L4 hull source: every member's L0 mesh in the owner's local space, concatenated
/// (materials, UVs, colours, IDs carried; missing channels filled neutral), without its inside.
pub fn hull_source(scene: &Scene, plan: &LodPlan, members: &[usize]) -> (Mesh, Option<Vec<u32>>) {
    let (mut m, ids) = hull_merge(scene, plan, members);
    hull_drop_enclosed(&mut m);
    (m, ids)
}

/// [`hull_source`] with its inside.
fn hull_merge(scene: &Scene, plan: &LodPlan, members: &[usize]) -> (Mesh, Option<Vec<u32>>) {
    let owner = plan.parts[members[0]].l0_node;
    let inv = scene.world_transform(owner).inverse();
    let ms: Vec<(&Mesh, usize)> = members.iter().map(|&k| plan.parts[k].l0_node).map(|n| (&scene.meshes[scene.nodes[n].mesh.expect("part mesh")], n)).collect();
    let n_uv = ms.iter().map(|(m, _)| m.uvs.len()).max().unwrap_or(0);
    let n_col = ms.iter().map(|(m, _)| m.colors.len()).max().unwrap_or(0);
    let any_n = ms.iter().any(|(m, _)| m.normals.is_some());
    let all_t = ms.iter().all(|(m, _)| m.tangents.as_ref().is_some_and(|t| t.len() == m.positions.len()));
    let any_ids = members.iter().any(|&k| prop(&scene.nodes[plan.parts[k].l0_node], VERTEX_ID_PROP).is_some());
    let mut out = Mesh { name: ms[0].0.name.clone(), positions: vec![], normals: any_n.then(Vec::new), tangents: all_t.then(Vec::new), uvs: vec![Vec::new(); n_uv], colors: vec![Vec::new(); n_col], indices: vec![], submeshes: vec![], source_id: ms[0].0.source_id };
    let mut ids: Vec<u32> = Vec::new();
    for (m, n) in &ms {
        let x = inv * scene.world_transform(*n);
        let r = glam::Mat3::from_mat4(x);
        let nrm = r.inverse().transpose();
        let base = out.positions.len() as u32;
        let nv = m.positions.len();
        out.positions.extend(m.positions.iter().map(|p| x.transform_point3(glam::Vec3::from(*p)).to_array()));
        if let Some(on) = out.normals.as_mut() {
            match &m.normals {
                Some(ns) if ns.len() == nv => on.extend(ns.iter().map(|q| (nrm * glam::Vec3::from(*q)).normalize_or(glam::Vec3::Y).to_array())),
                _ => on.extend(std::iter::repeat_n([0.0, 1.0, 0.0], nv)),
            }
        }
        if let Some(ot) = out.tangents.as_mut() {
            let ts = m.tangents.as_ref().unwrap();
            ot.extend(ts.iter().map(|t| {
                let v = (r * glam::Vec3::new(t[0], t[1], t[2])).normalize_or(glam::Vec3::X);
                [v.x, v.y, v.z, t[3]]
            }));
        }
        for (s, ou) in out.uvs.iter_mut().enumerate() {
            match m.uvs.get(s) {
                Some(u) if u.len() == nv => ou.extend_from_slice(u),
                _ => ou.extend(std::iter::repeat_n([0.0, 0.0], nv)),
            }
        }
        for (s, oc) in out.colors.iter_mut().enumerate() {
            match m.colors.get(s) {
                Some(c) if c.len() == nv => oc.extend_from_slice(c),
                _ => oc.extend(std::iter::repeat_n([255, 255, 255, 255], nv)),
            }
        }
        if any_ids {
            let own = prop(&scene.nodes[*n], VERTEX_ID_PROP).and_then(decode_runs).filter(|v| v.len() == nv);
            ids.extend(own.unwrap_or_else(|| vec![0; nv]));
        }
        // a mirrored placement flips the winding: restore it in the owner's space
        let flip = r.determinant() < 0.0;
        for sm in &m.submeshes {
            let s = (sm.start as usize).min(m.indices.len());
            let e = (s + sm.count as usize).min(m.indices.len());
            let start = out.indices.len() as u32;
            for t in m.indices[s..e].chunks_exact(3) {
                if flip {
                    out.indices.extend([t[0] + base, t[2] + base, t[1] + base]);
                } else {
                    out.indices.extend([t[0] + base, t[1] + base, t[2] + base]);
                }
            }
            out.submeshes.push(upfit_scene::SubMesh { material: sm.material, start, count: out.indices.len() as u32 - start });
        }
    }
    hull_materials(scene, &mut out);
    (out, any_ids.then_some(ids))
}

/// Material families of the L4 hull (vanilla VLow uses a handful of materials and
/// the material borders were the hull's triangle floor): paint and light / emissive materials
/// are kept as they are (colour slots, light IDs), every glass material becomes the dominant
/// glass, badges / decals are left out (sub-pixel at L4 and they float off the body), and every
/// other trim / interior material becomes the dominant one of them; window glass becomes that
/// dark trim too (opaque, like vanilla VLow windows).
pub fn hull_materials(scene: &Scene, m: &mut Mesh) {
    #[derive(PartialEq, Clone, Copy)]
    enum F {
        Keep,
        Glass,
        Drop,
        Trim,
    }
    let fam = |mat: usize| -> F {
        let s = scene.materials.get(mat).and_then(|x| x.shader.clone()).unwrap_or_default().to_ascii_lowercase();
        if s.contains("paint") || s.contains("emissive") {
            F::Keep
        } else if s.contains("glass") {
            F::Glass
        } else if s.contains("badge") || s.contains("decal") {
            F::Drop
        } else {
            F::Trim
        }
    };
    let dominant = |f: F| -> Option<usize> {
        let mut per: std::collections::BTreeMap<usize, u32> = Default::default();
        for sm in &m.submeshes {
            if fam(sm.material) == f {
                *per.entry(sm.material).or_default() += sm.count;
            }
        }
        per.into_iter().max_by_key(|(k, c)| (*c, std::cmp::Reverse(*k))).map(|(k, _)| k)
    };
    let (glass, trim) = (dominant(F::Glass), dominant(F::Trim));
    let mut idx = Vec::with_capacity(m.indices.len());
    let mut subs: Vec<upfit_scene::SubMesh> = Vec::new();
    for sm in &m.submeshes {
        let mat = match fam(sm.material) {
            F::Keep => sm.material,
            // windows become the dark opaque trim (vanilla VLow windows are opaque and dark; the
            // interior behind them is removed by hull_drop_enclosed)
            F::Glass => trim.or(glass).unwrap_or(sm.material),
            F::Trim => trim.unwrap_or(sm.material),
            F::Drop => continue,
        };
        let start = idx.len() as u32;
        idx.extend_from_slice(&m.indices[sm.start as usize..(sm.start + sm.count) as usize]);
        match subs.last_mut() {
            Some(l) if l.material == mat => l.count += sm.count,
            _ => subs.push(upfit_scene::SubMesh { material: mat, start, count: sm.count }),
        }
    }
    m.indices = idx;
    m.submeshes = subs;
}

/// L4 hull (vanilla VLow): drop every triangle that cannot be seen from outside the
/// closed shell (seats, dashboard, engine bay under the bonnet, the inner faces of doors), so the
/// decimation budget goes to the outside. Glass counts as a wall: vanilla VLow windows are dark
/// and opaque, and [`hull_materials`] gives the window glass the dark trim material. A triangle
/// is kept when any of 32 rays from its centre (both faces, 1 mm off the surface) leaves the car
/// (no hit between [`ENCLOSED_NEAR`] and 20 m). Returns the number of triangles dropped.
/// Hits closer than this do not count as walls in [`hull_drop_enclosed`]: grooves and
/// rails a few centimetres deep (roof channels) are sub-pixel at L4 and were wrongly treated as
/// enclosed, which punched holes in the roof.
pub const ENCLOSED_NEAR: f32 = 0.04;

pub fn hull_drop_enclosed(m: &mut Mesh) -> usize {
    let tris: Vec<[[f32; 3]; 3]> = m.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|k| m.positions[t[k] as usize])).collect();
    if tris.len() < 64 {
        return 0;
    }
    let keep = seen_from_outside(&tris);
    let dropped = keep.iter().filter(|k| !**k).count();
    if dropped == 0 || dropped == tris.len() {
        return 0;
    }
    keep_triangles(m, &keep);
    dropped
}

/// Rebuild the index list with the kept triangles only; the vertices stay.
fn keep_triangles(m: &mut Mesh, keep: &[bool]) {
    let mut idx = Vec::with_capacity(m.indices.len());
    let mut subs: Vec<upfit_scene::SubMesh> = Vec::new();
    for sm in &m.submeshes {
        let start = idx.len() as u32;
        let (a, b) = (sm.start as usize / 3, (sm.start + sm.count) as usize / 3);
        for t in a..b {
            if keep[t] {
                idx.extend_from_slice(&m.indices[t * 3..t * 3 + 3]);
            }
        }
        let count = idx.len() as u32 - start;
        if count > 0 {
            subs.push(upfit_scene::SubMesh { material: sm.material, start, count });
        }
    }
    m.indices = idx;
    m.submeshes = subs;
}

/// Per triangle: can it be seen from outside (see [`hull_drop_enclosed`])?
fn seen_from_outside(tris: &[[[f32; 3]; 3]]) -> Vec<bool> {
    let bvh = upfit_scene::vcol::Bvh::new(tris.to_vec());
    // Fibonacci sphere directions
    let dirs: Vec<glam::Vec3> = (0..32)
        .map(|i| {
            let y = 1.0 - (i as f32 + 0.5) / 16.0;
            let r = (1.0 - y * y).max(0.0).sqrt();
            let phi = i as f32 * 2.399_963_1;
            glam::Vec3::new(r * phi.cos(), y, r * phi.sin())
        })
        .collect();
    let visible = |t: &[[f32; 3]; 3]| -> bool {
        let p = t.map(glam::Vec3::from);
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        if n.length_squared() == 0.0 {
            return true;
        }
        let n = n.normalize();
        let c = (p[0] + p[1] + p[2]) / 3.0;
        for side in [1.0f32, -1.0] {
            let o = c + n * side * 0.001;
            for d in &dirs {
                if d.dot(n * side) > 0.05 && !bvh.occluded(o.to_array(), d.to_array(), ENCLOSED_NEAR, 20.0) {
                    return true;
                }
            }
        }
        false
    };
    let nt = tris.len();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16);
    let chunk = nt.div_ceil(threads);
    let mut keep = vec![true; nt];
    std::thread::scope(|s| {
        for (ci, ks) in keep.chunks_mut(chunk).enumerate() {
            let visible = &visible;
            s.spawn(move || {
                for (j, k) in ks.iter_mut().enumerate() {
                    *k = visible(&tris[ci * chunk + j]);
                }
            });
        }
    });
    keep
}

/// Per part the L0 triangles that go into L3 (empty = all). The whole car is looked at
/// at once with its windows as walls, as in the L4 hull. (Looking through the windows instead saves
/// next to nothing: 21,103 triangles against 21,442 on the sample car.) Lamps, glass, wheels and
/// every light / glass material stay; a part that would vanish stays whole.
pub fn l3_outside(scene: &Scene, plan: &LodPlan, protected: &[usize]) -> Vec<Vec<bool>> {
    let present = present_at(plan, 3);
    let mut all = Vec::new();
    let mut from = Vec::new();

    for (k, pp) in plan.parts.iter().enumerate() {
        from.push(all.len());
        if present[k] {
            let m = &scene.meshes[scene.nodes[pp.l0_node].mesh.expect("part mesh")];
            all.extend(crate::seams::world_tris(scene, pp.l0_node, m).into_iter().map(|t| t.map(|p| p.to_array())));

        }
    }
    let mut out = vec![Vec::new(); plan.parts.len()];
    if all.len() < 64 {
        return out;
    }
    let seen = seen_from_outside(&all);
    use PartCategory as C;
    for (k, pp) in plan.parts.iter().enumerate() {
        if !present[k] || matches!(pp.category, C::Lights | C::Emissive | C::Glass | C::Wheel) {
            continue;
        }
        let m = &scene.meshes[scene.nodes[pp.l0_node].mesh.expect("part mesh")];
        let n = m.indices.len() / 3;
        let Some(mut keep) = seen.get(from[k]..from[k] + n).map(<[bool]>::to_vec) else { continue };
        for sm in m.submeshes.iter().filter(|s| protected.contains(&s.material)) {
            let (a, b) = (sm.start as usize / 3, (sm.start + sm.count) as usize / 3);
            keep[a..b.min(n)].fill(true);
        }
        if keep.iter().any(|x| *x) && keep.iter().any(|x| !*x) {
            out[k] = keep;
        }
    }
    out
}

/// Vertices the kept triangles use.
fn used_vertices(m: &Mesh, keep: &[bool]) -> Vec<bool> {
    let mut u = vec![false; m.positions.len()];
    for (t, _) in m.indices.chunks_exact(3).zip(keep).filter(|(_, k)| **k) {
        t.iter().for_each(|&v| u[v as usize] = true);
    }
    u
}

struct Done {
    mesh: Mesh,
    ids: Option<Vec<u32>>,
    error: f32,
    crack: CrackMetric,
    warnings: Vec<String>,
    floor: Option<String>,
}

fn run_job(scene: &Scene, plan: &LodPlan, job: &Job, protected: &[usize], shared: &[bool], seam: &[bool], keep: &[bool]) -> Result<Done, LodError> {
    let pp = &plan.parts[job.part];
    let node = &scene.nodes[pp.l0_node];
    let is_hull = job.hull.len() > 1;
    let (hull_mesh, hull_ids) = if is_hull {
        let (m, i) = hull_source(scene, plan, &job.hull);
        (Some(m), i)
    } else if !keep.is_empty() {
        // L3 without the inside
        let mut m = scene.meshes[node.mesh.expect("part has a mesh")].clone();
        keep_triangles(&mut m, keep);
        (Some(m), None)
    } else {
        (None, None)
    };
    let src: &Mesh = match &hull_mesh {
        Some(m) => m,
        None => &scene.meshes[node.mesh.expect("part has a mesh")],
    };
    let ids = if is_hull { hull_ids } else { prop(node, VERTEX_ID_PROP).and_then(decode_runs).filter(|v| v.len() == src.positions.len()) };
    // per-vertex locks of this part: coincident joins (all levels) and seam vertices (L3)
    let (shared, seam): (Vec<bool>, Vec<bool>) = if is_hull { (Vec::new(), Vec::new()) } else { (shared.to_vec(), seam.to_vec()) };
    let (shared, seam) = if keep.is_empty() || is_hull {
        (shared, seam)
    } else {
        // what was left out holds nothing in place
        let u = used_vertices(&scene.meshes[node.mesh.expect("part has a mesh")], keep);
        let f = |v: Vec<bool>| v.iter().zip(&u).map(|(a, b)| *a && *b).collect::<Vec<bool>>();
        (f(shared), f(seam))
    };
    let mut warnings = Vec::new();
    if let LodAction::Keep = job.action {
        let mut crack = crate::metrics::crack_metric(src, src);
        crack.shared_vertices = shared.iter().filter(|s| **s).count();
        return Ok(Done { mesh: src.clone(), ids, error: 0.0, crack, warnings, floor: None });
    }
    let merge_into = match job.action {
        LodAction::Merge { .. } => {
            // dominant non-protected material by triangle count
            let mut best: Option<(usize, usize)> = None;
            for sm in &src.submeshes {
                if protected.contains(&sm.material) {
                    continue;
                }
                let t = sm.count as usize / 3;
                let tot: usize = src.submeshes.iter().filter(|x| x.material == sm.material).map(|x| x.count as usize / 3).sum();
                if best.is_none_or(|(_, b)| tot > b) {
                    best = Some((sm.material, tot.max(t)));
                }
            }
            best.map(|b| b.0)
        }
        _ => None,
    };
    let params = SimplifyParams {
        target_triangles: job.target,
        max_error: job.max_error.unwrap_or(1.0),
        sloppy: matches!(job.action, LodAction::Sloppy { .. }),
        merge_into,
        protected_materials: protected.to_vec(),
        lock_borders: true,
        permissive: false,
        shared_locks: shared.clone(),
        // colour0 alpha is data only on glass (tint); emissive light / dial IDs come from
        // `upfit.vertex_ids` (exporter `mesh::alpha_is_id`), which is locked separately
        alpha_data_materials: glass_materials(scene),
        shared_unlocked: false,
        // an absolute per-level error cap (a rule's own relative max_error wins)
        abs_error: if job.max_error.is_some() { None } else if is_hull { Some(HULL_ERROR_CAP) } else { Some(LEVEL_ERROR_CAP[job.level.min(4) as usize]) },
        attr_scale: ATTR_SCALE,
        // L1/L2 stay within 2 / 4 cm of L0, so the author's normals still fit and keep the
        // original smoothing (recomputing them there gave patchy door shading on the reference car);
        // from L3 (12 cm, hull) the surface moved enough that stored normals cause dark patches
        recompute_normals: job.level >= 3,
        error_clamped: true,
        id_locks: true,
        // L4: small disconnected bits (clips, bolts) may vanish, only in the L4 stage whose joins
        // are checked; never on the hull (pruning removed roof / panel skin there)
        prune: false,
        shared_priority: false,
    };
    // joins + seams: the locks used once open borders may move
    let seam_locks: Vec<bool> = if seam.len() == shared.len() { shared.iter().zip(&seam).map(|(a, b)| *a || *b).collect() } else { shared.clone() };
    // escalation: L1 = strict only (every open border locked, error cap);
    // L2 + permissive UV / normal seams (borders still locked); L3 + open borders that touch
    // nothing (seam vertices locked); L4 + sloppy clustering where the rule allows it. The first
    // stage within 25 % of the target wins, else the lowest count.
    let near = |t: usize| t as f32 <= job.target as f32 * 1.25 + 2.0;
    let mut out = simplify_mesh_ids(src, ids.as_deref(), &params)?;
    let mut stage = "strict";
    if !params.sloppy && !near(out.mesh.triangle_count()) {
        let mut stages: Vec<(&str, SimplifyParams)> = Vec::new();
        if job.level >= 2 {
            stages.push(("permissive seams, borders locked", SimplifyParams { permissive: true, ..params.clone() }));
        }
        if job.level >= 3 {
            stages.push(("open borders, seams locked", SimplifyParams { lock_borders: false, shared_locks: seam_locks.clone(), ..params.clone() }));
            stages.push(("open borders + permissive, seams locked", SimplifyParams { lock_borders: false, permissive: true, shared_locks: seam_locks.clone(), ..params.clone() }));
            // every seam vertex locked sets the floor (a door outline has ~700);
            // anchors every SEAM_ANCHOR_SPACING (about one pixel at the L3 switch distance) keep
            // the seam within the chord between anchors; coincident joins stay fully locked
            let src_seam: Vec<bool> = if seam.len() == shared.len() { seam.iter().zip(&shared).map(|(s, j)| *s && !*j).collect() } else { Vec::new() };
            if !src_seam.is_empty() {
                let thin = crate::seams::thin_seams(src, &src_seam, SEAM_ANCHOR_SPACING);
                let anchors: Vec<bool> = shared.iter().zip(&thin).map(|(a, b)| *a || *b).collect();
                stages.push(("open borders + permissive, seams anchored every 6 cm", SimplifyParams { lock_borders: false, permissive: true, shared_locks: anchors, ..params.clone() }));
            }
            stages.push(("open borders + permissive, seams within the level gap", SimplifyParams { lock_borders: false, permissive: true, shared_locks: seam_locks.clone(), shared_unlocked: true, ..params.clone() }));
        }
        if job.level >= 4 {
            // light-ID outlines may simplify at L4 (IDs stay exact per vertex)
            stages.push(("L4: light-ID and glass-tint outlines free", SimplifyParams { lock_borders: false, permissive: true, shared_locks: seam_locks.clone(), shared_unlocked: true, id_locks: false, alpha_data_materials: Vec::new(), prune: true, ..params.clone() }));
        }
        if job.allow_sloppy && !is_hull {
            // sloppy clustering is error-bounded (default 2 % of the part's extent)
            let e = job.max_error.unwrap_or(SLOPPY_MAX_ERROR);
            stages.push(("sloppy", SimplifyParams { sloppy: true, max_error: e, ..params.clone() }));
            if job.level >= 4 {
                stages.push(("permissive, joins within 5 cm", SimplifyParams { permissive: true, lock_borders: false, shared_unlocked: true, ..params.clone() }));
                stages.push(("sloppy, joins within 5 cm", SimplifyParams { sloppy: true, max_error: e, shared_unlocked: true, ..params.clone() }));
            }
        }
        for (name, p) in stages {
            let o = simplify_mesh_ids(src, ids.as_deref(), &p)?;
            // join guarantee: L1/L2 never lose a join vertex; L3 may open a join by at most
            // L3_JOIN_GAP, L4 by L4_JOIN_GAP (sub-pixel at their switch distances; reported)
            let tol = match job.level {
                3 => L3_JOIN_GAP,
                4 => L4_JOIN_GAP,
                _ => 0.0,
            };
            let joins_ok = o.crack.shared_moved == 0 || o.crack.shared_max_gap <= tol + 1e-4;
            if joins_ok && o.mesh.triangle_count() < out.mesh.triangle_count() {
                out = o;
                stage = name;
            }
            if near(out.mesh.triangle_count()) {
                break;
            }
        }
    }
    if stage != "strict" {
        warnings.push(format!("{} L{}: {stage} ({} triangles for target {}, error {:.3} m)", pp.name, job.level, out.mesh.triangle_count(), job.target, out.error));
    }
    let mut floor = None;
    if !near(out.mesh.triangle_count()) {
        // plain-words reason: what is held fixed
        let n_join = shared.iter().filter(|x| **x).count();
        let n_seam = seam.iter().zip(&shared).filter(|(s, j)| **s && !**j).count();
        let mats: std::collections::BTreeSet<usize> = src.submeshes.iter().map(|s| s.material).collect();
        let mut why: Vec<String> = Vec::new();
        if job.level <= 2 {
            why.push(format!("the {:.0} cm quality limit of L{} (every open edge kept so no gap can open)", LEVEL_ERROR_CAP[job.level as usize] * 100.0, job.level));
        } else {
            if is_hull {
                why.push(format!("one closed body shell of {} parts (inside removed, windows made opaque)", job.hull.len()));
            }
            if n_join > 0 {
                why.push(format!("{n_join} vertices welded to neighbouring parts"));
            }
            if n_seam > 0 && job.level == 3 {
                why.push(format!("{n_seam} edge vertices touching other parts (kept so no gap opens)"));
            }
            if mats.len() > 3 {
                why.push(format!("{} materials (each material border is kept)", mats.len()));
            }
            if ids.is_some() && job.level == 3 {
                why.push("light-ID regions kept exact".into());
            }
            why.push(format!("{:.0} cm quality limit", if is_hull { HULL_ERROR_CAP } else { LEVEL_ERROR_CAP[job.level.min(4) as usize] } * 100.0));
        }
        floor = Some(why.join(", "));
        warnings.push(format!("{} L{}: stopped at {} triangles for target {} ({})", pp.name, job.level, out.mesh.triangle_count(), job.target, floor.as_deref().unwrap_or("")));
    }
    if is_hull {
        warnings.push(format!("{} L4: hull of {} parts ({} -> {} triangles)", pp.name, job.hull.len(), src.triangle_count(), out.mesh.triangle_count()));
    }
    if out.material_mismatch > 0 {
        warnings.push(format!("{} L{}: {} triangles span two materials (sloppy)", pp.name, job.level, out.material_mismatch));
    }
    let new_ids = ids.as_ref().map(|i| remap_ids(i, &out.vertex_map));
    Ok(Done { mesh: out.mesh, ids: new_ids, error: out.error, crack: out.crack, warnings, floor })
}

/// Size of one 1080p pixel (60 degree view) at the distances where L2, L3 and L4 take over (25 m,
/// 60 m and 120 m, metres).
pub const FAR_PIXEL: [f32; 5] = [0.0, 0.0, 0.027, 0.064, 0.128];

/// Generator recorded in an auto LOD. L1 still comes from version 2, so projects keep it; L3 / L4
/// are reduced as one surface since version 3, and L2 with them.
pub fn generator_of(level: u8) -> u32 {
    if level >= 2 {
        GENERATOR_VERSION
    } else {
        2
    }
}

/// Is this part reduced together with the rest of the car at `level` ([`crate::far`])? Parts that
/// are already up to date still take part (they are not written): the outcome of one part depends
/// on its neighbours, and this way a part generated again fits the ones that stayed.
fn in_far(plan: &LodPlan, part: usize, l: &PartLevelPlan) -> bool {
    let pp = &plan.parts[part];
    let on = match l.level {
        // lamps, sirens and glass are close enough to be looked at: made as ever, then left alone.
        // So are extras and light bars: they carry the sirens and are sewn to nothing anyway
        2 => !matches!(pp.category, PartCategory::Lights | PartCategory::Emissive | PartCategory::Glass | PartCategory::Extra) && !["lightbar", "siren"].iter().any(|n| pp.bone.contains(n)),
        3 => plan.options.l3_no_interior,
        4 => plan.options.l4_hull,
        _ => false,
    };
    on && pp.category != PartCategory::Wheel && matches!(l.action, LodAction::Auto { .. }) && !plan.rules.excluded(&pp.name) && (l.write || matches!(l.existing, Existing::Auto { .. })) && plan.rules.rule(&pp.name, pp.category, l.level).max_error.is_none()
}

/// One level of the far parts.
#[derive(Default)]
struct Far {
    /// `(plan part, result)`
    done: Vec<(usize, Done)>,
    /// Per plan part the L0 triangles that can be seen (empty = part not in here).
    seen: Vec<Vec<bool>>,
    /// Per plan part how wide its seams are now ([`crate::seams::opening`]).
    seams: Vec<Option<Vec<f32>>>,
}

/// What stands finished at L2 while the rest of the car is reduced ([`crate::far::FarPart::stays`]).
#[derive(Default)]
struct Stays {
    /// `(plan part, mesh, GTA IDs)`: whole parts.
    parts: Vec<(usize, Mesh, Option<Vec<u32>>)>,
    /// Glass and lamp faces of the parts that are reduced.
    faces: Vec<(usize, Mesh, Option<Vec<u32>>)>,
    /// Triangles these need beyond their own targets; the rest of the car makes up for them.
    over: isize,
}

/// The submeshes of `m` with one of these materials, without the vertices they do not use.
fn only_materials(m: &Mesh, ids: Option<&[u32]>, mats: &[usize]) -> Option<(Mesh, Option<Vec<u32>>)> {
    let mut o = Mesh { indices: vec![], submeshes: vec![], ..m.clone() };
    let mut from: Vec<u32> = vec![];
    let mut to = vec![u32::MAX; m.positions.len()];
    for s in m.submeshes.iter().filter(|s| s.count > 0 && mats.contains(&s.material)) {
        o.submeshes.push(upfit_scene::SubMesh { start: o.indices.len() as u32, ..*s });
        for &v in &m.indices[s.start as usize..(s.start + s.count) as usize] {
            if to[v as usize] == u32::MAX {
                to[v as usize] = from.len() as u32;
                from.push(v);
            }
            o.indices.push(to[v as usize]);
        }
    }
    if o.indices.is_empty() {
        return None;
    }
    fn pick<T: Copy>(v: &[T], from: &[u32]) -> Vec<T> {
        from.iter().map(|i| v[*i as usize]).collect()
    }
    o.positions = pick(&m.positions, &from);
    o.normals = m.normals.as_ref().map(|n| pick(n, &from));
    o.tangents = m.tangents.as_ref().map(|n| pick(n, &from));
    o.uvs = m.uvs.iter().map(|u| pick(u, &from)).collect();
    o.colors = m.colors.iter().map(|c| pick(c, &from)).collect();
    Some((o, ids.map(|i| remap_ids(i, &from))))
}

fn run_far(scene: &Scene, plan: &LodPlan, level: u8, stays: &mut Stays, ctl: &Control) -> Option<Far> {
    use crate::far::{simplify_far, Family, FarParams, FarPart};
    use PartCategory as C;
    let mut members: Vec<(usize, &PartLevelPlan)> = Vec::new();
    for (k, pp) in plan.parts.iter().enumerate() {
        members.extend(pp.lods.iter().filter(|l| l.level == level && in_far(plan, k, l)).map(|l| (k, l)));
    }
    let families: Vec<Family> = scene
        .materials
        .iter()
        .map(|m| {
            let s = m.shader.clone().unwrap_or_default().to_ascii_lowercase();
            if s.contains("emissive") {
                Family::Emissive
            } else if s.contains("glass") {
                Family::Glass
            } else if s.contains("paint") {
                Family::Paint
            } else {
                Family::Other
            }
        })
        .collect();
    let mesh_of = |k: usize| &scene.meshes[scene.nodes[plan.parts[k].l0_node].mesh.expect("part mesh")];
    // the part the dark filling goes into
    let body = (0..members.len()).filter(|i| plan.parts[members[*i].0].category == C::BodyShell).max_by_key(|i| (plan.parts[members[*i].0].l0_triangles, Reverse(*i)));
    let mut parts: Vec<FarPart> = members
        .iter()
        .map(|(k, l)| {
            let pp = &plan.parts[*k];
            let node = &scene.nodes[pp.l0_node];
            let (mesh, ids) = if l.hull.len() > 1 {
                hull_merge(scene, plan, &l.hull)
            } else {
                let m = mesh_of(*k).clone();
                let ids = prop(node, VERTEX_ID_PROP).and_then(decode_runs).filter(|v| v.len() == m.positions.len());
                (m, ids)
            };
            // what the user asked for, compared with the rule everybody starts from
            let usual = match crate::rules::default_rule(pp.category).levels[level as usize - 1].action {
                LodAction::Auto { weight } if weight > 0.0 => weight,
                _ => 1.0,
            };
            let weight = match l.action {
                LodAction::Auto { weight } => (weight / usual).clamp(0.05, 20.0),
                _ => 1.0,
            };
            let own = stays.faces.iter().position(|s| s.0 == *k).map(|i| stays.faces.swap_remove(i)).map(|(_, m, ids)| (m, ids));
            FarPart { mesh, ids, world: scene.world_transform(pp.l0_node), detachable: pp.category == C::Extra, opens: pp.category == C::Panel && !pp.bone.starts_with("wing"), lamp: matches!(pp.category, C::Lights | C::Emissive), weight, stays: own }
        })
        .collect();
    let (mut lo, mut hi) = (glam::Vec3::MAX, glam::Vec3::MIN);
    for p in &parts {
        for v in &p.mesh.positions {
            let q = p.world.transform_point3(glam::Vec3::from(*v));
            lo = lo.min(q);
            hi = hi.max(q);
        }
    }
    // a loose light bar or radio is no car: what is small is measured against the model too
    let pixel = FAR_PIXEL[level as usize].min((hi - lo).length() * 0.025).max(1e-4);
    let aims: usize = members.iter().map(|m| m.1.target).sum();
    let given: usize = parts.iter().filter_map(|p| p.stays.as_ref()).map(|s| s.0.triangle_count()).sum();
    // lamps and glass come first, but the body never pays more than a third for them: with half of
    // its share left, one of the measured cars opened up at the "Lighter" preset
    let target = (aims as isize - given as isize - stays.over).clamp(aims as isize * 2 / 3, aims as isize) as usize;
    let whole = std::mem::take(&mut stays.parts);
    for (k, mesh, ids) in &whole {
        let pp = &plan.parts[*k];
        let empty = Mesh { name: mesh.name.clone(), positions: vec![], normals: None, tangents: None, uvs: vec![], colors: vec![], indices: vec![], submeshes: vec![], source_id: None };
        parts.push(FarPart { mesh: empty, ids: None, world: scene.world_transform(pp.l0_node), detachable: pp.category == C::Extra, opens: false, lamp: false, weight: 1.0, stays: Some((mesh.clone(), ids.clone())) });
    }
    // the filling takes the trim most of the car uses, as the L4 windows do
    let mut trim: std::collections::BTreeMap<usize, u32> = Default::default();
    for (k, _) in &members {
        for s in &mesh_of(*k).submeshes {
            let name = scene.materials.get(s.material).and_then(|m| m.shader.clone()).unwrap_or_default().to_ascii_lowercase();
            if families.get(s.material) == Some(&Family::Other) && !name.is_empty() && !name.contains("badge") && !name.contains("decal") {
                *trim.entry(s.material).or_default() += s.count;
            }
        }
    }
    let core = trim.into_iter().max_by_key(|(m, c)| (*c, Reverse(*m))).map(|(m, _)| {
        let uv = members.iter().find_map(|(k, _)| {
            let x = mesh_of(*k);
            let s = x.submeshes.iter().find(|s| s.material == m && s.count > 0)?;
            x.uvs.first()?.get(x.indices[s.start as usize] as usize).copied()
        });
        (m, uv.unwrap_or([0.5; 2]))
    });
    // at L2 the cabin itself is there
    let core = body.zip(core).filter(|_| level > 2).map(|(b, (m, uv))| (b, m, uv));
    let prm = FarParams {
        target,
        pixel,
        weld: pixel * 0.03,
        stitch: pixel * 0.19,
        max_error: if level == 4 { HULL_ERROR_CAP } else { LEVEL_ERROR_CAP[level as usize] },
        hide: true,
        clear: level == 2,
        families,
        core,
    };
    let out = simplify_far(&parts, &prm, ctl.cancel)?;
    // the seams, as the car shows them
    let made = members.iter().map(|m| m.0).zip(out.parts.iter().map(|o| &o.mesh)).chain(whole.iter().map(|w| (w.0, &w.1)));
    let mut grids: Vec<_> = made.map(|(k, m)| Some(crate::seams::Finished::new(scene, plan.parts[k].l0_node, m))).collect();
    let mut from: Vec<Option<usize>> = vec![None; plan.parts.len()];
    for (i, (k, l)) in members.iter().enumerate() {
        from[*k] = Some(i);
        l.hull.iter().for_each(|m| from[*m] = Some(i));
    }
    whole.iter().enumerate().for_each(|(i, w)| from[w.0] = Some(members.len() + i));
    let nodes: Vec<usize> = plan.parts.iter().map(|p| p.l0_node).collect();
    let present: Vec<bool> = from.iter().map(|f| f.is_some()).collect();
    let near = crate::seams::seam_neighbours(scene, &nodes, &present, crate::seams::SEAM_DIST);
    let mut far = Far { done: vec![], seen: vec![Vec::new(); plan.parts.len()], seams: vec![None; plan.parts.len()] };
    for (i, ((k, l), o)) in members.iter().zip(out.parts).enumerate() {
        let (pp, m) = (&plan.parts[*k], mesh_of(*k));
        let mut warnings = Vec::new();
        let mut crack = CrackMetric::default();
        if l.hull.len() > 1 {
            warnings.push(format!("{} L4: hull of {} parts ({} triangles)", pp.name, l.hull.len(), o.mesh.triangle_count()));
        } else {
            let u = used_vertices(m, &o.used);
            let w = scene.world_transform(pp.l0_node);
            let mut own = grids[i].take().expect("put back below");
            let mut wide = Vec::new();
            for v in (0..m.positions.len()).filter(|v| u[*v]) {
                let Some((j, before)) = near[*k][v] else { continue };
                let Some(j) = from[j].filter(|j| *j != i) else { continue };
                let d = crate::seams::opening(w.transform_point3(glam::Vec3::from(m.positions[v])), before, &mut own, grids[j].as_mut().expect("another part"), FAR_PIXEL[level as usize] * 2.0);
                wide.push(d);
                if before <= SHARED_EPS {
                    crack.shared_vertices += 1;
                    crack.shared_moved += (d > 0.005) as usize;
                    crack.shared_max_gap = crack.shared_max_gap.max(d);
                }
            }
            grids[i] = Some(own);
            far.seen[*k] = o.used;
            far.seams[*k] = Some(wide);
        }
        let floor = out.floor.as_ref().filter(|_| o.mesh.triangle_count() as f32 > l.target as f32 * 1.25 + 2.0).cloned();
        far.done.push((*k, Done { mesh: o.mesh, ids: o.ids, error: o.error, crack, warnings, floor }));
    }
    Some(far)
}

/// Undo / journal label: names up to three parts, so "Where you left off" can say which.
/// More than that gives their number.
fn edit_label(plan: &LodPlan, parts: &[PartReport]) -> String {
    let mut names: Vec<&str> = vec![];
    for p in parts.iter().filter(|p| p.node.is_some()) {
        if !names.contains(&p.name.as_str()) {
            names.push(&p.name);
        }
    }
    match names.len() {
        1..=3 => format!("Generated LODs of {}", names.join(", ")),
        0 => format!("Auto-LOD ({}, {})", plan.preset.label(), plan.class),
        n => format!("Generated LODs of {n} parts"),
    }
}

#[cfg(test)]
#[test]
fn the_label_names_up_to_three_parts() {
    let plan = LodPlan { class: "all".into(), preset: crate::Preset::VanillaLike, options: Default::default(), rules: Default::default(), levels: vec![], parts: vec![], warnings: vec![] };
    let r = |n: &str, l: u8| PartReport { name: n.into(), level: l, category: PartCategory::Panel, action: LodAction::Keep, source_triangles: 1, target: 1, triangles: 1, vertices: 1, max_error: 0.0, crack: CrackMetric::default(), node: Some(0), warnings: vec![], floor: None };
    assert_eq!(edit_label(&plan, &[r("bonnet", 1), r("bonnet", 2), r("boot", 1)]), "Generated LODs of bonnet, boot");
    assert_eq!(edit_label(&plan, &[r("a", 1), r("b", 1), r("c", 1), r("d", 1)]), "Generated LODs of 4 parts");
    assert_eq!(edit_label(&plan, &[]), "Auto-LOD (Vanilla-like, all)");
}

/// Run the plan: decimate every part x level that the plan writes and build ONE [`SceneEdit`]
/// that removes the replaced auto (or, with `overwrite_manual`, manual) LOD nodes and appends the
/// new ones. Pure (the scene is not modified); call it on a worker thread.
pub fn compute_lods(scene: &Scene, plan: &LodPlan, ctl: &Control) -> Result<LodGeneration, LodError> {
    if plan.options.compound {
        if let Some(pre) = compound_first(scene, plan, ctl)? {
            let mut options = plan.options.clone();
            options.compound = false;
            options.rules = Some(pre.rules);
            let plan = plan_lods(&pre.scene, &options)?;
            let mut gen = compute_plain(&pre.scene, &plan, ctl)?;
            let mut edits = pre.edits;
            edits.push(gen.edit);
            gen.edit = SceneEdit::Batch { label: edit_label(&plan, &gen.result.parts), edits };
            gen.result.compounds = pre.converted;
            gen.result.warnings.extend(pre.warnings);
            return Ok(gen);
        }
    }
    compute_plain(scene, plan, ctl)
}

struct CompoundFirst {
    scene: Scene,
    edits: Vec<SceneEdit>,
    rules: LodRules,
    converted: Vec<String>,
    warnings: Vec<String>,
}

/// Convert to Compound on every plain mesh part the plan writes a LOD for, with the
/// same command a user runs by hand. A part it refuses keeps name-suffixed LODs, with a warning.
fn compound_first(scene: &Scene, plan: &LodPlan, ctl: &Control) -> Result<Option<CompoundFirst>, LodError> {
    use upfit_scene::edit_rig::RigEdit;
    let ps = parts(scene);
    let todo: Vec<usize> = plan
        .parts
        .iter()
        .filter(|pp| pp.lods.iter().any(|l| l.write && !l.action.is_drop()))
        .filter(|pp| ps.iter().any(|p| p.l0 == pp.l0_node && !p.compound))
        .map(|pp| pp.l0_node)
        .collect();
    if todo.is_empty() {
        return Ok(None);
    }
    let mut out = CompoundFirst { scene: scene.clone_without_textures(), edits: vec![], rules: plan.rules.clone(), converted: vec![], warnings: vec![] };
    for node in todo {
        if ctl.cancelled() {
            return Err(LodError::Cancelled);
        }
        let old = scene.nodes[node].name.clone();
        // `badge_L0` gives the part `badge`, not `badge_L0` with a slot `badge_L0_L0`
        let base = if name_level(&old) == Some(0) { old.trim()[..old.trim().len() - 3].trim_end().to_string() } else { old.clone() };
        let taken = base != old && out.scene.nodes.iter().any(|n| n.name.eq_ignore_ascii_case(&base));
        let mut edits = Vec::new();
        if base != old && !base.is_empty() && !taken {
            edits.push(SceneEdit::Rig(Box::new(RigEdit::Rename { node, from: old.clone(), to: base.clone() })));
            edits[0].apply(&mut out.scene).map_err(|e| LodError::Invalid(e.0))?;
        }
        match upfit_mesh::compound::convert_to_compound(&out.scene, node, &Default::default()) {
            Ok(e) => {
                e.apply(&mut out.scene).map_err(|e| LodError::Invalid(e.0))?;
                edits.push(e);
                out.edits.append(&mut edits);
                out.converted.push(base);
                // overrides are keyed by the L0 mesh's name
                let new = out.scene.nodes[node].name.clone();
                if new != old {
                    if let Some(o) = out.rules.parts.remove(&old) {
                        out.rules.parts.insert(new, o);
                    }
                }
            }
            Err(e) => {
                for x in edits.iter().rev() {
                    x.invert().apply(&mut out.scene).map_err(|e| LodError::Invalid(e.0))?;
                }
                out.warnings.push(format!("{old} stays a plain mesh, its LODs become separate parts: {e}"));
            }
        }
    }
    if out.converted.is_empty() {
        return Ok(None);
    }
    // the project remembers overrides by name too
    if scene.prop(PROP_RULES).is_some() && out.rules != plan.rules {
        if let Some(e) = rules_edit(&out.scene, &out.rules) {
            e.apply(&mut out.scene).map_err(|e| LodError::Invalid(e.0))?;
            out.edits.push(e);
        }
    }
    Ok(Some(out))
}

/// L2: what the parts reduced together have to fit. Whole parts that were made on their own, are up
/// to date or are hand-made, and the glass and lamp faces inside the others, made as ever.
fn l2_stays(scene: &Scene, plan: &LodPlan, ps: &[Part], jobs: &[Job], results: &[std::sync::Mutex<Option<Result<Done, LodError>>>], protected: &[usize], run: &(dyn Fn(&Job) -> Result<Done, LodError> + Sync)) -> Result<Stays, LodError> {
    let mut out = Stays::default();
    let mut mixed: Vec<Job> = vec![];
    for (k, pp) in plan.parts.iter().enumerate() {
        let Some(l) = pp.lods.iter().find(|l| l.level == 2) else { continue };
        if in_far(plan, k, l) {
            let m = &scene.meshes[scene.nodes[pp.l0_node].mesh.expect("part mesh")];
            if m.submeshes.iter().any(|s| s.count > 0 && protected.contains(&s.material)) {
                mixed.push(Job { part: k, level: 2, action: l.action, target: l.target, max_error: None, allow_sloppy: false, hull: vec![] });
            }
            continue;
        }
        let (mesh, ids) = if l.write {
            // nothing there: dropped by a rule
            let Some(i) = jobs.iter().position(|j| j.part == k && j.level == 2) else { continue };
            let r = results[i].lock().unwrap();
            let d = match r.as_ref() {
                Some(Ok(d)) => d,
                Some(Err(e)) => return Err(LodError::Invalid(e.to_string())),
                None => return Err(LodError::Cancelled),
            };
            (d.mesh.clone(), d.ids.clone())
        } else {
            let Some(n) = ps.iter().find(|p| p.l0 == pp.l0_node).and_then(|p| p.slots[2]) else { continue };
            // a hand-made level may stand on its own axis: bring it to that of its L0
            let mut m = scene.meshes[scene.nodes[n].mesh.expect("slot mesh")].clone();
            let x = scene.world_transform(pp.l0_node).inverse() * scene.world_transform(n);
            if !x.abs_diff_eq(glam::Mat4::IDENTITY, 1e-6) {
                m.positions.iter_mut().for_each(|p| *p = x.transform_point3(glam::Vec3::from(*p)).to_array());
            }
            (m, None)
        };
        if l.write || matches!(l.existing, Existing::Auto { .. }) {
            out.over += mesh.triangle_count() as isize - l.target as isize;
        }
        // a wheel turns: nothing is fitted to it
        if pp.category != PartCategory::Wheel {
            out.parts.push((k, mesh, ids));
        }
    }
    let made: Vec<Result<Done, LodError>> = std::thread::scope(|s| {
        let hs: Vec<_> = mixed.iter().map(|j| s.spawn(move || run(j))).collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (j, d) in mixed.iter().zip(made) {
        let d = d?;
        out.faces.extend(only_materials(&d.mesh, d.ids.as_deref(), protected).map(|(m, ids)| (j.part, m, ids)));
    }
    Ok(out)
}

fn compute_plain(scene: &Scene, plan: &LodPlan, ctl: &Control) -> Result<LodGeneration, LodError> {
    let t0 = Instant::now();
    // the plan must describe this scene
    for pp in &plan.parts {
        if pp.l0_node >= scene.nodes.len() || scene.nodes[pp.l0_node].name != pp.name || part_hash(scene, pp.l0_node) != pp.l0_hash {
            return Err(LodError::Invalid(format!("plan is out of date for part '{}': re-plan", pp.name)));
        }
    }
    let ps = parts(scene);
    let rules = &plan.rules;
    let mut jobs: Vec<Job> = Vec::new();
    for (k, pp) in plan.parts.iter().enumerate() {
        for l in &pp.lods {
            if l.write && !l.action.is_drop() {
                let rule = rules.rule(&pp.name, pp.category, l.level);
                jobs.push(Job { part: k, level: l.level, action: l.action, target: l.target, max_error: rule.max_error, allow_sloppy: rule.allow_sloppy, hull: l.hull.clone() });
            }
        }
    }
    let protected = protected_materials(scene);
    // L3 / L4: most parts are reduced together, the jobs left over one by one
    let far_job: Vec<bool> = jobs.iter().map(|j| plan.parts[j.part].lods.iter().any(|l| l.level == j.level && in_far(plan, j.part, l))).collect();
    let alone = |lv: u8| jobs.iter().zip(&far_job).any(|(j, f)| j.level == lv && !f);
    // joins per level: only parts present at that level can crack against each other
    let far_at = |lv: u8| jobs.iter().zip(&far_job).any(|(j, f)| j.level == lv && *f);
    let shared: Vec<Vec<Vec<bool>>> = (0..5u8).map(|lv| if !(alone(lv) || lv == 2 && far_at(2)) { vec![Vec::new(); plan.parts.len()] } else { shared_vertices(scene, plan, lv) }).collect();
    // seam vertices: only L3 locks them in an open-border stage (L1, and at L2 the
    // parts made on their own, lock every open border; L4 trades them within L4_JOIN_GAP)
    let seam: Vec<Vec<Vec<bool>>> = (0..5u8)
        .map(|lv| if lv == 3 && alone(3) { level_seams(scene, plan, lv) } else { vec![Vec::new(); plan.parts.len()] })
        .collect();
    let mut outside: Vec<Vec<bool>> = if plan.options.l3_no_interior && alone(3) { l3_outside(scene, plan, &protected) } else { vec![Vec::new(); plan.parts.len()] };
    let total = jobs.len();
    let done_count = std::sync::atomic::AtomicUsize::new(0);
    let t_simp = Instant::now();
    // deterministic parallelism: fixed job order, results stored by index
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16);
    let next = [std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0)];
    let results: Vec<std::sync::Mutex<Option<Result<Done, LodError>>>> = (0..total).map(|_| std::sync::Mutex::new(None)).collect();
    let tick = |part: usize| {
        let d = done_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        ctl.report(&Progress { done: d, total, stage: plan.parts[part].name.clone() });
    };
    let far_out: [std::sync::Mutex<Far>; 3] = Default::default();
    let run = |j: &Job| run_job(scene, plan, j, &protected, &shared[j.level as usize][j.part], &seam[j.level as usize][j.part], if j.level == 3 { &outside[j.part] } else { &[] });
    // the parts reduced on their own, those of L2 first of all: the rest of L2 is fitted to them
    let alone_now = |level2: bool| loop {
        let i = next[level2 as usize].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if i >= total || ctl.cancelled() {
            return;
        }
        if far_job[i] || level2 != (jobs[i].level == 2) {
            continue;
        }
        let r = run(&jobs[i]);
        *results[i].lock().unwrap() = Some(r);
        tick(jobs[i].part);
    };
    let far_now = |lv: u8, stays: &mut Stays| {
        let Some(mut far) = run_far(scene, plan, lv, stays, ctl) else { return };
        for (part, d) in std::mem::take(&mut far.done) {
            // parts that only took part as neighbours have no job
            if let Some(i) = jobs.iter().position(|j| j.part == part && j.level == lv) {
                *results[i].lock().unwrap() = Some(Ok(d));
                tick(part);
            }
        }
        *far_out[lv as usize - 2].lock().unwrap() = far;
    };
    let workers = threads.min(total.max(1));
    std::thread::scope(|sc| {
        let (alone_now, far_now, far_at, far_job) = (&alone_now, &far_now, &far_at, &far_job);
        let (run, results, jobs, ps, protected) = (&run, &results, &jobs, &ps, &protected);
        for lv in [3u8, 4] {
            if far_at(lv) {
                sc.spawn(move || far_now(lv, &mut Stays::default()));
            }
        }
        sc.spawn(move || {
            std::thread::scope(|s| (0..workers).for_each(|_| { s.spawn(move || alone_now(true)); }));
            if far_at(2) && !ctl.cancelled() {
                match l2_stays(scene, plan, ps, jobs, results, protected, run) {
                    Ok(mut stays) => far_now(2, &mut stays),
                    // the first of the parts that now stay without a result tells why
                    Err(e) => *results[(0..total).find(|i| jobs[*i].level == 2 && far_job[*i]).expect("asked above")].lock().unwrap() = Some(Err(e)),
                }
            }
        });
        for _ in 0..workers {
            sc.spawn(move || alone_now(false));
        }
    });
    if ctl.cancelled() {
        return Err(LodError::Cancelled);
    }
    let mut outs: Vec<Done> = Vec::with_capacity(total);
    for r in results {
        outs.push(r.into_inner().unwrap().ok_or(LodError::Cancelled)??);
    }
    let [far2, far3, far4] = far_out.map(|m| m.into_inner().unwrap());
    for (o, s) in outside.iter_mut().zip(&far3.seen) {
        if !s.is_empty() {
            *o = s.clone();
        }
    }
    let simplify_ms = t_simp.elapsed().as_secs_f64() * 1e3;

    // ---- the edit
    let t_edit = Instant::now();
    let mut remove: Vec<LodNodeEntry> = Vec::new();
    for (k, pp) in plan.parts.iter().enumerate() {
        let part = ps.iter().find(|p| p.l0 == pp.l0_node).ok_or_else(|| LodError::Invalid(format!("part '{}' not found", pp.name)))?;
        let _ = k;
        for l in &pp.lods {
            if !l.write {
                continue;
            }
            if let Some(n) = part.slots[l.level as usize] {
                let node = &scene.nodes[n];
                let parent = node.parent.expect("slot node has a parent");
                let mut c = node.clone();
                c.parent = None;
                c.children.clear();
                let mi = node.mesh.expect("slot node has a mesh");
                remove.push(LodNodeEntry { index: n, parent, pos: scene.nodes[parent].children.iter().position(|&x| x == n).unwrap(), node: c, mesh_index: mi, mesh: scene.meshes[mi].clone() });
            }
        }
    }
    // post-removal coordinates: node / mesh index maps
    let removed_nodes: std::collections::BTreeSet<usize> = remove.iter().map(|e| e.index).collect();
    let n_after = scene.nodes.len() - removed_nodes.len();
    let m_after = scene.meshes.len() - remove.len();
    let after_idx = |i: usize| i - removed_nodes.range(..i).count();
    // simulated child lists after removal (by pre-edit node index; new nodes as usize::MAX - k)
    let mut child_lists: std::collections::BTreeMap<usize, Vec<(usize, Option<(usize, u8)>)>> = std::collections::BTreeMap::new();
    let mut insert: Vec<LodNodeEntry> = Vec::new();
    let mut part_reports = Vec::new();
    let mut ji = 0;
    let mut new_k = 0usize;
    // jobs are in (part, level) order; walk them alongside the plan
    for (k, pp) in plan.parts.iter().enumerate() {
        let part = ps.iter().find(|p| p.l0 == pp.l0_node).unwrap();
        let l0n = &scene.nodes[pp.l0_node];
        for l in &pp.lods {
            if !l.write || l.action.is_drop() {
                if l.write && l.action.is_drop() {
                    part_reports.push(PartReport { name: pp.name.clone(), level: l.level, category: pp.category, action: l.action, source_triangles: pp.l0_triangles, target: 0, triangles: 0, vertices: 0, max_error: 0.0, crack: CrackMetric::default(), node: None, warnings: vec![], floor: None });
                }
                continue;
            }
            let job = &jobs[ji];
            debug_assert!(job.part == k && job.level == l.level);
            let d = &outs[ji];
            ji += 1;
            let parent = part.parent;
            // node
            let name = lod_name(&l0n.name, l.level);
            let mut node = Node::new(name.clone(), NodeKind::Mesh);
            node.local = l0n.local;
            node.stored_matrix = l0n.stored_matrix;
            node.lod = l0n.lod.map(|_| LodSlot::from_mask(1 << l.level));
            node.flags = l0n.flags;
            if let Some(ids) = &d.ids {
                node.props.push((VERTEX_ID_PROP.into(), encode_runs(ids)));
            }
            let info = AutoLodInfo { generator: generator_of(l.level), level: l.level, source: l0n.name.clone(), l0_hash: pp.l0_hash.clone(), action: l.action, target: l.target, accepted: false, error: d.error, no_interior: l.level == 3 && plan.options.l3_no_interior };
            node.props.push((PROP_AUTO.into(), info.to_prop()));
            let mut mesh = d.mesh.clone();
            mesh.name = name.clone();
            mesh.source_id = None;
            // child position: after the part's highest lower-level slot, else after its L0
            let list = child_lists.entry(parent).or_insert_with(|| {
                scene.nodes[parent].children.iter().filter(|c| !removed_nodes.contains(c)).map(|&c| (c, None)).collect()
            });
            let level_of = |e: &(usize, Option<(usize, u8)>)| -> Option<u8> {
                match e.1 {
                    Some((pk, lv)) if pk == k => Some(lv),
                    Some(_) => None,
                    None => (0..5u8).find(|&q| part.slots[q as usize] == Some(e.0)),
                }
            };
            let at = list.iter().rposition(|e| level_of(e).is_some_and(|q| q < l.level)).map(|p| p + 1).unwrap_or(list.len());
            list.insert(at, (usize::MAX - new_k, Some((k, l.level))));
            insert.push(LodNodeEntry { index: n_after + new_k, parent: usize::MAX, pos: usize::MAX, node, mesh_index: m_after + new_k, mesh });
            part_reports.push(PartReport {
                name: pp.name.clone(),
                level: l.level,
                category: pp.category,
                action: l.action,
                source_triangles: pp.l0_triangles,
                target: l.target,
                triangles: d.mesh.triangle_count(),
                vertices: d.mesh.vertex_count(),
                max_error: d.error,
                crack: d.crack,
                node: Some(n_after + new_k),
                warnings: d.warnings.clone(),
                floor: d.floor.clone(),
            });
            new_k += 1;
        }
    }
    // final parent indices + child positions
    for (parent, list) in &child_lists {
        for (pos, e) in list.iter().enumerate() {
            if new_k > 0 && e.0 > usize::MAX - new_k {
                let k = usize::MAX - e.0;
                insert[k].parent = after_idx(*parent);
                insert[k].pos = pos;
            }
        }
    }
    let build_edit_ms = t_edit.elapsed().as_secs_f64() * 1e3;

    // ---- report
    let mut result = LodResult { added: insert.len(), replaced: 0, manual_replaced: 0, ..Default::default() };
    for e in &remove {
        if auto_info(&scene.nodes[e.index]).is_some() {
            result.replaced += 1;
        } else {
            result.manual_replaced += 1;
        }
    }
    for lp in &plan.levels {
        let li = lp.level as usize;
        let (mut tb, mut vb, mut ta, mut va) = (0, 0, 0, 0);
        let mut max_error = 0.0f32;
        let mut crack = CrackMetric::default();
        let mut dropped = Vec::new();
        let mut seen = std::collections::BTreeMap::<&str, usize>::new();
        let mut kept_tris = 0usize;
        for (k, pp) in plan.parts.iter().enumerate() {
            let part = ps.iter().find(|p| p.l0 == pp.l0_node).unwrap();
            let before = part.slots[li];
            if let Some(n) = before {
                tb += tris_of(scene, n);
                vb += verts_of(scene, n);
            }
            let Some(pl) = pp.lods.iter().find(|x| x.level == lp.level) else {
                if let Some(n) = before {
                    ta += tris_of(scene, n);
                    va += verts_of(scene, n);
                }
                continue;
            };
            if !pl.write {
                if let Some(n) = before {
                    ta += tris_of(scene, n);
                    va += verts_of(scene, n);
                    kept_tris += tris_of(scene, n);
                }
                continue;
            }
            if pl.action.is_drop() {
                dropped.push(pp.name.clone());
                continue;
            }
            // parts can share a name (e.g. per-wheel `wheel_L0` under each wheel bone): take the
            // n-th written report of that name, not always the first
            let nth = seen.entry(pp.name.as_str()).or_insert(0usize);
            let found = part_reports.iter().filter(|r| r.name == pp.name && r.level == lp.level && r.node.is_some()).nth(*nth);
            *nth += 1;
            if let Some(r) = found {
                ta += r.triangles;
                va += r.vertices;
                max_error = max_error.max(r.max_error);
                crack.border_vertices += r.crack.border_vertices;
                crack.moved += r.crack.moved;
                crack.max_gap = crack.max_gap.max(r.crack.max_gap);
                crack.shared_vertices += r.crack.shared_vertices;
                crack.shared_moved += r.crack.shared_moved;
                crack.shared_max_gap = crack.shared_max_gap.max(r.crack.shared_max_gap);
            }
            let _ = k;
        }
        for pp in &plan.parts {
            if pp.lods.iter().any(|x| x.level == lp.level && !x.write && x.action.is_drop() && matches!(x.existing, Existing::None)) {
                dropped.push(pp.name.clone());
            }
        }
        dropped.sort();
        dropped.dedup();
        let mut warnings: Vec<String> = part_reports.iter().filter(|r| r.level == lp.level).flat_map(|r| r.warnings.clone()).collect();
        if lp.target > 0 && (ta as f32) > lp.target as f32 * 1.25 {
            warnings.push(format!("L{}: {} triangles, {:.0} % over the target {}", lp.level, ta, (ta as f32 / lp.target as f32 - 1.0) * 100.0, lp.target));
        }
        let (seams, seams_kept) = level_seam_gap(scene, plan, &ps, &jobs, &outs, lp.level, &outside, match lp.level { 2 => &far2.seams, 3 => &far3.seams, 4 => &far4.seams, _ => &[] });
        let mut floors: Vec<FloorPart> = part_reports
            .iter()
            .filter(|r| r.level == lp.level)
            .filter_map(|r| r.floor.as_ref().map(|w| FloorPart { name: r.name.clone(), triangles: r.triangles, target: r.target, why: w.clone() }))
            .collect();
        floors.sort_by_key(|f| std::cmp::Reverse(f.triangles.saturating_sub(f.target)));
        floors.truncate(8);
        if kept_tris > 0 && lp.target > 0 && ta as f32 > lp.target as f32 * 1.25 {
            floors.push(FloorPart {
                name: "(hand-made LODs kept)".into(),
                triangles: kept_tris,
                target: 0,
                why: "existing hand-made LODs at this level are kept as they are; tick 'Replace hand-made LODs' (CLI --overwrite-manual) to regenerate them".into(),
            });
        }
        result.levels.push(LevelReport {
            level: lp.level,
            triangles_before: tb,
            triangles_after: ta,
            vertices_before: vb,
            vertices_after: va,
            target: lp.target,
            vanilla_median: lp.vanilla_median,
            max_error,
            crack,
            seams,
            seams_kept,
            floors,
            dropped_parts: dropped,
            warnings,
        });
    }
    result.warnings = result.levels.iter().flat_map(|l| l.warnings.clone()).collect();
    result.parts = part_reports;
    let label = edit_label(plan, &result.parts);
    // record intentional drops on the L0 node (health does not report them as missing)
    let mut prop_edits = Vec::new();
    for pp in &plan.parts {
        let node = &scene.nodes[pp.l0_node];
        let cur = prop(node, PROP_DROPPED).map(str::to_string);
        let mut lv: std::collections::BTreeSet<u8> = cur.as_deref().unwrap_or("").split(',').filter_map(|x| x.trim().parse().ok()).collect();
        for l in &pp.lods {
            let dropped = l.action.is_drop() && (l.write || matches!(l.existing, Existing::None));
            if dropped {
                lv.insert(l.level);
            } else {
                lv.remove(&l.level);
            }
        }
        let to = (!lv.is_empty()).then(|| lv.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
        if to != cur {
            prop_edits.push(SceneEdit::SetNodeProp { node: pp.l0_node, key: PROP_DROPPED.into(), from: cur, to });
        }
    }
    let lod = SceneEdit::LodNodes(Box::new(LodNodesEdit { label: label.clone(), remove, insert }));
    let edit = if prop_edits.is_empty() {
        lod
    } else {
        // the prop edits come first: they address pre-edit node indices
        prop_edits.push(lod);
        SceneEdit::Batch { label, edits: prop_edits }
    };
    result.timings = Timings { plan_ms: 0.0, simplify_ms, build_edit_ms, apply_ms: 0.0, total_ms: t0.elapsed().as_secs_f64() * 1e3 };
    Ok(LodGeneration { edit, result })
}

/// Honest between-part seam gap at `level`: L0 seam vertices of every part that is
/// present (or merged into the L4 hull) vs the union of every LOD surface at that level.
fn level_seam_gap(scene: &Scene, plan: &LodPlan, ps: &[Part], jobs: &[Job], outs: &[Done], level: u8, outside: &[Vec<bool>], far: &[Option<Vec<f32>>]) -> (crate::seams::SeamGap, crate::seams::SeamGap) {
    let li = level as usize;
    let mut present = present_at(plan, level);
    let mut tris: Vec<[glam::Vec3; 3]> = Vec::new();
    for (k, pp) in plan.parts.iter().enumerate() {
        let pl = pp.lods.iter().find(|x| x.level == level);
        if let Some(pl) = pl {
            for &m in &pl.hull {
                present[m] = true;
            }
        }
        let written = pl.is_some_and(|l| l.write);
        if written {
            if let Some(ji) = jobs.iter().position(|j| j.part == k && j.level == level) {
                tris.extend(crate::seams::world_tris(scene, pp.l0_node, &outs[ji].mesh));
            }
        } else if let Some(n) = ps.iter().find(|p| p.l0 == pp.l0_node).and_then(|p| p.slots[li]) {
            let m = &scene.meshes[scene.nodes[n].mesh.expect("slot mesh")];
            tris.extend(crate::seams::world_tris(scene, n, m));
        }
    }
    let nodes: Vec<usize> = plan.parts.iter().map(|p| p.l0_node).collect();
    let seam = crate::seams::seam_vertices(scene, &nodes, &present, crate::seams::SEAM_DIST);
    // generated here (written, or merged into the L4 hull) vs kept (hand-made / earlier auto);
    // hull members are one mesh at L4: their seams with each other are inside it and the hull
    // drops the enclosed ones, so only the non-hull parts' seams are measured there
    let mut generated = vec![false; plan.parts.len()];
    let mut in_hull = vec![false; plan.parts.len()];
    for (k, pp) in plan.parts.iter().enumerate() {
        if let Some(pl) = pp.lods.iter().find(|x| x.level == level) {
            if pl.write {
                generated[k] = true;
                for &m in &pl.hull {
                    generated[m] = true;
                    in_hull[m] = true;
                }
            }
        }
    }
    let (mut pts, mut kept, mut wide) = (Vec::new(), Vec::new(), Vec::new());
    for (k, s) in seam.iter().enumerate() {
        if !present[k] || in_hull[k] {
            continue;
        }
        if let Some(Some(d)) = far.get(k).filter(|_| generated[k]) {
            wide.extend_from_slice(d);
            continue;
        }
        let w = scene.world_transform(nodes[k]);
        let m = &scene.meshes[scene.nodes[nodes[k]].mesh.expect("part mesh")];
        // L3 leaves the inside out on purpose: only edges that are still there can open
        let used = (level == 3 && generated[k] && !outside[k].is_empty()).then(|| used_vertices(m, &outside[k]));
        for (v, on) in s.iter().enumerate() {
            if *on && used.as_ref().is_none_or(|u| u[v]) {
                let p = w.transform_point3(glam::Vec3::from(m.positions[v]));
                if generated[k] {
                    pts.push(p);
                } else {
                    kept.push(p);
                }
            }
        }
    }
    let mut g = crate::metrics::SurfaceGrid::new(tris.clone());
    wide.extend(pts.iter().map(|p| g.distance_within(*p, 1.0).min(1.0)));
    let g = crate::seams::SeamGap::of(wide);
    let kg = crate::seams::seam_gap(&kept, tris);
    (g, kg)
}

/// True when a [`LodGeneration::edit`] changes nothing (re-run with everything up to date).
pub fn is_noop(e: &SceneEdit) -> bool {
    match e {
        SceneEdit::LodNodes(l) => l.remove.is_empty() && l.insert.is_empty(),
        SceneEdit::Batch { edits, .. } => edits.iter().all(is_noop),
        _ => false,
    }
}

/// [`compute_lods`] + journal the edit into the project as ONE undo step (nothing is journaled
/// when everything is up to date).
pub fn generate_lods(project: &mut Project, plan: &LodPlan, ctl: &Control) -> Result<LodResult, LodError> {
    let t0 = Instant::now();
    let gen = compute_lods(project.scene(), plan, ctl)?;
    let mut result = gen.result;
    if !is_noop(&gen.edit) {
        let ta = Instant::now();
        project.execute_scene_edit(&gen.edit)?;
        result.timings.apply_ms = ta.elapsed().as_secs_f64() * 1e3;
    }
    result.timings.total_ms = t0.elapsed().as_secs_f64() * 1e3;
    Ok(result)
}

// --------------------------------------------------------------- workflow --

/// Every auto LOD node of the scene with its stale state.
pub fn auto_lods(scene: &Scene) -> Vec<AutoLod> {
    let mut out = Vec::new();
    for (i, n) in scene.nodes.iter().enumerate() {
        let Some(info) = auto_info(n) else { continue };
        let sibs: &[usize] = match n.parent {
            Some(p) => &scene.nodes[p].children,
            None => &scene.roots,
        };
        let l0 = sibs.iter().copied().find(|&s| s != i && scene.nodes[s].name == info.source && scene.nodes[s].mesh.is_some() && auto_info(&scene.nodes[s]).is_none());
        let stale = match l0 {
            Some(l) => part_hash(scene, l) != info.l0_hash,
            None => true,
        };
        out.push(AutoLod { node: i, name: n.name.clone(), info, l0_node: l0, stale });
    }
    out
}

/// After a local-axis edit (`upfit_mesh::axis`), keep auto LODs that were fresh
/// that way: the edit re-expresses the L0 mesh (and the LOD meshes of the same part) in new axes
/// without moving anything in the world, so the generated LODs still match their L0, but the
/// recorded L0 hash (data + placement) no longer does. Returns `edit` with the recorded hashes
/// of those auto LODs updated inside the same undo step. Any other edit (or a failing one) is
/// returned unchanged, so a real geometry change still makes its LODs stale.
pub fn keep_fresh_after_axis_edit(before: &Scene, edit: SceneEdit) -> SceneEdit {
    if !upfit_scene::edit_axis::is_axis_edit(&edit) || !upfit_scene::edit_axis::only_affine_mesh_steps(&edit) {
        return edit;
    }
    let fresh: Vec<AutoLod> = auto_lods(before).into_iter().filter(|a| !a.stale && a.l0_node.is_some()).collect();
    if fresh.is_empty() {
        return edit;
    }
    let mut sim = before.clone_without_textures();
    if edit.apply(&mut sim).is_err() || sim.nodes.len() != before.nodes.len() {
        return edit;
    }
    let mut extra = Vec::new();
    for a in fresh {
        let h = part_hash(&sim, a.l0_node.unwrap());
        if h == a.info.l0_hash {
            continue;
        }
        let Some(old) = prop(&before.nodes[a.node], PROP_AUTO).map(str::to_string) else { continue };
        let mut info = a.info.clone();
        info.l0_hash = h;
        extra.push(SceneEdit::SetNodeProp { node: a.node, key: PROP_AUTO.into(), from: Some(old), to: Some(info.to_prop()) });
    }
    if extra.is_empty() {
        return edit;
    }
    match edit {
        SceneEdit::Batch { label, mut edits } => {
            edits.extend(extra);
            SceneEdit::Batch { label, edits }
        }
        e => {
            let label = e.label();
            let mut edits = vec![e];
            edits.extend(extra);
            SceneEdit::Batch { label, edits }
        }
    }
}

/// After a node copy (`upfit_mesh::copy`): every copied auto LOD is pointed at the
/// copy of its L0 (its recorded source name is rewritten, else it would show as orphaned), and
/// it stays fresh when the original was fresh (the L0 and its LODs were copied, mirrored and
/// moved together, so they still match). `pairs` = (original, copy) node indices, copies in the
/// numbering after the edit (`CopyOutcome::nodes`). Returns `edit` with those property changes
/// appended in the same undo step.
pub fn keep_fresh_after_copy(before: &Scene, edit: SceneEdit, pairs: &[(usize, usize)]) -> SceneEdit {
    let autos: Vec<AutoLod> = auto_lods(before).into_iter().filter(|a| pairs.iter().any(|p| p.0 == a.node)).collect();
    if autos.is_empty() {
        return edit;
    }
    let mut sim = before.clone_without_textures();
    if edit.apply(&mut sim).is_err() {
        return edit;
    }
    let copy_of = |o: usize| pairs.iter().find(|p| p.0 == o).map(|p| p.1);
    let mut extra = Vec::new();
    for a in autos {
        let (Some(c), Some(l0)) = (copy_of(a.node), a.l0_node.and_then(copy_of)) else { continue };
        let Some(old) = sim.nodes.get(c).and_then(|n| prop(n, PROP_AUTO)).map(str::to_string) else { continue };
        let mut info = a.info.clone();
        info.source = sim.nodes[l0].name.clone();
        if !a.stale {
            info.l0_hash = part_hash(&sim, l0);
        }
        let to = info.to_prop();
        if to != old {
            extra.push(SceneEdit::SetNodeProp { node: c, key: PROP_AUTO.into(), from: Some(old), to: Some(to) });
        }
    }
    if extra.is_empty() {
        return edit;
    }
    match edit {
        SceneEdit::Batch { label, mut edits } => {
            edits.extend(extra);
            SceneEdit::Batch { label, edits }
        }
        e => {
            let label = e.label();
            let mut edits = vec![e];
            edits.extend(extra);
            SceneEdit::Batch { label, edits }
        }
    }
}

/// Auto LODs whose L0 changed (content hash differs) or disappeared since generation.
pub fn stale_lods(scene: &Scene) -> Vec<StaleLod> {
    auto_lods(scene)
        .into_iter()
        .filter(|a| a.stale)
        .map(|a| StaleLod {
            node: a.node,
            name: a.name,
            level: a.info.level,
            source: a.info.source.clone(),
            l0_node: a.l0_node,
            recorded_hash: a.info.l0_hash.clone(),
            current_hash: a.l0_node.map(|l| part_hash(scene, l)),
        })
        .collect()
}

fn selected(scene: &Scene, sel: &LodSelection) -> Vec<AutoLod> {
    auto_lods(scene)
        .into_iter()
        .filter(|a| match sel {
            LodSelection::All => true,
            LodSelection::Node(n) => a.node == *n,
            LodSelection::Part { l0 } => a.l0_node == Some(*l0),
            LodSelection::Level(l) => a.info.level == *l,
            LodSelection::PartLevel { l0, level } => a.l0_node == Some(*l0) && a.info.level == *level,
        })
        .collect()
}

/// Edit marking the selected auto LODs accepted (reviewed). None = nothing to change.
pub fn accept_edit(scene: &Scene, sel: &LodSelection) -> Option<SceneEdit> {
    let edits: Vec<SceneEdit> = selected(scene, sel)
        .into_iter()
        .filter(|a| !a.info.accepted)
        .map(|a| {
            let from = prop(&scene.nodes[a.node], PROP_AUTO).map(str::to_string);
            let mut info = a.info.clone();
            info.accepted = true;
            SceneEdit::SetNodeProp { node: a.node, key: PROP_AUTO.into(), from, to: Some(info.to_prop()) }
        })
        .collect();
    (!edits.is_empty()).then(|| SceneEdit::Batch { label: format!("Accept {} auto LOD(s)", edits.len()), edits })
}

/// Edit removing the selected auto LODs (ONE undo step). None = nothing selected.
pub fn reject_edit(scene: &Scene, sel: &LodSelection) -> Option<SceneEdit> {
    let sel = selected(scene, sel);
    if sel.is_empty() {
        return None;
    }
    let remove: Vec<LodNodeEntry> = sel
        .iter()
        .map(|a| {
            let n = &scene.nodes[a.node];
            let parent = n.parent.expect("auto LOD has a parent");
            let mut c = n.clone();
            c.parent = None;
            c.children.clear();
            let mi = n.mesh.expect("auto LOD has a mesh");
            LodNodeEntry { index: a.node, parent, pos: scene.nodes[parent].children.iter().position(|&x| x == a.node).unwrap(), node: c, mesh_index: mi, mesh: scene.meshes[mi].clone() }
        })
        .collect();
    Some(SceneEdit::LodNodes(Box::new(LodNodesEdit { label: format!("Reject {} auto LOD(s)", remove.len()), remove, insert: Vec::new() })))
}

/// Accept on a project (journaled, one undo step). Returns the number of LODs changed.
pub fn accept_lods(project: &mut Project, sel: &LodSelection) -> Result<usize, LodError> {
    let Some(e) = accept_edit(project.scene(), sel) else { return Ok(0) };
    let n = match &e {
        SceneEdit::Batch { edits, .. } => edits.len(),
        _ => 1,
    };
    project.execute_scene_edit(&e)?;
    Ok(n)
}

/// Reject on a project (journaled, one undo step). Returns the number of LODs removed.
pub fn reject_lods(project: &mut Project, sel: &LodSelection) -> Result<usize, LodError> {
    let Some(e) = reject_edit(project.scene(), sel) else { return Ok(0) };
    let n = match &e {
        SceneEdit::LodNodes(l) => l.remove.len(),
        _ => 0,
    };
    project.execute_scene_edit(&e)?;
    Ok(n)
}

/// Edit storing `rules` in the scene prop [`PROP_RULES`] (None when unchanged).
pub fn rules_edit(scene: &Scene, rules: &LodRules) -> Option<SceneEdit> {
    let to = rules.to_json();
    let from = scene.prop(PROP_RULES).map(str::to_string);
    if from.as_deref() == Some(to.as_str()) {
        return None;
    }
    Some(SceneEdit::SetSceneProp { key: PROP_RULES.into(), from, to: Some(to) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(lod_name("bodyshell_L0", 3), "bodyshell_L3");
        assert_eq!(lod_name("grille L0", 2), "grille L2");
        assert_eq!(lod_name("badge", 1), "badge_L1");
        assert_eq!(clean_name(&lod_name("door_dside_f_L0", 4)), "door_dside_f");
    }
}
