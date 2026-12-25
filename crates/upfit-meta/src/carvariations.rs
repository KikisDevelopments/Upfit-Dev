//! carvariations.meta (`CVehicleModelInfoVariation`), in the game's `.meta` dialect.
//!
//! Dialect pitfall: the game's XML parser reads the u8 colour array only as
//! `<indices content="char_array">` with one value per line, and the bool array `liveries`
//! only as `<Item value="true|false" />` children. CodeWalker's XML of the binary `.ymt`
//! prints both as bare space-separated numbers - the game then parses EMPTY arrays (black
//! paint, no livery). [`Variation`] reads both spellings; every writer here emits the
//! `.meta` dialect, and [`check_meta_arrays`] rejects bare number lists.
//!
//! There is no per-extra probability in carvariations (vanilla has none either): extras
//! are driven by vehicles.meta `flags` + `requiredExtras` (see [`crate::vehicles::ExtrasPlan`]).

use crate::xml::{Document, Element, Node, Result, XmlError};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ColorCombo {
    /// primary, secondary, pearl, wheel, interior, dashboard (vanilla writes 4 or 6).
    pub indices: Vec<u8>,
    /// One flag per livery: which liveries this combination may spawn with.
    pub liveries: Vec<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Variation {
    pub model_name: String,
    pub colors: Vec<ColorCombo>,
    pub kits: Vec<String>,
    pub windows_with_exposed_edges: Vec<String>,
    /// (plate name, probability %)
    pub plate_probabilities: Vec<(String, u32)>,
    pub light_settings: u32,
    pub siren_settings: u32,
}

fn bools(e: &Element) -> Vec<bool> {
    let items: Vec<bool> = e.children_named("Item").map(|i| i.value() == Some("true")).collect();
    if !items.is_empty() {
        return items;
    }
    e.tokens().iter().map(|t| t == "1" || t == "true").collect()
}

impl Variation {
    pub fn from_item(item: &Element) -> Variation {
        let txt = |n: &str| item.child(n).map(|e| e.text_trim()).unwrap_or_default();
        let val = |n: &str| item.child(n).and_then(|e| e.value()).and_then(|v| v.parse().ok()).unwrap_or(0);
        let list = |n: &str| item.child(n).map(|e| e.children_named("Item").map(|i| i.text_trim()).collect()).unwrap_or_default();
        Variation {
            model_name: txt("modelName"),
            colors: item
                .child("colors")
                .map(|c| {
                    c.children_named("Item")
                        .map(|i| ColorCombo {
                            indices: i.child("indices").map(|x| x.tokens().iter().filter_map(|t| t.parse().ok()).collect()).unwrap_or_default(),
                            liveries: i.child("liveries").map(bools).unwrap_or_default(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            kits: list("kits"),
            windows_with_exposed_edges: list("windowsWithExposedEdges"),
            plate_probabilities: item
                .path("plateProbabilities/Probabilities")
                .map(|p| {
                    p.children_named("Item")
                        .map(|i| {
                            (
                                i.child("Name").map(|e| e.text_trim()).unwrap_or_default(),
                                i.child("Value").and_then(|e| e.value()).and_then(|v| v.parse().ok()).unwrap_or(0),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            light_settings: val("lightSettings"),
            siren_settings: val("sirenSettings"),
        }
    }

    /// Number of liveries the combos describe (max list length).
    pub fn livery_count(&self) -> usize {
        self.colors.iter().map(|c| c.liveries.len()).max().unwrap_or(0)
    }
}

/// `<indices content="char_array">` one value per line + `<liveries>` as `<Item value=.../>`
/// (the author's ZModeler DLC and Rockstar's DLC files both write this).
fn combo_element(c: &ColorCombo, ind: &str, nl: &str) -> Element {
    let sub = format!("{ind}  ");
    let mut it = Element::new("Item");
    let mut ix = Element::new("indices");
    ix.set_attr("content", "char_array");
    let mut body = String::new();
    for v in &c.indices {
        body.push_str(&format!("{nl}{sub}  {v}"));
    }
    body.push_str(&format!("{nl}{sub}"));
    ix.children.push(Node::Text(body));
    let mut lv = Element::new("liveries");
    let items: Vec<Element> = c.liveries.iter().map(|b| Element::with_value("Item", if *b { "true" } else { "false" })).collect();
    lv.set_element_children(items, &sub, &format!("{sub}  "), nl);
    it.set_element_children(vec![ix, lv], ind, &sub, nl);
    it
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarVariationsMeta {
    pub doc: Document,
}

impl CarVariationsMeta {
    pub fn parse(s: &str) -> Result<Self> {
        let doc = Document::parse(s)?;
        if doc.root().name != "CVehicleModelInfoVariation" {
            return Err(XmlError::Meta(format!("carvariations.meta root is <{}>", doc.root().name)));
        }
        Ok(CarVariationsMeta { doc })
    }

    pub fn items(&self) -> Vec<&Element> {
        self.doc.root().child("variationData").map(|d| d.children_named("Item").collect()).unwrap_or_default()
    }

    pub fn item_mut(&mut self, index: usize) -> Option<&mut Element> {
        self.doc.root_mut().child_mut("variationData")?.elements_mut().filter(|e| e.name == "Item").nth(index)
    }

    pub fn variation(&self, index: usize) -> Option<Variation> {
        self.items().get(index).map(|i| Variation::from_item(i))
    }

    pub fn find(&self, model: &str) -> Option<usize> {
        self.items().iter().position(|i| i.child("modelName").map(|e| e.text_trim().eq_ignore_ascii_case(model)) == Some(true))
    }

    /// Write the parts of `v` that differ from the file (each sub-tree is rewritten only
    /// when its value changed). Returns true when anything changed.
    pub fn set_variation(&mut self, index: usize, v: &Variation) -> bool {
        let Some(cur) = self.variation(index) else { return false };
        let nl = self.doc.newline();
        let it = self.item_mut(index).expect("exists");
        let child_ind = it.child_indent().unwrap_or_else(|| "      ".into());
        let mut ch = false;
        if cur.model_name != v.model_name {
            if let Some(e) = it.child_mut("modelName") {
                e.set_text(&v.model_name);
                ch = true;
            }
        }
        if cur.colors != v.colors {
            let sub = format!("{child_ind}  ");
            let items: Vec<Element> = v.colors.iter().map(|c| combo_element(c, &sub, nl)).collect();
            if it.child("colors").is_none() {
                it.insert_element_after(Some("modelName"), Element::empty("colors"), nl);
            }
            let c = it.child_mut("colors").unwrap();
            c.remove_attr("itemType");
            c.set_element_children(items, &child_ind, &sub, nl);
            ch = true;
        }
        for (name, cv, nv) in [("kits", &cur.kits, &v.kits), ("windowsWithExposedEdges", &cur.windows_with_exposed_edges, &v.windows_with_exposed_edges)] {
            if cv != nv {
                if it.child(name).is_none() {
                    it.insert_element_after(None, Element::empty(name), nl);
                }
                let sub = format!("{child_ind}  ");
                let items = nv.iter().map(|k| Element::with_text("Item", k)).collect();
                it.child_mut(name).unwrap().set_element_children(items, &child_ind, &sub, nl);
                ch = true;
            }
        }
        if cur.plate_probabilities != v.plate_probabilities {
            let s1 = format!("{child_ind}  ");
            let s2 = format!("{s1}  ");
            let s3 = format!("{s2}  ");
            let items: Vec<Element> = v
                .plate_probabilities
                .iter()
                .map(|(n, p)| {
                    let mut i = Element::new("Item");
                    i.set_element_children(vec![Element::with_text("Name", n), Element::with_value("Value", p.to_string())], &s2, &s3, nl);
                    i
                })
                .collect();
            let mut probs = Element::new("Probabilities");
            probs.set_element_children(items, &s1, &s2, nl);
            if it.child("plateProbabilities").is_none() {
                it.insert_element_after(None, Element::empty("plateProbabilities"), nl);
            }
            it.child_mut("plateProbabilities").unwrap().set_element_children(vec![probs], &child_ind, &s1, nl);
            ch = true;
        }
        for (name, cv, nv) in [("lightSettings", cur.light_settings, v.light_settings), ("sirenSettings", cur.siren_settings, v.siren_settings)] {
            if cv != nv || it.child(name).is_none() {
                if it.child(name).is_none() {
                    it.insert_element_after(None, Element::with_value(name, ""), nl);
                }
                it.child_mut(name).unwrap().set_attr("value", &nv.to_string());
                ch = true;
            }
        }
        ch
    }
}

impl std::fmt::Display for CarVariationsMeta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.doc.fmt(f)
    }
}

/// Reject array elements the game's XML parser would read as empty: an element whose
/// whole body is a list of >= 2 numbers without a `content=` attribute.
/// (Port of `make_install_layouts.py::check_meta_arrays`.)
pub fn check_meta_arrays(text: &str) -> std::result::Result<(), String> {
    fn is_num(t: &str) -> bool {
        let t = t.strip_prefix('-').unwrap_or(t);
        let mut parts = t.splitn(2, '.');
        let a = parts.next().unwrap_or("");
        let ok_a = !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit());
        match parts.next() {
            None => ok_a,
            Some(b) => ok_a && !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit()),
        }
    }
    fn walk(e: &Element) -> std::result::Result<(), String> {
        let only_text = e.children.iter().all(|n| matches!(n, Node::Text(_)));
        if only_text && !e.children.is_empty() && e.attr("content").is_none() {
            let toks = e.tokens();
            if toks.len() >= 2 && toks.iter().all(|t| is_num(t)) {
                return Err(format!("<{}> holds a bare number list without content=...: the game parses it as empty", e.name));
            }
        }
        e.elements().try_for_each(walk)
    }
    let doc = Document::parse(text).map_err(|e| e.to_string())?;
    walk(doc.root())
}

pub fn joaat(s: &str) -> u32 {
    let mut h: u32 = 0;
    for c in s.to_lowercase().bytes() {
        h = h.wrapping_add(c as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// Known strings behind CodeWalker's `hash_XXXXXXXX` names in carvariations.
pub const KNOWN_HASH_NAMES: &[&str] = &["0_default_modkit", "Police guv plate"];

/// CodeWalker `.ymt` XML item -> game `.meta` dialect (port of `ymt_xml_to_meta`): bare
/// `<indices>` / `<liveries>` number lists become char_array / `<Item value>` children,
/// `itemType` attributes on colors/Probabilities are dropped, known hashes resolved.
/// Text-level transformation so everything else keeps its spelling.
pub fn ymt_xml_item_to_meta(item: &str) -> std::result::Result<String, String> {
    let mut out = String::with_capacity(item.len() * 2);
    for h in KNOWN_HASH_NAMES {
        let _ = h;
    }
    let mut lines = item.split_inclusive('\n').peekable();
    let mut pending = String::new();
    // Collect line-oriented: `<indices>...</indices>` and `<liveries>...</liveries>` may span lines.
    while let Some(l) = lines.next() {
        let trimmed = l.trim_start();
        let ind = &l[..l.len() - trimmed.len()];
        for tag in ["indices", "liveries"] {
            let open = format!("<{tag}>");
            let close = format!("</{tag}>");
            if trimmed.starts_with(&open) {
                pending.clear();
                pending.push_str(&trimmed[open.len()..]);
                while !pending.contains(&close) {
                    match lines.next() {
                        Some(n) => pending.push_str(n),
                        None => return Err(format!("unterminated <{tag}>")),
                    }
                }
                let end = pending.find(&close).unwrap();
                let body = &pending[..end];
                let tail = &pending[end + close.len()..];
                if !body.trim().chars().all(|c| c.is_ascii_digit() || c.is_whitespace()) {
                    // already in the .meta dialect (or something else): leave verbatim
                    out.push_str(ind);
                    out.push_str(&open);
                    out.push_str(&pending);
                    pending.clear();
                    break;
                }
                let vals: Vec<&str> = body.split_whitespace().collect();
                if tag == "indices" {
                    if vals.is_empty() || vals.iter().any(|v| v.parse::<u32>().map(|x| x >= 256).unwrap_or(true)) {
                        return Err(format!("bad indices {vals:?}"));
                    }
                    out.push_str(&format!("{ind}<indices content=\"char_array\">"));
                    for v in &vals {
                        out.push_str(&format!("\n{ind}  {v}"));
                    }
                    out.push_str(&format!("\n{ind}</indices>"));
                } else {
                    if vals.iter().any(|v| *v != "0" && *v != "1") {
                        return Err(format!("bad liveries {vals:?}"));
                    }
                    out.push_str(&format!("{ind}<liveries>"));
                    for v in &vals {
                        out.push_str(&format!("\n{ind}  <Item value=\"{}\" />", if *v == "1" { "true" } else { "false" }));
                    }
                    out.push_str(&format!("\n{ind}</liveries>"));
                }
                out.push_str(tail);
                pending.clear();
                break;
            }
        }
        if !(trimmed.starts_with("<indices>") || trimmed.starts_with("<liveries>")) {
            out.push_str(l);
        }
    }
    let mut out = out
        .replace("<colors itemType=\"CVehicleModelColorIndices\">", "<colors>")
        .replace("<Probabilities itemType=\"LicensePlateProbabilityNamed\">", "<Probabilities>");
    for s in KNOWN_HASH_NAMES {
        out = out.replace(&format!("hash_{:08X}", joaat(s)), s);
    }
    Ok(out)
}

/// The vanilla `police` carvariations item as CodeWalker prints it from the `.ymt`.
pub const POLICE_ITEM_CW: &str = include_str!("../data/police/carvariations_item_cw.xml");

/// Same text as `tools/make_install_layouts.py::carvariations_meta(name)` with
/// `sirenSettings` 13 -> `siren_id`.
pub fn police_template(name: &str, siren_id: u32) -> String {
    let item = crate::lf(POLICE_ITEM_CW);
    let item = item.trim_end_matches('\n').replace("<modelName>police</modelName>", &format!("<modelName>{name}</modelName>"));
    let mut item = item.replace("<sirenSettings value=\"13\" />", &format!("<sirenSettings value=\"{siren_id}\" />"));
    for s in KNOWN_HASH_NAMES {
        item = item.replace(&format!("hash_{:08X}", joaat(s)), s);
    }
    let item = ymt_xml_item_to_meta(&item).expect("vanilla police item converts");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- vanilla 'police' carvariations entry renamed to {name}; sirenSettings -> {siren_id} (copy of 13) -->\n<CVehicleModelInfoVariation>\n  <variationData>\n{item}\n  </variationData>\n</CVehicleModelInfoVariation>\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joaat_known() {
        assert_eq!(joaat("0_default_modkit"), 0x0D21AC6D);
        assert_eq!(joaat("Police guv plate"), 0x69E137FC);
    }

    #[test]
    fn template_dialect() {
        let t = police_template("mycar", 113);
        check_meta_arrays(&t).unwrap();
        assert!(!t.contains("hash_"));
        let m = CarVariationsMeta::parse(&t).unwrap();
        assert_eq!(m.to_string(), t);
        let v = m.variation(0).unwrap();
        assert_eq!(v.model_name, "mycar");
        assert_eq!(v.colors[0].indices, vec![134, 134, 0, 156, 0, 0]);
        assert_eq!(v.colors[0].liveries.len(), 30);
        assert_eq!(v.kits, vec!["0_default_modkit"]);
        assert_eq!(v.plate_probabilities, vec![("Police guv plate".to_string(), 100)]);
        assert_eq!((v.light_settings, v.siren_settings), (1, 113));
        // bare lists are rejected
        assert!(check_meta_arrays("<a><indices>1 2 3</indices></a>").is_err());
        assert!(check_meta_arrays("<a><indices content=\"char_array\">1 2 3</indices></a>").is_ok());
    }

    #[test]
    fn set_variation_roundtrip() {
        let t = police_template("a", 113);
        let mut m = CarVariationsMeta::parse(&t).unwrap();
        let mut v = m.variation(0).unwrap();
        assert!(!m.set_variation(0, &v));
        assert_eq!(m.to_string(), t);
        v.colors = vec![ColorCombo { indices: vec![134, 140, 0, 0], liveries: vec![true, false] }, ColorCombo { indices: vec![111, 0, 0, 0], liveries: vec![false, true] }];
        v.siren_settings = 7;
        v.plate_probabilities.push(("Standard White".into(), 20));
        assert!(m.set_variation(0, &v));
        let s = m.to_string();
        check_meta_arrays(&s).unwrap();
        let m2 = CarVariationsMeta::parse(&s).unwrap();
        assert_eq!(m2.variation(0).unwrap(), v);
        assert!(s.contains("<sirenSettings value=\"7\" />"));
        assert!(s.contains("<Item value=\"true\" />"));
    }
}
