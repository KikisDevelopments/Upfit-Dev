//! Add-on data a part carries: `addons.json` next to `asset.json`. A file of its own,
//! so `asset.json`, the content hash and assets without add-on data stay as they were; an older
//! Upfit ignores it. The library only stores it: what it means and how it merges into a project
//! is the add-ons' business (`upfit_addons::parts`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use upfit_project::ImportReport;
use upfit_meta::vehicles::extra_bone;
use upfit_scene::{Node, NodeKind, Scene};

use crate::error::{Error, Result};
use crate::store;

pub const ADDON_DATA_FILE: &str = "addons.json";
const FORMAT: u32 = 1;
/// Largest `addons.json` (and `asset.json`) that is read or written.
pub(crate) const MAX_BYTES: u64 = 4 << 20;
/// Most add-ons one asset carries data of.
const MAX_ADDONS: usize = 256;

/// Add-on ids become property names and may become folder names.
fn check(addons: &AddonFragments) -> std::result::Result<(), String> {
    if addons.len() > MAX_ADDONS {
        return Err(format!("data of {} add-ons, more than {MAX_ADDONS}", addons.len()));
    }
    addons.keys().try_for_each(|id| crate::safe_path::safe_file_name(id).map(|_| ()).map_err(|e| format!("add-on id {e}")))
}

/// The data of one add-on, in the numbers and names of the part.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AddonFragment {
    /// Add-on name and version at save time (shown when the add-on is not installed).
    pub name: String,
    pub version: String,
    /// `{form id: {field id: value}}`, only what belongs to the part.
    pub data: Value,
    /// What of the part `data` refers to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sirens: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<String>,
}

/// Fragments by add-on id.
pub type AddonFragments = BTreeMap<String, AddonFragment>;

#[derive(Serialize, Deserialize)]
struct FileDoc {
    format: u32,
    addons: AddonFragments,
}

pub(crate) fn read(asset_dir: &Path) -> Result<AddonFragments> {
    let path = asset_dir.join(ADDON_DATA_FILE);
    if !path.is_file() {
        return Ok(Default::default());
    }
    let bad = |msg: String| Error::Format { path: path.clone(), msg };
    let mut f = std::fs::File::open(&path).map_err(|e| Error::io(&path, e))?;
    let text = crate::zipio::read_limited(&mut f, ADDON_DATA_FILE, MAX_BYTES).map_err(bad)?;
    let d: FileDoc = serde_json::from_slice(&text).map_err(|e| bad(e.to_string()))?;
    if d.format > FORMAT {
        return Err(bad(format!("format {} is newer than this Upfit ({FORMAT})", d.format)));
    }
    check(&d.addons).map_err(bad)?;
    Ok(d.addons)
}

/// Writes nothing for an empty map.
pub(crate) fn write(asset_dir: &Path, addons: &AddonFragments) -> Result<()> {
    if addons.is_empty() {
        return Ok(());
    }
    check(addons).map_err(Error::Other)?;
    let doc = FileDoc { format: FORMAT, addons: addons.clone() };
    if store::to_json_pretty(&doc)?.len() as u64 > MAX_BYTES {
        return Err(Error::Other(format!("the add-on data of this part is larger than {} MB", MAX_BYTES >> 20)));
    }
    store::write_json_atomic(&asset_dir.join(ADDON_DATA_FILE), &doc)
}

/// What an insert renumbered and renamed: from the part's own numbers and names to the project's.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PartMap {
    /// Every siren of the part.
    pub sirens: BTreeMap<u32, u32>,
    /// Every extra of the part; None = no free number, so it is no extra in this project.
    pub extras: BTreeMap<u32, Option<u32>>,
    /// Every node of the part.
    pub nodes: BTreeMap<String, String>,
}

impl PartMap {
    /// Node names as the import made them free. Real models repeat names inside a part (a mesh
    /// `extra_1` below the bone `extra_1`): the first node keeps the name unless the project has it.
    pub(crate) fn finish(mut self, target: &Scene, rep: &ImportReport) -> PartMap {
        let taken = names(target);
        for to in self.nodes.values_mut().filter(|n| taken.contains(&n.to_lowercase())) {
            if let Some(r) = rep.renamed.iter().find(|r| r.kind == "node" && r.from == *to) {
                *to = r.to.clone();
            }
        }
        self.sirens.retain(|_, to| !taken.contains(&format!("siren{to}")));
        self
    }
}

fn names(s: &Scene) -> BTreeSet<String> {
    s.nodes.iter().map(|n| n.name.to_lowercase()).collect()
}

/// Number of an extra the export makes a bone of (`upfit_export::rig`): a compound (ZModeler's
/// usual form) or a dummy. Not the dummy inside a compound, which only carries its properties and
/// often has another extra's name, and not a mesh.
pub fn extra_of(n: &Node) -> Option<u32> {
    (n.kind == NodeKind::Compound || n.lod.is_none() && matches!(n.kind, NodeKind::Dummy | NodeKind::Group)).then(|| upfit_meta::vehicles::extra_index(&n.name)).flatten()
}

/// Where the part's extras end up when nothing is renumbered.
pub(crate) fn plain_extras(target: &Scene, part: &Scene) -> BTreeMap<u32, Option<u32>> {
    let taken = names(target);
    part.nodes.iter().filter_map(|n| extra_of(n).map(|k| (k, (!taken.contains(&n.name.to_lowercase())).then_some(k)))).collect()
}

/// Renumber the part's extras that the project already has into free ones (1 to 12). Returns
/// where every extra went; one without a free number keeps its name.
pub(crate) fn shift_extras(target: &Scene, part: &mut Scene) -> BTreeMap<u32, Option<u32>> {
    let (theirs, ours) = (names(target), names(part));
    let mut free = (1..=12u32).filter(|n| !theirs.contains(&extra_bone(*n)) && !ours.contains(&extra_bone(*n)) && (*n != 10 || !theirs.contains("extra_10") && !ours.contains("extra_10"))).collect::<Vec<_>>().into_iter();
    let map: BTreeMap<u32, Option<u32>> = plain_extras(target, part).into_iter().map(|(n, to)| (n, to.or_else(|| free.next()))).collect();
    for n in &mut part.nodes {
        let Some(from) = extra_of(n) else { continue };
        if let Some(Some(to)) = map.get(&from).filter(|to| **to != Some(from)) {
            n.name = extra_bone(*to);
        }
    }
    map
}
