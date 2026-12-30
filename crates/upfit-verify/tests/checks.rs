//! One bad and one good example per check, all written by hand (no game, no third-party text).
//! `every_check_has_a_fixture` keeps the list complete.

use std::collections::BTreeSet;

use upfit_verify::{registry, verify_scan, Finding, Options, Platform, Report, Scan, Severity};

type Files<'a> = &'a [(&'a str, String)];

fn run_as(files: Files, platform: Option<Platform>) -> Report {
    let mut s = Scan::default();
    for (p, t) in files {
        if t == "-" {
            s.add_name(p);
        } else {
            s.add(p, t.clone().into_bytes());
        }
    }
    verify_scan(&s, &Options { platform, ..Default::default() })
}

fn hits<'a>(r: &'a Report, id: &str) -> Vec<&'a Finding> {
    r.findings.iter().filter(|f| f.check == id).collect()
}

fn f(p: &'static str, t: impl Into<String>) -> (&'static str, String) {
    (p, t.into())
}

// ---- small good files -------------------------------------------------------------------

fn vehicles(inner: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CVehicleModelInfo__InitDataList>\n <residentTxd>vehshare</residentTxd>\n <InitDatas>\n{inner} </InitDatas>\n <txdRelationships />\n</CVehicleModelInfo__InitDataList>\n")
}
fn car(model: &str, extra: &str) -> String {
    format!("  <Item>\n   <modelName>{model}</modelName>\n   <txdName>{model}</txdName>\n   <handlingId>{model}</handlingId>\n   <gameName>{model}</gameName>\n   <audioNameHash>police</audioNameHash>\n   <layout>LAYOUT_STANDARD</layout>\n{extra}  </Item>\n")
}
fn handling(name: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CHandlingDataMgr>\n <HandlingData>\n  <Item type=\"CHandlingData\">\n   <handlingName>{name}</handlingName>\n   <fMass value=\"1800.0\" />\n  </Item>\n </HandlingData>\n</CHandlingDataMgr>\n")
}
fn carcols(kits: &str, sirens: &str, lights: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CVehicleModelInfoVarGlobal>\n <Kits>\n{kits} </Kits>\n <Sirens>\n{sirens} </Sirens>\n <Lights>\n{lights} </Lights>\n</CVehicleModelInfoVarGlobal>\n")
}
fn kit(id: u32, name: &str, mods: &str) -> String {
    format!("  <Item>\n   <kitName>{name}</kitName>\n   <id value=\"{id}\" />\n   <kitType>MKT_SPECIAL</kitType>\n   <visibleMods>\n{mods}   </visibleMods>\n  </Item>\n")
}
fn siren(id: u32, name: &str, rows: usize) -> String {
    format!("  <Item>\n   <id value=\"{id}\" />\n   <name>{name}</name>\n   <sequencerBpm value=\"600\" />\n   <sirens>\n{}   </sirens>\n  </Item>\n", "    <Item><scaleFactor value=\"2\" /></Item>\n".repeat(rows))
}
fn light(id: u32, name: &str) -> String {
    format!("  <Item>\n   <id value=\"{id}\" />\n   <name>{name}</name>\n  </Item>\n")
}
fn variations(model: &str, kits: &str, siren: u32, light: u32) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CVehicleModelInfoVariation>\n <variationData>\n  <Item>\n   <modelName>{model}</modelName>\n   <colors>\n    <Item>\n     <indices content=\"char_array\">\n      0\n      0\n     </indices>\n    </Item>\n   </colors>\n   {kits}\n   <lightSettings value=\"{light}\" />\n   <sirenSettings value=\"{siren}\" />\n  </Item>\n </variationData>\n</CVehicleModelInfoVariation>\n")
}
fn kits_of(name: &str) -> String {
    format!("<kits>\n    <Item>{name}</Item>\n   </kits>")
}
const MANIFEST: &str = "fx_version 'cerulean'\ngame 'gta5'\nfiles { 'data/*.meta' }\ndata_file 'HANDLING_FILE' 'data/handling.meta'\ndata_file 'VEHICLE_METADATA_FILE' 'data/vehicles.meta'\ndata_file 'CARCOLS_FILE' 'data/carcols.meta'\ndata_file 'VEHICLE_VARIATION_FILE' 'data/carvariations.meta'\n";

/// A complete, correct FiveM car.
fn resource() -> Vec<(&'static str, String)> {
    vec![
        f("r/mycar/fxmanifest.lua", MANIFEST),
        f("r/mycar/data/vehicles.meta", vehicles(&car("mycar", ""))),
        f("r/mycar/data/handling.meta", handling("mycar")),
        f("r/mycar/data/carcols.meta", carcols(&kit(1010, "1010_mycar_modkit", ""), &siren(180, "mycar", 20), "")),
        f("r/mycar/data/carvariations.meta", variations("mycar", &kits_of("1010_mycar_modkit"), 180, 1)),
        f("r/mycar/stream/mycar.yft", "-"),
        f("r/mycar/stream/mycar.ytd", "-"),
    ]
}

const SETUP: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<SSetupData>\n <deviceName>dlc_mypack</deviceName>\n <datFile>content.xml</datFile>\n <nameHash>mypack</nameHash>\n <contentChangeSetGroups>\n  <Item>\n   <NameHash>GROUP_STARTUP</NameHash>\n   <ContentChangeSets>\n    <Item>mypack_autogen</Item>\n   </ContentChangeSets>\n  </Item>\n </contentChangeSetGroups>\n <type>EXTRACONTENT_COMPAT_PACK</type>\n <order value=\"9\" />\n</SSetupData>\n";
const CONTENT: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CDataFileMgr__ContentsOfDataFileXml>\n <dataFiles>\n  <Item>\n   <filename>dlc_mypack:/common/data/vehicles.meta</filename>\n   <fileType>VEHICLE_METADATA_FILE</fileType>\n   <overlay value=\"false\" />\n   <disabled value=\"true\" />\n   <persistent value=\"false\" />\n  </Item>\n </dataFiles>\n <contentChangeSets>\n  <Item>\n   <changeSetName>mypack_autogen</changeSetName>\n   <filesToEnable>\n    <Item>dlc_mypack:/common/data/vehicles.meta</Item>\n   </filesToEnable>\n  </Item>\n </contentChangeSets>\n</CDataFileMgr__ContentsOfDataFileXml>\n";
fn dlclist(lines: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<SMandatoryPacksData>\n <Paths>\n{lines} </Paths>\n</SMandatoryPacksData>\n")
}

/// A correct single-player pack that uses a game car's name.
fn dlc() -> Vec<(&'static str, String)> {
    vec![
        f("g/dlcpacks/mypack/dlc.rpf/setup2.xml", SETUP),
        f("g/dlcpacks/mypack/dlc.rpf/content.xml", CONTENT),
        f("g/dlcpacks/mypack/dlc.rpf/common/data/vehicles.meta", vehicles(&car("police", ""))),
        f("g/update.rpf/common/data/dlclist.xml", dlclist("  <Item>dlcpacks:/mypack/</Item>\n")),
    ]
}

/// A game folder with `n` add-on cars in `lml`, one package each.
fn game(n: usize) -> Vec<(&'static str, String)> {
    const CARS: [[&str; 4]; 5] = [
        ["gta/lml/a/install.xml", "gta/lml/a/data/vehicles.meta", "gta/lml/a/data/carvariations.meta", "gta/lml/a/stream/cara.yft"],
        ["gta/lml/b/install.xml", "gta/lml/b/data/vehicles.meta", "gta/lml/b/data/carvariations.meta", "gta/lml/b/stream/carb.yft"],
        ["gta/lml/C/install.xml", "gta/lml/C/data/vehicles.meta", "gta/lml/C/data/carvariations.meta", "gta/lml/C/stream/carc.yft"],
        ["gta/lml/d/install.xml", "gta/lml/d/data/vehicles.meta", "gta/lml/d/data/carvariations.meta", "gta/lml/d/stream/card.yft"],
        ["gta/lml/e/install.xml", "gta/lml/e/data/vehicles.meta", "gta/lml/e/data/carvariations.meta", "gta/lml/e/stream/care.yft"],
    ];
    let mut v = vec![f("gta/GTA5.exe", "-"), f("gta/update/update.rpf", "-"), f("gta/lml/mods.xml", mods(""))];
    for [install, meta, colours, yft] in &CARS[..n] {
        let name = yft.rsplit_once('/').unwrap().1.trim_end_matches(".yft");
        // the seat layout, handling and textures of a game car, so that nothing else is reported
        let own = car("police", "").replace("<modelName>police<", &format!("<modelName>{name}<"));
        v.extend([f(install, INSTALL), f(meta, vehicles(&own)), f(colours, variations(name, &kits_of("0_default_modkit"), 0, 1)), f(yft, "-")]);
    }
    v
}
const INSTALL: &str = "<EasyInstall>\n <Name>x</Name>\n</EasyInstall>\n";
fn mods(list: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModsManager>\n <Mods>\n{list} </Mods>\n</ModsManager>\n")
}
/// `game(n)` with a package that replaces `gameconfig.xml`.
fn with_config(n: usize, value: &str) -> Vec<(&'static str, String)> {
    let mut v = game(n);
    v.push(f("gta/lml/room/install.xml", "<EasyInstall><Replacements><Replacement><FileReplacement><GamePath>update:/common/data/gameconfig.xml</GamePath><FilePath>gameconfig.xml</FilePath></FileReplacement></Replacement></Replacements></EasyInstall>"));
    v.push(f("gta/lml/room/gameconfig.xml", format!("<fwAllConfigs><ConfigArray><Item><Config type=\"CGameConfig\"><ConfigModelInfo><MaxExtraVehicleModelInfos value=\"{value}\"/></ConfigModelInfo></Config></Item></ConfigArray></fwAllConfigs>")));
    v
}

const DLS2: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Model vehicles=\"police, police2\">\n <DefaultMode>Idle</DefaultMode>\n <Audio>\n  <AudioModes><AudioMode name=\"Wail\"><Sound>TONE</Sound></AudioMode></AudioModes>\n  <AudioControlGroups><AudioControlGroup name=\"S\" exclusive=\"true\"><AudioModes><AudioMode>Wail</AudioMode></AudioModes></AudioControlGroup></AudioControlGroups>\n </Audio>\n <Modes>\n  <Mode name=\"Idle\"><Yield enabled=\"false\" /></Mode>\n  <Mode name=\"Code3\">\n   <Extras><Extra id=\"1\" enabled=\"true\" /></Extras>\n   <SirenSettings><sequencerBpm value=\"600\" /><sirens><Item id=\"1,2\"><flash value=\"true\" /><color value=\"0xFFFF0000\" /></Item></sirens></SirenSettings>\n   <Sequences><Item id=\"leftHeadLight,3\" sequence=\"10101010101010101010101010101010\" /></Sequences>\n  </Mode>\n </Modes>\n <ControlGroups><ControlGroup name=\"L\"><Modes><Mode>Idle,Code3</Mode></Modes></ControlGroup></ControlGroups>\n</Model>\n";
const DLS1: &str = "<Model>\n <StageSettings><Stage1Enabled>true</Stage1Enabled></StageSettings>\n</Model>\n";
const ELS: &str = "<vcfroot>\n <EOVERRIDE>\n  <Extra01 IsElsControlled=\"true\" AllowEnvLight=\"true\" Color=\"RED\" OffsetX=\"0\" OffsetY=\"0\" OffsetZ=\"0\" />\n </EOVERRIDE>\n <PRML LightingFormat=\"leds\" ExtrasActiveAtLstg2=\"\"></PRML>\n</vcfroot>\n";
const AGENCY: &str = "<Agencies>\n <Agency>\n  <ScriptName>mypd</ScriptName>\n  <Inventory>patrol</Inventory>\n  <Loadout><Vehicles><Vehicle>police</Vehicle></Vehicles><Peds><Ped inventory=\"swat\">s_m_y_cop_01</Ped></Peds><Flags><Flag>SWAT</Flag></Flags></Loadout>\n </Agency>\n</Agencies>\n";
const UB: &str = "<UltimateBackup>\n <LocalPatrol>\n  <CustomRegion label=\"A\"><Zones><Zone>AIRP</Zone></Zones><VehicleSet><Vehicles><Vehicle>POLICE</Vehicle></Vehicles><Peds><Ped>S_M_Y_COP_01</Ped></Peds><HandGuns><HandGun>WEAPON_PISTOL</HandGun></HandGuns></VehicleSet></CustomRegion>\n  <CustomRegion label=\"B\"><Zones><Zone>DAVIS</Zone></Zones></CustomRegion>\n </LocalPatrol>\n</UltimateBackup>\n";
const PR: &str = "<PolicingRedefined>\n <SpecialUnit name=\"Bike\" code_2=\"true\"><LosSantosCity><VehicleDivision><Vehicles><Vehicle>POLICEB</Vehicle></Vehicles><LongGuns /><HandGuns><HandGun chance=\"100\">WEAPON_PISTOL</HandGun></HandGuns></VehicleDivision></LosSantosCity></SpecialUnit>\n</PolicingRedefined>\n";
const ULC: &str = "return {\n names = { \"police\" },\n steadyBurnConfig = { forceOn = false, useTime = false, sbExtras = {} },\n parkConfig = { usePark = false, pExtras = {}, dExtras = {} },\n hornConfig = { useHorn = false, hornExtras = {} },\n brakeConfig = { useBrakes = true, brakeExtras = { 5 } },\n buttons = { { label = 'STG 1', key = 1, color = 'red', extra = 1, requiredExtras = { 9 } }, { label = 'TKD', key = 2, extra = 2 } },\n stages = { useStages = true, stageKeys = { 1 } },\n}\n";

/// `base` with one file replaced (or added).
fn with(base: Vec<(&'static str, String)>, p: &'static str, t: impl Into<String>) -> Vec<(&'static str, String)> {
    let mut v: Vec<_> = base.into_iter().filter(|(q, _)| *q != p).collect();
    v.push((p, t.into()));
    v
}
fn edit(base: Vec<(&'static str, String)>, p: &str, from: &str, to: &str) -> Vec<(&'static str, String)> {
    base.into_iter()
        .map(|(q, t)| {
            if q == p {
                assert!(t.contains(from), "{p} has no {from}");
                (q, t.replacen(from, to, 1))
            } else {
                (q, t)
            }
        })
        .collect()
}

const VEH: &str = "r/mycar/data/vehicles.meta";
const COL: &str = "r/mycar/data/carcols.meta";
const VAR: &str = "r/mycar/data/carvariations.meta";
const HND: &str = "r/mycar/data/handling.meta";
const MAN: &str = "r/mycar/fxmanifest.lua";
const SET: &str = "g/dlcpacks/mypack/dlc.rpf/setup2.xml";
const CON: &str = "g/dlcpacks/mypack/dlc.rpf/content.xml";
const DLC: &str = "g/update.rpf/common/data/dlclist.xml";
const DVE: &str = "g/dlcpacks/mypack/dlc.rpf/common/data/vehicles.meta";

struct Case {
    id: &'static str,
    severity: Severity,
    bad: Vec<(&'static str, String)>,
    good: Vec<(&'static str, String)>,
}

/// A second resource next to [`resource`].
fn second(id_kit: u32, id_siren: u32, model: &str) -> Vec<(&'static str, String)> {
    let mut v = resource();
    v.push(f("r/other/fxmanifest.lua", MANIFEST));
    v.push(f("r/other/data/vehicles.meta", vehicles(&car(model, ""))));
    v.push(f("r/other/data/handling.meta", handling(model).replace("1800.0", "1900.0")));
    v.push(f("r/other/data/carcols.meta", carcols(&kit(id_kit, "other_modkit", ""), &siren(id_siren, "other", 3), "")));
    v.push(f("r/other/data/carvariations.meta", variations(model, &kits_of("other_modkit"), id_siren, 1)));
    v.push(("r/other/stream/othercar.yft", "-".into()));
    v.push(("r/other/stream/othercar.ytd", "-".into()));
    v
}

fn cases() -> Vec<Case> {
    use Severity::{Error, Info, Warning};
    let mut v = Vec::new();
    let mut add = |id, severity, bad, good| v.push(Case { id, severity, bad, good });
    let one = |p: &'static str, t: &str| vec![f(p, t)];

    add("file.tree_strict", Error, edit(resource(), HND, "</handlingName>", "</handlingNam>"), resource());
    add("file.tree_loose", Warning, edit(resource(), VEH, "</modelName>", "</modelNam>"), resource());
    add("file.root_type", Error, with(resource(), HND, carcols("", "", "")), resource());
    add("file.not_strict", Info, edit(resource(), VEH, " <InitDatas>", " <!-- a -- b -->\n <InitDatas>"), edit(resource(), VEH, " <InitDatas>", " <!-- a - b -->\n <InitDatas>"));
    add("id.kit.range_sp", Warning, vec![f("g/dlcpacks/a/dlc.rpf/setup2.xml", SETUP), f("g/dlcpacks/a/dlc.rpf/common/data/carcols.meta", carcols(&kit(1024, "x_modkit", ""), "", ""))], vec![f("g/dlcpacks/a/dlc.rpf/setup2.xml", SETUP), f("g/dlcpacks/a/dlc.rpf/common/data/carcols.meta", carcols(&kit(1023, "x_modkit", ""), "", ""))]);
    add("id.kit.range_fivem", Error, edit(resource(), COL, "id value=\"1010\"", "id value=\"65536\""), edit(resource(), COL, "id value=\"1010\"", "id value=\"65535\""));
    add("id.siren.byte", Warning, edit(edit(resource(), COL, "\"180\"", "\"300\""), VAR, "\"180\"", "\"300\""), edit(edit(resource(), COL, "\"180\"", "\"254\""), VAR, "\"180\"", "\"254\""));
    let flags = |w: &str| with(resource(), VEH, vehicles(&car("mycar", &format!("   <flags>{w}</flags>\n"))));
    add("meta.flag", Warning, flags("FLAG_HAS_LIVERY FLAG_IS_LAW_ENFORCEMENT"), flags("FLAG_HAS_LIVERY FLAG_LAW_ENFORCEMENT"));
    let class = |w: &str| with(resource(), VEH, vehicles(&car("mycar", &format!("   <vehicleClass>{w}</vehicleClass>\n"))));
    add("meta.enum", Warning, class("VC_EMERGENCYS"), class("VC_EMERGENCY"));
    let vmod = |t: &str| with(resource(), COL, carcols(&kit(1010, "1010_mycar_modkit", &format!("    <Item><modelName>a</modelName><type>{t}</type><bone>chassis</bone></Item>\n")), &siren(180, "mycar", 3), ""));
    add("kit.enum", Warning, vmod("VMT_ROOOF"), vmod("VMT_ROOF"));
    add("meta.element", Warning, edit(resource(), VEH, "<gameName>mycar</gameName>", "<gameNme>mycar</gameNme>"), resource());
    add("meta.value", Warning, edit(resource(), HND, "\"1800.0\"", "\"heavy\""), resource());
    add("meta.array", Warning, edit(resource(), VAR, "<indices content=\"char_array\">", "<indices>"), resource());
    let lod = |n: &str| with(resource(), VEH, vehicles(&car("mycar", &format!("   <lodDistances content=\"float_array\">\n{n}\n   </lodDistances>\n"))));
    add("meta.lod", Warning, lod("15.0\n30.0\n60.0\n40.0\n500.0\n500.0"), lod("15.0\n30.0\n60.0\n120.0\n500.0\n500.0"));
    add("meta.range", Info, edit(resource(), HND, "\"1800.0\"", "\"99000000.0\""), resource());
    add("meta.gamename", Info, edit(resource(), VEH, "<gameName>mycar", "<gameName>mycarislonger"), resource());
    add("meta.audio", Warning, edit(resource(), VEH, "<audioNameHash>police</audioNameHash>", "<audioNameHash />"), resource());
    add("siren.rows", Warning, with(resource(), COL, carcols(&kit(1010, "1010_mycar_modkit", ""), &siren(180, "mycar", 21), "")), resource());
    let sp = |kits: &str| vec![f("g/dlcpacks/a/dlc.rpf/setup2.xml", SETUP), f("g/dlcpacks/a/dlc.rpf/common/data/carvariations.meta", variations("mycar", kits, 0, 1))];
    add("kit.empty_list", Info, sp("<kits />"), sp(&kits_of("0_default_modkit")));
    add("dlclist.line", Warning, with(dlc(), DLC, dlclist("  <Item>dlcpacks:/mypack</Item>\n")), dlc());
    add("fx.type", Error, edit(resource(), MAN, "'CARCOLS_FILE'", "'CARCOL_FILE'"), resource());
    add("link.layout", Error, edit(resource(), VEH, "LAYOUT_STANDARD", "LAYOUT_MINE"), resource());
    add("id.siren.clash", Warning, second(1011, 180, "othercar"), second(1011, 181, "othercar"));
    add("id.kit.clash", Warning, second(1010, 181, "othercar"), second(1011, 181, "othercar"));
    add("id.siren.game", Warning, edit(edit(resource(), COL, "\"180\"", "\"5\""), VAR, "\"180\"", "\"5\""), resource());
    add("id.siren.reserved", Error, edit(edit(resource(), COL, "\"180\"", "\"255\""), VAR, "\"180\"", "\"255\""), edit(edit(resource(), COL, "\"180\"", "\"254\""), VAR, "\"180\"", "\"254\""));
    let lt = |id| with(resource(), COL, carcols(&kit(1010, "1010_mycar_modkit", ""), &siren(180, "mycar", 3), &light(id, "mycar")));
    add("id.light.game", Warning, lt(3), lt(230));
    add("link.yft", Error, edit(resource(), VEH, "<modelName>mycar", "<modelName>mycra"), resource());
    add("link.handling", Warning, edit(resource(), VEH, "<handlingId>mycar", "<handlingId>mycra"), resource());
    add("link.kit", Warning, edit(resource(), VAR, "1010_mycar", "1010_mycra"), resource());
    add("link.siren", Error, edit(resource(), VAR, "\"180\"", "\"181\""), resource());
    add("link.light", Warning, edit(resource(), VAR, "lightSettings value=\"1\"", "lightSettings value=\"240\""), resource());
    add("link.variation", Warning, edit(resource(), VAR, "<modelName>mycar", "<modelName>mycra"), resource());
    add("link.txd", Warning, edit(resource(), VEH, "<txdName>mycar", "<txdName>mycra"), resource());
    add("dup.model", Warning, second(1011, 181, "mycar"), second(1011, 181, "othercar"));
    add("dup.handling", Warning, second(1011, 181, "mycar"), second(1011, 181, "othercar"));
    add("dlc.not_enabled", Warning, edit(dlc(), CON, "    <Item>dlc_mypack:/common/data/vehicles.meta</Item>\n", ""), dlc());
    add("dlc.enable_unknown", Warning, edit(dlc(), CON, "<Item>dlc_mypack:/common/data/vehicles.meta</Item>", "<Item>dlc_mypack:/common/data/vehicle.meta</Item>"), dlc());
    add("dlc.changeset", Warning, edit(dlc(), SET, "mypack_autogen", "mypack_auto"), dlc());
    add("dlc.device", Error, edit(dlc(), SET, "dlc_mypack", "dlc_mypak"), dlc());
    add("dlc.file_absent", Info, dlc().into_iter().filter(|(p, _)| *p != DVE).chain([f("g/dlcpacks/mypack/dlc.rpf/common/data/handling.meta", handling("x"))]).collect(), dlc());
    let mut twin = dlc();
    twin.push(f("g/dlcpacks/other/dlc.rpf/setup2.xml", SETUP));
    twin.push(f("g/dlcpacks/other/dlc.rpf/content.xml", CONTENT));
    add("dlc.dup_device", Warning, twin, dlc());
    add("dlclist.folder", Warning, with(dlc(), DLC, dlclist("  <Item>dlcpacks:/mypack/</Item>\n  <Item>dlcpacks:/gone/</Item>\n")), dlc());
    add("dlclist.unlisted", Warning, with(dlc(), DLC, dlclist("  <Item>dlcpacks:/mpchristmas2/</Item>\n")), dlc());
    add("game.addon_cars", Warning, game(4), game(3));
    add("fx.not_loaded", Error, edit(resource(), MAN, "data_file 'HANDLING_FILE' 'data/handling.meta'\n", ""), resource());
    add("fx.path", Warning, edit(resource(), MAN, "'data/handling.meta'", "'data/handlin.meta'"), resource());

    let dls = |t: &str| one("p/plugins/DLS/a.xml", t);
    add("dls.file", Error, dls(&DLS2.replace(" vehicles=\"police, police2\"", "")), dls(DLS2));
    add("dls.version", Warning, vec![f("p/plugins/DLS/a.xml", DLS2), f("p/plugins/DLS/police3.xml", DLS1)], dls(DLS2));
    add("dls.links", Warning, dls(&DLS2.replace("Idle,Code3", "Idle,code3")), dls(DLS2));
    add("els.file", Error, one("r/ELS-FiveM/vcf/POLICE.xml", &ELS.replace(" Color=\"RED\"", "")), one("r/ELS-FiveM/vcf/POLICE.xml", ELS));
    let vcf = |l: &str| vec![f("r/ELS-FiveM/fxmanifest.lua", "fx_version 'cerulean'\n"), f("r/ELS-FiveM/vcf.lua", l), f("r/ELS-FiveM/vcf/POLICE.xml", ELS)];
    add("els.name", Warning, vcf("vcf_files = { \"POLICE\" }"), vcf("vcf_files = { \"POLICE.xml\" }"));
    let whole = |t: &str| {
        let mut v = dlc();
        v.push(f("g/lspdfr/data/custom/agency_mypd.xml", t));
        v
    };
    add("lspdfr.model", Error, whole(&AGENCY.replace(">police<", ">polcie<")), whole(AGENCY));
    add("lspdfr.links", Warning, whole(&AGENCY.replace("\"swat\"", "\"swatt\"")), whole(AGENCY));
    let ub = |t: &str| one("p/plugins/LSPDFR/UltimateBackup/CustomRegions.xml", t);
    add("ub.file", Error, ub(&UB.replace("DAVIS", "airp")), ub(UB));
    let pr = |t: &str| one("p/plugins/LSPDFR/PolicingRedefined/Backup/SpecialUnits.xml", t);
    add("pr.weapon", Error, pr(&PR.replace("WEAPON_PISTOL", "")), pr(PR));
    add("backup.attr", Warning, pr(&PR.replace("code_2", "code2")), pr(PR));
    add("ulc.config", Error, one("r/mycar/data/ulc.lua", &ULC.replace("key = 2", "key = 12")), one("r/mycar/data/ulc.lua", ULC));
    let lvc = |l: &str| one("r/lvc/SIRENS.lua", &format!("SIREN_ASSIGNMENTS = {{\n ['DEFAULT'] = {{ 1, 2, 3, 4 }},\n ['MYCAR'] = {{ {l} }},\n}}\n"));
    add("lvc.key", Warning, lvc("1, 2"), lvc("1, 2, 3"));
    v
}

#[test]
fn bad_files_are_found_and_good_ones_are_not() {
    for c in cases() {
        let bad = run_as(&c.bad, None);
        let h = hits(&bad, c.id);
        assert!(h.iter().any(|f| f.severity == c.severity), "{} not found as {:?}: {:#?}", c.id, c.severity, bad.findings);
        for f in h {
            assert!(!f.message.is_empty() && !f.effect.is_empty() && !f.hint.is_empty() && f.source.contains("Upfit research"));
        }
        let good = run_as(&c.good, None);
        assert!(good.findings.iter().all(|f| f.severity == Severity::Info), "{}: the good example is not clean: {:#?}", c.id, good.findings);
        assert!(hits(&good, c.id).is_empty(), "{}: {:#?}", c.id, hits(&good, c.id));
        assert!(!good.promise.is_empty());
    }
}

/// With the limit adjuster ids go to 65535 and a setting has 32 lights.
#[test]
fn the_siren_limit_decides_which_ids_are_right() {
    let run = |files: Files, limit: Option<&str>| {
        let mut s = Scan::default();
        for (p, t) in files {
            if t == "-" {
                s.add_name(p);
            } else {
                s.add(p, t.clone().into_bytes());
            }
        }
        verify_scan(&s, &Options { siren_limit: limit.map(|l| l.parse().unwrap()), ..Default::default() })
    };
    let with_id = |id: u32, rows: usize| edit(with(resource(), COL, carcols(&kit(1010, "1010_mycar_modkit", ""), &siren(id, "mycar", rows), "")), VAR, "\"180\"", &format!("\"{id}\""));
    let count = |r: &Report, id: &str| (hits(r, id).len(), hits(r, id).iter().filter(|f| f.fixable).count());
    let says = |r: &Report| r.notes.iter().any(|n| n.contains("Siren ids above 255 are not changed"));

    let car = with_id(1500, 32);
    // nobody said: reported, left alone, and the report says why
    let r = run(&car, None);
    assert_eq!((count(&r, "id.siren.byte"), count(&r, "siren.rows"), says(&r)), ((1, 0), (1, 0), true));
    // the plain game: as always
    let r = run(&car, Some("20"));
    assert_eq!((count(&r, "id.siren.byte"), count(&r, "siren.rows"), says(&r)), ((1, 1), (1, 0), false));
    // with the adjuster: nothing is wrong
    let r = run(&car, Some("32"));
    assert!(r.findings.iter().all(|f| f.severity == Severity::Info) && !says(&r), "{:#?}", r.findings);

    // reserved and too high ids are wrong for everybody
    for l in [None, Some("20"), Some("32")] {
        for id in [255, 65535] {
            let r = run(&with_id(id, 20), l);
            assert_eq!(count(&r, "id.siren.reserved"), (1, 1), "{id} {l:?}");
            assert!(r.counts.errors == 1 && hits(&r, "id.siren.game").is_empty(), "{id} {l:?}");
        }
        assert_eq!(count(&run(&with_id(65536, 20), l), "id.siren.byte"), (1, 1), "{l:?}");
    }
    assert_eq!(count(&run(&with_id(1500, 33), Some("32")), "siren.rows").0, 1);
    // the check switched off: no note about it either
    let mut s = Scan::default();
    s.add(COL, car.iter().find(|(p, _)| *p == COL).unwrap().1.clone().into_bytes());
    assert!(!says(&verify_scan(&s, &Options { skip: vec!["id.siren.byte".into()], ..Default::default() })));

    // 1500 and 220 are one id only without the adjuster
    let two = |a: u32, b: u32| edit(edit(second(1011, b, "othercar"), COL, "\"180\"", &format!("\"{a}\"")), VAR, "\"180\"", &format!("\"{a}\""));
    for (a, b) in [(1500, 220), (220, 1500)] {
        assert_eq!(count(&run(&two(a, b), None), "id.siren.clash"), (1, 0));
        assert_eq!(count(&run(&two(a, b), Some("20")), "id.siren.clash"), (1, 1));
        assert_eq!(count(&run(&two(a, b), Some("32")), "id.siren.clash"), (0, 0));
    }
    // a real clash stays one, and can be settled
    for l in [None, Some("20"), Some("32")] {
        assert_eq!(count(&run(&two(1500, 1500), l), "id.siren.clash"), (1, 1), "{l:?}");
    }
}

#[test]
fn every_check_has_a_fixture() {
    let have: BTreeSet<_> = cases().iter().map(|c| c.id).collect();
    // these two need bytes instead of text: see below
    let missing: Vec<_> = registry().iter().map(|c| c.id).filter(|i| !have.contains(i) && !matches!(*i, "file.encoding" | "file.unreadable")).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// One build of one car is one car: `package` writes it for LML and for FiveM.
#[test]
fn the_two_layouts_of_one_build_do_not_clash() {
    let files = |a: &'static str, am: &'static str, b: &'static str, bm: &'static str| vec![f(a, vehicles(&car("mycar", ""))), f(am, "<EasyInstall/>"), f(b, vehicles(&car("mycar", ""))), f(bm, "fx_version 'cerulean'")];
    let r = run_as(&files("out/lml/mycar/data/vehicles.meta", "out/lml/mycar/install.xml", "out/fivem/mycar/data/vehicles.meta", "out/fivem/mycar/fxmanifest.lua"), None);
    assert!(hits(&r, "dup.model").is_empty(), "{:?}", r.findings);
    // two packs of another origin still clash
    let r = run_as(&files("a/lml/mycar/data/vehicles.meta", "a/lml/mycar/install.xml", "b/fivem/mycar/data/vehicles.meta", "b/fivem/mycar/fxmanifest.lua"), None);
    assert_eq!(hits(&r, "dup.model").len(), 1);
}

#[test]
fn earlier_builds_are_left_out_and_named() {
    let d = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("verify_parked_{}", std::process::id()));
    for p in ["lml/mycar", "parked/lml_mycar_0"] {
        std::fs::create_dir_all(d.join(p).join("data")).unwrap();
        std::fs::write(d.join(p).join("install.xml"), "<EasyInstall/>").unwrap();
        std::fs::write(d.join(p).join("data/vehicles.meta"), vehicles(&car("mycar", ""))).unwrap();
    }
    let r = upfit_verify::verify(&[d.clone()], &Options::default()).unwrap();
    let text = upfit_verify::text_report(&r, Severity::Info);
    // asked for by name, it is read
    let own = upfit_verify::verify(&[d.join("parked")], &Options::default()).unwrap();
    let _ = std::fs::remove_dir_all(&d);
    assert!(hits(&r, "dup.model").is_empty() && text.contains("earlier builds that Upfit moved aside"), "{text}");
    assert!(!upfit_verify::text_report(&own, Severity::Info).contains("moved aside"));
}

/// The one finding about the installed game, and what it says about its own doubts.
fn room(files: Files) -> Option<(Severity, String)> {
    let r = run_as(files, None);
    let h = hits(&r, "game.addon_cars");
    assert!(h.len() < 2, "{h:#?}");
    h.first().map(|x| {
        assert!(x.line == 0 && x.file.ends_with('/') && x.hint.contains("rule of thumb") && !x.fixable, "{x:#?}");
        (x.severity, x.message.clone())
    })
}

#[test]
fn too_many_addon_cars_in_the_mod_loader_folder() {
    assert_eq!(room(&game(3)), None);
    let (s, m) = room(&game(4)).unwrap();
    assert!(s == Severity::Warning && m.contains("4 add-on cars in lml") && m.contains("room for about 3") && m.contains("No bigger gameconfig.xml was found"), "{m}");
    // switched off in mods.xml, whatever the letter case
    let off = "<Mod folder=\"c\"><Name>c</Name><Enabled>false</Enabled></Mod><Mod folder=\"d\"><Enabled>true</Enabled></Mod>";
    assert_eq!(room(&with(game(4), "gta/lml/mods.xml", mods(off))), None);
    // a game car is not an add-on car, one name twice is one car
    for name in ["police2", "cara"] {
        assert_eq!(room(&edit(game(4), "gta/lml/d/data/vehicles.meta", "<modelName>card<", &format!("<modelName>{name}<"))), None, "{name}");
    }
    // LML does not load a folder without install.xml
    let v: Vec<_> = game(4).into_iter().filter(|(p, _)| *p != "gta/lml/d/install.xml").collect();
    assert_eq!(room(&v), None);
    // the same cars outside an installed game: nobody knows what will be installed together
    let v: Vec<_> = game(5).into_iter().filter(|(p, _)| !p.ends_with("GTA5.exe") && !p.ends_with("mods.xml")).collect();
    assert_eq!(room(&v), None);
    // only the lml folder: the rest of the game is unknown, so a note
    let v: Vec<_> = game(4).into_iter().filter(|(p, _)| !p.ends_with("GTA5.exe")).collect();
    let (s, m) = room(&v).unwrap();
    assert!(s == Severity::Info && m.contains("Only the lml folder was checked"), "{m}");
    // files for a server are not this game
    assert!(hits(&run_as(&game(5), Some(Platform::Fivem)), "game.addon_cars").is_empty());
}

#[test]
fn a_changed_gameconfig_is_respected() {
    // more room: no finding, but the count is told
    let r = run_as(&with_config(5, "700"), None);
    assert!(hits(&r, "game.addon_cars").is_empty() && r.notes.iter().any(|n| n.contains("5 add-on cars in lml") && n.contains("room")), "{:?}", r.notes);
    // a number that cannot be read is not held against the user
    assert_eq!(room(&with_config(5, "many")), None);
    // the game's own number: still too many
    let (s, m) = room(&with_config(4, "640")).unwrap();
    assert!(s == Severity::Warning && m.contains("does not make more room") && m.contains("is 640"), "{m}");
    // the package is switched off
    assert!(room(&with(with_config(4, "700"), "gta/lml/mods.xml", mods("<Mod folder=\"room\"><Enabled>false</Enabled></Mod>"))).is_some());
    // a mods archive may hold one: a note
    let mut v = game(4);
    v.push(f("gta/mods/update/update.rpf", "-"));
    let (s, m) = room(&v).unwrap();
    assert!(s == Severity::Info && m.contains("update.rpf, which is not read"), "{m}");
}

#[test]
fn closed_packs_are_counted_but_not_judged() {
    let mut v = game(1);
    // the game's own, one that came with a later update, one in both folders, a folder without an archive
    for p in ["mpheist", "patchday99ng", "mp2031_01", "Pack1", "pack2"] {
        v.push((Box::leak(format!("gta/update/x64/dlcpacks/{p}/dlc.rpf").into_boxed_str()), "-".into()));
    }
    v.push(f("gta/mods/update/x64/dlcpacks/pack1/dlc.rpf", "-"));
    v.push(f("gta/mods/update/x64/dlcpacks/empty/readme.txt", "-"));
    assert_eq!(room(&v), None, "one car and two packs");
    v.push(f("gta/mods/update/x64/dlcpacks/pack3/dlc.rpf", "-"));
    let (s, m) = room(&v).unwrap();
    assert!(s == Severity::Info && m.contains("1 add-on car in lml and 3 add-on packs in dlcpacks") && m.contains("counted, not the cars in them"), "{m}");
}

#[test]
fn encodings_and_unreadable_files() {
    let text = vehicles(&car("police", ""));
    let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    let bom: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain(text.bytes()).collect();
    let check = |b: Vec<u8>| {
        let mut s = Scan::default();
        s.add("a/data/vehicles.meta", b);
        verify_scan(&s, &Options::default())
    };
    let r = check(utf16);
    assert_eq!(r.findings.iter().map(|f| f.check).collect::<Vec<_>>(), ["file.encoding"], "UTF-16 is read, and mentioned");
    assert!(check(bom).findings.is_empty(), "a BOM is normal");
    let r = check(b"RSC7\0\0\0\x01\x02\0\0".to_vec());
    assert_eq!(hits(&r, "file.unreadable").len(), 1);
    // archives are counted as not read, never as an error
    let mut s = Scan::default();
    s.add_name("a/dlc.rpf");
    let r = verify_scan(&s, &Options::default());
    assert!(r.findings.is_empty() && r.not_read.iter().any(|n| n.reason.contains(".rpf") && n.count == 1));
}

#[test]
fn line_and_column_point_at_the_fault() {
    let r = run_as(&edit(resource(), VEH, "<handlingId>mycar", "<handlingId>mycra"), None);
    let x = hits(&r, "link.handling")[0];
    assert_eq!((x.line, x.column, x.file.as_str()), (8, 4, VEH));
}

#[test]
fn hostile_files_end_quickly() {
    let t = std::time::Instant::now();
    let samples = [vehicles(&car("mycar", "")), handling("mycar"), carcols(&kit(1, "a", ""), &siren(3, "b", 3), ""), variations("mycar", "<kits />", 3, 1), SETUP.into(), CONTENT.into(), DLS2.into(), DLS1.into(), ELS.into(), AGENCY.into(), UB.into(), PR.into()];
    let lua = [ULC, MANIFEST];
    let mut n = 0;
    let mut one = |name: &str, b: &[u8]| {
        let mut s = Scan::default();
        s.add(name, b.to_vec());
        n += 1;
        let _ = verify_scan(&s, &Options::default());
    };
    // cut off at every 7th byte; one byte changed at every 11th
    for t in &samples {
        let b = t.as_bytes();
        for i in (0..b.len()).step_by(7) {
            one("a/vehicles.meta", &b[..i]);
        }
        for i in (0..b.len()).step_by(11) {
            for c in [b'<', b'>', b'"', b'&', 0, 0xFF] {
                let mut m = b.to_vec();
                m[i] = c;
                one("a/x.xml", &m);
            }
        }
    }
    for t in lua {
        for i in 0..t.len() {
            one("a/ulc.lua", &t.as_bytes()[..i]);
            one("a/fxmanifest.lua", &t.as_bytes()[..i]);
        }
    }
    one("a/x.xml", "<a>".repeat(400_000).as_bytes());
    one("a/x.xml", &[b'<'; 300_000]);
    one("a/x.xml", "<!DOCTYPE a [<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;\">]><a>&b;</a>".as_bytes());
    one("a/ulc.lua", format!("return {}", "{".repeat(200_000)).as_bytes());
    assert!(n > 4000 && t.elapsed().as_secs() < 60, "{n} files in {:?}", t.elapsed());
}
