//! On-disk documents (`project.json`, `scene.json`) and their conversion
//! to/from [`upfit_scene::Scene`].
//!
//! The file format is defined by *these* types, not by upfit-scene's serde
//! derives, so refactors of the in-memory model cannot silently change the
//! format (a new enum variant upstream is a compile error here, on purpose).

use crate::hash::BlobHash;
use glam::Mat4;
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;
use std::fmt;
use upfit_scene as us;

pub const PROJECT_FORMAT: &str = "upfit-project";
pub const SCENE_FORMAT: &str = "upfit-scene";
pub const PROJECT_FORMAT_VERSION: u32 = 1;
pub const SCENE_FORMAT_VERSION: u32 = 1;

/// Stable node identity inside a project (survives reorders, deletes,
/// saves and reloads; referenced by journal ops). Never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub u64);

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// f32 that survives JSON bit-exactly: finite values are plain numbers
/// (shortest round-trip repr), NaN/inf are strings `"f32:<8 hex bits>"`.
#[derive(Clone, Copy, Debug)]
pub struct Fl(pub f32);

impl PartialEq for Fl {
    fn eq(&self, o: &Self) -> bool {
        self.0.to_bits() == o.0.to_bits()
    }
}

impl Serialize for Fl {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0.is_finite() {
            s.serialize_f32(self.0)
        } else {
            s.serialize_str(&format!("f32:{:08x}", self.0.to_bits()))
        }
    }
}

impl<'de> Deserialize<'de> for Fl {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl de::Visitor<'_> for V {
            type Value = Fl;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a number or \"f32:<hex bits>\"")
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Fl, E> {
                Ok(Fl(v as f32))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Fl, E> {
                Ok(Fl(v as f32))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Fl, E> {
                Ok(Fl(v as f32))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Fl, E> {
                let h = v.strip_prefix("f32:").ok_or_else(|| E::custom(format!("bad float {v:?}")))?;
                u32::from_str_radix(h, 16).map(|b| Fl(f32::from_bits(b))).map_err(E::custom)
            }
        }
        d.deserialize_any(V)
    }
}

/// Column-major 4x4 matrix (glam `to_cols_array` order).
pub type Mat16 = [Fl; 16];

pub fn mat_to(m: &Mat4) -> Mat16 {
    m.to_cols_array().map(Fl)
}
pub fn mat_from(m: &Mat16) -> Mat4 {
    Mat4::from_cols_array(&m.map(|f| f.0))
}

// ---------------------------------------------------------------- enums ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceDoc {
    Zmodeler,
    GltfRightHanded,
}

impl From<us::Space> for SpaceDoc {
    fn from(s: us::Space) -> Self {
        match s {
            us::Space::ZModeler => SpaceDoc::Zmodeler,
            us::Space::GltfRightHanded => SpaceDoc::GltfRightHanded,
        }
    }
}
impl From<SpaceDoc> for us::Space {
    fn from(s: SpaceDoc) -> Self {
        match s {
            SpaceDoc::Zmodeler => us::Space::ZModeler,
            SpaceDoc::GltfRightHanded => us::Space::GltfRightHanded,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKindDoc {
    Layer,
    Group,
    Dummy,
    Mesh,
    Compound,
}

impl From<us::NodeKind> for NodeKindDoc {
    fn from(k: us::NodeKind) -> Self {
        match k {
            us::NodeKind::Layer => NodeKindDoc::Layer,
            us::NodeKind::Group => NodeKindDoc::Group,
            us::NodeKind::Dummy => NodeKindDoc::Dummy,
            us::NodeKind::Mesh => NodeKindDoc::Mesh,
            us::NodeKind::Compound => NodeKindDoc::Compound,
        }
    }
}
impl From<NodeKindDoc> for us::NodeKind {
    fn from(k: NodeKindDoc) -> Self {
        match k {
            NodeKindDoc::Layer => us::NodeKind::Layer,
            NodeKindDoc::Group => us::NodeKind::Group,
            NodeKindDoc::Dummy => us::NodeKind::Dummy,
            NodeKindDoc::Mesh => us::NodeKind::Mesh,
            NodeKindDoc::Compound => us::NodeKind::Compound,
        }
    }
}

/// LOD slot: only the raw mask is stored; the level is derived on load
/// (`LodLevel::from_mask`), so the two can never disagree on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LodDoc {
    pub mask: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotDoc {
    Diffuse,
    Diffuse2,
    Normal,
    Dirt,
    Specular,
    Environment,
    Other(u32),
}

impl From<us::TextureSlot> for SlotDoc {
    fn from(s: us::TextureSlot) -> Self {
        use us::TextureSlot as T;
        match s {
            T::Diffuse => SlotDoc::Diffuse,
            T::Diffuse2 => SlotDoc::Diffuse2,
            T::Normal => SlotDoc::Normal,
            T::Dirt => SlotDoc::Dirt,
            T::Specular => SlotDoc::Specular,
            T::Environment => SlotDoc::Environment,
            T::Other(n) => SlotDoc::Other(n),
        }
    }
}
impl From<SlotDoc> for us::TextureSlot {
    fn from(s: SlotDoc) -> Self {
        use us::TextureSlot as T;
        match s {
            SlotDoc::Diffuse => T::Diffuse,
            SlotDoc::Diffuse2 => T::Diffuse2,
            SlotDoc::Normal => T::Normal,
            SlotDoc::Dirt => T::Dirt,
            SlotDoc::Specular => T::Specular,
            SlotDoc::Environment => T::Environment,
            SlotDoc::Other(n) => T::Other(n),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BucketDoc {
    Unassigned,
    Opaque,
    Decal,
    Cutout,
    Alpha,
    Emissive,
}

impl From<us::RenderBucket> for BucketDoc {
    fn from(b: us::RenderBucket) -> Self {
        use us::RenderBucket as B;
        match b {
            B::Unassigned => BucketDoc::Unassigned,
            B::Opaque => BucketDoc::Opaque,
            B::Decal => BucketDoc::Decal,
            B::Cutout => BucketDoc::Cutout,
            B::Alpha => BucketDoc::Alpha,
            B::Emissive => BucketDoc::Emissive,
        }
    }
}
impl From<BucketDoc> for us::RenderBucket {
    fn from(b: BucketDoc) -> Self {
        use us::RenderBucket as B;
        match b {
            BucketDoc::Unassigned => B::Unassigned,
            BucketDoc::Opaque => B::Opaque,
            BucketDoc::Decal => B::Decal,
            BucketDoc::Cutout => B::Cutout,
            BucketDoc::Alpha => B::Alpha,
            BucketDoc::Emissive => B::Emissive,
        }
    }
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

// ---------------------------------------------------------------- nodes ---

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeDoc {
    pub id: NodeId,
    pub name: String,
    pub kind: NodeKindDoc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<NodeId>,
    pub local: Mat16,
    /// Index into `scene.json` `meshes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lod: Option<LodDoc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored_matrix: Option<Mat16>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_class: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub flags: u32,
}

impl NodeDoc {
    pub fn from_node(n: &us::Node, id: NodeId, ids: &[NodeId]) -> Self {
        NodeDoc {
            id,
            name: n.name.clone(),
            kind: n.kind.into(),
            parent: n.parent.map(|p| ids[p]),
            children: n.children.iter().map(|&c| ids[c]).collect(),
            local: mat_to(&n.local),
            mesh: n.mesh,
            lod: n.lod.map(|l| LodDoc { mask: l.mask }),
            stored_matrix: n.stored_matrix.as_ref().map(mat_to),
            props: n.props.clone(),
            source_id: n.source_id,
            source_class: n.source_class.clone(),
            flags: n.flags,
        }
    }

    /// Node without links (parent/children resolved by the caller).
    pub fn to_node_unlinked(&self) -> us::Node {
        let mut n = us::Node::new(self.name.clone(), self.kind.into());
        n.local = mat_from(&self.local);
        n.mesh = self.mesh;
        n.lod = self.lod.map(|l| us::LodSlot::from_mask(l.mask));
        n.stored_matrix = self.stored_matrix.as_ref().map(mat_from);
        n.props = self.props.clone();
        n.source_id = self.source_id;
        n.source_class = self.source_class.clone();
        n.flags = self.flags;
        n
    }
}

// --------------------------------------------------------------- meshes ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubMeshDoc {
    pub material: usize,
    pub start: u32,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshDoc {
    pub name: String,
    /// `meshes/<blob>.bin`
    pub blob: BlobHash,
    /// Informational (the blob is authoritative).
    pub vertices: usize,
    pub indices: usize,
    pub submeshes: Vec<SubMeshDoc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<u32>,
}

impl MeshDoc {
    pub fn from_mesh(m: &us::Mesh, blob: BlobHash) -> Self {
        MeshDoc {
            name: m.name.clone(),
            blob,
            vertices: m.positions.len(),
            indices: m.indices.len(),
            submeshes: m.submeshes.iter().map(|s| SubMeshDoc { material: s.material, start: s.start, count: s.count }).collect(),
            source_id: m.source_id,
        }
    }
    /// Mesh with metadata only (geometry filled from the blob).
    pub fn to_mesh_shell(&self) -> us::Mesh {
        us::Mesh {
            name: self.name.clone(),
            submeshes: self.submeshes.iter().map(|s| us::SubMesh { material: s.material, start: s.start, count: s.count }).collect(),
            source_id: self.source_id,
            ..Default::default()
        }
    }
}

// ------------------------------------------------------------ materials ---

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextureRefDoc {
    pub slot: SlotDoc,
    /// Index into `scene.json` `textures`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<usize>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialDoc {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub textures: Vec<TextureRefDoc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_color: Option<[Fl; 4]>,
    pub bucket: BucketDoc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<u32>,
    /// Edited shader parameter block (Materials editor); absent = derived from the
    /// imported source data at export. Format v1 readers ignore it (serde default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader_params: Option<Vec<us::ShaderParam>>,
    /// `.sps` preset toggle (`nosplash` / `nowater`) of an edited `vehicle_paint1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Stored .z3d blend state (see `upfit_scene::Material::blend`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<[u32; 3]>,
}

impl MaterialDoc {
    pub fn from_material(m: &us::Material) -> Self {
        MaterialDoc {
            name: m.name.clone(),
            shader: m.shader.clone(),
            params: m.params.clone(),
            textures: m
                .textures
                .iter()
                .map(|t| TextureRefDoc { slot: t.slot.into(), texture: t.texture, name: t.name.clone() })
                .collect(),
            base_color: m.base_color.map(|c| c.map(Fl)),
            bucket: m.bucket.into(),
            source_id: m.source_id,
            shader_params: m.shader_params.clone(),
            preset: m.preset.clone(),
            blend: m.blend,
        }
    }
    pub fn to_material(&self) -> us::Material {
        let mut m = us::Material::named(self.name.clone());
        m.shader = self.shader.clone();
        m.params = self.params.clone();
        m.textures = self
            .textures
            .iter()
            .map(|t| us::TextureRef { slot: t.slot.into(), texture: t.texture, name: t.name.clone() })
            .collect();
        m.base_color = self.base_color.map(|c| c.map(|f| f.0));
        m.bucket = self.bucket.into();
        m.source_id = self.source_id;
        m.shader_params = self.shader_params.clone();
        m.preset = self.preset.clone();
        m.blend = self.blend;
        m
    }
}

// ------------------------------------------------------------- textures ---

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextureDoc {
    pub name: String,
    /// `textures/<blob>.dds`; None when the source had no DDS mapping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<BlobHash>,
    /// DDS file size in bytes (quick truncation check).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    pub format: String,
    pub dictionary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<u32>,
}

impl TextureDoc {
    pub fn from_texture(t: &us::Texture, blob: Option<BlobHash>) -> Self {
        TextureDoc {
            name: t.name.clone(),
            blob,
            size: t.dds.as_ref().map(|d| d.len() as u64),
            width: t.width,
            height: t.height,
            mip_levels: t.mip_levels,
            format: t.format.clone(),
            dictionary: t.dictionary.clone(),
            source_id: t.source_id,
        }
    }
    pub fn to_texture_shell(&self) -> us::Texture {
        us::Texture {
            name: self.name.clone(),
            dds: None,
            width: self.width,
            height: self.height,
            mip_levels: self.mip_levels,
            format: self.format.clone(),
            dictionary: self.dictionary.clone(),
            source_id: self.source_id,
        }
    }
}

// ------------------------------------------------------------ scene doc ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotKind {
    /// Explicit save (main scene.json and its history copy).
    Save,
    /// Background autosave (history only).
    Autosave,
}

/// Which journal state this scene corresponds to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateDoc {
    /// Journal timeline id (`history/journal.log` header must match).
    pub journal_id: String,
    /// Last journal seq included in this state; entries after it are
    /// replayed on open (crash recovery of unsaved edits).
    pub journal_seq: u64,
    pub saved_at: String,
    pub kind: SnapshotKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneDoc {
    pub format: String,
    pub format_version: u32,
    pub name: String,
    pub space: SpaceDoc,
    pub state: StateDoc,
    /// Next unused [`NodeId`].
    pub next_node_id: u64,
    pub roots: Vec<NodeId>,
    /// In `Scene::nodes` order.
    pub nodes: Vec<NodeDoc>,
    pub meshes: Vec<MeshDoc>,
    pub materials: Vec<MaterialDoc>,
    pub textures: Vec<TextureDoc>,
    /// Document properties (`upfit_scene::Scene::props`: lighting editor carcols data, siren
    /// limit). Absent in older projects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<(String, String)>,
}

impl SceneDoc {
    /// `ids[i]` is the id of `scene.nodes[i]`; `mesh_blobs[i]` /
    /// `tex_blobs[i]` the content hashes of meshes / textures.
    pub fn build(
        scene: &us::Scene,
        ids: &[NodeId],
        next_node_id: u64,
        mesh_blobs: &[BlobHash],
        tex_blobs: &[Option<BlobHash>],
        state: StateDoc,
    ) -> Self {
        SceneDoc {
            format: SCENE_FORMAT.into(),
            format_version: SCENE_FORMAT_VERSION,
            name: scene.name.clone(),
            space: scene.space.into(),
            state,
            next_node_id,
            roots: scene.roots.iter().map(|&r| ids[r]).collect(),
            nodes: scene.nodes.iter().zip(ids).map(|(n, &id)| NodeDoc::from_node(n, id, ids)).collect(),
            meshes: scene.meshes.iter().zip(mesh_blobs).map(|(m, &h)| MeshDoc::from_mesh(m, h)).collect(),
            materials: scene.materials.iter().map(MaterialDoc::from_material).collect(),
            textures: scene.textures.iter().zip(tex_blobs).map(|(t, &h)| TextureDoc::from_texture(t, h)).collect(),
            props: scene.props.clone(),
        }
    }

    /// Structural validation (dangling ids, cycles, bad indices). Returns
    /// the human-readable problems; empty = valid.
    pub fn validate(&self) -> Vec<String> {
        let mut errs = Vec::new();
        let mut index: HashMap<NodeId, usize> = HashMap::new();
        for (i, n) in self.nodes.iter().enumerate() {
            if index.insert(n.id, i).is_some() {
                errs.push(format!("duplicate node id {}", n.id));
            }
            if n.id.0 >= self.next_node_id {
                errs.push(format!("node id {} >= next_node_id {}", n.id, self.next_node_id));
            }
        }
        for n in &self.nodes {
            if let Some(p) = n.parent {
                match index.get(&p) {
                    None => errs.push(format!("node {} {:?}: parent {p} does not exist", n.id, n.name)),
                    Some(&pi) => {
                        if !self.nodes[pi].children.contains(&n.id) {
                            errs.push(format!("node {}: parent {p} does not list it as a child", n.id));
                        }
                    }
                }
            } else if !self.roots.contains(&n.id) {
                errs.push(format!("node {} {:?} has no parent and is not a root", n.id, n.name));
            }
            for c in &n.children {
                match index.get(c) {
                    None => errs.push(format!("node {}: child {c} does not exist", n.id)),
                    Some(&ci) if self.nodes[ci].parent != Some(n.id) => {
                        errs.push(format!("node {}: child {c} has a different parent", n.id))
                    }
                    _ => {}
                }
            }
            if let Some(m) = n.mesh {
                if m >= self.meshes.len() {
                    errs.push(format!("node {}: mesh index {m} out of range ({})", n.id, self.meshes.len()));
                }
            }
        }
        for r in &self.roots {
            match index.get(r) {
                None => errs.push(format!("root {r} does not exist")),
                Some(&ri) if self.nodes[ri].parent.is_some() => errs.push(format!("root {r} has a parent")),
                _ => {}
            }
        }
        // every node reachable exactly once from the roots (no cycles)
        if errs.is_empty() {
            let mut seen = vec![false; self.nodes.len()];
            let mut stack: Vec<(usize, usize)> = self.roots.iter().map(|r| (index[r], 0)).collect();
            while let Some((i, depth)) = stack.pop() {
                if let Err(e) = upfit_limits::check_depth("nodes", depth, upfit_limits::MAX_PROJECT_DEPTH) {
                    errs.push(format!("node {}: {e}", self.nodes[i].id));
                    break;
                }
                if std::mem::replace(&mut seen[i], true) {
                    errs.push(format!("node {} reached twice (cycle or shared child)", self.nodes[i].id));
                    break;
                }
                stack.extend(self.nodes[i].children.iter().map(|c| (index[c], depth + 1)));
            }
            if let Some(i) = seen.iter().position(|s| !s) {
                errs.push(format!("node {} unreachable from roots", self.nodes[i].id));
            }
        }
        for (mi, m) in self.meshes.iter().enumerate() {
            for s in &m.submeshes {
                if s.material >= self.materials.len() {
                    errs.push(format!("mesh #{mi} {:?}: submesh material {} out of range ({})", m.name, s.material, self.materials.len()));
                }
                if s.start as u64 + s.count as u64 > m.indices as u64 {
                    errs.push(format!("mesh #{mi} {:?}: submesh range {}+{} exceeds {} indices", m.name, s.start, s.count, m.indices));
                }
            }
        }
        for (ma, m) in self.materials.iter().enumerate() {
            for t in &m.textures {
                if let Some(ti) = t.texture {
                    if ti >= self.textures.len() {
                        errs.push(format!("material #{ma} {:?}: texture index {ti} out of range", m.name));
                    }
                }
            }
        }
        errs
    }

    /// Build the scene graph (meshes/textures without data) + node ids.
    /// Call [`SceneDoc::validate`] first.
    pub fn to_scene_shell(&self) -> (us::Scene, Vec<NodeId>) {
        let index: HashMap<NodeId, usize> = self.nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
        let mut scene = us::Scene { name: self.name.clone(), space: self.space.into(), ..Default::default() };
        for nd in &self.nodes {
            let mut n = nd.to_node_unlinked();
            n.parent = nd.parent.map(|p| index[&p]);
            n.children = nd.children.iter().map(|c| index[c]).collect();
            scene.nodes.push(n);
        }
        scene.roots = self.roots.iter().map(|r| index[r]).collect();
        scene.meshes = self.meshes.iter().map(MeshDoc::to_mesh_shell).collect();
        scene.materials = self.materials.iter().map(MaterialDoc::to_material).collect();
        scene.textures = self.textures.iter().map(TextureDoc::to_texture_shell).collect();
        scene.props = self.props.clone();
        (scene, self.nodes.iter().map(|n| n.id).collect())
    }
}

// ---------------------------------------------------------- project.json --

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Autosave interval the app should pass to `Project::autosave`.
    #[serde(default = "d_autosave")]
    pub autosave_interval_secs: u64,
    /// Rolling snapshots kept per kind (autosave / save) under `history/`.
    #[serde(default = "d_keep")]
    pub history_keep: usize,
    /// Undo entries kept when the journal is compacted on save.
    #[serde(default = "d_undo")]
    pub undo_limit: usize,
    /// fsync the journal after every op (crash-proof undo; ~ms per op).
    #[serde(default = "d_true")]
    pub journal_fsync: bool,
    #[serde(default)]
    pub mesh_codec: crate::blob::MeshCodec,
    /// Keys written by newer versions are preserved verbatim.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

fn d_autosave() -> u64 {
    120
}
fn d_keep() -> usize {
    20
}
fn d_undo() -> usize {
    1000
}
fn d_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            autosave_interval_secs: d_autosave(),
            history_keep: d_keep(),
            undo_limit: d_undo(),
            journal_fsync: true,
            mesh_codec: Default::default(),
            extra: Default::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub format_version: u32,
    pub name: String,
    pub created: String,
    pub modified: String,
    pub generator: String,
    #[serde(default)]
    pub settings: Settings,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Manifest {
    pub fn new(name: &str) -> Self {
        let now = crate::time::now_rfc3339();
        Manifest {
            format: PROJECT_FORMAT.into(),
            format_version: PROJECT_FORMAT_VERSION,
            name: name.into(),
            created: now.clone(),
            modified: now,
            generator: format!("upfit-project {}", env!("CARGO_PKG_VERSION")),
            settings: Settings::default(),
            extra: Default::default(),
        }
    }
}
