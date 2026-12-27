//! Which scripts a command covers: the config's `paths`, `exclude`, and hidden directories, applied to
//! the script walk, to command-line arguments, or to the staged listing.

use std::collections::BTreeSet;
use std::env;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::config::{CONFIG_NAME, Config, matches, matches_all_below};
use crate::error::{Failure, Result};
use crate::tools::{git, git_bytes};
use pycompat::builtins;

const SYMLINK_MODE: &str = "120000";

/// A name no exclude pattern would spell out, standing for any script later added to a directory.
/// ceiling: a negated class like `[!_]*.gd` matches it too; compare patterns if a config needs one.
const ANY_SCRIPT: &str = "\u{1}any script\u{1}.gd";

/// Which scripts a command asks for.
#[derive(Clone, Copy)]
pub enum Selection<'a> {
    /// The staged scripts, as the index holds them.
    Staged,
    /// The scanned scripts among these working-tree files, or every scanned script when empty.
    Files(&'a [String]),
}

/// Where a scope's scripts came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extent {
    /// Every scanned script: a full run, which also checks project.godot.
    Every,
    /// The scanned scripts among the arguments: a subset, judged only on its own baseline entries.
    Arguments,
    /// The staged scripts: a subset read from the index.
    Staged,
}

/// An argument that selects nothing because it, or a directory above it, is hidden or excluded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    /// Root-relative.
    pub path: String,
    pub reason: &'static str,
}

impl fmt::Display for Skipped {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "skipping {}: {}", self.path, self.reason)
    }
}

/// A resolved selection: the scripts a command covers and what the resolution has to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    /// Repo-relative scanned scripts, sorted.
    pub scripts: Vec<String>,
    pub extent: Extent,
    /// The arguments skipped, in argument order; the caller prints them.
    pub skipped: Vec<Skipped>,
    /// Staged symlinks to scripts, which have no content of their own to check.
    pub links: Vec<String>,
}

impl Scope {
    fn new(scripts: Vec<String>, extent: Extent) -> Scope {
        Scope {
            scripts,
            extent,
            skipped: Vec::new(),
            links: Vec::new(),
        }
    }

    /// Whether this was requested as a full run, not an explicit or staged subset.
    pub fn is_full(&self) -> bool {
        self.extent == Extent::Every
    }
}

/// Resolve the requested scope. A configured path that can select no script, reading the index, or walking the
/// working tree can fail.
pub fn resolve(config: &Config, selection: Selection) -> Result<Scope> {
    config
        .paths
        .iter()
        .try_for_each(|path| require_selectable(config, path))?;
    match selection {
        Selection::Files([]) => Ok(Scope::new(scanned_files(config)?, Extent::Every)),
        Selection::Files(files) => arguments(config, files),
        Selection::Staged => staged(config),
    }
}

/// Scanning a path that selects no script finds nothing, and a check over nothing passes. An existing
/// directory without scripts yet is fine.
fn require_selectable(config: &Config, path: &str) -> Result<()> {
    let Some(problem) = unselectable(config, path) else {
        return Ok(());
    };
    Err(Failure::Config(format!(
        "{CONFIG_NAME}: paths: {} {problem}",
        builtins::repr(path)
    )))
}

/// Why no script can come from the `paths` entry `path`. One that cannot be inspected is left to the walk.
fn unselectable(config: &Config, path: &str) -> Option<String> {
    let meta = match config.root.join(path).metadata() {
        Ok(meta) => meta,
        Err(error) => return is_missing(&error).then(|| missing_problem(path)),
    };
    if !meta.is_dir() && !(meta.is_file() && path.ends_with(".gd")) {
        return Some("is not a .gd script".to_owned());
    }
    skip_reason(config, path, meta.is_dir())
        .or_else(|| {
            meta.is_dir()
                .then(|| any_script_skip_reason(config, path))?
        })
        .map(|reason| format!("selects nothing: {reason}"))
}

/// Why no script added to `directory` would be scanned.
fn any_script_skip_reason(config: &Config, directory: &str) -> Option<&'static str> {
    let script = if directory == "." {
        ANY_SCRIPT.to_owned()
    } else {
        format!("{directory}/{ANY_SCRIPT}")
    };
    skip_reason(config, &script, false)
}

fn missing_problem(path: &str) -> String {
    let hint = if path.contains(['*', '?', '[']) {
        "; paths takes directories and files, not globs"
    } else {
        ""
    };
    format!("does not exist{hint}")
}

/// The scanned scripts among `files` (paths relative to the working directory).
fn arguments(config: &Config, files: &[String]) -> Result<Scope> {
    let mut chosen = BTreeSet::new();
    let mut skipped = Vec::new();
    for relative in files.iter().filter_map(|name| root_relative(config, name)) {
        chosen.extend(expand(config, relative, &mut skipped)?);
    }
    let mut scope = Scope::new(chosen.into_iter().collect(), Extent::Arguments);
    scope.skipped = skipped;
    Ok(scope)
}

/// `os.path.abspath`: joined to the working directory and normalized without resolving symlinks.
fn abspath(name: &str) -> PathBuf {
    let joined = env::current_dir().unwrap_or_default().join(name);
    let mut normal = PathBuf::from("/");
    for component in joined.components() {
        match component {
            Component::ParentDir => {
                normal.pop();
            }
            Component::Normal(part) => normal.push(part),
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    normal
}

/// `Path.resolve()`: symlinks resolved as far as the path exists, the rest appended.
fn resolve_path(path: &Path) -> PathBuf {
    if let Ok(resolved) = fs::canonicalize(path) {
        return resolved;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => resolve_path(parent).join(name),
        _ => path.to_path_buf(),
    }
}

/// `name` relative to the root, without resolving symlinks below the root; None outside it.
fn root_relative(config: &Config, name: &str) -> Option<String> {
    let path = abspath(name);
    let mut ancestors: Vec<&Path> = path.ancestors().collect();
    ancestors.reverse();
    ancestors
        .into_iter()
        .find(|ancestor| resolve_path(ancestor) == config.root)
        .map(|ancestor| relative_posix(ancestor, &path))
}

/// A target that is absent or unreachable through a link loop (`ELOOP`, not yet a stable `ErrorKind`).
fn is_missing(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    ) || error.raw_os_error() == Some(libc::ELOOP)
}

/// Scanned scripts at `relative`: the file itself, or every one below a directory.
fn expand(config: &Config, relative: String, skipped: &mut Vec<Skipped>) -> Result<Vec<String>> {
    let path = config.root.join(&relative);
    if path.metadata().as_ref().is_err_and(is_missing) {
        return Ok(Vec::new());
    }
    if let Some(reason) = skip_reason(config, &relative, path.is_dir()) {
        skipped.push(Skipped {
            path: relative,
            reason,
        });
        return Ok(Vec::new());
    }
    scan(config, &path)
}

/// Why an argument selects nothing: it or a directory above it is hidden or excluded.
fn skip_reason(config: &Config, relative: &str, is_dir: bool) -> Option<&'static str> {
    if relative == "." {
        return None;
    }
    let probe = if is_dir {
        format!("{relative}/")
    } else {
        relative.to_owned()
    };
    if hidden(&probe) {
        return Some("hidden directories are not scanned");
    }
    let excluded = if is_dir {
        matches_all_below(relative, &config.exclude)
    } else {
        matches(relative, &config.exclude)
    };
    excluded.then_some("it matches exclude")
}

/// Scanned scripts added, copied, modified, renamed, or retyped in the index, relative to the root;
/// the symlinks among them apart.
fn staged(config: &Config) -> Result<Scope> {
    let names = git_bytes(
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
        .split(|&byte| byte == 0)
        .filter_map(|name| scanned_name(config, name))
        .collect::<Result<_>>()?;
    if scanned.is_empty() {
        return Ok(Scope::new(Vec::new(), Extent::Staged));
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
    let mut scope = Scope::new(owned(paths), Extent::Staged);
    scope.links = owned(links);
    Ok(scope)
}

/// A name git printed, if the config scans it. One that is not UTF-8 fails, since nothing can read its script.
fn scanned_name<'a>(config: &Config, name: &'a [u8]) -> Option<Result<&'a str>> {
    let shown = String::from_utf8_lossy(name);
    is_scanned(config, &shown)
        .then(|| str::from_utf8(name).map_err(|error| Failure::crash(shown, error)))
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
    config.paths.iter().any(|path| is_within(relative, path))
}

/// Whether a root-relative path is `directory` or below it; `.` is the root.
fn is_within(relative: &str, directory: &str) -> bool {
    directory == "."
        || relative
            .strip_prefix(directory)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether a root-relative directory holds, or is inside, a configured path.
pub fn overlaps_paths(config: &Config, directory: &str) -> bool {
    config
        .paths
        .iter()
        .any(|path| is_within(directory, path) || is_within(path, directory))
}

/// Every scanned script, repo-relative and sorted.
pub fn scanned_files(config: &Config) -> Result<Vec<String>> {
    let mut found = BTreeSet::new();
    for entry in &config.paths {
        found.extend(scan(config, &config.root.join(entry))?);
    }
    Ok(found.into_iter().collect())
}

fn scan(config: &Config, start: &Path) -> Result<Vec<String>> {
    let mut found = Vec::new();
    walk(&config.root, start, &mut found, Walk::Scan(config))?;
    found.retain(|path| is_scanned(config, path));
    Ok(found)
}

/// Whether a directory on the root-relative path is hidden; a trailing `/` marks the path itself as one.
fn hidden(relative: &str) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    parts[..parts.len() - 1]
        .iter()
        .any(|part| part.starts_with('.'))
}

/// Repo-relative `.gd` files under `start`, skipping hidden directories. Files keep the directory's
/// listing order and subdirectories are walked sorted, as `os.walk` with sorted subdirectories does;
/// symlinked directories are listed but not entered. Entries whose target is missing (dangling or
/// looping links) or not a regular file are skipped; entries that cannot be inspected are kept so
/// readers report the error.
pub fn walk_scripts(root: &Path, start: &Path) -> Vec<String> {
    let mut found = Vec::new();
    walk(root, start, &mut found, Walk::Discover)
        .expect("Resource discovery tolerates every error");
    found
}

/// What a walk is for: `Discover` lists every script and skips unreadable entries, while `Scan`
/// prunes the config's excluded directories and fails on unreadable entries.
#[derive(Clone, Copy)]
enum Walk<'a> {
    Discover,
    Scan(&'a Config),
}

impl Walk<'_> {
    fn on_io_error(self, error: std::io::Error, at: &dyn std::fmt::Display) -> Result<()> {
        match self {
            Walk::Discover => Ok(()),
            Walk::Scan(_) => Err(Failure::crash(at, error)),
        }
    }

    /// An inaccessible script is kept for its reader to report. Any other inaccessible start may be
    /// a directory behind a parent that cannot be searched, so a scan fails on it.
    fn inaccessible(
        self,
        root: &Path,
        start: &Path,
        error: std::io::Error,
        found: &mut Vec<String>,
    ) -> Result<()> {
        let relative = relative_posix(root, start);
        if is_script(&relative) {
            found.push(relative);
            Ok(())
        } else {
            self.on_io_error(error, &start.display())
        }
    }

    fn prunes(self, root: &Path, child: &Path) -> bool {
        matches!(self, Walk::Scan(config)
            if skip_reason(config, &relative_posix(root, child), true).is_some())
    }
}

fn walk(root: &Path, start: &Path, found: &mut Vec<String>, scope: Walk) -> Result<()> {
    match start.metadata() {
        Ok(meta) if meta.is_dir() => walk_directory(root, start, found, scope)?,
        Ok(meta) if meta.is_file() => found.push(relative_posix(root, start)),
        Err(error) if is_missing(&error) => {}
        Err(error) => scope.inaccessible(root, start, error, found)?,
        _ => {}
    }
    Ok(())
}

fn walk_directory(
    root: &Path,
    directory: &Path,
    found: &mut Vec<String>,
    scope: Walk,
) -> Result<()> {
    let subdirectories = list_scripts(root, directory, found, scope)?;
    for name in subdirectories {
        let child = directory.join(name);
        if scope.prunes(root, &child) {
            continue;
        }
        walk_directory(root, &child, found, scope)?;
    }
    Ok(())
}

fn list_scripts(
    root: &Path,
    directory: &Path,
    found: &mut Vec<String>,
    scope: Walk,
) -> Result<Vec<String>> {
    let at = directory.display();
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error) => return scope.on_io_error(error, &at).map(|()| Vec::new()),
    };
    let mut subdirectories = Vec::new();
    for entry in listing {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                scope.on_io_error(error, &at)?;
                continue;
            }
        };
        subdirectories.extend(record_script_or_subdirectory(root, &entry, found));
    }
    subdirectories.sort();
    Ok(subdirectories)
}

/// Record a script entry in `found`; the name of a directory entry the walk enters.
fn record_script_or_subdirectory(
    root: &Path,
    entry: &fs::DirEntry,
    found: &mut Vec<String>,
) -> Option<String> {
    let name = entry.file_name().to_string_lossy().into_owned();
    let path = entry.path();
    let keep = match path.metadata() {
        Ok(meta) if meta.is_dir() => return enters(entry, &name).then_some(name),
        Ok(meta) => meta.is_file(),
        // Keep inaccessible scripts so their readers can report the error after exclusions.
        Err(error) if is_missing(&error) => false,
        Err(_) if entry.file_type().is_ok_and(|kind| kind.is_dir()) => {
            return enters(entry, &name).then_some(name);
        }
        Err(_) => true,
    };
    if keep && name.ends_with(".gd") {
        found.push(relative_posix(root, &path));
    }
    None
}

/// Whether the walk enters a directory: not hidden, not a symlink.
pub(crate) fn enters(entry: &fs::DirEntry, name: &str) -> bool {
    !name.starts_with('.') && !entry.file_type().is_ok_and(|t| t.is_symlink())
}

/// `path.relative_to(root).as_posix()`, lexically; `.` components drop out as pathlib drops them.
pub(crate) fn relative_posix(root: &Path, path: &Path) -> String {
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
