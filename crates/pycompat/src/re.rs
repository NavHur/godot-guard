//! Python's `re` syntax, rewritten for the `regex` and `fancy-regex` crates.

/// `pattern` with the parts those crates read differently written so that they match what Python matches:
/// `\<`, `\>` and the `{` in `\b{start}` are plain characters, not word edges, and a set holds only characters,
/// ranges and classes such as `\w`, where `[`, `&&`, `--` and `~~` would nest and combine sets.
pub fn to_rust(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some(c) = rest.chars().next() {
        if let Some((set, after)) = rust_set(rest) {
            out.push_str(&set);
            rest = after;
            continue;
        }
        let (atom, after) = split_atom(rest, c);
        out.push_str(match atom {
            r"\<" => "<",
            r"\>" => ">",
            r"\b" if after.starts_with('{') => r"\b\",
            atom => atom,
        });
        rest = after;
    }
    out
}

/// The first character of `text`, `first`, with the rest of the escape it starts, and what follows them.
fn split_atom(text: &str, first: char) -> (&str, &str) {
    let rest = &text[first.len_utf8()..];
    let Some(escaped) = rest.chars().next().filter(|_| first == '\\') else {
        return text.split_at(first.len_utf8());
    };
    let digits = match escaped {
        'x' => 2,
        'u' => 4,
        'U' => 8,
        _ => 0,
    };
    let code = rest.bytes().skip(escaped.len_utf8()).take(digits);
    let code = code.take_while(u8::is_ascii_hexdigit).count();
    text.split_at(first.len_utf8() + escaped.len_utf8() + code)
}

/// The set that opens `text`, rewritten, and what follows it. None without one, or when it never closes.
fn rust_set(text: &str) -> Option<(String, &str)> {
    let body = text.strip_prefix('[')?;
    let (mut out, mut rest) = match body.strip_prefix('^') {
        Some(rest) => ("[^".to_owned(), rest),
        None => ("[".to_owned(), body),
    };
    let opening = out.len();
    loop {
        let first = rest.chars().next()?;
        if first == ']' && out.len() > opening {
            out.push(']');
            return Some((out, &rest[1..]));
        }
        let (atom, after) = split_atom(rest, first);
        push_literal(&mut out, atom);
        rest = after;
        // A `-` that ends the set stands for itself; any other one after a member makes a range.
        if let Some(end) = rest.strip_prefix('-').filter(|end| !end.starts_with(']')) {
            let (atom, after) = split_atom(end, end.chars().next()?);
            out.push('-');
            push_literal(&mut out, atom);
            rest = after;
        }
    }
}

/// One member of a set, its punctuation escaped; an escape stays as it is written.
fn push_literal(out: &mut String, atom: &str) {
    if atom.len() == 1 && atom.starts_with(|c: char| c.is_ascii_punctuation()) {
        out.push('\\');
    }
    out.push_str(atom);
}

#[cfg(test)]
mod tests {
    use super::to_rust;

    #[test]
    fn escaped_angle_brackets_are_plain_characters() {
        assert_eq!(to_rust(r"a \< b\>"), "a < b>");
        assert_eq!(to_rust(r"\\<"), r"\\<");
        assert_eq!(to_rust(r"\b{start}"), r"\b\{start}");
    }

    #[test]
    fn a_set_holds_only_characters_ranges_and_classes() {
        for (python, rust) in [
            ("[&&|]", r"[\&\&\|]"),
            ("[a-z_]", r"[a-z\_]"),
            (r"[\w.-]", r"[\w\.\-]"),
            ("[--9]", r"[\--9]"),
            ("[+--]", r"[\+-\-]"),
            ("[a-c-e]", r"[a-c\-e]"),
            (r"[0-\x39--/]", r"[0-\x39\--\/]"),
            ("[[:alpha:]]", r"[\[\:alpha\:]]"),
            ("[^]a]b", r"[^\]a]b"),
            (r"[\]\<]", r"[\]\<]"),
            ("[é-ü]", "[é-ü]"),
        ] {
            assert_eq!(to_rust(python), rust, "{python}");
        }
    }

    #[test]
    fn what_never_closes_is_left_for_the_compiler_to_refuse() {
        for pattern in ["[ab", "[]", "[a-", "[", "a\\", r"[\", r"\x4", r"\xé"] {
            assert_eq!(to_rust(pattern), pattern);
        }
    }

    #[test]
    fn everything_else_stays_as_written() {
        let pattern = r"(?i)\bget_node\(\s*'(\.\./){2,}|\$|^x{,3}é\.";
        assert_eq!(to_rust(pattern), pattern);
    }
}
