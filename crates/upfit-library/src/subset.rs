//! Extract a sub-scene (node subtrees + the meshes/materials/textures they use).

use glam::Mat4;
use std::collections::{HashMap, HashSet};
use upfit_scene::{NodeKind, Scene};

/// Expand Layer nodes to their children and drop nodes already inside another selected
/// subtree. Returns the top nodes in scene pre-order.
pub fn top_nodes(scene: &Scene, nodes: &[usize]) -> Vec<usize> {
    let mut sel: HashSet<usize> = HashSet::new();
    for &n in nodes {
        if n >= scene.nodes.len() {
            continue;
        }
        if scene.nodes[n].kind == NodeKind::Layer {
            sel.extend(scene.nodes[n].children.iter().copied());
        } else {
            sel.insert(n);
        }
    }
    let inside = |mut i: usize| {
        while let Some(p) = scene.nodes[i].parent {
            if sel.contains(&p) {
                return true;
            }
            i = p;
        }
        false
    };
    let mut out = vec![];
    scene.walk(|i, _| {
        if sel.contains(&i) && !inside(i) {
            out.push(i);
        }
    });
    out
}

/// A new scene holding the subtrees rooted at `nodes` (scene indices, see [`top_nodes`]).
/// Each top node's local matrix becomes `inv(relative_to) * world` (identity = car space).
/// Meshes, materials and textures are re-indexed in first-use order; unused ones are dropped.
/// Scene props are not copied; `name` is the new scene's name.
pub fn extract(scene: &Scene, nodes: &[usize], relative_to: Mat4, name: &str) -> Scene {
    let tops = top_nodes(scene, nodes);
    let inv = relative_to.inverse();
    let mut out = Scene { name: name.to_string(), space: scene.space, ..Default::default() };
    let mut mesh_map: HashMap<usize, usize> = HashMap::new();
    let mut mat_map: HashMap<usize, usize> = HashMap::new();
    let mut tex_map: HashMap<usize, usize> = HashMap::new();
    for &top in &tops {
        let mut stack = vec![(top, None::<usize>)];
        while let Some((i, parent)) = stack.pop() {
            let src = &scene.nodes[i];
            let mut n = src.clone();
            n.parent = None;
            n.children = vec![];
            if parent.is_none() {
                n.local = inv * scene.world_transform(i);
            }
            n.mesh = src.mesh.filter(|&m| m < scene.meshes.len()).map(|m| {
                if let Some(&k) = mesh_map.get(&m) {
                    return k;
                }
                let mut mesh = scene.meshes[m].clone();
                for sm in &mut mesh.submeshes {
                    let mi = sm.material;
                    sm.material = match mat_map.get(&mi) {
                        Some(&k) => k,
                        None => {
                            let mut mat = scene.materials.get(mi).cloned().unwrap_or_else(|| upfit_scene::Material::named(format!("missing_{mi}")));
                            for tr in &mut mat.textures {
                                tr.texture = tr.texture.filter(|&t| t < scene.textures.len()).map(|t| {
                                    *tex_map.entry(t).or_insert_with(|| {
                                        out.textures.push(scene.textures[t].clone());
                                        out.textures.len() - 1
                                    })
                                });
                            }
                            out.materials.push(mat);
                            mat_map.insert(mi, out.materials.len() - 1);
                            out.materials.len() - 1
                        }
                    };
                }
                out.meshes.push(mesh);
                mesh_map.insert(m, out.meshes.len() - 1);
                out.meshes.len() - 1
            });
            let ni = out.add_node(n, parent);
            for &c in src.children.iter().rev() {
                stack.push((c, Some(ni)));
            }
        }
    }
    // add_node appends children in visit order; the stack visits children in order because
    // they were pushed reversed, so child order is preserved.
    out
}
