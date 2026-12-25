//! Number sirens: give the selected siren lens meshes / dummies the names
//! `siren<start>..` in a chosen physical order, as ONE undoable edit, and keep everything that
//! refers to a siren by its number pointing at the same physical light.
//!
//! Conventions (same as the lighting editor, `siren_tools.rs`, and the siren grid):
//! * positions are compared in VEHICLE space: the node's world position (centre of its
//!   geometry's bounding box when it carries a mesh, else its origin), split into
//!   `lateral` (+ = vehicle LEFT = DRIVER side on a left-hand-drive car; ZModeler space puts it
//!   at +X, glTF space at -X), `front` (+ = towards the nose, scene -Z) and `up` (+Y);
//! * comparisons are made on whole millimetres (0.01 degree for the clockwise order) so lights
//!   placed by hand on one row really tie, and ties fall back to the other axis, then height
//!   (top first), then node index: the result is deterministic.
//!
//! What follows the number (one undo step, `SceneEdit::Batch`):
//! * the nodes' names (compound parts: the PART is renamed, its LOD / collision slot children are
//!   left as the existing rename leaves them);
//! * siren glass bones `siren_glassN` / `sirenglass_N` of a moved siren;
//! * the carcols siren rows (`upfit.carcols.sirens`): each row moves with its light, so its
//!   colour / pattern / direction stay on the same lens;
//! * the siren grid layout (`upfit.siren_grid.layout` `order`) and a library part's
//!   `upfit.library.siren_rows` keys;
//! * add-on data (`upfit.addon.*`) is NOT rewritten: DLS keeps siren numbers in free text
//!   ("lit sirens 1-6, 9", traffic-advisor siren fields, imported stage blocks). The plan says so
//!   in its notes when such data exists.
//!
//! Swaps are safe: when a target name is held by another node of the same job, every renamed
//! node first takes a unique temporary name inside the batch, so no two nodes ever share a name.
//! A target held by a node OUTSIDE the job is refused (or, with `shift_others`, that node and
//! the ones after it move up behind the block).

use std::collections::{BTreeMap, BTreeSet};

use glam::Vec3;
use upfit_meta::carcols::SirenSetting;
use upfit_meta::SirenLimit;
use upfit_scene::edit::SceneEdit;
use upfit_scene::{edit_rig, Scene, Space};

use crate::sirens::{parse_glass, siren_number, PROP_SIREN_ROWS, PROP_SIRENS};

/// The siren grid's view layout property.
pub const PROP_GRID: &str = "upfit.siren_grid.layout";
/// Absolute maximum (SirenSetting Limit Adjuster).
pub const HARD_LIMIT: u32 = SirenLimit::LARGEST.rows();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberOrder {
    /// Vehicle left (driver side, LHD) to right; ties: front first, then top first.
    DriverToPassenger,
    PassengerToDriver,
    /// Nose to tail; ties: driver side first, then top first.
    FrontToBack,
    BackToFront,
    /// Seen from above with the nose up: front-left, front, front-right, right, rear-right,
    /// rear, rear-left, left (around the centre of the selected lights).
    ClockwiseFromFrontLeft,
    /// The order the nodes were given in (click order).
    Selection,
}

impl NumberOrder {
    pub const ALL: [NumberOrder; 6] = [
        NumberOrder::DriverToPassenger,
        NumberOrder::PassengerToDriver,
        NumberOrder::FrontToBack,
        NumberOrder::BackToFront,
        NumberOrder::ClockwiseFromFrontLeft,
        NumberOrder::Selection,
    ];
    pub fn label(self) -> &'static str {
        match self {
            NumberOrder::DriverToPassenger => "Driver side -> passenger side (left -> right)",
            NumberOrder::PassengerToDriver => "Passenger side -> driver side (right -> left)",
            NumberOrder::FrontToBack => "Front -> back",
            NumberOrder::BackToFront => "Back -> front",
            NumberOrder::ClockwiseFromFrontLeft => "Clockwise from front-left (seen from above)",
            NumberOrder::Selection => "Selection / click order",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            NumberOrder::DriverToPassenger => "driver",
            NumberOrder::PassengerToDriver => "passenger",
            NumberOrder::FrontToBack => "front",
            NumberOrder::BackToFront => "back",
            NumberOrder::ClockwiseFromFrontLeft => "clockwise",
            NumberOrder::Selection => "selection",
        }
    }
    pub fn from_key(k: &str) -> Option<NumberOrder> {
        NumberOrder::ALL.into_iter().find(|o| o.key() == k)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberOptions {
    pub order: NumberOrder,
    pub start: u32,
    /// Move sirens outside the job that hold a target number (and the ones after them) up
    /// behind the block instead of refusing.
    pub shift_others: bool,
}

impl Default for NumberOptions {
    fn default() -> Self {
        NumberOptions { order: NumberOrder::DriverToPassenger, start: 1, shift_others: false }
    }
}

/// One rename of the plan.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanRow {
    pub node: usize,
    pub old: String,
    pub new: String,
    /// True for nodes outside the job moved by `shift_others`, and for glass bones.
    pub follower: bool,
}

#[derive(Debug, Clone, Default)]
pub struct NumberPlan {
    /// The job's nodes in their new order (with the names they get), then followers.
    pub rows: Vec<PlanRow>,
    /// Old siren number -> new one, for every siren whose number changes.
    pub moves: Vec<(u32, u32)>,
    /// Plain-language warnings (over the project limit, ...).
    pub warnings: Vec<String>,
    /// What was / was not kept in step (references remapped, add-on data left alone).
    pub notes: Vec<String>,
}

impl NumberPlan {
    pub fn renamed(&self) -> usize {
        self.rows.iter().filter(|r| r.old != r.new).count()
    }
}

/// A refusal: a plain sentence plus the clashing nodes (outside the job) when that is the reason.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub reason: String,
    pub clashes: Vec<(usize, String)>,
}

fn refuse<T>(reason: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal { reason: reason.into(), clashes: vec![] })
}

/// Vehicle axes in scene space: (left = driver side, front). Up is +Y in both spaces.
pub fn vehicle_axes(space: Space) -> (Vec3, Vec3) {
    match space {
        Space::ZModeler => (Vec3::X, -Vec3::Z),
        Space::GltfRightHanded => (-Vec3::X, -Vec3::Z),
    }
}

/// World position used for ordering: centre of the geometry's bounds (lens meshes are often
/// stored with their origin at the car's origin), else the node origin.
pub fn order_position(s: &Scene, node: usize) -> Vec3 {
    let w = s.world_transform(node);
    if let Some((mn, mx)) = s.nodes[node].mesh.and_then(|m| s.meshes.get(m)).and_then(|m| m.bounds()) {
        return w.transform_point3((Vec3::from(mn) + Vec3::from(mx)) * 0.5);
    }
    w.w_axis.truncate()
}

/// (lateral + = driver side, front, up) of `node`.
pub fn vehicle_coords(s: &Scene, node: usize) -> (f32, f32, f32) {
    let p = order_position(s, node);
    let (l, f) = vehicle_axes(s.space);
    (p.dot(l), p.dot(f), p.y)
}

/// Bone key the exporter merges on: lower case, `[..]` and a trailing `_L0`..`_L4` ignored.
fn bone_key(name: &str) -> String {
    let mut s: String = name.to_ascii_lowercase();
    if let Some(i) = s.find('[') {
        s.truncate(i);
    }
    let s = s.trim().to_string();
    for l in ["_l0", "_l1", "_l2", "_l3", "_l4"] {
        if let Some(x) = s.strip_suffix(l) {
            return x.to_string();
        }
    }
    s
}

/// The node a rename should act on: a LOD / collision slot child is redirected to its part.
pub fn rename_target(s: &Scene, node: usize) -> usize {
    match (s.nodes[node].lod, s.nodes[node].parent) {
        (Some(_), Some(p)) => p,
        _ => node,
    }
}

fn mm(x: f32) -> i64 {
    (x * 1000.0).round() as i64
}

/// The job's nodes in the chosen order.
pub fn ordered(s: &Scene, nodes: &[usize], order: NumberOrder) -> Vec<usize> {
    let mut v: Vec<usize> = Vec::new();
    for &n in nodes {
        let t = rename_target(s, n);
        if !v.contains(&t) {
            v.push(t);
        }
    }
    if order == NumberOrder::Selection {
        return v;
    }
    let c: BTreeMap<usize, (i64, i64, i64)> = v
        .iter()
        .map(|&n| {
            let (l, f, u) = vehicle_coords(s, n);
            (n, (mm(l), mm(f), mm(u)))
        })
        .collect();
    let (cl, cf) = {
        let k = v.len().max(1) as f64;
        (v.iter().map(|n| c[n].0 as f64).sum::<f64>() / k, v.iter().map(|n| c[n].1 as f64).sum::<f64>() / k)
    };
    // clockwise angle from the front-left direction, top view with the nose up and the driver
    // side on the left: screen x = -lateral, screen y = front
    let cw = |n: usize| -> i64 {
        let (x, y) = (-(c[&n].0 as f64 - cl), c[&n].1 as f64 - cf);
        if x.abs() < 0.5 && y.abs() < 0.5 {
            return 0;
        }
        let a = y.atan2(x).to_degrees(); // math angle, CCW from +x
        let d = (135.0 - a).rem_euclid(360.0);
        (d * 100.0).round() as i64 % 36000
    };
    v.sort_by_key(|&n| {
        let (l, f, u) = c[&n];
        let k = match order {
            NumberOrder::DriverToPassenger => (-l, -f, -u),
            NumberOrder::PassengerToDriver => (l, -f, -u),
            NumberOrder::FrontToBack => (-f, -l, -u),
            NumberOrder::BackToFront => (f, -l, -u),
            NumberOrder::ClockwiseFromFrontLeft => (cw(n), -u, 0),
            NumberOrder::Selection => unreachable!(),
        };
        (k, n)
    });
    v
}

/// Plan the numbering of `nodes` (in the given selection order).
pub fn plan_numbering(s: &Scene, nodes: &[usize], opts: NumberOptions) -> Result<NumberPlan, Refusal> {
    if nodes.is_empty() {
        return refuse("nothing selected: pick the siren lens meshes or dummies first");
    }
    if let Some(&bad) = nodes.iter().find(|&&n| n >= s.nodes.len()) {
        return refuse(format!("node {bad} does not exist"));
    }
    if opts.start < 1 {
        return refuse("the first number must be 1 or more");
    }
    let job = ordered(s, nodes, opts.order);
    let last = opts.start + job.len() as u32 - 1;
    if last > HARD_LIMIT {
        return refuse(format!("{} lights from siren{} would end at siren{last}: the game cannot drive more than {HARD_LIMIT} sirens (even with the SirenSetting Limit Adjuster)", job.len(), opts.start));
    }
    let in_job: BTreeSet<usize> = job.iter().copied().collect();
    // final names of the job
    let mut want: BTreeMap<usize, String> = BTreeMap::new();
    for (k, &n) in job.iter().enumerate() {
        want.insert(n, format!("siren{}", opts.start + k as u32));
    }
    // followers moved by shift_others: sirens outside the job numbered >= start
    let mut followers: BTreeMap<usize, String> = BTreeMap::new();
    let outside = |n: usize| !in_job.contains(&n) && !(s.nodes[n].lod.is_some() && s.nodes[n].parent.is_some_and(|p| in_job.contains(&p)));
    if opts.shift_others {
        let mut others: Vec<(u32, usize)> = (0..s.nodes.len()).filter(|&n| outside(n)).filter_map(|n| siren_number(&s.nodes[n].name).map(|k| (k, n))).filter(|(k, _)| *k >= opts.start).collect();
        others.sort();
        let mut prev = last;
        for (k, n) in others {
            let to = if k > prev { k } else { prev + 1 };
            prev = to;
            if to > HARD_LIMIT {
                return refuse(format!("moving the other sirens up would push {} to siren{to}, over the {HARD_LIMIT}-siren maximum", s.nodes[n].name));
            }
            if to != k {
                followers.insert(n, format!("siren{to}"));
            }
        }
    }
    // number moves (old number -> new) of sirens that change number
    let mut moves: Vec<(u32, u32)> = Vec::new();
    for (&n, to) in want.iter().chain(followers.iter()) {
        if let (Some(a), Some(b)) = (siren_number(&s.nodes[n].name), siren_number(to)) {
            if a != b && !moves.iter().any(|m| m.0 == a) {
                moves.push((a, b));
            }
        }
    }
    moves.sort();
    // glass bones follow their siren
    let mv: BTreeMap<u32, u32> = moves.iter().copied().collect();
    let mut glass: BTreeMap<usize, String> = BTreeMap::new();
    for (i, nd) in s.nodes.iter().enumerate() {
        if let Some((k, prefix)) = parse_glass(&nd.name) {
            if let Some(to) = mv.get(&k) {
                glass.insert(i, format!("{prefix}{to}"));
            }
        }
    }
    // clash check against every node that is not renamed by this plan
    let renamed: BTreeSet<usize> = want.keys().chain(followers.keys()).chain(glass.keys()).copied().collect();
    let mut clashes = vec![];
    for (&n, to) in want.iter().chain(followers.iter()).chain(glass.iter()) {
        let key = bone_key(to);
        for (i, nd) in s.nodes.iter().enumerate() {
            if i == n || renamed.contains(&i) || !outside(i) || nd.lod.is_some() {
                continue;
            }
            if bone_key(&nd.name) == key && !clashes.iter().any(|(c, _)| *c == i) {
                clashes.push((i, nd.name.clone()));
            }
        }
    }
    if !clashes.is_empty() {
        let names: Vec<&str> = clashes.iter().map(|c| c.1.as_str()).collect();
        return Err(Refusal {
            reason: format!(
                "{} already used by {} not in the selection ({}): two bones with one name would be merged on export. Select {} too, start at a free number, or tick \"also move the others up\".",
                if clashes.len() == 1 { "a target name is" } else { "target names are" },
                if clashes.len() == 1 { "a node" } else { "nodes" },
                names.join(", "),
                if clashes.len() == 1 { "it" } else { "them" }
            ),
            clashes,
        });
    }
    let mut plan = NumberPlan { moves, ..Default::default() };
    for &n in &job {
        plan.rows.push(PlanRow { node: n, old: s.nodes[n].name.clone(), new: want[&n].clone(), follower: false });
    }
    for (&n, to) in followers.iter().chain(glass.iter()) {
        plan.rows.push(PlanRow { node: n, old: s.nodes[n].name.clone(), new: to.clone(), follower: true });
    }
    let project = crate::sirens::limit(s);
    let limit = project.rows();
    let top = plan.rows.iter().filter_map(|r| siren_number(&r.new)).max().unwrap_or(0);
    if top > limit {
        let more = project.next().map(|n| format!(" (set the limit to {n} in the Lighting tab)")).unwrap_or_default();
        plan.warnings.push(format!("siren{top} is over this project's limit of {limit}: the game only drives siren1..siren{} unless the SirenSetting Limit Adjuster is installed{more}", SirenLimit::GAME));
    }
    // notes about references
    if !plan.moves.is_empty() {
        if s.prop(PROP_SIRENS).is_some() {
            plan.notes.push("carcols siren rows move with their lights (colour, pattern, direction stay on the same lens)".into());
        }
        if grid_order(s).is_some() {
            plan.notes.push("siren grid column order follows".into());
        }
        if s.prop(PROP_SIREN_ROWS).is_some() {
            plan.notes.push("library part siren rows follow".into());
        }
        let addons: Vec<String> = s.props.iter().filter(|(k, v)| k.starts_with("upfit.addon.") && v.to_ascii_lowercase().contains("siren")).map(|(k, _)| k.trim_start_matches("upfit.addon.").to_string()).collect();
        if !addons.is_empty() {
            plan.notes.push(format!("NOT remapped: add-on data ({}) may name sirens by number (DLS lit-siren ranges, traffic-advisor sirens, imported stage blocks): check those tabs", addons.join(", ")));
        }
    }
    Ok(plan)
}

/// "Close gaps": every canonical `sirenN` renumbered 1..K keeping its current order.
pub fn plan_close_gaps(s: &Scene) -> Result<NumberPlan, Refusal> {
    let mut v: Vec<(u32, usize)> = (0..s.nodes.len()).filter(|&i| s.nodes[i].lod.is_none()).filter_map(|i| siren_number(&s.nodes[i].name).map(|k| (k, i))).collect();
    if v.is_empty() {
        return refuse("no siren1..sirenN nodes in the scene");
    }
    v.sort();
    let nodes: Vec<usize> = v.iter().map(|x| x.1).collect();
    plan_numbering(s, &nodes, NumberOptions { order: NumberOrder::Selection, start: 1, shift_others: false })
}

fn grid_order(s: &Scene) -> Option<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_str(s.prop(PROP_GRID)?).ok()?;
    v.get("order").and_then(|o| o.as_array()).filter(|a| !a.is_empty())?;
    Some(v)
}

/// The full permutation of siren numbers implied by `moves` (vacated numbers receive the
/// numbers that were free targets, in ascending order): old -> new for every number touched.
pub fn permutation(moves: &[(u32, u32)]) -> BTreeMap<u32, u32> {
    let mut p: BTreeMap<u32, u32> = moves.iter().copied().collect();
    let sources: BTreeSet<u32> = moves.iter().map(|m| m.0).collect();
    let targets: BTreeSet<u32> = moves.iter().map(|m| m.1).collect();
    let vacated: Vec<u32> = sources.difference(&targets).copied().collect();
    let free: Vec<u32> = targets.difference(&sources).copied().collect();
    for (f, v) in free.into_iter().zip(vacated) {
        p.insert(f, v);
    }
    p
}

fn prop_edit(s: &Scene, key: &str, to: String) -> Option<SceneEdit> {
    let from = s.prop(key)?.to_string();
    (from != to).then(|| SceneEdit::SetSceneProp { key: key.into(), from: Some(from), to: Some(to) })
}

/// The plan as ONE edit (`None` when nothing changes).
pub fn numbering_edit(s: &Scene, plan: &NumberPlan, label: &str) -> Option<SceneEdit> {
    let rows: Vec<&PlanRow> = plan.rows.iter().filter(|r| r.old != r.new).collect();
    if rows.is_empty() {
        return None;
    }
    let mut edits = vec![];
    // two phases when a target is currently held by another renamed node (swaps, rotations)
    let held: BTreeSet<String> = rows.iter().map(|r| bone_key(&r.old)).collect();
    if rows.iter().any(|r| held.contains(&bone_key(&r.new))) {
        let tmp: Vec<String> = rows
            .iter()
            .enumerate()
            .map(|(k, _)| {
                let mut t = format!("~upfit_renumber_{k}");
                while s.nodes.iter().any(|n| n.name == t) {
                    t.push('_');
                }
                t
            })
            .collect();
        for (r, t) in rows.iter().zip(&tmp) {
            edits.push(edit_rig::rename(s, r.node, t));
        }
        for (r, t) in rows.iter().zip(&tmp) {
            edits.push(SceneEdit::Rig(Box::new(edit_rig::RigEdit::Rename { node: r.node, from: t.clone(), to: r.new.clone() })));
        }
    } else {
        for r in &rows {
            edits.push(edit_rig::rename(s, r.node, &r.new));
        }
    }
    let perm = permutation(&plan.moves);
    if !perm.is_empty() {
        // carcols rows move with their lights
        if let Some(cur) = s.prop(PROP_SIRENS) {
            if let Ok(set) = serde_json::from_str::<SirenSetting>(cur) {
                let mut out = set.clone();
                let need = perm.values().chain(perm.keys()).copied().max().unwrap_or(0) as usize;
                let moved_in_range = plan.moves.iter().any(|&(a, _)| (a as usize) <= set.sirens.len());
                if moved_in_range && need > out.sirens.len() {
                    out.resize(need);
                }
                let src = out.sirens.clone();
                for (&a, &b) in &perm {
                    if let (Some(r), true) = (src.get(a as usize - 1), (b as usize) <= out.sirens.len()) {
                        out.sirens[b as usize - 1] = r.clone();
                    }
                }
                if let Some(e) = prop_edit(s, PROP_SIRENS, serde_json::to_string(&out).expect("siren json")) {
                    edits.push(e);
                }
            }
        }
        // grid layout order
        if let Some(mut v) = grid_order(s) {
            if let Some(a) = v.get_mut("order").and_then(|o| o.as_array_mut()) {
                for x in a.iter_mut() {
                    if let Some(k) = x.as_u64() {
                        if let Some(&to) = perm.get(&(k as u32)) {
                            *x = serde_json::Value::from(to);
                        }
                    }
                }
            }
            if let Some(e) = prop_edit(s, PROP_GRID, v.to_string()) {
                edits.push(e);
            }
        }
        // library part rows keyed by number
        if let Some(Ok(m)) = s.prop(PROP_SIREN_ROWS).map(serde_json::from_str::<serde_json::Map<String, serde_json::Value>>) {
            let mut out = serde_json::Map::new();
            let mut keyed: Vec<(u32, serde_json::Value)> = m.into_iter().map(|(k, v)| {
                let n: u32 = k.trim().parse().unwrap_or(0);
                (perm.get(&n).copied().unwrap_or(n), v)
            }).collect();
            keyed.sort_by_key(|x| x.0);
            for (k, v) in keyed {
                out.insert(k.to_string(), v);
            }
            if let Some(e) = prop_edit(s, PROP_SIREN_ROWS, serde_json::Value::Object(out).to_string()) {
                edits.push(e);
            }
        }
    }
    Some(SceneEdit::Batch { label: format!("{label} ({} renamed)", rows.len()), edits })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;
    use upfit_scene::{Node, NodeKind};

    fn doc(bones: &[(&str, [f32; 3])]) -> Scene {
        let mut s = Scene { name: "t".into(), space: Space::ZModeler, ..Default::default() };
        let root = s.add_node(Node::new("chassis", NodeKind::Dummy), None);
        for (n, p) in bones {
            let mut d = Node::new(*n, NodeKind::Dummy);
            d.local = Mat4::from_translation(Vec3::from(*p));
            s.add_node(d, Some(root));
        }
        s
    }
    fn names(s: &Scene) -> Vec<String> {
        s.nodes.iter().map(|n| n.name.clone()).collect()
    }
    fn run(s: &mut Scene, nodes: &[usize], o: NumberOptions) -> NumberPlan {
        let p = plan_numbering(s, nodes, o).unwrap();
        let e = numbering_edit(s, &p, "Number sirens").unwrap();
        let before = s.clone();
        e.apply(s).unwrap();
        // pure inverse restores names and props
        let mut u = s.clone();
        e.invert().apply(&mut u).unwrap();
        assert_eq!(names(&u), names(&before));
        assert_eq!(u.props, before.props);
        p
    }

    // ZModeler space: +X = driver (left), -Z = front
    const BAR: [(&str, [f32; 3]); 5] = [
        ("a", [0.5, 1.0, -1.0]),  // front, driver
        ("b", [-0.5, 1.0, -1.0]), // front, passenger
        ("c", [0.5, 1.0, 1.0]),   // rear, driver
        ("d", [-0.5, 1.0, 1.0]),  // rear, passenger
        ("e", [0.5, 1.2, -1.0]),  // front, driver, higher (tie with a on lateral + front)
    ];

    #[test]
    fn every_order_mode_with_ties() {
        let s = doc(&BAR);
        let all = [1, 2, 3, 4, 5];
        let nm = |o| ordered(&s, &all, o).into_iter().map(|i| s.nodes[i].name.clone()).collect::<Vec<_>>().join("");
        assert_eq!(nm(NumberOrder::DriverToPassenger), "eacbd"); // driver, front first, top first
        assert_eq!(nm(NumberOrder::PassengerToDriver), "bdeac");
        assert_eq!(nm(NumberOrder::FrontToBack), "eabcd");
        assert_eq!(nm(NumberOrder::BackToFront), "cdeab");
        assert_eq!(nm(NumberOrder::ClockwiseFromFrontLeft), "eabdc");
        let sel = [4, 2, 5];
        assert_eq!(ordered(&s, &sel, NumberOrder::Selection), vec![4, 2, 5]);
        // glTF space mirrors the lateral axis: the same physical car loaded mirrored
        let mut g = doc(&BAR.map(|(n, p)| (n, [-p[0], p[1], p[2]])));
        g.space = Space::GltfRightHanded;
        let gn = ordered(&g, &all, NumberOrder::DriverToPassenger).into_iter().map(|i| g.nodes[i].name.clone()).collect::<Vec<_>>().join("");
        assert_eq!(gn, "eacbd");
        // sub-millimetre jitter still ties
        let j = doc(&[("x", [0.5, 1.0, -1.0002]), ("y", [0.5004, 1.0, -0.5])]);
        assert_eq!(ordered(&j, &[1, 2], NumberOrder::DriverToPassenger), vec![1, 2]);
    }

    #[test]
    fn numbering_start_limit_and_warning() {
        let mut s = doc(&BAR);
        let p = run(&mut s, &[1, 2, 3, 4, 5], NumberOptions { start: 3, ..Default::default() });
        assert_eq!(names(&s)[1..], ["siren4", "siren6", "siren5", "siren7", "siren3"]);
        assert!(p.warnings.is_empty());
        let mut s = doc(&BAR);
        let p = run(&mut s, &[1, 2, 3, 4, 5], NumberOptions { start: 18, ..Default::default() });
        assert!(p.warnings[0].contains("siren22"), "{:?}", p.warnings);
        let s = doc(&BAR);
        let r = plan_numbering(&s, &[1, 2, 3, 4, 5], NumberOptions { start: 30, ..Default::default() }).unwrap_err();
        assert!(r.reason.contains("32"), "{}", r.reason);
        assert!(plan_numbering(&s, &[], NumberOptions::default()).is_err());
    }

    #[test]
    fn swaps_have_no_transient_duplicates() {
        // siren1 is on the passenger side, siren2 on the driver side: driver -> passenger swaps them
        let mut s = doc(&[("siren1", [-0.5, 1.0, 0.0]), ("siren2", [0.5, 1.0, 0.0]), ("siren3", [0.0, 1.0, 0.0])]);
        let p = plan_numbering(&s, &[1, 2, 3], NumberOptions::default()).unwrap();
        let e = numbering_edit(&s, &p, "Number sirens").unwrap();
        let SceneEdit::Batch { edits, .. } = &e else { panic!() };
        let mut t = s.clone();
        for x in edits {
            x.apply(&mut t).unwrap();
            let mut seen = BTreeSet::new();
            for n in &t.nodes {
                assert!(seen.insert(n.name.to_ascii_lowercase()), "transient duplicate {}", n.name);
            }
        }
        e.apply(&mut s).unwrap();
        assert_eq!(names(&s), ["chassis", "siren3", "siren1", "siren2"]);
    }

    #[test]
    fn clash_refused_or_shifted() {
        let mut s = doc(&[("lens_a", [0.5, 1.0, 0.0]), ("lens_b", [-0.5, 1.0, 0.0]), ("siren2", [0.0, 1.0, 1.0]), ("siren3", [0.0, 1.0, 1.5]), ("siren7", [0.0, 1.0, 2.0])]);
        let r = plan_numbering(&s, &[1, 2], NumberOptions::default()).unwrap_err();
        assert_eq!(r.clashes, vec![(3, "siren2".to_string())]);
        assert!(r.reason.contains("siren2"), "{}", r.reason);
        // case-insensitive / LOD-suffix clash counts as the same bone
        s.nodes[3].name = "Siren2_L0".into();
        assert!(plan_numbering(&s, &[1, 2], NumberOptions::default()).is_err());
        s.nodes[3].name = "siren2".into();
        // shift the others up behind the block: siren2 -> 3, siren3 -> 4, siren7 stays
        run(&mut s, &[1, 2], NumberOptions { shift_others: true, ..Default::default() });
        assert_eq!(names(&s)[1..], ["siren1", "siren2", "siren3", "siren4", "siren7"]);
    }

    #[test]
    fn close_gaps_and_references_follow() {
        let mut s = doc(&[("siren2", [0.5, 1.0, 0.0]), ("siren5", [0.0, 1.0, 0.0]), ("siren9", [-0.5, 1.0, 0.0]), ("siren_glass5", [0.0; 3])]);
        let mut set = SirenSetting::default();
        for (i, r) in set.sirens.iter_mut().enumerate() {
            r.flashiness.sequencer = i as u32 + 1; // row k holds k
        }
        s.props.push((PROP_SIRENS.into(), serde_json::to_string(&set).unwrap()));
        s.props.push((PROP_GRID.into(), r#"{"order":[2,0,5,9]}"#.into()));
        s.props.push(("upfit.addon.dls".into(), r#"{"lit":"siren 1-6"}"#.into()));
        let p = plan_close_gaps(&s).unwrap();
        assert!(p.notes.iter().any(|n| n.contains("NOT remapped") && n.contains("dls")), "{:?}", p.notes);
        let e = numbering_edit(&s, &p, "Close gaps").unwrap();
        e.apply(&mut s).unwrap();
        assert_eq!(names(&s)[1..], ["siren1", "siren2", "siren3", "siren_glass2"]);
        let out: SirenSetting = serde_json::from_str(s.prop(PROP_SIRENS).unwrap()).unwrap();
        let seq: Vec<u32> = out.sirens.iter().map(|r| r.flashiness.sequencer).collect();
        assert_eq!(&seq[..3], &[2, 5, 9], "rows moved with their lights");
        let mut all = seq.clone();
        all.sort();
        assert_eq!(all, (1..=20).collect::<Vec<_>>(), "every row kept exactly once");
        assert_eq!(s.prop(PROP_GRID), Some(r#"{"order":[1,0,2,3]}"#));
        assert!(plan_close_gaps(&s).map(|p| numbering_edit(&s, &p, "x").is_none()).unwrap());
    }

    #[test]
    fn compound_slot_redirects_to_part() {
        let mut s = doc(&[("lightbar_a", [0.3, 1.0, 0.0])]);
        let mut slot = Node::new("lightbar_a_L0", NodeKind::Mesh);
        slot.lod = Some(upfit_scene::LodSlot::from_mask(1));
        s.add_node(slot, Some(1));
        run(&mut s, &[2], NumberOptions::default());
        assert_eq!(names(&s), ["chassis", "siren1", "lightbar_a_L0"]);
    }
}
