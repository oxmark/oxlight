//! Oniguruma scanner, the regex engine used by TextMate grammars.
//!
//! This mirrors the `OnigScanner` of `vscode-oniguruma`: a list of patterns is
//! searched from a start position, and the leftmost match wins. When several
//! patterns match at the same position, the first one in the list wins.

use std::ptr::{addr_of_mut, null_mut};
use std::sync::{Mutex, Once};
use std::time::Instant;

use onig::{Regex, RegexOptions, Region, Syntax};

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
    regex: RawRegex,
    /// Whether the pattern uses `\G`, whose result depends on the start position.
    has_g_anchor: bool,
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
                RawRegex::new(source).map(|regex| Pattern {
                    regex,
                    has_g_anchor: uses_g_anchor(source),
                })
            })
            .collect();
        Self { patterns }
    }

    /// Finds the leftmost match of any pattern in `text`, starting at byte `start`.
    #[cfg(test)]
    pub fn find_next_match(&self, text: &str, start: usize) -> Option<ScanMatch> {
        self.find_next_match_cached(text, start, &mut ScanCache::default(), 1, None)
            .unwrap()
    }

    /// Like `find_next_match`, reusing the results of previous searches on the same `text`.
    pub fn find_next_match_cached(
        &self,
        text: &str,
        start: usize,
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
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    return Err(ScanInterrupted);
                }
                entry.position = pattern
                    .regex
                    .search(text, start, &mut cache.region)
                    .ok_or(ScanInterrupted)?
                    .unwrap_or(NO_MATCH);
                entry.line_id = line_id;
                entry.from = start;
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

/// A compiled Oniguruma regex, searched with `onig_search`.
///
/// `onig::Regex::search_with_param` allocates, initializes and frees a match
/// parameter block on every search, about 9% of the highlighting time;
/// `onig_search` keeps the same default parameters on the C stack. The `onig`
/// crate does not expose its raw regex, so this wrapper owns one.
struct RawRegex(onig_sys::OnigRegex);

// SAFETY: a compiled regex is immutable; Oniguruma allows concurrent searches
// of one regex from several threads, each with its own region. The `onig`
// crate makes the same promise for `onig::Regex`.
unsafe impl Send for RawRegex {}
unsafe impl Sync for RawRegex {}

/// Serializes `onig_new`, as the `onig` crate does for its own calls.
static COMPILE: Mutex<()> = Mutex::new(());

impl RawRegex {
    /// Compiles `pattern` like `onig::Regex::with_options` with capture groups
    /// and the default (Ruby) syntax, or returns `None` if Oniguruma rejects it.
    fn new(pattern: &str) -> Option<Self> {
        // The first compilation initializes Oniguruma's global state, which
        // is not thread safe. Doing it through the `onig` crate, under its
        // lock, keeps it safe if other code in the process also uses `onig`.
        static INIT: Once = Once::new();
        INIT.call_once(|| drop(Regex::new("")));
        let mut raw: onig_sys::OnigRegex = null_mut();
        let mut error = onig_sys::OnigErrorInfo {
            enc: null_mut(),
            par: null_mut(),
            par_end: null_mut(),
        };
        let _guard = COMPILE.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the pattern pointers delimit a live UTF-8 string, the
        // encoding and syntax are Oniguruma's own statics, and `raw` and
        // `error` are valid out-parameters.
        let code = unsafe {
            onig_sys::onig_new(
                &mut raw,
                pattern.as_ptr(),
                pattern.as_ptr().add(pattern.len()),
                RegexOptions::REGEX_OPTION_CAPTURE_GROUP.bits(),
                addr_of_mut!(onig_sys::OnigEncodingUTF8),
                Syntax::default() as *const Syntax as *mut onig_sys::OnigSyntaxType,
                &mut error,
            )
        };
        (code == onig_sys::ONIG_NORMAL as i32 && !raw.is_null()).then_some(Self(raw))
    }

    /// Searches `text` from byte `start` to its end. Returns the match
    /// position, `Some(None)` without a match, or `None` if Oniguruma failed
    /// (for example by reaching its retry limit).
    fn search(&self, text: &str, start: usize, region: &mut Region) -> Option<Option<usize>> {
        assert!(start <= text.len());
        // SAFETY: `start` is within `text`, the end pointer is one past its
        // last byte, the regex is live, and `Region` is a transparent wrapper
        // around `OnigRegion`, which the `onig` crate passes the same way.
        let result = unsafe {
            let begin = text.as_ptr();
            let end = begin.add(text.len());
            onig_sys::onig_search(
                self.0,
                begin,
                end,
                begin.add(start),
                end,
                region as *mut Region as *mut onig_sys::OnigRegion,
                onig_sys::ONIG_OPTION_NONE,
            )
        };
        match result {
            r if r >= 0 => Some(Some(r as usize)),
            onig_sys::ONIG_MISMATCH => Some(None),
            _ => None,
        }
    }
}

impl Drop for RawRegex {
    fn drop(&mut self) {
        // SAFETY: the regex came from `onig_new` and is freed once.
        unsafe { onig_sys::onig_free(self.0) }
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
            .find_next_match_cached("xab", 0, &mut cache, 1, None)
            .unwrap()
            .unwrap();
        let reused = scanner
            .find_next_match_cached("xab", 1, &mut cache, 1, None)
            .unwrap()
            .unwrap();
        assert_eq!(first.captures, reused.captures);
        assert_eq!(first.captures[1].start, 1);
        assert_eq!(first.captures[1].end, 2);

        let next = scanner
            .find_next_match_cached("cbx", 0, &mut cache, 2, None)
            .unwrap()
            .unwrap();
        assert_eq!(next.index, 1);
        assert_eq!(next.captures[0].start, 0);
        let later = scanner
            .find_next_match_cached("cbx", 1, &mut cache, 2, None)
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
            &mut ScanCache::default(),
            1,
            Some(Instant::now()),
        );
        assert!(result.is_err());
    }

    #[test]
    fn invalid_pattern_never_matches() {
        let scanner = Scanner::new(&["(", "a"]);
        assert_eq!(scanner.find_next_match("a", 0).unwrap().index, 1);
    }
}
