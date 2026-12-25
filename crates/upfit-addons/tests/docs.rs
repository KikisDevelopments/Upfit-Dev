//! docs/addons.md keeps the generated host API block in sync with the code, documents every
//! `ctx` path / `upfit.*` name, and its example manifest + walkthrough match addons/_example.

mod common;

const BEGIN: &str = "<!-- BEGIN generated host-api -->\n";
const END: &str = "<!-- END generated host-api -->";

#[test]
fn addons_docs_in_sync() {
    assert!(upfit_addons::docs::undocumented().is_empty(), "describe these in crates/upfit-addons/src/docs.rs: {:?}", upfit_addons::docs::undocumented());
    let path = common::repo().join("docs/addons.md");
    let doc = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
    let (a, rest) = doc.split_once(BEGIN).expect("BEGIN marker");
    let (_, b) = rest.split_once(END).expect("END marker");
    let fresh = format!("{a}{BEGIN}{}{END}{b}", upfit_addons::docs::host_api_markdown());
    if std::env::var_os("UPFIT_BLESS").is_some() {
        std::fs::write(&path, &fresh).unwrap();
    }
    assert!(doc == fresh, "docs/addons.md host API block is stale (UPFIT_BLESS=1 cargo test -p upfit-addons --test docs)");
    // the walkthrough quotes the example's manifest verbatim
    let toml = std::fs::read_to_string(common::example_dir().join("addon.toml")).unwrap().replace("\r\n", "\n");
    assert!(doc.contains(&toml), "docs/addons.md must quote addons/_example/addon.toml verbatim");
    let toml = std::fs::read_to_string(common::repo().join("addons/_example_tools/addon.toml")).unwrap().replace("\r\n", "\n");
    assert!(doc.contains(&toml), "docs/addons.md must quote addons/_example_tools/addon.toml verbatim");
    for kind in ["text", "bool", "int", "float", "enum", "extra", "extras", "siren", "color", "list"] {
        assert!(doc.contains(&format!("| `{kind}`")), "form field type {kind} undocumented");
    }
}

/// The widget and overlay tables name exactly the types the host accepts.
#[test]
fn v2_types_are_documented() {
    fn accepted<T: serde::de::DeserializeOwned>() -> Vec<String> {
        let e = serde_json::from_value::<T>(serde_json::json!({"type": "?"})).err().expect("no such type").to_string();
        e.split('`').skip(3).step_by(2).map(str::to_string).collect()
    }
    assert_eq!(accepted::<upfit_sdk::Widget>(), upfit_addons::docs::WIDGET_DOCS.iter().map(|w| w.0).collect::<Vec<_>>());
    assert_eq!(accepted::<upfit_sdk::Overlay>(), upfit_addons::docs::OVERLAY_DOCS.iter().map(|w| w.0).collect::<Vec<_>>());
}
