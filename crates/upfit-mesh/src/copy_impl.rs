//! Implementations behind [`crate::copy`].

use std::collections::{BTreeMap, HashSet};

use glam::{DMat3, DMat4, DVec3, DVec4, Mat4, Vec3};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_lod::{LodNodeEntry, LodNodesEdit};
use upfit_scene::edit_rig::{mirror_name, RigEdit, PROP_BONE_TAG};
use upfit_scene::joint::{node_setting, Axis, JointLimit, JointSetting, PROP_JOINT};
use upfit_scene::{Mesh, NodeKind, Scene};

use crate::axis_impl::{effective_joint, role_note, world64};
use crate::copy::*;
use crate::ops::Plane;
use crate::MeshError;

fn inv(s: impl Into<String>) -> MeshError {
    MeshError::Invalid(s.into())
}

// ------------------------------------------------------------------ names --

/// Exporter bone key of a name (`upfit_export::rig::clean_name`: `[ ]` dropped, a trailing LOD
/// suffix ` L0`/`_l3` dropped, lower case, spaces -> `_`).
pub(crate) fn bone_key(n: &str) -> String {
    let (base, _) = split_lod(n.trim());
    base.replace(['[', ']'], "").trim().to_ascii_lowercase().replace(' ', "_")
}

/// (base, suffix) where suffix is a LOD ending (`_L0`, ` L3`) or a collision tag (` [COL]`).
pub(crate) fn split_lod(n: &str) -> (&str, &str) {
    let b = n.as_bytes();
    let l = b.len();
    if l >= 3 && (b[l - 3] == b' ' || b[l - 3] == b'_') && (b[l - 2] == b'L' || b[l - 2] == b'l') && (b'0'..=b'4').contains(&b[l - 1]) {
        return n.split_at(l - 3);
    }
    if let Some(i) = n.to_ascii_lowercase().find("[col]") {
        let start = n[..i].trim_end().len();
        return n.split_at(start);
    }
    (n, "")
}

/// Names in use: raw (lower case) and bone keys of bone-creating nodes.
pub(crate) struct Taken {
    raw: HashSet<String>,
    keys: HashSet<String>,
}

/// True when the node creates its own bone in the exporter (not a compound slot, not a group,
/// not a name with a LOD suffix that deliberately merges into its part's bone).
pub(crate) fn makes_bone(scene: &Scene, i: usize) -> bool {
    let n = &scene.nodes[i];
    let slot = n.lod.is_some() && n.parent.is_some_and(|p| scene.nodes[p].kind == NodeKind::Compound);
    !slot && !matches!(n.kind, NodeKind::Group | NodeKind::Layer) && split_lod(&n.name).1.is_empty()
}

impl Taken {
    pub(crate) fn of(scene: &Scene) -> Taken {
        let mut t = Taken { raw: HashSet::new(), keys: HashSet::new() };
        for (i, n) in scene.nodes.iter().enumerate() {
            t.raw.insert(n.name.to_ascii_lowercase());
            if makes_bone(scene, i) {
                t.keys.insert(bone_key(&n.name));
            }
        }
        t
    }
    pub(crate) fn free(&self, name: &str, bone: bool) -> bool {
        !name.trim().is_empty() && !self.raw.contains(&name.to_ascii_lowercase()) && (!bone || !self.keys.contains(&bone_key(name)))
    }
    pub(crate) fn take(&mut self, name: &str, bone: bool) {
        self.raw.insert(name.to_ascii_lowercase());
        if bone {
            self.keys.insert(bone_key(name));
        }
    }
}

/// True for names the game reads as a specific vehicle bone (the families `role_note` names:
/// sirens, extras, wheels, doors, bonnet / boot, the light bones), checked exactly.
pub(crate) fn game_bone(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    let num = |stem: &str, max: u32| l.strip_prefix(stem).and_then(|r| r.parse::<u32>().ok()).is_some_and(|n| (1..=max).contains(&n));
    if num("siren", 32) || num("extra_", 14) || l == "extra_ten" || num("extralight_", 4) {
        return true;
    }
    if matches!(l.as_str(), "bonnet" | "boot" | "door_dside_f" | "door_dside_r" | "door_pside_f" | "door_pside_r") {
        return true;
    }
    if let Some(w) = l.strip_prefix("wheel_") {
        let b = w.as_bytes();
        return matches!(b, [b'l' | b'r', b'f' | b'r'] | [b'l' | b'r', b'm', b'1'..=b'3']);
    }
    role_note(&l) == Some("light source")
}

/// Trailing number of a base name: (stem, number).
fn trailing_number(base: &str) -> Option<(&str, u32)> {
    let digits = base.bytes().rev().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits == base.len() || digits > 6 {
        return None;
    }
    let (stem, num) = base.split_at(base.len() - digits);
    Some((stem, num.parse().ok()?))
}

/// The naming rule (module docs of `copy`), for one name.
pub(crate) fn rule_name(t: &Taken, name: &str, mirrored: bool, naming: &CopyNaming, bone: bool) -> String {
    let (base, suffix) = split_lod(name);
    let ok = |cand: &str| t.free(cand, bone);
    if let CopyNaming::Auto = naming {
        if mirrored {
            if let Some(m) = mirror_name(base) {
                let c = format!("{m}{suffix}");
                if ok(&c) {
                    return c;
                }
                // the counterpart exists: continue from the counterpart's name
                return rule_name(t, &c, false, naming, bone);
            }
        }
        if let Some((stem, n)) = trailing_number(base) {
            for k in n + 1..n + 1000 {
                let c = format!("{stem}{k}{suffix}");
                if ok(&c) {
                    return c;
                }
            }
        }
    }
    let sfx = match naming {
        CopyNaming::Suffix(s) if !s.is_empty() => s.as_str(),
        _ => "_copy",
    };
    let c = format!("{base}{sfx}{suffix}");
    if ok(&c) {
        return c;
    }
    (2..).map(|k| format!("{base}{sfx}{k}{suffix}")).find(|c| ok(c)).expect("a free name")
}

pub fn copy_name(scene: &Scene, name: &str, mirrored: bool, naming: &CopyNaming) -> String {
    let t = Taken::of(scene);
    let bone = split_lod(name).1.is_empty();
    rule_name(&t, name, mirrored, naming, bone)
}

// ----------------------------------------------------------------- mirror --

/// World reflection matrix of the spec's plane for `node`, and the world plane normal.
fn reflection(scene: &Scene, node: usize, spec: &MirrorSpec) -> Result<(DMat4, DVec3), MeshError> {
    let p = Plane::across(scene, node, spec.axis, spec.base);
    let (point, normal) = if p.world {
        (p.point.as_dvec3(), p.normal.as_dvec3())
    } else {
        let w = world64(scene, node);
        let nm = DMat3::from_mat4(w).inverse().transpose();
        (w.transform_point3(p.point.as_dvec3()), nm * p.normal.as_dvec3())
    };
    let n = normal.try_normalize().ok_or_else(|| inv("the mirror plane has no direction"))?;
    let lin = DMat3::IDENTITY - 2.0 * DMat3::from_cols(n * n.x, n * n.y, n * n.z);
    let t = 2.0 * n.dot(point) * n;
    Ok((DMat4::from_cols(lin.x_axis.extend(0.0), lin.y_axis.extend(0.0), lin.z_axis.extend(0.0), DVec4::new(t.x, t.y, t.z, 1.0)), n))
}

/// The node-local axis to turn back after a world reflection (the axis closest to the plane
/// normal), so the mirrored frame stays a proper rotation.
fn flip_axis(w: &DMat4, n: DVec3) -> usize {
    let cols = [w.x_axis.truncate(), w.y_axis.truncate(), w.z_axis.truncate()];
    let mut best = (0, -1.0);
    for (k, c) in cols.iter().enumerate() {
        let d = c.normalize_or_zero().dot(n).abs();
        if d > best.1 + 1e-9 {
            best = (k, d);
        }
    }
    best.0
}

fn flip_mat(k: usize) -> DMat4 {
    let mut s = DVec3::ONE;
    s[k] = -1.0;
    DMat4::from_scale(s)
}

/// `F_p * L * F_c` exactly in f32 (row `kp` and column `kc` negated).
fn flip_local(l: Mat4, kp: usize, kc: usize) -> Mat4 {
    let mut c = l.to_cols_array_2d();
    for v in c[kc].iter_mut().take(3) {
        *v = -*v;
    }
    for col in c.iter_mut() {
        col[kp] = -col[kp];
    }
    Mat4::from_cols_array_2d(&c)
}

/// ZModeler-space node axis index of a GTA joint axis (`axis_impl::hinge_vec`).
fn hinge_index(a: Axis) -> usize {
    match a {
        Axis::X => 0,
        Axis::Y => 2,
        Axis::Z => 1,
    }
}

/// Joint of a part whose frame was mirrored with local axis `k` turned back: the rotation sense
/// reverses, except about the turned-back axis itself.
pub(crate) fn mirror_joint(l: JointLimit, k: usize) -> JointLimit {
    if hinge_index(l.axis) == k {
        l
    } else {
        JointLimit { axis: l.axis, min: -l.max + 0.0, max: -l.min + 0.0 }
    }
}

/// Mesh data transformed by `d` (node-local); winding reversed when `d` mirrors. A pure axis
/// flip is applied exactly (sign changes only).
pub(crate) fn transform_mesh(m: &Mesh, d: &DMat4) -> Mesh {
    let mut out = m.clone();
    let lin = DMat3::from_mat4(*d);
    let det = lin.determinant();
    let off_diag_zero = [(0usize, 1usize), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)].iter().all(|&(c, r)| lin.col(c)[r] == 0.0);
    let diag = d.w_axis.truncate() == DVec3::ZERO && off_diag_zero && (0..3).all(|k| lin.col(k)[k].abs() == 1.0);
    if diag {
        let s = [lin.x_axis.x as f32, lin.y_axis.y as f32, lin.z_axis.z as f32];
        let f3 = |v: &mut [f32; 3]| (0..3).for_each(|k| v[k] *= s[k]);
        out.positions.iter_mut().for_each(f3);
        if let Some(n) = out.normals.as_mut() {
            n.iter_mut().for_each(f3);
        }
        if let Some(t) = out.tangents.as_mut() {
            for x in t.iter_mut() {
                (0..3).for_each(|k| x[k] *= s[k]);
                if det < 0.0 {
                    x[3] = -x[3];
                }
            }
        }
    } else {
        let nm = lin.inverse().transpose();
        for p in out.positions.iter_mut() {
            *p = d.transform_point3(Vec3::from(*p).as_dvec3()).as_vec3().to_array();
        }
        if let Some(n) = out.normals.as_mut() {
            for x in n.iter_mut() {
                *x = (nm * Vec3::from(*x).as_dvec3()).normalize_or_zero().as_vec3().to_array();
            }
        }
        if let Some(t) = out.tangents.as_mut() {
            for x in t.iter_mut() {
                let v = (lin * DVec3::new(x[0] as f64, x[1] as f64, x[2] as f64)).normalize_or_zero();
                *x = [v.x as f32, v.y as f32, v.z as f32, if det < 0.0 { -x[3] } else { x[3] }];
            }
        }
    }
    if det < 0.0 {
        for t in out.indices.chunks_exact_mut(3) {
            t.swap(1, 2);
        }
    }
    out
}

// ------------------------------------------------------------------- plan --

/// How one node is treated by a copy / mirror.
#[derive(Debug, Clone)]
struct Treat {
    /// New world transform (f64, before the copy offset).
    world: DMat4,
    /// Node-local mesh transform (None = data unchanged).
    mesh: Option<DMat4>,
    /// Frame mirrored with this local axis turned back.
    frame_flip: Option<usize>,
}

/// Nodes that travel with `top` (pre-order): its subtree with `with_children`, else only the
/// slots of compounds (a part always carries its LODs / collision).
pub(crate) fn collect(scene: &Scene, top: usize, with_children: bool) -> Vec<usize> {
    let mut out = Vec::new();
    let mut stack = vec![top];
    while let Some(i) = stack.pop() {
        out.push(i);
        let n = &scene.nodes[i];
        let keep: Vec<usize> = n.children.iter().copied().filter(|&c| with_children || (n.kind == NodeKind::Compound && scene.nodes[c].lod.is_some())).collect();
        stack.extend(keep.into_iter().rev());
    }
    out
}

/// Per-node treatment for a mirror (identity when `spec` is None).
fn treatments(scene: &Scene, set: &[usize], spec: Option<&MirrorSpec>) -> Result<BTreeMap<usize, Treat>, MeshError> {
    let top = set[0];
    let mut out: BTreeMap<usize, Treat> = BTreeMap::new();
    let refl = match spec {
        Some(s) => Some(reflection(scene, top, s)?),
        None => None,
    };
    for &i in set {
        let w = world64(scene, i);
        let parent_in = scene.nodes[i].parent.filter(|p| out.contains_key(p));
        let is_slot = scene.nodes[i].lod.is_some() && parent_in.is_some_and(|p| scene.nodes[p].kind == NodeKind::Compound);
        let mirrored = spec.is_some_and(|s| i == top || s.affect_children || is_slot);
        let t = match (mirrored, spec, refl) {
            (true, Some(s), Some((r, n))) => {
                // a slot carries the part's geometry in the part's frame: same axis turned back
                let k = match parent_in {
                    Some(p) if is_slot => out.get(&p).and_then(|t| t.frame_flip).unwrap_or_else(|| flip_axis(&w, n)),
                    _ => flip_axis(&w, n),
                };
                let f = flip_mat(k);
                let world = if s.matrix { r * w * f } else { w };
                let mesh = s.geometry.then(|| if s.matrix { f } else { w.inverse() * r * w });
                Treat { world, mesh, frame_flip: s.matrix.then_some(k) }
            }
            _ => Treat { world: w, mesh: None, frame_flip: None },
        };
        out.insert(i, t);
    }
    Ok(out)
}

/// New local of `i` (in the set, not the top) relative to its treated parent `p`.
fn child_local(scene: &Scene, i: usize, p: usize, tr: &BTreeMap<usize, Treat>) -> Mat4 {
    let (ti, tp) = (&tr[&i], &tr[&p]);
    let l = scene.nodes[i].local;
    match (tp.frame_flip, ti.frame_flip) {
        (None, None) => l,
        (Some(kp), Some(kc)) => flip_local(l, kp, kc),
        _ => (tp.world.inverse() * ti.world).as_mat4(),
    }
}

/// True when `i` is a LOD / collision / property slot of compound `p`.
pub(crate) fn is_slot_of(scene: &Scene, i: usize, p: usize) -> bool {
    scene.nodes[i].lod.is_some() && scene.nodes[i].parent == Some(p) && scene.nodes[p].kind == NodeKind::Compound
}

/// Property slots (mask 0) of a compound: the exporter appends their props to the part's bone.
fn prop_slots(scene: &Scene, i: usize) -> Vec<usize> {
    if scene.nodes[i].kind != NodeKind::Compound {
        return Vec::new();
    }
    scene.nodes[i].children.iter().copied().filter(|&c| scene.nodes[c].lod.is_some_and(|l| l.mask == 0)).collect()
}

/// Joint text the BONE of node `i` needs after the treatment, when it differs from what it
/// would get from its (copied) props and new name. The bone's props are the node's own followed
/// by its property slots' (exporter order, last value wins), so a rewritten joint goes on the
/// node and the property slots' `upfit.joint` must be dropped (`true` in the result).
fn joint_fix(scene: &Scene, i: usize, new_name: &str, new_props: &[(String, String)], frame_flip: Option<usize>) -> Option<String> {
    let n = &scene.nodes[i];
    if n.parent.is_some_and(|p| is_slot_of(scene, i, p)) {
        return None;
    }
    let slots: Vec<(String, String)> = prop_slots(scene, i).iter().flat_map(|&c| scene.nodes[c].props.iter().cloned()).collect();
    let mut orig = n.clone();
    orig.props.extend(slots.iter().cloned());
    let mut probe = orig.clone();
    probe.name = new_name.to_string();
    probe.props = new_props.to_vec();
    probe.props.extend(slots);
    // a slide only reverses along the turned-back axis itself
    if let Some(l) = node_setting(&orig).and_then(|s| s.slide()) {
        let want = if frame_flip == Some(hinge_index(l.axis)) { l.reversed() } else { l };
        return (node_setting(&probe) != Some(JointSetting::Slide(want))).then(|| want.format());
    }
    let (eff, _) = effective_joint(&orig)?;
    let want = match frame_flip {
        Some(k) => mirror_joint(eff, k),
        None => eff,
    };
    let have = effective_joint(&probe).map(|x| x.0);
    (have != Some(want)).then(|| want.format())
}

// ------------------------------------------------------------------- copy --

fn siblings(scene: &Scene, p: Option<usize>) -> &Vec<usize> {
    match p {
        Some(p) => &scene.nodes[p].children,
        None => &scene.roots,
    }
}

pub fn copy_node(scene: &Scene, node: usize, opts: &CopyOptions) -> Result<CopyOutcome, MeshError> {
    if node >= scene.nodes.len() {
        return Err(MeshError::NoNode(node));
    }
    let top = crate::axis::axis_owner(scene, node);
    let tn = &scene.nodes[top];
    if tn.kind == NodeKind::Layer {
        return Err(inv(format!("{} is a scene layer: copy the parts in it instead", tn.name)));
    }
    let mirror = opts.mirror.filter(|m| m.geometry || m.matrix);
    if opts.mesh == CopyMesh::Instance && mirror.is_some_and(|m| m.geometry) {
        return Err(inv("an instance shares its mesh, so its shape cannot be mirrored: use a full copy, or mirror the axes only"));
    }
    let set = collect(scene, top, opts.with_children);
    let tr = treatments(scene, &set, mirror.as_ref())?;
    let mirrored_top = mirror.is_some();

    // ---- parent of the copy
    let parent = match opts.parent {
        CopyParent::Same => {
            let p = tn.parent;
            if mirrored_top {
                p.map(|p| mirror_name(&scene.nodes[p].name).and_then(|m| upfit_scene::edit_rig::find_by_name(scene, &m)).unwrap_or(p))
            } else {
                p
            }
        }
        CopyParent::Node(p) => {
            if p >= scene.nodes.len() {
                return Err(MeshError::NoNode(p));
            }
            if set.contains(&p) {
                return Err(inv(format!("the copy cannot go under {}: it is part of what is copied", scene.nodes[p].name)));
            }
            Some(p)
        }
        CopyParent::TopLevel => None,
    };
    let top_pos = if parent == tn.parent {
        siblings(scene, parent).iter().position(|&c| c == top).map_or(siblings(scene, parent).len(), |k| k + 1)
    } else {
        siblings(scene, parent).len()
    };

    // ---- names
    let mut taken = Taken::of(scene);
    let mut notes_pre: Vec<String> = Vec::new();
    let mut names: BTreeMap<usize, String> = BTreeMap::new();
    let top_bone = makes_bone(scene, top);
    let top_name = match &opts.name {
        Some(n) => {
            let n = n.trim();
            // a name with a LOD suffix (`siren1_L1`) deliberately joins that bone as a LOD
            let bone = top_bone && split_lod(n).1.is_empty();
            if !taken.free(n, bone) {
                return Err(inv(format!("the name {n:?} is already used (GTA bone names must be unique: the exporter would merge the two parts into one bone)")));
            }
            if !bone && top_bone {
                notes_pre.push(format!("{n}: the LOD suffix makes the copy a lower LOD of bone {}", bone_key(n)));
            }
            n.to_string()
        }
        None => rule_name(&taken, &tn.name, mirrored_top, &opts.naming, top_bone),
    };
    taken.take(&top_name, top_bone);
    names.insert(top, top_name.clone());
    let (old_stem, _) = split_lod(&tn.name);
    let (new_stem, _) = split_lod(&top_name);
    for &i in &set[1..] {
        let n = &scene.nodes[i];
        let bone = makes_bone(scene, i);
        let mirrored_i = tr[&i].frame_flip.is_some() || tr[&i].mesh.is_some();
        // a slot of a copied compound is named after its part's new name, like the original
        // (z3d slots often repeat the part's name exactly: `extralight_1` L1, property slot);
        // slots make no bones, so they need no unique name
        if let Some(p) = n.parent.filter(|&p| is_slot_of(scene, i, p) && names.contains_key(&p)) {
            let (po, pn) = (scene.nodes[p].name.clone(), names[&p].clone());
            let (po, pn) = (split_lod(&po).0.to_string(), split_lod(&pn).0.to_string());
            if n.name.len() >= po.len() && n.name.is_char_boundary(po.len()) && n.name[..po.len()].eq_ignore_ascii_case(&po) {
                let name = format!("{pn}{}", &n.name[po.len()..]);
                taken.take(&name, false);
                names.insert(i, name);
                continue;
            }
            // a slot named after something else (authors copy parts in ZModeler and keep the
            // old slot names): name it after its new part and its slot level
            let name = match n.lod.map(|l| l.level) {
                Some(upfit_scene::LodLevel::L(k)) => format!("{pn}_L{k}"),
                Some(upfit_scene::LodLevel::Collision) => format!("{pn} [COL]"),
                _ => pn.clone(),
            };
            taken.take(&name, false);
            names.insert(i, name);
            continue;
        }
        let by_prefix = (n.name.len() > old_stem.len() && n.name.is_char_boundary(old_stem.len()) && n.name[..old_stem.len()].eq_ignore_ascii_case(old_stem)).then(|| format!("{new_stem}{}", &n.name[old_stem.len()..]));
        let name = match by_prefix {
            Some(c) if taken.free(&c, bone) => c,
            Some(c) => rule_name(&taken, &c, false, &opts.naming, bone),
            None => rule_name(&taken, &n.name, mirrored_i, &opts.naming, bone),
        };
        taken.take(&name, bone);
        names.insert(i, name);
    }

    // ---- edits, pre-order: every copy is appended (index n0 + k), parents before children
    let n0 = scene.nodes.len();
    let m0 = scene.meshes.len();
    let offset = opts.offset.as_dvec3();
    let tmat = DMat4::from_translation(offset);
    let pw = parent.map(|p| world64(scene, p)).unwrap_or(DMat4::IDENTITY);
    let mut new_index: BTreeMap<usize, usize> = BTreeMap::new();
    let mut child_count: BTreeMap<usize, usize> = BTreeMap::new();
    let mut edits = Vec::new();
    let mut meshes_added = Vec::new();
    let mut notes: Vec<String> = notes_pre;
    let mut pairs = Vec::new();
    let mut name_pairs = Vec::new();
    let mut strip_joint: HashSet<usize> = HashSet::new();
    for (k, &i) in set.iter().enumerate() {
        let src = &scene.nodes[i];
        let idx = n0 + k;
        let t = &tr[&i];
        let (local, par, pos) = if i == top {
            let unchanged = parent == src.parent && t.frame_flip.is_none() && offset == DVec3::ZERO;
            let local = if unchanged { src.local } else { (pw.inverse() * tmat * t.world).as_mat4() };
            (local, parent, top_pos)
        } else {
            let p = src.parent.expect("child of a copied node");
            let np = new_index[&p];
            let pos = *child_count.get(&np).unwrap_or(&0);
            *child_count.entry(np).or_default() += 1;
            (child_local(scene, i, p, &tr), Some(np), pos)
        };
        let name = names[&i].clone();
        let mut nd = src.clone();
        nd.name = name.clone();
        nd.parent = None;
        nd.children.clear();
        nd.local = local;
        nd.source_id = None;
        if nd.props.iter().any(|(k, _)| k == PROP_BONE_TAG) {
            nd.props.retain(|(k, _)| k != PROP_BONE_TAG);
            notes.push(format!("{name}: the bone tag override of {} was not copied (two bones must not share a tag; the tag now comes from the name)", src.name));
        }
        if let Some(j) = joint_fix(scene, i, &name, &nd.props, t.frame_flip) {
            nd.props.retain(|(k, _)| k != PROP_JOINT);
            nd.props.push((PROP_JOINT.to_string(), j.clone()));
            strip_joint.insert(i);
            notes.push(format!("{name}: hinge written as {j} (from {}{})", src.name, if t.frame_flip.is_some() { ", mirrored, so it opens the other way" } else { "" }));
        }
        // a property slot of a part whose hinge was rewritten must not override it
        if src.lod.is_some_and(|l| l.mask == 0) && src.parent.is_some_and(|p| strip_joint.contains(&p)) {
            nd.props.retain(|(k, _)| k != PROP_JOINT);
        }
        match (src.mesh, opts.mesh) {
            (Some(mi), CopyMesh::Deep) => {
                let mut mesh = match &t.mesh {
                    Some(d) => transform_mesh(&scene.meshes[mi], d),
                    None => scene.meshes[mi].clone(),
                };
                mesh.source_id = None;
                let mesh_index = m0 + meshes_added.len();
                nd.mesh = Some(mesh_index);
                let par = par.ok_or_else(|| inv(format!("{}: a mesh copy needs a parent node (top-level meshes are not supported)", src.name)))?;
                edits.push(SceneEdit::LodNodes(Box::new(LodNodesEdit { label: format!("Copy {}", src.name), remove: vec![], insert: vec![LodNodeEntry { index: idx, parent: par, pos, node: nd, mesh_index, mesh }] })));
                meshes_added.push(mesh_index);
            }
            _ => edits.push(SceneEdit::Rig(Box::new(RigEdit::InsertNode { index: idx, parent: par, pos, node: Box::new(nd) }))),
        }
        new_index.insert(i, idx);
        pairs.push((i, idx));
        name_pairs.push((src.name.clone(), name.clone()));
        if let Some(r) = role_note(&name).filter(|_| makes_bone(scene, i)) {
            if bone_key(&name) != bone_key(&src.name) {
                if game_bone(&name) {
                    notes.push(format!("{name} is a GTA bone name: in game the copy acts as that bone ({r})"));
                } else {
                    notes.push(format!("{name} is not a GTA bone name: it is exported as a custom bone, so the game gives it no {r} behaviour from its name (explicit settings such as the hinge still apply)"));
                }
            }
        }
    }

    // ---- what is not copied
    if opts.mesh == CopyMesh::Instance && set.iter().any(|&i| scene.nodes[i].mesh.is_some()) {
        notes.push("instance copy: the copy shares the original's mesh; changing the shape of one changes both, and the local-axis and auto-LOD tools refuse shared meshes until the mesh is made unique".into());
    }
    let sirens: Vec<&str> = names.iter().filter(|(i, _)| makes_bone(scene, **i)).map(|(_, n)| n.as_str()).filter(|n| n.to_ascii_lowercase().starts_with("siren") && trailing_number(n).is_some()).collect();
    if !sirens.is_empty() {
        notes.push(format!("{}: the siren setting (Lighting tab) was not changed; every siren number plays its own column of the pattern, so check the copy's column", sirens.join(", ")));
    }
    if scene.props.iter().any(|(k, _)| k.starts_with("upfit.addon.")) {
        notes.push("add-on data (ULC / ELS / DLS) was not changed: assign the copy in the add-on if it should take part".into());
    }
    if set.iter().any(|&i| scene.nodes[i].props.iter().any(|(k, _)| k == "upfit.lod.auto")) {
        notes.push("generated LODs were copied with the part (wrap the edit with upfit_lod::keep_fresh_after_copy, as the CLI does, or they show as stale)".into());
    }
    if parent.is_none() {
        notes.push("the copy is a top-level node: the exporter expects ONE top-level chassis and adds a synthetic root otherwise".into());
    }
    let what = if set.len() > 1 { format!(" (+{} children / slots)", set.len() - 1) } else { String::new() };
    let label = format!("{} {} -> {top_name}{what}", if mirrored_top { "Mirrored copy" } else { "Copy" }, tn.name);
    Ok(CopyOutcome { edit: SceneEdit::Batch { label, edits }, top: n0, nodes: pairs, meshes_added, names: name_pairs, notes })
}

// ------------------------------------------------------------ mirror in place --

pub fn mirror_object(scene: &Scene, node: usize, spec: &MirrorSpec) -> Result<Option<SceneEdit>, MeshError> {
    if node >= scene.nodes.len() {
        return Err(MeshError::NoNode(node));
    }
    if !spec.geometry && !spec.matrix {
        return Ok(None);
    }
    let top = crate::axis::axis_owner(scene, node);
    let set = collect(scene, top, spec.affect_children);
    let tr = treatments(scene, &set, Some(spec))?;
    let inset: HashSet<usize> = set.iter().copied().collect();
    let mut edits = Vec::new();
    for &i in &set {
        let n = &scene.nodes[i];
        let to = if i == top {
            match tr[&i].frame_flip {
                None => n.local,
                Some(_) => {
                    let pw = n.parent.map(|p| world64(scene, p)).unwrap_or(DMat4::IDENTITY);
                    (pw.inverse() * tr[&i].world).as_mat4()
                }
            }
        } else {
            child_local(scene, i, n.parent.expect("child"), &tr)
        };
        if to != n.local {
            edits.push(SceneEdit::Rig(Box::new(RigEdit::SetTransform { node: i, from: n.local, to })));
        }
        if let Some(j) = joint_fix(scene, i, &n.name, &n.props, tr[&i].frame_flip) {
            let from = n.props.iter().find(|(k, _)| k == PROP_JOINT).map(|x| x.1.clone());
            edits.push(SceneEdit::SetNodeProp { node: i, key: PROP_JOINT.into(), from, to: Some(j) });
            for c in prop_slots(scene, i) {
                if let Some(v) = scene.nodes[c].props.iter().find(|(k, _)| k == PROP_JOINT) {
                    edits.push(SceneEdit::SetNodeProp { node: c, key: PROP_JOINT.into(), from: Some(v.1.clone()), to: None });
                }
            }
        }
    }
    // children left out keep their world placement
    if !spec.affect_children && tr[&top].frame_flip.is_some() {
        for &c in &scene.nodes[top].children {
            if inset.contains(&c) {
                continue;
            }
            let to = (tr[&top].world.inverse() * world64(scene, c)).as_mat4();
            edits.push(SceneEdit::Rig(Box::new(RigEdit::SetTransform { node: c, from: scene.nodes[c].local, to })));
        }
    }
    let mut done: BTreeMap<usize, DMat4> = BTreeMap::new();
    for &i in &set {
        let (Some(mi), Some(d)) = (scene.nodes[i].mesh, tr[&i].mesh) else { continue };
        if let Some(prev) = done.get(&mi) {
            if !prev.abs_diff_eq(d, 1e-12) {
                return Err(inv(format!("{}'s mesh is shared with another mirrored node that needs a different mirror: make it unique first", scene.nodes[i].name)));
            }
            continue;
        }
        if crate::mesh_users(scene, mi).into_iter().any(|u| !inset.contains(&u)) {
            // typed: mirroring the shape would change the other instances too
            return Err(MeshError::SharedMesh { node: i, mesh: mi, users: crate::mesh_users(scene, mi).len() });
        }
        done.insert(mi, d);
        let m = &scene.meshes[mi];
        let after = transform_mesh(m, &d);
        edits.push(SceneEdit::Mesh(Box::new(mirror_mesh_edit(mi, m, &after, &d))));
    }
    if edits.is_empty() {
        return Ok(None);
    }
    Ok(Some(SceneEdit::Batch { label: format!("Mirror {}", scene.nodes[top].name), edits }))
}

/// Mesh edit `m` -> `after` for a mirror: the vertex streams as one affine step, the winding
/// as a face rewrite.
fn mirror_mesh_edit(mi: usize, m: &Mesh, after: &Mesh, d: &DMat4) -> upfit_scene::edit_mesh::MeshEdit {
    use upfit_scene::edit_mesh::{Ids, MeshEdit, MeshStep, Tris};
    let label = "Mirror".to_string();
    let mut steps = Vec::new();
    if let Some(a) = upfit_scene::edit_axis::affine_mesh_edit(&label, mi, m, *d) {
        steps.extend(a.steps);
    }
    let nf = m.indices.len() / 3;
    if nf > 0 && after.indices != m.indices {
        let tri = |v: &[u32]| Tris(v.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect());
        steps.push(MeshStep::SetFaces { faces: Ids((0..nf as u32).collect()), from: tri(&m.indices), to: tri(&after.indices) });
    }
    MeshEdit { label, mesh: mi, steps }
}
