//! Script values -> host values with limits. Tables come from
//! scripts, so their depth and size cannot be trusted: a table 300,000 levels deep would overflow
//! the host's stack, and sixty nested tables that each hold the next one twice are 2^60 values.
//! The metatables are ignored and nothing of the script runs here.

use mlua::{Lua, LuaSerdeExt, Table, Value as LuaValue};
use serde_json::{Map, Number, Value};

use crate::runtime::Budget;

/// Tables inside tables a script may hand to the host.
pub const MAX_DEPTH: usize = 64;
/// Host bytes one value costs at least.
const VALUE: usize = 96;

/// JSON of `v`. Lists are tables with a value at 1, everything else is an object with text keys.
pub(crate) fn to_json(lua: &Lua, budget: &Budget, v: &LuaValue) -> mlua::Result<Value> {
    let mut c = Convert { lua, budget, array_mt: None, count: 0 };
    c.go(v, 0)
}

struct Convert<'a> {
    lua: &'a Lua,
    budget: &'a Budget,
    /// address of the metatable that marks the empty lists the host made
    array_mt: Option<usize>,
    count: u32,
}

fn err<T>(m: impl Into<String>) -> mlua::Result<T> {
    Err(mlua::Error::runtime(m.into()))
}

impl Convert<'_> {
    fn text(&self, s: &mlua::String) -> mlua::Result<String> {
        self.budget.charge(s.as_bytes().len())?;
        match s.to_str() {
            Ok(t) => Ok(t.to_string()),
            Err(_) => err("a text that is not valid UTF-8"),
        }
    }

    fn is_list(&mut self, t: &Table) -> bool {
        let Some(mt) = t.metatable() else { return false };
        let own = *self.array_mt.get_or_insert_with(|| self.lua.array_metatable().to_pointer() as usize);
        mt.to_pointer() as usize == own
    }

    fn go(&mut self, v: &LuaValue, depth: usize) -> mlua::Result<Value> {
        self.budget.charge(VALUE)?;
        self.count += 1;
        if self.count.is_multiple_of(4096) {
            self.budget.check()?;
        }
        Ok(match v {
            LuaValue::Nil => Value::Null,
            LuaValue::Boolean(b) => Value::Bool(*b),
            LuaValue::Integer(i) => Value::Number((*i).into()),
            LuaValue::Number(n) => Number::from_f64(*n).map_or(Value::Null, Value::Number),
            LuaValue::String(s) => Value::String(self.text(s)?),
            LuaValue::LightUserData(u) if u.0.is_null() => Value::Null,
            LuaValue::Table(t) => {
                if depth >= MAX_DEPTH {
                    return err(format!("tables nested deeper than {MAX_DEPTH} levels, or a table that contains itself"));
                }
                let n = t.raw_len();
                if n > 0 || self.is_list(t) {
                    let mut out = vec![];
                    for i in 1..=n {
                        let x: LuaValue = t.raw_get(i)?;
                        if x.is_nil() {
                            break;
                        }
                        out.push(self.go(&x, depth + 1)?);
                    }
                    Value::Array(out)
                } else {
                    let mut out = Map::new();
                    for p in t.pairs::<LuaValue, LuaValue>() {
                        let (k, x) = p?;
                        let LuaValue::String(k) = &k else { return err(format!("a table key must be text, found a {}", k.type_name())) };
                        out.insert(self.text(k)?, self.go(&x, depth + 1)?);
                    }
                    Value::Object(out)
                }
            }
            v => return err(format!("unsupported value type `{}`", v.type_name())),
        })
    }
}
