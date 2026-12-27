//! `godot-guard lint` and the gate's lint step: the fleet policy where the project has no gdlint config,
//! the project's own `.gdlintrc` where it has one.

mod common;

use common::{Repo, Run};

/// A function whose local is unused, which a leading `_` marks.
const UNUSED_LOCAL: &str = "extends Node\n\n\nfunc f() -> void:\n\tvar _unused := 1\n";
/// A script that fails gdlint's defaults, in a directory the fleet policy skips.
const VENV_SCRIPT: (&str, &str) = (".venv/lib/bad.gd", "var BadName = 1\n");

fn project() -> Repo {
    Repo::new(&[("scripts/a.gd", UNUSED_LOCAL), VENV_SCRIPT], None)
}

#[test]
fn without_a_gdlintrc_lint_uses_the_fleet_policy() {
    let repo = project();
    let run = repo.run(&["lint", "-v"]);
    assert_eq!(run.status, 0, "{run:?}");
    assert!(
        run.stdout
            .contains("No 'gdlintrc' nor '.gdlintrc' found. Using godot-guard's fleet policy..."),
        "{run:?}"
    );
    assert!(
        run.stdout
            .contains("('function-variable-name', '_?[a-z][a-z0-9]*(_[a-z0-9]+)*')"),
        "{run:?}"
    );
    assert!(run.stdout.contains("Success: no problems found"), "{run:?}");
    assert!(!run.stderr.contains("bad.gd"), "{run:?}");
}

#[test]
fn without_a_gdlintrc_the_gate_lints_under_the_fleet_policy() {
    let run = project().run(&["gate", "--fast"]);
    assert_eq!(run.status, 0, "{run:?}");
    assert!(!run.stdout.contains("bad.gd"), "{run:?}");
}

#[test]
fn a_repo_gdlintrc_replaces_the_fleet_policy() {
    let repo = project();
    repo.write(".gdlintrc", "max-line-length: 100\n");
    let lint = repo.run(&["lint"]);
    assert_eq!(lint.status, 1, "{lint:?}");
    assert!(
        lint.stderr
            .contains("scripts/a.gd:5: Error: Function-scope variable name \"_unused\""),
        "{lint:?}"
    );
    let gate = repo.run(&["gate", "--fast"]);
    assert_eq!(gate.status, 1, "{gate:?}");
    assert!(gate.stdout.contains("== lint failed"), "{gate:?}");
    assert!(gate.stderr.contains("(function-variable-name)"), "{gate:?}");
}

#[test]
fn lint_selects_scripts_as_format_does() {
    let repo = project();
    let run = repo.run(&["lint", &repo.path(VENV_SCRIPT.0)]);
    assert_eq!(run.status, 0, "{run:?}");
    assert!(
        run.stdout
            .contains("godot-guard lint: no GDScript files selected"),
        "{run:?}"
    );
}

/// Two scripts that fail gdlint's defaults, one named like `-h`, and a clean `-clean.gd`.
fn dash_leading_project() -> Repo {
    Repo::new(
        &[
            ("-h.gd", "var BadName = 1\n"),
            ("a.gd", "var BadName = 1\n"),
            ("-clean.gd", "extends Node\n"),
        ],
        None,
    )
}

/// The run failed and reported both bad scripts, `-h.gd` included.
fn assert_reports_both_bad_scripts(run: &Run) {
    assert_eq!(run.status, 1, "{run:?}");
    for path in ["-h.gd", "a.gd"] {
        assert!(run.stderr.contains(&format!("{path}:1: Error:")), "{run:?}");
    }
}

#[test]
fn dash_leading_scripts_are_paths_even_when_they_look_like_help() {
    let repo = dash_leading_project();
    assert_eq!(repo.run(&["lint", "./-clean.gd"]).status, 0);
    for args in [&["lint"][..], &["gate", "--fast"]] {
        assert_reports_both_bad_scripts(&repo.run(args));
    }
    let run = repo.run(&["format"]);
    assert_eq!(run.status, 0, "{run:?}");
    assert!(run.stdout.contains("3 files left unchanged"), "{run:?}");
}

#[test]
fn a_byte_order_mark_does_not_hide_a_gdlintrcs_first_setting() {
    let repo = project();
    repo.write("gdlintrc", "\u{feff}max-line-length: 10\n");
    let run = repo.run(&["lint"]);
    assert_eq!(run.status, 1, "{run:?}");
    let problems = format!("{}{}", run.stdout, run.stderr);
    assert!(problems.contains("max-line-length"), "{run:?}");
}
