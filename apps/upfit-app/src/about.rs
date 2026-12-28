//! Help > About.

use eframe::egui::{self, FontId, Label, RichText, Vec2};

use crate::app::State;
use crate::brand;
use crate::theme::{BORDER, STRONG, TEXT, TEXT_DIM};
use crate::ui_script::probe;

/// The licence of the program, as `Cargo.toml` of the workspace names it. The one place it comes from.
pub const LICENCE: &str = env!("CARGO_PKG_LICENSE");
const NOT_AFFILIATED: &str = "Upfit is not affiliated with or endorsed by Rockstar Games or Take-Two Interactive.";

/// The version as people call it: "Beta 2".
pub fn name() -> String {
    upfit_update::friendly(env!("CARGO_PKG_VERSION"))
}

/// The name and, for bug reports, the exact number: "Beta 2 (0.1.0-beta.2)", "1.0.0". With the commit when the build was
/// given `UPFIT_GIT_SHA`: "Beta 2 (0.1.0-beta.2, 1a2b3c4)", "1.0.0 (1a2b3c4)".
fn version() -> String {
    exact(env!("CARGO_PKG_VERSION"), option_env!("UPFIT_GIT_SHA"))
}

fn exact(version: &str, sha: Option<&str>) -> String {
    let name = upfit_update::friendly(version);
    let sha = sha.map(str::trim).filter(|s| s.len() >= 7 && s.bytes().all(|b| b.is_ascii_hexdigit())).map(|s| &s[..7]);
    let more: Vec<&str> = Some(version).filter(|v| *v != name).into_iter().chain(sha).collect();
    if more.is_empty() { name } else { format!("{name} ({})", more.join(", ")) }
}

/// What "Copy version info" copies: enough for a bug report, nothing about the user or his files.
fn info(st: &State) -> String {
    let a = st.rs.adapter.get_info();
    format!("{} {}\nSystem: {} {}\nGraphics: {} ({:?}), driver {} {}", crate::launcher::product_name(st), version(), std::env::consts::OS, std::env::consts::ARCH, a.name, a.backend, a.driver, a.driver_info)
}

/// ATTRIBUTION.md beside the program, or in the source folder it runs from.
fn credits_file() -> Option<std::path::PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("ATTRIBUTION.md")));
    beside.into_iter().chain(crate::export_panel::dev_root().map(|r| r.join("ATTRIBUTION.md"))).find(|p| p.is_file())
}

pub fn open(st: &mut State) {
    st.launcher.about = true;
    st.launcher.credits = credits_file();
}

/// Esc closes the window before anything under it sees the key.
pub fn keyboard(st: &mut State, ctx: &egui::Context) {
    if st.launcher.about && crate::keys::take_ctx(ctx, "cancel") {
        st.launcher.about = false;
    }
}

pub fn window(st: &mut State, ctx: &egui::Context) {
    if !st.launcher.about {
        return;
    }
    let mut open = true;
    let w = egui::Window::new("About Upfit").id(egui::Id::unique("about_window")).open(&mut open).collapsible(false).resizable(false).fade_in(false).fade_out(false);
    let r = w.anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_width(430.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(52.0), egui::Sense::hover());
            brand::paint(ui.painter(), crate::launcher::art(st), r.min, 52.0);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.add_space(5.0);
                ui.label(RichText::new(crate::launcher::product_name(st)).font(FontId::new(crate::theme::pt(19.0), crate::theme::bold())).color(STRONG()));
                let r = ui.label(RichText::new(version()).color(TEXT_DIM()));
                probe("about_version", r.rect);
            });
        });
        ui.separator();
        let line = |ui: &mut egui::Ui, name: &str, t: String| {
            let r = ui.add(Label::new(RichText::new(t).color(TEXT())).wrap());
            probe(name, r.rect);
        };
        line(ui, "about_licence", format!("Licence: {LICENCE}, see LICENSE"));
        line(ui, "about_not_affiliated", NOT_AFFILIATED.into());
        line(ui, "about_credits", "Credits: ATTRIBUTION.md lists the libraries, fonts and research Upfit builds on.".into());
        crate::updates::about(st, ui);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            // a window and a button have the same colour in the dark themes
            let b = |t: &str| egui::Button::new(t.to_string()).stroke(egui::Stroke::new(1.0, BORDER()));
            let r = ui.add(b("Copy version info"));
            probe("about_copy", r.rect);
            if r.on_hover_text("Version, system and graphics card, for a bug report").clicked() {
                let t = info(st);
                crate::shell::copy(ctx, &t);
                st.launcher.copied = true;
            }
            if let Some(p) = st.launcher.credits.clone() {
                let r = ui.add(b("Show ATTRIBUTION.md"));
                probe("about_attribution", r.rect);
                if r.clicked() {
                    crate::shell::show_in_folder(&p);
                }
            }
            if st.launcher.copied {
                ui.label(RichText::new("Copied").color(TEXT_DIM()));
            }
        });
    });
    if let Some(r) = r {
        probe("about_window", r.response.rect);
    }
    st.launcher.about = open;
    st.launcher.copied &= open;
}

/// `aboutdump`
pub fn dump(st: &State) -> String {
    format!("aboutdump: open {} product {:?} version {:?} licence {LICENCE:?} info {:?}", st.launcher.about, crate::launcher::product_name(st), version(), info(st))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sha_is_shown_only_when_it_is_one() {
        assert_eq!(exact("1.0.0", None), "1.0.0");
        assert_eq!(exact("1.0.0", Some("1a2b3c4d5e6f")), "1.0.0 (1a2b3c4)");
        assert_eq!(exact("0.1.0-beta.2", None), "Beta 2 (0.1.0-beta.2)");
        assert_eq!(exact("0.1.0-beta.2.1", Some("1a2b3c4d5e6f")), "Beta 2.1 (0.1.0-beta.2.1, 1a2b3c4)");
        for bad in ["", "unknown", "1a2b", "nothexx1"] {
            assert_eq!(exact("1.0.0", Some(bad)), "1.0.0", "{bad}");
        }
        assert!(version().contains(env!("CARGO_PKG_VERSION")) && !LICENCE.is_empty());
    }
}
