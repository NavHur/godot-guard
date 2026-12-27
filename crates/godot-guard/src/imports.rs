//! What a failed import leaves in the project. Godot prints an error once: it marks an asset it could not
//! import `valid=false` and skips it from then on, even after the file is fixed, and reads a scene again
//! only when the scene changes.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::error::{Failure, Result};
use crate::selection::relative_posix;

/// Files that make Godot skip the directory that holds them, below the project's root.
const SKIPPED_BY: [&str; 2] = [".gdignore", "project.godot"];

/// Godot's data directory, hidden or not as `use_hidden_project_data_directory` says, holds these.
const EDITOR_DATA: [&str; 2] = [".godot/editor", "godot/editor"];

/// The root-relative assets Godot could not import, sorted. Like Godot, it follows symlinked directories.
pub fn failed(root: &Path) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let mut ancestors = vec![real_path(root)?];
    collect_failed(root, root, &mut ancestors, &mut found)?;
    found.sort();
    Ok(found)
}

/// `ancestors` holds the real paths down to `directory`, so that a link back to one of them ends there.
fn collect_failed(
    root: &Path,
    directory: &Path,
    ancestors: &mut Vec<PathBuf>,
    found: &mut Vec<String>,
) -> Result<()> {
    for path in scanned_entries(directory)? {
        if metadata(&path)?.is_some_and(|data| data.is_dir()) {
            enter(root, &path, ancestors, found)?;
        } else if let Some(asset) = failed_asset(&path)? {
            found.push(relative_posix(root, &asset));
        }
    }
    Ok(())
}

/// The paths in `directory` that Godot reads: all but the hidden ones.
fn scanned_entries(directory: &Path) -> Result<Vec<PathBuf>> {
    let crash = |e: io::Error| Failure::crash(directory.display(), e);
    let mut paths = Vec::new();
    for entry in fs::read_dir(directory).map_err(crash)? {
        let entry = entry.map_err(crash)?;
        if !entry.file_name().to_string_lossy().starts_with('.') {
            paths.push(entry.path());
        }
    }
    Ok(paths)
}

fn enter(
    root: &Path,
    directory: &Path,
    ancestors: &mut Vec<PathBuf>,
    found: &mut Vec<String>,
) -> Result<()> {
    let real = real_path(directory)?;
    if ancestors.contains(&real) || is_skipped(directory)? {
        return Ok(());
    }
    ancestors.push(real);
    collect_failed(root, directory, ancestors, found)?;
    ancestors.pop();
    Ok(())
}

fn is_skipped(directory: &Path) -> Result<bool> {
    for marker in SKIPPED_BY {
        if metadata(&directory.join(marker))?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn real_path(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).map_err(|e| Failure::crash(path.display(), e))
}

/// None only where there is nothing: any other failure to look is an error.
fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        data => data
            .map(Some)
            .map_err(|e| Failure::crash(path.display(), e)),
    }
}

/// The asset that `path` marks as failed, if `path` is the `.import` file of one that is still there.
fn failed_asset(path: &Path) -> Result<Option<PathBuf>> {
    if path.extension() != Some(OsStr::new("import")) {
        return Ok(None);
    }
    let asset = path.with_extension("");
    if !metadata(&asset)?.is_some_and(|data| data.is_file()) {
        return Ok(None);
    }
    let text = fs::read(path).map_err(|e| Failure::crash(path.display(), e))?;
    Ok(is_marked_failed(&String::from_utf8_lossy(&text)).then_some(asset))
}

/// Whether `[remap]` sets `valid` to false, however it is spaced and whatever `;` comment follows.
fn is_marked_failed(settings: &str) -> bool {
    let mut section = "";
    for line in settings.lines() {
        let line = line.split(';').next().unwrap_or_default().trim();
        if line.starts_with('[') {
            section = line;
        } else if section == "[remap]" && is_invalid(line) {
            return true;
        }
    }
    false
}

fn is_invalid(line: &str) -> bool {
    line.split_once('=')
        .is_some_and(|(key, value)| key.trim() == "valid" && value.trim() == "false")
}

/// Delete Godot's record of the files it has read, so that the next import reads every scene again.
pub fn forget_read_files(root: &Path) -> Result<()> {
    for editor in EDITOR_DATA {
        forget_in(root, &root.join(editor))?;
    }
    Ok(())
}

fn forget_in(root: &Path, editor: &Path) -> Result<()> {
    let caches = file_caches(editor)?;
    if caches.is_empty() {
        return Ok(());
    }
    if !real_path(editor)?.starts_with(real_path(root)?) {
        return Err(Failure::crash(
            editor.display(),
            "links outside the project, so its filesystem_cache file stays; delete it yourself",
        ));
    }
    for path in caches {
        fs::remove_file(&path).map_err(|e| Failure::crash(path.display(), e))?;
    }
    Ok(())
}

fn file_caches(editor: &Path) -> Result<Vec<PathBuf>> {
    if metadata(editor)?.is_none() {
        return Ok(Vec::new());
    }
    let crash = |e: io::Error| Failure::crash(editor.display(), e);
    let mut caches = Vec::new();
    for entry in fs::read_dir(editor).map_err(crash)? {
        let entry = entry.map_err(crash)?;
        if is_file_cache(&entry.file_name().to_string_lossy()) {
            caches.push(entry.path());
        }
    }
    Ok(caches)
}

/// `filesystem_cache10` in Godot 4.7; the number is the format's version.
fn is_file_cache(name: &str) -> bool {
    name.strip_prefix("filesystem_cache")
        .is_some_and(|version| {
            !version.is_empty() && version.bytes().all(|byte| byte.is_ascii_digit())
        })
}
