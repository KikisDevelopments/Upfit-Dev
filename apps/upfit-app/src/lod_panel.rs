//! Auto-LOD panel: bottom-dock tab "LODs" on the `upfit-lod` core.
//!
//! Left: preset (Vanilla-like / Lighter / Heavier / Custom budgets), vehicle class + its vanilla
//! per-LOD medians, the PLAN (per LOD: triangles now -> target vs the vanilla median, bars),
//! Generate (worker thread, progress, cancel). Middle: PARTS table (part, category, L0 triangles,
//! per-LOD action cells = rule or override: auto / ratio / keep / drop / merge / sloppy, reset to
//! default rule, badges AUTO / MANUAL() / ACCEPTED / STALE, accept / reject per part). Right: REVIEW
//! (L0..L4 switcher = the existing viewport LOD filter, hold-to-compare and split compare against
//! L0, wireframe overlay, simulate distance from vehicles.meta `lodDistances`, per-LOD stats,
//! Accept / Reject per LOD, stale chip + Re-generate).
//!
//! Every project edit is ONE undo step: the core returns a `SceneEdit` (generation, accept,
//! reject, rules) that goes through `State::apply_edit` (app History + project journal). Edits
//! that add / remove meshes re-flatten the render scene ([`sync_structure`], also on undo/redo).
//! Pure logic (phase machine, distance pick, rule overrides, CLI parsing) is unit-tested.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use upfit_lod::{Budget, Existing, LevelRule, LodAction, LodOptions, LodPlan, LodResult, LodRules, LodSelection, PartCategory, PartOverride, Preset};

use crate::app::{State, Tab};
use crate::scene::{LodFilter, LodTag};
use crate::theme::{ACCENT, BG_INPUT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::theme::{card, chip};

#[allow(non_snake_case)]

fn RED() -> Color32 {

    crate::theme::error_or(Color32::from_rgb(0xFF, 0x5A, 0x52))

}
#[allow(non_snake_case)]
fn GREEN() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x8A))
}
#[allow(non_snake_case)]
fn MANUAL() -> Color32 {
    crate::theme::fit(Color32::from_rgb(0xB0, 0xB4, 0xBC))
}

// =========================================================================== pure logic

/// Panel phase (state machine, unit-tested).
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// nothing planned yet (no document / not shown)
    Idle,
    /// a plan exists, nothing generated in this session
    Planned,
    Generating,
    /// generated LODs exist in the document: review + accept / reject
    Review,
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    /// a (re)plan finished; `auto` = the document holds auto LODs
    Planned { auto: bool },
    PlanFailed(String),
    Start,
    Done,
    Cancelled,
    Failed(String),
    /// accept / reject / undo changed the auto LODs; `auto` = some are left
    AutoChanged { auto: bool },
}

pub fn next(p: &Phase, e: &Ev) -> Phase {
    use Phase as P;
    match (p, e) {
        // a running generation only ends through its own result
        (P::Generating, Ev::Done) => P::Review,
        (P::Generating, Ev::Cancelled) => P::Cancelled,
        (P::Generating, Ev::Failed(x)) => P::Failed(x.clone()),
        (P::Generating, _) => P::Generating,
        (_, Ev::Start) => P::Generating,
        (P::Cancelled | P::Failed(_), Ev::Planned { auto: false }) => p.clone(),
        (_, Ev::Planned { auto: true }) => P::Review,
        (P::Review, Ev::Planned { auto: false }) => P::Planned,
        (_, Ev::Planned { auto: false }) => P::Planned,
        (_, Ev::PlanFailed(x)) => P::Failed(x.clone()),
        (_, Ev::AutoChanged { auto: true }) => P::Review,
        (P::Review, Ev::AutoChanged { auto: false }) => P::Planned,
        (_, Ev::AutoChanged { .. }) => p.clone(),
        (_, Ev::Done | Ev::Cancelled | Ev::Failed(_)) => p.clone(),
    }
}

/// `lodDistances` from vehicles.meta text (`<lodDistances content="float_array">10 25 ...`).
pub fn parse_lod_distances(meta: &str) -> Option<Vec<f32>> {
    let a = meta.find("<lodDistances")?;
    let rest = &meta[a..];
    let s = rest.find('>')? + 1;
    let e = rest.find("</lodDistances>")?;
    let v: Vec<f32> = rest[s..e].split_whitespace().filter_map(|x| x.parse().ok()).collect();
    (!v.is_empty()).then_some(v)
}

/// Vanilla police default when the project has no vehicles.meta yet.
pub const DEFAULT_DISTANCES: [f32; 5] = [15.0, 35.0, 70.0, 140.0, 500.0];

/// LOD the game draws at distance `d` (metres): the first level whose switch distance is not
/// passed. None = beyond the last distance (not drawn).
pub fn lod_for_distance(dists: &[f32], d: f32) -> Option<u8> {
    dists.iter().take(5).position(|&x| d <= x).map(|i| i as u8)
}

/// Set (Some) or clear (None) a part's level override; returns whether the rules changed.
pub fn set_override(rules: &mut LodRules, part: &str, level: u8, action: Option<LodAction>) -> bool {
    let k = (level.clamp(1, 4) - 1) as usize;
    let before = rules.parts.get(part).cloned();
    let o = rules.parts.entry(part.to_string()).or_default();
    o.levels[k] = action.map(LevelRule::new);
    let empty = o.levels.iter().all(|l| l.is_none()) && o.category.is_none() && !o.exclude;
    if empty {
        rules.parts.remove(part);
    }
    rules.parts.get(part).cloned() != before
}

/// "Reset to default rule": drop every override of the part.
pub fn reset_part(rules: &mut LodRules, part: &str) -> bool {
    rules.parts.remove(part).is_some()
}

pub fn set_category(rules: &mut LodRules, part: &str, cat: Option<PartCategory>) -> bool {
    let before = rules.parts.get(part).cloned();
    let o = rules.parts.entry(part.to_string()).or_default();
    o.category = cat;
    if o.levels.iter().all(|l| l.is_none()) && o.category.is_none() && !o.exclude {
        rules.parts.remove(part);
    }
    rules.parts.get(part).cloned() != before
}

pub fn is_overridden(rules: &LodRules, part: &str, level: u8) -> bool {
    rules.parts.get(part).is_some_and(|o: &PartOverride| o.levels[(level.clamp(1, 4) - 1) as usize].is_some())
}

/// Action kinds offered in a cell.
pub const ACTIONS: [&str; 6] = ["auto", "ratio", "keep", "drop", "merge", "sloppy"];

pub fn action_kind(a: &LodAction) -> &'static str {
    match a {
        LodAction::Auto { .. } => "auto",
        LodAction::Ratio { .. } => "ratio",
        LodAction::Keep => "keep",
        LodAction::Drop => "drop",
        LodAction::Merge { .. } => "merge",
        LodAction::Sloppy { .. } => "sloppy",
    }
}

/// Action of kind `k` keeping the numeric parameter of `prev` where it makes sense.
pub fn action_of(k: &str, prev: &LodAction) -> LodAction {
    let w = match prev {
        LodAction::Auto { weight } | LodAction::Merge { weight } => *weight,
        _ => 1.0,
    };
    let r = match prev {
        LodAction::Ratio { ratio } | LodAction::Sloppy { ratio } => *ratio,
        _ => 0.5,
    };
    match k {
        "ratio" => LodAction::Ratio { ratio: r },
        "keep" => LodAction::Keep,
        "drop" => LodAction::Drop,
        "merge" => LodAction::Merge { weight: w },
        "sloppy" => LodAction::Sloppy { ratio: r.min(0.25) },
        _ => LodAction::Auto { weight: w },
    }
}

/// `--lod-budget "1=30000,2=0.2,3=5%"`: triangles (integer) or ratio (`0.x` / `N%`).
pub fn parse_budgets(s: &str) -> Result<[Option<Budget>; 5], String> {
    let mut out = [None; 5];
    for item in s.split([',', ';']).map(str::trim).filter(|x| !x.is_empty()) {
        let (l, v) = item.split_once('=').ok_or(format!("{item}: expected LEVEL=VALUE"))?;
        let l: usize = l.trim().trim_start_matches(['L', 'l']).parse().map_err(|_| format!("{item}: bad level"))?;
        if !(1..=4).contains(&l) {
            return Err(format!("{item}: level must be 1..4"));
        }
        let v = v.trim();
        out[l] = Some(if let Some(p) = v.strip_suffix('%') {
            Budget::Ratio(p.parse::<f32>().map_err(|_| format!("{item}: bad percent"))? / 100.0)
        } else if v.contains('.') {
            Budget::Ratio(v.parse().map_err(|_| format!("{item}: bad ratio"))?)
        } else {
            Budget::Triangles(v.parse().map_err(|_| format!("{item}: bad triangle count"))?)
        });
    }
    Ok(out)
}

pub fn parse_preset(s: &str) -> Option<Preset> {
    match s.trim().to_ascii_lowercase().as_str() {
        "vanilla" | "vanilla-like" | "vanilla_like" => Some(Preset::VanillaLike),
        "lighter" | "light" => Some(Preset::Lighter),
        "heavier" | "heavy" => Some(Preset::Heavier),
        _ => None,
    }
}

/// `--lod-accept / --lod-reject`: `all`, `N` (level), `part=NAME[,level=N]`.
pub fn parse_selection(s: &str, part_index: impl Fn(&str) -> Option<usize>) -> Result<LodSelection, String> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("all") {
        return Ok(LodSelection::All);
    }
    if let Ok(l) = s.trim_start_matches(['L', 'l']).parse::<u8>() {
        return Ok(LodSelection::Level(l));
    }
    let mut part = None;
    let mut level = None;
    for kv in s.split(',') {
        match kv.split_once('=') {
            Some(("part", v)) => part = Some(part_index(v.trim()).ok_or(format!("no L0 part named {v}"))?),
            Some(("level", v)) => level = Some(v.trim().trim_start_matches(['L', 'l']).parse::<u8>().map_err(|_| format!("bad level {v}"))?),
            _ => return Err(format!("{kv}: expected all | N | part=NAME[,level=N]")),
        }
    }
    match (part, level) {
        (Some(l0), Some(level)) => Ok(LodSelection::PartLevel { l0, level }),
        (Some(l0), None) => Ok(LodSelection::Part { l0 }),
        _ => Err(format!("{s}: expected all | N | part=NAME[,level=N]")),
    }
}

pub fn fmt_n(n: usize) -> String {
    crate::health_panel::fmt_n(n as f64)
}

// =========================================================================== state

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Compare {
    #[default]
    Off,
    /// split screen: left half L0, right half the reviewed LOD (same camera)
    Split,
}

type JobOut = (u64, Result<upfit_lod::LodGeneration, upfit_lod::LodError>, f64);

pub struct Job {
    rx: Receiver<JobOut>,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<(usize, usize, String)>>,
    started: Instant,
    /// document revision the snapshot was taken at
    revision: u64,
    frames: Vec<Instant>,
}

pub struct LodUi {
    pub phase: Phase,
    pub preset: Preset,
    pub custom: bool,
    pub budgets: [Option<Budget>; 5],
    pub overwrite_manual: bool,
    pub l3_no_interior: bool,
    pub plan: Option<LodPlan>,
    pub plan_err: Option<String>,
    plan_key: Option<u64>,
    pub plan_ms: f64,
    pub job: Option<Job>,
    pub result: Option<LodResult>,
    pub last_gen: Option<GenTiming>,
    pub compare: Compare,
    pub split: f32,
    /// LOD filter before a hold-to-compare press
    hold_prev: Option<LodFilter>,
    pub wire: bool,
    pub distance: Option<f32>,
    pub filter: String,
    /// working copy of the rules while a ratio is dragged (committed on release)
    drag_rules: Option<LodRules>,
    pub log: Vec<String>,
    pub wanted: bool,
    pub cli_done: bool,
    pub cancel_after_ms: Option<u64>,
    pub rebuild_ms: Vec<f64>,
    /// camera distance to apply on the next viewport frame (after a pending frame-all)
    dist_pending: bool,
    /// Per scene node, outside the exported vehicle (`Options` variants...).
    pub outside: Vec<bool>,
    /// Triangles per level of those nodes (shown in the panel; never exported).
    pub unexported_tris: [usize; 5],
    /// Draw the not-exported nodes during LOD review anyway.
    pub show_unexported: bool,
    outside_key: (usize, usize),
    hide_state: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GenTiming {
    pub snapshot_ms: f64,
    pub worker_ms: f64,
    pub apply_ms: f64,
    pub rebuild_ms: f64,
    pub longest_gap_ms: f64,
    pub frames: usize,
}

impl Default for LodUi {
    fn default() -> Self {
        LodUi {
            phase: Phase::Idle,
            preset: Preset::VanillaLike,
            custom: false,
            budgets: [None; 5],
            overwrite_manual: false,
            l3_no_interior: true,
            plan: None,
            plan_err: None,
            plan_key: None,
            plan_ms: 0.0,
            job: None,
            result: None,
            last_gen: None,
            compare: Compare::Off,
            split: 0.5,
            hold_prev: None,
            wire: false,
            distance: None,
            filter: String::new(),
            drag_rules: None,
            log: vec![],
            wanted: false,
            cli_done: false,
            cancel_after_ms: None,
            rebuild_ms: vec![],
            dist_pending: false,
            outside: vec![],
            unexported_tris: [0; 5],
            show_unexported: false,
            outside_key: (usize::MAX, usize::MAX),
            hide_state: false,
        }
    }
}

/// Hide node `i` in the viewport and the LOD totals? True for nodes outside the
/// exported vehicle while LOD review is active (the LODs tab / a --lod-* flag) and the user did
/// not ask to see them. Root cause of the "doubled parts": the sample car's `Options` group
/// (alternative bumpers / wheels) was drawn on top of the generated LODs and summed into L1.
pub fn hides(st: &State, i: usize) -> bool {
    st.lods.wanted && !st.lods.show_unexported && st.lods.outside.get(i).copied().unwrap_or(false)
}

/// Refresh [`LodUi::outside`] when the document's structure changed (cheap key: node / mesh count).
fn sync_outside(st: &mut State) {
    let h = st.lods.wanted && !st.lods.show_unexported;
    if h != st.lods.hide_state {
        st.lods.hide_state = h;
        st.draws_dirty = true;
    }
    let Some(d) = doc(st) else { return };
    let key = (d.nodes.len(), d.meshes.len());
    if key == st.lods.outside_key {
        return;
    }
    let out = upfit_lod::workflow::not_exported(d);
    let (_, o) = upfit_lod::workflow::level_triangles(d);
    st.lods.outside = out;
    st.lods.unexported_tris = o;
    st.lods.outside_key = key;
    st.draws_dirty = true;
}

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

pub fn busy(st: &State) -> bool {
    st.lods.job.is_some()
}

pub fn take_log(st: &mut State) -> Vec<String> {
    std::mem::take(&mut st.lods.log)
}

fn options(st: &State) -> LodOptions {
    let mut o = LodOptions::preset(st.lods.preset);
    if st.lods.custom {
        o.budgets = st.lods.budgets;
    }
    o.overwrite_manual = st.lods.overwrite_manual;
    o.compound = st.ws.layout.compound_lods;
    o.l3_no_interior = st.lods.l3_no_interior;
    o
}

fn plan_key(st: &State) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let s = st.scene.as_ref()?;
    doc(st)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.path.hash(&mut h);
    s.load_ms.to_bits().hash(&mut h);
    st.history.revision.hash(&mut h);
    st.history.undo_depth().hash(&mut h);
    serde_json::to_string(&options(st)).unwrap_or_default().hash(&mut h);
    Some(h.finish())
}

fn any_auto(st: &State) -> bool {
    doc(st).is_some_and(|d| !upfit_lod::auto_lods(d).is_empty())
}

/// (Re)plan when the document or the options changed (pure + fast, UI thread, timed).
pub fn replan(st: &mut State, force: bool) {
    let Some(key) = plan_key(st) else { return };
    if !force && st.lods.plan_key == Some(key) {
        return;
    }
    let t = Instant::now();
    let opts = options(st);
    let r = upfit_lod::plan_lods(doc(st).unwrap(), &opts);
    st.lods.plan_ms = t.elapsed().as_secs_f64() * 1000.0;
    st.lods.plan_key = Some(key);
    let auto = any_auto(st);
    match r {
        Ok(p) => {
            st.lods.log.push(format!(
                "plan ({}, class {}, {} parts, {:.1} ms): {}",
                p.preset.label(),
                p.class,
                p.parts.len(),
                st.lods.plan_ms,
                p.levels.iter().map(|l| format!("L{} {} -> target {} (vanilla {})", l.level, fmt_n(l.l0_triangles), fmt_n(l.target), l.vanilla_median.map(fmt_n).unwrap_or("-".into()))).collect::<Vec<_>>().join("; ")
            ));
            st.lods.plan = Some(p);
            st.lods.plan_err = None;
            st.lods.phase = next(&st.lods.phase, &Ev::Planned { auto });
        }
        Err(e) => {
            st.lods.plan_err = Some(e.to_string());
            st.lods.log.push(format!("plan failed: {e}"));
            st.lods.phase = next(&st.lods.phase, &Ev::PlanFailed(e.to_string()));
        }
    }
}

/// Start a generation on the `upfit-lod` worker (doc snapshot without texture bytes).
pub fn start_generate(st: &mut State, ctx: &egui::Context) {
    if st.lods.job.is_some() {
        return;
    }
    replan(st, false);
    let Some(plan) = st.lods.plan.clone() else {
        st.status = "LODs: no plan (open a .z3d or project)".into();
        return;
    };
    let Some(d) = doc(st) else { return };
    let t = Instant::now();
    let snap = upfit_scene::Scene {
        name: d.name.clone(),
        space: d.space.clone(),
        nodes: d.nodes.clone(),
        roots: d.roots.clone(),
        meshes: d.meshes.clone(),
        materials: d.materials.clone(),
        textures: d.textures.iter().map(|t| upfit_scene::Texture { name: t.name.clone(), dds: None, width: t.width, height: t.height, mip_levels: t.mip_levels, format: t.format.clone(), dictionary: t.dictionary.clone(), source_id: t.source_id }).collect(),
        props: d.props.clone(),
    };
    let snapshot_ms = t.elapsed().as_secs_f64() * 1000.0;
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(Mutex::new((0usize, 0usize, String::from("starting"))));
    let (c2, p2, ctx2) = (cancel.clone(), progress.clone(), ctx.clone());
    let rev = st.history.revision;
    std::thread::Builder::new()
        .name("upfit-lod".into())
        .spawn(move || {
            let t = Instant::now();
            let ctx3 = ctx2.clone();
            let cb = move |p: &upfit_lod::Progress| {
                *p2.lock().unwrap() = (p.done, p.total, p.stage.clone());
                ctx3.request_repaint();
            };
            let ctl = upfit_lod::Control { progress: Some(&cb), cancel: Some(&c2) };
            let r = upfit_lod::compute_lods(&snap, &plan, &ctl);
            let _ = tx.send((rev, r, t.elapsed().as_secs_f64() * 1000.0));
            ctx2.request_repaint();
        })
        .expect("spawn lod worker");
    st.lods.job = Some(Job { rx, cancel, progress, started: Instant::now(), revision: rev, frames: vec![] });
    st.lods.last_gen = Some(GenTiming { snapshot_ms, ..Default::default() });
    st.lods.phase = next(&st.lods.phase, &Ev::Start);
    st.lods.log.push(format!("generate: snapshot {snapshot_ms:.1} ms (geometry only, no texture bytes); worker started"));
    st.status = "Generating LODs on a worker thread…".into();
}

pub fn cancel(st: &mut State) {
    if let Some(j) = &st.lods.job {
        j.cancel.store(true, Ordering::Relaxed);
        st.lods.log.push("generate: cancel requested".into());
    }
}

/// Per frame: poll the worker, frame-gap measurement, CLI follow-ups, structure sync.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    sync_outside(st);
    if let Some(j) = st.lods.job.as_mut() {
        j.frames.push(Instant::now());
        ctx.request_repaint();
        if let Some(ms) = st.lods.cancel_after_ms {
            if j.started.elapsed().as_millis() as u64 >= ms && !j.cancel.load(Ordering::Relaxed) {
                j.cancel.store(true, Ordering::Relaxed);
                st.lods.log.push(format!("generate: --lod-cancel-after {ms} ms -> cancel"));
            }
        }
    }
    let landed = st.lods.job.as_ref().and_then(|j| j.rx.try_recv().ok());
    if let Some((rev, r, worker_ms)) = landed {
        let j = st.lods.job.take().unwrap();
        let gaps: Vec<f64> = j.frames.windows(2).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).collect();
        let longest = gaps.iter().copied().fold(0.0, f64::max);
        let mut tm = st.lods.last_gen.take().unwrap_or_default();
        tm.worker_ms = worker_ms;
        tm.longest_gap_ms = longest;
        tm.frames = j.frames.len();
        match r {
            Ok(_) if rev != st.history.revision || j.revision != rev => {
                st.lods.phase = next(&st.lods.phase, &Ev::Failed("the model changed while generating: run Generate again".into()));
                st.lods.log.push("generate: discarded (document changed during the run)".into());
            }
            Ok(gen) if upfit_lod::is_noop(&gen.edit) => {
                st.lods.phase = next(&st.lods.phase, &Ev::Done);
                st.lods.log.push(format!("generate: nothing to change (every LOD up to date) after {worker_ms:.0} ms - no undo step pushed"));
                st.status = "LODs are up to date - nothing generated".into();
                st.lods.result = Some(gen.result);
            }
            Ok(gen) => {
                let t = Instant::now();
                let label = gen.edit.label();
                let n_rebuilds = st.lods.rebuild_ms.len();
                let ok = st.apply_edit(gen.edit, None);
                if ok && st.lods.rebuild_ms.len() == n_rebuilds {
                    // same vertex-count multiset (a re-generate replacing like for like)
                    let ms = rebuild_render(st);
                    st.lods.rebuild_ms.push(ms);
                }
                tm.apply_ms = t.elapsed().as_secs_f64() * 1000.0 - st.lods.rebuild_ms.last().copied().unwrap_or(0.0);
                tm.rebuild_ms = st.lods.rebuild_ms.last().copied().unwrap_or(0.0);
                if ok {
                    let res = gen.result;
                    st.lods.log.push(format!(
                        "generate: done in {worker_ms:.0} ms on the worker ({} added, {} replaced, {} manual replaced); applied as ONE undo step \"{label}\" in {:.0} ms (render re-flatten {:.0} ms); UI longest frame gap while generating {longest:.1} ms over {} frames",
                        res.added, res.replaced, res.manual_replaced, tm.apply_ms, tm.rebuild_ms, tm.frames
                    ));
                    for l in &res.levels {
                        st.lods.log.push(format!(
                            "  L{}: {} -> {} tris (target {}, vanilla {}), {} verts, max error {:.4}, crack gap {:.4} ({} moved border verts), dropped {}, warnings {}",
                            l.level, fmt_n(l.triangles_before), fmt_n(l.triangles_after), fmt_n(l.target), l.vanilla_median.map(fmt_n).unwrap_or("-".into()), fmt_n(l.vertices_after), l.max_error, l.crack.max_gap, l.crack.moved, l.dropped_parts.len(), l.warnings.len()
                        ));
                        st.lods.log.push(format!(
                            "  L{} seams between parts: generated {} open of {} (largest {:.3} m) · hand-made {} open of {} (largest {:.3} m)",
                            l.level, l.seams.open, l.seams.seam_vertices, l.seams.max_gap, l.seams_kept.open, l.seams_kept.seam_vertices, l.seams_kept.max_gap
                        ));
                        for f in &l.floors {
                            st.lods.log.push(format!("  L{} floor: {} {} tris (target {}): {}", l.level, f.name, fmt_n(f.triangles), fmt_n(f.target), f.why));
                        }
                    }
                    st.status = format!("Generated LODs: {} added / {} replaced · one undo step · review them in the LODs tab", res.added, res.replaced);
                    st.lods.result = Some(res);
                    st.lods.phase = next(&st.lods.phase, &Ev::Done);
                    if matches!(st.lod, LodFilter::L(0) | LodFilter::All) {
                        st.set_lod(LodFilter::L(1));
                    }
                } else {
                    st.lods.phase = next(&st.lods.phase, &Ev::Failed(st.status.clone()));
                }
            }
            Err(upfit_lod::LodError::Cancelled) => {
                st.lods.phase = next(&st.lods.phase, &Ev::Cancelled);
                st.lods.log.push(format!("generate: cancelled after {worker_ms:.0} ms, nothing changed; UI longest frame gap {longest:.1} ms"));
                st.status = "LOD generation cancelled - nothing changed".into();
            }
            Err(e) => {
                st.lods.phase = next(&st.lods.phase, &Ev::Failed(e.to_string()));
                st.lods.log.push(format!("generate failed: {e}"));
            }
        }
        st.lods.last_gen = Some(tm);
        replan(st, true);
    }
    if st.lods.wanted && st.lods.job.is_none() {
        replan(st, false);
    }
    cli_followups(st);
}

/// After an edit: re-flatten the render scene when meshes / nodes were added or removed
/// (generation, reject, their undo / redo): the render scene's node list / per-node vertex
/// counts no longer match the document. Returns true when it rebuilt.
pub fn sync_structure(st: &mut State) -> bool {
    let Some(s) = st.scene.as_ref() else { return false };
    let Some(d) = s.doc.as_ref() else { return false };
    if !structure_differs(s, d) {
        return false;
    }
    let ms = rebuild_render(st);
    st.lods.rebuild_ms.push(ms);
    true
}

/// Render scene vs document: the multiset of mesh-node vertex counts differs (mesh nodes were
/// added / removed). Mesh-less rig helpers (inserted by rig edits, which remap the render
/// scene themselves) do not count.
pub fn structure_differs(s: &crate::scene::Scene, d: &upfit_scene::Scene) -> bool {
    let mut a: Vec<u32> = d.nodes.iter().filter_map(|n| n.mesh.and_then(|m| d.meshes.get(m))).map(|m| m.positions.len() as u32).filter(|v| *v > 0).collect();
    let mut b: Vec<u32> = s.nodes.iter().filter_map(|n| n.mesh.as_ref()).map(|m| m.verts).filter(|v| *v > 0).collect();
    if a.len() != b.len() {
        return true;
    }
    a.sort_unstable();
    b.sort_unstable();
    a != b
}

/// Re-flatten + upload the render scene from the document (no clone: the doc moves).
pub(crate) fn rebuild_render(st: &mut State) -> f64 {
    let t = Instant::now();
    // mesh edits keep the selection level (and the selection when nodes are unchanged)
    let n_old = st.scene.as_ref().map(|s| s.nodes.len()).unwrap_or(0);
    let counts = st.scene.as_ref().map(|s| s.nodes.iter().map(|n| n.mesh.as_ref().map(|m| (m.verts, m.tris)).unwrap_or((0, 0))).collect()).unwrap_or_default();
    st.mesh_fb.stash = Some(crate::mesh_edit::Stash { selection: st.selection.clone(), nodes: n_old, selected: st.selected, hidden: st.hidden.clone(), counts });
    let Some(old) = st.scene.as_mut() else { return 0.0 };
    let Some(d) = old.doc.take() else { return 0.0 };
    let (path, source, load_ms) = (old.path.clone(), old.source, old.load_ms);
    let mut timings = vec![];
    let res = crate::scene::from_scene(&path, d, st.renderer.bc_supported, &mut timings, &|_, _| {});
    let mut sc = match res {
        Ok(sc) => sc,
        Err(e) => {
            st.status = format!("LODs: render rebuild failed: {e:#}");
            return 0.0;
        }
    };
    sc.source = source;
    sc.load_ms = load_ms;
    let gs = st.renderer.uploader().upload(&mut sc);
    let old_thumbs = std::mem::take(&mut st.thumbs);
    st.renderer.free_thumbnails(&st.rs, &old_thumbs);
    st.renderer.set_scene(Some(gs));
    st.thumbs = st.renderer.register_thumbnails(&st.rs);
    let n = sc.nodes.len();
    // keep the tree / object selection when the selected nodes kept their index and
    // name (undo of a copy removes nodes at the end; the rest of the tree is unchanged)
    let old_names: Vec<(usize, String)> = st.scene.as_ref().map(|s| s.nodes.iter().enumerate().filter(|(i, _)| st.selected == Some(*i) || st.selection.nodes.contains(i)).map(|(i, x)| (i, x.name.clone())).collect()).unwrap_or_default();
    let same = |i: usize| sc.nodes.get(i).is_some_and(|x| old_names.iter().any(|(j, nm)| *j == i && *nm == x.name));
    let keep_selected = st.selected.filter(|&i| same(i));
    let keep_nodes: Vec<usize> = if st.selection.mode == crate::selection::SelectMode::Object { st.selection.nodes.iter().copied().filter(|&i| same(i)).collect() } else { Vec::new() };
    st.hidden = vec![false; n];
    st.selected = keep_selected;
    st.selection = crate::selection::Selection { mode: st.selection.mode, ..Default::default() };
    st.selection.nodes = keep_nodes;
    st.hidden_faces = Default::default();
    st.layout_sig = sc.doc.as_ref().map(crate::selection_ui::layout_signature).unwrap_or(0);
    st.expanded.retain(|&i| i < n);
    st.scene = Some(sc);
    st.recompute_masks();
    crate::vertex_paint::on_scene_loaded(st);
    // materials / textures as in after_doc_change (no recursion: the signature is current)
    if let Some(scene) = st.scene.as_mut() {
        let need = scene.apply_doc_materials(&st.paint_preview);
        for t in need {
            if scene.prepare_texture(t, st.renderer.bc_supported) {
                st.renderer.upload_texture(scene, t);
            }
        }
        st.renderer.rebuild_materials(scene);
    }
    st.draws_dirty = true;
    st.viewport_dirty = true;
    st.render_rebuilt = true;
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    st.lods.log.push(format!("render re-flatten after a structural edit: {ms:.0} ms (UI thread); phases {timings:?}"));
    ms
}

fn apply(st: &mut State, e: Option<upfit_scene::edit::SceneEdit>, what: &str) -> bool {
    match e {
        Some(e) => {
            let ok = st.apply_edit(e, None);
            if ok {
                let auto = any_auto(st);
                st.lods.phase = next(&st.lods.phase, &Ev::AutoChanged { auto });
                st.status = format!("LODs: {what} · one undo step");
                st.lods.log.push(format!("{what}: applied (undo depth {})", st.history.undo_depth()));
                replan(st, true);
            }
            ok
        }
        None => {
            st.status = format!("LODs: {what}: nothing to change");
            false
        }
    }
}

pub fn accept(st: &mut State, sel: LodSelection) -> bool {
    let e = doc(st).and_then(|d| upfit_lod::accept_edit(d, &sel));
    apply(st, e, &format!("accept {sel:?}"))
}

pub fn reject(st: &mut State, sel: LodSelection) -> bool {
    let e = doc(st).and_then(|d| upfit_lod::reject_edit(d, &sel));
    apply(st, e, &format!("reject {sel:?}"))
}

fn current_rules(st: &State) -> LodRules {
    doc(st).and_then(LodRules::from_scene).or_else(|| st.lods.plan.as_ref().map(|p| p.rules.clone())).unwrap_or_default()
}

fn commit_rules(st: &mut State, rules: &LodRules, what: &str) -> bool {
    let e = doc(st).and_then(|d| upfit_lod::rules_edit(d, rules));
    match e {
        Some(e) => {
            let ok = st.apply_edit(e, None);
            if ok {
                st.status = format!("LODs: {what} · one undo step");
                replan(st, true);
            }
            ok
        }
        None => false,
    }
}

/// Lit state of a stale auto LOD set (chip + re-generate).
pub fn stale(st: &State) -> Vec<upfit_lod::StaleLod> {
    doc(st).map(upfit_lod::stale_lods).unwrap_or_default()
}

/// Whole-vehicle triangles / vertices per LOD from the render scene (only what is drawn in LOD
/// review: nodes outside the exported vehicle are left out while they are hidden).
pub fn level_counts(st: &State) -> [(usize, usize, usize); 5] {
    let mut out = [(0usize, 0usize, 0usize); 5];
    if let Some(s) = &st.scene {
        for (i, n) in s.nodes.iter().enumerate() {
            if hides(st, i) {
                continue;
            }
            if let (Some(LodTag::L(k)), true) = (n.eff_lod, n.has_mesh) {
                if let Some(o) = out.get_mut(k as usize) {
                    o.0 += n.own_tris as usize;
                    o.1 += n.mesh.as_ref().map(|m| m.verts as usize).unwrap_or(0);
                    o.2 += 1;
                }
            }
        }
    }
    out
}

/// `lodDistances` of the project (vehicles.meta prop or the police template).
pub fn distances(st: &State) -> (Vec<f32>, bool) {
    // (values, stored in the project) - the Meta panel's police template when not stored yet
    let cur = crate::meta_panel::current(st);
    let stored = cur.as_ref().is_some_and(|c| c.1);
    let txt = cur.and_then(|(m, _)| m.get("vehicles.meta").cloned());
    match txt.as_deref().and_then(parse_lod_distances) {
        Some(v) => (v, stored),
        None => (DEFAULT_DISTANCES.to_vec(), false),
    }
}

/// Simulated distance: pick the LOD and put the camera at that distance.
pub fn set_distance(st: &mut State, d: Option<f32>) {
    st.lods.distance = d;
    let Some(d) = d else { return };
    let (dists, _) = distances(st);
    match lod_for_distance(&dists, d) {
        Some(l) => st.set_lod(LodFilter::L(l)),
        None => st.set_lod(LodFilter::L(4)),
    }
    apply_distance_camera(st);
    st.lods.dist_pending = true;
}

fn apply_distance_camera(st: &mut State) {
    let Some(d) = st.lods.distance else { return };
    if let Some(s) = &st.scene {
        st.cam.target = (s.min + s.max) * 0.5;
    }
    st.cam.dist = d.max(0.5);
    st.viewport_dirty = true;
}

// =========================================================================== review rendering

/// Split compare: render L0 first and keep it in the renderer's aux texture (called right before
/// the normal render of the reviewed LOD).
pub fn pre_render(st: &mut State) {
    // the simulated distance wins over the frame-all of a fresh load
    if std::mem::take(&mut st.lods.dist_pending) {
        apply_distance_camera(st);
    }
    if st.lods.compare != Compare::Split || st.scene.is_none() || !(st.viewport_dirty || st.draws_dirty) || st.renderer.size().is_none() {
        return;
    }
    let cur = st.lod;
    st.lod = LodFilter::L(0);
    st.draws_dirty = true;
    st.viewport_dirty = true;
    st.render_if_dirty();
    st.renderer.snapshot_output(&st.rs);
    st.lod = cur;
    st.draws_dirty = true;
    st.viewport_dirty = true;
}

/// Wireframe of every visible mesh (selection-edge overlay; no renderer change).
pub fn wire_edges(st: &State, edges: &mut Vec<u32>) {
    if !st.lods.wire {
        return;
    }
    let Some(s) = &st.scene else { return };
    for d in &s.draws {
        if !st.vis.get(d.node).copied().unwrap_or(false) {
            continue;
        }
        let tris = &s.indices[d.first_index as usize..(d.first_index + d.index_count) as usize];
        for t in tris.chunks_exact(3) {
            edges.extend([t[0], t[1], t[1], t[2], t[2], t[0]]);
        }
    }
}

/// Viewport overlays: split compare image + divider, LOD / distance HUD.
pub fn viewport_overlay(st: &mut State, ui: &mut egui::Ui, rect: Rect) {
    let reviewing = st.lods.compare == Compare::Split || st.lods.distance.is_some() || st.lods.hold_prev.is_some();
    if st.lods.compare == Compare::Split {
        if let Some(id) = st.renderer.aux_texture_id() {
            let x = rect.left() + rect.width() * st.lods.split;
            let left = Rect::from_min_max(rect.min, Pos2::new(x, rect.bottom()));
            ui.painter().image(id, left, Rect::from_min_max(Pos2::ZERO, Pos2::new(st.lods.split, 1.0)), Color32::WHITE);
            ui.painter().line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(2.0, crate::theme::FOCUS()));
            // drag handle
            let h = Rect::from_center_size(Pos2::new(x, rect.center().y), Vec2::new(14.0, 44.0));
            let resp = ui.interact(h.expand(4.0), ui.make_persistent_id("lod_split"), Sense::drag());
            ui.painter().rect_filled(h, crate::theme::rad(4), ACCENT());
            if resp.dragged() {
                if let Some(p) = resp.interact_pointer_pos() {
                    st.lods.split = ((p.x - rect.left()) / rect.width()).clamp(0.1, 0.9);
                }
            }
            let lbl = |p: Pos2, t: &str, a: egui::Align2| {
                let g = ui.painter().layout_no_wrap(t.to_string(), FontId::new(crate::theme::pt(12.0), crate::theme::bold()), crate::theme::STRONG());
                let r = a.anchor_size(p, g.size() + Vec2::new(12.0, 6.0));
                ui.painter().rect_filled(r, crate::theme::rad(4), crate::theme::float_bg(225));
                ui.painter().galley(r.min + Vec2::new(6.0, 3.0), g, crate::theme::STRONG());
            };
            lbl(Pos2::new(x - 10.0, rect.top() + 86.0), "L0 (source)", egui::Align2::RIGHT_TOP);
            lbl(Pos2::new(x + 10.0, rect.top() + 86.0), &format!("{} (review)", st.lod.label()), egui::Align2::LEFT_TOP);
        }
    }
    if !reviewing {
        return;
    }
    let counts = level_counts(st);
    let mut t = String::new();
    if st.lods.hold_prev.is_some() {
        t += "Holding: showing L0 (release to return)\n";
    }
    if let Some(d) = st.lods.distance {
        let (dists, from_meta) = distances(st);
        let pick = lod_for_distance(&dists, d);
        t += &format!(
            "Simulated distance {d:.0} m -> {} · lodDistances {}{}",
            pick.map(|l| format!("L{l}")).unwrap_or_else(|| "beyond the last distance (not drawn)".into()),
            dists.iter().take(5).map(|x| format!("{x:.0}")).collect::<Vec<_>>().join(" / "),
            if from_meta { "" } else { " (police template default)" }
        );
        if let Some(l) = pick {
            if counts[l as usize].0 == 0 {
                t += &format!("\n⚠ L{l} has no meshes: the car is invisible at this distance");
            }
        }
    }
    if let LodFilter::L(k) = st.lod {
        let c = counts[k as usize];
        if !t.is_empty() {
            t += "\n";
        }
        t += &format!("L{k}: {} tris · {} verts · {} meshes{}", fmt_n(c.0), fmt_n(c.1), c.2, if st.lods.wire { " · wireframe" } else { "" });
    }
    let g = ui.painter().layout(t, FontId::new(crate::theme::pt(11.5), crate::theme::bold()), crate::theme::STRONG(), 560.0);
    let br = Rect::from_min_size(Pos2::new(rect.right() - g.size().x - 26.0, rect.top() + 86.0), g.size() + Vec2::new(14.0, 8.0));
    ui.painter().rect_filled(br, crate::theme::rad(4), crate::theme::float_bg(225));
    ui.painter().rect_stroke(br, crate::theme::rad(4), Stroke::new(1.0, crate::theme::FOCUS().gamma_multiply(0.6)), egui::StrokeKind::Inside);
    ui.painter().galley(br.min + Vec2::new(7.0, 4.0), g, crate::theme::STRONG());
}

// =========================================================================== widgets

fn head(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).font(FontId::new(crate::theme::pt(10.5), crate::theme::bold())).color(TEXT_FAINT()));
}

/// Bar: `now` (dim), `target` (accent) vs the vanilla median tick.
fn plan_bar(ui: &mut egui::Ui, w: f32, now: usize, target: usize, median: Option<usize>, l0: usize) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 9.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, crate::theme::rad(3), BG_INPUT());
    let scale = (l0.max(now).max(target).max(median.unwrap_or(0)) as f32 * 1.05).max(1.0);
    let x = |v: usize| r.left() + v as f32 / scale * r.width();
    if now > 0 {
        p.rect_filled(Rect::from_min_max(r.min, Pos2::new(x(now), r.bottom())), crate::theme::rad(3), TEXT_FAINT().gamma_multiply(0.7));
    }
    let tr = Rect::from_min_max(Pos2::new(r.left(), r.top() + 2.0), Pos2::new(x(target).max(r.left() + 2.0), r.bottom() - 2.0));
    p.rect_filled(tr, crate::theme::rad(2), ACCENT());
    if let Some(m) = median {
        let mx = x(m);
        p.line_segment([Pos2::new(mx, r.top() - 2.0), Pos2::new(mx, r.bottom() + 2.0)], Stroke::new(1.5, TEXT()));
    }
    resp.on_hover_text(format!("grey = triangles at this level now ({}), blue = target ({}), white tick = vanilla median ({})", fmt_n(now), fmt_n(target), median.map(fmt_n).unwrap_or("-".into())));
}

fn seg(ui: &mut egui::Ui, on: bool, t: &str, enabled: bool) -> egui::Response {
    let col = if on { crate::theme::STRONG() } else if enabled { TEXT() } else { TEXT_FAINT() };
    let g = ui.painter().layout_no_wrap(t.to_string(), FontId::new(crate::theme::pt(11.5), crate::theme::bold()), col);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x.max(14.0) + 14.0, 22.0), Sense::click());
    let fill = if on { crate::theme::ON() } else if resp.hovered() { Color32::from_white_alpha(22) } else { Color32::from_white_alpha(8) };
    ui.painter().rect_filled(r.shrink2(Vec2::new(0.5, 0.0)), crate::theme::rad(3), fill);
    ui.painter().galley(r.center() - g.size() * 0.5, g, col);
    resp
}

// =========================================================================== panel

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    st.lods.wanted = true;
    if doc(st).is_none() {
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Auto-LOD").font(FontId::new(crate::theme::pt(15.0), crate::theme::bold())).color(TEXT()));
            ui.label(RichText::new("Open a .z3d or an Upfit project: L1-L4 are planned from L0 per part and vanilla class targets, generated on a worker and reviewed here before you accept them.").color(TEXT_DIM()));
        });
        return;
    }
    replan(st, false);
    let w = ui.available_width();
    let h = ui.available_height();
    let left_w = (w * 0.31).clamp(290.0, 400.0);
    let right_w = (w - left_w - 10.0).max(300.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.allocate_ui_with_layout(Vec2::new(left_w, h), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(left_w);
            ui.set_max_width(left_w);
            egui::ScrollArea::vertical().id_salt("lod_left").auto_shrink([false, false]).show(ui, |ui| {
                left_column(st, ui);
                crate::ui_script::scroll_pending(ui);
            });
        });
        ui.allocate_ui_with_layout(Vec2::new(right_w, h), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(right_w);
            ui.set_max_width(right_w);
            review_strip(st, ui);
            ui.add_space(4.0);
            level_cards(st, ui);
            ui.add_space(4.0);
            parts_table(st, ui);
        });
    });
}

fn left_column(st: &mut State, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        crate::theme::sub(ui, "Auto-LOD");
        let (t, c) = match &st.lods.phase {
            Phase::Idle => ("IDLE", TEXT_DIM()),
            Phase::Planned => ("PLANNED", ACCENT()),
            Phase::Generating => ("GENERATING", ORANGE()),
            Phase::Review => ("REVIEW", GREEN()),
            Phase::Cancelled => ("CANCELLED", ORANGE()),
            Phase::Failed(_) => ("FAILED", RED()),
        };
        chip(ui, t, c);
    });
    ui.add_space(3.0);
    // ---- generate
    card(ui, |ui| {
        head(ui, "Generate");
        if let Some(j) = &st.lods.job {
            let (done, total, stage) = j.progress.lock().unwrap().clone();
            let f = if total > 0 { done as f32 / total as f32 } else { 0.0 };
            ui.add(egui::ProgressBar::new(f).desired_height(10.0).fill(ACCENT()).corner_radius(crate::theme::rad(4)));
            ui.add(egui::Label::new(RichText::new(format!("{done}/{total} · {stage} · {:.1} s", j.started.elapsed().as_secs_f32())).size(crate::theme::pt(10.5)).color(TEXT_DIM())).truncate());
            let b = ui.add(egui::Button::new(RichText::new("Cancel").color(crate::theme::STRONG())).fill(RED().gamma_multiply(0.5)));
            crate::ui_script::probe("lod_cancel", b.rect);
            if b.clicked() {
                cancel(st);
            }
        } else {
            ui.horizontal_wrapped(|ui| {
                let label = if st.lods.phase == Phase::Review { "Re-generate" } else { "Generate LODs" };
                let b = ui.add_enabled(st.lods.plan.is_some(), egui::Button::new(RichText::new(label).color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
                crate::ui_script::probe("lod_generate", b.rect);
                if b.on_hover_text("decimate on a worker thread; the result is ONE undo step").clicked() {
                    start_generate(st, &ctx);
                }
            });
            if let Some(t) = &st.lods.last_gen {
                ui.label(RichText::new(format!("last run: snapshot {:.0} ms · worker {:.0} ms · apply {:.0} ms + re-flatten {:.0} ms · UI longest frame gap {:.1} ms", t.snapshot_ms, t.worker_ms, t.apply_ms, t.rebuild_ms, t.longest_gap_ms)).size(crate::theme::pt(10.0)).color(TEXT_FAINT()));
            }
            match &st.lods.phase {
                Phase::Cancelled => {
                    ui.label(RichText::new("Cancelled - nothing changed.").size(crate::theme::pt(11.0)).color(ORANGE()));
                }
                Phase::Failed(e) => {
                    ui.add(egui::Label::new(RichText::new(e).size(crate::theme::pt(11.0)).color(RED())).wrap());
                }
                _ => {}
            }
        }
    });
    ui.add_space(4.0);
    // ---- preset
    card(ui, |ui| {
        head(ui, "Preset");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for p in Preset::ALL {
                let on = !st.lods.custom && st.lods.preset == p;
                if seg(ui, on, p.label(), true).on_hover_text(format!("target = vanilla class ratio x {}", p.factor())).clicked() {
                    st.lods.preset = p;
                    st.lods.custom = false;
                }
            }
            if seg(ui, st.lods.custom, "Custom budgets", true).on_hover_text("per-LOD whole-vehicle triangle budgets (or ratios of L0)").clicked() {
                st.lods.custom = !st.lods.custom;
            }
        });
        if st.lods.custom {
            ui.horizontal_wrapped(|ui| {
                for l in 1..=4usize {
                    let l0 = st.lods.plan.as_ref().and_then(|p| p.levels.first()).map(|x| x.l0_triangles).unwrap_or(0);
                    let mut v: u32 = match st.lods.budgets[l] {
                        Some(Budget::Triangles(n)) => n,
                        Some(Budget::Ratio(r)) => (r * l0 as f32) as u32,
                        None => st.lods.plan.as_ref().and_then(|p| p.levels.iter().find(|x| x.level as usize == l)).map(|x| x.target as u32).unwrap_or(0),
                    };
                    ui.label(RichText::new(format!("L{l}")).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                    if ui.add_sized([62.0, 18.0], egui::DragValue::new(&mut v).speed(50.0).range(0..=2_000_000)).changed() {
                        st.lods.budgets[l] = Some(Budget::Triangles(v));
                    }
                }
            });
        }
        let class = st.lods.plan.as_ref().map(|p| p.class.clone()).unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Class").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
            chip(ui, &class.to_uppercase(), ACCENT()).on_hover_text("from vehicles.meta vehicleClass; else emergency when the model has siren bones; else all cars");
            if let Some(cs) = upfit_lod::targets::class_stats(&class) {
                ui.label(RichText::new(format!("{} vanilla cars", cs.n)).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            }
        });
        if let Some(cs) = upfit_lod::targets::class_stats(&class) {
            ui.label(RichText::new(format!("vanilla median tris  L0 {}  L1 {}  L2 {}  L3 {}  L4 {}", fmt_n(cs.median_tris[0]), fmt_n(cs.median_tris[1]), fmt_n(cs.median_tris[2]), fmt_n(cs.median_tris[3]), fmt_n(cs.median_tris[4]))).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM()));
        }
        ui.checkbox(&mut st.lods.overwrite_manual, RichText::new("Replace hand-made LODs").size(crate::theme::pt(11.5))).on_hover_text("off: existing hand-made LODs are kept and only missing levels are generated");
        let r = ui.checkbox(&mut st.lods.l3_no_interior, RichText::new("L3 without the interior").size(crate::theme::pt(11.5)));
        crate::ui_script::probe("lod_l3_no_interior", r.rect);
        r.on_hover_text("On: L3 (seen from 60 m) leaves out what is hidden inside the car, as 71 % of the game's cars do, and needs far fewer triangles. With clear windows the inside of the paint can show at that distance; switch it off if you see that. LODs you already have stay as they are until you generate again.");
        let r = ui.checkbox(&mut st.ws.layout.compound_lods, RichText::new("Make it a compound").size(crate::theme::pt(11.5)));
        crate::ui_script::probe("lod_compound", r.rect);
        st.ws.changed |= r.changed();
        r.on_hover_text("Plain meshes become one part with a slot per level. Off: the levels are separate parts named _L1 to _L4.");
        let hidden_tris: usize = st.lods.unexported_tris.iter().sum();
        if hidden_tris > 0 {
            let before = st.lods.show_unexported;
            ui.checkbox(&mut st.lods.show_unexported, RichText::new(format!("Show variants that are not exported ({} tris)", fmt_n(hidden_tris))).size(crate::theme::pt(11.5))).on_hover_text(
                "The model has nodes outside the exported vehicle (e.g. ZModeler's 'Options' group: alternative bumpers, wheels, badges). \
                 Export and Auto-LOD never use them. While reviewing LODs they are hidden so the viewport and the per-LOD totals show exactly what export writes; \
                 tick this to draw them again (they overlap the real parts).",
            );
            if before != st.lods.show_unexported {
                st.draws_dirty = true;
            }
        }
    });
    ui.add_space(4.0);
    // ---- plan
    card(ui, |ui| {
        ui.horizontal(|ui| {
            head(ui, "Plan (dry run)");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("{:.1} ms", st.lods.plan_ms)).size(crate::theme::pt(10.0)).color(TEXT_FAINT()));
            });
        });
        if let Some(e) = &st.lods.plan_err {
            ui.add(egui::Label::new(RichText::new(e).size(crate::theme::pt(11.0)).color(RED())).wrap());
        }
        let counts = level_counts(st);
        if let Some(p) = st.lods.plan.clone() {
            let w = ui.available_width();
            for l in &p.levels {
                let now = counts.get(l.level as usize).map(|c| c.0).unwrap_or(0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.add_sized([22.0, 16.0], egui::Label::new(RichText::new(format!("L{}", l.level)).font(FontId::new(crate::theme::pt(11.5), crate::theme::bold())).color(TEXT())));
                    ui.add_sized([118.0, 16.0], egui::Label::new(RichText::new(format!("{} → {}", fmt_n(now), fmt_n(l.estimate))).monospace().size(crate::theme::pt(10.5)).color(TEXT())));
                    plan_bar(ui, (w - 22.0 - 118.0 - 58.0 - 18.0).max(40.0), now, l.estimate, l.vanilla_median, l.l0_triangles);
                    let ratio = l.vanilla_median.filter(|m| *m > 0).map(|m| l.estimate as f64 / m as f64);
                    ui.label(RichText::new(ratio.map(|r| format!("{r:.1}× v")).unwrap_or("-".into())).monospace().size(crate::theme::pt(10.0)).color(if ratio.is_some_and(|r| r > 1.5) { ORANGE() } else { TEXT_FAINT() }))
                        .on_hover_text(format!("target {} · vanilla median {} · L0 {} · kept (hand-made / accepted) {}", fmt_n(l.target), l.vanilla_median.map(fmt_n).unwrap_or("-".into()), fmt_n(l.l0_triangles), fmt_n(l.kept)));
                });
            }
            ui.label(RichText::new("now → planned · bar: grey now, blue planned, tick vanilla median").size(crate::theme::pt(10.0)).color(TEXT_FAINT()));
            for wmsg in p.warnings.iter().take(3) {
                ui.add(egui::Label::new(RichText::new(format!("⚠ {wmsg}")).size(crate::theme::pt(10.5)).color(ORANGE())).wrap());
            }
            let writes: usize = p.parts.iter().map(|pp| pp.lods.iter().filter(|x| x.write).count()).sum();
            ui.label(RichText::new(format!("{} parts · {writes} LOD meshes to write", p.parts.len())).size(crate::theme::pt(10.5)).color(TEXT_DIM()));
        }
    });
    ui.add_space(4.0);
}

fn badge_char(ui: &mut egui::Ui, e: Option<&Existing>) {
    let (t, c, tip) = match e {
        None | Some(Existing::None) => ("·", TEXT_FAINT(), "nothing at this level yet".to_string()),
        Some(Existing::Manual { triangles, .. }) => ("H", MANUAL(), format!("hand-made LOD, {} tris (kept unless 'Replace hand-made LODs')", fmt_n(*triangles))),
        Some(Existing::Auto { triangles, stale: true, .. }) => ("!", ORANGE(), format!("auto LOD ({} tris); STALE: its L0 changed since generation", fmt_n(*triangles))),
        Some(Existing::Auto { triangles, accepted: true, .. }) => ("✓", GREEN(), format!("auto LOD, accepted ({} tris)", fmt_n(*triangles))),
        Some(Existing::Auto { triangles, .. }) => ("A", ACCENT(), format!("auto-generated LOD, not reviewed yet ({} tris)", fmt_n(*triangles))),
    };
    let (r, resp) = ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
    ui.painter().rect_filled(r, crate::theme::rad(3), c.gamma_multiply(0.18));
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, t, FontId::new(crate::theme::pt(10.0), crate::theme::bold()), c);
    resp.on_hover_text(tip);
}

fn action_text(a: &LodAction) -> String {
    match a {
        LodAction::Auto { weight } => format!("auto ×{weight:.1}"),
        LodAction::Merge { weight } => format!("merge ×{weight:.1}"),
        LodAction::Ratio { ratio } => format!("ratio {:.0}%", ratio * 100.0),
        LodAction::Sloppy { ratio } => format!("sloppy {:.0}%", ratio * 100.0),
        LodAction::Keep => "keep".into(),
        LodAction::Drop => "drop".into(),
    }
}

fn parts_table(st: &mut State, ui: &mut egui::Ui) {
    let Some(plan) = st.lods.plan.clone() else {
        ui.label(RichText::new("No plan yet.").color(TEXT_DIM()));
        return;
    };
    let rules = st.lods.drag_rules.clone().unwrap_or_else(|| current_rules(st));
    ui.horizontal(|ui| {
        head(ui, "Parts");
        chip(ui, &format!("{}", plan.parts.len()), TEXT_DIM());
        ui.add(egui::TextEdit::singleline(&mut st.lods.filter).hint_text("filter parts / category").desired_width(150.0));
        let n_over = rules.parts.len();
        if n_over > 0 {
            chip(ui, &format!("{n_over} OVERRIDDEN"), ORANGE());
        }
        ui.add(egui::Label::new(RichText::new("click a cell: action / accept / reject · white = override · H hand-made · A auto · ✓ accepted · ! stale").size(crate::theme::pt(10.0)).color(TEXT_FAINT())).truncate());
    });
    let f = st.lods.filter.to_ascii_lowercase();
    let rows: Vec<&upfit_lod::PartPlan> = plan.parts.iter().filter(|p| f.is_empty() || p.name.to_ascii_lowercase().contains(&f) || p.category.label().to_ascii_lowercase().contains(&f)).collect();
    let w = ui.available_width() - 8.0;
    const CAT_W: f32 = 104.0;
    const TRI_W: f32 = 50.0;
    const MENU_W: f32 = 22.0;
    let sp = 4.0;
    let cell_w = ((w - 120.0 - CAT_W - TRI_W - MENU_W - 7.0 * sp) / 4.0).clamp(84.0, 120.0);
    let name_w = (w - CAT_W - TRI_W - MENU_W - 4.0 * cell_w - 7.0 * sp).max(80.0);
    let hdr = |ui: &mut egui::Ui, t: &str, w: f32| {
        ui.allocate_ui_with_layout(Vec2::new(w, 14.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_width(w);
            ui.label(RichText::new(t).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
        });
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = sp;
        hdr(ui, "Part", name_w);
        hdr(ui, "Category", CAT_W);
        hdr(ui, "L0 tris", TRI_W);
        for l in 1..=4 {
            hdr(ui, &format!("L{l}"), cell_w);
        }
    });
    let mut new_rules: Option<(LodRules, String, bool)> = None;
    let mut sel_action: Option<(bool, LodSelection)> = None;
    let mut show: Option<u8> = None;
    egui::ScrollArea::vertical().id_salt("lod_parts").auto_shrink([false, false]).show_rows(ui, 22.0, rows.len(), |ui, range| {
        for p in &rows[range] {
            let over = rules.parts.contains_key(&p.name);
            ui.horizontal(|ui| {
                ui.set_height(20.0);
                ui.spacing_mut().item_spacing.x = sp;
                let r = ui.allocate_ui_with_layout(Vec2::new(name_w, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_width(name_w);
                    ui.add(egui::Label::new(RichText::new(&p.name).size(crate::theme::pt(11.5)).color(if over { crate::theme::STRONG() } else { TEXT() })).truncate().sense(Sense::click()))
                });
                if r.inner.on_hover_text(format!("{}\nbone {} · {} verts\ncategory: {}\nclick: select + frame", p.name, p.bone, fmt_n(p.l0_vertices), p.category_source)).clicked() {
                    st.select(Some(p.l0_node), true);
                    st.frame_sel_pending = true;
                }
                let cat = rules.category_of(&p.name, p.category);
                ui.allocate_ui_with_layout(Vec2::new(CAT_W, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_width(CAT_W);
                    let mut pick = None;
                    egui::ComboBox::from_id_salt(("lod_cat", &p.name)).width(CAT_W - 6.0).selected_text(RichText::new(cat.label()).size(crate::theme::pt(10.5)).color(if cat != p.category { crate::theme::STRONG() } else { TEXT_DIM() })).show_ui(ui, |ui| {
                        for c in PartCategory::ALL {
                            if ui.selectable_label(c == cat, c.label()).clicked() {
                                pick = Some(c);
                            }
                        }
                    });
                    if let Some(c) = pick.filter(|c| *c != cat) {
                        let mut r2 = rules.clone();
                        set_category(&mut r2, &p.name, (c != p.category).then_some(c));
                        new_rules = Some((r2, format!("{}: category {}", p.name, c.label()), true));
                    }
                });
                ui.allocate_ui_with_layout(Vec2::new(TRI_W, 18.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.set_width(TRI_W);
                    ui.label(RichText::new(fmt_n(p.l0_triangles)).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM()));
                });
                for l in 1..=4u8 {
                    let lp = p.lods.iter().find(|x| x.level == l);
                    let eff = rules.rule(&p.name, cat, l).action;
                    let ov = is_overridden(&rules, &p.name, l);
                    let auto = lp.is_some_and(|lp| matches!(lp.existing, Existing::Auto { .. }));
                    ui.allocate_ui_with_layout(Vec2::new(cell_w, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_width(cell_w);
                        ui.spacing_mut().item_spacing.x = 2.0;
                        badge_char(ui, lp.map(|x| &x.existing));
                        let col = if ov { crate::theme::STRONG() } else if eff.is_drop() { TEXT_FAINT() } else { TEXT_DIM() };
                        let tip = lp.map(|lp| format!("L{l}: {} ({}) · target {} · estimate {} · {}", eff.label(), if ov { "override" } else { "category rule" }, fmt_n(lp.target), fmt_n(lp.estimate), lp.reason)).unwrap_or_else(|| format!("L{l}: not planned"));
                        let mb = egui::containers::menu::MenuButton::new(RichText::new(action_text(&eff)).size(crate::theme::pt(10.5)).color(col));
                        let (resp, _) = mb.ui(ui, |ui| {
                            ui.set_min_width(170.0);
                            ui.label(RichText::new(format!("{} · L{l}", p.name)).font(FontId::new(crate::theme::pt(11.0), crate::theme::bold())).color(TEXT()));
                            for k in ACTIONS {
                                if ui.selectable_label(k == action_kind(&eff), k).clicked() && k != action_kind(&eff) {
                                    let mut r2 = rules.clone();
                                    set_override(&mut r2, &p.name, l, Some(action_of(k, &eff)));
                                    new_rules = Some((r2, format!("{} L{l}: {k}", p.name), true));
                                }
                            }
                            match eff {
                                LodAction::Ratio { ratio } | LodAction::Sloppy { ratio } => {
                                    let mut pc = ratio * 100.0;
                                    let r = ui.add(egui::DragValue::new(&mut pc).range(1.0..=100.0).speed(0.5).max_decimals(0).prefix("ratio ").suffix(" %"));
                                    if r.changed() {
                                        let mut r2 = rules.clone();
                                        let a = if matches!(eff, LodAction::Ratio { .. }) { LodAction::Ratio { ratio: pc / 100.0 } } else { LodAction::Sloppy { ratio: pc / 100.0 } };
                                        set_override(&mut r2, &p.name, l, Some(a));
                                        new_rules = Some((r2, format!("{} L{l}: {pc:.0}%", p.name), false));
                                    }
                                    if r.drag_stopped() || r.lost_focus() {
                                        new_rules.get_or_insert((rules.clone(), String::new(), true)).2 = true;
                                    }
                                }
                                LodAction::Auto { weight } | LodAction::Merge { weight } => {
                                    let mut wv = weight;
                                    let r = ui.add(egui::DragValue::new(&mut wv).range(0.1..=4.0).speed(0.02).max_decimals(1).prefix("weight ×"));
                                    if r.changed() {
                                        let mut r2 = rules.clone();
                                        let a = if matches!(eff, LodAction::Auto { .. }) { LodAction::Auto { weight: wv } } else { LodAction::Merge { weight: wv } };
                                        set_override(&mut r2, &p.name, l, Some(a));
                                        new_rules = Some((r2, format!("{} L{l}: weight {wv:.1}", p.name), false));
                                    }
                                    if r.drag_stopped() || r.lost_focus() {
                                        new_rules.get_or_insert((rules.clone(), String::new(), true)).2 = true;
                                    }
                                }
                                _ => {}
                            }
                            if ui.add_enabled(ov, egui::Button::new("Reset to the category rule")).clicked() {
                                let mut r2 = rules.clone();
                                set_override(&mut r2, &p.name, l, None);
                                new_rules = Some((r2, format!("{} L{l}: rule default", p.name), true));
                                ui.close();
                            }
                            ui.separator();
                            if ui.add_enabled(auto, egui::Button::new(format!("Accept this L{l}"))).clicked() {
                                sel_action = Some((true, LodSelection::PartLevel { l0: p.l0_node, level: l }));
                                ui.close();
                            }
                            if ui.add_enabled(auto, egui::Button::new(format!("Reject this L{l} (remove)"))).clicked() {
                                sel_action = Some((false, LodSelection::PartLevel { l0: p.l0_node, level: l }));
                                ui.close();
                            }
                            if ui.button(format!("Show L{l} in the viewport")).clicked() {
                                show = Some(l);
                                ui.close();
                            }
                        });
                        resp.on_hover_text(tip);
                    });
                }
                let has_auto = p.lods.iter().any(|x| matches!(x.existing, Existing::Auto { .. }));
                ui.menu_button(RichText::new("⋯").size(crate::theme::pt(12.0)), |ui| {
                    if ui.add_enabled(has_auto, egui::Button::new("Accept every auto LOD of this part")).clicked() {
                        sel_action = Some((true, LodSelection::Part { l0: p.l0_node }));
                        ui.close();
                    }
                    if ui.add_enabled(has_auto, egui::Button::new("Reject (remove) every auto LOD of this part")).clicked() {
                        sel_action = Some((false, LodSelection::Part { l0: p.l0_node }));
                        ui.close();
                    }
                    if ui.add_enabled(over, egui::Button::new("Reset to default rule")).clicked() {
                        let mut r2 = rules.clone();
                        reset_part(&mut r2, &p.name);
                        new_rules = Some((r2, format!("{}: reset to default rule", p.name), true));
                        ui.close();
                    }
                });
            });
        }
    });
    if let Some(l) = show {
        st.set_lod(LodFilter::L(l));
    }
    if let Some((r, what, commit)) = new_rules {
        if commit {
            st.lods.drag_rules = None;
            let what = if what.is_empty() { "LOD rule".to_string() } else { what };
            commit_rules(st, &r, &what);
        } else {
            st.lods.drag_rules = Some(r);
        }
    }
    if let Some((acc, sel)) = sel_action {
        if acc {
            accept(st, sel);
        } else {
            reject(st, sel);
        }
    }
}

/// Review controls in one wrapped strip above the level cards.
fn review_strip(st: &mut State, ui: &mut egui::Ui) {
    let counts = level_counts(st);
    let stale = stale(st);
    let autos = doc(st).map(upfit_lod::auto_lods).unwrap_or_default();
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            head(ui, "Review");
            let n_auto = autos.len();
            let n_acc = autos.iter().filter(|a| a.info.accepted).count();
            if n_auto > 0 {
                chip(ui, &format!("{n_auto} AUTO · {n_acc} ACCEPTED"), if n_acc == n_auto { GREEN() } else { ACCENT() });
            } else {
                chip(ui, "HAND-MADE ONLY", MANUAL());
            }
            if !stale.is_empty() {
                chip(ui, &format!("STALE: L0 changed since generation ({})", stale.len()), ORANGE()).on_hover_text(stale.iter().take(12).map(|s| format!("{} (L{}) from {}", s.name, s.level, s.source)).collect::<Vec<_>>().join("\n"));
                let b = ui.add_enabled(st.lods.job.is_none(), egui::Button::new(RichText::new("Re-generate").size(crate::theme::pt(11.5)).color(crate::theme::STRONG())).fill(ORANGE().gamma_multiply(0.6)));
                crate::ui_script::probe("lod_regenerate", b.rect);
                if b.clicked() {
                    let ctx = ui.ctx().clone();
                    start_generate(st, &ctx);
                }
            }
            ui.add_space(6.0);
            for l in 0..=4u8 {
                let on = st.lod == LodFilter::L(l);
                let r = seg(ui, on, &format!("L{l}"), counts[l as usize].2 > 0);
                crate::ui_script::probe(&format!("lod_show_{l}"), r.rect);
                if r.on_hover_text(format!("show only L{l}: {} tris in {} meshes", fmt_n(counts[l as usize].0), counts[l as usize].2)).clicked() {
                    st.set_lod(LodFilter::L(l));
                    st.lods.distance = None;
                }
            }
            let hold = ui.add(egui::Button::new(RichText::new("Hold: L0").size(crate::theme::pt(11.5))).sense(Sense::click_and_drag())).on_hover_text("press and hold to see L0 in place of the reviewed LOD");
            crate::ui_script::probe("lod_hold", hold.rect);
            let down = hold.is_pointer_button_down_on();
            if down && st.lods.hold_prev.is_none() {
                st.lods.hold_prev = Some(st.lod);
                st.set_lod(LodFilter::L(0));
            } else if !down && st.lods.hold_prev.is_some() && !st.args.lod_compare.as_deref().is_some_and(|c| c == "hold") {
                if let Some(p) = st.lods.hold_prev.take() {
                    st.set_lod(p);
                }
            }
            let mut split = st.lods.compare == Compare::Split;
            if ui.checkbox(&mut split, RichText::new("Split vs L0").size(crate::theme::pt(11.5))).on_hover_text("left of the divider L0, right the reviewed LOD, same camera (drag the divider)").changed() {
                st.lods.compare = if split { Compare::Split } else { Compare::Off };
                st.viewport_dirty = true;
            }
            if ui.checkbox(&mut st.lods.wire, RichText::new("Wireframe").size(crate::theme::pt(11.5))).on_hover_text("triangle edges of the visible LOD (selection-edge overlay)").changed() {
                st.rebuild_selection_overlay();
            }
        });
        let (dists, from_meta) = distances(st);
        let max_d = dists.iter().take(5).copied().fold(0.0f32, f32::max).max(50.0) * 1.1;
        ui.horizontal_wrapped(|ui| {
            let mut on = st.lods.distance.is_some();
            if ui.checkbox(&mut on, RichText::new("Simulate distance").size(crate::theme::pt(11.5))).changed() {
                set_distance(st, on.then_some(dists.get(1).copied().unwrap_or(30.0)));
                if !on {
                    st.frame_all_pending = true;
                }
            }
            let mut d = st.lods.distance.unwrap_or(10.0);
            let r = ui.add_enabled(st.lods.distance.is_some(), egui::Slider::new(&mut d, 2.0..=max_d).logarithmic(true).suffix(" m").max_decimals(0));
            if r.changed() {
                set_distance(st, Some(d));
            }
            ui.label(RichText::new(format!("lodDistances {}{}", dists.iter().take(5).map(|x| format!("{x:.0}")).collect::<Vec<_>>().join(" / "), if from_meta { " (project vehicles.meta)" } else { " (police template)" })).size(crate::theme::pt(10.0)).color(TEXT_FAINT()));
        });
    });
}

/// L1..L4 stat cards side by side with Accept / Reject.
fn level_cards(st: &mut State, ui: &mut egui::Ui) {
    let counts = level_counts(st);
    let stale = stale(st);
    let autos = doc(st).map(upfit_lod::auto_lods).unwrap_or_default();
    let res = st.lods.result.clone();
    let w = ui.available_width();
    let cw = ((w - 3.0 * 6.0) / 4.0).floor();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for l in 1..=4u8 {
            let c = counts[l as usize];
            let lr = res.as_ref().and_then(|r| r.levels.iter().find(|x| x.level == l));
            let auto_n = autos.iter().filter(|a| a.info.level == l).count();
            let acc_n = autos.iter().filter(|a| a.info.level == l && a.info.accepted).count();
            let stale_n = stale.iter().filter(|s| s.level == l).count();
            ui.allocate_ui_with_layout(Vec2::new(cw, 96.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(cw);
                ui.set_max_width(cw);
                let on = st.lod == LodFilter::L(l);
                egui::Frame::new()
                    .fill(if on { ACCENT().gamma_multiply(0.12) } else { BG_RAISED() })
                    .stroke(Stroke::new(1.0, if on { crate::theme::FOCUS() } else { BORDER() }))
                    .corner_radius(crate::theme::rad(6))
                    .inner_margin(egui::Margin::symmetric(7, 5))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            if seg(ui, on, &format!("L{l}"), c.2 > 0).clicked() {
                                st.set_lod(LodFilter::L(l));
                            }
                            if auto_n > 0 {
                                chip(ui, if acc_n == auto_n { "ACCEPTED" } else { "AUTO" }, if acc_n == auto_n { GREEN() } else { ACCENT() });
                            } else if c.2 > 0 {
                                chip(ui, "HAND-MADE", MANUAL());
                            } else {
                                chip(ui, "MISSING", ORANGE());
                            }
                            if stale_n > 0 {
                                chip(ui, "STALE", ORANGE());
                            }
                        });
                        ui.add(egui::Label::new(RichText::new(format!("{} tris · {} v", fmt_n(c.0), fmt_n(c.1))).monospace().size(crate::theme::pt(10.0)).color(TEXT())).truncate()).on_hover_text(format!("{} triangles, {} vertices, {} meshes at L{l}", fmt_n(c.0), fmt_n(c.1), c.2));
                        match lr {
                            Some(lr) => {
                                ui.add(egui::Label::new(RichText::new(format!("target {} · vanilla {}", fmt_n(lr.target), lr.vanilla_median.map(fmt_n).unwrap_or("-".into()))).size(crate::theme::pt(10.0)).color(TEXT_DIM())).truncate());
                                ui.add(egui::Label::new(RichText::new(format!("err {:.3} · crack {:.3} · drop {}", lr.max_error, lr.crack.max_gap, lr.dropped_parts.len())).size(crate::theme::pt(10.0)).color(TEXT_DIM())).truncate())
                                    .on_hover_text(format!("max geometric error {:.4} m · largest crack gap {:.4} m ({} moved border vertices)\ndropped: {}\n{}", lr.max_error, lr.crack.max_gap, lr.crack.moved, if lr.dropped_parts.is_empty() { "-".into() } else { lr.dropped_parts.join(", ") }, lr.warnings.join("\n")));
                                if let Some(f) = lr.floors.first() {
                                    // what keeps this level above target, in plain words
                                    let all: Vec<String> = lr.floors.iter().map(|f| format!("{}: {} tris for target {} - {}", f.name, fmt_n(f.triangles), fmt_n(f.target), f.why)).collect();
                                    ui.add(egui::Label::new(RichText::new(format!("above target: {} ({})", f.name, fmt_n(f.triangles))).size(crate::theme::pt(10.0)).color(ORANGE())).truncate())
                                        .on_hover_text(format!("Parts that keep L{l} above its target:\n{}", all.join("\n")));
                                } else if !lr.warnings.is_empty() {
                                    ui.add(egui::Label::new(RichText::new(format!("⚠ {}", lr.warnings[0])).size(crate::theme::pt(10.0)).color(ORANGE())).truncate()).on_hover_text(lr.warnings.join("\n"));
                                }
                            }
                            None if auto_n > 0 => {
                                // reopened project: no LodResult, the auto nodes carry their error
                                let err = autos.iter().filter(|a| a.info.level == l).map(|a| a.info.error).fold(0.0f32, f32::max);
                                let lp = st.lods.plan.as_ref().and_then(|p| p.levels.iter().find(|x| x.level == l));
                                ui.add(egui::Label::new(RichText::new(format!("vanilla {} · max err {err:.3}", lp.and_then(|x| x.vanilla_median).map(fmt_n).unwrap_or("-".into()))).size(crate::theme::pt(10.0)).color(TEXT_DIM())).truncate());
                            }
                            None => {
                                let lp = st.lods.plan.as_ref().and_then(|p| p.levels.iter().find(|x| x.level == l));
                                if let Some(lp) = lp {
                                    ui.add(egui::Label::new(RichText::new(format!("plan {} · vanilla {}", fmt_n(lp.estimate), lp.vanilla_median.map(fmt_n).unwrap_or("-".into()))).size(crate::theme::pt(10.0)).color(TEXT_DIM())).truncate());
                                }
                            }
                        }
                        if auto_n > 0 {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 3.0;
                                let a = ui.add_enabled(acc_n < auto_n, egui::Button::new(RichText::new("Accept").size(crate::theme::pt(11.0)).color(crate::theme::STRONG())).fill(GREEN().gamma_multiply(0.45)));
                                crate::ui_script::probe(&format!("lod_accept_{l}"), a.rect);
                                if a.on_hover_text(format!("{acc_n}/{auto_n} accepted")).clicked() {
                                    accept(st, LodSelection::Level(l));
                                }
                                let r = ui.add(egui::Button::new(RichText::new("Reject").size(crate::theme::pt(11.0))).fill(RED().gamma_multiply(0.3)));
                                crate::ui_script::probe(&format!("lod_reject_{l}"), r.rect);
                                if r.on_hover_text("remove these auto LODs (one undo step)").clicked() {
                                    reject(st, LodSelection::Level(l));
                                }
                            });
                        }
                    });
            });
        }
    });
    if !autos.is_empty() {
        ui.horizontal(|ui| {
            let a = ui.add(egui::Button::new(RichText::new("Accept all").size(crate::theme::pt(11.5)).color(crate::theme::STRONG())).fill(GREEN().gamma_multiply(0.5)));
            crate::ui_script::probe("lod_accept_all", a.rect);
            if a.clicked() {
                accept(st, LodSelection::All);
            }
            if ui.add(egui::Button::new(RichText::new("Reject all").size(crate::theme::pt(11.5)))).clicked() {
                reject(st, LodSelection::All);
            }
        });
    }
}

// =========================================================================== CLI

/// `--lod-preset/--lod-budget/--lod-overwrite-manual/--lod-show/--lod-compare/--lod-distance/
/// --lod-wire/--lod-cancel-after` at load; `--lod-plan/--lod-generate` start the work.
pub fn apply_cli(st: &mut State, ctx: &egui::Context) -> Vec<String> {
    let a = st.args.clone();
    let mut out = vec![];
    if let Some(p) = a.lod_preset.as_deref() {
        match parse_preset(p) {
            Some(p) => st.lods.preset = p,
            None => out.push(format!("--lod-preset {p}: expected vanilla|lighter|heavier")),
        }
    }
    if let Some(b) = a.lod_budget.as_deref() {
        match parse_budgets(b) {
            Ok(v) => {
                st.lods.budgets = v;
                st.lods.custom = true;
            }
            Err(e) => out.push(format!("--lod-budget: {e}")),
        }
    }
    st.lods.overwrite_manual |= a.lod_overwrite_manual;
    st.lods.wire |= a.lod_wire;
    st.lods.cancel_after_ms = a.lod_cancel_after;
    if a.lod_plan || a.lod_generate || a.tab.as_deref() == Some("lods") {
        st.lods.wanted = true;
        sync_outside(st);
        replan(st, true);
        if let Some(p) = &st.lods.plan {
            out.push(format!("plan: class {}, {} parts", p.class, p.parts.len()));
        }
    }
    if a.lod_generate {
        start_generate(st, ctx);
    } else {
        st.lods.cli_done = false;
        cli_review(st, &mut out);
    }
    out
}

/// Review flags run once the generation landed (or at load without --lod-generate).
fn cli_followups(st: &mut State) {
    if st.lods.cli_done || st.lods.job.is_some() || !st.args.lod_generate || st.lods.last_gen.is_none() {
        return;
    }
    let mut out = vec![];
    cli_review(st, &mut out);
    st.lods.log.extend(out);
}

fn cli_review(st: &mut State, out: &mut Vec<String>) {
    if st.lods.cli_done {
        return;
    }
    st.lods.cli_done = true;
    let a = st.args.clone();
    if a.lod_generate && a.lod_save {
        st.save_project(None);
        out.push(format!("save: {}", st.status));
    }
    for (flag, acc) in a.lod_accept.iter().map(|s| (s, true)).chain(a.lod_reject.iter().map(|s| (s, false))) {
        let idx = |n: &str| st.lods.plan.as_ref().and_then(|p| p.parts.iter().find(|x| x.name.eq_ignore_ascii_case(n)).map(|x| x.l0_node));
        match parse_selection(flag, idx) {
            Ok(sel) => {
                let ok = if acc { accept(st, sel.clone()) } else { reject(st, sel.clone()) };
                out.push(format!("{} {sel:?}: {} (undo depth {})", if acc { "accept" } else { "reject" }, if ok { "applied" } else { "nothing to change" }, st.history.undo_depth()));
            }
            Err(e) => out.push(format!("--lod-accept/--lod-reject {flag}: {e}")),
        }
    }
    if let Some(l) = a.lod_show {
        // LOD review: show exactly what export writes
        st.lods.wanted = true;
        sync_outside(st);
        st.set_lod(LodFilter::L(l.min(4)));
        out.push(format!("show L{l}"));
    }
    if let Some(c) = a.lod_compare.as_deref() {
        match c {
            "split" | "" | "1" => st.lods.compare = Compare::Split,
            "hold" => {
                st.lods.hold_prev = Some(st.lod);
                st.set_lod(LodFilter::L(0));
            }
            _ => out.push(format!("--lod-compare {c}: expected split|hold")),
        }
    }
    if let Some(d) = a.lod_distance {
        set_distance(st, Some(d));
        let (dists, _) = distances(st);
        out.push(format!("distance {d} m -> {:?} (lodDistances {:?})", lod_for_distance(&dists, d), dists));
    }
    if st.lods.wire {
        st.rebuild_selection_overlay();
    }
    let s = stale(st);
    if !s.is_empty() {
        out.push(format!("stale auto LODs: {}", s.len()));
    }
    if a.tab.as_deref() == Some("lods") {
        st.props_tab_request = Some(Tab::Lods);
    }
}

/// `until:` conditions of `--ui-script` (None = not a LOD condition).
pub fn until(st: &State, cond: &str) -> Option<bool> {
    let (c, v) = cond.split_once('=').unwrap_or((cond, ""));
    Some(match c {
        "lod-done" => st.lods.job.is_none() && st.lods.last_gen.is_some(),
        "lod-running" => st.lods.job.is_some(),
        "lod-phase" => format!("{:?}", st.lods.phase).to_ascii_lowercase().starts_with(&v.to_ascii_lowercase()),
        _ => return None,
    })
}

/// Per level: (auto-LOD tris, other tris) from the document (diagnostics for the report).
pub fn split_counts(st: &State) -> Vec<(usize, usize, Vec<String>)> {
    let mut out = vec![(0usize, 0usize, Vec::<String>::new()); 5];
    if let Some(s) = &st.scene {
        if let Some(d) = s.doc.as_ref() {
            for (i, n) in s.nodes.iter().enumerate() {
                if hides(st, i) {
                    continue;
                }
                if let (Some(LodTag::L(k)), true) = (n.eff_lod, n.has_mesh) {
                    let auto = d.nodes.get(i).is_some_and(|x| x.props.iter().any(|(k, _)| k == upfit_lod::PROP_AUTO));
                    let o = &mut out[k as usize];
                    if auto {
                        o.0 += n.own_tris as usize;
                    } else {
                        o.1 += n.own_tris as usize;
                        if o.2.len() < 8 {
                            o.2.push(format!("{} ({})", n.name, n.own_tris));
                        }
                    }
                }
            }
        }
    }
    out
}

pub fn dump(st: &State) -> String {
    let c = level_counts(st);
    let autos = doc(st).map(upfit_lod::auto_lods).unwrap_or_default();
    format!(
        "lods: phase {:?}; per-level tris {:?}; (auto, other, other names) {:?}; auto {} (accepted {}); stale {}",
        st.lods.phase,
        c.iter().map(|x| x.0).collect::<Vec<_>>(),
        split_counts(st),
        autos.len(),
        autos.iter().filter(|a| a.info.accepted).count(),
        stale(st).len()
    )
}

/// Health tab entry: open the LODs tab (missing-LOD finding button).
pub fn open_tab(st: &mut State) {
    st.lods.wanted = true;
    st.props_tab_request = Some(Tab::Lods);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_machine() {
        use Phase as P;
        let p = next(&P::Idle, &Ev::Planned { auto: false });
        assert_eq!(p, P::Planned);
        let g = next(&p, &Ev::Start);
        assert_eq!(g, P::Generating);
        // nothing but the job's own result leaves Generating
        assert_eq!(next(&g, &Ev::Planned { auto: true }), P::Generating);
        assert_eq!(next(&g, &Ev::AutoChanged { auto: false }), P::Generating);
        assert_eq!(next(&g, &Ev::Cancelled), P::Cancelled);
        assert_eq!(next(&g, &Ev::Failed("x".into())), P::Failed("x".into()));
        let r = next(&g, &Ev::Done);
        assert_eq!(r, P::Review);
        // accept keeps review, rejecting the last auto LOD goes back to planned
        assert_eq!(next(&r, &Ev::AutoChanged { auto: true }), P::Review);
        assert_eq!(next(&r, &Ev::AutoChanged { auto: false }), P::Planned);
        // a replan after undo of the generation: no auto LODs -> planned
        assert_eq!(next(&r, &Ev::Planned { auto: false }), P::Planned);
        // a cancelled run stays visible across replans until something happens
        assert_eq!(next(&P::Cancelled, &Ev::Planned { auto: false }), P::Cancelled);
        assert_eq!(next(&P::Cancelled, &Ev::Start), P::Generating);
        // reopening a project with auto LODs lands in review (stale ones included)
        assert_eq!(next(&P::Idle, &Ev::Planned { auto: true }), P::Review);
        assert_eq!(next(&P::Planned, &Ev::Done), P::Planned, "stray Done ignored");
    }

    #[test]
    fn distance_picks_lod() {
        let meta = r#"<Item><lodDistances content="float_array">
          10.000000
          25.000000
          60.000000
          120.000000
          500.000000
          500.000000
        </lodDistances></Item>"#;
        let d = parse_lod_distances(meta).unwrap();
        assert_eq!(d, vec![10.0, 25.0, 60.0, 120.0, 500.0, 500.0]);
        assert_eq!(lod_for_distance(&d, 5.0), Some(0));
        assert_eq!(lod_for_distance(&d, 10.0), Some(0));
        assert_eq!(lod_for_distance(&d, 10.5), Some(1));
        assert_eq!(lod_for_distance(&d, 80.0), Some(3));
        assert_eq!(lod_for_distance(&d, 300.0), Some(4));
        assert_eq!(lod_for_distance(&d, 600.0), None);
        assert!(parse_lod_distances("<x/>").is_none());
        assert_eq!(lod_for_distance(&DEFAULT_DISTANCES, 80.0), Some(3));
    }

    #[test]
    fn parts_table_overrides() {
        let mut r = LodRules::default();
        // the default rules are data-derived: only check they are not our override
        let base = r.rule("door_dside_f_L0", PartCategory::Panel, 4).action;
        assert_ne!(base, LodAction::Ratio { ratio: 0.1 });
        assert!(set_override(&mut r, "door_dside_f_L0", 4, Some(LodAction::Ratio { ratio: 0.1 })));
        assert!(is_overridden(&r, "door_dside_f_L0", 4));
        assert_eq!(r.rule("door_dside_f_L0", PartCategory::Panel, 4).action, LodAction::Ratio { ratio: 0.1 });
        assert!(!set_override(&mut r, "door_dside_f_L0", 4, Some(LodAction::Ratio { ratio: 0.1 })), "same value: no change");
        assert!(set_category(&mut r, "door_dside_f_L0", Some(PartCategory::SmallDetail)));
        assert_eq!(r.category_of("door_dside_f_L0", PartCategory::Panel), PartCategory::SmallDetail);
        assert!(set_override(&mut r, "door_dside_f_L0", 4, None));
        assert!(r.parts.contains_key("door_dside_f_L0"), "category override keeps the entry");
        assert!(reset_part(&mut r, "door_dside_f_L0"));
        assert!(r.parts.is_empty());
        assert!(!reset_part(&mut r, "door_dside_f_L0"));
        // clearing the only override removes the entry
        set_override(&mut r, "x", 2, Some(LodAction::Keep));
        set_override(&mut r, "x", 2, None);
        assert!(r.parts.is_empty());
        // kind switch keeps the parameter
        assert_eq!(action_of("merge", &LodAction::Auto { weight: 1.5 }), LodAction::Merge { weight: 1.5 });
        assert_eq!(action_of("sloppy", &LodAction::Ratio { ratio: 0.6 }), LodAction::Sloppy { ratio: 0.25 });
        assert_eq!(action_of("drop", &LodAction::Keep), LodAction::Drop);
        assert_eq!(action_kind(&LodAction::Sloppy { ratio: 0.1 }), "sloppy");
    }

    #[test]
    fn cli_parsing() {
        let b = parse_budgets("1=30000, L2=0.2;3=5%").unwrap();
        assert_eq!(b[1], Some(Budget::Triangles(30000)));
        assert_eq!(b[2], Some(Budget::Ratio(0.2)));
        assert!(matches!(b[3], Some(Budget::Ratio(r)) if (r - 0.05).abs() < 1e-6));
        assert_eq!(b[4], None);
        assert!(parse_budgets("5=1").is_err());
        assert!(parse_budgets("1:2").is_err());
        assert_eq!(parse_preset("Vanilla"), Some(Preset::VanillaLike));
        assert_eq!(parse_preset("heavier"), Some(Preset::Heavier));
        assert_eq!(parse_preset("x"), None);
        let idx = |n: &str| (n == "bodyshell_L0").then_some(7);
        assert_eq!(parse_selection("all", idx).unwrap(), LodSelection::All);
        assert_eq!(parse_selection("L2", idx).unwrap(), LodSelection::Level(2));
        assert_eq!(parse_selection("part=bodyshell_L0", idx).unwrap(), LodSelection::Part { l0: 7 });
        assert_eq!(parse_selection("part=bodyshell_L0,level=3", idx).unwrap(), LodSelection::PartLevel { l0: 7, level: 3 });
        assert!(parse_selection("part=nope", idx).is_err());
        assert!(parse_selection("level=2", idx).is_err());
    }
}
