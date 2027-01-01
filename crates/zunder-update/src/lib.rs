//! Release lookup and verified standalone updates for kirchDev tools.
#![forbid(unsafe_code)]

use std::io;
pub use zunder_version::{BuildIdentity, Version};

mod client;
mod install;
mod notice;
#[cfg(any(unix, windows))]
mod transaction;
mod update;
mod verify;

pub use client::{Client, JsonPost, Response, Transport};
pub use install::{Installation, Kind, Ownership};
pub use notice::{LastCheck, Notice};
pub use update::Update;
pub use verify::{AssetError, ReleaseError, SignedRelease, Verified, verify_asset};

#[derive(Debug)]
pub enum Error {
    InvalidIdentity,
    Ownership,
    RepairRequired(std::path::PathBuf),
    /// A failed publication changed the live pair and restored it under lock.
    RolledBack(Box<Error>),
    Untrusted,
    Unsupported,
    Busy,
    InvalidCache,
    Signature(String),
    Checksum,
    Archive,
    /// The transport can prove that no request started.
    NotStarted,
    Transport,
    Timeout,
    TooLarge,
    Truncated,
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Names supplied by the tool, independently of any release response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Product {
    repo: String,
    bin: String,
    target: String,
    prefix: String,
}

impl Product {
    pub fn new(repo: &str, bin: &str, target: &str, prefix: &str) -> Result<Self, Error> {
        fn valid(s: &str) -> bool {
            s.len() <= 128
                && s.starts_with(|c: char| c.is_ascii_alphanumeric())
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        }
        let (owner, name) = repo.split_once('/').ok_or(Error::InvalidIdentity)?;
        if ![owner, name, bin, target].into_iter().all(valid)
            || !(prefix.is_empty() || valid(prefix))
        {
            return Err(Error::InvalidIdentity);
        }
        Ok(Self {
            repo: repo.into(),
            bin: bin.into(),
            target: target.into(),
            prefix: prefix.into(),
        })
    }
}

struct Exclusive(std::fs::File);

impl Drop for Exclusive {
    fn drop(&mut self) {
        // A concurrent fork can keep a copy open until exec. Release the
        // lock at the end of our operation even if that copy outlives it.
        let _ = self.0.unlock();
    }
}

fn exclusive(path: &std::path::Path) -> Result<Exclusive, Error> {
    use std::fs::File;
    let mut options = File::options();
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    let file = options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(Error::InvalidIdentity);
    }
    try_exclusive(file)
}

fn try_exclusive(file: std::fs::File) -> Result<Exclusive, Error> {
    use std::fs::TryLockError;
    file.try_lock().map_err(|e| match e {
        TryLockError::WouldBlock => Error::Busy,
        TryLockError::Error(e) => Error::Io(e),
    })?;
    Ok(Exclusive(file))
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidIdentity => "invalid product or release identity",
            Self::Ownership => "cannot confirm standalone installation ownership",
            Self::RolledBack(error) => return write!(f, "previous installation restored after update failed ({error})"),
            Self::RepairRequired(dir) => {
                return write!(
                    f,
                    "manual repair required in {}. Preserve the update recovery files and use a verified installer if the launch path is missing.",
                    dir.display()
                );
            }
            Self::Untrusted => "untrusted installation or recovery data",
            Self::Unsupported => "running binary replacement is unsupported",
            #[cfg(windows)]
            Self::Busy => "installation is busy",
            #[cfg(not(windows))]
            Self::Busy => "another update holds the installation lock",
            Self::InvalidCache => "invalid update cache",
            Self::Signature(name) => {
                return write!(f, "invalid signature or release identity for {name}");
            }
            Self::Checksum => "invalid or ambiguous SHA256SUMS entry",
            Self::Archive => "invalid release archive",
            Self::NotStarted => "release request could not start",
            Self::Transport => "release request failed",
            Self::Timeout => "release request timed out",
            Self::TooLarge => "size limit exceeded",
            Self::Truncated => "incorrect response length",
            Self::Io(e) => return e.fmt(f),
        })
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::RolledBack(e) => Some(e),
            _ => None,
        }
    }
}
