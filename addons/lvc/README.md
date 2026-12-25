# Luxart Vehicle Control v3 (Upfit add-on)

**Not yet tested on a live server.**

Gives the car its own siren tones in **Luxart Vehicle Control v3** (the FiveM resource `lvc`,
3.2.x, by TrevorBarns, <https://github.com/TrevorBarns/luxart-vehicle-control>).

* **Form** `lvc`: air horn, main tones in order, up to 8 custom tones from a siren pack
  (name, sound name, sound set, audio bank). Only these are per vehicle in LVC v3; park kill,
  air horn interrupt and the second siren are server or player settings.
* **Export**: FiveM resource only, folder `lvc_addon/`. `fxmanifest.lua` does not mention it.
  * `PLUGINS/upfit_<model>/cl_upfit_<model>.lua`: the server owner copies this one folder into
    `lvc/PLUGINS/`. It adds the entry only when the server has none for the car.
  * `README.md`: how to install and undo it, the Linux no-globbing case, and lines to paste into
    `SIRENS.lua` instead.
* **Name**: LVC finds a car by its `gameName` (vehicles.meta), not its spawn name, and case
  matters. Upfit reads it from the project (`ctx.identity.game_name`). On an Upfit without that
  call the form asks for it.
* **Validate**: errors stop the export of this add-on (the package itself is still built):
  `LVC/E1` no gameName, `E2` other characters than letters, digits and spaces, `E3` no letter,
  `E4` named DEFAULT, `E5` class not VC_EMERGENCY, `E6` no main tone, `E7` custom tone without a
  sound, `E8` unknown tone. Warnings: `W1` over 11 characters, `W2` underscore, `W3` typed name
  differs from the project's, `W4` class unknown, `W5` one main tone, `W6` tone twice, `W7` no
  audio bank, `W8` more than 7 banks, `W9` no vehicles.meta yet.
* **Read an existing entry**: paste a line of `SIREN_ASSIGNMENTS` or a whole `SIRENS.lua` and
  press the button, or import the file.
* **Pack** (batch export into one FiveM resource): one plugin folder `upfit_<pack>` for all cars.
  `LVC/P1`: two cars have the same gameName for LVC, only the first is written. `P2`: a car with
  errors is left out.

Files: `main.lua` (form, entry points), `tones.lua` (stock tones, defaults, checks), `write.lua`
(file texts), `read.lua` (reading entries). Tests: `crates/upfit-addons/tests/fivem_lvc.rs`.
