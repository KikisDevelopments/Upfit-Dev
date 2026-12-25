//! Implementations behind [`crate::compound`] and `Convert to Dummy` on a compound part.

use glam::{DMat4, Mat4};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_lod::{LodNodeEntry, LodNodesEdit};
use upfit_scene::edit_rig::{NodeShape, RigEdit};
use upfit_scene::{LodLevel, LodSlot, Node, NodeKind, Scene};

use crate::axis::DummyMesh;
use crate::axis_impl::{is_mesh_prop, world64};
use crate::compound::*;
use crate::copy_impl::split_lod;
use crate::{mesh_users, MeshError};

fn inv(s: impl Into<String>) -> MeshError {
    MeshError::Invalid(s.into())
}

fn rig(e: RigEdit) -> SceneEdit {
    SceneEdit::Rig(Box::new(e))
}

fn mask_of(level: LodLevel) -> Option<u32> {
    match level {
        LodLevel::L(k) if k <= 4 => Some(1 << k),
        LodLevel::Collision => Some(32),
        _ => None,
    }
}

fn level_name(level: LodLevel) -> String {
    match level {
        LodLevel::L(k) => format!("L{k}"),
        LodLevel::Collision => "COL".into(),
        LodLevel::None => "property".into(),
        LodLevel::Other(m) => format!("mask {m}"),
    }
}

/// Slot name for `part`: `<part>_L1`, `<part> [COL]`.
fn slot_name(part: &str, level: LodLevel) -> String {
    match level {
        LodLevel::Collision => format!("{part} [COL]"),
        LodLevel::L(k) => format!("{part}_L{k}"),
        _ => part.to_string(),
    }
}

fn unique_raw(scene: &Scene, want: &str, except: &[usize], extra: &[String]) -> String {
    let taken = |c: &str| scene.nodes.iter().enumerate().any(|(i, n)| !except.contains(&i) && n.name.eq_ignore_ascii_case(c)) || extra.iter().any(|x| x.eq_ignore_ascii_case(c));
    if !taken(want) {
        return want.to_string();
    }
    let (base, suffix) = split_lod(want);
    (2..).map(|k| format!("{base}_{k}{suffix}")).find(|c| !taken(c)).unwrap()
}

/// LOD level a plain mesh name asks for (`x_L2` -> L2, `x [COL]` -> collision).
fn level_from_name(name: &str) -> Option<LodLevel> {
    let (_, suffix) = split_lod(name);
    let s = suffix.trim().to_ascii_lowercase();
    if s.contains("[col]") {
        return Some(LodLevel::Collision);
    }
    let b = s.as_bytes();
    (b.len() >= 2 && b[b.len() - 2] == b'l').then(|| LodLevel::L(b[b.len() - 1] - b'0'))
}

fn is_slot(scene: &Scene, i: usize) -> bool {
    let n = &scene.nodes[i];
    n.lod.is_some() && n.parent.is_some_and(|p| scene.nodes[p].kind == NodeKind::Compound)
}

fn is_ancestor_or_self(scene: &Scene, a: usize, mut i: usize) -> bool {
    loop {
        if i == a {
            return true;
        }
        match scene.nodes[i].parent {
            Some(p) => i = p,
            None => return false,
        }
    }
}

fn siblings(scene: &Scene, p: Option<usize>) -> &Vec<usize> {
    match p {
        Some(p) => &scene.nodes[p].children,
        None => &scene.roots,
    }
}

/// Edits applied to a simulation copy as they are recorded (positions / transforms exact).
struct Rec {
    sim: Scene,
    edits: Vec<SceneEdit>,
}

impl Rec {
    fn push(&mut self, e: SceneEdit) -> Result<(), MeshError> {
        e.apply(&mut self.sim).map_err(|x| inv(x.0))?;
        self.edits.push(e);
        Ok(())
    }
}

pub fn plan(scene: &Scene, node: usize, opts: &CompoundOptions) -> Result<(CompoundPlan, SceneEdit), MeshError> {
    let n = scene.nodes.get(node).ok_or(MeshError::NoNode(node))?;
    if is_slot(scene, node) {
        let p = &scene.nodes[n.parent.unwrap()];
        return Err(inv(format!("{} is already the {} slot of part {}", n.name, level_name(n.lod.unwrap().level), p.name)));
    }
    let mut notes = Vec::new();
    let mesh_mode = n.kind == NodeKind::Mesh && n.mesh.is_some();
    let part = match n.kind {
        NodeKind::Mesh if mesh_mode => scene.nodes.len(),
        NodeKind::Dummy | NodeKind::Group | NodeKind::Compound => node,
        _ => return Err(inv(format!("{} cannot become a compound part (a {:?} node without geometry)", n.name, n.kind))),
    };
    let part_name = n.name.clone();

    // ---- which nodes become which slot
    let mut slots: Vec<(usize, LodLevel)> = Vec::new();
    if mesh_mode {
        slots.push((node, LodLevel::L(0)));
    }
    if opts.slots.is_empty() {
        let pool: Vec<usize> = n.children.iter().copied().chain(siblings(scene, n.parent).iter().copied().filter(|&s| s != node)).collect();
        for c in pool {
            let cn = &scene.nodes[c];
            if cn.mesh.is_none() || is_slot(scene, c) || !cn.children.is_empty() {
                continue;
            }
            let is_child = cn.parent == Some(node);
            let (base, _) = split_lod(&cn.name);
            let named_for_part = base.eq_ignore_ascii_case(&part_name) || base.eq_ignore_ascii_case(&format!("{part_name}_mesh"));
            let level = match level_from_name(&cn.name) {
                Some(l) if named_for_part => Some(l),
                None if is_child && base.eq_ignore_ascii_case(&format!("{part_name}_mesh")) => Some(LodLevel::L(0)),
                _ => None,
            };
            if let Some(l) = level {
                if !slots.iter().any(|(_, x)| *x == l) {
                    slots.push((c, l));
                }
            }
        }
        // a dummy with exactly one plain mesh child: that is its L0
        if !mesh_mode && !slots.iter().any(|(_, l)| *l == LodLevel::L(0)) && n.kind != NodeKind::Compound {
            let meshes: Vec<usize> = n.children.iter().copied().filter(|&c| scene.nodes[c].mesh.is_some() && !is_slot(scene, c) && !slots.iter().any(|(s, _)| *s == c)).collect();
            if meshes.len() == 1 && scene.nodes[meshes[0]].children.is_empty() {
                slots.push((meshes[0], LodLevel::L(0)));
            }
        }
    } else {
        for &(s, l) in &opts.slots {
            if s >= scene.nodes.len() {
                return Err(MeshError::NoNode(s));
            }
            if !(mesh_mode && s == node) {
                slots.push((s, l));
            }
        }
    }
    // ---- validation
    let mut used: Vec<LodLevel> = if n.kind == NodeKind::Compound { n.children.iter().filter_map(|&c| scene.nodes[c].lod.map(|l| l.level)).collect() } else { Vec::new() };
    for &(s, l) in &slots {
        let sn = &scene.nodes[s];
        if mask_of(l).is_none() {
            return Err(inv(format!("{}: {} is not a LOD (L0..L4) or collision slot", sn.name, level_name(l))));
        }
        if sn.mesh.is_none() {
            return Err(inv(format!("{} has no geometry: only mesh nodes go into LOD / collision slots", sn.name)));
        }
        if is_slot(scene, s) {
            return Err(inv(format!("{} is already a slot of {}", sn.name, scene.nodes[sn.parent.unwrap()].name)));
        }
        if !(mesh_mode && s == node) && is_ancestor_or_self(scene, s, node) {
            return Err(inv(format!("{} contains the part: it cannot become one of its slots", sn.name)));
        }
        if used.contains(&l) {
            return Err(inv(format!("{}: the {} slot of {} is already filled", sn.name, level_name(l), part_name)));
        }
        used.push(l);
    }
    if slots.is_empty() {
        return Err(inv(format!("{part_name} is already a compound part and nothing was given to put in its slots")));
    }
    if !used.contains(&LodLevel::L(0)) {
        return Err(inv(format!("{part_name}: no mesh for the L0 slot (give one, e.g. the `{part_name}_mesh` child that Convert to Dummy left)")));
    }

    // ---- the compound node
    let mut r = Rec { sim: scene.clone_without_textures(), edits: Vec::new() };
    if mesh_mode {
        let pos = siblings(scene, n.parent).iter().position(|&c| c == node).ok_or_else(|| inv("node is not linked"))?;
        let mut c = Node::new(n.name.clone(), NodeKind::Compound);
        c.local = n.local;
        c.flags = n.flags;
        c.source_class = Some("CCompoundNode".into());
        c.props = n.props.iter().filter(|(k, _)| !is_mesh_prop(k)).cloned().collect();
        r.push(rig(RigEdit::InsertNode { index: part, parent: n.parent, pos, node: Box::new(c) }))?;
        r.push(rig(RigEdit::Reparent { node, from_parent: n.parent, from_pos: pos + 1, to_parent: Some(part), to_pos: 0 }))?;
        if n.local != Mat4::IDENTITY {
            r.push(rig(RigEdit::SetTransform { node, from: n.local, to: Mat4::IDENTITY }))?;
        }
        // its other children belong to the part (same frame: locals unchanged)
        for &ch in &n.children {
            if slots.iter().any(|(s, _)| *s == ch) {
                continue;
            }
            let from_pos = r.sim.nodes[node].children.iter().position(|&x| x == ch).unwrap();
            let to_pos = r.sim.nodes[part].children.len();
            r.push(rig(RigEdit::Reparent { node: ch, from_parent: Some(node), from_pos, to_parent: Some(part), to_pos }))?;
        }
        let mesh_props: Vec<(String, String)> = n.props.iter().filter(|(k, _)| is_mesh_prop(k)).cloned().collect();
        if mesh_props != n.props {
            r.push(rig(RigEdit::SetProps { node, from: n.props.clone(), to: mesh_props }))?;
        }
    } else if n.kind != NodeKind::Compound {
        r.push(rig(RigEdit::SetKind { node, from: NodeShape::of(n), to: NodeShape { kind: NodeKind::Compound, lod: None, source_class: Some("CCompoundNode".into()) } }))?;
    }

    // ---- slots
    let mut reexpressed = Vec::new();
    let mut plan_slots = Vec::new();
    let mut new_names: Vec<String> = Vec::new();
    for &(s, level) in &slots {
        let sn = r.sim.nodes[s].clone();
        // children of a slot are not exported: move them to the part, keeping their world place
        for &ch in &sn.children {
            let e = upfit_scene::edit_rig::reparent_keep_world(&r.sim, ch, Some(part)).map_err(|e| inv(e.0))?;
            r.push(e)?;
            notes.push(format!("{} moved from {} to the part (children of a slot are not exported)", r.sim.nodes[ch].name, sn.name));
        }
        // geometry into the part's axes
        let ws = world64(&r.sim, s);
        let wp = world64(&r.sim, part);
        if !ws.abs_diff_eq(wp, 1e-6) {
            let mi = sn.mesh.unwrap();
            if mesh_users(&r.sim, mi).len() > 1 {
                return Err(inv(format!("{}'s mesh is shared with another node and does not sit at the part's axes: make it unique first", sn.name)));
            }
            let d: DMat4 = wp.inverse() * ws;
            if let Some(m) = upfit_scene::edit_axis::affine_mesh_edit(&format!("Slot {}", sn.name), mi, &r.sim.meshes[mi], d) {
                r.push(SceneEdit::Mesh(Box::new(m)))?;
                reexpressed.push(s);
            }
        }
        if r.sim.nodes[s].parent != Some(part) {
            let from_parent = r.sim.nodes[s].parent;
            let from_pos = siblings(&r.sim, from_parent).iter().position(|&c| c == s).unwrap();
            let to_pos = r.sim.nodes[part].children.len();
            r.push(rig(RigEdit::Reparent { node: s, from_parent, from_pos, to_parent: Some(part), to_pos }))?;
        }
        if r.sim.nodes[s].local != Mat4::IDENTITY {
            r.push(rig(RigEdit::SetTransform { node: s, from: r.sim.nodes[s].local, to: Mat4::IDENTITY }))?;
        }
        let to = NodeShape { kind: NodeKind::Mesh, lod: Some(LodSlot::from_mask(mask_of(level).unwrap())), source_class: r.sim.nodes[s].source_class.clone() };
        r.push(rig(RigEdit::SetKind { node: s, from: NodeShape::of(&r.sim.nodes[s]), to }))?;
        let want = slot_name(&part_name, level);
        let cur = r.sim.nodes[s].name.clone();
        let name = if cur.eq_ignore_ascii_case(&want) { cur.clone() } else { unique_raw(&r.sim, &want, &[s], &new_names) };
        if name != cur {
            r.push(rig(RigEdit::Rename { node: s, from: cur, to: name.clone() }))?;
        }
        let bone_props: Vec<String> = r.sim.nodes[s].props.iter().filter(|(k, _)| !is_mesh_prop(k)).map(|(k, _)| k.clone()).collect();
        if !bone_props.is_empty() {
            notes.push(format!("{name}: its own properties ({}) are ignored in a slot; the part's are used", bone_props.join(", ")));
        }
        new_names.push(name.clone());
        plan_slots.push((s, level, name));
    }
    let label = format!("Convert {part_name} to compound ({} slot{})", plan_slots.len(), if plan_slots.len() == 1 { "" } else { "s" });
    // a dummy child with the part's own name (what Convert to Dummy left of a property slot,
    // e.g. ZModeler's RotX/RotY/RotZ options) becomes the property slot again
    if opts.slots.is_empty() && n.kind != NodeKind::Compound {
        for &c in &n.children {
            let cn = &r.sim.nodes[c];
            if cn.kind == NodeKind::Dummy && cn.mesh.is_none() && cn.children.is_empty() && cn.lod.is_none() && cn.name.eq_ignore_ascii_case(&part_name) {
                let to = NodeShape { kind: NodeKind::Dummy, lod: Some(LodSlot::from_mask(0)), source_class: cn.source_class.clone() };
                let from = NodeShape::of(cn);
                let name = cn.name.clone();
                r.push(rig(RigEdit::SetKind { node: c, from, to }))?;
                plan_slots.push((c, LodLevel::None, name));
            }
        }
    }
    Ok((CompoundPlan { part, name: part_name, slots: plan_slots, reexpressed, notes }, SceneEdit::Batch { label, edits: r.edits }))
}

/// Convert to Dummy on a compound part (ZModeler's Dismiss + Convert to Dummy): the part node
/// stays (same index, name, axes, bone properties) and becomes a dummy; its LOD slots become
/// plain mesh children named `<part>_L0`..`_L4` (the exporter reads the level from the suffix
/// and draws them on the dummy's bone) and the collision slot `<part> [COL]`. `Discard` removes
/// the slot meshes instead (the siren recipe on a copied lens). Property slots (mask 0) have no
/// dummy equivalent and are refused.
pub fn compound_to_dummy(scene: &Scene, node: usize, mesh: DummyMesh) -> Result<SceneEdit, MeshError> {
    let n = &scene.nodes[node];
    let slots: Vec<usize> = n.children.iter().copied().filter(|&c| scene.nodes[c].lod.is_some()).collect();
    let is_prop = |c: usize| scene.nodes[c].lod.is_some_and(|l| l.mask == 0);
    if let Some(&c) = slots.iter().find(|&&c| !is_prop(c) && mask_of(scene.nodes[c].lod.unwrap().level).is_none()) {
        return Err(inv(format!(
            "{}: slot {} is a {} slot (an effect state such as dirt / burn); a dummy has no place for it. Move it out of the part first",
            n.name,
            scene.nodes[c].name,
            level_name(scene.nodes[c].lod.unwrap().level)
        )));
    }
    if let Some(&c) = slots.iter().find(|&&c| is_prop(c) && (scene.nodes[c].mesh.is_some() || !scene.nodes[c].children.is_empty())) {
        return Err(inv(format!("{}: property slot {} carries geometry or children; move them out of the part first", n.name, scene.nodes[c].name)));
    }
    let keep = mesh == DummyMesh::KeepAsChild;
    let mut r = Rec { sim: scene.clone_without_textures(), edits: Vec::new() };
    r.push(rig(RigEdit::SetKind { node, from: NodeShape::of(n), to: NodeShape { kind: NodeKind::Dummy, lod: None, source_class: Some("CDummyNode".into()) } }))?;
    // property slots (ZModeler options such as RotX/RotY/RotZ, bone props): they become dummy
    // children with the PART'S name, so the exporter merges them into the same bone as before
    for &c in slots.iter().filter(|&&c| is_prop(c)) {
        let cn = scene.nodes[c].clone();
        r.push(rig(RigEdit::SetKind { node: c, from: NodeShape::of(&cn), to: NodeShape { kind: NodeKind::Dummy, lod: None, source_class: cn.source_class.clone() } }))?;
        if cn.name != n.name {
            r.push(rig(RigEdit::Rename { node: c, from: cn.name.clone(), to: n.name.clone() }))?;
        }
    }
    let slots: Vec<usize> = slots.into_iter().filter(|&c| !is_prop(c)).collect();
    let mut names: Vec<String> = Vec::new();
    for &c in &slots {
        let cn = scene.nodes[c].clone();
        if !keep {
            continue;
        }
        let level = cn.lod.unwrap().level;
        r.push(rig(RigEdit::SetKind { node: c, from: NodeShape::of(&cn), to: NodeShape { kind: NodeKind::Mesh, lod: None, source_class: cn.source_class.clone() } }))?;
        let want = slot_name(&n.name, level);
        if !cn.name.eq_ignore_ascii_case(&want) {
            let name = unique_raw(&r.sim, &want, &[c], &names);
            r.push(rig(RigEdit::Rename { node: c, from: cn.name.clone(), to: name.clone() }))?;
            names.push(name);
        }
    }
    if !keep {
        let mut remove = Vec::new();
        for &c in &slots {
            let cn = &r.sim.nodes[c];
            if !cn.children.is_empty() {
                return Err(inv(format!("{} has children: move them before discarding the slot meshes", cn.name)));
            }
            let Some(mi) = cn.mesh else { continue };
            if mesh_users(&r.sim, mi).len() > 1 {
                return Err(inv(format!("{}'s mesh is shared with another node: it cannot be discarded", cn.name)));
            }
            let mut nn = cn.clone();
            nn.parent = None;
            nn.children.clear();
            let pos = r.sim.nodes[node].children.iter().position(|&x| x == c).unwrap();
            remove.push(LodNodeEntry { index: c, parent: node, pos, node: nn, mesh_index: mi, mesh: r.sim.meshes[mi].clone() });
        }
        if !remove.is_empty() {
            r.push(SceneEdit::LodNodes(Box::new(LodNodesEdit { label: format!("Convert {} to dummy", n.name), remove, insert: vec![] })))?;
        }
    }
    Ok(SceneEdit::Batch { label: format!("Convert {} to dummy{}", n.name, if keep { "" } else { " (meshes discarded)" }), edits: r.edits })
}
