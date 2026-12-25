//! Checks add-ons add to the registry. Only the entry lives here, so the list, the
//! per-project switches and the severity overrides treat them like any other check; running them
//! is the add-on host's job (they are scripts with their own time limit).

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex};

use super::{registry_table, Category, CheckInfo, Origin, Severity, Verified};

/// One check of an add-on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExternalCheck {
    /// `<add-on id>/<check id>`.
    pub id: String,
    pub title: String,
    pub category: Category,
    pub default_severity: Severity,
    pub default_enabled: bool,
    pub explanation: String,
    pub fix_hint: String,
    /// `add-on <name>`.
    pub source: String,
    pub one_click_fix: bool,
    /// Built-in checks this one does the work of: hidden while it is on.
    pub replaces: Vec<String>,
}

struct State {
    owners: BTreeMap<String, Vec<ExternalCheck>>,
    merged: &'static [CheckInfo],
    /// `registry()` hands out `&'static` data. Lists are kept for the life of the process and
    /// reused, so switching an add-on off and on again does not grow memory.
    seen: HashMap<Vec<ExternalCheck>, &'static [CheckInfo]>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State { owners: BTreeMap::new(), merged: registry_table(), seen: HashMap::new() }));

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn merged() -> &'static [CheckInfo] {
    state().merged
}

/// Registered add-on checks that replace built-in check `id`.
pub fn replaced_by(id: &str) -> Vec<String> {
    state().owners.values().flatten().filter(|c| c.replaces.iter().any(|r| r == id)).map(|c| c.id.clone()).collect()
}

/// List `checks` as add-on `owner`'s, replacing what it had. Ids outside `<owner>/` or already
/// taken by a built-in check are refused.
pub fn register_external(owner: &str, checks: Vec<ExternalCheck>) -> Result<(), String> {
    for c in &checks {
        if !c.id.strip_prefix(owner).is_some_and(|r| r.len() > 1 && r.starts_with('/')) {
            return Err(format!("check id `{}` must start with `{owner}/`", c.id));
        }
        if registry_table().iter().any(|b| b.id == c.id || b.id.strip_suffix('*').is_some_and(|p| c.id.starts_with(p))) {
            return Err(format!("check id `{}` belongs to a built-in check", c.id));
        }
        if let Some(r) = c.replaces.iter().find(|r| !registry_table().iter().any(|b| b.id == r.as_str())) {
            return Err(format!("check `{}` replaces `{r}`, which is not a built-in check", c.id));
        }
    }
    let mut st = state();
    st.owners.insert(owner.to_string(), checks);
    rebuild(&mut st);
    Ok(())
}

/// Take add-on `owner`'s checks out of the registry. Stored per-project switches stay.
pub fn unregister_external(owner: &str) {
    let mut st = state();
    if st.owners.remove(owner).is_some() {
        rebuild(&mut st);
    }
}

fn rebuild(st: &mut State) {
    let all: Vec<ExternalCheck> = st.owners.values().flatten().cloned().collect();
    if all.is_empty() {
        st.merged = registry_table();
        return;
    }
    if let Some(m) = st.seen.get(&all) {
        st.merged = m;
        return;
    }
    fn keep(s: &str) -> &'static str {
        Box::leak(s.to_string().into_boxed_str())
    }
    let ext = all.iter().map(|c| CheckInfo {
        id: keep(&c.id),
        title: keep(&c.title),
        category: c.category,
        default_severity: c.default_severity,
        default_enabled: c.default_enabled,
        explanation: keep(&c.explanation),
        fix_hint: keep(&c.fix_hint),
        source: keep(&c.source),
        verified: Verified::Unverified,
        evidence: "a rule of the add-on, not measured by Upfit",
        origin: Origin::Addon,
        one_click_fix: c.one_click_fix,
        learn: &[],
    });
    let list: Vec<CheckInfo> = registry_table().iter().cloned().chain(ext).collect();
    st.merged = Box::leak(list.into_boxed_slice());
    st.seen.insert(all, st.merged);
}
