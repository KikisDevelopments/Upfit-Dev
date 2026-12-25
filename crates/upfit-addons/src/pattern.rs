//! Lua 5.4 patterns with a step budget.
//!
//! The C versions of `string.find`, `match`, `gmatch` and `gsub` run as one call the VM hook cannot
//! interrupt, and some patterns need longer than the age of the universe. This is the same
//! matcher (after `lstrlib.c`, Lua 5.4, MIT, Copyright (C) 1994-2024 Lua.org, PUC-Rio) with the
//! script's deadline checked while it works. Same results, same error texts, same nesting limit.

use mlua::{Lua, MultiValue, String as LuaString, Value as LuaValue};

use crate::runtime::Budget;

const MAX_CAPTURES: usize = 32;
/// `MAXCCALLS` of `lstrlib.c`.
const MAX_DEPTH: u32 = 200;
/// Steps between two looks at the clock.
const CHECK_EVERY: u64 = 4096;

fn err<T>(m: impl Into<String>) -> mlua::Result<T> {
    Err(mlua::Error::runtime(m.into()))
}

#[derive(Clone, Copy, PartialEq)]
enum Len {
    Unfinished,
    Position,
    Is(usize),
}

pub(crate) struct Matcher<'a> {
    src: &'a [u8],
    pat: &'a [u8],
    level: usize,
    capture: [(usize, Len); MAX_CAPTURES],
    depth: u32,
    steps: u64,
    budget: &'a Budget,
}

/// ctype of the C locale: nothing above 127 belongs to a class.
fn class(c: u8, cl: u8) -> bool {
    let r = match cl.to_ascii_lowercase() {
        b'a' => c.is_ascii_alphabetic(),
        b'c' => c.is_ascii_control(),
        b'd' => c.is_ascii_digit(),
        b'g' => c.is_ascii_graphic(),
        b'l' => c.is_ascii_lowercase(),
        b'p' => c.is_ascii_punctuation(),
        b's' => c == b' ' || (9..=13).contains(&c),
        b'u' => c.is_ascii_uppercase(),
        b'w' => c.is_ascii_alphanumeric(),
        b'x' => c.is_ascii_hexdigit(),
        b'z' => c == 0, // deprecated, but Lua 5.4 still knows it
        _ => return cl == c,
    };
    r != cl.is_ascii_uppercase()
}

impl<'a> Matcher<'a> {
    pub fn new(src: &'a [u8], pat: &'a [u8], budget: &'a Budget) -> Matcher<'a> {
        Matcher { src, pat, level: 0, capture: [(0, Len::Unfinished); MAX_CAPTURES], depth: MAX_DEPTH, steps: 0, budget }
    }

    fn cost(&mut self, n: usize) -> mlua::Result<()> {
        self.steps += n as u64;
        if self.steps >= CHECK_EVERY {
            self.steps = 0;
            self.budget.check()?;
        }
        Ok(())
    }

    /// Match the pattern from `p` at `s`: the end of the match.
    pub fn at(&mut self, s: usize, p: usize) -> mlua::Result<Option<usize>> {
        self.level = 0;
        self.depth = MAX_DEPTH;
        self.go(s, p)
    }

    fn go(&mut self, s: usize, p: usize) -> mlua::Result<Option<usize>> {
        if self.depth == 0 {
            return err("pattern too complex");
        }
        self.depth -= 1;
        let r = self.run(s, p);
        self.depth += 1;
        r
    }

    fn run(&mut self, mut s: usize, mut p: usize) -> mlua::Result<Option<usize>> {
        loop {
            self.cost(1)?;
            let Some(&c) = self.pat.get(p) else { return Ok(Some(s)) };
            let next = self.pat.get(p + 1).copied();
            match (c, next) {
                (b'(', Some(b')')) => return self.start_capture(s, p + 2, Len::Position),
                (b'(', _) => return self.start_capture(s, p + 1, Len::Unfinished),
                (b')', _) => return self.end_capture(s, p + 1),
                (b'$', None) => return Ok((s == self.src.len()).then_some(s)),
                (b'%', Some(b'b')) => match self.balance(s, p + 2)? {
                    Some(n) => {
                        s = n;
                        p += 4;
                        continue;
                    }
                    None => return Ok(None),
                },
                (b'%', Some(b'f')) => {
                    p += 2;
                    if self.pat.get(p) != Some(&b'[') {
                        return err("missing '[' after '%f' in pattern");
                    }
                    let ep = self.class_end(p)?;
                    let before = if s == 0 { 0 } else { self.src[s - 1] };
                    let here = self.src.get(s).copied().unwrap_or(0);
                    self.cost((ep - p) / 8)?;
                    if !self.set(before, p, ep - 1) && self.set(here, p, ep - 1) {
                        p = ep;
                        continue;
                    }
                    return Ok(None);
                }
                (b'%', Some(d @ b'0'..=b'9')) => match self.back_reference(s, d)? {
                    Some(n) => {
                        s = n;
                        p += 2;
                        continue;
                    }
                    None => return Ok(None),
                },
                _ => {}
            }
            let ep = self.class_end(p)?;
            let suffix = self.pat.get(ep).copied();
            if !self.single(s, p, ep)? {
                if matches!(suffix, Some(b'*' | b'?' | b'-')) {
                    p = ep + 1;
                    continue;
                }
                return Ok(None);
            }
            match suffix {
                Some(b'?') => {
                    if let Some(r) = self.go(s + 1, ep + 1)? {
                        return Ok(Some(r));
                    }
                    p = ep + 1;
                }
                Some(b'+') => return self.max_expand(s + 1, p, ep),
                Some(b'*') => return self.max_expand(s, p, ep),
                Some(b'-') => return self.min_expand(s, p, ep),
                _ => {
                    s += 1;
                    p = ep;
                }
            }
        }
    }

    fn class_end(&mut self, mut p: usize) -> mlua::Result<usize> {
        let c = self.pat[p];
        p += 1;
        match c {
            b'%' if p >= self.pat.len() => err("malformed pattern (ends with '%')"),
            b'%' => Ok(p + 1),
            b'[' => {
                let from = p;
                if self.pat.get(p) == Some(&b'^') {
                    p += 1;
                }
                loop {
                    let Some(&c) = self.pat.get(p) else { return err("malformed pattern (missing ']')") };
                    p += 1;
                    if c == b'%' && p < self.pat.len() {
                        p += 1;
                    }
                    if self.pat.get(p) == Some(&b']') {
                        self.cost((p - from) / 8)?;
                        return Ok(p + 1);
                    }
                }
            }
            _ => Ok(p),
        }
    }

    /// Is `c` in the set from `p` (`[`) to `ec` (`]`)?
    fn set(&self, c: u8, mut p: usize, ec: usize) -> bool {
        let t = self.pat;
        let mut yes = true;
        if t[p + 1] == b'^' {
            yes = false;
            p += 1;
        }
        p += 1;
        while p < ec {
            if t[p] == b'%' {
                p += 1;
                if class(c, t[p]) {
                    return yes;
                }
            } else if t[p + 1] == b'-' && p + 2 < ec {
                p += 2;
                if t[p - 2] <= c && c <= t[p] {
                    return yes;
                }
            } else if t[p] == c {
                return yes;
            }
            p += 1;
        }
        !yes
    }

    fn single(&mut self, s: usize, p: usize, ep: usize) -> mlua::Result<bool> {
        self.cost(1 + (ep - p) / 8)?;
        let Some(&c) = self.src.get(s) else { return Ok(false) };
        Ok(match self.pat[p] {
            b'.' => true,
            b'%' => class(c, self.pat[p + 1]),
            b'[' => self.set(c, p, ep - 1),
            x => x == c,
        })
    }

    fn balance(&mut self, s: usize, p: usize) -> mlua::Result<Option<usize>> {
        let (Some(&b), Some(&e)) = (self.pat.get(p), self.pat.get(p + 1)) else { return err("malformed pattern (missing arguments to '%b')") };
        if self.src.get(s) != Some(&b) {
            return Ok(None);
        }
        let mut open = 1;
        for i in s + 1..self.src.len() {
            self.cost(1)?;
            let c = self.src[i];
            if c == e {
                open -= 1;
                if open == 0 {
                    return Ok(Some(i + 1));
                }
            } else if c == b {
                open += 1;
            }
        }
        Ok(None)
    }

    fn max_expand(&mut self, s: usize, p: usize, ep: usize) -> mlua::Result<Option<usize>> {
        let mut i = 0;
        while self.single(s + i, p, ep)? {
            i += 1;
        }
        loop {
            if let Some(r) = self.go(s + i, ep + 1)? {
                return Ok(Some(r));
            }
            if i == 0 {
                return Ok(None);
            }
            i -= 1;
        }
    }

    fn min_expand(&mut self, mut s: usize, p: usize, ep: usize) -> mlua::Result<Option<usize>> {
        loop {
            if let Some(r) = self.go(s, ep + 1)? {
                return Ok(Some(r));
            }
            if !self.single(s, p, ep)? {
                return Ok(None);
            }
            s += 1;
        }
    }

    fn start_capture(&mut self, s: usize, p: usize, what: Len) -> mlua::Result<Option<usize>> {
        if self.level >= MAX_CAPTURES {
            return err("too many captures");
        }
        self.capture[self.level] = (s, what);
        self.level += 1;
        let r = self.go(s, p)?;
        if r.is_none() {
            self.level -= 1;
        }
        Ok(r)
    }

    fn end_capture(&mut self, s: usize, p: usize) -> mlua::Result<Option<usize>> {
        let Some(l) = (0..self.level).rev().find(|l| self.capture[*l].1 == Len::Unfinished) else { return err("invalid pattern capture") };
        self.capture[l].1 = Len::Is(s - self.capture[l].0);
        let r = self.go(s, p)?;
        if r.is_none() {
            self.capture[l].1 = Len::Unfinished;
        }
        Ok(r)
    }

    fn back_reference(&mut self, s: usize, digit: u8) -> mlua::Result<Option<usize>> {
        let l = (digit as usize).wrapping_sub(b'1' as usize);
        if l >= self.level || self.capture[l].1 == Len::Unfinished {
            return err(format!("invalid capture index %{}", l.wrapping_add(1)));
        }
        let (from, Len::Is(n)) = self.capture[l] else { return Ok(None) };
        self.cost(n / 32)?;
        Ok((self.src.len() - s >= n && self.src[from..from + n] == self.src[s..s + n]).then_some(s + n))
    }

    /// Capture `l` of the match `s..e` (0 = the whole match when the pattern has none).
    fn value(&self, lua: &Lua, l: usize, s: usize, e: usize) -> mlua::Result<LuaValue> {
        if l >= self.level {
            if l != 0 {
                return err(format!("invalid capture index %{}", l + 1));
            }
            return Ok(LuaValue::String(lua.create_string(&self.src[s..e])?));
        }
        match self.capture[l] {
            (_, Len::Unfinished) => err("unfinished capture"),
            (at, Len::Position) => Ok(LuaValue::Integer(at as i64 + 1)),
            (at, Len::Is(n)) => Ok(LuaValue::String(lua.create_string(&self.src[at..at + n])?)),
        }
    }

    /// Every capture; `whole`: the match itself when there are none.
    fn values(&self, lua: &Lua, s: usize, e: usize, whole: bool, out: &mut MultiValue) -> mlua::Result<()> {
        let n = if self.level == 0 && whole { 1 } else { self.level };
        for l in 0..n {
            out.push_back(self.value(lua, l, s, e)?);
        }
        Ok(())
    }

    /// Plain search; quadratic for hostile input, so it counts its steps too.
    fn plain(&mut self, from: usize) -> mlua::Result<Option<usize>> {
        let (s, p) = (self.src, self.pat);
        let Some(&first) = p.first() else { return Ok(Some(from)) };
        let mut i = from;
        while i + p.len() <= s.len() {
            // the next place the first byte occurs, looking at most a block ahead
            let end = (i + 4096).min(s.len() - p.len() + 1);
            let Some(k) = s[i..end].iter().position(|c| *c == first) else {
                self.cost(1 + (end - i) / 8)?;
                i = end;
                continue;
            };
            i += k;
            self.cost(1 + k / 8 + p.len() / 32)?;
            if &s[i..i + p.len()] == p {
                return Ok(Some(i));
            }
            i += 1;
        }
        Ok(None)
    }
}

/// 0-based start from Lua's `init`; None = behind the end.
fn start(init: Option<i64>, len: usize) -> Option<usize> {
    let i = match init.unwrap_or(1) {
        0 => 0,
        i if i > 0 => (i - 1) as usize,
        i => (len as i64).saturating_add(i).max(0) as usize,
    };
    (i <= len).then_some(i)
}

/// `string.find` (`find`) and `string.match`.
pub(crate) fn find(lua: &Lua, budget: &Budget, s: &LuaString, p: &LuaString, init: Option<i64>, plain: bool, find: bool) -> mlua::Result<MultiValue> {
    let (sb, pb) = (s.as_bytes(), p.as_bytes());
    let (sb, pb): (&[u8], &[u8]) = (&sb, &pb);
    let nil = || Ok(MultiValue::from_vec(vec![LuaValue::Nil]));
    let Some(mut at) = start(init, sb.len()) else { return nil() };
    let mut out = MultiValue::new();
    if find && (plain || !pb.iter().any(|c| b"^$*+?.([%-".contains(c))) {
        let hit = Matcher::new(sb, pb, budget).plain(at)?;
        return match hit {
            Some(i) => {
                out.push_back(LuaValue::Integer(i as i64 + 1));
                out.push_back(LuaValue::Integer((i + pb.len()) as i64));
                Ok(out)
            }
            None => nil(),
        };
    }
    let anchor = pb.first() == Some(&b'^');
    let mut m = Matcher::new(sb, if anchor { &pb[1..] } else { pb }, budget);
    loop {
        if let Some(e) = m.at(at, 0)? {
            if find {
                out.push_back(LuaValue::Integer(at as i64 + 1));
                out.push_back(LuaValue::Integer(e as i64));
            }
            m.values(lua, at, e, !find, &mut out)?;
            return Ok(out);
        }
        at += 1;
        if at > sb.len() || anchor {
            return nil();
        }
    }
}

/// First position of a `gmatch` (its `init` argument), or nil when there is nothing to search.
pub(crate) fn gmatch_start(s: &LuaString, init: Option<i64>) -> Option<usize> {
    start(init, s.as_bytes().len())
}

/// One step of `gmatch` from `at`, skipping a match that ends at `last`: the end of the match,
/// then its captures; nothing = finished.
pub(crate) fn gmatch_step(lua: &Lua, budget: &Budget, s: &LuaString, p: &LuaString, at: usize, last: Option<usize>) -> mlua::Result<MultiValue> {
    let (sb, pb) = (s.as_bytes(), p.as_bytes());
    let mut m = Matcher::new(&sb, &pb, budget);
    let mut out = MultiValue::new();
    for i in at..=sb.len() {
        if let Some(e) = m.at(i, 0)?.filter(|e| Some(*e) != last) {
            out.push_back(LuaValue::Integer(e as i64));
            m.values(lua, i, e, true, &mut out)?;
            break;
        }
    }
    Ok(out)
}

/// `string.gsub`.
pub(crate) fn gsub(lua: &Lua, budget: &Budget, s: &LuaString, p: &LuaString, repl: &LuaValue, max: Option<i64>) -> mlua::Result<(LuaString, i64)> {
    let text = match repl {
        LuaValue::String(_) | LuaValue::Integer(_) | LuaValue::Number(_) => lua.coerce_string(repl.clone())?,
        LuaValue::Table(_) | LuaValue::Function(_) => None,
        v => return err(format!("bad argument #3 to 'gsub' (string/function/table expected, got {})", v.type_name())),
    };
    let text = text.as_ref().map(|t| t.as_bytes());
    let (sb, pb) = (s.as_bytes(), p.as_bytes());
    let (sb, pb): (&[u8], &[u8]) = (&sb, &pb);
    let anchor = pb.first() == Some(&b'^');
    let mut m = Matcher::new(sb, if anchor { &pb[1..] } else { pb }, budget);
    let max = max.unwrap_or(sb.len() as i64 + 1);
    let (mut out, mut at, mut last, mut n, mut changed) = (Vec::<u8>::new(), 0, None, 0, false);
    while n < max {
        if let Some(e) = m.at(at, 0)?.filter(|e| Some(*e) != last) {
            n += 1;
            let new = match (&text, repl) {
                (Some(t), _) => {
                    changed = true;
                    let mut i = 0;
                    while let Some(&c) = t.get(i) {
                        i += 1;
                        if c != b'%' {
                            out.push(c);
                            continue;
                        }
                        match t.get(i).copied() {
                            Some(b'%') => out.push(b'%'),
                            Some(b'0') => out.extend_from_slice(&sb[at..e]),
                            Some(d @ b'1'..=b'9') => {
                                let v = m.value(lua, (d - b'1') as usize, at, e)?;
                                if let Some(v) = lua.coerce_string(v)? {
                                    out.extend_from_slice(&v.as_bytes());
                                }
                            }
                            _ => return err("invalid use of '%' in replacement string"),
                        }
                        i += 1;
                        budget.fits(out.len())?;
                    }
                    LuaValue::Nil
                }
                (None, LuaValue::Table(t)) => t.get::<LuaValue>(m.value(lua, 0, at, e)?)?,
                (None, LuaValue::Function(f)) => {
                    let mut a = MultiValue::new();
                    m.values(lua, at, e, true, &mut a)?;
                    f.call::<LuaValue>(a)?
                }
                _ => LuaValue::Nil,
            };
            if text.is_none() {
                match new {
                    LuaValue::Nil | LuaValue::Boolean(false) => out.extend_from_slice(&sb[at..e]),
                    v @ (LuaValue::String(_) | LuaValue::Integer(_) | LuaValue::Number(_)) => {
                        changed = true;
                        if let Some(v) = lua.coerce_string(v)? {
                            out.extend_from_slice(&v.as_bytes());
                        }
                    }
                    v => return err(format!("invalid replacement value (a {})", v.type_name())),
                }
            }
            budget.fits(out.len())?;
            m.cost(1 + out.len().min(64))?;
            at = e;
            last = Some(e);
        } else if at < sb.len() {
            out.push(sb[at]);
            at += 1;
        } else {
            break;
        }
        if anchor {
            break;
        }
    }
    if !changed {
        return Ok((s.clone(), n));
    }
    out.extend_from_slice(&sb[at.min(sb.len())..]);
    budget.fits(out.len())?;
    Ok((lua.create_string(&out)?, n))
}
