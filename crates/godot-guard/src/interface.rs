//! Count a GDScript script's configuration surface. Ported from pedro-best-practices `godot_interface.py`;
//! docs/rust-port.md lists the differences under Allowed deviations.
//!
//! A script's configuration surface is what a parent decides when it uses the script: its top-level
//! `@export` variables (group, subgroup, and category annotations are not variables), its signals, and
//! the parameters of `_init` and of a `setup` or `configure` method. Resource scripts are data
//! definitions and are excluded: a script whose `extends` chain reaches `Resource` through the
//! repository's `class_name` declarations or a parent's path. Inner classes are not counted.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use gdrules::interface::{NOT_VARIABLES, is_export_annotation};
use pycompat::string;
use regex::Regex;

use crate::comments;

const SETUP_METHODS: [&str; 3] = ["_init", "setup", "configure"];

fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid built-in pattern")
}

static TOKENS: LazyLock<Regex> = LazyLock::new(|| compile(r"[()\[\]{},]"));
static LINE: LazyLock<Regex> = LazyLock::new(|| compile(r"(?m)^\S.*$"));
static ANNOTATION_HEAD: LazyLock<Regex> = LazyLock::new(|| compile(r"^@\w+(\s*\()?"));
static EXTENDS: LazyLock<Regex> = LazyLock::new(|| {
    compile(r#"^(?:class_name\s+\w+\s+)?extends\s+((?:"[^"]*"|'[^']*'|\w)[\w.]*)"#)
});
static CLASS_NAME: LazyLock<Regex> = LazyLock::new(|| compile(r"^class_name\s+(\w+)"));
static SIGNAL: LazyLock<Regex> = LazyLock::new(|| compile(r"^signal\s+(\w+)"));
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| compile(r"(^|\s)var\s+\w+"));
static VARIABLE_NAME: LazyLock<Regex> = LazyLock::new(|| compile(r"var\s+(\w+)"));
static ANNOTATION: LazyLock<Regex> = LazyLock::new(|| compile(r"@(\w+)"));
static FUNCTION: LazyLock<Regex> = LazyLock::new(|| compile(r"^(?:static\s+)?func\s+(\w+)\s*\("));
static PARAMETER_END: LazyLock<Regex> = LazyLock::new(|| compile(r"[:=\s]"));

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Surface {
    pub path: String,
    /// The parent's class name, or its path with the `res://` (or other scheme) prefix.
    pub extends: String,
    pub class_name: String,
    pub signals: Vec<String>,
    pub exports: Vec<String>,
    /// Parameter names by setup method, in the order the methods first appear.
    pub parameters: Vec<(String, Vec<String>)>,
}

impl Surface {
    pub fn total(&self) -> usize {
        self.signals.len()
            + self.exports.len()
            + self.parameters.iter().map(|(_, p)| p.len()).sum::<usize>()
    }

    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.exports.is_empty() {
            parts.push(format!("@export {}", self.exports.len()));
        }
        if !self.signals.is_empty() {
            parts.push(format!("signals {}", self.signals.len()));
        }
        parts.extend(
            self.parameters
                .iter()
                .filter(|(_, names)| !names.is_empty())
                .map(|(m, names)| format!("{m}() {}", names.len())),
        );
        parts.join(", ")
    }
}

/// Split on commas outside brackets, in code whose strings are blank.
fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0i64, 0);
    for token in TOKENS.find_iter(text) {
        depth += match token.as_str() {
            "(" | "[" | "{" => 1,
            ")" | "]" | "}" => -1,
            _ => 0,
        };
        if token.as_str() == "," && depth == 0 {
            parts.push(&text[start..token.start()]);
            start = token.end();
        }
    }
    parts.push(&text[start..]);
    parts
        .into_iter()
        .map(string::strip)
        .filter(|p| !p.is_empty())
        .collect()
}

/// Parameter names of the signature whose `(` is at or after `start`.
fn parameters_after(code: &str, start: usize) -> Vec<String> {
    let open_at = start
        + code[start..]
            .find('(')
            .expect("the signature's line holds its `(`");
    let Some(close_at) = closing_paren(code, open_at) else {
        return Vec::new();
    };
    split_top_level(&code[open_at + 1..close_at])
        .into_iter()
        .map(|p| PARAMETER_END.splitn(p, 2).next().unwrap_or("").to_owned())
        .collect()
}

/// Where the `(` at `open_at` closes, in code whose strings are blank.
fn closing_paren(code: &str, open_at: usize) -> Option<usize> {
    let mut depth = 0i64;
    for (offset, c) in code[open_at..].char_indices() {
        depth += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        if depth == 0 {
            return Some(open_at + offset);
        }
    }
    None
}

/// The byte length of the annotations, and the space after each, that lead `line`.
fn annotations_length(line: &str) -> usize {
    let mut length = 0;
    while let Some(end) = annotation_end(line, length) {
        let rest = &line[end..];
        let space = rest.len() - rest.trim_start().len();
        if space == 0 {
            break;
        }
        length = end + space;
    }
    length
}

/// Where the annotation starting at `start` ends, its arguments included.
fn annotation_end(line: &str, start: usize) -> Option<usize> {
    let head = ANNOTATION_HEAD.captures(&line[start..])?;
    let end = start + head[0].len();
    match head.get(1) {
        Some(_) => closing_paren(line, end - 1).map(|close| close + 1),
        None => Some(end),
    }
}

/// Read the parent, class name, or signal `statement` declares; `written` is its text in the source.
fn read_header(surface: &mut Surface, statement: &str, written: &str) {
    if let Some(found) = EXTENDS.captures(statement) {
        let parent = found.get(1).expect("the parent always matches");
        surface.extends = parent_name(&surface.path, &written[parent.range()]);
    }
    if let Some(found) = CLASS_NAME.captures(statement) {
        surface.class_name = found[1].to_owned();
    }
    if let Some(found) = SIGNAL.captures(statement) {
        surface.signals.push(found[1].to_owned());
    }
}

/// The parent as `Surface::extends` holds it. Godot reads a path without `res://` from `script`'s directory.
fn parent_name(script: &str, parent: &str) -> String {
    let quoted = ['"', '\'']
        .into_iter()
        .find_map(|quote| parent.strip_prefix(quote)?.strip_suffix(quote));
    let Some(path) = quoted else {
        return parent.to_owned();
    };
    if path.contains("://") {
        return path.to_owned();
    }
    let mut parts: Vec<&str> = script.split('/').collect();
    parts.pop();
    for part in path.split('/') {
        match part {
            ".." => drop(parts.pop()),
            "" | "." => {}
            part => parts.push(part),
        }
    }
    format!("res://{}", parts.join("/"))
}

fn is_variable(line: &str) -> bool {
    VARIABLE.is_match(line) && !(line.starts_with("func") || line.starts_with("static func"))
}

/// Record an exported variable on `line`; return the annotations still waiting for a var.
fn read_exports(surface: &mut Surface, line: &str, pending: Vec<String>) -> Vec<String> {
    let annotations = annotations_before_var(line);
    if is_variable(line) {
        let mut exported = annotations.iter().chain(&pending);
        if exported.any(|a| is_export_annotation(a)) {
            surface.exports.push(variable_name(line));
        }
        return Vec::new();
    }
    if annotations.is_empty() || line.contains("var ") {
        return Vec::new();
    }
    let mut waiting = pending;
    waiting.extend(
        annotations
            .into_iter()
            .filter(|a| !NOT_VARIABLES.contains(&a.as_str())),
    );
    waiting
}

/// The annotations a line starting with `@` carries ahead of any `var`.
fn annotations_before_var(line: &str) -> Vec<String> {
    if !line.starts_with('@') {
        return Vec::new();
    }
    let before_var = line.split_once("var ").map_or(line, |(head, _)| head);
    ANNOTATION
        .captures_iter(before_var)
        .map(|c| c[1].to_owned())
        .collect()
}

fn variable_name(line: &str) -> String {
    let name = VARIABLE_NAME
        .captures(line)
        .expect("a variable line names its variable");
    name[1].to_owned()
}

pub fn parse(path: &str, source: &str) -> Surface {
    let mut surface = Surface {
        path: path.to_owned(),
        ..Surface::default()
    };
    let code = comments::blank_text(source);
    let mut pending = Vec::new();
    for found in LINE.find_iter(&code) {
        let line = found.as_str();
        let annotations = annotations_length(line);
        let (statement, start) = (&line[annotations..], found.start() + annotations);
        read_header(&mut surface, statement, &source[start..found.end()]);
        pending = read_exports(&mut surface, line, pending);
        read_setup(&mut surface, &code, statement, start);
    }
    surface
}

/// Record the parameters of a setup method `statement` defines, which starts at `start` in `code`.
fn read_setup(surface: &mut Surface, code: &str, statement: &str, start: usize) {
    let Some(function) = FUNCTION.captures(statement) else {
        return;
    };
    if !SETUP_METHODS.contains(&&function[1]) {
        return;
    }
    let names = parameters_after(code, start);
    match surface
        .parameters
        .iter_mut()
        .find(|(method, _)| method == &function[1])
    {
        Some((_, existing)) => *existing = names,
        None => surface.parameters.push((function[1].to_owned(), names)),
    }
}

/// Whether the script's `extends` chain reaches `Resource` through `class_name`s or res:// paths.
pub fn is_resource(
    surface: &Surface,
    by_class: &HashMap<String, Surface>,
    by_path: &HashMap<String, Surface>,
) -> bool {
    let mut seen = HashSet::new();
    let mut current = surface.extends.clone();
    while !current.is_empty() && !seen.contains(&current) {
        if current == "Resource" {
            return true;
        }
        let parent = by_class
            .get(&current)
            .or_else(|| by_path.get(current.strip_prefix("res://")?));
        seen.insert(current);
        current = parent.map(|p| p.extends.clone()).unwrap_or_default();
    }
    false
}
