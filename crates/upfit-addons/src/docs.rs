//! Host API v1 + v2 reference generated from the code (embedded in `docs/addons.md` between
//! `<!-- BEGIN generated host-api -->` / `<!-- END generated host-api -->`; test
//! `addons_docs_in_sync` fails when it is stale, `UPFIT_BLESS=1` rewrites it).

use serde_json::Value;
use upfit_sdk::*;

/// Description of every `ctx` path. A path without one makes the docs test fail.
const CTX_DOCS: &[(&str, &str)] = &[
    ("api", "Host API major the add-on targets (1 or 2)."),
    ("api_minor", "Host API minor of that major (v1: 1 = v1.1; v2: 0); 0 / absent on a 1.0 host."),
    ("project_name", "Project (scene) name."),
    ("model_name", "Spawn name: vehicles.meta modelName, else the project name; lower case."),
    ("model_name_original", "v2: the same name in its own letter case (vehicles.meta, else the project name)."),
    ("livery_count", "v2: liveries carvariations.meta lists for the model (0 = none or no carvariations.meta)."),
    ("seats", "v2: seats of the car with the driver, counted by its `seat_dside_f`, `seat_pside_r1` ... bones; absent when the model has none."),
    ("pack", "v2: the car is exported into a pack of several cars; absent otherwise."),
    ("pack.name", "v2: resource folder of the pack."),
    ("pack.cars", "v2: package names of its cars, in order."),
    ("vehicle_class", "vehicles.meta vehicleClass (`VC_EMERGENCY`), empty when unknown."),
    ("nodes[]", "Every scene node in scene order."),
    ("nodes[].name", "Node / bone name."),
    ("nodes[].parent", "Parent node name; absent for roots."),
    ("nodes[].position", "World position `{x, y, z}` as a 3-number list (metres)."),
    ("nodes[].kind", "`bone`, `mesh`, `group`, `layer` or `compound`."),
    ("extras[]", "`extra_N` bones present (`extra_ten` = 10), sorted by number."),
    ("extras[].number", "Extra number."),
    ("extras[].bone", "Bone name as written in the model."),
    ("extras[].position", "World position of the extra bone."),
    ("extras[].children", "Names of every node below the extra."),
    ("extras[].has_light", "A descendant uses an emissive / light shader or is a siren bone."),
    ("extras[].sirens", "v1.1: `sirenN` numbers below the extra."),
    ("extras[].light_center", "v1.1: centre of the bounding box of the light meshes below the extra (world); absent when none."),
    ("sirens[]", "Union of `sirenN` bones and siren-setting entries, sorted by number."),
    ("sirens[].number", "Siren number (1-based)."),
    ("sirens[].color", "`#RRGGBB` from the siren setting; absent without an entry."),
    ("sirens[].position", "Bone world position; absent without a bone."),
    ("sirens[].has_bone", "A `sirenN` bone exists."),
    ("sirens[].in_setting", "The lighting editor's siren setting has this entry."),
    ("siren_setting", "Summary of `upfit.carcols.sirens`; absent when the project has none."),
    ("siren_setting.id", "carcols siren setting id."),
    ("siren_setting.name", "Setting name."),
    ("siren_setting.count", "Number of siren entries."),
    ("siren_setting.bpm", "Sequencer BPM."),
    ("siren_setting.limit", "Project siren limit (20, or 32 with the limit adjuster)."),
    ("siren_setting_full", "v1.1: the COMPLETE siren setting of the lighting editor (snake_case carcols fields: `id, name, time_multiplier, light_falloff_max, light_falloff_exponent, light_inner_cone_angle, light_outer_cone_angle, light_offset, texture_name, sequencer_bpm, left_head_light .. right_tail_light (sequencers), *_multiples, use_real_lights, sirens[] {rotation{delta,start,speed,sequencer,multiples,direction,sync_to_bpm}, flashiness{...}, corona{intensity,size,pull,face_camera}, color (ARGB integer), intensity, light_group, rotate, scale, scale_factor, flash, light, spot_light, cast_shadows}`); pass it (or a modified copy) to `upfit.siren_block`. Absent when the project has none."),
    ("materials[]", "Scene materials in order."),
    ("materials[].name", "Material name."),
    ("materials[].shader", "GTA shader name (empty for plain materials)."),
    ("materials[].uses", "Sub-meshes using it."),
    ("package", "Package metadata."),
    ("package.title", "`upfit.meta.title` (empty when unset)."),
    ("package.author", "`upfit.meta.author` (empty when unset)."),
    ("package.meta_files", "Metadata files the project carries (`vehicles.meta`, ...)."),
    ("package.name", "v2: final package name (`package --name X`). Only while a package or pack is built; `model_name` and `identity` follow it then."),
    ("package.siren_id", "carvariations.meta sirenSettings id when set."),
    ("identity", "v2 only: the names and ids the package will carry (project meta files, else the exporter's police template). Also `upfit.scene.identity()`. Texts are empty when unset."),
    ("identity.model_name", "v2: spawn name as written in vehicles.meta."),
    ("identity.txd_name", "v2: vehicles.meta txdName."),
    ("identity.handling_id", "v2: vehicles.meta handlingId."),
    ("identity.game_name", "v2: vehicles.meta gameName, the key of the display name and what `GetDisplayNameFromVehicleModel` returns to scripts."),
    ("identity.make_name", "v2: vehicles.meta vehicleMakeName, the key of the make's display name."),
    ("identity.display_name", "v2: the text the project set as the car's name in game (`Cruiser`); the FiveM package registers it for `game_name`. Empty = not set."),
    ("identity.display_make", "v2: the text the project set as the make (`Vapid`). Empty = not set."),
    ("identity.audio_name_hash", "v2: vehicles.meta audioNameHash."),
    ("identity.vehicle_type", "v2: vehicles.meta type (`VEHICLE_TYPE_CAR`)."),
    ("identity.vehicle_class", "v2: vehicles.meta vehicleClass (`VC_EMERGENCY`)."),
    ("identity.siren_id", "v2: siren setting id the package will use (carvariations sirenSettings / carcols)."),
    ("identity.from_template", "v2: the project has no vehicles.meta yet; the texts are the template's."),
    ("identity.game_name_problems[]", "v2: what is wrong with `game_name`; empty = nothing found. Community-reported limits, not proven in the game."),
    ("identity.game_name_problems[].code", "v2: `empty`, `too_long` (over 11), `characters` (not A-Z 0-9) or `no_letter`."),
    ("identity.game_name_problems[].message", "v2: the same in plain words."),
];

/// `upfit.*` functions / values available to scripts.
const LUA_DOCS: &[(&str, &str)] = &[
    ("addon_id", "This add-on's id."),
    ("api", "Host API major the add-on targets (1 or 2)."),
    ("api_minor", "Host API minor of that major."),
    ("bits", "`upfit.bits(n)` -> the 32-character binary string of sequencer `n` (step 1 first)."),
    ("from_bits", "`upfit.from_bits(s)` -> sequencer integer of a binary string (shorter strings are left-aligned), nil when invalid."),
    ("siren_block", "`upfit.siren_block(setting [, {tag=, drop_id_name=, siren_comments=}])` -> XML node table of the carcols `<Item>` for a siren-setting table, written by the same code as the project's carcols.meta; `tag` renames the root (`Stage1`), `drop_id_name` removes `<id>`/`<name>` (DLS), `siren_comments` adds `<!-- Siren N -->` to each item."),
    ("siren_from_block", "`upfit.siren_from_block(node)` -> `setting, missing`: a carcols / DLS-stage siren block node read back into a siren-setting table; absent setting-level elements take the editor defaults and are listed in `missing`."),
    ("vanilla_siren", "`upfit.vanilla_siren(id)` -> full vanilla siren setting table (nil when unknown)."),
    ("vanilla_sirens", "`upfit.vanilla_sirens()` -> list of `{id, name, users, count}` of the vanilla carcols siren settings."),
    ("xml_parse", "`upfit.xml_parse(text [, {comments = true}])` -> root node `{name, attrs, attr_order, kids, text}` (element order and attribute order kept, values decoded, text trimmed; with `comments` comment kids `{comment = text}`). Errors on malformed XML; at most 4 MiB, 200000 tags and 64 levels."),
    ("xml_write", "`upfit.xml_write(node [, {indent = \"\\t\", newline = \"\\r\\n\", declaration = <xml decl> or false, comment = text, final_newline = true}])` -> text. Policy: one element per line, `indent` per level, empty elements `<a x=\"1\" />` (or `<a></a>` with `pair = true`), text-only elements on one line, attributes in `attr_order` then sorted (or list order for `{{name, value}}` lists), escaping of `& < > \"`; mixed content refused."),
    ("eval_data", "`upfit.eval_data(text)` -> list of the chunk's return values; runs `text` in an EMPTY environment (no functions, no globals) under the same limits, at most 4 MiB. For reading existing config files (e.g. a ulc.lua)."),
    ("log", "`upfit.log(...)`: info line in the add-on log (max 1000 lines; 200 per call, 4 KiB per line)."),
    ("merge_form", "`upfit.merge_form(form, mine, theirs [, {skip = {field ids}}])` -> `{data, filled, conflicts}`: fills one form's data with a library part's. A field at its default takes the part's value, `extras` fields get the part's numbers added, everything else the user set stays and is listed under `conflicts`. Test for it (`if upfit.merge_form then`) when the script must run on an older Upfit."),
    ("quote", "`upfit.quote(s)` -> a Lua double-quoted string literal of `s` (escapes \\\\, \", control characters)."),
    ("warn", "`upfit.warn(...)`: warning line in the add-on log."),
];

/// Script entry points (all optional; called only with the matching capability).
const ENTRY_DOCS: &[(&str, &str, &str)] = &[
    ("forms / actions / importers", "(table fields)", "Static declarations, read once at load (see the form schema)."),
    ("validate(ctx, data)", "validate", "-> list of findings `{severity = \"error\" / \"warning\" / \"info\", code, message, form?, field?, item?}` (item = 0-based list row)."),
    ("export(ctx, data, layout)", "export", "`layout` = `\"lml\"` or `\"fivem\"` -> list of `{path, contents, fxmanifest? = {lines}}`; paths relative to the layout root, no `..`, core files refused. v1.1: LML files under `gamefiles/` are copied into the GTA V folder by LML on install (the host adds install.xml `<ResourceFolders><GameFolder>gamefiles</GameFolder>`)."),
    ("export_fleet(fleet, cars, layout)", "export", "Optional: one set of single-player files for all cars of a batch export. `fleet` = `{cars = {names}}`, `cars` = list of `{name, ctx, data}` (only cars with data of this add-on), `layout` = `\"lml\"` -> `{car = name, files = {{path, contents}}, findings? = findings}`: the files go into the package of `car`, and the other cars get no single-player files from this add-on. nil = every car keeps the files of `export`. Not called for one car. A script error or a wrong `car` is a warning, and every car keeps its own files."),
    ("export_pack(pack, cars, layout)", "export", "Optional: one set of files for a resource that holds several cars. `pack` = `{name, cars}`, `cars` = list of `{name, ctx, data}` (only cars with data of this add-on), `layout` = `\"fivem\"` -> `{files = {{path, contents, fxmanifest?}}, findings? = findings}`; an `error` finding marks the pack as not ok. Without the hook the files of every car's `export` go into the pack side by side, and two cars writing the same path are reported. The cars' own packages always use `export`."),
    ("part_data(ctx, data, part)", "forms", "Optional: a part of the car is saved to the library. `part` = `{name, sirens, extras, nodes}` (what is in it) -> the piece of `data` that belongs to it, `{form_id = {only those fields}}`, or nil. The host removes references to other sirens, extras and nodes from fields of those types; name what other fields refer to in `uses = {sirens = {}, extras = {}}`. Without the hook nothing is stored."),
    ("merge_part(ctx, data, part)", "forms", "Optional: a part with data of this add-on is being inserted; `ctx` and `data` are the project before it. `part` = `{name, data, sirens = {{from, to}}, extras = {{from, to?}}, nodes = {{from, to}}}`; fields of the types `siren`, `extra`, `extras`, `node` in `part.data` already have the project's numbers and names (none when there was no free number) -> `{data?, filled, skipped, conflicts}`, each a list of `{field?, message}`. Same undo step as the insert. Never replace what the user set: list it under `conflicts`."),
    ("preview_states(ctx, data)", "preview", "-> list of `{id, label, extras_on, extras_off, sirens_lit, sirens_steady, help?, pattern?}`; v1.1 `pattern = {bpm, time_multiplier?, siren_setting? (full setting table), sirens? = {{id, sequencer, multiples?, color?}}, extras? = {{id, sequencer}}, note?}` is played on the model (sequencer = 32-bit carcols pattern, step 1 = highest bit)."),
    ("import(importer_id, text, ctx)", "import", "-> new data table `{form_id = {...}}` (defaults filled by the host; the host stores it as one undo step)."),
    ("action(id, ctx, data)", "actions", "-> `{data? = new data, messages? = findings}`."),
    ("check_import(file)", "permission", "May this `.yft` be opened for editing? Asked before any geometry is built. `file` = `{resource_type, size, content_size, read(offset, count), content(offset, count)}`: the two functions return bytes of the file / of its decompressed content as a string and work during the call only. -> nil (no opinion), or `{verdict = \"allowed\"}`, `{verdict = \"restricted_by_author\", message = text, author? = text}`, `{verdict = \"unknown\", reason = text}`, `{verdict = \"no_opinion\"}`. Restricted and unknown refuse the import; allowed never overrides a refusal of another check. A script error counts as unknown."),
];

fn sample_ctx() -> VehicleContext {
    VehicleContext {
        api: 1,
        model_name_original: Some("x".into()),
        livery_count: Some(1),
        seats: Some(4),
        pack: Some(PackInfo { name: "x".into(), cars: vec!["x".into()] }),
        nodes: vec![NodeInfo { parent: Some("p".into()), ..Default::default() }],
        extras: vec![ExtraInfo { children: vec!["x".into()], sirens: vec![1], light_center: Some([0.0; 3]), ..Default::default() }],
        siren_setting_full: Some(serde_json::json!({})),
        sirens: vec![SirenInfo { color: Some("#FF0000".into()), position: Some([0.0; 3]), ..Default::default() }],
        siren_setting: Some(SirenSummary { bpm: Some(1), ..Default::default() }),
        materials: vec![MaterialInfo::default()],
        package: PackageInfo { meta_files: vec!["x".into()], siren_id: Some(1), name: Some("x".into()), ..Default::default() },
        identity: Some(VehicleIdentity { game_name_problems: vec![NameProblem::default()], ..Default::default() }),
        ..Default::default()
    }
}

fn ty(v: &Value) -> &'static str {
    match v {
        Value::Null => "nil",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_f64() => "number",
        Value::Number(_) => "integer",
        Value::String(_) => "string",
        Value::Array(a) if a.first().is_some_and(|x| x.is_number()) => "list of numbers",
        Value::Array(a) if a.first().is_some_and(|x| x.is_string()) => "list of strings",
        Value::Array(_) => "list",
        Value::Object(_) => "table",
    }
}

fn walk(prefix: &str, v: &Value, out: &mut Vec<(String, &'static str)>) {
    if let Value::Object(m) = v {
        for (k, x) in m {
            let p = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
            match x {
                Value::Array(a) if a.first().is_some_and(|e| e.is_object()) => {
                    let p = format!("{p}[]");
                    out.push((p.clone(), "list of tables"));
                    walk(&p, &a[0], out);
                }
                Value::Object(_) => {
                    out.push((p.clone(), "table"));
                    walk(&p, x, out);
                }
                _ => out.push((p, ty(x))),
            }
        }
    }
}

/// `ctx` paths with types (from the serde shape of [`VehicleContext`]).
pub fn ctx_paths() -> Vec<(String, &'static str)> {
    let mut out = vec![];
    walk("", &serde_json::to_value(sample_ctx()).unwrap(), &mut out);
    for p in &mut out {
        if p.0 == "sirens[].position" || p.0 == "nodes[].position" || p.0 == "extras[].position" || p.0 == "extras[].light_center" {
            p.1 = "list of 3 numbers";
        }
    }
    out
}

/// Paths of the code without a description (the docs test asserts this is empty).
pub fn undocumented() -> Vec<String> {
    let mut v: Vec<String> = ctx_paths().into_iter().map(|p| p.0).filter(|p| !CTX_DOCS.iter().any(|d| d.0 == p)).collect();
    v.extend(lua_names().into_iter().filter(|n| !LUA_DOCS.iter().any(|d| d.0 == n)).map(|n| format!("upfit.{n}")));
    v
}

/// Names in the scripts' `upfit` table (read from a live sandbox).
pub fn lua_names() -> Vec<String> {
    let mut f = std::collections::BTreeMap::new();
    f.insert("addon.toml".to_string(), "id = \"docs\"\nname = \"d\"\nversion = \"1.0.0\"\nupfit_api = \"1\"\n".to_string());
    f.insert("main.lua".to_string(), "return {}".to_string());
    let a = crate::LoadedAddon::from_files(f, Default::default()).expect("docs sandbox");
    let v = a.eval("local t = {} for k in pairs(upfit) do t[#t + 1] = k end table.sort(t) return t").unwrap();
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// The generated markdown block.
pub fn host_api_markdown() -> String {
    let mut s = String::from("### `ctx` (host API v1.1, read-only)\n\n| path | type | meaning |\n|---|---|---|\n");
    for (p, t) in ctx_paths() {
        let d = CTX_DOCS.iter().find(|d| d.0 == p).map(|d| d.1).unwrap_or("(undocumented)");
        s.push_str(&format!("| `{p}` | {t} | {d} |\n"));
    }
    s.push_str("\n### `upfit` table (scripts)\n\n| name | meaning |\n|---|---|\n");
    for n in lua_names() {
        let d = LUA_DOCS.iter().find(|d| d.0 == n).map(|d| d.1).unwrap_or("(undocumented)");
        s.push_str(&format!("| `upfit.{n}` | {d} |\n"));
    }
    s.push_str("\n### Script entry points\n\n| function | capability | contract |\n|---|---|---|\n");
    for (f, c, d) in ENTRY_DOCS {
        s.push_str(&format!("| `{f}` | `{c}` | {d} |\n"));
    }
    s.push_str(&format!("\n### Limits (defaults, per host call)\n\n| limit | default |\n|---|---|\n| instructions | {} |\n| wall-clock time | {} ms |\n| Lua heap (whole add-on) | {} MiB |\n| memory Upfit keeps for the script during a call | {} MiB |\n| tables inside tables handed to Upfit | {} levels |\n", crate::Limits::default().instructions, crate::Limits::default().time.as_millis(), crate::Limits::default().memory >> 20, crate::runtime::HOST_MEMORY >> 20, crate::convert::MAX_DEPTH));
    s.push_str("\n### Field types (form schema)\n\n`text`, `bool`, `int`, `float`, `enum`, `extra`, `extras`, `siren`, `color`, `list` (v1.1: `fixed = true`), `node` (v1.1, `filter`), `readonly` (`value = \"identity.game_name\"`, a path in `ctx`; shown, never stored) (see the table above).\n\n### Capabilities\n\n");
    s.push_str("| capability | `upfit_api` | what the user is told |\n|---|---|---|\n");
    for c in Capability::ALL {
        s.push_str(&format!("| `{}` | {} | {} |\n", c.name(), c.since(), c.describe()));
    }
    v2(&mut s);
    s
}

const ENTRY2_DOCS: &[(&str, &str, &str)] = &[
    ("commands", "commands", "List of `{id, title, help?, places? = {\"tools\", \"node\", \"modify\"}, filter?, keywords?, args? = form fields, confirm?}`. No `places` = Tools menu, under *Add-on tools*."),
    ("command(id, args, node)", "commands", "Run a command. `args` = its arguments, checked and with defaults; `node` = the node it was chosen on, else nil. May edit."),
    ("panels", "panel", "List of `{id, title, kind = \"dock\" or \"dialog\", help?}`."),
    ("panel(panel_id, state)", "panel", "-> `{title?, widgets = {...}}`. `state` = widget id -> current value. Asked again after every event and document change; may only read."),
    ("event(panel_id, event, state)", "panel", "Something happened (events below). May edit."),
    ("viewport(panel_id, state)", "viewport", "-> `{pick?, overlays?, display?}` or nil; holds while the panel is open. May only read."),
    ("checks", "findings", "List of `{id, title, category, severity = \"warning\", enabled = true, explanation, hint?, fix = false, replaces? = {ids}}`; listed as `<add-on id>/<id>`."),
    ("findings()", "findings", "-> list of `{check, message, severity?, nodes?, materials?, fix? = {label, action, args?}}`. Runs after document changes with 500 ms at most; may only read."),
    ("fix(action, args)", "findings", "The user pressed Fix. May edit."),
];

/// Widget type, its fields, the value of its `changed` event. A test compares the names with
/// [`upfit_sdk::Widget`].
pub const WIDGET_DOCS: &[(&str, &str, &str)] = &[
    ("label", "`text, style = \"normal\" / \"title\" / \"strong\" / \"dim\"`", ""),
    ("button", "`id, text, primary, help, enabled`", "(`clicked`)"),
    ("text", "`id, label, value, placeholder, multiline, help, enabled`", "text"),
    ("number", "`id, label, value, min, max, step, integer, unit, help, enabled`", "number"),
    ("slider", "`id, label, value, min, max, step, unit, help, enabled`", "number"),
    ("checkbox", "`id, label, value, help, enabled`", "true / false"),
    ("dropdown", "`id, label, value, options = {{value, label}}, help, enabled`", "the option's `value`"),
    ("list", "`id, label, items = {{id, label, detail?, node?, severity?}}, value, multi, empty, enabled`", "list of selected row ids (text)"),
    ("node_picker", "`id, label, value, filter, help, enabled`", "node id or nil"),
    ("color", "`id, label, value, help, enabled`", "`#RRGGBB`"),
    ("group", "`title, collapsed, children`", ""),
    ("row", "`children` (side by side)", ""),
    ("separator", "", ""),
    ("progress", "`value` (0 to 1), `text`", ""),
    ("notice", "`text, severity = \"info\" / \"warning\" / \"error\"`", ""),
];

/// Overlay types ([`upfit_sdk::Overlay`]).
pub const OVERLAY_DOCS: &[(&str, &str)] = &[("line", "`from, to, color`"), ("ring", "`at, radius?, color` (no radius = fixed size on screen)"), ("label", "`at, text, color`"), ("marker", "`at, color`")];

fn v2(s: &mut String) {
    use upfit_sdk::limits as l;
    s.push_str("\n### Host API v2 (`upfit_api = 2`)\n\nEverything above stays the same for v2 add-ons (`upfit.api` and `ctx.api` are 2). The rest of this block needs v2. Calls are added over time without a new number: a script that must also run on an older Upfit tests for them (`if upfit.scene.add_collision then`).\n");
    s.push_str("\n#### v2 entry points\n\n| name | capability | contract |\n|---|---|---|\n");
    for (f, c, d) in ENTRY2_DOCS {
        s.push_str(&format!("| `{f}` | `{c}` | {d} |\n"));
    }
    let table = |s: &mut String, title: &str, rows: &[(&str, &str)]| {
        s.push_str(&format!("\n#### {title}\n\n| name | meaning |\n|---|---|\n"));
        for (n, d) in rows {
            s.push_str(&format!("| `{n}` | {} |\n", d.replace('|', "\\|")));
        }
    };
    table(s, "`upfit.scene`: read (`scene.read`)", crate::scene_api::READ);
    table(s, "`upfit.scene`: edit (`scene.edit`)", crate::scene_api::EDIT);
    table(s, "`upfit.library` (`library`)", crate::scene_api::LIBRARY);
    table(s, "`upfit.ui`", crate::host2::UI);
    s.push_str("\n#### Widgets\n\nWithout `value` an input shows what the user entered last.\n\n| type | fields | `changed` value |\n|---|---|---|\n");
    for (n, f, v) in WIDGET_DOCS {
        s.push_str(&format!("| `{n}` | {f} | {v} |\n"));
    }
    s.push_str("\n#### Events\n\n`{kind = \"opened\"}`, `{kind = \"closed\"}`, `{kind = \"clicked\", id}`, `{kind = \"changed\", id, value}`, `{kind = \"picked\", id, node?, point?}`, `{kind = \"pick_cancelled\", id}`.\n");
    s.push_str("\n#### Viewport\n\n- `pick = {id, kind = \"node\" or \"point\", prompt, filter?}`: the answer is a `picked` or `pick_cancelled` event with that `id`.\n- `display = {{node, subtree = false, tint = \"#RRGGBB\"?, hide = false, ghost = false}}`.\n- `overlays`: a place (`at`, `from`, `to`) is exactly one of `{node = id}`, `{bone = name}`, `{point = {x, y, z}}`.\n\n| overlay | fields |\n|---|---|\n");
    for (n, f) in OVERLAY_DOCS {
        s.push_str(&format!("| `{n}` | {f} |\n"));
    }
    s.push_str(&format!("\n#### Node filter\n\n`{{kinds = {{...}}, name = \"siren*\", has_mesh = true}}`, all optional. Kinds: {}.\n", upfit_sdk::ui::NODE_KINDS.map(|k| format!("`{k}`")).join(", ")));
    s.push_str(&format!("\n#### Check categories\n\n{}\n", upfit_sdk::check::CATEGORIES.map(|k| format!("`{k}`")).join(", ")));
    s.push_str(&format!(
        "\n#### v2 limits\n\n| limit | value |\n|---|---|\n| items per page | {} ({} by default) |\n| changes per action | {} |\n| vertices one action may add by copying | {} |\n| property value | {} KiB |\n| widgets per panel / nesting | {} / {} |\n| list rows and dropdown options per panel | {} |\n| overlays / display overrides | {} / {} |\n| findings per run | {} |\n| commands / panels / checks | {} / {} / {} |\n",
        l::PAGE_MAX, l::PAGE_DEFAULT, l::EDITS, l::NEW_VERTICES, l::PROP_VALUE >> 10, l::WIDGETS, l::WIDGET_DEPTH, l::LIST_ROWS, l::OVERLAYS, l::DISPLAY, l::FINDINGS, l::COMMANDS, l::PANELS, l::CHECKS
    ));
}
