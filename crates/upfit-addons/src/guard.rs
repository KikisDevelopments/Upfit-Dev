//! Installs `guard.lua`: the standard functions a script cannot use to outlast its limits.

use mlua::{ChunkMode, Lua, MultiValue, String as LuaString, Value};

use crate::pattern;
use crate::runtime::Budget;

const GUARD: &str = include_str!("guard.lua");

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let truthy = |v: &Value| !matches!(v, Value::Nil | Value::Boolean(false));
    let check = lua.create_function(|lua, ()| Budget::of(lua)?.check())?;
    let find = lua.create_function(move |lua, (s, p, i, plain): (LuaString, LuaString, Option<i64>, Value)| pattern::find(lua, &*Budget::of(lua)?, &s, &p, i, truthy(&plain), true))?;
    let matched = lua.create_function(|lua, (s, p, i): (LuaString, LuaString, Option<i64>)| pattern::find(lua, &*Budget::of(lua)?, &s, &p, i, false, false))?;
    let start = lua.create_function(|_, (s, i): (LuaString, Option<i64>)| Ok(pattern::gmatch_start(&s, i)))?;
    let step = lua.create_function(|lua, (s, p, at, last): (LuaString, LuaString, usize, Option<usize>)| pattern::gmatch_step(lua, &*Budget::of(lua)?, &s, &p, at, last))?;
    let gsub = lua.create_function(|lua, (s, p, r, n): (LuaString, LuaString, Value, Option<i64>)| pattern::gsub(lua, &*Budget::of(lua)?, &s, &p, &r, n))?;
    lua.load(GUARD).set_name("=upfit").set_mode(ChunkMode::Text).call::<()>(MultiValue::from_vec(vec![Value::Function(check), Value::Function(find), Value::Function(matched), Value::Function(start), Value::Function(step), Value::Function(gsub)]))
}
