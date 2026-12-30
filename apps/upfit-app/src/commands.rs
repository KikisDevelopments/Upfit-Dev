//! Run an action of the registry (`keys::ACTIONS`) by id: ribbon and shelf buttons,
//! the command search, and the keys that no older handler looks after.

use eframe::egui;

use crate::app::{State, Tab};
use crate::keys::{self, Ctx};
use crate::mesh_gizmo::GMode;
use crate::modal::Kind;
use crate::modify_panel::Op;
use crate::selected_mode::Tool;
use crate::selection::SelectMode;
use crate::selection_ui::SelOp;
use crate::views::{self, Shading, ViewKind};

/// Actions whose key is handled where it always was (views, selection, gizmo, ... keyboard
/// functions). [`run`] hands them over through `keys::inject`.
const HANDLED: &[&str] = &[
    "file.open", "file.save", "edit.undo", "edit.redo", "edit.copy", "edit.paste", "edit.duplicate_object", "edit.delete", "edit.disable",
    "view.frame_sel", "view.frame_all", "view.frame_sel_views", "view.frame_all_views", "view.isolate", "view.hide", "view.unhide",
    "view.front", "view.back", "view.left", "view.right", "view.top", "view.bottom", "view.user", "view.persp", "view.uv", "view.persp_toggle",
    "view.maximise", "view.wire", "view.solid", "view.textured", "view.grid", "view.next", "view.prev",
    "level.object", "level.vertex", "level.edge", "level.polygon", "level.element",
    "select.all", "select.invert", "select.grow", "select.shrink", "select.connected", "select.isolate", "select.box", "select.circle", "select.lasso", "select.brush_up", "select.brush_down",
    "mode.selected", "tool.select", "axis.x", "axis.y", "axis.z", "axis.only_x", "axis.only_y", "axis.only_z", "axis.planes", "tool.soft", "mesh.break",
];

fn op(id: &str) -> Option<Op> {
    Some(match id {
        "mesh.extrude" => Op::Extrude,
        "mesh.detach" => Op::Detach,
        "mesh.attach" => Op::Attach,
        "mesh.duplicate" => Op::Duplicate,
        "mesh.weld" => Op::Weld,
        "mesh.target_weld" => Op::TargetWeld,
        "mesh.split" => Op::Split,
        "mesh.collapse" => Op::Collapse,
        "mesh.connect" => Op::Connect,
        "mesh.fill" => Op::FillHole,
        "mesh.bridge" => Op::Bridge,
        "mesh.mirror" => Op::Mirror,
        "mesh.flip" => Op::Flip,
        "mesh.recalc" => Op::Recalc,
        "mesh.hard" => Op::Hard,
        "mesh.soft" => Op::Soft,
        "mesh.break" => Op::Break,
        _ => return None,
    })
}

fn prim(id: &str) -> Option<crate::create_ui::Tool> {
    use crate::create_ui::{PrimKind as P, Tool as T};
    use upfit_mesh::create::PolyMode as M;
    Some(match id {
        "create.box" => T::Prim(P::Box),
        "create.cylinder" => T::Prim(P::Cylinder),
        "create.cone" => T::Prim(P::Cone),
        "create.sphere" => T::Prim(P::Sphere),
        "create.capsule" => T::Prim(P::Capsule),
        "create.plane" => T::Prim(P::Plane),
        "create.poly_single" => T::Polygon(M::Single),
        "create.poly_strip" => T::Polygon(M::Strip),
        "create.poly_fan" => T::Polygon(M::Fan),
        "create.dummy" => T::Dummy,
        _ => return None,
    })
}

fn panel(id: &str) -> Option<Tab> {
    Some(match id {
        "panel.materials" => Tab::Materials,
        "panel.properties" => Tab::Properties,
        "panel.rig" => Tab::Rig,
        "panel.collision" => Tab::Collision,
        "panel.vpaint" => Tab::VertexPaint,
        "panel.lods" => Tab::Lods,
        "panel.library" => Tab::Library,
        "panel.sirens" => Tab::SirenGrid,
        "panel.preflight" => Tab::Preflight,
        "panel.modify" => Tab::Modify,
        "panel.notes" => Tab::Notes,
        "panel.lighting" => Tab::Lighting,
        "panel.meta" => Tab::Meta,
        "panel.health" => Tab::Health,
        "panel.addons" => Tab::Addons,
        "file.export" => Tab::Export,
        _ => return None,
    })
}

/// The state of a toggle / tool action, for button highlights.
pub fn is_on(st: &State, id: &str) -> bool {
    let tr = st.selmode.tool == Tool::Transform;
    let lvl = |m| st.selection.mode == m;
    let sh = |s| st.views.panes[st.views.active].shading == s;
    match id {
        "tool.select" => !tr,
        "tool.move" => tr && st.gizmo.mode == GMode::Move,
        "tool.rotate" => tr && st.gizmo.mode == GMode::Rotate,
        "tool.scale" => tr && st.gizmo.mode == GMode::Scale,
        "tool.soft" => st.gizmo.soft,
        "mode.selected" => st.selmode.on,
        "level.object" => lvl(SelectMode::Object),
        "level.vertex" => lvl(SelectMode::Vertex),
        "level.edge" => lvl(SelectMode::Edge),
        "level.polygon" => lvl(SelectMode::Polygon),
        "level.element" => lvl(SelectMode::Element),
        "level.toggle_edit" => st.selection.mode.is_sub(),
        "view.isolate" => st.isolate,
        "view.grid" => st.views.panes[st.views.active].grid,
        "view.wire" => sh(Shading::Wire),
        "view.solid" => sh(Shading::Solid),
        "view.textured" => sh(Shading::Textured),
        "view.quad" => st.views.quad,
        crate::view_window::COMMAND => st.views.own_window(),
        "view.maximise_area" => st.ws.max_area,
        "display.bones" => st.show_bones,
        "display.collision" => st.col.show,
        "lights.preview" => st.lighting.preview,
        "panel.shelf" => st.ws.layout.shelf,
        "panel.sidebar" => st.ws.layout.sidebar,
        "display.scene_layers" => st.ws.layout.scene_layers,
        "select.box" => st.lasso.shape == crate::lasso::Shape::Rect,
        "select.circle" => st.lasso.shape == crate::lasso::Shape::Circle,
        "select.lasso" => st.lasso.shape == crate::lasso::Shape::Lasso,
        _ => {
            if let Some(o) = op(id) {
                return st.selmode.armed == Some(o);
            }
            prim(id).is_some_and(|t| st.create.tool == Some(t))
        }
    }
}

/// Why an action cannot run now (greyed button + tooltip).
pub fn blocked(st: &mut State, id: &str) -> Option<String> {
    let has_doc = st.scene.as_ref().is_some_and(|s| s.doc.is_some());
    if matches!(id, "file.compare" | "file.merge" | "door.wizard" | "livery.template") && !has_doc {
        return Some("open a model first".into());
    }
    if id.starts_with("panel.") || id.starts_with("file.") || id.starts_with("app.") {
        return None;
    }
    // other people's files need no open model
    match id {
        "tools.verify_files" => return None,
        "tools.verify_export" => return st.export.report.is_none().then(|| "build the package first (Export tab)".into()),
        _ => {}
    }
    if !has_doc {
        return Some("open a model first".into());
    }
    if let Some(o) = op(id) {
        if o == Op::Flip && !st.selection.mode.is_sub() {
            return None;
        }
        if o == Op::Mirror && !st.selection.mode.is_sub() {
            return crate::copy_ui::target(st).is_none().then(|| "select an object first".into());
        }
        return crate::modify_panel::disabled_reason(st, o);
    }
    let node = matches!(id, "object.copy" | "object.mirror_copy" | "object.mirror" | "object.to_dummy" | "object.to_compound" | "axes.centre" | "axes.reset_world" | "axes.reset_parent" | "axes.copy" | "axes.pivot" | "uv.edit");
    if node && crate::copy_ui::target(st).is_none() && st.selected.is_none() {
        return Some("select an object first".into());
    }
    match keys::action(id).map(|a| a.ctx) {
        Some(Ctx::Sub) if !st.selection.mode.is_sub() && !matches!(id, "tool.move" | "tool.rotate" | "tool.scale") => Some("switch to the vertex, edge or polygon level first".into()),
        _ => None,
    }
}

fn camera(st: &mut State, f: impl FnOnce(&mut crate::camera::Camera)) {
    f(&mut st.cam);
    let i = st.views.active;
    st.views.panes[i].dirty = true;
}

fn step_orbit(st: &mut State, dx: f32, dy: f32) {
    let i = st.views.active;
    if st.cam.basis.is_some() {
        views::leave_fixed(st, i);
    }
    // Camera::orbit turns 0.008 rad per point
    let k = 15f32.to_radians() / 0.008;
    camera(st, |c| c.orbit(dx * k, dy * k));
}

fn cycle_axis(st: &mut State, dir: i32) {
    // the order of ZModeler's axis buttons: X, Y, Z, then the planes, then all three
    const ORDER: [[bool; 3]; 7] = [[true, true, true], [true, false, false], [false, true, false], [false, false, true], [true, true, false], [false, true, true], [true, false, true]];
    let at = ORDER.iter().position(|o| *o == st.gizmo.lock).unwrap_or(0) as i32;
    st.gizmo.lock = ORDER[(at + dir).rem_euclid(ORDER.len() as i32) as usize];
    let names: String = (0..3).filter(|&k| st.gizmo.lock[k]).map(|k| ["X", "Y", "Z"][k]).collect();
    st.status = format!("Edit axis: {names}");
    st.viewport_dirty = true;
}

/// Run an action by id.
pub fn run(st: &mut State, id: &'static str) {
    let i = st.views.active;
    if let Some(t) = panel(id) {
        st.props_tab_request = Some(t);
        return;
    }
    if let Some(t) = prim(id) {
        let same = st.create.tool == Some(t);
        crate::create_ui::arm(st, if same { None } else { Some(t) });
        return;
    }
    if HANDLED.contains(&id) {
        keys::inject(id);
        if let Some(c) = st.modify_ctx() {
            c.request_repaint();
        }
        return;
    }
    if let Some(o) = op(id) {
        if o == Op::Flip && !st.selection.mode.is_sub() {
            let t = crate::view_menu::targets(st);
            crate::view_menu::flip_parts(st, &t, false);
        } else if let (Op::Mirror, false, Some(n)) = (o, st.selection.mode.is_sub(), crate::copy_ui::target(st)) {
            // at Object level Mirror means the object, as in ZModeler
            crate::copy_ui::mirror_in_place(st, n);
        } else {
            crate::modify_panel::run(st, o);
        }
        return;
    }
    let node = crate::copy_ui::target(st).or(st.selected);
    match id {
        "file.import" => st.ws.request = Some("file.import"),
        "file.merge" => st.ws.request = Some("file.merge"),
        "app.search" => st.ws.search.open(""),
        "panel.left_off" => crate::notes_ui::show_card(st),
        "file.batch" => crate::batch_dialog::open(st),
        "file.compare" => crate::compare_ui::open(st),
        "door.wizard" => crate::door_ui::open(st),
        "livery.template" => crate::template_ui::open(st),
        "siren.dvi" => crate::light_tools::dvi_picked(st),
        "light.brightness" => st.props_tab_request = Some(crate::app::Tab::Lighting),
        "siren.colours" | "siren.rotators" => {
            st.lighting.sub = crate::lighting_panel::Sub::Sirens;
            st.props_tab_request = Some(crate::app::Tab::Lighting);
        }
        "object.mirror" => match node {
            Some(n) => {
                crate::copy_ui::mirror_in_place(st, n);
            }
            None => st.status = "Mirror object: select an object first".into(),
        },
        "siren.bpm" => crate::siren_speed::open(st),
        x if x.starts_with("lights.") => crate::lighting_panel::command(st, x),
        "tools.verify_files" => crate::verify_ui::open(st),
        "tools.verify_export" => crate::verify_ui::open_export(st),
        "app.start_screen" => {
            if let Some(c) = st.modify_ctx() {
                crate::launcher::show(st, &c);
            }
        }
        "app.about" => crate::about::open(st),
        // the same as File > Exit
        "app.exit" => {
            if let Some(c) = st.modify_ctx() {
                c.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        "create.menu" => st.ws.search.open("Create"),
        "edit.delete_object" => {
            let t = crate::view_menu::targets(st);
            if t.is_empty() {
                st.status = "Delete: select an object first".into();
            } else {
                crate::view_menu::request_delete(st, t);
            }
        }
        "view.ref_image" => st.refimg.window = !st.refimg.window,
        "view.quad" => views::toggle_maximise(st, i),
        "view.walk" => crate::walk_ui::start(st),
        "view.split_right" => views::split_pane(st, i, true),
        "view.split_below" => views::split_pane(st, i, false),
        "view.close" => views::close_pane(st, i),
        "panel.material_browser" => st.ws.browsers.materials = !st.ws.browsers.materials,
        "panel.texture_browser" => st.ws.browsers.textures = !st.ws.browsers.textures,
        "view.float" => views::float_view(st, i),
        crate::view_window::COMMAND => crate::view_window::toggle(st),
        "view.top_cross" => views::split_top(st, views::TopSplit::Cross),
        "view.top_horizontal" => views::split_top(st, views::TopSplit::Horizontal),
        "view.top_vertical" => views::split_top(st, views::TopSplit::Vertical),
        "view.maximise_area" => st.ws.max_area = !st.ws.max_area,
        "view.wire_toggle" => {
            let s = if st.views.panes[i].shading == Shading::Wire { Shading::Textured } else { Shading::Wire };
            views::set_shading(st, i, s);
        }
        "view.textures_toggle" => {
            let s = if st.views.panes[i].shading == Shading::Textured { Shading::Solid } else { Shading::Textured };
            views::set_shading(st, i, s);
        }
        "view.zoom_in" => camera(st, |c| c.zoom(120.0)),
        "view.zoom_out" => camera(st, |c| c.zoom(-120.0)),
        "view.pan_left" | "view.pan_right" | "view.pan_up" | "view.pan_down" => {
            let h = st.viewport_rect.height();
            let (dx, dy) = match id {
                "view.pan_left" => (1.0, 0.0),
                "view.pan_right" => (-1.0, 0.0),
                "view.pan_up" => (0.0, 1.0),
                _ => (0.0, -1.0),
            };
            camera(st, |c| c.pan(dx * h * 0.08, dy * h * 0.08, h));
        }
        "view.orbit_left" => step_orbit(st, 1.0, 0.0),
        "view.orbit_right" => step_orbit(st, -1.0, 0.0),
        "view.orbit_up" => step_orbit(st, 0.0, 1.0),
        "view.orbit_down" => step_orbit(st, 0.0, -1.0),
        "view.opposite" => {
            use ViewKind::*;
            let to = match st.views.panes[i].kind {
                Front => Some(Back),
                Back => Some(Front),
                Left => Some(Right),
                Right => Some(Left),
                Top => Some(Bottom),
                Bottom => Some(Top),
                _ => None,
            };
            match to {
                Some(k) => views::set_view(st, i, k),
                None => camera(st, |c| c.yaw += std::f32::consts::PI),
            }
        }
        "view.reset_camera" => {
            let d = crate::camera::Camera::default();
            camera(st, |c| {
                c.yaw = d.yaw;
                c.pitch = d.pitch;
                c.fov_y = d.fov_y;
            });
            st.frame_all_pending = true;
        }
        "panel.shelf" => st.ws.layout.shelf = !st.ws.layout.shelf,
        "panel.sidebar" => st.ws.layout.sidebar = !st.ws.layout.sidebar,
        "display.scene_layers" => crate::tree::show_layers(st, !st.ws.layout.scene_layers),
        "level.toggle_edit" => {
            let m = if st.selection.mode.is_sub() {
                st.ws.edit_level = st.selection.mode;
                SelectMode::Object
            } else {
                st.ws.edit_level
            };
            crate::selection_ui::set_mode(st, m);
        }
        "level.temp_object" => {
            let m = if st.selection.mode.is_sub() {
                st.ws.temp_level = Some(st.selection.mode);
                SelectMode::Object
            } else {
                st.ws.temp_level.take().unwrap_or(SelectMode::Object)
            };
            crate::selection_ui::set_mode(st, m);
        }
        "select.none" => {
            st.sel_op(SelOp::None);
            if !st.selection.mode.is_sub() {
                st.select(None, false);
            }
        }
        "select.loop" => crate::subsel::edge_loop(st),
        "tool.move" | "tool.rotate" | "tool.scale" => {
            st.gizmo.mode = match id {
                "tool.move" => GMode::Move,
                "tool.rotate" => GMode::Rotate,
                _ => GMode::Scale,
            };
            st.selmode.tool = Tool::Transform;
            st.status = format!("{} tool: drag in a view", st.gizmo.mode.label());
            st.viewport_dirty = true;
        }
        "transform.move" => {
            crate::modal::start(st, Kind::Move, None, false, None);
        }
        "transform.rotate" => {
            crate::modal::start(st, Kind::Rotate, None, false, None);
        }
        "transform.scale" => {
            crate::modal::start(st, Kind::Scale, None, false, None);
        }
        "transform.extrude" => {
            crate::modal::start(st, Kind::Extrude, None, false, None);
        }
        "transform.duplicate" => {
            if st.selection.mode.is_sub() {
                crate::modal::queue(st, Kind::Move);
                crate::modify_panel::run_selection(st, Op::Duplicate);
            } else if let Some(n) = node {
                let wc = st.copy.with_children;
                let was = std::mem::take(&mut st.copy.interaction_move);
                if crate::copy_ui::copy(st, n, false, wc) {
                    crate::modal::start(st, Kind::Move, None, false, None);
                }
                st.copy.interaction_move = was;
            } else {
                st.status = "Duplicate: select an object first".into();
            }
        }
        "axis.next" => cycle_axis(st, 1),
        "axis.prev" => cycle_axis(st, -1),
        "pivot.to_cursor" => {
            let p = st.modify_ctx().and_then(|c| crate::view_window::pointer(st, &c));
            match p.filter(|p| st.viewport_rect.contains(*p)) {
                Some(p) => {
                    st.pivot.shown = true;
                    crate::pivot_helper::place_click(st, p);
                }
                None => st.status = "Pivot helper: point at a view first".into(),
            }
        }
        "uv.edit" => crate::uv_editor::open_for(st, node, None),
        "display.enable_all" => crate::disable::enable_all(st),
        "display.bones" => {
            st.show_bones = !st.show_bones;
            st.viewport_dirty = true;
        }
        "display.collision" => {
            let on = !st.col.show;
            crate::collision_panel::set_show(st, on);
        }
        "axes.centre" => {
            crate::local_axis::centre_to_object(st);
        }
        "axes.reset_world" => {
            crate::local_axis::reset_world(st);
        }
        "axes.reset_parent" => {
            crate::local_axis::reset_parent(st);
        }
        "axes.pivot" => {
            crate::local_axis::to_pivot_helper(st);
        }
        "axes.copy" => crate::local_axis::arm_copy(st),
        "object.copy" | "object.mirror_copy" | "object.to_dummy" | "object.to_compound" => match node {
            Some(n) => {
                let wc = st.copy.with_children;
                match id {
                    "object.copy" => crate::copy_ui::copy(st, n, false, wc),
                    "object.mirror_copy" => crate::copy_ui::copy(st, n, true, wc),
                    "object.to_dummy" => crate::copy_ui::convert_dummy(st, n),
                    _ => crate::copy_ui::convert_compound(st, n),
                };
            }
            None => st.status = "Select an object first".into(),
        },
        _ => {}
    }
}

/// Keys of the actions no older handler looks after. Runs before the views' keyboard.
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() || !ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))) {
        return;
    }
    let sub = st.selection.mode.is_sub();
    for x in keys::ACTIONS {
        let here = match x.ctx {
            Ctx::Global => true,
            Ctx::View => st.scene.is_some(),
            Ctx::Object => st.scene.is_some() && !sub,
            Ctx::Sub => st.scene.is_some() && (sub || (x.id.starts_with("tool.") && st.ws.layout.object_tools)),
            _ => false,
        };
        // the sub-object levels' Move / Rotate / Scale keys stay with the gizmo
        let gizmo = sub && matches!(x.id, "tool.move" | "tool.rotate" | "tool.scale");
        if here && !gizmo && !HANDLED.contains(&x.id) && keys::take_ctx(ctx, x.id) {
            run(st, x.id);
            return;
        }
    }
    // Blender's S / E on a whole object: Upfit cannot, so say why instead of doing nothing
    if !sub && st.scene.is_some() {
        if let Some(id) = ["transform.scale", "transform.extrude"].into_iter().find(|id| keys::take_ctx(ctx, id)) {
            run(st, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handled_and_shelf_ids_exist() {
        for id in HANDLED {
            assert!(keys::action(id).is_some(), "{id}");
        }
        for id in crate::workspace_ui::button_ids().into_iter().chain(crate::workspace_ui::menu_ids()) {
            assert!(keys::action(id).is_some(), "{id}");
        }
    }
}
