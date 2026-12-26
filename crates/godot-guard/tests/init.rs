//! Port of tests/test_init.py: `init`'s scaffolding, and the hook templates under a fake host-check.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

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
    git(&repo.root, &["init", "-q"]);
    repo
}

/// The variables git ties to one repository: its index, objects, directories and `-c` overrides.
static LOCAL_GIT_VARS: LazyLock<Vec<String>> = LazyLock::new(|| {
    let output = Command::new("git")
        .args(["rev-parse", "--local-env-vars"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let names = String::from_utf8(output.stdout).unwrap();
    names.lines().map(str::to_owned).collect()
});

/// `program` in `directory`, seeing no git config or repository but the fixture's own.
fn isolated(program: &str, directory: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(directory)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    for name in LOCAL_GIT_VARS.iter() {
        command.env_remove(name);
    }
    command
}

/// `godot-guard init` in `directory`, with `env` on top of the isolation.
fn init(directory: &Path, env: &[(&str, &str)]) -> Run {
    let output = isolated(env!("CARGO_BIN_EXE_godot-guard"), directory)
        .arg("init")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    Run {
        status: output.status.code().expect("an exit status"),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn read(root: &Path, name: &str) -> String {
    fs::read_to_string(root.join(name)).unwrap()
}

/// `init_repo` after a successful `init`, and that run.
fn initialized() -> (Repo, Run) {
    let repo = init_repo();
    let run = init(&repo.root, &[]);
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
    assert_eq!(git(&repo.root, &["config", "core.hooksPath"]), ".githooks");
    assert!(
        run.stdout
            .contains("ran git config core.hooksPath .githooks"),
        "{run:?}"
    );
}

#[test]
fn init_again_skips_everything_it_wrote() {
    let (repo, _) = initialized();
    let again = init(&repo.root, &[]);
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
    assert_eq!(init(&repo.root, &[]).status, 0);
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
    git(&repo.root, &["init", "-q"]);
    assert_eq!(init(&repo.root, &[]).status, 0);
    assert!(!repo.root.join("tools").exists());
}

#[test]
fn another_minor_version_gets_a_patch_number() {
    let repo = init_repo();
    repo.write(
        "project.godot",
        "config/features=PackedStringArray(\"4.8\", \"Forward Plus\")\n",
    );
    assert_eq!(init(&repo.root, &[]).status, 0);
    assert!(read(&repo.root, ".github/workflows/quality.yml").contains("version: 4.8.0\n"));
}

fn git(directory: &Path, args: &[&str]) -> String {
    let output = isolated("git", directory).args(args).output().unwrap();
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
    let run = init(&root, &[]);
    assert_eq!(run.status, 0, "{run:?}");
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
    let commit = isolated("git", top)
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm"])
        .arg("x")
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
    let run = init(&repo.root, &[]);
    assert_eq!(run.status, 0, "{run:?}");
    assert_eq!(git(&repo.root, &["config", "core.hooksPath"]), ".husky/_");
    assert!(
        run.stdout
            .contains("kept git config core.hooksPath .husky/_: call .githooks/pre-commit"),
        "{run:?}"
    );
}

#[test]
fn init_leaves_another_spelling_of_its_hooks_path_alone() {
    let (repo, _) = initialized();
    let absolute = repo.path(".githooks");
    for spelling in ["./.githooks", ".githooks/", absolute.as_str()] {
        git(&repo.root, &["config", "core.hooksPath", spelling]);
        let run = init(&repo.root, &[]);
        assert_eq!(run.status, 0, "{run:?}");
        assert_eq!(git(&repo.root, &["config", "core.hooksPath"]), spelling);
        assert!(run.stdout.contains("already runs the hooks"), "{run:?}");
        assert!(!run.stdout.contains("call .githooks"), "{run:?}");
    }
}

#[test]
fn init_ignores_an_alternate_git_config_file() {
    let (repo, root) = nested("game");
    git(&repo.root, &["config", "core.hooksPath", ".husky"]);
    let scratch = tempfile::tempdir().unwrap();
    let alternate = scratch.path().join("config");
    let run = init(&root, &[("GIT_CONFIG", alternate.to_str().unwrap())]);
    assert_eq!(run.status, 0, "{run:?}");
    assert!(
        run.stdout.contains("kept git config core.hooksPath .husky"),
        "{run:?}"
    );
    assert!(!alternate.exists(), "init wrote {alternate:?}");
}

/// Runs fixture tests in a child process, so the hostile variables never touch this one.
#[test]
fn fixtures_ignore_an_inherited_git_index_and_config() {
    let scratch = tempfile::tempdir().unwrap();
    let index = scratch.path().join("index");
    let config = scratch.path().join("config");
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "init_below_the_git_root_installs_hooks_and_ci_that_run",
            "init_points_git_at_the_hooks",
        ])
        .env("GIT_INDEX_FILE", &index)
        .env("GIT_CONFIG", &config)
        .env("GIT_CONFIG_PARAMETERS", "'core.hooksPath=parameters'")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "core.hooksPath")
        .env("GIT_CONFIG_VALUE_0", "counted")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("2 passed"),
        "{stdout}"
    );
    assert!(!index.exists(), "a fixture wrote {index:?}");
    assert!(!config.exists(), "a fixture wrote {config:?}");
}

/// A repository with a Godot project in the folder `name`.
fn nested(name: impl AsRef<Path>) -> (Repo, PathBuf) {
    let repo = Repo::new(&[], None);
    git(&repo.root, &["init", "-q"]);
    let root = repo.root.join(name);
    fs::create_dir(&root).unwrap();
    fs::rename(repo.root.join("project.godot"), root.join("project.godot")).unwrap();
    (repo, root)
}

fn assert_nothing_written(repo: &Repo, root: &Path) {
    for directory in [repo.root.as_path(), root] {
        for name in [".godot-guard.yml", ".githooks", ".github"] {
            assert!(!directory.join(name).exists(), "{name} in {directory:?}");
        }
    }
}

#[test]
fn both_hooks_run_in_the_project_despite_a_leading_dash_or_cdpath() {
    for name in ["-game", "game"] {
        let (repo, root) = nested(name);
        let run = init(&root, &[]);
        assert_eq!(run.status, 0, "{run:?}");
        let tools = tempfile::tempdir().unwrap();
        let guard = tools.path().join("godot-guard");
        fs::write(&guard, "#!/bin/sh\npwd -P > \"$LOG\"\n").unwrap();
        fs::set_permissions(&guard, fs::Permissions::from_mode(0o755)).unwrap();
        fs::create_dir(tools.path().join(name)).unwrap();
        for hook in [".githooks/pre-commit", ".githooks/pre-push"] {
            let log = tools.path().join("pwd.log");
            let path = format!(
                "{}:{}",
                tools.path().display(),
                std::env::var("PATH").unwrap()
            );
            let status = isolated("sh", &repo.root)
                .arg(hook)
                .env("PATH", path)
                .env("CDPATH", tools.path())
                .env("LOG", &log)
                .env("HOST_CHECK_ACTIVE", "1")
                .status()
                .unwrap();
            assert!(status.success(), "{hook} in {name}: {status}");
            assert_eq!(
                fs::read_to_string(&log).unwrap().trim_end(),
                root.to_str().unwrap(),
                "{hook}"
            );
            fs::remove_file(log).unwrap();
        }
    }
}

#[test]
fn an_expression_in_the_project_name_stays_literal_in_the_workflow() {
    let (repo, root) = nested("game-${{ github.ref }}");
    let run = init(&root, &[]);
    assert_eq!(run.status, 0, "{run:?}");
    let workflow = read(&repo.root, ".github/workflows/quality.yml");
    let wanted =
        "working-directory: \"game-${{ '${{' }} github.ref }}\"\n        run: godot-guard gate\n";
    assert!(workflow.contains(wanted), "{workflow}");
}

#[test]
fn init_reports_a_failed_git_discovery_before_writing() {
    let (repo, root) = nested("game");
    repo.write(".git/config", "[bad\n");
    let run = init(&root, &[]);
    assert_eq!(run.status, 1, "{run:?}");
    assert!(run.stderr.contains("bad config"), "{run:?}");
    assert_nothing_written(&repo, &root);
}

#[test]
fn init_reports_why_git_could_not_set_the_hooks_path() {
    let repo = init_repo();
    repo.write(".git/config.lock", "");
    let run = init(&repo.root, &[]);
    assert_eq!(run.status, 1, "{run:?}");
    assert!(run.stderr.contains("could not lock"), "{run:?}");
}

#[test]
fn init_refuses_a_work_tree_that_does_not_hold_the_project() {
    let (repo, root) = nested("game");
    let other = Repo::new(&[], None);
    git(&other.root, &["init", "-q"]);
    let env = [
        ("GIT_DIR", other.path(".git")),
        ("GIT_WORK_TREE", other.path("")),
    ];
    let env: Vec<_> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let run = init(&root, &env);
    assert_eq!(run.status, 1, "{run:?}");
    assert!(run.stderr.contains("is not inside"), "{run:?}");
    assert_nothing_written(&repo, &root);
}

// macOS refuses such a name in the file system itself.
#[cfg(target_os = "linux")]
#[test]
fn init_refuses_a_project_path_that_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt;

    let (repo, root) = nested(std::ffi::OsStr::from_bytes(b"game\xff"));
    let run = init(&root, &[]);
    assert_eq!(run.status, 1, "{run:?}");
    assert!(run.stderr.contains("not UTF-8"), "{run:?}");
    assert_nothing_written(&repo, &root);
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
