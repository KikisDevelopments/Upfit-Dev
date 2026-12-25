//! Sandboxed Lua 5.4 runtime of one add-on.
//!
//! Sandbox: only the `base` (minus `dofile`, `loadfile`, `load`, `collectgarbage`), `table`,
//! `string` (minus `string.dump`), `math` and `utf8` libraries are opened; `io`, `os`,
//! `package`, `debug`, `coroutine` and C-module loading are absent. `require(name)` resolves only
//! `.lua` files shipped inside the add-on itself, run in the same sandbox. Chunks load in text
//! mode (no bytecode). Every host -> script call runs under [`Limits`]: an instruction budget
//! and a wall-clock deadline checked by a VM hook every 1,000 instructions, and a memory cap on
//! the Lua allocator. Once a limit trips, every further hook tick errors and `pcall` / `xpcall`
//! re-raise, so a script cannot swallow the abort.
//!
//! Host API (global `upfit`): `upfit.api` (the major the add-on targets), `upfit.addon_id`, `upfit.log(...)`,
//! `upfit.warn(...)`, `upfit.eval_data(text)` (evaluate a Lua *data* file such as an existing
//! `ulc.lua` in an empty, function-less environment; returns a list of its return values),
//! `upfit.quote(s)` (a Lua string literal).

use std::collections::BTreeMap;
use std::ffi::{c_int, c_void};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mlua::{ffi, ChunkMode, Function, Lua, LuaOptions, LuaSerdeExt, MultiValue, SerializeOptions, StdLib, String as LuaString, Table, Value as LuaValue};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use upfit_scene::edit::SceneEdit;
use upfit_scene::Scene;
use upfit_sdk::{data_prop_key, ActionResult, AddonSpec, Capability, ExportFile, FieldKind, Finding, FormSpec, Layout, Manifest, PermissionFile, PermissionVerdict, PreviewState, Severity, VehicleContext};

use crate::error::{AddonError, Result};

/// Per-call budgets of a script.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// VM instructions per host call.
    pub instructions: u64,
    /// Wall-clock time per host call.
    pub time: Duration,
    /// Lua heap cap (whole add-on state).
    pub memory: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { instructions: 200_000_000, time: Duration::from_secs(3), memory: 64 << 20 }
    }
}

/// Instructions between two looks at the clock. One instruction can take long (comparing two huge
/// texts), so this is also how far a script can run past its time.
const HOOK_EVERY: u32 = 100;
/// Bytes the host may keep for a script during one call, next to the script's own heap.
pub const HOST_MEMORY: usize = 64 << 20;
/// Log lines one call may write, and bytes of one line.
const LOG_LINES: usize = 200;
const LOG_LINE: usize = 4096;
/// Longest text for `upfit.eval_data` and `upfit.quote`.
const MAX_TEXT: usize = 4 << 20;
/// Text files of one add-on: how many, and their bytes together.
pub(crate) const MAX_FILES: usize = 1000;
pub(crate) const MAX_FILES_TOTAL: usize = 4 << 20;

#[derive(Default)]
pub(crate) struct Budget {
    used: AtomicU64,
    max: AtomicU64,
    pub(crate) deadline: Mutex<Option<Instant>>,
    tripped: Mutex<Option<String>>,
    flag: AtomicBool,
    /// host bytes of this call
    host: AtomicUsize,
    /// Lua heap cap, also the longest text the host builds for a script
    memory: AtomicUsize,
    /// log lines of this call
    lines: AtomicUsize,
}

impl Budget {
    /// The budget of the add-on `lua` belongs to.
    pub(crate) fn of(lua: &Lua) -> mlua::Result<Arc<Budget>> {
        lua.app_data_ref::<Arc<Budget>>().map(|b| Arc::clone(&b)).ok_or_else(|| mlua::Error::runtime("upfit: no budget"))
    }

    /// The VM hook does not run during host work: everything that loops there asks here.
    pub(crate) fn check(&self) -> mlua::Result<()> {
        if !self.flag.load(Ordering::SeqCst) {
            if self.deadline.lock().unwrap().is_none_or(|d| Instant::now() <= d) {
                return Ok(());
            }
            self.trip("time");
        }
        Err(mlua::Error::runtime("upfit: add-on limit exceeded"))
    }

    /// Asked by the hook every [`HOOK_EVERY`] instructions: must the script stop?
    fn over(&self) -> bool {
        let used = self.used.fetch_add(HOOK_EVERY as u64, Ordering::SeqCst) + HOOK_EVERY as u64;
        if used > self.max.load(Ordering::SeqCst) && !self.flag.load(Ordering::SeqCst) {
            self.trip("instruction");
        }
        self.check().is_err()
    }

    /// Count `n` bytes the host keeps for the script.
    pub(crate) fn charge(&self, n: usize) -> mlua::Result<()> {
        if self.host.fetch_add(n, Ordering::SeqCst) + n > HOST_MEMORY {
            self.trip("memory");
            return Err(mlua::Error::runtime("upfit: add-on limit exceeded"));
        }
        Ok(())
    }

    /// Host bytes counted so far; [`Budget::release`] goes back to it when they are free again.
    pub(crate) fn charged(&self) -> usize {
        self.host.load(Ordering::SeqCst)
    }

    pub(crate) fn release(&self, to: usize) {
        self.host.store(to, Ordering::SeqCst);
    }

    /// May the host build a text of `n` bytes for the script?
    pub(crate) fn fits(&self, n: usize) -> mlua::Result<()> {
        if n > self.memory.load(Ordering::SeqCst) {
            self.trip("memory");
            return Err(mlua::Error::runtime("upfit: add-on limit exceeded"));
        }
        Ok(())
    }

    pub(crate) fn trip(&self, what: &str) {
        let mut t = self.tripped.lock().unwrap();
        if t.is_none() {
            *t = Some(what.to_string());
        }
        self.flag.store(true, Ordering::SeqCst);
    }
}

/// Registry key of the [`Budget`] the hook looks at.
static HOOK_BUDGET: u8 = 0;

/// Install the hook that ends a script whose time or instructions are used up.
///
/// Not `Lua::set_hook`: when a hook made that way returns an error, mlua 0.10 cuts the stack of the
/// interrupted function first (`lua_settop`), and Lua then runs the `__close` handlers of the
/// script inside the hook, where no hook can stop them: one endless handler hangs the program.
fn set_hook(lua: &Lua, b: &Arc<Budget>) -> mlua::Result<()> {
    let p = Arc::as_ptr(b) as *mut c_void;
    // SAFETY: plain API calls that leave the stack as it was. `p` stays valid while scripts run:
    // the same `Arc` is in the app data of this `Lua`, and the hook only runs during a call.
    unsafe {
        lua.exec_raw::<()>((), move |l| {
            ffi::lua_pushlightuserdata(l, p);
            ffi::lua_rawsetp(l, ffi::LUA_REGISTRYINDEX, &raw const HOOK_BUDGET as *const c_void);
            ffi::lua_sethook(l, Some(on_count), ffi::LUA_MASKCOUNT, HOOK_EVERY as c_int);
        })
    }
}

/// SAFETY: called by Lua with a valid state. Nothing that needs dropping is alive when
/// `lua_error` leaves this function.
unsafe extern "C-unwind" fn on_count(l: *mut ffi::lua_State, _: *mut ffi::lua_Debug) {
    ffi::lua_rawgetp(l, ffi::LUA_REGISTRYINDEX, &raw const HOOK_BUDGET as *const c_void);
    let p = ffi::lua_touserdata(l, -1) as *const Budget;
    ffi::lua_pop(l, 1);
    let stop = p.as_ref().is_none_or(Budget::over);
    if stop {
        ffi::lua_pushstring(l, c"upfit: add-on limit exceeded".as_ptr());
        ffi::lua_error(l);
    }
}

/// The start of `s`, at most `n` bytes.
pub(crate) fn cut(s: &str, n: usize) -> &str {
    let mut n = n.min(s.len());
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}

/// `upfit.log` / `upfit.warn`.
fn log(b: &Budget, logs: &Mutex<Vec<String>>, head: &str, args: &MultiValue) -> mlua::Result<()> {
    b.check()?;
    let n = b.lines.fetch_add(1, Ordering::SeqCst);
    if n > LOG_LINES || logs.lock().unwrap().len() >= 1000 {
        return Ok(());
    }
    let mut line = head.to_string();
    if n == LOG_LINES {
        line.push_str("the rest of this call's log is left out");
    } else {
        for (i, v) in args.iter().enumerate() {
            if i > 0 {
                line.push(' ');
            }
            match v {
                LuaValue::String(s) => {
                    let s = s.as_bytes();
                    line.push_str(&String::from_utf8_lossy(&s[..s.len().min(LOG_LINE)]));
                }
                v => line.push_str(cut(&v.to_string().unwrap_or_else(|_| format!("<{}>", v.type_name())), LOG_LINE)),
            }
            if line.len() > LOG_LINE {
                line = format!("{}...", cut(&line, LOG_LINE));
                break;
            }
        }
    }
    b.check()?;
    logs.lock().unwrap().push(line);
    Ok(())
}

/// One loaded add-on (Lua state + its declarations). `Send`, not `Sync`: use from one thread
/// at a time (move it to a worker if a call may be slow).
pub struct LoadedAddon {
    manifest: Manifest,
    spec: AddonSpec,
    lua: Lua,
    pub(crate) module: mlua::RegistryKey,
    limits: Limits,
    pub(crate) budget: Arc<Budget>,
    logs: Arc<Mutex<Vec<String>>>,
    /// v2: open panels (widget values, last tree and viewport request).
    pub(crate) state: Mutex<BTreeMap<String, crate::host2::PanelState>>,
    /// v2: `scene.edit` actions may run (see `set_edit_allowed`).
    pub(crate) edit_allowed: bool,
    /// v2: Asset Library folder of `upfit.library.*`; None = the user's (library settings).
    pub(crate) library_dir: Option<std::path::PathBuf>,
    /// v2: faces selected in the app's mesh tools: (node, face numbers).
    pub(crate) faces: Mutex<Option<(usize, Vec<u32>)>>,
    /// v2: texture bytes of documents that come without them (see `set_textures`).
    pub(crate) textures: Mutex<crate::TextureBook>,
}

impl std::fmt::Debug for LoadedAddon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedAddon").field("id", &self.manifest.id).field("version", &self.manifest.version).finish()
    }
}

const MANIFEST_NAMES: [&str; 2] = ["addon.toml", "addon.json"];

/// Read an add-on folder into a `relative path -> text` map (`.toml/.json/.lua/.md/.txt` only,
/// max 4 MiB total). Used by the manager for installs and user add-ons.
pub fn read_dir_files(dir: &Path) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let mut total = 0usize;
    fn walk(base: &Path, d: &Path, out: &mut BTreeMap<String, String>, total: &mut usize, depth: u32) -> Result<()> {
        if depth > 8 {
            return Ok(());
        }
        let mut ents: Vec<_> = std::fs::read_dir(d)?.filter_map(|e| e.ok()).collect();
        ents.sort_by_key(|e| e.file_name());
        for e in ents {
            let p = e.path();
            let ft = e.file_type()?;
            if ft.is_dir() {
                walk(base, &p, out, total, depth + 1)?;
            } else if ft.is_file() {
                let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
                if !["toml", "json", "lua", "md", "txt"].contains(&ext.as_str()) {
                    continue;
                }
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                if out.len() >= MAX_FILES {
                    return Err(AddonError::Install(format!("more than {MAX_FILES} files")));
                }
                let mut bytes = vec![];
                std::fs::File::open(&p)?.take(MAX_FILES_TOTAL as u64 + 1).read_to_end(&mut bytes)?;
                *total += bytes.len();
                if *total > MAX_FILES_TOTAL {
                    return Err(AddonError::Install("add-on text files exceed 4 MiB".into()));
                }
                let text = String::from_utf8(bytes).map_err(|_| AddonError::Install(format!("{rel} is not UTF-8")))?;
                out.insert(rel, text);
            }
        }
        Ok(())
    }
    walk(dir, dir, &mut out, &mut total, 0)?;
    Ok(out)
}

/// Parse + validate the manifest of a file map.
pub fn manifest_of(files: &BTreeMap<String, String>) -> Result<Manifest> {
    for n in MANIFEST_NAMES {
        if let Some(t) = files.get(n) {
            return Ok(Manifest::parse(n, t)?);
        }
    }
    Err(AddonError::Manifest(upfit_sdk::ManifestError::Syntax("no addon.toml or addon.json".into())))
}

fn lua_err(id: &str, budget: &Budget, e: mlua::Error) -> AddonError {
    if let Some(w) = budget.tripped.lock().unwrap().clone() {
        return AddonError::Limit { addon: id.to_string(), what: w };
    }
    let msg = e.to_string();
    if msg.contains("not enough memory") || matches!(e, mlua::Error::MemoryError(_)) {
        return AddonError::Limit { addon: id.to_string(), what: "memory".into() };
    }
    script_err(id, e)
}

/// A Lua error as message + call stack.
fn script_err(id: &str, mut e: mlua::Error) -> AddonError {
    let mut traceback = None;
    loop {
        e = match e {
            mlua::Error::CallbackError { traceback: t, cause } => {
                traceback.get_or_insert(t);
                (*cause).clone()
            }
            e => break finish_err(id, e, traceback),
        };
    }
}

fn finish_err(id: &str, e: mlua::Error, mut traceback: Option<String>) -> AddonError {
    let text = match e {
        mlua::Error::RuntimeError(m) => m,
        e => e.to_string(),
    };
    let message = match text.split_once("\nstack traceback:") {
        Some((m, t)) => {
            traceback.get_or_insert(t.to_string());
            m
        }
        None => &text,
    };
    let clean = |t: String| t.trim_start_matches("stack traceback:").trim().to_string();
    AddonError::Script { addon: id.to_string(), message: cut(message.trim(), 4096).to_string(), traceback: traceback.map(clean).filter(|t| !t.is_empty()).map(|t| cut(&t, 16384).to_string()) }
}

pub(crate) fn ser_opts() -> SerializeOptions {
    SerializeOptions::new().serialize_none_to_null(false).serialize_unit_to_null(false)
}

impl LoadedAddon {
    /// Load an add-on from its folder.
    pub fn from_dir(dir: &Path, limits: Limits) -> Result<LoadedAddon> {
        Self::from_files(read_dir_files(dir)?, limits)
    }

    /// THE loader (built-ins and user add-ons alike): manifest check, sandbox, run the entry
    /// script, read its static declarations.
    pub fn from_files(files: BTreeMap<String, String>, limits: Limits) -> Result<LoadedAddon> {
        let manifest = manifest_of(&files)?;
        let id = manifest.id.clone();
        let entry = files.get(&manifest.entry).cloned().ok_or_else(|| AddonError::Install(format!("entry script `{}` missing", manifest.entry)))?;
        let lua = Lua::new_with(StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8, LuaOptions::new()).map_err(|e| script_err(&id, e))?;
        let budget = Arc::new(Budget::default());
        let logs = Arc::new(Mutex::new(Vec::new()));
        let se = |e: mlua::Error| script_err(&id, e);
        lua.set_memory_limit(limits.memory).map_err(se)?;
        // hook: instruction budget + deadline
        lua.set_app_data(budget.clone());
        budget.max.store(u64::MAX, Ordering::SeqCst);
        set_hook(&lua, &budget).map_err(se)?;
        let g = lua.globals();
        for name in ["dofile", "loadfile", "load", "collectgarbage", "require", "print"] {
            g.raw_set(name, LuaValue::Nil).map_err(se)?;
        }
        let string: Table = g.get("string").map_err(se)?;
        string.raw_set("dump", LuaValue::Nil).map_err(se)?;
        // pcall/xpcall that cannot swallow a tripped limit
        {
            let b = budget.clone();
            let pcall = lua
                .create_function(move |lua, (f, args): (Function, MultiValue)| match f.call::<MultiValue>(args) {
                    Ok(mut r) => {
                        r.push_front(LuaValue::Boolean(true));
                        Ok(r)
                    }
                    Err(e) => {
                        if b.flag.load(Ordering::SeqCst) || matches!(e, mlua::Error::MemoryError(_)) {
                            return Err(e);
                        }
                        let msg = match &e {
                            mlua::Error::RuntimeError(m) => m.clone(),
                            mlua::Error::CallbackError { cause, .. } => cause.to_string(),
                            other => other.to_string(),
                        };
                        Ok(MultiValue::from_vec(vec![LuaValue::Boolean(false), LuaValue::String(lua.create_string(&msg)?)]))
                    }
                })
                .map_err(se)?;
            g.raw_set("pcall", pcall).map_err(se)?;
            g.raw_set("xpcall", LuaValue::Nil).map_err(se)?;
        }
        crate::guard::install(&lua).map_err(se)?;
        // host API table
        let up = lua.create_table().map_err(se)?;
        let api = manifest.api_major();
        up.raw_set("api", api).map_err(se)?;
        up.raw_set("addon_id", id.clone()).map_err(se)?;
        for (name, level) in [("log", "info"), ("warn", "warn")] {
            let (l, head) = (logs.clone(), format!("[{id}] {level}: "));
            let f = lua.create_function(move |lua, args: MultiValue| log(&*Budget::of(lua)?, &l, &head, &args)).map_err(se)?;
            up.raw_set(name, f).map_err(se)?;
        }
        up.raw_set(
            "quote",
            lua.create_function(|_, s: String| {
                if s.len() > MAX_TEXT {
                    return Err(mlua::Error::runtime("quote: the text is larger than 4 MiB"));
                }
                let mut o = String::with_capacity(s.len() + 2);
                o.push('"');
                for c in s.chars() {
                    match c {
                        '\\' => o.push_str("\\\\"),
                        '"' => o.push_str("\\\""),
                        '\n' => o.push_str("\\n"),
                        '\r' => o.push_str("\\r"),
                        '\t' => o.push_str("\\t"),
                        c if (c as u32) < 0x20 => o.push_str(&format!("\\{}", c as u32)),
                        c => o.push(c),
                    }
                }
                o.push('"');
                Ok(o)
            })
            .map_err(se)?,
        )
        .map_err(se)?;
        {
            // evaluate a data file in an empty env (no globals, no functions); same budget. The
            // methods of texts (`("x"):rep(9)`) are reachable, which is why `guard.lua` replaces them
            let f = lua
                .create_function(|lua, text: LuaString| {
                    if text.as_bytes().len() > MAX_TEXT {
                        return Err(mlua::Error::runtime(format!("the file is larger than {} MiB", MAX_TEXT >> 20)));
                    }
                    Budget::of(lua)?.check()?;
                    let env = lua.create_table()?;
                    let chunk = lua.load(text.as_bytes().to_vec()).set_name("=data").set_mode(ChunkMode::Text).set_environment(env);
                    let vals: MultiValue = chunk.call(())?;
                    lua.create_sequence_from(vals)
                })
                .map_err(se)?;
            up.raw_set("eval_data", f).map_err(se)?;
        }
        // host API v1.1: XML, siren blocks, vanilla presets, sequencer bits
        crate::xmlapi::install(&lua, &up).map_err(se)?;
        crate::parts::install(&lua, &up).map_err(se)?;
        if api >= 2 {
            up.raw_set("api_minor", upfit_sdk::API_V2_MINOR).map_err(se)?;
            crate::host2::install(&lua, &up, &id, &|c| manifest.has(c)).map_err(se)?;
        }
        g.raw_set("upfit", up).map_err(se)?;
        // require: add-on-local Lua modules only
        {
            let mods: BTreeMap<String, String> = files.iter().filter(|(k, _)| k.ends_with(".lua")).map(|(k, v)| (k.clone(), v.clone())).collect();
            let loaded = lua.create_table().map_err(se)?;
            let lk = lua.create_registry_value(loaded).map_err(se)?;
            let req = lua
                .create_function(move |lua, name: String| {
                    let loaded: Table = lua.registry_value(&lk)?;
                    if let Ok(v) = loaded.raw_get::<LuaValue>(name.as_str()) {
                        if !v.is_nil() {
                            return Ok(v);
                        }
                    }
                    let path = format!("{}.lua", name.replace('.', "/"));
                    let Some(src) = mods.get(&path) else {
                        return Err(mlua::Error::runtime(format!("require: module `{name}` not found in this add-on (C modules and system libraries are not available)")));
                    };
                    let v: LuaValue = lua.load(src.as_str()).set_name(format!("@{path}")).set_mode(ChunkMode::Text).call(())?;
                    let v = if v.is_nil() { LuaValue::Boolean(true) } else { v };
                    loaded.raw_set(name.as_str(), v.clone())?;
                    Ok(v)
                })
                .map_err(se)?;
            g.raw_set("require", req).map_err(se)?;
        }
        drop(g);
        let mut me = LoadedAddon { manifest, spec: AddonSpec::default(), lua, module: lua_dummy_key()?, limits, budget, logs, state: Default::default(), edit_allowed: false, library_dir: None, faces: Mutex::new(None), textures: Default::default() };
        let chunk_name = format!("@{}", me.manifest.entry);
        let module: LuaValue = me.guarded(|lua| lua.load(entry.as_str()).set_name(chunk_name.clone()).set_mode(ChunkMode::Text).call(()))?;
        let LuaValue::Table(t) = module else {
            return Err(AddonError::Data { addon: id, message: "entry script must `return` a table".into() });
        };
        // static declarations
        let mut spec = AddonSpec::default();
        for (key, slot, cap) in [("forms", 0, None), ("actions", 1, None), ("importers", 2, None), ("commands", 3, Some(Capability::Commands)), ("panels", 4, Some(Capability::Panel)), ("checks", 5, Some(Capability::Findings))] {
            if cap.is_some() && api < 2 {
                continue; // v1 scripts may use these names for anything
            }
            let v: LuaValue = t.raw_get(key).map_err(se)?;
            if v.is_nil() {
                continue;
            }
            if let Some(c) = cap.filter(|c| !me.manifest.has(*c)) {
                return Err(AddonError::Data { addon: id, message: format!("`{key}` needs the capability `{}` in addon.toml", c.name()) });
            }
            let json = if slot > 2 { empty_seq(me.to_json(v)?) } else { me.to_json(v)? };
            let r = match slot {
                0 => serde_json::from_value(json).map(|x| spec.forms = x),
                1 => serde_json::from_value(json).map(|x| spec.actions = x),
                2 => serde_json::from_value(json).map(|x| spec.importers = x),
                3 => serde_json::from_value(json).map(|x| spec.commands = x),
                4 => serde_json::from_value(json).map(|x| spec.panels = x),
                _ => serde_json::from_value(json).map(|x| spec.checks = x),
            };
            r.map_err(|e| AddonError::Data { addon: id.clone(), message: format!("`{key}`: {e}") })?;
        }
        spec.validate().map_err(|message| AddonError::Data { addon: id.clone(), message })?;
        me.module = me.lua.create_registry_value(t).map_err(se)?;
        me.spec = spec;
        Ok(me)
    }

    /// Run `f` under a fresh call budget.
    fn guarded<R>(&self, f: impl FnOnce(&Lua) -> mlua::Result<R>) -> Result<R> {
        self.guarded_with(self.limits, f)
    }

    pub(crate) fn guarded_with<R>(&self, limits: Limits, f: impl FnOnce(&Lua) -> mlua::Result<R>) -> Result<R> {
        let b = &self.budget;
        b.used.store(0, Ordering::SeqCst);
        b.max.store(limits.instructions, Ordering::SeqCst);
        *b.deadline.lock().unwrap() = Some(Instant::now() + limits.time);
        *b.tripped.lock().unwrap() = None;
        b.flag.store(false, Ordering::SeqCst);
        b.host.store(0, Ordering::SeqCst);
        b.lines.store(0, Ordering::SeqCst);
        b.memory.store(limits.memory, Ordering::SeqCst);
        // mlua panics when a script makes it hold more values than fit on its own stack
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&self.lua)));
        let out = match r {
            Ok(r) => r.map_err(|e| lua_err(&self.manifest.id, b, e)),
            Err(p) => {
                let text = p.downcast_ref::<String>().map(String::as_str).or_else(|| p.downcast_ref::<&str>().copied()).unwrap_or("");
                let addon = self.manifest.id.clone();
                Err(if text.contains("auxiliary stack") || text.contains("not enough memory") {
                    AddonError::Limit { addon, what: "memory".into() }
                } else {
                    AddonError::Refused { addon, message: format!("Upfit could not finish a call of this add-on: {}", cut(text, 400)) }
                })
            }
        };
        *b.deadline.lock().unwrap() = None;
        b.flag.store(false, Ordering::SeqCst);
        // a memory-heavy failed call must not starve the next one
        let _ = self.lua.gc_collect();
        out
    }

    pub(crate) fn to_json(&self, v: LuaValue) -> Result<Value> {
        crate::convert::to_json(&self.lua, &self.budget, &v).map_err(|e| match lua_err(&self.manifest.id, &self.budget, e) {
            AddonError::Script { addon, message, .. } => AddonError::Data { addon, message },
            e => e,
        })
    }

    pub(crate) fn typed<T: DeserializeOwned>(&self, what: &str, v: Value) -> Result<T> {
        serde_json::from_value(v).map_err(|e| AddonError::Data { addon: self.manifest.id.clone(), message: format!("{what}: {e}") })
    }

    /// Does the script have the entry point `func`? Runs nothing.
    pub(crate) fn has_function(&self, func: &str) -> bool {
        self.lua.registry_value::<Table>(&self.module).and_then(|m| m.raw_get::<LuaValue>(func)).is_ok_and(|v| v.is_function())
    }

    /// Call `M.<func>(args...)` (args as JSON); Ok(None) when the function is absent.
    pub(crate) fn call(&self, func: &str, args: Vec<Value>) -> Result<Option<Value>> {
        let id = self.manifest.id.clone();
        let r = self.guarded(|lua| {
            let m: Table = lua.registry_value(&self.module)?;
            let f: LuaValue = m.raw_get(func)?;
            let LuaValue::Function(f) = f else { return Ok(None) };
            let mut lv = Vec::with_capacity(args.len());
            for a in &args {
                lv.push(lua.to_value_with(a, ser_opts())?);
            }
            let out: LuaValue = f.call(MultiValue::from_vec(lv))?;
            Ok(Some(out))
        })?;
        match r {
            None => Ok(None),
            Some(LuaValue::Nil) => Ok(Some(Value::Null)),
            Some(v) => self.to_json(v).map(Some).map_err(|e| match e {
                AddonError::Data { message, .. } => AddonError::Data { addon: id, message: format!("{func}: {message}") },
                e => e,
            }),
        }
    }

    fn need(&self, c: Capability, name: &str) -> Result<()> {
        if self.manifest.has(c) {
            Ok(())
        } else {
            Err(AddonError::Capability(self.manifest.id.clone(), name.into()))
        }
    }

    pub fn id(&self) -> &str {
        &self.manifest.id
    }
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    pub fn spec(&self) -> &AddonSpec {
        &self.spec
    }
    pub fn forms(&self) -> &[FormSpec] {
        &self.spec.forms
    }
    pub fn limits(&self) -> Limits {
        self.limits
    }
    /// Change limits for later calls (tests / power users).
    pub fn set_limits(&mut self, l: Limits) {
        self.limits = l;
        let _ = self.lua.set_memory_limit(l.memory);
    }
    /// `upfit.log` / `upfit.warn` lines so far (max 1000).
    pub fn logs(&self) -> Vec<String> {
        self.logs.lock().unwrap().clone()
    }

    /// `{ form: defaults }` for every form.
    pub fn defaults(&self) -> Value {
        Value::Object(self.spec.forms.iter().map(|f| (f.id.clone(), f.defaults())).collect())
    }

    /// Stored data (scene prop `upfit.addon.<id>`) with every missing form / field filled from
    /// the defaults. Unparsable stored text = defaults.
    pub fn data(&self, scene: &Scene) -> Value {
        let stored: Value = scene.prop(&data_prop_key(&self.manifest.id)).and_then(|t| serde_json::from_str(t).ok()).unwrap_or(Value::Object(Map::new()));
        self.complete(&stored)
    }

    /// `data` filled with defaults + Lua-empty-table fixes (`{}` -> `[]` for list fields).
    pub fn complete(&self, data: &Value) -> Value {
        let mut out = Map::new();
        let obj = data.as_object().cloned().unwrap_or_default();
        for f in &self.spec.forms {
            let mut fd = f.fill_defaults(obj.get(&f.id).unwrap_or(&Value::Null));
            normalize_lists(f, &mut fd);
            out.insert(f.id.clone(), fd);
        }
        for (k, v) in obj {
            out.entry(k).or_insert(v);
        }
        Value::Object(out)
    }

    /// The journal edit that stores `data` (one undo step). None when nothing changes.
    pub fn set_data_edit(&self, scene: &Scene, data: &Value) -> Result<Option<SceneEdit>> {
        let key = data_prop_key(&self.manifest.id);
        let to = serde_json::to_string(&self.complete(data)).map_err(|e| AddonError::Data { addon: self.manifest.id.clone(), message: e.to_string() })?;
        let from = scene.prop(&key).map(str::to_string);
        if from.as_deref() == Some(to.as_str()) {
            return Ok(None);
        }
        Ok(Some(SceneEdit::SetSceneProp { key, from, to: Some(to) }))
    }

    /// Store `data` in the project as ONE journaled undo step (undo/redo/autosave/crash replay
    /// all work). Returns false when nothing changed.
    pub fn commit_data(&self, project: &mut upfit_project::Project, data: &Value) -> Result<bool> {
        let Some(e) = self.set_data_edit(project.scene(), data)? else { return Ok(false) };
        project.execute_scene_edit(&e).map_err(|e| AddonError::Project(e.to_string()))?;
        Ok(true)
    }

    pub(crate) fn ctx_value(&self, ctx: &VehicleContext) -> Value {
        ctx_json(ctx, self.manifest.api_major())
    }

    /// Partial form data as a script returns it: `{}` in list fields is an empty list.
    pub(crate) fn normal(&self, mut data: Value) -> Value {
        for f in &self.spec.forms {
            if let Some(d) = data.get_mut(&f.id) {
                normalize_lists(f, d);
            }
        }
        data
    }

    /// Text of every `readonly` field: `form id/field id` -> text (inside a list
    /// `form id/list id/field id`).
    pub fn read_only_values(&self, ctx: &VehicleContext) -> BTreeMap<String, String> {
        crate::parts::read_only_values(&self.spec.forms, ctx)
    }

    fn ctx_json(&self, scene: &Scene) -> Value {
        ctx_json(&crate::context::build(scene), self.manifest.api_major())
    }

    /// Host type/range checks of the stored data + the script's `validate(ctx, data)`.
    pub fn validate(&self, scene: &Scene) -> Result<Vec<Finding>> {
        self.validate_with(&crate::context::build(scene), &self.data(scene))
    }

    /// [`LoadedAddon::validate`] on a prepared context + (completed) data.
    pub fn validate_with(&self, ctx: &VehicleContext, data: &Value) -> Result<Vec<Finding>> {
        let mut out = self.check_data(data);
        if self.manifest.has(Capability::Validate) {
            if let Some(v) = self.call("validate", vec![ctx_json(ctx, self.manifest.api_major()), data.clone()])? {
                out.extend(self.typed::<Vec<Finding>>("validate", empty_seq(v))?);
            }
        }
        Ok(out)
    }

    /// The script's `check_import(file)`. `file` is valid during the call only:
    /// `{resource_type, size, content_size, read(offset, count), content(offset, count)}`, the
    /// two functions returning a string of at most `count` bytes of the file / of its
    /// decompressed content. nil = no opinion.
    pub fn check_import(&self, file: &PermissionFile<'_>) -> Result<PermissionVerdict> {
        self.need(Capability::Permission, "check_import")?;
        let answer = self.guarded(|lua| {
            let m: Table = lua.registry_value(&self.module)?;
            let f: Function = m.raw_get("check_import")?;
            fn part(d: &[u8], (off, n): (usize, usize)) -> &[u8] {
                let a = off.min(d.len());
                &d[a..a.saturating_add(n).min(d.len())]
            }
            lua.scope(|s| {
                let t = lua.create_table()?;
                t.set("resource_type", file.resource_type)?;
                t.set("size", file.bytes.len())?;
                t.set("content_size", file.inflated.len())?;
                t.set("read", s.create_function(|lua, a: (usize, usize)| lua.create_string(part(file.bytes, a)))?)?;
                t.set("content", s.create_function(|lua, a: (usize, usize)| lua.create_string(part(file.inflated, a)))?)?;
                f.call::<LuaValue>(t)
            })
        })?;
        match answer {
            LuaValue::Nil => Ok(PermissionVerdict::NoOpinion),
            v => {
                let v = self.to_json(v)?;
                self.typed("check_import", v)
            }
        }
    }

    /// Host-side form schema checks only (no script).
    pub fn check_data(&self, data: &Value) -> Vec<Finding> {
        let mut out = vec![];
        for f in &self.spec.forms {
            for p in f.check(data.get(&f.id).unwrap_or(&Value::Null)) {
                out.push(Finding { severity: Severity::Error, code: "HOST/FORM".into(), message: p, form: Some(f.id.clone()), field: None, item: None });
            }
        }
        out
    }

    /// The script's `export(ctx, data, layout)` for one layout. The host fills `layout`.
    pub fn export_files(&self, scene: &Scene, layout: Layout) -> Result<Vec<ExportFile>> {
        self.export_files_with(&crate::context::build(scene), &self.data(scene), layout)
    }

    /// [`LoadedAddon::export_files`] on a prepared context + (completed) data.
    pub fn export_files_with(&self, ctx: &VehicleContext, data: &Value, layout: Layout) -> Result<Vec<ExportFile>> {
        self.need(Capability::Export, "export")?;
        let lname = match layout {
            Layout::Lml => "lml",
            Layout::Fivem => "fivem",
        };
        let Some(v) = self.call("export", vec![ctx_json(ctx, self.manifest.api_major()), data.clone(), Value::String(lname.into())])? else { return Ok(vec![]) };
        let mut v = empty_seq(v);
        if let Some(a) = v.as_array_mut() {
            for f in a.iter_mut() {
                if let Some(o) = f.as_object_mut() {
                    o.entry("layout").or_insert(Value::String(lname.into()));
                    if o.get("fxmanifest").is_some_and(|x| x.as_object().is_some_and(|m| m.is_empty())) {
                        o.insert("fxmanifest".into(), Value::Array(vec![]));
                    }
                }
            }
        }
        let files: Vec<ExportFile> = self.typed("export", v)?;
        Ok(files.into_iter().filter(|f| f.layout == layout).collect())
    }

    /// The script's `preview_states(ctx, data)`.
    pub fn preview_states(&self, scene: &Scene) -> Result<Vec<PreviewState>> {
        self.need(Capability::Preview, "preview")?;
        let Some(v) = self.call("preview_states", vec![self.ctx_json(scene), self.data(scene)])? else { return Ok(vec![]) };
        let mut v = empty_seq(v);
        if let Some(a) = v.as_array_mut() {
            for s in a.iter_mut().filter_map(|s| s.as_object_mut()) {
                for k in ["extras_on", "extras_off", "sirens_lit", "sirens_steady"] {
                    if s.get(k).is_some_and(|x| x.as_object().is_some_and(|m| m.is_empty())) {
                        s.insert(k.into(), Value::Array(vec![]));
                    }
                }
                // v1.1 pattern: empty track lists, and a siren setting checked + normalised here
                // so the host can always play it
                if let Some(p) = s.get_mut("pattern").and_then(|p| p.as_object_mut()) {
                    for k in ["sirens", "extras"] {
                        if p.get(k).is_some_and(|x| x.as_object().is_some_and(|m| m.is_empty())) {
                            p.insert(k.into(), Value::Array(vec![]));
                        }
                    }
                    if let Some(ss) = p.get_mut("siren_setting") {
                        crate::xmlapi::fix_setting_json(ss);
                        let parsed: std::result::Result<upfit_meta::carcols::SirenSetting, _> = serde_json::from_value(ss.clone());
                        match parsed {
                            Ok(x) => *ss = serde_json::to_value(&x).unwrap_or(Value::Null),
                            Err(e) => return Err(AddonError::Data { addon: self.manifest.id.clone(), message: format!("preview_states: pattern.siren_setting: {e}") }),
                        }
                    }
                }
            }
        }
        self.typed("preview_states", v)
    }

    /// Text of a file for [`LoadedAddon::import`]: at most what a script may parse.
    pub fn read_import(path: &std::path::Path) -> std::result::Result<String, String> {
        use std::io::Read;
        let max = crate::xmlapi::MAX_XML as u64;
        let mut b = vec![];
        std::fs::File::open(path).and_then(|f| f.take(max + 1).read_to_end(&mut b)).map_err(|e| format!("{}: {e}", path.display()))?;
        if b.len() as u64 > max {
            return Err(format!("{}: larger than {} MiB", path.display(), max >> 20));
        }
        String::from_utf8(b).map_err(|_| format!("{}: not a UTF-8 text file", path.display()))
    }

    /// The script's `import(importer_id, text, ctx)` -> completed form data (not stored; pass
    /// it to [`LoadedAddon::commit_data`]).
    pub fn import(&self, importer: &str, text: &str, scene: &Scene) -> Result<Value> {
        self.need(Capability::Import, "import")?;
        if !self.spec.importers.iter().any(|i| i.id == importer) {
            return Err(AddonError::NotFound(format!("{}:{importer}", self.manifest.id)));
        }
        let v = self.call("import", vec![Value::String(importer.into()), Value::String(text.into()), self.ctx_json(scene)])?.unwrap_or(Value::Null);
        if !v.is_object() {
            return Err(AddonError::Data { addon: self.manifest.id.clone(), message: "import must return a data table".into() });
        }
        Ok(self.complete(&v))
    }

    /// The script's `action(id, ctx, data)`. Returned data is completed, not stored.
    pub fn run_action(&self, action: &str, scene: &Scene) -> Result<ActionResult> {
        self.need(Capability::Actions, "actions")?;
        if !self.spec.actions.iter().any(|a| a.id == action) {
            return Err(AddonError::NotFound(format!("{}:{action}", self.manifest.id)));
        }
        let v = self.call("action", vec![Value::String(action.into()), self.ctx_json(scene), self.data(scene)])?.unwrap_or(Value::Null);
        let mut r: ActionResult = if v.is_null() { ActionResult::default() } else { self.typed("action", fix_messages(v))? };
        if let Some(d) = r.data.take() {
            r.data = Some(self.complete(&d));
        }
        Ok(r)
    }

    /// Run arbitrary code in this add-on's sandbox under the limits (tests, `upfit-cli addon
    /// run`-style diagnostics). Returns the JSON of the result.
    pub fn eval(&self, code: &str) -> Result<Value> {
        let v = self.guarded(|lua| lua.load(code).set_name("=eval").set_mode(ChunkMode::Text).eval::<LuaValue>())?;
        self.to_json(v)
    }

    /// Parse-check Lua source text (syntax only, nothing runs). Used to verify generated files.
    pub fn check_lua_syntax(&self, code: &str) -> Result<()> {
        self.guarded(|lua| lua.load(code).set_name("=check").set_mode(ChunkMode::Text).into_function().map(|_| ()))
    }
}

/// `ctx` for an add-on of host API major `api` (v2 add-ons get the same table).
pub(crate) fn ctx_json(ctx: &VehicleContext, api: u32) -> Value {
    let mut v = to_json(ctx);
    if api >= 2 {
        v["api"] = api.into();
        v["api_minor"] = upfit_sdk::API_V2_MINOR.into();
    } else if let Some(o) = v.as_object_mut() {
        for k in ["identity", "model_name_original", "livery_count", "seats", "pack"] {
            o.remove(k);
        }
        if let Some(p) = o.get_mut("package").and_then(Value::as_object_mut) {
            p.remove("name");
        }
        // v1 add-ons see exactly the v1 surface
    }
    v
}

fn to_json(ctx: &VehicleContext) -> Value {
    serde_json::to_value(ctx).unwrap_or(Value::Null)
}

fn lua_dummy_key() -> Result<mlua::RegistryKey> {
    // placeholder registry key replaced right after loading (Lua::new is cheap)
    thread_local! { static L: Lua = Lua::new(); }
    L.with(|l| l.create_registry_value(0).map_err(|e| script_err("", e)))
}

/// A Lua `{}` result means "empty list".
pub(crate) fn empty_seq(v: Value) -> Value {
    match v {
        Value::Object(m) if m.is_empty() => Value::Array(vec![]),
        Value::Null => Value::Array(vec![]),
        v => v,
    }
}

fn fix_messages(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        if let Some(m) = o.get_mut("messages") {
            *m = empty_seq(m.take());
        }
    }
    v
}

fn normalize_lists(f: &FormSpec, data: &mut Value) {
    let Some(o) = data.as_object_mut() else { return };
    for field in f.fields() {
        let Some(v) = o.get_mut(&field.id) else { continue };
        match &field.kind {
            FieldKind::Extras => {
                if v.as_object().is_some_and(|m| m.is_empty()) {
                    *v = Value::Array(vec![]);
                }
            }
            FieldKind::List { fields, .. } => {
                if v.as_object().is_some_and(|m| m.is_empty()) {
                    *v = Value::Array(vec![]);
                }
                if let Some(rows) = v.as_array_mut() {
                    for row in rows.iter_mut().filter_map(|r| r.as_object_mut()) {
                        for sf in fields.iter().filter(|f| f.stored()) {
                            let e = row.entry(sf.id.clone()).or_insert_with(|| sf.default_value());
                            if matches!(sf.kind, FieldKind::Extras | FieldKind::List { .. }) && e.as_object().is_some_and(|m| m.is_empty()) {
                                *e = Value::Array(vec![]);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

#[allow(dead_code)]
fn _assert_send() {
    fn s<T: Send>() {}
    s::<LoadedAddon>();
}
