use super::*;

#[test]
fn registry_ids_unique_and_complete() {
    let mut seen = std::collections::BTreeSet::new();
    for c in registry() {
        assert!(seen.insert(c.id), "duplicate id {}", c.id);
        assert!(!c.title.is_empty() && !c.explanation.is_empty() && !c.fix_hint.is_empty() && !c.source.is_empty(), "{}", c.id);
        // error level only where the game breaks or the export is invalid
        if c.origin == Origin::Checks && !["siren.id.undefined", "siren.id.reserved"].contains(&c.id) {
            assert!(c.default_severity != Severity::Severe, "{} must not default to error", c.id);
        }
    }
}

#[test]
fn guide_rules_link_to_their_page() {
    for c in registry_table() {
        for l in c.learn {
            assert!(!l.title.is_empty() && (l.url.starts_with("https://www.modding-forum.com/guide/") || l.url.starts_with("https://docs.wildfyr.net/c/")), "{}: {}", c.id, l.url);
        }
        // every rule taken from a guide says where to read it
        if c.source.contains("(guide") {
            assert!(!c.learn.is_empty(), "{} cites a guide without a link", c.id);
        }
    }
    assert_eq!(info("mat.dirt_reuses_diffuse").unwrap().learn[0].title, "Dirt Maps");
}

#[test]
fn info_resolves_patterns_and_families() {
    assert_eq!(info("lod.l2.triangles").unwrap().id, "lod.lN.triangles");
    assert_eq!(info("29/light id").unwrap().id, "29/*");
    assert_eq!(info("30/joint range").unwrap().id, "30/joint*");
    assert_eq!(info("63/K19").unwrap().id, "63/K19");
    assert_eq!(info("63/K04").unwrap().id, "63/*");
    assert_eq!(info("19/R4").unwrap().id, "19/*");
    assert!(info("nope").is_none());
}

#[test]
fn settings_roundtrip_and_overrides() {
    let mut s = CheckSettings::default();
    assert!(s.enabled("tex.count.4k"));
    assert!(!s.enabled("siren.colour_preset"));
    s.set_enabled("tex.count.4k", false);
    s.set_severity("lod.l3.triangles", Some(Severity::Info));
    assert!(!s.enabled("tex.count.4k"));
    assert_eq!(s.severity("lod.l1.triangles", Severity::Warning), Severity::Info);
    let j = s.to_json();
    assert_eq!(CheckSettings::from_json(&j).unwrap(), s);
    // back to default removes the entry
    s.set_enabled("tex.count.4k", true);
    assert!(!s.checks.contains_key("tex.count.4k"));
    let mut scene = Scene::default();
    let e = s.edit(&scene).unwrap();
    e.apply(&mut scene).unwrap();
    assert_eq!(CheckSettings::from_scene(&scene), s);
    assert!(s.edit(&scene).is_none());
    s.reset();
    let e = s.edit(&scene).unwrap();
    e.apply(&mut scene).unwrap();
    assert!(scene.prop(PROP_SETTINGS).is_none());
}

#[test]
fn settings_filter_health() {
    let mut rep = crate::health::HealthReport::default();
    let f = |id: &str| Finding { id: id.into(), severity: Severity::Warning, message: "m".into(), measured: 0.0, reference: 0.0, unit: String::new(), source: String::new(), subject: None };
    rep.findings = vec![f("tex.npot"), f("lod.l1.triangles")];
    rep.targets = vec![FindingTargets { finding: 1, id: "lod.l1.triangles".into(), level: Some(1), ..Default::default() }];
    let mut s = CheckSettings::default();
    s.set_enabled("tex.npot", false);
    s.apply_health(&mut rep);
    assert_eq!(rep.findings.len(), 1);
    assert_eq!(rep.targets[0].finding, 0);
}
