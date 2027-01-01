//! Registration and profile editing for tools with their own shell wrappers.
//! Callers supply the wrapper, its aliases and any domain-specific completers.

use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, Result, Write},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
    Powershell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Integration {
    Completion,
    Shell,
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

/// Names become literal words in generated scripts and managed markers.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}

fn powershell(exe: &str) -> bool {
    ["pwsh", "powershell", "pwsh.exe", "powershell.exe"]
        .iter()
        .any(|name| exe.eq_ignore_ascii_case(name))
}

fn filename(path: &str) -> Option<&str> {
    Path::new(path).file_name()?.to_str()
}

impl Shell {
    /// An explicit choice takes precedence over the user's login shell.
    pub fn detect(choice: Option<&str>) -> Result<Self> {
        if let Some(choice) = choice {
            return match choice {
                "bash" => Ok(Self::Bash),
                "fish" => Ok(Self::Fish),
                "powershell" => Ok(Self::Powershell),
                "zsh" => Ok(Self::Zsh),
                _ => Err(invalid("Unsupported shell")),
            };
        }
        let default = env::var("SHELL").unwrap_or_default();
        Ok(
            match filename(&default).map(|name| name.strip_suffix(".exe").unwrap_or(name)) {
                Some("bash") => Self::Bash,
                Some("fish") => Self::Fish,
                Some(exe) if powershell(exe) => Self::Powershell,
                None if cfg!(windows) || env::var_os("PSModulePath").is_some() => Self::Powershell,
                _ => Self::Zsh,
            },
        )
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::Fish => "fish",
            Self::Powershell => "powershell",
            Self::Zsh => "zsh",
        }
    }

    /// Register a named wrapper with the executable's dynamic completer.
    pub fn register(
        self,
        variable: &str,
        tool: &str,
        name: &str,
        out: &mut dyn Write,
    ) -> Result<()> {
        if !valid_name(tool)
            || !valid_name(name)
            || !variable.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            || !variable
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(invalid("Invalid shell registration"));
        }
        let shells = clap_complete::env::Shells::builtins();
        let adapter = shells
            .completer(self.name())
            .ok_or_else(|| invalid("Unsupported shell"))?;
        if self == Self::Zsh {
            writeln!(
                out,
                "if [[ -o interactive ]] && (( ! $+functions[compdef] )); then autoload -Uz compinit && compinit; fi"
            )?;
            writeln!(out, "if (( $+functions[compdef] )); then")?;
        }
        adapter.write_registration(variable, tool, name, tool, out)?;
        if self == Self::Zsh {
            writeln!(out, "fi")?;
        }
        Ok(())
    }

    /// Resolve PowerShell through the caller's executable search policy.
    pub fn profile(
        self,
        home: &Path,
        resolve: impl Fn(&OsStr, &Path, &OsStr) -> PathBuf,
    ) -> Result<PathBuf> {
        let rc = match self {
            Self::Bash => ".bashrc",
            Self::Zsh => ".zshrc",
            Self::Fish => ".config/fish/config.fish",
            Self::Powershell => {
                let default = env::var("SHELL").unwrap_or_default();
                let selected = filename(&default)
                    .filter(|n| powershell(n))
                    .map(|_| default.as_str());
                return powershell_profile(selected, resolve);
            }
        };
        Ok(home.join(rc))
    }

    /// Replace only this tool's marked block. Commands are literal argv words,
    /// never arbitrary script text. Preserve the profile's encoding and newlines.
    pub fn install(
        self,
        file: &Path,
        tool: &str,
        integration: Integration,
        commands: &[&[&str]],
    ) -> Result<()> {
        if !valid_name(tool)
            || commands.is_empty()
            || commands
                .iter()
                .any(|cmd| cmd.is_empty() || cmd.iter().any(|w| !valid_name(w)))
        {
            return Err(invalid("Invalid shell loader"));
        }
        let lines: Vec<_> = commands
            .iter()
            .map(|args| {
                let cmd = args.join(" ");
                match self {
                    Self::Fish => format!("{tool} {cmd} | source"),
                    Self::Powershell => format!("{tool} {cmd} | Out-String | Invoke-Expression"),
                    _ => format!(r#"eval "$({tool} {cmd})""#),
                }
            })
            .collect();
        let label = match integration {
            Integration::Shell => "shell",
            Integration::Completion => "completion",
        };

        // Follow a user's dotfile link without replacing the link itself.
        let path = match fs::symlink_metadata(file) {
            Ok(meta) if meta.is_symlink() => fs::canonicalize(file)?,
            Ok(_) => file.to_owned(),
            Err(err) if err.kind() == io::ErrorKind::NotFound => file.to_owned(),
            Err(err) => return Err(err),
        };
        let original = match fs::metadata(&path) {
            Ok(meta) if meta.is_file() => Some(meta),
            Ok(_) => return Err(invalid("Shell profile is not a regular file")),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => return Err(err),
        };
        let bytes = if original.is_some() {
            fs::read(&path)?
        } else {
            Vec::new()
        };
        let (existing, bom) = decode_profile(&bytes, self == Self::Powershell)?;
        let next = install_block(&existing, tool, label, &lines)?;
        if next == existing {
            return Ok(());
        }

        let parent = path
            .parent()
            .ok_or_else(|| invalid("Missing profile directory"))?;
        fs::create_dir_all(parent)?;
        let mut stage = tempfile::NamedTempFile::new_in(parent)?;
        stage.write_all(&encode_profile(&next, bom))?;
        if let Some(meta) = original {
            if meta.permissions().readonly() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            stage.as_file().set_permissions(meta.permissions())?;
            stage.as_file().sync_all()?;
            if fs::read(&path)? != bytes {
                return Err(invalid("Shell profile changed during installation"));
            }
            stage.persist(path)?;
        } else {
            stage.as_file().sync_all()?;
            stage.persist_noclobber(path)?;
        }
        Ok(())
    }
}

const UTF16_LE: &[u8] = &[0xff, 0xfe];
const UTF16_BE: &[u8] = &[0xfe, 0xff];
const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];

fn decode_profile(bytes: &[u8], powershell: bool) -> Result<(String, &[u8])> {
    if powershell {
        for bom in [UTF16_LE, UTF16_BE] {
            if let Some(text) = bytes.strip_prefix(bom) {
                let (pairs, remainder) = text.as_chunks::<2>();
                if !remainder.is_empty() {
                    return Err(invalid("Incomplete UTF-16 profile"));
                }
                let decode = if bom == UTF16_LE {
                    u16::from_le_bytes
                } else {
                    u16::from_be_bytes
                };
                let units: Vec<_> = pairs.iter().copied().map(decode).collect();
                return Ok((String::from_utf16(&units).map_err(invalid)?, bom));
            }
        }
    }
    let bom = if bytes.starts_with(UTF8_BOM) {
        UTF8_BOM
    } else {
        &[]
    };
    Ok((
        std::str::from_utf8(&bytes[bom.len()..])
            .map_err(invalid)?
            .to_owned(),
        bom,
    ))
}

fn encode_profile(text: &str, bom: &[u8]) -> Vec<u8> {
    let mut bytes = bom.to_vec();
    match bom {
        UTF16_LE => bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes)),
        UTF16_BE => bytes.extend(text.encode_utf16().flat_map(u16::to_be_bytes)),
        _ => bytes.extend_from_slice(text.as_bytes()),
    }
    bytes
}

fn install_block(existing: &str, tool: &str, label: &str, lines: &[String]) -> Result<String> {
    let nl = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let start = format!("# >>> {tool} {label} >>>");
    let end = format!("# <<< {tool} {label} <<<");
    let legacy_start = format!("# >>> {tool} shell-init >>>");
    let legacy_end = format!("# <<< {tool} shell-init <<<");
    let block = format!("{start}{nl}{}{nl}{end}{nl}", lines.join(nl));
    let mut next = String::new();
    let mut inserted = false;
    let mut closing = None;
    for raw in existing.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        let open = line == start || (label == "shell" && line == legacy_start);
        let close = line == end || (label == "shell" && line == legacy_end);
        if let Some(marker) = closing {
            if line == marker {
                closing = None;
            } else if open || close || line.starts_with("# >>> ") || line.starts_with("# <<< ") {
                return Err(invalid("Nested or mismatched shell integration block"));
            }
        } else if close {
            return Err(invalid("Incomplete shell integration block"));
        } else if open {
            closing = Some(if line == start {
                end.as_str()
            } else {
                legacy_end.as_str()
            });
            if !inserted {
                next.push_str(&block);
                inserted = true;
            }
        } else {
            next.push_str(raw);
        }
    }
    if closing.is_some() {
        return Err(invalid("Incomplete shell integration block"));
    }
    if !inserted {
        if !next.is_empty() {
            if !next.ends_with('\n') {
                next.push_str(nl);
            }
            next.push_str(nl);
        }
        next.push_str(&block);
    }
    Ok(next)
}

fn powershell_profile(
    selected: Option<&str>,
    resolve: impl Fn(&OsStr, &Path, &OsStr) -> PathBuf,
) -> Result<PathBuf> {
    let query =
        "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); [Console]::Write($PROFILE)";
    // SHELL is commonly unset on Windows. Locate the edition that launched this
    // process rather than using the first installed edition's profile.
    let mut probe = query.to_owned();
    if cfg!(windows) && selected.is_none() {
        probe = format!(
            r#"
$caller = Get-CimInstance Win32_Process -Filter 'ProcessId = {pid}' -ErrorAction SilentlyContinue
if ($caller) {{
    $shell = Get-Process -Id $caller.ParentProcessId -ErrorAction SilentlyContinue
    if ($shell.ProcessName -in 'pwsh','powershell' -and $shell.Path -ne (Get-Process -Id $PID).Path) {{
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        $profilePath = & $shell.Path -NoLogo -NoProfile -NonInteractive -Command '{query}'
        [Console]::Write($profilePath)
        exit $LASTEXITCODE
    }}
}}
{query}"#,
            pid = std::process::id()
        );
    }
    let candidates: &[&str] = match selected.as_ref() {
        Some(exe) => std::slice::from_ref(exe),
        None => &["pwsh", "powershell"],
    };
    for exe in candidates {
        let search = env::var_os("PATH").unwrap_or_default();
        let program = resolve(exe.as_ref(), &env::current_dir()?, &search);
        let out = match std::process::Command::new(program)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &probe,
            ])
            .output()
        {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            result => result?,
        };
        if !out.status.success() {
            return Err(io::Error::other(format!(
                "Cannot determine PowerShell profile with {exe}"
            )));
        }
        let file = PathBuf::from(String::from_utf8(out.stdout).map_err(invalid)?);
        if !file.is_absolute() {
            return Err(invalid("PowerShell returned an invalid profile path"));
        }
        return Ok(file);
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "PowerShell is required to locate $PROFILE",
    ))
}
