//! What a file is: decided by its root element (and, for Lua, its name).

use serde::Serialize;

use crate::reader::Doc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Vehicles,
    Carcols,
    Carvariations,
    Handling,
    Layouts,
    Content,
    Setup2,
    DlcList,
    ExtraTitleUpdate,
    DlcText,
    ShopVehicle,
    ContentUnlocks,
    ModelSets,
    WeaponArchetypes,
    LmlInstall,
    LmlMods,
    GameConfig,
    Manifest,
    Dls1,
    Dls2,
    ElsVcf,
    ElsVcfList,
    LspdfrAgency,
    LspdfrBackup,
    LspdfrInventory,
    LspdfrRegions,
    LspdfrDuty,
    LspdfrOutfits,
    LspdfrPresets,
    LspdfrStations,
    UltimateBackup,
    PolicingRedefined,
    PrLoadouts,
    PrUnitNames,
    Ulc,
    Lvc,
    /// Text that no rule here covers.
    Unknown,
}

impl FileKind {
    pub fn label(self) -> &'static str {
        use FileKind::*;
        match self {
            Vehicles => "vehicles.meta",
            Carcols => "carcols.meta",
            Carvariations => "carvariations.meta",
            Handling => "handling.meta",
            Layouts => "vehiclelayouts.meta",
            Content => "content.xml",
            Setup2 => "setup2.xml",
            DlcList => "dlclist.xml",
            ExtraTitleUpdate => "extratitleupdatedata.meta",
            DlcText => "dlctext.meta",
            ShopVehicle => "shop_vehicle.meta",
            ContentUnlocks => "content unlocks",
            ModelSets => "vehicle model sets",
            WeaponArchetypes => "weapon archetypes",
            LmlInstall => "LML install.xml",
            LmlMods => "LML mods.xml",
            GameConfig => "gameconfig.xml",
            Manifest => "FiveM manifest",
            Dls1 => "DLS 1 config",
            Dls2 => "DLS 2 config",
            ElsVcf => "ELS config (VCF)",
            ElsVcfList => "ELS-FiveM vcf.lua",
            LspdfrAgency => "LSPDFR agencies",
            LspdfrBackup => "LSPDFR backup",
            LspdfrInventory => "LSPDFR inventories",
            LspdfrRegions => "LSPDFR regions",
            LspdfrDuty => "LSPDFR duty selection",
            LspdfrOutfits => "LSPDFR outfits",
            LspdfrPresets => "LSPDFR character presets",
            LspdfrStations => "LSPDFR stations",
            UltimateBackup => "Ultimate Backup",
            PolicingRedefined => "Policing Redefined backup",
            PrLoadouts => "Policing Redefined loadouts",
            PrUnitNames => "Policing Redefined unit names",
            Ulc => "ULC config",
            Lvc => "Luxart Vehicle Control SIRENS.lua",
            Unknown => "unknown file",
        }
    }
    /// Loaded by the game itself (as opposed to a plugin or script).
    pub fn is_game_meta(self) -> bool {
        use FileKind::*;
        matches!(self, Vehicles | Carcols | Carvariations | Handling | Layouts | Content | Setup2 | DlcList | ExtraTitleUpdate | DlcText | ShopVehicle | ContentUnlocks | ModelSets | WeaponArchetypes)
    }
    pub fn is_lspdfr(self) -> bool {
        use FileKind::*;
        matches!(self, LspdfrAgency | LspdfrBackup | LspdfrInventory | LspdfrRegions | LspdfrDuty | LspdfrOutfits | LspdfrPresets | LspdfrStations)
    }
}

/// Root element -> kind. The root names were measured on the game's files and on the add-ons'
/// own samples.
pub fn by_root(root: &str) -> Option<FileKind> {
    use FileKind::*;
    Some(match root {
        "CVehicleModelInfo__InitDataList" => Vehicles,
        "CVehicleModelInfoVarGlobal" => Carcols,
        "CVehicleModelInfoVariation" => Carvariations,
        "CHandlingDataMgr" => Handling,
        "CVehicleMetadataMgr" => Layouts,
        "CDataFileMgr__ContentsOfDataFileXml" => Content,
        "SSetupData" => Setup2,
        "SMandatoryPacksData" => DlcList,
        "SExtraTitleUpdateData" => ExtraTitleUpdate,
        "CExtraTextMetaFile" => DlcText,
        "ShopVehicleDataArray" => ShopVehicle,
        "SContentUnlocks" => ContentUnlocks,
        "CAmbientModelSets" => ModelSets,
        "CWeaponModelInfo__InitDataList" => WeaponArchetypes,
        "EasyInstall" => LmlInstall,
        "ModsManager" => LmlMods,
        "fwAllConfigs" => GameConfig,
        "vcfroot" => ElsVcf,
        "Agencies" => LspdfrAgency,
        "BackupUnits" => LspdfrBackup,
        "Inventories" => LspdfrInventory,
        "Regions" => LspdfrRegions,
        "Duty" => LspdfrDuty,
        "Outfits" => LspdfrOutfits,
        "Presets" => LspdfrPresets,
        "PoliceStations" => LspdfrStations,
        "UltimateBackup" => UltimateBackup,
        "PolicingRedefined" => PolicingRedefined,
        "LoadoutsRoot" => PrLoadouts,
        "CustomUnitNames" => PrUnitNames,
        _ => return None,
    })
}

/// The kind a file name promises (only the names every pack uses).
pub fn by_name(name: &str) -> Option<FileKind> {
    use FileKind::*;
    Some(match name.to_ascii_lowercase().as_str() {
        "vehicles.meta" => Vehicles,
        "carcols.meta" => Carcols,
        "carvariations.meta" => Carvariations,
        "handling.meta" => Handling,
        "vehiclelayouts.meta" => Layouts,
        "content.xml" => Content,
        "setup2.xml" => Setup2,
        "dlclist.xml" => DlcList,
        "dlctext.meta" => DlcText,
        _ => return None,
    })
}

/// Lua files worth reading.
pub fn lua_kind(name: &str, path: &str) -> Option<FileKind> {
    let n = name.to_ascii_lowercase();
    let p = path.to_ascii_lowercase();
    match n.as_str() {
        "fxmanifest.lua" | "__resource.lua" => Some(FileKind::Manifest),
        "ulc.lua" | "ulc.lua.txt" => Some(FileKind::Ulc),
        "vcf.lua" => Some(FileKind::ElsVcfList),
        // the name is only LVC's inside its own folder
        "sirens.lua" if p.contains("lvc") || p.contains("luxart") => Some(FileKind::Lvc),
        _ => None,
    }
}

/// Kind of a parsed XML file.
pub fn detect(doc: &Doc) -> FileKind {
    let Some(root) = doc.root() else { return FileKind::Unknown };
    let name = doc.name(root);
    if name == "Model" {
        // DLS 1 and 2 share the root element
        let has = |n: &str| doc.child(root, n).is_some();
        if doc.attr_span(root, "vehicles").is_some() || has("Modes") || has("Audio") || has("ControlGroups") {
            return FileKind::Dls2;
        }
        if has("StageSettings") || has("SpecialModes") || has("SoundSettings") || has("TrafficAdvisory") || has("Sirens") {
            return FileKind::Dls1;
        }
        return FileKind::Unknown;
    }
    by_root(name).unwrap_or(FileKind::Unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> FileKind {
        detect(&crate::reader::parse(s.into()))
    }

    #[test]
    fn detects() {
        assert_eq!(d("<CHandlingDataMgr/>"), FileKind::Handling);
        assert_eq!(d("<Model vehicles='a'/>"), FileKind::Dls2);
        assert_eq!(d("<Model><Modes/></Model>"), FileKind::Dls2);
        assert_eq!(d("<Model><StageSettings/></Model>"), FileKind::Dls1);
        assert_eq!(d("<Model/>"), FileKind::Unknown);
        assert_eq!(d("<html/>"), FileKind::Unknown);
        assert_eq!(d(""), FileKind::Unknown);
        assert_eq!(lua_kind("SIRENS.lua", "x/lvc/SIRENS.lua"), Some(FileKind::Lvc));
        assert_eq!(lua_kind("sirens.lua", "esx/sirens.lua"), None);
    }
}
