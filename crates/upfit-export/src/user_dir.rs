//! What is needed on every system, with or without an installed game. Also the one place that decides where Upfit's own
//! files are ([`folders`]): settings, data, cache, state.

use std::ffi::OsString;
use std::path::PathBuf;

/// Is this a system on which Upfit works with an installed GTA V: finding it, installing a package into it, starting
/// it, reading its logs? Only Windows. This is the one place that decides it for code that is not left out by
/// `cfg(windows)`. Everything about the files themselves (open, edit, export, package, check) is the same everywhere.
pub const INSTALLED_GAME: bool = cfg!(windows);

/// Marker the package builder writes into `lml/<name>/`: identifies Upfit test packages.
pub const MARKER: &str = ".upfit_package.json";

/// The systems that differ in where a program keeps its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // outside the tests only one of them is ever made
enum System {
    Windows,
    Mac,
    /// Linux and the BSDs
    Xdg,
}

const HERE: System = if cfg!(windows) {
    System::Windows
} else if cfg!(target_os = "macos") {
    System::Mac
} else {
    System::Xdg
};

/// Upfit's own folders of this user. None of them has to exist.
///
/// | | Windows | macOS | Linux |
/// |---|---|---|---|
/// | `config` | `%LOCALAPPDATA%\upfit` | `~/Library/Application Support/Upfit` | `$XDG_CONFIG_HOME/upfit`, `~/.config/upfit` |
/// | `data` | the same | the same | `$XDG_DATA_HOME/upfit`, `~/.local/share/upfit` |
/// | `cache` | the same | `~/Library/Caches/Upfit` | `$XDG_CACHE_HOME/upfit`, `~/.cache/upfit` |
/// | `state` | the same | as `config` | `$XDG_STATE_HOME/upfit`, `~/.local/state/upfit` |
///
/// `$UPFIT_CONFIG_DIR` replaces all four. Upfit writes no log unless `--log` names a file, so there is no log folder.
///
/// Sources: <https://specifications.freedesktop.org/basedir/latest/>, and Apple's "File System Programming Guide",
/// "The Library Directory Stores App-Specific Files".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folders {
    /// The user's settings, themes and workspaces.
    pub config: PathBuf,
    /// Files that belong to the user: add-ons, exported UV layouts.
    pub data: PathBuf,
    /// Can be deleted at any time.
    pub cache: PathBuf,
    /// What was open last.
    pub state: PathBuf,
}

/// Upfit's folders on this system.
pub fn folders() -> Folders {
    folders_on(HERE, &|name| std::env::var_os(name))
}

type Env<'a> = &'a dyn Fn(&str) -> Option<OsString>;

fn folders_on(system: System, env: Env<'_>) -> Folders {
    let one = |p: PathBuf| Folders { config: p.clone(), data: p.clone(), cache: p.clone(), state: p };
    if system == System::Windows {
        // exactly as in every version so far, also for the odd cases (an empty value, no LOCALAPPDATA)
        return one(match env("UPFIT_CONFIG_DIR") {
            Some(d) => PathBuf::from(d),
            None => env("LOCALAPPDATA").or_else(|| env("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("upfit"),
        });
    }
    let env = |name: &str| env(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = env("UPFIT_CONFIG_DIR") {
        return one(d);
    }
    let home = env("HOME").unwrap_or_else(|| PathBuf::from("."));
    if system == System::Mac {
        let library = home.join("Library");
        let support = library.join("Application Support").join("Upfit");
        return Folders { cache: library.join("Caches").join("Upfit"), ..one(support) };
    }
    // the specification: a path that is not absolute is ignored
    let xdg = |name: &str, usual: &str| env(name).filter(|p| p.has_root()).unwrap_or_else(|| home.join(usual)).join("upfit");
    Folders {
        config: xdg("XDG_CONFIG_HOME", ".config"),
        data: xdg("XDG_DATA_HOME", ".local/share"),
        cache: xdg("XDG_CACHE_HOME", ".cache"),
        state: xdg("XDG_STATE_HOME", ".local/state"),
    }
}

/// Upfit's per-user settings folder, [`Folders::config`].
pub fn config_dir() -> PathBuf {
    folders().config
}

/// The add-ons folder: `$UPFIT_ADDONS_DIR`, else `addons` in [`Folders::data`]. On Windows the same as
/// `upfit_addons::AddonManager::default_root`, which does not look at `$UPFIT_CONFIG_DIR`.
pub fn addons_dir() -> PathBuf {
    addons_on(HERE, &|name| std::env::var_os(name))
}

fn addons_on(system: System, env: Env<'_>) -> PathBuf {
    if let Some(d) = env("UPFIT_ADDONS_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    if system == System::Windows {
        return match env("LOCALAPPDATA") {
            Some(d) => PathBuf::from(d).join("upfit").join("addons"),
            None => env("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share/upfit/addons"),
        };
    }
    folders_on(system, env).data.join("addons")
}

/// The file with the Asset Library's settings. On Windows the same as `upfit_library::LibrarySettings::path`: it does not
/// look at `$UPFIT_CONFIG_DIR`, and there is none without `%LOCALAPPDATA%`.
pub fn library_settings_file() -> Option<PathBuf> {
    library_file_on(HERE, &|name| std::env::var_os(name))
}

fn library_file_on(system: System, env: Env<'_>) -> Option<PathBuf> {
    const NAME: &str = "library_settings.json";
    if system == System::Windows {
        return env("LOCALAPPDATA").map(|d| PathBuf::from(d).join("upfit").join(NAME));
    }
    Some(folders_on(system, env).config.join(NAME))
}

/// The Asset Library's settings of this user; the defaults when there are none.
pub fn load_library_settings() -> upfit_library::LibrarySettings {
    library_settings_file().map(|p| upfit_library::LibrarySettings::load_from(&p)).unwrap_or_default()
}

pub fn save_library_settings(settings: &upfit_library::LibrarySettings) -> upfit_library::Result<()> {
    match library_settings_file() {
        Some(p) => settings.save_to(&p),
        // says what is missing
        None => settings.save(),
    }
}

/// The user's home folder, under which `Documents` is.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(set: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        |name| set.iter().find(|(n, _)| *n == name).map(|(_, v)| OsString::from(v))
    }

    fn all(p: &str) -> Folders {
        Folders { config: p.into(), data: p.into(), cache: p.into(), state: p.into() }
    }

    /// The lines that decided it before there was one function, word for word.
    mod before {
        use super::*;

        pub fn config_dir(env: Env<'_>) -> PathBuf {
            if let Some(d) = env("UPFIT_CONFIG_DIR") {
                return PathBuf::from(d);
            }
            env("LOCALAPPDATA").or_else(|| env("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("upfit")
        }
        pub fn addons(env: Env<'_>) -> PathBuf {
            if let Some(d) = env("UPFIT_ADDONS_DIR").filter(|d| !d.is_empty()) {
                return PathBuf::from(d);
            }
            if let Some(d) = env("LOCALAPPDATA") {
                return PathBuf::from(d).join("upfit").join("addons");
            }
            env("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share/upfit/addons")
        }
        pub fn library(env: Env<'_>) -> Option<PathBuf> {
            env("LOCALAPPDATA").map(|d| PathBuf::from(d).join("upfit").join("library_settings.json"))
        }
    }

    /// Nobody's files may move: every combination of what can be set, unset or empty.
    #[test]
    fn windows_is_exactly_as_before() {
        const NAMES: [&str; 4] = ["UPFIT_CONFIG_DIR", "UPFIT_ADDONS_DIR", "LOCALAPPDATA", "HOME"];
        const VALUES: [Option<&str>; 3] = [None, Some(""), Some("C:\\some where")];
        for n in 0..3_usize.pow(4) {
            let set: Vec<(&str, &str)> = NAMES.iter().enumerate().filter_map(|(i, name)| Some((*name, VALUES[n / 3_usize.pow(i as u32) % 3]?))).collect();
            let e = env(&set);
            // compared as text: not even a separator may differ
            let text = |p: PathBuf| p.into_os_string();
            let f = folders_on(System::Windows, &e);
            assert_eq!(text(f.config.clone()), text(before::config_dir(&e)), "{set:?}");
            assert!(f.data == f.config && f.cache == f.config && f.state == f.config, "{set:?}");
            assert_eq!(text(addons_on(System::Windows, &e)), text(before::addons(&e)), "{set:?}");
            assert_eq!(library_file_on(System::Windows, &e).map(text), before::library(&e).map(text), "{set:?}");
        }
    }

    /// The library crate has its own copy of the Windows rule.
    #[cfg(windows)]
    #[test]
    fn the_library_crate_agrees() {
        assert_eq!(library_settings_file(), upfit_library::LibrarySettings::path());
    }

    #[test]
    fn mac() {
        let e = env(&[("HOME", "/Users/mason"), ("XDG_CONFIG_HOME", "/x"), ("LOCALAPPDATA", "/y")]);
        let support = "/Users/mason/Library/Application Support/Upfit";
        assert_eq!(folders_on(System::Mac, &e), Folders { cache: "/Users/mason/Library/Caches/Upfit".into(), ..all(support) });
        assert_eq!(addons_on(System::Mac, &e), PathBuf::from(support).join("addons"));
        assert_eq!(library_file_on(System::Mac, &e), Some(PathBuf::from(support).join("library_settings.json")));
    }

    #[test]
    fn linux() {
        let e = env(&[("HOME", "/home/mason"), ("XDG_CACHE_HOME", ""), ("XDG_STATE_HOME", "not/absolute")]);
        let usual = Folders {
            config: "/home/mason/.config/upfit".into(),
            data: "/home/mason/.local/share/upfit".into(),
            cache: "/home/mason/.cache/upfit".into(),
            state: "/home/mason/.local/state/upfit".into(),
        };
        assert_eq!(folders_on(System::Xdg, &e), usual);
        assert_eq!(addons_on(System::Xdg, &e), PathBuf::from("/home/mason/.local/share/upfit/addons"));
        let e = env(&[("HOME", "/home/mason"), ("XDG_CONFIG_HOME", "/c"), ("XDG_DATA_HOME", "/d"), ("XDG_CACHE_HOME", "/k"), ("XDG_STATE_HOME", "/s")]);
        assert_eq!(folders_on(System::Xdg, &e), Folders { config: "/c/upfit".into(), data: "/d/upfit".into(), cache: "/k/upfit".into(), state: "/s/upfit".into() });
    }

    #[test]
    fn the_override_replaces_everything_but_an_empty_one_does_not() {
        for system in [System::Mac, System::Xdg] {
            let e = env(&[("HOME", "/home/mason"), ("UPFIT_CONFIG_DIR", "/t")]);
            assert_eq!(folders_on(system, &e), all("/t"));
            assert_eq!(addons_on(system, &e), PathBuf::from("/t/addons"));
            let e = env(&[("HOME", "/home/mason"), ("UPFIT_CONFIG_DIR", ""), ("UPFIT_ADDONS_DIR", "/a")]);
            assert!(folders_on(system, &e).config.starts_with("/home/mason"));
            assert_eq!(addons_on(system, &e), PathBuf::from("/a"));
        }
    }
}
