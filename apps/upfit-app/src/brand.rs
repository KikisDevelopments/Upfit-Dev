//! The brand files (`assets/brand`, used unedited) as pictures in the window and as the
//! window's icon.

use std::cell::RefCell;
use std::collections::HashMap;

use eframe::egui::{self, Color32, Pos2, Rect, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Art {
    /// "upfit" for dark and for light backgrounds
    WordDark,
    WordLight,
    Studio,
    Sirens,
    Check,
    Guard,
    /// the plain mark: Upfit as a whole
    Mark,
}

impl Art {
    fn svg(self) -> &'static str {
        match self {
            Art::WordDark => include_str!("../../../assets/brand/upfit-eurostyle-dark.svg"),
            Art::WordLight => include_str!("../../../assets/brand/upfit-eurostyle-light.svg"),
            Art::Studio => include_str!("../../../assets/brand/upfit-studio-icon.svg"),
            Art::Sirens => include_str!("../../../assets/brand/upfit-sirens-icon.svg"),
            Art::Check => include_str!("../../../assets/brand/upfit-check-icon.svg"),
            Art::Guard => include_str!("../../../assets/brand/upfit-guard-icon.svg"),
            Art::Mark => include_str!("../../../assets/brand/upfit-eurostyle-icon.svg"),
        }
    }
}

/// The picture `px` high.
fn raster(art: Art, px: u32) -> Option<resvg::tiny_skia::Pixmap> {
    let tree = resvg::usvg::Tree::from_str(art.svg(), &Default::default()).ok()?;
    let k = px as f32 / tree.size().height();
    let mut map = resvg::tiny_skia::Pixmap::new((tree.size().width() * k).round().max(1.0) as u32, px)?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut map.as_mut());
    Some(map)
}

thread_local! {
    static TEXTURES: RefCell<HashMap<(Art, u32, bool), egui::TextureHandle>> = RefCell::new(HashMap::new());
}

/// Paint `art`, `height` points high, with its upper left corner at `at`. Returns its place.
pub fn paint(p: &egui::Painter, art: Art, at: Pos2, height: f32) -> Rect {
    paint_as(p, art, at, height, false)
}

/// [`paint`] for a product that cannot be opened: the same picture without colour, faded.
pub fn paint_off(p: &egui::Painter, art: Art, at: Pos2, height: f32) -> Rect {
    paint_as(p, art, at, height, true)
}

fn paint_as(p: &egui::Painter, art: Art, at: Pos2, height: f32, off: bool) -> Rect {
    let ppp = p.ctx().pixels_per_point();
    let px = (height * ppp).round().max(8.0) as u32;
    TEXTURES.with(|t| {
        let mut t = t.borrow_mut();
        let tex = t.entry((art, px, off)).or_insert_with(|| {
            let img = match raster(art, px) {
                Some(m) => egui::ColorImage::new([m.width() as usize, m.height() as usize], m.pixels().iter().map(|c| {
                    let k = ((c.red() as u32 * 30 + c.green() as u32 * 59 + c.blue() as u32 * 11) / 100) as u8;
                    if off { Color32::from_rgba_premultiplied(k, k, k, c.alpha()) } else { Color32::from_rgba_premultiplied(c.red(), c.green(), c.blue(), c.alpha()) }
                }).collect()),
                None => egui::ColorImage::filled([1, 1], Color32::TRANSPARENT),
            };
            p.ctx().load_texture(format!("brand {art:?} {px} {off}"), img, egui::TextureOptions::LINEAR)
        });
        let min = Pos2::new((at.x * ppp).round() / ppp, (at.y * ppp).round() / ppp);
        let r = Rect::from_min_size(min, Vec2::new(tex.resolution()[0] as f32, tex.resolution()[1] as f32) / ppp);
        p.image(tex.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), if off { Color32::from_white_alpha(110) } else { Color32::WHITE });
        r
    })
}

/// For the title bar and the task bar.
pub fn window_icon(art: Art) -> egui::IconData {
    match raster(art, 64) {
        Some(m) => egui::IconData {
            width: m.width(),
            height: m.height(),
            rgba: m.pixels().iter().flat_map(|c| { let c = c.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect(),
        },
        None => egui::IconData::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_brand_picture_draws() {
        for a in [Art::WordDark, Art::WordLight, Art::Studio, Art::Sirens, Art::Check, Art::Guard, Art::Mark] {
            let m = raster(a, 64).unwrap_or_else(|| panic!("{a:?}"));
            assert!(m.pixels().iter().any(|p| p.alpha() == 255), "{a:?} is empty");
            let i = window_icon(a);
            assert_eq!(i.rgba.len(), (i.width * i.height * 4) as usize);
        }
    }
}
