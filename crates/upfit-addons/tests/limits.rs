//! The proof-of-concept scripts of the security review and
//! the ones found while fixing them. Each must end as an ordinary add-on error in time, on a
//! thread with the 1 MiB stack a Windows main thread has.

mod common;

use std::alloc::{GlobalAlloc, Layout as Mem, System};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mlua::{Lua, MultiValue};
use serde_json::json;
use upfit_addons::{AddonError, Limits, LoadedAddon};

/// Counts live bytes: the host's and the Lua heap's (mlua allocates through Rust).
struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(n: usize) {
    PEAK.fetch_max(LIVE.fetch_add(n, Ordering::Relaxed) + n, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Mem) -> *mut u8 {
        grew(l.size());
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Mem) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Mem, n: usize) -> *mut u8 {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        grew(n);
        System.realloc(p, l, n)
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// One hostile script at a time: they measure time and memory.
static ONE: Mutex<()> = Mutex::new(());

fn files(body: &str) -> BTreeMap<String, String> {
    let caps = "id = \"evil\"\nname = \"Evil\"\nversion = \"1.0.0\"\nupfit_api = 2\ncapabilities = [\"forms\", \"validate\", \"commands\", \"scene.read\", \"scene.edit\"]\n";
    BTreeMap::from([("addon.toml".to_string(), caps.to_string()), ("main.lua".to_string(), body.to_string()), ("again.lua".to_string(), "return require('again')".to_string())])
}

/// Run `f` on a 1 MiB stack; panics when it takes longer than `secs`. Returns the time and the
/// most bytes that were live on top of the ones before.
fn within<T: Send + 'static>(secs: u64, name: &str, f: impl FnOnce() -> T + Send + 'static) -> (T, Duration, usize) {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (tx, rx) = std::sync::mpsc::channel();
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let t = Instant::now();
    std::thread::Builder::new().stack_size(1 << 20).spawn(move || tx.send(f())).unwrap();
    let r = rx.recv_timeout(Duration::from_secs(secs)).unwrap_or_else(|e| panic!("{name}: no answer in {secs} s ({e})"));
    let (took, peak) = (t.elapsed(), PEAK.load(Ordering::Relaxed).saturating_sub(before));
    println!("{name:<28} {:>6} ms  {:>4} MiB", took.as_millis(), peak >> 20);
    (r, took, peak)
}

/// `validate()` running `code` with the default limits.
fn validate(code: &str) -> Result<(), AddonError> {
    let a = LoadedAddon::from_files(files(&format!("return {{ validate = function(ctx, data)\n{code}\nreturn {{}} end }}")), Limits::default())?;
    let r = a.validate(&common::police_scene("x")).map(|_| ());
    assert_eq!(a.eval("return 1 + 1").unwrap(), json!(2), "the add-on still works after {r:?}");
    r
}

fn is_limit(r: &Result<(), AddonError>, what: &str) -> bool {
    matches!(r, Err(AddonError::Limit { what: w, .. }) if w == what)
}

// ------------------------------------------------------------------------------- S9: hangs --

#[test]
fn s9_hangs_end_in_time() {
    let cases: &[(&str, &str)] = &[
        ("pattern", "local s = ('a'):rep(200000) s:find(('.-'):rep(6) .. 'b')"),
        ("pattern in pcall", "while true do pcall(string.find, ('a'):rep(200000), ('.-'):rep(6) .. 'b') end"),
        ("match", "string.match(('a'):rep(200000), ('a*'):rep(9) .. 'b')"),
        ("gmatch", "for x in (('a'):rep(200000)):gmatch(('.-'):rep(6) .. 'b') do end"),
        ("gsub", "(('a'):rep(200000)):gsub(('.-'):rep(6) .. 'b', '')"),
        ("balance", "for _ = 1, 100 do (('('):rep(200000)):find('%b()') end"),
        ("plain search", "(('a'):rep(20000000)):find(('a'):rep(10000000) .. 'b', 1, true)"),
        ("long class", "(('a'):rep(2000000)):find('[' .. ('b'):rep(2000000) .. ']')"),
        // C loops that never touch a Lua instruction
        ("table.move", "table.move({}, 1, math.maxinteger - 1, 2, {})"),
        ("table.insert len", "table.insert(setmetatable({}, { __len = function() return 1 << 60 end }), 1, 1)"),
        ("table.remove len", "table.remove(setmetatable({}, { __len = function() return 1 << 60 end }), 1)"),
        ("sort huge", "local s = ('a'):rep(9000000) local t = {} for i = 1, 200000 do t[i] = s end table.sort(t)"),
        ("sort with C", "local a, b = ('a'):rep(9000000), 'a' b = b:rep(9000000) local t = {} for i = 1, 200000 do t[i] = i % 2 == 0 and a or b end table.sort(t, rawequal)"),
        ("__close after the limit", "local mt = {} mt.__close = function() while true do end end local function f(n) local x <close> = setmetatable({}, mt) if n > 0 then f(n - 1) end while true do end end f(150)"),
        ("closing value of a for loop", "local mt = {} mt.__close = function() while true do end end for _ in function() return 1 end, nil, nil, setmetatable({}, mt) do end"),
        ("loop", "while true do end"),
        ("loop in pcall", "while true do pcall(function() while true do end end) end"),
        ("loop in __tostring", "upfit.log(setmetatable({}, { __tostring = function() while true do end end }))"),
        ("xml_write of shared kids", "local n = { name = 'a' } for i = 1, 60 do n = { name = 'a', kids = { n, n } } end while true do pcall(upfit.xml_write, n) end"),
    ];
    for (name, code) in cases {
        let code = code.to_string();
        let (r, took, _) = within(20, name, move || validate(&code));
        assert!(is_limit(&r, "time") || is_limit(&r, "instruction"), "{name}: {r:?}");
        assert!(took < Duration::from_secs(5), "{name} took {took:?}");
    }
}

#[test]
fn s9_endless_table_calls_are_errors() {
    let (r, took, _) = within(20, "rep of nothing", || validate("assert((''):rep(math.maxinteger) == '')"));
    assert!(r.is_ok() && took < Duration::from_secs(1), "{r:?}");
    for (name, code, says) in [
        ("concat of concat", "local t = {} setmetatable(t, { __index = table.concat }) table.concat(t, '', 1, math.maxinteger)", "too many values"),
        ("concat below zero", "table.concat({}, '', math.mininteger, math.maxinteger)", "too many values"),
        ("huge format", "string.format('%q', ('\\0'):rep(5000000))", "4 MiB"),
    ] {
        let (r, took, _) = within(20, name, move || validate(code));
        assert!(matches!(&r, Err(AddonError::Script { message, .. }) if message.contains(says)), "{name}: {r:?}");
        assert!(took < Duration::from_secs(2), "{name} took {took:?}");
    }
}

/// `__gc` runs where Lua switches the hook off, so scripts cannot set one.
#[test]
fn s9_no_finalizers() {
    let (r, took, _) = within(20, "gc in a call", || validate("setmetatable({}, { __gc = function() while true do end end })"));
    assert!(matches!(&r, Err(AddonError::Script { message, .. }) if message.contains("__gc")), "{r:?}");
    assert!(took < Duration::from_secs(2));
    let (r, _, _) = within(20, "gc at load", || LoadedAddon::from_files(files("setmetatable({}, { __gc = function() while true do end end }) return {}"), Limits::default()).map(|_| ()));
    assert!(matches!(&r, Err(AddonError::Script { message, .. }) if message.contains("__gc")), "{r:?}");
    // set later: Lua only marks an object when its metatable is set, so this never runs
    let (r, _, _) = within(20, "gc set later", || validate("local mt = {} for i = 1, 1000 do setmetatable({}, mt) end mt.__gc = function() while true do end end for i = 1, 1000000 do local t = {} end"));
    assert_eq!(r, Ok(()));
    // ordinary metatables, and the ones of texts, work
    assert_eq!(validate("local C = {} C.__index = C function C:x() return 7 end assert(setmetatable({}, C):x() == 7 and getmetatable('').__index == string)"), Ok(()));
}

/// No coroutines (their own Lua thread would have no hook), in any library table.
#[test]
fn s9_no_coroutines() {
    assert_eq!(validate("assert(coroutine == nil and debug == nil and load == nil and collectgarbage == nil)\nfor _, t in pairs({ string, table, math, utf8, upfit }) do for k in pairs(t) do assert(k ~= 'wrap' and k ~= 'create' and k ~= 'resume') end end"), Ok(()));
}

// --------------------------------------------------------------------------- S9: data files --

/// `text` as a Lua string literal.
fn quoted(text: &str) -> String {
    text.bytes().fold("\"".to_string(), |s, b| format!("{s}\\{b:03}")) + "\""
}

/// `upfit.eval_data` still runs the file, in an empty environment: nothing of the add-on or of
/// Lua's libraries is in reach but the methods of texts, and those are the guarded ones.
#[test]
fn data_files_reach_nothing() {
    let a = LoadedAddon::from_files(files("return {}"), Limits::default()).unwrap();
    let data = |t: &str| a.eval(&format!("return upfit.eval_data({})", quoted(t)));
    assert_eq!(data("local t = {} for i = 1, 3 do t[i] = i * 2 end return t, 'x'").unwrap(), json!([[2, 4, 6], "x"]));
    assert_eq!(data("return { upfit == nil and string == nil and setmetatable == nil and pcall == nil and require == nil and _G == nil }").unwrap(), json!([[true]]));
    assert!(matches!(data("return function() end"), Err(AddonError::Data { message, .. }) if message.contains("function")));
    for (code, says) in [("upfit.eval_data(('x'):rep(4194305))", "larger than 4 MiB"), ("upfit.eval_data('\\27Lua')", "binary"), ("upfit.eval_data('return ' .. ('{'):rep(100000))", "overflow")] {
        let (r, took, _) = within(20, code, move || validate(code));
        assert!(matches!(&r, Err(AddonError::Script { message, .. }) if message.contains(says)), "{code}: {r:?}");
        assert!(took < Duration::from_secs(1), "{code} took {took:?}");
    }
}

/// The review's route: the config file of someone else, through the built-in importer.
#[test]
fn s9_ulc_file_with_a_loop() {
    for text in ["while true do end", "local s = ('a'):rep(200000) return { s:find(('.-'):rep(6) .. 'b') }", "local s = ('a'):rep(200000) while true do s:gsub(('.-'):rep(6) .. 'b', '') end", "return { ('x'):rep(1 << 40) }"] {
        let (r, took, _) = within(20, "ulc import", move || {
            let a = upfit_addons::AddonManager::open(common::tmp("ulcloop")).unwrap().load("ulc").unwrap();
            a.import("ulc_lua", text, &common::police_scene("x")).map(|_| ())
        });
        assert!(is_limit(&r, "time") || is_limit(&r, "instruction") || text.contains("<<") && r.is_err(), "{text}: {r:?}");
        assert!(took < Duration::from_secs(5), "{text} took {took:?}");
    }
}

// ----------------------------------------------------------------------- S10: stack overflow --

#[test]
fn s10_deep_input_is_an_error() {
    let deep = "local t = {} local r = t for i = 1, 300000 do t.a = {} t = t.a end ";
    let script = |r: &Result<(), AddonError>, says: &str| matches!(r, Err(AddonError::Script { message, .. } | AddonError::Data { message, .. } | AddonError::Refused { message, .. }) if message.contains(says));
    for (name, code, says) in [
        ("xml_parse 20,000 deep", "upfit.xml_parse(('<a>'):rep(20000))".to_string(), "deeper than 64"),
        ("xml_parse 1,000,000 deep", "upfit.xml_parse(('<a>'):rep(1000000))".to_string(), "deeper than 64"),
        ("return 300,000 deep", format!("{deep} do return {{ r }} end"), "deeper than 64"),
        ("return a cycle", "local t = {} t.t = t do return { t } end".to_string(), "contains itself"),
        ("siren_block deep", format!("{deep} upfit.siren_block(r)"), "deeper than 64"),
        ("merge_form deep", format!("{deep} upfit.merge_form(r, r, r)"), "deeper than 64"),
        ("xml_write deep", "local n = { name = 'a' } for i = 1, 100000 do n = { name = 'a', kids = { n } } end upfit.xml_write(n)".to_string(), "deeper than 64"),
        ("pattern deep", "string.find(('a'):rep(20000), ('a?'):rep(20000))".to_string(), "pattern too complex"),
        ("pcall in pcall", "local function f() local ok, e = pcall(f) if not ok then error(e, 0) end end f()".to_string(), "overflow"),
        ("gsub in gsub", "local function f(x) return (x:gsub('.', f)) end f('a')".to_string(), "overflow"),
        ("sort in sort", "local function f() table.sort({ 3, 2, 1 }, f) end f()".to_string(), "overflow"),
        ("require itself", "require('again')".to_string(), "overflow"),
        ("tostring in tostring", "local mt = {} mt.__tostring = function(t) return tostring(t) end tostring(setmetatable({}, mt))".to_string(), "overflow"),
        ("lua recursion", "local function f() return 1 + f() end f()".to_string(), "overflow"),
    ] {
        let (r, took, _) = within(20, name, move || validate(&code));
        assert!(script(&r, says) || name == "lua recursion" && is_limit(&r, "memory"), "{name}: {r:?}");
        assert!(took < Duration::from_secs(4), "{name} took {took:?}");
    }
}

/// lua.org/bugs.html: an iterator used again after an error corrupted its state (5.3 to 5.5.0).
#[test]
fn s10_gmatch_after_an_error() {
    for n in [20_000, 200_000] {
        let (r, took, _) = within(20, "gmatch reused", move || {
            let a = LoadedAddon::from_files(files("return {}"), Limits::default()).unwrap();
            a.eval(&format!("local iter = string.gmatch(string.rep('a', {n}), string.rep('a?', {n})) local ok, e = pcall(iter) local ok2, e2 = pcall(iter) return {{ ok, tostring(e), ok2, tostring(e2) }}"))
        });
        let v = r.unwrap();
        assert!(v[0] == json!(false) && v[1].as_str().unwrap().contains("pattern too complex") && v[2] == json!(true) && v[3] == json!("nil"), "{v}");
        assert!(took < Duration::from_secs(2));
    }
}

// ---------------------------------------------------------------------------- S11: host memory --

#[test]
fn s11_host_memory_is_capped() {
    const CAP: usize = 200 << 20;
    let twice = "local t = { 'x' } for i = 1, 60 do t = { t, t } end ";
    for (name, code) in [
        ("log 100 x 20 MB", "for i = 1, 100 do upfit.log(('x'):rep(20000000)) end".to_string()),
        ("log a million lines", "for i = 1, 1000000 do upfit.log('line', i) end".to_string()),
        ("xml 3 million elements", "upfit.xml_parse('<a>' .. ('<b/>'):rep(3000000) .. '</a>')".to_string()),
        ("xml 1 million elements", "upfit.xml_parse('<a>' .. ('<b/>'):rep(1000000) .. '</a>')".to_string()),
        ("xml 190,000 elements", "upfit.xml_parse('<a>' .. ('<b/>'):rep(190000) .. '</a>')".to_string()),
        ("shared tables", format!("{twice} do return t end")),
        ("shared tables in a form", format!("{twice} upfit.merge_form(t, t, t)")),
        ("many findings", "local t = {} for i = 1, 400000 do t[i] = { severity = 'error', code = 'x', message = 'm' } end do return t end".to_string()),
        ("same text 100,000 times", "local s, t = ('x'):rep(1000000), {} for i = 1, 100000 do t[i] = s end do return t end".to_string()),
        ("gsub that grows", "(('a'):rep(1000000)):gsub('a', ('b'):rep(1000000))".to_string()),
        ("quote", "upfit.quote(('\\1'):rep(20000000))".to_string()),
        ("indent of 1 MB", "local n = { name = 'a' } for i = 1, 60 do n = { name = 'a', kids = { n } } end upfit.xml_write(n, { indent = (' '):rep(1000000) })".to_string()),
        ("error of 30 MB", "error(('x'):rep(30000000))".to_string()),
        ("900,000 arguments", "local t = {} for i = 1, 900000 do t[i] = t end upfit.log(table.unpack(t))".to_string()),
    ] {
        let (r, took, peak) = within(30, name, move || validate(&code));
        assert!(peak < CAP, "{name}: {} MiB, {r:?}", peak >> 20);
        assert!(took < Duration::from_secs(5), "{name} took {took:?}");
        if let Err(AddonError::Script { message, .. }) = &r {
            assert!(message.len() <= 4096);
        }
        assert!(r.is_err() || name.starts_with("log") || name.contains("190,000") || name.contains("arguments"), "{name} went through");
    }
}

#[test]
fn log_lines_are_cut_and_counted() {
    let a = LoadedAddon::from_files(files("return {}"), Limits::default()).unwrap();
    a.eval("upfit.log('a', nil, 1.5, true, ('ü'):rep(5000)) for i = 1, 500 do upfit.warn(i) end").unwrap();
    let l = a.logs();
    assert_eq!(l.len(), 201);
    assert!(l[0].starts_with("[evil] info: a nil 1.5 true üü") && l[0].len() < 4200 && l[0].ends_with("..."));
    assert_eq!(l[199], "[evil] warn: 199");
    assert!(l[200].contains("left out"));
    for _ in 0..10 {
        a.eval("for i = 1, 500 do upfit.log(i) end").unwrap();
    }
    assert_eq!(a.logs().len(), 1000);
}

/// Changes an action asks for are kept until it ends: together they stay below a cap.
#[test]
fn edits_count_against_a_cap() {
    let run = |name: &'static str, body: &str| {
        let main = format!("return {{ commands = {{ {{ id = 'go', title = 'Go' }} }}, command = function() local scene = upfit.scene {body} end }}");
        within(30, name, move || {
            let mut a = LoadedAddon::from_files(files(&main), Limits::default()).unwrap();
            a.set_edit_allowed(true);
            let s = common::police_scene("x");
            a.run_command(upfit_addons::DocView::new(&s), "go", &serde_json::Value::Null, None).map(|_| ())
        })
    };
    let (r, _, peak) = run("4,000 properties of 1 MB", "local s = ('x'):rep(1000000) for i = 1, 4000 do scene.set_prop(0, 'k' .. i, s) end");
    assert!(matches!(&r, Err(AddonError::Refused { message, .. }) if message.contains("128 MiB of properties")), "{r:?}");
    assert!(peak < 300 << 20, "{} MiB", peak >> 20);
    // a part copied into itself is refused; copies of a group that holds the copies double
    let (r, _, _) = run("copy into itself", "local id = scene.find('extra_1') scene.duplicate(id, { parent = id, instance = true })");
    assert!(matches!(&r, Err(AddonError::Refused { message, .. }) if message.contains("part of what is copied")), "{r:?}");
    let (r, took, peak) = run("copies of copies", "local id = scene.find('extra_1') local top = scene.create_dummy({ name = 'g' }) scene.reparent(id, top) for i = 1, 60 do local copy = scene.duplicate(top, { instance = true }) scene.reparent(copy, top) end");
    assert!(matches!(&r, Err(AddonError::Refused { message, .. }) if message.contains("20000 parts")) || is_limit(&r, "time"), "{r:?}");
    assert!(took < Duration::from_secs(8) && peak < 300 << 20, "{took:?} {}", peak >> 20);
}

// ------------------------------------------------------------------- same results as plain Lua --

/// The replaced functions against the originals of the bundled Lua.
#[test]
fn replaced_functions_behave_like_lua() {
    let subjects = ["", "a", "hello world", "  key = value ; k2=v2 ", "(a(b)c)(d", "door_dside_f_L0 [COL]", "a.b.c", "x\\0y%z-[]^$", "THE (quick) fox", "2024-01-31", "aaaab", "\\228\\246\\252 u", "[[x]]", "f(a,b) = %d"];
    let patterns = [
        "", "a", "a*", "a-", "a+", "a?", ".", ".-", ".*", "^a", "^", "$", "a$", "%a+", "%A+", "(%a+)", "()", "()%a()", "(%w+)%s*=%s*(%w+)", "%b()", "%b", "%bx", "%f[%w]%w+", "%f[%w", "%fa", "[%a_][%w_]*", "[^%s]+", "[a-c]+", "[c-a]", "[]]", "[^]]", "[a-]", "[%]]", "[", "[a", "[%", "%",
        "(a)%1", "%1", "(a", "a)", "(()a)", "(.)(.)(.)", "%s+$", "^%s*(.-)%s*$", "%d+-%d+", "[%d%-]+", "%z", "\\0", "%.", "%x%x", "%p", "%c", "%g+", "%u%l*", "((a)(b))", "(.-)%s", "^(.-)( %[COL%])$", "[%[%]]", "l+", "x*y*z*",
    ];
    let list = |v: &[&str]| v.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(", ");
    let code = format!(
        "local S, P, out = {{ {} }}, {{ {} }}, {{}}
        local function put(...)
          local t = {{}}
          for i = 1, select('#', ...) do
            local s, b = tostring((select(i, ...))), ''
            for k = 1, #s do local c = s:sub(k, k) b = b .. (c > '\\127' and '<' .. c:byte() .. '>' or c) end
            t[i] = b
          end
          out[#out + 1] = table.concat(t, '|')
        end
        local function try(name, f, ...)
          local r = {{ pcall(f, ...) }}
          -- error texts without the function name the C library puts in front
          put(name, table.unpack(r, 1, 12))
        end
        local up = setmetatable({{}}, {{ __index = function(_, k) return k == 'a' and 'A' or nil end }})
        for i, s in ipairs(S) do for j, p in ipairs(P) do
          local n = i .. ':' .. j
          for _, init in ipairs({{ 1, 2, -2, 0, 99 }}) do try('find' .. n, string.find, s, p, init) try('match' .. n, string.match, s, p, init) end
          try('plain' .. n, string.find, s, p, 1, true)
          for _, r in ipairs({{ '', '<%0>', '%1', '%%', '%2', up, string.upper }}) do try('gsub' .. n, string.gsub, s, p, r) try('gsub2' .. n, string.gsub, s, p, r, 2) end
          try('gmatch' .. n, function() local t = {{}} for a, b in string.gmatch(s, p) do t[#t + 1] = tostring(a) .. ',' .. tostring(b) if #t > 50 then break end end return table.concat(t, ';') end)
        end end
        local function list(...) return table.concat({{ ... }}, ',') end
        for n = 0, 4 do for pos = -1, 6 do
          local a, b, c = {{ 1, 2, 3, 4, table.unpack({{}}, 1, 0) }}, {{ 5, 6, 7 }}, {{}}
          for k = n + 1, 4 do a[k] = nil end
          try('ins' .. n .. pos, function() table.insert(a, pos, 9) return list(table.unpack(a)) end)
          for k = 1, n do c[k] = k end
          try('rem' .. n .. pos, function() local x = table.remove(c, pos) return tostring(x) .. '/' .. list(table.unpack(c)) end)
          try('move' .. n .. pos, function() return list(table.unpack(table.move(b, 1, n, pos + 2))) end)
          try('cat' .. n .. pos, function() return table.concat(b, '-', pos, n) end)
        end end
        local t = {{ 5, 3, 9, 1, 7, 2, 2 }} table.sort(t) put(table.concat(t, ' ')) table.sort(t, function(a, b) return a > b end) put(table.concat(t, ' '))
        local r = {{ 1, 2, 3 }} table.remove(r) table.insert(r, 8) table.insert(r, 1.0, 7) put(table.concat(r, ' ')) put(#r)
        put(('ab'):rep(3, '-'), ('x'):rep(0), ('x'):rep(-1), (5):rep(2)) put(string.format('%5.2f|%s|%q|%d', 1.5, nil, 'a\\n', 3))
        put(('Ab'):upper(), ('Ab'):lower(), ('ab'):reverse(), ('ab'):byte(1, -1)) put(utf8.len('\\228'), utf8.len('ab'), utf8.codepoint('ab', 1, 2))
        return out",
        list(&subjects),
        list(&patterns)
    )
    .replace("(5):rep(2)", "('5'):rep(2)");
    let plain: Vec<String> = Lua::new().load(code.as_str()).call(MultiValue::new()).unwrap();
    let a = LoadedAddon::from_files(files("return {}"), Limits { time: Duration::from_secs(60), ..Limits::default() }).unwrap();
    let ours: Vec<String> = serde_json::from_value(a.eval(&code).unwrap()).unwrap();
    assert!(plain.len() > 10_000 && plain.len() == ours.len(), "{} {}", plain.len(), ours.len());
    // error texts: the C functions add `bad argument #2 to 'insert'` details with their own names
    let norm = |s: &str| {
        let s = s.replace("runtime error: ", "");
        let s = s.split("\nstack traceback").next().unwrap_or("").trim_end_matches("|nil").to_string();
        match s.split_once("|false|") {
            Some((head, e)) => format!("{head}|false|{}", e.rsplit_once(": ").filter(|x| x.0.contains(']') || x.0.contains("eval") || x.0.contains("upfit:")).map_or(e, |x| x.1)),
            None => s,
        }
    };
    let bad: Vec<_> = plain.iter().zip(&ours).filter(|(a, b)| norm(a) != norm(b)).collect();
    assert!(bad.is_empty(), "{} of {} differ: {:#?}", bad.len(), plain.len(), &bad[..bad.len().min(12)]);
}
