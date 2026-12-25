# Server setup for `mycar`

**NOT YET TESTED ON A LIVE SERVER.** The snippets follow the public code of each framework, but nobody has run them yet. Back up every file (and the database) before you change it.

This folder does nothing by itself: `fxmanifest.lua` does not mention it. Upfit does not change your server's files. Follow only the part for your framework.

- Spawn name: `mycar`
- Name: Acme Cruiser
- Use: civilian, sold in a dealership

First install the car: copy this resource into `resources/` and add `ensure <folder name>` to `server.cfg`.

In the `.lua` files, copy only the lines between the two markers.

## ESX

1. Run `esx.sql` in the server's database (HeidiSQL, phpMyAdmin or similar).
2. In the server console: `restart esx_vehicleshop`

The file adds the category `suvs` if it is missing, because ESX hides cars whose category does not exist. Running it twice is safe. It overwrites a car that already uses the spawn name `mycar`.

## QBCore

1. Open `qb-core/shared/vehicles.lua` and find `local Vehicles = {` near the top.
2. Paste the line from `qbcore_vehicles_snippet.lua` directly below it. Keep the comma at the end.
3. Restart the server.

Older guides show entries that start with `['mycar'] = {`. QBCore changed the list in September 2023 and now skips those entries without an error, so use the line from the file. If your `vehicles.lua` still has only old-style entries, your qb-core is older than that and this line will not work there.

## Qbox

1. Open `qbx_core/shared/vehicles.lua` and find `return {` at the top.
2. Paste the entry from `qbx_vehicles_snippet.lua` directly below it. Do not paste it at the end: the last entry there has no comma after it.
3. Restart the server.

## Name in menus

The lists above do not set the name the game itself shows. This export has none, so some menus may show `NULL` or the spawn name. Set the car's display name in Upfit and export again, if your version has that setting.

## vMenu

See `vmenu.md`.

## Removing the car later

Players may own it. On QBCore and Qbox keep the entry and only stop selling it: an owned car without an entry is missing from the Qbox garage.
