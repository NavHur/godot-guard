//! Port of tests/test_init.py: `init`'s scaffolding, and the hook templates under a fake host-check.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use common::{Repo, Run};
use godot_guard::config::{Config, TestScript};
use godot_guard::scaffold::TEMPLATES;

fn init_repo() -> Repo {
    let repo = Repo::new(
        &[
            ("tests/run_tests.gd", "extends SceneTree\n"),
            ("tools/requirements-lint.txt", "gdtoolkit==4.5.0\n"),
        ],
        None,
    );
    repo.write(
        "project.godot",
        "config/features=PackedStringArray(\"4.7\", \"GL Compatibility\")\n",
    );
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo.root)
            .status()
            .unwrap()
            .success()
    );
    repo
}

fn read(root: &Path, name: &str) -> String {
    fs::read_to_string(root.join(name)).unwrap()
}

/// `init_repo` after a successful `init`, and that run.
fn initialized() -> (Repo, Run) {
    let repo = init_repo();
    let run = repo.run(&["init"]);
    assert_eq!(run.status, 0, "{run:?}");
    (repo, run)
}

#[test]
fn init_lists_the_repos_test_runner_and_no_test_commands() {
    let (repo, _) = initialized();
    assert_eq!(
        repo.config().gate.tests,
        [TestScript {
            script: "res://tests/run_tests.gd".into(),
            shards: None
        }]
    );
    assert!(repo.config().gate.test_commands.is_empty());
}

#[test]
fn init_writes_an_executable_hook_and_the_workflow() {
    let (repo, run) = initialized();
    let root = &repo.root;
    let hook = root.join(".githooks/pre-commit");
    assert_ne!(fs::metadata(&hook).unwrap().permissions().mode() & 0o111, 0);
    assert!(read(root, ".githooks/pre-commit").contains("gate --fast --staged"));
    assert!(read(root, ".github/workflows/quality.yml").contains("version: 4.7.1"));
    assert!(
        run.stdout.contains("wrote .github/workflows/quality.yml"),
        "{run:?}"
    );
}

#[test]
fn init_keeps_an_existing_requirements_file() {
    let (repo, run) = initialized();
    assert_eq!(
        read(&repo.root, "tools/requirements-lint.txt"),
        "gdtoolkit==4.5.0\n"
    );
    assert!(!run.stdout.contains("requirements-lint"), "{run:?}");
}

#[test]
fn init_points_git_at_the_hooks() {
    let (repo, run) = initialized();
    let hooks = Command::new("git")
        .args(["config", "core.hooksPath"])
        .current_dir(&repo.root)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&hooks.stdout).trim(), ".githooks");
    assert!(
        run.stdout
            .contains("ran git config core.hooksPath .githooks"),
        "{run:?}"
    );
}

#[test]
fn init_again_skips_everything_it_wrote() {
    let (repo, _) = initialized();
    let again = repo.run(&["init"]);
    assert_eq!(again.status, 0, "{again:?}");
    assert_eq!(again.stdout.matches("skipped").count(), 4, "{again:?}");
}

/// Pattern and Gate have no PartialEq, so compare the Debug form of each key.
fn unequatable_keys(config: &Config) -> String {
    format!(
        "{:?} {:?} {:?}",
        config.exclude, config.boundaries, config.gate
    )
}

#[test]
fn scaffolded_config_matches_the_loader_defaults() {
    let (repo, _) = initialized();
    let scaffolded = repo.config();
    let mut defaults = Config::new(repo.root.clone());
    // The one deliberate difference: init lists the repo's run_tests.gd under gate.tests.
    defaults.gate.tests = scaffolded.gate.tests.clone();
    let keys = |config: &Config| {
        (
            config.paths.clone(),
            config.limits.clone(),
            config.rules.clone(),
            config.relaxed_warnings.clone(),
            unequatable_keys(config),
        )
    };
    assert_eq!(keys(&scaffolded), keys(&defaults));
}

#[test]
fn ci_installs_the_release_binary_without_python() {
    let (repo, _) = initialized();
    let workflow = read(&repo.root, ".github/workflows/quality.yml");
    let url = format!(
        "https://github.com/PedroNavHur/godot-guard/releases/download/v{}/godot-guard-x86_64-unknown-linux-gnu.tar.gz",
        env!("CARGO_PKG_VERSION")
    );
    for wanted in [url.as_str(), "run: godot-guard gate"] {
        assert!(workflow.contains(wanted), "{wanted}: {workflow}");
    }
    for unwanted in ["pip", "python", "{version}", "{godot_version}"] {
        assert!(!workflow.contains(unwanted), "{unwanted}: {workflow}");
    }
}

#[test]
fn scaffolded_workflow_pins_actions() {
    let repo = init_repo();
    assert_eq!(repo.run(&["init"]).status, 0);
    let workflow = read(&repo.root, ".github/workflows/quality.yml");
    let refs: Vec<_> = workflow
        .lines()
        .filter_map(|line| line.trim().trim_start_matches("- ").strip_prefix("uses: "))
        .collect();
    assert!(!refs.is_empty());
    let pinned = regex::Regex::new(r"@[0-9a-f]{40} # v\d+\.\d+\.\d+$").unwrap();
    for action in refs {
        assert!(pinned.is_match(action), "{action}");
    }
}

#[test]
fn init_without_a_requirements_file_writes_none() {
    let repo = Repo::new(&[], None);
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo.root)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(repo.run(&["init"]).status, 0);
    assert!(!repo.root.join("tools").exists());
}

#[test]
fn another_minor_version_gets_a_patch_number() {
    let repo = init_repo();
    repo.write(
        "project.godot",
        "config/features=PackedStringArray(\"4.8\", \"Forward Plus\")\n",
    );
    assert_eq!(repo.run(&["init"]).status, 0);
    assert!(read(&repo.root, ".github/workflows/quality.yml").contains("version: 4.8.0\n"));
}

fn git(directory: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(directory)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn init_below_the_git_root_installs_hooks_and_ci_that_run() {
    let project = "my game's";
    let repo = Repo::new(&[], None);
    let top = &repo.root;
    git(top, &["init", "-q"]);
    fs::remove_file(top.join("project.godot")).unwrap();
    repo.write(
        &format!("{project}/project.godot"),
        &common::strict_project(),
    );
    repo.write(&format!("{project}/bad.gd"), "extends Node\nvar  x=1\n");
    let binary = env!("CARGO_BIN_EXE_godot-guard");
    let root = top.join(project);
    let init = Command::new(binary)
        .arg("init")
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(init.status.success(), "{init:?}");
    assert!(root.join(".godot-guard.yml").is_file());
    assert!(!root.join(".githooks").exists() && !root.join(".github").exists());
    assert!(
        read(top, ".github/workflows/quality.yml")
            .contains("working-directory: \"my game's\"\n        run: godot-guard gate\n")
    );

    git(top, &["add", "-A"]);
    let tools = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(binary, tools.path().join("godot-guard")).unwrap();
    let path = format!(
        "{}:{}",
        tools.path().display(),
        std::env::var("PATH").unwrap()
    );
    let commit = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm"])
        .arg("x")
        .current_dir(top)
        .env("PATH", path)
        .env("HOST_CHECK_ACTIVE", "1")
        .output()
        .unwrap();
    let output = String::from_utf8_lossy(&commit.stderr) + String::from_utf8_lossy(&commit.stdout);
    assert!(
        !commit.status.success() && output.contains("would reformat bad.gd"),
        "{output}"
    );
}

#[test]
fn init_keeps_a_hooks_path_that_is_already_set() {
    let repo = init_repo();
    git(&repo.root, &["config", "core.hooksPath", ".husky/_"]);
    let run = repo.run(&["init"]);
    assert_eq!(run.status, 0, "{run:?}");
    assert_eq!(git(&repo.root, &["config", "core.hooksPath"]), ".husky/_");
    assert!(
        run.stdout
            .contains("kept git config core.hooksPath .husky/_: call .githooks/pre-commit"),
        "{run:?}"
    );
}

const HOST_CHECK: &str = r#"#!/bin/sh
if [ "${HOST_CHECK_ACTIVE:-}" = 1 ]; then echo nested >> "$LOG"; exit 64; fi
echo "host-check $*" >> "$LOG"
HOST_CHECK_ACTIVE=1 exec "$@"
"#;
const GUARD: &str = "#!/bin/sh\necho \"godot-guard $*\" >> \"$LOG\"\n";

/// Run the `name` hook template under a fake host-check that refuses nesting, as the real one does.
fn hook(name: &str, active: Option<&str>) -> (i32, Vec<String>) {
    let temp = tempfile::tempdir().unwrap();
    for (tool, text) in [("host-check", HOST_CHECK), ("godot-guard", GUARD)] {
        let path = temp.path().join(tool);
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let script = temp.path().join(format!("{name}.sh"));
    let template = TEMPLATES.iter().find(|(file, _)| *file == name).unwrap().1;
    fs::write(&script, template).unwrap();
    let log = temp.path().join("calls.log");
    let path = format!(
        "{}:{}",
        temp.path().display(),
        std::env::var("PATH").unwrap()
    );
    let mut command = Command::new("sh");
    command
        .arg(&script)
        .current_dir(temp.path())
        .env("PATH", path)
        .env("LOG", &log)
        .env_remove("HOST_CHECK_ACTIVE");
    if let Some(active) = active {
        command.env("HOST_CHECK_ACTIVE", active);
    }
    let status = command.status().unwrap().code().unwrap();
    (
        status,
        fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect(),
    )
}

#[test]
fn hooks_queue_through_host_check() {
    let expected = [
        "host-check godot-guard gate --fast --staged",
        "godot-guard gate --fast --staged",
    ];
    assert_eq!(
        hook("pre-commit", None),
        (0, expected.map(String::from).to_vec())
    );
}

#[test]
fn hooks_inside_a_host_check_job_run_directly() {
    assert_eq!(
        hook("pre-push", Some("1")),
        (0, vec!["godot-guard gate".to_owned()])
    );
}
