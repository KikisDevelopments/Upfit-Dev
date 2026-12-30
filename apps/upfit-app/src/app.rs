//! Application shell: menu bar, dock layout (Scene / Viewport / Properties+Materials), status bar,
//! viewport input + automation (screenshots, benchmark).

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, UiBuilder, Vec2};
use eframe::egui_wgpu;
use egui_dock::{DockArea, DockState, TabViewer};
use glam::Vec3;

use crate::camera::Camera;
use crate::renderer::{DrawState, FrameParams, GpuScene};
use crate::scene::{load_any, LodFilter, LodTag, MatKind, PaintPreview, Scene};
use upfit_scene::edit::{History, SceneEdit};
use crate::theme::{self, ACCENT, BG_DARK, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::Args;
use crate::theme::{card, section};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Scene,
    /// Levels of detail and the selected compound (ZModeler's Structure tab).
    Structure,
    Viewport,
    Properties,
    Materials,
    Preflight,
    VertexPaint,
    /// Rig panel: bones, dummies, hierarchy rules.
    Rig,
    /// Collision panel: [COL] surfaces, generation, findings.
    Collision,
    /// Vehicle metadata forms.
    Meta,
    /// Package + install/launch/verdict.
    Export,
    /// Lighting: carcols siren + light setting, siren preview, siren numbering.
    Lighting,
    /// Asset Library browser.
    Library,
    /// Siren pattern paint grid, bottom dock.
    SirenGrid,
    /// Model health panel, bottom dock next to Preflight.
    Health,
    /// Auto-LOD panel, bottom dock next to Health.
    Lods,
    /// Add-ons forms / checks / export preview / preview states, bottom dock.
    Addons,
    /// Mesh operations + numeric transform, left column under the Scene tree.
    Modify,
    /// The UV editor as its own tab (bottom dock; drag it out / maximise it).
    Uv,
    /// Mod kits (carcols Kits) builder; bottom dock next to Preflight (the right
    /// dock's tab strip is full at 1920 px: Export would scroll out of sight).
    ModKits,
    /// The status lines so far (ZModeler's Messages pane).
    Messages,
    /// The project's notes and to-do list.
    Notes,
    /// The panel of a scriptable add-on (slot number, see `addon_tools`); exists only
    /// while it is open.
    AddonPanel(u16),
}

/// Models of *File > Open sample*: the folder in `UPFIT_SAMPLES_DIR`, else `samples/` of a source folder. Upfit ships
/// no sample, so for everybody else the list is empty and the menu is not there. Read once.
fn sample_files() -> &'static [PathBuf] {
    static FILES: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();
    FILES.get_or_init(|| {
        let dir = std::env::var_os("UPFIT_SAMPLES_DIR").map(PathBuf::from).or_else(|| crate::export_panel::dev_root().map(|r| r.join("samples")));
        let model = |p: &PathBuf| p.extension().is_some_and(|e| ["z3d", "glb"].iter().any(|x| e.eq_ignore_ascii_case(x)));
        let mut v: Vec<PathBuf> = dir.and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path()).filter(model).collect();
        v.sort();
        v
    })
}

type LoadResult = anyhow::Result<(Scene, GpuScene)>;

/// `--addons-dock right` (layout test): the Add-ons tab in the ~500 pt right dock.
fn addons_right(dock: &mut DockState<Tab>) {
    if let (Some(a), Some(p)) = (dock.find_tab(&Tab::Addons), dock.find_tab(&Tab::Properties)) {
        let _ = dock.remove_tab(a);
        let surf = dock.main_surface_mut();
        if let Some(leaf) = surf[p.node].get_leaf_mut() {
            leaf.tabs.push(Tab::Addons);
        }
    }
}

/// Bottom-dock height while the Siren pattern tab is active (viewport share of the centre
/// column): the 32-row grid needs ~600 px at 1920x1080; other bottom tabs keep 0.62.
const GRID_SPLIT: f32 = 0.40;
const NORMAL_SPLIT: f32 = 0.62;
/// Views' share of the height in the side-by-side Edit UV layout.
const UV_SPLIT: f32 = 0.80;

/// The workspace to start with, whether changes are written to the settings folder, and whether the views have to
/// follow it too (they come from a file of their own).
fn start_workspace(st: &mut State) -> (crate::layout::WorkspaceFile, bool, bool) {
    use crate::layout::{self, WorkspaceFile};
    let a = &st.args;
    let scripted = a.window_shot.is_some() || a.screenshot.is_some() || !a.ui_script.is_empty() || a.bench.is_some();
    let keep = !scripted || std::env::var_os("UPFIT_CONFIG_DIR").is_some();
    let default = layout::builtin("upfit").unwrap();
    if keep {
        st.ws.saved = layout::saved();
    }
    if a.safe_workspace {
        st.ws.notice = Some("Safe start: the Upfit workspace is shown and your saved one was not loaded. It is replaced as soon as you change the workspace; close Upfit now to keep it.".into());
        return (default, keep, false);
    }
    if let Some(w) = a.workspace.clone() {
        if let Some(f) = layout::builtin(&w.to_ascii_lowercase()) {
            return (f, keep, true);
        }
        let p = layout::file_for(&w);
        if p.is_file() {
            let f = WorkspaceFile::load_kept(&p, "The saved workspace").map(|f| WorkspaceFile { custom: true, ..f });
            return (f.unwrap_or(default), keep, true);
        }
        st.ws.notice = Some(format!("There is no workspace called {w:?}. Upfit started with its own workspace."));
        return (default, keep, true);
    }
    let p = layout::current_path();
    if keep && WorkspaceFile::is_newer(&p) {
        // left alone, so that the newer Upfit finds it as it was
        st.ws.notice = Some("Your saved workspace was made by a newer Upfit, and this one cannot read it. It stays as it is. Upfit started with its own workspace and does not save changes to it.".into());
        return (default, false, false);
    }
    let Some(f) = keep.then(|| WorkspaceFile::load_kept(&p, "Your saved workspace")).flatten() else { return (default, keep, false) };
    // the views on screen are those of view_settings.json, so they decide whether the user changed something
    let mut g = WorkspaceFile { layout: layout::Layout { views: crate::views::as_kept(st), ..f.layout.clone() }, ..f.clone() };
    use crate::preset_rev::Settled;
    let settled = crate::preset_rev::settle(&mut g);
    if settled == Settled::Kept {
        return (WorkspaceFile { custom: g.custom, based_on: g.based_on, ..f }, keep, false);
    }
    // on the disk first: the views are written next, and one without the other would look like a change of the user
    if let Err(e) = g.save(&p) {
        log::warn!("the workspace stays as it was: {e}");
        return (f, keep, false);
    }
    match settled {
        Settled::Tell(text) => {
            st.ws.notice = Some(text);
            (g, keep, false)
        }
        _ => (g, keep, true),
    }
}

/// Everything of a workspace except the dock and the views.
fn set_workspace(st: &mut State, ctx: &egui::Context, f: &crate::layout::WorkspaceFile) {
    let (km, _) = crate::keys::Keymap::from_file(&f.keymap);
    crate::keys::install(&km);
    let w = &mut st.ws;
    w.keymap = km;
    w.name = f.name.clone();
    w.preset = f.preset.clone();
    w.nav = f.navigation.clone();
    w.layout = f.layout.clone();
    w.theme = f.theme.clone();
    w.unknown = f.unknown.clone();
    w.custom = f.custom;
    w.based_on = f.based_on.clone();
    w.as_written = f.as_written.clone();
    w.max_area = false;
    w.temp_level = None;
    w.prefs.capture = None;
    crate::camera::set_close(matches!(f.preset.as_str(), "upfit" | "zmodeler" | "blender"));
    set_theme(st, ctx);
}

fn set_theme(st: &mut State, ctx: &egui::Context) {
    theme::install(ctx, &st.ws.theme);
    if st.ws.theme.ui_scale != st.ws.zoom {
        st.ws.zoom = st.ws.theme.ui_scale;
        ctx.set_zoom_factor(st.args.ui_scale.unwrap_or(1.0) * st.ws.zoom);
    }
    st.draws_dirty = true;
    st.viewport_dirty = true;
}

/// Set the share of the split that has the views on top.
fn under_views_share(a: &mut crate::layout::Area, share: f32) {
    use crate::layout::Area;
    match a {
        Area::Tabs { .. } => {}
        Area::TopBottom { at, a, b } => {
            if matches!(&**a, Area::Tabs { tabs, .. } if tabs.iter().any(|t| t == "viewport")) {
                *at = share;
            }
            under_views_share(a, share);
            under_views_share(b, share);
        }
        Area::LeftRight { a, b, .. } => {
            under_views_share(a, share);
            under_views_share(b, share);
        }
    }
}

#[derive(Default)]
struct Bench {
    start: Option<Instant>,
    last: Option<Instant>,
    intervals: Vec<f64>,
    render_ms: Vec<f64>,
    ui_ms: Vec<f64>,
}

enum Auto {
    Idle,
    /// waiting N frames after load before capturing
    Settle(u32),
    WindowShot,
    Done(u32),
}

pub struct State {
    pub args: Args,
    pub rs: egui_wgpu::RenderState,
    /// made when the editor first needs it
    pub renderer: crate::renderer::lazy::Lazy,
    pub scene: Option<Scene>,
    loading: Option<(PathBuf, Receiver<LoadResult>, Instant)>,
    /// (stage, fraction) reported by the loader thread
    progress: Arc<Mutex<(String, f32)>>,
    pub lod: LodFilter,
    pub sel_material: Option<usize>,
    /// frames left to keep scrolling the Materials panel to the selected material
    pub scroll_to_material: u8,
    pub vertex_colors: bool,
    pub textures_on: bool,
    pub thumbs: Vec<(usize, egui::TextureId)>,
    pub visible_tris: u32,
    pub mat_filter: String,
    pub cam: Camera,
    pub selected: Option<usize>,
    pub isolate: bool,
    pub glow: bool,
    pub grid: bool,
    pub hidden: Vec<bool>,
    pub sel_mask: Vec<bool>,
    pub vis: Vec<bool>,
    /// effective Disabled flag per node (drawn dimmed, never picked)
    pub disabled: Vec<bool>,
    /// Open .yft / Import / Export OBJ dialogs, import reports
    pub import: crate::import_ui::ImportUi,
    /// Mod kits panel, wizard, mod-shop preview
    pub modkit: crate::modkit_ui::ModKitUi,
    /// reference images (strips, handles, calibration, list window)
    pub refimg: crate::refimage_ui::RefUi,
    /// checks section in Preflight + Checks settings window
    pub checks: crate::checks_ui::ChecksUi,
    /// instance markers, make unique / replace, shared-shape dialog
    pub inst: crate::instance_ui::InstUi,
    /// right-click menu in the views
    pub vmenu: crate::view_menu::ViewMenu,
    /// View > Detail maps (normal + specular maps in the viewport; on by default)
    pub detail_maps: bool,
    /// AO bake dialog, worker, preview
    pub bake: crate::bake_ui::BakeUi,
    /// cancel flag of the running load (an import can be cancelled)
    pub load_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Create group (primitives, polygon tool), circle / lasso select, patch tools
    pub create: crate::create_ui::CreateUi,
    pub lasso: crate::lasso::LassoUi,
    pub patch: crate::patch_ui::PatchUi,
    pub expanded: HashSet<usize>,
    pub filter: String,
    pub scroll_to_selected: bool,
    pub viewport_dirty: bool,
    pub draws_dirty: bool,
    pub frame_all_pending: bool,
    pub frame_sel_pending: bool,
    pub status: String,
    pub recent: Vec<PathBuf>,
    pub viewport_rect: Rect,
    pub props_tab_request: Option<Tab>,
    pub frame_material_pending: Option<usize>,
    pub preflight: crate::preflight::Preflight,
    /// Undo/redo stack of document edits (Materials editor today; every future tool).
    pub history: History,
    /// Multi-selection of materials (contains `sel_material`, the primary).
    pub sel_mats: BTreeSet<usize>,
    pub paint_preview: PaintPreview,
    pub editor: crate::materials_editor::EditorUi,
    /// Project folder the document was opened from / last saved to.
    pub project_dir: Option<PathBuf>,
    /// Tint the selected material's geometry in the viewport (off = see the material preview).
    pub mat_highlight: bool,
    /// Vertex paint tool + channel view state.
    pub vpaint: crate::vertex_paint::VertexPaint,
    /// Viewport: draw bones (parent->child lines) and dummies (axis crosses).
    pub show_bones: bool,
    /// Rig panel state (cached rig + findings, name buffer, gizmo drag).
    pub rig: crate::bones_panel::RigUi,
    /// Collision panel + overlay state.
    pub col: crate::collision_panel::ColUi,
    /// Meta panel state.
    pub meta: crate::meta_panel::MetaUi,
    /// Export panel state.
    pub export: crate::export_panel::ExportUi,
    /// Lighting tab state: siren editor, playback, light-preview toggles.
    pub lighting: crate::lighting_panel::LightingUi,
    /// Asset Library tab state.
    pub library: crate::library_panel::LibraryUi,
    /// Model health panel state.
    pub health: crate::health_panel::HealthUi,
    /// Batch export dialog state.
    pub batch: crate::batch_dialog::BatchUi,
    /// "may this add-on ship scripts?"
    pub scripts: crate::scripts_ui::ScriptsUi,
    /// Auto-LOD panel state.
    pub lods: crate::lod_panel::LodUi,
    /// Add-ons manager + forms state.
    pub addons: crate::addons_ui::AddonsUi,
    /// Scriptable add-ons: panels, commands, viewport marks, findings.
    pub tools: crate::addon_tools::ToolsUi,
    /// Viewport selection (object/polygon mode, faces per node).
    pub selection: crate::selection::Selection,
    /// Faces hidden in the viewport (session only, never saved).
    pub hidden_faces: crate::selection::FaceMap,
    pub rect_rule: crate::selection::RectRule,
    /// Rectangle-select drag start (screen points).
    pub rect_start: Option<Pos2>,
    /// Sub-mesh layout signature of the document (face edits / their undo re-flatten draws).
    pub layout_sig: u64,
    /// The next layout change keeps the face selection (assign remaps it itself).
    pub keep_faces_once: bool,
    /// Sub-object selection levels: topology cache, hover, select-through.
    pub sub: crate::subsel::SubSelUi,
    /// Move / rotate / scale gizmo on the sub-selection.
    pub gizmo: crate::mesh_gizmo::GizmoUi,
    /// Feedback after mesh edits: stale LODs, touched collision.
    pub mesh_fb: crate::mesh_edit::MeshFeedback,
    /// Modify panel state.
    pub modify: crate::modify_panel::ModifyUi,
    /// Selected mode (SEL) + viewport tool + armed operation.
    pub selmode: crate::selected_mode::SelModeUi,
    /// Free-floating pivot helper.
    pub pivot: crate::pivot_helper::PivotHelper,
    /// Local axis tools.
    pub axis: crate::local_axis::LocalAxisUi,
    /// Number sirens window + facing compass.
    pub sirnum: crate::siren_number_ui::SirenNumUi,
    /// Orthographic views + four-view split.
    pub views: crate::views::Views,
    /// Workspace: keymap, navigation style, layout, theme.
    pub ws: crate::workspace::Workspace,
    /// G / R / S / E and tool drags on objects.
    pub modal: crate::modal::ModalUi,
    /// Object copy / convert dialog state.
    pub copy: crate::copy_ui::CopyUi,
    pub compare: crate::compare_ui::CompareUi,
    pub door: crate::door_ui::DoorUi,
    pub template: crate::template_ui::TemplateUi,
    /// UV editor.
    pub uv: crate::uv_editor::UvUi,
    /// (old -> new node map, nodes before, nodes after) of the edit just applied,
    /// from the core's `EditChanges`; consumed by the sub-selection cache
    pub last_changes: Option<(Vec<Option<usize>>, usize, usize)>,
    /// the render scene was rebuilt from the document during this edit's refresh
    /// (its node list is already the new one: a rig remap must not be applied on top)
    pub render_rebuilt: bool,
    /// Open project (journal-on-edit: every document edit is journaled immediately).
    pub project: Option<upfit_project::Project>,
    /// The journal could not mirror an edit: the next save rewrites the project scene.
    pub project_diverged: bool,
    /// notes, checklist, "Where you left off"
    pub notes: crate::notes_ui::NotesUi,
    /// the "Upfit Check" window
    pub verify: crate::verify_ui::VerifyUi,
    /// start screen, which screen is shown, recent files
    pub launcher: crate::launcher::LauncherUi,
    /// round 185: "Open file…" in the empty view was pressed; only the app has the file dialog
    pub open_asked: bool,
    pub presence: crate::presence::PresenceUi,
    /// walk navigation
    pub walk: crate::walk_ui::WalkUi,
    pub updates: crate::updates::UpdatesUi,
    /// round 204: the set-up at the first start and the guides
    pub onboarding: crate::onboarding::Onboarding,
    pub window_title: String,
    last_render_ms: f64,
    renders: u64,
    /// UI frame timestamps while a load is in flight (responsiveness proof)
    load_frames: Vec<Instant>,
}

pub struct UpfitApp {
    surface: crate::surface_guard::Guard,
    dock: DockState<Tab>,
    st: State,
    auto: Auto,
    bench: Option<Bench>,
    log: Vec<String>,
    shot_slot: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<egui::ColorImage>>>>,
    /// Bottom split fraction per mode [other tab, Siren pattern tab, Edit UV layout] and the
    /// current mode (third mode).
    split: [f32; 3],
    grid_mode: u8,
    /// write the workspace to the settings folder (off in scripted runs without one)
    keep_workspace: bool,
    /// the dock was drawn since the workspace was last changed
    dock_drawn: bool,
}

impl UpfitApp {
    pub fn new(cc: &eframe::CreationContext<'_>, args: Args) -> Self {
        theme::apply(&cc.egui_ctx);
        cc.egui_ctx.add_plugin(crate::view_window::Keys);
        if let Some(z) = args.ui_scale {
            cc.egui_ctx.set_zoom_factor(z);
        }
        let rs = cc.wgpu_render_state.clone().expect("eframe must run with the wgpu renderer");
        let surface = crate::surface_guard::install(&rs.device, &rs.queue);
        let info = rs.adapter.get_info();
        let renderer = crate::renderer::lazy::Lazy::new(rs.clone());
        let mut st = State {
            args: args.clone(),
            rs,
            renderer,
            scene: None,
            loading: None,
            progress: Arc::new(Mutex::new((String::new(), 0.0))),
            lod: args.lod.as_deref().and_then(LodFilter::parse).unwrap_or(LodFilter::L(0)),
            sel_material: None,
            scroll_to_material: 0,
            vertex_colors: args.vertex_colors,
            textures_on: !args.no_textures,
            thumbs: vec![],
            visible_tris: 0,
            mat_filter: String::new(),
            cam: Camera::default(),
            selected: None,
            isolate: false,
            glow: true,
            grid: true,
            hidden: vec![],
            sel_mask: vec![],
            vis: vec![],
            disabled: vec![],
            create: Default::default(),
            walk: Default::default(),
            import: Default::default(),
            modkit: Default::default(),
            refimg: Default::default(),
            checks: Default::default(),
            inst: Default::default(),
            vmenu: Default::default(),
            detail_maps: !matches!(args.detail_maps.as_deref(), Some("off")),
            bake: Default::default(),
            load_cancel: None,
            lasso: Default::default(),
            patch: Default::default(),
            expanded: HashSet::new(),
            filter: String::new(),
            scroll_to_selected: false,
            viewport_dirty: true,
            draws_dirty: false,
            frame_all_pending: false,
            frame_sel_pending: false,
            status: String::new(),
            recent: vec![],
            viewport_rect: Rect::NOTHING,
            props_tab_request: None,
            frame_material_pending: None,
            preflight: Default::default(),
            history: History::new(),
            sel_mats: BTreeSet::new(),
            paint_preview: PaintPreview::default(),
            editor: Default::default(),
            project_dir: None,
            mat_highlight: !args.no_mat_highlight,
            vpaint: Default::default(),
            show_bones: args.show_bones,
            rig: Default::default(),
            col: Default::default(),
            meta: Default::default(),
            export: Default::default(),
            lighting: Default::default(),
            library: Default::default(),
            health: Default::default(),
            batch: Default::default(),
            scripts: Default::default(),
            lods: Default::default(),
            addons: Default::default(),
            tools: Default::default(),
            selection: Default::default(),
            hidden_faces: Default::default(),
            rect_rule: Default::default(),
            rect_start: None,
            layout_sig: 0,
            keep_faces_once: false,
            sub: Default::default(),
            gizmo: Default::default(),
            mesh_fb: Default::default(),
            modify: Default::default(),
            selmode: Default::default(),
            pivot: Default::default(),
            axis: Default::default(),
            sirnum: Default::default(),
            views: Default::default(),
            ws: Default::default(),
            modal: Default::default(),
            copy: Default::default(),
            compare: Default::default(),
            door: Default::default(),
            template: Default::default(),
            uv: Default::default(),
            last_changes: None,
            render_rebuilt: false,
            project: None,
            project_diverged: false,
            notes: Default::default(),
            verify: Default::default(),
            launcher: Default::default(),
            open_asked: false,
            presence: Default::default(),
            updates: Default::default(),
            onboarding: crate::onboarding::Onboarding::new(),
            window_title: String::new(),
            last_render_ms: 0.0,
            renders: 0,
            load_frames: vec![],
        };
        crate::modify_panel::set_ctx(&mut st, &cc.egui_ctx);
        let scripted = args.window_shot.is_some() || args.screenshot.is_some() || !args.ui_script.is_empty() || args.bench.is_some();
        if !scripted || std::env::var_os("UPFIT_CONFIG_DIR").is_some() {
            crate::settings_file::repair_shared(&args.addon_root.clone().unwrap_or_else(upfit_export::game::addons_dir));
        }
        crate::selected_mode::init(&mut st);
        let (screen, _) = crate::launcher::starts_on(&args.given, args.check, st.launcher.start);
        // the editor makes its renderer now, as always; the other screens never do
        let bc = if screen == crate::launcher::Screen::Editor { st.renderer.bc_supported } else { st.rs.device.features().contains(eframe::wgpu::Features::TEXTURE_COMPRESSION_BC) && std::env::var_os("UPFIT_NO_BC").is_none() };
        st.status = format!(
            "Ready · {} ({:?}) · BC textures {}",
            info.name,
            info.backend,
            if bc { "native" } else { "CPU-decoded" }
        );
        crate::views::init(&mut st);
        let (start, keep_workspace, set_views) = start_workspace(&mut st);
        let mut dock = crate::layout::build(&start.layout);
        set_workspace(&mut st, &cc.egui_ctx, &start);
        if set_views {
            crate::views::from_layout(&mut st, &start.layout.views);
        }
        crate::views::apply_args(&mut st);
        crate::launcher::init(&mut st, &cc.egui_ctx);
        crate::updates::init(&mut st, &cc.egui_ctx);
        crate::onboarding::init(&mut st);
        let lib_log = crate::library_panel::startup(&mut st, &cc.egui_ctx);
        if let Some(p) = &args.open {
            st.open(&cc.egui_ctx, p.clone());
        }
        if args.tab.as_deref() == Some("materials") {
            if let Some(t) = dock.find_tab(&Tab::Materials) {
                let _ = dock.set_active_tab(t);
            }
        }
        if args.tab.as_deref() == Some("collision") {
            if let Some(t) = dock.find_tab(&Tab::Collision) {
                let _ = dock.set_active_tab(t);
            }
        }
        if args.tab.as_deref() == Some("rig") {
            if let Some(t) = dock.find_tab(&Tab::Rig) {
                let _ = dock.set_active_tab(t);
            }
        }
        if args.addons_dock.as_deref() == Some("right") {
            addons_right(&mut dock);
        }
        for (name, tab) in [("meta", Tab::Meta), ("export", Tab::Export), ("lighting", Tab::Lighting), ("library", Tab::Library), ("health", Tab::Health), ("preflight", Tab::Preflight), ("lods", Tab::Lods), ("addons", Tab::Addons), ("modkits", Tab::ModKits)] {
            if args.tab.as_deref() == Some(name) {
                if let Some(t) = dock.find_tab(&tab) {
                    let _ = dock.set_active_tab(t);
                }
            }
        }
        if matches!(args.tab.as_deref(), Some("vpaint" | "vertex-paint")) {
            if let Some(t) = dock.find_tab(&Tab::VertexPaint) {
                let _ = dock.set_active_tab(t);
            }
        }
        if matches!(args.tab.as_deref(), Some("siren-grid" | "siren-pattern" | "grid")) {
            for tab in [Tab::Lighting, Tab::SirenGrid] {
                if let Some(t) = dock.find_tab(&tab) {
                    let _ = dock.set_active_tab(t);
                }
            }
        }
        if let Some(files) = &args.validate {
            st.preflight.run_files(&cc.egui_ctx, files.clone());
        }
        let bench = args.bench.map(|_| Bench::default());
        let mut log: Vec<String> = lib_log.into_iter().map(|l| format!("library: {l}")).collect();
        log.extend(crate::batch_dialog::apply_cli(&mut st).into_iter().map(|l| format!("batch: {l}")));
        log.push(format!(
            "adapter: {} / {:?} / driver {} {} / TEXTURE_COMPRESSION_BC {}",
            info.name, info.backend, info.driver, info.driver_info, bc
        ));
        Self { surface, dock, st, auto: Auto::Idle, bench, log, shot_slot: Default::default(), split: [NORMAL_SPLIT, GRID_SPLIT, UV_SPLIT], grid_mode: 0, keep_workspace, dock_drawn: false }
    }

    /// Enlarge the bottom dock while the Siren pattern tab is the active bottom tab (and give
    /// the user's own split back when another tab is picked). Each mode remembers its fraction.
    /// A third mode while the side-by-side Edit UV layout is shown: the views get
    /// most of the height (the UV pane was squeezed by the half-height bottom dock).
    fn sync_grid_split(&mut self) {
        let Some(path) = self.dock.find_tab(&Tab::SirenGrid) else { return };
        if path.surface != egui_dock::SurfaceIndex::main() {
            return;
        }
        // the Health tab shares the taller split when it sits in the same leaf
        let health = self.dock.find_tab(&Tab::Health).filter(|h| h.surface == path.surface && h.node == path.node);
        // so does the Add-ons tab (ELS / DLS forms with 12-row tables)
        let addons = self.dock.find_tab(&Tab::Addons).filter(|h| h.surface == path.surface && h.node == path.node);
        let uv_pair = self.st.views.quad && self.st.views.is_pair() && crate::views::PAIR.iter().any(|&i| self.st.views.panes[i].kind == crate::views::ViewKind::Uv);
        let surf = self.dock.main_surface_mut();
        let active = surf[path.node].get_leaf().map(|l| l.active == path.tab || health.is_some_and(|h| l.active == h.tab) || addons.is_some_and(|h| l.active == h.tab)).unwrap_or(false);
        // only while it sits right under the views (other workspaces dock it elsewhere)
        let under_views = path.node.parent().is_some_and(|p| surf[p.left()].get_leaf().is_some_and(|l| l.tabs.contains(&Tab::Viewport)));
        let mode: u8 = if active {
            1
        } else if uv_pair {
            2
        } else {
            0
        };
        if mode == self.grid_mode || !path.node.is_right() || !under_views {
            self.grid_mode = mode;
            return;
        }
        let Some(parent) = path.node.parent() else { return };
        if let egui_dock::Node::Vertical(split) = &mut surf[parent] {
            self.split[self.grid_mode as usize] = split.fraction;
            split.fraction = self.split[mode as usize];
        }
        self.grid_mode = mode;
    }

    fn logln(&mut self, s: String) {
        println!("{s}");
        self.log.push(s);
    }
}

impl State {
    pub fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.launcher.screen = crate::launcher::Screen::Editor;
        // GTA V vehicles (.yft) and generic models go through the import dialog
        // (file list / options / report); .z3d, .glb samples and projects load directly
        // with a model open, a .z3d or a project can also be merged into it: that window asks
        if crate::import_ui::wants_dialog(&path) || crate::import_ui::asks(self, &path) {
            crate::import_ui::begin(self, path, crate::import_ui::Origin::Open);
            return;
        }
        self.open_new(ctx, path);
    }

    /// Open in place of the open model; asks first when that would lose changes.
    pub fn open_new(&mut self, ctx: &egui::Context, path: PathBuf) {
        if crate::import_ui::may_replace(self, crate::import_ui::After::Open(path.clone())) {
            self.open_now(ctx, path);
        }
    }

    /// Open in place of the open model, without a question.
    pub fn open_now(&mut self, ctx: &egui::Context, path: PathBuf) {
        let bc = self.renderer.uploader().bc;
        let p = path.clone();
        self.open_with(ctx, path, Box::new(move |report| load_any(&p, bc, report)), None);
    }

    /// Load a render scene on the worker thread with `loader` (progress + optional
    /// cancel flag), then hand it to the normal "file loaded" path ([`State::poll_loading`]).
    pub fn open_with(&mut self, ctx: &egui::Context, path: PathBuf, loader: Box<dyn FnOnce(&(dyn Fn(&str, f32) + Sync)) -> anyhow::Result<Scene> + Send>, cancel: Option<Arc<std::sync::atomic::AtomicBool>>) {
        if self.loading.is_some() {
            self.status = "Already loading a file…".into();
            return;
        }
        self.load_cancel = cancel;
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        let up = self.renderer.uploader();
        let progress = self.progress.clone();
        *progress.lock().unwrap() = ("Starting".into(), 0.0);
        std::thread::Builder::new()
            .name("upfit-loader".into())
            .spawn(move || {
                let report = |stage: &str, f: f32| {
                    *progress.lock().unwrap() = (stage.to_string(), f);
                    ctx2.request_repaint();
                };
                let r = loader(&report).map(|mut scene| {
                    report("Uploading to GPU", 0.9);
                    let gs = up.upload(&mut scene);
                    (scene, gs)
                });
                let _ = tx.send(r);
                ctx2.request_repaint();
            })
            .expect("spawn loader thread");
        self.status = format!("Loading {}…", path.display());
        self.loading = Some((path, rx, Instant::now()));
    }

    pub fn progress(&self) -> Option<(String, f32)> {
        self.loading.as_ref().map(|_| self.progress.lock().unwrap().clone())
    }

    fn poll_loading(&mut self) -> bool {
        let Some((path, rx, t0)) = &self.loading else { return false };
        match rx.try_recv() {
            Ok(Ok((mut scene, gs))) => {
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                let tl = Instant::now();
                let up = gs.stats.clone();
                let old = std::mem::take(&mut self.thumbs);
                self.renderer.free_thumbnails(&self.rs, &old);
                self.renderer.set_scene(Some(gs));
                self.thumbs = self.renderer.register_thumbnails(&self.rs);
                let stages: Vec<String> = scene.timings.iter().map(|(k, v)| format!("{k} {v:.0}")).collect();
                log::info!(
                    "Loaded {} in {:.0} ms · {} · GPU upload {:.0} ms ({} textures, {} BC native, {:.1} MB tex + {:.1} MB geo)",
                    scene.file_name,
                    ms,
                    stages.join(" · "),
                    up.ms,
                    up.textures,
                    up.bc_native,
                    up.texture_bytes as f64 / 1048576.0,
                    up.geometry_bytes as f64 / 1048576.0,
                );
                self.status = format!("Opened {}", scene.file_name);
                let path = path.clone();
                // the project that was open keeps where it was left
                crate::notes_ui::leave(self);
                self.recent.retain(|r| r != &path);
                self.recent.insert(0, path);
                self.recent.truncate(8);
                let p = self.recent[0].clone();
                crate::launcher::opened(self, &p);
                let n = scene.nodes.len();
                self.hidden = vec![false; n];
                self.selected = None;
                self.sel_material = None;
                self.expanded.clear();
                // expand roots + the first couple of levels
                for &r in &scene.roots {
                    self.expanded.insert(r);
                    for &c in &scene.nodes[r].children {
                        self.expanded.insert(c);
                        if let Some(&g) = scene.nodes[c].children.first() {
                            self.expanded.insert(g);
                        }
                    }
                }
                self.cam = Camera::default();
                self.history.clear();
                self.selection.clear();
                self.hidden_faces.clear();
                self.project_diverged = false;
                self.project = scene.project.take();
                self.layout_sig = scene.doc.as_ref().map(crate::selection_ui::layout_signature).unwrap_or(0);
                if scene.journal_replayed > 0 {
                    let n = scene.journal_replayed;
                    self.status = format!("Brought back {n} unsaved change{} from last time · {}", if n == 1 { "" } else { "s" }, self.status);
                }
                self.sel_mats.clear();
                self.editor = Default::default();
                self.project_dir = (scene.source == "project").then(|| self.recent[0].clone());
                self.scene = Some(scene);
                // every pane gets a fresh camera and frames the new scene
                crate::views::on_scene_loaded(self);
                crate::uv_editor::on_scene_loaded(self);
                // the render scene matches this document's node -> mesh mapping
                crate::instance_ui::render_synced(self);
                self.recompute_masks();
                crate::vertex_paint::on_scene_loaded(self);
                // build sub-object topology in the background right away
                crate::subsel::invalidate(self);
                self.frame_all_pending = true;
                self.loading = None;
                self.load_cancel = None;
                let _ = tl;
                // an opened .yft / imported model: unsaved new project + report
                crate::import_ui::after_load(self);
                crate::notes_ui::on_loaded(self);
                true
            }
            Ok(Err(e)) => {
                self.status = format!("Could not open {}: {e:#}", path.file_name().unwrap_or(path.as_os_str()).to_string_lossy());
                log::error!("{}", self.status);
                self.loading = None;
                self.load_cancel = None;
                crate::import_ui::load_failed(self, &format!("{e:#}"));
                false
            }
            Err(_) => false,
        }
    }

    pub fn recompute_masks(&mut self) {
        let Some(s) = &self.scene else { return };
        let n = s.nodes.len();
        self.sel_mask = vec![false; n];
        let object_mode = self.selection.mode == crate::selection::SelectMode::Object;
        // vertex / edge / element levels draw their own selection; the edited
        // object is not tinted (the tint would hide the dots and the soft gradient)
        let tint_selected = !matches!(self.selection.mode, crate::selection::SelectMode::Vertex | crate::selection::SelectMode::Edge | crate::selection::SelectMode::Element);
        for sel in self.selected.filter(|_| tint_selected).into_iter().chain(self.selection.nodes.iter().copied().filter(|_| object_mode)) {
            if sel < n {
                for i in s.subtree(sel) {
                    self.sel_mask[i] = true;
                }
            }
        }
        self.vis = vec![true; n];
        let lod = self.lod;
        let mut stack: Vec<(usize, bool)> = s.roots.iter().map(|r| (*r, true)).collect();
        while let Some((i, pv)) = stack.pop() {
            let v = pv && !self.hidden[i] && !crate::lod_panel::hides(self, i) && !crate::modkit_ui::hides(self, i) && !crate::addon_tools::hides(self, i) && (lod.shows(s.nodes[i].eff_lod) || crate::collision_panel::shows_col(self, s, i));
            self.vis[i] = v;
            for c in &s.nodes[i].children {
                stack.push((*c, v));
            }
        }
        let ghosting = self.isolate && (self.selected.is_some() || self.sel_material.is_some());
        crate::disable::refresh(self);
        let Some(s) = &self.scene else { return };
        let tint = |n: usize| crate::addon_tools::tint(self, n);
        let states: Vec<DrawState> = s
            .draws
            .iter()
            .map(|d| DrawState {
                visible: self.vis[d.node] && crate::collision_panel::draw_visible(self, s, d.node),
                selected: if self.sel_mask[d.node] {
                    1
                } else if (self.mat_highlight && self.sel_material == Some(d.material)) || crate::modkit_ui::tinted(self, d.node) || tint(d.node).is_some() {
                    2
                } else {
                    0
                },
                ghost: (ghosting && !self.sel_mask[d.node] && self.sel_material != Some(d.material)) || crate::collision_panel::ghost(self, s, d.node) || (!self.sel_mask[d.node] && crate::addon_tools::ghost(self, d.node)),
                dim: self.disabled.get(d.node).copied().unwrap_or(false),
                // wizard step 4 marks the stock parts that disappear (red hatch)
                mark: crate::modkit_ui::ghost(self, d.node),
                tint: tint(d.node),
            })
            .collect();
        self.visible_tris = s.draws.iter().filter(|d| self.vis[d.node]).map(|d| d.index_count / 3).sum();
        self.renderer.update_draws(s, &states);
        self.viewport_dirty = true;
        self.draws_dirty = false;
        crate::collision_panel::restrict_pick(self);
        self.rebuild_selection_overlay();
    }

    pub fn select(&mut self, n: Option<usize>, reveal: bool) {
        self.selected = n;
        if reveal {
            if let (Some(n), Some(s)) = (n, &self.scene) {
                let mut p = s.nodes[n].parent;
                while let Some(i) = p {
                    self.expanded.insert(i);
                    p = s.nodes[i].parent;
                }
                self.scroll_to_selected = true;
            }
        }
        self.draws_dirty = true;
    }

    /// Selection changed (faces or nodes): redraw overlays, update the status line.
    pub fn selection_changed(&mut self) {
        if let Some(doc) = self.scene.as_ref().and_then(|s| s.doc.as_ref()) {
            self.selection.retain_valid(doc);
        }
        crate::subsel::recount(self);
        self.draws_dirty = true;
        self.viewport_dirty = true;
    }

    /// The egui context (worker threads request repaints through it).
    pub fn modify_ctx(&self) -> Option<egui::Context> {
        crate::modify_panel::ctx_of(self)
    }

    /// Longest UI frame interval of the running / just finished load (ms, first skipped).
    pub fn load_frames_max(&self) -> f64 {
        self.load_frames.windows(2).skip(1).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).fold(0.0, f64::max)
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn loading_name(&self) -> String {
        self.loading
            .as_ref()
            .and_then(|(p, _, _)| p.file_name().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_default()
    }

    pub fn select_material(&mut self, m: Option<usize>, reveal: bool) {
        self.sel_material = m;
        match m {
            Some(i) if !self.sel_mats.contains(&i) => {
                self.sel_mats.clear();
                self.sel_mats.insert(i);
            }
            None => self.sel_mats.clear(),
            _ => {}
        }
        if reveal && m.is_some() {
            self.scroll_to_material = 3;
        }
        self.draws_dirty = true;
    }

    // ------------------------------------------------------------------ document edits

    /// Apply a document edit through the undo stack and refresh render materials/viewport.
    pub fn apply_edit(&mut self, edit: SceneEdit, merge: Option<String>) -> bool {
        let Some(doc) = self.scene.as_mut().and_then(|s| s.doc.as_mut()) else {
            self.status = no_model(self).into();
            return false;
        };
        let journal = self.project.is_some().then(|| edit.clone());
        let applied = crate::mesh_api::is_mesh_edit(&edit).then(|| edit.clone());
        let rig = edit.is_rig().then(|| edit.node_remap(doc.nodes.len()));
        // the core's change info for structural edits: the node map lets
        // the sub-selection cache follow the new numbering instead of rebuilding every mesh
        let tc0 = std::time::Instant::now();
        self.last_changes = edit.changes(doc).node_map.map(|m| (m, doc.nodes.len(), 0));
        let changes_ms = tc0.elapsed().as_secs_f64() * 1000.0;
        let t0 = std::time::Instant::now();
        match self.history.apply_merge(doc, edit, merge.as_deref()) {
            Ok(()) => {
                let t1 = std::time::Instant::now();
                if let Some(c) = self.last_changes.as_mut() {
                    c.2 = self.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| d.nodes.len()).unwrap_or(0);
                }
                if let Some(e) = journal {
                    self.journal_edit(&e);
                }
                let t2 = std::time::Instant::now();
                self.after_doc_change();
                let t3 = std::time::Instant::now();
                crate::bones_panel::sync_after(self, rig);
                let t4 = std::time::Instant::now();
                let ms = |a: std::time::Instant, b: std::time::Instant| (b - a).as_secs_f64() * 1000.0;
                // phases of every edit (copy / convert cost table)
                self.copy.phases = format!("change info {changes_ms:.2} / history {:.1} / journal {:.1} / document refresh {:.1} / rig sync {:.1} ms", ms(t0, t1), ms(t1, t2), ms(t2, t3), ms(t3, t4));
                if let Some(e) = applied {
                    crate::mesh_edit::after_edit(self, &e);
                    self.mesh_fb.apply_phases = format!("history apply {:.1} / journal {:.1} / document refresh {:.1} / mesh refresh {:.1} ms", ms(t0, t1), ms(t1, t2), ms(t2, t3), ms(t3, std::time::Instant::now()));
                }
                true
            }
            Err(e) => {
                self.status = not_done("The change", &e);
                false
            }
        }
    }

    pub fn undo(&mut self) {
        if crate::modify_panel::busy(self) {
            self.status = "Undo: wait for the running mesh operation".into();
            return;
        }
        if crate::library_panel::undo_hook(self) {
            return;
        }
        let undone = self.history.last().map(|e| e.invert());
        let vc = self.history.last().map(crate::vertex_paint::touched);
        let rig = undone.as_ref().and_then(|e| crate::bones_panel::rig_change(e, self));
        // the face selection follows the undo through the core's face map of the
        // inverted edit (an extrude under the cursor kept the selection; undo maps it back)
        let face_undo = self.scene.as_ref().and_then(|s| s.doc.as_ref()).zip(undone.as_ref()).map(|(d, e)| (e.changes(d), self.selection.faces.clone()));
        let Some(doc) = self.scene.as_mut().and_then(|s| s.doc.as_mut()) else { return };
        match self.history.undo(doc) {
            Ok(Some(l)) => {
                if let Some(e) = &undone {
                    self.journal_edit(e);
                }
                self.status = format!("Undo: {l}");
                self.after_doc_change();
                crate::bones_panel::sync_after(self, rig);
                if let Some(e) = &undone {
                    crate::mesh_edit::after_edit(self, e);
                }
                if let Some((m, n)) = vc {
                    crate::vertex_paint::sync_colors(self, &m, &n);
                }
                if let Some((ch, faces)) = face_undo.filter(|(c, _)| c.node_map.is_none() && !c.face_maps.is_empty()) {
                    let mut changed = false;
                    for (node, sel) in faces {
                        let mesh = self.scene.as_ref().and_then(|s| s.doc.as_ref()).and_then(|d| d.nodes.get(node)).and_then(|x| x.mesh);
                        if let Some(fm) = mesh.and_then(|m| ch.face_map(m)) {
                            self.selection.faces.insert(node, fm.remap(sel.iter().copied()));
                            changed = true;
                        }
                    }
                    if changed {
                        self.selection_changed();
                    }
                }
            }
            Ok(None) => self.status = "Nothing to undo".into(),
            Err(e) => self.status = no_undo("undone", &e),
        }
    }

    pub fn redo(&mut self) {
        if crate::modify_panel::busy(self) {
            self.status = "Redo: wait for the running mesh operation".into();
            return;
        }
        if crate::library_panel::redo_hook(self) {
            return;
        }
        let Some(doc) = self.scene.as_mut().and_then(|s| s.doc.as_mut()) else { return };
        let n_before = doc.nodes.len();
        match self.history.redo(doc) {
            Ok(Some(l)) => {
                if let Some(e) = self.history.last().cloned() {
                    self.journal_edit(&e);
                }
                self.status = format!("Redo: {l}");
                self.after_doc_change();
                let rig = self.history.last().filter(|e| e.is_rig()).map(|e| e.node_remap(n_before));
                crate::bones_panel::sync_after(self, rig);
                if let Some(e) = self.history.last().filter(|e| crate::mesh_api::is_mesh_edit(e)).cloned() {
                    crate::mesh_edit::after_edit(self, &e);
                }
                if let Some((m, n)) = self.history.last().map(crate::vertex_paint::touched) {
                    crate::vertex_paint::sync_colors(self, &m, &n);
                }
            }
            Ok(None) => self.status = "Nothing to redo".into(),
            Err(e) => self.status = no_undo("redone", &e),
        }
    }

    /// Re-derive render materials from the document; upload newly referenced diffuse maps;
    /// rebuild bind groups; mark draws/viewport dirty.
    pub fn after_doc_change(&mut self) {
        // Disabled flags (node props) may have changed: rebuild the draw masks
        self.draws_dirty = true;
        // a selection stash is only valid within this call (+ the mesh-edit hook)
        self.mesh_fb.stash = None;
        self.render_rebuilt = false;
        // the UV editor rebuilds its topology on the next draw
        crate::uv_editor::on_doc_change(self);
        // kit cache / preview hidden set follow the document (undo of a kit edit)
        crate::modkit_ui::after_doc_change(self);
        // marks of the old node numbering go until the add-on answers again
        crate::addon_tools::after_doc_change(self);
        // findings are re-checked after every document change (fix, undo, ...)
        crate::checks_ui::after_doc_change(self);
        // vertex counts changed on the same node list (extrude, weld, ...): re-flatten
        // the geometry only (no texture work) before the LOD panel's full rebuild check
        let ta = std::time::Instant::now();
        crate::mesh_edit::fast_reflatten(self);
        let tb = std::time::Instant::now();
        crate::subsel::on_doc_change(self);
        let tc = std::time::Instant::now();
        // edits that add / remove meshes (auto-LOD generate / reject, their undo)
        // re-flatten the render scene
        let mut rebuilt = crate::lod_panel::sync_structure(self);
        // Make unique / Replace with an instance (and their undo) change which mesh a
        // node draws without changing vertex counts: re-flatten then too
        if !rebuilt && crate::instance_ui::mapping_changed(self) {
            crate::lod_panel::rebuild_render(self);
            rebuilt = true;
        }
        if rebuilt {
            crate::instance_ui::render_synced(self);
        }
        let ms = |a: std::time::Instant, b: std::time::Instant| (b - a).as_secs_f64() * 1000.0;
        self.copy.refresh_phases = format!("fast re-flatten {:.1} / sub-selection {:.1} / structure {:.1} ms", ms(ta, tb), ms(tb, tc), ms(tc, std::time::Instant::now()));
        if rebuilt {
            return;
        }
        self.sync_face_layout();

        let Some(scene) = self.scene.as_mut() else { return };
        let need = scene.apply_doc_materials(&self.paint_preview);
        let mut uploaded = false;
        for t in need {
            if scene.prepare_texture(t, self.renderer.bc_supported) {
                uploaded |= self.renderer.upload_texture(scene, t);
            }
        }
        if uploaded {
            let old = std::mem::take(&mut self.thumbs);
            self.renderer.free_thumbnails(&self.rs, &old);
            self.thumbs = self.renderer.register_thumbnails(&self.rs);
        }
        self.renderer.rebuild_materials(scene);
        let n = scene.doc_materials;
        if self.sel_material.is_some_and(|m| m > n) {
            self.sel_material = None;
        }
        self.sel_mats.retain(|&m| m <= n);
        crate::meta_panel::keep_livery(self);
        self.draws_dirty = true;
        self.viewport_dirty = true;
    }

    /// Selected materials (primary first).
    pub fn selected_materials(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.sel_material.into_iter().collect();
        v.extend(self.sel_mats.iter().copied().filter(|m| Some(*m) != self.sel_material));
        let n = self.scene.as_ref().map(|s| s.doc_materials).unwrap_or(0);
        v.retain(|&m| m < n);
        v
    }

    /// One undo step of SetMaterial edits on `idxs` (`f` returns the new material or None to skip).
    pub fn edit_materials(&mut self, idxs: &[usize], label: &str, merge: Option<String>, f: impl FnMut(&upfit_scene::Material) -> Option<upfit_scene::Material>, materialize: bool) -> bool {
        let Some(doc) = self.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return false };
        let edits = crate::materials_editor::set_material_edits(doc, idxs, materialize, f);
        match edits.len() {
            0 => false,
            1 => self.apply_edit(edits.into_iter().next().unwrap(), merge),
            n => {
                let label = format!("{label} ({n} materials)");
                self.apply_edit(SceneEdit::Batch { label, edits }, merge)
            }
        }
    }

    /// Edit every selected material that accepts the change (`f` returns false to skip one).
    pub fn edit_selected(&mut self, label: &str, merge: Option<String>, f: impl Fn(&mut upfit_scene::Material) -> bool) -> bool {
        let sel = self.selected_materials();
        self.edit_materials(&sel, label, merge, |m| {
            let mut n = m.clone();
            f(&mut n).then_some(n)
        }, true)
    }

    /// As [`State::edit_selected`] with a whole-material transform (no implicit materialise).
    pub fn edit_selected_with(&mut self, label: &str, merge: Option<String>, f: impl Fn(&upfit_scene::Material) -> Option<upfit_scene::Material>) -> bool {
        let sel = self.selected_materials();
        self.edit_materials(&sel, label, merge, f, false)
    }

    /// Duplicate the primary material (appended; selected afterwards).
    pub fn duplicate_material(&mut self) {
        let Some(p) = self.sel_material else { return };
        let Some(doc) = self.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
        let Some(src) = doc.materials.get(p) else { return };
        let mut m = src.clone();
        m.name = format!("{} copy", m.name);
        m.source_id = None;
        let index = doc.materials.len();
        if self.apply_edit(SceneEdit::AddMaterial { index, material: Box::new(m) }, None) {
            self.select_material(Some(index), true);
            self.status = format!("Duplicated material {p} -> {index}");
        }
    }

    /// Assign the primary material to every sub-mesh under the selected scene node.
    pub fn assign_to_selected_node(&mut self) {
        let (Some(p), Some(n)) = (self.sel_material, self.selected) else { return };
        let Some(scene) = self.scene.as_ref() else { return };
        let Some(doc) = scene.doc.as_ref() else { return };
        let mut edits = Vec::new();
        for i in scene.subtree(n) {
            for &d in &scene.nodes[i].draws {
                if let Some((mi, si)) = scene.draws[d].submesh {
                    let from = doc.meshes[mi].submeshes[si].material;
                    if from != p {
                        edits.push(SceneEdit::SetSubmeshMaterial { mesh: mi, submesh: si, from, to: p });
                    }
                }
            }
        }
        if edits.is_empty() {
            self.status = "Assign: the selection already uses this material".into();
            return;
        }
        let k = edits.len();
        let label = format!("Assign {} to {}", doc.materials[p].name, scene.nodes[n].name);
        if self.apply_edit(SceneEdit::Batch { label, edits }, None) {
            self.status = format!("Assigned material {p} to {k} sub-meshes");
        }
    }

    /// Re-point all geometry of the other selected materials to the primary one.
    pub fn merge_selected_materials(&mut self) {
        let sel = self.selected_materials();
        let Some((&p, others)) = sel.split_first() else { return };
        let Some(doc) = self.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
        let mut edits = Vec::new();
        for (mi, m) in doc.meshes.iter().enumerate() {
            for (si, s) in m.submeshes.iter().enumerate() {
                if others.contains(&s.material) {
                    edits.push(SceneEdit::SetSubmeshMaterial { mesh: mi, submesh: si, from: s.material, to: p });
                }
            }
        }
        if edits.is_empty() {
            self.status = "Merge: the other selected materials have no geometry".into();
            return;
        }
        let label = format!("Merge {} materials into {}", others.len(), doc.materials[p].name);
        if self.apply_edit(SceneEdit::Batch { label, edits }, None) {
            self.sel_mats.clear();
            self.select_material(Some(p), false);
        }
    }

    /// Save the document as a `.upfit` project: a new folder is created; an existing project
    /// gets the material/assignment differences as one journaled batch, then a crash-safe save.
    pub fn save_project(&mut self, dir: Option<PathBuf>) {
        // notes and session go with every save that worked
        let links = crate::notes_ui::before_save(self);
        if self.save_scene(dir) {
            crate::notes_ui::after_save(self, links);
            // a new project is a recent file at once
            if let Some(d) = self.project_dir.clone() {
                crate::launcher::opened(self, &d);
            }
        }
    }

    fn save_scene(&mut self, dir: Option<PathBuf>) -> bool {
        let Some(target) = dir.or_else(|| self.project_dir.clone()) else {
            self.status = "Not saved yet: choose a folder with File ▸ Save project as…".into();
            return false;
        };
        let t_live = Instant::now();
        let first = !self.project.as_ref().is_some_and(|p| p.root() == target);
        if let Some(r) = self.save_live_project(&target) {
            let t = t_live;
            match r {
                Ok(msg) => {
                    self.history.mark_saved();
                    log::info!("saved project {} ({msg}, {:.0} ms)", target.display(), t.elapsed().as_secs_f64() * 1000.0);
                    self.status = saved(&target, first);
                    self.project_dir = Some(target);
                    return true;
                }
                Err(e) => self.status = not_saved(&e),
            }
            return false;
        }
        let Some(doc) = self.scene.as_ref().and_then(|s| s.doc.as_ref()) else {
            self.status = "Save: nothing editable is open".into();
            return false;
        };
        let t = Instant::now();
        let res = if target.join("scene.json").exists() { sync_project(&target, doc) } else { upfit_project::Project::create(&target, doc.clone()).map(|_| 0).map_err(|e| anyhow::anyhow!("{e}")) };
        match res {
            Ok(ops) => {
                self.history.mark_saved();
                log::info!("saved project {} ({ops} material ops, {:.0} ms)", target.display(), t.elapsed().as_secs_f64() * 1000.0);
                self.status = saved(&target, false);
                self.project_dir = Some(target);
                true
            }
            Err(e) => {
                self.status = not_saved(&e);
                false
            }
        }
    }

    /// Validate the in-memory export of the (edited) document.
    pub fn run_preflight_doc(&mut self, ctx: &egui::Context) {
        let Some(s) = self.scene.as_ref() else { return };
        let Some(doc) = s.doc.as_ref() else { return };
        let name: String = s
            .path
            .file_stem()
            .map(|x| x.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_else(|| "vehicle".into())
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let label = format!("{}{}", s.file_name, if self.history.undo_depth() > 0 { " (edited)" } else { "" });
        self.preflight.run_scene(ctx, label, doc.clone(), name);
    }

    pub fn set_lod(&mut self, l: LodFilter) {
        if self.lod != l {
            self.lod = l;
            self.draws_dirty = true;
        }
    }

    fn aspect(&self) -> f32 {
        if self.viewport_rect.is_positive() {
            self.viewport_rect.width() / self.viewport_rect.height()
        } else {
            1.6
        }
    }

    pub fn frame_all(&mut self) {
        let Some(s) = &self.scene else { return };
        let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for d in &s.draws {
            if self.vis.get(d.node).copied().unwrap_or(true) {
                mn = mn.min(d.min);
                mx = mx.max(d.max);
            }
        }
        if mn.x > mx.x {
            (mn, mx) = (s.min, s.max);
        }
        self.cam.radius = ((s.max - s.min).length() * 0.5).max(1e-4);
        self.cam.center = (s.min + s.max) * 0.5;
        self.frame_box(mn, mx);
        // this pane is framed now: its first-draw "frame all" must not undo it
        self.views.panes[self.views.loaded].needs_frame = false;
        // remember the automatic frame so a pane resize (wrapping toolbars) redoes it
        let li = self.views.loaded;
        let sz = self.views.panes[li].rect.size();
        let covered = crate::views::safe_insets(self, li);
        self.views.panes[li].auto = Some((sz, self.cam.dist, self.cam.target, covered));
        self.viewport_dirty = true;
    }

    /// Frame a display-space box in the loaded pane's own rectangle, clear of the
    /// overlays that cover it (toolbar rows and view bar over a maximised pane, the read-outs at
    /// the bottom), with a 5 % margin - the same rule in the split, the pair and one pane.
    pub fn frame_box(&mut self, mn: Vec3, mx: Vec3) {
        let i = self.views.loaded;
        let r = self.views.panes[i].rect;
        let r = if r.is_positive() { r } else { self.viewport_rect };
        let size = if r.is_positive() { [r.width(), r.height()] } else { [1.6, 1.0] };
        let insets = crate::views::safe_insets(self, i);
        self.cam.frame_in(mn, mx, size, insets, 1.05);
    }

    pub fn frame_selected(&mut self) {
        // in a sub-object level, F frames the selected vertices / edges / faces
        if let Some((mn, mx)) = crate::mesh_gizmo::selection_bounds(self) {
            let pad = ((mx - mn).length() * 0.5).max(0.12);
            let c = (mn + mx) * 0.5;
            let half = ((mx - mn) * 0.5).max(Vec3::splat(pad * 0.35));
            self.frame_box(c - half, c + half);
            self.viewport_dirty = true;
            return;
        }
        let Some(sel) = self.selected else { return self.frame_all() };
        let Some(s) = &self.scene else { return };
        if let Some((mn, mx)) = s.subtree_bounds(sel, &self.vis) {
            self.frame_box(mn, mx);
            self.viewport_dirty = true;
        }
    }

    /// Frame the visible geometry that uses material `m`.
    pub fn frame_material(&mut self, m: usize) {
        let Some(s) = &self.scene else { return };
        let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for d in s.draws.iter().filter(|d| d.material == m && self.vis[d.node]) {
            mn = mn.min(d.min);
            mx = mx.max(d.max);
        }
        if mn.x <= mx.x {
            self.frame_box(mn, mx);
            self.viewport_dirty = true;
        }
    }

    fn frame_params(&self) -> FrameParams {
        let a = self.aspect();
        let (min, max) = self.scene.as_ref().map(|s| (s.min, s.max)).unwrap_or((Vec3::splat(-1.0), Vec3::splat(1.0)));
        let r = ((max - min).length() * 0.5).max(1e-4);
        let mut spacing = 10f32.powf(r.log10().floor() - 1.0);
        let major = spacing * 10.0;
        let c = (min + max) * 0.5;
        let mut grid_center = [(c.x / major).round() * major, (c.z / major).round() * major];
        let mut grid_extent = r * 5.0;
        let mut grid_plane = None;
        if self.cam.ortho && self.viewport_rect.is_positive() {
            // orthographic views draw an adaptive grid in the view plane
            let (s, plane, centre, ext) = crate::views::ortho_grid(&self.cam, self.viewport_rect, min, max);
            spacing = s;
            grid_center = centre;
            grid_extent = ext;
            grid_plane = Some(plane);
        }
        FrameParams {
            view: self.cam.view(),
            proj: self.cam.proj(a),
            eye: self.cam.eye(),
            radius: r,
            grid_spacing: spacing,
            ground_y: min.y,
            grid_center,
            grid_extent,
            show_grid: self.grid,
            glow: self.glow,
            vertex_colors: self.vertex_colors,
            textures: self.textures_on,
            vcol_mode: self.vpaint.view,
            brush: if self.vpaint.armed { self.vpaint.cursor } else { None },
            wire: crate::views::wire_loaded(self),
            grid_plane,
            // this pane's reference images
            ref_images: crate::refimage_ui::quads(self),
            detail: self.detail_maps,
        }
    }

    pub fn render_if_dirty(&mut self) {
        if self.draws_dirty {
            self.recompute_masks();
        }
        if self.viewport_dirty && self.renderer.size().is_some() {
            // depth-tested vertex dots follow the render vertices (gizmo previews)
            crate::subsel::upload_dots(self);
            self.render_now();
            self.viewport_dirty = false;
        }
    }

    /// Render the loaded pane into the renderer's current slot.
    pub fn render_now(&mut self) {
        let fp = self.frame_params();
        self.renderer.render(&fp);
        self.last_render_ms = self.renderer.last_cpu_ms;
        self.renders += 1;
    }
}

// ------------------------------------------------------------------------------------------
// eframe::App

impl eframe::App for UpfitApp {
    /// Runs before every frame, and alone while the window is minimised or covered.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        crate::update_flow::tick(&mut self.st, ctx);
        crate::import_ui::close_requested(&mut self.st, ctx);
    }

    /// The window was closed (a crash does not come here).
    fn on_exit(&mut self) {
        crate::notes_ui::leave(&mut self.st);
        if self.st.views.own_window() {
            // where the second window is
            crate::views::save(&mut self.st);
        }
    }

    /// Scripted grid input (test harness): real pointer / key events per frame.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        crate::ui_script::keep_pace(&self.st.args, raw);
        crate::siren_grid_ui::script_input(&mut self.st, _ctx, raw);
        crate::ui_script::feed(&mut self.st, raw);
        crate::view_window::deliver(&self.st, raw);
        // while walking, all input belongs to the walk
        crate::walk_ui::capture(&mut self.st, _ctx, raw);
        // numpad keys apart from the number row, when the keymap binds them
        // (a scripted key names the numpad itself; the real keyboard is not asked)
        let scripted = !self.st.args.ui_script.is_empty();
        if self.st.launcher.screen != crate::launcher::Screen::Editor {
            // Tab and the arrows walk over the doors there: no key means an editor command
            return;
        }
        crate::keys::split_numpad(raw, |vk| !scripted && crate::keys::vk_down(vk));
        crate::keys::side_buttons(raw);
        crate::keys::shield_tab(raw, _ctx.egui_wants_keyboard_input());
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let t_ui = Instant::now();
        let ctx = ui.ctx().clone();
        crate::surface_guard::tick(&mut self.surface, &ctx, frame);
        if self.st.loading.is_some() {
            self.st.load_frames.push(Instant::now());
        }
        static FIRST: std::sync::Once = std::sync::Once::new();
        FIRST.call_once(|| self.logln(format!("start: first frame after {} ms", crate::BEGIN.elapsed().as_millis())));
        let just_loaded = self.st.poll_loading();
        if just_loaded {
            self.logln(format!("start: model ready after {} ms", crate::BEGIN.elapsed().as_millis()));
        }
        if self.st.preflight.poll() {
            if let Some((s, _)) = crate::preflight::status_text(&self.st.preflight) {
                let src = self.st.preflight.result.as_ref().map(|r| r.source.clone()).unwrap_or_default();
                self.logln(format!("preflight: {s} ({src})"));
                let lines: Vec<String> = self
                    .st
                    .preflight
                    .result
                    .iter()
                    .flat_map(|r| r.reports.iter())
                    .map(|fr| {
                        let (e, w, i) = fr.counts();
                        format!("  {}: {e} errors, {w} warnings, {i} infos", fr.file)
                    })
                    .collect();
                for l in lines {
                    self.logln(l);
                }
            }
            if self.auto_active() && self.wants_preflight() && (self.st.args.open.is_none() || self.st.scene.is_some()) {
                self.auto = Auto::Settle(4);
            }
        }
        if just_loaded {
            let f = std::mem::take(&mut self.st.load_frames);
            // skip the first interval: on --open the load starts before the window's first frame
            let max = f.windows(2).skip(1).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).fold(0.0, f64::max);
            let mut gaps: Vec<(f64, f64)> = f
                .windows(2)
                .map(|w| ((w[1] - w[0]).as_secs_f64() * 1000.0, (w[0] - f[0]).as_secs_f64() * 1000.0))
                .collect();
            gaps.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
            self.logln(format!("  longest gaps (ms, at +ms): {:?}", &gaps[..gaps.len().min(4)]));
            let span = f.last().zip(f.first()).map(|(a, b)| (*a - *b).as_secs_f64() * 1000.0).unwrap_or(0.0);
            self.logln(format!(
                "UI while loading: {} frames over {:.0} ms, longest frame interval after the first frame {:.1} ms",
                f.len(),
                span,
                max
            ));
        }
        if just_loaded {
            let msg = self.st.status.clone();
            self.logln(msg);
            self.apply_cli_view_options(&ctx);
            if self.st.args.preflight {
                self.st.run_preflight_doc(&ctx);
            }
            if self.auto_active() && !(self.wants_preflight() && (self.st.preflight.is_running() || self.st.preflight.result.is_none())) {
                self.auto = Auto::Settle(4);
            }
        }

        // an --open .yft shows the file list first (no load yet) and an import may be
        // refused before anything loads: scripted runs still settle, run and take their shot
        if self.auto_active() && matches!(self.auto, Auto::Idle) && !self.st.is_loading() && self.st.scene.is_none() && !self.wants_preflight() && (self.st.args.open.is_none() || self.st.import.dlg.is_some() || crate::pack_ui::active(&self.st) || !self.st.import.reports.is_empty()) {
            self.auto = Auto::Settle(4);
        }
        self.st.tick_project(&ctx);
        crate::launcher::sync_icon(&mut self.st, &ctx);
        crate::presence::tick(&mut self.st);
        crate::updates::tick(&mut self.st, &ctx);
        crate::about::keyboard(&mut self.st, &ctx);
        crate::guides::keyboard(&mut self.st, &ctx);
        if self.st.launcher.screen != crate::launcher::Screen::Editor {
            self.other_screen(ui, &ctx);
            self.run_auto(&ctx);
            return;
        }
        self.st.launcher.visited = true;
        crate::view_window::tick(&mut self.st, &ctx);
        crate::subsel::poll(&mut self.st);
        crate::modify_panel::poll(&mut self.st, &ctx);
        crate::meta_panel::tick(&mut self.st);
        // a sliding part shown along its way
        crate::bones_panel::slide_tick(&mut self.st, &ctx);
        crate::door_ui::tick(&mut self.st);
        crate::export_panel::tick(&mut self.st);
        crate::health_panel::tick(&mut self.st, &ctx);
        crate::batch_dialog::tick(&mut self.st, &ctx);
        crate::lod_panel::tick(&mut self.st, &ctx);
        crate::addons_ui::tick(&mut self.st, &ctx);
        // Esc ends an add-on's pick before any other tool sees the key
        // a key being rebound, then a running transform, own the keyboard
        crate::workspace_ui::capture_key(&mut self.st, &ctx);
        // so does the name field of a new dummy
        crate::dummy_ui::keyboard(&mut self.st, &ctx);
        crate::modal::keyboard(&mut self.st, &ctx);
        crate::addon_tools::keyboard(&mut self.st, &ctx);
        crate::addon_tools::tick(&mut self.st, &ctx);
        crate::siren_grid_ui::keyboard(&mut self.st, &ctx);
        // UV editor keys first while the pointer is over a UV view (1-4, Q/W/E/R, P...)
        crate::uv_editor::keyboard(&mut self.st, &ctx);
        crate::commands::keyboard(&mut self.st, &ctx);
        // Alt+letter view keys first (consumed, so W / R / T... tool keys stay off)
        crate::views::keyboard(&mut self.st, &ctx);
        // an active create / polygon drag owns Enter / Esc / Backspace
        crate::create_ui::keyboard(&mut self.st, &ctx);
        crate::lasso::keyboard(&mut self.st, &ctx);
        crate::disable::keyboard(&mut self.st, &ctx);
        crate::patch_ui::keyboard(&mut self.st, &ctx);
        crate::copy_ui::keyboard(&mut self.st, &ctx);
        crate::local_axis::keyboard(&mut self.st, &ctx);
        crate::selected_mode::keyboard(&mut self.st, &ctx);
        crate::mesh_gizmo::keyboard(&mut self.st, &ctx);
        crate::modify_panel::keyboard(&mut self.st, &ctx);
        crate::import_ui::tick(&mut self.st, &ctx);
        crate::modkit_ui::tick(&mut self.st);
        self.sync_modkit_tab();
        self.sync_addon_tabs();
        self.global_shortcuts(&ctx);
        crate::keys::end_keyboard();
        crate::workspace::log_status(&mut self.st);
        self.do_workspace(&ctx);
        crate::notes_ui::tick(&mut self.st, &ctx);
        if self.st.lighting.grid.focus && self.st.scene.is_some() {
            // focus mode: the pattern grid fills the window
            self.status_bar(ui);
            crate::siren_grid_ui::focus_ui(&mut self.st, ui);
            crate::view_window::show(&mut self.st, &ctx);
            crate::import_ui::unsaved_window(&mut self.st, &ctx);
            self.show_requested_tab();
            self.run_bench(&ctx, t_ui);
            self.run_auto(&ctx);
            return;
        }
        self.menu_bar(ui);
        self.status_bar(ui);
        let only_views = self.st.ws.max_area;
        if !only_views {
            crate::workspace_ui::bars(&mut self.st, ui);
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_DARK()).inner_margin(Margin::same(0)))
            .show(ui, |ui| {
                if only_views {
                    viewport_ui(&mut self.st, ui);
                    return;
                }
                let mut style = theme::dock_style(ui.style());
                self.sync_strips();
                self.sync_tab_icons(ui);
                let strip = !self.st.ws.props_tabs.is_empty();
                if strip {
                    // the strip is the only way round: no corner button, no drag edge
                    style.buttons.show_tab_bar_size = 0.0;
                    style.buttons.show_tab_bar_hover_expand = 0.0;
                    style.tab.tab_body.hidden_tab_bar_drag_height = Some(0.0);
                }
                // round 190: a tab bar that is too narrow gives its end to a list of its tabs
                let more = !strip && self.tabs_overflow();
                if more {
                    let b = &mut style.buttons;
                    (b.add_tab_color, b.add_tab_active_color, b.add_tab_bg_fill, b.add_tab_border_color) = (Color32::TRANSPARENT, Color32::TRANSPARENT, Color32::TRANSPARENT, Color32::TRANSPARENT);
                }
                self.st.ws.tab_rects.clear();
                let mut viewer = Viewer { st: &mut self.st };
                DockArea::new(&mut self.dock)
                    .style(style)
                    .hidable_tab_bars(strip)
                    // only add-on panels are closeable (see `is_closeable`)
                    .show_close_buttons(true)
                    .show_add_buttons(more)
                    .show_leaf_close_all_buttons(false)
                    .show_leaf_collapse_buttons(false)
                    .show_inside(ui, &mut viewer);
                self.dock_drawn = true;
                if !strip {
                    self.tab_lists(ui, more);
                }
            });
        crate::view_window::show(&mut self.st, &ctx);
        crate::presets_ui::dialogs(&mut self.st, &ctx);
        crate::batch_dialog::window(&mut self.st, &ctx);
        crate::verify_ui::window(&mut self.st, &ctx);
        crate::compare_ui::window(&mut self.st, &ctx);
        crate::door_ui::window(&mut self.st, &ctx);
        crate::template_ui::window(&mut self.st, &ctx);
        crate::import_ui::window(&mut self.st, &ctx);
        crate::refimage_ui::window(&mut self.st, &ctx);
        crate::browsers::windows(&mut self.st, &ctx);
        crate::instance_ui::windows(&mut self.st, &ctx);
        crate::view_menu::windows(&mut self.st, &ctx);
        crate::bake_ui::window(&mut self.st, &ctx);
        crate::checks_ui::window(&mut self.st, &ctx);
        crate::modkit_ui::windows(&mut self.st, &ctx);
        crate::export_panel::kit_refusal_window(&mut self.st, &ctx);
        crate::dlc_ui::window(&mut self.st, &ctx);
        // Align window (Modify ▸ Align)
        crate::patch_ui::window(&mut self.st, &ctx);
        crate::siren_number_ui::window(&mut self.st, &ctx);
        crate::addons_ui::manager_window(&mut self.st, &ctx);
        crate::addon_tools::windows(&mut self.st, &ctx);
        crate::scripts_ui::window(&mut self.st, &ctx);
        crate::uv_tools::dialogs(&mut self.st, &ctx);
        crate::dummy_ui::window(&mut self.st, &ctx);
        crate::notes_ui::card(&mut self.st, &ctx);
        crate::workspace_ui::windows(&mut self.st, &ctx);
        crate::updates::notice(&mut self.st, &ctx);
        crate::about::window(&mut self.st, &ctx);
        crate::guides::show(&mut self.st, &ctx);
        self.show_requested_tab();
        self.sync_grid_split();

        self.run_bench(&ctx, t_ui);
        self.run_auto(&ctx);
    }
}

impl UpfitApp {
    /// The start screen or the page of Upfit Check. Work that the editor started before
    /// goes on; nothing of the editor is touched when it was never open.
    fn other_screen(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let st = &mut self.st;
        if st.launcher.visited {
            crate::subsel::poll(st);
            crate::modify_panel::poll(st, ctx);
            crate::export_panel::tick(st);
            crate::health_panel::tick(st, ctx);
            crate::batch_dialog::tick(st, ctx);
            crate::lod_panel::tick(st, ctx);
            crate::addons_ui::tick(st, ctx);
        }
        crate::keys::end_keyboard();
        crate::workspace::log_status(st);
        if st.launcher.screen == crate::launcher::Screen::Setup {
            return self.setup_screen(ui, ctx);
        }
        if st.launcher.screen == crate::launcher::Screen::Check {
            crate::launcher::check_page(st, ui);
            crate::guides::show(st, ctx);
        } else {
            match crate::launcher::screen(st, ui) {
                Some(crate::launcher::Ask::File) => self.open_dialog(ctx),
                Some(crate::launcher::Ask::Project) => self.open_project_dialog(ctx),
                None => {}
            }
        }
        crate::import_ui::unsaved_window(&mut self.st, ctx);
        crate::updates::notice(&mut self.st, ctx);
        crate::about::window(&mut self.st, ctx);
        crate::workspace_ui::notice(&mut self.st, ctx);
        if self.st.launcher.screen == crate::launcher::Screen::Editor {
            // something was opened: the editor draws itself in the next frame
            ctx.request_repaint();
        }
    }

    /// Round 204: the set-up. The panels belong to the app, so it reads the layout for it and changes it. Notices wait
    /// until the set-up is over.
    fn setup_screen(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        use crate::onboarding::{self, Ask};
        if onboarding::wants_layout(&self.st) {
            let now = if self.st.ws.preset == "sirens" { onboarding::kept_studio(&self.st, self.keep_workspace) } else { self.snapshot() };
            onboarding::layout_is(&mut self.st, now);
        }
        match onboarding::screen(&mut self.st, ui) {
            Some(Ask::File) => self.open_dialog(ctx),
            Some(Ask::Layout(p)) => {
                self.to_product(ctx, crate::launcher::Product::Studio);
                self.st.ws.todo.extend(p.todo());
                self.do_workspace(ctx);
                onboarding::sirens_follow(&mut self.st, self.keep_workspace, &p);
            }
            None => {}
        }
        // Upfit can be closed from here too, and asks about unsaved changes
        crate::import_ui::unsaved_window(&mut self.st, ctx);
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }

    /// The area under the views closed to its tab strip (`Layout::bottom_closed`; a
    /// click on a tab opens it, a click on the tab in front closes it again), and the properties
    /// area without a tab bar where a vertical strip replaces it (`Layout::props_strip`).
    fn sync_strips(&mut self) {
        let clicked = self.st.ws.tab_clicked.take();
        let main = egui_dock::SurfaceIndex::main();
        let under = self.dock.find_tab(&Tab::Viewport).filter(|p| p.surface == main).and_then(|p| {
            let up = p.node.parent()?;
            let t = self.dock.main_surface();
            (matches!(t[up], egui_dock::Node::Vertical(_)) && up.left() == p.node && t[up.right()].get_leaf().is_some()).then(|| up.right())
        });
        if let Some(n) = under {
            let l = &mut self.st.ws;
            let leaf = self.dock.main_surface_mut()[n].get_leaf_mut().unwrap();
            if let Some(t) = clicked.filter(|t| leaf.tabs.contains(t)) {
                if l.layout.bottom_closed {
                    l.layout.bottom_closed = false;
                } else if l.bottom_front == Some(t) && matches!(l.preset.as_str(), "zmodeler" | "blender") {
                    // only where the area starts closed; elsewhere a click on the front tab does nothing
                    l.layout.bottom_closed = true;
                }
                l.changed = true;
            }
            l.bottom_front = leaf.tabs.get(leaf.active.0).copied();
            leaf.collapsed = l.layout.bottom_closed;
        }
        let on = self.st.ws.layout.props_strip;
        let at = self.dock.find_tab(&Tab::Properties).filter(|p| p.surface == main);
        let mut tabs = vec![];
        for (k, node) in self.dock.main_surface_mut().iter_mut().enumerate() {
            if let Some(l) = node.get_leaf_mut() {
                let hide = on && at.is_some_and(|p| p.node.0 == k);
                if hide {
                    tabs = l.tabs.clone();
                }
                l.tab_bar_hidden = hide;
            }
        }
        self.st.ws.props_tabs = tabs;
    }

    /// Tabs that get an icon before their name: those of the areas where every tab
    /// then still fits (a tab must not scroll out of sight for the sake of an icon).
    fn sync_tab_icons(&mut self, ui: &egui::Ui) {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let width = |s: &str| ui.painter().layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x;
        let pad = (20.0 / width("\u{a0}").max(1.0)).ceil() as usize;
        let mut icons = vec![];
        if crate::workspace_ui::labels(&self.st).icons() {
            for (_, node) in self.dock.iter_all_nodes() {
                let Some(l) = node.get_leaf() else { continue };
                let need: f32 = l.tabs.iter().map(|t| width(&crate::layout::panel_title(&self.st, t)) + 20.0 + 18.0 + if matches!(t, Tab::AddonPanel(_)) { 24.0 } else { 0.0 }).sum();
                if l.rect.width().is_finite() && need < l.rect.width() - 30.0 {
                    icons.extend(l.tabs.iter().copied().filter(|t| crate::icons::has(crate::layout::tab_about(t).0)));
                }
            }
        }
        self.st.ws.tab_icons = icons;
        self.st.ws.tab_pad = pad;
    }

    /// Width of all tabs of a panel area, as drawn last.
    fn tabs_width(&self, l: &egui_dock::LeafNode<Tab>) -> f32 {
        l.tabs.iter().filter_map(|t| self.st.ws.tab_rects.get(t)).map(|r| r.width()).sum()
    }

    fn tabs_overflow(&self) -> bool {
        self.dock.main_surface().iter().filter_map(|n| n.get_leaf()).any(|l| self.tabs_width(l) > l.rect.width() + 0.5)
    }

    /// Round 190: at the end of a tab bar whose tabs do not all fit, a button with the list of them
    /// (`tabs_more_<tab>` names it by any of its tabs, `more_tab_<tab>` an entry). The tab in front is
    /// always scrolled into sight.
    fn tab_lists(&mut self, ui: &mut egui::Ui, reserved: bool) {
        // what egui_dock keeps free for its own button there
        const W: f32 = 24.0;
        const H: f32 = 26.0;
        let widths: Vec<f32> = self.dock.main_surface().iter().map(|n| n.get_leaf().map_or(0.0, |l| self.tabs_width(l))).collect();
        let mut pick = None;
        for (k, node) in self.dock.main_surface_mut().iter_mut().enumerate() {
            let Some(l) = node.get_leaf_mut() else { continue };
            let room = l.rect.width() - if reserved { W } else { 0.0 };
            if !room.is_finite() || room <= W || widths[k] <= room + 0.5 {
                self.st.ws.tab_front.remove(&k);
                continue;
            }
            let front = l.tabs.get(l.active.0).copied();
            if let Some((t, r)) = front.and_then(|t| Some((t, *self.st.ws.tab_rects.get(&t)?))) {
                let now = (t, room as i32);
                if self.st.ws.tab_front.get(&k) != Some(&now) {
                    let x = r.left() - l.rect.left() - l.scroll;
                    l.scroll = l.scroll.min(room - x - r.width()).max(-x).min(0.0);
                    self.st.ws.tab_front.insert(k, now);
                    ui.ctx().request_repaint();
                }
            }
            if !reserved {
                continue;
            }
            let r = Rect::from_min_size(Pos2::new(l.rect.right() - W, l.rect.top()), Vec2::new(W, H));
            let resp = ui.interact(r, ui.scope_id().with(("tabs_more", k)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "All tabs"));
            for t in &l.tabs {
                crate::ui_script::probe_in(ui, &format!("tabs_more_{t:?}"), r);
            }
            let open = egui::Popup::menu(&resp).show(|ui| {
                ui.set_min_width(170.0);
                egui::ScrollArea::vertical().max_height(ui.ctx().content_rect().height() - 120.0).show(ui, |ui| {
                    for t in &l.tabs {
                        let (icon, about) = crate::layout::tab_about(t);
                        let r = crate::menu::sel(ui, icon, Some(*t) == front, crate::layout::panel_title(&self.st, t));
                        crate::ui_script::probe_in(ui, &format!("more_tab_{t:?}"), r.rect);
                        if r.on_hover_text(about).clicked() {
                            pick = Some(*t);
                            ui.close();
                        }
                    }
                });
            });
            let p = ui.painter().with_clip_rect(l.rect);
            p.rect_filled(r, CornerRadius::ZERO, if resp.hovered() || open.is_some() { theme::TAB_HOVER() } else { BG_DARK() });
            p.vline(r.left() + 0.5, r.shrink2(Vec2::new(0.0, 6.0)).y_range(), Stroke::new(1.0, BORDER()));
            let (c, s) = (r.center(), Stroke::new(1.5, if resp.hovered() || open.is_some() { theme::STRONG() } else { TEXT() }));
            for d in [-4.0, 1.5] {
                p.add(egui::Shape::line(vec![c + Vec2::new(d, -3.5), c + Vec2::new(d + 3.5, 0.0), c + Vec2::new(d, 3.5)], s));
            }
            if resp.has_focus() {
                p.rect_stroke(r, theme::rad(4), Stroke::new(2.0, theme::FOCUS()), egui::StrokeKind::Inside);
            }
            if open.is_none() {
                crate::icons::tip_text(resp, "All tabs", "Lists the tabs of this area, also those that do not fit.", None);
            }
        }
        if pick.is_some() {
            self.st.props_tab_request = pick;
            self.st.ws.tab_clicked = pick;
        }
    }

    /// The Mod kits dock tab exists only while the add-on is on (removed when it
    /// goes off, put back next to Preflight when it comes back).
    fn sync_modkit_tab(&mut self) {
        let on = crate::modkit_ui::on(&self.st);
        let have = self.dock.find_tab(&Tab::ModKits);
        match (on, have) {
            (false, Some(t)) => {
                let _ = self.dock.remove_tab(t);
            }
            // unless the user closed it in this workspace
            (true, None) if !self.st.ws.layout.hidden.iter().any(|h| h == "mod_kits") => crate::layout::insert_near(&mut self.dock, Tab::ModKits),
            _ => {}
        }
        self.st.modkit.tab_present = self.dock.find_tab(&Tab::ModKits).is_some();
    }

    fn show_requested_tab(&mut self) {
        if let Some(t) = self.st.props_tab_request.take() {
            // a panel opened in this very frame has no tab yet
            if matches!(t, Tab::AddonPanel(_)) {
                self.sync_addon_tabs();
            }
            // a closed panel opens again when something asks for it
            if self.dock.find_tab(&t).is_none() && !matches!(t, Tab::AddonPanel(_)) && (t != Tab::ModKits || crate::modkit_ui::on(&self.st)) {
                self.set_panel(t, true);
            }
            self.st.ws.max_area &= t == Tab::Viewport;
            if let Some(i) = self.dock.find_tab(&t) {
                let _ = self.dock.set_active_tab(i);
                // a closed strip opens when something asks for a panel in it
                let under = self.dock.find_tab(&Tab::Viewport).and_then(|v| v.node.parent()).map(|p| p.right());
                if t != Tab::Viewport && i.surface == egui_dock::SurfaceIndex::main() && Some(i.node) == under {
                    self.st.ws.layout.bottom_closed = false;
                    self.st.ws.bottom_front = Some(t);
                }
            }
        }
    }

    // -------------------------------------------------------------- workspaces

    fn set_panel(&mut self, t: Tab, on: bool) {
        let name = crate::layout::tab_name(&t).unwrap_or_default();
        self.st.ws.layout.hidden.retain(|h| h != name);
        match (on, self.dock.find_tab(&t)) {
            (true, None) => crate::layout::insert_near(&mut self.dock, t),
            (false, Some(p)) => {
                let _ = self.dock.remove_tab(p);
                self.st.ws.layout.hidden.push(name.into());
            }
            _ => {}
        }
        self.st.ws.changed = true;
    }

    /// The workspace as it is now.
    fn snapshot(&mut self) -> crate::layout::WorkspaceFile {
        let mut l = self.st.ws.layout.clone();
        let kits_closed = l.hidden.iter().any(|h| h == "mod_kits");
        // right after a switch egui still has the windows of the workspace before
        let ctx = self.st.modify_ctx().filter(|_| self.dock_drawn);
        crate::layout::read(&mut self.dock, &mut l, &|i| crate::layout::window_rect(ctx.as_ref()?, i));
        if kits_closed {
            l.hidden.push("mod_kits".into());
        }
        if self.grid_mode != 0 {
            // the bottom area is enlarged for the siren pattern right now: keep its own share
            under_views_share(&mut l.dock, self.split[0]);
        }
        l.views = crate::views::to_layout(&mut self.st);
        let w = &self.st.ws;
        crate::layout::WorkspaceFile {
            format: crate::layout::FORMAT.into(),
            version: crate::layout::VERSION,
            name: w.name.clone(),
            preset: w.preset.clone(),
            layout: l,
            keymap: w.keymap.to_file(),
            navigation: w.nav.clone(),
            theme: w.theme.clone(),
            unknown: w.unknown.clone(),
            custom: w.custom,
            based_on: w.based_on.clone(),
            as_written: w.as_written.clone(),
        }
    }

    fn apply_workspace(&mut self, ctx: &egui::Context, f: &crate::layout::WorkspaceFile) {
        self.dock = crate::layout::build(&f.layout);
        self.dock_drawn = false;
        self.split = [NORMAL_SPLIT, GRID_SPLIT, UV_SPLIT];
        self.grid_mode = 0;
        crate::modal::cancel(&mut self.st);
        set_workspace(&mut self.st, ctx, f);
        crate::views::from_layout(&mut self.st, &f.layout.views);
        self.st.ws.changed = true;
        self.st.viewport_dirty = true;
        self.st.status = format!("Workspace: {}", f.name);
    }

    /// Studio and Sirens each keep their own workspace. The first time a product is
    /// opened it gets its built-in one, as from the Workspace menu.
    fn to_product(&mut self, ctx: &egui::Context, p: crate::launcher::Product) {
        use crate::launcher::Product;
        let is = |f: &crate::layout::WorkspaceFile| if f.preset == "sirens" { Product::Sirens } else { Product::Studio };
        let now = self.snapshot();
        let from = is(&now);
        if from == p {
            return;
        }
        let kept = self.st.ws.other.take().or_else(|| {
            let mut f = self.keep_workspace.then(|| crate::layout::WorkspaceFile::load_kept(&crate::layout::product_path(p), "Your saved workspace")).flatten()?;
            if let crate::preset_rev::Settled::Tell(text) = crate::preset_rev::settle(&mut f) {
                self.st.ws.notice = Some(text);
            }
            Some(f)
        });
        let f = kept.filter(|f| is(f) == p).unwrap_or_else(|| if p == Product::Sirens { crate::onboarding::first_sirens(&now) } else { crate::layout::builtin("upfit").unwrap() });
        if self.keep_workspace {
            if let Err(e) = now.save(&crate::layout::product_path(from)) {
                log::warn!("workspace of {} not kept: {e}", from.name());
            }
        }
        self.st.ws.other = Some(now);
        self.apply_workspace(ctx, &f);
        self.st.status = p.name().into();
    }

    /// Switch, save, import and export workspaces; write the current one when it changed.
    fn do_workspace(&mut self, ctx: &egui::Context) {
        match self.st.ws.request.take() {
            Some("file.import") => crate::import_ui::import_dialog(&mut self.st),
            Some("file.merge") => crate::import_ui::merge_dialog(&mut self.st),
            Some("wsdump") => {
                let l = self.workspace_dump();
                self.logln(format!("ui-script: {l}"));
            }
            _ => {}
        }
        for t in std::mem::take(&mut self.st.ws.todo) {
            use crate::workspace::Todo;
            match t {
                Todo::Apply(f) => self.apply_workspace(ctx, &f),
                Todo::Panel(t, on) => self.set_panel(t, on),
                Todo::Product(p) => self.to_product(ctx, p),
                Todo::Import(p) => match crate::layout::WorkspaceFile::load(&p) {
                    Ok((mut f, notes)) => {
                        f.custom = true;
                        self.apply_workspace(ctx, &f);
                        if !notes.is_empty() {
                            self.st.ws.notice = Some(format!("Workspace {:?} is in use. Parts of the file this Upfit does not know were left out:\n{}", f.name, notes.join("\n")));
                        }
                    }
                    Err(e) => self.st.ws.notice = Some(format!("{} was not loaded: {e}. Your workspace is unchanged.", p.file_name().unwrap_or_default().to_string_lossy())),
                },
                Todo::Export(p) => {
                    let f = crate::layout::WorkspaceFile { custom: true, based_on: None, ..self.snapshot() };
                    self.st.status = f.save(&p).map(|_| format!("Workspace exported to {}", p.display())).unwrap_or_else(|e| e);
                }
                Todo::SaveAs(name) => {
                    let mut f = crate::layout::WorkspaceFile { custom: true, based_on: None, ..self.snapshot() };
                    f.name = name;
                    let p = crate::layout::file_for(&f.name);
                    // the list shows the file's name
                    f.name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    match f.save(&p) {
                        Ok(()) => {
                            self.st.status = format!("Workspace saved as {}", f.name);
                            self.st.ws.name = f.name;
                            self.st.ws.custom = true;
                            self.st.ws.based_on = None;
                            self.st.ws.saved = crate::layout::saved();
                            self.st.ws.changed = true;
                        }
                        Err(e) => self.st.ws.notice = Some(e),
                    }
                }
            }
        }
        if std::mem::take(&mut self.st.ws.theme_changed) {
            set_theme(&mut self.st, ctx);
        }
        // panels can only be moved with the mouse: look once after each release
        // (and once more in the next frame: a click on a tab reaches the dock after this)
        let now = ctx.input(|i| i.pointer.any_released());
        let released = std::mem::replace(&mut self.st.ws.released, now) || now;
        if now {
            ctx.request_repaint();
        }
        if released || self.st.ws.changed || self.st.ws.open_panels.is_empty() {
            self.st.ws.open_panels = self.dock.iter_all_tabs().filter_map(|(_, t)| crate::layout::tab_name(t)).collect();
        }
        if self.keep_workspace && (released || self.st.ws.changed) {
            self.st.ws.changed = false;
            let f = self.snapshot();
            let t = f.text();
            if t != self.st.ws.written {
                if let Err(e) = f.save(&crate::layout::current_path()) {
                    self.st.status = format!("Workspace not saved: {e}");
                }
                self.st.ws.written = t;
            }
        }
    }

    /// Dock structure for scripts.
    fn workspace_dump(&mut self) -> String {
        let f = self.snapshot();
        let l = &f.layout;
        let addon: Vec<String> = self.dock.iter_all_tabs().filter(|(_, t)| matches!(t, Tab::AddonPanel(_))).map(|(_, t)| format!("{t:?}")).collect();
        format!(
            "wsdump: {} | dock {} | floating {} | hidden [{}] | add-on tabs [{}] | views quad {} [{}] shading [{}] active {} | undo {} | doc {} | file {:016x} | {}",
            crate::workspace::dump(&self.st), l.dock.text(), l.floating.len(), l.hidden.join(" "), addon.join(" "),
            l.views.quad, l.views.views.join(" "), l.views.shading.join(" "), l.views.active, self.st.history.undo_depth(), crate::ui_script::doc_hash(&self.st),
            {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                f.text().hash(&mut h);
                h.finish()
            },
            crate::preset_rev::dump(&f),
        )
    }

    /// One dock tab per open add-on panel, next to Preflight; it goes when the panel is
    /// closed or the add-on is switched off.
    fn sync_addon_tabs(&mut self) {
        let want = crate::addon_tools::open_slots(&self.st);
        let have: Vec<u16> = self.dock.iter_all_tabs().filter_map(|(_, t)| if let Tab::AddonPanel(s) = t { Some(*s) } else { None }).collect();
        for s in have.iter().filter(|s| !want.contains(s)) {
            if let Some(t) = self.dock.find_tab(&Tab::AddonPanel(*s)) {
                let _ = self.dock.remove_tab(t);
            }
        }
        for s in want.iter().filter(|s| !have.contains(s)) {
            crate::layout::insert_near(&mut self.dock, Tab::AddonPanel(*s));
        }
    }

    fn auto_active(&self) -> bool {
        self.st.args.screenshot.is_some() || self.st.args.window_shot.is_some()
    }

    fn wants_preflight(&self) -> bool {
        self.st.args.preflight || self.st.args.validate.is_some()
    }

    fn validate_dialog(&mut self, ctx: &egui::Context) {
        if let Some(files) = rfd::FileDialog::new().add_filter("Exported vehicle (.yft, .ytd)", &["yft", "ytd"]).pick_files() {
            if !files.is_empty() {
                self.st.preflight.run_files(ctx, files);
                self.st.props_tab_request = Some(Tab::Preflight);
            }
        }
    }

    fn apply_cli_view_options(&mut self, ctx: &egui::Context) {
        // --ref-image VIEW=PATH
        for l in crate::refimage_ui::apply_cli(&mut self.st) {
            self.logln(format!("refimage: {l}"));
        }
        crate::bones_panel::apply_cli(&mut self.st);
        crate::collision_panel::apply_cli(&mut self.st);
        crate::meta_panel::apply_cli(&mut self.st);
        crate::export_panel::apply_cli(&mut self.st);
        for l in crate::lighting_panel::apply_cli(&mut self.st) {
            self.logln(format!("lighting: {l}"));
        }
        for l in crate::siren_grid_ui::apply_cli(&mut self.st) {
            self.logln(format!("siren grid: {l}"));
        }
        let a = self.st.args.clone();
        if let Some(name) = &a.select {
            if let Some(s) = &self.st.scene {
                let lname = name.to_lowercase();
                let hit = s
                    .nodes
                    .iter()
                    .position(|n| n.name == *name)
                    .or_else(|| s.nodes.iter().position(|n| n.name.to_lowercase().contains(&lname)));
                if let Some(i) = hit {
                    self.st.select(Some(i), true);
                    self.st.recompute_masks();
                } else {
                    self.logln(format!("--select: no node matching {name:?}"));
                }
            }
        }
        // several parts selected at once (object level, click order = list order)
        if let Some(list) = &a.select_nodes {
            if let Some(s) = &self.st.scene {
                let idx: Vec<usize> = list.split(',').filter_map(|name| s.nodes.iter().position(|n| n.name == name.trim())).collect();
                if !idx.is_empty() {
                    self.st.selection.nodes = idx.clone();
                    self.st.select(idx.last().copied(), true);
                    self.st.selection_changed();
                }
            }
        }
        if let Some(h) = &a.hide {
            if let Some(s) = &self.st.scene {
                for name in h.split(',') {
                    if let Some(i) = s.nodes.iter().position(|n| n.name == name) {
                        self.st.hidden[i] = true;
                    }
                }
                self.st.draws_dirty = true;
                self.st.recompute_masks();
            }
        }
        if let Some(name) = &a.material {
            if let Some(s) = &self.st.scene {
                let lname = name.to_lowercase();
                let hit = s
                    .materials
                    .iter()
                    .position(|m| m.name == *name)
                    .or_else(|| s.materials.iter().position(|m| m.name.to_lowercase().contains(&lname)));
                match hit {
                    Some(i) => {
                        self.st.select_material(Some(i), true);
                        self.st.recompute_masks();
                        if a.frame_selected && a.select.is_none() {
                            self.st.frame_material_pending = Some(i);
                        }
                    }
                    None => self.logln(format!("--material: no material matching {name:?}")),
                }
            }
        }
        for spec in &a.set {
            let Some((k, v)) = spec.split_once('=') else {
                self.logln(format!("--set {spec}: expected param=value"));
                continue;
            };
            let (k, v) = (k.trim().to_string(), v.trim().to_string());
            let ok = match k.as_str() {
                "shader" => self.st.edit_selected_with(&format!("Shader -> {v}"), None, |m| upfit_export::material::retemplate(m, &v)),
                "preset" => {
                    let p = (v != "none").then(|| v.to_ascii_lowercase());
                    self.st.edit_selected("Paint preset", None, |m| {
                        m.preset = p.clone();
                        true
                    })
                }
                "name" => self.st.edit_selected("Rename material", None, |m| {
                    m.name = v.clone();
                    true
                }),
                _ => {
                    let parts: Vec<&str> = v.split(',').collect();
                    let floats: Vec<f32> = parts.iter().filter_map(|x| x.trim().parse().ok()).collect();
                    let val = if !floats.is_empty() && floats.len() == parts.len() {
                        let mut r = [0.0f32; 4];
                        for (i, f) in floats.iter().take(4).enumerate() {
                            r[i] = *f;
                        }
                        upfit_scene::ParamValue::Vectors(vec![r])
                    } else {
                        upfit_scene::ParamValue::Texture((v != "none").then(|| v.clone()))
                    };
                    self.st.edit_selected(&format!("Set {k}"), None, |m| match (&val, m.param_value(&k).cloned()) {
                        (upfit_scene::ParamValue::Vectors(nv), Some(upfit_scene::ParamValue::Vectors(mut old))) if !old.is_empty() => {
                            old[0] = nv[0];
                            m.set_param_value(&k, upfit_scene::ParamValue::Vectors(old))
                        }
                        _ => m.set_param_value(&k, val.clone()),
                    })
                }
            };
            let msg = format!("--set {spec}: {}", if ok { "applied" } else { "not applied (no selected material has it)" });
            self.logln(msg);
        }
        for l in self.st.apply_selection_cli() {
            self.logln(l);
        }
        for l in crate::modify_panel::apply_cli(&mut self.st) {
            self.logln(format!("mesh: {l}"));
        }
        crate::local_axis::apply_cli(&mut self.st);
        for l in crate::copy_ui::apply_cli(&mut self.st) {
            self.logln(format!("copy: {l}"));
        }
        for l in crate::library_panel::apply_cli(&mut self.st, ctx) {
            self.logln(format!("library: {l}"));
        }
        for l in crate::presets_ui::apply_cli(&mut self.st, ctx) {
            self.logln(format!("presets: {l}"));
        }
        for l in crate::health_panel::apply_cli(&mut self.st) {
            self.logln(format!("health: {l}"));
        }
        for l in crate::addons_ui::apply_cli(&mut self.st) {
            self.logln(format!("addons: {l}"));
        }
        for l in crate::lod_panel::apply_cli(&mut self.st, ctx) {
            self.logln(format!("lods: {l}"));
        }
        if let Some(d) = a.save_project.clone() {
            self.st.save_project(Some(d));
            let msg = self.st.status.clone();
            self.logln(msg);
        }
        if a.frame_selected && (a.select.is_some() || a.material.is_none()) {
            self.st.frame_sel_pending = true;
        }
        if a.isolate {
            self.st.isolate = true;
            self.st.recompute_masks();
        }
        if let Some(o) = &a.orbit {
            let v: Vec<f32> = o.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if v.len() == 2 {
                self.st.cam.yaw = v[0].to_radians();
                self.st.cam.pitch = v[1].to_radians();
            }
        }
        // UV editor options (after --select: Edit UV opens the selected part)
        for l in crate::uv_editor::apply_cli(&mut self.st) {
            self.logln(format!("uv: {l}"));
        }
    }

    fn global_shortcuts(&mut self, ctx: &egui::Context) {
        use crate::keys::hit;
        let save = ctx.input(|i| hit(i, "file.save"));
        if save {
            if self.st.project_dir.is_some() {
                self.st.save_project(None);
            } else {
                self.save_as_dialog();
            }
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (undo, redo) = ctx.input(|i| (hit(i, "edit.undo"), hit(i, "edit.redo")));
        if undo {
            self.st.undo();
        }
        if redo {
            self.st.redo();
        }
        let (f, home, i, h, unhide, esc, o) = ctx.input(|i| (hit(i, "view.frame_sel"), hit(i, "view.frame_all"), hit(i, "view.isolate"), hit(i, "view.hide"), hit(i, "view.unhide"), hit(i, "cancel"), hit(i, "file.open")));
        if f {
            self.st.frame_sel_pending = true;
        }
        if home {
            self.st.frame_all_pending = true;
        }
        if i {
            self.st.isolate = !self.st.isolate;
            self.st.draws_dirty = true;
        }
        if h {
            self.st.hide_selected();
        }
        if unhide {
            self.st.unhide_all();
        }
        crate::selection_ui::shortcuts(&mut self.st, ctx);
        if esc {
            self.st.select(None, false);
            self.st.selection.clear();
            self.st.selection_changed();
        }
        if o {
            self.open_dialog(ctx);
        }
    }

    fn save_as_dialog(&mut self) {
        let Some(s) = self.st.scene.as_ref().filter(|s| s.doc.is_some()) else {
            self.st.status = "Save: open a model or project first".into();
            return;
        };
        let stem = s.path.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "vehicle".into());
        // scripted runs name the folder (`--save-as-path`), the Windows dialog cannot be driven
        if let Some(p) = self.st.args.save_as_path.clone().or_else(|| rfd::FileDialog::new().set_title("Save Upfit project (folder)").set_file_name(format!("{stem}.upfit")).save_file()) {
            let p = if p.extension().is_some_and(|e| e == "upfit") { p } else { p.with_extension("upfit") };
            self.st.save_project(Some(p));
        }
    }

    fn open_project_dialog(&mut self, ctx: &egui::Context) {
        if let Some(p) = rfd::FileDialog::new().set_title("Open Upfit project (.upfit folder)").pick_folder() {
            self.st.open(ctx, p);
        }
    }

    fn open_dialog(&mut self, ctx: &egui::Context) {
        let mut dialog = rfd::FileDialog::new();
        if let Some(d) = sample_files().first().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(d);
        }
        if let Some(p) = dialog
            .add_filter("Vehicle models (.z3d, .yft, .rpf, .glb, .fbx, .obj)", &["z3d", "yft", "rpf", "glb", "gltf", "fbx", "obj"])
            .add_filter("ZModeler3 project", &["z3d"])
            .add_filter("GTA V vehicle (.yft + .ytd)", &["yft"])
            .add_filter("GTA V pack (dlc.rpf, vehicles.rpf)", &["rpf"])
            .add_filter("glTF binary", &["glb", "gltf"])
            .add_filter("Autodesk FBX", &["fbx"])
            .add_filter("Wavefront OBJ", &["obj"])
            .pick_file()
        {
            self.st.open(ctx, p);
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if std::mem::take(&mut self.st.open_asked) {
            self.open_dialog(&ctx);
        }
        egui::Panel::top("menubar")
            .frame(egui::Frame::new().fill(BG_DARK()).inner_margin(Margin::symmetric(8, 4)))
            .show(ui, |ui| {
                egui::MenuBar::new().ui(ui, |ui| {
                    // logo
                    let (r, _) = ui.allocate_exact_size(Vec2::new(18.0, 18.0), Sense::hover());
                    crate::brand::paint(ui.painter(), crate::brand::Art::Mark, r.min, 18.0);
                    ui.label(RichText::new("Upfit").font(FontId::new(crate::theme::pt(13.0), theme::bold())).color(TEXT()));
                    ui.add_space(8.0);
                    self.menus(ui, &ctx);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(s) = &self.st.scene {
                            ui.label(RichText::new(&s.file_name).color(TEXT_DIM()));
                        }
                    });
                });
            });
    }

    /// The menus in the order of the workspace's tool: ZModeler has File, View, Edit;
    /// what Upfit has besides follows after a line.
    fn menus(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let zmod = self.st.ws.preset == "zmodeler";
        let blender = self.st.ws.preset == "blender";
        let m = ui.menu_button("File", |ui| {
            if zmod {
                self.file_menu_zmod(ui, ctx);
            } else {
                self.file_menu(ui, ctx);
            }
        });
        crate::ui_script::probe("menubar_file", m.response.rect);
        if zmod {
            let m = ui.menu_button("View", |ui| {
                crate::workspace_ui::view_menu_zmod(&mut self.st, ui);
                crate::walk_ui::menu_item(&mut self.st, ui);
                ui.separator();
                let m = crate::menu::sub(ui, "", "Upfit view options", |ui| self.view_menu(ui));
                crate::ui_script::probe("menu_upfit_view", m.response.rect);
            });
            crate::ui_script::probe("menubar_view", m.response.rect);
        }
        let m = ui.menu_button("Edit", |ui| self.edit_menu(ui));
        crate::ui_script::probe("menubar_edit", m.response.rect);
        if zmod {
            ui.separator();
        }
        let sm = ui.menu_button("Select", |ui| crate::selection_ui::select_menu(&mut self.st, ui));
        crate::ui_script::probe("menubar_select", sm.response.rect);
        let tm = ui.menu_button("Tools", |ui| {
            crate::menu::scrolled(ui, "tools_menu", |ui| {
                crate::addons_ui::tools_menu(&mut self.st, ui);
                ui.separator();
                // only while the Mod kits add-on is on
                if crate::modkit_ui::on(&self.st) {
                    crate::modkit_ui::tools_menu(&mut self.st, ui);
                    ui.separator();
                }
                crate::checks_ui::tools_menu(&mut self.st, ui);
                crate::verify_ui::tools_menu(&mut self.st, ui);
                crate::bake_ui::tools_menu_item(&mut self.st, ui, "menu_bake");
                // one group per scriptable add-on that is on, in a menu of their own (round 190)
                crate::addon_tools::tools_menu(&mut self.st, ui);
            });
        });
        crate::ui_script::probe("menubar_tools", tm.response.rect);
        if !zmod {
            let m = ui.menu_button("View", |ui| self.view_menu(ui));
            crate::ui_script::probe("menubar_view", m.response.rect);
        }
        let wm = ui.menu_button("Workspace", |ui| crate::workspace_ui::menu(&mut self.st, ui));
        crate::ui_script::probe("menubar_workspace", wm.response.rect);
        let hm = ui.menu_button("Help", |ui| {
            crate::onboarding::help_menu(&mut self.st, ui);
            let r = crate::menu::btn(ui, "app.about", "About Upfit");
            crate::ui_script::probe("menu_about", r.rect);
            if crate::icons::tip(r, "app.about", None).clicked() {
                ui.close();
                crate::commands::run(&mut self.st, "app.about");
            }
            crate::updates::menu(&mut self.st, ui);
        });
        crate::ui_script::probe("menubar_help", hm.response.rect);
        if blender {
            ui.separator();
            crate::workspace_ui::blender_tabs(&mut self.st, ui);
        }
    }

    /// ZModeler's File menu (his screenshot z04) for the entries Upfit has; everything else of
    /// Upfit's own File menu is under "More".
    fn file_menu_zmod(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.set_min_width(210.0);
        let can_save = self.st.scene.as_ref().is_some_and(|s| s.doc.is_some());
        let key = crate::keys::label;
        let item = |ui: &mut egui::Ui, on: bool, t: &str, k: String, name: &str| {
            let id = match name {
                "exit" => "app.exit",
                "open" => "file.open",
                "save" | "save_as" => "file.save",
                "import" => "file.import",
                "merge" => "file.merge",
                _ => "file.export",
            };
            let r = crate::menu::add(ui, on, id, t, |b| b.shortcut_text(k));
            crate::ui_script::probe(&format!("zfile_{name}"), r.rect);
            if r.clicked() {
                ui.close();
            }
            r.clicked()
        };
        if item(ui, true, "Open file…", key("file.open"), "open") {
            self.open_dialog(ctx);
        }
        if item(ui, can_save && self.st.project_dir.is_some(), "Save", key("file.save"), "save") {
            self.st.save_project(None);
        }
        if item(ui, can_save, "Save As…", String::new(), "save_as") {
            self.save_as_dialog();
        }
        ui.separator();
        if item(ui, true, "Import…", key("file.import"), "import") {
            crate::import_ui::import_dialog(&mut self.st);
        }
        if item(ui, can_save, "Merge…", key("file.merge"), "merge") {
            crate::import_ui::merge_dialog(&mut self.st);
        }
        if item(ui, true, "Export…", key("file.export"), "export") {
            crate::commands::run(&mut self.st, "file.export");
        }
        ui.separator();
        let m = crate::menu::sub(ui, "", "Recent File", |ui| self.recent_menu(ui, ctx));
        crate::ui_script::probe("zfile_recent", m.response.rect);
        ui.separator();
        let m = crate::menu::sub(ui, "", "More", |ui| self.file_menu(ui, ctx));
        crate::ui_script::probe("zfile_more", m.response.rect);
        ui.separator();
        start_item(&mut self.st, ui);
        if item(ui, true, "Exit", key("app.exit"), "exit") {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn recent_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // also the files of earlier runs
        let list: Vec<PathBuf> = self.st.launcher.recent.iter().map(|r| r.path.clone()).collect();
        if list.is_empty() {
            ui.label(RichText::new("No recent files").color(TEXT_FAINT()));
        }
        for p in list {
            let name = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if ui.button(name).on_hover_text(p.display().to_string()).clicked() {
                ui.close();
                self.st.open(ctx, p);
            }
        }
    }

    fn file_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
                        let r = crate::menu::btn(ui, "file.open", format!("Open file…                {}", crate::keys::label("file.open")));
                        crate::ui_script::probe("menu_open", r.rect);
                        if r.clicked() {
                            ui.close();
                            self.open_dialog(&ctx);
                        }
                        if crate::menu::btn(ui, "file.open", "Open project (.upfit folder)…").clicked() {
                            ui.close();
                            self.open_project_dialog(&ctx);
                        }
                        let can_save = self.st.scene.as_ref().is_some_and(|s| s.doc.is_some());
                        if crate::menu::add(ui, can_save && self.st.project_dir.is_some(), "file.save", format!("Save project              {}", crate::keys::label("file.save")), |b| b).clicked() {
                            ui.close();
                            self.st.save_project(None);
                        }
                        if crate::menu::add(ui, can_save, "file.save", "Save project as…", |b| b).clicked() {
                            ui.close();
                            self.save_as_dialog();
                        }
                        // Import (OBJ / glTF / GLB / FBX), Export ▸ OBJ, import reports
                        ui.separator();
                        crate::import_ui::file_menu(&mut self.st, ui);
                        ui.separator();
                        if !sample_files().is_empty() {
                            crate::menu::sub(ui, "", "Open sample", |ui| {
                                for p in sample_files() {
                                    if ui.button(p.file_name().unwrap_or_default().to_string_lossy()).clicked() {
                                        ui.close();
                                        self.st.open(&ctx, p.clone());
                                    }
                                }
                            });
                        }
                        crate::menu::sub(ui, "", "Recent", |ui| self.recent_menu(ui, ctx));
                        ui.separator();
                        let has_doc = self.st.scene.as_ref().is_some_and(|s| s.doc.is_some());
                        if crate::menu::add(ui, has_doc && !self.st.preflight.is_running(), "panel.preflight", "Check this car", |b| b).clicked() {
                            ui.close();
                            self.st.run_preflight_doc(&ctx);
                            self.st.props_tab_request = Some(Tab::Preflight);
                        }
                        if crate::menu::btn(ui, "", "Check model files (.yft, .ytd)…").clicked() {
                            ui.close();
                            self.validate_dialog(&ctx);
                        }
                        if crate::menu::btn(ui, "", "Batch export…").on_hover_text("Builds the packages of many projects in one go. You can keep working.").clicked() {
                            ui.close();
                            crate::batch_dialog::open(&mut self.st);
                        }
                        let why = crate::commands::blocked(&mut self.st, "file.compare");
                        let r = crate::menu::add(ui, why.is_none(), "file.compare", "Compare with another file…", |b| b);
                        crate::ui_script::probe("menu_compare", r.rect);
                        if crate::icons::tip(r, "file.compare", why.as_deref()).clicked() {
                            ui.close();
                            crate::commands::run(&mut self.st, "file.compare");
                        }
                        ui.separator();
                        if self.st.ws.preset != "zmodeler" {
                            start_item(&mut self.st, ui);
                        }
                        let r = crate::menu::btn(ui, "app.exit", "Exit");
                        crate::ui_script::probe("menu_exit", r.rect);
                        if r.clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
    }

    fn edit_menu(&mut self, ui: &mut egui::Ui) {
                        let ul = self.st.history.undo_label().map(|l| format!("Undo {l}")).unwrap_or_else(|| "Undo".into());
                        if crate::menu::add(ui, self.st.history.can_undo(), "edit.undo", format!("{ul}      {}", crate::keys::label("edit.undo")), |b| b).clicked() {
                            ui.close();
                            self.st.undo();
                        }
                        let rl = self.st.history.redo_label().map(|l| format!("Redo {l}")).unwrap_or_else(|| "Redo".into());
                        if crate::menu::add(ui, self.st.history.can_redo(), "edit.redo", format!("{rl}      {}", crate::keys::label("edit.redo")), |b| b).clicked() {
                            ui.close();
                            self.st.redo();
                        }
                        ui.separator();
                        // the command search in every preset (Blender has it in this menu too)
                        let r = crate::menu::add(ui, true, "app.search", "Search commands…", |b| b.shortcut_text(crate::keys::label("app.search")));
                        crate::ui_script::probe("menu_search", r.rect);
                        if crate::icons::tip(r, "app.search", None).clicked() {
                            ui.close();
                            crate::commands::run(&mut self.st, "app.search");
                        }
                        ui.separator();
                        ui.label(RichText::new(format!("{} undo steps · {} redo", self.st.history.undo_depth(), self.st.history.redo_depth())).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
    }

    fn view_menu(&mut self, ui: &mut egui::Ui) {
                        if crate::menu::btn(ui, "view.frame_all", format!("Frame all          {}", crate::keys::label("view.frame_all"))).clicked() {
                            self.st.frame_all_pending = true;
                            ui.close();
                        }
                        if crate::menu::btn(ui, "view.frame_sel", format!("Frame selected     {}", crate::keys::label("view.frame_sel"))).clicked() {
                            self.st.frame_sel_pending = true;
                            ui.close();
                        }
                        // the ZModeler preset has it in its own View menu, one level up
                        if self.st.ws.preset != "zmodeler" {
                            crate::walk_ui::menu_item(&mut self.st, ui);
                            crate::view_window::menu_item(&mut self.st, ui, "menu_view_window");
                        }
                        if crate::menu::check(ui, "view.isolate", &mut self.st.isolate, format!("Isolate selection   {}", crate::keys::label("view.isolate"))).changed() {
                            self.st.draws_dirty = true;
                        }
                        if crate::menu::check(ui, "", &mut self.st.glow, "Emissive glow").changed() {
                            self.st.viewport_dirty = true;
                        }
                        if crate::menu::check(ui, "view.grid", &mut self.st.grid, "Grid").changed() {
                            self.st.viewport_dirty = true;
                        }
                        if crate::menu::check(ui, "view.textured", &mut self.st.textures_on, "Textures").changed() {
                            self.st.viewport_dirty = true;
                        }
                        // normal + specular maps (and placeholder-diffuse shading)
                        let r = crate::menu::check(ui, "", &mut self.st.detail_maps, "Detail maps").on_hover_text("Normal and specular maps from each material's shader (interior trim grain, panel relief). Off = flat shading as before; also faster on weak GPUs.");
                        crate::ui_script::probe("menu_detail_maps", r.rect);
                        if r.changed() {
                            self.st.viewport_dirty = true;
                        }
                        if crate::menu::check(ui, "", &mut self.st.vertex_colors, "Tint by vertex colours").changed() {
                            self.st.viewport_dirty = true;
                        }
                        crate::vertex_paint::view_menu(&mut self.st, ui);
                        if crate::menu::check(ui, "display.bones", &mut self.st.show_bones, "Bones & dummies").on_hover_text("Bone lines, axes of dummies, move handles on the selection").changed() {
                            self.st.viewport_dirty = true;
                        }
                        let mut axes = crate::dummy_ui::shows_axes(&self.st);
                        let r = crate::menu::check(ui, "", &mut axes, "Axes of dummies").on_hover_text("Shows every dummy as small axes in all views, also while Bones & dummies is off. A selected dummy is always shown.");
                        crate::ui_script::probe("menu_dummy_axes", r.rect);
                        if r.changed() {
                            self.st.ws.layout.dummy_axes = Some(axes);
                            self.st.ws.changed = true;
                        }
                        let mut col = self.st.col.show;
                        if crate::menu::check(ui, "display.collision", &mut col, "Collision").on_hover_text("Collision meshes in the colour of their surface material, the car itself see-through. In polygon mode a click picks collision faces.").changed() {
                            crate::collision_panel::set_show(&mut self.st, col);
                        }
                        crate::lighting_panel::view_menu(&mut self.st, ui);
                        crate::meta_panel::view_menu(&mut self.st, ui);
                        let mut layers = self.st.ws.layout.scene_layers;
                        let r = crate::menu::check(ui, "display.scene_layers", &mut layers, "Show scene layers").on_hover_text("List a ZModeler file's scene layers (Layer 0, Layer 1, ...) in the scene tree. Off: the tree starts at the vehicle's own parts. Changes the list only, never the file.");
                        crate::ui_script::probe("menu_scene_layers", r.rect);
                        if r.changed() {
                            crate::tree::show_layers(&mut self.st, layers);
                        }
                        if crate::menu::check(ui, "", &mut self.st.mat_highlight, "Highlight selected material").changed() {
                            self.st.draws_dirty = true;
                        }
                        crate::menu::sub(ui, "", "Level of detail", |ui| {
                            for l in [LodFilter::L(0), LodFilter::L(1), LodFilter::L(2), LodFilter::L(3), LodFilter::L(4), LodFilter::All] {
                                let on = self.st.lod == l;
                                if crate::menu::radio(ui, "", on, l.label()).clicked() {
                                    self.st.set_lod(l);
                                    ui.close();
                                }
                            }
                        });
                        ui.separator();
                        if crate::menu::btn(ui, "view.unhide", "Unhide all").clicked() {
                            self.st.hidden.iter_mut().for_each(|h| *h = false);
                            self.st.draws_dirty = true;
                            ui.close();
                        }
                        if crate::menu::btn(ui, "", "Reset panel layout (keys and colours stay)").clicked() {
                            let f = crate::preset_rev::arrangement_only(&self.st.ws);
                            self.st.ws.todo.push(crate::workspace::Todo::Apply(Box::new(f)));
                            ui.close();
                        }
                        let wm = crate::menu::sub(ui, "", "Workspace", |ui| crate::workspace_ui::menu(&mut self.st, ui));
                        crate::ui_script::probe("view_workspace", wm.response.rect);
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        if !self.st.ws.layout.status_bar {
            return;
        }
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(BG_DARK()).inner_margin(Margin::symmetric(10, 3)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // right side first so the (truncating) status message gets the remainder
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // the graphics card is in Help > About
                        if self.st.ws.layout.status_switches {
                            crate::workspace_ui::status_switches(&mut self.st, ui);
                        }
                        if let Some((s, c)) = crate::preflight::status_text(&self.st.preflight) {
                            ui.label(RichText::new(format!("Preflight: {s}")).size(crate::theme::pt(11.5)).color(c));
                            ui.separator();
                        }
                        if self.st.history.is_dirty() {
                            let j = if self.st.project.is_some() && !self.st.project_diverged { ", kept in the project" } else { "" };
                            ui.label(RichText::new({ let n = self.st.history.undo_depth(); format!("{n} unsaved change{}{j}", if n == 1 { "" } else { "s" }) }).size(crate::theme::pt(11.5)).color(TEXT()));
                            ui.separator();
                        }
                        if !self.st.selection.is_empty() || self.st.selection.mode.is_sub() {
                            let t = if self.st.selection.mode.is_sub() { crate::subsel::status_text(&self.st) } else { self.st.selection.summary() };
                            ui.label(RichText::new(format!("Selection: {t}")).size(crate::theme::pt(11.5)).color(theme::SEL_TEXT()));
                            ui.separator();
                        }
                        if let Some(s) = &self.st.scene {
                            ui.label(
                                RichText::new(format!(
                                    "{} / {} tris ({}) · {} verts · {} materials · {} textures",
                                    fmt_n(self.st.visible_tris as u64),
                                    fmt_n(s.total_tris as u64),
                                    self.st.lod.label(),
                                    fmt_n(s.vertices.len() as u64),
                                    s.materials.len() - 1,
                                    s.textures.iter().filter(|t| t.on_gpu).count(),
                                ))
                                .size(crate::theme::pt(11.5))
                                .color(TEXT_DIM()),
                            );
                            ui.separator();
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            if let Some((stage, f)) = self.st.progress() {
                                ui.add(egui::Spinner::new().size(crate::theme::pt(12.0)));
                                ui.add(
                                    egui::ProgressBar::new(f)
                                        .desired_width(140.0)
                                        .desired_height(8.0)
                                        .fill(ACCENT())
                                        .corner_radius(crate::theme::rad(4)),
                                );
                                ui.label(RichText::new(stage).size(crate::theme::pt(11.5)).color(TEXT()));
                                crate::import_ui::cancel_button(&mut self.st, ui);
                            }
                            // Selected mode chip + what the next click will do
                            if self.st.scene.as_ref().is_some_and(|s| s.doc.is_some()) {
                                let on = self.st.selmode.on;
                                let txt = RichText::new(crate::selected_mode::chip_text(&self.st)).size(crate::theme::pt(11.0)).strong().color(if on { crate::theme::STRONG() } else { TEXT() });
                                let mut b = egui::Button::new(txt).small();
                                b = b.fill(if on { crate::theme::ON() } else { crate::theme::over(18) });
                                if on {
                                    b = b.stroke(Stroke::new(1.0, theme::ON_EDGE()));
                                }
                                // ZModeler has this switch at the right end
                                if !self.st.ws.layout.status_switches {
                                    let r = ui.add(b).on_hover_text("Space switches it. On: tools change the selection. Off: they change what is under the cursor.");
                                    crate::ui_script::probe("status_sel", r.rect);
                                    if r.clicked() {
                                        crate::selected_mode::toggle(&mut self.st);
                                    }
                                }
                                let atool = crate::addon_tools::pick_text(&self.st);
                                let hint = atool.is_some();
                                let nc = atool.unwrap_or_else(|| crate::selected_mode::next_click(&self.st));
                                if !nc.is_empty() {
                                    ui.add(egui::Label::new(RichText::new(nc).size(crate::theme::pt(11.5)).color(if hint || self.st.selmode.armed.is_some() || self.st.axis.axis_mode { ORANGE() } else { TEXT() })).truncate());
                                    if hint {
                                        crate::ui_script::probe("status_atool_pick", ui.min_rect());
                                    }
                                    ui.separator();
                                }
                            }
                            ui.add(egui::Label::new(RichText::new(&self.st.status).size(crate::theme::pt(11.5)).color(TEXT_DIM())).truncate());
                        });
                    });
                });
            });
    }

    fn run_bench(&mut self, ctx: &egui::Context, t_ui: Instant) {
        let Some(secs) = self.st.args.bench else { return };
        if self.st.scene.is_none() {
            return;
        }
        let gpu_sync = self.st.args.gpu_sync;
        let Some(b) = self.bench.as_mut() else { return };
        let now = Instant::now();
        let start = *b.start.get_or_insert(now);
        if let Some(last) = b.last {
            b.intervals.push((now - last).as_secs_f64() * 1000.0);
        }
        b.last = Some(now);
        // auto-orbit so every frame is a real re-render
        self.st.cam.yaw += 0.01;
        let t = Instant::now();
        if self.st.views.quad {
            // the split renders inside viewport_ui; measure what it rendered this frame
            // (sum over panes) and ask for the next frame's redraw
            let a = self.st.views.active;
            if self.st.args.bench_panes == "active" {
                self.st.views.panes[a].dirty = true;
            } else {
                self.st.viewport_dirty = true;
            }
            if gpu_sync {
                self.st.renderer.wait_idle();
            }
            let ms = std::mem::take(&mut self.st.views.frame_render_ms) + t.elapsed().as_secs_f64() * 1000.0;
            b.render_ms.push(ms);
        } else {
            self.st.viewport_dirty = true;
            self.st.render_if_dirty();
            if gpu_sync {
                self.st.renderer.wait_idle();
            }
            b.render_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        b.ui_ms.push(t_ui.elapsed().as_secs_f64() * 1000.0);
        ctx.request_repaint();
        if (now - start).as_secs_f32() >= secs {
            let b = self.bench.take().unwrap();
            let stats = |v: &[f64]| {
                let mut s = v.to_vec();
                s.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let avg = s.iter().sum::<f64>() / s.len().max(1) as f64;
                let p = |q: f64| s.get(((s.len() as f64 - 1.0) * q) as usize).copied().unwrap_or(0.0);
                (avg, p(0.5), p(0.99), s.len())
            };
            let (ia, i50, i99, n) = stats(&b.intervals[1..]);
            let (ra, r50, r99, _) = stats(&b.render_ms);
            let (ua, _, u99, _) = stats(&b.ui_ms);
            let size = self.st.renderer.size().unwrap_or([0, 0]);
            let s = self.st.scene.as_ref().unwrap();
            let line = format!(
                "BENCH {} {}x{} vsync={} gpu_sync={} layout={}: {} frames, presented {:.1} fps (interval avg {:.2} / p50 {:.2} / p99 {:.2} ms); viewport render{} avg {:.3} / p50 {:.3} / p99 {:.3} ms; whole ui() avg {:.3} / p99 {:.3} ms; {} tris, {} draws",
                s.file_name, size[0], size[1], !self.st.args.no_vsync, gpu_sync, if self.st.views.quad { format!("quad({} panes redraw)", self.st.args.bench_panes) } else { "single".into() }, n, 1000.0 / ia, ia, i50, i99,
                if gpu_sync { " (encode+submit+GPU wait)" } else { " (encode+submit CPU)" }, ra, r50, r99, ua, u99,
                self.st.visible_tris, s.draws.len()
            );
            let line = format!(
                "{line}; lod {} textured {} ({} GPU textures) vertex_colors {}",
                self.st.lod.label(),
                self.st.textures_on,
                s.textures.iter().filter(|t| t.on_gpu).count(),
                self.st.vertex_colors
            );
            self.logln(line);
            self.flush_log();
            if !self.auto_active() {
                crate::import_ui::close_now(&mut self.st);
            }
        }
    }

    fn flush_log(&self) {
        if let Some(p) = &self.st.args.log {
            let _ = std::fs::write(p, self.log.join("\n") + "\n");
        }
    }

    fn run_auto(&mut self, ctx: &egui::Context) {
        if self.bench.is_some() {
            return;
        }
        for l in std::mem::take(&mut self.st.lighting.grid.script_log) {
            self.logln(format!("siren grid: {l}"));
        }
        for l in crate::ui_script::take_log() {
            self.logln(format!("ui-script: {l}"));
        }
        for l in crate::health_panel::take_log(&mut self.st) {
            self.logln(format!("health: {l}"));
        }
        for l in crate::batch_dialog::take_log(&mut self.st) {
            self.logln(format!("batch: {l}"));
        }
        for l in crate::presets_ui::take_log(&mut self.st) {
            self.logln(format!("presets: {l}"));
        }
        for l in crate::lod_panel::take_log(&mut self.st) {
            self.logln(format!("lods: {l}"));
        }
        for l in crate::addon_tools::take_log(&mut self.st) {
            self.logln(format!("add-on tools: {l}"));
        }
        for l in crate::addons_ui::take_log(&mut self.st) {
            self.logln(format!("addons: {l}"));
        }
        for l in std::mem::take(&mut self.st.selmode.log) {
            self.logln(format!("selected mode: {l}"));
        }
        for l in std::mem::take(&mut self.st.axis.log) {
            self.logln(format!("local axis: {l}"));
        }
        // scripted dialog input, a running batch and a pending health report finish
        // before the screenshot (no-ops without the matching CLI flags)
        if matches!(self.auto, Auto::Settle(_)) && (crate::ui_script::running() || crate::health_panel::busy(&self.st) || (self.st.batch.busy() && self.st.args.batch_run) || crate::lod_panel::busy(&self.st)) {
            ctx.request_repaint();
            return;
        }
        if matches!(self.auto, Auto::Settle(_)) && crate::siren_grid_ui::script_running(&self.st) {
            // scripted grid input (--siren-grid-script) runs before the screenshot
            ctx.request_repaint();
            return;
        }
        match self.auto {
            Auto::Idle => {}
            Auto::Settle(n) if n > 0 => {
                self.auto = Auto::Settle(n - 1);
                ctx.request_repaint();
            }
            Auto::Settle(_) => {
                if let Some(p) = self.st.args.screenshot.clone() {
                    self.st.viewport_dirty = true;
                    self.st.render_if_dirty();
                    match self.st.renderer.read_output() {
                        Some(img) => match img.save(&p) {
                            Ok(()) => self.logln(format!("viewport screenshot {}x{} -> {}", img.width(), img.height(), p.display())),
                            Err(e) => self.logln(format!("save failed: {e}")),
                        },
                        None => self.logln("readback failed".into()),
                    }
                }
                if self.st.args.window_shot.is_some() {
                    let slot = self.shot_slot.clone();
                    let ctx2 = ctx.clone();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                        *slot.lock().unwrap() = Some(img);
                        ctx2.request_repaint();
                    })));
                    self.auto = Auto::WindowShot;
                } else {
                    self.auto = Auto::Done(2);
                }
                ctx.request_repaint();
            }
            Auto::WindowShot => {
                let shot = self.shot_slot.lock().unwrap().take();
                if let Some(img) = shot {
                    let p = self.st.args.window_shot.clone().unwrap();
                    let [w, h] = img.resolution();
                    let mut out = image::RgbaImage::new(w as u32, h as u32);
                    for (dst, px) in out.pixels_mut().zip(img.pixels().iter()) {
                        *dst = image::Rgba(px.to_array());
                    }
                    match out.save(&p) {
                        Ok(()) => self.logln(format!("window screenshot {w}x{h} -> {}", p.display())),
                        Err(e) => self.logln(format!("save failed: {e}")),
                    }
                    self.auto = Auto::Done(1);
                }
                ctx.request_repaint();
            }
            Auto::Done(n) if n > 0 => {
                self.auto = Auto::Done(n - 1);
                ctx.request_repaint();
            }
            Auto::Done(_) => {
                self.flush_log();
                crate::import_ui::close_now(&mut self.st);
            }
        }
    }
}

/// Bring an existing project in line with the edited document (materials + sub-mesh
/// assignment) as one journaled batch, then save. Returns the number of ops.
fn sync_project(dir: &Path, doc: &upfit_scene::Scene) -> anyhow::Result<usize> {
    use upfit_project::doc::MaterialDoc;
    use upfit_project::{Op, Project};
    let mut p = Project::open(dir).map_err(|e| anyhow::anyhow!("{e}"))?;
    let cur = p.scene();
    if cur.meshes.len() != doc.meshes.len() {
        anyhow::bail!("{} holds different geometry ({} meshes, document {}): use Save project as…", dir.display(), cur.meshes.len(), doc.meshes.len());
    }
    let (old_n, new_n) = (cur.materials.len(), doc.materials.len());
    let mut ops = Vec::new();
    for i in old_n..new_n {
        ops.push(Op::AddMaterial { index: i, material: Box::new(MaterialDoc::from_material(&doc.materials[i])) });
    }
    for i in 0..old_n.min(new_n) {
        let (a, b) = (MaterialDoc::from_material(&cur.materials[i]), MaterialDoc::from_material(&doc.materials[i]));
        if a != b {
            ops.push(Op::SetMaterial { material: i, from: Box::new(a), to: Box::new(b) });
        }
    }
    for (mi, m) in doc.meshes.iter().enumerate() {
        for (si, s) in m.submeshes.iter().enumerate() {
            let Some(from) = cur.meshes[mi].submeshes.get(si).map(|x| x.material) else { anyhow::bail!("mesh {mi}: sub-mesh layout differs") };
            if from != s.material {
                ops.push(Op::SetSubmeshMaterial { mesh: mi, submesh: si, from, to: s.material });
            }
        }
    }
    for i in (new_n..old_n).rev() {
        ops.push(Op::RemoveMaterial { index: i, material: Box::new(MaterialDoc::from_material(&cur.materials[i])) });
    }
    // vertex paint: colour deltas + light-ID properties
    ops.extend(crate::vertex_paint::project_sync_ops(cur, doc, p.node_ids()));
    // lighting: document properties (siren / light setting, siren limit)
    ops.extend(crate::lighting_panel::project_sync_ops(cur, doc));
    let n = ops.len();
    if n > 0 {
        p.execute(Op::Batch { label: "Materials editor".into(), ops }).map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    p.save().map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(n)
}

pub(crate) fn fmt_n(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// File > Start screen.
fn start_item(st: &mut State, ui: &mut egui::Ui) {
    let r = crate::menu::btn(ui, "app.start_screen", "Start screen");
    crate::ui_script::probe("menu_start_screen", r.rect);
    if crate::icons::tip(r, "app.start_screen", None).clicked() {
        ui.close();
        crate::commands::run(st, "app.start_screen");
    }
}

fn fmt_k(n: u32) -> String {
    if n >= 1000 {
        format!("{:.1}k", n as f32 / 1000.0)
    } else {
        n.to_string()
    }
}

fn to_srgb_color(c: [f32; 3]) -> Color32 {
    let f = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        let s = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0).round() as u8
    };
    Color32::from_rgb(f(c[0]), f(c[1]), f(c[2]))
}

// ------------------------------------------------------------------------------------------
// Dock tabs

struct Viewer<'a> {
    st: &'a mut State,
}

impl TabViewer for Viewer<'_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::unique(("upfit-tab", *tab))
    }


    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        let t = crate::layout::panel_title(self.st, tab);
        // room for the icon that `on_tab_button` paints
        if self.st.ws.tab_icons.contains(tab) {
            format!("{}{t}", "\u{a0}".repeat(self.st.ws.tab_pad)).into()
        } else {
            t.into()
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        // Blender's vertical tab strip stands in for this area's tab bar
        if self.st.ws.props_tabs.contains(tab) {
            crate::workspace_ui::props_strip(self.st, ui, *tab);
        }
        // round 204: where each panel is, for the guides
        crate::ui_script::probe(&format!("panel_{tab:?}"), ui.max_rect().intersect(ui.clip_rect()));
        match tab {
            Tab::Structure => padded(ui, |ui| crate::structure_ui::panel_ui(self.st, ui)),
            Tab::Viewport => viewport_ui(self.st, ui),
            Tab::Uv => crate::uv_editor::tab_ui(self.st, ui),
            Tab::Scene => scene_tree_ui(self.st, ui),
            Tab::Properties if self.st.ws.props_tabs.contains(tab) => {
                egui::ScrollArea::vertical().id_salt("props_scroll").auto_shrink([false, false]).show(ui, |ui| padded(ui, |ui| properties_ui(self.st, ui)));
            }
            Tab::Properties => padded(ui, |ui| properties_ui(self.st, ui)),
            Tab::Materials => padded(ui, |ui| crate::materials_editor::materials_ui(self.st, ui)),
            // the whole panel scrolls: a long list of checks used to push its own rows, and "Check a trial export"
            // below them, out of reach
            Tab::Preflight => padded(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("preflight_panel").auto_shrink([false, false]).show(ui, |ui| {
                    preflight_ui(self.st, ui);
                    crate::ui_script::scroll_pending(ui);
                });
            }),
            Tab::VertexPaint => padded(ui, |ui| crate::vertex_paint::panel_ui(self.st, ui)),
            Tab::Rig => padded(ui, |ui| crate::bones_panel::rig_ui(self.st, ui)),
            Tab::Collision => padded(ui, |ui| crate::collision_panel::panel_ui(self.st, ui)),
            Tab::Meta => padded(ui, |ui| crate::meta_panel::meta_ui(self.st, ui)),
            Tab::Export => padded(ui, |ui| crate::export_panel::export_ui(self.st, ui)),
            Tab::Lighting => padded(ui, |ui| crate::lighting_panel::panel_ui(self.st, ui)),
            Tab::Library => padded(ui, |ui| crate::library_panel::panel_ui(self.st, ui)),
            Tab::Health => padded(ui, |ui| crate::health_panel::panel_ui(self.st, ui)),
            Tab::Lods => padded(ui, |ui| crate::lod_panel::panel_ui(self.st, ui)),
            Tab::Addons => padded(ui, |ui| crate::addons_ui::panel_ui(self.st, ui)),
            Tab::Modify => padded(ui, |ui| crate::modify_panel::panel_ui(self.st, ui)),
            Tab::ModKits => padded(ui, |ui| crate::modkit_ui::panel_ui(self.st, ui)),
            Tab::AddonPanel(s) => padded(ui, |ui| crate::addon_tools::panel_ui(self.st, ui, *s)),
            Tab::Notes => padded(ui, |ui| crate::notes_ui::panel_ui(self.st, ui)),
            Tab::Messages => padded(ui, |ui| crate::workspace_ui::messages_ui(self.st, ui)),
            Tab::SirenGrid => {
                egui::Frame::new().inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| crate::siren_grid_ui::grid_ui(self.st, ui));
            }
        }
    }

    fn is_closeable(&self, tab: &Tab) -> bool {
        matches!(tab, Tab::AddonPanel(_))
    }

    fn on_close(&mut self, tab: &mut Tab) -> egui_dock::tab_viewer::OnCloseResponse {
        if let Tab::AddonPanel(s) = tab {
            crate::addon_tools::close_panel(self.st, *s);
        }
        egui_dock::tab_viewer::OnCloseResponse::Close
    }

    /// Dock tab buttons as script probes (`tab_Preflight`, `tab_ModKits`, ...), so a
    /// scripted run can switch tabs with a real click (leaving the Mod kits panel ends its preview).
    fn on_tab_button(&mut self, tab: &mut Tab, response: &egui::Response) {
        if response.clicked() {
            self.st.ws.tab_clicked = Some(*tab);
        }
        self.st.ws.tab_rects.insert(*tab, response.rect);
        let (id, about) = crate::layout::tab_about(tab);
        if self.st.ws.tab_icons.contains(tab) {
            let p = response.ctx.layer_painter(response.layer_id).with_clip_rect(response.interact_rect);
            let addon = if let Tab::AddonPanel(s) = tab { format!("addon.{}", crate::addon_tools::slot_id(self.st, *s)) } else { String::new() };
            let id = if crate::icons::has(&addon) { addon.as_str() } else { id };
            crate::icons::paint(&p, id, Pos2::new(response.rect.left() + 15.0, response.rect.center().y), 16.0, if response.hovered() { TEXT() } else { TEXT_DIM() });
        }
        let name = crate::layout::panel_title(self.st, tab);
        crate::icons::tip_text(response.clone(), &name, about, None);
        match tab {
            Tab::AddonPanel(s) => {
                let id = crate::addon_tools::slot_id(self.st, *s);
                crate::ui_script::probe(&format!("tab_addon_{id}"), response.rect);
                // the close cross sits at the right end of the tab button
                crate::ui_script::probe(&format!("tabclose_addon_{id}"), Rect::from_center_size(Pos2::new(response.rect.right() - 12.0, response.rect.center().y), Vec2::splat(8.0)));
            }
            tab => crate::ui_script::probe_seen(&format!("tab_{tab:?}"), response.rect, response.interact_rect),
        }
    }

    fn scroll_bars(&self, tab: &Tab) -> [bool; 2] {
        match tab {
            // the vertical strip needs the whole height: the panel scrolls itself then
            Tab::Properties => [false, !self.st.ws.props_tabs.contains(tab)],
            _ => [false, false],
        }
    }

    fn clear_background(&self, tab: &Tab) -> bool {
        !matches!(tab, Tab::Viewport)
    }
}

fn padded(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().inner_margin(Margin::symmetric(10, 8)).show(ui, f);
}

// ---------------------------------------------------------------- viewport

/// "12 faces selected, 40 hidden".
fn view_counts(st: &State) -> String {
    use crate::selection::SelectMode;
    let (v, e, f) = st.sub.counts;
    let (n, what) = match st.selection.mode {
        SelectMode::Vertex => (v, ["vertex", "vertices"]),
        SelectMode::Edge => (e, ["edge", "edges"]),
        m if m.is_sub() => (f, ["face", "faces"]),
        _ => (st.selection.node_count(), ["object", "objects"]),
    };
    counts_text(n, what, st.hidden_faces.values().map(BTreeSet::len).sum())
}

/// `what` = the word for one and for any other number.
fn counts_text(n: usize, what: [&str; 2], hidden: usize) -> String {
    let count = |n: usize, what: [&str; 2]| format!("{} {}", fmt_n(n as u64), what[(n != 1) as usize]);
    let mut t = vec![];
    if n > 0 {
        t.push(format!("{} selected", count(n, what)));
    }
    if hidden > 0 {
        t.push(format!("{} hidden", count(hidden, ["face", "faces"])));
    }
    t.join(", ")
}

/// After a save. The first save into a folder also says that it is kept up to date from then on.
fn saved(target: &Path, first: bool) -> String {
    let name = target.file_name().unwrap_or(target.as_os_str()).to_string_lossy();
    format!("Saved {name}{}", if first { ". Every change is kept in it from now on." } else { "" })
}

/// Why a tool has nothing to work on: nothing is open, or a preview that cannot be changed.
pub fn no_model(st: &State) -> &'static str {
    if st.scene.is_some() {
        "This is a read-only preview. Import it to edit it (File ▸ Import model…)."
    } else {
        "Open a model or project first."
    }
}

/// A tool that could not run. `why` may be an error of a library crate that says "not done: ..." itself.
pub fn not_done(what: &str, why: &dyn std::fmt::Display) -> String {
    let why = why.to_string();
    let why = why.strip_prefix("not done: ").unwrap_or(&why).trim_end_matches('.');
    format!("{what} was not done: {why}. Nothing was changed.")
}

fn no_undo(what: &str, why: &dyn std::fmt::Display) -> String {
    format!("This step could not be {what}. Save a copy with File ▸ Save project as… and please report it. ({why})")
}

/// A save that did not work: what is left, and what to try.
fn not_saved(e: &anyhow::Error) -> String {
    format!("Not saved: {e:#}. Your changes are still open. Try File ▸ Save project as… with another folder.")
}

/// Nothing is open: one panel says so and offers the way on (the side panels stay quiet).
fn invitation(st: &mut State, ui: &mut egui::Ui, rect: Rect) {
    let w = 380.0f32.min(rect.width() - 40.0);
    let at = Rect::from_min_size(Pos2::new(rect.center().x - w * 0.5, rect.center().y - 60.0), Vec2::new(w, 120.0));
    let mut u = ui.new_child(UiBuilder::new().max_rect(at).layout(Layout::top_down(Align::Min)));
    u.label(RichText::new("Open a model or project").font(FontId::new(theme::pt(21.0), theme::bold())).color(TEXT()));
    u.add_space(2.0);
    u.add(egui::Label::new(RichText::new("Opens .z3d, .yft, .rpf, .fbx, .obj, .glb and Upfit projects. You can also drop a file here.").color(TEXT_DIM())).wrap());
    u.add_space(10.0);
    let r = u.add(egui::Button::new(RichText::new("Open file…").color(theme::MAIN_TEXT())).fill(ACCENT()).min_size(Vec2::new(96.0, 28.0)));
    crate::ui_script::probe("view_open_file", r.rect);
    st.open_asked |= r.clicked();
}

/// Viewport controls hint (bottom-left of the one-pane layout), from the current keymap.
fn controls_hint(st: &State) -> String {
    let mut t = st.ws.nav.hint();
    for (id, what) in [("view.frame_sel", "frame"), ("view.frame_all", "all"), ("view.isolate", "isolate"), ("view.hide", "hide")] {
        let k = crate::keys::label(id);
        if !k.is_empty() {
            t.push_str(&format!(" · {k} {what}"));
        }
    }
    t
}

pub(crate) fn viewport_ui(st: &mut State, ui: &mut egui::Ui) {
    // the same for the view in a window of its own, which has no tool strip and no columns
    let own = st.views.own.drawing;
    // one pane (the active view fills the viewport, as before) or ZModeler's
    // four-view split; `views::begin` lays the panes out and makes the pane under the pointer
    // (or the one a drag started in) active, with its camera loaded into `st.cam`
    let area = ui.available_rect_before_wrap();
    let _ = ui.allocate_rect(area, Sense::hover());
    // header, tool shelf and sidebar of the workspace
    let area = if own { area } else { crate::workspace_ui::around_views(st, ui, area) };
    // round 190: the tools are a strip of their own above the views
    let fixed = st.ws.layout.view_rows && !own;
    let strip_h = if fixed { crate::strip::measure(st, ui.ctx(), area.width()) } else { 0.0 };
    let strip = Rect::from_min_max(area.min, Pos2::new(area.right(), (area.top() + strip_h).min(area.bottom() - 80.0)));
    let area = if fixed { Rect::from_min_max(strip.left_bottom(), area.max) } else { area };
    crate::views::begin(st, ui, area);
    let vis = crate::views::visible(st);
    let quad = st.views.quad || own;
    let (ip, live) = crate::view_window::here(st);
    crate::views::load(st, ip);
    // the scene images go into these slots so overlays painted below land on top of them
    let mut img_slots: [Option<egui::layers::ShapeIdx>; crate::views::PANES] = Default::default();
    let mut resps: [Option<egui::Response>; crate::views::PANES] = Default::default();
    let mut fuis: Vec<Option<egui::Ui>> = (0..crate::views::PANES).map(|_| None).collect();
    let main_ui = ui;
    for &i in &vis {
        // a floating view draws and listens in its own layer
        fuis[i] = crate::views::float_ui(st, main_ui, area, i);
        let ui: &mut egui::Ui = fuis[i].as_mut().unwrap_or(&mut *main_ui);
        img_slots[i] = Some(ui.painter().add(egui::Shape::Noop));
        // a UV pane handles its own input (its canvas)
        if st.views.panes[i].kind.is_3d() {
            resps[i] = Some(ui.interact(st.views.panes[i].rect, egui::Id::unique(("upfit_viewport_pane", i)), Sense::click_and_drag()));
        }
    }
    let rect = st.views.panes[ip].rect;
    let resp_opt = resps[ip].clone();
    st.viewport_rect = rect;
    if live && st.frame_all_pending && !st.views.panes[ip].kind.is_3d() {
        // Home / Frame all over the UV pane frames the UVs
        st.frame_all_pending = false;
        crate::uv_editor::frame_request(st, false);
    }
    // a transform that follows the mouse owns the pointer
    let ui: &mut egui::Ui = fuis[ip].as_mut().unwrap_or(&mut *main_ui);
    let modal_owns = !live || crate::modal::input(st, ui);
    st.views.click_free = false;
    if let Some(resp) = resp_opt.clone().filter(|_| !modal_owns) {
    // ---- input
    // the sub-selection gizmo owns LMB on its handles (before picking / rectangles)
    // the Move-axis gizmo, then the pivot helper, then the mesh gizmo
    // reference image handles / calibration clicks own the pointer first
    let ref_owns = crate::refimage_ui::input(st, ui, rect, ip);
    // whether a tool owned the right button BEFORE the handlers below end it on a
    // right-click (then the click only cancels; no menu)
    let tool_before = crate::view_menu::tool_active(st) || ref_owns;
    let axis_owns = ref_owns || crate::local_axis::input(st, ui, rect);
    // Interaction: Move after a copy owns the next drag
    let copy_owns = !axis_owns && crate::copy_ui::input(st, ui, &resp);
    let pivot_owns = !axis_owns && !copy_owns && !st.lighting.stage_on && crate::pivot_helper::input(st, ui, rect);
    let gizmo_owns = axis_owns || copy_owns || pivot_owns || crate::mesh_gizmo::input(st, ui, rect);
    // vertex paint: an armed brush/gradient owns LMB (Alt+LMB still orbits)
    let vp_owns = crate::vertex_paint::viewport_input(st, ui, &resp, rect);
    let painting = vp_owns || gizmo_owns;
    let (prim, mid, sec, mods) = ui.input(|i| (i.pointer.primary_down(), i.pointer.middle_down(), i.pointer.secondary_down(), i.modifiers));
    let alt = mods.alt;
    // the navigation style decides what a drag does to the camera
    let nav = st.ws.nav.resolve(prim, mid, sec, mods);
    if resp.drag_started() {
        st.ws.orbit_pivot = (st.ws.nav.orbit_selection && nav == Some(crate::keys::Nav::Orbit)).then(|| crate::workspace::selection_centre(st)).flatten();
    }
    if resp.dragged() {
        let d = resp.drag_delta();
        if d != Vec2::ZERO {
            match nav {
                Some(crate::keys::Nav::Pan) => st.cam.pan(d.x, d.y, rect.height()),
                Some(crate::keys::Nav::Orbit) => {
                    if st.cam.basis.is_some() && st.ws.nav.orbit_leaves_fixed {
                        crate::views::leave_fixed(st, ip);
                    }
                    if st.cam.basis.is_some() {
                        // fixed orthographic views do not orbit
                        crate::views::orbit_refused(st);
                    } else {
                        let k = if st.ws.nav.invert_orbit { -1.0 } else { 1.0 };
                        st.cam.orbit_about(d.x * k, d.y * k, st.ws.orbit_pivot);
                    }
                }
                Some(crate::keys::Nav::Zoom) => st.cam.zoom(-d.y * 4.0),
                Some(crate::keys::Nav::Fov) => {
                    if !st.cam.ortho {
                        st.cam.fov_y = (st.cam.fov_y * (d.y * 0.004).exp()).clamp(5f32.to_radians(), 110f32.to_radians());
                        st.status = format!("Field of view {:.0}°", st.cam.fov_y.to_degrees());
                    }
                }
                None => {}
            }
            // a camera move redraws this pane only
            st.views.panes[ip].dirty = true;
        }
    }
    if resp.drag_stopped() {
        crate::views::orbit_drag_ended(st);
    }
    // the create / polygon tools own the next clicks and drags in a 3D view
    let lmb_free = prim && !alt && !mid && nav.is_none();
    let create_owns = crate::create_ui::view_input(st, ui, &resp, rect, ip, lmb_free && !painting);
    // ZModeler's Move / Rotate tool on whole objects
    let tool_owns = !create_owns && crate::modal::tool_drag(st, ui, &resp, lmb_free && !painting);
    let painting = painting || create_owns || tool_owns;
    // circle / lasso shapes replace the rectangle drag (and own polyline clicks)
    // ZModeler draws its selection shapes with the right button
    let rmb_select = st.ws.nav.right_drag_selects && sec && !prim && !alt && !mid && nav.is_none() && !vp_owns && !create_owns;
    let lasso_used = !create_owns && crate::lasso::input(st, ui, &resp, crate::lasso::Surface::View(ip), (lmb_free && !painting) || rmb_select);
    if !lasso_used {
        crate::selection_ui::rect_drag(st, ui, &resp, (lmb_free && !painting) || rmb_select);
    }
    if resp.hovered() {
        let scroll = crate::workspace::wheel(ui, &st.ws.nav);
        if scroll != 0.0 {
            // orthographic views zoom to the cursor
            let (nx, ny) = resp.hover_pos().map(|p| ((p.x - rect.left()) / rect.width() * 2.0 - 1.0, 1.0 - (p.y - rect.top()) / rect.height() * 2.0)).filter(|_| st.ws.nav.zoom_to_cursor).unwrap_or((0.0, 0.0));
            st.cam.zoom_at(scroll, nx, ny, rect.width() / rect.height().max(1.0));
            st.views.panes[ip].dirty = true;
        }
    }
    crate::subsel::update_hover(st, &resp);
    // the marks of dummies and bones, drawn later in this frame, may take this click only
    // when it is a plain select: an add-on, pivot, axis or armed tool waiting for a part owns it
    st.views.click_free = resp.clicked()
        && !alt
        && !painting
        && !lasso_used
        && crate::addon_tools::picking(st).is_none()
        && st.modify.pick.is_none()
        && !st.gizmo.picking_pivot
        && st.selmode.armed.is_none()
        && !st.axis.copy_pick
        && !st.pivot.placing;
    if lasso_used || create_owns {
        // the lasso / create tool used this click
    } else if resp.clicked() && !alt && !painting && crate::addon_tools::picking(st).is_some() {
        // an add-on waits for a part / point
        if let Some(pos) = resp.interact_pointer_pos() {
            crate::addon_tools::pick_click(st, pos);
        }
    } else if resp.clicked() && !alt && !painting && st.modify.pick.is_some() {
        if let Some(pos) = resp.interact_pointer_pos() {
            crate::modify_panel::pick_click(st, pos);
        }
    } else if resp.clicked() && !alt && !painting && st.gizmo.picking_pivot {
        if let Some(pos) = resp.interact_pointer_pos() {
            crate::mesh_gizmo::pick_pivot(st, pos);
        }
    } else if resp.clicked() && !alt && !painting && st.selmode.armed.is_some() {
        // Selected mode off, an operation is armed: apply it under the cursor
        if let Some(pos) = resp.interact_pointer_pos() {
            crate::selected_mode::armed_click(st, pos);
        }
    } else if resp.clicked() && !alt && !painting && st.axis.copy_pick {
        if let Some(pos) = resp.interact_pointer_pos() {
            crate::local_axis::pick_click(st, pos);
        }
    } else if resp.clicked() && !alt && !painting && st.pivot.placing {
        if let Some(pos) = resp.interact_pointer_pos() {
            crate::pivot_helper::place_click(st, pos);
        }
    } else if resp.clicked() && !alt && !painting {
        if let (Some(pos), Some(s)) = (resp.interact_pointer_pos(), &st.scene) {
            let nx = (pos.x - rect.left()) / rect.width() * 2.0 - 1.0;
            let ny = 1.0 - (pos.y - rect.top()) / rect.height() * 2.0;
            let (o, d) = st.cam.ray(nx, ny, rect.width() / rect.height());
            let how = ui.input(|i| crate::selection::Combine::from_modifiers(i.modifiers.shift, i.modifiers.command));
            let hit = s.pick_face(o, d, &crate::disable::pick_mask(st)).map(|(di, f, _)| (s.draws[di].node, s.draws[di].material, f));
            if st.selection.mode.is_sub() && s.doc.is_some() {
                // vertex / edge / polygon / element picking
                crate::subsel::click(st, pos, how);
            } else {
                match hit {
                    Some((n, _, _)) => st.selection.combine_nodes([n], how),
                    None if how == crate::selection::Combine::Replace => st.selection.nodes.clear(),
                    None => {}
                }
                let primary = st.selection.primary_node();
                st.select(primary, true);
                // viewport pick also selects the material under the cursor (Materials panel scrolls to it)
                st.select_material(hit.map(|h| h.1), true);
            }
            // the UV editor goes to the material and island of the clicked face
            crate::uv_editor::clicked_3d(st, hit);
        }
    }
    if resp.secondary_clicked() && !lasso_used && !create_owns {
        // an add-on's pick is cancelled the same way
        if crate::addon_tools::picking(st).is_some() {
            crate::addon_tools::cancel_pick(st, "right-click");
        }
        // right-click cancels an armed tool / pick (ZModeler)
        let cancelled = st.selmode.armed.is_some() || st.modify.pick.is_some() || st.axis.copy_pick || st.pivot.placing || st.gizmo.picking_pivot;
        if st.selmode.armed.is_some() {
            crate::selected_mode::disarm(st, "right-click");
        }
        if st.modify.pick.take().is_some() || st.axis.copy_pick || st.pivot.placing || st.gizmo.picking_pivot {
            st.axis.copy_pick = false;
            st.pivot.placing = false;
            st.gizmo.picking_pivot = false;
            st.status = "Pick cancelled (right-click)".into();
        }
        // with no tool in progress a right-click (no drag) opens the view menu (the
        // gizmo under the cursor does not count: it only owns the LEFT button; a held left
        // button = a drag in progress does)
        if !tool_before && !cancelled && !vp_owns && !prim {
            if let Some(pos) = resp.interact_pointer_pos() {
                crate::view_menu::on_right_click(st, ip, pos);
            }
        }
    }
    if resp.double_clicked() && !lasso_used && !create_owns {
        st.frame_sel_pending = true;
    }
    if st.frame_all_pending {
        st.frame_all_pending = false;
        st.frame_all();
    }
    if st.frame_sel_pending {
        st.frame_sel_pending = false;
        st.frame_selected();
    }
    if let Some(m) = st.frame_material_pending.take() {
        st.frame_material(m);
    }
    }
    // the view right-click menu (opened above by a right-click without drag)
    let ui = main_ui;
    crate::view_menu::show(st, ui);

    // ---- render + paint every visible pane (the active pane last, so the gizmo's
    // hit shapes kept for the next frame are the active pane's). Document / selection changes
    // (`viewport_dirty`) redraw every pane in this frame; a camera move redraws its pane only.
    let ppp = ui.ctx().pixels_per_point();
    // reference images reach the GPU before the panes render
    crate::refimage_ui::prepare(st);
    crate::collision_panel::sync_overlay(st);
    if !own {
        crate::lighting_panel::tick(st, ui.ctx());
    }
    if !quad {
        st.renderer.use_slot(ip);
        crate::lod_panel::pre_render(st);
    }
    if st.draws_dirty {
        st.recompute_masks();
    }
    let global = std::mem::take(&mut st.viewport_dirty);
    if global {
        // depth-tested vertex dots follow the render vertices (gizmo previews)
        crate::subsel::upload_dots(st);
        // the views of the other window show the change too
        (0..crate::views::PANES).filter(|i| !vis.contains(i)).for_each(|i| st.views.panes[i].dirty = true);
        if own {
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
        }
    }
    let (frame_all_views, frame_sel_views) = (st.views.frame_all_views, st.views.frame_sel_views);
    if own || !st.views.own_window() {
        // the window that is drawn last
        (st.views.frame_all_views, st.views.frame_sel_views) = (false, false);
    }
    // the controls hint gets its own bottom row in the one-pane layout (the ortho
    // read-outs move up above it); hidden first when the viewport is narrow
    let hint_text = controls_hint(st);
    let hint_w = ui.painter().layout_no_wrap(hint_text.clone(), FontId::new(crate::theme::pt(11.0), egui::FontFamily::Proportional), TEXT_FAINT()).size();
    let show_hint = !quad && st.views.panes[ip].kind.is_3d() && hint_w.x + 330.0 + 48.0 < area.width();
    let hint_pad = hint_w.y + 6.0;
    let mut readout_right = f32::MIN;
    let mut order: Vec<usize> = vis.iter().copied().filter(|&i| i != ip).collect();
    order.push(ip);
    let main_ui = ui;
    for &i in &order {
        let ui: &mut egui::Ui = fuis[i].as_mut().unwrap_or(&mut *main_ui);
        crate::views::load(st, i);
        let prect = st.views.panes[i].rect;
        if !prect.is_positive() {
            continue;
        }
        if !st.views.panes[i].kind.is_3d() {
            // the UV editor pane
            crate::uv_editor::pane_ui(st, ui, prect, !quad);
            if quad {
                crate::views::header_ui(st, ui, i);
            }
            if st.views.is_float(i) {
                crate::views::float_frame(st, ui, area, i);
            }
            continue;
        }
        // a pane frames the scene on its first draw after a load, unless something already
        // framed it (--frame-selected / --frame-node / F before the first draw: target or
        // distance no longer the fresh camera's)
        let fresh = {
            let d = crate::camera::Camera::default();
            st.cam.dist == d.dist && st.cam.target == d.target
        };
        let first = std::mem::take(&mut st.views.panes[i].needs_frame) && fresh;
        // an automatic frame whose pane changed size since (wrapped toolbars) and
        // whose camera nobody moved is redone for the new size
        let refit = !first
            && st.views.panes[i].auto.is_some_and(|(sz, dist, target, was)| {
                let covered = crate::views::safe_insets(st, i);
                ((sz - prect.size()).length() > 1.0 || was.iter().zip(covered).any(|(a, b)| (a - b).abs() > 1.0)) && dist == st.cam.dist && target == st.cam.target
            });
        if first || frame_all_views || refit {
            st.frame_all();
            st.viewport_dirty = false;
            st.views.panes[i].dirty = true;
        } else if frame_sel_views {
            st.frame_selected();
            st.viewport_dirty = false;
            st.views.panes[i].dirty = true;
        }
        st.renderer.use_slot(i);
        let px = [(prect.width() * ppp).round().max(1.0) as u32, (prect.height() * ppp).round().max(1.0) as u32];
        if st.renderer.ensure_size(&st.rs, px) {
            st.views.panes[i].dirty = true;
        }
        if (global || st.views.panes[i].dirty) && st.renderer.size().is_some() {
            let tr = std::time::Instant::now();
            st.render_now();
            st.views.frame_render_ms += tr.elapsed().as_secs_f64() * 1000.0;
            st.views.panes[i].dirty = false;
            st.views.panes[i].renders += 1;
            st.views.panes[i].last_ms = st.last_render_ms;
        }
        let Some(id) = st.renderer.texture_id else { continue };
        if let Some(slot) = img_slots[i] {
            ui.painter().set(slot, egui::Shape::image(id, prect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE));
        }
        let Some(pres) = resps[i].clone().or_else(|| resp_opt.clone()) else { continue };
        let mut pui = ui.new_child(UiBuilder::new().max_rect(prect).id_salt(("upfit_pane_ui", i)));
        pui.set_clip_rect(prect.intersect(ui.clip_rect()));
        // no marks on the stage of the light preview (and none that could be clicked)
        let marks = !st.lighting.stage_on;
        if marks {
            crate::bones_panel::viewport_overlay(st, &mut pui, i, prect, &pres);
        }
        // sub-selection dots / hover, normals display, gizmo + soft gradient
        crate::modify_panel::viewport_overlay(st, &mut pui, prect);
        crate::subsel::viewport_overlay(st, &mut pui, prect);
        crate::mesh_gizmo::paint(st, &mut pui, prect);
        crate::modal::paint(st, pui.painter(), prect);
        if marks {
            crate::pivot_helper::paint(st, &mut pui, prect);
            crate::siren_number_ui::paint(st, &pui, prect);
            crate::addon_tools::viewport_overlay(st, &pui, prect);
        }
        crate::local_axis::paint(st, &mut pui, prect);
        crate::vertex_paint::viewport_overlay(st, &pui, prect);
        crate::lighting_panel::viewport_overlay(st, &mut pui, prect);
        // marked UV seams on the edited part
        crate::uv_editor::viewport_overlay(st, &pui, prect);
        // wizard bone ring, mod-shop preview badge
        crate::modkit_ui::viewport_overlay(st, &pui, prect);
        if i == ip {
            if !quad {
                crate::lod_panel::viewport_overlay(st, &mut pui, prect);
            }
            crate::addons_ui::viewport_overlay(st, &mut pui, prect);
            crate::library_panel::viewport_drop(st, &mut pui, prect);
        }
        // lasso / brush, create preview (live primitive / polygon in progress)
        {
            let hov = ui.input(|inp| inp.pointer.hover_pos());
            crate::lasso::paint(st, pui.painter(), crate::lasso::Surface::View(i), prect, if i == ip { hov } else { None });
            crate::create_ui::paint(st, &pui, i, prect);
            crate::patch_ui::paint_flash(st, &pui, i, prect);
        }
        // reference image handles, calibration marks, control strip
        crate::refimage_ui::paint(st, &mut pui, prect, i, quad);
        let rx = crate::views::pane_overlay(st, &pui, i, if show_hint && !quad { hint_pad } else { 0.0 });
        if prect.contains(area.right_bottom() - Vec2::new(6.0, 6.0)) {
            readout_right = rx;
        }
        if quad {
            crate::views::header_ui(st, ui, i);
        }
        if st.views.is_float(i) {
            crate::views::float_frame(st, ui, area, i);
        }
    }
    let ui = main_ui;
    crate::views::load(st, st.views.active);
    crate::views::outline(st, ui);
    if own {
        return;
    }
    let rect = area;

    // ---- overlays
    let painter = ui.painter().clone();
    let small = FontId::new(crate::theme::pt(11.0), egui::FontFamily::Proportional);
    if fixed {
        crate::strip::show(st, ui, strip);
        for k in 0..5 {
            ui.painter().hline(area.x_range(), area.top() + 0.5 + k as f32, Stroke::new(1.0, theme::shade(110 - 20 * k)));
        }
    }
    // the one-pane layout's view bar (at the top)
    st.uv.single_bar_bottom = if !quad && !fixed && !st.ws.layout.header && st.scene.is_some() { crate::views::single_bar(st, ui, rect) } else { rect.top() };
    let bar_w = 0.0;
    let mut stats_w = 0.0;
    // no 3D stats over a UV pane in the bottom-right corner
    let corner = rect.right_bottom() - Vec2::new(6.0, 6.0);
    let uv_corner = crate::views::visible(st).into_iter().any(|i| !st.views.panes[i].kind.is_3d() && st.views.panes[i].rect.contains(corner));
    if let Some(s) = st.scene.as_ref().filter(|_| !uv_corner && !fixed) {
        let size = st.renderer.size().unwrap_or([0, 0]);
        let lines = format!(
            "{} tris ({}) · {} verts · {} draws · {} materials\n{}×{} px @{}x · 4× MSAA · cpu {:.2} ms",
            fmt_n(st.visible_tris as u64),
            st.lod.label(),
            fmt_n(s.vertices.len() as u64),
            s.draws.len(),
            s.materials.len() - 1,
            size[0],
            size[1],
            ppp,
            st.last_render_ms
        );
        // the stats never sit on the read-outs at the bottom-left (narrow window:
        // the same numbers are in the status bar)
        let g = painter.layout_no_wrap(lines, small.clone(), TEXT_DIM());
        let left = rect.right() - 12.0 - g.size().x;
        if left > readout_right + 12.0 {
            stats_w = g.size().x;
            painter.galley(Pos2::new(left, rect.bottom() - 10.0 - g.size().y), g, TEXT_DIM());
        }
    } else if st.loading.is_none() && st.scene.is_none() {
        invitation(st, ui, rect);
    }
    // how much is selected, and faces hidden at this moment: nothing else on screen says that some are missing
    if fixed && !uv_corner && st.scene.is_some() {
        let t = view_counts(st);
        crate::ui_script::shown("view counts", &t);
        if !t.is_empty() {
            let g = painter.layout_no_wrap(t, small.clone(), TEXT());
            let at = rect.right_bottom() - Vec2::new(14.0, 10.0) - g.size();
            painter.rect_filled(Rect::from_min_size(at, g.size()).expand2(Vec2::new(6.0, 3.0)), theme::rad(4), theme::float_bg(190));
            crate::ui_script::probe("view_counts", Rect::from_min_size(at, g.size()));
            painter.galley(at, g, TEXT());
        }
    }
    // loading card (also shown over the previous scene while a new one loads)
    if let Some((stage, f)) = st.progress() {
        let card = Rect::from_center_size(rect.center(), Vec2::new(300.0, 64.0));
        painter.rect_filled(card, crate::theme::rad(8), crate::theme::float_bg(235));
        painter.rect_stroke(card, crate::theme::rad(8), Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
        let name = st.loading_name();
        painter.text(card.left_top() + Vec2::new(14.0, 12.0), Align2::LEFT_TOP, format!("Loading {name}"), FontId::new(crate::theme::pt(13.0), theme::bold()), TEXT());
        painter.text(card.left_top() + Vec2::new(14.0, 30.0), Align2::LEFT_TOP, &stage, FontId::new(crate::theme::pt(11.5), egui::FontFamily::Proportional), TEXT_DIM());
        let bar = Rect::from_min_size(card.left_bottom() + Vec2::new(14.0, -14.0), Vec2::new(272.0, 4.0));
        painter.rect_filled(bar, crate::theme::rad(2), BORDER());
        painter.rect_filled(Rect::from_min_size(bar.min, Vec2::new(272.0 * f.clamp(0.0, 1.0), 4.0)), crate::theme::rad(2), ACCENT());
    }
    // controls hint: its own row at the bottom-left (the read-outs sit above it), only when it
    // fits next to the stats block - the first thing hidden when the window is narrow
    let hint = painter.layout_no_wrap(hint_text, small, TEXT_FAINT());
    if show_hint && hint.size().x + stats_w + bar_w + 48.0 < rect.width() {
        let at = rect.left_bottom() + Vec2::new(12.0 + bar_w, -10.0 - hint.size().y);
        // the grid lines ran through the words
        painter.rect_filled(Rect::from_min_size(at, hint.size()).expand2(Vec2::new(6.0, 3.0)), crate::theme::rad(4), crate::theme::float_bg(190));
        painter.galley(at, hint, TEXT_FAINT());
    }
    crate::walk_ui::paint(st, ui);
}

// ---------------------------------------------------------------- scene tree

fn scene_tree_ui(st: &mut State, ui: &mut egui::Ui) {
    // a library part dropped on the tree goes to the top level, whatever row it is over
    crate::library_panel::drop_area(st, ui, ui.max_rect());
    if st.ws.layout.scene_strip {
        crate::structure_ui::bottom_strip(st, ui);
    }
    // the level buttons stay in reach while the Structure panel is behind another
    if st.ws.layout.lods_right && ui.ctx().cumulative_frame_nr() > st.ws.structure_seen + 2 {
        egui::Frame::new().inner_margin(Margin { left: 6, right: 6, top: 6, bottom: 0 }).show(ui, |ui| crate::structure_ui::lod_row(st, ui));
    }
    egui::Frame::new().inner_margin(Margin { left: 6, right: 6, top: 6, bottom: 4 }).show(ui, |ui| {
        ui.add(
            egui::TextEdit::singleline(&mut st.filter)
                .hint_text("Filter parts…")
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(6, 3)),
        );
        // scripted runs type into the tree filter (rows below the fold)
        crate::ui_script::probe("tree_filter", ui.min_rect());
    });
    // refusal reasons for the node whose context menu is open (cached by revision)
    let menu_ref = st.copy.menu_node.filter(|&n| st.scene.as_ref().is_some_and(|s| n < s.nodes.len())).map(|n| (n, crate::copy_ui::refusals(st, n), crate::view_menu::tree_reasons(st, n)));
    // add-on commands whose node filter matches that node
    let menu_cmds = st.copy.menu_node.map(|n| (n, crate::addon_tools::node_commands(st, n))).unwrap_or((usize::MAX, vec![]));
    let mut menu_open: Option<usize> = None;
    let mut tree_action: Option<(usize, crate::copy_ui::TreeAction)> = None;
    // mod-part markers (kit cache follows the document)
    crate::modkit_ui::refresh(st);
    // instance counts (linked markers)
    crate::instance_ui::refresh(st);
    let Some(scene) = st.scene.as_ref() else {
        ui.add_space(8.0);
        ui.label(RichText::new("   The parts of the open model are listed here.").color(TEXT_FAINT()));
        return;
    };
    // a file's scene layers are not rows; say so when that hides a difference
    let layers = st.ws.layout.scene_layers;
    let mut show_layers = false;
    if let Some(h) = crate::tree::hint(scene, |i| st.hidden.get(i).copied().unwrap_or(false) || crate::disable::is_disabled(st, i)).filter(|_| !layers) {
        ui.horizontal_wrapped(|ui| {
            ui.add_space(6.0);
            let r = ui.label(RichText::new(h).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            crate::ui_script::probe("tree_layer_hint", r.rect);
            let r = ui.link(RichText::new("Show layers").size(crate::theme::pt(11.0)));
            crate::ui_script::probe("tree_layer_show", r.rect);
            show_layers = r.clicked();
        });
    }
    // flatten visible rows
    let filter = st.filter.to_lowercase();
    let left_out = crate::tree::left_out(scene, layers, st.ws.layout.lod_rows);
    let rows = crate::tree::rows(scene, &st.expanded, &filter, &left_out);
    // a level picked in a view lights the row that stands for it
    let shown_sel = st.selected.filter(|&i| i < scene.nodes.len()).map(|i| crate::tree::row_of(scene, &left_out, i));
    const ROW_H: f32 = 20.0;
    // `show_rows` adds the spacing it finds here to every row; with the default one the scroll offset
    // below fell short by the row's number times that, out of sight in a short outliner
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("tree");
    if st.scroll_to_selected {
        st.scroll_to_selected = false;
        if let Some(idx) = rows.iter().position(|(i, _)| Some(*i) == shown_sel) {
            let h = ui.available_height();
            sa = sa.vertical_scroll_offset((idx as f32 * ROW_H - h * 0.4).max(0.0));
        }
    }
    let mut toggle_expand = None;
    let mut toggle_vis = None;
    let mut tree_extra: Option<(usize, TreeExtra)> = None;
    let mut tree_disable: Option<(usize, bool)> = None;
    let mut new_sel = None;
    let mut frame = false;
    sa.show_rows(ui, ROW_H, rows.len(), |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for &(i, depth) in &rows[range] {
            let n = &scene.nodes[i];
            let w = ui.available_width();
            let (r, resp) = ui.allocate_exact_size(Vec2::new(w, ROW_H), Sense::click());
            let selected = shown_sel == Some(i);
            let in_sel = st.sel_mask.get(i).copied().unwrap_or(false);
            let p = ui.painter();
            if selected {
                p.rect_filled(r, CornerRadius::ZERO, theme::ACCENT_DIM());
                p.rect_filled(Rect::from_min_size(r.min, Vec2::new(3.0, r.height())), CornerRadius::ZERO, theme::FOCUS());
            } else if in_sel {
                p.rect_filled(r, CornerRadius::ZERO, if theme::depth() { theme::ACCENT_DIM().gamma_multiply(0.45) } else { Color32::from_rgba_unmultiplied(76, 141, 255, 22) });
            } else if resp.hovered() {
                p.rect_filled(r, CornerRadius::ZERO, crate::theme::over(10));
            }
            let x0 = r.left() + 6.0 + depth as f32 * 14.0;
            let cy = r.center().y;
            // expander
            if n.children.iter().any(|&c| !left_out[c] || scene.nodes[c].children.iter().any(|&g| !left_out[g])) {
                let ar = Rect::from_center_size(Pos2::new(x0 + 5.0, cy), Vec2::splat(14.0));
                let aresp = ui.interact(ar, ui.scope_id().with(("exp", i)), Sense::click());
                crate::ui_script::probe(&format!("tree_exp_{}", n.name), ar);
                let open = st.expanded.contains(&i) || !filter.is_empty();
                let c = if aresp.hovered() { TEXT() } else { TEXT_DIM() };
                let pts = if open {
                    vec![Pos2::new(x0 + 1.5, cy - 2.0), Pos2::new(x0 + 8.5, cy - 2.0), Pos2::new(x0 + 5.0, cy + 2.5)]
                } else {
                    vec![Pos2::new(x0 + 3.0, cy - 3.5), Pos2::new(x0 + 7.5, cy), Pos2::new(x0 + 3.0, cy + 3.5)]
                };
                ui.painter().add(egui::Shape::convex_polygon(pts, c, Stroke::NONE));
                if aresp.clicked() {
                    toggle_expand = Some(i);
                }
            }
            // icon of the node's kind (from the icon set); the old triangle / diamond with text-only labels
            let ic = Pos2::new(x0 + 19.0, cy);
            let visible = st.vis.get(i).copied().unwrap_or(true);
            let dim = |c: Color32| if visible { c } else { c.gamma_multiply(0.4) };
            let kind = crate::tree::kind_icon(n);
            if crate::workspace_ui::labels(st).icons() {
                crate::icons::paint(ui.painter(), kind, ic, 16.0, dim(theme::tree_icon(n.has_mesh)));
            } else if n.has_mesh {
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![Pos2::new(ic.x, ic.y - 4.0), Pos2::new(ic.x + 4.5, ic.y + 3.5), Pos2::new(ic.x - 4.5, ic.y + 3.5)],
                    dim(theme::tree_icon(true)),
                    Stroke::NONE,
                ));
            } else {
                ui.painter().add(egui::Shape::closed_line(
                    vec![Pos2::new(ic.x, ic.y - 4.0), Pos2::new(ic.x + 4.0, ic.y), Pos2::new(ic.x, ic.y + 4.0), Pos2::new(ic.x - 4.0, ic.y)],
                    Stroke::new(1.3, dim(theme::tree_icon(false))),
                ));
            }
            // eye toggle (right edge)
            let er = Rect::from_center_size(Pos2::new(r.right() - 14.0, cy), Vec2::new(18.0, 16.0));
            let eresp = ui.interact(er, ui.scope_id().with(("eye", i)), Sense::click()).on_hover_text("Toggle visibility (H)");
            let hidden = st.hidden.get(i).copied().unwrap_or(false);
            let ec = if eresp.hovered() { TEXT() } else if hidden { TEXT_FAINT() } else { TEXT_DIM() };
            draw_eye(ui.painter(), er.center(), !hidden, ec);
            if eresp.clicked() {
                toggle_vis = Some(i);
            }
            // selectable / Disabled toggle next to the eye (ZModeler's Disable)
            let own_dis = scene.doc.as_ref().and_then(|d| d.nodes.get(i)).is_some_and(upfit_scene::disabled::is_disabled);
            let eff_dis = crate::disable::is_disabled(st, i);
            let dr = Rect::from_center_size(Pos2::new(r.right() - 32.0, cy), Vec2::new(16.0, 16.0));
            let dresp = ui
                .interact(dr, ui.scope_id().with(("dis", i)), Sense::click())
                .on_hover_text(if own_dis { "Disabled: drawn but not selectable in the views. Click to enable (Alt+D)" } else if eff_dis { "Not selectable: a parent is disabled" } else { "Selectable. Click to disable: still drawn, but clicks / rectangles / lassos pass through it (Alt+D)" });
            crate::ui_script::probe(&format!("tree_dis_{}", n.name), dr);
            let dc = if dresp.hovered() { TEXT() } else if own_dis || eff_dis { TEXT_DIM() } else { TEXT_FAINT() };
            crate::disable::draw_icon(ui.painter(), dr.center(), own_dis, eff_dis, dc);
            if dresp.clicked() {
                tree_disable = Some((i, !own_dis));
            }
            // LOD badge (own slot solid, inherited outlined)
            let mut badge_w = 0.0;
            if let Some(tag) = n.lod.or(if n.has_mesh { n.eff_lod } else { None }) {
                let own = n.lod.is_some();
                let label = tag.label();
                let col = match tag {
                    _ if theme::depth() => TEXT_DIM(),
                    LodTag::L(0) => ACCENT(),
                    LodTag::L(_) => crate::theme::fit(Color32::from_rgb(0x8C, 0x7B, 0xFF)),
                    LodTag::Col => crate::theme::fit(Color32::from_rgb(0x3F, 0xB9, 0x8A)),
                    LodTag::Other(_) => TEXT_DIM(),
                };
                let g = ui.painter().layout_no_wrap(label, FontId::new(crate::theme::pt(9.5), theme::bold()), if own && !theme::depth() { crate::theme::STRONG() } else { col });
                let bw = g.size().x + 8.0;
                let br = Rect::from_center_size(Pos2::new(r.right() - 82.0 - bw * 0.5, cy), Vec2::new(bw, 13.0));
                let dimmed = if self_lod_visible(st, tag) { 1.0 } else { 0.45 };
                if theme::depth() {
                    // a word, no label
                } else if own {
                    ui.painter().rect_filled(br, crate::theme::rad(3), col.gamma_multiply(0.85 * dimmed));
                } else {
                    ui.painter().rect_stroke(br, crate::theme::rad(3), Stroke::new(1.0, col.gamma_multiply(dimmed)), egui::StrokeKind::Inside);
                }
                ui.painter().galley(br.center() - g.size() * 0.5, g.clone(), crate::theme::STRONG());
                badge_w = bw + 4.0;
            }
            // tri count
            let tris = fmt_k(n.subtree_tris);
            ui.painter().text(
                Pos2::new(r.right() - 44.0, cy),
                Align2::RIGHT_CENTER,
                tris,
                FontId::new(crate::theme::pt(11.0), egui::FontFamily::Proportional),
                if selected { TEXT() } else { TEXT_FAINT() },
            );
            // mod-part marker (orange "M" tag, tooltip = kit / slot / label)
            let mod_mark = crate::modkit_ui::tree_mark(st, i);
            let name_x = if let Some(tip) = mod_mark {
                let mr = Rect::from_center_size(Pos2::new(x0 + 34.0, cy), Vec2::new(13.0, 13.0));
                ui.painter().rect_filled(mr, crate::theme::rad(3), crate::modkit_ui::MOD());
                ui.painter().text(mr.center(), Align2::CENTER_CENTER, "M", FontId::new(crate::theme::pt(9.5), theme::bold()), Color32::BLACK);
                let _ = ui.interact(mr, ui.scope_id().with(("modmark", i)), Sense::hover()).on_hover_text(tip.as_str());
                crate::ui_script::probe(&format!("tree_mod_{}", n.name), mr);
                x0 + 44.0
            } else {
                x0 + 28.0
            };
            // "linked" marker with the instance count (parts sharing a shape)
            let linked = crate::instance_ui::count(st, i);
            if linked > 1 {
                let lr = crate::instance_ui::marker(ui, Pos2::new(r.right() - 84.0 - badge_w - 32.0, cy - 7.0), linked);
                let _ = ui.interact(lr, ui.scope_id().with(("instmark", i)), Sense::hover()).on_hover_text(format!("Linked: {linked} parts share this shape (instances). Right-click: Select all instances / Make unique."));
                crate::ui_script::probe(&format!("tree_inst_{}", n.name), lr);
                badge_w += 34.0;
            }
            // name (clipped)
            let name_rect = Rect::from_min_max(Pos2::new(name_x, r.top()), Pos2::new(r.right() - 84.0 - badge_w, r.bottom()));
            let col = if selected { crate::theme::STRONG() } else if eff_dis { TEXT_DIM() } else if visible { TEXT() } else { TEXT_FAINT() };
            ui.painter().with_clip_rect(name_rect).text(
                Pos2::new(name_rect.left(), cy),
                Align2::LEFT_CENTER,
                &n.name,
                FontId::new(crate::theme::pt(12.5), egui::FontFamily::Proportional),
                col,
            );
            if resp.clicked() {
                new_sel = Some(i);
            }
            if resp.double_clicked() {
                frame = true;
            }
            // right-click menu (ZModeler: Copy, Convert to ...)
            crate::ui_script::probe_in(ui, &format!("tree_row_{}", n.name), r);
            // parent-qualified probe (names repeat, e.g. bumper_f under Options)
            if let Some(p) = n.parent {
                crate::ui_script::probe(&format!("tree_row_{}/{}", scene.nodes[p].name, n.name), r);
            }
            if resp.secondary_clicked() {
                menu_open = Some(i);
            }
            let name = n.name.clone();
            let r_anchor = Pos2::new(r.left() - 290.0, r.top());
            resp.context_menu(|ui| {
                // same wording and order as the view menu for the shared entries
                let mr = menu_ref.as_ref().filter(|m| m.0 == i);
                match crate::view_menu::tree_menu(ui, &name, mr.map(|m| &m.1).unwrap_or(&(None, None)), mr.map(|m| &m.2), own_dis) {
                    Some(crate::view_menu::TreeItem::Copy(a)) => tree_action = Some((i, a)),
                    Some(crate::view_menu::TreeItem::Disable(a)) => tree_extra = Some((i, TreeExtra::Disable(a))),
                    Some(crate::view_menu::TreeItem::View(a)) => tree_extra = Some((i, TreeExtra::View(a))),
                    None => {}
                }
                // Add (primitives under this node)
                if let Some(a) = crate::create_ui::tree_add_menu(ui) {
                    tree_extra = Some((i, TreeExtra::Add(a)));
                }
                let r = crate::menu::btn(ui, "create.dummy", "Add child dummy here…");
                crate::ui_script::probe("tree_add_dummy", r.rect);
                if r.on_hover_text("An empty helper (a bone in game) at this part's origin; asks for its name").clicked() {
                    tree_extra = Some((i, TreeExtra::Dummy(r_anchor)));
                    ui.close();
                }
                // instances (before the mod kits, as in the view menu)
                ui.separator();
                if let Some(a) = crate::instance_ui::tree_menu(ui, &name, linked) {
                    tree_extra = Some((i, TreeExtra::Instance(a)));
                }
                // only while the Mod kits add-on is on
                if crate::modkit_ui::on(st) {
                    ui.separator();
                    match crate::modkit_ui::tree_menu(ui, &name, st.modkit.in_mod.contains(&i)) {
                        Some(0) => tree_extra = Some((i, TreeExtra::MakeMod)),
                        Some(1) => tree_extra = Some((i, TreeExtra::ShowMod)),
                        Some(2) => tree_extra = Some((i, TreeExtra::UnmarkMod)),
                        _ => {}
                    }
                }
                if menu_cmds.0 == i {
                    if let Some(k) = crate::addon_tools::node_menu(ui, &menu_cmds.1, "tree") {
                        tree_extra = Some((i, TreeExtra::Addon(k)));
                    }
                }
            });
        }
    });
    if show_layers {
        crate::tree::show_layers(st, true);
        return;
    }
    if let Some((i, x)) = tree_extra {
        match x {
            TreeExtra::Add(k) => crate::create_ui::add_from_tree(st, i, k),
            TreeExtra::Dummy(at) => {
                crate::dummy_ui::cancel(st);
                crate::dummy_ui::begin(st, None, at, Some(i));
            }
            TreeExtra::Disable(a) => crate::disable::apply_menu(st, i, a),
            TreeExtra::MakeMod => {
                // the clicked node joins the selection when it is not part of it
                if !st.selection.nodes.contains(&i) {
                    st.selection.nodes = vec![i];
                }
                st.select(Some(i), false);
                st.selection_changed();
                crate::modkit_ui::open_wizard(st, false);
            }
            TreeExtra::ShowMod => crate::modkit_ui::show_node(st, i),
            TreeExtra::UnmarkMod => crate::modkit_ui::unmark_node(st, i),
            TreeExtra::Instance(a) => crate::instance_ui::tree_action(st, i, a),
            TreeExtra::View(a) => crate::view_menu::apply(st, Some(i), a),
            TreeExtra::Addon(k) => {
                let c = &menu_cmds.1[k];
                crate::addon_tools::run_command(st, &c.0, &c.1, Some(i));
            }
        }
        return;
    }
    if let Some((i, on)) = tree_disable {
        crate::disable::set(st, i, on, false);
        return;
    }
    if let Some(i) = menu_open {
        st.copy.menu_node = Some(i);
        new_sel = Some(i);
    }
    if let Some((i, a)) = tree_action {
        crate::copy_ui::apply_tree_action(st, i, a);
        return;
    }
    if let Some(i) = toggle_expand {
        if !st.expanded.remove(&i) {
            st.expanded.insert(i);
        }
    }
    if let Some(i) = toggle_vis {
        st.hidden[i] = !st.hidden[i];
        st.draws_dirty = true;
    }
    // an add-on waits for a part: the row click is its answer, the selection stays
    if let Some(i) = new_sel.filter(|_| menu_open.is_none() && crate::addon_tools::picking(st).is_some()) {
        crate::addon_tools::pick_node(st, i, None);
        return;
    }
    if let Some(i) = new_sel {
        // Ctrl / Shift + click in the tree adds / removes the node from the object
        // selection (click order kept: Number sirens can use it)
        let m = ui.input(|x| x.modifiers);
        if (m.command || m.shift) && menu_open.is_none() {
            if st.selection.nodes.is_empty() || st.selected.is_some_and(|s| !st.selection.nodes.contains(&s)) {
                st.selection.nodes = st.selected.filter(|&s| s != i).into_iter().collect();
            }
            let mut active = Some(i);
            if let Some(k) = st.selection.nodes.iter().position(|&x| x == i) {
                st.selection.nodes.remove(k);
                active = st.selection.nodes.last().copied();
            } else {
                st.selection.nodes.push(i);
            }
            st.select(active, false);
        } else {
            st.select(Some(i), false);
        }
        st.sel_material = None;
        st.selection_changed();
    }
    if frame {
        st.frame_sel_pending = true;
    }
}

fn self_lod_visible(st: &State, tag: LodTag) -> bool {
    st.lod.shows(Some(tag))
}

/// Tree right-click entries beyond copy_ui's.
enum TreeExtra {
    Add(crate::create_ui::PrimKind),
    /// name field for a dummy under this node, opened there
    Dummy(Pos2),
    Disable(crate::disable::MenuAction),
    /// Make a mod part from this… / Show in the Mod kits panel / Back to a normal part
    MakeMod,
    ShowMod,
    UnmarkMod,
    /// 0 select all instances, 1 make unique, 2 replace with an instance of…
    Instance(u8),
    /// entries shared with the view menu (Delete, Flip, Axes, Find in views)
    View(crate::view_menu::Act),
    /// index into the add-on commands listed for the clicked node
    Addon(usize),
}

fn draw_eye(p: &egui::Painter, c: Pos2, open: bool, col: Color32) {
    let w = 6.5;
    let h = 3.6;
    let n = 10;
    let mut top = vec![];
    let mut bot = vec![];
    for k in 0..=n {
        let t = k as f32 / n as f32;
        let x = c.x - w + 2.0 * w * t;
        let y = h * (std::f32::consts::PI * t).sin();
        top.push(Pos2::new(x, c.y - y));
        bot.push(Pos2::new(x, c.y + y));
    }
    let stroke = Stroke::new(1.2, col);
    p.add(egui::Shape::line(top, stroke));
    if open {
        p.add(egui::Shape::line(bot, stroke));
        p.circle_filled(c, 1.9, col);
    } else {
        // closed lid: just the lower arc flattened + lashes
        p.line_segment([Pos2::new(c.x - w + 1.0, c.y + 2.5), Pos2::new(c.x + w - 1.0, c.y - 3.0)], stroke);
    }
}

// ---------------------------------------------------------------- properties / materials

fn v3(v: Vec3) -> String {
    format!("{:>8.4} {:>8.4} {:>8.4}", v.x + 0.0, v.y + 0.0, v.z + 0.0)
}

fn kv(ui: &mut egui::Ui, k: &str, v: impl Into<String>) {
    ui.label(RichText::new(k).color(TEXT_DIM()));
    ui.label(theme::plain(v).color(TEXT()));
    ui.end_row();
}

/// Three numbers of a direction, each right-aligned in its own column.
fn kv3(ui: &mut egui::Ui, k: &str, v: Vec3) {
    ui.label(RichText::new(k).color(TEXT_DIM()));
    let w = ((ui.available_width() - 4.0) / 3.0).clamp(52.0, 72.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(w * 3.0, 18.0), Sense::hover());
    for (i, x) in [v.x, v.y, v.z].into_iter().enumerate() {
        ui.painter().text(Pos2::new(r.left() + w * i as f32 + 52.0, r.center().y), Align2::RIGHT_CENTER, format!("{:.4}", x + 0.0), FontId::proportional(theme::pt(13.0)), TEXT());
    }
    ui.end_row();
}

/// "vehicle_paint1, textured, paint 1 (primary)"
fn material_facts(m: &crate::scene::Material) -> String {
    let mut v = vec![if m.shader.is_empty() { "no shader".to_string() } else { m.shader.clone() }];
    match m.kind {
        MatKind::Emissive => v.push("emissive".into()),
        MatKind::Glass => v.push("glass".into()),
        MatKind::Opaque => {}
    }
    if m.diffuse.is_some() {
        v.push("textured".into());
    }
    if m.cutout {
        v.push("cutout".into());
    }
    if let Some(n) = upfit_export::paint::material_layer(&m.shader, &m.name, &m.params) {
        v.push(format!("paint {n} ({})", upfit_export::paint::layer_name(n).unwrap_or("?").split(' ').next().unwrap_or("?").to_lowercase()));
    }
    v.join(", ")
}

/// What the paint layer in the list of materials means.
fn paint_tip(m: &crate::scene::Material) -> Option<String> {
    let n = upfit_export::paint::material_layer(&m.shader, &m.name, &m.params)?;
    let name = upfit_export::paint::layer_name(n).unwrap_or("?");
    Some(format!("matDiffuseColor = (2, {n}, {n}, 0): paint layer {n} ({name})\n1 Primary · 2 Secondary · 3 Pearlescent · 4 Wheel · 5 Default (not paintable) · 6 Interior trim · 7 Dashboard"))
}

/// Swatch: diffuse thumbnail when uploaded, else the display colour.
fn swatch(ui: &mut egui::Ui, st: &State, m: &crate::scene::Material, size: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let thumb = m.diffuse.and_then(|t| st.thumbs.iter().find(|(i, _)| *i == t)).map(|(_, id)| *id);
    match thumb {
        Some(id) if st.textures_on => {
            ui.painter().image(id, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        _ => {
            let c = if m.kind == MatKind::Emissive { to_srgb_color(m.emissive) } else { to_srgb_color(m.color) };
            ui.painter().rect_filled(r, crate::theme::rad(3), c);
        }
    }
    ui.painter().rect_stroke(r, crate::theme::rad(3), Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
}

fn material_row(ui: &mut egui::Ui, st: &State, m: &crate::scene::Material, tris: u32) {
    ui.horizontal(|ui| {
        swatch(ui, st, m, 16.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.horizontal(|ui| {
                // the count first, from the right: a long name is cut short instead of running into it
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("{} tris", fmt_n(tris as u64))).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(RichText::new(&m.name).color(TEXT())).truncate()));
                });
            });
            let r = ui.add(egui::Label::new(RichText::new(material_facts(m)).size(theme::pt(11.0)).color(TEXT_DIM())).truncate());
            if let Some(t) = paint_tip(m) {
                r.on_hover_text(t);
            }
        });
    });
}

fn lod_text(n: &crate::scene::Node) -> String {
    match (n.lod, n.eff_lod, n.lod_mask) {
        (Some(t), _, Some(m)) => format!("{} (slot mask {m:#x})", t.label()),
        (Some(t), _, None) => format!("{} (from name)", t.label()),
        (None, Some(t), _) => format!("{} (inherited)", t.label()),
        (None, None, Some(0)) => "— (non-LOD slot, mask 0)".into(),
        _ => "—".into(),
    }
}

fn properties_ui(st: &mut State, ui: &mut egui::Ui) {
    let Some(scene) = st.scene.as_ref() else {
        ui.label(RichText::new("The selected part is described here.").color(TEXT_FAINT()));
        return;
    };
    let Some(sel) = st.selected else {
        ui.label(RichText::new("Select a part in the Scene tree or click it in a view.").color(TEXT_FAINT()));
        return;
    };
    let n = &scene.nodes[sel];
    ui.label(RichText::new(&n.name).font(FontId::new(crate::theme::pt(16.0), theme::bold())).color(crate::theme::STRONG()));
    let parent = n.parent.map(|p| scene.nodes[p].name.as_str()).unwrap_or("—");
    ui.label(
        RichText::new(format!("{}, {}", if n.kind == "Node" { "Group" } else { n.kind }, n.source_class.as_deref().unwrap_or(scene.source)))
            .size(crate::theme::pt(11.5))
            .color(TEXT_DIM()),
    );
    ui.add_space(4.0);
    let mut hidden = st.hidden[sel];
    let mut isolate = st.isolate;
    let mut jump_parent = None;
    ui.horizontal(|ui| {
        if ui.checkbox(&mut hidden, "Hidden").changed() {
            st.hidden[sel] = hidden;
            st.draws_dirty = true;
        }
        if ui.checkbox(&mut isolate, "Isolate").changed() {
            st.isolate = isolate;
            st.draws_dirty = true;
        }
        if ui.button("Frame").clicked() {
            st.frame_sel_pending = true;
        }
    });

    section(ui, "Part");
    card(ui, |ui| {
        egui::Grid::new("node").num_columns(2).min_col_width(112.0).spacing([12.0, 4.0]).show(ui, |ui| {
            ui.label(RichText::new("Parent / bone").color(TEXT_DIM()));
            if n.parent.is_some() && crate::tree::shown_parent(scene, sel, st.ws.layout.scene_layers).is_none() {
                ui.label(theme::plain("top level"));
            } else if let Some(p) = n.parent {
                if ui.link(theme::plain(parent)).on_hover_text("Select parent").clicked() {
                    jump_parent = Some(p);
                }
            } else {
                ui.label(theme::plain("—"));
            }
            ui.end_row();
            kv(ui, "LOD slot", lod_text(n));
            kv(ui, "Children", n.children.len().to_string());
            let in_view = st.vis.get(sel).copied().unwrap_or(true);
            kv(ui, "In current view", if in_view { "yes".to_string() } else { format!("no (LOD {} / hidden)", st.lod.label()) });
        });
    });

    if let Some(mi) = &n.mesh {
        section(ui, "Mesh");
        card(ui, |ui| {
            egui::Grid::new("mesh").num_columns(2).min_col_width(112.0).spacing([12.0, 4.0]).show(ui, |ui| {
                if !mi.name.is_empty() && mi.name != n.name {
                    kv(ui, "Mesh", mi.name.clone());
                }
                kv(ui, "Vertices", fmt_n(mi.verts as u64));
                kv(ui, "Triangles", fmt_n(mi.tris as u64));
                kv(ui, "UV sets", mi.uv_sets.to_string());
                kv(ui, "Colour sets", mi.color_sets.to_string());
                kv(ui, "Tangents", if mi.tangents { "yes" } else { "no" });
                kv(ui, "Sub-meshes", mi.submeshes.to_string());
                let (a, b) = (crate::axes::show(mi.local_min), crate::axes::show(mi.local_max));
                kv3(ui, "BBox min", a.min(b));
                kv3(ui, "BBox max", a.max(b));
                kv3(ui, "BBox size", (b - a).abs());
            });
        });
    }

    let (t, r, sc) = scene.decompose_local(sel);
    let wp = n.world.w_axis.truncate();
    section(ui, "Transform (local)");
    card(ui, |ui| {
        use crate::axes::show;
        // a scale has no direction: only the order of the axes changes
        let scale = if crate::axes::z_up() { Vec3::new(sc.x, sc.z, sc.y) } else { sc };
        let rows = [("Location", show(t)), ("Rotation °", show(r)), ("Scale", scale), ("World pos", show(wp))];
        if ui.available_width() < 260.0 {
            // a narrow panel has no room for three numbers beside a name
            for (k, v) in rows {
                ui.label(RichText::new(k).color(TEXT_DIM()));
                ui.label(theme::plain(v3(v).trim_start()).size(crate::theme::pt(11.0)).color(TEXT()));
            }
        } else {
            egui::Grid::new("xf").num_columns(2).min_col_width(112.0).spacing([12.0, 4.0]).show(ui, |ui| {
                for (k, v) in rows {
                    kv3(ui, k, v);
                }
            });
        }
    });
    section(ui, "Subtree");
    card(ui, |ui| {
        let narrow = ui.available_width() < 260.0;
        let mut below = None;
        egui::Grid::new("geo").num_columns(2).min_col_width(112.0).spacing([12.0, 4.0]).show(ui, |ui| {
            kv(ui, "Triangles (own)", fmt_n(n.own_tris as u64));
            kv(ui, "Incl. children", fmt_n(n.subtree_tris as u64));
            kv(ui, "Draw ranges", n.draws.len().to_string());
            if let Some((mn, mx)) = scene.subtree_bounds(sel, &st.vis) {
                let size = crate::axes::show(mx - mn).abs();
                if narrow {
                    below = Some(v3(size));
                } else {
                    kv3(ui, "World size", size);
                }
            }
        });
        if let Some(size) = below {
            ui.label(RichText::new("World size").color(TEXT_DIM()));
            ui.label(theme::plain(size.trim_start()).size(crate::theme::pt(11.0)).color(TEXT()));
        }
    });
    if !n.props.is_empty() {
        section(ui, "User properties (bone)");
        card(ui, |ui| {
            egui::Grid::new("props").num_columns(2).min_col_width(112.0).spacing([12.0, 4.0]).show(ui, |ui| {
                for (k, v) in &n.props {
                    kv(ui, k, v.clone());
                }
            });
        });
    }
    section(ui, "Materials (with children, click to select)");
    let mats = scene.subtree_materials(sel);
    if mats.is_empty() {
        ui.label(RichText::new("This part has no geometry.").color(TEXT_FAINT()));
    }
    let mut pick_mat = None;
    for (mi, tris) in mats {
        let resp = card(ui, |ui| {
            material_row(ui, st, &scene.materials[mi], tris);
            ui.interact(ui.min_rect(), ui.scope_id().with(("pm", mi)), Sense::click())
        });
        if resp.clicked() {
            pick_mat = Some(mi);
        }
        ui.add_space(0.0);
    }
    if let Some(p) = jump_parent {
        st.select(Some(p), true);
    }
    if let Some(m) = pick_mat {
        st.select_material(Some(m), true);
        st.props_tab_request = Some(Tab::Materials);
    }
}


#[allow(dead_code)]
fn _unused(_: &Path) {}

// ---------------------------------------------------------------- preflight

fn preflight_ui(st: &mut State, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        crate::health_panel::summary_chip(st, ui);
        // this panel is about the open car; files from elsewhere have their own window
        let r = ui.button(RichText::new("Check packs and files…").size(crate::theme::pt(11.5)));
        crate::ui_script::probe("preflight_verify", r.rect);
        if crate::icons::tip(r, "tools.verify_files", None).clicked() {
            crate::verify_ui::open(st);
        }
    });
    let has_doc = st.scene.as_ref().is_some_and(|s| s.doc.is_some());
    // mod kit findings (fix hint + Go to) above the export findings
    crate::modkit_ui::preflight_section(st, ui);
    // the checks core's findings (grouped, Go to, Fix, Fix all, switch off)
    crate::checks_ui::preflight_section(st, ui);
    let (pick, run_project, pick_files) = crate::preflight::ui(&mut st.preflight, ui, has_doc);
    let ctx = ui.ctx().clone();
    if run_project {
        st.run_preflight_doc(&ctx);
    }
    if pick_files {
        if let Some(files) = rfd::FileDialog::new().add_filter("Exported vehicle (.yft, .ytd)", &["yft", "ytd"]).pick_files() {
            if !files.is_empty() {
                st.preflight.run_files(&ctx, files);
            }
        }
    }
    let Some(pick) = pick else { return };
    let Some(scene) = st.scene.as_ref() else {
        st.status = "Preflight: open the model or project these files came from, then a click selects the part".into();
        return;
    };
    match pick {
        crate::preflight::Pick::Bone(name) => {
            match scene.nodes.iter().position(|n| n.name.eq_ignore_ascii_case(&name)) {
                Some(i) => {
                    st.select(Some(i), true);
                    st.frame_sel_pending = true;
                    st.status = format!("Preflight: selected {name}");
                }
                None => st.status = format!("Preflight: the open model has no part named {name}"),
            }
        }
        crate::preflight::Pick::Material { shader, textures } => {
            // exported shaders are merged materials: pick the scene material with the same shader
            // and the most texture names in common
            let best = scene
                .materials
                .iter()
                .enumerate()
                .filter(|(_, m)| m.shader.eq_ignore_ascii_case(&shader))
                .map(|(i, m)| (i, m.slots.iter().filter(|s| textures.contains(&s.name.to_ascii_lowercase())).count(), m.tris))
                .max_by_key(|x| (x.1, x.2));
            match best {
                Some((i, _, _)) => {
                    let name = scene.materials[i].name.clone();
                    st.select_material(Some(i), true);
                    st.frame_material_pending = Some(i);
                    st.props_tab_request = Some(Tab::Materials);
                    st.status = format!("Preflight: selected material {name} ({shader})");
                }
                None => st.status = format!("Preflight: the open model has no {shader} material"),
            }
        }
        crate::preflight::Pick::Texture(t) => {
            match scene.materials.iter().position(|m| m.slots.iter().any(|s| s.name.eq_ignore_ascii_case(&t))) {
                Some(i) => {
                    let name = scene.materials[i].name.clone();
                    st.select_material(Some(i), true);
                    st.props_tab_request = Some(Tab::Materials);
                    st.status = format!("Preflight: selected material {name} (uses {t})");
                }
                None => st.status = format!("Preflight: no material uses texture {t}"),
            }
        }
    }
}

#[cfg(test)]
mod counts_test {
    use super::counts_text;

    #[test]
    fn one_is_not_a_plural() {
        assert_eq!(counts_text(1, ["object", "objects"], 0), "1 object selected");
        assert_eq!(counts_text(2, ["object", "objects"], 0), "2 objects selected");
        assert_eq!(counts_text(1, ["vertex", "vertices"], 1), "1 vertex selected, 1 face hidden");
        assert_eq!(counts_text(12, ["face", "faces"], 40), "12 faces selected, 40 faces hidden");
        assert_eq!(counts_text(0, ["edge", "edges"], 0), "");
    }
}
