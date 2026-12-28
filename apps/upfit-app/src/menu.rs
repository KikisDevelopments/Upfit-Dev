//! Menu entries with the icon of their command, 16 px, left of the name. An entry whose
//! command has no icon (or that is no command) keeps the place empty, so all names of a menu start at
//! the same x; in a menu with check marks or radio dots the plain entries also skip that column.

use eframe::egui::{self, Atom, Atoms, Button, IntoAtoms, Response, Ui, Vec2};

const PT: f32 = 16.0;

fn checks_id(ui: &Ui) -> egui::Id {
    ui.scope_id().with("menu_checks")
}

fn icon<'a>(id: &str) -> Atom<'a> {
    let id = id.to_string();
    Atom::paint(Vec2::splat(PT), move |ui, a| {
        if crate::icons::paint(ui.painter(), &id, a.rect.center(), PT, a.fallback_text_color) {
            crate::ui_script::probe(&format!("micon_{}", id.replace('.', "_")), a.rect);
        }
    })
}

/// Name with its icon in front, for an entry without a check mark.
pub fn lead<'a>(ui: &Ui, id: &str, name: impl IntoAtoms<'a>) -> Atoms<'a> {
    let mut a = name.into_atoms();
    a.push_left(icon(id));
    if ui.data(|d| d.get_temp::<bool>(checks_id(ui))).unwrap_or(false) {
        let w = ui.spacing().icon_width - ui.spacing().button_padding.x;
        a.push_left(Atom::paint(Vec2::new(w.max(0.0), 1.0), |_, _| {}));
    }
    a
}

fn checked<'a>(ui: &Ui, id: &str, name: impl IntoAtoms<'a>) -> Atoms<'a> {
    ui.data_mut(|d| d.insert_temp(checks_id(ui), true));
    let mut a = name.into_atoms();
    a.push_left(icon(id));
    a
}

pub fn add<'a>(ui: &mut Ui, on: bool, id: &str, name: impl IntoAtoms<'a>, more: impl FnOnce(Button<'a>) -> Button<'a>) -> Response {
    let b = more(Button::new(lead(ui, id, name)));
    ui.add_enabled(on, b)
}

pub fn btn<'a>(ui: &mut Ui, id: &str, name: impl IntoAtoms<'a>) -> Response {
    add(ui, true, id, name, |b| b)
}

/// Entry that is lit while its command is on.
pub fn sel<'a>(ui: &mut Ui, id: &str, lit: bool, name: impl IntoAtoms<'a>) -> Response {
    add(ui, true, id, name, |b| b.selected(lit).frame_when_inactive(lit).frame(true))
}

pub fn check<'a>(ui: &mut Ui, id: &str, v: &mut bool, name: impl IntoAtoms<'a>) -> Response {
    let a = checked(ui, id, name);
    ui.checkbox(v, a)
}

pub fn radio<'a>(ui: &mut Ui, id: &str, on: bool, name: impl IntoAtoms<'a>) -> Response {
    let a = checked(ui, id, name);
    ui.radio(on, a)
}

/// The entries of a menu that can be higher than a small window: it scrolls then, as the list of tabs does.
pub fn scrolled<R>(ui: &mut Ui, id: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
    // the menu bar above and the frame of the menu below
    let room = (ui.ctx().content_rect().height() - 50.0).max(100.0);
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(room)
        .show(ui, |ui| {
            let r = f(ui);
            crate::ui_script::scroll_pending(ui);
            r
        })
        .inner
}

/// A sub-menu that stays open while its entries are clicked (check marks to set in one go).
pub fn sub_open<'a, R>(ui: &mut Ui, id: &str, name: impl IntoAtoms<'a>, f: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
    use egui::containers::menu::{MenuConfig, SubMenuButton};
    let a = lead(ui, id, name);
    let c = MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let (r, i) = SubMenuButton::new(a).config(c).ui(ui, f);
    egui::InnerResponse::new(i.map(|i| i.inner), r)
}

pub fn sub<'a, R>(ui: &mut Ui, id: &str, name: impl IntoAtoms<'a>, f: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
    let a = lead(ui, id, name);
    ui.menu_button(a, f)
}
