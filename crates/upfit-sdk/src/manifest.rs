//! Add-on manifest (`addon.toml` preferred, `addon.json` accepted).
//!
//! ```toml
//! id = "ulc"                      # [a-z0-9][a-z0-9_-]{1,63}; folder name under addons/
//! name = "ULC (FiveM)"
//! version = "1.0.0"               # semver
//! authors = ["Upfit"]
//! licence = "MIT"                 # `license` accepted too
//! description = "Ultimate Lighting Controller ulc.lua builder"
//! upfit_api = "1"                 # host API major this add-on targets (string or integer)
//! entry = "main.lua"              # default main.lua
//! capabilities = ["forms", "validate", "export", "import", "preview"]
//! homepage = "https://..."        # optional
//! ```
//!
//! Unknown keys are rejected (typos would otherwise silently disable a feature).

use serde::{Deserialize, Deserializer, Serialize};

use crate::version::Version;
use crate::API_VERSION;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    #[error("manifest syntax: {0}")]
    Syntax(String),
    #[error("manifest field `{field}`: {message}")]
    Invalid { field: String, message: String },
    #[error("add-on targets host API {wanted}, this Upfit implements API 1 to {API_VERSION}")]
    Incompatible { wanted: String },
}

/// What an add-on uses; the host only calls the matching script functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    /// Declares forms (data stored in `upfit.addon.<id>`).
    Forms,
    /// `validate(ctx, data)` -> findings.
    Validate,
    /// `export(ctx, data, layout)` -> files for the package.
    Export,
    /// `import(importer_id, text, ctx)` -> form data.
    Import,
    /// `preview_states(ctx, data)` -> named model states.
    Preview,
    /// `action(id, ctx, data)` -> action result.
    Actions,
    /// `check_import(file)` -> [`crate::PermissionVerdict`].
    Permission,
    /// v2: `upfit.scene.*` read functions.
    #[serde(rename = "scene.read")]
    SceneRead,
    /// v2: `upfit.scene.*` edit functions (one undo step per action).
    #[serde(rename = "scene.edit")]
    SceneEdit,
    /// v2: `commands` + `command(id, args, node)`.
    Commands,
    /// v2: `panels` + `panel(id, state)` / `event(id, event, state)`.
    Panel,
    /// v2: `viewport(panel_id, state)`.
    Viewport,
    /// v2: `checks` + `findings()` / `fix(action, args)`.
    Findings,
    /// v2: `upfit.library.*`: list the user's Asset Library; insert from it
    /// (with `scene.edit`).
    Library,
    /// Files of `export` / `export_pack` may be scripts: without it, or without the
    /// user's consent for an installed add-on, the package leaves them out.
    #[serde(rename = "export.scripts")]
    ExportScripts,
}

impl Capability {
    pub const ALL: [Capability; 15] = [
        Capability::Forms,
        Capability::Validate,
        Capability::Export,
        Capability::Import,
        Capability::Preview,
        Capability::Actions,
        Capability::Permission,
        Capability::SceneRead,
        Capability::SceneEdit,
        Capability::Commands,
        Capability::Panel,
        Capability::Viewport,
        Capability::Findings,
        Capability::Library,
        Capability::ExportScripts,
    ];

    /// Name in `capabilities`.
    pub fn name(self) -> &'static str {
        match self {
            Capability::Forms => "forms",
            Capability::Validate => "validate",
            Capability::Export => "export",
            Capability::Import => "import",
            Capability::Preview => "preview",
            Capability::Actions => "actions",
            Capability::Permission => "permission",
            Capability::SceneRead => "scene.read",
            Capability::SceneEdit => "scene.edit",
            Capability::Commands => "commands",
            Capability::Panel => "panel",
            Capability::Viewport => "viewport",
            Capability::Findings => "findings",
            Capability::Library => "library",
            Capability::ExportScripts => "export.scripts",
        }
    }

    /// Plain words for the Add-ons window.
    pub fn describe(self) -> &'static str {
        match self {
            Capability::Forms => "Shows its own settings and stores them in your project",
            Capability::Validate => "Checks its settings and warns about problems",
            Capability::Export => "Adds its own files to the packages you build",
            Capability::Import => "Reads a settings file you pick",
            Capability::Preview => "Shows light stages on the model",
            Capability::Actions => "Has buttons that change its own settings",
            Capability::Permission => "Decides whether a model file may be opened for editing",
            Capability::SceneRead => "Reads your model: parts, bones, materials, sizes and vehicle settings",
            Capability::SceneEdit => "Changes your model: names, places, materials, vehicle settings, adding and deleting parts. Every change can be undone",
            Capability::Commands => "Adds commands to the menus",
            Capability::Panel => "Has its own panel or windows",
            Capability::Viewport => "Marks parts in the 3D view and asks you to click on parts",
            Capability::Findings => "Adds its own checks to Preflight",
            Capability::Library => "Looks through your Asset Library and puts parts from it into your model",
            Capability::ExportScripts => "Puts scripts into the packages you build. Scripts run on the game or server that gets the package",
        }
    }

    /// Host API major the capability appeared in.
    pub fn since(self) -> u32 {
        match self {
            Capability::SceneRead | Capability::SceneEdit | Capability::Commands | Capability::Panel | Capability::Viewport | Capability::Findings | Capability::Library => 2,
            _ => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default, alias = "license")]
    pub licence: String,
    #[serde(default)]
    pub description: String,
    #[serde(deserialize_with = "api_string")]
    pub upfit_api: String,
    #[serde(default = "default_entry")]
    pub entry: String,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
}

fn default_entry() -> String {
    "main.lua".into()
}

fn api_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum S {
        S(String),
        I(i64),
    }
    Ok(match S::deserialize(d)? {
        S::S(s) => s,
        S::I(i) => i.to_string(),
    })
}

fn bad(field: &str, message: impl Into<String>) -> ManifestError {
    ManifestError::Invalid { field: field.into(), message: message.into() }
}

/// `true` when `id` is a valid add-on id (also the folder name).
pub fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    (2..=64).contains(&b.len()) && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

impl Manifest {
    /// Parse `addon.toml` text (syntax only; call [`Manifest::validate`]).
    pub fn from_toml(text: &str) -> Result<Manifest, ManifestError> {
        toml::from_str(text).map_err(|e| ManifestError::Syntax(e.to_string().trim().to_string()))
    }

    /// Parse `addon.json` text (syntax only; call [`Manifest::validate`]).
    pub fn from_json(text: &str) -> Result<Manifest, ManifestError> {
        serde_json::from_str(text).map_err(|e| ManifestError::Syntax(e.to_string()))
    }

    /// Parse by file name (`addon.toml` / `addon.json`) and validate.
    pub fn parse(file_name: &str, text: &str) -> Result<Manifest, ManifestError> {
        let m = if file_name.ends_with(".json") { Self::from_json(text)? } else { Self::from_toml(text)? };
        m.validate()?;
        Ok(m)
    }

    /// Field checks + host API compatibility.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if !valid_id(&self.id) {
            return Err(bad("id", format!("`{}` must be 2-64 chars of a-z 0-9 _ - starting with a letter or digit", self.id)));
        }
        if self.name.trim().is_empty() {
            return Err(bad("name", "empty"));
        }
        if self.parsed_version().is_none() {
            return Err(bad("version", format!("`{}` is not a version (1.2.3)", self.version)));
        }
        let e = &self.entry;
        if e.is_empty() || !e.ends_with(".lua") || e.contains("..") || e.contains(':') || e.starts_with('/') || e.starts_with('\\') {
            return Err(bad("entry", format!("`{e}` must be a relative .lua path inside the add-on")));
        }
        self.api_compatible()?;
        if let Some(c) = self.capabilities.iter().find(|c| c.since() > self.api_major()) {
            return Err(bad("capabilities", format!("`{}` needs `upfit_api = {}`", c.name(), c.since())));
        }
        Ok(())
    }

    /// Host API major the add-on targets (1 when unreadable).
    pub fn api_major(&self) -> u32 {
        Version::parse(&self.upfit_api).map(|v| v.major as u32).unwrap_or(1)
    }

    pub fn parsed_version(&self) -> Option<Version> {
        Version::parse(&self.version)
    }

    /// `upfit_api` must be a major this host implements with a minor it implements: `"1"`,
    /// `"1.0"`, `"1.1"`, `"2"` are accepted, `"1.2"` / `"2.1"` / `"3"` are not.
    pub fn api_compatible(&self) -> Result<(), ManifestError> {
        match Version::parse(&self.upfit_api) {
            Some(v) if v.pre.is_empty() && (v.major == 1 && v.minor <= crate::API_MINOR as u64 || v.major == API_VERSION as u64 && v.minor <= crate::API_V2_MINOR as u64) => Ok(()),
            _ => Err(ManifestError::Incompatible { wanted: self.upfit_api.clone() }),
        }
    }

    pub fn has(&self, c: Capability) -> bool {
        self.capabilities.contains(&c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "id = \"hello\"\nname = \"Hello\"\nversion = \"0.1.0\"\nupfit_api = 1\ncapabilities = [\"forms\"]\n";

    #[test]
    fn parse_ok() {
        let m = Manifest::parse("addon.toml", OK).unwrap();
        assert_eq!(m.entry, "main.lua");
        assert_eq!(m.upfit_api, "1");
        assert!(m.has(Capability::Forms));
        let j = Manifest::parse("addon.json", &serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(j, m);
    }

    #[test]
    fn rejects() {
        assert!(matches!(Manifest::parse("addon.toml", &OK.replace("upfit_api = 1", "upfit_api = \"3\"")), Err(ManifestError::Incompatible { .. })));
        assert!(matches!(Manifest::parse("addon.toml", "id = "), Err(ManifestError::Syntax(_))));
        assert!(matches!(Manifest::parse("addon.toml", &format!("{OK}bogus = 1\n")), Err(ManifestError::Syntax(_))));
        assert!(matches!(Manifest::parse("addon.toml", &OK.replace("\"hello\"", "\"Hello World\"")), Err(ManifestError::Invalid { .. })));
        assert!(matches!(Manifest::parse("addon.toml", &OK.replace("0.1.0", "soon")), Err(ManifestError::Invalid { .. })));
        assert!(matches!(Manifest::parse("addon.toml", &format!("{OK}entry = \"../x.lua\"\n")), Err(ManifestError::Invalid { .. })));
        assert!(matches!(Manifest::parse("addon.toml", &OK.replace("[\"forms\"]", "[\"telepathy\"]")), Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn api_minor_versions() {
        for ok in ["1", "1.0", "1.1", "\"1.1.0\"", "2", "2.0"] {
            let t = OK.replace("upfit_api = 1", &format!("upfit_api = {}", if ok.starts_with('"') { ok.to_string() } else { format!("\"{ok}\"") }));
            assert!(Manifest::parse("addon.toml", &t).is_ok(), "{ok}");
        }
        for bad in ["1.2", "2.1", "3", "0.9", "1.1-beta"] {
            let t = OK.replace("upfit_api = 1", &format!("upfit_api = \"{bad}\""));
            assert!(matches!(Manifest::parse("addon.toml", &t), Err(ManifestError::Incompatible { .. })), "{bad}");
        }
    }

    #[test]
    fn v2_capabilities_need_api_2() {
        for c in Capability::ALL {
            assert_eq!(serde_json::to_value(c).unwrap(), c.name());
            assert!(!c.describe().is_empty());
            let caps = OK.replace("[\"forms\"]", &format!("[\"{}\"]", c.name()));
            let v2 = caps.replace("upfit_api = 1", "upfit_api = 2");
            assert!(Manifest::parse("addon.toml", &v2).is_ok(), "{c:?}");
            match Manifest::parse("addon.toml", &caps) {
                Ok(_) => assert_eq!(c.since(), 1),
                Err(e) => assert!(c.since() == 2 && e.to_string().contains(c.name()) && e.to_string().contains("upfit_api = 2"), "{e}"),
            }
        }
    }
}
