//! Host API v1.1 helpers for scripts: XML read / write, carcols siren blocks,
//! vanilla siren presets and sequencer bit strings. All of them are plain Rust called from the
//! sandbox; none touches the filesystem.
//!
//! # XML node tables
//!
//! `upfit.xml_parse(text [, opts])` returns the ROOT element as a node table:
//!
//! ```lua
//! { name = "vcfroot",
//!   attrs = { Description = "Unit 11", Author = "Jane" },   -- decoded values
//!   attr_order = { "Description", "Author" },                   -- source order
//!   kids = { <node>, ... },                                     -- child elements in order
//!   text = "" }                                                 -- decoded, trimmed character data
//! ```
//!
//! With `opts.comments = true` comments become kids `{ comment = " WRNL " }` (text between the
//! `<!--` / `-->` delimiters, unmodified). The declaration and top-level comments are dropped.
//!
//! `upfit.xml_write(node [, opts])` writes a node table back. Whitespace policy (stated, fixed):
//! one element per line, `opts.indent` per nesting level (default one TAB), lines joined with
//! `opts.newline` (default `"\r\n"`); an element with neither kids nor text is written
//! self-closing `<a x="1" />` (one space before `/>`) unless the node has `pair = true`
//! (`<a></a>`); text-only elements stay on one line `<a>text</a>`; attributes in `attr_order`
//! first, then any other keys sorted (or in list order when `attrs` is a list of
//! `{name, value}` pairs); values are escaped (`& < > "` in attributes, `& < >` in text). The
//! file starts with `opts.declaration` (default `<?xml version="1.0" encoding="utf-8"?>`,
//! `false` = none), then `opts.comment` as `<!--comment-->` when given, and ends with a newline
//! unless `opts.final_newline = false`. Mixed content (text AND kids) is refused.

use std::fmt::Write as _;

use mlua::{Lua, LuaSerdeExt, Table, Value as LuaValue};
use upfit_meta::carcols::{self, SirenSetting};
use upfit_meta::xml::{decode, escape_attr, escape_text, Document, Element, Node};

use crate::runtime::Budget;

/// Largest text `xml_parse` accepts (the parse itself runs outside the instruction hook) and
/// `xml_write` makes.
pub const MAX_XML: usize = 4 << 20;
/// Elements, comments and end tags `xml_parse` accepts: the host's tree is far larger than the text.
pub const MAX_TAGS: usize = 200_000;
const MAX_DEPTH: usize = 64;
/// Bytes of the `indent` / `newline` options.
const MAX_BREAK: usize = 16;

fn rt(msg: impl Into<String>) -> mlua::Error {
    mlua::Error::runtime(msg.into())
}

/// Element -> node table (see module docs).
pub fn node_from_element(lua: &Lua, e: &Element, comments: bool, depth: usize) -> mlua::Result<Table> {
    if depth > MAX_DEPTH {
        return Err(rt(format!("xml: nested deeper than {MAX_DEPTH} levels")));
    }
    let t = lua.create_table()?;
    t.raw_set("name", e.name.as_str())?;
    let attrs = lua.create_table()?;
    let order = lua.create_table()?;
    for (i, a) in e.attrs.iter().enumerate() {
        attrs.raw_set(a.name.as_str(), a.value.as_str())?;
        order.raw_set(i + 1, a.name.as_str())?;
    }
    t.raw_set("attrs", attrs)?;
    t.raw_set("attr_order", order)?;
    let kids = lua.create_table()?;
    let mut text = String::new();
    let mut k = 0;
    for c in &e.children {
        match c {
            Node::Element(x) => {
                k += 1;
                kids.raw_set(k, node_from_element(lua, x, comments, depth + 1)?)?;
            }
            Node::Text(x) => text.push_str(&decode(x)),
            Node::Raw(x) if x.starts_with("<![CDATA[") => text.push_str(x.trim_start_matches("<![CDATA[").trim_end_matches("]]>")),
            Node::Raw(_) => {}
            Node::Comment(x) if comments => {
                let c = lua.create_table()?;
                c.raw_set("comment", x.trim_start_matches("<!--").trim_end_matches("-->"))?;
                k += 1;
                kids.raw_set(k, c)?;
            }
            Node::Comment(_) => {}
        }
    }
    t.raw_set("kids", kids)?;
    t.raw_set("text", text.trim())?;
    Ok(t)
}

/// Depth and number of tags of `t`, before a recursive parser sees it. Reads tags the way
/// `upfit_meta::xml` does; what that parser would refuse may be counted wrong.
fn measure(t: &str) -> (usize, usize) {
    let b = t.as_bytes();
    let (mut i, mut depth, mut deepest, mut tags) = (0, 0usize, 0, 0);
    while let Some(k) = b[i..].iter().position(|c| *c == b'<') {
        i += k;
        tags += 1;
        let r = &t[i..];
        let past = |end: &str| r.find(end).map_or(r.len(), |n| n + end.len());
        if r.starts_with("</") {
            depth = depth.saturating_sub(1);
            i += past(">");
        } else if r.starts_with("<!--") {
            i += past("-->");
        } else if r.starts_with("<![CDATA[") {
            i += past("]]>");
        } else if r.starts_with("<?") {
            i += past("?>");
        } else if r.starts_with("<!") {
            i += past(">");
        } else {
            // a start tag ends at the first > outside quotes
            let (mut quote, mut n) = (0u8, 1);
            while let Some(&c) = b.get(i + n) {
                n += 1;
                if quote != 0 {
                    quote = if c == quote { 0 } else { quote };
                } else if c == b'"' || c == b'\'' {
                    quote = c;
                } else if c == b'>' {
                    break;
                }
            }
            if b.get((i + n).wrapping_sub(2)) != Some(&b'/') {
                depth += 1;
                deepest = deepest.max(depth);
            }
            i += n;
        }
    }
    (deepest, tags)
}

/// `upfit.xml_parse(text, opts)`.
pub fn parse(lua: &Lua, text: &str, comments: bool) -> mlua::Result<Table> {
    if text.len() > MAX_XML {
        return Err(rt(format!("xml_parse: text larger than {} MiB", MAX_XML >> 20)));
    }
    let (depth, tags) = measure(text);
    if depth > MAX_DEPTH {
        return Err(rt(format!("xml_parse: nested deeper than {MAX_DEPTH} levels")));
    }
    if tags > MAX_TAGS {
        return Err(rt(format!("xml_parse: more than {MAX_TAGS} tags")));
    }
    let doc = Document::parse(text).map_err(|e| rt(format!("xml_parse: {e}")))?;
    node_from_element(lua, doc.root(), comments, 0)
}

/// Writer options.
pub struct WriteOpts {
    pub indent: String,
    pub newline: String,
    pub declaration: Option<String>,
    pub comment: Option<String>,
    pub final_newline: bool,
}

impl Default for WriteOpts {
    fn default() -> Self {
        WriteOpts { indent: "\t".into(), newline: "\r\n".into(), declaration: Some("<?xml version=\"1.0\" encoding=\"utf-8\"?>".into()), comment: None, final_newline: true }
    }
}

impl WriteOpts {
    pub fn from_lua(t: Option<Table>) -> mlua::Result<WriteOpts> {
        let mut o = WriteOpts::default();
        let Some(t) = t else { return Ok(o) };
        if let Some(s) = t.raw_get::<Option<String>>("indent")? {
            o.indent = s;
        }
        if let Some(s) = t.raw_get::<Option<String>>("newline")? {
            o.newline = s;
        }
        match t.raw_get::<LuaValue>("declaration")? {
            LuaValue::Boolean(false) => o.declaration = None,
            LuaValue::String(s) => o.declaration = Some(s.to_str()?.to_string()),
            _ => {}
        }
        if let Some(s) = t.raw_get::<Option<String>>("comment")? {
            o.comment = Some(s);
        }
        if let Some(b) = t.raw_get::<Option<bool>>("final_newline")? {
            o.final_newline = b;
        }
        // written once per line and level
        if o.indent.len() > MAX_BREAK || o.newline.len() > MAX_BREAK {
            return Err(rt(format!("xml_write: `indent` and `newline` can have at most {MAX_BREAK} bytes")));
        }
        Ok(o)
    }
}

fn str_of(v: &LuaValue) -> mlua::Result<String> {
    Ok(match v {
        LuaValue::String(s) => s.to_str()?.to_string(),
        LuaValue::Integer(i) => i.to_string(),
        LuaValue::Number(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{}", *n as i64)
            } else {
                format!("{n}")
            }
        }
        LuaValue::Boolean(b) => b.to_string(),
        LuaValue::Nil => String::new(),
        other => return Err(rt(format!("xml_write: cannot write a {} as text", other.type_name()))),
    })
}

/// Ordered attributes of a node table.
fn attrs_of(t: &Table) -> mlua::Result<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = vec![];
    let attrs: Option<Table> = t.raw_get("attrs")?;
    let Some(attrs) = attrs else { return Ok(out) };
    if attrs.raw_len() > 0 {
        // list of {name, value} pairs (or {name = , value = })
        for p in attrs.sequence_values::<Table>() {
            let p = p?;
            let n: LuaValue = p.raw_get(1)?;
            let (n, v) = if n.is_nil() { (p.raw_get::<LuaValue>("name")?, p.raw_get::<LuaValue>("value")?) } else { (n, p.raw_get::<LuaValue>(2)?) };
            out.push((str_of(&n)?, str_of(&v)?));
        }
        return Ok(out);
    }
    let order: Option<Table> = t.raw_get("attr_order")?;
    if let Some(order) = order {
        for k in order.sequence_values::<String>() {
            let k = k?;
            let v: LuaValue = attrs.raw_get(k.as_str())?;
            if !v.is_nil() && !out.iter().any(|(n, _)| *n == k) {
                out.push((k, str_of(&v)?));
            }
        }
    }
    let mut rest: Vec<(String, String)> = vec![];
    for pair in attrs.pairs::<String, LuaValue>() {
        let (k, v) = pair?;
        if !out.iter().any(|(n, _)| *n == k) {
            rest.push((k, str_of(&v)?));
        }
    }
    rest.sort();
    out.extend(rest);
    Ok(out)
}

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')) && !n.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.')
}

fn write_node(t: &Table, o: &WriteOpts, level: usize, out: &mut String, depth: usize, budget: &Budget) -> mlua::Result<()> {
    if depth > MAX_DEPTH {
        return Err(rt(format!("xml_write: nested deeper than {MAX_DEPTH} levels")));
    }
    // the same table can stand in many places: 2^64 nodes from 64 tables
    if out.len() > MAX_XML {
        return Err(rt(format!("xml_write: the text gets larger than {} MiB", MAX_XML >> 20)));
    }
    budget.check()?;
    let pad = o.indent.repeat(level);
    if let Some(c) = t.raw_get::<Option<String>>("comment")? {
        if c.contains("--") {
            return Err(rt("xml_write: a comment may not contain `--`"));
        }
        let _ = write!(out, "{pad}<!--{c}-->{}", o.newline);
        return Ok(());
    }
    let name: String = t.raw_get::<Option<String>>("name")?.ok_or_else(|| rt("xml_write: node without `name`"))?;
    if !valid_name(&name) {
        return Err(rt(format!("xml_write: `{name}` is not a valid element name")));
    }
    let _ = write!(out, "{pad}<{name}");
    for (k, v) in attrs_of(t)? {
        if !valid_name(&k) {
            return Err(rt(format!("xml_write: `{k}` is not a valid attribute name")));
        }
        let _ = write!(out, " {k}=\"{}\"", escape_attr(&v));
    }
    let text = str_of(&t.raw_get::<LuaValue>("text")?)?;
    let kids: Option<Table> = t.raw_get("kids")?;
    let nk = kids.as_ref().map(|k| k.raw_len()).unwrap_or(0);
    if nk > 0 && !text.is_empty() {
        return Err(rt(format!("xml_write: <{name}> has both text and child elements (mixed content is not supported)")));
    }
    if nk == 0 {
        if text.is_empty() {
            if t.raw_get::<Option<bool>>("pair")?.unwrap_or(false) {
                let _ = write!(out, "></{name}>{}", o.newline);
            } else {
                let _ = write!(out, " />{}", o.newline);
            }
        } else {
            let _ = write!(out, ">{}</{name}>{}", escape_text(&text), o.newline);
        }
        return Ok(());
    }
    let _ = write!(out, ">{}", o.newline);
    for k in kids.unwrap().sequence_values::<Table>() {
        write_node(&k?, o, level + 1, out, depth + 1, budget)?;
    }
    let _ = write!(out, "{pad}</{name}>{}", o.newline);
    Ok(())
}

/// `upfit.xml_write(node, opts)`.
pub(crate) fn write(lua: &Lua, node: &Table, o: &WriteOpts) -> mlua::Result<String> {
    let mut out = String::new();
    if let Some(d) = &o.declaration {
        out.push_str(d);
        out.push_str(&o.newline);
    }
    if let Some(c) = &o.comment {
        if c.contains("--") {
            return Err(rt("xml_write: a comment may not contain `--`"));
        }
        let _ = write!(out, "<!--{c}-->{}", o.newline);
    }
    write_node(node, o, 0, &mut out, 0, &*Budget::of(lua)?)?;
    if !o.final_newline && out.ends_with(&o.newline) {
        out.truncate(out.len() - o.newline.len());
    }
    Ok(out)
}

// ---------------------------------------------------------------------------- sirens --

fn setting_from_lua(lua: &Lua, v: LuaValue) -> mlua::Result<SirenSetting> {
    // accept `{}` for the optional `extra` lists (Lua cannot tell an empty list from a table)
    let mut j = crate::convert::to_json(lua, &*Budget::of(lua)?, &v)?;
    fix_setting_json(&mut j);
    serde_json::from_value(j).map_err(|e| rt(format!("siren setting: {e}")))
}

/// `{}` -> `[]` for the list fields of a siren setting JSON (Lua empty tables).
pub fn fix_setting_json(j: &mut serde_json::Value) {
    let empty = |v: &mut serde_json::Value| {
        if v.as_object().is_some_and(|m| m.is_empty()) {
            *v = serde_json::Value::Array(vec![]);
        }
    };
    if let Some(o) = j.as_object_mut() {
        if let Some(x) = o.get_mut("extra") {
            empty(x);
        }
        if let Some(s) = o.get_mut("sirens") {
            empty(s);
            for r in s.as_array_mut().into_iter().flatten() {
                if let Some(x) = r.as_object_mut().and_then(|r| r.get_mut("extra")) {
                    empty(x);
                }
            }
        }
    }
}

/// `upfit.siren_block(setting, opts)`: the carcols `<Item>` of `setting`, written by the SAME
/// code as the project's carcols.meta (`upfit_meta::carcols::SirenSetting::to_element`), as a
/// node table. `opts.tag` renames the root (`"Stage1"`), `opts.drop_id_name` removes `<id>` /
/// `<name>` (DLS stages), `opts.siren_comments` puts `<!-- Siren N -->` first in every item.
pub fn siren_block(lua: &Lua, setting: LuaValue, opts: Option<Table>) -> mlua::Result<Table> {
    let s = setting_from_lua(lua, setting)?;
    let mut e = s.to_element();
    let (mut tag, mut drop, mut comments) = (None::<String>, false, false);
    if let Some(o) = &opts {
        tag = o.raw_get("tag")?;
        drop = o.raw_get::<Option<bool>>("drop_id_name")?.unwrap_or(false);
        comments = o.raw_get::<Option<bool>>("siren_comments")?.unwrap_or(false);
    }
    if let Some(t) = tag {
        if !valid_name(&t) {
            return Err(rt(format!("siren_block: `{t}` is not a valid element name")));
        }
        e.name = t;
    }
    if drop {
        e.children.retain(|n| !matches!(n, Node::Element(x) if x.name == "id" || x.name == "name"));
    }
    let t = node_from_element(lua, &e, false, 0)?;
    if comments {
        // kids[...] of <sirens>: prepend a comment kid to each Item
        let kids: Table = t.raw_get("kids")?;
        for k in kids.sequence_values::<Table>() {
            let k = k?;
            if k.raw_get::<String>("name")? != "sirens" {
                continue;
            }
            let items: Table = k.raw_get("kids")?;
            for (i, it) in items.sequence_values::<Table>().enumerate() {
                let it = it?;
                let ik: Table = it.raw_get("kids")?;
                let c = lua.create_table()?;
                c.raw_set("comment", format!(" Siren {} ", i + 1))?;
                ik.raw_insert(1, c)?;
            }
        }
    }
    Ok(t)
}

/// `upfit.siren_from_block(node)`: read a carcols-shaped siren block (a carcols `<Item>` or a DLS
/// `<StageN>`) back into a siren-setting table. Missing `id` / `name` (DLS) become 0 / "";
/// missing setting-level values take the editor defaults (listed in `missing`), sirens are read
/// strictly. Returns `setting, missing` (list of element names that were absent).
pub fn siren_from_block(lua: &Lua, node: Table) -> mlua::Result<(LuaValue, Table)> {
    let o = WriteOpts { declaration: None, newline: "\n".into(), indent: String::new(), ..Default::default() };
    let text = write(lua, &node, &o)?;
    let doc = Document::parse(&text).map_err(|e| rt(format!("siren_from_block: {e}")))?;
    let mut e = doc.root().clone();
    let def = SirenSetting { sirens: vec![], ..Default::default() }.to_element();
    let missing = lua.create_table()?;
    let mut n = 0;
    for d in def.elements() {
        if e.child(&d.name).is_none() {
            if d.name != "id" && d.name != "name" {
                n += 1;
                missing.raw_set(n, d.name.as_str())?;
            }
            e.children.push(Node::Element(d.clone()));
        }
    }
    let (s, notes) = SirenSetting::read(&e).map_err(|x| rt(format!("siren_from_block: {x}")))?;
    // strict, unlike a car's own carcols.meta: DLS skips a file with such a value, so an add-on must not take it
    if let Some(n) = notes.first() {
        return Err(rt(format!("siren_from_block: {}", n.split(". Upfit uses").next().unwrap_or(n))));
    }
    let v = lua.to_value_with(&s, mlua::SerializeOptions::new().serialize_none_to_null(false).serialize_unit_to_null(false))?;
    Ok((v, missing))
}

/// `upfit.vanilla_sirens()`: `{ {id, name, users}, ... }` of the vanilla carcols siren settings.
pub fn vanilla_list(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    for (i, s) in presets().iter().enumerate() {
        let r = lua.create_table()?;
        r.raw_set("id", s.id)?;
        r.raw_set("name", s.name.as_str())?;
        r.raw_set("users", carcols::VANILLA_SIREN_USERS.iter().find(|(k, _)| *k == s.id).map(|(_, u)| *u).unwrap_or(""))?;
        r.raw_set("count", s.sirens.len())?;
        t.raw_set(i + 1, r)?;
    }
    Ok(t)
}

/// `upfit.vanilla_siren(id)`: the full vanilla siren setting `id` (nil when unknown).
pub fn vanilla_one(lua: &Lua, id: u32) -> mlua::Result<LuaValue> {
    match presets().iter().find(|s| s.id == id) {
        Some(s) => lua.to_value_with(s, mlua::SerializeOptions::new().serialize_none_to_null(false).serialize_unit_to_null(false)),
        None => Ok(LuaValue::Nil),
    }
}

fn presets() -> &'static Vec<SirenSetting> {
    static P: std::sync::OnceLock<Vec<SirenSetting>> = std::sync::OnceLock::new();
    P.get_or_init(|| carcols::vanilla_presets().0)
}

/// Install the v1.1 functions into the `upfit` table.
pub fn install(lua: &Lua, up: &Table) -> mlua::Result<()> {
    up.raw_set("api_minor", upfit_sdk::API_MINOR)?;
    up.raw_set(
        "xml_parse",
        lua.create_function(|lua, (text, opts): (mlua::String, Option<Table>)| {
            let comments = match &opts {
                Some(o) => o.raw_get::<Option<bool>>("comments")?.unwrap_or(false),
                None => false,
            };
            parse(lua, &text.to_str()?, comments)
        })?,
    )?;
    up.raw_set("xml_write", lua.create_function(|lua, (node, opts): (Table, Option<Table>)| write(lua, &node, &WriteOpts::from_lua(opts)?))?)?;
    up.raw_set("siren_block", lua.create_function(|lua, (s, opts): (LuaValue, Option<Table>)| siren_block(lua, s, opts))?)?;
    up.raw_set("siren_from_block", lua.create_function(|lua, node: Table| siren_from_block(lua, node))?)?;
    up.raw_set("vanilla_sirens", lua.create_function(|lua, ()| vanilla_list(lua))?)?;
    up.raw_set("vanilla_siren", lua.create_function(|lua, id: u32| vanilla_one(lua, id))?)?;
    up.raw_set("bits", lua.create_function(|_, n: i64| Ok(carcols::seq_to_bits((n & 0xFFFF_FFFF) as u32)))?)?;
    up.raw_set("from_bits", lua.create_function(|_, s: String| Ok(carcols::seq_from_bits(&s).map(|v| v as i64)))?)?;
    Ok(())
}
