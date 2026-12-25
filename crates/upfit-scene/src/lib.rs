//! Engine-agnostic scene model shared by Upfit importers (z3d, later RAGE),
//! the editor app and exporters (glTF today, RAGE later).
//!
//! Rules
//! * No format-specific code lives here. Importers convert *into* [`Scene`].
//! * Transforms are glam [`Mat4`] in the usual column-vector convention
//!   (`world = parent_world * local`).
//! * Geometry is stored in the *source* coordinate space; [`Scene::space`]
//!   says which one. Exporters convert (e.g. the glTF exporter mirrors X for
//!   [`Space::ZModeler`]).
//! * Meshes are triangle lists (u32 indices) split into [`SubMesh`] ranges by
//!   material, ready for a GPU upload.
#![forbid(unsafe_code)]

pub mod edit;
pub mod edit_rig;
pub mod edit_faces;
pub mod edit_collision;
pub mod edit_lod;
pub mod edit_mesh;
pub mod edit_axis;
pub mod edit_instance;
pub mod refimg;
pub mod changes;
mod changes_impl;
pub mod disabled;
pub mod joint;
pub mod gltf;
pub mod vcol;

use glam::Mat4;
use serde::{Deserialize, Serialize};

pub use glam;

/// Coordinate system of the stored geometry and transforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Space {
    /// ZModeler3 space: Y-up, front at -Z, mirrored vs. a right-handed frame
    /// (a LHD steering wheel sits at +X). Raw values as stored in .z3d.
    #[default]
    ZModeler,
    /// glTF / right-handed Y-up.
    GltfRightHanded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    /// Scene layer (ZModeler has 4). Pure grouping; exporters may flatten it.
    Layer,
    /// Plain transform/grouping node (e.g. ZModeler CNode "#Root_0").
    Group,
    /// Helper / bone / dummy.
    Dummy,
    /// Node carrying geometry ([`Node::mesh`]).
    Mesh,
    /// LOD container: its children are LOD slots ([`Node::lod`] set on them).
    Compound,
}

/// LOD level of a compound-slot child.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LodLevel {
    /// Slot that is not a LOD (dummies hanging off a compound, mask 0).
    None,
    L(u8),
    Collision,
    Other(u32),
}

impl LodLevel {
    pub fn from_mask(mask: u32) -> Self {
        match mask {
            0 => LodLevel::None,
            1 => LodLevel::L(0),
            2 => LodLevel::L(1),
            4 => LodLevel::L(2),
            8 => LodLevel::L(3),
            16 => LodLevel::L(4),
            32 => LodLevel::Collision,
            m => LodLevel::Other(m),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LodSlot {
    /// Raw mask as stored by the source (ZModeler: 0,1,2,4,8,16,32).
    pub mask: u32,
    pub level: LodLevel,
}

impl LodSlot {
    pub fn from_mask(mask: u32) -> Self {
        LodSlot { mask, level: LodLevel::from_mask(mask) }
    }
    /// True for the highest detail level (and non-LOD slots).
    pub fn is_l0_or_none(&self) -> bool {
        self.mask == 0 || self.mask == 1
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    /// Local transform relative to `parent` (column-vector convention).
    pub local: Mat4,
    pub kind: NodeKind,
    pub mesh: Option<usize>,
    /// Set on children of a [`NodeKind::Compound`] node.
    pub lod: Option<LodSlot>,
    /// Source-stored matrix when it is not used as `local` (ZModeler compound
    /// slot children are placed at the compound; their own matrix is kept here).
    pub stored_matrix: Option<Mat4>,
    /// Key/value user properties (GTA bone props, etc.).
    pub props: Vec<(String, String)>,
    /// Object id in the source file, for round-trip/debug.
    pub source_id: Option<u32>,
    pub source_class: Option<String>,
    pub flags: u32,
}

impl Node {
    pub fn new(name: impl Into<String>, kind: NodeKind) -> Self {
        Node {
            name: name.into(),
            parent: None,
            children: Vec::new(),
            local: Mat4::IDENTITY,
            kind,
            mesh: None,
            lod: None,
            stored_matrix: None,
            props: Vec::new(),
            source_id: None,
            source_class: None,
            flags: 0,
        }
    }
}

/// Index range of [`Mesh::indices`] drawn with one material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubMesh {
    /// Index into [`Scene::materials`].
    pub material: usize,
    /// First index (not triangle) into [`Mesh::indices`].
    pub start: u32,
    /// Number of indices (multiple of 3).
    pub count: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Mesh {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    /// Unit length; degenerate source normals replaced by +Y.
    pub normals: Option<Vec<[f32; 3]>>,
    /// xyz unit, w = +-1. Only present when the source tangents are valid.
    pub tangents: Option<Vec<[f32; 4]>>,
    /// UV sets in channel order.
    pub uvs: Vec<Vec<[f32; 2]>>,
    /// Vertex colour sets, RGBA8.
    pub colors: Vec<Vec<[u8; 4]>>,
    /// Triangle list.
    pub indices: Vec<u32>,
    pub submeshes: Vec<SubMesh>,
    /// Object id in the source file.
    pub source_id: Option<u32>,
}

impl Mesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }
    /// Axis-aligned bounds of the positions (None when empty).
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let first = *self.positions.first()?;
        let mut lo = first;
        let mut hi = first;
        for p in &self.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        Some((lo, hi))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextureSlot {
    Diffuse,
    Diffuse2,
    Normal,
    Dirt,
    Specular,
    Environment,
    Other(u32),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextureRef {
    pub slot: TextureSlot,
    /// Index into [`Scene::textures`] when resolvable.
    pub texture: Option<usize>,
    pub name: String,
}

/// Draw-order bucket (RAGE render bucket). Placeholder until the RAGE rules
/// are implemented; importers set `Unassigned`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RenderBucket {
    #[default]
    Unassigned,
    Opaque,
    Decal,
    Cutout,
    Alpha,
    Emissive,
}

/// Value of one entry of an edited shader parameter block ([`Material::shader_params`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamValue {
    /// float4 registers (1 for most parameters, 2/4/5 for the engine matrices/tables).
    Vectors(Vec<[f32; 4]>),
    /// Texture sampler bound by name (`None` = empty slot). Names are references: the exporter
    /// embeds a scene texture of that name in the vehicle .ytd, else the game resolves it from
    /// a shared dictionary (vehshare, ...).
    Texture(Option<String>),
}

/// One entry of an edited shader parameter block, in the shader's signature order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShaderParam {
    /// Parameter name as in the shader signature (`specularIntensityMult`, `DiffuseSampler`).
    pub name: String,
    pub value: ParamValue,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    /// GTA shader name (e.g. "vehicle_paint1"), None for plain materials.
    pub shader: Option<String>,
    /// Shader parameters as name/value strings (as authored).
    pub params: Vec<(String, String)>,
    pub textures: Vec<TextureRef>,
    /// Display colour hint (RGBA, linear 0..1) when the source has one.
    pub base_color: Option<[f32; 4]>,
    pub bucket: RenderBucket,
    pub source_id: Option<u32>,
    /// The complete shader parameter block as edited in the Materials editor, in
    /// the shader's signature order. `None` = never edited: exporters derive the block from the
    /// source data (`shader`, `params`, `textures`, name tags). When `Some`, it is authoritative.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader_params: Option<Vec<ShaderParam>>,
    /// Shader preset variant (`.sps`) when the shader has several: `"nosplash"` / `"nowater"`
    /// for `vehicle_paint1` (draw bucket 4 / 5). `None` = the shader's default preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Blend state stored by ZModeler in a .z3d material, `[source, destination,
    /// alpha clip]` as D3D9 blend factors (2 / 1 = no alpha blend, 5 / 6 = standard alpha
    /// blend). `None` = not stored (e.g. a .yft import): the viewport uses the shader family.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<[u32; 3]>,
}

impl Material {
    pub fn named(name: impl Into<String>) -> Self {
        Material {
            name: name.into(),
            shader: None,
            params: Vec::new(),
            textures: Vec::new(),
            base_color: None,
            bucket: RenderBucket::Unassigned,
            source_id: None,
            shader_params: None,
            preset: None,
            blend: None,
        }
    }

    /// Edited parameter value by name (case-insensitive), when the block is materialised.
    pub fn param_value(&self, name: &str) -> Option<&ParamValue> {
        self.shader_params.as_ref()?.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| &p.value)
    }

    /// First register of an edited vector parameter.
    pub fn param_vec(&self, name: &str) -> Option<[f32; 4]> {
        match self.param_value(name)? {
            ParamValue::Vectors(v) => v.first().copied(),
            ParamValue::Texture(_) => None,
        }
    }

    /// Set an edited parameter (must exist in the materialised block). Returns false when the
    /// block is not materialised or has no such parameter.
    pub fn set_param_value(&mut self, name: &str, value: ParamValue) -> bool {
        let Some(ps) = self.shader_params.as_mut() else { return false };
        match ps.iter_mut().find(|p| p.name.eq_ignore_ascii_case(name)) {
            Some(p) => {
                p.value = value;
                true
            }
            None => false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Texture {
    pub name: String,
    /// Complete .dds file (header + all mips). None when the source pixel
    /// format has no DDS mapping yet.
    #[serde(skip)]
    pub dds: Option<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    /// Source format name (e.g. "DXT5", "DXGI:BC7_UNORM", "D3D:A8R8G8B8").
    pub format: String,
    /// Texture dictionary the source assigns it to (e.g. "vertex.ytd").
    pub dictionary: String,
    pub source_id: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Scene {
    pub name: String,
    pub space: Space,
    pub nodes: Vec<Node>,
    /// Top-level nodes (no parent), in order.
    pub roots: Vec<usize>,
    pub meshes: Vec<Mesh>,
    pub materials: Vec<Material>,
    pub textures: Vec<Texture>,
    /// Document-level properties (key -> text), edited through
    /// [`edit::SceneEdit::SetSceneProp`]. Keys in use: `upfit.carcols.sirens` /
    /// `upfit.carcols.lights` (JSON of the lighting editor's siren / light setting),
    /// `upfit.siren_limit` (`20` or `32`, SirenSetting Limit Adjuster). Unknown keys survive.
    #[serde(default)]
    pub props: Vec<(String, String)>,
}

impl Scene {
    /// Document property `key`.
    pub fn prop(&self, key: &str) -> Option<&str> {
        self.props.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Copy of the document with every texture's pixel data (`dds`) left out: what a
    /// worker thread needs for geometry work (export dry runs, mesh ops, measurements) without
    /// copying ~30 MB of DDS. Texture names / sizes / formats stay, so indices remain valid.
    pub fn clone_without_textures(&self) -> Scene {
        Scene {
            name: self.name.clone(),
            space: self.space,
            nodes: self.nodes.clone(),
            roots: self.roots.clone(),
            meshes: self.meshes.clone(),
            materials: self.materials.clone(),
            textures: self
                .textures
                .iter()
                .map(|t| Texture {
                    name: t.name.clone(),
                    dds: None,
                    width: t.width,
                    height: t.height,
                    mip_levels: t.mip_levels,
                    format: t.format.clone(),
                    dictionary: t.dictionary.clone(),
                    source_id: t.source_id,
                })
                .collect(),
            props: self.props.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneStats {
    pub nodes: usize,
    pub mesh_nodes: usize,
    pub meshes: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub materials: usize,
    pub textures: usize,
}

impl Scene {
    /// Append a node, linking it to `parent` (or the roots).
    pub fn add_node(&mut self, mut node: Node, parent: Option<usize>) -> usize {
        let idx = self.nodes.len();
        node.parent = parent;
        self.nodes.push(node);
        match parent {
            Some(p) => self.nodes[p].children.push(idx),
            None => self.roots.push(idx),
        }
        idx
    }

    /// World transform of a node (product of locals up to the root).
    pub fn world_transform(&self, mut idx: usize) -> Mat4 {
        let mut m = self.nodes[idx].local;
        while let Some(p) = self.nodes[idx].parent {
            m = self.nodes[p].local * m;
            idx = p;
        }
        m
    }

    /// Depth-first pre-order visit of all nodes.
    pub fn walk(&self, mut f: impl FnMut(usize, usize)) {
        fn rec(s: &Scene, i: usize, d: usize, f: &mut dyn FnMut(usize, usize)) {
            f(i, d);
            for &c in &s.nodes[i].children {
                rec(s, c, d + 1, f);
            }
        }
        for &r in &self.roots {
            rec(self, r, 0, &mut f);
        }
    }

    pub fn stats(&self) -> SceneStats {
        SceneStats {
            nodes: self.nodes.len(),
            mesh_nodes: self.nodes.iter().filter(|n| n.mesh.is_some()).count(),
            meshes: self.meshes.len(),
            vertices: self.meshes.iter().map(|m| m.vertex_count()).sum(),
            triangles: self.meshes.iter().map(|m| m.triangle_count()).sum(),
            materials: self.materials.len(),
            textures: self.textures.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn world_transform_composes() {
        let mut s = Scene::default();
        let mut a = Node::new("a", NodeKind::Group);
        a.local = Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0));
        let a = s.add_node(a, None);
        let mut b = Node::new("b", NodeKind::Dummy);
        b.local = Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0));
        let b = s.add_node(b, Some(a));
        let w = s.world_transform(b);
        assert_eq!(w.w_axis.truncate(), Vec3::new(1.0, 2.0, 0.0));
        assert_eq!(s.roots, vec![a]);
        assert_eq!(s.nodes[a].children, vec![b]);
    }

    #[test]
    fn lod_masks() {
        assert_eq!(LodLevel::from_mask(1), LodLevel::L(0));
        assert_eq!(LodLevel::from_mask(16), LodLevel::L(4));
        assert_eq!(LodLevel::from_mask(32), LodLevel::Collision);
        assert!(LodSlot::from_mask(0).is_l0_or_none());
        assert!(!LodSlot::from_mask(2).is_l0_or_none());
    }
}
