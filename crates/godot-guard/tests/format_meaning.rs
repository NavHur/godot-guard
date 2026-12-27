//! `format` keeps what a script does. gdtoolkit changes each of these scripts, and its safety check does not
//! look inside getters, setters and class annotations, so there it also writes the change.

mod common;

use common::{Repo, Run};

/// Run `format` on `source`, and return the run and the script it leaves.
fn format(source: &str) -> (Run, String) {
    let repo = Repo::new(
        &[("a.gd", source)],
        Some("rules:\n  analyzer-config: off\n"),
    );
    let ran = repo.run(&["format"]);
    let script = std::fs::read_to_string(repo.path("a.gd")).unwrap();
    (ran, script)
}

fn assert_kept(name: &str, source: &str) {
    let (ran, script) = format(source);
    assert_eq!(ran.status, 0, "{name}: {}", ran.stderr);
    assert_eq!(script, source, "{name}");
}

/// Godot reads `-2 ** 2` as `(-2) ** 2`, which is 4, and `- 2 ** 2` as `-(2 ** 2)`, which is -4.
#[test]
fn a_minus_stays_apart_from_the_number_that_starts_its_operand() {
    for (name, source) in [
        ("a getter", "var x:\n\tget:\n\t\treturn - 2 ** 2\n"),
        (
            "a setter",
            "var x:\n\tset(value):\n\t\tx = - 2.5 ** value\n",
        ),
        ("an annotation", "@export_range(- 2 ** 2, 8) var x = 1\n"),
        ("a function", "func f():\n\treturn 1 - - 0x10 ** 2\n"),
        ("two minuses", "func f():\n\treturn -- 2 ** 2\n"),
        ("a type test", "func f():\n\treturn - 2 is int\n"),
    ] {
        assert_kept(name, source);
    }
}

/// The folded layout must keep the minus apart too, whether or not the safety check would catch a change.
#[test]
fn a_folded_minus_stays_apart_from_the_number_that_starts_its_operand() {
    let long = "a".repeat(50);
    let cases = [
        (
            "a power one column too long",
            22,
            "var x:\n\tget:\n\t\treturn - 2 ** 2\n".to_owned(),
            "-(",
        ),
        (
            "a call",
            100,
            format!("func f():\n\treturn - 2.5.foo({long}, {long})\n"),
            "- 2.5.foo(",
        ),
        (
            "a call one column too long to fold at its arguments",
            17,
            "var x = - 2.5.foo(a, b)\n".to_owned(),
            "-(",
        ),
        (
            "a subscript",
            100,
            format!("func f():\n\treturn - 2 [{long} + {long}]\n"),
            "- 2[",
        ),
    ];
    for (name, line_length, source, written) in cases {
        for safety_checks in [true, false] {
            let gdformatrc =
                format!("line_length: {line_length}\nsafety_checks: {safety_checks}\n");
            let repo = Repo::new(
                &[("a.gd", &source), ("gdformatrc", &gdformatrc)],
                Some("rules:\n  analyzer-config: off\n"),
            );
            let ran = repo.run(&["format"]);
            let script = std::fs::read_to_string(repo.path("a.gd")).unwrap();
            assert_eq!(ran.status, 0, "{name}: {}", ran.stderr);
            assert!(script.contains(written), "{name}: {script}");
        }
    }
}

/// A name cannot fold, so the line stays too long.
#[test]
fn a_minus_before_a_name_too_long_for_its_line_is_kept() {
    let name = "a".repeat(100);
    assert_kept("a value", &format!("var x = -{name}\n"));
    assert_kept("an item", &format!("var x = [\n\t1,\n\t-{name},\n]\n"));
}

/// Writing each operand twice would take 2 to the power of 30 steps here.
#[test]
fn a_minus_before_many_nested_parentheses_is_written_once_each() {
    let (open, close) = ("-(".repeat(30), ")".repeat(30));
    assert_kept("nested", &format!("var x = {open}a{close}\n"));
}

#[test]
fn a_minus_joins_the_number_that_is_its_whole_operand() {
    let (ran, script) = format(
        "var x = - 0b11\nvar y:\n\tget:\n\t\tmatch x:\n\t\t\t- 1:\n\t\t\t\treturn - 0x10\n\t\treturn - 2.5\n",
    );
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert_eq!(
        script,
        "var x = -0b11\nvar y:\n\tget:\n\t\tmatch x:\n\t\t\t-1:\n\t\t\t\treturn -0x10\n\t\treturn -2.5\n"
    );
}

/// `format` writes these calls on one line, which must not cost them the comma the safety check looks for.
#[test]
fn a_call_written_on_one_line_keeps_its_trailing_comma() {
    for (name, call, rest) in [
        ("before a lambda", "f(1, 2,)", ".g(func(): pass)"),
        ("in an assignment's target", "f(1, 2,)", ".x = value"),
    ] {
        let folded = call.replace("1, 2,", "\n\t\t\t1,\n\t\t\t2,\n\t\t");
        let (ran, script) = format(&format!("var x:\n\tset(value):\n\t\t{folded}{rest}\n"));
        assert_eq!(ran.status, 0, "{name}: {}", ran.stderr);
        let expected = format!("var x:\n\tset(value):\n\t\t{call}{rest}\n");
        assert_eq!(script, expected, "{name}");
        assert_kept(name, &format!("func f(value):\n\t{call}{rest}\n"));
    }
}

#[test]
fn a_multi_line_string_keeps_its_text() {
    for (name, source) in [
        (
            "subscripted in a getter",
            "var x:\n\tget:\n\t\treturn \"\"\"a\n  b\"\"\"[0]\n",
        ),
        (
            "subscripted in a function",
            "func f():\n\treturn \"\"\"a\nb\"\"\"[0]\n",
        ),
        (
            "as a subscript",
            "var x:\n\tset(value):\n\t\tx = value[\"\"\"a\n  b\"\"\"][0]\n",
        ),
        (
            "holding a line separator that Godot does not end a line at",
            "var x:\n\tget:\n\t\treturn \"\"\"a\u{2028}b\nc\u{c}d\"\"\"\n",
        ),
        (
            "holding only such a separator",
            "@export_custom(0, \"\"\"a\u{85}b\"\"\") var x = 1\n",
        ),
        (
            "with spaces at the end of its first line, after an annotation",
            "@export_multiline var x = \"\"\"a  \nb\"\"\"\n",
        ),
    ] {
        assert_kept(name, source);
    }
}

#[test]
fn a_comment_stays_on_its_line_below_an_unusual_line_separator() {
    assert_kept(
        "after a string",
        "var a = \"\"\"x\u{2028}y\"\"\"\nvar b = 1  # why\n\n\nfunc f():\n\t# first\n\tpass\n",
    );
}

#[test]
fn an_annotation_with_no_statement_after_it_is_kept() {
    for (name, source) in [
        ("after a variable", "var x = 1\n@export\n"),
        ("alone in the script", "@static_unload\n"),
        ("several", "var x = 1\n\n# why\n@export\n@onready\n"),
        (
            "at the end of a class",
            "class A:\n\tvar x = 1\n\t@export\n\n\nvar y = 2\n",
        ),
    ] {
        assert_kept(name, source);
    }
}

#[test]
fn an_inline_property_body_still_moves_below_its_variable() {
    let (ran, script) = format(
        "var a: set = f, get = g\nstatic var b: int = 1: get = g\nclass C:\n\tvar c := 1: set = f\n",
    );
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert_eq!(
        script,
        "var a:\n\tset = f,\n\tget = g\nstatic var b: int = 1:\n\tget = g\n\n\nclass C:\n\tvar c := 1:\n\t\tset = f\n"
    );
}
