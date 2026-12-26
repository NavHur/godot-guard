//! `godot-guard init`: scaffold the config, hooks, and CI workflow.
//!
//! The templates are embedded at build time: the Python package's own hooks, and the crate's own
//! `godot-guard.yml`, which lists the keys added since 0.4.0, and `quality.yml`, which installs the release
//! binary where the Python package's installs the package with pip.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;

use crate::config::CONFIG_NAME;
use crate::error::{Failure, Result};

pub const TEMPLATES: [(&str, &str); 4] = [
    (
        "godot-guard.yml",
        include_str!("../templates/godot-guard.yml"),
    ),
    (
        "pre-commit",
        include_str!("../../../src/godot_guard/templates/pre-commit"),
    ),
    (
        "pre-push",
        include_str!("../../../src/godot_guard/templates/pre-push"),
    ),
    ("quality.yml", include_str!("../templates/quality.yml")),
];
const FALLBACK_GODOT: &str = "4.7.1";
const HOOKS: &str = ".githooks";

static FEATURES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"config/features=PackedStringArray\("(\d+\.\d+(?:\.\d+)?)""#)
        .expect("a valid pattern")
});

/// The project's `config/features` version. A bare minor gets the fallback's patch, or `.0`: the workflow's
/// setup action accepts only a full `MAJOR.MINOR.PATCH`.
fn godot_version(root: &Path) -> Result<String> {
    let project = root.join("project.godot");
    let text = if project.is_file() {
        fs::read_to_string(&project).map_err(|e| Failure::crash(project.display(), e))?
    } else {
        String::new()
    };
    let Some(found) = FEATURES.captures(&text) else {
        return Ok(FALLBACK_GODOT.to_owned());
    };
    let version = &found[1];
    Ok(if FALLBACK_GODOT.starts_with(&format!("{version}.")) {
        FALLBACK_GODOT.to_owned()
    } else if version.matches('.').count() == 1 {
        format!("{version}.0")
    } else {
        version.to_owned()
    })
}

pub fn template(name: &str, values: &[(&str, &str)]) -> String {
    let (_, text) = TEMPLATES
        .iter()
        .find(|(file, _)| *file == name)
        .expect("a known template");
    values.iter().fold(text.to_string(), |text, (key, value)| {
        text.replace(&format!("{{{key}}}"), value)
    })
}

/// A file `init` writes, at a path below the project or the top of its repository.
struct Planned {
    base: PathBuf,
    relative: &'static str,
    text: String,
}

/// The top of the git working tree that holds the project; None outside a repository.
fn git_top(root: &Path) -> Result<Option<PathBuf>> {
    let shown = git(root, &["rev-parse", "--show-toplevel"])?;
    shown
        .map(|top| fs::canonicalize(&top).map_err(|e| Failure::crash(top, e)))
        .transpose()
}

/// git's stdout without its last newline; None when git fails.
fn git(root: &Path, args: &[&str]) -> Result<Option<String>> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| Failure::crash("git", e))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let text = text.strip_suffix('\n').unwrap_or(&text).to_owned();
    Ok(output.status.success().then_some(text))
}

/// `text` in single quotes, for a shell script.
fn shell_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The hook template `name`, which git runs from `top`, moving to the project first when it is below.
fn hook(name: &str, project: &str) -> String {
    let text = template(name, &[]);
    if project.is_empty() {
        return text;
    }
    text.replacen(
        "set -eu\n",
        &format!("set -eu\ncd {}\n", shell_quoted(project)),
        1,
    )
}

/// The CI workflow, whose Gate step runs in the project when it is below the top of the repository.
fn workflow(root: &Path, project: &str) -> Result<String> {
    let text = template(
        "quality.yml",
        &[
            ("godot_version", &godot_version(root)?),
            ("version", env!("CARGO_PKG_VERSION")),
        ],
    );
    if project.is_empty() {
        return Ok(text);
    }
    let gate = "        run: godot-guard gate\n";
    let directory = serde_json::to_string(project).expect("a string is JSON");
    Ok(text.replacen(
        gate,
        &format!("        working-directory: {directory}\n{gate}"),
        1,
    ))
}

fn planned(root: &Path, top: &Path) -> Result<Vec<Planned>> {
    let tests = if root.join("tests/run_tests.gd").is_file() {
        "[res://tests/run_tests.gd]"
    } else {
        "[]"
    };
    let project = root
        .strip_prefix(top)
        .expect("a project inside its repository")
        .to_string_lossy();
    let at_top = |relative, text| Planned {
        base: top.to_owned(),
        relative,
        text,
    };
    Ok(vec![
        Planned {
            base: root.to_owned(),
            relative: CONFIG_NAME,
            text: template("godot-guard.yml", &[("tests", tests)]),
        },
        at_top(".githooks/pre-commit", hook("pre-commit", &project)),
        at_top(".githooks/pre-push", hook("pre-push", &project)),
        at_top(".github/workflows/quality.yml", workflow(root, &project)?),
    ])
}

fn write_new(root: &Path, file: &Planned) -> Result<()> {
    let relative = file.relative;
    let path = file.base.join(relative);
    let shown = if file.base == root {
        relative.to_owned()
    } else {
        path.display().to_string()
    };
    if path.exists() {
        println!("skipped {shown}: already exists");
        return Ok(());
    }
    let failed = |e: std::io::Error| Failure::crash(path.display(), e);
    fs::create_dir_all(path.parent().expect("a file below the root")).map_err(failed)?;
    fs::write(&path, &file.text).map_err(failed)?;
    if relative.starts_with(".githooks/") {
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).map_err(failed)?;
    }
    println!("wrote {shown}");
    Ok(())
}

/// Point git at the hooks, unless the clone already uses another directory for its own.
fn enable_hooks(root: &Path) -> Result<()> {
    match git(root, &["config", "core.hooksPath"])? {
        Some(current) if current != HOOKS => {
            println!(
                "kept git config core.hooksPath {current}: call {HOOKS}/pre-commit and {HOOKS}/pre-push from its hooks"
            );
        }
        _ => {
            git(root, &["config", "core.hooksPath", HOOKS])?
                .ok_or_else(|| Failure::crash("git", "could not set core.hooksPath"))?;
            println!("ran git config core.hooksPath {HOOKS}");
        }
    }
    Ok(())
}

pub fn init(root: &Path) -> Result<i32> {
    let top = git_top(root)?;
    let real_root = fs::canonicalize(root).map_err(|e| Failure::crash(root.display(), e))?;
    for file in planned(&real_root, top.as_deref().unwrap_or(&real_root))? {
        write_new(&real_root, &file)?;
    }
    if top.is_some() {
        enable_hooks(root)?;
    } else {
        println!("not a git repository: run `git config core.hooksPath {HOOKS}` once it is");
    }
    Ok(0)
}
