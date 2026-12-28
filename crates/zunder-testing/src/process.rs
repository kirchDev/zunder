use crate::{Fault, Observation};
use rustix::{
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid},
};
use std::{
    io::{self, Read, Write},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const LIMIT: usize = 1 << 20;
pub(crate) struct Session {
    child: Child,
    group: Pid,
    started: Instant,
    timeout: Duration,
    output: Observation,
}

fn drain(pipe: &mut impl Read, bytes: &mut Vec<u8>) -> io::Result<bool> {
    let mut buffer = [0; 16384];
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => return Ok(true),
            Ok(n) if bytes.len() + n <= LIMIT => bytes.extend_from_slice(&buffer[..n]),
            Ok(_) => return Err(io::ErrorKind::FileTooLarge.into()),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) => return Err(e),
        }
    }
}

impl Session {
    pub fn spawn(cmd: &mut Command, timeout: Duration) -> Result<Self, Fault> {
        cmd.process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let started = Instant::now();
        // Another thread's fork can hold a fresh script open until exec closes inherited
        // descriptors. ETXTBSY proves the program never started.
        let child = loop {
            match cmd.spawn() {
                Ok(child) => break child,
                Err(e)
                    if e.kind() == io::ErrorKind::ExecutableFileBusy
                        && started.elapsed() < timeout.min(Duration::from_millis(100)) =>
                {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(_) => return Err(Fault::Spawn),
            }
        };
        let session = Self {
            group: Pid::from_child(&child),
            child,
            started,
            timeout,
            output: Observation::default(),
        };
        fn nonblocking(fd: &impl std::os::fd::AsFd) -> io::Result<()> {
            Ok(fcntl_setfl(fd, fcntl_getfl(fd)? | OFlags::NONBLOCK)?)
        }
        nonblocking(session.child.stdin.as_ref().unwrap())?;
        nonblocking(session.child.stdout.as_ref().unwrap())?;
        nonblocking(session.child.stderr.as_ref().unwrap())?;
        Ok(session)
    }

    fn pump(&mut self) -> Result<bool, Fault> {
        if self.started.elapsed() >= self.timeout {
            return Err(Fault::Timeout);
        }
        let stdout = drain(self.child.stdout.as_mut().unwrap(), &mut self.output.stdout)?;
        let stderr = drain(self.child.stderr.as_mut().unwrap(), &mut self.output.stderr)?;
        Ok(stdout && stderr)
    }

    pub fn send(&mut self, mut bytes: &[u8]) -> Result<(), Fault> {
        while !bytes.is_empty() {
            self.pump()?;
            match self.child.stdin.as_mut().unwrap().write(bytes) {
                Ok(0) => return Err(Fault::Capture),
                Ok(n) => bytes = &bytes[n..],
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1))
                }
                Err(_) => return Err(Fault::Capture),
            }
        }
        Ok(())
    }

    pub fn line(&mut self) -> Result<Vec<u8>, Fault> {
        loop {
            let eof = self.pump()?;
            if let Some(i) = self.output.stdout.iter().position(|b| *b == b'\n') {
                return Ok(self.output.stdout.drain(..=i).collect());
            }
            if eof {
                return Err(Fault::Protocol("missing reply"));
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn finish(mut self) -> Result<Observation, Fault> {
        drop(self.child.stdin.take());
        let flags = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        loop {
            let eof = self.pump()?;
            if eof
                && let Some(status) =
                    waitid(WaitId::Pid(self.group), flags).map_err(|_| Fault::Capture)?
            {
                self.output.status = status.exit_status().ok_or(Fault::Interrupted)?;
                return Ok(std::mem::take(&mut self.output));
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Keep the leader waitable until the group is stopped so its id cannot be reused.
        let _ = kill_process_group(self.group, Signal::KILL);
        let _ = self.child.wait();
    }
}
