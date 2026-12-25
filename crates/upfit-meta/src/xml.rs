//! Lossless XML DOM for RAGE `.meta` files.
//!
//! Goal: `Document::parse(s)?.to_string() == s` for every file the game or a modder ships
//! (BOM, CRLF/LF, tabs, comments, `<a />` vs `<a/>`, attribute quoting, entity spelling,
//! trailing spaces inside `char_array` bodies). Unmodified nodes are written from their
//! raw source text; a node that is edited is re-rendered (attributes as ` name="value"`,
//! text escaped minimally).
//!
//! Not a general XML processor: no DTD expansion, no namespaces. CDATA / DOCTYPE /
//! processing instructions are kept verbatim as [`Node::Raw`].

use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum XmlError {
    #[error("xml syntax at byte {at}: {msg}")]
    Syntax { at: usize, msg: String },
    #[error("meta: {0}")]
    Meta(String),
}

pub type Result<T> = std::result::Result<T, XmlError>;

fn syn<T>(at: usize, msg: impl Into<String>) -> Result<T> {
    Err(XmlError::Syntax { at, msg: msg.into() })
}

/// One attribute. `raw` is the exact source text including its leading whitespace
/// (`  value="1"`); cleared when the value is changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr {
    pub name: String,
    pub value: String,
    raw: Option<String>,
}

impl Attr {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Attr { name: name.into(), value: value.into(), raw: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Element(Element),
    /// Character data as written in the source (entities NOT decoded; see [`decode`]).
    Text(String),
    /// `<!-- ... -->` including the delimiters.
    Comment(String),
    /// `<?...?>`, `<!DOCTYPE ...>`, `<![CDATA[...]]>` verbatim.
    Raw(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<Attr>,
    pub children: Vec<Node>,
    /// Whitespace between the last attribute and `>` / `/>`.
    tag_ws: String,
    /// `<a />` form (only meaningful while `children` is empty).
    pub self_closing: bool,
    /// Whitespace inside the end tag (`</a  >`), normally empty.
    end_ws: String,
}

impl Element {
    pub fn new(name: impl Into<String>) -> Self {
        Element { name: name.into(), attrs: vec![], children: vec![], tag_ws: String::new(), self_closing: false, end_ws: String::new() }
    }

    /// `<name />` (self-closing, Rockstar's spacing).
    pub fn empty(name: impl Into<String>) -> Self {
        Element { self_closing: true, tag_ws: " ".into(), ..Element::new(name) }
    }

    /// `<name value="v" />`
    pub fn with_value(name: impl Into<String>, v: impl Into<String>) -> Self {
        let mut e = Element::empty(name);
        e.attrs.push(Attr::new("value", v));
        e
    }

    /// `<name>text</name>` (or `<name />` when `text` is empty).
    pub fn with_text(name: impl Into<String>, text: &str) -> Self {
        let mut e = Element::new(name);
        if text.is_empty() {
            e.self_closing = true;
            e.tag_ws = " ".into();
        } else {
            e.children.push(Node::Text(escape_text(text)));
        }
        e
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.name == name).map(|a| a.value.as_str())
    }

    /// Set (or add) an attribute; unchanged values keep their raw spelling.
    pub fn set_attr(&mut self, name: &str, value: &str) {
        if let Some(a) = self.attrs.iter_mut().find(|a| a.name == name) {
            if a.value != value {
                a.value = value.to_string();
                a.raw = None;
            }
        } else {
            self.attrs.push(Attr::new(name, value));
            if self.tag_ws.is_empty() && self.self_closing {
                self.tag_ws = " ".into();
            }
        }
    }

    pub fn remove_attr(&mut self, name: &str) {
        self.attrs.retain(|a| a.name != name);
    }

    /// The `value="..."` attribute (Rockstar's scalar form).
    pub fn value(&self) -> Option<&str> {
        self.attr("value")
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }

    pub fn elements_mut(&mut self) -> impl Iterator<Item = &mut Element> {
        self.children.iter_mut().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    pub fn child_mut(&mut self, name: &str) -> Option<&mut Element> {
        self.elements_mut().find(|e| e.name == name)
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.elements().filter(move |e| e.name == name)
    }

    /// Path lookup: `"InitDatas/Item"` = first match at each step.
    pub fn path(&self, path: &str) -> Option<&Element> {
        path.split('/').try_fold(self, |e, seg| e.child(seg))
    }

    pub fn path_mut(&mut self, path: &str) -> Option<&mut Element> {
        path.split('/').try_fold(self, |e, seg| e.child_mut(seg))
    }

    /// Decoded concatenation of the direct text children.
    pub fn text(&self) -> String {
        let mut s = String::new();
        for n in &self.children {
            if let Node::Text(t) = n {
                s.push_str(&decode(t));
            }
        }
        s
    }

    /// [`Element::text`] trimmed.
    pub fn text_trim(&self) -> String {
        self.text().trim().to_string()
    }

    /// Replace the content with `text` (escaped). Empty text becomes `<name />`.
    /// No-op when the trimmed text is already equal (keeps the raw spelling).
    pub fn set_text(&mut self, text: &str) {
        let has_elems = self.elements().next().is_some();
        if !has_elems && self.text().trim() == text.trim() {
            return;
        }
        self.children.clear();
        if text.is_empty() {
            self.self_closing = true;
            if self.tag_ws.is_empty() {
                self.tag_ws = " ".into();
            }
        } else {
            self.self_closing = false;
            if self.attrs.is_empty() {
                self.tag_ws.clear();
            }
            self.children.push(Node::Text(escape_text(text)));
        }
    }

    /// Whitespace-separated tokens of the text (flags, char_array bodies).
    pub fn tokens(&self) -> Vec<String> {
        self.text().split_whitespace().map(str::to_string).collect()
    }

    /// Index of the child element `name` among `children` (node index).
    pub fn node_index(&self, name: &str) -> Option<usize> {
        self.children.iter().position(|n| matches!(n, Node::Element(e) if e.name == name))
    }

    /// The indentation (whitespace after the last newline) of the text before child node
    /// `idx`; `None` when the child is not on its own line.
    pub fn indent_before(&self, idx: usize) -> Option<String> {
        if idx == 0 {
            return None;
        }
        match &self.children[idx - 1] {
            Node::Text(t) if t.trim().is_empty() && t.contains('\n') => Some(t[t.rfind('\n').unwrap() + 1..].to_string()),
            _ => None,
        }
    }

    /// Indentation used by this element's element children (first one found), if any.
    pub fn child_indent(&self) -> Option<String> {
        (0..self.children.len()).filter(|&i| matches!(self.children[i], Node::Element(_))).find_map(|i| self.indent_before(i))
    }

    /// Indentation of the closing tag (text after the last newline before `</name>`).
    pub fn closing_indent(&self) -> Option<String> {
        match self.children.last() {
            Some(Node::Text(t)) if t.trim().is_empty() && t.contains('\n') => Some(t[t.rfind('\n').unwrap() + 1..].to_string()),
            _ => None,
        }
    }

    /// Replace all children with `items`, one per line: `nl + child_indent + item`, closing
    /// with `nl + own_indent`. Empty `items` -> `<name />`.
    pub fn set_element_children(&mut self, items: Vec<Element>, own_indent: &str, child_indent: &str, nl: &str) {
        self.children.clear();
        if items.is_empty() {
            self.self_closing = true;
            if self.tag_ws.is_empty() {
                self.tag_ws = " ".into();
            }
            return;
        }
        self.self_closing = false;
        if self.attrs.is_empty() {
            self.tag_ws.clear();
        }
        for it in items {
            self.children.push(Node::Text(format!("{nl}{child_indent}")));
            self.children.push(Node::Element(it));
        }
        self.children.push(Node::Text(format!("{nl}{own_indent}")));
    }

    /// Insert `el` after the child element `after` (or at the end), copying the
    /// indentation of its neighbours. Returns the node index.
    pub fn insert_element_after(&mut self, after: Option<&str>, el: Element, nl: &str) -> usize {
        let indent = self.child_indent().or_else(|| self.closing_indent().map(|c| format!("{c}  "))).unwrap_or_else(|| "  ".into());
        let pos = after.and_then(|a| self.node_index(a)).map(|i| i + 1);
        let p = match pos {
            Some(p) => p,
            // before the trailing whitespace
            None => match self.children.last() {
                Some(Node::Text(t)) if t.trim().is_empty() => self.children.len() - 1,
                _ => self.children.len(),
            },
        };
        self.self_closing = false;
        self.children.insert(p, Node::Text(format!("{nl}{indent}")));
        self.children.insert(p + 1, Node::Element(el));
        p + 1
    }

    /// Remove the child element `name` with the whitespace text in front of it.
    pub fn remove_element(&mut self, name: &str) -> Option<Element> {
        let i = self.node_index(name)?;
        let Node::Element(e) = self.children.remove(i) else { unreachable!() };
        if i > 0 {
            if let Node::Text(t) = &self.children[i - 1] {
                if t.trim().is_empty() {
                    self.children.remove(i - 1);
                }
            }
        }
        Some(e)
    }

    /// Rewrite every newline in the whitespace/text of this subtree to `nl` (for moving a
    /// subtree between a CRLF and an LF file).
    pub fn set_newlines(&mut self, nl: &str) {
        for c in &mut self.children {
            match c {
                Node::Text(t) | Node::Comment(t) => {
                    let lf = t.replace("\r\n", "\n");
                    *t = if nl == "\n" { lf } else { lf.replace('\n', nl) };
                }
                Node::Element(e) => e.set_newlines(nl),
                Node::Raw(_) => {}
            }
        }
    }

    pub fn write(&self, out: &mut String) {
        out.push('<');
        out.push_str(&self.name);
        for a in &self.attrs {
            match &a.raw {
                Some(r) => out.push_str(r),
                None => {
                    let _ = write!(out, " {}=\"{}\"", a.name, escape_attr(&a.value));
                }
            }
        }
        out.push_str(&self.tag_ws);
        if self.self_closing && self.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for c in &self.children {
            write_node(c, out);
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push_str(&self.end_ws);
        out.push('>');
    }

    pub fn to_xml(&self) -> String {
        let mut s = String::new();
        self.write(&mut s);
        s
    }
}

fn write_node(n: &Node, out: &mut String) {
    match n {
        Node::Element(e) => e.write(out),
        Node::Text(t) | Node::Comment(t) | Node::Raw(t) => out.push_str(t),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// UTF-8 BOM present in the source.
    pub bom: bool,
    /// Top-level nodes (declaration, comments, whitespace, exactly one element).
    pub nodes: Vec<Node>,
}

impl Document {
    pub fn parse(src: &str) -> Result<Document> {
        let (bom, s) = match src.strip_prefix('\u{feff}') {
            Some(r) => (true, r),
            None => (false, src),
        };
        let mut p = Parser { s, i: 0, depth: 0 };
        let nodes = p.content(None)?;
        let n_el = nodes.iter().filter(|n| matches!(n, Node::Element(_))).count();
        if n_el != 1 {
            return syn(p.i, format!("expected one root element, found {n_el}"));
        }
        Ok(Document { bom, nodes })
    }

    /// Decode bytes (UTF-8, optional BOM) and parse.
    pub fn parse_bytes(b: &[u8]) -> Result<Document> {
        let s = std::str::from_utf8(b).map_err(|e| XmlError::Syntax { at: e.valid_up_to(), msg: "not UTF-8".into() })?;
        Document::parse(s)
    }

    pub fn root(&self) -> &Element {
        self.nodes.iter().find_map(|n| if let Node::Element(e) = n { Some(e) } else { None }).expect("one root")
    }

    pub fn root_mut(&mut self) -> &mut Element {
        self.nodes.iter_mut().find_map(|n| if let Node::Element(e) = n { Some(e) } else { None }).expect("one root")
    }

    /// The newline style of the source (`"\r\n"` when any CRLF is present).
    pub fn newline(&self) -> &'static str {
        fn crlf(n: &Node) -> bool {
            match n {
                Node::Text(t) => t.contains("\r\n"),
                Node::Element(e) => e.children.iter().any(crlf),
                _ => false,
            }
        }
        if self.nodes.iter().any(crlf) {
            "\r\n"
        } else {
            "\n"
        }
    }
}

impl std::fmt::Display for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = String::new();
        if self.bom {
            s.push('\u{feff}');
        }
        for n in &self.nodes {
            write_node(n, &mut s);
        }
        f.write_str(&s)
    }
}

/// Deepest nesting that is read. Elements are read by recursion: without a limit a file made of
/// nothing but start tags would overflow the stack.
const MAX_DEPTH: usize = 256;

struct Parser<'a> {
    s: &'a str,
    i: usize,
    depth: usize,
}

/// Content terminated by an end tag: (children, whitespace inside the end tag).
type Content = (Vec<Node>, String);

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn take_until(&mut self, pat: &str, what: &str) -> Result<&'a str> {
        match self.rest().find(pat) {
            Some(k) => {
                let r = &self.s[self.i..self.i + k + pat.len()];
                self.i += k + pat.len();
                Ok(r)
            }
            None => syn(self.i, format!("unterminated {what}")),
        }
    }

    fn content(&mut self, end: Option<&str>) -> Result<Vec<Node>> {
        Ok(self.content_end(end)?.0)
    }

    /// Parse nodes until `</end>` (consumed) or EOF when `end` is None.
    fn content_end(&mut self, end: Option<&str>) -> Result<Content> {
        if self.depth > MAX_DEPTH {
            return syn(self.i, format!("nested deeper than {MAX_DEPTH} levels"));
        }
        self.depth += 1;
        let r = self.content_here(end);
        self.depth -= 1;
        r
    }

    fn content_here(&mut self, end: Option<&str>) -> Result<Content> {
        let mut out = Vec::new();
        loop {
            if self.i >= self.s.len() {
                return match end {
                    None => Ok((out, String::new())),
                    Some(e) => syn(self.i, format!("missing </{e}>")),
                };
            }
            let r = self.rest();
            if r.starts_with("</") {
                let Some(e) = end else { return syn(self.i, "unexpected end tag") };
                let at = self.i;
                let close = self.take_until(">", "end tag")?;
                let inner = &close[2..close.len() - 1];
                let name = inner.trim_end();
                if name != e {
                    return syn(at, format!("</{name}> closes <{e}>"));
                }
                return Ok((out, inner[name.len()..].to_string()));
            } else if r.starts_with("<!--") {
                let c = self.take_until("-->", "comment")?;
                out.push(Node::Comment(c.to_string()));
            } else if r.starts_with("<![CDATA[") {
                let c = self.take_until("]]>", "CDATA")?;
                out.push(Node::Raw(c.to_string()));
            } else if r.starts_with("<?") {
                let c = self.take_until("?>", "processing instruction")?;
                out.push(Node::Raw(c.to_string()));
            } else if r.starts_with("<!") {
                let c = self.take_until(">", "declaration")?;
                out.push(Node::Raw(c.to_string()));
            } else if r.starts_with('<') {
                out.push(Node::Element(self.element()?));
            } else {
                let k = r.find('<').unwrap_or(r.len());
                out.push(Node::Text(r[..k].to_string()));
                self.i += k;
            }
        }
    }

    fn element(&mut self) -> Result<Element> {
        let start = self.i;
        self.i += 1;
        let r = self.rest();
        let n = r.find(|c: char| c.is_whitespace() || c == '>' || c == '/').unwrap_or(r.len());
        if n == 0 {
            return syn(start, "empty tag name");
        }
        let mut el = Element::new(&r[..n]);
        self.i += n;
        loop {
            let r = self.rest();
            let ws = r.len() - r.trim_start().len();
            let after = &r[ws..];
            if after.starts_with("/>") {
                el.tag_ws = r[..ws].to_string();
                el.self_closing = true;
                self.i += ws + 2;
                return Ok(el);
            }
            if after.starts_with('>') {
                el.tag_ws = r[..ws].to_string();
                self.i += ws + 1;
                break;
            }
            if after.is_empty() {
                return syn(start, "unterminated start tag");
            }
            if ws == 0 {
                return syn(self.i, "expected whitespace before attribute");
            }
            // attribute: name ws? = ws? quote value quote
            let a0 = self.i;
            let nlen = after.find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/').unwrap_or(after.len());
            if nlen == 0 {
                return syn(self.i + ws, "bad attribute");
            }
            let name = after[..nlen].to_string();
            let mut j = ws + nlen;
            let skip = |j: &mut usize| {
                while let Some(c) = r[*j..].chars().next().filter(|c| c.is_whitespace()) {
                    *j += c.len_utf8();
                }
            };
            skip(&mut j);
            if !r[j..].starts_with('=') {
                return syn(a0 + j, format!("attribute {name} without value"));
            }
            j += 1;
            skip(&mut j);
            let Some(q) = r[j..].chars().next().filter(|c| *c == '"' || *c == '\'') else {
                return syn(a0 + j, "unquoted attribute value");
            };
            let vstart = j + 1;
            let Some(vlen) = r[vstart..].find(q) else { return syn(a0 + j, "unterminated attribute value") };
            let value = decode(&r[vstart..vstart + vlen]);
            let end = vstart + vlen + 1;
            el.attrs.push(Attr { name, value, raw: Some(r[..end].to_string()) });
            self.i += end;
        }
        let name = el.name.clone();
        let (kids, end_ws) = self.content_end(Some(&name))?;
        el.children = kids;
        el.end_ws = end_ws;
        Ok(el)
    }
}

/// Decode the five predefined entities and numeric character references.
pub fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(k) = rest.find('&') {
        out.push_str(&rest[..k]);
        let r = &rest[k..];
        let Some(semi) = r.find(';').filter(|&p| p < 12) else {
            out.push('&');
            rest = &r[1..];
            continue;
        };
        let ent = &r[1..semi];
        let ch = match ent {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &r[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &r[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn escape_attr(s: &str) -> String {
    escape_text(s).replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_odd_spellings() {
        let src = "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n\r\n<!-- c -->\r\n<A  x = 'a&amp;b'\ty=\"2\" >\r\n\t<b/>\n  <c />  <d value=\"0x00FFFFFF\" /><e>t &lt; u &#65;</e >\r\n<![CDATA[ <x> ]]></A>\r\n";
        let d = Document::parse(src).unwrap();
        assert_eq!(d.to_string(), src);
        assert_eq!(d.root().attr("x"), Some("a&b"));
        assert_eq!(d.root().child("e").unwrap().text(), "t < u A");
        assert_eq!(d.newline(), "\r\n");
    }

    #[test]
    fn edits_render_minimally() {
        let mut d = Document::parse("<r>\n  <a />\n  <b value=\"1\" />\n  <c>x</c>\n</r>").unwrap();
        let r = d.root_mut();
        r.child_mut("a").unwrap().set_text("hello");
        r.child_mut("b").unwrap().set_attr("value", "2");
        r.child_mut("c").unwrap().set_text("");
        r.insert_element_after(Some("b"), Element::with_value("n", "3"), "\n");
        assert_eq!(d.to_string(), "<r>\n  <a>hello</a>\n  <b value=\"2\" />\n  <n value=\"3\" />\n  <c />\n</r>");
        // unchanged set keeps raw
        let mut d = Document::parse("<r><a value='1' /></r>").unwrap();
        d.root_mut().child_mut("a").unwrap().set_attr("value", "1");
        assert_eq!(d.to_string(), "<r><a value='1' /></r>");
    }

    #[test]
    fn errors() {
        assert!(Document::parse("<a><b></a>").is_err());
        assert!(Document::parse("<a></a><b/>").is_err());
        assert!(Document::parse("<a x=1/>").is_err());
    }
}
