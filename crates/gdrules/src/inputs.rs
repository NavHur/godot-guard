//! A script's Inputs, read from its parse tree: what a parent decides when it uses the script.
//!
//! They are its exported variables, its signals, and the parameters of `_init`, `setup` and `configure`.
//! Inner classes are not counted. 0.4.0's `interface.py` matches lines of text instead, so it misses a
//! declaration that spans lines or shares one.

use gdscript::{Node, Tree};

use crate::complexity::{child_tree, first_name};

const SETUP_METHODS: [&str; 3] = ["_init", "setup", "configure"];

/// Annotations that start with `export` but through which a parent sets no value: the first three group
/// the inspector, a storage variable is hidden from it, and a tool button runs editor code.
const NOT_EXPORTS: [&str; 5] = [
    "export_group",
    "export_subgroup",
    "export_category",
    "export_storage",
    "export_tool_button",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inputs {
    pub exports: Vec<String>,
    pub signals: Vec<String>,
    /// Parameter names by setup method, in the order the methods first appear.
    pub parameters: Vec<(String, Vec<String>)>,
}

impl Inputs {
    pub fn of(script: &Tree) -> Inputs {
        let exports = exported_variables(script).into_iter();
        let signals = script
            .subtrees()
            .filter(|child| child.data == "signal_stmt");
        Inputs {
            exports: exports.map(|v| variable_name(v).to_owned()).collect(),
            signals: signals.map(|s| first_name(s).to_owned()).collect(),
            parameters: setup_parameters(script),
        }
    }

    pub fn total(&self) -> usize {
        self.signals.len()
            + self.exports.len()
            + self.parameters.iter().map(|(_, p)| p.len()).sum::<usize>()
    }

    /// The count of each kind present, such as `@export 4, signals 2, setup() 3`.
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
                .map(|(method, names)| format!("{method}() {}", names.len())),
        );
        parts.join(", ")
    }
}

/// The `class_var_stmt` nodes in one class body that an `@export` annotation exports.
pub fn exported_variables(body: &Tree) -> Vec<&Tree> {
    let mut exported = false;
    let mut found = Vec::new();
    for child in body.subtrees().map(without_static) {
        exported = match child.data {
            "annotation" => exported || is_export(child),
            "class_var_stmt" if exported => {
                found.push(child);
                false
            }
            _ => false,
        };
    }
    found
}

/// A static variable wraps its `class_var_stmt`.
fn without_static(statement: &Tree) -> &Tree {
    match statement.data {
        "static_class_var_stmt" => child_tree(statement, 0),
        _ => statement,
    }
}

pub fn variable_name(variable: &Tree) -> &str {
    first_name(child_tree(variable, 0))
}

fn is_export(annotation: &Tree) -> bool {
    // A tree's str() never starts with "export", so a tree child reads like no name.
    let name = annotation
        .children
        .first()
        .and_then(Node::as_token)
        .map_or("", |token| token.value.as_str());
    name.starts_with("export") && !NOT_EXPORTS.contains(&name)
}

/// A setup method defined twice keeps its last parameters.
fn setup_parameters(script: &Tree) -> Vec<(String, Vec<String>)> {
    let mut parameters: Vec<(String, Vec<String>)> = Vec::new();
    for header in script.subtrees().filter_map(function_header) {
        let method = first_name(header);
        if !SETUP_METHODS.contains(&method) {
            continue;
        }
        let names = parameter_names(header);
        match parameters.iter_mut().find(|(known, _)| *known == method) {
            Some((_, existing)) => *existing = names,
            None => parameters.push((method.to_owned(), names)),
        }
    }
    parameters
}

/// The header of a function definition, static and abstract ones included; None for another statement.
fn function_header(statement: &Tree) -> Option<&Tree> {
    if !matches!(
        statement.data,
        "func_def" | "static_func_def" | "abstract_func_def"
    ) {
        return None;
    }
    statement
        .iter_topdown()
        .find(|node| matches!(node.data, "func_header" | "abstract_func_header"))
}

fn parameter_names(header: &Tree) -> Vec<String> {
    header
        .subtrees()
        .filter(|child| child.data == "func_args")
        .flat_map(Tree::subtrees)
        .filter(|argument| argument.data != "trailing_comma")
        .map(|argument| match argument.data {
            "func_arg_variadic" => first_name(child_tree(argument, 0)),
            _ => first_name(argument),
        })
        .map(str::to_owned)
        .collect()
}
