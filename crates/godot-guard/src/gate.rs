//! `godot-guard gate`: the fast pre-commit gate and the full pre-push and CI gate.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::analyzer_config::required_warnings;
use crate::catalogue::Rule;
use crate::check::{self, Request};
use crate::config::{Config, Level, TestScript};
use crate::error::{Failure, Result};
use crate::imports;
use crate::jobs::worker_count;
use crate::schedule::{Out, Phase, Step, run_steps};
use crate::scripts::Scripts;
use crate::selection::{self, Extent, Scope, Selection};
use crate::sources::Sources;
use crate::toolkit;
use crate::tools::{self, Echo, Env, Scratch, run_godot, run_process};

pub const ANALYZER: &str = include_str!("../templates/analyze_scripts.gd");

/// The analyzer's list of scripts, written beside its script when the step runs.
fn script_list(analyzer: &Path) -> PathBuf {
    analyzer.with_file_name("scripts.json")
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
            "--scripts".into(),
            script_list(analyzer).to_string_lossy().into_owned(),
        ];
        if config.level(Rule::ANALYZER_CONFIG) == Level::Error {
            args.extend(["--at-error".into(), required_warnings(config).join(",")]);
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

/// What the steps share: the config, where the scripts are read from, and the run's script cache.
pub struct Plan<'a> {
    pub config: &'a Config,
    pub scope: &'a Scope,
    pub sources: &'a Sources<'a>,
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
    let (gate, root) = (&plan.config.gate, &plan.sources.config().root);
    let files = &plan.scope.scripts;
    let mut steps = Vec::new();
    if gate.format {
        steps.push(Step::new(
            "format",
            Phase::Prepare,
            Box::new(move |echo, _| toolkit::gdformat_check(files, root, &plan.config.root, echo)),
        ));
    }
    if gate.lint {
        steps.push(Step::new(
            "lint",
            Phase::Prepare,
            Box::new(move |echo, _| toolkit::gdlint(files, false, root, &plan.config.root, echo)),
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
        steps.push(match name.as_str() {
            "import" => import_step(plan, args),
            "analyzer" => analyzer_step(plan, args),
            _ => godot_step(plan, name, args),
        });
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

/// Godot's import, which also fails while an asset is marked as one Godot could not import, since Godot
/// prints that only once.
fn import_step<'a>(plan: &'a Plan<'a>, args: Vec<String>) -> Step<'a> {
    let step = godot_step(plan, "import".into(), args);
    let run = step.action;
    let root = &plan.config.root;
    let action = move |mut echo: Option<Echo>, env: &Env| {
        let status = run(echo.as_deref_mut().map(|echo| echo as Echo), env)?;
        if status != 0 {
            imports::forget_read_files(root)?;
        }
        let failed = imports::failed(root)?;
        let advice = |asset: &String| {
            format!(
                "{asset}: Godot could not import this file and will not try again. Fix it, then delete \
                 the valid=false line in {asset}.import\n"
            )
        };
        print(echo, &failed.iter().map(advice).collect::<String>())?;
        Ok(if status != 0 {
            status
        } else {
            i32::from(!failed.is_empty())
        })
    };
    Step::new(step.name, step.phase, Box::new(action))
}

/// The analyzer over the scripts `check` scans, listed as the step runs so that it covers the ones an
/// earlier step wrote.
fn analyzer_step<'a>(plan: &'a Plan<'a>, args: Vec<String>) -> Step<'a> {
    let step = godot_step(plan, "analyzer".into(), args);
    let run = step.action;
    let action = move |echo: Option<Echo>, env: &Env| {
        let list = script_list(plan.analyzer);
        let scripts = selection::resolve(plan.config, Selection::Files(&[]))?.scripts;
        let json =
            serde_json::to_string(&scripts).map_err(|e| Failure::crash(list.display(), e))?;
        fs::write(&list, json).map_err(|e| Failure::crash(list.display(), e))?;
        run(echo, env)
    };
    Step::new(step.name, step.phase, Box::new(action))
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
    let config = plan.sources.config();
    let request = Request {
        resources: plan.sources.resource_map(plan.scripts)?,
        as_json: false,
    };
    let (status, text) = check::check(config, plan.scope, request, plan.scripts)?;
    print(echo, &text)?;
    Ok(status)
}

/// A step's own text, to where its output goes.
fn print(echo: Option<Echo>, text: &str) -> Result<()> {
    match echo {
        Some(echo) => echo(text),
        None => tools::write_stdout(text)?,
    }
    Ok(())
}

/// The analyzer script in a temporary directory, for Godot's `--script`.
fn write_analyzer() -> Result<(Scratch, PathBuf)> {
    let temp = Scratch::new("godot-guard-")?;
    let path = temp.path().join("analyze_scripts.gd");
    fs::write(&path, ANALYZER).map_err(|e| Failure::crash(path.display(), e))?;
    Ok((temp, path))
}

fn empty_fast_gate(config: &Config, scope: &Scope) -> Result<i32> {
    if !config.baseline {
        let request = Request {
            resources: None,
            as_json: false,
        };
        let (status, text) = check::check(config, scope, request, &Scripts::new())?;
        if status != 0 {
            tools::write_stdout(&text)?;
            return Ok(status);
        }
    }
    tools::write_stdout("godot-guard gate: no GDScript files selected\n")?;
    Ok(0)
}

fn run_gate(config: &Config, scope: &Scope, depth: Depth, sources: &Sources) -> Result<i32> {
    if !scope.is_full() && scope.scripts.is_empty() && depth == Depth::Fast {
        return empty_fast_gate(sources.config(), scope);
    }
    let jobs = worker_count(config.gate.jobs)?;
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
        return run_gate(config, scope, depth, &Sources::working_tree(config));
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
    if scope.scripts.is_empty() && config.baseline {
        return run_gate(config, scope, depth, &Sources::working_tree(config));
    }
    let sources = Sources::snapshot(config, &scope.scripts)?;
    run_gate(config, scope, depth, &sources)
}
