//! Text for people: three groups, file by file, and always what was not read.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::{Finding, Report, Severity};

/// Findings of one check in one file shown in full; the rest is counted.
const PER_CHECK: usize = 4;

/// The whole report as plain text. `min` hides lower levels (they are still counted).
pub fn text_report(r: &Report, min: Severity) -> String {
    let mut s = String::new();
    let mut files: BTreeMap<&str, Vec<&Finding>> = BTreeMap::new();
    for f in r.findings.iter().filter(|f| f.severity >= min) {
        files.entry(&f.file).or_default().push(f);
    }
    for (file, mut l) in files {
        let _ = writeln!(s, "{file}");
        l.sort_by_key(|f| (std::cmp::Reverse(f.severity), f.line));
        let mut shown: BTreeMap<(&str, Severity), usize> = BTreeMap::new();
        for f in &l {
            let n = shown.entry((f.check, f.severity)).or_default();
            *n += 1;
            if *n > PER_CHECK {
                continue;
            }
            let place = if f.line > 0 { format!("line {}, column {}", f.line, f.column) } else if f.file.ends_with('/') { "whole folder".into() } else { "whole file".into() };
            let about = f.subject.as_deref().filter(|a| !a.is_empty()).map(|a| format!(" [{a}]")).unwrap_or_default();
            let _ = writeln!(s, "  {} {place}{about}: {}", f.severity.label(), f.message);
            let _ = writeln!(s, "      In game: {} ({})", f.effect, f.evidence.words());
            let _ = writeln!(s, "      Fix: {}{}", f.hint, if f.fixable { " (--fix can do this)" } else { "" });
            let _ = writeln!(s, "      Check {}; {}", f.check, f.source);
        }
        for ((check, sev), n) in shown {
            if n > PER_CHECK {
                let _ = writeln!(s, "  {} ... and {} more of {check}", sev.label(), n - PER_CHECK);
            }
        }
        s.push('\n');
    }
    s.push_str(&summary(r, min));
    s
}

/// The last block: counts, what was not read, the promise.
pub fn summary(r: &Report, min: Severity) -> String {
    let mut s = String::new();
    let c = &r.counts;
    let _ = writeln!(s, "{} in {}: {} errors, {} warnings, {} infos ({} ms)", crate::checks::plural(r.checked.len(), "file checked", "files checked"), crate::checks::plural(r.packs.len(), "pack", "packs"), c.errors, c.warnings, c.infos, r.elapsed_ms);
    if min > Severity::Info && c.infos > 0 {
        let _ = writeln!(s, "Infos are hidden.");
    }
    if r.checked.is_empty() {
        let _ = writeln!(s, "NOTHING WAS CHECKED: no file here is of a kind this tool knows.");
    }
    if !r.not_read.is_empty() || !r.notes.is_empty() {
        let _ = writeln!(s, "Not checked:");
        for n in &r.not_read {
            let eg = n.examples.first().map(|e| format!(" (such as {e})")).unwrap_or_default();
            let _ = writeln!(s, "  {} x {}{eg}", n.count, n.reason);
        }
        for n in &r.notes {
            let _ = writeln!(s, "  {n}");
        }
    }
    let _ = writeln!(s, "{}", r.promise);
    s
}
