//! Journaled document properties: `upfit_scene::Scene::props`.
//!
//! The lighting editor keeps a project's carcols siren setting and light setting as JSON text
//! under `upfit.carcols.sirens` / `upfit.carcols.lights` (plus `upfit.siren_limit`). Toggling one
//! sequencer bit must not journal two copies of a ~10 KB setting, so an app
//! `SceneEdit::SetSceneProp` whose old and new values are both JSON becomes
//! [`Op::PatchSceneProp`]: the list of changed JSON leaves (JSON-pointer path, old, new). Apply
//! checks every `from` against the current value (as JSON, not text), so a diverged journal is
//! detected; the result is re-serialised compactly. Creation / removal and non-JSON values use
//! [`Op::SetSceneProp`] (whole text).

use crate::error::{Error, Result};
use crate::ops::Op;
use serde::{Deserialize, Serialize};
use serde_json::Value;

fn op_err(msg: impl Into<String>) -> Error {
    Error::Op(msg.into())
}

/// One changed JSON leaf (or sub-tree, when its shape changed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonChange {
    /// RFC 6901 JSON pointer (`/sirens/3/flashiness/sequencer`); `""` = whole value.
    pub path: String,
    pub from: Value,
    pub to: Value,
}

impl JsonChange {
    pub fn inverted(&self) -> JsonChange {
        JsonChange { path: self.path.clone(), from: self.to.clone(), to: self.from.clone() }
    }
}

fn esc(k: &str) -> String {
    k.replace('~', "~0").replace('/', "~1")
}

/// Leaf-level difference `a -> b`. Objects with the same key order and arrays of the same
/// length recurse; anything else that differs is one change.
pub fn diff(a: &Value, b: &Value) -> Vec<JsonChange> {
    let mut out = Vec::new();
    diff_into(a, b, String::new(), &mut out);
    out
}

fn diff_into(a: &Value, b: &Value, path: String, out: &mut Vec<JsonChange>) {
    if a == b {
        return;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) if x.keys().eq(y.keys()) => {
            for ((k, va), vb) in x.iter().zip(y.values()) {
                diff_into(va, vb, format!("{path}/{}", esc(k)), out);
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (va, vb)) in x.iter().zip(y).enumerate() {
                diff_into(va, vb, format!("{path}/{i}"), out);
            }
        }
        _ => out.push(JsonChange { path, from: a.clone(), to: b.clone() }),
    }
}

/// Journal op for an app `SetSceneProp`.
pub fn scene_prop_op(key: &str, from: Option<&str>, to: Option<&str>) -> Op {
    if let (Some(f), Some(t)) = (from, to) {
        if let (Ok(a), Ok(b)) = (serde_json::from_str::<Value>(f), serde_json::from_str::<Value>(t)) {
            if a.is_object() && b.is_object() {
                let changes = diff(&a, &b);
                let size: usize = changes.iter().map(|c| c.path.len() + c.from.to_string().len() + c.to.to_string().len()).sum();
                if size < f.len() + t.len() {
                    return Op::PatchSceneProp { key: key.to_string(), changes };
                }
            }
        }
    }
    Op::SetSceneProp { key: key.to_string(), from: from.map(str::to_string), to: to.map(str::to_string) }
}

/// Same value: equal text, or equal JSON when both sides parse.
fn same(a: &str, b: &str) -> bool {
    a == b
        || match (serde_json::from_str::<Value>(a), serde_json::from_str::<Value>(b)) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
}

/// Apply a SetSceneProp / PatchSceneProp to the project scene.
pub(crate) fn apply(scene: &mut upfit_scene::Scene, op: &Op) -> Result<()> {
    match op {
        Op::SetSceneProp { key, from, to } => {
            let pos = scene.props.iter().position(|(k, _)| k == key);
            let ok = match (pos.map(|p| scene.props[p].1.as_str()), from.as_deref()) {
                (None, None) => true,
                (Some(c), Some(f)) => same(c, f),
                _ => false,
            };
            if !ok {
                return Err(op_err(format!("set_scene_prop {key}: current value differs from the recorded one")));
            }
            match (pos, to) {
                (Some(p), Some(v)) => scene.props[p].1 = v.clone(),
                (Some(p), None) => {
                    scene.props.remove(p);
                }
                (None, Some(v)) => scene.props.push((key.clone(), v.clone())),
                (None, None) => {}
            }
        }
        Op::PatchSceneProp { key, changes } => {
            let p = scene.props.iter().position(|(k, _)| k == key).ok_or_else(|| op_err(format!("patch_scene_prop {key}: property does not exist")))?;
            let mut v: Value = serde_json::from_str(&scene.props[p].1).map_err(|e| op_err(format!("patch_scene_prop {key}: not JSON: {e}")))?;
            for c in changes {
                let slot = if c.path.is_empty() { Some(&mut v) } else { v.pointer_mut(&c.path) };
                let Some(slot) = slot else { return Err(op_err(format!("patch_scene_prop {key}: no {}", c.path))) };
                if *slot != c.from {
                    return Err(op_err(format!("patch_scene_prop {key}{}: current value differs from the recorded one", c.path)));
                }
                *slot = c.to.clone();
            }
            scene.props[p].1 = serde_json::to_string(&v).map_err(|e| op_err(e.to_string()))?;
        }
        _ => return Err(op_err("props::apply: not a property op")),
    }
    Ok(())
}

pub(crate) fn label(key: &str) -> String {
    match key {
        "upfit.carcols.sirens" => "Edit siren setting".into(),
        "upfit.carcols.lights" => "Edit light setting".into(),
        "upfit.siren_limit" => "Siren limit".into(),
        k => format!("Set {k}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn diff_patch_roundtrip() {
        let a = json!({"bpm": 220, "sirens": [{"seq": 1, "c": "red"}, {"seq": 2, "c": "blue"}], "n": "x"});
        let b = json!({"bpm": 240, "sirens": [{"seq": 1, "c": "red"}, {"seq": 7, "c": "blue"}], "n": "x/y"});
        let ch = diff(&a, &b);
        assert_eq!(ch.len(), 3);
        assert_eq!(ch[1].path, "/sirens/1/seq");
        let mut s = upfit_scene::Scene::default();
        s.props.push(("k".into(), a.to_string()));
        apply(&mut s, &Op::PatchSceneProp { key: "k".into(), changes: ch.clone() }).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&s.props[0].1).unwrap(), b);
        // stale patch refused
        assert!(apply(&mut s, &Op::PatchSceneProp { key: "k".into(), changes: ch.clone() }).is_err());
        let inv = Op::PatchSceneProp { key: "k".into(), changes: ch.clone() }.invert();
        apply(&mut s, &inv).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&s.props[0].1).unwrap(), a);
        // array length change = one sub-tree change
        let c = json!({"bpm": 220, "sirens": [{"seq": 1, "c": "red"}], "n": "x"});
        let ch = diff(&a, &c);
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].path, "/sirens");
    }
}
