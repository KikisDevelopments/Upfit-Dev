//! Re-measuring on the game's own cars. Not part of the normal run (`--ignored`): prints
//! the numbers the registry's evidence lines quote.
//! `cargo test -p upfit-export --release measure_ -- --ignored --nocapture`

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use upfit_scene::TextureSlot;

use super::pixels::channel_stats;
use super::scene::{facts, tex_of};

fn corpus() -> Vec<PathBuf> {
    let rsc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/dev/reports/raw/vanilla/all/rsc");
    let mut v: Vec<PathBuf> = std::fs::read_dir(rsc).map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).collect()).unwrap_or_default();
    v.retain(|p| {
        let n = p.file_name().unwrap().to_string_lossy();
        n.ends_with(".yft") && !n.ends_with("_hi.yft")
    });
    v.sort();
    v
}

#[test]
#[ignore]
fn measure_vanilla() {
    let (mut cars, mut dirt_cars) = (0, 0);
    let mut dirt_tex: BTreeMap<String, String> = BTreeMap::new();
    let mut one_uv: Vec<String> = vec![];
    let (mut mips, mut no_mips, mut em_cars) = (0, 0, 0);
    let mut drift = [0usize; 4];
    let mut drift_same_name = 0;
    let mut worst_drift: Vec<(usize, String)> = vec![];
    for f in corpus() {
        let Ok((s, _)) = upfit_import::import_to_scene(&[f.clone()], &Default::default()) else { continue };
        let fx = facts(&s);
        if fx.rig.bones.len() < 5 {
            continue;
        }
        cars += 1;
        let model = f.file_stem().unwrap().to_string_lossy().rsplit("__").next().unwrap().to_string();
        // dirt maps: embedded ones, by channel
        let mut has = false;
        for &m in fx.mat_users.keys() {
            for r in s.materials[m].textures.iter().filter(|r| r.slot == TextureSlot::Dirt) {
                if let Some(t) = tex_of(&s, r) {
                    let t = &s.textures[t];
                    if t.width.max(t.height) >= 64 {
                        has = true;
                        dirt_tex.entry(t.name.to_lowercase()).or_insert_with(|| format!("{model} {}x{} {} {:?}", t.width, t.height, t.format, channel_stats(t)));
                    }
                }
            }
        }
        dirt_cars += has as usize;
        // dirt slot used by a mesh with a single UV set
        let mut n = 0;
        for (m, users) in &fx.mat_users {
            if !s.materials[*m].textures.iter().any(|r| r.slot == TextureSlot::Dirt) {
                continue;
            }
            n += users.iter().filter(|(k, l)| *l == 0 && s.nodes[*k].mesh.is_some_and(|x| s.meshes[x].uvs.len() < 2)).count();
        }
        if n > 0 {
            one_uv.push(format!("{model}:{n}"));
        }
        // mips on light textures
        let (mut w, mut wo) = (false, false);
        for &m in fx.mat_users.keys().filter(|m| fx.shader[**m].contains("lightsemissive")) {
            for r in s.materials[m].textures.iter().filter(|r| r.slot == TextureSlot::Diffuse) {
                if let Some(t) = tex_of(&s, r).map(|t| &s.textures[t]).filter(|t| t.width.max(t.height) >= 64) {
                    if t.mip_levels > 1 { w = true } else { wo = true }
                }
            }
        }
        em_cars += (w || wo) as usize;
        mips += w as usize;
        no_mips += (wo && !w) as usize;
        // materials of the same bone at neighbouring levels
        let mut per: BTreeMap<(usize, u8), BTreeSet<&str>> = BTreeMap::new();
        for p in &fx.rig.parts {
            if let Some(mi) = s.nodes[p.node].mesh {
                per.entry((p.bone, p.level)).or_default().extend(s.meshes[mi].submeshes.iter().filter(|x| x.count > 0 && x.material < s.materials.len()).map(|x| fx.shader[x.material].as_str()));
            }
        }
        let mut hit = [false; 4];
        for ((b, l), set) in &per {
            if let Some(next) = per.get(&(*b, l + 1)) {
                let new = next.difference(set).count();
                let lost = set.difference(next).count();
                hit[0] |= new + lost > 0;
                hit[1] |= new > 0;
                hit[2] |= new > 0 && *l == 0;
                hit[3] |= new > 0 && *b != 0;
                if new > 0 && *b != 0 {
                    drift_same_name += 1;
                }
            }
        }
        for k in 0..4 {
            drift[k] += hit[k] as usize;
        }
        let _ = &mut worst_drift;
    }
    println!("cars {cars}");
    println!("cars with an own dirt map of 64 px or more: {dirt_cars}; distinct {}", dirt_tex.len());
    for (n, t) in &dirt_tex {
        println!("  {n}: {t}");
    }
    println!("dirt slot on an L0 mesh with one UV set: {} cars, e.g. {:?}", one_uv.len(), &one_uv[..one_uv.len().min(12)]);
    println!("light textures: {em_cars} cars have one of 64 px or more; with mips {mips}, only without {no_mips}");
    println!("shader drift between neighbouring levels of a bone: any {}, new shader at the lower level {}, new at L1 {}, new outside the chassis {} ({} parts)", drift[0], drift[1], drift[2], drift[3], drift_same_name);
}

#[path = "../../../upfit-limits/support/samples.rs"]
mod samples;

#[test]
#[ignore]
fn measure_samples() {
    // complete cars made by hand: which of their dirt maps the channel rule would name
    for z in ["car.z3d", "reference.z3d"] {
        let Some(p) = samples::file(z) else { continue };
        let b = std::fs::read(p).unwrap();
        let f = upfit_z3d::Z3dFile::from_bytes(&b, z).unwrap();
        let s = upfit_z3d::project_to_scene(&f, &upfit_z3d::Project::load(&f));
        let fx = facts(&s);
        let mut seen = BTreeSet::new();
        for &m in fx.mat_users.keys() {
            for r in s.materials[m].textures.iter().filter(|r| r.slot == TextureSlot::Dirt) {
                if let Some(t) = tex_of(&s, r).filter(|t| seen.insert(*t)) {
                    let t = &s.textures[t];
                    println!("{z} {} {}x{} {} {:?}", t.name, t.width, t.height, t.format, channel_stats(t));
                }
            }
        }
        let one: usize = fx.mat_users.iter().filter(|(m, _)| s.materials[**m].textures.iter().any(|r| r.slot == TextureSlot::Dirt)).map(|(_, u)| u.iter().filter(|(k, l)| *l == 0 && s.nodes[*k].mesh.is_some_and(|x| s.meshes[x].uvs.len() < 2)).count()).sum();
        println!("{z}: dirt slot on L0 meshes with one UV set: {one}");
    }
}
