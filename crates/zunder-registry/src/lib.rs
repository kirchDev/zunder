#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

use std::{collections::BTreeMap, ffi::OsStr};

mod parity;
mod shared;
pub use parity::Evidence;
pub use shared::*;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Reader {
    Binary,
    Installer,
}

#[derive(Clone, Copy, Debug)]
pub struct Variable {
    /// Exact name, metadata prefix (`<TOOL>_`) or normalized binary name (`<BIN>_`).
    pub name: &'static str,
    pub readers: &'static [Reader],
    pub values: &'static str,
    pub unset: &'static str,
    pub empty: &'static str,
    pub exception: &'static str,
    pub sensitive: bool,
    pub internal: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Status {
    Fixed(u8),
    ShellExpansion,
    Forwarded,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Exit {
    pub reader: Reader,
    pub mode: &'static str,
    pub command: &'static str,
    pub status: Status,
    pub meaning: &'static str,
}

pub const LOG: Variable = Variable {
    name: "<TOOL>_LOG",
    readers: &[Reader::Binary],
    values: "error, warn, info, debug",
    unset: "warn",
    empty: "warn",
    exception: "CLI verbosity wins. Invalid levels warn and use warn.",
    sensitive: false,
    internal: false,
};

const fn standard(status: u8, meaning: &'static str) -> Exit {
    Exit {
        reader: Reader::Binary,
        mode: "standard",
        command: "all",
        status: Status::Fixed(status),
        meaning,
    }
}

pub const STANDARD: [Exit; 4] = [
    standard(0, "success"),
    standard(1, "finding"),
    standard(2, "error"),
    standard(130, "abort"),
];

#[derive(Debug)]
pub struct Registry {
    tool: String,
    variables: BTreeMap<String, Variable>,
    exits: Vec<Exit>,
    links: BTreeMap<&'static str, &'static str>,
}

fn env_name(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn field(text: &str) -> bool {
    !text.trim().is_empty() && !text.contains(['|', '\n', '\r'])
}

impl Registry {
    pub fn resolve(
        tool: &str,
        prefix: &str,
        variables: &[Variable],
        exits: &[Exit],
        links: &[(&'static str, &'static str)],
    ) -> Result<Self, String> {
        if !env_name(prefix) || prefix.bytes().any(|b| b.is_ascii_lowercase()) || !field(tool) {
            return Err("invalid product binary or environment prefix".into());
        }
        let mut registry = Self {
            tool: tool.to_owned(),
            variables: BTreeMap::new(),
            exits: exits.to_vec(),
            links: BTreeMap::new(),
        };
        for &var in variables {
            let name = match var.name.split_once('_') {
                Some(("<TOOL>", suffix)) if !suffix.is_empty() => format!("{prefix}_{suffix}"),
                Some(("<BIN>", suffix)) if !suffix.is_empty() => {
                    let bin = tool.to_ascii_uppercase().replace('-', "_");
                    format!("{bin}_{suffix}")
                }
                _ => var.name.to_owned(),
            };
            if !env_name(&name)
                || var.readers.is_empty()
                || var
                    .readers
                    .iter()
                    .enumerate()
                    .any(|(i, r)| var.readers[..i].contains(r))
                || ![var.values, var.unset, var.empty, var.exception]
                    .into_iter()
                    .all(field)
            {
                return Err(format!(
                    "invalid reader or metadata for {name} {:?}",
                    var.readers
                ));
            }
            if registry.variables.insert(name.clone(), var).is_some() {
                return Err(format!("{:?}: duplicate {name}", var.readers));
            }
        }
        registry.exits.sort();
        for (i, exit) in registry.exits.iter().enumerate() {
            if ![exit.command, exit.mode, exit.meaning]
                .into_iter()
                .all(field)
                || registry.exits[..i].iter().any(|old| {
                    old.reader == exit.reader
                        && old.mode == exit.mode
                        && (old.command == exit.command
                            || old.command == "all"
                            || exit.command == "all")
                        && (old.status == exit.status || old.meaning == exit.meaning)
                })
            {
                return Err(format!(
                    "{:?}: invalid or ambiguous status {:?} for {} ({})",
                    exit.reader, exit.status, exit.command, exit.mode
                ));
            }
        }
        for &(code, url) in links {
            if !field(code) || !field(url) || registry.links.insert(code, url).is_some() {
                return Err(format!("{tool}: invalid or duplicate diagnostic {code}"));
            }
        }
        Ok(registry)
    }

    pub fn reads(&self, reader: Reader, name: &str) -> bool {
        self.variables
            .get(name)
            .is_some_and(|var| var.readers.contains(&reader))
    }

    pub fn link(&self, code: &str) -> Option<&'static str> {
        self.links.get(code).copied()
    }

    /// Return the environment and exit pages together after validating the whole product.
    pub fn references(&self) -> (String, String) {
        use std::fmt::Write;
        let mut env = format!(
            "# {} environment\n\n| Name | Reader | Values | Unset | Empty | Sensitive | Exceptions |\n| --- | --- | --- | --- | --- | --- | --- |\n",
            self.tool
        );
        for (name, var) in &self.variables {
            if var.internal {
                continue;
            }
            for reader in [Reader::Binary, Reader::Installer] {
                if var.readers.contains(&reader) {
                    writeln!(
                        env,
                        "| {name} | {reader:?} | {} | {} | {} | {} | {} |",
                        var.values,
                        var.unset,
                        var.empty,
                        if var.sensitive { "yes" } else { "no" },
                        var.exception
                    )
                    .unwrap();
                }
            }
        }
        let mut exits = format!(
            "# {} exit codes\n\n| Reader | Mode | Command | Status | Meaning |\n| --- | --- | --- | --- | --- |\n",
            self.tool
        );
        for exit in &self.exits {
            let code = match exit.status {
                Status::Fixed(code) => code.to_string(),
                Status::ShellExpansion => "shell-dependent".into(),
                Status::Forwarded => "pass-through".into(),
            };
            writeln!(
                exits,
                "| {:?} | {} | {} | {code} | {} |",
                exit.reader, exit.mode, exit.command, exit.meaning
            )
            .unwrap();
        }
        (env, exits)
    }

    /// Borrow registered sensitive values from the caller's environment snapshot.
    pub fn sensitive<'a>(
        &self,
        reader: Reader,
        mut get: impl FnMut(&str) -> Option<&'a OsStr>,
    ) -> Vec<&'a OsStr> {
        self.variables
            .iter()
            .filter(|(_, var)| var.sensitive && var.readers.contains(&reader))
            .filter_map(|(name, _)| get(name))
            .collect()
    }
}

/// For new switches only. Color conventions, paths and log levels have their own rules.
pub fn switch(value: Option<&OsStr>) -> bool {
    value.is_some_and(|s| !s.is_empty() && s != "0" && s != "false")
}
