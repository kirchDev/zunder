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

const fn override_input(
    name: &'static str,
    values: &'static str,
    fallback: &'static str,
    exception: &'static str,
) -> Variable {
    Variable {
        name,
        values,
        unset: fallback,
        empty: fallback,
        exception,
        internal: false,
        ..HOME
    }
}

const ACTION_PLATFORM: Variable = Variable {
    name: "_ZUNDER_GIS_PLATFORM",
    values: "runner OS and architecture",
    unset: "native platform",
    empty: "native platform",
    exception: "Set by the GitHub Action.",
    ..HOME
};

const GIS: &[Variable] = &[
    ACTION_PLATFORM,
    Variable {
        sensitive: true,
        ..override_input(
            "GH_TOKEN",
            "GitHub token",
            "curl",
            "The Action uses gh for default GitHub endpoints when the token is nonempty.",
        )
    },
    override_input(
        "GITIGNORE_SYNC_INSTALL_DIR",
        "directory",
        "$HOME/.local/bin",
        "--dir takes precedence. Relative paths use the working directory.",
    ),
    override_input(
        "GITIGNORE_SYNC_VERSION",
        "latest or a listed version",
        "latest",
        "An explicit version takes precedence.",
    ),
    override_input(
        "GITIGNORE_SYNC_API_URL",
        "release API base URL",
        "GitHub API",
        "Used for latest release lookup.",
    ),
    override_input(
        "GITIGNORE_SYNC_RELEASE_URL",
        "release base URL",
        "GitHub releases",
        "Used for release assets, including checksums and signatures.",
    ),
];

const BUMPTHIS: &[Variable] = &[
    Variable {
        name: "_ZUNDER_BUMPTHIS_PLATFORM",
        exception: "The Action uses the requested version for the download directory.",
        ..ACTION_PLATFORM
    },
    override_input(
        "BUMPTHIS_ASSET_BASE_URL",
        "asset base URL",
        "GitHub releases",
        "The Action can use a mirror. The product tag still identifies the release.",
    ),
];

impl Registry {
    /// Resolve a signed scaffold from its validated repository, binary and environment prefix.
    pub fn generated(repository: &str, bin: &str, prefix: &str) -> Result<Self, String> {
        fn component(s: &str) -> bool {
            s.len() <= 128
                && s.starts_with(|c: char| c.is_ascii_alphanumeric())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        }
        if !repository
            .split_once('/')
            .is_some_and(|(owner, name)| component(owner) && component(name))
        {
            return Err("Installer: invalid product repository".into());
        }
        // The installer selects compatibility behavior by both names, independently of env.
        let profile = match (repository, bin) {
            ("kirchDev/gitignore-sync", "gitignore-sync") => GIS,
            ("kirchDev/bumpthis", "bumpthis") => BUMPTHIS,
            _ => &[],
        };
        let mut inputs = vec![HOME, PWD, COMPLETE, INDEX, SEPARATOR];
        inputs.extend_from_slice(profile);
        Self::resolve(
            bin,
            prefix,
            &inputs,
            &[
                STANDARD[0],
                STANDARD[2],
                install(Status::Fixed(0), "installed or help"),
                install(
                    Status::Fixed(1),
                    "validation failed (including --dir= for a listed release and --version=) or interruption handled by the INT, HUP or TERM trap",
                ),
                install(
                    Status::ShellExpansion,
                    "missing or empty HOME or separate argument to --dir or --version (Dash 2, Bash as sh 1)",
                ),
                install(Status::Forwarded, "command failure"),
            ],
            &[],
        )
    }
}
