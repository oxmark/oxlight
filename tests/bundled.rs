#![cfg(feature = "bundled-grammars")]

use std::sync::LazyLock;

use miniz_oxide::deflate::compress_to_vec_zlib;
use oxlight::{Error, HighlightOptions, Highlighter};
use serde_json::json;

static BUNDLE: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut grammars = [
        json!({"name": "root", "scope": "source.root", "dependencies": [1, 2, 3, 0]}),
        json!({"name": "bridge", "scope": "source.bridge", "dependencies": []}),
        json!({"name": "leaf", "scope": "source.leaf", "dependencies": []}),
        json!({"name": "cold", "scope": "source.cold", "dependencies": [3]}),
        json!({"name": "document", "scope": "text.document", "dependencies": [4]}),
    ];
    let bodies = [
        r#"{"name":"root","scopeName":"source.root","aliases":["alias"],"patterns":[{"include":"source.bridge"}]}"#,
        r#"{"name":"bridge","scopeName":"source.bridge","patterns":[{"include":"source.leaf"}]}"#,
        r#"{"name":"leaf","scopeName":"source.leaf","patterns":[{"match":"x","name":"bundled.leaf"}]}"#,
        "malformed JSON",
        r#"{"name":"document","scopeName":"text.document","embeddedLangsLazy":["root"],"patterns":[{"include":"source.root"}]}"#,
    ];
    let mut records = Vec::new();
    for (grammar, body) in grammars.iter_mut().zip(bodies) {
        grammar["inject_to"] = json!([]);
        grammar["start"] = json!(records.len());
        records.extend(compress_to_vec_zlib(body.as_bytes(), 6));
        grammar["end"] = json!(records.len());
    }
    let catalog = serde_json::to_vec(&json!({
        "grammars": grammars,
        "names": [["alias", 0], ["cold", 3], ["document", 4], ["root", 0]],
    }))
    .unwrap();
    let mut bundle = u32::try_from(catalog.len()).unwrap().to_le_bytes().to_vec();
    bundle.extend(catalog);
    bundle.extend(records);
    bundle
});

fn highlighter() -> Highlighter {
    let mut h = Highlighter::with_bundled_grammars(&BUNDLE).unwrap();
    h.load_theme_json(
        r##"{
            "name":"test",
            "tokenColors":[
                {"scope":"bundled.leaf","settings":{"foreground":"#111111"}},
                {"scope":"custom.leaf","settings":{"foreground":"#222222"}},
                {"scope":"custom.root","settings":{"foreground":"#333333"}}
            ]
        }"##,
    )
    .unwrap();
    h
}

#[test]
fn bundled_grammars_load_on_demand_and_respect_custom_registrations() {
    let mut h = highlighter();
    assert!(h.loaded_languages().is_empty());

    let language = h.language("alias").unwrap();
    assert_eq!(language.name, "root");
    assert!(std::ptr::eq(language, h.language("root").unwrap()));
    assert_eq!(h.loaded_languages(), ["root"]);

    let options = HighlightOptions::new("alias", "test");
    let html = h.code_to_html("x", &options).unwrap();
    assert!(html.contains(r#"<span style="color:#111111">x</span>"#));
    assert_eq!(h.loaded_languages(), ["bridge", "leaf", "root"]);
    assert!(std::ptr::eq(language, h.language("root").unwrap()));
    assert_eq!(h.code_to_html("x", &options).unwrap(), html);
    assert_eq!(h.loaded_languages(), ["bridge", "leaf", "root"]);

    h.load_language_json(
        r#"{"name":"replacement","scopeName":"source.leaf","patterns":[{"match":"x","name":"custom.leaf"}]}"#,
    )
    .unwrap();
    let html = h.code_to_html("x", &options).unwrap();
    assert!(html.contains(r#"<span style="color:#222222">x</span>"#));

    h.load_language_json(
        r#"{"name":"root","scopeName":"source.root","patterns":[{"match":"y","name":"custom.root"},{"include":"source.bridge"}]}"#,
    )
    .unwrap();
    let html = h.code_to_html("yx", &options).unwrap();
    assert!(html.contains(r#"<span style="color:#333333">y</span>"#));
    assert!(html.contains(r#"<span style="color:#222222">x</span>"#));

    h.load_language_json(
        r#"{"name":"alias","scopeName":"source.alias","patterns":[{"include":"source.bridge"}]}"#,
    )
    .unwrap();
    assert_eq!(h.language("alias").unwrap().scope_name, "source.alias");
    let html = h.code_to_html("x", &options).unwrap();
    assert!(!html.contains("#222222"));
}

#[test]
fn lazily_embedded_languages_are_highlighted_without_being_loaded() {
    let h = highlighter();
    let html = h
        .code_to_html("x", &HighlightOptions::new("document", "test"))
        .unwrap();
    assert!(html.contains(r#"<span style="color:#111111">x</span>"#));
    assert_eq!(h.loaded_languages(), ["bridge", "document", "leaf", "root"]);
}

#[test]
fn malformed_bundled_registration_fails_at_first_use() {
    let h = highlighter();
    let error = h
        .code_to_html("x", &HighlightOptions::new("cold", "test"))
        .unwrap_err();
    assert!(matches!(
        error,
        Error::Invalid {
            kind: "grammar bundle",
            ..
        }
    ));
    assert!(h.loaded_languages().is_empty());
}
