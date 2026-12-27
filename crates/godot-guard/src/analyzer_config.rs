//! `analyzer-config`: project.godot must set the analyzer warnings in `godot_warnings::REQUIRED` to error.
//!
//! The analyzer step fails only on warnings at error: Godot prints nothing for a lower level when it
//! loads a script headless, so a warning left at warn is never checked.
//!
//! This reads the file's text. The analyzer step asks Godot for the effective values, which feature tags,
//! `override.cfg`, and Godot's own directory rules can lower.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::catalogue::Rule;
use crate::config::{Config, Level, matches_all_below};
use crate::error::{Failure, Result};
use crate::godot_warnings::{ERROR, REQUIRED};
use crate::rules::Problem;
use crate::selection;
use pycompat::builtins;

pub const PROJECT: &str = "project.godot";

fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid built-in pattern")
}

static SECTION: LazyLock<Regex> = LazyLock::new(|| compile(r"^\[([^\]]+)\]\s*$"));
static WARNING: LazyLock<Regex> =
    LazyLock::new(|| compile(r"^gdscript/warnings/(\w+)\s*=\s*(.*?)\s*$"));
static DIRECTORY_RULES: LazyLock<Regex> =
    LazyLock::new(|| compile(r"gdscript/warnings/directory_rules\s*=\s*\{([^}]*)\}"));
static DIRECTORY_ENTRY: LazyLock<Regex> =
    LazyLock::new(|| compile(r#""res://([^"]*)"\s*:\s*(\d+)"#));
// Strings first, so a `;` inside one does not start a comment.
static STRING_OR_COMMENT: LazyLock<Regex> =
    LazyLock::new(|| compile(r#"(?s)("(?:\\.|[^"\\])*")|;[^\n]*"#));

struct Setting {
    line: usize,
    value: String,
}

type Finding = (usize, String);

/// The `[debug]` section's numbered lines, its header first.
fn debug_lines(text: &str) -> Vec<(usize, &str)> {
    let mut inside = false;
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if let Some(header) = SECTION.captures(line) {
            inside = &header[1] == "debug";
        }
        if inside {
            found.push((index + 1, line));
        }
    }
    found
}

/// `gdscript/warnings/*` settings by name; a repeated name keeps its last value.
fn read_settings(lines: &[(usize, &str)]) -> HashMap<String, Setting> {
    lines
        .iter()
        .filter_map(|(number, line)| {
            let found = WARNING.captures(line)?;
            Some((
                found[1].to_owned(),
                Setting {
                    line: *number,
                    value: found[2].to_owned(),
                },
            ))
        })
        .collect()
}

fn lowered(name: &str, setting: &Setting) -> Finding {
    let message = format!(
        "gdscript/warnings/{name} is {}; set it to {ERROR}: the analyzer step ignores lower levels",
        setting.value
    );
    (setting.line, message)
}

fn absent(names: &[&str], line: usize) -> Finding {
    let message = format!(
        "{} analyzer warnings default below error: add gdscript/warnings/NAME={ERROR} under [debug] for {}",
        names.len(),
        names.join(", ")
    );
    (line, message)
}

fn disabled(settings: &HashMap<String, Setting>) -> Vec<Finding> {
    match settings.get("enable") {
        Some(enable) if enable.value != "true" => {
            vec![(
                enable.line,
                "gdscript/warnings/enable turns every analyzer warning off; remove the setting"
                    .into(),
            )]
        }
        _ => Vec::new(),
    }
}

/// (line, message) for each `directory_rules` entry that turns warnings off under a path the scan covers.
fn directory_rules_off(lines: &[(usize, &str)], config: &Config) -> Vec<Finding> {
    let body = lines
        .iter()
        .map(|(_, line)| *line)
        .collect::<Vec<_>>()
        .join("\n");
    let mut found = Vec::new();
    for setting in DIRECTORY_RULES.captures_iter(&body) {
        let start = setting.get(0).expect("the whole match").start();
        let line = lines[body[..start].matches('\n').count()].0;
        found.extend(entries_off(&setting[1], line, config));
    }
    found
}

/// A finding on `line` for each entry of one `directory_rules` setting that sets warnings off (`0`) under
/// a scanned path.
fn entries_off(entries: &str, line: usize, config: &Config) -> Vec<Finding> {
    let off_under_scan = |entry: &regex::Captures| {
        let directory = match entry[1].trim_end_matches('/') {
            "" => ".",
            directory => directory,
        };
        &entry[2] == "0"
            && selection::overlaps_paths(config, directory)
            && !matches_all_below(directory, &config.exclude)
    };
    DIRECTORY_ENTRY
        .captures_iter(entries)
        .filter(off_under_scan)
        .map(|entry| {
            let path = &entry[1];
            let message = format!(
                "gdscript/warnings/directory_rules turns analyzer warnings off under res://{path}; remove that entry"
            );
            (line, message)
        })
        .collect()
}

/// The names of the warnings the project must keep at error.
pub fn required_warnings(config: &Config) -> Vec<&'static str> {
    checked(&config.relaxed_warnings)
        .map(|(name, _)| name)
        .collect()
}

/// `REQUIRED` without the `relaxed` ones.
fn checked(relaxed: &[String]) -> impl Iterator<Item = (&'static str, u8)> {
    REQUIRED
        .iter()
        .copied()
        .filter(|(name, _)| !relaxed.iter().any(|r| r == name))
}

/// (line, message) for warnings off, each required one set below error, and those left at a lower default.
fn findings(
    settings: &HashMap<String, Setting>,
    relaxed: &[String],
    header: usize,
) -> Vec<Finding> {
    let mut found = disabled(settings);
    let checked: Vec<(&str, u8)> = checked(relaxed).collect();
    let error = ERROR.to_string();
    found.extend(checked.iter().filter_map(|(name, _)| {
        let setting = settings.get(*name)?;
        (setting.value != error).then(|| lowered(name, setting))
    }));
    let missing: Vec<&str> = checked
        .iter()
        .filter(|(name, default)| !settings.contains_key(*name) && *default != ERROR)
        .map(|(name, _)| *name)
        .collect();
    if !missing.is_empty() {
        found.push(absent(&missing, header));
    }
    found
}

/// The project's analyzer settings; none without a project.godot or with the rule off.
pub fn problems(config: &Config) -> Result<Vec<Problem>> {
    let path = config.root.join(PROJECT);
    if config.level(Rule::ANALYZER_CONFIG) == Level::Off || !path.is_file() {
        return Ok(Vec::new());
    }
    let text = builtins::read_text_replace(&path).map_err(|e| Failure::crash(path.display(), e))?;
    let text = STRING_OR_COMMENT.replace_all(&text, "$1");
    let lines = debug_lines(&text);
    let header = lines.first().map_or(1, |(number, _)| *number);
    let mut found = findings(&read_settings(&lines), &config.relaxed_warnings, header);
    found.extend(directory_rules_off(&lines, config));
    Ok(found
        .into_iter()
        .map(|(line, message)| Problem::new(PROJECT, line, message, Rule::ANALYZER_CONFIG))
        .collect())
}
