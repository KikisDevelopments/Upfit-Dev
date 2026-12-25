//! `upfit-cli uv`: UV channels, projections, unwrap, packing and the UV layout
//! (livery template) image, same code as the app's UV editor (`upfit_mesh::uv`).
//!
//!   upfit-cli uv info my.upfit|car.z3d --node NAME [--channel 0] [--texture-size 2048]
//!   upfit-cli uv channels my.upfit|car.z3d --node NAME
//!   upfit-cli uv add-channel my.upfit --node NAME [--at 1] [--copy-of 0]
//!   upfit-cli uv copy-channel my.upfit --node NAME --from 0 --to 1 [--faces .. | --material M]
//!   upfit-cli uv remove-channel my.upfit --node NAME --channel 1
//!   upfit-cli uv project my.upfit --node NAME --method planar|box|cylinder|sphere [--direction x,y,z] ...
//!   upfit-cli uv unwrap my.upfit --node NAME [--channel 0] [--faces ..] [--smart] [--continuous] ...
//!   upfit-cli uv pack my.upfit --node NAME [--channel 0] [--margin 4] [--texture-size 1024] ...
//!   upfit-cli uv seams my.upfit --node NAME (--from-islands | --angle 60 | --hard-edges | --clear)
//!   upfit-cli uv export-layout my.upfit|car.z3d --node NAME[,NAME..] --out template.png|.svg [--size 2048]
//!
//! Every changing command is ONE undo step in the project journal and saves the project
//! (`--dry-run`: compute and report only). Findings (for `--strict` -> exit 1): `info` counts
//! flipped faces and overlapping island pairs, `channels` counts channel findings.

use crate::mesh_cmd::{commit, find_node, open_project, selection, usage, Faces, Target};
use crate::out;
use anyhow::{anyhow, Context, Result};
use clap::{Args, Subcommand};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use upfit_mesh::uv::{self, PackOptions, ProjectOptions, Projection, SmartOptions, UnwrapOptions, UvTopology};
use upfit_scene::Scene;

#[derive(Args, Clone)]
pub struct Channel {
    /// UV channel (0 = first)
    #[arg(long, default_value_t = 0)]
    pub channel: u8,
}

#[derive(Args, Clone)]
pub struct PackArgs {
    /// gap between islands and to the border, in texture pixels
    #[arg(long, default_value_t = 4.0)]
    pub margin: f32,
    /// texture size the margin refers to (pixels, the larger side)
    #[arg(long, default_value_t = 1024)]
    pub texture_size: u32,
    /// do not turn islands
    #[arg(long)]
    pub no_rotate: bool,
    /// keep island sizes (islands that do not fit end up outside 0..1)
    #[arg(long)]
    pub keep_scale: bool,
    /// do not equalise texel density first
    #[arg(long)]
    pub no_average: bool,
}

impl PackArgs {
    fn options(&self) -> PackOptions {
        PackOptions { margin_px: self.margin, texture_px: self.texture_size, rotate: !self.no_rotate, keep_scale: self.keep_scale, average_scale: !self.no_average }
    }
}

#[derive(Subcommand)]
pub enum UvCmd {
    /// UV statistics of a node's channel: UV vertices, islands, seams, pins, marked seams,
    /// flipped faces, overlapping islands, stretch, and per island bounds / area / texel density
    Info {
        input: PathBuf,
        #[arg(long)]
        node: String,
        #[command(flatten)]
        channel: Channel,
        /// texture size (pixels) for the texel density column
        #[arg(long, default_value_t = 2048)]
        texture_size: u32,
    },
    /// UV channels of a node with their meaning for its shaders (which samplers / textures read
    /// each channel, which channels the exporter writes) and channel findings
    Channels {
        input: PathBuf,
        #[arg(long)]
        node: String,
    },
    /// Add a UV channel (zeros, or a copy of another channel); later channels move up
    AddChannel {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        /// position (default: after the last)
        #[arg(long)]
        at: Option<u8>,
        /// fill with a copy of this channel
        #[arg(long)]
        copy_of: Option<u8>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Copy one UV channel onto another (ZModeler's "generate new, copy from channel"); --to may
    /// be one past the last channel (it is added). Default: the whole node
    CopyChannel {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        #[arg(long)]
        from: u8,
        #[arg(long)]
        to: u8,
        #[command(flatten)]
        faces: Faces,
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove a UV channel (ZModeler's Remove UV); later channels move down. The only channel
    /// cannot be removed
    RemoveChannel {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        #[arg(long)]
        channel: u8,
        #[arg(long)]
        dry_run: bool,
    },
    /// Generate new UVs by projection (ZModeler's Edit UV > Generate New): planar along
    /// --direction (the view direction), box, cylinder or sphere around --axis. Default: the
    /// whole node, fitted into 0..1 keeping the aspect ratio
    Project {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        channel: Channel,
        #[command(flatten)]
        faces: Faces,
        /// planar | box | cylinder | sphere
        #[arg(long)]
        method: String,
        /// planar: view direction x,y,z (mesh-local); default 0,0,-1
        #[arg(long)]
        direction: Option<String>,
        /// planar: direction that becomes up in the image (x,y,z)
        #[arg(long)]
        up: Option<String>,
        /// cylinder / sphere: axis x,y,z (default 0,1,0)
        #[arg(long)]
        axis: Option<String>,
        /// cylinder / sphere: centre x,y,z (default: selection bounds centre)
        #[arg(long)]
        center: Option<String>,
        /// do not fit into 0..1 (use --scale UV units per metre)
        #[arg(long)]
        no_fit: bool,
        /// fit U and V separately (stretches to fill the square)
        #[arg(long)]
        no_keep_aspect: bool,
        #[arg(long, default_value_t = 1.0)]
        scale: f32,
        /// keep the selection's existing islands as separate charts (Continuous mesh surface OFF)
        #[arg(long)]
        separate_islands: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Unwrap: conformal (LSCM) flattening cut along marked seams (and existing UV splits unless
    /// --continuous), keeping pinned UVs, then packed; --smart = smart project (group by normal
    /// angle, project, pack). Default: the whole node
    Unwrap {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        channel: Channel,
        #[command(flatten)]
        faces: Faces,
        /// Continuous mesh surface: cut only along marked seams
        #[arg(long)]
        continuous: bool,
        /// also cut along hard (normal-split) edges
        #[arg(long)]
        cut_hard_edges: bool,
        /// ignore pins
        #[arg(long)]
        no_pins: bool,
        /// do not pack: each chart stays where its old UVs were
        #[arg(long)]
        no_pack: bool,
        /// smart project instead of LSCM
        #[arg(long)]
        smart: bool,
        /// smart project: angle limit in degrees
        #[arg(long, default_value_t = 66.0)]
        angle: f32,
        #[command(flatten)]
        pack: PackArgs,
        #[arg(long)]
        dry_run: bool,
    },
    /// Pack islands into 0..1 without overlaps (bounding-box shelf packing with a pixel margin)
    Pack {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        channel: Channel,
        /// island ids (ranges like 0-3,7; see `uv info`); default all
        #[arg(long)]
        islands: Option<String>,
        #[command(flatten)]
        pack: PackArgs,
        #[arg(long)]
        dry_run: bool,
    },
    /// Mark seams: from the current UV islands, by face angle, on hard edges; or clear them all
    Seams {
        project: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        channel: Channel,
        #[arg(long)]
        from_islands: bool,
        /// mark edges whose faces meet at more than this many degrees
        #[arg(long)]
        angle: Option<f32>,
        #[arg(long)]
        hard_edges: bool,
        #[arg(long)]
        clear: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Write the UV layout of one or more nodes as a PNG or SVG (the livery template): island
    /// borders in --seam-color, other edges in --outline, faces filled unless --no-fill
    ExportLayout {
        input: PathBuf,
        /// node name(s) or #index, comma-separated
        #[arg(long)]
        node: String,
        #[command(flatten)]
        channel: Channel,
        /// output .png or .svg
        #[arg(long)]
        out: PathBuf,
        /// pixels: N or WxH
        #[arg(long, default_value = "2048")]
        size: String,
        /// only faces of this material (index or name)
        #[arg(long)]
        material: Option<String>,
        #[arg(long)]
        no_fill: bool,
        /// draw only island borders
        #[arg(long)]
        borders_only: bool,
        /// edge colour RRGGBB[AA]
        #[arg(long, default_value = "ffffffff")]
        outline: String,
        /// island border colour RRGGBB[AA]
        #[arg(long, default_value = "ff4040ff")]
        seam_color: String,
        /// background RRGGBB[AA] (default transparent)
        #[arg(long, default_value = "00000000")]
        background: String,
        /// V = 0 at the bottom row (OpenGL); default V = 0 at the top (GTA / DirectX)
        #[arg(long)]
        flip_v: bool,
    },
}

fn vec3(s: &str, what: &str) -> Result<upfit_scene::glam::Vec3> {
    let v: Vec<f32> = s.split(',').map(|x| x.trim().parse::<f32>()).collect::<std::result::Result<_, _>>().map_err(|_| anyhow!("{what} {s:?}: want x,y,z"))?;
    if v.len() != 3 {
        return Err(anyhow!("{what} {s:?}: want x,y,z"));
    }
    Ok(upfit_scene::glam::Vec3::new(v[0], v[1], v[2]))
}

fn color(s: &str, what: &str) -> Result<[u8; 4]> {
    let s = s.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| anyhow!("{what} {s:?}: want RRGGBB or RRGGBBAA"));
    match s.len() {
        6 => Ok([p(0)?, p(2)?, p(4)?, 255]),
        8 => Ok([p(0)?, p(2)?, p(4)?, p(6)?]),
        _ => Err(anyhow!("{what} {s:?}: want RRGGBB or RRGGBBAA")),
    }
}

fn face_set(s: &Scene, n: usize, f: &Faces) -> Result<BTreeSet<u32>> {
    Ok(selection(s, n, f, true)?.items)
}

fn edit_json(e: &uv::UvEdit) -> serde_json::Value {
    json!({
        "split_vertices": e.split_vertices, "merged_vertices": e.merged_vertices,
        "tangents_recomputed": e.tangents_recomputed, "distortion": e.distortion, "notes": e.notes,
    })
}

fn report(e: &uv::UvEdit) {
    if e.split_vertices + e.merged_vertices + e.tangents_recomputed > 0 {
        say!("render vertices: +{} split, -{} merged; tangents recomputed: {}", e.split_vertices, e.merged_vertices, e.tangents_recomputed);
    }
    if let Some(d) = e.distortion {
        say!(
            "charts {}, faces {}, flipped {}, angle distortion mean {:.5} max {:.4}, area distortion {:.4}, conformal {:.4}{}",
            d.charts, d.faces, d.flipped, d.mean_angle, d.max_angle, d.mean_area_log, d.mean_conformal,
            if d.unconverged > 0 { format!(", {} unconverged", d.unconverged) } else { String::new() }
        );
    }
    for n in &e.notes {
        say!("note: {n}");
    }
}

/// Open + find the node (usage error on a bad --node).
fn open(project: &Path, target: &Target) -> Result<std::result::Result<(upfit_project::Project, usize), i32>> {
    let p = open_project(project)?;
    match find_node(p.scene(), &target.node) {
        Ok(n) => Ok(Ok((p, n))),
        Err(e) => Ok(Err(usage(e)?)),
    }
}

fn finish(p: &mut upfit_project::Project, project: &Path, n: usize, e: uv::UvEdit, dry_run: bool) -> Result<i32> {
    report(&e);
    let extra = edit_json(&e);
    commit(p, project, n, n, e.edit, dry_run, extra)
}

macro_rules! try_usage {
    ($e:expr) => {
        match $e {
            Ok(x) => x,
            Err(e) => return usage(e),
        }
    };
}

pub fn run(cmd: UvCmd) -> Result<i32> {
    match cmd {
        UvCmd::Info { input, node, channel, texture_size } => {
            let scene = crate::load_scene(&input)?;
            let n = try_usage!(find_node(&scene, &node));
            let t = try_usage!(UvTopology::build(&scene, n, channel.channel).map_err(anyhow::Error::from));
            let tex = Some([texture_size, texture_size]);
            let islands: Vec<uv::IslandStats> = (0..t.island_count() as u32).filter_map(|i| uv::island_stats(&t, i, tex)).collect();
            let flipped = uv::flipped_faces(&t).len();
            let ov = uv::overlaps(&t);
            let stretch = uv::face_stretch(&t);
            let sum = uv::query::summarize(&t, &stretch, 0..t.face_count() as u32);
            let (_, m) = upfit_mesh::node_mesh(&scene, n)?;
            let pins = t.pinned.iter().filter(|&&p| p).count();
            let cross: Vec<&uv::Overlap> = ov.iter().filter(|o| o.a != o.b).collect();
            let findings = flipped.min(1) + cross.len();
            out::json(&json!({
                "ok": true, "node": n, "name": scene.nodes[n].name, "channel": channel.channel, "channels": m.uvs.len(),
                "render_vertices": m.positions.len(), "uv_vertices": t.vertex_count(), "logical_vertices": t.topo.vertex_count(),
                "faces": t.face_count(), "uv_edges": t.edge_count(), "islands": islands, "seam_edges": t.seam_edges().len(),
                "marked_seams": t.marked_seams.len(), "pinned": pins, "flipped_faces": flipped, "overlaps": ov,
                "stretch": sum, "findings": findings,
            }));
            say!("#{n} {}: UV{} of {} channel(s): {} UV vertices ({} render, {} logical), {} faces, {} islands, {} seam edges, {} marked seams, {} pinned", scene.nodes[n].name, channel.channel, m.uvs.len(), t.vertex_count(), m.positions.len(), t.topo.vertex_count(), t.face_count(), t.island_count(), t.seam_edges().len(), t.marked_seams.len(), pins);
            say!("flipped faces {flipped}, overlapping island pairs {} (+{} self-overlapping islands), stretch: angle {:.4} (max {:.3}), area {:.3}, conformal {:.3}", cross.len(), ov.len() - cross.len(), sum.mean_angle, sum.max_angle, sum.mean_area_log, sum.mean_conformal);
            for s in islands.iter().take(40) {
                say!("  island {:>3}: {:>5} faces, u {:.3}..{:.3} v {:.3}..{:.3}, uv area {:.4}, 3D {:.4} m2, {} px/m{}", s.island, s.faces, s.uv_min[0], s.uv_max[0], s.uv_min[1], s.uv_max[1], s.area_uv, s.area_3d, s.texel_density.map_or("-".into(), |d| format!("{d:.0}")), if s.mirrored { ", mirrored" } else { "" });
            }
            if islands.len() > 40 {
                say!("  ... {} more (use --json)", islands.len() - 40);
            }
            Ok(out::findings_code(findings))
        }
        UvCmd::Channels { input, node } => {
            let scene = crate::load_scene(&input)?;
            let n = try_usage!(find_node(&scene, &node));
            let ch = uv::node_channels(&scene, n)?;
            let f = uv::channel_requirements(&scene, n)?;
            out::json(&json!({ "ok": true, "node": n, "channels": ch, "findings": f }));
            for c in &ch {
                say!("{}{}{}", c.label, if c.present { "" } else { "  [missing on the mesh]" }, if c.exported { "" } else { "  [not exported]" });
                for u in &c.uses {
                    say!("    {} / {}: {} ({}){}", u.material_name, u.shader, u.sampler, u.role.label(), u.texture.as_ref().map_or(String::new(), |t| format!(" = {t}")));
                }
            }
            for x in &f {
                say!("{} {}: {}", x.severity, x.rule, x.message);
            }
            Ok(out::findings_code(f.len()))
        }
        UvCmd::AddChannel { project, target, at, copy_of, dry_run } => {
            let (mut p, n) = match open(&project, &target)? {
                Ok(x) => x,
                Err(c) => return Ok(c),
            };
            let init = copy_of.map_or(uv::ChannelInit::Zero, uv::ChannelInit::CopyOf);
            let e = try_usage!(uv::add_channel(p.scene(), n, at, init).map_err(anyhow::Error::from));
            finish(&mut p, &project, n, e, dry_run)
        }
        UvCmd::CopyChannel { project, target, from, to, faces, dry_run } => {
            let (mut p, n) = match open(&project, &target)? {
                Ok(x) => x,
                Err(c) => return Ok(c),
            };
            let fs = if faces.faces.is_some() || faces.material.is_some() { Some(try_usage!(face_set(p.scene(), n, &faces))) } else { None };
            let e = try_usage!(uv::copy_channel(p.scene(), n, from, to, fs.as_ref()).map_err(anyhow::Error::from));
            finish(&mut p, &project, n, e, dry_run)
        }
        UvCmd::RemoveChannel { project, target, channel, dry_run } => {
            let (mut p, n) = match open(&project, &target)? {
                Ok(x) => x,
                Err(c) => return Ok(c),
            };
            let e = try_usage!(uv::remove_channel(p.scene(), n, channel).map_err(anyhow::Error::from));
            finish(&mut p, &project, n, e, dry_run)
        }
        UvCmd::Project { project, target, channel, faces, method, direction, up, axis, center, no_fit, no_keep_aspect, scale, separate_islands, dry_run } => {
            let proj = try_usage!((|| -> Result<Projection> {
                let ax = axis.as_deref().map(|s| vec3(s, "--axis")).transpose()?.unwrap_or(upfit_scene::glam::Vec3::Y);
                let c = center.as_deref().map(|s| vec3(s, "--center")).transpose()?;
                Ok(match method.to_ascii_lowercase().as_str() {
                    "planar" => Projection::Planar { normal: direction.as_deref().map(|s| vec3(s, "--direction")).transpose()?.unwrap_or(upfit_scene::glam::Vec3::NEG_Z), up: up.as_deref().map(|s| vec3(s, "--up")).transpose()? },
                    "box" => Projection::Box,
                    "cylinder" => Projection::Cylinder { axis: ax, center: c },
                    "sphere" => Projection::Sphere { axis: ax, center: c },
                    x => return Err(anyhow!("--method {x:?}: want planar, box, cylinder or sphere")),
                })
            })());
            let (mut p, n) = match open(&project, &target)? {
                Ok(x) => x,
                Err(c) => return Ok(c),
            };
            let fs = try_usage!(face_set(p.scene(), n, &faces));
            let opts = ProjectOptions { fit: !no_fit, keep_aspect: !no_keep_aspect, scale, continuous: !separate_islands };
            let e = try_usage!(uv::project(p.scene(), n, channel.channel, &fs, proj, opts).map_err(anyhow::Error::from));
            finish(&mut p, &project, n, e, dry_run)
        }
        UvCmd::Unwrap { project, target, channel, faces, continuous, cut_hard_edges, no_pins, no_pack, smart, angle, pack, dry_run } => {
            let (mut p, n) = match open(&project, &target)? {
                Ok(x) => x,
                Err(c) => return Ok(c),
            };
            let fs = try_usage!(face_set(p.scene(), n, &faces));
            let e = if smart {
                try_usage!(uv::smart_project(p.scene(), n, channel.channel, &fs, &SmartOptions { angle_limit_deg: angle, use_seams: true, pack: pack.options() }).map_err(anyhow::Error::from))
            } else {
                let opts = UnwrapOptions { continuous, cut_hard_edges, use_pins: !no_pins, pack: (!no_pack).then(|| pack.options()), ..Default::default() };
                try_usage!(uv::unwrap(p.scene(), n, channel.channel, &fs, &opts).map_err(anyhow::Error::from))
            };
            finish(&mut p, &project, n, e, dry_run)
        }
        UvCmd::Pack { project, target, channel, islands, pack, dry_run } => {
            let (mut p, n) = match open(&project, &target)? {
                Ok(x) => x,
                Err(c) => return Ok(c),
            };
            let isl = match &islands {
                Some(r) => Some(try_usage!(upfit_scene::vcol::decode_verts(r).map(|v| v.into_iter().collect::<BTreeSet<u32>>()).with_context(|| format!("--islands {r:?}: want ranges like 0-3,7")))),
                None => None,
            };
            let e = try_usage!(uv::pack(p.scene(), n, channel.channel, isl.as_ref(), &pack.options()).map_err(anyhow::Error::from));
            finish(&mut p, &project, n, e, dry_run)
        }
        UvCmd::Seams { project, target, channel, from_islands, angle, hard_edges, clear, dry_run } => {
            let picked = [from_islands, angle.is_some() || hard_edges, clear].iter().filter(|x| **x).count();
            if picked != 1 {
                return usage(anyhow!("choose one of --from-islands, --angle / --hard-edges, --clear"));
            }
            let (mut p, n) = match open(&project, &target)? {
                Ok(x) => x,
                Err(c) => return Ok(c),
            };
            let e = if clear {
                uv::clear_all_seams(p.scene(), n)?
            } else if from_islands {
                try_usage!(uv::seams_from_islands(p.scene(), n, channel.channel, false).map_err(anyhow::Error::from))
            } else {
                uv::seams_from_angle(p.scene(), n, angle.unwrap_or(0.0), hard_edges)?
            };
            let r = finish(&mut p, &project, n, e, dry_run)?;
            say!("marked seams now: {}", uv::marked_seams(p.scene(), n).map(|s| s.len()).unwrap_or(0));
            Ok(r)
        }
        UvCmd::ExportLayout { input, node, channel, out: path, size, material, no_fill, borders_only, outline, seam_color, background, flip_v } => {
            let scene = crate::load_scene(&input)?;
            let nodes: Vec<usize> = try_usage!(node.split(',').map(|s| find_node(&scene, s.trim())).collect::<Result<Vec<_>>>());
            let sz = try_usage!((|| -> Result<[u32; 2]> {
                let v: Vec<u32> = size.split(['x', 'X']).map(|x| x.trim().parse::<u32>()).collect::<std::result::Result<_, _>>().map_err(|_| anyhow!("--size {size:?}: want N or WxH"))?;
                match v.as_slice() {
                    [a] => Ok([*a, *a]),
                    [a, b] => Ok([*a, *b]),
                    _ => Err(anyhow!("--size {size:?}: want N or WxH")),
                }
            })());
            let mat = match &material {
                Some(m) => Some(try_usage!(m.parse::<usize>().ok().filter(|&i| i < scene.materials.len()).or_else(|| scene.materials.iter().position(|x| x.name.eq_ignore_ascii_case(m))).with_context(|| format!("--material {m:?}: no such material")))),
                None => None,
            };
            let opts = uv::LayoutOptions {
                size: sz,
                background: try_usage!(color(&background, "--background")),
                fill: if no_fill { None } else { Some([76, 141, 255, 48]) },
                outline: try_usage!(color(&outline, "--outline")),
                seam: Some(try_usage!(color(&seam_color, "--seam-color"))),
                all_edges: !borders_only,
                material: mat,
                faces: None,
                flip_v,
            };
            let svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
            let bytes = if svg { try_usage!(uv::layout_svg(&scene, &nodes, channel.channel, &opts).map_err(anyhow::Error::from)).into_bytes() } else { try_usage!(uv::layout_png(&scene, &nodes, channel.channel, &opts).map_err(anyhow::Error::from)) };
            if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
            }
            std::fs::write(&path, &bytes).with_context(|| format!("writing {}", path.display()))?;
            out::json(&json!({ "ok": true, "out": path, "bytes": bytes.len(), "size": sz, "nodes": nodes, "format": if svg { "svg" } else { "png" } }));
            say!("wrote {} ({} bytes, {}x{}, {} node(s))", path.display(), bytes.len(), sz[0], sz[1], nodes.len());
            Ok(0)
        }
    }
}
