//! Scene -> vehicle rig: skeleton bones, LOD parts, collision hints.
//!
//! Rules:
//! * What is part of the car: `model_nodes.rs`. `Options` (ZModeler's alternative parts) is not.
//! * Every `CCompoundNode`, every non-slot `CDummyNode` and every free-standing mesh node is a
//!   bone. Bone name = node name lower-cased, `[` `]` removed, the LOD suffix (` L0`, `_L1`, ...)
//!   stripped, spaces -> `_`. Same-named nodes merge into one bone (first wins).
//! * Compound slot children: masks 1/2/4/8/16 = LOD L0..L4 meshes of the compound's bone, mask 0
//!   = the bone's property dummy, mask 32 / `[COL]` = collision (used for mass + chassis box).
//!   Free meshes take their LOD from the name suffix (no suffix = L0).
//! * Compounds named `[...]` (ZModeler wheel convention, `[wheel_lf]`) are *child-drawable*
//!   bones: their geometry goes into the physics child drawable, not the skinned model
//!   (vanilla: the wheel mesh lives in the `wheel_lf` child drawable).
//! * Root: the car's own `chassis`. Every other top-level part, also one without a parent (a merge
//!   at the scene root), is a bone under it, in its place in the world. Only a scene
//!   without a `chassis` gets a synthetic one at the origin.
//! * Space: ZModeler (Y-up, front -Z, mirrored) -> GTA (Z-up, front +Y): `(x,y,z) -> (-x,-z,y)`
//!   (a reflection: triangle winding is reversed and tangent handedness flipped).
//! * Bone tags: root 0; else `(elf_hash(UPPER(name)) % 0xFE8F) + 0x170` - matches 23,874 of
//!   23,874 non-root bones in the first 400 vanilla .yft (corpus_stats example).
//! * Edited rigs (Rig panel): names, parents, transforms and added dummies come from
//!   the scene as always; bone props `upfit.bone_tag` / `upfit.bone_flags` override the computed
//!   tag / vanilla flags (`upfit_scene::edit_rig`); a compound's own props count as bone props.

use glam::{Mat3, Mat4, Quat, Vec3};
use upfit_scene::{NodeKind, Scene};

pub use crate::model_nodes::ModelNodes;

/// ZModeler -> GTA axes.
pub fn to_gta(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, -v.z, v.y)
}

/// World orientation of a ZModeler node in GTA axes: `C * R * C^T` with `C` the axis map of
/// [`to_gta`] (a reflection, so the conjugate is a proper rotation again). Scale is removed;
/// nodes with a mirrored (det < 0) or degenerate matrix get the identity (a bone cannot carry a
/// reflection).
pub fn rot_to_gta(m: &Mat4) -> Quat {
    let r = Mat3::from_mat4(*m);
    let (x, y, z) = (r.x_axis, r.y_axis, r.z_axis);
    let (lx, ly, lz) = (x.length(), y.length(), z.length());
    if lx < 1e-6 || ly < 1e-6 || lz < 1e-6 || r.determinant() <= 0.0 {
        return Quat::IDENTITY;
    }
    let rn = Mat3::from_cols(x / lx, y / ly, z / lz);
    let c = Mat3::from_cols(Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, -1.0, 0.0));
    let g = c * rn * c.transpose();
    let q = Quat::from_mat3(&g).normalize();
    // snap numerically-identity orientations to exact identity (most bones)
    if q.angle_between(Quat::IDENTITY) < 1e-4 {
        Quat::IDENTITY
    } else if q.w < 0.0 {
        -q
    } else {
        q
    }
}

/// Vanilla bone tag of a bone name (non-root).
pub fn bone_tag(name: &str) -> u16 {
    let mut h: u32 = 0;
    for c in name.to_ascii_uppercase().bytes() {
        h = (h << 4).wrapping_add(c as u32);
        let g = h & 0xF000_0000;
        if g != 0 {
            h ^= g >> 24;
        }
        h &= !g;
    }
    ((h % 0xFE8F) + 0x170) as u16
}

pub fn clean_name(n: &str) -> String {
    let mut s = n.trim().replace(['[', ']'], "");
    let b = s.as_bytes();
    if b.len() >= 3 {
        let l = b.len();
        if (b[l - 3] == b' ' || b[l - 3] == b'_') && (b[l - 2] == b'L' || b[l - 2] == b'l') && (b'0'..=b'4').contains(&b[l - 1]) {
            s.truncate(l - 3);
        }
    }
    s.trim().to_ascii_lowercase().replace(' ', "_")
}

/// Bone name of a bone-creating node: [`clean_name`], except that helpers (dummies) keep a
/// `_l1`/`_L2` ending - only meshes carry LOD suffixes; vanilla and ZModeler have real
/// `wheelmesh_lf_l1` / `wheelmesh_lf_l2` bones (97 % of vanilla cars, the reference car).
pub fn bone_name(node: &upfit_scene::Node) -> String {
    if node.kind == NodeKind::Dummy {
        node.name.trim().replace(['[', ']'], "").trim().to_ascii_lowercase().replace(' ', "_")
    } else {
        clean_name(&node.name)
    }
}

/// LOD level from a name suffix (` L0`, `_L3`).
pub fn name_level(n: &str) -> Option<u8> {
    let b = n.trim().as_bytes();
    let l = b.len();
    if l >= 3 && (b[l - 3] == b' ' || b[l - 3] == b'_') && (b[l - 2] == b'L' || b[l - 2] == b'l') && (b'0'..=b'4').contains(&b[l - 1]) {
        Some(b[l - 1] - b'0')
    } else {
        None
    }
}

#[derive(Clone, Debug)]
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    /// Bone pivot in model space (GTA coordinates).
    pub world: Vec3,
    /// Bone orientation in model space (GTA axes), from the source node's world matrix.
    /// ZModeler writes it (steering wheel tilt, light/exhaust directions); vanilla too
    /// (police `steeringwheel`). The exporter resets it to identity for physics-part and
    /// child-drawable bones (their bounds/drawables are built axis-aligned).
    pub rot: Quat,
    pub tag: u16,
    pub flags: u16,
    /// Geometry of this bone goes to the physics child drawable (`[wheel_lf]`).
    pub child_drawable: bool,
    pub props: Vec<(String, String)>,
    /// Collision meshes (scene node indices) and collision property sets.
    pub collision_nodes: Vec<usize>,
    pub collision_props: Vec<(String, String)>,
    /// Scene node the bone was created from (None for the synthetic root).
    pub node: Option<usize>,
    /// Scene nodes whose properties were merged into `props`, in merge order (the bone node,
    /// a compound's mask-0 property dummy, ...). The Rig panel edits the joint on the last one
    /// that carries a joint setting.
    pub prop_nodes: Vec<usize>,
}

/// Where a bone's effective joint limit comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointSource {
    /// `upfit.joint` set in the Rig panel (or imported from ZModeler's options).
    Prop,
    /// ZModeler `RotX/RotY/RotZ` options (projects saved before the import wrote `upfit.joint`).
    ZModeler,
    /// Vanilla default for the part name (doors/bonnet/boot).
    Vanilla,
    /// `upfit.joint = none`: explicitly no joint.
    Disabled,
    /// No joint (not a hinged part, no setting).
    None,
}

impl Bone {
    /// Last value of a bone property.
    pub fn prop(&self, key: &str) -> Option<&str> {
        self.props.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Effective joint limit: `upfit.joint` > ZModeler `RotX/RotY/RotZ` > vanilla default.
    pub fn joint(&self) -> (Option<upfit_scene::joint::JointLimit>, JointSource) {
        use upfit_scene::joint::{self as j, JointSetting};
        if let Some(s) = self.prop(j::PROP_JOINT).and_then(JointSetting::parse) {
            return match s {
                JointSetting::Limit(l) => (Some(l), JointSource::Prop),
                // a sliding part does not turn, also when its name has a vanilla hinge
                JointSetting::None | JointSetting::Slide(_) => (None, JointSource::Disabled),
            };
        }
        if let Some(l) = j::from_zmodeler(&self.props) {
            return (Some(l), JointSource::ZModeler);
        }
        match j::vanilla_default(&self.name) {
            Some(l) => (Some(l), JointSource::Vanilla),
            None => (None, JointSource::None),
        }
    }

    /// Sliding limit (`upfit.joint` = `slide ...`), in the bone's own axes.
    pub fn slide(&self) -> Option<upfit_scene::joint::SlideLimit> {
        use upfit_scene::joint::{JointSetting, PROP_JOINT};
        self.prop(PROP_JOINT).and_then(JointSetting::parse).and_then(|s| s.slide())
    }

    /// [`Bone::slide`] along the car axis it points at, for a bone the exporter writes unrotated
    /// (every physics part), and the angle in degrees between the two.
    pub fn slide_unrotated(&self) -> Option<(upfit_scene::joint::SlideLimit, f32)> {
        use upfit_scene::joint::{Axis, SlideLimit};
        let s = self.slide()?;
        let v = self.rot * [Vec3::X, Vec3::Y, Vec3::Z][s.axis.index()];
        let k = (0..3).max_by(|&a, &b| v[a].abs().total_cmp(&v[b].abs()))?;
        let t = SlideLimit::new(Axis::from_index(k), s.min, s.max);
        Some((if v[k] < 0.0 { t.reversed() } else { t }, v[k].abs().min(1.0).acos().to_degrees()))
    }
}

/// `0x100f` / `4111` -> u16.
pub fn parse_u16(s: &str) -> Option<u16> {
    let t = s.trim();
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(h) => u16::from_str_radix(h, 16).ok(),
        None => t.parse().ok(),
    }
}

/// One LOD mesh of a bone.
#[derive(Clone, Debug)]
pub struct Part {
    pub bone: usize,
    pub node: usize,
    pub level: u8,
}

#[derive(Clone, Debug, Default)]
pub struct Rig {
    pub bones: Vec<Bone>,
    pub parts: Vec<Part>,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
}

impl Rig {
    pub fn find(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }

    /// Mass from `[COL]` props (`Mass`).
    /// Local transform of a bone relative to its parent: (rotation, translation).
    pub fn local(&self, bone: usize) -> (Quat, Vec3) {
        let b = &self.bones[bone];
        match b.parent {
            Some(p) => {
                let pr = self.bones[p].rot.inverse();
                ((pr * b.rot).normalize(), pr * (b.world - self.bones[p].world))
            }
            None => (b.rot, b.world),
        }
    }

    pub fn mass(&self, bone: usize) -> Option<f32> {
        self.bones[bone]
            .collision_props
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case("mass"))
            .and_then(|(_, v)| v.split(',').next()?.trim().parse().ok())
    }

    pub fn build(scene: &Scene) -> Rig {
        let mut b = Builder { scene, rig: Rig::default(), tops: Vec::new(), chassis: None, car_bones: 0 };
        let m = ModelNodes::of(scene);
        b.rig.notes.extend(m.notes);
        b.rig.warnings.extend(m.warnings);
        if let Some(c) = m.chassis {
            b.visit(c, None);
            b.chassis = Some(c);
            b.car_bones = b.rig.bones.len();
        }
        let root = m.chassis.map(|_| b.tops[0]);
        for n in m.parts {
            b.visit(n, root);
        }
        b.finish()
    }
}

/// Top-level nodes the rig is built from, the chassis first (+ notes): [`ModelNodes`].
pub fn model_nodes(scene: &Scene) -> (Vec<usize>, Vec<String>) {
    let m = ModelNodes::of(scene);
    (m.all(), m.notes)
}

fn is_col(name: &str) -> bool {
    name.to_ascii_lowercase().contains("[col]")
}

struct Builder<'a> {
    scene: &'a Scene,
    rig: Rig,
    tops: Vec<usize>,
    /// Set once the chassis is done: it is not walked again inside a top-level part.
    chassis: Option<usize>,
    /// The first bones are the ones in the chassis: a top-level part of the same name joins the
    /// bone and changes nothing about it.
    car_bones: usize,
}

impl Builder<'_> {
    fn bone(&mut self, name: String, parent: Option<usize>, node: usize) -> usize {
        if let Some(i) = self.rig.find(&name) {
            return i;
        }
        let wm = self.scene.world_transform(node);
        let world = to_gta(wm.w_axis.truncate());
        let rot = rot_to_gta(&wm);
        let i = self.rig.bones.len();
        self.rig.bones.push(Bone {
            name,
            parent,
            children: Vec::new(),
            world,
            rot,
            tag: 0,
            flags: 0,
            child_drawable: false,
            props: Vec::new(),
            collision_nodes: Vec::new(),
            collision_props: Vec::new(),
            node: Some(node),
            prop_nodes: Vec::new(),
        });
        match parent {
            Some(p) => self.rig.bones[p].children.push(i),
            None => self.tops.push(i),
        }
        i
    }

    /// `n`, in a top-level part, has the name of a bone in the chassis. Geometry joins that bone
    /// (detail levels can stand beside their part); a helper's or compound's own settings do not.
    fn taken(&mut self, bone: usize, n: usize) -> bool {
        let yes = bone < self.car_bones && self.chassis.is_some();
        if yes {
            self.rig.warnings.push(format!("'{}' at the top level has the name of a part of the car: they are one bone in the export, with the settings and collision of the car's own. Give it another name to keep it apart", self.scene.nodes[n].name));
        }
        yes
    }

    fn collision(&mut self, n: usize, bone: Option<usize>) {
        let Some(bone) = bone else { return };
        let node = &self.scene.nodes[n];
        self.rig.bones[bone].collision_props.extend(node.props.iter().cloned());
        if node.mesh.is_some() {
            self.rig.bones[bone].collision_nodes.push(n);
        }
        for &c in &node.children {
            self.collision(c, Some(bone));
        }
    }

    fn visit(&mut self, n: usize, parent: Option<usize>) {
        let node = &self.scene.nodes[n];
        // mod kit part: exported as its own model, never part of the car
        if crate::kits::is_mod_root(node) || self.chassis == Some(n) {
            return;
        }
        if is_col(&node.name) {
            self.collision(n, parent);
            return;
        }
        match node.kind {
            NodeKind::Compound => {
                let bone = self.bone(clean_name(&node.name), parent, n);
                let taken = self.taken(bone, n);
                if !taken {
                    if node.name.trim_start().starts_with('[') {
                        self.rig.bones[bone].child_drawable = true;
                    }
                    // the compound's own props (Rig panel bone properties; ZModeler leaves them empty)
                    let own = node.props.clone();
                    self.rig.bones[bone].props.extend(own);
                    self.rig.bones[bone].prop_nodes.push(n);
                }
                for &c in &node.children {
                    let cn = &self.scene.nodes[c];
                    match cn.lod.map(|l| l.mask) {
                        Some(m @ (1 | 2 | 4 | 8 | 16)) => {
                            if cn.mesh.is_some() {
                                self.rig.parts.push(Part { bone, node: c, level: m.trailing_zeros() as u8 });
                            }
                        }
                        Some(0 | 32) if taken => {}
                        Some(0) => {
                            let props = cn.props.clone();
                            self.rig.bones[bone].props.extend(props);
                            self.rig.bones[bone].prop_nodes.push(c);
                        }
                        Some(32) => self.collision(c, Some(bone)),
                        Some(_) => {}
                        None => self.visit(c, Some(bone)),
                    }
                }
            }
            NodeKind::Mesh => {
                let bone = self.bone(clean_name(&node.name), parent, n);
                // a free-standing mesh that creates its bone carries the bone props (Rig panel)
                if self.rig.bones[bone].node == Some(n) {
                    let props = node.props.clone();
                    self.rig.bones[bone].props.extend(props);
                    self.rig.bones[bone].prop_nodes.push(n);
                }
                let level = node.lod.and_then(|l| match l.mask {
                    1 | 2 | 4 | 8 | 16 => Some(l.mask.trailing_zeros() as u8),
                    _ => None,
                });
                let level = level.or_else(|| name_level(&node.name)).unwrap_or(0);
                self.rig.parts.push(Part { bone, node: n, level });
                for &c in &node.children {
                    self.visit(c, Some(bone));
                }
            }
            NodeKind::Dummy => {
                let bone = self.bone(bone_name(node), parent, n);
                if !self.taken(bone, n) {
                    let props = node.props.clone();
                    self.rig.bones[bone].props.extend(props);
                    self.rig.bones[bone].prop_nodes.push(n);
                }
                for &c in &node.children {
                    self.visit(c, Some(bone));
                }
            }
            NodeKind::Group | NodeKind::Layer => {
                for &c in &node.children {
                    self.visit(c, parent);
                }
            }
        }
    }

    fn finish(mut self) -> Rig {
        // root: exactly one top-level "chassis"
        let single_chassis = self.tops.len() == 1 && self.rig.bones[self.tops[0]].name == "chassis";
        if !single_chassis {
            let tops = std::mem::take(&mut self.tops);
            self.rig.warnings.push(format!(
                "top level is [{}], not a single 'chassis' bone: inserted a synthetic 'chassis' root at the origin",
                tops.iter().map(|&t| self.rig.bones[t].name.clone()).collect::<Vec<_>>().join(", ")
            ));
            if let Some(existing) = self.rig.find("chassis") {
                // rename the non-top chassis to keep names unique
                self.rig.bones[existing].name = "chassis_part".into();
                self.rig.warnings.push("renamed nested 'chassis' to 'chassis_part'".into());
            }
            let root = self.rig.bones.len();
            self.rig.bones.push(Bone {
                name: "chassis".into(),
                parent: None,
                children: tops.clone(),
                world: Vec3::ZERO,
                rot: Quat::IDENTITY,
                tag: 0,
                flags: 0,
                child_drawable: false,
                props: Vec::new(),
                collision_nodes: Vec::new(),
                collision_props: Vec::new(),
                node: None,
                prop_nodes: Vec::new(),
            });
            for t in tops {
                self.rig.bones[t].parent = Some(root);
            }
            self.tops = vec![root];
        }
        // re-order bones depth-first from the root (parent index < child index)
        let mut order = Vec::new();
        fn dfs(r: &Rig, i: usize, out: &mut Vec<usize>) {
            out.push(i);
            for &c in &r.bones[i].children {
                dfs(r, c, out);
            }
        }
        dfs(&self.rig, self.tops[0], &mut order);
        let mut remap = vec![usize::MAX; self.rig.bones.len()];
        for (new, &old) in order.iter().enumerate() {
            remap[old] = new;
        }
        let old = std::mem::take(&mut self.rig.bones);
        for &o in &order {
            let mut b = old[o].clone();
            b.parent = b.parent.map(|p| remap[p]);
            b.children = b.children.iter().map(|&c| remap[c]).collect();
            self.rig.bones.push(b);
        }
        for p in &mut self.rig.parts {
            p.bone = remap[p.bone];
        }
        let t = crate::templates::templates();
        let mut overrides = Vec::new();
        for (i, b) in self.rig.bones.iter_mut().enumerate() {
            b.tag = if i == 0 { 0 } else { bone_tag(&b.name) };
            // vanilla flags for known names, minus LimitRotation (0x8): set again by plan_physics
            // for jointed parts
            let f = t.bone_flags(&b.name).unwrap_or(if i == 0 { 0x1077 } else { 0x7 });
            b.flags = f & !0x8;
            // Rig panel overrides
            if let Some(v) = b.prop(upfit_scene::edit_rig::PROP_BONE_FLAGS).and_then(parse_u16) {
                b.flags = v;
                overrides.push(format!("{} flags {v:#x}", b.name));
            }
            if i > 0 {
                if let Some(v) = b.prop(upfit_scene::edit_rig::PROP_BONE_TAG).and_then(parse_u16) {
                    b.tag = v;
                    overrides.push(format!("{} tag {v}", b.name));
                }
            }
        }
        if !overrides.is_empty() {
            self.rig.notes.push(format!("bone overrides: {}", overrides.join(", ")));
        }
        let mut tags: Vec<(u16, &str)> = self.rig.bones.iter().map(|b| (b.tag, b.name.as_str())).collect();
        tags.sort();
        for w in tags.windows(2) {
            if w[0].0 == w[1].0 {
                self.rig.warnings.push(format!("bone tag collision {}: {} / {}", w[0].0, w[0].1, w[1].1));
            }
        }
        if self.rig.bones.len() > 128 {
            self.rig.warnings.push(format!("{} bones > 128 (skeleton limit; vanilla max 125)", self.rig.bones.len()));
        }
        self.rig
    }
}

/// World transform of a scene node (ZModeler space).
pub fn world(scene: &Scene, n: usize) -> Mat4 {
    scene.world_transform(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(clean_name("vertex L0"), "vertex");
        assert_eq!(clean_name("chassis_L4"), "chassis");
        assert_eq!(clean_name("[wheel_lf]"), "wheel_lf");
        assert_eq!(name_level("chassis L2"), Some(2));
        assert_eq!(name_level("emissive"), None);
        let mut d = upfit_scene::Node::new("wheelmesh_lf_l1", NodeKind::Dummy);
        assert_eq!(bone_name(&d), "wheelmesh_lf_l1");
        d.kind = NodeKind::Mesh;
        assert_eq!(bone_name(&d), "wheelmesh_lf");
    }
    #[test]
    fn tags_match_vanilla_police() {
        // docs/dev/reports/raw/vanilla/police_bones.txt
        for (n, t) in [("bodyshell", 60113), ("bonnet", 42990), ("siren1", 24999), ("siren20", 5698), ("wheel_lf", 27922), ("chassis_dummy", 39433)] {
            assert_eq!(bone_tag(n), t, "{n}");
        }
    }
}
