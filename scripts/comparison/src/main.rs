//! Times code-to-HTML highlighting with oxlight and syntect on one file.
//!
//! ```sh
//! cargo run --release -- <file> <shiki language> <syntect extension> [dual]
//! ```
//!
//! oxlight uses the grammars and the `github-dark` theme of
//! `tests/fixtures`; syntect uses its bundled Sublime syntaxes and
//! `base16-ocean.dark`. With `dual`, oxlight renders `github-light` and
//! `github-dark` together and syntect, which has no such mode, is skipped. Each engine runs 3 times to warm up, then 15 times;
//! the best run is reported.
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

fn bench(name: &str, bytes: usize, f: &dyn Fn() -> usize) {
    for _ in 0..3 {
        black_box(f());
    }
    let mut best = f64::MAX;
    for _ in 0..15 {
        let start = Instant::now();
        black_box(f());
        best = best.min(start.elapsed().as_secs_f64());
    }
    println!(
        "| {name} | {:.2} ms | {:.1} MB/s |",
        best * 1e3,
        bytes as f64 / best / 1e6
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let usage = "usage: engine-comparison <file> <shiki language> <syntect extension> [dual]";
    let path = args.next().expect(usage);
    let lang = args.next().expect(usage);
    let extension = args.next().expect(usage);
    let dual = args.next().as_deref() == Some("dual");
    let code = std::fs::read_to_string(path).expect("cannot read the input");

    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let mut highlighter = oxlight::Highlighter::new();
    for entry in std::fs::read_dir(fixtures.join("langs")).unwrap() {
        let json = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        highlighter.load_language_json(&json).unwrap();
    }
    let theme = std::fs::read_to_string(fixtures.join("themes/github-dark.json")).unwrap();
    highlighter.load_theme_json(&theme).unwrap();
    let light = std::fs::read_to_string(fixtures.join("themes/github-light.json")).unwrap();
    highlighter.load_theme_json(&light).unwrap();
    let options = if dual {
        oxlight::HighlightOptions::with_themes(
            lang.as_str(),
            vec![("light", "github-light"), ("dark", "github-dark")],
        )
    } else {
        oxlight::HighlightOptions::new(lang.as_str(), "github-dark")
    };

    let syntaxes = syntect::parsing::SyntaxSet::load_defaults_newlines();
    let themes = syntect::highlighting::ThemeSet::load_defaults();
    let syntax = syntaxes
        .find_syntax_by_extension(&extension)
        .expect("unknown syntect extension");
    let syntect_theme = &themes.themes["base16-ocean.dark"];

    println!("Input: {} KB of {lang}\n", code.len() / 1024);
    println!("| Engine | Time | Throughput |\n| --- | ---: | ---: |");
    bench("oxlight", code.len(), &|| {
        highlighter.code_to_html(&code, &options).unwrap().len()
    });
    if dual {
        return;
    }
    bench("syntect 5.3 (fancy-regex)", code.len(), &|| {
        syntect::html::highlighted_html_for_string(&code, &syntaxes, syntax, syntect_theme)
            .unwrap()
            .len()
    });
}
