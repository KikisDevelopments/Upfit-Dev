//! File > Compare with another file. What is different between the open model and a second
//! file, as a list one can click through. The core's bit-exact `upfit_project::compare::diff_scenes`
//! (until now only used by tests) gives the last word on "identical"; it pairs nodes by their
//! number, so one added part would make everything after it differ. The list here pairs by name.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, FontId, RichText, Vec2};
use upfit_scene::{Mesh, Scene};

use crate::app::State;
use crate::theme::{ORANGE, STRONG, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::ui_script::probe;

/// Shown per group; the count in the heading is the full one.
const MAX_ROWS: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    OnlyHere,
    OnlyThere,
    Moved,
    Shape,
    Details,
    Materials,
    Textures,
    Settings,
}

impl Group {
    fn title(self) -> &'static str {
        match self {
            Group::OnlyHere => "Parts only in this model",
            Group::OnlyThere => "Parts only in the other file",
            Group::Moved => "Parts moved, turned or under another parent",
            Group::Shape => "Parts with another shape",
            Group::Details => "Parts with other settings",
            Group::Materials => "Materials",
            Group::Textures => "Textures",
            Group::Settings => "Vehicle settings (sirens, meta files, ...)",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub group: Group,
    pub text: String,
    /// node of the open model to go to
    pub node: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub rows: Vec<Row>,
    /// bit for bit the same (without the textures' pixels)
    pub identical: bool,
    pub same_parts: usize,
}

/// Name path of every node, with a running number for repeats.
fn paths(s: &Scene) -> Vec<String> {
    let mut full: Vec<Option<String>> = vec![None; s.nodes.len()];
    for i in 0..s.nodes.len() {
        // walk up to a known ancestor, then back down
        let mut chain = vec![];
        let mut at = Some(i);
        while let Some(k) = at.filter(|&k| full[k].is_none() && chain.len() <= s.nodes.len()) {
            chain.push(k);
            at = s.nodes[k].parent;
        }
        for k in chain.into_iter().rev() {
            let up = s.nodes[k].parent.and_then(|p| full[p].clone()).unwrap_or_default();
            full[k] = Some(format!("{up}/{}", s.nodes[k].name));
        }
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    full.into_iter()
        .map(|p| {
            let p = p.unwrap_or_default();
            let n = seen.entry(p.clone()).or_default();
            *n += 1;
            if *n == 1 { p } else { format!("{p}#{n}") }
        })
        .collect()
}

/// Largest distance of a point, when both meshes have the same points.
fn moved_points(a: &Mesh, b: &Mesh) -> Option<f32> {
    (a.positions.len() == b.positions.len()).then(|| a.positions.iter().zip(&b.positions).map(|(p, q)| (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f32>().sqrt()).fold(0.0, f32::max))
}

fn n(v: usize) -> String {
    crate::app::fmt_n(v as u64)
}

fn mesh_text(a: Option<&Mesh>, b: Option<&Mesh>) -> Option<String> {
    let (a, b) = match (a, b) {
        (None, None) => return None,
        (Some(a), None) => return Some(format!("{} triangles here, no shape there", n(a.triangle_count()))),
        (None, Some(b)) => return Some(format!("no shape here, {} triangles there", n(b.triangle_count()))),
        (Some(a), Some(b)) => (a, b),
    };
    if a.triangle_count() != b.triangle_count() {
        return Some(format!("{} triangles here, {} there", n(a.triangle_count()), n(b.triangle_count())));
    }
    match moved_points(a, b) {
        None => return Some(format!("{} points here, {} there", n(a.positions.len()), n(b.positions.len()))),
        Some(d) if d > 0.000_05 => return Some(format!("points moved, up to {:.1} mm", d * 1000.0)),
        _ => {}
    }
    let mut what = vec![];
    if a.indices != b.indices {
        what.push("faces");
    }
    if a.normals != b.normals {
        what.push("shading (normals)");
    }
    if a.uvs != b.uvs {
        what.push("texture mapping (UV)");
    }
    if a.colors != b.colors {
        what.push("vertex colours");
    }
    (!what.is_empty()).then(|| format!("same points, other {}", what.join(", ")))
}

fn props_text(a: &[(String, String)], b: &[(String, String)]) -> Option<String> {
    let map = |v: &[(String, String)]| v.iter().cloned().collect::<BTreeMap<_, _>>();
    let (a, b) = (map(a), map(b));
    let mut keys: Vec<&String> = a.keys().chain(b.keys()).filter(|k| a.get(*k) != b.get(*k)).collect();
    keys.sort();
    keys.dedup();
    let short = |v: Option<&String>| match v {
        None => "nothing".to_string(),
        Some(v) if v.chars().count() > 40 => format!("{}…", v.chars().take(40).collect::<String>()),
        Some(v) => v.clone(),
    };
    (!keys.is_empty()).then(|| keys.iter().map(|k| format!("{k}: {} here, {} there", short(a.get(*k)), short(b.get(*k)))).collect::<Vec<_>>().join("; "))
}

/// Differences of `a` (the open model) and `b`.
pub fn compare(a: &Scene, b: &Scene) -> Report {
    let (pa, pb) = (paths(a), paths(b));
    let ib: BTreeMap<&str, usize> = pb.iter().enumerate().map(|(i, p)| (p.as_str(), i)).collect();
    let mut pair: Vec<Option<usize>> = pa.iter().map(|p| ib.get(p.as_str()).copied()).collect();
    let mut free_b: Vec<bool> = vec![true; b.nodes.len()];
    pair.iter().flatten().for_each(|&j| free_b[j] = false);
    // what is left pairs by a name both sides have exactly once: the part sits under another parent
    let once = |s: &Scene, free: &dyn Fn(usize) -> bool| {
        let mut m: BTreeMap<String, Option<usize>> = BTreeMap::new();
        for i in (0..s.nodes.len()).filter(|&i| free(i)) {
            m.entry(s.nodes[i].name.clone()).and_modify(|e| *e = None).or_insert(Some(i));
        }
        m
    };
    let (oa, ob) = (once(a, &|i| pair[i].is_none()), once(b, &|j| free_b[j]));
    for (name, i) in &oa {
        if let (Some(i), Some(Some(j))) = (i, ob.get(name)) {
            pair[*i] = Some(*j);
            free_b[*j] = false;
        }
    }
    let mut rows = vec![];
    let mut same = 0;
    let parent = |s: &Scene, i: usize| s.nodes[i].parent.map(|p| s.nodes[p].name.clone()).unwrap_or_else(|| "the top level".into());
    let tris = |s: &Scene, i: usize| s.nodes[i].mesh.and_then(|m| s.meshes.get(m)).map(|m| format!(" ({} triangles)", n(m.triangle_count()))).unwrap_or_default();
    for (i, p) in pair.iter().enumerate() {
        let na = &a.nodes[i];
        let Some(j) = *p else {
            rows.push(Row { group: Group::OnlyHere, text: format!("{}{}, under {}", na.name, tris(a, i), parent(a, i)), node: Some(i) });
            continue;
        };
        let nb = &b.nodes[j];
        let before = rows.len();
        let (qa, qb) = (parent(a, i), parent(b, j));
        if qa != qb {
            rows.push(Row { group: Group::Moved, text: format!("{}: under {qa} here, under {qb} there", na.name), node: Some(i) });
        }
        let (ta, tb) = (na.local.to_scale_rotation_translation(), nb.local.to_scale_rotation_translation());
        let d = ta.2 - tb.2;
        // from the difference, not acos of the dot product: that one reads 0.03° between equal turns
        let q = |s: f32| (glam::Vec4::from(ta.1) - glam::Vec4::from(tb.1) * s).length();
        let turn = (4.0 * (q(1.0).min(q(-1.0)) / 2.0).min(1.0).asin()).to_degrees();
        if d.length() > 0.000_05 {
            let d = crate::axes::show(d);
            rows.push(Row { group: Group::Moved, text: format!("{}: {:.1} mm apart (X {:.1}, Y {:.1}, Z {:.1})", na.name, d.length() * 1000.0, d.x * 1000.0, d.y * 1000.0, d.z * 1000.0), node: Some(i) });
        }
        if turn > 0.02 {
            rows.push(Row { group: Group::Moved, text: format!("{}: turned by {turn:.1}°", na.name), node: Some(i) });
        }
        if (ta.0 - tb.0).length() > 1e-4 {
            rows.push(Row { group: Group::Moved, text: format!("{}: other scale", na.name), node: Some(i) });
        }
        let (ma, mb) = (na.mesh.and_then(|m| a.meshes.get(m)), nb.mesh.and_then(|m| b.meshes.get(m)));
        if let Some(t) = mesh_text(ma, mb) {
            rows.push(Row { group: Group::Shape, text: format!("{}: {t}", na.name), node: Some(i) });
        }
        let mats = |s: &Scene, m: Option<&Mesh>| {
            let mut v: Vec<String> = m.map(|m| m.submeshes.iter().filter(|x| x.count > 0).filter_map(|x| s.materials.get(x.material)).map(|m| m.name.clone()).collect()).unwrap_or_default();
            v.sort();
            v.dedup();
            v
        };
        let (va, vb) = (mats(a, ma), mats(b, mb));
        if va != vb {
            rows.push(Row { group: Group::Details, text: format!("{}: materials {} here, {} there", na.name, va.join(", "), vb.join(", ")), node: Some(i) });
        }
        if let Some(t) = props_text(&na.props, &nb.props) {
            rows.push(Row { group: Group::Details, text: format!("{}: {t}", na.name), node: Some(i) });
        }
        same += (rows.len() == before) as usize;
    }
    for j in (0..b.nodes.len()).filter(|&j| free_b[j]) {
        rows.push(Row { group: Group::OnlyThere, text: format!("{}{}, under {}", b.nodes[j].name, tris(b, j), parent(b, j)), node: None });
    }
    // materials and textures by name
    let mut row = |group, text| rows.push(Row { group, text, node: None });
    for m in &a.materials {
        match b.materials.iter().find(|x| x.name == m.name) {
            None => row(Group::Materials, format!("{}: only in this model", m.name)),
            Some(x) => {
                let mut what = vec![];
                if m.shader != x.shader {
                    what.push(format!("shader {} here, {} there", m.shader.as_deref().unwrap_or("none"), x.shader.as_deref().unwrap_or("none")));
                }
                let t = |m: &upfit_scene::Material| m.textures.iter().map(|t| (format!("{:?}", t.slot), t.name.to_lowercase())).collect::<Vec<_>>();
                if t(m) != t(x) {
                    what.push("other textures".into());
                }
                if m.params != x.params || m.shader_params != x.shader_params || m.preset != x.preset {
                    what.push("other shader values".into());
                }
                if !what.is_empty() {
                    row(Group::Materials, format!("{}: {}", m.name, what.join(", ")));
                }
            }
        }
    }
    for x in b.materials.iter().filter(|x| !a.materials.iter().any(|m| m.name == x.name)) {
        row(Group::Materials, format!("{}: only in the other file", x.name));
    }
    let size = |t: &upfit_scene::Texture| format!("{} x {} {}", t.width, t.height, t.format);
    for t in &a.textures {
        match b.textures.iter().find(|x| x.name.eq_ignore_ascii_case(&t.name)) {
            None => row(Group::Textures, format!("{}: only in this model", t.name)),
            Some(x) if size(t) != size(x) => row(Group::Textures, format!("{}: {} here, {} there", t.name, size(t), size(x))),
            _ => {}
        }
    }
    for x in b.textures.iter().filter(|x| !a.textures.iter().any(|t| t.name.eq_ignore_ascii_case(&x.name))) {
        row(Group::Textures, format!("{}: only in the other file", x.name));
    }
    let mut keys: Vec<&String> = a.props.iter().chain(&b.props).map(|p| &p.0).collect();
    keys.sort();
    keys.dedup();
    for k in keys {
        match (a.prop(k), b.prop(k)) {
            (Some(x), Some(y)) if x == y => {}
            (Some(_), Some(_)) => row(Group::Settings, format!("{}: different", prop_name(k))),
            (Some(_), None) => row(Group::Settings, format!("{}: only in this model", prop_name(k))),
            _ => row(Group::Settings, format!("{}: only in the other file", prop_name(k))),
        }
    }
    rows.sort_by_key(|r| r.group);
    Report { identical: rows.is_empty() && upfit_project::compare::diff_scenes(a, b).is_empty(), rows, same_parts: same }
}

fn prop_name(k: &str) -> String {
    match k {
        "upfit.carcols.sirens" => "Siren setting".into(),
        "upfit.carcols.lights" => "Light setting".into(),
        "upfit.siren_limit" => "Siren limit".into(),
        "upfit.meta.vehicles" => "vehicles.meta".into(),
        "upfit.meta.carvariations" => "carvariations.meta".into(),
        "upfit.meta.handling" => "handling.meta".into(),
        k => k.to_string(),
    }
}

/// Read a file for comparing. Nothing is written; an author lock is honoured by the importer.
fn read(p: &Path) -> Result<Scene, String> {
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let s = match ext.as_str() {
        "z3d" => {
            let bytes = std::fs::read(p).map_err(|e| e.to_string())?;
            let z = upfit_z3d::Z3dFile::from_bytes(&bytes, &p.to_string_lossy()).map_err(|e| e.to_string())?;
            upfit_z3d::project_to_scene(&z, &upfit_z3d::Project::load(&z))
        }
        "upfit" => upfit_project::Project::open_with(p, Default::default()).map_err(|e| e.to_string())?.0.scene().clone_without_textures(),
        "yft" => {
            // with the high-detail file and the textures beside it, as File > Open does
            let dir = p.parent().unwrap_or(Path::new("."));
            let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let mut files = vec![p.to_path_buf()];
            files.extend([format!("{stem}_hi.yft"), format!("{stem}.ytd"), format!("{stem}+hi.ytd")].into_iter().map(|f| dir.join(f)).filter(|f| f.exists()));
            upfit_import::import_to_scene(&files, &Default::default()).map_err(|e| e.to_string())?.0
        }
        "obj" | "fbx" | "glb" | "gltf" => {
            let o = upfit_import::dialog::file_options(p).unwrap_or_default();
            upfit_import::import_to_scene(&[p.to_path_buf()], &o).map_err(|e| e.to_string())?.0
        }
        _ => return Err(format!("Upfit cannot read .{ext} files here (.z3d, .upfit, .yft, .fbx, .obj, .glb)")),
    };
    Ok(s)
}

#[derive(Default)]
pub struct CompareUi {
    pub open: bool,
    path: String,
    rx: Option<Receiver<Result<Report, String>>>,
    pub report: Option<Result<Report, String>>,
    /// document revision the report was made for
    revision: u64,
}

pub fn open(st: &mut State) {
    st.compare.open = true;
}

fn start(st: &mut State) {
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let a = d.clone_without_textures();
    let p = PathBuf::from(st.compare.path.trim().trim_matches('"'));
    let (tx, rx) = mpsc::channel();
    st.compare.rx = Some(rx);
    st.compare.report = None;
    st.compare.revision = st.history.revision;
    let ctx = st.modify_ctx();
    std::thread::spawn(move || {
        let r = read(&p).map(|b| compare(&a, &b.clone_without_textures()));
        let _ = tx.send(r);
        if let Some(c) = ctx {
            c.request_repaint();
        }
    });
}

fn choose(st: &mut State, p: PathBuf) {
    st.compare.path = p.display().to_string();
    start(st);
}

pub fn window(st: &mut State, ctx: &egui::Context) {
    if let Some(r) = st.compare.rx.as_ref().and_then(|r| r.try_recv().ok()) {
        st.compare.rx = None;
        st.compare.report = Some(r);
    }
    if !st.compare.open {
        return;
    }
    let mut open = true;
    let r = egui::Window::new(RichText::new("Compare with another file").font(FontId::new(crate::theme::pt(14.0), crate::theme::bold())).color(STRONG()))
        .id(egui::Id::unique("compare_window"))
        .open(&mut open)
        .collapsible(false)
        .fade_in(false)
        .fade_out(false)
        .default_size([720.0, 560.0])
        .default_pos(ctx.content_rect().center() - Vec2::new(360.0, 280.0))
        .show(ctx, |ui| body(st, ui));
    if let Some(r) = r {
        probe("compare_window", r.response.rect);
    }
    st.compare.open = open;
}

fn body(st: &mut State, ui: &mut egui::Ui) {
    let here = st.scene.as_ref().map(|s| s.file_name.clone()).unwrap_or_default();
    let busy = st.compare.rx.is_some();
    ui.label(RichText::new(format!("This model: {here}, as it is now with your changes. The other file is only read.")).size(crate::theme::pt(12.0)).color(TEXT_DIM()));
    ui.horizontal(|ui| {
        ui.label("Other file");
        let r = ui.add(egui::TextEdit::singleline(&mut st.compare.path).hint_text(".z3d, .upfit, .yft, .fbx, .obj, .glb").desired_width(330.0));
        crate::ui_script::probe_in(ui, "compare_path", r.rect);
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.add_enabled(!busy, egui::Button::new("Choose…")).clicked() {
            if let Some(p) = rfd::FileDialog::new().set_title("File to compare with").add_filter("Models", &["z3d", "yft", "fbx", "obj", "glb", "gltf"]).pick_file() {
                choose(st, p);
            }
        }
        if ui.add_enabled(!busy, egui::Button::new("Project…")).on_hover_text("An Upfit project (.upfit folder)").clicked() {
            if let Some(p) = rfd::FileDialog::new().set_title("Project to compare with").pick_folder() {
                choose(st, p);
            }
        }
        let has = !st.compare.path.trim().is_empty();
        let b = ui.add_enabled(!busy && has, egui::Button::new(RichText::new("Compare").color(STRONG())).fill(crate::theme::soft(0.75)));
        probe("compare_go", b.rect);
        if b.clicked() || (enter && has && !busy) {
            start(st);
        }
    });
    let own = st.project_dir.clone().or_else(|| st.scene.as_ref().map(|s| s.path.clone())).filter(|p| p.exists());
    if let Some(p) = own {
        let r = ui.add_enabled(!busy, egui::Button::new("My changes since the file on disk").small());
        probe("compare_own", r.rect);
        if r.on_hover_text(format!("Compares with {}", p.display())).clicked() {
            choose(st, p);
        }
    }
    ui.separator();
    if busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Reading and comparing…");
        });
        return;
    }
    let mut go = None;
    match &st.compare.report {
        None => {
            ui.label(RichText::new("Shows which parts were added, removed, moved or reshaped, and what differs in materials, textures and settings.").color(TEXT_FAINT()));
        }
        Some(Err(e)) => {
            ui.label(RichText::new(format!("Could not compare: {e}")).color(ORANGE()));
        }
        Some(Ok(r)) => {
            if r.identical {
                ui.label(RichText::new("No difference: parts, shapes, materials and settings are the same to the last bit.").color(TEXT()));
            } else {
                ui.label(RichText::new(format!("{} differences, {} parts are the same.", r.rows.len(), r.same_parts)).color(TEXT()));
            }
            if st.history.revision != st.compare.revision {
                ui.label(RichText::new("The model was changed since; press Compare again.").size(crate::theme::pt(11.5)).color(ORANGE()));
            }
            ui.label(RichText::new("Textures are compared by name, size and format, not by their pictures.").size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
            let n_nodes = st.scene.as_ref().map(|s| s.nodes.len()).unwrap_or(0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let mut at = 0;
                while at < r.rows.len() {
                    let g = r.rows[at].group;
                    let end = at + r.rows[at..].iter().take_while(|x| x.group == g).count();
                    let h = egui::CollapsingHeader::new(RichText::new(format!("{} ({})", g.title(), end - at)).size(crate::theme::pt(12.5)).strong()).id_salt(("cmp", g as u8)).default_open(end - at <= 40).show(ui, |ui| {
                        for (k, x) in r.rows[at..end].iter().enumerate().take(MAX_ROWS) {
                            match x.node.filter(|&i| i < n_nodes) {
                                Some(i) => {
                                    let b = ui.add(egui::Button::new(RichText::new(&x.text).size(crate::theme::pt(12.0))).frame(false).wrap());
                                    probe(&format!("compare_row_{}", at + k), b.rect);
                                    if b.on_hover_text("Click: select this part").clicked() {
                                        go = Some(i);
                                    }
                                }
                                None => {
                                    ui.add(egui::Label::new(RichText::new(&x.text).size(crate::theme::pt(12.0)).color(TEXT())).wrap());
                                }
                            }
                        }
                        if end - at > MAX_ROWS {
                            ui.label(RichText::new(format!("and {} more", end - at - MAX_ROWS)).color(TEXT_FAINT()));
                        }
                    });
                    probe(&format!("compare_group_{}", g as u8), h.header_response.rect);
                    at = end;
                }
            });
        }
    }
    if let Some(i) = go {
        st.selection.mode = crate::selection::SelectMode::Object;
        st.selection.clear();
        st.selection.nodes = vec![i];
        st.select(Some(i), true);
        st.selection_changed();
        st.frame_sel_pending = true;
    }
}

/// `until:compare-done`
pub fn until(st: &State, cond: &str) -> Option<bool> {
    (cond == "compare-done").then(|| st.compare.rx.is_none() && st.compare.report.is_some())
}

pub fn dump(st: &State) -> String {
    let r = match &st.compare.report {
        None => "none".into(),
        Some(Err(e)) => format!("error {e}"),
        Some(Ok(r)) => {
            let mut by: BTreeMap<Group, usize> = BTreeMap::new();
            r.rows.iter().for_each(|x| *by.entry(x.group).or_default() += 1);
            format!("identical {} same {} {by:?} rows [{}]", r.identical, r.same_parts, r.rows.iter().take(12).map(|x| x.text.clone()).collect::<Vec<_>>().join(" | "))
        }
    };
    let sel = st.selected.and_then(|i| st.scene.as_ref()?.nodes.get(i)).map(|n| n.name.clone()).unwrap_or_default();
    format!("comparedump: open {} | {r} | selected {sel}", st.compare.open)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat4, Vec3};
    use upfit_scene::{Node, NodeKind};

    fn scene() -> Scene {
        let mut s = Scene::default();
        let mut tri = Mesh::default();
        tri.positions = vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        tri.indices = vec![0, 1, 2];
        for (name, parent) in [("car", None), ("chassis", Some(0)), ("bonnet", Some(1)), ("boot", Some(1)), ("glass", Some(3))] {
            let i = s.nodes.len();
            let mut n = Node::new(name, if parent.is_some() { NodeKind::Mesh } else { NodeKind::Dummy });
            n.parent = parent;
            if parent.is_some() {
                n.mesh = Some(s.meshes.len());
                s.meshes.push(tri.clone());
            }
            s.nodes.push(n);
            match parent {
                Some(p) => s.nodes[p].children.push(i),
                None => s.roots.push(i),
            }
        }
        s
    }

    fn texts(r: &Report, g: Group) -> Vec<&str> {
        r.rows.iter().filter(|x| x.group == g).map(|x| x.text.as_str()).collect()
    }

    #[test]
    fn the_same_scene_is_identical() {
        let r = compare(&scene(), &scene());
        assert!(r.identical && r.rows.is_empty());
        assert_eq!(r.same_parts, 5);
    }

    #[test]
    fn turns_are_measured_not_rounding() {
        let mut a = scene();
        let q = glam::Quat::from_euler(glam::EulerRot::XYZ, 0.3, -1.1, 2.4);
        a.nodes[2].local = Mat4::from_scale_rotation_translation(Vec3::new(-1.0, 1.0, 1.0), q, Vec3::ONE);
        let mut b = a.clone();
        assert!(compare(&a, &b).identical);
        b.nodes[2].local = Mat4::from_scale_rotation_translation(Vec3::new(-1.0, 1.0, 1.0), q * glam::Quat::from_rotation_y(5f32.to_radians()), Vec3::ONE);
        assert_eq!(texts(&compare(&a, &b), Group::Moved), ["bonnet: turned by 5.0°"]);
    }

    #[test]
    fn an_added_part_is_one_row_not_all_after_it() {
        let (a, mut b) = (scene(), scene());
        // the other file lacks "bonnet": every later node has another number there
        b.nodes.remove(2);
        for n in &mut b.nodes {
            n.parent = n.parent.map(|p| if p > 2 { p - 1 } else { p });
            n.children = n.children.iter().filter(|&&c| c != 2).map(|&c| if c > 2 { c - 1 } else { c }).collect();
        }
        let r = compare(&a, &b);
        assert!(!r.identical);
        assert_eq!(texts(&r, Group::OnlyHere), ["bonnet (1 triangles), under chassis"]);
        assert_eq!(r.rows.len(), 1);
        assert_eq!(r.rows[0].node, Some(2));
        let r = compare(&b, &a);
        assert_eq!(texts(&r, Group::OnlyThere), ["bonnet (1 triangles), under chassis"]);
    }

    #[test]
    fn moves_shapes_parents_and_settings_are_named() {
        let (a, mut b) = (scene(), scene());
        b.nodes[2].local = Mat4::from_translation(Vec3::new(0.0, 0.01, 0.0));
        b.meshes[2].positions[1][0] = 1.002;
        b.nodes[4].parent = Some(1);
        b.nodes[3].children.clear();
        b.nodes[1].children.push(4);
        b.nodes[3].props.push(("Mass".into(), "20".into()));
        b.props.push(("upfit.siren_limit".into(), "32".into()));
        let r = compare(&a, &b);
        let m = texts(&r, Group::Moved);
        assert!(m.iter().any(|t| t.starts_with("bonnet: 10.0 mm apart")), "{m:?}");
        assert!(m.contains(&"glass: under boot here, under chassis there"), "{m:?}");
        assert_eq!(texts(&r, Group::Shape), ["boot: points moved, up to 2.0 mm"]);
        assert_eq!(texts(&r, Group::Details), ["boot: Mass: nothing here, 20 there"]);
        assert_eq!(texts(&r, Group::Settings), ["Siren limit: only in the other file"]);
    }
}
