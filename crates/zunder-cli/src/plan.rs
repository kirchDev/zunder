use crate::{brand, product::Product, scaffold};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Error, ErrorKind},
    path::Path,
};
use toml::Spanned;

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

fn read_bytes(root: &Path, path: &str) -> io::Result<Option<(Vec<u8>, u32)>> {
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
    let bytes = fs::read(file).map_err(|e| Error::new(e.kind(), format!("{path}: {e}")))?;
    Ok(Some((bytes, mode)))
}

pub fn read(root: &Path, path: &str) -> io::Result<Option<Image>> {
    let Some((bytes, mode)) = read_bytes(root, path)? else {
        return Ok(None);
    };
    let text = String::from_utf8(bytes)
        .map_err(|_| Error::new(ErrorKind::InvalidData, format!("invalid UTF-8 in {path}")))?;
    Ok(Some(Image { text, mode }))
}

fn manifest(root: &Path) -> io::Result<(Product, Option<Image>)> {
    let (bytes, mode) =
        read_bytes(root, "Cargo.toml")?.ok_or_else(|| Error::other("missing Cargo.toml"))?;
    let parsed = str::from_utf8(&bytes)
        .map_err(|_| Error::other("invalid UTF-8 in Cargo.toml"))
        .and_then(Product::parse);
    match parsed {
        Ok(product) => {
            let text = String::from_utf8(bytes).map_err(Error::other)?;
            Ok((product, Some(Image { text, mode })))
        }
        Err(error) => {
            // Recover only enough to report the remaining conflicts. Never
            // stage a manifest reconstructed from partial or lossy text.
            let text = String::from_utf8_lossy(&bytes);
            let Some((prefix, rest)) = text.split_once("# zunder:begin binstall\n") else {
                return Err(error);
            };
            let Some((_, suffix)) = rest.split_once("# zunder:end binstall\n") else {
                return Err(error);
            };
            Ok((Product::parse(&format!("{prefix}{suffix}"))?, None))
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    package: Package,
    workspace: Option<Workspace>,
}

#[derive(Deserialize)]
struct Workspace {
    package: Option<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: Option<Spanned<String>>,
    #[serde(rename = "rust-version")]
    minimum: Option<Spanned<toml::Value>>,
}

#[derive(Deserialize)]
struct ToolchainFile {
    toolchain: Toolchain,
}

#[derive(Deserialize)]
struct Toolchain {
    channel: Spanned<toml::Value>,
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
        Self::inspect(root).map(|(plan, _)| plan)
    }

    pub fn release(root: &Path) -> io::Result<Product> {
        let (plan, product) = Self::inspect(root)?;
        if let Some(path) = plan.conflicts.first().or(plan.changes.first()) {
            return Err(Error::other(format!(
                "{path} is out of sync; run zunder sync"
            )));
        }
        Ok(product)
    }

    fn inspect(root: &Path) -> io::Result<(Self, Product)> {
        let mut conflicts = vec![];
        let old = match read(root, STATE) {
            Err(e) if e.kind() == ErrorKind::InvalidData => {
                conflicts.push(STATE.into());
                None
            }
            result => result?,
        };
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
        let (product, cargo) = manifest(root)?;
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
        if let Some(cargo) = cargo {
            let stale = product.validate_target(root)?;
            let mut text = plan
                .section(
                    "Cargo.toml",
                    Some(&cargo),
                    "binstall",
                    "",
                    key.map(|k| product.binstall(k)),
                )
                .unwrap_or_else(|| cargo.text.clone());
            plan.minimum(root, &mut text, stale)?;
            plan.record("Cargo.toml", Some(cargo), Some(text));
        } else {
            plan.conflicts.push("Cargo.toml#binstall".into());
        }
        plan.toolchain(root)?;
        let trust = match key {
            Some(k) => format!("Some(\"{k}\")"),
            None => "None".into(),
        };
        let identity = format!(
            "pub const PUBLIC_KEY: Option<&str> = {trust};\npub const REPOSITORY: &str = {:?};\npub const TAG_PREFIX: &str = {:?};\npub const BIN: &str = {:?};\npub const NPM: &str = {:?};\npub const ENV: &str = {:?};\n",
            product.repository, product.tag_prefix, product.bin, product.npm, product.env
        );
        let mut check = include_str!("../templates/check.sh.in").to_owned();
        if let Some(source) = brand::generate(root, plan.baseline.contains_key(brand::OUTPUT))? {
            plan.output(root, brand::OUTPUT, None, Some(source))?;
            check.push_str("zunder status\n");
        }
        for (path, wanted) in [
            ("deny.toml", Some(include_str!("../../../deny.toml").into())),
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
            ("scripts/check.sh", Some(check)),
        ] {
            plan.output(root, path, None, wanted)?;
        }
        for &(path, content) in scaffold::SITE {
            plan.output(root, path, None, Some(content.into()))?;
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
            plan.output(
                root,
                path,
                Some(("jobs", &format!("{header}\njobs:\n"))),
                Some(jobs.into()),
            )?;
        }
        plan.output(
            root,
            ".github/dependabot.yml",
            Some(("cargo", "version: 2\nupdates:\n")),
            Some(include_str!("../templates/dependabot.yml.in").into()),
        )?;
        let bytes = serde_json::to_string_pretty(&plan.state)? + "\n";
        if old.as_ref().map(|i| &i.text) != Some(&bytes) {
            plan.changes.push(STATE.into());
        }
        plan.record(STATE, old, Some(bytes));
        Ok((plan, product))
    }

    fn minimum(
        &mut self,
        root: &Path,
        text: &mut String,
        stale: Vec<std::path::PathBuf>,
    ) -> io::Result<()> {
        const WANTED: &str = env!("CARGO_PKG_RUST_VERSION");
        let doc: Manifest =
            toml::from_str(text).map_err(|_| Error::other("invalid Rust minimum"))?;
        let shared = doc
            .workspace
            .and_then(|w| w.package)
            .and_then(|p| p.minimum);
        let manages_shared = shared.is_some();
        let mut fields = Vec::new();
        const PACKAGE: &str = "Cargo.toml#package.rust-version";
        let missing = doc.package.minimum.is_none();
        if let Some(value) = shared {
            fields.push(("Cargo.toml#workspace.package.rust-version", value));
        }
        let inherited = |value: &toml::Value| {
            value.get("workspace").and_then(toml::Value::as_bool) == Some(true)
        };
        match doc.package.minimum {
            Some(value) if inherited(value.get_ref()) && manages_shared => (),
            Some(value) => fields.push((PACKAGE, value)),
            None => (),
        }
        // Both keys can live in one manifest. Keep offsets valid across edits.
        fields.sort_by_key(|(_, value)| std::cmp::Reverse(value.span().start));
        for (id, value) in fields {
            self.version(text, id, value, WANTED);
        }
        if missing && self.compare(PACKAGE, None, Some(WANTED)) {
            // Insert beside the package name and check the table before staging.
            let parsed: Manifest = toml::from_str(text).map_err(Error::other)?;
            let name = parsed
                .package
                .name
                .ok_or_else(|| Error::other("missing package name"))?;
            let start = text[..name.span().start].rfind('\n').map_or(0, |i| i + 1);
            text.insert_str(start, &format!("rust-version = \"{WANTED}\"\n"));
            if !toml::from_str::<Manifest>(text)
                .ok()
                .and_then(|doc| doc.package.minimum)
                .is_some_and(|v| v.get_ref().as_str() == Some(WANTED))
            {
                self.conflicts.push(PACKAGE.into());
            }
        }

        // Cargo reports effective values before the planned update. A member
        // inheriting this workspace's minimum follows the root change.
        let root = root.canonicalize()?;
        for member in stale {
            let path = member
                .strip_prefix(&root)
                .ok()
                .and_then(Path::to_str)
                .ok_or_else(|| Error::other("expected a workspace member inside the project"))?;
            let file =
                read(&root, path)?.ok_or_else(|| Error::other("missing workspace member"))?;
            let manifest: Manifest =
                toml::from_str(&file.text).map_err(|_| Error::other("invalid workspace member"))?;
            if !manages_shared
                || !manifest
                    .package
                    .minimum
                    .is_some_and(|v| inherited(v.get_ref()))
            {
                self.conflicts.push(format!("{path}#package.rust-version"));
            }
        }
        Ok(())
    }

    fn version(&mut self, text: &mut String, id: &str, value: Spanned<toml::Value>, wanted: &str) {
        let Some(current) = value.get_ref().as_str() else {
            self.conflicts.push(id.into());
            return;
        };
        if self.compare(id, Some(current), Some(wanted)) && current != wanted {
            // Replace only the scalar so comments, targets and formatting survive.
            text.replace_range(value.span(), &format!(r#""{wanted}""#));
        }
    }

    fn toolchain(&mut self, root: &Path) -> io::Result<()> {
        const FILE: &str = "rust-toolchain.toml";
        const ID: &str = "rust-toolchain.toml#toolchain.channel";
        const TEMPLATE: &str = include_str!("../../../rust-toolchain.toml");
        let pin: ToolchainFile = toml::from_str(TEMPLATE).unwrap();
        let wanted = pin.toolchain.channel.get_ref().as_str().unwrap();
        match read(root, FILE) {
            Ok(Some(file)) => {
                let Ok(doc) = toml::from_str::<ToolchainFile>(&file.text) else {
                    self.conflicts.push(ID.into());
                    return Ok(());
                };
                let mut text = file.text.clone();
                self.version(&mut text, ID, doc.toolchain.channel, wanted);
                self.record(FILE, Some(file), Some(text));
            }
            Ok(None) => {
                if self.compare(ID, None, Some(wanted)) {
                    self.record(FILE, None, Some(TEMPLATE.into()));
                }
            }
            Err(e) if e.kind() == ErrorKind::InvalidData => self.conflicts.push(ID.into()),
            Err(e) => return Err(e),
        }
        Ok(())
    }

    fn output(
        &mut self,
        root: &Path,
        path: &str,
        section: Option<(&str, &str)>,
        wanted: Option<String>,
    ) -> io::Result<()> {
        let current = match read(root, path) {
            Err(e) if e.kind() == ErrorKind::InvalidData => {
                self.conflicts.push(match section {
                    Some((name, _)) => format!("{path}#{name}"),
                    None => path.into(),
                });
                return Ok(());
            }
            result => result?,
        };
        if let Some((name, header)) = section {
            if let Some(text) = self.section(path, current.as_ref(), name, header, wanted) {
                self.record(path, current, Some(text));
            }
        } else if self.compare(
            path,
            current.as_ref().map(|i| i.text.as_str()),
            wanted.as_deref(),
        ) {
            self.record(path, current, wanted);
        }
        Ok(())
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
        file: Option<&Image>,
        name: &str,
        header: &str,
        body: Option<String>,
    ) -> Option<String> {
        let id = format!("{path}#{name}");
        let begin = format!("# zunder:begin {name}\n");
        let end = format!("# zunder:end {name}\n");
        let text = file.map_or(header, |i| &i.text);
        let wanted = body.map(|b| format!("{begin}{b}{end}"));
        let (prefix, current, suffix) = match text.split_once(&begin) {
            Some((prefix, rest))
                if (prefix.is_empty() || prefix.ends_with('\n'))
                    && text.matches(&begin).count() == 1
                    && text.matches(&end).count() == 1 =>
            {
                let Some((_, suffix)) = rest.split_once(&end) else {
                    self.conflicts.push(id);
                    return None;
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
                return None;
            }
        };
        if !self.compare(&id, current, wanted.as_deref()) {
            return None;
        }
        let separator = if !prefix.ends_with('\n') && wanted.is_some() && !prefix.is_empty() {
            "\n"
        } else {
            ""
        };
        let next = format!("{prefix}{separator}{}{suffix}", wanted.unwrap_or_default());
        Some(next)
    }

    pub fn report(&self, out: &mut crate::Output) -> io::Result<bool> {
        if !self.signing {
            out.write_all(b"signing incomplete\n")?;
        }
        for change in &self.changes {
            out.write_all(format!("change {change}\n").as_bytes())?;
        }
        for conflict in &self.conflicts {
            out.write_all(format!("conflict {conflict}\n").as_bytes())?;
        }
        if self.changes.is_empty() && self.conflicts.is_empty() {
            out.write_all(b"current\n")?;
            return Ok(false);
        }
        Ok(true)
    }

    pub fn apply(&self, root: &Path, out: &mut crate::Output) -> io::Result<bool> {
        self.report(out)?;
        if !self.conflicts.is_empty() {
            return Ok(true);
        }
        crate::transaction::apply(root, &self.entries)?;
        Ok(false)
    }
}
