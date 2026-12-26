//! Writing a formatted script back.

use std::fs::{self, Metadata, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
use std::path::Path;

use tempfile::{NamedTempFile, TempDir};

use crate::access_acl::{copy_access_acl, remove_acls};

/// Replace the script at `path` by renaming a file from a private directory over it: a failed write keeps the old text.
/// `left_behind` gets the error if that directory, which it names, cannot be removed. The result is still the write's.
pub(crate) fn replace_file(
    path: &Path,
    text: &str,
    left_behind: impl FnOnce(io::Error),
) -> io::Result<()> {
    // A rename would replace a symbolic link, so replace the file it names.
    let target = fs::canonicalize(path)?;
    let directory = target.parent().expect("a file is in a directory");
    // One descriptor, so that the metadata and the ACL come from the same file.
    let source = fs::File::open(&target)?;
    let given = source.metadata()?;
    let staging = staging_directory(directory)?;
    let written = write_through(staging.path(), &source, &given, &target, text);
    if let Err(error) = remove_staging(staging) {
        left_behind(error);
    }
    written
}

/// Write `text` to a file in `staging`, give it what `source` has, and rename it to `target`.
fn write_through(
    staging: &Path,
    source: &fs::File,
    given: &Metadata,
    target: &Path,
    text: &str,
) -> io::Result<()> {
    make_private(staging)?;
    let mut replacement = NamedTempFile::new_in(staging)?;
    replacement.write_all(text.as_bytes())?;
    keep_owner(replacement.as_file(), given)?;
    // After the owner: changing that can clear mode bits.
    replacement.as_file().set_permissions(given.permissions())?;
    // Last: on Linux the mode's group bits are the ACL's mask, so a mode set later would overwrite it.
    copy_access_acl(source, replacement.as_file())?;
    // Some file systems report a full disk only here.
    replacement.as_file().sync_all()?;
    replacement.persist(target)?;
    Ok(())
}

/// A new directory in `parent`, to be made private before a file goes in it.
fn staging_directory(parent: &Path) -> io::Result<TempDir> {
    // Hidden, so that no scan reads a script left in it by a kill.
    tempfile::Builder::new()
        .prefix(".gdformat-")
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(parent)
}

/// Let only its owner enter `directory`, and have it pass no ACL on. A file created straight beside the script
/// would inherit that directory's ACL, which on macOS grants access whatever the file's mode says.
fn make_private(directory: &Path) -> io::Result<()> {
    // A default ACL or umask can strip the owner's search permission at creation.
    fs::set_permissions(directory, Permissions::from_mode(0o700))?;
    remove_acls(&fs::File::open(directory)?)
}

/// Remove `staging`, which is empty unless removing the replacement failed.
fn remove_staging(staging: TempDir) -> io::Result<()> {
    // `remove_dir` needs no permission on the directory itself; `close` retries, with what is in it.
    fs::remove_dir(staging.path()).or_else(|_| staging.close())
}

/// Give `file` the owner and group in `given`, so that root formatting a user's project leaves it theirs.
/// A user who may not gets an error, so that the script is kept and not handed to another owner or group.
fn keep_owner(file: &fs::File, given: &Metadata) -> io::Result<()> {
    fchown(file, Some(given.uid()), Some(given.gid()))
}
