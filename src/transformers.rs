//! The line transformers of `@shikijs/transformers` 4.6: the comment
//! notations (`[!code ++]`, `[!code highlight]`...) and the meta line
//! highlight (`{1,3-5}`).
//!
//! Shiki applies transformers to the HTML tree, so this module renders from a
//! small tree of its own: lines with their classes and spans, separated by
//! newline nodes, which the notations can split, edit and remove.

use std::borrow::Cow;
use std::sync::OnceLock;

use crate::onig::{Regex, OPTION_IGNORECASE, OPTION_NONE};

use crate::html::{escape_attribute, pre_attributes, write_token};
use crate::options::{HighlightOptions, Transformer};
use crate::tokens::{BorrowedTokens, HighlightedCode, HighlightedLine, Token};

struct Span<'t> {
    id: usize,
    token: &'t Token<'t>,
    text: Cow<'t, str>,
}

struct Line<'t> {
    classes: Vec<String>,
    spans: Vec<Span<'t>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Child {
    Line(usize),
    Newline,
}

/// A comment found by `parseComments`.
struct Comment {
    /// Comment prefix, body and suffix (`info`).
    info: [String; 2],
    suffix: Option<String>,
    line: usize,
    token: usize,
    is_line_comment_only: bool,
    is_jsx_style: bool,
    additional: Vec<usize>,
}

struct Tree<'t> {
    pre_classes: Vec<String>,
    lines: Vec<Line<'t>>,
    children: Vec<Child>,
    next_id: usize,
}

/// `addClassToHast`: appends the classes that are not there yet.
fn add_class(classes: &mut Vec<String>, names: &str) {
    for name in names.split(is_js_space) {
        if !name.is_empty() && !classes.iter().any(|c| c == name) {
            classes.push(name.to_owned());
        }
    }
}

/// JavaScript's `\s` (and so what `trim` removes).
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

fn regex(pattern: &str, ignore_case: bool) -> Regex {
    let options = if ignore_case {
        OPTION_IGNORECASE
    } else {
        OPTION_NONE
    };
    Regex::new(pattern, options).expect("valid transformer regex")
}

macro_rules! static_regex {
    ($name:ident, $pattern:expr, $ignore_case:expr) => {
        fn $name() -> &'static Regex {
            static RE: OnceLock<Regex> = OnceLock::new();
            RE.get_or_init(|| regex($pattern, $ignore_case))
        }
    };
}

static_regex!(re_notation, r"#?\s*\[!code\b(?:\\.|[^\]])*\]", true);
static_regex!(re_v3_end_prefix, r"(?://|#|;{1,2}|%{1,2}|--)(\s*)\z", false);
static_regex!(
    re_line_comment_prefix,
    r"\A(?://|[\x22'#]|;{1,2}|%{1,2}|--)\z",
    false
);
static_regex!(re_html_comment, r"\A(<!--)(.+)(-->)\z", false);
static_regex!(re_block_comment, r"\A(/\*)(.+)(\*/)\z", false);
static_regex!(
    re_line_comment,
    r"\A(//|[\x22'#]|;{1,2}|%{1,2}|--)(.*)\z",
    false
);
static_regex!(re_star_comment, r"\A(\*)(.+)\z", false);
static_regex!(re_diff, r"#?\s*\[!code (\+\+|--)(:\d+)?\]", true);
static_regex!(re_highlight, r"#?\s*\[!code (highlight|hl)(:\d+)?\]", true);
static_regex!(re_focus, r"#?\s*\[!code (focus)(:\d+)?\]", true);
static_regex!(
    re_error_level,
    r"#?\s*\[!code (error|warning|info)(:\d+)?\]",
    true
);

/// `matchToken`: the prefix (with the leading spaces), body and suffix of a
/// comment token.
fn match_token(text: &str, is_last: bool) -> Option<([String; 2], Option<String>)> {
    let trimmed_start = text.trim_start_matches(is_js_space);
    let space_front = text.len() - trimmed_start.len();
    let trimmed = trimmed_start.trim_end_matches(is_js_space);
    // `" ".repeat(n)` counts UTF-16 units; JavaScript spaces are all in the BMP.
    let front = " ".repeat(text[..space_front].chars().count());
    let end = " ".repeat(trimmed_start[trimmed.len()..].chars().count());
    let matchers: [(&Regex, bool); 4] = [
        (re_html_comment(), false),
        (re_block_comment(), false),
        (re_line_comment(), true),
        (re_star_comment(), true),
    ];
    for (matcher, end_of_line) in matchers {
        if end_of_line && !is_last {
            continue;
        }
        let Some(caps) = matcher.captures(trimmed) else {
            continue;
        };
        let group = |i| caps.at(i).unwrap_or("");
        let suffix = caps
            .at(3)
            .filter(|s| !s.is_empty())
            .map(|s| format!("{s}{end}"));
        return Some((
            [format!("{front}{}", group(1)), group(2).to_owned()],
            suffix,
        ));
    }
    None
}

/// `text.split(/(\s+\/\/)/)` regrouped as `parseComments` does: each `//`
/// (with the spaces before it) starts a new piece.
fn split_comment(text: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < text.len() {
        let c = text[i..].chars().next().unwrap();
        if is_js_space(c) {
            let run_end = text[i..]
                .char_indices()
                .find(|&(_, c)| !is_js_space(c))
                .map_or(text.len(), |(j, _)| i + j);
            if bytes[run_end..].starts_with(b"//") {
                pieces.push(&text[start..i]);
                start = i;
                i = run_end + 2;
                continue;
            }
            i = run_end;
        } else {
            i += c.len_utf8();
        }
    }
    pieces.push(&text[start..]);
    pieces
}

impl<'t> Tree<'t> {
    fn new(result: &'t BorrowedTokens<'t>) -> Self {
        let mut next_id = 0;
        let mut lines = Vec::with_capacity(result.tokens.len());
        let mut children = Vec::with_capacity(result.tokens.len() * 2);
        for (i, tokens) in result.tokens.iter().enumerate() {
            if i > 0 {
                children.push(Child::Newline);
            }
            children.push(Child::Line(i));
            lines.push(Line {
                classes: vec!["line".to_owned()],
                spans: tokens
                    .iter()
                    .map(|token| {
                        next_id += 1;
                        Span {
                            id: next_id,
                            token,
                            text: Cow::Borrowed(token.content),
                        }
                    })
                    .collect(),
            });
        }
        let mut pre_classes = vec!["shiki".to_owned()];
        // The class starts as one string; splitting only happens on change.
        pre_classes.push(result.theme_name.clone());
        Self {
            pre_classes,
            lines,
            children,
            next_id,
        }
    }

    fn line_ids(&self) -> Vec<usize> {
        self.children
            .iter()
            .filter_map(|c| match c {
                Child::Line(i) => Some(*i),
                Child::Newline => None,
            })
            .collect()
    }

    fn span_index(&self, line: usize, id: usize) -> Option<usize> {
        self.lines[line].spans.iter().position(|s| s.id == id)
    }

    fn add_pre_class(&mut self, names: &str) {
        if self.pre_classes.len() == 2 {
            // `"shiki <theme names>"` becomes a list on the first change.
            let theme = self.pre_classes.pop().unwrap();
            for name in theme.split(is_js_space) {
                if !name.is_empty() {
                    self.pre_classes.push(name.to_owned());
                }
            }
        }
        add_class(&mut self.pre_classes, names);
    }

    /// `parseComments` with the `v3` algorithm.
    fn parse_comments(&mut self, jsx: bool) -> Vec<Comment> {
        let mut out = Vec::new();
        for line_id in self.line_ids() {
            let line = &mut self.lines[line_id];
            let count = line.spans.len();
            let mut split = Vec::with_capacity(count);
            for (idx, span) in line.spans.drain(..).enumerate() {
                let is_last = idx + 1 == count;
                if match_token(&span.text, is_last).is_none() {
                    split.push(span);
                    continue;
                }
                let raw = split_comment(&span.text);
                let pieces: Vec<String> = raw
                    .iter()
                    .filter(|p| !p.is_empty())
                    .map(|p| (*p).to_owned())
                    .collect();
                if pieces.len() <= 1 {
                    split.push(span);
                    continue;
                }
                for piece in pieces {
                    self.next_id += 1;
                    split.push(Span {
                        id: self.next_id,
                        token: span.token,
                        text: Cow::Owned(piece),
                    });
                }
            }
            line.spans = split;

            let spans = &line.spans;
            let len = spans.len();
            let start = if jsx {
                len as isize - 2
            } else {
                len as isize - 1
            };
            for i in start.max(0) as usize..len {
                let head = &spans[i].text;
                let is_last = i + 1 == len;
                let found = match_token(head, is_last);
                if found.is_none() && i > 0 && js_trim(head).starts_with("[!code") {
                    let prev = &spans[i - 1].text;
                    if prev.contains("//") || re_line_comment_prefix().is_match(js_trim(prev)) {
                        if let Some((info, suffix)) = match_token(&format!("{prev}{head}"), is_last)
                        {
                            out.push(Comment {
                                info,
                                suffix,
                                line: line_id,
                                token: spans[i - 1].id,
                                is_line_comment_only: len == 2,
                                is_jsx_style: false,
                                additional: vec![spans[i].id],
                            });
                            continue;
                        }
                    }
                }
                let Some((info, suffix)) = found else {
                    continue;
                };
                if jsx && !is_last && i != 0 {
                    let is_value = |s: &Span, v: &str| js_trim(&s.text) == v;
                    out.push(Comment {
                        info,
                        suffix,
                        line: line_id,
                        token: spans[i].id,
                        is_line_comment_only: len == 3,
                        is_jsx_style: is_value(&spans[i - 1], "{") && is_value(&spans[i + 1], "}"),
                        additional: Vec::new(),
                    });
                } else {
                    out.push(Comment {
                        info,
                        suffix,
                        line: line_id,
                        token: spans[i].id,
                        is_line_comment_only: len == 1,
                        is_jsx_style: false,
                        additional: Vec::new(),
                    });
                }
            }
        }
        out
    }

    /// `transformerNotationMap` through `createCommentNotationTransformer`.
    fn notation(
        &mut self,
        comments: &mut [Comment],
        regex: &Regex,
        class_map: &[(&str, &str)],
        class_active_pre: &str,
    ) {
        let lines = self.line_ids();
        let mut to_remove = Vec::new();
        for comment in comments.iter_mut() {
            if comment.info[1].is_empty() {
                continue;
            }
            let Some(mut line_idx) = lines.iter().position(|&l| l == comment.line) else {
                // Shiki would index line -1 here; it cannot happen, since a
                // removed line's comment is emptied first.
                continue;
            };
            let rest = re_notation().remove_all(&comment.info[1]);
            let standalone = js_trim(&regex.remove_all(&rest)).is_empty();
            if comment.is_line_comment_only && standalone {
                line_idx += 1;
            }
            let mut replaced = false;
            let mut body = String::with_capacity(comment.info[1].len());
            let mut last = 0;
            for caps in regex.captures_iter(&comment.info[1]) {
                let (start, end) = caps.pos(0).unwrap();
                body.push_str(&comment.info[1][last..start]);
                last = end;
                replaced = true;
                let name = caps.at(1).unwrap_or("");
                let count = caps
                    .at(2)
                    .map_or(1, |r| r[1..].parse::<usize>().unwrap_or(usize::MAX));
                let class = class_map.iter().find(|(k, _)| *k == name).map(|(_, c)| *c);
                if let Some(class) = class {
                    let end_line = line_idx.saturating_add(count).min(lines.len());
                    for &line in lines.get(line_idx..end_line).unwrap_or(&[]) {
                        add_class(&mut self.lines[line].classes, class);
                    }
                }
                self.add_pre_class(class_active_pre);
            }
            if !replaced {
                continue;
            }
            body.push_str(&comment.info[1][last..]);
            // `v3ClearEndCommentPrefix`.
            if let Some((start, _)) = re_v3_end_prefix().find(&body) {
                body.truncate(start);
                let trimmed = body.trim_end_matches(is_js_space).len();
                body.truncate(trimmed);
            }
            let is_empty = js_trim(&body).is_empty();
            comment.info[1] = if is_empty { String::new() } else { body };
            let line = comment.line;
            if is_empty && comment.is_line_comment_only {
                to_remove.push(line);
            } else if is_empty && comment.is_jsx_style {
                if let Some(i) = self.span_index(line, comment.token) {
                    let from = i.saturating_sub(1);
                    let to = (from + 3).min(self.lines[line].spans.len());
                    self.lines[line].spans.drain(from..to);
                }
            } else if is_empty {
                for &id in comment.additional.iter().rev() {
                    if let Some(i) = self.span_index(line, id) {
                        self.lines[line].spans.remove(i);
                    }
                }
                if let Some(i) = self.span_index(line, comment.token) {
                    self.lines[line].spans.remove(i);
                }
            } else {
                let text = format!(
                    "{}{}{}",
                    comment.info[0],
                    comment.info[1],
                    comment.suffix.as_deref().unwrap_or("")
                );
                if let Some(i) = self.span_index(line, comment.token) {
                    self.lines[line].spans[i].text = Cow::Owned(text);
                }
                for &id in &comment.additional {
                    if let Some(i) = self.span_index(line, id) {
                        self.lines[line].spans[i].text = Cow::Borrowed("");
                    }
                }
            }
        }
        for line in to_remove {
            if let Some(index) = self.children.iter().position(|&c| c == Child::Line(line)) {
                let len = if self.children.get(index + 1) == Some(&Child::Newline) {
                    2
                } else {
                    1
                };
                self.children.drain(index..index + len);
            }
        }
    }
}

/// `parseMetaHighlightString`, as inclusive ranges of 1-based lines.
fn parse_meta_highlight(meta: &str) -> Vec<(f64, f64)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex(r"\{([\d,-]+)\}", false));
    let Some(caps) = re.captures(meta) else {
        return Vec::new();
    };
    let parse = |s: &str| {
        if s.is_empty() {
            f64::NAN
        } else {
            s.parse::<f64>().unwrap_or(f64::NAN)
        }
    };
    caps.at(1)
        .unwrap_or("")
        .split(',')
        .map(|part| {
            let range: Vec<f64> = part.split('-').map(parse).collect();
            if range.len() == 1 {
                (range[0], range[0])
            } else {
                // GUESS: a reversed range makes Shiki throw ("Invalid array
                // length"); here it is empty.
                (range[0], range[1])
            }
        })
        .collect()
}

/// Builds the line tree of `result` and applies the transformers to it.
fn transform<'t>(result: &'t BorrowedTokens<'t>, options: &HighlightOptions) -> Tree<'t> {
    let mut tree = Tree::new(result);

    // Line hooks run while the tree is built, before any code hook.
    for transformer in &options.transformers {
        if *transformer == Transformer::MetaHighlight {
            let Some(meta) = options.meta.as_deref().filter(|m| !m.is_empty()) else {
                continue;
            };
            let ranges = parse_meta_highlight(meta);
            for (i, line) in tree.lines.iter_mut().enumerate() {
                let n = (i + 1) as f64;
                if ranges.iter().any(|&(a, b)| a <= n && n <= b) {
                    add_class(&mut line.classes, "highlighted");
                }
            }
        }
    }

    let mut comments: Option<Vec<Comment>> = None;
    for transformer in &options.transformers {
        let (regex, class_map, pre): (&Regex, &[(&str, &str)], &str) = match transformer {
            Transformer::NotationDiff => (
                re_diff(),
                &[("++", "diff add"), ("--", "diff remove")],
                "has-diff",
            ),
            Transformer::NotationHighlight => (
                re_highlight(),
                &[("highlight", "highlighted"), ("hl", "highlighted")],
                "has-highlighted",
            ),
            Transformer::NotationFocus => (re_focus(), &[("focus", "focused")], "has-focused"),
            Transformer::NotationErrorLevel => (
                re_error_level(),
                &[
                    ("error", "highlighted error"),
                    ("warning", "highlighted warning"),
                    ("info", "highlighted info"),
                ],
                "has-highlighted",
            ),
            Transformer::MetaHighlight => continue,
        };
        if comments.is_none() {
            let jsx = matches!(options.lang.as_str(), "jsx" | "tsx");
            comments = Some(tree.parse_comments(jsx));
        }
        tree.notation(comments.as_mut().unwrap(), regex, class_map, pre);
    }
    tree
}

/// Renders `result` like `tokens_to_html`, then applies the transformers.
pub(crate) fn tokens_to_html(result: &BorrowedTokens<'_>, options: &HighlightOptions) -> String {
    let tree = transform(result, options);
    let mut out = String::new();
    out.push_str("<pre class=\"");
    escape_attribute(&mut out, &tree.pre_classes.join(" "));
    out.push('"');
    pre_attributes(&mut out, result, options);
    out.push_str("><code>");
    for child in &tree.children {
        match child {
            Child::Newline => out.push('\n'),
            Child::Line(i) => {
                let line = &tree.lines[*i];
                out.push_str("<span class=\"");
                escape_attribute(&mut out, &line.classes.join(" "));
                out.push_str("\">");
                for span in &line.spans {
                    write_token(&mut out, span.token, &span.text);
                }
                out.push_str("</span>");
            }
        }
    }
    out.push_str("</code></pre>");
    out
}

/// The lines of `result` after the transformers, with owned tokens.
pub(crate) fn tokens_to_lines(
    result: BorrowedTokens<'_>,
    options: &HighlightOptions,
) -> HighlightedCode {
    if options.transformers.is_empty() {
        let class = format!("shiki {}", result.theme_name);
        let lines = result
            .tokens
            .into_iter()
            .map(|line| HighlightedLine {
                class: "line".to_owned(),
                tokens: line.into_iter().map(Token::into_themed).collect(),
            })
            .collect();
        return HighlightedCode {
            class,
            lines,
            trailing_newline: false,
            fg: result.fg,
            bg: result.bg,
            theme_name: result.theme_name,
            root_style: result.root_style,
        };
    }
    let tree = transform(&result, options);
    let lines = tree
        .children
        .iter()
        .filter_map(|child| match child {
            Child::Line(i) => Some(&tree.lines[*i]),
            Child::Newline => None,
        })
        .map(|line| HighlightedLine {
            class: line.classes.join(" "),
            tokens: line
                .spans
                .iter()
                .map(|span| span.token.to_themed(span.text.as_ref().to_owned()))
                .collect(),
        })
        .collect();
    let class = tree.pre_classes.join(" ");
    let trailing_newline = tree.children.len() > 1 && tree.children.last() == Some(&Child::Newline);
    drop(tree);
    HighlightedCode {
        class,
        lines,
        trailing_newline,
        fg: result.fg,
        bg: result.bg,
        theme_name: result.theme_name,
        root_style: result.root_style,
    }
}
