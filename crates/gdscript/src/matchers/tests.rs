//! Matcher expectations, each checked against Python's `regex` on the pattern lark compiles.

use super::*;

fn m(matcher: Matcher, text: &str) -> Option<&str> {
    match_at(matcher, text).map(|len| &text[..len])
}

/// Asserts that each matcher matches exactly the expected prefix of its text, or nothing.
fn assert_matches(cases: &[(Matcher, &str, Option<&str>)]) {
    for &(matcher, text, expected) in cases {
        assert_eq!(m(matcher, text), expected, "{matcher:?} on {text:?}");
    }
}

#[test]
fn strings_stop_at_the_first_unescaped_quote() {
    assert_matches(&[
        (Matcher::RegularString, r#""a\\" + "b""#, Some(r#""a\\""#)),
        (Matcher::RegularString, r#""a\"b" x"#, Some(r#""a\"b""#)),
        (Matcher::RegularString, r#""\\\"" x"#, Some(r#""\\\"""#)),
        (Matcher::RegularString, "\"\" x", Some("\"\"")),
        (Matcher::RegularString, "\"\"\"doc\"\"\"", None),
        (Matcher::RegularString, "\"a\nb\"", None),
        (Matcher::RegularRString, "R'x' y", Some("R'x'")),
        (Matcher::LongString, "'''a\n'b'''' x", Some("'''a\n'b'''")),
        (
            Matcher::LongRString,
            "r\"\"\"\\\"\"\"\"\"\" x",
            Some("r\"\"\"\\\"\"\"\""),
        ),
    ]);
}

#[test]
fn numbers_take_lark_alternatives_in_order() {
    assert_matches(&[
        (Matcher::Number, "1e5.5", Some("1e5")),
        (Matcher::Number, "1.e5x", Some("1.e5")),
        (Matcher::Number, "1.x", Some("1.")),
        (Matcher::Number, "-.5e", Some("-.5")),
        (Matcher::Number, "1_000e+", Some("1_000")),
        (Matcher::Number, "+.", None),
        (Matcher::Hex, "-0x_1", None),
        (Matcher::Bin, "0b01_2", Some("0b01_")),
    ]);
}

#[test]
fn type_hints_take_brackets_whole_or_not_at_all() {
    assert_matches(&[
        (Matcher::TypeHint, "Array[int] =", Some("Array[int]")),
        (
            Matcher::TypeHint,
            "Dictionary[A.B , C . D]",
            Some("Dictionary[A.B , C . D]"),
        ),
        (Matcher::TypeHint, "Array[int", Some("Array")),
        (Matcher::TypeHint, "a . b", Some("a . b")),
        (Matcher::TypeHint, "a .  b", Some("a")),
        (Matcher::TypeHint, "a. 1", Some("a")),
        (Matcher::TypeHint, "A[B, ]", Some("A")),
    ]);
}

#[test]
fn numbers_cover_each_lark_alternative() {
    assert_matches(&[
        (Matcher::Number, "12_3 x", Some("12_3")),
        (Matcher::Number, "1e5e5", Some("1e5")),
        (Matcher::Number, "1.5e+2x", Some("1.5e+2")),
        (Matcher::Number, "1.5e", Some("1.5")),
        (Matcher::Number, ".5e3", Some(".5e3")),
        (Matcher::Number, "-.5e-1x", Some("-.5e-1")),
        (Matcher::Number, "+1e x", Some("+1")),
        (Matcher::Number, "1.2.3", Some("1.2")),
    ]);
    for text in ["", "-", "e5", ".", "-.e5", ".x", "_1"] {
        assert_eq!(m(Matcher::Number, text), None, "{text:?}");
    }
}

#[test]
fn type_hints_fall_back_to_the_bare_name() {
    assert_matches(&[
        (Matcher::TypeHint, "A x", Some("A")),
        (Matcher::TypeHint, "A[B]", Some("A[B]")),
        (Matcher::TypeHint, "A[B,C]", Some("A[B,C]")),
        (Matcher::TypeHint, "A[B ,C]", Some("A[B ,C]")),
        (Matcher::TypeHint, "A[B, C]", Some("A[B, C]")),
    ]);
    for text in [
        "A[]", "A[B C]", "A[B,", "A[B,C", "A[B,C.]", "A[B,C D]", "A[B  ,C]",
    ] {
        assert_eq!(m(Matcher::TypeHint, text), Some("A"), "{text:?}");
    }
    for text in ["", "1a", "[B]", " A"] {
        assert_eq!(m(Matcher::TypeHint, text), None, "{text:?}");
    }
}

#[test]
fn newlines_absorb_comments_and_indentation() {
    assert_eq!(m(Matcher::Newline, "# c\r\n\t x"), Some("# c\r\n\t "));
    assert_eq!(m(Matcher::Newline, "\r x"), None);
    assert_eq!(m(Matcher::LineCont, "\\ \x0c\r\nx"), Some("\\ \x0c\r\n"));
    assert_eq!(m(Matcher::Name, "héllo_1 x"), Some("héllo_1"));
    assert_eq!(m(Matcher::Name, "1a"), None);
}

const ALL: [Matcher; 14] = [
    Matcher::WsInline,
    Matcher::Hex,
    Matcher::Bin,
    Matcher::TypeHint,
    Matcher::Number,
    Matcher::LongString,
    Matcher::LongRString,
    Matcher::RegularString,
    Matcher::RegularRString,
    Matcher::Newline,
    Matcher::Comment,
    Matcher::LineCont,
    Matcher::Name,
    Matcher::Anything,
];

/// The lexer skips a terminal whose `can_start` rejects the first byte, so that must never hide a match.
#[test]
fn can_start_admits_every_match() {
    let suffixes = [
        "", "a", "1", "x1", "b0", "\"\"\"", "'''", "\"x\"", "'x'", "\n", " ", ".5", "e1", "ok]",
    ];
    let firsts = (0u8..128).map(char::from).chain(['é', '日', '\u{37a}']);
    let texts = firsts.flat_map(|first| suffixes.map(move |suffix| format!("{first}{suffix}")));
    for text in texts {
        let class = (text.as_bytes()[0] as usize).min(NON_ASCII);
        for matcher in ALL.into_iter().filter(|&m| match_at(m, &text).is_some()) {
            assert!(can_start(matcher, class), "{matcher:?} matches {text:?}");
        }
    }
}
