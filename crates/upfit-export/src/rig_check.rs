//! Rig panel logic: live findings over an (edited) scene, per-node bone info, and the
//! "Add missing" / placement suggestions driven by the vanilla bone palette
//! (`upfit_rage::validate::rig::palette`, measured on 774 base .yft / 585 cars).
//!
//! Everything here works on the scene the exporter sees ([`Rig::build`]): a node is a bone when
//! the rig builder makes one of it (compounds, non-slot dummies, free meshes under the model
//! root). Findings use rule ids `29/<topic>`; severities follow the validator policy (what vanilla
//! does is never worse than Info).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use glam::{Mat4, Vec3};
use upfit_meta::SirenLimit;
use upfit_rage::validate::envelope::MAX_BONES;
use upfit_rage::validate::rig::{name_problem, palette, role, strict_parent, PaletteBone};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_rig::{self, PROP_LIGHT_ID};
use upfit_scene::{NodeKind, Scene};

use crate::rig::{bone_tag, to_gta, Rig};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warn,
    Info,
}

/// One-click fix offered next to a finding.
#[derive(Debug, Clone, PartialEq)]
pub enum Fix {
    Rename { node: usize, to: String },
    /// Move `node` under `parent` keeping its world transform.
    Reparent { node: usize, parent: usize },
    /// Create these palette dummies at suggested positions.
    AddMissing(Vec<String>),
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub severity: Severity,
    pub rule: &'static str,
    pub message: String,
    pub node: Option<usize>,
    pub fix: Option<Fix>,
}

#[derive(Debug, Clone, Default)]
pub struct RigReport {
    pub findings: Vec<Finding>,
    pub bones: usize,
    pub is_car: bool,
    pub missing_required: Vec<String>,
    pub missing_recommended: Vec<String>,
    /// Scene node of each bone name.
    pub bone_nodes: BTreeMap<String, usize>,
}

impl RigReport {
    pub fn count(&self, s: Severity) -> usize {
        self.findings.iter().filter(|f| f.severity == s).count()
    }
    /// Findings about one node.
    pub fn for_node(&self, n: usize) -> impl Iterator<Item = &Finding> {
        self.findings.iter().filter(move |f| f.node == Some(n))
    }
}

/// What the Rig panel shows for a selected node.
#[derive(Debug, Clone)]
pub struct NodeInfo {
    /// Bone this node is / belongs to (None: not part of the exported skeleton).
    pub bone: Option<String>,
    /// True when this node itself creates the bone (not a LOD slot / collision child).
    pub is_bone_node: bool,
    pub role: &'static str,
    /// Tag computed from the name (0 for the root).
    pub tag: u16,
    pub tag_override: Option<u16>,
    /// Flags the exporter writes (vanilla table or override; jointed parts get +0x8 at export).
    pub flags: u16,
    pub flags_override: Option<u16>,
    pub palette: Option<&'static PaletteBone>,
    /// Light ID written into `vehicle_lightsemissive` alpha for this bone's meshes (light bones).
    pub light_id: Option<u8>,
    pub light_id_override: Option<u8>,
    pub parent_bone: Option<String>,
    /// LOD levels with geometry on this bone.
    pub lods: Vec<u8>,
    /// Effective joint limit and where it comes from.
    pub joint: Option<upfit_scene::joint::JointLimit>,
    pub joint_source: crate::rig::JointSource,
    /// Limit in the z3d's ZModeler `RotX/RotY/RotZ` options (GTA axes), if any.
    pub joint_zmodeler: Option<upfit_scene::joint::JointLimit>,
    /// Vanilla default for this part name (doors/bonnet/boot).
    pub joint_vanilla: Option<upfit_scene::joint::JointLimit>,
    /// Node whose `upfit.joint` property the Rig panel edits.
    pub joint_node: Option<usize>,
}

/// Node that carries (or should carry) a bone's `upfit.joint`: the last merged property node
/// with a joint setting, else the one with ZModeler `RotX/RotY/RotZ` options, else the bone node.
/// Setting it there makes it the bone's effective value (last property wins).
pub fn joint_node(scene: &Scene, rig: &Rig, bone: usize) -> Option<usize> {
    let b = &rig.bones[bone];
    let has = |n: usize, f: &dyn Fn(&str) -> bool| scene.nodes.get(n).is_some_and(|nd| nd.props.iter().any(|(k, _)| f(k)));
    b.prop_nodes
        .iter()
        .rev()
        .copied()
        .find(|&n| has(n, &|k| k == upfit_scene::joint::PROP_JOINT))
        .or_else(|| b.prop_nodes.iter().rev().copied().find(|&n| has(n, &|k| matches!(k, "RotX" | "RotY" | "RotZ"))))
        .or_else(|| b.prop_nodes.last().copied())
        .or(b.node)
}

/// Is `l` inside what vanilla does for this hinged part (axes seen and opening range over the
/// corpus). None when vanilla has no envelope for the name.
pub fn joint_in_vanilla_range(bone: &str, l: &upfit_scene::joint::JointLimit) -> Option<bool> {
    let (axes, lo, hi) = upfit_scene::joint::vanilla_envelope(bone)?;
    Some(axes.contains(&l.axis) && l.range() >= lo - 1e-3 && l.range() <= hi + 1e-3)
}

/// GTA position of the AABB of all L0 geometry (model space), from the rig parts.
pub fn model_aabb_gta(scene: &Scene, rig: &Rig) -> Option<(Vec3, Vec3)> {
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in rig.parts.iter().filter(|p| p.level == 0) {
        let Some(mi) = scene.nodes[p.node].mesh else { continue };
        let w = scene.world_transform(p.node);
        for v in &scene.meshes[mi].positions {
            let g = to_gta(w.transform_point3(Vec3::from(*v)));
            mn = mn.min(g);
            mx = mx.max(g);
        }
    }
    (mn.x <= mx.x).then_some((mn, mx))
}

/// GTA (x right, y front, z up) -> ZModeler scene space; inverse of [`to_gta`].
pub fn from_gta(g: Vec3) -> Vec3 {
    Vec3::new(-g.x, g.z, -g.y)
}

fn lev(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Closest vanilla palette name within edit distance 2.
pub fn closest_name(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    palette().bones.iter().map(|b| (lev(&n, &b.name), b.name.as_str())).filter(|(d, _)| *d <= 2 && *d > 0).min_by_key(|(d, _)| *d).map(|(_, s)| s)
}

fn family(n: &str) -> bool {
    matches!(role(n), "siren" | "siren_glass" | "extra" | "misc") || n.starts_with("extralight_") || n.starts_with("exhaust_") || n.starts_with("wheelmesh_")
}

/// Light ID of a light bone: Rig panel override, else the vanilla ID of its name.
pub fn light_id(rig_props: &[(String, String)], name: &str) -> (Option<u8>, Option<u8>) {
    let ov = rig_props.iter().rev().find(|(k, _)| k == PROP_LIGHT_ID).and_then(|(_, v)| v.trim().parse::<u8>().ok());
    (ov.or_else(|| crate::mesh::light_id_for_bone(name)), ov)
}

/// Bone-creating nodes (node, bone name, parent bone node) in builder order, mirroring
/// `Rig::build`'s walk (slot children and `[COL]` subtrees are not bones).
fn bone_node_walk(scene: &Scene) -> Vec<(usize, String, Option<usize>)> {
    fn rec(s: &Scene, n: usize, parent: Option<usize>, out: &mut Vec<(usize, String, Option<usize>)>) {
        let node = &s.nodes[n];
        // the chassis was walked first; it can sit inside a top-level part
        if out.first().is_some_and(|f| f.0 == n) || node.name.to_ascii_lowercase().contains("[col]") {
            return;
        }
        match node.kind {
            NodeKind::Compound | NodeKind::Mesh | NodeKind::Dummy => {
                out.push((n, crate::rig::bone_name(node), parent));
                for &c in &node.children {
                    if node.kind == NodeKind::Compound && s.nodes[c].lod.is_some() {
                        continue;
                    }
                    rec(s, c, Some(n), out);
                }
            }
            NodeKind::Group | NodeKind::Layer => {
                for &c in &node.children {
                    rec(s, c, parent, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    let m = crate::rig::ModelNodes::of(scene);
    if let Some(c) = m.chassis {
        rec(scene, c, None, &mut out);
    }
    for n in m.parts {
        rec(scene, n, m.chassis, &mut out);
    }
    out
}

/// Per-node info for the Rig panel.
pub fn node_info(scene: &Scene, rig: &Rig, node: usize) -> NodeInfo {
    // the bone of this node: itself, else the nearest ancestor that is a bone node
    let mut cur = Some(node);
    let mut bone = None;
    while let Some(c) = cur {
        if let Some(b) = rig.bones.iter().position(|b| b.node == Some(c)) {
            bone = Some(b);
            break;
        }
        cur = scene.nodes[c].parent;
    }
    let is_bone_node = bone.is_some_and(|b| rig.bones[b].node == Some(node));
    let name = bone.map(|b| rig.bones[b].name.clone()).unwrap_or_else(|| crate::rig::bone_name(&scene.nodes[node]));
    let props: Vec<(String, String)> = bone.map(|b| rig.bones[b].props.clone()).unwrap_or_else(|| scene.nodes[node].props.clone());
    let p = |k: &str| props.iter().rev().find(|(kk, _)| kk == k).map(|(_, v)| v.clone());
    let tag_override = p(edit_rig::PROP_BONE_TAG).and_then(|v| crate::rig::parse_u16(&v));
    let flags_override = p(edit_rig::PROP_BONE_FLAGS).and_then(|v| crate::rig::parse_u16(&v));
    let r = role(&name);
    let (light, light_ov) = if r == "light" || props.iter().any(|(k, _)| k == PROP_LIGHT_ID) { light_id(&props, &name) } else { (None, None) };
    let t = crate::templates::templates();
    let root = bone == Some(0);
    let flags = bone.map(|b| rig.bones[b].flags).unwrap_or_else(|| t.bone_flags(&name).unwrap_or(0x7) & !0x8);
    let mut lods: Vec<u8> = bone.map(|b| rig.parts.iter().filter(|p| p.bone == b).map(|p| p.level).collect()).unwrap_or_default();
    lods.sort();
    lods.dedup();
    let (joint, joint_source) = bone.map(|b| rig.bones[b].joint()).unwrap_or((None, crate::rig::JointSource::None));
    NodeInfo {
        joint,
        joint_source,
        joint_zmodeler: upfit_scene::joint::from_zmodeler(&props),
        joint_vanilla: upfit_scene::joint::vanilla_default(&name),
        joint_node: bone.and_then(|b| joint_node(scene, rig, b)),
        is_bone_node,
        role: r,
        tag: if root { 0 } else { bone_tag(&name) },
        tag_override,
        flags,
        flags_override,
        palette: palette().get(&name),
        light_id: light,
        light_id_override: light_ov,
        parent_bone: bone.and_then(|b| rig.bones[b].parent).map(|p| rig.bones[p].name.clone()),
        lods,
        bone: bone.map(|b| rig.bones[b].name.clone()),
    }
}

/// Is the scene a 4-wheel car (wheel bones + a front door), so car-only rules apply.
pub fn is_car(names: &BTreeSet<String>) -> bool {
    names.iter().filter(|n| role(n) == "wheel").count() >= 2 && (names.contains("door_dside_f") || names.contains("door_pside_f"))
}

/// Conditionally required bones: a present door needs its window + handle (vanilla >= 95 %),
/// a present rear door also its seat.
fn conditional(names: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    for (door, win, handle, seat) in [
        ("door_dside_f", "window_lf", "handle_dside_f", None),
        ("door_pside_f", "window_rf", "handle_pside_f", None),
        ("door_dside_r", "window_lr", "handle_dside_r", Some("seat_dside_r")),
        ("door_pside_r", "window_rr", "handle_pside_r", Some("seat_pside_r")),
    ] {
        if names.contains(door) {
            out.extend([win.to_string(), handle.to_string()]);
            out.extend(seat.map(str::to_string));
        }
    }
    out
}

/// Live findings over the scene (what the Rig panel lists).
pub fn check(scene: &Scene) -> RigReport {
    let rig = Rig::build(scene);
    let mut rep = RigReport { bones: rig.bones.len(), ..Default::default() };
    let pal = palette();
    let mut bone_nodes: BTreeMap<String, usize> = BTreeMap::new();
    for b in &rig.bones {
        if let Some(n) = b.node {
            bone_nodes.insert(b.name.clone(), n);
        }
    }
    let mut out: Vec<Finding> = Vec::new();
    let mut f = |severity, rule, message: String, node: Option<usize>, fix: Option<Fix>| out.push(Finding { severity, rule, message, node, fix });
    let names: BTreeSet<String> = rig.bones.iter().map(|b| b.name.clone()).collect();
    // ---- count
    if rig.bones.len() > MAX_BONES {
        f(Severity::Error, "29/bone count", format!("{} bones > {MAX_BONES} (skeleton limit; vanilla max 125)", rig.bones.len()), None, None);
    }
    // ---- duplicate names (two helper/compound nodes merge into one bone)
    let walk = bone_node_walk(scene);
    let mut first: HashMap<String, (usize, Option<usize>)> = HashMap::new();
    for (n, name, parent) in &walk {
        let k = scene.nodes[*n].kind;
        match first.get(name) {
            Some(&(m, mp)) if k != NodeKind::Mesh && scene.nodes[m].kind != NodeKind::Mesh && (mp != *parent || m != *n) => {
                f(
                    Severity::Warn,
                    "29/duplicate name",
                    format!("'{}' is used twice: both nodes become ONE bone '{name}' (the second's children follow the first)", scene.nodes[*n].name),
                    Some(*n),
                    None,
                );
            }
            Some(_) => {}
            None => {
                first.insert(name.clone(), (*n, *parent));
            }
        }
    }
    // ---- per bone
    let mut tags: BTreeMap<u16, String> = BTreeMap::new();
    let mut light_ids: BTreeMap<u8, String> = BTreeMap::new();
    for (i, b) in rig.bones.iter().enumerate() {
        let node = b.node;
        if let Some(prev) = tags.insert(b.tag, b.name.clone()) {
            f(Severity::Error, "29/tag collision", format!("bones {prev} and {} share tag {} (the game finds bones by tag)", b.name, b.tag), node, None);
        }
        if i == 0 {
            continue;
        }
        if let Some((msg, fix)) = name_problem(&b.name) {
            f(Severity::Warn, "29/bone name", msg, node, fix.zip(node).map(|(to, node)| Fix::Rename { node, to }));
        } else if pal.get(&b.name).is_none() && !family(&b.name) {
            match closest_name(&b.name) {
                Some(c) => f(Severity::Info, "29/bone name", format!("'{}' is not a vanilla bone name (default flags 0x7) - did you mean '{c}'?", b.name), node, node.map(|node| Fix::Rename { node, to: c.into() })),
                None => f(Severity::Info, "29/bone name", format!("'{}' is not a vanilla bone name (default flags 0x7, no special game behaviour)", b.name), node, None),
            }
        }
        // parent rules (structural roles: vanilla is strict there)
        if let (Some(pb), Some(p)) = (pal.get(&b.name), b.parent) {
            let parent = &rig.bones[p].name;
            if strict_parent(&pb.role) && !pb.parents.iter().any(|x| x == parent) {
                let want = pb.parents.iter().find_map(|x| bone_nodes.get(x).map(|&n| (x.clone(), n)));
                f(
                    Severity::Warn,
                    "29/parent rule",
                    format!("{} hangs under {parent}; vanilla: {} ({:.0} % of cars){}", b.name, pb.parent, pb.parent_share * 100.0, if pb.parents.len() > 1 { format!(", also {}", pb.parents[1..].join(", ")) } else { String::new() }),
                    node,
                    want.zip(node).map(|((_, pn), node)| Fix::Reparent { node, parent: pn }),
                );
            }
        }
        // light IDs
        if role(&b.name) == "light" || b.prop(PROP_LIGHT_ID).is_some() {
            let raw = b.prop(PROP_LIGHT_ID);
            if let Some(r) = raw {
                if r.trim().parse::<u8>().ok().filter(|v| *v <= 18).is_none() {
                    f(Severity::Error, "29/light id", format!("{}: light ID '{r}' is not 0..18 (Sollumz VehicleLightID / vanilla range)", b.name), node, None);
                }
            }
            if let (Some(id), _) = light_id(&b.props, &b.name) {
                if id > 0 && id < 18 {
                    if let Some(prev) = light_ids.insert(id, b.name.clone()) {
                        f(Severity::Warn, "29/light id", format!("{} and {prev} both use light ID {id}: they switch together", b.name), node, None);
                    }
                }
            }
        }
        // joints
        {
            use crate::rig::JointSource as JS;
            let hinged = matches!(role(&b.name), "door" | "bonnet" | "boot") && upfit_scene::joint::vanilla_default(&b.name).is_some();
            let geo = rig.parts.iter().any(|p| p.bone == i) || !b.collision_nodes.is_empty();
            let (lim, src) = b.joint();
            let jn = joint_node(scene, &rig, i).or(node);
            if hinged && !geo {
                f(Severity::Warn, "30/joint", format!("{}: no geometry -> no physics child and no crJointData: it will not open", b.name), jn, None);
            } else if hinged && src == JS::Disabled && b.slide().is_none() {
                f(Severity::Warn, "30/joint", format!("{}: hinged part without a joint (upfit.joint = none): it stays shut; vanilla gives every {} a rotation limit", b.name, role(&b.name)), jn, None);
            }
            if let Some((l, off)) = b.slide_unrotated() {
                if !geo {
                    f(Severity::Warn, "83/slide", format!("{}: {} but no geometry / [COL] -> no physics child: it cannot slide", b.name, l.format()), jn, None);
                }
                if off > 5.0 {
                    f(Severity::Warn, "83/slide", format!("{}: its slide axis points {off:.0} deg away from the nearest car axis; the exporter writes it straight along {}", b.name, l.axis.letter()), jn, None);
                }
                if l.min > 1e-3 || l.max < -1e-3 {
                    f(Severity::Info, "83/slide", format!("{}: rest position (0) outside {} (vanilla 54/54 include 0)", b.name, l.format()), jn, None);
                }
            }
            if let Some(l) = lim {
                if hinged {
                    if joint_in_vanilla_range(&b.name, &l) == Some(false) {
                        let (axes, lo, hi) = upfit_scene::joint::vanilla_envelope(&b.name).unwrap();
                        f(
                            Severity::Warn,
                            "30/joint",
                            format!("{}: limit {} ({:.0} deg about {}) is outside vanilla ({}, {lo:.0}..{hi:.0} deg over the corpus)", b.name, l.format(), l.range(), l.axis.letter(), axes.iter().map(|a| a.letter()).collect::<String>()),
                            jn,
                            None,
                        );
                    }
                } else if matches!(src, JS::Prop | JS::ZModeler) {
                    if !upfit_scene::joint::is_vanilla_jointed(&b.name) {
                        f(Severity::Info, "30/joint", format!("{}: joint {} on a part vanilla never hinges (doors, bonnet, boot, turrets, gear, hatches do)", b.name, l.format()), jn, None);
                    }
                    if !geo {
                        f(Severity::Warn, "30/joint", format!("{}: joint {} but no geometry / [COL] -> no physics child: it cannot swing", b.name, l.format()), jn, None);
                    }
                }
                if l.min > 1e-3 || l.max < -1e-3 {
                    f(Severity::Info, "30/joint", format!("{}: rest pose (0) outside the limit {} (vanilla 5,822/5,826 include 0)", b.name, l.format()), jn, None);
                }
            }
        }
        // LOD naming / levels
        let levels: BTreeSet<u8> = rig.parts.iter().filter(|p| p.bone == i).map(|p| p.level).collect();
        if !levels.is_empty() && !levels.contains(&0) {
            f(Severity::Warn, "29/lod", format!("{} has LOD {:?} meshes but no L0 (High) mesh", b.name, levels), node, None);
        }
    }
    // chassis LOD chain (ZModeler compound slots L0..L4 -> High/Med/Low/VLow)
    if let Some(ci) = rig.find("chassis") {
        let levels: BTreeSet<u8> = rig.parts.iter().filter(|p| p.bone == ci).map(|p| p.level).collect();
        let miss: Vec<String> = (0..4u8).filter(|l| !levels.contains(l)).map(|l| format!("L{l}")).collect();
        if !levels.is_empty() && !miss.is_empty() {
            f(Severity::Info, "29/lod", format!("chassis has no {} mesh: the exporter reuses the next higher LOD", miss.join("/")), rig.bones[ci].node, None);
        }
    }
    // sirens
    let mut sirens: Vec<u32> = names.iter().filter(|n| role(n) == "siren").filter_map(|n| n[5..].parse().ok()).collect();
    sirens.sort();
    if let Some(&mx) = sirens.last() {
        let gaps: Vec<String> = (1..=mx).filter(|k| !sirens.contains(k)).map(|k| format!("siren{k}")).collect();
        if !gaps.is_empty() {
            f(Severity::Info, "29/siren numbering", format!("siren numbering has gaps: no {} (carcols siren N = bone sirenN; 33 vanilla files skip numbers)", gaps.join(", ")), None, None);
        }
        let limit = upfit_library::sirens::limit(scene);
        if mx > limit.rows() {
            let why = match SirenLimit::at_least(mx as usize) {
                Some(n) => format!("needs the {n}-siren limit adjuster"),
                None => format!("above the {} sirens the limit adjuster allows", SirenLimit::LARGEST),
            };
            f(Severity::Warn, "29/siren numbering", format!("siren{mx} > siren{limit}: {why}"), bone_nodes.get(&format!("siren{mx}")).copied(), None);
        }
    }
    rep.findings = out;
    rep.bone_nodes = bone_nodes;
    // ---- missing for a car
    rep.is_car = is_car(&names);
    if rep.is_car {
        let cond = conditional(&names);
        for b in &pal.bones {
            if names.contains(&b.name) {
                continue;
            }
            if b.required || cond.contains(&b.name) {
                rep.missing_required.push(b.name.clone());
            } else if b.recommended {
                rep.missing_recommended.push(b.name.clone());
            }
        }
        for c in cond {
            if !names.contains(&c) && !rep.missing_required.contains(&c) {
                rep.missing_required.push(c);
            }
        }
        let (req, rec) = (rep.missing_required.clone(), rep.missing_recommended.clone());
        if !req.is_empty() {
            let msg = format!("missing required bones ({}): {}", req.len(), req.join(", "));
            rep.findings.push(Finding { severity: Severity::Warn, rule: "29/missing", message: msg, node: None, fix: Some(Fix::AddMissing(req)) });
        }
        if !rec.is_empty() {
            let msg = format!("missing common bones ({}): {}", rec.len(), rec.join(", "));
            rep.findings.push(Finding { severity: Severity::Info, rule: "29/missing", message: msg, node: None, fix: Some(Fix::AddMissing(rec)) });
        }
    }
    rep.findings.sort_by_key(|x| x.severity);
    rep
}

/// Where a new palette bone would go: (parent node, local transform, explanation).
pub fn suggest(scene: &Scene, rig: &Rig, aabb: Option<(Vec3, Vec3)>, name: &str) -> (Option<usize>, Mat4, String) {
    let pal = palette();
    let node_of = |n: &str| rig.find(n).and_then(|b| rig.bones[b].node);
    let chassis = node_of("chassis").or_else(|| crate::rig::model_nodes(scene).0.first().and_then(|&n| scene.nodes[n].parent));
    let pb = pal.get(name);
    let parent = pb.and_then(|p| node_of(&p.parent)).or(chassis);
    // position in scene space; the new bone is turned like its parent
    let (at, how) = if let Some(m) = edit_rig::mirror_name(name).and_then(|m| node_of(&m)) {
        // the other side's bone says how this one is turned
        let pw = parent.map(|p| scene.world_transform(p)).unwrap_or(Mat4::IDENTITY);
        return (parent, pw.inverse() * edit_rig::mirror_x(scene.world_transform(m)), format!("mirror of {}", scene.nodes[m].name));
    } else if let Some(w) = ["hub_", "wheelmesh_"].iter().find_map(|p| name.strip_prefix(p)).and_then(|side| node_of(&format!("wheel_{}", &side[..2.min(side.len())]))) {
        (scene.world_transform(w).w_axis.truncate(), format!("at {}", scene.nodes[w].name))
    } else if let (Some(p), Some((mn, mx))) = (pb, aabb) {
        let g = mn + Vec3::from(p.npos) * (mx - mn);
        (from_gta(g), format!("vanilla median ({:.2}, {:.2}, {:.2} of the car box)", p.npos[0], p.npos[1], p.npos[2]))
    } else {
        (Vec3::ZERO, "origin (no palette position)".into())
    };
    (parent, edit_rig::local_like_parent(scene, parent, at), how)
}

/// One undo step creating `names` (palette order: parents before children, so a window lands
/// under a door added by the same step). Returns the edit and a line per bone.
pub fn add_missing_edit(scene: &Scene, names: &[String]) -> Option<(SceneEdit, Vec<String>)> {
    let mut work = scene.clone();
    let mut edits = Vec::new();
    let mut lines = Vec::new();
    // parents first: order by palette depth (chassis children first)
    let pal = palette();
    let mut order: Vec<&String> = names.iter().collect();
    order.sort_by_key(|n| (pal.get(n).map(|p| p.parent != "chassis").unwrap_or(true), (*n).clone()));
    for n in order {
        let rig = Rig::build(&work);
        if rig.find(n).is_some() {
            continue;
        }
        let aabb = model_aabb_gta(&work, &rig);
        let (parent, local, how) = suggest(&work, &rig, aabb, n);
        let e = edit_rig::add_dummy(&work, n, parent, local);
        if e.apply(&mut work).is_err() {
            continue;
        }
        lines.push(format!("{n} under {} ({how})", parent.map(|p| work.nodes[p].name.clone()).unwrap_or_else(|| "(top)".into())));
        edits.push(e);
    }
    (!edits.is_empty()).then(|| (SceneEdit::Batch { label: format!("Add {} missing bones", edits.len()), edits }, lines))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closest_and_lev() {
        assert_eq!(lev("kitten", "sitting"), 3);
        assert_eq!(closest_name("headlight_1"), Some("headlight_l"));
        assert_eq!(from_gta(to_gta(Vec3::new(1.0, 2.0, 3.0))), Vec3::new(1.0, 2.0, 3.0));
    }
}
