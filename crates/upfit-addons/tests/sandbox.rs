//! Sandbox + runtime: hostile scripts fail cleanly within the limits and the host stays alive.

mod common;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use upfit_addons::{AddonError, Limits, LoadedAddon};
use upfit_sdk::Layout;

const MANIFEST: &str = "id = \"evil\"\nname = \"Evil\"\nversion = \"1.0.0\"\nupfit_api = \"1\"\ncapabilities = [\"forms\", \"validate\", \"export\", \"actions\"]\n";

fn addon(body: &str) -> Result<LoadedAddon, AddonError> {
    let mut f = BTreeMap::new();
    f.insert("addon.toml".to_string(), MANIFEST.to_string());
    f.insert("main.lua".to_string(), body.to_string());
    f.insert("helper.lua".to_string(), "return { twice = function(x) return 2 * x end }".to_string());
    LoadedAddon::from_files(f, Limits { instructions: 20_000_000, time: Duration::from_secs(2), memory: 16 << 20 })
}

/// Script whose `validate` runs `code`.
fn run(code: &str) -> Result<serde_json::Value, AddonError> {
    let a = addon("return {}").unwrap();
    a.eval(code)
}

fn script_err(r: Result<serde_json::Value, AddonError>) -> String {
    match r {
        Err(AddonError::Script { message, .. }) => message,
        other => panic!("expected a script error, got {other:?}"),
    }
}

#[test]
fn example_loads_with_declarations() {
    let a = LoadedAddon::from_dir(&common::example_dir(), Limits::default()).unwrap();
    assert_eq!(a.id(), "hello");
    assert_eq!(a.forms().len(), 1);
    assert_eq!(a.spec().actions[0].id, "reset");
    let d = a.defaults();
    assert_eq!(d["hello"]["greeting"], "Hello");
    assert_eq!(d["hello"]["loud"], false);
    assert!(d["hello"]["lamp"].is_null());
}

#[test]
fn no_io_os_debug_package_or_bytecode() {
    for (code, needle) in [
        ("return io.open('x.txt', 'w')", "io"),
        ("return os.execute('calc')", "os"),
        ("return debug.getinfo(1)", "debug"),
        ("return package.loadlib('x.dll', 'f')", "package"),
        ("return load('return 1')", "load"),
        ("return dofile('x.lua')", "dofile"),
        ("return string.dump(function() end)", "dump"),
        ("return coroutine.create(function() end)", "coroutine"),
    ] {
        let m = script_err(run(code));
        assert!(m.contains(needle) || m.contains("nil"), "{code}: {m}");
    }
    // require: only the add-on's own Lua files, never C modules / system libraries
    let m = script_err(run("return require('socket.core')"));
    assert!(m.contains("not found in this add-on"), "{m}");
    let m = script_err(run("return require('lfs')"));
    assert!(m.contains("not found in this add-on"), "{m}");
    assert_eq!(run("return require('helper').twice(21)").unwrap(), serde_json::json!(42));
}

#[test]
fn infinite_loop_hits_the_limit_and_host_survives() {
    let a = addon("return {}").unwrap();
    for code in ["while true do end", "while true do pcall(function() while true do end end) end", "local function f() return f() end return f()"] {
        let t = Instant::now();
        let r = a.eval(code);
        assert!(matches!(r, Err(AddonError::Limit { .. })), "{code}: {r:?}");
        assert!(t.elapsed() < Duration::from_secs(5), "{code} took {:?}", t.elapsed());
    }
    // next call gets a fresh budget
    assert_eq!(a.eval("return 1 + 1").unwrap(), serde_json::json!(2));
}

#[test]
fn time_limit_alone_stops_a_slow_script() {
    let mut a = addon("return {}").unwrap();
    a.set_limits(Limits { instructions: u64::MAX, time: Duration::from_millis(300), memory: 16 << 20 });
    let t = Instant::now();
    let r = a.eval("while true do end");
    assert!(matches!(&r, Err(AddonError::Limit { what, .. }) if what == "time"), "{r:?}");
    assert!(t.elapsed() < Duration::from_secs(3));
}

#[test]
fn huge_allocation_is_a_clean_memory_error() {
    let a = addon("return {}").unwrap();
    for code in ["local s = string.rep('x', 512 * 1024 * 1024) return #s", "local t = {} for i = 1, 1e9 do t[i] = {i} end return #t", "local s = 'x' while true do s = s .. s end"] {
        let r = a.eval(code);
        assert!(matches!(&r, Err(AddonError::Limit { what, .. }) if what == "memory" || what == "instruction"), "{code}: {r:?}");
    }
    assert_eq!(a.eval("return 'alive'").unwrap(), serde_json::json!("alive"));
}

#[test]
fn broken_scripts_are_errors_not_panics() {
    assert!(matches!(addon("return {"), Err(AddonError::Script { .. })));
    assert!(matches!(addon("error('boom')"), Err(AddonError::Script { .. })));
    assert!(matches!(addon("return 42"), Err(AddonError::Data { .. })));
    assert!(matches!(addon("return { forms = { { title = 'no id' } } }"), Err(AddonError::Data { .. })));
    assert!(matches!(addon("while true do end"), Err(AddonError::Limit { .. })));
    // runtime errors inside host calls
    let a = addon("return { validate = function() error('bad validator') end, export = function() return { { path = 1 } } end }").unwrap();
    let s = common::police_scene("x");
    assert!(matches!(a.validate(&s), Err(AddonError::Script { .. })));
    assert!(matches!(a.export_files(&s, Layout::Fivem), Err(AddonError::Data { .. })));
    // capability gate
    assert!(matches!(a.preview_states(&s), Err(AddonError::Capability(..))));
}

#[test]
fn eval_data_has_no_functions() {
    let a = addon("return {}").unwrap();
    assert_eq!(a.eval("return upfit.eval_data('return {a = 1}, {b = 2}')").unwrap(), serde_json::json!([{ "a": 1 }, { "b": 2 }]));
    let m = script_err(a.eval("return upfit.eval_data('return print(1)')"));
    assert!(m.contains("nil"), "{m}");
    assert_eq!(a.eval("return #upfit.eval_data('return os, io, upfit')").unwrap(), serde_json::json!(0));
    assert!(matches!(a.eval("return upfit.eval_data('while true do end')"), Err(AddonError::Limit { .. })));
    assert_eq!(a.eval("return upfit.quote('a\"b\\n')").unwrap(), serde_json::json!("\"a\\\"b\\n\""));
}

#[test]
fn logs_are_collected() {
    let a = LoadedAddon::from_dir(&common::example_dir(), Limits::default()).unwrap();
    a.validate(&common::police_scene("x")).unwrap();
    assert!(a.logs().iter().any(|l| l.contains("[hello] info: validated 0 finding(s)")), "{:?}", a.logs());
}
