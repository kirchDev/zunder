use crate::{Reader, Registry, Status};
use std::collections::BTreeSet;

/// Names only. Never store the observed environment values or process output.
#[derive(Default)]
pub struct Evidence {
    pub reads: BTreeSet<String>,
    exits: BTreeSet<(&'static str, &'static str, &'static str, Status)>,
}

impl Evidence {
    pub fn exit(
        &mut self,
        mode: &'static str,
        command: &'static str,
        meaning: &'static str,
        actual: u8,
    ) {
        self.exits
            .insert((mode, command, meaning, Status::Fixed(actual)));
    }

    /// Compare with a failing parameter expansion in the same shell and mode.
    pub fn shell_expansion(
        &mut self,
        mode: &'static str,
        command: &'static str,
        meaning: &'static str,
        actual: u8,
        control: u8,
    ) {
        if actual != 0 && actual == control {
            self.exits
                .insert((mode, command, meaning, Status::ShellExpansion));
        } else {
            self.exit(mode, command, meaning, actual);
        }
    }

    pub fn forwarded(
        &mut self,
        mode: &'static str,
        command: &'static str,
        meaning: &'static str,
        actual: u8,
        child: u8,
    ) {
        if actual == child {
            self.exits
                .insert((mode, command, meaning, Status::Forwarded));
        } else {
            self.exit(mode, command, meaning, actual);
        }
    }
}

impl Registry {
    /// Supply independent observations for every declared component.
    pub fn check(
        &self,
        binary: Option<&Evidence>,
        installer: Option<&Evidence>,
    ) -> Result<(), String> {
        for (reader, observed) in [(Reader::Binary, binary), (Reader::Installer, installer)] {
            let names: BTreeSet<_> = self
                .variables
                .keys()
                .filter(|n| self.reads(reader, n))
                .cloned()
                .collect();
            let exits: BTreeSet<_> = self
                .exits
                .iter()
                .filter(|e| e.reader == reader)
                .map(|e| (e.mode, e.command, e.meaning, e.status))
                .collect();
            let Some(observed) = observed else {
                if names.is_empty() && exits.is_empty() {
                    continue;
                }
                return Err(format!("{reader:?}: parity unverified, missing artifact"));
            };
            if let Some(name) = observed.reads.difference(&names).next() {
                return Err(format!("{reader:?}: undeclared read {name}"));
            }
            if let Some(name) = names.difference(&observed.reads).next() {
                return Err(format!("{reader:?}: unused declaration {name}"));
            }
            if let Some(exit) = observed.exits.difference(&exits).next() {
                return Err(format!("{reader:?}: unexpected status {exit:?}"));
            }
            if let Some(exit) = exits.difference(&observed.exits).next() {
                return Err(format!("{reader:?}: unobserved status {exit:?}"));
            }
        }
        Ok(())
    }
}
