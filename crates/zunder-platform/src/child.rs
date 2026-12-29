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
                Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
                Err(error) => Err(io::Error::from(error)),
            }
        };
        #[cfg(windows)]
        let stopped = self.job.terminate();
        if stopped.is_err() {
            self.child.kill()?;
        }
        let status = self.child.wait()?;
        stopped.map(|()| status)
    }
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
