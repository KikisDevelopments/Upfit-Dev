//! [`Project`]: an open `<name>.upfit/` folder.

use crate::atomic::FaultInjector;
use crate::doc::{Manifest, MeshDoc, NodeId, SceneDoc, SnapshotKind, StateDoc};
use crate::error::{Error, IntegrityReport, Result};
use crate::hash::BlobHash;
use crate::journal::{self, Journal};
use crate::store::{self, Job, JobOutput, PendingMesh, PendingTex, Target, HISTORY_DIR, MANIFEST_FILE, SCENE_FILE};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use upfit_scene::{Mesh, Scene, Texture};

/// How to open a project.
#[derive(Debug, Clone, Copy)]
pub struct OpenOptions {
    /// Load what can be loaded when blobs are missing/corrupt (they are
    /// listed in [`OpenReport::integrity`]); otherwise fail with
    /// [`Error::Integrity`].
    pub best_effort: bool,
    /// Hash-check every blob (≈10 ms per 200 MB; leave on).
    pub verify: bool,
    /// Re-apply journal entries made after the last save (crash recovery
    /// of unsaved edits).
    pub replay_journal: bool,
}

impl Default for OpenOptions {
    fn default() -> Self {
        OpenOptions { best_effort: false, verify: true, replay_journal: true }
    }
}

impl OpenOptions {
    pub fn best_effort() -> Self {
        OpenOptions { best_effort: true, ..Default::default() }
    }
}

/// What happened while opening.
#[derive(Debug, Clone, Default)]
pub struct OpenReport {
    pub integrity: IntegrityReport,
    /// Journal entries re-applied on top of scene.json (unsaved edits
    /// recovered after a crash).
    pub replayed: usize,
    /// Journal problems (torn tail, diverged entry, foreign journal).
    pub journal_notes: Vec<String>,
    /// Crash-leftover temp files removed.
    pub temp_files_removed: usize,
    /// Manifest problems tolerated in best-effort mode.
    pub manifest_note: Option<String>,
    pub undo_depth: usize,
    pub redo_depth: usize,
    pub load_time: Duration,
}

#[derive(Debug, Clone, Default)]
pub struct SaveStats {
    pub blobs_written: usize,
    pub blobs_deduped: usize,
    pub bytes_written: u64,
    pub snapshot: Option<String>,
    pub warnings: Vec<String>,
    pub time: Duration,
}

/// One entry of `history/`.
#[derive(Debug, Clone)]
pub struct SnapshotInfo {
    /// Directory name under `history/` (pass to [`Project::recover`]).
    pub name: String,
    pub path: PathBuf,
    pub kind: Option<SnapshotKind>,
    pub saved_at: Option<String>,
    pub journal_seq: Option<u64>,
    pub nodes: Option<usize>,
    /// Why the snapshot is unusable (None = readable).
    pub error: Option<String>,
}

/// Result of [`Project::autosave`].
#[derive(Debug)]
pub enum AutosaveStatus {
    /// Nothing to do (clean, interval not elapsed, or a job is running).
    Idle,
    /// A background snapshot job was started.
    Started,
    /// A background job finished (Ok = history dir name).
    Finished(Result<String>),
}

#[derive(Debug, Clone, Default)]
pub struct GcStats {
    pub files_removed: usize,
    pub bytes_freed: u64,
}

pub struct Project {
    pub(crate) root: PathBuf,
    pub(crate) manifest: Manifest,
    pub(crate) scene: Scene,
    /// `ids[i]` = stable id of `scene.nodes[i]`.
    pub(crate) ids: Vec<NodeId>,
    pub(crate) next_id: u64,
    /// Blob known to be on disk for each mesh / texture (None = changed
    /// since, must be (re)hashed on save).
    pub(crate) mesh_blob: Vec<Option<BlobHash>>,
    pub(crate) mesh_gen: Vec<u64>,
    pub(crate) tex_blob: Vec<Option<BlobHash>>,
    pub(crate) tex_gen: Vec<u64>,
    pub(crate) gen_counter: u64,
    pub(crate) broken_meshes: HashMap<usize, MeshDoc>,
    pub(crate) bad_blobs: HashSet<BlobHash>,
    pub(crate) journal: Journal,
    pub(crate) dirty: bool,
    pub(crate) autosave_dirty: bool,
    pub(crate) last_autosave: Instant,
    pub(crate) inflight: Option<JoinHandle<Result<JobOutput>>>,
    pub(crate) fault: FaultInjector,
}

pub(crate) fn new_journal_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let seed = format!("{t}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    format!("{:016x}", xxhash_rust::xxh3::xxh3_64(seed.as_bytes()))
}

impl Project {
    // ------------------------------------------------------------ create --

    /// Create a new project folder from a scene and save it. Conventionally
    /// `dir` is `<name>.upfit`. Fails if `dir` already holds a project.
    pub fn create(dir: impl AsRef<Path>, scene: Scene) -> Result<Project> {
        let root = dir.as_ref().to_path_buf();
        if root.join(MANIFEST_FILE).exists() || root.join(SCENE_FILE).exists() {
            return Err(Error::Other(format!("{} already contains a project", root.display())));
        }
        fs::create_dir_all(&root).map_err(|e| Error::io(&root, e))?;
        let name = if scene.name.is_empty() {
            root.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into())
        } else {
            scene.name.clone()
        };
        let manifest = Manifest::new(&name);
        let n = scene.nodes.len();
        let mut p = Project::assemble(root.clone(), manifest, scene, (1..=n as u64).map(NodeId).collect(), n as u64 + 1);
        p.journal = Journal::new(store::journal_path(&root), new_journal_id(), 1, p.manifest.settings.journal_fsync);
        p.dirty = true;
        p.save()?;
        Ok(p)
    }

    fn assemble(root: PathBuf, manifest: Manifest, scene: Scene, ids: Vec<NodeId>, next_id: u64) -> Project {
        let nm = scene.meshes.len();
        let nt = scene.textures.len();
        let fsync = manifest.settings.journal_fsync;
        Project {
            journal: Journal::new(store::journal_path(&root), String::new(), 1, fsync),
            root,
            manifest,
            scene,
            ids,
            next_id,
            mesh_blob: vec![None; nm],
            mesh_gen: vec![0; nm],
            tex_blob: vec![None; nt],
            tex_gen: vec![0; nt],
            gen_counter: 0,
            broken_meshes: HashMap::new(),
            bad_blobs: HashSet::new(),
            dirty: false,
            autosave_dirty: false,
            last_autosave: Instant::now(),
            inflight: None,
            fault: FaultInjector::none(),
        }
    }

    // -------------------------------------------------------------- open --

    /// Open strictly: any missing/corrupt blob is an error.
    pub fn open(dir: impl AsRef<Path>) -> Result<Project> {
        Self::open_with(dir, OpenOptions::default()).map(|(p, _)| p)
    }

    pub fn open_with(dir: impl AsRef<Path>, opts: OpenOptions) -> Result<(Project, OpenReport)> {
        let t0 = Instant::now();
        let root = dir.as_ref().to_path_buf();
        if !root.join(SCENE_FILE).exists() {
            if root.join(MANIFEST_FILE).exists() {
                return Err(Error::format(
                    root.join(SCENE_FILE),
                    "This project cannot be opened: its file scene.json is missing. Restore the project folder from a backup. Older saves may still be in its \"history\" folder.",
                ));
            }
            return Err(Error::format(&root, "not an Upfit project (no project.json / scene.json)"));
        }
        let mut report = OpenReport { temp_files_removed: store::clean_all_temps(&root), ..Default::default() };
        let manifest = Self::read_manifest_lenient(&root, opts, &mut report)?;
        let doc = store::read_doc(&root.join(SCENE_FILE)).map_err(|e| match e {
            Error::Format { path, msg } => Error::Format {
                path,
                msg: format!("{msg}\n(The project's file scene.json is damaged. Restore the project folder from a backup. Older saves may still be in its \"history\" folder.)"),
            },
            e => e,
        })?;
        let (mut p, mut report) = Self::from_doc(root, manifest, &doc, opts, report)?;
        p.replay_journal(&doc.state, opts.replay_journal, &mut report)?;
        report.undo_depth = p.journal.undo.len();
        report.redo_depth = p.journal.redo.len();
        report.load_time = t0.elapsed();
        Ok((p, report))
    }

    fn read_manifest_lenient(root: &Path, opts: OpenOptions, report: &mut OpenReport) -> Result<Manifest> {
        match store::read_manifest(&root.join(MANIFEST_FILE)) {
            Ok(m) => Ok(m),
            Err(e @ Error::TooNew { .. }) => Err(e),
            Err(e) if opts.best_effort => {
                report.manifest_note = Some(format!("{e}; using default settings"));
                let stem = root.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                Ok(Manifest::new(&stem))
            }
            Err(e) => Err(e),
        }
    }

    fn from_doc(root: PathBuf, manifest: Manifest, doc: &SceneDoc, opts: OpenOptions, mut report: OpenReport) -> Result<(Project, OpenReport)> {
        let loaded = store::load_scene(&root, doc, opts.verify);
        if !loaded.problems.is_empty() && !opts.best_effort {
            return Err(Error::Integrity(IntegrityReport { problems: loaded.problems }));
        }
        let mut p = Project::assemble(root, manifest, loaded.scene, loaded.ids, doc.next_node_id);
        p.mesh_blob = loaded.mesh_blobs;
        p.tex_blob = loaded.tex_blobs;
        for pr in &loaded.problems {
            if matches!(pr.problem, crate::error::BlobProblemKind::HashMismatch { .. } | crate::error::BlobProblemKind::Corrupt(_)) {
                p.bad_blobs.insert(pr.hash);
            }
        }
        p.broken_meshes = loaded.broken_meshes;
        report.integrity = IntegrityReport { problems: loaded.problems };
        Ok((p, report))
    }

    /// List `history/` snapshots, newest first.
    pub fn snapshots(dir: impl AsRef<Path>) -> Vec<SnapshotInfo> {
        let hist = dir.as_ref().join(HISTORY_DIR);
        let mut out = Vec::new();
        let Ok(rd) = fs::read_dir(&hist) else { return out };
        for e in rd.flatten() {
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path().join(SCENE_FILE);
            let mut info = SnapshotInfo { name, path: path.clone(), kind: None, saved_at: None, journal_seq: None, nodes: None, error: None };
            match store::read_doc(&path) {
                Ok(d) => {
                    info.kind = Some(d.state.kind);
                    info.saved_at = Some(d.state.saved_at.clone());
                    info.journal_seq = Some(d.state.journal_seq);
                    info.nodes = Some(d.nodes.len());
                }
                Err(err) => info.error = Some(err.to_string()),
            }
            out.push(info);
        }
        out.sort_by(|a, b| b.name.cmp(&a.name));
        out
    }

    /// Load a history snapshot (by directory name from [`Project::snapshots`]).
    /// The project is marked dirty: the next [`Project::save`] makes the
    /// snapshot the main state. The undo journal starts a new timeline
    /// (the old one is kept as `history/journal-<stamp>.log.bak`).
    pub fn recover(dir: impl AsRef<Path>, snapshot: &str, opts: OpenOptions) -> Result<(Project, OpenReport)> {
        let t0 = Instant::now();
        let root = dir.as_ref().to_path_buf();
        let mut report = OpenReport { temp_files_removed: store::clean_all_temps(&root), ..Default::default() };
        let manifest = Self::read_manifest_lenient(&root, OpenOptions { best_effort: true, ..opts }, &mut report)?;
        let doc = store::read_doc(&root.join(HISTORY_DIR).join(snapshot).join(SCENE_FILE))?;
        let (mut p, mut report) = Self::from_doc(root.clone(), manifest, &doc, opts, report)?;
        p.start_new_journal(&mut report)?;
        p.dirty = true;
        p.autosave_dirty = true;
        report.load_time = t0.elapsed();
        Ok((p, report))
    }

    pub(crate) fn start_new_journal(&mut self, report: &mut OpenReport) -> Result<()> {
        let path = store::journal_path(&self.root);
        if let Some(b) = journal::backup(&path) {
            report.journal_notes.push(format!("previous journal kept as {}", b.display()));
        }
        self.journal = Journal::new(path, new_journal_id(), 1, self.manifest.settings.journal_fsync);
        self.journal.rewrite(usize::MAX, &FaultInjector::none())
    }

    // -------------------------------------------------------------- save --

    /// Crash-safe save: new blobs (temp+fsync+rename) -> project.json ->
    /// scene.json (the commit point) -> history copy -> journal compaction.
    /// A crash at any point leaves the previous or the new state, never a mix.
    pub fn save(&mut self) -> Result<SaveStats> {
        let t0 = Instant::now();
        let _ = self.wait_autosave();
        self.sync_ids();
        let mut manifest = self.manifest.clone();
        manifest.modified = crate::time::now_rfc3339();
        let codec = self.manifest.settings.mesh_codec;
        let keep = self.manifest.settings.history_keep;
        let fault = self.fault.clone();
        let job = self.build_job(false, true, SnapshotKind::Save, Target::Main { manifest: Box::new(manifest.clone()) }, codec, keep);
        let out = store::run_job(&self.root, job, &fault)?;
        self.apply_job_output(&out);
        self.manifest = manifest;
        self.dirty = false;
        self.autosave_dirty = false;
        self.last_autosave = Instant::now();
        let mut warnings = out.warnings.clone();
        // post-commit: compact the journal (seqs <= saved seq never replay)
        if let Err(e) = self.journal.rewrite(self.manifest.settings.undo_limit, &fault) {
            warnings.push(format!("journal compaction: {e}"));
        }
        Ok(SaveStats {
            blobs_written: out.blobs_written,
            blobs_deduped: out.blobs_deduped,
            bytes_written: out.bytes_written,
            snapshot: out.snapshot,
            warnings,
            time: t0.elapsed(),
        })
    }

    fn state_doc(&self, kind: SnapshotKind) -> StateDoc {
        StateDoc {
            journal_id: self.journal.id.clone(),
            journal_seq: self.journal.last_seq(),
            saved_at: crate::time::now_rfc3339(),
            kind,
        }
    }

    /// Build a save job. `owned` clones pending mesh/texture data (for the
    /// background thread); `check_disk` re-verifies that cached blobs still
    /// exist.
    fn build_job(&self, owned: bool, check_disk: bool, kind: SnapshotKind, target: Target, codec: crate::blob::MeshCodec, keep: usize) -> Job<'_> {
        let placeholder = BlobHash(0);
        let mut mesh_hashes = Vec::with_capacity(self.scene.meshes.len());
        let mut pending_m = Vec::new();
        for (i, m) in self.scene.meshes.iter().enumerate() {
            if let Some(d) = self.broken_meshes.get(&i) {
                mesh_hashes.push(d.blob);
                continue;
            }
            let cached = self.mesh_blob[i].filter(|h| !check_disk || (!self.bad_blobs.contains(h) && store::mesh_path(&self.root, *h).is_file()));
            match cached {
                Some(h) => mesh_hashes.push(h),
                None => {
                    mesh_hashes.push(placeholder);
                    pending_m.push(PendingMesh { index: i, gen: self.mesh_gen[i], mesh: if owned { Cow::Owned(m.clone()) } else { Cow::Borrowed(m) } });
                }
            }
        }
        let mut tex_hashes = Vec::with_capacity(self.scene.textures.len());
        let mut pending_t = Vec::new();
        for (i, t) in self.scene.textures.iter().enumerate() {
            let cached = self.tex_blob[i];
            let on_disk = cached.filter(|h| !check_disk || (!self.bad_blobs.contains(h) && store::tex_path(&self.root, *h).is_file()));
            match (on_disk, &t.dds) {
                (Some(h), _) => tex_hashes.push(Some(h)),
                (None, Some(d)) => {
                    tex_hashes.push(None);
                    pending_t.push(PendingTex { index: i, gen: self.tex_gen[i], dds: if owned { Cow::Owned(d.clone()) } else { Cow::Borrowed(d.as_slice()) } });
                }
                // no data in memory: keep the (dangling) reference rather than drop it
                (None, None) => tex_hashes.push(cached),
            }
        }
        let mut doc = SceneDoc::build(&self.scene, &self.ids, self.next_id, &mesh_hashes, &tex_hashes, self.state_doc(kind));
        for (&i, d) in &self.broken_meshes {
            doc.meshes[i] = d.clone();
        }
        Job { doc, meshes: pending_m, textures: pending_t, codec, rewrite: self.bad_blobs.clone(), history_keep: keep, target }
    }

    fn apply_job_output(&mut self, out: &JobOutput) {
        for &(i, gen, h) in &out.mesh_hashes {
            if i < self.mesh_gen.len() && self.mesh_gen[i] == gen {
                self.mesh_blob[i] = Some(h);
            }
            self.bad_blobs.remove(&h);
        }
        for &(i, gen, h) in &out.tex_hashes {
            if i < self.tex_gen.len() && self.tex_gen[i] == gen {
                self.tex_blob[i] = Some(h);
            }
            self.bad_blobs.remove(&h);
        }
    }

    // ---------------------------------------------------------- autosave --

    /// Call every frame. When there are unsaved changes and `interval` has
    /// elapsed since the last save/autosave, snapshots the scene (only data
    /// not yet on disk is copied) and writes `history/<stamp>-auto/` on a
    /// background thread. Never blocks on I/O.
    pub fn autosave(&mut self, interval: Duration) -> AutosaveStatus {
        if let Some(h) = &self.inflight {
            if !h.is_finished() {
                return AutosaveStatus::Idle;
            }
            return AutosaveStatus::Finished(self.wait_autosave().expect("inflight job"));
        }
        if self.autosave_dirty && self.last_autosave.elapsed() >= interval {
            self.start_autosave();
            return AutosaveStatus::Started;
        }
        AutosaveStatus::Idle
    }

    /// Start a background autosave now (if none is running). Returns false
    /// if one was already running.
    pub fn start_autosave(&mut self) -> bool {
        if self.inflight.is_some() {
            return false;
        }
        self.sync_ids();
        let codec = self.manifest.settings.mesh_codec;
        let keep = self.manifest.settings.history_keep;
        let job = self.build_job(true, false, SnapshotKind::Autosave, Target::Autosave, codec, keep);
        // re-own: build_job(owned=true) holds no borrows except through Cow::Owned
        let job: Job<'static> = Job {
            doc: job.doc,
            meshes: job.meshes.into_iter().map(|p| PendingMesh { index: p.index, gen: p.gen, mesh: Cow::Owned(p.mesh.into_owned()) }).collect(),
            textures: job.textures.into_iter().map(|p| PendingTex { index: p.index, gen: p.gen, dds: Cow::Owned(p.dds.into_owned()) }).collect(),
            codec: job.codec,
            rewrite: job.rewrite,
            history_keep: job.history_keep,
            target: job.target,
        };
        let root = self.root.clone();
        let fault = self.fault.clone();
        self.inflight = Some(std::thread::Builder::new().name("upfit-autosave".into()).spawn(move || store::run_job(&root, job, &fault)).expect("spawn autosave"));
        self.autosave_dirty = false;
        self.last_autosave = Instant::now();
        true
    }

    /// Block until the running autosave (if any) finishes.
    pub fn wait_autosave(&mut self) -> Option<Result<String>> {
        let h = self.inflight.take()?;
        let res = match h.join() {
            Ok(r) => r,
            Err(_) => Err(Error::Other("autosave thread panicked".into())),
        };
        Some(match res {
            Ok(out) => {
                self.apply_job_output(&out);
                Ok(out.snapshot.unwrap_or_default())
            }
            Err(e) => {
                self.autosave_dirty = true; // retry next interval
                Err(e)
            }
        })
    }

    // ------------------------------------------------------------- misc --

    /// Remove blob files referenced by nothing (current state, scene.json,
    /// any history snapshot or journal import). Not run automatically.
    pub fn gc(&mut self) -> Result<GcStats> {
        let _ = self.wait_autosave();
        let mut keep_m: HashSet<BlobHash> = self.mesh_blob.iter().flatten().copied().collect();
        let mut keep_t: HashSet<BlobHash> = self.tex_blob.iter().flatten().copied().collect();
        keep_m.extend(self.broken_meshes.values().map(|d| d.blob));
        let mut docs = vec![self.root.join(SCENE_FILE)];
        docs.extend(Self::snapshots(&self.root).into_iter().map(|s| s.path));
        for d in docs {
            match store::read_doc(&d) {
                Ok(doc) => store::doc_refs(&doc, &mut keep_m, &mut keep_t),
                Err(_) if !d.exists() => {}
                Err(e) => return Err(Error::Other(format!("gc aborted, unreadable {}: {e}", d.display()))),
            }
        }
        // ops in the journal (imports) reference blobs too
        for op in self.journal.undo.iter().chain(&self.journal.redo) {
            crate::edit::op_refs(op, &mut keep_m, &mut keep_t);
        }
        let mut st = GcStats::default();
        for (dir, keep, ext) in [(store::MESH_DIR, &keep_m, "bin"), (store::TEX_DIR, &keep_t, "dds")] {
            let Ok(rd) = fs::read_dir(self.root.join(dir)) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let Some(stem) = name.strip_suffix(&format!(".{ext}")) else { continue };
                let Ok(h) = stem.parse::<BlobHash>() else { continue };
                if !keep.contains(&h) {
                    let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                    if fs::remove_file(e.path()).is_ok() {
                        st.files_removed += 1;
                        st.bytes_freed += len;
                    }
                }
            }
        }
        Ok(st)
    }

    /// Re-read and hash-check every blob referenced by scene.json.
    pub fn verify(dir: impl AsRef<Path>) -> Result<IntegrityReport> {
        let root = dir.as_ref();
        let doc = store::read_doc(&root.join(SCENE_FILE))?;
        Ok(IntegrityReport { problems: store::load_scene(root, &doc, true).problems })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    /// Edit settings/name (written on the next save).
    pub fn manifest_mut(&mut self) -> &mut Manifest {
        self.dirty = true;
        &mut self.manifest
    }
    pub fn scene(&self) -> &Scene {
        &self.scene
    }
    /// Take the scene out (e.g. to hand to an exporter); the project keeps a
    /// clone-free empty scene afterwards and must not be saved.
    pub fn into_scene(self) -> Scene {
        let mut s = self;
        s.wait_autosave();
        std::mem::take(&mut s.scene)
    }
    /// Unjournaled direct access (NOT undoable, not crash-recoverable until
    /// the next save/autosave). Invalidates all blob caches, so the next
    /// save re-hashes every mesh/texture (only changed ones are written).
    /// Prefer [`Project::execute`] for edits, [`Project::mesh_mut`] /
    /// [`Project::texture_mut`] for data edits. Adding nodes is fine (ids
    /// are assigned automatically); removing nodes must go through ops.
    pub fn scene_mut(&mut self) -> &mut Scene {
        for i in 0..self.mesh_blob.len() {
            self.invalidate_mesh(i);
        }
        for i in 0..self.tex_blob.len() {
            self.invalidate_texture(i);
        }
        self.dirty = true;
        self.autosave_dirty = true;
        &mut self.scene
    }
    pub fn mesh_mut(&mut self, i: usize) -> &mut Mesh {
        self.invalidate_mesh(i);
        self.dirty = true;
        self.autosave_dirty = true;
        &mut self.scene.meshes[i]
    }
    pub fn texture_mut(&mut self, i: usize) -> &mut Texture {
        self.invalidate_texture(i);
        self.dirty = true;
        self.autosave_dirty = true;
        &mut self.scene.textures[i]
    }
    pub(crate) fn invalidate_mesh(&mut self, i: usize) {
        self.sync_asset_vecs();
        self.gen_counter += 1;
        self.mesh_gen[i] = self.gen_counter;
        self.mesh_blob[i] = None;
        self.broken_meshes.remove(&i);
    }
    pub(crate) fn invalidate_texture(&mut self, i: usize) {
        self.sync_asset_vecs();
        self.gen_counter += 1;
        self.tex_gen[i] = self.gen_counter;
        self.tex_blob[i] = None;
    }
    fn sync_asset_vecs(&mut self) {
        self.mesh_blob.resize(self.scene.meshes.len(), None);
        self.mesh_gen.resize(self.scene.meshes.len(), 0);
        self.tex_blob.resize(self.scene.textures.len(), None);
        self.tex_gen.resize(self.scene.textures.len(), 0);
    }

    /// Keep `ids` aligned with `scene.nodes` after direct edits.
    pub(crate) fn sync_ids(&mut self) {
        while self.ids.len() < self.scene.nodes.len() {
            self.ids.push(NodeId(self.next_id));
            self.next_id += 1;
        }
        self.ids.truncate(self.scene.nodes.len());
        self.sync_asset_vecs();
    }

    pub fn node_id(&self, index: usize) -> Option<NodeId> {
        self.ids.get(index).copied()
    }
    pub fn node_index(&self, id: NodeId) -> Option<usize> {
        self.ids.iter().position(|&x| x == id)
    }
    pub fn node_ids(&self) -> &[NodeId] {
        &self.ids
    }
    /// Unsaved changes since the last save.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
    pub fn can_undo(&self) -> bool {
        !self.journal.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.journal.redo.is_empty()
    }
    pub fn undo_label(&self) -> Option<String> {
        self.journal.undo.last().map(|o| o.label())
    }
    pub fn redo_label(&self) -> Option<String> {
        self.journal.redo.last().map(|o| o.label())
    }
    pub fn undo_depth(&self) -> usize {
        self.journal.undo.len()
    }
    pub fn redo_depth(&self) -> usize {
        self.journal.redo.len()
    }
    /// Undo stack labels, oldest first (`history()[i]` = the step that took depth `i` to `i+1`),
    /// then the redo stack, next-to-redo first (`upfit-cli project history`).
    pub fn history(&self) -> (Vec<String>, Vec<String>) {
        (self.journal.undo.iter().map(|o| o.label()).collect(), self.journal.redo.iter().rev().map(|o| o.label()).collect())
    }
    /// Undo or redo until `undo_depth() == depth` (clamped to what the stacks hold); returns
    /// the steps taken (negative = undone). Each step is journaled like a normal undo/redo.
    pub fn undo_to(&mut self, depth: usize) -> Result<i64> {
        let mut n = 0i64;
        while self.undo_depth() > depth {
            if !self.undo()? {
                break;
            }
            n -= 1;
        }
        while self.undo_depth() < depth {
            if !self.redo()? {
                break;
            }
            n += 1;
        }
        Ok(n)
    }

    /// Crash simulation hook (tests): every crash-relevant step of saves
    /// and autosaves passes through this injector.
    pub fn set_fault_injector(&mut self, f: FaultInjector) {
        self.fault = f;
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        // never abandon a half-written autosave mid-flight
        let _ = self.wait_autosave();
    }
}
