use std::{
    io::{self, PipeReader, Read},
    process::{Child, Command, ExitStatus},
};

#[cfg(windows)]
mod windows;

/// Own a fresh process group or job, including descendants that inherit it.
/// The caller must not install a competing child reaper.
pub struct OwnedChild {
    child: Child,
    #[cfg(windows)]
    job: windows::Job,
    finished: bool,
}

impl OwnedChild {
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        let child = {
            use std::os::unix::process::CommandExt;
            command.process_group(0).spawn()?
        };
        #[cfg(windows)]
        let (child, job) = windows::Job::spawn(command)?;
        Ok(Self {
            child,
            #[cfg(windows)]
            job,
            finished: false,
        })
    }

    /// Run a Windows console command without opening a window. Redirect its
    /// three streams first. The parent's standard handles become non-inheritable
    /// so a continuing child cannot keep the parent's protocol pipes open.
    ///
    /// Set `end_with_parent` for work that is safe to interrupt if the parent
    /// is killed. In both modes `finish` and `Drop` still stop the entire job.
    #[cfg(windows)]
    pub fn spawn_hidden(command: &mut Command, end_with_parent: bool) -> io::Result<Self> {
        let (child, job) = windows::Job::spawn_hidden(command, end_with_parent)?;
        Ok(Self {
            child,
            job,
            finished: false,
        })
    }

    pub fn exited(&mut self) -> io::Result<bool> {
        #[cfg(unix)]
        {
            use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
            // A waitable leader pins the group ID until the last signal.
            let flags = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
            Ok(waitid(WaitId::Pid(Pid::from_child(&self.child)), flags)?.is_some())
        }
        #[cfg(windows)]
        {
            Ok(self.child.try_wait()?.is_some())
        }
    }

    /// Stop the entire group and reap the leader even on a successful exit.
    pub fn finish(mut self) -> io::Result<ExitStatus> {
        self.stop()
    }

    fn stop(&mut self) -> io::Result<ExitStatus> {
        self.finished = true;
        #[cfg(unix)]
        let stopped = {
            use rustix::process::{Pid, Signal, kill_process_group};
            match kill_process_group(Pid::from_child(&self.child), Signal::KILL) {
                Err(rustix::io::Errno::SRCH) => Ok(()),
                result => result,
            }
        };
        #[cfg(windows)]
        let stopped = self.job.terminate();
        if stopped.is_err() {
            self.child.kill()?;
        }
        let status = self.child.wait()?;
        #[cfg(target_os = "macos")]
        let stopped = macos_group_result(stopped, || {
            use rustix::process::{Pid, test_kill_process_group};
            test_kill_process_group(Pid::from_child(&self.child))
        });
        stopped?;
        Ok(status)
    }
}

// XNU killpg1 skips zombies, so even the waitable leader alone can mean
// EPERM. After reaping, signal 0 can prove the group is gone. It delivers
// nothing, even if the group ID has already been reused.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn macos_group_result(
    stopped: rustix::io::Result<()>,
    probe: impl FnOnce() -> rustix::io::Result<()>,
) -> rustix::io::Result<()> {
    use rustix::io::Errno;
    match stopped {
        Err(Errno::PERM) if probe() == Err(Errno::SRCH) => Ok(()),
        result => result,
    }
}

#[cfg(unix)]
#[test]
fn macos_preserves_denial_unless_the_group_is_gone() {
    use rustix::io::Errno;
    let denied = Err(Errno::PERM);
    for evidence in [Ok(()), Err(Errno::PERM), Err(Errno::INTR)] {
        assert_eq!(macos_group_result(denied, || evidence), denied);
    }
    macos_group_result(denied, || Err(Errno::SRCH)).unwrap();
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.stop();
        }
    }
}

/// One bounded read from an exclusively owned pipe. None means it would block.
pub fn read_available(pipe: &mut PipeReader, buffer: &mut [u8]) -> io::Result<Option<usize>> {
    #[cfg(unix)]
    {
        use rustix::event::{PollFd, PollFlags, poll};
        let mut fds = [PollFd::new(&*pipe, PollFlags::IN)];
        if poll(&mut fds, Some(&Default::default()))? == 0 {
            return Ok(None);
        }
    }
    #[cfg(windows)]
    let buffer = match windows::available(pipe)? {
        None => return Ok(None),
        Some(0) => return Ok(Some(0)),
        Some(n) => {
            let len = n.min(buffer.len());
            &mut buffer[..len]
        }
    };
    pipe.read(buffer).map(Some)
}

/// Collect the foreground command's output. Unlike `OwnedChild`, a hook is
/// allowed to start background tasks. Snapshot the pending bytes at exit so
/// a descendant holding or writing to either pipe cannot delay the caller.
/// Exceeding the stdout limit kills the foreground child. The returned bytes
/// include the overflow, so callers can distinguish it from a normal exit.
pub fn collect(command: &mut Command, limit: usize) -> io::Result<std::process::Output> {
    use std::{
        process::{Output, Stdio},
        time::Duration,
    };

    fn drain(pipe: &mut PipeReader, bytes: &mut Vec<u8>) -> io::Result<usize> {
        #[cfg(unix)]
        let n = rustix::io::ioctl_fionread(&*pipe)?;
        #[cfg(windows)]
        let n = windows::available(pipe)?.unwrap_or(0) as u64;
        pipe.take(n).read_to_end(bytes)
    }

    let (mut out, out_writer) = io::pipe()?;
    let (mut err, err_writer) = io::pipe()?;
    let result = command
        .stdin(Stdio::null())
        .stdout(out_writer)
        .stderr(err_writer)
        .spawn();
    // Command retains the supplied writers after spawn, even on failure.
    command.stdout(Stdio::inherit()).stderr(Stdio::inherit());
    let mut child = result?;
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let result = (|| loop {
        let status = child.try_wait()?;
        let n = drain(&mut out, &mut stdout)? + drain(&mut err, &mut stderr)?;
        if let Some(status) = status {
            return Ok(Output {
                status,
                stdout,
                stderr,
            });
        }
        if stdout.len() > limit {
            child.kill()?;
            return Ok(Output {
                status: child.wait()?,
                stdout,
                stderr,
            });
        }
        if n == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
