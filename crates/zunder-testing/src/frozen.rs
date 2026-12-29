//! Offline replay of the reviewed Linux cases in scripts/check-fixtures.ts.
use crate::{Case, Fault, FileState, Observation, process::Session};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::read::GzDecoder;
use rustix::fs::OFlags;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};

/// Owns the temporary, pin-verified executable for a single tool.
pub struct Frozen {
    _root: tempfile::TempDir,
    binary: PathBuf,
    cases: BTreeMap<String, Case>,
}

fn json(text: &str) -> Result<Value, Fault> {
    serde_json::from_str(text).map_err(|_| Fault::Input)
}

fn unpack(tool: &str, cache: &Path, bin: &Path) -> Result<(), Fault> {
    let name = format!("{tool}-x86_64-unknown-linux-musl.tar.gz");
    let pins = json(include_str!("../../../fixtures/releases.json"))?;
    let pin = &pins[&name];
    let size = pin["size"]
        .as_u64()
        .filter(|n| (1..=10_000_000).contains(n))
        .ok_or(Fault::Input)?;
    let file = File::options()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(cache.join(&name))
        .map_err(|_| Fault::Input)?;
    if !file.metadata()?.is_file() {
        return Err(Fault::Input);
    }
    let mut bytes = Vec::new();
    file.take(size + 1).read_to_end(&mut bytes)?;
    let digest = crate::release::digest(&bytes);
    if bytes.len() as u64 != size || pin["sha256"] != digest {
        return Err(Fault::Integrity);
    }
    let mut archive = tar::Archive::new(GzDecoder::new(bytes.as_slice()).take(32 << 20));
    let mut entries = archive.entries()?;
    let mut entry = entries.next().ok_or(Fault::Integrity)??;
    let h = entry.header();
    let inventory = json(include_str!("../../../fixtures/expected/archives.json"))?;
    if !h.entry_type().is_file()
        || h.path_bytes() != tool.as_bytes()
        || inventory[&name]
            != json!({"path":tool,"type":"file","mode":format!("{:o}",h.mode()?),"size":h.size()?,"mtime":h.mtime()?})
    {
        return Err(Fault::Integrity);
    }
    let mut out = File::create_new(bin)?;
    if std::io::copy(&mut entry, &mut out)? != entry.size() || entries.next().is_some() {
        return Err(Fault::Integrity);
    }
    out.set_permissions(fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn bytes(value: &Value) -> Result<Vec<u8>, Fault> {
    if let Some(text) = value.as_str() {
        return Ok(text.as_bytes().into());
    }
    STANDARD
        .decode(value["base64"].as_str().ok_or(Fault::Input)?)
        .map_err(|_| Fault::Input)
}

fn file(value: &Value) -> Result<FileState, Fault> {
    Ok(FileState {
        content: bytes(&value["content"])?,
        mode: u32::from_str_radix(value["mode"].as_str().ok_or(Fault::Input)?, 8)
            .map_err(|_| Fault::Input)?,
    })
}

fn load_case(tool: &str, name: &str, all: &Value) -> Result<Case, Fault> {
    let row = &all[format!("{tool} {name}")];
    let stdout = if name == "mcp" {
        let lines = row["stdout"]
            .as_array()
            .filter(|a| a.len() == 3)
            .ok_or(Fault::Input)?;
        let mut transcript = Vec::new();
        for line in lines {
            transcript.extend(
                line.as_str()
                    .filter(|s| s.ends_with('\n'))
                    .ok_or(Fault::Input)?
                    .as_bytes(),
            );
        }
        transcript
    } else {
        bytes(&row["stdout"])?
    };
    let mut expected = Observation {
        stdout,
        stderr: bytes(&row["stderr"])?,
        status: row["status"]
            .as_u64()
            .filter(|n| *n <= 255)
            .ok_or(Fault::Input)? as i32,
        ..Default::default()
    };
    let mut files = BTreeMap::new();
    for change in row["changes"].as_array().ok_or(Fault::Input)? {
        let path = PathBuf::from(change["path"].as_str().ok_or(Fault::Input)?);
        if !change.get("before").ok_or(Fault::Input)?.is_null() {
            files.insert(path.clone(), file(&change["before"])?);
        }
        let after = change.get("after").ok_or(Fault::Input)?;
        let state = if after.is_null() {
            None
        } else {
            Some(file(after)?)
        };
        if files.get(&path) == state.as_ref() || expected.changes.insert(path, state).is_some() {
            return Err(Fault::Input);
        }
    }
    let mut case = Case::new(tool, name, expected);
    case.stdin = bytes(&row["stdin"])?;
    case.files = files;
    case.git = true;
    let args: &[&str] = match (tool, name) {
        ("forgemap", "init" | "exists") => &["config", "init"],
        ("forgemap", "mcp") => &["mcp", "--config", "forgemap.config.yaml"],
        ("bumpthis", "mcp") => &["mcp"],
        ("bumpthis", "bare") => &[],
        ("bumpthis", "next") => &["next"],
        ("bumpthis", "invalid") => &["next", "--invalid"],
        ("gitignore-sync", "sync" | "unmanaged") => &["sync"],
        ("gitignore-sync", "verbose") => &["--verbose", "sync"],
        ("gitignore-sync", "version") => &["-v"],
        _ => return Err(Fault::Input),
    };
    case.args = args.iter().map(|s| s.to_string()).collect();
    if tool == "forgemap" && name != "init" {
        let content = b"root: '.'\ndefaultForge: github\nforges:\n  github:\n    type: github\n    host: github.com\n    dir: comGithub\n";
        case.files.insert(
            "forgemap.config.yaml".into(),
            FileState {
                content: content.into(),
                mode: 0o644,
            },
        );
    }
    if name == "verbose" {
        case.files.insert(
            ".gitignore".into(),
            file(&all["gitignore-sync sync"]["changes"][0]["before"])?,
        );
    }
    if name == "unmanaged" {
        case.files.insert(
            ".gitignore".into(),
            FileState {
                content: b"local\n".to_vec(),
                mode: 0o644,
            },
        );
    }
    for (key, value) in [
        ("LC_ALL", "C"),
        ("TZ", "UTC"),
        ("NO_COLOR", "1"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_AUTHOR_NAME", "Fixture"),
        ("GIT_COMMITTER_NAME", "Fixture"),
        ("GIT_AUTHOR_EMAIL", "fixture@example.invalid"),
        ("GIT_COMMITTER_EMAIL", "fixture@example.invalid"),
        ("GIT_AUTHOR_DATE", "2020-01-01T00:00:00Z"),
        ("GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z"),
    ] {
        case.env.insert(key.into(), value.into());
    }
    Ok(case)
}

impl Frozen {
    pub fn load(tool: &str, cache: &Path) -> Result<Self, Fault> {
        let all = json(include_str!("../../../fixtures/expected/cases.json"))?;
        let names: &[&str] = match tool {
            "forgemap" => &["init", "exists", "mcp"],
            "bumpthis" => &["mcp", "next", "bare", "invalid"],
            "gitignore-sync" if all["gitignore-sync mcp"] == "unsupported" => {
                &["version", "verbose", "sync", "unmanaged"]
            }
            _ => return Err(Fault::Input),
        };
        let mut cases = BTreeMap::new();
        for name in names {
            cases.insert(name.to_string(), load_case(tool, name, &all)?);
        }
        let root = tempfile::tempdir()?;
        let binary = root.path().join(tool);
        unpack(tool, cache, &binary)?;
        Ok(Self {
            _root: root,
            binary,
            cases,
        })
    }
    pub fn binary(&self) -> &Path {
        &self.binary
    }
    pub fn cases(&self) -> &BTreeMap<String, Case> {
        &self.cases
    }
}

pub(crate) fn init_git(cmd: &Command, case: &Case) -> Result<(), Fault> {
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-f", "."],
        &["commit", "--allow-empty", "-qm", "chore: base"],
        &["tag", "v1.2.3"],
        &["commit", "--allow-empty", "-qm", "feat: sample"],
    ] {
        let mut git = Command::new("/usr/bin/git");
        git.current_dir(cmd.get_current_dir().unwrap())
            .env_clear()
            .envs(cmd.get_envs().filter_map(|(k, v)| v.map(|v| (k, v))))
            .args(args);
        if Session::spawn(&mut git, case.timeout)?.finish()?.status != 0 {
            return Err(Fault::Input);
        }
    }
    Ok(())
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[ignore = "requires ZUNDER_FIXTURE_CACHE containing the pinned releases"]
fn legacy_gitignore_sync_rejects_mcp() {
    let cache = std::env::var_os("ZUNDER_FIXTURE_CACHE").expect("missing fixture cache");
    let frozen = Frozen::load("gitignore-sync", Path::new(&cache)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(frozen.binary());
    cmd.env_clear()
        .env("HOME", dir.path())
        .env("TMPDIR", dir.path())
        .current_dir(dir.path())
        .arg("mcp");
    let run = Session::spawn(&mut cmd, std::time::Duration::from_secs(10))
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(run.status, 2);
    assert!(run.stdout.is_empty());
    assert!(String::from_utf8_lossy(&run.stderr).contains("unrecognized subcommand 'mcp'"));
}
