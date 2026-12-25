//! Level 1: the file itself (tags, encoding, does the content fit the name).

use super::{plural, Ctx, WHOLE};
use crate::kinds::by_name;
use crate::reader::{Class, Doc, Problem, ProblemKind};
use crate::text::Encoding;
use crate::{FileKind, Severity};

/// Plain words for a parser problem.
pub(super) fn describe(d: &Doc, p: &Problem) -> String {
    let line = |at: u32| d.pos(at).0;
    match &p.kind {
        ProblemKind::Mismatched { expected, found, opened } if expected.eq_ignore_ascii_case(found) => format!("The tag <{expected}> from line {} is closed with </{found}>: capital letters matter.", line(*opened)),
        ProblemKind::Mismatched { expected, found, opened } => format!("</{found}> comes where </{expected}> is expected: <{expected}> from line {} is not closed.", line(*opened)),
        ProblemKind::StrayClose(n) => format!("</{n}> closes nothing: there is one closing tag too many."),
        ProblemKind::Unclosed { name, .. } => format!("<{name}> is never closed."),
        ProblemKind::Unterminated(what) => format!("A {what} starts here and never ends properly."),
        ProblemKind::BadTag => "There is a stray \"<\" or a broken tag here.".into(),
        ProblemKind::NoRoot => "The file holds no XML element at all.".into(),
        ProblemKind::Limit(what) => format!("The file is not sane ({what}): the rest was not read."),
        ProblemKind::DashesInComment => "A comment contains \"--\".".into(),
        ProblemKind::BareAmp => "A bare \"&\" (XML wants &amp;).".into(),
        ProblemKind::UnknownEntity(n) => format!("\"&{n};\" is not a known XML name."),
        ProblemKind::BeforeDeclaration => "There is text or a blank before the <?xml line.".into(),
        ProblemKind::BeforeRoot => "There is loose text before the first tag.".into(),
        ProblemKind::AfterRoot(w) if w == "text" => "There is loose text after the last tag.".into(),
        ProblemKind::AfterRoot(w) => format!("There is a left-over {w} after the end of the file's main element."),
        ProblemKind::UnquotedAttr(n) => format!("The value of {n} has no quotes."),
        ProblemKind::AttrWithoutValue(n) => format!("{n} has no value."),
        ProblemKind::DuplicateAttr(n) => format!("{n} is given twice in one tag."),
        ProblemKind::NoSpaceBetweenAttrs => "Two settings in a tag are not separated by a space.".into(),
        ProblemKind::LessThanInAttr => "A \"<\" inside a quoted value.".into(),
        ProblemKind::ControlChar(n) => format!("A character that XML forbids (code {n})."),
    }
}

pub(super) fn first(d: &Doc, class: Class) -> Option<(&Problem, usize)> {
    let mut it = d.problems.iter().filter(|p| p.kind.class() == class);
    let p = it.next()?;
    Some((p, it.count()))
}

/// "Broken tag" message with the count of further ones.
pub(super) fn broken(d: &Doc, class: Class) -> Option<(u32, String)> {
    let (p, more) = first(d, class)?;
    let mut m = describe(d, p);
    if more > 0 {
        m.push_str(&format!(" ({} after it, often caused by the first.)", plural(more, "more fault", "more faults")));
    }
    Some((p.at, m))
}

/// What the game loses when it drops the file.
fn dropped(k: FileKind) -> &'static str {
    match k {
        FileKind::Handling => "The game drops the whole file: every car in it drives with default handling.",
        FileKind::Carvariations => "The game drops the whole file: its cars have no colours, mod kits or siren settings.",
        FileKind::DlcList => "The game can hang or crash while loading.",
        _ => "The pack does not load; the game can hang or crash while loading.",
    }
}

pub(super) fn run(c: &mut Ctx) {
    for f in 0..c.files.len() {
        let k = c.files[f].kind;
        encoding(c, f);
        root(c, f);
        let Some(d) = c.files[f].doc.take() else { continue };
        // DLS, ELS and Ultimate Backup have their own checks: the plugins act differently
        let own = matches!(k, FileKind::Dls1 | FileKind::Dls2 | FileKind::ElsVcf | FileKind::UltimateBackup | FileKind::Unknown);
        let tree = broken(&d, Class::Tree);
        let loose = broken(&d, Class::Loose);
        c.files[f].doc = Some(d);
        if own {
            continue;
        }
        if let Some((at, m)) = tree {
            if matches!(k, FileKind::Handling | FileKind::Carvariations | FileKind::Content | FileKind::Setup2 | FileKind::DlcList) {
                c.add("file.tree_strict", f, at, m, dropped(k), "Repair the tag at this line. An XML editor shows the matching pairs.");
            } else {
                let effect = match k {
                    FileKind::Carcols => "The game was measured to load such carcols files anyway, but parts after the fault may be read wrongly or be missing.",
                    k if k.is_game_meta() => "The game may load it anyway; guides disagree. Parts after the fault may be missing.",
                    _ => "The plugin most likely cannot read the file (not verified).",
                };
                c.add("file.tree_loose", f, at, m, effect, "Repair the tag at this line.");
            }
        }
        if let Some((at, m)) = loose {
            let front = matches!(c.doc(f).problems.iter().find(|p| p.kind.class() == Class::Loose).map(|p| &p.kind), Some(ProblemKind::BeforeDeclaration | ProblemKind::BeforeRoot));
            if k == FileKind::Handling && front {
                if let Some(x) = c.add("file.not_strict", f, at, m, "The game was measured to drop 2 of 6 handling files with text in front of the first line.", "Delete everything before the <?xml line.") {
                    x.level(Severity::Warning);
                }
            } else if k.is_game_meta() {
                c.add("file.not_strict", f, at, m, "None known: the game was measured to load such files.", "Nothing has to be done. Tidy it up if another tool refuses the file.");
            } else {
                c.add("file.not_strict", f, at, m, "Not known for this plugin; a strict reader would refuse the file.", "Tidy up this line to be safe.");
            }
        }
    }
}

fn encoding(c: &mut Ctx, f: usize) {
    let e = c.files[f].enc.encoding;
    let msg = format!("The file is stored as {}.", e.label());
    match e {
        Encoding::Utf8 | Encoding::Utf8Bom => {}
        Encoding::Utf16Le | Encoding::Utf16Be => {
            c.add("file.encoding", f, WHOLE, msg, "Not known: every text file of the game is UTF-8, and nobody reported how it treats this.", "Save it as UTF-8 to be safe.");
        }
        Encoding::SingleByte => {
            if let Some(x) = c.add("file.encoding", f, WHOLE, msg, "Accented letters can show up as other characters. Loading is not affected as far as we know.", "Save it as UTF-8.") {
                x.level(Severity::Info);
            }
        }
    }
}

fn root(c: &mut Ctx, f: usize) {
    let l = &c.files[f];
    let (Some(d), Some(want)) = (&l.doc, by_name(l.name())) else { return };
    let Some(r) = d.root() else { return };
    if want == l.kind {
        return;
    }
    let (at, name) = (d.at(r), super::show(d.name(r)));
    let is = if l.kind == FileKind::Unknown { format!("no {} content (its main element is <{name}>)", want.label()) } else { format!("the content of a {} (its main element is <{name}>)", l.kind.label()) };
    let m = format!("The file is called {} but holds {is}.", l.name());
    c.add("file.root_type", f, at, m, "The game looks for other data in it and uses nothing from the file.", "Put the right content in it, or give the file its proper name.");
}
