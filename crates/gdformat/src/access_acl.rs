//! Keeping a script's access ACL on the file that replaces it. The mode alone does not say who may read a file
//! with an ACL: on Linux its group bits are the ACL's mask, which can allow more than the owning group has.

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::CStr;
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;
    use std::ptr;

    const NAME: &CStr = c"system.posix_acl_access";

    /// Give `to` the access ACL of `from`. If `from` has none, remove the one that `to` got from its directory.
    /// On a file system without ACLs there is nothing to do.
    pub(crate) fn copy_access_acl(from: &File, to: &File) -> io::Result<()> {
        // SAFETY: the name ends in NUL, and a size of zero only asks how long the value is.
        let size = unsafe { libc::fgetxattr(from.as_raw_fd(), NAME.as_ptr(), ptr::null_mut(), 0) };
        let Ok(size) = usize::try_from(size) else {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() {
                Some(libc::EOPNOTSUPP) => Ok(()),
                Some(libc::ENODATA) => clear_inherited_acl(to),
                _ => Err(error),
            };
        };
        copy_acl_value(from, to, size)
    }

    fn clear_inherited_acl(to: &File) -> io::Result<()> {
        // SAFETY: the name ends in NUL.
        if unsafe { libc::fremovexattr(to.as_raw_fd(), NAME.as_ptr()) } == 0 {
            return Ok(());
        }
        match io::Error::last_os_error() {
            error if error.raw_os_error() == Some(libc::ENODATA) => Ok(()),
            error => Err(error),
        }
    }

    fn copy_acl_value(from: &File, to: &File, size: usize) -> io::Result<()> {
        let (from, to) = (from.as_raw_fd(), to.as_raw_fd());
        let mut acl = vec![0_u8; size];
        // SAFETY: the buffer is as long as the size passed with it.
        let size =
            unsafe { libc::fgetxattr(from, NAME.as_ptr(), acl.as_mut_ptr().cast(), acl.len()) };
        let size = usize::try_from(size).map_err(|_| io::Error::last_os_error())?;
        // SAFETY: the first `size` bytes of the buffer hold the value.
        match unsafe { libc::fsetxattr(to, NAME.as_ptr(), acl.as_ptr().cast(), size, 0) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) use linux::copy_access_acl;

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{c_int, c_void};
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;

    // `fcopyfile` is not used: it keeps the entries that `to` inherited. `libc` lacks these, from <sys/acl.h>.
    const ACL_TYPE_EXTENDED: c_int = 0x100;
    unsafe extern "C" {
        fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
        fn acl_set_fd_np(fd: c_int, acl: *mut c_void, kind: c_int) -> c_int;
        fn acl_init(count: c_int) -> *mut c_void;
        fn acl_free(object: *mut c_void) -> c_int;
    }

    /// Give `to` the access ACL of `from`. If `from` has none, remove the one that `to` got from its directory.
    /// If looking up the ACL of `from` says the file system has no ACLs, there is nothing to do.
    pub(crate) fn copy_access_acl(from: &File, to: &File) -> io::Result<()> {
        let Some(acl) = source_or_empty_acl(from)? else {
            return Ok(());
        };
        // SAFETY: `acl` is a live ACL, and the descriptor is open.
        let set = match unsafe { acl_set_fd_np(to.as_raw_fd(), acl, ACL_TYPE_EXTENDED) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        };
        // SAFETY: `acl` is freed once and not used again.
        unsafe { acl_free(acl) };
        set
    }

    /// The ACL to set on the replacement, which the caller frees. `None` if the file system has no ACLs.
    fn source_or_empty_acl(from: &File) -> io::Result<Option<*mut c_void>> {
        // SAFETY: the descriptor is open for as long as `from` is borrowed.
        let acl = unsafe { acl_get_fd_np(from.as_raw_fd(), ACL_TYPE_EXTENDED) };
        if !acl.is_null() {
            return Ok(Some(acl));
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ENOTSUP) => Ok(None),
            Some(libc::ENOENT) => empty_acl().map(Some),
            _ => Err(error),
        }
    }

    /// Setting an ACL with no entries removes the one that is there.
    fn empty_acl() -> io::Result<*mut c_void> {
        // SAFETY: `acl_init` only allocates.
        let acl = unsafe { acl_init(0) };
        if acl.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(acl)
    }
}

#[cfg(target_os = "macos")]
pub(crate) use macos::copy_access_acl;

// ceiling: only the release platforms keep ACLs. Another Unix that needs them gets its own function above.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn copy_access_acl(_from: &std::fs::File, _to: &std::fs::File) -> std::io::Result<()> {
    Ok(())
}
