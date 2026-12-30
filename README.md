<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/upfit-eurostyle-dark.svg">
    <img src="assets/brand/upfit-eurostyle-light.svg" alt="Upfit" width="420">
  </picture>
</p>

<p align="center">
  <b>Free, open-source tools for building GTA V emergency vehicles, for LSPDFR and FiveM.</b><br>
  Open a ZModeler project or a finished game vehicle, change the model, the sirens and the metadata in one program,
  check the result, and build the files the game loads.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/built%20with-Rust-b7410e.svg" alt="Built with Rust">
  <img src="https://img.shields.io/badge/platform-Windows-0078d4.svg" alt="Platform: Windows">
  <a href="LICENSING.md"><img src="https://img.shields.io/badge/licence-GPLv3%20%C2%B7%20SDK%20MIT-3a3a3a.svg" alt="Licence: GPLv3, add-on SDK MIT"></a>
  <a href="#status"><img src="https://img.shields.io/badge/status-beta-d69e2e.svg" alt="Status: beta"></a>
</p>

<p align="center">
  <a href="https://upfit.dev"><b>upfit.dev</b></a> · <a href="https://discord.gg/9SbVyeq8ZY"><b>Discord</b></a>
</p>

| | |
|---|---|
| **For** | People who make police, fire and ambulance cars for LSPDFR (the police mod for single player) or for FiveM servers |
| **Replaces** | The ZModeler part of the work, from opening the model to writing the game files. You do not need ZModeler, but some modelling tools are still missing |
| **State** | Beta. The tools work. A first round was [tried in the game](#status), in single player; much is still untried |
| **Cost** | Free and open source, no account. [Licence](#licence-and-credits): GPL, version 3 or later; add-on SDK under MIT |
| **Get it** | [Download the beta](#download), or [build it from source](#build-from-source) |
| **Needs** | Windows 10 or 11, 64-bit, and GTA V Legacy to use what you make. [All requirements](docs/help.md#system-requirements) |

<img src="docs/images/hero.jpg" alt="Upfit with a black and white police cruiser in the 3D view, its light bar lit, above the siren pattern that is playing">

<p align="center">
  <a href="#status">Status</a> ·
  <a href="#the-tools">The tools</a> ·
  <a href="#features">Features</a> ·
  <a href="#what-it-opens-and-writes">File formats</a> ·
  <a href="#add-ons-and-the-command-line">Add-ons</a> ·
  <a href="#get-started">Get started</a> ·
  <a href="#documentation">Documentation</a>
</p>

## Status

> [!IMPORTANT]
> **Upfit is a beta. Keep your original files, and test every car before you share it.**

**Works in the app:** opening ZModeler projects and finished cars; editing the model, UVs, materials, bones, collision, sirens and
metadata; checking the result; building packages. The [features](#features) below exist today.

**Tried in GTA V:** in single player, on one PC, by the developer, with GTA V Legacy build 1.0.3889.0. All cars were made from the game's
own `police2` and installed as add-on cars with the mod loader.

- A complete package loads, spawns and drives. Doors, bonnet and boot open, and the sirens light red and blue.
- A car with four liveries and its own `carvariations.meta`: the livery menu shows four, and each one was seen.
- A car with its own four `.meta` files: the changed colour, siren speed and siren pattern showed. The changed top speed was not measured.
- A siren setting made on the *Lighting* tab: the lights flashed in the new colour, and other cars beside it kept theirs.
- A locked export loads and drives like the unlocked one. ZModeler 3 refuses to import it, as intended.
- Several Upfit cars at once. An unmodified game had room for three add-on cars; a fourth needs a changed `gameconfig.xml`.

**Not tried in the game yet:** a model whose shape was edited in Upfit, glass and breakable glass, generated detail levels, generated
collision, mod kits, the files the add-ons write, more than 20 sirens or siren ids above 255, the new ids *Upfit Check* gives, and
anything on a FiveM server. Upfit has not been tried on Windows 10.

**Known limits**

- Windows only, and only for GTA V Legacy on PC. GTA V Enhanced is not supported.
- The released programs are code-signed, but the certificate is new, so Windows SmartScreen may still warn you for a while.
- A finished car keeps its liveries and its own four `.meta` files. The part models of its mod kits and other `.meta` files are not
  carried over; Upfit names them. See [Your first car](docs/first-car.md#your-own-meta-files).
- A car is stored in up to five detail levels, from L0 (close up) to L4 (far away). Upfit can generate them. Its L2,
  L3 and L4 meet their targets. In L2 the seams between neighbouring parts are not exact, and none of the generated levels has been
  tried in the game.
- There is no bevel, cut or inset tool.

More in [known issues](docs/help.md#known-issues). What is planned, and in which order, is in the [roadmap](ROADMAP.md).

## The tools

Upfit is one program. Its start screen lists each tool.

| | What it is |
|---|---|
| **Upfit Studio** | The model editor: mesh, UVs, materials, bones, collision, detail levels, metadata, export |
| **Upfit Sirens** | The siren maker: pattern grid, colours, speed, playback, and the game's siren file `carcols.meta` |
| **Upfit Check** | Finds known mistakes in car packs, also in ones Upfit did not make. It has a window of its own; inside the editor it is **Tools > Check packs and files…**, on the command line `upfit-cli verify` |
| **Upfit Guard** | Coming soon |

## Why Upfit

<table>
<tr>
<td width="25%" valign="top">

### It knows ZModeler

It opens ZModeler 3 projects with their hierarchy, materials and detail levels. There is a ZModeler and a Blender workspace
with matching panels, keys and mouse.

</td>
<td width="25%" valign="top">

### Sirens you can see

Paint the pattern, press Play and watch it on the model. You do not need to restart the game to see which lamp flashes when.

</td>
<td width="25%" valign="top">

### Checks before the game does

Upfit looks for known mistakes before you export. It says what is wrong, what it does in the game and how sure that is.

</td>
<td width="25%" valign="top">

### Open to scripts

Add-ons are small Lua scripts in a sandbox. The command line tool does much of the work without the app.

</td>
</tr>
</table>

## Features

<table>
<tr>
<td width="50%" valign="top">
<img src="docs/images/sirens.jpg" alt="The Sirens only workspace: the cruiser with its lights on, the row of lamps and the pattern grid">

### Lights and sirens

Colour, direction, rotation and speed of every siren, written to `carcols.meta`. The command line tool can also read a pattern
from that file. Numbering by position. The game drives 20 sirens per car; for 32 every player needs a plugin that raises the
limit. Upfit shows [how many more fit](docs/siren-limit.md). Preview of headlights, brake lights and indicators.

</td>
<td width="50%" valign="top">
<img src="docs/images/studio.jpg" alt="The ZModeler workspace: front and top views in wireframe, the UV mapper and a textured perspective view">

### Modelling in a familiar place

Vertex, edge, polygon, element and object levels in one view or four. Extrude, weld, bridge, mirror, primitives and hand-built
polygons.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/images/uv.jpg" alt="The roof number 32 on the cruiser in the 3D view, beside its UVs on the livery texture">

### UVs, materials and paint

A UV editor beside the 3D view that shares its selection: unwrap, stitch, relax and pack. Vehicle shaders with their
parameters, vertex paint and baked ambient occlusion.

</td>
<td width="50%" valign="top">
<img src="docs/images/rig.jpg" alt="The door angle wizard: the cruiser's front door is shown open at 75 degrees">

### Rig and collision

The standard vehicle bones with checks for missing ones, hinges and slides with limits, collision shapes and surface types.
The door wizard shows how far a door will open.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/images/check.jpg" alt="The Upfit Check window with a misspelled flag selected and the faulty line of vehicles.meta marked">

### Find the mistake

*Upfit Check* reads the metadata of packs and FiveM resources from anywhere, marks the faulty line, and repairs what is safe
to repair after a backup. No findings does not mean that the game will run.

</td>
<td width="50%" valign="top">
<img src="docs/images/preflight.jpg" alt="Preflight findings under the 3D view, with Go to and Fix buttons">

### Check and export

*Preflight*, the check before you export, looks through your car and offers one-click fixes. One build writes the vehicle
files, a single-player package for
[Lenny's Mod Loader](https://www.lcpdfr.com/lml/index/) (LML) and a FiveM resource. *Install to game* puts the package into your game and can take it back out.

</td>
</tr>
</table>

**Also in the box:** generated detail levels with a review step, mod kits with a mod shop preview, an asset library that
carries credits along, batch export, reference images, autosave with crash recovery, saved undo history, project notes.

## What it opens and writes

| | Opens | Writes |
|---|---|---|
| ZModeler 3 `.z3d` | Hierarchy, materials, detail levels, embedded textures | No. Upfit saves its own `.upfit` project and leaves the `.z3d` alone |
| `.yft`, `_hi.yft`, `.ytd`, `+hi.ytd` | Yes, with rig, collision and materials | Yes. Textures up to 4096 pixels |
| `vehicles`, `carcols`, `carvariations` and `handling.meta` | Yes, together with a `.yft`. A `.z3d` brings none; `upfit-cli package` takes them [with `--meta`](docs/first-car.md#your-own-meta-files). *Upfit Check* checks all four | Yes |
| OBJ | Yes | Yes |
| glTF / GLB, FBX | Yes. Skins, animations, cameras and lights in FBX are skipped and listed | No (`upfit-cli export-glb` makes a GLB from a `.z3d`) |
| `.rpf` archives | Yes: the cars in add-on packs. Not the game's own archives | A new `dlc.rpf`, if you tick it. [Tried in story mode on one PC: the packs loaded and the cars spawned.](docs/install-in-game.md#if-you-use-dlcrpf-add-ons) |

A game vehicle that you open and export again is not identical to the original, because its physics parts are rebuilt. The
import report lists what was changed or dropped.

**Locked models.** Upfit does not open vehicles their author has locked, including locks set in ZModeler, and it can lock its
own exports. A lock is a request to other people, not a protection.

## Add-ons and the command line

An add-on is a folder with a manifest and a Lua script. It can add forms, commands, panels, checks and exported files, and it
can change the model as one undo step. The script has no file or network access. An add-on you install needs your permission
before it may change a model or put scripts into a package.

The SDK and the examples are under the MIT licence, so your add-on can have any licence you like. Start from the example:

```
upfit-cli addon new my_addon path/to/my_addon
upfit-cli addon install path/to/my_addon
```

`upfit-cli` imports, checks, edits meshes and UVs, generates detail levels and builds packages. With `--json` it prints JSON
for scripts:

```
upfit-cli package police2.yft --name mycar --title "My Car" --author "Me"   # a finished car, in one step
upfit-cli import yft police2.yft --out mycar.upfit                          # or make a project of it first
upfit-cli package mycar.upfit --name mycar --out out/mycar
upfit-cli verify path/to/pack --fix --dry-run                               # show what a repair would change
upfit-cli --json check mycar.upfit                                          # findings as JSON
```

`package` writes the LML package and the FiveM resource. It also takes a ZModeler project (`car.z3d`).

### Built-in add-ons

Switch them on and off under **Tools > Add-ons**. Some write files for lighting plugins that other people make: ULC and Luxart Vehicle
Control for FiveM, ELS and DLS for single player. The plugins themselves are not included.

| Add-on | What it does | On by default |
|---|---|---|
| Mod kits | Turns parts into mod shop options, with a preview | yes |
| Drawer wizard | Turns equipment into a drawer or tray that opens with the boot | yes |
| Light-bar wizard | Places a light bar, numbers its lights and gives it collision | yes |
| Make this light flash | Turns the selected lights into working sirens | yes |
| Aim sirens (delta) | Writes each siren's direction, called `delta` in `carcols.meta`, from the way it faces | yes |
| Siren flash size | Sets how small a siren is when off and how much it grows when lit (`scaleFactor`), so that both fit | yes |
| Siren materials to top | Moves light materials to the top of the material list | yes |
| Fix detail level names | Gives detail levels and collision their expected names | yes |
| Scale to size | Scales a part to a size you type in | yes |
| ULC (FiveM) | Builds `ulc.lua` for Ultimate Lighting Controller | yes |
| Siren colour sync | Compares siren colours with the lens textures and copies one to the other | no |
| ELS (VCF) | Builds, checks and imports the vehicle's file (VCF) for the Emergency Lighting System | no |
| DLS 2 (single player) | Builds, checks and imports the vehicle's file for the Dynamic Lighting System, version 2 or 1.x | no |
| FiveM server registration | Writes the entries that servers with ESX, Qbox or QBCore need for a new car | no |
| Luxart Vehicle Control v3 (FiveM) | Gives the car its own siren tones | no |
| LSPDFR backup registration | Makes the car callable as backup | no |

<img src="docs/images/wizards.jpg" alt="The light-bar wizard at its second step: a green outline marked FRONT shows where the bar will sit on the roof">

## Get started

You need Windows 10 or 11, 64-bit, and a graphics driver with Vulkan or DirectX 12. Upfit is developed and tested on Windows 11.

### Download

Get the newest beta from the [releases page](https://github.com/KikisDevelopments/Upfit-Dev/releases), as an installer or a portable zip. Compare the file with the
SHA-256 sum listed there before you start it.

### Build from source

1. Install Rust with [rustup](https://rustup.rs), version 1.100 or newer. [rust-toolchain.toml](rust-toolchain.toml) selects the stable toolchain.
2. Install the Visual Studio Build Tools with the *Desktop development with C++* workload. Rust needs its linker, and Lua
   and meshoptimizer are compiled from C and C++.
3. Get the source and build it:

   ```
   git clone https://github.com/KikisDevelopments/Upfit-Dev.git
   cd Upfit-Dev
   cargo build -p upfit-app -p upfit-cli --release
   ```

4. Start `target/release/upfit.exe`. The command line tool is `target/release/upfit-cli.exe`.

### Your first car

1. Start Upfit and choose **Upfit Studio**. Pick **ZModeler**, **Blender** or **Upfit** in the **Workspace** menu.
2. Choose **File > Open file…** and pick a `.z3d` or a `.yft`. Keep a vehicle's `_hi.yft` and `.ytd` files in the same folder.
3. Choose **File > Save project as…**.
4. Give the car its model name on the **Meta** tab, and make your changes.
5. Open the **Preflight** tab and press **Check a trial export**.
6. Open the **Export** tab, fill in title, author and credits, and press **Build package**.
7. [Put your car in the game](docs/install-in-game.md).

No ZModeler project? [Your first car](docs/first-car.md) starts from a finished `.yft`, and says where to get one.

## Documentation

| Read | For |
|---|---|
| [Your first car](docs/first-car.md) | From a `.z3d` or `.yft` to a package, and keeping your own metadata |
| [Put your car in the game](docs/install-in-game.md) | Single player, FiveM, spawning, and what to do when the car does not appear |
| [How many sirens fit](docs/siren-limit.md) | 20 or 32 sirens, bones, siren ids, and checking packs for players with or without the plugin |
| [Getting help](docs/help.md) | Requirements, known issues, reporting a bug, where your files are |
| [Updates and your settings](docs/updates.md) | Installing a new version without losing settings, the update check and how to switch it off |
| [Writing add-ons](docs/addons.md) | The add-on format and the Lua functions |
| [Command line](docs/cli.md) | Every command of `upfit-cli` |
| [Architecture](docs/architecture.md), [ZModeler 3 file format](docs/formats/z3d.md) | Contributors |
| [Changelog](CHANGELOG.md), [Roadmap](ROADMAP.md) | What is in this version, what comes next |
| [Guides on upfit.dev](https://upfit.dev/docs/) | What this repository has no page for: UVs and liveries, detail levels and collision, workspaces |

## Contributing

Bug reports, fixes and add-ons are welcome. [Report a bug](docs/help.md#report-a-bug) says what to include.
[docs/contributing.md](docs/contributing.md) explains how to build and test. It
also has the clean-room rules: CodeWalker and Sollumz may be read and cited, never copied, and closed programs are not taken
apart. The one exception so far is recorded there.

Please never attach game files or other people's models to an issue.

## How Upfit is built

Upfit is made by one person with heavy use of AI coding assistants. The maintainer decides what gets built, reviews it and
tests it; the AI writes most of the code, the tests and most of the documentation. Upfit itself has no AI in it: it does not
generate models, textures or liveries, it works on your PC, and it does not upload your files. The source is open, so you can
check for yourself.

## Security

Report security problems privately, not in an issue: [SECURITY.md](SECURITY.md) says how. Open vehicle files and add-ons only from people
you trust.

## Licence and credits

The app and its crates are under the [GNU General Public License, version 3 or later](LICENSE). The add-on SDK, the examples
and the built-in add-ons are under the [MIT licence](LICENSES/MIT.txt). [LICENSING.md](LICENSING.md) says which folder has
which. Neither covers the cars you build with Upfit.

Fonts, libraries, measured data and the projects Upfit learned from are listed in [ATTRIBUTION.md](ATTRIBUTION.md). The
repository holds no game archives, game models or game textures. It does hold some data of the game, such as its siren settings; see
[LICENSING.md](LICENSING.md#game-data).

Upfit is a fan-made tool. **It is not affiliated with or endorsed by Rockstar Games or Take-Two Interactive**, or with any
vehicle upfitting company or product of a similar name. Grand Theft Auto V is a trademark of Take-Two Interactive. ZModeler, Blender, FiveM and the
other products named here belong to their owners. You are responsible for having permission to edit and share the models you
open.
