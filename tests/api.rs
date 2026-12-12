//! Behaviour of the public API.

use std::fs;
use std::path::Path;

use oxlight::{font_style, Error, HighlightOptions, Highlighter, MergeWhitespaces};

fn fixture(path: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(path),
    )
    .unwrap()
}

fn rust_highlighter() -> Highlighter {
    let mut h = Highlighter::new();
    h.load_language_json(&fixture("langs/rust.json")).unwrap();
    h.load_theme_json(&fixture("themes/github-dark.json"))
        .unwrap();
    h
}

#[test]
fn plain_text_is_escaped_without_colors() {
    let h = rust_highlighter();
    let html = h
        .code_to_html(
            "a < b && c\n",
            &HighlightOptions::new("text", "github-dark"),
        )
        .unwrap();
    assert_eq!(
        html,
        "<pre class=\"shiki github-dark\" style=\"background-color:#24292e;color:#e1e4e8\" tabindex=\"0\"><code>\
         <span class=\"line\"><span>a &#x3C; b &#x26;&#x26; c</span></span>\n<span class=\"line\"><span></span></span></code></pre>"
    );
}

#[test]
fn unknown_language_and_theme_are_errors() {
    let h = rust_highlighter();
    let err = h
        .code_to_html("x", &HighlightOptions::new("cobol", "github-dark"))
        .unwrap_err();
    assert!(matches!(err, Error::UnknownLanguage(ref l) if l == "cobol"));
    let err = h
        .code_to_html("x", &HighlightOptions::new("rust", "nope"))
        .unwrap_err();
    assert!(matches!(err, Error::UnknownTheme(_)));
}

#[test]
fn aliases_resolve_to_languages() {
    let h = rust_highlighter();
    assert_eq!(h.language("rs").map(|l| l.name.as_str()), Some("rust"));
    let a = h
        .code_to_html("fn x() {}", &HighlightOptions::new("rs", "github-dark"))
        .unwrap();
    let b = h
        .code_to_html("fn x() {}", &HighlightOptions::new("rust", "github-dark"))
        .unwrap();
    assert_eq!(a, b);
}

#[test]
fn tokens_have_byte_offsets_and_styles() {
    let h = rust_highlighter();
    let mut options = HighlightOptions::new("rust", "github-dark");
    options.include_scopes = true;
    let result = h.code_to_tokens("let é = 1;\nfn f() {}", &options).unwrap();
    assert_eq!(result.fg, "#e1e4e8");
    assert_eq!(result.tokens.len(), 2);
    let line = &result.tokens[0];
    assert_eq!(line[0].content, "let");
    assert_eq!(line[0].color.as_deref(), Some("#F97583"));
    let reconstructed: String = line.iter().map(|t| t.content.as_str()).collect();
    assert_eq!(reconstructed, "let é = 1;");
    let one = line.iter().find(|t| t.content.trim() == "1").unwrap();
    assert_eq!(
        &"let é = 1;\nfn f() {}"[one.offset..one.offset + one.content.len()],
        one.content
    );
    assert_eq!(result.tokens[1][0].offset, 12); // "é" is two bytes
    let scopes = line[0].scopes.as_ref().unwrap();
    assert_eq!(scopes[0], "source.rust");
    assert!(scopes.iter().any(|s| s.starts_with("keyword")));
}

#[test]
fn whitespace_merging_modes() {
    let h = rust_highlighter();
    let code = "let x = 1";
    let mut options = HighlightOptions::new("rust", "github-dark");
    let token_contents = |options: &HighlightOptions| {
        let result = h.code_to_tokens(code, options).unwrap();
        result.tokens[0]
            .iter()
            .map(|token| token.content.clone())
            .collect::<Vec<_>>()
    };
    let default_html = h.code_to_html(code, &options).unwrap();
    let grammar_tokens = ["let", " x ", "=", " ", "1"];
    assert_eq!(token_contents(&options), grammar_tokens);
    assert!(default_html.contains(r##"<span style="color:#79B8FF"> 1</span>"##));

    options.merge_whitespaces = MergeWhitespaces::Keep;
    assert_eq!(token_contents(&options), grammar_tokens);
    let kept_html = h.code_to_html(code, &options).unwrap();
    assert!(kept_html.contains(r##"<span style="color:#79B8FF">1</span>"##));

    options.merge_whitespaces = MergeWhitespaces::Merge;
    assert_eq!(token_contents(&options), ["let", " x ", "=", " 1"]);
    assert_eq!(h.code_to_html(code, &options).unwrap(), default_html);

    options.merge_whitespaces = MergeWhitespaces::Never;
    assert_eq!(
        token_contents(&options),
        ["let", " ", "x", " ", "=", " ", "1"]
    );
    let split_html = h.code_to_html(code, &options).unwrap();
    assert!(split_html.contains(r##"<span style="color:#E1E4E8">x</span>"##));
}

#[test]
fn merging_preserves_serialized_css_equality_and_utf8_offsets() {
    let mut h = Highlighter::new();
    h.load_language_json(
        r#"{
            "name":"custom","scopeName":"source.custom","patterns":[
                {"match":"é","name":"colored"},{"match":"λ","name":"italic"}
            ]
        }"#,
    )
    .unwrap();
    h.load_theme_json(
        r##"{
            "name":"test","tokenColors":[
                {"scope":"colored","settings":{"foreground":"#111111"}},
                {"scope":"italic","settings":{"foreground":"#222222","fontStyle":"italic"}}
            ]
        }"##,
    )
    .unwrap();
    let mut options = HighlightOptions::new("custom", "test");
    options.merge_same_style_tokens = true;
    options
        .color_replacements
        .insert("#111111".into(), "var(--é&\");font-style:italic".into());
    options
        .color_replacements
        .insert("#222222".into(), "var(--é&\")".into());

    let code = "éλ\r\néλ";
    let result = h.code_to_tokens(code, &options).unwrap();
    for (line, offset) in result.tokens.iter().zip([0, 6]) {
        assert_eq!(line.len(), 1);
        assert_eq!(line[0].content, "éλ");
        assert_eq!(line[0].offset, offset);
    }
    let html = h.code_to_html(code, &options).unwrap();
    assert_eq!(
        html.matches(r#"<span style="color:var(--é&#x26;&#x22;);font-style:italic">éλ</span>"#)
            .count(),
        2
    );
}

#[test]
fn concurrent_first_use_produces_identical_html() {
    let h = rust_highlighter();
    let code = include_str!("fixtures/samples/hello.rust.txt");
    let options = HighlightOptions::new("rust", "github-dark");
    std::thread::scope(|scope| {
        let workers = (0..4)
            .map(|_| scope.spawn(|| h.code_to_html(code, &options).unwrap()))
            .collect::<Vec<_>>();
        for worker in workers {
            assert_eq!(
                worker.join().unwrap(),
                include_str!("fixtures/expected/hello.rust__github-dark.html")
            );
        }
    });
}

#[test]
fn vscode_theme_with_non_hex_colors() {
    let mut h = rust_highlighter();
    h.load_theme_json(
        r#"{
          "name": "vars",
          "type": "light",
          "colors": { "editor.foreground": "var(--fg)", "editor.background": "var(--bg)" },
          "tokenColors": [
            { "scope": "keyword", "settings": { "foreground": "var(--kw)", "fontStyle": "bold underline" } }
          ]
        }"#,
    )
    .unwrap();
    let result = h
        .code_to_tokens("let x", &HighlightOptions::new("rust", "vars"))
        .unwrap();
    assert_eq!(result.fg, "var(--fg)");
    assert_eq!(result.bg, "var(--bg)");
    let kw = &result.tokens[0][0];
    assert_eq!(kw.content, "let");
    assert_eq!(kw.color.as_deref(), Some("var(--kw)"));
    assert_eq!(kw.font_style, font_style::BOLD | font_style::UNDERLINE);
    assert_eq!(
        kw.style_string(),
        "color:var(--kw);font-weight:bold;text-decoration:underline"
    );
}

#[test]
fn non_hex_theme_colors_do_not_replace_real_hex_or_alias_runtime_keys() {
    let mut h = rust_highlighter();
    h.load_theme_json(
        r##"{
            "name":"placeholder",
            "fg":"var(--fg)",
            "bg":"#ffffff",
            "colorReplacements":{"#00000002":"blue"},
            "tokenColors":[
                {"scope":"keyword","settings":{"foreground":"#00000001"}},
                {"scope":"constant.numeric","settings":{"foreground":"#00000002"}}
            ]
        }"##,
    )
    .unwrap();
    let code = "let x = 1";
    let mut options = HighlightOptions::new("rust", "placeholder");
    let result = h.code_to_tokens(code, &options).unwrap();
    let color = |result: &oxlight::TokensResult, content: &str| {
        result.tokens[0]
            .iter()
            .find(|token| token.content.trim() == content)
            .unwrap()
            .color
            .clone()
    };
    assert_eq!(color(&result, "let").as_deref(), Some("#00000001"));
    assert_eq!(color(&result, "x").as_deref(), Some("var(--fg)"));
    assert_eq!(color(&result, "1").as_deref(), Some("blue"));

    options
        .color_replacements
        .insert("#00000002".into(), "green".into());
    options
        .color_replacements
        .insert("#00000003".into(), "red".into());
    options
        .color_replacements
        .insert("var(--fg)".into(), "orange".into());
    let result = h.code_to_tokens(code, &options).unwrap();
    assert_eq!(result.fg, "orange");
    assert_eq!(color(&result, "x").as_deref(), Some("var(--fg)"));
    assert_eq!(color(&result, "1").as_deref(), Some("green"));
}

#[test]
fn color_replacements_option() {
    let h = rust_highlighter();
    let mut options = HighlightOptions::new("rust", "github-dark");
    options
        .color_replacements
        .insert("#f97583".into(), "red".into());
    let result = h.code_to_tokens("let x", &options).unwrap();
    assert_eq!(result.tokens[0][0].color.as_deref(), Some("red"));
}

#[test]
fn highlighter_can_be_shared_between_threads() {
    let h = std::sync::Arc::new(rust_highlighter());
    let handles: Vec<_> = (0..4)
        .map(|i| {
            let h = h.clone();
            std::thread::spawn(move || {
                h.code_to_html(
                    &format!("fn f{i}() {{ {i} }}"),
                    &HighlightOptions::new("rust", "github-dark"),
                )
                .unwrap()
            })
        })
        .collect();
    for (i, handle) in handles.into_iter().enumerate() {
        assert!(handle.join().unwrap().contains(&format!("f{i}")));
    }
}

#[test]
fn multiple_themes_align_different_unicode_token_boundaries() {
    let mut h = Highlighter::new();
    h.load_language_json(
        r#"{
          "name": "sample",
          "scopeName": "source.sample",
          "patterns": [
            { "match": "é", "name": "letter.accented" },
            { "match": "🦀", "name": "symbol.crab" },
            { "match": "x", "name": "letter.ascii" }
          ]
        }"#,
    )
    .unwrap();
    h.load_theme_json(
        r##"{
          "name": "accented",
          "colors": { "editor.foreground": "#aaaaaa" },
          "tokenColors": [{ "scope": "letter.accented,symbol.crab", "settings": { "foreground": "#ff0000" } }]
        }"##,
    )
    .unwrap();
    h.load_theme_json(
        r##"{
          "name": "ascii",
          "colors": { "editor.foreground": "#bbbbbb" },
          "tokenColors": [{ "scope": "symbol.crab,letter.ascii", "settings": { "foreground": "#0000ff" } }]
        }"##,
    )
    .unwrap();
    h.load_theme_json(r##"{ "name": "flat", "colors": { "editor.foreground": "#cccccc" } }"##)
        .unwrap();

    let mut options = HighlightOptions::with_themes(
        "sample",
        [("light", "accented"), ("dark", "ascii"), ("flat", "flat")],
    );
    options.tokenize_time_limit = None;
    let repetitions = 1_000;
    let code = format!("{}\r\n\r\né🦀x", "é🦀x".repeat(repetitions));
    let result = h.code_to_tokens(&code, &options).unwrap();
    assert_eq!(result.tokens.len(), 3);
    assert!(result.tokens[1].is_empty());

    let expected = [
        (
            "é",
            0,
            "color:#FF0000;--shiki-dark:#BBBBBB;--shiki-flat:#CCCCCC",
        ),
        (
            "🦀",
            2,
            "color:#FF0000;--shiki-dark:#0000FF;--shiki-flat:#CCCCCC",
        ),
        (
            "x",
            6,
            "color:#AAAAAA;--shiki-dark:#0000FF;--shiki-flat:#CCCCCC",
        ),
    ];
    for (line, start, repeats) in [
        (&result.tokens[0], 0, repetitions),
        (&result.tokens[2], 7 * repetitions + 4, 1),
    ] {
        assert_eq!(line.len(), 3 * repeats);
        for (chunk, tokens) in line.as_chunks::<3>().0.iter().enumerate() {
            for (token, (content, offset, style)) in tokens.iter().zip(expected) {
                assert_eq!(token.content, content);
                assert_eq!(token.offset, start + 7 * chunk + offset);
                assert_eq!(token.style_string(), style);
            }
        }
    }
}
