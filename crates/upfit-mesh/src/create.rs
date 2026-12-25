//! Create geometry from nothing: ZModeler's `Create` tab.
//!
//! * **Primitives** ([`add_primitive`]): box, cylinder, cone, UV sphere, capsule, plane / grid as
//!   a NEW mesh node under a parent at a given local transform, with generated UVs, flat-shaded
//!   hard edges where a real object has them (box sides, cylinder rims) and smooth shading on
//!   curved surfaces, an existing material (or the scene default, [`PrimitiveMaterial`]), and a
//!   unique name by the copy naming rule (never a duplicate bone name). Or the same shape as a
//!   `[COL]` collision mesh of a part ([`PrimitiveTarget::Collision`]).
//! * **Hand-built polygons** ([`add_polygons`]): append faces to an existing mesh from an
//!   ordered list of points that are existing (logical) vertices or new positions, as one
//!   polygon (`Single`, triangulated), a `Fan` or a `Strip`.
//!
//! Every function returns ONE undoable edit built from existing journaled edits (LOD-node /
//! collision-node inserts for new nodes, `MeshEdit` deltas for appended faces), so undo / redo /
//! crash replay / save-reopen are byte-identical and no new journal op is needed. The scene is
//! never modified here.
//!
//! Axes: the scene stores ZModeler space (Y up, nose toward -Z). Primitives are built around
//! their own origin with their main axis on local **+Y** (cylinder / cone / capsule height,
//! plane normal); rotate them with the transform.

use glam::{Mat4, Vec3};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_collision::Surface;
use upfit_scene::{Mesh, Scene};

use crate::MeshError;

/// Shape and size of a primitive (metres; segment counts are clamped to sane ranges).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PrimitiveShape {
    /// Axis-aligned box centred on the origin. `segments` = subdivisions along X, Y, Z (>= 1).
    Box { size: Vec3, segments: [u32; 3] },
    /// Cylinder along +Y, base at y = 0 (`centered`: from -h/2 to h/2). `sides` >= 3.
    Cylinder { radius: f32, height: f32, sides: u32, height_segments: u32, caps: bool, centered: bool },
    /// Cone / truncated cone along +Y: `radius_bottom` at the base, `radius_top` at the top
    /// (0 = a point). Base at y = 0 unless `centered`.
    Cone { radius_bottom: f32, radius_top: f32, height: f32, sides: u32, height_segments: u32, caps: bool, centered: bool },
    /// UV sphere centred on the origin, poles on Y. `segments` around (>= 3), `rings` from pole
    /// to pole (>= 2).
    Sphere { radius: f32, segments: u32, rings: u32 },
    /// Capsule along +Y centred on the origin: `height` = TOTAL length including both
    /// hemispheres (>= 2 x radius). `rings` = rings per hemisphere (>= 1).
    Capsule { radius: f32, height: f32, sides: u32, rings: u32, height_segments: u32 },
    /// Flat grid in the local XZ plane facing +Y, centred on the origin. `two_sided` adds the
    /// back faces (a single plane is invisible from behind in game).
    Plane { size: [f32; 2], segments: [u32; 2], two_sided: bool },
}

impl PrimitiveShape {
    /// Lower-case kind name (`box`, `cylinder`, ...): the default node name.
    pub fn kind_name(&self) -> &'static str {
        match self {
            PrimitiveShape::Box { .. } => "box",
            PrimitiveShape::Cylinder { .. } => "cylinder",
            PrimitiveShape::Cone { .. } => "cone",
            PrimitiveShape::Sphere { .. } => "sphere",
            PrimitiveShape::Capsule { .. } => "capsule",
            PrimitiveShape::Plane { .. } => "plane",
        }
    }

    /// True when the shape is a closed solid (no open edges) with its options.
    pub fn is_closed(&self) -> bool {
        match *self {
            PrimitiveShape::Box { .. } | PrimitiveShape::Sphere { .. } | PrimitiveShape::Capsule { .. } => true,
            PrimitiveShape::Cylinder { caps, .. } | PrimitiveShape::Cone { caps, .. } => caps,
            PrimitiveShape::Plane { .. } => false,
        }
    }
}

/// Which material a new primitive / polygon uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PrimitiveMaterial {
    /// This scene material index.
    Existing(usize),
    /// The scene default: the material used on most triangles under the parent's part (the
    /// parent and its descendants), else the most used material in the scene; a scene without
    /// materials gets a new `upfit_default` material with shader `vehicle_mesh` (so the
    /// exporter does not warn "no GTA shader"). See [`default_material`].
    #[default]
    Default,
}

/// Where the primitive goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PrimitiveTarget {
    /// A new plain mesh node (exported as its own part / bone, like a detached piece).
    Mesh,
    /// A `[COL]` collision mesh of part `parent` (compound slot mask 32), geometry baked into
    /// the part's space (the exporter places `[COL]` meshes with their part's transform), every
    /// triangle with `surface` (None = the part's vanilla default, `default_surface`). The
    /// collision model of Upfit has no native box / sphere / capsule bounds: every collision
    /// shape is a mesh (Geometry / BVH bound), so this is a mesh primitive.
    Collision { surface: Option<Surface> },
}

/// Options of [`add_primitive`].
#[derive(Debug, Clone, PartialEq)]
pub struct PrimitiveOptions {
    pub shape: PrimitiveShape,
    /// Parent node (None = top level; refused for `Collision`).
    pub parent: Option<usize>,
    /// Local transform of the new node relative to the parent (for `Collision`: where the shape
    /// sits in the part's space).
    pub transform: Mat4,
    pub material: PrimitiveMaterial,
    /// Node name (None = the shape's kind name; made unique by the copy naming rule).
    pub name: Option<String>,
    /// Number of UV channels to create (None = what the material's shader samples, at least 1;
    /// channel 1+ are copies of channel 0).
    pub uv_channels: Option<u8>,
    /// Add one white vertex colour set (vehicle shaders read Colour0; the exporter writes white
    /// when a mesh has none, so this only matters for vertex painting). Default true.
    pub vertex_colors: bool,
    pub target: PrimitiveTarget,
}

impl PrimitiveOptions {
    pub fn new(shape: PrimitiveShape, parent: Option<usize>) -> Self {
        PrimitiveOptions { shape, parent, transform: Mat4::IDENTITY, material: PrimitiveMaterial::Default, name: None, uv_channels: None, vertex_colors: true, target: PrimitiveTarget::Mesh }
    }
}

/// Result of [`add_primitive`].
#[derive(Debug, Clone)]
pub struct CreateOutcome {
    pub edit: SceneEdit,
    /// Index of the new node AFTER the edit is applied.
    pub node: usize,
    /// Index of the new mesh after the edit.
    pub mesh: usize,
    pub name: String,
    /// Material used (index after the edit; may be a newly added default material).
    pub material: usize,
    pub triangles: usize,
    pub vertices: usize,
    /// Plain-language notes (default material chosen, channels, collision budget, ...).
    pub notes: Vec<String>,
}

/// Build the mesh of a primitive (pure; for previews). `uv_channels` >= 1; positions in the
/// primitive's own space; one sub-mesh using `material`.
pub fn primitive_mesh(shape: &PrimitiveShape, uv_channels: u8, vertex_colors: bool, material: usize) -> Result<Mesh, MeshError> {
    crate::create_impl::primitive_mesh(shape, uv_channels, vertex_colors, material)
}

/// The material [`PrimitiveMaterial::Default`] resolves to for `parent` (None when the scene
/// has no materials: [`add_primitive`] then adds `upfit_default`).
pub fn default_material(scene: &Scene, parent: Option<usize>) -> Option<usize> {
    crate::create_impl::default_material(scene, parent)
}

/// Add a primitive as a new node (one undo step).
pub fn add_primitive(scene: &Scene, opts: &PrimitiveOptions) -> Result<CreateOutcome, MeshError> {
    crate::create_impl::add_primitive(scene, opts)
}

/// A point of a hand-built polygon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PolyPoint {
    /// Existing logical vertex (id of `Topology::for_node` on the scene passed in).
    Vertex(u32),
    /// New vertex at this position (node-local space, or world when
    /// [`PolygonOptions::world`]).
    Point(Vec3),
}

/// How the point list becomes faces (ZModeler `Create > Polygon`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PolyMode {
    /// One polygon through all points in order (3 = triangle, 4 = quad, more = n-gon),
    /// triangulated by ear clipping in its best-fit plane.
    #[default]
    Single,
    /// Triangles (p0, p[i], p[i+1]) around the first point.
    Fan,
    /// Triangle strip: (p0 p1 p2), (p2 p1 p3), (p2 p3 p4), ... (alternating so all face the
    /// same way).
    Strip,
}

/// Options of [`add_polygons`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PolygonOptions {
    pub mode: PolyMode,
    /// Material of the new faces (None = that of an adjacent face: the first existing vertex's
    /// most used material; else the mesh's first sub-mesh material).
    pub material: Option<usize>,
    /// Reverse the winding. By default the points run counter-clockwise seen from the side the
    /// new faces should face (the mesh's own winding convention is applied, see
    /// [`winding_sign`]); when the polygon shares an edge with existing faces, the winding is
    /// chosen to match them instead.
    pub flip: bool,
    /// `PolyPoint::Point` positions are world space.
    pub world: bool,
}

/// Append faces to `node`'s mesh from `points` (one undo step). New vertices copy the
/// attributes of the nearest existing vertex of the polygon (colours, light id) or of the mesh,
/// UVs are projected from the neighbouring existing vertices (affine fit) when there are 3+
/// of them in the polygon, else copied; normals of the new faces are recomputed (flat across
/// the new polygon's border, smooth inside it). Returns the new faces as `faces_after`.
pub fn add_polygons(scene: &Scene, node: usize, points: &[PolyPoint], opts: &PolygonOptions) -> Result<Option<crate::OpOutcome>, MeshError> {
    crate::create_impl::add_polygons(scene, node, points, opts)
}

/// What [`add_polygons`] would make, without an edit (live preview; the UI compares `normal`
/// with its view direction and sets [`PolygonOptions::flip`] so the faces look at the camera).
#[derive(Debug, Clone, PartialEq)]
pub struct PolygonPreview {
    /// New triangles in WORLD space, wound as they would be added.
    pub triangles: Vec<[Vec3; 3]>,
    /// Area-weighted world normal the new faces will SHADE with (their front side, in the mesh's
    /// winding convention, see [`winding_sign`]; unit; zero when degenerate).
    pub normal: Vec3,
}

/// Preview of [`add_polygons`] (same validation and winding rule; `Err` = the refusal reason).
pub fn polygon_preview(scene: &Scene, node: usize, points: &[PolyPoint], opts: &PolygonOptions) -> Result<PolygonPreview, MeshError> {
    let Some((_, local, sign)) = crate::create_impl::polygons(scene, node, points, opts)? else { return Ok(PolygonPreview { triangles: Vec::new(), normal: Vec3::ZERO }) };
    let w = scene.world_transform(node);
    let tris: Vec<[Vec3; 3]> = local.iter().map(|t| t.map(|p| w.transform_point3(p))).collect();
    let n: Vec3 = tris.iter().map(|t| (t[1] - t[0]).cross(t[2] - t[0])).sum::<Vec3>() * sign * w.determinant().signum();
    Ok(PolygonPreview { triangles: tris, normal: n.normalize_or_zero() })
}

/// Winding convention of a mesh: +1 when a face's stored normals agree with the right-hand rule
/// ((b - a) x (c - a), counter-clockwise seen from the front), -1 when they point the other way.
/// ZModeler scenes are mirrored, so the user's cars measure -1 (their faces run clockwise seen
/// from outside in scene space); the synthetic fixtures are +1. Measured by majority vote over
/// the node's faces (`Some(node)` with normals), else over the scene's meshes; +1 without data.
/// Every creating / patching operation builds new faces in the measured convention.
pub fn winding_sign(scene: &Scene, node: Option<usize>) -> f32 {
    crate::create_impl::winding_sign(scene, node)
}

/// Triangulate a simple polygon (3D points, any orientation) by ear clipping in its best-fit
/// plane. Returns triangles as indices into `pts`, wound like the polygon (counter-clockwise
/// about `normal`). Degenerate / self-intersecting input falls back to a fan.
pub fn triangulate_polygon(pts: &[Vec3]) -> (Vec<[u32; 3]>, Vec3) {
    crate::create_impl::triangulate(pts)
}

/// Faces of a mesh made by [`primitive_mesh`] that are open-edge borders (for tests: empty for
/// closed shapes).
pub fn open_edge_count(m: &Mesh) -> usize {
    let t = crate::Topology::new(m);
    (0..t.edge_count() as u32).filter(|&e| t.faces_of_edge(e).len() == 1).count()
}
