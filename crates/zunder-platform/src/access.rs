//! Installation integrity and private staging are separate checks.
//! Use the returned absolute directory for all subsequent operations.
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as os;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

fn require(ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

/// Resolve aliases once and reject untrusted owners or replacement rights.
pub fn installation(path: &Path) -> io::Result<PathBuf> {
    let dir = path.canonicalize()?;
    for (depth, entry) in dir.ancestors().enumerate() {
        os::directory(entry, depth == 0)?;
    }
    Ok(dir)
}

/// Open an existing, single-link regular file in a checked directory.
pub fn open_file(path: &Path) -> io::Result<File> {
    os::open_file(path, false)
}

/// Open or create a persistent single-link file in a checked directory.
/// The caller acquires and holds the installation lock on this handle.
pub fn open_lock(path: &Path) -> io::Result<File> {
    os::open_file(path, true)
}

/// Create one new private child under a checked directory. Never repair or
/// reuse an existing entry. Check the result before the first sensitive write.
pub fn create_private(path: &Path) -> io::Result<()> {
    os::create_private(path)?;
    check_private(path)
}

/// Revalidate a staging or recovery directory under a checked parent.
pub fn check_private(path: &Path) -> io::Result<()> {
    os::check_private(path)
}

#[cfg(windows)]
pub(crate) fn wide(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
    if name.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    name.push(0);
    Ok(name)
}
