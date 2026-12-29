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
        for command in ["new", "pack", "status", "sync"] {
            exits.push(Exit {
                command,
                ..STANDARD[0]
            });
            exits.push(Exit {
                command,
                ..STANDARD[2]
            });
            if matches!(command, "status" | "sync") {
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
    exception: "Required before options. Default destination is .local/bin under this directory.",
    sensitive: false,
    internal: true,
};

const PWD: Variable = Variable {
    name: "PWD",
    values: "shell working directory",
    unset: "initialized by the shell",
    empty: "initialized by the shell",
    exception: "Used to resolve relative installation directories.",
    ..HOME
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

const COMPLETE: Variable = Variable {
    name: "<BIN>_COMPLETE",
    readers: &[Reader::Binary],
    values: "bash, zsh, fish or powershell",
    unset: "normal dispatch",
    empty: "normal dispatch",
    exception: "0 disables completion. Any other unknown shell is an error.",
    sensitive: false,
    internal: false,
};

const INDEX: Variable = Variable {
    name: "_CLAP_COMPLETE_INDEX",
    values: "zero-based word index",
    unset: "last word",
    empty: "last word",
    exception: "Bash and Zsh only. An index past the next word is an error.",
    internal: true,
    ..COMPLETE
};

const SEPARATOR: Variable = Variable {
    name: "_CLAP_IFS",
    values: "separator between suggestions",
    unset: "newline",
    empty: "no separator",
    exception: "Bash and Zsh only.",
    internal: true,
    ..COMPLETE
};

impl Registry {
    /// The signed scaffold enables dynamic completion and installs under HOME.
    pub fn generated(bin: &str, prefix: &str) -> Result<Self, String> {
        Self::resolve(
            bin,
            prefix,
            &[HOME, PWD, COMPLETE, INDEX, SEPARATOR],
            &[
                STANDARD[0],
                STANDARD[2],
                install(Status::Fixed(0), "installed or help"),
                install(Status::Fixed(1), "validation failed"),
                install(
                    Status::ShellExpansion,
                    "missing or empty HOME or option argument (Dash 2, Bash as sh 1)",
                ),
                install(Status::Forwarded, "command failure"),
            ],
            &[],
        )
    }
}
