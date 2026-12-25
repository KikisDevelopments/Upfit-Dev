//! Host API v2: add-on checks and their findings (capability `findings`).
//!
//! `M.checks` declares them; the host lists them in the shared check registry as
//! `<add-on id>/<check id>`, where the user can switch or re-grade them like any other check.
//! `findings()` returns the current findings; a finding's `fix` is run by `fix(action, args)` as
//! one undo step.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ui::seq;
use crate::{limits, Severity};

fn yes() -> bool {
    true
}
fn warning() -> Severity {
    Severity::Warning
}

/// One declared check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckSpec {
    /// Unique in the add-on; the registry id is `<add-on id>/<id>`.
    pub id: String,
    pub title: String,
    /// Registry category ([`CATEGORIES`]).
    pub category: String,
    #[serde(default = "warning")]
    pub severity: Severity,
    /// On unless the user switches it off.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Plain words: what it looks at and why it matters.
    pub explanation: String,
    /// What to do about a finding.
    #[serde(default)]
    pub hint: String,
    /// Findings can carry a one-click fix.
    #[serde(default)]
    pub fix: bool,
    /// Ids of Upfit's own checks this one does the work of. They are hidden while this
    /// check is on.
    #[serde(default, deserialize_with = "seq", skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<String>,
}

/// Category names of the check registry.
pub const CATEGORIES: [&str; 15] = ["textures", "materials", "lods", "glass", "lights", "sirens", "ids", "rig", "joints", "collision", "meta", "package", "budget", "kits", "files"];

/// One-click fix of a finding: the host calls `fix(action, args)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixSpec {
    /// Button text, and the undo label after the add-on's name.
    pub label: String,
    pub action: String,
    #[serde(default)]
    pub args: Value,
}

/// One finding of an add-on check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddonFinding {
    /// [`CheckSpec::id`].
    pub check: String,
    pub message: String,
    /// Default: the check's severity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    /// Node ids "Go to" selects.
    #[serde(default, deserialize_with = "seq", skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<usize>,
    /// Material ids "Go to" selects.
    #[serde(default, deserialize_with = "seq", skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<FixSpec>,
}

pub(crate) fn check_checks(c: &[CheckSpec]) -> Result<(), String> {
    crate::ui::check_ids("check", c.iter().map(|c| c.id.as_str()), limits::CHECKS)?;
    for x in c {
        if !CATEGORIES.contains(&x.category.as_str()) {
            return Err(format!("check `{}`: category `{}` is not one of {}", x.id, x.category, CATEGORIES.join(", ")));
        }
        if x.title.trim().is_empty() || x.title.len() > limits::TITLE || x.explanation.trim().is_empty() || x.explanation.len() > limits::TEXT || x.hint.len() > limits::TEXT {
            return Err(format!("check `{}` needs a title and an explanation (title at most {} bytes, texts at most {})", x.id, limits::TITLE, limits::TEXT));
        }
    }
    Ok(())
}

/// Findings of one run: limits, declared checks, existing nodes / materials.
pub fn validate_findings(f: &[AddonFinding], checks: &[CheckSpec], nodes: usize, materials: usize) -> Result<(), String> {
    if f.len() > limits::FINDINGS {
        return Err(format!("{} findings (at most {})", f.len(), limits::FINDINGS));
    }
    for x in f {
        let Some(c) = checks.iter().find(|c| c.id == x.check) else { return Err(format!("finding of an undeclared check `{}`", x.check)) };
        if x.message.trim().is_empty() || x.message.len() > limits::TEXT {
            return Err(format!("check `{}`: a finding needs a message of at most {} bytes", x.check, limits::TEXT));
        }
        if let Some(n) = x.nodes.iter().find(|n| **n >= nodes) {
            return Err(format!("check `{}`: node {n} does not exist", x.check));
        }
        if let Some(m) = x.materials.iter().find(|m| **m >= materials) {
            return Err(format!("check `{}`: material {m} does not exist", x.check));
        }
        if x.nodes.len() + x.materials.len() > limits::FINDING_TARGETS {
            return Err(format!("check `{}`: more than {} targets in one finding", x.check, limits::FINDING_TARGETS));
        }
        if x.fix.is_some() && !c.fix {
            return Err(format!("check `{}` returned a fix but does not declare `fix = true`", x.check));
        }
    }
    Ok(())
}
