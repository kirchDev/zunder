use crate::{product::Product, scaffold};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Error, ErrorKind},
    path::Path,
};

pub const STATE: &str = ".zunder/state.json";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    schema: u32,
    generator: String,
    revision: String,
    scaffold: String,
    checksums: BTreeMap<String, String>,
}

impl State {
    fn supported(&self) -> bool {
        let hex =
            |text: &str, len| text.len() == len && text.bytes().all(|b| b.is_ascii_hexdigit());
        self.schema == 1
            && self.generator.parse::<zunder_update::Version>().is_ok()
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

pub fn read(root: &Path, path: &str) -> io::Result<Option<Image>> {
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
    Ok(Some(Image {
        text: fs::read_to_string(file).map_err(|e| Error::other(format!("{path}: {e}")))?,
        mode,
    }))
}

pub struct Plan {
    entries: Vec<Entry>,
    changes: Vec<String>,
    conflicts: Vec<String>,
    signing: bool,
    baseline: BTreeMap<String, String>,
    state: State,
}

impl Plan {
    pub fn read(root: &Path) -> io::Result<Self> {
        let old = read(root, STATE)?;
        let mut conflicts = vec![];
        let baseline = match &old {
            None => BTreeMap::new(),
            Some(image) => match serde_json::from_str::<State>(&image.text) {
                Ok(s) if s.supported() => s.checksums,
                _ => {
                    conflicts.push(STATE.into());
                    BTreeMap::new()
                }
            },
        };
        let cargo = read(root, "Cargo.toml")?.ok_or_else(|| Error::other("missing Cargo.toml"))?;
        // A broken generated table is a conflict. Still plan the other paths
        // when the descriptor outside that table is readable.
        let product = Product::parse(&cargo.text).or_else(|error| {
            let Some((prefix, rest)) = cargo.text.split_once("# zunder:begin binstall\n") else {
                return Err(error);
            };
            let Some((_, suffix)) = rest.split_once("# zunder:end binstall\n") else {
                return Err(error);
            };
            Product::parse(&format!("{prefix}{suffix}"))
        })?;
        let key = product.public_key.as_deref();
        let mut plan = Self {
            entries: vec![],
            changes: vec![],
            conflicts,
            signing: key.is_some(),
            baseline,
            state: State {
                schema: 1,
                generator: env!("CARGO_PKG_VERSION").into(),
                revision: scaffold::REVISION.into(),
                scaffold: scaffold::digest(),
                checksums: BTreeMap::new(),
            },
        };
        plan.section(
            "Cargo.toml",
            Some(cargo),
            "binstall",
            "",
            key.map(|k| product.binstall(k)),
        );
        let trust = match key {
            Some(k) => format!("Some(\"{k}\")"),
            None => "None".into(),
        };
        let identity = format!(
            "pub const PUBLIC_KEY: Option<&str> = {trust};\npub const REPOSITORY: &str = {:?};\npub const TAG_PREFIX: &str = {:?};\npub const BIN: &str = {:?};\npub const NPM: &str = {:?};\npub const ENV: &str = {:?};\n",
            product.repository, product.tag_prefix, product.bin, product.npm, product.env
        );
        for (path, wanted) in [
            ("src/release.rs", Some(identity)),
            ("install.sh", key.map(|k| product.installer(k))),
            (
                "release.pub",
                key.map(|k| {
                    format!(
                        "untrusted comment: {} release public key\n{k}\n",
                        product.bin
                    )
                }),
            ),
            (
                "scripts/check.sh",
                Some(include_str!("../templates/check.sh.in").into()),
            ),
        ] {
            let current = read(root, path)?;
            if plan.compare(
                path,
                current.as_ref().map(|i| i.text.as_str()),
                wanted.as_deref(),
            ) {
                plan.record(path, current, wanted);
            }
        }
        for (path, stub) in [
            (
                ".github/workflows/ci.yml",
                include_str!("../../../.github/workflows/ci.yml"),
            ),
            (
                ".github/workflows/release.yml",
                include_str!("../../../.github/workflows/release.yml"),
            ),
            (
                ".github/workflows/codeql.yml",
                include_str!("../../../.github/workflows/codeql.yml"),
            ),
            (
                ".github/workflows/promotion-pr.yml",
                include_str!("../../../.github/workflows/promotion-pr.yml"),
            ),
        ] {
            let (header, jobs) = stub.split_once("\njobs:\n").unwrap();
            plan.section(
                path,
                read(root, path)?,
                "jobs",
                &format!("{header}\njobs:\n"),
                Some(jobs.into()),
            );
        }
        plan.section(
            ".github/dependabot.yml",
            read(root, ".github/dependabot.yml")?,
            "cargo",
            "version: 2\nupdates:\n",
            Some(include_str!("../templates/dependabot.yml.in").into()),
        );
        let bytes = serde_json::to_string_pretty(&plan.state)? + "\n";
        if old.as_ref().map(|i| &i.text) != Some(&bytes) {
            plan.changes.push(STATE.into());
        }
        plan.record(STATE, old, Some(bytes));
        Ok(plan)
    }

    fn compare(&mut self, id: &str, current: Option<&str>, wanted: Option<&str>) -> bool {
        if let Some(text) = wanted {
            self.state.checksums.insert(id.into(), checksum(text));
        }
        if current == wanted {
            return true;
        }
        if current.map(checksum).as_ref() != self.baseline.get(id) {
            self.conflicts.push(id.into());
            return false;
        }
        self.changes.push(id.into());
        true
    }

    fn record(&mut self, path: &str, before: Option<Image>, text: Option<String>) {
        let mode = before
            .as_ref()
            .map(|i| i.mode)
            .unwrap_or(if path.ends_with(".sh") { 0o755 } else { 0o644 });
        self.entries.push(Entry {
            path: path.into(),
            before,
            after: text.map(|text| Image { text, mode }),
        });
    }

    fn section(
        &mut self,
        path: &str,
        file: Option<Image>,
        name: &str,
        header: &str,
        body: Option<String>,
    ) {
        let id = format!("{path}#{name}");
        let begin = format!("# zunder:begin {name}\n");
        let end = format!("# zunder:end {name}\n");
        let text = file.as_ref().map_or(header, |i| &i.text);
        let wanted = body.map(|b| format!("{begin}{b}{end}"));
        let (prefix, current, suffix) = match text.split_once(&begin) {
            Some((prefix, rest))
                if (prefix.is_empty() || prefix.ends_with('\n'))
                    && text.matches(&begin).count() == 1
                    && text.matches(&end).count() == 1 =>
            {
                let Some((_, suffix)) = rest.split_once(&end) else {
                    self.conflicts.push(id);
                    return;
                };
                (
                    prefix,
                    Some(&text[prefix.len()..text.len() - suffix.len()]),
                    suffix,
                )
            }
            None if !text.contains("# zunder:")
                && (file.is_none()
                    || (path == "Cargo.toml" && !text.contains("[package.metadata.binstall"))) =>
            {
                (text, None, "")
            }
            _ => {
                self.conflicts.push(id);
                return;
            }
        };
        if !self.compare(&id, current, wanted.as_deref()) {
            return;
        }
        let separator = if !prefix.ends_with('\n') && wanted.is_some() && !prefix.is_empty() {
            "\n"
        } else {
            ""
        };
        let next = format!("{prefix}{separator}{}{suffix}", wanted.unwrap_or_default());
        self.record(path, file, Some(next));
    }

    pub fn report(&self) -> bool {
        if !self.signing {
            println!("signing incomplete");
        }
        for change in &self.changes {
            println!("change {change}");
        }
        for conflict in &self.conflicts {
            println!("conflict {conflict}");
        }
        if self.changes.is_empty() && self.conflicts.is_empty() {
            println!("current");
            return false;
        }
        true
    }

    pub fn apply(&self, root: &Path) -> io::Result<bool> {
        self.report();
        if !self.conflicts.is_empty() {
            return Ok(true);
        }
        crate::transaction::apply(root, &self.entries)?;
        Ok(false)
    }
}
