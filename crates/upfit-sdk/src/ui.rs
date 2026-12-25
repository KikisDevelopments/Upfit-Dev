//! Host API v2: commands, panels / dialogs and their events, as data.
//!
//! An add-on never draws. `panel(panel_id, state)` returns a [`PanelTree`]; the host renders it,
//! sends every user action back as a [`UiEvent`] and asks for the tree again. The host owns the
//! current values of the input widgets (`state`: widget id -> value), so a script only gives
//! `value` when it wants to override what the user entered.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::form::{EnumOption, Field};
use crate::{limits, Severity};

fn yes() -> bool {
    true
}
fn is_true(b: &bool) -> bool {
    *b
}

/// Lua writes ids as strings or whole numbers; the host keeps strings.
fn id_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum S {
        S(String),
        I(i64),
    }
    Ok(match S::deserialize(d)? {
        S::S(s) => s,
        S::I(i) => i.to_string(),
    })
}

fn id_strings<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(match v {
        None | Some(Value::Null) => None,
        Some(Value::Object(m)) if m.is_empty() => Some(vec![]),
        Some(Value::Array(a)) => Some(a.into_iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect()),
        Some(Value::String(s)) => Some(vec![s]),
        Some(Value::Number(n)) => Some(vec![n.to_string()]),
        Some(x) => return Err(serde::de::Error::custom(format!("expected a list of ids, got {x}"))),
    })
}

/// Lua's empty table reads as `{}`: accept it as an empty list.
pub(crate) fn seq<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(d: D) -> Result<Vec<T>, D::Error> {
    let v = Value::deserialize(d)?;
    match v {
        Value::Null => Ok(vec![]),
        Value::Object(m) if m.is_empty() => Ok(vec![]),
        v => serde_json::from_value(v).map_err(serde::de::Error::custom),
    }
}

/// Which nodes a node command / node picker / pick request accepts. Every given part must match.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeFilter {
    /// Node kinds: `bone`, `mesh`, `group`, `layer`, `compound` (empty = any).
    #[serde(default, deserialize_with = "seq", skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<String>,
    /// Name pattern, case-insensitive, `*` = anything (`siren*`, `*light*`); empty = any.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Only nodes with (true) / without (false) geometry of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_mesh: Option<bool>,
}

/// Node kinds as the host API spells them.
pub const NODE_KINDS: [&str; 5] = ["bone", "mesh", "group", "layer", "compound"];

impl NodeFilter {
    pub fn is_any(&self) -> bool {
        self.kinds.is_empty() && self.name.is_empty() && self.has_mesh.is_none()
    }
    pub fn matches(&self, kind: &str, name: &str, has_mesh: bool) -> bool {
        (self.kinds.is_empty() || self.kinds.iter().any(|k| k == kind)) && (self.name.is_empty() || glob(&self.name, name)) && self.has_mesh.is_none_or(|m| m == has_mesh)
    }
    fn check(&self, at: &str) -> Result<(), String> {
        match self.kinds.iter().find(|k| !NODE_KINDS.contains(&k.as_str())) {
            Some(k) => Err(format!("{at}: node kind `{k}` is not one of {}", NODE_KINDS.join(", "))),
            None => Ok(()),
        }
    }
}

/// Case-insensitive match with `*` wildcards (linear backtracking).
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < t.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && p[i] == t[j] {
            i += 1;
            j += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// Where a command is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandPlace {
    /// Tools menu.
    Tools,
    /// Right-click menu of a node (tree and viewport), for nodes matching `filter`.
    Node,
    /// Tool list of the Modify panel (found by `keywords`).
    Modify,
}

/// A named command (capability `commands`): the host calls `command(id, args, node)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandSpec {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// Empty = the Tools menu. Every command can also be run with `upfit-cli addon run`.
    #[serde(default, deserialize_with = "seq")]
    pub places: Vec<CommandPlace>,
    /// Nodes the `node` place offers it on; also checked when it runs on a node.
    #[serde(default, skip_serializing_if = "NodeFilter::is_any")]
    pub filter: NodeFilter,
    #[serde(default, deserialize_with = "seq", skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// Arguments the host asks for first (form field types); absent ones get their default.
    #[serde(default, deserialize_with = "seq", skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<Field>,
    /// Ask before running (text of the confirmation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

impl CommandSpec {
    pub fn offered_in(&self, p: CommandPlace) -> bool {
        self.places.contains(&p) || (self.places.is_empty() && p == CommandPlace::Tools)
    }
    /// `given` with defaults filled in and every value checked against its field.
    pub fn check_args(&self, given: &Value) -> Result<Value, String> {
        let mut out = match given {
            Value::Null => serde_json::Map::new(),
            Value::Object(m) => m.clone(),
            _ => return Err("arguments must be a table `name = value`".into()),
        };
        if let Some(k) = out.keys().find(|k| !self.args.iter().any(|f| &f.id == *k)) {
            return Err(format!("`{}` has no argument `{k}`{}", self.id, if self.args.is_empty() { String::new() } else { format!(" (it takes {})", self.args.iter().map(|f| f.id.as_str()).collect::<Vec<_>>().join(", ")) }));
        }
        for f in &self.args {
            let v = out.entry(f.id.clone()).or_insert_with(|| f.default_value());
            if let Some(p) = f.check(v).into_iter().next() {
                return Err(p);
            }
        }
        Ok(Value::Object(out))
    }
}

/// How the host shows a panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelKind {
    /// Dock tab.
    #[default]
    Dock,
    /// Modal window, opened with `upfit.ui.open(id)`; wizards change their tree per step.
    Dialog,
}

/// A panel or dialog (capability `panel`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSpec {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub kind: PanelKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelStyle {
    #[default]
    Normal,
    Title,
    Strong,
    Dim,
}

/// One row of a `list` widget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListItem {
    #[serde(deserialize_with = "id_string")]
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Scene node the row stands for (the host may highlight it / offer Go to).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
}

/// One widget. `id` is unique in the tree; input widgets without `value` show the host's
/// remembered value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Widget {
    Label {
        text: String,
        #[serde(default)]
        style: LabelStyle,
    },
    /// Event `clicked`.
    Button {
        id: String,
        text: String,
        #[serde(default)]
        primary: bool,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        help: String,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    /// `changed` with a string, sent when the user is done typing.
    Text {
        id: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        placeholder: String,
        #[serde(default)]
        multiline: bool,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        help: String,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    /// `changed` with a number.
    Number {
        id: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        value: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        /// Whole numbers only.
        #[serde(default)]
        integer: bool,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        unit: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        help: String,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    /// `changed` with a number, sent when the drag ends.
    Slider {
        id: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        value: Option<f64>,
        min: f64,
        max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        unit: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        help: String,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    /// `changed` with true / false.
    Checkbox {
        id: String,
        label: String,
        #[serde(default)]
        value: Option<bool>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        help: String,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    /// `changed` with the chosen option's `value`.
    Dropdown {
        id: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        value: Option<String>,
        #[serde(deserialize_with = "seq")]
        options: Vec<EnumOption>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        help: String,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    /// `changed` with the list of selected row ids (at most one unless `multi`).
    List {
        id: String,
        #[serde(default)]
        label: String,
        #[serde(deserialize_with = "seq")]
        items: Vec<ListItem>,
        /// Selected row ids.
        #[serde(default, deserialize_with = "id_strings")]
        value: Option<Vec<String>>,
        #[serde(default)]
        multi: bool,
        /// Shown when there are no rows.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        empty: String,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    /// Combo of scene nodes: `changed` with a node id, or null for none.
    NodePicker {
        id: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        value: Option<usize>,
        #[serde(default)]
        filter: NodeFilter,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        help: String,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    /// `changed` with `#RRGGBB`.
    Color {
        id: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        help: String,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    Group {
        title: String,
        #[serde(default)]
        collapsed: bool,
        #[serde(default, deserialize_with = "seq")]
        children: Vec<Widget>,
    },
    /// Children side by side.
    Row {
        #[serde(default, deserialize_with = "seq")]
        children: Vec<Widget>,
    },
    Separator,
    /// `value` 0..1.
    Progress {
        value: f64,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        text: String,
    },
    Notice {
        text: String,
        #[serde(default = "info")]
        severity: Severity,
    },
}

fn info() -> Severity {
    Severity::Info
}

impl Widget {
    /// Id of a widget that sends events.
    pub fn id(&self) -> Option<&str> {
        match self {
            Widget::Button { id, .. } | Widget::Text { id, .. } | Widget::Number { id, .. } | Widget::Slider { id, .. } | Widget::Checkbox { id, .. } | Widget::Dropdown { id, .. } | Widget::List { id, .. } | Widget::NodePicker { id, .. } | Widget::Color { id, .. } => Some(id),
            _ => None,
        }
    }
    pub fn enabled(&self) -> bool {
        match self {
            Widget::Button { enabled, .. } | Widget::Text { enabled, .. } | Widget::Number { enabled, .. } | Widget::Slider { enabled, .. } | Widget::Checkbox { enabled, .. } | Widget::Dropdown { enabled, .. } | Widget::List { enabled, .. } | Widget::NodePicker { enabled, .. } | Widget::Color { enabled, .. } => *enabled,
            _ => true,
        }
    }
    /// What the user sees on it (button text, field label).
    pub fn caption(&self) -> &str {
        match self {
            Widget::Label { text, .. } | Widget::Button { text, .. } | Widget::Notice { text, .. } | Widget::Progress { text, .. } => text,
            Widget::Text { label, .. } | Widget::Number { label, .. } | Widget::Slider { label, .. } | Widget::Checkbox { label, .. } | Widget::Dropdown { label, .. } | Widget::List { label, .. } | Widget::NodePicker { label, .. } | Widget::Color { label, .. } => label,
            Widget::Group { title, .. } => title,
            Widget::Row { .. } | Widget::Separator => "",
        }
    }
    pub fn children(&self) -> &[Widget] {
        match self {
            Widget::Group { children, .. } | Widget::Row { children } => children,
            _ => &[],
        }
    }
    /// Current value of an input widget (null = none given).
    pub fn value(&self) -> Option<Value> {
        fn j<T: Serialize>(v: &T) -> Option<Value> {
            serde_json::to_value(v).ok()
        }
        match self {
            Widget::Text { value, .. } | Widget::Dropdown { value, .. } | Widget::Color { value, .. } => j(value),
            Widget::Number { value, .. } | Widget::Slider { value, .. } => j(value),
            Widget::Checkbox { value, .. } => j(value),
            Widget::List { value, .. } => j(value),
            Widget::NodePicker { value, .. } => j(value),
            _ => None,
        }
    }

    /// Is `v` a value this widget can take?
    pub fn check_value(&self, v: &Value) -> Result<(), String> {
        let bad = |want: &str| Err(format!("`{}` expects {want}, got {v}", self.id().unwrap_or_default()));
        let range = |min: Option<f64>, max: Option<f64>, integer: bool| match v.as_f64() {
            None => bad("a number"),
            Some(n) if !n.is_finite() || min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) => bad(&format!("a number from {} to {}", min.map(|m| m.to_string()).unwrap_or("any".into()), max.map(|m| m.to_string()).unwrap_or("any".into()))),
            Some(n) if integer && n.fract() != 0.0 => bad("a whole number"),
            Some(_) => Ok(()),
        };
        match self {
            Widget::Text { .. } => match v.as_str() {
                Some(s) if s.len() <= limits::TEXT_VALUE => Ok(()),
                Some(_) => Err(format!("text longer than {} bytes", limits::TEXT_VALUE)),
                None => bad("text"),
            },
            Widget::Number { min, max, integer, .. } => range(*min, *max, *integer),
            Widget::Slider { min, max, .. } => range(Some(*min), Some(*max), false),
            Widget::Checkbox { .. } => v.as_bool().map(|_| ()).map_or_else(|| bad("true or false"), Ok),
            Widget::Dropdown { options, .. } => match v.as_str() {
                Some(s) if options.iter().any(|o| o.value == s) => Ok(()),
                _ => bad("one of its options"),
            },
            Widget::List { items, multi, .. } => match v.as_array() {
                Some(a) if (*multi || a.len() <= 1) && a.iter().all(|x| x.as_str().is_some_and(|s| items.iter().any(|i| i.id == s))) => Ok(()),
                _ => bad(if *multi { "a list of its row ids" } else { "a list with one row id" }),
            },
            Widget::NodePicker { .. } if v.is_null() || v.is_u64() => Ok(()),
            Widget::NodePicker { .. } => bad("a node id or nothing"),
            Widget::Color { .. } if v.as_str().is_some_and(is_color) => Ok(()),
            Widget::Color { .. } => bad("#RRGGBB"),
            _ => Err("this widget has no value".into()),
        }
    }

    /// Show `v` as the current value (used by the host for remembered values).
    pub fn set_value(&mut self, v: &Value) {
        let s = v.as_str().map(str::to_string);
        match self {
            Widget::Text { value, .. } | Widget::Dropdown { value, .. } | Widget::Color { value, .. } => *value = s,
            Widget::Number { value, .. } | Widget::Slider { value, .. } => *value = v.as_f64(),
            Widget::Checkbox { value, .. } => *value = v.as_bool(),
            Widget::List { value, .. } => *value = v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()),
            Widget::NodePicker { value, .. } => *value = v.as_u64().map(|x| x as usize),
            _ => {}
        }
    }
}

/// `#RRGGBB`.
pub fn is_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
}

/// What `panel(panel_id, state)` returns.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelTree {
    /// Overrides the panel's title (wizard steps).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "seq")]
    pub widgets: Vec<Widget>,
}

impl PanelTree {
    /// Every widget, depth first.
    pub fn all(&self) -> Vec<&Widget> {
        fn walk<'a>(ws: &'a [Widget], out: &mut Vec<&'a Widget>) {
            for w in ws {
                out.push(w);
                walk(w.children(), out);
            }
        }
        let mut v = vec![];
        walk(&self.widgets, &mut v);
        v
    }
    pub fn find(&self, id: &str) -> Option<&Widget> {
        self.all().into_iter().find(|w| w.id() == Some(id))
    }
    pub fn for_each_mut(&mut self, f: &mut dyn FnMut(&mut Widget)) {
        fn walk(ws: &mut [Widget], f: &mut dyn FnMut(&mut Widget)) {
            for w in ws {
                f(w);
                if let Widget::Group { children, .. } | Widget::Row { children } = w {
                    walk(children, f);
                }
            }
        }
        walk(&mut self.widgets, f)
    }

    /// Ids, value types and size limits ([`limits`]). The host refuses an invalid tree.
    pub fn validate(&self) -> Result<(), String> {
        fn depth(ws: &[Widget]) -> usize {
            1 + ws.iter().map(|w| if w.children().is_empty() { 0 } else { depth(w.children()) }).max().unwrap_or(0)
        }
        if depth(&self.widgets) > limits::WIDGET_DEPTH {
            return Err(format!("widgets are nested deeper than {} levels", limits::WIDGET_DEPTH));
        }
        let all = self.all();
        if all.len() > limits::WIDGETS {
            return Err(format!("{} widgets (at most {})", all.len(), limits::WIDGETS));
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut rows = 0;
        for w in all {
            if let Some(id) = w.id() {
                if id.is_empty() || id.len() > limits::ID {
                    return Err(format!("widget id {id:?} must be 1-{} characters", limits::ID));
                }
                if !seen.insert(id) {
                    return Err(format!("two widgets have the id `{id}`"));
                }
            }
            if w.caption().len() > limits::TEXT {
                return Err(format!("a widget text is longer than {} bytes", limits::TEXT));
            }
            match w {
                Widget::Slider { id, min, max, .. } if !(min.is_finite() && max.is_finite() && min < max) => return Err(format!("slider `{id}`: min must be below max")),
                Widget::Number { id, min: Some(a), max: Some(b), .. } if a > b => return Err(format!("number `{id}`: min is above max")),
                Widget::Progress { value, .. } if !(0.0..=1.0).contains(value) => return Err(format!("progress value {value} must be from 0 to 1")),
                Widget::NodePicker { id, filter, .. } => filter.check(&format!("node picker `{id}`"))?,
                Widget::List { id, items, .. } => {
                    rows += items.len();
                    let ids: std::collections::BTreeSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
                    if ids.len() != items.len() {
                        return Err(format!("list `{id}`: two rows have the same id"));
                    }
                    if items.iter().any(|i| i.label.len() > limits::TEXT || i.detail.len() > limits::TEXT) {
                        return Err(format!("list `{id}`: a row text is longer than {} bytes", limits::TEXT));
                    }
                }
                Widget::Dropdown { options, .. } => rows += options.len(),
                _ => {}
            }
            if let Some(v) = w.value().filter(|v| !v.is_null()) {
                w.check_value(&v)?;
            }
        }
        if rows > limits::LIST_ROWS {
            return Err(format!("{rows} list rows (at most {})", limits::LIST_ROWS));
        }
        Ok(())
    }
}

/// What happened in a panel or in the viewport; the script gets it as
/// `event(panel_id, {kind = ..., ...}, state)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiEvent {
    /// The panel was opened.
    Opened,
    /// The user closed it.
    Closed,
    /// A button was clicked.
    Clicked { id: String },
    /// An input widget has a new value (the type is given at each [`Widget`]).
    Changed { id: String, value: Value },
    /// Answer to a pick request: `id` = the request's id. `point` = the world point under the
    /// cursor (always for point picks, when known for node picks).
    Picked {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        point: Option<[f32; 3]>,
    },
    /// The user pressed Esc instead of picking.
    PickCancelled { id: String },
}

/// Declarations of commands / panels / checks: ids and counts.
pub(crate) fn check_ids<'a>(what: &str, ids: impl Iterator<Item = &'a str>, max: usize) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for id in ids {
        let ok = !id.is_empty() && id.len() <= limits::ID && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if !ok {
            return Err(format!("{what} id {id:?} must be 1-{} characters a-z A-Z 0-9 _ -", limits::ID));
        }
        if !seen.insert(id) {
            return Err(format!("two {what}s have the id `{id}`"));
        }
    }
    if seen.len() > max {
        return Err(format!("{} {what}s (at most {max})", seen.len()));
    }
    Ok(())
}

pub(crate) fn check_commands(c: &[CommandSpec]) -> Result<(), String> {
    check_ids("command", c.iter().map(|c| c.id.as_str()), limits::COMMANDS)?;
    c.iter().try_for_each(|c| {
        c.filter.check(&format!("command `{}`", c.id))?;
        if c.title.trim().is_empty() || c.title.len() > limits::TITLE {
            return Err(format!("command `{}`: title must be 1-{} bytes", c.id, limits::TITLE));
        }
        Ok(())
    })
}
