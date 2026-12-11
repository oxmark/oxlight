//! Oniguruma scanner, the regex engine used by TextMate grammars.
//!
//! This mirrors the `OnigScanner` of `vscode-oniguruma`: a list of patterns is
//! searched from a start position, and the leftmost match wins. When several
//! patterns match at the same position, the first one in the list wins.

use std::time::Instant;

use crate::onig::{Regex, Region, StackCache, OPTION_CAPTURE_GROUP};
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

/// The search reached its deadline or Oniguruma reported an error.
#[derive(Debug)]
pub(crate) struct ScanInterrupted;

/// A compiled list of patterns.
pub(crate) struct Scanner {
    patterns: Vec<Option<Pattern>>,
}

struct Pattern {
    regex: Regex,
    /// Whether the pattern uses `\G`, whose result depends on the start position.
    has_g_anchor: bool,
    /// Characters that every match needs, to skip lines without them.
    prefilter: Option<Prefilter>,
}

/// Results of previous searches of a scanner on one line or capture prefix.
///
/// Like vscode-oniguruma, a pattern searched from `from` with a match at `m`
/// gives the same match for any start in `from..=m`, and a pattern without a
/// match from `from` has none from any later start. Patterns using `\G` are
/// not cached.
#[derive(Default)]
pub(crate) struct ScanCache {
    entries: Vec<CachedSearch>,
    region: Region,
    /// Oniguruma's match stack, reused by every search of the document.
    stack: StackCache,
}

struct CachedSearch {
    line_id: usize,
    from: usize,
    position: usize,
    captures: Vec<CaptureIndex>,
}

// A byte offset in a Rust string is always smaller than this sentinel.
const NO_MATCH: usize = usize::MAX;

impl Default for CachedSearch {
    fn default() -> Self {
        Self {
            line_id: 0,
            from: 0,
            position: NO_MATCH,
            captures: Vec::new(),
        }
    }
}

impl Scanner {
    /// Compiles `patterns`. A pattern that Oniguruma rejects never matches.
    // GUESS: vscode-oniguruma throws on an invalid pattern, which makes Shiki
    // fail for the whole document. Skipping the pattern is more forgiving.
    pub fn new<S: AsRef<str>>(patterns: &[S]) -> Self {
        let patterns = patterns
            .iter()
            .map(|p| {
                let source = p.as_ref();
                Regex::new(source, OPTION_CAPTURE_GROUP).map(|regex| Pattern {
                    regex,
                    has_g_anchor: uses_g_anchor(source),
                    prefilter: Prefilter::new(source),
                })
            })
            .collect();
        Self { patterns }
    }

    /// Finds the leftmost match of any pattern in `text`, starting at byte `start`.
    #[cfg(test)]
    pub fn find_next_match(&self, text: &str, start: usize) -> Option<ScanMatch> {
        self.find_next_match_cached(
            text,
            start,
            CharMask::of(text),
            &mut ScanCache::default(),
            1,
            None,
        )
        .unwrap()
    }

    /// Like `find_next_match`, reusing the results of previous searches on the same `text`.
    ///
    /// `chars` must contain every character of `text`, and may contain more:
    /// the mask of a whole line serves for its prefixes.
    pub fn find_next_match_cached(
        &self,
        text: &str,
        start: usize,
        chars: CharMask,
        cache: &mut ScanCache,
        line_id: usize,
        deadline: Option<Instant>,
    ) -> Result<Option<ScanMatch>, ScanInterrupted> {
        if cache.entries.len() != self.patterns.len() {
            cache
                .entries
                .resize_with(self.patterns.len(), CachedSearch::default);
        }
        let mut best_position = NO_MATCH;
        let mut best_index = 0;
        for (index, (pattern, entry)) in self.patterns.iter().zip(&mut cache.entries).enumerate() {
            let Some(pattern) = pattern else { continue };
            let reuse = !pattern.has_g_anchor
                && entry.line_id == line_id
                && entry.from <= start
                && entry.position >= start;
            if !reuse {
                let filter = pattern.prefilter.as_ref();
                if filter.is_some_and(|f| !f.may_match(chars)) {
                    // The line lacks characters that every match needs.
                    entry.position = NO_MATCH;
                } else if let Some(literal) = filter.and_then(Prefilter::literal) {
                    entry.position = text[start..].find(literal).map_or(NO_MATCH, |i| start + i);
                    if entry.position != NO_MATCH {
                        entry.captures.clear();
                        entry.captures.push(CaptureIndex {
                            start: entry.position,
                            end: entry.position + literal.len(),
                            length: literal.len(),
                        });
                    }
                } else {
                    if deadline.is_some_and(|d| Instant::now() >= d) {
                        return Err(ScanInterrupted);
                    }
                    entry.position = pattern
                        .regex
                        .search(text, start, &mut cache.region, &mut cache.stack)
                        .ok_or(ScanInterrupted)?
                        .unwrap_or(NO_MATCH);
                    if entry.position != NO_MATCH {
                        entry.captures.clear();
                        entry.captures.extend((0..cache.region.len()).map(|i| {
                            cache
                                .region
                                .pos(i)
                                .map_or_else(CaptureIndex::default, |(s, e)| CaptureIndex {
                                    start: s,
                                    end: e,
                                    length: e - s,
                                })
                        }));
                    }
                }
                entry.line_id = line_id;
                entry.from = start;
            }
            if entry.position < best_position {
                best_position = entry.position;
                best_index = index;
                if best_position == start {
                    break;
                }
            }
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(ScanInterrupted);
        }
        Ok((best_position != NO_MATCH).then(|| ScanMatch {
            index: best_index,
            captures: cache.entries[best_index].captures.clone(),
        }))
    }
}

/// Whether a pattern contains a `\G` escape.
fn uses_g_anchor(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'\\' {
            if bytes[i + 1] == b'G' {
                return true;
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leftmost_then_first_pattern_wins() {
        let scanner = Scanner::new(&["b", "a", "ab"]);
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
        let scanner = Scanner::new(&["\\Gb"]);
        assert!(scanner.find_next_match("ab", 1).is_some());
        assert!(scanner.find_next_match("ab", 0).is_none());
    }

    #[test]
    fn cached_searches_are_isolated_by_line_and_keep_capture_positions() {
        let scanner = Scanner::new(&["(a)?b", "c"]);
        let mut cache = ScanCache::default();
        let first = scanner
            .find_next_match_cached("xab", 0, CharMask::of("xab"), &mut cache, 1, None)
            .unwrap()
            .unwrap();
        let reused = scanner
            .find_next_match_cached("xab", 1, CharMask::of("xab"), &mut cache, 1, None)
            .unwrap()
            .unwrap();
        assert_eq!(first.captures, reused.captures);
        assert_eq!(first.captures[1].start, 1);
        assert_eq!(first.captures[1].end, 2);

        let next = scanner
            .find_next_match_cached("cbx", 0, CharMask::of("cbx"), &mut cache, 2, None)
            .unwrap()
            .unwrap();
        assert_eq!(next.index, 1);
        assert_eq!(next.captures[0].start, 0);
        let later = scanner
            .find_next_match_cached("cbx", 1, CharMask::of("cbx"), &mut cache, 2, None)
            .unwrap()
            .unwrap();
        assert_eq!(later.index, 0);
        assert_eq!(later.captures[0].start, 1);
        assert_eq!(later.captures[1], CaptureIndex::default());
    }

    #[test]
    fn expired_line_deadline_interrupts_a_scanner() {
        let scanner = Scanner::new(&["x"]);
        let result = scanner.find_next_match_cached(
            "x",
            0,
            CharMask::of("x"),
            &mut ScanCache::default(),
            1,
            Some(Instant::now()),
        );
        assert!(result.is_err());
    }

    #[test]
    fn prefiltered_patterns_match_like_oniguruma() {
        // A plain string, a pattern needing `;`, and one needing `(`.
        let scanner = Scanner::new(&["=>", "a;", "\\w+\\("]);
        let m = scanner.find_next_match("x => a;", 1).unwrap();
        assert_eq!((m.index, m.captures.len()), (0, 1));
        assert_eq!(
            m.captures[0],
            CaptureIndex {
                start: 2,
                end: 4,
                length: 2
            }
        );
        assert_eq!(scanner.find_next_match("x => a;", 3).unwrap().index, 1);
        assert!(scanner.find_next_match("x = a", 0).is_none());
        assert_eq!(scanner.find_next_match("f(", 0).unwrap().index, 2);
    }

    #[test]
    fn invalid_pattern_never_matches() {
        let scanner = Scanner::new(&["(", "a"]);
        assert_eq!(scanner.find_next_match("a", 0).unwrap().index, 1);
    }
}
