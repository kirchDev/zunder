use std::{
    io::{self, Error},
    path::Path,
};

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn create(
    root: &Path,
    name: &str,
    init: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    use rustix::fs::{CWD, OFlags, RenameFlags, renameat_with};
    use std::fs::File;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use zunder_reference::writer::{existing, lock};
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
