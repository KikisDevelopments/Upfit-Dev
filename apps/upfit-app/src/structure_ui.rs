//! The "Structure" panel and the strip under the node list of the ZModeler preset.
//!
//! ZModeler keeps the levels of detail off its node list: a row of L0-L4 buttons on the right
//! says which level the views show. The row is always reachable: on the Structure panel, and over
//! the node list while another panel is in front.

use eframe::egui::{self, RichText, Vec2};

use crate::app::State;
use crate::scene::{LodFilter, LodTag};
use crate::theme::{self, STRONG, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::ui_script::probe;

const LEVELS: [LodFilter; 6] = [LodFilter::L(0), LodFilter::L(1), LodFilter::L(2), LodFilter::L(3), LodFilter::L(4), LodFilter::All];

/// L0 L1 L2 L3 L4 All COL.
pub fn lod_row(st: &mut State, ui: &mut egui::Ui) {
    let have: Vec<LodTag> = st.scene.as_ref().map(|s| s.lods.clone()).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
        for l in LEVELS {
            let empty = matches!(l, LodFilter::L(k) if !have.contains(&LodTag::L(k)));
            let on = st.lod == l;
            let col = if on { STRONG() } else if empty { TEXT_FAINT() } else { TEXT() };
            let r = ui.add(egui::Button::new(RichText::new(l.label()).size(crate::theme::pt(12.0)).strong().color(col)).fill(if on { crate::theme::ON() } else { theme::BTN() }).min_size(Vec2::new(28.0, 21.0)));
            probe(&format!("lodpick_{}", l.label()), r.rect);
            let tip = match l {
                LodFilter::All => "Shows every level at once.".to_string(),
                _ if empty => format!("{} is empty: this vehicle has no mesh on that level.", l.label()),
                _ => format!("Shows the {} meshes in every view.", l.label()),
            };
            if r.on_hover_text(tip).clicked() {
                st.set_lod(l);
            }
        }
        let on = st.col.show;
        let r = ui.add(egui::Button::new(RichText::new("COL").size(crate::theme::pt(12.0)).strong().color(if on { STRONG() } else { TEXT() })).fill(if on { crate::theme::ON() } else { theme::BTN() }).min_size(Vec2::new(34.0, 21.0)));
        probe("lodpick_COL", r.rect);
        if r.on_hover_text(crate::keys::hint("display.collision")).clicked() {
            crate::commands::run(st, "display.collision");
        }
    });
}

/// The compound the selection belongs to (the node itself or the one above it).
fn compound_of(st: &State) -> Option<usize> {
    let s = st.scene.as_ref()?;
    let n = st.selected?;
    [Some(n), s.nodes.get(n)?.parent].into_iter().flatten().find(|&i| s.nodes[i].kind == "Compound")
}

pub fn panel_ui(st: &mut State, ui: &mut egui::Ui) {
    st.ws.structure_seen = ui.ctx().cumulative_frame_nr();
    lod_row(st, ui);
    ui.add_space(6.0);
    ui.separator();
    ui.label(RichText::new("Selection structure").size(crate::theme::pt(11.0)).color(TEXT_DIM()));
    let why = crate::commands::blocked(st, "object.to_compound");
    ui.horizontal_wrapped(|ui| {
        let r = ui.add_enabled(why.is_none(), egui::Button::new("Convert to Compound"));
        probe("structure_compound", r.rect);
        let r = match &why {
            Some(w) => r.on_disabled_hover_text(w),
            None => r.on_hover_text(crate::keys::hint("object.to_compound")),
        };
        if r.clicked() {
            crate::commands::run(st, "object.to_compound");
        }
        let r = ui.button("Generate LODs…");
        probe("structure_lods", r.rect);
        if r.on_hover_text(crate::keys::hint("panel.lods")).clicked() {
            crate::commands::run(st, "panel.lods");
        }
    });
    ui.add_space(4.0);
    let Some(c) = compound_of(st) else {
        let t = match st.selected {
            Some(_) => "Not a compound: this object has no levels of its own.",
            None => "Select an object to see its levels.",
        };
        ui.label(RichText::new(t).size(crate::theme::pt(11.5)).color(TEXT_FAINT()));
        return;
    };
    let Some(s) = st.scene.as_ref() else { return };
    ui.label(RichText::new(&s.nodes[c].name).size(crate::theme::pt(12.5)).strong().color(TEXT()));
    let slots: Vec<(Option<LodTag>, String, u64)> = s.nodes[c].children.iter().map(|&k| (s.nodes[k].lod, s.nodes[k].name.clone(), s.nodes[k].subtree_tris as u64)).collect();
    let mut show = None;
    egui::ScrollArea::vertical().id_salt("structure_slots").show(ui, |ui| {
        for (tag, name, tris) in slots {
            let label = tag.map(|t| t.label()).unwrap_or_default();
            let on = matches!(tag, Some(LodTag::L(k)) if st.lod == LodFilter::L(k));
            let r = ui.selectable_label(on, format!("{label:<4} {name}   {} triangles", crate::app::fmt_n(tris)));
            probe(&format!("structure_slot_{label}"), r.rect);
            if let (true, Some(LodTag::L(k))) = (r.on_hover_text("Shows this level in every view.").clicked(), tag) {
                show = Some(LodFilter::L(k));
            }
        }
    });
    if let Some(l) = show {
        st.set_lod(l);
    }
}

/// Isolated / Unhide all / Hide all under the node list.
pub fn bottom_strip(st: &mut State, ui: &mut egui::Ui) {
    egui::Panel::bottom("scene_strip").frame(egui::Frame::new().fill(theme::BG_DARK()).inner_margin(egui::Margin::symmetric(6, 3))).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let has = st.scene.is_some();
            let b = |ui: &mut egui::Ui, on: bool, t: &str, name: &str, tip: String| {
                let r = ui.add_enabled(has, egui::Button::new(RichText::new(t).size(crate::theme::pt(11.5)).color(if on { STRONG() } else { TEXT() })).fill(if on { crate::theme::ON() } else { theme::BTN() }));
                probe(name, r.rect);
                r.on_hover_text(tip).clicked()
            };
            if b(ui, st.isolate, "Isolated", "strip_isolated", crate::keys::hint("view.isolate")) {
                st.isolate = !st.isolate;
                st.draws_dirty = true;
            }
            if b(ui, false, "Unhide all", "strip_show_all", crate::keys::hint("view.unhide")) {
                set_all(st, false);
            }
            if b(ui, false, "Hide all", "strip_hide_all", "Hide all\nHides every object in the views.".into()) {
                set_all(st, true);
            }
        });
    });
}

fn set_all(st: &mut State, hidden: bool) {
    st.hidden.iter_mut().for_each(|h| *h = hidden);
    st.draws_dirty = true;
    st.status = if hidden { "Every object is hidden (Unhide all brings them back)" } else { "Every object is shown" }.into();
}
