//! `upfit-cli lod`: the Auto-LOD workflow of the app's LODs tab, headless.
//!
//!   upfit-cli lod plan    my.upfit|car.z3d [--preset vanilla|lighter|heavier] [--overwrite-manual]
//!   upfit-cli lod generate my.upfit [--overwrite-manual] [--levels 3,4] [--budget 3=7000] [--dry-run]
//!   upfit-cli lod status  my.upfit|car.z3d
//!   upfit-cli lod accept  my.upfit [--level 2] [--part bumper_f_L0]
//!   upfit-cli lod reject  my.upfit [--level 4] [--part bumper_f_L0]
//!
//! Same code paths as the app (`upfit_lod::{plan_lods, compute_lods, generate_lods, accept_lods,
//! reject_lods, stale_lods}`): `generate`, `accept` and `reject` are ONE undo step each in the
//! project journal and the project is saved afterwards. Findings (for `--strict` -> exit 1): plan
//! warnings, levels more than 25 % over their target, stale auto LODs.

use crate::out;
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::json;
use std::path::{Path, PathBuf};
use upfit_lod::*;
use upfit_project::Project;

#[derive(Args, Clone, Default)]
pub struct PlanArgs {
    /// vanilla | lighter | heavier (multiplier on the vanilla per-class LOD ratios)
    #[arg(long, default_value = "vanilla")]
    pub preset: String,
    /// levels to plan / generate, comma list of 1..4
    #[arg(long, default_value = "1,2,3,4")]
    pub levels: String,
    /// whole-vehicle budget per level: `3=7000` (triangles) or `3=0.06` (ratio of L0); repeatable
    #[arg(long)]
    pub budget: Vec<String>,
    /// replace hand-made LODs too (default: keep them, generate only the missing levels)
    #[arg(long)]
    pub overwrite_manual: bool,
    /// also replace accepted auto LODs whose L0 is unchanged
    #[arg(long)]
    pub replace_accepted: bool,
    /// L4: decimate every part on its own instead of one closed body hull
    #[arg(long)]
    pub no_l4_hull: bool,
    /// L3: keep the interior (more triangles). Without it, what cannot be seen from outside is left
    /// out; with clear windows the inside of the paint can show from 60 m on
    #[arg(long, conflicts_with = "l3_no_interior")]
    pub l3_interior: bool,
    /// L3: leave the interior out (the default)
    #[arg(long)]
    pub l3_no_interior: bool,
}

impl PlanArgs {
    pub fn options(&self) -> Result<LodOptions> {
        let preset = match self.preset.to_ascii_lowercase().as_str() {
            "vanilla" | "vanilla-like" | "vanillalike" => Preset::VanillaLike,
            "lighter" => Preset::Lighter,
            "heavier" => Preset::Heavier,
            p => bail!("--preset {p:?}: want vanilla, lighter or heavier"),
        };
        let mut o = LodOptions::preset(preset);
        o.levels = self
            .levels
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_start_matches(['L', 'l']).parse::<u8>().ok().filter(|l| (1..=4).contains(l)).with_context(|| format!("--levels: {s:?} is not 1..4")))
            .collect::<Result<_>>()?;
        for b in &self.budget {
            let (l, v) = b.split_once('=').with_context(|| format!("--budget {b:?}: want LEVEL=VALUE"))?;
            let l: usize = l.trim().trim_start_matches(['L', 'l']).parse().ok().filter(|l| (1..=4).contains(l)).with_context(|| format!("--budget {b:?}: level 1..4"))?;
            let v = v.trim();
            o.budgets[l] = Some(if v.contains('.') {
                let r: f32 = v.parse().with_context(|| format!("--budget {b:?}: ratio"))?;
                if !(r > 0.0 && r <= 1.0) {
                    bail!("--budget {b:?}: a ratio is in (0, 1]");
                }
                Budget::Ratio(r)
            } else {
                Budget::Triangles(v.parse().with_context(|| format!("--budget {b:?}: triangles"))?)
            });
        }
        o.overwrite_manual = self.overwrite_manual;
        o.replace_accepted = self.replace_accepted;
        o.l4_hull = !self.no_l4_hull;
        // `--l3-no-interior` names the default, for scripts that want to be explicit
        o.l3_no_interior = !self.l3_interior;
        Ok(o)
    }
}

#[derive(Args, Clone, Default)]
pub struct SelArgs {
    /// only this level (1..4)
    #[arg(long)]
    pub level: Option<u8>,
    /// only the auto LODs of this part (its L0 node name, e.g. bumper_f_L0)
    #[arg(long)]
    pub part: Option<String>,
}

#[derive(Subcommand)]
pub enum LodCmd {
    /// Dry run: per level the target, vanilla median, estimate and kept hand-made triangles;
    /// per part the action and reason (writes nothing; a .z3d works too)
    Plan {
        input: PathBuf,
        #[command(flatten)]
        plan: PlanArgs,
        /// list every part (default: the level summary only)
        #[arg(long)]
        parts: bool,
    },
    /// Generate the planned LODs into a project (ONE undo step) and save it. Prints per level
    /// the triangles vs target, the seam gaps between parts and the parts that keep a level
    /// above its target (and why)
    Generate {
        project: PathBuf,
        #[command(flatten)]
        plan: PlanArgs,
        /// compute and report only; the project is not changed (a .z3d works too)
        #[arg(long)]
        dry_run: bool,
    },
    /// Per level: exported triangles, nodes that are not exported (e.g. ZModeler 'Options'
    /// variants), auto / accepted / stale auto LODs
    Status { input: PathBuf },
    /// Mark auto LODs reviewed (ONE undo step) and save the project
    Accept {
        project: PathBuf,
        #[command(flatten)]
        sel: SelArgs,
    },
    /// Remove auto LODs (ONE undo step) and save the project; hand-made LODs are never touched
    Reject {
        project: PathBuf,
        #[command(flatten)]
        sel: SelArgs,
    },
}

fn open_project(p: &Path) -> Result<Project> {
    if !crate::package_cmd::is_project(p) {
        bail!("{}: not an Upfit project folder (save the .z3d as a project first, e.g. in the app or with `upfit-cli library new-project`)", p.display());
    }
    Project::open(p).with_context(|| format!("opening project {}", p.display()))
}

fn level_json(l: &LevelReport) -> serde_json::Value {
    json!({
        "level": l.level, "target": l.target, "vanilla_median": l.vanilla_median,
        "triangles_before": l.triangles_before, "triangles_after": l.triangles_after,
        "ratio_to_target": if l.target > 0 { l.triangles_after as f64 / l.target as f64 } else { 0.0 },
        "vertices_after": l.vertices_after, "max_error": l.max_error,
        "joins": { "vertices": l.crack.shared_vertices, "moved": l.crack.shared_moved, "max_gap": l.crack.shared_max_gap },
        "seams_generated": l.seams, "seams_hand_made": l.seams_kept,
        "floors": l.floors, "dropped_parts": l.dropped_parts, "warnings": l.warnings.len(),
    })
}

fn over(l: &LevelReport) -> bool {
    l.target > 0 && l.triangles_after as f64 > l.target as f64 * 1.25
}

fn say_levels(levels: &[LevelReport]) {
    for l in levels {
        say!(
            "L{}: {} -> {} tris (target {}, {:.2}x; vanilla median {}), max error {:.3} m",
            l.level,
            l.triangles_before,
            l.triangles_after,
            l.target,
            if l.target > 0 { l.triangles_after as f64 / l.target as f64 } else { 0.0 },
            l.vanilla_median.map(|v| v.to_string()).unwrap_or("-".into()),
            l.max_error
        );
        say!(
            "    seams between parts: generated {} open of {} (largest {:.3} m) | hand-made {} open of {} (largest {:.3} m)",
            l.seams.open,
            l.seams.seam_vertices,
            l.seams.max_gap,
            l.seams_kept.open,
            l.seams_kept.seam_vertices,
            l.seams_kept.max_gap
        );
        for f in &l.floors {
            say!("    above target: {} {} tris (target {}): {}", f.name, f.triangles, f.target, f.why);
        }
    }
}

fn selection(scene: &upfit_scene::Scene, s: &SelArgs) -> Result<Vec<LodSelection>> {
    if let Some(l) = s.level {
        if !(1..=4).contains(&l) {
            bail!("--level {l}: want 1..4");
        }
    }
    Ok(match (&s.part, s.level) {
        (None, None) => vec![LodSelection::All],
        (None, Some(l)) => vec![LodSelection::Level(l)],
        (Some(name), lv) => {
            let l0s: Vec<usize> = scene.nodes.iter().enumerate().filter(|(_, n)| n.mesh.is_some() && n.name.eq_ignore_ascii_case(name)).map(|(i, _)| i).collect();
            if l0s.is_empty() {
                bail!("--part {name:?}: no mesh node with that name");
            }
            l0s.into_iter().map(|l0| match lv {
                Some(level) => LodSelection::PartLevel { l0, level },
                None => LodSelection::Part { l0 },
            }).collect()
        }
    })
}

/// A bad option value is a usage error (exit 2, like clap's own), reported like every error.
fn usage(e: anyhow::Error) -> Result<i32> {
    if out::get().json {
        println!("{}", serde_json::to_string_pretty(&json!({"ok": false, "error": format!("{e:#}")})).unwrap_or_default());
    }
    eprintln!("error: {e:#}");
    Ok(2)
}

pub fn run(cmd: LodCmd) -> Result<i32> {
    let opts = |p: &PlanArgs| p.options();
    match &cmd {
        LodCmd::Plan { plan, .. } | LodCmd::Generate { plan, .. } => {
            if let Err(e) = opts(plan) {
                return usage(e);
            }
        }
        LodCmd::Accept { sel, .. } | LodCmd::Reject { sel, .. } => {
            if let Some(l) = sel.level.filter(|l| !(1..=4).contains(l)) {
                return usage(anyhow::anyhow!("--level {l}: want 1..4"));
            }
        }
        LodCmd::Status { .. } => {}
    }
    match cmd {
        LodCmd::Plan { input, plan, parts } => {
            let scene = crate::load_scene(&input)?;
            let p = plan_lods(&scene, &plan.options()?).map_err(|e| anyhow::anyhow!("{e}"))?;
            out::json(&json!({ "class": p.class, "preset": p.preset.label(), "levels": p.levels, "parts": p.parts, "warnings": p.warnings }));
            say!("class {} | preset {} | {} parts", p.class, p.preset.label(), p.parts.len());
            for l in &p.levels {
                say!("L{}: L0 {} -> target {} (vanilla median {}), estimate {}, kept hand-made / accepted {}", l.level, l.l0_triangles, l.target, l.vanilla_median.map(|v| v.to_string()).unwrap_or("-".into()), l.estimate, l.kept);
            }
            if parts {
                for pp in &p.parts {
                    for l in &pp.lods {
                        say!("  {} L{} [{:?}] {} target {} ({})", pp.name, l.level, pp.category, if l.write { "write" } else { "keep" }, l.target, l.reason);
                    }
                }
            }
            for w in &p.warnings {
                say!("warning: {w}");
            }
            Ok(out::findings_code(p.warnings.len()))
        }
        LodCmd::Generate { project, plan, dry_run } => {
            let opts = plan.options()?;
            let (levels, added, replaced, manual_replaced, warnings) = if dry_run {
                let scene = crate::load_scene(&project)?;
                let p = plan_lods(&scene, &opts).map_err(|e| anyhow::anyhow!("{e}"))?;
                let g = compute_lods(&scene, &p, &Control::none()).map_err(|e| anyhow::anyhow!("{e}"))?;
                (g.result.levels, g.result.added, g.result.replaced, g.result.manual_replaced, p.warnings)
            } else {
                let mut pr = open_project(&project)?;
                let p = plan_lods(pr.scene(), &opts).map_err(|e| anyhow::anyhow!("{e}"))?;
                let r = generate_lods(&mut pr, &p, &Control::none()).map_err(|e| anyhow::anyhow!("{e}"))?;
                pr.save().with_context(|| format!("saving {}", project.display()))?;
                (r.levels, r.added, r.replaced, r.manual_replaced, p.warnings)
            };
            let n_over = levels.iter().filter(|l| over(l)).count();
            out::json(&json!({
                "dry_run": dry_run, "added": added, "replaced": replaced, "manual_replaced": manual_replaced,
                "levels": levels.iter().map(level_json).collect::<Vec<_>>(), "levels_over_target": n_over, "plan_warnings": warnings,
            }));
            say!("{} {} auto LOD(s), {} replaced ({} hand-made){}", if dry_run { "would add" } else { "added" }, added, replaced, manual_replaced, if dry_run { " - dry run, nothing written" } else { " - one undo step, project saved" });
            say_levels(&levels);
            Ok(out::findings_code(n_over + warnings.len()))
        }
        LodCmd::Status { input } => {
            let scene = crate::load_scene(&input)?;
            let (exported, outside) = upfit_lod::workflow::level_triangles(&scene);
            let autos = auto_lods(&scene);
            let stale = stale_lods(&scene);
            let per: Vec<serde_json::Value> = (0..5u8)
                .map(|l| {
                    let a: Vec<&upfit_lod::workflow::AutoLod> = autos.iter().filter(|x| x.info.level == l).collect();
                    json!({ "level": l, "triangles": exported[l as usize], "not_exported_triangles": outside[l as usize], "auto": a.len(), "accepted": a.iter().filter(|x| x.info.accepted).count(), "stale": stale.iter().filter(|s| s.level == l).count() })
                })
                .collect();
            out::json(&json!({ "levels": per, "stale": stale }));
            for l in 0..5usize {
                let a: Vec<&upfit_lod::workflow::AutoLod> = autos.iter().filter(|x| x.info.level as usize == l).collect();
                say!(
                    "L{l}: {} tris exported{} | auto {} (accepted {}) | stale {}",
                    exported[l],
                    if outside[l] > 0 { format!(" (+{} in nodes that are not exported, e.g. 'Options')", outside[l]) } else { String::new() },
                    a.len(),
                    a.iter().filter(|x| x.info.accepted).count(),
                    stale.iter().filter(|s| s.level as usize == l).count()
                );
            }
            for s in &stale {
                say!("stale: {} (L{}) - its L0 {} changed since generation", s.name, s.level, s.source);
            }
            Ok(out::findings_code(stale.len()))
        }
        LodCmd::Accept { project, sel } => change(&project, &sel, true),
        LodCmd::Reject { project, sel } => change(&project, &sel, false),
    }
}

fn change(project: &Path, sel: &SelArgs, accept: bool) -> Result<i32> {
    let mut p = open_project(project)?;
    let before = p.undo_depth();
    let sels = selection(p.scene(), sel)?;
    // one undo step per selection (a --part name shared by several parts, e.g. wheel_L0 under
    // each wheel bone, gives one step per part)
    let mut n = 0;
    for s in &sels {
        n += if accept { accept_lods(&mut p, s) } else { reject_lods(&mut p, s) }.map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    if n > 0 {
        p.save().with_context(|| format!("saving {}", project.display()))?;
    }
    let verb = if accept { "accepted" } else { "rejected" };
    out::json(&json!({ verb: n, "undo_steps": p.undo_depth() - before }));
    say!("{n} auto LOD(s) {verb}{}", if n > 0 { " - project saved" } else { " (nothing matched)" });
    Ok(0)
}
