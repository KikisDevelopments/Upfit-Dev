//! Kit findings in the shared check shape: `upfit_export::checks` lists the kit
//! rules (`63/*`, `63/K19`) in its registry; this converts [`crate::validate`] output so the
//! app can show, switch off and re-grade them with the same `CheckSettings`.

use upfit_export::checks::{self, CheckFinding, Finding, FindingTargets, MetaTarget, Severity, TargetNode};
use upfit_scene::Scene;

use crate::scan::IdScan;
use crate::validate;

fn sev(s: validate::Severity) -> Severity {
    match s {
        validate::Severity::Error => Severity::Severe,
        validate::Severity::Warning => Severity::Warning,
        validate::Severity::Info => Severity::Info,
    }
}

/// Kit findings -> shared findings (registry id `63/K19`, `63/K21` or the `63/*` family).
pub fn from_kits(scene: &Scene, fs: &[validate::Finding]) -> Vec<CheckFinding> {
    fs.iter()
        .map(|f| {
            let reg = checks::info(f.code);
            let mut targets = FindingTargets { id: f.code.into(), ..Default::default() };
            for &n in f.nodes.iter().filter(|&&n| n < scene.nodes.len()) {
                targets.nodes.push(TargetNode { node: n, name: scene.nodes[n].name.clone(), triangles: scene.nodes[n].mesh.map(|m| scene.meshes[m].triangle_count()).unwrap_or(0), share: 0.0 });
            }
            let mut meta = vec![];
            if let Some(k) = f.kit {
                let field = match f.entry {
                    Some(e) => format!("kits[{k}].visibleMods[{e}]"),
                    None => format!("kits[{k}]"),
                };
                meta.push(MetaTarget { file: "carcols".into(), field, siren_row: None });
            }
            if f.code == "63/K19" {
                meta.push(MetaTarget { file: "carcols".into(), field: "id".into(), siren_row: None });
            }
            CheckFinding {
                check: reg.map(|c| c.id.to_string()).unwrap_or_else(|| f.code.to_string()),
                finding: Finding { id: f.code.into(), severity: sev(f.severity), message: f.message.clone(), measured: 0.0, reference: 0.0, unit: String::new(), source: reg.map(|c| c.source.to_string()).unwrap_or_default(), subject: None },
                hint: f.hint.clone(),
                targets,
                meta,
            }
        })
        .collect()
}

/// Siren ids of other cars from a folder scan, for `CheckContext::other_siren_ids` (the
/// "pick a free siren id" fix avoids them).
pub fn context_from_scan(scan: &IdScan) -> Vec<(u32, String)> {
    scan.sirens.iter().map(|u| (u.id, u.file.display().to_string())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kit_findings_convert_and_filter() {
        let scene = Scene::default();
        let f = validate::Finding { code: "63/K19", severity: validate::Severity::Warning, message: "Siren setting id 150 is also used by x.".into(), hint: "h".into(), kit: None, entry: None, nodes: vec![] };
        let g = validate::Finding { code: "63/K04", severity: validate::Severity::Error, message: "m".into(), hint: "h".into(), kit: Some(0), entry: None, nodes: vec![] };
        let out = from_kits(&scene, &[f, g]);
        assert_eq!(out[0].check, "63/K19");
        assert_eq!(out[1].check, "63/*");
        assert_eq!(out[1].finding.severity, Severity::Severe);
        assert_eq!(out[1].meta[0].field, "kits[0]");
        let mut s = checks::CheckSettings::default();
        s.set_enabled("63/K19", false);
        assert_eq!(s.apply(out).len(), 1);
        let scan = IdScan { sirens: vec![crate::scan::UsedId { id: 150, name: String::new(), file: "a/carcols.meta".into() }], ..Default::default() };
        assert_eq!(context_from_scan(&scan)[0].0, 150);
    }
}
