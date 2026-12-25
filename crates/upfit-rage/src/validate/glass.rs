//! Rules for the fragment's `VehicleGlassWindows` block (breakable glass).
//!
//! Calibrated on the 1,548 vanilla `.yft` (0 errors, 0 warnings) and the reference car:
//! * `26/G1 windows block` - a base `.yft` with all-glass physics children (bound materials
//!   120-123) carries the block (686/686 vanilla base files with glass parts). Warn.
//! * `26/G2 layout` - header 112, total length = block size, table ids = window ids in order,
//!   windows sorted by id, 16-aligned, vanilla layout (header, table padded to an even count,
//!   windows back to back each padded to 16; 686/686) and a consistent shatter map. Error for a
//!   malformed block, Warn for a well-formed block laid out differently from vanilla, Info for a
//!   shatter-map byte-length word off from its rows (vanilla policeb2: 332 for 333).
//! * `26/G3 window ids` - every window names an existing physics child (Error) whose bound has
//!   car glass (Warn; 4,645/4,645) and a High-LOD `vehicle_vehglass` geometry (index in range:
//!   Error) holding vertices of the child's bone (Warn; 4,645/4,645).
//! * `26/G4` - Info: all-glass child without a window (vanilla 3 siren glasses), block in a
//!   `_hi` file (vanilla 0/774, author none), window summary.

use super::{Severity, Target, YftKind, V};
use crate::bounds::{Bound, BoundKind};
use crate::common::joaat;
use crate::fragment::VehicleGlassWindows;
use crate::Yft;

/// (glass polygons, all polygons) of a child bound; primitive bounds count as one polygon of
/// their header material.
fn glass_share(b: &Bound) -> (usize, usize) {
    let is_glass = |m: u64| (120..=123).contains(&((m & 0xFF) as u8));
    let g = match &b.kind {
        BoundKind::Geometry(g) => Some(&**g),
        BoundKind::Bvh { geometry, .. } => Some(&**geometry),
        _ => None,
    };
    match g {
        Some(g) => {
            let n = g.polygon_material_indices.len();
            let k = g.polygon_material_indices.iter().filter(|&&i| g.materials.get(i as usize).is_some_and(|&m| is_glass(m))).count();
            (k, n)
        }
        None => (is_glass(b.header.material_index as u64) as usize, 1),
    }
}

/// Byte-level consistency of one decoded block (structure, not vanilla layout).
fn structure_errors(w: &VehicleGlassWindows) -> Vec<String> {
    let mut e = Vec::new();
    if w.header_size != 112 {
        e.push(format!("header item size {} (vanilla 112)", w.header_size));
    }
    if w.total_length as usize != w.block.bytes.len() {
        e.push(format!("total length {} != block {}", w.total_length, w.block.bytes.len()));
    }
    let nt = w.windows.len() + (w.windows.len() & 1);
    if w.table.len() != nt {
        e.push(format!("offset table has {} entries for {} windows", w.table.len(), w.windows.len()));
    }
    for (i, win) in w.windows.iter().enumerate() {
        if w.table.get(i).map(|t| t.0) != Some(win.item_id as u32) {
            e.push(format!("table entry {i} id {:?} != window id {}", w.table.get(i).map(|t| t.0), win.item_id));
        }
        if win.offset % 16 != 0 {
            e.push(format!("window {} at offset {} not 16-aligned", win.item_id, win.offset));
        }
        if win.item_data_byte_length != 0 {
            // (byte length word: vanilla policeb2 misc_a counts one byte less than its rows -
            // reported as Info by `check_glass`, not a structure error)
            if win.rows.len() != win.shatter_map_rows as usize {
                e.push(format!("window {}: {} shatter rows, header says {}", win.item_id, win.rows.len(), win.shatter_map_rows));
            }
            let mut o = 0usize;
            for (k, r) in win.rows.iter().enumerate() {
                if win.row_offsets.get(k).copied() != Some(o as u16) {
                    e.push(format!("window {}: row {k} offset {:?} != {o}", win.item_id, win.row_offsets.get(k)));
                    break;
                }
                o += r.byte_len();
            }
            let width = win.rows.iter().flat_map(|r| [(!r.data1.is_empty()).then_some(r.end1 as u16 + 1), (!r.data2.is_empty()).then_some(r.end2 as u16 + 1)]).flatten().max().unwrap_or(0);
            if width != win.shatter_map_width {
                e.push(format!("window {}: width {} != widest row {width}", win.item_id, win.shatter_map_width));
            }
        }
    }
    e
}

pub(super) fn check_glass(v: &mut V, y: &Yft, kind: YftKind) {
    let f = &y.fragment;
    let vgw = f.vehicle_glass_windows.as_ref();
    let Some(pl) = f.physics.as_ref().and_then(|p| p.lods[0].as_ref()) else { return };
    let comp = pl.bound.as_ref().map(|b| b.children()).unwrap_or(&[]);
    let shares: Vec<(usize, usize)> = (0..pl.children.len()).map(|i| comp.get(i).and_then(|c| c.bound.as_deref()).map(glass_share).unwrap_or((0, 0))).collect();
    let Some(fd) = f.drawable.as_ref() else { return };
    let bones = fd.base.bones();
    let skel = fd.base.skeleton.as_ref();
    let bone_of = |i: usize| -> Option<(usize, String)> {
        let tag = pl.children.get(i)?.bone_tag as u32;
        let bi = skel?.bone_by_tag(tag)? as usize;
        Some((bi, bones.get(bi)?.name.clone()))
    };
    let all_glass: Vec<usize> = (0..shares.len()).filter(|&i| shares[i].1 > 0 && shares[i].0 == shares[i].1).collect();
    let names = |ids: &[usize]| ids.iter().map(|&i| bone_of(i).map(|b| b.1).unwrap_or(format!("child {i}"))).collect::<Vec<_>>().join(", ");

    if kind == YftKind::Hi {
        if let Some(w) = vgw {
            v.f(Severity::Info, "26/G4 glass windows", format!("_hi file carries {} vehicle glass windows (vanilla: no _hi file has the block)", w.windows.len()));
        }
        return;
    }
    let Some(w) = vgw else {
        if !all_glass.is_empty() {
            v.f(
                Severity::Warn,
                "26/G1 windows block",
                format!("{} glass part(s) ({}) but no VehicleGlassWindows block: the glass has no breakable-window record (vanilla: every base .yft with glass parts has one, 686/686)", all_glass.len(), names(&all_glass)),
            );
        }
        return;
    };
    // structure / layout
    let errs = structure_errors(w);
    for m in &errs {
        v.f(Severity::Error, "26/G2 layout", m.clone());
    }
    if errs.is_empty() {
        let relaid = VehicleGlassWindows::from_windows(w.windows.clone());
        if relaid.block.bytes != w.block.bytes {
            v.f(Severity::Warn, "26/G2 layout", "VehicleGlassWindows not in the vanilla layout (header, even table, windows padded to 16 B; 686/686 vanilla)".into());
        }
    }
    for win in w.windows.iter().filter(|x| x.item_data_byte_length != 0) {
        let rows: usize = win.rows.iter().map(|r| r.byte_len()).sum::<usize>() + 2 * win.rows.len();
        if rows != win.item_data_byte_length as usize {
            // vanilla: policeb2 (2 files) misc_a stores 332 for 333 bytes
            v.f(Severity::Info, "26/G2 layout", format!("window {}: shatter-map byte length word {} != {rows}", win.item_id, win.item_data_byte_length));
        }
    }
    if w.windows.windows(2).any(|p| p[0].item_id >= p[1].item_id) {
        v.f(Severity::Warn, "26/G2 layout", "windows not sorted by unique physics child index (vanilla 686/686 sorted)".into());
    }
    // ids
    let high = fd.base.lod_models(0).first();
    let vehglass = joaat("vehicle_vehglass");
    let shaders = fd.base.shaders();
    for win in &w.windows {
        let i = win.item_id as usize;
        let Some((bi, bname)) = bone_of(i) else {
            v.f(Severity::Error, "26/G3 window ids", format!("window id {i}: no physics child / bone (children: {})", pl.children.len()));
            continue;
        };
        if shares.get(i).is_none_or(|s| s.0 == 0) {
            v.ft(Severity::Warn, "26/G3 window ids", format!("window {i} ({bname}): the child's bound has no car-glass material (120-123)"), Target::Bone(bname.clone()));
        }
        let Some(g) = high.and_then(|m| m.geometries.get(win.unk_ushort1 as usize)) else {
            v.ft(Severity::Error, "26/G3 window ids", format!("window {i} ({bname}): geometry index {} not in the High model", win.unk_ushort1), Target::Bone(bname.clone()));
            continue;
        };
        let sh = shaders.get(g.shader_index as usize).map(|s| s.name_hash);
        if sh != Some(vehglass) {
            v.ft(Severity::Warn, "26/G3 window ids", format!("window {i} ({bname}): geometry {} is not vehicle_vehglass", win.unk_ushort1), Target::Bone(bname.clone()));
            continue;
        }
        let on_bone = g.vertex_buffer.as_ref().and_then(|vb| vb.read_bytes4(2)).is_some_and(|bi4| bi4.iter().any(|b| g.bone_ids.get(b[2] as usize).map(|&x| x as usize).unwrap_or(b[2] as usize) == bi));
        if !on_bone {
            v.ft(Severity::Warn, "26/G3 window ids", format!("window {i} ({bname}): geometry {} has no vertices on bone {bname}", win.unk_ushort1), Target::Bone(bname.clone()));
        }
    }
    let with: std::collections::BTreeSet<usize> = w.windows.iter().map(|x| x.item_id as usize).collect();
    let missing: Vec<usize> = all_glass.iter().copied().filter(|i| !with.contains(i)).collect();
    if !missing.is_empty() {
        v.f(Severity::Info, "26/G4 glass windows", format!("glass part(s) without a window record: {} (vanilla: 3 siren glasses)", names(&missing)));
    }
    let maps = w.windows.iter().filter(|x| x.item_data_byte_length != 0).count();
    v.f(
        Severity::Info,
        "R15 windows",
        format!("{} vehicle glass windows ({} with shatter maps, {} placeholders): {}", w.windows.len(), maps, w.windows.len() - maps, names(&w.windows.iter().map(|x| x.item_id as usize).collect::<Vec<_>>())),
    );
}
