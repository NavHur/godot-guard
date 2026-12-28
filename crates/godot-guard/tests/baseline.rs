//! Port of tests/test_baseline.py.

mod common;

use common::{Repo, branches, check, entries, record, recorded, update};
use godot_guard::baseline::{self, Data};
use godot_guard::catalogue::Rule;
use godot_guard::check::BaselineMode;
use godot_guard::config::Config;
use godot_guard::resource_map::ResourceMap;
use godot_guard::rules;
use godot_guard::scripts::Scripts;

const CONFIG: &str = "limits:\n  cognitive: 2\n  cyclomatic: 16\nrules:\n  nested-ternary: off\n";

struct Busy {
    repo: Repo,
    config: Config,
}

impl Busy {
    fn new() -> Busy {
        let source = format!(
            "extends Node\n\n\n{}\n\n{}",
            branches("busy", 4),
            branches("calm", 1)
        );
        let other = format!("extends Node\n\n\n{}", branches("other", 3));
        let repo = Repo::new(&[("a.gd", &source), ("b.gd", &other)], Some(CONFIG));
        let config = repo.config();
        Busy { repo, config }
    }

    fn record(&self, pairs: &[(&str, i64)]) {
        record(&self.config, "cognitive-complexity", pairs);
    }
}

#[test]
fn new_violation_is_an_error() {
    let (status, output) = check(&Busy::new().config, None);
    assert_eq!(status, 1);
    assert!(
        output.contains("a.gd:4: busy has cognitive complexity 4 (max 2) (cognitive-complexity)"),
        "{output}"
    );
    assert!(output.contains("2 errors, 0 warnings, 2 files"), "{output}");
}

#[test]
fn baselined_at_its_value_passes() {
    let busy = Busy::new();
    busy.record(&[("a.gd::busy", 4), ("b.gd::other", 3)]);
    assert_eq!(check(&busy.config, None).0, 0);
}

#[test]
fn worsened_loose_and_stale_entries_are_errors() {
    let busy = Busy::new();
    let cases: [(&[(&str, i64)], &str); 4] = [
        (
            &[("a.gd::busy", 3), ("b.gd::other", 3)],
            "busy has cognitive complexity 4 (baseline 3, max 2)",
        ),
        (
            &[("a.gd::busy", 6), ("b.gd::other", 3)],
            "below its baseline 6: lower it with `godot-guard baseline`",
        ),
        (
            &[("a.gd::busy", 4), ("a.gd::calm", 3), ("b.gd::other", 3)],
            "calm has cognitive complexity 1 is within the limit 2",
        ),
        (
            &[("a.gd::busy", 4), ("a.gd::gone", 5), ("b.gd::other", 3)],
            ".godot-guard-baseline.json:4: baseline entry 'a.gd::gone' no longer exists",
        ),
    ];
    for (pairs, expected) in cases {
        busy.record(pairs);
        let (status, output) = check(&busy.config, None);
        assert_eq!(status, 1);
        assert!(output.contains(expected), "{output}");
    }
}

#[test]
fn subset_only_judges_its_own_entries() {
    let busy = Busy::new();
    busy.record(&[("a.gd::busy", 4), ("b.gd::gone", 5), ("b.gd::other", 3)]);
    let (status, output) = check(&busy.config, Some(vec![busy.repo.path("a.gd")]));
    assert_eq!(status, 0, "{output}");
    assert!(output.contains("1 file"));
}

#[test]
fn baseline_tightens_and_never_adds() {
    let busy = Busy::new();
    busy.record(&[("a.gd::busy", 6), ("a.gd::calm", 3), ("a.gd::gone", 5)]);
    let (status, output) = update(&busy.config, BaselineMode::Tighten);
    assert_eq!(status, 0);
    assert_eq!(
        recorded(&busy.config, "cognitive-complexity"),
        entries(&[("a.gd::busy", 4)])
    );
    assert!(output.contains("lowered cognitive-complexity a.gd::busy: 6 -> 4"));
    assert!(output.contains("removed cognitive-complexity a.gd::gone: no longer exists"));
}

#[test]
fn init_records_every_violation() {
    let busy = Busy::new();
    let (status, output) = update(&busy.config, BaselineMode::Create);
    assert_eq!(status, 0);
    assert_eq!(
        recorded(&busy.config, "cognitive-complexity"),
        entries(&[("a.gd::busy", 4), ("b.gd::other", 3)])
    );
    assert!(output.contains("cognitive-complexity 2"));
    let text = std::fs::read_to_string(busy.config.baseline_path()).unwrap();
    assert!(text.ends_with("}\n"));
    assert!(text.contains("  \"version\": 1"));
}

#[test]
fn init_refuses_to_overwrite() {
    let busy = Busy::new();
    busy.record(&[]);
    let (status, output) = update(&busy.config, BaselineMode::Create);
    assert_eq!(status, 1);
    assert!(output.contains("--force"));
    assert_eq!(update(&busy.config, BaselineMode::Replace).0, 0);
    assert_eq!(recorded(&busy.config, "cognitive-complexity").len(), 2);
}

#[test]
fn unparsable_file_keeps_its_function_entries() {
    let busy = Busy::new();
    busy.record(&[("a.gd::busy", 4), ("b.gd::other", 3)]);
    busy.repo.write("b.gd", "func other(:\n");
    let (_, output) = check(&busy.config, None);
    assert!(output.contains("(parse-error)"));
    assert!(!output.contains("no longer exists"));
    update(&busy.config, BaselineMode::Tighten);
    assert_eq!(
        recorded(&busy.config, "cognitive-complexity"),
        entries(&[("a.gd::busy", 4), ("b.gd::other", 3)])
    );
}

#[test]
fn unparsable_file_keeps_its_interface_entry() {
    let signals: String = (0..9).map(|i| format!("signal s{i}\n")).collect();
    let repo = Repo::new(&[("a.gd", signals.as_str())], Some(CONFIG));
    let config = repo.config();
    update(&config, BaselineMode::Create);
    assert_eq!(recorded(&config, "interface-cap"), entries(&[("a.gd", 9)]));
    repo.write("a.gd", &format!("{signals}func f(:\n"));
    let (_, output) = check(&config, None);
    assert!(output.contains("(parse-error)"), "{output}");
    assert!(!output.contains("(interface-cap)"), "{output}");
    update(&config, BaselineMode::Tighten);
    assert_eq!(recorded(&config, "interface-cap"), entries(&[("a.gd", 9)]));
}

#[test]
fn long_comment_count_is_baselined_per_file() {
    let comment = "# one\n# two\n# three\n";
    let source = format!("extends Node\nvar a := 1\n{comment}var b := 1\n{comment}var c := 1\n");
    let repo = Repo::new(&[("c.gd", &source)], None);
    let config = repo.config();
    assert_eq!(check(&config, None).1.matches("(long-comment)").count(), 2);
    update(&config, BaselineMode::Create);
    assert_eq!(check(&config, None).0, 0);
    repo.write("c.gd", &format!("{source}{comment}var d := 1\n"));
    let (status, output) = check(&config, None);
    assert_eq!(status, 1);
    assert!(
        output.contains("the file has 3 long comments, its baseline allows 2"),
        "{output}"
    );
}

#[test]
fn a_long_file_is_not_a_finding() {
    let body: String = (0..500).map(|n| format!("var v{n} := {n}\n")).collect();
    let repo = Repo::new(&[("long.gd", &format!("extends Node\n{body}"))], None);
    assert_eq!(check(&repo.config(), None).0, 0);
}

fn lambda(n: usize) -> String {
    let body: String = (0..n)
        .map(|k| format!("\t\tif x == {k}:\n\t\t\treturn {k}\n"))
        .collect();
    format!("{body}\t\treturn -1\n")
}

#[test]
fn each_lambda_is_judged_on_its_own() {
    let source = format!(
        "extends Node\n\n\nfunc f():\n\tvar old = func(x):\n{}\tvar new = func(x):\n{}\treturn [old, new]\n",
        lambda(4),
        lambda(3)
    );
    let repo = Repo::new(
        &[("a.gd", &source)],
        Some("limits:\n  cognitive: 100\n  cyclomatic: 2\n"),
    );
    let config = repo.config();
    record(
        &config,
        "cyclomatic-complexity",
        &[("a.gd::f.<lambda#1>", 5)],
    );
    let (status, output) = check(&config, None);
    assert_eq!(status, 1);
    assert!(
        output.contains("a.gd:15: f.<lambda#2> has cyclomatic complexity 4 (max 2)"),
        "{output}"
    );
    assert!(!output.contains("<lambda#1>"));
    assert_eq!(update(&repo.config(), BaselineMode::Replace).0, 0);
    let expected = entries(&[("a.gd::f.<lambda#1>", 5), ("a.gd::f.<lambda#2>", 4)]);
    assert_eq!(recorded(&config, "cyclomatic-complexity"), expected);
}

#[test]
fn repeated_names_are_numbered() {
    let repo = Repo::new(
        &[(
            "a.gd",
            "extends Node\n\n\nfunc f():\n\tpass\n\n\nfunc f():\n\tpass\n",
        )],
        None,
    );
    let (config, scripts) = (repo.config(), Scripts::new());
    let mut resources = ResourceMap::new(&scripts, &repo.root, None);
    let results = rules::analyze(&config, &["a.gd".to_owned()], &mut resources, &scripts).unwrap();
    let keys: Vec<&str> = results[0]
        .items
        .iter()
        .filter(|i| i.rule == Rule::CYCLOMATIC_COMPLEXITY)
        .map(|i| i.key.as_str())
        .collect();
    assert_eq!(keys, ["a.gd::f#1", "a.gd::f#2"]);
}

#[test]
fn subset_check_reports_a_missing_function_in_such_a_file() {
    let repo = Repo::new(
        &[("a::b.gd", "extends Resource\n\n\nfunc calm():\n\tpass\n")],
        Some(CONFIG),
    );
    let config = repo.config();
    let mut data = Data::empty();
    data.rule_mut(Rule::COGNITIVE_COMPLEXITY)
        .insert("a::b.gd::work".into(), 3);
    data.rule_mut(Rule::INTERFACE_CAP)
        .insert("a::b.gd".into(), 9);
    baseline::write(&config.baseline_path(), &data).unwrap();
    let (status, output) = check(&config, Some(vec![repo.path("a::b.gd")]));
    assert_eq!(status, 1);
    assert!(output.contains("baseline entry 'a::b.gd::work' no longer exists"));
    assert!(output.contains("baseline entry 'a::b.gd' no longer exists"));
}

/// `Busy`'s project with `baseline: false`, its baseline recording both over-limit functions.
fn forbidden_debt() -> Busy {
    let busy = Busy::new();
    busy.repo
        .write(".godot-guard.yml", &format!("{CONFIG}baseline: false\n"));
    let busy = Busy {
        config: busy.repo.config(),
        repo: busy.repo,
    };
    busy.record(&[("a.gd::busy", 4), ("b.gd::other", 3)]);
    busy
}

#[test]
fn without_a_baseline_every_recorded_entry_fails_check_and_gate() {
    let busy = forbidden_debt();
    let message = ".godot-guard-baseline.json:2: Remove all cognitive-complexity baseline entries: 2 remain. (cognitive-complexity)";
    let check = busy.repo.run(&["check"]);
    assert_eq!(check.status, 1, "{check:?}");
    assert!(check.stdout.contains(message), "{check:?}");
    let gate = busy.repo.run(&["gate", "--fast"]);
    assert_eq!(gate.status, 1, "{gate:?}");
    assert!(gate.stdout.contains(message), "{gate:?}");
}

#[test]
fn without_a_baseline_a_recorded_item_over_its_limit_fails_as_unrecorded() {
    let busy = forbidden_debt();
    let run = busy.repo.run(&["check"]);
    assert_eq!(run.status, 1, "{run:?}");
    assert!(
        run.stdout
            .contains("a.gd:4: busy has cognitive complexity 4 (max 2) (cognitive-complexity)"),
        "{run:?}"
    );
    assert!(!run.stdout.contains("(baseline"), "{run:?}");
    assert!(
        run.stdout.contains("3 errors, 0 warnings, 2 files"),
        "{run:?}"
    );
}

#[test]
fn without_a_baseline_an_empty_file_grants_nothing_and_passes_once_fixed() {
    let calm = Repo::new(&[("a.gd", "extends Node\n")], Some("baseline: false\n"));
    std::fs::write(calm.config().baseline_path(), Data::empty().dump()).unwrap();
    let run = calm.run(&["check"]);
    assert_eq!(run.status, 0, "{run:?}");
}

#[test]
fn without_a_baseline_the_baseline_command_refuses() {
    let busy = forbidden_debt();
    let before = std::fs::read(busy.config.baseline_path()).unwrap();
    for args in [&["baseline"][..], &["baseline", "--init", "--force"]] {
        let run = busy.repo.run(args);
        assert_eq!(run.status, 1, "{run:?}");
        assert!(
            run.stdout.contains(
                ".godot-guard.yml sets baseline: false, so godot-guard baseline records nothing"
            ),
            "{run:?}"
        );
    }
    assert_eq!(std::fs::read(busy.config.baseline_path()).unwrap(), before);
}

#[test]
fn baseline_must_be_true_or_false() {
    let repo = Repo::new(&[], Some("baseline: maybe\n"));
    let run = repo.run(&["check"]);
    assert_eq!(run.status, 2, "{run:?}");
    assert!(
        run.stderr
            .contains(".godot-guard.yml: baseline must be true or false"),
        "{run:?}"
    );
}

#[test]
fn forbidden_debt_alone_fails_a_clean_subset_even_for_warn_and_off() {
    for level in ["error", "warn", "off"] {
        let busy = forbidden_debt();
        let repo = &busy.repo;
        repo.write("clean.gd", "extends Node\n");
        repo.write(
            ".godot-guard.yml",
            &format!("baseline: false\nrules:\n  cognitive-complexity: {level}\n"),
        );
        assert_check_reports_only_the_debt(repo);
        assert_gate_reports_only_the_debt(repo);
    }
}

/// `check --json clean.gd` fails with the forbidden baseline as its one error.
fn assert_check_reports_only_the_debt(repo: &Repo) {
    let run = repo.run(&["check", "--json", "clean.gd"]);
    assert_eq!(run.status, 1, "{run:?}");
    let report: serde_json::Value = serde_json::from_str(&run.stdout).unwrap();
    let problems = report["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0]["path"], ".godot-guard-baseline.json");
    assert_eq!(problems[0]["level"], "error");
}

/// `gate --fast clean.gd` fails on the forbidden baseline entries alone.
fn assert_gate_reports_only_the_debt(repo: &Repo) {
    let gate = repo.run(&["gate", "--fast", "clean.gd"]);
    assert_eq!(gate.status, 1, "{gate:?}");
    assert!(
        gate.stdout
            .contains("Remove all cognitive-complexity baseline entries: 2 remain."),
        "{gate:?}"
    );
    assert!(gate.stdout.contains("1 error, 0 warnings"), "{gate:?}");
}

#[test]
fn a_missing_configured_path_leaves_the_baseline_as_it_was() {
    let busy = Busy::new();
    busy.record(&[("a.gd::busy", 4)]);
    let read = || std::fs::read_to_string(busy.repo.path(".godot-guard-baseline.json")).unwrap();
    let before = read();
    busy.repo
        .write(".godot-guard.yml", &format!("{CONFIG}paths: [script]\n"));
    for args in [&["baseline"][..], &["baseline", "--init", "--force"]] {
        let ran = busy.repo.run(args);
        assert_eq!(ran.status, 2, "{args:?}");
        assert!(
            ran.stderr.contains("'script' does not exist"),
            "{}",
            ran.stderr
        );
        assert_eq!(read(), before);
    }
}

#[test]
fn a_script_that_does_not_parse_keeps_all_its_entries() {
    let comment = "extends Node\n\nvar a := 1\n\n# one\n# two\n# three\nvar b := 2\n";
    let repo = Repo::new(&[("a.gd", comment)], None);
    let config = repo.config();
    record(&config, "long-comment", &[("a.gd", 1)]);
    assert_eq!(check(&config, None).0, 0);

    // The open string swallows the comment.
    repo.write("a.gd", &format!("var c := \"\"\"text\n{comment}"));
    let (status, output) = check(&config, None);
    assert_eq!(status, 1);
    assert!(output.contains("(parse-error)"), "{output}");
    assert!(!output.contains("(long-comment)"), "{output}");
    update(&config, BaselineMode::Tighten);
    assert_eq!(recorded(&config, "long-comment"), entries(&[("a.gd", 1)]));
}

#[test]
fn a_missing_entry_is_reported_on_its_own_rules_line() {
    let repo = Repo::new(&[("a.gd", "extends Node\n")], None);
    let config = repo.config();
    let mut data = Data::empty();
    for rule in [Rule::COGNITIVE_COMPLEXITY, Rule::CYCLOMATIC_COMPLEXITY] {
        data.rule_mut(rule).insert("a.gd::removed".to_owned(), 30);
    }
    baseline::write(&config.baseline_path(), &data).unwrap();
    let text = data.dump();
    let recorded = text
        .lines()
        .zip(1..)
        .filter_map(|(line, number)| line.contains("a.gd::removed").then_some(number));

    let (_, output) = check(&config, None);
    let reported = output
        .lines()
        .filter(|line| line.contains("no longer exists"))
        .map(|line| line.split(':').nth(1).unwrap().parse::<usize>().unwrap());
    assert_eq!(
        reported.collect::<Vec<_>>(),
        recorded.collect::<Vec<_>>(),
        "{output}\n{text}"
    );
}

#[test]
fn a_missing_entry_is_found_however_its_key_is_escaped() {
    let repo = Repo::new(&[("a.gd", "extends Node\n")], None);
    let config = repo.config();
    let text = "{\n  \"version\": 1,\n  \"cognitive-complexity\": {\n    \"café.gd::gone\": 30\n  },\n  \
                \"cyclomatic-complexity\": {\n    \"caf\\u00e9.gd::gone\" : 30\n  }\n}\n";
    repo.write(".godot-guard-baseline.json", text);
    let (_, output) = check(&config, None);
    for line in [4, 7] {
        let expected = format!(".godot-guard-baseline.json:{line}: baseline entry");
        assert!(output.contains(&expected), "{output}");
    }
}
