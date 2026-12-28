//! Reference images (blueprints) in the views.
//!
//! * Each orthographic view's header has a "Ref" menu: "Reference image…" loads a PNG / JPEG /
//!   DDS into that view; an image file dropped on a view does the same.
//! * A view that shows images gets a control strip at its top: which image, opacity, behind /
//!   in front of the model, show / hide, lock, Fit to the car's length / width / height,
//!   Calibrate (click two points on the image, type the real distance), the list, remove.
//! * Unlocked images have handles: the centre square moves, the corner squares scale (about the
//!   centre), the round knob above turns it. One undo step per drag.
//! * The "Reference images" window lists every image (per view + free planes in the 3D views)
//!   with show / lock / remove and typed placement for free planes.
//!
//! Images are project data through `parity_api` (journaled, saved, undoable), drawn by the
//! renderer's reference-image pass (`renderer/refimage.rs`), and never part of an export.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use glam::Vec3;

use crate::app::State;
use upfit_scene::edit::SceneEdit;
use crate::parity_api::{self as api, RefImg};
use crate::renderer::refimage::RefQuad;
use crate::theme::{ACCENT, ORANGE, TEXT, TEXT_DIM};
use crate::views::ViewKind;

#[derive(Clone, Copy, Debug, PartialEq)]
enum DragKind {
    Move,
    /// corner index 0..3 (TL, TR, BR, BL)
    Scale(usize),
    Rotate,
}

#[derive(Clone, Debug)]
struct Drag {
    kind: DragKind,
    pane: usize,
    start: Pos2,
    before: RefImg,
}

#[derive(Clone, Debug, Default)]
pub struct Calib {
    pub id: u64,
    /// picked points on the image plane (display space)
    pub pts: Vec<Vec3>,
    pub dist: String,
}

#[derive(Default)]
pub struct RefUi {
    /// image the strips / handles / window act on
    pub sel: Option<u64>,
    /// live placement while a handle or the opacity slider is dragged (committed on release)
    pub preview: Option<RefImg>,
    drag: Option<Drag>,
    pub calib: Option<Calib>,
    pub window: bool,
    /// strips folded to a chip, per view key
    folded: std::collections::BTreeSet<String>,
    /// decoded sizes by content hash (failures remembered as None)
    decoded: HashMap<u64, Option<[u32; 2]>>,
    cli_done: bool,
}

// ------------------------------------------------------------------------------------ data

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// Every image with the live preview applied.
pub fn images(st: &State) -> Vec<RefImg> {
    let Some(d) = doc(st) else { return vec![] };
    let mut v = api::ref_images(d);
    if let Some(p) = &st.refimg.preview {
        if let Some(s) = v.iter_mut().find(|i| i.id == p.id) {
            *s = p.clone();
        }
    }
    v
}

/// Does pane kind `k` show image `img`?
fn shows(k: ViewKind, img: &RefImg) -> bool {
    match &img.view {
        Some(v) => ViewKind::parse(v) == Some(k),
        None => matches!(k, ViewKind::Perspective | ViewKind::User),
    }
}

/// Image axes (across, up) in display space.
fn axes(img: &RefImg, right: Vec3, up: Vec3) -> (Vec3, Vec3) {
    if img.view.is_none() {
        let q = api::plane_quat(img.rot);
        return (q * Vec3::X, q * Vec3::Y);
    }
    let (s, c) = img.rot[0].to_radians().sin_cos();
    (right * c + up * s, up * c - right * s)
}

/// The fixed screen basis (right, up, forward) of a view kind (free planes: world X / Y / -Z).
fn view_basis(k: Option<ViewKind>) -> (Vec3, Vec3, Vec3) {
    match k.and_then(|k| k.basis()) {
        Some((f, u)) => (f.cross(u).normalize(), u, f),
        None => (Vec3::X, Vec3::Y, -Vec3::Z),
    }
}

fn img_basis(img: &RefImg) -> (Vec3, Vec3, Vec3) {
    view_basis(img.view.as_deref().and_then(ViewKind::parse))
}

/// Corners TL, TR, BR, BL in display space.
pub fn corners(img: &RefImg) -> [Vec3; 4] {
    let (r, u, _) = img_basis(img);
    let (a, b) = axes(img, r, u);
    let c = Vec3::from(img.center);
    let (hw, hh) = (img.width * 0.5, img.height() * 0.5);
    [c - a * hw + b * hh, c + a * hw + b * hh, c + a * hw - b * hh, c - a * hw - b * hh]
}

/// The reference quads of the pane being rendered (`st.views.loaded`).
pub fn quads(st: &State) -> Vec<RefQuad> {
    let k = st.views.panes[st.views.loaded].kind;
    let sc = st.scene.as_ref().map(|s| (s.min + s.max) * 0.5).unwrap_or(Vec3::ZERO);
    let f = st.cam.forward();
    images(st)
        .into_iter()
        .filter(|i| i.visible && shows(k, i) && st.renderer.ref_image_loaded(i.hash))
        .map(|i| {
            let mut c = corners(&i);
            if i.view.is_some() {
                // a view image sits in the plane through the scene centre (inside the clip range)
                let c0 = Vec3::from(i.center);
                let shift = f * f.dot(sc - c0);
                c = c.map(|p| p + shift);
            }
            if i.flip {
                // mirrored left / right: the texture's left edge goes to the right
                c = [c[1], c[0], c[3], c[2]];
            }
            RefQuad { key: i.hash, corners: c, opacity: i.opacity, front: i.front, highlight: st.refimg.sel == Some(i.id) && !i.locked }
        })
        .collect()
}

/// Decode PNG / JPEG / DDS into RGBA8 (the core's reader).
pub fn decode(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    api::decode_image(bytes)
}

/// Upload new images to the GPU (once per content) before the panes render.
pub fn prepare(st: &mut State) {
    let Some(d) = doc(st) else { return };
    let list = api::ref_images(d);
    let mut uploads = vec![];
    for i in &list {
        if st.renderer.ref_image_loaded(i.hash) || st.refimg.decoded.contains_key(&i.hash) {
            continue;
        }
        let r = api::ref_image_bytes(st.project.as_ref(), i).and_then(|b| decode(&b));
        uploads.push((i.hash, i.name.clone(), r));
    }
    for (h, name, r) in uploads {
        match r {
            Ok((w, hh, px)) => {
                st.renderer.upload_ref_image(h, w, hh, &px);
                st.refimg.decoded.insert(h, Some([w, hh]));
                st.viewport_dirty = true;
            }
            Err(e) => {
                st.refimg.decoded.insert(h, None);
                st.status = format!("Reference image {name} could not be shown: {e}");
            }
        }
    }
    if let Some(s) = st.refimg.sel {
        if !list.iter().any(|i| i.id == s) {
            st.refimg.sel = None;
        }
    }
}

// ------------------------------------------------------------------------------------ edits

fn commit(st: &mut State, img: &RefImg, label: &str) -> bool {
    st.refimg.preview = None;
    st.viewport_dirty = true;
    let Some(d) = doc(st) else { return false };
    match api::set_ref_image(d, img) {
        Ok(Some(e)) => {
            let e = match e {
                SceneEdit::Batch { edits, .. } => SceneEdit::Batch { label: label.to_string(), edits },
                e => e,
            };
            st.apply_edit(e, None)
        }
        Ok(None) => false,
        Err(e) => {
            st.status = format!("Reference image: {e}");
            false
        }
    }
}

fn scene_box(st: &State) -> (Vec3, Vec3) {
    crate::views::scene_bounds(st).or_else(|| st.scene.as_ref().map(|s| (s.min, s.max))).unwrap_or((Vec3::splat(-1.0), Vec3::splat(1.0)))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    Length,
    Width,
    Height,
}

/// Scale + centre the image on the car's box: its width = the car's length / width, or its
/// height = the car's height.
fn fitted(st: &State, img: &RefImg, fit: Fit) -> RefImg {
    let (mn, mx) = scene_box(st);
    let size = mx - mn;
    let mut n = img.clone();
    match fit {
        Fit::Length => n.width = size.z,
        Fit::Width => n.width = size.x,
        Fit::Height => n.width = size.y * img.px[0].max(1) as f32 / img.px[1].max(1) as f32,
    }
    n.rot[0] = if img.view.is_some() { 0.0 } else { img.rot[0] };
    n.center = ((mn + mx) * 0.5).into();
    n
}

pub fn fit(st: &mut State, id: u64, f: Fit) {
    let Some(img) = images(st).into_iter().find(|i| i.id == id) else { return };
    let n = fitted(st, &img, f);
    let what = match f {
        Fit::Length => "length",
        Fit::Width => "width",
        Fit::Height => "height",
    };
    if commit(st, &n, &format!("Fit {} to the car's {what}", img.name)) {
        st.status = format!("Reference image {} fitted to the car's {what} ({:.3} m wide now)", img.name, n.width);
    }
}

/// Load an image file into a view (`view` = key such as `left`; None = a free plane in 3D).
pub fn load_file(st: &mut State, view: Option<ViewKind>, path: &Path) {
    let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            st.status = format!("Reference image {name}: could not read the file ({e})");
            return;
        }
    };
    let (w, h, _) = match decode(&bytes) {
        Ok(x) => x,
        Err(e) => {
            st.status = format!("Reference image {name} is not a PNG, JPEG or DDS this app can read: {e}");
            return;
        }
    };
    if doc(st).is_none() {
        st.status = "Open a model or a project first: reference images are saved with the project".into();
        return;
    }
    let mut img = RefImg { id: 0, name: name.clone(), view: view.filter(|k| k.basis().is_some()).map(|k| k.key().to_string()), hash: 0, blob: String::new(), px: [w, h], center: [0.0; 3], width: 1.0, rot: [0.0; 3], opacity: 0.5, front: false, visible: true, locked: false, flip: false };
    // first placement: the car's length (side / top views) or width (front / back)
    let first = match view {
        Some(ViewKind::Front | ViewKind::Back) => Fit::Width,
        _ => Fit::Length,
    };
    img = fitted(st, &img, first);
    if matches!(view, Some(ViewKind::Top | ViewKind::Bottom)) {
        // top views: the car's length runs up the screen
        let (mn, mx) = scene_box(st);
        img.width = (mx.z - mn.z) * w as f32 / h.max(1) as f32;
        if w > h {
            // a landscape top-view drawing: turn it so the car's length runs up the screen
            img.rot[0] = 90.0;
            img.width = mx.z - mn.z;
        }
    }
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let (e, id) = match api::add_ref_image(st.project.as_mut(), d, img, &bytes) {
        Ok(x) => x,
        Err(e) => {
            st.status = format!("Reference image {name}: {e}");
            return;
        }
    };
    if st.apply_edit(e, None) {
        st.refimg.sel = Some(id);
        st.viewport_dirty = true;
        let where_ = view.map(|k| format!("the {} view", k.label())).unwrap_or_else(|| "the 3D views (free plane)".into());
        st.status = format!("Reference image {name} ({w}x{h}) added to {where_}, 50 % opacity, behind the model. It is saved with the project and never exported.");
    }
}

pub fn pick_and_load(st: &mut State, view: Option<ViewKind>) {
    if let Some(p) = rfd::FileDialog::new().add_filter("Image (PNG, JPEG, DDS)", &["png", "jpg", "jpeg", "dds"]).pick_file() {
        load_file(st, view, &p);
    }
}

pub fn is_image(p: &Path) -> bool {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).is_some_and(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "dds"))
}

/// A dropped image file: into the view under the pointer (orthographic: that view; 3D: a free
/// plane). Returns false when the pointer is over no 3D pane.
pub fn drop_on_view(st: &mut State, path: &Path, at: Option<Pos2>) -> bool {
    let vis = crate::views::visible(st);
    let pane = at.and_then(|p| vis.iter().copied().find(|&i| st.views.panes[i].rect.contains(p))).unwrap_or(st.views.active);
    let k = st.views.panes[pane].kind;
    if !k.is_3d() {
        return false;
    }
    load_file(st, if k.basis().is_some() { Some(k) } else { None }, path);
    true
}

/// `--ref-image VIEW=PATH` (repeatable; VIEW = left / front / top ... or `free`): the same as
/// the header menu's "Reference image…" with that file picked.
pub fn apply_cli(st: &mut State) -> Vec<String> {
    if st.refimg.cli_done || doc(st).is_none() {
        return vec![];
    }
    st.refimg.cli_done = true;
    let mut log = vec![];
    for a in st.args.ref_image.clone() {
        let Some((v, p)) = a.split_once('=') else {
            log.push(format!("--ref-image {a}: expected VIEW=PATH"));
            continue;
        };
        let k = if v.eq_ignore_ascii_case("free") { None } else { ViewKind::parse(v) };
        if k.is_none() && !v.eq_ignore_ascii_case("free") {
            log.push(format!("--ref-image {a}: unknown view {v}"));
            continue;
        }
        load_file(st, k, &PathBuf::from(p));
        log.push(format!("ref image {v}: {}", st.status));
    }
    log
}

// ------------------------------------------------------------------------------------ input

fn plane_point(st: &State, img: &RefImg, pos: Pos2, rect: Rect) -> Option<Vec3> {
    let nx = (pos.x - rect.left()) / rect.width() * 2.0 - 1.0;
    let ny = 1.0 - (pos.y - rect.top()) / rect.height() * 2.0;
    let (o, d) = st.cam.ray(nx, ny, rect.width() / rect.height().max(1.0));
    let (r, u, _) = img_basis(img);
    let (a, b) = axes(img, r, u);
    let n = a.cross(b).normalize();
    let c = Vec3::from(img.center);
    let den = d.dot(n);
    if den.abs() < 1e-6 {
        return None;
    }
    let t = (c - o).dot(n) / den;
    Some(o + d * t)
}

/// Screen positions of the handles of `img` in pane `i`: centre, 4 corners, rotate knob.
fn handles(st: &State, i: usize, img: &RefImg) -> Option<(Pos2, [Pos2; 4], Pos2)> {
    let c4 = corners(img);
    let p: Vec<Pos2> = c4.iter().filter_map(|&c| crate::views::project(st, i, c)).collect();
    if p.len() < 4 {
        return None;
    }
    let ctr = crate::views::project(st, i, Vec3::from(img.center))?;
    let top_mid = Pos2::new((p[0].x + p[1].x) * 0.5, (p[0].y + p[1].y) * 0.5);
    let dir = (top_mid - ctr).normalized();
    Some((ctr, [p[0], p[1], p[2], p[3]], top_mid + dir * 22.0))
}

/// The image the strip / handles of pane kind `k` act on.
fn current_for(st: &State, k: ViewKind, list: &[RefImg]) -> Option<RefImg> {
    let mine: Vec<&RefImg> = list.iter().filter(|i| shows(k, i)).collect();
    mine.iter().find(|i| Some(i.id) == st.refimg.sel).or(mine.first()).map(|i| (*i).clone())
}

/// Viewport input of the active pane: calibration clicks and handle drags. True = the pointer
/// belongs to the reference image this frame (no picking / rectangle).
pub fn input(st: &mut State, ui: &egui::Ui, rect: Rect, ip: usize) -> bool {
    let (pressed, down, released, pos) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.interact_pos()));
    // a running drag
    if let Some(dr) = st.refimg.drag.clone() {
        let Some(p) = pos else { return true };
        let r = st.views.panes[dr.pane].rect;
        let mut n = dr.before.clone();
        let c = Vec3::from(dr.before.center);
        match dr.kind {
            DragKind::Move => {
                if let (Some(a), Some(b)) = (plane_point(st, &dr.before, dr.start, r), plane_point(st, &dr.before, p, r)) {
                    n.center = (c + (b - a)).into();
                }
            }
            DragKind::Scale(_) => {
                if let (Some(a), Some(b)) = (plane_point(st, &dr.before, dr.start, r), plane_point(st, &dr.before, p, r)) {
                    let (d0, d1) = ((a - c).length(), (b - c).length());
                    if d0 > 1e-6 {
                        n.width = (dr.before.width * d1 / d0).max(0.01);
                    }
                }
            }
            DragKind::Rotate => {
                if let Some(cs) = crate::views::project(st, dr.pane, c) {
                    let a0 = (dr.start - cs).angle();
                    let a1 = (p - cs).angle();
                    // screen y grows downwards: a clockwise drag turns the image clockwise
                    let mut deg = dr.before.rot[0] - (a1 - a0).to_degrees();
                    if ui.input(|i| i.modifiers.command) {
                        deg = (deg / 15.0).round() * 15.0;
                    }
                    n.rot[0] = deg;
                }
            }
        }
        st.refimg.preview = Some(n.clone());
        st.viewport_dirty = true;
        if released || !down {
            st.refimg.drag = None;
            let what = match dr.kind {
                DragKind::Move => "Move",
                DragKind::Scale(_) => "Scale",
                DragKind::Rotate => "Rotate",
            };
            commit(st, &n, &format!("{what} reference image {}", n.name));
        }
        return true;
    }
    let k = st.views.panes[ip].kind;
    let list = images(st);
    // calibration: clicks on the image record points
    if let Some(cal) = st.refimg.calib.clone() {
        let Some(img) = list.iter().find(|i| i.id == cal.id).cloned() else {
            st.refimg.calib = None;
            return false;
        };
        if !shows(k, &img) {
            return false;
        }
        let inside = pos.is_some_and(|p| rect.contains(p));
        if cal.pts.len() >= 2 {
            // both points are set: keep the pointer (the release of the second click must not
            // pick a part) until Apply / Cancel
            return inside && (pressed || down || released);
        }
        if pressed {
            if let Some(p) = pos.filter(|p| rect.contains(*p)) {
                if let Some(w) = plane_point(st, &img, p, rect) {
                    if let Some(c) = st.refimg.calib.as_mut() {
                        c.pts.push(w);
                        st.status = if c.pts.len() == 1 { "Calibrate: now click the second point on the image".into() } else { "Calibrate: type the real distance between the two points and press Apply".into() };
                    }
                }
            }
        }
        return inside && (pressed || down || released);
    }
    if !pressed {
        return false;
    }
    let Some(p) = pos.filter(|p| rect.contains(*p)) else { return false };
    let Some(img) = current_for(st, k, &list).filter(|i| !i.locked && i.visible && Some(i.id) == st.refimg.sel) else { return false };
    let Some((ctr, cs, knob)) = handles(st, ip, &img) else { return false };
    let near = |q: Pos2| (q - p).length() < 9.0;
    let kind = if near(knob) {
        Some(DragKind::Rotate)
    } else if let Some(ci) = (0..4).find(|&c| near(cs[c])) {
        Some(DragKind::Scale(ci))
    } else if near(ctr) {
        Some(DragKind::Move)
    } else {
        None
    };
    if let Some(kind) = kind {
        st.refimg.drag = Some(Drag { kind, pane: ip, start: p, before: img });
        return true;
    }
    false
}

// ------------------------------------------------------------------------------------ paint

/// Handles, calibration marks and the control strip of pane `i`.
pub fn paint(st: &mut State, ui: &mut egui::Ui, prect: Rect, i: usize, quad: bool) {
    let k = st.views.panes[i].kind;
    if !k.is_3d() || st.scene.is_none() {
        return;
    }
    let list = images(st);
    let Some(cur) = current_for(st, k, &list) else { return };
    let painter = ui.painter_at(prect);
    // handles
    if Some(cur.id) == st.refimg.sel && !cur.locked && cur.visible {
        if let Some((ctr, cs, knob)) = handles(st, i, &cur) {
            let s = Stroke::new(1.5, crate::theme::FOCUS());
            painter.line_segment([Pos2::new((cs[0].x + cs[1].x) * 0.5, (cs[0].y + cs[1].y) * 0.5), knob], s);
            painter.circle(knob, 6.0, crate::theme::fit(Color32::from_rgb(16, 17, 19)), s);
            for c in cs {
                painter.rect(Rect::from_center_size(c, Vec2::splat(10.0)), crate::theme::rad(1), crate::theme::fit(Color32::from_rgb(16, 17, 19)), s, egui::StrokeKind::Middle);
            }
            painter.rect(Rect::from_center_size(ctr, Vec2::splat(12.0)), crate::theme::rad(2), ACCENT(), Stroke::new(1.0, crate::theme::STRONG()), egui::StrokeKind::Middle);
            for (n, p) in [("knob", knob), ("ctr", ctr), ("c0", cs[0]), ("c1", cs[1]), ("c2", cs[2]), ("c3", cs[3])] {
                crate::ui_script::probe(&format!("ref_h_{n}_{}", k.key()), Rect::from_center_size(p, Vec2::splat(8.0)));
            }
        }
    }
    // calibration marks
    if let Some(cal) = st.refimg.calib.clone().filter(|c| c.id == cur.id) {
        let pts: Vec<Pos2> = cal.pts.iter().filter_map(|p| crate::views::project(st, i, *p)).collect();
        for p in &pts {
            painter.line_segment([*p - Vec2::new(7.0, 0.0), *p + Vec2::new(7.0, 0.0)], Stroke::new(2.0, ORANGE()));
            painter.line_segment([*p - Vec2::new(0.0, 7.0), *p + Vec2::new(0.0, 7.0)], Stroke::new(2.0, ORANGE()));
        }
        if pts.len() == 2 {
            painter.line_segment([pts[0], pts[1]], Stroke::new(1.5, ORANGE()));
            let m = (cal.pts[1] - cal.pts[0]).length();
            let mid = pts[0] + (pts[1] - pts[0]) * 0.5;
            let g = painter.layout_no_wrap(format!("now {}", crate::views::fmt_len(m)), FontId::proportional(crate::theme::pt(12.0)), crate::theme::STRONG());
            let r = Rect::from_center_size(mid - Vec2::new(0.0, 14.0), g.size() + Vec2::new(8.0, 4.0));
            painter.rect_filled(r, crate::theme::rad(3), crate::theme::float_bg(220));
            painter.galley(r.min + Vec2::new(4.0, 2.0), g, crate::theme::STRONG());
        }
    }
    strip(st, ui, prect, i, &cur, &list, quad);
}

fn tog(ui: &mut egui::Ui, on: bool, text: &str, probe: &str) -> egui::Response {
    let r = ui.selectable_label(on, RichText::new(text).size(crate::theme::pt(11.5)));
    crate::ui_script::probe(probe, r.rect);
    r
}

fn strip(st: &mut State, ui: &mut egui::Ui, prect: Rect, i: usize, cur: &RefImg, list: &[RefImg], quad: bool) {
    let k = st.views.panes[i].kind;
    let key = k.key().to_string();
    let top = if quad { prect.top() + 4.0 } else { st.uv.single_bar_bottom.max(prect.top()) + 6.0 };
    let folded = st.refimg.folded.contains(&key);
    let w = if folded { 150.0 } else { (prect.width() - 16.0).min(640.0) };
    let area = Rect::from_min_size(Pos2::new(prect.left() + 8.0, top), Vec2::new(w, 80.0));
    let mut cui = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Min)).id_salt(("refstrip", i)));
    let mut act: Option<Box<dyn FnOnce(&mut State)>> = None;
    let mut work = cur.clone();
    let mut slider_done = false;
    egui::Frame::new()
        .fill(crate::theme::float_bg(232))
        .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(76, 141, 255, 90)))
        .corner_radius(crate::theme::rad(6))
        .inner_margin(egui::Margin::symmetric(6, 3))
        .show(&mut cui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
            ui.spacing_mut().button_padding = Vec2::new(5.0, 1.0);
            if folded {
                ui.horizontal(|ui| {
                    let r = ui.add(egui::Button::new(RichText::new(format!("Reference ({})", list.iter().filter(|x| shows(k, x)).count())).size(crate::theme::pt(11.5))));
                    crate::ui_script::probe(&format!("ref_unfold_{key}"), r.rect);
                    if r.on_hover_text("Show the reference image controls of this view").clicked() {
                        let key = key.clone();
                        act = Some(Box::new(move |st| {
                            st.refimg.folded.remove(&key);
                        }));
                    }
                });
                return;
            }
            ui.horizontal_wrapped(|ui| {
                ui.set_max_width(w - 12.0);
                // which image (several per view)
                let mine: Vec<&RefImg> = list.iter().filter(|x| shows(k, x)).collect();
                let short = |s: &str| if s.chars().count() > 18 { format!("{}…", s.chars().take(17).collect::<String>()) } else { s.to_string() };
                if mine.len() > 1 {
                    egui::ComboBox::from_id_salt(("ref_pick", i)).selected_text(RichText::new(short(&cur.name)).size(crate::theme::pt(11.5))).width(130.0).show_ui(ui, |ui| {
                        for m in &mine {
                            if ui.selectable_label(m.id == cur.id, &m.name).clicked() {
                                let id = m.id;
                                act = Some(Box::new(move |st| st.refimg.sel = Some(id)));
                            }
                        }
                    });
                } else {
                    let r = ui.add(egui::Label::new(RichText::new(short(&cur.name)).size(crate::theme::pt(11.5)).strong().color(if st.refimg.sel == Some(cur.id) { crate::theme::STRONG() } else { TEXT() })).sense(Sense::click()));
                    crate::ui_script::probe(&format!("ref_name_{key}"), r.rect);
                    if r.on_hover_text(format!("{} ({}x{} px, {:.3} m wide). Click to select it (handles show when it is unlocked).", cur.name, cur.px[0], cur.px[1], cur.width)).clicked() {
                        let id = cur.id;
                        act = Some(Box::new(move |st| st.refimg.sel = Some(id)));
                    }
                }
                // opacity
                let mut pct = (work.opacity * 100.0).round();
                let r = ui.add(egui::Slider::new(&mut pct, 0.0..=100.0).suffix(" %").step_by(5.0).show_value(true).text(RichText::new("opacity").size(crate::theme::pt(11.0)).color(TEXT_DIM())));
                crate::ui_script::probe(&format!("ref_opacity_{key}"), r.rect);
                if r.changed() {
                    work.opacity = pct / 100.0;
                }
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    slider_done = true;
                }
                let r = tog(ui, !work.front, "Behind", &format!("ref_behind_{key}")).on_hover_text("Draw the image behind the model (a wireframe view shows it through the car)");
                if r.clicked() {
                    work.front = false;
                    slider_done = true;
                }
                let r = tog(ui, work.front, "In front", &format!("ref_front_{key}")).on_hover_text("Draw the image over the model");
                if r.clicked() {
                    work.front = true;
                    slider_done = true;
                }
                let r = tog(ui, !work.visible, if work.visible { "Hide" } else { "Show" }, &format!("ref_visible_{key}")).on_hover_text("Show or hide this image (it stays in the project)");
                if r.clicked() {
                    work.visible = !work.visible;
                    slider_done = true;
                }
                let r = tog(ui, work.flip, "Mirror", &format!("ref_flip_{key}")).on_hover_text("Mirror the image left / right (use a Left drawing in the Right view)");
                if r.clicked() {
                    work.flip = !work.flip;
                    slider_done = true;
                }
                let r = tog(ui, work.locked, if work.locked { "Locked" } else { "Lock" }, &format!("ref_lock_{key}")).on_hover_text("Locked images have no handles and cannot be moved by accident");
                if r.clicked() {
                    work.locked = !work.locked;
                    slider_done = true;
                    let id = cur.id;
                    let unlock = !work.locked;
                    act = Some(Box::new(move |st| {
                        if unlock {
                            st.refimg.sel = Some(id);
                        }
                    }));
                }
                let r = ui.menu_button(RichText::new("Fit").size(crate::theme::pt(11.5)), |ui| {
                    for (f, t, p) in [(Fit::Length, "Fit to car length", "ref_fit_length"), (Fit::Width, "Fit to car width", "ref_fit_width"), (Fit::Height, "Fit to car height", "ref_fit_height")] {
                        let r = ui.button(t);
                        crate::ui_script::probe(p, r.rect);
                        if r.clicked() {
                            let id = cur.id;
                            act = Some(Box::new(move |st| fit(st, id, f)));
                            ui.close();
                        }
                    }
                });
                crate::ui_script::probe(&format!("ref_fit_{key}"), r.response.rect);
                r.response.on_hover_text("Scale the image to the car's length / width / height and centre it on the car (then Calibrate for an exact scale)");
                let cal_on = st.refimg.calib.as_ref().is_some_and(|c| c.id == cur.id);
                let r = tog(ui, cal_on, "Calibrate", &format!("ref_calib_{key}")).on_hover_text("Click two points on the image, then type the real distance between them: the image is scaled so that distance is right");
                if r.clicked() {
                    let id = cur.id;
                    act = Some(Box::new(move |st| {
                        if st.refimg.calib.as_ref().is_some_and(|c| c.id == id) {
                            st.refimg.calib = None;
                            st.status = "Calibrate cancelled".into();
                        } else {
                            st.refimg.calib = Some(Calib { id, pts: vec![], dist: String::new() });
                            st.refimg.sel = Some(id);
                            st.status = "Calibrate: click the first point on the image".into();
                        }
                    }));
                }
                let r = ui.small_button(RichText::new("List").size(crate::theme::pt(11.0)));
                crate::ui_script::probe(&format!("ref_list_{key}"), r.rect);
                if r.on_hover_text("All reference images of the project").clicked() {
                    act = Some(Box::new(|st| st.refimg.window = true));
                }
                let r = ui.small_button(RichText::new("Remove").size(crate::theme::pt(11.0)));
                crate::ui_script::probe(&format!("ref_remove_{key}"), r.rect);
                if r.on_hover_text(crate::keys::words("Remove this image from the project (Ctrl+Z brings it back)")).clicked() {
                    let id = cur.id;
                    act = Some(Box::new(move |st| remove(st, id)));
                }
                let r = ui.small_button(RichText::new("–").size(crate::theme::pt(11.0)));
                crate::ui_script::probe(&format!("ref_fold_{key}"), r.rect);
                if r.on_hover_text("Fold these controls").clicked() {
                    let key = key.clone();
                    act = Some(Box::new(move |st| {
                        st.refimg.folded.insert(key);
                    }));
                }
            });
            // calibration row
            if let Some(cal) = st.refimg.calib.as_mut().filter(|c| c.id == cur.id) {
                ui.horizontal(|ui| {
                    let n = cal.pts.len();
                    let msg = match n {
                        0 => "Calibrate: click the first point on the image".to_string(),
                        1 => "Calibrate: click the second point".to_string(),
                        _ => format!("Points are {} apart now. Real distance:", crate::views::fmt_len((cal.pts[1] - cal.pts[0]).length())),
                    };
                    ui.label(RichText::new(msg).size(crate::theme::pt(11.5)).color(ORANGE()));
                    if n == 2 {
                        let r = ui.add(egui::TextEdit::singleline(&mut cal.dist).desired_width(60.0).hint_text("4.80"));
                        crate::ui_script::probe("ref_calib_dist", r.rect);
                        ui.label(RichText::new("m").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
                        let go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let b = ui.button(RichText::new("Apply").size(crate::theme::pt(11.5)));
                        crate::ui_script::probe("ref_calib_apply", b.rect);
                        if b.clicked() || go {
                            act = Some(Box::new(apply_calibration));
                        }
                    }
                    let b = ui.small_button(RichText::new("Cancel").size(crate::theme::pt(11.0)));
                    crate::ui_script::probe("ref_calib_cancel", b.rect);
                    if b.clicked() {
                        act = Some(Box::new(|st| {
                            st.refimg.calib = None;
                            st.status = "Calibrate cancelled".into();
                        }));
                    }
                });
            }
        });
    if work != *cur {
        if slider_done {
            commit(st, &work, &format!("Reference image {} settings", cur.name));
        } else {
            st.refimg.preview = Some(work);
            st.viewport_dirty = true;
        }
    } else if slider_done && st.refimg.preview.is_some() {
        let p = st.refimg.preview.clone().unwrap();
        commit(st, &p, &format!("Reference image {} settings", cur.name));
    }
    if let Some(a) = act {
        a(st);
    }
}

fn apply_calibration(st: &mut State) {
    let Some(cal) = st.refimg.calib.clone() else { return };
    let Some(img) = images(st).into_iter().find(|i| i.id == cal.id) else { return };
    if cal.pts.len() < 2 {
        return;
    }
    let real: f32 = match cal.dist.trim().replace(',', ".").trim_end_matches('m').trim().parse() {
        Ok(v) => v,
        Err(_) => {
            st.status = format!("Calibrate: {:?} is not a distance in metres (type e.g. 4.8)", cal.dist);
            return;
        }
    };
    let measured = (cal.pts[1] - cal.pts[0]).length();
    let k = real / measured.max(1e-9);
    // the core's calibration: the first point stays where it is on screen
    let n = match api::calibrate(&img, cal.pts[0], cal.pts[1], real) {
        Ok(n) => n,
        Err(e) => {
            st.status = format!("Calibrate: {e}");
            return;
        }
    };
    st.refimg.calib = None;
    if commit(st, &n, &format!("Calibrate reference image {}", img.name)) {
        st.status = format!("Calibrated {}: the two points are {real} m apart now (scale x{k:.4}, image {:.3} m wide)", img.name, n.width);
    }
}

pub fn remove(st: &mut State, id: u64) {
    let Some(e) = doc(st).and_then(|d| api::remove_ref_image(d, id).map_err(|e| e.to_string()).ok()) else { return };
    if st.apply_edit(e, None) {
        st.refimg.preview = None;
        st.refimg.calib = None;
        st.viewport_dirty = true;
        st.status = crate::keys::words("Reference image removed (Ctrl+Z brings it back)");
    }
}

// ------------------------------------------------------------------------------------ header + window

/// Reference images that a view of this kind shows.
pub fn count(st: &State, k: ViewKind) -> usize {
    images(st).iter().filter(|x| shows(k, x)).count()
}

/// Header menu of an orthographic pane ("Ref"): load an image into this view, the list.
pub fn header_menu(st: &mut State, ui: &mut egui::Ui, i: usize) {
    let k = st.views.panes[i].kind;
    if !k.is_3d() {
        return;
    }
    let n = count(st, k);
    let label = if n > 0 { format!("Ref {n}") } else { "Ref".into() };
    let r = ui.menu_button(RichText::new(label).size(crate::theme::pt(12.0)), |ui| {
        ui.set_min_width(200.0);
        menu_items(st, ui, k);
    });
    crate::ui_script::probe(&format!("ref_menu_{i}"), r.response.rect);
    r.response.on_hover_text("Reference images (blueprints) of this view");
}

pub fn menu_items(st: &mut State, ui: &mut egui::Ui, k: ViewKind) {
    let ortho = k.basis().is_some();
    let r = crate::menu::btn(ui, "view.ref_image", if ortho { format!("Reference image… ({} view)", k.label()) } else { "Free image plane… (3D views)".to_string() });
    crate::ui_script::probe(&format!("ref_load_{}", k.key()), r.rect);
    if r.on_hover_text("Load a PNG, JPEG or DDS drawing into this view (you can also drop the file on the view)").clicked() {
        ui.close();
        pick_and_load(st, if ortho { Some(k) } else { None });
    }
    let r = crate::menu::btn(ui, "view.ref_image", "All reference images…");
    crate::ui_script::probe(&format!("ref_all_{}", k.key()), r.rect);
    if r.clicked() {
        st.refimg.window = true;
        ui.close();
    }
}

/// The "Reference images" window: every image grouped by view.
pub fn window(st: &mut State, ctx: &egui::Context) {
    if !st.refimg.window {
        return;
    }
    let mut open = true;
    let list = images(st);
    let mut act: Option<Box<dyn FnOnce(&mut State)>> = None;
    egui::Window::new("Reference images").open(&mut open).default_width(470.0).resizable(true).collapsible(false).default_pos(Pos2::new(420.0, 160.0)).show(ctx, |ui| {
        ui.label(RichText::new("Drawings shown in the views to model against. They are saved with the project and never exported.").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        ui.add_space(4.0);
        if list.is_empty() {
            ui.label(RichText::new("No reference images yet. Use a view's Ref menu or drop a PNG / JPEG / DDS on a view.").size(crate::theme::pt(11.5)));
        }
        let mut groups: Vec<(String, Vec<&RefImg>)> = vec![];
        for img in &list {
            let g = img.view.as_deref().and_then(ViewKind::parse).map(|k| format!("{} view", k.label())).unwrap_or_else(|| "Free planes (3D views)".into());
            match groups.iter_mut().find(|x| x.0 == g) {
                Some(x) => x.1.push(img),
                None => groups.push((g, vec![img])),
            }
        }
        for (g, imgs) in groups {
            ui.label(RichText::new(g).strong().size(crate::theme::pt(12.0)));
            for img in imgs {
                ui.horizontal(|ui| {
                    let sel = st.refimg.sel == Some(img.id);
                    let r = ui.selectable_label(sel, RichText::new(&img.name).size(crate::theme::pt(11.5)));
                    crate::ui_script::probe(&format!("ref_row_{}", img.id), r.rect);
                    if r.clicked() {
                        let id = img.id;
                        act = Some(Box::new(move |st| st.refimg.sel = Some(id)));
                    }
                    ui.label(RichText::new(format!("{:.0} % · {} · {:.2} m", img.opacity * 100.0, if img.front { "in front" } else { "behind" }, img.width)).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                    let mut v = img.visible;
                    if ui.checkbox(&mut v, RichText::new("show").size(crate::theme::pt(11.0))).changed() {
                        let mut n = img.clone();
                        n.visible = v;
                        act = Some(Box::new(move |st| {
                            commit(st, &n, "Show / hide reference image");
                        }));
                    }
                    let mut l = img.locked;
                    if ui.checkbox(&mut l, RichText::new("lock").size(crate::theme::pt(11.0))).changed() {
                        let mut n = img.clone();
                        n.locked = l;
                        act = Some(Box::new(move |st| {
                            commit(st, &n, "Lock reference image");
                        }));
                    }
                    let r = ui.small_button("Remove");
                    crate::ui_script::probe(&format!("ref_row_remove_{}", img.id), r.rect);
                    if r.clicked() {
                        let id = img.id;
                        act = Some(Box::new(move |st| remove(st, id)));
                    }
                });
                if img.view.is_none() && st.refimg.sel == Some(img.id) {
                    // free plane: typed placement
                    let mut n = img.clone();
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("centre").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                        for c in 0..3 {
                            changed |= ui.add(egui::DragValue::new(&mut n.center[c]).speed(0.01).max_decimals(3).suffix(" m")).changed();
                        }
                        ui.label(RichText::new("width").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                        changed |= ui.add(egui::DragValue::new(&mut n.width).speed(0.01).range(0.01..=100.0).max_decimals(3).suffix(" m")).changed();
                    });
                    ui.horizontal(|ui| {
                        for (c, t) in [(0, "turn"), (1, "tilt"), (2, "roll")] {
                            ui.label(RichText::new(t).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                            changed |= ui.add(egui::DragValue::new(&mut n.rot[c]).speed(1.0).max_decimals(1).suffix("°")).changed();
                        }
                    });
                    if changed {
                        act = Some(Box::new(move |st| {
                            commit(st, &n, "Place free image plane");
                        }));
                    }
                }
            }
            ui.add_space(4.0);
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for k in [ViewKind::Left, ViewKind::Front, ViewKind::Top, ViewKind::Back, ViewKind::Right] {
                if ui.small_button(format!("Add to {}…", k.label())).clicked() {
                    act = Some(Box::new(move |st| pick_and_load(st, Some(k))));
                }
            }
            if ui.small_button("Add free plane (3D)…").clicked() {
                act = Some(Box::new(|st| pick_and_load(st, None)));
            }
        });
    });
    if !open {
        st.refimg.window = false;
    }
    if let Some(a) = act {
        a(st);
    }
}

/// `refdump` line: every image with its placement, plus undo depth.
pub fn dump(st: &State) -> String {
    let list = images(st);
    let v: Vec<String> = list
        .iter()
        .map(|i| {
            format!(
                "#{} {} view {} {}x{} centre ({:.3}, {:.3}, {:.3}) width {:.4} rot {:.1} opacity {:.2} {} {} {}",
                i.id,
                i.name,
                i.view.as_deref().unwrap_or("free"),
                i.px[0],
                i.px[1],
                i.center[0],
                i.center[1],
                i.center[2],
                i.width,
                i.rot[0],
                i.opacity,
                if i.front { "front" } else { "behind" },
                if i.visible { "shown" } else { "hidden" },
                if i.locked { "locked" } else { "unlocked" }
            )
        })
        .collect();
    let cal = st.refimg.calib.as_ref().map(|c| format!("calibrating #{} ({} point(s))", c.id, c.pts.len())).unwrap_or_else(|| "no calibration".into());
    let gpu = list.iter().filter(|i| st.renderer.ref_image_loaded(i.hash)).count();
    format!("refdump: undo {} ({}) | {} image(s), {gpu} on the GPU: [{}] | selected {:?} | {cal}", st.history.undo_depth(), st.history.undo_label().unwrap_or_default(), list.len(), v.join("; "), st.refimg.sel)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(view: &str) -> RefImg {
        RefImg { id: 1, name: "a".into(), view: Some(view.into()), hash: 0, blob: String::new(), px: [200, 100], center: [0.0, 1.0, 0.0], width: 4.0, rot: [0.0; 3], opacity: 0.5, front: false, visible: true, locked: false, flip: false }
    }

    #[test]
    fn corners_of_a_left_view_image_span_its_width_along_the_cars_length() {
        let c = corners(&img("left"));
        // Left view: across = Z, up = Y; 4 m wide, 2 m high, centred at y = 1
        let across = (c[1] - c[0]).length();
        let up = (c[0] - c[3]).length();
        assert!((across - 4.0).abs() < 1e-5 && (up - 2.0).abs() < 1e-5);
        assert!((c[0].y - 2.0).abs() < 1e-5 && (c[3].y - 0.0).abs() < 1e-5);
        assert!(c.iter().all(|p| p.x.abs() < 1e-6), "a Left-view image lies in the X = 0 plane");
        assert!((c[1] - c[0]).z.abs() > 3.9);
    }

    #[test]
    fn calibration_through_the_core_keeps_the_first_point_and_sets_the_distance() {
        let mut i = img("left");
        i.blob = "0123456789abcdef0123456789abcdef".into();
        // two points on the image 1.5 m apart along the car (Left view: across = Z)
        let (p1, p2) = (Vec3::new(0.0, 1.0, -0.5), Vec3::new(0.0, 1.0, 1.0));
        let n = api::calibrate(&i, p1, p2, 3.0).unwrap();
        assert!((n.width - 8.0).abs() < 1e-3, "x2: {}", n.width);
        // p1 stays: it was 0.5 m left of the centre (in Z), now 1.0 m
        assert!((n.center[2] - (-0.5 + 1.0)).abs() < 1e-3 && (n.center[1] - 1.0).abs() < 1e-3, "{:?}", n.center);
    }
}
