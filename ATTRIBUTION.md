# Attribution

What this repository contains or builds on that did not start here. Upfit's own licences are in [LICENSING.md](LICENSING.md).

## In the programs

| What | Author and source | Licence |
|---|---|---|
| Barlow 1.408, three weights, in `apps/upfit-app/assets/fonts/`. Changed: its equal-width digits are the default ones (`tools/fonts/make_fonts.py`) | The Barlow Project Authors, [jpt/barlow](https://github.com/jpt/barlow) | SIL Open Font License 1.1, [text](apps/upfit-app/assets/fonts/OFL-Barlow.txt) |
| Cascadia Mono Regular 2407.24, unchanged, in `apps/upfit-app/assets/fonts/` | Microsoft Corporation, [microsoft/cascadia-code](https://github.com/microsoft/cascadia-code) | SIL Open Font License 1.1, [text](apps/upfit-app/assets/fonts/OFL-Cascadia.txt) |
| Inter, two weights, for letters that Barlow does not have, in `apps/upfit-app/assets/fonts/` | The Inter Project Authors, [rsms/inter](https://github.com/rsms/inter) | SIL Open Font License 1.1, [text](apps/upfit-app/assets/fonts/OFL.txt) |
| egui's fallback fonts: Hack, Noto Emoji, emoji-icon-font, Ubuntu Light, egui's own icons | Through the `epaint_default_fonts` crate, which holds the licence texts | MIT, OFL 1.1, Ubuntu Font Licence 1.0 |
| Lua 5.4, C code | Lua.org, PUC-Rio, through the `mlua` crate | MIT |
| `crates/upfit-addons/src/pattern.rs`, a Rust version of Lua's pattern matcher (`lstrlib.c`) | Copyright (C) 1994-2024 Lua.org, PUC-Rio | MIT |
| meshoptimizer, C++ code, for detail levels | Arseny Kapoulkine, through the `meshopt` crate | MIT |
| [egui](https://github.com/emilk/egui) and [wgpu](https://github.com/gfx-rs/wgpu), which draw the app | Their authors | MIT or Apache-2.0 |

The other Rust libraries are listed in `Cargo.lock`. The licences they declare were read for the Windows build on 2026-12-23:
MIT, Apache-2.0, BSD, ISC, Zlib, BSL-1.0, Unicode-3.0, CC0 and similar.

The command icons in `assets/icons/` and the logos in `assets/brand/` were made for Upfit.

## Taken from the game's own files

Eight files are content of Grand Theft Auto V, unchanged or in another format. They belong to Rockstar Games, are included for
interoperability, and are not covered by the licences of this repository: [LICENSING.md](LICENSING.md#game-data).

| Path | What |
|---|---|
| `crates/upfit-meta/data/vanilla_carcols.meta` | Siren and light settings |
| `crates/upfit-meta/data/vanilla_carcols_dlc.meta` | Siren settings of vehicles from updates of GTA Online |
| `crates/upfit-meta/data/police/` (four files) | The entries of the police car |
| `crates/upfit-meta/data/vanilla_colors.json` | Vehicle colours |
| `crates/upfit-export/data/vehicle_templates.json` | Default values and shader headers of the vehicles |

## Data measured from the game

These files hold names, ids, counts and value ranges read from an installed copy of GTA V. They hold no models or textures.
Grand Theft Auto V belongs to Rockstar Games.

| Path | What | Made by |
|---|---|---|
| `crates/upfit-rage/data/shader_rules.json` | Shader parameters and their value ranges | `examples/shader_catalog.rs` in `upfit-rage`, then `tools/gen_shader_rules.py` |
| `crates/upfit-rage/data/bone_palette.json` | Vehicle bones | `examples/bones_corpus.rs` in `upfit-rage`, then `tools/bone_palette.py` |
| `crates/upfit-rage/data/texture_names.txt` | Texture names | `examples/gen_texture_names.rs` in `upfit-rage` |
| `crates/upfit-export/data/health_vanilla.json` | Medians per vehicle class | `examples/health_corpus.rs` in `upfit-export` |
| `crates/upfit-export/data/vanilla_layouts.txt` | Seat layout names | Not recorded |
| `crates/upfit-lod/data/lod_vanilla.json` | Triangles per detail level | `examples/lod_corpus.rs` in `upfit-lod` |
| `crates/upfit-meta/data/vanilla_vehicles.json` | Model, class and make names | Not recorded |
| `crates/upfit-verify/data/game/` | Ids, names and value ranges | `tests/tables.rs` in `upfit-verify` |

## Read, not copied

These projects were read to learn a file format or the meaning of a value. Their code is not in Upfit.

| Project | Used for | Licence |
|---|---|---|
| [CodeWalker](https://github.com/dexyfex/CodeWalker), dexyfex | Field layout of the game's resource files; run on the development PC to compare results; the published SHA-1 fingerprint by which Upfit recognises the archive key inside the user's own game program (`GTAKeys.cs`, commit `485d56b`; a hash, no key is included) | None for the whole project |
| [Sollumz](https://github.com/Sollumz/Sollumz) | Names and meanings of vehicle data | GPL |
| szio | XML names | MIT |
| ELS by Lt. Caine, and [ELS-FiveM](https://github.com/MrDaGree/ELS-FiveM) by MrDaGree | Format of the vehicle files (VCF) | ELS-FiveM: GPL-3.0 |
| [DLS](https://github.com/TheMaybeast/DLS) and [DLSv2](https://github.com/TheMaybeast/DLSv2) by TheMaybeast | Format of the vehicle files | DLS: GPL-3.0. DLSv2: see the project |
| [Ultimate Lighting Controller](https://github.com/Flohhhhh/ultimate-lighting-controller) by Dawnstar | Format of `ulc.lua` | Dawnstar Entertainment Open Source License |
| [Luxart Vehicle Control](https://github.com/TrevorBarns/luxart-vehicle-control) v3 by TrevorBarns | Format of its settings files | GPL-3.0 |

Many checks and one-click tools follow community guides: [modding-forum.com](https://www.modding-forum.com),
[docs.wildfyr.net](https://docs.wildfyr.net) and McGinlay's ZModeler video series. The app links to the guide behind a check
where there is one.

The structure of the README follows [PhotoCraft](https://github.com/storytold/photocraft). Its text and pictures do not.

## Website

[upfit.dev](https://upfit.dev) is not part of the public repository. It uses the fonts Barlow and Barlow Condensed (SIL Open Font
License 1.1) and motion snippets from [transitions.dev](https://transitions.dev) by Jakub Antalik, under that site's own licence.

## Test models

The fixtures in `apps/upfit-app/fixtures/`, `crates/upfit-import/tests/fixtures/` and `crates/upfit-rage/tests/fixtures/` were
made for Upfit: files written by hand or by Upfit, and simple shapes the maintainer exported from ZModeler. None is a game file.
