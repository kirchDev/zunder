use crate::{Failure, Program};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, TryLockError},
    io::{self, Write},
    path::Path,
    time::{Duration, Instant},
};
use zunder_term::{Level, Reporter};

#[derive(Clone, Copy)]
pub struct Target<'a> {
    /// An existing private, local directory shared by all runs of this user.
    pub user_dir: &'a Path,
    /// Stable identity supplied by the tool, independent of display names.
    pub id: &'a str,
}

#[derive(Debug)]
pub enum StartError {
    Busy,
    Lock(io::Error),
}

impl Target<'_> {
    fn acquire(self, tool: &str) -> Result<File, StartError> {
        if self.id.is_empty() || tool.is_empty() {
            return Err(StartError::Lock(io::ErrorKind::InvalidInput.into()));
        }
        let mut key = Sha256::new();
        #[cfg(unix)]
        key.update(rustix::process::geteuid().as_raw().to_le_bytes());
        key.update((tool.len() as u64).to_le_bytes());
        key.update(tool);
        key.update(self.id);
        let digest: String = key.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let path = self.user_dir.join(format!("{digest}.lock"));
        let mut options = File::options();
        #[cfg(unix)]
        {
            use rustix::fs::OFlags;
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Do not follow a reparse point or share deletion while the lock is live.
            options.custom_flags(0x00200000).share_mode(3);
        }
        let file = options
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(StartError::Lock)?;
        if !file.metadata().map_err(StartError::Lock)?.is_file() {
            return Err(StartError::Lock(io::ErrorKind::InvalidInput.into()));
        }
        file.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => StartError::Busy,
            TryLockError::Error(e) => StartError::Lock(e),
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let held = file.metadata().map_err(StartError::Lock)?;
            let named = path.symlink_metadata().map_err(StartError::Lock)?;
            if held.uid() != rustix::process::geteuid().as_raw()
                || held.nlink() != 1
                || (held.dev(), held.ino()) != (named.dev(), named.ino())
            {
                return Err(StartError::Lock(io::ErrorKind::PermissionDenied.into()));
            }
        }
        // Never unlink the file. Another owner must always lock the same inode.
        Ok(file)
    }
}

pub struct Event<'a> {
    pub name: &'a str,
    /// Only fields explicitly approved for this event by the tool.
    pub fields: &'a [(&'a str, &'a str)],
    /// Nonempty secret fragments. Matching values are replaced in full.
    pub sensitive: &'a [&'a str],
}

impl Event<'_> {
    fn payload(&self, tool: &str) -> Option<Vec<u8>> {
        const LIMIT: usize = 16 * 1024;
        let secret = |s: &str| {
            self.sensitive
                .iter()
                .any(|key| !key.is_empty() && s.contains(key))
        };
        let mut budget = LIMIT
            .checked_sub(tool.len())?
            .checked_sub(self.name.len())?;
        if secret(tool) || secret(self.name) {
            return None;
        }
        let mut fields = std::collections::BTreeMap::new();
        for &(name, value) in self.fields {
            budget = budget
                .checked_sub(name.len())?
                .checked_sub(value.len())?
                .checked_sub(1)?;
            if secret(name) {
                return None;
            }
            let safe = if secret(value) { "[redacted]" } else { value };
            if fields.insert(name, safe).is_some() {
                return None;
            }
        }
        let body =
            serde_json::json!({"schemaVersion":1,"tool":tool,"event":self.name,"fields":fields});
        let bytes = serde_json::to_vec(&body).ok()?;
        (bytes.len() <= LIMIT).then_some(bytes)
    }
}

pub enum Delivery<'a> {
    Command(Program<'a>),
    #[cfg(feature = "https")]
    Url {
        url: &'a str,
        client: &'a mut dyn zunder_update::JsonPost,
    },
}

pub struct Hook<'a> {
    pub event: &'a str,
    /// The tool must authorize this specific configuration before dispatch.
    pub authorized: bool,
    pub timeout: Duration,
    pub delivery: Delivery<'a>,
}

impl Hook<'_> {
    fn deliver(
        &mut self,
        payload: &[u8],
        cancelled: &impl Fn() -> bool,
    ) -> Result<(), &'static str> {
        let deadline = Instant::now()
            .checked_add(self.timeout)
            .ok_or("invalid hook timeout")?;
        match &mut self.delivery {
            #[cfg(feature = "https")]
            Delivery::Url { url, client } => match client.post_json(url, payload, deadline) {
                Ok(()) => Ok(()),
                Err(zunder_update::Error::Timeout) => Err("URL hook timed out"),
                Err(_) => Err("URL hook failed"),
            },
            Delivery::Command(command) => match command.run(payload, deadline, cancelled) {
                Ok(output) if output.status.success() => Ok(()),
                Err(Failure::Timeout) => Err("command hook timed out"),
                Err(Failure::Cleanup(_)) => Err("command hook cleanup failed"),
                _ => Err("command hook failed"),
            },
        }
    }
}

pub struct Run<'a, 'h> {
    pub tool: &'a str,
    pub lock: Option<Target<'a>>,
    pub offline: bool,
    pub hooks: &'a mut [Hook<'h>],
}

impl Run<'_, '_> {
    /// Hold ownership through dispatch. Hook diagnostics never replace the work result.
    pub fn execute<'a, T>(
        &mut self,
        reporter: &mut Reporter<impl Write>,
        cancelled: impl Fn() -> bool,
        work: impl FnOnce() -> (T, Event<'a>),
    ) -> Result<T, StartError> {
        let _owner = self
            .lock
            .map(|target| target.acquire(self.tool))
            .transpose()?;
        let (result, event) = work();
        if self.offline {
            return Ok(result);
        }
        let payload = std::cell::OnceCell::new();
        for hook in &mut *self.hooks {
            if !hook.authorized || hook.event != event.name {
                continue;
            }
            let delivery = payload
                .get_or_init(|| event.payload(self.tool))
                .as_deref()
                .ok_or("invalid hook payload")
                .and_then(|bytes| hook.deliver(bytes, &cancelled));
            if let Err(message) = delivery {
                let _ = reporter.log(Level::Warn, message);
            }
        }
        Ok(result)
    }
}
