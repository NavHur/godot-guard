//! Python's `re` syntax, rewritten for the `regex` and `fancy-regex` crates.

use std::borrow::Cow;

/// `pattern` with the parts those crates read differently written so that they match what Python matches:
/// word edges, sets, octal escapes and comments. The error says what has no such form.
pub fn to_rust(pattern: &str) -> Result<String, &'static str> {
    let mut out = String::with_capacity(pattern.len());
    // Whether verbose mode is on, per group that is open.
    let mut verbose = vec![false];
    let mut rest = pattern;
    while !rest.is_empty() {
        rest = rewrite(rest, &mut out, &mut verbose)?;
    }
    Ok(out)
}

/// Rewrite the comment, set or atom that opens `text` onto `out`, and return what follows it.
fn rewrite<'a>(
    text: &'a str,
    out: &mut String,
    verbose: &mut Vec<bool>,
) -> Result<&'a str, &'static str> {
    if let Some((kept, after)) = comment(text, verbose.last() == Some(&true)) {
        out.push_str(kept);
        return Ok(after);
    }
    if let Some((set, after)) = rust_set(text)? {
        out.push_str(&set);
        return Ok(after);
    }
    track_group(text, verbose);
    rewrite_atom(text, out)
}

/// What stands for the comment that opens `text`, and what follows the comment.
fn comment(text: &str, verbose: bool) -> Option<(&'static str, &str)> {
    if let Some(body) = text.strip_prefix("(?#") {
        return after_atom(body, ")").map(|after| ("(?#)", after));
    }
    let body = text.strip_prefix('#').filter(|_| verbose)?;
    Some(("\n", after_atom(body, "\n").unwrap_or("")))
}

/// What follows the first atom of `text` that is `end`; an escape is one atom.
fn after_atom<'a>(text: &'a str, end: &str) -> Option<&'a str> {
    let mut rest = text;
    while !rest.is_empty() {
        let (atom, after) = split_atom(rest);
        if atom == end {
            return Some(after);
        }
        rest = after;
    }
    None
}

/// Open or close the group that `text` does.
fn track_group(text: &str, verbose: &mut Vec<bool>) {
    if text.starts_with(')') && verbose.len() > 1 {
        verbose.pop();
    }
    let Some(current) = verbose.last_mut().filter(|_| text.starts_with('(')) else {
        return;
    };
    let (inside, global) = group_flags(text, *current);
    // `(?x)` sets the flag where it stands, not only up to its own `)`.
    if global {
        *current = inside;
    }
    verbose.push(inside);
}

/// Whether verbose mode is on inside the group that opens `text`, and whether the group only sets flags.
fn group_flags(text: &str, verbose: bool) -> (bool, bool) {
    let Some(body) = text.strip_prefix("(?") else {
        return (verbose, false);
    };
    let end = body.find(|c| !"aiLmsux-".contains(c)).unwrap_or(body.len());
    let (flags, tail) = body.split_at(end);
    let (on, off) = flags.split_once('-').unwrap_or((flags, ""));
    let inside = (verbose || on.contains('x')) && !off.contains('x');
    (inside, tail.starts_with(')'))
}

fn rewrite_atom<'a>(text: &'a str, out: &mut String) -> Result<&'a str, &'static str> {
    let (atom, after) = rust_atom(text, false)?;
    match &*atom {
        r"\<" => out.push('<'),
        r"\>" => out.push('>'),
        r"\b" | r"\B" if after.starts_with('{') => {
            if opens_repeat(after) {
                return Err("nothing to repeat");
            }
            out.push_str(&atom);
            out.push('\\');
        }
        atom => out.push_str(atom),
    }
    Ok(after)
}

/// Whether `text` opens with a repeat count such as `{2}` or `{,3}`; other braces are plain characters.
fn opens_repeat(text: &str) -> bool {
    let Some(body) = text.strip_prefix('{').filter(|body| !body.starts_with('}')) else {
        return false;
    };
    let digit = |c: char| c.is_ascii_digit();
    let rest = body.trim_start_matches(digit);
    let rest = rest
        .strip_prefix(',')
        .map_or(rest, |rest| rest.trim_start_matches(digit));
    rest.starts_with('}')
}

/// The atom that opens `text` as those crates write it, and what follows it.
fn rust_atom(text: &str, in_set: bool) -> Result<(Cow<'_, str>, &str), &'static str> {
    if let Some((value, after)) = octal(text, in_set) {
        return Ok((format!(r"\x{{{value:x}}}").into(), after));
    }
    let (atom, after) = split_atom(text);
    if atom == r"\N" {
        return Err(r"\N{name} is not supported; write the character, or its \uXXXX escape");
    }
    Ok((atom.into(), after))
}

/// The value of the octal escape that opens `text`. Outside a set, `\1` and `\12` name groups instead.
fn octal(text: &str, in_set: bool) -> Option<(u8, &str)> {
    let body = text.strip_prefix('\\')?;
    let length = body
        .bytes()
        .take(3)
        .take_while(|byte| (b'0'..=b'7').contains(byte))
        .count();
    if !(in_set || body.starts_with('0') || length == 3) {
        return None;
    }
    let value = u8::from_str_radix(&body[..length], 8).ok()?;
    Some((value, &body[length..]))
}

/// The first character of `text` with the rest of the escape it starts, and what follows them.
fn split_atom(text: &str) -> (&str, &str) {
    let mut chars = text.chars();
    let first = chars.next();
    let Some(escaped) = chars.next().filter(|_| first == Some('\\')) else {
        return text.split_at(first.map_or(0, char::len_utf8));
    };
    let digits = match escaped {
        'x' => 2,
        'u' => 4,
        'U' => 8,
        _ => 0,
    };
    let code = chars.as_str().bytes().take(digits);
    let code = code.take_while(u8::is_ascii_hexdigit).count();
    text.split_at(1 + escaped.len_utf8() + code)
}

/// The set that opens `text`, rewritten, and what follows it. None without one, or when it never closes.
fn rust_set(text: &str) -> Result<Option<(String, &str)>, &'static str> {
    let Some(body) = text.strip_prefix('[') else {
        return Ok(None);
    };
    let (mut out, mut rest) = match body.strip_prefix('^') {
        Some(rest) => ("[^".to_owned(), rest),
        None => ("[".to_owned(), body),
    };
    let opening = out.len();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix(']').filter(|_| out.len() > opening) {
            out.push(']');
            return Ok(Some((out, after)));
        }
        rest = push_member(&mut out, rest)?;
    }
    Ok(None)
}

/// One character or range of a set, rewritten onto `out`; returns what follows it.
fn push_member<'a>(out: &mut String, text: &'a str) -> Result<&'a str, &'static str> {
    let (atom, rest) = rust_atom(text, true)?;
    push_literal(out, &atom);
    // A `-` that ends the set stands for itself; any other one after a member makes a range.
    let range_end = rest
        .strip_prefix('-')
        .filter(|end| !end.is_empty() && !end.starts_with(']'));
    let Some(end) = range_end else {
        return Ok(rest);
    };
    let (atom, after) = rust_atom(end, true)?;
    out.push('-');
    push_literal(out, &atom);
    Ok(after)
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

    fn rust(pattern: &str) -> String {
        to_rust(pattern).expect("a pattern with a Rust form")
    }

    #[test]
    fn escaped_angle_brackets_are_plain_characters() {
        assert_eq!(rust(r"a \< b\>"), "a < b>");
        assert_eq!(rust(r"\\<"), r"\\<");
        assert_eq!(rust(r"\b{start}"), r"\b\{start}");
        assert_eq!(rust(r"\B{start}"), r"\B\{start}");
        assert_eq!(rust(r"\b{}"), r"\b\{}");
    }

    #[test]
    fn a_set_holds_only_characters_ranges_and_classes() {
        for (python, expected) in [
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
            assert_eq!(rust(python), expected, "{python}");
        }
    }

    #[test]
    fn what_never_closes_is_left_for_the_compiler_to_refuse() {
        for pattern in ["[ab", "[]", "[a-", "[", "a\\", r"[\", r"\x4", r"\xé"] {
            assert_eq!(rust(pattern), pattern);
        }
    }

    #[test]
    fn everything_else_stays_as_written() {
        let pattern = r"(?i)\bget_node\(\s*'(\.\./){2,}|\$|^x{,3}é\.";
        assert_eq!(rust(pattern), pattern);
    }

    #[test]
    fn octal_escapes_are_characters_and_group_numbers_stay() {
        for (python, expected) in [
            (r"\101\0\074", r"\x{41}\x{0}\x{3c}"),
            (r"[\076\0\1]", r"[\x{3e}\x{0}\x{1}]"),
            (r"[\60-\71]", r"[\x{30}-\x{39}]"),
            (r"(a)\1\12 \\101", r"(a)\1\12 \\101"),
        ] {
            assert_eq!(rust(python), expected, "{python}");
        }
    }

    #[test]
    fn a_comment_opens_no_set() {
        for (python, expected) in [
            ("(?# [\\) )[&&]", r"(?#)[\&\&]"),
            ("(?x)# [\n[&&]", "(?x)\n[\\&\\&]"),
            ("(?x:# [\n)#[&&]", "(?x:\n)#[\\&\\&]"),
            ("(?x)(?-x:#[&&])# [", "(?x)(?-x:#[\\&\\&])\n"),
            ("(?x)((?i)a)# [", "(?x)((?i)a)\n"),
        ] {
            assert_eq!(rust(python), expected, "{python}");
        }
    }

    #[test]
    fn what_python_refuses_or_has_no_rust_form_is_an_error() {
        for pattern in [r"\b{1,2}x", r"\B{2}", r"\N{SNOWMAN}", r"[\N{SNOWMAN}]"] {
            assert!(to_rust(pattern).is_err(), "{pattern}");
        }
    }
}
