//! Process ownership, pipes and installation access for Unix and Windows.

pub mod access;
pub mod replace;

use std::io;
use std::time::Instant;

#[cfg(unix)]
pub use std::os::fd::AsFd as PipeSource;
#[cfg(windows)]
pub use std::os::windows::io::AsHandle as PipeSource;

/// Read at most one byte from an exclusively held pipe before the deadline.
/// Return None for timeout, EOF or a non-pipe. Never buffer the next line.
#[cfg(unix)]
pub fn pipe_byte(pipe: &mut impl PipeSource, deadline: Instant) -> io::Result<Option<u8>> {
    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::fs::{FileType, fstat};

    let fd = pipe.as_fd();
    if !FileType::from_raw_mode(fstat(fd)?.st_mode).is_fifo() {
        return Ok(None);
    }
    let mut fds = [PollFd::new(&fd, PollFlags::IN)];
    let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
        return Ok(None);
    };
    let timeout = remaining
        .try_into()
        .map_err(|_| io::ErrorKind::InvalidInput)?;
    poll(&mut fds, Some(&timeout))?;
    if !fds[0].revents().contains(PollFlags::IN) || Instant::now() >= deadline {
        return Ok(None);
    }
    let mut byte = [0];
    Ok((rustix::io::read(fd, &mut byte)? == 1).then_some(byte[0]))
}

/// Read a single byte under the same exclusive-reader contract as on Unix.
#[cfg(windows)]
pub fn pipe_byte(pipe: &mut impl PipeSource, deadline: Instant) -> io::Result<Option<u8>> {
    use std::fs::File;
    use std::io::Read;
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;
    use std::time::Duration;
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    use windows_sys::Win32::System::Pipes::PeekNamedPipe;

    let handle = pipe.as_handle();
    // SAFETY: the input owns this handle throughout the call.
    if unsafe { GetFileType(handle.as_raw_handle()) } != FILE_TYPE_PIPE {
        return Ok(None);
    }
    while Instant::now() < deadline {
        let mut available = 0;
        // SAFETY: the handle stays borrowed, the byte count is writable and
        // the optional data and message buffers are null with zero capacity.
        let ok = unsafe {
            PeekNamedPipe(
                handle.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                &mut available,
                null_mut(),
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            return match error.kind() {
                io::ErrorKind::BrokenPipe => Ok(None),
                _ => Err(error),
            };
        }
        if available > 0 {
            let mut byte = [0];
            let mut file = File::from(handle.try_clone_to_owned()?);
            return Ok((file.read(&mut byte)? == 1).then_some(byte[0]));
        }
        std::thread::sleep(
            Duration::from_millis(5).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
    Ok(None)
}

mod child;
pub use child::{OwnedChild, collect, read_available};
