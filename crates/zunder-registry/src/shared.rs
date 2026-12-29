use crate::{Exit, Reader, Registry, STANDARD, Status, Variable};

pub const PATH: Variable = Variable {
    name: "PATH",
    readers: &[Reader::Binary],
    values: "executable search path",
    unset: "empty search path",
    empty: "empty search path",
    exception: "Passed to the policy checker.",
    sensitive: false,
    internal: true,
};

pub const NO_COLOR: Variable = Variable {
    name: "NO_COLOR",
    readers: &[Reader::Binary],
    values: "nonempty disables color",
    unset: "ignored",
    empty: "ignored",
    exception: "Even 0 disables color.",
    sensitive: false,
    internal: false,
};

pub const FORCE_COLOR: Variable = Variable {
    name: "FORCE_COLOR",
    values: "0 disables, other nonempty values enable",
    exception: "An explicit color choice and NO_COLOR take priority.",
    ..NO_COLOR
};

pub const TERM: Variable = Variable {
    name: "TERM",
    values: "dumb disables color",
    exception: "Applied after color overrides, before per-stream terminal detection.",
    ..NO_COLOR
};

impl Registry {
    pub fn developer() -> Result<Self, String> {
        let mut exits = Vec::new();
        for command in ["new", "status", "sync"] {
            exits.push(Exit {
                command,
                ..STANDARD[0]
            });
            exits.push(Exit {
                command,
                ..STANDARD[2]
            });
            if command != "new" {
                exits.push(Exit {
                    command,
                    ..STANDARD[1]
                });
            }
        }
        Self::resolve("zunder", "ZUNDER", &[PATH], &exits, &[])
    }
}

const HOME: Variable = Variable {
    name: "HOME",
    readers: &[Reader::Installer],
    values: "home directory",
    unset: "installation fails",
    empty: "installation fails",
    exception: "Destination is .local/bin under this directory.",
    sensitive: false,
    internal: true,
};

const fn install(status: Status, meaning: &'static str) -> Exit {
    Exit {
        reader: Reader::Installer,
        mode: "standard",
        command: "install",
        status,
        meaning,
    }
}

impl Registry {
    /// The signed scaffold currently has no direct binary environment reads.
    pub fn generated(bin: &str, prefix: &str) -> Result<Self, String> {
        Self::resolve(
            bin,
            prefix,
            &[HOME],
            &[
                STANDARD[0],
                STANDARD[2],
                install(Status::Fixed(0), "installed"),
                install(Status::Fixed(1), "validation failed"),
                install(Status::Fixed(2), "invalid version or unsupported platform"),
                install(
                    Status::ShellExpansion,
                    "missing or empty version or HOME (Dash 2, Bash as sh 1)",
                ),
                install(Status::Forwarded, "command failure"),
            ],
            &[],
        )
    }
}
