//! The "Where you left off" card and the Notes tab (free text and a to-do checklist).
//!
//! Everything is kept in the project's `notes.json` (`upfit_project::notes`), written on every save
//! and on a clean exit. Notes are outside the undo stack: Ctrl+Z works inside a text field while
//! the cursor is in it and never touches the car, and undoing the car never touches a note.

use std::path::PathBuf;

use eframe::egui::{self, RichText, Vec2};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use upfit_project::notes::{self as store, Item, Link, Notes, PartRef, Session};

use crate::app::{State, Tab};
use crate::theme::{ORANGE, STRONG, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::ui_script::probe;

/// Workspace, views and cameras, as `Session::view` holds them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    workspace: String,
    preset: String,
    views: crate::layout::ViewsLayout,
    /// per pane: target x y z, yaw, pitch, distance
    cams: Vec<[f32; 6]>,
}

/// "Take me back" on its way: the workspace first, then the views, then the cameras (a pane that
/// got a new size re-fits what it showed, so they come last).
struct Return {
    place: Option<Place>,
    part: Option<PartRef>,
    step: u8,
}

pub struct NotesUi {
    pub data: Notes,
    /// as last read or written
    saved: Notes,
    /// why `notes.json` is not written (damaged, or from a newer build)
    locked: Option<String>,
    /// the session before this one, and its changes
    last: Option<Session>,
    changes: Vec<String>,
    /// when the project was last saved, for projects without a session
    modified: String,
    pub card: bool,
    show_all: bool,
    /// setting: show the card when a project opens
    pub card_on: bool,
    /// text of the add field
    add: String,
    going: Option<Return>,
}

impl Default for NotesUi {
    fn default() -> Self {
        NotesUi { data: Notes::default(), saved: Notes::default(), locked: None, last: None, changes: vec![], modified: String::new(), card: false, show_all: false, card_on: true, add: String::new(), going: None }
    }
}

// ------------------------------------------------------------------------------ open, save, exit

/// The project folder the notes belong to (a bare model has none until it is saved as a project).
fn root(st: &State) -> Option<PathBuf> {
    st.project_dir.clone()
}

fn live(st: &State) -> Option<&upfit_project::Project> {
    st.project.as_ref().filter(|p| st.project_dir.as_deref() == Some(p.root()))
}

/// Notes typed since the last save.
pub fn dirty(st: &State) -> bool {
    let n = &st.notes;
    n.data.text != n.saved.text || n.data.items != n.saved.items
}

/// A file was loaded: read its notes and, for a project, show the card.
pub fn on_loaded(st: &mut State) {
    let keep = st.notes.card_on;
    let mut n = NotesUi { card_on: keep, ..Default::default() };
    if let Some(dir) = root(st) {
        match store::load(&dir) {
            Ok(x) => n.data = x,
            Err(e) => n.locked = Some(e),
        }
        let undo = live(st).map(|p| p.history().0).unwrap_or_default();
        n.changes = match &n.data.session {
            Some(s) => s.with_later(&undo),
            // a project from older versions: what its undo history still has
            None => undo,
        };
        n.modified = live(st).map(|p| p.manifest().modified.clone()).unwrap_or_default();
        n.last = n.data.session.clone();
        n.saved = n.data.clone();
        let something = n.last.is_some() || !n.changes.is_empty() || !n.data.text.trim().is_empty() || !n.data.items.is_empty();
        let scripted = st.args.window_shot.is_some() || st.args.screenshot.is_some() || !st.args.ui_script.is_empty() || st.args.bench.is_some();
        let on = match st.args.left_off_card.as_deref() {
            Some(v) => v == "on" && keep,
            None => keep && !scripted,
        };
        n.card = on && something;
    }
    st.notes = n;
}

fn place(st: &mut State) -> Place {
    let views = crate::views::to_layout(st);
    let cams = st.views.panes.iter().map(|p| [p.cam.target.x, p.cam.target.y, p.cam.target.z, p.cam.yaw, p.cam.pitch, p.cam.dist]).collect();
    Place { workspace: st.ws.name.clone(), preset: st.ws.preset.clone(), views, cams }
}

/// Write notes and session into the open project. `Err` = what to tell the user.
fn write(st: &mut State) -> Result<(), String> {
    let Some(dir) = root(st) else { return Ok(()) };
    if let Some(why) = &st.notes.locked {
        return if dirty(st) { Err(format!("notes not saved: {why}")) } else { Ok(()) };
    }
    let here = place(st);
    let looked = st.history.undo_labels().is_empty() && st.selected.is_none() && !dirty(st);
    // undone steps are not in the app's own history, so they are not "changes" either
    let changes = st.history.undo_labels();
    let depth = live(st).map(|p| p.undo_depth()).unwrap_or(usize::MAX);
    let selected = st.selected.and_then(|n| {
        let p = live(st)?;
        Some(PartRef { id: p.node_id(n)?.0, name: p.scene().nodes.get(n)?.name.clone() })
    });
    // later steps the journal had beyond the last session (a crash) stay part of it
    let before = st.notes.changes.clone();
    let mut s = st.notes.data.session.take().unwrap_or_default();
    if changes.is_empty() && s.changes.len() < before.len() {
        s.changes = before;
        if s.worked_at.is_empty() {
            s.worked_at = st.notes.modified.clone();
        }
    }
    s.record(changes, depth, store::machine_name(), upfit_project::time::now_rfc3339());
    // a project that was only opened and closed again keeps the place it was left at
    if !looked || s.view.is_null() {
        s.selected = selected;
        s.view = serde_json::to_value(here).unwrap_or_default();
    }
    st.notes.data.session = Some(s);
    // links carry the part's present name
    let names: Vec<Option<String>> = st.notes.data.items.iter().map(|i| i.link.as_ref().and_then(|l| part_of(st, l)).and_then(|n| Some(doc(st)?.nodes.get(n)?.name.clone()))).collect();
    for (i, n) in st.notes.data.items.iter_mut().zip(names) {
        if let (Some(Link::Part { name, .. }), Some(n)) = (&mut i.link, n) {
            *name = n;
        }
    }
    store::save(&dir, &st.notes.data)?;
    st.notes.saved = st.notes.data.clone();
    Ok(())
}

/// Before a save: the scene index of every linked part. Saving under a new name numbers the parts
/// anew, so the links are tied again afterwards.
pub fn before_save(st: &State) -> Vec<Option<usize>> {
    st.notes.data.items.iter().map(|i| i.link.as_ref().and_then(|l| part_of(st, l))).collect()
}

pub fn after_save(st: &mut State, links: Vec<Option<usize>>) {
    let ids: Vec<Option<u64>> = links.iter().map(|l| l.map(|n| live(st).and_then(|p| p.node_id(n)).map_or(0, |i| i.0))).collect();
    for (i, id) in st.notes.data.items.iter_mut().zip(ids) {
        if let (Some(Link::Part { id: old, .. }), Some(id)) = (&mut i.link, id) {
            *old = id;
        }
    }
    if let Err(e) = write(st) {
        st.status = format!("{} · {e}", st.status);
    }
}

/// The program ends or another file takes this one's place.
pub fn leave(st: &mut State) {
    if live(st).is_some() {
        if let Err(e) = write(st) {
            log::warn!("{e}");
        }
    }
}

// ------------------------------------------------------------------------------ links

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// The part a link means now: by its id, else the only part with its name (undoing a delete makes
/// the part again under a new id).
fn part_of(st: &State, l: &Link) -> Option<usize> {
    let Link::Part { id, name } = l else { return None };
    let d = doc(st)?;
    resolve(d, live(st).and_then(|p| p.node_index(upfit_project::NodeId(*id))), name)
}

fn resolve(d: &upfit_scene::Scene, by_id: Option<usize>, name: &str) -> Option<usize> {
    by_id.filter(|&n| n < d.nodes.len()).or_else(|| {
        let mut same = (0..d.nodes.len()).filter(|&n| d.nodes[n].name == name);
        same.next().filter(|_| same.next().is_none())
    })
}

/// (text of the link, what is wrong with it)
fn link_text(st: &mut State, l: &Link) -> (String, Option<&'static str>) {
    match l {
        Link::Part { name, .. } => match part_of(st, l) {
            Some(n) => (doc(st).unwrap().nodes[n].name.clone(), None),
            None => (name.clone(), Some("part no longer exists")),
        },
        Link::Finding { check, subject, message } => {
            let there = crate::checks_ui::find(st, check, subject).is_some();
            (message.clone(), (!there).then_some("no longer reported"))
        }
    }
}

fn follow(st: &mut State, l: &Link) {
    match l {
        Link::Part { name, .. } => match part_of(st, l) {
            Some(n) => {
                st.selection.nodes = vec![n];
                st.select(Some(n), true);
                st.selection_changed();
                st.frame_sel_pending = true;
                st.status = format!("Selected {}", doc(st).unwrap().nodes[n].name);
            }
            None => st.status = format!("{name}: this part no longer exists"),
        },
        Link::Finding { check, subject, .. } => {
            let f = crate::checks_ui::find(st, check, subject);
            match &f {
                Some(f) => crate::checks_ui::goto(st, f),
                None => st.status = "This finding is no longer reported".into(),
            }
            st.props_tab_request = Some(Tab::Preflight);
        }
    }
}

// ------------------------------------------------------------------------------ take me back

fn go_back(st: &mut State) {
    let Some(s) = st.notes.last.clone() else { return };
    let place: Option<Place> = serde_json::from_value(s.view.clone()).ok();
    if let Some(p) = &place {
        if p.workspace != st.ws.name {
            use crate::workspace::Todo;
            let own = st.ws.saved.iter().find(|w| w.0 == p.workspace).map(|w| Todo::Import(w.1.clone()));
            let built = || crate::layout::BUILTIN.iter().find(|b| b.1 == p.workspace).and_then(|b| crate::layout::builtin(b.0)).map(|f| Todo::Apply(Box::new(f)));
            st.ws.todo.extend(own.or_else(built));
        }
    }
    st.notes.going = Some(Return { place, part: s.selected, step: 0 });
}

/// Every frame.
pub fn tick(st: &mut State, ctx: &egui::Context) {
    let Some(mut g) = st.notes.going.take() else { return };
    if !st.ws.todo.is_empty() {
        st.notes.going = Some(g);
        ctx.request_repaint();
        return;
    }
    g.step += 1;
    if let (1, Some(p)) = (g.step, &g.place) {
        crate::views::from_layout(st, &p.views);
    }
    if g.step < 6 {
        st.notes.going = Some(g);
        ctx.request_repaint();
        return;
    }
    let link = g.part.as_ref().map(|p| Link::Part { id: p.id, name: p.name.clone() });
    let node = link.as_ref().and_then(|l| part_of(st, l));
    if let Some(n) = node {
        st.selection.mode = crate::selection::SelectMode::Object;
        st.selection.nodes = vec![n];
        st.select(Some(n), true);
        st.selection_changed();
    }
    if let Some(p) = &g.place {
        crate::views::store(st);
        for (pane, c) in st.views.panes.iter_mut().zip(&p.cams) {
            if c.iter().all(|x| x.is_finite()) && c[5] > 0.0 {
                pane.cam.target = Vec3::new(c[0], c[1], c[2]);
                (pane.cam.yaw, pane.cam.pitch, pane.cam.dist) = (c[3], c[4], c[5]);
            }
            pane.needs_frame = false;
            pane.keep = None;
            pane.auto = None;
            pane.dirty = true;
        }
        st.views.frame_all_views = false;
        st.frame_all_pending = false;
        st.cam = st.views.panes[st.views.loaded].cam;
    }
    st.viewport_dirty = true;
    st.status = match (&g.part, node) {
        (Some(p), None) => format!("Back where you left off; {} no longer exists", p.name),
        _ => "Back where you left off".into(),
    };
}

// ------------------------------------------------------------------------------ the card

fn head(ui: &mut egui::Ui, t: &str) {
    ui.add_space(5.0);
    ui.label(RichText::new(t).size(crate::theme::pt(10.0)).color(TEXT_FAINT()));
}

/// In the dark themes a window and a button have the same colour: the outline tells them apart.
fn small(ui: &mut egui::Ui, t: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(t).size(crate::theme::pt(11.5))).stroke(egui::Stroke::new(1.0, crate::theme::BORDER())))
}

fn line(ui: &mut egui::Ui, t: impl Into<String>) {
    ui.add(egui::Label::new(RichText::new(t).size(crate::theme::pt(12.0)).color(TEXT())).wrap());
}

/// When and on which machine, in words.
fn when(n: &NotesUi) -> String {
    worked(n.last.as_ref()).unwrap_or_else(|| format!("Last saved {}", store::ago(&n.modified, &upfit_project::time::now_rfc3339()).unwrap_or_else(|| "at an unknown time".into())))
}

fn worked(last: Option<&Session>) -> Option<String> {
    let now = upfit_project::time::now_rfc3339();
    match last {
        Some(s) if !s.worked_at.is_empty() => {
            let ago = store::ago(&s.worked_at, &now).unwrap_or_else(|| s.worked_at.clone());
            Some(if s.machine.is_empty() { format!("Last worked on {ago}") } else { format!("Last worked on {ago} on {}", s.machine) })
        }
        _ => None,
    }
}

/// The card in short, for the start screen, from a project that is not open.
pub struct Glance {
    pub when: String,
    pub at: Option<String>,
    pub changes: Vec<String>,
    pub to_do: usize,
}

/// None = the project has no session (or its notes cannot be read).
pub fn glance(dir: &std::path::Path) -> Option<Glance> {
    let n = store::load(dir).ok()?;
    let s = n.session.as_ref()?;
    Some(Glance { when: worked(Some(s))?, at: was_at(s), changes: store::summarise(&s.changes), to_do: n.items.iter().filter(|i| !i.done).count() })
}

fn was_at(s: &Session) -> Option<String> {
    let p: Option<Place> = serde_json::from_value(s.view.clone()).ok();
    let view = p.map(|p| {
        let k = p.views.views.get(p.views.active).and_then(|k| crate::views::ViewKind::parse(k)).map(|k| k.label()).unwrap_or("3D");
        format!("{} workspace, {k} view", p.workspace)
    });
    let part = s.selected.as_ref().map(|p| format!("{} selected", p.name));
    let t: Vec<String> = part.into_iter().chain(view).collect();
    (!t.is_empty()).then(|| t.join(" · "))
}

pub fn card(st: &mut State, ctx: &egui::Context) {
    if !st.notes.card || st.scene.is_none() {
        return;
    }
    const W: f32 = 372.0;
    let area = st.viewport_rect;
    let screen = ctx.content_rect();
    let at = if area.is_positive() { egui::pos2((area.right() - W - 34.0).max(area.left() + 8.0), area.top() + 44.0) } else { screen.center() };
    let mut open = true;
    let mut act: Option<fn(&mut State)> = None;
    let mut back = false;
    let changes = store::summarise(&st.notes.changes);
    let c = crate::checks_ui::counts_now(st);
    let title = st.scene.as_ref().map(|s| s.file_name.trim_end_matches(".upfit").to_string()).unwrap_or_default();
    let w = egui::Window::new(RichText::new("Where you left off").size(crate::theme::pt(14.0)).strong().color(STRONG()))
        .id(egui::Id::unique("left_off_card"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(at)
        .fixed_size(Vec2::new(W, 0.0))
        .constrain(true);
    let r = w.show(ctx, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(RichText::new(title).size(crate::theme::pt(12.5)).strong());
        let r = ui.label(RichText::new(when(&st.notes)).size(crate::theme::pt(12.0)).color(TEXT_DIM()));
        if let Some(s) = st.notes.last.as_ref().filter(|s| s.worked_at.len() >= 16) {
            r.on_hover_text(format!("{} {} UTC", &s.worked_at[..10], &s.worked_at[11..16]));
        }
        let tall = (screen.bottom() - at.y - 150.0).clamp(160.0, 560.0);
        egui::ScrollArea::vertical().max_height(tall).min_scrolled_height(tall).show(ui, |ui| {
            head(ui, if st.notes.last.is_some() { "LAST CHANGES" } else { "CHANGES IN THE UNDO HISTORY" });
            if changes.is_empty() {
                line(ui, "none");
            }
            let all = st.notes.show_all;
            for l in changes.iter().take(if all { usize::MAX } else { 8 }) {
                line(ui, l.as_str());
            }
            if changes.len() > 8 {
                let r = small(ui, &if all { "Show fewer".to_string() } else { format!("Show all {}", changes.len()) });
                probe("left_all", r.rect);
                if r.clicked() {
                    st.notes.show_all = !all;
                }
            }
            if let Some(t) = st.notes.last.as_ref().and_then(was_at) {
                head(ui, "You were here");
                line(ui, t);
                let r = ui.add(egui::Button::new(RichText::new("Take me back").color(crate::theme::MAIN_TEXT())).fill(crate::theme::ACCENT()));
                probe("left_back", r.rect);
                if r.on_hover_text("Selects that part again and brings back the workspace, the views and the camera").clicked() {
                    back = true;
                }
            }
            head(ui, "Preflight checks");
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} error(s), {} warning(s), {} note(s)", c[0], c[1], c[2])).size(crate::theme::pt(12.0)).color(if c[0] + c[1] > 0 { ORANGE() } else { TEXT() }));
                let r = small(ui, "Open Preflight");
                probe("left_preflight", r.rect);
                if r.clicked() {
                    act = Some(|st| st.props_tab_request = Some(Tab::Preflight));
                }
            });
            head(ui, "Notes");
            let text = st.notes.data.text.trim().to_string();
            if !text.is_empty() {
                let mut t: String = text.lines().take(5).collect::<Vec<_>>().join("\n").chars().take(400).collect();
                if t.len() < text.len() {
                    t.push('…');
                }
                line(ui, t);
            }
            let left: Vec<usize> = (0..st.notes.data.items.len()).filter(|&i| !st.notes.data.items[i].done).collect();
            for &i in left.iter().take(8) {
                let it = &mut st.notes.data.items[i];
                let r = ui.checkbox(&mut it.done, RichText::new(&it.text).size(crate::theme::pt(12.0)));
                probe(&format!("left_item_{i}"), r.rect);
            }
            if left.len() > 8 {
                line(ui, format!("and {} more to do", left.len() - 8));
            }
            if text.is_empty() && left.is_empty() {
                line(ui, "none");
            }
            let r = small(ui, "Open Notes");
            probe("left_notes", r.rect);
            if r.clicked() {
                act = Some(|st| st.props_tab_request = Some(Tab::Notes));
            }
        });
        ui.separator();
        setting(st, ui, "left_setting");
    });
    if let Some(r) = r {
        let b = r.response.rect;
        probe("left_card", b);
        // the window's own close button
        probe("left_close", egui::Rect::from_center_size(egui::pos2(b.right() - 17.0, b.top() + 17.0), Vec2::splat(10.0)));
    }
    st.notes.card &= open;
    // the card stays open: the changes and notes on it are what he reads next
    if back {
        go_back(st);
    }
    if let Some(f) = act {
        // it would cover what the button opens; the Notes tab and the command search bring it back
        st.notes.card = false;
        f(st);
    }
}

fn setting(st: &mut State, ui: &mut egui::Ui, name: &str) {
    let r = ui.checkbox(&mut st.notes.card_on, RichText::new("Show \"Where you left off\" when a project opens").size(crate::theme::pt(11.5)));
    probe(name, r.rect);
    if r.changed() {
        crate::selected_mode::save(st);
    }
}

/// Open the card on request (command search, Notes tab).
pub fn show_card(st: &mut State) {
    if root(st).is_none() {
        st.status = "Where you left off: open a project first (.upfit folder)".into();
        return;
    }
    st.notes.card = true;
}

// ------------------------------------------------------------------------------ the tab

enum Do {
    Up(usize),
    Down(usize),
    Delete(usize),
    Follow(Link),
    Link(usize, Option<Link>),
}

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    if doc(st).is_none() {
        ui.label(RichText::new("Open a model or a project to write notes for it.").color(TEXT_DIM()));
        return;
    }
    if let Some(why) = &st.notes.locked {
        let r = ui.add(egui::Label::new(RichText::new(format!("The notes of this project cannot be shown: {why}. The file is left as it is.")).color(ORANGE())).wrap());
        probe("notes_locked", r.rect);
        return;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        if root(st).is_none() {
            ui.add(egui::Label::new(RichText::new("This model is not a project yet. Save it as a project (File menu) to keep its notes.").size(crate::theme::pt(11.5)).color(ORANGE())).wrap());
        }
        // side by side where there is room (the area under the views is wide and low)
        let mut todo = None;
        if ui.available_width() > 760.0 {
            ui.columns(2, |c| {
                list_ui(st, &mut c[0], &mut todo);
                text_ui(st, &mut c[1]);
            });
        } else {
            list_ui(st, ui, &mut todo);
            ui.add_space(6.0);
            text_ui(st, ui);
        }
        match todo {
            Some(Do::Up(i)) => st.notes.data.items.swap(i, i - 1),
            Some(Do::Down(i)) => st.notes.data.items.swap(i, i + 1),
            Some(Do::Delete(i)) => {
                let x = st.notes.data.items.remove(i);
                st.status = format!("Removed from the checklist: {}", x.text);
            }
            Some(Do::Follow(l)) => follow(st, &l),
            Some(Do::Link(i, l)) => st.notes.data.items[i].link = l,
            None => {}
        }
    });
}

fn list_ui(st: &mut State, ui: &mut egui::Ui, todo: &mut Option<Do>) {
        let open = st.notes.data.items.iter().filter(|i| !i.done).count();
        crate::theme::sub(ui, &format!("To do ({open} open of {})", st.notes.data.items.len()));
        let n = st.notes.data.items.len();
        for i in 0..n {
            row(st, ui, i, n, todo);
        }
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut st.notes.add).id(egui::Id::unique("notes_add_field")).hint_text("New item").desired_width((ui.available_width() - 60.0).clamp(80.0, 520.0)));
            probe("notes_add_text", r.rect);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let b = ui.button("Add");
            probe("notes_add", b.rect);
            if (enter || b.clicked()) && !st.notes.add.trim().is_empty() {
                let text = std::mem::take(&mut st.notes.add).trim().to_string();
                st.notes.data.items.push(Item { text, ..Default::default() });
                if enter {
                    r.request_focus();
                }
            }
        });
}

fn text_ui(st: &mut State, ui: &mut egui::Ui) {
        crate::theme::sub(ui, "Notes");
        let r = ui.add(egui::TextEdit::multiline(&mut st.notes.data.text).id(egui::Id::unique("notes_text")).desired_rows(6).desired_width(f32::INFINITY).hint_text("Anything you want to remember about this car"));
        probe("notes_text", r.rect);
        ui.add(egui::Label::new(RichText::new(crate::keys::words("Saved with the project, and when you close Upfit. Ctrl+Z here undoes typing only, never the car.")).size(crate::theme::pt(10.5)).color(TEXT_FAINT())).wrap());
        ui.horizontal_wrapped(|ui| {
            setting(st, ui, "notes_setting");
            let r = ui.add_enabled(root(st).is_some(), egui::Button::new(RichText::new("Show it now").size(crate::theme::pt(11.5))));
            probe("notes_show_card", r.rect);
            if r.on_disabled_hover_text("Not available: this model is not a project yet").clicked() {
                show_card(st);
            }
        });
}

fn row(st: &mut State, ui: &mut egui::Ui, i: usize, n: usize, todo: &mut Option<Do>) {
    let link = st.notes.data.items[i].link.clone();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let it = &mut st.notes.data.items[i];
        let r = ui.checkbox(&mut it.done, "");
        probe(&format!("notes_tick_{i}"), r.rect);
        let col = if it.done { TEXT_FAINT() } else { TEXT() };
        let r = ui.add(egui::TextEdit::singleline(&mut it.text).id(egui::Id::unique(("notes_item", i))).text_color(col).desired_width((ui.available_width() - 178.0).clamp(80.0, 440.0)));
        probe(&format!("notes_item_{i}"), r.rect);
        let r = ui.add_enabled(i > 0, egui::Button::new(RichText::new("Up").size(crate::theme::pt(11.0))));
        probe(&format!("notes_up_{i}"), r.rect);
        if r.clicked() {
            *todo = Some(Do::Up(i));
        }
        let r = ui.add_enabled(i + 1 < n, egui::Button::new(RichText::new("Down").size(crate::theme::pt(11.0))));
        probe(&format!("notes_down_{i}"), r.rect);
        if r.clicked() {
            *todo = Some(Do::Down(i));
        }
        let m = ui.menu_button(RichText::new("Link").size(crate::theme::pt(11.0)), |ui| link_menu(st, ui, i, todo));
        probe(&format!("notes_link_{i}"), m.response.rect);
        let r = ui.button(RichText::new("✕").size(crate::theme::pt(11.0)));
        probe(&format!("notes_del_{i}"), r.rect);
        if r.on_hover_text("Remove this item").clicked() {
            *todo = Some(Do::Delete(i));
        }
    });
    if let Some(l) = link {
        let (t, wrong) = link_text(st, &l);
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            let short: String = if t.chars().count() > 60 { t.chars().take(58).chain(['…']).collect() } else { t.clone() };
            let r = ui.add(egui::Label::new(RichText::new(&short).size(crate::theme::pt(11.5)).color(if wrong.is_some() { TEXT_FAINT() } else { crate::theme::MONO_ACCENT() }).underline()).sense(egui::Sense::click()));
            probe(&format!("notes_go_{i}"), r.rect);
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                *todo = Some(Do::Follow(l));
            }
            if let Some(w) = wrong {
                let r = ui.label(RichText::new(w).size(crate::theme::pt(11.0)).color(ORANGE()));
                probe(&format!("notes_gone_{i}"), r.rect);
            }
        });
    }
}

fn link_menu(st: &mut State, ui: &mut egui::Ui, i: usize, todo: &mut Option<Do>) {
    ui.set_min_width(260.0);
    let part = st.selected.and_then(|n| {
        let p = live(st)?;
        Some(Link::Part { id: p.node_id(n)?.0, name: p.scene().nodes.get(n)?.name.clone() })
    });
    let t = match &part {
        Some(Link::Part { name, .. }) => format!("Selected part: {name}"),
        _ => "Selected part".into(),
    };
    let r = ui.add_enabled(part.is_some(), egui::Button::new(t));
    probe("notes_link_part", r.rect);
    let why = if live(st).is_none() { "Not available: save the model as a project first" } else { "Not available: select a part first" };
    if r.on_disabled_hover_text(why).clicked() {
        *todo = Some(Do::Link(i, part));
        ui.close();
    }
    if st.notes.data.items[i].link.is_some() {
        let r = ui.button("Remove the link");
        probe("notes_link_none", r.rect);
        if r.clicked() {
            *todo = Some(Do::Link(i, None));
            ui.close();
        }
    }
    ui.separator();
    crate::theme::menu_head(ui, "Preflight findings");
    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
        let found = crate::checks_ui::links(st);
        if found.is_empty() {
            ui.label(RichText::new("none").size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        }
        for (k, (check, subject, message)) in found.into_iter().enumerate() {
            let short: String = message.chars().take(70).collect();
            let r = ui.button(RichText::new(short).size(crate::theme::pt(11.5)));
            if ui.is_rect_visible(r.rect) {
                probe(&format!("notes_link_finding_{k}"), r.rect);
            }
            if r.on_hover_text(&message).clicked() {
                *todo = Some(Do::Link(i, Some(Link::Finding { check, subject, message })));
                ui.close();
            }
        }
    });
}

/// `notesdump`: card, tab contents, links, the last session.
pub fn dump(st: &mut State) -> String {
    let items: Vec<Item> = st.notes.data.items.clone();
    let list: Vec<String> = items
        .iter()
        .map(|i| {
            let l = i.link.as_ref().map(|l| link_text(st, l)).map_or(String::new(), |(t, w)| format!(" -> {t}{}", w.map_or(String::new(), |w| format!(" ({w})"))));
            format!("[{}] {}{l}", if i.done { "x" } else { " " }, i.text)
        })
        .collect();
    let n = &st.notes;
    format!(
        "notesdump: card {} setting {} dirty {} locked {:?} | text {:?} | items {}: {} | when {:?} | place {:?} | changes {}",
        n.card, n.card_on, dirty(st), n.locked, n.data.text, items.len(), list.join("; "),
        when(n), n.last.as_ref().and_then(was_at), store::summarise(&n.changes).join("; ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use upfit_scene::{Node, NodeKind};

    #[test]
    fn a_link_to_a_deleted_part_finds_nothing_and_does_not_crash() {
        let mut d = upfit_scene::Scene::default();
        d.add_node(Node::new("bonnet", NodeKind::Dummy), None);
        d.add_node(Node::new("glass", NodeKind::Dummy), None);
        assert_eq!(resolve(&d, Some(1), "bonnet"), Some(1), "the id counts, not the old name");
        assert_eq!(resolve(&d, None, "bonnet"), Some(0), "made again by an undo");
        assert_eq!(resolve(&d, None, "boot"), None);
        assert_eq!(resolve(&d, Some(99), "boot"), None);
        d.add_node(Node::new("glass", NodeKind::Dummy), None);
        assert_eq!(resolve(&d, None, "glass"), None, "two of that name: no guess");
    }

    #[test]
    fn the_place_survives_the_file() {
        let p = Place { workspace: "ZModeler".into(), preset: "zmodeler".into(), views: Default::default(), cams: vec![[0.1, -2.5, 3.0, 0.6, 0.3, 6.5]; 8] };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(serde_json::from_value::<Place>(v.clone()).unwrap(), p);
        let s = Session { view: v, selected: Some(PartRef { id: 4, name: "bonnet".into() }), ..Default::default() };
        assert_eq!(was_at(&s).unwrap(), "bonnet selected · ZModeler workspace, Perspective view");
        assert_eq!(was_at(&Session { view: serde_json::json!({"cams": "?"}), ..Default::default() }), None);
    }
}
