//! A copy of the user's settings before an update. Only copies: nothing outside the folder for updates is written, and
//! nothing is ever put back by itself.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use semver::Version;

use crate::{system, Moment};

/// Copies that are kept.
const KEEP: usize = 3;
const PREFIX: &str = "settings-";
/// Themes and workspaces are flat folders. A link that leads in a circle ends here.
const DEEPEST: usize = 6;

/// Where the settings are. The app knows it from `upfit_export::user_dir`.
#[derive(Clone, Copy, Debug)]
pub struct SettingsFiles<'a> {
    /// `config_dir()`: every `.json` file in it, and the folders `themes` and `workspaces`.
    pub config: &'a Path,
    /// `addons_dir()`: only the list, `addons.json`, not the add-ons.
    pub addons: &'a Path,
    /// `library_settings_file()`, which can be outside `config`.
    pub library: Option<&'a Path>,
}

/// Copies the settings into `<updates>/settings-<date>-before-<next>` and removes all but the newest three copies.
/// `now` is the PC's clock. After an error there is no half copy, and the update should not go on.
pub fn backup_settings(files: SettingsFiles<'_>, updates: &Path, next: &Version, now: Moment) -> io::Result<PathBuf> {
    system::updates_folder(updates).map_err(io::Error::other)?;
    let name = format!("{PREFIX}{}-before-{next}", stamp(now));
    // written under another name first, so that a copy with the right name is whole
    let part = updates.join(format!("{name}.part"));
    if part.exists() {
        std::fs::remove_dir_all(&part)?;
    }
    std::fs::create_dir(&part)?;
    let target = free(updates, &name);
    if let Err(e) = copy(files, &part).and_then(|()| system::patiently(|| std::fs::rename(&part, &target))) {
        let _ = std::fs::remove_dir_all(&part);
        return Err(e);
    }
    forget_old(updates, &target);
    Ok(target)
}

fn copy(files: SettingsFiles<'_>, to: &Path) -> io::Result<()> {
    for entry in list(files.config)? {
        let path = entry.path();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) && path.is_file() {
            std::fs::copy(&path, to.join(entry.file_name()))?;
        }
    }
    for name in ["themes", "workspaces"] {
        copy_folder(&files.config.join(name), &to.join(name), DEEPEST)?;
    }
    let addons = files.addons.join("addons.json");
    if addons.is_file() {
        std::fs::create_dir_all(to.join("addons"))?;
        std::fs::copy(addons, to.join("addons").join("addons.json"))?;
    }
    if let Some((library, name)) = files.library.filter(|l| l.is_file()).and_then(|l| Some((l, l.file_name()?))) {
        // usually it is in `config` and copied already
        if library.parent() != Some(files.config) {
            // the one Upfit reads wins over one of the same name in `config`
            std::fs::copy(library, to.join(name))?;
        }
    }
    Ok(())
}

/// Nothing when the folder is not there.
fn list(folder: &Path) -> io::Result<Vec<std::fs::DirEntry>> {
    match std::fs::read_dir(folder) {
        Ok(entries) => entries.collect(),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn copy_folder(from: &Path, to: &Path, deeper: usize) -> io::Result<()> {
    let entries = list(from)?;
    if entries.is_empty() {
        return Ok(());
    }
    if deeper == 0 {
        return Err(io::Error::other("too many folders inside each other"));
    }
    std::fs::create_dir_all(to)?;
    for entry in entries {
        let (path, to) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() {
            copy_folder(&path, &to, deeper - 1)?;
        } else {
            std::fs::copy(path, to)?;
        }
    }
    Ok(())
}

/// The name, or with a number when there was a copy in the same second.
fn free(updates: &Path, name: &str) -> PathBuf {
    let first = updates.join(name);
    let more = (2..100).map(|n| updates.join(format!("{name}-{n}")));
    std::iter::once(first.clone()).chain(more).find(|p| !p.exists()).unwrap_or(first)
}

/// Keeps `new` and the newest others. The date is in the name, so the names are in order.
fn forget_old(updates: &Path, new: &Path) {
    let mut others: Vec<PathBuf> = list(updates)
        .into_iter()
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_copy))
        .map(|e| e.path())
        .filter(|p| p != new && system::is_plain_folder(p))
        .collect();
    others.sort_unstable();
    let keep = others.len().saturating_sub(KEEP - 1);
    for old in &others[..keep] {
        let _ = std::fs::remove_dir_all(old);
    }
}

/// `settings-20270105T180000Z-before-...`, whole ones only.
fn is_copy(name: &str) -> bool {
    let shape = b"00000000T000000Z";
    let Some((stamp, _)) = name.strip_prefix(PREFIX).and_then(|rest| rest.split_once("-before-")) else { return false };
    let fits = |(b, s): (u8, &u8)| if *s == b'0' { b.is_ascii_digit() } else { b == *s };
    stamp.len() == shape.len() && stamp.bytes().zip(shape).all(fits) && !name.ends_with(".part")
}

/// `20270105T180000Z`
fn stamp(now: Moment) -> String {
    // a clock far in the future must not make the name longer
    let now = now.min(253_402_300_799);
    let (days, time) = (now / 86_400, now % 86_400);
    // Howard Hinnant, "chrono-Compatible Low-Level Date Algorithms", civil_from_days, for days after 1970
    let z = days + 719_468;
    let (era, day) = (z / 146_097, z % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let shifted = (5 * day + 2) / 153;
    let day = day - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z", time / 3600, time / 60 % 60, time % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::folder;

    const T: Moment = 1_799_172_000;

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A settings folder as Upfit makes it, with things that are not copied.
    fn config() -> PathBuf {
        let c = folder();
        for name in ["workspace.json", "recent.json", "update_check.json", "library_settings.json"] {
            write(c.join(name), name);
        }
        write(c.join("themes/mine.json"), "theme");
        write(c.join("workspaces/a.json"), "a");
        write(c.join("workspaces/b.json"), "b");
        write(c.join("addons/addons.json"), "list");
        write(c.join("addons/big/scene.bin"), "an add-on");
        write(c.join("parked/x.rpf"), "a file of the game");
        write(c.join("uv_layouts/x.png"), "picture");
        write(c.join("workspace.json.bak-0.1.0"), "old");
        c
    }

    fn all(folder: &Path) -> Vec<(String, String)> {
        fn walk(base: &Path, folder: &Path, out: &mut Vec<(String, String)>) {
            for e in list(folder).unwrap() {
                if e.path().is_dir() {
                    walk(base, &e.path(), out);
                } else {
                    let name = e.path().strip_prefix(base).unwrap().to_str().unwrap().replace('\\', "/");
                    out.push((name, std::fs::read_to_string(e.path()).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(folder, folder, &mut out);
        out.sort();
        out
    }

    fn run(config: &Path, now: Moment) -> io::Result<PathBuf> {
        let library = config.join("library_settings.json");
        let files = SettingsFiles { config, addons: &config.join("addons"), library: Some(&library) };
        backup_settings(files, &config.join("updates"), &Version::new(0, 2, 0), now)
    }

    fn copies(config: &Path) -> Vec<String> {
        let mut names: Vec<_> = list(&config.join("updates")).unwrap().iter().map(|e| e.file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn all_settings_and_nothing_else_are_copied() {
        let config = config();
        let before = all(&config);
        let copy = run(&config, T).unwrap();
        assert_eq!(copy, config.join("updates").join("settings-20270105T180000Z-before-0.2.0"));
        let names: Vec<_> = all(&copy).into_iter().map(|(n, _)| n).collect();
        let expected = [
            "addons/addons.json",
            "library_settings.json",
            "recent.json",
            "themes/mine.json",
            "update_check.json",
            "workspace.json",
            "workspaces/a.json",
            "workspaces/b.json",
        ];
        assert_eq!(names, expected);
        assert!(all(&copy).iter().all(|file| before.contains(file)), "the same contents");
        std::fs::remove_dir_all(config.join("updates")).unwrap();
        assert_eq!(all(&config), before, "the settings are as they were");
    }

    #[test]
    fn folders_elsewhere_and_missing_ones() {
        let (config, other) = (folder(), folder());
        write(config.join("library_settings.json"), "not the one in use");
        write(other.join("lib/library_settings.json"), "in use");
        write(other.join("add/addons.json"), "list");
        let library = other.join("lib/library_settings.json");
        let files = SettingsFiles { config: &config, addons: &other.join("add"), library: Some(&library) };
        let copy = backup_settings(files, &other.join("updates"), &Version::new(0, 2, 0), T).unwrap();
        assert_eq!(all(&copy), [("addons/addons.json".into(), "list".into()), ("library_settings.json".into(), "in use".into())]);
        // a user who never changed anything
        assert_eq!(all(&run(&folder().join("not there"), T).unwrap()), []);
    }

    #[test]
    fn the_newest_three_stay() {
        let config = config();
        let mine = config.join("updates").join("settings-of-mine");
        write(mine.join("x.json"), "x");
        for day in 0..5 {
            run(&config, T + day * 86_400).unwrap();
        }
        let name = |day: u32| format!("settings-202701{day:02}T180000Z-before-0.2.0");
        assert_eq!(copies(&config), [name(7), name(8), name(9), "settings-of-mine".into()]);
        // twice in one second, and then a clock that went back: the new copy is never the one that goes
        run(&config, T + 4 * 86_400).unwrap();
        assert_eq!(copies(&config), [name(8), name(9), format!("{}-2", name(9)), "settings-of-mine".into()]);
        let copy = run(&config, 0).unwrap();
        assert!(copy.ends_with("settings-19700101T000000Z-before-0.2.0") && copy.exists());
        assert_eq!(copies(&config).len(), 4);
    }

    #[test]
    fn a_failed_copy_leaves_nothing_and_removes_nothing() {
        let config = config();
        for day in 0..3 {
            run(&config, T + day * 86_400).unwrap();
        }
        let before = copies(&config);
        let mut deep = config.join("themes");
        for _ in 0..DEEPEST {
            deep.push("a");
        }
        write(deep.join("x.json"), "x");
        assert!(run(&config, T + 9 * 86_400).is_err());
        assert_eq!(copies(&config), before);
    }

    #[test]
    fn dates() {
        for (now, text) in [
            (0, "19700101T000000Z"),
            (951_782_399, "20000228T235959Z"),
            (951_782_400, "20000229T000000Z"),
            (951_868_800, "20000301T000000Z"),
            (T, "20270105T180000Z"),
            (4_107_542_400, "21000301T000000Z"),
            (u64::MAX, "99991231T235959Z"),
        ] {
            assert_eq!(stamp(now), text);
        }
    }
}
