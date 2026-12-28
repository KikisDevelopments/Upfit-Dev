//! What Discord may show (`upfit-presence`): the product and one general activity. No
//! file name, path or model name can get there, the crate has no field for one. Without an
//! application id, or with the setting off, nothing is opened and no thread is started.

use std::time::SystemTime;

use upfit_presence::{Activity, Config, Presence, Product as Shown, State as Doing, Status, APP_ID};

use crate::app::State;
use crate::launcher::{Product, Screen};

pub struct PresenceUi {
    /// the setting
    pub on: bool,
    link: Option<Presence>,
    since: SystemTime,
    last: Option<Activity>,
}

impl Default for PresenceUi {
    fn default() -> Self {
        PresenceUi { on: true, link: None, since: SystemTime::now(), last: None }
    }
}

fn activity(st: &State) -> Option<(Shown, Doing)> {
    let open = st.scene.is_some();
    match st.launcher.screen {
        Screen::Launcher | Screen::Setup => None,
        Screen::Check => Some((Shown::Check, if crate::verify_ui::in_use(st) { Doing::CheckingFiles } else { Doing::Idle })),
        Screen::Editor => {
            let p = if crate::launcher::product(st) == Product::Sirens { Shown::Sirens } else { Shown::Studio };
            Some((p, match p {
                _ if st.batch.busy() => Doing::Exporting,
                _ if !open => Doing::Idle,
                Shown::Sirens => Doing::PaintingSirenPattern,
                _ => Doing::EditingVehicle,
            }))
        }
    }
}

/// Every frame, on every screen. Never waits.
pub fn tick(st: &mut State) {
    let now = activity(st);
    let p = &mut st.presence;
    let new = p.link.is_none();
    let link = p.link.get_or_insert_with(|| Presence::new(Config { app_id: APP_ID.map(str::to_owned), enabled: p.on }));
    let now = now.map(|(product, state)| Activity { product, state, since: Some(p.since) });
    if new || now != p.last {
        match now {
            Some(a) => link.set(a),
            None => link.clear(),
        }
        p.last = now;
    }
}

pub fn setting(st: &mut State, ui: &mut eframe::egui::Ui) {
    use crate::theme::TEXT_DIM;
    use eframe::egui::{Label, RichText};
    let r = ui.checkbox(&mut st.presence.on, "Show in Discord that I am using Upfit");
    crate::ui_script::probe("prefs_presence", r.rect);
    if r.changed() {
        // a new link with the new setting is made in the next frame; dropping this one clears the text
        st.presence.link = None;
        crate::selected_mode::save(st);
    }
    let now = match st.presence.link.as_ref().map(Presence::status) {
        None | Some(Status::Off) => "Off. Nothing is sent.".to_string(),
        Some(Status::NoAppId) => "Not available in this build of Upfit. Nothing is sent.".into(),
        Some(Status::DiscordNotRunning) => "Discord is not running.".into(),
        Some(Status::Connected) => "Connected.".into(),
        Some(Status::Error(e)) => e,
    };
    ui.add(Label::new(RichText::new(format!("Shows the product and a general activity such as \"Editing a vehicle\". Never a file, folder or model name. {now}")).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
}

/// Part of `launchdump`. `attempted` = the crate got past its two "do nothing" cases.
pub fn dump(st: &State) -> String {
    let s = st.presence.link.as_ref().map(Presence::status);
    let attempted = !matches!(s, None | Some(Status::Off | Status::NoAppId));
    format!("presence setting {} id {} status {s:?} attempted {attempted} shows {:?}", st.presence.on, if APP_ID.is_some() { "set" } else { "none" }, st.presence.last.map(|a| (a.product, a.state)))
}
