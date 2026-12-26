//! `format` ends a multi-line lambda where Godot does. gdtoolkit puts a nested closing bracket on a line of
//! its own after the lambda, which Godot cannot parse.

mod common;

use common::Repo;

/// A name, the statements of `f`, and how `format` writes them.
const CASES: &[(&str, &str, &str)] = &[
    (
        "a chained call",
        r#"
self.foo(func():
	print(1)
	print(2)
).foo(1)"#,
        r#"
(
	self
	. foo(
		func():
			print(1)
			print(2),
	)
	. foo(1)
)"#,
    ),
    (
        "a nested call",
        r#"
foo(foo(func():
	print(1)
	print(2)
))"#,
        r#"
foo(
	foo(
		func():
			print(1)
			print(2),
	)
)"#,
    ),
    (
        "a bracket at the statement's indentation, which ends the lambda",
        r#"
foo(func():
	print(1)
	print(2)
)"#,
        r#"
foo(
	func():
		print(1)
		print(2)
)"#,
    ),
    (
        "a lambda on one line, which ends with the line",
        r#"
foo(foo(func(): print("a string that is long enough to put every bracket on a line of its own.")), 2, 3)"#,
        r#"
foo(
	foo(
		func(): print("a string that is long enough to put every bracket on a line of its own.")
	),
	2,
	3
)"#,
    ),
    (
        "a nested dictionary",
        r#"
foo({"a": func():
	print(1)
	print(2)
})"#,
        r#"
foo(
	{
		"a":
		func():
			print(1)
			print(2),
	}
)"#,
    ),
    (
        "an operator chain, whose parentheses take no comma",
        r#"
foo(foo(1 if true else func():
	print(1)
	print(2)
))"#,
        r#"
foo(
	foo(
		(
			1
			if true
			else func():
				print(1)
				print(2))
	)
)"#,
    ),
    (
        "a match, which only a dedent ends",
        r#"
foo(foo(func():
	match 1:
		1:
			print(2)
))"#,
        r#"
foo(
	foo(
		func():
			match 1:
				1:
					print(2)
,
	)
)"#,
    ),
    (
        "a comment at the end of the body",
        r#"
foo(func():
	print(1)
	print(2) # two
	# after
, 2)"#,
        r#"
foo(
	func():
		print(1)
		print(2),  # two
		# after
	2
)"#,
    ),
    (
        "a multi-line string that looks like a comment",
        r#"
foo(foo(func():
	print(1)
	var _text = """a
# b"""
))"#,
        r#"
foo(
	foo(
		func():
			print(1)
			var _text = """a
# b""",
	)
)"#,
    ),
    (
        "a parenthesized lambda in a nested call",
        r#"
foo(foo((func():
	print(1)
	print(2)
)))"#,
        r#"
foo(
	foo(
		func():
			print(1)
			print(2),
	)
)"#,
    ),
    (
        "parentheses around the lambda and the call holding it",
        r#"
foo((foo(((func():
	print(1)
	print(2)
)))))"#,
        r#"
foo(
	foo(
		func():
			print(1)
			print(2),
	)
)"#,
    ),
    (
        "a parenthesized lambda as a dictionary value",
        r#"
foo({"a": (func():
	print(1)
	print(2)
)})"#,
        r#"
foo(
	{
		"a":
		func():
			print(1)
			print(2),
	}
)"#,
    ),
    (
        "a subscripted conditional",
        r#"
var q = [(1 if true else func():
	print(1)
	print(2)
)[0]]"#,
        r#"
var q = [
	(
		1
		if true
		else func():
			print(1)
			print(2))[0]
]"#,
    ),
    (
        "a subscripted conditional ending in a match",
        r#"
var q = [(1 if true else func():
	match 1:
		1:
			print(2)
)[0]]"#,
        r#"
var q = [
	(
		1
		if true
		else func():
			match 1:
				1:
					print(2)
)[0]
]"#,
    ),
    (
        "a comment above the entry after a lambda",
        r#"
var q = {
	"a": func():
		print(1)
		print(2),
	# two
	"b": 1,
}"#,
        r#"
var q = {
	"a":
	func():
		print(1)
		print(2),
	# two
	"b": 1,
}"#,
    ),
    (
        "a comment in the body and one above the next entry",
        r#"
var q = {
	a = func():
		print(1)
		print(2),
		# body
	# two
	b = 1,
}"#,
        r#"
var q = {
	a =
	func():
		print(1)
		print(2),
		# body
	# two
	b = 1,
}"#,
    ),
    (
        "comments and blank lines between two lambda entries",
        r#"
var q = {
	"a": func():
		print(1)
		print(2),

		# body

	# two
	"b": func():
		pass,
}"#,
        r#"
var q = {
	"a":
	func():
		print(1)
		print(2),

		# body
	# two
	"b": func(): pass,
}"#,
    ),
    (
        "comments after a match and above the next entry",
        r#"
var q = {
	a = func():
		match 1:
			1:
				print(2)
	,
	# two
	b = 1,
}"#,
        r#"
var q = {
	a =
	func():
		match 1:
			1:
				print(2)
,
	# two
	b = 1,
}"#,
    ),
    (
        "a body comment before the comma of a match",
        r#"
var q = {
	"a": func():
		match 1:
			1:
				print(2)
		# body
	,
	# two
	"b": 1,
}"#,
        r#"
var q = {
	"a":
	func():
		match 1:
			1:
				print(2)
		# body
,
	# two
	"b": 1,
}"#,
    ),
    (
        "comments beside a call that wraps a lambda",
        r#"
var q = {
	a = foo(func():
		print(1)
		print(2)
		# body
	),
	# two
	b = 1,
}"#,
        r#"
var q = {
	a =
	foo(
		func():
			print(1)
			print(2),
			# body
	),
	# two
	b = 1,
}"#,
    ),
    (
        "comments beside a parenthesized lambda as a dictionary value",
        r#"
var q = {
	a = (func():
		print(1)
		print(2)
		# body
	),
	# two
	b = 1,
}"#,
        r#"
var q = {
	a =
	func():
		print(1)
		print(2),
		# body
	# two
	b = 1,
}"#,
    ),
    (
        "comments inside a closed call that ends a lambda",
        r#"
var q = {
	a = func():
		print(1)
		print(
			2,
			# inside
		),
		# body
	# two
	b = 1,
}"#,
        r#"
var q = {
	a =
	func():
		print(1)
		print(
			2,
			# inside
		),
		# body
	# two
	b = 1,
}"#,
    ),
    (
        "a body comment before the comma of an `if`",
        r#"
var q = {
	a = func():
		if true:
			print(2)
		# body
	,
	# two
	b = 1,
}"#,
        r#"
var q = {
	a =
	func():
		if true:
			print(2),
		# body
	# two
	b = 1,
}"#,
    ),
];

/// `statements` in a function of a script. The second line of the multi-line string keeps its place.
fn script(statements: &str) -> String {
    let body = statements
        .replace('\n', "\n\t")
        .replace("\n\t# b\"", "\n# b\"")
        .replace("\n\t\n", "\n\n");
    format!(
        "extends Node\n\n\nfunc f() -> void:{body}\n\n\nfunc foo(_a: Variant = 0, _b: Variant = 0, _c: Variant = 0) -> Node:\n\treturn self\n"
    )
}

#[test]
fn a_multi_line_lambda_ends_where_godot_ends_it() {
    for (name, given, expected) in CASES {
        let repo = Repo::new(&[("a.gd", &script(given))], None);
        let run = repo.run(&["format", "a.gd"]);
        assert_eq!(run.status, 0, "{name}: {run:?}");
        let formatted = std::fs::read_to_string(repo.path("a.gd")).unwrap();
        assert_eq!(formatted, script(expected), "{name}:\n{formatted}");
        let again = repo.run(&["format", "a.gd"]);
        assert_eq!(again.status, 0, "{name}: {again:?}");
        let reformatted = std::fs::read_to_string(repo.path("a.gd")).unwrap();
        assert_eq!(reformatted, formatted, "{name}: unstable");
    }
}

#[test]
fn source_indented_with_spaces_formats_like_source_indented_with_tabs() {
    for (name, given, expected) in CASES {
        let spaced = script(given).replace('\t', "    ");
        let repo = Repo::new(&[("a.gd", &spaced)], None);
        let run = repo.run(&["format", "a.gd"]);
        assert_eq!(run.status, 0, "{name}: {run:?}");
        let formatted = std::fs::read_to_string(repo.path("a.gd")).unwrap();
        assert_eq!(formatted, script(expected), "{name}:\n{formatted}");
    }
}

/// Set GG_REAL_GODOT to run it.
#[test]
fn a_real_godot_loads_the_formatted_lambdas() {
    if std::env::var_os("GG_REAL_GODOT").is_none() {
        eprintln!("skipped: set GG_REAL_GODOT to load the scripts in Godot");
        return;
    }
    let scripts: Vec<(String, String)> = CASES
        .iter()
        .enumerate()
        .map(|(index, (_, _, expected))| (format!("case_{index}.gd"), script(expected)))
        .collect();
    let files: Vec<_> = scripts
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let config =
        "rules: {analyzer-config: off}\ngate: {lint: false, import: false, smoke: false}\n";
    let repo = Repo::new(&files, Some(config));
    // The strict project's warnings would fail these scripts for reasons other than their layout.
    repo.write("project.godot", "config_version=5\n");
    let run = repo.run(&["gate"]);
    assert_eq!(run.status, 0, "{run:?}");
}
