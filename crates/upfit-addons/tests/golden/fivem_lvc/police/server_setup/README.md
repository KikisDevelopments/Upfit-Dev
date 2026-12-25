# Server setup for `mycar`

**NOT YET TESTED ON A LIVE SERVER.** The snippets follow the public code of each framework, but nobody has run them yet. Back up every file (and the database) before you change it.

This folder does nothing by itself: `fxmanifest.lua` does not mention it. Upfit does not change your server's files. Follow only the part for your framework.

- Spawn name: `mycar`
- Name: Acme Cruiser
- Use: emergency, job `police`, not sold in a dealership

First install the car: copy this resource into `resources/` and add `ensure <folder name>` to `server.cfg`.

In the `.lua` files, copy only the lines between the two markers.

## ESX

The car is not sold, so there is no SQL to run.

Job garage:

1. Open `esx_policejob/config.lua` and find `Config.AuthorizedVehicles`, then `car`, then `officer`.
2. Paste the line from `esx_policejob_snippet.lua` between the braces of that grade (`Config.AuthorizedVehicles.car.officer`). Repeat it for every other grade that may buy the car.
3. In the server console: `restart esx_policejob`

Officers buy the car at the job garage for the price in the line.

## QBCore

1. Open `qb-core/shared/vehicles.lua` and find `local Vehicles = {` near the top.
2. Paste the line from `qbcore_vehicles_snippet.lua` directly below it. Keep the comma at the end.
3. Restart the server.

Older guides show entries that start with `['mycar'] = {`. QBCore changed the list in September 2023 and now skips those entries without an error, so use the line from the file. If your `vehicles.lua` still has only old-style entries, your qb-core is older than that and this line will not work there.

`shop = 'none'` keeps the car out of the dealerships.

Police garage:

1. Open `qb-policejob/config.lua` and find `Config.AuthorizedVehicles`.
2. Paste the line from `qbcore_policejob_snippet.lua` into `[0] = {`. Every higher grade gets it too.
3. Restart the server.

## Qbox

1. Open `qbx_core/shared/vehicles.lua` and find `return {` at the top.
2. Paste the entry from `qbx_vehicles_snippet.lua` directly below it. Do not paste it at the end: the last entry there has no comma after it.
3. Restart the server.

The stock shops do not show the category `emergency`, so the car is not for sale.

Police garage:

1. Open `qbx_police/config/client.lua` and find `authorizedVehicles`.
2. Paste the line from `qbx_police_snippet.lua` into `[0]` and into every higher grade. Qbox does not pass cars on to higher grades.
3. Restart the server.

## Name in menus

The lists above do not set the name the game itself shows. This export has none, so some menus may show `NULL` or the spawn name. Set the car's display name in Upfit and export again, if your version has that setting.

## vMenu

See `vmenu.md`.

## Removing the car later

Players may own it. On QBCore and Qbox keep the entry and only stop selling it: an owned car without an entry is missing from the Qbox garage.
