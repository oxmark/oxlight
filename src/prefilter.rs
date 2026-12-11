//! A static analysis of Oniguruma patterns that lets the scanner skip
//! searches that cannot succeed on a line.
//!
//! For each pattern, [`Prefilter::new`] finds ASCII characters that every
//! match must contain, and a set of characters of which every match contains
//! at least one. A line whose [`CharMask`] lacks them cannot match, so the
//! scanner records "no match" without running Oniguruma. A pattern that is a
//! plain string is searched with `str::find` instead.
//!
//! The approach follows the prefilter of Shiki's JavaScript engine
//! (`@shikijs/engine-javascript`, MIT), rewritten for Oniguruma syntax. The
//! analysis must never reject a line that the pattern can match, so it
//! gives up on any construct it does not fully understand, and an element it
//! cannot describe only weakens the conditions.

/// A set of characters: bit `c` for each ASCII character `c`, and bit 127
/// for DEL and for every non-ASCII character.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CharMask([u64; 2]);

const NON_ASCII: u8 = 127;

impl CharMask {
    /// The characters of `text`.
    pub fn of(text: &str) -> Self {
        let mut m = [0u64; 2];
        for &b in text.as_bytes() {
            let b = b.min(NON_ASCII);
            m[usize::from(b >> 6)] |= 1 << (b & 63);
        }
        Self(m)
    }

    /// Every character, for text whose characters are unknown.
    #[cfg(test)]
    pub const ALL: Self = Self([u64::MAX; 2]);

    fn single(b: u8) -> Self {
        let mut m = Self::default();
        m.insert(b);
        m
    }

    fn insert(&mut self, b: u8) {
        let b = b.min(NON_ASCII);
        self.0[usize::from(b >> 6)] |= 1 << (b & 63);
    }

    fn is_empty(self) -> bool {
        self.0 == [0, 0]
    }

    fn len(self) -> u32 {
        self.0[0].count_ones() + self.0[1].count_ones()
    }

    fn union(self, other: Self) -> Self {
        Self([self.0[0] | other.0[0], self.0[1] | other.0[1]])
    }

    fn intersection(self, other: Self) -> Self {
        Self([self.0[0] & other.0[0], self.0[1] & other.0[1]])
    }

    fn contains_all(self, other: Self) -> bool {
        self.intersection(other) == other
    }

    fn intersects(self, other: Self) -> bool {
        !self.intersection(other).is_empty()
    }

    /// The set with only its lowest character.
    fn lowest(self) -> Self {
        if self.0[0] != 0 {
            Self([self.0[0] & self.0[0].wrapping_neg(), 0])
        } else {
            Self([0, self.0[1] & self.0[1].wrapping_neg()])
        }
    }

    fn has_ascii_letter(self) -> bool {
        // A-Z is 65..=90 and a-z 97..=122, both in the second word.
        const LETTERS: u64 = (0x3ff_ffff << 1) | (0x3ff_ffff << 33);
        self.0[1] & LETTERS != 0
    }
}

/// Conditions that every match of a pattern satisfies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Prefilter {
    /// Characters present in every match.
    required: CharMask,
    /// When set, every match contains at least one of these characters.
    any_of: Option<CharMask>,
    /// The pattern matches exactly this string.
    literal: Option<Box<str>>,
}

impl Prefilter {
    /// Analyzes `pattern`, or returns `None` when nothing useful is known.
    pub fn new(pattern: &str) -> Option<Self> {
        let mut parser = Parser {
            src: pattern.as_bytes(),
            pos: 0,
            ignore_case: false,
            literal: Some(String::new()),
        };
        let info = parser.alternation(0)?;
        if parser.pos != parser.src.len() {
            return None;
        }
        let literal = parser
            .literal
            .filter(|l| !l.is_empty())
            .map(String::into_boxed_str);
        let mut any_of = info.any_of;
        if any_of.is_some_and(|any| any.intersects(info.required)) {
            any_of = None;
        }
        let filter = Self {
            required: info.required,
            any_of,
            literal,
        };
        (filter != Self::default()).then_some(filter)
    }

    /// Whether a text whose characters are `chars` can contain a match.
    #[inline]
    pub fn may_match(&self, chars: CharMask) -> bool {
        chars.contains_all(self.required) && self.any_of.is_none_or(|any| chars.intersects(any))
    }

    /// The string that the pattern matches exactly, if it is a plain string.
    pub fn literal(&self) -> Option<&str> {
        self.literal.as_deref()
    }
}

/// What the analysis knows about the matches of a part of a pattern.
#[derive(Clone, Copy, Default)]
struct Info {
    required: CharMask,
    any_of: Option<CharMask>,
}

impl Info {
    fn char(c: u8) -> Self {
        let m = CharMask::single(c);
        Self {
            required: m,
            any_of: None,
        }
    }

    /// One character of `set`.
    fn class(set: CharMask) -> Self {
        if set.len() == 1 {
            Self::char_set(set)
        } else {
            Self {
                required: CharMask::default(),
                any_of: Some(set),
            }
        }
    }

    fn char_set(set: CharMask) -> Self {
        Self {
            required: set,
            any_of: None,
        }
    }

    /// Both `self` and `next` match, one after the other.
    fn then(self, next: Self) -> Self {
        let any_of = match (self.any_of, next.any_of) {
            (Some(a), Some(b)) => Some(if b.len() < a.len() { b } else { a }),
            (a, b) => a.or(b),
        };
        Self {
            required: self.required.union(next.required),
            any_of,
        }
    }

    /// A set of characters of which every match contains one.
    fn witness(self) -> Option<CharMask> {
        if self.required.is_empty() {
            self.any_of
        } else {
            Some(self.required.lowest())
        }
    }

    /// Either `self` or `other` matches.
    fn or(self, other: Self) -> Self {
        let any_of = match (self.witness(), other.witness()) {
            (Some(a), Some(b)) => Some(a.union(b)),
            _ => None,
        };
        Self {
            required: self.required.intersection(other.required),
            any_of,
        }
    }
}

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
    /// Whether `(?i)` is in effect.
    ignore_case: bool,
    /// The string the pattern matches, while it is only literal characters.
    literal: Option<String>,
}

const MAX_DEPTH: usize = 64;

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.src.get(self.pos + offset).copied()
    }

    /// Alternatives up to `)` or the end of the pattern.
    fn alternation(&mut self, depth: usize) -> Option<Info> {
        if depth > MAX_DEPTH {
            return None;
        }
        let saved_case = self.ignore_case;
        let mut info = self.sequence(depth)?;
        while self.peek() == Some(b'|') {
            self.literal = None;
            self.pos += 1;
            info = info.or(self.sequence(depth)?);
        }
        self.ignore_case = saved_case;
        Some(info)
    }

    fn sequence(&mut self, depth: usize) -> Option<Info> {
        let mut info = Info::default();
        while let Some(c) = self.peek() {
            if c == b'|' || c == b')' {
                break;
            }
            let Some(atom) = self.atom(depth)? else {
                continue;
            };
            let optional = self.quantifiers()?;
            if !optional {
                info = info.then(atom);
            }
        }
        Some(info)
    }

    /// Reads the quantifiers after an atom; returns whether it may be absent.
    fn quantifiers(&mut self) -> Option<bool> {
        let mut optional = false;
        loop {
            match self.peek() {
                Some(b'*' | b'?') => {
                    self.pos += 1;
                    optional = true;
                    // Lazy or possessive modifier.
                    if matches!(self.peek(), Some(b'?' | b'+')) {
                        self.pos += 1;
                    }
                }
                Some(b'+') => {
                    self.pos += 1;
                    if matches!(self.peek(), Some(b'?' | b'+')) {
                        self.pos += 1;
                    }
                }
                Some(b'{') => match self.interval()? {
                    Some((lower, fixed)) => {
                        optional |= lower == 0;
                        if !fixed && self.peek() == Some(b'?') {
                            self.pos += 1;
                        }
                    }
                    None => break,
                },
                _ => break,
            }
            self.literal = None;
        }
        Some(optional)
    }

    /// Reads `{n}`, `{n,}`, `{,m}` or `{n,m}` at the cursor. Returns the
    /// lower bound and whether the count is fixed, `Some(None)` for a `{`
    /// that is a plain character, or `None` for anything unclear.
    fn interval(&mut self) -> Option<Option<(usize, bool)>> {
        let rest = &self.src[self.pos + 1..];
        let digits = |s: &[u8]| s.iter().take_while(|b| b.is_ascii_digit()).count();
        let low_len = digits(rest);
        let mut i = low_len;
        let (up_len, fixed) = if rest.get(i) == Some(&b',') {
            let up_len = digits(&rest[i + 1..]);
            i += 1 + up_len;
            (Some(up_len), false)
        } else {
            (None, true)
        };
        if rest.get(i) != Some(&b'}') {
            // Not an interval. Oniguruma reads it as a plain `{`, but only
            // accept that when it clearly cannot start one.
            return if low_len == 0 && rest.first() != Some(&b',') {
                Some(None)
            } else {
                None
            };
        }
        let low = if low_len == 0 {
            0
        } else {
            parse_number(&rest[..low_len])?
        };
        let lower = match up_len {
            // `{n}`, `{}`
            None if low_len == 0 => return None,
            None => low,
            // `{,}`
            Some(0) if low_len == 0 => return None,
            Some(0) => low,
            // Oniguruma swaps reversed bounds.
            Some(len) => low.min(parse_number(&rest[low_len + 1..low_len + 1 + len])?),
        };
        self.pos += 1 + i + 1;
        Some(Some((lower, fixed)))
    }

    /// Reads one atom. `Ok(None)` means it matched nothing to describe
    /// (an option switch such as `(?i)`).
    fn atom(&mut self, depth: usize) -> Option<Option<Info>> {
        let c = self.peek()?;
        match c {
            b'(' => self.group(depth),
            b'[' => {
                self.literal = None;
                let info = self.class()?;
                Some(Some(info))
            }
            b'\\' => self.escape(),
            b'^' | b'$' => {
                self.literal = None;
                self.pos += 1;
                Some(Some(Info::default()))
            }
            b'.' => {
                self.literal = None;
                self.pos += 1;
                Some(Some(Info::default()))
            }
            b'*' | b'+' | b'?' => None,
            b'{' => {
                // A `{` with nothing to repeat.
                if self.interval()?.is_some() {
                    return None;
                }
                self.pos += 1;
                Some(Some(self.literal_char("{")))
            }
            _ => {
                let len = utf8_len(c);
                let s = std::str::from_utf8(self.src.get(self.pos..self.pos + len)?).ok()?;
                self.pos += len;
                Some(Some(self.literal_char(s)))
            }
        }
    }

    /// A character that matches itself, given as its UTF-8 text.
    fn literal_char(&mut self, s: &str) -> Info {
        if let Some(l) = &mut self.literal {
            l.push_str(s);
        }
        let b = s.as_bytes()[0];
        if self.ignore_case && (b.is_ascii_alphabetic() || !b.is_ascii()) {
            // Case folding can match other characters, including non-ASCII
            // ones for `k` and `s`, and several characters for `ß`.
            self.literal = None;
            return Info::default();
        }
        Info::char(b)
    }

    fn group(&mut self, depth: usize) -> Option<Option<Info>> {
        self.literal = None;
        self.pos += 1;
        let saved_case = self.ignore_case;
        let atom = if self.peek() == Some(b'?') {
            self.pos += 1;
            match self.peek()? {
                b':' | b'>' => {
                    self.pos += 1;
                    self.alternation(depth + 1)?
                }
                b'=' => {
                    self.pos += 1;
                    self.alternation(depth + 1)?
                }
                b'!' => {
                    self.pos += 1;
                    self.alternation(depth + 1)?;
                    Info::default()
                }
                // A lookbehind looks at text before the match, which is
                // still in the line.
                b'<' if self.peek_at(1) == Some(b'=') => {
                    self.pos += 2;
                    self.alternation(depth + 1)?
                }
                b'<' if self.peek_at(1) == Some(b'!') => {
                    self.pos += 2;
                    self.alternation(depth + 1)?;
                    Info::default()
                }
                open @ (b'<' | b'\'') => {
                    let close = if open == b'<' { b'>' } else { b'\'' };
                    self.pos += 1;
                    let name_len = self.src[self.pos..]
                        .iter()
                        .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
                        .count();
                    if name_len == 0 || self.peek_at(name_len) != Some(close) {
                        return None;
                    }
                    self.pos += name_len + 1;
                    self.alternation(depth + 1)?
                }
                _ => {
                    let mut ignore_case = self.ignore_case;
                    let mut on = true;
                    loop {
                        match self.peek()? {
                            b'-' if on => on = false,
                            b'i' => ignore_case = on,
                            // Multiline (dot matches newline) does not matter here.
                            b'm' => {}
                            b':' => {
                                self.pos += 1;
                                self.ignore_case = ignore_case;
                                let info = self.alternation(depth + 1)?;
                                self.ignore_case = saved_case;
                                break info;
                            }
                            b')' => {
                                // The options last until the end of the
                                // enclosing group, alternatives included.
                                self.pos += 1;
                                self.ignore_case = ignore_case;
                                return Some(None);
                            }
                            _ => return None,
                        }
                        self.pos += 1;
                    }
                }
            }
        } else if self.peek() == Some(b'*') {
            return None;
        } else {
            self.alternation(depth + 1)?
        };
        self.ignore_case = saved_case;
        if self.peek() != Some(b')') {
            return None;
        }
        self.pos += 1;
        Some(Some(atom))
    }

    /// An escape outside a character class.
    fn escape(&mut self) -> Option<Option<Info>> {
        let c = self.peek_at(1)?;
        self.pos += 2;
        if !c.is_ascii() {
            // An escaped non-ASCII character is itself.
            let len = utf8_len(c);
            let start = self.pos - 1;
            let s = std::str::from_utf8(self.src.get(start..start + len)?).ok()?;
            self.pos = start + len;
            return Some(Some(self.literal_char(s)));
        }
        if let Some(b) = control_escape(c) {
            return Some(Some(self.literal_char(char_str(b))));
        }
        if c.is_ascii_punctuation() || c == b' ' {
            return Some(Some(self.literal_char(char_str(c))));
        }
        self.literal = None;
        let unknown = Some(Some(Info::default()));
        match c {
            b'b' | b'B' | b'A' | b'z' | b'Z' | b'G' | b'K' | b'y' | b'Y' => {
                Some(Some(Info::default()))
            }
            b'w' | b'W' | b's' | b'S' | b'd' | b'D' | b'h' | b'H' | b'R' | b'X' | b'N' | b'O' => {
                unknown
            }
            b'p' | b'P' => {
                self.skip_braces()?;
                unknown
            }
            b'x' => self.hex_escape().map(|code| match code {
                Some(b) => Some(self.literal_char(char_str(b))),
                None => Some(Info::default()),
            }),
            b'u' => {
                let code = self.fixed_hex(4)?;
                Some(Some(match u8::try_from(code) {
                    Ok(b) if b.is_ascii() => self.literal_char(char_str(b)),
                    _ if self.ignore_case => Info::default(),
                    _ => Info::char(NON_ASCII),
                }))
            }
            b'0'..=b'9' => {
                // A backreference or an octal code: take every digit.
                while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                    self.pos += 1;
                }
                unknown
            }
            _ => None,
        }
    }

    /// Skips `{...}` after `\p`, `\P` or `\x`.
    fn skip_braces(&mut self) -> Option<()> {
        if self.peek() != Some(b'{') {
            return None;
        }
        let len = self.src[self.pos..].iter().position(|&b| b == b'}')?;
        self.pos += len + 1;
        Some(())
    }

    /// After `\x`: `{...}` or up to two hex digits. Returns the ASCII
    /// character when it is one.
    fn hex_escape(&mut self) -> Option<Option<u8>> {
        if self.peek() == Some(b'{') {
            self.skip_braces()?;
            return Some(None);
        }
        let len = self.src[self.pos..]
            .iter()
            .take(2)
            .take_while(|b| b.is_ascii_hexdigit())
            .count();
        let digits = &self.src[self.pos..self.pos + len];
        self.pos += len;
        if len != 2 {
            return if len == 0 { None } else { Some(None) };
        }
        let code = u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
        Some(code.is_ascii().then_some(code))
    }

    fn fixed_hex(&mut self, len: usize) -> Option<u32> {
        let digits = self.src.get(self.pos..self.pos + len)?;
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        self.pos += len;
        u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
    }

    /// A bracketed character class.
    fn class(&mut self) -> Option<Info> {
        self.pos += 1;
        let negated = self.peek() == Some(b'^');
        if negated {
            self.pos += 1;
        }
        let mut set = CharMask::default();
        let mut known = !negated;
        // The previous item when it was a single character, for ranges.
        let mut prev: Option<u32> = None;
        if self.peek() == Some(b']') {
            // Oniguruma reads a leading `]` as itself when another `]`
            // closes the class (and rejects the pattern otherwise).
            self.pos += 1;
            set.insert(b']');
            prev = Some(u32::from(b']'));
        }
        loop {
            let c = self.peek()?;
            match c {
                b']' => {
                    self.pos += 1;
                    break;
                }
                b'[' => {
                    // Only POSIX brackets such as `[:alpha:]`, not nested classes.
                    let rest = &self.src[self.pos + 1..];
                    let rest = rest.strip_prefix(b":")?;
                    let rest = rest.strip_prefix(b"^").unwrap_or(rest);
                    let name = rest.iter().take_while(|b| b.is_ascii_lowercase()).count();
                    if name == 0 || !rest[name..].starts_with(b":]") {
                        return None;
                    }
                    self.pos = self.src.len() - rest.len() + name + 2;
                    known = false;
                    prev = None;
                    if self.peek() == Some(b'-') && self.peek_at(1) != Some(b']') {
                        return None;
                    }
                    continue;
                }
                b'&' if self.peek_at(1) == Some(b'&') => return None,
                b'-' if prev.is_some() && self.peek_at(1) != Some(b']') => {
                    self.pos += 1;
                    let lo = prev.take()?;
                    let hi = match self.class_char()? {
                        ClassItem::Char(hi) => hi,
                        ClassItem::Other => return None,
                    };
                    if lo > hi {
                        return None;
                    }
                    match (u8::try_from(lo), u8::try_from(hi)) {
                        (Ok(lo), Ok(hi)) if hi.is_ascii() => {
                            for b in lo..=hi {
                                set.insert(b);
                            }
                        }
                        // Ranges that reach past ASCII.
                        _ => {
                            set.insert(NON_ASCII);
                            if let Ok(lo) = u8::try_from(lo) {
                                for b in lo.min(NON_ASCII)..=NON_ASCII {
                                    set.insert(b);
                                }
                            }
                        }
                    }
                    continue;
                }
                _ => {}
            }
            match self.class_char()? {
                ClassItem::Char(code) => {
                    set.insert(u8::try_from(code).unwrap_or(NON_ASCII));
                    prev = Some(code);
                }
                ClassItem::Other => {
                    known = false;
                    prev = None;
                    if self.peek() == Some(b'-') && self.peek_at(1) != Some(b']') {
                        return None;
                    }
                }
            }
        }
        if !known || set.is_empty() {
            return Some(Info::default());
        }
        if self.ignore_case
            && (set.has_ascii_letter() || set.intersects(CharMask::single(NON_ASCII)))
        {
            return Some(Info::default());
        }
        Some(Info::class(set))
    }

    /// One item of a class: a character or an escape.
    fn class_char(&mut self) -> Option<ClassItem> {
        let c = self.peek()?;
        if c != b'\\' {
            let len = utf8_len(c);
            let s = std::str::from_utf8(self.src.get(self.pos..self.pos + len)?).ok()?;
            self.pos += len;
            return Some(ClassItem::Char(u32::from(s.chars().next()?)));
        }
        let e = self.peek_at(1)?;
        self.pos += 2;
        if !e.is_ascii() {
            let start = self.pos - 1;
            let len = utf8_len(e);
            let s = std::str::from_utf8(self.src.get(start..start + len)?).ok()?;
            self.pos = start + len;
            return Some(ClassItem::Char(u32::from(s.chars().next()?)));
        }
        if e == b'b' {
            return Some(ClassItem::Char(8));
        }
        if let Some(b) = control_escape(e) {
            return Some(ClassItem::Char(u32::from(b)));
        }
        if e.is_ascii_punctuation() || e == b' ' {
            return Some(ClassItem::Char(u32::from(e)));
        }
        match e {
            b'w' | b'W' | b's' | b'S' | b'd' | b'D' | b'h' | b'H' => Some(ClassItem::Other),
            b'p' | b'P' => {
                self.skip_braces()?;
                Some(ClassItem::Other)
            }
            b'x' => match self.hex_escape()? {
                Some(b) => Some(ClassItem::Char(u32::from(b))),
                None => Some(ClassItem::Other),
            },
            b'u' => self.fixed_hex(4).map(ClassItem::Char),
            b'0'..=b'9' => {
                while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                    self.pos += 1;
                }
                Some(ClassItem::Other)
            }
            _ => None,
        }
    }
}

enum ClassItem {
    Char(u32),
    Other,
}

/// `\n`, `\t` and the other escapes of control characters.
fn control_escape(c: u8) -> Option<u8> {
    Some(match c {
        b'n' => b'\n',
        b't' => b'\t',
        b'r' => b'\r',
        b'f' => 0x0c,
        b'v' => 0x0b,
        b'a' => 0x07,
        b'e' => 0x1b,
        _ => return None,
    })
}

fn char_str(b: u8) -> &'static str {
    const ASCII: [u8; 128] = {
        let mut a = [0u8; 128];
        let mut i = 0;
        while i < 128 {
            a[i] = i as u8;
            i += 1;
        }
        a
    };
    let i = usize::from(b);
    std::str::from_utf8(&ASCII[i..=i]).unwrap_or("")
}

fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

fn parse_number(digits: &[u8]) -> Option<usize> {
    std::str::from_utf8(digits).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onig::{Regex, Region, StackCache, OPTION_CAPTURE_GROUP};

    fn filter(pattern: &str) -> Prefilter {
        Prefilter::new(pattern).unwrap_or_else(|| panic!("no prefilter for {pattern:?}"))
    }

    fn may_match(pattern: &str, text: &str) -> bool {
        Prefilter::new(pattern).is_none_or(|f| f.may_match(CharMask::of(text)))
    }

    #[test]
    fn literals_are_required_and_searched_directly() {
        let f = filter("=>");
        assert_eq!(f.literal(), Some("=>"));
        assert!(f.may_match(CharMask::of("a => b")));
        assert!(!f.may_match(CharMask::of("a = b")));
        assert_eq!(filter(r"\(\)\.\n").literal(), Some("().\n"));
        assert_eq!(filter("é").literal(), Some("é"));
        assert_eq!(filter(r"\x41b").literal(), None);
        assert_eq!(filter("ab+").literal(), None);
        assert_eq!(filter("a|ab").literal(), None);
    }

    #[test]
    fn sequences_groups_and_alternations() {
        assert!(!may_match(r"\b(fn)\s+(\w+)", "if x"));
        assert!(may_match(r"\b(fn)\s+(\w+)", "fn x"));
        assert!(!may_match("(?:ab|ac)", "bc"));
        assert!(may_match("(?:ab|ac)", "a c"));
        // Each branch needs `x` or `y`.
        assert!(!may_match("(?<n>x1|y2)", "ab"));
        assert!(may_match("(?<n>x1|y2)", "y2"));
        // Positive lookahead content is in the line too.
        assert!(!may_match("a(?=;)", "a"));
        assert!(may_match("a(?!;)", "a"));
        assert!(!may_match("(?<=;)a", "a"));
        assert!(may_match("(?<!;)a", "a"));
        assert!(!may_match("[;,]", "ab"));
        assert!(may_match("[;,]", "a,"));
        assert!(!may_match("[a-c]x", "dx"));
        assert!(may_match("[^a]x", "x"));
        assert!(!may_match(r"￿", "abc"));
        assert!(may_match(r"￿", "aé"));
        assert!(!may_match("\\\u{FFFF}", "abc"));
        assert!(!may_match(r"\x3b", "a"));
    }

    #[test]
    fn optional_parts_are_not_required() {
        assert!(may_match("ab?c", "ac"));
        assert!(may_match("ab*c", "ac"));
        assert!(may_match("a(?:bd)?c", "ac"));
        assert!(may_match("ab{0,3}c", "ac"));
        assert!(may_match("ab{,3}c", "ac"));
        assert!(may_match("ab{3,0}c", "ac"));
        assert!(may_match("ab{2}?c", "ac"));
        assert!(!may_match("ab+?c", "ac"));
        assert!(!may_match("ab{1,2}?c", "ac"));
        assert!(!may_match("ab{2}c", "ac"));
        // A `{` that cannot start an interval is a plain character.
        assert!(!may_match("a{b", "ab"));
    }

    #[test]
    fn ignore_case_keeps_only_non_letters() {
        assert!(may_match("(?i)select;", "SELECT;"));
        assert!(!may_match("(?i)select;", "SELECT"));
        // `K` (Kelvin sign) and `ſ` fold to ASCII letters, `ß` to `ss`.
        assert!(may_match("(?i:k)", "\u{212a}"));
        assert!(may_match("(?i)ss", "ß"));
        assert!(may_match("(?i)ß", "ss"));
        assert!(may_match("(?i)[a-c]", "B"));
        assert!(may_match("a(?i)b|c", "AC"));
        assert!(!may_match("(?i:a)b", "AB"));
    }

    #[test]
    fn unclear_patterns_have_no_prefilter() {
        for pattern in [
            "",
            r"\w+",
            "(?x) a",
            "(?#c)a",
            "(?~a)",
            "(?(1)a|b)",
            r"\k<n>",
            r"\g<1>a",
            r"\cA",
            r"\M-a",
            "[[:alpha:]]",
            "[[a]]x",
            "[[:alpha]x",
            "[a&&b]",
            "*a",
            "a{1",
            "{2}a",
            r"\Qa\E",
            "(*FAIL)",
            "(a",
            "a)",
        ] {
            assert_eq!(Prefilter::new(pattern), None, "{pattern:?}");
        }
        // Unknown parts only weaken the conditions.
        assert!(may_match(r"\1;", ";"));
        assert!(!may_match(r"\1;", "a"));
        assert!(!may_match(r"\p{Alpha}x", "y"));
        assert!(!may_match(r"[\w-]x", "y"));
        assert!(!may_match("[$_[:alpha:]]<", "a"));
        assert!(!may_match("[[:^space:]]<", "a"));
        assert!(!may_match("[]a]", "b"));
        assert!(may_match("[]a]", "]"));
    }

    /// The patterns of a grammar: the `match`, `begin`, `end` and `while`
    /// strings, with `\A` and `\G` also replaced as when they cannot match.
    fn grammar_patterns(json: &str, out: &mut Vec<String>) {
        fn walk(value: &serde_json::Value, out: &mut Vec<String>) {
            match value {
                serde_json::Value::Object(map) => {
                    for (key, value) in map {
                        match value {
                            serde_json::Value::String(s)
                                if matches!(key.as_str(), "match" | "begin" | "end" | "while") =>
                            {
                                out.push(s.clone());
                                if s.contains("\\A") || s.contains("\\G") {
                                    out.push(s.replace("\\A", "\\\u{FFFF}"));
                                    out.push(s.replace("\\G", "\\\u{FFFF}"));
                                }
                            }
                            _ => walk(value, out),
                        }
                    }
                }
                serde_json::Value::Array(items) => items.iter().for_each(|v| walk(v, out)),
                _ => {}
            }
        }
        walk(&serde_json::from_str(json).unwrap(), out);
    }

    fn all_patterns() -> Vec<String> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/langs");
        let mut patterns = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            grammar_patterns(
                &std::fs::read_to_string(entry.unwrap().path()).unwrap(),
                &mut patterns,
            );
        }
        #[cfg(feature = "bundled-grammars")]
        if let Ok(path) = std::env::var("OXLIGHT_GRAMMAR_PACK") {
            let bytes: &'static [u8] = std::fs::read(path).unwrap().leak();
            let pack = crate::bundled::BundledGrammars::new(bytes).unwrap();
            for json in pack.raw_json() {
                grammar_patterns(&json, &mut patterns);
            }
        }
        patterns.sort();
        patterns.dedup();
        patterns
    }

    fn sample_lines() -> Vec<String> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/samples");
        let mut lines: Vec<String> = [
            "",
            "ß ſ \u{212a} ﬀ İ",
            "SELECT * FROM t WHERE a = 'x';",
            "<?php echo $a->b['c'] ?>",
            "\t\u{7f}\u{1b}[0m \\\\ \"\"\" ``` ~~~",
            "#!/bin/sh",
            "{{ x }} ${y} @media (min-width: 1px) { a::before { content: \"→\" } }",
        ]
        .map(String::from)
        .to_vec();
        for entry in std::fs::read_dir(dir).unwrap() {
            let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            lines.extend(text.lines().map(String::from));
        }
        if let Ok(path) = std::env::var("OXLIGHT_PREFILTER_LINES") {
            let text = std::fs::read_to_string(path).unwrap();
            lines.extend(text.lines().map(String::from));
        }
        lines.sort();
        lines.dedup();
        lines.into_iter().map(|l| l + "\n").collect()
    }

    /// Set `OXLIGHT_GRAMMAR_PACK` to a grammar bundle (with the
    /// `bundled-grammars` feature) to check every bundled grammar too, and
    /// `OXLIGHT_PREFILTER_LINES` to a text file to check more lines.
    #[test]
    fn skipped_lines_never_match() {
        let lines = sample_lines();
        let masks: Vec<CharMask> = lines.iter().map(|l| CharMask::of(l)).collect();
        let mut region = Region::new();
        let mut stack = StackCache::default();
        let (mut checked, mut skipped) = (0usize, 0usize);
        for pattern in all_patterns() {
            let Some(filter) = Prefilter::new(&pattern) else {
                continue;
            };
            let Some(regex) = Regex::new(&pattern, OPTION_CAPTURE_GROUP) else {
                continue;
            };
            let uses_g = pattern.contains("\\G");
            for (line, &mask) in lines.iter().zip(&masks) {
                checked += 1;
                if let Some(literal) = filter.literal() {
                    let expected = regex.search(line, 0, &mut region, &mut stack).unwrap();
                    assert_eq!(line.find(literal), expected, "{pattern:?} on {line:?}");
                    if expected.is_some() {
                        assert_eq!(region.len(), 1, "{pattern:?}");
                    }
                }
                if filter.may_match(mask) {
                    continue;
                }
                skipped += 1;
                let starts: Vec<usize> = if uses_g {
                    line.char_indices()
                        .map(|(i, _)| i)
                        .chain([line.len()])
                        .collect()
                } else {
                    vec![0]
                };
                for start in starts {
                    // `None` is an Oniguruma error, such as its retry limit.
                    let found = regex.search(line, start, &mut region, &mut stack);
                    assert!(
                        matches!(found, None | Some(None)),
                        "{pattern:?} skipped {line:?} from {start}"
                    );
                }
            }
        }
        eprintln!("skipped {skipped} of {checked} pattern-line pairs");
        assert!(skipped > checked / 4, "{skipped} of {checked}");
        assert!(CharMask::ALL.contains_all(CharMask::of("ok")));
    }
}
