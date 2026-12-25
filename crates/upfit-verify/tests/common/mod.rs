//! Shared by the corpus tests: where the (gitignored) reference files are, and how to skip.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use upfit_verify::reader::{parse, Doc};
use upfit_verify::{detect, text, FileKind};

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn raw(sub: &str) -> Option<PathBuf> {
    let p = repo().join("docs/dev/reports/raw").join(sub);
    if p.exists() {
        Some(p)
    } else {
        eprintln!("SKIP: {} is not on this machine (local reference files, never committed)", p.display());
        None
    }
}

pub fn weapons_dir() -> Option<PathBuf> {
    raw("verify108/weapons")
}

pub struct CorpusFile {
    /// Path inside the game, `/` separated, lower case for archive folders kept as is.
    pub path: String,
    pub disk: PathBuf,
    pub doc: Doc,
    pub kind: FileKind,
    /// CodeWalker's text export of a binary .ymt, not a file the game ships as text.
    pub exported: bool,
}

pub struct Corpus {
    pub files: Vec<CorpusFile>,
    /// Every file name in the game, lower case, `/` separated, without the user's mods folder.
    pub names: Vec<String>,
}

/// (path inside the game, file on disk) of the 841 extracted files.
pub fn corpus_index() -> Option<Vec<(String, PathBuf)>> {
    let v = raw("verify106/vanilla")?;
    let idx = std::fs::read_to_string(v.join("index.tsv")).unwrap();
    Some(
        idx.lines()
            .filter(|l| !l.starts_with('#'))
            .enumerate()
            .map(|(i, l)| {
                let p = l.split('\t').next().unwrap().replace('\\', "/");
                let name = p.rsplit('/').next().unwrap().to_ascii_lowercase();
                (p.clone(), v.join(format!("{i:04}_{name}")))
            })
            .collect(),
    )
}

pub fn game_names() -> Option<Vec<String>> {
    let v = raw("verify106/vanilla")?;
    let t = std::fs::read_to_string(v.join("allpaths.txt")).unwrap();
    Some(t.lines().map(|l| l.trim().replace('\\', "/").to_ascii_lowercase()).filter(|l| !l.starts_with("mods/")).collect())
}

pub fn corpus() -> Option<Corpus> {
    let mut files = Vec::new();
    for (path, disk) in corpus_index()? {
        let (disk, exported) = if path.ends_with(".ymt") { (disk.with_file_name(format!("{}.cw.xml", disk.file_name().unwrap().to_string_lossy())), true) } else { (disk, false) };
        let Ok(b) = std::fs::read(&disk) else { panic!("corpus file missing: {}", disk.display()) };
        let doc = parse(text::decode(b).text);
        let kind = detect(&doc);
        files.push(CorpusFile { path, disk, doc, kind, exported });
    }
    Some(Corpus { files, names: game_names()? })
}
