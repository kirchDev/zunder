use super::require;
use rustix::{fs::OFlags, process::geteuid};
use std::{
    fs::{self, DirBuilder, File},
    io,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
};

fn trusted(owner: u32) -> bool {
    owner == 0 || owner == geteuid().as_raw()
}

pub(super) fn directory(path: &Path, leaf: bool) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    let sticky = !leaf && meta.mode() & 0o1000 != 0;
    require(meta.is_dir() && trusted(meta.uid()) && (sticky || meta.mode() & 0o022 == 0))
}

pub(super) fn open_file(path: &Path, lock: bool) -> io::Result<File> {
    match fs::symlink_metadata(path) {
        Ok(meta) => require(meta.is_file())?,
        Err(error) if lock && error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    let file = File::options()
        .read(true)
        .write(lock)
        .create(lock)
        .truncate(false)
        .mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let meta = fs::symlink_metadata(path)?;
    let opened = file.metadata()?;
    require(
        opened.is_file()
            && opened.dev() == meta.dev()
            && opened.ino() == meta.ino()
            && opened.nlink() == 1
            && trusted(opened.uid())
            && opened.mode() & 0o7022 == 0,
    )?;
    Ok(file)
}

pub(super) fn create_private(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)
}

pub(super) fn check_private(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    require(meta.is_dir() && meta.uid() == geteuid().as_raw() && meta.mode() & 0o777 == 0o700)
}

#[test]
fn rejects_another_owner_even_without_write_bits() {
    assert!(!trusted(if geteuid().as_raw() == 1 { 2 } else { 1 }));
    assert!(trusted(0));
}

pub(super) fn file_exposed(file: &File) -> io::Result<bool> {
    Ok(file.metadata()?.mode() & 0o022 != 0)
}

pub(super) fn dir_exposed(path: &Path) -> io::Result<bool> {
    Ok(path.metadata()?.mode() & 0o022 != 0)
}
