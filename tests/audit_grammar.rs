use oxlight::{HighlightOptions, Highlighter};

#[test]
fn highlights_html_with_an_accented_attribute() {
    let mut highlighter = Highlighter::new();
    highlighter
        .load_language_json(include_str!("fixtures/langs/html.json"))
        .unwrap();
    highlighter
        .load_theme_json(include_str!("fixtures/themes/github-dark.json"))
        .unwrap();

    let html = highlighter
        .code_to_html(
            "<p lang=\"fr\" café=\"ouvert\">Bonjour</p>",
            &HighlightOptions::new("html", "github-dark"),
        )
        .unwrap();

    assert!(html.contains("> café</span>"));
    assert!(html.contains(">Bonjour&#x3C;/</span>"));
}
