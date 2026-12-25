//! The rows of the scene tree.
//!
//! A ZModeler file keeps its nodes in scene layers: `Layer N` > `#Root_N` > the vehicle's own
//! nodes. Upfit keeps both in the document (export, rig, kits and the round trip rely on them),
//! but ZModeler's own browser starts at the vehicle, and so does ours: the *frame* nodes (layers
//! and their root nodes) are not drawn unless `Layout::scene_layers` is on. Display only: nothing
//! here changes the document.

use std::collections::HashSet;

use upfit_scene::NodeKind;

use crate::app::State;
use crate::scene::Scene;

/// `#Root_N`: the root node ZModeler makes for each layer.
pub fn root_name(n: &str) -> bool {
    n.strip_prefix("#Root_").is_some_and(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()))
}

/// Node `i` is a layer or a layer's root node, not a part of the vehicle.
pub fn is_frame(s: &Scene, i: usize) -> bool {
    let Some(n) = s.nodes.get(i) else { return false };
    n.kind == "Layer" || n.kind == "Group" && root_name(&n.name) && n.parent.is_some_and(|p| s.nodes[p].kind == "Layer")
}

/// [`is_frame`] on the document.
pub fn is_frame_doc(d: &upfit_scene::Scene, i: usize) -> bool {
    let Some(n) = d.nodes.get(i) else { return false };
    n.kind == NodeKind::Layer || n.kind == NodeKind::Group && root_name(&n.name) && n.parent.is_some_and(|p| d.nodes[p].kind == NodeKind::Layer)
}

/// Which nodes the tree leaves out: the frame nodes unless `layers`, and unless `lods` the levels
/// of detail: the L0-L4 slots of a compound, and a mesh named `..._L1` to `_L4`
/// whose own L0 is listed next to it. A level nothing else stands for stays listed.
pub fn left_out(s: &Scene, layers: bool, lods: bool) -> Vec<bool> {
    use crate::scene::LodTag;
    let base = |n: &str| {
        let n = n.trim();
        let cut = LodTag::from_name(n).is_some_and(|t| matches!(t, LodTag::L(_)));
        if cut { n[..n.len() - 3].to_lowercase() } else { n.to_lowercase() }
    };
    let slot = |i: usize| s.nodes[i].parent.is_some_and(|p| s.nodes[p].kind == "Compound") && s.nodes[i].lod_mask.is_some();
    let stands: HashSet<(Option<usize>, String)> = if lods {
        HashSet::new()
    } else {
        (0..s.nodes.len()).filter(|&i| s.nodes[i].has_mesh && matches!(s.nodes[i].lod, None | Some(LodTag::L(0)))).map(|i| (s.nodes[i].parent, base(&s.nodes[i].name))).collect()
    };
    (0..s.nodes.len())
        .map(|i| {
            let n = &s.nodes[i];
            let level = !lods
                && match n.lod {
                    Some(LodTag::L(_)) if slot(i) => true,
                    Some(LodTag::L(k)) if k > 0 => stands.contains(&(n.parent, base(&n.name))),
                    _ => false,
                };
            level || !layers && is_frame(s, i)
        })
        .collect()
}

/// The row that stands for node `i`: itself, its compound, or the L0 next to it.
pub fn row_of(s: &Scene, out: &[bool], i: usize) -> usize {
    if !out.get(i).copied().unwrap_or(false) || is_frame(s, i) {
        return i;
    }
    let Some(p) = s.nodes[i].parent else { return i };
    if s.nodes[p].kind == "Compound" {
        return p;
    }
    let name = |k: usize| s.nodes[k].name.trim().to_lowercase();
    let me = name(i);
    let base = me[..me.len().saturating_sub(3)].to_string();
    s.nodes[p].children.iter().copied().find(|&k| !out[k] && s.nodes[k].has_mesh && (name(k) == base || name(k).strip_suffix("l0").is_some_and(|b| b.trim_end_matches(['_', ' ']) == base))).unwrap_or(i)
}

/// The rows of the tree, top to bottom: (node, depth). The children of a node that is left out
/// ([`left_out`]) take its place, in order, whether or not it is expanded.
pub fn rows(s: &Scene, expanded: &HashSet<usize>, filter: &str, out_nodes: &[bool]) -> Vec<(usize, usize)> {
    let filter = filter.to_lowercase();
    let frame = |i: usize| out_nodes.get(i).copied().unwrap_or(false);
    let mut keep = vec![filter.is_empty(); s.nodes.len()];
    if !filter.is_empty() {
        for (i, n) in s.nodes.iter().enumerate() {
            if !frame(i) && n.name.to_lowercase().contains(&filter) {
                let mut p = Some(i);
                while let Some(k) = p {
                    keep[k] = true;
                    p = s.nodes[k].parent;
                }
            }
        }
    }
    let mut out = vec![];
    let mut stack: Vec<(usize, usize)> = s.roots.iter().rev().map(|r| (*r, 0)).collect();
    while let Some((i, depth)) = stack.pop() {
        if !keep[i] {
            continue;
        }
        let hidden = frame(i);
        if !hidden {
            out.push((i, depth));
        }
        if hidden || expanded.contains(&i) || !filter.is_empty() {
            let d = if hidden { depth } else { depth + 1 };
            stack.extend(s.nodes[i].children.iter().rev().map(|c| (*c, d)));
        }
    }
    out
}

/// Parent of `i` as the tree shows it (`None` = top level).
pub fn shown_parent(s: &Scene, i: usize, layers: bool) -> Option<usize> {
    s.nodes.get(i)?.parent.filter(|&p| layers || !is_frame(s, p))
}

/// The document node a top-level part hangs under: the frame node `node` is in already, else that
/// of the first layer that holds something, else of the first layer. `None` = the document has no
/// layers.
pub fn top_parent(d: &upfit_scene::Scene, node: Option<usize>) -> Option<usize> {
    let mut p = node.and_then(|n| d.nodes.get(n)?.parent);
    while let Some(k) = p {
        if is_frame_doc(d, k) {
            return Some(k);
        }
        p = d.nodes[k].parent;
    }
    let inner = |l: usize| d.nodes[l].children.iter().copied().find(|&c| is_frame_doc(d, c)).unwrap_or(l);
    let layers = || d.roots.iter().copied().filter(|&r| d.nodes[r].kind == NodeKind::Layer);
    layers().map(inner).find(|&f| !d.nodes[f].children.is_empty()).or_else(|| layers().map(inner).next())
}

/// A frame node is called "top level" wherever a parent is named.
pub fn parent_text(d: &upfit_scene::Scene, i: usize) -> String {
    if is_frame_doc(d, i) { "top level".into() } else { d.nodes[i].name.clone() }
}

/// What the hidden layer rows would have told: parts in more than one layer, or a layer switched
/// off (`off` = eye closed or disabled).
pub fn hint(s: &Scene, off: impl Fn(usize) -> bool) -> Option<String> {
    let holds = |r: usize| {
        let c = &s.nodes[r].children;
        c.iter().any(|&k| !is_frame(s, k) || !s.nodes[k].children.is_empty())
    };
    let used: Vec<usize> = s.roots.iter().copied().filter(|&r| s.nodes[r].kind == "Layer" && holds(r)).collect();
    let is_off = |r: usize| off(r) || s.nodes[r].children.iter().any(|&k| is_frame(s, k) && off(k));
    let n = used.iter().filter(|&&r| is_off(r)).count();
    match (used.len(), n) {
        (0 | 1, 0) => None,
        (1, _) => Some("The scene layer of these parts is switched off".into()),
        (k, 0) => Some(format!("Parts are spread over {k} scene layers")),
        (k, n) => Some(format!("Parts are spread over {k} scene layers, {n} switched off")),
    }
}

/// View > Show scene layers (kept in the workspace).
pub fn show_layers(st: &mut State, on: bool) {
    st.ws.layout.scene_layers = on;
    st.ws.changed = true;
    let gone = |i: usize| !on && st.scene.as_ref().is_some_and(|s| is_frame(s, i));
    if st.selected.is_some_and(gone) || st.selection.nodes.iter().any(|&i| gone(i)) {
        // a row that is no longer listed does not stay selected
        let keep: Vec<usize> = st.selection.nodes.iter().copied().filter(|&i| !gone(i)).collect();
        let sel = st.selected.filter(|&i| !gone(i));
        st.selection.nodes = keep;
        st.select(sel, false);
        st.selection_changed();
    }
    st.status = if on { "Scene tree: scene layers listed" } else { "Scene tree: the vehicle's own nodes only" }.into();
}

/// `treedump`: "tree: N rows of M nodes (K layer nodes hidden) | <depth>:<kind>:<name>, ..."
pub fn dump(st: &State) -> String {
    let Some(s) = st.scene.as_ref() else { return "tree: no scene".into() };
    let on = st.ws.layout.scene_layers;
    let r = rows(s, &st.expanded, &st.filter, &left_out(s, on, st.ws.layout.lod_rows));
    let hidden = if on { 0 } else { (0..s.nodes.len()).filter(|&i| is_frame(s, i)).count() };
    let list: Vec<String> = r.iter().take(60).map(|(i, d)| format!("{d}:{}:{}", s.nodes[*i].kind, s.nodes[*i].name)).collect();
    let sel = st.selected.and_then(|i| s.nodes.get(i)).map(|n| format!("{} under {}", n.name, n.parent.map_or("-", |p| &s.nodes[p].name))).unwrap_or("-".into());
    format!("tree: {} rows of {} nodes ({hidden} layer nodes not listed) | roots {} | selected {sel} | {}", r.len(), s.nodes.len(), s.roots.len(), list.join(", "))
}


/// Icon of a node in the tree: what the part is for the game, else what kind of node it is.
pub fn kind_icon(n: &crate::scene::Node) -> &'static str {
    let name = n.name.to_ascii_lowercase();
    let number = |p: &str| name.strip_prefix(p).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    if n.lod == Some(crate::scene::LodTag::Col) || name.contains("[col]") {
        "tree.collision"
    } else if number("siren") {
        "tree.siren"
    } else if number("extra_") {
        "tree.extra"
    } else if ["headlight", "taillight", "brakelight", "indicator", "reversinglight", "extralight"].iter().any(|p| name.starts_with(p)) {
        "tree.light"
    } else if n.has_mesh {
        "tree.mesh"
    } else if n.kind == "Compound" {
        "tree.compound"
    } else {
        "tree.dummy"
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use upfit_scene::{edit_rig, Node};

    fn render(d: upfit_scene::Scene) -> Scene {
        crate::scene::from_scene(std::path::Path::new("t.z3d"), d, false, &mut vec![], &|_, _| {}).unwrap()
    }

    /// Layer 0 (empty), Layer 1: car > chassis > door, Options > wheel; `more` = also spare in Layer 2.
    fn doc(more: bool) -> upfit_scene::Scene {
        let mut d = upfit_scene::Scene::default();
        for k in 0..3 {
            let l = d.add_node(Node::new(format!("Layer {k}"), NodeKind::Layer), None);
            d.add_node(Node::new(format!("#Root_{k}"), NodeKind::Group), Some(l));
        }
        let car = d.add_node(Node::new("car", NodeKind::Group), Some(3));
        let ch = d.add_node(Node::new("chassis", NodeKind::Dummy), Some(car));
        d.add_node(Node::new("door", NodeKind::Dummy), Some(ch));
        let o = d.add_node(Node::new("Options", NodeKind::Group), Some(3));
        d.add_node(Node::new("wheel", NodeKind::Dummy), Some(o));
        if more {
            d.add_node(Node::new("spare", NodeKind::Dummy), Some(5));
        }
        d
    }

    fn names(s: &Scene, r: &[(usize, usize)]) -> Vec<String> {
        r.iter().map(|(i, d)| format!("{d} {}", s.nodes[*i].name)).collect()
    }

    fn rows(s: &Scene, open: &HashSet<usize>, filter: &str, layers: bool) -> Vec<(usize, usize)> {
        super::rows(s, open, filter, &left_out(s, layers, true))
    }

    #[test]
    fn levels_of_detail_are_left_out_unless_nothing_stands_for_them() {
        use upfit_scene::{LodSlot, Mesh};
        let mut d = upfit_scene::Scene::default();
        let car = d.add_node(Node::new("car", NodeKind::Dummy), None);
        let mut mesh = |d: &mut upfit_scene::Scene, name: &str, p: usize, mask: Option<u32>| {
            let mut n = Node::new(name, NodeKind::Mesh);
            n.mesh = Some(d.meshes.len());
            n.lod = mask.map(LodSlot::from_mask);
            d.meshes.push(Mesh::default());
            d.add_node(n, Some(p))
        };
        let c = d.add_node(Node::new("bonnet", NodeKind::Compound), Some(car));
        let l0 = mesh(&mut d, "bonnet L0", c, Some(1));
        let l2 = mesh(&mut d, "bonnet L2", c, Some(4));
        mesh(&mut d, "badge", car, None);
        let b1 = mesh(&mut d, "badge_L1", car, None);
        let g0 = mesh(&mut d, "grille L0", car, None);
        let g3 = mesh(&mut d, "grille L3", car, None);
        mesh(&mut d, "alone_L4", car, None);
        let s = render(d);
        let open: HashSet<usize> = (0..s.nodes.len()).collect();
        let out = left_out(&s, false, false);
        assert_eq!(names(&s, &super::rows(&s, &open, "", &out)), ["0 car", "1 bonnet", "1 badge", "1 grille L0", "1 alone_L4"]);
        assert_eq!(rows(&s, &open, "", false).len(), s.nodes.len());
        // a level picked in a view lights the row that stands for it
        assert_eq!((row_of(&s, &out, l0), row_of(&s, &out, l2), row_of(&s, &out, g3)), (c, c, g0));
        assert_eq!(s.nodes[row_of(&s, &out, b1)].name, "badge");
    }

    #[test]
    fn layers_hidden_their_children_are_the_top_rows_in_order() {
        let s = render(doc(true));
        let none = HashSet::new();
        assert_eq!(names(&s, &rows(&s, &none, "", false)), ["0 car", "0 Options", "0 spare"]);
        assert_eq!(names(&s, &rows(&s, &none, "", true)), ["0 Layer 0", "0 Layer 1", "0 Layer 2"]);
        let open: HashSet<usize> = (0..s.nodes.len()).collect();
        assert_eq!(names(&s, &rows(&s, &open, "", false)), ["0 car", "1 chassis", "2 door", "0 Options", "1 wheel", "0 spare"]);
        assert_eq!(rows(&s, &open, "", true).len(), s.nodes.len());
        assert_eq!(rows(&s, &open, "", false).len(), s.nodes.len() - 6);
    }

    #[test]
    fn the_filter_never_finds_a_hidden_layer() {
        let s = render(doc(false));
        let none = HashSet::new();
        assert_eq!(names(&s, &rows(&s, &none, "DOOR", false)), ["0 car", "1 chassis", "2 door"]);
        assert!(rows(&s, &none, "layer", false).is_empty());
        assert!(rows(&s, &none, "root", false).is_empty());
        assert_eq!(names(&s, &rows(&s, &none, "layer 1", true)), ["0 Layer 1"]);
    }

    /// Only the pair layer > `#Root_N` is a frame: a part with such a name, or an imported car's
    /// own group right under a layer, stays.
    #[test]
    fn parts_are_never_taken_for_layers() {
        let mut d = upfit_scene::Scene::default();
        let l = d.add_node(Node::new("Layer 0", NodeKind::Layer), None);
        let car = d.add_node(Node::new("police", NodeKind::Group), Some(l));
        d.add_node(Node::new("#Root_1", NodeKind::Group), Some(car));
        d.add_node(Node::new("Layer 7", NodeKind::Dummy), Some(l));
        let s = render(d);
        assert_eq!(names(&s, &rows(&s, &(0..4).collect(), "", false)), ["0 police", "1 #Root_1", "0 Layer 7"]);
        let mut no_layers = upfit_scene::Scene::default();
        no_layers.add_node(Node::new("a", NodeKind::Dummy), None);
        assert_eq!(top_parent(&no_layers, None), None);
        assert_eq!(rows(&render(no_layers), &HashSet::new(), "", false), [(0, 0)]);
    }

    #[test]
    fn a_part_moved_to_the_top_level_stays_in_a_layer() {
        let mut d = doc(true);
        let at = |d: &upfit_scene::Scene, n: &str| d.nodes.iter().position(|x| x.name == n).unwrap();
        let door = at(&d, "door");
        // its own layer, not the first one
        assert_eq!(top_parent(&d, Some(door)), Some(3));
        assert_eq!(top_parent(&d, Some(at(&d, "spare"))), Some(5));
        // a new part: the first layer that holds something
        assert_eq!(top_parent(&d, None), Some(3));
        let before = d.clone();
        let e = edit_rig::reparent_keep_world(&d, door, top_parent(&d, Some(door))).unwrap();
        e.apply(&mut d).unwrap();
        assert_eq!(d.roots, before.roots);
        assert_eq!(d.nodes[door].parent, Some(3));
        let s = render(d.clone());
        assert_eq!(names(&s, &rows(&s, &HashSet::new(), "", false)), ["0 car", "0 Options", "0 door", "0 spare"]);
        assert_eq!(shown_parent(&s, door, false), None);
        assert_eq!(shown_parent(&s, door, true), Some(3));
        assert_eq!(parent_text(&d, 3), "top level");
        // only empty layers: the first one
        let mut e = doc(false);
        e.nodes[3].children.clear();
        assert_eq!(top_parent(&e, None), Some(1));
    }

    #[test]
    fn a_hint_only_when_the_layers_say_something() {
        let one = render(doc(false));
        assert_eq!(hint(&one, |_| false), None);
        assert_eq!(hint(&one, |i| i == 0), None, "an empty layer switched off hides nothing");
        assert!(hint(&one, |i| i == 2).unwrap().contains("switched off"));
        let two = render(doc(true));
        assert_eq!(hint(&two, |_| false).unwrap(), "Parts are spread over 2 scene layers");
        assert_eq!(hint(&two, |i| i == 5).unwrap(), "Parts are spread over 2 scene layers, 1 switched off");
    }

    /// A complete car: its root and `Options`, as ZModeler's browser shows it.
    #[test]
    fn sample_car_starts_at_the_vehicle() {
        let Some(p) = crate::samples::file("car.z3d") else { return };
        let s = crate::scene::load_z3d(&p, false, &|_, _| {}).unwrap();
        assert_eq!(names(&s, &rows(&s, &HashSet::new(), "", false)), [format!("0 {}", crate::samples::name("car.root")), "0 Options".into()]);
        let all: HashSet<usize> = (0..s.nodes.len()).collect();
        let r = rows(&s, &all, "", false);
        assert_eq!(r.len(), s.nodes.len() - 8, "4 layers and their 4 root nodes");
        assert!(r.iter().all(|(i, _)| s.nodes[*i].kind != "Layer"));
        assert_eq!(hint(&s, |_| false), None);
    }
}
