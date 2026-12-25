//! `godot-guard check` and `godot-guard baseline`.

use std::collections::HashSet;
use std::path::Path;

use crate::analyzer_config;
use crate::baseline::{self, Judge};
use crate::catalogue::Rule;
use crate::config::{BASELINE_NAME, CONFIG_NAME, Config, Level};
use crate::error::Result;
use crate::json::{self, Json};
use crate::resource_map::ResourceMap;
use crate::rules::{self, FileResult, Problem};
use crate::scripts::Scripts;
use crate::selection::{Scope, Selection, resolve};

const JSON_VERSION: i64 = 1;

pub fn measure(
    config: &Config,
    paths: &[String],
    resources: Option<ResourceMap>,
    scripts: &Scripts,
) -> Result<Vec<FileResult>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let mut resources = resources.unwrap_or_else(|| ResourceMap::new(scripts, &config.root, None));
    rules::analyze(config, paths, &mut resources, scripts)
}

fn problems_of(
    judge: &Judge,
    results: &[FileResult],
    subset: Option<&HashSet<String>>,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    for result in results {
        problems.extend(result.problems.iter().cloned());
        for item in &result.items {
            problems.extend(judge.item(item));
        }
    }
    problems.extend(judge.missing(results, subset));
    problems
}

/// A problem with its reporting level.
struct Reported {
    problem: Problem,
    level: Level,
}

/// Apply rule levels to ordinary findings.
fn at_levels(config: &Config, problems: Vec<Problem>) -> Vec<Reported> {
    problems
        .into_iter()
        .filter_map(|problem| {
            let level = config.level(problem.rule);
            (level != Level::Off).then_some(Reported { problem, level })
        })
        .collect()
}

/// What `check` asks for besides its scope: which Resource map, and which output.
#[derive(Default)]
pub struct Request {
    /// The Resource map, read from the root's scripts when None.
    pub resources: Option<ResourceMap>,
    pub as_json: bool,
}

/// Run the rules on the scope's scripts, and on project.godot for a full scope; the status (1 on any
/// error) and the report's text.
pub fn check(
    config: &Config,
    scope: &Scope,
    request: Request,
    scripts: &Scripts,
) -> Result<(i32, String)> {
    let paths = &scope.scripts;
    let subset: Option<HashSet<String>> =
        (!scope.is_full()).then(|| paths.iter().cloned().collect());
    let results = measure(config, paths, request.resources, scripts)?;
    let judge = Judge::new(config)?;
    let mut found = problems_of(&judge, &results, subset.as_ref());
    if scope.is_full() {
        found.extend(analyzer_config::problems(config)?);
    }
    let mut problems = at_levels(config, found);
    problems.extend(judge.debt().into_iter().map(|problem| Reported {
        problem,
        level: Level::Error,
    }));
    problems.sort_by(|a, b| {
        let (a, b) = (&a.problem, &b.problem);
        (&a.path, a.line, a.rule).cmp(&(&b.path, b.line, b.rule))
    });
    let text = if request.as_json {
        json::dumps(&report(config, paths, &problems)) + "\n"
    } else {
        print_text(paths, &problems)
    };
    Ok((
        i32::from(problems.iter().any(|p| p.level == Level::Error)),
        text,
    ))
}

fn print_text(paths: &[String], problems: &[Reported]) -> String {
    let mut out = String::new();
    for Reported { problem, level } in problems {
        let prefix = if *level == Level::Warn {
            "warning: "
        } else {
            ""
        };
        out += &format!(
            "{}:{}: {prefix}{} ({})\n",
            problem.path, problem.line, problem.message, problem.rule
        );
    }
    let errors = problems.iter().filter(|p| p.level == Level::Error).count();
    let warnings = problems.len() - errors;
    out += &format!(
        "godot-guard check: {}, {}, {}\n",
        plural(errors, "error"),
        plural(warnings, "warning"),
        plural(paths.len(), "file")
    );
    out
}

/// `check --json`: the effective settings, the checked files, and every problem `check` prints.
fn report(config: &Config, paths: &[String], problems: &[Reported]) -> Json {
    let text = |value: &str| Json::Str(value.to_owned());
    let limits = config
        .limits
        .entries()
        .iter()
        .map(|(name, value)| (name.to_string(), Json::Int(*value)))
        .collect();
    let levels = config
        .rules
        .iter()
        .map(|(rule, level)| (rule.to_string(), text(level.as_str())))
        .collect();
    let problem = |Reported { problem: p, level }: &Reported| {
        Json::Object(vec![
            ("path".into(), text(&p.path)),
            (
                "line".into(),
                Json::Int(i64::try_from(p.line).expect("a line fits in i64")),
            ),
            ("rule".into(), text(p.rule.name())),
            ("level".into(), text(level.as_str())),
            ("message".into(), text(&p.message)),
        ])
    };
    Json::Object(vec![
        ("version".into(), Json::Int(JSON_VERSION)),
        ("root".into(), text(&config.root.to_string_lossy())),
        ("limits".into(), Json::Object(limits)),
        ("levels".into(), Json::Object(levels)),
        (
            "files".into(),
            Json::List(paths.iter().map(|p| text(p)).collect()),
        ),
        (
            "problems".into(),
            Json::List(problems.iter().map(problem).collect()),
        ),
    ])
}

pub fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("{count} {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// What `godot-guard baseline` does: `--force` means nothing without `--init`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BaselineMode {
    /// No flags: lower or drop entries of the existing baseline, never add.
    Tighten,
    /// `--init`: record every current violation, unless a baseline exists.
    Create,
    /// `--init --force`: record every current violation over any existing baseline.
    Replace,
}

/// `godot-guard baseline`: the status and what it prints.
pub fn update_baseline(
    config: &Config,
    mode: BaselineMode,
    scripts: &Scripts,
) -> Result<(i32, String)> {
    if !config.baseline {
        let message = format!(
            "{CONFIG_NAME} sets baseline: false, so godot-guard baseline records nothing; \
             fix the items over their limits and delete {BASELINE_NAME}\n"
        );
        return Ok((1, message));
    }
    let path = config.baseline_path();
    match (mode, path.exists()) {
        (BaselineMode::Create, true) => {
            let message = format!("{BASELINE_NAME} already exists; pass --force to overwrite it\n");
            Ok((1, message))
        }
        (BaselineMode::Tighten, false) => {
            let message = format!(
                "no {BASELINE_NAME}; nothing to tighten (create one with `godot-guard baseline --init`)\n"
            );
            Ok((0, message))
        }
        (BaselineMode::Tighten, true) => tighten(config, &path, scripts),
        (BaselineMode::Create | BaselineMode::Replace, _) => record_all(config, &path, scripts),
    }
}

/// Every scanned script's measurements, refused as `check` refuses a `paths` entry that selects nothing.
fn measure_every(config: &Config, scripts: &Scripts) -> Result<Vec<FileResult>> {
    let every = resolve(config, Selection::Files(&[]))?.scripts;
    measure(config, &every, None, scripts)
}

/// Write a baseline of every current violation, and say how many of each rule.
fn record_all(config: &Config, path: &Path, scripts: &Scripts) -> Result<(i32, String)> {
    let results = measure_every(config, scripts)?;
    let data = baseline::violations(config, &results);
    baseline::write(path, &data)?;
    let counts: Vec<String> = Rule::baselined()
        .map(|rule| format!("{rule} {}", data.rule(rule).len()))
        .collect();
    Ok((0, format!("wrote {BASELINE_NAME}: {}\n", counts.join(", "))))
}

fn tighten(config: &Config, path: &Path, scripts: &Scripts) -> Result<(i32, String)> {
    let results = measure_every(config, scripts)?;
    let (data, changes) = baseline::tighten(config, &baseline::load(path)?, &results);
    let mut out: String = changes.iter().map(|change| format!("{change}\n")).collect();
    if !changes.is_empty() {
        baseline::write(path, &data)?;
    }
    out += &format!("{BASELINE_NAME}: {}\n", plural(changes.len(), "change"));
    Ok((0, out))
}
