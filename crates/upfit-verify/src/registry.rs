//! The check table (ids, levels and evidence) and the list of what
//! is not covered. Severities that differ from the research say why in `DEMOTED` comments.

use crate::Evidence::{High, Low, Medium};
use crate::Platform::{Both, Fivem, Sp};
use crate::Severity::{Error, Info, Warning};
use crate::{CheckInfo, Evidence, Platform, Severity};

#[allow(clippy::too_many_arguments)]
const fn c(id: &'static str, title: &'static str, level: u8, severity: Severity, platform: Platform, evidence: Evidence, has_fix: bool, source: &'static str) -> CheckInfo {
    CheckInfo { id, title, level, severity, platform, evidence, source, default_on: true, has_fix }
}

static TABLE: &[CheckInfo] = &[
    // -- level 1: the file itself
    c("file.tree_strict", "Broken tag in handling, carvariations, content, setup2 or dlclist", 1, Error, Both, High, false, "Upfit research: the game dropped such handling and carvariations files (measured in FiveM logs, serversidedev.com); broken dlclist / content.xml hang or crash loading (modworks.dev, GTAForums, gtavillage.com)"),
    c("file.tree_loose", "Broken tag in another file", 1, Warning, Both, Medium, false, "Upfit research: measured FiveM logs show the game loading most of these (serversidedev.com), other guides disagree (serversidedev.com, fivemad.com, gtahash.com)"),
    c("file.root_type", "File content does not fit its name or its data_file type", 1, Error, Both, Medium, false, "Upfit research: fivemad.com"),
    c("file.not_strict", "Not clean XML, but the game is known to load it", 1, Info, Both, Medium, false, "Upfit research: serversidedev.com: 202 of 212 malformed metas loaded"),
    c("file.encoding", "Text is not UTF-8", 1, Warning, Both, Low, false, "Upfit research: a precaution, no source; every text meta of the game is UTF-8"),
    c("file.unreadable", "File could not be checked", 1, Info, Both, High, false, "Upfit research"),
    // -- level 2: values
    c("id.kit.range_sp", "Mod kit id too high for single player", 2, Warning, Sp, High, true, "Upfit research: the table has 1024 slots, FiveM's code replaces it; gtahash.com agrees, the 5mods wiki says 32767"),
    c("id.kit.range_fivem", "Mod kit id above 65535", 2, Error, Fivem, High, true, "Upfit research: FiveM source, serversidedev.com"),
    c("id.siren.byte", "Siren id above 255", 2, Warning, Both, High, true, "Upfit research: the field is one byte (SirenSetting Limit Adjuster, forum.cfx.re)"),
    c("meta.flag", "Vehicle flag the game never uses", 2, Warning, Both, High, false, "Upfit research: 194 flags measured in 87 game files"),
    c("meta.enum", "Unknown word in a type, class, plate or wheel field", 2, Warning, Both, Medium, false, "Upfit research"),
    c("kit.enum", "Unknown mod type or bone in a mod kit", 2, Warning, Both, Medium, false, "Upfit research: gtahash.com"),
    c("meta.element", "Element name the game never uses", 2, Warning, Both, High, false, "Upfit research: a wrong name does not stop loading, it does nothing"),
    c("meta.value", "Number or true / false that cannot be read", 2, Warning, Both, High, false, "Upfit research"),
    c("meta.array", "Number list without content=", 2, Warning, Both, High, true, "Upfit research: seen in game, black paint and no livery"),
    c("meta.lod", "lodDistances is not six rising numbers", 2, Warning, Both, Medium, false, "Upfit research: always so in 1809 game entries"),
    c("meta.range", "Value far outside what the game uses", 2, Info, Both, High, false, "Upfit research: measured ranges"),
    c("meta.gamename", "gameName longer than 11 characters", 2, Info, Both, High, false, "Upfit research: a cfx developer names the field, char[12] (forum.cfx.re)"),
    c("meta.audio", "Add-on car without an engine sound", 2, Warning, Both, High, false, "Upfit research: game files + our own test"),
    c("siren.rows", "More than 20 lights in a siren setting", 2, Warning, Both, High, false, "Upfit research: SirenSetting Limit Adjuster"),
    c("kit.empty_list", "Add-on car with an empty mod kit list", 2, Info, Sp, Low, true, "Upfit research: one guide says fitting wheels with a trainer then crashes (GTAForums)"),
    c("dlclist.line", "dlclist line twice, or without the last slash", 2, Warning, Sp, Low, true, "Upfit research: modworks.dev, gtahash.com"),
    c("fx.type", "Unknown data_file type", 2, Error, Fivem, High, false, "Upfit research: the log says \"Could not add data_file ... invalid type\" (FiveM source)"),
    // -- level 3: links
    c("link.layout", "Seat layout that nothing defines", 3, Error, Both, High, false, "Upfit research: five crash threads (forum.cfx.re), serversidedev.com, 5mods wiki, fivemad.com"),
    c("id.siren.clash", "Siren id used by two packs", 3, Warning, Both, High, true, "Upfit research: SirenSetting Limit Adjuster"),
    c("id.kit.clash", "Mod kit id used by two different kits", 3, Warning, Both, High, true, "Upfit research: gtahash.com"),
    c("id.siren.game", "Siren id that belongs to the game", 3, Warning, Both, High, true, "Upfit research: the game uses 0 to 20 (measured)"),
    c("id.siren.reserved", "Siren id 255 or 65535, which nobody may use", 3, Error, Both, Medium, true, "Upfit research: SirenSetting Limit Adjuster (its readme)"),
    c("id.light.game", "Light id that belongs to the game", 3, Warning, Both, High, true, "Upfit research: measured"),
    c("link.yft", "Car without a model file", 3, Error, Both, High, false, "Upfit research: serversidedev.com, fivemad.com"),
    c("link.handling", "handlingId that nothing defines", 3, Warning, Both, High, false, "Upfit research: the log says \"returning ADDER instead\" (serversidedev.com); fivemad.com says it stops the spawn"),
    c("link.kit", "Mod kit name that nothing defines", 3, Warning, Both, Medium, false, "Upfit research: gtahash.com"),
    c("link.siren", "Siren id that nothing defines", 3, Error, Both, Medium, false, "Upfit research: forum.cfx.re"),
    c("link.light", "Light id that nothing defines", 3, Warning, Both, Medium, false, "Upfit research"),
    c("link.variation", "Car without a carvariations entry", 3, Warning, Both, Medium, false, "Upfit research"),
    c("link.txd", "Texture file that is not there", 3, Warning, Both, Medium, false, "Upfit research"),
    c("dup.model", "Same car name in two packs", 3, Warning, Both, Medium, false, "Upfit research (gtahash.com): one of the two wins"),
    c("dup.handling", "Same handling name in two packs", 3, Warning, Both, Medium, false, "Upfit research: gtahash.com"),
    c("dlc.not_enabled", "Data file that is never switched on", 3, Warning, Sp, High, false, "Upfit research: blancodagoat.dev; disabled is true in every game entry"),
    c("dlc.enable_unknown", "filesToEnable names a file that is not listed", 3, Warning, Sp, High, false, "Upfit research"),
    c("dlc.changeset", "setup2 names a change set content.xml lacks", 3, Warning, Sp, Medium, false, "Upfit research"),
    c("dlc.device", "Pack name differs between setup2 and content.xml", 3, Error, Sp, Medium, false, "Upfit research: the 5mods wiki says it crashes at load, three times; not tested by us"),
    c("dlc.file_absent", "content.xml names a file the pack lacks", 3, Info, Sp, Low, false, "Upfit research: sources disagree (blancodagoat.dev)"),
    c("dlc.dup_device", "Two packs with the same device name", 3, Warning, Sp, Medium, false, "Upfit research"),
    c("dlclist.folder", "dlclist line without a pack folder", 3, Warning, Sp, Low, false, "Upfit research: crash (modworks.dev) or harmless (GTAForums), sources disagree"),
    c("dlclist.unlisted", "Pack folder that dlclist does not name", 3, Warning, Sp, High, false, "Upfit research: gtahash.com"),
    c("fx.not_loaded", "Meta file the manifest never loads", 3, Error, Fivem, High, false, "Upfit research: fivemad.com"),
    // DEMOTED from error: 17 of 63 public resources name a layouts file they do not ship and
    // are in use; nothing is lost when the named file never existed.
    c("fx.path", "data_file names a file that is not there", 3, Warning, Fivem, Medium, false, "Upfit research: fivemad.com"),
    c("game.addon_cars", "More add-on cars than the plain game has room for", 3, Warning, Sp, Medium, false, "Upfit research: our own test on GTA V Legacy 1.0.3889 (a fourth add-on car stopped the start, a raised gameconfig.xml let ten load); gtaforums.com and crashmods.com describe the same crash with other numbers"),
    // -- level 4: add-ons
    c("dls.file", "DLS will skip this file", 4, Error, Sp, High, false, "Upfit research: DLS 2.0.0 source, Utils/Loaders.cs"),
    c("dls.version", "DLS 1 file for DLS 2, or the reverse", 4, Warning, Sp, High, false, "Upfit research: both sources"),
    c("dls.links", "DLS names something that does not exist", 4, Warning, Sp, High, false, "Upfit research: DLS 2.0.0 source, Core/DLSModel.cs"),
    c("els.file", "Broken ELS file", 4, Error, Fivem, High, false, "Upfit research: ELS-FiveM server/xml.lua (not run)"),
    c("els.name", "ELS file that fits no car, or is not listed", 4, Warning, Both, High, false, "Upfit research: gtavillage.com, gta5modsconvertor.com, ELS-FiveM code"),
    c("lspdfr.model", "Backup or duty file names a car or ped that is not installed", 4, Error, Sp, Medium, false, "Upfit research: lcpdfr.com and reddit.com posts"),
    c("lspdfr.links", "Agency, inventory, outfit, region or weapon name not found", 4, Warning, Sp, High, false, "Upfit research: LSPDFR 0.4.9 files"),
    c("ub.file", "Ultimate Backup: broken tag or the same zone twice", 4, Error, Sp, Medium, false, "Upfit research: lspdfrinfo wiki (atwiki.jp)"),
    c("pr.weapon", "Policing Redefined: empty or unknown weapon", 4, Error, Sp, Medium, false, "Upfit research: its FAQ (policing-redefined.netlify.app)"),
    c("backup.attr", "Setting that belongs to the other backup plugin", 4, Warning, Sp, High, false, "Upfit research: both plugins' shipped files"),
    c("lvc.key", "Luxart Vehicle Control: siren list that does not fit the car", 4, Warning, Fivem, High, false, "Upfit research: LVC v3 UTIL/cl_utils.lua"),
    c("ulc.config", "ULC will refuse this config", 4, Error, Fivem, High, false, "Upfit research: ULC server/s_main.lua, CheckData"),
];

/// Every check, in the order of the levels.
pub fn registry() -> &'static [CheckInfo] {
    TABLE
}

pub fn info(id: &str) -> Option<&'static CheckInfo> {
    TABLE.iter().find(|c| c.id == id)
}

/// Something worth checking that is not checked.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct NotBuilt {
    pub id: &'static str,
    pub reason: &'static str,
}

/// Checks that are not built, and file families without rules.
pub fn not_built() -> &'static [NotBuilt] {
    &[
        NotBuilt { id: "els.extra", reason: "extras named by ELS, DLS and ULC are not compared with the model: that needs reading foreign .yft files, and the model reader can still be crashed by a damaged one" },
        NotBuilt { id: "EUP", reason: "no sample files, so no rules" },
        NotBuilt { id: "Luxart SETTINGS.lua, LVC:Fleet", reason: "no rules yet; only SIRENS.lua is checked" },
        NotBuilt { id: "peds.meta", reason: "add-on peds are not read, so an unknown ped name is only a note" },
        NotBuilt { id: "sound names", reason: "no list of the game's sounds" },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sound() {
        let mut ids: Vec<_> = TABLE.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), TABLE.len(), "ids are unique");
        for c in TABLE {
            assert!((1..=4).contains(&c.level) && !c.title.is_empty() && c.source.contains("Upfit research"), "{}", c.id);
            assert!(not_built().iter().all(|n| n.id != c.id));
            // an error needs more than one claim
            assert!(c.severity != Error || c.evidence != Low, "{}", c.id);
        }
    }
}
