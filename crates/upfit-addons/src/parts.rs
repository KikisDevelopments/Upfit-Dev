//! Library parts that carry add-on data.
//!
//! Save: [`AddonManager::part_data`] asks every enabled add-on with data in the project what of it
//! belongs to the part (script hook `part_data`); store the answer with
//! `Library::save_part_with`. Insert: [`AddonManager::insert_part`] inserts the part and lets each
//! add-on merge its fragment (hook `merge_part`), all in one undo step, and says what happened.

use std::collections::{BTreeMap, BTreeSet};

use mlua::{Lua, LuaSerdeExt, Table, Value as LuaValue};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use upfit_library::{AddonFragment, AddonFragments, AssetId, InsertOptions, InsertResult, Library, PartMap};
use upfit_project::Project;
use upfit_scene::Scene;
use upfit_sdk::{data_prop_key, Field, FieldKind, FormSpec, MergeNote, MergeResult, Moved, MovedNode, PartContents, PartInsert, VehicleContext};

use crate::error::{AddonError, Result};
use crate::manager::AddonManager;
use crate::runtime::{ser_opts, LoadedAddon};

/// What the add-ons would store with a part.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PartData {
    pub fragments: AddonFragments,
    /// (add-on id, why it stores nothing or not everything).
    pub notes: Vec<(String, String)>,
}

/// What became of one add-on's data after an insert.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PartMerge {
    pub addon: String,
    pub name: String,
    pub filled: Vec<MergeNote>,
    pub skipped: Vec<MergeNote>,
    /// The project had its own value, which was kept.
    pub conflicts: Vec<MergeNote>,
    /// Nothing of this add-on was merged, and why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Rewrites every siren, extra and node value of the forms' typed fields. A function returning
/// None drops the value; the number of dropped values is returned.
struct Remap<'a> {
    siren: &'a dyn Fn(u32) -> Option<u32>,
    extra: &'a dyn Fn(u32) -> Option<u32>,
    node: &'a dyn Fn(&str) -> Option<String>,
}

impl Remap<'_> {
    fn forms(&self, forms: &[FormSpec], data: &mut Value) -> usize {
        forms.iter().map(|f| data.get_mut(&f.id).map_or(0, |d| f.fields().map(|x| d.get_mut(&x.id).map_or(0, |v| self.value(x, v))).sum())).sum()
    }

    fn value(&self, f: &Field, v: &mut Value) -> usize {
        let number = |v: &Value, to: &dyn Fn(u32) -> Option<u32>| v.as_f64().map(|n| to(n as u32));
        let one = |v: &mut Value, to: Option<Option<Value>>| match to {
            Some(Some(x)) => {
                *v = x;
                0
            }
            Some(None) => {
                *v = Value::Null;
                1
            }
            None => 0,
        };
        match &f.kind {
            FieldKind::Siren => {
                let to = number(v, self.siren).map(|x| x.map(|n| json!(n)));
                one(v, to)
            }
            FieldKind::Extra => {
                let to = number(v, self.extra).map(|x| x.map(|n| json!(n)));
                one(v, to)
            }
            FieldKind::Node { .. } => {
                let to = v.as_str().filter(|s| !s.is_empty()).map(|s| (self.node)(s).map(|n| json!(n)));
                one(v, to)
            }
            FieldKind::Extras => {
                let Some(a) = v.as_array_mut() else { return 0 };
                let before = a.len();
                *a = a.iter().filter_map(|x| number(x, self.extra).flatten().map(|n| json!(n))).collect();
                before - a.len()
            }
            FieldKind::List { fields, .. } => {
                let Some(rows) = v.as_array_mut() else { return 0 };
                rows.iter_mut().map(|r| fields.iter().map(|x| r.get_mut(&x.id).map_or(0, |v| self.value(x, v))).sum::<usize>()).sum()
            }
            _ => 0,
        }
    }
}

fn contents(scene: &Scene, nodes: &[usize], name: &str) -> PartContents {
    let (mut sirens, mut extras, mut names) = (BTreeSet::new(), BTreeSet::new(), vec![]);
    let mut todo = upfit_library::subset::top_nodes(scene, nodes);
    todo.reverse();
    while let Some(i) = todo.pop() {
        let n = &scene.nodes[i];
        sirens.extend(crate::context::siren_number(&n.name));
        extras.extend(upfit_library::addon_data::extra_of(n));
        names.push(n.name.clone());
        todo.extend(n.children.iter().rev());
    }
    PartContents { name: name.into(), sirens: sirens.into_iter().collect(), extras: extras.into_iter().collect(), nodes: names }
}

impl LoadedAddon {
    /// The script's `part_data(ctx, data, part)`: None when the add-on has no such hook. The
    /// second value counts references to things outside the part, which are left out. An empty
    /// fragment (`data` null) = nothing of the add-on's data belongs to the part.
    pub fn part_data(&self, ctx: &VehicleContext, data: &Value, part: &PartContents) -> Result<Option<(AddonFragment, usize)>> {
        let Some(v) = self.call("part_data", vec![self.ctx_value(ctx), data.clone(), json!(part)])? else { return Ok(None) };
        if v.is_null() || v.as_object().is_none_or(|m| m.is_empty()) {
            return Ok(Some(Default::default()));
        }
        // sirens / extras the script keeps in fields of other types (texts, table rows)
        let mut v = v;
        let uses = v.as_object_mut().and_then(|m| m.remove("uses")).unwrap_or_default();
        let list = |k: &str, own: &[u32]| uses[k].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|n| n as u32).filter(|n| own.contains(n)).collect::<BTreeSet<u32>>();
        let (mut sirens, mut extras) = (list("sirens", &part.sirens), list("extras", &part.extras));
        let mut v = self.normal(v);
        let r = Remap { siren: &|n| part.sirens.contains(&n).then_some(n), extra: &|n| part.extras.contains(&n).then_some(n), node: &|n| part.nodes.iter().any(|x| x == n).then(|| n.to_string()) };
        let lost = r.forms(self.forms(), &mut v);
        let (s, e, nodes) = used(self.forms(), &v);
        sirens.extend(s);
        extras.extend(e);
        let m = self.manifest();
        Ok(Some((AddonFragment { name: m.name.clone(), version: m.version.clone(), data: v, sirens: sirens.into_iter().collect(), extras: extras.into_iter().collect(), nodes }, lost)))
    }

    /// The script's `merge_part(ctx, data, part)`: None when the add-on has no such hook.
    pub fn merge_part(&self, ctx: &VehicleContext, data: &Value, part: &str, fragment: &AddonFragment, map: &PartMap) -> Result<Option<MergeResult>> {
        let mut d = fragment.data.clone();
        let r = Remap { siren: &|n| map.sirens.get(&n).copied(), extra: &|n| map.extras.get(&n).copied().flatten(), node: &|n| map.nodes.get(n).cloned() };
        r.forms(self.forms(), &mut d);
        let part = PartInsert {
            name: part.into(),
            data: d,
            sirens: map.sirens.iter().map(|(a, b)| Moved { from: *a, to: Some(*b) }).collect(),
            extras: map.extras.iter().map(|(a, b)| Moved { from: *a, to: *b }).collect(),
            nodes: map.nodes.iter().map(|(a, b)| MovedNode { from: a.clone(), to: b.clone() }).collect(),
        };
        let Some(mut v) = self.call("merge_part", vec![self.ctx_value(ctx), data.clone(), json!(part)])? else { return Ok(None) };
        if v.is_null() {
            return Ok(Some(Default::default()));
        }
        for k in ["filled", "skipped", "conflicts"] {
            if let Some(x) = v.get_mut(k) {
                *x = crate::runtime::empty_seq(x.take());
            }
        }
        let mut r: MergeResult = self.typed("merge_part", v)?;
        r.data = r.data.map(|d| self.complete(&d));
        Ok(Some(r))
    }
}

impl AddonManager {
    /// What the enabled add-ons would store with a part made of `nodes` (and what is below them).
    /// Show `fragments` as an offer, then `Library::save_part_with`.
    pub fn part_data(&self, scene: &Scene, nodes: &[usize], name: &str) -> PartData {
        let mut out = PartData::default();
        let having: Vec<_> = self.enabled_for(scene).into_iter().filter(|e| !e.native && scene.prop(&data_prop_key(e.id())).is_some()).collect();
        if having.is_empty() {
            return out;
        }
        let ctx = crate::context::build(scene);
        let part = contents(scene, nodes, name);
        for e in having {
            let id = e.id().to_string();
            let mut note = |t: String| out.notes.push((id.clone(), t));
            let a = match self.load(&id) {
                Ok(a) => a,
                Err(x) => {
                    note(x.to_string());
                    continue;
                }
            };
            match a.part_data(&ctx, &a.data(scene), &part) {
                Err(x) => note(x.to_string()),
                Ok(None) => note(format!("{} cannot store its data with a part", e.manifest.name)),
                Ok(Some((f, _))) if f.data.is_null() => note(format!("nothing in {} belongs to this part", e.manifest.name)),
                Ok(Some((fragment, lost))) => {
                    if lost > 0 {
                        note(format!("{lost} reference(s) to other parts of the car are left out"));
                    }
                    out.fragments.insert(id.clone(), fragment);
                }
            }
        }
        out
    }

    /// `Library::insert_asset` + the part's add-on data merged into the project's, as ONE undo
    /// step. Values the project already has are never replaced; the reports say what was filled,
    /// skipped or kept. `leave_out` = add-on ids whose data stays out. An add-on that is missing,
    /// switched off or fails leaves its data untouched and never stops the insert.
    pub fn insert_part(&self, lib: &Library, project: &mut Project, id: &AssetId, opts: &InsertOptions, leave_out: &[String]) -> Result<(InsertResult, Vec<PartMerge>)> {
        let perr = |e: upfit_library::Error| AddonError::Project(e.to_string());
        let part = lib.get(id).map_err(perr)?.meta.name;
        let mut reports = vec![];
        let mut ready = vec![];
        for (addon, f) in lib.addon_data(id).map_err(perr)?.into_iter().filter(|(a, _)| !leave_out.contains(a)) {
            let name = self.get(&addon).map_or_else(|| f.name.clone(), |e| e.manifest.name.clone());
            let loaded = match self.get(&addon) {
                None => Err("this add-on is not installed".to_string()),
                Some(_) if !self.is_enabled_for(&addon, project.scene()) => Err("this add-on is switched off for the project: switch it on and insert the part again to use its data".into()),
                Some(_) => self.load(&addon).map_err(|e| e.to_string()),
            };
            let error = loaded.as_ref().err().cloned();
            reports.push(PartMerge { addon, name, error, ..Default::default() });
            if let Ok(a) = loaded {
                ready.push((reports.len() - 1, a, f));
            }
        }
        let mut opts = opts.clone();
        opts.shift_extras |= ready.iter().any(|r| !r.2.extras.is_empty());
        let r = lib
            .insert_asset_with(project, id, &opts, &mut |scene, map| {
                let mut props = vec![];
                if ready.is_empty() {
                    return props;
                }
                let ctx = crate::context::build(scene);
                for (i, a, f) in &ready {
                    let out = &mut reports[*i];
                    let before = a.data(scene);
                    match a.merge_part(&ctx, &before, &part, f, map) {
                        Err(e) => out.error = Some(e.to_string()),
                        Ok(None) => out.error = Some("this add-on cannot merge the data of a part".into()),
                        Ok(Some(m)) => {
                            if let Some(d) = m.data.filter(|d| *d != before) {
                                props.push((data_prop_key(a.id()), d.to_string()));
                            }
                            (out.filled, out.skipped, out.conflicts) = (m.filled, m.skipped, m.conflicts);
                        }
                    }
                }
                props
            })
            .map_err(perr)?;
        Ok((r, reports))
    }
}

/// Sirens, extras and nodes the typed fields of `data` name.
fn used(forms: &[FormSpec], data: &Value) -> (Vec<u32>, Vec<u32>, Vec<String>) {
    use std::cell::RefCell;
    let (s, e, n) = (RefCell::new(BTreeSet::new()), RefCell::new(BTreeSet::new()), RefCell::new(BTreeSet::new()));
    let note = |set: &RefCell<BTreeSet<u32>>, x: u32| {
        set.borrow_mut().insert(x);
        Some(x)
    };
    let r = Remap {
        siren: &|x| note(&s, x),
        extra: &|x| note(&e, x),
        node: &|x| {
            n.borrow_mut().insert(x.to_string());
            Some(x.to_string())
        },
    };
    r.forms(forms, &mut data.clone());
    (s.into_inner().into_iter().collect(), e.into_inner().into_iter().collect(), n.into_inner().into_iter().collect())
}

// ------------------------------------------------------------------ upfit.merge_form

/// Equal, with 3 = 3.0 (Lua does not keep the difference) and `{}` = `[]`.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
        (Value::Array(x), Value::Object(y)) | (Value::Object(y), Value::Array(x)) => x.is_empty() && y.is_empty(),
        _ => a == b,
    }
}

fn show(f: &Field, v: &Value) -> String {
    match (&f.kind, v) {
        (FieldKind::Enum { options }, v) => options.iter().find(|o| Some(o.value.as_str()) == v.as_str()).map_or_else(|| v.to_string(), |o| o.label.clone()),
        (_, Value::Bool(b)) => if *b { "on" } else { "off" }.into(),
        (_, Value::String(s)) => format!("'{s}'"),
        (_, Value::Null) => "none".into(),
        (FieldKind::List { .. }, Value::Array(a)) => format!("{} row(s)", a.len()),
        (_, Value::Array(a)) => a.iter().map(Value::to_string).collect::<Vec<_>>().join(", "),
        (_, v) => v.to_string(),
    }
}

/// Fill the project's form with a part's: a field that is still at its default takes the part's
/// value, `extras` fields get the part's numbers added, anything else the user set stays and is
/// reported. Returns (form, filled, conflicts).
pub fn merge_form(form: &FormSpec, mine: &Value, theirs: &Value, skip: &[String]) -> (Value, Vec<MergeNote>, Vec<MergeNote>) {
    let mut out = form.fill_defaults(mine);
    let (mut filled, mut conflicts) = (vec![], vec![]);
    for f in form.fields().filter(|f| f.stored() && !skip.contains(&f.id)) {
        let Some(new) = theirs.get(&f.id) else { continue };
        let old = &out[&f.id];
        let default = f.default_value();
        if same(old, new) || same(new, &default) {
            continue;
        }
        let note = |to: &mut Vec<MergeNote>, message: String| to.push(MergeNote { field: Some(f.id.clone()), message });
        if let (FieldKind::Extras, Some(new)) = (&f.kind, new.as_array()) {
            let mut all = old.as_array().cloned().unwrap_or_default();
            // by key, not pair by pair: a script decides how long these lists are
            let key = |v: &Value| v.as_f64().map_or_else(|| v.to_string(), |n| n.to_string());
            let have: BTreeSet<String> = all.iter().map(key).collect();
            let added: Vec<Value> = new.iter().filter(|n| !have.contains(&key(n))).cloned().collect();
            if !added.is_empty() {
                note(&mut filled, format!("{}: added {}", f.label, show(f, &json!(added))));
                all.extend(added);
                out[&f.id] = json!(all);
            }
        } else if same(old, &default) || old.is_null() {
            note(&mut filled, format!("{}: {}", f.label, show(f, new)));
            out[&f.id] = new.clone();
        } else {
            note(&mut conflicts, format!("{}: kept {}, the part has {}", f.label, show(f, old), show(f, new)));
        }
    }
    (out, filled, conflicts)
}

/// `upfit.merge_form(form, mine, theirs [, {skip = {ids}}])`.
pub(crate) fn install(lua: &Lua, up: &Table) -> mlua::Result<()> {
    let f = lua.create_function(|lua, (form, mine, theirs, o): (LuaValue, LuaValue, LuaValue, Option<Table>)| {
        let budget = crate::runtime::Budget::of(lua)?;
        let json = |v: &LuaValue| crate::convert::to_json(lua, &budget, v);
        let form: FormSpec = serde_json::from_value(json(&form)?).map_err(|e| mlua::Error::runtime(format!("merge_form: the first argument must be a form: {e}")))?;
        let skip: Vec<String> = o.map(|o| o.get::<Option<Vec<String>>>("skip")).transpose()?.flatten().unwrap_or_default();
        let (mine, theirs) = (json(&mine)?, json(&theirs)?);
        let (data, filled, conflicts) = merge_form(&form, &mine, &theirs, &skip);
        lua.to_value_with(&json!({"data": data, "filled": filled, "conflicts": conflicts}), ser_opts())
    })?;
    up.raw_set("merge_form", f)
}

/// Every `readonly` field of the add-on's forms with its text: `form id/field id`, and
/// `form id/list id/field id` inside a list.
pub(crate) fn read_only_values(forms: &[FormSpec], ctx: &VehicleContext) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for form in forms {
        for f in form.fields() {
            let mut add = |key: String, f: &Field| {
                if let FieldKind::ReadOnly { value } = &f.kind {
                    out.insert(key, crate::context::read_only(ctx, value));
                }
            };
            add(format!("{}/{}", form.id, f.id), f);
            if let FieldKind::List { fields, .. } = &f.kind {
                fields.iter().for_each(|x| add(format!("{}/{}/{}", form.id, f.id, x.id), x));
            }
        }
    }
    out
}
