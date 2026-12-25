//! Implementations behind [`crate::axis`].

use std::collections::BTreeSet;

use glam::{DMat3, DMat4, DVec3, Mat4, Vec3};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_axis::{affine_mesh_edit, LABEL_PREFIX};
use upfit_scene::edit_lod::{LodNodeEntry, LodNodesEdit};
use upfit_scene::edit_rig::RigEdit;
use upfit_scene::joint::{self, Axis, JointLimit, JointSetting, PROP_JOINT};
use upfit_scene::{LodLevel, Node, NodeKind, Scene};

use crate::axis::*;
use crate::select::SubSelection;
use crate::{mesh_users, MeshError};

type R = Result<Option<SceneEdit>, MeshError>;

fn inv(s: impl Into<String>) -> MeshError {
    MeshError::Invalid(s.into())
}

fn check_node(scene: &Scene, node: usize) -> Result<(), MeshError> {
    if node >= scene.nodes.len() {
        return Err(MeshError::NoNode(node));
    }
    Ok(())
}

pub fn axis_owner(scene: &Scene, node: usize) -> usize {
    let Some(n) = scene.nodes.get(node) else { return node };
    match (n.lod, n.parent) {
        (Some(_), Some(p)) if scene.nodes[p].kind == NodeKind::Compound => p,
        _ => node,
    }
}

fn d(m: Mat4) -> DMat4 {
    m.as_dmat4()
}

/// World transform in f64 from the f32 locals.
pub(crate) fn world64(scene: &Scene, mut i: usize) -> DMat4 {
    let mut m = d(scene.nodes[i].local);
    while let Some(p) = scene.nodes[i].parent {
        m = d(scene.nodes[p].local) * m;
        i = p;
    }
    m
}

fn parent_world64(scene: &Scene, node: usize) -> DMat4 {
    scene.nodes[node].parent.map(|p| world64(scene, p)).unwrap_or(DMat4::IDENTITY)
}

/// Slot children of a compound that carry geometry with the part (LOD levels, collision).
pub(crate) fn slot_children(scene: &Scene, owner: usize) -> Vec<usize> {
    if scene.nodes[owner].kind != NodeKind::Compound {
        return Vec::new();
    }
    scene.nodes[owner].children.iter().copied().filter(|&c| scene.nodes[c].lod.is_some()).collect()
}

fn is_display_slot(scene: &Scene, c: usize) -> bool {
    scene.nodes[c].lod.is_none_or(|l| matches!(l.level, LodLevel::L(0) | LodLevel::None))
}

/// Positions of the owner's own mesh and its L0 slot meshes, in the owner's axes.
fn carried_positions(scene: &Scene, owner: usize) -> Vec<DVec3> {
    let mut out = Vec::new();
    let mut add = |node: usize, m: DMat4| {
        if let Some(mi) = scene.nodes[node].mesh {
            out.extend(scene.meshes[mi].positions.iter().map(|p| m.transform_point3(Vec3::from(*p).as_dvec3())));
        }
    };
    add(owner, DMat4::IDENTITY);
    for c in slot_children(scene, owner) {
        if is_display_slot(scene, c) {
            add(c, d(scene.nodes[c].local));
        }
    }
    out
}

fn center_of(ps: &[DVec3], mode: CenterMode) -> Option<DVec3> {
    if ps.is_empty() {
        return None;
    }
    Some(match mode {
        CenterMode::BoundsCenter => {
            let (lo, hi) = ps.iter().fold((DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
            (lo + hi) * 0.5
        }
        CenterMode::VertexAverage => ps.iter().copied().sum::<DVec3>() / ps.len() as f64,
    })
}

pub fn geometry_center(scene: &Scene, node: usize, mode: CenterMode) -> Option<Vec3> {
    scene.nodes.get(node)?;
    let o = axis_owner(scene, node);
    let c = center_of(&carried_positions(scene, o), mode)?;
    Some(world64(scene, o).transform_point3(c).as_vec3())
}

/// Orthonormal rotation part (columns normalised; None when degenerate).
fn rotation_of(m: &DMat4) -> Option<DMat3> {
    let l = DMat3::from_mat4(*m);
    let (x, y, z) = (l.x_axis.length(), l.y_axis.length(), l.z_axis.length());
    if x < 1e-12 || y < 1e-12 || z < 1e-12 {
        return None;
    }
    Some(DMat3::from_cols(l.x_axis / x, l.y_axis / y, l.z_axis / z))
}

/// Direction of a GTA bone axis in ZModeler-space node axes, for slides: a plain vector under
/// `(x, y, z) -> (-x, -z, y)`, unlike the pseudo-vector of a hinge.
fn slide_vec(a: Axis) -> DVec3 {
    match a {
        Axis::X => -DVec3::X,
        Axis::Y => -DVec3::Z,
        Axis::Z => DVec3::Y,
    }
}

/// Hinge vector of a GTA joint axis in ZModeler-space node axes (`upfit_scene::joint` docs and
/// `upfit_export::rig::rot_to_gta`): GTA X = ZM +X, GTA Y = ZM +Z, GTA Z = ZM -Y; angles keep
/// their sign.
pub(crate) fn hinge_vec(a: Axis) -> DVec3 {
    match a {
        Axis::X => DVec3::X,
        Axis::Y => DVec3::Z,
        Axis::Z => -DVec3::Y,
    }
}

/// Effective joint of a node: explicit `upfit.joint`, else ZModeler options, else the vanilla
/// default for its name (the exporter's precedence).
pub(crate) fn effective_joint(n: &Node) -> Option<(JointLimit, &'static str)> {
    match joint::node_setting(n) {
        Some(JointSetting::Limit(l)) => return Some((l, "upfit.joint")),
        Some(JointSetting::None | JointSetting::Slide(_)) => return None,
        None => {}
    }
    if let Some(l) = joint::from_zmodeler(&n.props) {
        return Some((l, "ZModeler RotX/RotY/RotZ"));
    }
    joint::vanilla_default(&n.name).map(|l| (l, "vanilla default"))
}

pub(crate) fn role_note(name: &str) -> Option<&'static str> {
    let l = name.to_ascii_lowercase();
    if l.starts_with("siren") {
        return Some("siren light source");
    }
    if l.starts_with("extra_") {
        return Some("extra bone (the part's pivot in game)");
    }
    if l.starts_with("wheel_") {
        return Some("wheel centre (the axle in game)");
    }
    if l.starts_with("door_") || l == "bonnet" || l == "boot" {
        return Some("hinge point");
    }
    const LIGHTS: &[&str] = &[
        "headlight_l", "headlight_r", "taillight_l", "taillight_r", "indicator_lf", "indicator_rf", "indicator_lr", "indicator_rr", "brakelight_l", "brakelight_r", "brakelight_m", "reversinglight_l", "reversinglight_r", "extralight_1", "extralight_2", "extralight_3", "extralight_4", "taxi",
    ];
    LIGHTS.contains(&l.as_str()).then_some("light source")
}

struct Built {
    plan: AxisPlan,
    edits: Vec<SceneEdit>,
}

fn build(scene: &Scene, node: usize, to_world: Mat4, opts: AxisOptions, label: &str) -> Result<Option<Built>, MeshError> {
    check_node(scene, node)?;
    let owner = axis_owner(scene, node);
    let w1_req = d(to_world);
    if !w1_req.is_finite() || w1_req.determinant().abs() < 1e-12 {
        return Err(inv("the new axes are degenerate (zero scale or not a number)"));
    }
    let pw = parent_world64(scene, owner);
    if pw.determinant().abs() < 1e-12 {
        return Err(inv("the parent's axes are degenerate"));
    }
    let local0 = scene.nodes[owner].local;
    let local1 = (pw.inverse() * w1_req).as_mat4();
    if local1 == local0 {
        return Ok(None);
    }
    let w0 = world64(scene, owner);
    let w1 = pw * d(local1);
    let mut plan = AxisPlan { owner, from_world: w0.as_mat4(), to_world: w1.as_mat4(), to_local: local1, meshes: Vec::new(), children: Vec::new(), joint: None, notes: Vec::new() };
    let name = scene.nodes[owner].name.clone();
    // geometry carriers: the owner and its LOD / collision slot children; their meshes are
    // re-expressed, any other child of a carrier keeps its world transform
    let mut carriers = vec![(owner, w1.inverse() * w0)];
    for c in slot_children(scene, owner) {
        let lc = d(scene.nodes[c].local);
        if lc.determinant().abs() < 1e-12 {
            return Err(inv(format!("slot {} has a degenerate transform", scene.nodes[c].name)));
        }
        carriers.push((c, lc.inverse() * w1.inverse() * w0 * lc));
    }
    let carrier_set: BTreeSet<usize> = carriers.iter().map(|c| c.0).collect();
    let mut mesh_d: Vec<(usize, DMat4, Vec<usize>)> = Vec::new();
    for &(c, dc) in &carriers {
        let Some(mi) = scene.nodes[c].mesh else { continue };
        if mi >= scene.meshes.len() {
            return Err(MeshError::NoMesh(c));
        }
        let outside: Vec<String> = mesh_users(scene, mi).into_iter().filter(|u| !carrier_set.contains(u)).map(|u| scene.nodes[u].name.clone()).collect();
        if !outside.is_empty() {
            // typed: the UI offers "make unique and continue"
            return Err(MeshError::SharedMesh { node: c, mesh: mi, users: mesh_users(scene, mi).len() });
        }
        match mesh_d.iter_mut().find(|(m, _, _)| *m == mi) {
            Some((_, d0, us)) => {
                if !d0.abs_diff_eq(dc, 1e-12) {
                    return Err(inv(format!("the mesh of {} is shared by two slots placed differently: cannot keep both in place", scene.nodes[c].name)));
                }
                us.push(c);
            }
            None => mesh_d.push((mi, dc, vec![c])),
        }
    }
    let mut edits = vec![SceneEdit::Rig(Box::new(RigEdit::SetTransform { node: owner, from: local0, to: local1 }))];
    for (mi, dm, users) in &mesh_d {
        if let Some(me) = affine_mesh_edit(label, *mi, &scene.meshes[*mi], *dm) {
            edits.push(SceneEdit::Mesh(Box::new(me)));
        }
        plan.meshes.push((*mi, users.clone()));
    }
    for &(c, dc) in &carriers {
        for &k in &scene.nodes[c].children {
            if carrier_set.contains(&k) {
                continue;
            }
            let from = scene.nodes[k].local;
            let to = (dc * d(from)).as_mat4();
            if to != from {
                edits.push(SceneEdit::Rig(Box::new(RigEdit::SetTransform { node: k, from, to })));
            }
            plan.children.push(k);
        }
    }
    // consequences
    let moved = (w1.w_axis.truncate() - w0.w_axis.truncate()).length();
    if moved > 1e-6 {
        let what = role_note(&name).unwrap_or("bone origin");
        plan.notes.push(format!("{name}: {what} moves {moved:.3} m"));
    }
    if w1.determinant() < 0.0 {
        plan.notes.push(format!("{name}: the new axes are mirrored; the exporter writes a mirrored bone unrotated"));
    }
    let (r0, r1) = (rotation_of(&w0), rotation_of(&w1));
    let rotated = match (r0, r1) {
        (Some(a), Some(b)) => !a.abs_diff_eq(b, 1e-9),
        _ => true,
    };
    if rotated {
        if name.to_ascii_lowercase().starts_with("wheel_") {
            plan.notes.push(format!("{name}: wheel axes rotated - the exporter writes wheel geometry relative to the bone origin only, keep wheel axes parallel to the car (Reset to World orientation) unless tested in game"));
        }
        // a slide keeps its direction in the world like a hinge does
        if let Some(l) = joint::node_setting(&scene.nodes[owner]).and_then(|s| s.slide()) {
            let mut kept = false;
            if let (HingeRule::KeepWorldHinge, Some(a), Some(b)) = (opts.hinge, r0, r1) {
                let u = b.transpose() * a * slide_vec(l.axis);
                let cos_tol = (0.1f64).to_radians().cos();
                if let Some(ax) = [Axis::X, Axis::Y, Axis::Z].into_iter().find(|ax| u.dot(slide_vec(*ax)).abs() > cos_tol) {
                    kept = true;
                    let same = joint::SlideLimit::new(ax, l.min, l.max);
                    let nl = if u.dot(slide_vec(ax)) > 0.0 { same } else { same.reversed() };
                    if nl != l {
                        let to = nl.format();
                        plan.joint = Some((upfit_scene::edit_rig::prop(&scene.nodes[owner], PROP_JOINT).map(str::to_string), to.clone()));
                        plan.notes.push(format!("{name}: slide direction kept, {} rewritten as {to}", l.format()));
                        edits.extend(upfit_scene::edit_rig::set_prop(scene, owner, PROP_JOINT, Some(to)));
                    }
                }
            }
            if !kept {
                plan.notes.push(format!("{name}: {} turns with the axes", l.format()));
            }
        }
        if let Some((lim, src)) = effective_joint(&scene.nodes[owner]) {
            match (opts.hinge, r0, r1) {
                (HingeRule::FollowAxes, _, _) => plan.notes.push(format!("{name}: hinge {} ({src}) turns with the axes", lim.format())),
                (HingeRule::KeepWorldHinge, Some(a), Some(b)) if (a.determinant() > 0.0) == (b.determinant() > 0.0) => {
                    let u = b.transpose() * a * hinge_vec(lim.axis);
                    let cos_tol = (0.1f64).to_radians().cos();
                    let hit = [Axis::X, Axis::Y, Axis::Z].into_iter().find_map(|ax| {
                        let c = u.dot(hinge_vec(ax));
                        (c.abs() > cos_tol).then_some((ax, c > 0.0))
                    });
                    match hit {
                        Some((ax, same)) => {
                            let nl = if same { JointLimit::new(ax, lim.min, lim.max) } else { JointLimit::new(ax, -lim.max + 0.0, -lim.min + 0.0) };
                            if nl != lim {
                                let from = upfit_scene::edit_rig::prop(&scene.nodes[owner], PROP_JOINT).map(str::to_string);
                                let to = nl.format();
                                plan.joint = Some((from, to.clone()));
                                plan.notes.push(format!("{name}: hinge kept in place, {} ({src}) rewritten as {to}", lim.format()));
                                if let Some(e) = upfit_scene::edit_rig::set_prop(scene, owner, PROP_JOINT, Some(to)) {
                                    edits.push(e);
                                }
                            }
                        }
                        None => plan.notes.push(format!("{name}: hinge {} lines up with none of the new axes; it now turns with the axes", lim.format())),
                    }
                }
                _ => plan.notes.push(format!("{name}: hinge {} ({src}) turns with the axes (mirrored or degenerate axes)", lim.format())),
            }
        }
    }
    Ok(Some(Built { plan, edits }))
}

pub fn plan_axis(scene: &Scene, node: usize, to_world: Mat4, opts: AxisOptions) -> Result<AxisPlan, MeshError> {
    check_node(scene, node)?;
    match build(scene, node, to_world, opts, LABEL_PREFIX)? {
        Some(b) => Ok(b.plan),
        None => {
            let o = axis_owner(scene, node);
            let w = scene.world_transform(o);
            Ok(AxisPlan { owner: o, from_world: w, to_world: w, to_local: scene.nodes[o].local, meshes: vec![], children: vec![], joint: None, notes: vec!["the axes are already there".into()] })
        }
    }
}

pub fn set_axis(scene: &Scene, node: usize, to_world: Mat4, opts: AxisOptions, verb: Option<&str>) -> R {
    check_node(scene, node)?;
    let o = axis_owner(scene, node);
    let label = format!("{LABEL_PREFIX}: {} {}", verb.unwrap_or("Set"), scene.nodes[o].name);
    Ok(build(scene, node, to_world, opts, &label)?.map(|b| SceneEdit::Batch { label, edits: b.edits }))
}

fn with_origin(w: Mat4, p: Vec3) -> Mat4 {
    let mut m = w;
    m.w_axis = p.extend(1.0);
    m
}

pub fn center_axis(scene: &Scene, node: usize, mode: CenterMode, opts: AxisOptions) -> R {
    check_node(scene, node)?;
    let o = axis_owner(scene, node);
    let Some(c) = geometry_center(scene, o, mode) else { return Err(inv(format!("{} has no geometry to centre on", scene.nodes[o].name))) };
    set_axis(scene, o, with_origin(scene.world_transform(o), c), opts, Some("Centre"))
}

pub fn center_axis_on(scene: &Scene, node: usize, sel: &SubSelection, opts: AxisOptions) -> R {
    let g = crate::node_geometry(scene, node)?;
    let verts = sel.vertex_set(&g.topo);
    if verts.is_empty() {
        return Err(inv("nothing selected"));
    }
    let w = world64(scene, node);
    let ps: Vec<DVec3> = verts.iter().map(|&v| g.topo.positions[v as usize].as_dvec3()).collect();
    let c = center_of(&ps, CenterMode::BoundsCenter).expect("non-empty");
    let o = axis_owner(scene, node);
    set_axis(scene, o, with_origin(scene.world_transform(o), w.transform_point3(c).as_vec3()), opts, Some("Centre on selection"))
}

pub fn axis_to_point(scene: &Scene, node: usize, p: Vec3, opts: AxisOptions) -> R {
    check_node(scene, node)?;
    if !p.is_finite() {
        return Err(inv("the point is not a number"));
    }
    let o = axis_owner(scene, node);
    set_axis(scene, o, with_origin(scene.world_transform(o), p), opts, Some("Move to point"))
}

pub fn reset_axis_to_world(scene: &Scene, node: usize, what: AxisReset, opts: AxisOptions) -> R {
    check_node(scene, node)?;
    let o = axis_owner(scene, node);
    let to = match what {
        AxisReset::Full => Mat4::IDENTITY,
        AxisReset::Orientation => Mat4::from_translation(scene.world_transform(o).w_axis.truncate()),
    };
    set_axis(scene, o, to, opts, Some("Reset to world"))
}

pub fn reset_axis_to_parent(scene: &Scene, node: usize, opts: AxisOptions) -> R {
    check_node(scene, node)?;
    let o = axis_owner(scene, node);
    let to = scene.nodes[o].parent.map(|p| scene.world_transform(p)).unwrap_or(Mat4::IDENTITY);
    set_axis(scene, o, to, opts, Some("Reset to parent"))
}

pub fn copy_axis_from(scene: &Scene, node: usize, from: usize, opts: AxisOptions) -> R {
    check_node(scene, node)?;
    check_node(scene, from)?;
    let o = axis_owner(scene, node);
    if axis_owner(scene, from) == o {
        return Ok(None);
    }
    set_axis(scene, o, scene.world_transform(from), opts, Some(&format!("Copy from {} to", scene.nodes[from].name)))
}

pub fn move_axis(scene: &Scene, node: usize, delta: AxisDelta, opts: AxisOptions) -> R {
    check_node(scene, node)?;
    if !delta.translate.is_finite() || !delta.rotate.is_finite() {
        return Err(inv("the offset is not a number"));
    }
    let o = axis_owner(scene, node);
    let w0 = scene.world_transform(o);
    let q = delta.rotate.normalize();
    let to = match delta.space {
        crate::xform::Axes::Local => w0 * Mat4::from_translation(delta.translate) * Mat4::from_quat(q),
        crate::xform::Axes::World => {
            let origin = w0.w_axis.truncate() + delta.translate;
            let lin = Mat4::from_quat(q) * with_origin(w0, Vec3::ZERO);
            with_origin(lin, origin)
        }
    };
    set_axis(scene, o, to, opts, Some("Move"))
}

// ---------------------------------------------------------- convert to dummy --

/// Node properties that describe the geometry (stay with the mesh); everything else is bone /
/// part data and moves to the dummy.
pub(crate) fn is_mesh_prop(k: &str) -> bool {
    matches!(k, "upfit.vertex_ids" | "upfit.col_surfaces" | "upfit.mesh.split_groups" | "upfit.col_generated") || k.starts_with("upfit.lod.")
}

fn unique_name(scene: &Scene, base: &str) -> String {
    if !scene.nodes.iter().any(|n| n.name.eq_ignore_ascii_case(base)) {
        return base.to_string();
    }
    (2..).map(|k| format!("{base}{k}")).find(|n| !scene.nodes.iter().any(|x| x.name.eq_ignore_ascii_case(n))).unwrap()
}

pub fn convert_to_dummy(scene: &Scene, node: usize, mesh: DummyMesh) -> Result<SceneEdit, MeshError> {
    check_node(scene, node)?;
    let n = &scene.nodes[node];
    if n.kind == NodeKind::Compound {
        return crate::compound_impl::compound_to_dummy(scene, node, mesh);
    }
    if n.kind != NodeKind::Mesh || n.mesh.is_none() {
        return Err(inv(format!("{} is not a mesh node", n.name)));
    }
    if n.lod.is_some() {
        return Err(inv(format!("{} is a LOD / collision slot of a part: convert the part itself", n.name)));
    }
    let mi = n.mesh.unwrap();
    if mesh == DummyMesh::Discard {
        if n.parent.is_none() {
            return Err(inv(format!("{} is a top-level node: discarding its mesh needs a parent; keep the mesh as a child instead", n.name)));
        }
        let users = mesh_users(scene, mi);
        if users.len() > 1 {
            return Err(MeshError::SharedMesh { node, mesh: mi, users: users.len() });
        }
    }
    let sibs: &Vec<usize> = match n.parent {
        Some(p) => &scene.nodes[p].children,
        None => &scene.roots,
    };
    let pos = sibs.iter().position(|&c| c == node).ok_or_else(|| inv("node is not linked"))?;
    let dummy = scene.nodes.len();
    let mut dn = Node::new(n.name.clone(), NodeKind::Dummy);
    dn.local = n.local;
    dn.source_class = Some("CDummyNode".into());
    dn.flags = n.flags;
    dn.props = n.props.iter().filter(|(k, _)| !is_mesh_prop(k)).cloned().collect();
    let mesh_props: Vec<(String, String)> = n.props.iter().filter(|(k, _)| is_mesh_prop(k)).cloned().collect();
    let rig = |e: RigEdit| SceneEdit::Rig(Box::new(e));
    let mut edits = vec![
        rig(RigEdit::InsertNode { index: dummy, parent: n.parent, pos, node: Box::new(dn) }),
        rig(RigEdit::Reparent { node, from_parent: n.parent, from_pos: pos + 1, to_parent: Some(dummy), to_pos: 0 }),
        rig(RigEdit::SetTransform { node, from: n.local, to: Mat4::IDENTITY }),
    ];
    let keep = mesh == DummyMesh::KeepAsChild;
    for (i, &k) in n.children.iter().enumerate() {
        edits.push(rig(RigEdit::Reparent { node: k, from_parent: Some(node), from_pos: 0, to_parent: Some(dummy), to_pos: i + usize::from(keep) }));
    }
    let new_name = unique_name(scene, &format!("{}_mesh", n.name));
    edits.push(rig(RigEdit::Rename { node, from: n.name.clone(), to: new_name }));
    if mesh_props != n.props {
        edits.push(rig(RigEdit::SetProps { node, from: n.props.clone(), to: mesh_props }));
    }
    let label = format!("Convert {} to dummy{}", n.name, if keep { "" } else { " (mesh discarded)" });
    if !keep {
        // state of the mesh node right before removal: simulate the edits on a copy
        let mut sim = scene.clone_without_textures();
        let pre = SceneEdit::Batch { label: label.clone(), edits: edits.clone() };
        pre.apply(&mut sim).map_err(|e| inv(e.0))?;
        let mut nn = sim.nodes[node].clone();
        nn.parent = None;
        nn.children.clear();
        let at = sim.nodes[dummy].children.iter().position(|&c| c == node).expect("mesh node under the dummy");
        edits.push(SceneEdit::LodNodes(Box::new(LodNodesEdit {
            label: label.clone(),
            remove: vec![LodNodeEntry { index: node, parent: dummy, pos: at, node: nn, mesh_index: mi, mesh: sim.meshes[mi].clone() }],
            insert: vec![],
        })));
    }
    Ok(SceneEdit::Batch { label, edits })
}
