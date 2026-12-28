//! The directory name is the durable state. Only an active transaction
//! may have changed one file. A committed one must match both new files.
use crate::{
    Error, Product, Update,
    client::METADATA,
    install::{Data, Pair, Paths},
    verify::{MAX_BINARY, digest},
};
use std::{
    fs::{self, DirBuilder, File, Permissions},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
};

fn sync(dir: &Path) -> Result<(), Error> {
    File::open(dir)?.sync_all()?;
    Ok(())
}

impl Data {
    fn save(&self, path: &Path) -> Result<(), Error> {
        let mut f = File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(&self.bytes)?;
        f.set_permissions(Permissions::from_mode(self.mode))?;
        f.sync_all()?;
        drop(f);
        if Data::read(path, MAX_BINARY)? != *self {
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

fn private(dir: &Path) -> Result<(), Error> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o777 != 0o700
    {
        return Err(Error::Untrusted);
    }
    Ok(())
}

impl Paths {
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
        DirBuilder::new().mode(0o700).create(&stage)?;
        private(&stage)?;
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
        fs::rename(&stage, &self.work)?;
        sync(&self.dir)
    }

    fn discard(&self, p: &Product, dir: &Path) -> Result<(), Error> {
        // Move out of the recoverable states before removing any evidence.
        let scratch = self.work.with_extension("preparing");
        private(dir)?;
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
            fs::rename(dir, &scratch)?;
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
            self.recover(p)?;
            return Err(error);
        }
        sync(&self.dir)
            .and_then(|_| self.discard(p, &self.done))
            .map_err(|_| Error::RepairRequired(self.dir.clone()))?;
        Ok(Update::Updated)
    }

    pub fn recover(&self, p: &Product) -> Result<Option<Update>, Error> {
        self.reconcile(p)
            .map_err(|_| Error::RepairRequired(self.dir.clone()))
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
        private(dir)?;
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
        let live = self.read()?;
        let bin = live.binary.id();
        let receipt = receipt_id(&live);
        if committed {
            if bin != *new_bin || receipt != *new_receipt {
                return Err(Error::Untrusted);
            }
            self.discard(p, dir)?;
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
        if old.binary.id() != *old_bin
            || receipt_id(&old) != *old_receipt
            || (bin != *old_bin && bin != *new_bin)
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
            fs::rename(path, target)?;
            sync(&self.dir)
        };
        if bin != *old_bin {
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
