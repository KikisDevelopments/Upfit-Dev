//! Meta panel: the project's vehicle metadata as forms, not XML.
//!
//! * **Vehicle** - vehicles.meta identity (model/game/make/txd/handling id, audio hash with the
//!   vanilla model list), class/type/plate/dashboard/wheel/layout, cameras, model numbers, flags as
//!   a grouped checkbox grid with community-doc tooltips, every other schema field generically.
//! * **Variations** - carvariations.meta colour combinations as swatches of the vanilla colour
//!   palette (161 carcols colours, real RGB), per-combo livery flags, the liveries found in the
//!   project (`*sign_N*` textures) with the **livery variant preview** (the viewport shows livery N
//!   on every material whose Diffuse2 slot is a sign texture), kits, plates, light/siren ids (the
//!   lighting editor's ids when it owns carcols).
//! * **Handling** - CHandlingData fields grouped, the vanilla police value next to each one (click
//!   to reset), "copy from vanilla <car>" over the vanilla handling.meta on disk.
//! * **Extras** - `extra_1..12` (+ `extra_ten`) bones of the rig with an on/off viewport preview,
//!   per-extra mode stored in the bone's `upfit.extra_flags` (required / script / strong / rare),
//!   the generated FLAG_EXTRAS_* + requiredExtras with Apply, and the extralight_1..4 bindings
//!   (light IDs 14-17: bone present, lightsemissive vertices carrying the ID).
//! * **XML** - read-only text of the three files (what the package builder writes).
//!
//! Storage: `Scene::props` `upfit.meta.*` (journaled SetSceneProp, see `upfit_project::meta`).
//! Until the first edit the forms show the vanilla police template for the model name; the first
//! edit stores all three files (one undo step).

use std::collections::{BTreeMap, HashMap};

use eframe::egui::{self, Color32, FontId, RichText, Sense, Stroke, Vec2};
use upfit_meta::carvariations::{CarVariationsMeta, ColorCombo, Variation};
use upfit_meta::field::{FieldSpec, Kind};
use upfit_meta::handling::{self, HandlingMeta};
use upfit_meta::template::{self, CARVARIATIONS, HANDLING, VEHICLES};
use upfit_meta::vehicles::{self, ExtraMode, ExtrasPlan, VehiclesMeta};
use upfit_scene::edit::SceneEdit;
use upfit_scene::edit_rig::PROP_EXTRA_FLAGS;

use crate::app::State;
use crate::theme::{ACCENT, BORDER, ORANGE, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::theme::{card, chip, section};

#[allow(non_snake_case)]

fn GREEN() -> Color32 {

    crate::theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x6A))

}
#[allow(non_snake_case)]
fn RED() -> Color32 {
    crate::theme::error_or(Color32::from_rgb(0xE5, 0x4B, 0x4B))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Vehicle,
    Variations,
    Handling,
    Extras,
    Xml,
}

impl Section {
    const ALL: [(Section, &'static str); 5] = [(Section::Vehicle, "Vehicle"), (Section::Variations, "Variations"), (Section::Handling, "Handling"), (Section::Extras, "Extras"), (Section::Xml, "XML")];
    pub fn parse(s: &str) -> Option<Section> {
        Self::ALL.iter().find(|(_, n)| n.eq_ignore_ascii_case(s)).map(|(x, _)| *x)
    }
}

#[derive(Default)]
pub struct MetaUi {
    pub section: Section,
    /// Livery shown in the viewport (1-based), None = off.
    pub livery: Option<usize>,
    /// (render material, livery) -> (render texture index of the composite, tint bits).
    livery_cache: HashMap<(usize, usize), (usize, [u32; 3])>,
    /// decoded sheet: (doc texture, name, bytes of the DDS) and its pixels
    livery_sheet: Option<((usize, String, usize), (u32, u32, Vec<u8>))>,
    /// file (path, load time) and switch the default was last applied for
    livery_for: Option<(std::path::PathBuf, u64, bool)>,
    /// longest time one frame spent on preparing the preview, for the log
    pub livery_ms: f64,
    /// Extras preview: extra number -> shown.
    pub extras_on: BTreeMap<u32, bool>,
    pub vanilla_pick: String,
    pub copy_sub: bool,
    pub flag_filter: String,
    palette_for: Option<(usize, usize)>,
    /// (key, extralight counts) cache: counts[k] = vertices with light ID 14+k.
    light_cache: Option<((usize, usize, usize), [usize; 4])>,
    pub xml_file: usize,
    pub require_one: Option<bool>,
}

// --------------------------------------------------------------------------------- data

fn doc(st: &State) -> Option<&upfit_scene::Scene> {
    st.scene.as_ref().and_then(|s| s.doc.as_ref())
}

/// Model name for a new metadata set: the file stem, lower-case ASCII.
pub fn default_name(st: &State) -> String {
    let s = st.scene.as_ref().and_then(|s| s.path.file_stem().map(|x| x.to_string_lossy().to_ascii_lowercase())).unwrap_or_else(|| "vehicle".into());
    let s: String = s.trim_end_matches(".upfit").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    if s.is_empty() { "vehicle".into() } else { s }
}

/// The metadata the forms show: stored files, completed by the template (and whether all
/// three are stored).
pub fn current(st: &State) -> Option<(BTreeMap<String, String>, bool)> {
    let d = doc(st)?;
    let stored = template::from_props(&d.props);
    let all = stored.len() == template::PROP_FILES.len();
    if all {
        return Some((stored, true));
    }
    let name = template::model_name(&stored).unwrap_or_else(|| default_name(st));
    let mut set = template::police_set(&name, template::DEFAULT_SIREN_ID);
    set.extend(stored);
    Some((set, false))
}

/// The files whose values are the template's, not the project's.
pub fn not_stored(st: &State) -> Vec<&'static str> {
    let stored = doc(st).map(|d| template::from_props(&d.props)).unwrap_or_default();
    template::PROP_FILES.iter().map(|(f, _)| *f).filter(|f| !stored.contains_key(*f)).collect()
}

/// One undo step that moves the stored metadata to `set`.
fn commit_set(st: &mut State, set: &BTreeMap<String, String>, label: &str, merge: Option<String>) -> bool {
    let Some(d) = doc(st) else { return false };
    let mut edits = vec![];
    for (f, k) in template::PROP_FILES {
        let cur = d.prop(k).map(str::to_string);
        let to = set.get(*f).cloned();
        if to.is_some() && cur != to {
            edits.push(SceneEdit::SetSceneProp { key: k.to_string(), from: cur, to });
        }
    }
    let e = match edits.len() {
        0 => return false,
        1 => edits.pop().unwrap(),
        _ => SceneEdit::Batch { label: label.to_string(), edits },
    };
    let ok = st.apply_edit(e, merge);
    if ok {
        st.status = label.to_string();
    }
    ok
}

fn commit_file(st: &mut State, file: &str, text: String, label: &str, merge: Option<String>) -> bool {
    let Some((mut set, _)) = current(st) else { return false };
    set.insert(file.to_string(), text);
    commit_set(st, &set, label, merge)
}

// ------------------------------------------------------------------------------ widgets

/// Single-line text that commits on Enter / focus loss (no journal entry per keystroke).
fn text_commit(ui: &mut egui::Ui, id: egui::Id, cur: &str, width: f32) -> Option<String> {
    let mut buf: String = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| cur.to_string());
    let r = ui.add(egui::TextEdit::singleline(&mut buf).id(id).desired_width(width).font(egui::TextStyle::Monospace));
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, buf.clone()));
        None
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
        (r.lost_focus() && buf.trim() != cur.trim()).then(|| buf.trim().to_string())
    }
}

/// Number drag that commits on release / focus loss. `int` keeps integer spelling.
fn num_commit(ui: &mut egui::Ui, id: egui::Id, cur: &str, int: bool) -> Option<String> {
    let v0: f64 = cur.trim().parse().unwrap_or(0.0);
    let mut v: f64 = ui.data_mut(|d| d.get_temp::<f64>(id)).unwrap_or(v0);
    let speed = (v.abs() * 0.01).max(if int { 1.0 } else { 0.001 });
    let mut dv = egui::DragValue::new(&mut v).speed(speed);
    dv = if int { dv.max_decimals(0) } else { dv.max_decimals(6).min_decimals(3) };
    let r = ui.add_sized([96.0, 18.0], dv);
    let active = r.dragged() || r.has_focus();
    if active {
        ui.data_mut(|d| d.insert_temp(id, v));
        return None;
    }
    ui.data_mut(|d| d.remove::<f64>(id));
    if (r.drag_stopped() || r.lost_focus() || r.changed()) && (v - v0).abs() > 0.0 {
        return Some(if int { format!("{}", v.round() as i64) } else { upfit_meta::field::fmt_f32(v as f32) });
    }
    None
}

fn combo_commit(ui: &mut egui::Ui, id: &str, cur: &str, choices: &[&str], width: f32) -> Option<String> {
    let mut out = None;
    egui::ComboBox::from_id_salt(id).width(width).selected_text(RichText::new(cur).monospace().size(crate::theme::pt(11.5))).height(360.0).show_ui(ui, |ui| {
        if !cur.is_empty() && !choices.contains(&cur) {
            let _ = ui.selectable_label(true, RichText::new(cur).monospace());
        }
        for c in choices {
            if ui.selectable_label(*c == cur, RichText::new(*c).monospace().size(crate::theme::pt(11.5))).clicked() && *c != cur {
                out = Some(c.to_string());
            }
        }
    });
    out
}

fn swatch(ui: &mut egui::Ui, idx: u8, size: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let c = upfit_meta::vanilla::color(idx).map(|c| c.rgb()).map(|[r, g, b]| Color32::from_rgb(r, g, b)).unwrap_or(crate::theme::fit(Color32::from_rgb(60, 0, 60)));
    ui.painter().rect_filled(r, crate::theme::rad(3), c);
    ui.painter().rect_stroke(r, crate::theme::rad(3), Stroke::new(1.0, if resp.hovered() { crate::theme::FOCUS() } else { BORDER() }), egui::StrokeKind::Inside);
    let tip = upfit_meta::vanilla::color(idx).map(|c| format!("{idx} · {} ({}, {})", c.name, c.argb, c.metallic)).unwrap_or_else(|| format!("{idx} (not in the vanilla palette)"));
    resp.on_hover_text(tip)
}

// --------------------------------------------------------------------------------- panel

pub fn meta_ui(st: &mut State, ui: &mut egui::Ui) {
    let Some((set, stored)) = current(st) else {
        ui.label(RichText::new("Open a model or project to edit its vehicle metadata.").color(TEXT_FAINT()));
        return;
    };
    let name = template::model_name(&set).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(&name).font(FontId::new(crate::theme::pt(14.0), crate::theme::bold())).color(crate::theme::STRONG()));
        let missing = not_stored(st);
        let state = if stored {
            "PROJECT METADATA".to_string()
        } else if missing.len() == template::PROP_FILES.len() {
            "TEMPLATE".to_string()
        } else {
            format!("TEMPLATE: {}", missing.join(", "))
        };
        crate::ui_script::shown("meta state", &state);
        if stored {
            chip(ui, &state, GREEN()).on_hover_text("vehicles.meta, carvariations.meta and handling.meta are stored in the project and written by Export");
        } else {
            chip(ui, &state, ORANGE()).on_hover_text("Not stored yet: the values of the game's police car under this model's name. The first edit stores them in the project.");
        }
        let lighting = doc(st).map(|d| d.prop("upfit.carcols.sirens").is_some() || d.prop("upfit.carcols.lights").is_some()).unwrap_or(false);
        if lighting {
            chip(ui, "CARCOLS: LIGHTING EDITOR", ACCENT());
        }
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        for (s, label) in Section::ALL {
            let r = ui.selectable_label(st.meta.section == s, label);
            crate::ui_script::probe(&format!("meta_section_{}", label.to_lowercase()), r.rect);
            if r.clicked() {
                st.meta.section = s;
            }
        }
    });
    // presets for this section: handling / variations / vehicle fields, extras plan
    let label = Section::ALL.iter().find(|(s, _)| *s == st.meta.section).map(|(_, l)| l.to_string()).unwrap_or_default();
    let pctx = match st.meta.section {
        Section::Extras => Some(crate::presets_ui::EntryCtx::Extras),
        Section::Xml => None,
        _ => Some(crate::presets_ui::EntryCtx::Meta(label.clone(), crate::presets_ui::meta_fields_for(st, &label))),
    };
    if let Some(c) = pctx {
        crate::presets_ui::entry(st, ui, c);
    }
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("meta_scroll").show(ui, |ui| {
    match st.meta.section {
        Section::Vehicle => vehicle_ui(st, ui, &set),
        Section::Variations => variations_ui(st, ui, &set),
        Section::Handling => handling_ui(st, ui, &set),
        Section::Extras => extras_ui(st, ui, &set),
        Section::Xml => xml_ui(st, ui, &set),
    }
    crate::ui_script::scroll_pending(ui);
    });
}

// --------------------------------------------------------------------------------- names

/// Display name + make: the texts the game shows, one undo step per field.
fn names_ui(st: &mut State, ui: &mut egui::Ui, v: &VehiclesMeta) {
    let Some(d) = doc(st) else { return };
    let mut edit: Option<(&'static str, String)> = None;
    let mut lines: Vec<String> = vec![];
    section(ui, "Names shown in game");
    card(ui, |ui| {
        egui::Grid::new("meta_names").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            for (key, label, hint, id) in [
                (template::PROP_DISPLAY_NAME, "Display name", "e.g. Cruiser Utility", "meta_display_name"),
                (template::PROP_MAKE_NAME, "Make", "e.g. Vapid", "meta_make_name"),
            ] {
                ui.label(RichText::new(label).color(TEXT_DIM()));
                let cur = d.prop(key).unwrap_or_default();
                let eid = ui.scope_id().with(id);
                let mut buf: String = ui.data_mut(|m| m.get_temp(eid)).unwrap_or_else(|| cur.to_string());
                let r = ui.add(egui::TextEdit::singleline(&mut buf).id(eid).desired_width(200.0).char_limit(64).hint_text(RichText::new(hint).color(TEXT_FAINT())));
                crate::ui_script::probe(id, r.rect);
                if r.has_focus() {
                    ui.data_mut(|m| m.insert_temp(eid, buf));
                } else {
                    ui.data_mut(|m| m.remove::<String>(eid));
                    if r.lost_focus() && buf.trim() != cur {
                        edit = Some((key, buf.trim().to_string()));
                    }
                }
                ui.end_row();
            }
        });
        // what the package makes of them, from the exporter itself
        if let Some(n) = upfit_export::names::DisplayNames::from_props(&d.props) {
            let model = v.get(0, "modelName").unwrap_or_default();
            let p = upfit_export::names::plan(&v.to_string(), &model, &n);
            lines.extend(p.entries.iter().map(|(k, t)| format!("{k} is shown as \"{t}\"")));
            // where the texts go is said below
            lines.extend(p.notes.iter().filter(|n| !n.contains("written for FiveM")).map(|n| n.trim_start_matches("display names: ").to_string()));
        } else {
            lines.extend(vehicles::game_name_problems(&v.get(0, "gameName").unwrap_or_default()).into_iter().map(|p| p.1));
        }
        for l in &lines {
            ui.add(egui::Label::new(RichText::new(l).size(crate::theme::pt(11.0)).color(TEXT_DIM())).wrap());
        }
        let r = ui.add(egui::Label::new(RichText::new("FiveM: written to vehicle_names.lua in the package. Single player: written into the dlc.rpf, if you build one on the Export tab. The package for Lenny's Mod Loader gets only the two keys (gameName, vehicleMakeName), so the game may show those or NULL.").size(crate::theme::pt(11.0)).color(TEXT_FAINT())).wrap());
        crate::ui_script::probe("meta_names_where", r.rect);
    });
    if let Some((key, to)) = edit {
        let from = d.prop(key).map(str::to_string);
        let label = if key == template::PROP_DISPLAY_NAME { "Display name" } else { "Make name" };
        let e = SceneEdit::SetSceneProp { key: key.into(), from, to: (!to.is_empty()).then_some(to) };
        if st.apply_edit(SceneEdit::Batch { label: label.into(), edits: vec![e] }, None) {
            st.status = format!("{label} set");
        }
    }
}

// --------------------------------------------------------------------------------- vehicle

fn vehicle_ui(st: &mut State, ui: &mut egui::Ui, set: &BTreeMap<String, String>) {
    let Ok(v) = VehiclesMeta::parse(&set[VEHICLES]) else {
        ui.colored_label(RED(), "vehicles.meta does not parse");
        return;
    };
    let get = |f: &str| v.get(0, f).unwrap_or_default();
    let mut change: Option<(String, String)> = None;
    let mut rename: Option<String> = None;
    section(ui, "Identity");
    for f in ["modelName", "gameName", "vehicleMakeName", "txdName", "handlingId", "audioNameHash", "vehicleClass", "layout"] {
        crate::ui_script::shown(&format!("meta {f}"), &get(f));
    }
    card(ui, |ui| {
        egui::Grid::new("meta_ident").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            ui.label(RichText::new("Model name").color(TEXT_DIM())).on_hover_text(vehicles::spec("modelName").unwrap().help);
            if let Some(n) = text_commit(ui, ui.scope_id().with("meta_model"), &get("modelName"), 180.0) {
                rename = Some(n);
            }
            ui.end_row();
            for f in ["gameName", "vehicleMakeName", "txdName", "handlingId"] {
                ui.label(RichText::new(f).color(TEXT_DIM())).on_hover_text(vehicles::spec(f).unwrap().help);
                if let Some(n) = text_commit(ui, ui.scope_id().with(("meta_v", f)), &get(f), 180.0) {
                    change = Some((f.into(), n));
                }
                ui.end_row();
            }
            ui.label(RichText::new("audioNameHash").color(TEXT_DIM())).on_hover_text(vehicles::spec("audioNameHash").unwrap().help);
            let cur = get("audioNameHash");
            ui.horizontal(|ui| {
                let mut out = None;
                egui::ComboBox::from_id_salt("meta_audio").width(150.0).height(360.0).selected_text(RichText::new(if cur.is_empty() { "(none - silent!)" } else { &cur }).monospace()).show_ui(ui, |ui| {
                    ui.label(RichText::new("police vehicles").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
                    for a in upfit_meta::vanilla::POLICE_AUDIO {
                        if ui.selectable_label(cur == *a, *a).clicked() {
                            out = Some(a.to_string());
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("all vanilla models").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
                    for vv in upfit_meta::vanilla::vehicles() {
                        if ui.selectable_label(cur == vv.model, format!("{}  ·  {}", vv.model, vv.class.trim_start_matches("VC_").to_lowercase())).clicked() {
                            out = Some(vv.model.clone());
                        }
                    }
                });
                if let Some(o) = out {
                    change = Some(("audioNameHash".into(), o));
                }
                if cur.is_empty() {
                    chip(ui, "SILENT", RED());
                }
            });
            ui.end_row();
        });
    });
    names_ui(st, ui, &v);
    section(ui, "Class");
    card(ui, |ui| {
        egui::Grid::new("meta_class").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            for (f, list) in [
                ("type", vehicles::TYPES),
                ("vehicleClass", vehicles::CLASSES),
                ("plateType", vehicles::PLATE_TYPES),
                ("dashboardType", vehicles::DASHBOARDS),
                ("wheelType", vehicles::WHEEL_TYPES),
                ("layout", vehicles::LAYOUTS),
            ] {
                ui.label(RichText::new(f).color(TEXT_DIM())).on_hover_text(vehicles::spec(f).unwrap().help);
                if let Some(n) = combo_commit(ui, &format!("meta_c_{f}"), &get(f), list, 240.0) {
                    change = Some((f.into(), n));
                }
                ui.end_row();
            }
        });
    });
    section(ui, "Cameras");
    card(ui, |ui| {
        egui::Grid::new("meta_cams").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            for (f, list) in [("cameraName", vehicles::FOLLOW_CAMERAS), ("bonnetCameraName", vehicles::BONNET_CAMERAS)] {
                ui.label(RichText::new(f).color(TEXT_DIM()));
                if let Some(n) = combo_commit(ui, &format!("meta_c_{f}"), &get(f), list, 260.0) {
                    change = Some((f.into(), n));
                }
                ui.end_row();
            }
            for f in ["aimCameraName", "povCameraName"] {
                ui.label(RichText::new(f).color(TEXT_DIM()));
                if let Some(n) = text_commit(ui, ui.scope_id().with(("meta_v", f)), &get(f), 260.0) {
                    change = Some((f.into(), n));
                }
                ui.end_row();
            }
        });
    });
    section(ui, "Flags");
    let flags = v.flags(0);
    let mut toggle: Option<(String, bool)> = None;
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} set", flags.len())).color(TEXT_DIM()));
            ui.add(egui::TextEdit::singleline(&mut st.meta.flag_filter).hint_text("filter").desired_width(120.0));
        });
        let filt = st.meta.flag_filter.to_ascii_uppercase();
        let mut groups: Vec<&str> = vec![];
        for (g, _, _) in vehicles::FLAG_DOCS {
            if !groups.contains(g) {
                groups.push(g);
            }
        }
        for g in groups {
            ui.label(RichText::new(g).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            ui.horizontal_wrapped(|ui| {
                for (_, f, doc) in vehicles::FLAG_DOCS.iter().filter(|(gg, f, _)| *gg == g && (filt.is_empty() || f.contains(&filt))) {
                    let mut on = flags.iter().any(|x| x == f);
                    let label = RichText::new(f.trim_start_matches("FLAG_")).monospace().size(crate::theme::pt(10.5)).color(if on { TEXT() } else { TEXT_DIM() });
                    if ui.checkbox(&mut on, label).on_hover_text(if doc.is_empty() { "(no public description)" } else { doc }).changed() {
                        toggle = Some((f.to_string(), on));
                    }
                }
            });
        }
        let unknown: Vec<&String> = flags.iter().filter(|f| vehicles::flag_doc(f).is_none()).collect();
        if !unknown.is_empty() {
            ui.label(RichText::new("other flags in the file").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            ui.horizontal_wrapped(|ui| {
                for f in unknown {
                    let mut on = true;
                    if ui.checkbox(&mut on, RichText::new(f.trim_start_matches("FLAG_")).monospace().size(crate::theme::pt(10.5))).changed() {
                        toggle = Some((f.clone(), false));
                    }
                }
            });
        }
    });
    section(ui, "Model & spawning");
    card(ui, |ui| {
        egui::Grid::new("meta_nums").num_columns(4).spacing([10.0, 3.0]).show(ui, |ui| {
            let nums: Vec<&FieldSpec> = vehicles::FIELDS.iter().filter(|s| matches!(s.kind, Kind::Num) && matches!(s.group, "Model" | "Spawning")).collect();
            for (k, s) in nums.iter().enumerate() {
                let cur = get(s.name);
                ui.label(RichText::new(s.name).size(crate::theme::pt(11.0)).color(TEXT_DIM())).on_hover_text(s.help);
                if let Some(n) = num_commit(ui, ui.scope_id().with(("meta_n", s.name)), &cur, !cur.contains('.')) {
                    change = Some((s.name.into(), n));
                }
                if k % 2 == 1 {
                    ui.end_row();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("lodDistances").size(crate::theme::pt(11.0)).color(TEXT_DIM())).on_hover_text(vehicles::spec("lodDistances").unwrap().help);
            if let Some(n) = text_commit(ui, ui.scope_id().with("meta_lod"), &get("lodDistances"), 300.0) {
                change = Some(("lodDistances".into(), n));
            }
        });
    });
    egui::CollapsingHeader::new(RichText::new("All other fields").color(TEXT_DIM())).id_salt("meta_all").show(ui, |ui| {
        egui::Grid::new("meta_other").num_columns(2).spacing([10.0, 3.0]).show(ui, |ui| {
            for s in vehicles::FIELDS.iter().filter(|s| matches!(s.group, "Other" | "First person" | "Behaviour") || matches!(s.kind, Kind::Items | Kind::Vec3)) {
                let Some(cur) = v.get(0, s.name) else { continue };
                ui.label(RichText::new(s.name).size(crate::theme::pt(11.0)).color(TEXT_DIM()));
                match s.kind {
                    Kind::Complex => {
                        ui.label(RichText::new(cur.lines().count().to_string() + " lines (kept verbatim)").size(crate::theme::pt(11.0)).color(TEXT_FAINT())).on_hover_text(cur);
                    }
                    Kind::Bool => {
                        let mut b = cur == "true";
                        if ui.checkbox(&mut b, "").changed() {
                            change = Some((s.name.into(), b.to_string()));
                        }
                    }
                    _ => {
                        if let Some(n) = text_commit(ui, ui.scope_id().with(("meta_o", s.name)), &cur, 260.0) {
                            change = Some((s.name.into(), n));
                        }
                    }
                }
                ui.end_row();
            }
        });
    });
    // ---- apply
    if let Some(n) = rename {
        let n: String = n.to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        if !n.is_empty() {
            let next = template::rename(set, &n);
            commit_set(st, &next, &format!("Rename model to {n}"), None);
        }
    }
    if let Some((f, val)) = change {
        let mut v2 = v.clone();
        if v2.set(0, &f, &val) {
            commit_file(st, VEHICLES, v2.to_string(), &format!("vehicles.meta: {f}"), None);
        }
    }
    if let Some((f, on)) = toggle {
        let mut v2 = v.clone();
        if v2.set_flag(0, &f, on) {
            commit_file(st, VEHICLES, v2.to_string(), &format!("{} {f}", if on { "Set" } else { "Clear" }), None);
        }
    }
}

// ------------------------------------------------------------------------------ variations

/// `(livery number, doc texture index, name)` of every `*sign_N*` texture in the document.
pub fn sign_textures(d: &upfit_scene::Scene) -> Vec<(usize, usize, String)> {
    let mut v: Vec<(usize, usize, String)> = d
        .textures
        .iter()
        .enumerate()
        .filter_map(|(i, t)| sign_number(&t.name).map(|n| (n, i, t.name.clone())))
        .collect();
    v.sort();
    v.dedup_by_key(|x| x.0);
    v
}

pub fn sign_number(name: &str) -> Option<usize> {
    let n = crate::scene::tex_key(name);
    let p = n.rfind("sign_")?;
    let digits: String = n[p + 5..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// The import gave this setting to the Lighting tab and it is gone from the project (the same rule as in a
/// package, `PackageOptions::apply_scene_props`).
fn deleted_setting(d: &upfit_scene::Scene, siren: bool, id: u32) -> bool {
    use upfit_export::own_metas::{PROP_CARCOLS, PROP_CARCOLS_SHOWN};
    let (what, key, list) = if siren { ("siren", "upfit.carcols.sirens", "Sirens") } else { ("light", "upfit.carcols.lights", "Lights") };
    d.prop(key).is_none()
        && d.prop(PROP_CARCOLS_SHOWN).is_some_and(|s| s.split_whitespace().any(|w| w == what))
        && d.prop(PROP_CARCOLS).and_then(|t| upfit_meta::carcols::CarcolsFile::parse(t).ok()).is_some_and(|f| upfit_export::package::setting_ids(&f, list).contains(&id))
}

/// What stands behind a siren or light id that the Lighting tab has no setting for.
fn id_note(siren: bool, id: u32, own_carcols: bool) -> &'static str {
    if own_carcols {
        "from the car's own carcols.meta"
    } else if siren && !upfit_meta::carcols::VANILLA_SIREN_IDS.contains(&id) {
        "no setting in the project: a package gets a copy of the police siren setting (13) under this id"
    } else if siren || id == 0 || upfit_meta::carcols::is_game_light_id(id) {
        "the game's own setting"
    } else {
        "no light setting with this id in the project"
    }
}

fn variations_ui(st: &mut State, ui: &mut egui::Ui, set: &BTreeMap<String, String>) {
    let Ok(cv) = CarVariationsMeta::parse(&set[CARVARIATIONS]) else {
        ui.colored_label(RED(), "carvariations.meta does not parse");
        return;
    };
    let name = template::model_name(set).unwrap_or_default();
    let Some(idx) = cv.find(&name).or(if cv.items().is_empty() { None } else { Some(0) }) else {
        ui.colored_label(RED(), "carvariations.meta has no entry");
        return;
    };
    let v = cv.variation(idx).unwrap();
    let mut next: Option<(Variation, String)> = None;
    let signs = doc(st).map(sign_textures).unwrap_or_default();
    // ---- liveries + preview
    section(ui, "Liveries (sign_N textures in the project)");
    card(ui, |ui| {
        if signs.is_empty() {
            ui.label(RichText::new("No *sign_N* texture in the project: no livery to preview.").color(TEXT_FAINT()));
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Preview").color(TEXT_DIM()));
            if ui.selectable_label(st.meta.livery.is_none(), "off").clicked() {
                set_livery(st, None);
            }
            for (n, _, tn) in &signs {
                if ui.selectable_label(st.meta.livery == Some(*n), format!("livery {n}")).on_hover_text(tn).clicked() {
                    set_livery(st, Some(*n));
                }
            }
            if !signs.is_empty() && ui.button("Cycle ▶").on_hover_text("Next livery on the model in the views").clicked() {
                let cur = st.meta.livery;
                let nx = match cur {
                    None => Some(signs[0].0),
                    Some(c) => signs.iter().map(|s| s.0).find(|&n| n > c),
                };
                set_livery(st, nx);
            }
        });
        if let Some(n) = st.meta.livery {
            let mats = livery_materials(st).len();
            ui.label(RichText::new(format!("In the views: livery {n} over the paint colour on {mats} material(s) with a livery sampler, on its UV channel (preview: livery alpha over the paint layer)")).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
        }
        let lc = v.livery_count();
        if !signs.is_empty() && lc < signs.len() {
            ui.label(RichText::new(format!("colour combinations list {lc} livery flag(s) but the project has {} sign texture(s): add flags below", signs.len())).size(crate::theme::pt(11.0)).color(ORANGE()));
        }
    });
    // ---- colours
    section(ui, "Colour combinations (vanilla carcols palette)");
    card(ui, |ui| {
        let slots = ["primary", "secondary", "pearl", "wheels", "interior", "dashboard"];
        let mut colors = v.colors.clone();
        let mut changed = false;
        let mut remove = None;
        for (ci, c) in colors.iter_mut().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{:>2}", ci + 1)).monospace().color(TEXT_FAINT()));
                for (si, ix) in c.indices.iter().enumerate() {
                    let r = swatch(ui, *ix, 18.0);
                    let r = r.on_hover_text(slots.get(si).copied().unwrap_or("?"));
                    if r.clicked() {
                        st.meta.palette_for = Some((ci, si));
                    }
                    ui.label(RichText::new(ix.to_string()).monospace().size(crate::theme::pt(10.5)).color(TEXT_DIM()));
                }
                ui.add_space(6.0);
                ui.label(RichText::new("liveries").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
                let need = signs.len().max(c.liveries.len());
                c.liveries.resize(need.max(c.liveries.len()), false);
                for (li, b) in c.liveries.iter_mut().enumerate() {
                    if ui.checkbox(b, "").on_hover_text(format!("combination {} may spawn with livery {}", ci + 1, li + 1)).changed() {
                        changed = true;
                    }
                }
                if ui.small_button("✕").on_hover_text("Remove this combination").clicked() {
                    remove = Some(ci);
                }
            });
        }
        if let Some(r) = remove {
            colors.remove(r);
            changed = true;
        }
        if ui.button("+ combination").clicked() {
            colors.push(colors.last().cloned().unwrap_or(ColorCombo { indices: vec![134, 134, 0, 156, 0, 0], liveries: vec![false; signs.len().max(1)] }));
            changed = true;
        }
        // palette picker
        if let Some((ci, si)) = st.meta.palette_for {
            if ci < colors.len() && si < colors[ci].indices.len() {
                ui.add_space(4.0);
                ui.label(RichText::new(format!("pick {} for combination {}", slots.get(si).unwrap_or(&"?"), ci + 1)).size(crate::theme::pt(11.0)).color(crate::theme::LINK()));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(2.0);
                    for c in upfit_meta::vanilla::colors() {
                        if swatch(ui, c.index as u8, 14.0).clicked() {
                            colors[ci].indices[si] = c.index as u8;
                            changed = true;
                            st.meta.palette_for = None;
                        }
                    }
                });
                if ui.small_button("close").clicked() {
                    st.meta.palette_for = None;
                }
            } else {
                st.meta.palette_for = None;
            }
        }
        if changed && colors != v.colors {
            let mut w = v.clone();
            w.colors = colors;
            next = Some((w, "carvariations: colours".into()));
        }
    });
    // ---- ids / kits / plates
    section(ui, "Settings");
    let (siren, light) = (crate::lighting_panel::sirens(st), crate::lighting_panel::lights(st));
    let (wide, own_carcols) = doc(st).map(|d| (crate::siren_tools::limit(d).adjuster(), d.prop(upfit_export::own_metas::PROP_CARCOLS).is_some())).unwrap_or_default();
    card(ui, |ui| {
        egui::Grid::new("meta_ids").num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
            // the ids the package gets: the setting's own when it has one
            let ids = upfit_meta::carcols::effective_ids(siren.as_ref(), light.as_ref(), &name, wide);
            for (label, cur, from_light, pid) in [("lightSettings", v.light_settings, light.is_some(), ids.light), ("sirenSettings", v.siren_settings, siren.is_some(), ids.siren)] {
                ui.label(RichText::new(label).color(TEXT_DIM()));
                if let Some(n) = num_commit(ui, ui.scope_id().with(("meta_id", label)), &cur.to_string(), true) {
                    let mut w = v.clone();
                    let n: u32 = n.parse().unwrap_or(cur);
                    if label == "lightSettings" { w.light_settings = n } else { w.siren_settings = n }
                    next = Some((w, format!("carvariations: {label}")));
                }
                let note = if from_light {
                    format!("package writes {pid} (lighting editor)")
                } else if doc(st).is_some_and(|d| deleted_setting(d, label == "sirenSettings", cur)) {
                    "this setting was deleted from the project: a package gets 0, no setting".to_string()
                } else {
                    id_note(label == "sirenSettings", cur, own_carcols).to_string()
                };
                crate::ui_script::shown(&format!("meta {label}"), &format!("{cur} ({note})"));
                if from_light {
                    chip(ui, &note, ACCENT());
                } else {
                    ui.label(RichText::new(note).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
                }
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("kits").color(TEXT_DIM()));
            if let Some(n) = text_commit(ui, ui.scope_id().with("meta_kits"), &v.kits.join(" "), 240.0) {
                let mut w = v.clone();
                w.kits = n.split_whitespace().map(str::to_string).collect();
                next = Some((w, "carvariations: kits".into()));
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("plates").color(TEXT_DIM()));
            let cur = v.plate_probabilities.iter().map(|(n, p)| format!("{n}={p}")).collect::<Vec<_>>().join("; ");
            if let Some(n) = text_commit(ui, ui.scope_id().with("meta_plates"), &cur, 300.0) {
                let mut w = v.clone();
                w.plate_probabilities = n.split(';').filter_map(|x| x.split_once('=')).map(|(a, b)| (a.trim().to_string(), b.trim().parse().unwrap_or(100))).collect();
                next = Some((w, "carvariations: plates".into()));
            }
            ui.label(RichText::new("name=percent; ...").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
        });
    });
    if let Some((w, label)) = next {
        let mut cv2 = cv.clone();
        if cv2.set_variation(idx, &w) {
            commit_file(st, CARVARIATIONS, cv2.to_string(), &label, None);
        }
    }
}

// ------------------------------------------------------------------------- livery preview

/// Render materials whose shader has a livery sampler that reads a sign texture (a licence plate
/// can carry the sheet in its second slot too, but its shader never reads it).
fn livery_materials(st: &State) -> Vec<usize> {
    let Some(s) = st.scene.as_ref() else { return vec![] };
    (0..s.doc_materials.min(s.materials.len())).filter(|&m| s.materials[m].slots.iter().any(|sl| sl.slot == "diffuse2" && sign_number(&sl.name).is_some()) && livery_channel(s, m).is_some()).collect()
}

/// View > Livery on the car: the same preview as the Meta tab's.
pub fn view_menu(st: &mut State, ui: &mut egui::Ui) {
    let signs = doc(st).map(sign_textures).unwrap_or_default();
    if signs.is_empty() || livery_materials(st).is_empty() {
        return;
    }
    let r = crate::menu::sub(ui, "vehicle.livery", "Livery on the car", |ui| {
        let mut pick = None;
        let r = crate::menu::radio(ui, "", st.meta.livery.is_none(), "Off");
        crate::ui_script::probe("menu_livery_off", r.rect);
        if r.clicked() {
            pick = Some(None);
        }
        for (n, _, name) in &signs {
            let r = crate::menu::radio(ui, "", st.meta.livery == Some(*n), format!("Livery {n} ({name})"));
            crate::ui_script::probe(&format!("menu_livery_{n}"), r.rect);
            if r.clicked() {
                pick = Some(Some(*n));
            }
        }
        if let Some(p) = pick {
            set_livery(st, p);
            ui.close();
        }
    });
    crate::ui_script::probe("menu_livery", r.response.rect);
}

fn livery_channel(s: &crate::scene::Scene, m: usize) -> Option<u8> {
    crate::uv_mats::samplers(s, m).into_iter().find(|c| c.role == upfit_mesh::uv::UvRole::Livery).map(|c| c.channel)
}

pub fn set_livery(st: &mut State, n: Option<usize>) {
    st.meta.livery = n;
    // the switch is part of the workspace: the next file opens the same way
    if st.ws.layout.livery != n.is_some() {
        st.ws.layout.livery = n.is_some();
        st.ws.changed = true;
    }
    if let Some(f) = st.meta.livery_for.as_mut() {
        f.2 = n.is_some();
    }
    st.after_doc_change(); // restore document materials
    if n.is_some() {
        apply_livery(st);
    }
}

/// Smaller copies of an RGBA8 picture down to 1 px (box filter), so a sheet seen from afar does
/// not shimmer.
fn mip_chain(w: u32, h: u32, px: Vec<u8>) -> Vec<Vec<u8>> {
    let (mut w, mut h) = (w as usize, h as usize);
    let mut out = vec![px];
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let src = out.last().unwrap();
        let mut dst = Vec::with_capacity(nw * nh * 4);
        for y in 0..nh {
            let (a, b) = ((2 * y).min(h - 1) * w, (2 * y + 1).min(h - 1) * w);
            for x in 0..nw {
                let (c, d) = ((2 * x).min(w - 1), (2 * x + 1).min(w - 1));
                for k in 0..4 {
                    let at = |i: usize| src[i * 4 + k] as u32;
                    dst.push(((at(a + c) + at(a + d) + at(b + c) + at(b + d) + 2) / 4) as u8);
                }
            }
        }
        out.push(dst);
        (w, h) = (nw, nh);
    }
    out
}

fn to_srgb8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5) as u8
}

/// A16B16G16R16 (legacy DDS header, fourcc 36, data at 128): what ZModeler keeps for png-sourced
/// 16-bit liveries. Reduced to at most `max` px by reading only the pixels that stay.
pub(crate) fn decode_wide(dds: &[u8], max: u32) -> Option<(u32, u32, Vec<u8>)> {
    let u = |o: usize| dds.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    if dds.get(0..4)? != b"DDS " || u(84)? != 36 {
        return None;
    }
    let (h, w) = (u(12)? as usize, u(16)? as usize);
    let data = dds.get(128..w.checked_mul(h)?.checked_mul(8)?.checked_add(128)?)?;
    let step = w.max(h).div_ceil(max.max(1) as usize).max(1);
    let (nw, nh) = ((w / step).max(1).min(w), (h / step).max(1).min(h));
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        for x in 0..nw {
            let o = (y * step * w + x * step) * 8;
            // high byte of each 16-bit colour
            out.extend([data[o + 1], data[o + 3], data[o + 5], data[o + 7]]);
        }
    }
    Some((nw as u32, nh as u32, out))
}

/// Decode a DDS to RGBA8 (app decoder; plus A16B16G16R16, the format ZModeler keeps for
/// png-sourced 16-bit liveries), downsampled by an integer step to at most `max` px.
pub(crate) fn decode_rgba8(dds: &[u8], max: u32) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h, px) = match crate::textures::prepare(dds, false) {
        Ok(p) => {
            let mut px = p.mips.into_iter().next()?;
            match p.format {
                eframe::wgpu::TextureFormat::Bgra8UnormSrgb | eframe::wgpu::TextureFormat::Bgra8Unorm => {
                    for c in px.chunks_exact_mut(4) {
                        c.swap(0, 2);
                    }
                }
                eframe::wgpu::TextureFormat::Rgba8UnormSrgb | eframe::wgpu::TextureFormat::Rgba8Unorm => {}
                _ => return None,
            }
            (p.width, p.height, px)
        }
        Err(_) => return decode_wide(dds, max),
    };
    let step = ((w.max(h) + max - 1) / max).max(1);
    if step == 1 {
        return Some((w, h, px));
    }
    let (nw, nh) = (w / step, h / step);
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh {
        for x in 0..nw {
            let o = (((y * step) * w + x * step) * 4) as usize;
            out.extend_from_slice(&px[o..o + 4]);
        }
    }
    Some((nw, nh, out))
}

/// Composite livery N over each sign material's paint colour and point the material at it.
fn apply_livery(st: &mut State) {
    let Some(n) = st.meta.livery else { return };
    let mats = livery_materials(st);
    let Some(s) = st.scene.as_mut() else { return };
    let Some(d) = s.doc.as_ref() else { return };
    let signs = sign_textures(d);
    let Some(&(_, ti, _)) = signs.iter().find(|x| x.0 == n) else {
        st.status = format!("livery {n}: no sign_{n} texture in the project");
        return;
    };
    let Some(dds) = d.textures.get(ti).and_then(|t| t.dds.clone()) else { return };
    let t0 = std::time::Instant::now();
    let sheet_key = (ti, d.textures[ti].name.clone(), dds.len());
    let mut changed = false;
    for m in mats {
        let name = format!("livery_{n}_preview_m{m}");
        // a rebuilt render scene has new textures: a remembered index counts only while the
        // texture there is still this composite
        let known = st.meta.livery_cache.get(&(m, n)).copied().filter(|&(i, _)| s.textures.get(i).is_some_and(|t| t.on_gpu && t.name == name));
        let shown = known.is_some_and(|(i, _)| s.materials[m].diffuse == Some(i));
        let tint = s.materials[m].tint;
        let bits = tint.map(f32::to_bits);
        let idx = match known {
            Some((i, _)) if shown => i,
            Some((i, t)) if t == bits => i,
            _ => {
                if st.meta.livery_sheet.as_ref().is_none_or(|(k, _)| *k != sheet_key) {
                    match decode_rgba8(&dds, 2048) {
                        Some(x) => st.meta.livery_sheet = Some((sheet_key.clone(), x)),
                        None => {
                            st.status = format!("livery {n}: texture format not decodable for the preview");
                            st.meta.livery = None;
                            return;
                        }
                    }
                }
                let (w, h, px) = &st.meta.livery_sheet.as_ref().unwrap().1;
                let base = tint.map(to_srgb8);
                let mut out = Vec::with_capacity(px.len());
                for c in px.chunks_exact(4) {
                    let a = c[3] as u32;
                    let mix = |k: usize| ((base[k] as u32 * (255 - a) + c[k] as u32 * a) / 255) as u8;
                    out.extend_from_slice(&[mix(0), mix(1), mix(2), 255]);
                }
                let mips = mip_chain(*w, *h, out);
                let info = crate::scene::TexInfo {
                    name: name.clone(),
                    width: *w,
                    height: *h,
                    mips: mips.len() as u32,
                    diffuse_use: true,
                    prepared: Some(crate::textures::Prepared { format: eframe::wgpu::TextureFormat::Rgba8UnormSrgb, width: *w, height: *h, mips, path: format!("livery {n} preview composite") }),
                    ..Default::default()
                };
                // another paint colour reuses the texture
                let i = match known {
                    Some((i, _)) => {
                        s.textures[i] = info;
                        i
                    }
                    None => {
                        s.textures.push(info);
                        s.textures.len() - 1
                    }
                };
                st.renderer.upload_texture(s, i);
                st.meta.livery_cache.insert((m, n), (i, bits));
                changed = true;
                i
            }
        };
        if s.materials[m].diffuse != Some(idx) {
            s.materials[m].diffuse = Some(idx);
            s.materials[m].tint = [1.0; 3];
            s.materials[m].on_uv2 = livery_channel(s, m) == Some(1);
            changed = true;
        }
    }
    if changed {
        st.renderer.rebuild_materials(s);
        st.viewport_dirty = true;
        st.draws_dirty = true;
        st.meta.livery_ms = st.meta.livery_ms.max(t0.elapsed().as_secs_f64() * 1000.0);
    }
}

/// The car's own textures, the preview picture on every livery material, and the content of the
/// sheet it was made from.
pub fn texture_dump(st: &State) -> String {
    use std::hash::{Hash, Hasher};
    let names: Vec<String> = doc(st).map(|d| d.textures.iter().filter(|t| t.dds.is_some()).map(|t| t.name.clone()).collect()).unwrap_or_default();
    let worn: Vec<String> = livery_materials(st)
        .into_iter()
        .filter_map(|m| {
            let s = st.scene.as_ref()?;
            let t = s.textures.get(s.materials[m].diffuse?)?;
            Some(format!("{} gpu {}", t.name, t.on_gpu))
        })
        .collect();
    let sheet = st.meta.livery_sheet.as_ref().map(|((_, name, _), (w, h, px))| {
        let mut x = std::collections::hash_map::DefaultHasher::new();
        px.hash(&mut x);
        format!("{name} {w}x{h} content {:016x}", x.finish())
    });
    format!("texdump: {} own [{}] | livery {:?} on {} [{}] from {}", names.len(), names.join(" "), st.meta.livery, worn.len(), worn.join("; "), sheet.unwrap_or_else(|| "-".into()))
}

/// Livery the car wears by default: the lowest numbered sheet a material reads.
fn default_livery(st: &State) -> Option<usize> {
    let s = st.scene.as_ref()?;
    let have: Vec<usize> = sign_textures(s.doc.as_ref()?).into_iter().map(|x| x.0).collect();
    livery_materials(st).iter().flat_map(|&m| s.materials[m].slots.iter()).filter(|sl| sl.slot == "diffuse2").filter_map(|sl| sign_number(&sl.name)).filter(|n| have.contains(n)).min()
}

/// Per frame: a newly opened file gets the workspace's default, a workspace change follows the
/// switch, and document changes that rebuild the materials get the preview back.
pub fn tick(st: &mut State) {
    let want = st.ws.layout.livery;
    let now = st.scene.as_ref().map(|s| (s.path.clone(), s.load_ms.to_bits(), want));
    if now.is_some() && st.meta.livery_for != now {
        let new_file = !matches!((&st.meta.livery_for, &now), (Some(a), Some(b)) if a.0 == b.0 && a.1 == b.1);
        if new_file {
            st.meta.livery_cache.clear();
            st.meta.livery_sheet = None;
        }
        // --livery N names the sheet for the first file
        let named = new_file && st.meta.livery_for.is_none() && st.args.livery.is_some();
        st.meta.livery_for = now;
        if !named {
            let pick = if want { default_livery(st) } else { None };
            if st.meta.livery != pick && !(want && !new_file && st.meta.livery.is_some()) {
                st.meta.livery = pick;
                if pick.is_none() {
                    st.after_doc_change();
                }
            }
        }
    }
    keep_livery(st);
}

/// Put the preview back when a document change rebuilt the materials (also right after the
/// change, so the car never blinks to plain paint).
pub fn keep_livery(st: &mut State) {
    if let Some(n) = st.meta.livery {
        let mats = livery_materials(st);
        let stale = st.scene.as_ref().is_some_and(|s| {
            mats.iter().any(|&m| !st.meta.livery_cache.get(&(m, n)).is_some_and(|&(i, _)| s.materials[m].diffuse == Some(i) && s.textures.get(i).is_some_and(|t| t.on_gpu && t.name == format!("livery_{n}_preview_m{m}"))))
        });
        if stale {
            apply_livery(st);
        }
    }
}

// --------------------------------------------------------------------------------- handling

fn handling_ui(st: &mut State, ui: &mut egui::Ui, set: &BTreeMap<String, String>) {
    let Ok(h) = HandlingMeta::parse(&set[HANDLING]) else {
        ui.colored_label(RED(), "handling.meta does not parse");
        return;
    };
    let police = HandlingMeta::parse(&handling::police_template("police")).ok();
    let mut change: Option<(String, String)> = None;
    let mut copy: Option<String> = None;
    section(ui, "Copy from vanilla");
    card(ui, |ui| match upfit_meta::vanilla::handling_library() {
        None => {
            ui.label(RichText::new("Copying from other cars of the game is not available here. The values of the police car are built in.").size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
        }
        Some(lib) => {
            ui.horizontal(|ui| {
                let names = lib.names();
                egui::ComboBox::from_id_salt("meta_vh").width(160.0).height(360.0).selected_text(if st.meta.vanilla_pick.is_empty() { "vanilla car…" } else { &st.meta.vanilla_pick }).show_ui(ui, |ui| {
                    for n in &names {
                        if ui.selectable_label(&st.meta.vanilla_pick == n, n).clicked() {
                            st.meta.vanilla_pick = n.clone();
                        }
                    }
                });
                ui.checkbox(&mut st.meta.copy_sub, "with SubHandlingData");
                if ui.add_enabled(!st.meta.vanilla_pick.is_empty(), egui::Button::new("Copy values")).on_hover_text("Every value except handlingName (one undo step)").clicked() {
                    copy = Some(st.meta.vanilla_pick.clone());
                }
                ui.label(RichText::new(format!("{} vanilla entries", names.len())).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            });
        }
    });
    let mut groups: Vec<&str> = vec![];
    for s in handling::FIELDS {
        if !groups.contains(&s.group) {
            groups.push(s.group);
        }
    }
    for g in groups {
        section(ui, &g.to_uppercase());
        card(ui, |ui| {
            egui::Grid::new(("meta_h", g)).num_columns(3).spacing([10.0, 3.0]).show(ui, |ui| {
                for s in handling::FIELDS.iter().filter(|s| s.group == g) {
                    let Some(cur) = h.get(0, s.name) else { continue };
                    crate::ui_script::shown(&format!("meta {}", s.name), &cur);
                    ui.label(RichText::new(s.name).size(crate::theme::pt(11.0)).color(TEXT_DIM())).on_hover_text(s.help);
                    match s.kind {
                        Kind::Num => {
                            if let Some(n) = num_commit(ui, ui.scope_id().with(("meta_hn", s.name)), &cur, !cur.contains('.')) {
                                change = Some((s.name.into(), n));
                            }
                        }
                        Kind::Vec3 => {
                            ui.horizontal(|ui| {
                                let parts: Vec<String> = cur.split_whitespace().map(str::to_string).collect();
                                for k in 0..3 {
                                    let p = parts.get(k).cloned().unwrap_or_default();
                                    if let Some(n) = num_commit(ui, ui.scope_id().with(("meta_hv", s.name, k)), &p, false) {
                                        let mut q = parts.clone();
                                        q.resize(3, "0.000000".into());
                                        q[k] = n;
                                        change = Some((s.name.into(), q.join(" ")));
                                    }
                                }
                            });
                        }
                        Kind::Complex => {
                            let types = h.sub_handling_types(0).join(", ");
                            ui.label(RichText::new(types).size(crate::theme::pt(11.0)).color(TEXT_FAINT())).on_hover_text(cur.clone());
                        }
                        _ => {
                            if let Some(n) = text_commit(ui, ui.scope_id().with(("meta_ht", s.name)), &cur, 160.0) {
                                change = Some((s.name.into(), n));
                            }
                        }
                    }
                    // vanilla police default + reset
                    let pv = police.as_ref().and_then(|p| p.get(0, s.name)).filter(|_| s.name != "handlingName" && s.kind != Kind::Complex);
                    match pv {
                        Some(pv) if pv != cur => {
                            if ui.add(egui::Button::new(RichText::new(format!("↺ {pv}")).size(crate::theme::pt(10.5)).color(TEXT_FAINT())).frame(false)).on_hover_text("vanilla police value - click to reset").clicked() {
                                change = Some((s.name.into(), pv));
                            }
                        }
                        Some(_) => {
                            ui.label(RichText::new("= police").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
                        }
                        None => {
                            ui.label("");
                        }
                    }
                    ui.end_row();
                }
            });
        });
    }
    if let Some((f, val)) = change {
        let mut h2 = h.clone();
        if h2.set(0, &f, &val) {
            commit_file(st, HANDLING, h2.to_string(), &format!("handling.meta: {f}"), None);
        }
    }
    if let Some(src) = copy {
        if let Some(lib) = upfit_meta::vanilla::handling_library() {
            if let Some(i) = lib.find(&src) {
                let mut h2 = h.clone();
                let n = h2.copy_from(0, lib.items()[i], st.meta.copy_sub);
                commit_file(st, HANDLING, h2.to_string(), &format!("Copy handling from vanilla {src} ({n} values)"), None);
            }
        }
    }
}

// ----------------------------------------------------------------------------------- extras

#[derive(Clone, Debug)]
pub struct ExtraBone {
    pub n: u32,
    pub node: usize,
    pub name: String,
    pub flags_text: String,
}

/// `extra_N` bones/helpers of the document (no LOD mesh names), sorted by number.
pub fn extra_bones(d: &upfit_scene::Scene) -> Vec<ExtraBone> {
    let mut v: Vec<ExtraBone> = d
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(i, nd)| {
            let n = vehicles::extra_index(&nd.name)?;
            Some(ExtraBone { n, node: i, name: nd.name.clone(), flags_text: upfit_scene::edit_rig::prop(nd, PROP_EXTRA_FLAGS).unwrap_or("").to_string() })
        })
        .collect();
    v.sort_by_key(|e| (e.n, e.node));
    v.dedup_by_key(|e| e.n);
    v
}

/// Viewport preview: hide the render nodes of extras that are off.
pub fn apply_extras_preview(st: &mut State) {
    let Some(d) = doc(st) else { return };
    let bones = extra_bones(d);
    let Some(s) = st.scene.as_ref() else { return };
    let mut changed = false;
    for b in &bones {
        let on = st.meta.extras_on.get(&b.n).copied().unwrap_or(true);
        for (i, nd) in s.nodes.iter().enumerate() {
            if nd.name.eq_ignore_ascii_case(&b.name) && i < st.hidden.len() && st.hidden[i] == on {
                st.hidden[i] = !on;
                changed = true;
            }
        }
    }
    if changed {
        st.recompute_masks();
    }
}

/// Vertices per extralight ID (14..17) on light-ID shaders, cached per document state.
fn extralight_counts(st: &mut State) -> [usize; 4] {
    let key = (st.history.undo_depth(), st.history.redo_depth(), doc(st).map(|d| d.nodes.len()).unwrap_or(0));
    if let Some((k, c)) = st.meta.light_cache {
        if k == key {
            return c;
        }
    }
    let mut c = [0usize; 4];
    if let Some(d) = doc(st) {
        for node in 0..d.nodes.len() {
            if d.nodes[node].mesh.is_none() {
                continue;
            }
            let idv = crate::vertex_paint::id_vertices(d, node);
            if !idv.iter().any(|x| *x) {
                continue;
            }
            let eff = crate::vertex_paint::effective(d, node);
            for (v, col) in eff.iter().enumerate() {
                if idv.get(v).copied().unwrap_or(false) && (14..=17).contains(&col[3]) {
                    c[(col[3] - 14) as usize] += 1;
                }
            }
        }
    }
    st.meta.light_cache = Some((key, c));
    c
}

fn extras_ui(st: &mut State, ui: &mut egui::Ui, set: &BTreeMap<String, String>) {
    let Some(d) = doc(st) else { return };
    let bones = extra_bones(d);
    let light_bones: Vec<bool> = (1..=4).map(|k| d.nodes.iter().any(|n| n.name.eq_ignore_ascii_case(&format!("extralight_{k}")))).collect();
    let bad_10 = d.nodes.iter().any(|n| n.name.eq_ignore_ascii_case("extra_10"));
    let Ok(vm) = VehiclesMeta::parse(&set[VEHICLES]) else { return };
    let cur_flags = vm.flags(0);
    let mut prop_edit: Option<(usize, String)> = None;
    let mut preview_changed = false;
    section(ui, &format!("Extras in the rig ({})", bones.len()));
    card(ui, |ui| {
        if bones.is_empty() {
            ui.label(RichText::new("No extra_N bones in the rig (extra_1..extra_12, extra_ten for 10).").color(TEXT_FAINT()));
        }
        if bad_10 {
            ui.label(RichText::new("extra_10 found: vanilla spells extra 10 'extra_ten' (rename it in the Rig tab)").size(crate::theme::pt(11.0)).color(ORANGE()));
        }
        egui::Grid::new("meta_extras").num_columns(6).spacing([10.0, 4.0]).show(ui, |ui| {
            for h in ["extra", "bone", "preview", "spawn", "strong", "rare"] {
                ui.label(RichText::new(h).size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            }
            ui.end_row();
            for b in &bones {
                let (spec, unknown) = vehicles::parse_extra_flags(b.n, &b.flags_text);
                ui.label(RichText::new(format!("EXTRA_{}", b.n)).monospace().color(TEXT()));
                ui.label(RichText::new(&b.name).monospace().size(crate::theme::pt(11.0)).color(TEXT_DIM())).on_hover_text(if unknown.is_empty() { format!("upfit.extra_flags = {:?}", b.flags_text) } else { format!("unknown words in upfit.extra_flags: {}", unknown.join(", ")) });
                let mut on = st.meta.extras_on.get(&b.n).copied().unwrap_or(true);
                let lbl = if on { "on" } else { "off" };
                if ui.checkbox(&mut on, lbl).on_hover_text("Shows or hides this extra in the views only").changed() {
                    st.meta.extras_on.insert(b.n, on);
                    preview_changed = true;
                }
                let mut s2 = spec.clone();
                egui::ComboBox::from_id_salt(("meta_xm", b.n)).width(90.0).selected_text(match spec.mode {
                    ExtraMode::Random => "random",
                    ExtraMode::Required => "always on",
                    ExtraMode::Script => "script only",
                }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut s2.mode, ExtraMode::Random, "random").on_hover_text("the game rolls it at spawn");
                    ui.selectable_value(&mut s2.mode, ExtraMode::Required, "always on").on_hover_text("requiredExtras EXTRA_n");
                    ui.selectable_value(&mut s2.mode, ExtraMode::Script, "script only").on_hover_text("FLAG_EXTRAS_SCRIPT when every extra is script-only");
                });
                ui.checkbox(&mut s2.strong, "");
                ui.checkbox(&mut s2.rare, "");
                if s2 != spec {
                    let mut text = vehicles::format_extra_flags(&s2);
                    if !unknown.is_empty() {
                        text = [text, unknown.join(", ")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
                    }
                    prop_edit = Some((b.node, text));
                }
                ui.end_row();
            }
        });
        if !bones.is_empty() {
            ui.horizontal(|ui| {
                if ui.small_button("all on").clicked() {
                    for b in &bones {
                        st.meta.extras_on.insert(b.n, true);
                    }
                    preview_changed = true;
                }
                if ui.small_button("all off").clicked() {
                    for b in &bones {
                        st.meta.extras_on.insert(b.n, false);
                    }
                    preview_changed = true;
                }
            });
        }
    });
    // ---- plan
    let mut plan = ExtrasPlan {
        extras: bones.iter().map(|b| vehicles::parse_extra_flags(b.n, &b.flags_text).0).collect(),
        require_one: st.meta.require_one.unwrap_or_else(|| cur_flags.iter().any(|f| f == "FLAG_EXTRAS_REQUIRE")),
        all: cur_flags.iter().any(|f| f == "FLAG_EXTRAS_ALL"),
        only_break_when_destroyed: cur_flags.iter().any(|f| f == "FLAG_EXTRAS_ONLY_BREAK_WHEN_DESTROYED"),
    };
    let mut apply = false;
    section(ui, "Generated vehicles.meta");
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let mut r1 = plan.require_one;
            if ui.checkbox(&mut r1, "at least one extra on").on_hover_text(vehicles::flag_doc("FLAG_EXTRAS_REQUIRE").unwrap()).changed() {
                st.meta.require_one = Some(r1);
            }
            plan.require_one = r1;
            ui.checkbox(&mut plan.all, "all on").on_hover_text(vehicles::flag_doc("FLAG_EXTRAS_ALL").unwrap());
            ui.checkbox(&mut plan.only_break_when_destroyed, "only break when destroyed");
        });
        let out = plan.generate();
        let cur_extra: Vec<&String> = cur_flags.iter().filter(|f| vehicles::EXTRA_FLAGS.contains(&f.as_str())).collect();
        let cur_req = vm.get(0, "requiredExtras").unwrap_or_default();
        egui::Grid::new("meta_xg").num_columns(3).spacing([10.0, 3.0]).show(ui, |ui| {
            ui.label(RichText::new("").size(crate::theme::pt(10.5)));
            ui.label(RichText::new("now").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            ui.label(RichText::new("planned").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
            ui.end_row();
            ui.label(RichText::new("flags").color(TEXT_DIM()));
            ui.label(RichText::new(cur_extra.iter().map(|s| s.trim_start_matches("FLAG_")).collect::<Vec<_>>().join(" ")).monospace().size(crate::theme::pt(11.0)));
            ui.label(RichText::new(out.flags.iter().map(|s| s.trim_start_matches("FLAG_")).collect::<Vec<_>>().join(" ")).monospace().size(crate::theme::pt(11.0)).color(crate::theme::LINK()));
            ui.end_row();
            ui.label(RichText::new("requiredExtras").color(TEXT_DIM()));
            ui.label(RichText::new(&cur_req).monospace().size(crate::theme::pt(11.0)));
            ui.label(RichText::new(out.required.join(" ")).monospace().size(crate::theme::pt(11.0)).color(crate::theme::LINK()));
            ui.end_row();
        });
        for n in &out.notes {
            ui.label(RichText::new(format!("note: {n}")).size(crate::theme::pt(11.0)).color(ORANGE()));
        }
        ui.label(RichText::new("carvariations.meta has no per-extra probability (vanilla neither): extras are only these flags + requiredExtras.").size(crate::theme::pt(10.5)).color(TEXT_FAINT()));
        let mut tmp = vm.clone();
        let differs = plan.apply(&mut tmp, 0);
        if ui.add_enabled(differs, egui::Button::new(RichText::new("Apply to vehicles.meta").color(crate::theme::MAIN_TEXT())).fill(ACCENT())).clicked() {
            apply = true;
        }
        if !differs {
            chip(ui, "IN SYNC", GREEN());
        }
    });
    // ---- extralights
    section(ui, "Extralights (light IDs 14-17)");
    let counts = extralight_counts(st);
    card(ui, |ui| {
        egui::Grid::new("meta_xl").num_columns(4).spacing([10.0, 3.0]).show(ui, |ui| {
            for k in 0..4 {
                ui.label(RichText::new(format!("extralight_{}", k + 1)).monospace());
                ui.label(RichText::new(format!("ID {}", 14 + k)).color(TEXT_DIM()));
                chip(ui, if light_bones[k] { "bone ✓" } else { "no bone" }, if light_bones[k] { GREEN() } else { TEXT_FAINT() });
                let c = counts[k];
                ui.label(RichText::new(format!("{c} lightsemissive vertices")).size(crate::theme::pt(11.0)).color(if c > 0 { TEXT() } else { TEXT_FAINT() }))
                    .on_hover_text("Vertices of light-ID shaders (vehicle_lightsemissive / dash) whose effective Colour0 alpha is this ID: they light up with the extralight (Vertex Paint > A light-ID to paint them)");
                ui.end_row();
            }
        });
        if light_bones.iter().any(|b| *b) && counts.iter().all(|c| *c == 0) {
            ui.label(RichText::new("extralight bones exist but no vertex carries IDs 14-17: nothing will glow").size(crate::theme::pt(11.0)).color(ORANGE()));
        }
    });
    if preview_changed {
        apply_extras_preview(st);
    }
    if let Some((node, text)) = prop_edit {
        let d = doc(st).unwrap();
        let from = upfit_scene::edit_rig::prop(&d.nodes[node], PROP_EXTRA_FLAGS).map(str::to_string);
        let to = (!text.is_empty()).then_some(text);
        if from != to {
            st.apply_edit(SceneEdit::SetNodeProp { node, key: PROP_EXTRA_FLAGS.into(), from, to }, None);
        }
    }
    if apply {
        let mut v2 = vm.clone();
        if plan.apply(&mut v2, 0) {
            commit_file(st, VEHICLES, v2.to_string(), "Extras -> vehicles.meta", None);
        }
    }
}

// -------------------------------------------------------------------------------------- xml

fn xml_ui(st: &mut State, ui: &mut egui::Ui, set: &BTreeMap<String, String>) {
    let files = [VEHICLES, CARVARIATIONS, HANDLING];
    ui.horizontal(|ui| {
        for (i, f) in files.iter().enumerate() {
            if ui.selectable_label(st.meta.xml_file == i, *f).clicked() {
                st.meta.xml_file = i;
            }
        }
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(set[files[st.meta.xml_file.min(2)]].clone());
        }
    });
    let f = files[st.meta.xml_file.min(2)];
    let mut t = set[f].clone();
    let dialect = upfit_meta::carvariations::check_meta_arrays(&t);
    match dialect {
        Ok(()) => chip(ui, "GAME .meta DIALECT OK", GREEN()),
        Err(e) => chip(ui, &e, RED()),
    };
    ui.add(egui::TextEdit::multiline(&mut t).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).interactive(false));
}

// ---------------------------------------------------------------------------------- automation

/// `--meta-section`, `--livery N`, `--extras on=1,3`, `--meta-set field=value` (vehicles.meta).
pub fn apply_cli(st: &mut State) {
    let a = st.args.clone();
    if let Some(s) = a.meta_section.as_deref().and_then(Section::parse) {
        st.meta.section = s;
    }
    for kv in &a.meta_set {
        if let Some((k, v)) = kv.split_once('=') {
            if let Some((set, _)) = current(st) {
                let mut vm = VehiclesMeta::parse(&set[VEHICLES]).unwrap();
                if k == "modelName" {
                    let next = template::rename(&set, v);
                    commit_set(st, &next, &format!("Rename model to {v}"), None);
                } else if vm.set(0, k, v) {
                    commit_file(st, VEHICLES, vm.to_string(), &format!("vehicles.meta: {k}"), None);
                }
                println!("meta: {k} = {v}");
            }
        }
    }
    if let Some(n) = a.livery {
        let signs = doc(st).map(sign_textures).unwrap_or_default();
        let pick = signs.iter().map(|s| s.0).find(|&x| x == n).or_else(|| signs.last().map(|s| s.0));
        if pick != Some(n) {
            println!("meta: livery {n} not in the project (sign textures: {:?}); showing {pick:?}", signs.iter().map(|s| s.0).collect::<Vec<_>>());
        }
        set_livery(st, pick);
        println!("meta: livery preview {:?} on {} material(s)", st.meta.livery, livery_materials(st).len());
    }
    if let Some(spec) = a.extras.as_deref() {
        let on: Vec<u32> = spec.trim_start_matches("on=").split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if let Some(d) = doc(st) {
            for b in extra_bones(d) {
                st.meta.extras_on.insert(b.n, on.contains(&b.n));
            }
        }
        apply_extras_preview(st);
        println!("meta: extras preview on = {on:?} ({:?})", st.meta.extras_on);
    }
    if a.meta_section.is_some() || a.livery.is_some() || a.extras.is_some() {
        st.props_tab_request = Some(crate::app::Tab::Meta);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_id_without_a_setting_means() {
        assert!(id_note(true, 113, false).contains("copy of the police siren setting"), "what data_texts writes");
        assert_eq!(id_note(true, 7, false), "the game's own setting");
        assert_eq!(id_note(true, 200, true), "from the car's own carcols.meta");
        assert_eq!((id_note(false, 1, false), id_note(false, 0, false)), ("the game's own setting", "the game's own setting"));
    }

    /// What the Meta tab says about a missing setting is what a package does.
    #[test]
    fn a_deleted_setting_is_called_deleted() {
        use upfit_export::own_metas::{PROP_CARCOLS, PROP_CARCOLS_SHOWN};
        let mut siren = upfit_meta::carcols::vanilla_presets().0.into_iter().find(|s| s.id == 13).unwrap();
        siren.id = 200;
        let own = upfit_meta::carcols::package_carcols(Some(&siren), None, upfit_meta::carcols::PackageIds { siren: 200, light: 1 }, None);
        let cv = upfit_meta::carvariations::police_template("a", 200);
        let scene = |props: &[(&str, &str)]| upfit_scene::Scene { props: props.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Default::default() };
        let siren_of = |d: &upfit_scene::Scene| {
            let mut o = upfit_export::package::PackageOptions::new("unused", "a");
            o.apply_scene_props(&d.props);
            CarVariationsMeta::parse(&o.metadata[CARVARIATIONS]).unwrap().variation(0).unwrap().siren_settings
        };
        let base = [(PROP_CARCOLS, own.as_str()), ("upfit.meta.carvariations", cv.as_str())];
        let deleted = scene(&[base[0], base[1], (PROP_CARCOLS_SHOWN, "siren")]);
        assert_eq!((deleted_setting(&deleted, true, 200), siren_of(&deleted)), (true, 0));
        assert!(!deleted_setting(&deleted, true, 7), "the car points at another one now");
        assert!(!deleted_setting(&deleted, false, 200));
        let no_record = scene(&base);
        assert_eq!((deleted_setting(&no_record, true, 200), siren_of(&no_record)), (false, 200));
    }

    #[test]
    fn livery_and_section_names() {
        assert_eq!(sign_number("car_sign_1.png"), Some(1));
        assert_eq!(sign_number("C:/x/Car_SIGN_12.dds"), Some(12));
        assert_eq!(sign_number("car_plastic.png"), None);
        assert_eq!(Section::parse("extras"), Some(Section::Extras));
        let (w, h, px) = decode_rgba8(&[], 8).map(|x| x).unwrap_or((0, 0, vec![]));
        assert_eq!((w, h, px.len()), (0, 0, 0));
    }

    #[test]
    fn extra_bones_from_doc() {
        let mut d = upfit_scene::Scene::default();
        for n in ["extra_1", "extra_1_L0", "extra_ten", "extralight_1", "extra_10"] {
            d.add_node(upfit_scene::Node::new(n, upfit_scene::NodeKind::Dummy), None);
        }
        let b: Vec<(u32, String)> = extra_bones(&d).into_iter().map(|e| (e.n, e.name)).collect();
        assert_eq!(b, vec![(1, "extra_1".to_string()), (10, "extra_ten".to_string())]);
    }
}
