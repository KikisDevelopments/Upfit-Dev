# Siren tones of `mycar` for Luxart Vehicle Control v3

**NOT YET TESTED ON A LIVE SERVER.** This follows LVC's public code (3.2.x), but nobody has run it yet.

It is for LVC v3, the resource named `lvc`. It does not work with LVC:Fleet, ELS Clicks or the original `lux_vehcontrol`.

## Install

1. Copy the folder `PLUGINS/upfit_mycar` into the `PLUGINS` folder of your `lvc` resource. You get `lvc/PLUGINS/upfit_mycar/cl_upfit_mycar.lua`.
2. In the server console: `refresh`, then `restart lvc`

To undo it, delete that folder and restart `lvc`. No LVC file is changed. If your `SIRENS.lua` already has an entry for `MYCAR`, your entry is used and this file does nothing.

## Linux servers with the no-globbing version of LVC

That version lists every file by name in `lvc/fxmanifest.lua`, so a new folder is not loaded. Add this line at the end of `client_scripts`, or use the next section:

```lua
'PLUGINS/upfit_mycar/cl_upfit_mycar.lua',
```

## Instead of the folder: paste into SIRENS.lua

Inside `SIREN_ASSIGNMENTS = {`:

```lua
['MYCAR'] = { 1, 2, 3, 4 },
```

The first number is the air horn, the rest are the main tones in order.

## If the car has the wrong tones

- LVC finds the car by the `gameName` in `vehicles.meta` (here `MYCAR`), not by its spawn name. Upper and lower case must match. `/lvcdebug` in the game shows the name LVC sees.
- The numbers are those of the stock `SIRENS.lua`. If you changed that table, a number may play another sound.
- Players can save their own tone choices in LVC's menu. Those stay on their computer.
