//! Scene calls: faces, collision shapes, and `upfit.library.*`. Same rules as the
//! rest of [`super`]: reads look, edits go through `Session::push` with existing core edits.

use std::collections::BTreeSet;
use std::path::Path;

use glam::{Mat4, Quat, Vec3};
use serde_json::{json, Value};
use upfit_export::rig::Rig;
use upfit_library::{AssetId, InsertAt, InsertOptions, Library, Query, Section};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_collision::{self as ec, CollisionEdit, GenMode, Surface};
use upfit_scene::{Mesh, Scene};
use upfit_sdk::limits;

use super::{arg, arr, level_of, opts, text, vec3, whole, Session, R};

/// `upfit.library.*`: name, description.
pub const LIBRARY: &[(&str, &str)] = &[
    ("list", "`upfit.library.list({text=, section=, category=, tags = {}, offset=1, limit=200})` -> `{items, total, next}`: assets of the user's Asset Library, `section` = `\"base\"`, `\"vehicle\"` or `\"universal\"`. An item is `{id, name, section, category, tags, description, fits_base, author, credit_line, terms, attach_bone, sirens, triangles, size}` (`size` = `{x, y, z}` in metres or nil). An error when no library is set up. Capability `library`."),
    ("insert", "`upfit.library.insert(asset_id, {parent=, position=, offset=, rotation=, merge_materials = true, shift_sirens = true, allow_over_limit = false})` -> `id, {roots, nodes, attached_to, siren_map = {{from, to}}, warnings}`: put a part into the model. It goes to the top level and is fixed to the body of the car (`attached_to` = nil), in the place its stored attach point says; `parent` (node id) puts it under that node, so that it moves with it, `position` (world) or `offset` / `rotation` (metres / XYZ degrees at the parent or attach point) put it elsewhere; siren numbers move to free slots; its credits are kept with the project. `id` = its first top node. Whole cars (`base`) are refused. Capabilities `library` and `scene.edit`; part of the action's one undo step."),
];

/// Longest one `texture_colors` call may read pixels.
const COLOUR_TIME: std::time::Duration = std::time::Duration::from_millis(250);

/// Faces one read may return.
const FACES: usize = 200_000;

/// Closest point of triangle `t` to `p` (Ericson, Real-Time Collision Detection 5.1.5).
fn closest(p: Vec3, [a, b, c]: [Vec3; 3]) -> Vec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let n = va + vb + vc;
    if n == 0.0 {
        return a;
    }
    a + ab * (vb / n) + ac * (vc / n)
}

fn triangle(m: &Mesh, w: &Mat4, f: usize) -> [Vec3; 3] {
    [0, 1, 2].map(|k| w.transform_point3(Vec3::from(m.positions[m.indices[f * 3 + k] as usize])))
}

/// `surface`: a material id, or a name such as `CAR_METAL`, with the flags vanilla cars use.
fn surface(v: &Value) -> R<Surface> {
    let all = || ec::VEHICLE_SURFACES.iter().map(|s| s.0);
    let hit = match v.as_str() {
        Some(t) => all().find(|s| s.name().eq_ignore_ascii_case(t.trim())),
        None => whole(v).and_then(|id| all().find(|s| s.id as usize == id)),
    };
    hit.ok_or_else(|| {
        let names: BTreeSet<&str> = all().map(|s| s.name()).collect();
        format!("add_collision: {v} is not a vehicle surface ({})", names.into_iter().collect::<Vec<_>>().join(", "))
    })
}

fn yes(v: Option<&Value>, default: bool) -> bool {
    v.and_then(Value::as_bool).unwrap_or(default)
}

impl Session<'_> {
    fn geometry(&self, i: usize) -> R<&Mesh> {
        let s = self.s();
        s.nodes[i].mesh.map(|m| &s.meshes[m]).ok_or_else(|| format!("{} has no geometry of its own", s.nodes[i].name))
    }

    /// A list of face numbers of node `i` (0-based), each checked.
    pub(super) fn face_list(&self, i: usize, v: &Value) -> R<BTreeSet<u32>> {
        let n = self.geometry(i)?.indices.len() / 3;
        let list = v.as_array().map(Vec::as_slice).unwrap_or_default();
        if list.is_empty() {
            return Err("no faces given".into());
        }
        list.iter().map(|x| whole(x).filter(|f| *f < n).map(|f| f as u32).ok_or_else(|| format!("{} has no face {x} (it has {n}, counted from 0)", self.s().nodes[i].name))).collect()
    }

    pub(super) fn read_faces(&self, name: &str, a: &[Value]) -> R {
        let s = self.s();
        if name == "selected_faces" {
            let Some((id, faces)) = &self.faces else { return Ok(Value::Null) };
            let Some(m) = self.at(*id).and_then(|i| s.nodes[i].mesh) else { return Ok(Value::Null) };
            let n = (s.meshes[m].indices.len() / 3) as u32;
            let f: Vec<u32> = faces.iter().copied().filter(|f| *f < n).collect();
            return Ok(if f.is_empty() { Value::Null } else { json!({"node": id, "faces": f}) });
        }
        let i = self.node(arg(a, 0))?;
        let m = self.geometry(i)?;
        let (n, w) = (m.indices.len() / 3, s.world_transform(i));
        if name == "face_at" {
            let p = vec3(arg(a, 1), "the point")?;
            let d = |f: usize| closest(p, triangle(m, &w, f)).distance_squared(p);
            let best = (0..n).map(|f| (f, d(f))).min_by(|x, y| x.1.total_cmp(&y.1));
            return Ok(best.map_or(Value::Null, |(f, d)| json!({"__multi": [f, d.sqrt()]})));
        }
        let o = opts(arg(a, 1), &["linked_to", "submesh", "min", "max"], "faces()")?;
        let mut keep: Vec<u32> = match o.get("linked_to") {
            Some(v) => {
                let seed = if v.is_array() { self.face_list(i, v)? } else { self.face_list(i, &json!([v]))? };
                let t = upfit_mesh::Topology::for_node(s, i, m);
                upfit_mesh::select::SubSelection::faces(seed).linked(&t).items.into_iter().collect()
            }
            None => (0..n as u32).collect(),
        };
        if let Some(v) = o.get("submesh") {
            let x = whole(v).filter(|k| *k >= 1).and_then(|k| m.submeshes.get(k - 1)).ok_or_else(|| format!("there is no submesh {v}"))?;
            keep.retain(|f| (x.start / 3..(x.start + x.count) / 3).contains(f));
        }
        if o.contains_key("min") || o.contains_key("max") {
            let side = |k: &str, d: f32| o.get(k).map_or(Ok(Vec3::splat(d)), |v| vec3(v, k));
            let (lo, hi) = (side("min", f32::NEG_INFINITY)?, side("max", f32::INFINITY)?);
            keep.retain(|&f| {
                let c = triangle(m, &w, f as usize).iter().sum::<Vec3>() / 3.0;
                c.cmpge(lo).all() && c.cmple(hi).all()
            });
        }
        if keep.len() > FACES {
            return Err(format!("faces(): {} faces, at most {FACES} can be listed: narrow it down", keep.len()));
        }
        Ok(json!(keep))
    }

    pub(super) fn texture_colors(&self, a: &[Value]) -> R {
        use upfit_bake::texel::{surface_colours, SurfaceOptions};
        let s = self.s();
        let o = opts(arg(a, 1), &["below", "submesh", "slot"], "texture_colors()")?;
        let mut nodes: Vec<usize> = match arg(a, 0) {
            Value::Array(v) => v.iter().map(|x| self.node(x)).collect::<R<_>>()?,
            v => vec![self.node(v)?],
        };
        let sub = o.get("submesh").map(|v| whole(v).filter(|k| *k >= 1).ok_or_else(|| format!("there is no submesh {v}"))).transpose()?;
        if yes(o.get("below"), false) {
            let mut todo = std::mem::take(&mut nodes);
            while let Some(k) = todo.pop() {
                todo.extend(&s.nodes[k].children);
                if level_of(s, k).as_deref() != Some("COL") {
                    nodes.push(k);
                }
            }
        }
        nodes.sort_unstable();
        nodes.dedup();
        let slot = o.get("slot").map(|v| text(v, "`slot`")).transpose()?.unwrap_or("DiffuseSampler");
        let texture = |m: usize| {
            let block = upfit_export::material::effective_block(s.materials.get(m).ok_or("there is no such material")?);
            let name = block.iter().find(|p| p.name.eq_ignore_ascii_case(slot)).and_then(|p| match &p.value {
                upfit_scene::ParamValue::Texture(t) => t.clone(),
                _ => None,
            });
            let name = name.filter(|n| !n.is_empty()).ok_or_else(|| format!("the material has no texture in {slot}"))?;
            s.textures.iter().position(|t| upfit_export::ytd::tex_name(&t.name) == upfit_export::ytd::tex_name(&name)).ok_or_else(|| format!("the texture {name} is not in the project"))
        };
        let bytes = |t: usize| s.textures[t].dds.as_deref().or_else(|| self.doc.scene.textures.get(t).filter(|x| x.name == s.textures[t].name).and_then(|x| x.dds.as_deref())).or_else(|| self.textures.bytes(t, &s.textures[t]));
        let so = SurfaceOptions { deadline: Some(std::time::Instant::now() + COLOUR_TIME), ..Default::default() };
        let r = surface_colours(s, &nodes, &|_, k| sub.is_none_or(|x| x == k + 1), &texture, &bytes, so);
        Ok(r.into_iter()
            .map(|c| {
                let hex = c.rgb.map(|v| v.iter().fold("#".to_string(), |h, x| format!("{h}{:02X}", (x * 255.0).round() as u8)));
                json!({"material": c.material, "texture": c.texture.map(|t| &s.textures[t].name), "color": hex, "rgb": c.rgb, "alpha": c.alpha, "share": c.share, "samples": c.samples, "partial": c.partial, "problem": c.problem})
            })
            .collect())
    }

    /// World points of everything below `i`, collision left out.
    fn points_below(&self, i: usize) -> Vec<Vec3> {
        let s = self.s();
        let (mut todo, mut out) = (vec![i], vec![]);
        while let Some(k) = todo.pop() {
            todo.extend(&s.nodes[k].children);
            if level_of(s, k).as_deref() == Some("COL") {
                continue;
            }
            if let Some(m) = s.nodes[k].mesh {
                let w = s.world_transform(k);
                out.extend(s.meshes[m].positions.iter().map(|p| w.transform_point3(Vec3::from(*p))));
            }
        }
        out
    }

    pub(super) fn add_collision(&mut self, a: &[Value]) -> R {
        let i = self.node(arg(a, 0))?;
        let o = opts(arg(a, 1), &["shape", "size", "center", "offset", "surface", "max_triangles"], "add_collision()")?;
        let (edit, bone) = {
            let s = self.s();
            let (rig, part) = (Rig::build(s), &s.nodes[i].name);
            // collision belongs to a bone: the part itself, else the bone it hangs on
            let mut at = Some(i);
            let bone = loop {
                let Some(k) = at else { return Err(format!("{part} belongs to no bone, so it cannot have collision")) };
                if let Some(b) = rig.bones.iter().find(|b| b.node == Some(k)) {
                    break b;
                }
                at = s.nodes[k].parent;
            };
            let parent = bone.node.unwrap();
            let points = self.points_below(i);
            let hull = match o.get("shape").map(|v| text(v, "`shape`")).transpose()? {
                None | Some("box") => false,
                Some("hull") => true,
                Some(x) => return Err(format!("add_collision: `{x}` is not box or hull")),
            };
            let (verts, tris) = if hull {
                if o.contains_key("size") || o.contains_key("center") || o.contains_key("offset") {
                    return Err("add_collision: size, center and offset are for a box; a hull follows the part".into());
                }
                let max = o.get("max_triangles").map_or(Some(64), whole).filter(|n| (12..=ec::MAX_GEOMETRY_POLYS).contains(n)).ok_or_else(|| format!("`max_triangles` must be 12 to {}", ec::MAX_GEOMETRY_POLYS))?;
                ec::generate(&points, &[], GenMode::Hull, max).ok_or_else(|| format!("{part}: its geometry is too flat or too small for a hull, use a box"))?
            } else {
                // along the part's own axes
                let r: Quat = s.world_transform(i).to_scale_rotation_translation().1;
                let mut own = points.iter().map(|p| r.inverse() * *p);
                let fit = own.next().map(|f| own.fold((f, f), |(lo, hi), p| (lo.min(p), hi.max(p))));
                let size = match (o.get("size"), fit) {
                    (Some(v), _) => vec3(v, "size")?,
                    (None, Some((lo, hi))) => (hi - lo).max(Vec3::splat(0.01)),
                    (None, None) => return Err(format!("{part} has no geometry to fit a box to: give a `size`")),
                };
                if size.min_element() < 0.001 || size.max_element() > 50.0 {
                    return Err("add_collision: each side of `size` must be 0.001 to 50 metres".into());
                }
                let mut c = match (o.get("center"), fit) {
                    (Some(v), _) => r.inverse() * vec3(v, "center")?,
                    (None, Some((lo, hi))) => (lo + hi) * 0.5,
                    (None, None) => r.inverse() * s.world_transform(i).w_axis.truncate(),
                };
                if let Some(v) = o.get("offset") {
                    c += vec3(v, "offset")?;
                }
                let corner = |k: u32| r * (c + size * 0.5 * Vec3::new([-1.0, 1.0][(k & 1) as usize], [-1.0, 1.0][(k >> 1 & 1) as usize], [-1.0, 1.0][(k >> 2) as usize]));
                let corners: Vec<Vec3> = (0..8).map(corner).collect();
                ec::convex_hull(&corners).ok_or("add_collision: that box has no volume")?
            };
            let surface = o.get("surface").map_or_else(|| Ok(ec::default_surface(&bone.name)), surface)?;
            let inv = s.world_transform(parent).inverse();
            let local: Vec<Vec3> = verts.iter().map(|p| inv.transform_point3(*p)).collect();
            let mut e = ec::add_col_mesh_edit(s, parent, &bone.name, &local, &tris, surface, GenMode::Hull).ok_or("the model needs at least one material first")?;
            if let (false, SceneEdit::Collision(c)) = (hull, &mut e) {
                if let CollisionEdit::AddMeshNode { node, .. } = &mut **c {
                    node.props.iter_mut().filter(|p| p.0 == ec::COL_GENERATED_PROP).for_each(|p| p.1 = "box".into());
                }
            }
            (e, bone.name.clone())
        };
        self.push(edit)?;
        let s = self.s();
        let new = s.nodes.len() - 1;
        // the exporter must see it as this bone's collision
        if !Rig::build(s).bones.iter().any(|b| b.name == bone && b.collision_nodes.contains(&new)) {
            return Err(format!("{bone}: the exporter would not use a collision shape here"));
        }
        Ok(json!({"__multi": [self.id(new), bone]}))
    }

    // ------------------------------------------------------------------------------ library --

    pub fn library(&mut self, name: &str, a: &[Value], dir: &Path) -> R {
        let lib = Library::open(dir).map_err(|_| "there is no Asset Library yet: open the Library window once to set one up".to_string())?;
        if name == "list" {
            let o = opts(arg(a, 0), &["text", "section", "category", "tags", "offset", "limit"], "upfit.library.list()")?;
            let t = |k: &str| o.get(k).map(|v| text(v, k).map(str::to_string)).transpose();
            let q = Query {
                text: t("text")?.unwrap_or_default(),
                section: t("section")?.map(|s| Section::parse(&s).ok_or_else(|| format!("`{s}` is not base, vehicle or universal"))).transpose()?,
                category: t("category")?,
                tags: o.get("tags").and_then(Value::as_array).map(|v| v.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
                ..Default::default()
            };
            let hits = lib.search(&q);
            return self.page(o, (0..hits.len()).collect(), |i| {
                let m = &hits[i].meta;
                let section = match m.section {
                    Section::Base => "base",
                    Section::Vehicle => "vehicle",
                    Section::Universal => "universal",
                };
                json!({
                    "id": m.id, "name": m.name, "section": section, "category": m.category, "tags": m.tags, "description": m.description, "fits_base": m.fits_base,
                    "author": m.credits.author, "credit_line": m.credits.credit_line, "terms": m.credits.terms, "attach_bone": m.attach.as_ref().map(|a| &a.bone),
                    "sirens": m.stats.sirens, "triangles": m.stats.triangles, "size": m.stats.bounds.as_ref().map(|b| arr(Vec3::from(b.max) - Vec3::from(b.min))),
                })
            });
        }
        let id = AssetId(text(arg(a, 0), "the asset id")?.to_string());
        let o = opts(arg(a, 1), &["parent", "position", "offset", "rotation", "merge_materials", "shift_sirens", "allow_over_limit"], "upfit.library.insert()")?;
        let entry = lib.get(&id).map_err(|_| format!("the library has no asset with the id `{id}`"))?;
        if entry.meta.section == Section::Base {
            return Err(format!("{} is a whole car, not a part", entry.meta.name));
        }
        if o.contains_key("position") && o.contains_key("offset") {
            return Err("upfit.library.insert: give `position` or `offset`, not both".into());
        }
        let v = |k: &str| o.get(k).map(|v| vec3(v, k).map(arr)).transpose();
        let io = InsertOptions {
            top: None,
            attach_bone: None,
            offset: v("offset")?,
            rotation_deg: v("rotation")?,
            merge_materials: yes(o.get("merge_materials"), true),
            shift_sirens: yes(o.get("shift_sirens"), true),
            allow_over_limit: yes(o.get("allow_over_limit"), false),
            shift_extras: false,
        };
        let at = InsertAt { parent: o.get("parent").map(|p| self.node(p)).transpose()?, position: v("position")? };
        // textures are compared by content: give the working copy the document's bytes back
        let known: &Scene = self.doc.scene;
        if let Some(w) = &mut self.work {
            for (t, k) in w.textures.iter_mut().zip(&known.textures).filter(|(t, _)| t.dds.is_none()) {
                t.dds = k.dds.clone();
            }
        }
        let r = lib.insert_edit_known(self.s(), &id, &io, at, &|i| self.textures.hash(i, &self.s().textures[i])).map_err(|e| e.to_string())?;
        self.new_vertices += r.vertices;
        if self.new_vertices > limits::NEW_VERTICES {
            return Err(format!("the action would add more than {} vertices", limits::NEW_VERTICES));
        }
        self.push(r.edit)?;
        let mut warnings = r.warnings;
        let carried = lib.addon_data(&id).unwrap_or_default();
        if !carried.is_empty() {
            warnings.push(format!("the part also carries settings of the add-ons {}: they are used only when it is inserted from the Library", carried.keys().cloned().collect::<Vec<_>>().join(", ")));
        }
        let ids = |v: &[usize]| v.iter().map(|i| self.id(*i)).collect::<Vec<_>>();
        let map: Vec<Value> = r.siren_map.iter().map(|(a, b)| json!({"from": a, "to": b})).collect();
        let roots = ids(&r.roots);
        Ok(json!({"__multi": [roots.first(), {"roots": roots, "nodes": ids(&r.nodes), "attached_to": r.attached_to, "siren_map": map, "warnings": warnings}]}))
    }
}
