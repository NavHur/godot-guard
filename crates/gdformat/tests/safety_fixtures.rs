//! The safety checks on committed pairs gdtoolkit judges as noted: loosening forgives what formatting may
//! change (quotes, parentheses, a spaced minus, annotation and property placement), and nothing else.
//! `tests/fixtures/safety.jsonl` is `tools/oracle/dump_tree.py safety/*.gd`, run in `tests/fixtures/`.

use std::collections::HashMap;
use std::path::Path;

use gdformat::{ParsedCode, SafetyError, SafetyViolation, check_formatting_safety, parse_code};
use gdscript::oracle::{Dump, read_line};

fn fixtures() -> HashMap<String, (String, ParsedCode)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let dumps = std::fs::read_to_string(root.join("safety.jsonl")).unwrap();
    dumps
        .lines()
        .map(|line| match read_line(line).unwrap() {
            Dump::Parsed {
                path,
                tree,
                comments,
            } => {
                let code = std::fs::read_to_string(root.join(&path)).unwrap();
                let name = Path::new(&path)
                    .file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                (name, (code, ParsedCode { tree, comments }))
            }
            Dump::Rejected { path, .. } => panic!("{path} does not parse"),
        })
        .collect()
}

/// The verdict on formatting `given.gd` into the fixture `formatted`, skipping the stability check by
/// reporting it separately: these pairs are not formatter output.
fn verdict(formatted: &str) -> Result<(), SafetyViolation> {
    let mut fixtures = fixtures();
    let (given_code, given) = fixtures.remove("given").unwrap();
    let (formatted_code, formatted_trees) = fixtures.remove(formatted).unwrap();
    let result = check_formatting_safety(&given_code, &formatted_code, 100, &given, None, |_| {
        Ok::<_, ()>(formatted_trees)
    });
    match result {
        Ok(()) | Err(SafetyError::Violation(SafetyViolation::FormattingStabilityViolation)) => {
            Ok(())
        }
        Err(SafetyError::Violation(violation)) => Err(violation),
        Err(SafetyError::Parse(())) => unreachable!(),
    }
}

#[test]
fn loosening_forgives_what_formatting_changes() {
    assert_eq!(verdict("loosened"), Ok(()));
}

#[test]
fn a_changed_tree_is_a_violation() {
    assert_eq!(
        verdict("changed"),
        Err(SafetyViolation::TreeInvariantViolation)
    );
}

#[test]
fn a_dropped_comment_is_a_violation() {
    assert_eq!(
        verdict("uncommented"),
        Err(SafetyViolation::CommentPersistenceViolation {
            missing_comment: "# note".to_owned()
        })
    );
}

fn assert_tree_violation(given: &str, formatted: &str) {
    let trees = parse_code(given).unwrap();
    let result = check_formatting_safety(given, formatted, 100, &trees, None, parse_code);
    assert!(
        matches!(
            result,
            Err(SafetyError::Violation(
                SafetyViolation::TreeInvariantViolation
            ))
        ),
        "{given}: {result:?}"
    );
}

/// The formatter adds a comma after a lambda only where no bracket has closed it.
#[test]
fn a_comma_after_a_closed_call_or_array_holding_a_lambda_is_a_violation() {
    for closed in ["foo(func(): pass)", "[func(): pass]", "{1: [func(): pass]}"] {
        assert_tree_violation(
            &format!("var a = [{closed}]\n"),
            &format!("var a = [{closed},]\n"),
        );
    }
}

/// gdtoolkit compares neither property bodies nor the annotations of a class.
#[test]
fn a_change_in_a_property_body_or_an_annotation_is_a_violation() {
    for (given, formatted) in [
        (
            "var x:\n\tget:\n\t\treturn 1\n",
            "var x:\n\tget:\n\t\treturn 2\n",
        ),
        ("var x:\n\tget:\n\t\treturn 1\n", "var x\n"),
        ("var x: set = f\n", "var x:\n\tset = g\n"),
        ("var x: set = f, get = g\n", "var x:\n\tset = f\n"),
        ("var x: set = f\nvar y\n", "var x\nvar y:\n\tset = f\n"),
        (
            "@export_range(0, 1) var x = 1\n",
            "@export_range(0, 2) var x = 1\n",
        ),
        (
            "@export var x = 1\nvar y = 1\n",
            "var x = 1\n@export var y = 1\n",
        ),
        ("class A:\n\tvar x\n\t@export\n", "class A:\n\tvar x\n"),
    ] {
        assert_tree_violation(given, formatted);
    }
}
