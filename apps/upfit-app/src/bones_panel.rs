//! Rig panel + viewport bone/dummy gizmos: the ZModeler "hierarchy + dummies"
//! workflow. Every change is a [`SceneEdit::Rig`] through `State::apply_edit`, so it shares the
//! undo stack, the project journal (`Project::execute_scene_edit`) and the export path.
//!
//! * Panel: selected node -> name (rename, duplicate/lint warnings), role, tag (computed, custom
//!   override), parent dropdown (reparent keeping the world transform), position/rotation
//!   fields, skeleton flags, light ID, extra flags, mirror L<->R, delete empty helper, the
//!   vanilla palette entry; "Add dummy" from the palette (suggested parent + position); live
//!   findings (`upfit_export::rig_check`) with one-click fixes and "Add missing".
//! * Viewport (View > Bones & dummies): bones as parent->child lines, dummies as small axis
//!   crosses, the selection highlighted with a 3-axis move gizmo (drag a handle = move along that
//!   world axis, one undo step per drag); click near a helper selects it.
//! * After a rig edit the render scene is synced in place ([`sync_after`]): node list remapped
//!   (inserted/removed helpers), names/parents/transforms copied, moved meshes re-baked.

use std::collections::BTreeSet;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use glam::{EulerRot, Mat4, Quat, Vec3, Vec4};
use upfit_export::rig::Rig;
use upfit_export::rig_check::{self, Fix, RigReport, Severity};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_rig::{self, PROP_BONE_FLAGS, PROP_BONE_TAG, PROP_EXTRA_FLAGS, PROP_LIGHT_ID};
use upfit_export::rig::JointSource;
use upfit_scene::joint::{Axis, JointLimit, SlideLimit, PROP_JOINT};

use crate::app::State;
use crate::theme::{ACCENT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};

#[allow(non_snake_case)]

fn RED() -> Color32 {

    crate::theme::error_or(Color32::from_rgb(0xE5, 0x4B, 0x4B))

}
#[allow(non_snake_case)]
fn GREEN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x6A))
}
#[allow(non_snake_case)]
fn BLUE() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x4C, 0x8D, 0xFF))
}
#[allow(non_snake_case)]
fn WARN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xE0, 0xB0, 0x4C))
}
#[allow(non_snake_case)]
fn BONE() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x9A, 0xA7, 0xB8))
}
#[allow(non_snake_case)]
fn DUMMY() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xFF, 0xB4, 0x5A))
}

/// Sollumz `VehicleLightID` names (0..18), same order as `upfit_export::mesh::light_id_for_bone`.
const LIGHT_NAMES: [&str; 19] = [
    "0 always on", "1 headlight L", "2 headlight R", "3 taillight L", "4 taillight R", "5 indicator LF", "6 indicator RF", "7 indicator LR", "8 indicator RR", "9 brake L", "10 brake R", "11 brake M",
    "12 reverse L", "13 reverse R", "14 extra FL", "15 extra FR", "16 extra RL", "17 extra RR", "18 taxi",
];
const FLAG_BITS: [(u16, &str); 8] = [(0x1, "RotX"), (0x2, "RotY"), (0x4, "RotZ"), (0x8, "LimitRot"), (0x10, "TransX"), (0x20, "TransY"), (0x40, "TransZ"), (0x1000, "Unk0")];

#[derive(Default)]
pub struct RigUi {
    /// (history revision, node count) the cached rig/report belong to.
    key: Option<(u64, usize)>,
    rig: Option<Rig>,
    pub report: Option<RigReport>,
    name_buf: (Option<usize>, String),
    add_filter: String,
    custom_name: String,
    /// Lines of the last "Add missing" (shown in the panel).
    pub last_added: Vec<String>,
    /// Which handle (node, axis) the move gizmo is dragging.
    drag: Option<(usize, usize)>,
    /// counts drags on the min / max boxes: each one is its own undo step
    joint_drag: u32,
    /// sliding part: preview place (metres), what it belongs to, what is moved on the
    /// graphics card (vertex ranges + offset), and the last pass that drew the panel
    slide_t: f32,
    slide_key: Option<(Option<usize>, u64, u64)>,
    slide_ranges: Vec<(usize, usize)>,
    slide_off: Vec3,
    panel_pass: u64,
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// Keep the cached Rig + findings in step with the document.
pub fn refresh(st: &mut State) {
    let Some(d) = doc(st) else {
        st.rig.rig = None;
        st.rig.report = None;
        st.rig.key = None;
        return;
    };
    let key = (st.history.revision, d.nodes.len());
    if st.rig.key == Some(key) && st.rig.rig.is_some() {
        return;
    }
    let rig = Rig::build(d);
    let rep = rig_check::check(d);
    st.rig.rig = Some(rig);
    st.rig.report = Some(rep);
    st.rig.key = Some(key);
}

// ------------------------------------------------------------------------------------------
// render-scene sync after rig edits

/// Before applying `edit`: the node-index remap it will cause (`Some(None)` = rig edit without
/// index changes, `None` = not a rig edit).
pub fn rig_change(edit: &SceneEdit, st: &State) -> Option<Option<Vec<Option<usize>>>> {
    if !edit.is_rig() {
        return None;
    }
    let n = doc(st)?.nodes.len();
    Some(edit.node_remap(n))
}

fn kind_str(k: upfit_scene::NodeKind) -> &'static str {
    use upfit_scene::NodeKind as K;
    match k {
        K::Layer => "Layer",
        K::Group => "Group",
        K::Dummy => "Dummy",
        K::Mesh => "Mesh",
        K::Compound => "Compound",
    }
}

fn world_of(nodes: &[upfit_scene::Node], mut i: usize) -> Mat4 {
    let mut m = nodes[i].local;
    while let Some(p) = nodes[i].parent {
        m = nodes[p].local * m;
        i = p;
    }
    m
}

/// After a rig edit/undo/redo: remap per-node state, copy hierarchy + transforms into the render
/// scene, re-bake moved meshes and upload their vertices.
pub fn sync_after(st: &mut State, change: Option<Option<Vec<Option<usize>>>>) {
    let Some(mut remap) = change else { return };
    // a structural edit that added meshes (copy with children, ...) already rebuilt
    // the render scene from the document: its node list IS the new one, so the old -> new map
    // must not be applied again (it dropped the copy's mesh nodes and left empty placeholders)
    if std::mem::take(&mut st.render_rebuilt) {
        remap = None;
    }
    let Some(scene) = st.scene.as_mut() else { return };
    let Some(d) = scene.doc.as_ref() else { return };
    let dnodes = d.nodes.clone();
    let roots = d.roots.clone();
    let mirror = d.space == upfit_scene::Space::ZModeler;
    let n_new = dnodes.len();
    if let Some(map) = &remap {
        let old = std::mem::take(&mut scene.nodes);
        let mut slots: Vec<Option<crate::scene::Node>> = vec![None; n_new];
        for (i, nd) in old.into_iter().enumerate() {
            if let Some(Some(j)) = map.get(i) {
                slots[*j] = Some(nd);
            }
        }
        scene.nodes = slots
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                s.unwrap_or_else(|| crate::scene::Node {
                    name: dnodes[i].name.clone(),
                    parent: None,
                    children: vec![],
                    local: dnodes[i].local,
                    world: Mat4::IDENTITY,
                    own_tris: 0,
                    subtree_tris: 0,
                    draws: vec![],
                    has_mesh: false,
                    kind: kind_str(dnodes[i].kind),
                    source_class: dnodes[i].source_class.clone(),
                    lod: None,
                    lod_mask: dnodes[i].lod.map(|l| l.mask),
                    eff_lod: None,
                    mesh: None,
                    props: vec![],
                })
            })
            .collect();
        for dr in &mut scene.draws {
            if let Some(Some(j)) = map.get(dr.node) {
                dr.node = *j;
            }
        }
        let mut hidden = vec![false; n_new];
        for (i, h) in st.hidden.iter().enumerate() {
            if let Some(Some(j)) = map.get(i) {
                hidden[*j] = *h;
            }
        }
        st.hidden = hidden;
        st.expanded = st.expanded.iter().filter_map(|&i| map.get(i).copied().flatten()).collect();
        st.selected = st.selected.and_then(|i| map.get(i).copied().flatten());
        // the face/object selection is index-addressed: start it fresh after a structural edit
        st.selection = Default::default();
    }
    // hierarchy + transforms
    let flip = if mirror { Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) } else { Mat4::IDENTITY };
    let mut moved: Vec<(usize, Mat4)> = Vec::new();
    for (i, dn) in dnodes.iter().enumerate() {
        let w = flip * world_of(&dnodes, i);
        let r = &mut scene.nodes[i];
        r.name = dn.name.clone();
        r.parent = dn.parent;
        r.children = dn.children.clone();
        r.local = dn.local;
        r.props = dn.props.clone();
        r.kind = kind_str(dn.kind);
        if !r.draws.is_empty() && !r.world.abs_diff_eq(w, 1e-6) {
            moved.push((i, w * r.world.inverse()));
        }
        r.world = w;
    }
    scene.roots = roots;
    // re-bake moved geometry (vertices are flattened in display space)
    for (i, delta) in moved {
        let nm = glam::Mat3::from_mat4(delta).inverse().transpose();
        let mut verts: BTreeSet<u32> = BTreeSet::new();
        for &di in &scene.nodes[i].draws.clone() {
            let dr = &scene.draws[di];
            verts.extend(&scene.indices[dr.first_index as usize..(dr.first_index + dr.index_count) as usize]);
        }
        let (Some(&lo), Some(&hi)) = (verts.first(), verts.last()) else { continue };
        for &v in &verts {
            let vx = &mut scene.vertices[v as usize];
            vx.pos = delta.transform_point3(Vec3::from(vx.pos)).into();
            vx.nrm = (nm * Vec3::from(vx.nrm)).normalize_or_zero().into();
        }
        for &di in &scene.nodes[i].draws.clone() {
            let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            let dr = scene.draws[di].clone();
            for &ix in &scene.indices[dr.first_index as usize..(dr.first_index + dr.index_count) as usize] {
                let p = Vec3::from(scene.vertices[ix as usize].pos);
                mn = mn.min(p);
                mx = mx.max(p);
            }
            scene.draws[di].min = mn;
            scene.draws[di].max = mx;
        }
        st.renderer.write_vertices(lo as usize, &scene.vertices[lo as usize..=hi as usize]);
    }
    // effective LODs + subtree triangle counts
    let mut order = Vec::with_capacity(n_new);
    let mut stack: Vec<usize> = scene.roots.iter().rev().copied().collect();
    while let Some(i) = stack.pop() {
        order.push(i);
        stack.extend(scene.nodes[i].children.iter().rev());
    }
    for &i in &order {
        let inh = scene.nodes[i].parent.and_then(|p| scene.nodes[p].eff_lod);
        scene.nodes[i].eff_lod = scene.nodes[i].lod.or(inh);
    }
    for &i in order.iter().rev() {
        let s: u32 = scene.nodes[i].children.iter().map(|&c| scene.nodes[c].subtree_tris).sum();
        scene.nodes[i].subtree_tris = scene.nodes[i].own_tris + s;
    }
    st.draws_dirty = true;
    st.viewport_dirty = true;
    st.rig.key = None;
}

// ------------------------------------------------------------------------------------------
// edits

fn apply(st: &mut State, e: SceneEdit, merge: Option<String>) -> bool {
    let ok = st.apply_edit(e, merge);
    refresh(st);
    ok
}

fn set_prop(st: &mut State, node: usize, key: &str, v: Option<String>, merge: Option<String>) {
    let Some(d) = doc(st) else { return };
    if let Some(e) = edit_rig::set_prop(d, node, key, v) {
        apply(st, e, merge);
    }
}

/// Run "Add missing" for `names`; selects nothing, reports in the status bar.
pub fn add_missing(st: &mut State, names: &[String]) -> usize {
    let Some(d) = doc(st) else { return 0 };
    let Some((e, lines)) = rig_check::add_missing_edit(d, names) else {
        st.status = "Add missing: nothing to add".into();
        return 0;
    };
    let n = lines.len();
    if apply(st, e, None) {
        st.status = format!("Added {n} bones (one undo step)");
        st.rig.last_added = lines;
    }
    n
}

fn add_one(st: &mut State, name: &str) {
    let Some(d) = doc(st) else { return };
    if name.trim().is_empty() {
        return;
    }
    // the same name rules and the same edit as the Create dummy tool
    let name = match crate::dummy_ui::check_name(&crate::dummy_ui::taken(d), name) {
        Ok(n) => n,
        Err(e) => {
            st.status = format!("Dummy: {e}");
            return;
        }
    };
    let rig = Rig::build(d);
    let aabb = rig_check::model_aabb_gta(d, &rig);
    let (parent, local, how) = rig_check::suggest(d, &rig, aabb, &name);
    crate::dummy_ui::insert(st, &name, parent, local, &format!(" ({how})"));
    refresh(st);
}

fn mirror(st: &mut State, node: usize) {
    let Some(d) = doc(st) else { return };
    match edit_rig::mirror_node(d, node) {
        Ok((e, name)) => {
            let idx = d.nodes.len();
            if apply(st, e, None) {
                st.select(Some(idx), true);
                st.status = format!("Mirrored -> {name}");
            }
        }
        Err(x) => st.status = format!("Mirror: {x}"),
    }
}

/// CLI automation: `--rig-add-missing`, `--rig-mirror <node>`.
pub fn apply_cli(st: &mut State) {
    if st.args.show_bones {
        st.show_bones = true;
    }
    refresh(st);
    if st.args.rig_add_missing {
        let names = st.rig.report.as_ref().map(|r| r.missing_required.clone()).unwrap_or_default();
        let n = add_missing(st, &names);
        println!("rig: added {n} missing bones");
    }
    if let Some(m) = st.args.rig_mirror.clone() {
        if let Some(i) = doc(st).and_then(|d| edit_rig::find_by_name(d, &m)) {
            mirror(st, i);
        }
    }
    if let Some((name, v)) = st.args.rig_move.clone().as_deref().and_then(|x| x.split_once('=')) {
        let off: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if let (Some(i), [x, y, z]) = (doc(st).and_then(|d| edit_rig::find_by_name(d, name)), off.as_slice()) {
            let d = doc(st).unwrap();
            let wp = d.world_transform(i).w_axis.truncate() + Vec3::new(*x, *y, *z);
            let e = edit_rig::set_world_position(d, i, wp);
            if apply(st, e, Some(format!("rig-move-{i}"))) {
                println!("rig: moved {name} by {off:?}");
            }
        }
    }
    for j in st.args.rig_joint.clone() {
        let Some((name, v)) = j.split_once('=') else { continue };
        let target = doc(st).and_then(|d| {
            let rig = Rig::build(d);
            rig.find(name.trim()).and_then(|b| rig_check::joint_node(d, &rig, b))
        });
        match target {
            Some(n) => {
                set_prop(st, n, PROP_JOINT, Some(v.trim().to_string()), None);
                st.select(Some(n), true);
                println!("rig: joint {name} = {v}");
            }
            None => println!("rig: --rig-joint: no bone {name}"),
        }
    }
    refresh(st);
    if let Some(r) = &st.rig.report {
        println!("rig: {} bones, {} E / {} W / {} I", r.bones, r.count(Severity::Error), r.count(Severity::Warn), r.count(Severity::Info));
    }
}

// ------------------------------------------------------------------------------------------
// panel

fn sev_color(s: Severity) -> Color32 {
    match s {
        Severity::Error => RED(),
        Severity::Warn => WARN(),
        Severity::Info => TEXT_DIM(),
    }
}

fn chip(ui: &mut egui::Ui, text: &str, c: Color32) {
    ui.label(RichText::new(text).font(FontId::new(10.0, crate::theme::bold())).color(c));
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).font(FontId::new(10.5, crate::theme::bold())).color(TEXT_FAINT()));
    ui.add_space(2.0);
}

fn card<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(BG_RAISED())
        .stroke(Stroke::new(1.0, BORDER()))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            f(ui)
        })
        .inner
}

pub fn rig_ui(st: &mut State, ui: &mut egui::Ui) {
    refresh(st);
    st.rig.panel_pass = ui.ctx().cumulative_pass_nr();
    if doc(st).is_none() {
        ui.label(RichText::new("Open a .z3d or a project to edit the rig.").color(TEXT_FAINT()));
        return;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("rig_scroll").show(ui, |ui| {
        header(st, ui);
        // joint / limit presets: the selected bone, else every bone with rig props
        let bone = st.selected.and_then(|i| doc(st).and_then(|d| d.nodes.get(i)).map(|n| n.name.clone()));
        crate::presets_ui::entry(st, ui, crate::presets_ui::EntryCtx::Rig(bone));
        selected_ui(st, ui);
        add_ui(st, ui);
        findings_ui(st, ui);
        crate::ui_script::scroll_pending(ui);
    });
}

fn header(st: &mut State, ui: &mut egui::Ui) {
    let Some(r) = st.rig.report.clone() else { return };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("{} bones", r.bones)).font(FontId::new(14.0, crate::theme::bold())).color(crate::theme::STRONG()));
        if r.bones > 128 {
            chip(ui, "> 128", RED());
        }
        chip(ui, if r.is_car { "CAR" } else { "NOT A CAR" }, TEXT_DIM());
        chip(ui, &format!("{} E", r.count(Severity::Error)), if r.count(Severity::Error) > 0 { RED() } else { TEXT_FAINT() });
        chip(ui, &format!("{} W", r.count(Severity::Warn)), if r.count(Severity::Warn) > 0 { WARN() } else { TEXT_FAINT() });
        chip(ui, &format!("{} I", r.count(Severity::Info)), TEXT_FAINT());
        if ui.checkbox(&mut st.show_bones, "Show bones").on_hover_text("View > Bones & dummies: lines parent->child, dummies as axis crosses, click selects").changed() {
            st.viewport_dirty = true;
        }
    });
    if !r.missing_required.is_empty() {
        ui.add_space(4.0);
        let b = egui::Button::new(RichText::new(format!("Add missing ({})", r.missing_required.len())).color(crate::theme::STRONG())).fill(ACCENT());
        if ui.add(b).on_hover_text(format!("Create {} at their vanilla parent and position (mirror of the other side, wheel anchor, or the usual place in the game's cars, scaled to this one). One undo step.", r.missing_required.join(", "))).clicked() {
            add_missing(st, &r.missing_required);
        }
    }
    if !st.rig.last_added.is_empty() {
        egui::CollapsingHeader::new(RichText::new(format!("Last Add missing: {} bones", st.rig.last_added.len())).color(TEXT_DIM())).id_salt("rig_last_added").show(ui, |ui| {
            for l in &st.rig.last_added {
                ui.label(RichText::new(l).size(11.0).color(TEXT_DIM()));
            }
        });
    }
}

fn selected_ui(st: &mut State, ui: &mut egui::Ui) {
    section(ui, "SELECTED NODE");
    let Some(sel) = st.selected else {
        card(ui, |ui| ui.label(RichText::new("Select a node in the Scene tree or click a helper in the viewport (Show bones).").color(TEXT_FAINT())));
        return;
    };
    let mut name_buf = std::mem::take(&mut st.rig.name_buf);
    let mut slide_t = st.rig.slide_t;
    let (Some(d), Some(rig)) = (doc(st), st.rig.rig.as_ref()) else { return };
    if sel >= d.nodes.len() {
        return;
    }
    let info = rig_check::node_info(d, rig, sel);
    let node = d.nodes[sel].clone();
    let bone_names: Vec<(String, usize)> = rig.bones.iter().filter_map(|b| b.node.map(|n| (b.name.clone(), n))).collect();
    let report = st.rig.report.clone().unwrap_or_default();
    let mut actions: Vec<Box<dyn FnOnce(&mut State)>> = Vec::new();
    card(ui, |ui| {
        // ---- name
        if name_buf.0 != Some(sel) {
            name_buf = (Some(sel), node.name.clone());
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").color(TEXT_DIM()));
            let r = ui.add(egui::TextEdit::singleline(&mut name_buf.1).desired_width(170.0));
            let commit = r.lost_focus() && name_buf.1 != node.name;
            if commit {
                let to = name_buf.1.trim().to_string();
                actions.push(Box::new(move |st: &mut State| {
                    if let Some(d) = doc(st) {
                        let e = edit_rig::rename(d, sel, &to);
                        apply(st, e, None);
                    }
                }));
            }
            chip(ui, &info.role.to_uppercase(), ACCENT());
        });
        let pending = name_buf.1.trim().to_ascii_lowercase();
        if pending != node.name.to_ascii_lowercase() {
            if d.nodes.iter().enumerate().any(|(i, n)| i != sel && n.name.eq_ignore_ascii_case(&pending) && n.lod.is_none()) {
                ui.label(RichText::new(format!("'{pending}' exists: both nodes would become ONE bone")).size(11.0).color(WARN()));
            }
            ui.label(RichText::new(format!("new tag {}", upfit_export::rig::bone_tag(&pending))).size(11.0).color(TEXT_FAINT()));
        }
        if let Some((msg, fix)) = upfit_rage::validate::rig::name_problem(&node.name) {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(msg).size(11.0).color(WARN()));
                if let Some(f) = fix {
                    if ui.small_button(format!("Rename to {f}")).clicked() {
                        actions.push(Box::new(move |st: &mut State| {
                            if let Some(d) = doc(st) {
                                let e = edit_rig::rename(d, sel, &f);
                                apply(st, e, None);
                            }
                        }));
                    }
                }
            });
        }
        // ---- bone / tag
        egui::Grid::new("rig_grid").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            ui.label(RichText::new("Bone").color(TEXT_DIM()));
            match (&info.bone, info.is_bone_node) {
                (Some(b), true) => ui.label(RichText::new(b).monospace().color(TEXT())),
                (Some(b), false) => ui.label(RichText::new(format!("{b} (LOD/slot child of the bone)")).monospace().color(TEXT_DIM())),
                (None, _) => ui.label(RichText::new("not in the exported skeleton").color(TEXT_FAINT())),
            };
            ui.end_row();
            ui.label(RichText::new("Tag").color(TEXT_DIM()));
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} ({:#06x})", info.tag, info.tag)).monospace()).on_hover_text("ElfHash(UPPER(name)) % 0xFE8F + 0x170 (root 0): what the game looks bones up by");
                let mut custom = info.tag_override.is_some();
                if ui.checkbox(&mut custom, "custom").on_hover_text("Override the computed tag (breaks the vanilla hash rule: validator error 14/bone tag hash)").changed() {
                    let v = custom.then(|| info.tag.to_string());
                    actions.push(Box::new(move |st: &mut State| set_prop(st, sel, PROP_BONE_TAG, v, None)));
                }
                if let Some(mut t) = info.tag_override {
                    if ui.add(egui::DragValue::new(&mut t).range(0..=65535)).changed() {
                        actions.push(Box::new(move |st: &mut State| set_prop(st, sel, PROP_BONE_TAG, Some(t.to_string()), Some(format!("rig-tag-{sel}")))));
                    }
                }
            });
            ui.end_row();
            // ---- parent
            ui.label(RichText::new("Parent").color(TEXT_DIM()));
            // a scene layer is "top level"; moving there keeps the part in its layer
            let top = crate::tree::top_parent(d, Some(sel));
            let cur = node.parent.map(|p| if Some(p) == top { "(top level)".into() } else { crate::tree::parent_text(d, p) }).unwrap_or_else(|| "(top level)".into());
            let cb = egui::ComboBox::from_id_salt("rig_parent").selected_text(cur).width(180.0).height(320.0).show_ui(ui, |ui| {
                let r = ui.selectable_label(node.parent == top, "(top level)");
                crate::ui_script::probe("rig_parent_top", r.rect);
                if r.clicked() && node.parent != top {
                    actions.push(Box::new(move |st: &mut State| {
                        if let Some(d) = doc(st) {
                            match edit_rig::reparent_keep_world(d, sel, top) {
                                Ok(mut e) => {
                                    if let SceneEdit::Batch { label, .. } = &mut e {
                                        *label = format!("Move {} to the top level", d.nodes[sel].name);
                                    }
                                    apply(st, e, None);
                                }
                                Err(x) => st.status = format!("Reparent: {x}"),
                            }
                        }
                    }));
                }
                for (bn, n) in &bone_names {
                    if *n == sel {
                        continue;
                    }
                    if ui.selectable_label(node.parent == Some(*n), bn).clicked() {
                        let np = *n;
                        actions.push(Box::new(move |st: &mut State| {
                            if let Some(d) = doc(st) {
                                match edit_rig::reparent_keep_world(d, sel, Some(np)) {
                                    Ok(e) => {
                                        apply(st, e, None);
                                    }
                                    Err(x) => st.status = format!("Reparent: {x}"),
                                }
                            }
                        }));
                    }
                }
            });
            crate::ui_script::probe("rig_parent", cb.response.rect);
            ui.end_row();
            if let Some(pb) = info.palette {
                ui.label(RichText::new("Vanilla parent").color(TEXT_DIM()));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} ({:.0} %)", pb.parent, pb.parent_share * 100.0)).size(11.5));
                    let ok = info.parent_bone.as_deref().is_some_and(|p| pb.parents.iter().any(|x| x == p));
                    if !ok && upfit_rage::validate::rig::strict_parent(&pb.role) {
                        if let Some(&(_, pn)) = bone_names.iter().find(|(n, _)| *n == pb.parent) {
                            if ui.small_button("Use").clicked() {
                                actions.push(Box::new(move |st: &mut State| {
                                    if let Some(d) = doc(st) {
                                        if let Ok(e) = edit_rig::reparent_keep_world(d, sel, Some(pn)) {
                                            apply(st, e, None);
                                        }
                                    }
                                }));
                            }
                        }
                    }
                });
                ui.end_row();
            }
        });
        // ---- transform
        ui.add_space(6.0);
        ui.label(RichText::new("Local transform (ZModeler space: +X left, +Y up, -Z front)").size(11.0).color(TEXT_FAINT()));
        let (scale, rot, pos) = node.local.to_scale_rotation_translation();
        let (rx, ry, rz) = rot.to_euler(EulerRot::XYZ);
        let mut p = pos;
        let mut r = Vec3::new(rx.to_degrees(), ry.to_degrees(), rz.to_degrees());
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Pos").color(TEXT_DIM()));
            for (k, c) in [(0usize, RED()), (1, GREEN()), (2, BLUE())] {
                changed |= ui.add(egui::DragValue::new(&mut p[k]).speed(0.002).max_decimals(4).prefix(["x ", "y ", "z "][k])).on_hover_text(format!("{c:?}")).changed();
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Rot").color(TEXT_DIM()));
            for k in 0..3 {
                changed |= ui.add(egui::DragValue::new(&mut r[k]).speed(0.5).max_decimals(2).suffix("°").prefix(["x ", "y ", "z "][k])).changed();
            }
        });
        if changed {
            let q = Quat::from_euler(EulerRot::XYZ, r.x.to_radians(), r.y.to_radians(), r.z.to_radians());
            let m = Mat4::from_scale_rotation_translation(scale, q, p);
            actions.push(Box::new(move |st: &mut State| {
                if let Some(d) = doc(st) {
                    let e = edit_rig::set_local(d, sel, m);
                    apply(st, e, Some(format!("rig-xf-{sel}")));
                }
            }));
        }
        let gw = upfit_export::rig::to_gta(d.world_transform(sel).w_axis.truncate());
        ui.label(RichText::new(format!("model position (GTA: x right, y front, z up): {:.3}, {:.3}, {:.3}", gw.x, gw.y, gw.z)).size(11.0).color(TEXT_FAINT()));
        // ---- flags
        if info.is_bone_node {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Flags").color(TEXT_DIM()));
                let mut f = info.flags_override.unwrap_or(info.flags);
                let mut fchanged = false;
                for (bit, label) in FLAG_BITS {
                    let mut on = f & bit != 0;
                    if ui.checkbox(&mut on, label).changed() {
                        f = if on { f | bit } else { f & !bit };
                        fchanged = true;
                    }
                }
                if fchanged {
                    actions.push(Box::new(move |st: &mut State| set_prop(st, sel, PROP_BONE_FLAGS, Some(format!("{f:#x}")), None)));
                }
                ui.label(RichText::new(format!("{f:#06x}")).monospace().color(if info.flags_override.is_some() { ORANGE() } else { TEXT_DIM() }));
                if info.flags_override.is_some() && ui.small_button("vanilla").on_hover_text("Remove the override (vanilla table value; jointed parts get LimitRotation at export)").clicked() {
                    actions.push(Box::new(move |st: &mut State| set_prop(st, sel, PROP_BONE_FLAGS, None, None)));
                }
            });
        }
        // ---- joint limit
        if info.bone.is_some() && sel_is_part(&info) {
            joint_ui(ui, &info, slide_info(rig, info.bone.as_deref()), &mut slide_t, &mut actions);
        }
        // ---- light id / extra flags
        if info.role == "light" || info.light_id_override.is_some() {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Light ID").color(TEXT_DIM()));
                let cur = match (info.light_id_override, info.light_id) {
                    (Some(v), _) => LIGHT_NAMES[v.min(18) as usize].to_string(),
                    (None, Some(v)) => format!("vanilla: {}", LIGHT_NAMES[v.min(18) as usize]),
                    _ => "none".into(),
                };
                egui::ComboBox::from_id_salt("rig_light").selected_text(cur).width(170.0).show_ui(ui, |ui| {
                    if ui.selectable_label(info.light_id_override.is_none(), "vanilla (from the bone name)").clicked() {
                        actions.push(Box::new(move |st: &mut State| set_prop(st, sel, PROP_LIGHT_ID, None, None)));
                    }
                    for (i, n) in LIGHT_NAMES.iter().enumerate() {
                        if ui.selectable_label(info.light_id_override == Some(i as u8), *n).clicked() {
                            actions.push(Box::new(move |st: &mut State| set_prop(st, sel, PROP_LIGHT_ID, Some(i.to_string()), None)));
                        }
                    }
                });
            })
            .response
            .on_hover_text("Colour0 alpha of this bone's vehicle_lightsemissive vertices when the mesh has no ZModeler per-vertex IDs");
        }
        if info.role == "extra" {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Extra flags").color(TEXT_DIM()));
                let mut v = edit_rig::prop(&node, PROP_EXTRA_FLAGS).unwrap_or("").to_string();
                let r = ui.add(egui::TextEdit::singleline(&mut v).hint_text("e.g. default on, siren set 1").desired_width(160.0));
                if r.changed() {
                    let v2 = (!v.is_empty()).then_some(v.clone());
                    actions.push(Box::new(move |st: &mut State| set_prop(st, sel, PROP_EXTRA_FLAGS, v2, Some(format!("rig-extra-{sel}")))));
                }
            });
        }
        // ---- LODs + buttons
        if !info.lods.is_empty() {
            ui.label(RichText::new(format!("geometry LODs: {}", info.lods.iter().map(|l| format!("L{l}")).collect::<Vec<_>>().join(" "))).size(11.0).color(TEXT_FAINT()));
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if let Some(m) = edit_rig::mirror_name(&node.name) {
                let exists = edit_rig::find_by_name(d, &m).is_some();
                if ui.add_enabled(!exists, egui::Button::new(format!("Mirror -> {m}"))).on_hover_text("Create the other side: name swapped, world position mirrored in X, under the mirrored parent").clicked() {
                    actions.push(Box::new(move |st: &mut State| mirror(st, sel)));
                }
            }
            let empty = node.children.is_empty() && node.mesh.is_none();
            if ui.add_enabled(empty, egui::Button::new("Delete helper")).on_hover_text("Only empty helpers (no children, no geometry)").clicked() {
                actions.push(Box::new(move |st: &mut State| {
                    if let Some(d) = doc(st) {
                        if let Ok(e) = edit_rig::delete_helper(d, sel) {
                            if apply(st, e, None) {
                                st.select(None, false);
                            }
                        }
                    }
                }));
            }
            if ui.button("Frame").clicked() {
                actions.push(Box::new(|st: &mut State| st.frame_sel_pending = true));
            }
        });
        // ---- palette + findings
        if let Some(pb) = info.palette {
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "vanilla: {:.0} % of cars · flags {:#x} · mesh {:.0} % · physics {:.0} % · joint {:.0} %{} · median ({:.2}, {:.2}, {:.2}) of the box{}",
                    pb.car_share * 100.0,
                    pb.flags,
                    pb.mesh * 100.0,
                    pb.phys * 100.0,
                    pb.joint * 100.0,
                    pb.limit.as_ref().map(|l| format!(" {l}")).unwrap_or_default(),
                    pb.npos[0],
                    pb.npos[1],
                    pb.npos[2],
                    if pb.required { " · REQUIRED" } else { "" }
                ))
                .size(11.0)
                .color(TEXT_FAINT()),
            );
        }
        for f in report.for_node(sel) {
            ui.label(RichText::new(format!("{} {}", f.rule, f.message)).size(11.0).color(sev_color(f.severity)));
        }
    });
    st.rig.name_buf = name_buf;
    st.rig.slide_t = slide_t;
    for a in actions {
        a(st);
    }
}

/// Joint row for bones that can swing: hinged parts, anything with a joint setting, and every
/// geometry part (a joint can be added to any physics part).
fn sel_is_part(info: &rig_check::NodeInfo) -> bool {
    info.joint.is_some() || info.joint_vanilla.is_some() || info.joint_zmodeler.is_some() || info.joint_source == JointSource::Disabled || (!info.lods.is_empty() && info.bone.as_deref() != Some("chassis"))
}

fn joint_text(l: &JointLimit) -> String {
    format!("{} {:.0}..{:.0}°", l.axis.letter(), l.min, l.max)
}

/// The three kinds of joint a part can have.
#[derive(Clone, Copy, PartialEq)]
enum JointKind {
    Hinge,
    Slide,
    None,
}

/// A slide as the Rig panel shows it.
#[derive(Clone, Copy)]
struct SlideInfo {
    /// the setting, in the part's own axes
    own: SlideLimit,
    /// what is exported (along a car axis) and how many degrees the own axis is away from it
    car: SlideLimit,
    off: f32,
    /// the own axis points against the car axis
    against: bool,
}

fn slide_info(rig: &Rig, bone: Option<&str>) -> Option<SlideInfo> {
    let b = &rig.bones[rig.find(bone?)?];
    let (car, off) = b.slide_unrotated()?;
    let own = b.slide()?;
    let unit = |a: Axis| [Vec3::X, Vec3::Y, Vec3::Z][a.index()];
    let against = (b.rot * unit(own.axis)).dot(unit(car.axis)) < 0.0;
    Some(SlideInfo { own, car, off, against })
}

/// Metres from typed text: `0.35`, `0,35 m`, `35cm`, `350 mm`.
fn parse_metres(t: &str) -> Option<f64> {
    let t = t.trim().to_ascii_lowercase().replace(',', ".").replace('−', "-");
    let (num, k) = match &t {
        t if t.ends_with("cm") => (&t[..t.len() - 2], 0.01),
        t if t.ends_with("mm") => (&t[..t.len() - 2], 0.001),
        t if t.ends_with('m') => (&t[..t.len() - 1], 1.0),
        t => (&t[..], 1.0),
    };
    // f32 text form: "35cm" is stored as 0.35, not 0.35000000000000003
    num.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| (v * k * 1e5).round() / 1e5)
}

/// What the joint row did: typed values and clicks are one undo step each, a drag is one.
type RigAction = Box<dyn FnOnce(&mut State)>;

fn set_joint(jn: usize, v: Option<String>) -> RigAction {
    Box::new(move |st: &mut State| set_prop(st, jn, PROP_JOINT, v, None))
}

/// The value of a min / max box after this frame's input.
fn limit_box(r: &egui::Response, jn: usize, v: String, actions: &mut Vec<RigAction>) {
    if r.drag_started() {
        actions.push(Box::new(|st: &mut State| st.rig.joint_drag += 1));
    }
    if r.changed() {
        let drag = r.dragged() || r.drag_stopped();
        actions.push(Box::new(move |st: &mut State| {
            let merge = drag.then(|| format!("rig-joint-{jn}-{}", st.rig.joint_drag));
            set_prop(st, jn, PROP_JOINT, Some(v), merge);
        }));
    }
}

/// Joint editor: Hinge / Slide / None, axis, limits (GTA bone axes; degrees or metres), source
/// chip, vanilla default / ZModeler value / vanilla variants. Every change sets `upfit.joint` on
/// the node the exporter reads last (`rig_check::joint_node`). `preview` = metres the part is
/// shown away from its rest position (never in the document).
fn joint_ui(ui: &mut egui::Ui, info: &rig_check::NodeInfo, slide: Option<SlideInfo>, preview: &mut f32, actions: &mut Vec<RigAction>) {
    let Some(jn) = info.joint_node else { return };
    let bone = info.bone.clone().unwrap_or_default();
    ui.add_space(6.0);
    let kind = match (slide, info.joint) {
        (Some(_), _) => JointKind::Slide,
        (None, Some(_)) => JointKind::Hinge,
        _ => JointKind::None,
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Joint").color(TEXT_DIM())).on_hover_text("How the part moves in game (GTA bone axes: X right, Y front, Z up). A hinge turns, a slide moves straight. A part has one or the other. Vanilla: doors turn about Z, bonnet / boot about X; van side doors slide along Y.");
        for (k, id, text, tip) in [
            (JointKind::Hinge, "hinge", "Hinge", "The part turns about one axis (doors, bonnet, boot)"),
            (JointKind::Slide, "slide", "Slide", "The part moves straight along one axis (van side doors, drawers, trays)"),
            (JointKind::None, "none", "None", "The part does not move"),
        ] {
            let r = ui.selectable_label(kind == k, text);
            crate::ui_script::probe(&format!("rig_joint_{id}"), r.rect);
            if r.on_hover_text(tip).clicked() && kind != k {
                let v = match k {
                    JointKind::Hinge => info.joint_vanilla.or(info.joint_zmodeler).unwrap_or(JointLimit::new(Axis::X, 0.0, 45.0)).format(),
                    JointKind::Slide => SlideLimit::new(Axis::Y, -0.5, 0.0).format(),
                    JointKind::None => "none".into(),
                };
                actions.push(set_joint(jn, Some(v)));
            }
        }
        let (src, col) = match info.joint_source {
            _ if slide.is_some() => ("set", ORANGE()),
            JointSource::Prop => ("set", ORANGE()),
            JointSource::ZModeler => ("ZModeler", ACCENT()),
            JointSource::Vanilla => ("vanilla default", TEXT_DIM()),
            JointSource::Disabled => ("switched off", WARN()),
            JointSource::None => ("", TEXT_FAINT()),
        };
        chip(ui, &src.to_uppercase(), col);
    });
    let axis_box = |ui: &mut egui::Ui, cur: Axis| -> Option<Axis> {
        let mut pick = None;
        let names = ["X (right)", "Y (front)", "Z (up)"];
        let r = egui::ComboBox::from_id_salt("rig_joint_axis").selected_text(names[cur.index()]).width(84.0).show_ui(ui, |ui| {
            for (k, t) in names.iter().enumerate() {
                let r = ui.selectable_label(cur.index() == k, *t);
                crate::ui_script::probe(&format!("rig_axis_{}", ["x", "y", "z"][k]), r.rect);
                if r.clicked() && cur.index() != k {
                    pick = Some(Axis::from_index(k));
                }
            }
        });
        crate::ui_script::probe("rig_axis", r.response.rect);
        r.response.on_hover_text("The part's own axis it moves along or turns about");
        pick
    };
    if let Some(s) = slide {
        let l = s.own;
        ui.horizontal_wrapped(|ui| {
            if let Some(a) = axis_box(ui, l.axis) {
                actions.push(set_joint(jn, Some(SlideLimit::new(a, l.min, l.max).format())));
            }
            let (mut mn, mut mx) = (l.min, l.max);
            let mut metres = |v: &mut f32, range: std::ops::RangeInclusive<f32>, prefix: &'static str| ui.add(egui::DragValue::new(v).speed(0.005).range(range).clamp_existing_to_range(false).max_decimals(4).min_decimals(2).prefix(prefix).suffix(" m").custom_parser(parse_metres).update_while_editing(false));
            let r1 = metres(&mut mn, -20.0..=0.0, "from ");
            let r2 = metres(&mut mx, 0.0..=20.0, "to ");
            for (r, id, v) in [(r1, "rig_slide_from", SlideLimit::new(l.axis, mn, l.max)), (r2, "rig_slide_to", SlideLimit::new(l.axis, l.min, mx))] {
                crate::ui_script::probe(id, r.rect);
                limit_box(&r, jn, v.format(), actions);
                r.on_hover_text("Metres from the closed position; centimetres can be typed too (35cm)");
            }
            ui.label(RichText::new(format!("{:.0} cm travel", l.range() * 100.0)).size(11.0).color(TEXT_FAINT()));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Preview").color(TEXT_DIM()));
            ui.spacing_mut().slider_width = (ui.available_width() - 150.0).clamp(80.0, 180.0);
            let r = ui.add_enabled(l.range() > 0.0, egui::Slider::new(preview, l.min.min(0.0)..=l.max.max(0.0)).max_decimals(3).suffix(" m").handle_shape(egui::style::HandleShape::Circle));
            crate::ui_script::probe("rig_slide_preview", r.rect);
            r.on_hover_text("Shows the part along its way. Only a preview: the model is not changed and nothing is saved.");
            let r = ui.add_enabled(*preview != 0.0, egui::Button::new("Close").small());
            crate::ui_script::probe("rig_slide_rest", r.rect);
            if r.on_hover_text("Back to the closed position").clicked() {
                *preview = 0.0;
            }
        });
        if s.off > 5.0 {
            let r = ui.add(egui::Label::new(RichText::new(format!("This part is turned: its {} axis points {:.0}° away from the nearest car axis. In game it slides straight along the car's {} axis, as the line and the preview show.", l.axis.letter(), s.off, s.car.axis.letter())).size(11.0).color(WARN())).wrap());
            crate::ui_script::probe("rig_slide_turned", r.rect);
        }
        return;
    }
    if let Some(l) = info.joint {
        ui.horizontal_wrapped(|ui| {
            if let Some(a) = axis_box(ui, l.axis) {
                actions.push(set_joint(jn, Some(JointLimit::new(a, l.min, l.max).format())));
            }
            let (mut mn, mut mx) = (l.min, l.max);
            let r1 = ui.add(egui::DragValue::new(&mut mn).speed(0.5).range(-360.0..=0.0).clamp_existing_to_range(false).max_decimals(1).prefix("min ").suffix("°").update_while_editing(false));
            let r2 = ui.add(egui::DragValue::new(&mut mx).speed(0.5).range(0.0..=360.0).clamp_existing_to_range(false).max_decimals(1).prefix("max ").suffix("°").update_while_editing(false));
            for (r, id, v) in [(r1, "rig_hinge_min", JointLimit::new(l.axis, mn, l.max)), (r2, "rig_hinge_max", JointLimit::new(l.axis, l.min, mx))] {
                crate::ui_script::probe(id, r.rect);
                limit_box(&r, jn, v.format(), actions);
            }
            ui.label(RichText::new(format!("{:.0}° open", l.range())).size(11.0).color(TEXT_FAINT()));
        });
    }
    ui.horizontal_wrapped(|ui| {
        if let Some(v) = info.joint_vanilla {
            let is = info.joint == Some(v) && info.joint_source != JointSource::ZModeler;
            if ui.add_enabled(!is, egui::Button::new(format!("Reset to vanilla ({})", joint_text(&v)))).on_hover_text("Most common vanilla record for this part (doors 81-86 %, bonnet 70 %, boot 64 % of the game's cars)").clicked() {
                actions.push(set_joint(jn, Some(v.format())));
            }
        }
        if let Some(z) = info.joint_zmodeler {
            if info.joint != Some(z) && ui.button(format!("ZModeler value ({})", joint_text(&z))).on_hover_text("The limit in the z3d's RotX/RotY/RotZ object options, converted to GTA axes").clicked() {
                actions.push(set_joint(jn, Some(z.format())));
            }
        }
        let variants = upfit_scene::joint::vanilla_variants(&bone);
        if !variants.is_empty() {
            let r = ui.button("Door wizard…");
            crate::ui_script::probe("rig_door_wizard", r.rect);
            if crate::icons::tip(r, "door.wizard", None).clicked() {
                actions.push(Box::new(crate::door_ui::open));
            }
            egui::ComboBox::from_id_salt("rig_joint_variants").selected_text("vanilla variants…").width(130.0).show_ui(ui, |ui| {
                for (v, share) in variants {
                    if ui.selectable_label(info.joint == Some(*v), format!("{}  ({:.0} %)", joint_text(v), share * 100.0)).clicked() {
                        actions.push(set_joint(jn, Some(v.format())));
                    }
                }
            });
        }
        if info.joint_source == JointSource::Prop && ui.small_button("clear").on_hover_text("Remove the setting: ZModeler options, else the vanilla default apply").clicked() {
            actions.push(set_joint(jn, None));
        }
    });
    if let Some(l) = info.joint {
        if rig_check::joint_in_vanilla_range(&bone, &l) == Some(false) {
            let (axes, lo, hi) = upfit_scene::joint::vanilla_envelope(&bone).unwrap();
            ui.label(RichText::new(format!("outside vanilla: {} opens {lo:.0}..{hi:.0}° about {} in the game's cars", bone, axes.iter().map(|a| a.letter()).collect::<String>())).size(11.0).color(WARN()));
        }
    }
}

// ------------------------------------------------------------------------------------------
// sliding part: preview + travel overlay

/// Was the Rig panel drawn just now? The preview and the travel line go with it.
fn panel_shown(st: &State, ctx: &egui::Context) -> bool {
    st.rig.panel_pass > 0 && ctx.cumulative_pass_nr().saturating_sub(st.rig.panel_pass) <= 2
}

/// The selected sliding part: bone index, slide.
fn selected_slide(st: &State) -> Option<(usize, SlideInfo)> {
    let rig = st.rig.rig.as_ref()?;
    let info = rig_check::node_info(doc(st)?, rig, st.selected.filter(|&s| s < doc(st).map_or(0, |d| d.nodes.len()))?);
    Some((rig.find(info.bone.as_deref()?)?, slide_info(rig, info.bone.as_deref())?))
}

/// One metre along the exported slide axis, in display space.
fn slide_dir(st: &State, s: &SlideInfo) -> Vec3 {
    let g = [Vec3::X, Vec3::Y, Vec3::Z][s.car.axis.index()];
    // GTA -> ZModeler (the inverse of `rig::to_gta`), then the viewport's X mirror
    let z = Vec3::new(-g.x, g.z, -g.y);
    let mirrored = doc(st).is_some_and(|d| d.space == upfit_scene::Space::ZModeler);
    let v = if mirrored { Vec3::new(-z.x, z.y, z.z) } else { z };
    // `t` counts along the part's own axis; the car axis may point the other way
    if s.against { -v } else { v }
}

/// Scene nodes that move with bone `b`: its nodes, everything below them, and its child bones.
fn moving_nodes(st: &State, b: usize) -> BTreeSet<usize> {
    let (Some(rig), Some(scene)) = (st.rig.rig.as_ref(), st.scene.as_ref()) else { return BTreeSet::new() };
    let mut bones = BTreeSet::from([b]);
    let mut stack: Vec<usize> = rig.bones[b].children.clone();
    while let Some(k) = stack.pop() {
        if bones.insert(k) {
            stack.extend(&rig.bones[k].children);
        }
    }
    let mut todo: Vec<usize> = bones.iter().flat_map(|&k| rig.bones[k].node.iter().chain(&rig.bones[k].prop_nodes).chain(&rig.bones[k].collision_nodes).copied().collect::<Vec<_>>()).collect();
    todo.extend(rig.parts.iter().filter(|p| bones.contains(&p.bone)).map(|p| p.node));
    let mut out = BTreeSet::new();
    while let Some(n) = todo.pop() {
        if n < scene.nodes.len() && out.insert(n) {
            todo.extend(&scene.nodes[n].children);
        }
    }
    out
}

/// Every frame: show the part at the preview slider's place. Only the vertices on the graphics
/// card move; the scene and the document keep the closed position. Any edit, another selection or
/// another panel in front puts the part back.
pub fn slide_tick(st: &mut State, ctx: &egui::Context) {
    let key = (st.selected, st.history.revision, st.scene.as_ref().map_or(0, |s| s.load_ms.to_bits()));
    if st.rig.slide_key != Some(key) || !panel_shown(st, ctx) {
        st.rig.slide_key = Some(key);
        st.rig.slide_t = 0.0;
    }
    let hit = (st.rig.slide_t != 0.0).then(|| selected_slide(st)).flatten();
    let want = hit.as_ref().map_or(Vec3::ZERO, |(_, s)| slide_dir(st, s) * st.rig.slide_t);
    if want == st.rig.slide_off {
        return;
    }
    let ranges: Vec<(usize, usize)> = match (&hit, st.scene.as_ref()) {
        (Some((b, _)), Some(sc)) => moving_nodes(st, *b).into_iter().filter_map(|n| Some((sc.vbase.get(n).copied().flatten()? as usize, sc.nodes[n].mesh.as_ref()?.verts as usize))).collect(),
        _ => vec![],
    };
    let old = std::mem::replace(&mut st.rig.slide_ranges, ranges.clone());
    st.rig.slide_off = want;
    if let Some(sc) = st.scene.as_ref() {
        let part = |(b, n): (usize, usize)| sc.vertices.get(b..(b + n).min(sc.vertices.len())).unwrap_or_default();
        for r in old.into_iter().filter(|r| !ranges.contains(r)) {
            st.renderer.write_vertices(r.0, part(r));
        }
        for r in ranges {
            let mut v = part(r).to_vec();
            v.iter_mut().for_each(|x| x.pos = (Vec3::from(x.pos) + want).into());
            st.renderer.write_vertices(r.0, &v);
        }
    }
    st.viewport_dirty = true;
}

/// The way of the selected sliding part: a line with both end positions and the part's box there.
fn slide_overlay(st: &State, ui: &egui::Ui, rect: Rect) {
    if !st.show_bones && !panel_shown(st, ui.ctx()) {
        return;
    }
    let (Some((b, s)), Some(scene)) = (selected_slide(st), st.scene.as_ref()) else { return };
    let nodes = moving_nodes(st, b);
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for d in scene.draws.iter().filter(|d| nodes.contains(&d.node)) {
        mn = mn.min(d.min);
        mx = mx.max(d.max);
    }
    let node = st.rig.rig.as_ref().and_then(|r| r.bones[b].node);
    let Some(at) = node.and_then(|n| scene.nodes.get(n)).map(|n| n.world.w_axis.truncate()) else { return };
    let boxed = mn.x <= mx.x;
    // the line starts at the middle of the part, where the eye looks for it
    let o = if boxed { (mn + mx) * 0.5 } else { at };
    let dir = slide_dir(st, &s);
    let vp = st.cam.proj(rect.width() / rect.height().max(1.0)) * st.cam.view();
    let painter = ui.painter_at(rect);
    let to = |p: Vec3| project(&vp, rect, p);
    let (Some(a), Some(c)) = (to(o + dir * s.own.min), to(o + dir * s.own.max)) else { return };
    let col = ORANGE();
    for (t, p, id) in [(s.own.min, a, "rig_slide_end_from"), (s.own.max, c, "rig_slide_end_to")] {
        if boxed && t != 0.0 {
            let k = |i: usize| Vec3::new(if i & 1 == 0 { mn.x } else { mx.x }, if i & 2 == 0 { mn.y } else { mx.y }, if i & 4 == 0 { mn.z } else { mx.z }) + dir * t;
            for (i, j) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
                if let (Some(p), Some(q)) = (to(k(i)), to(k(j))) {
                    painter.line_segment([p, q], Stroke::new(1.0, col.gamma_multiply(0.75)));
                }
            }
        }
        if rect.contains(p) {
            crate::ui_script::probe(id, Rect::from_center_size(p, Vec2::splat(10.0)));
        }
    }
    painter.line_segment([a, c], Stroke::new(5.0, Color32::from_black_alpha(150)));
    painter.line_segment([a, c], Stroke::new(2.5, col));
    let side = if a.x <= c.x { (Align2::RIGHT_BOTTOM, Align2::LEFT_BOTTOM) } else { (Align2::LEFT_BOTTOM, Align2::RIGHT_BOTTOM) };
    for (p, t, al) in [(a, s.own.min, side.0), (c, s.own.max, side.1)] {
        painter.circle_filled(p, 5.0, col);
        painter.circle_stroke(p, 6.0, Stroke::new(1.5, Color32::BLACK));
        let text = if t == 0.0 { "closed".to_string() } else { format!("{:.0} cm", t.abs() * 100.0) };
        let q = p + Vec2::new(if al == Align2::LEFT_BOTTOM { 9.0 } else { -9.0 }, -7.0);
        let g = painter.layout_no_wrap(text, FontId::new(12.0, crate::theme::bold()), Color32::BLACK);
        let r = al.anchor_size(q, g.size() + Vec2::new(8.0, 4.0));
        painter.rect_filled(r, egui::CornerRadius::same(3), col);
        painter.galley(r.min + Vec2::new(4.0, 2.0), g, Color32::BLACK);
    }
    if st.rig.slide_t != 0.0 {
        if let Some(p) = to(o + dir * st.rig.slide_t) {
            painter.circle_filled(p, 4.0, crate::theme::STRONG());
            painter.circle_stroke(p, 5.0, Stroke::new(1.5, Color32::BLACK));
        }
    }
}

/// `rigdump` line: the selected part's joint, the preview and the document.
pub fn dump(st: &mut State) -> String {
    refresh(st);
    let joint = (|| {
        let (d, rig, i) = (doc(st)?, st.rig.rig.as_ref()?, st.selected?);
        let info = rig_check::node_info(d, rig, i);
        let what = match (slide_info(rig, info.bone.as_deref()), info.joint) {
            (Some(s), _) => format!("{} (car axis {}, {:.0} deg off)", s.own.format(), s.car.axis.letter(), s.off),
            (None, Some(l)) => format!("hinge {}", l.format()),
            _ => format!("none ({:?})", info.joint_source),
        };
        Some(format!("bone {:?} joint {what}", info.bone.unwrap_or_default()))
    })();
    format!(
        "rigdump: {} | preview {:.3} m, moved {} meshes by ({:.3}, {:.3}, {:.3}) | undo {} ({}) | hash {}",
        joint.unwrap_or_else(|| "no selection".into()),
        st.rig.slide_t,
        st.rig.slide_ranges.len(),
        st.rig.slide_off.x,
        st.rig.slide_off.y,
        st.rig.slide_off.z,
        st.history.undo_depth(),
        st.history.undo_label().unwrap_or_default(),
        crate::addon_tools::full_hash(st)
    )
}

fn add_ui(st: &mut State, ui: &mut egui::Ui) {
    section(ui, "ADD DUMMY");
    let Some(d) = doc(st) else { return };
    let present: BTreeSet<String> = st.rig.rig.as_ref().map(|r| r.bones.iter().map(|b| b.name.clone()).collect()).unwrap_or_default();
    let mut add: Option<String> = None;
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut st.rig.custom_name).hint_text("name (e.g. siren1, misc_q)").desired_width(150.0));
            crate::ui_script::probe("rig_add_name", r.rect);
            let r = ui.button("Add");
            crate::ui_script::probe("rig_add", r.rect);
            if r.clicked() {
                add = Some(st.rig.custom_name.clone());
            }
            ui.add(egui::TextEdit::singleline(&mut st.rig.add_filter).hint_text("filter palette…").desired_width(110.0));
        });
        let filt = st.rig.add_filter.to_ascii_lowercase();
        let pal = upfit_rage::validate::rig::palette();
        let mut rows: Vec<&upfit_rage::validate::rig::PaletteBone> = pal.bones.iter().filter(|b| !present.contains(&b.name) && (filt.is_empty() || b.name.contains(&filt))).collect();
        rows.sort_by(|a, b| b.required.cmp(&a.required).then(b.car_share.partial_cmp(&a.car_share).unwrap()));
        egui::ScrollArea::vertical().id_salt("rig_palette").max_height(150.0).show(ui, |ui| {
            for b in rows.iter().take(80) {
                ui.horizontal(|ui| {
                    if ui.small_button("+").clicked() {
                        add = Some(b.name.clone());
                    }
                    ui.label(RichText::new(&b.name).monospace().color(if b.required { TEXT() } else { TEXT_DIM() }));
                    ui.label(RichText::new(format!("{} · {:.0} % · under {}", b.role, b.car_share * 100.0, b.parent)).size(10.5).color(TEXT_FAINT()));
                    if b.required {
                        chip(ui, "REQ", WARN());
                    }
                });
            }
        });
        let _ = d;
    });
    if let Some(n) = add {
        add_one(st, &n);
    }
}

fn findings_ui(st: &mut State, ui: &mut egui::Ui) {
    section(ui, "FINDINGS");
    let Some(r) = st.rig.report.clone() else { return };
    let mut act: Option<Fix> = None;
    let mut select: Option<usize> = None;
    card(ui, |ui| {
        if r.findings.is_empty() {
            ui.label(RichText::new("No findings.").color(TEXT_FAINT()));
        }
        for (k, f) in r.findings.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                let (r0, _) = ui.allocate_exact_size(Vec2::new(4.0, 14.0), Sense::hover());
                ui.painter().rect_filled(r0, egui::CornerRadius::same(1), sev_color(f.severity));
                let t = RichText::new(format!("{}  {}", f.rule, f.message)).size(11.5).color(if f.severity == Severity::Info { TEXT_DIM() } else { TEXT() });
                if let Some(n) = f.node {
                    if ui.add(egui::Label::new(t).sense(Sense::click())).on_hover_text("Select").clicked() {
                        select = Some(n);
                    }
                } else {
                    ui.label(t);
                }
                match &f.fix {
                    Some(Fix::Rename { to, .. }) => {
                        if ui.small_button(format!("Rename to {to}")).clicked() {
                            act = f.fix.clone();
                        }
                    }
                    Some(Fix::Reparent { .. }) => {
                        if ui.small_button("Reparent").clicked() {
                            act = f.fix.clone();
                        }
                    }
                    Some(Fix::AddMissing(v)) => {
                        if ui.small_button(format!("Add {}", v.len())).clicked() {
                            act = f.fix.clone();
                        }
                    }
                    None => {}
                }
                let _ = k;
            });
        }
    });
    if let Some(n) = select {
        st.select(Some(n), true);
    }
    match act {
        Some(Fix::Rename { node, to }) => {
            if let Some(d) = doc(st) {
                let e = edit_rig::rename(d, node, &to);
                apply(st, e, None);
            }
        }
        Some(Fix::Reparent { node, parent }) => {
            if let Some(d) = doc(st) {
                if let Ok(e) = edit_rig::reparent_keep_world(d, node, Some(parent)) {
                    apply(st, e, None);
                }
            }
        }
        Some(Fix::AddMissing(v)) => {
            add_missing(st, &v);
        }
        None => {}
    }
}

// ------------------------------------------------------------------------------------------
// viewport overlay

fn project(vp: &Mat4, rect: Rect, p: Vec3) -> Option<Pos2> {
    let c = *vp * Vec4::new(p.x, p.y, p.z, 1.0);
    if c.w <= 1e-6 {
        return None;
    }
    let n = c.truncate() / c.w;
    Some(Pos2::new(rect.left() + (n.x * 0.5 + 0.5) * rect.width(), rect.top() + (0.5 - n.y * 0.5) * rect.height()))
}

/// Bones as lines, dummies as axis crosses, the selection with a move gizmo; click-to-select
/// helpers. Call at the end of the viewport tab (after the scene image is painted).
pub fn viewport_overlay(st: &mut State, ui: &mut egui::Ui, pane: usize, rect: Rect, resp: &egui::Response) {
    slide_overlay(st, ui, rect);
    if !st.show_bones {
        crate::dummy_ui::marks(st, ui, pane, rect, resp);
        return;
    }
    refresh(st);
    let (Some(scene), Some(rig)) = (st.scene.as_ref(), st.rig.rig.as_ref()) else { return };
    let aspect = rect.width() / rect.height().max(1.0);
    let vp = st.cam.proj(aspect) * st.cam.view();
    let painter = ui.painter_at(rect);
    let pos = |n: usize| scene.nodes.get(n).map(|x| x.world.w_axis.truncate());
    let size = ((scene.max - scene.min).length() * 0.012).max(1e-3);
    let sel = st.selected;
    let mut hits: Vec<(usize, Pos2)> = Vec::new();
    // parent -> child lines
    for b in &rig.bones {
        let (Some(n), Some(p)) = (b.node, b.parent) else { continue };
        let Some(pn) = rig.bones[p].node else { continue };
        let (Some(a), Some(c)) = (pos(pn).and_then(|x| project(&vp, rect, x)), pos(n).and_then(|x| project(&vp, rect, x))) else { continue };
        let hl = sel == Some(n) || sel == Some(pn);
        painter.line_segment([a, c], Stroke::new(if hl { 2.0 } else { 1.0 }, if hl { ORANGE() } else { BONE().gamma_multiply(0.55) }));
    }
    // dummies (axis crosses) and bone joints (dots)
    for b in &rig.bones {
        let Some(n) = b.node else { continue };
        let Some(w) = scene.nodes.get(n).map(|x| x.world) else { continue };
        let o = w.w_axis.truncate();
        let Some(po) = project(&vp, rect, o) else { continue };
        if !rect.contains(po) {
            continue;
        }
        hits.push((n, po));
        let is_sel = sel == Some(n);
        if scene.nodes[n].has_mesh || scene.nodes[n].kind == "Compound" {
            painter.circle_filled(po, if is_sel { 4.0 } else { 2.5 }, if is_sel { ORANGE() } else { BONE() });
        } else {
            for (k, c) in [(0usize, RED()), (1, GREEN()), (2, BLUE())] {
                let axis = w.col(k).truncate().normalize_or_zero() * size;
                if let Some(pe) = project(&vp, rect, o + axis) {
                    painter.line_segment([po, pe], Stroke::new(if is_sel { 2.0 } else { 1.2 }, if is_sel { c } else { c.gamma_multiply(0.8) }));
                }
            }
            painter.circle_stroke(po, 3.0, Stroke::new(1.0, if is_sel { ORANGE() } else { DUMMY() }));
        }
        if is_sel || resp.hover_pos().is_some_and(|h| h.distance(po) < 8.0) {
            painter.text(po + Vec2::new(7.0, -7.0), Align2::LEFT_BOTTOM, &b.name, FontId::new(11.5, egui::FontFamily::Proportional), if is_sel { crate::theme::STRONG() } else { TEXT() });
        }
    }
    // click near a helper selects it (wins over the mesh pick of the same click, but not over a tool
    // that waited for the click)
    let mut click: Option<(usize, String)> = None;
    if resp.clicked() && st.views.click_free && st.create.tool.is_none() {
        if let Some(h) = resp.interact_pointer_pos() {
            if let Some(&(n, _)) = hits.iter().filter(|(_, p)| p.distance(h) < 8.0).min_by(|a, b| a.1.distance(h).partial_cmp(&b.1.distance(h)).unwrap()) {
                click = Some((n, scene.nodes[n].name.clone()));
            }
        }
    }
    let gizmo = sel.filter(|s| rig.bones.iter().any(|b| b.node == Some(*s))).and_then(|s| pos(s).map(|o| (s, o)));
    if let Some((n, name)) = click {
        st.select(Some(n), true);
        st.status = format!("Selected {name}");
        return;
    }
    // move gizmo on the selected bone/helper
    let Some((s, o)) = gizmo else { return };
    let Some(po) = project(&vp, rect, o) else { return };
    let mut drag: Option<(usize, f32)> = None;
    for (k, c) in [(0usize, RED()), (1, GREEN()), (2, BLUE())] {
        let mut axis = Vec3::ZERO;
        axis[k] = 1.0;
        let Some(pe) = project(&vp, rect, o + axis * size) else { continue };
        let dir = pe - po;
        let len = dir.length();
        if len < 1e-3 {
            continue;
        }
        let dirn = dir / len;
        let tip = po + dirn * 56.0;
        let id = ui.scope_id().with(("rig_gizmo", k));
        let hr = ui.interact(Rect::from_center_size(tip, Vec2::splat(14.0)), id, Sense::drag());
        let hot = hr.hovered() || hr.dragged();
        painter.line_segment([po, tip], Stroke::new(if hot { 3.0 } else { 2.0 }, c));
        painter.circle_filled(tip, if hot { 6.0 } else { 4.5 }, c);
        if hr.drag_started() {
            st.rig.drag = Some((s, k));
        }
        if hr.dragged() && st.rig.drag == Some((s, k)) {
            let dpx = hr.drag_delta().dot(dirn);
            // world units per pixel along this axis
            drag = Some((k, dpx * size / len));
        }
        if hr.drag_stopped() {
            st.rig.drag = None;
        }
    }
    if let Some((k, du)) = drag {
        if du.abs() > 0.0 {
            let Some(d) = doc(st) else { return };
            // display space = flip(X) * source space for ZModeler scenes
            let mut delta = Vec3::ZERO;
            delta[k] = du;
            if d.space == upfit_scene::Space::ZModeler {
                delta.x = -delta.x;
            }
            let wp = d.world_transform(s).w_axis.truncate() + delta;
            let e = edit_rig::set_world_position(d, s, wp);
            st.apply_edit(e, Some(format!("rig-move-{s}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metres_accept_centimetres() {
        for (t, v) in [("0.35", 0.35), ("35cm", 0.35), ("-35 cm", -0.35), ("0,35 m", 0.35), ("350mm", 0.35), ("-1.25", -1.25)] {
            assert_eq!(parse_metres(t), Some(v), "{t}");
        }
        assert_eq!(parse_metres("cm"), None);
        assert_eq!(parse_metres("abc"), None);
    }
}
