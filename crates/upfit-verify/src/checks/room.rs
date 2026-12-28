//! Too many add-on cars for the installed game. Runs when the scan holds the game folder (the one
//! with `GTA5.exe`) or the mod loader's `lml` folder (the one with its `mods.xml`). It uses loose
//! files only. `dlclist.xml` and `gameconfig.xml` are normally inside `update.rpf`, which is not
//! read; where that leaves a doubt the finding is a note, not a warning, and says so.

use std::collections::{BTreeSet, HashSet};

use super::{plural, show, Ctx};
use crate::game::{ADDON_CAR_ROOM, DLCPACKS, MODELS, STOCK_EXTRA_CARS};
use crate::{FileKind, Finding, Platform, Severity};

const ID: &str = "game.addon_cars";

pub(super) fn run(c: &mut Ctx) {
    if !c.on(ID) || c.packs.iter().all(|p| p.platform == Platform::Fivem) {
        return;
    }
    // folders as shown; `Some` game folder or only its `lml`
    let folder_of = |path: &str, name: &str| path.rsplit_once('/').filter(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(d, _)| d.to_string());
    let games: BTreeSet<String> = c.scan.entries.iter().filter_map(|e| folder_of(&e.path, "GTA5.exe")).collect();
    let loaders: BTreeSet<String> = c.of_kind(FileKind::LmlMods).into_iter().filter_map(|f| folder_of(&c.files[f].path, "mods.xml")).collect();
    let paths: Vec<String> = if games.is_empty() && loaders.is_empty() { return } else { c.scan.entries.iter().map(|e| e.path.to_lowercase()).collect() };
    for g in &games {
        judge(c, &paths, g, &format!("{}/lml", g.to_lowercase()), Some(&g.to_lowercase()));
    }
    for l in &loaders {
        let low = l.to_lowercase();
        let in_game = games.iter().any(|g| low == format!("{}/lml", g.to_lowercase()));
        if !in_game && low.rsplit('/').next() == Some("lml") {
            judge(c, &paths, l, &low, None);
        }
    }
}

/// What `lml` holds.
#[derive(Default)]
struct Loose {
    cars: BTreeSet<String>,
    /// Package that brings a `gameconfig.xml` with more room (or one that could not be read).
    raised: Option<String>,
    /// Package that brings a `gameconfig.xml` without more room, and its number.
    same: Option<(String, u32)>,
}

fn loose(c: &Ctx, paths: &[String], lml: &str) -> Loose {
    let root = format!("{lml}/");
    let off: HashSet<String> = c
        .of_kind(FileKind::LmlMods)
        .into_iter()
        .filter(|f| c.files[*f].path.to_lowercase() == format!("{lml}/mods.xml"))
        .flat_map(|f| {
            let d = c.doc(f);
            d.all().filter(|n| d.name(*n) == "Mod" && d.child_text(*n, "Enabled").is_some_and(|t| t.trim().eq_ignore_ascii_case("false"))).filter_map(|n| d.attr(n, "folder")).map(|s| s.trim().to_lowercase()).collect::<Vec<_>>()
        })
        .collect();
    // LML loads `lml/<folder>/install.xml`, not deeper ones
    let on: BTreeSet<&str> = paths.iter().filter_map(|p| p.strip_prefix(&root)?.strip_suffix("/install.xml")).filter(|n| !n.contains('/') && !off.contains(*n)).collect();
    let package = |f: usize| {
        let p = c.files[f].path.to_lowercase();
        p.strip_prefix(&root).and_then(|r| r.split_once('/')).and_then(|(n, _)| on.get(n).copied())
    };
    let mut out = Loose { cars: c.ix.cars.iter().filter(|k| !k.model.is_empty() && !MODELS.contains(k.model.as_str()) && package(k.at.file).is_some()).map(|k| k.model.clone()).collect(), ..Default::default() };
    for f in c.of_kind(FileKind::LmlInstall) {
        let Some(name) = package(f).filter(|n| c.files[f].path.to_lowercase() == format!("{root}{n}/install.xml")) else { continue };
        let d = c.doc(f);
        if !d.all().any(|n| d.text(n).to_lowercase().contains("gameconfig.xml")) {
            continue;
        }
        let room = c.of_kind(FileKind::GameConfig).into_iter().filter(|g| package(*g) == Some(name)).filter_map(|g| {
            let d = c.doc(g);
            d.all().filter(|n| d.name(*n) == "MaxExtraVehicleModelInfos").filter_map(|n| d.attr(n, "value")?.trim().parse::<u32>().ok()).max()
        });
        match room.max() {
            Some(n) if n <= STOCK_EXTRA_CARS => out.same = Some((name.to_string(), n)),
            _ => out.raised = Some(name.to_string()),
        }
    }
    out
}

/// Add-on packs in the two `dlcpacks` folders. A name in both is one pack.
fn closed_packs(paths: &[String], game: &str) -> usize {
    let roots = [format!("{game}/update/x64/dlcpacks/"), format!("{game}/mods/update/x64/dlcpacks/")];
    // the table is as old as its measurement: later packs of the game follow the same names
    let rockstar = |n: &str| DLCPACKS.contains(n) || ["patchday", "patch20", "mp20"].iter().any(|p| n.starts_with(p));
    paths.iter().filter_map(|p| roots.iter().find_map(|r| p.strip_prefix(r.as_str()))?.strip_suffix("/dlc.rpf")).filter(|n| !n.contains('/') && !rockstar(n)).collect::<BTreeSet<_>>().len()
}

fn judge(c: &mut Ctx, paths: &[String], shown: &str, lml: &str, game: Option<&str>) {
    let l = loose(c, paths, lml);
    let cars = l.cars.len();
    let packs = game.map_or(0, |g| closed_packs(paths, g));
    if cars + packs <= ADDON_CAR_ROOM {
        return;
    }
    let mut found = Vec::new();
    if cars > 0 {
        found.push(format!("{} in lml", plural(cars, "add-on car", "add-on cars")));
    }
    if packs > 0 {
        found.push(format!("{} in dlcpacks", plural(packs, "add-on pack", "add-on packs")));
    }
    let found = found.join(" and ");
    if let Some(p) = l.raised {
        c.notes.insert(format!("{shown}: {found}. The package {} changes gameconfig.xml, so Upfit cannot tell whether that is too many.", show(&p)));
        return;
    }
    // a pack only loads with a changed update.rpf, and the same archive holds gameconfig.xml
    let hidden = packs > 0 || game.is_none_or(|g| paths.iter().any(|p| p.strip_prefix(g) == Some("/mods/update/update.rpf")));

    let mut message = format!("This game has {found}. The plain game has room for about {ADDON_CAR_ROOM} add-on cars.");
    if packs > 0 {
        message += " Packs were counted, not opened: one can hold many cars, or none.";
    }
    if let Some((p, n)) = l.same {
        message += &format!(" The gameconfig.xml in {} does not make more room (MaxExtraVehicleModelInfos is {n}).", show(&p));
    }
    message += match (hidden, game) {
        (false, _) => " No bigger gameconfig.xml was found in lml.",
        (true, Some(_)) => " Upfit cannot see whether you already use a bigger gameconfig.xml: it is normally inside update.rpf, and archives are not read.",
        (true, None) => " Only the lml folder was checked, so Upfit cannot see whether you already use a bigger gameconfig.xml.",
    };
    let mut hint = "If the game does not load, install a gameconfig.xml made for your game version, or take cars out until it loads.".to_string();
    if packs > 0 {
        hint += " With many packs it also helps to put several cars into one pack; Packfile Limit Adjuster and Heap Adjuster raise two other limits.";
    }
    hint += &format!(" {ADDON_CAR_ROOM} is a rule of thumb, measured on GTA V Legacy 1.0.3889. If your game loads, nothing is wrong.");
    let info = crate::info(ID).expect("registered");
    c.out.push(Finding {
        check: info.id,
        severity: if hidden { Severity::Info } else { info.severity },
        file: format!("{shown}/"),
        line: 0,
        column: 0,
        pack: shown.rsplit('/').next().unwrap_or(shown).to_string(),
        subject: None,
        message,
        effect: "With too many the game stops or crashes while loading. The error can name the vehicles.meta of a car that has nothing wrong with it.".into(),
        hint,
        evidence: info.evidence,
        source: info.source,
        fixable: false,
        action: None,
    });
}
