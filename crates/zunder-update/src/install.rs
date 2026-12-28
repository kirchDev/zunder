use crate::{BuildIdentity, Error, Product, Verified, Version, verify::digest};
use std::path::{Path, PathBuf};

/// Independent local evidence from the tool's package manager and shim probes.
/// Use Unknown when the exclusion checks could not finish.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ownership {
    Unmanaged,
    Managed,
    Conflict,
    Unknown,
    /// Only the original tool can attest its standalone, exclusion and directory
    /// checks. For any group-writable directory this includes complete local proof
    /// of sole membership, both primary and explicitly listed, for that group.
    LegacyStandalone,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Standalone,
    Receiptless,
    Managed,
    Conflict,
    Unknown,
    Interrupted,
}

pub struct Installation {
    pub(crate) dir: PathBuf,
    pub(crate) build: BuildIdentity,
    #[cfg(unix)]
    pub(crate) running: String,
}

impl Installation {
    /// Pass the resolved installation directory and the running image's
    /// identity, independently of the files about to be replaced.
    pub fn new(dir: &Path, build: BuildIdentity, running: &[u8]) -> Result<Self, Error> {
        if running.is_empty() {
            return Err(Error::InvalidIdentity);
        }
        Ok(Self {
            dir: dir.canonicalize()?,
            build,
            #[cfg(unix)]
            running: digest(running),
        })
    }
}

impl Verified {
    /// Opaque installer receipt for this verified executable and destination.
    pub fn receipt(&self, dir: &Path) -> Result<Vec<u8>, Error> {
        Ok(self.product.receipt(
            &dir.canonicalize()?,
            &self.version,
            &digest(self.executable()),
        ))
    }
}

impl Product {
    fn receipt(&self, dir: &Path, version: &Version, image: &str) -> Vec<u8> {
        format!(
            "{} {} {} {}{} {} {}\n",
            self.repo,
            self.bin,
            self.target,
            self.prefix,
            version,
            digest(dir.as_os_str().as_encoded_bytes()),
            image
        )
        .into_bytes()
    }

    /// Read local evidence without starting a lookup, a lock or recovery.
    pub fn detect(&self, install: &Installation, owner: Ownership) -> Result<Kind, Error> {
        #[cfg(unix)]
        {
            let paths = Paths::new(self, install)?;
            if paths.work.try_exists()? || paths.done.try_exists()? {
                return Ok(Kind::Interrupted);
            }
            let pair = paths.read()?;
            Ok(self.classify(install, owner, &pair))
        }
        #[cfg(not(unix))]
        {
            // Without native ACL evidence, never pronounce an installation trusted.
            Ok(match owner {
                Ownership::Conflict => Kind::Conflict,
                Ownership::Managed => Kind::Managed,
                _ if managed(&install.dir) && install.build.is_release() => Kind::Managed,
                _ => Kind::Unknown,
            })
        }
    }

    #[cfg(unix)]
    pub(crate) fn classify(&self, install: &Installation, owner: Ownership, pair: &Pair) -> Kind {
        if owner == Ownership::Conflict {
            return Kind::Conflict;
        }
        if owner == Ownership::Unknown {
            return Kind::Unknown;
        }
        if owner == Ownership::Managed || managed(&install.dir) {
            return if pair.receipt.is_some() {
                Kind::Conflict
            } else {
                Kind::Managed
            };
        }
        if !install.build.is_release() || digest(&pair.binary.bytes) != install.running {
            return Kind::Conflict;
        }
        match &pair.receipt {
            None => Kind::Receiptless,
            Some(file)
                if file.bytes
                    == self.receipt(&install.dir, install.build.version(), &install.running) =>
            {
                Kind::Standalone
            }
            Some(_) => Kind::Conflict,
        }
    }
}

pub(crate) fn managed(dir: &Path) -> bool {
    dir.ends_with(".cargo/bin")
        || dir.iter().any(|segment| {
            matches!(
                segment.to_str(),
                Some("Cellar" | "node_modules" | "_npx" | ".pnpm")
            )
        })
}

#[cfg(unix)]
pub(crate) use local::*;
#[cfg(unix)]
mod local {
    use super::*;
    use crate::{client::METADATA, verify::MAX_BINARY};
    use rustix::{fs::OFlags, process::geteuid};
    use std::{
        fs::{self, File, Metadata},
        io::{ErrorKind, Read},
        os::unix::fs::{MetadataExt, OpenOptionsExt},
    };

    fn owned(meta: &Metadata) -> bool {
        meta.uid() == geteuid().as_raw() || meta.uid() == 0
    }

    pub(crate) struct Paths {
        pub dir: PathBuf,
        pub binary: PathBuf,
        pub receipt: PathBuf,
        pub work: PathBuf,
        pub done: PathBuf,
    }

    impl Paths {
        pub fn new(product: &Product, install: &Installation) -> Result<Self, Error> {
            Self::checked(product, install, false)
        }

        pub fn checked(
            product: &Product,
            install: &Installation,
            legacy_proof: bool,
        ) -> Result<Self, Error> {
            let dir = &install.dir;
            let forbidden = if legacy_proof { 0o002 } else { 0o022 };
            for (depth, path) in dir.ancestors().enumerate() {
                let meta = fs::symlink_metadata(path)?;
                let sticky = depth > 0 && meta.mode() & 0o1000 != 0;
                if !meta.is_dir() || !owned(&meta) || (!sticky && meta.mode() & forbidden != 0) {
                    return Err(Error::Untrusted);
                }
            }
            let name = product.executable();
            Ok(Self {
                dir: dir.clone(),
                binary: dir.join(&name),
                receipt: dir.join(format!(".{name}.receipt")),
                work: dir.join(format!(".{name}.updating")),
                done: dir.join(format!(".{name}.committed")),
            })
        }

        pub fn read(&self) -> Result<Pair, Error> {
            let binary = Data::read(&self.binary, MAX_BINARY)?;
            if binary.mode & 0o111 == 0 || binary.bytes.is_empty() {
                return Err(Error::Untrusted);
            }
            let receipt = match Data::read(&self.receipt, METADATA) {
                Err(Error::Io(e)) if e.kind() == ErrorKind::NotFound => None,
                other => Some(other?),
            };
            Ok(Pair { binary, receipt })
        }
    }

    #[derive(PartialEq, Eq)]
    pub(crate) struct Pair {
        pub binary: Data,
        pub receipt: Option<Data>,
    }
    #[derive(PartialEq, Eq)]
    pub(crate) struct Data {
        pub bytes: Vec<u8>,
        pub mode: u32,
    }

    impl Data {
        pub fn read(path: &Path, limit: usize) -> Result<Self, Error> {
            let meta = fs::symlink_metadata(path)?;
            if !meta.is_file() || meta.nlink() != 1 || !owned(&meta) || meta.mode() & 0o7022 != 0 {
                return Err(Error::Untrusted);
            }
            let file = File::options()
                .read(true)
                .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
                .open(path)?;
            let opened = file.metadata()?;
            if opened.dev() != meta.dev() || opened.ino() != meta.ino() {
                return Err(Error::Untrusted);
            }
            let mut bytes = Vec::new();
            file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
            if bytes.len() > limit {
                return Err(Error::TooLarge);
            }
            Ok(Self {
                bytes,
                mode: meta.mode() & 0o777,
            })
        }
    }
}
