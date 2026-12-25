//! Tolerant XML reader.
//!
//! The game's own reader is not a strict XML parser (one source measured 202 of 212
//! malformed metas loading), so this one never stops at the first fault. It builds the tree it
//! can, keeps the position of everything, and lists what a strict parser would reject, split
//! into two classes:
//!
//! - [`Class::Tree`]: the element tree itself is damaged (mismatched, unclosed or half-written
//!   tags). The measured rejections were all of this kind.
//! - [`Class::Loose`]: not clean XML, but the tree is intact (`----` comments, a bare `&`, text
//!   before `<?xml` or after the root). The game is known to load nearly all of these.
//!
//! Input is untrusted: size, nesting, node and problem counts are capped, entities are never
//! expanded beyond the five built-in ones and character references, a DOCTYPE is skipped, and
//! nothing is ever fetched. The parser uses its own stack, so nesting cannot overflow ours.

use std::borrow::Cow;

/// Largest file that is read (the biggest base-game meta is about 10 MB).
pub const MAX_BYTES: usize = 64 << 20;
/// Deepest nesting (the game's own files stay below 20).
pub const MAX_DEPTH: usize = 200;
/// Most elements in one file.
pub const MAX_NODES: usize = 4_000_000;
/// Problems kept per file (the first one matters most; the rest are often its echo).
pub const MAX_PROBLEMS: usize = 100;

const NONE: u32 = u32::MAX;

/// Byte range in the decoded text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    fn new(a: usize, b: usize) -> Span {
        Span { start: a as u32, end: b as u32 }
    }
    pub fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);

#[derive(Debug, Clone, Copy)]
struct Attr {
    name: Span,
    value: Span,
}

#[derive(Debug, Clone)]
struct Node {
    name: Span,
    /// The whole start tag, `<` to `>`.
    open: Span,
    /// The end tag; empty at the content end when there is none.
    close: Span,
    self_closing: bool,
    parent: u32,
    first_child: u32,
    last_child: u32,
    next: u32,
    attrs: (u32, u32),
    text: (u32, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Tree,
    Loose,
}

/// What a strict parser would reject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProblemKind {
    /// `</b>` while `<a>` is open.
    Mismatched { expected: String, found: String, opened: u32 },
    /// `</b>` with no open `<b>`.
    StrayClose(String),
    Unclosed { name: String, opened: u32 },
    /// A tag, comment or CDATA block that the file ends in, or `<` inside a tag.
    Unterminated(&'static str),
    /// `<` that starts no tag (`<<`, `< name`).
    BadTag,
    NoRoot,
    /// Nesting or element limit reached: the rest was not read.
    Limit(&'static str),
    DashesInComment,
    BareAmp,
    UnknownEntity(String),
    /// Text or a blank before `<?xml`.
    BeforeDeclaration,
    /// Text before the root element.
    BeforeRoot,
    /// Anything but comments after the root element.
    AfterRoot(String),
    UnquotedAttr(String),
    AttrWithoutValue(String),
    DuplicateAttr(String),
    NoSpaceBetweenAttrs,
    LessThanInAttr,
    ControlChar(u32),
}

impl ProblemKind {
    pub fn class(&self) -> Class {
        use ProblemKind::*;
        match self {
            Mismatched { .. } | StrayClose(_) | Unclosed { .. } | Unterminated(_) | BadTag | NoRoot | Limit(_) => Class::Tree,
            _ => Class::Loose,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub kind: ProblemKind,
    pub at: u32,
}

/// A parsed file.
#[derive(Debug, Clone)]
pub struct Doc {
    pub src: String,
    nodes: Vec<Node>,
    attrs: Vec<Attr>,
    /// Text runs: span + index of the next run of the same node.
    runs: Vec<(Span, u32)>,
    lines: Vec<u32>,
    root: u32,
    pub problems: Vec<Problem>,
    /// Problems beyond [`MAX_PROBLEMS`].
    pub more_problems: usize,
}

fn is_name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b':' || c >= 0x80
}
fn is_name(c: u8) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == b'-' || c == b'.'
}
fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

struct Parser<'a> {
    s: &'a [u8],
    pos: usize,
    nodes: Vec<Node>,
    attrs: Vec<Attr>,
    runs: Vec<(Span, u32)>,
    stack: Vec<u32>,
    root: u32,
    problems: Vec<Problem>,
    more: usize,
    after_root_reported: bool,
}

/// Parse decoded text. Never fails, never panics.
pub fn parse(src: String) -> Doc {
    let mut lines = vec![0u32];
    lines.extend(src.bytes().enumerate().filter(|(_, c)| *c == b'\n').map(|(i, _)| i as u32 + 1));
    let mut p = Parser { s: src.as_bytes(), pos: 0, nodes: Vec::new(), attrs: Vec::new(), runs: Vec::new(), stack: Vec::new(), root: NONE, problems: Vec::new(), more: 0, after_root_reported: false };
    if src.len() > MAX_BYTES {
        p.problem(ProblemKind::Limit("size"), 0);
    } else {
        p.run();
    }
    let Parser { nodes, attrs, runs, root, mut problems, more, .. } = p;
    problems.sort_by_key(|p| p.at);
    Doc { nodes, attrs, runs, lines, root, problems, more_problems: more, src }
}

impl Parser<'_> {
    fn problem(&mut self, kind: ProblemKind, at: usize) {
        // a tree problem is never pushed out by a pile of harmless ones
        if self.problems.len() < MAX_PROBLEMS || (kind.class() == Class::Tree && self.problems.len() < 2 * MAX_PROBLEMS) {
            self.problems.push(Problem { kind, at: at as u32 });
        } else {
            self.more += 1;
        }
    }
    fn name_at(&self, s: Span) -> String {
        String::from_utf8_lossy(&self.s[s.range()]).chars().take(80).collect()
    }
    fn find(&self, from: usize, pat: &[u8]) -> Option<usize> {
        let first = pat[0];
        let mut i = from;
        while i + pat.len() <= self.s.len() {
            if self.s[i] == first && &self.s[i..i + pat.len()] == pat {
                return Some(i);
            }
            i += 1;
        }
        None
    }
    fn starts(&self, pat: &[u8]) -> bool {
        self.s[self.pos..].starts_with(pat)
    }

    fn run(&mut self) {
        while self.pos < self.s.len() {
            let ok = if self.s[self.pos] == b'<' { self.markup() } else { self.text() };
            if !ok {
                break;
            }
        }
        let end = self.s.len();
        while let Some(n) = self.stack.pop() {
            let node = &mut self.nodes[n as usize];
            node.close = Span::new(end, end);
            let (name, opened) = (node.name, node.open.start);
            let name = self.name_at(name);
            self.problem(ProblemKind::Unclosed { name, opened }, opened as usize);
        }
        if self.root == NONE {
            self.problem(ProblemKind::NoRoot, 0);
        }
    }

    fn after_root(&mut self, at: usize, what: String) {
        if !self.after_root_reported {
            self.after_root_reported = true;
            self.problem(ProblemKind::AfterRoot(what), at);
        }
    }

    fn text(&mut self) -> bool {
        let start = self.pos;
        while self.pos < self.s.len() && self.s[self.pos] != b'<' {
            self.pos += 1;
        }
        let end = self.pos;
        let raw = &self.s[start..end];
        let Some(first) = raw.iter().position(|c| !is_ws(*c)) else { return true };
        match self.stack.last() {
            Some(&n) => {
                self.push_run(n, Span::new(start, end));
                self.check_chars(start, end);
            }
            None if self.root == NONE => self.problem(ProblemKind::BeforeRoot, start + first),
            None => self.after_root(start + first, "text".into()),
        }
        true
    }

    fn push_run(&mut self, n: u32, span: Span) {
        let r = self.runs.len() as u32;
        self.runs.push((span, NONE));
        let t = &mut self.nodes[n as usize].text;
        if t.0 == NONE {
            *t = (r, r);
        } else {
            let last = t.1;
            t.1 = r;
            self.runs[last as usize].1 = r;
        }
    }

    /// `&` and control characters in text or an attribute value.
    fn check_chars(&mut self, start: usize, end: usize) {
        let mut i = start;
        while i < end {
            let c = self.s[i];
            if c == b'&' {
                let rest = &self.s[i + 1..end];
                let semi = rest.iter().take(32).position(|c| *c == b';');
                match semi {
                    Some(k) if k > 0 && rest[..k].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'#') => {
                        let name = &rest[..k];
                        if name[0] != b'#' && !matches!(name, b"lt" | b"gt" | b"amp" | b"quot" | b"apos") {
                            let name = String::from_utf8_lossy(name).into_owned();
                            self.problem(ProblemKind::UnknownEntity(name), i);
                        } else if name[0] == b'#' && char_ref(name).is_none() {
                            self.problem(ProblemKind::BareAmp, i);
                        }
                        i += k + 1;
                    }
                    _ => self.problem(ProblemKind::BareAmp, i),
                }
            } else if c < 0x20 && !is_ws(c) {
                self.problem(ProblemKind::ControlChar(c as u32), i);
            }
            i += 1;
        }
    }

    fn markup(&mut self) -> bool {
        let at = self.pos;
        if self.starts(b"<!--") {
            match self.find(at + 4, b"-->") {
                Some(e) => {
                    if self.s[at + 4..e].windows(2).any(|w| w == b"--") || (e > at + 4 && self.s[e - 1] == b'-') {
                        self.problem(ProblemKind::DashesInComment, at);
                    }
                    self.pos = e + 3;
                }
                None => {
                    self.problem(ProblemKind::Unterminated("comment"), at);
                    self.pos = self.s.len();
                }
            }
            return true;
        }
        if self.starts(b"<![CDATA[") {
            let (end, next) = match self.find(at + 9, b"]]>") {
                Some(e) => (e, e + 3),
                None => {
                    self.problem(ProblemKind::Unterminated("CDATA block"), at);
                    (self.s.len(), self.s.len())
                }
            };
            if let Some(&n) = self.stack.last() {
                self.push_run(n, Span::new(at + 9, end));
            }
            self.pos = next;
            return true;
        }
        if self.starts(b"<?") {
            if self.starts(b"<?xml") && self.s.get(at + 5).is_some_and(|c| is_ws(*c)) && at != 0 {
                self.problem(ProblemKind::BeforeDeclaration, 0);
                // the text in front was reported as "before the root": same fault, keep one
                self.problems.retain(|p| p.kind != ProblemKind::BeforeRoot);
            }
            match self.find(at + 2, b"?>") {
                Some(e) => self.pos = e + 2,
                None => {
                    self.problem(ProblemKind::Unterminated("<? ... ?> line"), at);
                    self.pos = self.s.len();
                }
            }
            return true;
        }
        if self.starts(b"<!") {
            // DOCTYPE: skipped whole, entity definitions included
            let mut depth = 0i32;
            let mut i = at + 2;
            while i < self.s.len() {
                match self.s[i] {
                    b'[' => depth += 1,
                    b']' => depth -= 1,
                    b'>' if depth <= 0 => break,
                    _ => {}
                }
                i += 1;
            }
            if i >= self.s.len() {
                self.problem(ProblemKind::Unterminated("<! ... > block"), at);
            }
            self.pos = (i + 1).min(self.s.len());
            return true;
        }
        if self.starts(b"</") {
            self.close_tag(at);
            return true;
        }
        if self.s.get(at + 1).is_some_and(|c| is_name_start(*c)) {
            return self.open_tag(at);
        }
        self.problem(ProblemKind::BadTag, at);
        self.pos = at + 1;
        true
    }

    fn close_tag(&mut self, at: usize) {
        let mut i = at + 2;
        while i < self.s.len() && is_ws(self.s[i]) {
            i += 1;
        }
        let ns = i;
        while i < self.s.len() && is_name(self.s[i]) {
            i += 1;
        }
        let name = Span::new(ns, i);
        if ns == i || ns != at + 2 {
            self.problem(ProblemKind::BadTag, at);
        }
        while i < self.s.len() && self.s[i] != b'>' && self.s[i] != b'<' {
            i += 1;
        }
        if self.s.get(i) == Some(&b'>') {
            i += 1;
        } else {
            self.problem(ProblemKind::Unterminated("closing tag"), at);
        }
        self.pos = i;
        let close = Span::new(at, i);
        let text = &self.s[name.range()];
        // the open element this closes: the innermost with that name, else the innermost whose
        // name differs only in case
        let same = |n: &u32| &self.s[self.nodes[*n as usize].name.range()] == text;
        let near = |n: &u32| self.s[self.nodes[*n as usize].name.range()].eq_ignore_ascii_case(text);
        let hit = self.stack.iter().rposition(same).or_else(|| self.stack.last().filter(|n| near(n)).map(|_| self.stack.len() - 1));
        let found = self.name_at(name);
        match hit {
            Some(k) if k + 1 == self.stack.len() && same(&self.stack[k]) => {
                self.nodes[self.stack[k] as usize].close = close;
                self.stack.pop();
            }
            Some(k) => {
                let top = &self.nodes[*self.stack.last().unwrap() as usize];
                let (tn, opened) = (top.name, top.open.start);
                let expected = self.name_at(tn);
                self.problem(ProblemKind::Mismatched { expected, found, opened }, at);
                for n in self.stack.split_off(k).into_iter().rev() {
                    self.nodes[n as usize].close = Span::new(at, at);
                }
            }
            None => match self.stack.last() {
                None if self.root != NONE => self.after_root(at, format!("</{found}>")),
                None => self.problem(ProblemKind::StrayClose(found), at),
                Some(&t) => {
                    // `<a>..</b>` with no `b` open. If the next closing tag is not `</a>`, this
                    // one was most likely meant to be it (a misspelled closing tag).
                    let (tn, opened) = (self.nodes[t as usize].name, self.nodes[t as usize].open.start);
                    let expected = self.name_at(tn);
                    if self.next_close_is(i, tn) {
                        self.problem(ProblemKind::StrayClose(found), at);
                    } else {
                        self.problem(ProblemKind::Mismatched { expected, found, opened }, at);
                        self.nodes[t as usize].close = close;
                        self.stack.pop();
                    }
                }
            },
        }
    }

    fn next_close_is(&self, from: usize, name: Span) -> bool {
        // bounded look-ahead: only the very next piece of markup counts
        let limit = (from + 4096).min(self.s.len());
        let Some(k) = self.s[from..limit].iter().position(|c| *c == b'<') else { return false };
        let rest = &self.s[from + k..];
        let n = &self.s[name.range()];
        rest.starts_with(b"</") && rest[2..].starts_with(n) && rest.get(2 + n.len()).is_none_or(|c| !is_name(*c))
    }

    fn open_tag(&mut self, at: usize) -> bool {
        let mut i = at + 1;
        while i < self.s.len() && is_name(self.s[i]) {
            i += 1;
        }
        let name = Span::new(at + 1, i);
        let a0 = self.attrs.len();
        let mut self_closing = false;
        loop {
            let ws = i;
            while i < self.s.len() && is_ws(self.s[i]) {
                i += 1;
            }
            match self.s.get(i) {
                None => {
                    self.problem(ProblemKind::Unterminated("tag"), at);
                    break;
                }
                Some(b'>') => {
                    i += 1;
                    break;
                }
                Some(b'<') => {
                    self.problem(ProblemKind::Unterminated("tag"), at);
                    break;
                }
                Some(b'/') if self.s.get(i + 1) == Some(&b'>') => {
                    self_closing = true;
                    i += 2;
                    break;
                }
                Some(c) if is_name_start(*c) => {
                    if ws == i {
                        self.problem(ProblemKind::NoSpaceBetweenAttrs, i);
                    }
                    i = self.attribute(i, a0);
                }
                Some(_) => {
                    self.problem(ProblemKind::BadTag, i);
                    // skip the odd character (a whole UTF-8 sequence)
                    i += 1;
                    while i < self.s.len() && self.s[i] & 0xC0 == 0x80 {
                        i += 1;
                    }
                }
            }
        }
        self.pos = i;
        let open = Span::new(at, i);
        if self.stack.is_empty() && self.root != NONE {
            // a second root: read on for its closing tags, but keep it out of the tree
            let what = format!("<{}>", self.name_at(name));
            self.after_root(at, what);
            return true;
        }
        if self.nodes.len() >= MAX_NODES {
            self.problem(ProblemKind::Limit("element count"), at);
            return false;
        }
        if self.stack.len() >= MAX_DEPTH {
            self.problem(ProblemKind::Limit("nesting"), at);
            return false;
        }
        let id = self.nodes.len() as u32;
        let parent = self.stack.last().copied().unwrap_or(NONE);
        self.nodes.push(Node {
            name,
            open,
            close: Span::new(i, i),
            self_closing,
            parent,
            first_child: NONE,
            last_child: NONE,
            next: NONE,
            attrs: (a0 as u32, self.attrs.len() as u32),
            text: (NONE, NONE),
        });
        if parent == NONE {
            self.root = id;
        } else {
            let p = &mut self.nodes[parent as usize];
            let last = p.last_child;
            p.last_child = id;
            if last == NONE {
                p.first_child = id;
            } else {
                self.nodes[last as usize].next = id;
            }
        }
        if !self_closing {
            self.stack.push(id);
        }
        true
    }

    fn attribute(&mut self, start: usize, a0: usize) -> usize {
        let mut i = start;
        while i < self.s.len() && is_name(self.s[i]) {
            i += 1;
        }
        let name = Span::new(start, i);
        let mut j = i;
        while j < self.s.len() && is_ws(self.s[j]) {
            j += 1;
        }
        let value;
        if self.s.get(j) != Some(&b'=') {
            let n = self.name_at(name);
            self.problem(ProblemKind::AttrWithoutValue(n), start);
            value = Span::new(i, i);
        } else {
            j += 1;
            while j < self.s.len() && is_ws(self.s[j]) {
                j += 1;
            }
            match self.s.get(j) {
                Some(&q @ (b'"' | b'\'')) => {
                    let v = j + 1;
                    let mut e = v;
                    while e < self.s.len() && self.s[e] != q {
                        e += 1;
                    }
                    if e >= self.s.len() {
                        // no closing quote: give up on this tag at the next `>` or line end
                        self.problem(ProblemKind::Unterminated("quoted value"), j);
                        e = v;
                        while e < self.s.len() && !matches!(self.s[e], b'>' | b'\n' | b'<') {
                            e += 1;
                        }
                        i = e;
                    } else {
                        i = e + 1;
                    }
                    if self.s[v..e].contains(&b'<') {
                        self.problem(ProblemKind::LessThanInAttr, v);
                    }
                    self.check_chars(v, e);
                    value = Span::new(v, e);
                }
                _ => {
                    let v = j;
                    while j < self.s.len() && !is_ws(self.s[j]) && !matches!(self.s[j], b'>' | b'<') && !(self.s[j] == b'/' && self.s.get(j + 1) == Some(&b'>')) {
                        j += 1;
                    }
                    let n = self.name_at(name);
                    self.problem(ProblemKind::UnquotedAttr(n), start);
                    value = Span::new(v, j);
                    i = j;
                }
            }
        }
        // only the first few attributes are compared: hostile files can hold a million
        if self.attrs[a0..].iter().take(64).any(|a| self.s[a.name.range()] == self.s[name.range()]) {
            let n = self.name_at(name);
            self.problem(ProblemKind::DuplicateAttr(n), start);
        } else {
            self.attrs.push(Attr { name, value });
        }
        i
    }
}

fn char_ref(name: &[u8]) -> Option<char> {
    let s = std::str::from_utf8(name.strip_prefix(b"#")?).ok()?;
    let v = match s.strip_prefix(['x', 'X']) {
        Some(h) => u32::from_str_radix(h, 16).ok()?,
        None => s.parse().ok()?,
    };
    char::from_u32(v).filter(|c| *c != '\0')
}

/// Decode the built-in entities and character references; anything else stays as written.
pub fn unescape(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(k) = rest.find('&') {
        out.push_str(&rest[..k]);
        rest = &rest[k..];
        let end = rest.bytes().take(34).position(|c| c == b';');
        let c = end.and_then(|e| match &rest[1..e] {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => char_ref(n.as_bytes()),
        });
        match (c, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

impl Doc {
    pub fn root(&self) -> Option<NodeId> {
        (self.root != NONE).then_some(NodeId(self.root))
    }
    pub fn len(&self) -> usize {
        self.nodes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
    fn n(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }
    pub fn name(&self, id: NodeId) -> &str {
        &self.src[self.n(id).name.range()]
    }
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        let p = self.n(id).parent;
        (p != NONE).then_some(NodeId(p))
    }
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let mut c = self.n(id).first_child;
        std::iter::from_fn(move || {
            (c != NONE).then(|| {
                let r = NodeId(c);
                c = self.nodes[c as usize].next;
                r
            })
        })
    }
    /// First child with that name.
    pub fn child(&self, id: NodeId, name: &str) -> Option<NodeId> {
        self.children(id).find(|c| self.name(*c) == name)
    }
    /// Children that are list items (`Item`, or the `item` some game files use).
    pub fn items(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.children(id).filter(|c| self.name(*c).eq_ignore_ascii_case("item"))
    }
    /// Items of a list below the root: `list("InitDatas")`.
    pub fn list(&self, name: &str) -> Vec<NodeId> {
        self.root().and_then(|r| self.child(r, name)).map(|l| self.items(l).collect()).unwrap_or_default()
    }
    /// Every element in document order.
    pub fn all(&self) -> impl Iterator<Item = NodeId> {
        (0..self.nodes.len() as u32).map(NodeId)
    }
    pub fn attr(&self, id: NodeId, name: &str) -> Option<Cow<'_, str>> {
        self.attr_span(id, name).map(|s| unescape(&self.src[s.range()]))
    }
    /// Position of an attribute's value, without the quotes.
    pub fn attr_span(&self, id: NodeId, name: &str) -> Option<Span> {
        self.raw_attrs(id).iter().find(|a| &self.src[a.name.range()] == name).map(|a| a.value)
    }
    fn raw_attrs(&self, id: NodeId) -> &[Attr] {
        let (a, b) = self.n(id).attrs;
        &self.attrs[a as usize..b as usize]
    }
    /// (name, value, offset of the name).
    pub fn attrs(&self, id: NodeId) -> impl Iterator<Item = (&str, Cow<'_, str>, u32)> + '_ {
        self.raw_attrs(id).iter().map(|a| (&self.src[a.name.range()], unescape(&self.src[a.value.range()]), a.name.start))
    }
    /// Direct text, comments and child elements left out, trimmed.
    pub fn text(&self, id: NodeId) -> Cow<'_, str> {
        let mut r = self.n(id).text.0;
        if r == NONE {
            return Cow::Borrowed("");
        }
        let (span, next) = self.runs[r as usize];
        if next == NONE {
            let t = unescape(&self.src[span.range()]);
            return match t {
                Cow::Borrowed(s) => Cow::Borrowed(s.trim()),
                Cow::Owned(s) => Cow::Owned(s.trim().to_string()),
            };
        }
        let mut out = String::new();
        while r != NONE {
            let (span, next) = self.runs[r as usize];
            out.push_str(&unescape(&self.src[span.range()]));
            r = next;
        }
        Cow::Owned(out.trim().to_string())
    }
    /// Text of a child element.
    pub fn child_text(&self, id: NodeId, name: &str) -> Option<Cow<'_, str>> {
        self.child(id, name).map(|c| self.text(c))
    }
    /// `value="..."` of a child element.
    pub fn child_value(&self, id: NodeId, name: &str) -> Option<Cow<'_, str>> {
        self.child(id, name).and_then(|c| self.attr(c, "value"))
    }
    /// Whole start tag.
    pub fn open_span(&self, id: NodeId) -> Span {
        self.n(id).open
    }
    pub fn is_self_closing(&self, id: NodeId) -> bool {
        self.n(id).self_closing
    }
    /// Between the start tag and the end tag.
    pub fn inner_span(&self, id: NodeId) -> Span {
        let n = self.n(id);
        Span { start: n.open.end, end: n.close.start.max(n.open.end) }
    }
    /// Start tag to end tag, both included.
    pub fn outer_span(&self, id: NodeId) -> Span {
        let n = self.n(id);
        Span { start: n.open.start, end: n.close.end.max(n.open.end) }
    }
    pub fn at(&self, id: NodeId) -> u32 {
        self.n(id).open.start
    }
    /// Line and column (both from 1; the column counts characters).
    pub fn pos(&self, at: u32) -> (u32, u32) {
        let l = self.lines.partition_point(|s| *s <= at) - 1;
        let start = self.lines[l] as usize;
        let mut at = (at as usize).min(self.src.len());
        while !self.src.is_char_boundary(at) {
            at -= 1;
        }
        // hostile files can be one 64 MB line: count characters only for sane lengths
        let col = if at - start > 100_000 { at - start } else { self.src[start..at].chars().count() };
        (l as u32 + 1, col as u32 + 1)
    }
    pub fn tree_ok(&self) -> bool {
        !self.problems.iter().any(|p| p.kind.class() == Class::Tree)
    }
}

#[cfg(test)]
mod tests {
    use super::ProblemKind::*;
    use super::*;

    fn kinds(s: &str) -> Vec<ProblemKind> {
        parse(s.to_string()).problems.into_iter().map(|p| p.kind).collect()
    }

    #[test]
    fn clean_file() {
        let d = parse("<?xml version=\"1.0\"?>\r\n<!-- c -->\r\n<A>\r\n  <B x='1' y=\"a&amp;b\">t &lt; u<!-- c --> v</B>\r\n  <C/>\r\n</A>\r\n".into());
        assert!(d.problems.is_empty(), "{:?}", d.problems);
        let a = d.root().unwrap();
        let b = d.child(a, "B").unwrap();
        assert_eq!(d.text(b), "t < u v");
        assert_eq!(d.attr(b, "y").unwrap(), "a&b");
        assert_eq!(d.pos(d.at(b)), (4, 3));
        assert_eq!(d.children(a).count(), 2);
        assert!(d.is_self_closing(d.child(a, "C").unwrap()));
        assert_eq!(&d.src[d.outer_span(b).range()], "<B x='1' y=\"a&amp;b\">t &lt; u<!-- c --> v</B>");
    }

    #[test]
    fn loose_faults_keep_the_tree() {
        for (s, want) in [
            ("junk<?xml version=\"1.0\"?><A/>", BeforeDeclaration),
            ("junk<A/>", BeforeRoot),
            ("<A/>junk", AfterRoot("text".into())),
            ("<A></A></Item>", AfterRoot("</Item>".into())),
            ("<A/><B>x</B>", AfterRoot("<B>".into())),
            ("<A><!---- x ----></A>", DashesInComment),
            ("<A>R&D</A>", BareAmp),
            ("<A>&nbsp;</A>", UnknownEntity("nbsp".into())),
            ("<A v=1 />", UnquotedAttr("v".into())),
            ("<A v />", AttrWithoutValue("v".into())),
            ("<A v=\"1\" v=\"2\"/>", DuplicateAttr("v".into())),
            ("<A v=\"1\"w=\"2\"/>", NoSpaceBetweenAttrs),
            ("<A v=\"<\"/>", LessThanInAttr),
            ("<A>\u{1}</A>", ControlChar(1)),
        ] {
            let d = parse(s.into());
            assert_eq!(kinds(s), vec![want], "{s}");
            assert!(d.tree_ok(), "{s}");
            assert_eq!(d.name(d.root().unwrap()), "A");
        }
        assert_eq!(parse("<A v=\"1\" v=\"2\"/>".into()).attr(NodeId(0), "v").unwrap(), "1");
    }

    #[test]
    fn tree_faults_recover() {
        // one unclosed element: the outer list goes on
        let d = parse("<A><Item><x>1</Item><Item><x>2</x></Item></A>".into());
        assert_eq!(d.problems.len(), 1);
        assert_eq!(d.problems[0].kind, Mismatched { expected: "x".into(), found: "Item".into(), opened: 9 });
        assert_eq!(d.items(d.root().unwrap()).count(), 2);
        // misspelled closing tag closes its element
        let d = parse("<A><b>1</bb><c>2</c></A>".into());
        assert_eq!(d.problems.len(), 1);
        assert_eq!(d.children(d.root().unwrap()).count(), 2);
        // one closing tag too many inside the root
        let d = parse("<A><I>1</I></X></A>".into());
        assert_eq!(d.problems.iter().map(|p| p.kind.clone()).collect::<Vec<_>>(), vec![StrayClose("X".into())]);
        assert!(!d.tree_ok());
        assert!(matches!(kinds("<A><b>").as_slice(), [Unclosed { .. }, Unclosed { .. }]));
        assert_eq!(kinds("<A><b x=\"1\" <c/></b></A>"), vec![Unterminated("tag")]);
        assert_eq!(kinds("<A><<b/></A>"), vec![BadTag]);
        assert_eq!(kinds(""), vec![NoRoot]);
        assert_eq!(kinds("<A></a>").len(), 1);
    }

    #[test]
    fn no_entity_expansion_and_doctype_skipped() {
        let d = parse("<!DOCTYPE A [<!ENTITY x \"boom\"><!ENTITY y SYSTEM \"file:///c:/x\">]><A>&x;&y;&#65;</A>".into());
        assert_eq!(d.text(d.root().unwrap()), "&x;&y;A");
    }

    #[test]
    fn limits() {
        let deep = "<a>".repeat(100_000);
        let d = parse(deep);
        assert!(d.problems.iter().any(|p| p.kind == Limit("nesting")));
        assert!(d.len() <= MAX_DEPTH);
        let amps = format!("<a>{}</b>", "&".repeat(50_000));
        let d = parse(amps);
        assert!(d.more_problems > 40_000);
        assert!(!d.tree_ok(), "a tree fault is kept behind many loose ones");
    }

    /// Every prefix of a file, and files with random bytes dropped in, parse without a panic and
    /// in reasonable time; every position maps to a line.
    #[test]
    fn hostile_input() {
        let base = "\u{feff}<?xml version=\"1.0\"?><!DOCTYPE a [ ]>\n<A é=\"ü\"><!-- - --><Item type='x'><n value=\"1.0\"/>text &amp; &#x41; <![CDATA[<x>]]></Item>\n<b>é</b></A>\n";
        let check = |s: String| {
            let d = parse(s);
            for p in &d.problems {
                d.pos(p.at);
            }
            for n in d.all() {
                let _ = (d.name(n).len(), d.text(n).len(), d.pos(d.at(n)), d.outer_span(n), d.inner_span(n));
                for (a, v, _) in d.attrs(n) {
                    let _ = a.len() + v.len();
                }
            }
        };
        for i in 0..=base.len() {
            check(String::from_utf8_lossy(&base.as_bytes()[..i]).into_owned());
            check(String::from_utf8_lossy(&base.as_bytes()[i..]).into_owned());
        }
        let mut seed = 0x9E37_79B9u32;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize
        };
        let bits: Vec<char> = "<>/\"'=&;!-[]?# \n\u{0}éaI".chars().collect();
        for _ in 0..20_000 {
            let mut c: Vec<char> = base.chars().collect();
            for _ in 0..1 + rnd() % 6 {
                let i = rnd() % c.len();
                match rnd() % 3 {
                    0 => c[i] = bits[rnd() % bits.len()],
                    1 => c.insert(i, bits[rnd() % bits.len()]),
                    _ => {
                        c.remove(i);
                    }
                }
            }
            check(c.into_iter().collect());
        }
        for _ in 0..2_000 {
            check((0..rnd() % 200).map(|_| bits[rnd() % bits.len()]).collect());
        }
    }
}
