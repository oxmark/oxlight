use oxlight::{HighlightOptions, Highlighter};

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
