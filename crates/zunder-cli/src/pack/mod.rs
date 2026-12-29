mod action;
mod formula;
mod npm;
use crate::{destination, plan, transaction, writer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Cursor, Error, Read},
    path::{Path, PathBuf},
    time::Instant,
};
use zunder_update::{BuildIdentity, Client, Response, Transport};

#[derive(clap::Args)]
pub struct Pack {
    project: PathBuf,
    destination: PathBuf,
    #[arg(long)]
    version: String,
    #[arg(long)]
    tag: String,
    #[arg(long)]
    assets: PathBuf,
    /// Existing tap formula whose handwritten Ruby must be retained.
    #[arg(long)]
    formula: Option<PathBuf>,
    /// Repeat for every required release archive.
    #[arg(long, required = true)]
    target: Vec<String>,
}

const PLATFORMS: [(&str, &str, &str); 5] = [
    ("x86_64-unknown-linux-musl", "linux", "x64"),
    ("aarch64-unknown-linux-musl", "linux", "arm64"),
    ("x86_64-apple-darwin", "darwin", "x64"),
    ("aarch64-apple-darwin", "darwin", "arm64"),
    ("x86_64-pc-windows-msvc", "win32", "x64"),
];

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// Freeze the signed index across targets. Only the current archive needs to
// stay in memory, and the same buffer supplies verification and its URL digest.
struct Assets<'a> {
    root: &'a Path,
    index: BTreeMap<String, Vec<u8>>,
    archives: BTreeMap<String, String>,
}

impl Transport for &mut Assets<'_> {
    type Body = Cursor<Vec<u8>>;
    fn get(&mut self, url: &str, _: Instant) -> Result<Response<Self::Body>, zunder_update::Error> {
        let name = url.rsplit('/').next().unwrap();
        let data = if let Some(bytes) = self.index.get(name) {
            bytes.clone()
        } else {
            let path = self.root.join(name);
            let limit = if name.ends_with(".tar.gz") {
                64 << 20
            } else {
                1 << 20
            };
            let mut bytes = Vec::new();
            if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                return Err(Error::other(format!("missing or invalid {name}")).into());
            }
            fs::File::open(path)?
                .take(limit + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > limit {
                return Err(Error::other(format!("{name} too large")).into());
            }
            if name.starts_with("SHA256SUMS") {
                self.index.insert(name.into(), bytes.clone());
            } else if name.ends_with(".tar.gz") {
                self.archives.insert(name.into(), digest(&bytes));
            }
            bytes
        };
        Ok(Response::Ok {
            length: Some(data.len() as u64),
            body: Cursor::new(data),
        })
    }
}

struct Stage<'a> {
    root: &'a Path,
    files: BTreeMap<String, Value>,
}
impl Stage<'_> {
    fn write(&mut self, name: &str, data: impl AsRef<[u8]>, mode: u32) -> io::Result<()> {
        use std::io::Write;
        let path = self.root.join(name);
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut file = fs::File::create_new(path)?;
        let bytes = data.as_ref();
        file.write_all(bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.sync_all()?;
        self.files.insert(
            name.into(),
            json!({"sha256":digest(bytes),"mode":mode,"size":bytes.len()}),
        );
        Ok(())
    }
}

impl Pack {
    pub fn stage(&self) -> io::Result<()> {
        let _lock = writer::existing(&self.project, true)?;
        if transaction::pending(&self.project)? {
            return Err(Error::other("pending project recovery"));
        }
        let p = plan::Plan::release(&self.project)?;
        let expected = match p.repository.as_str() {
            "kirchDev/gitignore-sync" => Some((
                "gitignore-sync",
                "@kirchdev/gitignore-sync",
                "GITIGNORE_SYNC",
                "v",
            )),
            "kirchDev/forgemap" => Some(("forgemap", "forgemap", "FORGEMAP", "v")),
            "kirchDev/bumpthis" => Some(("bumpthis", "bumpthis", "BUMPTHIS", "bumpthis-v")),
            _ => None,
        };
        if expected.is_some_and(|fields| {
            fields
                != (
                    p.bin.as_str(),
                    p.npm.as_str(),
                    p.env.as_str(),
                    p.tag_prefix.as_str(),
                )
        }) {
            return Err(Error::other(
                "descriptor disagrees with published product identity",
            ));
        }
        let key = p
            .public_key
            .as_deref()
            .ok_or_else(|| Error::other("missing public-key"))?;
        let build =
            BuildIdentity::release(&p.version, Some(&self.version)).map_err(Error::other)?;
        if self.tag != format!("{}{}", p.tag_prefix, self.version) {
            return Err(Error::other("tag does not match product and version"));
        }
        let name = self
            .destination
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| Error::other("invalid destination"))?;
        destination::create(&self.destination, name, |root| {
            let mut stage = Stage {
                root,
                files: BTreeMap::new(),
            };
            let mut assets = Assets {
                root: &self.assets,
                index: BTreeMap::new(),
                archives: BTreeMap::new(),
            };
            let mut deps = BTreeMap::new();
            let npm = self.npm(&p)?;
            for target in &self.target {
                let &(_, os, cpu) = PLATFORMS
                    .iter()
                    .find(|t| t.0 == target)
                    .ok_or_else(|| Error::other(format!("unsupported target {target}")))?;
                if p.bin == "gitignore-sync" && os == "win32" {
                    return Err(Error::other("unsupported gitignore-sync target"));
                }
                let platform = format!("{os}-{cpu}");
                let name = format!("@kirchdev/{}-{platform}", p.bin);
                if deps.insert(name.clone(), &self.version).is_some() {
                    return Err(Error::other(format!("duplicate target {target}")));
                }
                let identity =
                    zunder_update::Product::new(&p.repository, &p.bin, target, &p.tag_prefix)
                        .map_err(Error::other)?;
                let verified = Client::new(&identity, &mut assets)
                    .download(build.version(), key)
                    .map_err(|e| Error::other(format!("{}-{target}.tar.gz: {e}", p.bin)))?;
                let ext = if os == "win32" { ".exe" } else { "" };
                stage.write(
                    &format!("npm/{platform}/bin/{}{ext}", p.bin),
                    verified.executable(),
                    0o755,
                )?;
                npm.native(&mut stage, &p, &name, os, cpu)?;
            }
            npm.launcher(&mut stage, &p, deps)?;
            self.formula(&p, build.version(), &assets.archives, &mut stage)?;
            stage.write("install.sh", p.installer(key), 0o755)?;
            stage.write("binstall.toml", p.binstall(key), 0o644)?;
            self.action(&p, &mut stage)?;
            let inventory = json!({"product":p.bin,"version":self.version,"tag":self.tag,"archives":assets.archives,"files":stage.files});
            stage.write(
                "inventory.json",
                serde_json::to_vec_pretty(&inventory)?,
                0o644,
            )
        })
    }
}
