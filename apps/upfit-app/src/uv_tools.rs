//! UV editor tools: toolbar of the UV pane / tab, the Modify panel's
//! SURFACE ▸ MAPPING group (where a ZModeler user looks: Edit UV with Keep old mapping /
//! Generate New and a channel picker), the projection / pack / export dialogs, channel
//! add / remove / copy with confirmation. Every operation is ONE core call per part
//! (`upfit_mesh::uv`) applied as one undo step (several parts = one `SceneEdit::Batch`).
//!
//! The shown material limits every tool: "the whole part" means the faces of that
//! material, and no operation moves a UV of a hidden material's face. "All materials" lifts it.
//! Channel add / remove / copy always act on the whole part (a channel belongs to the mesh).
//!
//! Selected mode (SEL) applies to the ELEMENT tools (pin, unpin, weld, stitch,
//! split, mirror, rotate 90, align, straighten, relax, snap to pixels): ON = they act on the
//! UV selection at once; OFF (ZModeler's start-up state) = the button ARMS the tool and the
//! next click in the UV view applies it to the element under the cursor at the current UV
//! select mode (island mode = the whole island); right-click / Esc disarm. Whole-part tools
//! (projections, unwrap, pack, average scale, fit, reset, seams) act on the selected faces, or
//! on the whole part when nothing is selected, in both states. Gizmo drags follow the same
//! rule: SEL on = a drag anywhere moves the selection, off = a drag moves what is under it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Sense, Vec2};
use glam::Vec3;
use upfit_mesh::uv::{self as core, AlignMode, ChannelInit, PackOptions, ProjectOptions, Projection, StitchMode, UnwrapMethod, UnwrapOptions, UvAxis, UvEdit, UvElement, UvPivot, UvSelection};
use upfit_mesh::MeshError;
use upfit_scene::edit::SceneEdit;

use crate::app::State;
use crate::selection::NodeId;
use crate::theme::{self, ACCENT, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::uv_editor::{self as ed, Bg, SelOp, StretchView, UvTool};
use crate::theme::chip;

#[allow(non_snake_case)]

fn ORANGE() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0xFF, 0x9F, 0x2E))

}
#[allow(non_snake_case)]
fn RED() -> Color32 {
    crate::theme::error_or(Color32::from_rgb(0xFF, 0x8B, 0x8B))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Pin,
    Unpin,
    Weld,
    TargetWeld,
    Stitch,
    Split,
    MirrorU,
    MirrorV,
    Rot90Cw,
    Rot90Ccw,
    AlignU,
    AlignV,
    Straighten,
    Relax,
    SnapPixels,
    AvgScale,
    Pack,
    Fit,
    Reset,
    Project,
    Smart,
    Unwrap,
    MarkSeam,
    ClearSeam,
    SeamsFromIslands,
    ClearAllSeams,
    Export,
}

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Tool::Pin => "Pin",
            Tool::Unpin => "Unpin",
            Tool::Weld => "Weld",
            Tool::TargetWeld => "Target weld",
            Tool::Stitch => "Stitch",
            Tool::Split => "Split",
            Tool::MirrorU => "Mirror U",
            Tool::MirrorV => "Mirror V",
            Tool::Rot90Cw => "Rotate 90° ↻",
            Tool::Rot90Ccw => "Rotate 90° ↺",
            Tool::AlignU => "Align U",
            Tool::AlignV => "Align V",
            Tool::Straighten => "Straighten",
            Tool::Relax => "Relax",
            Tool::SnapPixels => "Snap to pixels",
            Tool::AvgScale => "Average scale",
            Tool::Pack => "Pack islands",
            Tool::Fit => "Fit to 0..1",
            Tool::Reset => "Reset",
            Tool::Project => "Project…",
            Tool::Smart => "Smart project",
            Tool::Unwrap => "Unwrap",
            Tool::MarkSeam => "Mark seam",
            Tool::ClearSeam => "Clear seam",
            Tool::SeamsFromIslands => "Seams from islands",
            Tool::ClearAllSeams => "Clear all seams",
            Tool::Export => "Export layout…",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Tool::Pin => "pin",
            Tool::Unpin => "unpin",
            Tool::Weld => "weld",
            Tool::TargetWeld => "target_weld",
            Tool::Stitch => "stitch",
            Tool::Split => "split",
            Tool::MirrorU => "mirror_u",
            Tool::MirrorV => "mirror_v",
            Tool::Rot90Cw => "rot90_cw",
            Tool::Rot90Ccw => "rot90_ccw",
            Tool::AlignU => "align_u",
            Tool::AlignV => "align_v",
            Tool::Straighten => "straighten",
            Tool::Relax => "relax",
            Tool::SnapPixels => "snap_pixels",
            Tool::AvgScale => "avg_scale",
            Tool::Pack => "pack",
            Tool::Fit => "fit",
            Tool::Reset => "reset",
            Tool::Project => "project",
            Tool::Smart => "smart",
            Tool::Unwrap => "unwrap",
            Tool::MarkSeam => "mark_seam",
            Tool::ClearSeam => "clear_seam",
            Tool::SeamsFromIslands => "seams_from_islands",
            Tool::ClearAllSeams => "clear_all_seams",
            Tool::Export => "export",
        }
    }
    fn tip(self) -> &'static str {
        match self {
            Tool::Pin => "Pin the selected UV vertices (P): unwrap keeps them in place",
            Tool::Unpin => "Unpin the selected UV vertices (Alt+P)",
            Tool::Weld => "Weld: selected UVs of the same 3D vertex closer than the weld distance get their average",
            Tool::TargetWeld => "Target weld: the selection goes onto the UV vertex you click next",
            Tool::Stitch => "Stitch (ZModeler): join islands along the selection's shared 3D edges; the other island moves onto this one",
            Tool::Split => "Split: detach the selected faces from their island (moved a few pixels so they stay apart)",
            Tool::MirrorU => "Mirror the selection along U (left <-> right)",
            Tool::MirrorV => "Mirror the selection along V (top <-> bottom)",
            Tool::Rot90Cw => "Rotate the selection 90° clockwise on screen (exact)",
            Tool::Rot90Ccw => "Rotate the selection 90° counter-clockwise on screen (exact)",
            Tool::AlignU => "Align: every selected UV gets the same U (centre)",
            Tool::AlignV => "Align: every selected UV gets the same V (centre)",
            Tool::Straighten => "Straighten: put the selected UVs on a line through the two farthest apart",
            Tool::Relax => "Relax: smooth the selection's inner UVs toward less stretch (pins and borders stay)",
            Tool::SnapPixels => "Snap the selected UVs to texel corners of the background texture",
            Tool::AvgScale => "Average island scale: the same texel density on every selected island (or all)",
            Tool::Pack => "Pack the selected islands (or all) into 0..1 without overlaps",
            Tool::Fit => "Scale + move the selected islands (or all) into 0..1",
            Tool::Reset => "Reset: every selected face fills the whole 0..1 square (start over)",
            Tool::Project => "Generate New: planar from the active 3D view / axis, box, cylinder or sphere, with options",
            Tool::Smart => "Smart project: group faces by normal angle, project each along its normal, pack",
            Tool::Unwrap => "Unwrap the selected faces (or the part) cutting at marked seams; pins stay",
            Tool::MarkSeam => "Mark the selected edges (3D or UV) as seams for Unwrap (drawn red in both views)",
            Tool::ClearSeam => "Clear the seam mark on the selected edges",
            Tool::SeamsFromIslands => "Mark the current island borders as seams",
            Tool::ClearAllSeams => "Clear every seam mark of the part",
            Tool::Export => "Save the UV layout as a PNG (livery template)",
        }
    }
    /// Element tools: SEL off arms them for a click.
    pub fn element(self) -> bool {
        matches!(self, Tool::Pin | Tool::Unpin | Tool::Weld | Tool::Stitch | Tool::Split | Tool::MirrorU | Tool::MirrorV | Tool::Rot90Cw | Tool::Rot90Ccw | Tool::AlignU | Tool::AlignV | Tool::Straighten | Tool::Relax | Tool::SnapPixels)
    }
    pub const ALL: [Tool; 27] = [
        Tool::Pin,
        Tool::Unpin,
        Tool::Weld,
        Tool::TargetWeld,
        Tool::Stitch,
        Tool::Split,
        Tool::MirrorU,
        Tool::MirrorV,
        Tool::Rot90Cw,
        Tool::Rot90Ccw,
        Tool::AlignU,
        Tool::AlignV,
        Tool::Straighten,
        Tool::Relax,
        Tool::SnapPixels,
        Tool::AvgScale,
        Tool::Pack,
        Tool::Fit,
        Tool::Reset,
        Tool::Project,
        Tool::Smart,
        Tool::Unwrap,
        Tool::MarkSeam,
        Tool::ClearSeam,
        Tool::SeamsFromIslands,
        Tool::ClearAllSeams,
        Tool::Export,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjKind {
    View,
    AxisX,
    AxisY,
    AxisZ,
    Box,
    Cylinder,
    Sphere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelAction {
    Add { copy: bool },
    Remove,
    Copy { to: u8 },
}

pub struct ToolsUi {
    pub armed: Option<Tool>,
    /// core calls that answered "not implemented": reason per tool
    pub stubbed: HashMap<Tool, String>,
    pub last: String,
    pub weld_dist: f32,
    pub stitch_mode: StitchMode,
    pub pack: PackOptions,
    pub unwrap: UnwrapOptions,
    pub proj_open: bool,
    pub proj_kind: ProjKind,
    pub proj_axis: usize,
    pub proj: ProjectOptions,
    pub export_open: bool,
    pub export_size: u32,
    pub export_scope: usize,
    pub export_material: Option<usize>,
    pub export_fill: bool,
    pub export_outline: bool,
    pub export_all_edges: bool,
    pub export_path: String,
    pub export_result: Option<Result<String, String>>,
    pub confirm: Option<ChannelAction>,
    pub copy_to: u8,
    pub keep_old: bool,
    /// numeric entry
    pub num_du: f32,
    pub num_dv: f32,
    pub num_angle: f32,
    pub num_su: f32,
    pub num_sv: f32,
    pub num_u: f32,
    pub num_v: f32,
    pub check_overlaps: bool,
    /// a tool requested from the keyboard (applied by `tick`)
    pending: Option<Tool>,
    pub log: Vec<String>,
}

impl Default for ToolsUi {
    fn default() -> Self {
        ToolsUi {
            armed: None,
            stubbed: HashMap::new(),
            last: String::new(),
            weld_dist: 0.01,
            stitch_mode: StitchMode::MoveIsland,
            pack: PackOptions::default(),
            unwrap: UnwrapOptions::default(),
            proj_open: false,
            proj_kind: ProjKind::View,
            proj_axis: 1,
            proj: ProjectOptions::default(),
            export_open: false,
            export_size: 2048,
            export_scope: 0,
            export_material: None,
            export_fill: true,
            export_outline: true,
            export_all_edges: true,
            export_path: String::new(),
            export_result: None,
            confirm: None,
            copy_to: 1,
            keep_old: true,
            num_du: 0.0,
            num_dv: 0.0,
            num_angle: 90.0,
            num_su: 1.0,
            num_sv: 1.0,
            num_u: 0.5,
            num_v: 0.5,
            check_overlaps: false,
            pending: None,
            log: Vec::new(),
        }
    }
}

// ------------------------------------------------------------------------------ running

fn relabel(e: SceneEdit, label: &str) -> SceneEdit {
    match e {
        SceneEdit::Mesh(mut m) => {
            m.label = label.to_string();
            SceneEdit::Mesh(m)
        }
        SceneEdit::Batch { edits, .. } => SceneEdit::Batch { label: label.to_string(), edits },
        e => e,
    }
}

/// Run `f` for every part of `sels` and apply the results as ONE undo step.
pub fn run_per_node(st: &mut State, label: &str, sels: &BTreeMap<NodeId, UvSelection>, f: impl Fn(&upfit_scene::Scene, usize, u8, &UvSelection) -> Result<UvEdit, MeshError>) -> bool {
    let ch = st.uv.channel;
    let items: Vec<(NodeId, UvSelection)> = sels.iter().map(|(n, s)| (*n, s.clone())).collect();
    run_nodes(st, label, None, items.into_iter().map(|(n, s)| (n, Some(s))).collect(), |d, n, s| f(d, n, ch, s.as_ref().unwrap()))
}

/// Core: apply per-node results as one step; `tool` gets marked stubbed on NotImplemented. Only
/// the shown material's faces change.
fn run_nodes(st: &mut State, label: &str, tool: Option<Tool>, items: Vec<(NodeId, Option<UvSelection>)>, f: impl Fn(&upfit_scene::Scene, usize, &Option<UvSelection>) -> Result<UvEdit, MeshError>) -> bool {
    let masks: HashMap<NodeId, BTreeSet<u32>> = items.iter().filter_map(|(n, _)| ed::material_faces(st, *n).map(|f| (*n, (*f).clone()))).collect();
    run_masked(st, label, tool, items, masks, f)
}

fn run_masked(st: &mut State, label: &str, tool: Option<Tool>, items: Vec<(NodeId, Option<UvSelection>)>, masks: HashMap<NodeId, BTreeSet<u32>>, f: impl Fn(&upfit_scene::Scene, usize, &Option<UvSelection>) -> Result<UvEdit, MeshError>) -> bool {
    let t0 = std::time::Instant::now();
    let Some(d) = ed::doc(st) else { return false };
    let mut edits = Vec::new();
    let mut notes = Vec::new();
    let mut errs = Vec::new();
    let mut split = 0usize;
    for (n, s) in &items {
        match core::with_faces(masks.get(n).cloned(), || f(d, *n, s)) {
            Ok(r) => {
                split += r.split_vertices;
                notes.extend(r.notes.iter().cloned());
                if let Some(dist) = r.distortion {
                    notes.push(format!("{} charts, mean angle distortion {:.3}, flipped {}", dist.charts, dist.mean_angle, dist.flipped));
                }
                if let Some(e) = r.edit {
                    edits.push(e);
                }
            }
            Err(MeshError::NotImplemented(w)) => {
                if let Some(t) = tool {
                    st.uv.tools.stubbed.insert(t, format!("{w} is not available yet"));
                }
                errs.push(format!("{w} is not available yet"));
                break;
            }
            Err(e) => errs.push(format!("{}: {e}", ed::node_name(st, *n))),
        }
    }
    let core_ms = t0.elapsed().as_secs_f64() * 1000.0;
    // sync off: keep the own selection as faces (UV vertex / island ids change with the edit)
    if !st.uv.sync {
        let own = st.uv.own.clone();
        let mut faces = BTreeMap::new();
        for (n, s) in own {
            if let Some(nu) = ed::node_uv(st, n) {
                faces.insert(n, s.convert(&nu.topo, UvElement::Face));
            }
        }
        st.uv.own = faces;
    }
    let ok = !edits.is_empty();
    if ok {
        let e = if edits.len() == 1 { relabel(edits.pop().unwrap(), label) } else { SceneEdit::Batch { label: label.to_string(), edits } };
        st.apply_edit(e, None);
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let msg = if !errs.is_empty() {
        format!("{label}: {}", errs.join("; "))
    } else if ok {
        format!("{label}{}{}", if split > 0 { format!(" ({split} vertices split)") } else { String::new() }, if notes.is_empty() { String::new() } else { format!(" - {}", notes.join("; ")) })
    } else {
        format!("{label}: nothing changed{}", if notes.is_empty() { String::new() } else { format!(" - {}", notes.join("; ")) })
    };
    st.uv.tools.last = format!("{msg} [core {core_ms:.1} ms, total {ms:.1} ms]");
    st.uv.tools.log.push(st.uv.tools.last.clone());
    st.status = msg;
    ok
}

/// Why `tool` cannot run now (None = it can).
pub fn unavailable(st: &mut State, tool: Tool) -> Option<String> {
    if ed::doc(st).is_none() {
        return Some("Open a model or project".into());
    }
    let parts = ed::parts(st);
    if parts.is_empty() {
        return Some("Select a part first (tree or 3D view)".into());
    }
    if tool == Tool::Export {
        return None;
    }
    if let Some(w) = st.uv.tools.stubbed.get(&tool) {
        return Some(w.clone());
    }
    let ch = st.uv.channel;
    let missing = parts.iter().all(|&n| ed::doc(st).and_then(|d| d.nodes[n].mesh.and_then(|m| d.meshes.get(m))).is_none_or(|m| m.uvs.len() <= ch as usize));
    if missing {
        return Some(format!("The part has no UV channel {}: add it in SURFACE ▸ MAPPING first", ch + 1));
    }
    if tool.element() || tool == Tool::TargetWeld {
        if st.selmode.on || tool == Tool::TargetWeld {
            if ed::selection(st).is_empty() {
                return Some(if tool == Tool::TargetWeld { "Select the UVs to weld first".into() } else { "Selected mode is on: select UVs first (or press Space and click an element)".into() });
            }
        }
    }
    if matches!(tool, Tool::MarkSeam | Tool::ClearSeam) {
        let has = !ed::selection(st).is_empty();
        if !has {
            return Some("Select edges (UV or 3D edge level) first".into());
        }
    }
    None
}

/// From the keyboard (P / Alt+P): run or arm like the button.
pub fn request(st: &mut State, tool: Tool) {
    st.uv.tools.pending = Some(tool);
}

/// Per frame (before the canvases): pending keyboard tools.
pub fn tick(st: &mut State) {
    if let Some(t) = st.uv.tools.pending.take() {
        press(st, t);
    }
}

/// A tool button / key was pressed.
pub fn press(st: &mut State, tool: Tool) {
    if let Some(w) = unavailable(st, tool) {
        st.status = format!("{}: {w}", tool.label());
        st.uv.tools.last = st.status.clone();
        return;
    }
    match tool {
        Tool::Project => {
            st.uv.tools.proj_open = true;
            return;
        }
        Tool::Export => {
            open_export(st);
            return;
        }
        Tool::TargetWeld => {
            st.uv.tools.armed = Some(Tool::TargetWeld);
            st.uv.mode = UvElement::Vertex;
            st.status = "Target weld: click the UV vertex to weld onto (right-click cancels)".into();
            return;
        }
        _ => {}
    }
    if tool.element() && !st.selmode.on {
        st.uv.tools.armed = Some(tool);
        st.status = format!("{} ARMED: click the {} under the cursor in the UV view (right-click cancels; Space = Selected mode)", tool.label(), ed::mode_label(st.uv.mode).to_lowercase());
        return;
    }
    let sel = ed::selection_in_mode(st);
    apply(st, tool, sel);
}

/// SEL off: the armed tool applies to the element under `pos`.
pub fn armed_click(st: &mut State, ci: usize, pos: Pos2) {
    let Some(tool) = st.uv.tools.armed else { return };
    let Some((n, kind, id)) = ed::pick(st, ci, pos) else {
        st.status = format!("{}: nothing under the cursor (right-click cancels)", tool.label());
        return;
    };
    if tool == Tool::TargetWeld {
        st.uv.tools.armed = None;
        let Some(nu) = ed::node_uv(st, n) else { return };
        let target = nu.topo.uv[id as usize];
        let sels: BTreeMap<NodeId, UvSelection> = ed::selection(st).into_iter().filter(|(k, _)| *k == n).collect();
        run_per_node(st, "Target weld UVs", &sels, |d, nn, ch, s| core::weld_to(d, nn, ch, s, target));
        return;
    }
    st.uv.tools.armed = None;
    let mut one = BTreeMap::new();
    one.insert(n, UvSelection::new(kind, [id]));
    apply(st, tool, one);
}

fn faces_or_all(st: &mut State) -> Vec<(NodeId, BTreeSet<u32>)> {
    let sel = ed::selection(st);
    let mut out = Vec::new();
    for n in st.uv.parts.clone() {
        let Some(nu) = ed::node_uv(st, n) else {
            // a missing channel: whole part
            let nf = ed::doc(st).and_then(|d| d.nodes[n].mesh.and_then(|m| d.meshes.get(m))).map(|m| m.indices.len() / 3).unwrap_or(0);
            out.push((n, ed::material_faces(st, n).map(|f| (*f).clone()).unwrap_or_else(|| (0..nf as u32).collect())));
            continue;
        };
        let f = match sel.get(&n) {
            Some(s) => s.face_set(&nu.topo),
            None if sel.is_empty() => ed::shown_faces(st, n).map(|f| (*f).clone()).unwrap_or_else(|| (0..nu.topo.face_count() as u32).collect()),
            None => continue,
        };
        if !f.is_empty() {
            out.push((n, f));
        }
    }
    out
}

fn islands_or_all(st: &mut State) -> Vec<(NodeId, Option<BTreeSet<u32>>)> {
    let sel = ed::selection(st);
    let mut out = Vec::new();
    for n in st.uv.parts.clone() {
        let Some(nu) = ed::node_uv(st, n) else { continue };
        match sel.get(&n) {
            Some(s) => out.push((n, Some(s.islands_touched(&nu.topo)))),
            None if sel.is_empty() => {
                let shown = ed::shown_faces(st, n);
                match ed::shown_islands(&nu, shown.as_deref()) {
                    // a part of the selection without the shown material: nothing to do
                    Some(i) if i.is_empty() => {}
                    i => out.push((n, i)),
                }
            }
            None => {}
        }
    }
    out
}

/// Logical edges of the selection (seams).
fn sel_edges(st: &mut State) -> Vec<(NodeId, BTreeSet<u32>)> {
    let sel = ed::selection(st);
    let mut out = Vec::new();
    for (n, s) in sel {
        let Some(nu) = ed::node_uv(st, n) else { continue };
        let e = core::uv_to_3d(&nu.topo, &s, upfit_mesh::ElementKind::Edge).items;
        if !e.is_empty() {
            out.push((n, e));
        }
    }
    out
}

pub fn apply(st: &mut State, tool: Tool, sel: BTreeMap<NodeId, UvSelection>) {
    let ch = st.uv.channel;
    let tu = st.uv.tools.weld_dist;
    let ts = ed::texture_size(st);
    let zoom = st.uv.views[0].zoom.max(1.0);
    let piv = UvPivot::SelectionCenter;
    let label = format!("UV {}", tool.label());
    let items: Vec<(NodeId, Option<UvSelection>)> = sel.iter().map(|(n, s)| (*n, Some(s.clone()))).collect();
    let need_sel = tool.element();
    if need_sel && items.is_empty() {
        st.status = format!("{}: nothing selected", tool.label());
        return;
    }
    macro_rules! per {
        ($f:expr) => {
            run_nodes(st, &label, Some(tool), items.clone(), |d, n, s| $f(d, n, s.as_ref().unwrap()))
        };
    }
    match tool {
        Tool::Pin | Tool::Unpin => {
            let pin = tool == Tool::Pin;
            per!(|d: &upfit_scene::Scene, n: usize, s: &UvSelection| {
                let t = core::UvTopology::build(d, n, ch)?;
                core::set_pins(d, n, ch, &s.verts(&t), pin)
            });
        }
        Tool::Weld => {
            per!(|d, n, s| core::weld(d, n, ch, s, tu, false));
        }
        Tool::Stitch => {
            let m = st.uv.tools.stitch_mode;
            per!(|d, n, s| core::stitch(d, n, ch, s, m));
        }
        Tool::Split => {
            let off = [12.0 / zoom, 12.0 / zoom];
            per!(|d, n, s| core::split(d, n, ch, s, off));
        }
        Tool::MirrorU => {
            per!(|d, n, s| core::mirror(d, n, ch, s, UvAxis::U, piv));
        }
        Tool::MirrorV => {
            per!(|d, n, s| core::mirror(d, n, ch, s, UvAxis::V, piv));
        }
        // V grows downwards on screen: "clockwise on screen" = counter-clockwise in UV numbers
        Tool::Rot90Cw => {
            per!(|d, n, s| core::rotate90(d, n, ch, s, false, piv));
        }
        Tool::Rot90Ccw => {
            per!(|d, n, s| core::rotate90(d, n, ch, s, true, piv));
        }
        Tool::AlignU => {
            per!(|d, n, s| core::align(d, n, ch, s, UvAxis::U, AlignMode::Center));
        }
        Tool::AlignV => {
            per!(|d, n, s| core::align(d, n, ch, s, UvAxis::V, AlignMode::Center));
        }
        Tool::Straighten => {
            per!(|d, n, s| core::straighten(d, n, ch, s));
        }
        Tool::Relax => {
            per!(|d, n, s| core::relax(d, n, ch, s, 20));
        }
        Tool::SnapPixels => {
            per!(|d, n, s| core::snap_to_pixels(d, n, ch, s, ts, core::PixelSnap::Corner));
        }
        Tool::AvgScale | Tool::Pack | Tool::Fit => {
            let isl = islands_or_all(st);
            let mut po = st.uv.tools.pack;
            po.texture_px = ts[0].max(ts[1]);
            let items: Vec<(NodeId, Option<UvSelection>)> = isl.iter().map(|(n, i)| (*n, i.as_ref().map(|i| UvSelection::islands(i.iter().copied())))).collect();
            run_nodes(st, &label, Some(tool), items, |d, n, s| {
                let i = s.as_ref().map(|s| s.items.clone());
                match tool {
                    Tool::Pack => core::pack(d, n, ch, i.as_ref(), &po),
                    Tool::Fit => core::fit_islands(d, n, ch, i.as_ref(), true),
                    _ => core::average_island_scale(d, n, ch, i.as_ref()),
                }
            });
            if tool == Tool::Pack {
                st.uv.tools.check_overlaps = true;
            }
        }
        Tool::Reset | Tool::Smart | Tool::Unwrap => {
            let fs = faces_or_all(st);
            let uo = st.uv.tools.unwrap;
            let mut so = core::SmartOptions::default();
            so.pack.texture_px = ts[0].max(ts[1]);
            let items: Vec<(NodeId, Option<UvSelection>)> = fs.into_iter().map(|(n, f)| (n, Some(UvSelection::faces(f)))).collect();
            run_nodes(st, &label, Some(tool), items, |d, n, s| {
                let f = &s.as_ref().unwrap().items;
                match tool {
                    Tool::Reset => core::reset_faces(d, n, ch, f),
                    Tool::Smart => core::smart_project(d, n, ch, f, &so),
                    _ => core::unwrap(d, n, ch, f, &uo),
                }
            });
        }
        Tool::MarkSeam | Tool::ClearSeam => {
            let mark = tool == Tool::MarkSeam;
            let items: Vec<(NodeId, Option<UvSelection>)> = sel_edges(st).into_iter().map(|(n, e)| (n, Some(UvSelection::new(UvElement::Edge, e)))).collect();
            run_nodes(st, &label, Some(tool), items, |d, n, s| core::mark_seams(d, n, &s.as_ref().unwrap().items, mark));
            st.viewport_dirty = true;
        }
        Tool::SeamsFromIslands | Tool::ClearAllSeams => {
            let items: Vec<(NodeId, Option<UvSelection>)> = st.uv.parts.iter().map(|&n| (n, None)).collect();
            run_nodes(st, &label, Some(tool), items, |d, n, _| if tool == Tool::ClearAllSeams { core::clear_all_seams(d, n) } else { core::seams_from_islands(d, n, ch, true) });
            st.viewport_dirty = true;
        }
        Tool::Project | Tool::Export | Tool::TargetWeld => {}
    }
}

/// Typed transform (Modify panel): Move by (du, dv), Rotate by degrees, Scale, Set U / V.
pub fn numeric(st: &mut State, what: &str) {
    let sel = ed::selection_in_mode(st);
    if sel.is_empty() {
        st.status = "Typed UV transform: select UVs first".into();
        return;
    }
    let t = &st.uv.tools;
    let ch = st.uv.channel;
    let (motion, label) = match what {
        "move" => (Some(core::UvMotion::Translate([t.num_du, t.num_dv])), format!("Move UVs ({:+.4}, {:+.4})", t.num_du, t.num_dv)),
        "rotate" => (Some(core::UvMotion::Rotate(t.num_angle.to_radians())), format!("Rotate UVs {:.1}°", t.num_angle)),
        "scale" => (Some(core::UvMotion::Scale([t.num_su, t.num_sv])), format!("Scale UVs ({:.3}, {:.3})", t.num_su, t.num_sv)),
        _ => (None, format!("Set UVs to ({:.4}, {:.4})", t.num_u, t.num_v)),
    };
    let (u, v) = (t.num_u, t.num_v);
    match motion {
        Some(m) => {
            let tr = core::UvTransform { motion: m, pivot: UvPivot::BoundsCenter };
            run_per_node(st, &label, &sel, |d, n, c, s| core::transform(d, n, c, s, &tr));
        }
        None => {
            let set_u = what != "set_v";
            let set_v = what != "set_u";
            run_per_node(st, &label, &sel, |d, n, c, s| core::set_uv(d, n, c, s, set_u.then_some(u), set_v.then_some(v)));
        }
    }
    let _ = ch;
}

fn apply_projection(st: &mut State) {
    let t = &st.uv.tools;
    let kind = t.proj_kind;
    let axis = [Vec3::X, Vec3::Y, Vec3::Z][t.proj_axis.min(2)];
    let opts = t.proj;
    let ch = st.uv.channel;
    // the active 3D pane's view direction and up, in each part's mesh space
    let cam = {
        let v = &st.views;
        let i = crate::views::visible(st).into_iter().find(|&i| v.panes[i].kind.is_3d() && i == v.active).or_else(|| crate::views::visible(st).into_iter().find(|&i| v.panes[i].kind.is_3d())).unwrap_or(3);
        if v.loaded == i { st.cam } else { v.panes[i].cam }
    };
    let (fwd, up) = (cam.forward(), cam.right_up().1);
    let fs = faces_or_all(st);
    let label = format!("UV project ({})", proj_name(kind));
    let worlds: HashMap<NodeId, glam::Mat4> = fs.iter().filter_map(|(n, _)| st.scene.as_ref().and_then(|s| s.nodes.get(*n)).map(|x| (*n, x.world))).collect();
    let items: Vec<(NodeId, Option<UvSelection>)> = fs.into_iter().map(|(n, f)| (n, Some(UvSelection::faces(f)))).collect();
    run_nodes(st, &label, None, items, |d, n, s| {
        let inv = worlds.get(&n).copied().unwrap_or(glam::Mat4::IDENTITY).inverse();
        let local = |v: Vec3| inv.transform_vector3(v).normalize_or_zero();
        let p = match kind {
            ProjKind::View => Projection::Planar { normal: local(fwd), up: Some(local(up)) },
            ProjKind::AxisX => Projection::Planar { normal: Vec3::X, up: None },
            ProjKind::AxisY => Projection::Planar { normal: Vec3::Y, up: None },
            ProjKind::AxisZ => Projection::Planar { normal: Vec3::Z, up: None },
            ProjKind::Box => Projection::Box,
            ProjKind::Cylinder => Projection::Cylinder { axis, center: None },
            ProjKind::Sphere => Projection::Sphere { axis, center: None },
        };
        core::project(d, n, ch, &s.as_ref().unwrap().items, p, opts)
    });
}

fn proj_name(k: ProjKind) -> &'static str {
    match k {
        ProjKind::View => "planar from the active 3D view",
        ProjKind::AxisX => "planar X",
        ProjKind::AxisY => "planar Y",
        ProjKind::AxisZ => "planar Z",
        ProjKind::Box => "box",
        ProjKind::Cylinder => "cylinder",
        ProjKind::Sphere => "sphere",
    }
}

// ------------------------------------------------------------------------------ channels

/// Channels of the part, with what the shown material reads on each (all materials' uses in
/// the "all materials" view).
pub fn channel_infos(st: &State) -> Vec<core::ChannelInfo> {
    let Some(d) = ed::doc(st) else { return vec![] };
    let mat = st.uv.mat.filter(|_| !st.uv.all_materials);
    // of several parts, the first that has the material
    let has = |n: &&NodeId| mat.is_none_or(|m| core::channels::node_materials(d, **n).is_ok_and(|v| v.contains(&m)));
    let Some(&n) = st.uv.parts.iter().find(has).or(st.uv.parts.first()) else { return vec![] };
    let mut out = core::node_channels(d, n).unwrap_or_default();
    if let Some(m) = mat {
        for c in &mut out {
            c.uses.retain(|u| u.material == m);
            let mut roles: Vec<&str> = Vec::new();
            for u in c.uses.iter().filter(|u| u.role != core::UvRole::Snow) {
                if !roles.contains(&u.role.label()) {
                    roles.push(u.role.label());
                }
            }
            c.label = if roles.is_empty() { format!("UV{}: not used by this material", c.channel) } else { format!("UV{}: {} ({})", c.channel, roles.join(", "), c.uses[0].shader) };
        }
    }
    out
}

/// "Channel 1 (UV0): Diffuse, Specular" (ZModeler numbers channels from 1).
pub fn channel_label(ci: &core::ChannelInfo) -> String {
    let body = ci.label.split_once(": ").map(|x| x.1).unwrap_or(&ci.label);
    let mut s = format!("Channel {} (UV{}): {body}", ci.channel + 1, ci.channel);
    if !ci.present {
        s += " - MISSING";
    }
    s
}

fn short_channel(ci: &core::ChannelInfo) -> String {
    let mut roles: Vec<&str> = Vec::new();
    for u in &ci.uses {
        if u.role != core::UvRole::Snow && !roles.contains(&u.role.label()) {
            roles.push(u.role.label());
        }
    }
    format!("Ch {}: {}{}", ci.channel + 1, if roles.is_empty() { "unused".into() } else { roles.join(" + ").to_lowercase() }, if ci.present { "" } else { " (missing)" })
}

fn findings(st: &State) -> Vec<core::ChannelFinding> {
    let Some(d) = ed::doc(st) else { return vec![] };
    let mut out = Vec::new();
    for &n in &st.uv.parts {
        out.extend(core::channel_requirements(d, n).unwrap_or_default());
    }
    // the shown material's findings (and those about the whole mesh)
    if let Some(m) = st.uv.mat.filter(|_| !st.uv.all_materials) {
        out.retain(|f| f.material.is_none_or(|x| x == m));
    }
    out
}

/// The material picker: previous / list / next / all.
fn material_picker(st: &mut State, ui: &mut egui::Ui, which: usize, p: &str) {
    let mats = st.scene.as_ref().map(|s| crate::uv_mats::part_materials(s, &st.uv.parts)).unwrap_or_default();
    if mats.is_empty() {
        return;
    }
    let all = st.uv.all_materials;
    let at = mats.iter().position(|m| Some(m.material) == st.uv.mat).unwrap_or(0);
    let mut pick: Option<Option<usize>> = None;
    let many = mats.len() > 1;
    if many {
        let r = seg(ui, false, "◀");
        crate::ui_script::probe(&format!("{p}_mat_prev"), r.rect);
        if r.on_hover_text("Previous material of the part").clicked() {
            pick = Some(Some(mats[(at + mats.len() - 1) % mats.len()].material));
        }
    }
    let txt = if all { format!("All {} materials", mats.len()) } else { format!("{} · {} faces", mats[at].name, mats[at].faces) };
    let mut budget = 1usize;
    let cb = egui::ComboBox::from_id_salt(("uv_material", which)).selected_text(RichText::new(txt).size(crate::theme::pt(11.5)).strong().color(crate::theme::STRONG())).width(230.0).height(420.0).truncate().show_ui(ui, |ui| {
        ui.set_min_width(330.0);
        for (k, m) in mats.iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(330.0), 32.0), Sense::click());
            crate::ui_script::probe(&format!("{p}_mat_item_{k}"), rect);
            let on = !all && k == at;
            if on || resp.hovered() {
                ui.painter().rect_filled(rect, crate::theme::rad(3), if on { ACCENT().gamma_multiply(0.45) } else { crate::theme::over(22) });
            }
            let (tex, flat) = st.scene.as_ref().and_then(|s| s.materials.get(m.material)).map(|x| (x.diffuse, x.color)).unwrap_or((None, [0.2; 3]));
            // a paint material is recognised by its livery sheet, not by a white square
            let livery = st.scene.as_ref().and_then(|s| crate::uv_mats::livery(s, m.material)).and_then(|c| c.texture);
            let tex = livery.or(tex);
            let sw = Rect::from_min_size(rect.min + Vec2::new(4.0, 3.0), Vec2::splat(26.0));
            let ctx = ui.ctx().clone();
            let visible = ui.is_rect_visible(rect);
            match tex.filter(|_| visible).and_then(|t| ed::thumb(st, &ctx, t, &mut budget)) {
                Some(id) => {
                    ui.painter().image(id, sw, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    let c = egui::Rgba::from_rgb(flat[0], flat[1], flat[2]);
                    ui.painter().rect_filled(sw, crate::theme::rad(2), Color32::from(c));
                }
            }
            ui.painter().rect_stroke(sw, crate::theme::rad(2), egui::Stroke::new(1.0, if all { ed::material_tint(k) } else { crate::theme::over(70) }), egui::StrokeKind::Outside);
            let tname = tex.and_then(|t| st.scene.as_ref().and_then(|s| s.textures.get(t))).map(|t| if livery.is_some() { format!("{} (livery)", t.name) } else { t.name.clone() }).unwrap_or("no texture".into());
            let clip = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            clip.text(rect.min + Vec2::new(38.0, 2.0), egui::Align2::LEFT_TOP, &m.name, FontId::proportional(crate::theme::pt(12.0)), TEXT());
            clip.text(rect.min + Vec2::new(38.0, 17.0), egui::Align2::LEFT_TOP, format!("{} faces · {} · {tname}", m.faces, m.shader), FontId::proportional(crate::theme::pt(10.5)), TEXT_DIM());
            if resp.clicked() {
                pick = Some(Some(m.material));
            }
        }
        if many {
            ui.separator();
            let r = ui.selectable_label(all, format!("All materials ({}), one colour each", mats.len()));
            crate::ui_script::probe(&format!("{p}_mat_item_all"), r.rect);
            if r.clicked() {
                pick = Some(None);
            }
        }
    });
    crate::ui_script::probe(&format!("{p}_mat_menu"), cb.response.rect);
    cb.response.on_hover_text("Material shown: its faces only, over its own texture. Clicking a face in the 3D view switches to that face's material.");
    if many {
        let r = seg(ui, false, "▶");
        crate::ui_script::probe(&format!("{p}_mat_next"), r.rect);
        if r.on_hover_text("Next material of the part").clicked() {
            pick = Some(Some(mats[(at + 1) % mats.len()].material));
        }
        let r = seg(ui, all, "All");
        crate::ui_script::probe(&format!("{p}_mat_all"), r.rect);
        if r.on_hover_text("All materials at once, one colour each. The background is the texture of one of them only (marked in the list).").clicked() {
            pick = Some(if all { Some(mats[at].material) } else { None });
        }
    }
    if let Some(m) = pick {
        ed::show_material(st, m);
        st.uv.own.clear();
    }
    ui.add_space(4.0);
}

fn run_channel(st: &mut State, a: ChannelAction) {
    let ch = st.uv.channel;
    let items: Vec<(NodeId, Option<UvSelection>)> = st.uv.parts.iter().map(|&n| (n, None)).collect();
    let label = match a {
        ChannelAction::Add { copy } => if copy { format!("Add UV channel (copy of channel {})", ch + 1) } else { "Add UV channel".into() },
        ChannelAction::Remove => format!("Remove UV channel {}", ch + 1),
        ChannelAction::Copy { to } => format!("Copy UV channel {} to {}", ch + 1, to + 1),
    };
    let ok = run_masked(st, &label, None, items, HashMap::new(), |d, n, _| match a {
        ChannelAction::Add { copy } => core::add_channel(d, n, None, if copy { ChannelInit::CopyOf(ch) } else { ChannelInit::Zero }),
        ChannelAction::Remove => core::remove_channel(d, n, ch),
        ChannelAction::Copy { to } => core::copy_channel(d, n, ch, to, None),
    });
    if ok {
        match a {
            ChannelAction::Add { .. } => {
                let n = channel_infos(st).iter().filter(|c| c.present).count();
                ed::set_channel(st, n.saturating_sub(1) as u8);
            }
            ChannelAction::Remove => ed::set_channel(st, st.uv.channel.saturating_sub(1)),
            ChannelAction::Copy { to } => ed::set_channel(st, to),
        }
        st.uv.bg = None;
    }
}

// ------------------------------------------------------------------------------ widgets

fn seg(ui: &mut egui::Ui, on: bool, text: &str) -> egui::Response {
    let font = FontId::new(crate::theme::pt(11.0), theme::bold());
    let col = if on { crate::theme::STRONG() } else { TEXT() };
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, col);
    let size = Vec2::new(galley.size().x + 10.0, 18.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if on {
        ACCENT()
    } else if resp.hovered() {
        crate::theme::over(26)
    } else {
        crate::theme::over(10)
    };
    ui.painter().rect_filled(r, crate::theme::rad(3), fill);
    ui.painter().galley(r.center() - galley.size() * 0.5, galley, col);
    resp
}

fn tool_button(st: &mut State, ui: &mut egui::Ui, tool: Tool, w: f32) {
    let why = unavailable(st, tool);
    let armed = st.uv.tools.armed == Some(tool);
    let txt = RichText::new(tool.label()).size(crate::theme::pt(11.5)).color(if armed { crate::theme::STRONG() } else { TEXT() });
    let mut b = egui::Button::new(txt).min_size(Vec2::new(w, 20.0));
    if armed {
        b = b.fill(crate::theme::ON());
    }
    let r = ui.add_enabled(why.is_none(), b);
    crate::ui_script::probe(&format!("uv_op_{}", tool.key()), r.rect);
    let tip = match &why {
        Some(w) => format!("{}\n\nNot available: {w}", tool.tip()),
        None if tool.element() && !st.selmode.on => format!("{}\n\nSelected mode is off: the button arms the tool, the next click in the UV view applies it to the element under the cursor.", tool.tip()),
        None => tool.tip().to_string(),
    };
    if r.on_hover_text(tip).on_disabled_hover_text(why.clone().unwrap_or_default()).clicked() {
        press(st, tool);
    }
}

/// Top bar of a UV canvas (pane `which` = 0, dock tab = 1). Returns its height.
pub fn toolbar(st: &mut State, ui: &mut egui::Ui, area: Rect, which: usize) -> f32 {
    let _ = ed::parts(st);
    let inner = area.shrink2(Vec2::new(6.0, 4.0));
    let mut cui = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Min)).id_salt(("uv_toolbar", which)));
    cui.set_clip_rect(area);
    let p = if which == 0 { "uv" } else { "uvtab" };
    cui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
        ui.spacing_mut().button_padding = Vec2::new(5.0, 1.0);
        material_picker(st, ui, which, p);
        // channel picker with meaning
        let infos = channel_infos(st);
        let cur = infos.iter().find(|c| c.channel == st.uv.channel).map(short_channel).unwrap_or_else(|| format!("Ch {}", st.uv.channel + 1));
        let mut pick = None;
        let cb = egui::ComboBox::from_id_salt(("uv_channel", which)).selected_text(RichText::new(cur).size(crate::theme::pt(11.5)).strong().color(crate::theme::STRONG())).width(170.0).show_ui(ui, |ui| {
            ui.set_min_width(360.0);
            for c in &infos {
                let r = ui.selectable_label(c.channel == st.uv.channel, RichText::new(channel_label(c)).size(crate::theme::pt(11.5)).color(if c.present { TEXT() } else { ORANGE() }));
                crate::ui_script::probe(&format!("{p}_channel_item_{}", c.channel), r.rect);
                if r.clicked() {
                    pick = Some(c.channel);
                }
            }
        });
        crate::ui_script::probe(&format!("{p}_channel_menu"), cb.response.rect);
        let tip = infos.iter().map(|c| format!("{}\n   {}", channel_label(c), c.uses.iter().map(|u| format!("{} {} ({}){}", u.material_name, u.sampler, u.role.label(), u.texture.as_ref().map(|t| format!(" = {t}")).unwrap_or_default())).collect::<Vec<_>>().join("\n   "))).collect::<Vec<_>>().join("\n");
        cb.response.on_hover_text(format!("UV channel shown and edited (meaning read from the shader of the shown material):\n{tip}"));
        // the other channels stay one click away
        if infos.len() > 1 {
            for c in &infos {
                let r = seg(ui, c.channel == st.uv.channel, &(c.channel + 1).to_string());
                crate::ui_script::probe(&format!("{p}_ch_{}", c.channel), r.rect);
                if r.on_hover_text(channel_label(c)).clicked() {
                    pick = Some(c.channel);
                }
            }
        }
        if let Some(c) = pick {
            ed::set_channel(st, c);
        }
        // missing-channel warning
        let f = findings(st);
        if let Some(w) = f.iter().find(|x| x.rule == "uv/missing" || x.rule == "uv/none") {
            let r = chip(ui, &format!("⚠ UV{} MISSING", w.channel), ORANGE());
            crate::ui_script::probe(&format!("{p}_missing_chip"), r.rect);
            r.on_hover_text(f.iter().map(|x| format!("{}: {}", x.severity, x.message)).collect::<Vec<_>>().join("\n"));
        }
        if let Some((n, _)) = st.mesh_fb.stale.clone() {
            chip(ui, &format!("OUT OF DATE: {n} generated LOD{}", if n == 1 { "" } else { "s" }), ORANGE()).on_hover_text("This UV edit changed L0: its generated LODs no longer match (Modify panel / LODs tab: Re-generate)");
        }
        ui.add_space(4.0);
        let r = seg(ui, st.uv.sync, "Sync");
        crate::ui_script::probe(&format!("{p}_sync"), r.rect);
        if r.on_hover_text("Sync selection with the 3D view (Blender's Sync). ON: the same selection in both views. OFF: the UV view shows only the 3D-selected faces' UVs and has its own selection (sticky: shared location / shared vertex).").clicked() {
            st.uv.sync = !st.uv.sync;
            st.uv.own.clear();
        }
        for (m, k) in [(UvElement::Vertex, "1"), (UvElement::Edge, "2"), (UvElement::Face, "3"), (UvElement::Island, "4")] {
            let r = seg(ui, st.uv.mode == m, &ed::mode_label(m)[..1]);
            crate::ui_script::probe(&format!("{p}_mode_{}", ed::mode_label(m).to_lowercase()), r.rect);
            if r.on_hover_text(format!("{} select mode ({k} over the UV view)", ed::mode_label(m))).clicked() {
                st.uv.mode = m;
            }
        }
        if !st.uv.sync {
            let r = seg(ui, st.uv.sticky == ed::Sticky::Vertex, if st.uv.sticky == ed::Sticky::Vertex { "Sticky: vertex" } else { "Sticky: location" });
            crate::ui_script::probe(&format!("{p}_sticky"), r.rect);
            if r.on_hover_text("Sticky selection (Sync off). Location: a click takes the UVs at that point only; Vertex: every UV of the same 3D vertex (across seams).").clicked() {
                st.uv.sticky = if st.uv.sticky == ed::Sticky::Vertex { ed::Sticky::Location } else { ed::Sticky::Vertex };
            }
        }
        ui.add_space(4.0);
        for (t, k) in [(UvTool::Select, "Q"), (UvTool::Move, "W"), (UvTool::Rotate, "E"), (UvTool::Scale, "R")] {
            let r = seg(ui, st.uv.tool == t, &t.label()[..1]);
            crate::ui_script::probe(&format!("{p}_tool_{}", t.label().to_lowercase()), r.rect);
            if r.on_hover_text(format!("{} ({k}); X / Y = U / V only", t.label())).clicked() {
                st.uv.tool = t;
            }
        }
        // selection shape (rectangle / circle brush / lasso), shared with the 3D views
        ui.add_space(4.0);
        for s in [crate::lasso::Shape::Rect, crate::lasso::Shape::Circle, crate::lasso::Shape::Lasso] {
            let r = seg(ui, st.lasso.shape == s, &s.label()[..1]);
            crate::ui_script::probe(&format!("{p}_shape_{}", s.key()), r.rect);
            if r.on_hover_text(format!("{} select ({}); the same shape is used in the 3D views", s.label(), s.shortcut())).clicked() {
                crate::lasso::set_shape(st, s);
            }
        }
        ui.add_space(4.0);
        // background
        let texs = ed::sheets(st);
        let bg_txt = match st.uv.bg {
            Some(Bg::Texture(t)) => texs.iter().find(|x| x.texture == t && x.channel == st.uv.channel).map(|x| x.label.clone()).or_else(|| st.scene.as_ref().and_then(|s| s.textures.get(t)).map(|x| x.name.clone())).unwrap_or_else(|| "texture".into()),
            Some(Bg::Checker) => "Checker".into(),
            _ => "Plain".into(),
        };
        let mut bg_pick = None;
        let mut sheet_pick = None;
        let mut budget = 1usize;
        let cb = egui::ComboBox::from_id_salt(("uv_bg", which)).selected_text(RichText::new(bg_txt).size(crate::theme::pt(11.0))).width(130.0).show_ui(ui, |ui| {
            ui.set_min_width(300.0);
            for (k, x) in texs.iter().enumerate() {
                let on = x.channel == st.uv.channel && st.uv.bg == Some(Bg::Texture(x.texture));
                let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(300.0), 28.0), Sense::click());
                crate::ui_script::probe(&format!("{p}_bg_item_{k}"), rect);
                if on || r.hovered() {
                    ui.painter().rect_filled(rect, crate::theme::rad(3), if on { ACCENT().gamma_multiply(0.45) } else { crate::theme::over(22) });
                }
                let sw = Rect::from_min_size(rect.min + Vec2::new(4.0, 2.0), Vec2::splat(24.0));
                let ctx = ui.ctx().clone();
                if let Some(id) = ed::thumb(st, &ctx, x.texture, &mut budget) {
                    ui.painter().image(id, sw, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                ui.painter().rect_stroke(sw, crate::theme::rad(2), egui::Stroke::new(1.0, crate::theme::over(70)), egui::StrokeKind::Outside);
                let clip = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                clip.text(Pos2::new(sw.right() + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, &x.label, FontId::proportional(crate::theme::pt(11.5)), TEXT());
                if r.clicked() {
                    sheet_pick = Some(x.clone());
                    ui.close();
                }
            }
            if texs.is_empty() {
                ui.label(RichText::new("This material reads no texture of the project on this channel").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            }
            ui.separator();
            let r = ui.selectable_label(st.uv.bg == Some(Bg::Checker), "Checker");
            crate::ui_script::probe(&format!("{p}_bg_checker"), r.rect);
            if r.clicked() {
                bg_pick = Some(Bg::Checker);
            }
            let r = ui.selectable_label(st.uv.bg == Some(Bg::Plain), "Plain");
            crate::ui_script::probe(&format!("{p}_bg_plain"), r.rect);
            if r.clicked() {
                bg_pick = Some(Bg::Plain);
            }
        });
        crate::ui_script::probe(&format!("{p}_bg_menu"), cb.response.rect);
        cb.response.on_hover_text("Background: the textures the shown material reads, the vehicle's livery sheets, a checker, or plain. Changes the picture behind the UVs only, never the material.");
        if let Some(b) = bg_pick {
            ed::set_background(st, b);
        }
        if let Some(x) = sheet_pick {
            ed::set_sheet(st, &x);
        }
        // a slider does not wrap by itself: it would be cut at the edge of a narrow view
        if ui.available_size_before_wrap().x < ui.spacing().slider_width + 30.0 {
            ui.end_row();
        }
        let r = ui.add(egui::Slider::new(&mut st.uv.bg_bright, 0.1..=1.0).show_value(false).text(RichText::new("☀").size(crate::theme::pt(11.0)))).on_hover_text("Background brightness");
        crate::ui_script::probe(&format!("{p}_bright"), r.rect);
        // overlays menu
        let r = ui.menu_button(RichText::new("Overlays ▾").size(crate::theme::pt(11.5)), |ui| overlays_menu(st, ui, p));
        crate::ui_script::probe(&format!("{p}_overlays_menu"), r.response.rect);
        let r = ui.menu_button(RichText::new("Select ▾").size(crate::theme::pt(11.5)), |ui| {
            for op in SelOp::ALL {
                let r = crate::menu::btn(ui, &format!("uv.{}", op.key()), op.label());
                crate::ui_script::probe(&format!("{p}_sel_{}", op.key()), r.rect);
                if r.clicked() {
                    ed::sel_op(st, op);
                    ui.close();
                }
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("stretch above").size(crate::theme::pt(11.0)));
                ui.add(egui::DragValue::new(&mut st.uv.stretch_limit).speed(0.01).range(0.01..=1.0));
            });
        });
        crate::ui_script::probe(&format!("{p}_select_menu"), r.response.rect);
        let r = ui.menu_button(RichText::new("Tools ▾").size(crate::theme::pt(11.5)), |ui| {
            ui.set_min_width(200.0);
            for t in Tool::ALL {
                let why = unavailable(st, t);
                let r = crate::menu::add(ui, why.is_none(), &format!("uv.{}", t.key()), t.label(), |b| b);
                crate::ui_script::probe(&format!("{p}_menu_{}", t.key()), r.rect);
                if r.on_hover_text(t.tip()).on_disabled_hover_text(why.unwrap_or_default()).clicked() {
                    press(st, t);
                    ui.close();
                }
            }
            // AO bake from the UV editor
            ui.separator();
            crate::bake_ui::tools_menu_item(st, ui, &format!("{p}_menu_bake"));
        });
        crate::ui_script::probe(&format!("{p}_tools_menu"), r.response.rect);
        let r = seg(ui, false, "Frame");
        crate::ui_script::probe(&format!("{p}_frame"), r.rect);
        if r.on_hover_text("Frame all UVs (Home); F = frame selected").clicked() {
            ed::frame_request(st, false);
        }
        let r = seg(ui, false, "0..1");
        crate::ui_script::probe(&format!("{p}_frame01"), r.rect);
        if r.on_hover_text("Frame the texture square (0..1)").clicked() {
            for v in &mut st.uv.views {
                v.fitted = false;
            }
        }
        if let Some(t) = st.uv.tools.armed {
            chip(ui, &format!("{} ARMED", t.label()), ACCENT());
        }
    });
    let h = cui.min_rect().bottom() - area.top() + 4.0;
    ui.painter().line_segment([Pos2::new(area.left(), area.top() + h - 1.0), Pos2::new(area.right(), area.top() + h - 1.0)], egui::Stroke::new(1.0, crate::theme::BORDER()));
    h
}

fn overlays_menu(st: &mut State, ui: &mut egui::Ui, p: &str) {
    ui.set_min_width(220.0);
    let tog = |ui: &mut egui::Ui, v: &mut bool, txt: &str, key: &str| {
        let r = ui.checkbox(v, txt);
        crate::ui_script::probe(&format!("{p}_ov_{key}"), r.rect);
        r.changed()
    };
    let ov = &mut st.uv.ov;
    tog(ui, &mut ov.islands, "Island outlines", "islands");
    tog(ui, &mut ov.seams, "Marked seams (red)", "seams");
    tog(ui, &mut ov.pins, "Pinned vertices", "pins");
    tog(ui, &mut ov.overlap, "Overlapping islands (red)", "overlap");
    tog(ui, &mut ov.flipped, "Flipped faces (purple)", "flipped");
    tog(ui, &mut ov.other_lods, "Other LODs (faint)", "other_lods");
    tog(ui, &mut ov.repeat, "Repeat the texture outside 0..1", "repeat");
    let before = ov.checker_3d;
    tog(ui, &mut ov.checker_3d, "Checker on the model (3D)", "checker_3d");
    let checker_changed = before != st.uv.ov.checker_3d;
    ui.separator();
    ui.label(RichText::new("Stretch").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
    for (s, txt, key) in [(StretchView::Off, "Off", "stretch_off"), (StretchView::Angle, "Angle", "stretch_angle"), (StretchView::Area, "Area", "stretch_area")] {
        let r = ui.radio(st.uv.ov.stretch == s, txt);
        crate::ui_script::probe(&format!("{p}_ov_{key}"), r.rect);
        if r.clicked() {
            st.uv.ov.stretch = s;
        }
    }
    ui.label(RichText::new("blue = even, red = distorted").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
    if checker_changed {
        sync_checker(st);
    }
}

/// Mirror `ov.checker_3d` into the renderer (draws of the parts get the checker texture).
pub fn sync_checker(st: &mut State) {
    let want: Vec<NodeId> = if st.uv.ov.checker_3d { st.uv.parts.clone() } else { vec![] };
    if want == st.uv.checker_applied {
        return;
    }
    st.uv.checker_applied = want.clone();
    let n = st.scene.as_ref().map(|s| s.draws.len()).unwrap_or(0);
    let mut v = vec![false; n];
    if let Some(s) = st.scene.as_ref() {
        for (i, d) in s.draws.iter().enumerate() {
            v[i] = want.contains(&d.node);
        }
    }
    st.renderer.set_checker(&v);
    st.draws_dirty = true;
    st.viewport_dirty = true;
}

// ------------------------------------------------------------------------------ Modify panel

/// SURFACE ▸ MAPPING group of the Modify panel (ZModeler: Surface ▸ Mapping ▸ Edit UV).
pub fn modify_section(st: &mut State, ui: &mut egui::Ui) {
    (|ui: &mut egui::Ui| {
        let panel_w = ui.available_width();
        let _ = ed::parts(st);
        let infos = channel_infos(st);
        ui.horizontal_wrapped(|ui| {
            let r = ui.radio(st.uv.tools.keep_old, RichText::new("Keep old mapping").size(crate::theme::pt(11.5)));
            crate::ui_script::probe("modify_uv_keep_old", r.rect);
            if r.clicked() {
                st.uv.tools.keep_old = true;
            }
            let r = ui.radio(!st.uv.tools.keep_old, RichText::new("Generate New").size(crate::theme::pt(11.5)));
            crate::ui_script::probe("modify_uv_generate", r.rect);
            if r.clicked() {
                st.uv.tools.keep_old = false;
            }
        });
        ui.horizontal(|ui| {
            let cur = infos.iter().find(|c| c.channel == st.uv.channel).map(short_channel).unwrap_or_else(|| format!("Channel {}", st.uv.channel + 1));
            let full = infos.iter().find(|c| c.channel == st.uv.channel).map(channel_label).unwrap_or_default();
            let mut pick = None;
            let cb = egui::ComboBox::from_id_salt("modify_uv_channel").selected_text(RichText::new(cur).size(crate::theme::pt(11.0))).width((panel_w - 80.0).max(120.0)).show_ui(ui, |ui| {
                ui.set_min_width(330.0);
                for c in &infos {
                    let r = ui.selectable_label(c.channel == st.uv.channel, RichText::new(channel_label(c)).size(crate::theme::pt(11.5)).color(if c.present { TEXT() } else { ORANGE() }));
                    crate::ui_script::probe(&format!("modify_uv_channel_{}", c.channel), r.rect);
                    if r.clicked() {
                        pick = Some(c.channel);
                    }
                }
            });
            crate::ui_script::probe("modify_uv_channel", cb.response.rect);
            cb.response.on_hover_text(full);
            if let Some(c) = pick {
                ed::set_channel(st, c);
            }
            let r = ui.add(egui::Button::new(RichText::new("Edit UV").size(crate::theme::pt(11.5)).strong().color(crate::theme::STRONG())).fill(crate::theme::soft(0.7)));
            crate::ui_script::probe("modify_edit_uv", r.rect);
            if r.on_hover_text("Open the UV editor beside the 3D view for the selected part on this channel. Generate New also opens the projection options.").clicked() {
                let node = st.uv.parts.first().copied();
                ed::open_for(st, node, None);
                if !st.uv.tools.keep_old {
                    st.uv.tools.proj_open = true;
                }
            }
        });
        for f in findings(st) {
            ui.add(egui::Label::new(RichText::new(format!("⚠ {}", f.message)).size(crate::theme::pt(10.5)).color(if f.severity == "warn" { ORANGE() } else { TEXT_DIM() })).wrap());
        }
        let w = ((panel_w - 6.0) / 2.0).max(60.0);
        let group = |st: &mut State, ui: &mut egui::Ui, title: &str, tools: &[Tool]| {
            ui.label(RichText::new(title).size(crate::theme::pt(10.0)).color(TEXT_FAINT()));
            // two buttons per row (a wrapped row of min-width buttons clips the third one)
            for pair in tools.chunks(2) {
                ui.horizontal(|ui| {
                    for &t in pair {
                        tool_button(st, ui, t, w);
                    }
                });
            }
        };
        group(st, ui, "GENERATE", &[Tool::Project, Tool::Unwrap, Tool::Smart, Tool::Reset]);
        group(st, ui, "SEAMS", &[Tool::MarkSeam, Tool::ClearSeam, Tool::SeamsFromIslands, Tool::ClearAllSeams]);
        group(st, ui, "ISLANDS", &[Tool::Pack, Tool::AvgScale, Tool::Fit, Tool::Stitch, Tool::Split]);
        group(st, ui, "UVS", &[Tool::Pin, Tool::Unpin, Tool::Weld, Tool::TargetWeld, Tool::MirrorU, Tool::MirrorV, Tool::Rot90Cw, Tool::Rot90Ccw, Tool::AlignU, Tool::AlignV, Tool::Straighten, Tool::Relax, Tool::SnapPixels]);
        // options
        let hdr = egui::CollapsingHeader::new(RichText::new("Options").size(crate::theme::pt(10.5)).color(TEXT_DIM())).id_salt("uv_tool_options").default_open(false).show(ui, |ui| {
            let t = &mut st.uv.tools;
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Pack margin px").size(crate::theme::pt(11.0)));
                ui.add(egui::DragValue::new(&mut t.pack.margin_px).range(0.0..=64.0).speed(0.5));
                ui.checkbox(&mut t.pack.rotate, "rotate");
                ui.checkbox(&mut t.pack.average_scale, "even density");
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Weld distance (UV)").size(crate::theme::pt(11.0)));
                ui.add(egui::DragValue::new(&mut t.weld_dist).range(0.0..=1.0).speed(0.001));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Stitch").size(crate::theme::pt(11.0)));
                ui.radio_value(&mut t.stitch_mode, StitchMode::MoveIsland, "move island");
                ui.radio_value(&mut t.stitch_mode, StitchMode::Average, "average");
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Unwrap").size(crate::theme::pt(11.0)));
                ui.radio_value(&mut t.unwrap.method, UnwrapMethod::Conformal, "conformal");
                ui.radio_value(&mut t.unwrap.method, UnwrapMethod::AngleBased, "angle based");
                ui.checkbox(&mut t.unwrap.continuous, "continuous surface");
                ui.checkbox(&mut t.unwrap.cut_hard_edges, "cut hard edges");
                ui.checkbox(&mut t.unwrap.use_pins, "keep pins");
                let mut pk = t.unwrap.pack.is_some();
                if ui.checkbox(&mut pk, "pack after").changed() {
                    t.unwrap.pack = pk.then(PackOptions::default);
                }
                // a partial unwrap stays inside the old box of its faces (core's
                // UnwrapPlacement::Auto, the default); off = spread / pack it as before
                let mut inplace = t.unwrap.placement != core::UnwrapPlacement::Pack;
                let r = ui.checkbox(&mut inplace, "in place").on_hover_text("Unwrapping only some faces keeps the new island inside the box their old UVs used, so it does not land on the other islands. Off: pack it into 0..1 like a whole-part unwrap.");
                crate::ui_script::probe("uv_opt_unwrap_inplace", r.rect);
                if r.changed() {
                    t.unwrap.placement = if inplace { core::UnwrapPlacement::Auto } else { core::UnwrapPlacement::Pack };
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut st.uv.pixel_snap, "Snap moves to pixels");
                ui.checkbox(&mut st.uv.grid_snap, "grid 1/");
                ui.add(egui::DragValue::new(&mut st.uv.grid_div).range(2..=4096));
            });
        });
        crate::ui_script::probe("uv_options_header", hdr.header_response.rect);
        // typed transform
        let hdr = egui::CollapsingHeader::new(RichText::new("Typed transform").size(crate::theme::pt(10.5)).color(TEXT_DIM())).id_salt("uv_typed").default_open(false).show(ui, |ui| {
            let mut what = None;
            ui.horizontal(|ui| {
                ui.label(RichText::new("ΔU").size(crate::theme::pt(11.0)));
                let r = ui.add(egui::DragValue::new(&mut st.uv.tools.num_du).speed(0.001).max_decimals(5));
                crate::ui_script::probe("uv_num_du", r.rect);
                ui.label(RichText::new("ΔV").size(crate::theme::pt(11.0)));
                let r = ui.add(egui::DragValue::new(&mut st.uv.tools.num_dv).speed(0.001).max_decimals(5));
                crate::ui_script::probe("uv_num_dv", r.rect);
                let r = ui.button("Move");
                crate::ui_script::probe("uv_num_move", r.rect);
                if r.clicked() {
                    what = Some("move");
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Angle °").size(crate::theme::pt(11.0)));
                ui.add(egui::DragValue::new(&mut st.uv.tools.num_angle).speed(1.0));
                let r = ui.button("Rotate");
                crate::ui_script::probe("uv_num_rotate", r.rect);
                if r.clicked() {
                    what = Some("rotate");
                }
                ui.label(RichText::new("Scale").size(crate::theme::pt(11.0)));
                ui.add(egui::DragValue::new(&mut st.uv.tools.num_su).speed(0.01));
                ui.add(egui::DragValue::new(&mut st.uv.tools.num_sv).speed(0.01));
                let r = ui.button("Scale");
                crate::ui_script::probe("uv_num_scale", r.rect);
                if r.clicked() {
                    what = Some("scale");
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Set U").size(crate::theme::pt(11.0)));
                ui.add(egui::DragValue::new(&mut st.uv.tools.num_u).speed(0.001));
                if ui.button("U").clicked() {
                    what = Some("set_u");
                }
                ui.label(RichText::new("V").size(crate::theme::pt(11.0)));
                ui.add(egui::DragValue::new(&mut st.uv.tools.num_v).speed(0.001));
                if ui.button("V").clicked() {
                    what = Some("set_v");
                }
            });
            if let Some(w) = what {
                numeric(st, w);
            }
        });
        crate::ui_script::probe("uv_typed_header", hdr.header_response.rect);
        // channels
        crate::theme::sub(ui, "Channels");
        ui.horizontal_wrapped(|ui| {
            let r = ui.button(RichText::new("Add channel").size(crate::theme::pt(11.5)));
            crate::ui_script::probe("uv_channel_add", r.rect);
            if r.on_hover_text("Append a UV channel (asks: empty or a copy of the current one)").clicked() {
                st.uv.tools.confirm = Some(ChannelAction::Add { copy: true });
            }
            let has = infos.iter().any(|c| c.channel == st.uv.channel && c.present);
            let r = ui.add_enabled(has, egui::Button::new(RichText::new(format!("Remove ch {}", st.uv.channel + 1)).size(crate::theme::pt(11.5))));
            crate::ui_script::probe("uv_channel_remove", r.rect);
            if r.on_hover_text("ZModeler's Remove UV: delete the current channel (asks first)").clicked() {
                st.uv.tools.confirm = Some(ChannelAction::Remove);
            }
            ui.label(RichText::new("copy to").size(crate::theme::pt(11.0)));
            ui.add(egui::DragValue::new(&mut st.uv.tools.copy_to).range(1..=4).custom_formatter(|v, _| format!("ch {}", v as u32 + 1)).custom_parser(|s| s.trim().trim_start_matches("ch").trim().parse::<f64>().ok().map(|v| v - 1.0)));
            let r = ui.add_enabled(has, egui::Button::new(RichText::new("Copy").size(crate::theme::pt(11.5))));
            crate::ui_script::probe("uv_channel_copy", r.rect);
            if r.on_hover_text("Copy the current channel onto another (e.g. dirt follows the paint UVs); asks first").clicked() {
                let to = st.uv.tools.copy_to;
                st.uv.tools.confirm = Some(ChannelAction::Copy { to });
            }
        });
        tool_button(st, ui, Tool::Export, w);
        if !st.uv.tools.last.is_empty() {
            ui.add(egui::Label::new(RichText::new(&st.uv.tools.last).size(crate::theme::pt(10.5)).color(TEXT_DIM())).wrap());
        }
    })(ui);
}

// ------------------------------------------------------------------------------ dialogs

fn open_export(st: &mut State) {
    let parts = st.uv.parts.clone();
    let name = parts.first().map(|&n| ed::node_name(st, n)).unwrap_or_else(|| "part".into());
    let dir = match &st.project_dir {
        Some(d) => d.join("exports").join("uv"),
        None => upfit_export::game::folders().data.join("uv_layouts"),
    };
    st.uv.tools.export_path = dir.join(format!("{}_uv{}.png", sanitize(&name), st.uv.channel)).display().to_string();
    // the template of what is shown: one material unless all are
    let one = st.uv.mat.filter(|_| !st.uv.all_materials);
    st.uv.tools.export_scope = one.is_some() as usize;
    st.uv.tools.export_material = one;
    st.uv.tools.export_result = None;
    st.uv.tools.export_open = true;
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

fn do_export(st: &mut State) {
    let t0 = std::time::Instant::now();
    let t = &st.uv.tools;
    let mut o = core::LayoutOptions { size: [t.export_size, t.export_size], ..Default::default() };
    o.fill = if t.export_fill { Some([76, 141, 255, 60]) } else { None };
    if !t.export_outline {
        o.outline = [0, 0, 0, 0];
    }
    o.all_edges = t.export_all_edges;
    if t.export_scope == 1 {
        o.material = t.export_material;
    }
    let path = std::path::PathBuf::from(t.export_path.trim());
    let parts = st.uv.parts.clone();
    if t.export_scope == 2 {
        let sel = ed::selection(st);
        if let Some((&n, s)) = sel.iter().next() {
            if let Some(nu) = ed::node_uv(st, n) {
                o.faces = Some(s.face_set(&nu.topo));
            }
        }
    }
    let ch = st.uv.channel;
    let nodes: Vec<usize> = if st.uv.tools.export_scope == 2 { ed::selection(st).keys().copied().take(1).collect() } else { parts };
    let r = (|| -> Result<String, String> {
        let d = ed::doc(st).ok_or("no document")?;
        let png = core::layout_png(d, &nodes, ch, &o).map_err(|e| e.to_string())?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(&path, &png).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(format!("{} ({} KB, {}×{} px, {:.0} ms)", path.display(), png.len() / 1024, o.size[0], o.size[1], t0.elapsed().as_secs_f64() * 1000.0))
    })();
    if let Err(e) = &r {
        if e.contains("not implemented") {
            st.uv.tools.stubbed.insert(Tool::Export, e.clone());
        }
    }
    st.status = match &r {
        Ok(p) => format!("UV layout saved: {p}"),
        Err(e) => format!("UV layout export failed: {e}"),
    };
    st.uv.tools.last = st.status.clone();
    st.uv.tools.log.push(st.status.clone());
    st.uv.tools.export_result = Some(r);
}

/// Projection options, export dialog, channel confirmations (call once per frame).
pub fn dialogs(st: &mut State, ctx: &egui::Context) {
    st.uv.shown = st.uv.drawn;
    if st.uv.drawn.iter().any(|x| *x) && !st.uv.frame_wait {
        // every canvas on screen applied the frame request this frame
        st.uv.frame_req = None;
    }
    st.uv.frame_wait = false;
    st.uv.drawn = [false; 2];
    tick(st);
    sync_checker(st);
    if st.uv.tools.proj_open {
        let mut open = true;
        let mut apply = false;
        egui::Window::new("Generate New · projection").id(egui::Id::unique("uv_proj")).collapsible(false).resizable(false).fade_out(false).default_pos(Pos2::new(420.0, 200.0)).open(&mut open).show(ctx, |ui| {
            ui.set_width(300.0);
            let t = &mut st.uv.tools;
            ui.label(RichText::new("Projection").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            let [_, y, z] = crate::axes::letters().map(|l| match l.0 {
                0 => ProjKind::AxisX,
                1 => ProjKind::AxisY,
                _ => ProjKind::AxisZ,
            });
            for (k, txt, key) in [(ProjKind::View, "Planar from the active 3D view", "view"), (ProjKind::AxisX, "Planar along X", "x"), (y, "Planar along Y", "y"), (z, "Planar along Z", "z"), (ProjKind::Box, "Box (cube)", "box"), (ProjKind::Cylinder, "Cylinder", "cylinder"), (ProjKind::Sphere, "Sphere", "sphere")] {
                let r = ui.radio(t.proj_kind == k, txt);
                crate::ui_script::probe(&format!("uv_proj_{key}"), r.rect);
                if r.clicked() {
                    t.proj_kind = k;
                }
            }
            if matches!(t.proj_kind, ProjKind::Cylinder | ProjKind::Sphere) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("axis").size(crate::theme::pt(11.0)));
                    for (i, a) in crate::axes::letters() {
                        let r = ui.radio(t.proj_axis == i, a);
                        crate::ui_script::probe(&format!("uv_proj_axis_{}", a.to_ascii_lowercase()), r.rect);
                        if r.clicked() {
                            t.proj_axis = i;
                        }
                    }
                });
            }
            ui.separator();
            let r = ui.checkbox(&mut t.proj.fit, "Fit into 0..1");
            crate::ui_script::probe("uv_proj_fit", r.rect);
            ui.add_enabled(t.proj.fit, egui::Checkbox::new(&mut t.proj.keep_aspect, "keep aspect"));
            ui.add_enabled_ui(!t.proj.fit, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("UV per metre").size(crate::theme::pt(11.0)));
                    ui.add(egui::DragValue::new(&mut t.proj.scale).speed(0.01).range(0.001..=100.0));
                });
            });
            let r = ui.checkbox(&mut t.proj.continuous, "Continuous mesh surface (ZModeler)");
            crate::ui_script::probe("uv_proj_continuous", r.rect);
            r.on_hover_text("ON: the selection is projected as one surface. OFF: existing UV splits inside the selection stay cuts.");
            ui.label(RichText::new("Applies to the selected faces (or the whole part when none are selected), channel shown in the UV view.").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            ui.horizontal(|ui| {
                let r = ui.add(egui::Button::new(RichText::new("Apply").strong().color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
                crate::ui_script::probe("uv_proj_apply", r.rect);
                if r.clicked() {
                    apply = true;
                }
                let r = ui.button("Close");
                crate::ui_script::probe("uv_proj_close", r.rect);
                if r.clicked() {
                    st.uv.tools.proj_open = false;
                }
            });
        });
        if apply {
            apply_projection(st);
        }
        if !open {
            st.uv.tools.proj_open = false;
        }
    }
    if st.uv.tools.export_open {
        let mut open = true;
        let mut go = false;
        let mats: Vec<(usize, String)> = {
            let mut v = Vec::new();
            if let Some(d) = ed::doc(st) {
                for &n in &st.uv.parts {
                    if let Ok(ms) = upfit_mesh::uv::channels::node_materials(d, n) {
                        for m in ms {
                            if !v.iter().any(|x: &(usize, String)| x.0 == m) {
                                v.push((m, d.materials.get(m).map(|x| x.name.clone()).unwrap_or_default()));
                            }
                        }
                    }
                }
            }
            v
        };
        egui::Window::new("Export UV layout").id(egui::Id::unique("uv_export")).collapsible(false).resizable(false).fade_out(false).default_pos(Pos2::new(460.0, 220.0)).open(&mut open).show(ctx, |ui| {
            ui.set_width(380.0);
            let t = &mut st.uv.tools;
            ui.label(RichText::new("The livery template: the UVs of the channel shown, as a PNG to paint on (V = 0 at the top, like the game's textures).").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            ui.horizontal(|ui| {
                ui.label(RichText::new("Size").size(crate::theme::pt(11.5)));
                for s in [512u32, 1024, 2048, 4096] {
                    let r = ui.radio(t.export_size == s, format!("{s}"));
                    crate::ui_script::probe(&format!("uv_export_size_{s}"), r.rect);
                    if r.clicked() {
                        t.export_size = s;
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Scope").size(crate::theme::pt(11.5)));
                for (k, txt) in ["Whole part", "One material", "Selected faces"].iter().enumerate() {
                    let r = ui.radio(t.export_scope == k, *txt);
                    crate::ui_script::probe(&format!("uv_export_scope_{k}"), r.rect);
                    if r.clicked() {
                        t.export_scope = k;
                    }
                }
            });
            if t.export_scope == 1 {
                let cur = t.export_material.and_then(|m| mats.iter().find(|x| x.0 == m)).map(|x| x.1.clone()).unwrap_or_else(|| "pick a material".into());
                egui::ComboBox::from_id_salt("uv_export_mat").selected_text(cur).show_ui(ui, |ui| {
                    for (m, name) in &mats {
                        if ui.selectable_label(t.export_material == Some(*m), name).clicked() {
                            t.export_material = Some(*m);
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                let r = ui.checkbox(&mut t.export_outline, "Outlines");
                crate::ui_script::probe("uv_export_outline", r.rect);
                let r = ui.checkbox(&mut t.export_fill, "Filled");
                crate::ui_script::probe("uv_export_fill", r.rect);
                ui.checkbox(&mut t.export_all_edges, "every edge (off = island borders only)");
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("File").size(crate::theme::pt(11.5)));
                ui.add(egui::TextEdit::singleline(&mut t.export_path).desired_width(310.0).font(egui::TextStyle::Small));
            });
            ui.horizontal(|ui| {
                let r = ui.add(egui::Button::new(RichText::new("Export PNG").strong().color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
                crate::ui_script::probe("uv_export_go", r.rect);
                if r.clicked() {
                    go = true;
                }
                let r = ui.button("Close");
                crate::ui_script::probe("uv_export_close", r.rect);
                if r.clicked() {
                    t.export_open = false;
                }
            });
            match &t.export_result {
                Some(Ok(p)) => {
                    ui.add(egui::Label::new(RichText::new(format!("Saved: {p}")).size(crate::theme::pt(11.0)).color(crate::theme::fit(Color32::from_rgb(0x6F, 0xD0, 0x8C)))).wrap());
                    if ui.button("Open folder").clicked() {
                        if let Some(dir) = std::path::Path::new(t.export_path.trim()).parent() {
                            let _ = crate::shell::file_manager().arg(dir).spawn();
                        }
                    }
                }
                Some(Err(e)) => {
                    ui.add(egui::Label::new(RichText::new(format!("Failed: {e}")).size(crate::theme::pt(11.0)).color(RED())).wrap());
                }
                None => {}
            }
        });
        if go {
            do_export(st);
        }
        if !open {
            st.uv.tools.export_open = false;
        }
    }
    if let Some(a) = st.uv.tools.confirm {
        let ch = st.uv.channel;
        let mut answer: Option<Option<ChannelAction>> = None;
        let modal = egui::Modal::new(egui::Id::unique("uv_channel_confirm")).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
            ui.set_width(380.0);
            let (title, body) = match a {
                ChannelAction::Add { .. } => ("Add a UV channel".to_string(), format!("A new channel is appended to {}. Fill it with:", st.uv.parts.iter().map(|&n| ed::node_name(st, n)).collect::<Vec<_>>().join(", "))),
                ChannelAction::Remove => (format!("Remove UV channel {}?", ch + 1), crate::keys::words("Every UV of this channel is deleted from the part (later channels move down). Undo (Ctrl+Z) brings it back.")),
                ChannelAction::Copy { to } => (format!("Copy channel {} onto channel {}?", ch + 1, to + 1), crate::keys::words(format!("Channel {} is overwritten (added when missing). Undo (Ctrl+Z) brings it back.", to + 1))),
            };
            ui.label(RichText::new(title).strong().size(crate::theme::pt(13.0)));
            ui.add(egui::Label::new(RichText::new(body).size(crate::theme::pt(11.5))).wrap());
            ui.horizontal(|ui| {
                if let ChannelAction::Add { .. } = a {
                    let r = ui.button(format!("Copy of channel {}", ch + 1));
                    crate::ui_script::probe("uv_confirm_copy", r.rect);
                    if r.clicked() {
                        answer = Some(Some(ChannelAction::Add { copy: true }));
                    }
                    let r = ui.button("Empty (0, 0)");
                    crate::ui_script::probe("uv_confirm_empty", r.rect);
                    if r.clicked() {
                        answer = Some(Some(ChannelAction::Add { copy: false }));
                    }
                } else {
                    let r = ui.add(egui::Button::new(RichText::new("Yes").strong().color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
                    crate::ui_script::probe("uv_confirm_yes", r.rect);
                    if r.clicked() {
                        answer = Some(Some(a));
                    }
                }
                let r = ui.button("Cancel");
                crate::ui_script::probe("uv_confirm_cancel", r.rect);
                if r.clicked() {
                    answer = Some(None);
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(None);
        }
        if let Some(x) = answer {
            st.uv.tools.confirm = None;
            if let Some(a) = x {
                run_channel(st, a);
            }
        }
    }
    let _ = (Rect::NOTHING, FontId::default());
}
