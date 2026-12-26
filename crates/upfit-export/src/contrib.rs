//! What add-ons may put into a package.
//!
//! A package leaves the sandbox: Lenny's Mod Loader copies `gamefiles/` into the GTA V folder and
//! a FiveM server runs what `fxmanifest.lua` names. So an add-on ships data only
//! ([`DATA_TYPES`]) unless the user allows scripts for that add-on
//! ([`crate::package::Contribution::scripts_allowed`]); programs and shell files are never
//! shipped. What is left out is named in the build result.
//!
//! A file with an unsafe path, or one that Upfit or another add-on writes too, is refused: nothing
//! that is already there is ever replaced ([`check`]).
//!
//! `fxmanifest.lua` lines of add-ons are parsed, not trusted as text: a comment, or
//! `directive 'text'` / `directive { 'text', ... }`, one or more per line.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use upfit_library::safe_path::{safe_relative_path, same_file_key};

use crate::package::{reserved_path, ContributedFile, PackageLayout, LML_GAME_FOLDER};

/// File types every add-on may ship: settings, text and the model files Upfit writes itself.
pub const DATA_TYPES: &[&str] = &["meta", "xml", "json", "ini", "txt", "md", "yft", "ytd"];
/// Code as text, in a FiveM resource only: no manifest line has to load it to matter (ULC runs
/// `ulc.lua` itself; users paste the framework snippets). Needs the script permission too.
pub const FIVEM_DATA_TYPES: &[&str] = &["lua", "sql"];
/// Source that runs in the game or in a player's client: only with the script permission. Compiled code
/// (`.dll`, `.asi`) is on no list: add-ons write text, so such a file cannot be a real one.
pub const SCRIPT_TYPES: &[&str] = &["lua", "cs", "vb", "js", "html", "htm", "css"];
/// Manifest directives that only name data.
const DATA_DIRECTIVES: &[&str] = &["file", "files", "data_file", "dependency", "dependencies"];

/// Why something is in [`Checked::scripts`] or [`Checked::left_out`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptKind {
    /// A file that runs as code.
    File,
    /// A line of `fxmanifest.lua` that loads code or a page.
    ManifestLine,
    /// A `.lua` / `.sql` file no manifest line loads: text for the user or for another resource.
    NotLoaded,
}

/// A script (or manifest line) of an add-on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptUse {
    /// Add-on id.
    pub addon: String,
    pub layout: PackageLayout,
    pub kind: ScriptKind,
    /// Path in the package, or the manifest line.
    pub what: String,
}

impl std::fmt::Display for ScriptUse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let l = if self.layout == PackageLayout::Lml { "single player" } else { "FiveM" };
        match self.kind {
            ScriptKind::File => write!(f, "add-on {}: script {} ({l})", self.addon, self.what),
            ScriptKind::ManifestLine => write!(f, "add-on {}: fxmanifest.lua line `{}`", self.addon, self.what),
            ScriptKind::NotLoaded => write!(f, "add-on {}: {} ({l}, code as text: this resource does not run it)", self.addon, self.what),
        }
    }
}

/// Everything one add-on wants in a package.
#[derive(Debug, Clone, Default)]
pub(crate) struct Part {
    pub addon: String,
    pub scripts_allowed: bool,
    pub files: Vec<ContributedFile>,
    pub lines: Vec<String>,
}

/// What [`check`] lets through.
#[derive(Debug, Clone, Default)]
pub(crate) struct Checked {
    pub files: Vec<ContributedFile>,
    pub lines: Vec<String>,
    /// Every script the package ships.
    pub scripts: Vec<ScriptUse>,
    /// Left out because the add-on may not ship scripts.
    pub left_out: Vec<ScriptUse>,
    pub warnings: Vec<String>,
}

enum Type {
    Data,
    /// Data, unless a manifest line loads it.
    LuaText,
    Script(&'static str),
    Never,
}

fn file_type(layout: PackageLayout, path: &str) -> Type {
    let low = path.to_lowercase();
    let mut segs: Vec<&str> = low.split('/').collect();
    let file = segs.pop().unwrap_or_default();
    let ext = file.rsplit_once('.').map(|x| x.1).unwrap_or_default();
    let (script, data) = (SCRIPT_TYPES.contains(&ext), DATA_TYPES.contains(&ext));
    let text = layout == PackageLayout::Fivem && FIVEM_DATA_TYPES.contains(&ext);
    if !script && !data && !text {
        return Type::Never;
    }
    if segs.contains(&"scripts") {
        return Type::Script("it is in a scripts folder");
    }
    if layout == PackageLayout::Lml && segs.first() == Some(&LML_GAME_FOLDER) {
        // commandline.txt, dinput8.ini, lml/mods.xml: settings that decide what the game loads
        if segs.len() == 1 {
            return Type::Script("it goes into the game's main folder");
        }
        if segs[1] == "lml" {
            return Type::Script("it goes into the mod loader's folder");
        }
    }
    // a pack turns this file into a client script (display names)
    if low == crate::names::SCRIPT {
        return Type::Script("this file name is loaded as a client script");
    }
    match (text, script) {
        (true, _) => Type::LuaText,
        (_, true) => Type::Script("this file type runs as code"),
        _ => Type::Data,
    }
}

// ------------------------------------------------------------ manifest lines --

/// `directive "a" { "b", "c" }`: name and its text arguments.
type Directive = (String, Vec<String>);

/// The directives of one line; empty for a comment or a blank line.
fn parse_line(line: &str) -> Result<Vec<Directive>, String> {
    if line.chars().any(|c| c.is_control() && c != '\t') {
        return Err("it has a line break or a control character in it".into());
    }
    let mut rest = line.trim();
    let mut out: Vec<Directive> = vec![];
    fn text(s: &str) -> Result<(String, &str), String> {
        let q = s.chars().next().filter(|c| matches!(c, '\'' | '"')).ok_or("text in quotes expected")?;
        let end = s[1..].find(q).ok_or("a quote is not closed")? + 1;
        if s[1..end].contains('\\') {
            return Err("text with a backslash is not accepted".into());
        }
        Ok((s[1..end].to_string(), s[end + 1..].trim_start()))
    }
    while !rest.is_empty() {
        if let Some(c) = rest.strip_prefix("--") {
            // `--[[` and `--[==[` reach into the lines below
            if c.starts_with('[') {
                return Err("a block comment is not accepted".into());
            }
            break;
        }
        if let Some(r) = rest.strip_prefix(';').filter(|_| !out.is_empty()) {
            rest = r.trim_start();
            continue;
        }
        let n = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
        if n == 0 || rest.as_bytes()[0].is_ascii_digit() {
            return Err("only `directive 'text'` and `directive { 'text', ... }` are accepted".into());
        }
        let name = rest[..n].to_string();
        rest = rest[n..].trim_start();
        let mut args = vec![];
        let mut groups = 0;
        while groups < 2 {
            let paren = rest.starts_with('(');
            if paren {
                rest = rest[1..].trim_start();
            }
            if rest.starts_with(['\'', '"']) {
                let (t, r) = text(rest)?;
                args.push(t);
                rest = r;
            } else if let Some(r) = rest.strip_prefix('{') {
                rest = r.trim_start();
                while !rest.starts_with('}') {
                    let (t, r) = text(rest)?;
                    args.push(t);
                    rest = r;
                    match rest.strip_prefix([',', ';']) {
                        Some(r) => rest = r.trim_start(),
                        None if rest.starts_with('}') => {}
                        None => return Err("a list is not closed".into()),
                    }
                }
                rest = rest[1..].trim_start();
            } else if paren || groups == 0 {
                return Err("only `directive 'text'` and `directive { 'text', ... }` are accepted".into());
            } else {
                break;
            }
            if paren {
                rest = rest.strip_prefix(')').ok_or("a bracket is not closed")?.trim_start();
            }
            groups += 1;
        }
        out.push((name, args));
    }
    Ok(out)
}

/// A path of the own resource, `*` allowed.
fn own_path(p: &str) -> Result<(), String> {
    safe_relative_path(&p.replace('*', "x")).map(|_| ()).map_err(|_| format!("`{}` is not a path inside this resource", p.escape_debug()))
}

fn is_script_directive(d: &str) -> bool {
    matches!(d, "client_script" | "client_scripts" | "server_script" | "server_scripts" | "shared_script" | "shared_scripts")
}

struct Line {
    runs: bool,
    /// Patterns of the files it loads as code.
    loads: Vec<String>,
}

fn check_line(line: &str) -> Result<Line, String> {
    let mut out = Line { runs: false, loads: vec![] };
    for (name, args) in parse_line(line)? {
        match name.as_str() {
            "file" | "files" => args.iter().try_for_each(|a| own_path(a))?,
            "data_file" => {
                let [ty, path] = args.as_slice() else { return Err("data_file needs a type and a path".into()) };
                if ty.is_empty() || !ty.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') {
                    return Err("the data_file type is not valid".into());
                }
                own_path(path)?;
            }
            d if DATA_DIRECTIVES.contains(&d) => {}
            d => {
                out.runs = true;
                if is_script_directive(d) {
                    for a in args.iter().filter(|a| !a.starts_with('@')) {
                        own_path(a)?;
                        out.loads.push(a.to_lowercase());
                    }
                }
            }
        }
    }
    Ok(out)
}

/// `*` stands for anything, `/` included: rather too much than too little.
fn matches(pattern: &str, path: &str) -> bool {
    let mut parts = pattern.split('*').filter(|p| !p.is_empty()).peekable();
    if !pattern.contains('*') {
        return pattern == path;
    }
    let mut at = 0;
    let mut first = !pattern.starts_with('*');
    while let Some(p) = parts.next() {
        let last = parts.peek().is_none() && !pattern.ends_with('*');
        // `**/x.lua` also means x.lua in the main folder
        let p = if first { p } else { p.trim_start_matches('/') };
        let found = if first { path.starts_with(p).then_some(0) } else if last { path.ends_with(p).then(|| path.len() - p.len()) } else { path[at..].find(p).map(|i| i + at) };
        match found {
            Some(i) if i >= at => at = i + p.len(),
            _ => return false,
        }
        first = false;
    }
    true
}

// ------------------------------------------------------------------- check --

/// Hold every add-on's files and lines to the rules. `core` = further files Upfit writes in this
/// build. A file with an unsafe path, or one that Upfit or an earlier add-on writes too, is left
/// out with a warning that names both sides.
pub(crate) fn check(parts: &[Part], core: &[(PackageLayout, String)]) -> Checked {
    let mut out = Checked::default();
    // key -> who writes it
    let mut owner: BTreeMap<(u8, String), &str> = core.iter().map(|(l, p)| ((*l as u8, same_file_key(p)), "")).collect();
    // parts and files by position: these may be judged by type below
    let mut named: Vec<Vec<&ContributedFile>> = vec![];
    for p in parts {
        named.push(vec![]);
        for f in &p.files {
            let mut refuse = |why: String| out.warnings.push(format!("add-on {}: refused file path `{}`: {why}", p.addon, f.path.escape_debug()));
            if let Err(e) = safe_relative_path(&f.path) {
                refuse(e);
                continue;
            }
            let key = same_file_key(&f.path);
            let mut other = owner.get(&(f.layout as u8, key.clone())).copied().or_else(|| reserved_path(&key).then_some(""));
            // `README.md/x`: a folder where Upfit writes a file
            if key.match_indices('/').any(|(i, _)| key[..i] != *"data" && reserved_path(&key[..i])) {
                other = Some("");
            }
            if other.is_none() {
                // a file where another one needs a folder
                other = owner.iter().find(|((l, k), _)| *l == f.layout as u8 && (k.starts_with(&format!("{key}/")) || key.starts_with(&format!("{k}/")))).map(|x| *x.1);
            }
            match other {
                Some("") => refuse("Upfit writes this file itself, and an add-on cannot replace it".into()),
                Some(o) if o == p.addon => refuse("the add-on writes this file twice; the first one is used".into()),
                Some(o) => refuse(format!("add-on {o} writes this file too and its file is used. Switch one of the two off or change its settings")),
                None => {
                    owner.insert((f.layout as u8, key), &p.addon);
                    named.last_mut().expect("pushed above").push(f);
                }
            }
        }
    }
    // the manifest first: it decides which .lua files run
    let mut loads: Vec<String> = vec![];
    for p in parts {
        for l in &p.lines {
            match check_line(l) {
                Err(e) => out.warnings.push(format!("add-on {}: left out the fxmanifest.lua line `{}`: {e}", p.addon, l.escape_debug())),
                Ok(x) if x.runs && !p.scripts_allowed => {
                    let u = ScriptUse { addon: p.addon.clone(), layout: PackageLayout::Fivem, kind: ScriptKind::ManifestLine, what: l.trim().to_string() };
                    out.warnings.push(format!("{u} was left out: it loads code, and {NOT_ALLOWED}"));
                    out.left_out.push(u);
                }
                Ok(x) => {
                    if x.runs {
                        out.scripts.push(ScriptUse { addon: p.addon.clone(), layout: PackageLayout::Fivem, kind: ScriptKind::ManifestLine, what: l.trim().to_string() });
                    }
                    loads.extend(x.loads);
                    out.lines.push(l.clone());
                }
            }
        }
    }
    for (p, files) in parts.iter().zip(named) {
        for f in files {
            let mut ty = file_type(f.layout, &f.path);
            if matches!(ty, Type::LuaText) && f.layout == PackageLayout::Fivem && loads.iter().any(|l| matches(l, &f.path.to_lowercase())) {
                ty = Type::Script("fxmanifest.lua loads it");
            }
            let used = |kind| ScriptUse { addon: p.addon.clone(), layout: f.layout, kind, what: f.path.clone() };
            match ty {
                Type::Never => {
                    out.warnings.push(format!("add-on {}: left out {}: add-ons cannot ship this file type", p.addon, f.path));
                    continue;
                }
                Type::Script(why) if !p.scripts_allowed => {
                    out.warnings.push(format!("add-on {}: left out {}: {why}, and {NOT_ALLOWED}", p.addon, f.path));
                    out.left_out.push(used(ScriptKind::File));
                    continue;
                }
                // no line of this manifest loads it, but another resource may (ULC runs `ulc.lua`)
                Type::LuaText if !p.scripts_allowed => {
                    out.warnings.push(format!("add-on {}: left out {}: it holds code, and {NOT_ALLOWED}", p.addon, f.path));
                    out.left_out.push(used(ScriptKind::NotLoaded));
                    continue;
                }
                Type::Script(_) => out.scripts.push(used(ScriptKind::File)),
                Type::LuaText => out.scripts.push(used(ScriptKind::NotLoaded)),
                Type::Data => {}
            }
            out.files.push(f.clone());
        }
    }
    out
}

/// What the user can do about it.
pub const NOT_ALLOWED: &str = "this add-on has no permission to ship scripts (it asks for `export.scripts` in its addon.toml; Upfit asks for it before an export, on the command line it is `upfit-cli addon allow-scripts <id>`)";

#[cfg(test)]
mod tests {
    use super::*;
    use PackageLayout::{Fivem, Lml};

    fn part(id: &str, allowed: bool, files: &[(PackageLayout, &str)], lines: &[&str]) -> Part {
        Part {
            addon: id.into(),
            scripts_allowed: allowed,
            files: files.iter().map(|(l, p)| ContributedFile { layout: *l, path: p.to_string(), contents: vec![] }).collect(),
            lines: lines.iter().map(|l| l.to_string()).collect(),
        }
    }

    fn ships(allowed: bool, l: PackageLayout, p: &str) -> bool {
        let c = check(&[part("a", allowed, &[(l, p)], &[])], &[]);
        assert_eq!(c.files.is_empty(), !c.warnings.is_empty(), "{p}: nothing is left out silently");
        !c.files.is_empty()
    }

    #[test]
    fn file_types() {
        // what the built-in add-ons write
        for (l, p) in [
            (Fivem, "ulc.lua"), // with `export.scripts`
            (Fivem, "data/ulc.lua"),
            (Fivem, "server_setup/esx.sql"),
            (Fivem, "server_setup/qbcore_vehicles_snippet.lua"),
            (Fivem, "lvc_addon/PLUGINS/x/cl_x.lua"),
            (Fivem, "els/README_ELS.txt"),
            (Lml, "gamefiles/plugins/DLS/x.xml"),
            (Lml, "gamefiles/ELS/pack_default/x.xml"),
            (Lml, "gamefiles/lspdfr/data/custom/agency_upfit_x.xml"),
        ] {
            assert!(ships(true, l, p), "{p}");
        }
        for (l, p) in [
            (Lml, "gamefiles/scripts/evil.cs"),
            (Lml, "gamefiles/Scripts/settings.ini"),
            (Lml, "gamefiles/scripts/evil.vb"),
            (Lml, "gamefiles/commandline.txt"),
            (Lml, "gamefiles/lml/mods.xml"),
            (Lml, "notes/x.lua"),
            (Fivem, "scripts/x.lua"),
            (Fivem, "html/index.html"),
            (Fivem, "x.js"),
            (Fivem, "vehicle_names.lua"),
        ] {
            assert!(!ships(false, l, p), "{p}");
            assert!(ships(true, l, p), "{p} with the permission");
        }
        for p in ["run_me.bat", "x.exe", "x.ps1", "x.cmd", "x.vbs", "x.lnk", "x.url", "server.cfg", "noextension", "x.lua.exe", "evil.asi", "ScriptHookV.dll"] {
            assert!(!ships(false, Fivem, p) && !ships(true, Fivem, p), "{p}");
        }
    }

    #[test]
    fn manifest_lines() {
        for ok in ["", "-- a note", "file 'ulc.lua'", "file \"x/*\"", "files { 'a.xml', 'b/**/*.meta', }", "data_file 'X_FILE' 'data/x.meta'", "file('a') file 'b' -- both", "dependency 'ox_lib'"] {
            assert!(!check_line(ok).unwrap_or_else(|e| panic!("{ok}: {e}")).runs, "{ok}");
        }
        for runs in ["server_script 'sv.lua'", "client_scripts { 'a.lua', '@ox_lib/init.lua' }", "file 'a' server_script 'sv.lua'", "ui_page 'https://example.invalid/x'", "server_only 'yes'", "file 'a';shared_script'x.lua'"] {
            assert!(check_line(runs).unwrap_or_else(|e| panic!("{runs}: {e}")).runs, "{runs}");
        }
        for bad in [
            "--[[",
            "--[==[ x",
            "file 'a'\nserver_script 'b'",
            "_G['server_script'] 'x.lua'",
            "load('x')()",
            "file 'a' .. x",
            "x = 1",
            "file [[a]]",
            "ui_page [[https://example.invalid/x]]",
            "file 'a\\'",
            "file '../x'",
            "data_file 'X' '../../other/x'",
            "data_file 'X'",
            "server_script '../sv.lua'",
            "file 'C:/x'",
            "file { 'a' 'b' }",
            "file",
            "for i = 1, 2 do end",
        ] {
            assert!(check_line(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn patterns() {
        for (p, f) in [("a.lua", "a.lua"), ("*.lua", "a.lua"), ("**/*.lua", "a.lua"), ("**/*.lua", "x/y/a.lua"), ("x/*", "x/a.lua"), ("x/*.lua", "x/a.lua"), ("*", "a.lua"), ("sv_*.lua", "sv_a.lua")] {
            assert!(matches(p, f), "{p} {f}");
        }
        for (p, f) in [("a.lua", "b.lua"), ("x/*.lua", "y/a.lua"), ("*.js", "a.lua"), ("sv_*.lua", "cl_a.lua")] {
            assert!(!matches(p, f), "{p} {f}");
        }
    }

    #[test]
    fn one_add_ons_line_cannot_run_anothers_file() {
        let c = check(&[part("may", true, &[], &["server_script '*.lua'"]), part("maynot", false, &[(Fivem, "data.lua")], &[])], &[]);
        assert!(c.files.is_empty());
        assert_eq!((c.left_out.len(), c.left_out[0].addon.as_str()), (1, "maynot"));
        assert_eq!(c.lines.len(), 1);
    }

    #[test]
    fn clashes_and_names_are_refused() {
        // the first add-on's file stays, the second one is refused with a reason
        let two = |a: &str, b: &str| {
            let c = check(&[part("one", true, &[(Fivem, a)], &[]), part("two", true, &[(Fivem, b)], &[])], &[(Fivem, "vehicle_names_x.lua".into())]);
            assert_eq!((c.files.len(), c.files[0].path.as_str(), c.warnings.len()), (1, a, 1), "{a} {b}");
            c.warnings[0].clone()
        };
        for (a, b) in [("shared.lua", "shared.lua"), ("shared.lua", "SHARED.lua"), ("d/x.txt/y.txt", "d/x.txt")] {
            let e = two(a, b);
            assert!(e.contains("add-on one") && e.contains("add-on two"), "{e}");
        }
        for b in ["fxmanifest.lua", "README.md/x.txt", "FXMANIFEST.lua", "data/vehicles.meta", "stream/x.yft", "README.md", "readme.MD", "CREDITS.txt", "credits.txt", "Stream/X.yft", "Data/Vehicles.meta", "vehicle_names_x.lua", ".upfit_package.json"] {
            assert!(two("a.txt", b).contains("Upfit writes this file itself"), "{b}");
        }
        for b in ["shared.lua.", "fxmanifest.lua ", "FXMANI~1.LUA", "data/NUL", "../x", "stream./x.yft"] {
            assert!(two("shared.lua", b).contains("not allowed"), "{b}");
        }
        // the two layouts are two folders
        assert_eq!(check(&[part("one", false, &[(Fivem, "a.txt"), (Lml, "a.txt")], &[])], &[]).files.len(), 2);
    }
}
