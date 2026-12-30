# Which licence covers what

| Path | Licence | Text |
|---|---|---|
| Everything that is not listed below: `apps/`, all other `crates/`, `tools/`, `docs/` | GPL-3.0-or-later | [LICENSE](LICENSE) |
| `crates/upfit-sdk/` | MIT | [LICENSES/MIT.txt](LICENSES/MIT.txt) |
| `addons/_example/`, `addons/_example_tools/` | MIT | [LICENSES/MIT.txt](LICENSES/MIT.txt) |
| `docs/addons.md` | MIT | [LICENSES/MIT.txt](LICENSES/MIT.txt) |
| The built-in add-ons in `addons/` | MIT, as each `addon.toml` says | [LICENSES/MIT.txt](LICENSES/MIT.txt) |
| `assets/icons/` | GPL-3.0-or-later | [LICENSE](LICENSE) |
| `assets/brand/` | All rights reserved. You may show the logos to refer to Upfit, not to name or mark another product | - |
| `apps/upfit-app/assets/fonts/` | SIL Open Font License 1.1 | [OFL.txt](apps/upfit-app/assets/fonts/OFL.txt) |
| The game data listed below | **Not covered by any licence of this repository** | - |

## Game data

Some files under `crates/*/data/` and two expected files of the tests are content of Grand Theft Auto V or were measured from it. That data belongs to Rockstar
Games. It is included for interoperability, because Upfit needs the game's own values to write files the game accepts. It
is **not** covered by the GPL or MIT licences of this repository, and we cannot give you any rights to it.

| Path | What |
|---|---|
| `crates/upfit-meta/data/vanilla_carcols.meta` | The game's siren and light settings |
| `crates/upfit-meta/data/vanilla_carcols_dlc.meta` | The siren settings of the vehicles that came with updates of GTA Online |
| `crates/upfit-meta/data/police/` | The entries of the game's police car |
| `crates/upfit-meta/data/vanilla_colors.json` | The game's vehicle colours |
| `crates/upfit-export/data/vehicle_templates.json` | Default values and shader headers of the game's vehicles |
| `crates/upfit-addons/tests/golden/dls_basic.xml`, `dls2_basic.xml` | Files Upfit wrote for a test. They hold siren patterns and settings of the game |
| The measured tables named in [ATTRIBUTION.md](ATTRIBUTION.md#data-measured-from-the-game) | Names, ids, counts and value ranges |

The programs contain this data too. Upfit is not affiliated with or endorsed by Rockstar Games or Take-Two Interactive.

## Other people's work

Work by other people keeps its own licence. It is listed in [ATTRIBUTION.md](ATTRIBUTION.md).

## What that means

- **You write an add-on.** Copy from the examples, the guide and the built-in add-ons as you like, and give your add-on any
  licence you want. The MIT text asks you to keep the copyright notice with the parts you copied.
- **You use Upfit to build a car.** Upfit's licence does not cover the files you export. They belong to you and to the authors
  of the models and textures in them.
- **You pass on Upfit, changed or not.** Do it under the GPL and offer the source code with it.
