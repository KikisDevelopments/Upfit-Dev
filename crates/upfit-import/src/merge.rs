//! Merge an imported scene into an open project as ONE journaled undo step, through the same
//! path the Asset Library's insert uses (`Project::prepare_import` + `Op::Batch`): unique names
//! by the naming rule (`name`, `name_2`, ...), texture dedupe by DDS content, identical materials
//! reused.
//!
//! A `.z3d` or a project needs no conversion; `crate::native` says what is done instead.
//!
//! Before merging, a generic model (OBJ / glTF) is made export-ready:
//! * materials without a GTA vehicle shader get `vehicle_mesh` (the exporter's own default, so
//!   preflight accepts it) with the file's diffuse texture / colour kept;
//! * a second UV channel is added (a copy of UV0) when the chosen shader's vanilla layout has one;
//! * face direction is matched to the project (`upfit_mesh::create::winding_sign`): a mesh whose
//!   faces run against its own normals in the majority is reversed, and a closed mesh whose
//!   faces point inward is turned outward.

use crate::{ImportError, ImportOptions, ImportReport, IntoProject, MaterialPolicy, ProjectImport, Result};
use glam::Vec3;
use std::path::PathBuf;
use upfit_project::{Op, Project};
use upfit_scene::{Mesh, Scene};

fn perr(e: impl std::fmt::Display) -> ImportError {
    ImportError::Other(format!("project: {e}"))
}

/// Import `paths` and merge them into `project` (see the module docs).
pub fn import_into_project(project: &mut Project, paths: &[PathBuf], options: &ImportOptions, into: &IntoProject) -> Result<ProjectImport> {
    let (scene, rep) = crate::import_to_scene(paths, options)?;
    let label = into.label.clone().unwrap_or_else(|| format!("Import {}", paths.first().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()));
    let mut map = into.material_map.clone();
    map.extend(options.material_map.iter().cloned());
    merge_scene(project, scene, rep, &IntoProject { label: Some(label), material_map: map, ..into.clone() })
}

/// Merge an already imported scene (from [`crate::import_to_scene`]) as one undo step.
pub fn merge_scene(project: &mut Project, mut scene: Scene, mut rep: ImportReport, into: &IntoProject) -> Result<ProjectImport> {
    if let Some(p) = into.parent {
        if project.node_index(p).is_none() {
            return Err(ImportError::Other(format!("import: parent node {p} does not exist")));
        }
    }
    if crate::native::is_native(rep.format) {
        let parent = into.parent.and_then(|p| project.node_index(p));
        let props = crate::native::prepare(&mut scene, project.scene(), parent, into.allow_over_siren_limit, &mut rep)?;
        return finish(project, scene, rep, into, props, true);
    }
    let sign = upfit_mesh::create::winding_sign(project.scene(), None);
    let keep = apply_existing(&mut scene, &into.material_map, project.scene(), &mut rep)?;
    prepare_for_project(&mut scene, sign, &into.materials, project.scene(), &keep, &mut rep)?;
    // the project's own data files stay: a part merged into it does not bring a second set
    let tag = upfit_export::own_metas::TAG;
    if scene.props.iter().any(|(k, _)| k.starts_with("upfit.meta.") || k.starts_with("upfit.carcols.")) {
        rep.notes.retain(|n| !n.starts_with(tag));
        rep.warnings.retain(|n| !n.starts_with(tag));
        rep.note(format!("{tag}the model has its own, but the project keeps the ones it has"));
    } else {
        rep.notes.retain(|n| !n.starts_with(tag));
    }
    scene.props.clear();
    finish(project, scene, rep, into, vec![], false)
}

/// The merge itself: one undo step with the nodes and the scene settings `props` (key, new value).
fn finish(project: &mut Project, scene: Scene, rep: ImportReport, into: &IntoProject, props: Vec<(String, String)>, same_kind: bool) -> Result<ProjectImport> {
    let (op, merge) = project.prepare_import(&scene, into.parent, upfit_project::ImportOptions { same_kind, ..Default::default() }).map_err(perr)?;
    let mut out = ProjectImport { report: rep, ..Default::default() };
    if let Op::Import { fragment } = &op {
        out.roots = fragment.subtrees.iter().map(|s| s.root()).collect();
        out.nodes = fragment.subtrees.iter().flat_map(|s| s.nodes.iter().map(|n| n.id)).collect();
    }
    for r in &merge.renamed {
        out.report.note(format!("{} '{}' renamed to '{}' (name already used in the project)", r.kind, r.from, r.to));
    }
    if merge.textures_reused > 0 {
        out.report.note(format!("{} texture(s) already in the project were reused", merge.textures_reused));
    }
    if merge.materials_reused > 0 {
        out.report.note(format!("{} material(s) identical to project materials were reused", merge.materials_reused));
    }
    out.undo_depth_before = project.undo_depth();
    let label = into.label.clone().unwrap_or_else(|| format!("Import {}", scene.name));
    let mut ops = vec![op];
    ops.extend(props.iter().map(|(k, v)| upfit_project::props::scene_prop_op(k, project.scene().prop(k), Some(v))));
    project.execute(Op::Batch { label, ops }).map_err(perr)?;
    out.undo_depth_after = project.undo_depth();
    out.merge = merge;
    Ok(out)
}

/// Replace incoming materials named in `map` with [`crate::MaterialChoice::Existing`] by an
/// identical copy of the project material (the merge's dedupe then reuses the project one).
pub fn apply_existing(scene: &mut Scene, map: &[crate::MaterialMap], target: &Scene, rep: &mut ImportReport) -> Result<Vec<usize>> {
    let mut mapped = Vec::new();
    for mm in map {
        let crate::MaterialChoice::Existing(name) = &mm.choice else { continue };
        let Some(i) = scene.materials.iter().position(|m| m.name == mm.source) else { continue };
        let src = target
            .materials
            .iter()
            .find(|m| m.name == *name)
            .or_else(|| target.materials.iter().find(|m| m.name.eq_ignore_ascii_case(name)))
            .ok_or_else(|| ImportError::Other(format!("import: no material named '{name}' in the project")))?;
        let mut m = src.clone();
        for tr in &mut m.textures {
            if let Some(t) = tr.texture {
                scene.textures.push(target.textures[t].clone());
                tr.texture = Some(scene.textures.len() - 1);
            }
        }
        scene.materials[i] = m;
        mapped.push(i);
        rep.note(format!("material '{}' mapped to the project material '{name}'", mm.source));
    }
    Ok(mapped)
}

/// Shader-and-facing preparation (see the module docs); public for the CLI's dry runs.
pub fn prepare_for_project(scene: &mut Scene, sign: f32, policy: &MaterialPolicy, target: &Scene, keep: &[usize], rep: &mut ImportReport) -> Result<()> {
    match policy {
        MaterialPolicy::UseExisting(name) => {
            let m = target
                .materials
                .iter()
                .find(|m| m.name == *name)
                .or_else(|| target.materials.iter().find(|m| m.name.eq_ignore_ascii_case(name)))
                .ok_or_else(|| ImportError::Other(format!("import: no material named '{name}' in the project")))?
                .clone();
            // an identical copy: the merge's material dedupe maps it onto the project's material
            let mut m = m;
            // textures of the project material are already in the project: point at copies so
            // the merge re-finds them by content
            let mut new_textures = Vec::new();
            for tr in &mut m.textures {
                if let Some(i) = tr.texture {
                    new_textures.push(target.textures[i].clone());
                    tr.texture = Some(new_textures.len() - 1);
                }
            }
            scene.textures = new_textures;
            scene.materials = vec![m];
            let mut faces = 0;
            for mesh in &mut scene.meshes {
                for s in &mut mesh.submeshes {
                    s.material = 0;
                }
                faces += mesh.triangle_count();
            }
            rep.note(format!("every imported face ({faces}) uses the project material '{name}'"));
        }
        MaterialPolicy::Convert => {
            for (mi, m) in scene.materials.iter_mut().enumerate() {
                if keep.contains(&mi) {
                    continue;
                }
                let raw = m.shader.clone().unwrap_or_default().to_ascii_lowercase();
                let raw = raw.strip_suffix(".sps").unwrap_or(&raw).to_string();
                if upfit_export::templates::templates().shader(&raw).is_none() {
                    if !raw.is_empty() {
                        rep.approx("shader", m.name.clone(), format!("'{raw}' is not a GTA vehicle shader: vehicle_mesh used"));
                    }
                    m.shader = Some("vehicle_mesh".into());
                    m.shader_params = None;
                    m.preset = None;
                }
            }
        }
    }
    // second UV channel where the shader's vanilla layout has one
    let tpl = upfit_export::templates::templates();
    let mut added_uv1 = 0;
    for mesh in &mut scene.meshes {
        let needs = mesh.submeshes.iter().any(|s| {
            scene.materials.get(s.material).and_then(|m| m.shader.as_deref()).and_then(|sh| tpl.shader(sh)).map(|t| t.layout_flags & (1 << 7) != 0).unwrap_or(false)
        });
        if needs && mesh.uvs.len() == 1 {
            let u = mesh.uvs[0].clone();
            mesh.uvs.push(u);
            added_uv1 += 1;
        }
    }
    if added_uv1 > 0 {
        rep.note(format!("{added_uv1} mesh(es) got a second UV channel (a copy of UV0) because their shader uses one"));
    }
    // face direction (game files are consistent by construction: left alone)
    let (mut reversed, mut turned) = (0, 0);
    let game = rep.format == Some(crate::FormatKind::Yft);
    for mesh in scene.meshes.iter_mut().filter(|_| !game) {
        let (y, n) = votes(mesh);
        let against = if sign > 0.0 { n > y } else { y > n };
        if y + n > 0 && against {
            reverse(mesh, false);
            reversed += 1;
        }
        if let Some(v) = closed_volume(mesh) {
            if v * sign < 0.0 {
                reverse(mesh, true);
                turned += 1;
            }
        }
    }
    if reversed > 0 {
        rep.note(format!("{reversed} mesh(es) had faces running against their normals: triangles reversed to the project's convention"));
    }
    if turned > 0 {
        rep.note(format!("{turned} closed mesh(es) faced inward: turned outward (triangles and normals reversed)"));
    }
    Ok(())
}

fn votes(m: &Mesh) -> (usize, usize) {
    let Some(ns) = m.normals.as_ref() else { return (0, 0) };
    let (mut y, mut n) = (0, 0);
    for t in m.indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        let f = (b - a).cross(c - a);
        let s: Vec3 = t.iter().map(|&v| Vec3::from(ns[v as usize])).sum();
        let d = f.dot(s);
        if d > 1e-12 {
            y += 1;
        } else if d < -1e-12 {
            n += 1;
        }
    }
    (y, n)
}

/// Signed volume of a closed (every edge shared by exactly two faces) mesh, else None.
fn closed_volume(m: &Mesh) -> Option<f32> {
    if m.indices.len() < 12 {
        return None;
    }
    // weld by position so UV / normal seams do not open the surface
    let mut id: std::collections::HashMap<[u32; 3], u32> = std::collections::HashMap::new();
    let pid: Vec<u32> = m
        .positions
        .iter()
        .map(|p| {
            let n = id.len() as u32;
            *id.entry([p[0].to_bits(), p[1].to_bits(), p[2].to_bits()]).or_insert(n)
        })
        .collect();
    let mut edges: std::collections::HashMap<(u32, u32), i32> = std::collections::HashMap::new();
    let mut vol = 0f32;
    for t in m.indices.chunks_exact(3) {
        let v = [pid[t[0] as usize], pid[t[1] as usize], pid[t[2] as usize]];
        for k in 0..3 {
            let (a, b) = (v[k], v[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        vol += a.dot(b.cross(c)) / 6.0;
    }
    edges.values().all(|&c| c == 2).then_some(vol)
}

fn reverse(m: &mut Mesh, normals_too: bool) {
    for t in m.indices.chunks_exact_mut(3) {
        t.swap(1, 2);
    }
    if normals_too {
        if let Some(ns) = &mut m.normals {
            for n in ns {
                *n = [-n[0], -n[1], -n[2]];
            }
        }
    }
}
