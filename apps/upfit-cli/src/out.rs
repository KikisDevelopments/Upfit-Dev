//! Global output flags shared by every command: `--json` (one JSON document on
//! stdout), `--quiet` (no human chatter), `--strict` (findings / warnings -> exit 1).
//!
//! Exit codes: 0 ok, 1 findings or warnings with `--strict`, 2 usage (clap; `verify`: also errors
//! found), 3 failure (`validate`: also errors found).

use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, Default)]
pub struct Out {
    pub json: bool,
    pub quiet: bool,
    pub strict: bool,
}

static OUT: OnceLock<Out> = OnceLock::new();

pub fn init(o: Out) {
    let _ = OUT.set(o);
}

pub fn get() -> Out {
    OUT.get().copied().unwrap_or_default()
}

pub const EXIT_OK: i32 = 0;
pub const EXIT_FINDINGS: i32 = 1;
pub const EXIT_FAILURE: i32 = 3;

/// Human line (suppressed by `--json` and `--quiet`).
#[macro_export]
macro_rules! say {
    ($($t:tt)*) => {{
        let o = $crate::out::get();
        if !o.json && !o.quiet {
            println!($($t)*);
        }
    }};
}

/// Print the command's JSON document (only with `--json`).
pub fn json(v: &serde_json::Value) {
    if get().json {
        println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
    }
}

/// Exit code for a command that found `errors` (failure) / `findings` (warnings).
pub fn code(errors: usize, findings: usize) -> i32 {
    if errors > 0 {
        EXIT_FAILURE
    } else if findings > 0 && get().strict {
        EXIT_FINDINGS
    } else {
        EXIT_OK
    }
}

/// Findings-only exit code (errors count as findings, never as failure): health, preview.
pub fn findings_code(findings: usize) -> i32 {
    if findings > 0 && get().strict {
        EXIT_FINDINGS
    } else {
        EXIT_OK
    }
}
