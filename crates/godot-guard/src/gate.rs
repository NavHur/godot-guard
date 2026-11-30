//! `godot-guard gate`: the fast pre-commit gate and the full pre-push and CI gate.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::check::{self, Request};
use crate::config::{Config, TestScript};
use crate::error::{Failure, Result};
use crate::jobs::worker_count;
use crate::rules::Surfaces;
use crate::schedule::{Out, Phase, Step, run_steps};
use crate::scripts::Scripts;
use crate::selection::{Extent, Scope};
use crate::snapshot::{indexed, snapshot};
use crate::toolkit;
use crate::tools::{self, Echo, Env, Scratch, run_godot, run_process};

pub const ANALYZER: &str = include_str!("../../../src/godot_guard/data/analyze_scripts.gd");

/// `gdformat --check` or `gdlint` over `files`, run as 0.4.0 runs the commands, in the sources' root.
fn gdtool(
    tool: Tool,
    args: &[&str],
    files: &[String],
    root: &Path,
    echo: Option<Echo>,
) -> Result<i32> {
    if files.is_empty() {
        return Ok(0);
    }
    let argv: Vec<String> = args
        .iter()
        .map(|arg| arg.to_string())
        .chain(files.iter().cloned())
        .collect();
    tool(&argv, root, echo)
}

type Tool = fn(&[String], &Path, Option<Echo>) -> Result<i32>;

pub fn res_path(path: &str) -> String {
    if path == "." {
        "res://".into()
    } else {
        format!("res://{path}")
    }
}

/// Godot steps in order up to the tests, as (name, args after --headless --path ROOT); smoke follows the
/// test commands.
pub fn godot_steps(config: &Config, analyzer: &Path) -> Vec<(String, Vec<String>)> {
    let gate = &config.gate;
    let mut steps = Vec::new();
    if gate.import {
        steps.push(("import".into(), vec!["--editor".into(), "--quit".into()]));
    }
    if gate.analyzer {
        let mut args = vec![
            "--script".into(),
            analyzer.to_string_lossy().into_owned(),
            "--".into(),
        ];
        for path in &config.paths {
            args.extend(["--root".into(), res_path(path)]);
        }
        for pattern in &config.exclude {
            args.extend(["--exclude".into(), pattern.text.clone()]);
        }
        steps.push(("analyzer".into(), args));
    }
    steps.extend(gate.tests.iter().flat_map(script_steps));
    steps
}

/// One step for a plain script; a script with `shards`, even 1, gets one per shard, each passed `-- --shard=I/N`.
pub fn script_steps(test: &TestScript) -> Vec<(String, Vec<String>)> {
    let script = &test.script;
    let Some(shards) = test.shards else {
        return vec![(
            format!("tests {script}"),
            vec!["--script".into(), script.clone()],
        )];
    };
    (1..=shards)
        .map(|shard| {
            let args = vec![
                "--script".into(),
                script.clone(),
                "--".into(),
                format!("--shard={shard}/{shards}"),
            ];
            (format!("tests {script} [{shard}/{shards}]"), args)
        })
        .collect()
}

/// What the steps share: the config, the copy the scripts are read from, and the run's script cache.
pub struct Plan<'a> {
    pub config: &'a Config,
    pub scope: &'a Scope,
    /// The snapshot's config, or `config` itself.
    pub sources: &'a Config,
    pub scripts: &'a Scripts,
    /// The analyzer script, written out for Godot.
    pub analyzer: &'a Path,
}

/// How much of the gate runs: `--fast` stops after format, lint, and check.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Fast,
    Full,
}

pub fn steps_for<'a>(plan: &'a Plan<'a>, depth: Depth) -> Vec<Step<'a>> {
    let mut steps = fast_steps(plan);
    if depth == Depth::Full {
        steps.extend(full_steps(plan));
    }
    steps
}

/// The steps of the fast gate: format, lint, and check.
fn fast_steps<'a>(plan: &'a Plan<'a>) -> Vec<Step<'a>> {
    let (gate, root) = (&plan.config.gate, &plan.sources.root);
    let files = &plan.scope.scripts;
    let mut steps = Vec::new();
    if gate.format {
        steps.push(Step::new(
            "format",
            Phase::Prepare,
            Box::new(move |echo, _| gdtool(toolkit::gdformat, &["--check"], files, root, echo)),
        ));
    }
    if gate.lint {
        steps.push(Step::new(
            "lint",
            Phase::Prepare,
            Box::new(move |echo, _| gdtool(toolkit::gdlint, &[], files, root, echo)),
        ));
    }
    steps.push(Step::new(
        "check",
        Phase::Prepare,
        Box::new(move |echo, _| check_step(plan, echo)),
    ));
    steps
}

/// What the full gate adds after the fast gate's steps: the configured commands, Godot's steps, the
/// test commands, and smoke.
fn full_steps<'a>(plan: &'a Plan<'a>) -> Vec<Step<'a>> {
    let gate = &plan.config.gate;
    let mut steps = Vec::new();
    for command in &gate.steps {
        steps.push(shell_step(plan, command, Phase::Prepare));
    }
    for (name, args) in godot_steps(plan.config, plan.analyzer) {
        steps.push(godot_step(plan, name, args));
    }
    for command in &gate.test_commands {
        steps.push(shell_step(plan, command, Phase::Test));
    }
    if !gate.smoke.is_empty() {
        steps.push(godot_step(plan, "smoke".into(), gate.smoke.clone()));
    }
    steps
}

/// `/bin/sh -c COMMAND` from the repository root, named by the command.
fn shell_step<'a>(plan: &'a Plan<'a>, command: &'a str, phase: Phase) -> Step<'a> {
    let shell = move |echo: Option<Echo>, env: &Env| {
        let argv = ["/bin/sh".into(), "-c".into(), OsString::from(command)];
        run_process(&argv, Some(&plan.config.root), env, echo)
    };
    Step::new(command, phase, Box::new(shell))
}

/// Godot with `--headless --path ROOT` and `args`; the import alone is its own phase.
fn godot_step<'a>(plan: &'a Plan<'a>, name: String, args: Vec<String>) -> Step<'a> {
    let phase = if name == "import" {
        Phase::Import
    } else {
        Phase::Test
    };
    let mut argv: Vec<OsString> = vec![
        "--headless".into(),
        "--path".into(),
        plan.config.root.clone().into(),
    ];
    argv.extend(args.into_iter().map(OsString::from));
    Step::new(
        name,
        phase,
        Box::new(move |echo, env| run_godot(&argv, None, env, echo)),
    )
}

fn check_step(plan: &Plan, echo: Option<Echo>) -> Result<i32> {
    let scope = plan.scope.existing_in(&plan.sources.root);
    let request = Request {
        surfaces: resource_map(plan)?,
        as_json: false,
    };
    let (status, text) = check::check(plan.sources, &scope, request, plan.scripts)?;
    match echo {
        Some(echo) => echo(&text),
        None => tools::write_stdout(&text)?,
    }
    Ok(status)
}

/// For a snapshot: the index's other scripts as in the working tree, overlaid with the snapshot's.
fn resource_map(plan: &Plan) -> Result<Option<Surfaces>> {
    if std::ptr::eq(plan.sources, plan.config) {
        return Ok(None);
    }
    let chosen = &plan.scope.scripts;
    let mut surfaces = Surfaces::new(
        plan.scripts,
        &plan.config.root,
        Some(indexed(plan.config, chosen)?),
    );
    surfaces.overlay(plan.scripts, &plan.sources.root, chosen.to_vec());
    Ok(Some(surfaces))
}

/// The analyzer script in a temporary directory, for Godot's `--script`.
fn write_analyzer() -> Result<(Scratch, PathBuf)> {
    let temp = Scratch::new("godot-guard-")?;
    let path = temp.path().join("analyze_scripts.gd");
    fs::write(&path, ANALYZER).map_err(|e| Failure::crash(path.display(), e))?;
    Ok((temp, path))
}

fn run_gate(config: &Config, scope: &Scope, depth: Depth, sources: Option<&Config>) -> Result<i32> {
    if !scope.is_full() && scope.scripts.is_empty() && depth == Depth::Fast {
        tools::write_stdout("godot-guard gate: no GDScript files selected\n")?;
        return Ok(0);
    }
    let jobs = worker_count(config.gate.jobs)?;
    let sources = sources.unwrap_or(config);
    let written = (depth == Depth::Full && config.gate.analyzer)
        .then(write_analyzer)
        .transpose()?;
    let analyzer = written
        .as_ref()
        .map(|(_, path)| path.as_path())
        .unwrap_or(Path::new(""));
    let scripts = Scripts::new();
    let plan = Plan {
        config,
        scope,
        sources,
        scripts: &scripts,
        analyzer,
    };
    let out: &Out = &tools::write_stdout;
    run_steps(&steps_for(&plan, depth), jobs, out)
}

/// A staged scope checks the index's content of its scripts, not the working tree's.
pub fn gate(config: &Config, depth: Depth, scope: &Scope) -> Result<i32> {
    if scope.extent != Extent::Staged {
        return run_gate(config, scope, depth, None);
    }
    gate_staged(config, depth, scope)
}

fn gate_staged(config: &Config, depth: Depth, scope: &Scope) -> Result<i32> {
    let links = &scope.links;
    for link in links {
        tools::write_stdout(&format!(
            "{link}: symlinked scripts are not supported; commit the real file\n"
        ))?;
    }
    if !links.is_empty() {
        return Ok(1);
    }
    if scope.scripts.is_empty() {
        return run_gate(config, scope, depth, None);
    }
    let (_copy, sources) = snapshot(config, &scope.scripts)?;
    run_gate(config, scope, depth, Some(&sources))
}
