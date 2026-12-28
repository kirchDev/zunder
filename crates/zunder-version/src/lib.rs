//! Strict release versions and checked build identities for kirchDev tools.

#![forbid(unsafe_code)]

use std::{fmt, str::FromStr};

/// An input that failed validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidVersion,
    ReleaseEvidence,
    InvalidCount,
    InvalidCommit,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidVersion => "invalid release version",
            Self::InvalidCount => "missing or invalid commit count",
            Self::InvalidCommit => "invalid commit ID",
            Self::ReleaseEvidence => "missing or mismatched release version",
        })
    }
}

impl std::error::Error for Error {}

/// A canonical release version without tag prefixes or build metadata.
/// Core numbers and numeric prerelease identifiers must fit in `u64`.
/// Use [`BuildIdentity`] to check how a binary was built.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    core: [u64; 3],
    stage: Stage,
}

// Derived ordering follows SemVer: prereleases precede stable versions,
// and numeric identifiers precede all other identifiers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Prerelease(Vec<Identifier>),
    Stable,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Identifier {
    Numeric(u64),
    Text(String),
}

impl Identifier {
    fn parse(id: &str) -> Result<Self, Error> {
        if id.bytes().all(|b| b.is_ascii_digit()) {
            decimal(id).map(Self::Numeric).ok_or(Error::InvalidVersion)
        } else if id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            Ok(Self::Text(id.to_owned()))
        } else {
            Err(Error::InvalidVersion)
        }
    }
}

impl Version {
    pub fn is_prerelease(&self) -> bool {
        matches!(self.stage, Stage::Prerelease(_))
    }
}

fn decimal(text: &str) -> Option<u64> {
    if text.starts_with('+') || (text.starts_with('0') && text != "0") {
        return None;
    }
    text.parse().ok()
}

impl FromStr for Version {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let (core, stage) = match text.split_once('-') {
            Some((core, suffix)) => {
                let ids = suffix
                    .split('.')
                    .map(Identifier::parse)
                    .collect::<Result<_, _>>()?;
                (core, Stage::Prerelease(ids))
            }
            None => (text, Stage::Stable),
        };
        let mut parts = core.split('.');
        let mut number = || parts.next().and_then(decimal).ok_or(Error::InvalidVersion);
        let core = [number()?, number()?, number()?];
        if parts.next().is_some() {
            return Err(Error::InvalidVersion);
        }
        Ok(Self { core, stage })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.core;
        write!(f, "{major}.{minor}.{patch}")?;
        if let Stage::Prerelease(ids) = &self.stage {
            for (i, id) in ids.iter().enumerate() {
                f.write_str(if i == 0 { "-" } else { "." })?;
                match id {
                    Identifier::Numeric(n) => write!(f, "{n}")?,
                    Identifier::Text(text) => f.write_str(text)?,
                }
            }
        }
        Ok(())
    }
}

/// Checked provenance. A package version alone cannot establish a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildIdentity {
    version: Version,
    stamp: Option<String>,
}

impl BuildIdentity {
    /// Explicitly request a release. Supply the independently sourced release
    /// version after handling any tool-specific tag prefix.
    pub fn release(package: &str, evidence: Option<&str>) -> Result<Self, Error> {
        let version = package.parse()?;
        if evidence != Some(package) {
            return Err(Error::ReleaseEvidence);
        }
        Ok(Self {
            version,
            stamp: None,
        })
    }

    /// Stamp a stable base with the full lowercase commit ID. Supply the verified
    /// count of all commits reachable from HEAD, or None for missing or unreliable
    /// history (including a shallow checkout without an external full count).
    pub fn development(
        package: &str,
        verified_count: Option<&str>,
        commit: &str,
    ) -> Result<Self, Error> {
        if commit.len() != 40 {
            return Err(Error::InvalidCommit);
        }
        Self::stamped(package, verified_count, commit)
    }

    /// Read an existing `x.y.z-dev.N+sha` stamp, preserving legacy abbreviations.
    /// An abbreviation is for display only and cannot establish release or installation evidence.
    pub fn parse_development(text: &str) -> Result<Self, Error> {
        let (package, suffix) = text.split_once("-dev.").ok_or(Error::InvalidVersion)?;
        let (count, commit) = suffix.split_once('+').ok_or(Error::InvalidCommit)?;
        Self::stamped(package, Some(count), commit)
    }

    fn stamped(package: &str, count: Option<&str>, commit: &str) -> Result<Self, Error> {
        let version: Version = package.parse()?;
        if version.is_prerelease() {
            return Err(Error::InvalidVersion);
        }
        let count = count.and_then(decimal).ok_or(Error::InvalidCount)?;
        if !(7..=40).contains(&commit.len())
            || !commit
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(Error::InvalidCommit);
        }
        Ok(Self {
            version,
            stamp: Some(format!("-dev.{count}+{commit}")),
        })
    }

    pub fn is_release(&self) -> bool {
        self.stamp.is_none()
    }

    /// The package version, independent of build provenance.
    pub fn version(&self) -> &Version {
        &self.version
    }
}

impl fmt::Display for BuildIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.version.fmt(f)?;
        f.write_str(self.stamp.as_deref().unwrap_or_default())
    }
}
