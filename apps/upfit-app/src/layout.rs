//! The window arrangement as data (dock tree, views, tool bars), the built-in
//! workspaces, and the workspace file (layout + keymap + navigation + theme).
//!
//! A workspace file is plain JSON with a format tag and a version. Reading one checks its size,
//! depth and names; unknown panels or keys are skipped and named, nothing in it is ever run.

use std::path::{Path, PathBuf};

use eframe::egui::{pos2, vec2, Rect};
use egui_dock::{DockState, Node, NodeIndex, Split, SurfaceIndex, TabIndex, Tree};
use serde::{Deserialize, Serialize};

use crate::app::Tab;
use crate::keys::{KeymapFile, NavStyle, Preset};
use crate::preset_rev::BasedOn;
use crate::tokens::Theme;
use crate::viewtree::{ViewTree, MAX_PANES};

/// Every fixed panel: (name in files, tab). Add-on panels come and go with their add-on.
pub const PANELS: &[(&str, Tab, &str)] = &[
    ("scene", Tab::Scene, "Scene"),
    ("viewport", Tab::Viewport, "Viewport"),
    ("properties", Tab::Properties, "Properties"),
    ("materials", Tab::Materials, "Materials"),
    ("preflight", Tab::Preflight, "Preflight"),
    ("vertex_paint", Tab::VertexPaint, "Vertex Paint"),
    ("rig", Tab::Rig, "Rig"),
    ("collision", Tab::Collision, "Collision"),
    ("meta", Tab::Meta, "Meta"),
    ("export", Tab::Export, "Export"),
    ("lighting", Tab::Lighting, "Lighting"),
    ("library", Tab::Library, "Library"),
    ("siren_grid", Tab::SirenGrid, "Siren pattern"),
    ("health", Tab::Health, "Health"),
    ("lods", Tab::Lods, "LODs"),
    ("addons", Tab::Addons, "Add-ons"),
    ("modify", Tab::Modify, "Modify"),
    ("uv", Tab::Uv, "UV editor"),
    ("mod_kits", Tab::ModKits, "Mod kits"),
    ("messages", Tab::Messages, "Messages"),
    ("structure", Tab::Structure, "Structure"),
    ("notes", Tab::Notes, "Notes"),
];

/// Title of a panel in the current workspace (the two tools have their own names for some).
pub fn panel_title(st: &crate::app::State, t: &Tab) -> String {
    match (st.ws.preset.as_str(), t) {
        ("zmodeler", Tab::Scene) => "Scene nodes browser".into(),
        ("zmodeler", Tab::Messages) => "Messaging Bar".into(),
        ("blender", Tab::Scene) => "Outliner".into(),
        (_, Tab::Viewport) => {
            let v = &st.views;
            match (v.quad, v.tree.panes().len()) {
                (true, 4) => "Viewport · Four views".into(),
                (true, n) => format!("Viewport · {n} views"),
                _ => format!("Viewport · {}", v.panes[v.active].kind.label()),
            }
        }
        (_, Tab::AddonPanel(s)) => crate::addon_tools::slot_name(st, *s),
        _ => PANELS.iter().find(|p| p.1 == *t).map(|p| p.2).unwrap_or_default().into(),
    }
}

/// Icon id of a panel (its action, when it has one) and what the panel is for.
pub fn tab_about(t: &Tab) -> (&'static str, &'static str) {
    let (id, own) = match t {
        Tab::Scene => ("panel.scene", "Lists every part of the vehicle."),
        Tab::Structure => ("tree.compound", "Shows the detail levels of the selected part."),
        Tab::Viewport => ("panel.viewport", "Shows the vehicle in one or more views."),
        Tab::Properties => ("panel.properties", ""),
        Tab::Materials => ("panel.materials", ""),
        Tab::Preflight => ("panel.preflight", ""),
        Tab::VertexPaint => ("panel.vpaint", ""),
        Tab::Rig => ("panel.rig", ""),
        Tab::Collision => ("panel.collision", ""),
        Tab::Meta => ("panel.meta", "Edits the vehicle's handling, colours and game settings."),
        Tab::Export => ("panel.export", "Writes the game files and installs them."),
        Tab::Lighting => ("panel.lighting", "Edits the sirens and shows them flashing."),
        Tab::Library => ("panel.library", ""),
        Tab::SirenGrid => ("panel.sirens", ""),
        Tab::Health => ("panel.health", "Compares the model's size with the game's own cars."),
        Tab::Lods => ("panel.lods", ""),
        Tab::Addons => ("panel.addons", "Switches extra tools and formats on or off."),
        Tab::Modify => ("panel.modify", ""),
        Tab::Uv => ("panel.uv", "Edits how textures lie on the model."),
        Tab::ModKits => ("panel.modkits", "Sorts parts into the game's mod shop slots."),
        Tab::Messages => ("panel.messages", "Keeps the messages of the status line."),
        Tab::Notes => ("panel.notes", ""),
        Tab::AddonPanel(_) => ("panel.addon", "Panel of an add-on."),
    };
    (id, if own.is_empty() { crate::keys::desc(id) } else { own })
}

pub fn tab_name(t: &Tab) -> Option<&'static str> {
    PANELS.iter().find(|p| p.1 == *t).map(|p| p.0)
}
fn tab_of(name: &str) -> Option<Tab> {
    PANELS.iter().find(|p| p.0 == name).map(|p| p.1)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    Tabs { tabs: Vec<String>, #[serde(default)] active: usize },
    /// `a` gets the share `at` of the width
    LeftRight { at: f32, a: Box<Area>, b: Box<Area> },
    /// `a` (on top) gets the share `at` of the height
    TopBottom { at: f32, a: Box<Area>, b: Box<Area> },
}

fn tabs(t: &[&str]) -> Area {
    Area::Tabs { tabs: t.iter().map(|s| s.to_string()).collect(), active: 0 }
}
fn lr(at: f32, a: Area, b: Area) -> Area {
    Area::LeftRight { at, a: Box::new(a), b: Box::new(b) }
}
fn tb(at: f32, a: Area, b: Area) -> Area {
    Area::TopBottom { at, a: Box::new(a), b: Box::new(b) }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Floating {
    /// left, top, width, height in points
    pub rect: [f32; 4],
    pub area: Area,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewsLayout {
    pub quad: bool,
    pub pair: bool,
    /// top left, top right, bottom left, bottom right
    pub views: Vec<String>,
    pub shading: Vec<String>,
    pub grid: Vec<bool>,
    pub split: [f32; 2],
    /// the full arrangement (`pair` and `split` stay for older builds)
    pub tree: Option<ViewTree>,
    /// views that float over the split
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub floats: Vec<crate::viewtree::Float>,
    pub active: usize,
}

impl Default for ViewsLayout {
    fn default() -> Self {
        ViewsLayout {
            quad: false,
            pair: false,
            views: ["front", "left", "top", "persp", "persp", "persp", "persp", "persp"].map(String::from).to_vec(),
            shading: ["wire", "wire", "wire", "textured", "textured", "textured", "textured", "textured"].map(String::from).to_vec(),
            grid: vec![true; MAX_PANES],
            split: [0.5, 0.5],
            tree: None,
            floats: vec![],
            active: 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub dock: Area,
    pub floating: Vec<Floating>,
    /// panels switched off (they open again on request)
    pub hidden: Vec<String>,
    pub views: ViewsLayout,
    /// the tool rows over the views (Upfit)
    pub view_rows: bool,
    /// level / axis / primitive / snap bar under the menu (ZModeler)
    pub top_bar: bool,
    /// command tabs under it (ZModeler)
    pub ribbon: bool,
    /// one header row in the view (Blender)
    pub header: bool,
    /// tool column left of the views
    pub shelf: bool,
    /// transform column right of the views (Blender's N)
    pub sidebar: bool,
    /// Selected / Pivot switches and the cursor position in the status bar (ZModeler)
    pub status_switches: bool,
    /// Move / Rotate tools also drag whole objects
    pub object_tools: bool,
    /// dummies show their axes in every view, also while "Bones" is off (ZModeler)
    /// `None` = as the preset does (files of older builds)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dummy_axes: Option<bool>,
    /// the scene tree also lists a file's layers
    pub scene_layers: bool,
    /// L0-L4 as a row of buttons over the panels on the right (ZModeler)
    pub lods_right: bool,
    /// the scene tree lists LOD levels as rows
    pub lod_rows: bool,
    /// Generate LODs turns a plain mesh into a compound with a slot per level
    pub compound_lods: bool,
    /// the vehicle wears its livery sheet in the 3D views
    pub livery: bool,
    /// Isolated / Show All / Hide All under the node list (ZModeler)
    pub scene_strip: bool,
    /// the area under the views is closed to its tab strip
    pub bottom_closed: bool,
    /// a vertical strip instead of tabs over the properties (Blender)
    pub props_strip: bool,
    pub status_bar: bool,
    /// groups of the bar under the menu that are switched off: axes, levels, snapping, primitives
    pub bars_off: Vec<String>,
    /// Blender's workspace tab: layout, modeling or uv
    pub blender_tab: String,
    /// "Toolbar labels": icons, both or text (see `icons::Labels`)
    pub labels: String,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            dock: lr(
                0.20,
                tb(0.42, tabs(&["scene"]), tabs(&["modify"])),
                lr(
                    0.66,
                    tb(0.62, tabs(&["viewport"]), tabs(&["preflight", "notes", "mod_kits", "health", "lods", "library", "siren_grid", "addons", "uv"])),
                    tabs(&["properties", "materials", "vertex_paint", "rig", "collision", "lighting", "meta", "export"]),
                ),
            ),
            floating: vec![],
            hidden: vec!["messages".into(), "structure".into()],
            views: ViewsLayout::default(),
            view_rows: true,
            top_bar: false,
            ribbon: false,
            header: false,
            shelf: false,
            sidebar: false,
            status_switches: false,
            object_tools: false,
            dummy_axes: None,
            scene_layers: false,
            // what a file of an older build means when it does not say
            lods_right: false,
            lod_rows: true,
            compound_lods: false,
            livery: true,
            scene_strip: false,
            bottom_closed: false,
            props_strip: false,
            status_bar: true,
            bars_off: vec![],
            blender_tab: "layout".into(),
            labels: "both".into(),
        }
    }
}

pub const FORMAT: &str = "upfit-workspace";
pub const VERSION: u32 = 1;
/// In a file that holds parts its writer did not know: the version of that writer.
const KEPT_BY: &str = "kept_by";
pub const MAX_BYTES: u64 = 512 * 1024;
const MAX_DEPTH: usize = 12;

/// Layout + keymap + navigation + theme: what the Workspace menu switches and a shared file holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceFile {
    pub format: String,
    pub version: u32,
    pub name: String,
    /// built-in workspace it started from ("Reset to preset")
    #[serde(default = "upfit")]
    pub preset: String,
    /// saved, imported or exported by the user, so no preset ever changes it
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub custom: bool,
    /// the revision of the preset and the arrangement it gave
    #[serde(default, deserialize_with = "crate::preset_rev::lenient", skip_serializing_if = "Option::is_none")]
    pub based_on: Option<BasedOn>,
    #[serde(default)]
    pub layout: Layout,
    #[serde(default)]
    pub keymap: KeymapFile,
    #[serde(default)]
    pub navigation: NavStyle,
    #[serde(default)]
    pub theme: Theme,
    /// what a newer Upfit wrote and this one does not know; goes back into the file
    #[serde(skip)]
    pub unknown: serde_json::Value,
    /// the arrangement of a newer Upfit that this one cannot show whole: as the file has it, and as it was
    /// read here. It goes back into the file unless the user changes it
    #[serde(skip)]
    pub as_written: Option<Box<(serde_json::Value, Layout)>>,
}

fn upfit() -> String {
    "upfit".into()
}

/// (id, title, one line about it)
pub const BUILTIN: &[(&str, &str, &str)] = &[
    ("upfit", "Upfit", "Upfit's own arrangement and keys"),
    ("zmodeler", "ZModeler", "Four views with the UV editor bottom left, quick tools on the left, command tabs on top, properties over the node tree on the right, ZModeler keys and Alt+drag navigation"),
    ("blender", "Blender", "One large view with a tool shelf, outliner over properties on the right, G / R / S keys and middle-drag navigation"),
    ("sirens", "Sirens only", "The view over the siren pattern, lighting on the right"),
    ("compact", "Compact", "Small screens: one column of panels, tighter spacing"),
];

pub fn title_of(id: &str) -> &'static str {
    BUILTIN.iter().find(|b| b.0 == id).map(|b| b.1).unwrap_or("Upfit")
}

pub fn builtin(id: &str) -> Option<WorkspaceFile> {
    let d = Layout::default();
    let (keys, theme, layout) = match id {
        "upfit" => (Preset::Upfit, "upfit-dark", d),
        // measured on a real ZModeler window (1914 x 1033): the browser on the right
        // takes 22.1 % of the width, its tabs the upper half; the Messaging Bar is closed to a strip
        "zmodeler" => (
            Preset::Zmodeler,
            "zmodeler",
            Layout {
                dock: lr(
                    0.779,
                    tb(0.80, tabs(&["viewport"]), tabs(&["messages", "preflight", "notes", "mod_kits", "health", "lods", "library", "siren_grid", "addons", "uv"])),
                    tb(0.50, tabs(&["structure", "properties", "materials", "rig", "collision", "meta", "lighting", "export"]), tabs(&["scene", "modify", "vertex_paint"])),
                ),
                hidden: vec![],
                // "i usually do the 4": the quick tools down the left edge, UV Mapper bottom left
                views: ViewsLayout { quad: true, views: ["front", "left", "uv", "persp", "persp", "persp", "persp", "persp"].map(String::from).to_vec(), ..Default::default() },
                view_rows: false,
                top_bar: true,
                ribbon: true,
                shelf: true,
                status_switches: true,
                object_tools: true,
                lods_right: true,
                lod_rows: false,
                compound_lods: true,
                scene_strip: true,
                bottom_closed: true,
                labels: "icons".into(),
                ..d
            },
        ),
        // measured on his Blender window (1365 x 720): the right column takes 17.5 %
        // of the width (a little more here, so names stay readable), the outliner the top 18 %;
        // where the timeline is, Upfit's own panels wait in a closed strip
        "blender" => (
            Preset::Blender,
            "blender",
            Layout {
                dock: lr(
                    0.79,
                    tb(0.80, tabs(&["viewport"]), tabs(&["preflight", "notes", "mod_kits", "siren_grid", "health", "library", "addons", "uv"])),
                    tb(0.20, tabs(&["scene"]), tabs(&["properties", "modify", "lods", "vertex_paint", "materials", "rig", "collision", "lighting", "meta", "export"])),
                ),
                view_rows: false,
                header: true,
                shelf: true,
                sidebar: false,
                object_tools: true,
                bottom_closed: true,
                props_strip: true,
                compound_lods: true,
                labels: "icons".into(),
                ..d
            },
        ),
        "sirens" => (
            Preset::Upfit,
            "upfit-dark",
            Layout {
                dock: lr(
                    0.68,
                    tb(0.42, tabs(&["viewport"]), tabs(&["siren_grid", "preflight", "notes", "mod_kits", "library", "addons", "health", "lods", "uv"])),
                    tb(0.72, tabs(&["lighting", "materials", "properties", "rig", "collision", "vertex_paint", "meta", "export"]), tabs(&["scene", "modify"])),
                ),
                ..d
            },
        ),
        "compact" => (
            Preset::Upfit,
            "upfit-dark",
            Layout {
                dock: lr(
                    0.70,
                    tb(0.78, tabs(&["viewport"]), tabs(&["preflight", "notes", "mod_kits", "health", "lods", "library", "siren_grid", "addons", "uv"])),
                    tb(0.38, tabs(&["scene"]), tabs(&["properties", "modify", "materials", "vertex_paint", "rig", "collision", "lighting", "meta", "export"])),
                ),
                ..d
            },
        ),
        _ => return None,
    };
    let mut theme = Theme::builtin(theme)?;
    if id == "compact" {
        theme.density = 0.8;
        theme.font_delta = -0.5;
    }
    Some(WorkspaceFile {
        format: FORMAT.into(),
        version: VERSION,
        name: title_of(id).into(),
        preset: id.into(),
        custom: false,
        based_on: crate::preset_rev::current(id),
        layout,
        keymap: KeymapFile { preset: keys, changes: Default::default() },
        navigation: NavStyle::preset(keys),
        theme,
        unknown: serde_json::Value::Null,
        as_written: None,
    })
}

// ------------------------------------------------------------------------------ dock tree

impl Area {
    fn each<'a>(&'a self, f: &mut impl FnMut(&'a String)) {
        match self {
            Area::Tabs { tabs, .. } => tabs.iter().for_each(f),
            Area::LeftRight { a, b, .. } | Area::TopBottom { a, b, .. } => {
                a.each(f);
                b.each(f);
            }
        }
    }

    pub fn names(&self) -> Vec<String> {
        let mut v = vec![];
        self.each(&mut |t| v.push(t.clone()));
        v
    }

    fn depth(&self) -> usize {
        match self {
            Area::Tabs { .. } => 1,
            Area::LeftRight { a, b, .. } | Area::TopBottom { a, b, .. } => 1 + a.depth().max(b.depth()),
        }
    }

    /// Drop tabs `keep` refuses; an area without tabs disappears.
    pub fn clean(self, keep: &mut impl FnMut(&str) -> bool) -> Option<Area> {
        let share = |at: f32| if at.is_finite() { at.clamp(0.05, 0.95) } else { 0.5 };
        let join = |a: Option<Area>, b: Option<Area>, mk: fn(f32, Area, Area) -> Area, at: f32| match (a, b) {
            (Some(a), Some(b)) => Some(mk(at, a, b)),
            (a, b) => a.or(b),
        };
        match self {
            Area::Tabs { tabs, active } => {
                let front = tabs.get(active).cloned();
                let tabs: Vec<String> = tabs.into_iter().filter(|t| keep(t)).collect();
                let active = front.and_then(|f| tabs.iter().position(|t| *t == f)).unwrap_or(0);
                (!tabs.is_empty()).then_some(Area::Tabs { tabs, active })
            }
            Area::LeftRight { at, a, b } => join(a.clean(keep), b.clean(keep), lr, share(at)),
            Area::TopBottom { at, a, b } => join(a.clean(keep), b.clean(keep), tb, share(at)),
        }
    }

    fn first_leaf(&self) -> (Vec<Tab>, usize) {
        match self {
            Area::Tabs { tabs, active } => (tabs.iter().filter_map(|t| tab_of(t)).collect(), *active),
            Area::LeftRight { a, .. } | Area::TopBottom { a, .. } => a.first_leaf(),
        }
    }

    fn grow(&self, tree: &mut Tree<Tab>, node: NodeIndex) {
        let (split, at, a, b) = match self {
            Area::Tabs { active, .. } => {
                if let Some(l) = tree[node].get_leaf_mut() {
                    l.active = TabIndex(*active);
                }
                return;
            }
            Area::LeftRight { at, a, b } => (Split::Right, *at, a, b),
            Area::TopBottom { at, a, b } => (Split::Below, *at, a, b),
        };
        let [old, new] = tree.split_tabs(node, split, at, b.first_leaf().0);
        a.grow(tree, old);
        b.grow(tree, new);
    }

    fn read(tree: &Tree<Tab>, node: NodeIndex) -> Option<Area> {
        if node.0 >= tree.len() {
            return None;
        }
        let kids = || (Area::read(tree, node.left()), Area::read(tree, node.right()));
        match &tree[node] {
            Node::Empty => None,
            Node::Leaf(l) => {
                let front = l.tabs.get(l.active.0).and_then(tab_name);
                let tabs: Vec<String> = l.tabs.iter().filter_map(tab_name).map(String::from).collect();
                let active = front.and_then(|f| tabs.iter().position(|t| t == f)).unwrap_or(0);
                (!tabs.is_empty()).then_some(Area::Tabs { tabs, active })
            }
            Node::Horizontal(s) => match kids() {
                (Some(a), Some(b)) => Some(lr(s.fraction, a, b)),
                (a, b) => a.or(b),
            },
            Node::Vertical(s) => match kids() {
                (Some(a), Some(b)) => Some(tb(s.fraction, a, b)),
                (a, b) => a.or(b),
            },
        }
    }

    /// `scene,modify / viewport ...` per area, for the log.
    pub fn text(&self) -> String {
        match self {
            Area::Tabs { tabs, active } => format!("[{}]*{}", tabs.join(" "), tabs.get(*active).map(String::as_str).unwrap_or("-")),
            Area::LeftRight { at, a, b } => format!("({} |{at:.3}| {})", a.text(), b.text()),
            Area::TopBottom { at, a, b } => format!("({} /{at:.3}/ {})", a.text(), b.text()),
        }
    }
}

/// Build the dock. The area must be clean ([`WorkspaceFile::check`]).
pub fn build(l: &Layout) -> DockState<Tab> {
    let mut dock = DockState::new(l.dock.first_leaf().0);
    l.dock.grow(dock.main_surface_mut(), NodeIndex::root());
    for f in &l.floating {
        let s = dock.add_window(f.area.first_leaf().0);
        f.area.grow(&mut dock[s], NodeIndex::root());
        if let Some(w) = dock.get_window_state_mut(s) {
            w.set_position(pos2(f.rect[0], f.rect[1])).set_size(vec2(f.rect[2], f.rect[3]));
        }
    }
    dock
}

/// Where a floating panel is on screen. egui_dock 0.23 never fills in `WindowState::rect`, so egui is asked.
pub fn window_rect(ctx: &eframe::egui::Context, i: SurfaceIndex) -> Option<Rect> {
    ctx.memory(|m| m.area_rect(eframe::egui::Id::unique(format!("window {i:?}"))))
}

/// Read the dock back (add-on panels are left out: they return with their add-on). `rect` tells where a floating
/// panel is; one that was not drawn yet stays where `into` has it.
pub fn read(dock: &mut DockState<Tab>, into: &mut Layout, rect: &dyn Fn(SurfaceIndex) -> Option<Rect>) {
    let before = std::mem::take(&mut into.floating);
    if let Some(a) = Area::read(dock.main_surface(), NodeIndex::root()) {
        into.dock = a;
    }
    let ids: Vec<SurfaceIndex> = dock.iter_surfaces_indexed().map(|(i, _)| i).filter(|i| !i.is_main()).collect();
    into.floating = ids
        .into_iter()
        .filter_map(|i| {
            let area = dock.get_surface(i)?.node_tree().and_then(|t| Area::read(t, NodeIndex::root()))?;
            let shown = rect(i).filter(|r| r.is_finite() && r.is_positive()).map(|r| [r.left(), r.top(), r.width(), r.height()].map(f32::round));
            let was = || before.iter().find(|f| f.area.names() == area.names()).map(|f| f.rect);
            Some(Floating { rect: shown.or_else(was).unwrap_or([200.0, 160.0, 420.0, 360.0]), area })
        })
        .collect();
    let mut have = into.dock.names();
    into.floating.iter().for_each(|f| have.extend(f.area.names()));
    // the Mod kits tab is away while its add-on is off: that is not "hidden by the user"
    into.hidden = PANELS.iter().map(|p| p.0).filter(|n| *n != "mod_kits" && !have.iter().any(|h| h == n)).map(String::from).collect();
}

/// Where a panel that is not in the dock goes: next to the first of these that is.
const NEAR: &[&str] = &["preflight", "health", "messages", "library", "siren_grid", "properties", "materials", "scene"];

pub fn insert_near(dock: &mut DockState<Tab>, tab: Tab) {
    for n in NEAR {
        let Some(t) = tab_of(n) else { continue };
        let Some(p) = dock.find_main_surface_tab(&t) else { continue };
        if let Some(leaf) = dock.main_surface_mut()[p.0].get_leaf_mut() {
            leaf.tabs.insert(p.1 .0 + 1, tab);
            // keep the tab the user is on
            if leaf.active.0 > p.1 .0 {
                leaf.active.0 += 1;
            }
            return;
        }
    }
    // only the views are left: a new area under them
    let at = dock.find_main_surface_tab(&Tab::Viewport).map(|p| p.0).unwrap_or(NodeIndex::root());
    dock.main_surface_mut().split_below(at, 0.7, vec![tab]);
}

// ------------------------------------------------------------------------------ files

impl WorkspaceFile {
    /// Make a file usable: panels that do not exist, or appear twice, are dropped; a missing
    /// viewport or panel is put back; numbers are kept in range. Returns what was changed.
    pub fn check(&mut self) -> Result<Vec<String>, String> {
        if self.format != FORMAT {
            return Err("this is not an Upfit workspace file".into());
        }
        if self.version > VERSION {
            return Err(format!("it was made by a newer Upfit (file version {}, this Upfit reads {VERSION})", self.version));
        }
        let mut notes = vec![];
        self.name = self.name.chars().filter(|c| !c.is_control()).take(60).collect::<String>().trim().to_string();
        if self.name.is_empty() {
            self.name = "Workspace".into();
        }
        if builtin(&self.preset).is_none() {
            self.preset = "upfit".into();
        }
        let l = &mut self.layout;
        if l.dock.depth() > MAX_DEPTH || l.floating.len() > 20 || l.floating.iter().any(|f| f.area.depth() > MAX_DEPTH) {
            return Err("its panel arrangement is nested too deeply".into());
        }
        let mut seen: Vec<String> = vec![];
        let mut keep = |t: &str| {
            let ok = tab_of(t).is_some() && !seen.iter().any(|s| s == t);
            if ok {
                seen.push(t.to_string());
            } else {
                notes.push(format!("panel {t:?} skipped"));
            }
            ok
        };
        let dock = std::mem::replace(&mut l.dock, tabs(&["viewport"])).clean(&mut keep);
        l.floating = std::mem::take(&mut l.floating)
            .into_iter()
            .filter_map(|f| {
                let ok = f.rect.iter().all(|v| v.is_finite() && v.abs() < 20000.0);
                let rect = if ok { [f.rect[0], f.rect[1], f.rect[2].max(120.0), f.rect[3].max(80.0)] } else { [200.0, 160.0, 420.0, 360.0] };
                f.area.clean(&mut keep).map(|area| Floating { rect, area })
            })
            .collect();
        l.dock = match dock {
            Some(d) if seen.iter().any(|s| s == "viewport") => d,
            Some(d) => {
                notes.push("the views were missing and are back".into());
                seen.push("viewport".into());
                lr(0.7, tabs(&["viewport"]), d)
            }
            None => return Err("it has no panels".into()),
        };
        l.hidden.retain(|h| h != "viewport" && tab_of(h).is_some() && !seen.contains(h));
        // a panel the file does not know (added to Upfit later) starts hidden, never lost
        for (n, _, _) in PANELS {
            if *n != "mod_kits" && !seen.iter().any(|s| s == n) && !l.hidden.iter().any(|h| h == n) {
                l.hidden.push(n.to_string());
            }
        }
        l.hidden.sort_by_key(|h| PANELS.iter().position(|p| p.0 == h));
        l.hidden.dedup();
        let v = &mut l.views;
        let d = ViewsLayout::default();
        v.views.truncate(MAX_PANES);
        v.shading.truncate(MAX_PANES);
        v.grid.truncate(MAX_PANES);
        for i in 0..MAX_PANES {
            match v.views.get(i) {
                Some(k) if crate::views::ViewKind::parse(k).is_some() => {}
                Some(_) => v.views[i] = d.views[i].clone(),
                None => v.views.push(d.views[i].clone()),
            }
            match v.shading.get(i) {
                Some(k) if crate::views::Shading::parse(k).is_some() => {}
                Some(_) => v.shading[i] = d.shading[i].clone(),
                None => v.shading.push(d.shading[i].clone()),
            }
            if v.grid.len() <= i {
                v.grid.push(true);
            }
        }
        for s in &mut v.split {
            *s = if s.is_finite() { s.clamp(0.15, 0.85) } else { 0.5 };
        }
        if v.tree.is_some() {
            v.tree = v.tree.take().and_then(ViewTree::checked);
            if v.tree.is_none() {
                notes.push("the split of the views was damaged and is reset".into());
            }
        }
        v.active = v.active.min(MAX_PANES - 1);
        notes.extend(self.theme.sanitise().into_iter().map(|t| format!("colour {t} skipped")));
        for list in [&mut self.navigation.orbit, &mut self.navigation.pan, &mut self.navigation.zoom, &mut self.navigation.fov] {
            list.truncate(4);
        }
        let (km, skipped) = crate::keys::Keymap::from_file(&self.keymap);
        self.keymap = km.to_file();
        notes.extend(skipped.into_iter().map(|k| format!("key {k} skipped")));
        Ok(notes)
    }

    pub fn parse(text: &str) -> Result<(WorkspaceFile, Vec<String>), String> {
        if text.len() as u64 > MAX_BYTES {
            return Err(format!("it is larger than {} KB", MAX_BYTES / 1024));
        }
        let mut v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("it is damaged ({e})"))?;
        if v.get("format").and_then(|f| f.as_str()) != Some(FORMAT) {
            return Err("this is not an Upfit workspace file".into());
        }
        migrate(&mut v);
        // a newer file may not fit today's fields at all: say that, not "damaged"
        if let Some(n) = v.get("version").and_then(|n| n.as_u64()).filter(|n| *n > VERSION as u64) {
            return Err(format!("it was made by a newer Upfit (file version {n}, this Upfit reads {VERSION})"));
        }
        let (mut f, skipped) = crate::settings_file::fit(&v, WorkspaceFile::stand_in(&v));
        let mut notes: Vec<String> = skipped.into_iter().map(|s| format!("{s} could not be read and is as in the preset")).collect();
        let more = f.check()?;
        f.unknown = serde_json::to_value(&f).map(|known| crate::settings_file::unknown(&v, &known)).unwrap_or_default();
        // a key, colour or panel only a newer Upfit knows stays in the file, so it is reported once per version
        let told = f.unknown.as_object_mut().and_then(|u| u.remove(KEPT_BY)).is_some_and(|by| by == env!("CARGO_PKG_VERSION"));
        let arranged = |n: &String| n.starts_with("panel ") || n.starts_with("layout > ");
        if f.newer_preset() && notes.iter().chain(&more).any(arranged) {
            f.as_written = v.get("layout").map(|raw| Box::new((raw.clone(), f.layout.clone())));
        }
        notes.extend(more);
        notes.retain(|n| !told || !(n.starts_with("key ") || n.starts_with("colour ") || f.as_written.is_some() && arranged(n)));
        Ok((f, notes))
    }

    /// Where a value of the file cannot be read: the arrangement, keys, mouse and colours of its preset.
    /// The switches are what they are for a file that does not name them.
    fn stand_in(v: &serde_json::Value) -> WorkspaceFile {
        let own = builtin(v.get("preset").and_then(|p| p.as_str()).unwrap_or("upfit")).or_else(|| builtin("upfit")).unwrap();
        WorkspaceFile { name: "Workspace".into(), layout: Layout { dock: own.layout.dock, ..Layout::default() }, ..own }
    }

    /// The arrangement comes from a later revision of its preset than this Upfit has.
    fn newer_preset(&self) -> bool {
        self.based_on.as_ref().is_some_and(|b| b.revision > crate::preset_rev::newest(&self.preset))
    }

    /// The version of a file from a newer Upfit, which this one must not replace.
    fn newer(text: &[u8]) -> Option<u64> {
        let v: serde_json::Value = serde_json::from_slice(text).ok()?;
        v.get("version")?.as_u64().filter(|n| *n > VERSION as u64)
    }

    pub fn is_newer(p: &Path) -> bool {
        std::fs::read(p).is_ok_and(|b| WorkspaceFile::newer(&b).is_some())
    }

    /// A workspace of the settings folder. `None`: there is none, or it cannot be used; then it was kept aside and
    /// the user is told.
    pub fn load_kept(p: &Path, what: &str) -> Option<WorkspaceFile> {
        if !p.is_file() {
            return None;
        }
        match WorkspaceFile::load(p) {
            Ok((f, notes)) => {
                if !notes.is_empty() {
                    let kept = crate::settings_file::set_aside(p, &format!("Parts of {what} were left out:\n{}", notes.join("\n")));
                    // written at once, so that this is said once
                    if let Some(e) = kept.then(|| f.save(p)).and_then(Result::err) {
                        log::warn!("{e}");
                    }
                }
                Some(f)
            }
            Err(e) => {
                let why = format!("{what} could not be used: {e}. Upfit started with its own workspace.");
                if WorkspaceFile::is_newer(p) {
                    crate::settings_file::set_aside(p, &why);
                } else {
                    crate::settings_file::move_aside(p, &why);
                }
                None
            }
        }
    }

    pub fn load(p: &Path) -> Result<(WorkspaceFile, Vec<String>), String> {
        let n = std::fs::metadata(p).map_err(|e| format!("it cannot be read ({e})"))?.len();
        if n > MAX_BYTES {
            return Err(format!("it is larger than {} KB", MAX_BYTES / 1024));
        }
        WorkspaceFile::parse(&std::fs::read_to_string(p).map_err(|e| format!("it cannot be read ({e})"))?)
    }

    pub fn text(&self) -> String {
        let raw = self.as_written.as_ref().filter(|w| self.newer_preset() && crate::preset_rev::is_untouched(&w.1, &self.layout)).map(|w| &w.0);
        if self.unknown.is_null() && raw.is_none() {
            return serde_json::to_string_pretty(self).unwrap_or_default();
        }
        let mut v = exact(self);
        if let Some(raw) = raw {
            v["layout"] = raw.clone();
        }
        crate::settings_file::add_unknown(&mut v, &self.unknown);
        v[KEPT_BY] = env!("CARGO_PKG_VERSION").into();
        serde_json::to_string_pretty(&v).unwrap_or_default()
    }

    /// Written next to the target first, so a crash never leaves half a file. A file there that is damaged or from a
    /// newer Upfit is kept aside.
    pub fn save(&self, p: &Path) -> Result<(), String> {
        let go = || -> std::io::Result<()> {
            if let Ok(b) = std::fs::read(p) {
                if WorkspaceFile::newer(&b).is_some() || serde_json::from_slice::<serde_json::Value>(&b).is_err() {
                    crate::settings_file::keep_aside(p)?;
                }
            }
            crate::settings_file::write_text(p, &self.text())
        };
        go().map_err(|e| format!("could not save {}: {e}", p.display()))
    }
}

/// As it reads in a file: 0.9 and not 0.8999999761581421, which `to_value` makes of an `f32`.
pub fn exact(t: &impl Serialize) -> serde_json::Value {
    serde_json::to_string(t).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Files without a version number (0) named the tool rows `toolbars`; everything else that is
/// missing takes its default when the file is read.
fn migrate(v: &mut serde_json::Value) {
    let Some(o) = v.as_object_mut() else { return };
    if o.get("version").and_then(|n| n.as_u64()).unwrap_or(0) == 0 {
        if let Some(l) = o.get_mut("layout").and_then(|l| l.as_object_mut()) {
            if let Some(t) = l.remove("toolbars") {
                l.entry("view_rows").or_insert(t);
            }
        }
        o.insert("version".into(), 1.into());
        o.entry("name").or_insert("Workspace".into());
    }
}

pub fn dir() -> PathBuf {
    upfit_export::game::config_dir().join("workspaces")
}

/// The workspace of the last session.
pub fn current_path() -> PathBuf {
    upfit_export::game::config_dir().join("workspace.json")
}

/// File name for a saved workspace: letters, digits, space, `-` and `_` only.
/// Where the workspace of Studio waits while Sirens is open, and the other way round.
pub fn product_path(p: crate::launcher::Product) -> PathBuf {
    upfit_export::game::config_dir().join(format!("workspace_{}.json", p.id()))
}

pub fn file_for(name: &str) -> PathBuf {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' }).collect();
    dir().join(format!("{}.upfit-workspace", s.trim()))
}

/// Saved workspaces: (name, file).
pub fn saved() -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "upfit-workspace"))
        .map(|p| (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p))
        .collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_are_clean_and_hold_every_panel() {
        for (id, _, _) in BUILTIN {
            let f = builtin(id).unwrap();
            let mut g = f.clone();
            assert_eq!(g.check().unwrap(), Vec::<String>::new(), "{id}");
            assert_eq!(f, g, "{id}: check changed a built-in workspace");
            let names = f.layout.dock.names();
            for (n, _, _) in PANELS {
                assert!(names.iter().any(|x| x == n) || (matches!(*n, "messages" | "structure") && f.layout.hidden.iter().any(|h| h == n)), "{id} lost {n}");
            }
        }
    }

    #[test]
    fn dock_round_trip() {
        for (id, _, _) in BUILTIN {
            let f = builtin(id).unwrap();
            let mut dock = build(&f.layout);
            let mut back = f.layout.clone();
            back.dock = tabs(&["viewport"]);
            read(&mut dock, &mut back, &|_| None);
            assert_eq!(back, f.layout, "{id}");
        }
    }

    /// A floating panel was back at 200, 160 after every start.
    #[test]
    fn floating_panels_keep_their_place() {
        let mut l = builtin("upfit").unwrap().layout;
        l.floating = vec![Floating { rect: [700.0, 300.0, 420.0, 320.0], area: tabs(&["health"]) }];
        let mut dock = build(&l);
        let mut back = l.clone();
        read(&mut dock, &mut back, &|_| None);
        assert_eq!(back.floating, l.floating, "before it is drawn");
        read(&mut dock, &mut back, &|_| Some(Rect::from_min_size(pos2(50.2, 60.0), vec2(300.0, 200.0))));
        assert_eq!(back.floating[0].rect, [50.0, 60.0, 300.0, 200.0], "moved by the user");
    }

    #[test]
    fn file_round_trip_is_exact() {
        let mut f = builtin("zmodeler").unwrap();
        f.name = "My ZModeler".into();
        f.keymap.changes.insert("view.quad".into(), vec!["Ctrl+Q".into()]);
        f.theme.colors.insert("accent".into(), "#102030".into());
        let (g, notes) = WorkspaceFile::parse(&f.text()).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(f, g);
        assert_eq!(f.text(), g.text());
    }

    #[test]
    fn bad_files_are_refused_in_plain_words() {
        assert!(WorkspaceFile::parse("{ \"format\": \"upfit-work").unwrap_err().contains("damaged"));
        assert!(WorkspaceFile::parse("{}").unwrap_err().contains("not an Upfit workspace"));
        let mut f = builtin("upfit").unwrap();
        f.version = 99;
        assert!(WorkspaceFile::parse(&f.text()).unwrap_err().contains("newer Upfit"));
        assert!(WorkspaceFile::parse(&" ".repeat(MAX_BYTES as usize + 1)).unwrap_err().contains("larger"));
        let mut deep = tabs(&["viewport"]);
        for _ in 0..40 {
            deep = lr(0.5, deep, tabs(&["scene"]));
        }
        f.version = 1;
        f.layout.dock = deep;
        assert!(WorkspaceFile::parse(&f.text()).unwrap_err().contains("deeply"));
    }

    #[test]
    fn unknown_double_and_missing_panels_are_repaired() {
        let mut f = builtin("upfit").unwrap();
        f.layout.dock = lr(7.0, tabs(&["scene", "warp_drive", "scene"]), tabs(&["properties"]));
        f.layout.hidden.clear();
        f.layout.views.views = vec!["sideways".into()];
        let notes = f.check().unwrap();
        assert_eq!(notes.iter().filter(|n| n.contains("skipped")).count(), 2, "{notes:?}");
        let names = f.layout.dock.names();
        assert_eq!(names, ["viewport", "scene", "properties"]);
        assert!(f.layout.hidden.iter().any(|h| h == "materials") && !f.layout.hidden.iter().any(|h| h == "mod_kits"));
        assert_eq!(f.layout.views.views, ViewsLayout::default().views);
        build(&f.layout);
    }

    /// A user's own workspace as 0.1.0-beta.1 wrote it: other name, accent, sizes, panels, a floating panel
    /// and a changed key. Every later version has to open it like this, without a word.
    #[test]
    fn a_workspace_of_the_first_beta_stays_as_it_was() {
        let text = include_str!("../fixtures/workspace_beta_1.json");
        let (f, notes) = WorkspaceFile::parse(text).unwrap();
        assert_eq!(notes, Vec::<String>::new());
        assert_eq!((f.name.as_str(), f.preset.as_str(), f.theme.id.as_str(), f.theme.density, f.theme.font_delta), ("Night shift", "zmodeler", "user-Rust", 0.9, 0.5));
        assert_eq!(f.theme.color("accent"), eframe::egui::Color32::from_rgb(0xC0, 0x39, 0x2B));
        assert_eq!(f.keymap.changes["view.grid"], ["J"]);
        assert_eq!((f.layout.dock.names()[..2].to_vec(), f.layout.floating[0].area.names()), (vec!["scene".to_string(), "notes".into()], vec!["health".to_string()]));
        assert!(!f.layout.livery && f.layout.hidden.iter().any(|h| h == "rig"));
        // nothing of the old file is missing in what is written now
        let (old, new) = (serde_json::from_str(text).unwrap(), serde_json::from_str(&f.text()).unwrap());
        assert!(crate::settings_file::unknown(&old, &new).is_null());
    }

    /// One value that cannot be read costs that value, not the workspace.
    #[test]
    fn a_bad_value_does_not_reset_the_workspace() {
        let mut f = builtin("zmodeler").unwrap();
        f.name = "Mine".into();
        f.theme.set("accent", eframe::egui::Color32::from_rgb(1, 2, 3));
        f.layout.dock = lr(0.3, tabs(&["scene"]), tabs(&["viewport", "notes"]));
        let whole: serde_json::Value = serde_json::from_str(&f.text()).unwrap();
        let read = |at: &str, bad: serde_json::Value| {
            let mut v = whole.clone();
            *v.pointer_mut(at).unwrap() = bad;
            WorkspaceFile::parse(&v.to_string()).unwrap()
        };
        for at in ["/theme/density", "/layout/labels", "/layout/views/active", "/navigation/orbit", "/keymap/preset", "/layout/floating"] {
            let (g, notes) = read(at, serde_json::json!({ "from": "another version" }));
            assert_eq!(notes.len(), 1, "{at}: {notes:?}");
            assert_eq!((g.name.as_str(), &g.layout.dock, g.theme.color("accent")), ("Mine", &f.layout.dock, f.theme.color("accent")), "{at}");
        }
        // an arrangement of a kind this Upfit does not know: the preset's, never a mixture, and the rest stays
        let (g, _) = read("/layout/dock", serde_json::json!({ "grid": { "cells": [] } }));
        assert_eq!((&g.layout.dock, g.name.as_str(), g.theme.color("accent")), (&builtin("zmodeler").unwrap().layout.dock, "Mine", f.theme.color("accent")));
        build(&g.layout);
    }

    /// An older Upfit gives a newer one its settings back.
    #[test]
    fn what_a_newer_version_wrote_goes_back_into_the_file() {
        let mut v: serde_json::Value = serde_json::from_str(&builtin("upfit").unwrap().text()).unwrap();
        v["later"] = serde_json::json!({ "x": [1, 2] });
        v["layout"]["minimap"] = true.into();
        v["keymap"]["changes"]["future.tool"] = serde_json::json!(["Ctrl+J"]);
        v["theme"]["colors"]["future"] = "#112233".into();
        let (mut f, notes) = WorkspaceFile::parse(&v.to_string()).unwrap();
        assert_eq!(notes.len(), 2, "{notes:?}");
        f.name = "Changed here".into();
        let out: serde_json::Value = serde_json::from_str(&f.text()).unwrap();
        for at in ["/later", "/layout/minimap", "/keymap/changes/future.tool", "/theme/colors/future"] {
            assert_eq!(out.pointer(at), v.pointer(at), "{at}");
        }
        assert_eq!(out["name"], "Changed here");
        let (g, notes) = WorkspaceFile::parse(&f.text()).unwrap();
        assert!(notes.is_empty(), "said once: {notes:?}");
        assert_eq!(g.text(), f.text());
    }

    #[test]
    fn a_newer_or_damaged_file_is_never_replaced_without_a_copy() {
        let p = crate::settings_file::tests::folder().join("workspace.json");
        let f = builtin("upfit").unwrap();
        let newer = f.text().replacen("\"version\": 1", "\"version\": 2", 1);
        for old in [newer.as_str(), "{ broken"] {
            std::fs::write(&p, old).unwrap();
            assert_eq!(WorkspaceFile::is_newer(&p), old == newer);
            f.save(&p).unwrap();
            f.save(&p).unwrap();
            assert_eq!(std::fs::read_to_string(&p).unwrap(), f.text());
        }
        let kept: std::collections::BTreeSet<String> = std::fs::read_dir(p.parent().unwrap()).unwrap().map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap()).collect();
        assert_eq!(kept, [newer, "{ broken".into(), f.text()].into());
    }

    #[test]
    fn files_without_a_version_are_migrated() {
        let t = r#"{"format":"upfit-workspace","layout":{"toolbars":false}}"#;
        let (f, _) = WorkspaceFile::parse(t).unwrap();
        assert_eq!((f.version, f.layout.view_rows, f.name.as_str(), f.preset.as_str()), (1, false, "Workspace", "upfit"));
        assert_eq!(f.layout.dock, Layout::default().dock);
    }

    /// A workspace the build before the preset rebuild wrote (its ZModeler preset with
    /// another active view). The user's own arrangement stays; the new settings take the old behaviour.
    #[test]
    fn a_workspace_from_before_report_103_loads() {
        let (f, notes) = WorkspaceFile::parse(include_str!("../fixtures/workspace_before_103.json")).unwrap();
        assert!(notes.iter().all(|n| !n.contains("skipped")), "{notes:?}");
        let l = &f.layout;
        assert_eq!((f.preset.as_str(), l.views.quad, l.views.active), ("zmodeler", true, 0));
        assert_eq!(l.views.views[..4], ["front", "left", "uv", "persp"]);
        assert_eq!(crate::views::tree_from(l.views.tree.clone(), l.views.pair, l.views.split), ViewTree::cross([0.5, 0.5]));
        assert!(l.dock.names().iter().any(|n| n == "scene") && l.views.floats.is_empty());
        assert_eq!((l.lods_right, l.lod_rows, l.compound_lods, l.livery), (false, true, false, true));
        assert_ne!(*l, builtin("zmodeler").unwrap().layout);
        build(l);
    }

    #[test]
    fn the_presets_start_as_the_tools_do() {
        let z = builtin("zmodeler").unwrap().layout;
        assert_eq!(z.views.views[..4], ["front", "left", "uv", "persp"]);
        assert!(z.views.quad && z.lods_right && !z.lod_rows && z.compound_lods && z.shelf);
        for (id, compound, labels) in [("upfit", false, "both"), ("zmodeler", true, "icons"), ("blender", true, "icons"), ("sirens", false, "both"), ("compact", false, "both")] {
            let l = builtin(id).unwrap().layout;
            assert_eq!((l.compound_lods, l.labels.as_str(), l.livery), (compound, labels, true), "{id}");
        }
        let b = builtin("blender").unwrap().layout;
        assert!(!b.views.quad && b.props_strip && b.header && b.shelf && !b.sidebar);
    }

    #[test]
    fn a_requested_panel_finds_a_place_in_any_layout() {
        for (id, _, _) in BUILTIN {
            let mut d = build(&builtin(id).unwrap().layout);
            insert_near(&mut d, Tab::AddonPanel(3));
            assert!(d.find_tab(&Tab::AddonPanel(3)).is_some(), "{id}");
        }
        let mut d = DockState::new(vec![Tab::Viewport]);
        insert_near(&mut d, Tab::ModKits);
        assert!(d.find_tab(&Tab::ModKits).is_some() && d.find_tab(&Tab::Viewport).is_some());
    }

    #[test]
    fn workspace_names_stay_inside_the_folder() {
        assert_eq!(file_for("..\\..\\evil/x").parent(), Some(dir().as_path()));
    }
}
