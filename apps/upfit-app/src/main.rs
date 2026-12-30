//! Upfit desktop shell: eframe/egui + egui_dock + wgpu viewport; opens .z3d (via upfit-z3d ->
//! upfit-scene) and .glb with textured rendering.

// a double click opens the window only, no black console behind it (see `join_console`)
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

// start screen, Upfit Check page, About, Discord
mod about;
mod brand;
mod launcher;
// used by the build script; here only for its tests
#[cfg(test)]
#[path = "../resources/numeric.rs"]
mod numeric;
mod presence;
mod preset_rev;
// settings files survive updates
mod settings_file;
mod updates;
// "Update now"
mod update_flow;
mod addon_forms;
mod addon_host;
mod addon_preview;
mod addon_tools;
mod addons_ui;
mod app;
mod batch_dialog;
mod bones_panel;
mod collision_panel;
mod light_tools;
mod lighting_panel;
mod library_panel;
mod keys;
mod layout;
mod local_axis;
mod lod_panel;
mod browsers;
mod camera;
mod commands;
mod compare_ui;
mod export_panel;
mod fleet;
mod health_panel;
mod materials_editor;
mod mesh_api;
mod mesh_edit;
mod mesh_gizmo;
mod modal;
mod modify_panel;
mod pivot_helper;
mod meta_panel;
mod preflight;
mod presets_ui;
mod renderer;
#[cfg(test)]
mod glass_test;
#[cfg(test)]
mod headless_test;
mod saved_project;
mod scene;
mod scripts_ui;
mod selection;
mod selected_mode;
mod selection_ui;
mod siren_cast;
mod siren_grid;
mod siren_grid_ui;
mod siren_motion;
mod shell;
mod siren_speed;
mod siren_stage;
mod strip;
mod siren_tools;
mod subsel;
mod template_ui;
mod textures;
mod tree;
mod theme;
mod tokens;
mod ui_script;
mod verify_ui;
mod vertex_paint;
mod workspace;
mod workspace_ui;
mod views;
// a view in a window of its own
mod view_window;
// walk navigation
mod walk;
mod walk_ui;
mod structure_ui;
mod surface_guard;
mod viewtree;
mod view_menu;
mod copy_ui;
mod uv_editor;
mod uv_mats;
#[cfg(test)]
mod uv_oracle;
mod uv_tools;
#[cfg(test)]
#[path = "../../../crates/upfit-limits/support/samples.rs"]
mod samples;
// create-and-patch UI
mod disable;
mod lasso;
mod create_ui;
mod door_ui;
mod dummy_ui;
mod notes_ui;
// round 204: set-up at the first start, guides
mod guides;
mod onboarding;
mod setup_art;
mod menu;
mod patch_ui;
mod siren_number_ui;
mod icons;
mod import_ui;
// .rpf archives
mod dlc_ui;
mod pack_ui;
// author locks (the only calls into the core's lock check / lock option)
mod lock_api;
mod kit_api;
mod modkit_ui;
// checks UI + parity UI (reference images, instances, AO bake, FBX)
mod axes;
mod bake_ui;
mod checks_ui;
mod instance_ui;
mod parity_api;
mod refimage_ui;

use std::path::PathBuf;
use std::sync::Arc;

use clap::{parser::ValueSource, CommandFactory, FromArgMatches, Parser};
use eframe::egui;
use eframe::egui_wgpu;
use eframe::wgpu;

#[derive(Parser, Clone, Debug, Default)]
#[command(name = "upfit", version, about = "Upfit vehicle editor")]
pub struct Args {
    /// A vehicle model or an Upfit project to open; with --check the files and folders to check
    pub files: Vec<PathBuf>,
    /// Upfit Check: only the check for car packs and FiveM resources, without the editor
    #[arg(long)]
    pub check: bool,
    /// Show the start screen, also when other arguments are given
    #[arg(long)]
    pub start_screen: bool,
    /// File the "Save report" button of Upfit Check writes to (instead of the Windows
    /// dialog; scripted runs)
    #[arg(long)]
    pub check_report: Option<PathBuf>,
    /// Setup starts Upfit like this after an update
    #[arg(long, hide = true)]
    pub after_update: bool,
    /// What this start found out about an update
    #[arg(skip)]
    pub arrival: upfit_update::Arrival,
    /// Names of the arguments that were really given
    #[arg(skip)]
    pub given: Vec<String>,
    /// Open this .z3d / .glb on startup
    #[arg(long)]
    pub open: Option<PathBuf>,
    /// Workspace to start with: upfit, zmodeler, blender, sirens, compact or a saved name
    #[arg(long)]
    pub workspace: Option<String>,
    /// Start with the Upfit workspace and ignore the saved one (it is kept until you change something)
    #[arg(long)]
    pub safe_workspace: bool,
    /// Render the viewport once the file is loaded, save it as PNG (wgpu readback) and exit
    #[arg(long)]
    pub screenshot: Option<PathBuf>,
    /// Also save a full-window screenshot (eframe ViewportCommand::Screenshot) and exit
    #[arg(long)]
    pub window_shot: Option<PathBuf>,
    /// Select the first node whose name matches (exact, then substring)
    #[arg(long)]
    pub select: Option<String>,
    /// Comma-separated node names to hide
    #[arg(long)]
    pub hide: Option<String>,
    /// Turn on Isolate (ghost everything outside the selection)
    #[arg(long)]
    pub isolate: bool,
    /// Camera yaw,pitch in degrees before framing
    #[arg(long)]
    pub orbit: Option<String>,
    /// Frame the selection instead of the whole scene in automation runs
    #[arg(long)]
    pub frame_selected: bool,
    /// Activate a right-dock tab on startup ("materials")
    #[arg(long)]
    pub tab: Option<String>,
    /// Benchmark: continuously re-render with auto-orbit for N seconds, print stats, exit
    #[arg(long)]
    pub bench: Option<f32>,
    /// In bench mode with `--layout quad`, which panes redraw every frame:
    /// `all` (an edit / gizmo drag: every view shows the change) or `active` (a camera move)
    #[arg(long, default_value = "all")]
    pub bench_panes: String,
    /// In bench mode, wait for the GPU after each viewport submit (GPU cost ceiling)
    #[arg(long)]
    pub gpu_sync: bool,
    /// Present without vsync
    #[arg(long)]
    pub no_vsync: bool,
    /// Window size WxH in points
    #[arg(long, default_value = "1600x960")]
    pub size: String,
    /// UI zoom factor (simulates a HiDPI pixels_per_point, e.g. 1.5)
    #[arg(long)]
    pub ui_scale: Option<f32>,
    /// LOD shown in the viewport: L0..L4 or all (default L0)
    #[arg(long)]
    pub lod: Option<String>,
    /// Select (highlight) the first material whose name matches (exact, then substring)
    #[arg(long)]
    pub material: Option<String>,
    /// Start with vertex colours on
    #[arg(long)]
    pub vertex_colors: bool,
    /// Start with diffuse textures off (heuristic colours only)
    #[arg(long)]
    pub no_textures: bool,
    /// Don't use native BC texture formats (forces the CPU decode path)
    #[arg(long)]
    pub no_bc: bool,
    /// Run the Preflight validator on these exported .yft/.ytd files at startup (comma-separated)
    #[arg(long, value_delimiter = ',')]
    pub validate: Option<Vec<PathBuf>>,
    /// Run the Preflight validator on the opened .z3d (in-memory export) after loading
    #[arg(long)]
    pub preflight: bool,
    /// Write log lines (load times, bench results, screenshot paths) to this file
    #[arg(long)]
    pub log: Option<PathBuf>,
    /// Materials editor automation: edit the --material selection after loading, as
    /// `param=value` (floats `0.5` / `2,1,1,0`, texture names, `shader=vehicle_x`,
    /// `preset=nosplash|nowater|none`, `name=new name`). Repeatable; each is one undo step.
    #[arg(long = "set")]
    pub set: Vec<String>,
    /// Save the (edited) document as a .upfit project folder after the CLI edits
    #[arg(long)]
    pub save_project: Option<PathBuf>,
    /// Start an import of this model once the window is up (OBJ / glTF / GLB / FBX
    /// / .yft): opens the import dialog exactly like File > Import… (or a drop with --drop)
    #[arg(long)]
    pub import: Option<PathBuf>,
    /// Like --import, but as if the file was dropped on the window
    #[arg(long)]
    pub drop: Option<PathBuf>,
    /// Folder the Export OBJ dialog proposes (scripted runs write under target/)
    #[arg(long)]
    pub obj_export_dir: Option<PathBuf>,
    /// Folder the Mod kits "Scan a folder…" button scans (instead of the folder
    /// picker; scripted runs)
    #[arg(long)]
    pub kits_scan_dir: Option<PathBuf>,
    /// Load a reference image into a view on startup, `VIEW=PATH` (VIEW = left,
    /// front, top, ... or `free` for a free plane in the 3D views); repeatable. Same as the
    /// view header's Ref > Reference image… with that file picked
    #[arg(long)]
    pub ref_image: Vec<String>,
    /// Folder the AO bake's Save as PNG / DDS buttons write to (instead of the file
    /// picker; scripted runs)
    #[arg(long)]
    pub bake_export_dir: Option<PathBuf>,
    /// Select these nodes (comma-separated exact names) at object level on startup
    #[arg(long)]
    pub select_nodes: Option<String>,
    /// Carcols.meta the "Import kits from a carcols.meta…" button reads (instead of
    /// the file picker; scripted runs)
    #[arg(long)]
    pub kits_import: Option<PathBuf>,
    /// Don't tint the selected material in the viewport (shows the material preview as is)
    #[arg(long)]
    pub no_mat_highlight: bool,
    /// Rig: draw bones and dummies in the viewport on startup
    #[arg(long)]
    pub show_bones: bool,
    /// Rig automation: run "Add missing" (required bones) after loading
    #[arg(long)]
    pub rig_add_missing: bool,
    /// Rig automation: mirror this helper to the other side (L<->R) after loading
    #[arg(long)]
    pub rig_mirror: Option<String>,
    /// Rig automation: move a node by a world offset after loading, `name=dx,dy,dz` (scene
    /// space; meshes under it are re-baked) - one undo step like a gizmo drag
    #[arg(long)]
    pub rig_move: Option<String>,
    /// Vertex-colour channel view on startup: off|rgb|r|g|b|a|ids
    #[arg(long)]
    pub vcol_view: Option<String>,
    /// Vertex paint automation (repeatable, each one undo step): `node=NAME,channel=a,value=3`,
    /// `material=NAME,channel=r,value=0`, `stroke=x0:y0:x1:y1,channel=r,value=0,radius=40`,
    /// `copy=lods,channel=rgba`, `bake=NAME,samples=48,dist=0.35`, `cursor=x:y,radius=40`
    #[arg(long)]
    pub paint: Vec<String>,
    /// Selection level on startup: object | vertex | edge | polygon | element
    #[arg(long)]
    pub select_mode: Option<String>,
    /// Select through (rectangles also take back faces): on | off (default on)
    #[arg(long)]
    pub select_through: Option<String>,
    /// Frame the camera on a node (name, exact then substring) without selecting it
    #[arg(long)]
    pub frame_node: Option<String>,
    /// Gizmo on the sub-selection: move | rotate | scale
    #[arg(long)]
    pub gizmo: Option<String>,
    /// Gizmo axes: world | local | screen
    #[arg(long)]
    pub gizmo_orient: Option<String>,
    /// Soft selection on with this radius in metres
    #[arg(long)]
    pub soft: Option<f32>,
    /// Show vertex normals of the edited objects in the viewport
    #[arg(long)]
    pub show_normals: bool,
    /// Modify panel values: `extrude=0.05`, `weld=0.002`, `angle=40`, `normal_len=0.03`,
    /// `mirror=x|y|z` (repeatable)
    #[arg(long)]
    pub modify_set: Vec<String>,
    /// Select the faces of a material (name, exact then substring) on the visible meshes; repeatable
    #[arg(long)]
    pub select_material: Vec<String>,
    /// Select faces: `node=NAME,faces=0-200;300` (or `faces=all`); repeatable
    #[arg(long)]
    pub select_faces: Vec<String>,
    /// Selection op after the selects: all|none|invert|grow|shrink|connected|hide|unhide|isolate; repeatable
    #[arg(long)]
    pub sel_op: Vec<String>,
    /// Rectangle select uses "any vertex inside" instead of the face centroid
    #[arg(long)]
    pub rect_any_vertex: bool,
    /// Assign this material (name) to the selected faces (one undo step, journaled in a project)
    #[arg(long)]
    pub assign_material: Option<String>,
    /// Hide everything except the selection (viewport only)
    #[arg(long)]
    pub isolate_selected: bool,
    /// Hide the selection (viewport only)
    #[arg(long)]
    pub hide_selected: bool,
    /// Delete materials (names); used ones need --reassign-to
    #[arg(long)]
    pub delete_material: Vec<String>,
    /// Target material for the geometry of deleted materials
    #[arg(long)]
    pub reassign_to: Option<String>,
    /// Rig automation: set a joint limit, `bone=Z,-90,0` (GTA axes, degrees) or `bone=none`;
    /// repeatable, each one undo step
    #[arg(long)]
    pub rig_joint: Vec<String>,
    /// Collision view on startup: [COL] meshes coloured by surface
    #[arg(long)]
    pub show_collision: bool,
    /// Collision view with the render meshes hidden
    #[arg(long)]
    pub col_hide_render: bool,
    /// Generate a [COL] for a part: `part=wing_lf,mode=hull|shell,max=64`; repeatable
    #[arg(long)]
    pub col_generate: Vec<String>,
    /// Select collision faces: `part=chassis,how=all|covered|inner|id=142` or `surface=142`;
    /// repeatable, paired in order with --col-assign
    #[arg(long)]
    pub col_select: Vec<String>,
    /// Assign a surface to the selected collision faces: `surface=142[,flags=0x0c]` (vanilla
    /// flags of the id when omitted); repeatable, one undo step each
    #[arg(long)]
    pub col_assign: Vec<String>,
    /// Dim every collision surface except this material id
    #[arg(long)]
    pub col_highlight: Option<u8>,
    /// Meta panel section on startup: vehicle|variations|handling|extras|xml
    #[arg(long)]
    pub meta_section: Option<String>,
    /// Livery variant preview: show livery N (sign_N texture) on the model
    #[arg(long)]
    pub livery: Option<usize>,
    /// Extras preview: `on=1,3` shows only these extras (others hidden in the viewport)
    #[arg(long)]
    pub extras: Option<String>,
    /// vehicles.meta edit after loading, `field=value` (repeatable; modelName renames all files)
    #[arg(long)]
    pub meta_set: Vec<String>,
    /// Export panel: output dir for the package
    #[arg(long)]
    pub export_out: Option<PathBuf>,
    /// Export panel automation: build the package after loading (blocking)
    #[arg(long)]
    pub export_build: bool,
    /// Export panel: game actions only print their steps
    #[cfg(windows)]
    #[arg(long)]
    pub export_dry_run: bool,
    /// Export panel automation: Install to game after the build (use with --export-dry-run)
    #[cfg(windows)]
    #[arg(long)]
    pub export_install: bool,
    /// Export panel automation: Launch game (use with --export-dry-run)
    #[cfg(windows)]
    #[arg(long)]
    pub export_launch: bool,
    /// Export panel automation: read the log verdict
    #[cfg(windows)]
    #[arg(long)]
    pub export_verdict: bool,
    /// Lighting: load a vanilla siren setting (id 0-13 or name part) into the
    /// project (and the vanilla police light setting 1 when the project has none)
    #[arg(long)]
    pub lighting_preset: Option<String>,
    /// Siren limit of the project: 20 (vanilla) or 32 (SirenSetting Limit Adjuster)
    #[arg(long)]
    pub siren_limit: Option<upfit_meta::SirenLimit>,
    /// Make the next sirenN bone from these nodes (comma list / repeatable): dummy at the node
    /// centre under chassis, node parented to it (one undo step each)
    #[arg(long)]
    pub siren_from: Vec<String>,
    /// Renumber siren bones: position | pairs
    #[arg(long)]
    pub siren_renumber: Option<String>,
    /// Set a siren row pattern: `N=1010...[,color=0xFFFF0000][,scale=true|false][,corona=SIZE]
    /// [,light=true|false][,spot=true|false][,intensity=X]` (repeatable)
    #[arg(long)]
    pub siren_seq: Vec<String>,
    /// Select siren rows in the Lighting tab (1-based comma list; the first is expanded)
    #[arg(long)]
    pub siren_select: Option<String>,
    /// Light preview toggles: head,tail,brake,indicator_l,indicator_r,indicators,reverse,extra1..4,taxi,none
    #[arg(long)]
    pub light_preview: Option<String>,
    /// Siren playback preview paused at this time (seconds)
    #[arg(long)]
    pub siren_play: Option<f32>,
    /// Write the project's package carcols.meta (siren + light setting) to this path
    #[arg(long)]
    pub write_carcols: Option<PathBuf>,
    /// Lighting tab page on startup: sirens | lights | bones
    #[arg(long)]
    pub lighting_tab: Option<String>,
    /// Siren pattern grid: add a synthetic row of siren dummies (test rig), e.g.
    /// `n=12,y=roof,z=mid,width=1.2[,x=0][,segments=3][,gap=0.12]` (repeatable; y/z document
    /// units or roof / mid / front / rear [+-offset])
    #[arg(long)]
    pub siren_row: Vec<String>,
    /// Grid view layout: `auto`, `flip` (seen from front), `hide-unused`, or
    /// `order=1,3,5|2,4,6;names=Driver,Passenger` (`|` = spacer)
    #[arg(long)]
    pub siren_grid_layout: Option<String>,
    /// Grid brush: red|blue|amber|white|green|purple|1..6|0xAARRGGBB|erase
    #[arg(long)]
    pub siren_brush: Option<String>,
    /// Set column colours (visual columns): `1-6=red;7-12=blue` (repeatable)
    #[arg(long)]
    pub siren_col_colour: Vec<String>,
    /// Set facing directions (visual columns): `15-18=rear;1-2=front;3=-45` (8-way names or
    /// degrees; carcols delta)
    #[arg(long)]
    pub siren_facing: Vec<String>,
    /// Run a generator: `wigwag|alternate|double|triple|quad|strobe|chase-left|chase-right|
    /// arrow-left|arrow-right|arrow-out|steady[,cols=1-6][,phase=4][,per-group=1]` (repeatable,
    /// one undo step each; cols = visual columns)
    #[arg(long)]
    pub siren_generate: Vec<String>,
    /// Paint cells with the brush: `col=3,steps=1-4;col=4,steps=5-8[,color=blue|erase]`
    /// (`siren=N` instead of `col=` addresses a siren number; ranges `1-4+9-12`, `all`)
    #[arg(long)]
    pub siren_paint: Vec<String>,
    /// Rectangle selection in the grid: `cols=1-4,steps=1-8`
    #[arg(long)]
    pub siren_grid_select: Option<String>,
    /// Start in grid focus mode (pattern fills the window)
    #[arg(long)]
    pub siren_grid_focus: bool,
    /// Scripted real input for the grid (test harness), `;`-separated:
    /// `stroke:C,S0-S1[,C2]` `erase:..` `select:C0-C1,S0-S1` `head:C` `shead:C`
    /// `key:[ctrl+|shift+]NAME` `copy` `paste` `wait:N` `dump` (visual columns, 1-based)
    #[arg(long)]
    pub siren_grid_script: Vec<String>,
    /// Asset Library folder (overrides the saved setting for this run, never persisted,
    /// created when missing)
    #[arg(long)]
    pub library: Option<PathBuf>,
    /// Folder File > "Save As…" writes to (instead of the Windows dialog; scripted runs)
    #[arg(long)]
    pub save_as_path: Option<PathBuf>,
    /// Zip the Library's "Import .zip…" button reads (instead of the file picker;
    /// scripted runs)
    #[arg(long)]
    pub library_zip: Option<PathBuf>,
    /// Library search text on startup
    #[arg(long)]
    pub library_search: Option<String>,
    /// Library section on startup: all | base | vehicle | universal | recent
    #[arg(long)]
    pub library_section: Option<String>,
    /// Library browser view: grid | list
    #[arg(long)]
    pub library_view: Option<String>,
    /// Select an asset (id or name) in the Library tab; `NAME,credits` opens its Credits page
    #[arg(long)]
    pub library_select: Option<String>,
    /// Insert an asset into the open project: `ASSET[,bone=roof][,merge=0]` (repeatable; one
    /// undo step each)
    #[arg(long)]
    pub library_insert: Vec<String>,
    /// Save nodes as a part: `node=a;b,section=universal|vehicle,category=lightbar,name=..,
    /// tags=x;y,fits=BASE,bone=roof,author=..,credit=..,url=..,terms=free;no-fivem,permission=DATE`
    /// (no node= -> the --select selection; no bone= -> the suggested bone)
    #[arg(long)]
    pub library_save_part: Option<String>,
    /// Save the open document as a base: `name=..,author=..,credit=..,url=..,terms=..`
    #[arg(long)]
    pub library_save_base: Option<String>,
    /// Create a project from a library base and open it: `BASE,OUT.upfit`
    #[arg(long)]
    pub library_new_project: Option<String>,
    /// Open a library dialog on startup: save-part | save-base
    #[arg(long)]
    pub library_dialog: Option<String>,
    /// Pre-fill the --library-dialog fields (same keys as --library-save-part)
    #[arg(long)]
    pub library_dialog_fill: Option<String>,
    /// After --library-insert: Undo then Redo through the app's undo entry points and log the
    /// node counts (proof that an insert is one undo step)
    #[arg(long)]
    pub library_undo_redo: bool,
    /// Model health: click the finding whose id (exact, then substring) or subject
    /// matches once the report lands (select + isolate + frame)
    #[arg(long)]
    pub health_select: Option<String>,
    /// Write the health report as JSON (+ .txt next to it) once computed
    #[arg(long)]
    pub health_save: Option<PathBuf>,
    /// Save a preset from the open project: `kind=material|lighting|extras|rig|meta,name=..,
    /// tags=a;b,desc=..,author=..,credit=..,url=..,terms=..[,materials=a;b][,bone=..]
    /// [,section=Handling|Vehicle|Variations][,dialog=1]` (repeatable; dialog=1 leaves the save
    /// dialog open for a screenshot)
    #[arg(long)]
    pub preset_save: Vec<String>,
    /// Apply a preset (id or unique name): `ID[,preview][,mode=add][,over][,sirens-only]`;
    /// `preview` opens the preview diff and stops there
    #[arg(long)]
    pub preset_apply: Option<String>,
    /// Library tab shows presets: all | material | lighting | extras | rig | meta
    #[arg(long)]
    pub library_presets: Option<String>,
    /// Select a preset in the Library tab: `ID|NAME[,credits]`
    #[arg(long)]
    pub preset_select: Option<String>,
    /// Open the Batch export dialog on startup
    #[arg(long)]
    pub batch_dialog: bool,
    /// Add projects / .z3d files / folders to the batch (`;` or `,` separated; repeatable)
    #[arg(long)]
    pub batch_add: Vec<String>,
    /// Batch output root
    #[arg(long)]
    pub batch_out: Option<PathBuf>,
    /// Batch options: `pack=NAME,force,parallel,skip-unchanged,serial,no-pack`
    #[arg(long)]
    pub batch_opts: Option<String>,
    /// Start the batch once the window is up (screenshot waits for the end)
    #[arg(long)]
    pub batch_run: bool,
    /// Cancel the running batch once this many projects finished (test of cancel)
    #[arg(long)]
    pub batch_cancel_after: Option<usize>,
    /// Scripted real input for dialogs: `wait:N;click:preset_apply;key:ctrl+z;
    /// until:batch-finished=1;dump` (repeatable)
    #[arg(long)]
    pub ui_script: Vec<String>,
    /// Auto-LOD: preset vanilla | lighter | heavier
    #[arg(long)]
    pub lod_preset: Option<String>,
    /// Auto-LOD custom budgets `1=30000,2=0.2,3=5%` (triangles or ratio of L0)
    #[arg(long)]
    pub lod_budget: Option<String>,
    /// Auto-LOD: plan at load (the LODs tab shows the dry run)
    #[arg(long)]
    pub lod_plan: bool,
    /// Auto-LOD: generate at load (worker thread; the window shot waits for it)
    #[arg(long)]
    pub lod_generate: bool,
    /// Auto-LOD: also replace hand-made LODs
    #[arg(long)]
    pub lod_overwrite_manual: bool,
    /// Auto-LOD: save the project after the generation landed
    #[arg(long)]
    pub lod_save: bool,
    /// Auto-LOD: cancel the generation after N ms (test of cancel)
    #[arg(long)]
    pub lod_cancel_after: Option<u64>,
    /// Auto-LOD review: show only this LOD (0-4)
    #[arg(long)]
    pub lod_show: Option<u8>,
    /// Auto-LOD review: compare with L0, `split` (side by side) or `hold`
    #[arg(long)]
    pub lod_compare: Option<String>,
    /// Auto-LOD review: simulate this distance in metres (LOD by vehicles.meta lodDistances)
    #[arg(long)]
    pub lod_distance: Option<f32>,
    /// Auto-LOD review: wireframe overlay
    #[arg(long)]
    pub lod_wire: bool,
    /// Auto-LOD: accept `all` | N | `part=NAME[,level=N]` (repeatable, one undo step each)
    #[arg(long)]
    pub lod_accept: Vec<String>,
    /// Auto-LOD: reject (remove) `all` | N | `part=NAME[,level=N]` (repeatable)
    #[arg(long)]
    pub lod_reject: Vec<String>,
    /// Test rig: reparent nodes keeping their world placement, `siren1-8=extra_1` (repeatable)
    #[arg(long)]
    pub rig_parent: Vec<String>,
    /// Add-ons folder for this run (never the user's real one in scripts/tests)
    #[arg(long)]
    pub addon_root: Option<PathBuf>,
    /// Install an add-on (folder or .zip) into the add-ons folder (repeatable)
    #[arg(long)]
    pub addon_install: Vec<PathBuf>,
    /// Enable an add-on for the user (repeatable)
    #[arg(long)]
    pub addon_enable: Vec<String>,
    /// Turn an add-on off for this project (project override, one undo step)
    #[arg(long)]
    pub addon_project_off: Vec<String>,
    /// Set an add-on form field: `ID:FIELD=VALUE`, `ID:FORM.FIELD=VALUE`, `ID:list[i].sub=VALUE`
    /// (repeatable; one undo step each)
    #[arg(long)]
    pub addon_set: Vec<String>,
    /// Import a config file through an add-on importer: `ID:IMPORTER=PATH`
    #[arg(long)]
    pub addon_import: Vec<String>,
    /// Preview an add-on state on the model: `ID:STATE` (id or label)
    #[arg(long)]
    pub addon_state: Vec<String>,
    /// Open the Add-ons manager window
    #[arg(long)]
    pub addons_manager: bool,
    /// Select an add-on (manager + Add-ons tab)
    #[arg(long)]
    pub addon_select: Option<String>,
    /// Add-ons tab view: form | export
    #[arg(long)]
    pub addon_view: Option<String>,
    /// Export preview: file index to show
    #[arg(long)]
    pub addon_file: Option<usize>,
    /// Dock the Add-ons tab in the right dock instead of the bottom one (layout test)
    #[arg(long)]
    pub addons_dock: Option<String>,
    /// Scroll the add-on form to this field id
    #[arg(long)]
    pub addon_focus: Option<String>,
    /// Selected mode for this run (on | off; overrides the saved setting, not saved)
    #[arg(long)]
    pub selected_mode: Option<String>,
    /// Scripted runs show the "Where you left off" card only with `on` (`off` hides it
    /// for any run); a saved "do not show" still counts
    #[arg(long)]
    pub left_off_card: Option<String>,
    /// Local axis display `show,all,mode` (tripod / all nodes / Move-axis mode)
    #[arg(long)]
    pub local_axes: Option<String>,
    /// Viewport layout for this run: `single` (one view fills the viewport) or
    /// `quad` (ZModeler's four-view split); overrides the saved choice, not saved
    #[arg(long)]
    pub layout: Option<String>,
    /// Views of the four panes, comma-separated (default `front,left,top,persp`;
    /// names: persp, user, front, back, left, right, top, bottom)
    #[arg(long)]
    pub views: Option<String>,
    /// Shading of the four panes, comma-separated `wire|solid|textured`
    #[arg(long)]
    pub shading: Option<String>,
    /// View > Light preview > Ground under the car / Darker view for sirens at start: on (default) | off
    #[arg(long)]
    pub siren_ground: Option<String>,
    #[arg(long)]
    pub siren_dusk: Option<String>,
    /// View > Light preview > Glow at start: off | low | normal (default)
    #[arg(long)]
    pub siren_glow: Option<String>,
    /// View > Light preview > Stage view while the pattern plays, at start: on (default) | off | hold (for
    /// pictures: the stage also while paused)
    #[arg(long)]
    pub siren_stage: Option<String>,
    /// View > Detail maps at start: on (default) | off
    #[arg(long)]
    pub detail_maps: Option<String>,
    /// Active pane (0..3 or a view name present in the panes)
    #[arg(long)]
    pub active_view: Option<String>,
    /// Maximise the active pane at start (four-view layout)
    #[arg(long)]
    pub maximise: bool,
    /// Object copy from the command line (`node=NAME[,children][,mirror=x|y|z][,axes][,name=N]`)
    #[arg(long)]
    pub copy_node: Vec<String>,
    /// Open the UV editor beside the 3D view for the `--select`ed part at start
    /// (Surface ▸ Mapping ▸ Edit UV)
    #[arg(long)]
    pub edit_uv: bool,
    /// UV channel the UV editor shows (0-based, as in `upfit_mesh::uv`)
    #[arg(long)]
    pub uv_channel: Option<u8>,
    /// UV editor options `sync=on|off,mode=vertex|edge|face|island,tool=select|move|rotate|scale,bg=checker|plain|N,stretch=angle|area,overlap,checker3d,other-lods,sticky=vertex`
    #[arg(long)]
    pub uv: Option<String>,
    /// Open the UV editor as its own dock tab (bottom dock) at start
    #[arg(long)]
    pub uv_tab: bool,
}

/// Started from a command prompt, `--help` and the log lines still go there. Output that was sent to a
/// file or a pipe is left alone.
fn join_console() {
    #[cfg(all(windows, not(debug_assertions)))]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetStdHandle(which: u32) -> isize;
            fn AttachConsole(process: u32) -> i32;
        }
        const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        // SAFETY: documented calls with plain numbers. Without a console to join the second one fails
        // and nothing changes.
        unsafe {
            if matches!(GetStdHandle(STD_OUTPUT_HANDLE), 0 | -1) {
                AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
    }
}

/// Names of the arguments that are really on the command line. clap also lists the group it makes of all of them
/// (`Args`), as given with the first argument: that is no argument, and `launcher::starts_on` took it for one.
fn given(m: &clap::ArgMatches) -> Vec<String> {
    let c = Args::command();
    let on_line = |a: &clap::Arg| m.try_contains_id(a.get_id().as_str()).is_ok() && m.value_source(a.get_id().as_str()) == Some(ValueSource::CommandLine);
    c.get_arguments().filter(|a| on_line(a)).map(|a| a.get_id().to_string()).collect()
}

fn parse_args() -> Args {
    let m = Args::command().get_matches();
    let mut a = Args::from_arg_matches(&m).unwrap_or_else(|e| e.exit());
    a.given = given(&m);
    // `upfit car.z3d` (a double click in Explorer) = `upfit --open car.z3d`
    if !a.check && a.open.is_none() {
        a.open = a.files.first().cloned();
    }
    a
}

/// When the program began (the log says how long the first frame and the first model took).
static BEGIN: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);

fn main() -> eframe::Result<()> {
    std::sync::LazyLock::force(&BEGIN);
    join_console();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let mut args = parse_args();
    if !update_flow::begin(&mut args) {
        return Ok(());
    }
    surface_guard::panic_message(!args.ui_script.is_empty() || args.window_shot.is_some());
    let (w, h) = args
        .size
        .split_once('x')
        .and_then(|(a, b)| Some((a.parse::<f32>().ok()?, b.parse::<f32>().ok()?)))
        .unwrap_or((1600.0, 960.0));
    if args.no_bc {
        // read by ViewportRenderer::new (edition 2021: set_var is safe; single-threaded here)
        std::env::set_var("UPFIT_NO_BC", "1");
    }
    let mut wgpu_options = egui_wgpu::WgpuConfiguration::default();
    // Request BC texture compression when the adapter has it (all desktop D3D/Vulkan GPUs);
    // the renderer falls back to CPU decoding when it is missing.
    if let egui_wgpu::WgpuSetup::CreateNew(c) = &mut wgpu_options.wgpu_setup {
        let base = c.device_descriptor.clone();
        c.device_descriptor = Arc::new(move |adapter| {
            let mut d = base(adapter);
            d.required_features |= adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC;
            d
        });
    }
    // a run with a UI script keeps its own time and does not wait for the display (see `ui_script::Pace`)
    wgpu_options.surface.present_mode =
        if args.no_vsync || ui_script::own_pace(&args) { wgpu::PresentMode::AutoNoVsync } else { wgpu::PresentMode::AutoVsync };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(if args.check { "Upfit Check" } else { "Upfit" })
            .with_icon(brand::window_icon(brand::Art::Mark))
            .with_inner_size([w, h])
            .with_min_inner_size([800.0, 500.0]),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options,
        ..Default::default()
    };
    eframe::run_native("Upfit", options, Box::new(move |cc| Ok(Box::new(app::UpfitApp::new(cc, args)))))
}
