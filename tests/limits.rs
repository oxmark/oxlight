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
    for lang in ["json", "javascript"] {
        h.load_language_json(&fixture(&format!("langs/{lang}.json")))
            .unwrap();
    }
    h.load_theme_json(&fixture("themes/github-dark.json"))
        .unwrap();
    h
}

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
fn deep_nesting_over_many_lines_is_linear() {
    let h = highlighter();
    let options = HighlightOptions::new("json", "github-dark");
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
fn notation_word_outside_the_basic_plane_terminates() {
    let h = highlighter();
    let mut options = HighlightOptions::new("javascript", "github-dark");
    options.transformers = vec![Transformer::NotationWordHighlight];
    let html = h
        .code_to_html("// [!code word:🦀]\nconst c = '🦀🦀'", &options)
        .unwrap();
    assert_eq!(html.matches("highlighted-word").count(), 2);
}
