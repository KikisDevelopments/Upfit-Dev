//! Round 204: what the set-up screens and the guides draw with: pictures of the program, the mouse, key caps, and
//! text with bold words and keys in it.

use std::cell::RefCell;
use std::collections::HashMap;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, Stroke, StrokeKind, Vec2};

use crate::keys::Btn;
use crate::theme::{self, ACCENT, BG_RAISED, BORDER, STRONG, TEXT, TEXT_DIM};

pub fn lerp(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

// ------------------------------------------------------------------------------ text

/// `*bold*` and `[key]` in a line of text.
pub fn rich(t: &str, size: f32, col: Color32, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let plain = TextFormat { font_id: FontId::proportional(size), color: col, ..Default::default() };
    let strong = TextFormat { font_id: FontId::new(size, theme::bold()), color: STRONG(), ..Default::default() };
    let key = TextFormat { font_id: FontId::new(size - 1.0, theme::medium()), background: theme::BTN_HOVER(), background_margin: Margin::symmetric(5, 0), ..strong.clone() };
    let mut rest = t;
    while let Some(i) = rest.find(['*', '[']) {
        let (end, f) = if rest[i..].starts_with('*') { ('*', &strong) } else { (']', &key) };
        let Some(n) = rest[i + 1..].find(end) else { break };
        job.append(&rest[..i], 0.0, plain.clone());
        job.append(&rest[i + 1..i + 1 + n], 0.0, f.clone());
        rest = &rest[i + n + 2..];
    }
    job.append(rest, 0.0, plain);
    job
}

// ------------------------------------------------------------------------------ pictures

/// Pictures of the program itself, taken from it (`scripts/ui/setup_pictures_204.sh`) with the game's stock cruiser.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pic {
    Welcome,
    Upfit,
    Zmodeler,
    Blender,
    Sirens,
    Check,
}

impl Pic {
    fn file(self) -> &'static [u8] {
        match self {
            Pic::Welcome => include_bytes!("../assets/setup/welcome.jpg"),
            Pic::Upfit => include_bytes!("../assets/setup/upfit.jpg"),
            Pic::Zmodeler => include_bytes!("../assets/setup/zmodeler.jpg"),
            Pic::Blender => include_bytes!("../assets/setup/blender.jpg"),
            Pic::Sirens => include_bytes!("../assets/setup/sirens.jpg"),
            Pic::Check => include_bytes!("../assets/setup/check.jpg"),
        }
    }
}

/// Parts of a picture, as fractions.
pub const WHOLE: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(1.0, 1.0) };
/// the car in `Blender`
pub const CAR: Rect = Rect { min: Pos2::new(0.14, 0.16), max: Pos2::new(0.72, 0.82) };
/// the pattern grid in `Sirens`, the findings in `Check`
pub const GRID: Rect = WHOLE;
pub const LIST: Rect = WHOLE;

type Shown = (egui::TextureHandle, Vec2);

thread_local! {
    static TEXTURES: RefCell<HashMap<(Pic, u32), Option<Shown>>> = RefCell::new(HashMap::new());
}

/// `part` of the picture, filling `r` without being stretched. It is scaled once to the pixels it takes, so the small
/// print of a window does not flicker.
pub fn picture(ui: &egui::Ui, pic: Pic, r: Rect, part: Rect, round: u8) {
    if !r.is_positive() {
        return;
    }
    let ppp = ui.ctx().pixels_per_point();
    let load = |px: u32| {
        let img = image::load_from_memory(pic.file()).ok()?.to_rgb8();
        let px = px.min(img.width());
        let size = [px, (img.height() as f32 * px as f32 / img.width() as f32).round().max(1.0) as u32];
        let img = if px == img.width() { img } else { image::imageops::resize(&img, size[0], size[1], image::imageops::FilterType::CatmullRom) };
        let (w, h) = img.dimensions();
        let tex = ui.ctx().load_texture(format!("setup {pic:?} {px}"), egui::ColorImage::from_rgb([w as usize, h as usize], img.as_raw()), egui::TextureOptions::LINEAR);
        Some((tex, Vec2::new(w as f32, h as f32)))
    };
    // the shape of the picture decides how much of `part` is seen
    let native = TEXTURES.with(|t| t.borrow_mut().entry((pic, 0)).or_insert_with(|| {
        let (w, h) = image::ImageReader::new(std::io::Cursor::new(pic.file())).with_guessed_format().ok()?.into_dimensions().ok()?;
        let tex = ui.ctx().load_texture("setup size", egui::ColorImage::filled([1, 1], Color32::BLACK), egui::TextureOptions::LINEAR);
        Some((tex, Vec2::new(w as f32, h as f32)))
    }).as_ref().map(|x| x.1));
    let Some(native) = native else { return };
    let have = part.size() * native;
    let k = (r.width() / have.x).max(r.height() / have.y);
    let seen = r.size() / (native * k);
    let uv = Rect::from_center_size(part.center(), seen);
    // in steps, so that a window being resized does not make a picture for every width
    let px = ((native.x * k * ppp / 32.0).ceil() * 32.0) as u32;
    let tex = TEXTURES.with(|t| t.borrow_mut().entry((pic, px)).or_insert_with(|| load(px)).as_ref().map(|x| x.0.id()));
    if let Some(id) = tex {
        ui.painter().add(egui::epaint::RectShape::filled(r, CornerRadius::same(round), Color32::WHITE).with_texture(id, uv));
    }
}

// ------------------------------------------------------------------------------ drawn things

pub fn raised(p: &egui::Painter, r: Rect) {
    let f = theme::raised();
    p.add(f.shadow.as_shape(r, f.corner_radius));
    p.rect(r, f.corner_radius, BG_RAISED(), f.stroke, StrokeKind::Inside);
    theme::lit_edge(p, r);
}

/// Done: a ring with a tick, in the green the program uses for "in order".
pub fn tick(p: &egui::Painter, c: Pos2, radius: f32) {
    let col = theme::fit(Color32::from_rgb(0x4C, 0xC3, 0x6A));
    let k = radius / 12.0;
    p.circle_stroke(c, radius, Stroke::new(1.5, col));
    p.line(vec![c + Vec2::new(-5.0, 0.5) * k, c + Vec2::new(-1.5, 4.0) * k, c + Vec2::new(5.5, -4.0) * k], Stroke::new(2.0, col));
}

/// A key cap with its right edge at `right`.
pub fn cap(p: &egui::Painter, right: Pos2, text: &str) -> Rect {
    let g = p.layout_no_wrap(text.to_string(), FontId::new(theme::pt(11.4), theme::bold()), STRONG());
    let w = (g.size().x + 14.0).max(24.0);
    let r = Rect::from_min_size(Pos2::new((right.x - w).round(), (right.y - 11.0).round()), Vec2::new(w.round(), 22.0));
    p.rect(r, theme::rad(4), theme::BTN(), Stroke::new(1.0, theme::BTN_ACTIVE()), StrokeKind::Inside);
    p.galley(r.center() - g.size() * 0.5, g, STRONG());
    r
}

/// A mouse `h` high with the button to hold filled in.
pub fn mouse(p: &egui::Painter, c: Pos2, h: f32, btn: Btn) {
    let w = h * 0.62;
    let r = Rect::from_center_size(c, Vec2::new(w, h));
    let round = (w * 0.5) as u8;
    let line = Stroke::new(1.5, TEXT_DIM());
    let cut = r.top() + h * 0.42;
    p.rect_filled(r, CornerRadius::same(round), BG_RAISED());
    for (on, a, b, nw, ne) in [(matches!(btn, Btn::Left | Btn::Both), r.left(), c.x, round, 0), (matches!(btn, Btn::Right | Btn::Both), c.x, r.right(), 0, round)] {
        if on {
            p.rect_filled(Rect::from_min_max(Pos2::new(a, r.top()), Pos2::new(b, cut)), CornerRadius { nw, ne, sw: 0, se: 0 }, STRONG());
        }
    }
    p.rect_stroke(r, CornerRadius::same(round), line, StrokeKind::Inside);
    p.hline(r.x_range(), cut, line);
    p.vline(c.x, r.top()..=cut, line);
    let wheel = Rect::from_center_size(Pos2::new(c.x, r.top() + h * 0.22), Vec2::new((w * 0.24).max(6.0), h * 0.22));
    let held = btn == Btn::Middle;
    p.rect(wheel, CornerRadius::same(4), if held { STRONG() } else { BG_RAISED() }, if held { Stroke::new(1.5, BG_RAISED()) } else { line }, StrokeKind::Outside);
}

/// A sheet of paper with the ending of a file on it.
fn sheet(p: &egui::Painter, r: Rect, text: &str, bright: bool) {
    let (edge, col) = if bright { (TEXT_DIM(), STRONG()) } else { (BORDER(), TEXT_DIM()) };
    let c = r.width() * 0.26;
    let line = [r.left_top(), Pos2::new(r.right() - c, r.top()), Pos2::new(r.right(), r.top() + c), r.right_bottom(), r.left_bottom()];
    p.add(egui::Shape::convex_polygon(line.to_vec(), BG_RAISED(), Stroke::new(1.0, edge)));
    p.line(vec![line[1], Pos2::new(line[1].x, line[2].y), line[2]], Stroke::new(1.0, edge));
    p.text(Pos2::new(r.center().x, r.bottom() - r.height() * 0.24), Align2::CENTER_CENTER, text, FontId::new(theme::pt(11.4), theme::bold()), col);
}

/// The files Upfit opens.
pub fn files(p: &egui::Painter, r: Rect) {
    let h = (r.height() * 0.32).min(r.width() * 0.3).min(66.0);
    let s = Vec2::new(h * 0.86, h);
    let gap = h * 0.14;
    let row = |names: &[&str], y: f32, bright: bool| {
        let w = names.len() as f32 * (s.x + gap) - gap;
        for (i, n) in names.iter().enumerate() {
            sheet(p, Rect::from_min_size(Pos2::new(r.center().x - w * 0.5 + i as f32 * (s.x + gap), y), s), n, bright);
        }
    };
    row(&[".z3d", ".yft"], r.center().y - h - gap * 0.5, true);
    row(&[".fbx", ".obj", ".glb"], r.center().y + gap * 0.5, false);
}

/// The file stays, the project is a folder beside it.
pub fn project(p: &egui::Painter, r: Rect) {
    let h = (r.height() * 0.4).min(r.width() * 0.28).min(78.0);
    let (a, b) = (r.center().x - r.width() * 0.22, r.center().x + r.width() * 0.2);
    let y = r.center().y - 8.0;
    sheet(p, Rect::from_center_size(Pos2::new(a, y), Vec2::new(h * 0.86, h)), ".z3d", false);
    let f = Rect::from_center_size(Pos2::new(b, y + h * 0.06), Vec2::new(h * 1.2, h * 0.82));
    let edge = Stroke::new(1.0, TEXT_DIM());
    p.rect(Rect::from_min_size(f.min - Vec2::new(0.0, h * 0.12), Vec2::new(f.width() * 0.42, h * 0.24)), theme::rad(4), theme::BTN_HOVER(), edge, StrokeKind::Inside);
    p.rect(f, theme::rad(4), theme::BTN_HOVER(), edge, StrokeKind::Inside);
    let below = y + h * 0.5 + 8.0;
    p.text(Pos2::new(a, below), Align2::CENTER_TOP, "stays as it is", FontId::proportional(theme::pt(11.0)), TEXT_DIM());
    p.text(Pos2::new(b, below), Align2::CENTER_TOP, "mycar.upfit", FontId::new(theme::pt(11.4), theme::bold()), STRONG());
}

/// The button of the Export tab, and what it makes.
pub fn packages(p: &egui::Painter, r: Rect) {
    let w = (r.width() - 24.0).min(250.0);
    let x = r.center().x - w * 0.5;
    let y = r.center().y - 56.0;
    let g = p.layout_no_wrap("Build package".into(), FontId::proportional(theme::pt(13.0)), theme::MAIN_TEXT());
    let b = Rect::from_min_size(Pos2::new(x, y), Vec2::new(g.size().x + 24.0, 30.0));
    p.rect_filled(b, theme::rad(4), ACCENT());
    p.galley(b.center() - g.size() * 0.5, g, theme::MAIN_TEXT());
    for (i, (icon, name, what)) in [("vehicle.package", "lml/mycar", "single player"), ("vehicle.fivem_pack", "fivem/mycar", "FiveM")].into_iter().enumerate() {
        let l = Rect::from_min_size(Pos2::new(x, y + 38.0 + 38.0 * i as f32), Vec2::new(w, 32.0));
        p.rect(l, theme::rad(4), BG_RAISED(), Stroke::new(1.0, BORDER()), StrokeKind::Inside);
        crate::icons::paint(p, icon, Pos2::new(l.left() + 17.0, l.center().y), 16.0, TEXT_DIM());
        let a = p.text(Pos2::new(l.left() + 33.0, l.center().y), Align2::LEFT_CENTER, name, FontId::proportional(theme::pt(13.0)), TEXT());
        // in a narrow card the name is enough
        let g = p.layout_no_wrap(what.into(), FontId::proportional(theme::pt(11.0)), TEXT_DIM());
        if a.right() + 8.0 + g.size().x < l.right() - 8.0 {
            p.galley(Pos2::new(l.right() - 9.0 - g.size().x, l.center().y - g.size().y * 0.5), g, TEXT_DIM());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bold_words_and_keys_in_a_text() {
        let j = rich("Hold [Alt] and *drag*.", 14.0, Color32::GRAY, 200.0);
        assert_eq!(j.text, "Hold Alt and drag.");
        assert_eq!(j.sections.len(), 5);
        assert_ne!(j.sections[1].format.background, Color32::TRANSPARENT);
        assert_eq!(j.sections[3].format.font_id.family, theme::bold());
        // a star that is not closed is only a star
        assert_eq!(rich("5 * 3", 14.0, Color32::GRAY, 200.0).text, "5 * 3");
        assert_eq!(rich("", 14.0, Color32::GRAY, 200.0).text, "");
    }

    #[test]
    fn every_picture_can_be_read() {
        for p in [Pic::Welcome, Pic::Upfit, Pic::Zmodeler, Pic::Blender, Pic::Sirens, Pic::Check] {
            let i = image::load_from_memory(p.file()).unwrap_or_else(|e| panic!("{p:?}: {e}"));
            assert!(i.width() >= 690, "{p:?} is {} wide", i.width());
            assert!(p.file().len() < 260_000, "{p:?}: {} bytes in the program", p.file().len());
        }
        for part in [WHOLE, CAR, GRID, LIST] {
            assert!(WHOLE.contains_rect(part));
        }
    }
}
