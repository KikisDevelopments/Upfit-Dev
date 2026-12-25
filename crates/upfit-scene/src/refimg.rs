//! Background reference images: blueprints / photos shown behind or in front of the
//! model in an orthographic view (Front / Back / Left / Right / Top / Bottom) or on a free image
//! plane placed in 3D.
//!
//! Storage: the list is the document property [`PROP`] (JSON, written whole through
//! [`SceneEdit::SetSceneProp`], so add / remove / every setting change is ONE journaled undo step
//! and survives save / reopen). The image bytes themselves are NOT in the property: they live in
//! the project's content-addressed image store (`upfit_project::Project::put_image_blob`), and
//! an entry refers to them by [`ReferenceImage::blob`] (hex XXH3-128 of the file bytes).
//! Nothing here is read by the exporter: reference images are never part of a vehicle package.
//!
//! Units: "view units" are scene units (metres). `offset` is the image centre in the view plane
//! (the view's own right / up axes), `scale` is metres per image pixel, `rotation_deg` turns the
//! image in its plane (counter-clockwise as seen in the view).

use crate::edit::SceneEdit;
use crate::Scene;
use serde::{Deserialize, Serialize};

/// Document property holding the reference image list.
pub const PROP: &str = "upfit.reference_images";

/// Orthographic view an image belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewKind {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
}

impl ViewKind {
    pub const ALL: [ViewKind; 6] = [ViewKind::Front, ViewKind::Back, ViewKind::Left, ViewKind::Right, ViewKind::Top, ViewKind::Bottom];
    pub fn label(self) -> &'static str {
        match self {
            ViewKind::Front => "Front",
            ViewKind::Back => "Back",
            ViewKind::Left => "Left",
            ViewKind::Right => "Right",
            ViewKind::Top => "Top",
            ViewKind::Bottom => "Bottom",
        }
    }
    pub fn parse(s: &str) -> Option<ViewKind> {
        ViewKind::ALL.into_iter().find(|v| v.label().eq_ignore_ascii_case(s.trim()))
    }
}

/// Where an image is shown.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    /// In one orthographic view, facing the camera.
    View(ViewKind),
    /// A free plane in 3D: `origin` = plane centre (world, metres), `rotation` = quaternion
    /// (x, y, z, w) turning the image's +X (right) / +Y (up) / +Z (normal) into the world.
    /// `offset` and `rotation_deg` still apply inside the plane.
    Plane { origin: [f32; 3], rotation: [f32; 4] },
}

/// Draw order against the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Depth {
    /// Behind the model (blueprint under the wireframe). Default.
    #[default]
    Behind,
    /// Over the model (tracing with a see-through image).
    InFront,
}

/// Encoded image file kind of a blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    Png,
    Jpeg,
    Dds,
}

impl ImageFormat {
    /// Sniff the magic bytes.
    pub fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(ImageFormat::Png)
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(ImageFormat::Jpeg)
        } else if bytes.starts_with(b"DDS ") {
            Some(ImageFormat::Dds)
        } else {
            None
        }
    }
}

/// One reference image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReferenceImage {
    /// Stable id inside the list (never reused while the list exists).
    pub id: u32,
    /// Display name (file name by default).
    pub name: String,
    /// Content hash (32 hex digits) of the image file in the project's image store.
    pub blob: String,
    pub format: ImageFormat,
    /// Pixel size of the image (for scale maths without decoding).
    pub width: u32,
    pub height: u32,
    pub placement: Placement,
    /// Image centre in the view plane, metres (view right, view up).
    pub offset: [f32; 2],
    /// Metres per image pixel (> 0).
    pub scale: f32,
    /// In-plane rotation, degrees, counter-clockwise.
    pub rotation_deg: f32,
    /// 0 (invisible) ..= 1 (opaque).
    pub opacity: f32,
    pub depth: Depth,
    pub visible: bool,
    /// Locked images refuse placement changes (offset / scale / rotation / placement); the lock
    /// itself, visibility, opacity and depth can still change.
    pub locked: bool,
    /// Mirror the image left / right (a Left blueprint reused for the Right view).
    pub flip_h: bool,
}

impl Default for ReferenceImage {
    fn default() -> Self {
        ReferenceImage {
            id: 0,
            name: String::new(),
            blob: String::new(),
            format: ImageFormat::Png,
            width: 0,
            height: 0,
            placement: Placement::View(ViewKind::Front),
            offset: [0.0, 0.0],
            scale: 0.001,
            rotation_deg: 0.0,
            opacity: 0.5,
            depth: Depth::Behind,
            visible: true,
            locked: false,
            flip_h: false,
        }
    }
}

impl ReferenceImage {
    /// Size in metres (width, height).
    pub fn size_m(&self) -> [f32; 2] {
        [self.width as f32 * self.scale, self.height as f32 * self.scale]
    }
    /// Image pixel (x right, y DOWN from the top-left corner) -> view-plane point (metres).
    pub fn pixel_to_view(&self, px: [f32; 2]) -> [f32; 2] {
        let mut x = (px[0] - self.width as f32 * 0.5) * self.scale;
        let y = (self.height as f32 * 0.5 - px[1]) * self.scale;
        if self.flip_h {
            x = -x;
        }
        let (s, c) = self.rotation_deg.to_radians().sin_cos();
        [self.offset[0] + c * x - s * y, self.offset[1] + s * x + c * y]
    }
    /// Inverse of [`ReferenceImage::pixel_to_view`].
    pub fn view_to_pixel(&self, v: [f32; 2]) -> [f32; 2] {
        let (dx, dy) = (v[0] - self.offset[0], v[1] - self.offset[1]);
        let (s, c) = self.rotation_deg.to_radians().sin_cos();
        let (mut x, y) = (c * dx + s * dy, -s * dx + c * dy);
        if self.flip_h {
            x = -x;
        }
        [x / self.scale + self.width as f32 * 0.5, self.height as f32 * 0.5 - y / self.scale]
    }
    fn placement_eq(&self, o: &ReferenceImage) -> bool {
        self.placement == o.placement && self.offset == o.offset && self.scale == o.scale && self.rotation_deg == o.rotation_deg && self.flip_h == o.flip_h
    }
}

/// The whole list as stored in [`PROP`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReferenceImages {
    /// Format version (1).
    pub version: u32,
    /// Next id to hand out.
    pub next_id: u32,
    pub images: Vec<ReferenceImage>,
}

/// Why a reference image edit could not be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RefImageError {
    #[error("no reference image with id {0}")]
    NoImage(u32),
    #[error("reference image '{0}' is locked: unlock it first")]
    Locked(String),
    #[error("{0}")]
    Invalid(String),
    #[error("the stored reference image list is unreadable: {0}")]
    Corrupt(String),
}

impl ReferenceImages {
    /// Read from the document (empty list when absent).
    pub fn from_scene(scene: &Scene) -> Result<ReferenceImages, RefImageError> {
        match scene.prop(PROP) {
            None => Ok(ReferenceImages::default()),
            Some(t) => serde_json::from_str(t).map_err(|e| RefImageError::Corrupt(e.to_string())),
        }
    }
    pub fn get(&self, id: u32) -> Option<&ReferenceImage> {
        self.images.iter().find(|i| i.id == id)
    }
    /// Images of one view, in draw order (first = drawn first).
    pub fn in_view(&self, v: ViewKind) -> Vec<&ReferenceImage> {
        self.images.iter().filter(|i| i.placement == Placement::View(v)).collect()
    }
    /// Images on free planes.
    pub fn planes(&self) -> Vec<&ReferenceImage> {
        self.images.iter().filter(|i| matches!(i.placement, Placement::Plane { .. })).collect()
    }
    fn to_text(&self) -> String {
        serde_json::to_string(self).expect("reference images serialise")
    }
    /// Every blob hash the list refers to (for project garbage collection).
    pub fn blobs(&self) -> Vec<String> {
        let mut v: Vec<String> = self.images.iter().map(|i| i.blob.clone()).collect();
        v.sort();
        v.dedup();
        v
    }
}

fn validate(img: &ReferenceImage) -> Result<(), RefImageError> {
    let bad = |s: &str| Err(RefImageError::Invalid(s.into()));
    if !(img.scale.is_finite() && img.scale > 0.0) {
        return bad("scale must be a positive number");
    }
    if !(0.0..=1.0).contains(&img.opacity) {
        return bad("opacity must be between 0 and 1");
    }
    if !img.offset.iter().all(|v| v.is_finite()) || !img.rotation_deg.is_finite() {
        return bad("position and rotation must be finite numbers");
    }
    if let Placement::Plane { origin, rotation } = img.placement {
        if !origin.iter().chain(rotation.iter()).all(|v| v.is_finite()) || rotation.iter().map(|v| v * v).sum::<f32>() < 1e-6 {
            return bad("image plane needs a finite origin and a non-zero rotation");
        }
    }
    if img.blob.len() != 32 || !img.blob.bytes().all(|b| b.is_ascii_hexdigit()) {
        return bad("blob must be the 32-digit hash returned by the project's image store");
    }
    Ok(())
}

fn prop_edit(scene: &Scene, new: &ReferenceImages, label: &str) -> SceneEdit {
    let from = scene.prop(PROP).map(str::to_string);
    let to = if new.images.is_empty() && new.next_id == 0 { None } else { Some(new.to_text()) };
    SceneEdit::Batch { label: label.into(), edits: vec![SceneEdit::SetSceneProp { key: PROP.into(), from, to }] }
}

/// Add `img` (its `id` is assigned). Returns the edit (one undo step) and the new id.
pub fn add_edit(scene: &Scene, img: ReferenceImage) -> Result<(SceneEdit, u32), RefImageError> {
    validate(&img)?;
    let mut list = ReferenceImages::from_scene(scene)?;
    list.version = 1;
    let id = list.next_id.max(list.images.iter().map(|i| i.id + 1).max().unwrap_or(0)).max(1);
    list.next_id = id + 1;
    let name = if img.name.is_empty() { format!("Reference {id}") } else { img.name.clone() };
    list.images.push(ReferenceImage { id, name: name.clone(), ..img });
    Ok((prop_edit(scene, &list, &format!("Add reference image {name}")), id))
}

/// Remove image `id` (one undo step). Locked images can be removed (the lock guards placement).
pub fn remove_edit(scene: &Scene, id: u32) -> Result<SceneEdit, RefImageError> {
    let mut list = ReferenceImages::from_scene(scene)?;
    let pos = list.images.iter().position(|i| i.id == id).ok_or(RefImageError::NoImage(id))?;
    let gone = list.images.remove(pos);
    Ok(prop_edit(scene, &list, &format!("Remove reference image {}", gone.name)))
}

/// Change image `id` through `f` (one undo step). Refused when the image is locked and `f`
/// changes its placement without unlocking it in the same call. `Ok(None)` = nothing changed.
pub fn set_edit(scene: &Scene, id: u32, f: impl FnOnce(&mut ReferenceImage)) -> Result<Option<SceneEdit>, RefImageError> {
    let mut list = ReferenceImages::from_scene(scene)?;
    let img = list.images.iter_mut().find(|i| i.id == id).ok_or(RefImageError::NoImage(id))?;
    let before = img.clone();
    f(img);
    img.id = before.id;
    if *img == before {
        return Ok(None);
    }
    if before.locked && img.locked && !img.placement_eq(&before) {
        return Err(RefImageError::Locked(before.name));
    }
    // replacing the picture (blob / size / format) is allowed: same entry, new file
    validate(img)?;
    let label = format!("Reference image {}", img.name);
    Ok(Some(prop_edit(scene, &list, &label)))
}

/// Move image `id` one step earlier (`-1`) or later (`+1`) in draw order (one undo step).
pub fn reorder_edit(scene: &Scene, id: u32, delta: i32) -> Result<Option<SceneEdit>, RefImageError> {
    let mut list = ReferenceImages::from_scene(scene)?;
    let pos = list.images.iter().position(|i| i.id == id).ok_or(RefImageError::NoImage(id))?;
    let to = (pos as i64 + delta as i64).clamp(0, list.images.len() as i64 - 1) as usize;
    if to == pos {
        return Ok(None);
    }
    let img = list.images.remove(pos);
    list.images.insert(to, img);
    Ok(Some(prop_edit(scene, &list, "Reorder reference images")))
}

/// Metres per pixel from two image points `p1`, `p2` (pixels) that are `distance` metres apart
/// in reality. Pure maths; error when the points coincide or the distance is not positive.
pub fn calibrate_scale(p1: [f32; 2], p2: [f32; 2], distance: f32) -> Result<f32, RefImageError> {
    let d = ((p2[0] - p1[0]).powi(2) + (p2[1] - p1[1]).powi(2)).sqrt();
    if !(distance.is_finite() && distance > 0.0) {
        return Err(RefImageError::Invalid("the known distance must be a positive number".into()));
    }
    if !(d.is_finite() && d > 1e-6) {
        return Err(RefImageError::Invalid("pick two different points".into()));
    }
    Ok(distance / d)
}

/// "Calibrate scale": the two points are picked IN THE VIEW (metres, with the image's current
/// placement); returns the image with its scale changed so they end up `distance` apart, the
/// first point staying where it is on screen (so a picked wheel centre does not jump).
pub fn calibrate(img: &ReferenceImage, v1: [f32; 2], v2: [f32; 2], distance: f32) -> Result<ReferenceImage, RefImageError> {
    let p1 = img.view_to_pixel(v1);
    let p2 = img.view_to_pixel(v2);
    let scale = calibrate_scale(p1, p2, distance)?;
    let mut out = img.clone();
    out.scale = scale;
    // keep v1 fixed: shift the offset by where p1 lands now
    let now = out.pixel_to_view(p1);
    out.offset = [out.offset[0] + v1[0] - now[0], out.offset[1] + v1[1] - now[1]];
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img() -> ReferenceImage {
        ReferenceImage { blob: "0123456789abcdef0123456789abcdef".into(), width: 1000, height: 500, ..Default::default() }
    }

    #[test]
    fn calibrate_two_points() {
        assert!((calibrate_scale([0.0, 0.0], [300.0, 400.0], 2.5).unwrap() - 0.005).abs() < 1e-7);
        assert!(calibrate_scale([1.0, 1.0], [1.0, 1.0], 1.0).is_err());
        assert!(calibrate_scale([0.0, 0.0], [1.0, 0.0], 0.0).is_err());
        let mut i = img();
        i.rotation_deg = 30.0;
        i.offset = [0.2, -0.1];
        let a = i.pixel_to_view([100.0, 100.0]);
        let b = i.pixel_to_view([700.0, 100.0]); // 600 px apart
        let c = calibrate(&i, a, b, 2.7).unwrap();
        assert!((c.scale - 2.7 / 600.0).abs() < 1e-6);
        let a2 = c.pixel_to_view([100.0, 100.0]);
        let b2 = c.pixel_to_view([700.0, 100.0]);
        assert!((a2[0] - a[0]).abs() < 1e-5 && (a2[1] - a[1]).abs() < 1e-5, "first point stays put");
        let d = ((b2[0] - a2[0]).powi(2) + (b2[1] - a2[1]).powi(2)).sqrt();
        assert!((d - 2.7).abs() < 1e-4);
    }

    #[test]
    fn pixel_view_roundtrip() {
        let mut i = img();
        i.rotation_deg = -47.0;
        i.flip_h = true;
        i.offset = [1.0, 2.0];
        i.scale = 0.003;
        let p = [123.0, 456.0];
        let q = i.view_to_pixel(i.pixel_to_view(p));
        assert!((p[0] - q[0]).abs() < 1e-2 && (p[1] - q[1]).abs() < 1e-2);
    }

    #[test]
    fn add_set_remove_undo() {
        let mut s = Scene::default();
        let mut h = crate::edit::History::new();
        let (e, id) = add_edit(&s, img()).unwrap();
        h.apply(&mut s, e).unwrap();
        let after_add = s.props.clone();
        let e = set_edit(&s, id, |i| {
            i.opacity = 0.8;
            i.locked = true
        })
        .unwrap()
        .unwrap();
        h.apply(&mut s, e).unwrap();
        assert!(matches!(set_edit(&s, id, |i| i.offset = [1.0, 0.0]), Err(RefImageError::Locked(_))));
        assert!(set_edit(&s, id, |i| i.opacity = 0.8).unwrap().is_none());
        let e = remove_edit(&s, id).unwrap();
        h.apply(&mut s, e).unwrap();
        assert!(s.prop(PROP).is_some(), "next_id survives so ids are not reused");
        h.undo(&mut s).unwrap();
        h.undo(&mut s).unwrap();
        assert_eq!(s.props, after_add);
        h.undo(&mut s).unwrap();
        assert!(s.props.is_empty());
        assert!(add_edit(&s, ReferenceImage { scale: 0.0, ..img() }).is_err());
    }
}
