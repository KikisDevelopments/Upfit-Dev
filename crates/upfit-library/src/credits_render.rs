//! Credits aggregation + renderers.

use crate::asset::{LicenseTerm, Section};
use crate::credits::*;

const UNKNOWN: &str = "Unknown author";
const BUILT_WITH: &str = "Built with Upfit (https://github.com/KikisDevelopments/Upfit-Dev).";

fn push_unique(v: &mut Vec<String>, s: &str) {
    let s = s.trim();
    if !s.is_empty() && !v.iter().any(|x| x == s) {
        v.push(s.to_string());
    }
}

pub(crate) fn from_props(props: &[(String, String)]) -> CreditsReport {
    let get = |k: &str| props.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str());
    let mut r = CreditsReport::default();
    if let Some(t) = get(PROP_BASE) {
        match serde_json::from_str::<UsedAsset>(t) {
            Ok(b) => r.base = Some(b),
            Err(e) => r.warnings.push(format!("credits: {PROP_BASE} is unreadable ({e})")),
        }
    }
    if let Some(t) = get(PROP_PARTS) {
        match serde_json::from_str::<Vec<UsedAsset>>(t) {
            Ok(ps) => {
                for p in ps {
                    // the same asset inserted twice is credited once
                    let dup = !p.asset_id.0.is_empty()
                        && (r.parts.iter().any(|x| x.asset_id == p.asset_id) || r.base.as_ref().map(|b| b.asset_id == p.asset_id).unwrap_or(false));
                    if !dup {
                        r.parts.push(p);
                    }
                }
            }
            Err(e) => r.warnings.push(format!("credits: {PROP_PARTS} is unreadable ({e})")),
        }
    }
    let all: Vec<(&UsedAsset, bool)> = r.base.iter().map(|b| (b, true)).chain(r.parts.iter().map(|p| (p, false))).collect();
    let mut authors: Vec<AuthorCredit> = vec![];
    let mut warnings = vec![];
    let mut no_fivem = vec![];
    for (a, is_base) in all {
        let c = &a.credits;
        let what = if is_base { "base model" } else if a.section == Section::Vehicle { "vehicle part" } else { "part" };
        if c.author.trim().is_empty() && c.credit_line.trim().is_empty() {
            warnings.push(format!("credits: {what} {:?} has no credit info (author / credit line)", a.name));
        } else if c.credit_missing() {
            let miss = if c.credit_line.trim().is_empty() { "credit line" } else { "author" };
            warnings.push(format!("credits: {what} {:?} has no {miss} (author and the author's credit line are both required)", a.name));
        }
        if c.permission_missing() {
            warnings.push(format!("credits: {what} {:?} by {} requires permission and none is recorded", a.name, if c.author.trim().is_empty() { UNKNOWN } else { c.author.trim() }));
        }
        if c.has(LicenseTerm::NoFivem) {
            no_fivem.push(a.name.clone());
        }
        let author = if c.author.trim().is_empty() { UNKNOWN.to_string() } else { c.author.trim().to_string() };
        let idx = match authors.iter().position(|x| x.author.eq_ignore_ascii_case(&author)) {
            Some(i) => i,
            None => {
                authors.push(AuthorCredit { author: author.clone(), ..Default::default() });
                authors.len() - 1
            }
        };
        let g = &mut authors[idx];
        g.base |= is_base;
        if !c.credit_line.trim().is_empty() && !g.credit_lines.iter().any(|x| x == &c.credit_line) {
            g.credit_lines.push(c.credit_line.clone()); // verbatim
        }
        push_unique(&mut g.assets, &a.name);
        push_unique(&mut g.urls, &c.source_url);
        for t in &c.terms {
            if !g.terms.contains(t) {
                g.terms.push(*t);
            }
        }
        push_unique(&mut g.terms_text, &c.terms_text);
        push_unique(&mut g.donation_urls, &c.donation_url);
        if c.has(LicenseTerm::PermissionRequired) && !c.permission_obtained.trim().is_empty() {
            let note = if c.permission_note.trim().is_empty() { c.permission_obtained.trim().to_string() } else { format!("{} ({})", c.permission_obtained.trim(), c.permission_note.trim()) };
            if !g.permissions.iter().any(|(n, _)| n == &a.name) {
                g.permissions.push((a.name.clone(), note));
            }
        }
    }
    r.authors = authors;
    r.warnings.extend(warnings);
    r.no_fivem = no_fivem;
    r
}

/// `name (title)`, or just the name when there is no title.
fn title(h: &CreditsHeader) -> String {
    if h.title.trim().is_empty() { h.name.clone() } else { format!("{} ({})", h.name, h.title) }
}

fn terms_line(g: &AuthorCredit) -> String {
    let mut parts: Vec<String> = g.terms.iter().map(|t| t.label().to_string()).collect();
    parts.extend(g.terms_text.iter().cloned());
    parts.join("; ")
}

fn indent_lines(s: &str, pad: &str) -> String {
    s.lines().map(|l| format!("{pad}{l}")).collect::<Vec<_>>().join("\n")
}

pub(crate) fn credits_txt(r: &CreditsReport, h: &CreditsHeader) -> String {
    let mut s = format!("{}\nversion {}\n", title(h), h.version);
    if !h.author.trim().is_empty() {
        s.push_str(&format!("\nAuthor: {}\n", h.author));
    }
    if !r.authors.is_empty() {
        s.push_str("\nCredits (base model first, then parts; grouped by author):\n");
        for g in &r.authors {
            s.push_str(&format!("\n  {}{}\n", line(&g.author), if g.base { "  [base model]" } else { "" }));
            for l in &g.credit_lines {
                s.push_str(&indent_lines(l, "    "));
                s.push('\n');
            }
            s.push_str(&format!("    Assets: {}\n", line(&g.assets.join(", "))));
            for u in &g.urls {
                s.push_str(&format!("    Source: {}\n", line(u)));
            }
            let t = line(&terms_line(g));
            if !t.is_empty() {
                s.push_str(&format!("    Terms: {t}\n"));
            }
            for d in &g.donation_urls {
                s.push_str(&format!("    Donate: {}\n", line(d)));
            }
            for (a, p) in &g.permissions {
                s.push_str(&format!("    Permission obtained for {}: {}\n", line(a), line(p)));
            }
        }
    }
    if !h.extra.is_empty() {
        s.push_str(if r.authors.is_empty() { "\nCredits:\n" } else { "\nOther credits:\n" });
        for c in &h.extra {
            s.push_str(&format!("  - {c}\n"));
        }
    }
    s.push('\n');
    s.push_str(BUILT_WITH);
    s.push('\n');
    s
}

fn md_escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if c.is_control() {
            o.push(' '); // a line break would start a heading, a list or an HTML block
            continue;
        }
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|') {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// Text for one line.
fn line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// A web address that can stand inside `<...>` or `[url=...]`. Anything else (`javascript:`, an
/// address with markup in it) is shown as text.
fn web_url(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    (l.starts_with("https://") || l.starts_with("http://")) && !u.chars().any(|c| c.is_control() || c.is_whitespace() || matches!(c, '<' | '>' | '[' | ']' | '"' | '\'' | '`' | '\\'))
}

fn md_url(u: &str) -> String {
    if web_url(u) { format!("<{u}>") } else { md_escape(u) }
}

/// Text in a forum post: BBCode has no escape character, so square brackets become round ones.
fn bb_text(s: &str) -> String {
    line(s).replace('[', "(").replace(']', ")")
}

fn bb_url(u: &str, label: &str) -> String {
    if web_url(u) { format!("[url={u}]{label}[/url]") } else { format!("({label}: {})", bb_text(u)) }
}

pub(crate) fn readme_md(r: &CreditsReport, h: &CreditsHeader) -> String {
    let named = !h.author.trim().is_empty();
    let by = if named { format!(" by {}", md_escape(&h.author)) } else { String::new() };
    let mut s = format!("# {}\n\nVersion {}{by}.\n\n", md_escape(&title(h)), md_escape(&h.version));
    s.push_str("## Installation\n\n");
    s.push_str(&format!(
        "- **LSPDFR / single player:** copy the `lml/{0}` folder into `Grand Theft Auto V/lml/` (Lenny's Mod Loader).\n- **FiveM:** copy the `fivem/{0}` folder into your server's `resources/` and add `ensure {0}` to `server.cfg`.\n\n",
        h.name
    ));
    let empty = r.authors.is_empty() && h.extra.is_empty();
    if named || !empty {
        s.push_str("## Credits\n\n");
    }
    if empty && named {
        s.push_str(&format!("Made by {}.\n\n", md_escape(&h.author)));
    }
    for g in &r.authors {
        s.push_str(&format!("### {}{}\n\n", md_escape(&g.author), if g.base { " (base model)" } else { "" }));
        for l in &g.credit_lines {
            // verbatim inside a quote block
            for line in l.lines() {
                s.push_str(&format!("> {line}\n"));
            }
            s.push('\n');
        }
        s.push_str(&format!("- Assets: {}\n", g.assets.iter().map(|a| md_escape(a)).collect::<Vec<_>>().join(", ")));
        for u in &g.urls {
            s.push_str(&format!("- Source: {}\n", md_url(u)));
        }
        let t = terms_line(g);
        if !t.is_empty() {
            s.push_str(&format!("- Terms: {}\n", md_escape(&t)));
        }
        for d in &g.donation_urls {
            s.push_str(&format!("- Donate: {}\n", md_url(d)));
        }
        for (a, p) in &g.permissions {
            s.push_str(&format!("- Permission obtained for {}: {}\n", md_escape(a), md_escape(p)));
        }
        s.push('\n');
    }
    if !h.extra.is_empty() {
        if !r.authors.is_empty() {
            s.push_str("### Other credits\n\n");
        }
        for c in &h.extra {
            s.push_str(&format!("- {}\n", md_escape(c)));
        }
        s.push('\n');
    }
    s.push_str("---\n\nBuilt with [Upfit](https://github.com/KikisDevelopments/Upfit-Dev).\n");
    s
}

pub(crate) fn forum_block(r: &CreditsReport, h: &CreditsHeader) -> ForumBlock {
    let mut bb = String::from("[b]Credits[/b]\n[list]\n");
    let mut pl = String::from("Credits\n");
    for g in &r.authors {
        let assets = g.assets.iter().map(|a| line(a)).collect::<Vec<_>>().join(", ");
        let role = if g.base { format!("base model: {assets}") } else { assets };
        // the author's own credit line stays as he wrote it, markup included
        let lines = g.credit_lines.join(" / ");
        let mut b = format!("[*][b]{}[/b] ({})", bb_text(&g.author), bb_text(&role));
        let mut p = format!("- {} ({role})", line(&g.author));
        if !lines.is_empty() {
            b.push_str(&format!(" - {lines}"));
            p.push_str(&format!(" - {lines}"));
        }
        for u in &g.urls {
            b.push_str(&format!(" {}", bb_url(u, "source")));
            p.push_str(&format!(" {}", line(u)));
        }
        for d in &g.donation_urls {
            b.push_str(&format!(" {}", bb_url(d, "donate")));
            p.push_str(&format!(" (donate: {})", line(d)));
        }
        bb.push_str(&b);
        bb.push('\n');
        pl.push_str(&p);
        pl.push('\n');
    }
    for c in &h.extra {
        bb.push_str(&format!("[*]{c}\n"));
        pl.push_str(&format!("- {c}\n"));
    }
    bb.push_str("[/list]\nBuilt with [url=https://github.com/KikisDevelopments/Upfit-Dev]Upfit[/url]\n");
    pl.push_str("Built with Upfit: https://github.com/KikisDevelopments/Upfit-Dev\n");
    ForumBlock { bbcode: bb, plain: pl }
}
