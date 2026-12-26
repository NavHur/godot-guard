//! Writing a formatted script back.

use std::fs::{self, Metadata};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, fchown};
use std::path::Path;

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
    keep_owner(replacement.as_file(), &given);
    // After the owner: changing that can clear mode bits.
    replacement.as_file().set_permissions(given.permissions())?;
    // Some file systems report a full disk only here.
    replacement.as_file().sync_all()?;
    replacement.persist(&target)?;
    Ok(())
}

/// Give `file` the owner and group in `given`, so that root formatting a user's project leaves it theirs.
/// Another user may not, and then the script becomes the file of whoever formatted it.
fn keep_owner(file: &fs::File, given: &Metadata) {
    let _ = fchown(file, Some(given.uid()), Some(given.gid()));
}
