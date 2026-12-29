//! Same-filesystem moves for a caller holding the installation lock.
//! The caller owns staging, verification, rollback and the durable journal.
use std::{io, path::Path};

/// Publish a closed stage. On Unix this atomically replaces the old image.
/// On Windows first move the running image aside with the same operation.
/// Neither Windows move can overwrite an entry or copy across volumes.
pub fn image(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(unix)]
    return std::fs::rename(from, to);
    #[cfg(windows)]
    return move_entry(from, to, 0);
}

/// Replace a non-running receipt, preserving atomic rename on Unix.
pub fn receipt(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(unix)]
    return std::fs::rename(from, to);
    #[cfg(windows)]
    return move_entry(
        from,
        to,
        windows_sys::Win32::Storage::FileSystem::MOVEFILE_REPLACE_EXISTING,
    );
}

#[cfg(windows)]
fn move_entry(from: &Path, to: &Path, flags: u32) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let from = crate::access::wide(from)?;
    let to = crate::access::wide(to)?;
    // SAFETY: the two terminated UTF-16 buffers live through the synchronous move.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags | MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
