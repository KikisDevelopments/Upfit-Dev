# Architecture

Upfit is one Cargo workspace. Two of its packages are programs, in [apps/](../apps): `upfit-app` (the desktop app) and
`upfit-cli`. The others, in [crates/](../crates), are libraries without a user interface, and both programs call the same code
in them.

## How data flows

```mermaid
flowchart LR
  z3d[".z3d"] --> rz["upfit-z3d"]
  yft[".yft / .ytd, OBJ, glTF, FBX"] --> im["upfit-import"]
  rz --> sc["Scene (upfit-scene)"]
  im --> sc
  sc <--> pr["upfit-project: .upfit folder, undo journal"]
  ed["mesh, UV, LOD, bake, kits, library, add-ons"] -- "undoable edits" --> sc
  sc --> ex["upfit-export"]
  ex --> pk["LML package, FiveM resource"]
```

1. **Import.** `upfit-z3d` or `upfit-import` turns a file into a `Scene`: nodes, meshes, materials, textures and
   properties. For `.yft` files the author lock is checked before any geometry is built.
2. **Edit.** Every change is a `SceneEdit` that knows its own inverse. The project writes it to a journal, and
   undo, autosave and crash recovery are built on that. Metadata, siren settings and add-on data are stored as
   scene properties, so they are undone the same way.
3. **Export.** `upfit-export` builds the vehicle files with the writer in `upfit-rage`, runs the checks, and
   writes the packages with the metadata from `upfit-meta`.

## Crates and what they depend on

Normal dependencies only. Crates used only in tests are left out.

| Crate | What it holds | Depends on (without the `upfit-` prefix) |
|---|---|---|
| `upfit-limits` | Caps for the sizes and depths a file may claim | none |
| `upfit-scene` | The scene, and every edit with its inverse | none |
| `upfit-meta` | `vehicles`, `carcols`, `carvariations` and `handling.meta` | none |
| `upfit-sdk` | The types an add-on and Upfit exchange (MIT licence) | none |
| `upfit-verify` | *Upfit Check*. It checks files of any origin, so it has its own tolerant reader | none |
| `upfit-rage` | Reader and writer of `.yft`, `.ytd` and related game files | limits |
| `upfit-z3d` | Reader of ZModeler 3 projects | scene, limits |
| `upfit-mesh` | Mesh and UV editing | scene |
| `upfit-project` | The `.upfit` folder and its journal | scene, meta, limits |
| `upfit-bake` | Ambient occlusion and render to texture | scene, project, mesh |
| `upfit-lod` | Generated detail levels | scene, project, mesh |
| `upfit-library` | Asset library, presets, credits, siren numbering | scene, project, meta |
| `upfit-export` | Vehicle files, packages, checks, install | scene, project, meta, library, rage, z3d, limits |
| `upfit-kits` | Mod kits | scene, meta, export |
| `upfit-import` | `.yft`, OBJ, glTF and FBX to scene | scene, project, mesh, rage, sdk, export, limits |
| `upfit-addons` | Finds and runs add-ons | sdk, scene, project, meta, mesh, lod, bake, library, export |
| `upfit-presence` | Discord status over a local pipe, only in the app | none |
| `upfit-update` | Update check: a signed file over HTTPS, only in the app. After a click it also gets, checks and starts the installer | none |
| `upfit-cli`, `upfit-app` | The programs | all of the above (`upfit-limits` only through the others) |

`upfit-rage` knows only the game's file formats, and `upfit-scene` knows no file format of the game or of
ZModeler. The importers and the exporter translate between them.

## Where add-ons hook in

`upfit-addons` finds add-ons, runs their Lua in a
sandbox and turns the results into normal edits, files and findings.

| Hook | What the add-on returns | Where Upfit uses it |
|---|---|---|
| Forms | Field descriptions | Shown by the app, stored in the project |
| Commands and panels | Edits and widgets | Menus, dock tabs, `upfit-cli addon run`; one undo step per action |
| Checks | Findings, with an optional fix | Preflight and `upfit-cli check` |
| Export | File names and text | The package builder in `upfit-export` |
| Permission check | Allowed, refused or unknown | `upfit-import`, before a `.yft` is opened |
| Preview states | Lit sirens and visible extras | The 3D view |

The built-in add-ons are in [addons/](../addons) and are embedded in the programs when they are compiled. The list
is in [builtin.rs](../crates/upfit-addons/src/builtin.rs). Mod kits are the exception: they are written in Rust and
only use the add-on switch.

## Where to read about a format

The comment at the top of each module says what is known and where it comes from. Good places to start:

| Topic | Read |
|---|---|
| ZModeler `.z3d` | [z3d.md](formats/z3d.md), [upfit-z3d](../crates/upfit-z3d/src/lib.rs) |
| Upfit projects (`.upfit`) | [upfit-project](../crates/upfit-project/src/lib.rs) |
| Game resource files | [upfit-rage](../crates/upfit-rage/src/lib.rs) |
| Rules an exported vehicle has to meet | [validate.rs](../crates/upfit-rage/src/validate.rs), [registry.rs](../crates/upfit-export/src/checks/registry.rs) |
| Collision and joints | [collision.rs](../crates/upfit-export/src/collision.rs), [joint.rs](../crates/upfit-scene/src/joint.rs) |
| Glass | [glass.rs](../crates/upfit-export/src/glass.rs) |
| Sirens and lights | [carcols.rs](../crates/upfit-meta/src/carcols.rs) |
| Packages | [package.rs](../crates/upfit-export/src/package.rs) |
| Mod kits | [kits.rs](../crates/upfit-meta/src/kits.rs) |
| Model lock | Upfit's record: [lock.rs](../crates/upfit-rage/src/lock.rs). Recognising and writing the lock ZModeler looks for: [upfit-lockmark](../crates/upfit-lockmark/src/lib.rs). Locking an export: [lock.rs](../crates/upfit-export/src/lock.rs), feature `export-lock` |
| Add-on API | [addons.md](addons.md) |
