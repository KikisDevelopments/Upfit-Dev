//! Vanilla LOD statistics for auto-LOD targets and default rules.
//!
//! `cargo run -p upfit-lod --release --example lod_corpus -- docs/dev/reports/raw/vanilla/all/rsc docs/dev/reports/raw/vanilla/raw crates/upfit-lod/data/lod_vanilla.json`
//!
//! Per car (`<name>.yft` + `<name>_hi.yft`, slots: L0 = `_hi` High, L1..L4 =
//! base High/Med/Low/VLow): triangles per level of the skinned model, split per bone through
//! the vertex blend index (bone = byte 2, D3DCOLOR order) and grouped into part categories by
//! bone name (`upfit_lod::classify::category_from_name`). Writes derived statistics only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use upfit_lod::classify::{category_from_name, PartCategory};
use upfit_lod::targets::{CategoryStats, ClassStats, VanillaLod};

fn median(v: &mut Vec<f64>) -> f64 {
    pct(v, 0.5)
}
fn pct(v: &mut Vec<f64>, p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let x = (v.len() - 1) as f64 * p;
    let (lo, hi) = (x.floor() as usize, x.ceil() as usize);
    v[lo] + (v[hi] - v[lo]) * (x - lo as f64)
}

fn classes(meta_dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for f in ["common_data_levels_gta5_vehicles.meta", "update_update_common_data_levels_gta5_vehicles.meta"] {
        let Ok(t) = std::fs::read_to_string(meta_dir.join(f)) else { continue };
        let Ok(v) = upfit_meta::vehicles::VehiclesMeta::parse(&t) else { continue };
        for (i, m) in v.model_names().iter().enumerate() {
            if let Some(c) = v.get(i, "vehicleClass") {
                out.insert(m.to_ascii_lowercase(), c);
            }
        }
    }
    out
}

/// Triangles per bone name of one drawable LOD slot.
fn per_bone(y: &upfit_rage::Yft, slot: usize) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    let Some(d) = y.drawable() else { return out };
    let bones: Vec<String> = d.bones().iter().map(|b| b.name.to_ascii_lowercase()).collect();
    for m in d.lod_models(slot) {
        for g in &m.geometries {
            let Some(vb) = g.vertex_buffer.as_ref() else { continue };
            let Some(ib) = g.index_buffer.as_ref() else { continue };
            let bi = vb.read_bytes4(2);
            for t in ib.indices.chunks_exact(3) {
                let b = match &bi {
                    Some(b) => b.get(t[0] as usize).map(|x| x[2] as usize).unwrap_or(0),
                    None => 0,
                };
                let name = bones.get(b).cloned().unwrap_or_else(|| "?".into());
                *out.entry(name).or_default() += 1;
            }
        }
    }
    out
}

fn cat_key(c: PartCategory) -> String {
    serde_json::to_value(c).unwrap().as_str().unwrap().to_string()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let rsc = PathBuf::from(&a[0]);
    let cls = classes(Path::new(&a[1]));
    let out = PathBuf::from(&a[2]);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&rsc)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy().to_string();
            n.ends_with(".yft") && !n.ends_with("_hi.yft")
        })
        .collect();
    files.sort();
    // per class: per-car totals
    let mut by_class: BTreeMap<String, Vec<[f64; 5]>> = BTreeMap::new();
    // per category: per (car) [tris per level] and the car's totals
    let mut by_cat: BTreeMap<String, Vec<([f64; 5], [f64; 5])>> = BTreeMap::new();
    let (mut used, mut skipped) = (0, 0);
    for f in &files {
        let n = f.file_name().unwrap().to_string_lossy().to_string();
        let stem = n.trim_end_matches(".yft");
        let model = stem.rsplit("__").next().unwrap().to_ascii_lowercase();
        let Ok(y) = std::fs::read(f).map_err(|e| e.to_string()).and_then(|b| upfit_rage::Yft::read(&b).map_err(|e| e.to_string())) else {
            skipped += 1;
            continue;
        };
        let mut levels: [BTreeMap<String, usize>; 5] = Default::default();
        for i in 0..4 {
            levels[i + 1] = per_bone(&y, i);
        }
        if levels[1].values().sum::<usize>() == 0 {
            skipped += 1;
            continue;
        }
        levels[0] = match std::fs::read(rsc.join(format!("{stem}_hi.yft"))).ok().and_then(|b| upfit_rage::Yft::read(&b).ok()) {
            Some(h) => per_bone(&h, 0),
            None => levels[1].clone(),
        };
        let tot: [f64; 5] = std::array::from_fn(|l| levels[l].values().sum::<usize>() as f64);
        if tot[0] == 0.0 {
            skipped += 1;
            continue;
        }
        used += 1;
        let class = cls.get(&model).cloned().unwrap_or_else(|| "unknown".into()).to_ascii_lowercase();
        by_class.entry(class).or_default().push(tot);
        by_class.entry("all".into()).or_default().push(tot);
        let mut cat: BTreeMap<String, [f64; 5]> = BTreeMap::new();
        for (l, m) in levels.iter().enumerate() {
            for (bone, t) in m {
                let c = category_from_name(bone).unwrap_or(PartCategory::Other);
                cat.entry(cat_key(c)).or_default()[l] += *t as f64;
            }
        }
        for (c, t) in cat {
            if t[0] > 0.0 {
                by_cat.entry(c).or_default().push((t, tot));
            }
        }
    }
    let mut v = VanillaLod {
        source: format!("examples/lod_corpus over {} ({used} vehicle yft used, {skipped} stub/unreadable skipped); classes from base+update vehicles.meta; per-bone split by blend index", rsc.display()),
        cars: used,
        ..Default::default()
    };
    for (class, cars) in &by_class {
        if class == "unknown" {
            continue;
        }
        let mut s = ClassStats { n: cars.len(), ..Default::default() };
        for l in 0..5 {
            let mut t: Vec<f64> = cars.iter().map(|c| c[l]).collect();
            s.median_tris[l] = median(&mut t).round() as usize;
            let mut r: Vec<f64> = cars.iter().map(|c| c[l] / c[0]).collect();
            s.median_ratio[l] = median(&mut r) as f32;
            s.p25_ratio[l] = pct(&mut r, 0.25) as f32;
            s.p75_ratio[l] = pct(&mut r, 0.75) as f32;
            s.has_level[l] = cars.iter().filter(|c| c[l] > 0.0).count() as f32 / cars.len() as f32;
        }
        v.classes.insert(class.clone(), s);
    }
    for (c, rows) in &by_cat {
        let mut s = CategoryStats { n: rows.len(), ..Default::default() };
        for l in 0..5 {
            s.present[l] = rows.iter().filter(|r| r.0[l] > 0.0).count() as f32 / rows.len() as f32;
            // weight = (category ratio LN/L0) / (car ratio LN/L0), where the category is present
            let mut w: Vec<f64> = rows.iter().filter(|r| r.0[l] > 0.0 && r.1[l] > 0.0).map(|r| (r.0[l] / r.0[0]) / (r.1[l] / r.1[0])).collect();
            s.weight[l] = median(&mut w) as f32;
            let mut r: Vec<f64> = rows.iter().filter(|r| r.0[l] > 0.0).map(|r| r.0[l] / r.0[0]).collect();
            s.median_ratio[l] = median(&mut r) as f32;
        }
        v.categories.insert(c.clone(), s);
    }
    std::fs::write(&out, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
    eprintln!("{used} cars, {skipped} skipped -> {}", out.display());
}
