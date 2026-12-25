//! The "Disabled" node flag (ZModeler `Display > Disable`): a disabled node is
//! still DRAWN but cannot be selected or picked in the viewport (so a finished body shell does
//! not get in the way while fitting a lightbar). Stored as node property [`DISABLED_PROP`]
//! (`"1"`), so it is persisted in the project and journaled like any property; exporters
//! ignore it (a disabled part is exported normally).
//!
//! The flag is per node. [`is_disabled_effective`] also honours a disabled ancestor (what the
//! app's picking should use: disabling a group disables its whole subtree without touching
//! every child); [`set_disabled`] with `subtree = true` writes the flag on every node of the
//! subtree explicitly (ZModeler's behaviour on a selection of objects).

use crate::edit::SceneEdit;
use crate::{Node, Scene};

/// Node property holding the flag (`"1"` = disabled; absent / anything else = enabled).
pub const DISABLED_PROP: &str = "upfit.disabled";

/// True when the node itself carries the flag.
pub fn is_disabled(n: &Node) -> bool {
    n.props.iter().any(|(k, v)| k == DISABLED_PROP && v == "1")
}

/// True when the node or any ancestor is disabled (use this for picking).
pub fn is_disabled_effective(scene: &Scene, node: usize) -> bool {
    let mut cur = Some(node);
    while let Some(i) = cur {
        let Some(n) = scene.nodes.get(i) else { return false };
        if is_disabled(n) {
            return true;
        }
        cur = n.parent;
    }
    false
}

/// Every node index whose own flag is set.
pub fn disabled_nodes(scene: &Scene) -> Vec<usize> {
    scene.nodes.iter().enumerate().filter(|(_, n)| is_disabled(n)).map(|(i, _)| i).collect()
}

fn subtree(scene: &Scene, node: usize, out: &mut Vec<usize>) {
    out.push(node);
    for &c in &scene.nodes[node].children {
        subtree(scene, c, out);
    }
}

/// Set (`disabled = true`) or clear the flag on `node` (and with `subtree` on all its
/// descendants) as ONE undo step; `None` when nothing changes or the node does not exist.
///
/// Byte-identical undo: setting writes `"1"` (appending the property when absent: its exact
/// inverse removes the last property); clearing removes the property when it is the node's LAST
/// property (the inverse re-appends it at the same place) and otherwise writes `"0"` (removing
/// a property from the middle would re-add it at the end on undo).
pub fn set_disabled(scene: &Scene, node: usize, disabled: bool, subtree_too: bool) -> Option<SceneEdit> {
    if node >= scene.nodes.len() {
        return None;
    }
    let mut nodes = Vec::new();
    if subtree_too {
        subtree(scene, node, &mut nodes);
    } else {
        nodes.push(node);
    }
    let mut edits = Vec::new();
    for i in nodes {
        let n = &scene.nodes[i];
        let pos = n.props.iter().position(|(k, _)| k == DISABLED_PROP);
        let from = pos.map(|p| n.props[p].1.clone());
        if is_disabled(n) == disabled {
            continue;
        }
        let to = match (disabled, pos) {
            (true, _) => Some("1".to_string()),
            (false, Some(p)) if p + 1 == n.props.len() => None,
            (false, _) => Some("0".to_string()),
        };
        edits.push(SceneEdit::SetNodeProp { node: i, key: DISABLED_PROP.to_string(), from, to });
    }
    let label = format!("{} {}{}", if disabled { "Disable" } else { "Enable" }, scene.nodes[node].name, if subtree_too { " (with children)" } else { "" });
    match edits.len() {
        0 => None,
        _ => Some(SceneEdit::Batch { label, edits }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NodeKind;

    #[test]
    fn set_clear_subtree_exact_undo() {
        let mut s = Scene::default();
        let a = s.add_node(Node::new("a", NodeKind::Dummy), None);
        let mut bn = Node::new("b", NodeKind::Dummy);
        bn.props.push(("x".into(), "1".into()));
        let b = s.add_node(bn, Some(a));
        let c = s.add_node(Node::new("c", NodeKind::Dummy), Some(b));
        let before = format!("{:?}", s.nodes);
        let e = set_disabled(&s, a, true, true).unwrap();
        e.apply(&mut s).unwrap();
        assert!(is_disabled(&s.nodes[a]) && is_disabled(&s.nodes[b]) && is_disabled(&s.nodes[c]));
        assert!(set_disabled(&s, a, true, true).is_none(), "no-op");
        e.invert().apply(&mut s).unwrap();
        assert_eq!(before, format!("{:?}", s.nodes));
        // only the parent: children are effectively disabled
        set_disabled(&s, a, true, false).unwrap().apply(&mut s).unwrap();
        assert!(!is_disabled(&s.nodes[c]) && is_disabled_effective(&s, c));
        // clear with a property after it -> "0"
        s.nodes[a].props.push(("y".into(), "2".into()));
        let snap = format!("{:?}", s.nodes);
        let e = set_disabled(&s, a, false, false).unwrap();
        e.apply(&mut s).unwrap();
        assert!(!is_disabled_effective(&s, c));
        e.invert().apply(&mut s).unwrap();
        assert_eq!(snap, format!("{:?}", s.nodes));
    }
}
