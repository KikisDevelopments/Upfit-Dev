//! Joint-limit rules, rule ids `30/joint *`. Calibrated on every `crJointData` of the
//! 1,548 vanilla vehicle `.yft` (`examples/joints_corpus`): 1,330 files, 5,826 rotation-limit
//! records.
//!
//! * Every record is the same 192-byte template; only the bone tag (+8) and min/max (+0x5C /
//!   +0x68) vary: +0/+4/+0xA 0, +0xC 1, +0x10 3, +0x2C/+0x40/+0x58 1.0, +0x50 -pi, +0x54 pi,
//!   +0x74..+0xBB six (pi, -pi, pi) triples, +0xBC 0x100 (5,826/5,826).
//! * Header: +0x04 = 1, +0x34 = 0, +0x36 = 1 (1,330/1,330).
//! * The record's bone tag names a bone (5,826/5,826) whose flags carry LimitRotation 0x8
//!   (5,826/5,826); no bone has 0x8 without a record (0 in the corpus).
//! * Records are in bone-index order (665/665 base files with joints).
//! * One open axis with 0 inside [min, max]: 5,822/5,826 (4 two-axis records of `extra_3`).

use super::{Severity, Target, V};
use crate::Yft;

/// Template words of a rotation-limit record: (offset, value); offsets 0x5C..0x74 (limits) and
/// +8 (bone tag) excluded.
fn template() -> Vec<(usize, u32)> {
    use std::f32::consts::PI;
    let mut t = vec![(0x0, 0), (0x4, 0), (0xC, 1), (0x10, 3)];
    for o in (0x14..0x2C).step_by(4) {
        t.push((o, 0));
    }
    t.push((0x2C, 1f32.to_bits()));
    for o in (0x30..0x40).step_by(4) {
        t.push((o, 0));
    }
    t.push((0x40, 1f32.to_bits()));
    for o in (0x44..0x50).step_by(4) {
        t.push((o, 0));
    }
    t.extend([(0x50, (-PI).to_bits()), (0x54, PI.to_bits()), (0x58, 1f32.to_bits())]);
    let mut o = 0x74;
    while o + 12 <= 0xBC {
        t.extend([(o, PI.to_bits()), (o + 4, (-PI).to_bits()), (o + 8, PI.to_bits())]);
        o += 12;
    }
    t.push((0xBC, 0x100));
    t
}

fn u32at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Translation (sliding) records, rule ids `83/slide *` (`examples/joints_translation`): 54
/// records in 30 of the 1,548 vanilla files. All words but the bone tag (+8), min (+0x20) and max
/// (+0x30) are 0; one axis open with 0 inside; LimitTranslation 0x80 is set on exactly these
/// bones; none has a rotation record; all have a physics child.
fn check_slides(v: &mut V, y: &Yft, j: &crate::drawable::Joints, bones: &[crate::drawable::Bone]) {
    let phys = y.fragment.physics.as_ref().and_then(|p| p.lods[0].as_ref());
    let mut tags = std::collections::BTreeSet::new();
    for (k, r) in j.translation_limits.iter().enumerate() {
        let b = &r.bytes;
        if b.len() < 64 {
            continue;
        }
        let tag = u16::from_le_bytes([b[8], b[9]]);
        let Some(bone) = bones.iter().find(|x| x.tag == tag) else {
            v.ft(Severity::Error, "83/slide bone", format!("translation limit {k}: bone tag {tag} is not in the skeleton (vanilla: every record names a bone)"), Target::File);
            continue;
        };
        let at = Target::Bone(bone.name.clone());
        if !tags.insert(tag) {
            v.ft(Severity::Error, "83/slide bone", format!("bone {}: two translation-limit records", bone.name), at.clone());
        }
        if j.rotation_limit_bones.contains(&tag) {
            v.ft(Severity::Warn, "83/slide bone", format!("bone {}: both a rotation and a translation limit (vanilla: never)", bone.name), at.clone());
        }
        if bone.flags & 0x80 == 0 {
            v.ft(Severity::Warn, "83/slide flag", format!("bone {}: translation limit but LimitTranslation (0x80) not set (flags {:#x}; vanilla 54/54 set)", bone.name, bone.flags), at.clone());
        }
        if !phys.is_some_and(|l| l.children.iter().any(|c| c.bone_tag == tag)) {
            v.ft(Severity::Warn, "83/slide bone", format!("bone {}: translation limit but no physics child (vanilla 54/54 have one)", bone.name), at.clone());
        }
        let zero = |o: usize| u32at(b, o) == 0;
        if u32at(b, 8) >> 16 != 0 || ![0x0, 0x4, 0xC, 0x10, 0x14, 0x18, 0x1C, 0x2C, 0x3C].into_iter().all(zero) {
            v.ft(Severity::Warn, "83/slide record", format!("bone {}: record words outside tag / min / max are not 0 (vanilla 54/54)", bone.name), at.clone());
        }
        let f = |o: usize| f32::from_bits(u32at(b, o));
        let (mn, mx) = ([f(0x20), f(0x24), f(0x28)], [f(0x30), f(0x34), f(0x38)]);
        if (0..3).any(|k| !mn[k].is_finite() || !mx[k].is_finite() || mn[k] > mx[k]) {
            v.ft(Severity::Error, "83/slide range", format!("bone {}: min {mn:?} > max {mx:?} or not finite", bone.name), at);
        } else if (0..3).filter(|&k| mx[k] > mn[k]).count() != 1 || (0..3).any(|k| mn[k] > 0.0 || mx[k] < 0.0) {
            v.ft(Severity::Info, "83/slide range", format!("bone {}: slides {mn:?} to {mx:?} (vanilla 54/54: one axis, 0 inside)", bone.name), at);
        }
    }
    for b in bones {
        if b.flags & 0x80 != 0 && !tags.contains(&b.tag) {
            v.ft(Severity::Warn, "83/slide flag", format!("bone {}: LimitTranslation (0x80) set but no translation limit (vanilla: never)", b.name), Target::Bone(b.name.clone()));
        }
    }
}

pub(super) fn check_joints(v: &mut V, y: &Yft) {
    let Some(d) = y.drawable() else { return };
    let bones = d.bones();
    let Some(j) = &d.joints else {
        for b in bones {
            if b.flags & 0x8 != 0 {
                v.ft(Severity::Warn, "30/joint flag", format!("bone {}: LimitRotation (0x8) set but the file has no crJointData (vanilla: 0x8 only on bones with a rotation limit)", b.name), Target::Bone(b.name.clone()));
            }
        }
        return;
    };
    let h = &j.raw;
    if h.len() >= 0x38 && (u32at(h, 4) != 1 || u16::from_le_bytes([h[0x36], h[0x37]]) != 1 || u16::from_le_bytes([h[0x34], h[0x35]]) != 0) {
        // Info: the author's ZModeler export writes +0x04 = 0 and runs in game
        v.ft(Severity::Info, "30/joint header", format!("crJointData header +0x04 {} / +0x34 {} / +0x36 {} (vanilla 1 / 0 / 1 in 1,330/1,330 files)", u32at(h, 4), u16::from_le_bytes([h[0x34], h[0x35]]), u16::from_le_bytes([h[0x36], h[0x37]])), Target::File);
    }
    let tpl = template();
    let mut idx = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (k, rl) in j.rotation_limits.iter().enumerate() {
        let b = &rl.bytes;
        if b.len() < 192 {
            continue;
        }
        let tag = u16::from_le_bytes([b[8], b[9]]);
        let bi = bones.iter().position(|x| x.tag == tag);
        let name = bi.map(|i| bones[i].name.clone()).unwrap_or_else(|| format!("tag {tag}"));
        let Some(bi) = bi else {
            v.ft(Severity::Error, "30/joint bone", format!("rotation limit {k}: bone tag {tag} is not in the skeleton (vanilla: every record names a bone)"), Target::File);
            continue;
        };
        if !seen.insert(tag) {
            v.ft(Severity::Error, "30/joint bone", format!("bone {name}: two rotation-limit records"), Target::Bone(name.clone()));
        }
        idx.push(bi);
        let bad: Vec<String> = tpl.iter().chain(std::iter::once(&(0xA, 0))).filter(|(o, w)| if *o == 0xA { u16::from_le_bytes([b[0xA], b[0xB]]) as u32 != *w } else { u32at(b, *o) != *w }).map(|(o, w)| format!("+{o:#x} {:#010x} (vanilla {w:#010x})", u32at(b, *o))).collect();
        if !bad.is_empty() {
            v.ft(Severity::Warn, "30/joint record", format!("bone {name}: record words differ from the vanilla template (5,826/5,826): {}", bad.join(", ")), Target::Bone(name.clone()));
        }
        if bones[bi].flags & 0x8 == 0 {
            v.ft(Severity::Warn, "30/joint flag", format!("bone {name}: rotation limit but LimitRotation (0x8) not set (flags {:#x}; vanilla 5,826/5,826 set)", bones[bi].flags), Target::Bone(name.clone()));
        }
        let f = |o: usize| f32::from_bits(u32at(b, o));
        let (mn, mx) = ([f(0x5C), f(0x60), f(0x64)], [f(0x68), f(0x6C), f(0x70)]);
        if (0..3).any(|k| !mn[k].is_finite() || !mx[k].is_finite() || mn[k] > mx[k] + 1e-6) {
            v.ft(Severity::Error, "30/joint range", format!("bone {name}: min {mn:?} > max {mx:?} or not finite"), Target::Bone(name.clone()));
            continue;
        }
        let open = (0..3).filter(|&k| (mx[k] - mn[k]).abs() > 1e-6).count();
        let zero_in = (0..3).all(|k| mn[k] <= 1e-6 && mx[k] >= -1e-6);
        if open != 1 || !zero_in {
            v.ft(
                Severity::Info,
                "30/joint range",
                format!("bone {name}: {open} open axes, rest pose {} the limit (vanilla 5,822/5,826: one axis, 0 inside)", if zero_in { "inside" } else { "outside" }),
                Target::Bone(name.clone()),
            );
        }
    }
    if idx.windows(2).any(|w| w[0] > w[1]) {
        v.ft(Severity::Info, "30/joint order", "rotation-limit records are not in bone-index order (vanilla 665/665 files are)".to_string(), Target::File);
    }
    check_slides(v, y, j, bones);
    for b in bones {
        if b.flags & 0x8 != 0 && !j.rotation_limit_bones.contains(&b.tag) {
            v.ft(Severity::Warn, "30/joint flag", format!("bone {}: LimitRotation (0x8) set but no rotation limit (vanilla: never)", b.name), Target::Bone(b.name.clone()));
        }
    }
}
