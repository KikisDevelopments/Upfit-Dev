//! Command icons and the tool tips of the commands.
//!
//! The SVGs are embedded by `build.rs`. An icon is drawn once per physical pixel size as a white
//! alpha mask and tinted when painted, so every theme colours it like text. It is placed on whole
//! screen pixels: a mask that is resampled looks blurred at 16 px.

use std::cell::RefCell;
use std::collections::HashMap;

use eframe::egui::{self, Color32, FontId, Pos2, Rect, Response, RichText, Sense, Vec2};

use crate::theme::{self, ORANGE, STRONG, TEXT, TEXT_DIM};

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

/// Icons that never stand without their name: what they mean is not clear enough alone.
pub const UNCLEAR: &[&str] = &["view.user", "addon.els", "vehicle.fivem_pack"];

/// Icons of the set that Upfit has no place for yet.
#[cfg(test)]
pub const UNUSED: &[&str] = &[
    "navigation_orbit.svg",
    "navigation_pan.svg",
    "navigation_zoom.svg",
    "scene_hierarchy.svg",
    "scene_structure.svg",
    "status_fixed.svg",
    "tree_l0.svg",
    "tree_l1.svg",
    "tree_l2.svg",
    "tree_l3.svg",
    "tree_l4.svg",
    "vehicle_facing.svg",
    "vehicle_hinge.svg",
    "vehicle_library_part.svg",
    "vehicle_light_bar.svg",
    "vehicle_livery.svg",
    "vehicle_model_lock.svg",
    "vehicle_siren_number.svg",
    "vehicle_sliding_joint.svg",
    "vehicle_texture_sheet.svg",
    "vehicle_uv_channel.svg",
    "vehicle_wizard.svg",
];

/// Workspace setting "Toolbar labels".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Labels {
    /// the tool column and the view headers show icons only (as in ZModeler and Blender), every
    /// other place icon and text
    Icons,
    Both,
    Text,
}

impl Labels {
    pub const ALL: [(Labels, &'static str, &'static str); 3] = [(Labels::Icons, "icons", "Icons only"), (Labels::Both, "both", "Icons and text"), (Labels::Text, "text", "Text only")];
    pub fn parse(s: &str) -> Labels {
        Self::ALL.iter().find(|x| x.1 == s).map(|x| x.0).unwrap_or(Labels::Both)
    }
    pub fn icons(self) -> bool {
        self != Labels::Text
    }
    /// May this command's button in a tool column or view header drop its name?
    pub fn bare(self, id: &str) -> bool {
        self == Labels::Icons && has(id) && !UNCLEAR.contains(&id)
    }
}

/// Commands the icon manifest does not know: (command, manifest id whose picture it takes). The cross
/// with a dot in the middle looks like a dummy in the views; "To dummy" keeps the tree's diamond.
const ALIAS: &[(&str, &str)] = &[("create.dummy", "pivot.helper"), ("tools.verify_files", "panel.preflight"), ("tools.verify_export", "vehicle.package"), ("object.mirror", "mesh.mirror"), ("siren.bpm", "panel.sirens"), ("light.brightness", "tree.light"), ("door.wizard", "panel.rig"), ("livery.template", "uv.edit"), ("siren.colours", "panel.sirens"), ("siren.rotators", "panel.sirens"), ("siren.dvi", "panel.sirens"), ("lights.preview", "tree.light"), ("file.batch", "vehicle.package"), ("file.merge", "file.import")];

pub fn file(id: &str) -> Option<usize> {
    let id = ALIAS.iter().find(|a| a.0 == id).map_or(id, |a| a.1);
    IDS.binary_search_by(|x| x.0.cmp(id)).ok().map(|i| IDS[i].1)
}

pub fn has(id: &str) -> bool {
    file(id).is_some()
}

/// Coverage of icon `f` in a `px` x `px` picture.
fn mask(f: usize, px: u32) -> Option<Vec<u8>> {
    let svg = FILES[f].1.replace("currentColor", "#fff");
    let tree = resvg::usvg::Tree::from_str(&svg, &Default::default()).ok()?;
    let mut map = resvg::tiny_skia::Pixmap::new(px, px)?;
    let k = px as f32 / tree.size().width();
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut map.as_mut());
    Some(map.pixels().iter().map(|p| p.alpha()).collect())
}

thread_local! {
    static TEXTURES: RefCell<HashMap<(usize, u32), egui::TextureHandle>> = RefCell::new(HashMap::new());
}

/// Paint the icon of `id`, `pt` points large, around `centre`. False when it has none.
pub fn paint(p: &egui::Painter, id: &str, centre: Pos2, pt: f32, col: Color32) -> bool {
    let Some(f) = file(id) else { return false };
    let ctx = p.ctx();
    let ppp = ctx.pixels_per_point();
    let px = (pt * ppp).round().max(8.0) as u32;
    let tex = TEXTURES.with(|t| {
        t.borrow_mut()
            .entry((f, px))
            .or_insert_with(|| {
                let a = mask(f, px).unwrap_or_else(|| vec![0; (px * px) as usize]);
                let img = egui::ColorImage::new([px as usize; 2], a.into_iter().map(|a| Color32::from_rgba_premultiplied(a, a, a, a)).collect());
                ctx.load_texture(format!("icon {} {px}", FILES[f].0), img, egui::TextureOptions::NEAREST)
            })
            .id()
    });
    let size = px as f32 / ppp;
    let min = (centre - Vec2::splat(size * 0.5)).to_vec2() * ppp;
    let r = Rect::from_min_size(Pos2::new(min.x.round() / ppp, min.y.round() / ppp), Vec2::splat(size));
    p.image(tex, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), col);
    crate::ui_script::probe(&format!("icon_{}", id.replace('.', "_")), r);
    true
}

/// An icon as a widget of its own (beside a label or a list). Nothing when `id` has none.
pub fn show(ui: &mut egui::Ui, id: &str, pt: f32, col: Color32) {
    if has(id) {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(pt), Sense::hover());
        paint(ui.painter(), id, r.center(), pt, col);
    }
}

/// Small command button of the bars and view headers.
pub struct Button<'a> {
    pub id: &'a str,
    pub text: &'a str,
    pub labels: Labels,
    /// the place may leave the name out (tool column, view header)
    pub strip: bool,
    pub on: bool,
    pub enabled: bool,
    pub height: f32,
    pub font: FontId,
    /// colour behind the button while it is off
    pub rest: Color32,
}

impl Button<'_> {
    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let icon = self.labels.icons() && has(self.id);
        let bare = self.strip && self.labels.bare(self.id);
        let col = if self.on {
            STRONG()
        } else if self.enabled {
            TEXT()
        } else {
            theme::OFF_TEXT()
        };
        let g = ui.painter().layout_no_wrap(self.text.to_string(), self.font.clone(), col);
        let pad = if self.height > 20.0 { 14.0 } else { 10.0 };
        // an icon alone keeps the width its name had: the target does not get smaller
        let w = g.size().x + pad + if icon && !bare { 19.0 } else { 0.0 };
        let (r, resp) = ui.allocate_exact_size(Vec2::new(w.max(22.0), self.height), if self.enabled { Sense::click() } else { Sense::hover() });
        let fill = if self.on {
            if theme::depth() && self.id.starts_with("level.") { theme::ACCENT() } else { theme::ON() }
        } else if self.enabled && resp.hovered() {
            theme::BTN_HOVER()
        } else {
            if crate::theme::depth() { Color32::TRANSPARENT } else { self.rest }
        };
        let p = ui.painter();
        p.rect(r, crate::theme::rad(3), fill, egui::Stroke::new(1.0, if self.on && !self.id.starts_with("level.") { theme::ON_EDGE() } else { Color32::TRANSPARENT }), egui::StrokeKind::Inside);
        if bare {
            paint(p, self.id, r.center(), 16.0, col);
        } else {
            let mut x = r.center().x - g.size().x * 0.5;
            if icon {
                paint(p, self.id, Pos2::new(r.left() + pad * 0.5 + 8.0, r.center().y), 16.0, col);
                x = r.left() + pad * 0.5 + 19.0;
            }
            p.galley(Pos2::new(x, r.center().y - g.size().y * 0.5), g, col);
            crate::ui_script::probe(&format!("label_{}", self.id.replace('.', "_")), r);
        }
        let (text, enabled, on) = (self.text.to_string(), self.enabled, self.on);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, &text));
        resp
    }
}

// ------------------------------------------------------------------------------ tool tips

/// Tool tip on any button: `title` (first line), what it does, and why it cannot run now. The
/// script runner reads the text back (`tipdump`).
pub fn tip_text(r: Response, title: &str, what: &str, why: Option<&str>) -> Response {
    if title.is_empty() && what.is_empty() {
        return r;
    }
    let button = r.rect;
    let body = |ui: &mut egui::Ui| {
        ui.set_max_width(300.0);
        ui.spacing_mut().item_spacing.y = 3.0;
        let mut lines = vec![];
        if !title.is_empty() {
            lines.push(title.to_string());
            ui.label(RichText::new(title).color(STRONG()));
        }
        if !what.is_empty() {
            lines.push(what.to_string());
            ui.label(RichText::new(what).size(crate::theme::pt(11.5)).color(TEXT_DIM()));
        }
        if let Some(w) = why {
            lines.push(format!("Not available: {w}"));
            ui.label(RichText::new(lines.last().unwrap()).size(crate::theme::pt(11.5)).color(ORANGE()));
        }
        crate::ui_script::tip_shown(button, ui.min_rect(), lines.join(" | "));
    };
    if r.enabled() {
        r.on_hover_ui(body)
    } else {
        r.on_disabled_hover_ui(body)
    }
}

/// Tool tip of a command: title and key, its line from the action table, the reason when greyed.
pub fn tip(r: Response, id: &str, why: Option<&str>) -> Response {
    tip_text(r, &crate::keys::hint(id), crate::keys::desc(id), why)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> serde_json::Map<String, serde_json::Value> {
        serde_json::from_str(include_str!("../../../assets/icons/manifest.json")).unwrap()
    }

    #[test]
    fn every_manifest_id_has_its_icon() {
        for (id, v) in manifest() {
            assert_eq!(file(&id).map(|f| FILES[f].0), v["file"].as_str(), "{id}");
        }
        assert_eq!(FILES.len(), 198);
        assert!(!FILES.iter().any(|f| f.0.starts_with("_alt")));
    }

    /// Where an icon can turn up: a command (tool bars, search rows), a panel tab, an add-on card, a
    /// tree row, a finding. The rest is listed in [`UNUSED`].
    #[test]
    fn every_icon_is_used_or_listed() {
        let mut used = std::collections::BTreeSet::new();
        let mut mark = |id: &str| used.extend(file(id));
        crate::keys::ACTIONS.iter().for_each(|a| mark(a.id));
        crate::layout::PANELS.iter().for_each(|p| mark(crate::layout::tab_about(&p.1).0));
        IDS.iter().filter(|x| x.0.starts_with("addon.")).for_each(|x| mark(x.0));
        ["mesh", "compound", "dummy", "collision", "siren", "extra", "light"].iter().for_each(|k| mark(&format!("tree.{k}")));
        ["error", "warning", "info"].iter().for_each(|k| mark(&format!("status.{k}")));
        ["snap.grid", "snap.angle", "snap.vertex", "panel.addon", "vehicle.game_install", "vehicle.fivem_pack"].iter().for_each(|k| mark(k));
        let left: Vec<&str> = (0..FILES.len()).filter(|f| !used.contains(f)).map(|f| FILES[f].0).collect();
        assert_eq!(left, UNUSED);
    }

    #[test]
    fn every_icon_draws_at_every_size() {
        for (f, (name, _)) in FILES.iter().enumerate() {
            for px in [16, 20, 24, 30, 36] {
                let m = mask(f, px).unwrap_or_else(|| panic!("{name}"));
                assert!(m.iter().any(|a| *a > 200), "{name} {px}: no solid pixel");
                let edge = (0..px).flat_map(|i| [i, (px - 1) * px + i, i * px, i * px + px - 1]).any(|i| m[i as usize] > 200);
                assert!(!edge, "{name} {px}: touches the edge");
            }
        }
    }

    #[test]
    fn labels() {
        assert!(Labels::Icons.bare("tool.move") && !Labels::Icons.bare("view.user") && !Labels::Icons.bare("app.exit"));
        assert!(!Labels::Both.bare("tool.move") && !Labels::Text.icons());
        assert_eq!(Labels::parse("nonsense"), Labels::Both);
    }
}
