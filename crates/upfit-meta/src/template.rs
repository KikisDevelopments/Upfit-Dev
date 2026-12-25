//! A project's metadata set: file name -> text, initialised from the vanilla `police`
//! entries renamed to the project's model (same text `tools/make_install_layouts.py`
//! writes, so a fresh project packages exactly like the Python tool).

use std::collections::BTreeMap;

pub const VEHICLES: &str = "vehicles.meta";
pub const CARVARIATIONS: &str = "carvariations.meta";
pub const HANDLING: &str = "handling.meta";
/// Written by the lighting editor (`upfit_meta::carcols`); the package builder falls back
/// to [`carcols_fallback`] when a project has none.
pub const CARCOLS: &str = "carcols.meta";

/// Default free siren id for a new project's copy of vanilla siren 13.
pub const DEFAULT_SIREN_ID: u32 = 113;

/// Project storage: `upfit_scene::Scene::props` key of each metadata file (journaled via
/// `SceneEdit::SetSceneProp`, like the lighting editor's `upfit.carcols.*` JSON).
pub const PROP_FILES: &[(&str, &str)] = &[(VEHICLES, "upfit.meta.vehicles"), (CARVARIATIONS, "upfit.meta.carvariations"), (HANDLING, "upfit.meta.handling")];
/// Project setting keys used by the export panel (`Scene::props`).
pub const PROP_AUTHOR: &str = "upfit.meta.author";
pub const PROP_CREDITS: &str = "upfit.meta.credits";
pub const PROP_TITLE: &str = "upfit.meta.title";
/// Text the game shows for the car / its make: `upfit_export::names` turns them into
/// the FiveM resource's text entries. Not set = nothing is written.
pub const PROP_DISPLAY_NAME: &str = "upfit.meta.display_name";
pub const PROP_MAKE_NAME: &str = "upfit.meta.make_name";
/// "1" = lock this project's exported models.
pub const PROP_LOCK: &str = "upfit.meta.lock";

pub fn prop_key(file: &str) -> Option<&'static str> {
    PROP_FILES.iter().find(|(f, _)| *f == file).map(|(_, k)| *k)
}

pub fn file_of_prop(key: &str) -> Option<&'static str> {
    PROP_FILES.iter().find(|(_, k)| *k == key).map(|(f, _)| *f)
}

/// The metadata files stored in a scene's props.
pub fn from_props(props: &[(String, String)]) -> BTreeMap<String, String> {
    props.iter().filter_map(|(k, v)| file_of_prop(k).map(|f| (f.to_string(), v.clone()))).collect()
}

/// (file, LML/FiveM data_file type), in the order install.xml lists them.
pub const DATA_FILES: &[(&str, &str)] = &[
    (VEHICLES, "VEHICLE_METADATA_FILE"),
    (HANDLING, "HANDLING_FILE"),
    (CARVARIATIONS, "VEHICLE_VARIATION_FILE"),
    (CARCOLS, "CARCOLS_FILE"),
];

/// The three files a project owns from the start (carcols comes from the lighting editor).
pub fn police_set(name: &str, siren_id: u32) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    m.insert(VEHICLES.to_string(), crate::vehicles::police_template(name));
    m.insert(CARVARIATIONS.to_string(), crate::carvariations::police_template(name, siren_id));
    m.insert(HANDLING.to_string(), crate::handling::police_template(name));
    m
}

/// Vanilla siren setting 13 ("police dual lightbar"), verbatim.
pub const SIREN_13: &str = include_str!("../data/police/siren_13.xml");

/// Same text as `tools/make_install_layouts.py::carcols_meta(name)`: vanilla siren 13
/// copied under `siren_id`.
pub fn carcols_fallback(name: &str, siren_id: u32) -> String {
    let s = crate::lf(SIREN_13);
    let s = s.trim();
    let s = s.replacen("<id value=\"13\" />", &format!("<id value=\"{siren_id}\" />"), 1);
    let s = s.replacen("<name>police dual lightbar</name>", &format!("<name>{name} (copy of vanilla 13 police dual lightbar)</name>"), 1);
    let body: Vec<String> = s.split('\n').map(|l| format!("    {l}")).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- vanilla siren setting 13 copied under id {siren_id} for {name} -->\n<CVehicleModelInfoVarGlobal>\n  <Sirens>\n{}\n  </Sirens>\n</CVehicleModelInfoVarGlobal>\n",
        body.join("\n")
    )
}

/// Model name of a metadata set (vehicles.meta first item), if parseable.
pub fn model_name(set: &BTreeMap<String, String>) -> Option<String> {
    let v = crate::vehicles::VehiclesMeta::parse(set.get(VEHICLES)?).ok()?;
    v.model_names().into_iter().next()
}

/// Rename the model across the set (vehicles.meta model/txd/handlingId/gameName,
/// handlingName, carvariations modelName). Returns the new set.
pub fn rename(set: &BTreeMap<String, String>, new: &str) -> BTreeMap<String, String> {
    let mut out = set.clone();
    let old = model_name(set);
    if let Some(t) = set.get(VEHICLES) {
        if let Ok(mut v) = crate::vehicles::VehiclesMeta::parse(t) {
            let hid = v.get(0, "handlingId");
            v.rename_model(0, new);
            out.insert(VEHICLES.into(), v.to_string());
            if let (Some(h), Some(hid)) = (set.get(HANDLING), hid) {
                if let Ok(mut hm) = crate::handling::HandlingMeta::parse(h) {
                    if let Some(i) = hm.find(&hid) {
                        if old.as_deref().map(|o| o.eq_ignore_ascii_case(&hid)) == Some(true) {
                            hm.set(i, "handlingName", &new.to_uppercase());
                            out.insert(HANDLING.into(), hm.to_string());
                        }
                    }
                }
            }
        }
    }
    if let (Some(c), Some(old)) = (set.get(CARVARIATIONS), old) {
        if let Ok(mut cv) = crate::carvariations::CarVariationsMeta::parse(c) {
            if let Some(i) = cv.find(&old) {
                let mut v = cv.variation(i).unwrap();
                v.model_name = new.to_string();
                cv.set_variation(i, &v);
                out.insert(CARVARIATIONS.into(), cv.to_string());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_and_rename() {
        let s = police_set("abc", 113);
        assert_eq!(model_name(&s).as_deref(), Some("abc"));
        let r = rename(&s, "xyz");
        assert_eq!(model_name(&r).as_deref(), Some("xyz"));
        assert!(r[HANDLING].contains("<handlingName>XYZ</handlingName>"));
        assert!(r[CARVARIATIONS].contains("<modelName>xyz</modelName>"));
        assert_eq!(rename(&r, "abc"), s);
        let c = carcols_fallback("abc", 113);
        assert!(c.contains("<id value=\"113\" />"));
    }
}
