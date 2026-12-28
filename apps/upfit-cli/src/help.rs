//! Descriptions of arguments that say nothing themselves, in one table. A doc comment on the
//! argument wins; the test keeps every visible argument described.

use clap::Command;

/// (command path, argument, text). `*` = every command; an exact path wins. A path ending in ` *`
/// covers the commands below it.
const TEXT: &[(&str, &str, &str)] = &[
    ("*", "project", "Upfit project folder (.upfit)"),
    ("*", "input", "project folder (.upfit), .z3d or another model Upfit opens"),
    ("*", "dry_run", "show what would change, write nothing"),
    ("*", "node", "node name or #index"),
    ("*", "material", "material name or index"),
    ("*", "vehicle", "vehicle model name (default: from the project's vehicles.meta)"),
    ("*", "kit", "kit index (see `kit list`)"),
    ("z3d *", "file", "the .z3d file"),
    ("z3d dump", "out", "JSON file to write (- = print it)"),
    ("z3d textures", "outdir", "folder for the .dds files"),
    ("z3d bench", "runs", "how often to repeat the measurement"),
    ("export-glb", "file", "the .z3d file"),
    ("export-glb", "out", "the .glb to write"),
    ("export obj", "up", "axis that points up in the written file: +x -x +y -y +z -z"),
    ("export obj", "forward", "axis that points to the car's nose in the written file"),
    ("export obj", "flip_v", "flip V on every UV channel"),
    ("export-vehicle", "file", "project folder (.upfit), .z3d or another model Upfit opens"),
    ("export-vehicle", "outdir", "output folder"),
    ("export-vehicle", "name", "model name"),
    ("validate", "files", ".yft / .ytd files, or folders with them"),
    ("install", "package", "LML package folder (lml/<name> from `package`)"),
    ("preset *", "preset", "preset name or id (see `preset list`)"),
    ("preset list", "kind", "material | lighting | extras | rig | meta"),
    ("preset list", "search", "words to look for"),
    ("preset save", "name", "name of the preset"),
    ("preset save", "description", "what the preset is for"),
    ("preset save", "tags", "tags, comma list"),
    ("preset save", "no_lights", "lighting: leave out the light setting"),
    ("preset save", "no_grid", "lighting: leave out the grid layout"),
    ("preset export-zip", "out", "the .zip to write"),
    ("preset import-zip", "zip", "the .zip to read"),
    ("preset import-zip", "replace", "replace a preset with the same id"),
    ("*", "author", "author to credit"),
    ("*", "url", "where the original can be found"),
    ("*", "donation", "the author's donation address"),
    ("*", "permission_note", "what was agreed with the author"),
    ("meta set", "value", "new value, written as in the file"),
    ("meta init", "name", "model name of the car, e.g. mycar"),
    ("meta init", "siren_id", "siren setting id for the car"),
    ("lighting import-carcols", "carcols", "the carcols.meta to read"),
    ("lighting import-carcols", "allow_over_limit", "import even above the project's siren limit"),
    ("lighting apply-preset", "preset", "preset name or id (see `preset list`)"),
    ("lighting apply-preset", "lib", "library folder (default: the one in library_settings.json)"),
    ("project undo-to", "depth", "undo depth to go to (`project info` prints the current one)"),
    ("addon *", "id", "add-on id (see `addon list`)"),
    ("addon install", "path", "add-on folder or .zip"),
    ("addon disable", "project", "project folder: set the project's override instead of the user setting"),
    ("addon run-export", "layout", "package layout to write"),
    ("addon new", "id", "id of the new add-on: a-z 0-9 _ -"),
    ("addon new", "name", "name people see (default: the id)"),
    ("mesh recalc-normals", "angle", "faces that meet at more than this many degrees keep a hard edge"),
    ("mesh attach", "other", "node whose mesh is joined into --node (name or #index)"),
    ("mesh axis reset-world", "orientation_only", "keep the origin, reset only the directions"),
    ("mesh axis to-dummy", "discard_mesh", "remove the mesh instead of keeping it as a child"),
    ("mesh primitive", "name", "name of the new node"),
    ("mesh polygon", "flip", "turn the new faces around"),
    ("mesh polygon", "world", "new points are world coordinates"),
    ("mesh connect", "a", "first vertex (logical number)"),
    ("mesh connect", "b", "second vertex (logical number)"),
    ("mesh align", "value", "coordinate for --axis (metres)"),
    ("uv copy-channel", "from", "UV channel to copy"),
    ("uv copy-channel", "to", "UV channel to write"),
    ("uv remove-channel", "channel", "UV channel to remove"),
    ("uv project", "scale", "UV units per metre, with --no-fit"),
    ("uv seams", "from_islands", "mark the borders of the current UV islands"),
    ("uv seams", "hard_edges", "mark hard (normal-split) edges"),
    ("uv seams", "clear", "remove every marked seam"),
    ("uv export-layout", "no_fill", "draw only the edges"),
    ("kit set", "entry", "mod of the kit to change (default: the kit itself)"),
    ("kit free-id", "scan", "folder to scan for ids already in use"),
    ("import info", "file", "model file (.yft, .obj, .gltf, .glb, .fbx)"),
    ("import obj", "file", "the .obj file"),
    ("import gltf", "file", "the .gltf or .glb file"),
    ("import fbx", "file", "the .fbx file"),
    ("refimage *", "id", "number of the reference image (see `refimage list`)"),
    ("refimage *", "name", "name of the reference image"),
    ("refimage add", "locked", "lock its placement"),
    ("bake ao", "resolution", "width and height of the picture, pixels"),
    ("bake ao", "samples", "rays per point: more is smoother and slower"),
    ("bake ao", "seed", "start value of the random rays (the same number gives the same picture)"),
    ("library *", "asset", "asset name or id (see `library list`)"),
    ("library *", "source", "the car: .z3d or Upfit project folder"),
    ("library *", "description", "what the asset is"),
    ("library *", "tags", "tags, comma list"),
    ("library *", "category", "category, e.g. lightbar"),
    ("library *", "attach_bone", "bone the part is attached to"),
    ("library add-part", "attach_bone", "bone that says where the part sits on a car (roof = on the roof surface)"),
    ("library insert", "attach_bone", "put the part under this bone, so that it moves with it (default: top level, fixed to the body, in the place the asset stores)"),
    ("library *", "offset", "x,y,z metres"),
    ("library *", "rot", "x,y,z degrees"),
    ("library init", "dir", "folder for the new library"),
    ("library init", "name", "name of the library"),
    ("library list", "tag", "only assets with this tag; repeatable"),
    ("library list", "search", "words to look for"),
    ("library list", "fits", "only parts that fit this base"),
    ("library list", "author", "only assets by this author"),
    ("library add-base", "name", "name of the asset"),
    ("library add-part", "name", "name of the asset"),
    ("library add-part", "replace", "re-save over this asset id (version + 1)"),
    ("library new-project", "base", "base model: name or id (see `library list`)"),
    ("library new-project", "out", "folder of the new project (.upfit)"),
    ("library credits", "format", "text format to print"),
    ("library credits", "name", "car name in the heading (default: the project's)"),
    ("library credits", "title", "title in the heading (default: the project's)"),
    ("library credits", "version", "version in the heading"),
    ("library thumb", "png", "the picture (.png)"),
    ("library export-zip", "out", "the .zip to write"),
    ("library import-zip", "zip", "the .zip to read"),
];

fn text(path: &str, id: &str) -> Option<&'static str> {
    let rank = |p: &str| match p.strip_suffix('*') {
        None if p == path => 3,
        Some("") => 1,
        Some(below) if path.starts_with(below) => 2,
        _ => 0,
    };
    TEXT.iter().filter(|t| t.1 == id).map(|t| (rank(t.0), t.2)).filter(|t| t.0 > 0).max_by_key(|t| t.0).map(|t| t.1)
}

/// `cmd` with the missing descriptions filled in, subcommands included.
pub fn describe(cmd: Command) -> Command {
    walk(cmd, "")
}

fn walk(cmd: Command, path: &str) -> Command {
    let cmd = cmd.mut_args(|a| {
        let bare = a.get_help().is_none() && a.get_long_help().is_none();
        match text(path, a.get_id().as_str()).filter(|_| bare) {
            Some(t) => a.help(t),
            None => a,
        }
    });
    let names: Vec<String> = cmd.get_subcommands().map(|s| s.get_name().to_string()).collect();
    names.into_iter().fold(cmd, |c, n| {
        let below = if path.is_empty() { n.clone() } else { format!("{path} {n}") };
        c.mut_subcommand(n, |s| walk(s, &below))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn undescribed(c: &Command, path: &str, out: &mut Vec<String>) {
        for a in c.get_arguments().filter(|a| !a.is_hide_set() && a.get_help().is_none() && a.get_long_help().is_none()) {
            out.push(format!("{path} {}", a.get_id()));
        }
        for s in c.get_subcommands().filter(|s| !s.is_hide_set()) {
            undescribed(s, format!("{path} {}", s.get_name()).trim(), out);
        }
    }

    #[test]
    fn every_visible_argument_has_a_description() {
        let mut out = vec![];
        undescribed(&describe(crate::Cli::command()), "", &mut out);
        assert!(out.is_empty(), "{out:#?}");
    }
}
