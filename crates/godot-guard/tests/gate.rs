//! Port of tests/test_gate.py's full-gate, directory, and run tests, through the binary with a fake
//! Godot on PATH; its staged-snapshot tests are in tests/staged.rs.
//!
//! gdformat and gdlint run in-process now, so where 0.4.0's tests read their shims' call log these read
//! the tools' own output. The parser warm-up tests have no counterpart: there is no gdtoolkit process.

mod common;

use std::path::Path;

use common::Repo;
use common::shim::{CLEAN, Shim, git};
use regex::Regex;

/// The analyzer copy that `call` ran, which must lint `res://scripts` and `res://` without `addons`.
fn analyzer_copy(call: &str, root: &str) -> String {
    let analyzer = Regex::new(&format!(
        r"^godot --headless --path {} --script (/\S+/analyze_scripts\.gd) -- --root res://scripts --root res:// --exclude addons/\*\*$",
        regex::escape(root)
    ))
    .unwrap();
    analyzer.captures(call).unwrap_or_else(|| panic!("{call}"))[1].to_owned()
}

#[test]
fn runs_every_step_in_order() {
    let shim = Shim::new();
    shim.repo.write("scripts/a.gd", CLEAN);
    shim.repo.write(
        ".godot-guard.yml",
        "paths: [scripts, .]\nexclude: [addons/**]\n\
         gate:\n  steps: ['echo step >> .bin/calls.log']\n  tests: [res://tests/run_tests.gd]\n",
    );
    let run = shim.run(&["gate"]);
    assert_eq!(run.status, 0, "{run:?}");
    let root = shim.repo.root.display().to_string();
    let mut calls = shim.calls();
    assert_eq!(calls.len(), 5, "{calls:?}");
    let script = analyzer_copy(&calls.remove(2), &root);
    assert!(
        !Path::new(&script).exists(),
        "the analyzer copy outlived the gate"
    );
    assert_eq!(
        calls,
        [
            "step".to_owned(),
            format!("godot --headless --path {root} --editor --quit"),
            format!("godot --headless --path {root} --script res://tests/run_tests.gd"),
            format!("godot --headless --path {root} --quit-after 3"),
        ]
    );
}

#[test]
fn godot_warning_fails_the_gate() {
    let shim = Shim::new();
    shim.godot(0, "echo 'WARNING: something odd'");
    let run = shim.run(&["gate"]);
    assert_eq!(run.status, 1);
    assert!(
        run.stdout
            .contains("WARNING: something odd\n== import failed"),
        "{run:?}"
    );
}

#[test]
fn a_captured_godot_step_keeps_its_output_and_warnings_still_fail() {
    let shim = Shim::new();
    shim.godot(0, "echo 'WARNING: something odd'");
    let run = shim.run(&["gate", "--jobs", "3"]);
    assert_eq!(run.status, 1);
    assert!(
        run.stdout
            .contains("== import\nWARNING: something odd\n== import failed"),
        "{run:?}"
    );
    assert!(run.stdout.ends_with("== failed: import\n"), "{run:?}");
}

const GODOT_ONLY: &str =
    "gate:\n  format: false\n  lint: false\n  import: false\n  analyzer: false\n  smoke: false\n";

#[test]
fn sharded_entries_run_one_process_per_shard() {
    let shim = Shim::new();
    shim.repo.write(
        ".godot-guard.yml",
        &format!("{GODOT_ONLY}  tests: [{{script: res://tests/run_tests.gd, shards: 2}}]\n"),
    );
    let run = shim.run(&["gate"]);
    assert_eq!(run.status, 0, "{run:?}");
    let root = shim.repo.root.display();
    assert_eq!(
        shim.calls(),
        [1, 2].map(|i| format!(
            "godot --headless --path {root} --script res://tests/run_tests.gd -- --shard={i}/2"
        ))
    );
    assert!(
        run.stdout
            .contains("== tests res://tests/run_tests.gd [2/2]"),
        "{run:?}"
    );
}

#[test]
fn a_mapping_with_one_shard_passes_the_argument_and_a_string_does_not() {
    let shim = Shim::new();
    let tests = "  tests: [res://tests/plain.gd, {script: res://tests/one.gd, shards: 1}]\n";
    shim.repo
        .write(".godot-guard.yml", &format!("{GODOT_ONLY}{tests}"));
    let run = shim.run(&["gate"]);
    assert_eq!(run.status, 0, "{run:?}");
    let root = shim.repo.root.display();
    assert_eq!(
        shim.calls(),
        [
            format!("godot --headless --path {root} --script res://tests/plain.gd"),
            format!("godot --headless --path {root} --script res://tests/one.gd -- --shard=1/1"),
        ]
    );
    assert!(
        run.stdout.contains("== tests res://tests/one.gd [1/1]"),
        "{run:?}"
    );
}

fn directories() -> Shim {
    let shim = Shim::new();
    for name in [
        "scripts/d.gd",
        "scripts/gen/e.gd",
        "scripts/.hidden/f.gd",
        "scripts/notes.txt",
    ] {
        shim.repo.write(name, CLEAN);
    }
    shim.repo
        .write(".godot-guard.yml", "paths: [.]\nexclude: [scripts/gen]\n");
    shim
}

#[test]
fn format_expands_directories() {
    let shim = directories();
    shim.repo.write("scripts/d.gd", "extends Node\nvar a=1\n");
    let run = shim.run(&[
        "format",
        &shim.repo.path("scripts"),
        &shim.repo.path("a.gd"),
    ]);
    assert_eq!(run.status, 0, "{run:?}");
    assert_eq!(
        run.stdout,
        "reformatted scripts/d.gd\n1 file reformatted, 1 file left unchanged.\n"
    );
}

#[test]
fn fast_gate_expands_directories() {
    let shim = directories();
    let run = shim.run(&["gate", "--fast", &shim.repo.path("scripts")]);
    assert_eq!(run.status, 0, "{run:?}");
    assert!(
        run.stdout
            .contains("== format\n1 file would be left unchanged\n"),
        "{run:?}"
    );
    assert!(
        run.stdout.contains("0 errors, 0 warnings, 1 file\n"),
        "{run:?}"
    );
}

/// `scripts/ok.gd` beside a dangling `.gd` link and a `.gd` socket, which are not scripts; the socket
/// lives as long as the listener.
fn non_file_script_entries() -> (Repo, std::os::unix::net::UnixListener) {
    let repo = Repo::new(&[("scripts/ok.gd", CLEAN)], None);
    std::os::unix::fs::symlink("missing.gd", repo.root.join("scripts/dangling.gd")).unwrap();
    std::os::unix::fs::symlink("loop.gd", repo.root.join("scripts/loop.gd")).unwrap();
    let socket =
        std::os::unix::net::UnixListener::bind(repo.root.join("scripts/socket.gd")).unwrap();
    (repo, socket)
}

/// Every fast step of a named-directory or full gate sees the same one file.
#[test]
fn gate_steps_skip_non_file_script_entries() {
    let (repo, _socket) = non_file_script_entries();
    let scripts = repo.path("scripts");
    let reports = [
        "== format\n1 file would be left unchanged\n",
        "== lint\nSuccess: no problems found\n",
        "0 errors, 0 warnings, 1 file\n",
    ];
    for args in [&["gate", "--fast", &scripts][..], &["gate", "--fast"]] {
        let run = repo.run(args);
        assert_eq!(run.status, 0, "{run:?}");
        let missing: Vec<&str> = reports
            .into_iter()
            .filter(|r| !run.stdout.contains(r))
            .collect();
        assert!(missing.is_empty(), "{missing:?}: {run:?}");
    }
}

#[test]
fn commands_skip_non_file_script_entries() {
    let (repo, _socket) = non_file_script_entries();
    for (command, report) in [
        ("format", "1 file left unchanged"),
        ("lint", "Success: no problems found"),
        ("check", "0 errors, 0 warnings, 1 file"),
    ] {
        let run = repo.run(&[command, &repo.path("scripts")]);
        assert_eq!(run.status, 0, "{command}: {run:?}");
        assert!(run.stdout.contains(report), "{command}: {run:?}");
    }
}

#[test]
fn inaccessible_script_fails_the_gate_and_preserves_the_baseline() {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;

    let repo = Repo::new(&[("scripts/real.gd", CLEAN)], None);
    let baseline = r#"{"cognitive-complexity":{"scripts/real.gd::busy":4}}"#;
    let path = repo.write(godot_guard::config::BASELINE_NAME, baseline);
    let scripts = repo.root.join("scripts");
    fs::set_permissions(&scripts, Permissions::from_mode(0o400)).unwrap();
    // Privileged users can still search the directory.
    if scripts.join("real.gd").metadata().is_ok() {
        fs::set_permissions(&scripts, Permissions::from_mode(0o700)).unwrap();
        return;
    }
    let gate = repo.run(&["gate", "--fast", &repo.path("scripts")]);
    repo.write(
        ".godot-guard.yml",
        "gate:\n  format: false\n  lint: false\n",
    );
    let explicit = repo.run(&["gate", "--fast", &repo.path("scripts/real.gd")]);
    let tighten = repo.run(&["baseline"]);
    fs::set_permissions(&scripts, Permissions::from_mode(0o700)).unwrap();
    assert_permission_error(gate, "real.gd");
    assert!(explicit.stdout.contains("== check"), "{explicit:?}");
    assert_permission_error(explicit, "real.gd");
    assert_permission_error(tighten, "real.gd");
    assert_eq!(fs::read_to_string(path).unwrap(), baseline);
}

fn assert_permission_error(run: common::Run, path: &str) {
    assert_ne!(run.status, 0, "{run:?}");
    assert!(run.stderr.contains(path), "{run:?}");
    assert!(run.stderr.contains("Permission denied"), "{run:?}");
}

/// The skip notes reach stderr in argument order; tests/selection.rs covers which arguments are skipped.
#[test]
fn hidden_or_excluded_arguments_select_nothing() {
    let shim = directories();
    let names = [
        "scripts/.hidden",
        "scripts/.hidden/f.gd",
        "scripts/gen",
        "scripts/gen/e.gd",
    ];
    let paths: Vec<String> = names.iter().map(|name| shim.repo.path(name)).collect();
    let mut args = vec!["format"];
    args.extend(paths.iter().map(String::as_str));
    let run = shim.run(&args);
    assert_eq!(run.status, 0, "{run:?}");
    assert_eq!(
        run.stdout,
        "godot-guard format: no GDScript files selected\n"
    );
    assert_eq!(
        run.stderr,
        concat!(
            "godot-guard: skipping scripts/.hidden: hidden directories are not scanned\n",
            "godot-guard: skipping scripts/.hidden/f.gd: hidden directories are not scanned\n",
            "godot-guard: skipping scripts/gen: it matches exclude\n",
            "godot-guard: skipping scripts/gen/e.gd: it matches exclude\n",
        )
    );
}

#[test]
fn staged_scripts_in_hidden_directories_are_not_selected() {
    let shim = directories();
    shim.init();
    git(&shim.repo.root, &["add", "scripts/.hidden/f.gd"]);
    let run = shim.run(&["gate", "--fast", "--staged"]);
    assert_eq!(run.status, 0, "{run:?}");
    assert!(run.stdout.contains("no GDScript files selected"), "{run:?}");
}

#[test]
fn staged_and_files_together_are_refused() {
    let shim = Shim::new();
    let run = shim.run(&["gate", "--staged", "a.gd"]);
    assert_eq!(
        (run.status, run.stderr.as_str()),
        (1, "godot-guard gate: pass --staged or files, not both\n")
    );
}

#[test]
fn a_bad_config_is_reported_before_the_staged_and_files_conflict() {
    let repo = Repo::new(&[], Some("limits: {cognitive: 0.5}\n"));
    let run = repo.run(&["gate", "--staged", "a.gd"]);
    assert_eq!(run.status, 2, "{run:?}");
    assert!(
        run.stderr.starts_with("godot-guard: .godot-guard.yml: "),
        "{run:?}"
    );
}

#[test]
fn run_fails_on_diagnostics_and_keeps_the_exit_status() {
    let shim = Shim::new();
    for (extra, status, expected) in [
        ("echo 'WARNING: unused variable'", 0, 1),
        ("echo '  SCRIPT ERROR: Parse Error'", 0, 1),
        // After unfinished output, the location line tells Godot's own label from a script's text.
        ("printf '.ERROR: boom\\n   at: push_error\\n'", 0, 1),
        ("printf '.WARNING: odd\\n     at: push_warning\\n'", 0, 1),
        ("printf 'saw ERROR: 3 times\\ndone\\n'", 0, 0),
        ("echo 'Godot Engine v4.7.1'", 0, 0),
        ("echo bye", 3, 3),
    ] {
        shim.godot(status, extra);
        let run = shim.run(&["run", "--", "--headless", "--version"]);
        assert_eq!(run.status, expected, "{extra}: {run:?}");
        let printed = extra
            .trim_start_matches("echo ")
            .trim_start_matches("printf ");
        let printed = printed.trim_matches('\'').replace("\\n", "\n");
        assert_eq!(run.stdout.trim_end(), printed.trim_end());
    }
    assert_eq!(shim.calls().last().unwrap(), "godot --headless --version");
}

#[test]
fn a_missing_godot_fails_the_step_with_127() {
    let shim = Shim::new();
    shim.repo.write(
        ".godot-guard.yml",
        "gate:\n  format: false\n  lint: false\n  analyzer: false\n  smoke: false\n",
    );
    if Path::new(godot_guard::tools::MAC_GODOT).exists() {
        return; // the app bundle is the last fallback; with it installed, Godot is never missing
    }
    let run = shim.repo.run_in(
        &shim.repo.root,
        &["gate"],
        &[("GODOT", ""), ("PATH", "/nonexistent")],
    );
    assert_eq!(run.status, 1, "{run:?}");
    assert!(
        run.stdout.contains(
            "== import\ngodot-guard: Godot 4 not found: set $GODOT or put godot on PATH\n"
        )
    );
}

/// The embedded analyzer script under a real headless Godot; set GG_REAL_GODOT to run it.
#[test]
fn the_analyzer_under_a_real_godot() {
    if std::env::var_os("GG_REAL_GODOT").is_none() {
        eprintln!("skipped: set GG_REAL_GODOT to run the analyzer under Godot");
        return;
    }
    let repo = Repo::new(
        &[
            ("a.gd", CLEAN),
            ("scripts/b.gd", CLEAN),
            ("empty/notes.txt", ""),
        ],
        None,
    );
    let analyzer = repo.write(".analyzer/analyze_scripts.gd", godot_guard::gate::ANALYZER);
    let analyze = |roots: &[&str]| {
        let mut args = vec![
            "run".to_owned(),
            "--headless".into(),
            "--path".into(),
            repo.path("."),
        ];
        args.extend([
            "--script".into(),
            analyzer.to_string_lossy().into_owned(),
            "--".into(),
        ]);
        args.extend(
            roots
                .iter()
                .flat_map(|root| ["--root".to_owned(), root.to_string()]),
        );
        repo.run(&args.iter().map(String::as_str).collect::<Vec<_>>())
    };
    let cases = [
        (
            &["res://a.gd"][..],
            0,
            "Analyzed 1 scripts, 0 failed to load.",
        ),
        (
            &["res://missing", "res://a.gd"],
            1,
            "ANALYZER: root res://missing does not exist",
        ),
        (
            &["res://empty"],
            1,
            "ANALYZER: no scripts under res://empty",
        ),
    ];
    for (roots, status, message) in cases {
        let run = analyze(roots);
        assert_eq!(run.status, status, "{run:?}");
        assert!(run.stdout.contains(message), "{run:?}");
    }
}

/// A command that needs `$XDG_DATA_HOME` to be a directory and logs it.
const TEST_COMMAND: &str =
    r#"test -d "$XDG_DATA_HOME" && echo "command $XDG_DATA_HOME" >> .bin/calls.log"#;

/// The gate with a logging `steps` entry, the import, one test script, TEST_COMMAND, and `smoke`, run with
/// `.bin` as the inherited `XDG_DATA_HOME`.
fn test_command_gate(args: &[&str], smoke: &str) -> (Shim, common::Run, String) {
    let shim = Shim::new();
    shim.repo.write(
        ".godot-guard.yml",
        &format!(
            "gate:\n  format: false\n  lint: false\n  analyzer: false\n  smoke: {smoke}\n  \
             steps: ['echo \"step $XDG_DATA_HOME\" >> .bin/calls.log']\n  \
             tests: [res://tests/run_tests.gd]\n  test-commands: ['{TEST_COMMAND}']\n"
        ),
    );
    let (godot, inherited) = (shim.repo.path(".bin/godot"), shim.repo.path(".bin"));
    let env = [
        ("GODOT", godot.as_str()),
        ("XDG_DATA_HOME", inherited.as_str()),
    ];
    let run = shim.repo.run_in(&shim.repo.root, args, &env);
    (shim, run, inherited)
}

#[test]
fn serial_test_commands_run_after_the_tests_and_before_smoke_unisolated() {
    let (shim, run, inherited) = test_command_gate(&["gate", "--jobs", "1"], "[--quit-after, '3']");
    assert_eq!(run.status, 0, "{run:?}");
    let root = shim.repo.root.display();
    assert_eq!(
        shim.calls(),
        [
            format!("step {inherited}"),
            format!("godot --headless --path {root} --editor --quit"),
            format!("godot --headless --path {root} --script res://tests/run_tests.gd"),
            format!("command {inherited}"),
            format!("godot --headless --path {root} --quit-after 3"),
        ]
    );
    assert!(
        run.stdout
            .contains(&format!("== {TEST_COMMAND} passed in ")),
        "{run:?}"
    );
}

#[test]
fn parallel_test_commands_run_after_the_import_with_a_fresh_data_dir() {
    let (shim, run, inherited) = test_command_gate(&["gate", "--jobs", "2"], "false");
    assert_eq!(run.status, 0, "{run:?}");
    let calls = shim.calls();
    assert_eq!(calls.len(), 4, "{calls:?}");
    assert_eq!(calls[0], format!("step {inherited}"));
    assert!(calls[1].ends_with(" --editor --quit"), "{calls:?}");
    let command = calls[2..]
        .iter()
        .find_map(|call| call.strip_prefix("command "))
        .unwrap_or_else(|| panic!("{calls:?}"));
    assert_fresh_data_dir(command, &inherited);
}

/// `command` ran under its own `godot-guard-` data dir, not `inherited`, and the step removed it.
fn assert_fresh_data_dir(command: &str, inherited: &str) {
    let data = Path::new(command);
    assert_ne!(command, inherited);
    assert!(
        data.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("godot-guard-"),
        "{command}"
    );
    assert!(!data.exists(), "the data dir outlived the step");
}

#[test]
fn fast_gate_skips_test_commands() {
    let (shim, run, _) = test_command_gate(&["gate", "--fast"], "false");
    assert_eq!(run.status, 0, "{run:?}");
    assert!(shim.calls().is_empty(), "{:?}", shim.calls());
    assert!(!run.stdout.contains(TEST_COMMAND), "{run:?}");
}

#[test]
fn directory_argument_behind_unsearchable_parent_fails_instead_of_selecting_nothing() {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;

    let repo = Repo::new(
        &[
            ("scripts/locked/sub/real.gd", CLEAN),
            ("scripts/locked/v1.2/real.gd", CLEAN),
        ],
        None,
    );
    let locked = repo.root.join("scripts/locked");
    fs::set_permissions(&locked, Permissions::from_mode(0o400)).unwrap();
    if locked.join("sub").metadata().is_err() {
        for dir in ["scripts/locked/sub", "scripts/locked/v1.2"] {
            let dir_arg = repo.path(dir);
            for args in [&["check", &dir_arg][..], &["gate", "--fast", &dir_arg]] {
                assert_permission_error(repo.run(args), dir);
            }
        }
    }
    fs::set_permissions(&locked, Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn unreadable_directory_stops_selection_before_baseline_updates() {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;

    let repo = Repo::new(
        &[
            ("scripts/clean.gd", CLEAN),
            ("scripts/locked/real.gd", CLEAN),
            ("scripts/locked/notes.txt", "notes"),
        ],
        None,
    );
    let baseline = r#"{"cognitive-complexity":{"scripts/locked/real.gd::busy":4}}"#;
    let path = repo.write(godot_guard::config::BASELINE_NAME, baseline);
    let locked = repo.root.join("scripts/locked");
    fs::set_permissions(&locked, Permissions::from_mode(0o000)).unwrap();
    if locked.read_dir().is_err() {
        for args in [
            &["gate", "--fast"][..],
            &["check", &repo.path("scripts/locked/notes.txt")],
            &["check", &repo.path("scripts/locked")],
            &["baseline"],
        ] {
            assert_permission_error(repo.run(args), "scripts/locked");
        }
        assert_eq!(fs::read_to_string(path).unwrap(), baseline);
    }
    fs::set_permissions(&locked, Permissions::from_mode(0o700)).unwrap();
}
