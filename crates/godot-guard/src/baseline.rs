//! The ratchet baseline: measured items over their limit, which may only shrink.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::catalogue::Rule;
use crate::config::{BASELINE_NAME, Config, Level};
use crate::error::{Failure, Result};
use crate::json::{self, Json};
use crate::rules::{FileResult, Item, Problem};
use pycompat::builtins;

/// The limit an item's value is checked against. Counted rules (long-comment, the pattern rules) count
/// hits, so any is over.
pub fn limit(config: &Config, rule: Rule) -> i64 {
    rule.limit().map_or(0, |limit| config.limits.get(limit))
}

/// Recorded values by key, per baselined rule in the file's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Data(Vec<(Rule, BTreeMap<String, i64>)>);

impl Data {
    pub fn empty() -> Data {
        Data(
            Rule::baselined()
                .map(|rule| (rule, BTreeMap::new()))
                .collect(),
        )
    }

    pub fn rule(&self, rule: Rule) -> &BTreeMap<String, i64> {
        &self
            .0
            .iter()
            .find(|(name, _)| *name == rule)
            .expect("a baselined rule")
            .1
    }

    pub fn rule_mut(&mut self, rule: Rule) -> &mut BTreeMap<String, i64> {
        &mut self
            .0
            .iter_mut()
            .find(|(name, _)| *name == rule)
            .expect("a baselined rule")
            .1
    }

    /// (rule, key, recorded) for every entry, keys sorted within each rule.
    pub fn entries(&self) -> impl Iterator<Item = (Rule, &str, i64)> {
        self.0.iter().flat_map(|(rule, keys)| {
            keys.iter()
                .map(move |(key, recorded)| (*rule, key.as_str(), *recorded))
        })
    }

    /// The file's text: sorted keys, indent 2, and a trailing newline.
    pub fn dump(&self) -> String {
        let mut fields = vec![("version".to_owned(), Json::Int(1))];
        fields.extend(self.0.iter().map(|(rule, keys)| {
            let entries = keys
                .iter()
                .map(|(key, value)| (key.clone(), Json::Int(*value)))
                .collect();
            (rule.to_string(), Json::Object(entries))
        }));
        json::dumps_sorted(&Json::Object(fields)) + "\n"
    }
}

/// ceiling: 0.4.0 compares any JSON number it finds; this reads whole numbers only and stops on others.
fn recorded(rule: Rule, key: &str, value: &serde_json::Value) -> Result<i64> {
    value.as_i64().ok_or_else(|| {
        Failure::Crash(format!(
            "{BASELINE_NAME}: {rule} {key:?} is not a whole number: {value}"
        ))
    })
}

pub fn load(path: &Path) -> Result<Data> {
    let mut data = Data::empty();
    if !path.is_file() {
        return Ok(data);
    }
    let text = fs::read_to_string(path).map_err(|e| Failure::crash(path.display(), e))?;
    let parsed: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| Failure::crash(BASELINE_NAME, e))?;
    let object = parsed
        .as_object()
        .ok_or_else(|| Failure::crash(BASELINE_NAME, "not a JSON object"))?;
    for rule in Rule::baselined() {
        let Some(keys) = object.get(rule.name()) else {
            continue;
        };
        let keys = keys
            .as_object()
            .ok_or_else(|| Failure::crash(BASELINE_NAME, format!("{rule} is not an object")))?;
        for (key, value) in keys {
            data.rule_mut(rule)
                .insert(key.clone(), recorded(rule, key, value)?);
        }
    }
    Ok(data)
}

pub fn write(path: &Path, data: &Data) -> Result<()> {
    fs::write(path, data.dump()).map_err(|e| Failure::crash(path.display(), e))
}

/// The first line from `start` on that holds `key`, or `start` if none does.
fn key_line(text: &str, key: &str, start: usize) -> usize {
    text.lines()
        .skip(start - 1)
        .position(|line| names(line, key))
        .map_or(start, |offset| start + offset)
}

/// Whether `line` holds an object key that reads as `key`, however its characters are escaped.
fn names(line: &str, key: &str) -> bool {
    line.match_indices('"').any(|(at, _)| {
        let mut strings = serde_json::Deserializer::from_str(&line[at..]).into_iter::<String>();
        let found = matches!(strings.next(), Some(Ok(text)) if text == key);
        found
            && line[at + strings.byte_offset()..]
                .trim_start()
                .starts_with(':')
    })
}

/// Current values by (rule, key), and the paths that failed to parse.
fn measured(results: &[FileResult]) -> (HashMap<(Rule, &str), usize>, HashSet<&str>) {
    let current = results
        .iter()
        .flat_map(|r| &r.items)
        .map(|i| ((i.rule, i.key.as_str()), i.value))
        .collect();
    let unparsed = results
        .iter()
        .filter(|r| !r.parsed)
        .map(|r| r.path.as_str())
        .collect();
    (current, unparsed)
}

/// A missing entry counts when its file is in the subset and parsed: nothing is measured in one that did not.
fn in_scope(
    rule: Rule,
    key: &str,
    subset: Option<&HashSet<String>>,
    unparsed: &HashSet<&str>,
) -> bool {
    let path = rule.item_path(key);
    if subset.is_some_and(|subset| !subset.contains(path)) {
        return false;
    }
    !unparsed.contains(path)
}

/// Compares measured items with their limits and the baseline.
pub struct Judge<'a> {
    config: &'a Config,
    /// The recorded values items may keep: the file's entries, or none when `baseline` is false.
    data: Data,
    /// The file's entries when `baseline` is false, each one debt to remove; else none.
    debt: Data,
    text: String,
}

impl<'a> Judge<'a> {
    pub fn new(config: &'a Config) -> Result<Judge<'a>> {
        let path = config.baseline_path();
        let text = if path.is_file() {
            fs::read_to_string(&path).map_err(|e| Failure::crash(path.display(), e))?
        } else {
            String::new()
        };
        let recorded = load(&path)?;
        let (data, debt) = if config.baseline {
            (recorded, Data::empty())
        } else {
            (Data::empty(), recorded)
        };
        Ok(Judge {
            config,
            data,
            debt,
            text,
        })
    }

    /// With `baseline: false`, one problem per rule that still has entries, at its line in the file.
    pub fn debt(&self) -> Vec<Problem> {
        self.debt
            .0
            .iter()
            .filter(|(_, keys)| !keys.is_empty())
            .map(|(rule, keys)| {
                let message = format!("Remove all {rule} baseline entries: {} remain.", keys.len());
                Problem::new(BASELINE_NAME, self.section_line(*rule), message, *rule)
            })
            .collect()
    }

    pub fn item(&self, item: &Item) -> Vec<Problem> {
        let allowed = limit(self.config, item.rule);
        let value = i64::try_from(item.value).expect("a count fits in i64");
        let recorded = self.data.rule(item.rule).get(&item.key).copied();
        let problem =
            |message: String| vec![Problem::new(&item.path, item.line, message, item.rule)];
        match recorded {
            _ if value <= allowed => match recorded {
                None => Vec::new(),
                Some(_) => problem(format!(
                    "{} is within the limit {allowed}: remove its baseline entry with `godot-guard baseline`",
                    item.label
                )),
            },
            Some(recorded) if value < recorded => problem(format!(
                "{}, below its baseline {recorded}: lower it with `godot-guard baseline`",
                item.label
            )),
            Some(recorded) if value == recorded => Vec::new(),
            _ => self.over(item, allowed, recorded),
        }
    }

    fn over(&self, item: &Item, allowed: i64, recorded: Option<i64>) -> Vec<Problem> {
        let suffix = match recorded {
            None => format!(" (max {allowed})"),
            Some(recorded) => format!(" (baseline {recorded}, max {allowed})"),
        };
        if item.locations.is_empty() {
            return vec![Problem::new(
                &item.path,
                item.line,
                format!("{}{suffix}", item.label),
                item.rule,
            )];
        }
        let note = match recorded {
            None => String::new(),
            Some(recorded) => format!(
                "; the file has {}, its baseline allows {recorded}",
                item.label
            ),
        };
        item.locations
            .iter()
            .map(|(line, text)| Problem::new(&item.path, *line, format!("{text}{note}"), item.rule))
            .collect()
    }

    /// Baseline entries whose item no longer exists, within `subset` (None: everywhere).
    pub fn missing(
        &self,
        results: &[FileResult],
        subset: Option<&HashSet<String>>,
    ) -> Vec<Problem> {
        let (present, unparsed) = measured(results);
        self.data
            .entries()
            .filter(|(rule, key, _)| {
                !present.contains_key(&(*rule, *key)) && in_scope(*rule, key, subset, &unparsed)
            })
            .map(|(rule, key, _)| self.gone(rule, key))
            .collect()
    }

    fn gone(&self, rule: Rule, key: &str) -> Problem {
        let message = format!(
            "baseline entry {} no longer exists: remove it with `godot-guard baseline`",
            builtins::repr(key)
        );
        let line = key_line(&self.text, key, self.section_line(rule));
        Problem::new(BASELINE_NAME, line, message, rule)
    }

    /// The line of the rule's entries in the file.
    fn section_line(&self, rule: Rule) -> usize {
        key_line(&self.text, rule.name(), 1)
    }
}

/// Every item over its limit, as baseline data.
pub fn violations(config: &Config, results: &[FileResult]) -> Data {
    let mut data = Data::empty();
    for item in results.iter().flat_map(|r| &r.items) {
        let value = i64::try_from(item.value).expect("a count fits in i64");
        if config.level(item.rule) != Level::Off && value > limit(config, item.rule) {
            data.rule_mut(item.rule).insert(item.key.clone(), value);
        }
    }
    data
}

/// Drop stale entries and lower loose ones; never add or raise.
pub fn tighten(config: &Config, data: &Data, results: &[FileResult]) -> (Data, Vec<String>) {
    let (current, unparsed) = measured(results);
    let mut tightened = Data::empty();
    let mut changes = Vec::new();
    for (rule, key, recorded) in data.entries() {
        let mut value = current
            .get(&(rule, key))
            .map(|value| i64::try_from(*value).expect("a count fits in i64"));
        if value.is_none() && !in_scope(rule, key, None, &unparsed) {
            value = Some(recorded);
        }
        let (kept, change) = settle(rule, key, recorded, value, limit(config, rule));
        if let Some(kept) = kept {
            tightened.rule_mut(rule).insert(key.to_owned(), kept);
        }
        changes.extend(change);
    }
    (tightened, changes)
}

fn settle(
    rule: Rule,
    key: &str,
    recorded: i64,
    value: Option<i64>,
    allowed: i64,
) -> (Option<i64>, Option<String>) {
    match value {
        None => (
            None,
            Some(format!("removed {rule} {key}: no longer exists")),
        ),
        Some(value) if value <= allowed => (
            None,
            Some(format!(
                "removed {rule} {key}: {value} is within the limit {allowed}"
            )),
        ),
        Some(value) if value < recorded => (
            Some(value),
            Some(format!("lowered {rule} {key}: {recorded} -> {value}")),
        ),
        Some(_) => (Some(recorded), None),
    }
}
