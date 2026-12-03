//! HTML rendering, ported from Shiki's `tokensToHast` and the escaping rules
//! of `hast-util-to-html`.

use crate::options::HighlightOptions;
use crate::tokens::{BorrowedTokens, Token};

/// Escapes text content: `&` and `<`, as hexadecimal references.
pub(crate) fn escape_text(text: &str, out: &mut String) {
    escape(out, text, |byte| match byte {
        b'&' => Some("&#x26;"),
        b'<' => Some("&#x3C;"),
        _ => None,
    });
}

/// Escapes a double quoted attribute value.
pub(crate) fn escape_attribute(out: &mut String, text: &str) {
    escape(out, text, |byte| match byte {
        b'&' => Some("&#x26;"),
        b'"' => Some("&#x22;"),
        b'\'' => Some("&#x27;"),
        b'`' => Some("&#x60;"),
        _ => None,
    });
}

fn escape(out: &mut String, text: &str, entity: impl Fn(u8) -> Option<&'static str>) {
    let mut start = 0;
    for (i, byte) in text.bytes().enumerate() {
        if let Some(entity) = entity(byte) {
            // ASCII delimiters always fall on UTF-8 boundaries.
            out.push_str(&text[start..i]);
            out.push_str(entity);
            start = i + 1;
        }
    }
    out.push_str(&text[start..]);
}

fn attribute(out: &mut String, name: &str, value: &str) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    escape_attribute(out, value);
    out.push('"');
}

/// Renders tokens to the `<pre class="shiki">` markup of Shiki.
pub(crate) fn tokens_to_html(result: &BorrowedTokens<'_>, options: &HighlightOptions) -> String {
    if !options.transformers.is_empty() {
        return crate::transformers::tokens_to_html(result, options);
    }
    let mut out = String::with_capacity(
        result
            .tokens
            .iter()
            .map(|l| l.iter().map(|t| t.content.len() + 32).sum::<usize>() + 24)
            .sum::<usize>()
            + 128,
    );
    out.push_str("<pre class=\"shiki ");
    escape_attribute(&mut out, &result.theme_name);
    out.push('"');
    pre_attributes(&mut out, result, options);
    out.push_str("><code>");
    for (idx, line) in result.tokens.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str("<span class=\"line\">");
        for token in line {
            write_token(&mut out, token, token.content);
        }
        out.push_str("</span>");
    }
    out.push_str("</code></pre>");
    out
}

/// One token: a `<span>` with its style, if any.
pub(crate) fn write_token(out: &mut String, token: &Token<'_>, text: &str) {
    out.push_str("<span");
    if token.has_style() {
        out.push_str(" style=\"");
        token.write_style(out, escape_attribute);
        out.push('"');
    }
    out.push('>');
    escape_text(text, out);
    out.push_str("</span>");
}

/// The `style` and `tabindex` attributes of `<pre>`.
pub(crate) fn pre_attributes(
    out: &mut String,
    result: &BorrowedTokens<'_>,
    options: &HighlightOptions,
) {
    if options.root_style {
        if let Some(style) = &result.root_style {
            attribute(out, "style", style);
        } else {
            out.push_str(" style=\"background-color:");
            escape_attribute(out, &result.bg);
            out.push_str(";color:");
            escape_attribute(out, &result.fg);
            out.push('"');
        }
    }
    if let Some(tabindex) = &options.tabindex {
        attribute(out, "tabindex", tabindex);
    }
}
