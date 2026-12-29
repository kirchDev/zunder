//! The directory name is the durable state. Only an active transaction
//! may have changed one file. A committed one must match both new files.
use crate::{
    Error, Product, Update,
    client::METADATA,
    install::{Data, Pair, Paths},
    verify::{MAX_BINARY, digest},
};
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use zunder_platform::{access, replace};

fn sync(_dir: &Path) -> Result<(), Error> {
    // Windows uses write-through moves in addition to flushing every file.
    #[cfg(unix)]
    File::open(_dir)?.sync_all()?;
    Ok(())
}

impl Data {
    fn save(&self, path: &Path) -> Result<(), Error> {
        let mut options = File::options();
        #[cfg(unix)]
        options.mode(0o600);
        let mut f = options.create_new(true).write(true).open(path)?;
        f.write_all(&self.bytes)?;
        #[cfg(unix)]
        f.set_permissions(fs::Permissions::from_mode(self.mode))?;
        f.sync_all()?;
        drop(f);
        if Data::read(
            path,
            if self.mode & 0o111 != 0 {
                MAX_BINARY
            } else {
                METADATA
            },
        )? != *self
        {
            return Err(Error::Untrusted);
        }
        Ok(())
    }

    fn id(&self) -> String {
        format!("{}-{}", self.mode, digest(&self.bytes))
    }
}

fn receipt_id(pair: &Pair) -> String {
    pair.receipt
        .as_ref()
        .map(Data::id)
        .unwrap_or_else(|| "absent".into())
}

impl Paths {
    pub fn move_entry(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        if to == self.receipt {
            replace::receipt(from, to)
        } else {
            replace::image(from, to)
        }
    }

    fn context(&self, p: &Product) -> String {
        digest(
            format!(
                "{} {} {} {} {}",
                p.repo,
                p.bin,
                p.prefix,
                p.target,
                digest(self.dir.as_os_str().as_encoded_bytes())
            )
            .as_bytes(),
        )
    }

    fn prepare(
        &self,
        p: &Product,
        old: &Pair,
        new: &Pair,
        recheck: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let stage = self.work.with_extension("preparing");
        access::create_private(&stage)?;
        let marker = stage.join("owner");
        Data {
            bytes: self.context(p).into_bytes(),
            mode: 0o600,
        }
        .save(&marker)?;
        sync(&stage)?;
        old.binary.save(&stage.join("prior"))?;
        if let Some(data) = &old.receipt {
            data.save(&stage.join("receipt"))?
        }
        new.binary.save(&stage.join("next"))?;
        if let Some(data) = &new.receipt {
            data.save(&stage.join("next-receipt"))?
        }
        let record = format!(
            "{} {} {} {} {}",
            self.context(p),
            old.binary.id(),
            receipt_id(old),
            new.binary.id(),
            receipt_id(new)
        );
        let seal = digest(record.as_bytes());
        Data {
            bytes: format!("{record} {seal}").into_bytes(),
            mode: 0o600,
        }
        .save(&stage.join("journal"))?;
        sync(&stage)?;
        recheck()?;
        replace::image(&stage, &self.work)?;
        sync(&self.dir)
    }

    fn discard(&self, p: &Product, dir: &Path) -> Result<(), Error> {
        // Move out of the recoverable states before removing any evidence.
        let scratch = self.work.with_extension("preparing");
        access::check_private(dir)?;
        let mut files = Vec::new();
        for entry in fs::read_dir(dir)? {
            let item = entry?;
            let name = item.file_name();
            if !matches!(
                name.to_str(),
                Some(
                    "owner" | "prior" | "receipt" | "next" | "next-receipt" | "journal" | "restore"
                )
            ) || !item.file_type()?.is_file()
            {
                return Err(Error::Untrusted);
            }
            if name != "owner" {
                files.push(name)
            }
        }
        if Data::read(&dir.join("owner"), 64)?.bytes != self.context(p).as_bytes() {
            return Err(Error::Untrusted);
        }
        if scratch != dir {
            replace::image(dir, &scratch)?;
            sync(&self.dir)?;
        }
        for file in files {
            fs::remove_file(scratch.join(file))?
        }
        sync(&scratch)?;
        fs::remove_file(scratch.join("owner"))?;
        fs::remove_dir(scratch)?;
        sync(&self.dir)
    }

    pub fn publish(
        &self,
        p: &Product,
        old: &Pair,
        new: &Pair,
        recheck: impl FnOnce() -> Result<(), Error>,
        mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
    ) -> Result<Update, Error> {
        let replace = || {
            self.prepare(p, old, new, recheck)?;
            #[cfg(windows)]
            rename(&self.binary, &self.work.join("running"))?;
            rename(&self.work.join("next"), &self.binary)?;
            sync(&self.dir)?;
            if new.receipt.is_some() {
                rename(&self.work.join("next-receipt"), &self.receipt)?;
                sync(&self.dir)?;
            }
            sync(&self.work)?;
            if self.read()? != *new {
                return Err(Error::Untrusted);
            }
            rename(&self.work, &self.done)?;
            Ok(())
        };
        if let Err(error) = replace() {
            let unchanged = self.read().is_ok_and(|pair| pair == *old);
            if self.recover(p)? == Some(Update::Restored) && !unchanged {
                return Err(Error::RolledBack(Box::new(error)));
            }
            return Err(error);
        }
        sync(&self.dir)
            .and_then(|_| self.finish_commit(p, &old.binary.id()))
            .map_err(|_| Error::RepairRequired(self.dir.clone()))?;
        Ok(Update::Updated)
    }

    fn finish_commit(&self, p: &Product, _old_bin: &str) -> Result<bool, Error> {
        #[cfg(windows)]
        {
            let running = self.done.join("running");
            if running.try_exists()? {
                if Data::read(&running, MAX_BINARY)?.id() != _old_bin {
                    return Err(Error::Untrusted);
                }
                // A mapped image may not be deletable yet. Keep the verified
                // journal and backups until a later explicit update.
                match fs::remove_file(running) {
                    Err(e) if matches!(e.raw_os_error(), Some(5 | 32)) => return Ok(false),
                    other => other?,
                }
            }
        }
        self.discard(p, &self.done)?;
        Ok(true)
    }

    pub fn recover(&self, p: &Product) -> Result<Option<Update>, Error> {
        self.reconcile(p).map_err(|error| match error {
            Error::Busy => Error::Busy,
            _ => Error::RepairRequired(self.dir.clone()),
        })
    }

    fn reconcile(&self, p: &Product) -> Result<Option<Update>, Error> {
        let scratch = self.work.with_extension("preparing");
        let active = self.work.try_exists()?;
        let committed = self.done.try_exists()?;
        if !active && !committed {
            if scratch.try_exists()? {
                self.discard(p, &scratch)?
            }
            return Ok(None);
        }
        if active == committed || scratch.try_exists()? {
            return Err(Error::Untrusted);
        }
        let dir = if active { &self.work } else { &self.done };
        access::check_private(dir)?;
        if Data::read(&dir.join("owner"), 64)?.bytes != self.context(p).as_bytes() {
            return Err(Error::Untrusted);
        }
        let record = Data::read(&dir.join("journal"), METADATA)?;
        let (body, seal) = std::str::from_utf8(&record.bytes)
            .ok()
            .and_then(|s| s.rsplit_once(' '))
            .ok_or(Error::Untrusted)?;
        let fields: Vec<_> = body.split(' ').collect();
        let [context, old_bin, old_receipt, new_bin, new_receipt] = fields.as_slice() else {
            return Err(Error::Untrusted);
        };
        if digest(body.as_bytes()) != seal || self.context(p) != *context {
            return Err(Error::Untrusted);
        }
        if committed {
            let live = self.read()?;
            if live.binary.id() != *new_bin || receipt_id(&live) != *new_receipt {
                return Err(Error::Untrusted);
            }
            if !self.finish_commit(p, old_bin)? {
                return Err(Error::Busy);
            }
            return Ok(Some(Update::Completed));
        }
        let old = Pair {
            binary: Data::read(&dir.join("prior"), MAX_BINARY)?,
            receipt: if *old_receipt == "absent" {
                None
            } else {
                Some(Data::read(&dir.join("receipt"), METADATA)?)
            },
        };
        let receipt = self
            .read_receipt()?
            .as_ref()
            .map(Data::id)
            .unwrap_or_else(|| "absent".into());
        let bin = match Data::read(&self.binary, MAX_BINARY) {
            Ok(data) => Some(data.id()),
            #[cfg(windows)]
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        if old.binary.id() != *old_bin
            || receipt_id(&old) != *old_receipt
            || bin
                .as_deref()
                .is_some_and(|id| id != *old_bin && id != *new_bin)
            || (receipt != *old_receipt && receipt != *new_receipt)
        {
            return Err(Error::Untrusted);
        }
        // Never consume the only backup: restoring may itself be interrupted.
        let restore = |target: &Path, data: &Data| -> Result<(), Error> {
            let path = dir.join("restore");
            if path.try_exists()? {
                fs::remove_file(&path)?
            }
            data.save(&path)?;
            self.move_entry(&path, target)?;
            sync(&self.dir)
        };
        #[cfg(windows)]
        {
            let running = dir.join("running");
            if running.try_exists()? {
                if Data::read(&running, MAX_BINARY)? != old.binary {
                    return Err(Error::Untrusted);
                }
                if let Some(id) = bin {
                    if id != *new_bin {
                        return Err(Error::Untrusted);
                    }
                    // If next still exists the live entry is a competitor.
                    // Neither this move nor restoration can overwrite it.
                    replace::image(&self.binary, &dir.join("next"))?;
                }
                replace::image(&running, &self.binary)?;
            } else if bin.as_deref() != Some(*old_bin) {
                return Err(Error::Untrusted);
            }
        }
        #[cfg(unix)]
        if bin.as_deref() != Some(*old_bin) {
            restore(&self.binary, &old.binary)?
        }
        if receipt != *old_receipt {
            if let Some(data) = &old.receipt {
                restore(&self.receipt, data)?
            } else {
                fs::remove_file(&self.receipt)?;
                sync(&self.dir)?
            }
        }
        if self.read()? != old {
            return Err(Error::Untrusted);
        }
        self.discard(p, dir)?;
        Ok(Some(Update::Restored))
    }
}

#[cfg(test)]
mod tests;
