# ULC (FiveM) — Upfit built-in add-on

Builds the `ulc.lua` config of **Ultimate Lighting Controller** (ULC, by Dawnstar,
<https://github.com/Flohhhhh/ultimate-lighting-controller>) for the vehicle's FiveM resource.

* **Form** `ulc`: model names, numpad buttons (label, key 1-9, primary extra, colour,
  linked / off / opposite / required extras, repair, stage, default on/off), stages, default
  stages, steady burn, park pattern (+ sync), horn (+ own delays), brake, reverse, turn
  signals, doors, file location (`ulc.lua` or `data/ulc.lua`).
* **Export**: FiveM layout only — `ulc.lua` at the resource root (or `data/ulc.lua`). ULC's
  server loader reads `data/ulc.lua`, then `ulc.lua`, from every resource listed in its
  `config.lua` `ExternalVehResources`, so no `fxmanifest.lua` entry is needed. Nothing is
  written to the LML package (ULC is FiveM-only).
* **Validate**: `ULC/E1` extra missing on the model, `E2` duplicate numpad key, `E3` duplicate
  primary extra, `E4` required extra that ULC itself manages, `E5` button without extra;
  `W1` label longer than 3 words / 5 characters per word, `W2` feature on without extras,
  `W3` stages with fewer than 2 stage buttons, `W4` default stages without keys, `W5` light
  extra nothing uses, `W6` sirens not parented to an extra, `W7` no buttons.
* **Preview states**: "All off", one per button (primary + linked on, off + opposite off,
  sirens under the lit extras), and one per enabled trigger (steady, park, brake, horn,
  reverse, signals, doors).
* **Import**: an existing `ulc.lua` (first config block). Accepts both `driverSide` and
  the docs' `driveSide`, both `stageKeys` and the docs' `stagesKeys`, and the deprecated
  single `name`.
* **Library parts**: a part saved with add-on data takes the buttons of its extras along, and the
  triggers that use them. On insert the extras get their new numbers, a taken numpad key becomes the
  next free one, and settings you already have stay.
* **Pack** (batch export into one FiveM resource): one `ulc.lua` for all cars, `return {...}, {...}`
  with one config per car. `ULC/P1`: a model name is in the configs of two cars.

Server owners still add the vehicle **resource name** to ULC's `config.lua`
`ExternalVehResources`. ULC's own licence forbids renaming the ULC resource; the generated
`ulc.lua` is Upfit output (plain data), not part of ULC.

Files: `addon.toml` (manifest), `main.lua` (forms + entry points), `gen.lua` (generator,
validator, preview states, importer mapping). Tests: `crates/upfit-addons/tests/ulc.rs`,
golden file `crates/upfit-addons/tests/golden/ulc_basic.lua`.
