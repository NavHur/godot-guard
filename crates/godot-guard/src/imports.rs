//! What a failed import leaves in the project. Godot prints an error once: it marks an asset it could not
//! import `valid=false` and skips it from then on, even after the file is fixed, and reads a scene again
//! only when the scene changes.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::Path;

use crate::error::{Failure, Result};
use crate::selection::{enters, relative_posix};

const FAILED: &str = "valid=false";

/// Files that make Godot skip the directory that holds them, below the project's root.
const SKIPPED_BY: [&str; 2] = [".gdignore", "project.godot"];

/// The root-relative assets Godot could not import, sorted.
/// ceiling: it does not enter a symlinked directory, which Godot does.
pub fn failed(root: &Path) -> Result<Vec<String>> {
    let mut found = Vec::new();
    collect_failed(root, root, &mut found).map_err(|e| Failure::crash(root.display(), e))?;
    found.sort();
    Ok(found)
}

fn collect_failed(root: &Path, directory: &Path, found: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            let skipped = SKIPPED_BY.iter().any(|marker| path.join(marker).exists());
            if enters(&entry, &entry.file_name().to_string_lossy()) && !skipped {
                collect_failed(root, &path, found)?;
            }
        } else if path.extension() == Some(OsStr::new("import")) {
            let asset = path.with_extension("");
            if asset.is_file() && is_marked_failed(&path)? {
                found.push(relative_posix(root, &asset));
            }
        }
    }
    Ok(())
}

fn is_marked_failed(settings: &Path) -> io::Result<bool> {
    let text = fs::read(settings)?;
    Ok(String::from_utf8_lossy(&text)
        .lines()
        .any(|line| line == FAILED))
}

/// Delete Godot's record of the files it has read, so that the next import reads every scene again.
pub fn forget_read_files(root: &Path) -> Result<()> {
    let editor = root.join(".godot/editor");
    let entries = match fs::read_dir(&editor) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries.map_err(|e| Failure::crash(editor.display(), e))?,
    };
    for entry in entries {
        let path = entry
            .map_err(|e| Failure::crash(editor.display(), e))?
            .path();
        if is_file_cache(path.file_name()) {
            fs::remove_file(&path).map_err(|e| Failure::crash(path.display(), e))?;
        }
    }
    Ok(())
}

/// `filesystem_cache10` in Godot 4.7; the number is the format's version.
fn is_file_cache(name: Option<&OsStr>) -> bool {
    name.is_some_and(|name| name.to_string_lossy().starts_with("filesystem_cache"))
}
