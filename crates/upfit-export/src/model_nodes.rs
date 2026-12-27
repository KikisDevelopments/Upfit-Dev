//! Which nodes of a scene are the vehicle.
//!
//! * The car's own `chassis` is the root, wherever it is in the tree.
//! * Layers, groups and the empty dummies above the chassis (ZModeler's `<name>_hi`) only hold
//!   parts. Whatever else is in them, or has no parent at all, is a top-level part: it is fixed to
//!   the chassis, in its place in the world.
//! * `Options` (ZModeler's alternative parts) is skipped.
//! * A scene without a chassis: the content of each root node, and a part that has no root node
//!   above it itself. A single dummy with children is unwrapped.
//! * A top-level part without geometry and without a name the game knows is not exported; it is
//!   named in `warnings`.

use upfit_rage::validate::rig::{palette, role};
use upfit_scene::{Node, NodeKind, Scene};

use crate::rig::bone_name;

#[derive(Clone, Debug, Default)]
pub struct ModelNodes {
    /// The car's own chassis; None = the scene has none.
    pub chassis: Option<usize>,
    /// The other top-level parts, in scene order. One of them can hold the chassis: a walk of it
    /// leaves that subtree out.
    pub parts: Vec<usize>,
    pub notes: Vec<String>,
    /// Top-level parts that are not exported, by name.
    pub warnings: Vec<String>,
}

fn is_options(n: &Node) -> bool {
    n.name.trim().eq_ignore_ascii_case("options")
}

fn is_frame(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Layer | NodeKind::Group)
}

fn is_col(n: &Node) -> bool {
    n.name.to_ascii_lowercase().contains("[col]")
}

/// A child of a compound that is one of its slots (detail level, properties, collision).
fn is_slot(s: &Scene, i: usize) -> bool {
    s.nodes[i].lod.is_some() && s.nodes[i].parent.is_some_and(|p| s.nodes[p].kind == NodeKind::Compound)
}

fn has_mesh(s: &Scene, i: usize) -> bool {
    s.nodes[i].mesh.is_some() || s.nodes[i].children.iter().any(|&c| has_mesh(s, c))
}

/// The node or something below it is a bone the game looks for by its name.
fn has_known_bone(s: &Scene, i: usize) -> bool {
    let n = &s.nodes[i];
    let known = |name: &str| palette().get(name).is_some() || matches!(role(name), "siren" | "siren_glass" | "extra" | "misc" | "light");
    (!is_frame(n) && !is_slot(s, i) && !is_col(n) && known(&bone_name(n))) || n.children.iter().any(|&c| has_known_bone(s, c))
}

/// The first bone called `chassis`, in scene order.
fn find_chassis(s: &Scene) -> Option<usize> {
    let mut todo: Vec<usize> = s.roots.iter().rev().copied().collect();
    while let Some(i) = todo.pop() {
        let n = &s.nodes[i];
        if is_options(n) || is_col(n) || is_slot(s, i) || crate::kits::is_mod_root(n) {
            continue;
        }
        if !is_frame(n) && bone_name(n) == "chassis" {
            return Some(i);
        }
        todo.extend(n.children.iter().rev());
    }
    None
}

impl ModelNodes {
    pub fn of(s: &Scene) -> ModelNodes {
        let mut m = ModelNodes { chassis: find_chassis(s), ..Default::default() };
        match m.chassis {
            Some(c) => m.around(s, c),
            None => m.without_chassis(s),
        }
        m
    }

    /// The chassis and the other top-level parts.
    pub fn all(&self) -> Vec<usize> {
        self.chassis.iter().chain(&self.parts).copied().collect()
    }

    fn skipped(&mut self, n: &Node) {
        self.notes.push(format!("skipped ZModeler alternatives dummy '{}'", n.name));
    }

    /// Everything that is not in the chassis.
    fn around(&mut self, s: &Scene, chassis: usize) {
        let mut above = vec![];
        let mut p = s.nodes[chassis].parent;
        while let Some(i) = p {
            above.push(i);
            p = s.nodes[i].parent;
        }
        let mut dummies = vec![];
        // (node, it is in a model dummy: all of that is the car)
        let mut todo: Vec<(usize, bool)> = s.roots.iter().rev().map(|&r| (r, false)).collect();
        while let Some((i, inside)) = todo.pop() {
            let n = &s.nodes[i];
            if i == chassis {
                continue;
            }
            if !inside && is_options(n) {
                self.skipped(n);
                continue;
            }
            let model_dummy = above.contains(&i) && n.kind == NodeKind::Dummy;
            if is_frame(n) || model_dummy {
                if model_dummy {
                    dummies.push(format!("model root dummy '{}'", n.name));
                }
                todo.extend(n.children.iter().rev().map(|&c| (c, inside || model_dummy)));
            } else if inside || above.contains(&i) {
                self.parts.push(i);
            } else {
                self.part(s, i);
            }
        }
        self.notes.extend(dummies);
    }

    /// A top-level part: exported when it has geometry or a bone the game knows, else named.
    fn part(&mut self, s: &Scene, i: usize) {
        if has_mesh(s, i) || has_known_bone(s, i) {
            self.parts.push(i);
        } else {
            self.warnings.push(format!("'{}' at the top level is not exported: it has no geometry, and the game knows no part of that name. Put it under a part of the car if you need it", s.nodes[i].name));
        }
    }

    fn without_chassis(&mut self, s: &Scene) {
        let mut tops = vec![];
        for &r in &s.roots {
            let inner: Vec<usize> = if s.nodes[r].kind == NodeKind::Layer { s.nodes[r].children.clone() } else { vec![r] };
            for g in inner {
                // a part that stands where a file has its root node
                if matches!(s.nodes[g].kind, NodeKind::Compound | NodeKind::Mesh) {
                    tops.push(g);
                    continue;
                }
                for &c in &s.nodes[g].children {
                    if is_options(&s.nodes[c]) {
                        self.skipped(&s.nodes[c]);
                    } else {
                        tops.push(c);
                    }
                }
            }
        }
        let solid: Vec<usize> = tops.iter().copied().filter(|&c| has_mesh(s, c)).collect();
        let dummy = match solid[..] {
            [d] if s.nodes[d].kind == NodeKind::Dummy && !s.nodes[d].children.is_empty() => Some(d),
            _ => None,
        };
        for c in tops {
            if dummy == Some(c) {
                self.notes.push(format!("model root dummy '{}'", s.nodes[c].name));
                self.parts.extend(&s.nodes[c].children);
            } else {
                self.part(s, c);
            }
        }
    }
}
