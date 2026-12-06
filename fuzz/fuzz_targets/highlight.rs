//! Highlights arbitrary code with the checked-in Shiki grammars: no panic,
//! and no input slower than libFuzzer's `-timeout`. The first byte picks the
//! language, the rest is the code.
#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use oxlight::{HighlightOptions, Highlighter};

macro_rules! fixture {
    ($dir:literal, $name:literal) => {
        include_str!(concat!("../../tests/fixtures/", $dir, "/", $name, ".json"))
    };
}

const LANGS: [&str; 13] = [
    "css", "html", "java", "javascript", "json", "markdown", "php", "python", "rust",
    "shellscript", "sql", "typescript", "xml",
];

fn highlighter() -> &'static Highlighter {
    static H: OnceLock<Highlighter> = OnceLock::new();
    H.get_or_init(|| {
        let mut h = Highlighter::new();
        for json in [
            fixture!("langs", "css"),
            fixture!("langs", "html"),
            fixture!("langs", "java"),
            fixture!("langs", "javascript"),
            fixture!("langs", "json"),
            fixture!("langs", "markdown"),
            fixture!("langs", "php"),
            fixture!("langs", "python"),
            fixture!("langs", "rust"),
            fixture!("langs", "shellscript"),
            fixture!("langs", "sql"),
            fixture!("langs", "typescript"),
            fixture!("langs", "xml"),
        ] {
            h.load_language_json(json).unwrap();
        }
        h.load_theme_json(fixture!("themes", "github-light")).unwrap();
        h.load_theme_json(fixture!("themes", "github-dark")).unwrap();
        h
    })
}

fuzz_target!(|data: &[u8]| {
    let Some((&pick, code)) = data.split_first() else {
        return;
    };
    let Ok(code) = std::str::from_utf8(code) else {
        return;
    };
    let lang = LANGS[pick as usize % LANGS.len()];
    let options = if pick & 0x80 == 0 {
        HighlightOptions::new(lang, "github-dark")
    } else {
        HighlightOptions::with_themes(lang, [("light", "github-light"), ("dark", "github-dark")])
    };
    let _ = highlighter().code_to_html(code, &options);
});
