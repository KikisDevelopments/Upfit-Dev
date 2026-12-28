# Writing Upfit add-ons

Upfit keeps its core lean; lighting controllers (ULC, ELS and DLS), packagers and
similar tools ship as **add-ons**: a folder with a manifest and a sandboxed **Lua 5.4** script.
Add-ons never draw UI. They *declare* forms, buttons, validators, exporters, importers and
preview states, and with host API v2 also commands, panels, 3D marks and checks; Upfit renders the forms, stores the data in the project (undo/redo, autosave,
crash recovery included), runs the validators in the package build and writes exported files
into the LML / FiveM packages.

There are two host API versions. **v1** add-ons store settings and add files to a package.
**v2** (`upfit_api = 2`) adds tools: read the model, change it as one undo step per action, add
menu commands, panels and dialogs, ask for a click in the 3D view, and list findings in
Preflight. v1 add-ons keep working unchanged.

This guide and the examples are under the MIT licence, so your add-on can have any licence you like.

## Folder and lifecycle

```text
my-addon/
  addon.toml     manifest (addon.json accepted too)
  main.lua       entry script (manifest `entry`)
  *.lua          optional modules, loaded with require("name")
  README.md      optional
```

Only `.toml .json .lua .md .txt` files are installed (4 MiB max). Installed add-ons live in
`%LOCALAPPDATA%/upfit/addons/<id>/` (override with `UPFIT_ADDONS_DIR` or `--addons-dir`):

| action | how | effect |
|---|---|---|
| install | `upfit-cli addon install <folder or .zip>` / Tools > Add-ons | manifest + API version checked and the script loaded in the sandbox BEFORE anything is copied; then one atomic folder rename. A zip may hold the files at its root or in one top folder. |
| replace | `install --replace` (`--allow-downgrade` for older versions) | the old folder moves to `parked/<id>_<n>` |
| enable / disable | `addon enable <id>`, `addon disable <id>` (user), `--project <dir>` (this project only, one undo step) | user flags in `<root>/addons.json`; project overrides in scene prop `upfit.addons.enabled`. A project can switch an add-on off, but not on again when you switched it off |
| uninstall | `addon uninstall <id>` | folder moves to `<root>/parked/<id>_<n>`; nothing is ever deleted |
| allow to change models | asked once when a v2 add-on with `scene.edit` is switched on; `addon allow-edit <id> [--revoke]` | stored in `<root>/addons.json`; installing or replacing the add-on asks again |
| run a command | `upfit-cli addon run <id> <command> <project> [--arg k=v] [--node NAME] [--out <new project>]` | one undo step, saved; `--allow-edit` allows changes for this run only |
| scaffold | `upfit-cli addon new <id> <dir>` | copy of the hello example with your id |

Built-in add-ons (listed in the [README](../README.md#built-in-add-ons)) are embedded in the binary from the repo's `addons/` folder and
load through exactly the same loader. Installing a user add-on with the same id overrides the
built-in until it is uninstalled.

An enabled add-on contributes to a package only when the project carries its data
(`upfit.addon.<id>`), so projects that never opened the add-on's form build byte-identical
packages.

## Manifest reference

| key | required | meaning |
|---|---|---|
| `id` | yes | 2-64 chars `a-z 0-9 _ -`, starts with a letter or digit; the install folder name |
| `name` | yes | display name |
| `version` | yes | semver `1.2.3[-pre]`; installs refuse downgrades unless asked |
| `upfit_api` | yes | host API major the add-on targets, `1` or `2` (string or integer). Other majors are listed as *incompatible* and never loaded. |
| `entry` | no | entry script, default `main.lua`; relative, no `..` |
| `capabilities` | no | any of `forms`, `validate`, `export`, `import`, `preview`, `actions`, `permission`; with `upfit_api = 2` also `scene.read`, `scene.edit`, `commands`, `panel`, `viewport`, `findings`; the host only calls the matching functions |
| `authors`, `licence` (or `license`), `description`, `homepage` | no | shown in the Add-ons panel |

Unknown keys are an error (typos would otherwise silently disable features).

## Script contract

The entry script **returns a table**. Static parts (`forms`, `actions`, `importers`) are read
once at load; functions are called by the host with `ctx` (the read-only project view below)
and `data` (this add-on's data: `{ <form id> = { <field id> = value } }`, defaults filled in).
A v1 script changes the project only by returning data or files.

### Changing the model (v2)

`command()`, `event()` and `fix()` may call the edit functions of `upfit.scene`. Their changes
are collected on a private copy and applied together when the function returns:

- One action is **one undo step**, named `<add-on name>: <action title>` (`scene.label` sets the title).
- If the script fails, a limit trips or one change is refused, **nothing** is changed. `pcall`
  does not hide a refused change.
- Reads inside the action see its own changes.
- A node id is valid for the current call. It keeps meaning the same node while the action adds
  and deletes others, but after the action ids can shift, so look nodes up again (or keep names).
- Units are metres and degrees in Upfit's space: Y up, the nose toward -Z.

`panel()`, `viewport()` and `findings()` may only read. A call without the capability fails with
an error that names it.

## Form schema

A form = `{ id, title, help?, scope = "vehicle"|"project", sections = { { id, title, help?,
collapsed?, fields = {...} } } }`. A field = `{ id, label, type, help?, default?, required? }`
plus type options:

| type | value | options | UI |
|---|---|---|---|
| `text` | string | `max_len`, `multiline`, `placeholder` | text box |
| `bool` | boolean | | checkbox |
| `int` | integer | `min`, `max`, `step` | drag value |
| `float` | number | `min`, `max`, `step` | drag value |
| `enum` | string | `options = { {value, label} }` (first = default) | combo |
| `extra` | integer or nil | | combo of the model's `extra_N` (+ none) |
| `extras` | list of integers | | checkbox row of the model's extras |
| `siren` | integer or nil | | combo of the model's sirens |
| `color` | `"#RRGGBB"` | | colour button |
| `list` | list of tables | `fields` (one level), `min`, `max`, `item_label = "{key}: {label}"` | table with add / remove / reorder |
| `node` | node name or nil | `filter` | searchable list of the model's nodes |
| `readonly` | never stored | `value = "identity.game_name"` (a path in `ctx`) | text the user can read, not change |

The host checks types, ranges, enum values, `required` and list sizes itself (finding code
`HOST/FORM`) before calling the script's validator. Committing a form = ONE undo step
(`SetSceneProp upfit.addon.<id>`), journaled like every other edit.

Actions: `{ id, label, help?, form?, confirm? }`. Importers: `{ id, label, help?, extensions }`.

## Host API reference

Generated from the code (`upfit_addons::docs`); the test `addons_docs_in_sync` fails when this
block is stale.

<!-- BEGIN generated host-api -->
### `ctx` (host API v1.1, read-only)

| path | type | meaning |
|---|---|---|
| `api` | integer | Host API major the add-on targets (1 or 2). |
| `api_minor` | integer | Host API minor of that major (v1: 1 = v1.1; v2: 0); 0 / absent on a 1.0 host. |
| `project_name` | string | Project (scene) name. |
| `model_name` | string | Spawn name: vehicles.meta modelName, else the project name; lower case. |
| `model_name_original` | string | v2: the same name in its own letter case (vehicles.meta, else the project name). |
| `livery_count` | integer | v2: liveries carvariations.meta lists for the model (0 = none or no carvariations.meta). |
| `seats` | integer | v2: seats of the car with the driver, counted by its `seat_dside_f`, `seat_pside_r1` ... bones; absent when the model has none. |
| `pack` | table | v2: the car is exported into a pack of several cars; absent otherwise. |
| `pack.name` | string | v2: resource folder of the pack. |
| `pack.cars` | list of strings | v2: package names of its cars, in order. |
| `vehicle_class` | string | vehicles.meta vehicleClass (`VC_EMERGENCY`), empty when unknown. |
| `nodes[]` | list of tables | Every scene node in scene order. |
| `nodes[].name` | string | Node / bone name. |
| `nodes[].parent` | string | Parent node name; absent for roots. |
| `nodes[].position` | list of 3 numbers | World position `{x, y, z}` as a 3-number list (metres). |
| `nodes[].kind` | string | `bone`, `mesh`, `group`, `layer` or `compound`. |
| `extras[]` | list of tables | `extra_N` bones present (`extra_ten` = 10), sorted by number. |
| `extras[].number` | integer | Extra number. |
| `extras[].bone` | string | Bone name as written in the model. |
| `extras[].position` | list of 3 numbers | World position of the extra bone. |
| `extras[].children` | list of strings | Names of every node below the extra. |
| `extras[].has_light` | boolean | A descendant uses an emissive / light shader or is a siren bone. |
| `extras[].sirens` | list of numbers | v1.1: `sirenN` numbers below the extra. |
| `extras[].light_center` | list of 3 numbers | v1.1: centre of the bounding box of the light meshes below the extra (world); absent when none. |
| `sirens[]` | list of tables | Union of `sirenN` bones and siren-setting entries, sorted by number. |
| `sirens[].number` | integer | Siren number (1-based). |
| `sirens[].color` | string | `#RRGGBB` from the siren setting; absent without an entry. |
| `sirens[].position` | list of 3 numbers | Bone world position; absent without a bone. |
| `sirens[].has_bone` | boolean | A `sirenN` bone exists. |
| `sirens[].in_setting` | boolean | The lighting editor's siren setting has this entry. |
| `siren_setting` | table | Summary of `upfit.carcols.sirens`; absent when the project has none. |
| `siren_setting.id` | integer | carcols siren setting id. |
| `siren_setting.name` | string | Setting name. |
| `siren_setting.count` | integer | Number of siren entries. |
| `siren_setting.bpm` | integer | Sequencer BPM. |
| `siren_setting.limit` | integer | Project siren limit (20, or 32 with the limit adjuster). |
| `siren_setting_full` | table | v1.1: the COMPLETE siren setting of the lighting editor (snake_case carcols fields: `id, name, time_multiplier, light_falloff_max, light_falloff_exponent, light_inner_cone_angle, light_outer_cone_angle, light_offset, texture_name, sequencer_bpm, left_head_light .. right_tail_light (sequencers), *_multiples, use_real_lights, sirens[] {rotation{delta,start,speed,sequencer,multiples,direction,sync_to_bpm}, flashiness{...}, corona{intensity,size,pull,face_camera}, color (ARGB integer), intensity, light_group, rotate, scale, scale_factor, flash, light, spot_light, cast_shadows}`); pass it (or a modified copy) to `upfit.siren_block`. Absent when the project has none. |
| `materials[]` | list of tables | Scene materials in order. |
| `materials[].name` | string | Material name. |
| `materials[].shader` | string | GTA shader name (empty for plain materials). |
| `materials[].uses` | integer | Sub-meshes using it. |
| `package` | table | Package metadata. |
| `package.title` | string | `upfit.meta.title` (empty when unset). |
| `package.author` | string | `upfit.meta.author` (empty when unset). |
| `package.meta_files` | list of strings | Metadata files the project carries (`vehicles.meta`, ...). |
| `package.siren_id` | integer | carvariations.meta sirenSettings id when set. |
| `package.name` | string | v2: final package name (`package --name X`). Only while a package or pack is built; `model_name` and `identity` follow it then. |
| `identity` | table | v2 only: the names and ids the package will carry (project meta files, else the exporter's police template). Also `upfit.scene.identity()`. Texts are empty when unset. |
| `identity.model_name` | string | v2: spawn name as written in vehicles.meta. |
| `identity.txd_name` | string | v2: vehicles.meta txdName. |
| `identity.handling_id` | string | v2: vehicles.meta handlingId. |
| `identity.game_name` | string | v2: vehicles.meta gameName, the key of the display name and what `GetDisplayNameFromVehicleModel` returns to scripts. |
| `identity.make_name` | string | v2: vehicles.meta vehicleMakeName, the key of the make's display name. |
| `identity.display_name` | string | v2: the text the project set as the car's name in game (`Cruiser`); the FiveM package registers it for `game_name`. Empty = not set. |
| `identity.display_make` | string | v2: the text the project set as the make (`Vapid`). Empty = not set. |
| `identity.audio_name_hash` | string | v2: vehicles.meta audioNameHash. |
| `identity.vehicle_type` | string | v2: vehicles.meta type (`VEHICLE_TYPE_CAR`). |
| `identity.vehicle_class` | string | v2: vehicles.meta vehicleClass (`VC_EMERGENCY`). |
| `identity.siren_id` | integer | v2: siren setting id the package will use (carvariations sirenSettings / carcols). |
| `identity.from_template` | boolean | v2: the project has no vehicles.meta yet; the texts are the template's. |
| `identity.game_name_problems[]` | list of tables | v2: what is wrong with `game_name`; empty = nothing found. Community-reported limits, not proven in the game. |
| `identity.game_name_problems[].code` | string | v2: `empty`, `too_long` (over 11), `characters` (not A-Z 0-9) or `no_letter`. |
| `identity.game_name_problems[].message` | string | v2: the same in plain words. |

### `upfit` table (scripts)

| name | meaning |
|---|---|
| `upfit.addon_id` | This add-on's id. |
| `upfit.api` | Host API major the add-on targets (1 or 2). |
| `upfit.api_minor` | Host API minor of that major. |
| `upfit.bits` | `upfit.bits(n)` -> the 32-character binary string of sequencer `n` (step 1 first). |
| `upfit.eval_data` | `upfit.eval_data(text)` -> list of the chunk's return values; runs `text` in an EMPTY environment (no functions, no globals) under the same limits, at most 4 MiB. For reading existing config files (e.g. a ulc.lua). |
| `upfit.from_bits` | `upfit.from_bits(s)` -> sequencer integer of a binary string (shorter strings are left-aligned), nil when invalid. |
| `upfit.log` | `upfit.log(...)`: info line in the add-on log (max 1000 lines; 200 per call, 4 KiB per line). |
| `upfit.merge_form` | `upfit.merge_form(form, mine, theirs [, {skip = {field ids}}])` -> `{data, filled, conflicts}`: fills one form's data with a library part's. A field at its default takes the part's value, `extras` fields get the part's numbers added, everything else the user set stays and is listed under `conflicts`. Test for it (`if upfit.merge_form then`) when the script must run on an older Upfit. |
| `upfit.quote` | `upfit.quote(s)` -> a Lua double-quoted string literal of `s` (escapes \\, ", control characters). |
| `upfit.siren_block` | `upfit.siren_block(setting [, {tag=, drop_id_name=, siren_comments=}])` -> XML node table of the carcols `<Item>` for a siren-setting table, written by the same code as the project's carcols.meta; `tag` renames the root (`Stage1`), `drop_id_name` removes `<id>`/`<name>` (DLS), `siren_comments` adds `<!-- Siren N -->` to each item. |
| `upfit.siren_from_block` | `upfit.siren_from_block(node)` -> `setting, missing`: a carcols / DLS-stage siren block node read back into a siren-setting table; absent setting-level elements take the editor defaults and are listed in `missing`. |
| `upfit.vanilla_siren` | `upfit.vanilla_siren(id)` -> full vanilla siren setting table (nil when unknown). |
| `upfit.vanilla_sirens` | `upfit.vanilla_sirens()` -> list of `{id, name, users, count}` of the vanilla carcols siren settings. |
| `upfit.warn` | `upfit.warn(...)`: warning line in the add-on log. |
| `upfit.xml_parse` | `upfit.xml_parse(text [, {comments = true}])` -> root node `{name, attrs, attr_order, kids, text}` (element order and attribute order kept, values decoded, text trimmed; with `comments` comment kids `{comment = text}`). Errors on malformed XML; at most 4 MiB, 200000 tags and 64 levels. |
| `upfit.xml_write` | `upfit.xml_write(node [, {indent = "\t", newline = "\r\n", declaration = <xml decl> or false, comment = text, final_newline = true}])` -> text. Policy: one element per line, `indent` per level, empty elements `<a x="1" />` (or `<a></a>` with `pair = true`), text-only elements on one line, attributes in `attr_order` then sorted (or list order for `{{name, value}}` lists), escaping of `& < > "`; mixed content refused. |

### Script entry points

| function | capability | contract |
|---|---|---|
| `forms / actions / importers` | `(table fields)` | Static declarations, read once at load (see the form schema). |
| `validate(ctx, data)` | `validate` | -> list of findings `{severity = "error" / "warning" / "info", code, message, form?, field?, item?}` (item = 0-based list row). |
| `export(ctx, data, layout)` | `export` | `layout` = `"lml"` or `"fivem"` -> list of `{path, contents, fxmanifest? = {lines}}`; paths relative to the layout root, no `..`, core files refused. v1.1: LML files under `gamefiles/` are copied into the GTA V folder by LML on install (the host adds install.xml `<ResourceFolders><GameFolder>gamefiles</GameFolder>`). |
| `export_fleet(fleet, cars, layout)` | `export` | Optional: one set of single-player files for all cars of a batch export. `fleet` = `{cars = {names}}`, `cars` = list of `{name, ctx, data}` (only cars with data of this add-on), `layout` = `"lml"` -> `{car = name, files = {{path, contents}}, findings? = findings}`: the files go into the package of `car`, and the other cars get no single-player files from this add-on. nil = every car keeps the files of `export`. Not called for one car. A script error or a wrong `car` is a warning, and every car keeps its own files. |
| `export_pack(pack, cars, layout)` | `export` | Optional: one set of files for a resource that holds several cars. `pack` = `{name, cars}`, `cars` = list of `{name, ctx, data}` (only cars with data of this add-on), `layout` = `"fivem"` -> `{files = {{path, contents, fxmanifest?}}, findings? = findings}`; an `error` finding marks the pack as not ok. Without the hook the files of every car's `export` go into the pack side by side, and two cars writing the same path are reported. The cars' own packages always use `export`. |
| `part_data(ctx, data, part)` | `forms` | Optional: a part of the car is saved to the library. `part` = `{name, sirens, extras, nodes}` (what is in it) -> the piece of `data` that belongs to it, `{form_id = {only those fields}}`, or nil. The host removes references to other sirens, extras and nodes from fields of those types; name what other fields refer to in `uses = {sirens = {}, extras = {}}`. Without the hook nothing is stored. |
| `merge_part(ctx, data, part)` | `forms` | Optional: a part with data of this add-on is being inserted; `ctx` and `data` are the project before it. `part` = `{name, data, sirens = {{from, to}}, extras = {{from, to?}}, nodes = {{from, to}}}`; fields of the types `siren`, `extra`, `extras`, `node` in `part.data` already have the project's numbers and names (none when there was no free number) -> `{data?, filled, skipped, conflicts}`, each a list of `{field?, message}`. Same undo step as the insert. Never replace what the user set: list it under `conflicts`. |
| `preview_states(ctx, data)` | `preview` | -> list of `{id, label, extras_on, extras_off, sirens_lit, sirens_steady, help?, pattern?}`; v1.1 `pattern = {bpm, time_multiplier?, siren_setting? (full setting table), sirens? = {{id, sequencer, multiples?, color?}}, extras? = {{id, sequencer}}, note?}` is played on the model (sequencer = 32-bit carcols pattern, step 1 = highest bit). |
| `import(importer_id, text, ctx)` | `import` | -> new data table `{form_id = {...}}` (defaults filled by the host; the host stores it as one undo step). |
| `action(id, ctx, data)` | `actions` | -> `{data? = new data, messages? = findings}`. |
| `check_import(file)` | `permission` | May this `.yft` be opened for editing? Asked before any geometry is built. `file` = `{resource_type, size, content_size, read(offset, count), content(offset, count)}`: the two functions return bytes of the file / of its decompressed content as a string and work during the call only. -> nil (no opinion), or `{verdict = "allowed"}`, `{verdict = "restricted_by_author", message = text, author? = text}`, `{verdict = "unknown", reason = text}`, `{verdict = "no_opinion"}`. Restricted and unknown refuse the import; allowed never overrides a refusal of another check. A script error counts as unknown. |

### Limits (defaults, per host call)

| limit | default |
|---|---|
| instructions | 200000000 |
| wall-clock time | 3000 ms |
| Lua heap (whole add-on) | 64 MiB |
| memory Upfit keeps for the script during a call | 64 MiB |
| tables inside tables handed to Upfit | 64 levels |

### Field types (form schema)

`text`, `bool`, `int`, `float`, `enum`, `extra`, `extras`, `siren`, `color`, `list` (v1.1: `fixed = true`), `node` (v1.1, `filter`), `readonly` (`value = "identity.game_name"`, a path in `ctx`; shown, never stored) (see the table above).

### Capabilities

| capability | `upfit_api` | what the user is told |
|---|---|---|
| `forms` | 1 | Shows its own settings and stores them in your project |
| `validate` | 1 | Checks its settings and warns about problems |
| `export` | 1 | Adds its own files to the packages you build |
| `import` | 1 | Reads a settings file you pick |
| `preview` | 1 | Shows light stages on the model |
| `actions` | 1 | Has buttons that change its own settings |
| `permission` | 1 | Decides whether a model file may be opened for editing |
| `scene.read` | 2 | Reads your model: parts, bones, materials, sizes and vehicle settings |
| `scene.edit` | 2 | Changes your model: names, places, materials, vehicle settings, adding and deleting parts. Every change can be undone |
| `commands` | 2 | Adds commands to the menus |
| `panel` | 2 | Has its own panel or windows |
| `viewport` | 2 | Marks parts in the 3D view and asks you to click on parts |
| `findings` | 2 | Adds its own checks to Preflight |
| `library` | 2 | Looks through your Asset Library and puts parts from it into your model |
| `export.scripts` | 1 | Puts scripts into the packages you build. Scripts run on the game or server that gets the package |

### Host API v2 (`upfit_api = 2`)

Everything above stays the same for v2 add-ons (`upfit.api` and `ctx.api` are 2). The rest of this block needs v2. Calls are added over time without a new number: a script that must also run on an older Upfit tests for them (`if upfit.scene.add_collision then`).

#### v2 entry points

| name | capability | contract |
|---|---|---|
| `commands` | `commands` | List of `{id, title, help?, places? = {"tools", "node", "modify"}, filter?, keywords?, args? = form fields, confirm?}`. No `places` = Tools menu, under *Add-on tools*. |
| `command(id, args, node)` | `commands` | Run a command. `args` = its arguments, checked and with defaults; `node` = the node it was chosen on, else nil. May edit. |
| `panels` | `panel` | List of `{id, title, kind = "dock" or "dialog", help?}`. |
| `panel(panel_id, state)` | `panel` | -> `{title?, widgets = {...}}`. `state` = widget id -> current value. Asked again after every event and document change; may only read. |
| `event(panel_id, event, state)` | `panel` | Something happened (events below). May edit. |
| `viewport(panel_id, state)` | `viewport` | -> `{pick?, overlays?, display?}` or nil; holds while the panel is open. May only read. |
| `checks` | `findings` | List of `{id, title, category, severity = "warning", enabled = true, explanation, hint?, fix = false, replaces? = {ids}}`; listed as `<add-on id>/<id>`. |
| `findings()` | `findings` | -> list of `{check, message, severity?, nodes?, materials?, fix? = {label, action, args?}}`. Runs after document changes with 500 ms at most; may only read. |
| `fix(action, args)` | `findings` | The user pressed Fix. May edit. |

#### `upfit.scene`: read (`scene.read`)

| name | meaning |
|---|---|
| `info` | `info()` -> `{name, space, nodes, meshes, materials, textures, vertices, triangles}`. |
| `nodes` | `nodes({parent=, kind=, name=, has_mesh=, offset=1, limit=200})` -> `{items, total, next}`: node summaries in scene order, `parent` = only children of that id, `name` with `*` wildcards; `next` = offset of the next page or nil; `limit` at most 1000. |
| `node` | `node(id)` -> the summary plus `path, children, local, world` (each `{position, rotation, scale, matrix}`; rotation = XYZ degrees, matrix = 16 numbers by column), `props`, `long_props` (sizes of values over 4 KB: read them with `prop`) and `mesh` (as `mesh(id)`). A summary is `{id, name, kind, parent, child_count, visible, disabled, level, vertices, triangles, position}`; `level` = `"L0"`..`"L4"`, `"COL"` or nil; `position` = world. |
| `find` | `find(name_or_path)` -> id or nil. A path (`chassis/door_dside_f`) is matched from the top or from any node down; a name takes the first exact match, then ignoring case, then ignoring `[ ]` around it (`wheel_lf` finds `[wheel_lf]`). |
| `prop` | `prop(id, key)` -> text or nil. |
| `bounds` | `bounds(id)` -> `{min, max, center, size}` of the geometry of the node and everything below it, in the world (collision meshes left out); nil when there is none. |
| `mesh` | `mesh(id)` -> `{vertices, triangles, level, bounds, uv_channels, color_sets, users, submeshes = {{index, material, triangles}}}` of the node's own geometry, nil when it has none; `users` = nodes sharing the geometry. |
| `bones` | `bones()` -> the skeleton the exporter builds: list of `{id, name, parent, role, tag, light_id, levels, joint, joint_source}` (`id` nil for a generated root, `parent` = bone name, `joint` = text as in `upfit.joint`). |
| `materials` | `materials({name=, shader=, offset=1, limit=200})` -> `{items = {{id, name, shader, uses, edited}}, total, next}`; ids are places in the material list (0 = top). |
| `material` | `material(id)` -> `{id, name, shader, preset, uses, edited, params = {{name, kind, value}}, textures = {{slot, name}}}`: the block that will be exported; `kind` = `vector`, `texture`, `constant` or `runtime` (the last two cannot be set). |
| `textures` | `textures({offset=1, limit=200})` -> `{items = {{name, width, height, mips, format}}, total, next}`. |
| `selection` | `selection()` -> list of selected node ids. |
| `selected_faces` | `selected_faces()` -> `{node, faces}`: the faces selected in the mesh tools when the action started, nil when there are none. Faces are numbered from 0 within the node's geometry. |
| `face_at` | `face_at(id, {x, y, z})` -> `face, distance`: the face of the node's own geometry closest to a world point (such as a `point` pick). |
| `faces` | `faces(id, {linked_to = face or {faces}, submesh =, min = {x, y, z}, max = {x, y, z}})` -> list of face numbers that match everything given: connected to a face, in one entry of `mesh(id).submeshes`, centre inside a world box. Numbers hold until the geometry changes. |
| `texture_colors` | `texture_colors(id or {ids}, {below = false, submesh =, slot = "DiffuseSampler"})` -> list of `{material, texture, color, rgb, alpha, share, samples, partial, problem}`, largest area first: the average colour of the texture under the faces, per material. `color` = `"#RRGGBB"`, `rgb` = the same as 0..1; transparent pixels count less, `alpha` is their mean; `share` = part of the surface. The material's tint is not in it. `below` adds the geometry below the node (collision left out). `color` is nil when the texture cannot be read (`problem` says why). At most 2048 pixels per material and 0.25 s per call (`partial` = cut short). |
| `facing` | `facing(id)` -> `{yaw, pitch, roll}` in degrees, vehicle terms (yaw 0 = front, 90 = the car's left, 180 = rear: the sign of the carcols `delta`). |
| `context` | `context()` -> the v1 `ctx` table (extras, sirens, siren setting, package ...). |
| `identity` | `identity()` -> the names and ids the package will carry: `{model_name, txd_name, handling_id, game_name, make_name, display_name, display_make, audio_name_hash, vehicle_type, vehicle_class, siren_id, from_template, game_name_problems = {{code, message}}}`. The same table is `ctx.identity` in `validate`, `export` ... of a v2 add-on (fields: the `identity` rows of the `ctx` table). |
| `meta` | `meta(file, field)` -> text or nil; `file` = `vehicles`, `handling` or `project` (`author`, `title`, `credits`, `display_name`, `make_name`: the last two are the texts the game shows for the car and its make). |
| `name_taken` | `name_taken(name, [except_id])` -> is there a node whose bone name is the same (case, `_L0`..`_L4` and `[ ]` ignored)? The exporter merges such nodes into one bone. |
| `unique_name` | `unique_name(name)` -> `name`, or the next free one (`siren1` -> `siren2`, `bar` -> `bar_copy`). |

#### `upfit.scene`: edit (`scene.edit`)

| name | meaning |
|---|---|
| `label` | `label(text)`: what the undo entry says after the add-on's name (default: the command title / button text). |
| `rename` | `rename(id, name)`. The chassis cannot be renamed. |
| `reparent` | `reparent(id, parent_id or nil, {keep_world = true})`: move under another node, at the end (nil = top level). |
| `set_transform` | `set_transform(id, {position=, rotation=, scale=} or {matrix=})`: replace parts of the LOCAL transform (rotation = XYZ degrees). Children follow. |
| `move` | `move(id, {x, y, z}, ["world" \| "local"])`: metres, default world. |
| `move_to` | `move_to(id, {x, y, z})`: put the node's origin at a world point. |
| `rotate` | `rotate(id, axis, degrees, ["local" \| "world"])`: about the node's own origin; axis `"x"`, `"y"`, `"z"` or a vector; default its own axes. |
| `scale` | `scale(id, factor or {x, y, z})`: along its own axes, multiplied onto the current scale. |
| `set_facing` | `set_facing(id, yaw)`: turn the node's axes to face a direction (degrees as in `facing`); geometry and children stay where they are. |
| `center_axis` | `center_axis(id)`: put the node's origin at the centre of its geometry; nothing moves in the world. |
| `reset_axis` | `reset_axis(id, ["orientation" \| "full"])`: axes parallel to the world with scale 1 (a scale is baked into the geometry); `full` also puts the origin at the world origin. Default orientation; nothing moves in the world. |
| `set_joint` | `set_joint(id, {type = "hinge" or "slide" or "none", axis = "X"/"Y"/"Z", min=, max=} or nil)`: how a bone moves. Axes are the bone's own (+X right, +Y front, +Z up when unturned); `min` / `max` are degrees for a hinge, metres for a slide, 0 = as modelled, so a drawer that comes out 0.5 m to the rear is `{type = "slide", axis = "Y", min = -0.5}`. nil goes back to the default for the name. The part also needs collision (`add_collision`), and its name decides what opens it in the game. |
| `set_prop` | `set_prop(id, key, text or nil)`: node property (nil removes it). Light IDs stored per vertex are `upfit.vertex_ids` = `"<vertices>:<id>"`. |
| `create_dummy` | `create_dummy({name=, parent=, position=, rotation=, scale=, props=})` -> id. `position` = world; no `parent` = under the chassis (top level without one). The name must be free. |
| `duplicate` | `duplicate(id, {name=, parent=, offset=, children = true, mirror = "x", instance = false})` -> `new_id, {{from, to}, ...}`. Rules of the Copy tool: free names, new geometry unless `instance`. |
| `delete` | `delete(id or {ids})`: with everything below. Refused for top-level nodes and anything holding the chassis. |
| `detach` | `detach(id, submesh or {faces}, {name=, keep = false})` -> id: move one entry of `mesh(id).submeshes` (by `index`), or a list of faces (from `faces`, `face_at`, `selected_faces`), into a new mesh node beside it; `keep` leaves it in the source too. |
| `add_collision` | `add_collision(id, {shape = "box", size=, center=, offset=, surface=})` -> `id, bone`: give the bone the part belongs to a collision shape. The box is fitted to the part and everything below it, along the part's own axes; `size` (metres) and `center` (world point) replace the fitted ones, `offset` (metres, part's axes) moves it. `shape = "hull"` wraps the geometry instead (`max_triangles`, 64). `surface` = a name such as `"CAR_METAL"` or its number (default: what vanilla uses for that part). |
| `make_compound` | `make_compound(id)`: Convert to Compound (the node's mesh becomes detail level L0) -> id of the part. |
| `select` | `select({ids})`: the selection after the action (not an undo step by itself). |
| `set_param` | `set_param(material_id, name, value)`: number (first component), up to 4 numbers, or a texture name / `false` (empty) for a texture slot. |
| `set_shader` | `set_shader(material_id, shader)`: values that exist in both shaders are kept. |
| `assign_material` | `assign_material(id, material_id, [submesh])`: whole geometry of the node, or one entry of `mesh(id).submeshes` by its `index`. |
| `duplicate_material` | `duplicate_material(material_id, name)` -> id of the copy (added at the end). |
| `move_material` | `move_material(material_id, to)`: change its place in the material list (0 = top) -> its new id; the ids of the materials in between shift by one. |
| `set_meta` | `set_meta(file, field, value)`: `vehicles` / `handling` field of the project's own model, or `project` `author` / `title` / `credits` / `display_name` / `make_name`. |
| `set_siren_setting` | `set_siren_setting(table)`: replace the whole siren setting (`context().siren_setting_full`, changed). |

#### `upfit.library` (`library`)

| name | meaning |
|---|---|
| `list` | `upfit.library.list({text=, section=, category=, tags = {}, offset=1, limit=200})` -> `{items, total, next}`: assets of the user's Asset Library, `section` = `"base"`, `"vehicle"` or `"universal"`. An item is `{id, name, section, category, tags, description, fits_base, author, credit_line, terms, attach_bone, sirens, triangles, size}` (`size` = `{x, y, z}` in metres or nil). An error when no library is set up. Capability `library`. |
| `insert` | `upfit.library.insert(asset_id, {parent=, position=, offset=, rotation=, merge_materials = true, shift_sirens = true, allow_over_limit = false})` -> `id, {roots, nodes, attached_to, siren_map = {{from, to}}, warnings}`: put a part into the model. It goes to the top level and is fixed to the body of the car (`attached_to` = nil), in the place its stored attach point says; `parent` (node id) puts it under that node, so that it moves with it, `position` (world) or `offset` / `rotation` (metres / XYZ degrees at the parent or attach point) put it elsewhere; siren numbers move to free slots; its credits are kept with the project. `id` = its first top node. Whole cars (`base`) are refused. Capabilities `library` and `scene.edit`; part of the action's one undo step. |

#### `upfit.ui`

| name | meaning |
|---|---|
| `notify` | `upfit.ui.notify(text, ["info" \| "warning" \| "error"])`: a message for the user after the call (at most 20 per call). Needs no capability. |
| `open` | `upfit.ui.open(panel_id)`: show a panel or dialog after the call. Capability `panel`. |
| `close` | `upfit.ui.close([panel_id])`: close it (default: the panel the event came from). Capability `panel`. |
| `set` | `upfit.ui.set(widget_id, value, [panel_id])`: change what an input widget holds (nil = empty). Capability `panel`. |

#### Widgets

Without `value` an input shows what the user entered last.

| type | fields | `changed` value |
|---|---|---|
| `label` | `text, style = "normal" / "title" / "strong" / "dim"` |  |
| `button` | `id, text, primary, help, enabled` | (`clicked`) |
| `text` | `id, label, value, placeholder, multiline, help, enabled` | text |
| `number` | `id, label, value, min, max, step, integer, unit, help, enabled` | number |
| `slider` | `id, label, value, min, max, step, unit, help, enabled` | number |
| `checkbox` | `id, label, value, help, enabled` | true / false |
| `dropdown` | `id, label, value, options = {{value, label}}, help, enabled` | the option's `value` |
| `list` | `id, label, items = {{id, label, detail?, node?, severity?}}, value, multi, empty, enabled` | list of selected row ids (text) |
| `node_picker` | `id, label, value, filter, help, enabled` | node id or nil |
| `color` | `id, label, value, help, enabled` | `#RRGGBB` |
| `group` | `title, collapsed, children` |  |
| `row` | `children` (side by side) |  |
| `separator` |  |  |
| `progress` | `value` (0 to 1), `text` |  |
| `notice` | `text, severity = "info" / "warning" / "error"` |  |

#### Events

`{kind = "opened"}`, `{kind = "closed"}`, `{kind = "clicked", id}`, `{kind = "changed", id, value}`, `{kind = "picked", id, node?, point?}`, `{kind = "pick_cancelled", id}`.

#### Viewport

- `pick = {id, kind = "node" or "point", prompt, filter?}`: the answer is a `picked` or `pick_cancelled` event with that `id`.
- `display = {{node, subtree = false, tint = "#RRGGBB"?, hide = false, ghost = false}}`.
- `overlays`: a place (`at`, `from`, `to`) is exactly one of `{node = id}`, `{bone = name}`, `{point = {x, y, z}}`.

| overlay | fields |
|---|---|
| `line` | `from, to, color` |
| `ring` | `at, radius?, color` (no radius = fixed size on screen) |
| `label` | `at, text, color` |
| `marker` | `at, color` |

#### Node filter

`{kinds = {...}, name = "siren*", has_mesh = true}`, all optional. Kinds: `bone`, `mesh`, `group`, `layer`, `compound`.

#### Check categories

`textures`, `materials`, `lods`, `glass`, `lights`, `sirens`, `ids`, `rig`, `joints`, `collision`, `meta`, `package`, `budget`, `kits`, `files`

#### v2 limits

| limit | value |
|---|---|
| items per page | 1000 (200 by default) |
| changes per action | 5000 |
| vertices one action may add by copying | 5000000 |
| property value | 1024 KiB |
| widgets per panel / nesting | 1000 / 8 |
| list rows and dropdown options per panel | 5000 |
| overlays / display overrides | 500 / 5000 |
| findings per run | 500 |
| commands / panels / checks | 64 / 16 / 64 |
<!-- END generated host-api -->

## Library parts and packs

**A library part can carry add-on data**: a light bar saved with its ULC buttons brings
them into the next car. Two optional functions do it: `part_data` picks what belongs to the part when
it is saved, `merge_part` puts it into another project when it is inserted. The host renumbers siren,
extra and node fields in between and keeps everything in the undo step of the insert. The part's data is
in `addons.json` in the asset's folder. `upfit.merge_form` does the usual merge. `upfit.library.insert`
does not merge add-on data; it says so in `warnings`.

**A pack holds several cars in one FiveM resource.** With the optional function `export_pack` an add-on
writes one set of files for all of them. Examples: `addons/ulc/gen.lua` (one `ulc.lua` with a config per
car), `addons/lvc` (one plugin folder), `addons/fivem_register` (one `server_setup`).

**A batch export of several cars for single player** keeps one package per car. With the optional
function `export_fleet` an add-on puts one set of files for all of them into the package of
the car it names. It returns nil unless the user asked for that, as `addons/lspdfr_backup` does ("Take in
all cars of a batch export").

## Sandbox

Scripts get Lua's `base` (without `dofile`, `loadfile`, `load`, `collectgarbage`, `print`,
`xpcall`), `table`, `string` (without `string.dump`), `math` and `utf8`. There is no `io`, `os`,
`debug`, `package`, `coroutine`, no C modules, no bytecode, no file or network access;
`require` only finds `.lua` files inside the add-on. Each host call runs under an instruction
budget, a wall-clock deadline and a heap cap (table above); a tripped limit cannot be swallowed
by `pcall`. Every failure (syntax, runtime error, limit, bad return shape) is reported as an
error for that add-on; Upfit itself keeps running and the package build turns it into a warning.

Some standard functions are replaced so that the limits always hold: `string.find`, `match`,
`gmatch`, `gsub`, `rep` and `format`, and the `table` functions give the same results but stop when
the time is over; `setmetatable` refuses a metatable with `__gc`.

An add-on zip may hold at most 5000 entries, 1000 text files and 4 MiB of text. File names and the
add-on id must be names Windows can store (no `con`, no `..`, no trailing dot or space); the ids
`parked` and `staging` are taken.

## Walkthrough: `addons/_example`

The hello-world add-on (id `hello`) exercises every capability. Its manifest:

```toml
id = "hello"
name = "Hello example"
version = "1.0.0"
authors = ["Upfit"]
licence = "MIT"
description = "Minimal example add-on: one form, a validator, an exporter, an action and a preview state."
upfit_api = "1"
entry = "main.lua"
capabilities = ["forms", "validate", "export", "preview", "actions", "import"]
```

`main.lua`, piece by piece:

1. **Form** `hello` with a `text` greeting (default `"Hello"`, max 40 characters), a `bool`
   "Shout" and an `extra` "Lamp extra". Upfit renders it and stores
   `{"hello": {"greeting": "Hello", "loud": false}}` in `upfit.addon.hello` on commit.
2. **Validator**: if a lamp extra is chosen that the model does not have, it returns
   `{severity = "error", code = "HELLO/E1", message = ..., form = "hello", field = "lamp"}`
   (the UI jumps to that field). It also calls `upfit.log`.
3. **Exporter**: returns `hello/hello.txt` with `"<greeting>, <model name>!"` for both layouts
   and, for FiveM, an extra `fxmanifest.lua` line.
4. **Preview state** `lamp`: the chosen extra on, so the viewport can show it.
5. **Action** `reset`: returns new data (greeting back to "Hello") plus an info message; the
   host commits the data as one undo step.
6. **Importer** `txt`: the user picks a text file; its contents become the greeting.

Try it:

```text
upfit-cli addon new my-addon my-addon                 # scaffold from this example
upfit-cli addon install my-addon --addons-dir test-addons
upfit-cli --json addon validate my-addon my.upfit --addons-dir test-addons
upfit-cli addon run-export my-addon my.upfit --out test-export --addons-dir test-addons
```

## Walkthrough: `addons/_example_tools`

"Tidy names" (id `tidy_names`) is a tool: it finds part names with spaces, capitals or odd
characters and renames them. It uses every v2 surface. Its manifest:

```toml
id = "tidy_names"
name = "Tidy names (example)"
version = "1.0.0"
authors = ["Upfit"]
licence = "MIT"
description = "Example of a tool add-on: finds part names with spaces, capitals or odd characters and tidies them."
upfit_api = 2
capabilities = ["scene.read", "scene.edit", "commands", "panel", "viewport", "findings"]
```

`main.lua`, piece by piece:

1. **Declarations** `M.commands`, `M.panels`, `M.checks`: one command for the Tools menu and the
   right-click menu of parts, one dock panel, one check with a fix.
2. **`problems()`** reads every node with `scene.nodes`, page by page, and keeps the untidy ones.
3. **`M.command`** renames one part (`node`) or all of them. However many it renames, that is one
   undo step. `ui.notify` tells the user the result.
4. **`M.panel`** returns the widgets: the list, a text field and three buttons, which are off
   until a part is chosen. It never stores values: `state` has them.
5. **`M.event`** reacts. "Rename" sets the undo label, renames and selects the part. "Move under
   'to_check'" creates a dummy and moves the part below it: two changes, one undo step.
6. **`M.viewport`** asks for a click after "Pick in the view" and marks the chosen part with a
   ring and a label. The click arrives in `M.event` as `picked`.
7. **`M.findings`** returns one finding per untidy name with the node for Go to and a fix;
   **`M.fix`** runs it.

Try it without the app:

```text
upfit-cli addon install addons/_example_tools --addons-dir test-addons
upfit-cli addon run tidy_names tidy my.upfit --allow-edit --addons-dir test-addons
upfit-cli check my.upfit --addons-dir test-addons
upfit-cli check my.upfit --fix tidy_names/untidy --allow-edit --addons-dir test-addons
```

## The ULC add-on

`addons/ulc` is the first real add-on: a form for ULC's per-vehicle config, a `ulc.lua`
generator (FiveM layout), validators against the model and one preview state per button and
trigger. See `addons/ulc/README.md`.
