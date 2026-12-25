# DLS 2 - Upfit built-in add-on

Builds and checks the vehicle file of **DLS** (Dynamic Lighting System, a RagePluginHook plugin by
TheMaybeast, <https://github.com/TheMaybeast/DLSv2>; single player only, not compatible with ELS
cars). Upfit does not ship DLS; the XML is Upfit output.

**DLS 2 and DLS 1.x read different files.** *File format* chooses which one is written:

| | DLS 2 (default) | DLS 1.x |
|---|---|---|
| The car is found by | `<Model vehicles="...">` in the file (Upfit writes the car's model name) | the file name |
| Stages | `<Modes>`, switched by the *Stages* control group | `<Sirens>` |
| Traffic advisor | arrow patterns written into the file | patterns from a group file in `plugins/DLS/Traffic Advisory/` |
| Siren UI, preset when leaving, wail, steady burn, kill override, TA group | no such setting, not written (`DLS/W7` says so) | written |
| Import | yes | yes |

**A file from an earlier Upfit:** up to add-on version 0.1.0 it was always a 1.x file, which DLS 2 skips
("Failed to import VCF" in its log). Export and install the car again: the new file has the same
name and replaces it. If you do use DLS 1.x, set *File format* to DLS 1.x first.

* **Form** `dls`: file format and name, up to five light stages (Stage 1-3, Custom 1-2) each
  picking the siren setting it plays (the project's, the project's lights with a vanilla pattern, a
  vanilla setting, or one imported from a DLS 1.x file) plus which sirens are lit and an optional
  BPM, sounds, traffic advisor (type, directions, auto stages, the head positions as siren
  numbers), and the special modes of 1.x.
* **Keys in DLS 2** are the ones in the `DLS.ini` it comes with: the stages, stage 3, the advisor,
  sirens 1-3 and the horn. Custom stages and the fourth tone have no key of their own there; cycling
  reaches them.
* **Export**: LML package only, `gamefiles/plugins/DLS/<model>.xml` (LML copies `gamefiles/`
  into the GTA V folder on install). Each stage is a complete carcols-shaped siren block written by
  Upfit's own carcols writer (the same code as the package's carcols.meta).
* **Validate**: `DLS/E1` stage without a playable siren setting, `E3` traffic-advisor head
  without a siren, `E5` auto-enable/disable list DLS cannot parse, `E7` bad file or model name; `W1`
  stage flashes sirens without bones, `W2` more sirens than the project limit, `W4` no Stage 1-3,
  `W6` TA head siren without a bone; `I1` empty tone. DLS 2 only: `W7` settings that are not written,
  `W8` advisor sirens with Flash off. DLS 1.x only: `E6` wail setup without stage / tone, `W3`
  steady-burn pattern not binary, `W5` file name differs from the model.
* **Preview states**: off, one per used stage (plays that stage's own siren block on the
  model), TA left / diverge / right (DLS 1.x: an approximation, its patterns are in the group files).
* **Import**: a DLS 1.x `<Model>` file; each stage's siren block becomes an "imported" siren
  setting, and *File format* is set to DLS 1.x. Set it to DLS 2 to convert the file.
* **Import a DLS 2 file** (2.0 and 2.1; the app's button or `upfit-cli addon import dls PROJECT FILE`):
  the stage group becomes Stage 1-3 and Custom 1-2, each with its siren block and sequences; tones
  (a sound set is kept as `set:sound`), horn, and the traffic advisor. An element DLS 2 would leave
  alone is filled in from the car's own siren setting. **Upfit has no place for** modes with triggers
  (brakes, doors, weather ...), extras, mod kits, paints, animations, own key names, patterns longer
  than 32 steps and advisor patterns other than its arrows. All of that is listed under *Notes on the
  imported file* and `DLS/W9` points there; keep the original file. Importing Upfit's own file into its
  car gives the same file again.
* **Library parts**: a part saved with add-on data takes along which of its sirens each stage lights,
  and the traffic advisor when all its heads are on the part. A stage imported from a DLS file stays
  behind (its siren block is for the whole car). Stages you already have stay.

Files: `addon.toml`, `main.lua` (forms + entry points), `model.lua` (generator, 1.x
importer, validator, preview), `import2.lua` (DLS 2 importer). Tests: `crates/upfit-addons/tests/els_dls.rs`.
