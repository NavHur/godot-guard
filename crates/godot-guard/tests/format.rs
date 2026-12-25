//! `godot-guard format` and the gate's format step refuse output that loses a comment.

mod common;

use common::Repo;

/// gdformat joins the annotation to its variable and drops the comment between them.
const LOSES_A_COMMENT: &str = "@export # why\nvar x = 1\n";
const MISSING: &str = "a.gd: Failed to format,some comments are missing in formatted code\n";

fn repo(gdformatrc: Option<&str>) -> Repo {
    let repo = Repo::new(
        &[("a.gd", LOSES_A_COMMENT)],
        Some("rules:\n  analyzer-config: off\n"),
    );
    if let Some(text) = gdformatrc {
        repo.write("gdformatrc", text);
    }
    repo
}

fn script(repo: &Repo) -> String {
    std::fs::read_to_string(repo.path("a.gd")).unwrap()
}

#[test]
fn format_leaves_a_script_whose_comment_it_would_drop() {
    for config in [None, Some("safety_checks: null\n")] {
        let repo = repo(config);
        let ran = repo.run(&["format"]);
        assert_eq!(ran.status, 1);
        assert!(ran.stderr.contains(MISSING), "{}", ran.stderr);
        assert_eq!(script(&repo), LOSES_A_COMMENT);
    }
}

#[test]
fn the_gate_names_the_script_whose_comment_would_be_dropped() {
    let ran = repo(None).run(&["gate", "--fast"]);
    assert_eq!(ran.status, 1);
    assert!(ran.stderr.contains(MISSING), "{}", ran.stderr);
}

#[test]
fn a_project_can_turn_the_checks_off() {
    let repo = repo(Some("safety_checks: false\n"));
    assert_eq!(repo.run(&["format"]).status, 0);
    assert_eq!(script(&repo), "@export var x = 1\n");
}
