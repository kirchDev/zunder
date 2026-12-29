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
    #[cfg(any(unix, windows))]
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
            #[cfg(any(unix, windows))]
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
        #[cfg(any(unix, windows))]
        {
            let paths = Paths::new(self, install)?;
            if paths.work.try_exists()? || paths.done.try_exists()? {
                return Ok(Kind::Interrupted);
            }
            let pair = paths.read()?;
            Ok(self.classify(install, owner, &pair))
        }
        #[cfg(not(any(unix, windows)))]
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

    #[cfg(any(unix, windows))]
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

#[cfg(any(unix, windows))]
pub(crate) use local::*;
#[cfg(any(unix, windows))]
mod local {
    use super::*;
    use crate::{client::METADATA, verify::MAX_BINARY};
    #[cfg(unix)]
    use std::fs;
    use std::io::{ErrorKind, Read};
    use zunder_platform::access;

    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;

    // Only the original tool can supply the fresh, complete membership proof.
    // The shared path never makes this exception.
    #[cfg(unix)]
    fn legacy_directory(dir: &Path) -> Result<(), Error> {
        for (depth, path) in dir.ancestors().enumerate() {
            let meta = fs::symlink_metadata(path)?;
            let sticky = depth > 0 && meta.mode() & 0o1000 != 0;
            if !meta.is_dir()
                || (meta.uid() != 0 && meta.uid() != rustix::process::geteuid().as_raw())
                || (!sticky && meta.mode() & 0o002 != 0)
            {
                return Err(Error::Untrusted);
            }
        }
        Ok(())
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
            if legacy_proof {
                #[cfg(unix)]
                legacy_directory(dir)?;
                #[cfg(windows)]
                return Err(Error::Unsupported);
            } else if access::installation(dir).map_err(|_| Error::Untrusted)? != *dir {
                return Err(Error::Untrusted);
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
            let receipt = self.read_receipt()?;
            Ok(Pair { binary, receipt })
        }

        pub fn read_receipt(&self) -> Result<Option<Data>, Error> {
            match Data::read(&self.receipt, METADATA) {
                Err(Error::Io(e)) if e.kind() == ErrorKind::NotFound => Ok(None),
                other => other.map(Some),
            }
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
            let file = access::open_file(path).map_err(|error| match error.kind() {
                ErrorKind::PermissionDenied => Error::Untrusted,
                _ => Error::Io(error),
            })?;
            #[cfg(unix)]
            let mode = file.metadata()?.mode() & 0o777;
            // Windows protects these files by ACL. The journal still distinguishes
            // executable and metadata records using the same two logical modes.
            #[cfg(windows)]
            let mode = if limit == MAX_BINARY { 0o755 } else { 0o600 };
            let mut bytes = Vec::new();
            file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
            if bytes.len() > limit {
                return Err(Error::TooLarge);
            }
            Ok(Self { bytes, mode })
        }
    }
}
