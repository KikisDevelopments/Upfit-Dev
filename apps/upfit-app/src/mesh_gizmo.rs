//! Move / rotate / scale gizmo on the sub-object selection.
//!
//! * Handles: move = axis arrows + plane squares + a centre square (screen plane); rotate = one
//!   ring per axis + an outer screen ring; scale = axis boxes + a centre box (uniform).
//! * Orientation World / Local (the primary edited node's axes) / Screen; pivot = selection
//!   centre or a picked point; axis locks X / Y / Z (keyboard X, Y, Z or F5 / F6 / F7, F8 cycles
//!   the planes) constrain the centre handle and numeric entry.
//! * Snapping: grid (move steps; scale in 10 % steps), angle (rotate steps), vertex (move: the
//!   pivot lands on the vertex under the cursor). Ctrl while dragging flips grid / angle snap.
//! * Soft selection: unselected vertices of the same node within `radius` follow with weight
//!   `(1 - d / radius) ^ falloff`; the weights are shown as a colour gradient on the mesh.
//! * One drag = ONE undo step: the drag previews by rewriting the render vertex buffer only;
//!   mouse-up commits a single `mesh_api::set_positions` edit (journaled); Esc restores the
//!   preview and commits nothing.

use std::collections::{BTreeMap, HashMap};

use std::hash::{Hash, Hasher};
use std::time::Instant;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};
use glam::{Mat3, Mat4, Quat, Vec3};
use upfit_scene::edit::SceneEdit;

use crate::app::State;
use crate::selection::NodeId;
use crate::subsel::Proj;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GMode {
    #[default]
    Move,
    Rotate,
    Scale,
}

impl GMode {
    pub fn label(self) -> &'static str {
        match self {
            GMode::Move => "Move",
            GMode::Rotate => "Rotate",
            GMode::Scale => "Scale",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Orient {
    #[default]
    World,
    Local,
    Screen,
}

impl Orient {
    pub fn label(self) -> &'static str {
        match self {
            Orient::World => "World",
            Orient::Local => "Local",
            Orient::Screen => "Screen",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Handle {
    Axis(usize),
    /// plane handle, index = the plane's normal axis
    Plane(usize),
    Free,
    Ring(usize),
    ScreenRing,
    ScaleAxis(usize),
    ScaleAll,
    /// a plain drag with the Move / Rotate / Scale tool (no handle): move follows the
    /// axis locks, rotate / scale follow the horizontal mouse movement
    Tool,
    /// the soft-selection radius ring's knob
    SoftRadius,
    /// the extrude arrow on a face selection
    Extrude,
}

impl Handle {
    pub fn probe_name(self) -> String {
        let a = |k: usize| ["x", "y", "z"][k];
        match self {
            Handle::Axis(k) => format!("gizmo_axis_{}", a(k)),
            Handle::Plane(k) => format!("gizmo_plane_{}", ["yz", "xz", "xy"][k]),
            Handle::Free => "gizmo_free".into(),
            Handle::Ring(k) => format!("gizmo_ring_{}", a(k)),
            Handle::ScreenRing => "gizmo_ring_screen".into(),
            Handle::ScaleAxis(k) => format!("gizmo_scale_{}", a(k)),
            Handle::ScaleAll => "gizmo_scale_all".into(),
            Handle::Tool => "gizmo_tool".into(),
            Handle::SoftRadius => "soft_radius_handle".into(),
            Handle::Extrude => "extrude_handle".into(),
        }
    }
}

/// Gizmo + transform settings (owned by `State::gizmo`).
pub struct GizmoUi {
    pub mode: GMode,
    pub orient: Orient,
    /// pivot = picked point (else the selection centre)
    pub pivot_point: Option<Vec3>,
    /// pivot = the free-floating pivot helper ("Base to pivot")
    pub pivot_helper: bool,
    /// show the extrude arrow on a face selection
    pub extrude_handle: bool,
    /// next viewport click picks the pivot
    pub picking_pivot: bool,
    /// free axes (all true = unconstrained)
    pub lock: [bool; 3],
    pub snap_grid: bool,
    pub grid: f32,
    pub snap_angle: bool,
    pub angle: f32,
    pub snap_vertex: bool,
    pub soft: bool,
    /// soft radius (mesh-local metres)
    pub radius: f32,
    pub falloff: upfit_mesh::Falloff,
    pub metric: upfit_mesh::SoftMetric,
    /// numeric entry fields: move (m), rotate (deg), scale (%)
    pub num: [[f32; 3]; 3],
    drag: Option<Drag>,
    weights: Option<(u64, std::sync::Arc<Vec<Part>>)>,
    /// per-frame cost of drag updates (ms)
    pub drag_ms: Vec<f64>,
    /// "Move 12 vertices: committed" etc. (dump / status)
    pub last: String,
    /// soft-selection gradient drawing cost (ms)
    pub gradient_ms: Vec<f64>,
    /// last frame's handle shapes (hit test) and the handle under the pointer
    handles: Vec<(Handle, Rect, Vec<Pos2>)>,
    pub hot: Option<Handle>,
    /// a press with the Move / Rotate / Scale tool that becomes a drag after 4 px:
    /// (press point, the element under the cursor or None = the whole selection)
    pending: Option<(Pos2, Option<crate::selection::VertMap>, String)>,
    /// soft radius knob drag: (radius at start, pointer distance at start)
    radius_drag: Option<(f32, f32)>,
    /// extrude arrow drag
    extrude: Option<ExtrudeDrag>,
    /// last drag's description (dump)
    pub last_drag: String,
}

/// Extrude arrow drag: the core's `extrude_preview` is asked again whenever the
/// dragged distance changed by 0.5 mm or more (about 7 ms for the sample car's bodyshell).
struct ExtrudeDrag {
    origin: Vec3,
    normal: Vec3,
    /// press point, the normal's direction on screen and pixels per metre along it (a screen
    /// mapping stays well-behaved when the normal points at the camera)
    px0: Pos2,
    sdir: Vec2,
    px_per_m: f32,
    dist: f32,
    /// the selected faces per node (core ids)
    faces: Vec<(NodeId, std::collections::BTreeSet<u32>)>,
    /// distance of the current preview; per node: display-space positions, triangles to draw
    /// (the cap and the side walls)
    preview_dist: f32,
    previews: Vec<(Vec<Vec3>, Vec<[u32; 3]>)>,
    preview_ms: f64,
    previews_built: usize,
}

/// Core preview of the extrude at `dist` for every node (display space; caps + walls only).
fn build_extrude_preview(st: &State, faces: &[(NodeId, std::collections::BTreeSet<u32>)], dist: f32) -> Vec<(Vec<Vec3>, Vec<[u32; 3]>)> {
    let mut out = Vec::new();
    let Some(s) = st.scene.as_ref() else { return out };
    let Some(doc) = s.doc.as_ref() else { return out };
    for (n, fs) in faces {
        let Some(m0) = crate::selection::node_mesh(doc, *n) else { continue };
        let sub = upfit_mesh::SubSelection::faces(fs.iter().copied());
        let Ok(Some(pv)) = upfit_mesh::extrude_preview(doc, *n, &sub, upfit_mesh::ExtrudeOptions { distance: dist, direction: upfit_mesh::ExtrudeDirection::RegionNormal }) else { continue };
        let w = s.nodes[*n].world;
        let pts: Vec<Vec3> = pv.mesh.positions.iter().map(|q| w.transform_point3(Vec3::from(*q))).collect();
        let nv0 = m0.positions.len() as u32;
        let tris: Vec<[u32; 3]> = pv
            .mesh
            .indices
            .chunks_exact(3)
            .enumerate()
            .filter(|(f, t)| pv.faces_after.contains(&(*f as u32)) || t.iter().any(|&i| i >= nv0))
            .map(|(_, t)| [t[0], t[1], t[2]])
            .collect();
        out.push((pts, tris));
    }
    out
}

impl Default for GizmoUi {
    fn default() -> Self {
        GizmoUi {
            mode: GMode::Move,
            orient: Orient::World,
            pivot_point: None,
            pivot_helper: false,
            extrude_handle: true,
            picking_pivot: false,
            lock: [true; 3],
            snap_grid: false,
            grid: 0.01,
            snap_angle: false,
            angle: 15.0,
            snap_vertex: false,
            soft: false,
            radius: 0.25,
            falloff: upfit_mesh::Falloff::Smooth,
            metric: upfit_mesh::SoftMetric::Surface,
            num: [[0.0; 3], [0.0; 3], [100.0; 3]],
            drag: None,
            weights: None,
            drag_ms: Vec::new(),
            last: String::new(),
            gradient_ms: Vec::new(),
            handles: Vec::new(),
            hot: None,
            pending: None,
            radius_drag: None,
            extrude: None,
            last_drag: String::new(),
        }
    }
}

/// Vertices of one node that a transform moves, with their weights.
#[derive(Clone)]
struct Part {
    node: NodeId,
    base: usize,
    raw: Vec<u32>,
    w: Vec<f32>,
    /// logical vertices selected outright (weight 1)
    selected: usize,
}

struct Drag {
    handle: Handle,
    pivot: Vec3,
    axes: [Vec3; 3],
    /// start hit point on the drag plane (move / rotate) and the start pointer
    hit0: Vec3,
    px0: Pos2,
    parts: std::sync::Arc<Vec<Part>>,
    /// original display positions per part
    orig: Vec<Vec<Vec3>>,
    xf: Mat4,
    /// HUD values (move m / rotate deg / scale %)
    value: [f32; 3],
    /// "(under the cursor)" for a Selected-mode-off drag of one element
    what: String,
}

pub fn dragging(st: &State) -> bool {
    st.gizmo.drag.is_some()
}

// ------------------------------------------------------------------------------- weights

fn sel_key(st: &State) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    st.selection.mode.label().hash(&mut h);
    // selection_changed() bumps this (hashing a 80k-vertex selection every frame cost ~2 ms)
    st.sub.sel_gen.hash(&mut h);
    st.gizmo.soft.hash(&mut h);
    st.gizmo.radius.to_bits().hash(&mut h);
    format!("{:?}{:?}", st.gizmo.falloff, st.gizmo.metric).hash(&mut h);
    st.history.undo_depth().hash(&mut h);
    st.history.redo_depth().hash(&mut h);
    h.finish()
}

/// Selected vertices (weight 1) + soft neighbours, per node; cached per selection / settings.
/// Weights come from the core (`upfit_mesh::xform::soft_weights`, mesh-local distances), so the
/// gradient, the preview and the committed edit agree.
fn parts(st: &mut State) -> std::sync::Arc<Vec<Part>> {
    let key = sel_key(st);
    if let Some((k, p)) = &st.gizmo.weights {
        if *k == key {
            return p.clone();
        }
    }
    let moving = crate::subsel::moving_vertices(st);
    let (out, complete) = parts_from(st, &moving);
    let out = std::sync::Arc::new(out);
    if complete {
        st.gizmo.weights = Some((key, out.clone()));
    }
    out
}

/// Parts (with soft weights) for an explicit vertex map: the selection or, with Selected mode
/// off, the element under the cursor. Returns (parts, every node's topology was ready).
fn parts_from(st: &mut State, moving: &crate::selection::VertMap) -> (Vec<Part>, bool) {
    let soft = st.gizmo.soft.then_some(upfit_mesh::SoftSelection { radius: st.gizmo.radius.max(1e-5), falloff: st.gizmo.falloff, metric: st.gizmo.metric });
    let mut out = Vec::new();
    let mut complete = true;
    for (&n, vs) in moving {
        let Some(t) = crate::subsel::topo_cached(st, n) else {
            complete = false;
            continue;
        };
        let Some(base) = st.scene.as_ref().and_then(|s| s.vbase.get(n).copied().flatten()) else { continue };
        let selected: std::collections::BTreeSet<u32> = vs.iter().filter_map(|&v| t.logical.get(v as usize).copied()).collect();
        let weights = upfit_mesh::xform::soft_weights(&t.core, &selected, soft.as_ref());
        let (mut raw, mut w) = (Vec::new(), Vec::new());
        for (l, (wt, _)) in weights {
            for &r in &t.members[l as usize] {
                raw.push(r);
                w.push(wt);
            }
        }
        out.push(Part { node: n, base: base as usize, raw, w, selected: selected.len() });
    }
    (out, complete)
}

/// Pivot of a transform of `parts`: the pivot helper ("Base to pivot"), a picked point, or the
/// centre of the fully selected vertices.
fn pivot_for(st: &State, parts: &[Part]) -> Vec3 {
    if st.gizmo.pivot_helper {
        return st.pivot.pos;
    }
    st.gizmo.pivot_point.unwrap_or_else(|| centre(st, parts).unwrap_or(Vec3::ZERO))
}

/// Display-space bounds of the current sub-selection (None at object level / empty).
pub fn selection_bounds(st: &mut State) -> Option<(Vec3, Vec3)> {
    if !st.selection.mode.is_sub() {
        return None;
    }
    let mv = crate::subsel::moving_vertices(st);
    let s = st.scene.as_ref()?;
    let (mut lo, mut hi, mut any) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN), false);
    for (n, vs) in mv {
        let Some(base) = s.vbase.get(n).copied().flatten() else { continue };
        for v in vs {
            let p = Vec3::from(s.vertices[base as usize + v as usize].pos);
            lo = lo.min(p);
            hi = hi.max(p);
            any = true;
        }
    }
    any.then_some((lo, hi))
}

/// Centre of the fully selected vertices (display space).
fn centre(st: &State, parts: &[Part]) -> Option<Vec3> {
    let s = st.scene.as_ref()?;
    let (mut lo, mut hi, mut any) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN), false);
    for p in parts {
        for (k, &v) in p.raw.iter().enumerate() {
            if p.w[k] >= 1.0 {
                let q = Vec3::from(s.vertices[p.base + v as usize].pos);
                lo = lo.min(q);
                hi = hi.max(q);
                any = true;
            }
        }
    }
    any.then(|| (lo + hi) * 0.5)
}

fn axes(st: &State, parts: &[Part]) -> [Vec3; 3] {
    match st.gizmo.orient {
        Orient::World => crate::axes::frame([Vec3::X, Vec3::Y, Vec3::Z]),
        Orient::Local => {
            let w = parts.first().and_then(|p| st.scene.as_ref().and_then(|s| s.nodes.get(p.node))).map(|n| n.world).unwrap_or(Mat4::IDENTITY);
            let f = |v: Vec3, d: Vec3| v.try_normalize().unwrap_or(d);
            crate::axes::frame([f(w.x_axis.truncate(), Vec3::X), f(w.y_axis.truncate(), Vec3::Y), f(w.z_axis.truncate(), Vec3::Z)])
        }
        Orient::Screen => {
            let v = st.cam.view();
            [Vec3::new(v.x_axis.x, v.y_axis.x, v.z_axis.x), Vec3::new(v.x_axis.y, v.y_axis.y, v.z_axis.y), Vec3::new(v.x_axis.z, v.y_axis.z, v.z_axis.z)]
        }
    }
}

fn ray(st: &State, pos: Pos2) -> (Vec3, Vec3) {
    let r = st.viewport_rect;
    let nx = (pos.x - r.left()) / r.width() * 2.0 - 1.0;
    let ny = 1.0 - (pos.y - r.top()) / r.height() * 2.0;
    st.cam.ray(nx, ny, r.width() / r.height().max(1.0))
}

fn plane_hit(o: Vec3, d: Vec3, p0: Vec3, n: Vec3) -> Option<Vec3> {
    let den = d.dot(n);
    if den.abs() < 1e-8 {
        return None;
    }
    let t = (p0 - o).dot(n) / den;
    Some(o + d * t)
}

/// Plane through `pivot` containing `axis` and facing the camera as much as possible.
fn axis_plane(axis: Vec3, view: Vec3) -> Vec3 {
    let n = axis.cross(view).cross(axis);
    n.try_normalize().unwrap_or(view)
}

fn view_dir(st: &State) -> Vec3 {
    (st.cam.target - st.cam.eye()).normalize_or_zero()
}

fn snap(v: f32, step: f32) -> f32 {
    if step <= 0.0 {
        v
    } else {
        (v / step).round() * step
    }
}

/// Transform of the current drag at pointer `pos`.
fn drag_xf(st: &State, d: &Drag, pos: Pos2, ctrl: bool) -> (Mat4, [f32; 3]) {
    let g = &st.gizmo;
    let grid_on = g.snap_grid ^ ctrl;
    let angle_on = g.snap_angle ^ ctrl;
    let (o, dir) = ray(st, pos);
    let view = view_dir(st);
    let ax = d.axes;
    let frame = Mat3::from_cols(ax[0], ax[1], ax[2]);
    match d.handle {
        Handle::Axis(_) | Handle::Plane(_) | Handle::Free => {
            let n = match d.handle {
                Handle::Axis(k) => axis_plane(ax[k], view),
                Handle::Plane(k) => ax[k],
                _ => -view,
            };
            let Some(h) = plane_hit(o, dir, d.pivot, n) else { return (Mat4::IDENTITY, [0.0; 3]) };
            let mut delta = h - d.hit0;
            // vertex snap: the pivot lands on the vertex under the cursor
            if g.snap_vertex {
                if let Some(t) = snap_target(st, d, pos) {
                    delta = t - d.pivot;
                }
            }
            // components in the gizmo frame
            let mut c = frame.transpose() * delta;
            let free: [bool; 3] = match d.handle {
                Handle::Axis(k) => [k == 0, k == 1, k == 2],
                Handle::Plane(k) => [k != 0, k != 1, k != 2],
                _ => g.lock,
            };
            for k in 0..3 {
                if !free[k] {
                    c[k] = 0.0;
                } else if grid_on {
                    c[k] = snap(c[k], g.grid);
                }
            }
            (Mat4::from_translation(frame * c), c.into())
        }
        Handle::Ring(_) | Handle::ScreenRing => {
            let axis = match d.handle {
                Handle::Ring(k) => ax[k],
                _ => -view,
            };
            let Some(h) = plane_hit(o, dir, d.pivot, axis) else { return (Mat4::IDENTITY, [0.0; 3]) };
            let (a, b) = ((d.hit0 - d.pivot).normalize_or_zero(), (h - d.pivot).normalize_or_zero());
            let mut ang = a.cross(b).dot(axis).atan2(a.dot(b)).to_degrees();
            if angle_on {
                ang = snap(ang, g.angle);
            }
            let r = Mat4::from_translation(d.pivot) * Mat4::from_quat(Quat::from_axis_angle(axis, ang.to_radians())) * Mat4::from_translation(-d.pivot);
            let mut v = [0.0; 3];
            if let Handle::Ring(k) = d.handle {
                v[k] = ang;
            } else {
                v = [ang, ang, ang];
            }
            (r, v)
        }
        Handle::Tool | Handle::SoftRadius | Handle::Extrude => {
            // plain tool drag; rotate / scale follow the horizontal mouse movement
            let dx = pos.x - d.px0.x;
            let free: Vec<usize> = (0..3).filter(|&k| g.lock[k]).collect();
            match g.mode {
                GMode::Rotate => {
                    let axis = if free.len() == 1 { ax[free[0]] } else { -view };
                    let mut ang = dx * 0.5;
                    if angle_on {
                        ang = snap(ang, g.angle);
                    }
                    let r = Mat4::from_translation(d.pivot) * Mat4::from_quat(Quat::from_axis_angle(axis, ang.to_radians())) * Mat4::from_translation(-d.pivot);
                    let mut v = [ang; 3];
                    if free.len() == 1 {
                        v = [0.0; 3];
                        v[free[0]] = ang;
                    }
                    (r, v)
                }
                GMode::Scale => {
                    let mut f = 1.0 + dx / 200.0;
                    if grid_on {
                        f = snap(f, 0.1);
                    }
                    let f = f.max(0.0);
                    let mut sc = Vec3::ONE;
                    for k in 0..3 {
                        if g.lock[k] {
                            sc[k] = f;
                        }
                    }
                    let m3 = frame * Mat3::from_diagonal(sc) * frame.transpose();
                    (Mat4::from_translation(d.pivot) * Mat4::from_mat3(m3) * Mat4::from_translation(-d.pivot), (sc * 100.0).into())
                }
                GMode::Move => (Mat4::IDENTITY, [0.0; 3]),
            }
        }
        Handle::ScaleAxis(_) | Handle::ScaleAll => {
            let pr = Proj::new(st);
            let Some(ps) = pr.screen(d.pivot) else { return (Mat4::IDENTITY, [100.0; 3]) };
            let mut f = match d.handle {
                Handle::ScaleAxis(k) => {
                    let tip = pr.screen(d.pivot + ax[k]).unwrap_or(ps + Vec2::X);
                    let dn = (tip - ps).normalized();
                    1.0 + (pos - d.px0).dot(dn) / HANDLE_PX
                }
                _ => {
                    let r0 = d.px0.distance(ps).max(4.0);
                    pos.distance(ps) / r0
                }
            };
            if grid_on {
                f = snap(f, 0.1);
            }
            let f = f.max(0.0);
            let mut s = Vec3::ONE;
            match d.handle {
                Handle::ScaleAxis(k) => s[k] = f,
                _ => {
                    for k in 0..3 {
                        if g.lock[k] {
                            s[k] = f;
                        }
                    }
                }
            }
            let m3 = frame * Mat3::from_diagonal(s) * frame.transpose();
            let m = Mat4::from_translation(d.pivot) * Mat4::from_mat3(m3) * Mat4::from_translation(-d.pivot);
            (m, (s * 100.0).into())
        }
    }
}

/// Nearest vertex (not moving) within 12 px of the pointer.
fn snap_target(st: &State, d: &Drag, pos: Pos2) -> Option<Vec3> {
    let pr = Proj::new(st);
    let s = st.scene.as_ref()?;
    let moving: HashMap<(usize, u32), ()> = d.parts.iter().flat_map(|p| p.raw.iter().map(move |&v| ((p.node, v), ()))).collect();
    let mut best: Option<(f32, Vec3)> = None;
    for n in st.visible_mesh_nodes() {
        let Some(base) = s.vbase[n] else { continue };
        let cnt = s.nodes[n].mesh.as_ref().map(|m| m.verts).unwrap_or(0);
        for k in 0..cnt {
            if moving.contains_key(&(n, k)) {
                continue;
            }
            let p = Vec3::from(s.vertices[base as usize + k as usize].pos);
            let Some(q) = pr.screen(p) else { continue };
            let dd = q.distance(pos);
            if dd < 12.0 && best.is_none_or(|(b, _)| dd < b) {
                best = Some((dd, p));
            }
        }
    }
    best.map(|b| b.1)
}

/// Write transformed preview positions into the render vertex buffer.
fn preview(st: &mut State, parts: &[Part], orig: &[Vec<Vec3>], xf: Mat4) {
    let State { scene, renderer, .. } = st;
    let Some(s) = scene.as_mut() else { return };
    for (p, o) in parts.iter().zip(orig) {
        let (mut lo, mut hi) = (usize::MAX, 0usize);
        for (k, &v) in p.raw.iter().enumerate() {
            let q = o[k];
            let t = xf.transform_point3(q);
            let i = p.base + v as usize;
            s.vertices[i].pos = (q + (t - q) * p.w[k]).into();
            lo = lo.min(i);
            hi = hi.max(i);
        }
        if lo <= hi {
            renderer.write_vertices(lo, &s.vertices[lo..=hi]);
        }
    }
    st.viewport_dirty = true;
}

/// Commit the previewed positions as ONE undo step. Returns false when nothing changed or the
/// core refused (the preview is then restored).
fn commit(st: &mut State, parts: &[Part], orig: &[Vec<Vec3>], label: &str) -> bool {
    let mut edits = Vec::new();
    let mut seen_mesh = std::collections::BTreeSet::new();
    let mut err = None;
    {
        let Some(s) = st.scene.as_ref() else { return false };
        let Some(doc) = s.doc.as_ref() else { return false };
        for p in parts {
            let Some(mi) = doc.nodes.get(p.node).and_then(|n| n.mesh) else { continue };
            if !seen_mesh.insert(mi) {
                continue; // instanced mesh: the first node's move wins
            }
            let inv = s.nodes[p.node].world.inverse();
            let moves: Vec<(u32, [f32; 3])> = p.raw.iter().map(|&v| (v, inv.transform_point3(Vec3::from(s.vertices[p.base + v as usize].pos)).into())).collect();
            match crate::mesh_api::set_positions(doc, p.node, &moves, label) {
                Ok(e) => edits.push(e),
                Err(e) => {
                    err = Some(e);
                    break;
                }
            }
        }
    }
    if let Some(e) = err {
        preview(st, parts, orig, Mat4::IDENTITY);
        st.status = format!("{label}: refused - {e}");
        st.gizmo.last = st.status.clone();
        return false;
    }
    if edits.is_empty() {
        return false;
    }
    let edit = if edits.len() == 1 { edits.pop().unwrap() } else { SceneEdit::Batch { label: label.to_string(), edits } };
    let ok = st.apply_edit(edit, None);
    if !ok {
        preview(st, parts, orig, Mat4::IDENTITY);
    }
    ok
}

fn label_for(mode: GMode, st: &State, parts: &[Part]) -> String {
    let n: usize = parts.iter().map(|p| p.selected).sum();
    let soft = if st.gizmo.soft { " (soft)" } else { "" };
    format!("{} {n} {}{soft}", mode.label(), if n == 1 { "vertex" } else { "vertices" })
}

/// Apply a numeric transform (Modify panel): move metres / rotate degrees / scale percent in the
/// current orientation around the current pivot, as one undo step.
pub fn apply_numeric(st: &mut State, mode: GMode) -> bool {
    let parts = parts(st);
    if parts.is_empty() {
        st.status = "Transform: select vertices, edges or faces first".into();
        return false;
    }
    let pivot = pivot_for(st, &parts);
    let ax = axes(st, &parts);
    let frame = Mat3::from_cols(ax[0], ax[1], ax[2]);
    let v = st.gizmo.num[mode as usize];
    let lock = st.gizmo.lock;
    let xf = match mode {
        GMode::Move => Mat4::from_translation(frame * Vec3::new(if lock[0] { v[0] } else { 0.0 }, if lock[1] { v[1] } else { 0.0 }, if lock[2] { v[2] } else { 0.0 })),
        GMode::Rotate => {
            let q = Quat::from_axis_angle(ax[2], v[2].to_radians()) * Quat::from_axis_angle(ax[1], v[1].to_radians()) * Quat::from_axis_angle(ax[0], v[0].to_radians());
            Mat4::from_translation(pivot) * Mat4::from_quat(q) * Mat4::from_translation(-pivot)
        }
        GMode::Scale => {
            let s = Vec3::new(v[0], v[1], v[2]) / 100.0;
            Mat4::from_translation(pivot) * Mat4::from_mat3(frame * Mat3::from_diagonal(s) * frame.transpose()) * Mat4::from_translation(-pivot)
        }
    };
    let orig = originals(st, &parts);
    preview(st, &parts, &orig, xf);
    let label = format!("{} (numeric)", label_for(mode, st, &parts));
    let ok = commit(st, &parts, &orig, &label);
    if ok {
        st.status = format!("{label}: done");
        st.gizmo.last = st.status.clone();
    }
    ok
}

fn originals(st: &State, parts: &[Part]) -> Vec<Vec<Vec3>> {
    let Some(s) = st.scene.as_ref() else { return vec![] };
    parts.iter().map(|p| p.raw.iter().map(|&v| Vec3::from(s.vertices[p.base + v as usize].pos)).collect()).collect()
}

// ------------------------------------------------------------------------------ keyboard

/// Gizmo keys; runs before the app's global shortcuts so Esc cancels a drag instead of
/// clearing the selection. W / E / R = move / rotate / scale, X / Y / Z toggle axis locks,
/// F5 / F6 / F7 = only X / Y / Z, F8 cycles the planes XY -> YZ -> ZX, O = soft selection.
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if st.drag_escape_pending(ctx) {
        return;
    }
    if ctx.egui_wants_keyboard_input() || !(st.selection.mode.is_sub() || st.axis.axis_mode) {
        return;
    }
    let k = |i: &mut egui::InputState, id| crate::keys::take(i, id);
    let mut set_mode = None;
    let mut lock_tog = [false; 3];
    let mut only = None;
    let (mut f8, mut soft) = (false, false);
    ctx.input_mut(|i| {
        if k(i, "tool.move") {
            set_mode = Some(GMode::Move);
        }
        if k(i, "tool.rotate") {
            set_mode = Some(GMode::Rotate);
        }
        if k(i, "tool.scale") {
            set_mode = Some(GMode::Scale);
        }
        for (n, key) in ["axis.x", "axis.y", "axis.z"].into_iter().enumerate() {
            lock_tog[n] = k(i, key);
        }
        for (n, key) in ["axis.only_x", "axis.only_y", "axis.only_z"].into_iter().enumerate() {
            if k(i, key) {
                only = Some(n);
            }
        }
        f8 = k(i, "axis.planes");
        soft = k(i, "tool.soft");
    });
    if set_mode.is_some() {
        // W / E / R also pick the Move / Rotate / Scale TOOL (plain drags transform)
        st.selmode.tool = crate::selected_mode::Tool::Transform;
    }
    let g = &mut st.gizmo;
    if let Some(m) = set_mode {
        g.mode = m;
    }
    for n in 0..3 {
        if lock_tog[n] {
            g.lock[n] = !g.lock[n];
            if !g.lock.iter().any(|x| *x) {
                g.lock = [true; 3];
            }
        }
    }
    if let Some(n) = only {
        g.lock = [n == 0, n == 1, n == 2];
    }
    if f8 {
        g.lock = match g.lock {
            [true, true, false] => [false, true, true],
            [false, true, true] => [true, false, true],
            _ => [true, true, false],
        };
    }
    if soft {
        g.soft = !g.soft;
    }
    if set_mode.is_some() || lock_tog.iter().any(|x| *x) || only.is_some() || f8 || soft {
        st.viewport_dirty = true;
    }
}

impl State {
    /// Esc during a gizmo drag: restore the preview, commit nothing (consumes the key).
    fn drag_escape_pending(&mut self, ctx: &egui::Context) -> bool {
        if self.gizmo.drag.is_none() {
            return false;
        }
        if ctx.input_mut(|i| crate::keys::take(i, "cancel")) {
            let d = self.gizmo.drag.take().unwrap();
            preview(self, &d.parts, &d.orig, Mat4::IDENTITY);
            self.status = format!("{} cancelled (Esc): nothing changed", d.handle.probe_name().replace("gizmo_", "drag "));
            self.gizmo.last = "cancelled".into();
        }
        true
    }
}

// ------------------------------------------------------------------------------- viewport

const HANDLE_PX: f32 = 80.0;

/// Pointer handling for the gizmo (call BEFORE the viewport's own camera / selection input):
/// hit-tests last frame's handle shapes, starts / updates / commits a drag. Returns true when
/// the gizmo owns the pointer this frame (the viewport then skips picking and rectangles).
///
/// There are also plain TOOL drags (Move / Rotate / Scale tool, no handle under the pointer):
/// Selected mode off = the element under the cursor (the selection is left alone), on = the
/// whole selection, wherever the drag starts. A press only becomes a drag after 4 px, so a
/// click still selects. Also the soft-radius knob and the extrude arrow.
pub fn input(st: &mut State, ui: &mut egui::Ui, rect: Rect) -> bool {
    if !st.selection.mode.is_sub() || st.scene.as_ref().is_none_or(|s| s.doc.is_none()) || crate::local_axis::axis_mode(st) {
        st.gizmo.drag = None;
        st.gizmo.handles.clear();
        st.gizmo.hot = None;
        st.gizmo.pending = None;
        return false;
    }
    let hover = ui.input(|i| i.pointer.hover_pos());
    let mut hot: Option<Handle> = st.gizmo.drag.as_ref().map(|d| d.handle);
    if st.gizmo.radius_drag.is_some() {
        hot = Some(Handle::SoftRadius);
    }
    if st.gizmo.extrude.is_some() {
        hot = Some(Handle::Extrude);
    }
    if hot.is_none() {
        if let Some(h) = hover.filter(|h| rect.contains(*h)) {
            let mut best: Option<(f32, Handle)> = None;
            for (hd, r, pts) in &st.gizmo.handles {
                let d = match hd {
                    Handle::Ring(_) | Handle::ScreenRing => pts.windows(2).map(|w| seg(h, w[0], w[1])).fold(f32::MAX, f32::min),
                    _ if r.contains(h) => r.center().distance(h) * 0.5,
                    _ => f32::MAX,
                };
                if d < 7.0 && best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, *hd));
                }
            }
            hot = best.map(|b| b.1);
        }
    }
    st.gizmo.hot = hot;
    let (pressed, down, released, pos, ctrl) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.interact_pos(), i.modifiers.command));
    let alt = ui.input(|i| i.modifiers.alt);
    let mut owns = st.gizmo.drag.is_some();
    // another click tool is armed: the click is theirs
    let picking = st.gizmo.picking_pivot || st.modify.pick.is_some() || st.selmode.armed.is_some() || st.axis.copy_pick || st.pivot.placing;
    if pressed && !alt && st.gizmo.drag.is_none() && !picking && !crate::modify_panel::busy(st) {
        match (hot, pos) {
            (Some(Handle::SoftRadius), Some(p)) => {
                let parts = parts(st);
                let pivot = pivot_for(st, &parts);
                let ps = Proj::new(st).screen(pivot).unwrap_or(p);
                st.gizmo.radius_drag = Some((st.gizmo.radius, p.distance(ps).max(4.0)));
                return true;
            }
            (Some(Handle::Extrude), Some(p)) => {
                start_extrude(st, p);
                return true;
            }
            (Some(h), Some(p)) if rect.contains(p) => {
                let parts = parts(st);
                if !parts.is_empty() {
                    start_drag(st, h, p, parts, String::new());
                    owns = true;
                }
            }
            (None, Some(p)) if rect.contains(p) && st.selmode.tool == crate::selected_mode::Tool::Transform => {
                if st.selmode.on {
                    if !parts(st).is_empty() {
                        st.gizmo.pending = Some((p, None, "the selection".into()));
                    }
                } else if let Some(h) = crate::subsel::hit(st, p) {
                    if let Some((_, _, vm)) = crate::selected_mode::hovered_element(st, h) {
                        let n: usize = vm.values().map(|v| v.len()).sum();
                        st.gizmo.pending = Some((p, Some(vm), format!("under the cursor, {n} raw vertices")));
                    }
                }
            }
            _ => {}
        }
    }
    // soft radius knob
    if let Some((r0, d0)) = st.gizmo.radius_drag {
        if let Some(p) = pos {
            let parts = parts(st);
            let pivot = pivot_for(st, &parts);
            if let Some(ps) = Proj::new(st).screen(pivot) {
                st.gizmo.radius = (r0 * p.distance(ps) / d0).clamp(0.001, 5.0);
                st.viewport_dirty = true;
            }
        }
        if !down {
            st.gizmo.radius_drag = None;
            st.status = format!("Soft radius {:.3} m (dragged)", st.gizmo.radius);
            st.gizmo.last_drag = st.status.clone();
        }
        return true;
    }
    // extrude arrow
    if st.gizmo.extrude.is_some() {
        update_extrude(st, pos, down, ctrl);
        return true;
    }
    // a tool press becomes a drag after 4 px; released before that = a plain click
    if let Some((p0, elem, what)) = st.gizmo.pending.take() {
        if !down {
            // click: the viewport's selection code handles it this frame
        } else if pos.is_some_and(|p| p.distance(p0) > 4.0) {
            let parts = match &elem {
                Some(vm) => std::sync::Arc::new(parts_from(st, vm).0),
                None => parts(st),
            };
            if !parts.is_empty() {
                let h = tool_handle(st);
                start_drag(st, h, p0, parts, what);
                owns = true;
            }
        } else {
            st.gizmo.pending = Some((p0, elem, what));
            return true;
        }
    }
    if let (Some(p), true) = (pos, st.gizmo.drag.is_some() && down) {
        let t0 = Instant::now();
        let d = st.gizmo.drag.take().unwrap();
        let (xf, v) = drag_xf(st, &d, p, ctrl);
        if xf != d.xf {
            preview(st, &d.parts, &d.orig, xf);
        }
        st.gizmo.drag = Some(Drag { xf, value: v, ..d });
        st.gizmo.drag_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    if released || (st.gizmo.drag.is_some() && !down) {
        if let Some(d) = st.gizmo.drag.take() {
            if d.xf != Mat4::IDENTITY {
                let mut label = label_for(st.gizmo.mode, st, &d.parts);
                if !d.what.is_empty() && !d.what.starts_with("the selection") {
                    label = format!("{label} (under the cursor)");
                }
                if commit(st, &d.parts, &d.orig, &label) {
                    st.status = format!("{label}: one undo step");
                    st.gizmo.last = format!("{label}: committed");
                }
                let v = d.value;
                st.gizmo.last_drag = format!("{:?} drag {} ({}): value [{:.4}, {:.4}, {:.4}], pivot ({:.4}, {:.4}, {:.4})", d.handle, label, d.what, v[0], v[1], v[2], d.pivot.x, d.pivot.y, d.pivot.z);
            }
            owns = true;
        }
    }
    owns || (hot.is_some() && (pressed || down))
}

/// The handle a plain tool drag uses: Move follows the axis locks (one free axis = along it,
/// two = in their plane, three = the screen plane); Rotate / Scale = [`Handle::Tool`].
fn tool_handle(st: &State) -> Handle {
    let free: Vec<usize> = (0..3).filter(|&k| st.gizmo.lock[k]).collect();
    match st.gizmo.mode {
        // in an orthographic view a plain Move drag runs in the view plane (the
        // locks then zero the locked components), so it never needs the depth axis
        GMode::Move if st.cam.ortho && free.len() != 1 => Handle::Free,
        GMode::Move => match free.len() {
            1 => Handle::Axis(free[0]),
            2 => Handle::Plane((0..3).find(|k| !free.contains(k)).unwrap_or(2)),
            _ => Handle::Free,
        },
        _ => Handle::Tool,
    }
}

fn start_drag(st: &mut State, h: Handle, p: Pos2, parts: std::sync::Arc<Vec<Part>>, what: String) {
    let pivot = pivot_for(st, &parts);
    let ax = axes(st, &parts);
    let (o, dir) = ray(st, p);
    let view = view_dir(st);
    let n = match h {
        Handle::Axis(k) => axis_plane(ax[k], view),
        Handle::Plane(k) | Handle::Ring(k) => ax[k],
        _ => -view,
    };
    let hit0 = plane_hit(o, dir, pivot, n).unwrap_or(pivot);
    let orig = originals(st, &parts);
    st.gizmo.drag = Some(Drag { handle: h, pivot, axes: ax, hit0, px0: p, parts, orig, xf: Mat4::IDENTITY, value: [0.0; 3], what });
}

// ---------------------------------------------------------------------- extrude arrow

/// A transform that runs without a held button (`modal.rs`).
pub struct ModalDrag {
    parts: std::sync::Arc<Vec<Part>>,
    orig: Vec<Vec<Vec3>>,
}

pub struct ModalIn {
    pub mode: GMode,
    /// (axis, true = the plane without it)
    pub axis: Option<(usize, bool)>,
    pub p0: Pos2,
    pub p: Pos2,
    pub typed: Option<f32>,
    pub ctrl: bool,
}

/// The selection, its pivot and the gizmo axes; None when nothing is selected.
pub fn modal_start(st: &mut State, _p: Pos2) -> Option<(ModalDrag, Vec3, [Vec3; 3])> {
    let parts = parts(st);
    if parts.is_empty() {
        return None;
    }
    let (pivot, ax, orig) = (pivot_for(st, &parts), axes(st, &parts), originals(st, &parts));
    Some((ModalDrag { parts, orig }, pivot, ax))
}

pub fn modal_preview(st: &mut State, d: &ModalDrag, xf: Mat4) {
    preview(st, &d.parts, &d.orig, xf);
}

pub fn modal_commit(st: &mut State, d: ModalDrag, mode: GMode) -> bool {
    let label = label_for(mode, st, &d.parts);
    let ok = commit(st, &d.parts, &d.orig, &label);
    if ok {
        st.gizmo.last = format!("{label}: committed");
    }
    ok
}

/// Transform (display space) and its value (metres / degrees / factors) for a pointer that went
/// from `p0` to `p`, or for the typed number.
pub fn modal_xf(st: &State, pivot: Vec3, ax: [Vec3; 3], i: &ModalIn) -> (Mat4, [f32; 3]) {
    let free = |k: usize| i.axis.is_none_or(|(a, plane)| (a == k) != plane);
    let first = (0..3).find(|&k| free(k)).unwrap_or(0);
    let frame = Mat3::from_cols(ax[0], ax[1], ax[2]);
    let around = |m: Mat4| Mat4::from_translation(pivot) * m * Mat4::from_translation(-pivot);
    let view = view_dir(st);
    let centre = Proj::new(st).screen(pivot).unwrap_or(st.viewport_rect.center());
    match i.mode {
        GMode::Move => {
            let mut c = Vec3::ZERO;
            if let Some(v) = i.typed {
                c[first] = v;
            } else {
                let n = match i.axis {
                    Some((k, false)) => axis_plane(ax[k], view),
                    Some((k, true)) if !st.cam.ortho && ax[k].dot(view).abs() > 0.05 => ax[k],
                    _ => -view,
                };
                let hit = |p: Pos2| {
                    let (o, d) = ray(st, p);
                    plane_hit(o, d, pivot, n)
                };
                if let (Some(a), Some(b)) = (hit(i.p0), hit(i.p)) {
                    c = frame.transpose() * (b - a);
                }
                for k in 0..3 {
                    if !free(k) {
                        c[k] = 0.0;
                    } else if st.gizmo.snap_grid ^ i.ctrl {
                        c[k] = snap(c[k], st.gizmo.grid);
                    }
                }
            }
            (Mat4::from_translation(frame * c), c.into())
        }
        GMode::Rotate => {
            let axis = match i.axis {
                Some((k, _)) => ax[k],
                None => -view,
            };
            let ang = i.typed.unwrap_or_else(|| {
                let (a, b) = (i.p0 - centre, i.p - centre);
                // counter-clockwise on screen (y points down)
                let d = -(b.angle() - a.angle()).to_degrees();
                let d = (d + 540.0).rem_euclid(360.0) - 180.0;
                let d = if axis.dot(-view) < 0.0 { -d } else { d };
                if st.gizmo.snap_angle ^ i.ctrl { snap(d, st.gizmo.angle) } else { d }
            });
            if ang == 0.0 {
                return (Mat4::IDENTITY, [0.0; 3]);
            }
            (around(Mat4::from_quat(Quat::from_axis_angle(axis, ang.to_radians()))), [ang, 0.0, 0.0])
        }
        GMode::Scale => {
            let f = i.typed.unwrap_or_else(|| {
                let v = i.p.distance(centre) / i.p0.distance(centre).max(8.0);
                if st.gizmo.snap_grid ^ i.ctrl { snap(v, 0.1) } else { v }
            });
            let mut s = Vec3::ONE;
            for k in 0..3 {
                if free(k) {
                    s[k] = f;
                }
            }
            if s == Vec3::ONE {
                return (Mat4::IDENTITY, s.into());
            }
            (around(Mat4::from_mat3(frame * Mat3::from_diagonal(s) * frame.transpose())), s.into())
        }
    }
}

/// Extrude that follows the mouse: the extrude arrow's drag without its handle.
pub fn extrude_begin(st: &mut State, p: Pos2) -> bool {
    let shown = std::mem::replace(&mut st.gizmo.extrude_handle, true);
    let any = !extrude_faces(st).is_empty();
    if any {
        start_extrude(st, p);
    }
    st.gizmo.extrude_handle = shown;
    st.gizmo.extrude.is_some()
}

pub fn extrude_follow(st: &mut State, p: Pos2, typed: Option<f32>, ctrl: bool) -> f32 {
    if let (Some(v), Some(e)) = (typed, st.gizmo.extrude.as_mut()) {
        // the pointer position that gives the typed distance
        let q = e.px0 + e.sdir * (v * e.px_per_m);
        update_extrude(st, Some(q), true, false);
    } else {
        update_extrude(st, Some(p), true, ctrl);
    }
    st.gizmo.extrude.as_ref().map(|e| e.dist).unwrap_or(0.0)
}

pub fn extrude_end(st: &mut State, ok: bool) {
    if ok {
        update_extrude(st, None, false, false);
    } else {
        st.gizmo.extrude = None;
    }
    st.viewport_dirty = true;
}

/// Faces selected for the extrude arrow: (node, core faces) per node with faces at Polygon /
/// Element level, Selected mode on or off (the arrow sits on the selection).
fn extrude_faces(st: &State) -> Vec<(NodeId, std::collections::BTreeSet<u32>)> {
    if !st.selection.mode.uses_faces() || !st.gizmo.extrude_handle {
        return vec![];
    }
    st.selection.faces.iter().filter(|(_, f)| !f.is_empty()).map(|(&n, f)| (n, f.clone())).collect()
}

/// Display-space centre and average normal of the selected faces.
fn extrude_frame(st: &State) -> Option<(Vec3, Vec3)> {
    let s = st.scene.as_ref()?;
    let doc = s.doc.as_ref()?;
    let (mut c, mut nrm, mut k) = (Vec3::ZERO, Vec3::ZERO, 0usize);
    for (n, fs) in extrude_faces(st) {
        let (Some(base), Some(m)) = (s.vbase.get(n).copied().flatten(), crate::selection::node_mesh(doc, n)) else { continue };
        let det = Mat3::from_mat4(s.nodes[n].world).determinant().signum();
        for &f in &fs {
            let Some(t) = m.indices.get(f as usize * 3..f as usize * 3 + 3) else { continue };
            let p: Vec<Vec3> = t.iter().map(|&i| Vec3::from(s.vertices[base as usize + i as usize].pos)).collect();
            c += (p[0] + p[1] + p[2]) / 3.0;
            nrm += (p[1] - p[0]).cross(p[2] - p[0]) * det;
            k += 1;
        }
    }
    (k > 0).then(|| (c / k as f32, nrm.normalize_or(Vec3::Y)))
}

fn start_extrude(st: &mut State, p: Pos2) {
    let Some((origin, normal)) = extrude_frame(st) else { return };
    let faces = extrude_faces(st);
    let pr = Proj::new(st);
    let upp = st.cam.world_per_px(pr.depth(origin).max(1e-4), st.viewport_rect.height());
    let (po, tip) = (pr.screen(origin).unwrap_or(p), pr.screen(origin + normal * upp * 100.0).unwrap_or(p));
    let (sdir, px_per_m) = if po.distance(tip) > 12.0 {
        ((tip - po).normalized(), po.distance(tip) / (upp * 100.0))
    } else {
        // the normal points at the camera: drag up = out
        (Vec2::new(0.0, -1.0), 1.0 / upp)
    };
    st.gizmo.extrude = Some(ExtrudeDrag { origin, normal, px0: p, sdir, px_per_m, dist: 0.0, faces, preview_dist: f32::NAN, previews: Vec::new(), preview_ms: 0.0, previews_built: 0 });
}

fn update_extrude(st: &mut State, pos: Option<Pos2>, down: bool, ctrl: bool) {
    let Some(mut e) = st.gizmo.extrude.take() else { return };
    if let Some(p) = pos {
        let mut v = (p - e.px0).dot(e.sdir) / e.px_per_m.max(1e-6);
        if st.gizmo.snap_grid ^ ctrl {
            v = snap(v, st.gizmo.grid);
        }
        e.dist = v;
        st.viewport_dirty = true;
        if !((e.dist - e.preview_dist).abs() < 0.0005) && e.dist.abs() > 1e-5 {
            let t0 = Instant::now();
            e.previews = build_extrude_preview(st, &e.faces, e.dist);
            e.preview_dist = e.dist;
            e.preview_ms = e.preview_ms.max(t0.elapsed().as_secs_f64() * 1000.0);
            e.previews_built += 1;
            let (mut lo, mut hi, mut nt) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN), 0usize);
            for (pts, tris) in &e.previews {
                nt += tris.len();
                for t in tris {
                    for &i in t {
                        lo = lo.min(pts[i as usize]);
                        hi = hi.max(pts[i as usize]);
                    }
                }
            }
            st.gizmo.last_drag = format!("extrude preview at {:.4} m: {nt} triangles, bounds {lo:?} .. {hi:?}", e.dist);
        }
    }
    if down {
        st.gizmo.extrude = Some(e);
        return;
    }
    // release: ONE extrude of the dragged distance (worker thread, one undo step)
    st.gizmo.last_drag = format!("extrude handle: distance {:.4} m ({} core previews, slowest {:.1} ms)", e.dist, e.previews_built, e.preview_ms);
    if e.dist.abs() > 1e-5 {
        st.modify.extrude_dist = e.dist;
        crate::modify_panel::run_selection(st, crate::modify_panel::Op::Extrude);
    } else {
        st.status = "Extrude handle: no distance (nothing changed)".into();
    }
}

fn paint_extrude(st: &State, painter: &egui::Painter, handles: &mut Vec<(Handle, Rect, Vec<Pos2>)>) {
    let pr = Proj::new(st);
    if let Some(e) = &st.gizmo.extrude {
        let mut mesh = egui::Mesh::default();
        let fill = Color32::from_rgba_unmultiplied(0x5C, 0xE1, 0xE6, 70);
        for (pa, tris) in &e.previews {
            for tri in tris.iter().take(30_000) {
                let q: Vec<Pos2> = tri.iter().filter_map(|&i| pr.screen(pa[i as usize])).collect();
                if q.len() < 3 {
                    continue;
                }
                let i0 = mesh.vertices.len() as u32;
                for x in &q {
                    mesh.colored_vertex(*x, fill);
                }
                mesh.add_triangle(i0, i0 + 1, i0 + 2);
                // separate segments: a closed path's miter joins spike out of sliver triangles
                let st_ = Stroke::new(1.0, crate::theme::fit(Color32::from_rgb(0x5C, 0xE1, 0xE6)));
                for k in 0..3 {
                    painter.line_segment([q[k], q[(k + 1) % 3]], st_);
                }
            }
        }
        painter.add(egui::Shape::mesh(mesh));
    }
    let Some((origin, normal)) = st.gizmo.extrude.as_ref().map(|e| (e.origin + e.normal * e.dist, e.normal)).or_else(|| extrude_frame(st)) else { return };
    let Some(po) = pr.screen(origin) else { return };
    let upp = st.cam.world_per_px(pr.depth(origin).max(1e-4), st.viewport_rect.height());
    let Some(tip) = pr.screen(origin + normal * upp * 120.0) else { return };
    let d = tip - po;
    if d.length() < 12.0 {
        return;
    }
    let base = po + d * 0.62;
    let hot = st.gizmo.hot == Some(Handle::Extrude) || st.gizmo.extrude.is_some();
    let c = if hot { crate::theme::fit(Color32::from_rgb(0xFF, 0xE0, 0x6A)) } else { crate::theme::fit(Color32::from_rgb(0x5C, 0xE1, 0xE6)) };
    painter.add(egui::Shape::dashed_line(&[base, tip], Stroke::new(2.0, c), 5.0, 3.0));
    painter.circle_filled(tip, if hot { 7.0 } else { 5.5 }, c);
    let txt = match &st.gizmo.extrude {
        Some(e) => format!("Extrude {:+.4} m · release applies (one undo step)", e.dist),
        None => "Extrude".into(),
    };
    crate::subsel::tag(painter, tip + d.normalized() * 10.0 + Vec2::new(6.0, 0.0), Align2::LEFT_CENTER, &txt, c);
    let r = Rect::from_center_size(tip, Vec2::splat(16.0));
    crate::ui_script::probe("extrude_handle", r);
    handles.push((Handle::Extrude, r, vec![]));
}

/// Draw the soft-selection gradient, the gizmo handles and the drag read-out (call after the
/// scene image and the selection overlay are painted). Stores the handle shapes for the next
/// frame's hit test and registers them as `ui_script` probes.
pub fn paint(st: &mut State, ui: &mut egui::Ui, rect: Rect) {
    st.gizmo.handles.clear();
    if !st.selection.mode.is_sub() || st.scene.as_ref().is_none_or(|s| s.doc.is_none()) || crate::local_axis::axis_mode(st) {
        return;
    }
    let parts = parts(st);
    // while an element under the cursor is dragged (Selected mode off) its weights are shown
    let shown = st.gizmo.drag.as_ref().map(|d| d.parts.clone()).unwrap_or_else(|| parts.clone());
    soft_gradient(st, ui, rect, &shown);
    if parts.is_empty() && st.gizmo.drag.is_none() {
        return;
    }
    let pr = Proj::new(st);
    let pivot = match &st.gizmo.drag {
        Some(d) => d.pivot,
        None => pivot_for(st, &parts),
    };
    let ax = st.gizmo.drag.as_ref().map(|d| d.axes).unwrap_or_else(|| axes(st, &parts));
    let Some(po) = pr.screen(pivot) else { return };
    if !rect.expand(40.0).contains(po) {
        return;
    }
    let painter = ui.painter_at(rect);
    let cols = crate::theme::axes();
    let hl = crate::theme::fit(Color32::from_rgb(0xFF, 0xE0, 0x6A));
    // world units per pixel near the pivot (for ring radius)
    let upp = {
        let d = pr.depth(pivot).max(1e-4);
        st.cam.world_per_px(d, rect.height())
    };
    let dirs: Vec<Option<Vec2>> = ax.iter().map(|a| pr.screen(pivot + *a * upp * HANDLE_PX).map(|e| e - po)).collect();
    let mode = st.gizmo.mode;
    let mut handles: Vec<(Handle, Rect, Vec<Pos2>)> = Vec::new();
    let ring = |axis: Vec3, r: f32| -> Vec<Pos2> {
        let (u, v) = axis.any_orthonormal_pair();
        (0..=64)
            .filter_map(|i| {
                let t = i as f32 / 64.0 * std::f32::consts::TAU;
                pr.screen(pivot + (u * t.cos() + v * t.sin()) * r)
            })
            .collect()
    };
    match mode {
        GMode::Move => {
            for k in 0..3 {
                let Some(d) = dirs[k] else { continue };
                if d.length() < 4.0 {
                    continue;
                }
                handles.push((Handle::Axis(k), Rect::from_center_size(po + d * 0.85, Vec2::splat(16.0)), vec![po, po + d]));
            }
            for k in 0..3 {
                let (a, b) = ((k + 1) % 3, (k + 2) % 3);
                let (Some(da), Some(db)) = (dirs[a], dirs[b]) else { continue };
                // an orthographic view shows only the plane it looks at
                if da.length() < 4.0 || db.length() < 4.0 {
                    continue;
                }
                let c = po + (da + db) * 0.3;
                handles.push((Handle::Plane(k), Rect::from_center_size(c, Vec2::splat(14.0)), vec![po + da * 0.3, po + (da + db) * 0.3, po + db * 0.3]));
            }
            handles.push((Handle::Free, Rect::from_center_size(po, Vec2::splat(14.0)), vec![]));
        }
        GMode::Rotate => {
            let r = upp * HANDLE_PX * 0.9;
            for k in 0..3 {
                // in an orthographic view a ring around an in-plane axis is a line
                if st.cam.ortho && ax[k].dot(view_dir(st)).abs() < 0.2 {
                    continue;
                }
                let pts = ring(ax[k], r);
                if pts.len() > 2 {
                    handles.push((Handle::Ring(k), Rect::from_points(&pts), pts));
                }
            }
            let pts = ring(view_dir(st), r * 1.25);
            if pts.len() > 2 {
                handles.push((Handle::ScreenRing, Rect::from_points(&pts), pts));
            }
        }
        GMode::Scale => {
            for k in 0..3 {
                let Some(d) = dirs[k] else { continue };
                if d.length() < 4.0 {
                    continue;
                }
                handles.push((Handle::ScaleAxis(k), Rect::from_center_size(po + d, Vec2::splat(14.0)), vec![po, po + d]));
            }
            handles.push((Handle::ScaleAll, Rect::from_center_size(po, Vec2::splat(16.0)), vec![]));
        }
    }
    let hot = st.gizmo.hot;
    let lockc = |k: usize| if st.gizmo.lock[k] { cols[k] } else { cols[k].gamma_multiply(0.35) };
    for (hd, r, pts) in &handles {
        let is_hot = hot == Some(*hd);
        match *hd {
            Handle::Axis(k) => {
                let c = if is_hot { hl } else { lockc(k) };
                painter.line_segment([pts[0], pts[1]], Stroke::new(if is_hot { 3.0 } else { 2.0 }, c));
                let d = (pts[1] - pts[0]).normalized();
                let n = Vec2::new(-d.y, d.x);
                painter.add(egui::Shape::convex_polygon(vec![pts[1] + d * 10.0, pts[1] + n * 5.0, pts[1] - n * 5.0], c, Stroke::NONE));
                painter.text(pts[1] + d * 18.0, Align2::CENTER_CENTER, ["X", "Y", "Z"][k], FontId::proportional(crate::theme::pt(11.0)), c);
            }
            Handle::Plane(k) => {
                let c = if is_hot { hl } else { cols[k] };
                let mut poly = pts.clone();
                poly.insert(0, po);
                painter.add(egui::Shape::convex_polygon(poly, c.gamma_multiply(if is_hot { 0.55 } else { 0.25 }), Stroke::new(1.0, c)));
            }
            Handle::Free => {
                painter.rect_stroke(*r, 2.0, Stroke::new(if is_hot { 2.5 } else { 1.5 }, if is_hot { hl } else { crate::theme::STRONG() }), egui::StrokeKind::Inside);
            }
            Handle::Ring(k) => {
                painter.add(egui::Shape::line(pts.clone(), Stroke::new(if is_hot { 3.0 } else { 1.8 }, if is_hot { hl } else { lockc(k) })));
            }
            Handle::ScreenRing => {
                painter.add(egui::Shape::line(pts.clone(), Stroke::new(if is_hot { 2.5 } else { 1.2 }, if is_hot { hl } else { Color32::from_gray(200) })));
            }
            Handle::ScaleAxis(k) => {
                let c = if is_hot { hl } else { lockc(k) };
                painter.line_segment([pts[0], pts[1]], Stroke::new(2.0, c));
                painter.rect_filled(Rect::from_center_size(pts[1], Vec2::splat(if is_hot { 11.0 } else { 9.0 })), 1.0, c);
            }
            Handle::ScaleAll => {
                painter.rect_filled(r.shrink(2.0), 2.0, if is_hot { hl } else { Color32::from_gray(220) });
            }
            Handle::Tool | Handle::SoftRadius | Handle::Extrude => {}
        }
        let probe = match hd {
            // a point ON the ring (an eighth of the way round)
            Handle::Ring(_) | Handle::ScreenRing => Rect::from_center_size(pts[pts.len() / 8], Vec2::splat(4.0)),
            _ => *r,
        };
        crate::ui_script::probe(&hd.probe_name(), probe);
    }
    // soft radius ring + knob (drag the knob to change the radius)
    if st.gizmo.soft {
        let rpx = st.gizmo.radius / upp.max(1e-9);
        if rpx > 6.0 && rpx < 4000.0 {
            let pts: Vec<Pos2> = (0..=72).map(|i| {
                let t = i as f32 / 72.0 * std::f32::consts::TAU;
                po + Vec2::new(t.cos(), t.sin()) * rpx
            }).collect();
            let hot_r = st.gizmo.hot == Some(Handle::SoftRadius) || st.gizmo.radius_drag.is_some();
            let c = if hot_r { hl } else { crate::theme::fit(Color32::from_rgb(0xFF, 0x9A, 0x3C)) };
            painter.add(egui::Shape::dashed_line(&pts, Stroke::new(if hot_r { 2.0 } else { 1.2 }, c), 6.0, 4.0));
            let knob = po + Vec2::new(rpx, 0.0);
            painter.circle_filled(knob, if hot_r { 6.5 } else { 5.0 }, c);
            crate::subsel::tag(&painter, knob + Vec2::new(9.0, 0.0), Align2::LEFT_CENTER, &format!("soft {:.3} m", st.gizmo.radius), c);
            let r = Rect::from_center_size(knob, Vec2::splat(14.0));
            crate::ui_script::probe("soft_radius_handle", r);
            handles.push((Handle::SoftRadius, r, vec![]));
        }
    }
    paint_extrude(st, &painter, &mut handles);
    st.gizmo.handles = handles;
    // read-out while dragging
    if let Some(d) = &st.gizmo.drag {
        let v = d.value;
        let txt = match mode {
            GMode::Move => format!("Move  X {:+.4}  Y {:+.4}  Z {:+.4} m   ·   Esc cancels", v[0], v[1], v[2]),
            GMode::Rotate => format!("Rotate  {:+.1}°   ·   Esc cancels", v.iter().copied().find(|x| *x != 0.0).unwrap_or(0.0)),
            GMode::Scale => format!("Scale  X {:.0}%  Y {:.0}%  Z {:.0}%   ·   Esc cancels", v[0], v[1], v[2]),
        };
        let g = painter.layout_no_wrap(txt, FontId::proportional(crate::theme::pt(12.0)), crate::theme::STRONG());
        let mut at = po + Vec2::new(18.0, -HANDLE_PX - 24.0);
        at.x = at.x.min(rect.right() - g.size().x - 12.0).max(rect.left() + 8.0);
        at.y = at.y.max(rect.top() + if st.views.quad { 8.0 } else { 84.0 });
        let r = Rect::from_min_size(at, g.size()).expand(5.0);
        painter.rect_filled(r, 4.0, crate::theme::float_bg(230));
        painter.galley(at, g, crate::theme::STRONG());
    }
}

fn seg(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t).distance(p)
}

/// Viewport click while "pick pivot" is armed: the pivot goes to the vertex / surface point
/// under the cursor.
pub fn pick_pivot(st: &mut State, pos: Pos2) {
    st.gizmo.picking_pivot = false;
    let (o, d) = ray(st, pos);
    let p = st.scene.as_ref().and_then(|s| s.pick_face(o, d, &st.vis)).map(|(_, _, t)| o + d * t);
    let v = match crate::subsel::hit(st, pos) {
        Some(crate::subsel::Hover::Vertex(n, v)) => st.scene.as_ref().and_then(|s| s.vbase[n].map(|b| Vec3::from(s.vertices[b as usize + v as usize].pos))),
        _ => None,
    };
    match v.or(p) {
        Some(q) => {
            st.gizmo.pivot_point = Some(q);
            let q = crate::axes::show(q);
            st.status = format!("Pivot picked at ({:.3}, {:.3}, {:.3})", q.x, q.y, q.z);
        }
        None => st.status = "Pick pivot: nothing under the cursor".into(),
    }
}

// ------------------------------------------------------------------------- soft gradient

/// Soft-selection weights as a colour gradient on the faces they touch (back faces culled).
fn soft_gradient(st: &mut State, ui: &mut egui::Ui, rect: Rect, parts: &[Part]) {
    if !st.gizmo.soft || parts.is_empty() {
        return;
    }
    let t0 = Instant::now();
    let pr = Proj::new(st);
    let Some(s) = st.scene.as_ref() else { return };
    let Some(doc) = s.doc.as_ref() else { return };
    let mut mesh = egui::Mesh::default();
    let mut budget = 60_000usize;
    for p in parts {
        let Some(m) = crate::selection::node_mesh(doc, p.node) else { continue };
        let w: BTreeMap<u32, f32> = p.raw.iter().copied().zip(p.w.iter().copied()).collect();
        let wt = |i: u32| w.get(&i).copied().unwrap_or(0.0);
        for t in m.indices.chunks_exact(3) {
            if budget == 0 {
                break;
            }
            if t.iter().all(|i| !w.contains_key(i)) {
                continue;
            }
            let ps: Vec<Vec3> = t.iter().map(|&i| Vec3::from(s.vertices[p.base + i as usize].pos)).collect();
            let nrm = Vec3::from(s.vertices[p.base + t[0] as usize].nrm) + Vec3::from(s.vertices[p.base + t[1] as usize].nrm) + Vec3::from(s.vertices[p.base + t[2] as usize].nrm);
            if !pr.facing((ps[0] + ps[1] + ps[2]) / 3.0, nrm) {
                continue;
            }
            let qs: Vec<Pos2> = ps.iter().filter_map(|q| pr.screen(*q)).collect();
            if qs.len() < 3 {
                continue;
            }
            budget -= 1;
            let i0 = mesh.vertices.len() as u32;
            for (k, q) in qs.iter().enumerate() {
                mesh.colored_vertex(*q, gradient(wt(t[k])));
            }
            mesh.add_triangle(i0, i0 + 1, i0 + 2);
        }
    }
    ui.painter_at(rect).add(egui::Shape::mesh(mesh));
    st.gizmo.gradient_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
}

/// Weight colour: low = blue, 0.5 = yellow, 1 = red, translucent. The opacity also
/// follows the weight and a vertex the soft selection does not move (weight 0) is fully
/// transparent, so the colour fades smoothly into the surface across each triangle instead of
/// ending in a hard-edged blue band (batch 49 coloured weight-0 corners solid blue).
pub fn gradient(w: f32) -> Color32 {
    if w <= 0.0 {
        return Color32::TRANSPARENT;
    }
    let w = w.clamp(0.0, 1.0);
    let (r, g, b) = if w < 0.5 {
        let t = w / 0.5;
        (40.0 + t * 215.0, 90.0 + t * 140.0, 255.0 - t * 215.0)
    } else {
        let t = (w - 0.5) / 0.5;
        (255.0, 230.0 - t * 170.0, 40.0)
    };
    let a = 40.0 + 120.0 * w.sqrt();
    Color32::from_rgba_unmultiplied(r as u8, g as u8, b as u8, a as u8)
}

/// One-line state for `dump`.
pub fn dump(st: &State) -> String {
    let g = &st.gizmo;
    format!(
        "gizmo {:?}/{:?} lock {:?} soft {} r {:.3} snap grid {} angle {} vertex {} pivot {:?} helper {} dragging {} last {:?}; last drag {:?}",
        g.mode, g.orient, g.lock, g.soft, g.radius, g.snap_grid, g.snap_angle, g.snap_vertex, g.pivot_point.map(|p| [p.x, p.y, p.z]), g.pivot_helper, g.drag.is_some(), g.last, g.last_drag
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(snap(0.026, 0.01), 0.03);
        assert_eq!(snap(-14.0, 15.0), -15.0);
        let p = plane_hit(Vec3::new(0.0, 5.0, 0.0), -Vec3::Y, Vec3::ZERO, Vec3::Y).unwrap();
        assert!(p.length() < 1e-6);
        // the axis plane contains the axis and faces the viewer
        let n = axis_plane(Vec3::X, Vec3::new(0.0, 0.0, -1.0));
        assert!(n.dot(Vec3::X).abs() < 1e-6 && n.z.abs() > 0.99);
        assert_eq!(gradient(1.0).r(), gradient(1.0).r());
        assert!(gradient(0.01).b() > gradient(1.0).b());
        // an unmoved vertex is transparent (smooth fade, no hard blue band)
        assert_eq!(gradient(0.0), Color32::TRANSPARENT);
        assert!(gradient(0.1).a() < gradient(0.9).a());
    }
}
