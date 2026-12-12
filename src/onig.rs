//! Single Oniguruma regexes, run by ferroni, for the transformers.
//!
//! The API mirrors the small part of the `onig` crate that oxlight uses.

use std::sync::OnceLock;

use ferroni::oniguruma::OnigOptionType;

/// No option.
pub(crate) const OPTION_NONE: OnigOptionType = OnigOptionType::empty();
/// `ONIG_OPTION_IGNORECASE`.
pub(crate) const OPTION_IGNORECASE: OnigOptionType = OnigOptionType::IGNORECASE;

/// `ONIG_OPTION_CAPTURE_GROUP`: plain groups capture, even with named groups.
#[cfg(test)]
pub(crate) const OPTION_CAPTURE_GROUP: OnigOptionType = OnigOptionType::CAPTURE_GROUP;

/// A compiled regex, with UTF-8 encoding and the Oniguruma syntax.
pub(crate) struct Regex {
    regex: ferroni::Regex,
    pattern: String,
    options: OnigOptionType,
    /// The pattern anchored at both ends, for [`Regex::is_match`].
    whole: OnceLock<Option<ferroni::Regex>>,
}

fn build(pattern: &str, options: OnigOptionType) -> Option<ferroni::Regex> {
    ferroni::Regex::builder(pattern)
        .option(options)
        .build()
        .ok()
}

impl Regex {
    /// Compiles `pattern`, or returns `None` if it is invalid.
    pub(crate) fn new(pattern: &str, options: OnigOptionType) -> Option<Self> {
        Some(Self {
            regex: build(pattern, options)?,
            pattern: pattern.to_owned(),
            options,
            whole: OnceLock::new(),
        })
    }

    /// The first match in `text` and its groups.
    pub(crate) fn captures<'t>(&self, text: &'t str) -> Option<Captures<'t>> {
        self.captures_from(text, 0)
    }

    /// The first match in `text` from byte `start`, and its groups.
    #[cfg(test)]
    pub(crate) fn captures_at<'t>(&self, text: &'t str, start: usize) -> Option<Captures<'t>> {
        self.captures_from(text, start)
    }

    fn captures_from<'t>(&self, text: &'t str, start: usize) -> Option<Captures<'t>> {
        let caps = self.regex.captures_at(text, start)?;
        let groups = (0..caps.len())
            .map(|i| caps.get(i).map(|m| (m.start(), m.end())))
            .collect();
        Some(Captures { text, groups })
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
        self.whole
            .get_or_init(|| build(&format!(r"\A(?:{})\z", self.pattern), self.options))
            .as_ref()
            .and_then(|whole| whole.find(text))
            .is_some()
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

/// A match and its groups.
pub(crate) struct Captures<'t> {
    text: &'t str,
    groups: Vec<Option<(usize, usize)>>,
}

impl<'t> Captures<'t> {
    /// The byte range of group `i`, if it took part in the match.
    pub(crate) fn pos(&self, i: usize) -> Option<(usize, usize)> {
        self.groups.get(i).copied().flatten()
    }

    /// The number of groups, including the whole match.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.groups.len()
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
        assert!(Regex::new("a|ab", OPTION_NONE).unwrap().is_match("ab"));
        let caps = re.captures("zAb").unwrap();
        assert_eq!(caps.at(0), Some("Ab"));
        assert_eq!(caps.at(1), Some("A"));
        assert_eq!(caps.at(2), None);
        assert_eq!(re.find("zzab"), Some((2, 4)));
        assert!(Regex::new("(", OPTION_NONE).is_none());
    }
}
