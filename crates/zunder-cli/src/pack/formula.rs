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

type Targets<'a> = BTreeMap<(&'static str, &'static str), (String, &'a str)>;

// Parse the tap's literal release declarations without evaluating Ruby. Copy
// comments and whitespace as we go, including the original line endings.
struct Formula<'a> {
    lines: std::str::SplitInclusive<'a, char>,
    text: String,
    prior: Option<Version>,
}

fn code(line: &str) -> &str {
    line.split('#').next().unwrap().trim()
}

fn literal<'a>(line: &'a str, key: &str) -> io::Result<(&'a str, &'a str)> {
    line.trim()
        .strip_prefix(key)
        .and_then(|s| s.strip_prefix(char::is_whitespace))
        .and_then(|s| s.trim_start().strip_prefix('"'))
        .and_then(|s| s.split_once('"'))
        .ok_or_else(invalid)
}

impl<'a> Formula<'a> {
    fn next(&mut self) -> io::Result<&'a str> {
        for line in self.lines.by_ref() {
            if !code(line).is_empty() {
                return Ok(line);
            }
            self.text.push_str(line);
        }
        Err(invalid())
    }

    // Methods and test blocks are opaque. An apparent closing line in a
    // heredoc is part of the handwritten text, even at the outer indentation.
    fn copy_block(&mut self, opener: &str) -> io::Result<()> {
        self.text.push_str(opener);
        let indent = &opener[..opener.len() - opener.trim_start().len()];
        while let Some(line) = self.lines.next() {
            self.text.push_str(line);
            if code(line).is_empty() {
                continue;
            }
            let body = line.strip_prefix(indent).ok_or_else(invalid)?;
            if body.starts_with("end") && code(body) == "end" {
                return Ok(());
            }
            if !body.starts_with(char::is_whitespace) {
                return Err(invalid());
            }
            if let Some((_, marker)) = code(body).split_once("<<") {
                self.copy_heredoc(marker)?;
            }
        }
        Err(invalid())
    }

    fn copy_heredoc(&mut self, marker: &str) -> io::Result<()> {
        let indented = marker.starts_with(['~', '-']);
        let marker = marker
            .trim_start_matches(['~', '-'])
            .trim_matches(['\'', '"']);
        if marker.is_empty()
            || !marker
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(invalid());
        }
        for line in self.lines.by_ref() {
            self.text.push_str(line);
            let line = line.trim_end_matches(['\r', '\n']);
            if line == marker || (indented && line.trim_start() == marker) {
                return Ok(());
            }
        }
        Err(invalid())
    }

    fn version(&mut self, value: &str) -> io::Result<()> {
        let found: Version = value.parse().map_err(|_| invalid())?;
        if found.is_prerelease() || self.prior.as_ref().is_some_and(|v| v != &found) {
            return Err(invalid());
        }
        self.prior = Some(found);
        Ok(())
    }

    fn system(
        &mut self,
        system: &'static str,
        targets: &mut Targets,
        base: &str,
        prefix: &str,
        version: &Version,
    ) -> io::Result<()> {
        let mut populated = false;
        loop {
            let line = self.next()?;
            self.text.push_str(line);
            let arch = match code(line) {
                "end" if populated => return Ok(()),
                "on_arm do" => "arm",
                "on_intel do" => "intel",
                _ => return Err(invalid()),
            };
            let (name, digest) = targets.remove(&(system, arch)).ok_or_else(invalid)?;
            let line = self.next()?;
            let (url, rest) = literal(line, "url")?;
            let old = url
                .strip_prefix(base)
                .and_then(|s| s.strip_prefix(prefix))
                .and_then(|s| s.strip_suffix(&format!("/{name}")))
                .ok_or_else(invalid)?;
            self.version(old)?;
            let updated = line.replacen(url, &format!("{base}{prefix}{version}/{name}"), 1);
            let marker = format!(", tag: \"v{old}\"");
            if let Some(after) = rest.strip_prefix(&marker) {
                if !code(after).is_empty() {
                    return Err(invalid());
                }
                self.text.push_str(&updated.replacen(
                    &marker,
                    &format!(", tag: \"v{version}\""),
                    1,
                ));
            } else if code(rest).is_empty() {
                self.text.push_str(&updated);
            } else {
                return Err(invalid());
            }
            let line = self.next()?;
            let (value, rest) = literal(line, "sha256")?;
            if !code(rest).is_empty()
                || value.len() != 64
                || !value.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(invalid());
            }
            self.text.push_str(&line.replacen(value, digest, 1));
            let end = self.next()?;
            if code(end) != "end" {
                return Err(invalid());
            }
            self.text.push_str(end);
            populated = true;
        }
    }

    fn update(
        mut self,
        header: &str,
        mut targets: Targets,
        base: &str,
        prefix: &str,
        version: &Version,
    ) -> io::Result<Option<String>> {
        let class = self.next()?;
        if code(class) != header {
            return Err(invalid());
        }
        self.text.push_str(class);
        let mut explicit = false;
        loop {
            let line = self.next()?;
            match code(line) {
                "end" => {
                    self.text.push_str(line);
                    break;
                }
                selector @ ("on_macos do" | "on_linux do") => {
                    self.text.push_str(line);
                    let system = if selector == "on_macos do" {
                        "macos"
                    } else {
                        "linux"
                    };
                    self.system(system, &mut targets, base, prefix, version)?;
                }
                "test do" => self.copy_block(line)?,
                s if s.starts_with("def ") => {
                    if !s.contains(';') {
                        self.copy_block(line)?;
                    } else if s.ends_with("; end") && s.matches(';').count() == 2 {
                        self.text.push_str(line);
                    } else {
                        return Err(invalid());
                    }
                }
                s if s.starts_with("version") && !explicit => {
                    let (value, rest) = literal(line, "version")?;
                    if !code(rest).is_empty() {
                        return Err(invalid());
                    }
                    self.version(value)?;
                    self.text
                        .push_str(&line.replacen(value, &version.to_string(), 1));
                    explicit = true;
                }
                _ => {
                    let key = line.split_whitespace().next().ok_or_else(invalid)?;
                    // Allow simple metadata calls but never another release field.
                    if matches!(key, "version" | "url" | "sha256")
                        || key.starts_with("on_")
                        || !key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                        || !code(literal(line, key)?.1).is_empty()
                    {
                        return Err(invalid());
                    }
                    self.text.push_str(line);
                }
            }
        }
        for line in self.lines {
            if !code(line).is_empty() {
                return Err(invalid());
            }
            self.text.push_str(line);
        }
        if !targets.is_empty() {
            return Err(invalid());
        }
        Ok((&self.prior.ok_or_else(invalid)? <= version).then_some(self.text))
    }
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
        let mut targets = Targets::new();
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
                targets.insert((system, arch), (name, hash.as_str()));
            }
        }
        if targets.is_empty() {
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
            let formula = Formula {
                lines: original.split_inclusive('\n'),
                text: String::with_capacity(original.len()),
                prior: None,
            };
            let Some(updated) = formula.update(&header, targets, &base, &p.tag_prefix, version)?
            else {
                return Ok(());
            };
            text = updated;
        }
        stage.write(&format!("Formula/{bin}.rb"), text, 0o644)
    }
}
