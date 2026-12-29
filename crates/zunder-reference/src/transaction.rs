use crate::writer::{self as plan, Entry, Image, STATE};
use std::{
    fs::{self, File},
    io::{self, Error, Write},
    path::Path,
};
use tempfile::NamedTempFile;

const JOURNAL: &str = ".zunder-recovery.json";

pub fn pending(root: &Path) -> io::Result<bool> {
    match root.join(JOURNAL).symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn repair(path: &str) -> Error {
    Error::other(format!(
        "manual repair required for {path}; preserve {JOURNAL}"
    ))
}

fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn replace(root: &Path, path: &str, old: &Option<Image>, new: &Option<Image>) -> io::Result<()> {
    let dest = root.join(path);
    let parent = dest.parent().unwrap();
    let mut staged = None;
    if let Some(image) = new {
        if !parent.try_exists()? {
            fs::create_dir_all(parent)?;
            for dir in parent.ancestors().take_while(|d| *d != root) {
                sync_dir(dir.parent().unwrap())?;
            }
        }
        let mut file = NamedTempFile::new_in(parent)?;
        file.write_all(image.text.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(image.mode))?;
        }
        file.as_file().sync_all()?;
        staged = Some(file);
    }
    if &plan::read(root, path)? != old {
        return Err(repair(path));
    }
    match staged {
        Some(file) if old.is_none() => {
            file.persist_noclobber(&dest)?;
        }
        Some(file) => {
            file.persist(&dest)?;
        }
        None => fs::remove_file(&dest)?,
    }
    sync_dir(parent)
}

fn finish(root: &Path) -> io::Result<()> {
    fs::remove_file(root.join(JOURNAL))?;
    sync_dir(root)
}

fn valid(entry: &Entry) -> bool {
    (crate::managed_path(&entry.path)
        || matches!(
            entry.path.as_str(),
            "Cargo.toml"
                | "rust-toolchain.toml"
                | "deny.toml"
                | "src/release.rs"
                | "install.sh"
                | "release.pub"
                | "scripts/check.sh"
                | ".github/workflows/ci.yml"
                | ".github/workflows/release.yml"
                | ".github/workflows/codeql.yml"
                | ".github/workflows/promotion-pr.yml"
                | ".github/dependabot.yml"
                | "src/brand.rs"
                | ".zunder/site/app/app.config.ts"
                | ".zunder/site/duxt.build.ts"
                | ".zunder/site/nuxt.config.ts"
                | ".zunder/site/package.json"
                | ".zunder/site/patches/node-pre-gyp-2.0.3.patch"
                | ".zunder/site/pnpm-lock.yaml"
                | ".zunder/site/pnpm-workspace.yaml"
                | ".zunder/site/.gitignore"
                | STATE
        ))
        && entry
            .before
            .iter()
            .chain(&entry.after)
            .all(|image| image.mode <= 0o777)
}

pub fn recover(root: &Path) -> io::Result<()> {
    let journal = plan::read(root, JOURNAL)?.ok_or_else(|| repair(JOURNAL))?;
    let (digest, bytes) = journal
        .text
        .split_once('\n')
        .ok_or_else(|| repair(JOURNAL))?;
    if journal.mode != 0o600 || digest != plan::checksum(bytes) {
        return Err(repair(JOURNAL));
    }
    let entries: Vec<Entry> = serde_json::from_str(bytes).map_err(|_| repair(JOURNAL))?;
    let mut seen = std::collections::BTreeSet::new();
    if entries.last().is_none_or(|e| e.path != STATE)
        || entries.iter().any(|e| !valid(e) || !seen.insert(&e.path))
    {
        return Err(repair(JOURNAL));
    }
    // Never start restoring the prefix of a transaction with an ambiguous tail.
    let mut restore = vec![];
    for entry in &entries {
        let current = plan::read(root, &entry.path).map_err(|_| repair(&entry.path))?;
        if current == entry.before {
            continue;
        }
        if current != entry.after {
            return Err(repair(&entry.path));
        }
        restore.push(entry);
    }
    for entry in restore {
        replace(root, &entry.path, &entry.after, &entry.before)?;
    }
    finish(root)
}

pub fn apply(
    root: &Path,
    entries: &[Entry],
    before_replace: fn(&str) -> io::Result<()>,
) -> io::Result<()> {
    if entries.iter().all(|e| e.before == e.after) {
        return Ok(());
    }
    if entries.last().is_none_or(|e| e.path != STATE) || !entries.iter().all(valid) {
        return Err(Error::other("invalid transaction"));
    }
    for entry in entries {
        if plan::read(root, &entry.path)? != entry.before {
            return Err(Error::other(format!(
                "changed during planning: {}",
                entry.path
            )));
        }
    }

    // One private, durable file stages both sides, including the state entry.
    let bytes = serde_json::to_string(entries)?;
    let mut journal = NamedTempFile::new_in(root)?;
    write!(journal, "{}\n{bytes}", plan::checksum(&bytes))?;
    journal.as_file().sync_all()?;
    journal.persist_noclobber(root.join(JOURNAL))?;
    sync_dir(root)?;
    let result = (|| -> io::Result<()> {
        for entry in entries {
            before_replace(&entry.path)?;
            if entry.path == STATE {
                for previous in &entries[..entries.len() - 1] {
                    if plan::read(root, &previous.path)? != previous.after {
                        return Err(repair(&previous.path));
                    }
                }
            }
            if entry.before != entry.after {
                replace(root, &entry.path, &entry.before, &entry.after)?;
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        recover(root)?;
        return Err(error);
    }
    before_replace("commit")?;
    finish(root)
}
