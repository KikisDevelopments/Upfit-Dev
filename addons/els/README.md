# ELS (VCF) — Upfit built-in add-on

Builds, checks and imports the **ELS vehicle configuration file** (VCF, `<vcfroot>` XML) of
the Emergency Lighting System (single player, by Lt. Caine) and its FiveM port ELS-FiveM
(<https://github.com/MrDaGree/ELS-FiveM>). Upfit does not ship ELS; the VCF is Upfit output.

* **Form** `els`: file (description, author, file name, package targets, single-player
  folder), the 12 extras as a table (ELS-controlled, environment light, colour, offsets X/Y/Z,
  optional node to take the offsets from), interface, misc (slicktop, arrowboard, steady
  burn, takedowns, scene lights), cruise, aux coronas, sounds, the three light groups WRNL /
  PRML / SECL (lighting format, preset patterns per stage, forced patterns, scan pool,
  preview style), preview speed.
* **Actions**: *Offsets from picked nodes* (offset = node position - extra position),
  *Mark light extras* (ticks ELS for every model extra with lights, colour from its sirens).
* **Export**: LML package `gamefiles/<single-player folder>/<model>.xml` (LML copies
  `gamefiles/` into the GTA V folder on install; the default folder `ELS/pack_default` is
  UNVERIFIED - check your own ELS install); FiveM resource `els/<model>.xml` +
  `els/README_ELS.txt` (ELS-FiveM reads VCFs from its OWN `vcf/` folder and its `vcf.lua`
  list, so the file must be copied there by the server owner).
* **Validate**: `ELS/E1` ELS-controlled extra missing on the model, `E2` bad file name,
  `E3` pattern not a number; `W1` file name differs from the model name, `W2` environment
  light without offsets, `W3` environment light without colour, `W4` no ELS-controlled
  extra, `W5` lighting format ELS-FiveM cannot run, `W6` pattern outside ELS-FiveM's table
  for that format (leds primary/secondary 1-140, warning 1-53, traf 1-36, chp 1-3); `I1`
  controlled extra outside the ELS-FiveM groups, `I2` light extra not ELS-controlled.
* **Preview states**: lights off, stage 1 / 2 / 3 (ELS-FiveM: 1 = secondary, 2 = +primary,
  3 = +warning; secondary off at 3 when *Off at stage 3*), takedowns (extra 11), scene
  (extra 12). Stages PLAY an approximated flash pattern (wig-wag, quad, alternate, sweep,
  steady or the project's own siren pattern): ELS's numbered patterns are not reproduced.
* **Import**: an existing VCF; every element and attribute real VCF files carry round-trips
  (tested on our own cars and the ELS-FiveM sample).
* **Library parts**: a part saved with add-on data takes the rows of its extras along, and the
  pattern settings of their light groups. Rows and patterns you already have stay. When an extra gets a
  number in another group (1-4, 5-6, 7-9), the patterns of its old group are left out.

Files: `addon.toml`, `main.lua` (forms + entry points), `vcf.lua` (generator, importer,
validator, preview). Tests: `crates/upfit-addons/tests/els_dls.rs`.
