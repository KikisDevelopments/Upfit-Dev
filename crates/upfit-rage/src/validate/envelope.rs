//! Envelope and rig rules not covered by the original validator.
//! Rule ids are `12/<topic>` and `14/<topic>`.

use super::{Severity, Target, V};
use crate::drawable::DrawableBase;
use crate::Yft;

/// Vertex-buffer bytes per geometry: every vanilla geometry is below 256 KiB.
pub const MAX_VB_BYTES: usize = 256 * 1024;
/// Shaders per drawable: vanilla maximum 37; the author's ZModeler `_hi` runs 46.
pub const MAX_SHADERS_VANILLA: usize = 37;
/// Bone limit per skeleton (ZModeler/guide limit; vanilla max is lower).
pub const MAX_BONES: usize = 128;
/// Bones that hinge: need crJointData + LimitRotation + a physics child.
pub const HINGED: &[&str] = &["door_dside_f", "door_dside_r", "door_pside_f", "door_pside_r", "bonnet", "boot"];

fn vb_check(v: &mut V, d: &DrawableBase, at: &str, main: bool) {
    for lod in 0..4 {
        for (mi, m) in d.lod_models(lod).iter().enumerate() {
            for (gi, g) in m.geometries.iter().enumerate() {
                let Some(vb) = &g.vertex_buffer else { continue };
                let bytes = vb.vertex_count as usize * vb.stride as usize;
                if bytes >= MAX_VB_BYTES {
                    let tgt = if main { Target::Geometry { lod: lod as u8, model: mi, geom: gi, shader: g.shader_index as usize } } else { Target::File };
                    v.ft(
                        Severity::Error,
                        "12/vertex buffer size",
                        format!(
                            "{at} LOD{lod} geometry {gi}: {} vertices x {} B = {bytes} B >= 256 KiB (every vanilla geometry is below; split at {} vertices)",
                            vb.vertex_count,
                            vb.stride,
                            MAX_VB_BYTES / vb.stride.max(1) as usize - 1
                        ),
                        tgt,
                    );
                }
            }
        }
    }
}

pub(super) fn check_envelope(v: &mut V, y: &Yft) {
    let Some(fd) = y.fragment.drawable.as_ref() else { return };
    let d = &fd.base;
    vb_check(v, d, "main", true);
    if let Some(pg) = &y.fragment.physics {
        for (li, l) in pg.lods.iter().enumerate() {
            let Some(l) = l else { continue };
            for (ci, c) in l.children.iter().enumerate() {
                if let Some(cd) = &c.drawable1 {
                    vb_check(v, &cd.base, &format!("phys LOD{} child {ci}", li + 1), false);
                }
            }
        }
    }
    let n = d.shaders().len();
    if n > MAX_SHADERS_VANILLA {
        v.ft(
            Severity::Warn,
            "12/shader count",
            format!("{n} shaders in one drawable; vanilla maximum is {MAX_SHADERS_VANILLA} (bruiser3_hi). The author's ZModeler _hi runs 46 in game, so this is not fatal on its own"),
            Target::File,
        );
    }
    if let Some(td) = d.shader_group.as_ref().and_then(|s| s.texture_dictionary.as_ref()) {
        for t in &td.textures {
            if t.name().to_ascii_lowercase().starts_with("script_rt_") {
                v.ft(Severity::Warn, "12/script_rt texture", format!("embedded texture '{}' collides with a vanilla render target", t.name()), Target::Texture(t.name().to_string()));
            }
        }
    }
}

pub(super) fn check_rig(v: &mut V, y: &Yft, stem: Option<&str>) {
    let Some(fd) = y.fragment.drawable.as_ref() else { return };
    let d = &fd.base;
    let bones = d.bones();
    if bones.len() > MAX_BONES {
        v.ft(Severity::Error, "14/bone count", format!("{} bones (limit {MAX_BONES} per skeleton)", bones.len()), Target::File);
    }
    let mut seen = std::collections::HashMap::new();
    for b in bones {
        if let Some(prev) = seen.insert(b.name.to_ascii_lowercase(), b.index) {
            v.ft(Severity::Error, "14/bone names", format!("bone name '{}' used twice (bones {prev} and {}): the game finds bones by name hash", b.name, b.index), Target::Bone(b.name.clone()));
        }
    }
    if let (Some(stem), Some(name)) = (stem, y.fragment.name.as_deref()) {
        let want = stem.to_ascii_lowercase();
        let got = name.to_ascii_lowercase();
        let got = got.strip_prefix("pack:/").unwrap_or(&got).to_string();
        if got != want && got.trim_end_matches("_hi") != want.trim_end_matches("_hi") {
            v.ft(Severity::Warn, "14/fragment name", format!("fragment name '{name}' != file name '{stem}' (vanilla: equal)"), Target::File);
        }
    }
    let phys = y.fragment.physics.as_ref().and_then(|p| p.lods[0].as_ref());
    let has_child = |tag: u16| phys.is_some_and(|l| l.children.iter().any(|c| c.bone_tag == tag));
    let hinged: Vec<&crate::drawable::Bone> = bones.iter().filter(|b| HINGED.contains(&b.name.to_ascii_lowercase().as_str())).collect();
    let no_joints = d.joints.as_ref().is_none_or(|j| j.rotation_limits.is_empty() && j.translation_limits.is_empty());
    let slides = |tag: u16| d.joints.as_ref().is_some_and(|j| j.translation_limits.iter().any(|t| t.bytes[8..10] == tag.to_le_bytes()));
    // only hinged bones that are separate physics parts of a 4-wheeled car count: trains and
    // planes (cablecar, metrotrain, stunt, duster2) have door parts without joints
    let swinging: Vec<&&crate::drawable::Bone> = hinged.iter().filter(|b| has_child(b.tag)).collect();
    let car = ["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr"].iter().all(|w| bones.iter().any(|b| b.name.eq_ignore_ascii_case(w)));
    if !swinging.is_empty() && no_joints && car {
        v.ft(
            Severity::Warn,
            "14/hinge joint",
            format!("{} hinged physics part(s) ({}) but no crJointData: every vanilla car with door/bonnet/boot parts has joints (they will not swing)", swinging.len(), swinging.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(", ")),
            Target::Bone(swinging[0].name.clone()),
        );
    }
    for b in &hinged {
        let n = b.name.to_ascii_lowercase();
        let jointed = d.joints.as_ref().is_some_and(|j| j.rotation_limit_bones.contains(&b.tag));
        if !no_joints && !jointed && !slides(b.tag) {
            // Info: a few vanilla files (mesa3 boot) have none
            v.ft(Severity::Info, "14/hinge joint", format!("bone {}: no limit in crJointData (fixed part)", b.name), Target::Bone(b.name.clone()));
        } else if jointed && b.flags & 0x8 == 0 {
            v.ft(Severity::Warn, "14/hinge joint", format!("bone {}: jointed but LimitRotation flag (0x8) not set (flags {:#x})", b.name, b.flags), Target::Bone(b.name.clone()));
        }
        if phys.is_some() && !has_child(b.tag) {
            let door = n.starts_with("door_");
            // doors 100 % in vanilla; bonnet/boot miss a child in mesa3, vigero, coquette2
            v.ft(
                if door { Severity::Warn } else { Severity::Info },
                "14/physics child",
                format!("bone {}: no physics child ({})", b.name, if door { "every vanilla door has one" } else { "most vanilla bonnets/boots have one" }),
                Target::Bone(b.name.clone()),
            );
        }
    }
    for b in bones {
        let n = b.name.to_ascii_lowercase();
        if n == "chassis_dummy" && phys.is_some() && !has_child(b.tag) {
            v.ft(Severity::Warn, "14/physics child", "bone chassis_dummy has no physics child (1536/1536 vanilla)".into(), Target::Bone(b.name.clone()));
        }
    }
}

/// `.ytd` envelope. `hi` = the `+hi.ytd` streaming dictionary.
pub fn check_ytd(ytd: &crate::Ytd, hi: bool, vehicle: bool) -> Vec<super::Finding> {
    let mut v = V { out: Vec::new() };
    for t in &ytd.dictionary.textures {
        let name = t.name().to_string();
        let tgt = Target::Texture(name.clone());
        if vehicle && name.to_ascii_lowercase().starts_with("script_rt_") {
            // Info: 3 vanilla vehicle .ytd (molotok, comet7, iwagen) embed one too
            v.ft(Severity::Info, "12/script_rt texture", format!("'{name}': script_rt_* are render targets; 52 of 55 vanilla ones live in shared interior dictionaries"), tgt.clone());
        }
        let bc = t.format.block_info().is_some_and(|(bw, _)| bw > 1);
        let rgba32 = t.format.block_info() == Some((1, 4));
        if rgba32 && t.levels > 1 {
            v.ft(Severity::Warn, "12/texture mips", format!("'{name}' {}x{} {}: uncompressed with {} mip levels (all 51 vanilla 32-bit textures are single-level)", t.width, t.height, t.format_name, t.levels), tgt.clone());
        }
        if bc && t.levels > 1 {
            let last = t.levels as u32 - 1;
            let (w, h) = (crate::texture::mip(t.width as u32, last), crate::texture::mip(t.height as u32, last));
            if w.min(h) < 4 {
                // 7,950/8,226 vanilla BC chains stop at 4 px, but the rest go lower and the author's
                // working ZModeler export has 1-px mips: convention, not a crash rule
                v.ft(Severity::Info, "12/texture mips", format!("'{name}' {}x{} {}: mip chain goes down to {w}x{h} (vanilla BC chains stop at 4 px)", t.width, t.height, t.format_name), tgt);
            }
        }
    }
    if !hi {
        let phys = ytd.header.graphics_flags.size();
        if phys > 16 * 1024 * 1024 {
            v.ft(Severity::Warn, "12/ytd size", format!("base .ytd graphics segment {:.1} MB > 16 MB (largest vanilla base .ytd)", phys as f64 / 1048576.0), Target::File);
        }
    }
    v.out
}
