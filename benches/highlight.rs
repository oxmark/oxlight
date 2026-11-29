use std::hint::black_box;
use std::time::{Duration, Instant};

use oxlight::{HighlightOptions, Highlighter};

const RUST: &str = include_str!("../tests/fixtures/samples/hello.rust.txt");
const TYPESCRIPT: &str = include_str!("../tests/fixtures/samples/types.typescript.txt");
const JSON: &str = include_str!("../tests/fixtures/samples/config.json.txt");
const RUST_SOURCE: &str = concat!(
    include_str!("../examples/highlight.rs"),
    "\n",
    include_str!("../tests/golden.rs"),
    "\n",
    include_str!("../tests/grammar.rs"),
);
const DARK: &str = include_str!("../tests/fixtures/themes/github-dark.json");
const LIGHT: &str = include_str!("../tests/fixtures/themes/github-light.json");
const LANGUAGES: &[&str] = &[
    include_str!("../tests/fixtures/langs/rust.json"),
    include_str!("../tests/fixtures/langs/typescript.json"),
    include_str!("../tests/fixtures/langs/javascript.json"),
    include_str!("../tests/fixtures/langs/python.json"),
    include_str!("../tests/fixtures/langs/json.json"),
    include_str!("../tests/fixtures/langs/markdown.json"),
    include_str!("../tests/fixtures/langs/html.json"),
    include_str!("../tests/fixtures/langs/css.json"),
];

fn load() -> Highlighter {
    let mut highlighter = Highlighter::new();
    for language in LANGUAGES {
        highlighter.load_language_json(black_box(language)).unwrap();
    }
    highlighter.load_theme_json(black_box(DARK)).unwrap();
    highlighter.load_theme_json(black_box(LIGHT)).unwrap();
    highlighter
}

fn measure(name: &str, bytes: usize, mut run: impl FnMut()) {
    run();
    if cfg!(debug_assertions) || std::env::args().any(|arg| arg == "--test") {
        return;
    }
    let warmup = Instant::now();
    let mut iterations = 0;
    while warmup.elapsed() < Duration::from_millis(40) {
        run();
        iterations += 1;
    }
    let iterations = (iterations * 2).max(1);
    for _ in 0..5 {
        let start = Instant::now();
        for _ in 0..iterations {
            run();
        }
        let ns_per_op = start.elapsed().as_nanos() as f64 / iterations as f64;
        println!("{name}\t{bytes}\t{iterations}\t{ns_per_op:.2}");
    }
}

fn main() {
    let filter = std::env::args().skip(1).find(|arg| !arg.starts_with('-'));
    let selected = |name: &str| filter.as_ref().is_none_or(|filter| name.contains(filter));
    println!("workload\tbytes\titerations\tns/op");

    let rust_options = HighlightOptions::new("rust", "github-dark");
    if selected("load_assets") {
        let bytes = LANGUAGES.iter().map(|s| s.len()).sum::<usize>() + DARK.len() + LIGHT.len();
        measure("load_assets", bytes, || {
            black_box(load());
        });
    }
    if selected("cold_rust_html") {
        let language = oxlight::Language::many_from_json(LANGUAGES[0]).unwrap();
        measure("cold_rust_html", RUST.len(), || {
            let mut highlighter = Highlighter::new();
            for language in &language {
                highlighter.load_language(language.clone());
            }
            highlighter.load_theme_json(DARK).unwrap();
            black_box(
                highlighter
                    .code_to_html(black_box(RUST), black_box(&rust_options))
                    .unwrap(),
            );
        });
    }

    let highlighter = load();
    let large_rust = RUST.repeat(48);
    let large_ts = TYPESCRIPT.repeat(32);
    let large_json = JSON.repeat(96);
    let long_json = format!(
        "[{}null]",
        r#"{"name":"café","values":[1,true,null]},"#.repeat(192)
    );
    let plain = "Résumé & syntax <example>\r\n\n".repeat(256);
    let ts_options = HighlightOptions::new("typescript", "github-dark");
    let mut scopes_options = rust_options.clone();
    scopes_options.include_scopes = true;
    let mut merged_options = rust_options.clone();
    merged_options.merge_same_style_tokens = true;
    let dual =
        HighlightOptions::with_themes("rust", [("light", "github-light"), ("dark", "github-dark")]);
    let json_options = HighlightOptions::new("json", "github-dark");
    let plain_options = HighlightOptions::new("text", "github-dark");

    for (name, code, options, html) in [
        ("rust_tokens_short", RUST, &rust_options, false),
        ("rust_html_short", RUST, &rust_options, true),
        (
            "rust_tokens_large",
            large_rust.as_str(),
            &rust_options,
            false,
        ),
        (
            "rust_scopes_large",
            large_rust.as_str(),
            &scopes_options,
            false,
        ),
        ("rust_html_large", large_rust.as_str(), &rust_options, true),
        ("rust_source_html", RUST_SOURCE, &rust_options, true),
        (
            "rust_source_merged_html",
            RUST_SOURCE,
            &merged_options,
            true,
        ),
        (
            "typescript_html_large",
            large_ts.as_str(),
            &ts_options,
            true,
        ),
        ("json_html_large", large_json.as_str(), &json_options, true),
        (
            "json_html_long_line",
            long_json.as_str(),
            &json_options,
            true,
        ),
        ("rust_dual_html_large", large_rust.as_str(), &dual, true),
        ("plain_html_large", plain.as_str(), &plain_options, true),
    ] {
        if !selected(name) {
            continue;
        }
        measure(name, code.len(), || {
            if html {
                black_box(
                    highlighter
                        .code_to_html(black_box(code), black_box(options))
                        .unwrap(),
                );
            } else {
                black_box(
                    highlighter
                        .code_to_tokens(black_box(code), black_box(options))
                        .unwrap(),
                );
            }
        });
    }

    if selected("rust_html_four_threads") {
        measure("rust_html_four_threads", large_rust.len() * 4, || {
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        black_box(
                            highlighter
                                .code_to_html(black_box(&large_rust), black_box(&rust_options))
                                .unwrap(),
                        );
                    });
                }
            });
        });
    }
}
