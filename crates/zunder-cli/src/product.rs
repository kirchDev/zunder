use serde::Deserialize;
use std::io::{self, Error};

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Product {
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
        let p: Self = doc
            .get("package")
            .and_then(|v| v.get("metadata"))
            .and_then(|v| v.get("zunder"))
            .and_then(|v| v.clone().try_into().ok())
            .ok_or_else(|| Error::other("invalid or missing [package.metadata.zunder]"))?;
        validate_new(&p.bin, p.public_key.as_deref())?;
        let package = &doc["package"];
        let default_bin = package.get("name").and_then(|v| v.as_str()) == Some(p.bin.as_str())
            && package.get("autobins").and_then(|v| v.as_bool()) != Some(false);
        let explicit = doc
            .get("bin")
            .and_then(|v| v.as_array())
            .is_some_and(|bins| {
                bins.iter()
                    .any(|b| b.get("name").and_then(|v| v.as_str()) == Some(p.bin.as_str()))
            });
        if !default_bin && !explicit {
            return Err(Error::other("binary name does not match Cargo target"));
        }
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
        include_str!("../templates/install.sh.in")
            .replace("@bin@", &self.bin)
            .replace("@repo@", &self.repository)
            .replace("@prefix@", &self.tag_prefix)
            .replace("@key@", key)
    }
}
