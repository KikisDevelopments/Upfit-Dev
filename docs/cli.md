# upfit-cli reference

Generated from the built-in help (`upfit-cli gen-docs > docs/cli.md`; test `cli_docs_in_sync` keeps it current).

Global flags on every command: `--json` (one JSON document on stdout; errors as `{"ok": false, "error": ...}`), `--quiet`, `--strict`.
Exit codes: `0` ok, `1` findings / warnings with `--strict` (and a preset preview that would be refused), `2` wrong usage (for `verify` also: errors found), `3` failure (for `validate` also: errors found).
A command line that parses but lacks something, such as the name of a car without one, is a failure (`3`).

## `upfit-cli`

```text
Upfit - GTA V vehicle studio tools (headless)

Usage: upfit-cli [OPTIONS] <COMMAND>

Commands:
  z3d             ZModeler3 .z3d tools
  export-glb      Export a .z3d scene to glTF binary (.glb)
  export          Export a project or .z3d as a GTA V vehicle (.yft, _hi.yft, .ytd, +hi.ytd) + validation
  export-vehicle  Alias of `export` with the older positional form: export-vehicle <file.z3d> <outdir>
  validate        Preflight validation of vehicle .yft and .ytd files or whole package directories (every .yft/.ytd below them, e.g. an LML package). Each .yft is checked with its own <name>.ytd / <name>+hi.ytd for texture resolution (rule 19/R9)
  verify          Check files Upfit did NOT make: vehicle metas, dlc packs, FiveM resources and emergency add-on configs; one file, a pack or a folder of packs. Reports known mistakes, says what it did not read, and can repair some of them after a backup
  batch           Batch re-export: many projects / .z3d files (folders scanned) -> one package each (+ FiveM pack)
  health          Model health: per-LOD triangles vs vanilla medians, buffers, textures, shaders, bones, findings
  check           Every finding of the project: scene checks, model health and the checks of add-ons, with the project's own on / off and level settings; --fix runs one-click fixes
  preset          Presets in the Asset Library: list, show, save, preview, apply, export-zip, import-zip, park
  meta            Project metadata (vehicles / handling / carvariations / carcols .meta): show, get, set, init
  lighting        Lighting: show, export-carcols, import-carcols, apply-preset
  project         Project: info, history, undo-to
  addon           Add-ons: list, info, install, uninstall, enable, disable, allow-edit, allow-scripts, run, run-export, validate, preview-states, data, import, new
  lod             Auto-LOD: plan, generate, status, accept, reject
  mesh            Mesh editing: info, weld, recalc-normals, flip, detach, attach; local axes: axis ...; to-compound; create and patch: primitive, polygon, fill-hole, bridge, break, connect, align, select-info
  node            Objects: copy (with children, mirrored, instance), mirror; align, disable
  uv              UV editing: info, channels, add-channel, copy-channel, remove-channel, project, unwrap, pack, seams, export-layout
  kit             Mod kits: list, add, add-entry, unmark, remove, set, import, link, preview, validate, scan-ids, free-id, templates
  import          Model import: info, yft, obj, gltf, fbx; OBJ export is `export obj`
  rpf             GTA V archives (dlc.rpf, vehicles.rpf): list, extract, build
  refimage        Background reference images: list, add, set, calibrate, remove
  instance        Instances / linked copies: list, of, unique, replace
  bake            Baking: ao (texture, vertex colour, render to texture)
  package         Build the LML package + FiveM resource from a project, a finished car (.yft), a .z3d or an exported car
  install         Install an LML package into <GTA>/lml and list it in mods.xml (earlier Upfit test packages are moved out)
  uninstall       Uninstall the last Upfit install and put back what it had moved out
  library         Asset Library: init, list, add-base, add-part, new-project, insert, credits, zip
  help            Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help

  -V, --version
          Print version

Exit codes: 0 ok, 1 warnings with --strict, 2 wrong usage (verify: also errors found), 3 failure (validate: also errors found). Reference: https://github.com/KikisDevelopments/Upfit-Dev/blob/main/docs/cli.md
```

### `upfit-cli z3d`

```text
ZModeler3 .z3d tools

Usage: upfit-cli z3d [OPTIONS] <COMMAND>

Commands:
  dump       Dump scene/material/texture/mesh description to JSON (same as tools/z3d/z3d.py dump)
  textures   Extract embedded textures as .dds
  roundtrip  read -> write -> compare bytes
  bench      time read / decode / scene conversion
  help       Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli z3d dump`

```text
Dump scene/material/texture/mesh description to JSON (same as tools/z3d/z3d.py dump)

Usage: upfit-cli z3d dump [OPTIONS] <FILE>

Arguments:
  <FILE>
          the .z3d file

Options:
      --json
          machine-readable output: one JSON document on stdout

  -o, --out <OUT>
          JSON file to write (- = print it)
          
          [default: -]

      --geometry
          include full vertex/face arrays (large)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli z3d textures`

```text
Extract embedded textures as .dds

Usage: upfit-cli z3d textures [OPTIONS] <FILE> <OUTDIR>

Arguments:
  <FILE>
          the .z3d file

  <OUTDIR>
          folder for the .dds files

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli z3d roundtrip`

```text
read -> write -> compare bytes

Usage: upfit-cli z3d roundtrip [OPTIONS] <FILE>

Arguments:
  <FILE>
          the .z3d file

Options:
      --json
          machine-readable output: one JSON document on stdout

      --recompress
          force zlib re-compression of SBST streams and verify the content instead

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli z3d bench`

```text
time read / decode / scene conversion

Usage: upfit-cli z3d bench [OPTIONS] <FILE>

Arguments:
  <FILE>
          the .z3d file

Options:
      --json
          machine-readable output: one JSON document on stdout

      --runs <RUNS>
          how often to repeat the measurement
          
          [default: 5]

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli export-glb`

```text
Export a .z3d scene to glTF binary (.glb)

Usage: upfit-cli export-glb [OPTIONS] <FILE> <OUT>

Arguments:
  <FILE>
          the .z3d file

  <OUT>
          the .glb to write

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lods <LODS>
          l0: only compound slots with LOD mask 0/1; all: every LOD + collision
          
          [default: l0]
          [possible values: l0, all]

      --no-mirror
          keep raw ZModeler coordinates (no X mirror)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli export`

```text
Export a project or .z3d as a GTA V vehicle (.yft, _hi.yft, .ytd, +hi.ytd) + validation

Usage: upfit-cli export [OPTIONS] <INPUT>
       upfit-cli export <COMMAND>

Commands:
  obj   Wavefront OBJ + MTL (+ textures as .dds) of the whole scene or chosen nodes
  help  Print this message or the help of the given subcommand(s)

Arguments:
  <INPUT>
          .upfit project, .z3d, or a model upfit-cli can import (.yft, .obj, .gltf / .glb)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --out <OUT>
          output folder (default out/<name>)

      --quiet
          no human progress / summary lines

      --name <NAME>
          model name (default: the project's vehicles.meta model, else the file stem)

      --strict
          treat findings / warnings as errors (exit 1)

      --per-bone
          one geometry per (bone, shader) instead of per shader

      --box-collision
          old placeholder collision

      --lock
          lock the model: Upfit and ZModeler refuse to import the exported .yft files (a request to other people, not a protection: other tools can ignore or remove it)

  -h, --help
          Print help
```

#### `upfit-cli export obj`

```text
Wavefront OBJ + MTL (+ textures as .dds) of the whole scene or chosen nodes

Usage: upfit-cli export obj [OPTIONS] --out <OUT> <INPUT>

Arguments:
  <INPUT>
          .upfit project, .z3d, .yft, .obj or .gltf/.glb

Options:
      --json
          machine-readable output: one JSON document on stdout

      --out <OUT>
          the .obj to write (a .mtl and the textures go next to it)

      --node <NODE>
          export only this node and its children; repeatable (default: the whole scene)

      --quiet
          no human progress / summary lines

      --scale <SCALE>
          metres -> file units (100 = centimetres)
          
          [default: 1]

      --strict
          treat findings / warnings as errors (exit 1)

      --up <UP>
          axis that points up in the written file: +x -x +y -y +z -z
          
          [default: +y]

      --forward <FORWARD>
          axis that points to the car's nose in the written file
          
          [default: -z]

      --left-handed
          write a left-handed file (no X mirror out of ZModeler space)

      --flip-v
          flip V on every UV channel

      --lods <LODS>
          l0 (L0 + plain meshes, default) or all (every LOD slot and collision)
          
          [default: l0]

      --no-textures
          reference textures by name only (do not write .dds files)

  -h, --help
          Print help
```

### `upfit-cli export-vehicle`

```text
Alias of `export` with the older positional form: export-vehicle <file.z3d> <outdir>

Usage: upfit-cli export-vehicle [OPTIONS] <FILE> <OUTDIR>

Arguments:
  <FILE>
          project folder (.upfit), .z3d or another model Upfit opens

  <OUTDIR>
          output folder

Options:
      --json
          machine-readable output: one JSON document on stdout

      --name <NAME>
          model name
          
          [default: mycar]

      --per-bone
          one geometry per (bone, shader) instead of per shader

      --quiet
          no human progress / summary lines

      --box-collision
          old placeholder collision (AABB boxes + wheel discs) instead of geometry bounds from the [COL] meshes

      --strict
          treat findings / warnings as errors (exit 1)

      --lock
          lock the model: Upfit and ZModeler refuse to import the exported .yft files

  -h, --help
          Print help
```

### `upfit-cli validate`

```text
Preflight validation of vehicle .yft and .ytd files or whole package directories (every .yft/.ytd below them, e.g. an LML package). Each .yft is checked with its own <name>.ytd / <name>+hi.ytd for texture resolution (rule 19/R9)

Usage: upfit-cli validate [OPTIONS] <FILES>...

Arguments:
  <FILES>...
          .yft / .ytd files, or folders with them

Options:
      --info
          also print Info findings

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli verify`

```text
Check files Upfit did NOT make: vehicle metas, dlc packs, FiveM resources and emergency add-on configs; one file, a pack or a folder of packs. Reports known mistakes, says what it did not read, and can repair some of them after a backup

Usage: upfit-cli verify [OPTIONS] [PATHS]...

Arguments:
  [PATHS]...
          files, .rpf archives, pack folders, FiveM resources, or folders of these. An archive is checked like the folder it would unpack to

Options:
      --json
          machine-readable output: one JSON document on stdout

      --platform <PLATFORM>
          which game the files are for

          Possible values:
          - sp:    single player (LSPDFR)
          - fivem: FiveM server resources
          - auto:  decide per pack from its files
          
          [default: auto]

      --quiet
          no human progress / summary lines

      --siren-limit <20|32>
          sirens per car in the game these files are for: 20 = the game alone, 32 = every player has the SirenSetting Limit Adjuster. Not given: siren ids above 255 are reported but never changed

      --only <ONLY>
          run only these checks (comma separated ids; `link.*` works)

      --strict
          treat findings / warnings as errors (exit 1)

      --skip <SKIP>
          leave these checks out

      --min-severity <MIN_SEVERITY>
          hide findings below this level
          
          [default: info]
          [possible values: info, warning, error]

      --fix
          repair what can be repaired safely, after copying the originals

      --dry-run
          show the changes --fix would make, write nothing

      --backup-dir <DIR>
          keep the originals below this folder instead of beside each file

      --gta <GTA>
          folder of your GTA V, only for .rpf archives with AES encryption: the key is read from its GTA5.exe and not saved

      --list-checks
          list every check with its level, severity and source, and what is not covered

  -h, --help
          Print help (see a summary with '-h')

Exit codes of this command: 0 nothing wrong (warnings and infos are printed but do not count), 1 warnings with --strict, 2 errors found (or wrong usage), 3 the run itself failed.

Examples:
  upfit-cli verify "D:\Downloads\mycar"             a car pack or FiveM resource
  upfit-cli verify "D:\server\resources\[cars]"     every pack in a folder, and clashes between them
  upfit-cli verify "D:\Games\Grand Theft Auto V" --only game.addon_cars
                                                      count the add-on cars installed in the game (reads only)
  upfit-cli verify dlc.rpf                            a packed add-on (reads only; --fix does not write into archives)
  upfit-cli verify handling.meta                      one file (links to other files are not checked)
  upfit-cli verify mycar --fix --dry-run              show what --fix would change
  upfit-cli verify mycar --fix                        repair; the originals go to upfit-backup-<date>
```

### `upfit-cli batch`

```text
Batch re-export: many projects / .z3d files (folders scanned) -> one package each (+ FiveM pack)

Usage: upfit-cli batch [OPTIONS] <INPUTS>...

Arguments:
  <INPUTS>...
          .upfit projects, .z3d files, or folders (scanned recursively)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --out <OUT>
          output root: every package goes to <out>/<name>/
          
          [default: out/batch]

      --force
          rebuild even when unchanged since the last build

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

      --threads <THREADS>
          worker threads (0 = min(4, cores); max 8)
          
          [default: 0]

      --fivem-pack <NAME>
          also build one combined FiveM resource <out>/fivem-pack/<NAME>/ with every car

      --author <AUTHOR>
          package author override

      --pkg-version <PKG_VERSION>
          package version override

      --lock
          lock every model (off: each project's own "Lock model" setting decides): Upfit and ZModeler refuse to import the exported .yft files (a request to other people, not a protection: other tools can ignore or remove it)

      --no-addons
          ignore add-on data of the projects (ULC, ELS ...); without it every package gets its add-on files as `package` writes them, and the pack one combined set

      --addons-dir <ADDONS_DIR>
          add-ons folder (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --dry-run
          list what would be built and stop

  -h, --help
          Print help
```

### `upfit-cli health`

```text
Model health: per-LOD triangles vs vanilla medians, buffers, textures, shaders, bones, findings

Usage: upfit-cli health [OPTIONS] <INPUT>

Arguments:
  <INPUT>
          .upfit project, .z3d, or a folder with exported <name>.yft / _hi.yft / .ytd / +hi.ytd

Options:
      --json
          machine-readable output: one JSON document on stdout

      --name <NAME>
          model name (exported-files mode; default: the only <name>.yft in the folder)

      --export
          export in memory first: real geometry / vertex-buffer sizes, shader counts, file sizes

      --quiet
          no human progress / summary lines

      --class <CLASS>
          vehicle class for the vanilla medians (default: the project's vehicles.meta, else VC_EMERGENCY)

      --strict
          treat findings / warnings as errors (exit 1)

      --thresholds <THRESHOLDS>
          thresholds override JSON (full or partial health::Thresholds)

      --report <REPORT>
          also write the JSON report to this file

      --print-thresholds
          print the default thresholds table as JSON and exit

  -h, --help
          Print help
```

### `upfit-cli check`

```text
Every finding of the project: scene checks, model health and the checks of add-ons, with the project's own on / off and level settings; --fix runs one-click fixes

Usage: upfit-cli check [OPTIONS] [INPUT]

Arguments:
  [INPUT]
          project folder, .z3d or another model Upfit opens (not needed with --list)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --no-addons
          leave out the checks of add-ons

      --quiet
          no human progress / summary lines

      --fix <CHECK>
          apply the one-click fixes of this check id (project folders only) and save

      --strict
          treat findings / warnings as errors (exit 1)

      --allow-edit
          let an add-on that is not built in change the model, this time only (with --fix)

      --list
          list every check instead: id, on / off, level, title

  -h, --help
          Print help
```

### `upfit-cli preset`

```text
Presets in the Asset Library: list, show, save, preview, apply, export-zip, import-zip, park

Usage: upfit-cli preset [OPTIONS] <COMMAND>

Commands:
  list        List presets (by kind / search words)
  show        Print a preset's preset.json
  save        Save a preset from a project
  preview     Dry run: what applying the preset to the project would change (writes nothing)
  apply       Apply a preset to a project (ONE undo step) and save the project
  export-zip  Export one preset (+ its textures) as a .zip
  import-zip  Import a preset .zip
  park        Remove a preset: it moves to presets/parked, nothing is deleted
  help        Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli preset list`

```text
List presets (by kind / search words)

Usage: upfit-cli preset list [OPTIONS]

Options:
      --json
          machine-readable output: one JSON document on stdout

      --kind <KIND>
          material | lighting | extras | rig | meta

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --search <SEARCH>
          words to look for
          
          [default: ""]

      --strict
          treat findings / warnings as errors (exit 1)

      --tags <TAGS>
          comma list, all must match
          
          [default: ""]

  -h, --help
          Print help
```

#### `upfit-cli preset show`

```text
Print a preset's preset.json

Usage: upfit-cli preset show [OPTIONS] <PRESET>

Arguments:
  <PRESET>
          preset name or id (see `preset list`)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli preset save`

```text
Save a preset from a project

Usage: upfit-cli preset save [OPTIONS] --kind <KIND> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --kind <KIND>
          material | lighting | extras | rig | meta

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --name <NAME>
          name of the preset
          
          [default: ""]

      --quiet
          no human progress / summary lines

      --description <DESCRIPTION>
          what the preset is for
          
          [default: ""]

      --strict
          treat findings / warnings as errors (exit 1)

      --tags <TAGS>
          tags, comma list
          
          [default: ""]

      --materials <MATERIALS>
          material: material indices, comma list (default all)
          
          [default: ""]

      --bones <BONES>
          rig / extras: bone names, comma list (default all that carry the properties)
          
          [default: ""]

      --fields <FIELDS>
          meta: file:field comma list, e.g. handling.meta:fMass,vehicles.meta:lodDistances
          
          [default: ""]

      --no-sirens
          lighting: leave out the siren setting / light setting / grid layout

      --no-lights
          lighting: leave out the light setting

      --no-grid
          lighting: leave out the grid layout

      --replace <REPLACE>
          re-save over this preset id (version + 1)

      --author <AUTHOR>
          author to credit
          
          [default: ""]

      --credit <CREDIT>
          credit line, verbatim
          
          [default: ""]

      --url <URL>
          where the original can be found
          
          [default: ""]

      --license <LICENSE>
          free | permission-required | no-reupload | no-fivem | donation (repeatable or comma list)

      --terms-text <TERMS_TEXT>
          free-text licence / permission terms
          
          [default: ""]

      --donation <DONATION>
          the author's donation address
          
          [default: ""]

      --permission-date <PERMISSION_DATE>
          date permission was obtained (YYYY-MM-DD)
          
          [default: ""]

      --permission-note <PERMISSION_NOTE>
          what was agreed with the author
          
          [default: ""]

  -h, --help
          Print help
```

#### `upfit-cli preset preview`

```text
Dry run: what applying the preset to the project would change (writes nothing)

Usage: upfit-cli preset preview [OPTIONS] <PROJECT> <PRESET>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

  <PRESET>
          preset name or id (see `preset list`)

Options:
      --add-new
          material presets: always add as new materials (default: replace same-named materials)

      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --target <TARGET>
          material presets: explicit target, `presetmaterial=projectindex` (repeatable)

      --allow-over-limit
          lighting presets: apply even above the project's siren limit (extra rows dropped)

      --strict
          treat findings / warnings as errors (exit 1)

      --sirens-only
          lighting presets: only the siren setting (+ grid layout)

      --lights-only
          lighting presets: only the light setting

  -h, --help
          Print help
```

#### `upfit-cli preset apply`

```text
Apply a preset to a project (ONE undo step) and save the project

Usage: upfit-cli preset apply [OPTIONS] <PROJECT> <PRESET>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

  <PRESET>
          preset name or id (see `preset list`)

Options:
      --add-new
          material presets: always add as new materials (default: replace same-named materials)

      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --target <TARGET>
          material presets: explicit target, `presetmaterial=projectindex` (repeatable)

      --allow-over-limit
          lighting presets: apply even above the project's siren limit (extra rows dropped)

      --strict
          treat findings / warnings as errors (exit 1)

      --sirens-only
          lighting presets: only the siren setting (+ grid layout)

      --lights-only
          lighting presets: only the light setting

  -h, --help
          Print help
```

#### `upfit-cli preset export-zip`

```text
Export one preset (+ its textures) as a .zip

Usage: upfit-cli preset export-zip [OPTIONS] <PRESET> <OUT>

Arguments:
  <PRESET>
          preset name or id (see `preset list`)

  <OUT>
          the .zip to write

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli preset import-zip`

```text
Import a preset .zip

Usage: upfit-cli preset import-zip [OPTIONS] <ZIP>

Arguments:
  <ZIP>
          the .zip to read

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --replace
          replace a preset with the same id

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli preset park`

```text
Remove a preset: it moves to presets/parked, nothing is deleted

Usage: upfit-cli preset park [OPTIONS] <PRESET>

Arguments:
  <PRESET>
          preset name or id (see `preset list`)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli meta`

```text
Project metadata (vehicles / handling / carvariations / carcols .meta): show, get, set, init

Usage: upfit-cli meta [OPTIONS] <COMMAND>

Commands:
  show   Print the project's metadata files (or one of them)
  get    Print one field of the project's model
  set    Set one field of the project's model (one undo step) and save
  init   Create the missing metadata files from the vanilla police template (one undo step)
  names  Show or set the names the game shows: car and make (one undo step). The FiveM package registers them; without options the current ones are printed
  help   Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli meta show`

```text
Print the project's metadata files (or one of them)

Usage: upfit-cli meta show [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --file <FILE>
          vehicles.meta | handling.meta | carvariations.meta | carcols.meta

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli meta get`

```text
Print one field of the project's model

Usage: upfit-cli meta get [OPTIONS] <PROJECT> <FILE> <FIELD>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

  <FILE>
          vehicles.meta | handling.meta | carvariations.meta

  <FIELD>
          field name as in the file, e.g. fMass

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli meta set`

```text
Set one field of the project's model (one undo step) and save

Usage: upfit-cli meta set [OPTIONS] <PROJECT> <FILE> <FIELD> <VALUE>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

  <FILE>
          vehicles.meta | handling.meta | carvariations.meta

  <FIELD>
          field name as in the file, e.g. fMass

  <VALUE>
          new value, written as in the file

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli meta init`

```text
Create the missing metadata files from the vanilla police template (one undo step)

Usage: upfit-cli meta init [OPTIONS] --name <NAME> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --name <NAME>
          model name of the car, e.g. mycar

      --quiet
          no human progress / summary lines

      --siren-id <SIREN_ID>
          siren setting id for the car
          
          [default: 113]

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli meta names`

```text
Show or set the names the game shows: car and make (one undo step). The FiveM package registers them; without options the current ones are printed

Usage: upfit-cli meta names [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --display <DISPLAY>
          the car, e.g. "Cruiser Utility" ("" = not set)

      --json
          machine-readable output: one JSON document on stdout

      --make <MAKE>
          the make, e.g. "Vapid" ("" = not set)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli lighting`

```text
Lighting: show, export-carcols, import-carcols, apply-preset

Usage: upfit-cli lighting [OPTIONS] <COMMAND>

Commands:
  show            Siren limit, siren / light setting summary, grid layout
  export-carcols  Write the carcols.meta the package would ship (lighting editor data, else the template)
  import-carcols  Take a siren / light setting from a carcols.meta into the project (one undo step, project ids kept)
  apply-preset    Apply a lighting preset from the library (same as `preset apply`)
  help            Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli lighting show`

```text
Siren limit, siren / light setting summary, grid layout

Usage: upfit-cli lighting show [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli lighting export-carcols`

```text
Write the carcols.meta the package would ship (lighting editor data, else the template)

Usage: upfit-cli lighting export-carcols [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --out <OUT>
          output file (default: stdout)

      --name <NAME>
          model name (default: the project's vehicles.meta model)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli lighting import-carcols`

```text
Take a siren / light setting from a carcols.meta into the project (one undo step, project ids kept)

Usage: upfit-cli lighting import-carcols [OPTIONS] <PROJECT> <CARCOLS>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

  <CARCOLS>
          the carcols.meta to read

Options:
      --json
          machine-readable output: one JSON document on stdout

      --siren-id <SIREN_ID>
          siren setting id in the file (default: the first one)

      --light-id <LIGHT_ID>
          light setting id in the file (default: the first one; none = keep the project's)

      --quiet
          no human progress / summary lines

      --allow-over-limit
          import even above the project's siren limit

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli lighting apply-preset`

```text
Apply a lighting preset from the library (same as `preset apply`)

Usage: upfit-cli lighting apply-preset [OPTIONS] <PROJECT> <PRESET>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

  <PRESET>
          preset name or id (see `preset list`)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --add-new
          material presets: always add as new materials (default: replace same-named materials)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

      --target <TARGET>
          material presets: explicit target, `presetmaterial=projectindex` (repeatable)

      --allow-over-limit
          lighting presets: apply even above the project's siren limit (extra rows dropped)

      --sirens-only
          lighting presets: only the siren setting (+ grid layout)

      --lights-only
          lighting presets: only the light setting

  -h, --help
          Print help
```

### `upfit-cli project`

```text
Project: info, history, undo-to

Usage: upfit-cli project [OPTIONS] <COMMAND>

Commands:
  info     Name, counts, metadata model, siren limit, library provenance, undo / redo depth
  history  Undo / redo stack labels
  undo-to  Undo (or redo) until the undo depth is DEPTH, then save
  notes    Print the project's notes, to-do list and last session; add or tick items. Close the project in Upfit first: the app writes its own notes when it saves
  help     Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli project info`

```text
Name, counts, metadata model, siren limit, library provenance, undo / redo depth

Usage: upfit-cli project info [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli project history`

```text
Undo / redo stack labels

Usage: upfit-cli project history [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli project undo-to`

```text
Undo (or redo) until the undo depth is DEPTH, then save

Usage: upfit-cli project undo-to [OPTIONS] <PROJECT> <DEPTH>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

  <DEPTH>
          undo depth to go to (`project info` prints the current one)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli project notes`

```text
Print the project's notes, to-do list and last session; add or tick items. Close the project in Upfit first: the app writes its own notes when it saves

Usage: upfit-cli project notes [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --add <ADD>
          add an item to the to-do list (repeatable)

      --json
          machine-readable output: one JSON document on stdout

      --done <DONE>
          tick item N of the list, counted from 1 (repeatable)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli addon`

```text
Add-ons: list, info, install, uninstall, enable, disable, allow-edit, allow-scripts, run, run-export, validate, preview-states, data, import, new

Usage: upfit-cli addon [OPTIONS] <COMMAND>

Commands:
  list            List built-in and installed add-ons (id, version, source, enabled, status)
  info            Manifest, files, forms, actions and importers of one add-on
  install         Install from a folder or a .zip (manifest + API version checked, script loaded in the sandbox first)
  uninstall       Uninstall a user add-on: its folder moves to <addons-dir>/parked/, nothing is deleted
  enable          Switch on for this user, or for one project with --project (one undo step)
  disable         Switch off for this user, or for one project with --project (one undo step)
  run             Run an add-on's command on a project without the app and save it (one undo step). An add-on that is not built in may change the model only after you allowed it in the app or with --allow-edit
  run-export      Run an add-on's exporter on a project / .z3d and write (or list) the files it returns
  allow-edit      Let an installed add-on change models from now on (what the app asks when you switch it on)
  allow-scripts   Let an installed add-on put scripts into the packages you build (`export.scripts`). Scripts run on the game or server that gets the package; without this they are left out
  validate        Run an add-on's validators (form checks + script) on a project / .z3d
  preview-states  List an add-on's preview states (extras on/off, sirens lit) for a project / .z3d
  data            Print an add-on's data for a project (stored values + defaults)
  import          Run an importer on a file and store the result in the project (one undo step)
  new             Scaffold a new add-on folder from the hello-world example
  help            Print this message or the help of the given subcommand(s)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon list`

```text
List built-in and installed add-ons (id, version, source, enabled, status)

Usage: upfit-cli addon list [OPTIONS]

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon info`

```text
Manifest, files, forms, actions and importers of one add-on

Usage: upfit-cli addon info [OPTIONS] <ID>

Arguments:
  <ID>
          add-on id (see `addon list`)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon install`

```text
Install from a folder or a .zip (manifest + API version checked, script loaded in the sandbox first)

Usage: upfit-cli addon install [OPTIONS] <PATH>

Arguments:
  <PATH>
          add-on folder or .zip

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --replace
          replace an installed add-on with the same id (the old copy moves to <addons-dir>/parked/)

      --allow-downgrade
          with --replace: allow an older version

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon uninstall`

```text
Uninstall a user add-on: its folder moves to <addons-dir>/parked/, nothing is deleted

Usage: upfit-cli addon uninstall [OPTIONS] <ID>

Arguments:
  <ID>
          add-on id (see `addon list`)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon enable`

```text
Switch on for this user, or for one project with --project (one undo step)

Usage: upfit-cli addon enable [OPTIONS] <ID>

Arguments:
  <ID>
          add-on id (see `addon list`)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --project <PROJECT>
          project folder: set the project's override instead of the user setting

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon disable`

```text
Switch off for this user, or for one project with --project (one undo step)

Usage: upfit-cli addon disable [OPTIONS] <ID>

Arguments:
  <ID>
          add-on id (see `addon list`)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --project <PROJECT>
          project folder: set the project's override instead of the user setting

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon run`

```text
Run an add-on's command on a project without the app and save it (one undo step). An add-on that is not built in may change the model only after you allowed it in the app or with --allow-edit

Usage: upfit-cli addon run [OPTIONS] <ID> <COMMAND> <PROJECT>

Arguments:
  <ID>
          add-on id

  <COMMAND>
          command id (`addon info <id>` lists them)

  <PROJECT>
          project folder (.upfit); with --out also a .z3d or another model Upfit opens

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --arg <NAME=VALUE>
          command argument NAME=VALUE (repeat); lists as JSON

      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node the command is run on, as from its right-click menu: name or #index

      --quiet
          no human progress / summary lines

      --select <SELECT>
          selected node: name or #index (repeat)

      --strict
          treat findings / warnings as errors (exit 1)

      --out <OUT>
          save the result as this new project and leave the input alone (undo history starts fresh)

      --allow-edit
          let an add-on that is not built in change the model, this time only

      --dry-run
          report what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli addon run-export`

```text
Run an add-on's exporter on a project / .z3d and write (or list) the files it returns

Usage: upfit-cli addon run-export [OPTIONS] <ID> <INPUT>

Arguments:
  <ID>
          add-on id (see `addon list`)

  <INPUT>
          project folder or .z3d

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --layout <LAYOUT>
          package layout to write
          
          [default: both]
          [possible values: fivem, lml, both]

      --out <OUT>
          write the files below <out>/<layout>/ (default: only list them)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon allow-edit`

```text
Let an installed add-on change models from now on (what the app asks when you switch it on)

Usage: upfit-cli addon allow-edit [OPTIONS] <ID>

Arguments:
  <ID>
          add-on id (see `addon list`)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --revoke
          take the permission back

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon allow-scripts`

```text
Let an installed add-on put scripts into the packages you build (`export.scripts`). Scripts run on the game or server that gets the package; without this they are left out

Usage: upfit-cli addon allow-scripts [OPTIONS] <ID>

Arguments:
  <ID>
          add-on id (see `addon list`)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --revoke
          take the permission back

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon validate`

```text
Run an add-on's validators (form checks + script) on a project / .z3d

Usage: upfit-cli addon validate [OPTIONS] <ID> <INPUT>

Arguments:
  <ID>
          add-on id (see `addon list`)

  <INPUT>
          project folder (.upfit), .z3d or another model Upfit opens

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon preview-states`

```text
List an add-on's preview states (extras on/off, sirens lit) for a project / .z3d

Usage: upfit-cli addon preview-states [OPTIONS] <ID> <INPUT>

Arguments:
  <ID>
          add-on id (see `addon list`)

  <INPUT>
          project folder (.upfit), .z3d or another model Upfit opens

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon data`

```text
Print an add-on's data for a project (stored values + defaults)

Usage: upfit-cli addon data [OPTIONS] <ID> <INPUT>

Arguments:
  <ID>
          add-on id (see `addon list`)

  <INPUT>
          project folder (.upfit), .z3d or another model Upfit opens

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon import`

```text
Run an importer on a file and store the result in the project (one undo step)

Usage: upfit-cli addon import [OPTIONS] <ID> <PROJECT> <FILE>

Arguments:
  <ID>
          add-on id (see `addon list`)

  <PROJECT>
          project folder

  <FILE>
          file to import (its text is passed to the add-on)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --importer <IMPORTER>
          importer id (default: the add-on's first importer)

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli addon new`

```text
Scaffold a new add-on folder from the hello-world example

Usage: upfit-cli addon new [OPTIONS] <ID> <DIR>

Arguments:
  <ID>
          id of the new add-on: a-z 0-9 _ -

  <DIR>
          target folder (must not exist or be empty)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --json
          machine-readable output: one JSON document on stdout

      --name <NAME>
          name people see (default: the id)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli lod`

```text
Auto-LOD: plan, generate, status, accept, reject

Usage: upfit-cli lod [OPTIONS] <COMMAND>

Commands:
  plan      Dry run: per level the target, vanilla median, estimate and kept hand-made triangles; per part the action and reason (writes nothing; a .z3d works too)
  generate  Generate the planned LODs into a project (ONE undo step) and save it. Prints per level the triangles vs target, the seam gaps between parts and the parts that keep a level above its target (and why)
  status    Per level: exported triangles, nodes that are not exported (e.g. ZModeler 'Options' variants), auto / accepted / stale auto LODs
  accept    Mark auto LODs reviewed (ONE undo step) and save the project
  reject    Remove auto LODs (ONE undo step) and save the project; hand-made LODs are never touched
  help      Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli lod plan`

```text
Dry run: per level the target, vanilla median, estimate and kept hand-made triangles; per part the action and reason (writes nothing; a .z3d works too)

Usage: upfit-cli lod plan [OPTIONS] <INPUT>

Arguments:
  <INPUT>
          project folder (.upfit), .z3d or another model Upfit opens

Options:
      --json
          machine-readable output: one JSON document on stdout

      --preset <PRESET>
          vanilla | lighter | heavier (multiplier on the vanilla per-class LOD ratios)
          
          [default: vanilla]

      --levels <LEVELS>
          levels to plan / generate, comma list of 1..4
          
          [default: 1,2,3,4]

      --quiet
          no human progress / summary lines

      --budget <BUDGET>
          whole-vehicle budget per level: `3=7000` (triangles) or `3=0.06` (ratio of L0); repeatable

      --strict
          treat findings / warnings as errors (exit 1)

      --overwrite-manual
          replace hand-made LODs too (default: keep them, generate only the missing levels)

      --replace-accepted
          also replace accepted auto LODs whose L0 is unchanged

      --no-l4-hull
          L4: decimate every part on its own instead of one closed body hull

      --l3-interior
          L3: keep the interior (more triangles). Without it, what cannot be seen from outside is left out; with clear windows the inside of the paint can show from 60 m on

      --l3-no-interior
          L3: leave the interior out (the default)

      --parts
          list every part (default: the level summary only)

  -h, --help
          Print help
```

#### `upfit-cli lod generate`

```text
Generate the planned LODs into a project (ONE undo step) and save it. Prints per level the triangles vs target, the seam gaps between parts and the parts that keep a level above its target (and why)

Usage: upfit-cli lod generate [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --preset <PRESET>
          vanilla | lighter | heavier (multiplier on the vanilla per-class LOD ratios)
          
          [default: vanilla]

      --levels <LEVELS>
          levels to plan / generate, comma list of 1..4
          
          [default: 1,2,3,4]

      --quiet
          no human progress / summary lines

      --budget <BUDGET>
          whole-vehicle budget per level: `3=7000` (triangles) or `3=0.06` (ratio of L0); repeatable

      --strict
          treat findings / warnings as errors (exit 1)

      --overwrite-manual
          replace hand-made LODs too (default: keep them, generate only the missing levels)

      --replace-accepted
          also replace accepted auto LODs whose L0 is unchanged

      --no-l4-hull
          L4: decimate every part on its own instead of one closed body hull

      --l3-interior
          L3: keep the interior (more triangles). Without it, what cannot be seen from outside is left out; with clear windows the inside of the paint can show from 60 m on

      --l3-no-interior
          L3: leave the interior out (the default)

      --dry-run
          compute and report only; the project is not changed (a .z3d works too)

  -h, --help
          Print help
```

#### `upfit-cli lod status`

```text
Per level: exported triangles, nodes that are not exported (e.g. ZModeler 'Options' variants), auto / accepted / stale auto LODs

Usage: upfit-cli lod status [OPTIONS] <INPUT>

Arguments:
  <INPUT>
          project folder (.upfit), .z3d or another model Upfit opens

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli lod accept`

```text
Mark auto LODs reviewed (ONE undo step) and save the project

Usage: upfit-cli lod accept [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --level <LEVEL>
          only this level (1..4)

      --part <PART>
          only the auto LODs of this part (its L0 node name, e.g. bumper_f_L0)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli lod reject`

```text
Remove auto LODs (ONE undo step) and save the project; hand-made LODs are never touched

Usage: upfit-cli lod reject [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --level <LEVEL>
          only this level (1..4)

      --part <PART>
          only the auto LODs of this part (its L0 node name, e.g. bumper_f_L0)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli mesh`

```text
Mesh editing: info, weld, recalc-normals, flip, detach, attach; local axes: axis ...; to-compound; create and patch: primitive, polygon, fill-hole, bridge, break, connect, align, select-info

Usage: upfit-cli mesh [OPTIONS] <COMMAND>

Commands:
  info            Mesh statistics: render vs logical vertices (seams), edges, borders, non-manifold edges, hard edges, degenerate triangles, sub-meshes and attribute sets. Without --node: one line per mesh node (a .z3d works too)
  weld            Weld vertices closer than --tolerance (default: the whole node). Render vertices are merged only where every attribute matches, so UV seams survive
  recalc-normals  Recalculate normals from the geometry: smooth across edges flatter than --angle degrees, hard (split) across sharper ones (default: the whole node)
  flip            Flip triangles: winding reversed, normals negated
  detach          Move triangles to a new mesh node next to the source (same parent, transform, LOD slot and materials)
  attach          Merge mesh node --other into --node (geometry moved into its space, materials kept, --other removed)
  axis            Local axes (pivot) of a node, moved WITHOUT moving its geometry: center, reset-world, reset-parent, copy-from, set, to-dummy
  to-compound     Convert to Compound: package a mesh node (or the dummy Convert to Dummy made) into a compound part whose L0..L4 / collision slots hold the meshes
  primitive       Add a primitive (box, cylinder, cone, sphere, capsule, plane) as a new mesh node under --parent, or with --collision as a [COL] mesh of that part
  polygon         Add hand-built faces from existing vertices (vN) and new points: one polygon, a fan or a strip
  fill-hole       Fill the open hole(s) touched by --edges / --vertices (or --all) with triangles (ear clipping); refuses holes that are far from flat
  bridge          Join two open border loops with a band of faces
  break           Break vertices: every face gets its own copy, so faces can be pulled apart
  connect         Connect two corners of one flat polygon with a new edge
  align           Align vertices to an axis value, a line or a plane, the shortest way or --along a direction
  select-info     Open (boundary) edges, holes, non-manifold edges / vertices, degenerate faces, isolated vertices, hard edges, smoothing regions; --list prints ids for fill-hole and others
  help            Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli mesh info`

```text
Mesh statistics: render vs logical vertices (seams), edges, borders, non-manifold edges, hard edges, degenerate triangles, sub-meshes and attribute sets. Without --node: one line per mesh node (a .z3d works too)

Usage: upfit-cli mesh info [OPTIONS] <INPUT>

Arguments:
  <INPUT>
          project folder (.upfit), .z3d or another model Upfit opens

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node name or #index

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli mesh weld`

```text
Weld vertices closer than --tolerance (default: the whole node). Render vertices are merged only where every attribute matches, so UV seams survive

Usage: upfit-cli mesh weld [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --faces <FACES>
          triangles of the node's mesh: ranges like `0-41,57`

      --quiet
          no human progress / summary lines

      --material <MATERIAL>
          every triangle using this material (scene material index or name)

      --strict
          treat findings / warnings as errors (exit 1)

      --all
          every triangle of the node

      --tolerance <TOLERANCE>
          metres
          
          [default: 0.0001]

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli mesh recalc-normals`

```text
Recalculate normals from the geometry: smooth across edges flatter than --angle degrees, hard (split) across sharper ones (default: the whole node)

Usage: upfit-cli mesh recalc-normals [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --faces <FACES>
          triangles of the node's mesh: ranges like `0-41,57`

      --quiet
          no human progress / summary lines

      --material <MATERIAL>
          every triangle using this material (scene material index or name)

      --strict
          treat findings / warnings as errors (exit 1)

      --all
          every triangle of the node

      --angle <ANGLE>
          faces that meet at more than this many degrees keep a hard edge
          
          [default: 45]

      --weighting <WEIGHTING>
          angle | area | uniform
          
          [default: angle]

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli mesh flip`

```text
Flip triangles: winding reversed, normals negated

Usage: upfit-cli mesh flip [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --faces <FACES>
          triangles of the node's mesh: ranges like `0-41,57`

      --quiet
          no human progress / summary lines

      --material <MATERIAL>
          every triangle using this material (scene material index or name)

      --strict
          treat findings / warnings as errors (exit 1)

      --all
          every triangle of the node

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli mesh detach`

```text
Move triangles to a new mesh node next to the source (same parent, transform, LOD slot and materials)

Usage: upfit-cli mesh detach [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --faces <FACES>
          triangles of the node's mesh: ranges like `0-41,57`

      --quiet
          no human progress / summary lines

      --material <MATERIAL>
          every triangle using this material (scene material index or name)

      --strict
          treat findings / warnings as errors (exit 1)

      --all
          every triangle of the node

      --name <NAME>
          name of the new node (default <node>_detached)

      --copy
          keep the triangles in the source too

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli mesh attach`

```text
Merge mesh node --other into --node (geometry moved into its space, materials kept, --other removed)

Usage: upfit-cli mesh attach [OPTIONS] --node <NODE> --other <OTHER> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --other <OTHER>
          node whose mesh is joined into --node (name or #index)

      --quiet
          no human progress / summary lines

      --dry-run
          show what would change, write nothing

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli mesh axis`

```text
Local axes (pivot) of a node, moved WITHOUT moving its geometry: center, reset-world, reset-parent, copy-from, set, to-dummy

Usage: upfit-cli mesh axis [OPTIONS] <COMMAND>

Commands:
  center        Centre to Object: origin to the centre of the part's geometry (orientation kept)
  reset-world   Reset to World: axes = world axes at the world origin (or keep the origin with --orientation-only)
  reset-parent  Reset to Parent: axes = the parent's axes
  copy-from     Copy: axes = another node's axes
  set           Exact transform of the axes only: put the origin at a world point and / or move and rotate the axes
  to-dummy      Convert to Dummy: an empty helper takes the node's name, axes, children and bone properties; the mesh becomes the child `<name>_mesh` (or is removed with --discard-mesh)
  help          Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli mesh axis center`

```text
Centre to Object: origin to the centre of the part's geometry (orientation kept)

Usage: upfit-cli mesh axis center [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node: its name (case-insensitive) or `#index`; a LOD / collision slot stands for its part

      --hinge <HINGE>
          hinge rule when the axes rotate: `keep` (the door still opens about the same world axis; upfit.joint is rewritten) or `follow` (the hinge turns with the axes)
          
          [default: keep]

      --quiet
          no human progress / summary lines

      --dry-run
          compute and report only, write nothing

      --strict
          treat findings / warnings as errors (exit 1)

      --mode <MODE>
          bounds = bounding-box centre (ZModeler's Center to Object), average = vertex average
          
          [default: bounds]

      --faces <FACES>
          centre on these triangles of the node's mesh instead (ranges like 0-41,57)

  -h, --help
          Print help
```

#### `upfit-cli mesh axis reset-world`

```text
Reset to World: axes = world axes at the world origin (or keep the origin with --orientation-only)

Usage: upfit-cli mesh axis reset-world [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node: its name (case-insensitive) or `#index`; a LOD / collision slot stands for its part

      --hinge <HINGE>
          hinge rule when the axes rotate: `keep` (the door still opens about the same world axis; upfit.joint is rewritten) or `follow` (the hinge turns with the axes)
          
          [default: keep]

      --quiet
          no human progress / summary lines

      --dry-run
          compute and report only, write nothing

      --strict
          treat findings / warnings as errors (exit 1)

      --orientation-only
          keep the origin, reset only the directions

  -h, --help
          Print help
```

#### `upfit-cli mesh axis reset-parent`

```text
Reset to Parent: axes = the parent's axes

Usage: upfit-cli mesh axis reset-parent [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node: its name (case-insensitive) or `#index`; a LOD / collision slot stands for its part

      --hinge <HINGE>
          hinge rule when the axes rotate: `keep` (the door still opens about the same world axis; upfit.joint is rewritten) or `follow` (the hinge turns with the axes)
          
          [default: keep]

      --quiet
          no human progress / summary lines

      --dry-run
          compute and report only, write nothing

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli mesh axis copy-from`

```text
Copy: axes = another node's axes

Usage: upfit-cli mesh axis copy-from [OPTIONS] --node <NODE> --from <FROM> <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node: its name (case-insensitive) or `#index`; a LOD / collision slot stands for its part

      --hinge <HINGE>
          hinge rule when the axes rotate: `keep` (the door still opens about the same world axis; upfit.joint is rewritten) or `follow` (the hinge turns with the axes)
          
          [default: keep]

      --quiet
          no human progress / summary lines

      --dry-run
          compute and report only, write nothing

      --strict
          treat findings / warnings as errors (exit 1)

      --from <FROM>
          node to copy the axes from (name or #index)

  -h, --help
          Print help
```

#### `upfit-cli mesh axis set`

```text
Exact transform of the axes only: put the origin at a world point and / or move and rotate the axes

Usage: upfit-cli mesh axis set [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node: its name (case-insensitive) or `#index`; a LOD / collision slot stands for its part

      --hinge <HINGE>
          hinge rule when the axes rotate: `keep` (the door still opens about the same world axis; upfit.joint is rewritten) or `follow` (the hinge turns with the axes)
          
          [default: keep]

      --quiet
          no human progress / summary lines

      --dry-run
          compute and report only, write nothing

      --strict
          treat findings / warnings as errors (exit 1)

      --to <TO>
          new origin, world coordinates X,Y,Z (metres)

      --move <OFFSET>
          offset DX,DY,DZ (metres) in --space axes

      --rotate <ROTATE>
          rotation RX,RY,RZ in degrees (applied X, then Y, then Z) about the origin, in --space axes

      --space <SPACE>
          local = the node's current axes, world = world axes
          
          [default: local]

  -h, --help
          Print help
```

#### `upfit-cli mesh axis to-dummy`

```text
Convert to Dummy: an empty helper takes the node's name, axes, children and bone properties; the mesh becomes the child `<name>_mesh` (or is removed with --discard-mesh)

Usage: upfit-cli mesh axis to-dummy [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node: its name (case-insensitive) or `#index`; a LOD / collision slot stands for its part

      --hinge <HINGE>
          hinge rule when the axes rotate: `keep` (the door still opens about the same world axis; upfit.joint is rewritten) or `follow` (the hinge turns with the axes)
          
          [default: keep]

      --quiet
          no human progress / summary lines

      --dry-run
          compute and report only, write nothing

      --strict
          treat findings / warnings as errors (exit 1)

      --discard-mesh
          remove the mesh instead of keeping it as a child

  -h, --help
          Print help
```

#### `upfit-cli mesh to-compound`

```text
Convert to Compound: package a mesh node (or the dummy Convert to Dummy made) into a compound part whose L0..L4 / collision slots hold the meshes

Usage: upfit-cli mesh to-compound [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          the mesh node (becomes slot L0 of a new compound of the same name) or the dummy (becomes the compound; its `<name>_mesh` child is L0) or an existing compound (add slots)

      --quiet
          no human progress / summary lines

      --slot <SLOTS>
          explicit slot: NODE=L0..L4 or NODE=COL (repeat); default: the node's own mesh / its mesh child as L0 and meshes named `<name>_L1`..`_L4`, `<name> [COL]` next to it

      --dry-run
          show what would change, write nothing

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli mesh primitive`

```text
Add a primitive (box, cylinder, cone, sphere, capsule, plane) as a new mesh node under --parent, or with --collision as a [COL] mesh of that part

Usage: upfit-cli mesh primitive [OPTIONS] --shape <SHAPE> --parent <PARENT> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --shape <SHAPE>
          box | cylinder | cone | sphere | capsule | plane

      --parent <PARENT>
          parent node (name or #index); for --collision: the part

      --quiet
          no human progress / summary lines

      --size <SIZE>
          box size X,Y,Z (m; default 0.2,0.2,0.2); plane: X,_,Z

      --strict
          treat findings / warnings as errors (exit 1)

      --radius <RADIUS>
          radius (m; default 0.1); cone: bottom radius

      --radius-top <RADIUS_TOP>
          cone top radius (m; default 0 = a point)

      --height <HEIGHT>
          height (m; default 0.2; capsule: total length)

      --sides <SIDES>
          sides around (default 16)

      --segments <SEGMENTS>
          subdivisions: one number (height / plane both ways) or X,Y,Z (box)

      --rings <RINGS>
          sphere rings pole to pole (default 8); capsule rings per half (default 4)

      --no-caps
          cylinder / cone without end caps (open tube)

      --centered
          cylinder / cone centred on the origin (default: base at the origin)

      --two-sided
          plane with back faces

      --at <AT>
          position relative to the parent X,Y,Z (m)

      --rotate <ROTATE>
          rotation X,Y,Z in degrees (applied X then Y then Z)

      --material <MATERIAL>
          scene material index or name (default: the material most used under the parent)

      --name <NAME>
          name of the new node

      --uv-channels <UV_CHANNELS>
          UV channels (default: what the material's shader samples)

      --collision
          make a [COL] collision mesh of the parent part instead of a render mesh

      --surface <SURFACE>
          collision material id (default: the part's vanilla default)

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli mesh polygon`

```text
Add hand-built faces from existing vertices (vN) and new points: one polygon, a fan or a strip

Usage: upfit-cli mesh polygon [OPTIONS] --node <NODE> --points <POINTS> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --points <POINTS>
          points separated by `;`: `vN` = existing vertex N, `X,Y,Z` = a new point (node space, or world with --world)

      --quiet
          no human progress / summary lines

      --mode <MODE>
          single | fan | strip
          
          [default: single]

      --strict
          treat findings / warnings as errors (exit 1)

      --material <MATERIAL>
          material name or index

      --flip
          turn the new faces around

      --world
          new points are world coordinates

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli mesh fill-hole`

```text
Fill the open hole(s) touched by --edges / --vertices (or --all) with triangles (ear clipping); refuses holes that are far from flat

Usage: upfit-cli mesh fill-hole [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --edges <EDGES>
          edges on the hole's rim (ranges)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

      --vertices <VERTICES>
          vertices on the hole's rim (ranges)

      --all
          every hole of the node

      --material <MATERIAL>
          material name or index

      --max-non-planarity <MAX_NON_PLANARITY>
          refuse holes less flat than this (default 0.35; `inf` = always try)
          
          [default: 0.35]

      --flat
          flat patch (hard border) instead of smooth where the angle allows

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli mesh bridge`

```text
Join two open border loops with a band of faces

Usage: upfit-cli mesh bridge [OPTIONS] --node <NODE> --edge-a <EDGE_A> --edge-b <EDGE_B> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --edge-a <EDGE_A>
          an open edge of the first border loop

      --quiet
          no human progress / summary lines

      --edge-b <EDGE_B>
          an open edge of the second border loop

      --strict
          treat findings / warnings as errors (exit 1)

      --material <MATERIAL>
          material name or index

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli mesh break`

```text
Break vertices: every face gets its own copy, so faces can be pulled apart

Usage: upfit-cli mesh break [OPTIONS] --node <NODE> --vertices <VERTICES> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --quiet
          no human progress / summary lines

      --vertices <VERTICES>
          logical vertices (ranges)

      --dry-run
          show what would change, write nothing

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli mesh connect`

```text
Connect two corners of one flat polygon with a new edge

Usage: upfit-cli mesh connect [OPTIONS] --node <NODE> --a <A> --b <B> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --a <A>
          first vertex (logical number)

      --quiet
          no human progress / summary lines

      --b <B>
          second vertex (logical number)

      --strict
          treat findings / warnings as errors (exit 1)

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli mesh align`

```text
Align vertices to an axis value, a line or a plane, the shortest way or --along a direction

Usage: upfit-cli mesh align [OPTIONS] --node <NODE> --vertices <VERTICES> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --quiet
          no human progress / summary lines

      --vertices <VERTICES>
          logical vertices (ranges)

      --axis <AXIS>
          x | y | z, with --value

      --strict
          treat findings / warnings as errors (exit 1)

      --value <VALUE>
          coordinate for --axis (metres)

      --line <LINE>
          line through two points A:B (each X,Y,Z)

      --plane <PLANE>
          plane P:N (point X,Y,Z : normal X,Y,Z)

      --plane3 <PLANE3>
          plane through three points A:B:C

      --local
          target values are in the node's own space (default world)

      --along <ALONG>
          slide along this direction X,Y,Z instead of the shortest way

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli mesh select-info`

```text
Open (boundary) edges, holes, non-manifold edges / vertices, degenerate faces, isolated vertices, hard edges, smoothing regions; --list prints ids for fill-hole and others

Usage: upfit-cli mesh select-info [OPTIONS] <INPUT>

Arguments:
  <INPUT>
          project folder or .z3d

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node name or #index

      --list <LIST>
          with --node: print ids of open-edges | loops | non-manifold | degenerate | isolated

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli node`

```text
Objects: copy (with children, mirrored, instance), mirror; align, disable

Usage: upfit-cli node [OPTIONS] <COMMAND>

Commands:
  copy     Copy a node (ZModeler Create > Copy): same parent and world place (plus --offset), a compound part always with its LOD / collision slots, --with-children for the whole subtree, --mirror for a mirrored copy (right-hand part from a left-hand one). Names: --name, else the left/right counterpart (mirrored), the next free number (siren1 -> siren2) or `_copy`
  mirror   Mirror a node in place (ZModeler Mirror at object level): geometry and / or axes, children included unless --no-affect-children
  align    Align a node to another node (position / orientation / chosen world axes) or onto a face of a mesh
  disable  Disable a node (still drawn, not selectable in the app; ZModeler Display > Disable) or enable it again with --clear; --subtree for all children
  help     Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli node copy`

```text
Copy a node (ZModeler Create > Copy): same parent and world place (plus --offset), a compound part always with its LOD / collision slots, --with-children for the whole subtree, --mirror for a mirrored copy (right-hand part from a left-hand one). Names: --name, else the left/right counterpart (mirrored), the next free number (siren1 -> siren2) or `_copy`

Usage: upfit-cli node copy [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node to copy: its name (case-insensitive) or `#index`; a LOD / collision slot stands for its part

      --quiet
          no human progress / summary lines

      --with-children
          copy the whole subtree (ZModeler `With children`)

      --name <NAME>
          name of the copy (must be free; GTA bone names are unique)

      --strict
          treat findings / warnings as errors (exit 1)

      --suffix <SUFFIX>
          naming suffix instead of the automatic rule (e.g. `_b` -> `bonnet_b`, `siren1_b`)

      --parent <PARENT>
          parent of the copy (name or #index); default: the original's parent (a mirrored copy goes under the parent's left/right counterpart when there is one)

      --top-level
          put the copy at the top level

      --offset <OFFSET>
          world offset DX,DY,DZ (metres) added after placing (and mirroring) the copy

      --instance
          linked copy sharing the mesh (ZModeler `Instance`); refused with a mirrored shape

      --mirror <MIRROR>
          mirrored copy across this axis (x / y / z); see --mirror-base / --mirror-what

      --mirror-base <MIRROR_BASE>
          with --mirror: world | node | parent | X,Y,Z
          
          [default: world]

      --mirror-what <MIRROR_WHAT>
          with --mirror: both | geometry | axes
          
          [default: both]

      --no-affect-children
          with --mirror: mirror only the top node, children keep their world place

      --dry-run
          compute and report only, write nothing

  -h, --help
          Print help
```

#### `upfit-cli node mirror`

```text
Mirror a node in place (ZModeler Mirror at object level): geometry and / or axes, children included unless --no-affect-children

Usage: upfit-cli node mirror [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node to mirror (name or #index)

      --axis <AXIS>
          mirror axis = the plane's normal (x = left / right)
          
          [default: x]

      --quiet
          no human progress / summary lines

      --base <BASE>
          plane position: world (the car's centre line), node (the node's own origin and axes), parent (the parent's origin and axes) or a world point X,Y,Z (ZModeler Base to pivot)
          
          [default: world]

      --strict
          treat findings / warnings as errors (exit 1)

      --what <WHAT>
          both = shape and axes (default), geometry = the shape only (axes stay), axes = the axes only (the part moves to the mirror place unreflected: symmetric parts)
          
          [default: both]

      --no-affect-children
          leave the children where they are (default: mirror the whole subtree)

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli node align`

```text
Align a node to another node (position / orientation / chosen world axes) or onto a face of a mesh

Usage: upfit-cli node align [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node to move (name or #index; a LOD slot moves its part)

      --quiet
          no human progress / summary lines

      --to <TO>
          align to this node

      --strict
          treat findings / warnings as errors (exit 1)

      --to-face <TO_FACE>
          align to a face: OTHER:FACE

      --what <WHAT>
          both | position | orientation | world axes like x,z (position only on those axes)
          
          [default: both]

      --up <UP>
          with --to-face: the node axis put along the face normal
          
          [default: y]

      --offset <OFFSET>
          with --to-face: metres off the face along its normal
          
          [default: 0]

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli node disable`

```text
Disable a node (still drawn, not selectable in the app; ZModeler Display > Disable) or enable it again with --clear; --subtree for all children

Usage: upfit-cli node disable [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node name or #index

      --clear
          enable again

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

      --subtree
          the whole subtree

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

### `upfit-cli uv`

```text
UV editing: info, channels, add-channel, copy-channel, remove-channel, project, unwrap, pack, seams, export-layout

Usage: upfit-cli uv [OPTIONS] <COMMAND>

Commands:
  info            UV statistics of a node's channel: UV vertices, islands, seams, pins, marked seams, flipped faces, overlapping islands, stretch, and per island bounds / area / texel density
  channels        UV channels of a node with their meaning for its shaders (which samplers / textures read each channel, which channels the exporter writes) and channel findings
  add-channel     Add a UV channel (zeros, or a copy of another channel); later channels move up
  copy-channel    Copy one UV channel onto another (ZModeler's "generate new, copy from channel"); --to may be one past the last channel (it is added). Default: the whole node
  remove-channel  Remove a UV channel (ZModeler's Remove UV); later channels move down. The only channel cannot be removed
  project         Generate new UVs by projection (ZModeler's Edit UV > Generate New): planar along --direction (the view direction), box, cylinder or sphere around --axis. Default: the whole node, fitted into 0..1 keeping the aspect ratio
  unwrap          Unwrap: conformal (LSCM) flattening cut along marked seams (and existing UV splits unless --continuous), keeping pinned UVs, then packed; --smart = smart project (group by normal angle, project, pack). Default: the whole node
  pack            Pack islands into 0..1 without overlaps (bounding-box shelf packing with a pixel margin)
  seams           Mark seams: from the current UV islands, by face angle, on hard edges; or clear them all
  export-layout   Write the UV layout of one or more nodes as a PNG or SVG (the livery template): island borders in --seam-color, other edges in --outline, faces filled unless --no-fill
  help            Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli uv info`

```text
UV statistics of a node's channel: UV vertices, islands, seams, pins, marked seams, flipped faces, overlapping islands, stretch, and per island bounds / area / texel density

Usage: upfit-cli uv info [OPTIONS] --node <NODE> <INPUT>

Arguments:
  <INPUT>
          project folder (.upfit), .z3d or another model Upfit opens

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node name or #index

      --channel <CHANNEL>
          UV channel (0 = first)
          
          [default: 0]

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

      --texture-size <TEXTURE_SIZE>
          texture size (pixels) for the texel density column
          
          [default: 2048]

  -h, --help
          Print help
```

#### `upfit-cli uv channels`

```text
UV channels of a node with their meaning for its shaders (which samplers / textures read each channel, which channels the exporter writes) and channel findings

Usage: upfit-cli uv channels [OPTIONS] --node <NODE> <INPUT>

Arguments:
  <INPUT>
          project folder (.upfit), .z3d or another model Upfit opens

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node name or #index

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli uv add-channel`

```text
Add a UV channel (zeros, or a copy of another channel); later channels move up

Usage: upfit-cli uv add-channel [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --at <AT>
          position (default: after the last)

      --quiet
          no human progress / summary lines

      --copy-of <COPY_OF>
          fill with a copy of this channel

      --strict
          treat findings / warnings as errors (exit 1)

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli uv copy-channel`

```text
Copy one UV channel onto another (ZModeler's "generate new, copy from channel"); --to may be one past the last channel (it is added). Default: the whole node

Usage: upfit-cli uv copy-channel [OPTIONS] --node <NODE> --from <FROM> --to <TO> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --from <FROM>
          UV channel to copy

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

      --to <TO>
          UV channel to write

      --faces <FACES>
          triangles of the node's mesh: ranges like `0-41,57`

      --material <MATERIAL>
          every triangle using this material (scene material index or name)

      --all
          every triangle of the node

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli uv remove-channel`

```text
Remove a UV channel (ZModeler's Remove UV); later channels move down. The only channel cannot be removed

Usage: upfit-cli uv remove-channel [OPTIONS] --node <NODE> --channel <CHANNEL> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --channel <CHANNEL>
          UV channel to remove

      --quiet
          no human progress / summary lines

      --dry-run
          show what would change, write nothing

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli uv project`

```text
Generate new UVs by projection (ZModeler's Edit UV > Generate New): planar along --direction (the view direction), box, cylinder or sphere around --axis. Default: the whole node, fitted into 0..1 keeping the aspect ratio

Usage: upfit-cli uv project [OPTIONS] --node <NODE> --method <METHOD> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --channel <CHANNEL>
          UV channel (0 = first)
          
          [default: 0]

      --quiet
          no human progress / summary lines

      --faces <FACES>
          triangles of the node's mesh: ranges like `0-41,57`

      --strict
          treat findings / warnings as errors (exit 1)

      --material <MATERIAL>
          every triangle using this material (scene material index or name)

      --all
          every triangle of the node

      --method <METHOD>
          planar | box | cylinder | sphere

      --direction <DIRECTION>
          planar: view direction x,y,z (mesh-local); default 0,0,-1

      --up <UP>
          planar: direction that becomes up in the image (x,y,z)

      --axis <AXIS>
          cylinder / sphere: axis x,y,z (default 0,1,0)

      --center <CENTER>
          cylinder / sphere: centre x,y,z (default: selection bounds centre)

      --no-fit
          do not fit into 0..1 (use --scale UV units per metre)

      --no-keep-aspect
          fit U and V separately (stretches to fill the square)

      --scale <SCALE>
          UV units per metre, with --no-fit
          
          [default: 1]

      --separate-islands
          keep the selection's existing islands as separate charts (Continuous mesh surface OFF)

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli uv unwrap`

```text
Unwrap: conformal (LSCM) flattening cut along marked seams (and existing UV splits unless --continuous), keeping pinned UVs, then packed; --smart = smart project (group by normal angle, project, pack). Default: the whole node

Usage: upfit-cli uv unwrap [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --channel <CHANNEL>
          UV channel (0 = first)
          
          [default: 0]

      --quiet
          no human progress / summary lines

      --faces <FACES>
          triangles of the node's mesh: ranges like `0-41,57`

      --strict
          treat findings / warnings as errors (exit 1)

      --material <MATERIAL>
          every triangle using this material (scene material index or name)

      --all
          every triangle of the node

      --continuous
          Continuous mesh surface: cut only along marked seams

      --cut-hard-edges
          also cut along hard (normal-split) edges

      --no-pins
          ignore pins

      --no-pack
          do not pack: each chart stays where its old UVs were

      --smart
          smart project instead of LSCM

      --angle <ANGLE>
          smart project: angle limit in degrees
          
          [default: 66]

      --margin <MARGIN>
          gap between islands and to the border, in texture pixels
          
          [default: 4]

      --texture-size <TEXTURE_SIZE>
          texture size the margin refers to (pixels, the larger side)
          
          [default: 1024]

      --no-rotate
          do not turn islands

      --keep-scale
          keep island sizes (islands that do not fit end up outside 0..1)

      --no-average
          do not equalise texel density first

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli uv pack`

```text
Pack islands into 0..1 without overlaps (bounding-box shelf packing with a pixel margin)

Usage: upfit-cli uv pack [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --channel <CHANNEL>
          UV channel (0 = first)
          
          [default: 0]

      --quiet
          no human progress / summary lines

      --islands <ISLANDS>
          island ids (ranges like 0-3,7; see `uv info`); default all

      --strict
          treat findings / warnings as errors (exit 1)

      --margin <MARGIN>
          gap between islands and to the border, in texture pixels
          
          [default: 4]

      --texture-size <TEXTURE_SIZE>
          texture size the margin refers to (pixels, the larger side)
          
          [default: 1024]

      --no-rotate
          do not turn islands

      --keep-scale
          keep island sizes (islands that do not fit end up outside 0..1)

      --no-average
          do not equalise texel density first

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli uv seams`

```text
Mark seams: from the current UV islands, by face angle, on hard edges; or clear them all

Usage: upfit-cli uv seams [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          mesh node: its name (case-insensitive) or `#index`

      --channel <CHANNEL>
          UV channel (0 = first)
          
          [default: 0]

      --quiet
          no human progress / summary lines

      --from-islands
          mark the borders of the current UV islands

      --strict
          treat findings / warnings as errors (exit 1)

      --angle <ANGLE>
          mark edges whose faces meet at more than this many degrees

      --hard-edges
          mark hard (normal-split) edges

      --clear
          remove every marked seam

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli uv export-layout`

```text
Write the UV layout of one or more nodes as a PNG or SVG (the livery template): island borders in --seam-color, other edges in --outline, faces filled unless --no-fill

Usage: upfit-cli uv export-layout [OPTIONS] --node <NODE> --out <OUT> <INPUT>

Arguments:
  <INPUT>
          project folder (.upfit), .z3d or another model Upfit opens

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node name(s) or #index, comma-separated

      --channel <CHANNEL>
          UV channel (0 = first)
          
          [default: 0]

      --quiet
          no human progress / summary lines

      --out <OUT>
          output .png or .svg

      --strict
          treat findings / warnings as errors (exit 1)

      --size <SIZE>
          pixels: N or WxH
          
          [default: 2048]

      --material <MATERIAL>
          only faces of this material (index or name)

      --no-fill
          draw only the edges

      --borders-only
          draw only island borders

      --outline <OUTLINE>
          edge colour RRGGBB[AA]
          
          [default: ffffffff]

      --seam-color <SEAM_COLOR>
          island border colour RRGGBB[AA]
          
          [default: ff4040ff]

      --background <BACKGROUND>
          background RRGGBB[AA] (default transparent)
          
          [default: 00000000]

      --flip-v
          V = 0 at the bottom row (OpenGL); default V = 0 at the top (GTA / DirectX)

  -h, --help
          Print help
```

### `upfit-cli kit`

```text
Mod kits: list, add, add-entry, unmark, remove, set, import, link, preview, validate, scan-ids, free-id, templates

Usage: upfit-cli kit [OPTIONS] <COMMAND>

Commands:
  list       Kits of the project with their mods, the parts each mod uses and the finding counts
  add        Add an empty kit (id: --id, else a free id above every vanilla id, avoiding the ids found by --scan; name: Rockstar's <id>_<vehicle>_modkit unless --name)
  add-entry  Turn scene parts into a mod of a kit (one undo step): picks the model name (<vehicle>_<word><n>), records the attachment bone, leaves the parts out of the car's own .yft and exports them as <model>.yft. --template fills slot / bone / label / word
  unmark     Turn mod parts back into normal parts (the mod is removed when it has no parts left)
  remove     Remove a kit, or one mod of it (--entry); its parts become normal parts unless --keep-parts
  set        Set kit fields (name, id, type) or, with --entry, mod fields (label, type, bone, collision-bone, model-name, hide-bones, linked, weight, audio-apply, turn-off-extra, disable-bonnet-camera, allow-bonnet-slide, camera-pos)
  import     Import the <Kits> of a carcols.meta into the project (kept byte-for-byte on export); mods whose model name matches a part's name are listed, use `kit add-entry` / the app to assign the others
  link       Write the kit names into the project's carvariations.meta <kits> list (the package build does this too)
  preview    Which parts are visible with chosen mods fitted (mod-shop preview): --fit VMT_ROOF=0
  validate   Kit findings (ids, names, bones, labels, links; --scan DIR adds id clashes with the carcols files found there)
  scan-ids   List kit ids and siren setting ids used by every carcols file under a folder (your FiveM server's resources or your mods folder) and the ids used twice
  free-id    Print a free kit id (above every vanilla id, not used in --scan DIR or the project)
  templates  Built-in templates for police equipment slots and how well each is grounded
  help       Print this message or the help of the given subcommand(s)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli kit list`

```text
Kits of the project with their mods, the parts each mod uses and the finding counts

Usage: upfit-cli kit list [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli kit add`

```text
Add an empty kit (id: --id, else a free id above every vanilla id, avoiding the ids found by --scan; name: Rockstar's <id>_<vehicle>_modkit unless --name)

Usage: upfit-cli kit add [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --id <ID>
          kit id (1..65534); default: a free id from 1000 to 1023, then a free one below 999

      --json
          machine-readable output: one JSON document on stdout

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --high-id
          pick an id above 1023 (FiveM / limit adjuster): single player needs a kit limit adjuster for it

      --quiet
          no human progress / summary lines

      --name <NAME>
          kit name; default <id>_<vehicle>_modkit

      --strict
          treat findings / warnings as errors (exit 1)

      --type <KIT_TYPE>
          MKT_STANDARD (default), MKT_SPORT, MKT_SUV or MKT_SPECIAL
          
          [default: MKT_STANDARD]

      --vehicle <VEHICLE>
          vehicle model name (default: from the project's vehicles.meta)

      --scan <SCAN>
          folder to scan for ids already in use (FiveM resources / mods folder)

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli kit add-entry`

```text
Turn scene parts into a mod of a kit (one undo step): picks the model name (<vehicle>_<word><n>), records the attachment bone, leaves the parts out of the car's own .yft and exports them as <model>.yft. --template fills slot / bone / label / word

Usage: upfit-cli kit add-entry [OPTIONS] --node <NODES> <PROJECT>

Arguments:
  <PROJECT>
          the project folder (.upfit)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --kit <KIT>
          kit index (see `kit list`)
          
          [default: 0]

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --node <NODES>
          part(s) that make up the mod: name or #index (repeat)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

      --template <TEMPLATE>
          template key (see `kit templates`): fills type, bone, label, name word

      --type <MOD_TYPE>
          slot type (VMT_ROOF, VMT_BUMPER_F, ...)

      --bone <BONE>
          attachment bone (default: template's, else chassis)

      --collision-bone <COLLISION_BONE>
          collision bone (default: same as --bone)

      --label <LABEL>
          mod shop label

      --model-name <MODEL_NAME>
          explicit model name (default <vehicle>_<word><n>)

      --word <WORD>
          word in the generated model name (lbar, pbar, ...)

      --hide-bone <HIDE_BONES>
          stock bone hidden while the mod is fitted (repeat)

      --linked <LINKED>
          part exported as a linked model of this mod (repeat)

      --vehicle <VEHICLE>
          vehicle model name (default: from the project's vehicles.meta)

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli kit unmark`

```text
Turn mod parts back into normal parts (the mod is removed when it has no parts left)

Usage: upfit-cli kit unmark [OPTIONS] --node <NODES> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --node <NODES>
          top part of a mod (repeat)

      --dry-run
          show what would change, write nothing

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli kit remove`

```text
Remove a kit, or one mod of it (--entry); its parts become normal parts unless --keep-parts

Usage: upfit-cli kit remove [OPTIONS] --kit <KIT> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --kit <KIT>
          kit index (see `kit list`)

      --entry <ENTRY>
          remove only this mod of the kit

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --quiet
          no human progress / summary lines

      --keep-parts
          keep the parts flagged (they stay out of the car)

      --strict
          treat findings / warnings as errors (exit 1)

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli kit set`

```text
Set kit fields (name, id, type) or, with --entry, mod fields (label, type, bone, collision-bone, model-name, hide-bones, linked, weight, audio-apply, turn-off-extra, disable-bonnet-camera, allow-bonnet-slide, camera-pos)

Usage: upfit-cli kit set [OPTIONS] --kit <KIT> --set <SETS> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --kit <KIT>
          kit index (see `kit list`)

      --entry <ENTRY>
          mod of the kit to change (default: the kit itself)

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --quiet
          no human progress / summary lines

      --set <SETS>
          FIELD=VALUE (repeat); lists are comma separated

      --strict
          treat findings / warnings as errors (exit 1)

      --dry-run
          show what would change, write nothing

  -h, --help
          Print help
```

#### `upfit-cli kit import`

```text
Import the <Kits> of a carcols.meta into the project (kept byte-for-byte on export); mods whose model name matches a part's name are listed, use `kit add-entry` / the app to assign the others

Usage: upfit-cli kit import [OPTIONS] <PROJECT> <CARCOLS>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

  <CARCOLS>
          carcols.meta to read the <Kits> from

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --id <IDS>
          import only these kit ids (repeat); default all

      --json
          machine-readable output: one JSON document on stdout

      --dry-run
          show what would change, write nothing

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli kit link`

```text
Write the kit names into the project's carvariations.meta <kits> list (the package build does this too)

Usage: upfit-cli kit link [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --vehicle <VEHICLE>
          vehicle model name (default: from the project's vehicles.meta)

      --dry-run
          show what would change, write nothing

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli kit preview`

```text
Which parts are visible with chosen mods fitted (mod-shop preview): --fit VMT_ROOF=0

Usage: upfit-cli kit preview [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --kit <KIT>
          kit index (see `kit list`)
          
          [default: 0]

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --fit <FIT>
          VMT_TYPE=INDEX: fit the INDEX-th mod of that slot (repeat); none = stock car

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli kit validate`

```text
Kit findings (ids, names, bones, labels, links; --scan DIR adds id clashes with the carcols files found there)

Usage: upfit-cli kit validate [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --scan <SCAN>
          folder with other cars' carcols files (id clash check)

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --quiet
          no human progress / summary lines

      --vehicle <VEHICLE>
          vehicle model name (default: from the project's vehicles.meta)

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli kit scan-ids`

```text
List kit ids and siren setting ids used by every carcols file under a folder (your FiveM server's resources or your mods folder) and the ids used twice

Usage: upfit-cli kit scan-ids [OPTIONS] <FOLDER>

Arguments:
  <FOLDER>
          folder to scan recursively (*.meta / *.xml with <CVehicleModelInfoVarGlobal>)

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli kit free-id`

```text
Print a free kit id (above every vanilla id, not used in --scan DIR or the project)

Usage: upfit-cli kit free-id [OPTIONS]

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --scan <SCAN>
          folder to scan for ids already in use

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --project <PROJECT>
          also avoid this project's kit ids; its vehicle name seeds the pick

      --quiet
          no human progress / summary lines

      --seed <SEED>
          name that seeds the pick (so two cars rarely land on the same number)

      --strict
          treat findings / warnings as errors (exit 1)

      --min <MIN>
          lowest id to consider (up to 1023, or with --high-id above it); default: 1000 to 1023, then a free one below 999

      --high-id
          pick an id above 1023 (FiveM / limit adjuster): single player needs a kit limit adjuster for it

  -h, --help
          Print help
```

#### `upfit-cli kit templates`

```text
Built-in templates for police equipment slots and how well each is grounded

Usage: upfit-cli kit templates [OPTIONS]

Options:
      --addons-dir <ADDONS_DIR>
          add-ons root the Mod kits on / off switch is read from (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons; never created by `kit`)

      --json
          machine-readable output: one JSON document on stdout

      --even-if-addon-off
          run even when the Mod kits add-on is switched off

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli import`

```text
Model import: info, yft, obj, gltf, fbx; OBJ export is `export obj`

Usage: upfit-cli import [OPTIONS] <COMMAND>

Commands:
  info  What is inside a model file (format, companions, counts, materials, what would be dropped); writes nothing
  yft   GTA V vehicle: <name>.yft (+ <name>_hi.yft, <name>.ytd, <name>+hi.ytd found next to it or given). The car's own vehicles.meta, handling.meta, carvariations.meta and carcols.meta are read too: from the folder of the .yft, a data folder in it, or the data folder of the package it is in. A dlc.rpf or vehicles.rpf in place of the .yft works too: the files then come out of the archive
  obj   Wavefront OBJ (+ .mtl and textures)
  gltf  glTF 2.0 (.gltf / .glb)
  fbx   Autodesk FBX 7.x, binary or ASCII: units and axes come from the file's own settings unless --manual-axes (then --scale / --up / --forward / --left-handed apply); skins, animations, cameras and lights are listed as not imported
  help  Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli import info`

```text
What is inside a model file (format, companions, counts, materials, what would be dropped); writes nothing

Usage: upfit-cli import info [OPTIONS] <FILE>

Arguments:
  <FILE>
          model file (.yft, .obj, .gltf, .glb, .fbx)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --scale <SCALE>
          file units -> metres (0.01 = centimetres, 0.0254 = inches)
          
          [default: 1]

      --quiet
          no human progress / summary lines

      --up <UP>
          file axis pointing up: +x -x +y -y +z -z
          
          [default: +y]

      --forward <FORWARD>
          file axis pointing to the vehicle's front (nose)
          
          [default: -z]

      --strict
          treat findings / warnings as errors (exit 1)

      --left-handed
          the file is left-handed (no mirror into ZModeler space)

      --flip-winding
          reverse every triangle (faces pointing inward)

      --flip-v
          flip V on every UV channel

      --smoothing <SMOOTHING>
          smoothing angle (degrees) for normals the file does not have
          
          [default: 45]

      --texture-dir <TEXTURE_DIRS>
          extra folder searched for textures; repeatable

      --material <MATERIALS>
          per-material choice: `SOURCE=shader:vehicle_paint1` or `SOURCE=existing:NAME`; repeatable

  -h, --help
          Print help
```

#### `upfit-cli import yft`

```text
GTA V vehicle: <name>.yft (+ <name>_hi.yft, <name>.ytd, <name>+hi.ytd found next to it or given). The car's own vehicles.meta, handling.meta, carvariations.meta and carcols.meta are read too: from the folder of the .yft, a data folder in it, or the data folder of the package it is in. A dlc.rpf or vehicles.rpf in place of the .yft works too: the files then come out of the archive

Usage: upfit-cli import yft [OPTIONS] [FILES]...

Arguments:
  [FILES]...
          the .yft (companions are found next to it; extra paths override), or one .rpf archive

Options:
      --car <NAME>
          which car of the .rpf, needed when it has several

      --json
          machine-readable output: one JSON document on stdout

      --gta <GTA>
          folder of your GTA V, only for a .rpf with AES encryption: the key is read from its GTA5.exe and not saved

      --quiet
          no human progress / summary lines

      --meta <FILE_OR_FOLDER>
          a .meta file of the car, or a folder with them; repeatable (then no other folder is searched)

      --strict
          treat findings / warnings as errors (exit 1)

      --no-own-meta
          do not look for the car's own .meta files

      --out <OUT>
          create this new project folder (.upfit) from the model

      --into <INTO>
          merge into this existing project (one undo step, saved)

      --parent <PARENT>
          with --into: parent node name (default: top level; exported fixed to the chassis)

      --use-material <USE_MATERIAL>
          with --into: every imported face uses this project material

      --dry-run
          print what would be imported, write nothing

  -h, --help
          Print help
```

#### `upfit-cli import obj`

```text
Wavefront OBJ (+ .mtl and textures)

Usage: upfit-cli import obj [OPTIONS] <FILE>

Arguments:
  <FILE>
          the .obj file

Options:
      --json
          machine-readable output: one JSON document on stdout

      --out <OUT>
          create this new project folder (.upfit) from the model

      --into <INTO>
          merge into this existing project (one undo step, saved)

      --quiet
          no human progress / summary lines

      --parent <PARENT>
          with --into: parent node name (default: top level; exported fixed to the chassis)

      --strict
          treat findings / warnings as errors (exit 1)

      --use-material <USE_MATERIAL>
          with --into: every imported face uses this project material

      --dry-run
          print what would be imported, write nothing

      --scale <SCALE>
          file units -> metres (0.01 = centimetres, 0.0254 = inches)
          
          [default: 1]

      --up <UP>
          file axis pointing up: +x -x +y -y +z -z
          
          [default: +y]

      --forward <FORWARD>
          file axis pointing to the vehicle's front (nose)
          
          [default: -z]

      --left-handed
          the file is left-handed (no mirror into ZModeler space)

      --flip-winding
          reverse every triangle (faces pointing inward)

      --flip-v
          flip V on every UV channel

      --smoothing <SMOOTHING>
          smoothing angle (degrees) for normals the file does not have
          
          [default: 45]

      --texture-dir <TEXTURE_DIRS>
          extra folder searched for textures; repeatable

      --material <MATERIALS>
          per-material choice: `SOURCE=shader:vehicle_paint1` or `SOURCE=existing:NAME`; repeatable

  -h, --help
          Print help
```

#### `upfit-cli import gltf`

```text
glTF 2.0 (.gltf / .glb)

Usage: upfit-cli import gltf [OPTIONS] <FILE>

Arguments:
  <FILE>
          the .gltf or .glb file

Options:
      --json
          machine-readable output: one JSON document on stdout

      --out <OUT>
          create this new project folder (.upfit) from the model

      --into <INTO>
          merge into this existing project (one undo step, saved)

      --quiet
          no human progress / summary lines

      --parent <PARENT>
          with --into: parent node name (default: top level; exported fixed to the chassis)

      --strict
          treat findings / warnings as errors (exit 1)

      --use-material <USE_MATERIAL>
          with --into: every imported face uses this project material

      --dry-run
          print what would be imported, write nothing

      --scale <SCALE>
          file units -> metres (0.01 = centimetres, 0.0254 = inches)
          
          [default: 1]

      --up <UP>
          file axis pointing up: +x -x +y -y +z -z
          
          [default: +y]

      --forward <FORWARD>
          file axis pointing to the vehicle's front (nose)
          
          [default: -z]

      --left-handed
          the file is left-handed (no mirror into ZModeler space)

      --flip-winding
          reverse every triangle (faces pointing inward)

      --flip-v
          flip V on every UV channel

      --smoothing <SMOOTHING>
          smoothing angle (degrees) for normals the file does not have
          
          [default: 45]

      --texture-dir <TEXTURE_DIRS>
          extra folder searched for textures; repeatable

      --material <MATERIALS>
          per-material choice: `SOURCE=shader:vehicle_paint1` or `SOURCE=existing:NAME`; repeatable

  -h, --help
          Print help
```

#### `upfit-cli import fbx`

```text
Autodesk FBX 7.x, binary or ASCII: units and axes come from the file's own settings unless --manual-axes (then --scale / --up / --forward / --left-handed apply); skins, animations, cameras and lights are listed as not imported

Usage: upfit-cli import fbx [OPTIONS] <FILE>

Arguments:
  <FILE>
          the .fbx file

Options:
      --json
          machine-readable output: one JSON document on stdout

      --out <OUT>
          create this new project folder (.upfit) from the model

      --into <INTO>
          merge into this existing project (one undo step, saved)

      --quiet
          no human progress / summary lines

      --parent <PARENT>
          with --into: parent node name (default: top level; exported fixed to the chassis)

      --strict
          treat findings / warnings as errors (exit 1)

      --use-material <USE_MATERIAL>
          with --into: every imported face uses this project material

      --dry-run
          print what would be imported, write nothing

      --scale <SCALE>
          file units -> metres (0.01 = centimetres, 0.0254 = inches)
          
          [default: 1]

      --up <UP>
          file axis pointing up: +x -x +y -y +z -z
          
          [default: +y]

      --forward <FORWARD>
          file axis pointing to the vehicle's front (nose)
          
          [default: -z]

      --left-handed
          the file is left-handed (no mirror into ZModeler space)

      --flip-winding
          reverse every triangle (faces pointing inward)

      --flip-v
          flip V on every UV channel

      --smoothing <SMOOTHING>
          smoothing angle (degrees) for normals the file does not have
          
          [default: 45]

      --texture-dir <TEXTURE_DIRS>
          extra folder searched for textures; repeatable

      --material <MATERIALS>
          per-material choice: `SOURCE=shader:vehicle_paint1` or `SOURCE=existing:NAME`; repeatable

      --manual-axes
          ignore the file's unit scale and axis system; use --scale / --up / --forward

  -h, --help
          Print help
```

### `upfit-cli rpf`

```text
GTA V archives (dlc.rpf, vehicles.rpf): list, extract, build

Usage: upfit-cli rpf [OPTIONS] <COMMAND>

Commands:
  list     What is in an archive, archives inside it included, and which cars; writes nothing
  extract  Unpack an archive into a new folder. An archive inside it becomes a folder with its name. Models and textures come out as the .yft and .ytd files other tools know. Scripts and encrypted files are left out
  build    Build a new archive from a folder. A folder in it whose name ends in .rpf becomes an archive inside. The result is read back and compared before it gets its name. One PC loaded packs built this way in story mode; nothing else was tried
  help     Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli rpf list`

```text
What is in an archive, archives inside it included, and which cars; writes nothing

Usage: upfit-cli rpf list [OPTIONS] <PACK>

Arguments:
  <PACK>
          the .rpf archive

Options:
      --gta <GTA>
          folder of your GTA V, only for an archive with AES encryption: the key is read from its GTA5.exe and not saved

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli rpf extract`

```text
Unpack an archive into a new folder. An archive inside it becomes a folder with its name. Models and textures come out as the .yft and .ytd files other tools know. Scripts and encrypted files are left out

Usage: upfit-cli rpf extract [OPTIONS] --out <OUT> <PACK>

Arguments:
  <PACK>
          the .rpf archive; it is only read

Options:
      --json
          machine-readable output: one JSON document on stdout

      --out <OUT>
          folder to write to; it must be new or empty

      --gta <GTA>
          folder of your GTA V, only for an archive with AES encryption: the key is read from its GTA5.exe and not saved

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli rpf build`

```text
Build a new archive from a folder. A folder in it whose name ends in .rpf becomes an archive inside. The result is read back and compared before it gets its name. One PC loaded packs built this way in story mode; nothing else was tried

Usage: upfit-cli rpf build [OPTIONS] --out <OUT> <DIR>

Arguments:
  <DIR>
          folder with the contents, for example one that `rpf extract` made

Options:
      --json
          machine-readable output: one JSON document on stdout

      --out <OUT>
          the .rpf to write

      --quiet
          no human progress / summary lines

      --replace
          replace the file if it is there already

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli refimage`

```text
Background reference images: list, add, set, calibrate, remove

Usage: upfit-cli refimage [OPTIONS] <COMMAND>

Commands:
  list       List the project's background reference images (per view and free planes)
  add        Add a reference image (PNG / JPEG / DDS) to a view or a free plane; one undo step. Stored in the project, never exported into the vehicle package
  set        Change a reference image (placement refused while it is locked unless --locked no)
  calibrate  Set the scale from two points of the image (pixels) and their real distance (metres); the first point stays where it is in the view
  remove     Remove a reference image (the picture stays in the project's image store)
  help       Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli refimage list`

```text
List the project's background reference images (per view and free planes)

Usage: upfit-cli refimage list [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli refimage add`

```text
Add a reference image (PNG / JPEG / DDS) to a view or a free plane; one undo step. Stored in the project, never exported into the vehicle package

Usage: upfit-cli refimage add [OPTIONS] <PROJECT> <IMAGE>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

  <IMAGE>
          the picture (PNG, JPEG or DDS)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --view <VIEW>
          view: front, back, left, right, top, bottom

      --plane <PLANE>
          free image plane: centre X,Y,Z (metres) and rotation quaternion QX,QY,QZ,QW as `X,Y,Z;QX,QY,QZ,QW`

      --quiet
          no human progress / summary lines

      --scale <SCALE>
          metres per image pixel

      --strict
          treat findings / warnings as errors (exit 1)

      --width-m <WIDTH_M>
          image width in metres (sets the scale)

      --offset <OFFSET>
          image centre in the view, metres X,Y (view right, view up)

      --rotation <ROTATION>
          in-plane rotation, degrees counter-clockwise

      --opacity <OPACITY>
          0..1

      --flip <FLIP>
          mirror the picture left / right

      --name <NAME>
          name of the reference image

      --in-front
          draw over the model (default: behind)

      --locked
          lock its placement

  -h, --help
          Print help
```

#### `upfit-cli refimage set`

```text
Change a reference image (placement refused while it is locked unless --locked no)

Usage: upfit-cli refimage set [OPTIONS] --id <ID> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --id <ID>
          number of the reference image (see `refimage list`)

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --view <VIEW>
          view: front, back, left, right, top, bottom

      --plane <PLANE>
          free image plane: centre X,Y,Z (metres) and rotation quaternion QX,QY,QZ,QW as `X,Y,Z;QX,QY,QZ,QW`

      --strict
          treat findings / warnings as errors (exit 1)

      --scale <SCALE>
          metres per image pixel

      --width-m <WIDTH_M>
          image width in metres (sets the scale)

      --offset <OFFSET>
          image centre in the view, metres X,Y (view right, view up)

      --rotation <ROTATION>
          in-plane rotation, degrees counter-clockwise

      --opacity <OPACITY>
          0..1

      --flip <FLIP>
          mirror the picture left / right

      --name <NAME>
          name of the reference image

      --depth <DEPTH>
          behind | in-front

      --visible <VISIBLE>
          yes | no

      --locked <LOCKED>
          yes | no

  -h, --help
          Print help
```

#### `upfit-cli refimage calibrate`

```text
Set the scale from two points of the image (pixels) and their real distance (metres); the first point stays where it is in the view

Usage: upfit-cli refimage calibrate [OPTIONS] --id <ID> --p1 <P1> --p2 <P2> --distance <DISTANCE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --id <ID>
          number of the reference image (see `refimage list`)

      --json
          machine-readable output: one JSON document on stdout

      --p1 <P1>
          first point, image pixels X,Y (from the top-left corner)

      --quiet
          no human progress / summary lines

      --p2 <P2>
          second point, image pixels X,Y

      --strict
          treat findings / warnings as errors (exit 1)

      --distance <DISTANCE>
          real distance between the two points, metres

  -h, --help
          Print help
```

#### `upfit-cli refimage remove`

```text
Remove a reference image (the picture stays in the project's image store)

Usage: upfit-cli refimage remove [OPTIONS] --id <ID> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --id <ID>
          number of the reference image (see `refimage list`)

      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli instance`

```text
Instances / linked copies: list, of, unique, replace

Usage: upfit-cli instance [OPTIONS] <COMMAND>

Commands:
  list     Meshes shared by several nodes (instance groups) and parts that are instances of each other
  of       Every node / part sharing geometry with this one ("select all instances of this")
  unique   Give nodes / parts their own copy of shared geometry (LOD and collision slots included); one undo step
  replace  Replace the geometry of nodes / parts with an instance of another one (slots matched by LOD level); one undo step
  help     Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli instance list`

```text
Meshes shared by several nodes (instance groups) and parts that are instances of each other

Usage: upfit-cli instance list [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli instance of`

```text
Every node / part sharing geometry with this one ("select all instances of this")

Usage: upfit-cli instance of [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          node name or #index

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli instance unique`

```text
Give nodes / parts their own copy of shared geometry (LOD and collision slots included); one undo step

Usage: upfit-cli instance unique [OPTIONS] --node <NODE> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          repeatable

      --dry-run
          show what would change, write nothing

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli instance replace`

```text
Replace the geometry of nodes / parts with an instance of another one (slots matched by LOD level); one undo step

Usage: upfit-cli instance replace [OPTIONS] --node <NODE> --with <WITH> <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          target(s), repeatable

      --quiet
          no human progress / summary lines

      --with <WITH>
          the part whose geometry they will share

      --dry-run
          show what would change, write nothing

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

### `upfit-cli bake`

```text
Baking: ao (texture, vertex colour, render to texture)

Usage: upfit-cli bake [OPTIONS] <COMMAND>

Commands:
  ao    Ambient occlusion of parts into a texture (PNG / DDS, laid out by a UV channel) or, with --vertex, into the vertex colour channel that is safe for the part's shader (Colour0 red on generic vehicle shaders; refused otherwise)
  help  Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli bake ao`

```text
Ambient occlusion of parts into a texture (PNG / DDS, laid out by a UV channel) or, with --vertex, into the vertex colour channel that is safe for the part's shader (Colour0 red on generic vehicle shaders; refused otherwise)

Usage: upfit-cli bake ao [OPTIONS] --node <NODE> <INPUT>

Arguments:
  <INPUT>
          project (.upfit) or any model the CLI opens (.z3d, .yft, ...; texture bakes only)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --node <NODE>
          part(s) to bake (name or #index; a compound part bakes its L0 slots); repeatable

      --out <OUT>
          write the picture here (.png or .dds); texture bakes

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

      --vertex
          bake into vertex colours instead of a texture (project only; one undo step, saved)

      --keep
          keep the baked picture in the project (image store + list; one undo step, saved)

      --diffuse
          render to texture: the part's diffuse texture multiplied by AO

      --dry-run
          with --vertex: bake and report only, change nothing (works on any model the CLI opens)

      --resolution <RESOLUTION>
          width and height of the picture, pixels
          
          [default: 1024]

      --uv <UV>
          UV channel the texture is laid out by
          
          [default: 0]

      --samples <SAMPLES>
          rays per point: more is smoother and slower
          
          [default: 64]

      --distance <DISTANCE>
          metres; longer rays count as open sky
          
          [default: 0.5]

      --bias <BIAS>
          metres
          
          [default: 0.002]

      --padding <PADDING>
          edge dilation, pixels
          
          [default: 4]

      --occluders <OCCLUDERS>
          selection | car | car-no-glass
          
          [default: car]

      --seed <SEED>
          start value of the random rays (the same number gives the same picture)
          
          [default: 1]

      --threads <THREADS>
          0 = all cores
          
          [default: 0]

      --darkest <DARKEST>
          value of a fully occluded texel / vertex (0..255)
          
          [default: 0]

      --allow-overlap
          bake even when UVs overlap (shared texels get the average)

  -h, --help
          Print help
```

### `upfit-cli package`

```text
Build the LML package + FiveM resource from a project, a finished car (.yft), a .z3d or an exported car

Usage: upfit-cli package [OPTIONS] <INPUT>

Arguments:
  <INPUT>
          an Upfit project folder (*.upfit), a finished car (.yft), a .z3d, or a folder with an exported car (<name>.yft ...)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --name <NAME>
          model / package name (default: the project's vehicles.meta model name, or the .yft's name)

      --out <OUT>
          output dir for lml/<name> and fivem/<name> (default: out/<name>, or the folder itself for an exported car)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

      --title <TITLE>
          text shown after the name, e.g. "Cruiser Utility" (default: none)

      --author <AUTHOR>
          who made the car (default: the project's author; nobody is named without one)

      --meta <FILE_OR_FOLDER>
          the car's own .meta file, or a folder with them; repeatable. Without it the metas in a project, or beside a .yft, are used

      --no-own-meta
          do not look for .meta files beside a .yft or in the folder of an exported car (what a project holds is still used)

      --credit <CREDIT>
          CREDITS.txt line (repeatable)

      --siren-id <SIREN_ID>
          siren setting id for a car without carvariations.meta and carcols.meta of its own
          
          [default: 113]

      --any-stream
          ship whatever model and texture files exist, also when some are missing

      --addons-dir <ADDONS_DIR>
          add-ons root for add-on contributions (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

      --no-addons
          leave add-on files / findings out of the package

      --plain-car
          the project holds mod kits but the Mod kits add-on is off - build it anyway as a plain car (mod parts are left out and no kits are written). Without this flag such a build is refused

      --lock
          lock the model: Upfit and ZModeler refuse to import the exported .yft files (a request to other people, not a protection: other tools can ignore or remove it)

  -h, --help
          Print help
```

### `upfit-cli install`

```text
Install an LML package into <GTA>/lml and list it in mods.xml (earlier Upfit test packages are moved out)

Usage: upfit-cli install [OPTIONS] <PACKAGE>

Arguments:
  <PACKAGE>
          LML package folder (lml/<name> from `package`)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --park-others
          also move every other package aside, so that only this car is loaded

      --gta <GTA>
          GTA V folder (default: saved settings, else the Steam libraries and the usual Rockstar and Epic folders)

      --quiet
          no human progress / summary lines

      --park-dir <PARK_DIR>
          where replaced/uninstalled packages are moved (never deleted)

      --strict
          treat findings / warnings as errors (exit 1)

      --dry-run
          print the steps instead of doing them

  -h, --help
          Print help
```

### `upfit-cli uninstall`

```text
Uninstall the last Upfit install and put back what it had moved out

Usage: upfit-cli uninstall [OPTIONS]

Options:
      --json
          machine-readable output: one JSON document on stdout

      --no-restore
          do not put back what the install had moved out

      --gta <GTA>
          GTA V folder (default: saved settings, else the Steam libraries and the usual Rockstar and Epic folders)

      --quiet
          no human progress / summary lines

      --park-dir <PARK_DIR>
          where replaced/uninstalled packages are moved (never deleted)

      --strict
          treat findings / warnings as errors (exit 1)

      --dry-run
          print the steps instead of doing them

  -h, --help
          Print help
```

### `upfit-cli library`

```text
Asset Library: init, list, add-base, add-part, new-project, insert, credits, zip

Usage: upfit-cli library [OPTIONS] <COMMAND>

Commands:
  init         Create a library folder (bases/, vehicle-parts/, universal-parts/, presets/, library.json)
  list         List / search assets
  show         Print an asset's asset.json
  add-base     Save a whole car (.z3d or project.upfit) as a base model
  add-part     Save nodes (default: everything) of a .z3d / project as a part
  addon-data   Print the add-on data a part carries
  new-project  New project from a base model (the base is copied, never modified)
  insert       Insert an asset into a project (one undo step) and save
  credits      Credits of a project (CREDITS.txt / README.md / forum block)
  updates      Assets used by a project that have a newer version in the library
  thumb        Set an asset's thumb.png
  export-zip   Export one asset as a .zip
  import-zip   Import an asset .zip
  help         Print this message or the help of the given subcommand(s)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli library init`

```text
Create a library folder (bases/, vehicle-parts/, universal-parts/, presets/, library.json)

Usage: upfit-cli library init [OPTIONS] <DIR>

Arguments:
  <DIR>
          folder for the new library

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --name <NAME>
          name of the library
          
          [default: "Upfit Library"]

      --no-remember
          do not store the folder in library_settings.json

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli library list`

```text
List / search assets

Usage: upfit-cli library list [OPTIONS]

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --section <SECTION>
          base | vehicle | universal

      --quiet
          no human progress / summary lines

      --tag <TAG>
          only assets with this tag; repeatable

      --search <SEARCH>
          words to look for
          
          [default: ""]

      --strict
          treat findings / warnings as errors (exit 1)

      --category <CATEGORY>
          category, e.g. lightbar

      --fits <FITS>
          only parts that fit this base

      --author <AUTHOR>
          only assets by this author

  -h, --help
          Print help
```

#### `upfit-cli library show`

```text
Print an asset's asset.json

Usage: upfit-cli library show [OPTIONS] <ASSET>

Arguments:
  <ASSET>
          asset name or id (see `library list`)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli library add-base`

```text
Save a whole car (.z3d or project.upfit) as a base model

Usage: upfit-cli library add-base [OPTIONS] <SOURCE>

Arguments:
  <SOURCE>
          the car: .z3d or Upfit project folder

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --name <NAME>
          name of the asset

      --description <DESCRIPTION>
          what the asset is
          
          [default: ""]

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

      --tags <TAGS>
          tags, comma list
          
          [default: ""]

      --author <AUTHOR>
          author to credit
          
          [default: ""]

      --credit <CREDIT>
          credit line, verbatim
          
          [default: ""]

      --url <URL>
          where the original can be found
          
          [default: ""]

      --license <LICENSE>
          free | permission-required | no-reupload | no-fivem | donation (repeatable or comma list)

      --terms-text <TERMS_TEXT>
          free-text licence / permission terms
          
          [default: ""]

      --donation <DONATION>
          the author's donation address
          
          [default: ""]

      --permission-date <PERMISSION_DATE>
          date permission was obtained (YYYY-MM-DD)
          
          [default: ""]

      --permission-note <PERMISSION_NOTE>
          what was agreed with the author
          
          [default: ""]

      --replace <REPLACE>
          re-save over this asset id (version + 1)

  -h, --help
          Print help
```

#### `upfit-cli library add-part`

```text
Save nodes (default: everything) of a .z3d / project as a part

Usage: upfit-cli library add-part [OPTIONS] <SOURCE>

Arguments:
  <SOURCE>
          the car: .z3d or Upfit project folder

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --node <NODE>
          node name to save with its subtree (repeatable; default: all top nodes)

      --name <NAME>
          name of the asset

      --quiet
          no human progress / summary lines

      --section <SECTION>
          universal | vehicle
          
          [default: universal]

      --strict
          treat findings / warnings as errors (exit 1)

      --category <CATEGORY>
          category, e.g. lightbar
          
          [default: ""]

      --tags <TAGS>
          comma list
          
          [default: ""]

      --fits <FITS>
          base the part fits (vehicle-specific parts)

      --attach-bone <ATTACH_BONE>
          bone that says where the part sits on a car (roof = on the roof surface)

      --offset <OFFSET>
          x,y,z metres

      --rot <ROT>
          x,y,z degrees

      --description <DESCRIPTION>
          what the asset is
          
          [default: ""]

      --author <AUTHOR>
          author to credit
          
          [default: ""]

      --credit <CREDIT>
          credit line, verbatim
          
          [default: ""]

      --url <URL>
          where the original can be found
          
          [default: ""]

      --license <LICENSE>
          free | permission-required | no-reupload | no-fivem | donation (repeatable or comma list)

      --terms-text <TERMS_TEXT>
          free-text licence / permission terms
          
          [default: ""]

      --donation <DONATION>
          the author's donation address
          
          [default: ""]

      --permission-date <PERMISSION_DATE>
          date permission was obtained (YYYY-MM-DD)
          
          [default: ""]

      --permission-note <PERMISSION_NOTE>
          what was agreed with the author
          
          [default: ""]

      --replace <REPLACE>
          re-save over this asset id (version + 1)

      --with-addon-data
          also store what the project's add-ons (ULC, ELS, DLS ...) have set up for this part

      --addons-dir <ADDONS_DIR>
          add-ons folder (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

  -h, --help
          Print help
```

#### `upfit-cli library addon-data`

```text
Print the add-on data a part carries

Usage: upfit-cli library addon-data [OPTIONS] <ASSET>

Arguments:
  <ASSET>
          asset name or id (see `library list`)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli library new-project`

```text
New project from a base model (the base is copied, never modified)

Usage: upfit-cli library new-project [OPTIONS] <BASE> <OUT>

Arguments:
  <BASE>
          base model: name or id (see `library list`)

  <OUT>
          folder of the new project (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli library insert`

```text
Insert an asset into a project (one undo step) and save

Usage: upfit-cli library insert [OPTIONS] <PROJECT> <ASSET>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

  <ASSET>
          asset name or id (see `library list`)

Options:
      --attach-bone <ATTACH_BONE>
          put the part under this bone, so that it moves with it (default: top level, fixed to the body, in the place the asset stores)

      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --offset <OFFSET>
          x,y,z metres

      --quiet
          no human progress / summary lines

      --rot <ROT>
          x,y,z degrees

      --strict
          treat findings / warnings as errors (exit 1)

      --merge-materials
          reuse identical materials (default)

      --keep-materials
          keep the part's materials separate

      --no-shift-sirens
          keep the part's siren numbers (no auto-shift)

      --allow-over-limit
          insert even if sirens exceed the project's limit

      --no-addon-data
          do not merge the add-on data the part carries

      --leave-out <LEAVE_OUT>
          add-ons whose data stays out (comma list or repeated)

      --addons-dir <ADDONS_DIR>
          add-ons folder (default: UPFIT_ADDONS_DIR, else %LOCALAPPDATA%/upfit/addons)

  -h, --help
          Print help
```

#### `upfit-cli library credits`

```text
Credits of a project (CREDITS.txt / README.md / forum block)

Usage: upfit-cli library credits [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --format <FORMAT>
          text format to print
          
          [default: txt]
          [possible values: txt, md, bbcode, plain, json]

      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --name <NAME>
          car name in the heading (default: the project's)
          
          [default: ""]

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

      --title <TITLE>
          title in the heading (default: the project's)
          
          [default: ""]

      --version <VERSION>
          version in the heading
          
          [default: 0.1.0]

  -h, --help
          Print help
```

#### `upfit-cli library updates`

```text
Assets used by a project that have a newer version in the library

Usage: upfit-cli library updates [OPTIONS] <PROJECT>

Arguments:
  <PROJECT>
          Upfit project folder (.upfit)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli library thumb`

```text
Set an asset's thumb.png

Usage: upfit-cli library thumb [OPTIONS] <ASSET> <PNG>

Arguments:
  <ASSET>
          asset name or id (see `library list`)

  <PNG>
          the picture (.png)

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli library export-zip`

```text
Export one asset as a .zip

Usage: upfit-cli library export-zip [OPTIONS] <ASSET> <OUT>

Arguments:
  <ASSET>
          asset name or id (see `library list`)

  <OUT>
          the .zip to write

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

#### `upfit-cli library import-zip`

```text
Import an asset .zip

Usage: upfit-cli library import-zip [OPTIONS] <ZIP>

Arguments:
  <ZIP>
          the .zip to read

Options:
      --json
          machine-readable output: one JSON document on stdout

      --lib <LIB>
          library folder (default: the one in library_settings.json)

      --replace
          replace an asset with the same id (the old one moves to parked/)

      --quiet
          no human progress / summary lines

      --strict
          treat findings / warnings as errors (exit 1)

  -h, --help
          Print help
```

