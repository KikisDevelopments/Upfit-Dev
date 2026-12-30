//! Siren bone numbering: list `sirenN` bones, find gaps / duplicates / non-canonical
//! spellings / numbers over the project's siren limit, and renumber by position.
//!
//! Rules (vanilla palette): siren bones are `siren1..siren20` (32 with the SirenSetting
//! Limit Adjuster); no vanilla car spells them `siren_N`; carcols siren row N drives bone
//! `sirenN`. Glass bones `siren_glassN` / `sirenglass_N` belong to the siren with the same number
//! and are renumbered with it (their spelling is kept).
//!
//! Renumbering = ONE undo step: rig renames (`edit_rig::rename`) + the siren setting's rows moved
//! with their bones (`SetSceneProp` on `upfit.carcols.sirens`), so the pattern stays on the light.

use glam::Vec3;
use upfit_meta::carcols::{SirenLight, SirenSetting};
use upfit_scene::edit::SceneEdit;
use upfit_scene::{Scene, Space};

/// Document property: siren limit ([`limit`] reads it).
pub const LIMIT_PROP: &str = upfit_meta::siren_limit::PROP_SIREN_LIMIT;
/// Document property: the project's siren setting (JSON of [`SirenSetting`]).
pub const SIRENS_PROP: &str = "upfit.carcols.sirens";
/// Document property: the project's light setting (JSON of `LightSetting`).
pub const LIGHTS_PROP: &str = "upfit.carcols.lights";

/// Siren limit of the document, as in a package. A larger one of a newer Upfit counts as the largest
/// known here; the text in the document stays.
pub use upfit_library::sirens::limit;

/// [`limit`] as a number.
pub fn siren_limit(doc: &Scene) -> usize {
    limit(doc).rows() as usize
}

/// `sirenN` -> (N, canonical). Accepts `siren_N`, `Siren N`, `SIREN-N` as non-canonical.
/// Glass bones (`siren_glassN`, `sirenglass_N`) are not sirens.
pub fn parse_siren(name: &str) -> Option<(u32, bool)> {
    let l = name.to_ascii_lowercase();
    let rest = l.strip_prefix("siren")?;
    if rest.contains("glass") {
        return None;
    }
    let digits = rest.trim_start_matches(['_', ' ', '-', '.']);
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n: u32 = digits.parse().ok()?;
    let canonical = name == format!("siren{n}") && !digits.starts_with('0');
    Some((n, canonical))
}

/// Siren glass bone -> (N, prefix) where the name is `prefix + N` (`siren_glass`, `sirenglass_`).
pub fn parse_glass(name: &str) -> Option<(u32, String)> {
    let l = name.to_ascii_lowercase();
    for p in ["siren_glass_", "siren_glass", "sirenglass_", "sirenglass"] {
        if let Some(d) = l.strip_prefix(p) {
            if !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()) {
                return Some((d.parse().ok()?, name[..p.len()].to_string()));
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
pub struct SirenBone {
    pub node: usize,
    pub name: String,
    pub number: u32,
    pub canonical: bool,
    /// Document-space world position.
    pub pos: Vec3,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Issue {
    /// No bone for this number below the highest one.
    Gap(u32),
    /// Several bones carry the same number (node indices).
    Duplicate(u32, Vec<usize>),
    /// Non-canonical spelling (`siren_3` -> `siren3`).
    Spelling { node: usize, name: String, canonical: String },
    /// Number above the project's siren limit.
    OverLimit { node: usize, number: u32, limit: usize },
    /// More siren bones than the limit allows.
    TooMany { count: usize, limit: usize },
}

impl Issue {
    pub fn text(&self) -> String {
        match self {
            Issue::Gap(n) => format!("gap: no siren{n} (its carcols row lights nothing)"),
            Issue::Duplicate(n, v) => format!("siren{n} used by {} bones", v.len()),
            Issue::Spelling { name, canonical, .. } => format!("{name}: the game only reads {canonical}"),
            Issue::OverLimit { number, limit, .. } => format!("siren{number} > {limit}: {}", if *limit == 20 { "needs the SirenSetting Limit Adjuster (set limit 32)" } else { "over the 32-light maximum" }),
            Issue::TooMany { count, limit } => format!("{count} siren bones > limit {limit}"),
        }
    }
    pub fn is_error(&self) -> bool {
        !matches!(self, Issue::Gap(_))
    }
}

/// Does the light preview light a mesh with this shader? `vehicle_lightsemissive` everywhere; under a siren every
/// shader with "emissive" in its name (the game's own light bars also use `vehicle_lightsemissive_siren`).
pub fn lights_up(shader: &str, under_siren: bool) -> bool {
    let s = shader.to_ascii_lowercase();
    s == "vehicle_lightsemissive" || (under_siren && s.contains("emissive"))
}

/// Sirens that have a mesh, but none that can light up: (number, shaders of their meshes). A siren without any mesh is
/// not listed, it has a glow only.
pub fn dark_sirens(doc: &Scene) -> Vec<(u32, Vec<String>)> {
    let mut found: std::collections::BTreeMap<u32, (bool, std::collections::BTreeSet<String>)> = Default::default();
    for (i, n) in doc.nodes.iter().enumerate() {
        let Some(mesh) = n.mesh.and_then(|m| doc.meshes.get(m)) else { continue };
        let mut at = Some(i);
        let number = loop {
            match at {
                None => break None,
                Some(k) => match parse_siren(&doc.nodes[k].name) {
                    Some((n, true)) => break Some(n),
                    _ => at = doc.nodes[k].parent,
                },
            }
        };
        let Some(number) = number else { continue };
        let e = found.entry(number).or_default();
        for s in &mesh.submeshes {
            let shader = doc.materials.get(s.material).and_then(|m| m.shader.as_deref()).unwrap_or("no shader");
            e.0 |= lights_up(shader, true);
            e.1.insert(shader.to_string());
        }
    }
    found.into_iter().filter(|(_, (lit, shaders))| !lit && !shaders.is_empty()).map(|(n, (_, s))| (n, s.into_iter().collect())).collect()
}

/// The line of the Lighting tab about [`dark_sirens`].
pub fn dark_line(dark: &[(u32, Vec<String>)]) -> Option<String> {
    let (_, first) = dark.first()?;
    let names = dark.iter().take(6).map(|(n, _)| format!("siren{n}")).collect::<Vec<_>>().join(", ");
    let more = if dark.len() > 6 { format!(" and {} more", dark.len() - 6) } else { String::new() };
    Some(format!("No lens to light up on {names}{more}: no mesh there has a light shader ({} instead). Give the lens vehicle_lightsemissive in the Materials tab. Until then only the glow shows.", first.join(", ")))
}

/// The game's siren setting whose directions and rotators these are, if they are still those of one:
/// `delta`, `start`, `rotate` and the rotators' speed of its rows. Colours, patterns, name and id do not count.
pub fn same_as_preset(s: &SirenSetting) -> Option<&'static SirenSetting> {
    static P: std::sync::OnceLock<Vec<SirenSetting>> = std::sync::OnceLock::new();
    let same = |a: &SirenLight, b: &SirenLight| {
        let of = |r: &SirenLight| [r.facing(), r.rest_heading(), if r.rotate { r.rotation.speed } else { 0.0 }];
        a.rotate == b.rotate && of(a).iter().zip(of(b)).all(|(x, y)| (x - y).abs() < 1e-3)
    };
    let all = P.get_or_init(|| upfit_meta::carcols::vanilla_presets().0);
    let mut hits = all.iter().filter(|p| {
        // a setting where everything looks ahead says nothing about a car
        p.sirens.iter().any(|r| r.rotate || r.facing() != 0.0) && s.sirens.len() >= p.sirens.len() && p.sirens.iter().zip(&s.sirens).all(|(a, b)| same(a, b))
    });
    hits.next()
}

/// One line for the tabs that edit the siren setting: whose directions these are. `bones` = siren numbers of the car.
pub fn preset_line(s: &SirenSetting, bones: &[u32]) -> Option<String> {
    let p = same_as_preset(s)?;
    let turning: Vec<String> = bones.iter().filter(|n| s.sirens.get(**n as usize - 1).is_some_and(|r| r.rotate)).map(|n| format!("siren{n}")).collect();
    let turning = if turning.is_empty() { String::new() } else { format!("; rotating: {}", turning.join(", ")) };
    Some(format!("Built-in directions of game setting {} ({}){turning}. They fit only a car with the same siren places.", p.id, p.name))
}

/// Siren bones of the document, sorted by number then node.
pub fn siren_bones(doc: &Scene) -> Vec<SirenBone> {
    let mut v: Vec<SirenBone> = doc
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            let (number, canonical) = parse_siren(&n.name)?;
            // inside a compound "siren1" ZModeler keeps an axis dummy and an L1 mesh that are called
            // "siren1" too; the exporter makes one bone of all three. A dummy with
            // another number that hangs off a compound is a siren of its own.
            if let Some(p) = n.parent.map(|p| &doc.nodes[p]).filter(|p| p.kind == upfit_scene::NodeKind::Compound) {
                let slot = n.lod.is_some_and(|l| matches!(l.level, upfit_scene::LodLevel::L(_))) && n.kind == upfit_scene::NodeKind::Mesh;
                if slot || parse_siren(&p.name).is_some_and(|x| x.0 == number) {
                    return None;
                }
            }
            Some(SirenBone { node: i, name: n.name.clone(), number, canonical, pos: doc.world_transform(i).w_axis.truncate() })
        })
        .collect();
    v.sort_by_key(|b| (b.number, b.node));
    v
}

pub fn issues(doc: &Scene) -> Vec<Issue> {
    let bones = siren_bones(doc);
    let limit = siren_limit(doc);
    let mut out = Vec::new();
    if bones.len() > limit {
        out.push(Issue::TooMany { count: bones.len(), limit });
    }
    let max = bones.iter().map(|b| b.number).max().unwrap_or(0);
    for n in 1..=max {
        let with: Vec<usize> = bones.iter().filter(|b| b.number == n).map(|b| b.node).collect();
        match with.len() {
            0 => out.push(Issue::Gap(n)),
            1 => {}
            _ => out.push(Issue::Duplicate(n, with)),
        }
    }
    for b in &bones {
        if b.number == 0 {
            out.push(Issue::OverLimit { node: b.node, number: 0, limit });
        }
        if !b.canonical {
            out.push(Issue::Spelling { node: b.node, name: b.name.clone(), canonical: format!("siren{}", b.number) });
        }
        if b.number as usize > limit {
            out.push(Issue::OverLimit { node: b.node, number: b.number, limit });
        }
    }
    out
}

/// Vehicle axes in document space: (left, front).
pub fn axes(space: Space) -> (Vec3, Vec3) {
    match space {
        // ZModeler: Y-up, front at -Z, a LHD driver (vehicle left) at +X
        Space::ZModeler => (Vec3::X, -Vec3::Z),
        // glTF: X mirrored on export, so vehicle left is -X
        Space::GltfRightHanded => (-Vec3::X, -Vec3::Z),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Front row first, each row left -> right (driver side first).
    Position,
    /// Mirror pairs: front -> back, outer -> inner; left = odd, right = even; centre lights get
    /// their own number in place.
    MirrorPairs,
}

/// New number for every siren bone (in [`siren_bones`] order), 1..=count.
pub fn renumber_plan(doc: &Scene, order: Order) -> Vec<(SirenBone, u32)> {
    let bones = siren_bones(doc);
    if bones.is_empty() {
        return vec![];
    }
    let (left, front) = axes(doc.space);
    let lf = |b: &SirenBone| (b.pos.dot(left), b.pos.dot(front));
    let (mut fmin, mut fmax, mut lmax) = (f32::MAX, f32::MIN, 0f32);
    for b in &bones {
        let (l, f) = lf(b);
        fmin = fmin.min(f);
        fmax = fmax.max(f);
        lmax = lmax.max(l.abs());
    }
    // rows: lights whose front coordinate is within 8 % of the siren spread are one row
    let band = ((fmax - fmin) * 0.08).max(1e-4);
    let row = |f: f32| ((fmax - f) / band).floor() as i64; // 0 = frontmost
    let centre = (lmax * 0.05).max(1e-4);
    let mut ordered: Vec<usize> = (0..bones.len()).collect();
    match order {
        Order::Position => {
            ordered.sort_by(|&a, &b| {
                let ((la, fa), (lb, fb)) = (lf(&bones[a]), lf(&bones[b]));
                row(fa).cmp(&row(fb)).then(lb.partial_cmp(&la).unwrap_or(std::cmp::Ordering::Equal)).then(bones[a].node.cmp(&bones[b].node))
            });
        }
        Order::MirrorPairs => {
            // pair each left light with the nearest mirrored right light
            let mut used = vec![false; bones.len()];
            let mut groups: Vec<Vec<usize>> = Vec::new();
            let mut lefts: Vec<usize> = (0..bones.len()).filter(|&i| lf(&bones[i]).0 > centre).collect();
            lefts.sort_by(|&a, &b| {
                let ((la, fa), (lb, fb)) = (lf(&bones[a]), lf(&bones[b]));
                row(fa).cmp(&row(fb)).then(lb.partial_cmp(&la).unwrap_or(std::cmp::Ordering::Equal))
            });
            // a partner must sit near the mirrored position (not just be the nearest right light)
            let spread = bones.iter().map(|b| b.pos).fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(mn, mx), p| (mn.min(p), mx.max(p)));
            let tol = ((spread.1 - spread.0).length() * 0.12).max(band);
            for &a in &lefts {
                used[a] = true;
                let m = bones[a].pos - 2.0 * bones[a].pos.dot(left) * left;
                let r = (0..bones.len()).filter(|&i| !used[i] && lf(&bones[i]).0 < -centre && bones[i].pos.distance(m) <= tol).min_by(|&x, &y| {
                    bones[x].pos.distance(m).partial_cmp(&bones[y].pos.distance(m)).unwrap_or(std::cmp::Ordering::Equal)
                });
                match r {
                    Some(r) => {
                        used[r] = true;
                        groups.push(vec![a, r]);
                    }
                    None => groups.push(vec![a]),
                }
            }
            for i in 0..bones.len() {
                if !used[i] {
                    groups.push(vec![i]);
                }
            }
            groups.sort_by(|ga, gb| {
                let key = |g: &Vec<usize>| {
                    let (l, f) = lf(&bones[g[0]]);
                    (row(f), -l.abs())
                };
                let (ka, kb) = (key(ga), key(gb));
                ka.0.cmp(&kb.0).then(ka.1.partial_cmp(&kb.1).unwrap_or(std::cmp::Ordering::Equal))
            });
            ordered = groups.into_iter().flatten().collect();
        }
    }
    ordered.into_iter().enumerate().map(|(k, i)| (bones[i].clone(), k as u32 + 1)).collect()
}

/// Rows of `s` re-ordered for a renumbering: row `new` takes old row `old` for every moved bone;
/// rows nobody moved into keep the remaining old rows in order. Length stays >= the old length.
pub fn remap_rows(s: &SirenSetting, moves: &[(u32, u32)]) -> SirenSetting {
    let n = s.sirens.len().max(moves.iter().map(|m| m.1 as usize).max().unwrap_or(0));
    let mut out = s.clone();
    out.resize(n);
    let mut rows: Vec<Option<SirenLight>> = vec![None; n];
    let mut taken = vec![false; out.sirens.len()];
    for &(old, new) in moves {
        let (o, nw) = (old as usize, new as usize);
        if o >= 1 && o <= out.sirens.len() && nw >= 1 {
            rows[nw - 1] = Some(out.sirens[o - 1].clone());
            taken[o - 1] = true;
        }
    }
    let mut rest = out.sirens.iter().enumerate().filter(|(i, _)| !taken[*i]).map(|(_, r)| r.clone());
    for r in rows.iter_mut() {
        if r.is_none() {
            *r = rest.next();
        }
    }
    out.sirens = rows.into_iter().map(|r| r.unwrap_or_default()).collect();
    out
}

/// The renumbering as ONE edit: renames (sirens + their glass bones) and, when the document has a
/// siren setting, its rows moved with the bones. `None` when nothing changes.
pub fn renumber_edit(doc: &Scene, order: Order) -> Option<(SceneEdit, usize)> {
    let plan = renumber_plan(doc, order);
    let mut edits = Vec::new();
    let mut moves = Vec::new();
    for (b, new) in &plan {
        let want = format!("siren{new}");
        if b.name != want {
            edits.push(upfit_scene::edit_rig::rename(doc, b.node, &want));
        }
        if b.number != *new {
            moves.push((b.number, *new));
        }
    }
    // glass bones follow their siren's number
    let map: std::collections::HashMap<u32, u32> = moves.iter().copied().collect();
    for (i, n) in doc.nodes.iter().enumerate() {
        if let Some((num, prefix)) = parse_glass(&n.name) {
            if let Some(new) = map.get(&num) {
                edits.push(upfit_scene::edit_rig::rename(doc, i, &format!("{prefix}{new}")));
            }
        }
    }
    if edits.is_empty() {
        return None;
    }
    let renamed = edits.len();
    if !moves.is_empty() {
        if let Some(cur) = doc.prop(SIRENS_PROP) {
            if let Ok(s) = serde_json::from_str::<SirenSetting>(cur) {
                let to = remap_rows(&s, &moves);
                edits.push(SceneEdit::SetSceneProp { key: SIRENS_PROP.into(), from: Some(cur.to_string()), to: Some(serde_json::to_string(&to).expect("siren json")) });
            }
        }
    }
    Some((SceneEdit::Batch { label: format!("Renumber sirens ({renamed} renamed)"), edits }, renamed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;
    use upfit_scene::{Node, NodeKind};

    fn doc(bones: &[(&str, [f32; 3])]) -> Scene {
        let mut s = Scene { name: "t".into(), space: Space::ZModeler, ..Default::default() };
        let root = s.add_node(Node::new("chassis", NodeKind::Dummy), None);
        for (n, p) in bones {
            let mut d = Node::new(*n, NodeKind::Dummy);
            d.local = Mat4::from_translation(Vec3::from(*p));
            s.add_node(d, Some(root));
        }
        s
    }

    /// A car that got its setting from a preset is told so until its directions are its own.
    #[test]
    fn directions_of_a_preset_are_named() {
        let all = upfit_meta::carcols::vanilla_presets().0;
        let mut s = all.iter().find(|p| p.id == 13).unwrap().clone();
        s.id = 200;
        s.name = "car".into();
        s.resize(32);
        s.sirens[2].color = 0xFF00_FF00;
        s.sirens[2].flashiness.sequencer = 5;
        let line = preset_line(&s, &[1, 15, 16]).unwrap();
        assert!(line.contains("game setting 13 (police dual lightbar); rotating: siren15, siren16."), "{line}");
        s.sirens[14].rotate = false;
        assert_eq!(preset_line(&s, &[1, 15, 16]), None);
        let one = all.iter().find(|p| p.id == 1).unwrap();
        assert!(!preset_line(one, &[1]).unwrap().contains("rotating"));
        assert_eq!(same_as_preset(&SirenSetting::default()).map(|p| p.id), None);
    }

    #[test]
    fn sirens_without_a_light_shader_are_named() {
        use upfit_scene::{Material, Mesh, SubMesh};
        let mut s = doc(&[("siren1", [0.0; 3]), ("siren2", [0.0; 3]), ("siren3", [0.0; 3]), ("siren4", [0.0; 3])]);
        for shader in ["vehicle_mesh", "vehicle_lightsemissive", "vehicle_lightsemissive_siren"] {
            s.materials.push(Material { shader: Some(shader.into()), ..Material::named(shader) });
        }
        // siren1: housing only; siren2: housing and lens; siren3: the light bar shader, one level down; siren4: no mesh
        for (bone, mats) in [(1, vec![0]), (2, vec![0, 1]), (3, vec![2])] {
            s.meshes.push(Mesh { submeshes: mats.iter().map(|m| SubMesh { material: *m, start: 0, count: 0 }).collect(), ..Default::default() });
            let mut n = Node::new("lens", NodeKind::Mesh);
            n.mesh = Some(s.meshes.len() - 1);
            s.add_node(n, Some(bone));
        }
        let dark = dark_sirens(&s);
        assert_eq!(dark, [(1, vec!["vehicle_mesh".to_string()])]);
        assert!(dark_line(&dark).unwrap().contains("siren1:") && dark_line(&[]).is_none());
        assert!(lights_up("Vehicle_LightsEmissive", false) && !lights_up("vehicle_dash_emissive", false) && lights_up("vehicle_dash_emissive", true));
    }

    #[test]
    fn names() {
        assert_eq!(parse_siren("siren12"), Some((12, true)));
        assert_eq!(parse_siren("siren_3"), Some((3, false)));
        assert_eq!(parse_siren("Siren 4"), Some((4, false)));
        assert_eq!(parse_siren("siren05"), Some((5, false)));
        assert_eq!(parse_siren("siren_glass1"), None);
        assert_eq!(parse_siren("sirenglass_3"), None);
        assert_eq!(parse_siren("siren"), None);
        assert_eq!(parse_glass("siren_glass7"), Some((7, "siren_glass".into())));
        assert_eq!(parse_glass("sirenglass_12"), Some((12, "sirenglass_".into())));
    }

    #[test]
    fn issues_found() {
        let mut d = doc(&[("siren1", [0.0; 3]), ("siren_3", [0.1, 0.0, 0.0]), ("siren3", [0.2, 0.0, 0.0]), ("siren22", [0.3, 0.0, 0.0])]);
        let is = issues(&d);
        assert!(is.contains(&Issue::Gap(2)));
        assert!(is.iter().any(|i| matches!(i, Issue::Duplicate(3, v) if v.len() == 2)));
        assert!(is.iter().any(|i| matches!(i, Issue::Spelling { canonical, .. } if canonical == "siren3")));
        assert!(is.iter().any(|i| matches!(i, Issue::OverLimit { number: 22, limit: 20, .. })));
        d.props.push((LIMIT_PROP.into(), "32".into()));
        assert!(!issues(&d).iter().any(|i| matches!(i, Issue::OverLimit { .. })));
    }

    #[test]
    fn a_lod_mesh_with_the_lamps_name_is_no_second_siren() {
        let mut s = doc(&[]);
        let lamp = s.add_node(Node::new("siren1", NodeKind::Compound), Some(0));
        let mut l1 = Node::new("siren1", NodeKind::Mesh);
        l1.lod = Some(upfit_scene::LodSlot::from_mask(2));
        s.add_node(l1, Some(lamp));
        let mut axis = Node::new("siren1", NodeKind::Dummy);
        axis.lod = Some(upfit_scene::LodSlot::from_mask(0));
        s.add_node(axis, Some(lamp));
        // a dummy that hangs off a compound is a siren of its own
        let mut hung = Node::new("siren2", NodeKind::Dummy);
        hung.lod = Some(upfit_scene::LodSlot::from_mask(0));
        s.add_node(hung, Some(lamp));
        assert_eq!(siren_bones(&s).iter().map(|b| (b.number, b.node)).collect::<Vec<_>>(), [(1, lamp), (2, lamp + 3)]);
        // two parts with one number are still reported
        s.add_node(Node::new("siren2", NodeKind::Dummy), Some(0));
        assert!(matches!(&issues(&s)[..], [Issue::Duplicate(2, v)] if v.len() == 2));
        s.nodes.last_mut().unwrap().name = "siren3".into();
        assert!(issues(&s).is_empty());
    }

    #[test]
    fn renumber_by_position_and_pairs() {
        // lightbar: front row (z = -1, front at -Z) left (+X) to right, rear row (z = +1); scrambled names
        let d = doc(&[
            ("siren7", [-0.5, 1.0, -1.0]), // front right
            ("siren_2", [0.5, 1.0, -1.0]), // front left
            ("siren3", [0.0, 1.0, -1.02]), // front centre
            ("siren9", [0.5, 1.0, 1.0]),   // rear left
            ("siren1", [-0.5, 1.0, 1.0]),  // rear right
            ("siren_glass7", [0.0; 3]),
        ]);
        let plan: Vec<(String, u32)> = renumber_plan(&d, Order::Position).into_iter().map(|(b, n)| (b.name, n)).collect();
        assert_eq!(plan, vec![("siren_2".into(), 1), ("siren3".into(), 2), ("siren7".into(), 3), ("siren9".into(), 4), ("siren1".into(), 5)]);
        let pairs: Vec<(String, u32)> = renumber_plan(&d, Order::MirrorPairs).into_iter().map(|(b, n)| (b.name, n)).collect();
        assert_eq!(pairs, vec![("siren_2".into(), 1), ("siren7".into(), 2), ("siren3".into(), 3), ("siren9".into(), 4), ("siren1".into(), 5)]);

        // a lone left light must not pair with a far-away right one
        let lone = doc(&[("siren1", [0.6, 1.0, -2.0]), ("siren2", [-0.6, 1.0, -2.0]), ("siren3", [0.3, 1.0, -2.1]), ("siren4", [0.5, 1.0, 2.4]), ("siren5", [-0.5, 1.0, 2.4])]);
        let p: Vec<(String, u32)> = renumber_plan(&lone, Order::MirrorPairs).into_iter().map(|(b, n)| (b.name, n)).collect();
        assert_eq!(p, vec![("siren1".into(), 1), ("siren2".into(), 2), ("siren3".into(), 3), ("siren4".into(), 4), ("siren5".into(), 5)]);
        // one edit: renames + glass + rows moved with their bones
        let mut d = d;
        let mut s = SirenSetting::default();
        for (i, r) in s.sirens.iter_mut().enumerate() {
            r.flashiness.sequencer = i as u32 + 1; // row k holds k
        }
        d.props.push((SIRENS_PROP.into(), serde_json::to_string(&s).unwrap()));
        let before = d.clone();
        let (e, renamed) = renumber_edit(&d, Order::Position).unwrap();
        assert_eq!(renamed, 6); // 5 sirens (siren_2 -> siren1 etc.) + glass 7 -> 3
        e.apply(&mut d).unwrap();
        let names: Vec<&str> = d.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["chassis", "siren3", "siren1", "siren2", "siren4", "siren5", "siren_glass3"]);
        assert!(issues(&d).is_empty());
        let s2: SirenSetting = serde_json::from_str(d.prop(SIRENS_PROP).unwrap()).unwrap();
        // new row 3 = old row 7 (front right), row 1 = old row 2, row 5 = old row 1
        assert_eq!(s2.sirens[2].flashiness.sequencer, 7);
        assert_eq!(s2.sirens[0].flashiness.sequencer, 2);
        assert_eq!(s2.sirens[4].flashiness.sequencer, 1);
        assert_eq!(s2.sirens[3].flashiness.sequencer, 9);
        assert_eq!(s2.sirens[1].flashiness.sequencer, 3);
        assert_eq!(s2.sirens.len(), 20);
        // every old row still exists exactly once
        let mut seqs: Vec<u32> = s2.sirens.iter().map(|r| r.flashiness.sequencer).collect();
        seqs.sort();
        assert_eq!(seqs, (1..=20).collect::<Vec<u32>>());
        // undo = one step back to the original
        e.invert().apply(&mut d).unwrap();
        assert_eq!(d.nodes.iter().map(|n| &n.name).collect::<Vec<_>>(), before.nodes.iter().map(|n| &n.name).collect::<Vec<_>>());
        assert_eq!(d.props, before.props);
        // already canonical -> nothing to do
        let mut c = doc(&[("siren1", [0.5, 0.0, 0.0]), ("siren2", [-0.5, 0.0, 0.0])]);
        assert!(renumber_edit(&c, Order::Position).is_none());
        c.nodes[1].name = "siren_1".into();
        assert!(renumber_edit(&c, Order::Position).is_some());
    }
}
