//! Data-driven form schema. The host renders forms; the add-on only declares them.
//!
//! Data model: an add-on's data is one JSON object `{ "<form id>": { "<field id>": value } }`
//! stored in scene prop `upfit.addon.<id>`. Values by field type:
//!
//! | type     | JSON value                         | UI                                     |
//! |----------|------------------------------------|----------------------------------------|
//! | `text`   | string                             | single/multi-line text                 |
//! | `bool`   | bool                               | checkbox                               |
//! | `int`    | integer (`min`/`max`/`step`)       | drag value / spin box                  |
//! | `float`  | number (`min`/`max`/`step`)        | drag value                             |
//! | `enum`   | string (one of `options[].value`)  | combo box                              |
//! | `extra`  | integer extra number or null       | combo of the model's `extra_N` (+none) |
//! | `extras` | array of integers                  | checkbox row of the model's extras     |
//! | `siren`  | integer siren number or null       | combo of the model's sirens            |
//! | `color`  | string `#RRGGBB`                   | colour button                          |
//! | `list`   | array of objects (sub-`fields`)    | table, add/remove/reorder rows         |
//! | `node`   | string node name or null (v1.1)    | searchable combo of the model's nodes  |
//! | `readonly` | never stored         | text looked up in `ctx` (`value` path) |
//!
//! Lists nest one level (a list item's fields may not be lists in v1). v1.1: `list` takes
//! `fixed = true` (rows cannot be added, removed or reordered: a fixed table such as ELS's 12
//! extras; `item_label` heads each row) and `node` takes `filter` (case-insensitive substring
//! the offered node names must contain, e.g. `"siren"`).

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// Where form data conceptually belongs. v1: an Upfit project holds one vehicle, so both live in
/// the same `upfit.addon.<id>` prop; the UI groups them ("This vehicle" / "Project").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Vehicle,
    Project,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormSpec {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    #[serde(default)]
    pub scope: Scope,
    #[serde(default)]
    pub sections: Vec<Section>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// Start collapsed in the UI.
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// Initial value; absent = the type's empty value (see [`Field::default_value`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// A null / empty value is a host-side validation error.
    #[serde(default)]
    pub required: bool,
    #[serde(flatten)]
    pub kind: FieldKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum FieldKind {
    Text {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_len: Option<usize>,
        #[serde(default)]
        multiline: bool,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        placeholder: String,
    },
    Bool,
    Int {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<i64>,
    },
    Float {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
    },
    Enum {
        options: Vec<EnumOption>,
    },
    Extra,
    Extras,
    Siren,
    Color,
    /// v1.1: a model node by name (null = none).
    Node {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        filter: String,
    },
    /// Shows a value of `ctx`, for example `value = "identity.game_name"`. Never
    /// stored and never in the data scripts get; the host resolves it (`upfit_addons::read_only`).
    ReadOnly {
        value: String,
    },
    List {
        fields: Vec<Field>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<usize>,
        /// Row title template, `{field_id}` placeholders (`"Stage {key}: {label}"`).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        item_label: String,
        /// v1.1: fixed rows (no add / remove / reorder); `item_label` heads each row.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fixed: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnumOption {
    pub value: String,
    pub label: String,
}

/// A button. The host calls the script's `action(id, ctx, data)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionSpec {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// Form the button is shown on (None = add-on toolbar).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
    /// Ask before running (text of the confirmation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// An importer: the user picks a file, the host passes its TEXT to `import(id, text, ctx)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImporterSpec {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// File-dialog filter, without dots (`["lua"]`).
    #[serde(default)]
    pub extensions: Vec<String>,
}

impl Field {
    /// False for a `readonly` field: it has no value in the add-on's data.
    pub fn stored(&self) -> bool {
        !matches!(self.kind, FieldKind::ReadOnly { .. })
    }

    /// The value a new form / list row starts with.
    pub fn default_value(&self) -> Value {
        if let Some(v) = &self.default {
            return v.clone();
        }
        match &self.kind {
            FieldKind::Text { .. } => json!(""),
            FieldKind::Bool => json!(false),
            FieldKind::Int { min, .. } => json!(min.unwrap_or(0).max(0)),
            FieldKind::Float { min, .. } => json!(min.unwrap_or(0.0).max(0.0)),
            FieldKind::Enum { options } => options.first().map(|o| json!(o.value)).unwrap_or(Value::Null),
            FieldKind::Extra | FieldKind::Siren | FieldKind::Node { .. } | FieldKind::ReadOnly { .. } => Value::Null,
            FieldKind::Extras => json!([]),
            FieldKind::Color => json!("#FFFFFF"),
            FieldKind::List { .. } => json!([]),
        }
    }

    /// A new list row of a `list` field (its sub-fields' defaults). Null for other kinds.
    pub fn new_item(&self) -> Value {
        match &self.kind {
            FieldKind::List { fields, .. } => Value::Object(fields.iter().filter(|f| f.stored()).map(|f| (f.id.clone(), f.default_value())).collect()),
            _ => Value::Null,
        }
    }

    /// Host-side type / range check of one value. Returns problems (empty = fine).
    pub fn check(&self, v: &Value) -> Vec<String> {
        let mut out = vec![];
        let l = &self.label;
        if !self.stored() {
            return out;
        }
        if v.is_null() || v.as_str() == Some("") {
            if self.required {
                out.push(format!("{l}: required"));
            }
            return out;
        }
        match &self.kind {
            FieldKind::Text { max_len, .. } => match v.as_str() {
                Some(s) if max_len.is_some_and(|m| s.chars().count() > m) => out.push(format!("{l}: longer than {} characters", max_len.unwrap())),
                Some(_) => {}
                None => out.push(format!("{l}: expected text")),
            },
            FieldKind::Bool => {
                if !v.is_boolean() {
                    out.push(format!("{l}: expected true/false"))
                }
            }
            FieldKind::Int { .. } | FieldKind::Extra | FieldKind::Siren if v.is_i64() => {
                let (min, max) = match &self.kind {
                    FieldKind::Int { min, max, .. } => (*min, *max),
                    _ => (Some(0), None),
                };
                let n = v.as_i64().unwrap();
                if min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) {
                    out.push(format!("{l}: {n} outside {}..{}", min.map(|x| x.to_string()).unwrap_or_default(), max.map(|x| x.to_string()).unwrap_or_default()));
                }
            }
            FieldKind::Int { .. } | FieldKind::Extra | FieldKind::Siren => out.push(format!("{l}: expected a whole number")),
            FieldKind::Float { min, max, .. } => match v.as_f64() {
                Some(n) if min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) => out.push(format!("{l}: {n} out of range")),
                Some(_) => {}
                None => out.push(format!("{l}: expected a number")),
            },
            FieldKind::Enum { options } => {
                if !options.iter().any(|o| Some(o.value.as_str()) == v.as_str()) {
                    out.push(format!("{l}: `{}` is not one of {}", v, options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>().join(", ")));
                }
            }
            FieldKind::Extras => {
                if !v.as_array().is_some_and(|a| a.iter().all(|x| x.as_u64().is_some())) {
                    out.push(format!("{l}: expected a list of extra numbers"));
                }
            }
            FieldKind::Node { .. } => {
                if !v.is_string() {
                    out.push(format!("{l}: expected a node name"));
                }
            }
            FieldKind::ReadOnly { .. } => {}
            FieldKind::Color => {
                let ok = v.as_str().is_some_and(|s| s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit()));
                if !ok {
                    out.push(format!("{l}: expected #RRGGBB"));
                }
            }
            FieldKind::List { fields, min, max, .. } => match v.as_array() {
                Some(a) => {
                    if min.is_some_and(|m| a.len() < m) || max.is_some_and(|m| a.len() > m) {
                        out.push(format!("{l}: {} rows (allowed {}..{})", a.len(), min.unwrap_or(0), max.map(|x| x.to_string()).unwrap_or_default()));
                    }
                    for (i, row) in a.iter().enumerate() {
                        for f in fields {
                            for p in f.check(row.get(&f.id).unwrap_or(&Value::Null)) {
                                out.push(format!("{l} row {}: {p}", i + 1));
                            }
                        }
                    }
                }
                None => out.push(format!("{l}: expected a list")),
            },
        }
        out
    }
}

impl FormSpec {
    pub fn fields(&self) -> impl Iterator<Item = &Field> {
        self.sections.iter().flat_map(|s| s.fields.iter())
    }

    pub fn field(&self, id: &str) -> Option<&Field> {
        self.fields().find(|f| f.id == id)
    }

    /// `{ field: default }` for every field of the form.
    pub fn defaults(&self) -> Value {
        Value::Object(self.fields().filter(|f| f.stored()).map(|f| (f.id.clone(), f.default_value())).collect())
    }

    /// Host-side type / range check of one form's data (missing fields = their defaults).
    pub fn check(&self, data: &Value) -> Vec<String> {
        self.fields().flat_map(|f| f.check(data.get(&f.id).unwrap_or(&f.default_value()))).collect()
    }

    /// `data` with every missing field filled from the defaults (unknown keys are kept).
    pub fn fill_defaults(&self, data: &Value) -> Value {
        let mut m: Map<String, Value> = data.as_object().cloned().unwrap_or_default();
        for f in self.fields() {
            if !f.stored() {
                m.remove(&f.id);
                continue;
            }
            m.entry(f.id.clone()).or_insert_with(|| f.default_value());
        }
        Value::Object(m)
    }
}
