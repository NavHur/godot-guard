//! The Resource map: each script's parent and class name, to exempt Resource scripts from the interface cap.
//!
//! A Resource script is a data definition: its `extends` chain reaches `Resource` through the repository's
//! `class_name` declarations or a parent's path. Both are read from text, since the map covers scripts that
//! the run does not parse or cannot. Ported from 0.4.0's `interface.py` and `rules.py`;
//! docs/rust-port.md lists the differences under Allowed deviations.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use rayon::prelude::*;
use regex::Regex;

use crate::comments;
use crate::scripts::Scripts;
use crate::selection::walk_scripts;

/// Where a top-level statement starts: a line, or after a `;` or an annotation.
const STATEMENT: &str = r"(?m)(?:^|[;)][ \t]*|@\w+[ \t]+)";

static EXTENDS: LazyLock<Regex> = LazyLock::new(|| {
    statement(r#"(?:class_name\s+\w+\s+)?extends\s+((?:"[^"]*"|'[^']*'|\w)[\w.]*)"#)
});
static CLASS_NAME: LazyLock<Regex> = LazyLock::new(|| statement(r"class_name\s+(\w+)"));

fn statement(pattern: &str) -> Regex {
    Regex::new(&format!("{STATEMENT}{pattern}")).expect("a valid built-in pattern")
}

/// What one script declares about its place in the class tree; empty where it declares nothing.
#[derive(Clone)]
struct Header {
    /// The parent's class name, or its path with the `res://` (or other scheme) prefix.
    extends: String,
    class_name: String,
}

impl Header {
    fn read(path: &str, source: &str) -> Header {
        // Blanking keeps byte offsets, so a quoted parent is read from the source.
        let code = comments::blank_text(source);
        let declared = |pattern: &Regex| Some(&source[pattern.captures(&code)?.get(1)?.range()]);
        Header {
            extends: declared(&EXTENDS)
                .map_or_else(String::new, |parent| parent_name(path, parent)),
            class_name: declared(&CLASS_NAME).unwrap_or_default().to_owned(),
        }
    }
}

/// The parent as `Header::extends` holds it. Godot reads a path without `res://` from `script`'s directory.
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

/// Scripts' headers by root-relative path and by class_name.
pub struct ResourceMap {
    by_path: HashMap<String, Header>,
    by_class: HashMap<String, Header>,
}

impl ResourceMap {
    /// The map of `paths` under `root`, or of every script there when None; unreadable scripts are skipped.
    pub fn new(scripts: &Scripts, root: &Path, paths: Option<Vec<String>>) -> ResourceMap {
        let mut map = ResourceMap {
            by_path: HashMap::new(),
            by_class: HashMap::new(),
        };
        let paths = paths.unwrap_or_else(|| walk_scripts(root, root));
        map.overlay(scripts, root, paths);
        map
    }

    /// Read `paths` under `root` over the current scripts; their paths and class_names win.
    pub fn overlay(&mut self, scripts: &Scripts, root: &Path, paths: Vec<String>) {
        for (path, header) in read_headers(scripts, root, paths) {
            if !header.class_name.is_empty() {
                self.by_class
                    .insert(header.class_name.clone(), header.clone());
            }
            self.by_path.insert(path, header);
        }
    }

    /// Whether the script at `path` is a Resource script. One the map does not hold is added from `source`.
    pub fn is_resource(&mut self, path: &str, source: &str) -> bool {
        if !self.by_path.contains_key(path) {
            self.by_path
                .insert(path.to_owned(), Header::read(path, source));
        }
        let mut seen = HashSet::new();
        let mut current = self.by_path[path].extends.as_str();
        while !current.is_empty() && seen.insert(current) {
            if current == "Resource" {
                return true;
            }
            current = self.parent_of(current);
        }
        false
    }

    /// What the script known as `name`, a class name or a res:// path, extends.
    fn parent_of(&self, name: &str) -> &str {
        self.by_class
            .get(name)
            .or_else(|| self.by_path.get(name.strip_prefix("res://")?))
            .map_or("", |header| &header.extends)
    }
}

/// Headers of the readable scripts, in `paths` order.
fn read_headers(scripts: &Scripts, root: &Path, paths: Vec<String>) -> Vec<(String, Header)> {
    let absolute: Vec<PathBuf> = paths.iter().map(|relative| root.join(relative)).collect();
    let texts = scripts.texts(&absolute);
    paths
        .into_par_iter()
        .zip(texts)
        .filter_map(|(path, text)| {
            let header = Header::read(&path, &text.ok()?);
            Some((path, header))
        })
        .collect()
}
