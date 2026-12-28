//! ZModeler's Create tab in the Modify panel (CREATE group above CREATE ▸ COPY) and
//! the tree's right-click "Add".
//!
//! * PRIMITIVES (box, cylinder, cone, sphere, capsule, plane) are made by click-drag in any 3D
//!   view, ZModeler-style: the drag draws the base in the view's plane (ortho: the screen plane,
//!   perspective: the ground plane at the car's floor), release, then moving the pointer sets the
//!   height along the third axis and a click (or Enter) finishes it. Sphere and plane finish on
//!   release. A wire preview follows the pointer in every view. Esc cancels.
//! * The new node is selected (Object level, so the gizmo can move it at once) and its numbers
//!   stay editable in the options box until the next action: a change replaces the primitive
//!   (undo + add again, still one undo step).
//! * "Add at origin with these numbers" skips the drag.
//! * POLYGON (Single / Fan / Strip, ZModeler's Create ▸ Polygon): click existing vertices of the
//!   selected object (snapped, highlighted) or empty space (a point on the working plane through
//!   the object's centre); Enter / right-click finishes, Backspace removes the last point, Esc
//!   cancels. The faces being built are previewed.
//!
//! The meshes come from the core (`upfit_mesh::create`): the app only turns pointer
//! input into numbers.

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke, Vec2};
use glam::{Mat4, Quat, Vec3};
use upfit_mesh::create::{PolyMode, PolyPoint, PolygonOptions, PrimitiveMaterial, PrimitiveOptions, PrimitiveShape};

use crate::app::State;
use crate::selection::{NodeId, SelectMode};
use crate::theme::{TEXT, TEXT_DIM};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimKind {
    Box,
    Cylinder,
    Cone,
    Sphere,
    Capsule,
    Plane,
}

impl PrimKind {
    pub const ALL: [PrimKind; 6] = [PrimKind::Box, PrimKind::Cylinder, PrimKind::Cone, PrimKind::Sphere, PrimKind::Capsule, PrimKind::Plane];
    pub fn label(self) -> &'static str {
        match self {
            PrimKind::Box => "Box",
            PrimKind::Cylinder => "Cylinder",
            PrimKind::Cone => "Cone",
            PrimKind::Sphere => "Sphere",
            PrimKind::Capsule => "Capsule",
            PrimKind::Plane => "Plane",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            PrimKind::Box => "box",
            PrimKind::Cylinder => "cylinder",
            PrimKind::Cone => "cone",
            PrimKind::Sphere => "sphere",
            PrimKind::Capsule => "capsule",
            PrimKind::Plane => "plane",
        }
    }
    /// The drag needs a second step for the height.
    fn has_height(self) -> bool {
        !matches!(self, PrimKind::Sphere | PrimKind::Plane)
    }
    /// Base drawn from its centre (round shapes) or corner to corner (box, plane).
    fn from_centre(self) -> bool {
        !matches!(self, PrimKind::Box | PrimKind::Plane)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Prim(PrimKind),
    Polygon(PolyMode),
    /// an empty helper node (`dummy_ui`)
    Dummy,
}

/// The numbers of the shape being made / last made (display units: metres).
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub kind: PrimKind,
    /// size along the base's two axes and the height axis
    pub w: f32,
    pub d: f32,
    pub h: f32,
    pub radius_top: f32,
    pub sides: u32,
    pub segments: u32,
    pub caps: bool,
    pub material: Option<usize>,
    /// None = selected node, else the chassis
    pub parent: Option<NodeId>,
    /// where (display world) and along which world axis the height runs (0 X, 1 Y, 2 Z)
    pub centre: Vec3,
    pub axis: usize,
}

impl Default for Params {
    fn default() -> Self {
        Params { kind: PrimKind::Box, w: 0.2, d: 0.2, h: 0.2, radius_top: 0.0, sides: 16, segments: 1, caps: true, material: None, parent: None, centre: Vec3::ZERO, axis: 1 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    Idle,
    /// base drag in pane `pane`: plane = (point, axis index of the normal)
    Base { pane: usize, a: Vec3, b: Vec3, plane_pt: Vec3, axis: usize },
    /// height: pointer y at release, pixels per metre
    Height { pane: usize, a: Vec3, b: Vec3, axis: usize, y0: f32, ppm: f32, h: f32 },
}

#[derive(Clone, Debug)]
pub struct Last {
    pub node: NodeId,
    pub depth: usize,
    pub params: Params,
}

pub struct CreateUi {
    pub tool: Option<Tool>,
    pub stage: Stage,
    pub params: Params,
    pub last: Option<Last>,
    /// polygon tool: (point, display position) and the target node
    pub poly: Vec<(PolyPoint, Vec3)>,
    pub poly_node: Option<NodeId>,
    pub hover_vertex: Option<(u32, Vec3)>,
    pub log: Vec<String>,
    /// height typed during the height step (digits, '.', '-'); Enter applies it
    pub typed: String,
    pub dummy: crate::dummy_ui::DummyUi,
}

impl Default for CreateUi {
    fn default() -> Self {
        CreateUi { tool: None, stage: Stage::Idle, params: Params::default(), last: None, poly: Vec::new(), poly_node: None, hover_vertex: None, log: Vec::new(), typed: String::new(), dummy: Default::default() }
    }
}

/// Smallest base side / height the drag accepts (a sliver of a few millimetres is
/// never what a user meant; ZModeler-style tools fall back to a square base / cube).
pub const MIN_SIDE: f32 = 0.01;

/// Make a base drag sensible. A side shorter than [`MIN_SIDE`] or under 5 % of the
/// other side (a drag that ran almost along one axis) takes the other side's length. Returns
/// the adjusted (w, d) and whether anything changed.
pub fn sane_base(w: f32, d: f32) -> (f32, f32, bool) {
    let big = w.max(d).max(MIN_SIDE);
    let fix = |x: f32| if x < MIN_SIDE || x < big * 0.05 { big } else { x };
    let (w2, d2) = (fix(w), fix(d));
    (w2, d2, w2 != w || d2 != d)
}

/// The height a finished height step uses: the typed value if any, else the moved
/// one; under [`MIN_SIDE`] (a click right after the release) = the base's larger side.
pub fn sane_height(moved: f32, typed: &str, w: f32, d: f32) -> f32 {
    if let Ok(t) = typed.trim().parse::<f32>() {
        if t.abs() >= 0.0005 {
            return t;
        }
    }
    if moved.abs() < MIN_SIDE {
        w.max(d).max(MIN_SIDE)
    } else {
        moved
    }
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

fn mirrored(st: &State) -> bool {
    doc(st).is_some_and(|d| d.space == upfit_scene::Space::ZModeler)
}

/// Display <-> document point (X is mirrored in the viewport for ZModeler space).
fn to_doc(st: &State, p: Vec3) -> Vec3 {
    if mirrored(st) {
        Vec3::new(-p.x, p.y, p.z)
    } else {
        p
    }
}

fn pane_cam(st: &State, i: usize) -> crate::camera::Camera {
    if st.views.loaded == i {
        st.cam
    } else {
        st.views.panes[i].cam
    }
}

fn ray(st: &State, i: usize, p: Pos2) -> (Vec3, Vec3) {
    let r = st.views.panes[i].rect;
    let nx = (p.x - r.left()) / r.width() * 2.0 - 1.0;
    let ny = 1.0 - (p.y - r.top()) / r.height() * 2.0;
    pane_cam(st, i).ray(nx, ny, r.width() / r.height().max(1.0))
}

/// Normal axis of a pane's working plane: the dominant axis of an ortho view's direction,
/// up (Y) in perspective.
fn plane_axis(st: &State, i: usize) -> usize {
    let c = pane_cam(st, i);
    if c.ortho && c.basis.is_some() {
        let f = c.forward().abs();
        if f.x >= f.y && f.x >= f.z {
            0
        } else if f.y >= f.z {
            1
        } else {
            2
        }
    } else {
        1
    }
}

fn hit_plane(o: Vec3, d: Vec3, pt: Vec3, axis: usize) -> Option<Vec3> {
    let dn = d[axis];
    if dn.abs() < 1e-6 {
        return None;
    }
    let t = (pt[axis] - o[axis]) / dn;
    if t < -1e-4 && !(t.is_finite()) {
        return None;
    }
    let mut p = o + d * t;
    p[axis] = pt[axis];
    Some(p)
}

fn other_axes(axis: usize) -> (usize, usize) {
    match axis {
        0 => (2, 1),
        1 => (0, 2),
        _ => (0, 1),
    }
}

/// The base plane point: ortho = through the world origin; perspective = the ground (the
/// scene's lowest point).
fn plane_point(st: &State, axis: usize) -> Vec3 {
    let mut p = Vec3::ZERO;
    if axis == 1 {
        if let Some(s) = st.scene.as_ref() {
            p.y = s.min.y;
        }
    }
    p
}

/// `p` on a grid of `step` along the two axes of the plane whose normal is `axis`.
pub fn snap_to_grid(mut p: Vec3, axis: usize, step: f32) -> Vec3 {
    let (u, v) = other_axes(axis);
    if step > 0.0 {
        for k in [u, v] {
            p[k] = (p[k] / step).round() * step;
        }
    }
    p
}

/// The point (view space) under `pos` in pane `i`, on the plane a primitive drawn there
/// would stand on. Vertex snap takes the vertex under the pointer, Grid snap the grid step.
pub fn place(st: &State, i: usize, pos: Pos2) -> Option<Vec3> {
    if st.gizmo.snap_vertex {
        if let Some(p) = vertex_near(st, i, pos) {
            return Some(p);
        }
    }
    let axis = plane_axis(st, i);
    let (o, d) = ray(st, i, pos);
    let p = hit_plane(o, d, plane_point(st, axis), axis)?;
    Some(if st.gizmo.snap_grid { snap_to_grid(p, axis, st.gizmo.grid) } else { p })
}

/// The visible mesh vertex drawn within 10 px of `pos`; of several, the nearest to the viewer.
fn vertex_near(st: &State, i: usize, pos: Pos2) -> Option<Vec3> {
    let s = st.scene.as_ref()?;
    let (o, d) = ray(st, i, pos);
    let mut best: Option<(f32, Vec3)> = None;
    for dr in s.draws.iter().filter(|x| st.vis.get(x.node).copied().unwrap_or(true)) {
        for &ix in &s.indices[dr.first_index as usize..(dr.first_index + dr.index_count) as usize] {
            let p = Vec3::from(s.vertices[ix as usize].pos);
            let t = (p - o).dot(d);
            if best.is_none_or(|b| t < b.0) && crate::views::project(st, i, p).is_some_and(|q| q.distance(pos) < 10.0) {
                best = Some((t, p));
            }
        }
    }
    best.map(|b| b.1)
}

/// Params from a base drag (display points) + height.
fn params_from(st: &State, a: Vec3, b: Vec3, axis: usize, h: f32) -> Params {
    let mut p = Params { kind: st.create.params.kind, ..st.create.params.clone() };
    let (u, v) = other_axes(axis);
    let k = p.kind;
    let mut c = if k.from_centre() { a } else { (a + b) * 0.5 };
    if k.from_centre() {
        let r = Vec2::new(b[u] - a[u], b[v] - a[v]).length().max(0.001);
        p.w = r * 2.0;
        p.d = r * 2.0;
    } else {
        p.w = (b[u] - a[u]).abs().max(0.001);
        p.d = (b[v] - a[v]).abs().max(0.001);
        // during the height step (and at the end) a sliver base becomes square
        if h != 0.0 || k == PrimKind::Plane {
            let (w, d, _) = sane_base(p.w, p.d);
            p.w = w;
            p.d = d;
        }
    }
    p.h = match k {
        PrimKind::Sphere => p.w,
        PrimKind::Plane => 0.0,
        _ => h.abs().max(0.001),
    };
    // the shape stands on the base plane (grows toward the pointer side)
    if k == PrimKind::Sphere {
        c[axis] += p.w * 0.5 * if axis == 1 { 1.0 } else { 0.0 };
    } else {
        c[axis] += h * 0.5;
    }
    p.centre = c;
    p.axis = axis;
    p
}

/// Core shape from params (core primitives stand along their own Y, centred).
fn shape(p: &Params) -> PrimitiveShape {
    let r = p.w.max(p.d) * 0.5;
    match p.kind {
        // box: base axes (u, v) and height: mapped to the shape's X / Z / Y below
        PrimKind::Box => PrimitiveShape::Box { size: Vec3::new(p.w, p.h, p.d), segments: [p.segments.max(1); 3] },
        PrimKind::Cylinder => PrimitiveShape::Cylinder { radius: r, height: p.h, sides: p.sides.max(3), height_segments: p.segments.max(1), caps: p.caps, centered: true },
        PrimKind::Cone => PrimitiveShape::Cone { radius_bottom: r, radius_top: p.radius_top.max(0.0), height: p.h, sides: p.sides.max(3), height_segments: p.segments.max(1), caps: p.caps, centered: true },
        PrimKind::Sphere => PrimitiveShape::Sphere { radius: r, segments: p.sides.max(4), rings: (p.sides / 2).max(3) },
        PrimKind::Capsule => PrimitiveShape::Capsule { radius: r, height: p.h.max(2.0 * r + 0.001), sides: p.sides.max(4), rings: (p.sides / 4).max(2), height_segments: p.segments.max(1) },
        PrimKind::Plane => PrimitiveShape::Plane { size: [p.w, p.d], segments: [p.segments.max(1); 2], two_sided: !p.caps },
    }
}

/// Rotation taking the shape's (X, Y, Z) to the display axes (u, axis, v).
fn orient(axis: usize) -> Quat {
    match axis {
        0 => Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2), // Y -> X ; X -> -Y... base (Z, Y)
        2 => Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),  // Y -> Z ; Z -> -Y
        _ => Quat::IDENTITY,
    }
}

/// Nodes a new shape can go under: helpers and groups; one "top level" for the scene's layers.
fn parents(d: &upfit_scene::Scene) -> Vec<(NodeId, String)> {
    let top = crate::tree::top_parent(d, None).map(|t| (t, crate::tree::parent_text(d, t)));
    let own = d.nodes.iter().enumerate().filter(|(i, n)| n.mesh.is_none() && !crate::tree::is_frame_doc(d, *i));
    top.into_iter().chain(own.map(|(i, n)| (i, n.name.clone()))).collect()
}

/// Default parent: the selected node, else a node called "chassis", else top level.
fn default_parent(st: &State) -> Option<NodeId> {
    let d = doc(st)?;
    if let Some(n) = st.create.params.parent.filter(|&n| n < d.nodes.len()) {
        return Some(n);
    }
    if let Some(n) = st.selected.filter(|&n| n < d.nodes.len()) {
        // the shape just made is selected: the next one goes beside it, not inside it
        if st.create.last.as_ref().is_some_and(|l| l.node == n) {
            return d.nodes[n].parent;
        }
        return Some(n);
    }
    d.nodes.iter().position(|n| n.name.eq_ignore_ascii_case("chassis")).or_else(|| crate::tree::top_parent(d, None))
}

fn options(st: &State, p: &Params, at_origin: bool) -> PrimitiveOptions {
    let parent = default_parent(st);
    let world_doc = if at_origin {
        None
    } else {
        // display -> document (X mirrored); the rotation is symmetric under the mirror for
        // these shapes (axis-aligned), only the position flips
        Some(Mat4::from_rotation_translation(orient(p.axis), to_doc(st, p.centre)))
    };
    let local = match (world_doc, parent, doc(st)) {
        (Some(w), Some(par), Some(d)) => d.world_transform(par).inverse() * w,
        (Some(w), None, _) => w,
        _ => Mat4::IDENTITY,
    };
    let mut o = PrimitiveOptions::new(shape(p), parent);
    o.transform = local;
    o.material = p.material.map(PrimitiveMaterial::Existing).unwrap_or(PrimitiveMaterial::Default);
    o
}

/// Make the primitive (one undo step), select it.
pub fn create(st: &mut State, p: Params, at_origin: bool) -> bool {
    let Some(d) = doc(st) else {
        st.status = "Create: open a model or project (GLB previews are read-only)".into();
        return false;
    };
    let o = options(st, &p, at_origin);
    let out = match upfit_mesh::create::add_primitive(d, &o) {
        Ok(o) => o,
        Err(e) => {
            st.status = format!("Create {} refused: {e}", p.kind.label());
            st.create.log.push(st.status.clone());
            return false;
        }
    };
    if !st.apply_edit(out.edit, None) {
        return false;
    }
    let node = out.node;
    st.selection.mode = SelectMode::Object;
    st.selection.clear();
    st.selection.nodes = vec![node];
    st.select(Some(node), true);
    st.selection_changed();
    st.recompute_masks();
    st.create.last = Some(Last { node, depth: st.history.undo_depth(), params: p.clone() });
    st.create.params = p.clone();
    let msg = format!(
        "Created {} '{}': {:.3} x {:.3} x {:.3} m, {} triangles, material {} (one undo step; numbers editable in CREATE until the next action)",
        p.kind.label(),
        out.name,
        p.w,
        p.d,
        p.h,
        out.triangles,
        doc(st).and_then(|d| d.materials.get(out.material)).map(|m| m.name.clone()).unwrap_or_default()
    );
    st.create.log.push(msg.clone());
    st.status = msg;
    true
}

/// The options box changed: replace the last primitive (still one undo step) when nothing
/// happened since.
fn recreate(st: &mut State, p: Params) {
    let Some(last) = st.create.last.clone() else {
        st.create.params = p;
        return;
    };
    if st.history.undo_depth() != last.depth || doc(st).is_none_or(|d| last.node >= d.nodes.len()) {
        // another action happened: the box edits the next shape only
        st.create.last = None;
        st.create.params = p;
        return;
    }
    st.undo();
    create(st, p, false);
}

fn cancel(st: &mut State) {
    if st.create.stage != Stage::Idle || !st.create.poly.is_empty() {
        st.status = "Create cancelled".into();
    }
    st.create.stage = Stage::Idle;
    st.create.poly.clear();
    st.create.typed.clear();
}

pub fn arm(st: &mut State, t: Option<Tool>) {
    cancel(st);
    crate::dummy_ui::cancel(st);
    st.create.tool = t;
    if t == Some(Tool::Dummy) {
        st.status = "Dummy: click in a view to place it (Esc ends the tool)".into();
    }
    if let Some(Tool::Prim(k)) = t {
        st.create.params.kind = k;
        st.create.last = None;
        st.status = format!(
            "{}: drag in a view to draw the base{} (Esc cancels)",
            k.label(),
            if k.has_height() { ", release, move to set the height and click" } else { "" }
        );
    }
    if let Some(Tool::Polygon(m)) = t {
        st.create.poly_node = st.selected.filter(|&n| doc(st).is_some_and(|d| d.nodes.get(n).is_some_and(|x| x.mesh.is_some())));
        st.status = match st.create.poly_node {
            Some(_) => format!("Polygon {m:?}: click vertices of the selected object or empty space; Enter / right-click finishes, Backspace removes the last point, Esc cancels"),
            None => "Polygon: select the mesh object to add faces to first".into(),
        };
    }
}

/// Why the polygon tool cannot start.
fn poly_reason(st: &State) -> Option<&'static str> {
    let d = doc(st)?;
    match st.selected {
        Some(n) if d.nodes.get(n).is_some_and(|x| x.mesh.is_some()) => None,
        _ => Some("Select the mesh object (e.g. bonnet_L0) that gets the new faces"),
    }
}

// ------------------------------------------------------------------------------ input

/// Pointer input in the active 3D pane `ip`. Returns true when the create tool used it.
pub fn view_input(st: &mut State, ui: &egui::Ui, resp: &egui::Response, _rect: Rect, ip: usize, drag_ok: bool) -> bool {
    let Some(tool) = st.create.tool else { return false };
    let hover = ui.input(|i| i.pointer.hover_pos());
    match tool {
        Tool::Prim(k) => {
            match st.create.stage.clone() {
                Stage::Idle => {
                    if resp.drag_started_by(egui::PointerButton::Primary) && drag_ok {
                        let p0 = ui.input(|i| i.pointer.press_origin()).unwrap_or_default();
                        let axis = plane_axis(st, ip);
                        let pt = plane_point(st, axis);
                        let (o, d) = ray(st, ip, p0);
                        if let Some(a) = hit_plane(o, d, pt, axis) {
                            st.create.params.kind = k;
                            st.create.stage = Stage::Base { pane: ip, a, b: a, plane_pt: pt, axis };
                        } else {
                            st.status = format!("{}: the view looks along the ground; drag in a view that sees it", k.label());
                        }
                        return true;
                    }
                    resp.dragged()
                }
                Stage::Base { pane, a, plane_pt, axis, .. } => {
                    if let Some(h) = hover {
                        let (o, d) = ray(st, pane, h);
                        if let Some(b) = hit_plane(o, d, plane_pt, axis) {
                            st.create.stage = Stage::Base { pane, a, b, plane_pt, axis };
                        }
                    }
                    if !ui.input(|i| i.pointer.primary_down()) {
                        let Stage::Base { b, .. } = st.create.stage.clone() else { return true };
                        if k.has_height() {
                            // pixels per metre at the base centre (along an in-plane axis)
                            let c = if k.from_centre() { a } else { (a + b) * 0.5 };
                            let (u, _) = other_axes(axis);
                            let mut e = Vec3::ZERO;
                            e[u] = 1.0;
                            let ppm = match (crate::views::project(st, pane, c), crate::views::project(st, pane, c + e)) {
                                (Some(p0), Some(p1)) => p0.distance(p1).max(1.0),
                                _ => 100.0,
                            };
                            let y0 = hover.map(|h| h.y).unwrap_or(0.0);
                            st.create.stage = Stage::Height { pane, a, b, axis, y0, ppm, h: 0.0 };
                            st.create.typed.clear();
                            st.status = format!("{}: move up / down to set the height (or type it), click or Enter to finish, Esc cancels", k.label());
                        } else {
                            st.create.stage = Stage::Idle;
                            let p = params_from(st, a, b, axis, 0.0);
                            create(st, p, false);
                        }
                    }
                    true
                }
                Stage::Height { pane, a, b, axis, y0, ppm, .. } => {
                    if let Some(hv) = hover {
                        let mut h = (y0 - hv.y) / ppm;
                        // ortho views look along the height axis: a positive height is "toward
                        // the viewer" when the axis points at the camera
                        let c = pane_cam(st, pane);
                        if c.ortho && c.basis.is_some() && c.forward()[axis] > 0.0 {
                            h = -h;
                        }
                        st.create.stage = Stage::Height { pane, a, b, axis, y0, ppm, h };
                    }
                    // a typed height wins over the pointer
                    if let Ok(t) = st.create.typed.trim().parse::<f32>() {
                        if let Stage::Height { h, .. } = &mut st.create.stage {
                            *h = t;
                        }
                    }
                    if resp.clicked() || resp.drag_stopped() {
                        finish_height(st);
                    }
                    true
                }
            }
        }
        Tool::Polygon(_) => poly_input(st, ui, resp, ip),
        Tool::Dummy => {
            // a drag places it where it began: the scene model has no size for a dummy
            let at = if resp.drag_started_by(egui::PointerButton::Primary) && drag_ok {
                ui.input(|i| i.pointer.press_origin())
            } else if resp.clicked() && !ui.input(|i| i.modifiers.alt) {
                resp.interact_pointer_pos()
            } else {
                None
            };
            if let Some(p) = at {
                crate::dummy_ui::view_click(st, ip, p);
            }
            at.is_some() || resp.dragged()
        }
    }
}

fn finish_height(st: &mut State) {
    if let Stage::Height { a, b, axis, h, .. } = st.create.stage.clone() {
        st.create.stage = Stage::Idle;
        let typed = std::mem::take(&mut st.create.typed);
        let base = params_from(st, a, b, axis, 1.0);
        let h2 = sane_height(h, &typed, base.w, base.d);
        let p = params_from(st, a, b, axis, h2);
        let why = if !typed.trim().is_empty() && typed.trim().parse::<f32>().is_ok() {
            " (typed height)"
        } else if h2 != h {
            " (the height step was too short: height set to the base size; type a value + Enter to set it exactly)"
        } else {
            ""
        };
        if create(st, p, false) && !why.is_empty() {
            st.status = format!("{}{why}", st.status);
        }
    }
}

/// The height step's read-out, shown beside the preview and in the status bar.
pub fn height_hint(st: &State) -> Option<String> {
    let Stage::Height { h, .. } = &st.create.stage else { return None };
    Some(if st.create.typed.is_empty() {
        format!("height {:.3} m · click / Enter = done · or type a value", h.abs().max(0.0))
    } else {
        format!("height {} m (typed) · Enter = done · Esc cancels", st.create.typed)
    })
}

/// Logical vertices of the polygon target with their display positions.
fn target_points(st: &mut State, n: NodeId) -> Vec<(u32, Vec3)> {
    let Some(t) = crate::subsel::topo(st, n) else { return vec![] };
    let Some(s) = st.scene.as_ref() else { return vec![] };
    let Some(base) = s.vbase.get(n).copied().flatten() else { return vec![] };
    t.members.iter().enumerate().filter_map(|(l, raw)| raw.first().and_then(|&r| s.vertices.get(base as usize + r as usize)).map(|v| (l as u32, Vec3::from(v.pos)))).collect()
}

fn poly_input(st: &mut State, ui: &egui::Ui, resp: &egui::Response, ip: usize) -> bool {
    let Some(n) = st.create.poly_node else {
        if resp.clicked() {
            st.status = "Polygon: select the mesh object to add faces to first, then pick the tool again".into();
        }
        return false;
    };
    let hover = ui.input(|i| i.pointer.hover_pos());
    // snap: nearest projected vertex within 10 px
    st.create.hover_vertex = None;
    if let Some(h) = hover.filter(|h| st.views.panes[ip].rect.contains(*h)) {
        let pts = target_points(st, n);
        let mut best = (10.0f32, None);
        for (l, p) in pts {
            if let Some(q) = crate::views::project(st, ip, p) {
                let dd = q.distance(h);
                if dd < best.0 {
                    best = (dd, Some((l, p)));
                }
            }
        }
        st.create.hover_vertex = best.1;
    }
    if resp.clicked() {
        let Some(h) = resp.interact_pointer_pos() else { return true };
        if let Some((l, p)) = st.create.hover_vertex {
            st.create.poly.push((PolyPoint::Vertex(l), p));
        } else {
            // working plane through the object's centre, facing the view
            let Some(s) = st.scene.as_ref() else { return true };
            let c = s.subtree_bounds(n, &st.vis).map(|(a, b)| (a + b) * 0.5).unwrap_or(Vec3::ZERO);
            let (o, d) = ray(st, ip, h);
            let nrm = -pane_cam(st, ip).forward();
            let dn = d.dot(nrm);
            if dn.abs() > 1e-6 {
                let p = o + d * ((c - o).dot(nrm) / dn);
                st.create.poly.push((PolyPoint::Point(to_doc(st, p)), p));
            }
        }
        st.status = format!("Polygon: {} point(s); Enter / right-click finishes, Backspace removes the last, Esc cancels", st.create.poly.len());
        return true;
    }
    if resp.secondary_clicked() && !st.create.poly.is_empty() {
        finish_poly(st);
        return true;
    }
    !st.create.poly.is_empty() && resp.dragged()
}

pub fn finish_poly(st: &mut State) {
    let Some(Tool::Polygon(mode)) = st.create.tool else { return };
    let Some(n) = st.create.poly_node else { return };
    let pts: Vec<PolyPoint> = st.create.poly.iter().map(|p| p.0).collect();
    st.create.poly.clear();
    if pts.len() < 3 {
        st.status = "Polygon: needs at least 3 points".into();
        return;
    }
    let Some(d) = doc(st) else { return };
    let opts = PolygonOptions { mode, material: st.create.params.material, flip: false, world: true };
    match upfit_mesh::create::add_polygons(d, n, &pts, &opts) {
        Ok(Some(o)) => {
            let faces = o.faces_after.clone();
            if st.apply_edit(o.edit, None) {
                crate::selection_ui::set_mode(st, SelectMode::Polygon);
                st.selection.faces.clear();
                st.selection.faces.insert(n, faces.clone());
                st.selection_changed();
                st.status = format!("Polygon {mode:?}: {} new face(s) from {} points (one undo step)", faces.len(), pts.len());
                st.create.log.push(st.status.clone());
                // stay armed for the next polygon on the same object (ZModeler keeps the tool)
                st.create.poly_node = Some(n);
                st.selected = Some(n);
            }
        }
        Ok(None) => st.status = "Polygon: nothing to add".into(),
        Err(e) => {
            st.status = format!("Polygon refused: {e}");
            st.create.log.push(st.status.clone());
        }
    }
}

pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() || st.create.tool.is_none() {
        return;
    }
    let busy = st.create.stage != Stage::Idle || !st.create.poly.is_empty();
    // typed height during the height step (digits must not reach the level keys)
    if matches!(st.create.stage, Stage::Height { .. }) {
        let (txt, back) = ctx.input_mut(|i| {
            let mut t = String::new();
            i.events.retain(|e| match e {
                egui::Event::Text(s) if s.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',' || c == '-') => {
                    t.push_str(&s.replace(',', "."));
                    false
                }
                egui::Event::Key { key, modifiers, .. } if modifiers.is_none() && (key.name().len() == 1 && key.name().chars().all(|c| c.is_ascii_digit()) || matches!(key, egui::Key::Period | egui::Key::Minus | egui::Key::Comma)) => false,
                _ => true,
            });
            (t, crate::keys::take(i, "step_back"))
        });
        if !txt.is_empty() || back {
            if back {
                st.create.typed.pop();
            }
            st.create.typed.push_str(&txt);
            if let Some(h) = height_hint(st) {
                st.status = h;
            }
        }
    }
    let (esc, enter, back) = ctx.input_mut(|i| {
        (
            crate::keys::take(i, "cancel"),
            busy && crate::keys::take(i, "confirm"),
            !st.create.poly.is_empty() && crate::keys::take(i, "step_back"),
        )
    });
    if esc {
        if busy {
            cancel(st);
        } else {
            st.create.tool = None;
            st.status = "Create tool off".into();
        }
    }
    if enter {
        if matches!(st.create.stage, Stage::Height { .. }) {
            finish_height(st);
        } else {
            finish_poly(st);
        }
    }
    if back {
        st.create.poly.pop();
        st.status = format!("Polygon: {} point(s)", st.create.poly.len());
    }
}

// ------------------------------------------------------------------------------ preview

/// Wire preview of a primitive (display space): edges as point pairs.
fn wire(p: &Params) -> Vec<(Vec3, Vec3)> {
    let q = orient(p.axis);
    let c = p.centre;
    let tf = |v: Vec3| c + q * v;
    let mut out = Vec::new();
    let (hw, hh, hd) = (p.w * 0.5, p.h * 0.5, p.d * 0.5);
    match p.kind {
        PrimKind::Box | PrimKind::Plane => {
            let ys: &[f32] = if p.kind == PrimKind::Plane { &[0.0] } else { &[-hh, hh] };
            let corners = [Vec3::new(-hw, 0.0, -hd), Vec3::new(hw, 0.0, -hd), Vec3::new(hw, 0.0, hd), Vec3::new(-hw, 0.0, hd)];
            for &y in ys {
                for k in 0..4 {
                    let a = corners[k] + Vec3::Y * y;
                    let b = corners[(k + 1) % 4] + Vec3::Y * y;
                    out.push((tf(a), tf(b)));
                }
            }
            if ys.len() == 2 {
                for cc in corners {
                    out.push((tf(cc - Vec3::Y * hh), tf(cc + Vec3::Y * hh)));
                }
            }
        }
        _ => {
            let r = hw.max(hd);
            let rt = if p.kind == PrimKind::Cone { p.radius_top } else { r };
            let ring = |y: f32, rr: f32, out: &mut Vec<(Vec3, Vec3)>| {
                for k in 0..24 {
                    let t0 = k as f32 / 24.0 * std::f32::consts::TAU;
                    let t1 = (k + 1) as f32 / 24.0 * std::f32::consts::TAU;
                    out.push((tf(Vec3::new(t0.cos() * rr, y, t0.sin() * rr)), tf(Vec3::new(t1.cos() * rr, y, t1.sin() * rr))));
                }
            };
            if p.kind == PrimKind::Sphere {
                ring(0.0, r, &mut out);
                for k in 0..24 {
                    let t0 = k as f32 / 24.0 * std::f32::consts::TAU;
                    let t1 = (k + 1) as f32 / 24.0 * std::f32::consts::TAU;
                    out.push((tf(Vec3::new(t0.cos() * r, t0.sin() * r, 0.0)), tf(Vec3::new(t1.cos() * r, t1.sin() * r, 0.0))));
                    out.push((tf(Vec3::new(0.0, t0.sin() * r, t0.cos() * r)), tf(Vec3::new(0.0, t1.sin() * r, t1.cos() * r))));
                }
            } else {
                ring(-hh, r, &mut out);
                ring(hh, rt, &mut out);
                for k in 0..4 {
                    let t = k as f32 / 4.0 * std::f32::consts::TAU;
                    out.push((tf(Vec3::new(t.cos() * r, -hh, t.sin() * r)), tf(Vec3::new(t.cos() * rt, hh, t.sin() * rt))));
                }
            }
        }
    }
    out
}

/// Live preview in pane `i` (all panes show it).
pub fn paint(st: &State, ui: &egui::Ui, i: usize, area: Rect) {
    if !st.views.panes[i].kind.is_3d() {
        return;
    }
    let painter = ui.painter().with_clip_rect(area);
    crate::dummy_ui::paint(st, &painter, i);
    let col = crate::theme::fit(Color32::from_rgb(0x4C, 0xD9, 0x7B));
    let p = match &st.create.stage {
        Stage::Base { a, b, axis, .. } => Some(params_from(st, *a, *b, *axis, 0.0)),
        Stage::Height { a, b, axis, h, .. } => Some(params_from(st, *a, *b, *axis, *h)),
        Stage::Idle => None,
    };
    if let Some(p) = p {
        for (a, b) in wire(&p) {
            if let (Some(x), Some(y)) = (crate::views::project(st, i, a), crate::views::project(st, i, b)) {
                painter.line_segment([x, y], Stroke::new(1.5, col));
            }
        }
        if let Some(c) = crate::views::project(st, i, p.centre) {
            let txt = match p.kind {
                PrimKind::Box => format!("{:.3} x {:.3} x {:.3} m", p.w, p.d, p.h),
                PrimKind::Plane => format!("{:.3} x {:.3} m", p.w, p.d),
                PrimKind::Sphere => format!("r {:.3} m", p.w * 0.5),
                _ => format!("r {:.3}  h {:.3} m", p.w.max(p.d) * 0.5, p.h),
            };
            let g = painter.layout_no_wrap(txt, egui::FontId::proportional(crate::theme::pt(12.0)), crate::theme::STRONG());
            let r = Rect::from_min_size(c + Vec2::new(12.0, 10.0), g.size()).expand(3.0);
            painter.rect_filled(r, 3.0, Color32::from_black_alpha(190));
            painter.galley(r.min + Vec2::splat(3.0), g, crate::theme::STRONG());
            // the height step's own read-out (typed value or the moved one)
            let own_pane = matches!(st.create.stage, Stage::Height { pane, .. } if pane == i);
            if let Some(hh) = height_hint(st).filter(|_| own_pane) {
                let g = painter.layout_no_wrap(hh, egui::FontId::proportional(crate::theme::pt(12.0)), col);
                let mut r2 = Rect::from_min_size(Pos2::new(r.left(), r.bottom() + 3.0), g.size()).expand(3.0);
                // keep it inside the pane (narrow split panes)
                if r2.right() > area.right() - 4.0 {
                    r2 = r2.translate(Vec2::new((area.right() - 4.0 - r2.right()).max(area.left() + 4.0 - r2.left()), 0.0));
                }
                painter.rect_filled(r2, 3.0, Color32::from_black_alpha(190));
                painter.galley(r2.min + Vec2::splat(3.0), g, col);
            }
        }
    }
    // polygon in progress
    if matches!(st.create.tool, Some(Tool::Polygon(_))) {
        let mode = match st.create.tool {
            Some(Tool::Polygon(m)) => m,
            _ => PolyMode::Single,
        };
        let mut pts: Vec<Vec3> = st.create.poly.iter().map(|p| p.1).collect();
        if let Some((_, hv)) = st.create.hover_vertex {
            if let Some(q) = crate::views::project(st, i, hv) {
                painter.circle_stroke(q, 7.0, Stroke::new(2.0, col));
            }
        }
        let scr: Vec<Pos2> = pts.iter().filter_map(|p| crate::views::project(st, i, *p)).collect();
        for (k, q) in scr.iter().enumerate() {
            painter.circle_filled(*q, if k == 0 { 5.0 } else { 4.0 }, col);
        }
        if let (Some(last), Some(h)) = (scr.last(), ui.input(|inp| inp.pointer.hover_pos()).filter(|h| area.contains(*h))) {
            painter.line_segment([*last, h], Stroke::new(1.0, col.gamma_multiply(0.6)));
        }
        // faces being built
        let fill = Color32::from_rgba_unmultiplied(0x4C, 0xD9, 0x7B, 50);
        let tris: Vec<[usize; 3]> = match mode {
            PolyMode::Single | PolyMode::Fan => (1..pts.len().saturating_sub(1)).map(|k| [0, k, k + 1]).collect(),
            PolyMode::Strip => (0..pts.len().saturating_sub(2)).map(|k| [k, k + 1, k + 2]).collect(),
        };
        if scr.len() == pts.len() {
            for t in &tris {
                painter.add(egui::Shape::convex_polygon(vec![scr[t[0]], scr[t[1]], scr[t[2]]], fill, Stroke::new(1.0, col)));
            }
            if mode == PolyMode::Single && scr.len() >= 3 {
                painter.add(egui::Shape::closed_line(scr.clone(), Stroke::new(1.5, col)));
            }
        }
        pts.clear();
    }
}

// ------------------------------------------------------------------------------ panel

fn tool_btn(ui: &mut egui::Ui, on: bool, txt: &str, probe: &str, tip: &str, w: f32, enabled: Option<&str>) -> bool {
    let mut b = egui::Button::new(RichText::new(txt).size(crate::theme::pt(12.0)).color(if on { crate::theme::STRONG() } else { TEXT() })).min_size(Vec2::new(w, 22.0));
    if on {
        b = b.fill(crate::theme::ON());
    }
    let r = ui.add_enabled(enabled.is_none(), b);
    crate::ui_script::probe(probe, r.rect);
    let r = match enabled {
        Some(why) => r.on_disabled_hover_text(format!("{tip}\n\nNot available: {why}")),
        None => r.on_hover_text(tip),
    };
    r.clicked()
}

pub fn section(st: &mut State, ui: &mut egui::Ui) {
    (|ui: &mut egui::Ui| {
        let no_doc = doc(st).is_none().then_some("Open a model or project (GLB previews are read-only)");
        let w = ((ui.available_width() - 12.0) / 3.0).clamp(60.0, 110.0);
        ui.horizontal_wrapped(|ui| {
            for k in PrimKind::ALL {
                let on = st.create.tool == Some(Tool::Prim(k));
                if tool_btn(ui, on, k.label(), &format!("create_{}", k.id()), &format!("{}: drag in any view to draw it{}", k.label(), if k.has_height() { ", then move for the height and click" } else { "" }), w, no_doc) {
                    arm(st, if on { None } else { Some(Tool::Prim(k)) });
                }
            }
            let on = st.create.tool == Some(Tool::Dummy);
            if tool_btn(ui, on, "Dummy", "create_dummy", "Dummy: an empty node with a name, for bones and attach points; click in any view to place it", w, no_doc) {
                arm(st, if on { None } else { Some(Tool::Dummy) });
            }
        });
        ui.horizontal_wrapped(|ui| {
            let why = no_doc.or_else(|| poly_reason(st));
            for (m, t) in [(PolyMode::Single, "Single"), (PolyMode::Fan, "Fan"), (PolyMode::Strip, "Strip")] {
                let on = st.create.tool == Some(Tool::Polygon(m));
                let tip = match m {
                    PolyMode::Single => "Polygon (single): one face through every clicked point",
                    PolyMode::Fan => "Polygon (fan): triangles around the first clicked point",
                    PolyMode::Strip => "Polygon (strip): each new point makes a triangle with the two before it",
                };
                if tool_btn(ui, on, &format!("Poly {t}"), &format!("create_poly_{}", t.to_lowercase()), tip, w, why) {
                    arm(st, if on { None } else { Some(Tool::Polygon(m)) });
                }
            }
        });
        // options box: numbers of the shape being made / just made
        let mut p = st.create.params.clone();
        let editing_last = st.create.last.as_ref().is_some_and(|l| l.depth == st.history.undo_depth());
        ui.add_space(2.0);
        ui.label(
            RichText::new(if editing_last { format!("{} just made: change the numbers to adjust it", p.kind.label()) } else { format!("{} options (used by the drag and by Add at origin)", p.kind.label()) })
                .size(crate::theme::pt(10.5))
                .color(TEXT_DIM()),
        );
        let mut changed = false;
        egui::Grid::new("create_opts").num_columns(4).spacing([4.0, 3.0]).show(ui, |ui| {
            let dv = |ui: &mut egui::Ui, label: &str, v: &mut f32, probe: &str| -> bool {
                ui.label(RichText::new(label).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                let r = ui.add(egui::DragValue::new(v).speed(0.002).range(0.001..=50.0).max_decimals(3).suffix(" m"));
                crate::ui_script::probe(probe, r.rect);
                r.changed()
            };
            match p.kind {
                PrimKind::Box | PrimKind::Plane => {
                    changed |= dv(ui, "width", &mut p.w, "create_w");
                    changed |= dv(ui, "depth", &mut p.d, "create_d");
                    ui.end_row();
                    if p.kind == PrimKind::Box {
                        changed |= dv(ui, "height", &mut p.h, "create_h");
                    }
                }
                _ => {
                    let mut r = p.w.max(p.d) * 0.5;
                    ui.label(RichText::new("radius").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                    let rr = ui.add(egui::DragValue::new(&mut r).speed(0.002).range(0.001..=25.0).max_decimals(3).suffix(" m"));
                    crate::ui_script::probe("create_r", rr.rect);
                    if rr.changed() {
                        p.w = r * 2.0;
                        p.d = r * 2.0;
                        changed = true;
                    }
                    if p.kind != PrimKind::Sphere {
                        changed |= dv(ui, "height", &mut p.h, "create_h");
                    }
                    ui.end_row();
                    if p.kind == PrimKind::Cone {
                        ui.label(RichText::new("top r").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                        changed |= ui.add(egui::DragValue::new(&mut p.radius_top).speed(0.002).range(0.0..=25.0).max_decimals(3).suffix(" m")).changed();
                    }
                }
            }
            ui.end_row();
            ui.label(RichText::new(if matches!(p.kind, PrimKind::Box | PrimKind::Plane) { "segments" } else { "sides" }).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            let r = if matches!(p.kind, PrimKind::Box | PrimKind::Plane) { ui.add(egui::DragValue::new(&mut p.segments).range(1..=32)) } else { ui.add(egui::DragValue::new(&mut p.sides).range(3..=96)) };
            crate::ui_script::probe("create_segments", r.rect);
            changed |= r.changed();
            if matches!(p.kind, PrimKind::Cylinder | PrimKind::Cone) {
                let r = ui.checkbox(&mut p.caps, "caps");
                crate::ui_script::probe("create_caps", r.rect);
                changed |= r.changed();
            } else if p.kind == PrimKind::Plane {
                let mut two = !p.caps;
                let r = ui.checkbox(&mut two, "two-sided");
                if r.changed() {
                    p.caps = !two;
                    changed = true;
                }
            }
            ui.end_row();
        });
        // material + parent pickers
        let (mats, names): (Vec<String>, Vec<(NodeId, String)>) = doc(st)
            .map(|d| (d.materials.iter().map(|m| m.name.clone()).collect(), parents(d)))
            .unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(RichText::new("material").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            let cur = p.material.and_then(|m| mats.get(m).cloned()).unwrap_or_else(|| "auto (the part's own)".into());
            let cb = egui::ComboBox::from_id_salt("create_material").selected_text(cur).width(170.0).height(320.0).show_ui(ui, |ui| {
                if ui.selectable_label(p.material.is_none(), "auto (the part's own)").clicked() {
                    p.material = None;
                    changed = true;
                }
                for (i, m) in mats.iter().enumerate() {
                    let r = ui.selectable_label(p.material == Some(i), m);
                    crate::ui_script::probe(&format!("create_mat_{m}"), r.rect);
                    if r.clicked() {
                        p.material = Some(i);
                        changed = true;
                    }
                }
            });
            crate::ui_script::probe("create_material", cb.response.rect);
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("parent").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            let auto = default_parent(st).and_then(|n| doc(st).filter(|d| n < d.nodes.len()).map(|d| crate::tree::parent_text(d, n))).unwrap_or_else(|| "top level".into());
            let cur = p.parent.and_then(|n| names.iter().find(|x| x.0 == n)).map(|x| x.1.clone()).unwrap_or_else(|| format!("auto ({auto})"));
            let cb = egui::ComboBox::from_id_salt("create_parent").selected_text(cur).width(170.0).height(320.0).show_ui(ui, |ui| {
                if ui.selectable_label(p.parent.is_none(), "auto: selected node, else chassis").clicked() {
                    p.parent = None;
                }
                for (i, n) in &names {
                    if ui.selectable_label(p.parent == Some(*i), n).clicked() {
                        p.parent = Some(*i);
                    }
                }
            });
            crate::ui_script::probe("create_parent", cb.response.rect);
        });
        ui.horizontal(|ui| {
            let r = ui.add_enabled(no_doc.is_none(), egui::Button::new(RichText::new("Add at origin with these numbers").size(crate::theme::pt(11.5))));
            crate::ui_script::probe("create_add_origin", r.rect);
            if r.on_hover_text("Make the shape at the parent's origin without dragging (one undo step)").clicked() {
                st.create.last = None;
                let mut q = p.clone();
                q.axis = 1;
                create(st, q, true);
                return;
            }
        });
        if changed {
            if editing_last {
                recreate(st, p);
            } else {
                st.create.params = p;
            }
        } else if st.create.params.parent != p.parent {
            st.create.params.parent = p.parent;
        }
        if let Some(l) = st.create.log.last() {
            ui.add(egui::Label::new(RichText::new(l).size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
        }
    })(ui);
}

/// Tree right-click "Add" submenu.
pub fn tree_add_menu(ui: &mut egui::Ui) -> Option<PrimKind> {
    let mut out = None;
    let m = crate::menu::sub(ui, "create.menu", "Add primitive here", |ui| {
        for k in PrimKind::ALL {
            let r = crate::menu::btn(ui, &format!("create.{}", k.id()), k.label());
            crate::ui_script::probe(&format!("tree_add_{}", k.id()), r.rect);
            if r.clicked() {
                out = Some(k);
                ui.close();
            }
        }
    });
    crate::ui_script::probe("tree_add_menu", m.response.rect);
    out
}

/// "Add" from the tree: a primitive under `node`, at its origin, with the current numbers.
pub fn add_from_tree(st: &mut State, node: NodeId, k: PrimKind) {
    let mut p = st.create.params.clone();
    p.kind = k;
    p.parent = Some(node);
    p.axis = 1;
    create(st, p.clone(), true);
    st.create.params.parent = None;
}

pub fn dump(st: &State) -> String {
    let last = st.create.last.as_ref().and_then(|l| {
        let d = doc(st)?;
        let n = d.nodes.get(l.node)?;
        let s = st.scene.as_ref()?;
        let b = s.subtree_bounds(l.node, &vec![true; s.nodes.len()]).map(|(a, b)| b - a);
        Some(format!("node {} '{}' kind {} params {:.3}x{:.3}x{:.3} axis {} bounds {:?} depth {}", l.node, n.name, l.params.kind.label(), l.params.w, l.params.d, l.params.h, l.params.axis, b.map(|v| format!("({:.3}, {:.3}, {:.3})", v.x, v.y, v.z)), l.depth))
    });
    format!(
        "create: tool {:?} stage {} poly pts {} node {:?} | last {} | undo depth {} | nodes {} | log {:?}",
        st.create.tool,
        match &st.create.stage {
            Stage::Idle => "idle".to_string(),
            Stage::Base { .. } => "base".into(),
            Stage::Height { h, .. } => format!("height {h:.3}"),
        },
        st.create.poly.len(),
        st.create.poly_node,
        last.unwrap_or_else(|| "-".into()),
        st.history.undo_depth(),
        doc(st).map(|d| d.nodes.len()).unwrap_or(0),
        st.create.log.last()
    )
}

#[allow(dead_code)]
fn _unused(_: Color32) -> Color32 {
    TEXT()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_lands_on_the_working_plane() {
        // looking down at the ground plane y = 0.5 from (1, 4.5, 2)
        let o = Vec3::new(1.0, 4.5, 2.0);
        let p = hit_plane(o, Vec3::new(0.5, -1.0, -0.25).normalize(), Vec3::new(9.0, 0.5, 9.0), 1).unwrap();
        assert!((p - Vec3::new(3.0, 0.5, 1.0)).length() < 1e-5, "{p}");
        // the front view's plane z = 0, straight on
        assert_eq!(hit_plane(Vec3::new(0.3, 0.8, -5.0), Vec3::Z, Vec3::ZERO, 2), Some(Vec3::new(0.3, 0.8, 0.0)));
        // along the plane there is no point
        assert_eq!(hit_plane(o, Vec3::X, Vec3::ZERO, 1), None);
        // grid snap moves inside the plane only
        let q = snap_to_grid(Vec3::new(0.234, 0.777, -0.08), 1, 0.1);
        assert!((q - Vec3::new(0.2, 0.777, -0.1)).length() < 1e-6, "{q}");
        assert_eq!(snap_to_grid(q, 1, 0.0), q);
    }

    #[test]
    fn sliver_bases_and_short_heights_become_sensible() {
        // a 1.25 x 0.02 m base drag
        let (w, d, fixed) = sane_base(1.254, 0.024);
        assert!(fixed && (w - 1.254).abs() < 1e-6 && (d - 1.254).abs() < 1e-6);
        assert_eq!(sane_base(1.2, 0.8, ), (1.2, 0.8, false));
        // a click right after the release: height = the base size
        assert_eq!(sane_height(0.002, "", 1.2, 0.8), 1.2);
        assert_eq!(sane_height(0.5, "", 1.2, 0.8), 0.5);
        // a typed value wins
        assert_eq!(sane_height(0.5, "0.75", 1.2, 0.8), 0.75);
        assert_eq!(sane_height(0.5, "-", 1.2, 0.8), 0.5);
    }
}
