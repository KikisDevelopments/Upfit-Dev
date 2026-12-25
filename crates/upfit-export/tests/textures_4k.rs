//! A 4096 livery sheet reaches the game at full size through `+hi.ytd`.
//! Evidence: the author's own reference ships `car_sign_1..4` at 4096 in `+hi.ytd` and
//! at 1024 in the base dictionary, and that car works in the game.

use std::collections::BTreeSet;
use upfit_export::ytd::{build_ytds, tex_name, TexReport};
use upfit_rage::{TextureFormat, Ytd};
use upfit_scene::{Scene, Texture};

const DXT5: u32 = 16;

/// DDS of `side` x `side` with all mips down to 4 px; every level is filled with its own number.
fn dxt5(name: &str, side: u32) -> Texture {
    let levels = side.ilog2() - 1;
    let mut dds = vec![0u8; 128];
    dds[..4].copy_from_slice(b"DDS ");
    dds[84..88].copy_from_slice(b"DXT5");
    for l in 0..levels {
        let blocks = (side >> l).div_ceil(4).pow(2);
        dds.extend(std::iter::repeat_n(l as u8 + 1, (blocks * DXT5) as usize));
    }
    Texture { name: name.into(), format: "DXT5".into(), width: side, height: side, mip_levels: levels, dds: Some(dds), dictionary: String::new(), source_id: None }
}

fn sides(y: &[u8]) -> Vec<(String, u16, u8, u8)> {
    let mut v: Vec<_> = Ytd::read(y).unwrap().dictionary.textures.iter().map(|t| (t.name().to_string(), t.width, t.levels, t.data[0])).collect();
    v.sort();
    v
}

#[test]
fn a_4096_sheet_is_kept_in_hi() {
    let scene = Scene { textures: vec![dxt5("sign_1.png", 4096), dxt5("sign_2.png", 2048), dxt5("small.png", 256)], ..Default::default() };
    let used: BTreeSet<String> = scene.textures.iter().map(|t| tex_name(&t.name)).collect();
    let mut rep = TexReport::default();
    let out = build_ytds(&scene, &used, &mut rep).unwrap();
    // full size: all 11 levels, starting with the sheet's own top level
    assert_eq!(sides(out.hi.as_deref().unwrap()), [("sign_1".into(), 4096, 11, 1), ("sign_2".into(), 2048, 10, 1)]);
    // the base copy is as large as it was before the change
    assert_eq!(sides(&out.base), [("sign_1".into(), 1024, 9, 3), ("sign_2".into(), 1024, 9, 2), ("small".into(), 256, 7, 1)]);
    assert!(!rep.notes.iter().any(|n| n.contains("reduced")), "{:?}", rep.notes);
}

/// Four sheets are what the author ships: the page layout of the file must hold them.
#[test]
fn four_sheets_fit_in_one_dictionary() {
    let scene = Scene { textures: (1..=4).map(|i| dxt5(&format!("sign_{i}.png"), 4096)).collect(), ..Default::default() };
    let used: BTreeSet<String> = scene.textures.iter().map(|t| tex_name(&t.name)).collect();
    let out = build_ytds(&scene, &used, &mut TexReport::default()).unwrap();
    let hi = Ytd::read(out.hi.as_deref().unwrap()).unwrap();
    assert_eq!(hi.dictionary.textures.len(), 4);
    for t in &hi.dictionary.textures {
        assert_eq!((t.width, t.height, t.format, t.levels), (4096, 4096, TextureFormat::DXT5, 11));
        assert_eq!(t.format, TextureFormat::DXT5);
    }
}

/// Above 4096 nothing is proven: cut to 4096, and the report says so.
#[test]
fn an_8192_sheet_is_cut_to_4096_and_reported() {
    let scene = Scene { textures: vec![dxt5("huge.png", 8192)], ..Default::default() };
    let mut rep = TexReport::default();
    let out = build_ytds(&scene, &BTreeSet::from(["huge".to_string()]), &mut rep).unwrap();
    assert_eq!(sides(out.hi.as_deref().unwrap()), [("huge".into(), 4096, 11, 2)]);
    assert!(rep.notes.iter().any(|n| n.contains("8192x8192 reduced to 4096x4096")), "{:?}", rep.notes);
}
