use crate::{Client, Error, Installation, Ownership, Product, Transport, Verified};
use std::io::Write;

#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    Current,
    Updated,
    /// Restart the restored binary before attempting another update.
    Restored,
    /// A prior invocation committed and only cleanup remained.
    Completed,
}

impl<T: Transport> Client<'_, T> {
    /// Explicit updates bypass notice eligibility and cooldown. Probe local
    /// ownership again whenever called, including just before publication.
    pub fn self_update(
        &mut self,
        install: &Installation,
        key: &str,
        probe: impl FnMut() -> Ownership,
    ) -> Result<Update, Error> {
        self.update(install, key, probe, None)
    }

    /// Only for a shipped standalone updater during its deprecation window.
    /// The caller must positively attest its original checks on every probe.
    pub fn legacy_update(
        &mut self,
        install: &Installation,
        key: &str,
        probe: impl FnMut() -> Ownership,
        mut stderr: impl Write,
    ) -> Result<Update, Error> {
        self.update(install, key, probe, Some(&mut stderr))
    }

    fn update(
        &mut self,
        install: &Installation,
        key: &str,
        probe: impl FnMut() -> Ownership,
        legacy: Option<&mut dyn Write>,
    ) -> Result<Update, Error> {
        self.product.transaction(install, probe, legacy, || {
            let version = self.latest()?;
            if version <= *install.build.version() {
                return Ok(None);
            }
            self.download(&version, key).map(Some)
        })
    }
}

impl Product {
    /// An explicit updater can recover the installed pair before any lookup.
    /// No new release is consulted or installed. Ordinary commands use detect.
    pub fn recover(
        &self,
        install: &Installation,
        probe: impl FnMut() -> Ownership,
    ) -> Result<Update, Error> {
        self.transaction(install, probe, None, || Ok(None))
    }

    /// Install a selected and verified release using the same receipt checks,
    /// exclusive access and rollback as the network updater. A downgrade needs
    /// the caller's explicit approval. The caller must pin the verification key.
    pub fn apply_verified(
        &self,
        install: &Installation,
        verified: Verified,
        allow_downgrade: bool,
        probe: impl FnMut() -> Ownership,
    ) -> Result<Update, Error> {
        if verified.product != *self
            || (!allow_downgrade && verified.version < *install.build.version())
        {
            return Err(Error::InvalidIdentity);
        }
        self.transaction(install, probe, None, || Ok(Some(verified)))
    }

    #[cfg(not(any(unix, windows)))]
    fn transaction(
        &self,
        _: &Installation,
        _: impl FnMut() -> Ownership,
        _: Option<&mut dyn Write>,
        _: impl FnOnce() -> Result<Option<Verified>, Error>,
    ) -> Result<Update, Error> {
        Err(Error::Unsupported)
    }

    #[cfg(any(unix, windows))]
    fn transaction(
        &self,
        install: &Installation,
        mut probe: impl FnMut() -> Ownership,
        legacy: Option<&mut dyn Write>,
        select: impl FnOnce() -> Result<Option<Verified>, Error>,
    ) -> Result<Update, Error> {
        use crate::install::{Data, Kind, Pair, Paths, managed};
        let p = self;
        #[cfg(windows)]
        if legacy.is_some() || !p.target.split('-').any(|part| part == "windows") {
            return Err(Error::Unsupported);
        }
        let owner = probe();
        let transition = legacy.is_some();
        if managed(&install.dir)
            || !matches!(owner, Ownership::Unmanaged | Ownership::LegacyStandalone)
            || (transition && owner != Ownership::LegacyStandalone)
        {
            return Err(Error::Ownership);
        }
        let paths = Paths::checked(p, install, transition)?;
        let lock = zunder_platform::access::open_lock(&paths.work.with_extension("lock")).map_err(
            |error| match error.kind() {
                std::io::ErrorKind::PermissionDenied => Error::Untrusted,
                _ => Error::Io(error),
            },
        )?;
        let _lock = crate::try_exclusive(lock)?;
        if probe() != owner {
            return Err(Error::Ownership);
        }
        let paths = Paths::checked(p, install, transition)?;
        if let Some(result) = paths.recover(p)? {
            return Ok(result);
        }
        let old = paths.read()?;
        let kind = p.classify(install, owner, &old);
        match (kind, legacy) {
            (Kind::Standalone, None) => {}
            (Kind::Receiptless, Some(stderr)) if owner == Ownership::LegacyStandalone => {
                writeln!(
                    stderr,
                    "Legacy installation without a receipt. Use the verified standalone installer to migrate or reinstall {}.",
                    p.bin
                )?;
            }
            _ => return Err(Error::Ownership),
        }
        let Some(verified) = select()? else {
            return Ok(Update::Current);
        };
        if verified.version == *install.build.version() {
            return Ok(Update::Current);
        }
        let receipt = if old.receipt.is_some() {
            Some(Data {
                bytes: verified.receipt(&paths.dir)?,
                mode: 0o600,
            })
        } else {
            None
        };
        let new = Pair {
            binary: Data {
                bytes: verified.binary,
                mode: old.binary.mode,
            },
            receipt,
        };
        paths.publish(
            p,
            &old,
            &new,
            || {
                if probe() != owner || Paths::checked(p, install, transition)?.read()? != old {
                    return Err(Error::Ownership);
                }
                Ok(())
            },
            |src, dst| paths.move_entry(src, dst),
        )
    }
}
