//! What needs the open model to be a saved project: merging a file, importing into the open model
//! and inserting from the Asset Library. All three write into the project's folder at once, so
//! there has to be one and it has to be up to date. They ask and say the same here: one button
//! saves the model as a project and goes on with what was asked for; Cancel changes nothing.

use std::path::Path;

use eframe::egui::{self, Align2, RichText};
use upfit_library::AssetId;

use crate::app::State;
use crate::theme::{ACCENT, TEXT, TEXT_DIM};

/// What goes on after the save.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    /// The import window with its choices (merge, import into the open model).
    Merge,
    /// A library part, on the attach point that was chosen or that it was dropped on.
    Insert { id: AssetId, name: String, bone: Option<String>, allow_over: bool },
}

impl Pending {
    fn verb(&self) -> &'static str {
        match self {
            Pending::Merge => "merge",
            Pending::Insert { .. } => "insert",
        }
    }
}

/// The open model is a saved project that holds every change.
pub fn ready(st: &State) -> bool {
    st.project.is_some() && !st.project_diverged
}

/// Text of the button that does it all.
pub fn button(st: &State, p: &Pending) -> String {
    format!("{} and {}", if st.project.is_some() { "Save the project" } else { "Save as a project" }, p.verb())
}

/// Why it is needed, for the line above the button.
pub fn why(st: &State, p: &Pending) -> String {
    let doing = match p {
        Pending::Merge => "merging",
        Pending::Insert { .. } => "inserting a part",
    };
    if st.project.is_some() {
        format!("The project on disk is behind the open model, and {doing} needs it up to date. The button below saves it and then goes on.")
    } else {
        format!("The open model is not saved as an Upfit project yet, and {doing} needs one. The button below asks where to save it and then goes on. Your original file is not changed.")
    }
}

/// Save the open model as a project; a model without one asks for the folder. False = not saved,
/// and the status line says why.
pub fn save(st: &mut State) -> bool {
    let is_project = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("upfit"));
    let to = if st.project.is_some() {
        None
    } else {
        let stem = st.scene.as_ref().and_then(|s| s.path.file_stem()).map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "vehicle".into());
        // scripted runs name the folder (`--save-as-path`), the Windows dialog cannot be driven
        let Some(p) = st.args.save_as_path.clone().or_else(|| rfd::FileDialog::new().set_title("Save the open model as an Upfit project (folder)").set_file_name(format!("{stem}.upfit")).save_file()) else {
            st.status = "Not saved, so nothing was changed.".into();
            return false;
        };
        let p = if is_project(&p) { p } else { p.with_extension("upfit") };
        if p.join("scene.json").exists() {
            st.status = format!("There is a project in {} already, so nothing was saved. Try again with another name.", p.display());
            return false;
        }
        Some(p)
    };
    st.save_project(to.clone());
    ready(st) && st.project.as_ref().is_some_and(|p| to.is_none_or(|t| p.root() == t))
}

/// Save, then go on with `p`. False = not saved, nothing done.
pub fn save_and_go(st: &mut State, p: Pending) -> bool {
    if !ready(st) && !save(st) {
        return false;
    }
    match p {
        Pending::Merge => crate::import_ui::go_on(st),
        Pending::Insert { id, bone, allow_over, .. } => crate::library_panel::insert_now(st, &id, bone, allow_over),
    }
    true
}

/// The question, for what has no window of its own to put the button in.
pub fn window(st: &mut State, ctx: &egui::Context) {
    let Some(p) = st.import.ask_save.clone() else { return };
    let title = match &p {
        Pending::Merge => "Merge".to_string(),
        Pending::Insert { name, bone, .. } => format!("Insert {name}{}", bone.as_ref().filter(|b| !b.is_empty()).map(|b| format!(" on {b}")).unwrap_or_default()),
    };
    let (text, save_text) = (why(st, &p), button(st, &p));
    let (mut go, mut cancel) = (false, false);
    egui::Window::new(RichText::new(title).size(crate::theme::pt(14.0)).strong().color(crate::theme::STRONG()))
        .id(egui::Id::unique("needs_project"))
        .collapsible(false)
        .resizable(false)
        .fade_in(false)
        .fade_out(false)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_width(460.0);
            let r = ui.add(egui::Label::new(RichText::new(text).size(crate::theme::pt(12.5)).color(TEXT())).wrap());
            crate::ui_script::probe("needs_project", r.rect);
            if let Some(e) = &st.import.ask_error {
                ui.add(egui::Label::new(RichText::new(e).size(crate::theme::pt(11.5)).color(TEXT_DIM())).wrap());
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let r = ui.add(egui::Button::new(RichText::new(save_text).strong().color(crate::theme::MAIN_TEXT())).fill(ACCENT()));
                crate::ui_script::probe("needs_project_save", r.rect);
                go = r.clicked();
                let r = ui.button("Cancel");
                crate::ui_script::probe("needs_project_cancel", r.rect);
                cancel = r.clicked();
            });
        });
    if cancel {
        st.import.ask_save = None;
        st.import.ask_error = None;
        st.status = "Cancelled - nothing was changed".into();
    } else if go {
        if save_and_go(st, p) {
            st.import.ask_save = None;
            st.import.ask_error = None;
        } else {
            st.import.ask_error = Some(st.status.clone());
        }
    }
}
