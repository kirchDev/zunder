use std::{
    fs::{File, TryLockError},
    io::{self, Error, ErrorKind},
    path::Path,
};

fn lock(file: File, shared: bool) -> io::Result<File> {
    let result = if shared {
        file.try_lock_shared()
    } else {
        file.try_lock()
    };
    result.map_err(|e| match e {
        TryLockError::WouldBlock => {
            Error::other("busy: another command holds the destination lock")
        }
        TryLockError::Error(e) => e,
    })?;
    Ok(file)
}

// A directory lock survives publication by rename. Until the directory exists,
// contenders also check the writer's reservation beside the destination.
pub fn existing(root: &Path, shared: bool) -> io::Result<File> {
    match File::open(root) {
        Ok(file) if file.metadata()?.is_dir() => lock(file, shared),
        Ok(_) => Err(Error::other("expected a project directory")),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if let Some(name) = root.file_name().and_then(|n| n.to_str()) {
                let reservation = root.with_file_name(format!(".{name}.zunder-new.lock"));
                if let Ok(file) = File::open(reservation) {
                    lock(file, true)?;
                }
            }
            Err(e)
        }
        Err(e) => Err(e),
    }
}

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn create(
    root: &Path,
    name: &str,
    init: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    use rustix::fs::{CWD, OFlags, RenameFlags, renameat_with};
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if root.symlink_metadata().is_ok() {
        let _lock = existing(root, false)?;
        return Err(Error::other("destination already exists"));
    }
    let parent = root
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let reservation = parent.join(format!(".{name}.zunder-new.lock"));
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(&reservation)?;
    let _reservation = lock(file, false)?;
    let stage = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .prefix(".zunder-")
        .tempdir_in(parent)?;
    let directory = lock(File::open(stage.path())?, false)?;
    init(stage.path())?;
    directory.sync_all()?;
    renameat_with(CWD, stage.path(), CWD, root, RenameFlags::NOREPLACE)?;
    let _ = stage.keep();
    File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
pub fn create(_: &Path, _: &str, _: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    Err(Error::other(
        "atomic project creation requires Linux or macOS",
    ))
}
