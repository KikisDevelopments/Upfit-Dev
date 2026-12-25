//! An arrangement the user never changed follows its built-in workspace when that one gets better.
//!
//! A workspace file holds, in `based_on`, the revision of its preset and the whole arrangement as the preset gave it.
//! Untouched means: the arrangement in the file is still that one. Nothing else is trusted, no "changed" flag that a
//! program could forget to set. Every difference counts as the user's, except the few in [`plain`], and those are
//! carried over.
//!
//! `assets/presets.json` holds every revision of every preset. Changing a preset in `layout::builtin` needs a new one;
//! the test `a_changed_preset_needs_a_new_revision` says how.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::app::Tab;
use crate::layout::{self, Area, Layout, ViewsLayout, WorkspaceFile};

/// What a workspace file started from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BasedOn {
    pub revision: u32,
    /// The newest revision the user was told about.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub told: u32,
    /// The arrangement of that revision, as its Upfit wrote it.
    pub layout: Value,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// One that cannot be read counts as none; it stays in the file as something unknown.
pub fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<Option<BasedOn>, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(d)?).ok())
}

static ALL: LazyLock<BTreeMap<String, Vec<BasedOn>>> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/presets.json")).unwrap_or_default());

fn revisions(preset: &str) -> &'static [BasedOn] {
    ALL.get(preset).map_or(&[], Vec::as_slice)
}

/// The newest revision of a preset, the one `layout::builtin` gives.
pub fn current(preset: &str) -> Option<BasedOn> {
    revisions(preset).last().cloned()
}

pub fn newest(preset: &str) -> u32 {
    revisions(preset).last().map_or(0, |r| r.revision)
}

/// An arrangement from a file, repaired like the one of the workspace. `None`: this Upfit cannot read it whole.
fn read(raw: &Value, preset: &str) -> Option<Layout> {
    let mut f = layout::builtin(preset)?;
    let (l, skipped) = crate::settings_file::fit(raw, Layout::default());
    f.layout = l;
    f.check().ok()?;
    skipped.is_empty().then_some(f.layout)
}

fn views(v: &ViewsLayout) -> ViewsLayout {
    let tree = crate::views::tree_from(v.tree.clone(), v.pair, v.split);
    ViewsLayout { floats: crate::viewtree::checked_floats(&v.floats, &tree), tree: Some(tree), pair: false, split: [0.5, 0.5], ..v.clone() }
}

/// The arrangement without what changes by just working: the tab in front, the view the mouse is in, the strip under
/// the views, Blender's tab, and what a single view shows.
fn plain(l: &Layout) -> Layout {
    let mut l = l.clone();
    l.dock.set_fronts(&[]);
    l.floating.iter_mut().for_each(|f| f.area.set_fronts(&[]));
    l.bottom_closed = false;
    l.blender_tab.clear();
    l.views = views(&l.views);
    l.views.active = 0;
    if !l.views.quad {
        l.views.views.clear();
        l.views.shading.clear();
        l.views.grid.clear();
    }
    l
}

/// The Mod kits tab goes and comes with its add-on, and comes back next to Preflight. So `base` may look three ways
/// without the user having done anything; the one that `now` is, if any.
fn untouched(base: &Layout, now: &Layout) -> Option<Layout> {
    const KITS: &str = "mod_kits";
    let has = |l: &Layout| l.dock.names().iter().chain(l.floating.iter().flat_map(|f| f.area.names()).collect::<Vec<_>>().iter()).any(|n| n == KITS);
    let now_plain = plain(now);
    if plain(base) == now_plain {
        return Some(base.clone());
    }
    let mut other = Layout { dock: base.dock.clone().clean(&mut |t| t != KITS)?, ..base.clone() };
    if has(now) {
        let mut dock = layout::build(&other);
        layout::insert_near(&mut dock, Tab::ModKits);
        layout::read(&mut dock, &mut other, &|_| None);
        other.hidden.clone_from(&base.hidden);
    }
    (plain(&other) == now_plain).then_some(other)
}

pub fn is_untouched(base: &Layout, now: &Layout) -> bool {
    untouched(base, now).is_some()
}

/// The arrangement `new` for somebody who had `base` and now has `now`. `None`: `now` is the user's own, or taking
/// `new` would lose something of it.
fn follow(base: &Layout, now: &Layout, new: &Layout) -> Option<Layout> {
    let base = untouched(base, now)?;
    let mut out = new.clone();
    if views(&base.views) == views(&new.views) {
        out.views = now.views.clone();
    } else if !now.views.quad && views(&base.views) != views(&now.views) {
        // the user looks from the front, say, and the new preset shows other views: which one is meant is not clear
        return None;
    }
    if now.bottom_closed != base.bottom_closed {
        out.bottom_closed = now.bottom_closed;
    }
    if now.blender_tab != base.blender_tab {
        out.blender_tab.clone_from(&now.blender_tab);
    }
    let was = base.dock.fronts();
    let mine: Vec<String> = now.dock.fronts().into_iter().filter(|t| !was.contains(t)).collect();
    out.dock.keep_fronts(&mine);
    Some(out)
}

#[derive(Debug, PartialEq)]
pub enum Settled {
    /// As it was in the file.
    Kept,
    /// The arrangement is the one of the newest preset now.
    Followed,
    /// The user's own stays; there is a panel to tell about.
    Tell(String),
}

/// After a workspace of the settings folder was read. Only `layout` and `based_on` can change here.
pub fn settle(f: &mut WorkspaceFile) -> Settled {
    // the user's own, by name or because it was saved or imported
    if f.custom || f.name != layout::title_of(&f.preset) {
        f.custom = true;
        return Settled::Kept;
    }
    if f.unknown.get("based_on").is_some() {
        return Settled::Kept;
    }
    let all = revisions(&f.preset);
    let Some(newest) = all.last() else { return Settled::Kept };
    // builds before this one wrote no number. Only an arrangement that is exactly one of the presets counts as untouched
    let on = f.based_on.get_or_insert_with(|| {
        let same = |r: &&BasedOn| read(&r.layout, &f.preset).is_some_and(|b| is_untouched(&b, &f.layout));
        all.iter().rev().find(same).unwrap_or(&all[0]).clone()
    });
    if on.revision >= newest.revision {
        return Settled::Kept;
    }
    let (Some(base), Some(new)) = (read(&on.layout, &f.preset), layout::builtin(&f.preset)) else { return Settled::Kept };
    if let Some(l) = follow(&base, &f.layout, &new.layout) {
        f.layout = l;
        f.based_on = new.based_on;
        return Settled::Followed;
    }
    let (had, have) = (shown(&base), shown(&f.layout));
    let added: Vec<&str> = layout::PANELS.iter().filter(|p| shown(&new.layout).iter().any(|n| n == p.0) && !had.iter().chain(&have).any(|n| n == p.0)).map(|p| p.2).collect();
    if added.is_empty() || on.told >= newest.revision {
        return Settled::Kept;
    }
    on.told = newest.revision;
    let title = layout::title_of(&f.preset);
    Settled::Tell(format!(
        "The {title} workspace has a new arrangement, with {}. Yours stays as you left it.\n\n\
         Workspace > Reset to {title} brings the new one. It also puts keys, mouse and colours back. To open only a panel, use Workspace > Panels.",
        added.join(", ")
    ))
}

/// For `wsdump`.
pub fn dump(f: &WorkspaceFile) -> String {
    let base = f.based_on.as_ref().and_then(|b| read(&b.layout, &f.preset));
    format!("custom {} based on {:?} of {} untouched {}", f.custom, f.based_on.as_ref().map(|b| b.revision), newest(&f.preset), base.is_some_and(|b| is_untouched(&b, &f.layout)))
}

fn shown(l: &Layout) -> Vec<String> {
    let mut v = l.dock.names();
    l.floating.iter().for_each(|f| v.extend(f.area.names()));
    v
}

/// The arrangement of the preset with everything else as it is now ("Reset layout").
pub fn arrangement_only(w: &crate::workspace::Workspace) -> WorkspaceFile {
    let f = layout::builtin(&w.preset).or_else(|| layout::builtin("upfit")).unwrap();
    let mut unknown = w.unknown.clone();
    if let Some(o) = unknown.as_object_mut() {
        o.remove("based_on");
    }
    WorkspaceFile {
        keymap: w.keymap.to_file(),
        navigation: w.nav.clone(),
        theme: w.theme.clone(),
        name: w.name.clone(),
        custom: w.custom,
        based_on: f.based_on.filter(|_| !w.custom),
        unknown,
        ..f
    }
}

impl Area {
    fn each_leaf(&mut self, f: &mut impl FnMut(&[String], &mut usize)) {
        match self {
            Area::Tabs { tabs, active } => f(tabs, active),
            Area::LeftRight { a, b, .. } | Area::TopBottom { a, b, .. } => {
                a.each_leaf(f);
                b.each_leaf(f);
            }
        }
    }

    /// The tab in front of every area.
    fn fronts(&self) -> Vec<String> {
        let mut v = vec![];
        self.clone().each_leaf(&mut |tabs, active| v.extend(tabs.get(*active).cloned()));
        v
    }

    /// The first tab in front everywhere, or one of these.
    fn set_fronts(&mut self, front: &[String]) {
        self.each_leaf(&mut |tabs, active| *active = tabs.iter().position(|t| front.contains(t)).unwrap_or(0));
    }

    /// Bring these to the front and leave the other areas as they are.
    fn keep_fronts(&mut self, front: &[String]) {
        self.each_leaf(&mut |tabs, active| *active = tabs.iter().position(|t| front.contains(t)).unwrap_or(*active));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tabs(t: &[&str]) -> Area {
        Area::Tabs { tabs: t.iter().map(|s| s.to_string()).collect(), active: 0 }
    }

    fn lr(at: f32, a: Area, b: Area) -> Area {
        Area::LeftRight { at, a: Box::new(a), b: Box::new(b) }
    }

    /// The arrangement of an imagined earlier preset, without the Notes panel.
    fn older() -> Layout {
        let mut f = layout::builtin("upfit").unwrap();
        f.layout.dock = lr(0.3, tabs(&["scene", "modify"]), lr(0.6, tabs(&["viewport"]), tabs(&["preflight", "mod_kits", "properties"])));
        f.layout.hidden.clear();
        f.check().unwrap();
        f.layout
    }

    /// A file of revision 0 of `preset`, with the user's own colours and keys.
    fn file(preset: &str, base: &Layout, now: Layout) -> WorkspaceFile {
        let mut f = layout::builtin(preset).unwrap();
        f.theme.set("accent", eframe::egui::Color32::from_rgb(1, 2, 3));
        f.theme.density = 0.9;
        f.keymap.changes.insert("view.grid".into(), vec!["J".into()]);
        f.navigation.invert_wheel = true;
        f.based_on = Some(BasedOn { revision: 0, told: 0, layout: serde_json::to_value(base).unwrap() });
        f.layout = now;
        // as it comes from the disk
        WorkspaceFile::parse(&f.text()).unwrap().0
    }

    fn rest(f: &WorkspaceFile) -> Value {
        let mut v = serde_json::to_value(f).unwrap();
        let o = v.as_object_mut().unwrap();
        o.remove("layout");
        o.remove("based_on");
        v
    }

    #[test]
    fn a_changed_preset_needs_a_new_revision() {
        let mut all = ALL.clone();
        let mut changed = vec![];
        for (id, _, _) in layout::BUILTIN {
            let now = layout::exact(&layout::builtin(id).unwrap().layout);
            let list = all.entry((*id).into()).or_default();
            if list.last().is_none_or(|r| r.layout != now) {
                changed.push(*id);
                list.push(BasedOn { revision: list.last().map_or(1, |r| r.revision + 1), told: 0, layout: now });
            }
        }
        if !changed.is_empty() && std::env::var_os("UPFIT_NEW_PRESET_REVISION").is_some() {
            let lists: Vec<String> = all.iter().map(|(id, l)| format!("{}: [\n{}\n]", json!(id), l.iter().map(|r| serde_json::to_string(r).unwrap()).collect::<Vec<_>>().join(",\n"))).collect();
            std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/presets.json"), format!("{{\n{}\n}}\n", lists.join(",\n"))).unwrap();
        }
        assert!(changed.is_empty(), "the arrangement of {changed:?} is not the newest one in assets/presets.json. Run this test once with UPFIT_NEW_PRESET_REVISION=1: it adds a revision. Never edit or remove an old one.");
        for (id, list) in ALL.iter() {
            assert!(list.iter().zip(1..).all(|(r, n)| r.revision == n), "{id}: revisions are 1, 2, 3...");
        }
    }

    #[test]
    fn untouched_and_older_follows_and_nothing_else_changes() {
        let mut f = file("upfit", &older(), older());
        let before = rest(&f);
        assert_eq!(settle(&mut f), Settled::Followed);
        let new = layout::builtin("upfit").unwrap();
        assert_eq!((&f.layout.dock, &f.layout.hidden, &f.based_on), (&new.layout.dock, &new.layout.hidden, &new.based_on));
        assert_eq!(rest(&f), before, "colours, keys, mouse and name stay");
        assert_eq!(settle(&mut f), Settled::Kept, "once");
    }

    #[test]
    fn working_with_upfit_is_not_changing_the_arrangement() {
        let mut now = older();
        now.dock.set_fronts(&["modify".into(), "properties".into()]);
        now.bottom_closed = true;
        now.views.views[3] = "front".into();
        now.views.shading[3] = "wire".into();
        // as the running app writes the split of the views
        now.views.tree = Some(crate::views::tree_from(None, false, now.views.split));
        let mut f = file("upfit", &older(), now);
        assert_eq!(settle(&mut f), Settled::Followed);
        assert_eq!((f.layout.views.views[3].as_str(), f.layout.views.shading[3].as_str(), f.layout.bottom_closed), ("front", "wire", true), "but it is not lost");
        let fronts = f.layout.dock.fronts();
        assert!(fronts.contains(&"modify".into()) && fronts.contains(&"properties".into()), "{fronts:?}");
    }

    /// The tab leaves with its add-on and comes back next to Preflight.
    #[test]
    fn the_mod_kits_tab_does_not_count() {
        for back in [false, true] {
            let mut now = layout::builtin("upfit").unwrap().layout;
            let base = now.clone();
            now.dock = now.dock.clean(&mut |t| t != "mod_kits").unwrap();
            if back {
                let mut dock = layout::build(&now);
                layout::insert_near(&mut dock, Tab::ModKits);
                layout::read(&mut dock, &mut now, &|_| None);
                assert_ne!(now.dock, base.dock, "it is at another place then");
            }
            assert!(is_untouched(&base, &now), "{back}");
            now.hidden.push("mod_kits".into());
            assert!(!is_untouched(&base, &now), "closed by the user");
        }
    }

    type Change = fn(&mut Layout);

    /// Every single thing a user can do to the arrangement.
    #[test]
    fn any_change_of_the_user_is_kept_exactly() {
        let changes: &[(&str, Change)] = &[
            ("a split moved by a hair", |l| if let Area::LeftRight { at, .. } = &mut l.dock { *at += 0.0005 }),
            ("tabs in another order", |l| l.dock.each_first(|t| t.reverse())),
            ("a panel closed", |l| {
                l.dock = l.dock.clone().clean(&mut |t| t != "modify").unwrap();
                l.hidden.insert(0, "modify".into());
            }),
            ("a panel floats", |l| {
                l.dock = l.dock.clone().clean(&mut |t| t != "modify").unwrap();
                l.floating.push(layout::Floating { rect: [5.0, 5.0, 300.0, 300.0], area: tabs(&["modify"]) });
            }),
            ("a closed panel opened", |l| {
                l.dock.each_first(|t| t.push("health".into()));
                l.hidden.retain(|h| h != "health");
            }),
            ("Mod kits moved", |l| {
                l.dock = l.dock.clone().clean(&mut |t| t != "mod_kits").unwrap();
                l.dock.each_first(|t| t.insert(0, "mod_kits".into()));
            }),
            ("Mod kits closed", |l| {
                l.dock = l.dock.clone().clean(&mut |t| t != "mod_kits").unwrap();
                l.hidden.push("mod_kits".into());
            }),
            ("four views", |l| l.views.quad = true),
            ("the views split elsewhere", |l| l.views.split = [0.4, 0.5]),
            ("a floating view", |l| l.views.floats.push(crate::viewtree::Float { pane: 5, at: [0.1, 0.1, 0.3, 0.3] })),
            ("the tool rows", |l| l.view_rows = false),
            ("the tool bar", |l| l.top_bar = true),
            ("the command tabs", |l| l.ribbon = true),
            ("the header", |l| l.header = true),
            ("the tool column", |l| l.shelf = true),
            ("the transform column", |l| l.sidebar = true),
            ("the switches", |l| l.status_switches = true),
            ("object tools", |l| l.object_tools = true),
            ("dummy axes", |l| l.dummy_axes = Some(false)),
            ("scene layers", |l| l.scene_layers = true),
            ("LODs on the right", |l| l.lods_right = true),
            ("LOD rows", |l| l.lod_rows = false),
            ("compound LODs", |l| l.compound_lods = true),
            ("the livery", |l| l.livery = false),
            ("the scene strip", |l| l.scene_strip = true),
            ("the vertical strip", |l| l.props_strip = true),
            ("the status bar", |l| l.status_bar = false),
            ("a part of the bar", |l| l.bars_off.push("axes".into())),
            ("toolbar labels", |l| l.labels = "icons".into()),
        ];
        for (what, change) in changes {
            let mut now = older();
            change(&mut now);
            let mut f = file("upfit", &older(), now.clone());
            let layout = f.layout.clone();
            assert!(matches!(settle(&mut f), Settled::Tell(_)), "{what}");
            assert_eq!(f.layout, layout, "{what}");
            assert_eq!(f.based_on.unwrap().revision, 0, "{what}");
        }
    }

    /// With several views each one belongs to the arrangement.
    #[test]
    fn another_view_in_four_views_is_a_change() {
        let mut base = older();
        base.views.quad = true;
        let mut now = base.clone();
        now.views.active = 1;
        assert!(is_untouched(&base, &now), "the mouse was over another one");
        now.views.views[2] = "back".into();
        assert!(!is_untouched(&base, &now));
    }

    #[test]
    fn what_cannot_be_carried_over_is_not_replaced() {
        let (base, mut new) = (older(), layout::builtin("upfit").unwrap().layout);
        new.views.quad = true;
        assert!(follow(&base, &base, &new).unwrap().views.quad);
        let mut now = base.clone();
        now.views.views[3] = "front".into();
        assert_eq!(follow(&base, &now, &new), None);
    }

    #[test]
    fn a_new_panel_is_told_once_and_never_opened() {
        let mut now = older();
        now.livery = false;
        let mut f = file("upfit", &older(), now);
        let Settled::Tell(text) = settle(&mut f) else { panic!() };
        assert!(text.contains("Notes") && text.contains("Workspace > Reset to Upfit") && !text.contains("Scene") && !text.contains("Mod kits"), "{text}");
        let mut again = WorkspaceFile::parse(&f.text()).unwrap().0;
        assert_eq!(settle(&mut again), Settled::Kept);
        assert_eq!(again.layout, f.layout);
        // no panel is new to somebody who has them all
        let mut now = layout::builtin("upfit").unwrap().layout;
        now.livery = false;
        assert_eq!(settle(&mut file("upfit", &older(), now)), Settled::Kept);
    }

    #[test]
    fn custom_workspaces_are_left_alone() {
        let mut named = file("upfit", &older(), older());
        named.name = "Night shift".into();
        // saved by the user under the name of the preset
        let mut saved = file("upfit", &older(), older());
        saved.custom = true;
        let mut old = file("zmodeler", &older(), older());
        old.name = "Mine".into();
        old.based_on = None;
        for mut f in [named, saved, old] {
            let before = f.clone();
            assert_eq!(settle(&mut f), Settled::Kept);
            assert_eq!((&f.layout, &f.based_on, f.custom), (&before.layout, &before.based_on, true));
        }
    }

    #[test]
    fn a_file_without_a_number_is_compared_with_the_presets() {
        for (id, _, _) in layout::BUILTIN {
            let mut f = layout::builtin(id).unwrap();
            f.based_on = None;
            assert!(!f.text().contains("based_on"));
            let mut same = WorkspaceFile::parse(&f.text()).unwrap().0;
            assert_eq!((settle(&mut same), &same.layout), (Settled::Kept, &f.layout));
            assert_eq!(same.based_on.unwrap().revision, newest(id), "{id}");
            // one split moved: the user's, now and after every later preset
            f.layout.status_bar = false;
            let mut own = WorkspaceFile::parse(&f.text()).unwrap().0;
            assert_eq!((settle(&mut own), &own.layout), (Settled::Kept, &f.layout));
            let base = own.based_on.unwrap();
            assert_eq!(base.revision, 1);
            assert!(!is_untouched(&read(&base.layout, id).unwrap(), &own.layout), "{id}");
        }
    }

    #[test]
    fn the_settings_of_older_builds_stay() {
        for text in [include_str!("../fixtures/workspace_beta_1.json"), include_str!("../fixtures/workspace_before_103.json")] {
            let mut f = WorkspaceFile::parse(text).unwrap().0;
            let before = f.clone();
            assert_eq!(settle(&mut f), Settled::Kept);
            assert_eq!((f.layout, rest(&before)["theme"].clone()), (before.layout, serde_json::to_value(&f.theme).unwrap()));
        }
    }

    /// A build of revision 9, with a panel this one does not know.
    fn newer() -> Value {
        let mut v = serde_json::to_value(layout::builtin("upfit").unwrap()).unwrap();
        let dock = json!({ "left_right": { "at": 0.3, "a": { "tabs": { "tabs": ["scene", "minimap"], "active": 0 } }, "b": { "tabs": { "tabs": ["viewport", "properties"], "active": 0 } } } });
        v["layout"]["dock"] = dock;
        v["layout"]["hologram"] = 3.into();
        v["based_on"] = json!({ "revision": 9, "layout": v["layout"], "reason": "later" });
        v
    }

    #[test]
    fn a_newer_file_comes_back_as_it_was() {
        let v = newer();
        let (mut f, notes) = WorkspaceFile::parse(&v.to_string()).unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(settle(&mut f), Settled::Kept);
        assert_eq!(f.layout.dock.names(), ["scene", "viewport", "properties"]);
        // colours changed here
        f.theme.density = 0.7;
        let text = f.text();
        let out: Value = serde_json::from_str(&text).unwrap();
        assert_eq!((&out["layout"]["dock"], &out["layout"]["hologram"], &out["based_on"]), (&v["layout"]["dock"], &v["layout"]["hologram"], &v["based_on"]));
        let (g, notes) = WorkspaceFile::parse(&text).unwrap();
        assert!(notes.is_empty(), "said once: {notes:?}");
        assert_eq!(g.text(), text);
    }

    #[test]
    fn a_newer_file_changed_here_is_the_users_for_the_newer_one() {
        let v = newer();
        let mut f = WorkspaceFile::parse(&v.to_string()).unwrap().0;
        settle(&mut f);
        f.layout.dock = lr(0.5, tabs(&["scene"]), tabs(&["viewport", "properties"]));
        let out: Value = serde_json::from_str(&f.text()).unwrap();
        assert_eq!(out["based_on"], v["based_on"], "the number and the arrangement it came from stay");
        assert_ne!(out["layout"]["dock"], v["layout"]["dock"]);
        // and what the newer one would do with it
        let on = WorkspaceFile::parse(&f.text()).unwrap().0;
        assert!(!is_untouched(&read(&v["layout"], "upfit").unwrap(), &on.layout));
    }

    #[test]
    fn a_number_that_cannot_be_read_means_hands_off() {
        for bad in [json!("x"), json!({ "revision": -1 }), json!({ "revision": 0, "layout": 7 })] {
            let mut v = serde_json::to_value(file("upfit", &older(), older())).unwrap();
            v["based_on"] = bad.clone();
            let (mut f, notes) = WorkspaceFile::parse(&v.to_string()).unwrap();
            assert_eq!((notes.len(), settle(&mut f)), (0, Settled::Kept), "{bad}");
            assert_eq!(f.layout, WorkspaceFile::parse(&v.to_string()).unwrap().0.layout);
            let out: Value = serde_json::from_str(&f.text()).unwrap();
            assert_eq!(out["based_on"], bad);
        }
    }

    impl Area {
        fn each_first(&mut self, f: impl FnOnce(&mut Vec<String>)) {
            match self {
                Area::Tabs { tabs, .. } => f(tabs),
                Area::LeftRight { a, .. } | Area::TopBottom { a, .. } => a.each_first(f),
            }
        }
    }
}
