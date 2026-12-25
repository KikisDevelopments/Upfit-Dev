//! On-disk layout, blob writing (save/autosave jobs) and loading.

use crate::atomic::{atomic_write, clean_temp_files, ensure_dir, FaultInjector};
use crate::blob::{self, MeshCodec};
use crate::doc::{Manifest, MeshDoc, NodeId, SceneDoc, SnapshotKind, PROJECT_FORMAT, PROJECT_FORMAT_VERSION, SCENE_FORMAT, SCENE_FORMAT_VERSION};
use crate::error::{BlobKind, BlobProblem, BlobProblemKind, Error, Result};
use crate::hash::BlobHash;
use crate::util::{par_map, to_json_pretty_compact};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use upfit_scene::{Mesh, Scene};

pub const MANIFEST_FILE: &str = "project.json";
pub const SCENE_FILE: &str = "scene.json";
pub const MESH_DIR: &str = "meshes";
pub const TEX_DIR: &str = "textures";
pub const HISTORY_DIR: &str = "history";
pub const JOURNAL_FILE: &str = "journal.log";

pub fn mesh_path(root: &Path, h: BlobHash) -> PathBuf {
    root.join(MESH_DIR).join(format!("{}.bin", h.hex()))
}
pub fn tex_path(root: &Path, h: BlobHash) -> PathBuf {
    root.join(TEX_DIR).join(format!("{}.dds", h.hex()))
}
pub fn journal_path(root: &Path) -> PathBuf {
    root.join(HISTORY_DIR).join(JOURNAL_FILE)
}

pub enum Target {
    /// Explicit save: blobs -> project.json -> scene.json (commit) -> history copy.
    Main { manifest: Box<Manifest> },
    /// Autosave: blobs -> history/<stamp>-auto/scene.json.
    Autosave,
}

pub struct PendingMesh<'a> {
    pub index: usize,
    pub gen: u64,
    pub mesh: Cow<'a, Mesh>,
}

pub struct PendingTex<'a> {
    pub index: usize,
    pub gen: u64,
    pub dds: Cow<'a, [u8]>,
}

/// Everything a save needs, detached from the live scene when owned (so it
/// can run on a background thread).
pub struct Job<'a> {
    pub doc: SceneDoc,
    pub meshes: Vec<PendingMesh<'a>>,
    pub textures: Vec<PendingTex<'a>>,
    pub codec: MeshCodec,
    /// Blob files known to be corrupt: overwrite even though they exist.
    pub rewrite: HashSet<BlobHash>,
    pub history_keep: usize,
    pub target: Target,
}

#[derive(Debug, Default, Clone)]
pub struct JobOutput {
    /// (mesh index, generation, hash) for each pending mesh.
    pub mesh_hashes: Vec<(usize, u64, BlobHash)>,
    pub tex_hashes: Vec<(usize, u64, BlobHash)>,
    pub blobs_written: usize,
    pub blobs_deduped: usize,
    pub bytes_written: u64,
    /// history/<name> written by this job.
    pub snapshot: Option<String>,
    /// Non-fatal problems after the commit point.
    pub warnings: Vec<String>,
}

enum Work<'b, 'a> {
    Mesh(&'b PendingMesh<'a>),
    Tex(&'b PendingTex<'a>),
}

/// Write a blob unless an identical one is already on disk.
/// Returns (hash, bytes written).
fn write_blob(root: &Path, w: &Work, codec: MeshCodec, rewrite: &HashSet<BlobHash>, fault: &FaultInjector) -> Result<(BlobHash, u64)> {
    match w {
        Work::Mesh(p) => {
            let payload = blob::encode_payload(&p.mesh);
            let h = BlobHash::of(&payload);
            let path = mesh_path(root, h);
            if path.is_file() && !rewrite.contains(&h) {
                return Ok((h, 0));
            }
            let file = blob::pack(&payload, codec);
            atomic_write(&path, &file, fault)?;
            Ok((h, file.len() as u64))
        }
        Work::Tex(p) => {
            let h = BlobHash::of(&p.dds);
            let path = tex_path(root, h);
            if !rewrite.contains(&h) {
                if let Ok(md) = fs::metadata(&path) {
                    if md.is_file() && md.len() == p.dds.len() as u64 {
                        return Ok((h, 0));
                    }
                }
            }
            atomic_write(&path, &p.dds, fault)?;
            Ok((h, p.dds.len() as u64))
        }
    }
}

/// Run a save/autosave job. The commit point of a `Main` save is the rename
/// of scene.json; failures after it are returned as warnings.
pub fn run_job(root: &Path, mut job: Job, fault: &FaultInjector) -> Result<JobOutput> {
    ensure_dir(&root.join(MESH_DIR), fault)?;
    ensure_dir(&root.join(TEX_DIR), fault)?;
    ensure_dir(&root.join(HISTORY_DIR), fault)?;

    let mut work: Vec<Work> = Vec::with_capacity(job.meshes.len() + job.textures.len());
    // big textures first for load balance
    let mut tex_order: Vec<&PendingTex> = job.textures.iter().collect();
    tex_order.sort_by_key(|t| std::cmp::Reverse(t.dds.len()));
    work.extend(tex_order.into_iter().map(Work::Tex));
    work.extend(job.meshes.iter().map(Work::Mesh));
    let results = par_map(&work, |_, w| write_blob(root, w, job.codec, &job.rewrite, fault));

    let mut out = JobOutput::default();
    for (w, r) in work.iter().zip(results) {
        let (h, n) = r?;
        if n > 0 {
            out.blobs_written += 1;
            out.bytes_written += n;
        } else {
            out.blobs_deduped += 1;
        }
        match w {
            Work::Mesh(p) => out.mesh_hashes.push((p.index, p.gen, h)),
            Work::Tex(p) => out.tex_hashes.push((p.index, p.gen, h)),
        }
    }
    drop(work);
    for &(i, _, h) in &out.mesh_hashes {
        job.doc.meshes[i].blob = h;
    }
    for &(i, _, h) in &out.tex_hashes {
        job.doc.textures[i].blob = Some(h);
    }

    // Validator: refuse to commit a structurally invalid scene.
    let problems = job.doc.validate();
    if !problems.is_empty() {
        return Err(Error::Other(format!("refusing to save an invalid scene:\n  {}", problems.join("\n  "))));
    }
    let scene_bytes = to_json_pretty_compact(&job.doc).map_err(|e| Error::Other(e.to_string()))?;

    match job.target {
        Target::Main { manifest } => {
            let mbytes = to_json_pretty_compact(&*manifest).map_err(|e| Error::Other(e.to_string()))?;
            atomic_write(&root.join(MANIFEST_FILE), &mbytes, fault)?;
            atomic_write(&root.join(SCENE_FILE), &scene_bytes, fault)?; // COMMIT
            out.bytes_written += (mbytes.len() + scene_bytes.len()) as u64;
            match write_snapshot(root, &scene_bytes, SnapshotKind::Save, fault) {
                Ok(n) => out.snapshot = Some(n),
                Err(e) => out.warnings.push(format!("history snapshot: {e}")),
            }
            prune_history(root, job.history_keep);
        }
        Target::Autosave => {
            out.snapshot = Some(write_snapshot(root, &scene_bytes, SnapshotKind::Autosave, fault)?);
            out.bytes_written += scene_bytes.len() as u64;
            prune_history(root, job.history_keep);
        }
    }
    Ok(out)
}

fn kind_suffix(k: SnapshotKind) -> &'static str {
    match k {
        SnapshotKind::Save => "save",
        SnapshotKind::Autosave => "auto",
    }
}

fn write_snapshot(root: &Path, scene_bytes: &[u8], kind: SnapshotKind, fault: &FaultInjector) -> Result<String> {
    let hist = root.join(HISTORY_DIR);
    let base = format!("{}-{}", crate::time::stamp(std::time::SystemTime::now()), kind_suffix(kind));
    let mut name = base.clone();
    let mut k = 1;
    // create_dir (not _all) is the uniqueness check: concurrent writers
    // (save + autosave thread) can never share a snapshot dir.
    loop {
        match fs::create_dir(hist.join(&name)) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                name = format!("{base}{k}");
                k += 1;
            }
            Err(e) => return Err(Error::io(hist.join(&name), e)),
        }
    }
    atomic_write(&hist.join(&name).join(SCENE_FILE), scene_bytes, fault)?;
    Ok(name)
}

/// Keep the newest `keep` snapshots of each kind; also removes dirs left
/// without a scene.json by a crash.
pub fn prune_history(root: &Path, keep: usize) {
    let hist = root.join(HISTORY_DIR);
    let Ok(rd) = fs::read_dir(&hist) else { return };
    let mut by_kind: HashMap<&'static str, Vec<String>> = HashMap::new();
    for e in rd.flatten() {
        if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        let kind = if name.ends_with("-auto") || name.contains("-auto") {
            "auto"
        } else if name.contains("-save") {
            "save"
        } else {
            continue;
        };
        if !e.path().join(SCENE_FILE).is_file() {
            // crash debris (dir created, scene.json never renamed in) - only
            // remove it if it is not brand new (a concurrent writer may be
            // about to fill it)
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|d| d.as_secs() > 60).unwrap_or(false);
            if old {
                let _ = fs::remove_dir_all(e.path());
            }
            continue;
        }
        by_kind.entry(kind).or_default().push(name);
    }
    for (_, mut names) in by_kind {
        names.sort();
        let n = names.len();
        for name in names.into_iter().take(n.saturating_sub(keep)) {
            let _ = fs::remove_dir_all(hist.join(name));
        }
    }
}

/// Remove crash-leftover temp files everywhere in the project.
pub fn clean_all_temps(root: &Path) -> usize {
    let mut n = clean_temp_files(root) + clean_temp_files(&root.join(MESH_DIR)) + clean_temp_files(&root.join(TEX_DIR));
    let hist = root.join(HISTORY_DIR);
    n += clean_temp_files(&hist);
    if let Ok(rd) = fs::read_dir(&hist) {
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                n += clean_temp_files(&e.path());
            }
        }
    }
    n
}

// ---------------------------------------------------------------- load ---

pub fn read_manifest(path: &Path) -> Result<Manifest> {
    let bytes = fs::read(path).map_err(|e| Error::io(path, e))?;
    let m: Manifest = serde_json::from_slice(&bytes).map_err(|e| Error::format(path, format!("JSON: {e}")))?;
    if m.format != PROJECT_FORMAT {
        return Err(Error::format(path, format!("format is {:?}, expected {PROJECT_FORMAT:?}", m.format)));
    }
    if m.format_version > PROJECT_FORMAT_VERSION {
        return Err(Error::TooNew { path: path.into(), found: m.format_version, supported: PROJECT_FORMAT_VERSION });
    }
    Ok(m)
}

pub fn read_doc(path: &Path) -> Result<SceneDoc> {
    let bytes = fs::read(path).map_err(|e| Error::io(path, e))?;
    // peek at the version first so a newer file gives a clear error rather
    // than a confusing field mismatch
    #[derive(serde::Deserialize)]
    struct Peek {
        format: Option<String>,
        format_version: Option<u32>,
    }
    let peek: Peek = serde_json::from_slice(&bytes).map_err(|e| Error::format(path, format!("JSON: {e}")))?;
    if peek.format.as_deref() != Some(SCENE_FORMAT) {
        return Err(Error::format(path, format!("format is {:?}, expected {SCENE_FORMAT:?}", peek.format)));
    }
    let v = peek.format_version.unwrap_or(0);
    if v > SCENE_FORMAT_VERSION {
        return Err(Error::TooNew { path: path.into(), found: v, supported: SCENE_FORMAT_VERSION });
    }
    let doc: SceneDoc = serde_json::from_slice(&bytes).map_err(|e| Error::format(path, format!("{e}")))?;
    let problems = doc.validate();
    if !problems.is_empty() {
        let shown: Vec<_> = problems.iter().take(20).cloned().collect();
        return Err(Error::format(path, format!("{} structural problem(s):\n  {}", problems.len(), shown.join("\n  "))));
    }
    Ok(doc)
}

pub struct Loaded {
    pub scene: Scene,
    pub ids: Vec<NodeId>,
    pub mesh_blobs: Vec<Option<BlobHash>>,
    pub tex_blobs: Vec<Option<BlobHash>>,
    pub problems: Vec<BlobProblem>,
    /// Meshes whose blob failed to load: their doc entry is kept verbatim so
    /// a later save does not overwrite the reference with an empty mesh.
    pub broken_meshes: HashMap<usize, MeshDoc>,
}

/// Build the scene from a validated doc, loading + verifying every blob.
pub fn load_scene(root: &Path, doc: &SceneDoc, verify: bool) -> Loaded {
    let (mut scene, ids) = doc.to_scene_shell();
    let mesh_res = par_map(&doc.meshes, |_, md| {
        let path = mesh_path(root, md.blob);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err((path, BlobProblemKind::Missing)),
            Err(e) => return Err((path, BlobProblemKind::Unreadable(e.to_string()))),
        };
        let geo = if verify {
            blob::decode_mesh_blob(&bytes, md.blob)
        } else {
            blob::unpack(&bytes).and_then(|raw| blob::decode_payload(&raw)).map_err(BlobProblemKind::Corrupt)
        }
        .map_err(|k| (path.clone(), k))?;
        if geo.positions.len() != md.vertices || geo.indices.len() != md.indices {
            return Err((
                path,
                BlobProblemKind::Corrupt(format!(
                    "blob has {} vertices / {} indices, scene.json says {} / {}",
                    geo.positions.len(),
                    geo.indices.len(),
                    md.vertices,
                    md.indices
                )),
            ));
        }
        Ok(geo)
    });
    let tex_res = par_map(&doc.textures, |_, td| {
        let Some(h) = td.blob else { return Ok(None) };
        let path = tex_path(root, h);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err((path, BlobProblemKind::Missing)),
            Err(e) => return Err((path, BlobProblemKind::Unreadable(e.to_string()))),
        };
        if let Some(sz) = td.size {
            if sz != bytes.len() as u64 {
                return Err((path, BlobProblemKind::Corrupt(format!("file is {} bytes, scene.json says {sz}", bytes.len()))));
            }
        }
        if verify {
            let actual = BlobHash::of(&bytes);
            if actual != h {
                return Err((path, BlobProblemKind::HashMismatch { actual }));
            }
        }
        Ok(Some(bytes))
    });

    let mut problems = Vec::new();
    let mut broken_meshes = HashMap::new();
    let mut mesh_blobs = Vec::with_capacity(doc.meshes.len());
    for (i, (md, r)) in doc.meshes.iter().zip(mesh_res).enumerate() {
        mesh_blobs.push(Some(md.blob));
        match r {
            Ok(g) => g.apply_to(&mut scene.meshes[i]),
            Err((path, problem)) => {
                problems.push(BlobProblem { kind: BlobKind::Mesh, index: i, name: md.name.clone(), hash: md.blob, path, problem });
                broken_meshes.insert(i, md.clone());
                // keep the shell renderable: no geometry, no submeshes
                scene.meshes[i].submeshes.clear();
            }
        }
    }
    let mut tex_blobs = Vec::with_capacity(doc.textures.len());
    for (i, (td, r)) in doc.textures.iter().zip(tex_res).enumerate() {
        tex_blobs.push(td.blob);
        match r {
            Ok(d) => scene.textures[i].dds = d,
            Err((path, problem)) => problems.push(BlobProblem {
                kind: BlobKind::Texture,
                index: i,
                name: td.name.clone(),
                hash: td.blob.unwrap(),
                path,
                problem,
            }),
        }
    }
    Loaded { scene, ids, mesh_blobs, tex_blobs, problems, broken_meshes }
}

/// Hashes referenced by a scene.json document.
pub fn doc_refs(doc: &SceneDoc, meshes: &mut HashSet<BlobHash>, textures: &mut HashSet<BlobHash>) {
    meshes.extend(doc.meshes.iter().map(|m| m.blob));
    textures.extend(doc.textures.iter().filter_map(|t| t.blob));
}
