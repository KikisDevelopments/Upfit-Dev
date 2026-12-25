//! Size limits of the v2 surface. Together with the per-call time, instruction and
//! memory limits they keep a script from handing the host megabytes to draw or store.

/// Characters of a widget / command / panel / check id.
pub const ID: usize = 64;
/// Bytes of a command / check title.
pub const TITLE: usize = 120;
/// Bytes of one text shown to the user (label, message, row).
pub const TEXT: usize = 4096;
/// Bytes a text widget may hold.
pub const TEXT_VALUE: usize = 64 << 10;
/// Widgets of one panel tree.
pub const WIDGETS: usize = 1000;
/// Nesting of groups and rows.
pub const WIDGET_DEPTH: usize = 8;
/// List rows + dropdown options of one panel tree.
pub const LIST_ROWS: usize = 5000;
pub const COMMANDS: usize = 64;
pub const PANELS: usize = 16;
pub const CHECKS: usize = 64;
pub const FINDINGS: usize = 500;
/// Nodes + materials of one finding.
pub const FINDING_TARGETS: usize = 500;
pub const OVERLAYS: usize = 500;
pub const OVERLAY_TEXT: usize = 200;
/// Per-node display overrides of one viewport request.
pub const DISPLAY: usize = 5000;
/// Items one paged scene read returns at most, and by default.
pub const PAGE_MAX: usize = 1000;
pub const PAGE_DEFAULT: usize = 200;
/// Bytes of a property value `node()` returns inline; longer ones are listed in `long_props`.
pub const PROP_INLINE: usize = 4096;
/// Bytes of a property value `prop()` returns / `set_prop()` stores.
pub const PROP_VALUE: usize = 1 << 20;
/// Bytes of a node / material name.
pub const NAME: usize = 100;
/// Edits one action may make.
pub const EDITS: usize = 5000;
/// Vertices one action may add by duplicating.
pub const NEW_VERTICES: usize = 5_000_000;
/// Nodes one action may add by duplicating.
pub const NEW_NODES: usize = 20_000;
/// Bytes of properties the edits of one action may hold (every edit keeps before and after).
pub const EDIT_BYTES: usize = 128 << 20;
/// Messages one call may show.
pub const MESSAGES: usize = 20;
