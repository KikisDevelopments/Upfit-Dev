# FiveM server registration (Upfit add-on)

**Not yet tested on a live server.**

A FiveM server with a framework (ESX, Qbox or QBCore) keeps its own list of cars. A car that is
not in the list cannot be bought, and on Qbox it is missing from garages. This add-on writes the
entries for you, with instructions. Upfit never changes a server's files.

* **Form** `register`: display name, brand, price, civilian or emergency, category, vehicle type,
  frameworks, dealership, job and grade, optional ox_inventory trunk size. "From the model"
  reads the project's vehicles.meta.
* **Export**: FiveM resource only, folder `server_setup/`. `fxmanifest.lua` does not mention it,
  so it does nothing by itself.

| file | written when |
|---|---|
| `README.md` | always: what to paste where, and what to restart |
| `esx.sql` | ESX, car is sold |
| `esx_policejob_snippet.lua` / `esx_ambulancejob_snippet.lua` | ESX, emergency (the second one for the job `ambulance`) |
| `qbcore_vehicles_snippet.lua` | QBCore |
| `qbcore_policejob_snippet.lua` | QBCore, emergency, job not `ambulance` |
| `qbx_vehicles_snippet.lua` | Qbox |
| `qbx_police_snippet.lua` | Qbox, emergency, job not `ambulance` |
| `ox_inventory_snippet.lua` | trunk size filled in |
| `vmenu.md` | always |

* **Validate**: errors stop the export of this add-on (the package itself is still built):
  `FREG/E1` spawn name, `E2` sold without a price, `E3` no category, `E4` emergency without a job,
  `E5` no framework, `E6` ESX name over 60 characters, `E7` no ESX grade name, `E8` no QBCore shop,
  `E9` half a trunk size. Warnings `W1` to `W12`: long spawn name, no name, category not in the
  stock list, no brand, free job car, emergency car for sale, job other than police, unknown
  QBCore shop, Qbox shop that does not show the category, ESX with something other than a car
  (`W10`, `W11`), no vehicles.meta yet. `I1` says what will be registered, `I2` that the project
  has no in-game name.
* **In-game name**: the text the game shows for the car is written by Upfit's export itself
  (`vehicle_names.lua`), not by this add-on. When the project has it, it is the default for the
  display name and brand here.
* **Pack** (batch export into one FiveM resource): one `server_setup` folder for all cars. Entries for
  the same place are in one file; another job grade is another file (`..._2.lua`). `FREG/P1`: two cars
  with one spawn name. `P2`: a car with errors is left out.

Files: `main.lua` (form, entry points), `reg.lua` (defaults and checks), `write.lua` (file texts).
Tests: `crates/upfit-addons/tests/fivem_lvc.rs`.
