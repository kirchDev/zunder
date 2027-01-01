use crate::{Client, Error, Product, Transport, Version, verify::digest};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    path::Path,
};

#[derive(Clone, Copy)]
pub struct Notice {
    pub human: bool,
    pub stdout_tty: bool,
    pub stderr_tty: bool,
    pub ci: bool,
    pub offline: bool,
    pub opt_out: bool,
}

impl Notice {
    /// Use the same gate for cached messages and detached workers. A caller
    /// may narrow the set of commands but must check before creating files.
    pub fn eligible(self) -> bool {
        self.human
            && self.stdout_tty
            && self.stderr_tty
            && !self.ci
            && !self.offline
            && !self.opt_out
    }

    /// One product-wide cooldown, including failed attempts. A clock moved
    /// backwards must not open another request slot.
    pub fn due(attempt: Option<u64>, now: u64) -> bool {
        attempt.is_none_or(|at| now.saturating_sub(at) >= 86400)
    }
}

#[derive(Debug)]
pub struct LastCheck {
    pub attempt: Option<u64>,
    pub last_valid: Option<(u64, Version)>,
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    attempt: Option<u64>,
    valid: Option<(u64, String)>,
}

impl Record {
    fn load(path: &Path) -> Result<Self, Error> {
        match File::open(path) {
            Ok(file) if file.metadata()?.len() <= crate::client::METADATA as u64 => {
                serde_json::from_reader(file.take(crate::client::METADATA as u64))
                    .map_err(|_| Error::InvalidCache)
            }
            Ok(_) => Err(Error::InvalidCache),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, path: &Path) -> Result<(), Error> {
        let dir = path.parent().unwrap();
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut file, self).map_err(|_| Error::InvalidCache)?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        Ok(())
    }

    fn checked(self) -> Result<LastCheck, Error> {
        let last_valid = match self.valid {
            Some((time, v)) => Some((time, v.parse().map_err(|_| Error::InvalidCache)?)),
            None => None,
        };
        Ok(LastCheck {
            attempt: self.attempt,
            last_valid,
        })
    }
}

impl Product {
    fn cache_key(&self) -> String {
        digest(format!("{}/{}/{}", self.repo, self.bin, self.prefix).as_bytes())
    }

    /// Offline information only. Times are Unix seconds.
    pub fn last_check(&self, user_cache: &Path) -> Result<LastCheck, Error> {
        Record::load(&user_cache.join(self.cache_key()))?.checked()
    }
}

impl<T: Transport> Client<'_, T> {
    /// Pass a private per-user cache directory, Unix seconds and the tool's
    /// resolved environment rules. Notice failure never changes command status.
    pub fn notice(
        &mut self,
        user_cache: &Path,
        now: u64,
        context: Notice,
        current: &Version,
        mut stderr: impl Write,
    ) {
        if !context.eligible() {
            return;
        }
        if let Ok(Some(newer)) = self.automatic(user_cache, now)
            && newer > *current
        {
            let _ = writeln!(stderr, "{} {newer} is available", self.product.bin);
        }
    }

    fn automatic(&mut self, dir: &Path, now: u64) -> Result<Option<Version>, Error> {
        let path = dir.join(self.product.cache_key());
        let _lock = crate::exclusive(&path.with_extension("lock"))?;
        let mut record = Record::load(&path)?;
        if let Some(at) = record.attempt
            && !Notice::due(Some(at), now)
        {
            return Ok(record
                .checked()?
                .last_valid
                .filter(|(time, _)| *time == at && now >= at)
                .map(|(_, v)| v));
        }
        // Persist before the request. A crash consumes the interval without
        // ever promoting a previous result to the current attempt.
        let previous = record.attempt.replace(now);
        record.save(&path)?;
        match self.latest() {
            Ok(version) => {
                record.valid = Some((now, version.to_string()));
                record.save(&path)?;
                Ok(Some(version))
            }
            Err(Error::NotStarted) => {
                record.attempt = previous;
                record.save(&path)?;
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}
