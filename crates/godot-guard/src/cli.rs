//! Command line: godot-guard check | baseline | format | run | gate | init | complexity | lint.
//!
//! Help texts are 0.4.0's at 80 columns; argparse rewraps them to the terminal's width, this does not.

use std::env;
use std::ffi::OsString;

use crate::argparse::{Exit, Kind, Namespace, Nargs, Opt, Parser};
use crate::check::{self, BaselineMode, Request};
use crate::complexity;
use crate::config::{self, AUTO, Config, Jobs};
use crate::error::{Failure, Result};
use crate::gate::{self, Depth};
use crate::scaffold;
use crate::scripts::Scripts;
use crate::selection::{self, Scope, Selection};
use crate::toolkit;
use crate::tools;

pub const VERSION: &str = concat!("godot-guard ", env!("CARGO_PKG_VERSION"));

const COMPLEXITY_USAGE: &str = "usage: godot-guard complexity [-h] --json files [files ...]";

const HELP_OPTION: Opt = Opt {
    strings: &["-h", "--help"],
    dest: "help",
    kind: Kind::Help,
};

/// `--jobs`: a whole number of at least 1, or `auto`.
pub fn jobs_argument(value: &str) -> std::result::Result<String, String> {
    if value == AUTO {
        return Ok(AUTO.to_owned());
    }
    match value.parse::<usize>() {
        Ok(count) if count >= 1 && value.bytes().all(|b| b.is_ascii_digit()) => {
            Ok(count.to_string())
        }
        _ => Err(format!("must be a whole number of at least 1, or {AUTO}")),
    }
}

fn flag(string: &'static [&'static str], dest: &'static str) -> Opt {
    Opt {
        strings: string,
        dest,
        kind: Kind::Flag,
    }
}

fn command(prog: &'static str, usage: &'static str, help: &'static str) -> Parser {
    Parser {
        prog,
        usage,
        help,
        options: vec![HELP_OPTION],
        positional: None,
        commands: Vec::new(),
    }
}

pub fn build_parser() -> Parser {
    let mut check = command(
        "godot-guard check",
        "usage: godot-guard check [-h] [--json] [files ...]",
        include_str!("help/check.txt"),
    );
    check.options.push(flag(&["--json"], "json"));
    check.positional = Some(("files", Nargs::Star));
    let mut baseline = command(
        "godot-guard baseline",
        "usage: godot-guard baseline [-h] [--init] [--force]",
        include_str!("help/baseline.txt"),
    );
    baseline
        .options
        .extend([flag(&["--init"], "init"), flag(&["--force"], "force")]);
    let mut format = command(
        "godot-guard format",
        "usage: godot-guard format [-h] [files ...]",
        include_str!("help/format.txt"),
    );
    format.positional = Some(("files", Nargs::Star));
    let mut run = command(
        "godot-guard run",
        "usage: godot-guard run [-h] ...",
        include_str!("help/run.txt"),
    );
    run.positional = Some(("args", Nargs::Remainder));
    let gate_usage = "usage: godot-guard gate [-h] [--fast] [--staged] [--jobs N|auto] [files ...]";
    let mut gate = command(
        "godot-guard gate",
        gate_usage,
        include_str!("help/gate.txt"),
    );
    gate.options.extend([
        flag(&["--fast"], "fast"),
        flag(&["--staged"], "staged"),
        Opt {
            strings: &["--jobs"],
            dest: "jobs",
            kind: Kind::Value(jobs_argument),
        },
    ]);
    gate.positional = Some(("files", Nargs::Star));
    let init = command(
        "godot-guard init",
        "usage: godot-guard init [-h]",
        include_str!("help/init.txt"),
    );
    let mut complexity = command(
        "godot-guard complexity",
        COMPLEXITY_USAGE,
        include_str!("help/complexity.txt"),
    );
    complexity.options.push(flag(&["--json"], "json"));
    complexity.positional = Some(("files", Nargs::Star));
    let mut lint = command(
        "godot-guard lint",
        "usage: godot-guard lint [-h] [-v] [files ...]",
        include_str!("help/lint.txt"),
    );
    lint.options.push(flag(&["-v", "--verbose"], "verbose"));
    lint.positional = Some(("files", Nargs::Star));
    Parser {
        prog: "godot-guard",
        usage: "usage: godot-guard [-h] [--version]\n                   {check,baseline,format,run,gate,init,complexity,lint} ...",
        help: include_str!("help/godot-guard.txt"),
        options: vec![
            HELP_OPTION,
            Opt {
                strings: &["--version"],
                dest: "version",
                kind: Kind::Version,
            },
        ],
        positional: Some(("command", Nargs::Parser)),
        commands: vec![
            ("check", check),
            ("baseline", baseline),
            ("format", format),
            ("run", run),
            ("gate", gate),
            ("init", init),
            ("complexity", complexity),
            ("lint", lint),
        ],
    }
}

fn load() -> Result<Config> {
    let cwd = env::current_dir().map_err(|e| Failure::crash("the working directory", e))?;
    config::load(&cwd)
}

/// The jobs `--jobs` asks for, else the config's.
pub fn gate_jobs(config: &Config, args: &Namespace) -> Jobs {
    match args.values.get("jobs").map(String::as_str) {
        None => config.gate.jobs,
        Some(AUTO) => Jobs::Auto,
        Some(count) => Jobs::Count(count.parse().expect("jobs_argument accepted a count")),
    }
}

/// The scope `selection` resolves to, after printing its skipped arguments.
fn scope(config: &Config, selection: Selection) -> Result<Scope> {
    let scope = selection::resolve(config, selection)?;
    for skipped in &scope.skipped {
        eprintln!("godot-guard: {skipped}");
    }
    Ok(scope)
}

fn format_files(config: &Config, files: &[String]) -> Result<i32> {
    let paths = scope(config, Selection::Files(files))?.scripts;
    if paths.is_empty() {
        println!("godot-guard format: no GDScript files selected");
        return Ok(0);
    }
    toolkit::gdformat(&paths, &config.root, None)
}

/// gdlint over the selected scripts, as the gate's lint step runs it; `-v` logs the config it uses.
fn lint_files(config: &Config, files: &[String], verbose: bool) -> Result<i32> {
    let paths = scope(config, Selection::Files(files))?.scripts;
    if paths.is_empty() {
        println!("godot-guard lint: no GDScript files selected");
        return Ok(0);
    }
    let verbose = verbose.then(|| "-v".to_owned());
    let args: Vec<String> = verbose.into_iter().chain(paths).collect();
    toolkit::gdlint(&args, &config.root, None)
}

fn run_gate(args: &Namespace) -> Result<i32> {
    let mut config = load()?;
    if args.flag("staged") && !args.positionals.is_empty() {
        eprintln!("godot-guard gate: pass --staged or files, not both");
        return Ok(1);
    }
    config.gate.jobs = gate_jobs(&config, args);
    let depth = if args.flag("fast") {
        Depth::Fast
    } else {
        Depth::Full
    };
    let selection = if args.flag("staged") {
        Selection::Staged
    } else {
        Selection::Files(&args.positionals)
    };
    gate::gate(&config, depth, &scope(&config, selection)?)
}

/// `complexity`'s report, or argparse's error for a missing `--json` or no files.
fn complexity_report(args: &Namespace) -> (i32, String) {
    let missing: Vec<&str> = [
        (!args.flag("json")).then_some("--json"),
        args.positionals.is_empty().then_some("files"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if missing.is_empty() {
        return (0, complexity::report(&args.positionals));
    }
    eprintln!(
        "{COMPLEXITY_USAGE}\ngodot-guard complexity: error: the following arguments are required: {}",
        missing.join(", ")
    );
    (2, String::new())
}

/// `baseline`'s flags as a mode; `--force` without `--init` changes nothing.
fn baseline_mode(args: &Namespace) -> BaselineMode {
    match (args.flag("init"), args.flag("force")) {
        (false, _) => BaselineMode::Tighten,
        (true, false) => BaselineMode::Create,
        (true, true) => BaselineMode::Replace,
    }
}

fn run_command(args: &Namespace) -> Result<i32> {
    let scripts = Scripts::new();
    let (status, text) = match args
        .command
        .as_deref()
        .expect("argparse requires a command")
    {
        "check" => {
            let config = load()?;
            let scope = scope(&config, Selection::Files(&args.positionals))?;
            let request = Request {
                surfaces: None,
                as_json: args.flag("json"),
            };
            check::check(&config, &scope, request, &scripts)?
        }
        "baseline" => check::update_baseline(&load()?, baseline_mode(args), &scripts)?,
        "init" => {
            let cwd = env::current_dir().map_err(|e| Failure::crash("the working directory", e))?;
            let (root, _) = config::find_root(&cwd)?;
            (scaffold::init(&root)?, String::new())
        }
        "format" => (format_files(&load()?, &args.positionals)?, String::new()),
        "lint" => {
            let status = lint_files(&load()?, &args.positionals, args.flag("verbose"))?;
            (status, String::new())
        }
        "run" => {
            let godot_args = match args.positionals.split_first() {
                Some((first, rest)) if first == "--" => rest,
                _ => &args.positionals[..],
            };
            let godot_args: Vec<OsString> = godot_args.iter().map(OsString::from).collect();
            (
                tools::run_godot(&godot_args, None, &None, None)?,
                String::new(),
            )
        }
        "gate" => (run_gate(args)?, String::new()),
        "complexity" => complexity_report(args),
        other => unreachable!("argparse accepted the command {other}"),
    };
    tools::write_stdout(&text)?;
    Ok(status)
}

/// Print what argparse asked to, and the status it asked to exit with.
fn finish_parse(exit: Exit) -> i32 {
    if let Err(error) = tools::write_stdout(&exit.stdout) {
        return report(&error);
    }
    eprint!("{}", exit.stderr);
    exit.status
}

/// Print the failure and the exit status 0.4.0's `main` gives it.
fn report(error: &Failure) -> i32 {
    eprintln!("godot-guard: {error}");
    match error {
        Failure::Config(_) | Failure::Tool(_) => 2,
        Failure::Crash(_) => 1,
    }
}

/// Run the command line; the process's exit status before masking to a byte.
pub fn main(argv: &[String]) -> i32 {
    let args = match build_parser().parse(argv, VERSION) {
        Ok(args) => args,
        Err(exit) => return finish_parse(exit),
    };
    run_command(&args).unwrap_or_else(|error| report(&error))
}
