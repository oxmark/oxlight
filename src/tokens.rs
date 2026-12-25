//! Themed tokens, ported from Shiki's `codeToTokens` and its helpers.

use std::rc::Rc;

use crate::error::{Error, Result};
use crate::grammar::{AttributedScopeStack, LineScratch, StateStack};
use crate::highlighter::{is_plain_lang, Highlighter};
use crate::options::{
    ColorsRendering, DefaultColor, HighlightOptions, MergeWhitespaces, ThemeSelection,
};
use crate::theme::{font_style, TextMateTheme, Theme};

/// A token with its resolved style.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemedToken {
    /// Text of the token.
    pub content: String,
    /// Byte offset of the token in the input.
    ///
    /// Shiki uses UTF-16 offsets; oxlight uses UTF-8 byte offsets.
    pub offset: usize,
    /// Foreground color, when the token has one.
    pub color: Option<String>,
    /// Background color, when the token has one.
    pub bg_color: Option<String>,
    /// Font style bit flags, see [`crate::font_style`].
    pub font_style: u8,
    /// Precomputed CSS declarations, used for multiple themes.
    pub html_style: Option<Vec<(String, String)>>,
    /// TextMate scopes of the token, when requested. With merged tokens,
    /// these are the scopes of the first grammar token.
    pub scopes: Option<Vec<String>>,
}

impl ThemedToken {
    /// CSS declarations of the token, in Shiki's order.
    pub fn style(&self) -> Vec<(String, String)> {
        if let Some(style) = &self.html_style {
            return style.clone();
        }
        standard_style(
            self.color.as_deref(),
            self.bg_color.as_deref(),
            self.font_style,
        )
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
    }

    /// The `style` attribute value (`color:#fff;font-style:italic`).
    pub fn style_string(&self) -> String {
        let mut out = String::new();
        let style = standard_style(
            self.color.as_deref(),
            self.bg_color.as_deref(),
            self.font_style,
        );
        write_style(
            &mut out,
            self.html_style.as_deref(),
            style,
            String::push_str,
        );
        out
    }
}

fn standard_style<'a>(
    color: Option<&'a str>,
    bg: Option<&'a str>,
    flags: u8,
) -> impl Iterator<Item = (&'static str, &'a str)> {
    let decoration = match (
        flags & font_style::UNDERLINE != 0,
        flags & font_style::STRIKETHROUGH != 0,
    ) {
        (true, true) => Some(("text-decoration", "underline line-through")),
        (true, false) => Some(("text-decoration", "underline")),
        (false, true) => Some(("text-decoration", "line-through")),
        (false, false) => None,
    };
    [
        color.filter(|c| !c.is_empty()).map(|c| ("color", c)),
        bg.filter(|c| !c.is_empty())
            .map(|c| ("background-color", c)),
        (flags & font_style::ITALIC != 0).then_some(("font-style", "italic")),
        (flags & font_style::BOLD != 0).then_some(("font-weight", "bold")),
        decoration,
    ]
    .into_iter()
    .flatten()
}

fn write_style<'a>(
    out: &mut String,
    custom: Option<&'a [(String, String)]>,
    standard: impl Iterator<Item = (&'static str, &'a str)>,
    write: impl Fn(&mut String, &str),
) {
    let mut first = true;
    let mut declaration = |key: &str, value: &str| {
        if !first {
            out.push(';');
        }
        first = false;
        write(out, key);
        out.push(':');
        write(out, value);
    };
    if let Some(custom) = custom {
        for (key, value) in custom {
            declaration(key, value);
        }
    } else {
        for (key, value) in standard {
            declaration(key, value);
        }
    }
}

/// The result of [`Highlighter::code_to_tokens`].
#[derive(Clone, Debug)]
pub struct TokensResult {
    /// Tokens, line by line.
    pub tokens: Vec<Vec<ThemedToken>>,
    /// Default foreground color (or CSS declarations, with multiple themes).
    pub fg: String,
    /// Default background color (or CSS declarations, with multiple themes).
    pub bg: String,
    /// Theme name(s), used as CSS classes.
    pub theme_name: String,
    /// Custom style of the root element, with multiple themes and no default color.
    pub root_style: Option<String>,
}

/// The result of [`Highlighter::code_to_lines`](crate::Highlighter::code_to_lines):
/// the lines of Shiki's `codeToHast` tree, after the
/// [transformers](crate::HighlightOptions::transformers).
#[derive(Clone, Debug)]
pub struct HighlightedCode {
    /// Classes of `<pre>`: `shiki`, the theme name(s), and the classes the
    /// transformers add (`has-diff`, `has-focused`...).
    pub class: String,
    /// The `style` attribute of `<pre>`, or `None` when
    /// [`root_style`](crate::HighlightOptions::root_style) is off or
    /// [`Transformer::StyleToClass`](crate::Transformer::StyleToClass)
    /// turned it into a class.
    pub style: Option<String>,
    /// The lines left by the transformers, in order.
    pub lines: Vec<HighlightedLine>,
    /// Whether a `\n` separates the lines. Only
    /// [`Transformer::RemoveLineBreak`](crate::Transformer::RemoveLineBreak)
    /// removes them.
    pub line_breaks: bool,
    /// Whether a `\n` follows the last line. Shiki keeps the line break
    /// before a last line that a notation removed.
    pub trailing_newline: bool,
    /// Default foreground color (or CSS declarations, with multiple themes).
    pub fg: String,
    /// Default background color (or CSS declarations, with multiple themes).
    pub bg: String,
    /// Theme name(s), used as CSS classes.
    pub theme_name: String,
    /// Custom style of the root element, with multiple themes and no default color.
    pub root_style: Option<String>,
}

/// One line of [`HighlightedCode`]: Shiki's `<span class="line">`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HighlightedLine {
    /// Classes of the line: `line`, and those the transformers add
    /// (`diff add`, `highlighted`, `focused`...).
    pub class: String,
    /// The content of the line: one `<span>` per token (whitespace merged
    /// as in `codeToHast`), and the spans that the transformers add, split
    /// or wrap (`line-number`, `indent`, `highlighted-word`, `space`...).
    pub children: Vec<LineNode>,
}

/// A node inside a [`HighlightedLine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineNode {
    /// A `<span>` element.
    Span(Span),
    /// Text.
    Text(String),
}

/// A `<span>` inside a [`HighlightedLine`]: a token, or an element that a
/// transformer added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    /// Attributes in Shiki's order, with unescaped values: `style` (the
    /// token colors) and `class`.
    pub attributes: Vec<(String, String)>,
    /// The content of the span: text for a token, or the spans that a
    /// decoration wraps.
    pub children: Vec<LineNode>,
}

impl Span {
    /// The value of an attribute.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The text content of the span and its descendants.
    pub fn text(&self) -> String {
        let mut out = String::new();
        LineNode::push_text(&self.children, &mut out);
        out
    }
}

impl LineNode {
    fn push_text(nodes: &[LineNode], out: &mut String) {
        for node in nodes {
            match node {
                LineNode::Span(span) => LineNode::push_text(&span.children, out),
                LineNode::Text(text) => out.push_str(text),
            }
        }
    }
}

/// Borrows token text and colors until the caller actually needs owned tokens.
#[derive(Debug, Default)]
pub(crate) struct Token<'a> {
    pub content: &'a str,
    pub offset: usize,
    color: Option<&'a str>,
    font_style: u8,
    html_style: Option<Vec<(String, String)>>,
    scopes: Option<Rc<AttributedScopeStack>>,
}

impl<'a> Token<'a> {
    /// The owned token.
    pub fn into_themed(self) -> ThemedToken {
        ThemedToken {
            content: self.content.to_owned(),
            offset: self.offset,
            color: self.color.map(str::to_owned),
            bg_color: None,
            font_style: self.font_style,
            html_style: self.html_style,
            scopes: self.scopes.map(|scopes| {
                let names = scopes.scope_names().into_iter();
                names.map(str::to_owned).collect()
            }),
        }
    }

    /// The part `start..end` (byte offsets in `content`) of the token, as
    /// Shiki's `splitToken` makes it.
    pub fn slice(&self, start: usize, end: usize) -> Token<'a> {
        Token {
            content: &self.content[start..end],
            offset: self.offset + start,
            color: self.color,
            font_style: self.font_style,
            html_style: self.html_style.clone(),
            scopes: self.scopes.clone(),
        }
    }

    /// Whether the token has Shiki's `htmlStyle` (multiple themes).
    pub fn has_html_style(&self) -> bool {
        self.html_style.is_some()
    }

    /// The `style` attribute value, unescaped (Shiki's `stringifyTokenStyle`).
    pub fn style_string(&self) -> String {
        let mut out = String::new();
        self.write_style(&mut out, String::push_str);
        out
    }

    fn is_decorated(&self) -> bool {
        self.font_style & (font_style::UNDERLINE | font_style::STRIKETHROUGH) != 0
    }

    pub fn has_style(&self) -> bool {
        self.html_style.as_ref().map_or_else(
            || {
                standard_style(self.color, None, self.font_style)
                    .next()
                    .is_some()
            },
            |style| !style.is_empty(),
        )
    }

    pub fn write_style(&self, out: &mut String, write: impl Fn(&mut String, &str)) {
        write_style(
            out,
            self.html_style.as_deref(),
            standard_style(self.color, None, self.font_style),
            write,
        );
    }
}

pub(crate) struct BorrowedTokens<'a> {
    pub tokens: Vec<Vec<Token<'a>>>,
    pub fg: String,
    pub bg: String,
    pub theme_name: String,
    pub root_style: Option<String>,
}

impl From<BorrowedTokens<'_>> for TokensResult {
    fn from(result: BorrowedTokens<'_>) -> Self {
        Self {
            tokens: result
                .tokens
                .into_iter()
                .map(|line| line.into_iter().map(Token::into_themed).collect())
                .collect(),
            fg: result.fg,
            bg: result.bg,
            theme_name: result.theme_name,
            root_style: result.root_style,
        }
    }
}

/// Port of Shiki's `splitLines` (without line endings): `(line, offset)`.
fn split_lines(code: &str) -> impl Iterator<Item = (&str, usize)> {
    let mut offset = 0;
    code.split('\n').map(move |line| {
        let start = offset;
        let end = start + line.len();
        offset = end + 1;
        let line = if end < code.len() {
            line.strip_suffix('\r').unwrap_or(line)
        } else {
            line
        };
        (line, start)
    })
}

/// Tokens, line by line.
type Lines<'a> = Vec<Vec<Token<'a>>>;

/// Tokenizes for one or more themes. Port of `codeToTokensBase` /
/// `_tokenizeWithTheme`, run once per theme in Shiki. Matching the grammar
/// does not depend on the theme, so oxlight runs it once and styles the
/// tokens of every theme from the scopes; each theme still gets its own
/// token boundaries, as with separate runs.
fn tokenize_with_themes<'a>(
    highlighter: &Highlighter,
    code: &'a str,
    lang: &str,
    themes: &[&'a Theme],
    options: &'a HighlightOptions,
) -> Result<Vec<Lines<'a>>> {
    let lang = highlighter.resolve_alias(lang);
    if is_plain_lang(lang) {
        return Ok(themes.iter().map(|_| plain_tokens(code)).collect());
    }
    let grammar = highlighter.grammar(lang)?;
    let tms: Vec<&TextMateTheme> = themes.iter().map(|theme| &theme.textmate).collect();
    let mut state: Option<Rc<StateStack>> = None;
    let mut scratch = LineScratch::default();
    let mut out: Vec<Lines<'a>> = themes.iter().map(|_| Vec::new()).collect();
    for (line, line_offset) in split_lines(code) {
        if line.is_empty() {
            for lines in &mut out {
                lines.push(Vec::new());
            }
            continue;
        }
        if options.tokenize_max_line_length > 0
            && line.encode_utf16().count() >= options.tokenize_max_line_length
        {
            for lines in &mut out {
                lines.push(vec![Token {
                    content: line,
                    offset: line_offset,
                    color: Some(""),
                    ..Default::default()
                }]);
            }
            continue;
        }
        state = Some(grammar.tokenize_line(
            &tms,
            line,
            state.as_ref(),
            options.tokenize_time_limit,
            options.include_scopes,
            &mut scratch,
        ));
        for ((lines, theme), raw) in out.iter_mut().zip(themes).zip(&mut scratch.tokens) {
            let mut tokens = Vec::with_capacity(raw.len());
            let mut raw = raw.drain(..).peekable();
            while let Some(token) = raw.next() {
                let start = token.start;
                // A token can end beyond the line when the grammar matched the
                // line ending, which is not part of the line here.
                let end = raw.peek().map_or(line.len(), |t| t.start.min(line.len()));
                if start >= end {
                    continue;
                }
                let color =
                    theme.token_color(token.attributes.foreground, &options.color_replacements);
                tokens.push(Token {
                    content: &line[start..end],
                    offset: line_offset + start,
                    color,
                    font_style: token.attributes.font_style,
                    scopes: token.scopes,
                    ..Default::default()
                });
            }
            lines.push(tokens);
        }
    }
    Ok(out)
}

/// The byte ranges of `code` that its grammar scopes as comments: the
/// `explanation` that `transformerRemoveComments` reads. Matching does not
/// depend on the theme, so the first theme is enough.
pub(crate) fn comment_ranges(
    highlighter: &Highlighter,
    code: &str,
    options: &HighlightOptions,
) -> Result<Vec<(usize, usize)>> {
    let name = match &options.theme {
        ThemeSelection::Single(name) => name.as_str(),
        ThemeSelection::Multiple { themes, .. } => match themes.first() {
            Some((_, name)) => name.as_str(),
            None => return Ok(Vec::new()),
        },
    };
    let theme = highlighter
        .theme(name)
        .ok_or_else(|| Error::UnknownTheme(name.to_owned()))?;
    let mut scoped = options.clone();
    scoped.include_scopes = true;
    let lines = tokenize_with_themes(highlighter, code, &options.lang, &[theme], &scoped)?
        .pop()
        .expect("one theme");
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for token in lines.iter().flatten() {
        let comment = token.scopes.as_ref().is_some_and(|s| s.is_comment);
        if !comment {
            continue;
        }
        let (start, end) = (token.offset, token.offset + token.content.len());
        match ranges.last_mut() {
            Some(last) if last.1 == start => last.1 = end,
            _ => ranges.push((start, end)),
        }
    }
    Ok(ranges)
}

fn plain_tokens(code: &str) -> Lines<'_> {
    split_lines(code)
        .map(|(line, offset)| {
            vec![Token {
                content: line,
                offset,
                ..Default::default()
            }]
        })
        .collect()
}

/// Port of Shiki's `codeToTokens`, with whitespace merging from `codeToHast`.
pub(crate) fn code_to_tokens<'a>(
    highlighter: &'a Highlighter,
    code: &'a str,
    options: &'a HighlightOptions,
    merge_whitespaces: MergeWhitespaces,
) -> Result<BorrowedTokens<'a>> {
    let mut result = match &options.theme {
        ThemeSelection::Single(name) => {
            let theme = highlighter
                .theme(name)
                .ok_or_else(|| Error::UnknownTheme(name.clone()))?;
            let tokens = tokenize_with_themes(highlighter, code, &options.lang, &[theme], options)?
                .pop()
                .expect("one theme");
            BorrowedTokens {
                tokens,
                fg: theme
                    .replace_color(&theme.fg, &options.color_replacements)
                    .to_string(),
                bg: theme
                    .replace_color(&theme.bg, &options.color_replacements)
                    .to_string(),
                theme_name: theme.name.clone(),
                root_style: None,
            }
        }
        ThemeSelection::Multiple {
            themes,
            default_color,
            css_variable_prefix,
            colors_rendering,
        } => multi_theme_tokens(
            highlighter,
            code,
            options,
            themes,
            default_color,
            css_variable_prefix,
            *colors_rendering,
        )?,
    };
    result.tokens = match merge_whitespaces {
        MergeWhitespaces::Merge => merge_whitespace_tokens(result.tokens, code),
        MergeWhitespaces::Never => split_whitespace_tokens(result.tokens),
        MergeWhitespaces::Auto | MergeWhitespaces::Keep => result.tokens,
    };
    if options.merge_same_style_tokens {
        result.tokens = merge_adjacent_styled_tokens(result.tokens, code);
    }
    Ok(result)
}

fn multi_theme_tokens<'a>(
    highlighter: &'a Highlighter,
    code: &'a str,
    options: &'a HighlightOptions,
    themes: &[(String, String)],
    default_color: &DefaultColor,
    prefix: &str,
    rendering: ColorsRendering,
) -> Result<BorrowedTokens<'a>> {
    let mut sorted: Vec<&(String, String)> = themes.iter().filter(|(_, t)| !t.is_empty()).collect();
    if sorted.is_empty() {
        return Err(Error::InvalidOptions("`themes` must not be empty".into()));
    }
    if let DefaultColor::Key(key) = default_color {
        if !sorted.iter().any(|(c, _)| c == key) {
            return Err(Error::InvalidOptions(format!(
                "`themes` must contain the default color key `{key}`"
            )));
        }
        // Stable sort that moves the default key first.
        sorted.sort_by_key(|(c, _)| c != key);
    }
    if *default_color == DefaultColor::LightDark && sorted.len() > 1 {
        let has = |k: &str| sorted.iter().any(|(c, _)| c == k);
        if !has("light") || !has("dark") {
            return Err(Error::InvalidOptions(
                "`light-dark()` needs both `light` and `dark` themes".into(),
            ));
        }
    }
    let resolved: Vec<&Theme> = sorted
        .iter()
        .map(|(_, name)| {
            highlighter
                .theme(name)
                .ok_or_else(|| Error::UnknownTheme(name.clone()))
        })
        .collect::<Result<_>>()?;
    let per_theme = tokenize_with_themes(highlighter, code, &options.lang, &resolved, options)?;
    let order: Vec<&str> = sorted.iter().map(|(c, _)| c.as_str()).collect();
    let tokens = sync_themes_tokenization(&per_theme, |variants| {
        flat_token_variants(variants, &order, prefix, default_color, rendering)
    });

    let replacements = &options.color_replacements;
    let map_colors = |fg: bool| -> String {
        let value_of = |i: usize| {
            let t = &resolved[i];
            let v = if fg { &t.fg } else { &t.bg };
            let v = t.replace_color(v, replacements);
            if v.is_empty() {
                "inherit".to_string()
            } else {
                v.to_string()
            }
        };
        let mut parts = Vec::new();
        for (i, color) in order.iter().enumerate() {
            let value = value_of(i);
            let var = format!("{prefix}{color}{}:{value}", if fg { "" } else { "-bg" });
            if i == 0 && *default_color != DefaultColor::None {
                if *default_color == DefaultColor::LightDark && order.len() > 1 {
                    let li = order.iter().position(|c| *c == "light").unwrap_or(0);
                    let di = order.iter().position(|c| *c == "dark").unwrap_or(0);
                    parts.push(format!(
                        "light-dark({}, {});{var}",
                        value_of(li),
                        value_of(di)
                    ));
                } else {
                    parts.push(value);
                }
                continue;
            }
            if rendering == ColorsRendering::CssVars {
                parts.push(var);
            }
        }
        parts.join(";")
    };
    let fg = map_colors(true);
    let bg = map_colors(false);
    let theme_name = format!(
        "shiki-themes {}",
        resolved
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let root_style = (*default_color == DefaultColor::None).then(|| format!("{fg};{bg}"));
    Ok(BorrowedTokens {
        tokens,
        fg,
        bg,
        theme_name,
        root_style,
    })
}

/// Port of `flatTokenVariants`.
fn flat_token_variants<'a>(
    variants: &[&Token<'a>],
    order: &[&str],
    prefix: &str,
    default_color: &DefaultColor,
    rendering: ColorsRendering,
) -> Vec<(String, String)> {
    // Theme variants use the four standard foreground and font declarations.
    let mut keys = [""; 4];
    let mut key_count = 0;
    for variant in variants {
        for (key, _) in standard_style(variant.color, None, variant.font_style) {
            if !keys[..key_count].contains(&key) {
                keys[key_count] = key;
                key_count += 1;
            }
        }
    }
    let get = |variant: &Token<'a>, key: &str| {
        standard_style(variant.color, None, variant.font_style)
            .find(|(k, _)| *k == key)
            .map_or("inherit", |(_, value)| value)
    };
    let var_key = |idx: usize, key: &str| {
        if key == "color" {
            format!("{prefix}{}", order[idx])
        } else {
            format!("{prefix}{}-{key}", order[idx])
        }
    };
    let mut merged: Vec<(String, String)> = Vec::new();
    let mut set = |k: String, v: String| {
        if let Some(entry) = merged.iter_mut().find(|(key, _)| *key == k) {
            entry.1 = v;
        } else {
            merged.push((k, v));
        }
    };
    for (idx, variant) in variants.iter().enumerate() {
        for &key in &keys[..key_count] {
            let value = get(variant, key);
            if idx == 0 && *default_color != DefaultColor::None && key == "color" {
                if *default_color == DefaultColor::LightDark && variants.len() > 1 {
                    let li = order.iter().position(|c| *c == "light").unwrap_or(0);
                    let di = order.iter().position(|c| *c == "dark").unwrap_or(0);
                    set(
                        key.to_owned(),
                        format!(
                            "light-dark({}, {})",
                            get(variants[li], key),
                            get(variants[di], key)
                        ),
                    );
                    if rendering == ColorsRendering::CssVars {
                        set(var_key(idx, key), value.to_owned());
                    }
                } else {
                    set(key.to_owned(), value.to_owned());
                }
            } else if rendering == ColorsRendering::CssVars {
                set(var_key(idx, key), value.to_owned());
            }
        }
    }
    merged
}

/// Port of `syncThemesTokenization`: splits tokens so that every theme has the
/// same token boundaries.
fn sync_themes_tokenization<'a>(
    themes: &[Lines<'a>],
    mut style: impl FnMut(&[&Token<'a>]) -> Vec<(String, String)>,
) -> Lines<'a> {
    let count = themes.len();
    let mut out = Vec::with_capacity(themes[0].len());
    let mut cursors = vec![(0, 0); count];
    let mut variants = Vec::with_capacity(count);
    for i in 0..themes[0].len() {
        let mut line = Vec::with_capacity(themes[0][i].len());
        // Each theme tracks the current token and the bytes already emitted from it.
        cursors.fill((0, 0));
        loop {
            variants.clear();
            let len = themes.iter().zip(&cursors).try_fold(
                usize::MAX,
                |min, (theme, &(index, start))| {
                    let token = theme[i].get(index)?;
                    variants.push(token);
                    Some(min.min(token.content.len() - start))
                },
            );
            let Some(len) = len else { break };
            let first = variants[0];
            let start = cursors[0].1;
            line.push(Token {
                content: &first.content[start..start + len],
                offset: first.offset + start,
                html_style: Some(style(&variants)),
                scopes: first.scopes.clone(),
                ..Default::default()
            });
            for ((index, start), token) in cursors.iter_mut().zip(&variants) {
                *start += len;
                if *start == token.content.len() {
                    *index += 1;
                    *start = 0;
                }
            }
        }
        out.push(line);
    }
    out
}

fn is_js_whitespace_only(s: &str) -> bool {
    !s.is_empty() && s.chars().all(crate::grammar::is_js_whitespace)
}

/// Port of `mergeWhitespaceTokens`.
fn merge_whitespace_tokens<'a>(lines: Lines<'a>, code: &'a str) -> Lines<'a> {
    lines
        .into_iter()
        .map(|line| {
            if line.len() < 2 {
                return line;
            }
            let mut out = Vec::with_capacity(line.len());
            let mut first_offset = None;
            let len = line.len();
            for (idx, mut token) in line.into_iter().enumerate() {
                let could_merge = !token.is_decorated();
                if could_merge && is_js_whitespace_only(token.content) && idx + 1 < len {
                    first_offset.get_or_insert(token.offset);
                } else if let Some(offset) = first_offset.take() {
                    if could_merge {
                        token.content = &code[offset..token.offset + token.content.len()];
                        token.offset = offset;
                    } else {
                        out.push(Token {
                            content: &code[offset..token.offset],
                            offset,
                            ..Default::default()
                        });
                    }
                    out.push(token);
                } else {
                    out.push(token);
                }
            }
            out
        })
        .collect()
}

/// Port of `splitWhitespaceTokens`.
fn split_whitespace_tokens(lines: Lines<'_>) -> Lines<'_> {
    lines
        .into_iter()
        .map(|line| {
            let mut out = Vec::with_capacity(line.len());
            for mut token in line {
                if is_js_whitespace_only(token.content) {
                    out.push(token);
                    continue;
                }
                let content = token.content;
                let offset = token.offset;
                let trimmed_start = content.trim_start_matches(crate::grammar::is_js_whitespace);
                let leading = content.len() - trimmed_start.len();
                let middle = trimmed_start.trim_end_matches(crate::grammar::is_js_whitespace);
                let trailing = trimmed_start.len() - middle.len();
                if leading == 0 && trailing == 0 {
                    out.push(token);
                    continue;
                }
                if leading > 0 {
                    out.push(Token {
                        content: &content[..leading],
                        offset,
                        ..Default::default()
                    });
                }
                token.content = middle;
                token.offset = offset + leading;
                out.push(token);
                if trailing > 0 {
                    out.push(Token {
                        content: &content[content.len() - trailing..],
                        offset: offset + leading + middle.len(),
                        ..Default::default()
                    });
                }
            }
            out
        })
        .collect()
}

/// Port of `mergeAdjacentStyledTokens`.
fn merge_adjacent_styled_tokens<'a>(lines: Lines<'a>, code: &'a str) -> Lines<'a> {
    let (mut prev_css, mut token_css) = (String::new(), String::new());
    lines
        .into_iter()
        .map(|line| {
            if line.len() < 2 {
                return line;
            }
            let mut out: Vec<Token<'_>> = Vec::with_capacity(line.len());
            for token in line {
                if let Some(prev) = out.last_mut() {
                    if !prev.is_decorated() && !token.is_decorated() {
                        let ordinary_comparison = [&*prev, &token].iter().all(|token| {
                            token.html_style.is_none()
                                && !token.color.is_some_and(|c| c.contains(';'))
                        });
                        let same_style = if ordinary_comparison {
                            standard_style(prev.color, None, prev.font_style).eq(standard_style(
                                token.color,
                                None,
                                token.font_style,
                            ))
                        } else if prev.html_style.is_some() && prev.html_style == token.html_style {
                            true
                        } else {
                            // Custom property names and values can include CSS delimiters.
                            prev_css.clear();
                            token_css.clear();
                            prev.write_style(&mut prev_css, String::push_str);
                            token.write_style(&mut token_css, String::push_str);
                            prev_css == token_css
                        };
                        if same_style {
                            prev.content = &code[prev.offset..token.offset + token.content.len()];
                            continue;
                        }
                    }
                }
                out.push(token);
            }
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_tokenized_together_match_separate_runs() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        let mut h = Highlighter::new();
        let read = |p: String| std::fs::read_to_string(p).unwrap();
        h.load_language_json(&read(format!("{dir}/langs/rust.json")))
            .unwrap();
        let names: Vec<String> = ["github-light", "github-dark", "nord"]
            .iter()
            .map(|t| {
                h.load_theme_json(&read(format!("{dir}/themes/{t}.json")))
                    .unwrap()
            })
            .collect();
        let themes: Vec<&Theme> = names.iter().map(|n| h.theme(n).unwrap()).collect();
        let code = include_str!("tokens.rs");
        for include_scopes in [false, true] {
            let mut options = HighlightOptions::new("rust", &names[0]);
            options.include_scopes = include_scopes;
            let together = tokenize_with_themes(&h, code, "rust", &themes, &options).unwrap();
            let separate: Vec<_> = themes
                .iter()
                .map(|&theme| {
                    tokenize_with_themes(&h, code, "rust", &[theme], &options)
                        .unwrap()
                        .pop()
                        .unwrap()
                })
                .collect();
            assert_eq!(together.len(), 3);
            let themed = |themes: Vec<Lines<'_>>| -> Vec<Vec<ThemedToken>> {
                let tokens = |lines: Lines<'_>| {
                    let tokens = lines.into_iter().flatten();
                    tokens.map(Token::into_themed).collect()
                };
                themes.into_iter().map(tokens).collect()
            };
            assert_eq!(themed(together), themed(separate));
        }
    }

    #[test]
    fn splits_lines_like_shiki() {
        assert_eq!(split_lines("").collect::<Vec<_>>(), vec![("", 0)]);
        assert_eq!(
            split_lines("a\r\nb\n").collect::<Vec<_>>(),
            vec![("a", 0), ("b", 3), ("", 5)]
        );
        assert_eq!(
            split_lines("a\rb\r").collect::<Vec<_>>(),
            vec![("a\rb\r", 0)]
        );
    }
}
