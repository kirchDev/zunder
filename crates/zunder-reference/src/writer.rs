use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, TryLockError},
    io::{self, Error, ErrorKind},
    path::Path,
};

pub const STATE: &str = ".zunder/state.json";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub schema: u32,
    pub generator: String,
    pub revision: String,
    pub scaffold: String,
    pub checksums: BTreeMap<String, String>,
}

impl State {
    pub fn supported(&self) -> bool {
        let hex =
            |text: &str, len| text.len() == len && text.bytes().all(|b| b.is_ascii_hexdigit());
        self.schema == 1
            && self.generator.parse::<zunder_version::Version>().is_ok()
            && hex(&self.revision, 40)
            && hex(&self.scaffold, 64)
            && self.checksums.values().all(|v| hex(v, 64))
    }
}

pub fn checksum(bytes: &str) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Image {
    pub text: String,
    pub mode: u32,
}

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub before: Option<Image>,
    pub after: Option<Image>,
}

pub fn read_bytes(root: &Path, path: &str) -> io::Result<Option<(Vec<u8>, u32)>> {
    let file = root.join(path);
    for parent in file.ancestors().skip(1).take_while(|d| *d != root) {
        match fs::symlink_metadata(parent) {
            Ok(m) if !m.is_dir() => return Err(Error::other(format!("unsafe parent for {path}"))),
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    let metadata = match fs::symlink_metadata(&file) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    if !metadata.is_file() {
        return Err(Error::other(format!("expected regular file: {path}")));
    }
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o777
    };
    #[cfg(not(unix))]
    let mode = 0o644;
    let bytes = fs::read(file).map_err(|e| Error::new(e.kind(), format!("{path}: {e}")))?;
    Ok(Some((bytes, mode)))
}

pub fn read(root: &Path, path: &str) -> io::Result<Option<Image>> {
    let Some((bytes, mode)) = read_bytes(root, path)? else {
        return Ok(None);
    };
    let text = String::from_utf8(bytes)
        .map_err(|_| Error::new(ErrorKind::InvalidData, format!("invalid UTF-8 in {path}")))?;
    Ok(Some(Image { text, mode }))
}

pub fn lock(file: File, shared: bool) -> io::Result<File> {
    let result = if shared {
        file.try_lock_shared()
    } else {
        file.try_lock()
    };
    result.map_err(|e| match e {
        TryLockError::WouldBlock => {
            Error::other("busy: another command holds the destination lock")
        }
        TryLockError::Error(e) => e,
    })?;
    Ok(file)
}

// A directory lock survives publication by rename. Until the directory exists,
// contenders also check the writer's reservation beside the destination.
pub fn existing(root: &Path, shared: bool) -> io::Result<File> {
    match File::open(root) {
        Ok(file) if file.metadata()?.is_dir() => lock(file, shared),
        Ok(_) => Err(Error::other("expected a project directory")),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if let Some(name) = root.file_name().and_then(|n| n.to_str()) {
                let reservation = root.with_file_name(format!(".{name}.zunder-new.lock"));
                if let Ok(file) = File::open(reservation) {
                    lock(file, true)?;
                }
            }
            Err(e)
        }
        Err(e) => Err(e),
    }
}

/// Unchanged desired bytes can be adopted even without a recorded baseline.
pub fn can_replace(current: Option<&str>, wanted: Option<&str>, baseline: Option<&String>) -> bool {
    current == wanted || current.map(checksum).as_ref() == baseline
}
