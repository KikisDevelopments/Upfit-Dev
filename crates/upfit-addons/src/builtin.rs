//! Built-in add-ons: the repo's `addons/<id>/` folders embedded into the binary. They load
//! through exactly the same loader as user add-ons ([`crate::LoadedAddon::from_files`]).

use std::collections::BTreeMap;

/// One embedded add-on folder (`relative path -> text`).
pub struct Builtin {
    pub id: &'static str,
    /// Enabled until the user switches it off (ULC). Optional built-ins (ELS, DLS: a car uses
    /// one lighting system, not all) start disabled and are listed after the others.
    pub default_enabled: bool,
    pub files: &'static [(&'static str, &'static str)],
}

impl Builtin {
    pub fn file_map(&self) -> BTreeMap<String, String> {
        self.files.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
}

/// A one-click tool folder (`addon.toml`, `main.lua`, `lib.lua`, `README.md`).
macro_rules! tool {
    ($id:literal, $on:literal) => {
        Builtin {
            id: $id,
            default_enabled: $on,
            files: &[
                ("addon.toml", include_str!(concat!("../../../addons/", $id, "/addon.toml"))),
                ("main.lua", include_str!(concat!("../../../addons/", $id, "/main.lua"))),
                ("lib.lua", include_str!(concat!("../../../addons/", $id, "/lib.lua"))),
                ("README.md", include_str!(concat!("../../../addons/", $id, "/README.md"))),
            ],
        }
    };
}

/// All built-in add-ons.
pub const BUILTINS: &[Builtin] = &[
    Builtin {
        id: "ulc",
        default_enabled: true,
        files: &[
            ("addon.toml", include_str!("../../../addons/ulc/addon.toml")),
            ("main.lua", include_str!("../../../addons/ulc/main.lua")),
            ("gen.lua", include_str!("../../../addons/ulc/gen.lua")),
            ("README.md", include_str!("../../../addons/ulc/README.md")),
        ],
    },
    Builtin {
        id: "els",
        default_enabled: false,
        files: &[
            ("addon.toml", include_str!("../../../addons/els/addon.toml")),
            ("main.lua", include_str!("../../../addons/els/main.lua")),
            ("vcf.lua", include_str!("../../../addons/els/vcf.lua")),
            ("README.md", include_str!("../../../addons/els/README.md")),
        ],
    },
    Builtin {
        id: "dls",
        default_enabled: false,
        files: &[
            ("addon.toml", include_str!("../../../addons/dls/addon.toml")),
            ("main.lua", include_str!("../../../addons/dls/main.lua")),
            ("model.lua", include_str!("../../../addons/dls/model.lua")),
            ("import2.lua", include_str!("../../../addons/dls/import2.lua")),
            ("README.md", include_str!("../../../addons/dls/README.md")),
        ],
    },
    // one-click tools
    tool!("tool_light_flash", true),
    tool!("tool_delta_facing", true),
    tool!("tool_siren_scale", true),
    tool!("tool_siren_materials", true),
    tool!("tool_lod_rename", true),
    tool!("tool_scale_to_size", true),
    // partial: needs a texture-colour read from core
    tool!("tool_siren_colour", false),
    // wizards
    Builtin {
        id: "wizard_drawer",
        default_enabled: true,
        files: &[
            ("addon.toml", include_str!("../../../addons/wizard_drawer/addon.toml")),
            ("main.lua", include_str!("../../../addons/wizard_drawer/main.lua")),
            ("drawer.lua", include_str!("../../../addons/wizard_drawer/drawer.lua")),
            ("lib.lua", include_str!("../../../addons/wizard_drawer/lib.lua")),
            ("README.md", include_str!("../../../addons/wizard_drawer/README.md")),
        ],
    },
    Builtin {
        id: "wizard_lightbar",
        default_enabled: true,
        files: &[
            ("addon.toml", include_str!("../../../addons/wizard_lightbar/addon.toml")),
            ("main.lua", include_str!("../../../addons/wizard_lightbar/main.lua")),
            ("bar.lua", include_str!("../../../addons/wizard_lightbar/bar.lua")),
            ("flash.lua", include_str!("../../../addons/wizard_lightbar/flash.lua")),
            ("lib.lua", include_str!("../../../addons/wizard_lightbar/lib.lua")),
            ("README.md", include_str!("../../../addons/wizard_lightbar/README.md")),
        ],
    },
    Builtin {
        id: "fivem_register",
        default_enabled: false,
        files: &[
            ("addon.toml", include_str!("../../../addons/fivem_register/addon.toml")),
            ("main.lua", include_str!("../../../addons/fivem_register/main.lua")),
            ("reg.lua", include_str!("../../../addons/fivem_register/reg.lua")),
            ("write.lua", include_str!("../../../addons/fivem_register/write.lua")),
            ("README.md", include_str!("../../../addons/fivem_register/README.md")),
        ],
    },
    Builtin {
        id: "lvc",
        default_enabled: false,
        files: &[
            ("addon.toml", include_str!("../../../addons/lvc/addon.toml")),
            ("main.lua", include_str!("../../../addons/lvc/main.lua")),
            ("tones.lua", include_str!("../../../addons/lvc/tones.lua")),
            ("write.lua", include_str!("../../../addons/lvc/write.lua")),
            ("read.lua", include_str!("../../../addons/lvc/read.lua")),
            ("README.md", include_str!("../../../addons/lvc/README.md")),
        ],
    },
    Builtin {
        id: "lspdfr_backup",
        default_enabled: false,
        files: &[
            ("addon.toml", include_str!("../../../addons/lspdfr_backup/addon.toml")),
            ("main.lua", include_str!("../../../addons/lspdfr_backup/main.lua")),
            ("backup.lua", include_str!("../../../addons/lspdfr_backup/backup.lua")),
            ("guide.lua", include_str!("../../../addons/lspdfr_backup/guide.lua")),
            ("README.md", include_str!("../../../addons/lspdfr_backup/README.md")),
        ],
    },
];

/// An optional built-in (off by default, listed last).
pub fn is_optional(id: &str) -> bool {
    get(id).is_some_and(|b| !b.default_enabled)
}

pub fn get(id: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|b| b.id == id)
}
