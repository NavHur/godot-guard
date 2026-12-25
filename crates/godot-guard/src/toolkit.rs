//! gdformat and gdlint, run in-process where 0.4.0 runs gdtoolkit's commands.
//!
//! Each takes the command's arguments and runs in `root`, as 0.4.0's child did. With an echo, the command's
//! stdout and stderr merge into it in the order it writes them, as the pipe 0.4.0 reads merges them;
//! without, they go to the terminal's streams.

use std::cell::RefCell;
use std::io::{self, Write};
use std::path::Path;

use gdlint::config::Fallback;
use pycompat::yaml::Value;

use crate::error::{Failure, Result};
use crate::tools::{self, Echo};

/// The fleet's local variable names: snake case, where a leading `_` marks an unused local, as the analyzer
/// expects.
const FLEET_LOCAL_NAME: &str = "_?[a-z][a-z0-9]*(_[a-z0-9]+)*";
/// Directories gdlint's walk skips under the fleet policy.
const FLEET_EXCLUDED_DIRECTORIES: [&str; 3] = [".git", ".godot", ".venv"];

/// The gdlint config used where a project has no `gdlintrc` or `.gdlintrc`: gdtoolkit's defaults, with
/// the fleet's local variable names and excluded directories.
pub fn fleet_policy() -> Fallback {
    let mut entries = gdlint::config::default_entries();
    let names = FLEET_EXCLUDED_DIRECTORIES.map(|name| Value::Str(name.to_owned()));
    for (key, replacement) in [
        (
            "function-variable-name",
            Value::Str(FLEET_LOCAL_NAME.to_owned()),
        ),
        ("excluded_directories", Value::Set(names.to_vec())),
    ] {
        let (_, value) = entries
            .iter_mut()
            .find(|(name, _)| *name == key)
            .unwrap_or_else(|| panic!("missing gdlint default {key}"));
        *value = replacement;
    }
    Fallback {
        name: "godot-guard's fleet policy",
        entries,
    }
}

/// gdformat's defaults, with its safety checks on: output that drops a comment is an error, not written.
fn format_defaults() -> gdformat::config::Config {
    gdformat::config::Config {
        safety_checks: true,
        ..Default::default()
    }
}

/// One of two writers onto a shared buffer.
struct Merged<'a>(&'a RefCell<Vec<u8>>);

impl Write for Merged<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A closed pipe is not a crash: the reader went away, so the command's status is 1, as gdformat's
/// binary exits, and `tools::write_stdout` drops the same error.
fn excuse_closed_pipe(result: io::Result<i32>) -> io::Result<i32> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(1),
        other => other,
    }
}

/// Run `command` on (stdout, stderr), merged into `echo` line by line when there is one. A write it
/// fails, or the terminal's final flush failing, is the error, except for a closed pipe, which
/// is status 1 without a crash message.
fn streams(
    echo: Option<Echo>,
    command: impl FnOnce(&mut dyn Write, &mut dyn Write) -> io::Result<i32>,
) -> io::Result<i32> {
    let Some(echo) = echo else {
        let (mut out, mut err) = (io::stdout().lock(), io::stderr().lock());
        let result = excuse_closed_pipe(command(&mut out, &mut err));
        return match out.flush() {
            Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(error),
            _ => result,
        };
    };
    let buffer = RefCell::new(Vec::new());
    let result = command(&mut Merged(&buffer), &mut Merged(&buffer));
    for line in tools::read_lines(&buffer.borrow()[..]) {
        echo(&line);
    }
    result
}

/// Lint selected scripts with the working project's configuration.
pub fn gdlint(
    paths: &[String],
    verbose: bool,
    scripts: &Path,
    config: &Path,
    echo: Option<Echo>,
) -> Result<i32> {
    if paths.is_empty() {
        return Ok(0);
    }
    let fallback = fleet_policy();
    streams(echo, |out, err| {
        gdlint::cli::lint_paths(
            paths,
            verbose,
            gdlint::cli::Roots { scripts, config },
            &gdscript::parse,
            &fallback,
            out,
            err,
        )
    })
    .map_err(|e| Failure::crash("writing gdlint's output", e))
}

/// `files` as gdformat arguments: a dash-leading name gets `./` so it reads as a path, not an option.
pub fn path_args(files: &[String]) -> impl Iterator<Item = String> + '_ {
    files.iter().map(|path| {
        if path.starts_with('-') {
            format!("./{path}")
        } else {
            path.clone()
        }
    })
}

/// `gdformat ARGS` in `root`; it reads no stdin when captured.
pub fn gdformat(args: &[String], root: &Path, echo: Option<Echo>) -> Result<i32> {
    let captured = echo.is_some();
    let (mut piped, mut terminal) = (io::empty(), io::stdin());
    let stdin: &mut dyn io::Read = if captured { &mut piped } else { &mut terminal };
    run_gdformat(echo, stdin, |io| {
        gdformat::cli::run_with_defaults(args, root, &format_defaults(), io)
    })
}

/// `gdformat --check` over selected scripts read below `scripts`, with the config gdformat finds from
/// `config`, the working project's root.
pub fn gdformat_check(
    paths: &[String],
    scripts: &Path,
    config: &Path,
    echo: Option<Echo>,
) -> Result<i32> {
    if paths.is_empty() {
        return Ok(0);
    }
    run_gdformat(echo, &mut io::empty(), |io| {
        let roots = gdformat::cli::Roots { scripts, config };
        gdformat::cli::check_paths(paths, roots, &format_defaults(), io)
    })
}

/// Runs one in-process gdformat entry point on `stdin` and the shared output streams.
fn run_gdformat(
    echo: Option<Echo>,
    stdin: &mut dyn io::Read,
    call: impl FnOnce(&mut gdformat::cli::Io) -> io::Result<i32>,
) -> Result<i32> {
    streams(echo, |stdout, stderr| {
        call(&mut gdformat::cli::Io {
            stdin,
            stdout,
            stderr,
        })
    })
    .map_err(|e| Failure::crash("writing gdformat's output", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_pipe_is_status_1_not_an_error() {
        let result = excuse_closed_pipe(Err(io::ErrorKind::BrokenPipe.into()));
        assert_eq!(result.unwrap(), 1);
    }

    #[test]
    fn the_fleet_policy_changes_two_defaults_and_keeps_the_rest() {
        let defaults = gdlint::config::default_entries();
        let fleet = fleet_policy().entries;
        let keys = |entries: &[(&'static str, Value)]| -> Vec<&'static str> {
            entries.iter().map(|(k, _)| *k).collect()
        };
        assert_eq!(keys(&fleet), keys(&defaults));
        let changed: Vec<&str> = fleet
            .iter()
            .zip(&defaults)
            .filter(|(f, d)| f.1 != d.1)
            .map(|(f, _)| f.0)
            .collect();
        assert_eq!(changed, ["function-variable-name", "excluded_directories"]);
        assert!(fleet_policy().config().is_ok());
    }

    #[test]
    fn the_fleet_policy_walks_past_venv_and_godot() {
        let project = tempfile::tempdir().unwrap();
        for hidden in [".venv/lib/bad.gd", ".godot/bad.gd"] {
            let path = project.path().join(hidden);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "var BadName = 1\n").unwrap();
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let args = [".".to_owned()];
        let status = gdlint::cli::run_with_fallback(
            &args,
            project.path(),
            &gdscript::parse,
            &fleet_policy(),
            &mut out,
            &mut err,
        );
        assert_eq!(status.unwrap(), 0, "{}", String::from_utf8_lossy(&err));
    }

    #[test]
    fn other_errors_and_statuses_pass_through() {
        let denied = excuse_closed_pipe(Err(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(denied.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(excuse_closed_pipe(Ok(2)).unwrap(), 2);
    }
}
