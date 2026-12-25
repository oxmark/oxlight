//! Large or adversarial inputs: no crash, and time that grows linearly with
//! the input. Markdown authors control both the code and the meta string.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use oxlight::{HighlightOptions, Highlighter, Transformer};

fn fixture(path: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(path),
    )
    .unwrap()
}

fn highlighter() -> Highlighter {
    let mut h = Highlighter::new();
    // C++ embeds the four languages before it.
    for lang in [
        "json",
        "javascript",
        "markdown",
        "shellscript",
        "csharp",
        "c",
        "cpp-macro",
        "glsl",
        "regexp",
        "cpp",
    ] {
        h.load_language_json(&fixture(&format!("langs/{lang}.json")))
            .unwrap();
    }
    h.load_theme_json(&fixture("themes/github-dark.json"))
        .unwrap();
    h
}

/// Without the retry limit, a debug build takes 13 and 59 seconds on the
/// nested inputs below; with it, less than one.
const MAX_TIME: Duration = Duration::from_secs(5);

/// The fastest of three runs.
fn time(run: &dyn Fn()) -> Duration {
    (0..3)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed()
        })
        .min()
        .unwrap()
}

/// Asserts that `input(4 * n)` takes well under 16 times as long as
/// `input(n)`: about 4 times when linear, 16 times when quadratic.
fn assert_linear(name: &str, n: usize, run: impl Fn(usize)) {
    let small = time(&|| run(n));
    let large = time(&|| run(4 * n));
    let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-6);
    assert!(
        ratio < 9.0,
        "{name}: {small:?} for {n}, {large:?} for {}: ×{ratio:.1}",
        4 * n
    );
}

#[test]
fn deep_nesting_does_not_overflow_the_stack() {
    // One frame per bracket: dropping the tokenizer state frame by frame
    // keeps a small thread stack enough.
    let html = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(|| {
            let mut options = HighlightOptions::new("json", "github-dark");
            options.tokenize_time_limit = None;
            highlighter()
                .code_to_html(&"[".repeat(100_000), &options)
                .unwrap()
        })
        .unwrap()
        .join()
        .expect("no stack overflow");
    assert!(html.ends_with("</span></span></code></pre>"));
}

#[test]
fn nested_captures_do_not_overflow_the_stack() {
    // Each `<<<` of Bash tokenizes the rest of the line in a nested call.
    // The repetition checks that nothing builds up between renders, as it
    // did in WebAssembly, where an overflow does not end the process.
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(|| {
            let h = highlighter();
            let mut options = HighlightOptions::new("shellscript", "github-dark");
            options.tokenize_time_limit = None;
            let code = "<".repeat(5_000);
            for _ in 0..8 {
                let html = h.code_to_html(&code, &options).unwrap();
                assert_eq!(html.matches("&#x3C;").count(), 5_000);
            }
            let html = h.code_to_html("echo hi", &options).unwrap();
            assert!(html.contains(r#"<span style="color:#79B8FF">echo</span>"#));
        })
        .unwrap()
        .join()
        .expect("no stack overflow");
}

/// Asserts that `code` renders without a time limit in a time that only an
/// exponential search exceeds, and returns the HTML.
fn assert_fast(lang: &str, code: &str) -> String {
    let h = highlighter();
    let mut options = HighlightOptions::new(lang, "github-dark");
    options.tokenize_time_limit = None;
    // Compiles the regexes.
    h.code_to_html("a", &options).unwrap();
    let start = Instant::now();
    let html = h.code_to_html(code, &options).unwrap();
    let elapsed = start.elapsed();
    assert!(elapsed < MAX_TIME, "{lang}: {elapsed:?} for {code}");
    html
}

#[test]
fn csharp_comparisons_on_one_line_are_fast_and_highlighted() {
    let comparisons: Vec<_> = (0..20).map(|i| format!("a{i} < b{i}")).collect();
    let html = assert_fast(
        "csharp",
        &format!("if ({}) {{ }}", comparisons.join(" && ")),
    );
    // The last comparison is still highlighted.
    assert!(
        html.contains(r#"<span style="color:#E1E4E8"> b19) { }</span>"#),
        "{html}"
    );
}

#[test]
fn csharp_nested_generics_are_fast() {
    assert_fast("csharp", &"<a ".repeat(120));
}

#[test]
fn cpp_nested_brackets_are_fast() {
    assert_fast("cpp", &"{[(".repeat(50));
}

#[test]
fn cpp_words_on_one_line_are_linear() {
    // Recursive patterns read all the words from each of them.
    let h = highlighter();
    let mut options = HighlightOptions::new("cpp", "github-dark");
    options.tokenize_time_limit = None;
    assert_linear("enum", 500, |n| {
        h.code_to_html(&"enum ".repeat(n), &options).unwrap();
    });
}

#[test]
fn markdown_line_with_many_delimiters_is_linear() {
    // Recursive patterns read the line up to its end from each `**`.
    let h = highlighter();
    let mut options = HighlightOptions::new("markdown", "github-dark");
    options.tokenize_time_limit = None;
    for part in ["glob/**/x.rs ", "f(**kwargs), "] {
        assert_linear(part, 300, |n| {
            h.code_to_html(&part.repeat(n), &options).unwrap();
        });
    }
}

#[test]
fn deep_nesting_over_many_lines_is_linear() {
    let h = highlighter();
    let options = HighlightOptions::new("json", "github-dark");
    assert_linear("nested lines", 4_000, |n| {
        h.code_to_html(&"[\n".repeat(n), &options).unwrap();
    });
}

#[test]
fn deep_nesting_with_injections_is_linear() {
    // The selector of an injection depends on every scope of the stack.
    let mut h = highlighter();
    h.load_language_json(
        r##"{"name":"nested","scopeName":"source.nested","patterns":[{"include":"#a"}],
            "repository":{"a":{"name":"meta.a","begin":"\\[","end":"\\]","patterns":[{"include":"#a"}]}},
            "injections":{
                "source.nested - (comment | string)":{"match":"x"},
                "source.nested meta.none":{"match":"y"},
                "source meta.a meta.b":{"match":"z"}
            }}"##,
    )
    .unwrap();
    let options = HighlightOptions::new("nested", "github-dark");
    assert_linear("nested lines", 4_000, |n| {
        h.code_to_html(&"[\n".repeat(n), &options).unwrap();
    });
}

#[test]
fn meta_word_highlight_is_linear() {
    let h = highlighter();
    let mut options = HighlightOptions::new("text", "github-dark");
    options.meta = Some("/a/".into());
    options.transformers = vec![Transformer::MetaWordHighlight];
    assert_linear("meta words on one line", 2_000, |n| {
        h.code_to_html(&"a".repeat(n), &options).unwrap();
    });
    assert_linear("meta words on many lines", 2_000, |n| {
        h.code_to_html(&"a\n".repeat(n), &options).unwrap();
    });
    options.meta = Some("/a/ /a/".into());
    assert_linear("a meta word given twice", 2_000, |n| {
        h.code_to_html(&"a".repeat(n), &options).unwrap();
    });
}

#[test]
fn notation_word_highlight_is_linear() {
    let h = highlighter();
    let mut options = HighlightOptions::new("javascript", "github-dark");
    options.transformers = vec![Transformer::NotationWordHighlight];
    assert_linear("notation words on one line", 1_000, |n| {
        let code = format!("// [!code word:a]\n{}", "a+".repeat(n));
        h.code_to_html(&code, &options).unwrap();
    });
}

#[test]
fn notations_on_every_line_are_linear() {
    let h = highlighter();
    let mut options = HighlightOptions::new("javascript", "github-dark");
    options.transformers = vec![
        Transformer::NotationHighlight,
        Transformer::NotationWordHighlight,
    ];
    for line in [
        "a // [!code hl:99999]\n",
        "a // [!code word:a]\n",
        "// [!code hl]\n",
    ] {
        assert_linear(line, 500, |n| {
            h.code_to_html(&line.repeat(n), &options).unwrap();
        });
    }
}

#[test]
fn notation_after_many_spaces_is_linear() {
    let h = highlighter();
    let mut options = HighlightOptions::new("javascript", "github-dark");
    options.transformers = vec![Transformer::NotationDiff];
    assert_linear("spaces in a comment", 4_000, |n| {
        let code = format!("// {}x [!code ++]", " ".repeat(n));
        h.code_to_html(&code, &options).unwrap();
    });
}

#[test]
fn notation_word_outside_the_basic_plane_terminates() {
    let h = highlighter();
    let mut options = HighlightOptions::new("javascript", "github-dark");
    options.transformers = vec![Transformer::NotationWordHighlight];
    let html = h
        .code_to_html("// [!code word:🦀]\nconst c = '🦀🦀'", &options)
        .unwrap();
    assert_eq!(html.matches("highlighted-word").count(), 2);
}

#[test]
fn remove_comments_from_deep_nesting_is_linear() {
    // Copying the scopes of each token took 586 MB for 4,000 lines.
    let h = highlighter();
    let mut options = HighlightOptions::new("json", "github-dark");
    options.transformers = vec![Transformer::RemoveComments];
    assert_linear("nested lines without comments", 1_000, |n| {
        h.code_to_html(&"[\n".repeat(n), &options).unwrap();
    });
}

#[test]
fn indent_guides_on_empty_lines_are_bounded() {
    let mut options = HighlightOptions::new("json", "github-dark");
    options.transformers = vec![Transformer::RenderIndentGuides];
    let h = highlighter();
    let guides = |level: usize| {
        let indented = "\t".repeat(level) + "1";
        let html = h
            .code_to_html(&format!("{indented}\n\n{indented}"), &options)
            .unwrap();
        html.matches("--indent-offset").count()
    };
    assert_eq!(guides(100), 100);
    assert_eq!(guides(1_000), 100);
}
