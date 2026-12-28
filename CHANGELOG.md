# Changelog

User-visible changes to Upfit, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.1.0-beta.2.1] Upfit Beta 2.1

A small fix of Beta 2: five things in the interface. Nothing else changed.

- **The main button of the start screen is blue**, like every other main button: *Open file…*, or *Continue* when there is a project to go on
  with. The ZModeler, Blender and Light colours use their own blue.
- **Starting Upfit with only a window option**, such as `--size` or `--ui-scale` in a shortcut, opens the start screen, or the program you
  chose to open directly. Before, it always went to the editor.
- **Tools > Add-on tools stays inside a small window.** With the display scale at 150 % and a window of 1280 x 720, the entries at the right
  edge were cut off. The Tools menu now scrolls when the window is too low for it.
- **Drawer and light bar wizard: the outline in the 3D view moves while you drag a number.** Before, it only moved when you let go of the
  mouse button.
- **"1 node selected"** instead of "1 nodes selected" in the corner of the 3D view. The same for one vertex, edge, face or hidden face.

## [0.1.0-beta.2] Upfit Beta 2

A new look, a short set-up at the first start, and a way to walk through your model. Nothing new in this version has been tried in the
game yet: keep your original files, and test every export before you share it.

### New

- **A set-up at the first start.** Choose the layout your hands know (Upfit, ZModeler or Blender), say where GTA V is if you want to, and see
  how a first car is done. It comes once, also if you had beta 1. You can skip it at any point, and then nothing of yours changes.
  **Help > Set-up and first steps…** opens it again.
- **A short guide in Studio, Sirens and Check**, the first time you use each. **Help > Guide to…** shows it again.
- **Walk through the model**, as in Blender: **View > Walk navigation**, or Shift and the key left of 1. W A S D moves, the mouse looks around,
  E and Q go up and down, Shift is faster, Tab switches gravity on and off, V jumps, Space takes you to the point under the cross. A left
  click keeps the new view, Esc goes back to the old one.
- **Check my GTA V folder**, a button in Upfit Check, looks at your installed game with one click and changes nothing. It warns when the
  `lml` folder holds more add-on cars than the plain game has room for and there is no bigger `gameconfig.xml` in it. Packs installed with
  OpenIV only get a note, because Upfit does not open archives.
- **Closing Upfit asks about unsaved changes:** save, don't save, or cancel. Before, the window closed without a word.
- **A siren setting can be deleted** on the Lighting tab, and undo brings it back. The line at the bottom says what a package uses instead.

### Changed

- **A new look.** Panels and cards stand on clear levels, and blue means one thing: what is selected, the main button, a link. Amber means
  *careful*. Text is easier to read, in a new typeface. The Light theme got the same care. The ZModeler and Blender themes keep their colours.
- **A new start screen:** the programs on the left, your files on the right.
- **The tools over the 3D view are one bar of icons** and no longer cover the model. Point at a tool to see its name and its key. What does not
  fit is behind the **…** button at the end of the bar.
- **The tools of add-ons** are now in **Tools > Add-on tools**.
- **Parts from the Library go to the top level** of the model, like a merge, wherever you drop them. They still sit where they belong on
  the car. To put a part under a bone, type the bone into the *under* field.
- **Upfit Sirens follows the layout** you choose in the set-up: the same mouse, keys and colours as Studio.
- **The generated detail level L2 is lighter.** On the three cars we measured it now meets its triangle target; before, it had up to 1.7 times
  as many. The price: the seams between neighbouring parts are no longer exact at this level. Most stay within 2 cm, the widest gap was
  about 6 cm. L2 is for a car seen from about 25 metres. Look at it before you share a car.
- **Versions have short names:** this one is *Upfit Beta 2*. **Help > About** shows the full number too.
- **Clearer texts** in menus, buttons and messages. *Verify files* is now called *Check packs and files*.

### Fixed

- **Small windows:** the Export and Lighting tabs are no longer cut off at 1280 and 1366 pixels. Tabs that do not fit are in a list behind the
  **»** button.
- **A file that Studio cannot open** no longer does nothing when you drop it: Upfit says so, and what it can open.
- The fix of 0.1.0 beta 1.2 is in this version too.

## [0.1.0-beta.1.2]

A small fix of beta 1. Nothing else changed.

- **A part at the top level of the model no longer damages the exported car.** If you merged a model and chose *Scene root* as the place
  for it, or used `upfit-cli import --into` without `--parent`, the exported car could lose its own chassis and collision, and the new
  part or its sirens could be missing from the file. Now such a part is fixed to the car's own chassis when you export. If you exported a
  car like that with an earlier version, export it again. If a part cannot be exported, the result now names it. Not tried in the game yet.

## [0.1.0-beta.1.1]

- **2026-12-26: more was tried in the game** than the known limits of 0.1.0-beta.1 say. Complete packages load, spawn and drive in single
  player, also with four liveries, with the car's own four `.meta` files, with a siren setting made in Upfit, and locked. Models whose
  shape was edited in Upfit, glass, generated detail levels and collision, mod kits, add-on files and FiveM are still untried.
- **Merge a `.z3d` into the open model.** Opening or dropping a second `.z3d` (or an Upfit project) replaced the model that was open. Now
  Upfit asks: merge it into the open model, or open it as a new one. There is also **File > Merge…**. The report lists every part that got a
  new name or number, and what was not merged.
- **Opening another model no longer drops unsaved changes without a word.** Upfit asks first.
- **Merging, importing and inserting a library part into a model that is not saved as a project** takes one button now: it saves the project
  and goes on. Before, it stopped and told you to save first.
- **The game-file export is in the File menu:** *File > Export > Game files (.yft / .ytd)…* opens the Export tab.
- **Generated detail levels L3 and L4 are lighter and closed.** They now meet their triangle targets and show almost no holes any more.
  L2 can still come out heavier than its target. Not tried in the game yet.

## [0.1.0-beta.1]

The first public version of Upfit, an editor for GTA V emergency vehicles, and a command line tool. It is a beta:
keep your original files, and test every export before you share it.

### What it does

- **Opens** ZModeler 3 projects (`.z3d`), finished game vehicles (`.yft` with `.ytd`), OBJ, glTF / GLB and FBX.
- **Edits** the model, UVs, materials, bones and collision, with undo, autosave and crash recovery.
- **Lights and sirens:** colours, directions, speed and flash patterns, played back on the model.
- **Metadata:** forms for `vehicles.meta`, `carvariations.meta`, `handling.meta` and `carcols.meta`.
- **Builds** the vehicle files, a single-player package for Lenny's Mod Loader and a FiveM resource, for one car or
  many.
- **Checks** your export with Preflight, and packs made with other tools with *Upfit Check*.
- **Add-ons:** Lua scripts in a sandbox. Files for ULC, ELS, DLS, Luxart Vehicle Control and others are built in.

### Known limits

- **Hardly tested in the game.** Two of the game's own police cruisers, opened and exported again without changes,
  spawned and looked complete in GTA V. With one of them the sirens and a short drive were tried. Locked exports of both
  loaded too. Nothing changed inside Upfit, and no complete package from *Build package*, has been tried there.
- **FiveM is untested**, as are the files for lighting plugins, FiveM frameworks and LSPDFR backup.
- **Mod kits:** the entries of a car's own kits are kept, but their part models are not imported. A warning names them.
- **Other `.meta` files**, such as `vehiclelayouts.meta`, are not carried into the package. A warning names them.
- **A `.z3d` brings no `.meta` files.** `upfit-cli package` takes them with `--meta`. For files that are missing, a
  package uses the values of the game's police car, and Upfit says so.
- A car that is opened and exported again is not identical to the original: its physics parts and breakable glass are
  rebuilt.
- **Windows only**, 64-bit, and only for GTA V Legacy.
- **Code-signed**, with a new certificate. The publisher Windows shows is the developer's own name. Windows SmartScreen may
  still warn for a while, until enough people have installed it.
- Generated detail levels L3 and L4 are heavier than their targets and look rough close up. L3 leaves out the
  interior unless you ask for it.
- There is no bevel, cut or inset tool.
- Upfit does not read or write `.rpf` archives.
- One of Upfit's own test programs has crashed a few times with a memory error whose cause is not known.

### Everything in detail

**Start**

- Start screen: open Studio (the editor), Sirens or Check, go on where you left off, or pick a recent file. You can
  switch it off.
- *Upfit Check* in a window of its own, without the editor: `upfit --check`, or its entry in the Start menu.
- About window with version, licence and credits.
- Update check: from the second start on, at most once a day, Upfit asks GitHub whether there is a newer version and
  shows a small notice. It downloads and installs nothing and sends only its own version number. To switch it off, use
  *Help > About Upfit*.
- Installer for the current user, and a portable version.

**Import and export**

- Import of GTA V vehicles, ZModeler 3 projects, OBJ, glTF / GLB and FBX, with a report of what was kept, approximated
  or dropped. Export to OBJ.
- Cars keep all their liveries and their own .meta files. `package` takes a .yft directly.
- Export of `.yft`, `_hi.yft`, `.ytd` and `+hi.ytd`, with collision and breakable glass data.
- Textures at up to 4096 x 4096. Large liveries go into the `+hi.ytd`, with a 1024 copy in the `.ytd`. Larger ones are
  scaled down, and Preflight says so.
- Package builder for single player and FiveM, with *Install to game* and a way back.
- Display name and make, registered in the FiveM resource.
- Batch export of many projects, also into one FiveM resource. Projects that did not change are skipped.
- Model locking: vehicles their author has locked are not opened, also when the lock was set in ZModeler, and exports
  can be locked. A lock is a request, not a protection.
- Livery colour template: a PNG of the livery sheet coloured by direction.

**Modelling, UVs and materials**

- Mesh editing at vertex, edge, polygon and element level.
- Primitives, hand-built polygons, fill hole, bridge, break, connect and align.
- Copy, mirrored copy, instances, and conversion to ZModeler's dummy (an empty helper) or compound (one part with all
  its detail levels).
- Tools that move a part's own axis without moving its geometry.
- Circle and lasso selection, and disabled parts that stay visible but cannot be picked.
- UV editor with projection, unwrap, seams, pins, packing and layout export.
- Materials editor, and materials per selected polygon.
- Vertex paint, including light IDs, and ambient occlusion baked into textures or vertex colours.

**Sirens, bones and metadata**

- Siren pattern grid with playback on the model, and siren speed with the game's own speeds.
- Lighting editor for `carcols.meta`, and preview of the car's lights.
- Siren numbering by position, and one-click facing.
- `check` and the Lighting tab show how many bones a car uses and how many more sirens fit.
- A warning when a siren setting has more rows than the project's siren limit.
- Siren ids 255 and 65535 are reserved by the SirenSetting Limit Adjuster. Using one is an error in `check`, `package`,
  `verify` and the app's export.
- A project made for a larger siren limit than this version knows is read as 32. It keeps its setting, and a note says so.
- Bone list with checks for missing bones, hinges and slides with limits, collision editing, and a door angle wizard.
- Forms for `vehicles.meta`, `carvariations.meta` and `handling.meta`.

**Checks and library**

- *Preflight*: checks with explanations, one-click fixes and an on/off switch per project.
- `check` also runs the built-in add-ons' checks on a PC without an add-ons folder.
- A car that points at a siren setting that is not in its package is an error in `check`, `package`, `verify` and the app's export.
- *Upfit Check*: checks finished vehicle files, also from other tools, and repairs what it can after a preview and a
  backup.
- `verify --siren-limit 20|32` says whether players have the SirenSetting Limit Adjuster. Without it, siren ids above 255 are
  reported, but not changed unless two packs use the same one for different patterns. *Upfit Check* asks the same question.
- A note when a package names no author.
- Health report that compares a car with the game's own vehicles.
- Generated detail levels with a review step.
- Asset library for base cars and parts, with credits that follow into the package.
- Presets for materials, lighting, extras, bones and metadata.

**Add-ons**

- Lua scripts in a sandbox that can add forms, commands, panels, checks and exported files, and can change the model as
  one undo step. An add-on you install needs your permission before it changes a model or puts scripts into a package.
- Mod kit builder with a mod shop preview.
- Wizards for drawers and light bars.
- One-click tools: make a light flash, aim sirens, siren flash size, siren materials to top, fix detail level names,
  scale to size, siren colour sync.
- Files for the lighting plugins ULC, ELS and DLS (2 and 1.x), with their light stages played on the model, and siren
  tones for Luxart Vehicle Control v3.
- FiveM server registration for ESX, Qbox and QBCore, and LSPDFR backup registration.

**Workspaces and views**

- Upfit, ZModeler, Blender, Sirens only and Compact workspaces, with editable keys and colours. Workspaces can be
  saved and shared.
- Command search, and a ZModeler-style right-click menu in every view.
- Front, back, left, right, top and bottom views, and a four-view split.
- Reference images per view and on free planes.

**Projects and command line**

- Upfit project folders with autosave, crash recovery and saved undo history.
- `upfit-cli` with JSON output and a generated reference.
