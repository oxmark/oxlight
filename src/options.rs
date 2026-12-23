//! Options of the highlighting functions.

use std::collections::HashMap;
use std::time::Duration;

/// Which theme(s) to highlight with.
#[derive(Clone, Debug)]
pub enum ThemeSelection {
    /// One theme, by name.
    Single(String),
    /// Several themes (light/dark...), rendered with CSS variables.
    Multiple {
        /// `(color key, theme name)` pairs, like `("light", "github-light")`.
        themes: Vec<(String, String)>,
        /// Which key gets the plain `color`/`background-color` styles.
        default_color: DefaultColor,
        /// Prefix of the CSS variables (`"--shiki-"` by default).
        css_variable_prefix: String,
        /// Whether other themes are rendered as CSS variables.
        colors_rendering: ColorsRendering,
    },
}

/// The theme whose colors are written as plain CSS properties.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DefaultColor {
    /// The theme with this key (Shiki's default is `"light"`).
    Key(String),
    /// Use CSS `light-dark()` with the `light` and `dark` themes.
    LightDark,
    /// No default: only CSS variables are written.
    None,
}

/// How the themes other than the default one are rendered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorsRendering {
    /// As CSS variables (`--shiki-dark:#fff`), Shiki's default.
    CssVars,
    /// Not rendered.
    None,
}

/// How whitespace-only tokens are merged (Shiki's `mergeWhitespaces`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeWhitespaces {
    /// Merge whitespace tokens into the next token.
    Merge,
    /// Keep tokens as produced by the grammar.
    Keep,
    /// Split leading and trailing whitespace into separate tokens.
    Never,
    /// Keep grammar tokens in [`crate::Highlighter::code_to_tokens`] and merge whitespace
    /// in [`crate::Highlighter::code_to_html`]. This is the constructor default.
    Auto,
}

/// A transformer of `@shikijs/transformers`, applied by
/// [`crate::Highlighter::code_to_html`] and
/// [`crate::Highlighter::code_to_lines`] with its default options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Transformer {
    /// `transformerNotationDiff`: `[!code ++]` and `[!code --]` comments add
    /// `diff add` / `diff remove` to the line and `has-diff` to `<pre>`.
    NotationDiff,
    /// `transformerNotationHighlight`: `[!code highlight]` (or `hl`, with an
    /// optional `:N` line count) adds `highlighted`, and `has-highlighted` to `<pre>`.
    NotationHighlight,
    /// `transformerNotationWordHighlight`: `[!code word:Hello]` (with an
    /// optional `:N` line count) wraps each `Hello` in a span with
    /// `highlighted-word`.
    NotationWordHighlight,
    /// `transformerNotationFocus`: `[!code focus]` adds `focused`, and
    /// `has-focused` to `<pre>`.
    NotationFocus,
    /// `transformerNotationErrorLevel`: `[!code error]`, `[!code warning]` and
    /// `[!code info]` add `highlighted` and the level, and `has-highlighted` to `<pre>`.
    NotationErrorLevel,
    /// `transformerRenderWhitespace`: renders each space and tab as its own
    /// span, with the class `space` or `tab` and no color.
    RenderWhitespace,
    /// `transformerRenderIndentGuides`: renders each indentation level (2
    /// spaces, or `{indent:N}` in [`HighlightOptions::meta`]) as a span
    /// with the class `indent`.
    RenderIndentGuides,
    /// `transformerRenderLineNumber`: starts each line with
    /// `<span class="line-number">N</span>`.
    RenderLineNumber,
    /// `transformerMetaHighlight`: `{1,3-5}` in [`HighlightOptions::meta`]
    /// adds `highlighted` to those lines (1-based).
    MetaHighlight,
    /// `transformerMetaWordHighlight`: `/Hello/` in [`HighlightOptions::meta`]
    /// highlights each `Hello` with `highlighted-word`, as a Shiki
    /// decoration.
    MetaWordHighlight,
    /// `transformerRemoveComments`: removes comment tokens, and the lines
    /// that only had comments.
    RemoveComments,
    /// `transformerRemoveLineBreak`: removes the `\n` between lines, for
    /// `.line { display: block }`.
    RemoveLineBreak,
    /// `transformerRemoveNotationEscape`: turns `[\!code` into `[!code`, to
    /// show a notation without applying it.
    RemoveNotationEscape,
    /// `transformerStyleToClass`: replaces the `style` of tokens and `<pre>`
    /// with `__shiki_` classes, whose CSS
    /// [`crate::Highlighter::style_to_class_css`] returns.
    StyleToClass,
}

impl Transformer {
    /// Every transformer, in the order of the `@shikijs/transformers` docs.
    pub const ALL: [Transformer; 14] = [
        Transformer::NotationDiff,
        Transformer::NotationHighlight,
        Transformer::NotationWordHighlight,
        Transformer::NotationFocus,
        Transformer::NotationErrorLevel,
        Transformer::RenderWhitespace,
        Transformer::RenderIndentGuides,
        Transformer::RenderLineNumber,
        Transformer::MetaHighlight,
        Transformer::MetaWordHighlight,
        Transformer::RemoveComments,
        Transformer::RemoveLineBreak,
        Transformer::RemoveNotationEscape,
        Transformer::StyleToClass,
    ];

    /// The name of the transformer in `@shikijs/transformers`, without the
    /// `@shikijs/transformers:` prefix, like `notation-diff`.
    pub fn name(self) -> &'static str {
        match self {
            Transformer::NotationDiff => "notation-diff",
            Transformer::NotationHighlight => "notation-highlight",
            Transformer::NotationWordHighlight => "notation-highlight-word",
            Transformer::NotationFocus => "notation-focus",
            Transformer::NotationErrorLevel => "notation-error-level",
            Transformer::RenderWhitespace => "render-whitespace",
            Transformer::RenderIndentGuides => "render-indent-guides",
            Transformer::RenderLineNumber => "render-line-number",
            Transformer::MetaHighlight => "meta-highlight",
            Transformer::MetaWordHighlight => "meta-word-highlight",
            Transformer::RemoveComments => "remove-comments",
            Transformer::RemoveLineBreak => "remove-line-break",
            Transformer::RemoveNotationEscape => "remove-notation-escape",
            Transformer::StyleToClass => "style-to-class",
        }
    }
}

impl std::str::FromStr for Transformer {
    type Err = crate::Error;

    /// Parses a [`Transformer::name`], with or without the
    /// `@shikijs/transformers:` prefix.
    fn from_str(name: &str) -> crate::Result<Self> {
        let short = name.strip_prefix("@shikijs/transformers:").unwrap_or(name);
        Transformer::ALL
            .into_iter()
            .find(|t| t.name() == short)
            .ok_or_else(|| crate::Error::InvalidOptions(format!("unknown transformer `{name}`")))
    }
}

/// Options shared by tokenization and HTML rendering.
#[derive(Clone, Debug)]
pub struct HighlightOptions {
    /// Language name or alias. `text`, `plaintext`, `txt` and `plain` disable highlighting.
    pub lang: String,
    /// Theme(s) to use.
    pub theme: ThemeSelection,
    /// Color replacements applied to the output, keyed by lowercase color.
    pub color_replacements: HashMap<String, String>,
    /// Lines at least this long (in UTF-16 code units, like Shiki) are not tokenized. 0 disables the limit.
    pub tokenize_max_line_length: usize,
    /// Best-effort time limit for tokenizing one line. The tokenizer checks it
    /// between regex searches and cannot interrupt a search already in progress.
    /// `None` disables the limit. The default is 500 ms. It is ignored on
    /// wasm32-unknown-unknown, which has no clock.
    ///
    /// Whatever this limit, on lines with many open brackets, operators or
    /// words, the recursive patterns of a grammar (`\g<name>`, mostly in C#
    /// and C++) share a limited number of backtracks. Past it, a type name may
    /// lose its color. Other patterns and lines have no such bound.
    pub tokenize_time_limit: Option<Duration>,
    /// Whitespace merging, see [`MergeWhitespaces`].
    pub merge_whitespaces: MergeWhitespaces,
    /// Merge adjacent tokens with the same style.
    pub merge_same_style_tokens: bool,
    /// The `tabindex` attribute of `<pre>`. `None` removes it.
    pub tabindex: Option<String>,
    /// Whether the `<pre>` gets a `style` attribute with the theme colors.
    pub root_style: bool,
    /// Record TextMate scopes on each token (see [`crate::ThemedToken::scopes`]).
    pub include_scopes: bool,
    /// Transformers applied to the HTML, in order (like Shiki's
    /// `transformers` option). [`crate::Highlighter::code_to_tokens`]
    /// ignores them.
    pub transformers: Vec<Transformer>,
    /// The code block's meta string (Shiki's `meta.__raw`), read by
    /// [`Transformer::MetaHighlight`], [`Transformer::MetaWordHighlight`]
    /// and [`Transformer::RenderIndentGuides`].
    pub meta: Option<String>,
}

impl HighlightOptions {
    /// Options for one language and one theme, with Shiki's defaults.
    pub fn new(lang: impl Into<String>, theme: impl Into<String>) -> Self {
        Self::with_selection(lang, ThemeSelection::Single(theme.into()))
    }

    /// Options for several themes, like `[("light", "github-light"), ("dark", "github-dark")]`.
    ///
    /// The `light` key is the default color, as in Shiki.
    pub fn with_themes<K, T>(
        lang: impl Into<String>,
        themes: impl IntoIterator<Item = (K, T)>,
    ) -> Self
    where
        K: Into<String>,
        T: Into<String>,
    {
        Self::with_selection(
            lang,
            ThemeSelection::Multiple {
                themes: themes
                    .into_iter()
                    .map(|(k, t)| (k.into(), t.into()))
                    .collect(),
                default_color: DefaultColor::Key("light".into()),
                css_variable_prefix: "--shiki-".into(),
                colors_rendering: ColorsRendering::CssVars,
            },
        )
    }

    fn with_selection(lang: impl Into<String>, theme: ThemeSelection) -> Self {
        Self {
            lang: lang.into(),
            theme,
            color_replacements: HashMap::new(),
            tokenize_max_line_length: 0,
            tokenize_time_limit: Some(Duration::from_millis(500)),
            merge_whitespaces: MergeWhitespaces::Auto,
            merge_same_style_tokens: false,
            tabindex: Some("0".into()),
            root_style: true,
            include_scopes: false,
            transformers: Vec::new(),
            meta: None,
        }
    }

    /// Sets the default color key of a multi-theme selection.
    pub fn default_color(mut self, value: DefaultColor) -> Self {
        if let ThemeSelection::Multiple { default_color, .. } = &mut self.theme {
            *default_color = value;
        }
        self
    }
}
