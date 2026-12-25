//! Vanilla per-LOD triangle / vertex medians (by vehicle class) and envelope maxima
//! for the model health report. Reads the gitignored extracted corpus, writes the committed
//! table `crates/upfit-export/data/health_vanilla.json` that `health::Thresholds::default` embeds.
//!
//! `cargo run -p upfit-export --release --example health_corpus -- docs/dev/reports/raw/vanilla/all/rsc docs/dev/reports/raw/vanilla/raw crates/upfit-export/data/health_vanilla.json`
//!
//! Slots: L0 = `<name>_hi.yft` High, L1..L4 = `<name>.yft` High/Med/Low/VLow (exporter mapping).
//! Class = `vehicleClass` from the base + update vehicles.meta (DLC cars without a
//! readable meta only count towards `all`). Stub/placeholder yft (no L1 geometry) are skipped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::json;
use upfit_export::health::measure::{measure_yft, measure_ytd};

fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f64 * p).round() as usize]
}

#[derive(Default, Clone)]
struct Car {
    tris: [f64; 5],
    verts: [f64; 5],
    geoms: [f64; 5],
    shaders: f64,
    bones: f64,
    max_vb: f64,
    max_ib: f64,
    tex_bytes: f64,
    ytd_bytes: f64,
    max_dim: f64,
    col_polys: f64,
    col_bounds: f64,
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

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let rsc = PathBuf::from(&a[0]);
    let cls = classes(Path::new(&a[1]));
    let out = PathBuf::from(&a[2]);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&rsc).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| {
        let n = p.file_name().unwrap().to_string_lossy().to_string();
        n.ends_with(".yft") && !n.ends_with("_hi.yft")
    }).collect();
    files.sort();
    let mut by_class: BTreeMap<String, Vec<Car>> = BTreeMap::new();
    let (mut skipped, mut used) = (0, 0);
    let (mut tex_n, mut tex_npot, mut tex_bc_single) = (0usize, 0usize, 0usize);
    for f in &files {
        let n = f.file_name().unwrap().to_string_lossy().to_string();
        let stem = n.trim_end_matches(".yft");
        let model = stem.rsplit("__").next().unwrap().to_ascii_lowercase();
        let Ok(b) = std::fs::read(f) else { continue };
        let Ok(m) = measure_yft(&b, &n) else {
            skipped += 1;
            continue;
        };
        if m.slots[0].0 == 0 {
            skipped += 1;
            continue;
        }
        let mut c = Car::default();
        for i in 0..4 {
            c.tris[i + 1] = m.slots[i].0 as f64;
            c.verts[i + 1] = m.slots[i].1 as f64;
            c.geoms[i + 1] = m.slots[i].2 as f64;
        }
        let hi = rsc.join(format!("{stem}_hi.yft"));
        let mut bufs = m.buffers.clone();
        let mut shaders = m.shaders;
        match std::fs::read(&hi).ok().and_then(|b| measure_yft(&b, "hi").ok()) {
            Some(h) => {
                c.tris[0] = h.slots[0].0 as f64;
                c.verts[0] = h.slots[0].1 as f64;
                c.geoms[0] = h.slots[0].2 as f64;
                bufs.extend(h.buffers);
                shaders = shaders.max(h.shaders);
            }
            None => {
                c.tris[0] = c.tris[1];
                c.verts[0] = c.verts[1];
                c.geoms[0] = c.geoms[1];
            }
        }
        c.shaders = shaders as f64;
        c.bones = m.bones.len() as f64;
        c.max_vb = bufs.iter().map(|b| b.vertex_bytes).max().unwrap_or(0) as f64;
        c.max_ib = bufs.iter().map(|b| b.index_bytes).max().unwrap_or(0) as f64;
        c.col_polys = m.collision.polygons as f64;
        c.col_bounds = m.collision.bounds as f64;
        for (suf, base) in [(".ytd", true), ("+hi.ytd", false)] {
            if let Some(t) = std::fs::read(rsc.join(format!("{stem}{suf}"))).ok().and_then(|b| measure_ytd(&b, suf).ok()) {
                let bytes: u64 = t.iter().map(|x| x.bytes).sum();
                tex_n += t.len();
                tex_npot += t.iter().filter(|x| x.non_power_of_two).count();
                tex_bc_single += t.iter().filter(|x| x.no_mips).count();
                c.tex_bytes += bytes as f64;
                if base {
                    c.ytd_bytes = bytes as f64;
                }
                c.max_dim = c.max_dim.max(t.iter().map(|x| x.width.max(x.height)).max().unwrap_or(0) as f64);
            }
        }
        used += 1;
        let class = cls.get(&model).cloned().unwrap_or_else(|| "unknown".into());
        by_class.entry(class).or_default().push(c.clone());
        by_class.entry("all".into()).or_default().push(c);
    }
    let mut classes_out = vec![];
    for (class, cars) in &by_class {
        if class == "unknown" {
            continue;
        }
        let col = |f: &dyn Fn(&Car) -> f64| cars.iter().map(f).collect::<Vec<f64>>();
        let lod = |k: usize, f: &dyn Fn(&Car, usize) -> f64, which: &str| -> f64 {
            let mut v = col(&|c| f(c, k));
            match which {
                "median" => median(&mut v),
                _ => pct(&mut v, 1.0),
            }
        };
        let tris: Vec<f64> = (0..5).map(|k| lod(k, &|c, k| c.tris[k], "median")).collect();
        let verts: Vec<f64> = (0..5).map(|k| lod(k, &|c, k| c.verts[k], "median")).collect();
        let tmax: Vec<f64> = (0..5).map(|k| lod(k, &|c, k| c.tris[k], "max")).collect();
        classes_out.push(json!({"class": class, "samples": cars.len(), "triangles": tris, "vertices": verts, "triangles_max": tmax}));
    }
    let all = &by_class["all"];
    let stat = |f: &dyn Fn(&Car) -> f64| {
        let mut v: Vec<f64> = all.iter().map(f).collect();
        json!({"median": median(&mut v.clone()), "p90": pct(&mut v.clone(), 0.9), "p99": pct(&mut v.clone(), 0.99), "max": pct(&mut v, 1.0)})
    };
    let doc = json!({
        "source": format!("examples/health_corpus over docs/dev/reports/raw/vanilla/all/rsc ({used} vehicle yft, {skipped} stub/unreadable skipped); classes from the base+update vehicles.meta"),
        "cars": used,
        "textures": {"count": tex_n, "non_power_of_two": tex_npot, "block_compressed_without_mips": tex_bc_single},
        "classes": classes_out,
        "envelope": {
            "shaders": stat(&|c| c.shaders),
            "bones": stat(&|c| c.bones),
            "geometries_l0": stat(&|c| c.geoms[0]),
            "max_vertex_buffer_bytes": stat(&|c| c.max_vb),
            "max_index_buffer_bytes": stat(&|c| c.max_ib),
            "texture_bytes": stat(&|c| c.tex_bytes),
            "ytd_bytes": stat(&|c| c.ytd_bytes),
            "max_texture_dim": stat(&|c| c.max_dim),
            "collision_polygons": stat(&|c| c.col_polys),
            "collision_bounds": stat(&|c| c.col_bounds),
        }
    });
    std::fs::write(&out, serde_json::to_string_pretty(&doc).unwrap() + "\n").unwrap();
    println!("{used} cars ({skipped} skipped), {} classes -> {}", classes_out.len(), out.display());
}
