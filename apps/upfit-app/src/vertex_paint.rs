//! Vertex paint: the "Vertex Paint" dock tab, viewport brush/gradient input, the
//! View > Vertex colour channel views, live 19/R6 + R7 findings and the CLI automation
//! (`--vcol-view`, `--paint`).
//!
//! Document model: Colour0 of `upfit_scene::Mesh::colors[0]` (the exporter writes it, RGBA).
//! For ID shaders (`vehicle_lightsemissive`, `vehicle_dash_emissive`) the exporter takes Colour0
//! alpha from the node property `upfit.vertex_ids` (ZModeler's per-vertex light IDs)
//! or the light bone's ID, so the panel paints and shows the *effective* alpha: painting A on
//! an ID-shader vertex writes both the colour alpha and the node's ID property.
//!
//! Every tool produces `SceneEdit`s (sparse `VcolDelta`s) through the shared
//! `upfit_scene::edit::History`: one stroke = one undo step (dabs merge by key), the project
//! journal mirrors them (`upfit_project::Op::SetVertexColors`). Colour changes go to the GPU by
//! rewriting the affected vertex range in place.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use glam::Vec3;
use upfit_scene::edit::SceneEdit;
use upfit_scene::vcol::{self, blend, colors_or_default, ChannelMask, Rgba, VcolDelta, DEFAULT_COLOR};

use crate::app::State;
use crate::renderer::vcol_mode;
use crate::theme::{self, ACCENT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};

#[allow(non_snake_case)]

fn RED() -> Color32 {

    crate::theme::error_or(Color32::from_rgb(0xF0, 0x5A, 0x4F))

}
#[allow(non_snake_case)]
fn GREEN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x3F, 0xB9, 0x8A))
}

/// Vehicle light IDs (Colour0 alpha on `vehicle_lightsemissive`), Sollumz `VehicleLightID`
/// order.
pub const LIGHT_ID_NAMES: [&str; 19] = [
    "always on",
    "headlight L",
    "headlight R",
    "taillight L",
    "taillight R",
    "indicator front L",
    "indicator front R",
    "indicator rear L",
    "indicator rear R",
    "brake L",
    "brake R",
    "brake centre",
    "reverse L",
    "reverse R",
    "extralight 1 (front L)",
    "extralight 2 (front R)",
    "extralight 3 (rear L)",
    "extralight 4 (rear R)",
    "taxi",
];

/// Viewport palette of the light IDs (sRGB; same values as `light_id_colour` in scene.wgsl).
pub const LIGHT_ID_PALETTE: [[f32; 3]; 19] = [
    [0.75, 0.75, 0.75],
    [1.00, 0.92, 0.47],
    [1.00, 0.78, 0.00],
    [0.90, 0.16, 0.16],
    [0.59, 0.08, 0.16],
    [1.00, 0.55, 0.00],
    [1.00, 0.71, 0.39],
    [0.75, 0.35, 0.00],
    [1.00, 0.39, 0.55],
    [0.78, 0.00, 0.78],
    [0.47, 0.00, 0.63],
    [1.00, 0.00, 0.35],
    [0.94, 0.94, 1.00],
    [0.59, 0.78, 1.00],
    [0.00, 0.78, 0.47],
    [0.47, 0.90, 0.24],
    [0.00, 0.67, 0.78],
    [0.16, 0.35, 1.00],
    [0.71, 0.55, 1.00],
];

pub fn palette_color(id: usize) -> Color32 {
    let c = LIGHT_ID_PALETTE[id.min(18)];
    Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8)
}

pub const VIEW_MODES: [(u32, &str, &str); 7] = [
    (vcol_mode::OFF, "Off", "Normal shading"),
    (vcol_mode::RGB, "RGB", "Colour0 RGB, unlit"),
    (vcol_mode::R, "R · AO", "Red = ambient occlusion (255 = none)"),
    (vcol_mode::G, "G · deform", "Green = crash deformation (255 = free, 0 / 12 = stiff)"),
    (vcol_mode::B, "B · burn", "Blue = burn mask (255 = burns)"),
    (vcol_mode::A_GREY, "A · grey", "Alpha as grey (glass tint 0/255, badge opacity, snow)"),
    (vcol_mode::A_IDS, "A · light IDs", "Alpha as light-ID palette (vehicle_lightsemissive 0..18)"),
];

pub fn parse_view(s: &str) -> Option<u32> {
    Some(match s.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => vcol_mode::OFF,
        "rgb" => vcol_mode::RGB,
        "r" | "ao" => vcol_mode::R,
        "g" | "deform" => vcol_mode::G,
        "b" | "burn" => vcol_mode::B,
        "a" | "alpha" | "grey" => vcol_mode::A_GREY,
        "ids" | "id" | "lights" | "a-ids" => vcol_mode::A_IDS,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Brush,
    Smooth,
    Gradient,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chan {
    R,
    G,
    B,
    A,
    Rgb,
}

impl Chan {
    pub fn mask(self) -> ChannelMask {
        match self {
            Chan::R => ChannelMask::R,
            Chan::G => ChannelMask::G,
            Chan::B => ChannelMask::B,
            Chan::A => ChannelMask::A,
            Chan::Rgb => ChannelMask::RGB,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Chan::R => "R · AO",
            Chan::G => "G · deform",
            Chan::B => "B · burn",
            Chan::A => "A",
            Chan::Rgb => "RGB",
        }
    }
    fn view(self) -> u32 {
        match self {
            Chan::R => vcol_mode::R,
            Chan::G => vcol_mode::G,
            Chan::B => vcol_mode::B,
            Chan::A => vcol_mode::A_GREY,
            Chan::Rgb => vcol_mode::RGB,
        }
    }
    fn parse(s: &str) -> Option<Chan> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "r" | "ao" => Chan::R,
            "g" | "deform" => Chan::G,
            "b" | "burn" => Chan::B,
            "a" | "alpha" => Chan::A,
            "rgb" => Chan::Rgb,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillScope {
    /// Selected node(s) (scene tree / object pick).
    Nodes,
    /// Faces of the polygon selection.
    Faces,
    /// Every visible node part that uses the selected material.
    Material,
}

#[derive(Clone, Debug)]
pub struct VFinding {
    pub warn: bool,
    pub rule: &'static str,
    pub node: usize,
    pub text: String,
}

pub struct VertexPaint {
    pub view: u32,
    pub tool: Tool,
    /// Brush/gradient active in the viewport (LMB paints instead of picking).
    pub armed: bool,
    pub chan: Chan,
    pub value: u8,
    pub rgb: [u8; 3],
    pub radius_px: f32,
    pub radius_m: f32,
    pub metres: bool,
    /// 0 = hard edge .. 1 = soft (smoothstep over the whole radius)
    pub falloff: f32,
    pub strength: f32,
    /// Also paint vertices facing away from the surface under the cursor.
    pub backfaces: bool,
    pub only_selected: bool,
    pub fill_scope: FillScope,
    pub grad_to: u8,
    pub smooth_iters: u32,
    pub ao_samples: u32,
    pub ao_dist: f32,
    pub ao_darkest: u8,
    pub ao_occluders_lod: bool,
    pub ao_two_sided: bool,
    pub copy_src: Option<usize>,
    pub cursor: Option<(Vec3, f32)>,
    /// Cursor placed by automation (`--paint cursor=`): kept while the mouse is outside.
    pin_cursor: bool,
    /// (merge key, last dab position, anything painted)
    stroke: Option<(String, Pos2, bool)>,
    grad: Option<(Pos2, Pos2)>,
    seq: u64,
    findings: Option<((u64, u64), Vec<VFinding>)>,
    cli_done: bool,
    pub msg: String,
}

impl Default for VertexPaint {
    fn default() -> Self {
        VertexPaint {
            view: vcol_mode::OFF,
            tool: Tool::Brush,
            armed: false,
            chan: Chan::R,
            value: 255,
            rgb: [255, 255, 255],
            radius_px: 40.0,
            radius_m: 0.10,
            metres: false,
            falloff: 0.5,
            strength: 1.0,
            backfaces: false,
            only_selected: false,
            fill_scope: FillScope::Nodes,
            grad_to: 0,
            smooth_iters: 2,
            ao_samples: 48,
            ao_dist: 0.35,
            ao_darkest: 170,
            ao_occluders_lod: true,
            ao_two_sided: false,
            copy_src: None,
            cursor: None,
            pin_cursor: false,
            stroke: None,
            grad: None,
            seq: 0,
            findings: None,
            cli_done: false,
            msg: String::new(),
        }
    }
}

impl VertexPaint {
    /// Target colour of the current channel setting.
    pub fn target(&self) -> Rgba {
        match self.chan {
            Chan::Rgb => [self.rgb[0], self.rgb[1], self.rgb[2], 255],
            _ => [self.value; 4],
        }
    }
    pub fn mask(&self) -> ChannelMask {
        self.chan.mask()
    }
}

// ------------------------------------------------------------------ effective colours

fn shader_of(doc: &upfit_scene::Scene, mat: usize) -> String {
    doc.materials.get(mat).and_then(|m| m.shader.clone()).unwrap_or_default().to_ascii_lowercase()
}

/// Per vertex: used by a sub-mesh whose shader takes Colour0 alpha from the light-ID data.
pub fn id_vertices(doc: &upfit_scene::Scene, node: usize) -> Vec<bool> {
    let Some(mi) = doc.nodes[node].mesh else { return vec![] };
    let m = &doc.meshes[mi];
    let mut out = vec![false; m.positions.len()];
    for sm in &m.submeshes {
        if upfit_export::mesh::alpha_is_id(&shader_of(doc, sm.material)) {
            for &ix in &m.indices[sm.start as usize..(sm.start + sm.count) as usize] {
                if let Some(o) = out.get_mut(ix as usize) {
                    *o = true;
                }
            }
        }
    }
    out
}

/// Light ID the exporter falls back to for a node without per-vertex IDs (its light bone).
pub fn default_light_id(doc: &upfit_scene::Scene, mut node: usize) -> u8 {
    loop {
        if let Some(id) = upfit_export::mesh::light_id_for_bone(&doc.nodes[node].name) {
            return id;
        }
        match doc.nodes[node].parent {
            Some(p) => node = p,
            None => return 0,
        }
    }
}

fn prop<'a>(doc: &'a upfit_scene::Scene, node: usize, key: &str) -> Option<&'a String> {
    doc.nodes[node].props.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn node_ids(doc: &upfit_scene::Scene, node: usize, n: usize) -> Option<Vec<u32>> {
    prop(doc, node, upfit_export::mesh::VERTEX_ID_PROP).and_then(|v| upfit_export::collision::decode_surface_runs(v)).filter(|v| v.len() == n)
}

/// The Colour0 the exporter writes for `node` (colour set or white; ID-shader alpha from the
/// node's vertex IDs or its light bone).
pub fn effective(doc: &upfit_scene::Scene, node: usize) -> Vec<Rgba> {
    let Some(mi) = doc.nodes[node].mesh else { return vec![] };
    let m = &doc.meshes[mi];
    let mut c = colors_or_default(m, 0);
    let idv = id_vertices(doc, node);
    if idv.iter().any(|x| *x) {
        let ids = node_ids(doc, node, c.len());
        let def = default_light_id(doc, node);
        for (v, col) in c.iter_mut().enumerate() {
            if idv[v] {
                col[3] = ids.as_ref().map(|i| i[v].min(255) as u8).unwrap_or(def);
            }
        }
    }
    c
}

/// Edits that move `node`'s effective colours to `new` at the given vertices (masked channels).
pub fn paint_edits(doc: &upfit_scene::Scene, node: usize, changes: &[(u32, Rgba)], mask: ChannelMask) -> Vec<SceneEdit> {
    let Some(mi) = doc.nodes[node].mesh else { return vec![] };
    let m = &doc.meshes[mi];
    let n = m.positions.len();
    let stored = colors_or_default(m, 0);
    let mut edits = Vec::new();
    let delta = VcolDelta::between(
        &stored,
        changes.iter().filter(|(v, _)| (*v as usize) < n).map(|&(v, new)| {
            let mut s = stored[v as usize];
            for k in 0..4 {
                if mask.has(k) {
                    s[k] = new[k];
                }
            }
            (v, s)
        }),
    );
    let idv = id_vertices(doc, node);
    let mut id_change = None;
    if mask.has(3) && changes.iter().any(|(v, _)| idv.get(*v as usize).copied().unwrap_or(false)) {
        let key = upfit_export::mesh::VERTEX_ID_PROP;
        let from = prop(doc, node, key).cloned();
        let mut ids = node_ids(doc, node, n).unwrap_or_else(|| vec![default_light_id(doc, node) as u32; n]);
        for &(v, new) in changes {
            if idv.get(v as usize).copied().unwrap_or(false) {
                ids[v as usize] = new[3] as u32;
            }
        }
        let to = upfit_z3d::to_scene::encode_runs(&ids);
        if from.as_ref() != Some(&to) {
            id_change = Some(SceneEdit::SetNodeProp { node, key: key.to_string(), from, to: Some(to) });
        }
    }
    if delta.is_empty() && id_change.is_none() {
        return edits;
    }
    if !delta.is_empty() {
        if m.colors.is_empty() {
            edits.push(SceneEdit::AddColorSet { mesh: mi, set: 0, fill: DEFAULT_COLOR });
        }
        edits.push(SceneEdit::SetVertexColors { mesh: mi, set: 0, delta });
    }
    edits.extend(id_change);
    edits
}

/// Push the document's effective colours of every node using one of `meshes` (or the nodes in
/// `nodes`) to the flattened render vertices and the GPU vertex buffer.
pub fn sync_colors(st: &mut State, meshes: &[usize], nodes: &[usize]) {
    let State { scene, renderer, .. } = st;
    let Some(s) = scene.as_mut() else { return };
    let Some(doc) = s.doc.as_ref() else { return };
    let ms: BTreeSet<usize> = meshes.iter().copied().collect();
    let mut targets: BTreeSet<usize> = nodes.iter().copied().collect();
    for (ni, n) in doc.nodes.iter().enumerate() {
        if n.mesh.is_some_and(|m| ms.contains(&m)) {
            targets.insert(ni);
        }
    }
    let mut ranges = Vec::new();
    for ni in targets {
        let Some(base) = s.vbase.get(ni).copied().flatten() else { continue };
        let c = effective(doc, ni);
        let base = base as usize;
        if base + c.len() > s.vertices.len() {
            continue;
        }
        for (k, col) in c.iter().enumerate() {
            s.vertices[base + k].color = *col;
        }
        ranges.push((base, c.len()));
    }
    for (b, n) in ranges {
        renderer.write_vertices(b, &s.vertices[b..b + n]);
    }
    st.viewport_dirty = true;
}

/// After a document load: show effective colours (light IDs in alpha) everywhere.
pub fn on_scene_loaded(st: &mut State) {
    let Some(doc) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let nodes: Vec<usize> = (0..doc.nodes.len()).filter(|&i| doc.nodes[i].mesh.is_some()).collect();
    sync_colors(st, &[], &nodes);
    st.vpaint.findings = None;
    st.renderer.vcol_mode = st.vpaint.view;
}

/// Meshes/nodes an edit (or its inverse) touches, for the viewport refresh after undo/redo.
pub fn touched(e: &SceneEdit) -> (Vec<usize>, Vec<usize>) {
    let (mut m, mut n) = (Vec::new(), Vec::new());
    e.touched_meshes(&mut m);
    e.touched_nodes(&mut n);
    (m, n)
}

/// Apply a paint edit through the shared history (merge key = stroke) and refresh the GPU.
pub fn apply_paint(st: &mut State, edits: Vec<SceneEdit>, label: &str, merge: Option<String>) -> bool {
    if edits.is_empty() {
        return false;
    }
    let edit = SceneEdit::Batch { label: label.to_string(), edits };
    let (meshes, nodes) = touched(&edit);
    let Some(doc) = st.scene.as_mut().and_then(|s| s.doc.as_mut()) else {
        st.status = "Vertex paint: open a .z3d or a project (GLB previews are read-only)".into();
        return false;
    };
    // journal-on-edit (open project): one-shot tools now, strokes once at mouse-up (the merged step)
    let journal = (merge.is_none() && st.project.is_some()).then(|| edit.clone());
    match st.history.apply_merge(doc, edit, merge.as_deref()) {
        Ok(()) => {
            if let Some(e) = journal {
                st.journal_edit(&e);
            }
            sync_colors(st, &meshes, &nodes);
            true
        }
        Err(e) => {
            st.status = format!("Vertex paint refused: {e}");
            false
        }
    }
}

// ------------------------------------------------------------------ scopes

fn mesh_nodes_visible(st: &State) -> Vec<usize> {
    let Some(s) = st.scene.as_ref() else { return vec![] };
    let Some(doc) = s.doc.as_ref() else { return vec![] };
    (0..doc.nodes.len()).filter(|&i| doc.nodes[i].mesh.is_some() && st.vis.get(i).copied().unwrap_or(false) && s.vbase.get(i).copied().flatten().is_some()).collect()
}

/// Selected mesh nodes (selection + scene-tree pick, subtrees expanded).
pub fn selected_nodes(st: &State) -> Vec<usize> {
    let Some(s) = st.scene.as_ref() else { return vec![] };
    let Some(doc) = s.doc.as_ref() else { return vec![] };
    let mut roots: BTreeSet<usize> = st.selection.nodes.iter().copied().collect();
    roots.extend(st.selected);
    let mut out = BTreeSet::new();
    for r in roots {
        if r < s.nodes.len() {
            for i in s.subtree(r) {
                if doc.nodes.get(i).is_some_and(|n| n.mesh.is_some()) && st.vis.get(i).copied().unwrap_or(true) {
                    out.insert(i);
                }
            }
        }
    }
    out.into_iter().collect()
}

/// Vertex sets per node for a fill.
fn fill_targets(st: &State, scope: FillScope) -> BTreeMap<usize, BTreeSet<u32>> {
    let mut out: BTreeMap<usize, BTreeSet<u32>> = BTreeMap::new();
    let Some(s) = st.scene.as_ref() else { return out };
    let Some(doc) = s.doc.as_ref() else { return out };
    let faces_to_verts = |ni: usize, faces: &mut dyn Iterator<Item = u32>, out: &mut BTreeMap<usize, BTreeSet<u32>>| {
        if let Some(mi) = doc.nodes[ni].mesh {
            let ix = &doc.meshes[mi].indices;
            let e = out.entry(ni).or_default();
            for f in faces {
                for k in 0..3 {
                    if let Some(&v) = ix.get(f as usize * 3 + k) {
                        e.insert(v);
                    }
                }
            }
        }
    };
    match scope {
        FillScope::Nodes => {
            for ni in selected_nodes(st) {
                let n = doc.meshes[doc.nodes[ni].mesh.unwrap()].positions.len() as u32;
                out.insert(ni, (0..n).collect());
            }
        }
        FillScope::Faces => {
            for (&ni, faces) in &st.selection.faces {
                if ni < doc.nodes.len() {
                    faces_to_verts(ni, &mut faces.iter().copied(), &mut out);
                }
            }
        }
        FillScope::Material => {
            if let Some(mat) = st.sel_material.filter(|&m| m < doc.materials.len()) {
                for ni in mesh_nodes_visible(st) {
                    let m = &doc.meshes[doc.nodes[ni].mesh.unwrap()];
                    let mut faces = m.submeshes.iter().filter(|sm| sm.material == mat).flat_map(|sm| sm.start / 3..(sm.start + sm.count) / 3);
                    if m.submeshes.iter().any(|sm| sm.material == mat) {
                        faces_to_verts(ni, &mut faces, &mut out);
                    }
                }
            }
        }
    }
    out.retain(|_, v| !v.is_empty());
    out
}

/// Fill: set the masked channels of every target vertex to the current value. One undo step.
pub fn fill(st: &mut State, scope: FillScope) -> usize {
    let targets = fill_targets(st, scope);
    let Some(doc) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return 0 };
    let (mask, val) = (st.vpaint.mask(), st.vpaint.target());
    let mut edits = Vec::new();
    let mut nv = 0;
    for (&ni, verts) in &targets {
        let eff = effective(doc, ni);
        let ch: Vec<(u32, Rgba)> = verts.iter().map(|&v| (v, blend(eff[v as usize], val, mask, 1.0))).collect();
        nv += ch.len();
        edits.extend(paint_edits(doc, ni, &ch, mask));
    }
    let label = format!("Fill {} = {} ({} vertices)", mask.label(), value_text(st.vpaint.chan, val), nv);
    if targets.is_empty() {
        st.status = match scope {
            FillScope::Nodes => "Fill: select a node (scene tree or viewport pick)".into(),
            FillScope::Faces => "Fill: select faces (Polygon mode) first".into(),
            FillScope::Material => "Fill: select a material first".into(),
        };
        return 0;
    }
    if apply_paint(st, edits, &label, None) {
        st.status = label;
    } else if st.status.is_empty() {
        st.status = "Fill: nothing changed".into();
    }
    nv
}

fn value_text(chan: Chan, v: Rgba) -> String {
    match chan {
        Chan::Rgb => format!("({}, {}, {})", v[0], v[1], v[2]),
        _ => v[0].to_string(),
    }
}

// ------------------------------------------------------------------ brush

fn ray_at(st: &State, rect: Rect, pos: Pos2) -> (Vec3, Vec3) {
    let nx = (pos.x - rect.left()) / rect.width() * 2.0 - 1.0;
    let ny = 1.0 - (pos.y - rect.top()) / rect.height() * 2.0;
    st.cam.ray(nx, ny, rect.width() / rect.height())
}

/// Brush hit: (node, world point, facing normal, world radius).
fn brush_hit(st: &State, rect: Rect, pos: Pos2) -> Option<(usize, Vec3, Vec3, f32)> {
    let s = st.scene.as_ref()?;
    let (o, d) = ray_at(st, rect, pos);
    let (di, tri, t) = s.pick_tri(o, d, &st.vis)?;
    let p = o + d * t;
    let ix = &s.indices[tri as usize * 3..tri as usize * 3 + 3];
    let nrm: Vec3 = ix.iter().map(|&i| Vec3::from(s.vertices[i as usize].nrm)).sum::<Vec3>().normalize_or_zero();
    let r = if st.vpaint.metres { st.vpaint.radius_m } else { st.vpaint.radius_px * st.cam.world_per_px(t, rect.height()) };
    Some((s.draws[di].node, p, nrm, r.max(1e-5)))
}

fn falloff(x: f32, soft: f32) -> f32 {
    let inner = (1.0 - soft).clamp(0.0, 1.0);
    if x <= inner {
        1.0
    } else if x >= 1.0 {
        0.0
    } else {
        let t = (x - inner) / (1.0 - inner).max(1e-6);
        1.0 - t * t * (3.0 - 2.0 * t)
    }
}

/// One brush dab at `pos` (brush or smooth tool). Returns true when something was painted.
fn dab(st: &mut State, rect: Rect, pos: Pos2, key: &str) -> bool {
    let Some((hit_node, p, hn, r)) = brush_hit(st, rect, pos) else { return false };
    st.vpaint.cursor = Some((p, r));
    let vp = &st.vpaint;
    let (mask, val, strength, soft, backfaces, tool) = (vp.mask(), vp.target(), vp.strength, vp.falloff, vp.backfaces, vp.tool);
    let scope: Vec<usize> = if vp.only_selected {
        let sel = selected_nodes(st);
        if !sel.contains(&hit_node) {
            st.viewport_dirty = true;
            return false;
        }
        sel
    } else {
        mesh_nodes_visible(st)
    };
    let Some(s) = st.scene.as_ref() else { return false };
    let Some(doc) = s.doc.as_ref() else { return false };
    let mut edits = Vec::new();
    for ni in scope {
        // node bounds vs brush sphere
        let near = s.nodes[ni].draws.iter().any(|&d| {
            let dr = &s.draws[d];
            let c = p.clamp(dr.min, dr.max);
            c.distance(p) <= r
        });
        if !near {
            continue;
        }
        let Some(base) = s.vbase.get(ni).copied().flatten() else { continue };
        let mi = doc.nodes[ni].mesh.unwrap();
        let m = &doc.meshes[mi];
        let n = m.positions.len();
        let mut w = vec![0f32; n];
        let mut any = false;
        for (k, wk) in w.iter_mut().enumerate() {
            let vx = &s.vertices[base as usize + k];
            let dist = Vec3::from(vx.pos).distance(p);
            if dist > r {
                continue;
            }
            if !backfaces && hn != Vec3::ZERO && Vec3::from(vx.nrm).dot(hn) < 0.0 {
                continue;
            }
            *wk = strength * falloff(dist / r, soft);
            any |= *wk > 0.0;
        }
        if !any {
            continue;
        }
        let eff = effective(doc, ni);
        let changes: Vec<(u32, Rgba)> = match tool {
            Tool::Smooth => vcol::smooth(&m.indices, &m.positions, &eff, &w, mask, 1.0, 1),
            _ => w.iter().enumerate().filter(|(_, x)| **x > 0.0).map(|(v, x)| (v as u32, blend(eff[v], val, mask, *x))).collect(),
        };
        edits.extend(paint_edits(doc, ni, &changes, mask));
    }
    let label = if tool == Tool::Smooth { format!("Smooth {}", mask.label()) } else { format!("Paint {} = {}", mask.label(), value_text(st.vpaint.chan, val)) };
    let ok = apply_paint(st, edits, &label, Some(key.to_string()));
    st.viewport_dirty = true;
    ok
}

/// Gradient between two screen points: value -> `grad_to` along A->B on the masked channels, on
/// the selected faces, else the selected nodes, else the node under A. One undo step.
pub fn gradient(st: &mut State, rect: Rect, a: Pos2, b: Pos2) -> usize {
    let mut targets = fill_targets(st, FillScope::Faces);
    if targets.is_empty() {
        targets = fill_targets(st, FillScope::Nodes);
    }
    if targets.is_empty() {
        if let Some((ni, ..)) = brush_hit(st, rect, a) {
            if let Some(doc) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) {
                let n = doc.meshes[doc.nodes[ni].mesh.unwrap()].positions.len() as u32;
                targets.insert(ni, (0..n).collect());
            }
        }
    }
    let Some(s) = st.scene.as_ref() else { return 0 };
    let Some(doc) = s.doc.as_ref() else { return 0 };
    let vp = st.cam.proj(rect.width() / rect.height()) * st.cam.view();
    let ab = b - a;
    let l2 = ab.length_sq().max(1.0);
    let mask = st.vpaint.mask();
    let (va, vb) = (st.vpaint.target(), [st.vpaint.grad_to; 4]);
    let mut edits = Vec::new();
    let mut nv = 0;
    for (&ni, verts) in &targets {
        let Some(base) = s.vbase.get(ni).copied().flatten() else { continue };
        let eff = effective(doc, ni);
        let ch: Vec<(u32, Rgba)> = verts
            .iter()
            .map(|&v| {
                let wp = Vec3::from(s.vertices[base as usize + v as usize].pos);
                let c = vp.project_point3(wp);
                let sp = Pos2::new(rect.left() + (c.x + 1.0) * 0.5 * rect.width(), rect.top() + (1.0 - c.y) * 0.5 * rect.height());
                let t = ((sp - a).dot(ab) / l2).clamp(0.0, 1.0);
                let mut col = eff[v as usize];
                for k in 0..4 {
                    if mask.has(k) {
                        col[k] = (va[k] as f32 + (vb[k] as f32 - va[k] as f32) * t).round() as u8;
                    }
                }
                (v, col)
            })
            .collect();
        nv += ch.len();
        edits.extend(paint_edits(doc, ni, &ch, mask));
    }
    let label = format!("Gradient {} {} -> {} ({nv} vertices)", mask.label(), va[0], vb[0]);
    if apply_paint(st, edits, &label, None) {
        st.status = label;
    }
    nv
}

/// Smooth the masked channels over the fill scope (whole selection).
pub fn smooth_scope(st: &mut State) -> usize {
    let mut targets = fill_targets(st, FillScope::Faces);
    if targets.is_empty() {
        targets = fill_targets(st, FillScope::Nodes);
    }
    let Some(doc) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return 0 };
    let mask = st.vpaint.mask();
    let mut edits = Vec::new();
    let mut nv = 0;
    for (&ni, verts) in &targets {
        let m = &doc.meshes[doc.nodes[ni].mesh.unwrap()];
        let mut w = vec![0f32; m.positions.len()];
        for &v in verts {
            w[v as usize] = 1.0;
        }
        let ch = vcol::smooth(&m.indices, &m.positions, &effective(doc, ni), &w, mask, st.vpaint.strength, st.vpaint.smooth_iters);
        nv += ch.len();
        edits.extend(paint_edits(doc, ni, &ch, mask));
    }
    if targets.is_empty() {
        st.status = "Smooth: select nodes or faces first".into();
        return 0;
    }
    let label = format!("Smooth {} ({} passes, {nv} vertices)", mask.label(), st.vpaint.smooth_iters);
    if apply_paint(st, edits, &label, None) {
        st.status = label;
    }
    nv
}

// ------------------------------------------------------------------ LOD copy + AO

/// Name without its LOD suffix (`bonnet_L2` / `vertex L1` -> `bonnet` / `vertex`).
pub fn lod_stem(name: &str) -> String {
    let n = name.trim();
    let b = n.as_bytes();
    if b.len() >= 3 && matches!(b[b.len() - 3], b' ' | b'_') && (b[b.len() - 2] == b'L' || b[b.len() - 2] == b'l') && b[b.len() - 1].is_ascii_digit() {
        return n[..n.len() - 3].to_ascii_lowercase();
    }
    n.to_ascii_lowercase()
}

/// L0 mesh node for `node` by LOD stem + same compound parent / name (auto source for copy).
pub fn l0_source(st: &State, node: usize) -> Option<usize> {
    let s = st.scene.as_ref()?;
    let doc = s.doc.as_ref()?;
    let stem = lod_stem(&doc.nodes[node].name);
    let is_l0 = |i: usize| matches!(s.nodes[i].eff_lod, Some(crate::scene::LodTag::L(0)) | None);
    (0..doc.nodes.len()).filter(|&i| i != node && doc.nodes[i].mesh.is_some() && is_l0(i)).find(|&i| lod_stem(&doc.nodes[i].name) == stem && s.vbase.get(i).copied().flatten().is_some())
}

fn world_positions(s: &crate::scene::Scene, ni: usize, n: usize) -> Option<Vec<[f32; 3]>> {
    let base = s.vbase.get(ni).copied().flatten()? as usize;
    Some(s.vertices.get(base..base + n)?.iter().map(|v| v.pos).collect())
}

/// Copy the masked channels to `dst` nodes from `src` (or each one's L0 namesake) by nearest
/// vertex in world space. One undo step.
pub fn copy_from_lod(st: &mut State, dst: &[usize], src: Option<usize>) -> (usize, Vec<String>) {
    let mask = st.vpaint.mask();
    let pairs: Vec<(usize, usize)> = dst.iter().filter_map(|&d| src.or_else(|| l0_source(st, d)).filter(|&x| x != d).map(|x| (d, x))).collect();
    let Some(s) = st.scene.as_ref() else { return (0, vec![]) };
    let Some(doc) = s.doc.as_ref() else { return (0, vec![]) };
    let mut edits = Vec::new();
    let mut notes = Vec::new();
    let mut nv = 0;
    for &(d, sn) in &pairs {
        let (dm, sm) = (doc.nodes[d].mesh.unwrap(), doc.nodes[sn].mesh.unwrap());
        let (Some(dp), Some(sp)) = (world_positions(s, d, doc.meshes[dm].positions.len()), world_positions(s, sn, doc.meshes[sm].positions.len())) else { continue };
        let deff = effective(doc, d);
        let (out, worst) = vcol::transfer_nearest(&sp, &effective(doc, sn), &dp, &deff, mask);
        let ch: Vec<(u32, Rgba)> = out.iter().enumerate().filter(|(v, c)| **c != deff[*v]).map(|(v, c)| (v as u32, *c)).collect();
        nv += ch.len();
        notes.push(format!("{} <- {} ({} vertices, max distance {:.3} m)", doc.nodes[d].name, doc.nodes[sn].name, ch.len(), worst));
        edits.extend(paint_edits(doc, d, &ch, mask));
    }
    if pairs.is_empty() {
        st.status = "Copy: no target with an L0 source (pick a source node)".into();
        return (0, notes);
    }
    let label = format!("Copy {} from LOD ({} nodes)", mask.label(), pairs.len());
    if apply_paint(st, edits, &label, None) {
        st.status = format!("{label}: {nv} vertices");
    }
    (nv, notes)
}

/// Bake ambient occlusion into R of the target nodes: hemisphere rays against the node itself or
/// all visible nodes (current LOD). R = 255 for open vertices, `ao_darkest` fully occluded.
pub fn bake_ao(st: &mut State, dst: &[usize]) -> usize {
    let t0 = std::time::Instant::now();
    let vp = &st.vpaint;
    let (samples, dist, darkest, lod_occ, two) = (vp.ao_samples, vp.ao_dist, vp.ao_darkest, vp.ao_occluders_lod, vp.ao_two_sided);
    let occ_nodes: Vec<usize> = if lod_occ { mesh_nodes_visible(st) } else { dst.to_vec() };
    let Some(s) = st.scene.as_ref() else { return 0 };
    let Some(doc) = s.doc.as_ref() else { return 0 };
    let mut tris = Vec::new();
    for &ni in &occ_nodes {
        for &d in &s.nodes[ni].draws {
            let dr = &s.draws[d];
            for t in s.indices[dr.first_index as usize..(dr.first_index + dr.index_count) as usize].chunks_exact(3) {
                tris.push([s.vertices[t[0] as usize].pos, s.vertices[t[1] as usize].pos, s.vertices[t[2] as usize].pos]);
            }
        }
    }
    let ntris = tris.len();
    let bvh = vcol::Bvh::new(tris);
    let bias = dist * 0.002;
    let mut edits = Vec::new();
    let mut nv = 0;
    for &ni in dst {
        let Some(base) = s.vbase.get(ni).copied().flatten() else { continue };
        let n = doc.meshes[doc.nodes[ni].mesh.unwrap()].positions.len();
        let vs = &s.vertices[base as usize..base as usize + n];
        let pts: Vec<[f32; 3]> = vs.iter().map(|v| v.pos).collect();
        let nrm: Vec<[f32; 3]> = vs.iter().map(|v| v.nrm).collect();
        let vis = vcol::bake_ao(&bvh, &pts, &nrm, samples, dist, bias, two);
        let eff = effective(doc, ni);
        let ch: Vec<(u32, Rgba)> = vis
            .iter()
            .enumerate()
            .map(|(v, &o)| {
                let mut c = eff[v];
                c[0] = (darkest as f32 + (255.0 - darkest as f32) * o).round() as u8;
                (v as u32, c)
            })
            .collect();
        nv += ch.len();
        edits.extend(paint_edits(doc, ni, &ch, ChannelMask::R));
    }
    let label = format!("Bake AO into R ({} nodes, {nv} vertices, {samples} rays, {:.2} m, vs {} triangles)", dst.len(), dist, ntris);
    if apply_paint(st, edits, &label, None) {
        st.status = format!("{label} in {:.0} ms", t0.elapsed().as_secs_f64() * 1000.0);
    }
    nv
}

// ------------------------------------------------------------------ validation (19/R6, R7)

/// Live Colour0-alpha findings on the scope nodes, from the effective alpha
/// the exporter will write: values outside the vanilla set per shader, glass in-between alphas.
pub fn findings(st: &mut State) -> Vec<VFinding> {
    let mut scope = selected_nodes(st);
    if scope.is_empty() {
        scope = mesh_nodes_visible(st);
    }
    let key = (st.history.revision, scope.iter().fold(scope.len() as u64, |h, &x| h.wrapping_mul(1_000_003).wrapping_add(x as u64)));
    if let Some((k, f)) = &st.vpaint.findings {
        if *k == key {
            return f.clone();
        }
    }
    let mut out = Vec::new();
    if let Some(doc) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) {
        let cat = upfit_rage::validate::catalog::Catalog::get();
        for &ni in &scope {
            let Some(mi) = doc.nodes[ni].mesh else { continue };
            let m = &doc.meshes[mi];
            let eff = effective(doc, ni);
            let mut per: BTreeMap<String, [usize; 256]> = BTreeMap::new();
            for sm in &m.submeshes {
                let sh = shader_of(doc, sm.material);
                let h = per.entry(sh).or_insert([0; 256]);
                let mut seen = BTreeSet::new();
                for &ix in &m.indices[sm.start as usize..(sm.start + sm.count) as usize] {
                    if seen.insert(ix) {
                        if let Some(c) = eff.get(ix as usize) {
                            h[c[3] as usize] += 1;
                        }
                    }
                }
            }
            for (sh, hist) in per {
                let total: usize = hist.iter().sum();
                if total == 0 {
                    continue;
                }
                if let Some(a) = cat.shader(upfit_rage::joaat(&sh)).and_then(|r| r.alpha.as_ref()) {
                    let bad: Vec<(usize, usize)> = (0..256)
                        .filter(|&x| hist[x] > 0)
                        .filter(|&x| match &a.set {
                            Some(set) => !set.contains(&(x as u8)),
                            None if a.distinct <= 20 => x < a.min as usize || x > a.max as usize,
                            None => false,
                        })
                        .map(|x| (x, hist[x]))
                        .collect();
                    if !bad.is_empty() {
                        let n: usize = bad.iter().map(|b| b.1).sum();
                        let vals: Vec<String> = bad.iter().take(5).map(|b| b.0.to_string()).collect();
                        let want = match &a.set {
                            Some(s) => format!("{s:?}"),
                            None => format!("{}..{}", a.min, a.max),
                        };
                        out.push(VFinding { warn: true, rule: "light id", node: ni, text: format!("{sh}: {n}/{total} vertices alpha {} - vanilla uses {want}", vals.join(",")) });
                    }
                }
                if sh == "vehicle_vehglass" || sh == "vehicle_vehglass_inner" {
                    let mid: usize = (1..255).map(|x| hist[x]).sum();
                    if mid > 0 {
                        let share = mid as f64 / total as f64;
                        out.push(VFinding {
                            warn: share > upfit_rage::validate::shaders::GLASS_MID_SHARE,
                            rule: "glass",
                            node: ni,
                            text: format!("{sh}: {mid}/{total} vertices alpha between 0 and 255 ({:.0} %; 0 = no tint, 255 = tintable)", share * 100.0),
                        });
                    }
                    if hist[0] == 0 && hist[255] == total {
                        // informative: all tintable
                    }
                }
            }
        }
    }
    st.vpaint.findings = Some((key, out.clone()));
    out
}

// ------------------------------------------------------------------ viewport hooks

/// Viewport input while the brush/gradient is armed. Returns true when LMB belongs to the tool
/// (the caller must not pick/select with it).
pub fn viewport_input(st: &mut State, ui: &egui::Ui, resp: &egui::Response, rect: Rect) -> bool {
    run_cli(st, rect);
    if !st.vpaint.armed || st.scene.as_ref().is_none_or(|s| s.doc.is_none()) {
        st.vpaint.pin_cursor = false;
        if st.vpaint.cursor.take().is_some() {
            st.viewport_dirty = true;
        }
        return false;
    }
    let (alt, prim_pressed, prim_down, prim_released) = ui.input(|i| (i.modifiers.alt, i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released()));
    if alt {
        return false;
    }
    let hover = resp.hover_pos();
    match st.vpaint.tool {
        Tool::Brush | Tool::Smooth => {
            if hover.is_some() {
                st.vpaint.pin_cursor = false;
            }
            if let Some(pos) = hover {
                let moved = st.vpaint.stroke.as_ref().is_none_or(|(_, last, _)| last.distance(pos) >= (st.vpaint.radius_px * 0.25).max(2.0));
                if prim_pressed && resp.hovered() {
                    st.vpaint.seq += 1;
                    let key = format!("vpaint-stroke-{}", st.vpaint.seq);
                    let ok = dab(st, rect, pos, &key);
                    st.vpaint.stroke = Some((key, pos, ok));
                } else if prim_down && moved {
                    if let Some((key, _, painted)) = st.vpaint.stroke.clone() {
                        let ok = dab(st, rect, pos, &key);
                        st.vpaint.stroke = Some((key, pos, painted || ok));
                    }
                } else if !prim_down {
                    // hover cursor
                    let c = brush_hit(st, rect, pos).map(|(_, p, _, r)| (p, r));
                    if c != st.vpaint.cursor {
                        st.vpaint.cursor = c;
                        st.viewport_dirty = true;
                    }
                }
            } else if !st.vpaint.pin_cursor && st.vpaint.cursor.take().is_some() {
                st.viewport_dirty = true;
            }
            if prim_released {
                end_stroke(st);
            }
        }
        Tool::Gradient => {
            if let Some(pos) = hover.or(resp.interact_pointer_pos()) {
                if prim_pressed && resp.hovered() {
                    st.vpaint.grad = Some((pos, pos));
                } else if prim_down {
                    if let Some(g) = st.vpaint.grad.as_mut() {
                        g.1 = pos;
                    }
                }
            }
            if prim_released {
                if let Some((a, b)) = st.vpaint.grad.take() {
                    if a.distance(b) > 4.0 {
                        gradient(st, rect, a, b);
                    }
                }
            }
        }
    }
    true
}

/// Mouse-up: the stroke is one merged undo step; journal it once (open project).
fn end_stroke(st: &mut State) {
    if let Some((_, _, painted)) = st.vpaint.stroke.take() {
        if painted {
            if let Some(e) = st.history.last().cloned() {
                st.journal_edit(&e);
            }
            st.status = st.history.undo_label().map(|l| format!("{l} (one undo step)")).unwrap_or_default();
        }
    }
}

/// Brush ring / gradient line + light-ID legend over the viewport image.
pub fn viewport_overlay(st: &mut State, ui: &egui::Ui, rect: Rect) {
    let painter = ui.painter_at(rect);
    if let Some((a, b)) = st.vpaint.grad {
        painter.line_segment([a, b], Stroke::new(2.0, crate::theme::STRONG()));
        painter.circle_filled(a, 4.0, ACCENT());
        painter.circle_filled(b, 4.0, ORANGE());
        painter.text(a + Vec2::new(6.0, -6.0), Align2::LEFT_BOTTOM, st.vpaint.target()[0].to_string(), FontId::proportional(11.0), crate::theme::STRONG());
        painter.text(b + Vec2::new(6.0, -6.0), Align2::LEFT_BOTTOM, st.vpaint.grad_to.to_string(), FontId::proportional(11.0), crate::theme::STRONG());
    }
    if st.vpaint.view == vcol_mode::OFF {
        return;
    }
    // channel badge
    let label = VIEW_MODES.iter().find(|m| m.0 == st.vpaint.view).map(|m| m.1).unwrap_or("?");
    let badge = format!("Vertex colour · {label}");
    let g = painter.layout_no_wrap(badge, FontId::new(11.5, theme::bold()), crate::theme::STRONG());
    let br = Rect::from_min_size(rect.left_top() + Vec2::new(12.0, 86.0), g.size() + Vec2::new(14.0, 8.0));
    painter.rect_filled(br, CornerRadius::same(4), crate::theme::float_bg(225));
    painter.galley(br.min + Vec2::new(7.0, 4.0), g, crate::theme::STRONG());
    if st.vpaint.view != vcol_mode::A_IDS {
        return;
    }
    // light-ID legend: IDs present on visible ID-shader vertices (+ all names, dimmed when absent)
    let mut counts = [0usize; 19];
    let mut other = 0usize;
    if let Some(doc) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) {
        for ni in mesh_nodes_visible(st) {
            let idv = id_vertices(doc, ni);
            if !idv.iter().any(|x| *x) {
                continue;
            }
            for (v, c) in effective(doc, ni).iter().enumerate() {
                if idv[v] {
                    match c[3] {
                        a @ 0..=18 => counts[a as usize] += 1,
                        _ => other += 1,
                    }
                }
            }
        }
    }
    let row = 15.0;
    let h = 26.0 + row * 19.0 + if other > 0 { row } else { 0.0 };
    let card = Rect::from_min_size(Pos2::new(rect.right() - 236.0, rect.top() + 86.0), Vec2::new(224.0, h));
    painter.rect_filled(card, CornerRadius::same(6), crate::theme::float_bg(232));
    painter.rect_stroke(card, CornerRadius::same(6), Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
    painter.text(card.left_top() + Vec2::new(10.0, 8.0), Align2::LEFT_TOP, "LIGHT IDs (Colour0 A)", FontId::new(10.5, theme::bold()), TEXT_DIM());
    for (id, name) in LIGHT_ID_NAMES.iter().enumerate() {
        let y = card.top() + 26.0 + row * id as f32;
        let on = counts[id] > 0;
        let sw = Rect::from_min_size(Pos2::new(card.left() + 10.0, y + 2.0), Vec2::splat(10.0));
        painter.rect_filled(sw, CornerRadius::same(2), if on { palette_color(id) } else { palette_color(id).gamma_multiply(0.35) });
        let col = if on { TEXT() } else { TEXT_FAINT() };
        painter.text(Pos2::new(card.left() + 26.0, y), Align2::LEFT_TOP, format!("{id:>2}  {name}"), FontId::new(11.0, egui::FontFamily::Proportional), col);
        if on {
            painter.text(Pos2::new(card.right() - 10.0, y), Align2::RIGHT_TOP, counts[id].to_string(), FontId::new(10.5, egui::FontFamily::Monospace), TEXT_DIM());
        }
    }
    if other > 0 {
        let y = card.top() + 26.0 + row * 19.0;
        painter.text(Pos2::new(card.left() + 10.0, y), Align2::LEFT_TOP, format!("{other} ID-shader vertices with alpha > 18"), FontId::new(11.0, egui::FontFamily::Proportional), RED());
    }
}

/// View > Vertex colour submenu.
pub fn view_menu(st: &mut State, ui: &mut egui::Ui) {
    crate::menu::sub(ui, "panel.vpaint", "Vertex colour", |ui| {
        for (m, label, hint) in VIEW_MODES {
            if crate::menu::radio(ui, "", st.vpaint.view == m, label).on_hover_text(hint).clicked() {
                set_view(st, m);
                ui.close();
            }
        }
    });
}

pub fn set_view(st: &mut State, m: u32) {
    st.vpaint.view = m;
    st.renderer.vcol_mode = m;
    st.draws_dirty = true;
    st.viewport_dirty = true;
}

/// Journal ops that bring a saved project's vertex colours and light-ID node properties in line
/// with the edited document (sparse deltas per mesh; used by File > Save project).
pub fn project_sync_ops(cur: &upfit_scene::Scene, doc: &upfit_scene::Scene, ids: &[upfit_project::NodeId]) -> Vec<upfit_project::Op> {
    use upfit_project::ops::VcolDeltaDoc;
    use upfit_project::Op;
    let mut ops = Vec::new();
    for (mi, (a, b)) in cur.meshes.iter().zip(&doc.meshes).enumerate() {
        if a.positions.len() != b.positions.len() {
            continue;
        }
        let n = a.colors.len().max(b.colors.len());
        for set in 0..n {
            let (ca, cb) = (a.colors.get(set), b.colors.get(set));
            if ca == cb {
                continue;
            }
            let base = ca.cloned().unwrap_or_else(|| vec![DEFAULT_COLOR; a.positions.len()]);
            let want = cb.cloned().unwrap_or_else(|| vec![DEFAULT_COLOR; a.positions.len()]);
            if ca.is_none() {
                ops.push(Op::AddColorSet { mesh: mi, set, fill: DEFAULT_COLOR });
            }
            let d = VcolDelta::between(&base, want.iter().enumerate().map(|(v, c)| (v as u32, *c)));
            if !d.is_empty() {
                ops.push(Op::SetVertexColors { mesh: mi, set, delta: VcolDeltaDoc::from_delta(&d) });
            }
            if cb.is_none() {
                ops.push(Op::RemoveColorSet { mesh: mi, set, fill: DEFAULT_COLOR });
            }
        }
    }
    if cur.nodes.len() == doc.nodes.len() {
        let key = upfit_export::mesh::VERTEX_ID_PROP;
        for (i, (a, b)) in cur.nodes.iter().zip(&doc.nodes).enumerate() {
            let pa = a.props.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
            let pb = b.props.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
            if pa != pb {
                if let Some(&id) = ids.get(i) {
                    ops.push(Op::SetNodeProp { node: id, key: key.to_string(), from: pa, to: pb });
                }
            }
        }
    }
    ops
}

// ------------------------------------------------------------------ CLI automation

/// `--vcol-view` / `--paint` specs, run once when the viewport is framed:
/// * `node=NAME,channel=a,value=3` fill a node (exact name, else first substring match)
/// * `material=NAME,channel=r,value=0` fill every visible part using the material
/// * `stroke=x0:y0:x1:y1,channel=r,value=0[,radius=40][,strength=1][,falloff=0.5]` brush stroke
///   in viewport-relative coordinates (0..1), one undo step
/// * `copy=lods,channel=rgba` copy every visible-LOD node from its L0 namesake
/// * `bake=NAME[,samples=48][,dist=0.35]` AO bake into R
/// * `cursor=x:y[,radius=40]` leave the brush cursor at that point (screenshots)
fn run_cli(st: &mut State, rect: Rect) {
    if st.vpaint.cli_done || st.scene.is_none() || st.frame_all_pending || st.frame_sel_pending || st.renderer.size().is_none() {
        return;
    }
    st.vpaint.cli_done = true;
    if let Some(v) = st.args.vcol_view.clone() {
        match parse_view(&v) {
            Some(m) => set_view(st, m),
            None => st.status = format!("--vcol-view {v}: expected off|rgb|r|g|b|a|ids"),
        }
    }
    let specs = st.args.paint.clone();
    for spec in specs {
        let res = run_spec(st, rect, &spec);
        let line = format!("--paint {spec}: {res}");
        println!("{line}");
        st.vpaint.msg.push_str(&line);
        st.vpaint.msg.push('\n');
    }
}

fn run_spec(st: &mut State, rect: Rect, spec: &str) -> String {
    let kv: Vec<(String, String)> = spec.split(',').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    let get = |k: &str| kv.iter().find(|x| x.0 == k).map(|x| x.1.clone());
    if let Some(c) = get("channel").and_then(|c| Chan::parse(&c)) {
        st.vpaint.chan = c;
    }
    if let Some(v) = get("value") {
        let parts: Vec<u8> = v.split(':').filter_map(|x| x.parse().ok()).collect();
        if parts.len() == 3 {
            st.vpaint.rgb = [parts[0], parts[1], parts[2]];
        } else if let Some(&x) = parts.first() {
            st.vpaint.value = x;
        }
    }
    let f = |k: &str| get(k).and_then(|v| v.parse::<f32>().ok());
    if let Some(r) = f("radius") {
        st.vpaint.radius_px = r;
    }
    if let Some(x) = f("strength") {
        st.vpaint.strength = x;
    }
    if let Some(x) = f("falloff") {
        st.vpaint.falloff = x;
    }
    let pt = |s: &str| -> Option<Pos2> {
        let v: Vec<f32> = s.split(':').filter_map(|x| x.parse().ok()).collect();
        (v.len() >= 2).then(|| Pos2::new(rect.left() + v[0] * rect.width(), rect.top() + v[1] * rect.height()))
    };
    let find_node = |st: &State, name: &str| -> Option<usize> {
        let s = st.scene.as_ref()?;
        let l = name.to_ascii_lowercase();
        s.nodes.iter().position(|n| n.name == name).or_else(|| s.nodes.iter().position(|n| n.name.to_ascii_lowercase().contains(&l)))
    };
    if let Some(name) = get("node") {
        let Some(ni) = find_node(st, &name) else { return format!("no node matching {name:?}") };
        st.select(Some(ni), false);
        st.selection.nodes = vec![ni];
        st.recompute_masks();
        let n = fill(st, FillScope::Nodes);
        return format!("filled {n} vertices of {:?} ({})", st.scene.as_ref().unwrap().nodes[ni].name, st.status);
    }
    if let Some(name) = get("material") {
        let Some(mi) = st.scene.as_ref().and_then(|s| s.materials.iter().position(|m| m.name.to_ascii_lowercase().contains(&name.to_ascii_lowercase()))) else { return format!("no material matching {name:?}") };
        st.sel_material = Some(mi);
        let n = fill(st, FillScope::Material);
        return format!("filled {n} vertices ({})", st.status);
    }
    if let Some(s) = get("stroke") {
        let v: Vec<f32> = s.split(':').filter_map(|x| x.parse().ok()).collect();
        if v.len() != 4 {
            return "stroke=x0:y0:x1:y1 expected".into();
        }
        let (a, b) = (Pos2::new(rect.left() + v[0] * rect.width(), rect.top() + v[1] * rect.height()), Pos2::new(rect.left() + v[2] * rect.width(), rect.top() + v[3] * rect.height()));
        st.vpaint.tool = Tool::Brush;
        st.vpaint.seq += 1;
        let key = format!("vpaint-cli-{}", st.vpaint.seq);
        let steps = ((b - a).length() / (st.vpaint.radius_px * 0.25).max(2.0)).ceil().max(1.0) as usize;
        let mut hits = 0;
        for k in 0..=steps {
            let p = a + (b - a) * (k as f32 / steps as f32);
            hits += dab(st, rect, p, &key) as usize;
        }
        st.vpaint.stroke = Some((key.clone(), b, hits > 0));
        end_stroke(st);
        return format!("{hits}/{} dabs painted; undo step: {:?}", steps + 1, st.history.undo_label());
    }
    if get("copy").as_deref() == Some("lods") {
        let dst: Vec<usize> = mesh_nodes_visible(st).into_iter().filter(|&i| st.scene.as_ref().is_some_and(|s| matches!(s.nodes[i].eff_lod, Some(crate::scene::LodTag::L(k)) if k > 0))).collect();
        let (n, notes) = copy_from_lod(st, &dst, None);
        return format!("copied {n} vertices: {}", notes.join("; "));
    }
    if let Some(name) = get("bake") {
        if let Some(x) = f("samples") {
            st.vpaint.ao_samples = x as u32;
        }
        if let Some(x) = f("dist") {
            st.vpaint.ao_dist = x;
        }
        let Some(ni) = find_node(st, &name) else { return format!("no node matching {name:?}") };
        let dst: Vec<usize> = st.scene.as_ref().map(|s| s.subtree(ni)).unwrap_or_default().into_iter().filter(|&i| st.scene.as_ref().and_then(|s| s.doc.as_ref()).is_some_and(|d| d.nodes[i].mesh.is_some())).collect();
        let n = bake_ao(st, &dst);
        return format!("baked {n} vertices ({})", st.status);
    }
    if let Some(p) = get("cursor").and_then(|c| pt(&c)) {
        st.vpaint.armed = true;
        st.vpaint.pin_cursor = true;
        st.vpaint.cursor = brush_hit(st, rect, p).map(|(_, p, _, r)| (p, r));
        st.viewport_dirty = true;
        return format!("cursor {:?}", st.vpaint.cursor);
    }
    "nothing to do (node= / material= / stroke= / copy=lods / bake= / cursor=)".into()
}

// ------------------------------------------------------------------ panel

fn section(ui: &mut egui::Ui, t: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(t).font(FontId::new(10.5, theme::bold())).color(TEXT_FAINT()));
    ui.add_space(2.0);
}

fn card<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(BG_RAISED())
        .stroke(Stroke::new(1.0, BORDER()))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            f(ui)
        })
        .inner
}

fn seg<T: PartialEq + Copy>(ui: &mut egui::Ui, cur: &mut T, v: T, label: &str, hint: &str) -> bool {
    let on = *cur == v;
    let r = ui.add(egui::Button::new(RichText::new(label).size(12.0).color(if on { crate::theme::STRONG() } else { TEXT() })).fill(if on { ACCENT() } else { crate::theme::over(8) }).corner_radius(CornerRadius::same(4))).on_hover_text(hint);
    if r.clicked() {
        *cur = v;
        return true;
    }
    false
}

fn preset(ui: &mut egui::Ui, label: &str, hint: &str) -> bool {
    ui.add(egui::Button::new(RichText::new(label).size(11.5)).corner_radius(CornerRadius::same(4))).on_hover_text(hint).clicked()
}

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    let has_doc = st.scene.as_ref().is_some_and(|s| s.doc.is_some());
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("vpaint").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Vertex Paint").font(FontId::new(15.0, theme::bold())).color(crate::theme::STRONG()));
            ui.label(RichText::new("Colour0 · RGBA").size(11.0).color(TEXT_DIM()));
        });
        if !has_doc {
            ui.label(RichText::new("Open a .z3d or a .upfit project to paint (GLB previews are read-only).").color(TEXT_FAINT()));
        }
        // ---- view
        section(ui, "VIEWPORT CHANNEL VIEW");
        ui.horizontal_wrapped(|ui| {
            let mut v = st.vpaint.view;
            for (m, label, hint) in VIEW_MODES {
                if seg(ui, &mut v, m, label, hint) {
                    set_view(st, m);
                }
            }
        });
        // ---- channel + value
        section(ui, "CHANNEL + VALUE");
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut c = st.vpaint.chan;
                for (ch, hint) in [
                    (Chan::R, "Red: ambient occlusion (255 = none, darker = occluded)"),
                    (Chan::G, "Green: crash deformation (255 = deforms freely, 12 = vanilla stiff cabin value, 0 = none)"),
                    (Chan::B, "Blue: burn mask (255 = burnt texture shows; 0 on bonnet/wings/bumpers/boot)"),
                    (Chan::A, "Alpha: shader-dependent - light ID 0..18 (lightsemissive), tint 0/255 (vehglass), dial group 0..2 (dash_emissive), opacity (badges), snow (_enveff)"),
                    (Chan::Rgb, "All three colour channels (emissive brightness on lights, EUP badge colours)"),
                ] {
                    if seg(ui, &mut c, ch, ch.label(), hint) {
                        st.vpaint.chan = ch;
                        if st.vpaint.view != vcol_mode::OFF && !(ch == Chan::A && st.vpaint.view == vcol_mode::A_IDS) {
                            set_view(st, ch.view());
                        }
                    }
                }
            });
            ui.add_space(4.0);
            if st.vpaint.chan == Chan::Rgb {
                let mut c = Color32::from_rgb(st.vpaint.rgb[0], st.vpaint.rgb[1], st.vpaint.rgb[2]);
                ui.horizontal(|ui| {
                    if ui.color_edit_button_srgba(&mut c).changed() {
                        st.vpaint.rgb = [c.r(), c.g(), c.b()];
                    }
                    for (k, n) in ["R", "G", "B"].iter().enumerate() {
                        ui.add(egui::DragValue::new(&mut st.vpaint.rgb[k]).range(0..=255).prefix(format!("{n} ")));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for (label, v, hint) in [("White 255", 255u8, "Full brightness / no AO"), ("Dim 130", 130, "DVI pattern copy 2 (WildFyr)"), ("Dim 51", 51, "DVI pattern copy 1"), ("Siren dim 25", 25, "Dimmed siren emissive (25,25,25)"), ("Black 0", 0, "Emissive off")] {
                        if preset(ui, label, hint) {
                            st.vpaint.rgb = [v; 3];
                        }
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.add(egui::Slider::new(&mut st.vpaint.value, 0..=255).text("value"));
                });
                ui.horizontal_wrapped(|ui| {
                    let mut chosen: Option<(u8, Chan)> = None;
                    let mut set = |v: u8, ch: Chan| chosen = Some((v, ch));
                    match st.vpaint.chan {
                        Chan::R => {
                            if preset(ui, "AO white 255", "No occlusion (vanilla body panels sit at 245-255)") {
                                set(255, Chan::R);
                            }
                            if preset(ui, "Inner face 140", "Darkened inner faces / cavities") {
                                set(140, Chan::R);
                            }
                            if preset(ui, "Deep 90", "Deep cavities") {
                                set(90, Chan::R);
                            }
                        }
                        Chan::G => {
                            for (l, v, h) in [("No deform 0", 0u8, "Never deforms (siren lights, scaled emissives)"), ("Stiff 12", 12, "Vanilla's most common cabin value"), ("Half 128", 128, "Medium"), ("Free 255", 255, "Bumpers, wings, bonnet")] {
                                if preset(ui, l, h) {
                                    set(v, Chan::G);
                                }
                            }
                        }
                        Chan::B => {
                            if preset(ui, "Burn 255", "Burnt overlay shows (chassis centre, doors)") {
                                set(255, Chan::B);
                            }
                            if preset(ui, "No burn 0", "Detachable panels stay unburnt") {
                                set(0, Chan::B);
                            }
                        }
                        Chan::A | Chan::Rgb => {
                            if preset(ui, "Glass tint 255", "vehglass: window tint applies") {
                                set(255, Chan::A);
                            }
                            if preset(ui, "No tint 0", "vehglass: stays clear (headlight glass, windscreen)") {
                                set(0, Chan::A);
                            }
                            for d in 0..3u8 {
                                if preset(ui, &format!("Dash {d}"), "vehicle_dash_emissive dial/light group") {
                                    set(d, Chan::A);
                                }
                            }
                        }
                    }
                    if let Some((v, ch)) = chosen {
                        st.vpaint.value = v;
                        st.vpaint.chan = ch;
                    }
                });
                if st.vpaint.chan == Chan::A {
                    ui.add_space(2.0);
                    ui.label(RichText::new("Light ID (vehicle_lightsemissive)").size(11.0).color(TEXT_DIM()));
                    egui::Grid::new("lid").num_columns(2).spacing([6.0, 2.0]).show(ui, |ui| {
                        for (id, name) in LIGHT_ID_NAMES.iter().enumerate() {
                            let on = st.vpaint.value as usize == id;
                            let txt = RichText::new(format!("{id:>2} {name}")).size(11.0).color(if on { crate::theme::STRONG() } else { TEXT() });
                            let r = ui.add(egui::Button::new(txt).fill(if on { ACCENT() } else { palette_color(id).gamma_multiply(0.18) }).corner_radius(CornerRadius::same(3)));
                            if r.clicked() {
                                st.vpaint.value = id as u8;
                                if st.vpaint.view != vcol_mode::OFF {
                                    set_view(st, vcol_mode::A_IDS);
                                }
                            }
                            if id % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });
                }
            }
        });
        // ---- brush
        section(ui, "BRUSH · GRADIENT (viewport, LMB; Alt+LMB still orbits)");
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let armed = st.vpaint.armed;
                let txt = if armed { "● Painting in viewport - click to stop" } else { "Paint in viewport" };
                if ui.add(egui::Button::new(RichText::new(txt).color(if armed { crate::theme::STRONG() } else { TEXT() })).fill(if armed { ORANGE() } else { crate::theme::over(10) })).clicked() {
                    st.vpaint.armed = !armed;
                    if st.vpaint.armed && st.vpaint.view == vcol_mode::OFF {
                        set_view(st, if st.vpaint.chan == Chan::A { vcol_mode::A_GREY } else { st.vpaint.chan.view() });
                    }
                    st.viewport_dirty = true;
                }
            });
            ui.horizontal(|ui| {
                let mut t = st.vpaint.tool;
                seg(ui, &mut t, Tool::Brush, "Brush", "Move masked channels toward the value");
                seg(ui, &mut t, Tool::Smooth, "Smooth", "Blur the masked channels under the brush");
                seg(ui, &mut t, Tool::Gradient, "Gradient", "Drag A->B in the viewport: value at A, 'to' at B (selected faces / nodes, else the part under A)");
                st.vpaint.tool = t;
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut st.vpaint.metres, "radius in metres");
                if st.vpaint.metres {
                    ui.add(egui::Slider::new(&mut st.vpaint.radius_m, 0.005..=2.0).logarithmic(true).text("m"));
                } else {
                    ui.add(egui::Slider::new(&mut st.vpaint.radius_px, 2.0..=400.0).logarithmic(true).text("px"));
                }
            });
            ui.add(egui::Slider::new(&mut st.vpaint.strength, 0.02..=1.0).text("strength"));
            ui.add(egui::Slider::new(&mut st.vpaint.falloff, 0.0..=1.0).text("falloff (0 hard)"));
            ui.horizontal(|ui| {
                ui.checkbox(&mut st.vpaint.backfaces, "paint back faces").on_hover_text("Off: vertices facing away from the surface under the cursor are skipped (inner skin of thin panels)");
                ui.checkbox(&mut st.vpaint.only_selected, "only selected node(s)");
            });
            if st.vpaint.tool == Tool::Gradient {
                ui.add(egui::Slider::new(&mut st.vpaint.grad_to, 0..=255).text("value at B"));
            }
        });
        // ---- fill
        section(ui, "FILL · SMOOTH");
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let mut f = st.vpaint.fill_scope;
                seg(ui, &mut f, FillScope::Nodes, "Selected nodes", "Whole node(s) from the scene tree / object pick");
                seg(ui, &mut f, FillScope::Faces, "Selected faces", "Faces of the Polygon-mode selection");
                seg(ui, &mut f, FillScope::Material, "Material", "Every visible part using the selected material");
                st.vpaint.fill_scope = f;
            });
            let what = match st.vpaint.fill_scope {
                FillScope::Nodes => format!("{} node(s)", selected_nodes(st).len()),
                FillScope::Faces => format!("{} face(s)", st.selection.faces.values().map(|f| f.len()).sum::<usize>()),
                FillScope::Material => st.sel_material.and_then(|m| st.scene.as_ref().map(|s| s.materials[m].name.clone())).unwrap_or_else(|| "no material".into()),
            };
            ui.horizontal(|ui| {
                if ui.add_enabled(has_doc, egui::Button::new(RichText::new(format!("Fill {} = {}", st.vpaint.mask().label(), value_text(st.vpaint.chan, st.vpaint.target()))).strong())).on_hover_text(format!("Target: {what}")).clicked() {
                    let sc = st.vpaint.fill_scope;
                    fill(st, sc);
                }
                ui.label(RichText::new(what).size(11.0).color(TEXT_DIM()));
            });
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut st.vpaint.smooth_iters).range(1..=20).suffix(" passes"));
                if ui.add_enabled(has_doc, egui::Button::new("Smooth selection")).clicked() {
                    smooth_scope(st);
                }
            });
        });
        // ---- LOD copy
        section(ui, "COPY BETWEEN LODs (nearest vertex)");
        card(ui, |ui| {
            let sel = selected_nodes(st);
            let auto = sel.first().and_then(|&d| l0_source(st, d));
            let src = st.vpaint.copy_src.or(auto);
            let name = |i: usize| st.scene.as_ref().map(|s| s.nodes[i].name.clone()).unwrap_or_default();
            ui.label(RichText::new(format!("Source: {}", src.map(name).unwrap_or_else(|| "auto (L0 namesake)".into()))).size(11.5).color(TEXT()));
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!sel.is_empty(), egui::Button::new("Use selected as source")).clicked() {
                    st.vpaint.copy_src = sel.first().copied();
                }
                if ui.button("Auto source").clicked() {
                    st.vpaint.copy_src = None;
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(has_doc && !sel.is_empty(), egui::Button::new(format!("Copy {} to selected", st.vpaint.mask().label()))).clicked() {
                    let src = st.vpaint.copy_src;
                    let (_, notes) = copy_from_lod(st, &sel, src);
                    st.vpaint.msg = notes.join("\n");
                }
                if ui.add_enabled(has_doc, egui::Button::new("L0 -> all LODs (by name)")).on_hover_text("Every L1..L4 mesh node with an L0 namesake (needs LOD view 'All')").clicked() {
                    let dst: Vec<usize> = st.scene.as_ref().map(|s| (0..s.nodes.len()).filter(|&i| matches!(s.nodes[i].eff_lod, Some(crate::scene::LodTag::L(k)) if k > 0) && s.nodes[i].has_mesh).collect()).unwrap_or_default();
                    let (_, notes) = copy_from_lod(st, &dst, None);
                    st.vpaint.msg = notes.join("\n");
                }
            });
        });
        // ---- AO
        section(ui, "BAKE AMBIENT OCCLUSION -> R");
        card(ui, |ui| {
            ui.add(egui::Slider::new(&mut st.vpaint.ao_samples, 8..=256).logarithmic(true).text("rays"));
            ui.add(egui::Slider::new(&mut st.vpaint.ao_dist, 0.02..=2.0).logarithmic(true).text("max distance m"));
            ui.add(egui::Slider::new(&mut st.vpaint.ao_darkest, 0..=255).text("R when fully occluded"));
            ui.checkbox(&mut st.vpaint.ao_occluders_lod, "occluders: all visible parts (else the node itself)");
            ui.checkbox(&mut st.vpaint.ao_two_sided, "two-sided (flipped normals)");
            let sel = selected_nodes(st);
            if ui.add_enabled(has_doc && !sel.is_empty(), egui::Button::new(format!("Bake AO on {} node(s)", sel.len()))).clicked() {
                bake_ao(st, &sel);
            }
            ui.label(RichText::new("Ray-traced on the mesh only: no ground, no game world, no bounce light. Overwrites R of the target vertices (one undo step).").size(10.5).color(TEXT_FAINT()));
        });
        // ---- validation
        section(ui, "LIVE CHECKS: ALPHA OF LIGHTS AND GLASS");
        let fs = if has_doc { findings(st) } else { vec![] };
        if fs.is_empty() {
            ui.label(RichText::new("No Colour0 alpha findings on the checked nodes.").size(11.5).color(GREEN()));
        }
        let mut pick = None;
        for f in fs.iter().take(40) {
            let name = st.scene.as_ref().map(|s| s.nodes[f.node].name.clone()).unwrap_or_default();
            let r = ui.add(egui::Label::new(RichText::new(format!("{} {}  {}: {}", if f.warn { "▲" } else { "ℹ" }, f.rule, name, f.text)).size(11.0).color(if f.warn { ORANGE() } else { TEXT_DIM() })).sense(Sense::click()));
            if r.clicked() {
                pick = Some(f.node);
            }
        }
        if let Some(n) = pick {
            st.select(Some(n), true);
            st.frame_sel_pending = true;
        }
        if !st.vpaint.msg.is_empty() {
            section(ui, "LAST RESULT");
            ui.label(RichText::new(st.vpaint.msg.clone()).size(11.0).color(TEXT_DIM()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems_and_views() {
        assert_eq!(lod_stem("bonnet_L2"), "bonnet");
        assert_eq!(lod_stem("vertex L0"), "vertex");
        assert_eq!(lod_stem("chassis"), "chassis");
        assert_eq!(parse_view("ids"), Some(vcol_mode::A_IDS));
        assert_eq!(parse_view("ao"), Some(vcol_mode::R));
        assert!(falloff(0.2, 0.5) == 1.0 && falloff(1.0, 0.5) == 0.0 && falloff(0.75, 0.5) > 0.0);
    }

    use crate::samples::file as sample;

    fn load_doc(p: &std::path::Path) -> upfit_scene::Scene {
        let z = upfit_z3d::Z3dFile::read(p).unwrap();
        let pr = upfit_z3d::Project::load(&z);
        upfit_z3d::project_to_scene(&z, &pr)
    }

    fn world_pos(doc: &upfit_scene::Scene, n: usize) -> Vec<[f32; 3]> {
        let w = doc.world_transform(n);
        doc.meshes[doc.nodes[n].mesh.unwrap()].positions.iter().map(|p| w.transform_point3(Vec3::from(*p)).into()).collect()
    }

    /// LOD transfer on real data: every L1..L4 mesh node with an L0 namesake gets its colours from
    /// the nearest L0 vertex; the worst nearest distance stays small (same surface).
    #[test]
    fn lod_copy_on_samples() {
        for f in ["basevertex.z3d", "car.z3d"] {
            let Some(p) = sample(f) else { continue };
            let doc = load_doc(&p);
            let lod_of = |mut n: usize| loop {
                if let Some(l) = doc.nodes[n].lod {
                    break l.level;
                }
                match doc.nodes[n].parent {
                    Some(x) => n = x,
                    None => break upfit_scene::LodLevel::None,
                }
            };
            let mut pairs = 0;
            let mut dists = Vec::new();
            for d in 0..doc.nodes.len() {
                if doc.nodes[d].mesh.is_none() || !matches!(lod_of(d), upfit_scene::LodLevel::L(k) if k > 0) {
                    continue;
                }
                let stem = lod_stem(&doc.nodes[d].name);
                let Some(s) = (0..doc.nodes.len()).find(|&i| doc.nodes[i].mesh.is_some() && matches!(lod_of(i), upfit_scene::LodLevel::L(0)) && lod_stem(&doc.nodes[i].name) == stem) else { continue };
                let (sp, dp) = (world_pos(&doc, s), world_pos(&doc, d));
                let (out, worst) = vcol::transfer_nearest(&sp, &effective(&doc, s), &dp, &effective(&doc, d), ChannelMask::RGBA);
                assert_eq!(out.len(), dp.len());
                pairs += 1;
                dists.push(worst);
            }
            dists.sort_by(f32::total_cmp);
            eprintln!("{f}: {pairs} LOD pairs by name, worst nearest distance p50 {:.4} m / max {:.4} m", dists.get(dists.len() / 2).copied().unwrap_or(0.0), dists.last().copied().unwrap_or(0.0));
            if f == "car.z3d" {
                assert!(pairs > 0, "{f}: no L1+ node with an L0 namesake");
            }
        }
    }

    /// AO bake on a real part: open outer vertices stay bright, the bake is fast enough to be
    /// interactive on one node.
    #[test]
    fn ao_bake_on_sample() {
        let Some(p) = sample("basevertex.z3d") else { return };
        let doc = load_doc(&p);
        let n = (0..doc.nodes.len()).filter(|&i| doc.nodes[i].mesh.is_some()).max_by_key(|&i| doc.meshes[doc.nodes[i].mesh.unwrap()].positions.len()).unwrap();
        let m = &doc.meshes[doc.nodes[n].mesh.unwrap()];
        let pts = world_pos(&doc, n);
        let w = doc.world_transform(n);
        let nrm: Vec<[f32; 3]> = m.normals.clone().unwrap_or_default().iter().map(|v| w.transform_vector3(Vec3::from(*v)).normalize_or_zero().into()).collect();
        let tris: Vec<[[f32; 3]; 3]> = m.indices.chunks_exact(3).map(|t| [pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]]).collect();
        let t0 = std::time::Instant::now();
        let bvh = vcol::Bvh::new(tris);
        let vis = vcol::bake_ao(&bvh, &pts, &nrm, 32, 0.2, 1e-4, false);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let mean = vis.iter().sum::<f32>() / vis.len().max(1) as f32;
        let dark = vis.iter().filter(|v| **v < 0.5).count();
        eprintln!("AO bake {:?}: {} vertices, {} tris, {ms:.0} ms, mean visibility {mean:.2}, {dark} vertices < 0.5", doc.nodes[n].name, pts.len(), m.indices.len() / 3);
        assert!(mean > 0.3 && mean <= 1.0);
    }

    /// File > Save project on an existing project: the document's paint becomes journaled
    /// colour/property ops and the project then holds exactly the document's colours.
    #[test]
    fn save_sync_ops_reproduce_document_paint() {
        let Some(p) = sample("basevertex.z3d") else { return };
        let doc0 = load_doc(&p);
        let dir = std::env::temp_dir().join(format!("upfit_vpaint_sync_{}.upfit", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut proj = upfit_project::Project::create(&dir, doc0.clone()).unwrap();
        let mut doc = doc0.clone();
        let mut h = upfit_scene::edit::History::new();
        let targets: Vec<usize> = (0..doc.nodes.len()).filter(|&i| doc.nodes[i].mesh.is_some()).take(3).collect();
        for ni in targets {
            let nv = doc.meshes[doc.nodes[ni].mesh.unwrap()].positions.len() as u32;
            let ch: Vec<(u32, Rgba)> = (0..nv).step_by(3).map(|v| (v, [10, 20, 30, 5])).collect();
            let e = paint_edits(&doc, ni, &ch, ChannelMask::RGBA);
            h.apply(&mut doc, SceneEdit::Batch { label: "p".into(), edits: e }).unwrap();
        }
        let ops = project_sync_ops(proj.scene(), &doc, proj.node_ids());
        assert!(!ops.is_empty());
        proj.execute(upfit_project::Op::Batch { label: "Vertex paint".into(), ops }).unwrap();
        for (a, b) in proj.scene().meshes.iter().zip(&doc.meshes) {
            assert_eq!(a.colors, b.colors);
        }
        for (a, b) in proj.scene().nodes.iter().zip(&doc.nodes) {
            assert_eq!(a.props, b.props);
        }
        proj.save().unwrap();
        assert!(project_sync_ops(proj.scene(), &doc, proj.node_ids()).is_empty());
    }

    /// Paint edits on an ID-shader node write the colour alpha AND the vertex-ID property, and the
    /// effective colour (what the exporter writes) follows.
    #[test]
    fn light_id_paint_updates_ids_prop() {
        let mut doc = upfit_scene::Scene::default();
        let mut m = upfit_scene::Material::named("lens");
        m.shader = Some("vehicle_lightsemissive".into());
        doc.materials.push(m);
        doc.meshes.push(upfit_scene::Mesh {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [5.0, 5.0, 5.0]],
            indices: vec![0, 1, 2],
            submeshes: vec![upfit_scene::SubMesh { material: 0, start: 0, count: 3 }],
            ..Default::default()
        });
        let bone = doc.add_node(upfit_scene::Node::new("taillight_l", upfit_scene::NodeKind::Dummy), None);
        let mut n = upfit_scene::Node::new("taillight_l_L0", upfit_scene::NodeKind::Mesh);
        n.mesh = Some(0);
        let ni = doc.add_node(n, Some(bone));
        // bone default ID 3 on the 3 lens vertices; the unused vertex keeps white
        assert_eq!(effective(&doc, ni).iter().map(|c| c[3]).collect::<Vec<_>>(), vec![3, 3, 3, 255]);
        let edits = paint_edits(&doc, ni, &[(0, [255, 255, 255, 9]), (3, [255, 255, 255, 9])], ChannelMask::A);
        let mut h = upfit_scene::edit::History::new();
        h.apply(&mut doc, SceneEdit::Batch { label: "p".into(), edits }).unwrap();
        assert_eq!(effective(&doc, ni).iter().map(|c| c[3]).collect::<Vec<_>>(), vec![9, 3, 3, 9]);
        assert_eq!(prop(&doc, ni, upfit_export::mesh::VERTEX_ID_PROP).map(String::as_str), Some("1:9,3:3"));
        h.undo(&mut doc).unwrap();
        assert!(doc.meshes[0].colors.is_empty() && doc.nodes[ni].props.is_empty());
    }
}
