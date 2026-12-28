//! Host API v2, calls: commands, panels, events, viewport requests, findings and
//! fixes of one [`LoadedAddon`].
//!
//! Every call takes a [`DocView`] and never changes it. Calls that may edit return an
//! [`Outcome`]; its `edit` is one [`SceneEdit::Batch`] the caller applies like any other edit
//! (app: `State::apply_edit`; CLI: `Project::execute_scene_edit`). `Err` = nothing to apply.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use mlua::{Function, Lua, LuaSerdeExt, MultiValue, Table, Value as LuaValue};
use serde_json::{json, Map, Value};
use upfit_export::checks::{CheckFinding, ExternalCheck, Finding, FindingTargets, Severity as CheckSeverity, TargetNode};
use upfit_scene::edit::SceneEdit;
use upfit_sdk::{check, limits, AddonFinding, Capability, CheckSpec, CommandSpec, FixSpec, PanelSpec, PanelTree, PickKind, Severity, UiEvent, ViewportRequest, Widget};

use crate::error::{AddonError, Result};
use crate::runtime::{LoadedAddon, Limits};
use crate::scene_api::{self, DocView, Session};

/// `upfit.ui.*`: name, description.
pub const UI: &[(&str, &str)] = &[
    ("notify", "`upfit.ui.notify(text, [\"info\" | \"warning\" | \"error\"])`: a message for the user after the call (at most 20 per call). Needs no capability."),
    ("open", "`upfit.ui.open(panel_id)`: show a panel or dialog after the call. Capability `panel`."),
    ("close", "`upfit.ui.close([panel_id])`: close it (default: the panel the event came from). Capability `panel`."),
    ("set", "`upfit.ui.set(widget_id, value, [panel_id])`: change what an input widget holds (nil = empty). Capability `panel`."),
];

/// Findings are asked for after every change of the document: less time than an action gets.
const FINDINGS_TIME: Duration = Duration::from_millis(500);

const CURRENT: &str = "upfit.current";

/// One message for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub severity: Severity,
    pub text: String,
}

/// What an action wants the caller to do.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// Everything the action changed, labelled `<add-on name>: <action title>`: apply it as one
    /// undo step. `None` = nothing changed.
    pub edit: Option<SceneEdit>,
    /// New selection, in the numbering AFTER `edit`.
    pub select: Option<Vec<usize>>,
    pub messages: Vec<Message>,
    /// Panels / dialogs to open and to close.
    pub open: Vec<String>,
    pub close: Vec<String>,
}

/// Host-side state of an open panel.
#[derive(Debug, Default, Clone)]
pub(crate) struct PanelState {
    values: Map<String, Value>,
    tree: Option<PanelTree>,
    viewport: ViewportRequest,
}

/// What one call collects besides edits.
struct Host<'a> {
    session: Session<'a>,
    may_edit: bool,
    edit_allowed: bool,
    /// first refused change: the action is lost whatever the script does next
    failed: Option<String>,
    panel: Option<String>,
    out: Outcome,
    set: Vec<(String, String, Value)>,
    /// Asset Library folder; None = the user's.
    library: Option<std::path::PathBuf>,
}

/// Reading the library from disk (it may be on a network drive) does not count against the
/// script's time, up to this much per call.
const LIBRARY_TIME: Duration = Duration::from_secs(20);

/// Capabilities a call needs, all of them.
fn needed(table: &str, name: &str) -> &'static [Capability] {
    match (table, name) {
        ("scene", n) if scene_api::is_edit(n) => &[Capability::SceneEdit],
        ("scene", _) => &[Capability::SceneRead],
        ("library", "insert") => &[Capability::Library, Capability::SceneEdit],
        ("library", _) => &[Capability::Library],
        ("ui", "notify") => &[],
        _ => &[Capability::Panel],
    }
}

/// Does the call change the document?
fn changes(table: &str, name: &str) -> bool {
    table == "scene" && scene_api::is_edit(name) || table == "library" && name == "insert"
}

/// `upfit.scene` and `upfit.ui` of a v2 add-on. The functions stay valid for the add-on's life
/// (a script may keep them in locals); they reach the document only while the host is calling.
pub(crate) fn install(lua: &Lua, up: &Table, id: &str, has: &dyn Fn(Capability) -> bool) -> mlua::Result<()> {
    lua.set_named_registry_value(CURRENT, lua.create_table()?)?;
    let scene = scene_api::READ.iter().chain(scene_api::EDIT).map(|f| ("scene", f.0));
    let mut tables: BTreeMap<&str, Table> = BTreeMap::new();
    for (table, name) in scene.chain(UI.iter().map(|f| ("ui", f.0))).chain(scene_api::LIBRARY.iter().map(|f| ("library", f.0))) {
        let missing = needed(table, name).iter().find(|c| !has(**c)).map(|c| no_capability(id, &format!("upfit.{table}.{name}"), *c));
        let f = lua.create_function(move |lua, mut args: MultiValue| {
            if let Some(m) = &missing {
                return Err(mlua::Error::runtime(m));
            }
            let cur: Table = lua.named_registry_value(CURRENT)?;
            let LuaValue::Function(f) = cur.raw_get("call")? else {
                return Err(mlua::Error::runtime(format!("upfit.{table}.{name} works only inside command(), event(), fix(), panel(), viewport() and findings()")));
            };
            args.push_front(LuaValue::String(lua.create_string(name)?));
            args.push_front(LuaValue::String(lua.create_string(table)?));
            f.call::<MultiValue>(args)
        })?;
        if !tables.contains_key(table) {
            tables.insert(table, lua.create_table()?);
        }
        tables[table].raw_set(name, f)?;
    }
    for (k, t) in tables {
        up.raw_set(k, t)?;
    }
    Ok(())
}

fn no_capability(id: &str, what: &str, c: Capability) -> String {
    format!("{what} needs the capability `{}`: add it to `capabilities` in the addon.toml of `{id}`", c.name())
}

impl Host<'_> {
    fn call(&mut self, table: &str, name: &str, args: Vec<Value>) -> std::result::Result<Value, String> {
        if table != "ui" {
            if !changes(table, name) {
                return self.run(table, name, &args);
            }
            if !self.may_edit {
                return Err(format!("upfit.{table}.{name}: panel(), viewport() and findings() may only read; change the model from command(), event() or fix()"));
            }
            if !self.edit_allowed {
                return self.fail("this add-on may not change the model yet: allow it in the Add-ons window (command line: --allow-edit)".into());
            }
            if let Some(f) = &self.failed {
                return Err(format!("an earlier change of this action was refused: {f}"));
            }
            return match self.run(table, name, &args) {
                Ok(v) => Ok(v),
                Err(e) => self.fail(e),
            };
        }
        let text = |i: usize| args.get(i).and_then(Value::as_str).map(str::to_string);
        let panel = |i: usize| text(i).or_else(|| self.panel.clone()).ok_or_else(|| format!("upfit.ui.{name}: which panel?"));
        match name {
            "notify" => {
                let t = text(0).ok_or("upfit.ui.notify: the message must be text")?;
                let severity = match text(1).as_deref() {
                    None | Some("info") => Severity::Info,
                    Some("warning") => Severity::Warning,
                    Some("error") => Severity::Error,
                    Some(x) => return Err(format!("upfit.ui.notify: `{x}` is not info, warning or error")),
                };
                if t.len() > limits::TEXT {
                    return Err(format!("upfit.ui.notify: the message is longer than {} bytes", limits::TEXT));
                }
                if self.out.messages.len() < limits::MESSAGES {
                    self.out.messages.push(Message { severity, text: t });
                }
            }
            "open" => {
                let p = text(0).ok_or("upfit.ui.open: which panel?")?;
                self.out.close.retain(|x| *x != p);
                self.out.open.retain(|x| *x != p);
                self.out.open.push(p);
            }
            "close" => {
                let p = panel(0)?;
                self.out.open.retain(|x| *x != p);
                self.out.close.retain(|x| *x != p);
                self.out.close.push(p);
            }
            _ => {
                let id = text(0).ok_or("upfit.ui.set: which widget?")?;
                let p = panel(2)?;
                self.set.push((p, id, args.get(1).cloned().unwrap_or(Value::Null)));
            }
        }
        Ok(Value::Null)
    }

    fn run(&mut self, table: &str, name: &str, args: &[Value]) -> std::result::Result<Value, String> {
        if table == "library" {
            let dir = self.library.clone().unwrap_or_else(|| upfit_library::LibrarySettings::load().library_dir);
            return self.session.library(name, args, &dir);
        }
        self.session.call(name, args)
    }

    fn fail(&mut self, e: String) -> std::result::Result<Value, String> {
        self.failed.get_or_insert(e.clone());
        Err(e)
    }
}

/// How a script function is called.
struct Call<'a> {
    func: &'a str,
    args: Vec<Value>,
    may_edit: bool,
    panel: Option<&'a str>,
    /// default undo label after the add-on's name
    title: String,
}

impl LoadedAddon {
    pub fn commands(&self) -> &[CommandSpec] {
        &self.spec().commands
    }
    pub fn panels(&self) -> &[PanelSpec] {
        &self.spec().panels
    }
    pub fn checks(&self) -> &[CheckSpec] {
        &self.spec().checks
    }

    /// May this add-on's actions change the document? Off after [`LoadedAddon::from_files`];
    /// [`crate::AddonManager::load`] sets it (built-in, or the user agreed once). A host that
    /// loads the files itself passes [`crate::AddonManager::edit_allowed`].
    pub fn set_edit_allowed(&mut self, yes: bool) {
        self.edit_allowed = yes;
    }

    /// Asset Library folder for `upfit.library.*`. None (the default) = the folder in the user's
    /// library settings, read at each call.
    pub fn set_library_dir(&mut self, dir: Option<std::path::PathBuf>) {
        self.library_dir = dir;
    }

    /// Tell scripts which faces are selected in the mesh tools (`upfit.scene.selected_faces`):
    /// (node, face numbers), for the document of the calls that follow. None = no face selection.
    pub fn set_face_selection(&self, faces: Option<(usize, Vec<u32>)>) {
        *self.faces.lock().unwrap() = faces;
    }

    /// Texture bytes for documents handed over without them (`Scene::clone_without_textures`):
    /// `texture_colors` reads them, and a library insert knows textures the model already has.
    /// Give the same book ([`crate::TextureBook::update`]) to every add-on; it is shared, not copied.
    pub fn set_textures(&self, book: crate::TextureBook) {
        *self.textures.lock().unwrap() = book;
    }

    fn refused(&self, message: impl Into<String>) -> AddonError {
        AddonError::Refused { addon: self.id().to_string(), message: message.into() }
    }

    fn need_v2(&self, c: Capability, what: &str) -> Result<()> {
        if self.manifest().has(c) {
            Ok(())
        } else {
            Err(self.refused(no_capability(self.id(), what, c)))
        }
    }

    /// Run a script function with `upfit.scene` / `upfit.ui` connected to `doc`.
    /// `Ok(None)` = the script has no such function.
    fn call_v2(&self, doc: DocView<'_>, c: Call<'_>, limits: Limits) -> Result<(Option<Value>, Outcome, Vec<(String, String, Value)>)> {
        let mut session = Session::new(doc);
        session.faces = self.faces.lock().unwrap().clone();
        session.textures = self.textures.lock().unwrap().clone();
        let host = RefCell::new(Host { session, may_edit: c.may_edit, edit_allowed: self.edit_allowed, failed: None, panel: c.panel.map(str::to_string), out: Outcome::default(), set: vec![], library: self.library_dir.clone() });
        let extra = std::cell::Cell::new(LIBRARY_TIME);
        let budget = self.budget.clone();
        let r = self.guarded_with(limits, |lua| {
            let m: Table = lua.registry_value(&self.module)?;
            let LuaValue::Function(f) = m.raw_get(c.func)? else { return Ok(None) };
            let args = c.args.iter().map(|a| lua.to_value_with(a, crate::runtime::ser_opts())).collect::<mlua::Result<Vec<_>>>()?;
            lua.scope(|s| {
                let cur: Table = lua.named_registry_value(CURRENT)?;
                let dispatch: Function = s.create_function(|lua, (table, name, args): (String, String, MultiValue)| {
                    budget.check()?;
                    if args.len() > 16 {
                        return Err(mlua::Error::runtime(format!("upfit.{table}.{name}: too many arguments")));
                    }
                    let kept = budget.charged();
                    let args = args.iter().map(|a| crate::convert::to_json(lua, &budget, a)).collect::<mlua::Result<Vec<_>>>()?;
                    let t = Instant::now();
                    let v = host.borrow_mut().call(&table, &name, args).map_err(mlua::Error::runtime);
                    // a change keeps what it was given until the action ends, a read does not
                    if !changes(&table, &name) && table != "ui" {
                        budget.release(kept);
                    }
                    if table == "library" {
                        let more = t.elapsed().min(extra.get());
                        extra.set(extra.get() - more);
                        if let Some(d) = budget.deadline.lock().unwrap().as_mut() {
                            *d += more;
                        }
                    }
                    let list = match v? {
                        Value::Object(mut m) if m.contains_key("__multi") => m.remove("__multi").and_then(|x| x.as_array().cloned()).unwrap_or_default(),
                        v => vec![v],
                    };
                    list.iter().map(|v| lua.to_value_with(v, crate::runtime::ser_opts())).collect::<mlua::Result<MultiValue>>()
                })?;
                cur.raw_set("call", dispatch)?;
                let r = f.call::<LuaValue>(MultiValue::from_vec(args));
                cur.raw_set("call", LuaValue::Nil)?;
                r.map(Some)
            })
        });
        let host = host.into_inner();
        if let Some(f) = host.failed {
            return Err(self.refused(format!("{f}. Nothing was changed")));
        }
        let value = match r? {
            None => None,
            Some(LuaValue::Nil) => Some(Value::Null),
            Some(v) => Some(self.to_json(v)?),
        };
        for p in host.out.open.iter().chain(&host.out.close) {
            if !self.panels().iter().any(|x| x.id == *p) {
                return Err(self.refused(format!("there is no panel `{p}`. Nothing was changed")));
            }
        }
        let mut out = host.out;
        let title = host.session.label.clone().unwrap_or(c.title);
        (out.edit, out.select) = host.session.finish(format!("{}: {title}", self.manifest().name));
        Ok((value, out, host.set))
    }

    /// An action: `func` must exist.
    fn act(&self, doc: DocView<'_>, c: Call<'_>) -> Result<Outcome> {
        let func = c.func.to_string();
        let (v, out, set) = self.call_v2(doc, c, self.limits())?;
        if v.is_none() {
            return Err(self.refused(format!("the script has no function `{func}`")));
        }
        self.store(set);
        Ok(out)
    }

    fn store(&self, set: Vec<(String, String, Value)>) {
        let mut st = self.state.lock().unwrap();
        for (p, id, v) in set {
            if let Some(p) = st.get_mut(&p) {
                p.values.insert(id, v);
            }
        }
    }

    // ----------------------------------------------------------------------------- commands --

    /// Run a command. `args` = JSON object of its arguments (null = defaults); `node` = the node
    /// it was chosen on (node context menu).
    pub fn run_command(&self, doc: DocView<'_>, id: &str, args: &Value, node: Option<usize>) -> Result<Outcome> {
        self.need_v2(Capability::Commands, "a command")?;
        let Some(c) = self.commands().iter().find(|c| c.id == id) else { return Err(AddonError::NotFound(format!("{}:{id}", self.id()))) };
        if let Some(n) = node {
            if n >= doc.scene.nodes.len() {
                return Err(self.refused(format!("node {n} does not exist")));
            }
            if !scene_api::node_matches(doc.scene, n, &c.filter) {
                return Err(self.refused(format!("\"{}\" does not work on {}", c.title, doc.scene.nodes[n].name)));
            }
        }
        let args = c.check_args(args).map_err(|e| self.refused(e))?;
        self.act(doc, Call { func: "command", args: vec![json!(id), args, json!(node)], may_edit: true, panel: None, title: c.title.clone() })
    }

    /// Is `c` offered in the context menu of `node`?
    pub fn command_fits(c: &CommandSpec, scene: &upfit_scene::Scene, node: usize) -> bool {
        c.offered_in(upfit_sdk::CommandPlace::Node) && node < scene.nodes.len() && scene_api::node_matches(scene, node, &c.filter)
    }

    // ------------------------------------------------------------------------------- panels --

    fn panel_spec(&self, panel: &str) -> Result<&PanelSpec> {
        self.need_v2(Capability::Panel, "a panel")?;
        self.panels().iter().find(|p| p.id == panel).ok_or_else(|| AddonError::NotFound(format!("{}:{panel}", self.id())))
    }

    /// Open a panel or dialog (fresh widget values) and tell the script (`opened`). Then ask for
    /// [`LoadedAddon::panel_tree`].
    pub fn open_panel(&self, doc: DocView<'_>, panel: &str) -> Result<Outcome> {
        self.panel_spec(panel)?;
        self.state.lock().unwrap().insert(panel.to_string(), PanelState::default());
        let r = self.deliver(doc, panel, &UiEvent::Opened, None);
        if r.is_err() {
            self.state.lock().unwrap().remove(panel);
        }
        r
    }

    /// Close it: the script gets `closed`, then its values, overlays and pick are dropped (also
    /// when the script fails).
    pub fn close_panel(&self, doc: DocView<'_>, panel: &str) -> Result<Outcome> {
        self.panel_spec(panel)?;
        if !self.is_open(panel) {
            return Ok(Outcome::default());
        }
        let r = self.deliver(doc, panel, &UiEvent::Closed, None);
        self.state.lock().unwrap().remove(panel);
        r
    }

    pub fn is_open(&self, panel: &str) -> bool {
        self.state.lock().unwrap().contains_key(panel)
    }

    fn panel_state(&self, panel: &str) -> Result<PanelState> {
        self.panel_spec(panel)?;
        self.state.lock().unwrap().get(panel).cloned().ok_or_else(|| self.refused(format!("the panel `{panel}` is not open")))
    }

    /// The panel's widgets for the current document: ask again after every event and every
    /// document change. Input widgets carry their current value.
    pub fn panel_tree(&self, doc: DocView<'_>, panel: &str) -> Result<PanelTree> {
        let st = self.panel_state(panel)?;
        let (v, _, _) = self.call_v2(doc, Call { func: "panel", args: vec![json!(panel), Value::Object(st.values.clone())], may_edit: false, panel: Some(panel), title: String::new() }, self.limits())?;
        let Some(v) = v else { return Err(self.refused("the script has no function `panel`")) };
        let mut tree: PanelTree = if v.is_null() { PanelTree::default() } else { self.typed("panel", v)? };
        let mut values = st.values;
        let nodes = doc.scene.nodes.len();
        tree.for_each_mut(&mut |w| {
            let Some(id) = w.id().map(str::to_string) else { return };
            if matches!(w, Widget::Button { .. }) {
                return;
            }
            match w.value() {
                Some(v) if !v.is_null() => {
                    values.insert(id, v);
                }
                _ => {
                    // a remembered value the widget can no longer take (row gone, option gone)
                    let keep = values.get(&id).filter(|v| w.check_value(v).is_ok() && !(matches!(w, Widget::NodePicker { .. }) && v.as_u64().is_some_and(|n| n as usize >= nodes))).cloned();
                    match keep {
                        Some(v) => w.set_value(&v),
                        None => {
                            values.remove(&id);
                        }
                    }
                }
            }
        });
        tree.validate().map_err(|e| AddonError::Data { addon: self.id().into(), message: format!("panel `{panel}`: {e}") })?;
        for w in tree.all() {
            let bad = match w {
                Widget::NodePicker { value: Some(n), .. } => (*n >= nodes).then_some(*n),
                Widget::List { items, .. } => items.iter().filter_map(|i| i.node).find(|n| *n >= nodes),
                _ => None,
            };
            if let Some(n) = bad {
                return Err(AddonError::Data { addon: self.id().into(), message: format!("panel `{panel}`: node {n} does not exist") });
            }
        }
        if let Some(p) = self.state.lock().unwrap().get_mut(panel) {
            p.tree = Some(tree.clone());
            p.values = values;
        }
        Ok(tree)
    }

    /// Deliver a user action. The event is checked against the tree (or pick request) the host
    /// showed last. After applying the outcome, ask for the tree and the viewport request again.
    pub fn send_event(&self, doc: DocView<'_>, panel: &str, ev: &UiEvent) -> Result<Outcome> {
        let mut st = self.panel_state(panel)?;
        let widget = |id: &str| st.tree.as_ref().and_then(|t| t.find(id)).ok_or_else(|| self.refused(format!("the panel shows no widget `{id}`")));
        let mut title = None;
        match ev {
            UiEvent::Opened | UiEvent::Closed => return Err(self.refused("use open_panel / close_panel")),
            UiEvent::Clicked { id } => match widget(id)? {
                Widget::Button { text, enabled: true, .. } => title = Some(text.clone()),
                Widget::Button { .. } => return Err(self.refused(format!("`{id}` is switched off"))),
                _ => return Err(self.refused(format!("`{id}` is not a button"))),
            },
            UiEvent::Changed { id, value } => {
                let w = widget(id)?;
                if !w.enabled() {
                    return Err(self.refused(format!("`{id}` is switched off")));
                }
                w.check_value(value).map_err(|e| self.refused(e))?;
                if let (Widget::NodePicker { filter, .. }, Some(n)) = (w, value.as_u64()) {
                    if n as usize >= doc.scene.nodes.len() || !scene_api::node_matches(doc.scene, n as usize, filter) {
                        return Err(self.refused(format!("node {n} cannot be chosen here")));
                    }
                }
                title = Some(w.caption().to_string()).filter(|t| !t.is_empty());
                st.values.insert(id.clone(), value.clone());
            }
            UiEvent::Picked { id, node, point } => {
                let Some(p) = st.viewport.pick.as_ref().filter(|p| p.id == *id) else { return Err(self.refused(format!("no pick `{id}` is running"))) };
                if let Some(n) = *node {
                    if n >= doc.scene.nodes.len() || !scene_api::node_matches(doc.scene, n, &p.filter) {
                        return Err(self.refused("that part cannot be picked here"));
                    }
                }
                let missing = match p.kind {
                    PickKind::Node => node.is_none(),
                    PickKind::Point => !point.is_some_and(|p| p.iter().all(|x| x.is_finite())),
                };
                if missing {
                    return Err(self.refused("the pick has no result"));
                }
            }
            UiEvent::PickCancelled { id } => {
                if st.viewport.pick.as_ref().is_none_or(|p| p.id != *id) {
                    return Err(self.refused(format!("no pick `{id}` is running")));
                }
            }
        }
        let before = self.state.lock().unwrap().insert(panel.to_string(), st);
        let r = self.deliver(doc, panel, ev, title);
        if let (Err(_), Some(b)) = (&r, before) {
            // a failed action keeps the values the user had
            self.state.lock().unwrap().insert(panel.to_string(), b);
        }
        r
    }

    fn deliver(&self, doc: DocView<'_>, panel: &str, ev: &UiEvent, title: Option<String>) -> Result<Outcome> {
        let spec = self.panel_spec(panel)?;
        let values = self.state.lock().unwrap().get(panel).map(|p| p.values.clone()).unwrap_or_default();
        let c = Call { func: "event", args: vec![json!(panel), json!(ev), Value::Object(values)], may_edit: true, panel: Some(panel), title: title.unwrap_or_else(|| spec.title.clone()) };
        // a panel without event() is fine as long as it only shows things
        let (_, out, set) = self.call_v2(doc, c, self.limits())?;
        self.store(set);
        Ok(out)
    }

    /// What an open panel wants to see in the viewport (empty without the `viewport`
    /// capability or function). Holds until the next event, document change or close.
    pub fn viewport(&self, doc: DocView<'_>, panel: &str) -> Result<ViewportRequest> {
        let st = self.panel_state(panel)?;
        let req = self.ask_viewport(doc, panel, st.values)?;
        if let Some(p) = self.state.lock().unwrap().get_mut(panel) {
            p.viewport = req.clone();
        }
        Ok(req)
    }

    /// What [`LoadedAddon::viewport`] would say if the widget `id` held `value`: for a value the user is still
    /// dragging. Nothing is kept, and the script gets no event.
    pub fn viewport_preview(&self, doc: DocView<'_>, panel: &str, id: &str, value: &Value) -> Result<ViewportRequest> {
        let mut st = self.panel_state(panel)?;
        let w = st.tree.as_ref().and_then(|t| t.find(id)).ok_or_else(|| self.refused(format!("the panel shows no widget `{id}`")))?;
        w.check_value(value).map_err(|e| self.refused(e))?;
        st.values.insert(id.to_string(), value.clone());
        self.ask_viewport(doc, panel, st.values)
    }

    fn ask_viewport(&self, doc: DocView<'_>, panel: &str, values: Map<String, Value>) -> Result<ViewportRequest> {
        let mut req = ViewportRequest::default();
        if self.manifest().has(Capability::Viewport) {
            let (v, _, _) = self.call_v2(doc, Call { func: "viewport", args: vec![json!(panel), Value::Object(values)], may_edit: false, panel: Some(panel), title: String::new() }, self.limits())?;
            if let Some(v) = v.filter(|v| !v.is_null()) {
                req = self.typed("viewport", v)?;
                req.validate(doc.scene.nodes.len()).map_err(|e| AddonError::Data { addon: self.id().into(), message: format!("viewport: {e}") })?;
            }
        }
        Ok(req)
    }

    // ----------------------------------------------------------------------------- findings --

    /// The add-on's findings for the document as it is, unfiltered. `skip` leaves out checks the
    /// caller does not want.
    pub fn findings(&self, doc: DocView<'_>) -> Result<Vec<AddonFinding>> {
        self.need_v2(Capability::Findings, "findings()")?;
        let mut l = self.limits();
        l.time = l.time.min(FINDINGS_TIME);
        let (v, _, _) = self.call_v2(doc, Call { func: "findings", args: vec![], may_edit: false, panel: None, title: String::new() }, l)?;
        let Some(v) = v else { return Ok(vec![]) };
        let f: Vec<AddonFinding> = self.typed("findings", crate::runtime::empty_seq(v))?;
        check::validate_findings(&f, self.checks(), doc.scene.nodes.len(), doc.scene.materials.len()).map_err(|e| AddonError::Data { addon: self.id().into(), message: format!("findings: {e}") })?;
        Ok(f)
    }

    /// Registry id of one of this add-on's checks.
    pub fn check_id(&self, check: &str) -> String {
        format!("{}/{check}", self.id())
    }

    /// [`LoadedAddon::findings`] in the shape of the shared findings list. Filter with
    /// [`upfit_export::checks::CheckSettings::apply`].
    pub fn check_findings(&self, doc: DocView<'_>) -> Result<Vec<CheckFinding>> {
        Ok(self.findings(doc)?.iter().map(|f| self.shared(doc, f)).collect())
    }

    pub(crate) fn shared(&self, doc: DocView<'_>, f: &AddonFinding) -> CheckFinding {
        let spec = self.checks().iter().find(|c| c.id == f.check);
        let id = self.check_id(&f.check);
        let s = doc.scene;
        let nodes: Vec<TargetNode> = f.nodes.iter().map(|&n| TargetNode { node: n, name: s.nodes[n].name.clone(), triangles: s.nodes[n].mesh.map(|m| s.meshes[m].triangle_count()).unwrap_or(0), share: 0.0 }).collect();
        CheckFinding {
            check: id.clone(),
            finding: Finding {
                id: id.clone(),
                severity: check_severity(f.severity.or(spec.map(|c| c.severity)).unwrap_or(Severity::Warning)),
                message: f.message.clone(),
                measured: 0.0,
                reference: 0.0,
                unit: String::new(),
                source: format!("add-on {}", self.manifest().name),
                subject: nodes.first().map(|n| n.name.clone()),
            },
            hint: spec.map(|c| c.hint.clone()).unwrap_or_default(),
            targets: FindingTargets { id, nodes, materials: f.materials.clone(), ..Default::default() },
            meta: vec![],
        }
    }

    /// Entries for the shared check registry ([`upfit_export::checks::register_external`]).
    pub fn external_checks(&self) -> Vec<ExternalCheck> {
        self.checks()
            .iter()
            .map(|c| ExternalCheck {
                id: self.check_id(&c.id),
                title: c.title.clone(),
                category: serde_json::from_value(json!(c.category)).unwrap_or(upfit_export::checks::Category::Files),
                default_severity: check_severity(c.severity),
                default_enabled: c.enabled,
                explanation: c.explanation.clone(),
                fix_hint: c.hint.clone(),
                source: format!("add-on {}", self.manifest().name),
                one_click_fix: c.fix,
                replaces: c.replaces.clone(),
            })
            .collect()
    }

    /// Run a finding's fix: `fix(action, args)`, one undo step.
    pub fn run_fix(&self, doc: DocView<'_>, fix: &FixSpec) -> Result<Outcome> {
        self.need_v2(Capability::Findings, "a fix")?;
        self.act(doc, Call { func: "fix", args: vec![json!(fix.action), fix.args.clone()], may_edit: true, panel: None, title: fix.label.clone() })
    }

    /// The fix of `finding` for the document as it is now: the checks run again and the finding
    /// is looked up by check, message and nodes, so an old list cannot fix the wrong part.
    /// `None` = gone, or it has no fix.
    pub fn fix_for(&self, doc: DocView<'_>, finding: &CheckFinding) -> Result<Option<FixSpec>> {
        let same = |f: &AddonFinding| self.check_id(&f.check) == finding.check && f.message == finding.finding.message && f.nodes.iter().eq(finding.targets.nodes.iter().map(|n| &n.node));
        Ok(self.findings(doc)?.into_iter().find(same).and_then(|f| f.fix))
    }
}

/// Time cap a host normally gives [`fix_all`].
pub const FIX_ALL_TIME: Duration = Duration::from_secs(10);

/// What [`fix_all`] did.
#[derive(Debug, Clone, Default)]
pub struct FixAll {
    /// Every fix as ONE undo step (`edit` = None: nothing was fixed), with all messages.
    pub outcome: Outcome,
    /// Fixes that ran.
    pub fixed: usize,
    /// Findings whose fix failed or was refused: `<finding>: <why>`. Their changes are left out.
    pub failed: Vec<String>,
    /// The time ran out before every finding was tried; `edit` holds what was done until then.
    pub timed_out: bool,
}

/// Apply the fix of every finding of `addons` that `keep` accepts, each on the model the one
/// before left, as one undo step. The findings are asked for again after every fix, so one that
/// went away with an earlier fix is not touched. `time` is checked between fixes: the last one
/// may still take its own call limit.
pub fn fix_all(addons: &[&LoadedAddon], doc: DocView<'_>, keep: &dyn Fn(&LoadedAddon, DocView<'_>, &AddonFinding) -> bool, time: Duration) -> Result<FixAll> {
    let end = Instant::now() + time;
    let mut out = FixAll::default();
    let mut work: Option<upfit_scene::Scene> = None;
    let mut edits = vec![];
    let mut title = String::new();
    // the working copy has no texture bytes: keep the document's own readable
    if doc.scene.textures.iter().any(|t| t.dds.is_some()) {
        let mut book = crate::TextureBook::default();
        for a in addons.iter().filter(|a| a.textures.lock().unwrap().is_empty()) {
            if book.is_empty() {
                book = crate::TextureBook::of(doc.scene);
            }
            a.set_textures(book.clone());
        }
    }
    'all: for a in addons {
        let mut tried: std::collections::BTreeSet<String> = Default::default();
        loop {
            let view = work.as_ref().map_or(doc, DocView::new);
            let found = match a.findings(view) {
                Ok(f) => f,
                // one add-on: its error is the answer; several: go on with the others
                Err(e) if addons.len() == 1 && edits.is_empty() => return Err(e),
                Err(e) => {
                    out.failed.push(e.to_string());
                    break;
                }
            };
            let key = |f: &AddonFinding| format!("{}|{}|{:?}|{:?}", f.check, f.message, f.nodes, f.materials);
            let Some(f) = found.into_iter().find(|f| f.fix.is_some() && !tried.contains(&key(f)) && keep(a, view, f)) else { break };
            if Instant::now() >= end {
                out.timed_out = true;
                break 'all;
            }
            tried.insert(key(&f));
            let fix = f.fix.clone().unwrap();
            let r = a.run_fix(view, &fix).and_then(|o| {
                if let Some(e) = &o.edit {
                    let w = work.get_or_insert_with(|| doc.scene.clone_without_textures());
                    e.apply(w).map_err(|e| a.refused(e.0))?;
                }
                Ok(o)
            });
            match r {
                Ok(o) => {
                    out.fixed += 1;
                    out.outcome.messages.extend(o.messages);
                    if let Some(e) = o.edit {
                        edits.push(e);
                        title = format!("{}: {}", a.manifest().name, fix.label);
                    }
                }
                Err(e) => out.failed.push(format!("{}: {e}", f.message)),
            }
        }
    }
    out.outcome.messages.truncate(limits::MESSAGES);
    if edits.len() > 1 {
        let who = if let [a] = addons { a.manifest().name.as_str() } else { "Add-ons" };
        title = format!("{who}: {} fixes", edits.len());
    }
    out.outcome.edit = (!edits.is_empty()).then_some(SceneEdit::Batch { label: title, edits });
    Ok(out)
}

fn check_severity(s: Severity) -> CheckSeverity {
    match s {
        Severity::Info => CheckSeverity::Info,
        Severity::Warning => CheckSeverity::Warning,
        Severity::Error => CheckSeverity::Severe,
    }
}

