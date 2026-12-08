//! Bindings to the vendored Oniguruma in `oniguruma/`.
//!
//! The copy is patched so that a search can reuse a match stack kept by the
//! caller ([`StackCache`]), and its symbols carry an `oxl_` prefix so that it
//! can live in the same binary as the `onig` crate. Only what oxlight uses is
//! bound here.

use std::ffi::{c_int, c_uint, c_void};
use std::marker::PhantomData;
use std::ptr::{addr_of_mut, null_mut, NonNull};
use std::sync::{Mutex, Once};

/// `ONIG_OPTION_NONE`.
pub(crate) const OPTION_NONE: c_uint = 0;
/// `ONIG_OPTION_IGNORECASE`.
pub(crate) const OPTION_IGNORECASE: c_uint = 1;
/// `ONIG_OPTION_CAPTURE_GROUP`: plain groups capture, even with named groups.
pub(crate) const OPTION_CAPTURE_GROUP: c_uint = 1 << 8;
/// `ONIG_OPTION_MATCH_WHOLE_STRING`.
const OPTION_MATCH_WHOLE_STRING: c_uint = 1 << 26;

const ONIG_NORMAL: c_int = 0;
const ONIG_MISMATCH: c_int = -1;
const ONIG_REGION_NOTPOS: c_int = -1;

#[repr(C)]
struct Opaque {
    _private: [u8; 0],
}

#[repr(C)]
struct RawRegion {
    allocated: c_int,
    num_regs: c_int,
    beg: *mut c_int,
    end: *mut c_int,
    history_root: *mut c_void,
}

#[repr(C)]
struct ErrorInfo {
    enc: *mut Opaque,
    par: *mut u8,
    par_end: *mut u8,
}

extern "C" {
    #[link_name = "oxl_OnigEncodingUTF8"]
    static mut ENCODING_UTF8: Opaque;
    #[link_name = "oxl_OnigDefaultSyntax"]
    static mut DEFAULT_SYNTAX: *mut Opaque;

    #[link_name = "oxl_onig_initialize"]
    fn onig_initialize(encodings: *mut *mut Opaque, count: c_int) -> c_int;
    #[link_name = "oxl_onig_new"]
    fn onig_new(
        regex: *mut *mut Opaque,
        pattern: *const u8,
        pattern_end: *const u8,
        option: c_uint,
        encoding: *mut Opaque,
        syntax: *mut Opaque,
        error: *mut ErrorInfo,
    ) -> c_int;
    #[link_name = "oxl_onig_free"]
    fn onig_free(regex: *mut Opaque);
    #[link_name = "oxl_onig_search"]
    fn onig_search(
        regex: *mut Opaque,
        text: *const u8,
        end: *const u8,
        start: *const u8,
        range: *const u8,
        region: *mut RawRegion,
        option: c_uint,
    ) -> c_int;
    #[link_name = "oxl_onig_search_with_stack_cache"]
    fn onig_search_with_stack_cache(
        regex: *mut Opaque,
        text: *const u8,
        end: *const u8,
        start: *const u8,
        range: *const u8,
        region: *mut RawRegion,
        option: c_uint,
        cache: *mut StackCache,
    ) -> c_int;
    #[link_name = "oxl_onig_free_stack_cache"]
    fn onig_free_stack_cache(cache: *mut StackCache);
    #[link_name = "oxl_onig_match"]
    fn onig_match(
        regex: *mut Opaque,
        text: *const u8,
        end: *const u8,
        at: *const u8,
        region: *mut RawRegion,
        option: c_uint,
    ) -> c_int;
    #[link_name = "oxl_onig_region_new"]
    fn onig_region_new() -> *mut RawRegion;
    #[link_name = "oxl_onig_region_free"]
    fn onig_region_free(region: *mut RawRegion, free_self: c_int);
}

/// Serializes `onig_new`, like the `onig` crate does.
static COMPILE: Mutex<()> = Mutex::new(());

/// A compiled regex, with UTF-8 encoding and the default (Ruby) syntax.
pub(crate) struct Regex(NonNull<Opaque>);

// SAFETY: a compiled regex is immutable; Oniguruma allows concurrent searches
// of one regex from several threads, each with its own region and stack.
unsafe impl Send for Regex {}
unsafe impl Sync for Regex {}

impl Regex {
    /// Compiles `pattern`, or returns `None` if Oniguruma rejects it.
    pub(crate) fn new(pattern: &str, options: c_uint) -> Option<Self> {
        static INIT: Once = Once::new();
        let _guard = COMPILE.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the encoding is Oniguruma's own static; initialization runs
        // once, before any compilation, under the compile lock.
        INIT.call_once(|| unsafe {
            let mut encodings = [addr_of_mut!(ENCODING_UTF8)];
            onig_initialize(encodings.as_mut_ptr(), 1);
        });
        let mut raw = null_mut();
        let mut error = ErrorInfo {
            enc: null_mut(),
            par: null_mut(),
            par_end: null_mut(),
        };
        // SAFETY: the pattern pointers delimit a live string, the encoding and
        // syntax are Oniguruma's statics, and the out-parameters are valid.
        let code = unsafe {
            onig_new(
                &mut raw,
                pattern.as_ptr(),
                pattern.as_ptr().add(pattern.len()),
                options,
                addr_of_mut!(ENCODING_UTF8),
                DEFAULT_SYNTAX,
                &mut error,
            )
        };
        if code == ONIG_NORMAL {
            NonNull::new(raw).map(Self)
        } else {
            None
        }
    }

    /// Searches `text` from byte `start` to its end, reusing `stack`. Returns
    /// the match position, `Some(None)` without a match, or `None` if
    /// Oniguruma failed (for example by reaching its retry limit).
    pub(crate) fn search(
        &self,
        text: &str,
        start: usize,
        region: &mut Region,
        stack: &mut StackCache,
    ) -> Option<Option<usize>> {
        assert!(start <= text.len());
        // SAFETY: `start` is within `text`, the end pointer is one past its
        // last byte, and the regex, region and cache are live and exclusive.
        let result = unsafe {
            let begin = text.as_ptr();
            let end = begin.add(text.len());
            onig_search_with_stack_cache(
                self.0.as_ptr(),
                begin,
                end,
                begin.add(start),
                end,
                region.0.as_ptr(),
                OPTION_NONE,
                stack,
            )
        };
        outcome(result)
    }

    /// The first match in `text` and its groups.
    pub(crate) fn captures<'t>(&self, text: &'t str) -> Option<Captures<'t>> {
        self.captures_from(text, 0)
    }

    fn captures_from<'t>(&self, text: &'t str, start: usize) -> Option<Captures<'t>> {
        let region = Region::new();
        // SAFETY: as in `search`, without a stack cache.
        let result = unsafe {
            let begin = text.as_ptr();
            let end = begin.add(text.len());
            onig_search(
                self.0.as_ptr(),
                begin,
                end,
                begin.add(start),
                end,
                region.0.as_ptr(),
                OPTION_NONE,
            )
        };
        outcome(result)??;
        Some(Captures {
            text,
            region,
            _text: PhantomData,
        })
    }

    /// Successive non-overlapping matches, like `onig::Regex::captures_iter`:
    /// an empty match right after the previous match is skipped.
    pub(crate) fn captures_iter<'r, 't>(&'r self, text: &'t str) -> CapturesIter<'r, 't> {
        CapturesIter {
            regex: self,
            text,
            last_end: 0,
            last_match_end: None,
        }
    }

    /// The byte range of the first match in `text`.
    pub(crate) fn find(&self, text: &str) -> Option<(usize, usize)> {
        self.captures(text)?.pos(0)
    }

    /// Whether the regex matches the whole of `text`.
    pub(crate) fn is_match(&self, text: &str) -> bool {
        // SAFETY: the pointers delimit `text`; no region is requested.
        let result = unsafe {
            let begin = text.as_ptr();
            let end = begin.add(text.len());
            onig_match(
                self.0.as_ptr(),
                begin,
                end,
                begin,
                null_mut(),
                OPTION_MATCH_WHOLE_STRING,
            )
        };
        usize::try_from(result).is_ok_and(|len| len == text.len())
    }

    /// `text` with every match removed.
    pub(crate) fn remove_all(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for caps in self.captures_iter(text) {
            let (start, end) = caps.pos(0).unwrap();
            out.push_str(&text[last..start]);
            last = end;
        }
        out.push_str(&text[last..]);
        out
    }
}

impl Drop for Regex {
    fn drop(&mut self) {
        // SAFETY: the regex came from `onig_new` and is freed once.
        unsafe { onig_free(self.0.as_ptr()) }
    }
}

fn outcome(result: c_int) -> Option<Option<usize>> {
    match result {
        r if r >= 0 => Some(Some(r as usize)),
        ONIG_MISMATCH => Some(None),
        _ => None,
    }
}

/// The capture groups of a match.
pub(crate) struct Region(NonNull<RawRegion>);

// SAFETY: a region is a heap buffer owned by this value.
unsafe impl Send for Region {}

impl Default for Region {
    fn default() -> Self {
        Self::new()
    }
}

impl Region {
    pub(crate) fn new() -> Self {
        // SAFETY: `onig_region_new` returns a fresh region or null.
        let raw = unsafe { onig_region_new() };
        Self(NonNull::new(raw).expect("allocate an Oniguruma region"))
    }

    fn raw(&self) -> &RawRegion {
        // SAFETY: the region is live and only Oniguruma calls made through
        // `&mut self` change it.
        unsafe { self.0.as_ref() }
    }

    /// The number of groups, including the whole match.
    pub(crate) fn len(&self) -> usize {
        self.raw().num_regs.max(0) as usize
    }

    /// The byte range of group `i`, if it took part in the match.
    pub(crate) fn pos(&self, i: usize) -> Option<(usize, usize)> {
        if i >= self.len() {
            return None;
        }
        let raw = self.raw();
        // SAFETY: `beg` and `end` hold `num_regs` entries.
        let (beg, end) = unsafe { (*raw.beg.add(i), *raw.end.add(i)) };
        (beg != ONIG_REGION_NOTPOS).then_some((beg as usize, end as usize))
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        // SAFETY: the region came from `onig_region_new` and is freed once.
        unsafe { onig_region_free(self.0.as_ptr(), 1) }
    }
}

/// A match stack kept between searches (the `OnigStackCache` of the patch).
#[repr(C)]
pub(crate) struct StackCache {
    p: *mut c_void,
    size: usize,
}

// SAFETY: the stack is a heap buffer owned by this value.
unsafe impl Send for StackCache {}

impl Default for StackCache {
    fn default() -> Self {
        Self {
            p: null_mut(),
            size: 0,
        }
    }
}

impl Drop for StackCache {
    fn drop(&mut self) {
        // SAFETY: the buffer, if any, was allocated by Oniguruma.
        unsafe { onig_free_stack_cache(self) }
    }
}

/// A match and its groups.
pub(crate) struct Captures<'t> {
    text: &'t str,
    region: Region,
    _text: PhantomData<&'t str>,
}

impl<'t> Captures<'t> {
    /// The byte range of group `i`, if it took part in the match.
    pub(crate) fn pos(&self, i: usize) -> Option<(usize, usize)> {
        self.region.pos(i)
    }

    /// The text of group `i`, if it took part in the match.
    pub(crate) fn at(&self, i: usize) -> Option<&'t str> {
        self.pos(i).map(|(start, end)| &self.text[start..end])
    }
}

pub(crate) struct CapturesIter<'r, 't> {
    regex: &'r Regex,
    text: &'t str,
    last_end: usize,
    last_match_end: Option<usize>,
}

impl<'t> Iterator for CapturesIter<'_, 't> {
    type Item = Captures<'t>;

    fn next(&mut self) -> Option<Captures<'t>> {
        loop {
            if self.last_end > self.text.len() {
                return None;
            }
            let caps = self.regex.captures_from(self.text, self.last_end)?;
            let (start, end) = caps.pos(0).unwrap();
            if start == end && self.last_match_end == Some(end) {
                self.last_end += self.text[self.last_end..]
                    .chars()
                    .next()
                    .map_or(1, char::len_utf8);
                continue;
            }
            self.last_end = end;
            self.last_match_end = Some(end);
            return Some(caps);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_iter_skips_empty_matches_after_a_match() {
        let re = Regex::new("a*", OPTION_NONE).unwrap();
        let found: Vec<_> = re
            .captures_iter("baab")
            .map(|c| c.pos(0).unwrap())
            .collect();
        assert_eq!(found, [(0, 0), (1, 3), (4, 4)]);
        assert_eq!(re.remove_all("baab"), "bb");
    }

    #[test]
    fn whole_string_and_groups() {
        let re = Regex::new("(a)(x)?b", OPTION_IGNORECASE).unwrap();
        assert!(re.is_match("AB"));
        assert!(!re.is_match("ABc"));
        let caps = re.captures("zAb").unwrap();
        assert_eq!(caps.at(0), Some("Ab"));
        assert_eq!(caps.at(1), Some("A"));
        assert_eq!(caps.at(2), None);
        assert_eq!(re.find("zzab"), Some((2, 4)));
        assert!(Regex::new("(", OPTION_NONE).is_none());
    }

    #[test]
    fn stack_cache_is_reused_across_regexes() {
        let small = Regex::new("(a|b)*c", OPTION_CAPTURE_GROUP).unwrap();
        let large = Regex::new(&"(x)".repeat(80), OPTION_CAPTURE_GROUP).unwrap();
        let mut region = Region::new();
        let mut stack = StackCache::default();
        let text = "ab".repeat(500) + "c";
        for _ in 0..3 {
            assert_eq!(
                small.search(&text, 0, &mut region, &mut stack),
                Some(Some(0))
            );
            assert_eq!(region.pos(0), Some((0, text.len())));
            assert_eq!(
                large.search(&"x".repeat(81), 0, &mut region, &mut stack),
                Some(Some(0))
            );
            assert_eq!(region.pos(80), Some((79, 80)));
        }
    }
}
