//! `godot-guard init`: scaffold the config, hooks, and CI workflow.
//!
//! The templates are embedded at build time: the Python package's own hooks, and the crate's own
//! `godot-guard.yml`, which lists the keys added since 0.4.0, and `quality.yml`, which installs the release
//! binary where the Python package's installs the package with pip.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;

use crate::config::CONFIG_NAME;
use crate::error::{Failure, Result};
use crate::tools::{self, Discovery};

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
    // With no `.git` at or above the root and no GIT_DIR there is no repository to ask about. With
    // either, a git that fails is an error, not an absent repository.
    let repository = env::var_os("GIT_DIR").is_some()
        || root
            .ancestors()
            .any(|above| above.join(".git").symlink_metadata().is_ok());
    repository
        .then(|| tools::rev_parse(root, "--show-toplevel", Discovery::Inherited))
        .transpose()
}

/// git's stdout without its last newline; None when it exits with the `absent` status.
fn git(root: &Path, args: &[&str], absent: Option<i32>) -> Result<Option<OsString>> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        // It would make `git config` read and write that file instead of the repository's.
        .env_remove("GIT_CONFIG")
        .output()
        .map_err(|e| Failure::crash("git", e))?;
    if output.status.success() {
        let mut text = output.stdout;
        text.pop_if(|last| *last == b'\n');
        return Ok(Some(OsString::from_vec(text)));
    }
    if absent.is_some() && output.status.code() == absent {
        return Ok(None);
    }
    Err(tools::git_failed(args, &output.stderr))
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
        // `./` keeps cd from reading a leading dash as an option or searching CDPATH.
        &format!("set -eu\ncd {}\n", shell_quoted(&format!("./{project}"))),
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
    // Actions would evaluate `${{` in the name; this expression yields it as text.
    let literal = project.replace("${{", "${{ '${{' }}");
    let directory = serde_json::to_string(&literal).expect("a string is JSON");
    Ok(text.replacen(
        gate,
        &format!("        working-directory: {directory}\n{gate}"),
        1,
    ))
}

/// The project's path below the top of its repository, as the hooks and the workflow spell it.
fn project_below<'a>(root: &'a Path, top: &Path) -> Result<&'a str> {
    let below = root.strip_prefix(top).map_err(|_| {
        Failure::Crash(format!(
            "{} is not inside git's working tree {}",
            root.display(),
            top.display()
        ))
    })?;
    below.to_str().ok_or_else(|| {
        Failure::Crash(format!(
            "{}: the path below the git root is not UTF-8",
            root.display()
        ))
    })
}

fn planned(root: &Path, top: &Path) -> Result<Vec<Planned>> {
    let tests = if root.join("tests/run_tests.gd").is_file() {
        "[res://tests/run_tests.gd]"
    } else {
        "[]"
    };
    let project = project_below(root, top)?;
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
        at_top(".githooks/pre-commit", hook("pre-commit", project)),
        at_top(".githooks/pre-push", hook("pre-push", project)),
        at_top(".github/workflows/quality.yml", workflow(root, project)?),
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

/// The directory git is set to take hooks from, with `~` expanded; None when unset.
fn hooks_path(root: &Path) -> Result<Option<OsString>> {
    git(
        root,
        &["config", "--type=path", "--get", "core.hooksPath"],
        Some(1),
    )
}

/// Whether `configured`, which git reads from `top`, is the directory `init` writes the hooks to.
fn is_our_hooks(top: &Path, configured: &OsStr) -> bool {
    // A path that does not resolve is not the directory just written.
    fs::canonicalize(top.join(configured))
        .is_ok_and(|found| fs::canonicalize(top.join(HOOKS)).is_ok_and(|ours| found == ours))
}

/// Point git at the hooks, unless the clone already uses another directory for its own.
fn enable_hooks(root: &Path, top: &Path, configured: Option<OsString>) -> Result<()> {
    let Some(current) = configured else {
        git(root, &["config", "core.hooksPath", HOOKS], None)?;
        println!("ran git config core.hooksPath {HOOKS}");
        return Ok(());
    };
    let shown = current.to_string_lossy();
    if is_our_hooks(top, &current) {
        println!("git config core.hooksPath {shown} already runs the hooks");
    } else {
        println!(
            "kept git config core.hooksPath {shown}: call {HOOKS}/pre-commit and {HOOKS}/pre-push from its hooks"
        );
    }
    Ok(())
}

pub fn init(root: &Path) -> Result<i32> {
    let real_root = fs::canonicalize(root).map_err(|e| Failure::crash(root.display(), e))?;
    let top = git_top(&real_root)?;
    // Read before writing, so a config git cannot read leaves no files behind.
    let configured = match &top {
        Some(_) => hooks_path(&real_root)?,
        None => None,
    };
    for file in planned(&real_root, top.as_deref().unwrap_or(&real_root))? {
        write_new(&real_root, &file)?;
    }
    match top {
        Some(top) => enable_hooks(&real_root, &top, configured)?,
        None => {
            println!("not a git repository: run `git config core.hooksPath {HOOKS}` once it is")
        }
    }
    Ok(0)
}
