//! # Upfit add-on manager + sandboxed Lua runtime
//!
//! Public API (stable for the app's Add-ons panel and form renderer):
//!
//! * [`AddonManager`] — discovers built-in add-ons (embedded in the binary, e.g. `ulc`) and
//!   user add-ons under `<root>/<id>/` (default root [`AddonManager::default_root`] =
//!   `%LOCALAPPDATA%/upfit/addons`, overridable with `UPFIT_ADDONS_DIR` or by passing a root):
//!   [`AddonManager::list`], [`AddonManager::install`] (folder or `.zip`, manifest + API
//!   compatibility checked, atomic), [`AddonManager::uninstall`] (moves to `<root>/parked/`,
//!   never deletes), [`AddonManager::set_enabled`] (per user, `<root>/addons.json`),
//!   per-project overrides via [`project_enable_edit`] (scene prop `upfit.addons.enabled`),
//!   [`AddonManager::load`], [`AddonManager::forms_for`], [`AddonManager::contributor`]
//!   (package hook).
//! * [`LoadedAddon`] — one running add-on: [`LoadedAddon::forms`], [`LoadedAddon::data`] /
//!   [`LoadedAddon::set_data_edit`] / [`LoadedAddon::commit_data`] (one journaled undo step),
//!   [`LoadedAddon::validate`], [`LoadedAddon::export_files`], [`LoadedAddon::preview_states`],
//!   [`LoadedAddon::import`], [`LoadedAddon::run_action`].
//! * Host API v2 ([`host2`] / [`scene_api`]): [`LoadedAddon::run_command`],
//!   [`LoadedAddon::open_panel`] / [`LoadedAddon::panel_tree`] / [`LoadedAddon::send_event`],
//!   [`LoadedAddon::viewport`], [`LoadedAddon::check_findings`] / [`LoadedAddon::run_fix`]. They
//!   take a [`DocView`] and answer with an [`Outcome`] holding at most ONE edit to apply.
//! * [`context::build`] — host API v1 view of a scene ([`upfit_sdk::VehicleContext`]).
//!
//! Built-ins and user add-ons go through the same loader ([`LoadedAddon::from_files`]).
//! Every failure is an [`AddonError`]; scripts run under instruction, wall-clock and memory
//! limits ([`Limits`]) with no `io`/`os`/`debug`/`package`/`require`/`load`-of-bytecode.

pub mod builtin;
pub mod context;
mod convert;
pub mod docs;
pub mod error;
mod guard;
pub mod host2;
pub mod manager;
pub mod native;
pub mod pack;
pub mod parts;
mod pattern;
pub mod runtime;
pub mod scene_api;
pub mod textures;
pub mod xmlapi;
pub mod zipio;

pub use error::{AddonError, Result};
pub use host2::{fix_all, FixAll, Message, Outcome, FIX_ALL_TIME};
pub use manager::{project_enable_edit, project_overrides, AddonContributor, AddonFindings, AddonForms, AddonInfo, AddonManager, AddonTools, InstallOptions, Source, Status};
pub use context::read_only;
pub use pack::AddonBatch;
pub use parts::{PartData, PartMerge};
pub use runtime::{Limits, LoadedAddon};
pub use scene_api::{anchor_position, DocView};
pub use textures::TextureBook;
pub use upfit_sdk as sdk;
