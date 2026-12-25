//! Vanilla bone palette + parent rules, measured on every base `.yft` of a corpus.
//!
//! `cargo run -p upfit-rage --release --example bones_corpus -- <out.json> <dir-or-file>...`
//!
//! Per bone name (lower-cased) over the base files (`_hi` files repeat the base skeleton and are
//! skipped): frequency, parent-name histogram, flag histogram, local rotation (identity share +
//! the most common non-identity rotation as ZYX euler degrees), whether the bone carries High
//! geometry (rigid model bound to it or in a skinned geometry's palette), a physics child, a
//! crJointData rotation limit (min/max), and its model-space position: absolute (metres, GTA
//! axes: +X right, +Y front, +Z up) and normalised to the drawable AABB (0..1 per axis).
//! Also per file: bone count, root name, siren numbering, light/extra/misc sets.
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde_json::{json, Value};
use upfit_rage::Yft;

fn files(args: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for a in args {
        let p = PathBuf::from(a);
        if p.is_dir() {
            let mut v: Vec<_> = std::fs::read_dir(&p).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "yft")).collect();
            v.sort();
            out.extend(v);
        } else {
            out.push(p);
        }
    }
    out
}

type Q = [f32; 4]; // x y z w

fn qmul(a: Q, b: Q) -> Q {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx, aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz]
}

fn qrot(q: Q, v: [f32; 3]) -> [f32; 3] {
    let p = [v[0], v[1], v[2], 0.0];
    let c = [-q[0], -q[1], -q[2], q[3]];
    let r = qmul(qmul(q, p), c);
    [r[0], r[1], r[2]]
}

/// ZYX euler (degrees, rounded to 1) of a unit quaternion: (rx, ry, rz).
fn euler(q: Q) -> [i32; 3] {
    let [x, y, z, w] = q;
    let rx = (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y));
    let ry = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0).asin();
    let rz = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z));
    [rx.to_degrees().round() as i32, ry.to_degrees().round() as i32, rz.to_degrees().round() as i32]
}

#[derive(Default)]
struct Acc {
    files: usize,
    parents: BTreeMap<String, usize>,
    flags: BTreeMap<u16, usize>,
    rot_identity: usize,
    rots: BTreeMap<String, usize>,
    mesh: usize,
    phys: usize,
    joint: usize,
    limits: BTreeMap<String, usize>,
    pos: Vec<[f32; 3]>,
    npos: Vec<[f32; 3]>,
    local: Vec<[f32; 3]>,
    depth: BTreeMap<usize, usize>,
    examples: Vec<String>,
    /// files that are 4-wheel cars (4 wheels + front doors)
    car_files: usize,
    car_parents: BTreeMap<String, usize>,
    car_npos: Vec<[f32; 3]>,
}

fn pct(v: &mut [f32], q: f32) -> f32 {
    if v.is_empty() {
        return f32::NAN;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f32 * q).round() as usize]
}

fn stats3(pts: &[[f32; 3]]) -> Value {
    let mut out = Vec::new();
    for k in 0..3 {
        let mut v: Vec<f32> = pts.iter().map(|p| p[k]).collect();
        let r = |x: f32| (x * 1000.0).round() / 1000.0;
        out.push(json!([r(pct(&mut v, 0.1)), r(pct(&mut v, 0.5)), r(pct(&mut v, 0.9))]));
    }
    Value::Array(out)
}

fn top<K: ToString + Clone>(m: &BTreeMap<K, usize>, n: usize) -> Vec<(String, usize)> {
    let mut v: Vec<(String, usize)> = m.iter().map(|(k, c)| (k.to_string(), *c)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(n);
    v
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = PathBuf::from(&args[0]);
    let mut acc: BTreeMap<String, Acc> = BTreeMap::new();
    let mut per_file = Vec::new();
    let mut n_files = 0usize;
    let mut n_cars = 0usize;
    let mut bone_counts = Vec::new();
    let mut roots: BTreeMap<String, usize> = BTreeMap::new();
    let mut fragname_eq_root = (0usize, 0usize);
    let mut siren_gaps = Vec::new();
    for p in files(&args[1..]) {
        let fname = p.file_stem().unwrap().to_string_lossy().to_string();
        if fname.ends_with("_hi") {
            continue;
        }
        let Ok(y) = Yft::read(&std::fs::read(&p).unwrap()) else { continue };
        let Some(d) = y.drawable() else { continue };
        let bones = d.bones();
        if bones.is_empty() {
            continue;
        }
        n_files += 1;
        let veh = fname.split("__").last().unwrap_or(&fname).to_string();
        bone_counts.push(bones.len() as f32);
        *roots.entry(bones[0].name.to_ascii_lowercase()).or_default() += 1;
        if let Some(fnm) = &y.fragment.name {
            fragname_eq_root.1 += 1;
            if fnm.eq_ignore_ascii_case(&veh) {
                fragname_eq_root.0 += 1;
            }
        }
        // world transforms
        let n = bones.len();
        let mut wrot: Vec<Q> = vec![[0.0, 0.0, 0.0, 1.0]; n];
        let mut wpos: Vec<[f32; 3]> = vec![[0.0; 3]; n];
        let mut depth = vec![0usize; n];
        for i in 0..n {
            let b = &bones[i];
            let lq = b.rotation;
            let lt = b.translation;
            if b.parent >= 0 && (b.parent as usize) < i {
                let pi = b.parent as usize;
                let t = qrot(wrot[pi], lt);
                wpos[i] = [wpos[pi][0] + t[0], wpos[pi][1] + t[1], wpos[pi][2] + t[2]];
                wrot[i] = qmul(wrot[pi], lq);
                depth[i] = depth[pi] + 1;
            } else {
                wpos[i] = lt;
                wrot[i] = lq;
            }
        }
        let (bmin, bmax) = (d.bounding_box_min, d.bounding_box_max);
        // geometry-carrying bones (High LOD + any other LOD)
        let mut mesh_bones: BTreeSet<usize> = BTreeSet::new();
        // High LOD only: rigid models name their bone, skinned ones via the first blend index
        // of each vertex (D3DCOLOR order: byte 2) through the palette (one bone per vertex)
        for m in d.lod_models(0) {
            if m.has_skin() == 0 {
                mesh_bones.insert(m.bone_index() as usize);
            } else {
                for g in &m.geometries {
                    let Some(vb) = &g.vertex_buffer else { continue };
                    match vb.read_bytes4(2) {
                        Some(bi) => {
                            for v in bi {
                                if let Some(&b) = g.bone_ids.get(v[2] as usize) {
                                    mesh_bones.insert(b as usize);
                                }
                            }
                        }
                        None => mesh_bones.extend(g.bone_ids.iter().map(|&x| x as usize)),
                    }
                }
            }
        }
        let plod = y.fragment.physics.as_ref().and_then(|g| g.lods[0].as_ref());
        let phys_tags: BTreeSet<u16> = plod.map(|l| l.children.iter().map(|c| c.bone_tag).collect()).unwrap_or_default();
        // child drawables (wheel_lf, ...) count as geometry of their bone
        if let Some(l) = plod {
            for c in &l.children {
                if c.drawable1.as_ref().is_some_and(|fd| fd.base.lods[0].as_ref().is_some_and(|x| !x.models.is_empty())) {
                    if let Some(i) = bones.iter().position(|b| b.tag == c.bone_tag) {
                        mesh_bones.insert(i);
                    }
                }
            }
        }
        let mut joint_of: BTreeMap<u16, ([f32; 3], [f32; 3])> = BTreeMap::new();
        if let Some(j) = &d.joints {
            for (k, rl) in j.rotation_limits.iter().enumerate() {
                let b = &rl.bytes;
                let f = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
                if b.len() >= 0x74 {
                    let id = j.rotation_limit_bones.get(k).copied().unwrap_or(0);
                    joint_of.insert(id, ([f(0x5C), f(0x60), f(0x64)], [f(0x68), f(0x6C), f(0x70)]));
                }
            }
        }
        let lname: BTreeSet<String> = bones.iter().map(|b| b.name.to_ascii_lowercase()).collect();
        let is_car = ["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr", "door_dside_f", "door_pside_f"].iter().all(|x| lname.contains(*x));
        n_cars += usize::from(is_car);
        let mut names: BTreeSet<String> = BTreeSet::new();
        for i in 0..n {
            let b = &bones[i];
            let name = b.name.to_ascii_lowercase();
            names.insert(name.clone());
            let a = acc.entry(name.clone()).or_default();
            a.files += 1;
            let parent = if b.parent >= 0 { bones[b.parent as usize].name.to_ascii_lowercase() } else { "(root)".into() };
            *a.parents.entry(parent).or_default() += 1;
            *a.flags.entry(b.flags).or_default() += 1;
            let q = b.rotation;
            let ident = (q[3].abs() - 1.0).abs() < 1e-4;
            if ident {
                a.rot_identity += 1;
            } else {
                let e = euler(if q[3] < 0.0 { [-q[0], -q[1], -q[2], -q[3]] } else { q });
                *a.rots.entry(format!("{},{},{}", e[0], e[1], e[2])).or_default() += 1;
            }
            if mesh_bones.contains(&i) {
                a.mesh += 1;
            }
            if phys_tags.contains(&b.tag) {
                a.phys += 1;
            }
            let lim = joint_of.get(&b.tag).or_else(|| joint_of.get(&(i as u16)));
            if let Some((mn, mx)) = lim {
                a.joint += 1;
                let r = |v: &[f32; 3]| v.iter().map(|x| x.to_degrees().round() as i32).collect::<Vec<_>>();
                *a.limits.entry(format!("{:?}..{:?}", r(mn), r(mx))).or_default() += 1;
            }
            a.pos.push(wpos[i]);
            let nz = |k: usize| if bmax[k] - bmin[k] > 1e-3 { (wpos[i][k] - bmin[k]) / (bmax[k] - bmin[k]) } else { 0.5 };
            a.npos.push([nz(0), nz(1), nz(2)]);
            if is_car {
                a.car_files += 1;
                *a.car_parents.entry(if b.parent >= 0 { bones[b.parent as usize].name.to_ascii_lowercase() } else { "(root)".into() }).or_default() += 1;
                a.car_npos.push([nz(0), nz(1), nz(2)]);
            }
            a.local.push(b.translation);
            *a.depth.entry(depth[i]).or_default() += 1;
            if a.examples.len() < 4 {
                a.examples.push(veh.clone());
            }
        }
        // siren numbering
        let sirens: BTreeSet<u32> = names.iter().filter_map(|s| s.strip_prefix("siren")).filter_map(|s| s.parse().ok()).collect();
        if let Some(&mx) = sirens.iter().max() {
            let gaps: Vec<u32> = (1..=mx).filter(|k| !sirens.contains(k)).collect();
            if !gaps.is_empty() {
                siren_gaps.push(json!({"file": veh, "max": mx, "missing": gaps}));
            }
        }
        per_file.push(json!({"file": veh, "bones": n, "car": is_car, "aabb": [bmin, bmax], "sirens": sirens.len()}));
    }
    let mut bones_out = Vec::new();
    for (name, a) in &acc {
        let (ident, nrot) = (a.rot_identity, a.files - a.rot_identity);
        bones_out.push(json!({
            "name": name,
            "files": a.files,
            "parents": top(&a.parents, 12),
            "flags": top(&a.flags.iter().map(|(k, v)| (format!("{k:#x}"), *v)).collect(), 4),
            "rot_identity": ident,
            "rot_other": nrot,
            "rots": top(&a.rots, 3),
            "mesh": a.mesh,
            "phys": a.phys,
            "joint": a.joint,
            "limits": top(&a.limits, 3),
            "depth": top(&a.depth, 3),
            "pos_p10_p50_p90": stats3(&a.pos),
            "npos_p10_p50_p90": stats3(&a.npos),
            "local_p50": stats3(&a.local).as_array().unwrap().iter().map(|v| v[1].clone()).collect::<Vec<_>>(),
            "examples": a.examples,
            "car_files": a.car_files,
            "car_parents": top(&a.car_parents, 12),
            "car_npos_p10_p50_p90": stats3(&a.car_npos),
        }));
    }
    let mut bc = bone_counts.clone();
    let summary = json!({
        "files": n_files,
        "cars": n_cars,
        "bone_count_p50": pct(&mut bc, 0.5),
        "bone_count_p99": pct(&mut bc, 0.99),
        "bone_count_max": bone_counts.iter().cloned().fold(0.0, f32::max),
        "roots": roots,
        "fragment_name_eq_file": fragname_eq_root,
        "siren_gaps": siren_gaps,
        "names": acc.len(),
    });
    let doc = json!({"summary": summary, "bones": bones_out, "per_file": per_file});
    std::fs::write(&out, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    println!("{}", serde_json::to_string_pretty(&doc["summary"]).unwrap());
}
