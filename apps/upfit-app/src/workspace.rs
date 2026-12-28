//! The workspace = keymap + navigation style + layout + theme.

use eframe::egui;
use glam::Vec3;

use std::path::PathBuf;

use crate::app::{State, Tab};
use crate::keys::{Keymap, NavStyle};
use crate::layout::{Layout, WorkspaceFile};
use crate::selection::SelectMode;
use crate::tokens::Theme;

/// Work on the dock, done by the app after the frame that asked for it.
pub enum Todo {
    Apply(Box<WorkspaceFile>),
    Import(PathBuf),
    Export(PathBuf),
    SaveAs(String),
    Panel(Tab, bool),
    /// the editor becomes Studio or Sirens
    Product(crate::launcher::Product),
}

pub struct Workspace {
    pub name: String,
    /// built-in workspace this one started from
    pub preset: String,
    pub keymap: Keymap,
    pub nav: NavStyle,
    pub theme: Theme,
    /// bars and switches; its `dock` and `views` are only filled in when a file is written
    pub layout: Layout,
    /// what the current orbit drag turns around ("orbit around the selection")
    pub orbit_pivot: Option<Vec3>,
    pub todo: Vec<Todo>,
    pub request: Option<&'static str>,
    pub notice: Option<String>,
    pub saved: Vec<(String, PathBuf)>,
    /// the workspace of the other product, as it was left
    pub other: Option<WorkspaceFile>,
    pub open_panels: Vec<&'static str>,
    /// something a file holds changed: write it soon
    pub changed: bool,
    pub theme_changed: bool,
    pub zoom: f32,
    /// only the views are shown (Blender's Ctrl+Space)
    pub max_area: bool,
    /// level Tab goes back to, level Backspace goes back to
    pub edit_level: SelectMode,
    pub temp_level: Option<SelectMode>,
    pub ribbon_tab: usize,
    pub search: crate::workspace_ui::Search,
    pub prefs: crate::workspace_ui::Prefs,
    pub messages: Vec<String>,
    last_status: String,
    /// text of the file as last written
    pub written: String,
    /// parts of the file only a newer Upfit knows
    pub unknown: serde_json::Value,
    /// see the same fields of `WorkspaceFile`
    pub custom: bool,
    pub based_on: Option<crate::preset_rev::BasedOn>,
    pub as_written: Option<Box<(serde_json::Value, Layout)>>,
    /// frame the Structure panel was last drawn in
    pub structure_seen: u64,
    /// dock tab clicked in the last frame, and the front tab of the area under the views
    pub tab_clicked: Option<crate::app::Tab>,
    pub bottom_front: Option<crate::app::Tab>,
    /// panels behind Blender's vertical strip (empty = no strip)
    pub props_tabs: Vec<crate::app::Tab>,
    /// dock tabs with an icon, and the no-break spaces that keep its place
    pub tab_icons: Vec<crate::app::Tab>,
    /// round 190: where each tab button stands, and the front tab of each area with too many tabs (with its width)
    pub tab_rects: std::collections::HashMap<crate::app::Tab, eframe::egui::Rect>,
    pub tab_front: std::collections::HashMap<usize, (crate::app::Tab, i32)>,
    pub tab_pad: usize,
    pub browsers: crate::browsers::Browsers,
    /// a mouse button was let go in the last frame
    pub released: bool,
}

impl Default for Workspace {
    fn default() -> Self {
        Workspace {
            name: "Upfit".into(),
            preset: "upfit".into(),
            keymap: Keymap::default(),
            nav: NavStyle::default(),
            theme: Theme::default(),
            layout: Layout::default(),
            orbit_pivot: None,
            todo: vec![],
            request: None,
            notice: None,
            saved: vec![],
            other: None,
            open_panels: vec![],
            changed: false,
            theme_changed: false,
            zoom: 1.0,
            max_area: false,
            edit_level: SelectMode::Vertex,
            temp_level: None,
            // Modify, as in ZModeler's screenshots
            ribbon_tab: 2,
            search: Default::default(),
            prefs: Default::default(),
            messages: vec![],
            last_status: String::new(),
            written: String::new(),
            unknown: serde_json::Value::Null,
            custom: false,
            based_on: None,
            as_written: None,
            structure_seen: 0,
            tab_clicked: None,
            bottom_front: None,
            props_tabs: vec![],
            tab_icons: vec![],
            tab_rects: Default::default(),
            tab_front: Default::default(),
            tab_pad: 0,
            browsers: Default::default(),
            released: false,
        }
    }
}

/// Status lines for the Messages panel (a running drag rewrites its line every frame: skipped).
pub fn log_status(st: &mut State) {
    if st.status != st.ws.last_status && !crate::modal::active(st) && !crate::mesh_gizmo::dragging(st) {
        st.ws.last_status = st.status.clone();
        st.ws.messages.push(st.status.clone());
        if st.ws.messages.len() > 300 {
            st.ws.messages.drain(..100);
        }
    }
}

fn themes_dir() -> PathBuf {
    upfit_export::game::config_dir().join("themes")
}

pub fn user_themes() -> Vec<Theme> {
    let mut v: Vec<Theme> = std::fs::read_dir(themes_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json") && e.metadata().is_ok_and(|m| m.len() <= crate::layout::MAX_BYTES))
        .filter_map(|e| Some(crate::settings_file::fit(serde_json::from_slice::<serde_json::Value>(&std::fs::read(e.path()).ok()?).ok().filter(serde_json::Value::is_object).as_ref()?, Theme::default()).0))
        .collect();
    v.iter_mut().for_each(|t| drop(t.sanitise()));
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

pub fn save_theme(t: &Theme) -> Result<PathBuf, String> {
    let n: String = t.name.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' }).collect();
    let p = themes_dir().join(format!("{n}.json"));
    crate::settings_file::write(&p, t).map_err(|e| format!("Theme not saved: {e}"))?;
    Ok(p)
}

/// One line for scripts: workspace, bars, theme, a sample of keys.
pub fn dump(st: &State) -> String {
    let w = &st.ws;
    let l = &w.layout;
    let ids = ["transform.move", "tool.move", "tool.rotate", "level.vertex", "level.polygon", "level.toggle_edit", "mode.selected", "select.all", "view.front", "view.next", "edit.delete_object", "view.wire", "app.search", "view.quad"];
    let keys: Vec<String> = ids.iter().map(|i| format!("{i}={}", w.keymap.keys(i).iter().map(|c| c.to_string()).collect::<Vec<_>>().join("/"))).collect();
    let c = &st.cam;
    let sel = st.selected.and_then(|n| {
        let d = st.scene.as_ref()?.doc.as_ref()?;
        let p = d.world_transform(n).w_axis;
        Some(format!("{} at ({:.3}, {:.3}, {:.3})", d.nodes.get(n)?.name, p.x, p.y, p.z))
    });
    let (v, e, f) = st.sub.counts;
    let state = format!(
        "level {} sel v{v} e{e} f{f} node {} | tool {:?}/{} lock {:?} soft {} | grids {:?} | SEL {} | view-kind {}",
        st.selection.mode.label(), sel.unwrap_or("-".into()), st.selmode.tool, st.gizmo.mode.label(), st.gizmo.lock, st.gizmo.soft,
        (0..4).map(|i| if i == st.views.loaded { st.grid } else { st.views.panes[i].grid }).collect::<Vec<_>>(), st.selmode.on, st.views.panes[st.views.active].kind.label(),
    );
    let v = &st.views;
    let shown: Vec<String> = if v.quad { v.tree.panes().into_iter().map(|i| format!("{i}:{}", v.panes[i].kind.label())).collect() } else { vec![format!("{}:{}", v.active, v.panes[v.active].kind.label())] };
    let layout = format!(
        "panes {} [{}] split {} | livery {} shows {:?} prep {:.0} ms | {} | lods right {} rows {} compound {} | strips scene {} props {} bottom closed {} status {} bars off {:?} | tab {} | lod {}",
        shown.len(), shown.join(", "), format!("{} floats [{}]", v.tree.text(), v.floats.iter().map(|f| format!("{}:{} at {:.2} {:.2} size {:.2} {:.2}", f.pane, v.panes[f.pane].kind.label(), f.at[0], f.at[1], f.at[2], f.at[3])).collect::<Vec<_>>().join(", ")), l.livery, st.meta.livery, st.meta.livery_ms, crate::browsers::dump(st), l.lods_right, l.lod_rows, l.compound_lods,
        l.scene_strip, l.props_strip, l.bottom_closed, l.status_bar, l.bars_off, l.blender_tab, st.lod.label(),
    );
    format!(
        "name {:?} preset {} theme {} light {} | bars rows {} top {} ribbon {} header {} shelf {} sidebar {} | nav orbit {} pan {} zoom {} | keys {} | changes {} conflicts {} | max-area {} search {} notice {:?} | cam yaw {:.3} pitch {:.3} dist {:.3} target ({:.3}, {:.3}, {:.3}) fov {:.1} | {state} | {} | {layout}",
        w.name, w.preset, w.theme.id, w.theme.light, l.view_rows, l.top_bar, l.ribbon, l.header, l.shelf, l.sidebar,
        w.nav.orbit.iter().map(|b| b.to_string()).collect::<Vec<_>>().join("/"),
        w.nav.pan.iter().map(|b| b.to_string()).collect::<Vec<_>>().join("/"),
        w.nav.zoom.iter().map(|b| b.to_string()).collect::<Vec<_>>().join("/"),
        keys.join(" "), w.keymap.changes.len(), w.keymap.conflict_count(), w.max_area, w.search.on, w.notice,
        c.yaw, c.pitch, c.dist, c.target.x, c.target.y, c.target.z, c.fov_y.to_degrees(), crate::modal::dump(st),
    )
}

/// Centre of the selection in display space (sub-selection, else the selected node's meshes).
pub fn selection_centre(st: &mut State) -> Option<Vec3> {
    if let Some((a, b)) = crate::mesh_gizmo::selection_bounds(st) {
        return Some((a + b) * 0.5);
    }
    let s = st.scene.as_ref()?;
    let set = s.subtree(st.selected?);
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for d in s.draws.iter().filter(|d| set.contains(&d.node)) {
        lo = lo.min(d.min);
        hi = hi.max(d.max);
    }
    (lo.x <= hi.x).then(|| (lo + hi) * 0.5).or_else(|| Some(s.nodes.get(st.selected?)?.world.w_axis.truncate()))
}

/// Wheel movement in points (+ = zoom in). egui turns Shift+wheel into sideways scrolling and
/// Ctrl+wheel into a zoom factor; both are read back when the style uses them as speed keys.
pub fn wheel(ui: &egui::Ui, nav: &NavStyle) -> f32 {
    let v = ui.input(|i| {
        let y = i.smooth_scroll_delta.y;
        if !nav.wheel_speed_keys {
            return y;
        }
        let z = i.zoom_delta();
        if z != 1.0 {
            z.ln() * 200.0 * 0.3
        } else if i.modifiers.shift {
            (y + i.smooth_scroll_delta.x) * 3.0
        } else {
            y
        }
    });
    if nav.invert_wheel { -v } else { v }
}
