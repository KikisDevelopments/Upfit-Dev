//! Every texture of a car's own `.ytd` survives import, project and export, also when no material
//! names it: the game picks liveries by their number.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use upfit_export::{export_vehicle, ExportOptions};
use upfit_import::import_to_scene;
use upfit_rage::Ytd;
use upfit_scene::{Scene, Texture};

fn car() -> Option<PathBuf> {
    let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/dev/reports/raw/lore-police2");
    if d.join("police2.yft").is_file() && d.join("police2.ytd").is_file() {
        return Some(d);
    }
    eprintln!("skip: data missing: {}", d.display());
    None
}

/// name -> (format, width, height, levels, pixel bytes), in file order.
type Dict = Vec<(String, (String, u16, u16, u8, Vec<u8>))>;

fn dict(b: &[u8]) -> Dict {
    Ytd::read(b).unwrap().dictionary.textures.iter().map(|t| (t.name().to_ascii_lowercase(), (t.format.name().to_string(), t.width, t.height, t.levels, t.data.clone()))).collect()
}

#[test]
fn the_cruiser_keeps_its_eight_liveries() {
    let Some(d) = car() else { return };
    let (scene, _) = import_to_scene(&[d.join("police2.yft")], &Default::default()).unwrap();
    // through a saved project, as the app and the CLI do it
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("liveries_{}.upfit", std::process::id()));
    let mut p = upfit_project::Project::create(&dir, scene).unwrap();
    p.save().unwrap();
    drop(p);
    let scene = upfit_project::Project::open(&dir).unwrap().into_scene();
    let _ = std::fs::remove_dir_all(&dir);
    let out = export_vehicle(&scene, &ExportOptions { name: "mycar".into(), ..Default::default() }).unwrap();
    for suf in [".ytd", "+hi.ytd"] {
        let want = dict(&std::fs::read(d.join(format!("police2{suf}"))).unwrap());
        let got = dict(&out.files.iter().find(|f| f.0 == format!("mycar{suf}")).unwrap().1);
        let names = |x: &Dict| x.iter().map(|t| t.0.clone()).collect::<Vec<_>>();
        assert_eq!(names(&got), names(&want), "{suf}");
        assert!(got == want, "{suf}: pixels, formats, sizes and mip levels are the original's");
    }
    for n in 1..=8 {
        let name = format!("policenew_sign_{n}");
        assert!(out.report.textures_written.iter().any(|t| t.starts_with(&format!("{name} "))), "{name}: {:?}", out.report.textures_written);
        assert_eq!(out.report.textures_unused.contains(&name), n != 1, "{name}");
    }
}

fn tex(name: &str, dictionary: &str, source_id: Option<u32>) -> Texture {
    let mut dds = vec![0u8; 128];
    dds[..4].copy_from_slice(b"DDS ");
    dds[84..88].copy_from_slice(b"DXT5");
    dds.extend((0..16 * 16 + 4 * 16 + 16).map(|i| (i % 251) as u8));
    Texture { name: name.into(), format: "DXT5".into(), width: 16, height: 16, mip_levels: 3, dds: Some(dds), dictionary: dictionary.into(), source_id: source_id.map(Into::into) }
}

/// Hand-made: what counts as the car's own, and what stays out.
#[test]
fn which_textures_are_carried() {
    let used = std::collections::BTreeSet::from(["car_sign_1".to_string()]);
    let build = |t: Vec<Texture>| {
        let mut rep = Default::default();
        let s = Scene { textures: t, ..Default::default() };
        let y = upfit_export::ytd::build_ytd(&s, &used, &mut rep).unwrap();
        let mut n: Vec<String> = dict(&y).into_iter().map(|t| t.0).collect();
        n.sort();
        (n, rep.unused)
    };
    // an opened car: everything of its own dictionary, nothing of the shared one
    let (n, unused) = build(vec![tex("car_sign_1", "car.ytd", None), tex("car_sign_2", "car.ytd", None), tex("car_cloth", "car.ytd", None), tex("tyre", "vehshare.ytd", None)]);
    assert_eq!(n, ["car_cloth", "car_sign_1", "car_sign_2"]);
    assert_eq!(unused, ["car_sign_2", "car_cloth"]);
    // a .z3d or a picture the author added: only the other numbers of a livery in use
    let (n, _) = build(vec![tex("car_sign_1.png", "", None), tex("car_sign_2.png", "", None), tex("leftover.png", "", None), tex("other_sign_2.png", "", None)]);
    assert_eq!(n, ["car_sign_1", "car_sign_2"]);
}

#[test]
fn a_missing_livery_is_reported() {
    let find = |s: &Scene| -> Vec<String> { upfit_export::checks::run_checks(s, &Default::default()).into_iter().filter(|f| f.check == "tex.livery_incomplete").map(|f| f.finding.message).collect() };
    let mut s = Scene { name: "car".into(), textures: vec![tex("car_sign_1", "car.ytd", None), tex("car_sign_2", "car.ytd", None)], ..Default::default() };
    assert!(find(&s).is_empty());
    let meta: BTreeMap<String, String> = upfit_meta_set("car", 8);
    s.props.push(("upfit.meta.carvariations".into(), meta["carvariations.meta"].clone()));
    let f = find(&s);
    assert!(f.len() == 1 && f[0].contains("missing 3, 4, 5, 6, 7, 8"), "{f:?}");
    s.props.clear();
    s.textures.remove(0);
    s.textures.push(tex("car_sign_3", "car.ytd", None));
    let f = find(&s);
    assert!(f.len() == 1 && f[0].contains("it has 2, 3, missing 1"), "{f:?}");
}

/// The stock metadata with livery `n` switched on.
fn upfit_meta_set(name: &str, n: usize) -> BTreeMap<String, String> {
    use upfit_meta::carvariations::CarVariationsMeta;
    let mut set = upfit_meta::template::police_set(name, 113);
    let mut c = CarVariationsMeta::parse(&set["carvariations.meta"]).unwrap();
    let mut v = c.variation(0).unwrap();
    for k in &mut v.colors {
        k.liveries = (1..=n).map(|i| i == n).collect();
    }
    c.set_variation(0, &v);
    set.insert("carvariations.meta".into(), c.to_string());
    set
}
