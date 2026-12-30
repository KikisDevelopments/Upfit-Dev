//! A single-player add-on pack (`dlc.rpf`) from a package Upfit has just built.
//!
//! The pack gets the files of the LML package as they are (a locked model stays locked) and two files that tell the game
//! what is in it:
//!
//! ```text
//! dlc/<name>/README.md, CREDITS.txt
//! dlc/<name>/dlcpacks/<name>/dlc.rpf
//!     content.xml, setup2.xml
//!     data/*.meta
//!     x64/data/lang/<language>dlc.rpf/global.gxt2   the car's name, if the project has one; with data/dlctext.meta
//!     x64/vehicles.rpf              the car
//!     x64/vehiclemods/<name>_mods.rpf   parts of its mod kits, if it has any
//! ```
//!
//! Where the layout comes from: the structure of an add-on pack that is in use, the statistics over the game's
//! own packs, and two public guides: "How to create a own DLC" (gtaforums.com, topic 870069) and "Using DLC
//! Packs with Custom Textures" (wiki.rage.mp).
//! Tried in story mode on one PC: the packs loaded and the cars spawned.
//! No other PC, not online, not FiveM.
//!
//! The name is placed the way the game's own packs do it: `dlctext.meta`, listed as `TEXTFILE_METAFILE`, says that
//! the pack has a global text file, and the game finds the archive of its language by its fixed path, so the archives are not
//! listed. Tried in story mode on one PC: the game showed the name.

use std::path::{Path, PathBuf};

use upfit_library::safe_path::{contained_join, safe_model_name};
use upfit_meta::template::{CARCOLS, CARVARIATIONS, HANDLING, VEHICLES};
use crate::names::DisplayNames;
use upfit_rpf::{ArchiveWriter, Content, Store};
pub use upfit_rpf::Existing;

/// Said wherever a pack is offered or made.
pub const TRIED: &str = "Tried in story mode on one PC: the packs loaded and the cars spawned.";

/// What was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DlcReport {
    pub path: PathBuf,
    pub bytes: u64,
    pub files: usize,
    pub notes: Vec<String>,
}

/// Where the pack of the car `name` goes below the output folder.
pub fn target(out_dir: &Path, name: &str) -> Result<PathBuf, String> {
    let name = safe_model_name(name)?;
    Ok(contained_join(&out_dir.join("dlc"), name)?.join("dlcpacks").join(name).join("dlc.rpf"))
}

/// The languages of the game. The newer half of its own packs has all 13, the older half lacks `chinesesimp`.
pub const LANGUAGES: [&str; 13] = ["american", "chinese", "chinesesimp", "french", "german", "italian", "japanese", "korean", "mexican", "polish", "portuguese", "russian", "spanish"];

const DLCTEXT: &str = "data/dlctext.meta";

/// Tells the game that the pack has a `global.gxt2`.
const DLCTEXT_META: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<CExtraTextMetaFile>
  <hasGlobalTextFile value=\"true\" />
  <hasAdditionalText value=\"false\" />
  <isTitleUpdate value=\"false\" />
</CExtraTextMetaFile>
";

fn device(name: &str) -> String {
    format!("dlc_{name}")
}

/// Tells the game that the pack exists and which change set to switch on when it starts.
pub fn setup2_xml(name: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<SSetupData>
  <deviceName>{}</deviceName>
  <datFile>content.xml</datFile>
  <timeStamp>00/00/0000 00:00:00</timeStamp>
  <nameHash>{name}</nameHash>
  <contentChangeSetGroups>
    <Item>
      <NameHash>GROUP_STARTUP</NameHash>
      <ContentChangeSets>
        <Item>{name}_AUTOGEN</Item>
      </ContentChangeSets>
    </Item>
  </contentChangeSetGroups>
  <type>EXTRACONTENT_COMPAT_PACK</type>
  <order value=\"9\" />
</SSetupData>
",
        device(name)
    )
}

/// Lists the files to load: `(path in the pack, type)`. `x64` is written the way the game writes it.
pub fn content_xml(name: &str, files: &[(String, &str)]) -> String {
    let at = |path: &str| format!("{}:/{}", device(name), path.strip_prefix("x64/").map_or(path.to_owned(), |p| format!("%PLATFORM%/{p}")));
    let mut data = String::new();
    let mut enable = String::new();
    for (path, kind) in files {
        data += &format!(
            "    <Item>
      <filename>{}</filename>
      <fileType>{kind}</fileType>
      <overlay value=\"true\" />
      <disabled value=\"true\" />
      <persistent value=\"true\" />
    </Item>
",
            at(path)
        );
        enable += &format!("        <Item>{}</Item>\n", at(path));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<CDataFileMgr__ContentsOfDataFileXml>
  <disabledFiles />
  <includedXmlFiles />
  <includedDataFiles />
  <dataFiles>
{data}  </dataFiles>
  <contentChangeSets>
    <Item>
      <changeSetName>{name}_AUTOGEN</changeSetName>
      <filesToDisable />
      <filesToEnable>
{enable}      </filesToEnable>
      <txdToLoad />
      <txdToUnload />
      <residentResources />
      <unregisterResources />
    </Item>
  </contentChangeSets>
  <patchFiles />
</CDataFileMgr__ContentsOfDataFileXml>
"
    )
}

fn readme(name: &str) -> String {
    format!(
        "# {name}, add-on pack

{TRIED} Use a copy of the game that you can restore.

This pack needs a game that loads changed files from its `mods` folder. OpenIV sets that up.

1. Copy the folder `dlcpacks/{name}` into `Grand Theft Auto V/mods/update/x64/dlcpacks/`.
2. In `mods/update/update.rpf`, open `common/data/dlclist.xml` and add this line to the others in `<Paths>`:

       <Item>dlcpacks:/{name}/</Item>

3. Start the game and spawn `{name}` by its model name.

Do not install the car as a pack and in the `lml` folder at the same time.
"
    )
}

fn kind_of(file: &str) -> Option<&'static str> {
    Some(match file {
        VEHICLES => "VEHICLE_METADATA_FILE",
        HANDLING => "HANDLING_FILE",
        CARVARIATIONS => "VEHICLE_VARIATION_FILE",
        CARCOLS => "CARCOLS_FILE",
        _ => return None,
    })
}

fn names_in(dir: &Path) -> Result<Vec<String>, String> {
    let e = |e: std::io::Error| format!("{}: {e}", dir.display());
    let mut v = vec![];
    for f in std::fs::read_dir(dir).map_err(e)? {
        v.push(f.map_err(e)?.file_name().to_string_lossy().into_owned());
    }
    v.sort();
    Ok(v)
}

/// Build the pack of the car `name` from its finished LML package. `mod_parts` = files in its `stream` folder that belong to
/// mod kits; `names` = the project's display name and make, written for every language of the game. An existing pack is only replaced when `existing` says so, and then in one step after the new one was read back.
pub fn build(lml_dir: &Path, out_dir: &Path, name: &str, mod_parts: &[String], names: Option<&DisplayNames>, existing: Existing) -> Result<DlcReport, String> {
    let path = target(out_dir, name)?;
    let mut w = ArchiveWriter::new();
    let mut listed: Vec<(String, &str)> = vec![];
    let mut notes = vec![];
    let mut add = |path: &str, content| w.add(path, content, Store::Auto).map_err(|e| e.to_string());
    let mut metas = names_in(&lml_dir.join("data"))?;
    // in the order of the pack that is in use
    metas.sort_by_key(|f| [HANDLING, VEHICLES, CARCOLS, CARVARIATIONS].iter().position(|k| k == f));
    for f in metas {
        let Some(kind) = kind_of(&f) else {
            notes.push(format!("data/{f} is not in the pack: Upfit does not know how a pack lists it"));
            continue;
        };
        let to = format!("data/{f}");
        add(&to, Content::File(lml_dir.join("data").join(&f)))?;
        listed.push((to, kind));
    }
    let texts = match names {
        Some(n) => {
            let vehicles = std::fs::read_to_string(lml_dir.join("data").join(VEHICLES)).map_err(|e| format!("{VEHICLES}: {e}"))?;
            crate::names::plan(&vehicles, name, n).entries
        }
        None => vec![],
    };
    if !texts.is_empty() {
        add(DLCTEXT, Content::Bytes(DLCTEXT_META.into()))?;
        listed.push((DLCTEXT.into(), "TEXTFILE_METAFILE"));
        let table = crate::gxt2::write(&texts);
        for l in LANGUAGES {
            add(&format!("x64/data/lang/{l}dlc.rpf/global.gxt2"), Content::Bytes(table.clone()))?;
        }
        let shown: Vec<String> = texts.iter().map(|(k, t)| format!("{k} is shown as \"{t}\"")).collect();
        notes.push(format!("names in the pack, the same for every language: {}. Tried in story mode on one PC: the game showed the name", shown.join(", ")));
    }
    let mods = format!("x64/vehiclemods/{name}_mods.rpf");
    let mut archives = vec![];
    for f in names_in(&lml_dir.join("stream"))? {
        let archive = if mod_parts.iter().any(|m| m.eq_ignore_ascii_case(&f)) { &mods[..] } else { "x64/vehicles.rpf" };
        add(&format!("{archive}/{f}"), Content::File(lml_dir.join("stream").join(&f)))?;
        if !archives.contains(&archive) {
            archives.push(archive);
        }
    }
    archives.sort_by_key(|a| *a == mods);
    listed.extend(archives.iter().map(|a| (a.to_string(), "RPF_FILE")));
    add("content.xml", Content::Bytes(content_xml(name, &listed).into_bytes()))?;
    add("setup2.xml", Content::Bytes(setup2_xml(name).into_bytes()))?;

    let known = ["stream", "data", "install.xml", "README.md", "CREDITS.txt", crate::game::MARKER];
    let more: Vec<String> = names_in(lml_dir)?.into_iter().filter(|n| !known.contains(&n.as_str())).collect();
    if !more.is_empty() {
        notes.push(format!("files of add-ons are not in the pack: {}", more.join(", ")));
    }
    if names.is_none_or(|n| n.display.is_empty()) {
        notes.push("the project has no display name, so the game may show none for the car. It is set on the Meta tab".into());
    }

    let folder = path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let done = w.write_to(&path, existing).map_err(|e| e.to_string())?;
    let top = contained_join(&out_dir.join("dlc"), name)?;
    std::fs::write(top.join("README.md"), readme(name)).map_err(|e| e.to_string())?;
    std::fs::copy(lml_dir.join("CREDITS.txt"), top.join("CREDITS.txt")).map_err(|e| format!("CREDITS.txt: {e}"))?;
    Ok(DlcReport { path, bytes: done.bytes, files: done.files, notes })
}
