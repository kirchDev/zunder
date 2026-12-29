//! Owned subprocesses and scheduled runs.
#![forbid(unsafe_code)]

use std::{
    env,
    ffi::OsStr,
    io::{self, Seek, Write},
    path::Path,
    process::{Command, Output},
    time::{Duration, Instant},
};

/// An explicitly chosen executable. Arguments are always literal.
pub struct Program<'a> {
    pub path: &'a Path,
    pub args: &'a [&'a OsStr],
    pub allow_env: &'a [&'a str],
}

#[derive(Debug)]
pub enum Failure {
    Setup(io::Error),
    Spawn(io::Error),
    Timeout,
    Cancelled,
    Capture(io::Error),
    Cleanup(io::Error),
}

#[cfg(unix)]
mod mcp {
    use super::Failure;
    use std::{
        fs::{File, TryLockError},
        io,
        os::{fd::AsFd, unix::fs::MetadataExt},
        sync::Mutex,
    };

    // Duplicates of the handler's stdin share a single flock. Only the last
    // concurrent Program may release it, after finishing its own group.
    static ACTIVE: Mutex<usize> = Mutex::new(0);

    pub(super) struct Call(File);

    impl Call {
        pub(super) fn enter() -> Result<Option<Self>, Failure> {
            let Some(id) = std::env::var_os("_ZUNDER_MCP_PROGRAMS") else {
                return Ok(None);
            };
            let fd = io::stdin()
                .as_fd()
                .try_clone_to_owned()
                .map_err(Failure::Setup)?;
            let file = File::from(fd);
            let meta = file.metadata().map_err(Failure::Setup)?;
            if !meta.is_file()
                || meta.nlink() != 0
                || id != format!("{}:{}", meta.dev(), meta.ino()).as_str()
            {
                return Ok(None);
            }
            let mut active = ACTIVE.lock().unwrap();
            if *active == 0 {
                file.try_lock_shared().map_err(|err| match err {
                    TryLockError::WouldBlock => Failure::Cancelled,
                    TryLockError::Error(err) => Failure::Setup(err),
                })?;
            }
            *active += 1;
            Ok(Some(Self(file)))
        }

        pub(super) fn check(&self) -> Result<(), Failure> {
            if self.0.metadata().map_err(Failure::Setup)?.len() == 0 {
                return Err(Failure::Cancelled);
            }
            Ok(())
        }
    }

    impl Drop for Call {
        fn drop(&mut self) {
            let mut active = ACTIVE.lock().unwrap();
            *active -= 1;
            if *active == 0 {
                let _ = self.0.unlock();
            }
        }
    }
}

impl Program<'_> {
    /// Run an absolute program and collect up to 1 MiB per stream. Check the
    /// caller's interrupt or cancellation source until both streams reach EOF.
    /// A nonzero exit is still an Output. Stopping cannot undo external effects.
    pub fn run(
        &self,
        input: &[u8],
        deadline: Instant,
        cancelled: impl Fn() -> bool,
    ) -> Result<Output, Failure> {
        #[cfg(unix)]
        let call = mcp::Call::enter()?;
        let check = || {
            #[cfg(unix)]
            if let Some(call) = &call {
                call.check()?;
            }
            if cancelled() {
                Err(Failure::Cancelled)
            } else if Instant::now() >= deadline {
                Err(Failure::Timeout)
            } else {
                Ok(())
            }
        };
        check()?;
        if !self.path.is_absolute()
            || self
                .allow_env
                .iter()
                .any(|key| key.is_empty() || key.contains(['=', '\0']))
        {
            return Err(Failure::Setup(io::ErrorKind::InvalidInput.into()));
        }
        // Windows passes batch files through cmd.exe even without an explicit shell.
        #[cfg(windows)]
        if !self
            .path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err(Failure::Setup(io::ErrorKind::InvalidInput.into()));
        }
        let mut command = Command::new(self.path);
        command.args(self.args).env_clear();
        for key in self.allow_env {
            if let Some(value) = env::var_os(key) {
                command.env(key, value);
            }
        }
        // A child that never reads stdin must not block delivery or output collection.
        let mut stdin = tempfile::tempfile().map_err(Failure::Setup)?;
        for chunk in input.chunks(16384) {
            check()?;
            stdin.write_all(chunk).map_err(Failure::Setup)?;
        }
        stdin.rewind().map_err(Failure::Setup)?;
        let (mut stdout, out) = io::pipe().map_err(Failure::Setup)?;
        let (mut stderr, err) = io::pipe().map_err(Failure::Setup)?;
        command.stdin(stdin).stdout(out).stderr(err);
        check()?;
        let mut child = zunder_platform::OwnedChild::spawn(&mut command).map_err(Failure::Spawn)?;
        drop(command);
        let mut data = Vec::new();
        let mut errors = Vec::new();
        let capture = (|| loop {
            check()?;
            let mut progress = false;
            let out_done =
                drain(&mut stdout, &mut data, &mut progress).map_err(Failure::Capture)?;
            let err_done =
                drain(&mut stderr, &mut errors, &mut progress).map_err(Failure::Capture)?;
            if out_done && err_done && child.exited().map_err(Failure::Capture)? {
                return check();
            }
            if !progress {
                std::thread::sleep(
                    Duration::from_millis(2)
                        .min(deadline.saturating_duration_since(Instant::now())),
                );
            }
        })();
        let status = child.finish().map_err(Failure::Cleanup)?;
        capture?;
        Ok(Output {
            status,
            stdout: data,
            stderr: errors,
        })
    }
}

fn drain(pipe: &mut io::PipeReader, bytes: &mut Vec<u8>, progress: &mut bool) -> io::Result<bool> {
    let mut buffer = [0; 16384];
    match zunder_platform::read_available(pipe, &mut buffer)? {
        Some(0) => return Ok(true),
        Some(n) if bytes.len() + n > 1 << 20 => return Err(io::ErrorKind::FileTooLarge.into()),
        Some(n) => {
            bytes.extend_from_slice(&buffer[..n]);
            *progress = true;
        }
        None => (),
    }
    Ok(false)
}

mod run;
pub use run::*;
