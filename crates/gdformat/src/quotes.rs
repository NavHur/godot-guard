//! String literals rewritten with the quotes gdformat prefers, without changing their value.
//! gdtoolkit replaces text without reading escapes, so some of its literals don't parse or change value.

const LONG_QUOTE: &str = "'''";

/// A string literal, `"""` ones and those holding a newline between `'''` as written.
pub(crate) fn string_literal(literal: &str) -> String {
    match long_body(literal) {
        Some(body) if body.contains('\n') => literal.to_owned(),
        Some(body) => requoted(body, '\''),
        None if literal.starts_with("\"\"\"") => literal.to_owned(),
        None => requoted(short_body(literal), first_char(literal)),
    }
}

/// A raw string literal without its `r`. A backslash is part of its value, so its text never changes:
/// a quote that the text holds unescaped cannot enclose it.
pub(crate) fn raw_string_literal(literal: &str) -> String {
    let long = long_body(literal);
    if literal.starts_with("\"\"\"") || long.is_some_and(|body| body.contains('\n')) {
        return literal.to_owned();
    }
    let body = long.unwrap_or_else(|| short_body(literal));
    ['"', '\'']
        .into_iter()
        .find(|quote| !holds_bare(body, *quote))
        .map_or_else(
            || literal.to_owned(),
            |quote| format!("{quote}{body}{quote}"),
        )
}

fn long_body(literal: &str) -> Option<&str> {
    literal.strip_prefix(LONG_QUOTE)?.strip_suffix(LONG_QUOTE)
}

fn short_body(literal: &str) -> &str {
    &literal[1..literal.len() - 1]
}

fn first_char(literal: &str) -> char {
    literal.chars().next().expect("an empty string literal")
}

/// `"`, or `'` when the text holds more `"` than `'`.
fn preferred_quote(body: &str) -> char {
    if body.matches('"').count() <= body.matches('\'').count() {
        '"'
    } else {
        '\''
    }
}

/// `body`, written between `source` quotes, between the preferred ones: `source` loses the escape it no
/// longer needs, and the new quote gains one.
fn requoted(body: &str, source: char) -> String {
    let target = preferred_quote(body);
    let mut literal = String::from(target);
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => push_escape(&mut literal, chars.next(), source, target),
            c if c == target => literal.extend(['\\', c]),
            c => literal.push(c),
        }
    }
    literal.push(target);
    literal
}

/// Writes the escape of `escaped`, bare when it only escaped the `source` quote, which `target` replaces.
fn push_escape(literal: &mut String, escaped: Option<char>, source: char, target: char) {
    if source == target || escaped != Some(source) {
        literal.push('\\');
    }
    literal.extend(escaped);
}

/// Whether `body` holds `quote` without a backslash before it.
fn holds_bare(body: &str, quote: char) -> bool {
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == quote {
            return true;
        }
    }
    false
}
