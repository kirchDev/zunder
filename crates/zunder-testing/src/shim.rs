use crate::Fault;
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

/// One scripted response and the complete ordered list of expected argument vectors.
pub struct Shim {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: u8,
    pub calls: Vec<Vec<String>>,
}

impl Shim {
    pub(crate) fn install(&self, dir: &Path, name: &str) -> Result<(), Fault> {
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            return Err(Fault::Input);
        }
        let bin = dir.join("bin").join(name);
        let data = dir.join("responses").join(name);
        fs::create_dir_all(&data)?;
        fs::write(data.join("stdout"), &self.stdout)?;
        fs::write(data.join("stderr"), &self.stderr)?;
        fs::write(data.join("calls"), [])?;
        // Only a numeric exit status enters the script. Arguments and output stay data.
        let script = r#"#!/bin/sh
set -eu
dir="${0%/*}/../responses/${0##*/}"
printf '%s\0' "$#" "$@" >> "$dir/calls"
/bin/cat "$dir/stdout"
/bin/cat "$dir/stderr" >&2
"#;
        fs::write(&bin, format!("{script}exit {}\n", self.status))?;
        fs::set_permissions(bin, fs::Permissions::from_mode(0o700))?;
        Ok(())
    }
    pub(crate) fn matches(&self, dir: &Path, name: &str) -> Result<bool, Fault> {
        let mut expected = Vec::new();
        for call in &self.calls {
            expected.extend(format!("{}\0", call.len()).as_bytes());
            for arg in call {
                if arg.contains('\0') {
                    return Err(Fault::Input);
                }
                expected.extend(arg.as_bytes());
                expected.push(0);
            }
        }
        Ok(expected == fs::read(dir.join("responses").join(name).join("calls"))?)
    }
}
