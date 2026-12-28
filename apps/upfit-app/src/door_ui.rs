//! Tools > Door angle wizard (idea from the WildFyr docs). Selected part ->
//! which door it is -> where the hinge sits -> how far it opens, shown open on the car. Apply = one
//! undo step: the game's bone name, the part's axes on the hinge, `upfit.joint`. Nothing new is
//! stored; the Rig panel edits the same setting.
//!
//! The guide lists door_lf, door_rf ...; the game's skeletons call them door_dside_f, door_pside_f
//! ... (vanilla bone palette), so those are written. Angles offered are the ones the game's cars use
//! (`upfit_scene::joint::vanilla_variants`).

use std::collections::BTreeSet;

use eframe::egui::{self, FontId, RichText};
use glam::{Mat4, Quat, Vec3};
use upfit_export::rig::{to_gta, Rig};
use upfit_export::rig_check;
use upfit_scene::edit::SceneEdit;
use upfit_scene::joint::{self, Axis, JointLimit};
use upfit_scene::{edit_rig, Scene};

use crate::app::State;
use crate::theme::{ACCENT, ORANGE, STRONG, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::ui_script::probe;

/// Bone name, plain words.
pub const DOORS: [(&str, &str); 6] = [
    ("door_dside_f", "Driver's door"),
    ("door_pside_f", "Passenger's door"),
    ("door_dside_r", "Rear door, driver's side"),
    ("door_pside_r", "Rear door, passenger's side"),
    ("bonnet", "Bonnet"),
    ("boot", "Boot / tailgate"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hinge {
    /// the part's axes stay where they are
    Keep,
    Front,
    Rear,
    Top,
    Bottom,
}

impl Hinge {
    fn label(self) -> &'static str {
        match self {
            Hinge::Keep => "Where its axes are now",
            Hinge::Front => "Front edge",
            Hinge::Rear => "Rear edge",
            Hinge::Top => "Top edge",
            Hinge::Bottom => "Bottom edge",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Hinge::Keep => "keep",
            Hinge::Front => "front",
            Hinge::Rear => "rear",
            Hinge::Top => "top",
            Hinge::Bottom => "bottom",
        }
    }
    /// Edges that make sense, the usual one first.
    fn of(door: &str) -> &'static [Hinge] {
        match door {
            "bonnet" => &[Hinge::Rear, Hinge::Front, Hinge::Keep],
            "boot" => &[Hinge::Top, Hinge::Bottom, Hinge::Keep],
            _ => &[Hinge::Front, Hinge::Rear, Hinge::Top, Hinge::Keep],
        }
    }
}

fn subtree(d: &Scene, n: usize) -> Vec<usize> {
    let (mut out, mut todo) = (vec![], vec![n]);
    while let Some(k) = todo.pop() {
        if let Some(x) = d.nodes.get(k).filter(|_| out.len() <= d.nodes.len()) {
            out.push(k);
            todo.extend(&x.children);
        }
    }
    out
}

/// World points of the part's shape (ZModeler space: Y up, nose toward -Z, the car's left = +X).
fn points(d: &Scene, owner: usize) -> Vec<Vec3> {
    let mut v = vec![];
    for n in subtree(d, owner) {
        if let Some(m) = d.nodes[n].mesh.and_then(|m| d.meshes.get(m)) {
            let w = d.world_transform(n);
            v.extend(m.positions.iter().map(|p| w.transform_point3(Vec3::from(*p))));
        }
    }
    v
}

/// The middle of the points within 3 cm of that edge.
fn edge(pts: &[Vec3], h: Hinge) -> Option<Vec3> {
    let key = |p: &Vec3| match h {
        Hinge::Front => p.z,
        Hinge::Rear => -p.z,
        Hinge::Top => -p.y,
        _ => p.y,
    };
    let lo = pts.iter().map(key).fold(f32::MAX, f32::min);
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    pts.iter().filter(|p| key(p) <= lo + 0.03).for_each(|p| {
        mn = mn.min(*p);
        mx = mx.max(*p);
    });
    (h != Hinge::Keep && mn.x <= mx.x).then(|| (mn + mx) * 0.5)
}

fn mean(pts: &[Vec3]) -> Vec3 {
    pts.iter().copied().sum::<Vec3>() / pts.len().max(1) as f32
}

/// Which door a part is likely to be: by its name, else by its place on the car.
pub fn suggest(d: &Scene, owner: usize) -> usize {
    let n = d.nodes[owner].name.to_ascii_lowercase();
    if let Some(k) = DOORS.iter().position(|x| n == x.0) {
        return k;
    }
    let (p, car) = (mean(&points(d, owner)), {
        let all: Vec<Vec3> = Rig::build(d).parts.iter().filter(|p| p.level == 0).flat_map(|p| d.nodes[p.node].mesh.map(|_| d.world_transform(p.node).w_axis.truncate())).collect();
        mean(&all)
    });
    match (p.x.abs() > 0.35, p.x > 0.0, p.z < car.z) {
        (true, true, true) => 0,
        (true, false, true) => 1,
        (true, true, false) => 2,
        (true, false, false) => 3,
        (false, _, true) => 4,
        (false, _, false) => 5,
    }
}

/// The joint: axis of the car it turns about and the direction that opens it. `at` = hinge, `mid` =
/// middle of the part (both ZModeler space). The direction is worked out from the shape: the side
/// that swings the part away from the car.
pub fn limit(door: &str, h: Hinge, at: Vec3, mid: Vec3, angle: f32) -> JointLimit {
    let def = joint::vanilla_default(door).unwrap_or(JointLimit::new(Axis::Z, 0.0, 72.0));
    let side = door.starts_with("door_");
    let axis = match h {
        Hinge::Keep => def.axis,
        // up like a gull wing: about the car's length
        Hinge::Top if side => Axis::Y,
        _ if side => Axis::Z,
        _ => Axis::X,
    };
    let positive = if h == Hinge::Keep {
        def.max > -def.min
    } else {
        // GTA axes: X right, Y front, Z up
        let arm = to_gta(mid) - to_gta(at);
        let u = [Vec3::X, Vec3::Y, Vec3::Z][axis.index()];
        let go = Quat::from_axis_angle(u, 0.3) * arm - arm;
        let out = if side {
            Vec3::X * to_gta(mid).x.signum() + if h == Hinge::Top { Vec3::Z * 0.5 } else { Vec3::ZERO }
        } else if door == "boot" {
            -Vec3::Y
        } else {
            Vec3::Z
        };
        go.dot(out) > 0.0
    };
    if positive { JointLimit::new(axis, 0.0, angle) } else { JointLimit::new(axis, -angle, 0.0) }
}

/// Everything as one undo step, or why not.
pub fn plan(d: &Scene, node: usize, door: &str, h: Hinge, angle: f32) -> Result<SceneEdit, String> {
    let owner = upfit_mesh::axis::axis_owner(d, node);
    let pts = points(d, owner);
    if pts.is_empty() {
        return Err("this part has no shape".into());
    }
    let same = d.nodes[owner].name.eq_ignore_ascii_case(door);
    if !same {
        let inside: BTreeSet<usize> = subtree(d, owner).into_iter().collect();
        let rig = Rig::build(d);
        if let Some(n) = rig.find(door).and_then(|b| rig.bones[b].node).filter(|n| !inside.contains(n)) {
            return Err(format!("the car already has a {door} (under {})", d.nodes[n].parent.map(|p| d.nodes[p].name.as_str()).unwrap_or("the top level")));
        }
    }
    let mut w = d.clone_without_textures();
    let mut edits = vec![];
    let mut push = |w: &mut Scene, e: SceneEdit| -> Result<(), String> {
        e.apply(w).map_err(|e| e.to_string())?;
        edits.push(e);
        Ok(())
    };
    if !same {
        let e = edit_rig::rename(&w, owner, door);
        push(&mut w, e)?;
    }
    let mut at = upfit_mesh::axis::axis_world(&w, owner).w_axis.truncate();
    if let Some(p) = edge(&pts, h) {
        at = p;
        // straight axes on the edge: the exporter writes jointed parts along the car's axes
        let o = upfit_mesh::axis::AxisOptions { hinge: upfit_mesh::axis::HingeRule::FollowAxes };
        if let Some(e) = upfit_mesh::axis::set_axis(&w, owner, Mat4::from_translation(p), o).map_err(|e| e.to_string())? {
            let e = upfit_lod::keep_fresh_after_axis_edit(&w, e);
            push(&mut w, e)?;
        }
    }
    let rig = Rig::build(&w);
    let info = rig_check::node_info(&w, &rig, owner);
    if !info.bone.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(door)) {
        return Err(format!("this part is not exported as {door} (it belongs to {})", info.bone.as_deref().unwrap_or("no bone")));
    }
    let jn = info.joint_node.unwrap_or(owner);
    let l = limit(door, h, at, mean(&pts), angle);
    if let Some(e) = edit_rig::set_prop(&w, jn, "upfit.joint", Some(l.format())) {
        push(&mut w, e)?;
    }
    if edits.is_empty() {
        return Err("it is already set like this".into());
    }
    Ok(SceneEdit::Batch { label: format!("Door {door}: opens {angle:.0}°"), edits })
}

/// What the window shows for the selected part, worked out once per selection and edit.
#[derive(Clone)]
struct Part {
    owner: usize,
    name: String,
    pts: Vec<Vec3>,
    /// its axes
    at: Vec3,
    collision: bool,
}

#[derive(Default)]
pub struct DoorUi {
    pub open: bool,
    key: Option<(Option<usize>, u64)>,
    part: Option<Part>,
    door: usize,
    hinge: Option<Hinge>,
    angle: f32,
    /// 0 closed .. 1 open
    show: f32,
    /// what is moved on the graphics card now
    ranges: Vec<(usize, usize)>,
    pose: Option<(Vec3, JointLimit, f32)>,
    refusal: String,
}

pub fn open(st: &mut State) {
    st.door.open = true;
    st.door.show = 1.0;
    st.door.key = None;
}

fn refresh(st: &mut State) {
    let key = (st.selected, st.history.revision);
    if st.door.key == Some(key) {
        return;
    }
    let again = st.door.key.is_some_and(|k| k.0 == key.0);
    st.door.key = Some(key);
    st.door.refusal.clear();
    st.door.part = None;
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let Some(n) = st.selected.filter(|&n| n < d.nodes.len()) else { return };
    let owner = upfit_mesh::axis::axis_owner(d, n);
    let pts = points(d, owner);
    if pts.is_empty() || d.nodes[owner].name.eq_ignore_ascii_case("chassis") {
        return;
    }
    let rig = Rig::build(d);
    let info = rig_check::node_info(d, &rig, owner);
    let bone = info.bone.as_deref().and_then(|b| rig.find(b));
    let k = suggest(d, owner);
    let is_door = d.nodes[owner].name.eq_ignore_ascii_case(DOORS[k].0);
    let ui = &mut st.door;
    ui.part = Some(Part { owner, name: d.nodes[owner].name.clone(), at: upfit_mesh::axis::axis_world(d, owner).w_axis.truncate(), collision: bone.is_some_and(|b| !rig.bones[b].collision_nodes.is_empty()), pts });
    if !again || is_door {
        ui.door = k;
        ui.hinge = Some(if is_door { Hinge::Keep } else { Hinge::of(DOORS[k].0)[0] });
        ui.angle = info.joint.filter(|_| is_door).map(|l| l.range()).filter(|a| *a > 0.0).unwrap_or(72.0);
    }
}

/// The hinge and joint as chosen now.
fn chosen(ui: &DoorUi) -> Option<(Vec3, JointLimit)> {
    let p = ui.part.as_ref()?;
    let h = ui.hinge?;
    let at = edge(&p.pts, h).unwrap_or(p.at);
    Some((at, limit(DOORS[ui.door].0, h, at, mean(&p.pts), ui.angle)))
}

/// A point of the part when it is open by `t`, in ZModeler space.
fn swing(at: Vec3, l: &JointLimit, t: f32) -> Mat4 {
    let u = [Vec3::X, Vec3::Y, Vec3::Z][l.axis.index()];
    let deg = if l.max > -l.min { l.max } else { l.min } * t;
    // C = ZModeler -> GTA as a matrix (a reflection, so never turn the axis by hand)
    let c = Mat4::from_cols(to_gta(Vec3::X).extend(0.0), to_gta(Vec3::Y).extend(0.0), to_gta(Vec3::Z).extend(0.0), glam::Vec4::W);
    Mat4::from_translation(at) * c.inverse() * Mat4::from_quat(Quat::from_axis_angle(u, deg.to_radians())) * c * Mat4::from_translation(-at)
}

/// Every frame: the part shown open while the window is up. Only the vertices on the graphics card
/// move; the document keeps the closed door.
pub fn tick(st: &mut State) {
    if st.door.open {
        refresh(st);
    }
    let want = (st.door.open && st.door.show > 0.0).then(|| chosen(&st.door)).flatten().map(|(p, l)| (p, l, st.door.show));
    if want == st.door.pose {
        return;
    }
    st.door.pose = want;
    let Some(sc) = st.scene.as_ref() else { return };
    let ranges: Vec<(usize, usize)> = match (&want, st.door.part.as_ref(), sc.doc.as_ref()) {
        (Some(_), Some(p), Some(d)) => subtree(d, p.owner).into_iter().filter_map(|n| Some((sc.vbase.get(n).copied().flatten()? as usize, sc.nodes.get(n)?.mesh.as_ref()?.verts as usize))).collect(),
        _ => vec![],
    };
    let old = std::mem::replace(&mut st.door.ranges, ranges.clone());
    let part = |(b, n): (usize, usize)| sc.vertices.get(b..(b + n).min(sc.vertices.len())).unwrap_or_default();
    for r in old.into_iter().filter(|r| !ranges.contains(r)) {
        st.renderer.write_vertices(r.0, part(r));
    }
    if let Some((at, l, t)) = want {
        // the views show ZModeler models mirrored in X
        let mirrored = sc.doc.as_ref().is_some_and(|d| d.space == upfit_scene::Space::ZModeler);
        let s = Mat4::from_scale(Vec3::new(if mirrored { -1.0 } else { 1.0 }, 1.0, 1.0));
        let m = s * swing(at, &l, t) * s;
        for r in ranges {
            let mut v = part(r).to_vec();
            v.iter_mut().for_each(|x| {
                x.pos = m.transform_point3(x.pos.into()).into();
                x.nrm = m.transform_vector3(x.nrm.into()).into();
            });
            st.renderer.write_vertices(r.0, &v);
        }
    }
    st.viewport_dirty = true;
}

pub fn window(st: &mut State, ctx: &egui::Context) {
    if !st.door.open {
        return;
    }
    let mut open = true;
    let screen = ctx.content_rect();
    let r = egui::Window::new(RichText::new("Door angle wizard").font(FontId::new(crate::theme::pt(14.0), crate::theme::bold())).color(STRONG()))
        .id(egui::Id::unique("door_wizard"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .fade_in(false)
        .fade_out(false)
        .default_pos(egui::pos2(screen.right() - 440.0, screen.top() + 90.0))
        .show(ctx, |ui| {
            ui.set_width(390.0);
            body(st, ui);
        });
    if let Some(r) = r {
        probe("door_window", r.response.rect);
    }
    st.door.open = open;
}

fn step(ui: &mut egui::Ui, n: usize, t: &str) {
    ui.add_space(5.0);
    ui.label(RichText::new(format!("{n}  {t}")).size(crate::theme::pt(12.0)).strong().color(TEXT()));
}

fn body(st: &mut State, ui: &mut egui::Ui) {
    let d = &mut st.door;
    let before = (d.door, d.hinge, d.angle);
    step(ui, 1, "The part");
    let Some(p) = d.part.clone() else {
        ui.label(RichText::new("Select the door in the view or the tree.").color(ORANGE()));
        return;
    };
    ui.label(RichText::new(format!("{}  (select another part to change it)", p.name)).size(crate::theme::pt(12.0)).color(TEXT_DIM()));
    step(ui, 2, "Which door is it?");
    let r = egui::ComboBox::from_id_salt("door_kind").width(300.0).selected_text(format!("{}  ({})", DOORS[d.door].1, DOORS[d.door].0)).show_ui(ui, |ui| {
        for (k, (bone, text)) in DOORS.iter().enumerate() {
            let r = ui.selectable_label(d.door == k, format!("{text}  ({bone})"));
            probe(&format!("door_kind_{bone}"), r.rect);
            if r.clicked() && d.door != k {
                d.door = k;
                d.hinge = Some(Hinge::of(bone)[0]);
            }
        }
    });
    probe("door_kind", r.response.rect);
    step(ui, 3, "Where is the hinge?");
    let door = DOORS[d.door].0;
    ui.horizontal_wrapped(|ui| {
        for &h in Hinge::of(door) {
            let r = ui.selectable_label(d.hinge == Some(h), h.label());
            probe(&format!("door_hinge_{}", h.id()), r.rect);
            if r.clicked() {
                d.hinge = Some(h);
            }
        }
    });
    step(ui, 4, "How far does it open?");
    ui.horizontal(|ui| {
        ui.spacing_mut().slider_width = 220.0;
        let r = ui.add(egui::Slider::new(&mut d.angle, 1.0..=180.0).step_by(1.0).suffix("°"));
        probe("door_angle", r.rect);
        if r.changed() {
            d.show = 1.0;
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("The game's cars:").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
        let mut seen: Vec<f32> = vec![];
        for (l, _) in joint::vanilla_variants(door) {
            if seen.contains(&l.range()) {
                continue;
            }
            let share: f32 = joint::vanilla_variants(door).iter().filter(|x| x.0.range() == l.range()).map(|x| x.1).sum();
            seen.push(l.range());
            let r = ui.add(egui::Button::new(RichText::new(format!("{:.0}°", l.range())).size(crate::theme::pt(11.5))).selected(d.angle == l.range()));
            probe(&format!("door_angle_{:.0}", l.range()), r.rect);
            if r.on_hover_text(format!("{:.0} % of the game's cars with a {door}", share * 100.0)).clicked() {
                d.angle = l.range();
                d.show = 1.0;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("Show it").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        ui.spacing_mut().slider_width = 180.0;
        let r = ui.add(egui::Slider::new(&mut d.show, 0.0..=1.0).show_value(false));
        probe("door_show", r.rect);
        r.on_hover_text("Closed to open, only in the views. The model is not changed.");
        ui.label(RichText::new(if d.show == 0.0 { "closed" } else { "open" }).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
    });
    if !p.collision {
        let r = ui.add(egui::Label::new(RichText::new("This part has no collision shape. Without one the game does not move it: add one in the Collision tab.").size(crate::theme::pt(11.5)).color(ORANGE())).wrap());
        probe("door_no_collision", r.rect);
    }
    if before != (d.door, d.hinge, d.angle) {
        d.refusal.clear();
    }
    if !d.refusal.is_empty() {
        ui.add(egui::Label::new(RichText::new(&d.refusal).size(crate::theme::pt(11.5)).color(ORANGE())).wrap());
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let r = ui.add(egui::Button::new(RichText::new("Apply").color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
        probe("door_apply", r.rect);
        if r.on_hover_text("Name, hinge and angle in one undo step").clicked() {
            apply(st);
        }
        let r = ui.button("Close");
        probe("door_close", r.rect);
        if r.clicked() {
            st.door.open = false;
        }
    });
}

fn apply(st: &mut State) {
    let Some(p) = st.door.part.as_ref() else { return };
    let (n, door, h, a) = (p.owner, DOORS[st.door.door].0, st.door.hinge.unwrap_or(Hinge::Keep), st.door.angle);
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    match plan(d, n, door, h, a) {
        Err(e) => st.door.refusal = format!("Not applied: {e}."),
        Ok(e) => {
            if st.apply_edit(e, None) {
                st.status = format!("{door} opens {a:.0}° (one undo step)");
                st.door.show = 1.0;
            } else {
                st.door.refusal = st.status.clone();
            }
        }
    }
}

/// `doordump`
pub fn dump(st: &State) -> String {
    let u = &st.door;
    let moved = u.pose.as_ref().zip(u.part.as_ref()).map(|((at, l, t), p)| {
        let m = mean(&p.pts);
        swing(*at, l, *t).transform_point3(m) - m
    });
    let joint = u.part.as_ref().zip(st.scene.as_ref().and_then(|s| s.doc.as_ref())).and_then(|(p, d)| rig_check::node_info(d, &Rig::build(d), p.owner.min(d.nodes.len() - 1)).joint).map(|l| l.format());
    format!(
        "doordump: open {} part {} as {} hinge {} angle {:.0} | shown moved {} in {} meshes | joint {} | {} | undo {}",
        u.open,
        u.part.as_ref().map_or("-", |p| p.name.as_str()),
        DOORS[u.door].0,
        u.hinge.map_or("-", |h| h.id()),
        u.angle,
        moved.map_or("-".into(), |m| format!("({:.2}, {:.2}, {:.2})", m.x, m.y, m.z)),
        u.ranges.len(),
        joint.unwrap_or("-".into()),
        u.refusal,
        st.history.undo_depth()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use upfit_scene::{Material, Mesh, Node, NodeKind, SubMesh};

    /// A box from `a` to `b` (ZModeler space) named `name` under the chassis.
    fn car(name: &str, a: Vec3, b: Vec3) -> (Scene, usize) {
        let mut s = Scene::default();
        s.space = upfit_scene::Space::ZModeler;
        let mut m = Material::named("m");
        m.shader = Some("vehicle_mesh".into());
        s.materials.push(m);
        let mut add = |s: &mut Scene, name: &str, a: Vec3, b: Vec3, parent: Option<usize>| {
            let mut m = Mesh::default();
            m.positions = (0..8).map(|i| [if i & 1 == 0 { a.x } else { b.x }, if i & 2 == 0 { a.y } else { b.y }, if i & 4 == 0 { a.z } else { b.z }]).collect();
            m.indices = vec![0, 1, 2, 1, 3, 2, 4, 5, 6, 5, 7, 6];
            m.submeshes = vec![SubMesh { material: 0, start: 0, count: 12 }];
            let mut n = Node::new(name, NodeKind::Mesh);
            n.mesh = Some(s.meshes.len());
            s.meshes.push(m);
            s.add_node(n, parent)
        };
        let c = add(&mut s, "chassis", Vec3::new(-0.9, 0.2, -2.4), Vec3::new(0.9, 1.6, 2.4), None);
        let p = add(&mut s, name, a, b, Some(c));
        (s, p)
    }

    /// The direction worked out from the shape is the one the game's own cars use.
    #[test]
    fn directions_match_the_games_joints() {
        let cases = [
            (0, Vec3::new(0.8, 0.4, -0.8), Vec3::new(0.9, 1.2, 0.2)),
            (1, Vec3::new(-0.9, 0.4, -0.8), Vec3::new(-0.8, 1.2, 0.2)),
            (2, Vec3::new(0.8, 0.4, 0.3), Vec3::new(0.9, 1.2, 1.2)),
            (3, Vec3::new(-0.9, 0.4, 0.3), Vec3::new(-0.8, 1.2, 1.2)),
            (4, Vec3::new(-0.7, 0.95, -2.3), Vec3::new(0.7, 1.0, -1.0)),
            (5, Vec3::new(-0.7, 0.6, 2.2), Vec3::new(0.7, 1.4, 2.3)),
        ];
        for (k, a, b) in cases {
            let (mut s, n) = car("part_x", a, b);
            let (door, h) = (DOORS[k].0, Hinge::of(DOORS[k].0)[0]);
            assert_eq!(suggest(&s, n), k, "{door}");
            let before = s.clone();
            let e = plan(&s, n, door, h, 72.0).unwrap();
            e.apply(&mut s).unwrap();
            let rig = Rig::build(&s);
            let l = rig.bones[rig.find(door).unwrap()].joint().0;
            assert_eq!(l, joint::vanilla_default(door), "{door}");
            // the shape did not move, the axes did
            let (p, q) = (points(&before, n), points(&s, n));
            assert!(p.iter().zip(&q).all(|(p, q)| p.distance(*q) < 1e-4), "{door}");
            // shown open it swings away from the car
            let at = s.world_transform(n).w_axis.truncate();
            let m = mean(&q);
            let go = swing(at, &l.unwrap(), 1.0).transform_point3(m) - m;
            let out = match k { 0 | 2 => go.x, 1 | 3 => -go.x, 4 => go.y, _ => go.z };
            assert!(out > 0.2, "{door} {go}");
            // one step back = the car from before
            e.invert().apply(&mut s).unwrap();
            assert_eq!(s.nodes[n].name, "part_x");
            assert!(s.nodes[n].props == before.nodes[n].props);
        }
    }

    #[test]
    fn refuses_a_second_door_of_that_name_and_the_same_setting() {
        let (mut s, n) = car("part_x", Vec3::new(0.8, 0.4, -0.8), Vec3::new(0.9, 1.2, 0.2));
        plan(&s, n, "door_dside_f", Hinge::Front, 80.0).unwrap().apply(&mut s).unwrap();
        assert_eq!(plan(&s, n, "door_dside_f", Hinge::Keep, 80.0).unwrap_err(), "it is already set like this");
        let mut o = Node::new("other", NodeKind::Mesh);
        o.mesh = s.nodes[n].mesh;
        let o = s.add_node(o, Some(0));
        assert!(plan(&s, o, "door_dside_f", Hinge::Front, 80.0).unwrap_err().contains("already has a door_dside_f"));
        // rear-hinged and gull-wing doors turn the other way / about the car's length
        let l = limit("door_dside_f", Hinge::Rear, Vec3::new(0.85, 0.8, 0.2), Vec3::new(0.85, 0.8, -0.3), 70.0);
        assert_eq!((l.axis, l.min, l.max), (Axis::Z, 0.0, 70.0));
        assert_eq!(limit("door_dside_f", Hinge::Top, Vec3::new(0.85, 1.2, 0.0), Vec3::new(0.85, 0.8, 0.0), 70.0).axis, Axis::Y);
    }
}
