//! Schema-driven field access on a meta `<Item>` element.
//!
//! A [`FieldSpec`] names a child element and says how its value is spelled
//! (text, `value="..."`, `x/y/z`, a token list, an `<Item>` list ...). Getters read the
//! decoded value as a string; setters change only that child (or insert it after the
//! closest preceding schema field when it is missing), so the rest of the item stays
//! byte-identical.

use crate::xml::{Element, Node};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `<a>text</a>` / `<a />` (empty).
    Text,
    /// `<a value="1.000000" />` number.
    Num,
    /// `<a value="true" />`
    Bool,
    /// `<a value="0x00FFFFFF" />`
    Hex,
    /// `<a x=".." y=".." z=".." />`; value string = `"x y z"`.
    Vec3,
    /// Whitespace-separated tokens in the text (flags, requiredExtras).
    Tokens,
    /// `<a><Item>s</Item>...</a>`; value string = tokens joined by a space.
    Items,
    /// `<a content="float_array">` one number per line.
    FloatArray,
    /// Anything else: kept verbatim, shown read-only.
    Complex,
}

#[derive(Debug, Clone, Copy)]
pub struct FieldSpec {
    pub name: &'static str,
    pub kind: Kind,
    pub group: &'static str,
    pub help: &'static str,
}

pub const fn f(name: &'static str, kind: Kind, group: &'static str, help: &'static str) -> FieldSpec {
    FieldSpec { name, kind, group, help }
}

/// Read a field. `None` = element missing.
pub fn get(item: &Element, spec: &FieldSpec) -> Option<String> {
    let e = item.child(spec.name)?;
    Some(match spec.kind {
        Kind::Text => e.text_trim(),
        Kind::Num | Kind::Bool | Kind::Hex => e.value().unwrap_or("").to_string(),
        Kind::Vec3 => format!("{} {} {}", e.attr("x").unwrap_or("0"), e.attr("y").unwrap_or("0"), e.attr("z").unwrap_or("0")),
        Kind::Tokens | Kind::FloatArray => e.tokens().join(" "),
        Kind::Items => e.children_named("Item").map(|i| i.text_trim()).collect::<Vec<_>>().join(" "),
        Kind::Complex => e.to_xml(),
    })
}

pub fn get_f32(item: &Element, name: &str) -> Option<f32> {
    item.child(name)?.value()?.trim().parse().ok()
}

/// Rockstar's float spelling (`1.000000`).
pub fn fmt_f32(v: f32) -> String {
    format!("{v:.6}")
}

/// Indentation of `item`'s children and of the item itself, guessed from its content.
fn indents(item: &Element) -> (String, String) {
    let child = item.child_indent().unwrap_or_else(|| "      ".into());
    let own = item.closing_indent().unwrap_or_else(|| child.chars().skip(2).collect());
    (own, child)
}

/// Write a field; returns true when the item changed.
pub fn set(item: &mut Element, spec: &FieldSpec, value: &str, schema: &[FieldSpec], nl: &str) -> bool {
    if get(item, spec).as_deref() == Some(value) {
        return false;
    }
    if spec.kind == Kind::Complex {
        return false; // read-only
    }
    if item.child(spec.name).is_none() {
        let prev = schema
            .iter()
            .take_while(|s| s.name != spec.name)
            .filter(|s| item.child(s.name).is_some())
            .last()
            .map(|s| s.name);
        let el = match spec.kind {
            Kind::Num | Kind::Bool | Kind::Hex => Element::with_value(spec.name, ""),
            Kind::Vec3 => {
                let mut e = Element::empty(spec.name);
                for a in ["x", "y", "z"] {
                    e.set_attr(a, "0.000000");
                }
                e
            }
            _ => Element::empty(spec.name),
        };
        item.insert_element_after(prev, el, nl);
    }
    let (_own, child_indent) = indents(item);
    let e = item.child_mut(spec.name).expect("just ensured");
    match spec.kind {
        Kind::Text | Kind::Tokens => e.set_text(value),
        Kind::Num | Kind::Bool | Kind::Hex => e.set_attr("value", value),
        Kind::Vec3 => {
            let v: Vec<&str> = value.split_whitespace().collect();
            for (k, a) in ["x", "y", "z"].iter().enumerate() {
                e.set_attr(a, v.get(k).copied().unwrap_or("0.000000"));
            }
        }
        Kind::Items => {
            let sub = format!("{child_indent}  ");
            let items: Vec<Element> = value.split_whitespace().map(|t| Element::with_text("Item", t)).collect();
            e.set_element_children(items, &child_indent, &sub, nl);
        }
        Kind::FloatArray => {
            let sub = format!("{child_indent}  ");
            e.children.clear();
            e.self_closing = false;
            let mut body = String::new();
            for t in value.split_whitespace() {
                body.push_str(nl);
                body.push_str(&sub);
                body.push_str(t);
            }
            body.push_str(nl);
            body.push_str(&child_indent);
            e.children.push(Node::Text(body));
        }
        Kind::Complex => unreachable!(),
    }
    true
}

/// Copy every field of `schema` (except `skip`) from `src` to `dst`.
pub fn copy_fields(dst: &mut Element, src: &Element, schema: &[FieldSpec], skip: &[&str], nl: &str) -> usize {
    let mut n = 0;
    for s in schema {
        if skip.contains(&s.name) || s.kind == Kind::Complex {
            continue;
        }
        if let Some(v) = get(src, s) {
            n += usize::from(set(dst, s, &v, schema, nl));
        }
    }
    n
}
