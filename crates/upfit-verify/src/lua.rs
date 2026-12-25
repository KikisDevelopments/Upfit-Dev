//! Reads the literal parts of Lua config files WITHOUT running them: manifests
//! (`fxmanifest.lua`), ULC configs (`return { ... }`), ELS-FiveM's `vcf.lua`.
//!
//! Lua files can hold loops and variables; those parts come back as [`Val::Dynamic`] and the
//! checks say "could not work out" instead of guessing. A syntax error is only reported where
//! no Lua could accept the text (an unfinished string or table, two values with no comma).

const MAX_DEPTH: usize = 60;
const MAX_TOKENS: usize = 2_000_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Nil,
    Bool(bool),
    Num(f64),
    Str(String),
    Table(Vec<Field>),
    /// Anything that needs Lua to run.
    Dynamic,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// `None` = a list entry.
    pub key: Option<String>,
    pub val: Val,
    pub at: u32,
}

impl Val {
    pub fn get(&self, key: &str) -> Option<&Val> {
        self.field(key).map(|f| &f.val)
    }
    pub fn field(&self, key: &str) -> Option<&Field> {
        match self {
            Val::Table(f) => f.iter().rev().find(|f| f.key.as_deref() == Some(key)),
            _ => None,
        }
    }
    pub fn list(&self) -> Vec<&Field> {
        match self {
            Val::Table(f) => f.iter().filter(|f| f.key.is_none()).collect(),
            _ => Vec::new(),
        }
    }
    pub fn is_dynamic(&self) -> bool {
        match self {
            Val::Dynamic => true,
            Val::Table(f) => f.iter().any(|f| f.val.is_dynamic()),
            _ => false,
        }
    }
    pub fn truthy(&self) -> bool {
        !matches!(self, Val::Nil | Val::Bool(false))
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            Val::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn num(&self) -> Option<f64> {
        match self {
            Val::Num(n) => Some(*n),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SyntaxError {
    pub at: u32,
    pub what: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Name(String),
    Str(String),
    Num(f64),
    Op(char),
    /// `..`, `==` and friends: never part of a literal.
    Other,
}

fn lex(s: &str) -> Result<Vec<(Tok, u32)>, SyntaxError> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    // `[[`, `[=[` at i -> (content start, closing pattern)
    let long = |i: usize| -> Option<(usize, String)> {
        if b.get(i) != Some(&b'[') {
            return None;
        }
        let eq = b[i + 1..].iter().take_while(|c| **c == b'=').count();
        (b.get(i + 1 + eq) == Some(&b'[')).then(|| (i + 2 + eq, format!("]{}]", "=".repeat(eq))))
    };
    while i < b.len() {
        if out.len() > MAX_TOKENS {
            return Ok(out);
        }
        let c = b[i];
        let at = i as u32;
        if c.is_ascii_whitespace() || c >= 0x80 {
            i += 1;
        } else if b[i..].starts_with(b"--") {
            if let Some((start, close)) = long(i + 2) {
                match s.get(start..).and_then(|r| r.find(&close)) {
                    Some(e) => i = start + e + close.len(),
                    None => return Err(SyntaxError { at, what: "a --[[ comment that never ends" }),
                }
            } else {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
        } else if let Some((start, close)) = long(i) {
            match s.get(start..).and_then(|r| r.find(&close)) {
                Some(e) => {
                    out.push((Tok::Str(s[start..start + e].to_string()), at));
                    i = start + e + close.len();
                }
                None => return Err(SyntaxError { at, what: "a [[ text that never ends" }),
            }
        } else if c == b'"' || c == b'\'' {
            let mut v = Vec::new();
            i += 1;
            loop {
                match b.get(i) {
                    None | Some(b'\n') => return Err(SyntaxError { at, what: "a text whose closing quote is missing" }),
                    Some(q) if *q == c => break,
                    Some(b'\\') => {
                        i += 1;
                        match b.get(i) {
                            Some(b'n') => v.push(b'\n'),
                            Some(b't') => v.push(b'\t'),
                            Some(o) => v.push(*o),
                            None => {}
                        }
                        i += 1;
                    }
                    Some(o) => {
                        v.push(*o);
                        i += 1;
                    }
                }
            }
            i += 1;
            out.push((Tok::Str(String::from_utf8_lossy(&v).into_owned()), at));
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push((Tok::Name(s[st..i].to_string()), at));
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                i += 1;
            }
            let t = &s[st..i];
            let n = match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                Some(h) => i64::from_str_radix(h, 16).ok().map(|v| v as f64),
                None => t.parse().ok(),
            };
            out.push((n.map(Tok::Num).unwrap_or(Tok::Other), at));
        } else if matches!(c, b'.' | b'=' | b'~' | b'<' | b'>' | b'/') && b.get(i + 1).is_some_and(|d| matches!(d, b'.' | b'=')) {
            i += 2;
            out.push((Tok::Other, at));
        } else {
            i += 1;
            out.push((Tok::Op(c as char), at));
        }
    }
    Ok(out)
}

struct P {
    t: Vec<(Tok, u32)>,
    i: usize,
    end: u32,
}

impl P {
    fn new(s: &str) -> Result<P, SyntaxError> {
        Ok(P { t: lex(s)?, i: 0, end: s.len() as u32 })
    }
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i).map(|t| &t.0)
    }
    fn at(&self) -> u32 {
        self.t.get(self.i).map(|t| t.1).unwrap_or(self.end)
    }
    fn op(&mut self, c: char) -> bool {
        let hit = self.peek() == Some(&Tok::Op(c));
        self.i += hit as usize;
        hit
    }

    /// One value. Something that is not a plain literal is skipped up to the next `,` `;` or
    /// closing bracket of this level and becomes [`Val::Dynamic`].
    fn value(&mut self, depth: usize) -> Result<Val, SyntaxError> {
        let start = self.i;
        let v = match self.peek().cloned() {
            Some(Tok::Op('{')) if depth < MAX_DEPTH => self.table(depth)?,
            Some(Tok::Str(s)) => {
                self.i += 1;
                Val::Str(s)
            }
            Some(Tok::Num(n)) => {
                self.i += 1;
                Val::Num(n)
            }
            Some(Tok::Op('-')) if matches!(self.t.get(self.i + 1), Some((Tok::Num(_), _))) => {
                let Some((Tok::Num(n), _)) = self.t.get(self.i + 1) else { unreachable!() };
                let n = -*n;
                self.i += 2;
                Val::Num(n)
            }
            Some(Tok::Name(n)) if matches!(n.as_str(), "true" | "false" | "nil") => {
                self.i += 1;
                match n.as_str() {
                    "true" => Val::Bool(true),
                    "false" => Val::Bool(false),
                    _ => Val::Nil,
                }
            }
            _ => Val::Dynamic,
        };
        match self.peek() {
            None | Some(Tok::Op(',' | ';' | '}' | ')')) if v != Val::Dynamic || self.i > start => Ok(v),
            // a second literal right after the first: a comma is missing
            Some(Tok::Str(_) | Tok::Num(_)) if v != Val::Dynamic && depth > 0 && !matches!(v, Val::Str(_)) => Err(SyntaxError { at: self.at(), what: "a missing comma" }),
            Some(Tok::Str(_) | Tok::Num(_) | Tok::Op('{')) if matches!(v, Val::Str(_)) && depth > 0 => Err(SyntaxError { at: self.at(), what: "a missing comma" }),
            Some(Tok::Op('{')) if matches!(v, Val::Table(_)) && depth > 0 => Err(SyntaxError { at: self.at(), what: "a missing comma" }),
            Some(Tok::Name(_)) if v != Val::Dynamic && depth > 0 && matches!(self.t.get(self.i + 1), Some((Tok::Op('='), _))) => Err(SyntaxError { at: self.at(), what: "a missing comma" }),
            _ if depth == 0 && v != Val::Dynamic => Ok(v),
            _ => {
                self.skip_expr();
                Ok(Val::Dynamic)
            }
        }
    }

    fn skip_expr(&mut self) {
        let mut level = 0i32;
        while let Some(t) = self.peek() {
            match t {
                Tok::Op('{' | '(' | '[') => level += 1,
                Tok::Op('}' | ')' | ']') if level == 0 => return,
                Tok::Op('}' | ')' | ']') => level -= 1,
                Tok::Op(',' | ';') if level == 0 => return,
                // `function ... end` holds commas and `=` of its own
                Tok::Name(n) if n == "function" => {
                    let mut open = 0i32;
                    while let Some(t) = self.peek() {
                        if let Tok::Name(n) = t {
                            match n.as_str() {
                                "function" | "if" | "do" | "repeat" => open += 1,
                                "end" | "until" => open -= 1,
                                _ => {}
                            }
                        }
                        self.i += 1;
                        if open == 0 {
                            break;
                        }
                    }
                    continue;
                }
                _ => {}
            }
            self.i += 1;
        }
    }

    fn table(&mut self, depth: usize) -> Result<Val, SyntaxError> {
        let open = self.at();
        self.i += 1;
        let mut f = Vec::new();
        loop {
            let at = self.at();
            match self.peek().cloned() {
                None => return Err(SyntaxError { at: open, what: "a { that is never closed" }),
                Some(Tok::Op('}')) => {
                    self.i += 1;
                    return Ok(Val::Table(f));
                }
                Some(Tok::Op(',' | ';')) => self.i += 1,
                Some(Tok::Name(n)) if self.t.get(self.i + 1).map(|t| &t.0) == Some(&Tok::Op('=')) => {
                    self.i += 2;
                    f.push(Field { key: Some(n), val: self.value(depth + 1)?, at });
                }
                Some(Tok::Op('[')) => {
                    self.i += 1;
                    let k = match self.peek().cloned() {
                        Some(Tok::Str(s)) => Some(s),
                        Some(Tok::Num(n)) => Some(format!("{n}")),
                        _ => None,
                    };
                    self.i += 1;
                    if k.is_some() && self.op(']') && self.op('=') {
                        f.push(Field { key: k, val: self.value(depth + 1)?, at });
                    } else {
                        self.skip_expr();
                        self.op(']');
                        f.push(Field { key: Some(String::new()), val: Val::Dynamic, at });
                        self.skip_expr();
                    }
                }
                Some(Tok::Op(')' | ']')) => return Err(SyntaxError { at, what: "a bracket that does not fit" }),
                Some(_) => f.push(Field { key: None, val: self.value(depth + 1)?, at }),
            }
        }
    }
}

/// The values after `return` (ULC: `return {..}, {..}`). `None` = no `return` at top level.
pub fn returned(s: &str) -> Result<Option<Vec<Field>>, SyntaxError> {
    let mut p = P::new(s)?;
    let Some(r) = p.t.iter().position(|t| t.0 == Tok::Name("return".into())) else { return Ok(None) };
    p.i = r + 1;
    let mut out = Vec::new();
    loop {
        let at = p.at();
        if p.peek().is_none() {
            break;
        }
        out.push(Field { key: None, val: p.value(0)?, at });
        if !p.op(',') {
            break;
        }
    }
    Ok(Some(out))
}

/// `name = { ... }` at top level.
pub fn assigned(s: &str, name: &str) -> Result<Option<Val>, SyntaxError> {
    let mut p = P::new(s)?;
    let hit = p.t.windows(2).position(|w| w[0].0 == Tok::Name(name.into()) && w[1].0 == Tok::Op('='));
    let Some(k) = hit else { return Ok(None) };
    p.i = k + 2;
    p.value(0).map(Some)
}

/// One path or glob in a manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub text: String,
    pub at: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Manifest {
    /// `files { }` / `file ''`.
    pub files: Vec<Listed>,
    /// `data_file 'TYPE' 'path'`.
    pub data_files: Vec<(Listed, Listed)>,
    /// Loops, variables or conditions: the lists above may be incomplete.
    pub dynamic: bool,
    pub error: Option<SyntaxError>,
}

/// Read a FiveM manifest: only plain calls such as `files { 'a' }` and `data_file 'T' 'p'`.
pub fn manifest(s: &str) -> Manifest {
    let mut m = Manifest::default();
    let mut p = match P::new(s) {
        Ok(p) => p,
        Err(e) => {
            m.error = Some(e);
            return m;
        }
    };
    while let Some(t) = p.peek().cloned() {
        let Tok::Name(name) = t else {
            p.i += 1;
            continue;
        };
        p.i += 1;
        if matches!(name.as_str(), "local" | "for" | "if" | "while" | "function" | "repeat") {
            m.dynamic = true;
            continue;
        }
        // the arguments: name 'a' 'b', name { }, name('a')('b')
        let mut args: Vec<Field> = Vec::new();
        loop {
            let at = p.at();
            let paren = p.op('(');
            let lit = matches!(p.peek(), Some(Tok::Str(_) | Tok::Op('{')));
            if !paren && !lit {
                break;
            }
            // depth 0 lets `'T' 'p'` follow each other without a comma
            let v = match p.peek().cloned() {
                Some(Tok::Str(s)) => {
                    p.i += 1;
                    if matches!(p.peek(), Some(Tok::Other)) {
                        m.dynamic = true; // 'a' .. b
                        p.skip_expr();
                        Val::Dynamic
                    } else {
                        Val::Str(s)
                    }
                }
                Some(Tok::Op('{')) => match p.table(0) {
                    Ok(v) => v,
                    Err(e) => {
                        m.error = Some(e);
                        return m;
                    }
                },
                _ => {
                    p.skip_expr();
                    Val::Dynamic
                }
            };
            if paren {
                p.skip_expr();
                p.op(')');
            }
            args.push(Field { key: None, val: v, at });
        }
        let listed = |f: &Field| f.val.str().map(|s| Listed { text: s.to_string(), at: f.at });
        match name.as_str() {
            "files" | "file" => {
                for a in &args {
                    match &a.val {
                        Val::Str(_) => m.files.extend(listed(a)),
                        Val::Table(f) => {
                            m.files.extend(f.iter().filter_map(listed));
                            m.dynamic |= a.val.is_dynamic();
                        }
                        _ => m.dynamic = true,
                    }
                }
            }
            "data_file" | "data_files" => {
                let ty = args.first().and_then(listed);
                match (ty, args.get(1)) {
                    (Some(t), Some(a)) => match &a.val {
                        Val::Str(_) => m.data_files.extend(listed(a).map(|p| (t, p))),
                        Val::Table(f) => {
                            m.data_files.extend(f.iter().filter_map(listed).map(|p| (t.clone(), p)));
                            m.dynamic |= a.val.is_dynamic();
                        }
                        _ => m.dynamic = true,
                    },
                    _ => m.dynamic = true,
                }
            }
            _ => {}
        }
    }
    m
}

/// FiveM manifest pattern: `*` inside a folder, `**` over folders. Case does not matter.
pub fn glob(pat: &str, path: &str) -> bool {
    fn clean(s: &str) -> String {
        s.trim().trim_start_matches("./").trim_start_matches('/').replace("//", "/").to_ascii_lowercase()
    }
    fn seg(p: &[u8], s: &[u8]) -> bool {
        // iterative wildcard match (no exponential blow-up)
        let (mut i, mut j, mut star, mut mark) = (0, 0, usize::MAX, 0);
        while j < s.len() {
            if i < p.len() && p[i] == b'*' {
                star = i;
                mark = j;
                i += 1;
            } else if i < p.len() && (p[i] == s[j] || p[i] == b'?') {
                i += 1;
                j += 1;
            } else if star != usize::MAX {
                i = star + 1;
                mark += 1;
                j = mark;
            } else {
                return false;
            }
        }
        p[i..].iter().all(|c| *c == b'*')
    }
    let (p, s) = (clean(pat), clean(path));
    let ps: Vec<&str> = p.split('/').collect();
    let ss: Vec<&str> = s.split('/').collect();
    if ps.len() > 64 || ss.len() > 256 {
        return false;
    }
    // table over (pattern part, path part)
    let mut ok = vec![vec![false; ss.len() + 1]; ps.len() + 1];
    ok[ps.len()][ss.len()] = true;
    for i in (0..ps.len()).rev() {
        for j in (0..=ss.len()).rev() {
            ok[i][j] = if ps[i] == "**" { ok[i + 1][j] || (j < ss.len() && ok[i][j + 1]) } else { j < ss.len() && seg(ps[i].as_bytes(), ss[j].as_bytes()) && ok[i + 1][j + 1] };
        }
    }
    ok[0][0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_manifests() {
        let m = manifest("fx_version 'cerulean'\nfiles {\n 'data/*.meta', -- note\n \"b.meta\"\n}\ndata_file 'HANDLING_FILE' 'data/handling.meta'\ndata_file('CARCOLS_FILE')('b.meta')\nclient_script 'x.lua'\n");
        assert_eq!(m.files.iter().map(|f| f.text.as_str()).collect::<Vec<_>>(), ["data/*.meta", "b.meta"]);
        assert_eq!(m.data_files.iter().map(|(a, b)| (a.text.as_str(), b.text.as_str())).collect::<Vec<_>>(), [("HANDLING_FILE", "data/handling.meta"), ("CARCOLS_FILE", "b.meta")]);
        assert!(!m.dynamic && m.error.is_none());
        assert!(manifest("local x = 1\nfiles { x }").dynamic);
        assert!(manifest("files { 'a' ").error.is_some());
        assert!(manifest("files { 'a' 'b' }").error.is_some());
    }

    #[test]
    fn reads_tables() {
        let v = returned("--[[ hi ]]\nreturn { names = { 'a' }, n = -3, f = function() return 1, 2 end, [\"k\"] = true, t = { {key=1}, {key=2} }, x = nil }, { names = {} }").unwrap().unwrap();
        assert_eq!(v.len(), 2);
        let a = &v[0].val;
        assert_eq!(a.get("names").unwrap().list()[0].val.str(), Some("a"));
        assert_eq!(a.get("n").unwrap().num(), Some(-3.0));
        assert_eq!(a.get("f"), Some(&Val::Dynamic));
        assert_eq!(a.get("k"), Some(&Val::Bool(true)));
        assert_eq!(a.get("t").unwrap().list().len(), 2);
        assert_eq!(returned("return { a = 1 b = 2 }").unwrap_err().what, "a missing comma");
        assert_eq!(returned("return { a = { 1, 2 }").unwrap_err().what, "a { that is never closed");
        assert_eq!(returned("x = 1").unwrap(), None);
        assert_eq!(assigned("vcf_files = { 'A.xml', 'B.xml' }", "vcf_files").unwrap().unwrap().list().len(), 2);
    }

    #[test]
    fn globs() {
        assert!(glob("data/**/*.meta", "data/a/b/vehicles.meta"));
        assert!(glob("data/**/*.meta", "data/vehicles.meta"));
        assert!(glob("**/x.meta", "X.META"));
        assert!(!glob("data/*.meta", "data/a/vehicles.meta"));
        assert!(!glob(&"*a".repeat(200), &"b".repeat(4000)), "and it ends quickly");
    }

    #[test]
    fn hostile_lua() {
        let deep = format!("return {}", "{".repeat(100_000));
        assert!(returned(&deep).is_ok() || returned(&deep).is_err());
        let base = "return { a = {1, 'x'}, [2] = \"q\", f = function() end, -- c\n [[l]] , é = 1 }";
        for i in 0..base.len() {
            let s = String::from_utf8_lossy(&base.as_bytes()[..i]).into_owned();
            let _ = (returned(&s), manifest(&s), assigned(&s, "a"));
            let s = String::from_utf8_lossy(&base.as_bytes()[i..]).into_owned();
            let _ = (returned(&s), manifest(&s));
        }
    }
}
