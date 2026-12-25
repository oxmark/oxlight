//! Scope selectors (`source.js - comment, L:text.html`), ported from `matcher.ts`.

/// A list of names that scopes must match in order, with any scopes between.
pub(crate) type Names = Vec<String>;

/// The [`Names`] of a [`Matcher`] are kept apart, in a list shared by several
/// matchers: how many names of each list a scope stack matches is enough to
/// evaluate them, and is known from the parent stack and the last scope.
#[derive(Debug, Clone)]
pub(crate) enum Matcher {
    /// The index of a list of names.
    Names(usize),
    Not(Option<Box<Matcher>>),
    And(Vec<Matcher>),
    Or(Vec<Matcher>),
}

impl Matcher {
    /// Whether the scopes match, given `matched[i]`, how many names of
    /// `names[i]` they match.
    pub fn matches(&self, names: &[Names], matched: &[usize]) -> bool {
        match self {
            Matcher::Names(i) => matched[*i] == names[*i].len(),
            Matcher::Not(inner) => inner.as_ref().is_some_and(|m| !m.matches(names, matched)),
            Matcher::And(all) => all.iter().all(|m| m.matches(names, matched)),
            Matcher::Or(any) => any.iter().any(|m| m.matches(names, matched)),
        }
    }
}

/// A selector alternative with its priority (`L:` is -1, `R:` is 1).
#[derive(Debug, Clone)]
pub(crate) struct MatcherWithPriority {
    pub matcher: Matcher,
    pub priority: i32,
}

/// Parses a selector into its comma separated alternatives, and adds its lists
/// of names to `names`.
pub(crate) fn create_matchers(selector: &str, names: &mut Vec<Names>) -> Vec<MatcherWithPriority> {
    let mut parser = SelectorParser {
        tokens: tokenize(selector),
        pos: 0,
        names,
    };
    let mut results = Vec::new();
    while parser.peek().is_some() {
        let mut priority = 0;
        if let Some(token) = parser.peek() {
            if token.len() == 2 && token.ends_with(':') {
                priority = match token.as_bytes()[0] {
                    b'R' => 1,
                    b'L' => -1,
                    _ => 0,
                };
                parser.next();
            }
        }
        let matcher = parser.parse_conjunction();
        results.push(MatcherWithPriority { matcher, priority });
        if parser.peek() != Some(",") {
            break;
        }
        parser.next();
    }
    results
}

struct SelectorParser<'a> {
    tokens: Vec<&'a str>,
    pos: usize,
    names: &'a mut Vec<Names>,
}

impl<'a> SelectorParser<'a> {
    fn peek(&self) -> Option<&'a str> {
        self.tokens.get(self.pos).copied()
    }

    fn next(&mut self) {
        self.pos += 1;
    }

    fn parse_operand(&mut self) -> Option<Matcher> {
        let token = self.peek()?;
        if token == "-" {
            self.next();
            let inner = self.parse_operand();
            return Some(Matcher::Not(inner.map(Box::new)));
        }
        if token == "(" {
            self.next();
            let inner = self.parse_inner_expression();
            if self.peek() == Some(")") {
                self.next();
            }
            return Some(inner);
        }
        if is_identifier(token) {
            let mut names = Vec::new();
            while let Some(token) = self.peek().filter(|t| is_identifier(t)) {
                names.push(token.to_string());
                self.next();
            }
            self.names.push(names);
            return Some(Matcher::Names(self.names.len() - 1));
        }
        None
    }

    fn parse_conjunction(&mut self) -> Matcher {
        let mut matchers = Vec::new();
        while let Some(m) = self.parse_operand() {
            matchers.push(m);
        }
        Matcher::And(matchers)
    }

    fn parse_inner_expression(&mut self) -> Matcher {
        let mut matchers = Vec::new();
        loop {
            // `parseConjunction` always returns a matcher in vscode-textmate.
            matchers.push(self.parse_conjunction());
            if matches!(self.peek(), Some("|") | Some(",")) {
                while matches!(self.peek(), Some("|") | Some(",")) {
                    self.next();
                }
            } else {
                break;
            }
        }
        Matcher::Or(matchers)
    }
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_identifier(token: &str) -> bool {
    token.bytes().any(|b| is_word(b) || b == b'.' || b == b':')
}

/// Splits on `([LR]:|[\w\.:][\w\.:\-]*|[\,\|\-\(\)])`, skipping anything else.
fn tokenize(input: &str) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if (b == b'L' || b == b'R') && bytes.get(i + 1) == Some(&b':') {
            tokens.push(&input[i..i + 2]);
            i += 2;
        } else if is_word(b) || b == b'.' || b == b':' {
            let start = i;
            i += 1;
            while i < bytes.len() && (is_word(bytes[i]) || matches!(bytes[i], b'.' | b':' | b'-')) {
                i += 1;
            }
            tokens.push(&input[start..i]);
        } else if matches!(b, b',' | b'|' | b'-' | b'(' | b')') {
            tokens.push(&input[i..i + 1]);
            i += 1;
        } else {
            i += 1;
        }
    }
    tokens
}

/// Adds `scope` to a stack that matches `matched[i]` names of `names[i]`.
/// Returns whether that matches more names.
pub(crate) fn push_scope(names: &[Names], matched: &mut [usize], scope: &str) -> bool {
    let mut changed = false;
    for (names, matched) in names.iter().zip(matched) {
        if names
            .get(*matched)
            .is_some_and(|name| scopes_are_matching(scope, name))
        {
            *matched += 1;
            changed = true;
        }
    }
    changed
}

fn scopes_are_matching(this_scope: &str, scope: &str) -> bool {
    if this_scope.is_empty() {
        return false;
    }
    this_scope == scope
        || (this_scope.len() > scope.len()
            && this_scope.starts_with(scope)
            && this_scope.as_bytes()[scope.len()] == b'.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(selector: &str, scopes: &[&str]) -> bool {
        let mut names = Vec::new();
        let matchers = create_matchers(selector, &mut names);
        let mut matched = vec![0; names.len()];
        for scope in scopes {
            push_scope(&names, &mut matched, scope);
        }
        matchers.iter().any(|x| x.matcher.matches(&names, &matched))
    }

    #[test]
    fn selectors() {
        assert!(m("source.js", &["source.js", "string.quoted"]));
        assert!(m("source string", &["source.js", "string.quoted"]));
        assert!(!m("string source", &["source.js", "string.quoted"]));
        assert!(!m("source.js - string", &["source.js", "string.quoted"]));
        assert!(m("source.js - comment", &["source.js", "string.quoted"]));
        assert!(m("text, source", &["source.js"]));
        assert!(m("(text | source) - comment", &["source.js"]));
        assert!(m("a b a", &["a", "a", "b.c", "a"]));
        assert!(!m("a b a", &["a", "b", "b"]));
        let ms = create_matchers("L:text.html.markdown - (comment | string)", &mut Vec::new());
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].priority, -1);
    }
}
