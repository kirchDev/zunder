use serde::Deserialize;
use std::{
    io::{self, Error},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Product {
    #[serde(skip)]
    pub version: String,
    pub bin: String,
    pub repository: String,
    pub tag_prefix: String,
    pub npm: String,
    pub env: String,
    pub public_key: Option<String>,
}

fn name(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.len() <= 64
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-_".contains(&c))
}

pub fn validate_new(bin: &str, key: Option<&str>) -> io::Result<()> {
    if !name(bin)
        || matches!(
            bin,
            "build" | "deps" | "examples" | "incremental" | "con" | "nul" | "aux" | "prn"
        )
    {
        return Err(Error::other("invalid binary name"));
    }
    if let Some(key) = key
        && (key.len() != 56
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
            || minisign_verify::PublicKey::from_base64(key).is_err())
    {
        return Err(Error::other("invalid minisign public key"));
    }
    Ok(())
}

impl Product {
    pub fn parse(cargo: &str) -> io::Result<Self> {
        // Never echo a parser diagnostic containing the supplied key material.
        let doc: toml::Table =
            toml::from_str(cargo).map_err(|_| Error::other("invalid Cargo.toml"))?;
        let mut p: Self = doc
            .get("package")
            .and_then(|v| v.get("metadata"))
            .and_then(|v| v.get("zunder"))
            .and_then(|v| v.clone().try_into().ok())
            .ok_or_else(|| Error::other("invalid or missing [package.metadata.zunder]"))?;
        p.version = doc["package"]
            .get("version")
            .and_then(|v| v.as_str())
            .and_then(|v| v.parse::<zunder_update::Version>().ok())
            .ok_or_else(|| Error::other("missing or invalid release version"))?
            .to_string();
        validate_new(&p.bin, p.public_key.as_deref())?;
        let npm_ok = match p.npm.strip_prefix('@') {
            Some(pair) => pair
                .split_once('/')
                .is_some_and(|(scope, package)| name(scope) && name(package)),
            None => name(&p.npm),
        };
        if !npm_ok
            || !p
                .env
                .starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
            || !p
                .env
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
        {
            return Err(Error::other("invalid npm or environment name"));
        }
        zunder_update::Product::new(
            &p.repository,
            &p.bin,
            "x86_64-unknown-linux-musl",
            &p.tag_prefix,
        )
        .map_err(Error::other)?;
        Ok(p)
    }

    pub fn validate_target(&self, root: &Path) -> io::Result<Vec<PathBuf>> {
        #[derive(Deserialize)]
        struct Metadata {
            packages: Vec<Package>,
        }
        #[derive(Deserialize)]
        struct Package {
            manifest_path: PathBuf,
            rust_version: Option<String>,
            targets: Vec<Target>,
        }
        #[derive(Deserialize)]
        struct Target {
            name: String,
            kind: Vec<String>,
            src_path: PathBuf,
        }

        // Cargo resolves implicit targets and explicit paths together. Inspect only
        // workspace members without loading project config or resolving dependencies.
        let manifest = root.join("Cargo.toml").canonicalize()?;
        let output = Command::new("cargo")
            .current_dir(manifest.ancestors().last().unwrap())
            .args([
                "metadata",
                "--format-version=1",
                "--no-deps",
                "--frozen",
                "--manifest-path",
            ])
            .arg(&manifest)
            .output()?;
        if !output.status.success() {
            return Err(Error::other("Cargo could not validate Cargo.toml"));
        }
        let metadata: Metadata = serde_json::from_slice(&output.stdout)?;
        if !metadata.packages.iter().any(|package| {
            package.manifest_path == manifest
                && package.targets.iter().any(|target| {
                    target.name == self.bin && target.kind == ["bin"] && target.src_path.is_file()
                })
        }) {
            return Err(Error::other("binary name does not match Cargo target"));
        }
        Ok(metadata
            .packages
            .into_iter()
            .filter(|p| {
                p.manifest_path != manifest
                    && p.rust_version.as_deref() != Some(env!("CARGO_PKG_RUST_VERSION"))
            })
            .map(|p| p.manifest_path)
            .collect())
    }

    pub fn binstall(&self, key: &str) -> String {
        let Self {
            bin,
            repository,
            tag_prefix,
            ..
        } = self;
        format!(
            r#"[package.metadata.binstall]
pkg-url = "https://github.com/{repository}/releases/download/{tag_prefix}{{ version }}/{bin}-{{ target }}.tar.gz"
pkg-fmt = "tgz"
bin-dir = "{bin}{{ binary-ext }}"

[package.metadata.binstall.signing]
algorithm = "minisign"
pubkey = "{key}"
"#
        )
    }

    pub fn installer(&self, key: &str) -> String {
        let mut defaults = "";
        let mut platform = "$(uname -s):$(uname -m)";
        let mut normalize = r#"version=${version#"$prefix"}"#;
        let mut legacy = "";
        let mut reported = "$bin $version";
        let history = match (self.repository.as_str(), self.bin.as_str()) {
            ("kirchDev/gitignore-sync", "gitignore-sync") => {
                defaults = r#"dir=${GITIGNORE_SYNC_INSTALL_DIR:-$dir}
version=${GITIGNORE_SYNC_VERSION:-latest}
api=${GITIGNORE_SYNC_API_URL:-$api}
base=${GITIGNORE_SYNC_RELEASE_URL:-$base}
alias=gis
if [ -n "${_ZUNDER_GIS_PLATFORM:-}" ] && [ -n "${GH_TOKEN:-}" ]; then
  github_action=true
  export GH_HOST=github.com
fi"#;
                platform = "${_ZUNDER_GIS_PLATFORM:-$(native_platform)}";
                reported = "$version";
                legacy = include_str!("../templates/attestation.sh.in");
                r#"  0.7.0|0.7.1|0.7.2|0.8.0|0.9.0|0.10.0|0.10.1|0.11.0|0.11.1|0.11.2|0.12.0|0.12.1|0.13.0)
    if ! command -v minisign >/dev/null; then profile=attestation; fi ;;"#
            }
            ("kirchDev/forgemap", "forgemap") => {
                "  0.15.0|0.16.0|0.17.0|0.18.0|0.18.1|0.19.0|0.19.1|0.20.0|0.21.0|0.22.0|0.23.1|0.23.2|0.24.0|0.24.1|0.25.0|0.26.0|0.26.1|0.27.0) ;;"
            }
            ("kirchDev/bumpthis", "bumpthis") => {
                defaults = "base=${BUMPTHIS_ASSET_BASE_URL:-$base}";
                platform = "${_ZUNDER_BUMPTHIS_PLATFORM:-$(native_platform)}";
                // Action mirrors use the requested directory. Signatures and receipts use the product tag.
                normalize = r#"if [ -n "${_ZUNDER_BUMPTHIS_PLATFORM:-}" ]; then download_tag=$version; fi
case $version in
  "$prefix"*) version=${version#"$prefix"} ;;
  bumpthis-*) version=${version#bumpthis-} ;;
  v*) version=${version#v} ;;
esac"#;
                legacy = include_str!("../templates/sigstore.sh.in");
                "  0.1.0|0.2.0|0.3.0|0.4.0|0.5.0|0.6.0|0.6.1|0.6.2|0.6.3|0.6.4|0.6.5|0.6.6|0.6.7|0.6.8|0.7.0|0.7.1|0.8.0|0.9.0|0.10.0|0.11.0|0.12.0) profile=sigstore ;;"
            }
            _ => "",
        };
        include_str!("../templates/install.sh.in")
            .replace("@bin@", &self.bin)
            .replace("@repo@", &self.repository)
            .replace("@prefix@", &self.tag_prefix)
            .replace("@key@", key)
            .replace("@version@", &self.version)
            .replace("@defaults@", defaults)
            .replace("@platform@", platform)
            .replace("@normalize@", normalize)
            .replace("@history@", history)
            .replace("@legacy@", legacy)
            .replace("@reported@", reported)
    }
}
