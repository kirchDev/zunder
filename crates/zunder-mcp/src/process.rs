use crate::Effect;
use std::{
    ffi::OsString,
    fs::File,
    io::{self, Read, Seek},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

pub(crate) const MAX_READ_OUTPUT: u64 = 32 << 20;

#[derive(Debug)]
pub(crate) struct Output {
    pub code: Option<i32>,
    pub stdout: io::Take<File>,
    pub stderr: io::Take<File>,
}

pub(crate) struct Process {
    child: zunder_platform::OwnedChild,
    effect: Effect,
    #[cfg(unix)]
    programs: File,
    stdout: File,
    stderr: File,
}

impl Process {
    pub fn spawn(
        args: &[OsString],
        env: &[(OsString, Option<OsString>)],
        effect: Effect,
    ) -> io::Result<Self> {
        // Files cannot fill a pipe while the parent waits. An inherited
        // descriptor in a background process cannot hold a reader open.
        let stdout = tempfile::tempfile()?;
        let stderr = tempfile::tempfile()?;
        let mut command = Command::new(std::env::current_exe()?);
        for (key, value) in env {
            if let Some(value) = value {
                command.env(key, value);
            } else {
                command.env_remove(key);
            }
        }
        command
            .args(args)
            .stdout(stdout.try_clone()?)
            .stderr(stderr.try_clone()?);
        #[cfg(windows)]
        let child = {
            command.stdin(std::process::Stdio::null());
            // Only local reads may be cut short. An interrupted clone, for
            // example, could leave a checkout that has not passed its checks.
            zunder_platform::OwnedChild::spawn_hidden(&mut command, effect == Effect::Local)?
        };
        #[cfg(unix)]
        let programs = {
            use std::os::unix::fs::MetadataExt;
            // Keep stdin at EOF. Independent opens give the server and handler
            // separate locks on one anonymous file, with no path to reopen.
            let file = tempfile::NamedTempFile::new()?;
            let mut input = file.reopen()?;
            let (control, path) = file.into_parts();
            path.close()?;
            control.set_len(1)?;
            input.seek(io::SeekFrom::End(0))?;
            let id = control.metadata()?;
            command
                .stdin(input)
                .env("_ZUNDER_MCP_PROGRAMS", format!("{}:{}", id.dev(), id.ino()));
            control
        };
        #[cfg(unix)]
        let child = zunder_platform::OwnedChild::spawn(&mut command)?;
        Ok(Self {
            child,
            effect,
            #[cfg(unix)]
            programs,
            stdout,
            stderr,
        })
    }

    pub fn finish(self, cancelled: &AtomicBool) -> io::Result<Output> {
        let start = std::time::Instant::now();
        self.wait(cancelled, || start.elapsed())
    }

    fn wait(
        mut self,
        cancelled: &AtomicBool,
        mut elapsed: impl FnMut() -> Duration,
    ) -> io::Result<Output> {
        let change = matches!(self.effect, Effect::Change { .. });
        let limit = Duration::from_secs(if change { 3600 } else { 300 });
        let mut child = self.child;
        let result: io::Result<u64> = (|| loop {
            let exited = child.exited()?;
            let stdout_len = self.stdout.metadata()?.len();
            if !change && stdout_len.saturating_add(self.stderr.metadata()?.len()) > MAX_READ_OUTPUT
            {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            if exited {
                return Ok(stdout_len);
            }
            if self.effect == Effect::Local && cancelled.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let now = elapsed();
            if now >= limit {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep((limit - now).min(Duration::from_millis(10)));
        })();
        #[cfg(unix)]
        let drained = stop_programs(self.programs);
        let status = child.finish()?;
        #[cfg(unix)]
        drained?;
        let length = result?;
        self.stdout.rewind()?;
        self.stderr.rewind()?;
        Ok(Output {
            code: status.code(),
            stdout: self.stdout.take(length),
            stderr: self.stderr.take(MAX_READ_OUTPUT),
        })
    }
}

// Unix groups cannot nest like Windows jobs. Signal cancellation before
// taking the exclusive lock so active programs can tear down their groups.
#[cfg(unix)]
fn stop_programs(file: File) -> io::Result<()> {
    file.set_len(0)?;
    let start = std::time::Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::Error(err)) => return Err(err),
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() >= Duration::from_secs(1) => {
                return Err(io::ErrorKind::TimedOut.into());
            }
            Err(std::fs::TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(2)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "blocking child fixture started only by the deadline test"]
    fn waiting_child() {
        thread::sleep(Duration::from_secs(10));
    }

    #[test]
    fn deadlines_stop_owned_children_at_the_boundary() {
        let change = Effect::Change {
            destructive: false,
            idempotent: false,
            open_world: false,
        };
        for (effect, seconds) in [(Effect::Local, 300), (Effect::Remote, 300), (change, 3600)] {
            let child = Process::spawn(
                &[
                    "--ignored".into(),
                    "--exact".into(),
                    "process::tests::waiting_child".into(),
                ],
                &[],
                effect,
            )
            .unwrap();
            let end = Duration::from_secs(seconds);
            let mut ticks = [end - Duration::from_nanos(1), end].into_iter();
            let error = child
                .wait(&AtomicBool::new(false), || {
                    ticks.next().expect("deadline passed")
                })
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
            assert!(ticks.next().is_none(), "stopped before deadline");
        }
    }

    #[test]
    fn spawn_failure_is_not_an_empty_report() {
        assert!(Process::spawn(&["nul\0argument".into()], &[], Effect::Local).is_err());
    }
}
