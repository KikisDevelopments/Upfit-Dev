//! Which files of a pack belong to which car, by name. The metas are only listed: reading them is the caller's part.

use std::collections::HashMap;

use crate::Entry;

/// One `.yft` and the files that go with it.
#[derive(Debug)]
pub struct Vehicle<'a> {
    /// File name without `.yft`, as written in the archive.
    pub name: &'a str,
    pub yft: &'a Entry,
    /// `<name>_hi.yft`
    pub hi: Option<&'a Entry>,
    /// `<name>.ytd`. A `vehicles.meta` can name another one (`txdName`).
    pub ytd: Option<&'a Entry>,
    /// `<name>+hi.ytd`
    pub hi_ytd: Option<&'a Entry>,
}

/// The cars of an archive and the files they share.
#[derive(Debug, Default)]
pub struct Pack<'a> {
    pub vehicles: Vec<Vehicle<'a>>,
    /// Every `.meta`, wherever it lies. Which one is `vehicles.meta` is best told by the root element, not the name.
    pub metas: Vec<&'a Entry>,
    /// `setup2.xml` and `content.xml` in the root of a `dlc.rpf`.
    pub setup: Option<&'a Entry>,
    pub content: Option<&'a Entry>,
    /// Tuning parts: the `.yft` files in a `*_mods.rpf`.
    pub mod_parts: Vec<&'a Entry>,
}

pub fn find(entries: &[Entry]) -> Pack<'_> {
    let mut pack = Pack::default();
    let mut yfts = Vec::new();
    // first file of a name in one folder, and anywhere
    let mut in_folder: HashMap<(&str, String), &Entry> = HashMap::new();
    let mut anywhere: HashMap<String, &Entry> = HashMap::new();
    for e in entries.iter().filter(|e| e.is_file()) {
        let lower = e.name().to_ascii_lowercase();
        if lower.ends_with(".meta") {
            pack.metas.push(e);
        } else if e.path.eq_ignore_ascii_case("setup2.xml") {
            pack.setup = Some(e);
        } else if e.path.eq_ignore_ascii_case("content.xml") {
            pack.content = Some(e);
        }
        let model = lower.ends_with(".yft");
        if model && e.parent().to_ascii_lowercase().ends_with("_mods.rpf") {
            pack.mod_parts.push(e);
        } else if model || lower.ends_with(".ytd") {
            if model {
                yfts.push(e);
            }
            in_folder.entry((e.parent(), lower.clone())).or_insert(e);
            anywhere.entry(lower).or_insert(e);
        }
    }
    for yft in yfts {
        let name = &yft.name()[..yft.name().len() - ".yft".len()];
        let lower = name.to_ascii_lowercase();
        // a high-detail model is part of its car; without one it is listed by itself
        if lower.strip_suffix("_hi").is_some_and(|base| anywhere.contains_key(&format!("{base}.yft"))) {
            continue;
        }
        let companion = |end: &str| {
            let file = format!("{lower}{end}");
            anywhere.get(&file).map(|any| *in_folder.get(&(yft.parent(), file)).unwrap_or(any))
        };
        pack.vehicles.push(Vehicle { name, yft, hi: companion("_hi.yft"), ytd: companion(".ytd"), hi_ytd: companion("+hi.ytd") });
    }
    pack
}
