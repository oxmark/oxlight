use oxlight::{HighlightOptions, Highlighter, Language};

fn highlighter() -> Highlighter {
    let mut highlighter = Highlighter::new();
    highlighter
        .load_theme_json(r#"{"name":"default"}"#)
        .unwrap();
    highlighter
}

fn scopes(highlighter: &Highlighter, language: &str, code: &str) -> Vec<String> {
    let mut options = HighlightOptions::new(language, "default");
    options.include_scopes = true;
    let mut result = highlighter.code_to_tokens(code, &options).unwrap();
    assert_eq!(result.tokens.len(), 1);
    assert_eq!(result.tokens[0].len(), 1);
    assert_eq!(result.tokens[0][0].content, code);
    result.tokens[0][0].scopes.take().unwrap()
}

#[test]
fn direct_match_injection_can_override_a_host_pattern() {
    let mut highlighter = highlighter();
    highlighter
        .load_language_json(
            r#"{
                "name": "host",
                "scopeName": "source.host",
                "patterns": [{ "match": "tag", "name": "keyword.host" }],
                "injections": {
                    "L:source.host": { "match": "tag", "name": "keyword.injected" }
                }
            }"#,
        )
        .unwrap();

    assert_eq!(
        scopes(&highlighter, "host", "tag"),
        ["source.host", "keyword.injected"]
    );
}

#[test]
fn tied_injections_follow_declaration_order_in_json_objects_and_arrays() {
    let json = r#"{
        "name": "host",
        "scopeName": "source.host",
        "injections": {
            "L:source.host": { "patterns": [{ "match": "tag", "name": "keyword.first" }] },
            "L:source": { "patterns": [{ "match": "tag", "name": "keyword.second" }] }
        }
    }"#;

    let other = r#"{"name":"other","scopeName":"source.other"}"#;
    let registrations = [
        vec![Language::from_json(json).unwrap()],
        Language::many_from_json(json).unwrap(),
        Language::many_from_json(&format!("[{other}, {json}]")).unwrap(),
    ];
    for languages in registrations {
        let mut highlighter = highlighter();
        for language in languages {
            highlighter.load_language(language);
        }
        assert_eq!(
            scopes(&highlighter, "host", "tag"),
            ["source.host", "keyword.first"]
        );
    }
}

#[test]
fn shared_scopes_keep_separate_top_level_grammars() {
    let first = r#"{
        "name":"first", "aliases":["first-alias"], "scopeName":"source.shared",
        "patterns":[{"match":"tag","name":"keyword.first"}]
    }"#;
    let second = r#"{
        "name":"second", "scopeName":"source.shared",
        "patterns":[{"match":"tag","name":"keyword.second"}]
    }"#;
    let consumer = r#"{
        "name":"consumer", "scopeName":"source.consumer",
        "patterns":[{"include":"source.shared"}]
    }"#;
    let mut highlighter = highlighter();
    highlighter
        .load_language_json(&format!("[{first}, {second}, {consumer}]"))
        .unwrap();

    assert_eq!(
        scopes(&highlighter, "first-alias", "tag"),
        ["source.shared", "keyword.first"]
    );
    assert_eq!(
        scopes(&highlighter, "second", "tag"),
        ["source.shared", "keyword.second"]
    );
    assert_eq!(
        scopes(&highlighter, "consumer", "tag"),
        ["source.consumer", "keyword.second"]
    );

    highlighter.load_language_json(first).unwrap();
    assert_eq!(
        scopes(&highlighter, "consumer", "tag"),
        ["source.consumer", "keyword.first"]
    );
    assert_eq!(
        scopes(&highlighter, "second", "tag"),
        ["source.shared", "keyword.second"]
    );
    assert_eq!(
        scopes(&highlighter, "first", "tag"),
        ["source.shared", "keyword.first"]
    );
}
