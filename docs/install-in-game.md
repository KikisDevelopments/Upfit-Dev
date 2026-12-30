# Put your car in the game

You have built a package with Upfit, and now you want to drive the car. This page shows which files go where, for single player and
for FiveM.

> [!IMPORTANT]
> **What was tested.** Complete packages were tried in GTA V Legacy, in single player on one PC: they load, spawn and drive. Nothing has
> been tried on a FiveM server. The FiveM steps come from what Upfit writes and from the documentation of FiveM. The
> [README](../README.md#status) lists what was tried. Use a copy of your game or server that you can restore.

Upfit makes files for **GTA V Legacy**. GTA V Enhanced, and FiveM for GTA V Enhanced, are not supported.

## What Upfit wrote

The example car has the model name `mycar`. *Build package* in the app, or `upfit-cli package`, makes two folders. Each one is complete;
use the one for your game.

```text
lml/
  mycar/                      single player: goes into the game's "lml" folder
    install.xml               tells the mod loader what to load
    stream/
      mycar.yft               the model, for normal and far distance
      mycar_hi.yft            the detailed model for close up
      mycar.ytd               textures
      mycar+hi.ytd            large textures (only if the car has some)
    data/
      vehicles.meta           the car itself: model name, class, sounds, seats
      handling.meta           how it drives
      carvariations.meta      colours, liveries, which siren setting it uses
      carcols.meta            siren pattern, mod kits
    README.md                 short install notes, for the people you give the car to
    CREDITS.txt
    .upfit_package.json       lets Upfit recognise its own packages

fivem/
  mycar/                      FiveM: goes into the server's "resources" folder
    fxmanifest.lua            tells FiveM what to load
    stream/                   the same model files
    data/                     the same four .meta files
    vehicle_names.lua         only if you gave the car a display name or a make
    README.md
    CREDITS.txt
```

An add-on such as ELS or LSPDFR backup registration can put more files in. Its part of the package says what to do with them.

If you build again, the old build moves into a `parked` folder beside `lml` and `fivem`. Do not install from there.

## Single player and LSPDFR

You need [Lenny's Mod Loader](https://www.lcpdfr.com/lml/index/), short LML. It loads add-on cars from loose files, so you do not
have to change the game's own archives. Every package is one folder inside `Grand Theft Auto V/lml/`.

**With the app**

1. Close the game.
2. Open the **Export** tab and go to *Test in game*. Set the GTA V folder, or press **Detect**.
3. Tick **Only show what would happen** and press **Install to game** to see what would happen. Then untick it and press **Install to game** again.

**With the command line**

```text
upfit-cli install out/mycar/lml/mycar --dry-run
upfit-cli install out/mycar/lml/mycar
```

Upfit looks for the game in your Steam libraries and in the usual Rockstar and Epic folders. If it is somewhere else, add
`--gta "D:/Games/Grand Theft Auto V"`.

> [!NOTE]
> *Install to game* is made for testing **one** car. It moves other Upfit packages out of `lml`, into `%LOCALAPPDATA%\upfit\parked`.
> To have several Upfit cars in the game, copy them in by hand. An unmodified game had room for three.

**By hand**

Copy the folder `mycar` from `lml` into `Grand Theft Auto V/lml/`. The result must be `Grand Theft Auto V/lml/mycar/install.xml`. LML
finds it the next time the game starts.

**Take it out again.** Press **Uninstall and put the others back**, or run `upfit-cli uninstall`. It moves the car installed last to the
`parked` folder. If you copied a car in by hand, delete its folder from `lml`.

### If you use `dlc.rpf` add-ons

Many cars are shared as a `dlc.rpf` archive that goes into `mods/update/x64/dlcpacks/`. You can use LML for your Upfit car next to such
add-ons.

Upfit can also make such a pack: tick **Also build a dlc.rpf** on the **Export** tab before you press **Build package**. **Tried in story mode on one PC: the packs
loaded and the cars spawned.** Use a copy of the game that you can restore, and please tell us what happened.

The pack is written to `dlc/mycar/dlcpacks/mycar/dlc.rpf` in the folder under *Save to folder*, with a `README.md` beside it. It needs a game that loads
changed files from its `mods` folder. OpenIV sets that up. The steps below were not tried as written: in our test a small Lenny's Mod Loader package supplied the `dlclist.xml`
line of step 2, so `update.rpf` was not edited.

1. Copy the folder `dlcpacks/mycar` into `Grand Theft Auto V/mods/update/x64/dlcpacks/`.
2. In `mods/update/update.rpf`, open `common/data/dlclist.xml` and add this line to the others in `<Paths>`:

   ```text
   <Item>dlcpacks:/mycar/</Item>
   ```

Do not install the car both ways, as a pack and in `lml`. If you gave the car a display name
or a make on the *Meta* tab, the pack holds them for every language of the game, so that single player can show them instead of `NULL`. Tried in story mode on one PC: the game
showed the name. The package in `lml` holds no such texts.
Upfit always builds a new pack. It never changes one you already have, and it asks before it replaces its own from an earlier build.

## FiveM

1. Copy the folder `mycar` from `fivem` into your server's `resources` folder. The result must be `resources/mycar/fxmanifest.lua`.
   A folder in square brackets, such as `resources/[cars]/mycar`, works too.
2. Add this line to `server.cfg`:

   ```text
   ensure mycar
   ```

3. Restart the server. On a running server, type `refresh` and then `ensure mycar` into the server console.
4. Join the server again.

`mycar` in `ensure mycar` is the name of the folder. The name you spawn is the model name. Upfit makes both the same.

Servers with ESX, Qbox or QBCore keep their own list of cars. The *FiveM server registration* add-on writes the entries for it.

## Spawn the car

- **Single player:** use a trainer, a menu mod that spawns vehicles. Choose the entry that spawns by model name, and type `mycar`.
- **FiveM:** use the vehicle spawner or admin menu of your server, with the same name.

It is the **model name** you typed on the *Meta* tab, or gave as `--name`. It is not the title or the display name.

## The car does not appear

Check these in order.

| What you see | Look at |
|---|---|
| "Invalid model", or nothing happens | The spelling of the model name. It is `<modelName>` in `data/vehicles.meta` |
| | The folder. `install.xml` or `fxmanifest.lua` must be directly inside `mycar`, not in `mycar/mycar` |
| | Single player: is LML installed? The folder `lml` and the file `vfs.log` are then in the GTA V folder |
| | FiveM: does the server console show an error for `mycar`, or say that it could not find it? |
| The game reports a problem with `vehicles.meta` ("Bad file or game config") | Try the car alone. In our tests an unmodified game had room for three add-on cars. A fourth needs a changed `gameconfig.xml` |
| The game closes when you spawn the car | Try the car alone. Then see below |
| Parts are black or have no texture | A texture is missing from the `.ytd`. The import report lists textures that were not found |
| It drives like another car | `handling.meta`. If Upfit did not find the car's own, the package has the values of the game's police car, and the output of the build says so. See [Your first car](first-car.md#your-own-meta-files) |
| The sirens are different | `carcols.meta`, for the same reason. The same page says how to bring in your own pattern |
| The sirens stay dark | The [siren setting](#the-siren-setting-is-missing) may be missing from the package |

**Check the files.** Start Upfit, choose **Upfit Check** and drop the folder of the package on the window, or run:

```text
upfit-cli verify out/mycar/lml/mycar
upfit-cli validate out/mycar/lml/mycar
```

`verify` reads the `.meta` files and the manifest, `validate` reads the models and textures. No findings means that none of the known
mistakes were found. It does not mean that the game cannot crash.

**Read the logs of the game.** They are in the GTA V folder:

- `vfs.log` belongs to LML. Search it for `mycar`. If the name is not there, LML did not find the package.
- `RagePluginHook.log` is there if you use LSPDFR.
- `OpenIV.log` is there if you use OpenIV's plugin. Its last lines show which file the game opened last. *Read the logs* on the
  *Export* tab reads it for you.

Still stuck? [Getting help](help.md#report-a-bug) says what to put into a report.

### The siren setting is missing

`carvariations.meta` tells the game the number of the car's siren setting. The setting itself is in `carcols.meta`. If neither the
package nor the game has a setting with that number, the emergency lights stay dark. Upfit reports this as an error:

- `upfit-cli check`, and the export in the app: "carvariations.meta points the car at siren setting 113, but its carcols.meta has no
  such setting ..."
- `upfit-cli package` says the same and ends with exit code 3. The package is still written, because the setting can be in another pack.
- `upfit-cli verify` says "Siren setting 113 is not defined ..." and ends with exit code 2.

What to do: export the car again, and check the new package. If the error stays, the car's own files do not fit together. Put the
`carcols.meta` that came with the car beside its other `.meta` files and open the car again, or enter the number of a setting you have.
