//! Batch export dialog: rebuild many projects in one go on a worker thread.
//!
//! * **Where**: File ▸ Batch export… and the Export tab's "Batch export…" button. A non-modal
//!   window (the app stays usable while the batch runs; the window can be moved / closed and
//!   reopened, the run continues).
//! * **Inputs**: Add files… (`.z3d`), Add folder… (`.upfit` projects / `.z3d` found recursively by
//!   the core's `collect_inputs`), "Recent projects" (File ▸ Recent entries that are projects or
//!   `.z3d`), or drag files / folders onto the window.
//! * **Options**: output folder, combined FiveM pack (+ name), skip unchanged (the core's stamp)
//!   / force, parallel builds. LML + FiveM layouts are always both built by the core (shown as
//!   fixed chips).
//! * **Run**: `upfit_export::batch::run_batch` on a thread named `upfit-batch`; its progress
//!   callback forwards [`Event`]s over a channel and wakes the UI. Cancel sets the core's
//!   `cancel` flag: items not started yet end as cancelled, a running build finishes ("cancel
//!   between projects"). No game launch from here.
//! * **Responsiveness**: while a batch runs every UI frame timestamp is kept; the longest gap
//!   between two frames is shown in the footer and logged (`batch: ui longest frame gap`).
//!
//! The queue ([`Queue`]) is a pure state machine (unit-tested); the window only renders it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, Color32, CornerRadius, FontId, RichText, Sense, Stroke, Vec2};
use upfit_export::batch::{self as ub, BatchInput, BatchInputKind, BatchItemResult, BatchOptions, BatchProgress, BatchReport, BatchStatus};

use crate::app::State;
use crate::theme::{ACCENT, BG_INPUT, BG_RAISED, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};

#[allow(non_snake_case)]

fn GREEN() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x6A))

}
#[allow(non_snake_case)]
fn RED() -> Color32 {
    crate::theme::error_or(Color32::from_rgb(0xE5, 0x4B, 0x4B))
}

// ------------------------------------------------------------------------------ queue (pure)

/// Status chip of one project in the list.
#[derive(Clone, Debug, PartialEq)]
pub enum JobStatus {
    Queued,
    Running,
    Ok,
    /// Built with N warnings.
    Warnings(usize),
    Failed(String),
    /// Unchanged since the last build (core stamp) - reason text.
    Skipped(String),
    /// Not started because the batch was cancelled.
    Cancelled,
    /// A .yft with an author lock (or an unrecognised lock record): never built.
    Refused(String),
}

impl JobStatus {
    pub fn label(&self) -> String {
        match self {
            JobStatus::Queued => "QUEUED".into(),
            JobStatus::Running => "RUNNING".into(),
            JobStatus::Ok => "OK".into(),
            JobStatus::Warnings(n) => format!("{n} WARNING{}", if *n == 1 { "" } else { "S" }),
            JobStatus::Failed(_) => "FAILED".into(),
            JobStatus::Skipped(_) => "UNCHANGED".into(),
            JobStatus::Cancelled => "CANCELLED".into(),
            JobStatus::Refused(_) => "REFUSED".into(),
        }
    }
    pub fn color(&self) -> Color32 {
        match self {
            JobStatus::Queued => TEXT_FAINT(),
            JobStatus::Running => ACCENT(),
            JobStatus::Ok => GREEN(),
            JobStatus::Warnings(_) => ORANGE(),
            JobStatus::Failed(_) | JobStatus::Refused(_) => RED(),
            JobStatus::Skipped(_) | JobStatus::Cancelled => TEXT_DIM(),
        }
    }
    pub fn finished(&self) -> bool {
        !matches!(self, JobStatus::Queued | JobStatus::Running)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub input: BatchInput,
    /// Display name (model name once the core reports it, else the file / folder stem).
    pub name: String,
    pub status: JobStatus,
    pub ms: u64,
    pub bytes: u64,
    /// Warnings / failure details (first lines shown under the row).
    pub notes: Vec<String>,
    pub out_dir: Option<PathBuf>,
    /// Every .yft built carries an author lock (read back from the files).
    pub locked: bool,
}

impl Job {
    pub fn new(input: BatchInput) -> Job {
        let name = input.name.clone().unwrap_or_else(|| stem(&input.path));
        Job { input, name, status: JobStatus::Queued, ms: 0, bytes: 0, notes: vec![], out_dir: None, locked: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Phase {
    /// Editing the list / options.
    #[default]
    Idle,
    Running,
    /// Cancel requested; the running build(s) finish, nothing new starts.
    Cancelling,
    Done,
}

/// Progress event as the queue understands it (mapped from the core's [`BatchProgress`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Started(usize),
    Finished { index: usize, name: String, status: JobStatus, ms: u64, bytes: u64, notes: Vec<String>, out_dir: Option<PathBuf> },
    Pack(String),
    /// Author lock read back from the files built for input `index`.
    Locks { index: usize, locked: bool },
    Done,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub total: usize,
    pub queued: usize,
    pub running: usize,
    pub ok: usize,
    pub warnings: usize,
    pub failed: usize,
    pub skipped: usize,
    pub cancelled: usize,
    pub refused: usize,
}

/// The project list + run phase. Pure: the worker feeds [`Event`]s, the window renders.
#[derive(Clone, Debug, Default)]
pub struct Queue {
    pub jobs: Vec<Job>,
    pub phase: Phase,
    pub pack: Option<String>,
    /// Job index of each input of the run (refused jobs are listed, never run).
    run: Vec<usize>,
}

impl Queue {
    /// List a locked file as refused (deduped); the other jobs are not affected.
    pub fn add_refused(&mut self, path: PathBuf, why: String) {
        if matches!(self.phase, Phase::Running | Phase::Cancelling) || self.jobs.iter().any(|j| same_path(&j.input.path, &path)) {
            return;
        }
        if self.phase == Phase::Done {
            self.reset();
        }
        let mut j = Job::new(BatchInput { path, kind: BatchInputKind::Z3d, name: None });
        j.status = JobStatus::Refused(why);
        self.jobs.push(j);
    }
    /// Job of the run's input `i` (the core counts only the inputs it was given).
    pub fn job_of(&self, i: usize) -> usize {
        self.run.get(i).copied().unwrap_or(usize::MAX)
    }
    /// Add inputs (deduped by path). Only while idle / done (a finished run is reset first).
    /// Returns how many were new.
    pub fn add(&mut self, inputs: Vec<BatchInput>) -> usize {
        if matches!(self.phase, Phase::Running | Phase::Cancelling) {
            return 0;
        }
        if self.phase == Phase::Done {
            self.reset();
        }
        let mut n = 0;
        for i in inputs {
            if !self.jobs.iter().any(|j| same_path(&j.input.path, &i.path)) {
                self.jobs.push(Job::new(i));
                n += 1;
            }
        }
        n
    }
    pub fn remove(&mut self, i: usize) {
        if !matches!(self.phase, Phase::Running | Phase::Cancelling) && i < self.jobs.len() {
            self.jobs.remove(i);
        }
    }
    pub fn clear(&mut self) {
        if !matches!(self.phase, Phase::Running | Phase::Cancelling) {
            self.jobs.clear();
            self.phase = Phase::Idle;
        }
    }
    /// Back to Idle with every job queued again (after a run).
    pub fn reset(&mut self) {
        for j in self.jobs.iter_mut().filter(|j| !matches!(j.status, JobStatus::Refused(_))) {
            j.status = JobStatus::Queued;
            j.ms = 0;
            j.bytes = 0;
            j.notes.clear();
            j.locked = false;
        }
        self.phase = Phase::Idle;
        self.pack = None;
    }
    pub fn can_start(&self) -> bool {
        matches!(self.phase, Phase::Idle | Phase::Done) && self.jobs.iter().any(|j| !matches!(j.status, JobStatus::Refused(_)))
    }
    /// Start a run: every job queued. Returns the inputs in queue order (the core's indices).
    pub fn start(&mut self) -> Option<Vec<BatchInput>> {
        if !self.can_start() {
            return None;
        }
        self.reset();
        self.phase = Phase::Running;
        self.run = (0..self.jobs.len()).filter(|&i| !matches!(self.jobs[i].status, JobStatus::Refused(_))).collect();
        Some(self.run.iter().map(|&i| self.jobs[i].input.clone()).collect())
    }
    pub fn cancel(&mut self) -> bool {
        if self.phase == Phase::Running {
            self.phase = Phase::Cancelling;
            true
        } else {
            false
        }
    }
    pub fn on_event(&mut self, e: Event) {
        match e {
            Event::Started(i) => {
                let i = self.job_of(i);
                if let Some(j) = self.jobs.get_mut(i) {
                    if !j.status.finished() {
                        j.status = JobStatus::Running;
                    }
                }
            }
            Event::Finished { index, name, status, ms, bytes, notes, out_dir } => {
                let index = self.job_of(index);
                if let Some(j) = self.jobs.get_mut(index) {
                    if !name.is_empty() {
                        j.name = name;
                    }
                    j.status = status;
                    j.ms = ms;
                    j.bytes = bytes;
                    j.notes = notes;
                    j.out_dir = out_dir;
                }
            }
            Event::Pack(n) => self.pack = Some(n),
            Event::Locks { index, locked } => {
                let index = self.job_of(index);
                if let Some(j) = self.jobs.get_mut(index) {
                    j.locked = locked;
                }
            }
            Event::Done => {
                let cancelled = self.phase == Phase::Cancelling;
                for j in &mut self.jobs {
                    if !j.status.finished() {
                        // never started (cancel) or the worker died before reporting it
                        j.status = if cancelled { JobStatus::Cancelled } else { JobStatus::Failed("no result from the batch worker".into()) };
                    }
                }
                self.phase = Phase::Done;
            }
        }
    }
    pub fn totals(&self) -> Totals {
        let mut t = Totals { total: self.jobs.len(), ..Default::default() };
        for j in &self.jobs {
            match j.status {
                JobStatus::Queued => t.queued += 1,
                JobStatus::Running => t.running += 1,
                JobStatus::Ok => t.ok += 1,
                JobStatus::Warnings(_) => t.warnings += 1,
                JobStatus::Failed(_) => t.failed += 1,
                JobStatus::Skipped(_) => t.skipped += 1,
                JobStatus::Cancelled => t.cancelled += 1,
                JobStatus::Refused(_) => t.refused += 1,
            }
        }
        t
    }
    /// Fraction of finished jobs (progress bar).
    pub fn progress(&self) -> f32 {
        let t = self.totals();
        let n = t.total - t.refused;
        if n == 0 {
            0.0
        } else {
            (n - t.queued - t.running) as f32 / n as f32
        }
    }
    /// Plain-text summary ("Copy summary").
    pub fn summary(&self, out_root: &str, secs: Option<f64>) -> String {
        let t = self.totals();
        let mut s = format!(
            "Upfit batch export -> {out_root}\n{} project(s): {} ok, {} with warnings, {} failed, {} unchanged, {} cancelled{}{}\n",
            t.total,
            t.ok,
            t.warnings,
            t.failed,
            t.skipped,
            t.cancelled,
            if t.refused > 0 { format!(", {} refused (author lock)", t.refused) } else { String::new() },
            secs.map(|x| format!(" in {x:.1} s")).unwrap_or_default()
        );
        for j in &self.jobs {
            let detail = match &j.status {
                JobStatus::Failed(r) | JobStatus::Refused(r) => format!(" - {r}"),
                JobStatus::Skipped(r) => format!(" - {r}"),
                _ if j.bytes > 0 => format!(" - {:.1} MB, {:.1} s", j.bytes as f64 / 1e6, j.ms as f64 / 1000.0),
                _ => String::new(),
            };
            s.push_str(&format!("  [{}] {} ({}){detail}\n", j.status.label(), j.name, j.input.path.display()));
            for n in j.notes.iter().take(3) {
                s.push_str(&format!("      {n}\n"));
            }
        }
        if let Some(p) = &self.pack {
            s.push_str(&format!("combined FiveM pack: {p}\n"));
        }
        s
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_ascii_lowercase();
    n(a) == n(b)
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// Core progress -> queue event.
pub fn map_progress(p: &BatchProgress) -> Event {
    match p {
        BatchProgress::Started { index, .. } => Event::Started(*index),
        BatchProgress::Finished { index, result, .. } => map_result(*index, result),
        BatchProgress::Pack { name } => Event::Pack(name.clone()),
        BatchProgress::Done { .. } => Event::Done,
    }
}

pub fn map_result(index: usize, r: &BatchItemResult) -> Event {
    let reason = r.reason.clone().unwrap_or_default();
    let status = match r.status {
        BatchStatus::Ok => JobStatus::Ok,
        BatchStatus::Warnings => JobStatus::Warnings(r.warnings.len().max(r.preflight[1]).max(1)),
        BatchStatus::Failed => JobStatus::Failed(if reason.is_empty() { format!("{} validator error(s)", r.validator_errors) } else { reason.clone() }),
        BatchStatus::Skipped if reason.to_ascii_lowercase().contains("cancel") => JobStatus::Cancelled,
        BatchStatus::Skipped => JobStatus::Skipped(if reason.is_empty() { "unchanged since the last build".into() } else { reason.clone() }),
    };
    Event::Finished {
        index,
        name: r.name.clone(),
        status,
        ms: r.duration_ms,
        bytes: r.total_bytes,
        notes: r.warnings.clone(),
        out_dir: (!r.out_dir.as_os_str().is_empty()).then(|| r.out_dir.clone()),
    }
}

/// One input from a dropped / picked path (projects and `.z3d`; folders via the core scan).
pub fn inputs_from(paths: &[PathBuf]) -> Result<Vec<BatchInput>, String> {
    ub::collect_inputs(paths)
}

// ------------------------------------------------------------------------------ app state

pub struct BatchUi {
    pub open: bool,
    pub q: Queue,
    pub out_dir: String,
    pub fivem_pack: bool,
    pub pack_name: String,
    pub skip_unchanged: bool,
    pub parallel: bool,
    /// Lock every exported model of the run.
    pub lock: bool,
    pub error: Option<String>,
    rx: Option<Receiver<Event>>,
    report_rx: Option<Receiver<BatchReport>>,
    pub report: Option<BatchReport>,
    cancel: Option<Arc<AtomicBool>>,
    started: Option<Instant>,
    pub secs: Option<f64>,
    frames: Vec<Instant>,
    /// Longest gap between two UI frames during the last run (ms) + frame count.
    pub longest_gap_ms: Option<(f64, usize)>,
    pub log: Vec<String>,
    /// CLI: cancel once this many jobs finished (`--batch-cancel-after`).
    pub cancel_after: Option<usize>,
    /// CLI run requested once the window is up.
    pub run_pending: bool,
    /// what add-ons will write into the pack
    pub fleet: crate::fleet::FleetUi,
    /// looking for scripts that would be left out, before the run
    checking: Option<Receiver<Vec<upfit_export::contrib::ScriptUse>>>,
    /// Scripts the user left out of this run.
    pub scripts_note: Option<String>,
}

impl Default for BatchUi {
    fn default() -> Self {
        BatchUi {
            open: false,
            q: Queue::default(),
            out_dir: String::new(),
            fivem_pack: false,
            pack_name: "upfit-fleet".into(),
            skip_unchanged: true,
            parallel: false,
            lock: false,
            error: None,
            rx: None,
            report_rx: None,
            report: None,
            cancel: None,
            started: None,
            secs: None,
            frames: vec![],
            longest_gap_ms: None,
            log: vec![],
            cancel_after: None,
            run_pending: false,
            fleet: Default::default(),
            checking: None,
            scripts_note: None,
        }
    }
}

impl BatchUi {
    pub fn busy(&self) -> bool {
        matches!(self.q.phase, Phase::Running | Phase::Cancelling) || self.run_pending || self.checking.is_some()
    }
}

fn default_out() -> String {
    crate::export_panel::default_out().join("batch").display().to_string().replace('\\', "/")
}

pub fn open(st: &mut State) {
    let b = &mut st.batch;
    b.open = true;
    if b.out_dir.is_empty() {
        b.out_dir = default_out();
    }
    // the open project is the obvious first entry
    if b.q.jobs.is_empty() {
        if let Some(p) = st.project_dir.clone().or_else(|| st.scene.as_ref().filter(|s| s.path.extension().is_some_and(|e| e == "z3d")).map(|s| s.path.clone())) {
            add_paths(st, vec![p]);
        }
    }
}

pub fn add_paths(st: &mut State, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    // a .yft is no batch input; a locked one is listed as refused with the reason
    let (yft, paths): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| p.is_file() && crate::lock_api::is_yft(p));
    let mut not_input = None;
    if !yft.is_empty() {
        crate::lock_api::sync_addon_checks(st.args.addon_root.as_deref());
    }
    for p in yft {
        let l = crate::lock_api::check(&p);
        match l.message() {
            Some(why) => {
                st.batch.log.push(format!("refused {}: {why}", p.display()));
                st.batch.q.add_refused(p, why);
            }
            None => {
                let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                not_input = Some(match l {
                    crate::lock_api::LockState::Invalid => format!("{n} is not a valid .yft file and was not added"),
                    _ => format!("{n} is not a batch input: open it in Upfit and save it as a project first"),
                })
            }
        }
    }
    if paths.is_empty() {
        st.batch.error = not_input;
        return;
    }
    match inputs_from(&paths) {
        Ok(v) if v.is_empty() => st.batch.error = Some("no .upfit projects or .z3d files found there".into()),
        Ok(v) => {
            // a project with its own "Lock model" on is locked by the core either way;
            // "Lock models" stays the user's choice and means "lock all"
            let n = st.batch.q.add(v);
            st.batch.error = not_input;
            st.batch.log.push(format!("added {n} input(s) from {} path(s)", paths.len()));
        }
        Err(e) => st.batch.error = Some(e),
    }
}

fn recent_inputs(st: &State) -> Vec<PathBuf> {
    st.recent.iter().filter(|p| p.join("scene.json").is_file() || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("z3d"))).cloned().collect()
}

/// The add-ons folder in use, without creating it.
fn addon_root(st: &State) -> PathBuf {
    st.addons.root.clone().or_else(|| st.args.addon_root.clone()).unwrap_or_else(upfit_export::game::addons_dir)
}

/// Start = first ask about scripts that would be left out, then run.
pub fn start(st: &mut State, ctx: &egui::Context) {
    if st.batch.checking.is_some() || st.scripts.ask.is_some() || !st.batch.q.can_start() {
        return;
    }
    let inputs: Vec<BatchInput> = st.batch.q.jobs.iter().filter(|j| !matches!(j.status, JobStatus::Refused(_))).map(|j| j.input.clone()).collect();
    let mut opts = BatchOptions::new(PathBuf::from(st.batch.out_dir.trim()));
    opts.fivem_pack = pack_of(&st.batch);
    st.batch.scripts_note = None;
    st.scripts.note = None;
    if st.batch.out_dir.trim().is_empty() {
        return start_answered(st, ctx);
    }
    match crate::fleet::hook(&addon_root(st), &inputs) {
        Ok(Some(h)) => opts.addons = Some(h),
        // no add-on writes files; a folder that does not open is reported by the run
        _ => return start_answered(st, ctx),
    }
    let (tx, rx) = mpsc::channel();
    let ctx2 = ctx.clone();
    let run = std::thread::Builder::new().name("upfit-batch-scripts".into()).spawn(move || {
        let _ = tx.send(ub::scripts_left_out(&inputs, &opts));
        ctx2.request_repaint();
    });
    match run {
        Ok(_) => st.batch.checking = Some(rx),
        Err(e) => st.batch.error = Some(format!("the check for scripts did not start: {e}")),
    }
}

fn pack_of(b: &BatchUi) -> Option<String> {
    (b.fivem_pack && !b.pack_name.trim().is_empty()).then(|| b.pack_name.trim().to_string())
}

/// The run itself, after the question about scripts.
pub fn start_answered(st: &mut State, ctx: &egui::Context) {
    st.batch.scripts_note = st.scripts.note.take();
    let root = addon_root(st);
    let b = &mut st.batch;
    if b.out_dir.trim().is_empty() {
        b.error = Some("choose an output folder".into());
        return;
    }
    let Some(inputs) = b.q.start() else { return };
    let mut opts = BatchOptions::new(PathBuf::from(b.out_dir.trim()));
    opts.force = !b.skip_unchanged;
    opts.threads = if b.parallel { 0 } else { 1 };
    crate::lock_api::lock_batch(&mut opts, b.lock);
    opts.fivem_pack = pack_of(b);
    let cancel = Arc::new(AtomicBool::new(false));
    opts.cancel = Some(cancel.clone());
    // every package gets its add-on files, the pack one combined set
    match crate::fleet::hook(&root, &inputs) {
        Ok(h) => opts.addons = h,
        Err(e) => b.log.push(format!("without add-on files: {e}")),
    }
    let (tx, rx) = mpsc::channel::<Event>();
    let (rtx, rrx) = mpsc::channel::<BatchReport>();
    let ctx2 = ctx.clone();
    let n = inputs.len();
    std::thread::Builder::new()
        .name("upfit-batch".into())
        .spawn(move || {
            let tx2 = std::sync::Mutex::new(tx.clone());
            let c3 = ctx2.clone();
            let cb = move |p: &BatchProgress| {
                let _ = tx2.lock().unwrap().send(map_progress(p));
                // the row's LOCKED chip comes from the built files (worker thread)
                if let BatchProgress::Finished { index, result, .. } = p {
                    let l = if result.name.is_empty() { vec![] } else { crate::lock_api::check_dir(&result.out_dir.join("lml").join(&result.name).join("stream")) };
                    let locked = !l.is_empty() && l.iter().all(|(_, s)| s.refused());
                    let _ = tx2.lock().unwrap().send(Event::Locks { index: *index, locked });
                }
                c3.request_repaint();
            };
            let rep = ub::run_batch(&inputs, &opts, &cb);
            // the core sends Done itself; make sure the queue closes even if it did not
            let _ = tx.send(Event::Done);
            let _ = rtx.send(rep);
            ctx2.request_repaint();
        })
        .expect("spawn batch thread");
    b.rx = Some(rx);
    b.report_rx = Some(rrx);
    b.report = None;
    b.cancel = Some(cancel);
    b.started = Some(Instant::now());
    b.secs = None;
    b.frames.clear();
    b.longest_gap_ms = None;
    b.error = None;
    b.log.push(format!("start: {n} input(s) -> {} (force {}, threads {}, pack {:?})", b.out_dir, !b.skip_unchanged, if b.parallel { "auto" } else { "1" }, b.fivem_pack.then(|| b.pack_name.clone())));
}

pub fn cancel(st: &mut State) {
    if st.batch.q.cancel() {
        if let Some(c) = &st.batch.cancel {
            c.store(true, Ordering::SeqCst);
        }
        st.batch.log.push("cancel requested (running build finishes, nothing new starts)".into());
    }
}

/// Per frame (from `UpfitApp::ui`): drain progress, measure frame gaps, run CLI requests.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    // CLI run: after the --open file has loaded (so the frame-gap measurement sees the batch, not the load)
    if st.batch.run_pending && st.batch.open && (st.args.open.is_none() || st.scene.is_some()) {
        st.batch.run_pending = false;
        start(st, ctx);
    }
    match st.batch.checking.as_ref().map(|r| r.try_recv()) {
        Some(Ok(left)) => {
            st.batch.checking = None;
            if crate::scripts_ui::ask(st, crate::scripts_ui::Then::Batch, left) {
                st.batch.log.push("waits for your answer about scripts".into());
            } else {
                start_answered(st, ctx);
            }
        }
        Some(Err(mpsc::TryRecvError::Disconnected)) => {
            st.batch.checking = None;
            st.batch.error = Some("The check for scripts failed. Nothing was written.".into());
        }
        _ => {}
    }
    let b = &mut st.batch;
    if matches!(b.q.phase, Phase::Running | Phase::Cancelling) {
        b.frames.push(Instant::now());
        // keep frames coming so the gap measurement sees real UI cadence
        ctx.request_repaint();
    }
    let mut events = vec![];
    if let Some(rx) = &b.rx {
        while let Ok(e) = rx.try_recv() {
            events.push(e);
        }
    }
    let mut done = false;
    for e in events {
        if let Event::Finished { index, status, .. } = &e {
            let name = b.q.jobs.get(b.q.job_of(*index)).map(|j| j.name.clone()).unwrap_or_default();
            b.log.push(format!("finished #{index} {name}: {}", status.label()));
        }
        done |= e == Event::Done;
        b.q.on_event(e);
        if let Some(n) = b.cancel_after {
            let fin = b.q.jobs.iter().filter(|j| j.status.finished()).count();
            if fin >= n && b.q.phase == Phase::Running {
                b.q.cancel();
                if let Some(c) = &b.cancel {
                    c.store(true, Ordering::SeqCst);
                }
                b.log.push(format!("cancel requested after {fin} finished (--batch-cancel-after)"));
            }
        }
    }
    if let Some(rrx) = &b.report_rx {
        if let Ok(r) = rrx.try_recv() {
            b.report = Some(r);
            b.report_rx = None;
        }
    }
    if done && b.rx.is_some() {
        b.rx = None;
        b.secs = b.started.map(|t| t.elapsed().as_secs_f64());
        let f = std::mem::take(&mut b.frames);
        let mut gaps: Vec<f64> = f.windows(2).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).collect();
        gaps.sort_by(|a, b| b.partial_cmp(a).unwrap());
        let gap = gaps.first().copied().unwrap_or(0.0);
        let p50 = if gaps.is_empty() { 0.0 } else { gaps[gaps.len() / 2] };
        b.log.push(format!("ui frame gaps while running: top {:?} ms, median {p50:.1} ms", gaps.iter().take(5).map(|g| (g * 10.0).round() / 10.0).collect::<Vec<_>>()));
        b.longest_gap_ms = Some((gap, f.len()));
        let t = b.q.totals();
        b.log.push(format!(
            "done in {:.1} s: {} ok, {} warnings, {} failed, {} unchanged, {} cancelled; ui longest frame gap {gap:.1} ms over {} frames",
            b.secs.unwrap_or(0.0),
            t.ok,
            t.warnings,
            t.failed,
            t.skipped,
            t.cancelled,
            f.len()
        ));
        st.status = format!("Batch export finished: {} ok · {} warnings · {} failed", t.ok, t.warnings, t.failed);
    }
}

// ------------------------------------------------------------------------------ window

fn chip(ui: &mut egui::Ui, t: &str, c: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(t.to_string(), FontId::new(10.0, crate::theme::bold()), c);
    let (r, resp) = ui.allocate_exact_size(g.size() + Vec2::new(10.0, 3.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(3), c.gamma_multiply(0.16));
    ui.painter().galley(r.min + Vec2::new(5.0, 1.5), g, c);
    resp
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

fn section(ui: &mut egui::Ui, t: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(t).font(FontId::new(10.5, crate::theme::bold())).color(TEXT_FAINT()));
    ui.add_space(2.0);
}

/// The dialog window (call every frame after the dock).
pub fn window(st: &mut State, ctx: &egui::Context) {
    if !st.batch.open {
        return;
    }
    // drag files / folders onto the window (anywhere in the app while it is open)
    let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
    if !dropped.is_empty() && !st.batch.busy() {
        add_paths(st, dropped);
    }
    let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
    let mut open = st.batch.open;
    let screen = ctx.content_rect();
    let size = Vec2::new(760.0, (screen.height() - 160.0).min(620.0));
    egui::Window::new(RichText::new("Batch export").font(FontId::new(14.0, crate::theme::bold())).color(crate::theme::STRONG()))
        .id(egui::Id::unique("batch_export_window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .fade_in(false)
        .fade_out(false)
        .default_pos(screen.center() - size * 0.5)
        .fixed_size(size)
        .show(ctx, |ui| body(st, ui, hovering));
    st.batch.open = open || st.batch.busy();
}

fn body(st: &mut State, ui: &mut egui::Ui, hovering: bool) {
    let busy = st.batch.busy();
    ui.label(RichText::new("Rebuild .yft / _hi.yft / .ytd / +hi.ytd + LML and FiveM folders for many projects. Inputs are read-only; earlier builds are parked, never deleted.").size(11.0).color(TEXT_DIM()));
    // ---- inputs
    section(ui, "PROJECTS");
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(!busy, |ui| {
            if ui.button("Add files…").on_hover_text("ZModeler .z3d files").clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("ZModeler3 project", &["z3d"]).pick_files() {
                    add_paths(st, f);
                }
            }
            if ui.button("Add folder…").on_hover_text("A .upfit project, or a folder scanned for projects and .z3d files").clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    add_paths(st, vec![d]);
                }
            }
            let rec = recent_inputs(st);
            if ui.add_enabled(!rec.is_empty(), egui::Button::new(format!("Recent projects ({})", rec.len()))).on_hover_text("Every project / .z3d in File ▸ Recent").clicked() {
                add_paths(st, rec);
            }
            if ui.add_enabled(!st.batch.q.jobs.is_empty(), egui::Button::new("Clear")).clicked() {
                st.batch.q.clear();
            }
        });
        ui.label(RichText::new("or drop files / folders here").size(11.0).color(TEXT_FAINT()));
    });
    if let Some(e) = st.batch.error.clone() {
        ui.label(RichText::new(e).size(11.5).color(RED()));
    }
    let list_h = (ui.available_height() - if st.batch.lock { 226.0 } else { 196.0 } - if fleet_shown(&st.batch) { 128.0 } else { 0.0 }).max(90.0);
    let fill = if hovering && !busy { ACCENT().gamma_multiply(0.12) } else { BG_INPUT() };
    egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, if hovering { ACCENT() } else { BORDER() })).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_height(list_h);
        if st.batch.q.jobs.is_empty() {
            ui.add_space(list_h * 0.35);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("No projects yet").color(TEXT_DIM()));
                ui.label(RichText::new("Add files / a folder, pick Recent projects, or drop them here").size(11.0).color(TEXT_FAINT()));
            });
            return;
        }
        egui::ScrollArea::vertical().id_salt("batch_jobs").auto_shrink([false, false]).show(ui, |ui| {
            let mut remove = None;
            let n = st.batch.q.jobs.len();
            for i in 0..n {
                let j = st.batch.q.jobs[i].clone();
                job_row(ui, i, &j, busy, &mut remove);
                if i + 1 < n {
                    ui.add_space(2.0);
                }
            }
            if let Some(i) = remove {
                st.batch.q.remove(i);
            }
        });
    });
    // ---- options
    section(ui, "OUTPUT");
    ui.add_enabled_ui(!busy, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Folder").color(TEXT_DIM()));
            let w = ui.available_width() - 90.0;
            ui.add_sized([w, 20.0], egui::TextEdit::singleline(&mut st.batch.out_dir).hint_text("output root: <folder>/<model>/…"));
            if ui.button("Browse…").clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    st.batch.out_dir = d.display().to_string().replace('\\', "/");
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            chip(ui, "LML ✓", GREEN()).on_hover_text("Every project gets an LML package (lml/<name>) - always built by the core");
            chip(ui, "FIVEM ✓", GREEN()).on_hover_text("…and a FiveM resource (fivem/<name>) - always built by the core");
            let r = ui.checkbox(&mut st.batch.fivem_pack, "Combined FiveM pack").on_hover_text("One resource with every car (merged metas, siren / light id clash check)");
            crate::ui_script::probe("batch_pack", r.rect);
            if st.batch.fivem_pack {
                ui.add(egui::TextEdit::singleline(&mut st.batch.pack_name).desired_width(110.0).hint_text("pack name"));
            }
            ui.checkbox(&mut st.batch.skip_unchanged, "Skip unchanged").on_hover_text("Off = force: rebuild even when the stamp says nothing changed");
            ui.checkbox(&mut st.batch.parallel, "Parallel builds").on_hover_text("Off: one project at a time (lowest memory, cancel takes effect after the current project). On: up to 4 at once");
            if upfit_export::lock::AVAILABLE {
                let r = ui.checkbox(&mut st.batch.lock, "Lock models").on_hover_text(format!("Locks every model of this run. Projects with their own \"Lock model\" on are locked either way.\n\n{}", crate::lock_api::HELP));
                crate::ui_script::probe("batch_lock", r.rect);
            }
        });
        if st.batch.lock {
            ui.add(egui::Label::new(RichText::new(crate::lock_api::HELP).size(11.0).color(TEXT_DIM())).wrap());
        }
    });
    if fleet_shown(&st.batch) {
        fleet_ui(st, ui, busy);
    } else if !busy && st.batch.q.jobs.len() > 1 {
        fleet_tick(st, ui);
    }
    // ---- progress + actions
    ui.add_space(6.0);
    card(ui, |ui| {
        let t = st.batch.q.totals();
        ui.horizontal(|ui| {
            let running = matches!(st.batch.q.phase, Phase::Running | Phase::Cancelling);
            if running {
                ui.add(egui::Spinner::new().size(13.0).color(ACCENT()));
            }
            ui.add(egui::ProgressBar::new(st.batch.q.progress()).desired_width(200.0).desired_height(8.0).fill(if t.failed > 0 { ORANGE() } else { ACCENT() }).corner_radius(CornerRadius::same(4)));
            let phase = match st.batch.q.phase {
                _ if st.batch.checking.is_some() => "looking at the add-ons of the projects…".to_string(),
                Phase::Idle => format!("{} project(s) ready", t.total - t.refused),
                Phase::Running => format!("{} of {} done", t.total - t.refused - t.queued - t.running, t.total - t.refused),
                Phase::Cancelling => "cancelling after the running build…".to_string(),
                Phase::Done => format!("finished{}", st.batch.secs.map(|s| format!(" in {s:.1} s")).unwrap_or_default()),
            };
            ui.label(RichText::new(phase).color(TEXT()));
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
            for (n, l, c) in [(t.ok, "OK", GREEN()), (t.warnings, "WARNINGS", ORANGE()), (t.failed, "FAILED", RED()), (t.skipped, "UNCHANGED", TEXT_DIM()), (t.cancelled, "CANCELLED", TEXT_DIM()), (t.refused, "REFUSED", RED()), (t.queued, "QUEUED", TEXT_FAINT())] {
                if n > 0 {
                    chip(ui, &format!("{n} {l}"), c);
                }
            }
            let bytes: u64 = st.batch.q.jobs.iter().map(|j| j.bytes).sum();
            if bytes > 0 {
                ui.label(RichText::new(format!("{:.1} MB written", bytes as f64 / 1e6)).size(11.0).color(TEXT_DIM()));
            }
            if let Some((g, n)) = st.batch.longest_gap_ms {
                ui.label(RichText::new(format!("· UI stayed responsive: longest frame gap {g:.0} ms ({n} frames)")).size(11.0).color(TEXT_FAINT()));
            }
        });
        if let Some(n) = &st.batch.scripts_note {
            let r = ui.add(egui::Label::new(RichText::new(n).size(11.0).color(ORANGE())).truncate()).on_hover_text(n);
            crate::ui_script::probe("batch_scripts_note", r.rect);
        }
        if let Some(p) = st.batch.report.as_ref().and_then(|r| r.fivem_pack.clone()) {
            let c = if p.ok { GREEN() } else { ORANGE() };
            ui.add(egui::Label::new(RichText::new(format!("Combined FiveM pack {}: {} car(s){}", p.name, p.cars.len(), if p.clashes.is_empty() { String::new() } else { format!(" · clashes: {}", p.clashes.join("; ")) })).size(11.0).color(c)).wrap());
            if !p.addon_files.is_empty() {
                let r = ui.add(egui::Label::new(RichText::new(format!("Add-on files in the pack: {}", p.addon_files.join(", "))).size(11.0).color(TEXT_DIM())).truncate()).on_hover_text(p.addon_files.join("\n"));
                crate::ui_script::probe("batch_addon_files", r.rect);
            }
        }
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let phase = st.batch.q.phase;
        match phase {
            Phase::Running => {
                let r = ui.button("Cancel").on_hover_text("Stops after the project(s) being built; nothing new starts");
                crate::ui_script::probe("batch_cancel", r.rect);
                if r.clicked() {
                    cancel(st);
                }
            }
            Phase::Cancelling => {
                ui.add_enabled(false, egui::Button::new("Cancelling…"));
            }
            _ => {
                let b = egui::Button::new(RichText::new(if phase == Phase::Done { "Run again" } else { "Start" }).color(crate::theme::STRONG())).fill(ACCENT()).min_size(Vec2::new(84.0, 24.0));
                let r = ui.add_enabled(st.batch.q.can_start() && st.batch.checking.is_none(), b);
                crate::ui_script::probe("batch_start", r.rect);
                if r.clicked() {
                    let ctx = ui.ctx().clone();
                    start(st, &ctx);
                }
            }
        }
        let out = PathBuf::from(st.batch.out_dir.trim());
        if ui.add_enabled(out.is_dir(), egui::Button::new("Open output folder")).clicked() {
            let _ = crate::shell::file_manager().arg(&out).spawn();
        }
        if ui.add_enabled(phase == Phase::Done, egui::Button::new("Copy summary")).clicked() {
            let mut s = st.batch.q.summary(&st.batch.out_dir, st.batch.secs);
            if let Some(n) = &st.batch.scripts_note {
                s.push_str(&format!("{n}\n"));
            }
            ui.ctx().copy_text(s);
            st.status = "Batch summary copied".into();
        }
        #[cfg(windows)]
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new("no game launch from here · Export tab ▸ Test in game").size(10.5).color(TEXT_FAINT()));
        });
    });
}

/// The add-on part of the preview: for a pack, and without one when an add-on writes one set of
/// single-player files for all cars.
fn fleet_shown(b: &BatchUi) -> bool {
    b.fivem_pack || b.fleet.last.as_ref().is_some_and(|c| c.rows.iter().any(|r| r.single_player))
}

fn fleet_tick(st: &mut State, ui: &egui::Ui) {
    let inputs: Vec<BatchInput> = st.batch.q.jobs.iter().filter(|j| !matches!(j.status, JobStatus::Refused(_))).map(|j| j.input.clone()).collect();
    let (root, pack) = (addon_root(st), st.batch.pack_name.trim().to_string());
    crate::fleet::tick(&mut st.batch.fleet, ui.ctx(), root, inputs, pack);
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(1000));
    }

/// Who writes one file for the pack, who writes per car, and what clashes.
fn fleet_ui(st: &mut State, ui: &mut egui::Ui, busy: bool) {
    if !busy {
        fleet_tick(st, ui);
    }
    let pack = st.batch.fivem_pack;
    section(ui, if pack { "ADD-ONS IN THE PACK" } else { "ADD-ON FILES FOR ALL CARS" });
    let f = &st.batch.fleet;
    let frame = egui::Frame::new().fill(BG_INPUT()).stroke(Stroke::new(1.0, BORDER())).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_height(88.0);
        let Some(c) = &f.last else {
            ui.label(RichText::new("Looking at the projects…").size(11.0).color(TEXT_FAINT()));
            return;
        };
        egui::ScrollArea::vertical().id_salt("batch_fleet").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            // clashes first: they are what must be fixed before the run
            let mut find = c.findings.clone();
            find.sort_by_key(|x| !x.0);
            for (k, (clash, t)) in find.iter().enumerate() {
                let r = ui.add(egui::Label::new(RichText::new(format!("{} {t}", if *clash { "✕" } else { "⚠" })).size(11.0).color(if *clash { RED() } else { ORANGE() })).wrap());
                crate::ui_script::probe(&format!("fleet_finding_{k}"), r.rect);
            }
            // without a pack only the single-player sets are written
            for w in c.rows.iter().filter(|w| pack || w.single_player) {
                let r = ui.horizontal(|ui| {
                    chip(ui, if w.single_player { "ONE FOR ALL CARS" } else if w.combined { "ONE FOR THE PACK" } else { "ONE PER CAR" }, if w.combined { GREEN() } else { ACCENT() });
                    ui.label(RichText::new(&w.name).size(11.5).strong().color(TEXT()));
                    ui.add(egui::Label::new(RichText::new(format!("{} · {}", w.cars.join(", "), w.files.join(", "))).size(11.0).color(TEXT_DIM())).truncate()).on_hover_text(w.files.join("\n"));
                });
                crate::ui_script::probe(&format!("fleet_row_{}{}", if w.single_player { "sp_" } else { "" }, w.addon), r.response.rect);
            }
            if c.rows.is_empty() {
                ui.label(RichText::new("No project in the list has settings of an add-on that writes files.").size(11.0).color(TEXT_FAINT()));
            }
        });
    });
    crate::ui_script::probe("batch_fleet", frame.response.rect);
}

fn job_row(ui: &mut egui::Ui, i: usize, j: &Job, busy: bool, remove: &mut Option<usize>) {
    let bg = if j.status == JobStatus::Running { ACCENT().gamma_multiply(0.08) } else { BG_RAISED() };
    egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            // fixed status column so names line up
            let (r, _) = ui.allocate_exact_size(Vec2::new(96.0, 18.0), Sense::hover());
            let mut cui = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
            if j.status == JobStatus::Running {
                cui.add(egui::Spinner::new().size(11.0).color(ACCENT()));
            }
            chip(&mut cui, &j.status.label(), j.status.color());
            ui.label(RichText::new(&j.name).strong().color(crate::theme::STRONG()));
            let kind = match j.input.kind {
                _ if matches!(j.status, JobStatus::Refused(_)) => ".yft",
                BatchInputKind::Project => "project",
                BatchInputKind::Z3d => ".z3d",
            };
            ui.label(RichText::new(kind).size(10.5).color(TEXT_FAINT()));
            if j.locked {
                chip(ui, "LOCKED", GREEN()).on_hover_text("Every .yft built for this project carries the author lock");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !busy && ui.small_button("✕").on_hover_text("Remove from the batch").clicked() {
                    *remove = Some(i);
                }
                if j.bytes > 0 || j.ms > 0 {
                    ui.label(RichText::new(format!("{:.1} MB · {:.1} s", j.bytes as f64 / 1e6, j.ms as f64 / 1000.0)).size(11.0).color(TEXT_DIM()));
                }
                let path = j.input.path.display().to_string();
                ui.add(egui::Label::new(RichText::new(&path).monospace().size(10.5).color(TEXT_FAINT())).truncate()).on_hover_text(path);
            });
        });
        let reason = match &j.status {
            JobStatus::Failed(r) | JobStatus::Refused(r) => Some((r.clone(), RED())),
            JobStatus::Skipped(r) => Some((r.clone(), TEXT_DIM())),
            _ => None,
        };
        if let Some((r, c)) = reason {
            ui.add(egui::Label::new(RichText::new(r).size(11.0).color(c)).wrap());
        }
        for n in j.notes.iter().take(2) {
            ui.add(egui::Label::new(RichText::new(format!("⚠ {n}")).size(11.0).color(ORANGE())).truncate());
        }
        if j.notes.len() > 2 {
            ui.label(RichText::new(format!("+{} more warning(s)", j.notes.len() - 2)).size(10.5).color(TEXT_FAINT()));
        }
    });
}

// ------------------------------------------------------------------------------ CLI

/// `--batch-dialog`, `--batch-add`, `--batch-out`, `--batch-opts`, `--batch-run`,
/// `--batch-cancel-after` (works without `--open`).
pub fn apply_cli(st: &mut State) -> Vec<String> {
    let a = st.args.clone();
    let mut out = vec![];
    let wants = a.batch_dialog || !a.batch_add.is_empty() || a.batch_run;
    if !wants {
        return out;
    }
    open(st);
    if let Some(o) = &a.batch_out {
        st.batch.out_dir = o.display().to_string().replace('\\', "/");
    }
    for spec in &a.batch_add {
        let paths: Vec<PathBuf> = spec.split([';', ',']).map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect();
        add_paths(st, paths);
    }
    if let Some(o) = &a.batch_opts {
        for e in parse_opts(o, &mut st.batch) {
            out.push(e);
        }
    }
    st.batch.cancel_after = a.batch_cancel_after;
    if let Some(e) = &st.batch.error {
        out.push(format!("error: {e}"));
    }
    out.push(format!("dialog open: {} input(s), out {}", st.batch.q.jobs.len(), st.batch.out_dir));
    if a.batch_run {
        st.batch.run_pending = true;
    }
    out
}

/// `pack=name,force,parallel,keep-unchanged` -> options; returns unknown keys as messages.
pub fn parse_opts(spec: &str, b: &mut BatchUi) -> Vec<String> {
    let mut bad = vec![];
    for part in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (k, v) = part.split_once('=').map(|(k, v)| (k.trim(), Some(v.trim()))).unwrap_or((part, None));
        match k {
            "pack" | "fivem-pack" => {
                b.fivem_pack = true;
                if let Some(v) = v.filter(|v| !v.is_empty()) {
                    b.pack_name = v.to_string();
                }
            }
            "no-pack" => b.fivem_pack = false,
            "force" => b.skip_unchanged = false,
            "skip-unchanged" => b.skip_unchanged = true,
            "parallel" => b.parallel = true,
            "serial" => b.parallel = false,
            "lock" if upfit_export::lock::AVAILABLE => b.lock = true,
            _ => bad.push(format!("--batch-opts: unknown option {k:?}")),
        }
    }
    bad
}

/// Batch logs for the app log (drained each frame).
pub fn take_log(st: &mut State) -> Vec<String> {
    std::mem::take(&mut st.batch.log)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inp(p: &str) -> BatchInput {
        BatchInput { path: PathBuf::from(p), kind: if p.ends_with(".z3d") { BatchInputKind::Z3d } else { BatchInputKind::Project }, name: None }
    }
    fn res(name: &str, status: BatchStatus, reason: Option<&str>, warnings: usize) -> BatchItemResult {
        BatchItemResult {
            input: PathBuf::from(name),
            kind: BatchInputKind::Project,
            name: name.into(),
            status,
            reason: reason.map(str::to_string),
            warnings: (0..warnings).map(|i| format!("w{i}")).collect(),
            notes: vec![],
            preflight: [0, 0, 0],
            validator_errors: 0,
            out_dir: PathBuf::from("out").join(name),
            files: vec![],
            total_bytes: 1_000_000,
            duration_ms: 1500,
            hash: String::new(),
        }
    }

    #[test]
    fn queue_add_dedupes_and_locks_while_running() {
        let mut q = Queue::default();
        assert_eq!(q.add(vec![inp("a.upfit"), inp("b.z3d"), inp("A.upfit")]), 2);
        assert_eq!(q.jobs[0].name, "a");
        assert!(q.can_start());
        let started = q.start().unwrap();
        assert_eq!(started.len(), 2);
        assert_eq!(q.phase, Phase::Running);
        assert_eq!(q.add(vec![inp("c.z3d")]), 0, "no adds while running");
        q.remove(0);
        assert_eq!(q.jobs.len(), 2, "no removes while running");
        assert!(q.start().is_none());
    }

    #[test]
    fn queue_run_with_failure_and_warnings() {
        let mut q = Queue::default();
        q.add(vec![inp("a.upfit"), inp("b.upfit"), inp("broken.z3d")]);
        q.start();
        q.on_event(Event::Started(0));
        assert_eq!(q.jobs[0].status, JobStatus::Running);
        q.on_event(map_result(0, &res("car_a", BatchStatus::Ok, None, 0)));
        q.on_event(Event::Started(1));
        q.on_event(map_result(1, &res("car_b", BatchStatus::Warnings, None, 2)));
        q.on_event(Event::Started(2));
        q.on_event(map_result(2, &res("", BatchStatus::Failed, Some("z3d: not a ZModeler file"), 0)));
        q.on_event(Event::Done);
        let t = q.totals();
        assert_eq!((t.ok, t.warnings, t.failed, t.queued, t.running), (1, 1, 1, 0, 0));
        assert_eq!(q.phase, Phase::Done);
        assert_eq!(q.jobs[0].name, "car_a", "core model name replaces the stem");
        assert_eq!(q.jobs[2].name, "broken", "empty core name keeps the stem");
        assert_eq!(q.jobs[1].status, JobStatus::Warnings(2));
        assert!(matches!(&q.jobs[2].status, JobStatus::Failed(r) if r.contains("not a ZModeler")));
        assert!((q.progress() - 1.0).abs() < 1e-6);
        let s = q.summary("out", Some(3.0));
        assert!(s.contains("3 project(s): 1 ok, 1 with warnings, 1 failed"), "{s}");
        assert!(s.contains("[FAILED] broken"), "{s}");
        // run again resets every job
        assert!(q.can_start());
        q.start();
        assert!(q.jobs.iter().all(|j| j.status == JobStatus::Queued));
    }

    /// A locked .yft is listed as refused, never run, and the others keep their rows.
    #[test]
    fn refused_input_is_listed_and_the_rest_runs() {
        let mut q = Queue::default();
        q.add_refused(PathBuf::from("locked.yft"), "locked by its author".into());
        assert!(!q.can_start(), "nothing to build");
        q.add(vec![inp("a.upfit"), inp("b.upfit")]);
        q.add_refused(PathBuf::from("locked.yft"), "again".into());
        assert_eq!(q.jobs.len(), 3);
        assert_eq!(q.start().unwrap().len(), 2, "the refused file is not handed to the core");
        q.on_event(map_result(0, &res("car_a", BatchStatus::Ok, None, 0)));
        q.on_event(map_result(1, &res("car_b", BatchStatus::Failed, Some("x"), 0)));
        q.on_event(Event::Done);
        assert_eq!(q.jobs[1].name, "car_a");
        assert_eq!(q.jobs[2].name, "car_b");
        assert!(matches!(q.jobs[0].status, JobStatus::Refused(_)));
        let t = q.totals();
        assert_eq!((t.ok, t.failed, t.refused), (1, 1, 1));
        assert!(q.summary("out", None).contains("1 refused (author lock)"));
        q.start();
        assert!(matches!(q.jobs[0].status, JobStatus::Refused(_)), "run again keeps it refused");
    }

    #[test]
    fn queue_cancel_between_projects() {
        let mut q = Queue::default();
        q.add(vec![inp("a.upfit"), inp("b.upfit"), inp("c.upfit")]);
        q.start();
        q.on_event(Event::Started(0));
        assert!(q.cancel());
        assert_eq!(q.phase, Phase::Cancelling);
        assert!(!q.cancel(), "second cancel is a no-op");
        // the running build finishes normally
        q.on_event(map_result(0, &res("a", BatchStatus::Ok, None, 0)));
        // core reports the not-started ones as Skipped "cancelled"
        q.on_event(map_result(1, &res("b", BatchStatus::Skipped, Some("cancelled"), 0)));
        q.on_event(Event::Done);
        let t = q.totals();
        assert_eq!((t.ok, t.cancelled), (1, 2), "item c never reported -> cancelled at Done");
        assert_eq!(q.phase, Phase::Done);
    }

    #[test]
    fn skipped_unchanged_vs_cancelled() {
        let e = map_result(0, &res("a", BatchStatus::Skipped, Some("unchanged (stamp matches)"), 0));
        assert!(matches!(e, Event::Finished { status: JobStatus::Skipped(_), .. }));
        let e = map_result(0, &res("a", BatchStatus::Skipped, Some("Cancelled"), 0));
        assert!(matches!(e, Event::Finished { status: JobStatus::Cancelled, .. }));
        // done without cancel: an item without a result is a failure, not silently queued
        let mut q = Queue::default();
        q.add(vec![inp("a.upfit")]);
        q.start();
        q.on_event(Event::Done);
        assert!(matches!(q.jobs[0].status, JobStatus::Failed(_)));
    }

    #[test]
    fn progress_mapping() {
        assert_eq!(map_progress(&BatchProgress::Started { index: 2, total: 3, name: "x".into() }), Event::Started(2));
        assert_eq!(map_progress(&BatchProgress::Pack { name: "fleet".into() }), Event::Pack("fleet".into()));
        assert_eq!(map_progress(&BatchProgress::Done { counts: Default::default() }), Event::Done);
    }

    #[test]
    fn opts_parsing() {
        let mut b = BatchUi::default();
        let bad = parse_opts("pack=fleet,force,parallel,bogus", &mut b);
        assert!(b.fivem_pack && b.pack_name == "fleet" && !b.skip_unchanged && b.parallel);
        assert_eq!(bad.len(), 1);
        parse_opts("no-pack,skip-unchanged,serial,lock", &mut b);
        assert!(b.lock == upfit_export::lock::AVAILABLE && !b.fivem_pack && b.skip_unchanged && !b.parallel);
    }
}
