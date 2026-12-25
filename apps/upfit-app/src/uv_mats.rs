//! Which faces, which texture and which channel the UV editor shows.
//!
//! The rule is the 3D view's own: a face is textured by ITS material, so the editor shows one
//! material at a time over the texture that material samples on the shown channel. Everything
//! here is a pure function of the render scene, so the oracle tests (`uv_oracle.rs`) run the
//! same code the editor runs.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::Rect;
use upfit_mesh::uv::{self as core, UvRole, UvTopology};
use upfit_scene::{ParamValue, TextureSlot};

use crate::scene::Scene;
use crate::selection::NodeId;
use crate::uv_editor::{Bg, View2D};

/// One material of the edited part(s).
#[derive(Clone, Debug, PartialEq)]
pub struct PartMaterial {
    pub material: usize,
    pub name: String,
    pub shader: String,
    pub faces: usize,
}

/// One texture a material reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub role: UvRole,
    pub channel: u8,
    /// texture name as the material states it (`None` = the slot is empty)
    pub name: Option<String>,
    /// index into the document's textures when the file carries it
    pub texture: Option<usize>,
    /// the 3D view cannot show it either (no pixels / unknown format)
    pub no_picture: bool,
}

/// The livery sheet `material` reads: a real picture in its livery sampler. General rule for
/// every shader with such a sampler, whatever the texture is called.
pub fn livery(s: &Scene, material: usize) -> Option<Candidate> {
    samplers(s, material).into_iter().find(|c| c.role == UvRole::Livery && !c.no_picture && c.texture.is_some_and(|t| !is_flat(s, t)))
}

/// The material a part opens on: its paint when that has a livery sheet, however
/// small (a door's trim has more faces than its paint), else the one with the most faces.
pub fn default_material(s: &Scene, parts: &[NodeId]) -> Option<usize> {
    let mats = part_materials(s, parts);
    mats.iter().find(|m| default_channel(s, m.material, parts) > 0).or(mats.first()).map(|m| m.material)
}

/// Channel a material opens on: its livery's when it has a livery sheet and the
/// parts carry that channel, else the first (the one the 3D view samples).
pub fn default_channel(s: &Scene, material: usize, parts: &[NodeId]) -> u8 {
    let has = |c: u8| parts.iter().any(|&n| node_mesh(s, n).is_some_and(|m| m.uvs.len() > c as usize && m.submeshes.iter().any(|x| x.material == material)));
    livery(s, material).map(|c| c.channel).filter(|&c| has(c)).unwrap_or(0)
}

/// One entry of the background menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub texture: usize,
    pub channel: u8,
    pub label: String,
}

/// The background menu of `material` on `channel`: what it reads there; the vehicle's other
/// livery sheets (sign_1, sign_2, ...) when it has a livery; then the colour maps it reads on
/// other channels.
pub fn sheets(s: &Scene, material: usize, channel: u8) -> Vec<Sheet> {
    let all = samplers(s, material);
    let here = all.iter().filter(|c| c.channel == channel);
    let mut out: Vec<Sheet> = here.filter_map(|c| Some(Sheet { texture: c.texture?, channel, label: format!("{} ({})", s.textures[c.texture?].name, c.role.label()) })).collect();
    if let Some(l) = livery(s, material) {
        let mut more: Vec<(usize, usize)> = s.textures.iter().enumerate().filter(|(i, t)| Some(*i) != l.texture && s.doc.as_ref().is_some_and(|d| d.textures.get(*i).is_some_and(|x| x.dds.is_some())) && !is_flat(s, *i) && crate::meta_panel::sign_number(&t.name).is_some()).map(|(i, t)| (crate::meta_panel::sign_number(&t.name).unwrap(), i)).collect();
        more.sort();
        let first = Sheet { texture: l.texture.unwrap(), channel: l.channel, label: format!("{} (Livery)", s.textures[l.texture.unwrap()].name) };
        let list = std::iter::once(first).chain(more.into_iter().map(|(n, i)| Sheet { texture: i, channel: l.channel, label: format!("{} (Livery {n})", s.textures[i].name) }));
        out.extend(list.filter(|x| channel != l.channel || Some(x.texture) != l.texture).map(|x| on(x, channel)).collect::<Vec<_>>());
    }
    for c in all.iter().filter(|c| c.channel != channel && rank(c.role) <= 1 && !c.no_picture) {
        if let Some(t) = c.texture.filter(|t| !out.iter().any(|x| x.texture == *t && x.channel == c.channel)) {
            out.push(on(Sheet { texture: t, channel: c.channel, label: format!("{} ({})", s.textures[t].name, c.role.label()) }, channel));
        }
    }
    out
}

/// Says so when picking the sheet also changes the channel.
fn on(mut x: Sheet, shown: u8) -> Sheet {
    if x.channel != shown {
        x.label = format!("{}, channel {})", x.label.trim_end_matches(')'), x.channel + 1);
    }
    x
}

/// The default background and, when it is not a real picture, the reason in plain words.
#[derive(Clone, Debug, PartialEq)]
pub struct Background {
    pub bg: Bg,
    pub note: Option<String>,
}

fn node_mesh(s: &Scene, n: NodeId) -> Option<&upfit_scene::Mesh> {
    let d = s.doc.as_ref()?;
    d.meshes.get(d.nodes.get(n)?.mesh?)
}

/// Materials of `parts`, most faces first.
pub fn part_materials(s: &Scene, parts: &[NodeId]) -> Vec<PartMaterial> {
    let mut count: BTreeMap<usize, usize> = BTreeMap::new();
    for &n in parts {
        for sm in node_mesh(s, n).into_iter().flat_map(|m| &m.submeshes) {
            if sm.count >= 3 {
                *count.entry(sm.material.min(s.doc_materials)).or_default() += sm.count as usize / 3;
            }
        }
    }
    let mut out: Vec<PartMaterial> = count
        .into_iter()
        .map(|(material, faces)| PartMaterial { material, name: s.materials.get(material).map(|m| m.name.clone()).unwrap_or_default(), shader: s.materials.get(material).map(|m| m.shader.clone()).unwrap_or_default(), faces })
        .collect();
    out.sort_by_key(|m| (std::cmp::Reverse(m.faces), m.material));
    out
}

/// Material of every face of `node`.
pub fn face_materials(s: &Scene, node: NodeId) -> Vec<usize> {
    let Some(m) = node_mesh(s, node) else { return vec![] };
    let mut out = vec![s.doc_materials; m.indices.len() / 3];
    for sm in &m.submeshes {
        for f in sm.start / 3..(sm.start + sm.count) / 3 {
            if let Some(x) = out.get_mut(f as usize) {
                *x = sm.material.min(s.doc_materials);
            }
        }
    }
    out
}

pub fn faces_of(s: &Scene, node: NodeId, material: usize) -> BTreeSet<u32> {
    face_materials(s, node).iter().enumerate().filter(|(_, m)| **m == material).map(|(f, _)| f as u32).collect()
}

/// The material most of the selected faces use.
pub fn dominant_material(s: &Scene, faces: &crate::selection::FaceMap, parts: &[NodeId]) -> Option<usize> {
    let mut count: BTreeMap<usize, usize> = BTreeMap::new();
    for (&n, fs) in faces.iter().filter(|(n, _)| parts.contains(n)) {
        let fm = face_materials(s, n);
        for m in fs.iter().filter_map(|&f| fm.get(f as usize)) {
            *count.entry(*m).or_default() += 1;
        }
    }
    count.into_iter().max_by_key(|(m, c)| (*c, std::cmp::Reverse(*m))).map(|x| x.0)
}

/// Order in which a role is offered / picked as the background: colour maps before the rest.
fn rank(r: UvRole) -> u8 {
    match r {
        UvRole::Diffuse | UvRole::PlateBackground => 0,
        UvRole::Livery | UvRole::PlateFont => 1,
        UvRole::Detail => 2,
        UvRole::Normal | UvRole::LiveryNormal | UvRole::PlateNormal | UvRole::PlateFontNormal => 3,
        UvRole::Specular => 4,
        _ => 5,
    }
}

/// Every texture `material` reads, with its channel, colour maps first.
pub fn samplers(s: &Scene, material: usize) -> Vec<Candidate> {
    let (Some(d), Some(rm)) = (s.doc.as_ref(), s.materials.get(material)) else { return vec![] };
    let Some(dm) = d.materials.get(material) else { return vec![] };
    let slot_of = |r: UvRole| match r {
        // a licence plate's picture is stored as the diffuse map too
        UvRole::Diffuse | UvRole::PlateBackground => Some(TextureSlot::Diffuse),
        UvRole::Livery => Some(TextureSlot::Diffuse2),
        UvRole::Normal => Some(TextureSlot::Normal),
        UvRole::Dirt => Some(TextureSlot::Dirt),
        UvRole::Specular => Some(TextureSlot::Specular),
        _ => None,
    };
    let list: Vec<(String, u8, UvRole)> = match dm.shader.as_deref().and_then(core::shader_uv) {
        Some(sh) => sh.samplers.iter().filter(|x| !matches!(x.2, UvRole::Damage | UvRole::Snow)).map(|x| (x.0.to_string(), x.1, x.2)).collect(),
        // a shader outside the vanilla table: its texture slots, all on the first channel
        None => [UvRole::Diffuse, UvRole::Livery, UvRole::Normal, UvRole::Specular, UvRole::Dirt].into_iter().filter(|r| dm.textures.iter().any(|t| Some(t.slot) == slot_of(*r))).map(|r| (String::new(), 0, r)).collect(),
    };
    let mut out: Vec<Candidate> = list
        .into_iter()
        .map(|(sampler, channel, role)| {
            let slot = slot_of(role).and_then(|k| dm.textures.iter().find(|t| t.slot == k));
            // an edited material names its texture in the parameter block, else the slot's index
            let (name, texture) = match dm.param_value(&sampler) {
                Some(ParamValue::Texture(t)) => {
                    let ix = t.as_ref().and_then(|t| d.textures.iter().position(|x| crate::scene::tex_key(&x.name) == crate::scene::tex_key(t)));
                    (t.clone(), ix)
                }
                _ => (slot.map(|t| t.name.clone()), slot.and_then(|t| t.texture)),
            };
            // the diffuse map is exactly what the 3D view binds (a livery preview's composite is
            // not a document texture: the material's own map stays the answer then)
            let (texture, no_picture) = match (role, rm.diffuse) {
                (UvRole::Diffuse | UvRole::PlateBackground, Some(t)) if t < d.textures.len() => (Some(t), false),
                (UvRole::Diffuse | UvRole::PlateBackground, None) => (texture, true),
                _ => (texture, texture.is_none_or(|t| d.textures[t].dds.is_none())),
            };
            Candidate { role, channel, name, texture, no_picture }
        })
        .collect();
    // whatever the shader calls it: the texture the 3D view draws is on offer, and first
    if let Some(t) = rm.diffuse.filter(|&t| t < d.textures.len() && !out.iter().any(|c| c.channel == 0 && c.texture == Some(t))) {
        out.push(Candidate { role: UvRole::Diffuse, channel: 0, name: Some(d.textures[t].name.clone()), texture: Some(t), no_picture: false });
    }
    let drawn = |c: &Candidate| c.channel == 0 && rm.diffuse.is_some() && c.texture == rm.diffuse;
    out.sort_by_key(|c| (!drawn(c), rank(c.role), c.channel));
    out
}

/// The textures `material` reads on `channel`, in menu order.
pub fn candidates(s: &Scene, material: usize, channel: u8) -> Vec<Candidate> {
    samplers(s, material).into_iter().filter(|c| c.channel == channel).collect()
}

/// A texture of 4 x 4 pixels or less: a flat colour, not a picture.
pub fn is_flat(s: &Scene, t: usize) -> bool {
    s.textures.get(t).is_some_and(|x| x.width <= 4 && x.height <= 4)
}

/// The background for `material` on `channel`: the first texture it samples there.
pub fn default_background(s: &Scene, material: usize, channel: u8) -> Background {
    let c = candidates(s, material, channel);
    let Some(first) = c.first() else {
        return Background { bg: Bg::Checker, note: Some(format!("This material reads no texture on channel {}: checker shown", channel + 1)) };
    };
    match (first.texture, &first.name) {
        (Some(t), _) if !first.no_picture => {
            let note = is_flat(s, t).then(|| format!("{} is one flat colour ({}×{} pixels)", s.textures[t].name, s.textures[t].width, s.textures[t].height));
            Background { bg: Bg::Texture(t), note }
        }
        (_, Some(n)) => Background { bg: Bg::Checker, note: Some(format!("{n} has no picture in this file, the 3D view uses a flat colour: checker shown")) },
        (_, None) => Background { bg: Bg::Checker, note: Some(format!("This material has no {} texture: checker shown", first.role.label().to_lowercase())) },
    }
}

/// Another channel on which `material` reads a real picture (its livery), when the shown
/// channel only has a flat colour or nothing.
pub fn picture_elsewhere(s: &Scene, material: usize, channel: u8) -> Option<Candidate> {
    let real = |c: &Candidate| rank(c.role) <= 1 && !c.no_picture && c.texture.is_some_and(|t| !is_flat(s, t));
    let all = samplers(s, material);
    if all.iter().any(|c| c.channel == channel && real(c)) {
        return None;
    }
    all.into_iter().find(|c| c.channel != channel && real(c))
}

/// Islands with at least one corner outside the 0..1 square, of `islands` islands shown.
pub fn island_counts(t: &UvTopology, shown: Option<&BTreeSet<u32>>) -> (usize, usize) {
    let mut out: BTreeMap<u32, bool> = BTreeMap::new();
    for (f, c) in t.faces.iter().enumerate() {
        if shown.is_some_and(|s| !s.contains(&(f as u32))) {
            continue;
        }
        let o = c.iter().any(|&u| t.uv[u as usize].iter().any(|x| !(-1e-4..=1.0001).contains(x)));
        *out.entry(t.island_of_face[f]).or_default() |= o;
    }
    (out.len(), out.values().filter(|x| **x).count())
}

/// What the 3D view samples for each document face of `node`: (texture, UV of the centre).
pub fn rendered_faces(s: &Scene, node: usize) -> BTreeMap<u32, (Option<usize>, [f32; 2])> {
    let mut out = BTreeMap::new();
    for &di in &s.nodes[node].draws {
        let d = &s.draws[di];
        for t in d.first_index / 3..(d.first_index + d.index_count) / 3 {
            let uv = [0, 1, 2].map(|k| s.vertices[s.indices[t as usize * 3 + k] as usize].uv);
            out.insert(s.tri_face[t as usize], (s.materials[d.material].diffuse, centre(uv)));
        }
    }
    out
}

fn centre(p: [[f32; 2]; 3]) -> [f32; 2] {
    [(p[0][0] + p[1][0] + p[2][0]) / 3.0, (p[0][1] + p[1][1] + p[2][1]) / 3.0]
}

/// Faces of `node` checked and faces whose spot on the canvas is not the texel the 3D view
/// samples: another texture, another place, or no texture there at all. `view` / `r` place the
/// layout exactly as painted; `repeat` = the background repeats outside the square.
pub fn oracle(s: &Scene, node: usize, t: &UvTopology, shown: Option<&BTreeSet<u32>>, bg: Bg, repeat: bool, view: &View2D, r: Rect) -> (usize, usize) {
    let (mut n, mut bad) = (0, 0);
    for (f, (tex, want)) in rendered_faces(s, node) {
        if shown.is_some_and(|x| !x.contains(&f)) {
            continue;
        }
        n += 1;
        bad += !on_texel(s, tex, want, centre(t.faces[f as usize].map(|u| t.uv[u as usize])), bg, repeat, view, r) as usize;
    }
    (n, bad)
}

/// Is the canvas under the editor's UV `at` the texel `want` of the texture `tex` the 3D view
/// samples (`None` = it draws a flat colour)?
#[allow(clippy::too_many_arguments)]
pub fn on_texel(s: &Scene, tex: Option<usize>, want: [f32; 2], at: [f32; 2], bg: Bg, repeat: bool, view: &View2D, r: Rect) -> bool {
    let sq = Rect::from_min_max(view.to_screen(r, [0.0, 0.0]), view.to_screen(r, [1.0, 1.0]));
    match (bg, tex) {
        (Bg::Texture(b), Some(x)) if b == x => {
            let p = view.to_screen(r, at);
            let got = [(p.x - sq.left()) / sq.width(), (p.y - sq.top()) / sq.height()];
            let size = [s.textures[x].width.max(1) as f32, s.textures[x].height.max(1) as f32];
            (0..2).all(|k| {
                // one texel, or the screen's own precision when zoomed far out
                let tol = (1.0 / size[k]).max(0.1 / view.zoom);
                let d = (got[k] - want[k]).rem_euclid(1.0);
                d.min(1.0 - d) <= tol && (repeat || (-tol..=1.0 + tol).contains(&got[k]))
            })
        }
        // a flat colour in 3D: anything but a texture is right
        (b, None) => !matches!(b, Bg::Texture(_)),
        _ => false,
    }
}
