//! The scanner of TextMate grammars, run by ferroni (Oniguruma in Rust).
//!
//! This mirrors the `OnigScanner` of `vscode-oniguruma`: a list of patterns is
//! searched from a start position, and the leftmost match wins. When several
//! patterns match at the same position, the first one in the list wins.
//! ferroni's [`ferroni::Scanner`] searches the whole list at once, behind a
//! DFA pre-filter, and reuses its results along a line like vscode-oniguruma.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use ferroni::{ScannerConfig, ScannerFindOptions, ScannerPatternCache};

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
#[derive(Debug)]
pub(crate) struct ScanMatch {
    pub index: usize,
    pub captures: Vec<CaptureIndex>,
}

/// The search reached its deadline.
#[derive(Debug)]
pub(crate) struct ScanInterrupted;

/// Compiled patterns shared by the scanners of one grammar.
pub(crate) type PatternCache = Arc<Mutex<ScannerPatternCache>>;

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
}

/// The search state of a scanner on one document: a ferroni scanner taken
/// from its pool.
#[derive(Default)]
pub(crate) struct ScanCache {
    scanner: Option<ferroni::Scanner>,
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
            pool: Mutex::new(Vec::new()),
        }
    }

    fn take(&self) -> ferroni::Scanner {
        if let Some(scanner) = self
            .pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop()
        {
            return scanner;
        }
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let config = ScannerConfig::default();
        let refs: Vec<&str> = self.patterns.iter().map(|p| &**p).collect();
        match ferroni::Scanner::with_pattern_cache(&refs, &config, &mut cache) {
            Ok(scanner) => scanner,
            Err(_) => {
                // Replace each invalid pattern with one that never matches,
                // keeping the indices of the others.
                let valid: Vec<&str> = refs
                    .iter()
                    .map(|&p| {
                        if ferroni::Scanner::with_pattern_cache(&[p], &config, &mut cache).is_ok() {
                            p
                        } else {
                            NEVER
                        }
                    })
                    .collect();
                ferroni::Scanner::with_pattern_cache(&valid, &config, &mut cache)
                    .expect("valid patterns compile")
            }
        }
    }

    /// Gives the ferroni scanner of `cache`, taken from this scanner's pool,
    /// back to the pool.
    pub fn release(&self, cache: &mut ScanCache) {
        if let Some(scanner) = cache.scanner.take() {
            self.pool
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(scanner);
        }
    }

    /// Finds the leftmost match of any pattern in `text`, starting at byte `start`.
    #[cfg(test)]
    pub fn find_next_match(&self, text: &str, start: usize) -> Option<ScanMatch> {
        let mut cache = ScanCache::default();
        let found = self
            .find_next_match_cached(
                text,
                start,
                CharMask::of(text),
                &mut cache,
                next_text_id(),
                None,
            )
            .unwrap();
        self.release(&mut cache);
        found
    }

    /// Like `find_next_match`, reusing the results of previous searches of
    /// the same text. `text_id` must identify `text`: two different texts
    /// searched with one cache must never share an id (see [`next_text_id`]).
    ///
    /// `chars` must contain every character of `text`, and may contain more:
    /// the mask of a whole line serves for its prefixes.
    pub fn find_next_match_cached(
        &self,
        text: &str,
        start: usize,
        chars: CharMask,
        cache: &mut ScanCache,
        text_id: u64,
        deadline: Option<Instant>,
    ) -> Result<Option<ScanMatch>, ScanInterrupted> {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(ScanInterrupted);
        }
        if let Some(filters) = &self.filters {
            if !filters.iter().any(|f| f.may_match(chars)) {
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
        let scanner = cache.scanner.get_or_insert_with(|| self.take());
        let found = scanner.find_next_match_with_id(text, text_id, start, ScannerFindOptions::NONE);
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(ScanInterrupted);
        }
        Ok(found.map(|m| ScanMatch {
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
        }))
    }
}

/// A pattern that never matches.
const NEVER: &str = "(?!)";

/// A fresh id for a text searched by scanners, unique in the process.
///
/// ferroni scanners reuse the results of earlier searches of the text with
/// the same id, and pooled scanners move between documents, so ids are
/// never reused.
pub(crate) fn next_text_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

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
        let (first_id, second_id) = (next_text_id(), next_text_id());
        let first = scanner
            .find_next_match_cached("xab", 0, CharMask::of("xab"), &mut cache, first_id, None)
            .unwrap()
            .unwrap();
        let reused = scanner
            .find_next_match_cached("xab", 1, CharMask::of("xab"), &mut cache, first_id, None)
            .unwrap()
            .unwrap();
        assert_eq!(first.captures, reused.captures);
        assert_eq!(first.captures[1].start, 1);
        assert_eq!(first.captures[1].end, 2);

        let next = scanner
            .find_next_match_cached("cbx", 0, CharMask::of("cbx"), &mut cache, second_id, None)
            .unwrap()
            .unwrap();
        assert_eq!(next.index, 1);
        assert_eq!(next.captures[0].start, 0);
        let later = scanner
            .find_next_match_cached("cbx", 1, CharMask::of("cbx"), &mut cache, second_id, None)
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
        let id = next_text_id();
        scanner
            .find_next_match_cached("a", 0, CharMask::of("a"), &mut first, id, None)
            .unwrap();
        scanner
            .find_next_match_cached("a", 0, CharMask::of("a"), &mut second, id, None)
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
            CharMask::of("x"),
            &mut ScanCache::default(),
            next_text_id(),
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
    fn invalid_pattern_never_matches() {
        let scanner = scanner(&["(", "a"]);
        assert_eq!(scanner.find_next_match("a", 0).unwrap().index, 1);
    }
}
