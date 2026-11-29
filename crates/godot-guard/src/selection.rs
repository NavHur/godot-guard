//! Which scripts a command covers: the config's `paths`, `exclude`, and hidden directories, applied to
//! the script walk or to the staged listing.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::config::{Config, matches};
use crate::error::Result;
use crate::snapshot::git;

const SYMLINK_MODE: &str = "120000";

/// Scanned scripts added, copied, modified, renamed, or retyped in the index, relative to the root.
///
/// Returns the regular files and, apart, the symlinks, which have no content of their own to check.
pub fn staged(config: &Config) -> Result<(Vec<String>, Vec<String>)> {
    let names = git(
        config,
        &[
            "diff",
            "--cached",
            "--name-only",
            "--diff-filter=ACMRT",
            "--relative",
            "-z",
        ],
        None,
    )?;
    let scanned: Vec<&str> = names
        .split('\0')
        .filter(|name| is_scanned(config, name))
        .collect();
    if scanned.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut args = vec!["--literal-pathspecs", "ls-files", "-s", "-z", "--"];
    args.extend(&scanned);
    let output = git(config, &args, None)?;
    let entries: BTreeSet<(&str, &str)> = output
        .split('\0')
        .filter(|entry| !entry.is_empty())
        .map(|entry| entry.split_once('\t').unwrap_or((entry, "")))
        .collect();
    let links: BTreeSet<&str> = entries
        .iter()
        .filter(|(info, _)| info.starts_with(SYMLINK_MODE))
        .map(|(_, path)| *path)
        .collect();
    let paths: BTreeSet<&str> = entries
        .iter()
        .map(|(_, path)| *path)
        .filter(|path| !links.contains(path))
        .collect();
    let owned = |set: BTreeSet<&str>| set.into_iter().map(str::to_owned).collect();
    Ok((owned(paths), owned(links)))
}

/// Whether a root-relative path is a script outside hidden directories, before `paths` and `exclude`.
pub fn is_script(relative: &str) -> bool {
    relative.ends_with(".gd") && !hidden(relative)
}

/// Whether the config scans the root-relative path.
pub fn is_scanned(config: &Config, relative: &str) -> bool {
    if !is_script(relative) || matches(relative, &config.exclude) {
        return false;
    }
    config.paths.iter().any(|p| {
        p == "." || relative == p || relative.starts_with(&format!("{}/", p.trim_end_matches('/')))
    })
}

/// Every scanned script, repo-relative and sorted.
pub fn scanned_files(config: &Config) -> Vec<String> {
    let mut found: Vec<String> = config
        .paths
        .iter()
        .flat_map(|entry| walk_scripts(&config.root, &config.root.join(entry)))
        .filter(|relative| is_scanned(config, relative))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Whether a directory on the root-relative path is hidden; a trailing `/` marks the path itself as one.
pub fn hidden(relative: &str) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    parts[..parts.len() - 1]
        .iter()
        .any(|part| part.starts_with('.'))
}

/// Repo-relative `.gd` paths under `start`, skipping hidden directories. Files keep the directory's
/// listing order and subdirectories are walked sorted, as `os.walk` with sorted subdirectories does;
/// symlinked directories are listed but not entered.
pub fn walk_scripts(root: &Path, start: &Path) -> Vec<String> {
    if start.is_file() {
        return vec![relative_posix(root, start)];
    }
    let mut found = Vec::new();
    walk_directory(root, start, &mut found);
    found
}

fn walk_directory(root: &Path, directory: &Path, found: &mut Vec<String>) {
    let Ok(listing) = fs::read_dir(directory) else {
        return;
    };
    let mut subdirectories = Vec::new();
    for entry in listing.flatten() {
        subdirectories.extend(record_script_or_subdirectory(root, &entry, found));
    }
    subdirectories.sort();
    for name in subdirectories {
        walk_directory(root, &directory.join(name), found);
    }
}

/// Record a script entry in `found`; the name of a directory entry the walk enters.
fn record_script_or_subdirectory(
    root: &Path,
    entry: &fs::DirEntry,
    found: &mut Vec<String>,
) -> Option<String> {
    let name = entry.file_name().to_string_lossy().into_owned();
    let path = entry.path();
    if path.is_dir() {
        return enters(entry, &name).then_some(name);
    }
    if name.ends_with(".gd") {
        found.push(relative_posix(root, &path));
    }
    None
}

/// Whether the walk enters a directory: not hidden, not a symlink.
fn enters(entry: &fs::DirEntry, name: &str) -> bool {
    !name.starts_with('.') && !entry.file_type().is_ok_and(|t| t.is_symlink())
}

/// `path.relative_to(root).as_posix()`, lexically; `.` components drop out as pathlib drops them.
pub fn relative_posix(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let parts: Vec<_> = relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_looks_at_directories_only() {
        assert!(hidden(".godot/a.gd"));
        assert!(hidden("a/.b/c.gd"));
        assert!(!hidden(".a.gd"));
        assert!(hidden("scripts/.hidden/"));
    }
}
