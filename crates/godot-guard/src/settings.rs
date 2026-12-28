//! Validate a loaded `.godot-guard.yml` against the defaults, in 0.4.0's order and with its messages,
//! and apply it to a `Config`.

use crate::catalogue::Rule;
use crate::config::{AUTO, Boundary, CONFIG_NAME, Config, Jobs, Level, Limit, TestScript};
use crate::error::{Failure, Result};
use crate::fnmatch::Pattern;
use crate::godot_warnings;
use crate::yaml::Value;
use pycompat::{builtins, re, string};

pub const DEFAULT_EXCLUDE: [&str; 2] = ["addons/**", ".godot/**"];
const TOP_KEYS: [&str; 8] = [
    "paths",
    "exclude",
    "limits",
    "rules",
    "relaxed-warnings",
    "boundaries",
    "gate",
    "baseline",
];
const GATE_KEYS: [&str; 9] = [
    "format",
    "lint",
    "steps",
    "import",
    "analyzer",
    "tests",
    "test-commands",
    "smoke",
    "jobs",
];
const BOUNDARY_KEYS: [&str; 4] = ["name", "paths", "forbid", "message"];
const TEST_KEYS: [&str; 2] = ["script", "shards"];
const LEVELS: [Level; 3] = [Level::Error, Level::Warn, Level::Off];

fn fail(message: impl Into<String>) -> Failure {
    Failure::Config(format!("{CONFIG_NAME}: {}", message.into()))
}

fn expect(condition: bool, message: impl FnOnce() -> String) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(fail(message()))
    }
}

type Mapping = [(Value, Value)];

/// `data.get(key)`, where None is also an explicit null: the caller takes the default.
fn given<'a>(data: &'a Mapping, key: &str) -> Option<&'a Value> {
    data.iter()
        .find(|(k, _)| matches!(k, Value::Str(s) if s == key))
        .map(|(_, v)| v)
        .filter(|v| **v != Value::Null)
}

fn unknown(values: &Mapping, known: &[&str], prefix: &str) -> Result<()> {
    for (key, _) in values {
        let is_known = matches!(key, Value::Str(s) if known.contains(&s.as_str()));
        expect(is_known, || {
            format!("unknown key '{prefix}{}'", key.py_str())
        })?;
    }
    Ok(())
}

fn string_list(value: &Value, name: &str) -> Result<Vec<String>> {
    let strings = match value {
        Value::Seq(items) => items
            .iter()
            .map(|v| {
                if let Value::Str(s) = v {
                    Some(s.clone())
                } else {
                    None
                }
            })
            .collect(),
        _ => None,
    };
    strings.ok_or_else(|| fail(format!("{name} must be a list of strings")))
}

fn section<'a>(data: &'a Mapping, name: &str, known: &[&str]) -> Result<Vec<(&'a str, &'a Value)>> {
    let values = match given(data, name) {
        None => return Ok(Vec::new()),
        Some(Value::Map(values)) => values,
        Some(_) => return Err(fail(format!("{name} must be a mapping"))),
    };
    unknown(values, known, &format!("{name}."))?;
    Ok(values
        .iter()
        .filter(|(_, v)| *v != Value::Null)
        .map(|(k, v)| {
            (
                if let Value::Str(s) = k {
                    s.as_str()
                } else {
                    unreachable!("checked by unknown")
                },
                v,
            )
        })
        .collect())
}

/// A whole number of at least 1; a bool is not a number here.
fn whole_count(value: &Value) -> Option<usize> {
    match value {
        Value::Int(number) if *number >= 1 => usize::try_from(*number).ok(),
        _ => None,
    }
}

/// `path` without empty and `.` components, `.` for the root itself.
fn normalize(path: &str) -> String {
    let path = string::strip(path);
    let parts: Vec<&str> = path
        .split('/')
        .filter(|part| !matches!(*part, "" | "."))
        .collect();
    match (path.starts_with('/'), parts.is_empty()) {
        (true, _) => format!("/{}", parts.join("/")),
        (false, true) => ".".into(),
        (false, false) => parts.join("/"),
    }
}

/// No scanned path is absolute or holds `..`, so such an entry of `setting` would match nothing.
fn require_below_root(path: &str, setting: &str) -> Result<()> {
    let below = !path.starts_with('/') && !path.split('/').any(|part| part == "..");
    expect(below, || {
        format!(
            "{setting}: {} must be written as a path below the project root, without '..'",
            builtins::repr(path)
        )
    })
}

/// An entry of `paths`.
fn scanned_path(path: &str) -> Result<String> {
    let path = normalize(path);
    require_below_root(&path, "paths")?;
    Ok(path)
}

/// A boundary's path pattern; the root stands for every script.
fn boundary_path(path: &str, setting: &str) -> Result<Pattern> {
    let path = normalize(path);
    require_below_root(&path, setting)?;
    match path.as_str() {
        "." => glob("**", setting),
        path => glob(path, setting),
    }
}

fn baseline_setting(setting: &Value) -> Result<bool> {
    match setting {
        Value::Bool(setting) => Ok(*setting),
        _ => Err(fail("baseline must be true or false")),
    }
}

pub fn apply(config: &mut Config, data: Option<Value>) -> Result<()> {
    let data = match data {
        None => Vec::new(),
        Some(Value::Map(entries)) => entries,
        Some(_) => return Err(fail("the file must be a mapping")),
    };
    unknown(&data, &TOP_KEYS, "")?;
    if let Some(paths) = given(&data, "paths") {
        config.paths = string_list(paths, "paths")?
            .iter()
            .map(|p| scanned_path(p))
            .collect::<Result<_>>()?;
        expect(!config.paths.is_empty(), || {
            "paths must name at least one directory or script; omit it to scan the whole project"
                .into()
        })?;
    }
    let exclude = match given(&data, "exclude") {
        Some(exclude) => Some(
            string_list(exclude, "exclude")?
                .iter()
                .map(|p| normalize(p))
                .collect::<Vec<_>>(),
        ),
        None => None,
    };
    let limits = section(&data, "limits", &Limit::names())?;
    let rule_names: Vec<&str> = Rule::defaults().map(|(rule, _)| rule.name()).collect();
    let rules = section(&data, "rules", &rule_names)?;
    let gate = section(&data, "gate", &GATE_KEYS)?;
    let boundaries = match given(&data, "boundaries") {
        None => Vec::new(),
        Some(Value::Seq(entries)) => entries.iter().map(boundary).collect::<Result<Vec<_>>>()?,
        Some(_) => return Err(fail("boundaries must be a list")),
    };
    config.relaxed_warnings = match given(&data, "relaxed-warnings") {
        Some(value) => relaxed(value)?,
        None => Vec::new(),
    };
    set_given(
        &mut config.baseline,
        given(&data, "baseline"),
        baseline_setting,
    )?;
    validate_limits(config, &limits)?;
    validate_rules(config, &rules)?;
    validate_gate(config, &gate)?;
    if let Some(exclude) = exclude {
        config.exclude = exclude
            .iter()
            .map(|p| glob(p, "exclude"))
            .collect::<Result<_>>()?;
    }
    config.boundaries = boundaries;
    Ok(())
}

/// A compiled glob. 0.4.0 compiles globs as it matches and crashes on a bad one; this reports it here.
fn glob(text: &str, setting: &str) -> Result<Pattern> {
    Pattern::new(text).map_err(|error| {
        fail(format!(
            "{setting}: bad pattern {}: {error}",
            builtins::repr(text)
        ))
    })
}

fn forbidden_pattern(boundary: &str, pattern: &str) -> Result<fancy_regex::Regex> {
    let bad = |error: String| {
        Failure::Config(format!(
            "{CONFIG_NAME}: boundary {boundary}: bad pattern {}: {error}",
            builtins::repr(pattern)
        ))
    };
    let rust = re::to_rust(pattern).map_err(|error| bad(error.into()))?;
    fancy_regex::Regex::new(&rust).map_err(|error| bad(error.to_string()))
}

fn boundary(entry: &Value) -> Result<Boundary> {
    let Value::Map(entry) = entry else {
        return Err(fail("each boundary must be a mapping"));
    };
    for (key, _) in entry {
        let is_known = matches!(key, Value::Str(s) if BOUNDARY_KEYS.contains(&s.as_str()));
        expect(is_known, || {
            format!("unknown key 'boundaries.{}'", key.py_str())
        })?;
    }
    let name = given(entry, "name").map_or_else(|| "boundary".into(), Value::py_str);
    let empty = Value::Seq(Vec::new());
    let forbid_list = given(entry, "forbid").unwrap_or(&empty);
    let mut forbid = Vec::new();
    for pattern in string_list(forbid_list, &format!("boundary {name} forbid"))? {
        forbid.push(forbidden_pattern(&name, &pattern)?);
    }
    let paths = string_list(
        given(entry, "paths").unwrap_or(&empty),
        &format!("boundary {name} paths"),
    )?;
    let paths = paths
        .iter()
        .map(|p| boundary_path(p, &format!("boundary {name} paths")))
        .collect::<Result<_>>()?;
    let message = given(entry, "message").map_or_else(String::new, Value::py_str);
    Ok(Boundary {
        name,
        paths,
        forbid,
        message,
    })
}

/// `relaxed-warnings`: names from godot_warnings::REQUIRED that project.godot may keep below error.
fn relaxed(value: &Value) -> Result<Vec<String>> {
    let names = string_list(value, "relaxed-warnings")?;
    for name in &names {
        let message = || {
            format!(
                "relaxed-warnings: {} is not a warning analyzer-config requires",
                builtins::repr(name)
            )
        };
        expect(godot_warnings::is_required(name), message)?;
    }
    Ok(names)
}

fn validate_limits(config: &mut Config, given: &[(&str, &Value)]) -> Result<()> {
    for limit in Limit::ALL {
        let name = limit.name();
        let Some((_, value)) = given.iter().find(|(key, _)| *key == name) else {
            continue;
        };
        let Value::Int(number) = value else {
            return Err(fail(format!("limits.{name} must be a whole number")));
        };
        expect(*number >= 0, || {
            format!("limits.{name} must be a whole number")
        })?;
        config.limits.set(limit, *number);
    }
    Ok(())
}

fn validate_rules(config: &mut Config, given: &[(&str, &Value)]) -> Result<()> {
    for (rule, level) in config.rules.iter_mut() {
        let Some((_, value)) = given.iter().find(|(key, _)| *key == rule.name()) else {
            continue;
        };
        // YAML 1.1 reads a bare `off` as false.
        let parsed = match value {
            Value::Bool(false) => Some(Level::Off),
            Value::Str(text) => LEVELS.into_iter().find(|level| level.as_str() == text),
            _ => None,
        };
        *level =
            parsed.ok_or_else(|| fail(format!("rules.{rule} must be one of error, warn, off")))?;
    }
    let advisory = config.rules.iter().filter(|(rule, _)| rule.is_advisory());
    for (rule, level) in advisory {
        expect(*level != Level::Error, || {
            format!("rules.{rule} is advisory: use warn or off")
        })?;
    }
    Ok(())
}

fn validate_gate(config: &mut Config, given: &[(&str, &Value)]) -> Result<()> {
    let value = |key: &str| given.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    let gate = &mut config.gate;
    for (key, flag) in [
        ("format", &mut gate.format),
        ("lint", &mut gate.lint),
        ("import", &mut gate.import),
        ("analyzer", &mut gate.analyzer),
    ] {
        set_given(flag, value(key), |setting| gate_flag(setting, key))?;
    }
    set_given(&mut gate.jobs, value("jobs"), gate_jobs)?;
    set_given(&mut gate.steps, value("steps"), |steps| {
        string_list(steps, "gate.steps")
    })?;
    set_given(&mut gate.tests, value("tests"), gate_tests)?;
    set_given(
        &mut gate.test_commands,
        value("test-commands"),
        |commands| string_list(commands, "gate.test-commands"),
    )?;
    set_given(&mut gate.smoke, value("smoke"), gate_smoke)
}

/// Replace `slot` with the parsed `setting` when the config gives one.
fn set_given<T>(
    slot: &mut T,
    setting: Option<&Value>,
    parse: impl FnOnce(&Value) -> Result<T>,
) -> Result<()> {
    if let Some(setting) = setting {
        *slot = parse(setting)?;
    }
    Ok(())
}

fn gate_flag(value: &Value, key: &str) -> Result<bool> {
    match value {
        Value::Bool(setting) => Ok(*setting),
        _ => Err(fail(format!("gate.{key} must be true or false"))),
    }
}

fn gate_jobs(value: &Value) -> Result<Jobs> {
    if matches!(value, Value::Str(text) if text == AUTO) {
        return Ok(Jobs::Auto);
    }
    let count = whole_count(value).ok_or_else(|| {
        fail(format!(
            "gate.jobs must be a whole number of at least 1, or {AUTO}"
        ))
    })?;
    Ok(Jobs::Count(count))
}

fn gate_tests(value: &Value) -> Result<Vec<TestScript>> {
    let Value::Seq(entries) = value else {
        return Err(fail("gate.tests must be a list"));
    };
    entries.iter().map(script_entry).collect()
}

fn gate_smoke(value: &Value) -> Result<Vec<String>> {
    match value {
        Value::Bool(false) => Ok(Vec::new()),
        Value::Seq(arguments) => Ok(arguments.iter().map(Value::py_str).collect()),
        _ => Err(fail("gate.smoke must be a list of arguments or false")),
    }
}

/// A `gate.tests` entry: a script path, or a mapping with `script` and an optional `shards` count.
fn script_entry(entry: &Value) -> Result<TestScript> {
    let entry = match entry {
        Value::Str(script) => {
            return Ok(TestScript {
                script: script.clone(),
                shards: None,
            });
        }
        Value::Map(entry) => entry,
        _ => return Err(fail("each gate.tests entry must be a string or a mapping")),
    };
    unknown(entry, &TEST_KEYS, "gate.tests.")?;
    let Some(Value::Str(script)) = given(entry, "script") else {
        return Err(fail("gate.tests script must be a string"));
    };
    let shards = match given(entry, "shards") {
        None => None,
        Some(count) => Some(
            whole_count(count)
                .ok_or_else(|| fail("gate.tests shards must be a whole number of at least 1"))?,
        ),
    };
    Ok(TestScript {
        script: script.clone(),
        shards,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_dot_slashes_and_trailing_slashes() {
        assert_eq!(normalize(" ./scripts/ "), "scripts");
        assert_eq!(normalize("././a"), "a");
        assert_eq!(normalize("./"), ".");
    }
}
