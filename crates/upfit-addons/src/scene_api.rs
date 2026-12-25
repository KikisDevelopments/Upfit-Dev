//! Host API v2, scene side: what `upfit.scene.*` does.
//!
//! A [`Session`] lives for one host -> script call. Reads look at the caller's document; the first
//! edit makes a private working copy (texture bytes left out), and every edit after that is one of
//! the core's existing [`SceneEdit`]s, applied to the copy and collected. When the call ends well
//! the collected edits come back as ONE [`SceneEdit::Batch`] for the caller to apply through its
//! own undo stack and journal; the caller's document is never touched here, so a failed action
//! cannot leave anything behind.
//!
//! Node ids handed to scripts are the node's index in the caller's document. Inside one action an
//! id keeps meaning the same node although deletes shift the indices; nodes the action creates
//! get fresh ids. After the call the ids are the document's indices again.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use glam::{EulerRot, Mat4, Quat, Vec3};
use serde_json::{json, Map, Value};
use upfit_export::{material as mat, rig_check};
use upfit_mesh::copy::{copy_node, CopyMesh, CopyOptions, CopyParent, MirrorSpec};
use upfit_mesh::ops::MirrorAxis;
use upfit_meta::template;
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_rig::{self as rig, RigEdit};
use upfit_scene::{LodLevel, Mesh, NodeKind, ParamValue, Scene, TextureSlot};
use upfit_sdk::{limits, NodeFilter};

/// The document a call works on, with the view state only the app knows.
#[derive(Debug, Clone, Copy)]
pub struct DocView<'a> {
    pub scene: &'a Scene,
    /// Selected nodes (indices).
    pub selection: &'a [usize],
    /// Nodes hidden in the viewport (indices); empty when there is no viewport.
    pub hidden: &'a [usize],
}

impl<'a> DocView<'a> {
    pub fn new(scene: &'a Scene) -> DocView<'a> {
        DocView { scene, selection: &[], hidden: &[] }
    }
}

type R<T = Value> = Result<T, String>;

/// Read functions (capability `scene.read`): name, description.
pub const READ: &[(&str, &str)] = &[
    ("info", "`info()` -> `{name, space, nodes, meshes, materials, textures, vertices, triangles}`."),
    ("nodes", "`nodes({parent=, kind=, name=, has_mesh=, offset=1, limit=200})` -> `{items, total, next}`: node summaries in scene order, `parent` = only children of that id, `name` with `*` wildcards; `next` = offset of the next page or nil; `limit` at most 1000."),
    ("node", "`node(id)` -> the summary plus `path, children, local, world` (each `{position, rotation, scale, matrix}`; rotation = XYZ degrees, matrix = 16 numbers by column), `props`, `long_props` (sizes of values over 4 KB: read them with `prop`) and `mesh` (as `mesh(id)`). A summary is `{id, name, kind, parent, child_count, visible, disabled, level, vertices, triangles, position}`; `level` = `\"L0\"`..`\"L4\"`, `\"COL\"` or nil; `position` = world."),
    ("find", "`find(name_or_path)` -> id or nil. A path (`chassis/door_dside_f`) is matched from the top or from any node down; a name takes the first exact match, then ignoring case, then ignoring `[ ]` around it (`wheel_lf` finds `[wheel_lf]`)."),
    ("prop", "`prop(id, key)` -> text or nil."),
    ("bounds", "`bounds(id)` -> `{min, max, center, size}` of the geometry of the node and everything below it, in the world (collision meshes left out); nil when there is none."),
    ("mesh", "`mesh(id)` -> `{vertices, triangles, level, bounds, uv_channels, color_sets, users, submeshes = {{index, material, triangles}}}` of the node's own geometry, nil when it has none; `users` = nodes sharing the geometry."),
    ("bones", "`bones()` -> the skeleton the exporter builds: list of `{id, name, parent, role, tag, light_id, levels, joint, joint_source}` (`id` nil for a generated root, `parent` = bone name, `joint` = text as in `upfit.joint`)."),
    ("materials", "`materials({name=, shader=, offset=1, limit=200})` -> `{items = {{id, name, shader, uses, edited}}, total, next}`; ids are places in the material list (0 = top)."),
    ("material", "`material(id)` -> `{id, name, shader, preset, uses, edited, params = {{name, kind, value}}, textures = {{slot, name}}}`: the block that will be exported; `kind` = `vector`, `texture`, `constant` or `runtime` (the last two cannot be set)."),
    ("textures", "`textures({offset=1, limit=200})` -> `{items = {{name, width, height, mips, format}}, total, next}`."),
    ("selection", "`selection()` -> list of selected node ids."),
    ("selected_faces", "`selected_faces()` -> `{node, faces}`: the faces selected in the mesh tools when the action started, nil when there are none. Faces are numbered from 0 within the node's geometry."),
    ("face_at", "`face_at(id, {x, y, z})` -> `face, distance`: the face of the node's own geometry closest to a world point (such as a `point` pick)."),
    ("faces", "`faces(id, {linked_to = face or {faces}, submesh =, min = {x, y, z}, max = {x, y, z}})` -> list of face numbers that match everything given: connected to a face, in one entry of `mesh(id).submeshes`, centre inside a world box. Numbers hold until the geometry changes."),
    ("texture_colors", "`texture_colors(id or {ids}, {below = false, submesh =, slot = \"DiffuseSampler\"})` -> list of `{material, texture, color, rgb, alpha, share, samples, partial, problem}`, largest area first: the average colour of the texture under the faces, per material. `color` = `\"#RRGGBB\"`, `rgb` = the same as 0..1; transparent pixels count less, `alpha` is their mean; `share` = part of the surface. The material's tint is not in it. `below` adds the geometry below the node (collision left out). `color` is nil when the texture cannot be read (`problem` says why). At most 2048 pixels per material and 0.25 s per call (`partial` = cut short)."),
    ("facing", "`facing(id)` -> `{yaw, pitch, roll}` in degrees, vehicle terms (yaw 0 = front, 90 = the car's left, 180 = rear: the sign of the carcols `delta`)."),
    ("context", "`context()` -> the v1 `ctx` table (extras, sirens, siren setting, package ...)."),
    ("identity", "`identity()` -> the names and ids the package will carry: `{model_name, txd_name, handling_id, game_name, make_name, display_name, display_make, audio_name_hash, vehicle_type, vehicle_class, siren_id, from_template, game_name_problems = {{code, message}}}`. The same table is `ctx.identity` in `validate`, `export` ... of a v2 add-on (fields: the `identity` rows of the `ctx` table)."),
    ("meta", "`meta(file, field)` -> text or nil; `file` = `vehicles`, `handling` or `project` (`author`, `title`, `credits`, `display_name`, `make_name`: the last two are the texts the game shows for the car and its make)."),
    ("name_taken", "`name_taken(name, [except_id])` -> is there a node whose bone name is the same (case, `_L0`..`_L4` and `[ ]` ignored)? The exporter merges such nodes into one bone."),
    ("unique_name", "`unique_name(name)` -> `name`, or the next free one (`siren1` -> `siren2`, `bar` -> `bar_copy`)."),
];

/// Edit functions (capability `scene.edit`): name, description.
pub const EDIT: &[(&str, &str)] = &[
    ("label", "`label(text)`: what the undo entry says after the add-on's name (default: the command title / button text)."),
    ("rename", "`rename(id, name)`. The chassis cannot be renamed."),
    ("reparent", "`reparent(id, parent_id or nil, {keep_world = true})`: move under another node, at the end (nil = top level)."),
    ("set_transform", "`set_transform(id, {position=, rotation=, scale=} or {matrix=})`: replace parts of the LOCAL transform (rotation = XYZ degrees). Children follow."),
    ("move", "`move(id, {x, y, z}, [\"world\" | \"local\"])`: metres, default world."),
    ("move_to", "`move_to(id, {x, y, z})`: put the node's origin at a world point."),
    ("rotate", "`rotate(id, axis, degrees, [\"local\" | \"world\"])`: about the node's own origin; axis `\"x\"`, `\"y\"`, `\"z\"` or a vector; default its own axes."),
    ("scale", "`scale(id, factor or {x, y, z})`: along its own axes, multiplied onto the current scale."),
    ("set_facing", "`set_facing(id, yaw)`: turn the node's axes to face a direction (degrees as in `facing`); geometry and children stay where they are."),
    ("center_axis", "`center_axis(id)`: put the node's origin at the centre of its geometry; nothing moves in the world."),
    ("reset_axis", "`reset_axis(id, [\"orientation\" | \"full\"])`: axes parallel to the world with scale 1 (a scale is baked into the geometry); `full` also puts the origin at the world origin. Default orientation; nothing moves in the world."),
    ("set_joint", "`set_joint(id, {type = \"hinge\" or \"slide\" or \"none\", axis = \"X\"/\"Y\"/\"Z\", min=, max=} or nil)`: how a bone moves. Axes are the bone's own (+X right, +Y front, +Z up when unturned); `min` / `max` are degrees for a hinge, metres for a slide, 0 = as modelled, so a drawer that comes out 0.5 m to the rear is `{type = \"slide\", axis = \"Y\", min = -0.5}`. nil goes back to the default for the name. The part also needs collision (`add_collision`), and its name decides what opens it in the game."),
    ("set_prop", "`set_prop(id, key, text or nil)`: node property (nil removes it). Light IDs stored per vertex are `upfit.vertex_ids` = `\"<vertices>:<id>\"`."),
    ("create_dummy", "`create_dummy({name=, parent=, position=, rotation=, scale=, props=})` -> id. `position` = world; no `parent` = under the chassis (top level without one). The name must be free."),
    ("duplicate", "`duplicate(id, {name=, parent=, offset=, children = true, mirror = \"x\", instance = false})` -> `new_id, {{from, to}, ...}`. Rules of the Copy tool: free names, new geometry unless `instance`."),
    ("delete", "`delete(id or {ids})`: with everything below. Refused for top-level nodes and anything holding the chassis."),
    ("detach", "`detach(id, submesh or {faces}, {name=, keep = false})` -> id: move one entry of `mesh(id).submeshes` (by `index`), or a list of faces (from `faces`, `face_at`, `selected_faces`), into a new mesh node beside it; `keep` leaves it in the source too."),
    ("add_collision", "`add_collision(id, {shape = \"box\", size=, center=, offset=, surface=})` -> `id, bone`: give the bone the part belongs to a collision shape. The box is fitted to the part and everything below it, along the part's own axes; `size` (metres) and `center` (world point) replace the fitted ones, `offset` (metres, part's axes) moves it. `shape = \"hull\"` wraps the geometry instead (`max_triangles`, 64). `surface` = a name such as `\"CAR_METAL\"` or its number (default: what vanilla uses for that part)."),
    ("make_compound", "`make_compound(id)`: Convert to Compound (the node's mesh becomes detail level L0) -> id of the part."),
    ("select", "`select({ids})`: the selection after the action (not an undo step by itself)."),
    ("set_param", "`set_param(material_id, name, value)`: number (first component), up to 4 numbers, or a texture name / `false` (empty) for a texture slot."),
    ("set_shader", "`set_shader(material_id, shader)`: values that exist in both shaders are kept."),
    ("assign_material", "`assign_material(id, material_id, [submesh])`: whole geometry of the node, or one entry of `mesh(id).submeshes` by its `index`."),
    ("duplicate_material", "`duplicate_material(material_id, name)` -> id of the copy (added at the end)."),
    ("move_material", "`move_material(material_id, to)`: change its place in the material list (0 = top) -> its new id; the ids of the materials in between shift by one."),
    ("set_meta", "`set_meta(file, field, value)`: `vehicles` / `handling` field of the project's own model, or `project` `author` / `title` / `credits` / `display_name` / `make_name`."),
    ("set_siren_setting", "`set_siren_setting(table)`: replace the whole siren setting (`context().siren_setting_full`, changed)."),
];

pub fn is_edit(name: &str) -> bool {
    EDIT.iter().any(|e| e.0 == name)
}

/// One running call.
pub(crate) struct Session<'a> {
    doc: DocView<'a>,
    work: Option<Scene>,
    edits: Vec<SceneEdit>,
    /// index -> script id, once an edit moved indices.
    order: Option<Vec<usize>>,
    index: HashMap<usize, usize>,
    next_id: usize,
    new_vertices: usize,
    new_nodes: usize,
    /// [`weight`] of `edits`
    held: usize,
    select: Option<Vec<usize>>,
    pub label: Option<String>,
    /// Faces selected in the app's mesh tools: (node id, face numbers).
    pub faces: Option<(usize, Vec<u32>)>,
    /// Texture bytes for a document without them.
    pub textures: crate::TextureBook,
}

mod more;
pub use more::LIBRARY;

fn arg(a: &[Value], i: usize) -> &Value {
    a.get(i).unwrap_or(&Value::Null)
}

fn whole(v: &Value) -> Option<usize> {
    v.as_u64().map(|x| x as usize).or_else(|| v.as_f64().filter(|f| *f >= 0.0 && f.fract() == 0.0 && *f < 1e15).map(|f| f as usize))
}

fn text<'v>(v: &'v Value, what: &str) -> R<&'v str> {
    v.as_str().ok_or_else(|| format!("{what} must be text"))
}

fn vec3(v: &Value, what: &str) -> R<Vec3> {
    let bad = || format!("{what} must be three numbers {{x, y, z}}");
    let g = |i: usize, k: &str| v.get(i).or_else(|| v.get(k)).and_then(Value::as_f64).map(|f| f as f32).filter(|f| f.is_finite()).ok_or_else(bad);
    if v.as_array().is_some_and(|a| a.len() != 3) {
        return Err(bad());
    }
    Ok(Vec3::new(g(0, "x")?, g(1, "y")?, g(2, "z")?))
}

fn quat(deg: Vec3) -> Quat {
    Quat::from_euler(EulerRot::XYZ, deg.x.to_radians(), deg.y.to_radians(), deg.z.to_radians())
}

fn arr(v: Vec3) -> [f32; 3] {
    v.to_array()
}

fn transform_json(m: Mat4) -> Value {
    let (s, r, t) = m.to_scale_rotation_translation();
    let (x, y, z) = r.to_euler(EulerRot::XYZ);
    json!({"position": arr(t), "rotation": [x.to_degrees(), y.to_degrees(), z.to_degrees()], "scale": arr(s), "matrix": m.to_cols_array()})
}

/// Known keys of an options table (typos are errors).
fn opts<'v>(v: &'v Value, keys: &[&str], what: &str) -> R<&'v Map<String, Value>> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    match v {
        Value::Null => Ok(EMPTY.get_or_init(Map::new)),
        Value::Object(m) => match m.keys().find(|k| !keys.contains(&k.as_str())) {
            Some(k) => Err(format!("{what} has no option `{k}` (it takes {})", keys.join(", "))),
            None => Ok(m),
        },
        _ => Err(format!("{what} takes a table of options")),
    }
}

fn level_of(s: &Scene, i: usize) -> Option<String> {
    let n = &s.nodes[i];
    match n.lod.map(|l| l.level) {
        Some(LodLevel::L(k)) => Some(format!("L{k}")),
        Some(LodLevel::Collision) => Some("COL".into()),
        Some(_) => None,
        None if n.kind != NodeKind::Mesh => None,
        None if n.name.to_ascii_lowercase().contains("[col]") => Some("COL".into()),
        None => upfit_export::rig::name_level(&n.name).map(|k| format!("L{k}")),
    }
}

fn check_name(name: &str) -> R<&str> {
    let t = name.trim();
    if t.is_empty() || t.len() > limits::NAME || t.chars().any(char::is_control) {
        return Err(format!("a name must be 1-{} bytes without control characters", limits::NAME));
    }
    Ok(t)
}

fn finite(m: &Mat4) -> R<()> {
    if !m.is_finite() || m.determinant().abs() < 1e-18 {
        return Err("that would flatten the node to nothing or give it an impossible place".into());
    }
    Ok(())
}

fn uses(s: &Scene, m: usize) -> usize {
    s.meshes.iter().flat_map(|x| &x.submeshes).filter(|x| x.material == m).count()
}

/// Bytes of the property texts `e` keeps. A changed property keeps the node's whole list twice.
fn weight(e: &SceneEdit) -> usize {
    let list = |v: &[(String, String)]| v.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>();
    let one = |v: &Option<String>| v.as_ref().map_or(0, String::len);
    match e {
        SceneEdit::SetSceneProp { from, to, .. } | SceneEdit::SetNodeProp { from, to, .. } => one(from) + one(to),
        SceneEdit::Rig(r) => match &**r {
            RigEdit::SetProps { from, to, .. } => list(from) + list(to),
            RigEdit::InsertNode { node, .. } | RigEdit::RemoveNode { node, .. } => list(&node.props),
            _ => 0,
        },
        SceneEdit::Batch { edits, .. } => edits.iter().map(weight).sum(),
        _ => 0,
    }
}

fn slot_name(s: TextureSlot) -> String {
    match s {
        TextureSlot::Other(n) => format!("other_{n}"),
        s => format!("{s:?}").to_lowercase(),
    }
}

impl<'a> Session<'a> {
    pub fn new(doc: DocView<'a>) -> Session<'a> {
        Session { doc, work: None, edits: vec![], order: None, index: HashMap::new(), next_id: doc.scene.nodes.len(), new_vertices: 0, new_nodes: 0, held: 0, select: None, label: None, faces: None, textures: Default::default() }
    }

    fn s(&self) -> &Scene {
        self.work.as_ref().unwrap_or(self.doc.scene)
    }

    /// Script id of node index `i`.
    fn id(&self, i: usize) -> usize {
        self.order.as_ref().map_or(i, |o| o[i])
    }

    fn at(&self, id: usize) -> Option<usize> {
        match &self.order {
            None => (id < self.s().nodes.len()).then_some(id),
            Some(_) => self.index.get(&id).copied(),
        }
    }

    fn node(&self, v: &Value) -> R<usize> {
        let Some(id) = whole(v) else { return Err(format!("expected a node id, got {}", if v.is_null() { "nil".into() } else { v.to_string() })) };
        self.at(id).ok_or_else(|| format!("there is no node with the id {id}"))
    }

    fn material(&self, v: &Value) -> R<usize> {
        match whole(v) {
            Some(i) if i < self.s().materials.len() => Ok(i),
            _ => Err(format!("there is no material with the id {v}")),
        }
    }

    /// Apply one core edit to the working copy and keep it. Nothing else changes the copy.
    fn push(&mut self, e: SceneEdit) -> R<()> {
        if self.edits.len() >= limits::EDITS {
            return Err(format!("more than {} changes in one action", limits::EDITS));
        }
        self.held += weight(&e);
        if self.held > limits::EDIT_BYTES {
            return Err(format!("the changes of one action hold more than {} MiB of properties", limits::EDIT_BYTES >> 20));
        }
        let before = self.s().nodes.len();
        let remap = e.node_remap(before);
        if self.work.is_none() {
            self.work = Some(self.doc.scene.clone_without_textures());
        }
        let work = self.work.as_mut().unwrap();
        e.apply(work).map_err(|e| e.0)?;
        let after = work.nodes.len();
        if after != before || remap.is_some() {
            let old = self.order.take().unwrap_or_else(|| (0..before).collect());
            let mut order = vec![usize::MAX; after];
            for (i, id) in old.iter().enumerate() {
                if let Some(j) = remap.as_ref().map_or(Some(i), |m| m[i]) {
                    order[j] = *id;
                }
            }
            for o in order.iter_mut().filter(|o| **o == usize::MAX) {
                *o = self.next_id;
                self.next_id += 1;
            }
            self.index = order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
            self.order = Some(order);
        }
        self.edits.push(e);
        Ok(())
    }

    /// The collected edits as one undo step, and the selection in the numbering after it.
    pub fn finish(self, label: String) -> (Option<SceneEdit>, Option<Vec<usize>>) {
        let select = self.select.as_ref().map(|v| v.iter().filter_map(|id| self.at(*id)).collect());
        let edit = (!self.edits.is_empty()).then(|| SceneEdit::Batch { label, edits: self.edits });
        (edit, select)
    }

    pub fn call(&mut self, name: &str, a: &[Value]) -> R {
        if is_edit(name) {
            self.edit(name, a)
        } else {
            self.read(name, a)
        }
    }

    // --------------------------------------------------------------------------------- read --

    fn visible(&self, i: usize) -> bool {
        // hidden nodes are indices of the caller's document = the ids of those nodes
        !self.doc.hidden.contains(&self.id(i))
    }

    fn summary(&self, i: usize) -> Value {
        let s = self.s();
        let n = &s.nodes[i];
        let m = n.mesh.and_then(|m| s.meshes.get(m));
        json!({
            "id": self.id(i), "name": n.name, "kind": crate::context::kind_name(&n.kind), "parent": n.parent.map(|p| self.id(p)),
            "child_count": n.children.len(), "visible": self.visible(i), "disabled": upfit_scene::disabled::is_disabled(n),
            "level": level_of(s, i), "vertices": m.map(Mesh::vertex_count), "triangles": m.map(Mesh::triangle_count),
            "position": arr(s.world_transform(i).w_axis.truncate()),
        })
    }

    fn path(&self, mut i: usize) -> String {
        let s = self.s();
        let mut v = vec![s.nodes[i].name.clone()];
        while let Some(p) = s.nodes[i].parent {
            v.push(s.nodes[p].name.clone());
            i = p;
        }
        v.reverse();
        v.join("/")
    }

    fn mesh_json(&self, i: usize) -> Value {
        let s = self.s();
        let Some(k) = s.nodes[i].mesh else { return Value::Null };
        let m = &s.meshes[k];
        json!({
            "vertices": m.vertex_count(), "triangles": m.triangle_count(), "level": level_of(s, i),
            "bounds": bounds_json(world_bounds(s, i, m)), "uv_channels": m.uvs.len(), "color_sets": m.colors.len(),
            "users": s.nodes.iter().filter(|n| n.mesh == Some(k)).count(),
            "submeshes": m.submeshes.iter().enumerate().map(|(j, x)| json!({"index": j + 1, "material": x.material, "triangles": x.count / 3})).collect::<Vec<_>>(),
        })
    }

    fn page(&self, o: &Map<String, Value>, ids: Vec<usize>, f: impl Fn(usize) -> Value) -> R {
        let num = |k: &str, d: usize| match o.get(k) {
            None => Ok(d),
            Some(v) => whole(v).filter(|x| *x >= 1).ok_or_else(|| format!("`{k}` must be a whole number from 1")),
        };
        let (offset, limit) = (num("offset", 1)?, num("limit", limits::PAGE_DEFAULT)?.min(limits::PAGE_MAX));
        let end = (offset - 1).saturating_add(limit).min(ids.len());
        let items: Vec<Value> = ids.iter().take(end).skip(offset - 1).map(|i| f(*i)).collect();
        Ok(json!({"items": items, "total": ids.len(), "next": (end < ids.len()).then_some(end + 1)}))
    }

    fn read(&self, name: &str, a: &[Value]) -> R {
        let s = self.s();
        Ok(match name {
            "info" => {
                let t = s.stats();
                json!({"name": s.name, "space": if s.space == upfit_scene::Space::ZModeler { "zmodeler" } else { "gltf" }, "nodes": t.nodes, "meshes": t.meshes, "materials": t.materials, "textures": t.textures, "vertices": t.vertices, "triangles": t.triangles})
            }
            "nodes" => {
                let o = opts(arg(a, 0), &["parent", "kind", "name", "has_mesh", "offset", "limit"], "nodes()")?;
                let f = NodeFilter { kinds: o.get("kind").and_then(Value::as_str).map(|k| vec![k.to_string()]).unwrap_or_default(), name: o.get("name").and_then(Value::as_str).unwrap_or("").to_string(), has_mesh: o.get("has_mesh").and_then(Value::as_bool) };
                let from: Vec<usize> = match o.get("parent") {
                    Some(p) => s.nodes[self.node(p)?].children.clone(),
                    None => (0..s.nodes.len()).collect(),
                };
                let ids = from.into_iter().filter(|&i| node_matches(s, i, &f)).collect();
                self.page(o, ids, |i| self.summary(i))?
            }
            "node" => {
                let i = self.node(arg(a, 0))?;
                let n = &s.nodes[i];
                let mut v = self.summary(i);
                let (mut props, mut long) = (Map::new(), Map::new());
                for (k, x) in &n.props {
                    if x.len() <= limits::PROP_INLINE {
                        props.insert(k.clone(), json!(x));
                    } else {
                        long.insert(k.clone(), json!(x.len()));
                    }
                }
                v["path"] = json!(self.path(i));
                v["children"] = n.children.iter().map(|c| self.id(*c)).collect();
                v["local"] = transform_json(n.local);
                v["world"] = transform_json(s.world_transform(i));
                v["props"] = Value::Object(props);
                v["long_props"] = Value::Object(long);
                v["mesh"] = self.mesh_json(i);
                v
            }
            "find" => {
                let q = text(arg(a, 0), "a node name")?;
                let hit = if q.contains('/') {
                    let tail = format!("/{q}");
                    (0..s.nodes.len()).find(|&i| {
                        let p = self.path(i);
                        p == q || p.ends_with(&tail)
                    })
                } else {
                    None
                };
                json!(hit.or_else(|| find_name(s, q)).map(|i| self.id(i)))
            }
            "prop" => {
                let i = self.node(arg(a, 0))?;
                let v = rig::prop(&s.nodes[i], text(arg(a, 1), "the property key")?);
                if v.is_some_and(|v| v.len() > limits::PROP_VALUE) {
                    return Err(format!("that property is larger than {} bytes", limits::PROP_VALUE));
                }
                json!(v)
            }
            "bounds" => {
                let mut todo = vec![self.node(arg(a, 0))?];
                let mut b: Option<(Vec3, Vec3)> = None;
                while let Some(i) = todo.pop() {
                    todo.extend(&s.nodes[i].children);
                    if level_of(s, i).as_deref() == Some("COL") {
                        continue;
                    }
                    if let Some((lo, hi)) = s.nodes[i].mesh.and_then(|m| world_bounds(s, i, &s.meshes[m])) {
                        b = Some(b.map_or((lo, hi), |(x, y)| (x.min(lo), y.max(hi))));
                    }
                }
                bounds_json(b)
            }
            "mesh" => self.mesh_json(self.node(arg(a, 0))?),
            "bones" => {
                let r = upfit_export::rig::Rig::build(s);
                r.bones
                    .iter()
                    .map(|b| {
                        let i = b.node.map(|n| rig_check::node_info(s, &r, n));
                        json!({
                            "id": b.node.map(|n| self.id(n)), "name": b.name, "parent": b.parent.map(|p| r.bones[p].name.clone()),
                            "role": i.as_ref().map(|i| i.role), "tag": i.as_ref().map(|i| i.tag_override.unwrap_or(i.tag)), "light_id": i.as_ref().and_then(|i| i.light_id),
                            "levels": i.as_ref().map(|i| i.lods.clone()).unwrap_or_default(),
                            "joint": b.slide().map(|j| j.format()).or(b.joint().0.map(|j| j.format())),
                            "joint_source": if b.slide().is_some() { Some("prop".to_string()) } else { b.joint().0.map(|_| format!("{:?}", b.joint().1).to_lowercase()) },
                        })
                    })
                    .collect()
            }
            "materials" => {
                let o = opts(arg(a, 0), &["name", "shader", "offset", "limit"], "materials()")?;
                let hit = |k: &str, t: &str| o.get(k).and_then(Value::as_str).is_none_or(|p| upfit_sdk::ui::glob(p, t));
                let ids = (0..s.materials.len()).filter(|&i| hit("name", &s.materials[i].name) && hit("shader", s.materials[i].shader.as_deref().unwrap_or(""))).collect();
                let mut n = vec![0usize; s.materials.len()];
                for x in s.meshes.iter().flat_map(|m| &m.submeshes) {
                    if let Some(c) = n.get_mut(x.material) {
                        *c += 1;
                    }
                }
                self.page(o, ids, |i| json!({"id": i, "name": s.materials[i].name, "shader": s.materials[i].shader, "uses": n[i], "edited": s.materials[i].shader_params.is_some()}))?
            }
            "material" => {
                let i = self.material(arg(a, 0))?;
                let m = &s.materials[i];
                let shader = mat::export_shader_name(m);
                let specs = mat::param_specs(&shader).unwrap_or_default();
                let params: Vec<Value> = mat::effective_block(m)
                    .iter()
                    .map(|p| {
                        let role = specs.iter().find(|x| x.name.eq_ignore_ascii_case(&p.name)).map(|x| x.role);
                        let kind = match role {
                            Some(mat::Role::Locked) => "constant",
                            Some(mat::Role::Runtime) => "runtime",
                            Some(mat::Role::Texture) => "texture",
                            _ => "vector",
                        };
                        let value = match &p.value {
                            ParamValue::Vectors(v) if v.len() == 1 => json!(v[0]),
                            ParamValue::Vectors(v) => json!(v),
                            ParamValue::Texture(t) => json!(t),
                        };
                        json!({"name": p.name, "kind": kind, "value": value})
                    })
                    .collect();
                json!({
                    "id": i, "name": m.name, "shader": m.shader, "preset": mat::preset_of(m), "uses": uses(s, i), "edited": m.shader_params.is_some(), "params": params,
                    "textures": m.textures.iter().map(|t| json!({"slot": slot_name(t.slot), "name": t.name})).collect::<Vec<_>>(),
                })
            }
            "textures" => {
                let o = opts(arg(a, 0), &["offset", "limit"], "textures()")?;
                // names and sizes come from the document: the working copy has the same list
                self.page(o, (0..s.textures.len()).collect(), |i| {
                    let t = &s.textures[i];
                    json!({"name": t.name, "width": t.width, "height": t.height, "mips": t.mip_levels, "format": t.format})
                })?
            }
            "selection" => match &self.select {
                Some(v) => json!(v),
                None => self.doc.selection.iter().filter(|id| self.at(**id).is_some()).copied().collect(),
            },
            "facing" => {
                let (yaw, pitch, roll) = upfit_mesh::facing::angles(s, self.node(arg(a, 0))?);
                json!({"yaw": yaw, "pitch": pitch, "roll": roll})
            }
            "face_at" | "faces" | "selected_faces" => self.read_faces(name, a)?,
            "texture_colors" => self.texture_colors(a)?,
            "identity" => serde_json::to_value(crate::context::identity(s)).map_err(|e| e.to_string())?,
            "context" => crate::runtime::ctx_json(&crate::context::build(s), upfit_sdk::API_VERSION),
            "meta" => {
                let (file, field) = (text(arg(a, 0), "the file")?, text(arg(a, 1), "the field")?);
                match file {
                    "project" => json!(s.prop(project_key(field)?)),
                    _ => json!(MetaFile::open(s, file)?.map(|m| m.get(field)).transpose()?.flatten()),
                }
            }
            "name_taken" => {
                let except = match arg(a, 1) {
                    Value::Null => None,
                    v => Some(self.node(v)?),
                };
                json!(self.taken(text(arg(a, 0), "the name")?, except))
            }
            "unique_name" => {
                let n = check_name(text(arg(a, 0), "the name")?)?;
                json!(if self.taken(n, None) { upfit_mesh::copy::copy_name(s, n, false, &Default::default()) } else { n.to_string() })
            }
            _ => return Err(format!("upfit.scene.{name} does not exist")),
        })
    }

    fn taken(&self, name: &str, except: Option<usize>) -> bool {
        let key = upfit_export::rig::clean_name(name);
        self.s().nodes.iter().enumerate().any(|(i, n)| Some(i) != except && n.lod.is_none() && upfit_export::rig::clean_name(&n.name) == key)
    }

    // --------------------------------------------------------------------------------- edit --

    /// A node that may be placed on its own: not a detail level of a part.
    fn movable(&self, v: &Value) -> R<usize> {
        let i = self.node(v)?;
        let n = &self.s().nodes[i];
        match (n.lod, n.parent) {
            (Some(_), Some(p)) => Err(format!("{} is a detail level of {}: use that part instead", n.name, self.s().nodes[p].name)),
            _ => Ok(i),
        }
    }

    fn set_local(&mut self, i: usize, to: Mat4) -> R<()> {
        finite(&to)?;
        if self.s().nodes[i].local == to {
            return Ok(());
        }
        let e = rig::set_local(self.s(), i, to);
        self.push(e)
    }

    fn parent_world(&self, i: usize) -> Mat4 {
        let s = self.s();
        s.nodes[i].parent.map(|p| s.world_transform(p)).unwrap_or(Mat4::IDENTITY)
    }

    fn set_scene_prop(&mut self, key: &str, to: Option<String>) -> R<()> {
        let s = self.s();
        let from = s.prop(key).map(str::to_string);
        if from == to {
            return Ok(());
        }
        // removing a property from the middle of the list could not be undone to the same order
        let last = s.props.last().is_some_and(|(k, _)| k == key);
        let to = match to {
            None if !last => Some(String::new()),
            t => t,
        };
        self.push(SceneEdit::SetSceneProp { key: key.into(), from, to })
    }

    fn set_material(&mut self, i: usize, to: upfit_scene::Material) -> R<()> {
        let from = Box::new(self.s().materials[i].clone());
        self.push(SceneEdit::SetMaterial { index: i, from, to: Box::new(to) })
    }

    fn edit(&mut self, name: &str, a: &[Value]) -> R {
        match name {
            "label" => {
                let t = text(arg(a, 0), "the label")?.trim();
                if t.is_empty() || t.len() > limits::TITLE || t.chars().any(char::is_control) {
                    return Err(format!("a label must be 1-{} bytes on one line", limits::TITLE));
                }
                self.label = Some(t.to_string());
            }
            "rename" => {
                let i = self.node(arg(a, 0))?;
                let to = check_name(text(arg(a, 1), "the new name")?)?;
                let cur = &self.s().nodes[i].name;
                if cur.eq_ignore_ascii_case("chassis") && !to.eq_ignore_ascii_case("chassis") {
                    return Err("refused: the chassis is the car's root bone and must keep its name".into());
                }
                if cur != to {
                    let e = rig::rename(self.s(), i, to);
                    self.push(e)?;
                }
            }
            "reparent" => {
                let i = self.movable(arg(a, 0))?;
                let p = match arg(a, 1) {
                    Value::Null => None,
                    v => Some(self.node(v)?),
                };
                let o = opts(arg(a, 2), &["keep_world"], "reparent()")?;
                let old = self.s().nodes[i].local;
                if self.s().nodes[i].parent == p {
                    return Ok(Value::Null);
                }
                let mut e = rig::reparent_keep_world(self.s(), i, p).map_err(|e| e.0)?;
                if let SceneEdit::Batch { edits, .. } = &mut e {
                    if o.get("keep_world").and_then(Value::as_bool) == Some(false) {
                        edits.truncate(1);
                    } else if let Some(SceneEdit::Rig(r)) = edits.get(1) {
                        if let RigEdit::SetTransform { to, .. } = &**r {
                            if *to != old {
                                finite(to)?;
                            }
                        }
                    }
                }
                self.push(e)?;
            }
            "set_transform" => {
                let i = self.movable(arg(a, 0))?;
                let o = opts(arg(a, 1), &["position", "rotation", "scale", "matrix"], "set_transform()")?;
                let mut m = self.s().nodes[i].local;
                if let Some(x) = o.get("matrix") {
                    let v: Vec<f32> = x.as_array().map(|a| a.iter().filter_map(|x| x.as_f64().map(|f| f as f32)).collect()).unwrap_or_default();
                    m = Mat4::from_cols_array(&<[f32; 16]>::try_from(v).map_err(|_| "a matrix is 16 numbers")?);
                }
                if o.contains_key("rotation") || o.contains_key("scale") {
                    let (mut s, mut r, t) = m.to_scale_rotation_translation();
                    if let Some(v) = o.get("rotation") {
                        r = quat(vec3(v, "rotation")?);
                    }
                    if let Some(v) = o.get("scale") {
                        s = factor(v)?;
                    }
                    m = Mat4::from_scale_rotation_translation(s, r, t);
                }
                if let Some(v) = o.get("position") {
                    m.w_axis = vec3(v, "position")?.extend(1.0);
                }
                self.set_local(i, m)?;
            }
            "move" => {
                let i = self.movable(arg(a, 0))?;
                let d = vec3(arg(a, 1), "the distance")?;
                let mut m = self.s().nodes[i].local;
                let d = match arg(a, 2).as_str().unwrap_or("world") {
                    "world" => self.parent_world(i).inverse().transform_vector3(d),
                    "local" => m.transform_vector3(d),
                    x => return Err(format!("move: `{x}` is not world or local")),
                };
                m.w_axis += d.extend(0.0);
                self.set_local(i, m)?;
            }
            "move_to" => {
                let i = self.movable(arg(a, 0))?;
                let mut m = self.s().nodes[i].local;
                m.w_axis = self.parent_world(i).inverse().transform_point3(vec3(arg(a, 1), "the point")?).extend(1.0);
                self.set_local(i, m)?;
            }
            "rotate" => {
                let i = self.movable(arg(a, 0))?;
                let axis = match arg(a, 1).as_str() {
                    Some("x") => Vec3::X,
                    Some("y") => Vec3::Y,
                    Some("z") => Vec3::Z,
                    Some(x) => return Err(format!("rotate: `{x}` is not x, y or z")),
                    None => vec3(arg(a, 1), "the axis")?.try_normalize().ok_or("rotate: the axis has no direction")?,
                };
                let deg = arg(a, 2).as_f64().ok_or("rotate: the angle must be a number of degrees")? as f32;
                let r = Mat4::from_quat(Quat::from_axis_angle(axis, deg.to_radians()));
                let m = match arg(a, 3).as_str().unwrap_or("local") {
                    "local" => self.s().nodes[i].local * r,
                    "world" => {
                        let mut w = self.s().world_transform(i);
                        let at = w.w_axis;
                        w.w_axis = glam::Vec4::W;
                        w = r * w;
                        w.w_axis = at;
                        self.parent_world(i).inverse() * w
                    }
                    x => return Err(format!("rotate: `{x}` is not local or world")),
                };
                self.set_local(i, m)?;
            }
            "scale" => {
                let i = self.movable(arg(a, 0))?;
                let m = self.s().nodes[i].local * Mat4::from_scale(factor(arg(a, 1))?);
                self.set_local(i, m)?;
            }
            "set_facing" => {
                let i = self.node(arg(a, 0))?;
                let yaw = arg(a, 1).as_f64().filter(|y| y.is_finite()).ok_or("set_facing: the yaw must be a number of degrees")? as f32;
                let e = upfit_mesh::facing::facing_edit(self.s(), &[i], upfit_mesh::facing::FacingOp::SetYaw(yaw), Default::default()).map_err(|e| e.to_string())?;
                if let Some(e) = e {
                    let e = upfit_lod::keep_fresh_after_axis_edit(self.s(), e);
                    self.push(e)?;
                }
            }
            "center_axis" | "reset_axis" => {
                use upfit_mesh::axis;
                let i = self.node(arg(a, 0))?;
                let e = if name == "center_axis" {
                    axis::center_axis(self.s(), i, Default::default(), Default::default())
                } else {
                    let what = match arg(a, 1).as_str().unwrap_or("orientation") {
                        "orientation" => axis::AxisReset::Orientation,
                        "full" => axis::AxisReset::Full,
                        x => return Err(format!("reset_axis: `{x}` is not orientation or full")),
                    };
                    axis::reset_axis_to_world(self.s(), i, what, Default::default())
                };
                if let Some(e) = e.map_err(|e| e.to_string())? {
                    let e = upfit_lod::keep_fresh_after_axis_edit(self.s(), e);
                    self.push(e)?;
                }
            }
            "detach" => {
                let i = self.node(arg(a, 0))?;
                let o = opts(arg(a, 2), &["name", "keep"], "detach()")?;
                let Some(m) = self.s().nodes[i].mesh.map(|m| &self.s().meshes[m]) else { return Err(format!("{} has no geometry of its own", self.s().nodes[i].name)) };
                let (sel, count) = if arg(a, 1).is_array() || arg(a, 1).is_object() {
                    let f = self.face_list(i, arg(a, 1))?;
                    let n = f.len() * 3;
                    (upfit_mesh::select::SubSelection::faces(f), n)
                } else {
                    let x = whole(arg(a, 1)).filter(|k| *k >= 1).and_then(|k| m.submeshes.get(k - 1)).ok_or_else(|| format!("there is no submesh {}", arg(a, 1)))?;
                    (upfit_mesh::select::SubSelection::faces(x.start / 3..(x.start + x.count) / 3), x.count as usize)
                };
                let d = upfit_mesh::ops::DetachOptions { name: o.get("name").map(|v| check_name(text(v, "`name`")?).map(str::to_string)).transpose()?, keep_original: o.get("keep").and_then(Value::as_bool).unwrap_or(false) };
                let out = upfit_mesh::ops::detach_with_outcome(self.s(), i, &sel, &d).map_err(|e| e.to_string())?.ok_or("that submesh is empty")?;
                self.new_vertices += count;
                if self.new_vertices > limits::NEW_VERTICES {
                    return Err(format!("the copies would add more than {} vertices", limits::NEW_VERTICES));
                }
                let new = out.new_node.ok_or("nothing was detached")?;
                self.push(out.edit)?;
                return Ok(json!(self.id(new)));
            }
            "add_collision" => return self.add_collision(a),
            "set_prop" => {
                let i = self.node(arg(a, 0))?;
                let key = text(arg(a, 1), "the property key")?;
                let v = match arg(a, 2) {
                    Value::Null => None,
                    Value::String(s) => Some(s.clone()),
                    v @ (Value::Number(_) | Value::Bool(_)) => Some(v.to_string()),
                    _ => return Err("a property value must be text".into()),
                };
                check_prop(key, v.as_deref())?;
                if let Some(e) = rig::set_prop(self.s(), i, key, v) {
                    self.push(e)?;
                }
            }
            "set_joint" => {
                let i = self.node(arg(a, 0))?;
                let v = match arg(a, 1) {
                    Value::Null => None,
                    v => {
                        let o = opts(v, &["type", "axis", "min", "max"], "set_joint()")?;
                        let kind = o.get("type").map(|v| text(v, "`type`")).transpose()?.unwrap_or("hinge");
                        if kind == "none" {
                            Some("none".to_string())
                        } else {
                            let axis = text(o.get("axis").unwrap_or(&Value::Null), "set_joint: `axis`")?;
                            let num = |k: &str| o.get(k).map_or(Some(0.0), Value::as_f64).map(|v| v as f32).ok_or_else(|| format!("set_joint: `{k}` must be a number"));
                            let (mn, mx) = (num("min")?, num("max")?);
                            let (word, most, unit) = match kind {
                                "hinge" => ("", 360.0, "degrees"),
                                "slide" => ("slide ", 20.0, "metres"),
                                x => return Err(format!("set_joint: `{x}` is not hinge, slide or none")),
                            };
                            if mn >= mx || mx - mn > most {
                                return Err(format!("set_joint: `min` must be below `max`, at most {most} {unit} apart"));
                            }
                            let t = format!("{word}{axis},{mn},{mx}");
                            Some(upfit_scene::joint::JointSetting::parse(&t).ok_or_else(|| format!("set_joint: `{axis}` is not X, Y or Z"))?.format())
                        }
                    }
                };
                let s = self.s();
                let r = upfit_export::rig::Rig::build(s);
                let b = r.bones.iter().position(|b| b.node == Some(i)).ok_or_else(|| format!("{} is not a bone, so it cannot have a joint", s.nodes[i].name))?;
                let n = rig_check::joint_node(s, &r, b).unwrap_or(i);
                if let Some(e) = rig::set_prop(s, n, upfit_scene::joint::PROP_JOINT, v) {
                    self.push(e)?;
                }
            }
            "create_dummy" => {
                let o = opts(arg(a, 0), &["name", "parent", "position", "rotation", "scale", "props"], "create_dummy()")?;
                let name = check_name(text(o.get("name").unwrap_or(&Value::Null), "create_dummy: `name`")?)?.to_string();
                if self.taken(&name, None) {
                    return Err(format!("{name} already exists: bone names must be unique"));
                }
                let parent = match o.get("parent") {
                    Some(p) => Some(self.node(p)?),
                    None => rig::find_by_name(self.s(), "chassis"),
                };
                let at = o.get("position").map(|v| vec3(v, "position")).transpose()?;
                let r = o.get("rotation").map(|v| vec3(v, "rotation").map(quat)).transpose()?.unwrap_or(Quat::IDENTITY);
                let sc = o.get("scale").map(factor).transpose()?.unwrap_or(Vec3::ONE);
                let pw = parent.map(|p| self.s().world_transform(p)).unwrap_or(Mat4::IDENTITY);
                let m = Mat4::from_scale_rotation_translation(sc, r, at.map(|p| pw.inverse().transform_point3(p)).unwrap_or(Vec3::ZERO));
                finite(&m)?;
                let mut e = rig::add_dummy(self.s(), &name, parent, m);
                if let (Some(Value::Object(p)), SceneEdit::Rig(r)) = (o.get("props"), &mut e) {
                    if let RigEdit::InsertNode { node, .. } = &mut **r {
                        for (k, v) in p {
                            let v = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
                            check_prop(k, Some(&v))?;
                            node.props.push((k.clone(), v));
                        }
                    }
                }
                self.push(e)?;
                return Ok(json!(self.id(self.s().nodes.len() - 1)));
            }
            "duplicate" => {
                let i = self.node(arg(a, 0))?;
                let o = opts(arg(a, 1), &["name", "parent", "offset", "children", "mirror", "instance"], "duplicate()")?;
                let mirror = match o.get("mirror") {
                    None | Some(Value::Bool(false)) => None,
                    Some(v) => {
                        let axis = match v.as_str() {
                            Some("x") => MirrorAxis::X,
                            Some("y") => MirrorAxis::Y,
                            Some("z") => MirrorAxis::Z,
                            _ if v == &Value::Bool(true) => MirrorAxis::X,
                            _ => return Err("duplicate: `mirror` must be x, y or z".into()),
                        };
                        Some(MirrorSpec { axis, ..Default::default() })
                    }
                };
                let c = CopyOptions {
                    with_children: o.get("children").and_then(Value::as_bool).unwrap_or(true),
                    parent: o.get("parent").map(|p| self.node(p)).transpose()?.map_or(CopyParent::Same, CopyParent::Node),
                    offset: o.get("offset").map(|v| vec3(v, "offset")).transpose()?.unwrap_or(Vec3::ZERO),
                    name: o.get("name").map(|v| check_name(text(v, "`name`")?).map(str::to_string)).transpose()?,
                    mesh: if o.get("instance").and_then(Value::as_bool) == Some(true) { CopyMesh::Instance } else { CopyMesh::Deep },
                    mirror,
                    ..Default::default()
                };
                {
                    // copying a part into itself doubles it every time
                    let s = self.s();
                    let (mut todo, mut added, mut nodes) = (vec![i], 0, 0);
                    while let Some(k) = todo.pop() {
                        nodes += 1;
                        added += s.nodes[k].mesh.map(|m| s.meshes[m].vertex_count()).unwrap_or(0);
                        if c.with_children {
                            todo.extend(&s.nodes[k].children);
                        }
                    }
                    if c.mesh == CopyMesh::Deep {
                        self.new_vertices += added;
                    }
                    self.new_nodes += nodes;
                    if self.new_vertices > limits::NEW_VERTICES {
                        return Err(format!("the copies would add more than {} vertices", limits::NEW_VERTICES));
                    }
                    if self.new_nodes > limits::NEW_NODES {
                        return Err(format!("the copies would add more than {} parts", limits::NEW_NODES));
                    }
                }
                let out = copy_node(self.s(), i, &c).map_err(|e| e.to_string())?;
                let from: Vec<usize> = out.nodes.iter().map(|p| self.id(p.0)).collect();
                let e = upfit_lod::keep_fresh_after_copy(self.s(), out.edit.clone(), &out.nodes);
                self.push(e)?;
                let map: Vec<Value> = out.nodes.iter().zip(from).map(|(p, f)| json!({"from": f, "to": self.id(p.1)})).collect();
                return Ok(json!({"__multi": [self.id(out.top), map]}));
            }
            "delete" => {
                let v = match arg(a, 0) {
                    Value::Array(v) => v.iter().map(|x| self.node(x)).collect::<R<Vec<_>>>()?,
                    Value::Object(m) if m.is_empty() => return Ok(Value::Null),
                    x => vec![self.node(x)?],
                };
                if v.is_empty() {
                    return Ok(Value::Null);
                }
                let e = rig::delete_parts(self.s(), &v).map_err(|e| e.0)?;
                self.push(e)?;
            }
            "make_compound" => {
                let i = self.node(arg(a, 0))?;
                let id = self.id(i);
                let mesh = self.s().nodes[i].mesh;
                let e = upfit_mesh::compound::convert_to_compound(self.s(), i, &Default::default()).map_err(|e| e.to_string())?;
                self.push(e)?;
                // the part is the compound that now holds the geometry
                let s = self.s();
                let part = self.at(id).filter(|&i| s.nodes[i].kind == NodeKind::Compound).or_else(|| s.nodes.iter().find(|n| n.mesh.is_some() && n.mesh == mesh).and_then(|n| n.parent));
                return Ok(json!(part.map(|i| self.id(i))));
            }
            "select" => {
                let v = match arg(a, 0) {
                    Value::Array(v) => v.iter().map(|x| self.node(x).map(|i| self.id(i))).collect::<R<Vec<_>>>()?,
                    Value::Null => vec![],
                    Value::Object(m) if m.is_empty() => vec![],
                    x => vec![self.id(self.node(x)?)],
                };
                self.select = Some(v);
            }
            "set_param" => {
                let i = self.material(arg(a, 0))?;
                let name = text(arg(a, 1), "the parameter name")?;
                let mut m = self.s().materials[i].clone();
                if m.shader.as_deref().unwrap_or("").is_empty() {
                    return Err(format!("{} has no game shader yet: choose one with set_shader first", m.name));
                }
                mat::materialize(&mut m);
                let shader = mat::export_shader_name(&m);
                let specs = mat::param_specs(&shader).unwrap_or_default();
                let Some(spec) = specs.iter().find(|p| p.name.eq_ignore_ascii_case(name)) else { return Err(format!("{shader} has no parameter `{name}`")) };
                if matches!(spec.role, mat::Role::Locked | mat::Role::Runtime) {
                    return Err(format!("`{name}` is set by the game engine and cannot be changed"));
                }
                let value = param_value(m.param_value(name), arg(a, 2)).map_err(|e| format!("`{name}`: {e}"))?;
                if m.param_value(name) != Some(&value) {
                    m.set_param_value(name, value);
                    self.set_material(i, m)?;
                }
            }
            "set_shader" => {
                let i = self.material(arg(a, 0))?;
                let want = text(arg(a, 1), "the shader")?;
                if !mat::shader_choices().iter().any(|c| c.name.eq_ignore_ascii_case(want) && c.status == mat::ShaderStatus::Ok) {
                    return Err(format!("`{want}` is not a vehicle shader Upfit can export"));
                }
                let cur = &self.s().materials[i];
                if cur.shader.as_deref().is_none_or(|s| !s.eq_ignore_ascii_case(want)) {
                    let m = mat::retemplate(cur, want).ok_or_else(|| format!("`{want}` has no template"))?;
                    self.set_material(i, m)?;
                }
            }
            "assign_material" => {
                let i = self.node(arg(a, 0))?;
                let to = self.material(arg(a, 1))?;
                let Some(mesh) = self.s().nodes[i].mesh else { return Err(format!("{} has no geometry of its own", self.s().nodes[i].name)) };
                let n = self.s().meshes[mesh].submeshes.len();
                let which: Vec<usize> = match arg(a, 2) {
                    Value::Null => (0..n).collect(),
                    v => vec![whole(v).filter(|k| *k >= 1 && *k <= n).ok_or_else(|| format!("there is no submesh {v}"))? - 1],
                };
                for k in which {
                    let from = self.s().meshes[mesh].submeshes[k].material;
                    if from != to {
                        self.push(SceneEdit::SetSubmeshMaterial { mesh, submesh: k, from, to })?;
                    }
                }
            }
            "duplicate_material" => {
                let i = self.material(arg(a, 0))?;
                let name = check_name(text(arg(a, 1), "the name")?)?.to_string();
                if self.s().materials.iter().any(|m| m.name.eq_ignore_ascii_case(&name)) {
                    return Err(format!("a material named {name} already exists"));
                }
                let mut m = self.s().materials[i].clone();
                m.name = name;
                m.source_id = None;
                let index = self.s().materials.len();
                self.push(SceneEdit::AddMaterial { index, material: Box::new(m) })?;
                return Ok(json!(index));
            }
            "move_material" => {
                let (from, to) = (self.material(arg(a, 0))?, self.material(arg(a, 1))?);
                if from != to {
                    let e = move_material(self.s(), from, to);
                    self.push(e)?;
                }
                return Ok(json!(to));
            }
            "set_meta" => {
                let (file, field) = (text(arg(a, 0), "the file")?, text(arg(a, 1), "the field")?);
                let v = match arg(a, 2) {
                    Value::String(s) => s.clone(),
                    v @ (Value::Number(_) | Value::Bool(_)) => v.to_string(),
                    _ => return Err("the value must be text, a number or true / false".into()),
                };
                if v.len() > limits::TEXT_VALUE {
                    return Err(format!("the value is longer than {} bytes", limits::TEXT_VALUE));
                }
                if file == "project" {
                    let key = project_key(field)?;
                    let cur = self.s().prop(key).unwrap_or("").to_string();
                    if cur != v {
                        self.set_scene_prop(key, (!v.is_empty()).then_some(v))?;
                    }
                } else {
                    let Some(mut m) = MetaFile::open(self.s(), file)? else { return Err(format!("this project has no {file}.meta yet: create it in the Meta tab first")) };
                    if let Some((key, t)) = m.set(field, &v)? {
                        self.set_scene_prop(key, Some(t))?;
                    }
                }
            }
            "set_siren_setting" => {
                let mut v = arg(a, 0).clone();
                crate::xmlapi::fix_setting_json(&mut v);
                let st: upfit_meta::carcols::SirenSetting = serde_json::from_value(v).map_err(|e| format!("not a siren setting: {e}"))?;
                let max = upfit_library::sirens::siren_limit(self.s()) as usize;
                if st.sirens.len() > max {
                    return Err(format!("{} sirens, this project allows {max}", st.sirens.len()));
                }
                let t = serde_json::to_string(&st).map_err(|e| e.to_string())?;
                self.set_scene_prop("upfit.carcols.sirens", Some(t))?;
            }
            _ => return Err(format!("upfit.scene.{name} does not exist")),
        }
        Ok(Value::Null)
    }
}

pub(crate) fn node_matches(s: &Scene, i: usize, f: &NodeFilter) -> bool {
    let n = &s.nodes[i];
    f.matches(crate::context::kind_name(&n.kind), &n.name, n.mesh.is_some())
}

fn world_bounds(s: &Scene, i: usize, m: &Mesh) -> Option<(Vec3, Vec3)> {
    let w = s.world_transform(i);
    let mut it = m.positions.iter().map(|p| w.transform_point3(Vec3::from(*p)));
    let first = it.next()?;
    Some(it.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
}

fn bounds_json(b: Option<(Vec3, Vec3)>) -> Value {
    b.map_or(Value::Null, |(lo, hi)| json!({"min": arr(lo), "max": arr(hi), "center": arr((lo + hi) * 0.5), "size": arr(hi - lo)}))
}

/// Node by name: exact, then ignoring case, then also ignoring `[ ]` around either name
/// (`wheel_lf` finds `[wheel_lf]`).
pub fn find_name(s: &Scene, name: &str) -> Option<usize> {
    let bare = |n: &str| n.trim().trim_start_matches('[').trim_end_matches(']').trim().to_ascii_lowercase();
    rig::find_by_name(s, name).or_else(|| {
        let want = bare(name);
        s.nodes.iter().position(|n| bare(&n.name) == want)
    })
}

/// World place of an overlay anchor (`None`: no such node / bone). A node anchors at the centre
/// of its geometry with everything below it, else at its origin; a bone at its origin.
pub fn anchor_position(s: &Scene, a: &upfit_sdk::Anchor) -> Option<[f32; 3]> {
    if let Some(p) = a.point {
        return Some(p);
    }
    if let Some(b) = &a.bone {
        return find_name(s, b).map(|i| arr(s.world_transform(i).w_axis.truncate()));
    }
    let i = a.node.filter(|i| *i < s.nodes.len())?;
    let b = Session::new(DocView::new(s)).read("bounds", &[json!(i)]).ok()?;
    serde_json::from_value(b.get("center").cloned().unwrap_or(Value::Null)).ok().or_else(|| Some(arr(s.world_transform(i).w_axis.truncate())))
}

fn factor(v: &Value) -> R<Vec3> {
    let f = match v.as_f64() {
        Some(k) => Vec3::splat(k as f32),
        None => vec3(v, "the scale")?,
    };
    if !f.is_finite() || f.abs().min_element() < 1e-6 {
        return Err("a scale must not be 0".into());
    }
    Ok(f)
}

fn check_prop(key: &str, v: Option<&str>) -> R<()> {
    if key.is_empty() || key.len() > limits::NAME || key.chars().any(char::is_control) {
        return Err(format!("a property key must be 1-{} bytes without control characters", limits::NAME));
    }
    if v.is_some_and(|v| v.len() > limits::PROP_VALUE) {
        return Err(format!("a property value may hold at most {} bytes", limits::PROP_VALUE));
    }
    if key == upfit_scene::joint::PROP_JOINT && v.is_some_and(|v| upfit_scene::joint::JointSetting::parse(v).is_none()) {
        return Err(format!("`{}` is not a joint setting", v.unwrap_or_default()));
    }
    Ok(())
}

fn param_value(cur: Option<&ParamValue>, v: &Value) -> R<ParamValue> {
    match cur {
        Some(ParamValue::Texture(_)) => match v {
            Value::String(s) if !s.trim().is_empty() && s.len() <= limits::NAME => Ok(ParamValue::Texture(Some(s.trim().to_string()))),
            Value::Null | Value::Bool(false) => Ok(ParamValue::Texture(None)),
            _ => Err("expects a texture name, or false for none".into()),
        },
        Some(ParamValue::Vectors(old)) => {
            let nums: Vec<f32> = match v {
                Value::Number(n) => vec![n.as_f64().unwrap_or(f64::NAN) as f32],
                Value::Array(a) => a.iter().map(|x| x.as_f64().unwrap_or(f64::NAN) as f32).collect(),
                _ => vec![],
            };
            if nums.is_empty() || nums.len() > 4 || nums.iter().any(|x| !x.is_finite()) {
                return Err("expects a number or up to 4 numbers".into());
            }
            let mut out = old.clone();
            let Some(first) = out.first_mut() else { return Err("has no value to set".into()) };
            first[..nums.len()].copy_from_slice(&nums);
            Ok(ParamValue::Vectors(out))
        }
        None => Err("is not in this material".into()),
    }
}

/// Take material `from` out of the list and put it at place `to`: the materials in between
/// shift by one and every submesh follows its material. Existing edits only, exact inverse.
fn move_material(s: &Scene, from: usize, to: usize) -> SceneEdit {
    let mut order: Vec<usize> = (0..s.materials.len()).collect();
    let x = order.remove(from);
    order.insert(to, x);
    let new_place: BTreeMap<usize, usize> = order.iter().enumerate().map(|(new, old)| (*old, new)).collect();
    let mut edits: Vec<SceneEdit> = order
        .iter()
        .enumerate()
        .filter(|(new, old)| new != *old)
        .map(|(new, &old)| SceneEdit::SetMaterial { index: new, from: Box::new(s.materials[new].clone()), to: Box::new(s.materials[old].clone()) })
        .collect();
    for (mesh, m) in s.meshes.iter().enumerate() {
        for (submesh, x) in m.submeshes.iter().enumerate() {
            let to = new_place.get(&x.material).copied().unwrap_or(x.material);
            if to != x.material {
                edits.push(SceneEdit::SetSubmeshMaterial { mesh, submesh, from: x.material, to });
            }
        }
    }
    SceneEdit::Batch { label: format!("Move material {}", s.materials[from].name), edits }
}

fn project_key(field: &str) -> R<&'static str> {
    match field {
        "author" => Ok(template::PROP_AUTHOR),
        "title" => Ok(template::PROP_TITLE),
        "credits" => Ok(template::PROP_CREDITS),
        "display_name" => Ok(template::PROP_DISPLAY_NAME),
        "make_name" => Ok(template::PROP_MAKE_NAME),
        _ => Err(format!("`project` has no field `{field}` (author, title, credits, display_name, make_name)")),
    }
}

/// `vehicles.meta` / `handling.meta` of the project, at the project's own model.
enum MetaFile {
    Vehicles(upfit_meta::vehicles::VehiclesMeta, usize),
    Handling(upfit_meta::handling::HandlingMeta, usize),
}

impl MetaFile {
    fn open(s: &Scene, file: &str) -> R<Option<MetaFile>> {
        let name = match file {
            "vehicles" => template::VEHICLES,
            "handling" => template::HANDLING,
            _ => return Err(format!("`{file}` is not vehicles, handling or project")),
        };
        let Some(t) = template::prop_key(name).and_then(|k| s.prop(k)) else { return Ok(None) };
        let bad = |e: String| format!("the project's {name} cannot be read: {e}");
        Ok(Some(if file == "vehicles" {
            let m = upfit_meta::vehicles::VehiclesMeta::parse(t).map_err(|e| bad(e.to_string()))?;
            let i = m.model_names().iter().position(|n| n.eq_ignore_ascii_case(&s.name)).unwrap_or(0);
            MetaFile::Vehicles(m, i)
        } else {
            MetaFile::Handling(upfit_meta::handling::HandlingMeta::parse(t).map_err(|e| bad(e.to_string()))?, 0)
        }))
    }

    fn spec(&self, field: &str) -> R<&'static upfit_meta::field::FieldSpec> {
        match self {
            MetaFile::Vehicles(..) => upfit_meta::vehicles::spec(field),
            MetaFile::Handling(..) => upfit_meta::handling::spec(field),
        }
        .ok_or_else(|| format!("there is no field `{field}` in that file"))
    }

    fn get(&self, field: &str) -> R<Option<String>> {
        self.spec(field)?;
        Ok(match self {
            MetaFile::Vehicles(m, i) => m.get(*i, field),
            MetaFile::Handling(m, i) => m.get(*i, field),
        })
    }

    /// (scene prop, new text), `None` when nothing changes.
    fn set(&mut self, field: &str, v: &str) -> R<Option<(&'static str, String)>> {
        use upfit_meta::field::Kind;
        let numbers = |n: usize| v.split_whitespace().count() == n && v.split_whitespace().all(|x| x.parse::<f64>().is_ok_and(f64::is_finite));
        let ok = match self.spec(field)?.kind {
            Kind::Num => numbers(1),
            Kind::Bool => v == "true" || v == "false",
            Kind::Vec3 => numbers(3),
            Kind::Complex => return Err(format!("`{field}` is a structure and cannot be set as one value")),
            _ => !v.chars().any(|c| c.is_control() && c != '\n'),
        };
        if !ok {
            return Err(format!("`{v}` is not a value for `{field}`"));
        }
        if self.get(field)?.as_deref() == Some(v) {
            return Ok(None);
        }
        let (changed, text, file) = match self {
            MetaFile::Vehicles(m, i) => (m.set(*i, field, v), m.to_string(), template::VEHICLES),
            MetaFile::Handling(m, i) => (m.set(*i, field, v), m.to_string(), template::HANDLING),
        };
        if !changed {
            return Err(format!("the project's {file} has no entry for this model"));
        }
        Ok(template::prop_key(file).map(|k| (k, text)))
    }
}

/// Every `upfit.scene` name once (a test compares the docs with it).
pub fn names() -> BTreeSet<&'static str> {
    READ.iter().chain(EDIT).map(|x| x.0).collect()
}
