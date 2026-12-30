//! "Also build a dlc.rpf" in the Export tab. The pack is made by `upfit_export::dlc` from the package that was just
//! built, on the same worker thread. Before an existing pack is replaced this asks.

use std::path::Path;

use eframe::egui::{self, Align2, RichText};
use upfit_export::dlc::{self, DlcReport, Existing, TRIED};

use crate::app::State;
use crate::theme::{ACCENT, ORANGE, STRONG, TEXT, TEXT_DIM};
use crate::ui_script::{probe, probe_in, shown};

#[derive(Default)]
pub struct DlcUi {
    /// The checkbox. Off after every start.
    pub on: bool,
    /// The question is on screen; what the build was asked for: (plain car, scripts answered).
    ask: Option<(bool, bool)>,
    /// The answer was yes, for the build that starts now.
    replace: bool,
    pub done: Option<Result<DlcReport, String>>,
}

/// Before a build: `None` = the question is on screen now, `Some(None)` = no pack is wanted.
pub fn before(st: &mut State, name: &str, out: &Path, plain_car: bool, answered: bool) -> Option<Option<Existing>> {
    st.export.dlc.done = None;
    if !st.export.dlc.on {
        return Some(None);
    }
    if std::mem::take(&mut st.export.dlc.replace) {
        return Some(Some(Existing::Replace));
    }
    if dlc::target(out, name).is_ok_and(|p| p.exists()) {
        st.export.dlc.ask = Some((plain_car, answered));
        return None;
    }
    Some(Some(Existing::Refuse))
}

pub fn checkbox(st: &mut State, ui: &mut egui::Ui) {
    let r = ui.checkbox(&mut st.export.dlc.on, "Also build a dlc.rpf");
    probe_in(ui, "export_dlc", r.rect);
    let t = format!("A new add-on pack for single player, made of the same files. {TRIED}");
    shown("export dlc text", &t);
    ui.add(egui::Label::new(RichText::new(t).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
}

fn lines(r: &DlcReport) -> Vec<String> {
    let mut v = vec![format!("dlc.rpf: {} files, {:.1} MB. {TRIED}", r.files, r.bytes as f64 / 1e6), format!("DLC  {}", r.path.display())];
    v.extend(r.notes.iter().map(|n| format!("note: {n}")));
    v
}

/// What became of the pack, below the report of the package.
pub fn report(st: &State, ui: &mut egui::Ui) {
    let label = |ui: &mut egui::Ui, t: &str, c| ui.add(egui::Label::new(RichText::new(t).size(crate::theme::pt(11.0)).color(c)).wrap());
    match &st.export.dlc.done {
        None => {}
        Some(Ok(r)) => {
            for (i, l) in lines(r).iter().enumerate() {
                shown(&format!("export dlc {i}"), l);
                let w = label(ui, l, if i == 0 { TEXT() } else { TEXT_DIM() });
                probe(&format!("export_dlc_line_{i}"), w.rect);
            }
        }
        Some(Err(e)) => {
            let t = format!("The dlc.rpf was not built: {e}");
            shown("export dlc error", &t);
            label(ui, &t, ORANGE());
        }
    }
}

/// One line for the log of the tab.
pub fn log_line(r: &Result<DlcReport, String>) -> String {
    match r {
        Ok(r) => format!("dlc.rpf: {} ({} files, {} bytes)", r.path.display(), r.files, r.bytes),
        Err(e) => format!("dlc.rpf not built: {e}"),
    }
}

pub fn window(st: &mut State, ctx: &egui::Context) {
    let Some((plain_car, answered)) = st.export.dlc.ask else { return };
    let mut act = 0;
    egui::Window::new(RichText::new("Replace the dlc.rpf?").size(crate::theme::pt(14.0)).strong().color(STRONG()))
        .id(egui::Id::unique("export_dlc_replace"))
        .collapsible(false)
        .resizable(false)
        .fade_in(false)
        .fade_out(false)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_width(480.0);
            let t = "There is a dlc.rpf in the output folder already. Upfit does not add to it: it builds a new pack and puts it in the place of the old one, which is then gone.";
            let r = ui.add(egui::Label::new(RichText::new(t).size(crate::theme::pt(12.5)).color(TEXT())).wrap());
            probe("export_dlc_ask", r.rect);
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new("Nothing has been written yet.").size(crate::theme::pt(11.5)).color(TEXT_DIM())).wrap());
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let b = ui.add(egui::Button::new(RichText::new("Replace it").strong().color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
                probe("export_dlc_replace", b.rect);
                if b.clicked() {
                    act = 1;
                }
                let b = ui.button("Build without a dlc.rpf");
                probe("export_dlc_without", b.rect);
                if b.clicked() {
                    act = 2;
                }
                let b = ui.button("Cancel");
                probe("export_dlc_cancel", b.rect);
                if b.clicked() || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                    act = 3;
                }
            });
        });
    if act == 0 {
        return;
    }
    st.export.dlc.ask = None;
    match act {
        1 => st.export.dlc.replace = true,
        2 => st.export.dlc.on = false,
        _ => {
            crate::export_panel::build_cancelled(st);
            return;
        }
    }
    crate::export_panel::build_again(st, plain_car, answered);
}
