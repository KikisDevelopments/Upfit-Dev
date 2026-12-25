//! The ONLY file that calls the parity core (`upfit_scene::refimg` +
//! the project image store, `upfit_mesh::instance`, `upfit_bake`, `upfit_import` FBX). The UI
//! files (`refimage_ui.rs`, `instance_ui.rs`, `bake_ui.rs`, `import_ui.rs`) use the view types
//! here, so only this file follows core changes.

use glam::{EulerRot, Mat3, Quat, Vec3};
use upfit_scene::edit::SceneEdit;
use upfit_scene::refimg::{self, Depth, Placement, ReferenceImage, ReferenceImages};
use upfit_scene::Scene as Doc;

// =========================================================================== reference images

/// One reference image as the UI sees it (a blueprint in an orthographic view, or a free plane
/// in 3D). Positions are in the app's display space; a view image's `center` lies in the view
/// plane (its depth along the view direction is irrelevant: the renderer puts it through the
/// scene centre). The core stores the centre as the in-plane `offset` along the view's screen
/// right / up (the app's view cameras), scale as metres per pixel.
#[derive(Clone, Debug, PartialEq)]
pub struct RefImg {
    pub id: u64,
    pub name: String,
    /// view key (`left`, `front`, `top`, ...); `None` = a free image plane in the 3D views
    pub view: Option<String>,
    /// texture cache key (from the blob hash)
    pub hash: u64,
    /// the project image store's hash of the file
    pub blob: String,
    /// pixel size
    pub px: [u32; 2],
    /// centre in display space
    pub center: [f32; 3],
    /// width of the image in metres (height follows the pixel aspect)
    pub width: f32,
    /// rotation in degrees: [in-plane counter-clockwise, -, -] for view images;
    /// [turn (Y), tilt (X), roll (Z)] for free planes
    pub rot: [f32; 3],
    pub opacity: f32,
    pub front: bool,
    pub visible: bool,
    pub locked: bool,
    /// mirrored left / right (a Left drawing reused in the Right view)
    pub flip: bool,
}

impl RefImg {
    pub fn height(&self) -> f32 {
        self.width * self.px[1].max(1) as f32 / self.px[0].max(1) as f32
    }
}

fn view_key(v: refimg::ViewKind) -> &'static str {
    match v {
        refimg::ViewKind::Front => "front",
        refimg::ViewKind::Back => "back",
        refimg::ViewKind::Left => "left",
        refimg::ViewKind::Right => "right",
        refimg::ViewKind::Top => "top",
        refimg::ViewKind::Bottom => "bottom",
    }
}

/// Screen right / up of an orthographic view key in display space (the app's view cameras).
pub fn view_axes(key: &str) -> (Vec3, Vec3) {
    let (f, u) = match key {
        "front" => (Vec3::Z, Vec3::Y),
        "back" => (-Vec3::Z, Vec3::Y),
        "left" => (Vec3::X, Vec3::Y),
        "right" => (-Vec3::X, Vec3::Y),
        "top" => (-Vec3::Y, -Vec3::Z),
        _ => (Vec3::Y, -Vec3::Z),
    };
    (f.cross(u).normalize(), u)
}

pub fn plane_quat(rot: [f32; 3]) -> Quat {
    Quat::from_mat3(&(Mat3::from_rotation_y(rot[0].to_radians()) * Mat3::from_rotation_x(rot[1].to_radians()) * Mat3::from_rotation_z(rot[2].to_radians())))
}

pub fn blob_key(blob: &str) -> u64 {
    u64::from_str_radix(&blob[..blob.len().min(16)], 16).unwrap_or_else(|_| hash_bytes(blob.as_bytes()))
}

fn to_view(r: &ReferenceImage) -> RefImg {
    let (view, center, rot) = match r.placement {
        Placement::View(v) => {
            let k = view_key(v);
            let (a, b) = view_axes(k);
            (Some(k.to_string()), (a * r.offset[0] + b * r.offset[1]).into(), [r.rotation_deg, 0.0, 0.0])
        }
        Placement::Plane { origin, rotation } => {
            let q = Quat::from_xyzw(rotation[0], rotation[1], rotation[2], rotation[3]).normalize();
            let (y, x, z) = q.to_euler(EulerRot::YXZ);
            let c = Vec3::from(origin) + q * Vec3::new(r.offset[0], r.offset[1], 0.0);
            (None, c.into(), [y.to_degrees(), x.to_degrees(), z.to_degrees() + r.rotation_deg])
        }
    };
    RefImg {
        id: r.id as u64,
        name: r.name.clone(),
        view,
        hash: blob_key(&r.blob),
        blob: r.blob.clone(),
        px: [r.width, r.height],
        center,
        width: r.width as f32 * r.scale,
        rot,
        opacity: r.opacity,
        front: r.depth == Depth::InFront,
        visible: r.visible,
        locked: r.locked,
        flip: r.flip_h,
    }
}

/// Write the UI's fields into the core's record.
fn from_view(img: &RefImg, r: &mut ReferenceImage) {
    r.name = img.name.clone();
    r.opacity = img.opacity.clamp(0.0, 1.0);
    r.depth = if img.front { Depth::InFront } else { Depth::Behind };
    r.visible = img.visible;
    r.locked = img.locked;
    r.flip_h = img.flip;
    r.scale = (img.width / img.px[0].max(1) as f32).max(1e-7);
    match img.view.as_deref().and_then(refimg::ViewKind::parse) {
        Some(v) => {
            let (a, b) = view_axes(view_key(v));
            let c = Vec3::from(img.center);
            r.placement = Placement::View(v);
            r.offset = [c.dot(a), c.dot(b)];
            r.rotation_deg = img.rot[0];
        }
        None => {
            let q = plane_quat(img.rot);
            r.placement = Placement::Plane { origin: img.center, rotation: [q.x, q.y, q.z, q.w] };
            r.offset = [0.0, 0.0];
            r.rotation_deg = 0.0;
        }
    }
}

pub fn ref_images(doc: &Doc) -> Vec<RefImg> {
    ReferenceImages::from_scene(doc).map(|l| l.images.iter().map(to_view).collect()).unwrap_or_default()
}

/// The stored image file (PNG / JPEG / DDS bytes) from the project's image store.
pub fn ref_image_bytes(project: Option<&upfit_project::Project>, img: &RefImg) -> Result<Vec<u8>, String> {
    let p = project.ok_or("the project is not open")?;
    p.image_blob(&img.blob).map_err(|e| format!("{e}"))
}

pub fn hash_bytes(b: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

/// Decode PNG / JPEG / DDS (the core's reader) into RGBA8.
pub fn decode_image(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    upfit_bake::image::decode(bytes).map(|i| (i.width, i.height, i.pixels))
}

/// Add an image: the file goes into the project's image store, the entry is one undo step.
/// Returns the edit and the new id.
pub fn add_ref_image(project: Option<&mut upfit_project::Project>, doc: &Doc, img: RefImg, bytes: &[u8]) -> Result<(SceneEdit, u64), String> {
    let p = project.ok_or("Save the project first (File > Save project as…): reference images are kept in the project folder")?;
    let format = refimg::ImageFormat::sniff(bytes).ok_or("not a PNG, JPEG or DDS file")?;
    let blob = p.put_image_blob(bytes).map_err(|e| format!("could not store the image in the project: {e}"))?;
    let mut r = ReferenceImage { blob, format, width: img.px[0], height: img.px[1], ..Default::default() };
    from_view(&img, &mut r);
    refimg::add_edit(doc, r).map(|(e, id)| (e, id as u64)).map_err(|e| e.to_string())
}

/// Replace one image's settings (one undo step; Ok(None) = nothing changed).
pub fn set_ref_image(doc: &Doc, img: &RefImg) -> Result<Option<SceneEdit>, String> {
    refimg::set_edit(doc, img.id as u32, |r| from_view(img, r)).map_err(|e| e.to_string())
}

pub fn remove_ref_image(doc: &Doc, id: u64) -> Result<SceneEdit, String> {
    refimg::remove_edit(doc, id as u32).map_err(|e| e.to_string())
}

/// The core's calibration: `p1`, `p2` picked on the image (display space, in its plane) must
/// end up `real` metres apart; the first point stays put. Returns the new placement.
pub fn calibrate(img: &RefImg, p1: Vec3, p2: Vec3, real: f32) -> Result<RefImg, String> {
    let mut r = ReferenceImage { id: img.id as u32, blob: img.blob.clone(), width: img.px[0], height: img.px[1], ..Default::default() };
    from_view(img, &mut r);
    let (o, a, b) = match img.view.as_deref() {
        Some(k) => {
            let (a, b) = view_axes(k);
            (Vec3::ZERO, a, b)
        }
        None => {
            let q = plane_quat(img.rot);
            (Vec3::from(img.center), q * Vec3::X, q * Vec3::Y)
        }
    };
    let v = |p: Vec3| [(p - o).dot(a), (p - o).dot(b)];
    let out = refimg::calibrate(&r, v(p1), v(p2), real).map_err(|e| e.to_string())?;
    Ok(to_view(&out))
}

// =========================================================================== instances

/// Groups of nodes that share a shape: mesh users (node level) plus compound parts whose
/// slots share meshes (part level). Each group has two or more nodes.
pub fn instance_groups(doc: &Doc) -> Vec<Vec<usize>> {
    let mut v: Vec<Vec<usize>> = upfit_mesh::instance::instance_groups(doc).into_iter().map(|g| g.nodes).collect();
    for g in upfit_mesh::instance::part_groups(doc) {
        let mut s = g.clone();
        s.sort_unstable();
        if !v.iter().any(|x| {
            let mut y = x.clone();
            y.sort_unstable();
            y == s
        }) {
            v.push(g);
        }
    }
    v
}

/// "Select all instances of this" (itself included).
pub fn instances_of(doc: &Doc, node: usize) -> Vec<usize> {
    upfit_mesh::instance::instances_of(doc, node)
}

/// A node that is a part of its own (not a LOD / collision slot of a compound).
pub fn is_part(doc: &Doc, node: usize) -> bool {
    upfit_mesh::instance::part_of(doc, node) == node
}

/// Make unique: (one undo step or None, how many nodes changed, plain notes).
pub fn make_unique(doc: &Doc, nodes: &[usize]) -> Result<(Option<SceneEdit>, usize, Vec<String>), String> {
    upfit_mesh::instance::make_unique(doc, nodes).map(|m| (m.edit, m.changed.len(), m.notes)).map_err(|e| e.to_string())
}

/// Replace with an instance of `source`: (one undo step or None, nodes changed, notes).
pub fn replace_with_instance(doc: &Doc, targets: &[usize], source: usize) -> Result<(Option<SceneEdit>, usize, Vec<String>), String> {
    upfit_mesh::instance::replace_with_instance(doc, targets, source)
        .map(|o| {
            let mut notes = o.notes;
            if !o.orphaned.is_empty() {
                notes.push(format!("{} old shape(s) are no longer used (kept so undo is exact; never exported)", o.orphaned.len()));
            }
            (o.edit, o.changed.len(), notes)
        })
        .map_err(|e| e.to_string())
}

// =========================================================================== AO bake

pub use upfit_bake::{AoOptions, BakeError, Occluders, UvOverlap};

/// A finished texture bake as the UI keeps it for preview.
#[derive(Clone)]
pub struct TexResult {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// share of texels covered by a face (before padding)
    pub covered: f32,
    pub overlaps: Vec<UvOverlap>,
    pub notes: Vec<String>,
    pub ms: f64,
    pub rays: u64,
}

/// A finished vertex bake: per-node values for the summary + the one-step edit.
#[derive(Clone)]
pub struct VertResult {
    pub per_node: Vec<(usize, String, Vec<u8>)>,
    pub edit: SceneEdit,
    pub notes: Vec<String>,
    pub ms: f64,
}

pub enum BakeOut {
    Texture(TexResult),
    Vertex(VertResult),
}

/// Run a bake (call from a worker thread). `report(stage, fraction)`; `cancel` stops it.
pub fn bake(doc: &Doc, nodes: &[usize], opts: &AoOptions, vertex: bool, report: &(dyn Fn(&str, f32) + Sync), cancel: &std::sync::atomic::AtomicBool) -> Result<BakeOut, BakeError> {
    let pr = upfit_bake::Progress { report, cancel: Some(cancel) };
    if vertex {
        let v = upfit_bake::bake_ao_vertex(doc, nodes, opts, &pr)?;
        let per_node = v.per_node.into_iter().map(|(n, ch, vals)| (n, ch.label(), vals)).collect();
        return Ok(BakeOut::Vertex(VertResult { per_node, edit: v.edit, notes: v.notes, ms: v.stats.ms_total }));
    }
    let t = upfit_bake::bake_ao_texture(doc, nodes, opts, &pr)?;
    let covered = t.covered.iter().filter(|c| **c).count() as f32 / t.covered.len().max(1) as f32;
    Ok(BakeOut::Texture(TexResult { width: t.image.width, height: t.image.height, rgba: t.image.pixels, covered, overlaps: t.overlaps, notes: t.notes, ms: t.stats.ms_total, rays: t.stats.rays }))
}

/// Why the vertex-colour target is not offered for `node` (None = a safe channel exists, with
/// its label).
pub fn vertex_channel(doc: &Doc, node: usize) -> Result<String, String> {
    upfit_bake::safe_vertex_colour_channel(doc, node).map(|c| c.label())
}

/// Keep a texture bake in the project (PNG in the image store + the list entry): one undo step.
pub fn keep_texture(project: Option<&mut upfit_project::Project>, name: &str, r: &TexResult, nodes: &[usize], opts: &AoOptions) -> Result<SceneEdit, String> {
    let p = project.ok_or("Save the project first (File > Save project as…): baked images are kept in the project folder")?;
    let img = upfit_bake::RgbaImage { width: r.width, height: r.height, pixels: r.rgba.clone() };
    upfit_bake::store::keep_image(p, name, upfit_bake::store::BakedKind::AmbientOcclusion, &img, nodes, opts).map(|(e, _)| e)
}

/// Number of kept bakes in the document.
pub fn kept_bakes(doc: &Doc) -> usize {
    upfit_bake::store::BakedImages::from_scene(doc).map(|b| b.images.len()).unwrap_or(0)
}

pub fn encode_png(r: &TexResult) -> Result<Vec<u8>, String> {
    upfit_bake::image::encode_png(&upfit_bake::RgbaImage { width: r.width, height: r.height, pixels: r.rgba.clone() })
}

pub fn encode_dds(r: &TexResult) -> Vec<u8> {
    upfit_bake::image::encode_dds(&upfit_bake::RgbaImage { width: r.width, height: r.height, pixels: r.rgba.clone() })
}

// =========================================================================== FBX import

/// An FBX file's own units / axes (the import dialog pre-fills them) and a plain note saying
/// so; plus what the file holds that is not imported. None when the file cannot be peeked.
pub struct FbxFacts {
    pub scale: f32,
    pub up: upfit_import::Axis,
    pub forward: upfit_import::Axis,
    pub left_handed: bool,
    pub note: String,
    pub skipped: Vec<String>,
}

pub fn fbx_facts(path: &std::path::Path) -> Option<FbxFacts> {
    let i = upfit_import::fbx::peek(path).ok()?;
    let ax = |a: Option<upfit_import::Axis>| a.map(|a| format!("{a:?}").replace("Pos", "+").replace("Neg", "-")).unwrap_or_else(|| "not set".into());
    let unit = match i.unit_metres {
        u if (u - 1.0).abs() < 1e-6 => "metres".to_string(),
        u if (u - 0.01).abs() < 1e-7 => "centimetres".to_string(),
        u if (u - 0.001).abs() < 1e-8 => "millimetres".to_string(),
        u if (u - 0.0254).abs() < 1e-7 => "inches".to_string(),
        u => format!("{u} m per unit"),
    };
    let note = format!(
        "Filled in from the file's own settings: FBX {}.{} {}, units {unit}, up {}, front {}{}{}. Change them only if the preview looks wrong.",
        i.version / 1000,
        i.version % 1000 / 100,
        if i.ascii { "text" } else { "binary" },
        ax(Some(i.suggested.up)),
        ax(Some(i.suggested.forward)),
        if i.left_handed { ", left-handed" } else { "" },
        if i.creator.is_empty() { String::new() } else { format!(" (made by {})", i.creator) }
    );
    let mut skipped = vec![];
    for (n, w) in [(i.skins, "skin(s)"), (i.animations, "animation(s)"), (i.cameras, "camera(s)"), (i.lights, "light(s)")] {
        if n > 0 {
            skipped.push(format!("{n} {w}"));
        }
    }
    Some(FbxFacts { scale: i.suggested.scale, up: i.suggested.up, forward: i.suggested.forward, left_handed: i.suggested.source_left_handed, note, skipped })
}
