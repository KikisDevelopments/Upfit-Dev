//! Ideas from the WildFyr docs: brightness of a light by its vertex colour,
//! the known LED / halogen colours and rotator speeds as menus. The values come from
//! `upfit_export::checks::{colour_presets, rotator_presets}` (cited there), so the checks
//! "colour / rotator speed is not a known preset" and these menus cannot drift apart.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{self, RichText, Vec2};
use upfit_export::checks::{colour_presets, rotator_presets};
use upfit_meta::carcols::{full_turn_speed, SirenSetting};
use upfit_scene::edit::SceneEdit;
use upfit_scene::vcol::{ChannelMask, Rgba};
use upfit_scene::Scene;

use crate::app::State;
use crate::theme::{TEXT, TEXT_DIM, TEXT_FAINT};
use crate::ui_script::probe_in;

/// WildFyr "Adjusting Emissive Brightness": start at 25, go up in fives; 51 and 130 are the two
/// dimmed copies of a DVI pattern; 255 = the texture as it is.
const BRIGHTNESS: [(u8, &str); 4] = [(25, "Darkest start value of WildFyr's guide (25, 25, 25)."), (51, "First dimmed copy of a DVI flash pattern."), (130, "Second dimmed copy of a DVI flash pattern."), (255, "The light texture as it is.")];

#[derive(Default)]
pub struct LightTools {
    gesture: u64,
    refusal: String,
    /// the button was pressed for this row; done outside the panel, which holds a copy of the rows
    pub want_dvi: Option<usize>,
}

/// Vertices per node of the light (emissive) faces of `nodes`.
pub fn light_vertices(d: &Scene, nodes: &[usize]) -> BTreeMap<usize, BTreeSet<u32>> {
    let mut out = BTreeMap::new();
    for &n in nodes {
        let Some(m) = d.nodes.get(n).and_then(|x| x.mesh).and_then(|m| d.meshes.get(m)) else { continue };
        let lit = |mat: usize| d.materials.get(mat).and_then(|m| m.shader.as_deref()).is_some_and(|s| s.to_ascii_lowercase().contains("lightsemissive"));
        let v: BTreeSet<u32> = m.submeshes.iter().filter(|s| s.count > 0 && lit(s.material)).flat_map(|s| m.indices.get(s.start as usize..(s.start + s.count) as usize).unwrap_or_default()).copied().collect();
        if !v.is_empty() {
            out.insert(n, v);
        }
    }
    out
}

/// Mean brightness (0..=255) of those vertices.
pub fn brightness(d: &Scene, at: &BTreeMap<usize, BTreeSet<u32>>) -> Option<u8> {
    let (mut sum, mut n) = (0u64, 0u64);
    for (&node, v) in at {
        let c = crate::vertex_paint::effective(d, node);
        for &i in v {
            let Some(c) = c.get(i as usize) else { continue };
            sum += c[0].max(c[1]).max(c[2]) as u64;
            n += 1;
        }
    }
    (n > 0).then(|| ((sum + n / 2) / n) as u8)
}

/// Grey `v` on the light faces; alpha (the light id) stays.
pub fn brightness_edit(d: &Scene, at: &BTreeMap<usize, BTreeSet<u32>>, v: u8) -> Option<SceneEdit> {
    let mask = ChannelMask::RGB;
    let edits: Vec<SceneEdit> = at.iter().flat_map(|(&n, vs)| crate::vertex_paint::paint_edits(d, n, &vs.iter().map(|&i| (i, [v, v, v, 255] as Rgba)).collect::<Vec<_>>(), mask)).collect();
    (!edits.is_empty()).then(|| SceneEdit::Batch { label: format!("Light brightness {v}"), edits })
}

/// Why the slider is greyed.
fn no_light(st: &State) -> &'static str {
    if st.selected.is_none() && st.selection.nodes.is_empty() {
        "select a light first (a siren column, or the part in the view or the tree)"
    } else {
        "the selected part has no light material (vehicle_lightsemissive)"
    }
}

pub fn brightness_ui(st: &mut State, ui: &mut egui::Ui) {
    if let Some(r) = st.lighting.tools.want_dvi.take() {
        dvi(st, r);
    }
    let nodes = crate::vertex_paint::selected_nodes(st);
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return };
    let at = light_vertices(d, &nodes);
    let cur = brightness(d, &at);
    let parts = at.len();
    let why = cur.is_none().then(|| no_light(st));
    if ui.input(|i| i.pointer.any_pressed()) {
        st.lighting.tools.gesture += 1;
    }
    let mut new = None;
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled(why.is_none(), egui::Label::new(RichText::new("Brightness").size(crate::theme::pt(12.0)).color(TEXT())));
        let mut v = cur.unwrap_or(255);
        ui.spacing_mut().slider_width = 130.0;
        let r = ui.add_enabled(why.is_none(), egui::Slider::new(&mut v, 0..=255).show_value(false).step_by(5.0).clamping(egui::SliderClamping::Edits));
        probe_in(ui, "light_bright_slider", r.rect);
        if r.changed() {
            new = Some(v);
        }
        crate::icons::tip(r, "light.brightness", why);
        let mut v = cur.unwrap_or(255);
        let r = ui.add_enabled_ui(why.is_none(), |ui| ui.add_sized([44.0, 20.0], egui::DragValue::new(&mut v).range(0..=255).update_while_editing(false))).inner;
        probe_in(ui, "light_bright_value", r.rect);
        if r.changed() {
            new = Some(v);
        }
        crate::icons::tip(r, "light.brightness", why);
        for (b, about) in BRIGHTNESS {
            let r = ui.add_enabled(why.is_none(), egui::Button::new(RichText::new(b.to_string()).size(crate::theme::pt(11.5))).selected(cur == Some(b)).min_size(Vec2::new(30.0, 20.0)));
            probe_in(ui, &format!("light_bright_{b}"), r.rect);
            if crate::icons::tip_text(r, &format!("Brightness {b}"), about, why).clicked() {
                new = Some(b);
            }
        }
    });
    let t = match (why, parts) {
        (Some(w), _) => format!("To set it, {w}."),
        (None, 1) => "Colours the light's vertices grey; its texture and light id stay.".to_string(),
        (None, n) => format!("{n} light meshes. Colours their vertices grey; texture and light ids stay."),
    };
    ui.label(RichText::new(t).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
    if let Some(v) = new {
        let key = format!("light-brightness-{}", st.lighting.tools.gesture);
        set_brightness(st, v, Some(key));
    }
}

pub fn set_brightness(st: &mut State, v: u8, merge: Option<String>) -> bool {
    let nodes = crate::vertex_paint::selected_nodes(st);
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return false };
    let at = light_vertices(d, &nodes);
    let Some(e) = brightness_edit(d, &at, v) else { return false };
    let (m, n) = crate::vertex_paint::touched(&e);
    if !st.apply_edit(e, merge) {
        return false;
    }
    crate::vertex_paint::sync_colors(st, &m, &n);
    st.viewport_dirty = true;
    st.status = format!("Light brightness: {v}");
    true
}

/// Set the colour of the picked sirens.
pub fn set_colour(s: &mut SirenSetting, picked: &[usize], c: u32) {
    for &i in picked {
        if let Some(l) = s.sirens.get_mut(i) {
            l.color = c;
        }
    }
}

/// Make the picked sirens turn at a known speed. WildFyr's four named speeds work with "sync to BPM" off (his guide),
/// and then the pattern alone is not enough: `speed` has to fit it, so that a turn ends where the next one starts
/// (modding-forum guide 20, [`full_turn_speed`]). The always-on value and the game's own keep the sync; with it on the
/// game does not use `speed`, and it stays as it was.
///
/// `flash` stays too. Guide 20 (its method 3) wants it on together with `rotate`, and 36 of the game's 96 rotators have
/// both: it is the user's choice, not part of the speed.
pub fn set_rotator(s: &mut SirenSetting, picked: &[usize], seq: u32, named: bool) {
    let (bpm, tm) = (s.sequencer_bpm, s.time_multiplier);
    for &i in picked {
        if let Some(l) = s.sirens.get_mut(i) {
            l.rotate = true;
            l.rotation.sequencer = seq;
            if named {
                l.rotation.sync_to_bpm = false;
            }
            if !l.rotation.sync_to_bpm {
                l.rotation.speed = full_turn_speed(seq, bpm, tm).unwrap_or(l.rotation.speed);
            }
        }
    }
}

/// The two menus for the picked sirens. True = `s` changed.
pub fn siren_menus(ui: &mut egui::Ui, tools: &mut LightTools, s: &mut SirenSetting, picked: &[usize]) -> bool {
    let mut ch = false;
    ui.horizontal_wrapped(|ui| {
        let on = !picked.is_empty();
        let why = (!on).then_some("select a siren first");
        let m = ui.add_enabled_ui(on, |ui| {
            ui.menu_button("Colour presets ▾", |ui| {
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    for (k, (c, name)) in colour_presets().into_iter().enumerate() {
                        let col = egui::Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
                        let r = ui
                            .horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                                ui.painter().rect_filled(r, 3.0, col);
                                let on = picked.iter().any(|&i| s.sirens.get(i).is_some_and(|l| l.color == c));
                                ui.add(egui::Button::selectable(on, RichText::new(&name).size(crate::theme::pt(12.0))).min_size(Vec2::new(210.0, 18.0)).shortcut_text(RichText::new(format!("{c:08X}")).monospace().size(crate::theme::pt(10.0)).color(TEXT_DIM())))
                            })
                            .inner;
                        probe_in(ui, &format!("siren_colour_{k}"), r.rect);
                        if r.clicked() {
                            set_colour(s, picked, c);
                            ch = true;
                            ui.close();
                        }
                    }
                });
            })
        });
        probe_in(ui, "siren_colours", m.response.rect);
        crate::icons::tip(m.inner.response, "siren.colours", why);
        let m = ui.add_enabled_ui(on, |ui| {
            ui.menu_button("Rotator speed ▾", |ui| {
                for (seq, name) in rotator_presets() {
                    let on = picked.iter().any(|&i| s.sirens.get(i).is_some_and(|l| l.rotate && l.rotation.sequencer == seq));
                    let r = ui.add(egui::Button::selectable(on, RichText::new(&name).size(crate::theme::pt(12.0))).min_size(Vec2::new(230.0, 18.0)).shortcut_text(RichText::new(seq.to_string()).monospace().size(crate::theme::pt(10.0)).color(TEXT_DIM())));
                    probe_in(ui, &format!("siren_rotator_{seq}"), r.rect);
                    let named = name.contains("WildFyr");
                    let r = match full_turn_speed(seq, s.sequencer_bpm, s.time_multiplier).filter(|_| named) {
                        Some(v) => r.on_hover_text(format!("Sets Speed to {} for {} BPM and switches Sync to BPM off. Choose it again after you change the BPM. Flash stays as it is.", (v * 100.0).round() / 100.0, s.sequencer_bpm)),
                        None => r,
                    };
                    if r.clicked() {
                        set_rotator(s, picked, seq, named);
                        ch = true;
                        ui.close();
                    }
                }
            })
        });
        probe_in(ui, "siren_rotators", m.response.rect);
        crate::icons::tip(m.inner.response, "siren.rotators", why);
        let why = (picked.len() != 1).then_some("pick one siren");
        let r = ui.add_enabled(why.is_none(), egui::Button::new("DVI pattern"));
        probe_in(ui, "siren_dvi", r.rect);
        if crate::icons::tip(r, "siren.dvi", why).clicked() {
            tools.want_dvi = picked.first().copied();
            ui.ctx().request_repaint();
        }
        if picked.len() > 1 {
            ui.label(RichText::new(format!("for all {} selected", picked.len())).size(crate::theme::pt(11.0)).color(TEXT_FAINT()));
        }
    });
    if !tools.refusal.is_empty() {
        ui.add(egui::Label::new(RichText::new(&tools.refusal).size(crate::theme::pt(11.5)).color(crate::theme::ORANGE())).wrap());
    }
    ch
}

// ------------------------------------------------------------------------------- DVI pattern

/// WildFyr "DVI Flash Patterns" (docs.wildfyr.net/c/zmod3/emissive_vertex_colour): one light becomes
/// three sirens in the same place. Brightness of the copy (None = the light as it is), pattern.
pub const DVI: [(Option<u8>, u32); 3] = [(Some(51), 4_294_967_295), (Some(130), 1_061_109_567), (None, 202_116_108)];

/// One undo step: two copies of siren `row` + 1 on the next free siren numbers, dimmed, and the three
/// carcols rows. Returns the edit and the numbers of the copies.
pub fn dvi_edit(d: &Scene, s: &SirenSetting, row: usize) -> Result<(SceneEdit, [usize; 2]), String> {
    use crate::siren_tools as t;
    let bones = t::siren_bones(d);
    let n = row as u32 + 1;
    let node = bones.iter().find(|b| b.number == n).map(|b| b.node).ok_or(format!("the model has no siren{n}"))?;
    let limit = t::siren_limit(d).min(s.sirens.len());
    let free: Vec<usize> = (1..=limit).filter(|k| !bones.iter().any(|b| b.number as usize == *k)).take(2).collect();
    let [a, b] = free[..] else { return Err(format!("it needs two free siren numbers, and {} of {limit} are in use", limit - free.len())) };
    let at = |d: &Scene, n: usize| {
        let (mut v, mut todo) = (vec![], vec![n]);
        while let Some(k) = todo.pop() {
            v.push(k);
            todo.extend(&d.nodes[k].children);
        }
        light_vertices(d, &v)
    };
    if at(d, node).is_empty() {
        return Err(format!("siren{n} has no light mesh (material vehicle_lightsemissive)"));
    }
    let mut w = d.clone_without_textures();
    let mut edits = vec![];
    let mut push = |w: &mut Scene, e: SceneEdit| -> Result<(), String> {
        e.apply(w).map_err(|e| e.to_string())?;
        edits.push(e);
        Ok(())
    };
    let mut new = s.clone();
    for (&k, (dim, seq)) in [a, b].iter().zip(DVI) {
        let o = upfit_mesh::copy::CopyOptions { with_children: true, name: Some(format!("siren{k}")), ..Default::default() };
        let c = upfit_mesh::copy::copy_node(&w, node, &o).map_err(|e| e.to_string())?;
        push(&mut w, c.edit)?;
        let v = at(&w, c.top);
        if let Some(e) = dim.and_then(|v2| brightness_edit(&w, &v, v2)) {
            push(&mut w, e)?;
        }
        new.sirens[k - 1] = s.sirens[row].clone();
        new.sirens[k - 1].flash = true;
        new.sirens[k - 1].flashiness.sequencer = seq;
    }
    new.sirens[row].flash = true;
    new.sirens[row].flashiness.sequencer = DVI[2].1;
    let key = crate::siren_tools::SIRENS_PROP;
    // the copy may have touched the rows itself: replace what is there now
    let from = w.prop(key).map(str::to_string);
    push(&mut w, SceneEdit::SetSceneProp { key: key.into(), from, to: Some(serde_json::to_string(&new).map_err(|e| e.to_string())?) })?;
    Ok((SceneEdit::Batch { label: format!("DVI pattern on siren{n}, siren{a}, siren{b}"), edits }, [a, b]))
}

pub fn dvi(st: &mut State, row: usize) -> bool {
    let Some(s) = crate::lighting_panel::sirens(st) else {
        st.status = "DVI pattern: the project has no siren setting yet".into();
        return false;
    };
    let Some(d) = st.scene.as_ref().and_then(|s| s.doc.as_ref()) else { return false };
    match dvi_edit(d, &s, row) {
        Err(e) => {
            st.lighting.tools.refusal = format!("DVI pattern not made: {e}.");
            st.status = st.lighting.tools.refusal.clone();
            false
        }
        Ok((e, [a, b])) => {
            if !st.apply_edit(e, None) {
                return false;
            }
            st.lighting.tools.refusal.clear();
            st.lighting.sel = [row, a - 1, b - 1].into_iter().collect();
            st.status = format!("DVI pattern: siren{} flashes over siren{a} (51) and siren{b} (130), one undo step", row + 1);
            st.viewport_dirty = true;
            true
        }
    }
}

/// Command "DVI flash pattern": on the one siren that is picked.
pub fn dvi_picked(st: &mut State) {
    let v: Vec<usize> = st.lighting.sel.iter().copied().collect();
    if let [row] = v[..] {
        dvi(st, row);
    } else {
        st.status = "DVI flash pattern: pick one siren in the pattern grid first".into();
    }
}

/// `lightdump`: brightness of the selected light, colour and rotation of the picked sirens.
pub fn dump(st: &mut State) -> String {
    let nodes = crate::vertex_paint::selected_nodes(st);
    let b = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map(|d| {
        let at = light_vertices(d, &nodes);
        let ids: BTreeSet<u8> = at.iter().flat_map(|(&n, v)| { let c = crate::vertex_paint::effective(d, n); v.iter().filter_map(|&i| c.get(i as usize).map(|c| c[3])).collect::<Vec<_>>() }).collect();
        format!("{} meshes brightness {:?} ids {ids:?}", at.len(), brightness(d, &at))
    });
    let s = crate::lighting_panel::sirens(st);
    let l = |i: usize| s.as_ref().and_then(|s| s.sirens.get(i)).map(|l| format!("{:08X} rotate {} seq {} sync {} speed {} flash {}", l.color, l.rotate, l.rotation.sequencer, l.rotation.sync_to_bpm, l.rotation.speed, l.flash)).unwrap_or_default();
    let bones = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map_or(0, |d| crate::siren_tools::siren_bones(d).iter().map(|b| b.number).collect::<BTreeSet<_>>().len());
    let raw = st.scene.as_ref().and_then(|s| s.doc.as_ref()).map_or(0, |d| crate::siren_tools::siren_bones(d).len());
    let seq = |i: usize| s.as_ref().and_then(|s| s.sirens.get(i)).map_or(0, |l| l.flashiness.sequencer);
    format!("lightdump: light {} | siren1 {} | siren2 {} | bones {bones} flash {} {} {} {} | nodes {raw} | {} | undo {}", b.unwrap_or_default(), l(0), l(1), seq(0), seq(1), seq(2), seq(3), st.lighting.tools.refusal, st.history.undo_depth())
}

#[cfg(test)]
mod tests {
    use super::*;
    use upfit_scene::{Material, Mesh, Node, NodeKind, SubMesh};

    fn lamp() -> Scene {
        let mut s = Scene::default();
        for sh in ["vehicle_lightsemissive", "vehicle_mesh"] {
            let mut m = Material::named("m");
            m.shader = Some(sh.into());
            s.materials.push(m);
        }
        let mut m = Mesh::default();
        m.positions = vec![[0.0; 3]; 6];
        m.indices = vec![0, 1, 2, 3, 4, 5];
        m.colors = vec![vec![[255, 255, 255, 7]; 6]];
        m.submeshes = vec![SubMesh { material: 0, start: 0, count: 3 }, SubMesh { material: 1, start: 3, count: 3 }];
        s.meshes.push(m);
        let mut n = Node::new("lamp", NodeKind::Mesh);
        n.mesh = Some(0);
        s.nodes.push(n);
        s.roots.push(0);
        s
    }

    #[test]
    fn only_the_light_faces_get_darker_and_undo_restores_them() {
        let mut s = lamp();
        let before = s.meshes[0].colors.clone();
        let at = light_vertices(&s, &[0]);
        assert_eq!(at[&0].len(), 3);
        assert_eq!(brightness(&s, &at), Some(255));
        let e = brightness_edit(&s, &at, 51).unwrap();
        e.apply(&mut s).unwrap();
        assert_eq!(brightness(&s, &at), Some(51));
        let c = &s.meshes[0].colors[0];
        assert_eq!((c[0], c[3]), ([51, 51, 51, 7], [255, 255, 255, 7]));
        assert!(brightness_edit(&s, &at, 51).is_none());
        e.invert().apply(&mut s).unwrap();
        assert_eq!(s.meshes[0].colors, before);
    }

    #[test]
    fn a_dvi_pattern_is_three_sirens_in_one_place() {
        let mut d = lamp();
        d.nodes[0].name = "siren1".into();
        // under a chassis: a mesh copy needs a parent
        d.roots.clear();
        d.nodes[0].parent = Some(1);
        let mut c = Node::new("chassis", NodeKind::Dummy);
        c.children.push(0);
        d.nodes.push(c);
        d.roots.push(1);
        let s = upfit_meta::carcols::vanilla_presets().0.into_iter().find(|s| s.sirens.len() >= 20).unwrap();
        let key = crate::siren_tools::SIRENS_PROP;
        d.props.push((key.into(), serde_json::to_string(&s).unwrap()));
        let before = d.clone();
        let (e, copies) = dvi_edit(&d, &s, 0).unwrap();
        assert_eq!(copies, [2, 3]);
        e.apply(&mut d).unwrap();
        let bright = |d: &Scene, n: &str| {
            let i = d.nodes.iter().position(|x| x.name == n).unwrap();
            brightness(d, &light_vertices(d, &[i]))
        };
        assert_eq!([bright(&d, "siren2"), bright(&d, "siren3"), bright(&d, "siren1")], [Some(51), Some(130), Some(255)]);
        let r: SirenSetting = serde_json::from_str(d.prop(key).unwrap()).unwrap();
        assert_eq!([1, 2, 0].map(|i| r.sirens[i].flashiness.sequencer), DVI.map(|x| x.1));
        assert!([1, 2].iter().all(|&i| r.sirens[i].color == s.sirens[0].color && r.sirens[i].flashiness.delta == s.sirens[0].flashiness.delta));
        // the patterns are the ones the guide writes out in bits
        for (x, bits) in DVI.iter().zip(["11111111111111111111111111111111", "00111111001111110011111100111111", "00001100000011000000110000001100"]) {
            assert_eq!(x.1, u32::from_str_radix(bits, 2).unwrap());
        }
        e.invert().apply(&mut d).unwrap();
        assert_eq!((d.nodes.len(), d.meshes.len(), d.prop(key)), (before.nodes.len(), before.meshes.len(), before.prop(key)));
        assert_eq!(d.meshes[0].colors, before.meshes[0].colors);
        // no light, no siren, no room: refused with the reason
        assert!(dvi_edit(&d, &s, 5).unwrap_err().contains("no siren6"));
        d.materials[0].shader = Some("vehicle_mesh".into());
        assert!(dvi_edit(&d, &s, 0).unwrap_err().contains("no light mesh"));
    }

    /// Every entry of the menu on a fresh siren: the speed fits the pattern and the BPM, and carcols.meta holds it.
    #[test]
    fn each_rotator_speed_writes_a_real_speed() {
        use upfit_meta::carcols::{CarcolsFile, SirenLight};
        // guide 20: BPM / 100 x 1, 2, 4, 8, slowest to fastest
        let named = [("slowest", 1.0f32), ("slow", 2.0), ("fast", 4.0), ("fastest", 8.0)];
        let entries = rotator_presets();
        for (bpm, tm) in [(220, 1.0f32), (150, 0.5)] {
            for (k, (seq, name)) in entries.iter().enumerate() {
                let wild = name.contains("WildFyr");
                for flash in [false, true] {
                    let mut s = SirenSetting { id: 200, sequencer_bpm: bpm, time_multiplier: tm, ..Default::default() };
                    s.sirens[0].flash = flash;
                    set_rotator(&mut s, &[0], *seq, wild);
                    let l = &s.sirens[0];
                    assert_eq!((l.rotate, l.flash, l.rotation.sequencer, l.rotation.sync_to_bpm), (true, flash, *seq, !wild), "{name}");
                    if wild {
                        let want = named[k];
                        assert_eq!(name.split(' ').next(), Some(want.0));
                        assert!((l.rotation.speed - bpm as f32 / 100.0 * want.1 * tm).abs() < 1e-5, "{name}: speed {}", l.rotation.speed);
                    } else {
                        assert_eq!(l.rotation.speed, SirenLight::default().rotation.speed, "{name}: synced, not used");
                    }
                    assert_eq!(s.sirens[1], SirenLight::default());
                    let mut f = CarcolsFile::new_empty();
                    f.upsert_siren(&s);
                    let back = CarcolsFile::parse(&f.to_string()).unwrap();
                    assert_eq!((back.siren(200), back.siren_notes().len()), (Some(s), 0), "{name}");
                }
            }
        }
        // "always on" after "slowest": still not synced, so a turn per beat, not the slow speed in jerks
        let mut s = SirenSetting { sequencer_bpm: 220, ..Default::default() };
        set_rotator(&mut s, &[0], entries[0].0, true);
        assert_eq!(s.sirens[0].rotation.speed, 2.2);
        set_rotator(&mut s, &[0], u32::MAX, false);
        assert_eq!((s.sirens[0].rotation.sync_to_bpm, s.sirens[0].rotation.speed), (false, 35.2));
    }

    #[test]
    fn presets_are_the_ones_the_checks_know() {
        let mut s = upfit_meta::carcols::vanilla_presets().0.remove(0);
        s.sirens[0].rotation.sync_to_bpm = true;
        set_rotator(&mut s, &[0], 2_290_649_224, true);
        assert!(s.sirens[0].rotate && !s.sirens[0].rotation.sync_to_bpm);
        assert!(rotator_presets().iter().any(|p| p.0 == s.sirens[0].rotation.sequencer));
        s.sirens[1].rotation.sync_to_bpm = true;
        set_rotator(&mut s, &[1], u32::MAX, false);
        assert!(s.sirens[1].rotation.sync_to_bpm);
        // a row that does not exist is no crash
        set_colour(&mut s, &[0, 999], 0xFFFF_1405);
        assert_eq!(s.sirens[0].color, 0xFFFF_1405);
    }
}
