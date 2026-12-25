//! Runner, adapters and one-click fixes.

use upfit_scene::Scene;

use super::{info, CheckContext, CheckFinding, CheckSettings, Finding, FindingTargets, Fix, MetaTarget, Severity, TargetNode};

/// Everything a check function needs.
pub(crate) struct Ctx<'a> {
    pub scene: &'a Scene,
    pub cx: &'a CheckContext,
    pub out: Vec<CheckFinding>,
}

impl Ctx<'_> {
    /// The model name: the caller's, else the one vehicles.meta gives the car (a project may be
    /// called something else), else the project's.
    pub fn model(&self) -> String {
        let meta = || {
            let v = upfit_meta::vehicles::VehiclesMeta::parse(self.scene.prop(sc::PROP_VEHICLES)?).ok()?;
            let names = v.model_names();
            names.iter().find(|n| n.eq_ignore_ascii_case(&self.scene.name)).or(names.first()).cloned()
        };
        self.cx.model.clone().or_else(meta).unwrap_or_else(|| self.scene.name.clone())
    }
}

/// Builder for one finding.
pub(crate) struct F {
    pub f: CheckFinding,
}

impl F {
    pub fn new(id: &str, message: impl Into<String>) -> F {
        let reg = info(id);
        let sev = reg.map(|c| c.default_severity).unwrap_or(Severity::Info);
        let source = reg.map(|c| c.source.to_string()).unwrap_or_default();
        let hint = reg.map(|c| c.fix_hint.to_string()).unwrap_or_default();
        F {
            f: CheckFinding {
                check: reg.map(|c| c.id.to_string()).unwrap_or_else(|| id.to_string()),
                finding: Finding { id: id.into(), severity: sev, message: message.into(), measured: 0.0, reference: 0.0, unit: String::new(), source, subject: None },
                hint,
                targets: FindingTargets { id: id.into(), ..Default::default() },
                meta: vec![],
            },
        }
    }
    pub fn sev(mut self, s: Severity) -> F {
        self.f.finding.severity = s;
        self
    }
    #[allow(dead_code)]
    pub fn hint(mut self, h: impl Into<String>) -> F {
        self.f.hint = h.into();
        self
    }
    pub fn num(mut self, measured: f64, reference: f64, unit: &str) -> F {
        self.f.finding.measured = measured;
        self.f.finding.reference = reference;
        self.f.finding.unit = unit.into();
        self
    }
    pub fn subject(mut self, s: impl Into<String>) -> F {
        self.f.finding.subject = Some(s.into());
        self
    }
    pub fn node(mut self, scene: &Scene, n: usize) -> F {
        let tris = scene.nodes[n].mesh.map(|m| scene.meshes[m].triangle_count()).unwrap_or(0);
        if self.f.finding.subject.is_none() {
            self.f.finding.subject = Some(scene.nodes[n].name.clone());
        }
        self.f.targets.nodes.push(TargetNode { node: n, name: scene.nodes[n].name.clone(), triangles: tris, share: 0.0 });
        self
    }
    pub fn material(mut self, m: usize) -> F {
        self.f.targets.materials.push(m);
        self
    }
    pub fn texture(mut self, t: impl Into<String>) -> F {
        let t = t.into();
        if self.f.finding.subject.is_none() {
            self.f.finding.subject = Some(t.clone());
        }
        self.f.targets.textures.push(t);
        self
    }
    pub fn level(mut self, l: u8) -> F {
        self.f.targets.level = Some(l);
        self
    }
    pub fn meta(mut self, file: &str, field: impl Into<String>, row: Option<usize>) -> F {
        self.f.meta.push(MetaTarget { file: file.into(), field: field.into(), siren_row: row });
        self
    }
    pub fn push(self, c: &mut Ctx) {
        c.out.push(self.f);
    }
}

type CheckFn = fn(&mut Ctx, &sc::Facts);

/// New checks in registry order: (ids the function can produce, function).
fn checks() -> Vec<(&'static [&'static str], CheckFn)> {
    vec![
        (&["tex.count.4k"], sc::tex_count_4k),
        (&["tex.livery_incomplete"], sc::tex_liveries),
        (&["mat.placeholder"], sc::mat_placeholder),
        (&["mat.dirt_reuses_diffuse"], sc::mat_dirt),
        (&["mat.dirt_channels"], sc::mat_dirt_channels),
        (&["mat.dirt_uv"], sc::mat_dirt_uv),
        (&["mat.emissive_below_glass"], sc::mat_emissive_order),
        (&["tint.diffuse_tint_grey", "tint.no_tint_glass"], sc::tint_checks),
        (&["lights.dim_note"], sc::lights_dim),
        (&["lights.emissive_dark"], sc::lights_emissive_dark),
        (&["budget.bones_128"], sc::budget_bones),
        (&["siren.id.vanilla", "siren.id.byte_range", "siren.id.carvariations_missing"], sc::siren_ids),
        (&["siren.id.undefined", "siren.id.reserved"], sc::siren_id_errors),
        (&["light.id.vanilla"], sc::light_id),
        (&["pkg.no_author"], sc::no_author),
        (&["siren.fields.risky"], sc::siren_risky),
        (&["siren.scale_factor"], sc::siren_scale),
        (&["siren.facing_delta", "siren.facing_side_note"], sc::siren_facing),
        (&["siren.light_id_leftover"], sc::siren_light_ids),
        (&["siren.colour_preset"], sc::siren_colours),
        (&["siren.rotator_preset"], sc::siren_rotator),
        (&["siren.rows.over_limit", "siren.limit.newer"], sc::siren_row_limit),
        (&["siren.pattern_no_bone", "siren.bone_no_pattern"], sc::siren_rows),
        (&["joint.no_collision"], sc::joint_collision),
        (&["joint.slide_not_exported"], sc::joint_slide),
        (&["meta.layout_unknown"], sc::meta_layout),
        (&["meta.game_name"], sc::meta_game_name),
        (&["pkg.layout_parity"], sc::pkg_parity),
    ]
}

use super::scene as sc;

/// Run every enabled check on the scene (no folder scan, no package folders).
pub fn run_checks(scene: &Scene, settings: &CheckSettings) -> Vec<CheckFinding> {
    run_checks_with(scene, &CheckContext::default(), settings)
}

/// [`run_checks`] with optional inputs. Only checks of this module run here; the older panels'
/// findings come in through [`from_health`] / [`from_rig`] / [`from_collision`] and
/// `upfit_kits::checks` and are filtered with [`CheckSettings::apply`].
pub fn run_checks_with(scene: &Scene, cx: &CheckContext, settings: &CheckSettings) -> Vec<CheckFinding> {
    let mut c = Ctx { scene, cx, out: vec![] };
    let fx = sc::facts(scene);
    for (ids, f) in checks() {
        if ids.iter().any(|id| settings.enabled(id)) {
            f(&mut c, &fx);
        }
    }
    settings.apply(c.out)
}

/// Health report findings in the shared shape (targets attached).
pub fn from_health(rep: &crate::health::HealthReport) -> Vec<CheckFinding> {
    rep.findings
        .iter()
        .enumerate()
        .map(|(i, f)| CheckFinding {
            check: info(&f.id).map(|c| c.id.to_string()).unwrap_or_else(|| f.id.clone()),
            hint: info(&f.id).map(|c| c.fix_hint.to_string()).unwrap_or_default(),
            finding: f.clone(),
            targets: rep.targets_for(i).cloned().unwrap_or_default(),
            meta: vec![],
        })
        .collect()
}

fn legacy(scene: &Scene, rule: &str, sev: Severity, message: String, node: Option<usize>) -> CheckFinding {
    let reg = info(rule);
    let mut f = F::new(rule, message).sev(sev);
    f.f.finding.source = reg.map(|c| c.source.to_string()).unwrap_or_default();
    if let Some(n) = node.filter(|&n| n < scene.nodes.len()) {
        f = f.node(scene, n);
    }
    f.f
}

/// Rig panel findings in the shared shape.
pub fn from_rig(scene: &Scene, rep: &crate::rig_check::RigReport) -> Vec<CheckFinding> {
    rep.findings.iter().map(|f| legacy(scene, f.rule, super::severity_from_rig(f.severity), f.message.clone(), f.node)).collect()
}

/// Collision panel findings in the shared shape.
pub fn from_collision(scene: &Scene, fs: &[crate::collision_edit::ColFinding]) -> Vec<CheckFinding> {
    fs.iter().map(|f| legacy(scene, f.rule, super::severity_from_rig(f.severity), f.message.clone(), f.node)).collect()
}

/// A one-click fix for `finding`, computed on `scene` as it is now (apply fixes one at a time
/// and re-run the checks; each fix is one undo step).
pub fn fix_for(scene: &Scene, finding: &CheckFinding, cx: &CheckContext) -> Option<Fix> {
    super::fixes::fix_for(scene, finding, cx)
}

/// Every fix of one check as ONE undo step: fixes are computed one at a
/// time on a working copy (re-running the checks after each), so the edits in the returned
/// `Batch` are valid in sequence. None when the check has no fixable finding.
pub fn fix_all(scene: &Scene, check: &str, cx: &CheckContext, settings: &CheckSettings) -> Option<Fix> {
    let mut work = scene.clone_without_textures();
    let mut edits = vec![];
    let mut labels = vec![];
    let mut last = usize::MAX;
    for _ in 0..256 {
        let all = run_checks_with(&work, cx, settings);
        let left = all.iter().filter(|f| f.check == check).count();
        if left >= last {
            break; // a fix that does not clear its finding: stop instead of looping
        }
        last = left;
        let Some(fx) = all.iter().filter(|f| f.check == check).find_map(|f| fix_for(&work, f, cx)) else { break };
        if fx.edit.apply(&mut work).is_err() {
            break;
        }
        labels.push(fx.label);
        edits.push(fx.edit);
    }
    match edits.len() {
        0 => None,
        1 => Some(Fix { label: labels.remove(0), edit: edits.remove(0) }),
        n => Some(Fix { label: format!("{n} fixes: {}", labels.join("; ")), edit: upfit_scene::edit::SceneEdit::Batch { label: format!("fix all {check}"), edits } }),
    }
}
