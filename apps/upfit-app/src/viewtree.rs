//! How the views are split, as a tree. One pane, two side by side (`Row`), two on top
//! of each other (`Col`) and ZModeler's "Four panes cross" (`Cross`: both dividers move together)
//! nest freely, so every pane can be split again.

use eframe::egui::{Pos2, Rect};
use serde::{Deserialize, Serialize};

/// Panes a view layout can hold (split panes and floating ones together).
pub const MAX_PANES: usize = 8;
/// A divider's position stays inside this share of its area.
const LO: f32 = 0.12;
const HI: f32 = 0.88;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewTree {
    Pane(usize),
    /// side by side, `a` left with the share `at` of the width
    Row { at: f32, a: Box<ViewTree>, b: Box<ViewTree> },
    /// `a` over `b`
    Col { at: f32, a: Box<ViewTree>, b: Box<ViewTree> },
    /// top left, top right, bottom left, bottom right
    Cross { at: [f32; 2], p: [Box<ViewTree>; 4] },
}

/// A divider that can be dragged: `node` counts the tree's splits in reading order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    pub node: usize,
    /// true: a vertical line (it moves left / right)
    pub vertical: bool,
    pub line: Rect,
    pub area: Rect,
}

/// A pane that floats over the split; `at` = left, top, width, height as shares of the view area.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Float {
    pub pane: usize,
    pub at: [f32; 4],
}

impl Float {
    /// Smallest share of the area a floating view takes.
    const MIN: f32 = 0.15;

    pub fn new(pane: usize) -> Float {
        Float { pane, at: [0.3, 0.25, 0.4, 0.45] }
    }
    /// Inside the area, not smaller than [`Float::MIN`].
    pub fn fit(mut self) -> Float {
        let whole = Float::new(self.pane).at;
        for k in 0..4 {
            if !self.at[k].is_finite() {
                self.at[k] = whole[k];
            }
        }
        for k in 0..2 {
            self.at[k + 2] = self.at[k + 2].clamp(Float::MIN, 1.0);
            self.at[k] = self.at[k].clamp(0.0, 1.0 - self.at[k + 2]);
        }
        self
    }
    pub fn rect(self, area: Rect) -> Rect {
        let [x, y, w, h] = self.at;
        let size = eframe::egui::Vec2::new(w * area.width(), h * area.height());
        Rect::from_min_size(Pos2::new(area.left() + x * area.width(), area.top() + y * area.height()), size)
    }
}

/// Floats of a file that can be shown next to `tree`: known panes, each used once.
pub fn checked_floats(floats: &[Float], tree: &ViewTree) -> Vec<Float> {
    let mut used = tree.panes();
    let mut out = vec![];
    for f in floats {
        if f.pane < MAX_PANES && !used.contains(&f.pane) {
            used.push(f.pane);
            out.push(f.fit());
        }
    }
    out
}

fn leaf(i: usize) -> Box<ViewTree> {
    Box::new(ViewTree::Pane(i))
}

fn cut_x(r: Rect, at: f32, gap: f32) -> (Rect, Rect, Rect) {
    let x = r.left() + r.width() * at;
    (
        Rect::from_min_max(r.min, Pos2::new(x - gap * 0.5, r.bottom())),
        Rect::from_min_max(Pos2::new(x + gap * 0.5, r.top()), r.max),
        Rect::from_min_max(Pos2::new(x - gap * 0.5, r.top()), Pos2::new(x + gap * 0.5, r.bottom())),
    )
}

fn cut_y(r: Rect, at: f32, gap: f32) -> (Rect, Rect, Rect) {
    let y = r.top() + r.height() * at;
    (
        Rect::from_min_max(r.min, Pos2::new(r.right(), y - gap * 0.5)),
        Rect::from_min_max(Pos2::new(r.left(), y + gap * 0.5), r.max),
        Rect::from_min_max(Pos2::new(r.left(), y - gap * 0.5), Pos2::new(r.right(), y + gap * 0.5)),
    )
}

impl ViewTree {
    pub fn row(at: f32, a: usize, b: usize) -> ViewTree {
        ViewTree::Row { at, a: leaf(a), b: leaf(b) }
    }
    pub fn col(at: f32, a: usize, b: usize) -> ViewTree {
        ViewTree::Col { at, a: leaf(a), b: leaf(b) }
    }
    /// The panes 0..3 as a cross (what "four views" always was).
    pub fn cross(at: [f32; 2]) -> ViewTree {
        ViewTree::cross_of(at, [0, 1, 2, 3])
    }
    pub fn cross_of(at: [f32; 2], p: [usize; 4]) -> ViewTree {
        ViewTree::Cross { at, p: p.map(leaf) }
    }

    /// Pane numbers in reading order.
    pub fn panes(&self) -> Vec<usize> {
        match self {
            ViewTree::Pane(i) => vec![*i],
            ViewTree::Row { a, b, .. } | ViewTree::Col { a, b, .. } => [a.panes(), b.panes()].concat(),
            ViewTree::Cross { p, .. } => p.iter().flat_map(|t| t.panes()).collect(),
        }
    }

    /// Every pane's rectangle, and the dividers between them.
    pub fn arrange(&self, area: Rect, gap: f32) -> (Vec<(usize, Rect)>, Vec<Divider>) {
        let (mut rects, mut divs, mut n) = (vec![], vec![], 0);
        self.walk(area, gap, &mut n, &mut rects, &mut divs);
        (rects, divs)
    }

    fn walk(&self, r: Rect, gap: f32, n: &mut usize, rects: &mut Vec<(usize, Rect)>, divs: &mut Vec<Divider>) {
        if let ViewTree::Pane(i) = self {
            rects.push((*i, r));
            return;
        }
        let node = *n;
        *n += 1;
        match self {
            ViewTree::Pane(_) => {}
            ViewTree::Row { at, a, b } => {
                let (ra, rb, line) = cut_x(r, *at, gap);
                divs.push(Divider { node, vertical: true, line, area: r });
                a.walk(ra, gap, n, rects, divs);
                b.walk(rb, gap, n, rects, divs);
            }
            ViewTree::Col { at, a, b } => {
                let (ra, rb, line) = cut_y(r, *at, gap);
                divs.push(Divider { node, vertical: false, line, area: r });
                a.walk(ra, gap, n, rects, divs);
                b.walk(rb, gap, n, rects, divs);
            }
            ViewTree::Cross { at, p } => {
                let (l, rr, v) = cut_x(r, at[0], gap);
                let (_, _, h) = cut_y(r, at[1], gap);
                divs.push(Divider { node, vertical: true, line: v, area: r });
                divs.push(Divider { node, vertical: false, line: h, area: r });
                let ((a, c, _), (b, d, _)) = (cut_y(l, at[1], gap), cut_y(rr, at[1], gap));
                for (t, r) in p.iter().zip([a, b, c, d]) {
                    t.walk(r, gap, n, rects, divs);
                }
            }
        }
    }

    /// Move a divider by a share of its area.
    pub fn drag(&mut self, node: usize, vertical: bool, by: f32) {
        self.each_split(&mut 0, &mut |n, t| {
            if n != node {
                return;
            }
            match t {
                ViewTree::Row { at, .. } | ViewTree::Col { at, .. } => *at = (*at + by).clamp(LO, HI),
                ViewTree::Cross { at, .. } => {
                    let k = usize::from(!vertical);
                    at[k] = (at[k] + by).clamp(LO, HI);
                }
                ViewTree::Pane(_) => {}
            }
        });
    }

    fn each_split(&mut self, n: &mut usize, f: &mut impl FnMut(usize, &mut ViewTree)) {
        if matches!(self, ViewTree::Pane(_)) {
            return;
        }
        let me = *n;
        *n += 1;
        f(me, self);
        match self {
            ViewTree::Pane(_) => {}
            ViewTree::Row { a, b, .. } | ViewTree::Col { a, b, .. } => {
                a.each_split(n, f);
                b.each_split(n, f);
            }
            ViewTree::Cross { p, .. } => p.iter_mut().for_each(|t| t.each_split(n, f)),
        }
    }

    /// Split pane `i` in two halves; `new` gets the right (or lower) one.
    pub fn split(&mut self, i: usize, new: usize, side_by_side: bool) -> bool {
        match self {
            ViewTree::Pane(p) if *p == i => {
                *self = if side_by_side { ViewTree::row(0.5, i, new) } else { ViewTree::col(0.5, i, new) };
                true
            }
            ViewTree::Pane(_) => false,
            ViewTree::Row { a, b, .. } | ViewTree::Col { a, b, .. } => a.split(i, new, side_by_side) || b.split(i, new, side_by_side),
            ViewTree::Cross { p, .. } => p.iter_mut().any(|t| t.split(i, new, side_by_side)),
        }
    }

    /// The tree without pane `i`: its neighbour takes the space. None when nothing is left.
    pub fn without(self, i: usize) -> Option<ViewTree> {
        let two = |a: Option<ViewTree>, b: Option<ViewTree>, mk: &dyn Fn(Box<ViewTree>, Box<ViewTree>) -> ViewTree| match (a, b) {
            (Some(a), Some(b)) => Some(mk(Box::new(a), Box::new(b))),
            (a, b) => a.or(b),
        };
        match self {
            ViewTree::Pane(p) => (p != i).then_some(ViewTree::Pane(p)),
            ViewTree::Row { at, a, b } => two(a.without(i), b.without(i), &|a, b| ViewTree::Row { at, a, b }),
            ViewTree::Col { at, a, b } => two(a.without(i), b.without(i), &|a, b| ViewTree::Col { at, a, b }),
            ViewTree::Cross { at, p } => {
                let q = p.map(|t| t.without(i));
                if q.iter().all(Option::is_some) {
                    return Some(ViewTree::Cross { at, p: q.map(|t| Box::new(t.unwrap())) });
                }
                let [a, b, c, d] = q;
                let row = |a, b| two(a, b, &|a, b| ViewTree::Row { at: at[0], a, b });
                two(row(a, b), row(c, d), &|a, b| ViewTree::Col { at: at[1], a, b })
            }
        }
    }

    /// From a file: numbers in range, every pane once and below [`MAX_PANES`]. None = unusable.
    pub fn checked(mut self) -> Option<ViewTree> {
        let mut p = self.panes();
        p.sort_unstable();
        let n = p.len();
        p.dedup();
        if p.len() != n || p.iter().any(|i| *i >= MAX_PANES) {
            return None;
        }
        let fix = |v: &mut f32| *v = if v.is_finite() { v.clamp(LO, HI) } else { 0.5 };
        self.each_split(&mut 0, &mut |_, t| match t {
            ViewTree::Row { at, .. } | ViewTree::Col { at, .. } => fix(at),
            ViewTree::Cross { at, .. } => at.iter_mut().for_each(fix),
            ViewTree::Pane(_) => {}
        });
        Some(self)
    }

    /// `(0 | 1 / 2 | 3)` for the log: `|` side by side, `/` on top of each other, `+` a cross.
    pub fn text(&self) -> String {
        match self {
            ViewTree::Pane(i) => i.to_string(),
            ViewTree::Row { at, a, b } => format!("({} |{at:.2}| {})", a.text(), b.text()),
            ViewTree::Col { at, a, b } => format!("({} /{at:.2}/ {})", a.text(), b.text()),
            ViewTree::Cross { at, p } => format!("(+{:.2},{:.2} {})", at[0], at[1], p.iter().map(|t| t.text()).collect::<Vec<_>>().join(" ")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Vec2;

    fn area() -> Rect {
        Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(1000.0, 600.0))
    }

    #[test]
    fn cross_shares_both_dividers_and_fills_the_area() {
        let mut t = ViewTree::cross([0.5, 0.5]);
        let (r, d) = t.arrange(area(), 4.0);
        assert_eq!(r.iter().map(|x| x.0).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(d.len(), 2);
        let total: f32 = r.iter().map(|x| x.1.area()).sum();
        assert!((total - 996.0 * 596.0).abs() < 1.0, "{total}");
        t.drag(0, true, 0.1);
        t.drag(0, false, -9.0);
        let (r, _) = t.arrange(area(), 4.0);
        assert!((r[0].1.right() - r[2].1.right()).abs() < 1e-3 && (r[0].1.right() - 698.0).abs() < 1e-2);
        assert!(r[0].1.height() > 60.0, "a divider never closes a pane");
    }

    #[test]
    fn a_pane_splits_and_closes_again() {
        let mut t = ViewTree::cross([0.5, 0.5]);
        assert!(t.split(2, 4, true) && t.split(4, 5, false) && !t.split(7, 6, true));
        assert_eq!(t.panes(), [0, 1, 2, 4, 5, 3]);
        // the splits are numbered in reading order: the cross, the row in it, the column in that
        t.drag(2, false, 0.2);
        assert!(t.text().contains("(4 /0.70/ 5)"), "{}", t.text());
        let t = t.without(5).unwrap().without(4).unwrap();
        assert_eq!(t, ViewTree::cross([0.5, 0.5]));
        let t = t.without(1).unwrap();
        assert_eq!(t.text(), "(0 /0.50/ (2 |0.50| 3))");
        assert_eq!(ViewTree::Pane(3).without(3), None);
    }

    #[test]
    fn damaged_trees_are_refused_or_repaired() {
        assert_eq!(ViewTree::row(0.5, 1, 1).checked(), None);
        assert_eq!(ViewTree::row(0.5, 1, MAX_PANES).checked(), None);
        assert_eq!(ViewTree::row(f32::NAN, 1, 2).checked(), Some(ViewTree::row(0.5, 1, 2)));
        assert_eq!(ViewTree::cross([7.0, 0.5]).checked(), Some(ViewTree::cross([HI, 0.5])));
        let t = ViewTree::cross([0.4, 0.6]);
        assert_eq!(serde_json::from_str::<ViewTree>(&serde_json::to_string(&t).unwrap()).unwrap(), t);
    }

    #[test]
    fn floats_stay_inside_and_never_double_a_pane() {
        let t = ViewTree::cross([0.5, 0.5]);
        let f = |pane, at| Float { pane, at };
        let got = checked_floats(&[f(4, [0.9, -1.0, 0.5, 0.01]), f(2, [0.0; 4]), f(4, [0.1; 4]), f(99, [0.1; 4]), f(5, [f32::NAN, 0.0, 0.3, 0.3])], &t);
        assert_eq!(got, [f(4, [0.5, 0.0, 0.5, 0.15]), f(5, [0.3, 0.0, 0.3, 0.3])]);
        let area = Rect::from_min_max(Pos2::new(100.0, 50.0), Pos2::new(1100.0, 850.0));
        assert!(area.contains_rect(got[0].rect(area)) && area.contains_rect(got[1].rect(area)));
    }
}
