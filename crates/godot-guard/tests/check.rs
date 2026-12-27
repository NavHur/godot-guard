//! Port of tests/test_json.py's report tests and the check wiring tests of test_config.py and
//! test_analyzer_config.py. The tests that need stderr or the command line are in tests/cli.rs.

mod common;

use common::{Repo, branches, check, check_json, entries, record, recorded};
use godot_guard::config::Config;
use serde_json::{Value, json};

const JSON_CONFIG: &str = "exclude: [vendor]\nlimits:\n  cognitive: 2\n  comment-lines: 3\nrules:\n  cyclomatic-complexity: warn\n  nested-ternary: off\n";

fn json_repo() -> Repo {
    let busy = format!("extends Node\n\n\n{}", branches("busy", 4));
    Repo::new(
        &[
            ("a.gd", &busy),
            ("b.gd", "extends Node\n"),
            ("vendor/c.gd", &busy),
        ],
        Some(JSON_CONFIG),
    )
}

#[test]
fn json_reports_settings_files_and_problems() {
    let repo = json_repo();
    let (status, report) = check_json(&repo.config(), None);
    assert_eq!(status, 1);
    let problem = json!({"path": "a.gd", "line": 4, "rule": "cognitive-complexity", "level": "error",
        "message": "busy has cognitive complexity 4 (max 2)"});
    let fields = [
        ("/version", json!(1)),
        ("/root", json!(repo.root.to_string_lossy())),
        (
            "/limits",
            json!({"cognitive": 2, "cyclomatic": 16, "comment-lines": 3, "inputs": 8}),
        ),
        ("/levels/cyclomatic-complexity", json!("warn")),
        ("/levels/nested-ternary", json!("off")),
        ("/levels/long-comment", json!("error")),
        ("/files", json!(["a.gd", "b.gd"])),
        ("/problems", json!([problem])),
    ];
    for (pointer, want) in fields {
        assert_eq!(report.pointer(pointer), Some(&want), "{pointer}");
    }
}

#[test]
fn json_problems_match_the_text_output() {
    let repo = json_repo();
    repo.write(
        "d.gd",
        "extends Node\n\n\nfunc f(a, b):\n\treturn 1 if a else (2 if b else 3)\n",
    );
    repo.write(
        ".godot-guard.yml",
        "limits:\n  cyclomatic: 1\nrules:\n  cyclomatic-complexity: warn\n",
    );
    let config = repo.config();
    let (status, report) = check_json(&config, None);
    let (text_status, text) = check(&config, None);
    assert_eq!(status, text_status);
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.starts_with("godot-guard check:"))
        .collect();
    let problems = report["problems"].as_array().unwrap();
    let printed: Vec<String> = problems
        .iter()
        .map(|p| {
            let prefix = if p["level"] == "warn" {
                "warning: "
            } else {
                ""
            };
            format!(
                "{}:{}: {prefix}{} ({})",
                p["path"].as_str().unwrap(),
                p["line"],
                p["message"].as_str().unwrap(),
                p["rule"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(printed, lines);
    assert!(problems.iter().any(|p| p["level"] == "warn"));
}

#[test]
fn json_warnings_alone_exit_zero() {
    let repo = json_repo();
    repo.write(
        ".godot-guard.yml",
        "limits:\n  cognitive: 2\nrules:\n  cognitive-complexity: warn\n",
    );
    let (status, report) = check_json(&repo.config(), Some(vec![repo.path("a.gd")]));
    assert_eq!(status, 0);
    let levels: Vec<&Value> = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| &p["level"])
        .collect();
    assert_eq!(levels, [&json!("warn")]);
}

#[test]
fn json_loose_and_stale_baseline_entries_are_problems() {
    let repo = json_repo();
    let config = repo.config();
    record(
        &config,
        "cognitive-complexity",
        &[("a.gd::busy", 5), ("a.gd::gone", 9), ("b.gd::gone", 9)],
    );
    let (status, report) = check_json(&config, Some(vec![repo.path("a.gd")]));
    assert_eq!(status, 1);
    assert_eq!(report["files"], json!(["a.gd"]));
    let found: Vec<(&str, i64, &str)> = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["path"].as_str().unwrap(),
                p["line"].as_i64().unwrap(),
                p["rule"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (".godot-guard-baseline.json", 4, "cognitive-complexity"),
            ("a.gd", 4, "cognitive-complexity")
        ]
    );
    assert!(
        report["problems"][1]["message"]
            .as_str()
            .unwrap()
            .contains("below its baseline 5")
    );
}

const NESTED: &str =
    "extends Node\n\n\nfunc f(a: bool) -> int:\n\treturn 1 if a else 2 if not a else 3\n";

#[test]
fn rule_off_silences_it() {
    let repo = Repo::new(&[("n.gd", NESTED)], Some("rules:\n  nested-ternary: off\n"));
    let (status, output) = check(&repo.config(), None);
    assert_eq!(status, 0);
    assert!(!output.contains("nested-ternary"));
}

#[test]
fn warn_level_prints_and_passes() {
    let repo = Repo::new(
        &[("n.gd", NESTED)],
        Some("limits:\n  cognitive: 1\nrules:\n  cognitive-complexity: warn\n"),
    );
    let (status, output) = check(&repo.config(), None);
    assert_eq!(status, 0);
    assert!(output.contains("n.gd:5: warning: nested conditional expression"));
    assert!(output.contains("warning: f has cognitive complexity"));
    assert!(output.contains("0 errors, 2 warnings, 1 file"));
}

/// A busy function over the cognitive limit, with a worsened and a stale baseline entry, at `level`.
fn baselined_at(level: &str) -> (i32, String) {
    let source = format!("extends Node\n\n\n{}", branches("busy", 4));
    let config = format!("limits:\n  cognitive: 2\nrules:\n  cognitive-complexity: {level}\n");
    let repo = Repo::new(&[("a.gd", &source)], Some(&config));
    let config = repo.config();
    record(
        &config,
        "cognitive-complexity",
        &[("a.gd::busy", 3), ("a.gd::gone", 9)],
    );
    check(&config, None)
}

#[test]
fn a_baselined_rule_off_reports_neither_items_nor_entries() {
    let (status, output) = baselined_at("off");
    assert_eq!(status, 0);
    assert!(!output.contains("cognitive-complexity"), "{output}");
}

#[test]
fn a_baselined_rule_at_warn_warns_for_items_and_entries() {
    let (status, output) = baselined_at("warn");
    assert_eq!(status, 0);
    assert!(
        output.contains("a.gd:4: warning: busy has cognitive complexity 4 (baseline 3, max 2)"),
        "{output}"
    );
    assert!(
        output.contains("warning: baseline entry 'a.gd::gone' no longer exists"),
        "{output}"
    );
    assert!(output.contains("0 errors, 2 warnings, 1 file"), "{output}");
}

#[test]
fn nested_ternary_warns_by_default() {
    let repo = Repo::new(&[("n.gd", NESTED)], None);
    let (status, output) = check(&repo.config(), None);
    assert_eq!(status, 0);
    assert!(output.contains("n.gd:5: warning: nested conditional expression"));
}

#[test]
fn nested_ternary_at_error_fails_the_run() {
    let repo = Repo::new(
        &[("n.gd", NESTED)],
        Some("rules:\n  nested-ternary: error\n"),
    );
    let (status, output) = check(&repo.config(), None);
    assert_eq!(status, 1);
    assert!(output.contains("n.gd:5: nested conditional expression"));
    assert!(output.contains("1 error"));
}

const HOT_PATH: &str = concat!(
    "extends Node\n",
    "@export var _hidden := 1\n",
    "\nfunc _process(_delta: float) -> void:\n",
    "\tvar a := $Child\n",
    "\tvar b := get_node(\"Other\")\n",
    "\tvar c := load(\"res://thing.tres\")\n",
    "\tvar d := [1, 2]\n",
    "\tvar e := {}\n",
    "\t_hidden = _hidden\n",
);

#[test]
fn counted_patterns_error_at_each_hit_and_allocations_warn() {
    let repo = Repo::new(&[("hot.gd", HOT_PATH)], None);
    let (status, report) = check_json(&repo.config(), None);
    assert_eq!(status, 1);
    let problems = report["problems"].as_array().unwrap();
    let found: Value = problems
        .iter()
        .map(|p| json!([p["path"], p["line"], p["rule"], p["level"]]))
        .collect();
    assert_eq!(
        found,
        json!([
            ["hot.gd", 2, "private-export", "error"],
            ["hot.gd", 5, "lookup-in-hot-path", "error"],
            ["hot.gd", 6, "lookup-in-hot-path", "error"],
            ["hot.gd", 7, "load-in-hot-path", "error"],
            ["hot.gd", 8, "per-frame-allocation", "warn"],
            ["hot.gd", 9, "per-frame-allocation", "warn"],
            ["hot.gd", 10, "self-assign", "error"]
        ])
    );

    repo.write(".godot-guard.yml", "rules:\n  per-frame-allocation: off\n");
    let (status, report) = check_json(&repo.config(), None);
    assert_eq!(status, 1);
    let errors: Vec<&Value> = problems.iter().filter(|p| p["level"] == "error").collect();
    assert_eq!(
        report["problems"]
            .as_array()
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        errors
    );
}

/// A repo of HOT_PATH whose `baseline --init` ran, and its config.
fn hot_path_baselined() -> (Repo, Config) {
    let repo = Repo::new(&[("hot.gd", HOT_PATH)], None);
    let run = repo.run(&["baseline", "--init"]);
    assert_eq!(run.status, 0, "{run:?}");
    let config = repo.config();
    (repo, config)
}

#[test]
fn counted_patterns_are_baselined_per_file() {
    let (_repo, config) = hot_path_baselined();
    for (rule, count) in [
        ("lookup-in-hot-path", 2),
        ("load-in-hot-path", 1),
        ("private-export", 1),
        ("self-assign", 1),
    ] {
        assert_eq!(recorded(&config, rule), entries(&[("hot.gd", count)]));
    }
    let baseline = std::fs::read_to_string(config.baseline_path()).unwrap();
    assert!(!baseline.contains("per-frame-allocation"));
    let (status, output) = check(&config, None);
    assert_eq!(status, 0, "{output}");
    assert_eq!(output.matches("(per-frame-allocation)").count(), 2);
}

#[test]
fn a_counted_pattern_past_its_baselined_count_fails() {
    let (repo, config) = hot_path_baselined();
    repo.write("hot.gd", &format!("{HOT_PATH}\tvar f := $Another\n"));
    let (status, output) = check(&config, None);
    assert_eq!(status, 1);
    assert!(
        output.contains("the file has 3 hot-path lookups, its baseline allows 2"),
        "{output}"
    );
}

fn weak_project(config_text: Option<&str>) -> Repo {
    Repo::new(
        &[
            ("scripts/a.gd", "extends Node\n"),
            ("project.godot", "config_version=5\n"),
        ],
        config_text,
    )
}

#[test]
fn a_full_check_fails_on_weak_settings() {
    let (status, output) = check(&weak_project(None).config(), None);
    assert_eq!(status, 1);
    assert!(output.contains("project.godot:1: "));
    assert!(output.contains("(analyzer-config)"));
}

#[test]
fn checking_named_files_leaves_project_godot_alone() {
    let repo = weak_project(None);
    let (status, output) = check(&repo.config(), Some(vec![repo.path("scripts/a.gd")]));
    assert_eq!((status, output.contains("analyzer-config")), (0, false));
}

#[test]
fn analyzer_warn_level_passes_and_off_is_silent() {
    let (status, output) = check(
        &weak_project(Some("rules:\n  analyzer-config: warn\n")).config(),
        None,
    );
    assert_eq!(status, 0);
    assert!(output.contains("warning: "));
    let (status, output) = check(
        &weak_project(Some("rules:\n  analyzer-config: off\n")).config(),
        None,
    );
    assert_eq!((status, output.contains("analyzer-config")), (0, false));
}

#[test]
fn json_reports_the_analyzer_problem() {
    let (_, report) = check_json(&weak_project(None).config(), None);
    let rules: Vec<&str> = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["rule"].as_str().unwrap())
        .collect();
    assert_eq!(rules, ["analyzer-config"]);
}

/// `format` puts parentheses around a value that is too long for its line.
#[test]
fn a_self_assignment_is_still_reported_after_format() {
    let color = "selected_unit_health_label.label_settings.font_color";
    let source = format!("extends Node\n\n\nfunc refresh() -> void:\n\t{color} = {color}\n");
    let repo = Repo::new(&[("a.gd", &source)], None);
    let message = format!("a.gd:5: {color} is assigned to itself (self-assign)");
    assert!(check(&repo.config(), None).1.contains(&message));

    assert_eq!(repo.run(&["format"]).status, 0);
    let formatted = std::fs::read_to_string(repo.path("a.gd")).unwrap();
    assert!(formatted.contains("= (\n"), "{formatted}");
    let (_, output) = check(&repo.config(), None);
    assert!(output.contains(&message), "{output}");
}
