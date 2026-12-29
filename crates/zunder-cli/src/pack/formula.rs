use super::{PLATFORMS, Pack, Stage};
use crate::product::Product;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Error},
};
use zunder_update::Version;

fn invalid() -> Error {
    Error::other("missing or ambiguous Homebrew formula fields")
}

impl Pack {
    pub(super) fn formula(
        &self,
        p: &Product,
        version: &Version,
        archives: &BTreeMap<String, String>,
        stage: &mut Stage,
    ) -> io::Result<()> {
        if version.is_prerelease() {
            return Ok(());
        }
        let bin = &p.bin;
        let mut class = String::new();
        for part in bin.split(['-', '_']).filter(|s| !s.is_empty()) {
            class.push_str(&part[..1].to_ascii_uppercase());
            class.push_str(&part[1..]);
        }
        let header = format!("class {class} < Formula");
        let base = format!("https://github.com/{}/releases/download/", p.repository);
        let mut fields = BTreeMap::new();
        let mut text = format!(
            "{header}\n  homepage \"https://github.com/{}\"\n  version \"{version}\"\n",
            p.repository
        );
        for (target, os, cpu) in PLATFORMS {
            let name = format!("{bin}-{target}.tar.gz");
            if os == "win32" {
                continue;
            }
            if let Some(hash) = archives.get(&name) {
                let system = if os == "darwin" { "macos" } else { "linux" };
                let arch = if cpu == "arm64" { "arm" } else { "intel" };
                text.push_str(&format!("  on_{system} do\n    on_{arch} do\n      url \"{base}{}/{name}\"\n      sha256 \"{hash}\"\n    end\n  end\n",self.tag));
                fields.insert(name, hash);
            }
        }
        if fields.is_empty() {
            return if self.formula.is_none() {
                Ok(())
            } else {
                Err(invalid())
            };
        }
        text.push_str(&format!("  def install\n    bin.install \"{bin}\"\n"));
        if bin == "gitignore-sync" {
            text.push_str("    bin.install_symlink \"gitignore-sync\" => \"gis\"\n")
        }
        text.push_str("  end\nend\n");
        if let Some(path) = &self.formula {
            let original = fs::read_to_string(path)?;
            let mut prior = None;
            let mut explicit = false;
            let mut classes = 0;
            let mut pending = None;
            text.clear();
            // Recognize only the tap's literal fields. Preserve line endings,
            // indentation, comments and all product-owned Ruby verbatim.
            for line in original.split_inclusive('\n') {
                let trimmed = line.trim();
                if trimmed.starts_with("class ") {
                    if trimmed != header {
                        return Err(invalid());
                    }
                    classes += 1;
                }
                let keyword = trimmed.split_whitespace().next().unwrap_or("");
                if !matches!(keyword, "url" | "version" | "sha256") {
                    if pending.is_some() && !trimmed.is_empty() && !trimmed.starts_with('#') {
                        return Err(invalid());
                    }
                    text.push_str(line);
                    continue;
                }
                let (value, rest) = trimmed[keyword.len()..]
                    .trim_start()
                    .strip_prefix('"')
                    .and_then(|v| v.split_once('"'))
                    .ok_or_else(invalid)?;
                let mut updated = line.to_owned();
                let mut suffix = rest;
                if keyword == "sha256" {
                    let digest = pending.take().ok_or_else(invalid)?;
                    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err(invalid());
                    }
                    updated = updated.replacen(value, digest, 1);
                } else {
                    if pending.is_some() {
                        return Err(invalid());
                    }
                    let old = if keyword == "version" {
                        if explicit {
                            return Err(invalid());
                        }
                        explicit = true;
                        updated = updated.replacen(value, &self.version, 1);
                        value
                    } else {
                        let (tag, name) = value
                            .strip_prefix(&base)
                            .and_then(|v| v.split_once('/'))
                            .ok_or_else(invalid)?;
                        let old = tag.strip_prefix(&p.tag_prefix).ok_or_else(invalid)?;
                        pending = Some(fields.remove(name).ok_or_else(invalid)?.as_str());
                        updated = updated.replacen(value, &format!("{base}{}/{name}", self.tag), 1);
                        let marker = format!(", tag: \"v{old}\"");
                        if let Some(after) = rest.strip_prefix(&marker) {
                            suffix = after;
                            updated =
                                updated.replacen(&marker, &format!(", tag: \"v{version}\""), 1);
                        }
                        old
                    };
                    let found: Version = old.parse().map_err(|_| invalid())?;
                    if found.is_prerelease() || prior.as_ref().is_some_and(|v| v != &found) {
                        return Err(invalid());
                    }
                    prior = Some(found);
                }
                if !suffix.trim().is_empty() && !suffix.trim_start().starts_with('#') {
                    return Err(invalid());
                }
                text.push_str(&updated);
            }
            if classes != 1 || pending.is_some() || !fields.is_empty() {
                return Err(invalid());
            }
            if &prior.ok_or_else(invalid)? > version {
                return Ok(());
            }
        }
        stage.write(&format!("Formula/{bin}.rb"), text, 0o644)
    }
}
