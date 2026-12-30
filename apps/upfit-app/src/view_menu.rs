//! Right-click menu in the 3D / orthographic views, arranged like ZModeler's view
//! menu: Convert to / Edit / Axes /
//! Mapping submenus, Find in views, Show in tree, then instances and (add-on on) mod kits.
//!
//! Right-mouse rule: the menu opens only on a right-CLICK without drag when no
//! tool operation is in progress (armed Modify tool, pick, pivot placing, copy move, lasso,
//! create stroke). Otherwise right-click cancels the tool exactly as before, and right-DRAG
//! stays navigation (egui only reports `secondary_clicked` for a press + release that did not
//! move beyond the click threshold).
//!
//! Every entry calls the SAME function the Modify panel / scene tree / keys call. Two actions
//! are new here (they had no object-level form): Delete a whole part (core
//! `upfit_scene::edit_rig::delete_parts`, one undo step, asks first when the part has
//! children, refuses the chassis / top-level nodes) and Flip a whole part (the existing face
//! Flip on every face of the part's meshes; a shared shape goes through the "shared by N
//! parts" dialog). Entries that do not apply are greyed with the reason on hover.
//!
//! The scene tree's menu uses the same wording and order for the entries both have
//! (`tree_menu`, flat with section labels so older scripts still click the same probes).

use eframe::egui::{self, Color32, Id, Pos2, RichText};
use upfit_mesh::SubSelection;

use crate::app::State;
use crate::copy_ui::TreeAction;
use crate::create_ui::PrimKind;
use crate::modify_panel::Op;
use crate::selection::{NodeId, SelectMode};
use crate::theme::{TEXT_DIM, TEXT_FAINT};
use crate::views::Shading;

/// What the menu was opened on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// a part at Object level
    Object(NodeId),
    /// Vertex / Edge / Polygon / Element level: the sub-selection actions
    Sub,
    /// empty space (nothing under the cursor at Object level)
    Empty,
}

#[derive(Clone, Copy, Debug)]
pub struct Open {
    pub pane: usize,
    pub pos: Pos2,
    pub kind: Kind,
}

/// One menu entry's action (shared by the view menu and the scene tree menu).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Tree(TreeAction),
    Delete,
    Flip,
    Disable,
    /// 0 centre to object, 1 reset to world, 2 reset to parent, 3 reset to pivot helper
    Axis(u8),
    FindInViews,
    ShowInTree,
    /// instance_ui::tree_action codes (0 select all, 1 make unique, 2 replace)
    Inst(u8),
    /// modkit_ui::tree_menu codes
    Mod(u8),
    /// index into the add-on commands listed for the clicked part
    Addon(usize),
    Sub(Op),
    Paste,
    Add(PrimKind),
    /// a dummy at the clicked point
    Dummy,
    Fit,
    Shading(Shading),
    Grid,
    Quad,
}

/// Why entries are greyed (None = available), computed once per menu / document revision.
#[derive(Clone, Debug, Default)]
pub struct Reasons {
    pub dummy: Option<String>,
    pub compound: Option<String>,
    pub delete: Option<String>,
    /// nodes Delete removes beyond the listed parts (their children)
    pub children: usize,
    pub flip: Option<String>,
    pub uv: Option<String>,
    pub linked: usize,
    pub disabled: bool,
    pub targets: usize,
    pub name: String,
}

#[derive(Default)]
pub struct ViewMenu {
    /// an opening decided by the viewport input this frame
    request: Option<Open>,
    pub cur: Option<Open>,
    cache: Option<((usize, usize, usize, usize, Vec<NodeId>), Reasons)>,
    /// "Delete <name> with its N children?" (nodes, children)
    pub confirm: Option<(Vec<NodeId>, usize)>,
    pub opened: u32,
    pub last: String,
    pub log: Vec<String>,
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// True while a tool owns the right button (right-click then cancels it instead of opening the
/// menu). Read BEFORE the viewport input handlers run (they end some of these on the click).
pub fn tool_active(st: &State) -> bool {
    crate::addon_tools::picking(st).is_some() || other_tool_active(st)
}

/// A tool of the app itself owns the next click (an add-on's pick gives way to it).
pub fn other_tool_active(st: &State) -> bool {
    st.selmode.armed.is_some() || st.modify.pick.is_some() || st.axis.copy_pick || st.pivot.placing || st.gizmo.picking_pivot || st.copy.move_armed.is_some()
}

/// The parts the selection-wide entries act on (the object selection, else the tree's).
pub fn targets(st: &State) -> Vec<NodeId> {
    let mut v: Vec<NodeId> = st.selection.nodes.clone();
    if v.is_empty() {
        v.extend(st.selected);
    }
    v
}

/// Right-click without drag in pane `pane` at `pos` with no tool active: select the part under
/// the cursor (Object level, if not already selected) and open the menu.
pub fn on_right_click(st: &mut State, pane: usize, pos: Pos2) {
    let rect = st.viewport_rect;
    let kind = if st.selection.mode.is_sub() && doc(st).is_some() {
        Kind::Sub
    } else {
        let hit = st.scene.as_ref().and_then(|s| {
            let nx = (pos.x - rect.left()) / rect.width() * 2.0 - 1.0;
            let ny = 1.0 - (pos.y - rect.top()) / rect.height() * 2.0;
            let (o, d) = st.cam.ray(nx, ny, rect.width() / rect.height().max(1.0));
            s.pick_face(o, d, &crate::disable::pick_mask(st)).map(|(di, _, _)| (s.draws[di].node, s.draws[di].material))
        });
        match hit {
            Some((n, m)) => {
                // the same rule as a left click: the part joins as the only selection unless it
                // is already part of the selection (then the selection stays, it becomes primary)
                if !st.selection.nodes.contains(&n) {
                    st.selection.combine_nodes([n], crate::selection::Combine::Replace);
                    st.select_material(Some(m), false);
                }
                st.select(Some(n), false);
                st.selection_changed();
                Kind::Object(n)
            }
            None => Kind::Empty,
        }
    };
    st.vmenu.request = Some(Open { pane, pos, kind });
    st.vmenu.opened += 1;
}

fn reasons(st: &mut State, node: NodeId) -> Reasons {
    let t = targets(st);
    let key = (node, st.history.undo_depth(), st.history.redo_depth(), doc(st).map(|d| d.nodes.len()).unwrap_or(0), t.clone());
    if let Some((k, r)) = &st.vmenu.cache {
        if *k == key {
            return r.clone();
        }
    }
    let (dummy, compound) = crate::copy_ui::refusals(st, node);
    crate::instance_ui::refresh(st);
    let linked = crate::instance_ui::count(st, node);
    let busy = crate::modify_panel::busy(st);
    let r = match doc(st) {
        None => {
            let no = Some(crate::app::no_model(st).to_string());
            Reasons { dummy, compound, delete: no.clone(), flip: no.clone(), uv: no, ..Default::default() }
        }
        Some(d) => {
            let name = d.nodes.get(node).map(|n| n.name.clone()).unwrap_or_default();
            let (delete, children) = match upfit_scene::edit_rig::delete_parts(d, &t) {
                Ok(_) => {
                    let all = upfit_scene::edit_rig::delete_order(d, &t).len();
                    let tops = t.iter().filter(|&&n| !t.iter().any(|&o| o != n && is_inside(d, n, o))).count();
                    (None, all.saturating_sub(tops))
                }
                Err(e) => (Some(e.0), 0),
            };
            let meshes: usize = t.iter().map(|&n| part_meshes(d, n).len()).sum();
            let flip = if busy {
                Some("another mesh operation is still running".into())
            } else if meshes == 0 {
                Some(if t.len() > 1 { "none of the selected parts has geometry (dummies / helpers)".into() } else { format!("{name} has no geometry of its own (a dummy / helper)") })
            } else {
                None
            };
            let uv = part_meshes(d, node).is_empty().then(|| format!("{name} has no geometry to unwrap"));
            let disabled = t.iter().all(|&n| d.nodes.get(n).is_some_and(upfit_scene::disabled::is_disabled));
            Reasons { dummy, compound, delete, children, flip, uv, linked, disabled, targets: t.len(), name }
        }
    };
    st.vmenu.cache = Some((key, r.clone()));
    r
}

fn is_inside(d: &upfit_scene::Scene, n: usize, top: usize) -> bool {
    let mut p = Some(n);
    while let Some(i) = p {
        if i == top {
            return true;
        }
        p = d.nodes.get(i).and_then(|x| x.parent);
    }
    false
}

/// The meshes that make up part `n`: its own, plus its LOD slots (`<part>_L0`.. children /
/// compound LOD slots, collision excluded).
pub fn part_meshes(d: &upfit_scene::Scene, n: NodeId) -> Vec<NodeId> {
    let Some(x) = d.nodes.get(n) else { return vec![] };
    let mut v = Vec::new();
    if x.mesh.is_some() {
        v.push(n);
    }
    for &c in &x.children {
        let k = &d.nodes[c];
        if k.mesh.is_none() {
            continue;
        }
        let lname = k.name.to_ascii_lowercase();
        let slot = matches!(k.lod.map(|l| l.level), Some(upfit_scene::LodLevel::L(_)));
        let suffix = ["_l0", "_l1", "_l2", "_l3", "_l4"].iter().any(|s| lname.ends_with(s));
        if slot || suffix {
            v.push(c);
        }
    }
    v
}

// ------------------------------------------------------------------------------ actions

/// Delete the selected parts (Edit > Delete at Object level): asks first when they have
/// children; refusals (chassis, top-level) shown as is. One undo step.
pub fn request_delete(st: &mut State, nodes: Vec<NodeId>) {
    let Some(d) = doc(st) else {
        st.status = crate::app::no_model(st).into();
        return;
    };
    if let Err(e) = upfit_scene::edit_rig::delete_parts(d, &nodes) {
        st.status = format!("Delete: {}", e.0);
        st.vmenu.log.push(st.status.clone());
        return;
    }
    let all = upfit_scene::edit_rig::delete_order(d, &nodes).len();
    let tops = nodes.iter().filter(|&&n| !nodes.iter().any(|&o| o != n && is_inside(d, n, o))).count();
    let kids = all.saturating_sub(tops);
    if kids > 0 {
        st.vmenu.confirm = Some((nodes, kids));
        st.status = format!("Delete: {} under the selection. Answer the question to go on.", if kids == 1 { "1 part is".into() } else { format!("{kids} parts are") });
        return;
    }
    do_delete(st, &nodes);
}

fn do_delete(st: &mut State, nodes: &[NodeId]) -> bool {
    let Some(d) = doc(st) else { return false };
    let n_before = d.nodes.len();
    let e = match upfit_scene::edit_rig::delete_parts(d, nodes) {
        Ok(e) => e,
        Err(e) => {
            st.status = format!("Delete: {}", e.0);
            return false;
        }
    };
    let label = e.label();
    if !st.apply_edit(e, None) {
        return false;
    }
    st.selection.clear();
    st.selection.nodes.clear();
    st.select(None, false);
    st.selection_changed();
    st.recompute_masks();
    let n_after = doc(st).map(|d| d.nodes.len()).unwrap_or(0);
    st.status = crate::keys::words({
        let n = n_before - n_after;
        format!("{label}: {n} part{} removed. Ctrl+Z brings {} back.", if n == 1 { "" } else { "s" }, if n == 1 { "it" } else { "them" })
    });
    st.vmenu.last = st.status.clone();
    st.vmenu.log.push(st.status.clone());
    true
}

/// Flip every face of the parts' meshes (the existing face Flip, one undo step). A shared
/// shape opens the "shared by N parts" dialog unless `all_instances` (its "Edit all of them").
pub fn flip_parts(st: &mut State, nodes: &[NodeId], all_instances: bool) -> bool {
    let Some(d) = doc(st) else { return false };
    let mut meshes: Vec<NodeId> = nodes.iter().flat_map(|&n| part_meshes(d, n)).collect();
    meshes.sort_unstable();
    meshes.dedup();
    if meshes.is_empty() {
        st.status = "Flip: the selected part has no geometry (a dummy / helper)".into();
        return false;
    }
    if !all_instances {
        for &m in &meshes {
            if let Err(e) = upfit_mesh::instance::check_unshared(d, m) {
                if matches!(e, upfit_mesh::MeshError::SharedMesh { .. }) {
                    st.inst.pending = Some(crate::instance_ui::Retry::FlipObject(nodes[0]));
                    crate::instance_ui::refused(st, "Flip", &e);
                    return false;
                }
            }
        }
    }
    let work: Vec<(NodeId, SubSelection)> = meshes
        .iter()
        .filter_map(|&m| {
            let tris = d.nodes[m].mesh.and_then(|mi| d.meshes.get(mi)).map(|x| x.indices.len() / 3)?;
            Some((m, SubSelection::faces(0..tris as u32)))
        })
        .collect();
    st.vmenu.last = format!("Flip: {} mesh(es), every face", work.len());
    crate::modify_panel::run_on(st, Op::Flip, work);
    true
}

/// Ctrl+V's paste, also the empty-space menu entry.
pub fn paste(st: &mut State) {
    crate::copy_ui::paste(st);
}

fn add_here(st: &mut State, k: PrimKind, pane: usize, pos: Pos2) {
    crate::views::load(st, pane);
    let r = st.viewport_rect;
    let nx = (pos.x - r.left()) / r.width() * 2.0 - 1.0;
    let ny = 1.0 - (pos.y - r.top()) / r.height() * 2.0;
    let (o, dir) = st.cam.ray(nx, ny, r.width() / r.height().max(1.0));
    let n = st.cam.forward();
    let den = dir.dot(n);
    let at = if den.abs() > 1e-6 { o + dir * ((st.cam.target - o).dot(n) / den) } else { st.cam.target };
    let mut p = st.create.params.clone();
    p.kind = k;
    p.centre = at;
    p.axis = 1;
    p.parent = doc(st).and_then(|d| upfit_scene::edit_rig::find_by_name(d, "chassis"));
    crate::create_ui::create(st, p, false);
    st.create.params.parent = None;
}

/// Apply one entry for `node` (the right-clicked part). Shared by the view and tree menus.
pub fn apply(st: &mut State, node: Option<NodeId>, a: Act) {
    // a part-level entry acts on the clicked part: make it part of the selection first
    if let Some(n) = node {
        if !matches!(a, Act::Sub(_) | Act::Paste | Act::Add(_) | Act::Dummy | Act::Fit | Act::Shading(_) | Act::Grid | Act::Quad) {
            if !st.selection.nodes.contains(&n) {
                st.selection.mode = SelectMode::Object;
                st.selection.clear();
                st.selection.nodes = vec![n];
            }
            st.select(Some(n), false);
            st.selection_changed();
        }
    }
    let pane = st.vmenu.cur.map(|c| c.pane).unwrap_or(st.views.active);
    st.vmenu.log.push(format!("menu: {a:?} on {node:?}"));
    match (a, node) {
        (Act::Tree(t), Some(n)) => crate::copy_ui::apply_tree_action(st, n, t),
        (Act::Delete, _) => {
            let t = targets(st);
            request_delete(st, t);
        }
        (Act::Flip, _) => {
            let t = targets(st);
            flip_parts(st, &t, false);
        }
        (Act::Disable, _) => crate::disable::toggle_selected(st),
        (Act::Axis(k), _) => {
            let _ = match k {
                0 => crate::local_axis::centre_to_object(st),
                1 => crate::local_axis::reset_world(st),
                2 => crate::local_axis::reset_parent(st),
                _ => crate::local_axis::to_pivot_helper(st),
            };
        }
        (Act::FindInViews, _) => {
            st.views.frame_sel_views = true;
            st.status = "Find in views: the selection is framed in every view".into();
        }
        (Act::ShowInTree, Some(n)) => {
            st.select(Some(n), true);
            st.status = "Show in tree: the part is revealed in the Scene tree".into();
        }
        (Act::Inst(k), Some(n)) => crate::instance_ui::tree_action(st, n, k),
        (Act::Mod(k), Some(n)) => match k {
            0 => crate::modkit_ui::open_wizard(st, false),
            1 => crate::modkit_ui::show_node(st, n),
            _ => crate::modkit_ui::unmark_node(st, n),
        },
        (Act::Addon(k), Some(n)) => {
            if let Some(c) = crate::addon_tools::node_commands(st, n).get(k) {
                crate::addon_tools::run_command(st, &c.0, &c.1, Some(n));
            }
        }
        (Act::Sub(op), _) => {
            crate::modify_panel::run_selection(st, op);
        }
        (Act::Paste, _) => paste(st),
        (Act::Add(k), _) => {
            let pos = st.vmenu.cur.map(|c| c.pos).unwrap_or(st.viewport_rect.center());
            add_here(st, k, pane, pos);
        }
        (Act::Dummy, _) => {
            let pos = st.vmenu.cur.map(|c| c.pos).unwrap_or(st.viewport_rect.center());
            crate::dummy_ui::view_click(st, pane, pos);
        }
        (Act::Fit, _) => st.views.frame_all_views = true,
        (Act::Shading(s), _) => crate::views::set_shading(st, pane, s),
        (Act::Grid, _) => crate::views::toggle_grid(st, pane),
        (Act::Quad, _) => crate::views::toggle_maximise(st, pane),
        _ => st.status = "Select a part first".into(),
    }
    st.vmenu.last = format!("{a:?} -> {}", st.status);
    st.viewport_dirty = true;
}

// ------------------------------------------------------------------------------ UI

/// The command an entry of the right-click menus stands for (its icon); the names are the probes'
/// without `vm_` / `tree_`.
fn command_of(probe: &str) -> String {
    let p = probe.trim_start_matches("vm_").trim_start_matches("tree_");
    match p {
        "to_dummy" => "object.to_dummy",
        "to_compound" => "object.to_compound",
        "edit" | "convert" | "mapping" | "axes" => "",
        "copy" | "copy_children" => "edit.copy",
        "delete" => "edit.delete_object",
        "flip" => "mesh.flip",
        "disable" => "edit.disable",
        "axis_center" => "axes.centre",
        "axis_world" => "axes.reset_world",
        "axis_parent" => "axes.reset_parent",
        "axis_pivot" => "axes.pivot",
        "edit_uv" => "uv.edit",
        "find" => "view.frame_sel_views",
        "paste" => "edit.paste",
        "add" => "create.menu",
        "add_dummy" => "create.dummy",
        "fit" => "view.frame_all",
        "quad" => "view.quad",
        "mirror_object" => "object.mirror",
        _ if p.starts_with("mirror_") => "object.mirror_copy",
        _ => {
            if let Some(k) = p.strip_prefix("add_") {
                return format!("create.{k}");
            }
            return p.strip_prefix("sub_").and_then(|k| SUB_OPS.iter().find(|o| o.id() == k)).map(|o| crate::modify_panel::op_action(*o).to_string()).unwrap_or_default();
        }
    }
    .into()
}

fn item(ui: &mut egui::Ui, txt: &str, probe: &str, why: Option<&str>) -> bool {
    let r = crate::menu::add(ui, why.is_none(), &command_of(probe), RichText::new(txt).size(crate::theme::pt(12.0)), |b| b);
    crate::ui_script::probe(probe, r.rect);
    let r = match why {
        Some(w) => r.on_disabled_hover_text(format!("Not available: {w}")),
        None => r,
    };
    let c = r.clicked();
    if c {
        ui.close();
    }
    c
}

fn sub<R>(ui: &mut egui::Ui, txt: &str, probe: &str, f: impl FnOnce(&mut egui::Ui) -> R) {
    let r = crate::menu::sub(ui, &command_of(probe), RichText::new(txt).size(crate::theme::pt(12.0)), |ui| {
        ui.set_min_width(190.0);
        f(ui)
    });
    crate::ui_script::probe(probe, r.response.rect);
}

const AXES: [(&str, &str); 4] = [("Centre axes to object", "vm_axis_center"), ("Reset to world", "vm_axis_world"), ("Reset to parent", "vm_axis_parent"), ("Reset to pivot helper", "vm_axis_pivot")];

/// The object itself, across an axis, with or without what hangs on it.
fn mirror_items(ui: &mut egui::Ui, kids: usize, p: &str) -> Option<TreeAction> {
    let mut a = None;
    for children in [true, false] {
        if !children && kids == 0 {
            break;
        }
        for (k, ax) in crate::axes::letters() {
            let t = match (kids, children) {
                (0, _) => format!("Across {ax}"),
                (_, true) => format!("Across {ax}, with children"),
                _ => format!("Across {ax}, children stay"),
            };
            if item(ui, &t, &format!("{p}_mirobj_{}{}", ax.to_ascii_lowercase(), if children { "" } else { "_alone" }), None) {
                a = Some(TreeAction::MirrorObject { axis: k, children });
            }
        }
    }
    a
}

/// Object-level menu body.
fn object_menu(ui: &mut egui::Ui, r: &Reasons, modkits: Option<bool>, addons: &[crate::addon_tools::MenuCmd]) -> Option<Act> {
    let mut a = None;
    ui.set_min_width(200.0);
    let head = if r.targets > 1 { format!("{}  (+{} selected)", r.name, r.targets - 1) } else { r.name.clone() };
    let h = ui.label(RichText::new(head).size(crate::theme::pt(11.0)).strong().color(TEXT_DIM()));
    if r.targets > 1 {
        h.on_hover_text("Several parts are selected: Delete, Flip, Disable and Make unique act on all of them; the other entries on the part you right-clicked.");
    }
    ui.separator();
    sub(ui, "Convert to", "vm_convert", |ui| {
        if item(ui, "Dummy", "vm_to_dummy", r.dummy.as_deref()) {
            a = Some(Act::Tree(TreeAction::Dummy));
        }
        if item(ui, "Compound", "vm_to_compound", r.compound.as_deref()) {
            a = Some(Act::Tree(TreeAction::Compound));
        }
    });
    sub(ui, "Edit", "vm_edit", |ui| {
        if item(ui, "Copy", "vm_copy", None) {
            a = Some(Act::Tree(TreeAction::Copy { children: false }));
        }
        if item(ui, "Copy with children", "vm_copy_children", None) {
            a = Some(Act::Tree(TreeAction::Copy { children: true }));
        }
        for (k, ax) in crate::axes::letters() {
            if item(ui, &format!("Mirrored copy across {ax}"), &format!("vm_mirror_{}", ax.to_ascii_lowercase()), None) {
                a = Some(Act::Tree(TreeAction::Mirrored { axis: k }));
            }
        }
        sub(ui, "Mirror object in place", "vm_mirror_object", |ui| a = a.or(mirror_items(ui, r.children, "vm").map(Act::Tree)));
        ui.separator();
        let del = if r.children > 0 { format!("Delete (with {} children)…", r.children) } else { "Delete".to_string() };
        if item(ui, &del, "vm_delete", r.delete.as_deref()) {
            a = Some(Act::Delete);
        }
        if item(ui, "Flip", "vm_flip", r.flip.as_deref()) {
            a = Some(Act::Flip);
        }
        if item(ui, if r.disabled { "Enable  (Alt+D)" } else { "Disable  (Alt+D)" }, "vm_disable", None) {
            a = Some(Act::Disable);
        }
    });
    sub(ui, "Axes", "vm_axes", |ui| {
        for (k, (t, p)) in AXES.iter().enumerate() {
            if item(ui, t, p, None) {
                a = Some(Act::Axis(k as u8));
            }
        }
    });
    sub(ui, "Mapping", "vm_mapping", |ui| {
        if item(ui, "Edit UV…", "vm_edit_uv", r.uv.as_deref()) {
            a = Some(Act::Tree(TreeAction::EditUv));
        }
    });
    if item(ui, "Find in views", "vm_find", None) {
        a = Some(Act::FindInViews);
    }
    if item(ui, "Show in tree", "vm_show_tree", None) {
        a = Some(Act::ShowInTree);
    }
    ui.separator();
    let not_linked = (r.linked < 2).then_some("this part does not share its shape with another part (not linked)");
    let sel = if r.linked > 1 { format!("Select all instances ({})", r.linked) } else { "Select all instances".into() };
    if item(ui, &sel, "vm_inst_select", not_linked) {
        a = Some(Act::Inst(0));
    }
    if item(ui, "Make unique", "vm_inst_unique", not_linked) {
        a = Some(Act::Inst(1));
    }
    // mod kit entries only while the Mod kits add-on is on (absent otherwise)
    if let Some(is_mod) = modkits {
        ui.separator();
        let l = crate::theme::menu_head(ui, "Mod kits");
        crate::ui_script::probe("vm_modkits", l.rect);
        if let Some(k) = crate::modkit_ui::tree_menu(ui, &r.name, is_mod) {
            a = Some(Act::Mod(k));
        }
    }
    if let Some(k) = crate::addon_tools::node_menu(ui, addons, "vm") {
        a = Some(Act::Addon(k));
    }
    a
}

const SUB_OPS: [Op; 10] = [Op::Delete, Op::Flip, Op::Detach, Op::FillHole, Op::Weld, Op::Extrude, Op::Duplicate, Op::Split, Op::Collapse, Op::Recalc];

fn sub_menu(ui: &mut egui::Ui, why: &[(Op, Option<String>)], level: &str) -> Option<Act> {
    let mut a = None;
    ui.set_min_width(200.0);
    ui.label(RichText::new(format!("{level} selection")).size(crate::theme::pt(11.0)).strong().color(TEXT_DIM()));
    ui.separator();
    for (op, w) in why {
        if item(ui, op.label(), &format!("vm_sub_{}", op.id()), w.as_deref()) {
            a = Some(Act::Sub(*op));
        }
    }
    ui.separator();
    if item(ui, "Find in views", "vm_find", None) {
        a = Some(Act::FindInViews);
    }
    a
}

pub fn shade_id(s: Shading) -> &'static str {
    match s {
        Shading::Wire => "view.wire",
        Shading::Solid => "view.solid",
        Shading::Textured => "view.textured",
    }
}

fn empty_menu(ui: &mut egui::Ui, paste_why: Option<&str>, shading: Shading, grid: bool, quad: bool) -> Option<Act> {
    let mut a = None;
    ui.set_min_width(200.0);
    if item(ui, &crate::keys::words("Paste  (Ctrl+V)"), "vm_paste", paste_why) {
        a = Some(Act::Paste);
    }
    sub(ui, "Add primitive here", "vm_add", |ui| {
        for k in PrimKind::ALL {
            if item(ui, k.label(), &format!("vm_add_{}", k.id()), None) {
                a = Some(Act::Add(k));
            }
        }
    });
    if item(ui, "Add dummy here…", "vm_add_dummy", None) {
        a = Some(Act::Dummy);
    }
    if item(ui, "Fit  (Home)", "vm_fit", None) {
        a = Some(Act::Fit);
    }
    ui.separator();
    crate::theme::menu_head(ui, "View");
    for (s, label) in [(Shading::Wire, "Wireframe"), (Shading::Solid, "Solid"), (Shading::Textured, "Textured")] {
        let r = crate::menu::radio(ui, shade_id(s), shading == s, RichText::new(label).size(crate::theme::pt(12.0)));
        crate::ui_script::probe(&format!("vm_shading_{}", s.key()), r.rect);
        if r.clicked() {
            a = Some(Act::Shading(s));
            ui.close();
        }
    }
    let mut g = grid;
    let r = crate::menu::check(ui, "view.grid", &mut g, RichText::new("Grid").size(crate::theme::pt(12.0)));
    crate::ui_script::probe("vm_grid", r.rect);
    if r.clicked() {
        a = Some(Act::Grid);
        ui.close();
    }
    if item(ui, if quad { "Maximise this view  (Alt+W)" } else { "Four views  (Alt+W)" }, "vm_quad", None) {
        a = Some(Act::Quad);
    }
    a
}

/// Every frame (viewport): the popup of the menu opened by `on_right_click`.
pub fn show(st: &mut State, ui: &mut egui::Ui) {
    // in the window it was opened in
    if st.vmenu.request.or(st.vmenu.cur).is_some_and(|o| (o.pane == crate::view_window::WINDOW) != st.views.own.drawing) {
        return;
    }
    let req = st.vmenu.request.take();
    if req.is_some() {
        st.vmenu.cur = req;
    }
    let Some(cur) = st.vmenu.cur else { return };
    let id = Id::unique("upfit_view_menu");
    let cmd = req.is_some().then_some(egui::SetOpenCommand::Bool(true));
    // what the body needs, gathered before the popup borrows nothing from `st`
    let body = match cur.kind {
        Kind::Object(n) => {
            let r = reasons(st, n);
            let mk = crate::modkit_ui::on(st).then(|| st.modkit.in_mod.contains(&n));
            Body::Object(r, mk, crate::addon_tools::node_commands(st, n))
        }
        Kind::Sub => {
            let why: Vec<(Op, Option<String>)> = SUB_OPS.iter().map(|&op| (op, crate::modify_panel::selection_reason(st, op))).collect();
            Body::Sub(why, st.selection.mode.label().to_string())
        }
        Kind::Empty => {
            let p = &st.views.panes[cur.pane];
            let paste_why = st.copy.clipboard.is_none().then(|| crate::keys::words("nothing copied yet (Ctrl+C or Edit ▸ Copy on a part first)"));
            Body::Empty(paste_why, p.shading, p.grid, st.views.quad)
        }
    };
    let mut act = None;
    let shown = egui::Popup::new(id, ui.ctx().clone(), egui::PopupAnchor::Position(cur.pos), ui.layer_id())
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .style(egui::containers::menu::menu_style)
        .open_memory(cmd)
        .show(|ui| {
            act = match &body {
                Body::Object(r, mk, cmds) => object_menu(ui, r, *mk, cmds),
                Body::Sub(why, level) => sub_menu(ui, why, level),
                Body::Empty(p, s, g, q) => empty_menu(ui, p.as_deref(), *s, *g, *q),
            };
        });
    if let Some(a) = act {
        let node = match cur.kind {
            Kind::Object(n) => Some(n),
            _ => None,
        };
        apply(st, node, a);
        egui::Popup::close_id(ui.ctx(), id);
        st.vmenu.cur = None;
    } else if shown.is_none() {
        st.vmenu.cur = None;
    }
}

enum Body {
    Object(Reasons, Option<bool>, Vec<crate::addon_tools::MenuCmd>),
    Sub(Vec<(Op, Option<String>)>, String),
    Empty(Option<String>, Shading, bool, bool),
}

fn delete_question(names: &[String], kids: usize) -> String {
    let under = if kids == 1 { "the part".to_string() } else { format!("the {kids} parts") };
    match names {
        [one] => format!("Delete {one} and {under} under it?"),
        many => format!("Delete {} parts and {under} under them?", many.len()),
    }
}

/// "Delete X and the N parts under it?" confirmation (a modal, so nothing else happens meanwhile).
pub fn windows(st: &mut State, ctx: &egui::Context) {
    let Some((nodes, kids)) = st.vmenu.confirm.clone() else { return };
    let names: Vec<String> = doc(st).map(|d| nodes.iter().filter_map(|&n| d.nodes.get(n).map(|x| x.name.clone())).collect()).unwrap_or_default();
    let (mut yes, mut no) = (false, false);
    egui::Modal::new(Id::unique("upfit_delete_confirm")).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
        ui.set_width(440.0);
        let q = delete_question(&names, kids);
        crate::ui_script::shown("delete question", &q);
        ui.label(RichText::new(q).size(crate::theme::pt(15.0)).strong().color(crate::theme::STRONG()));
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(crate::keys::words(format!("{}Ctrl+Z brings them back.", if names.len() > 1 { format!("Selected: {}. ", names.join(", ")) } else { String::new() }))).size(crate::theme::pt(12.0))).wrap());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let b = ui.add(egui::Button::new(RichText::new(format!("Delete {} parts", kids + names.len())).color(crate::theme::STRONG())).fill(crate::theme::fit(Color32::from_rgb(0xC6, 0x3B, 0x3B))).min_size(egui::vec2(200.0, 26.0)));
            crate::ui_script::probe("vm_delete_yes", b.rect);
            yes = b.clicked();
            let b = ui.add(egui::Button::new("Cancel").min_size(egui::vec2(120.0, 26.0)));
            crate::ui_script::probe("vm_delete_no", b.rect);
            no = b.clicked();
        });
    });
    if yes {
        st.vmenu.confirm = None;
        do_delete(st, &nodes);
    } else if no || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        st.vmenu.confirm = None;
        st.status = "Delete cancelled (nothing changed)".into();
    }
}

/// Scene tree right-click entries shared with the view menu, flat (section labels instead of
/// submenus, so the long-standing tree probes stay clickable), same wording and order.
pub enum TreeItem {
    Copy(TreeAction),
    Disable(crate::disable::MenuAction),
    View(Act),
}

pub fn tree_menu(ui: &mut egui::Ui, name: &str, refuse: &(Option<String>, Option<String>), r: Option<&Reasons>, own_dis: bool) -> Option<TreeItem> {
    let mut a = None;
    ui.set_max_width(260.0);
    let why = |ui: &mut egui::Ui, w: &str| {
        ui.add(egui::Label::new(RichText::new(w).size(crate::theme::pt(10.5)).color(crate::theme::fit(Color32::from_rgb(0xFF, 0x8B, 0x8B)))).wrap_mode(egui::TextWrapMode::Wrap).halign(egui::Align::Min));
    };
    let head = |ui: &mut egui::Ui, t: &str| {
        ui.label(RichText::new(t).size(crate::theme::pt(9.5)).color(TEXT_FAINT()));
    };
    let plain = |ui: &mut egui::Ui, txt: &str, probe: &str, w: Option<&str>| -> bool {
        let r = crate::menu::add(ui, w.is_none(), &command_of(probe), RichText::new(txt).size(crate::theme::pt(11.5)), |b| b);
        crate::ui_script::probe(probe, r.rect);
        let r = match w {
            Some(w) => r.on_disabled_hover_text(format!("Not available: {w}")),
            None => r,
        };
        r.clicked()
    };
    ui.label(RichText::new(name).size(crate::theme::pt(11.0)).strong());
    ui.separator();
    head(ui, "Convert to");
    let rr = crate::menu::add(ui, refuse.0.is_none(), "object.to_dummy", RichText::new("Convert to Dummy").size(crate::theme::pt(11.5)), |b| b);
    crate::ui_script::probe("tree_to_dummy", rr.rect);
    if let Some(w) = &refuse.0 {
        why(ui, w);
    }
    if rr.clicked() {
        a = Some(TreeItem::Copy(TreeAction::Dummy));
    }
    let rr = crate::menu::add(ui, refuse.1.is_none(), "object.to_compound", RichText::new("Convert to Compound").size(crate::theme::pt(11.5)), |b| b);
    crate::ui_script::probe("tree_to_compound", rr.rect);
    if let Some(w) = &refuse.1 {
        why(ui, w);
    }
    if rr.clicked() {
        a = Some(TreeItem::Copy(TreeAction::Compound));
    }
    head(ui, "Edit");
    if plain(ui, "Copy", "tree_copy", None) {
        a = Some(TreeItem::Copy(TreeAction::Copy { children: false }));
    }
    if plain(ui, "Copy with children", "tree_copy_children", None) {
        a = Some(TreeItem::Copy(TreeAction::Copy { children: true }));
    }
    for (k, ax) in crate::axes::letters() {
        if plain(ui, &format!("Mirrored copy across {ax}"), &format!("tree_mirror_{}", ax.to_ascii_lowercase()), None) {
            a = Some(TreeItem::Copy(TreeAction::Mirrored { axis: k }));
        }
    }
    let kids = r.map(|r| r.children).unwrap_or(0);
    let m = crate::menu::sub(ui, "object.mirror", RichText::new("Mirror object in place").size(crate::theme::pt(11.5)), |ui| mirror_items(ui, kids, "tree"));
    crate::ui_script::probe("tree_mirror_object", m.response.rect);
    if let Some(x) = m.inner.flatten() {
        a = Some(TreeItem::Copy(x));
    }
    let del = if kids > 0 { format!("Delete (with {kids} children)…") } else { "Delete".to_string() };
    if plain(ui, &del, "tree_delete", r.and_then(|r| r.delete.as_deref())) {
        a = Some(TreeItem::View(Act::Delete));
    }
    if plain(ui, "Flip", "tree_flip", r.and_then(|r| r.flip.as_deref())) {
        a = Some(TreeItem::View(Act::Flip));
    }
    if let Some(d) = crate::disable::tree_menu(ui, own_dis) {
        a = Some(TreeItem::Disable(d));
    }
    head(ui, "Axes");
    for (k, (t, p)) in AXES.iter().enumerate() {
        if plain(ui, t, &p.replace("vm_", "tree_"), None) {
            a = Some(TreeItem::View(Act::Axis(k as u8)));
        }
    }
    head(ui, "Mapping");
    // ZModeler's Edit UV is also in the right-click menu
    if plain(ui, "Edit UV…", "tree_edit_uv", r.and_then(|r| r.uv.as_deref())) {
        a = Some(TreeItem::Copy(TreeAction::EditUv));
    }
    ui.separator();
    if plain(ui, "Find in views", "tree_find", None) {
        a = Some(TreeItem::View(Act::FindInViews));
    }
    if plain(ui, "Number sirens…", "tree_number_sirens", None) {
        a = Some(TreeItem::Copy(TreeAction::NumberSirens));
    }
    if a.is_some() {
        ui.close();
    }
    a
}

/// Reasons for the scene tree's menu node (same cache as the view menu).
pub fn tree_reasons(st: &mut State, node: NodeId) -> Reasons {
    reasons(st, node)
}

/// `vmdump` line: menu state, selection, undo, scene counts, camera.
pub fn dump(st: &State) -> String {
    let d = doc(st);
    let names: Vec<String> = targets(st).iter().filter_map(|&n| d.and_then(|d| d.nodes.get(n)).map(|x| x.name.clone())).take(6).collect();
    format!(
        "vmdump: open {} kind {:?} pane {:?} opened {} | confirm {:?} | sel {} {:?} level {} | undo {} ({}) redo {} | nodes {} meshes {} | cam target ({:.3}, {:.3}, {:.3}) dist {:.3} | armed {:?} pick {} | busy {} | view {} shading {} grid {} detail-maps {} | disabled {} | last {:?}",
        st.vmenu.cur.is_some(),
        st.vmenu.cur.map(|c| c.kind),
        st.vmenu.cur.map(|c| c.pane),
        st.vmenu.opened,
        st.vmenu.confirm.as_ref().map(|c| c.1),
        targets(st).len(),
        names,
        st.selection.mode.label(),
        st.history.undo_depth(),
        st.history.undo_label().unwrap_or_default(),
        st.history.redo_depth(),
        d.map(|d| d.nodes.len()).unwrap_or(0),
        d.map(|d| d.meshes.len()).unwrap_or(0),
        st.cam.target.x,
        st.cam.target.y,
        st.cam.target.z,
        st.cam.dist,
        st.selmode.armed,
        st.modify.pick.is_some() || st.axis.copy_pick || st.pivot.placing,
        crate::modify_panel::busy(st),
        if st.views.quad { "four" } else { "one" },
        st.views.panes[st.views.active].shading.key(),
        st.views.panes[st.views.active].grid,
        st.detail_maps,
        d.map(|d| upfit_scene::disabled::disabled_nodes(d).len()).unwrap_or(0),
        st.vmenu.last
    )
}
