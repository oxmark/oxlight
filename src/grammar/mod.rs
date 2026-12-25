//! TextMate grammar engine, ported from vscode-textmate.

mod compile;
mod matcher;
pub(crate) mod raw;
mod rule;

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

/// Whether `Instant::now` works. It panics on wasm32-unknown-unknown, which
/// has no clock, so there the tokenizer ignores its time limit.
const HAS_CLOCK: bool = !cfg!(all(target_arch = "wasm32", target_os = "unknown"));

pub(crate) use compile::GrammarLookup;
use compile::Injection;
use matcher::Names;
use raw::RawGrammar;
pub(crate) use rule::is_js_whitespace;
use rule::{RegExpSource, Rule, RuleId, RuleKind, END_RULE_ID, WHILE_RULE_ID};

use std::cell::{Cell, RefCell};

use crate::regex::{CaptureIndex, LineInfo, PatternCache, ScanCache, Scanner};
use crate::theme::{ScopeStack, StyleAttributes, TextMateTheme, FONT_STYLE_NOT_SET};

// ---------------------------------------------------------------------------
// Token attributes
// ---------------------------------------------------------------------------

/// `OptionalStandardTokenType.NotSet`.
const TOKEN_TYPE_NOT_SET: u8 = 8;

/// The attributes vscode-textmate encodes in 32 bits, kept unpacked.
///
/// Two adjacent tokens with equal attributes are merged, exactly like the
/// binary tokens of `tokenizeLine2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct TokenAttributes {
    pub token_type: u8,
    pub font_style: u8,
    pub foreground: u32,
    pub background: u32,
}

impl TokenAttributes {
    fn set(mut self, token_type: u8, font_style: i8, foreground: u32, background: u32) -> Self {
        if token_type != TOKEN_TYPE_NOT_SET {
            self.token_type = token_type;
        }
        if font_style != FONT_STYLE_NOT_SET {
            self.font_style = font_style as u8;
        }
        if foreground != 0 {
            self.foreground = foreground;
        }
        if background != 0 {
            self.background = background;
        }
        self
    }

    fn merge(self, token_type: u8, style: Option<StyleAttributes>) -> Self {
        let (font_style, fg, bg) = match style {
            Some(s) => (s.font_style, s.foreground_id, s.background_id),
            None => (FONT_STYLE_NOT_SET, 0, 0),
        };
        self.set(token_type, font_style, fg, bg)
    }
}

/// Port of `_toStandardTokenType`: `\b(comment|string|regex|meta\.embedded)\b`.
fn standard_token_type(scope: &str) -> u8 {
    let bytes = scope.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    for (i, byte) in bytes.iter().enumerate() {
        let (word, kind) = match byte {
            b'c' => ("comment", 1),
            b's' => ("string", 2),
            b'r' => ("regex", 3),
            b'm' => ("meta.embedded", 0),
            _ => continue,
        };
        if i > 0 && is_word(bytes[i - 1]) {
            continue;
        }
        if bytes[i..].starts_with(word.as_bytes()) {
            let end = i + word.len();
            if end == bytes.len() || !is_word(bytes[end]) {
                return kind;
            }
        }
    }
    TOKEN_TYPE_NOT_SET
}

/// Whether `transformerRemoveComments` takes `scope` for a comment.
fn is_comment(scope: &str) -> bool {
    scope.starts_with("comment")
}

// ---------------------------------------------------------------------------
// Scope stacks and the state stack
// ---------------------------------------------------------------------------

/// Port of `AttributedScopeStack`, with the attributes of every theme the
/// line is tokenized for: matching the grammar does not depend on the theme,
/// so one pass serves all of them.
#[derive(Debug)]
pub(crate) struct AttributedScopeStack {
    scope_path: Rc<ScopeStack>,
    /// Attributes for the first theme.
    attributes: TokenAttributes,
    /// Attributes for the other themes, in order.
    more_attributes: Box<[TokenAttributes]>,
    /// Whether this scope or one below it is a comment.
    pub is_comment: bool,
    /// The injections that apply here, for a grammar that has some.
    injections: Option<Rc<InjectionState>>,
}

/// Which injections apply to a scope stack. Kept with each stack, since
/// matching the selectors again would read all of it.
#[derive(Debug)]
struct InjectionState {
    /// How many names of each of [`Grammar::injection_names`] are matched.
    matched: Box<[usize]>,
    /// Whether each of [`Grammar::injections`] applies.
    applies: Box<[bool]>,
}

impl AttributedScopeStack {
    fn create_root(
        scope_name: &str,
        attributes: &[TokenAttributes],
        themes: &[&TextMateTheme],
        grammar: &Grammar,
    ) -> Rc<Self> {
        let scope_path = Rc::new(ScopeStack {
            parent: None,
            scope_name: scope_name.to_string(),
        });
        let token_type = standard_token_type(scope_name);
        let mut merged = attributes
            .iter()
            .zip(themes)
            .map(|(attributes, theme)| attributes.merge(token_type, theme.match_path(&scope_path)));
        Rc::new(Self {
            attributes: merged.next().unwrap_or_default(),
            more_attributes: merged.collect(),
            scope_path,
            is_comment: is_comment(scope_name),
            injections: grammar.injection_state(None, scope_name),
        })
    }

    fn push_attributed(
        self: &Rc<Self>,
        scope_path: Option<&str>,
        themes: &[&TextMateTheme],
        grammar: &Grammar,
    ) -> Rc<Self> {
        let Some(scope_path) = scope_path else {
            return self.clone();
        };
        let mut result = self.clone();
        for scope in scope_path.split(' ') {
            let new_path = result.scope_path.push(scope);
            let token_type = standard_token_type(scope);
            let attributes = result
                .attributes
                .merge(token_type, themes[0].match_path(&new_path));
            // Keep the single-theme path free of iterator and allocation work.
            let more_attributes = if result.more_attributes.is_empty() {
                Box::default()
            } else {
                result
                    .more_attributes
                    .iter()
                    .zip(&themes[1..])
                    .map(|(attributes, theme)| {
                        attributes.merge(token_type, theme.match_path(&new_path))
                    })
                    .collect()
            };
            result = Rc::new(Self {
                scope_path: new_path,
                attributes,
                more_attributes,
                is_comment: result.is_comment || is_comment(scope),
                injections: grammar.injection_state(result.injections.as_ref(), scope),
            });
        }
        result
    }

    /// The attributes for the theme at `index`.
    fn attributes(&self, index: usize) -> TokenAttributes {
        match index {
            0 => self.attributes,
            _ => self.more_attributes[index - 1],
        }
    }

    /// Whether the attributes are the same for every theme.
    fn same_attributes(&self, other: &Self) -> bool {
        self.attributes == other.attributes && self.more_attributes == other.more_attributes
    }

    /// The scope names, outermost first. A stack can be as deep as the code
    /// is long, so do not collect them for each token.
    pub fn scope_names(&self) -> Vec<&str> {
        self.scope_path.segments()
    }
}

/// The tokenizer state at the end of a line, needed to tokenize the next one.
///
/// Port of `StateStackImpl`. `enter_pos` and `anchor_pos` are only meaningful
/// on the line where the frame was pushed (vscode-textmate resets them before
/// each line); `line_id` records that line.
#[derive(Clone, Debug)]
pub(crate) struct StateStack {
    parent: Option<Rc<StateStack>>,
    rule_id: RuleId,
    enter_pos: i64,
    anchor_pos: i64,
    line_id: usize,
    begin_rule_captured_eol: bool,
    end_rule: Option<Arc<str>>,
    name_scopes_list: Rc<AttributedScopeStack>,
    content_name_scopes_list: Rc<AttributedScopeStack>,
    /// Whether this frame's rule is a begin/while rule.
    is_while: bool,
    /// The nearest frame below this one whose rule is a begin/while rule:
    /// each line checks the while conditions without walking the whole stack.
    while_parent: Option<Rc<StateStack>>,
}

/// Frees the stack frame by frame: a recursive drop of a deep stack (one
/// frame per open bracket) would overflow the thread's stack.
impl Drop for StateStack {
    fn drop(&mut self) {
        // The parent chain still holds the frame `while_parent` points to.
        drop(self.while_parent.take());
        let mut parent = self.parent.take();
        while let Some(frame) = parent {
            let Some(mut frame) = Rc::into_inner(frame) else {
                break;
            };
            drop(frame.while_parent.take());
            parent = frame.parent.take();
        }
    }
}

impl StateStack {
    fn enter_pos(&self, line_id: usize) -> i64 {
        if self.line_id == line_id {
            self.enter_pos
        } else {
            -1
        }
    }

    fn anchor_pos(&self, line_id: usize) -> i64 {
        if self.line_id == line_id {
            self.anchor_pos
        } else {
            -1
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        self: &Rc<Self>,
        rule_id: RuleId,
        is_while: bool,
        enter_pos: i64,
        anchor_pos: i64,
        line_id: usize,
        begin_rule_captured_eol: bool,
        end_rule: Option<Arc<str>>,
        name_scopes_list: Rc<AttributedScopeStack>,
        content_name_scopes_list: Rc<AttributedScopeStack>,
    ) -> Rc<Self> {
        Rc::new(Self {
            parent: Some(self.clone()),
            rule_id,
            is_while,
            while_parent: if self.is_while {
                Some(self.clone())
            } else {
                self.while_parent.clone()
            },
            enter_pos,
            anchor_pos,
            line_id,
            begin_rule_captured_eol,
            end_rule,
            name_scopes_list,
            content_name_scopes_list,
        })
    }

    fn pop(&self) -> Option<Rc<Self>> {
        self.parent.clone()
    }

    fn safe_pop(self: &Rc<Self>) -> Rc<Self> {
        self.parent.clone().unwrap_or_else(|| self.clone())
    }

    fn with_content_name_scopes_list(
        mut self: Rc<Self>,
        list: Rc<AttributedScopeStack>,
    ) -> Rc<Self> {
        if !Rc::ptr_eq(&self.content_name_scopes_list, &list) {
            Rc::make_mut(&mut self).content_name_scopes_list = list;
        }
        self
    }

    fn with_end_rule(mut self: Rc<Self>, end_rule: String) -> Rc<Self> {
        if self.end_rule.as_deref() != Some(end_rule.as_str()) {
            Rc::make_mut(&mut self).end_rule = Some(end_rule.into());
        }
        self
    }

    fn has_same_rule_as(&self, other: &StateStack, line_id: usize) -> bool {
        let other_enter = other.enter_pos(line_id);
        let mut el = Some(self);
        while let Some(e) = el {
            if e.enter_pos(line_id) != other_enter {
                break;
            }
            if e.rule_id == other.rule_id {
                return true;
            }
            el = e.parent.as_deref();
        }
        false
    }
}

// ---------------------------------------------------------------------------
// Line tokens
// ---------------------------------------------------------------------------

/// One token of a tokenized line: start byte offset and attributes.
#[derive(Clone, Debug)]
pub(crate) struct RawToken {
    pub start: usize,
    pub attributes: TokenAttributes,
    /// The scopes, filled only when they were requested.
    pub scopes: Option<Rc<AttributedScopeStack>>,
}

/// A token produced for several themes at once: its boundaries are those of
/// every theme, before each theme merges the tokens it styles alike.
struct SharedToken {
    start: usize,
    scopes: Rc<AttributedScopeStack>,
}

struct LineTokens<'a> {
    /// The tokens of each theme. With one theme, they are produced directly.
    per_theme: &'a mut [Vec<RawToken>],
    /// The tokens shared by all themes, when there are several.
    shared: &'a mut Vec<SharedToken>,
    multiple_themes: bool,
    last_end: i64,
    with_scopes: bool,
}

impl LineTokens<'_> {
    fn produce(&mut self, stack: &StateStack, end: usize) {
        self.produce_from_scopes(&stack.content_name_scopes_list, end);
    }

    fn produce_from_scopes(&mut self, scopes: &Rc<AttributedScopeStack>, end: usize) {
        let end = end as i64;
        if self.last_end >= end {
            return;
        }
        let start = self.last_end.max(0) as usize;
        self.last_end = end;
        if self.multiple_themes {
            // Merging tokens whose attributes are equal for every theme
            // merges them for each theme; each theme merges the rest itself.
            if !self.with_scopes {
                if let Some(last) = self.shared.last() {
                    if Rc::ptr_eq(&last.scopes, scopes) || last.scopes.same_attributes(scopes) {
                        return;
                    }
                }
            }
            self.shared.push(SharedToken {
                start,
                scopes: scopes.clone(),
            });
            return;
        }
        let attributes = scopes.attributes;
        let tokens = &mut self.per_theme[0];
        if !self.with_scopes {
            if let Some(last) = tokens.last() {
                if last.attributes == attributes {
                    return;
                }
            }
        }
        tokens.push(RawToken {
            start,
            attributes,
            scopes: self.with_scopes.then(|| scopes.clone()),
        });
    }

    /// Port of the end of `tokenizeLine`: drops a token on the line ending
    /// and makes sure the line has a token. With several themes, first
    /// derives the tokens of each theme from the shared ones.
    fn finish(self, stack: &StateStack, line_length: usize) {
        if !self.multiple_themes {
            finish_tokens(
                &mut self.per_theme[0],
                stack,
                0,
                line_length,
                self.with_scopes,
            );
            return;
        }
        for (index, tokens) in self.per_theme.iter_mut().enumerate() {
            tokens.clear();
            for shared in self.shared.iter() {
                let attributes = shared.scopes.attributes(index);
                if !self.with_scopes && tokens.last().is_some_and(|t| t.attributes == attributes) {
                    continue;
                }
                tokens.push(RawToken {
                    start: shared.start,
                    attributes,
                    scopes: self.with_scopes.then(|| shared.scopes.clone()),
                });
            }
            finish_tokens(tokens, stack, index, line_length, self.with_scopes);
        }
    }
}

#[inline]
fn finish_tokens(
    tokens: &mut Vec<RawToken>,
    stack: &StateStack,
    theme: usize,
    line_length: usize,
    with_scopes: bool,
) {
    if tokens.last().is_some_and(|t| t.start == line_length - 1) {
        tokens.pop();
    }
    if tokens.is_empty() {
        let scopes = &stack.content_name_scopes_list;
        tokens.push(RawToken {
            start: 0,
            attributes: scopes.attributes(theme),
            scopes: with_scopes.then(|| scopes.clone()),
        });
    }
}

// ---------------------------------------------------------------------------
// Compiled grammar
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ListKind {
    Patterns,
    While,
}

#[derive(PartialEq, Eq, Hash)]
struct ScannerKey {
    rule_id: RuleId,
    kind: ListKind,
    end: Arc<str>,
}

/// The pattern list of a rule and its compiled scanners, one per anchor variant.
struct ScannerSet {
    list: Vec<RegExpSource>,
    has_anchors: bool,
    slots: [OnceLock<Arc<CompiledScanner>>; 4],
}

impl ScannerSet {
    fn new(list: Vec<RegExpSource>) -> Self {
        Self {
            has_anchors: list.iter().any(|source| source.has_anchor),
            list,
            slots: Default::default(),
        }
    }

    fn scanner(&self, allow_a: bool, allow_g: bool, cache: &PatternCache) -> Arc<CompiledScanner> {
        let slot = if self.has_anchors {
            (allow_a as usize) * 2 + allow_g as usize
        } else {
            0
        };
        self.slots[slot]
            .get_or_init(|| {
                let sources: Vec<&str> = self
                    .list
                    .iter()
                    .map(|source| source.resolve_anchors(allow_a, allow_g))
                    .collect();
                Arc::new(CompiledScanner {
                    scanner: Scanner::new(&sources, cache),
                    rule_ids: self.list.iter().map(|source| source.rule_id).collect(),
                })
            })
            .clone()
    }
}

struct CompiledScanner {
    scanner: Scanner,
    rule_ids: Vec<RuleId>,
}

const MAX_DYNAMIC_SCANNERS: usize = 64;

/// A grammar compiled for one root scope, with all the grammars it includes.
pub(crate) struct Grammar {
    rules: Vec<Rule>,
    root_id: RuleId,
    injections: Vec<Injection>,
    injection_names: Vec<Names>,
    fixed_scanners: Box<[[OnceLock<Box<ScannerSet>>; 2]]>,
    dynamic_scanners: Mutex<HashMap<ScannerKey, Arc<ScannerSet>>>,
    /// Compiled patterns, shared by every scanner of the grammar.
    patterns: PatternCache,
}

/// Scratch storage for successive lines in one document.
#[derive(Default)]
pub(crate) struct LineScratch {
    line_id: usize,
    text: String,
    /// The tokens of the last line, one list per theme.
    pub tokens: Vec<Vec<RawToken>>,
    shared: Vec<SharedToken>,
    caches: RefCell<ScanCaches>,
    prefixes: RefCell<ScanCaches>,
    pushes: RefCell<PushCache>,
}

/// Scope stacks already pushed, by parent address: the attributes of a push
/// depend only on the parent, the scope path and the document's themes. Each
/// entry keeps its parent alive, so an address is never reused.
type PushCache = HashMap<
    usize,
    Vec<(Box<str>, Rc<AttributedScopeStack>, Rc<AttributedScopeStack>)>,
    BuildHasherDefault<AddressHasher>,
>;

/// The most scope paths memoized under one parent.
const MAX_CACHED_PUSHES: usize = 32;

/// Search caches by scanner address and prefix length.
type ScanCaches = HashMap<(usize, usize), LineScannerCache, BuildHasherDefault<AddressHasher>>;

/// A hasher for the scan cache keys: a scanner address and a length, both
/// set by oxlight rather than by the input, so they need no protection
/// against chosen collisions. SipHash took 1% of tokenizing.
#[derive(Default)]
struct AddressHasher(u64);

impl Hasher for AddressHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }

    #[inline]
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }

    #[inline]
    fn write_u64(&mut self, n: u64) {
        // FxHash's step: rotate, mix in and multiply by an odd constant.
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

impl Grammar {
    pub fn new(root: Arc<RawGrammar>, lookup: &dyn GrammarLookup) -> Self {
        let compiled = compile::compile(root, lookup);
        let fixed_scanners = (0..compiled.rules.len())
            .map(|_| Default::default())
            .collect();
        Self {
            rules: compiled.rules,
            root_id: compiled.root_id,
            injections: compiled.injections,
            injection_names: compiled.injection_names,
            fixed_scanners,
            dynamic_scanners: Mutex::default(),
            patterns: PatternCache::default(),
        }
    }

    fn rule(&self, id: RuleId) -> &Rule {
        &self.rules[id as usize]
    }

    fn is_while(&self, id: RuleId) -> bool {
        matches!(self.rule(id).kind, RuleKind::BeginWhile { .. })
    }

    /// The injections that apply once `scope` is pushed on a stack with the
    /// state `parent`, or `None` if the grammar has no injection.
    fn injection_state(
        &self,
        parent: Option<&Rc<InjectionState>>,
        scope: &str,
    ) -> Option<Rc<InjectionState>> {
        if self.injections.is_empty() {
            return None;
        }
        let names = &self.injection_names;
        let mut matched = match parent {
            Some(parent) => parent.matched.clone(),
            None => vec![0; names.len()].into(),
        };
        let changed = matcher::push_scope(names, &mut matched, scope);
        if let Some(parent) = parent.filter(|_| !changed) {
            return Some(parent.clone());
        }
        let applies = self.injections.iter();
        let applies = applies
            .map(|injection| injection.matcher.matches(names, &matched))
            .collect();
        Some(Rc::new(InjectionState { matched, applies }))
    }

    /// Port of `collectPatterns`, guarded against include cycles.
    fn collect_patterns(&self, id: RuleId, out: &mut Vec<RegExpSource>, path: &mut Vec<RuleId>) {
        match &self.rule(id).kind {
            RuleKind::Match { regex, .. } => out.push(regex.clone()),
            RuleKind::BeginEnd { begin, .. } | RuleKind::BeginWhile { begin, .. } => {
                out.push(begin.clone())
            }
            RuleKind::IncludeOnly { patterns, .. } => {
                if path.contains(&id) {
                    return;
                }
                path.push(id);
                for &p in patterns {
                    self.collect_patterns(p, out, path);
                }
                path.pop();
            }
            RuleKind::Capture { .. } => {}
        }
    }

    fn build_list(&self, id: RuleId, kind: ListKind, end: Option<&str>) -> Vec<RegExpSource> {
        let rule = self.rule(id);
        let mut list = Vec::new();
        match kind {
            ListKind::While => {
                if let RuleKind::BeginWhile { while_, .. } = &rule.kind {
                    if while_.has_back_references {
                        list.push(while_.with_source(end.unwrap_or("\u{FFFF}")));
                    } else {
                        list.push(while_.clone());
                    }
                }
            }
            ListKind::Patterns => {
                if let RuleKind::Match { regex, .. } = &rule.kind {
                    list.push(regex.clone());
                }
                if let Some((patterns, _)) = rule.patterns() {
                    let mut path = vec![id];
                    for &p in patterns {
                        self.collect_patterns(p, &mut list, &mut path);
                    }
                }
                if let RuleKind::BeginEnd {
                    end: end_src,
                    apply_end_pattern_last,
                    ..
                } = &rule.kind
                {
                    let end_src = match end {
                        Some(e) if end_src.has_back_references => end_src.with_source(e),
                        _ => end_src.clone(),
                    };
                    if *apply_end_pattern_last {
                        list.push(end_src);
                    } else {
                        list.insert(0, end_src);
                    }
                }
            }
        }
        list
    }

    fn scanner(
        &self,
        id: RuleId,
        kind: ListKind,
        end: Option<&Arc<str>>,
        allow_a: bool,
        allow_g: bool,
    ) -> Arc<CompiledScanner> {
        let uses_end = match (&self.rule(id).kind, kind) {
            (RuleKind::BeginEnd { end, .. }, ListKind::Patterns) => end.has_back_references,
            (RuleKind::BeginWhile { while_, .. }, ListKind::While) => while_.has_back_references,
            _ => false,
        };
        let Some(end) = end.filter(|_| uses_end) else {
            let slot = match kind {
                ListKind::Patterns => 0,
                ListKind::While => 1,
            };
            return self.fixed_scanners[id as usize][slot]
                .get_or_init(|| Box::new(ScannerSet::new(self.build_list(id, kind, None))))
                .scanner(allow_a, allow_g, &self.patterns);
        };
        let key = ScannerKey {
            rule_id: id,
            kind,
            end: end.clone(),
        };
        let mut scanners = self
            .dynamic_scanners
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if scanners.len() == MAX_DYNAMIC_SCANNERS && !scanners.contains_key(&key) {
            scanners.clear();
            // Each end pattern made from a match stays in the pattern cache:
            // drop them with their scanners. Existing scanners keep their own
            // compiled patterns, and the others compile again when needed.
            self.patterns
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
        }
        let set = scanners.entry(key).or_insert_with_key(|key| {
            Arc::new(ScannerSet::new(self.build_list(id, kind, Some(&key.end))))
        });
        let set = set.clone();
        drop(scanners);
        set.scanner(allow_a, allow_g, &self.patterns)
    }

    /// Tokenizes one line (without its line ending) for one or more themes,
    /// leaving the tokens of each theme in `scratch.tokens`. `themes` must be
    /// the same for every line of a document.
    pub fn tokenize_line(
        &self,
        themes: &[&TextMateTheme],
        line: &str,
        prev: Option<&Rc<StateStack>>,
        time_limit: Option<std::time::Duration>,
        with_scopes: bool,
        scratch: &mut LineScratch,
    ) -> Rc<StateStack> {
        scratch.line_id += 1;
        let (is_first_line, state) = match prev {
            Some(prev) => (false, prev.clone()),
            None => {
                let default_attributes: Vec<TokenAttributes> = themes
                    .iter()
                    .map(|theme| {
                        let defaults = theme.defaults();
                        TokenAttributes::default().set(
                            TOKEN_TYPE_NOT_SET,
                            defaults.font_style,
                            defaults.foreground_id,
                            defaults.background_id,
                        )
                    })
                    .collect();
                let root_scope = self.rule(self.root_id).get_name(None, None);
                let scopes = match &root_scope {
                    Some(name) => {
                        AttributedScopeStack::create_root(name, &default_attributes, themes, self)
                    }
                    None => Rc::new(AttributedScopeStack {
                        scope_path: Rc::new(ScopeStack {
                            parent: None,
                            scope_name: "unknown".into(),
                        }),
                        attributes: default_attributes[0],
                        more_attributes: default_attributes[1..].into(),
                        is_comment: false,
                        injections: self.injection_state(None, "unknown"),
                    }),
                };
                let state = Rc::new(StateStack {
                    parent: None,
                    rule_id: self.root_id,
                    enter_pos: -1,
                    anchor_pos: -1,
                    line_id: 0,
                    begin_rule_captured_eol: false,
                    end_rule: None,
                    name_scopes_list: scopes.clone(),
                    content_name_scopes_list: scopes,
                    is_while: self.is_while(self.root_id),
                    while_parent: None,
                });
                (true, state)
            }
        };
        let text = &mut scratch.text;
        text.clear();
        text.push_str(line);
        text.push('\n');
        scratch.tokens.resize_with(themes.len(), Vec::new);
        scratch.tokens.truncate(themes.len());
        scratch.tokens[0].clear();
        scratch.shared.clear();
        // A line can need many scanners. Limit what we carry into the next line
        // so searches already made on the active line stay reusable.
        let prefixes = scratch.prefixes.get_mut();
        prefixes.clear();
        prefixes.shrink_to(MAX_LINE_SCANNER_CACHES);
        let caches = scratch.caches.get_mut();
        if caches.len() > MAX_LINE_SCANNER_CACHES {
            *caches = ScanCaches::default();
        }
        let mut tokens = LineTokens {
            per_theme: &mut scratch.tokens,
            shared: &mut scratch.shared,
            multiple_themes: themes.len() > 1,
            last_end: 0,
            with_scopes,
        };
        let ctx = Ctx {
            grammar: self,
            themes,
            line_id: scratch.line_id,
            line: LineInfo::new(text),
            line_length: text.len(),
            deadline: time_limit
                .filter(|_| HAS_CLOCK)
                .and_then(|d| Instant::now().checked_add(d)),
            interrupted: Cell::new(false),
            capture_depth: Cell::new(0),
            caches: &scratch.caches,
            prefixes: &scratch.prefixes,
            pushes: &scratch.pushes,
        };
        let state = ctx.tokenize_string(text, is_first_line, 0, state, &mut tokens, true);
        tokens.finish(&state, text.len());
        state
    }
}

struct Ctx<'a> {
    grammar: &'a Grammar,
    themes: &'a [&'a TextMateTheme],
    line_id: usize,
    line: LineInfo<'a>,
    line_length: usize,
    deadline: Option<Instant>,
    interrupted: Cell<bool>,
    /// How many captures being tokenized again are nested.
    capture_depth: Cell<usize>,
    caches: &'a RefCell<ScanCaches>,
    prefixes: &'a RefCell<ScanCaches>,
    pushes: &'a RefCell<PushCache>,
}

const MAX_LINE_SCANNER_CACHES: usize = 64;

/// The most nested captures tokenized with their own patterns; deeper ones
/// only get the scopes of their rule. Each level is a recursive call, and
/// Bash's `<<<` nests one per operator, so a long enough line would overflow
/// the stack (vscode-textmate throws there).
const MAX_CAPTURE_DEPTH: usize = 100;

struct LineScannerCache {
    // Keep the scanner alive so eviction cannot recycle its cache key.
    scanner: Arc<CompiledScanner>,
    searches: ScanCache,
}

impl Drop for LineScannerCache {
    fn drop(&mut self) {
        self.scanner.scanner.release(&mut self.searches);
    }
}

impl Ctx<'_> {
    /// [`AttributedScopeStack::push_attributed`], memoized for the document.
    fn push_scopes(
        &self,
        base: &Rc<AttributedScopeStack>,
        scope_path: Option<&str>,
    ) -> Rc<AttributedScopeStack> {
        let Some(path) = scope_path else {
            return base.clone();
        };
        let key = Rc::as_ptr(base) as usize;
        let mut pushes = self.pushes.borrow_mut();
        let children = pushes.entry(key).or_default();
        if let Some((_, _, child)) = children.iter().find(|(p, _, _)| &**p == path) {
            return child.clone();
        }
        let child = base.push_attributed(Some(path), self.themes, self.grammar);
        // Scope names can come from captures, so a parent may see many: keep
        // the lookup short rather than complete.
        if children.len() < MAX_CACHED_PUSHES {
            children.push((path.into(), base.clone(), child.clone()));
        }
        child
    }

    fn should_stop(&self) -> bool {
        if self.deadline.is_some_and(|d| Instant::now() >= d) {
            self.interrupted.set(true);
        }
        self.interrupted.get()
    }

    fn find(
        &self,
        scanner: &Arc<CompiledScanner>,
        text: &str,
        start: usize,
    ) -> Option<crate::regex::ScanMatch> {
        if self.should_stop() {
            return None;
        }
        // Reuse buffers for full lines of different lengths. Captures can be
        // retokenized against a shorter prefix and need a separate cache key.
        let (caches, prefix) = if text.len() == self.line_length {
            (self.caches, 0)
        } else {
            (self.prefixes, text.len())
        };
        let key = (Arc::as_ptr(scanner) as usize, prefix);
        let mut caches = caches.borrow_mut();
        let cache = caches.entry(key).or_insert_with(|| LineScannerCache {
            scanner: scanner.clone(),
            searches: ScanCache::default(),
        });
        match scanner.scanner.find_next_match_cached(
            text,
            start,
            &self.line,
            &mut cache.searches,
            self.deadline,
        ) {
            Ok(result) => result,
            Err(_) => {
                self.interrupted.set(true);
                None
            }
        }
    }
}

struct MatchResult {
    captures: Vec<CaptureIndex>,
    rule_id: RuleId,
}

impl Ctx<'_> {
    /// Port of `_tokenizeString`. Returns the final stack.
    #[allow(clippy::too_many_arguments)]
    fn tokenize_string(
        &self,
        line: &str,
        mut is_first_line: bool,
        mut line_pos: usize,
        mut stack: Rc<StateStack>,
        tokens: &mut LineTokens,
        check_while_conditions: bool,
    ) -> Rc<StateStack> {
        let line_length = line.len();
        let mut anchor_position: i64 = -1;
        if check_while_conditions && !self.should_stop() {
            let r = self.check_while_conditions(line, is_first_line, line_pos, stack, tokens);
            stack = r.0;
            line_pos = r.1;
            anchor_position = r.2;
            is_first_line = r.3;
        }
        loop {
            if self.should_stop() {
                tokens.produce(&stack, line_length);
                return stack;
            }
            let Some(r) = self.match_rule_or_injections(
                line,
                is_first_line,
                line_pos,
                &stack,
                anchor_position,
            ) else {
                tokens.produce(&stack, line_length);
                return stack;
            };
            let captures = r.captures;
            let has_advanced = captures.first().is_some_and(|c| c.end > line_pos);
            let c0 = captures[0];

            if r.rule_id == END_RULE_ID {
                let popped_rule = self.grammar.rule(stack.rule_id);
                tokens.produce(&stack, c0.start);
                let name_scopes_list = stack.name_scopes_list.clone();
                stack = stack.with_content_name_scopes_list(name_scopes_list);
                if let RuleKind::BeginEnd { end_captures, .. } = &popped_rule.kind {
                    self.handle_captures(
                        line,
                        is_first_line,
                        &stack,
                        tokens,
                        end_captures,
                        &captures,
                    );
                }
                tokens.produce(&stack, c0.end);
                let popped = stack.clone();
                let Some(parent) = stack.pop() else {
                    // Popping the root should never happen; stop safely.
                    tokens.produce(&stack, line_length);
                    return stack;
                };
                stack = parent;
                anchor_position = popped.anchor_pos(self.line_id);
                if !has_advanced && popped.enter_pos(self.line_id) == line_pos as i64 {
                    // Grammar pushed & popped a rule without advancing.
                    stack = popped;
                    tokens.produce(&stack, line_length);
                    return stack;
                }
            } else {
                let rule = self.grammar.rule(r.rule_id);
                tokens.produce(&stack, c0.start);
                let before_push = stack.clone();
                let scope_name = rule.get_name(Some(line), Some(&captures));
                let name_scopes_list =
                    self.push_scopes(&stack.content_name_scopes_list, scope_name.as_deref());
                stack = stack.push(
                    r.rule_id,
                    self.grammar.is_while(r.rule_id),
                    line_pos as i64,
                    anchor_position,
                    self.line_id,
                    c0.end == line_length,
                    None,
                    name_scopes_list.clone(),
                    name_scopes_list.clone(),
                );
                match &rule.kind {
                    RuleKind::BeginEnd {
                        begin_captures,
                        end,
                        ..
                    }
                    | RuleKind::BeginWhile {
                        begin_captures,
                        while_: end,
                        ..
                    } => {
                        self.handle_captures(
                            line,
                            is_first_line,
                            &stack,
                            tokens,
                            begin_captures,
                            &captures,
                        );
                        tokens.produce(&stack, c0.end);
                        anchor_position = c0.end as i64;
                        let content_name = rule.get_content_name(line, &captures);
                        let content_list =
                            self.push_scopes(&name_scopes_list, content_name.as_deref());
                        stack = stack.with_content_name_scopes_list(content_list);
                        if end.has_back_references {
                            stack =
                                stack.with_end_rule(end.resolve_back_references(line, &captures));
                        }
                        if !has_advanced && before_push.has_same_rule_as(&stack, self.line_id) {
                            // Grammar pushed the same rule without advancing.
                            stack = stack.pop().unwrap_or(stack);
                            tokens.produce(&stack, line_length);
                            return stack;
                        }
                    }
                    _ => {
                        let empty = Vec::new();
                        let rule_captures = match &rule.kind {
                            RuleKind::Match { captures, .. } => captures,
                            _ => &empty,
                        };
                        self.handle_captures(
                            line,
                            is_first_line,
                            &stack,
                            tokens,
                            rule_captures,
                            &captures,
                        );
                        tokens.produce(&stack, c0.end);
                        stack = stack.pop().unwrap_or(stack);
                        if !has_advanced {
                            // Grammar is not advancing, nor is it pushing/popping.
                            stack = stack.safe_pop();
                            tokens.produce(&stack, line_length);
                            return stack;
                        }
                    }
                }
            }
            if c0.end > line_pos {
                line_pos = c0.end;
                is_first_line = false;
            }
        }
    }

    /// Port of `_checkWhileConditions`.
    fn check_while_conditions(
        &self,
        line: &str,
        mut is_first_line: bool,
        mut line_pos: usize,
        mut stack: Rc<StateStack>,
        tokens: &mut LineTokens,
    ) -> (Rc<StateStack>, usize, i64, bool) {
        let mut anchor_position: i64 = if stack.begin_rule_captured_eol { 0 } else { -1 };
        let mut while_rules: Vec<Rc<StateStack>> = Vec::new();
        let mut node = if stack.is_while {
            Some(&stack)
        } else {
            stack.while_parent.as_ref()
        };
        while let Some(n) = node {
            while_rules.push(Rc::clone(n));
            node = n.while_parent.as_ref();
        }
        while let Some(frame) = while_rules.pop() {
            if self.should_stop() {
                break;
            }
            let scanner = self.grammar.scanner(
                frame.rule_id,
                ListKind::While,
                frame.end_rule.as_ref(),
                is_first_line,
                line_pos as i64 == anchor_position,
            );
            let found = self.find(&scanner, line, line_pos);
            if self.interrupted.get() {
                break;
            }
            match found {
                Some(m) => {
                    if scanner.rule_ids[m.index] != WHILE_RULE_ID {
                        stack = frame.pop().unwrap_or(frame);
                        break;
                    }
                    if let Some(&c0) = m.captures.first() {
                        tokens.produce(&frame, c0.start);
                        if let RuleKind::BeginWhile { while_captures, .. } =
                            &self.grammar.rule(frame.rule_id).kind
                        {
                            self.handle_captures(
                                line,
                                is_first_line,
                                &frame,
                                tokens,
                                while_captures,
                                &m.captures,
                            );
                        }
                        tokens.produce(&frame, c0.end);
                        anchor_position = c0.end as i64;
                        if c0.end > line_pos {
                            line_pos = c0.end;
                            is_first_line = false;
                        }
                    }
                }
                None => {
                    stack = frame.pop().unwrap_or(frame);
                    break;
                }
            }
        }
        (stack, line_pos, anchor_position, is_first_line)
    }

    fn match_rule_or_injections(
        &self,
        line: &str,
        is_first_line: bool,
        line_pos: usize,
        stack: &Rc<StateStack>,
        anchor_position: i64,
    ) -> Option<MatchResult> {
        let allow_g = line_pos as i64 == anchor_position;
        let scanner = self.grammar.scanner(
            stack.rule_id,
            ListKind::Patterns,
            stack.end_rule.as_ref(),
            is_first_line,
            allow_g,
        );
        let match_result = self.find(&scanner, line, line_pos).map(|m| MatchResult {
            rule_id: scanner.rule_ids[m.index],
            captures: m.captures,
        });
        if self.interrupted.get() {
            return None;
        }
        if self.grammar.injections.is_empty() {
            return match_result;
        }
        let injection = self.match_injections(line, is_first_line, line_pos, stack, allow_g);
        if self.interrupted.get() {
            return None;
        }
        let Some((injection, priority_match)) = injection else {
            return match_result;
        };
        let Some(match_result) = match_result else {
            return Some(injection);
        };
        let match_score = match_result.captures[0].start;
        let injection_score = injection.captures[0].start;
        if injection_score < match_score || (priority_match && injection_score == match_score) {
            return Some(injection);
        }
        Some(match_result)
    }

    fn match_injections(
        &self,
        line: &str,
        is_first_line: bool,
        line_pos: usize,
        stack: &StateStack,
        allow_g: bool,
    ) -> Option<(MatchResult, bool)> {
        let mut best: Option<(MatchResult, i32)> = None;
        let state = stack.content_name_scopes_list.injections.as_ref()?;
        for (injection, &applies) in self.grammar.injections.iter().zip(&state.applies) {
            if self.should_stop() {
                return None;
            }
            if !applies {
                continue;
            }
            let scanner = self.grammar.scanner(
                injection.rule_id,
                ListKind::Patterns,
                None,
                is_first_line,
                allow_g,
            );
            let Some(m) = self.find(&scanner, line, line_pos) else {
                continue;
            };
            let rating = m.captures[0].start;
            if best
                .as_ref()
                .is_some_and(|(b, _)| rating >= b.captures[0].start)
            {
                continue;
            }
            best = Some((
                MatchResult {
                    rule_id: scanner.rule_ids[m.index],
                    captures: m.captures,
                },
                injection.priority,
            ));
            if rating == line_pos {
                break;
            }
        }
        best.map(|(m, priority)| (m, priority == -1))
    }

    /// Port of `handleCaptures`.
    fn handle_captures(
        &self,
        line: &str,
        is_first_line: bool,
        stack: &Rc<StateStack>,
        tokens: &mut LineTokens,
        captures: &[(usize, RuleId)],
        capture_indices: &[CaptureIndex],
    ) {
        if captures.is_empty() {
            return;
        }
        let Some(first) = capture_indices.first() else {
            return;
        };
        let mut local_stack: Vec<(Rc<AttributedScopeStack>, usize)> = Vec::new();
        let max_end = first.end;
        for &(group, capture_rule_id) in captures {
            if self.should_stop() {
                break;
            }
            let Some(&capture) = capture_indices.get(group) else {
                break;
            };
            if capture.length == 0 {
                continue;
            }
            if capture.start > max_end {
                break;
            }
            while let Some((scopes, end)) = local_stack.last() {
                if *end > capture.start {
                    break;
                }
                tokens.produce_from_scopes(scopes, *end);
                local_stack.pop();
            }
            match local_stack.last() {
                Some((scopes, _)) => tokens.produce_from_scopes(scopes, capture.start),
                None => tokens.produce(stack, capture.start),
            }
            let capture_rule = self.grammar.rule(capture_rule_id);
            let RuleKind::Capture { retokenize_with } = capture_rule.kind else {
                continue;
            };
            if retokenize_with != 0 {
                let scope_name = capture_rule.get_name(Some(line), Some(capture_indices));
                let name_scopes_list =
                    self.push_scopes(&stack.content_name_scopes_list, scope_name.as_deref());
                let content_name = capture_rule.get_content_name(line, capture_indices);
                let content_list = self.push_scopes(&name_scopes_list, content_name.as_deref());
                let depth = self.capture_depth.get();
                if depth == MAX_CAPTURE_DEPTH {
                    tokens.produce_from_scopes(&content_list, capture.end);
                    continue;
                }
                let stack_clone = stack.push(
                    retokenize_with,
                    self.grammar.is_while(retokenize_with),
                    capture.start as i64,
                    -1,
                    self.line_id,
                    false,
                    None,
                    name_scopes_list,
                    content_list,
                );
                let sub = &line[..capture.end];
                self.capture_depth.set(depth + 1);
                self.tokenize_string(
                    sub,
                    is_first_line && capture.start == 0,
                    capture.start,
                    stack_clone,
                    tokens,
                    false,
                );
                self.capture_depth.set(depth);
                continue;
            }
            if let Some(name) = capture_rule.get_name(Some(line), Some(capture_indices)) {
                let base = match local_stack.last() {
                    Some((scopes, _)) => scopes.clone(),
                    None => stack.content_name_scopes_list.clone(),
                };
                let scopes = self.push_scopes(&base, Some(&name));
                local_stack.push((scopes, capture.end));
            }
        }
        while let Some((scopes, end)) = local_stack.pop() {
            tokens.produce_from_scopes(&scopes, end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanner_cache_retains_all_searches_until_the_next_line() {
        let injections: serde_json::Map<String, serde_json::Value> = (0..MAX_LINE_SCANNER_CACHES)
            .map(|i| {
                (
                    format!("source.example - unused.{i}"),
                    serde_json::json!({ "match": "z" }),
                )
            })
            .collect();
        let registration = serde_json::json!({
            "name": "example",
            "scopeName": "source.example",
            "patterns": [{ "match": "x" }],
            "injections": injections,
        });
        let mut highlighter = crate::Highlighter::new();
        highlighter
            .load_language_json(&registration.to_string())
            .unwrap();
        highlighter.load_theme_json(r#"{"name":"test"}"#).unwrap();
        let grammar = highlighter.grammar("example").unwrap();
        let theme = &highlighter.theme("test").unwrap().textmate;
        let mut scratch = LineScratch::default();

        let state = grammar.tokenize_line(&[theme], "x x", None, None, false, &mut scratch);
        assert_eq!(scratch.caches.get_mut().len(), MAX_LINE_SCANNER_CACHES + 1);

        // A zero deadline leaves the cache untouched by searches on the next line.
        grammar.tokenize_line(
            &[theme],
            "x",
            Some(&state),
            Some(std::time::Duration::ZERO),
            false,
            &mut scratch,
        );
        assert_eq!(scratch.caches.get_mut().capacity(), 0);
    }

    #[test]
    fn dynamic_end_scanners_stay_bounded_across_documents() {
        use crate::{HighlightOptions, Highlighter};

        let mut highlighter = Highlighter::new();
        highlighter
            .load_language_json(
                r#"{"name":"example","scopeName":"source.example","patterns":[
                    {"begin":"<<(\\w+)$","end":"^\\1$","name":"string"}
                ]}"#,
            )
            .unwrap();
        highlighter
            .load_theme_json(
                r##"{"name":"test","tokenColors":[
                    {"scope":"string","settings":{"foreground":"#FF0000"}}
                ]}"##,
            )
            .unwrap();
        let options = HighlightOptions::new("example", "test");
        let grammar = highlighter.grammar("example").unwrap();

        for i in 0..MAX_DYNAMIC_SCANNERS + 2 {
            let document = format!("cat <<LABEL_{i}\nhello\nLABEL_{i}\necho done");
            let result = highlighter.code_to_tokens(&document, &options).unwrap();
            assert_eq!(result.tokens[1][0].color.as_deref(), Some("#FF0000"));
            assert_eq!(result.tokens[3][0].content, "echo done");
            assert_ne!(result.tokens[3][0].color.as_deref(), Some("#FF0000"));
            assert!(grammar.dynamic_scanners.lock().unwrap().len() <= MAX_DYNAMIC_SCANNERS);
        }
    }

    #[test]
    fn sparse_captures_store_only_declared_groups() {
        use crate::{HighlightOptions, Highlighter};

        let mut highlighter = Highlighter::new();
        highlighter
            .load_language_json(
                r#"{"name":"example","scopeName":"source.example","patterns":[
                    {"match":"(a)(b)","captures":{"2":{"name":"keyword"},"32":{"name":"unused"}}}
                ]}"#,
            )
            .unwrap();
        highlighter
            .load_theme_json(
                r##"{"name":"test","tokenColors":[
                    {"scope":"keyword","settings":{"foreground":"#FF0000"}}
                ]}"##,
            )
            .unwrap();

        let grammar = highlighter.grammar("example").unwrap();
        let (patterns, _) = grammar.rule(grammar.root_id).patterns().unwrap();
        let RuleKind::Match { captures, .. } = &grammar.rule(patterns[0]).kind else {
            panic!("expected a match rule");
        };
        assert_eq!(captures.len(), 2);

        let options = HighlightOptions::new("example", "test");
        let result = highlighter.code_to_tokens("ab", &options).unwrap();
        assert_eq!(result.tokens[0][1].content, "b");
        assert_eq!(result.tokens[0][1].color.as_deref(), Some("#FF0000"));
    }

    #[test]
    fn token_types() {
        assert_eq!(standard_token_type("comment.line.js"), 1);
        assert_eq!(standard_token_type("string.quoted"), 2);
        assert_eq!(standard_token_type("meta.embedded.block"), 0);
        assert_eq!(standard_token_type("substring.x"), TOKEN_TYPE_NOT_SET);
        assert_eq!(standard_token_type("keyword"), TOKEN_TYPE_NOT_SET);
    }
}
