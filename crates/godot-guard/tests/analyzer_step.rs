//! The gate's analyzer step: which scripts it is given, and what the embedded script reports under a real
//! Godot. The full gate's order is in tests/gate.rs.

mod common;

use common::Repo;
use common::shim::{CLEAN, Shim};
use godot_guard::godot_warnings::REQUIRED;

/// The scripts the analyzer step was given, by a fake Godot that prints its list.
fn analyzed_scripts(files: &[(&str, &str)], config: &str) -> Vec<String> {
    let shim = Shim::new();
    for (name, text) in files {
        shim.repo.write(name, text);
    }
    shim.repo.write(".godot-guard.yml", config);
    shim.godot(
        0,
        "while [ $# -gt 0 ]; do [ \"$1\" != --scripts ] || cat \"$2\"; shift; done",
    );
    let run = shim.run(&["gate"]);
    assert_eq!(run.status, 0, "{run:?}");
    let (_, output) = run.stdout.split_once("== analyzer\n").unwrap();
    let (list, _) = output.split_once("== analyzer passed").unwrap();
    serde_json::from_str(list).unwrap()
}

#[test]
fn the_analyzer_gets_the_scripts_check_scans() {
    let files = [
        ("scripts/generated/d.gd", CLEAN),
        (".e.gd", CLEAN),
        ("addons/f.gd", CLEAN),
    ];
    let only = "gate: {import: false, smoke: false}\n";
    let config = format!("exclude: [\"*/generated\", addons]\n{only}");
    assert_eq!(
        analyzed_scripts(&files, &config),
        [".e.gd", "a.gd", "b.gd", "c.gd", "scripts/generated/d.gd"]
    );
}

#[test]
fn the_analyzer_covers_a_script_that_an_earlier_step_wrote() {
    let config = "gate: {import: false, smoke: false, steps: ['cp a.gd made.gd']}\n";
    assert_eq!(
        analyzed_scripts(&[], config),
        ["a.gd", "b.gd", "c.gd", "made.gd"]
    );
}

#[test]
fn the_analyzer_gets_a_name_with_a_newline_whole() {
    let config = "gate: {import: false, smoke: false}\n";
    assert_eq!(
        analyzed_scripts(&[("\na.gd", CLEAN)], config),
        ["\na.gd", "a.gd", "b.gd", "c.gd"]
    );
}

#[test]
fn the_analyzer_fails_when_an_earlier_step_removes_a_configured_path() {
    let shim = Shim::new();
    let config =
        "paths: [a.gd, b.gd]\ngate: {import: false, smoke: false, steps: ['mv b.gd b.old']}\n";
    shim.repo.write(".godot-guard.yml", config);
    let run = shim.run(&["gate"]);
    assert_ne!(run.status, 0, "{run:?}");
    let output = format!("{}{}", run.stdout, run.stderr);
    assert!(output.contains("paths: 'b.gd' does not exist"), "{run:?}");
}

/// The warnings a fake Godot is told to require; None without `--at-error`.
fn required_of_godot(config: &str) -> Option<Vec<String>> {
    let shim = Shim::new();
    let only = "gate: {import: false, smoke: false}\n";
    shim.repo
        .write(".godot-guard.yml", &format!("{config}{only}"));
    let run = shim.run(&["gate"]);
    assert_eq!(run.status, 0, "{run:?}");
    let call = shim.calls().pop().expect("an analyzer call");
    let (_, names) = call.split_once(" --at-error ")?;
    Some(names.split(',').map(str::to_owned).collect())
}

#[test]
fn the_analyzer_requires_what_the_config_does_not_relax() {
    let (relaxed, kept) = (REQUIRED[0].0, REQUIRED[1].0);
    let names = required_of_godot(&format!("relaxed-warnings: [{relaxed}]\n")).unwrap();
    assert!(!names.iter().any(|name| name == relaxed), "{names:?}");
    assert!(names.iter().any(|name| name == kept), "{names:?}");
    for level in ["warn", "off"] {
        let config = format!("rules: {{analyzer-config: {level}}}\n");
        assert_eq!(required_of_godot(&config), None, "{level}");
    }
}

/// The analyzer step of a strict project under a real headless Godot: its status and output. None unless
/// GG_REAL_GODOT is set.
fn really_analyzed(files: &[(&str, &str)], config: &str) -> Option<common::Run> {
    if std::env::var_os("GG_REAL_GODOT").is_none() {
        eprintln!("skipped: set GG_REAL_GODOT to run the analyzer under Godot");
        return None;
    }
    let only = "gate: {format: false, lint: false, import: false, smoke: false}\n";
    let repo = Repo::new(files, Some(&format!("{config}{only}")));
    Some(repo.run(&["gate"]))
}

const UNUSED_VARIABLE: &str = "extends Node\n\n\nfunc f() -> void:\n\tvar x := 1\n";

#[test]
fn a_real_analyzer_passes_a_clean_project_and_fails_one_without_scripts() {
    let cases = [
        (
            &[("a.gd", CLEAN), (".b.gd", CLEAN)][..],
            0,
            "Analyzed 2 scripts, 0 failed to load.",
        ),
        (&[], 1, "ANALYZER: no scripts to analyze"),
        (
            &[("a.gd", UNUSED_VARIABLE)],
            1,
            "ANALYZER: failed to load res://a.gd",
        ),
    ];
    for (files, status, message) in cases {
        let Some(run) = really_analyzed(files, "") else {
            return;
        };
        assert_eq!(run.status, status, "{run:?}");
        assert!(run.stdout.contains(message), "{run:?}");
    }
}

#[test]
fn a_real_analyzer_loads_a_name_with_a_newline_and_not_its_sibling_twice() {
    let broken = "extends Node\n\nvar x: int = \"bad\"\n";
    let Some(run) = really_analyzed(&[("a.gd", CLEAN), ("\na.gd", broken)], "") else {
        return;
    };
    assert_eq!(run.status, 1, "{run:?}");
    let message = "Analyzed 2 scripts, 1 failed to load.";
    assert!(run.stdout.contains(message), "{run:?}");
}

#[test]
fn a_real_analyzer_reports_warnings_that_overrides_turn_off() {
    let project = common::strict_project();
    let feature = format!(
        "{project}gdscript/warnings/unused_variable.template=0\ngdscript/warnings/unused_variable.editor=0\n"
    );
    let lowered = "ANALYZER: debug/gdscript/warnings/unused_variable is effectively 0, not 2";
    let off = "[debug]\n\ngdscript/warnings/enable=false\n";
    let cases = [
        (("project.godot", feature.as_str()), "", lowered),
        (
            (
                "override.cfg",
                "[debug]\n\ngdscript/warnings/unused_variable=0\n",
            ),
            "",
            lowered,
        ),
        (
            ("override.cfg", off),
            "",
            "ANALYZER: debug/gdscript/warnings/enable is off",
        ),
        (
            ("addons/x/b.gd", CLEAN),
            "exclude: []\n",
            "ignores warnings under res://addons/, such as in res://addons/x/b.gd",
        ),
    ];
    for (file, config, message) in cases {
        let Some(run) = really_analyzed(&[("a.gd", CLEAN), file], config) else {
            return;
        };
        assert_eq!(run.status, 1, "{run:?}");
        assert!(run.stdout.contains(message), "{message}: {run:?}");
    }
}

#[test]
fn a_real_analyzer_allows_what_the_config_relaxes() {
    let relaxed = (
        "override.cfg",
        "[debug]\n\ngdscript/warnings/unused_variable=0\n",
    );
    for config in [
        "relaxed-warnings: [unused_variable]\n",
        "rules: {analyzer-config: off}\n",
    ] {
        let Some(run) = really_analyzed(&[("a.gd", UNUSED_VARIABLE), relaxed], config) else {
            return;
        };
        assert_eq!(run.status, 0, "{run:?}");
    }
}

#[test]
fn a_real_analyzer_loads_in_a_project_that_forbids_inferred_types() {
    let project = common::strict_project() + "gdscript/warnings/inferred_declaration=2\n";
    let typed = "extends Node\n\nvar a: int = 1\n";
    let files = [("project.godot", project.as_str()), ("a.gd", typed)];
    if let Some(run) = really_analyzed(&files, "") {
        assert_eq!(run.status, 0, "{run:?}");
    }
}

/// An autoload's `quit()` runs after the analyzer's and replaces its exit status.
#[test]
fn a_real_analyzer_fails_even_when_an_autoload_quits() {
    let project = common::strict_project() + "\n[autoload]\n\nBoot=\"*res://boot.gd\"\n";
    let quits = "extends Node\n\n\nfunc _ready() -> void:\n\tget_tree().quit()\n";
    let lowered = "[debug]\n\ngdscript/warnings/unused_variable=0\n";
    let files = [
        ("project.godot", project.as_str()),
        ("boot.gd", quits),
        ("override.cfg", lowered),
    ];
    if let Some(run) = really_analyzed(&files, "") {
        assert_eq!(run.status, 1, "{run:?}");
        let error = "ERROR: ANALYZER: 1 problem(s)";
        assert!(run.stdout.contains(error), "{run:?}");
    }
}
