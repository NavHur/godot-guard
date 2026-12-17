//! `linter/__main__.py`: the `gdlint` command, with the parser passed in.
//!
//! [`run`] writes what gdlint writes, to the same streams, and returns its exit status. Where the Python
//! dies with a traceback (an unreadable config, a file that is not UTF-8, an indenter error, `-d` over an
//! existing file), this prints a one-line error instead, with the same status, 1.

use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;

use gdscript::{ParseError, Tree};
use pycompat::builtins::{ReadError, path_under, read_text, repr};
use pycompat::os::strerror;
use pycompat::utils::find_gd_files_from_paths;
use pycompat::yaml::{Value, value_repr};
use rayon::prelude::*;

use crate::config::{self, CONFIG_FILE_NAME, Config, ConfigError, Fallback};
use crate::docopt::{self, Command};
use crate::parse_error;
use crate::problem::Printed;

/// A parser, `gdscript::parse` outside tests: the file's tree, or why gdtoolkit cannot parse it.
pub type Parse<'a> = dyn Fn(&str) -> Result<Tree, ParseError> + Sync + 'a;

pub const VERSION: &str = "gdlint 4.5.0";

/// The config gdlint uses when run in `cwd`: the nearest `gdlintrc` or `.gdlintrc`, else the defaults.
pub fn load_config(cwd: &Path) -> Result<Config, ConfigError> {
    load_config_logged(cwd, &Fallback::defaults(), &mut |_| {})
}

fn load_config_logged(
    cwd: &Path,
    fallback: &Fallback,
    log: &mut dyn FnMut(String),
) -> Result<Config, ConfigError> {
    let Some(path) = config::find_config_file(cwd) else {
        log_fallback(fallback, log);
        return fallback.config();
    };
    let shown = path.display().to_string();
    log(format!("Config file found: '{shown}'"));
    let text = std::fs::read_to_string(&path)
        .map_err(|e| ConfigError(format!("cannot read {shown}: {}", strerror(&e))))?;
    let entries = config::parse_entries(&text).map_err(|e| ConfigError(format!("{shown}: {e}")))?;
    log_loaded_entries(&entries, log);
    log_missing_defaults(&entries, log);
    Config::from_entries(config::string_keyed(&entries))
        .map_err(|e| ConfigError(format!("{shown}: {e}")))
}

fn log_fallback(fallback: &Fallback, log: &mut dyn FnMut(String)) {
    log(format!(
        "No 'gdlintrc' nor '.gdlintrc' found. Using {}...",
        fallback.name
    ));
    log("Loaded config:".into());
    for (key, value) in &fallback.entries {
        log(format!("({}, {})", repr(key), value_repr(value)));
    }
}

fn log_loaded_entries(entries: &[(Value, Value)], log: &mut dyn FnMut(String)) {
    log("Loaded config:".into());
    for (key, value) in entries {
        log(format!("({}, {})", value_repr(key), value_repr(value)));
    }
}

/// The defaults the config file does not set.
fn log_missing_defaults(entries: &[(Value, Value)], log: &mut dyn FnMut(String)) {
    for (key, value) in config::default_entries() {
        if entries
            .iter()
            .any(|(k, _)| *k == Value::Str(key.to_owned()))
        {
            continue;
        }
        let entry = format!("({}, {})", repr(key), value_repr(&value));
        log(format!("Adding missing entry from defaults: {entry}"));
    }
}

/// `main()`, for `argv` without the program name, run in `cwd`.
pub fn run(
    argv: &[String],
    cwd: &Path,
    parse: &Parse,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<i32> {
    run_with_fallback(argv, cwd, parse, &Fallback::defaults(), out, err)
}

/// [`run`], linting with `fallback` where no `gdlintrc` or `.gdlintrc` is found. `-d` still dumps
/// gdtoolkit's defaults.
pub fn run_with_fallback(
    argv: &[String],
    cwd: &Path,
    parse: &Parse,
    fallback: &Fallback,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<i32> {
    match docopt::parse(argv) {
        Command::Help => {
            writeln!(out, "{}", docopt::DOC)?;
            Ok(0)
        }
        Command::Version => {
            writeln!(out, "{VERSION}")?;
            Ok(0)
        }
        Command::Usage(message) => {
            writeln!(err, "{message}")?;
            Ok(1)
        }
        Command::Dump => dump_default_config(cwd, err),
        Command::Lint { paths, verbose } => lint_paths(
            &paths,
            verbose,
            Roots {
                scripts: cwd,
                config: cwd,
            },
            parse,
            fallback,
            out,
            err,
        ),
    }
}

/// Config discovery can start outside a temporary snapshot of the scripts.
pub struct Roots<'a> {
    pub scripts: &'a Path,
    pub config: &'a Path,
}

/// The lint command's work: load the config (logging it to `out` when `verbose`), lint each file, sum up.
pub fn lint_paths(
    paths: &[String],
    verbose: bool,
    roots: Roots<'_>,
    parse: &Parse,
    fallback: &Fallback,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<i32> {
    let cwd = roots.scripts;
    let config = match load_config_verbose(roots.config, fallback, verbose, out)? {
        Ok(config) => config,
        Err(error) => {
            writeln!(err, "gdlint: {error}")?;
            return Ok(1);
        }
    };
    let files = find_gd_files_from_paths(paths, &config.excluded_directories, cwd);
    // Files lint in parallel; reports are written in order, up to the file where gdlint would stop.
    // A panic is held until the files before it have reported.
    let linted: Vec<std::thread::Result<Linted>> = worker_pool().install(|| {
        files
            .par_iter()
            .map(|file_path| {
                catch_unwind(AssertUnwindSafe(|| {
                    lint_file(file_path, cwd, &config, parse)
                }))
            })
            .collect()
    });
    let mut problems_total = 0;
    for file in linted {
        let file = file.unwrap_or_else(|panic| resume_unwind(panic));
        err.write_all(file.report.as_bytes())?;
        match file.problems {
            Some(count) => problems_total += count,
            None => return Ok(1),
        }
    }
    summary(problems_total, out, err)
}

/// The main thread's stack size, which the workers match so deeply nested files lint as they did serially.
const WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;

/// A pool whose workers have the main thread's stack; failing to spawn them has no output-preserving fallback.
fn worker_pool() -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .stack_size(WORKER_STACK_BYTES)
        .build()
        .expect("spawning the lint worker threads")
}

/// The config, logging to `out` as `--verbose` does; an error is a failure to write the log.
fn load_config_verbose(
    cwd: &Path,
    fallback: &Fallback,
    verbose: bool,
    out: &mut dyn Write,
) -> io::Result<Result<Config, ConfigError>> {
    let mut log_failure = None;
    let mut log = |message: String| {
        if verbose && log_failure.is_none() {
            log_failure = writeln!(out, "INFO:root:{message}").err();
        }
    };
    let config = load_config_logged(cwd, fallback, &mut log);
    match log_failure {
        Some(failure) => Err(failure),
        None => Ok(config),
    }
}

/// The closing line, and the exit status it goes with.
fn summary(problems_total: usize, out: &mut dyn Write, err: &mut dyn Write) -> io::Result<i32> {
    if problems_total == 0 {
        writeln!(out, "Success: no problems found")?;
        return Ok(0);
    }
    let plural = if problems_total == 1 { "" } else { "s" };
    writeln!(err, "Failure: {problems_total} problem{plural} found")?;
    Ok(1)
}

fn dump_default_config(cwd: &Path, err: &mut dyn Write) -> io::Result<i32> {
    let path = cwd.join(CONFIG_FILE_NAME);
    if path.is_file() {
        writeln!(err, "AssertionError: {CONFIG_FILE_NAME} already exists")?;
        return Ok(1);
    }
    std::fs::write(&path, config::DEFAULT_CONFIG_DUMP)?;
    Ok(0)
}

/// One file's lint, before anything is written.
struct Linted {
    /// What gdlint writes to stderr for the file.
    report: String,
    /// The problems counted, or None when gdlint would stop with a traceback after the report.
    problems: Option<usize>,
}

/// `_lint_file`: what one file reports and counts.
fn lint_file(file_path: &str, cwd: &Path, config: &Config, parse: &Parse) -> Linted {
    let stop = |report: String| Linted {
        report,
        problems: None,
    };
    let count = |report: String, problems: usize| Linted {
        report,
        problems: Some(problems),
    };
    let content = match read_text(&path_under(cwd, file_path)) {
        Ok(content) => content,
        Err(ReadError::Utf8(utf8)) => {
            return stop(format!(
                "{file_path}: UnicodeDecodeError: 'utf-8' codec can't decode the file: {utf8}\n"
            ));
        }
        Err(ReadError::Io(error)) => {
            return count(
                format!("Cannot open file '{file_path}': {}\n", strerror(&error)),
                1,
            );
        }
    };
    let tree = match parse(&content) {
        Ok(tree) => tree,
        Err(error) => {
            return match parse_error::report(&error, &content) {
                Ok(report) => count(format!("{file_path}:\n\n{report}\n"), 1),
                Err(exception) => stop(format!("{file_path}: {exception}\n")),
            };
        }
    };
    let problems = crate::lint_code(&content, &tree, config);
    let report = problems
        .iter()
        .map(|problem| format!("{}\n", Printed { problem, file_path }))
        .collect();
    count(report, problems.len())
}
