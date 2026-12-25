//! The transformers of `@shikijs/transformers` 4.6: the comment notations
//! (`[!code ++]`, `[!code word:x]`...), the meta highlights (`{1,3-5}`,
//! `/word/`), and the transformers that render or remove parts of the code.
//!
//! Shiki applies transformers to the HTML tree, through hooks that run in a
//! fixed order: `tokens`, then `span` and `line` while the tree is built,
//! then `code`, `pre` and `root`. This module builds a small tree of its own
//! and runs the hooks in that order. Class lists are shared between the
//! copies of an element as in Shiki, where a copy shares the class array of
//! its original: adding a class to one copy adds it to all of them.
//!
//! Positions are counted in UTF-16 code units where Shiki compares them with
//! JavaScript string lengths.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::OnceLock;

use crate::error::{Error, Result};
use crate::grammar::is_js_whitespace;
use crate::highlighter::Highlighter;
use crate::html::{escape_attribute, escape_text};
use crate::onig::{Captures, Regex, OPTION_IGNORECASE, OPTION_NONE};
use crate::options::{HighlightOptions, Transformer};
use crate::tokens::{BorrowedTokens, HighlightedCode, HighlightedLine, LineNode, Span, Token};

/// A class list shared by the copies of an element.
type ClassList = Rc<RefCell<Vec<String>>>;

/// The `class` property of a hast element: a string until a class is added.
#[derive(Clone)]
enum Class {
    Str(String),
    List(ClassList),
}

#[derive(Clone)]
enum Attr {
    Class(Class),
    Style(String),
}

struct El<'t> {
    /// Identity, for the comments that point to a token. 0 for none.
    id: usize,
    attrs: Vec<Attr>,
    children: Vec<Node<'t>>,
}

enum Node<'t> {
    El(El<'t>),
    Text(Cow<'t, str>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Child {
    Line(usize),
    Newline,
}

/// A comment found by `parseComments`.
struct Comment {
    /// Comment prefix (with the spaces before it) and body.
    info: [String; 2],
    suffix: Option<String>,
    line: usize,
    token: usize,
    is_line_comment_only: bool,
    is_jsx_style: bool,
    additional: Vec<usize>,
}

struct Tree<'t> {
    pre_class: Class,
    pre_style: Option<String>,
    lines: Vec<El<'t>>,
    children: Vec<Child>,
    next_id: usize,
}

/// What a notation does with its matches.
enum OnMatch<'a> {
    /// `transformerNotationMap`: classes per keyword, and the class of `<pre>`.
    Classes(&'a [(&'a str, &'a str)], &'a str),
    /// `transformerNotationWordHighlight`.
    Word,
}

/// `addClassToHast`.
fn add_class(attrs: &mut Vec<Attr>, names: &str) {
    if names.is_empty() {
        return;
    }
    let index = match attrs.iter().position(|a| matches!(a, Attr::Class(_))) {
        Some(index) => index,
        None => {
            attrs.push(Attr::Class(Class::List(Rc::default())));
            attrs.len() - 1
        }
    };
    let Attr::Class(class) = &mut attrs[index] else {
        unreachable!()
    };
    if let Class::Str(value) = class {
        let list = split_js_whitespace(value)
            .into_iter()
            .map(str::to_owned)
            .collect();
        *class = Class::List(Rc::new(RefCell::new(list)));
    }
    let Class::List(list) = class else {
        unreachable!()
    };
    let mut list = list.borrow_mut();
    for name in split_js_whitespace(names) {
        if !name.is_empty() && !list.iter().any(|c| c == name) {
            list.push(name.to_owned());
        }
    }
}

/// `text.split(/\s+/)`.
fn split_js_whitespace(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_space = false;
    for (i, c) in text.char_indices() {
        if is_js_whitespace(c) {
            if !in_space {
                parts.push(&text[start..i]);
                in_space = true;
            }
        } else if in_space {
            start = i;
            in_space = false;
        }
    }
    parts.push(if in_space { "" } else { &text[start..] });
    parts
}

fn class_value(class: &Class) -> String {
    match class {
        Class::Str(value) => value.clone(),
        Class::List(list) => list.borrow().join(" "),
    }
}

fn remove_style(attrs: &mut Vec<Attr>) {
    attrs.retain(|a| !matches!(a, Attr::Style(_)));
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Turns the sorted UTF-16 `indices` in `s` into byte indices, clamped to its
/// length. An index inside a surrogate pair goes to the start of the character.
fn byte_indices(s: &str, indices: &mut [usize]) {
    let mut chars = s.char_indices().peekable();
    let mut units = 0;
    for index in indices {
        while let Some(&(_, c)) = chars.peek() {
            if units + c.len_utf16() > *index {
                break;
            }
            units += c.len_utf16();
            chars.next();
        }
        *index = chars.peek().map_or(s.len(), |&(i, _)| i);
    }
}

/// `s.slice(start, end)` in UTF-16 units.
fn slice16(s: &str, start: usize, end: usize) -> &str {
    let mut range = [start, end];
    byte_indices(s, &mut range);
    &s[range[0]..range[1]]
}

/// The UTF-16 indices of `needle` in `s`, like successive `s.indexOf(needle,
/// from)` calls: `from` is the previous index plus one when `overlapping`,
/// and the previous index plus the needle's length otherwise. `needle` must
/// not be empty.
fn indices16<'a>(
    s: &'a str,
    needle: &'a str,
    overlapping: bool,
) -> impl Iterator<Item = usize> + 'a {
    // `from` is a byte offset; `seen` bytes of `s` count `units` UTF-16 units.
    let (mut from, mut seen, mut units) = (0, 0, 0);
    std::iter::from_fn(move || {
        let at = from + s.get(from..)?.find(needle)?;
        units += utf16_len(&s[seen..at]);
        seen = at;
        // An index inside a surrogate pair cannot start a match, so one unit
        // further is the next character.
        from = at
            + if overlapping {
                s[at..].chars().next().map_or(1, char::len_utf8)
            } else {
                needle.len()
            };
        Some(units)
    })
}

/// `text.replace(/\\(.)/g, "$1")`.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.clone().next() {
                Some(next) if !matches!(next, '\n' | '\r' | '\u{2028}' | '\u{2029}') => {
                    out.push(next);
                    chars.next();
                }
                _ => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `cyrb53` of `transformerStyleToClass`: the first 6 base-36 digits of a
/// 53-bit hash of the UTF-16 code units.
pub(crate) fn cyrb53(text: &str) -> String {
    let mut h1: u32 = 3_735_928_559;
    let mut h2: u32 = 1_103_547_991;
    for unit in text.encode_utf16() {
        let unit = u32::from(unit);
        h1 = (h1 ^ unit).wrapping_mul(2_654_435_761);
        h2 = (h2 ^ unit).wrapping_mul(1_597_334_677);
    }
    h1 = (h1 ^ (h1 >> 16)).wrapping_mul(2_246_822_507);
    h1 ^= (h2 ^ (h2 >> 13)).wrapping_mul(3_266_489_909);
    h2 = (h2 ^ (h2 >> 16)).wrapping_mul(2_246_822_507);
    h2 ^= (h1 ^ (h1 >> 13)).wrapping_mul(3_266_489_909);
    let mut n = 4_294_967_296 * u64::from(2_097_151 & h2) + u64::from(h1);
    let mut digits = Vec::new();
    loop {
        let d = (n % 36) as u8;
        digits.push(if d < 10 { b'0' + d } else { b'a' + d - 10 });
        n /= 36;
        if n == 0 {
            break;
        }
    }
    digits.reverse();
    digits.truncate(6);
    String::from_utf8(digits).expect("ASCII")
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

// The notations below match from their `[`. Shiki's regexes start with `#?\s*`,
// which reads a run of spaces again from each of them: see `notations`.
static_regex!(re_notation, r"\[!code\b(?:\\.|[^\]])*\]", true);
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
static_regex!(re_diff, r"\[!code (\+\+|--)(:\d+)?\]", true);
static_regex!(re_highlight, r"\[!code (highlight|hl)(:\d+)?\]", true);
static_regex!(re_focus, r"\[!code (focus)(:\d+)?\]", true);
static_regex!(
    re_error_level,
    r"\[!code (error|warning|info)(:\d+)?\]",
    true
);

/// The successive matches of a notation `regex` in `text`: the start, the end
/// and the groups. A match starts with the spaces before its `[`, and with a
/// `#` before them if `hash`.
fn notations<'t>(
    regex: &'t Regex,
    text: &'t str,
    hash: bool,
) -> impl Iterator<Item = (usize, usize, Captures<'t>)> {
    let mut last = 0;
    regex.captures_iter(text).map(move |caps| {
        let (start, end) = caps.pos(0).unwrap();
        let before = text[last..start].trim_end_matches(is_js_whitespace);
        let before = before.strip_suffix('#').filter(|_| hash).unwrap_or(before);
        let start = last + before.len();
        last = end;
        (start, end, caps)
    })
}

/// `text` without the first `count` matches of [`notations`].
fn remove_notations(regex: &Regex, text: &str, hash: bool, count: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (start, end, _) in notations(regex, text, hash).take(count) {
        out.push_str(&text[last..start]);
        last = end;
    }
    out.push_str(&text[last..]);
    out
}

/// The lines that notations of one class, or of one word, already changed:
/// doing it again changes nothing. Comments come from top to bottom, so one
/// range is enough to visit each line once when every line has a notation.
#[derive(Default)]
struct Covered(Range<usize>);

impl Covered {
    /// Adds `lines` and returns the ones to change.
    fn add(&mut self, lines: Range<usize>) -> Range<usize> {
        if (self.0.start..=self.0.end).contains(&lines.start) {
            let new = self.0.end..lines.end.max(self.0.end);
            self.0.end = new.end;
            new
        } else {
            self.0 = lines.clone();
            lines
        }
    }
}

/// `matchToken`: the prefix (with the leading spaces), body and suffix of a
/// comment token.
fn match_token(text: &str, is_last: bool) -> Option<([String; 2], Option<String>)> {
    let trimmed_start = text.trim_start_matches(is_js_whitespace);
    let space_front = text.len() - trimmed_start.len();
    let trimmed = trimmed_start.trim_end_matches(is_js_whitespace);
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
        if is_js_whitespace(c) {
            let run_end = text[i..]
                .char_indices()
                .find(|&(_, c)| !is_js_whitespace(c))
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

static_regex!(re_word, r"\[!code word:((?:\\.|[^:\]])+)(:\d+)?\]", false);
static_regex!(re_meta_words, r"/((?:\\.|[^/])+)/", false);
static_regex!(re_meta_lines, r"\{([\d,-]+)\}", false);
static_regex!(re_indent_meta, r"\{indent:(\d+|false)\}", false);

impl<'t> El<'t> {
    /// The text of the first child, when it is text.
    fn head(&self) -> Option<&str> {
        match self.children.first() {
            Some(Node::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// A copy with other children (`{ ...element, children }`): the class
    /// list stays shared.
    fn inherit(&self, id: usize, children: Vec<Node<'t>>) -> El<'t> {
        El {
            id,
            attrs: self.attrs.clone(),
            children,
        }
    }
}

/// The text content of nodes (`stringify` of the decorations, which
/// `getTextContent` matches for spans).
fn text_content(nodes: &[Node<'_>], out: &mut String) {
    for node in nodes {
        match node {
            Node::El(el) => text_content(&el.children, out),
            Node::Text(text) => out.push_str(text),
        }
    }
}

fn text_len16(nodes: &[Node<'_>]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::El(el) => text_len16(&el.children),
            Node::Text(text) => utf16_len(text),
        })
        .sum()
}

fn is_value(node: &Node<'_>, value: &str) -> bool {
    match node {
        Node::El(el) => el.head().is_some_and(|t| js_trim(t) == value),
        Node::Text(_) => false,
    }
}

/// The most indent guides on an empty line. Shiki has no limit, and 6 KB of
/// tabs and empty lines give 243 MB of HTML.
const MAX_EMPTY_LINE_GUIDES: usize = 100;

impl<'t> Tree<'t> {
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
        self.lines[line]
            .children
            .iter()
            .position(|node| matches!(node, Node::El(el) if el.id == id))
    }

    /// `parseComments` with the `v3` algorithm.
    fn parse_comments(&mut self, jsx: bool) -> Vec<Comment> {
        let mut out = Vec::new();
        for line_id in self.line_ids() {
            let mut next_id = self.next_id;
            let line = &mut self.lines[line_id];
            let count = line.children.len();
            let mut split = Vec::with_capacity(count);
            for (idx, node) in line.children.drain(..).enumerate() {
                let Node::El(el) = &node else {
                    split.push(node);
                    continue;
                };
                let Some(text) = el.head() else {
                    split.push(node);
                    continue;
                };
                if match_token(text, idx + 1 == count).is_none() {
                    split.push(node);
                    continue;
                }
                let pieces: Vec<String> = split_comment(text)
                    .into_iter()
                    .filter(|p| !p.is_empty())
                    .map(str::to_owned)
                    .collect();
                if pieces.len() <= 1 {
                    split.push(node);
                    continue;
                }
                for piece in pieces {
                    next_id += 1;
                    split.push(Node::El(
                        el.inherit(next_id, vec![Node::Text(Cow::Owned(piece))]),
                    ));
                }
            }
            line.children = split;
            self.next_id = next_id;

            let elements = &line.children;
            let len = elements.len();
            let start = if jsx {
                len as isize - 2
            } else {
                len as isize - 1
            };
            for i in start.max(0) as usize..len {
                let Node::El(token) = &elements[i] else {
                    continue;
                };
                let Some(head) = token.head() else {
                    continue;
                };
                let is_last = i + 1 == len;
                let found = match_token(head, is_last);
                if found.is_none() && i > 0 && js_trim(head).starts_with("[!code") {
                    if let Node::El(prev) = &elements[i - 1] {
                        if let Some(prev_head) = prev.head() {
                            if prev_head.contains("//")
                                || re_line_comment_prefix().is_match(js_trim(prev_head))
                            {
                                if let Some((info, suffix)) =
                                    match_token(&format!("{prev_head}{head}"), is_last)
                                {
                                    out.push(Comment {
                                        info,
                                        suffix,
                                        line: line_id,
                                        token: prev.id,
                                        is_line_comment_only: len == 2
                                            && prev.children.len() == 1
                                            && token.children.len() == 1,
                                        is_jsx_style: false,
                                        additional: vec![token.id],
                                    });
                                    continue;
                                }
                            }
                        }
                    }
                }
                let Some((info, suffix)) = found else {
                    continue;
                };
                if jsx && !is_last && i != 0 {
                    out.push(Comment {
                        info,
                        suffix,
                        line: line_id,
                        token: token.id,
                        is_line_comment_only: len == 3 && token.children.len() == 1,
                        is_jsx_style: is_value(&elements[i - 1], "{")
                            && is_value(&elements[i + 1], "}"),
                        additional: Vec::new(),
                    });
                } else {
                    out.push(Comment {
                        info,
                        suffix,
                        line: line_id,
                        token: token.id,
                        is_line_comment_only: len == 1 && token.children.len() == 1,
                        is_jsx_style: false,
                        additional: Vec::new(),
                    });
                }
            }
        }
        out
    }

    /// `createCommentNotationTransformer`.
    fn notation(
        &mut self,
        comments: &mut [Comment],
        regex: &Regex,
        global: bool,
        on_match: &OnMatch<'_>,
    ) {
        let lines = self.line_ids();
        let mut to_remove = HashSet::new();
        let mut covered: HashMap<String, Covered> = HashMap::new();
        for comment in comments.iter_mut() {
            if comment.info[1].is_empty() {
                continue;
            }
            let Some(mut line_idx) = lines.binary_search(&comment.line).ok() else {
                // Shiki would index line -1 here; it cannot happen, since a
                // removed line's comment is emptied first.
                continue;
            };
            // Only the word notation is not global, and it takes no `#`.
            let hash = global;
            let count = if global { usize::MAX } else { 1 };
            let rest = remove_notations(re_notation(), &comment.info[1], true, usize::MAX);
            let rest = remove_notations(regex, &rest, hash, count);
            if comment.is_line_comment_only && js_trim(&rest).is_empty() {
                line_idx += 1;
            }
            let mut replaced = false;
            let mut body = String::with_capacity(comment.info[1].len());
            let mut last = 0;
            let source = std::mem::take(&mut comment.info[1]);
            for (start, end, caps) in notations(regex, &source, hash).take(count) {
                body.push_str(&source[last..start]);
                last = end;
                replaced = true;
                let line_count = |default: usize| {
                    caps.at(2)
                        .map_or(default, |r| r[1..].parse::<usize>().unwrap_or(usize::MAX))
                };
                match on_match {
                    OnMatch::Classes(class_map, class_active_pre) => {
                        let name = caps.at(1).unwrap_or("");
                        let class = class_map.iter().find(|(k, _)| *k == name).map(|(_, c)| *c);
                        if let Some(class) = class {
                            let end_line = line_idx.saturating_add(line_count(1)).min(lines.len());
                            let covered = covered.entry(class.to_owned()).or_default();
                            for &line in &lines[covered.add(line_idx..end_line)] {
                                add_class(&mut self.lines[line].attrs, class);
                            }
                        }
                        add_class_to_pre(&mut self.pre_class, class_active_pre);
                    }
                    OnMatch::Word => {
                        let word = unescape(caps.at(1).unwrap_or(""));
                        let end_line = line_idx
                            .saturating_add(line_count(lines.len()))
                            .min(lines.len());
                        // The comment's own line is not covered: the word is
                        // not highlighted in the comment itself.
                        let own = line_idx..end_line.min(line_idx + 1);
                        let others = covered.entry(word.clone()).or_default();
                        let others = others.add(own.end..end_line);
                        for &line in lines[own].iter().chain(&lines[others]) {
                            let mut next_id = self.next_id;
                            highlight_word_in_line(
                                &mut self.lines[line],
                                comment.token,
                                &word,
                                "highlighted-word",
                                &mut next_id,
                            );
                            self.next_id = next_id;
                        }
                    }
                }
            }
            body.push_str(&source[last..]);
            if !replaced {
                comment.info[1] = source;
                continue;
            }
            // `v3ClearEndCommentPrefix`.
            if let Some((start, _)) = re_v3_end_prefix().find(&body) {
                body.truncate(start);
                let trimmed = body.trim_end_matches(is_js_whitespace).len();
                body.truncate(trimmed);
            }
            let is_empty = js_trim(&body).is_empty();
            comment.info[1] = if is_empty { String::new() } else { body };
            let line = comment.line;
            if is_empty && comment.is_line_comment_only {
                to_remove.insert(line);
            } else if is_empty && comment.is_jsx_style {
                if let Some(i) = self.span_index(line, comment.token) {
                    let from = i.saturating_sub(1);
                    let to = (from + 3).min(self.lines[line].children.len());
                    self.lines[line].children.drain(from..to);
                }
            } else if is_empty {
                for &id in comment.additional.iter().rev() {
                    if let Some(i) = self.span_index(line, id) {
                        self.lines[line].children.remove(i);
                    }
                }
                if let Some(i) = self.span_index(line, comment.token) {
                    self.lines[line].children.remove(i);
                }
            } else {
                let text = format!(
                    "{}{}{}",
                    comment.info[0],
                    comment.info[1],
                    comment.suffix.as_deref().unwrap_or("")
                );
                if let Some(i) = self.span_index(line, comment.token) {
                    set_head(&mut self.lines[line].children[i], text);
                }
                for &id in &comment.additional {
                    if let Some(i) = self.span_index(line, id) {
                        set_head(&mut self.lines[line].children[i], String::new());
                    }
                }
            }
        }
        if !to_remove.is_empty() {
            // Each line goes with the line break after it.
            let mut after_removed = false;
            self.children.retain(|child| {
                let removed = match child {
                    Child::Line(line) => to_remove.contains(line),
                    Child::Newline => after_removed,
                };
                after_removed = removed && *child != Child::Newline;
                !removed
            });
        }
    }

    /// `transformerRenderIndentGuides`.
    fn indent_guides(&mut self, indent: usize) {
        let mut empty_lines: Vec<(usize, usize)> = Vec::new();
        let mut level = 0;
        for line_id in self.line_ids() {
            let line = &mut self.lines[line_id];
            let blanks = match line.children.first() {
                Some(Node::El(first)) => first.head().map(|text| {
                    let end = text.find(|c| c != ' ' && c != '\t').unwrap_or(text.len());
                    text[..end].to_owned()
                }),
                _ => None,
            };
            let Some(blanks) = blanks else {
                empty_lines.push((line_id, level));
                continue;
            };
            let ranges = indent_ranges(&blanks, indent);
            for (empty, empty_level) in empty_lines.drain(..) {
                let count = ranges.len().min(empty_level + 1).min(MAX_EMPTY_LINE_GUIDES);
                let guides = (0..count).map(|i| {
                    Node::El(El {
                        id: 0,
                        attrs: vec![
                            Attr::Class(Class::Str("indent".into())),
                            Attr::Style(format!("--indent-offset: {}ch;", i * indent)),
                        ],
                        children: Vec::new(),
                    })
                });
                self.lines[empty]
                    .children
                    .splice(0..0, guides.collect::<Vec<_>>());
            }
            level = ranges.len();
            if let Some(&(_, last)) = ranges.last() {
                let line = &mut self.lines[line_id];
                let Some(Node::El(first)) = line.children.first_mut() else {
                    unreachable!()
                };
                let Some(Node::Text(text)) = first.children.first_mut() else {
                    unreachable!()
                };
                let guides: Vec<Node<'t>> = ranges
                    .iter()
                    .map(|&(start, end)| {
                        Node::El(El {
                            id: 0,
                            attrs: vec![Attr::Class(Class::Str("indent".into()))],
                            children: vec![Node::Text(Cow::Owned(text[start..end].to_owned()))],
                        })
                    })
                    .collect();
                *text = Cow::Owned(text[last..].to_owned());
                line.children.splice(0..0, guides);
            }
        }
    }
}

fn add_class_to_pre(class: &mut Class, names: &str) {
    let mut attrs = vec![Attr::Class(class.clone())];
    add_class(&mut attrs, names);
    let Some(Attr::Class(new)) = attrs.pop() else {
        unreachable!()
    };
    *class = new;
}

fn set_head(node: &mut Node<'_>, text: String) {
    if let Node::El(el) = node {
        if let Some(Node::Text(head)) = el.children.first_mut() {
            *head = Cow::Owned(text);
        }
    }
}

/// The matches of `/ {N}| {0,N-1}\t| {1,}$/g` in `blanks` (spaces and tabs).
fn indent_ranges(blanks: &str, indent: usize) -> Vec<(usize, usize)> {
    let bytes = blanks.as_bytes();
    let mut ranges = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let spaces = bytes[pos..].iter().take_while(|&&b| b == b' ').count();
        if spaces >= indent {
            ranges.push((pos, pos + indent));
            pos += indent;
        } else if bytes.get(pos + spaces) == Some(&b'\t') {
            ranges.push((pos, pos + spaces + 1));
            pos += spaces + 1;
        } else if spaces > 0 && pos + spaces == bytes.len() {
            ranges.push((pos, pos + spaces));
            pos += spaces;
        } else {
            pos += 1;
        }
    }
    ranges
}

/// `highlightWordInLine`.
fn highlight_word_in_line(
    line: &mut El<'_>,
    ignored: usize,
    word: &str,
    class: &str,
    next_id: &mut usize,
) {
    if word.is_empty() {
        return;
    }
    let mut content = String::new();
    text_content(&line.children, &mut content);
    let len = utf16_len(word);
    let mut resume = (0, 0);
    for i in indices16(&content, word, true) {
        highlight_range(
            &mut line.children,
            ignored,
            i,
            len,
            class,
            next_id,
            &mut resume,
        );
    }
}

/// `highlightRange`. `resume` is an element index and its UTF-16 offset
/// where the search may start: ranges come in increasing order, and the
/// elements before the first one a range reaches stay as they are.
fn highlight_range(
    elements: &mut Vec<Node<'_>>,
    ignored: usize,
    index: usize,
    len: usize,
    class: &str,
    next_id: &mut usize,
    resume: &mut (usize, i64),
) {
    let (index, len) = (index as i64, len as i64);
    let (mut i, mut current) = *resume;
    let mut resumed = false;
    while i < elements.len() {
        if current > index + len {
            // No later element can reach the range.
            break;
        }
        let Node::El(element) = &elements[i] else {
            i += 1;
            continue;
        };
        if element.id == ignored && ignored != 0 {
            i += 1;
            continue;
        }
        let Some(text) = element.head() else {
            i += 1;
            continue;
        };
        let text_len = utf16_len(text) as i64;
        if !resumed && current + text_len > index {
            *resume = (i, current);
            resumed = true;
        }
        if current <= index + len && current + text_len > index {
            let start = (index - current).max(0);
            let length = len - (current - index).max(0);
            if length == 0 {
                // Shiki then skips the element without counting its text,
                // so every later element also gets a length of 0.
                break;
            }
            let (start, end) = (start as usize, (start + length) as usize);
            let mut parts = Vec::with_capacity(3);
            let mut piece = |value: &str, highlighted: bool| {
                *next_id += 1;
                let mut el =
                    element.inherit(*next_id, vec![Node::Text(Cow::Owned(value.to_owned()))]);
                if highlighted {
                    add_class(&mut el.attrs, class);
                }
                Node::El(el)
            };
            if start > 0 {
                parts.push(piece(slice16(text, 0, start), false));
            }
            parts.push(piece(slice16(text, start, end), true));
            if (end as i64) < text_len {
                parts.push(piece(slice16(text, end, usize::MAX), false));
            }
            let count = parts.len();
            elements.splice(i..=i, parts);
            i += count - 1;
        }
        current += text_len;
        i += 1;
    }
}

/// `parseMetaHighlightString`, as inclusive ranges of 1-based lines.
fn parse_meta_highlight(meta: &str) -> Vec<(f64, f64)> {
    let Some(caps) = re_meta_lines().captures(meta) else {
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

/// `parseMetaHighlightWords`.
fn parse_meta_words(meta: &str) -> Vec<String> {
    re_meta_words()
        .captures_iter(meta)
        .map(|caps| unescape(caps.at(1).unwrap_or("")))
        .collect()
}

/// A decoration of `transformerMetaWordHighlight`, in UTF-16 offsets.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Decoration {
    start: usize,
    end: usize,
}

/// The decorations that `transformerMetaWordHighlight` adds in `preprocess`.
fn meta_word_decorations(code: &str, meta: &str) -> Vec<Decoration> {
    let mut out = Vec::new();
    for word in parse_meta_words(meta) {
        let len = utf16_len(&word);
        out.extend(indices16(code, &word, false).map(|index| Decoration {
            start: index,
            end: index + len,
        }));
    }
    out
}

/// `splitTokens`: splits the tokens at the byte offsets `breakpoints`.
fn split_tokens<'a>(lines: &mut [Vec<Token<'a>>], breakpoints: &[usize]) {
    // The sorted breakpoints strictly inside `start..end`.
    let inside = |start: usize, end: usize| {
        let from = breakpoints.partition_point(|&b| b <= start);
        let to = breakpoints.partition_point(|&b| b < end);
        &breakpoints[from..to.max(from)]
    };
    for line in lines.iter_mut() {
        let (Some(first), Some(last)) = (line.first(), line.last()) else {
            continue;
        };
        if inside(first.offset, last.offset + last.content.len()).is_empty() {
            continue;
        }
        let tokens = std::mem::take(line);
        for token in tokens {
            let end = token.offset + token.content.len();
            let mut last = 0;
            for &b in inside(token.offset, end) {
                let at = b - token.offset;
                if at > last && token.content.is_char_boundary(at) {
                    line.push(token.slice(last, at));
                    last = at;
                }
            }
            if last == 0 {
                line.push(token);
            } else if last < token.content.len() {
                line.push(token.slice(last, token.content.len()));
            }
        }
    }
}

/// Source positions of the decorations: `createPositionConverter`.
struct Positions {
    /// UTF-16 offset of each line, line endings included in the line before.
    starts: Vec<usize>,
    len: usize,
}

impl Positions {
    fn new(code: &str) -> Self {
        let mut starts = vec![0];
        let mut offset = 0;
        for c in code.chars() {
            offset += c.len_utf16();
            if c == '\n' {
                starts.push(offset);
            }
        }
        Self {
            starts,
            len: offset,
        }
    }

    /// `indexToPos`: `(line, character)`.
    fn pos(&self, index: usize) -> (usize, usize) {
        if index == self.len {
            let last = self.starts.len() - 1;
            return (last, self.len - self.starts[last]);
        }
        let line = self.starts.partition_point(|&s| s <= index) - 1;
        (line, index - self.starts[line])
    }
}

/// The `transformerDecorations` that Shiki runs after every transformer.
fn apply_decorations(tree: &mut Tree<'_>, code: &str, decorations: &[Decoration]) -> Result<()> {
    let positions = Positions::new(code);
    let lines = tree.line_ids();
    if lines.len() != positions.starts.len() {
        return Err(Error::InvalidOptions(format!(
            "Number of lines in code element ({}) does not match the number of lines in the source ({}). Failed to apply decorations.",
            lines.len(),
            positions.starts.len()
        )));
    }
    let mut sorted = decorations.to_vec();
    sorted.sort_by(|a, b| b.start.cmp(&a.start).then(a.end.cmp(&b.end)));
    // A word given twice decorates the same places: once is enough.
    sorted.dedup();
    // `verifyIntersections`, which compares every pair. Non-empty decorations
    // that do not overlap never intersect, and need no pair checked.
    let disjoint = sorted.iter().all(|d| d.start < d.end)
        && sorted.windows(2).all(|pair| pair[0].start >= pair[1].end);
    for (i, a) in decorations.iter().enumerate().filter(|_| !disjoint) {
        for b in &decorations[i + 1..] {
            let a_has_b_start = a.start <= b.start && b.start < a.end;
            let a_has_b_end = a.start < b.end && b.end <= a.end;
            let b_has_a_start = b.start <= a.start && a.start < b.end;
            let b_has_a_end = b.start < a.end && a.end <= b.end;
            if (a_has_b_start || a_has_b_end || b_has_a_start || b_has_a_end)
                && !(a_has_b_start && a_has_b_end)
                && !(b_has_a_start && b_has_a_end)
                && !(b_has_a_start && a.start == a.end)
                && !(a_has_b_end && b.start == b.end)
            {
                return Err(Error::InvalidOptions(format!(
                    "Decorations at {} and {} intersect.",
                    a.start, b.start
                )));
            }
        }
    }
    if disjoint {
        let spans: Vec<_> = sorted
            .iter()
            .map(|d| (positions.pos(d.start), positions.pos(d.end)))
            .collect();
        if spans.iter().all(|((start, _), (end, _))| start == end) {
            for group in spans.chunk_by(|a, b| a.0 .0 == b.0 .0) {
                let sections: Vec<_> = group.iter().map(|&((_, s), (_, e))| (s, e)).collect();
                apply_line_sections(tree, lines[group[0].0 .0], &sections)?;
            }
            return Ok(());
        }
    }
    let mut whole_lines = Vec::new();
    for decoration in &sorted {
        let (start_line, start) = positions.pos(decoration.start);
        let (end_line, end) = positions.pos(decoration.end);
        if start_line == end_line {
            apply_line_section(tree, lines[start_line], start, Some(end))?;
        } else if start_line < end_line {
            apply_line_section(tree, lines[start_line], start, None)?;
            whole_lines.extend(start_line + 1..end_line);
            apply_line_section(tree, lines[end_line], 0, Some(end))?;
        }
    }
    for &line in whole_lines.iter().rev() {
        add_class(&mut tree.lines[lines[line]].attrs, "highlighted-word");
    }
    Ok(())
}

/// [`apply_line_section`] of each of `sections`, which are on one line,
/// non-empty, disjoint and sorted by descending start, in one pass over the
/// line instead of one per section.
fn apply_line_sections(
    tree: &mut Tree<'_>,
    line: usize,
    sections: &[(usize, usize)],
) -> Result<()> {
    let children = &mut tree.lines[line].children;
    // `ends[i]`: the UTF-16 length of the first `i + 1` children.
    let ends: Vec<usize> = children
        .iter()
        .scan(0, |length, child| {
            *length += text_len16(std::slice::from_ref(child));
            Some(*length)
        })
        .collect();
    let index = |position: usize| {
        if position == 0 {
            return Some(0);
        }
        let i = ends.partition_point(|&end| end < position);
        (ends.get(i) == Some(&position)).then_some(i + 1)
    };
    // Children ranges to wrap, by descending start, with their ids.
    let mut wraps = Vec::new();
    for &(start, end) in sections {
        let (start_index, end_index) = match (index(start), index(end)) {
            (Some(s), Some(e)) => (s, e.max(s)),
            (s, _) => {
                return Err(Error::InvalidOptions(format!(
                    "Failed to find the {} index of a decoration on line {}",
                    if s.is_none() { "start" } else { "end" },
                    line + 1
                )))
            }
        };
        let count = end_index - start_index;
        // Sections later on the line wrap only children after this one, so
        // the count of children is the same as when wrapping one by one.
        if count == children.len() {
            add_class(&mut tree.lines[line].attrs, "highlighted-word");
            return Ok(());
        }
        if let (1, Node::El(el)) = (count, &mut children[start_index]) {
            add_class(&mut el.attrs, "highlighted-word");
            continue;
        }
        tree.next_id += 1;
        wraps.push((start_index, end_index, tree.next_id));
    }
    if wraps.is_empty() {
        return Ok(());
    }
    let mut old = std::mem::take(children).into_iter();
    let mut taken = 0;
    for &(start_index, end_index, id) in wraps.iter().rev() {
        children.extend(old.by_ref().take(start_index - taken));
        let mut wrapper = El {
            id,
            attrs: Vec::new(),
            children: old.by_ref().take(end_index - start_index).collect(),
        };
        add_class(&mut wrapper.attrs, "highlighted-word");
        children.push(Node::El(wrapper));
        taken = end_index;
    }
    children.extend(old);
    Ok(())
}

/// `applyLineSection`; `end` is `None` for the end of the line.
fn apply_line_section(
    tree: &mut Tree<'_>,
    line: usize,
    start: usize,
    end: Option<usize>,
) -> Result<()> {
    let children = &tree.lines[line].children;
    let mut start_index = (start == 0).then_some(0);
    let mut end_index = match end {
        None => Some(children.len()),
        Some(0) => Some(0),
        Some(_) => None,
    };
    if start_index.is_none() || end_index.is_none() {
        let mut length = 0;
        for (i, child) in children.iter().enumerate() {
            length += text_len16(std::slice::from_ref(child));
            if start_index.is_none() && length == start {
                start_index = Some(i + 1);
            }
            if end_index.is_none() && Some(length) == end {
                end_index = Some(i + 1);
            }
        }
    }
    let (Some(start_index), Some(end_index)) = (start_index, end_index) else {
        return Err(Error::InvalidOptions(format!(
            "Failed to find the {} index of a decoration on line {}",
            if start_index.is_none() {
                "start"
            } else {
                "end"
            },
            line + 1
        )));
    };
    let end_index = end_index.max(start_index);
    let count = end_index - start_index;
    let line_el = &mut tree.lines[line];
    if count == line_el.children.len() {
        add_class(&mut line_el.attrs, "highlighted-word");
    } else if count == 1 && matches!(line_el.children[start_index], Node::El(_)) {
        if let Node::El(el) = &mut line_el.children[start_index] {
            add_class(&mut el.attrs, "highlighted-word");
        }
    } else {
        let wrapped: Vec<Node<'_>> = line_el.children.drain(start_index..end_index).collect();
        tree.next_id += 1;
        let mut wrapper = El {
            id: tree.next_id,
            attrs: Vec::new(),
            children: wrapped,
        };
        add_class(&mut wrapper.attrs, "highlighted-word");
        tree.lines[line]
            .children
            .insert(start_index, Node::El(wrapper));
    }
    Ok(())
}

/// `transformerRenderWhitespace` with `position: 'all'`.
fn render_whitespace(tree: &mut Tree<'_>) {
    let mut next_id = tree.next_id;
    for line_id in tree.line_ids() {
        let line = &mut tree.lines[line_id];
        let children = std::mem::take(&mut line.children);
        for node in children {
            let Node::El(token) = &node else {
                line.children.push(node);
                continue;
            };
            let parts: Vec<&str> = match token.head() {
                Some(text) if !text.is_empty() => split_space_tab(text),
                _ => Vec::new(),
            };
            if parts.len() <= 1 {
                line.children.push(node);
                continue;
            }
            for part in parts {
                next_id += 1;
                let mut clone =
                    token.inherit(next_id, vec![Node::Text(Cow::Owned(part.to_owned()))]);
                let class = match part {
                    " " => Some("space"),
                    "\t" => Some("tab"),
                    _ => None,
                };
                if let Some(class) = class {
                    add_class(&mut clone.attrs, class);
                    remove_style(&mut clone.attrs);
                }
                line.children.push(Node::El(clone));
            }
        }
    }
    tree.next_id = next_id;
}

/// `text.split(/([ \t])/).filter(i => i.length)`.
fn split_space_tab(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if c == ' ' || c == '\t' {
            if start < i {
                parts.push(&text[start..i]);
            }
            parts.push(&text[i..i + 1]);
            start = i + 1;
        }
    }
    if start < text.len() {
        parts.push(&text[start..]);
    }
    parts
}

/// `transformerRemoveNotationEscape`: the first `[\!code` of each text node.
fn remove_notation_escape(nodes: &mut [Node<'_>]) {
    for node in nodes {
        match node {
            Node::El(el) => remove_notation_escape(&mut el.children),
            Node::Text(text) => {
                if let Some(i) = text.find("[\\!code") {
                    let mut value = String::with_capacity(text.len() - 1);
                    value.push_str(&text[..i + 1]);
                    value.push_str(&text[i + 2..]);
                    *text = Cow::Owned(value);
                }
            }
        }
    }
}

/// The indentation of `transformerRenderIndentGuides`, or `None` to skip it.
fn indent_size(meta: Option<&str>) -> Option<usize> {
    let raw = meta
        .and_then(|meta| re_indent_meta().captures(meta))
        .and_then(|caps| caps.at(1).map(str::to_owned));
    match raw {
        None => Some(2),
        Some(value) => value.parse::<usize>().ok().filter(|&n| n > 0),
    }
}

/// `transformerRemoveComments`: drops comment tokens, and the lines that had
/// a comment and nothing else but whitespace.
fn remove_comments(lines: &mut Vec<Vec<Token<'_>>>, ranges: &[(usize, usize)]) {
    let is_comment = |token: &Token<'_>| {
        let (start, end) = (token.offset, token.offset + token.content.len());
        let i = ranges.partition_point(|r| r.1 <= start);
        ranges.get(i).is_some_and(|r| r.0 < end)
    };
    lines.retain_mut(|line| {
        let before = line.len();
        line.retain(|token| !is_comment(token));
        !(line.len() < before && line.iter().all(|t| js_trim(t.content).is_empty()))
    });
}

/// Builds the tree of `result` and runs the transformers on it.
fn transform<'a>(
    highlighter: &Highlighter,
    code: &'a str,
    mut result: BorrowedTokens<'a>,
    options: &HighlightOptions,
) -> Result<(Tree<'a>, BorrowedTokens<'a>, bool)> {
    let transformers = &options.transformers;
    let meta = options.meta.as_deref().filter(|m| !m.is_empty());
    let style_to_class = transformers.contains(&Transformer::StyleToClass);

    // `preprocess`.
    let decorations = match meta {
        Some(meta) if transformers.contains(&Transformer::MetaWordHighlight) => {
            meta_word_decorations(code, meta)
        }
        _ => Vec::new(),
    };

    // `tokens`.
    let mut tokens = std::mem::take(&mut result.tokens);
    for transformer in transformers {
        match transformer {
            Transformer::RemoveComments => {
                let ranges = crate::tokens::comment_ranges(highlighter, code, options)?;
                remove_comments(&mut tokens, &ranges);
            }
            Transformer::StyleToClass => {
                for token in tokens.iter().flatten().filter(|t| t.has_html_style()) {
                    highlighter.style_class(&token.style_string());
                }
            }
            _ => {}
        }
    }
    if !decorations.is_empty() {
        let mut breakpoints: Vec<usize> =
            decorations.iter().flat_map(|d| [d.start, d.end]).collect();
        breakpoints.sort_unstable();
        breakpoints.dedup();
        byte_indices(code, &mut breakpoints);
        breakpoints.dedup();
        split_tokens(&mut tokens, &breakpoints);
    }

    // `span` and `line`, while the tree is built.
    let meta_lines = match meta {
        Some(meta) if transformers.contains(&Transformer::MetaHighlight) => {
            Some(parse_meta_highlight(meta))
        }
        _ => None,
    };
    let mut next_id = 0;
    let mut lines = Vec::with_capacity(tokens.len());
    let mut children = Vec::with_capacity(tokens.len() * 2);
    for (i, line_tokens) in tokens.iter().enumerate() {
        if i > 0 {
            children.push(Child::Newline);
        }
        children.push(Child::Line(i));
        let mut nodes = Vec::with_capacity(line_tokens.len());
        for token in line_tokens {
            next_id += 1;
            let style = token.style_string();
            let attrs = if style_to_class && token.has_html_style() {
                vec![Attr::Class(Class::Str(highlighter.style_class(&style)))]
            } else if style.is_empty() {
                Vec::new()
            } else if style_to_class {
                let class = highlighter.style_class(&style);
                vec![Attr::Class(Class::List(Rc::new(RefCell::new(vec![class]))))]
            } else {
                vec![Attr::Style(style)]
            };
            nodes.push(Node::El(El {
                id: next_id,
                attrs,
                children: vec![Node::Text(Cow::Borrowed(token.content))],
            }));
        }
        let mut line = El {
            id: 0,
            attrs: vec![Attr::Class(Class::Str("line".into()))],
            children: nodes,
        };
        for transformer in transformers {
            match transformer {
                Transformer::MetaHighlight => {
                    let n = (i + 1) as f64;
                    if let Some(ranges) = &meta_lines {
                        if ranges.iter().any(|&(a, b)| a <= n && n <= b) {
                            add_class(&mut line.attrs, "highlighted");
                        }
                    }
                }
                Transformer::RenderLineNumber => {
                    line.children.insert(
                        0,
                        Node::El(El {
                            id: 0,
                            attrs: vec![Attr::Class(Class::Str("line-number".into()))],
                            children: vec![Node::Text(Cow::Owned((i + 1).to_string()))],
                        }),
                    );
                }
                _ => {}
            }
        }
        lines.push(line);
    }
    let pre_style = options.root_style.then(|| {
        result
            .root_style
            .clone()
            .unwrap_or_else(|| format!("background-color:{};color:{}", result.bg, result.fg))
    });
    let mut tree = Tree {
        pre_class: Class::Str(format!("shiki {}", result.theme_name)),
        pre_style,
        lines,
        children,
        next_id,
    };

    // `code`.
    let mut comments: Option<Vec<Comment>> = None;
    let mut line_breaks = true;
    for transformer in transformers {
        let (regex, global, on_match): (&Regex, bool, OnMatch<'_>) = match transformer {
            Transformer::NotationDiff => (
                re_diff(),
                true,
                OnMatch::Classes(&[("++", "diff add"), ("--", "diff remove")], "has-diff"),
            ),
            Transformer::NotationHighlight => (
                re_highlight(),
                true,
                OnMatch::Classes(
                    &[("highlight", "highlighted"), ("hl", "highlighted")],
                    "has-highlighted",
                ),
            ),
            Transformer::NotationFocus => (
                re_focus(),
                true,
                OnMatch::Classes(&[("focus", "focused")], "has-focused"),
            ),
            Transformer::NotationErrorLevel => (
                re_error_level(),
                true,
                OnMatch::Classes(
                    &[
                        ("error", "highlighted error"),
                        ("warning", "highlighted warning"),
                        ("info", "highlighted info"),
                    ],
                    "has-highlighted",
                ),
            ),
            Transformer::NotationWordHighlight => (re_word(), false, OnMatch::Word),
            Transformer::RemoveLineBreak => {
                tree.children.retain(|c| *c != Child::Newline);
                line_breaks = false;
                continue;
            }
            Transformer::RemoveNotationEscape => {
                for line in tree.line_ids() {
                    remove_notation_escape(&mut tree.lines[line].children);
                }
                continue;
            }
            Transformer::RenderIndentGuides => {
                if let Some(indent) = indent_size(meta) {
                    tree.indent_guides(indent);
                }
                continue;
            }
            _ => continue,
        };
        if comments.is_none() {
            let jsx = matches!(options.lang.as_str(), "jsx" | "tsx");
            comments = Some(tree.parse_comments(jsx));
        }
        tree.notation(comments.as_mut().unwrap(), regex, global, &on_match);
    }
    if !decorations.is_empty() {
        apply_decorations(&mut tree, code, &decorations)?;
    }

    // `pre`.
    if style_to_class {
        if let Some(style) = tree.pre_style.take().filter(|s| !s.is_empty()) {
            let class = highlighter.style_class(&style);
            add_class_to_pre(&mut tree.pre_class, &class);
        }
    }

    // `root`.
    if transformers.contains(&Transformer::RenderWhitespace) {
        render_whitespace(&mut tree);
    }
    Ok((tree, result, line_breaks))
}

fn write_attrs(out: &mut String, attrs: &[Attr]) {
    for attr in attrs {
        match attr {
            Attr::Class(class) => {
                out.push_str(" class=\"");
                escape_attribute(out, &class_value(class));
            }
            Attr::Style(style) => {
                out.push_str(" style=\"");
                escape_attribute(out, style);
            }
        }
        out.push('"');
    }
}

fn write_nodes(out: &mut String, nodes: &[Node<'_>]) {
    for node in nodes {
        match node {
            Node::El(el) => {
                out.push_str("<span");
                write_attrs(out, &el.attrs);
                out.push('>');
                write_nodes(out, &el.children);
                out.push_str("</span>");
            }
            Node::Text(text) => escape_text(text, out),
        }
    }
}

/// Renders `result` like `tokens_to_html`, with the transformers.
pub(crate) fn tokens_to_html(
    highlighter: &Highlighter,
    code: &str,
    result: BorrowedTokens<'_>,
    options: &HighlightOptions,
) -> Result<String> {
    let (tree, _, _) = transform(highlighter, code, result, options)?;
    let mut out = String::new();
    out.push_str("<pre class=\"");
    escape_attribute(&mut out, &class_value(&tree.pre_class));
    out.push('"');
    if let Some(style) = &tree.pre_style {
        out.push_str(" style=\"");
        escape_attribute(&mut out, style);
        out.push('"');
    }
    if let Some(tabindex) = &options.tabindex {
        out.push_str(" tabindex=\"");
        escape_attribute(&mut out, tabindex);
        out.push('"');
    }
    out.push_str("><code>");
    for child in &tree.children {
        match child {
            Child::Newline => out.push('\n'),
            Child::Line(i) => {
                let line = &tree.lines[*i];
                out.push_str("<span");
                write_attrs(&mut out, &line.attrs);
                out.push('>');
                write_nodes(&mut out, &line.children);
                out.push_str("</span>");
            }
        }
    }
    out.push_str("</code></pre>");
    Ok(out)
}

fn to_line_nodes(nodes: &[Node<'_>]) -> Vec<LineNode> {
    nodes
        .iter()
        .map(|node| match node {
            Node::El(el) => LineNode::Span(Span {
                attributes: el
                    .attrs
                    .iter()
                    .map(|attr| match attr {
                        Attr::Class(class) => ("class".to_owned(), class_value(class)),
                        Attr::Style(style) => ("style".to_owned(), style.clone()),
                    })
                    .collect(),
                children: to_line_nodes(&el.children),
            }),
            Node::Text(text) => LineNode::Text(text.as_ref().to_owned()),
        })
        .collect()
}

/// The lines of `result` after the transformers.
pub(crate) fn tokens_to_lines(
    highlighter: &Highlighter,
    code: &str,
    result: BorrowedTokens<'_>,
    options: &HighlightOptions,
) -> Result<HighlightedCode> {
    if options.transformers.is_empty() {
        // What `transform` gives without transformers, 10% faster. A test in
        // `tests/transformers.rs` keeps the two alike.
        let class = format!("shiki {}", result.theme_name);
        let style = options.root_style.then(|| {
            result
                .root_style
                .clone()
                .unwrap_or_else(|| format!("background-color:{};color:{}", result.bg, result.fg))
        });
        let lines = result
            .tokens
            .iter()
            .map(|line| HighlightedLine {
                class: "line".to_owned(),
                children: line
                    .iter()
                    .map(|token| {
                        let style = token.style_string();
                        LineNode::Span(Span {
                            attributes: if style.is_empty() {
                                Vec::new()
                            } else {
                                vec![("style".to_owned(), style)]
                            },
                            children: vec![LineNode::Text(token.content.to_owned())],
                        })
                    })
                    .collect(),
            })
            .collect();
        return Ok(HighlightedCode {
            class,
            style,
            lines,
            line_breaks: true,
            trailing_newline: false,
            fg: result.fg,
            bg: result.bg,
            theme_name: result.theme_name,
            root_style: result.root_style,
        });
    }
    let (tree, result, line_breaks) = transform(highlighter, code, result, options)?;
    let lines = tree
        .children
        .iter()
        .filter_map(|child| match child {
            Child::Line(i) => Some(&tree.lines[*i]),
            Child::Newline => None,
        })
        .map(|line| HighlightedLine {
            class: line
                .attrs
                .iter()
                .find_map(|attr| match attr {
                    Attr::Class(class) => Some(class_value(class)),
                    Attr::Style(_) => None,
                })
                .unwrap_or_default(),
            children: to_line_nodes(&line.children),
        })
        .collect();
    let trailing_newline = tree.children.len() > 1 && tree.children.last() == Some(&Child::Newline);
    Ok(HighlightedCode {
        class: class_value(&tree.pre_class),
        style: tree.pre_style.clone(),
        lines,
        line_breaks,
        trailing_newline,
        fg: result.fg,
        bg: result.bg,
        theme_name: result.theme_name,
        root_style: result.root_style,
    })
}
