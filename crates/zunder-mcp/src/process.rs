use crate::Effect;
use std::{
    fs::File,
    io::{self, Read, Seek},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

const MAX_OUTPUT: u64 = 32 << 20;

pub(crate) struct Process {
    child: Child,
    stdout: File,
    stderr: File,
}

impl Process {
    pub fn spawn(args: &[String]) -> io::Result<Self> {
        // Files cannot fill a pipe while the parent waits. An inherited
        // descriptor in a background process cannot hold a reader open.
        let stdout = tempfile::tempfile()?;
        let stderr = tempfile::tempfile()?;
        let child = Command::new(std::env::current_exe()?)
            .args(args)
            .stdin(Stdio::null())
            .stdout(stdout.try_clone()?)
            .stderr(stderr.try_clone()?)
            .spawn()?;
        Ok(Self {
            child,
            stdout,
            stderr,
        })
    }

    pub fn finish(
        self,
        effect: Effect,
        cancelled: &AtomicBool,
    ) -> io::Result<(Option<i32>, Vec<u8>)> {
        let start = std::time::Instant::now();
        self.wait(effect, cancelled, || start.elapsed())
    }

    fn wait(
        mut self,
        effect: Effect,
        cancelled: &AtomicBool,
        mut elapsed: impl FnMut() -> Duration,
    ) -> io::Result<(Option<i32>, Vec<u8>)> {
        let change = matches!(effect, Effect::Change { .. });
        let limit = Duration::from_secs(if change { 3600 } else { 300 });
        loop {
            let status = self.child.try_wait()?;
            if !change
                && self
                    .stdout
                    .metadata()?
                    .len()
                    .saturating_add(self.stderr.metadata()?.len())
                    > MAX_OUTPUT
            {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            if let Some(status) = status {
                self.stdout.rewind()?;
                let mut bytes = Vec::new();
                (&self.stdout)
                    .take(MAX_OUTPUT + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_OUTPUT {
                    return Err(io::ErrorKind::FileTooLarge.into());
                }
                return Ok((status.code(), bytes));
            }
            if effect == Effect::Local && cancelled.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let now = elapsed();
            if now >= limit {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep((limit - now).min(Duration::from_millis(10)));
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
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
            let child = Process::spawn(&[
                "--ignored".into(),
                "--exact".into(),
                "process::tests::waiting_child".into(),
            ])
            .unwrap();
            let end = Duration::from_secs(seconds);
            let mut ticks = [end - Duration::from_nanos(1), end].into_iter();
            let error = child
                .wait(effect, &AtomicBool::new(false), || {
                    ticks.next().expect("deadline passed")
                })
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
            assert!(ticks.next().is_none(), "stopped before deadline");
        }
    }

    #[test]
    fn spawn_failure_is_not_an_empty_report() {
        assert!(Process::spawn(&["nul\0argument".into()]).is_err());
    }
}
