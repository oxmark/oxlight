//! The scanner of TextMate grammars, run by ferroni (Oniguruma in Rust).
//!
//! This mirrors the `OnigScanner` of `vscode-oniguruma`: a list of patterns is
//! searched from a start position, and the leftmost match wins. When several
//! patterns match at the same position, the first one in the list wins.
//! ferroni's [`ferroni::Scanner`] searches the whole list at once, behind a
//! DFA pre-filter, and reuses its results along a line like vscode-oniguruma.

use std::cell::{Cell, OnceCell};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Instant;

use ferroni::oniguruma::{OnigOptionType, ONIG_MISMATCH};
use ferroni::regexec::{onig_match_with_param, onig_new_match_param};
use ferroni::{RegexError, ScannerConfig, ScannerFindOptions, ScannerPatternCache, SearchOptions};

use crate::prefilter::{CharMask, Prefilter};

/// Start and end byte offsets of one capture group.
///
/// Groups that did not participate in the match have `start == end == 0`
/// and `length == 0`, which the tokenizer treats like an empty capture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CaptureIndex {
    pub start: usize,
    pub end: usize,
    pub length: usize,
}

/// A successful scan: the index of the matching pattern and its captures.
#[derive(Clone, Debug)]
pub(crate) struct ScanMatch {
    pub index: usize,
    pub captures: Vec<CaptureIndex>,
}

/// The search reached its deadline.
#[derive(Debug)]
pub(crate) struct ScanInterrupted;

/// Compiled patterns shared by the scanners of one grammar.
pub(crate) type PatternCache = Arc<Mutex<CompiledPatterns>>;

#[derive(Default)]
pub(crate) struct CompiledPatterns {
    scanner: ScannerPatternCache,
    /// The recursive patterns (see [`is_recursive`]), or `None` if invalid.
    recursive: HashMap<Box<str>, Option<ferroni::Regex>>,
}

impl CompiledPatterns {
    pub fn clear(&mut self) {
        self.scanner.clear();
        self.recursive.clear();
    }

    fn recursive(&mut self, pattern: &str) -> Option<ferroni::Regex> {
        if let Some(regex) = self.recursive.get(pattern) {
            return regex.clone();
        }
        let regex = ferroni::Regex::builder(pattern)
            .option(OnigOptionType::CAPTURE_GROUP)
            .build()
            .ok();
        self.recursive.insert(pattern.into(), regex.clone());
        regex
    }
}

/// The backtracks that the recursive patterns may spend on a line, in the
/// attempts that need more than [`MIN_RETRIES`]: about 6 ms.
///
/// Counting them needs no clock, so it also bounds the search on
/// wasm32-unknown-unknown.
const LINE_RETRIES: u64 = 300_000;

/// The backtracks that every attempt of a recursive pattern may spend.
const MIN_RETRIES: u64 = 100;

/// The backtracks a recursive pattern may spend on searching a whole line,
/// before it is tried position by position.
const SEARCH_RETRIES: u64 = 1_000;

/// Whether `pattern` calls one of its groups. The type names of the C# and
/// C++ grammars do, and backtrack exponentially on `a < b && c < d && ...`.
fn is_recursive(pattern: &str) -> bool {
    pattern.contains("\\g<")
}

/// `pattern` with each `\G` replaced by [`NEVER`], or `None` if it has none.
fn without_start_anchor(pattern: &str) -> Option<String> {
    let mut parts = pattern.split("\\G");
    let mut result = parts.next()?.to_owned();
    let mut found = false;
    for part in parts {
        // After an odd number of backslashes, this one is escaped.
        if (result.len() - result.trim_end_matches('\\').len()) % 2 == 1 {
            result += "\\G";
        } else {
            result += NEVER;
            found = true;
        }
        result += part;
    }
    found.then_some(result)
}

/// Whether recursive patterns may backtrack a lot on `line`: it repeats the
/// characters around which a type name can be read in several ways, or has a
/// long run of words, which each attempt reads up to its end.
///
/// This is a heuristic, as searching such lines apart is slower. Its limits
/// come from fuzzing the C#, C++, Apex, Razor and Markdown grammars.
fn is_ambiguous(line: &str) -> bool {
    /// The brackets of a kind: all, those now open, and the most at once.
    #[derive(Default)]
    struct Brackets {
        all: usize,
        open: usize,
        most: usize,
    }
    let mut brackets: [Brackets; 4] = Default::default();
    let (mut others, mut words, mut previous) = (0, 0, 0);
    for b in line.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | 128..) {
            words += 1;
            if words > 500 {
                return true;
            }
        } else {
            words = 0;
        }
        let kind = match b {
            b' ' => continue,
            b'<' | b'>' => 0,
            b'(' | b')' => 1,
            b'[' | b']' => 2,
            _ => 3,
        };
        match b {
            b'<' | b'(' | b'[' | b'{' => {
                let kind = &mut brackets[kind];
                kind.all += 1;
                kind.open += 1;
                kind.most = kind.most.max(kind.open);
            }
            // `=>` and `->` close nothing.
            b'>' if matches!(previous, b'=' | b'-') => {}
            b'>' | b')' | b']' | b'}' => {
                brackets[kind].open = brackets[kind].open.saturating_sub(1);
            }
            b'.' | b'&' | b'*' => others += 1,
            // Only empty items count: `[,,]` is a C# type, unlike `f(a, b)`.
            b',' if previous == b',' => others += 1,
            _ => {}
        }
        previous = b;
    }
    // Pairs only add up in a bracket that stays open: `a < b<c> d<e> ...`.
    let brackets = brackets
        .iter()
        .map(|k| if k.open > 0 { k.all } else { k.most });
    others + brackets.sum::<usize>() > 10
}

/// What the searches of a line need to know about it.
pub(crate) struct LineInfo<'a> {
    text: &'a str,
    /// Identifies the line in the search caches, unique in the process:
    /// pooled ferroni scanners move between documents and reuse the results
    /// of earlier searches of the text with the same id.
    id: u64,
    chars: CharMask,
    /// The result of [`is_ambiguous`], once a scanner needs it.
    ambiguous: OnceCell<bool>,
    /// The backtracks counted against [`LINE_RETRIES`].
    spent: Cell<u64>,
}

impl<'a> LineInfo<'a> {
    pub fn new(line: &'a str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            chars: CharMask::of(line),
            text: line,
            ambiguous: OnceCell::new(),
            spent: Cell::new(0),
        }
    }

    /// Whether recursive patterns may backtrack a lot on the line.
    fn is_ambiguous(&self) -> bool {
        *self.ambiguous.get_or_init(|| is_ambiguous(self.text))
    }
}

/// A recursive pattern of a scanner.
///
/// On an [ambiguous](is_ambiguous) line, it is searched apart from the
/// others, within [`LINE_RETRIES`]: a ferroni scanner only has process-wide
/// limits, and turns its DFA pre-filter off when they change.
struct RecursivePattern {
    index: usize,
    filter: Option<Prefilter>,
    regex: ferroni::Regex,
    /// The pattern with `\G`, which only matches where the search starts.
    /// It never matches in `regex`.
    anchored: Option<ferroni::Regex>,
}

/// What is known of the matches of a [`RecursivePattern`] in a line: none
/// starts in `from..until`, and `found` starts at `until`.
#[derive(Default)]
struct RecursiveSearch {
    line: u64,
    from: usize,
    until: usize,
    found: Option<ScanMatch>,
    /// A search of the line went over [`SEARCH_RETRIES`].
    costly: bool,
}

impl RecursivePattern {
    fn may_match(&self, line: &LineInfo<'_>) -> bool {
        self.filter.as_ref().is_none_or(|f| f.may_match(line.chars))
    }

    /// The first match in `text` from `start`. Matches from `bound` lose to
    /// one of another pattern, and may be left out.
    fn find(
        &self,
        text: &str,
        start: usize,
        bound: Option<usize>,
        line: &LineInfo<'_>,
        last: &mut RecursiveSearch,
    ) -> Option<ScanMatch> {
        if !self.may_match(line) {
            return None;
        }
        if let Some(regex) = &self.anchored {
            if matches_at(regex, text, start, line) {
                return self.search(regex, text, start, 0).ok().flatten();
            }
        }
        let known = last.from..=last.until;
        if last.line != line.id || !known.contains(&start) {
            *last = RecursiveSearch {
                line: line.id,
                from: start,
                until: start,
                found: None,
                costly: last.costly && last.line == line.id,
            };
        }
        let bound = bound.unwrap_or(usize::MAX).min(text.len() + 1);
        if last.found.is_none() && last.until < bound && !last.costly {
            match self.search(&self.regex, text, last.until, SEARCH_RETRIES) {
                Ok(found) => {
                    last.until = found.as_ref().map_or(usize::MAX, |m| m.captures[0].start);
                    last.found = found;
                }
                Err(_) => last.costly = true,
            }
        }
        // Each attempt may read the whole line, so make only the useful
        // ones: a ferroni search cannot end its attempts before the text.
        while last.found.is_none() && last.until < bound {
            if matches_at(&self.regex, text, last.until, line) {
                last.found = self.search(&self.regex, text, last.until, 0).ok().flatten();
            }
            if last.found.is_none() {
                let next = text[last.until..].chars().next();
                last.until += next.map_or(1, char::len_utf8);
            }
        }
        last.found.clone()
    }

    /// Searches `text` from `start`, within `retries` backtracks if not 0.
    fn search(
        &self,
        regex: &ferroni::Regex,
        text: &str,
        start: usize,
        retries: u64,
    ) -> Result<Option<ScanMatch>, RegexError> {
        let options = SearchOptions::new().retry_limit_in_search(retries);
        let groups = regex.captures_at_with(text, start, options)?;
        Ok(groups.map(|groups| ScanMatch {
            index: self.index,
            captures: (0..groups.len())
                .map(|i| {
                    groups
                        .get(i)
                        .map_or_else(CaptureIndex::default, |m| CaptureIndex {
                            start: m.start(),
                            end: m.end(),
                            length: m.end() - m.start(),
                        })
                })
                .collect(),
        }))
    }
}

/// Whether `regex` matches at `position`. An attempt over its limit does
/// not: nearly all of those would fail after more backtracks.
///
/// The limit is a quarter of what is left of [`LINE_RETRIES`]: a line may have
/// a few long attempts, and shorter ones up to its end.
fn matches_at(regex: &ferroni::Regex, text: &str, position: usize, line: &LineInfo<'_>) -> bool {
    let most = (LINE_RETRIES.saturating_sub(line.spent.get()) / 4).max(MIN_RETRIES);
    let mut limits = onig_new_match_param();
    // ferroni does not tell how many backtracks an attempt took: raise its
    // limit step by step, and count the limits.
    limits.retry_limit_in_match = MIN_RETRIES;
    loop {
        let (result, _) = onig_match_with_param(
            regex.as_raw(),
            text.as_bytes(),
            text.len(),
            position,
            None,
            OnigOptionType::NONE,
            &limits,
        );
        if limits.retry_limit_in_match > MIN_RETRIES {
            let spent = line.spent.get() + limits.retry_limit_in_match;
            line.spent.set(spent);
        }
        if result >= ONIG_MISMATCH {
            return result >= 0;
        }
        if limits.retry_limit_in_match == most {
            return false;
        }
        limits.retry_limit_in_match = (limits.retry_limit_in_match * 4).min(most);
    }
}

/// A list of patterns.
///
/// A ferroni scanner keeps search state, so each search needs one for
/// itself. They are kept in a pool: a [`ScanCache`] takes one on its first
/// search and [`Scanner::release`] gives it back, so concurrent documents
/// each use their own.
pub(crate) struct Scanner {
    patterns: Box<[Box<str>]>,
    /// The characters each pattern needs, when every pattern has a
    /// prefilter: a line that none of them may match is not searched.
    filters: Option<Box<[Prefilter]>>,
    /// The text of a scanner whose only pattern is a plain string.
    literal: Option<Box<str>>,
    cache: PatternCache,
    pool: Mutex<Vec<ferroni::Scanner>>,
    /// Like `pool`, for scanners where the recursive patterns never match.
    limited_pool: Mutex<Vec<ferroni::Scanner>>,
    /// Whether some patterns are [recursive](is_recursive).
    has_recursive: bool,
    /// These patterns, compiled on the first search that limits them.
    recursive: OnceLock<Box<[RecursivePattern]>>,
}

/// The search state of a scanner on one document: a ferroni scanner taken
/// from its pool, and the last searches of the recursive patterns.
#[derive(Default)]
pub(crate) struct ScanCache {
    scanner: Option<ferroni::Scanner>,
    limited_scanner: Option<ferroni::Scanner>,
    recursive: Vec<RecursiveSearch>,
}

impl Scanner {
    /// Prepares `patterns`, which compile on the first search. A pattern
    /// that Oniguruma syntax rejects never matches.
    // GUESS: vscode-oniguruma throws on an invalid pattern, which makes Shiki
    // fail for the whole document. Skipping the pattern is more forgiving.
    pub fn new<S: AsRef<str>>(patterns: &[S], cache: &PatternCache) -> Self {
        let filters: Option<Box<[Prefilter]>> = patterns
            .iter()
            .map(|p| Prefilter::new(p.as_ref()))
            .collect();
        let literal = match filters.as_deref() {
            Some([filter]) => filter.literal().map(Box::from),
            _ => None,
        };
        Self {
            literal,
            patterns: patterns.iter().map(|p| p.as_ref().into()).collect(),
            filters,
            cache: cache.clone(),
            pool: Mutex::default(),
            limited_pool: Mutex::default(),
            has_recursive: patterns.iter().any(|p| is_recursive(p.as_ref())),
            recursive: OnceLock::new(),
        }
    }

    fn recursive(&self) -> &[RecursivePattern] {
        self.recursive.get_or_init(|| {
            let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            self.patterns
                .iter()
                .enumerate()
                .filter(|(_, pattern)| is_recursive(pattern))
                .filter_map(|(index, pattern)| {
                    let regex = cache.recursive(pattern)?;
                    let (regex, anchored) = match without_start_anchor(pattern) {
                        Some(pattern) => (cache.recursive(&pattern)?, Some(regex)),
                        None => (regex, None),
                    };
                    Some(RecursivePattern {
                        index,
                        filter: Prefilter::new(pattern),
                        regex,
                        anchored,
                    })
                })
                .collect()
        })
    }

    fn take(&self, limited: bool) -> ferroni::Scanner {
        let pool = if limited {
            &self.limited_pool
        } else {
            &self.pool
        };
        if let Some(scanner) = pool.lock().unwrap_or_else(PoisonError::into_inner).pop() {
            return scanner;
        }
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let cache = &mut cache.scanner;
        let config = ScannerConfig::default();
        let refs: Vec<&str> = self
            .patterns
            .iter()
            .map(|p| if limited && is_recursive(p) { NEVER } else { p })
            .collect();
        match ferroni::Scanner::with_pattern_cache(&refs, &config, cache) {
            Ok(scanner) => scanner,
            Err(_) => {
                // Replace each invalid pattern with one that never matches,
                // keeping the indices of the others.
                let valid: Vec<&str> = refs
                    .iter()
                    .map(|&p| {
                        if ferroni::Scanner::with_pattern_cache(&[p], &config, cache).is_ok() {
                            p
                        } else {
                            NEVER
                        }
                    })
                    .collect();
                ferroni::Scanner::with_pattern_cache(&valid, &config, cache)
                    .expect("valid patterns compile")
            }
        }
    }

    /// Gives the ferroni scanner of `cache`, taken from this scanner's pool,
    /// back to the pool.
    pub fn release(&self, cache: &mut ScanCache) {
        for (scanner, pool) in [
            (cache.scanner.take(), &self.pool),
            (cache.limited_scanner.take(), &self.limited_pool),
        ] {
            if let Some(scanner) = scanner {
                pool.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(scanner);
            }
        }
    }

    /// Finds the leftmost match of any pattern in `text`, starting at byte `start`.
    #[cfg(test)]
    pub fn find_next_match(&self, text: &str, start: usize) -> Option<ScanMatch> {
        let mut cache = ScanCache::default();
        let found = self
            .find_next_match_cached(text, start, &LineInfo::new(text), &mut cache, None)
            .unwrap();
        self.release(&mut cache);
        found
    }

    /// Like `find_next_match`, reusing the results of previous searches of
    /// the same line. `line` describes the whole line: `text` is the line or
    /// a prefix of it, and each prefix needs a cache of its own.
    pub fn find_next_match_cached(
        &self,
        text: &str,
        start: usize,
        line: &LineInfo<'_>,
        cache: &mut ScanCache,
        deadline: Option<Instant>,
    ) -> Result<Option<ScanMatch>, ScanInterrupted> {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(ScanInterrupted);
        }
        if let Some(filters) = &self.filters {
            if !filters.iter().any(|f| f.may_match(line.chars)) {
                return Ok(None);
            }
        }
        if let Some(literal) = &self.literal {
            return Ok(text[start..].find(&**literal).map(|i| ScanMatch {
                index: 0,
                captures: vec![CaptureIndex {
                    start: start + i,
                    end: start + i + literal.len(),
                    length: literal.len(),
                }],
            }));
        }
        let recursive = if self.has_recursive && line.is_ambiguous() {
            self.recursive()
        } else {
            &[]
        };
        let limited = recursive.iter().any(|p| p.may_match(line));
        let scanner = if limited {
            &mut cache.limited_scanner
        } else {
            &mut cache.scanner
        }
        .get_or_insert_with(|| self.take(limited));
        let found = scanner.find_next_match_with_id(text, line.id, start, ScannerFindOptions::NONE);
        let mut best = found.map(|m| ScanMatch {
            index: m.index,
            captures: m
                .captures()
                .iter()
                .map(|c| CaptureIndex {
                    start: c.start,
                    end: c.end,
                    length: c.length,
                })
                .collect(),
        });
        if limited {
            cache
                .recursive
                .resize_with(recursive.len(), Default::default);
            for (pattern, last) in recursive.iter().zip(&mut cache.recursive) {
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    return Err(ScanInterrupted);
                }
                let rank = |m: &ScanMatch| (m.captures[0].start, m.index);
                // At the start of the best match, the first pattern wins.
                let bound = best
                    .as_ref()
                    .map(|b| b.captures[0].start + usize::from(pattern.index < b.index));
                if bound.is_some_and(|bound| bound <= start) {
                    break;
                }
                if let Some(m) = pattern.find(text, start, bound, line, last) {
                    if best.as_ref().is_none_or(|b| rank(&m) < rank(b)) {
                        best = Some(m);
                    }
                }
            }
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(ScanInterrupted);
        }
        Ok(best)
    }
}

/// A pattern that never matches. ferroni's DFA pre-filter covers it, unlike
/// `(?!)`, which is tried at each position.
const NEVER: &str = "[^\\s\\S]";

#[cfg(test)]
mod tests {
    use super::*;

    fn scanner(patterns: &[&str]) -> Scanner {
        Scanner::new(patterns, &PatternCache::default())
    }

    #[test]
    fn leftmost_then_first_pattern_wins() {
        let scanner = scanner(&["b", "a", "ab"]);
        let m = scanner.find_next_match("xxab", 0).unwrap();
        assert_eq!(m.index, 1);
        assert_eq!(
            m.captures[0],
            CaptureIndex {
                start: 2,
                end: 3,
                length: 1
            }
        );
    }

    #[test]
    fn g_anchor_matches_at_search_start() {
        let scanner = scanner(&["\\Gb"]);
        assert!(scanner.find_next_match("ab", 1).is_some());
        assert!(scanner.find_next_match("ab", 0).is_none());
    }

    #[test]
    fn cached_searches_are_isolated_by_text_and_keep_capture_positions() {
        let scanner = scanner(&["(a)?b", "c"]);
        let mut cache = ScanCache::default();
        let (first_line, second_line) = (LineInfo::new("xab"), LineInfo::new("cbx"));
        let first = scanner
            .find_next_match_cached("xab", 0, &first_line, &mut cache, None)
            .unwrap()
            .unwrap();
        let reused = scanner
            .find_next_match_cached("xab", 1, &first_line, &mut cache, None)
            .unwrap()
            .unwrap();
        assert_eq!(first.captures, reused.captures);
        assert_eq!(first.captures[1].start, 1);
        assert_eq!(first.captures[1].end, 2);

        let next = scanner
            .find_next_match_cached("cbx", 0, &second_line, &mut cache, None)
            .unwrap()
            .unwrap();
        assert_eq!(next.index, 1);
        assert_eq!(next.captures[0].start, 0);
        let later = scanner
            .find_next_match_cached("cbx", 1, &second_line, &mut cache, None)
            .unwrap()
            .unwrap();
        assert_eq!(later.index, 0);
        assert_eq!(later.captures[0].start, 1);
        assert_eq!(later.captures[1], CaptureIndex::default());
    }

    #[test]
    fn released_caches_return_their_scanner_to_the_pool() {
        let scanner = scanner(&["a+"]);
        let mut first = ScanCache::default();
        let mut second = ScanCache::default();
        let line = LineInfo::new("a");
        scanner
            .find_next_match_cached("a", 0, &line, &mut first, None)
            .unwrap();
        scanner
            .find_next_match_cached("a", 0, &line, &mut second, None)
            .unwrap();
        scanner.release(&mut first);
        scanner.release(&mut second);
        assert_eq!(scanner.pool.lock().unwrap().len(), 2);
        assert!(scanner.find_next_match("a", 0).is_some());
        assert_eq!(scanner.pool.lock().unwrap().len(), 2);
    }

    #[test]
    fn expired_line_deadline_interrupts_a_scanner() {
        let scanner = scanner(&["x"]);
        let result = scanner.find_next_match_cached(
            "x",
            0,
            &LineInfo::new("x"),
            &mut ScanCache::default(),
            Some(Instant::now()),
        );
        assert!(result.is_err());
    }

    #[test]
    fn lines_without_the_needed_characters_are_not_searched() {
        // A plain string, a pattern needing `;`, and one needing `(`.
        let filtered = scanner(&["=>", "a;", "\\w+\\("]);
        let m = filtered.find_next_match("x => a;", 1).unwrap();
        assert_eq!((m.index, m.captures.len()), (0, 1));
        assert_eq!(filtered.find_next_match("x => a;", 3).unwrap().index, 1);
        assert!(filtered.find_next_match("x = a", 0).is_none());
        assert_eq!(filtered.find_next_match("f(", 0).unwrap().index, 2);
        // A plain string is searched without ferroni.
        let literal = scanner(&["=>"]);
        let m = literal.find_next_match("a => b => c", 3).unwrap();
        assert_eq!((m.index, m.captures[0].start, m.captures.len()), (0, 7, 1));
        assert!(literal.find_next_match("x = a", 0).is_none());
        assert!(literal.pool.lock().unwrap().is_empty());
    }

    #[test]
    fn limited_recursive_patterns_rank_like_the_others() {
        let scanner = scanner(&[
            "b\\(",
            "(?<p>\\((?:\\g<p>|a)*\\))",
            "\\(",
            "\\G(?<q>a\\g<q>?)c",
        ]);
        // The dots make the second text ambiguous, and match nothing.
        for text in ["b((a)) aac", "b((a)) aac............."] {
            let line = LineInfo::new(text);
            assert_eq!(line.is_ambiguous(), text.contains('.'));
            let mut cache = ScanCache::default();
            // Ascending and repeated starts reuse earlier searches.
            let found: Vec<_> = [0, 1, 1, 2, 3, 6, 7, 8]
                .map(|start| {
                    scanner
                        .find_next_match_cached(text, start, &line, &mut cache, None)
                        .unwrap()
                        .map(|m| (m.index, m.captures[0].start, m.captures[0].end))
                })
                .into();
            assert_eq!(
                found,
                [
                    Some((0, 0, 2)),
                    Some((1, 1, 6)),
                    Some((1, 1, 6)),
                    Some((1, 2, 5)),
                    None,
                    None,
                    Some((3, 7, 10)),
                    Some((3, 8, 10)),
                ],
                "{text}"
            );
        }
    }

    #[test]
    fn recursive_pattern_over_the_limit_leaves_the_others() {
        let scanner = scanner(&["(?<e>(?:\\(a*|\\g<e>)+)+!", "z"]);
        let text = "(a".repeat(40) + "z";
        assert_eq!(scanner.find_next_match(&text, 0).unwrap().index, 1);
    }

    #[test]
    fn costly_recursive_pattern_is_searched_up_to_the_best_match() {
        // Each `(` reads the rest of the line, and only the last one closes.
        let scanner = scanner(&["é", "(?<p>\\((?:[^()]|\\g<p>)*\\))", "\\("]);
        let text = "(é".repeat(500) + ")";
        let line = LineInfo::new(&text);
        let mut cache = ScanCache::default();
        let mut start = 0;
        let mut found = Vec::new();
        while let Some(m) = scanner
            .find_next_match_cached(&text, start, &line, &mut cache, None)
            .unwrap()
        {
            start = m.captures[0].end;
            found.push(m.index);
        }
        assert!(cache.recursive[0].costly);
        assert_eq!(found, [[2, 0].repeat(499), vec![1]].concat());
    }

    #[test]
    fn recursive_pattern_over_the_limit_still_matches_later() {
        let scanner = scanner(&["(?<e>(?:\\((?:a|\\g<e>)*)+)+!"]);
        let text = "(a".repeat(40) + " (!";
        let line = LineInfo::new(&text);
        let m = scanner
            .find_next_match_cached(&text, 0, &line, &mut ScanCache::default(), None)
            .unwrap()
            .unwrap();
        assert_eq!(m.captures[0].start, 81);
        let spent = line.spent.get();
        assert!((MIN_RETRIES..2 * LINE_RETRIES).contains(&spent), "{spent}");
    }

    #[test]
    fn only_the_start_anchor_is_replaced() {
        assert_eq!(
            without_start_anchor("(?:^|\\G)a"),
            Some(format!("(?:^|{NEVER})a"))
        );
        assert_eq!(
            without_start_anchor("\\\\\\G"),
            Some(format!("\\\\{NEVER}"))
        );
        assert_eq!(without_start_anchor("\\\\G"), None);
        assert_eq!(without_start_anchor("G"), None);
    }

    #[test]
    fn lines_with_many_open_brackets_or_words_are_ambiguous() {
        for (part, ambiguous) in [
            ("a < b && ", true),
            ("{[(", true),
            ("a, < List<int> ", true),
            ("[,,", true),
            ("enum ", true),
            ("foo(a[1], b{2}); ", false),
            ("Dictionary<string, List<int>> a => b; ", false),
        ] {
            assert_eq!(
                LineInfo::new(&part.repeat(120)).is_ambiguous(),
                ambiguous,
                "{part}"
            );
        }
        assert!(!LineInfo::new("if (a < b && c < d) {").is_ambiguous());
    }

    #[test]
    fn invalid_pattern_never_matches() {
        let scanner = scanner(&["(", "a"]);
        assert_eq!(scanner.find_next_match("a", 0).unwrap().index, 1);
    }
}
