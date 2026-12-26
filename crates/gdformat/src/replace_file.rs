//! Writing a formatted script back.

use std::fs::{self, Metadata};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, fchown};
use std::path::Path;

use crate::access_acl::copy_access_acl;

/// Replace the text of the script at `path`. The new text is written to a temporary file beside the script and
/// renamed over it, so after a failure (a full disk, a kill) the script still holds its old text.
pub(crate) fn replace_file(path: &Path, text: &str) -> io::Result<()> {
    // A rename would replace a symbolic link, so replace the file it names.
    let target = fs::canonicalize(path)?;
    let directory = target.parent().expect("a file is in a directory");
    let given = fs::metadata(&target)?;
    // The name does not end in .gd, so no scan takes a file left by a kill for a script.
    let mut replacement = tempfile::Builder::new()
        .prefix(".gdformat-")
        .tempfile_in(directory)?;
    replacement.write_all(text.as_bytes())?;
    keep_owner(replacement.as_file(), &given)?;
    // Before the mode: until then the file is closed to all but its owner, and setting the mode first would
    // open it to the group and to whomever an inherited ACL names.
    copy_access_acl(&fs::File::open(&target)?, replacement.as_file())?;
    // After the owner: changing that can clear mode bits.
    replacement.as_file().set_permissions(given.permissions())?;
    // Some file systems report a full disk only here.
    replacement.as_file().sync_all()?;
    replacement.persist(&target)?;
    Ok(())
}

/// Give `file` the owner and group in `given`, so that root formatting a user's project leaves it theirs.
/// A user who may not gets an error, so that the script is kept and not handed to another owner or group.
fn keep_owner(file: &fs::File, given: &Metadata) -> io::Result<()> {
    fchown(file, Some(given.uid()), Some(given.gid()))
}
