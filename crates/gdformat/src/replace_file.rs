//! Writing a formatted script back.

use std::fs::{self, Metadata, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
use std::path::Path;

use tempfile::{NamedTempFile, TempDir};

use crate::access_acl::{copy_access_acl, remove_acls};

/// Replace the text of the script at `path`. The new text is written to a temporary file in a private directory
/// beside the script and renamed over it, so after a failure (a full disk, a kill) the script keeps its old text.
pub(crate) fn replace_file(path: &Path, text: &str) -> io::Result<()> {
    // A rename would replace a symbolic link, so replace the file it names.
    let target = fs::canonicalize(path)?;
    let directory = target.parent().expect("a file is in a directory");
    // One descriptor, so that the metadata and the ACL come from the same file.
    let source = fs::File::open(&target)?;
    let given = source.metadata()?;
    let staging = private_directory(directory)?;
    let mut replacement = NamedTempFile::new_in(staging.path())?;
    replacement.write_all(text.as_bytes())?;
    keep_owner(replacement.as_file(), &given)?;
    // After the owner: changing that can clear mode bits.
    replacement.as_file().set_permissions(given.permissions())?;
    // Last: on Linux the mode's group bits are the ACL's mask, so a mode set later would overwrite it.
    copy_access_acl(&source, replacement.as_file())?;
    // Some file systems report a full disk only here.
    replacement.as_file().sync_all()?;
    replacement.persist(&target)?;
    Ok(())
}

/// A new directory in `parent` that only its owner can enter and that passes no ACL on. A file created straight
/// in `parent` would inherit its ACL, which on macOS grants access whatever the file's mode says.
fn private_directory(parent: &Path) -> io::Result<TempDir> {
    // Hidden, so that no scan reads a script left in it by a kill.
    let directory = tempfile::Builder::new()
        .prefix(".gdformat-")
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(parent)?;
    // A default ACL or umask can strip the owner's search permission at creation.
    fs::set_permissions(directory.path(), Permissions::from_mode(0o700))?;
    remove_acls(&fs::File::open(directory.path())?)?;
    Ok(directory)
}

/// Give `file` the owner and group in `given`, so that root formatting a user's project leaves it theirs.
/// A user who may not gets an error, so that the script is kept and not handed to another owner or group.
fn keep_owner(file: &fs::File, given: &Metadata) -> io::Result<()> {
    fchown(file, Some(given.uid()), Some(given.gid()))
}
