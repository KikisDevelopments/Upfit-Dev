//! Vehicle shader catalogue measured from the vanilla corpus.
//!
//! ```text
//! cargo run -p upfit-rage --release --example shader_catalog -- \
//!     docs/dev/reports/raw/vanilla/all/rsc docs/dev/reports/raw/vanilla/hash_dict.json docs/dev/reports/raw/shader_catalog.json
//! ```
//!
//! For every shader (by name hash) used by the main drawable of every `.yft`: file / geometry
//! counts, draw bucket(s), parameter signatures in order, per-parameter value statistics
//! (all files and the police family), texture bindings (own `.ytd` vs shared dictionary),
//! vertex declarations per LOD, and vertex-colour histograms. Read-only over game data.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde_json::{json, Value};
use upfit_rage::drawable::ParamValue;
use upfit_rage::{joaat, Yft, Ytd};

type Counter<K> = BTreeMap<K, usize>;

fn bump<K: Ord>(m: &mut Counter<K>, k: K) {
    *m.entry(k).or_default() += 1;
}

fn top<K: Ord + Clone + serde::Serialize>(m: &Counter<K>, n: usize) -> Value {
    let mut v: Vec<(&K, &usize)> = m.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    Value::Array(v.into_iter().take(n).map(|(k, c)| json!([k, c])).collect())
}

fn stats(vals: &[f32]) -> Value {
    if vals.is_empty() {
        return Value::Null;
    }
    let mut v = vals.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut modes: Counter<u32> = BTreeMap::new();
    for x in &v {
        bump(&mut modes, x.to_bits());
    }
    let (mb, mc) = modes.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|(k, c)| (*k, *c)).unwrap();
    json!({"n": v.len(), "min": v[0], "max": v[v.len()-1], "median": v[v.len()/2], "mode": f32::from_bits(mb), "mode_n": mc, "distinct": modes.len()})
}

fn is_police(stem: &str) -> bool {
    ["police", "sheriff", "fbi", "riot", "pranger", "pol", "lguard"].iter().any(|p| stem.starts_with(p))
}

#[derive(Default)]
struct ParamAcc {
    hash: u32,
    types: Counter<u8>,
    unk: Counter<String>,
    positions: Counter<usize>,
    instances: usize,
    vals: Vec<Vec<f32>>,
    pvals: Vec<Vec<f32>>,
    nvals: Vec<Vec<f32>>,
    vecs: Counter<String>,
    pvecs: Counter<String>,
    nvecs: Counter<String>,
    // textures
    tex_own: usize,
    tex_shared: usize,
    tex_embedded: usize,
    tex_unresolved: usize,
    tex_other_veh: usize,
    tex_empty: usize,
    tex_names: BTreeMap<String, TexUse>,
    formats: Counter<String>,
    sizes: Counter<String>,
}

#[derive(Default)]
struct TexUse {
    count: usize,
    own: usize,
    dicts: Counter<String>,
    example: String,
}

#[derive(Default)]
struct DeclAcc {
    geoms: usize,
    verts: u64,
    by_lod: Counter<usize>,
    by_kind: Counter<String>,
    flags: u32,
    types: u64,
    stride: u16,
    type_name: String,
    layout: Vec<String>,
}

#[derive(Default)]
struct ColAcc {
    geoms: usize,
    verts: u64,
    hist: Vec<[u64; 256]>,
    white_rgb: u64,
}

#[derive(Default)]
struct ShAcc {
    hash: u32,
    files: BTreeSet<String>,
    stems: BTreeSet<String>,
    files_by_kind: Counter<String>,
    instances: usize,
    instances_by_kind: Counter<String>,
    buckets: Counter<u8>,
    bucket_masks: Counter<String>,
    file_hashes: Counter<u32>,
    tex_param_counts: Counter<u8>,
    param_size: Counter<String>,
    sigs: BTreeMap<String, (usize, Vec<(u32, u8)>)>,
    params: BTreeMap<u32, ParamAcc>,
    geoms: usize,
    geoms_by_lod: Counter<usize>,
    geoms_by_kind: Counter<String>,
    geoms_kind_lod: Counter<String>,
    unused_instances: usize,
    verts: u64,
    decls: BTreeMap<String, DeclAcc>,
    col: [ColAcc; 2],
    police_files: usize,
    shaders_per_file_pairs: Counter<String>,
}

fn pretty_hex(v: &[f32]) -> String {
    v.iter().map(|x| format!("{x}")).collect::<Vec<_>>().join(",")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (dir, dict_path, out) = (&args[1], &args[2], &args[3]);
    let dict: HashMap<String, String> = serde_json::from_slice(&std::fs::read(dict_path).unwrap()).unwrap();
    let name_of = |h: u32| -> Option<String> { dict.get(&h.to_string()).cloned() };

    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.sort();
    let yfts: Vec<_> = files.iter().filter(|p| p.extension().map(|e| e == "yft").unwrap_or(false)).cloned().collect();
    let ytds: Vec<_> = files.iter().filter(|p| p.extension().map(|e| e == "ytd").unwrap_or(false)).cloned().collect();
    let fname = |p: &Path| p.file_name().unwrap().to_string_lossy().to_string();

    // vehicle stems (for "own ytd" vs shared dictionary classification)
    let mut veh_stems: BTreeSet<String> = BTreeSet::new();
    for p in &yfts {
        let n = fname(p);
        let rest = n.split("__").nth(1).unwrap_or(&n).trim_end_matches(".yft").to_string();
        veh_stems.insert(rest.trim_end_matches("_hi").to_string());
    }

    // read every ytd once: path name -> textures (lower name, format, w, h, levels)
    struct Tex {
        name: String,
        fmt: String,
        w: u16,
        h: u16,
    }
    let mut ytd_tex: HashMap<String, Vec<Tex>> = HashMap::new();
    let mut shared_idx: HashMap<String, BTreeSet<String>> = HashMap::new(); // texture -> shared dict names
    let mut shared_dicts: BTreeMap<String, usize> = BTreeMap::new();
    let mut veh_idx: HashMap<String, BTreeSet<String>> = HashMap::new(); // texture -> vehicle ytd stems
    let mut ytd_fail = 0;
    for p in &ytds {
        let n = fname(p);
        let Ok(bytes) = std::fs::read(p) else { continue };
        let Ok(y) = Ytd::read(&bytes) else {
            ytd_fail += 1;
            continue;
        };
        let texs: Vec<Tex> = y
            .dictionary
            .textures
            .iter()
            .map(|t| Tex { name: t.name().to_ascii_lowercase(), fmt: t.format_name.clone(), w: t.width, h: t.height })
            .collect();
        let rest = n.split("__").nth(1).unwrap_or(&n).trim_end_matches(".ytd").to_string();
        let base_stem = rest.trim_end_matches("+hi").to_string();
        if veh_stems.contains(&base_stem) {
            for t in &texs {
                veh_idx.entry(t.name.clone()).or_default().insert(rest.clone());
            }
        } else {
            *shared_dicts.entry(rest.clone()).or_default() += texs.len();
            for t in &texs {
                shared_idx.entry(t.name.clone()).or_default().insert(rest.clone());
            }
        }
        ytd_tex.insert(n, texs);
    }

    let mut acc: BTreeMap<u32, ShAcc> = BTreeMap::new();
    let (mut nfiles, mut nfail, mut nodraw) = (0usize, 0usize, 0usize);
    let mut stems_all: BTreeSet<String> = BTreeSet::new();
    let mut police_stems: BTreeSet<String> = BTreeSet::new();
    let mut embedded_dict_files = 0usize;
    let mut file_kind_counts: Counter<String> = BTreeMap::new();
    let mut combos: Counter<String> = BTreeMap::new();
    let mut tex_cat: Counter<String> = BTreeMap::new();
    let mut dict_hits: Counter<String> = BTreeMap::new();
    let mut unresolved_names: Counter<String> = BTreeMap::new();

    for p in &yfts {
        let n = fname(p);
        let Ok(y) = Yft::read(&std::fs::read(p).unwrap()) else {
            nfail += 1;
            continue;
        };
        let Some(d) = y.drawable() else {
            nodraw += 1;
            continue;
        };
        nfiles += 1;
        let (pack, rest) = match n.split_once("__") {
            Some((a, b)) => (a.to_string(), b.trim_end_matches(".yft").to_string()),
            None => (String::new(), n.trim_end_matches(".yft").to_string()),
        };
        let is_hi = rest.ends_with("_hi");
        let kind = if is_hi { "hi" } else { "base" }.to_string();
        let stem = rest.trim_end_matches("_hi").to_string();
        let police = is_police(&stem);
        stems_all.insert(stem.clone());
        if police {
            police_stems.insert(stem.clone());
        }
        bump(&mut file_kind_counts, kind.clone());
        let sg = d.shader_group.as_ref();
        let emb: BTreeSet<String> = sg
            .and_then(|s| s.texture_dictionary.as_ref())
            .map(|td| td.textures.iter().map(|t| t.name().to_ascii_lowercase()).collect())
            .unwrap_or_default();
        if !emb.is_empty() {
            embedded_dict_files += 1;
        }
        // own ytds: same pack first, then any pack
        let mut own: Vec<&Vec<Tex>> = Vec::new();
        for cand in [format!("{stem}.ytd"), format!("{stem}+hi.ytd")] {
            let k1 = format!("{pack}__{cand}");
            if let Some(t) = ytd_tex.get(&k1) {
                own.push(t);
            }
        }
        if own.is_empty() {
            for (k, t) in &ytd_tex {
                if let Some(r) = k.split_once("__").map(|x| x.1) {
                    if r == format!("{stem}.ytd") || r == format!("{stem}+hi.ytd") {
                        own.push(t);
                    }
                }
            }
        }
        let own_idx: HashMap<&str, &Tex> = own.iter().flat_map(|v| v.iter()).map(|t| (t.name.as_str(), t)).collect();

        let Some(sg) = sg else { continue };
        let mut used = vec![0usize; sg.shaders.len()];
        let mut file_shaders: BTreeSet<String> = BTreeSet::new();
        // per-shader geometry stats
        for lod in 0..4usize {
            for m in d.lod_models(lod) {
                for g in &m.geometries {
                    let Some(sh) = sg.shaders.get(g.shader_index as usize) else { continue };
                    used[g.shader_index as usize] += 1;
                    let a = acc.entry(sh.name_hash).or_default();
                    a.hash = sh.name_hash;
                    a.geoms += 1;
                    bump(&mut a.geoms_by_lod, lod);
                    bump(&mut a.geoms_by_kind, kind.clone());
                    bump(&mut a.geoms_kind_lod, format!("{kind}:L{lod}"));
                    let Some(vb) = g.vertex_buffer.as_ref() else { continue };
                    a.verts += vb.vertex_count as u64;
                    let key = format!("{:08x}/{:016x}/{}", vb.decl.flags, vb.decl.types, vb.decl.stride);
                    let da = a.decls.entry(key).or_default();
                    da.geoms += 1;
                    da.verts += vb.vertex_count as u64;
                    bump(&mut da.by_lod, lod);
                    bump(&mut da.by_kind, kind.clone());
                    da.flags = vb.decl.flags;
                    da.types = vb.decl.types;
                    da.stride = vb.decl.stride;
                    da.type_name = vb.decl.type_name();
                    if da.layout.is_empty() {
                        da.layout = vb.decl.layout().iter().map(|e| format!("{}:{:?}@{}", e.name, e.ty, e.offset)).collect();
                    }
                    for set in 0..2usize {
                        if let Some(v) = vb.read_bytes4(4 + set) {
                            let c = &mut a.col[set];
                            if c.hist.is_empty() {
                                c.hist = vec![[0; 256]; 4];
                            }
                            c.geoms += 1;
                            c.verts += v.len() as u64;
                            for px in v {
                                for ch in 0..4 {
                                    c.hist[ch][px[ch] as usize] += 1;
                                }
                                if px[0] == 255 && px[1] == 255 && px[2] == 255 {
                                    c.white_rgb += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        for (si, s) in sg.shaders.iter().enumerate() {
            let a = acc.entry(s.name_hash).or_default();
            a.hash = s.name_hash;
            a.files.insert(n.clone());
            a.stems.insert(stem.clone());
            if police {
                a.police_files += 1;
            }
            a.instances += 1;
            bump(&mut a.instances_by_kind, kind.clone());
            if used[si] == 0 {
                a.unused_instances += 1;
            }
            bump(&mut a.buckets, s.render_bucket);
            bump(&mut a.bucket_masks, format!("{:#010x}", s.render_bucket_mask));
            bump(&mut a.file_hashes, s.file_name_hash);
            bump(&mut a.tex_param_counts, s.texture_parameters_count);
            bump(&mut a.param_size, format!("size={} data={}", s.parameter_size, s.parameter_data_size));
            file_shaders.insert(name_of(s.name_hash).unwrap_or(format!("{:08x}", s.name_hash)));
            let sig: Vec<(u32, u8)> = s.params.iter().map(|p| (p.name_hash, p.data_type)).collect();
            let skey = sig.iter().map(|(h, t)| format!("{h:08x}:{t}")).collect::<Vec<_>>().join(" ");
            a.sigs.entry(skey).or_insert((0, sig)).0 += 1;
            for (pi, p) in s.params.iter().enumerate() {
                let pa = a.params.entry(p.name_hash).or_default();
                pa.hash = p.name_hash;
                pa.instances += 1;
                bump(&mut pa.types, p.data_type);
                bump(&mut pa.positions, pi);
                bump(&mut pa.unk, format!("u1={} u2={} u4={}", p.unknown_1, p.unknown_2, p.unknown_4));
                match &p.value {
                    ParamValue::Vectors(vs) => {
                        let flat: Vec<f32> = vs.iter().flat_map(|v| v.iter().copied()).collect();
                        if pa.vals.len() < flat.len() {
                            pa.vals.resize(flat.len(), vec![]);
                            pa.pvals.resize(flat.len(), vec![]);
                            pa.nvals.resize(flat.len(), vec![]);
                        }
                        for (i, x) in flat.iter().enumerate() {
                            pa.vals[i].push(*x);
                            if police {
                                pa.pvals[i].push(*x);
                            } else {
                                pa.nvals[i].push(*x);
                            }
                        }
                        let k = vs.iter().map(|v| format!("[{}]", pretty_hex(v))).collect::<Vec<_>>().join(" ");
                        bump(&mut pa.vecs, k.clone());
                        if police {
                            bump(&mut pa.pvecs, k);
                        } else {
                            bump(&mut pa.nvecs, k);
                        }
                    }
                    ParamValue::Texture(t) => {
                        let tn = t.as_ref().and_then(|t| t.name.clone()).unwrap_or_default().to_ascii_lowercase();
                        if tn.is_empty() {
                            bump(&mut tex_cat, "empty_slot".to_string());
                            pa.tex_empty += 1;
                            continue;
                        }
                        let norm = if stem.len() >= 3 { tn.replace(&stem, "{veh}") } else { tn.clone() };
                        let tu = pa.tex_names.entry(norm).or_default();
                        tu.count += 1;
                        if tu.example.is_empty() {
                            tu.example = format!("{tn} ({n})");
                        }
                        if let Some(t) = own_idx.get(tn.as_str()) {
                            bump(&mut tex_cat, "own_ytd".to_string());
                            pa.tex_own += 1;
                            tu.own += 1;
                            bump(&mut pa.formats, t.fmt.clone());
                            bump(&mut pa.sizes, format!("{}x{}", t.w, t.h));
                        } else if emb.contains(&tn) {
                            bump(&mut tex_cat, "embedded_in_yft".to_string());
                            pa.tex_embedded += 1;
                            tu.own += 1;
                        } else if let Some(ds) = shared_idx.get(&tn) {
                            bump(&mut tex_cat, "shared_dict".to_string());
                            pa.tex_shared += 1;
                            for dname in ds {
                                bump(&mut dict_hits, dname.clone());
                                bump(&mut tu.dicts, dname.clone());
                            }
                        } else if let Some(vs) = veh_idx.get(&tn) {
                            bump(&mut tex_cat, "other_vehicle_ytd".to_string());
                            pa.tex_other_veh += 1;
                            bump(&mut tu.dicts, format!("other-vehicle-ytd:{}", vs.iter().next().unwrap()));
                        } else {
                            bump(&mut tex_cat, "unresolved".to_string());
                            bump(&mut unresolved_names, tn.clone());
                            pa.tex_unresolved += 1;
                            bump(&mut tu.dicts, "<unresolved>".to_string());
                        }
                    }
                }
            }
        }
        for s in &file_shaders {
            bump(&mut combos, s.clone());
        }
    }

    // ---- serialise
    let mut shaders_json = serde_json::Map::new();
    for (hash, a) in &mut acc {
        let name = name_of(*hash).unwrap_or(format!("{hash:08x}"));
        let mut kinds: Counter<String> = BTreeMap::new();
        for f in &a.files {
            bump(&mut kinds, if f.trim_end_matches(".yft").ends_with("_hi") { "hi".to_string() } else { "base".to_string() });
        }
        let sigs: Vec<Value> = {
            let mut v: Vec<_> = a.sigs.values().collect();
            v.sort_by(|x, y| y.0.cmp(&x.0));
            v.iter()
                .map(|(c, sig)| {
                    json!({"count": c, "params": sig.iter().map(|(h, t)| json!({"hash": format!("{h:08x}"), "name": name_of(*h), "type": t})).collect::<Vec<_>>()})
                })
                .collect()
        };
        let mut params = Vec::new();
        let mut plist: Vec<_> = a.params.iter_mut().collect();
        plist.sort_by_key(|(h, p)| (p.positions.iter().max_by_key(|x| x.1).map(|x| *x.0).unwrap_or(0), **h));
        for (h, p) in plist {
            let comp = |vals: &Vec<Vec<f32>>| -> Vec<Value> { vals.iter().enumerate().map(|(i, v)| { let mut o = stats(v); if let Value::Object(m) = &mut o { m.insert("comp".into(), json!(format!("r{}.{}", i / 4, ["x", "y", "z", "w"][i % 4]))); } o }).collect() };
            let mut o = json!({
                "hash": format!("{h:08x}"), "name": name_of(*h), "instances": p.instances,
                "types": p.types, "positions": top(&p.positions, 4), "struct_unknowns": top(&p.unk, 3),
            });
            let m = o.as_object_mut().unwrap();
            if !p.vals.is_empty() {
                m.insert("components".into(), json!(comp(&p.vals)));
                m.insert("top_vectors".into(), top(&p.vecs, 8));
                m.insert("distinct_vectors".into(), json!(p.vecs.len()));
                m.insert("police_components".into(), json!(comp(&p.pvals)));
                m.insert("police_top_vectors".into(), top(&p.pvecs, 4));
                m.insert("nonpolice_top_vectors".into(), top(&p.nvecs, 4));
            }
            if p.tex_own + p.tex_shared + p.tex_embedded + p.tex_unresolved + p.tex_other_veh + p.tex_empty > 0 {
                let mut tn: Vec<_> = p.tex_names.iter().collect();
                tn.sort_by(|a, b| b.1.count.cmp(&a.1.count).then(a.0.cmp(b.0)));
                m.insert(
                    "texture".into(),
                    json!({
                        "own_ytd": p.tex_own, "shared_dict": p.tex_shared, "embedded_in_yft": p.tex_embedded,
                        "unresolved": p.tex_unresolved, "other_vehicle_ytd": p.tex_other_veh, "empty_slot": p.tex_empty,
                        "formats_own": top(&p.formats, 8), "sizes_own": top(&p.sizes, 8),
                        "distinct_names": p.tex_names.len(),
                        "top_names": tn.iter().take(14).map(|(k, u)| json!({"name": k, "count": u.count, "own": u.own, "dicts": top(&u.dicts, 5), "example": u.example})).collect::<Vec<_>>(),
                    }),
                );
            }
            params.push(o);
        }
        let decls: Vec<Value> = {
            let mut v: Vec<_> = a.decls.iter().collect();
            v.sort_by(|x, y| y.1.geoms.cmp(&x.1.geoms));
            v.iter()
                .map(|(k, d)| json!({"key": k, "flags": format!("{:#06x}", d.flags), "types": format!("{:016x}", d.types), "type_name": d.type_name, "stride": d.stride, "layout": d.layout, "geoms": d.geoms, "verts": d.verts, "by_lod": d.by_lod, "by_kind": d.by_kind}))
                .collect()
        };
        let col: Vec<Value> = a
            .col
            .iter()
            .enumerate()
            .map(|(set, c)| {
                if c.hist.is_empty() {
                    return json!({"set": set, "geoms": 0});
                }
                let chans: Vec<Value> = (0..4)
                    .map(|ch| {
                        let h = &c.hist[ch];
                        let mut pairs: Vec<(usize, u64)> = h.iter().cloned().enumerate().filter(|x| x.1 > 0).collect();
                        let distinct = pairs.len();
                        let min = pairs.first().map(|x| x.0).unwrap_or(0);
                        let max = pairs.last().map(|x| x.0).unwrap_or(0);
                        let mut cum = 0u64;
                        let mut median = 0;
                        for (v, n) in &pairs {
                            cum += n;
                            if cum * 2 >= c.verts {
                                median = *v;
                                break;
                            }
                        }
                        pairs.sort_by(|a, b| b.1.cmp(&a.1));
                        pairs.truncate(8);
                        let lab = ["byte0", "byte1", "byte2", "alpha(byte3)"][ch];
                        json!({"ch": lab, "min": min, "max": max, "median": median, "distinct": distinct, "top": pairs})
                    })
                    .collect();
                json!({"set": set, "geoms": c.geoms, "verts": c.verts, "white_rgb_verts": c.white_rgb, "channels": chans})
            })
            .collect();
        shaders_json.insert(
            name.clone(),
            json!({
                "name": name, "hash": format!("{hash:08x}"),
                "name_resolved": name_of(*hash).is_some(),
                "files": a.files.len(), "unique_vehicles": a.stems.len(), "files_by_kind": kinds,
                "police_files": a.police_files,
                "instances": a.instances, "instances_by_kind": a.instances_by_kind, "instances_without_geometry": a.unused_instances,
                "geometries": a.geoms, "geoms_by_lod": a.geoms_by_lod, "geoms_by_kind": a.geoms_by_kind, "geoms_by_kind_lod": a.geoms_kind_lod, "vertices": a.verts,
                "render_bucket": a.buckets, "render_bucket_mask": a.bucket_masks,
                "sps_file_hash": a.file_hashes.iter().map(|(h, c)| json!([format!("{h:08x}"), name_of(*h), c])).collect::<Vec<_>>(),
                "texture_parameters_count": a.tex_param_counts, "parameter_size": a.param_size,
                "signatures": sigs, "param_count": a.sigs.values().max_by_key(|x| x.0).map(|x| x.1.len()).unwrap_or(0),
                "params": params, "decls": decls, "vertex_colour": col,
                "example_files": a.files.iter().take(4).collect::<Vec<_>>(),
            }),
        );
    }
    let doc = json!({
        "meta": {
            "tool": "crates/upfit-rage/examples/shader_catalog.rs",
            "yft_files_read": nfiles, "yft_failed": nfail, "yft_no_drawable": nodraw,
            "file_kinds": file_kind_counts, "unique_vehicle_stems": stems_all.len(),
            "police_family_stems": police_stems, "files_with_embedded_dictionary": embedded_dict_files,
            "ytd_files": ytds.len(), "ytd_failed": ytd_fail,
            "shared_dictionaries": shared_dicts,
            "texture_binding_categories": tex_cat, "shared_dictionary_hits": top(&dict_hits, 60), "top_unresolved_names": top(&unresolved_names, 40),
            "shaders_per_file_counts": top(&combos, 80),
            "note": "all 1548 files incl. update-pack (upd_*) duplicates of base vehicles: counts are per file, not per unique vehicle",
            "vertex_semantics_bits": upfit_rage::drawable::SEMANTICS,
            "verification": "joaat('vehicle_paint1') = ".to_string() + &format!("{:08x}", joaat("vehicle_paint1")),
        },
        "shaders": Value::Object(shaders_json),
    });
    std::fs::create_dir_all(Path::new(out).parent().unwrap()).unwrap();
    std::fs::write(out, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    println!("wrote {out}: {} shaders from {nfiles} yft ({nfail} failed)", acc.len());
}
