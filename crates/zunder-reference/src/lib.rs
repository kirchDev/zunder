//! Consumer development tasks for a configured zunder application.
#![forbid(unsafe_code)]

use clap::{Command, Subcommand};
use zunder::App;
mod examples;
pub use examples::{Example, validate};

#[doc(hidden)]
pub mod transaction;
#[doc(hidden)]
pub mod writer;
use std::{
    fmt::Write,
    io::{self, Error},
    path::Path,
};
use writer::{Entry, Image, State, checksum, read};

#[derive(Debug, PartialEq, Eq)]
pub struct Reference {
    pub markdown: String,
    pub man: String,
    pub skill: String,
}

impl Reference {
    /// Render one manual with a subsection per command. Use clap's own usage,
    /// visibility, aliases and value descriptions in all three outputs.
    pub fn render(command: &Command) -> Self {
        let name = command.get_name();
        let mut pages = Self {
            markdown: format!("# {} reference\n", markdown(name)),
            man: format!(".TH \"{}\" 1\n.SH NAME\n{}\n", roff(name), roff(name)),
            skill: String::new(),
        };
        pages.visit(command, name);
        pages.markdown.push_str(&pages.skill);
        pages
    }

    fn visit(&mut self, command: &Command, path: &str) {
        writeln!(self.skill, "\n## {}\n", markdown(path)).unwrap();
        writeln!(self.man, ".SH \"{}\"\n.nf", roff(path)).unwrap();
        let aliases: Vec<_> = command.get_visible_aliases().collect();
        if !aliases.is_empty() {
            let text = format!("aliases: {}", aliases.join(", "));
            writeln!(self.skill, "    {text}").unwrap();
            writeln!(self.man, "{}", roff(&text)).unwrap();
        }
        let help = command.clone().render_long_help().to_string();
        for line in help.lines().map(str::trim_end) {
            if !line.is_empty() {
                self.skill.push_str("    ");
                self.skill.push_str(line);
            }
            self.skill.push('\n');
            writeln!(self.man, "{}", roff(line)).unwrap();
        }
        self.man.push_str(".fi\n");
        for child in command.get_subcommands().filter(|c| !c.is_hide_set()) {
            if child.get_name() == "help" && !command.is_disable_help_subcommand_set() {
                continue;
            }
            self.visit(child, &format!("{path} {}", child.get_name()));
        }
    }
}

fn markdown(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_punctuation() && c != '-' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn roff(text: &str) -> String {
    let prefix = if text.starts_with(['.', '\'']) {
        r"\&"
    } else {
        ""
    };
    format!(
        "{prefix}{}",
        text.replace('\\', r"\e")
            .replace('"', r"\(dq")
            .replace('-', r"\-")
    )
}

const START: &str = "<!-- zunder:begin reference -->\n";
const END: &str = "<!-- zunder:end reference -->\n";

fn paths(name: &str) -> [String; 3] {
    [
        "docs/reference.md".into(),
        format!("man/{name}.1"),
        format!("skills/{name}/SKILL.md"),
    ]
}

#[doc(hidden)]
pub fn managed_path(path: &str) -> bool {
    if path == "docs/reference.md" {
        return true;
    }
    let Some(name) = path
        .strip_prefix("man/")
        .and_then(|s| s.strip_suffix(".1"))
        .or_else(|| {
            path.strip_prefix("skills/")
                .and_then(|s| s.strip_suffix("/SKILL.md"))
        })
    else {
        return false;
    };
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.len() <= 64
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-_".contains(&c))
}

fn section(text: &str) -> Option<(&str, &str, &str)> {
    let (prefix, rest) = text.split_once(START)?;
    let (body, suffix) = rest.split_once(END)?;
    if (!prefix.is_empty() && !prefix.ends_with('\n'))
        || (!body.is_empty() && !body.ends_with('\n'))
        || text.matches("<!-- zunder:begin reference").count() != 1
        || text.matches("<!-- zunder:end reference").count() != 1
    {
        return None;
    }
    Some((prefix, body, suffix))
}

/// With no live tree, compare only tracked checksums. Never bless local edits.
#[doc(hidden)]
pub fn plan(
    root: &Path,
    name: &str,
    state: &mut State,
    live: Option<&Reference>,
) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    let paths = paths(name);
    if !managed_path(&paths[1]) {
        return Err(Error::other("invalid reference name"));
    }
    if let Some(old) = state
        .checksums
        .keys()
        .find(|p| managed_path(p) && !paths.contains(p))
    {
        return Err(Error::other(old.clone()));
    }
    let tracked = paths.iter().any(|p| state.checksums.contains_key(p));
    if live.is_none() && !tracked {
        return Ok(entries);
    }
    for (index, path) in paths.into_iter().enumerate() {
        let before = read(root, &path)?;
        let text = before.as_ref().map(|i| i.text.as_str());
        let (prefix, current, suffix) = if index == 2
            && let Some(text) = text
        {
            let (prefix, body, suffix) = section(text)
                .ok_or_else(|| Error::other(format!("{path}: ambiguous reference markers")))?;
            (prefix, Some(body), suffix)
        } else {
            ("", text, "")
        };
        let baseline = state.checksums.get(&path);
        let wanted = live.map(|r| [&r.markdown, &r.man, &r.skill][index].as_str());
        let safe = match wanted {
            Some(text) => writer::can_replace(current, Some(text), baseline),
            None => current.map(checksum).as_ref() == baseline,
        };
        if (tracked && baseline.is_none()) || !safe {
            return Err(Error::other(path));
        }
        let after = if let Some(wanted) = wanted {
            state.checksums.insert(path.clone(), checksum(wanted));
            let text = if index == 2 {
                format!("{prefix}{START}{wanted}{END}{suffix}")
            } else {
                wanted.to_owned()
            };
            Some(Image {
                text,
                mode: before.as_ref().map_or(0o644, |i| i.mode),
            })
        } else {
            before.clone()
        };
        entries.push(Entry {
            path,
            before,
            after,
        });
    }
    Ok(entries)
}

fn live_plan<C: Subcommand>(root: &Path, app: &App<C>) -> io::Result<Vec<Entry>> {
    if transaction::pending(root)? {
        return Err(Error::other("pending recovery: run sync"));
    }
    let old =
        read(root, writer::STATE)?.ok_or_else(|| Error::other("missing .zunder/state.json"))?;
    let mut state: State = serde_json::from_str(&old.text)?;
    if !state.supported() {
        return Err(Error::other("unsupported .zunder/state.json"));
    }
    let command = app.command().map_err(Error::other)?;
    let pages = Reference::render(&command);
    let mut entries = plan(root, command.get_name(), &mut state, Some(&pages))?;
    let text = serde_json::to_string_pretty(&state)? + "\n";
    entries.push(Entry {
        path: writer::STATE.into(),
        after: Some(Image {
            text,
            mode: old.mode,
        }),
        before: Some(old),
    });
    Ok(entries)
}

/// Explicit developer task. The shared writer rechecks the full snapshot before activation.
pub fn refresh<C: Subcommand>(root: &Path, app: &App<C>) -> io::Result<()> {
    let _lock = writer::existing(root, false)?;
    transaction::apply(root, &live_plan(root, app)?, |_| Ok(()))
}

/// Read-only drift check for the consumer's shipped features and handwritten examples.
pub fn check<C: Subcommand>(
    root: &Path,
    app: &App<C>,
    aliases: &[&str],
) -> io::Result<Vec<Example>> {
    let _lock = writer::existing(root, true)?;
    for entry in live_plan(root, app)? {
        if entry.before != entry.after {
            return Err(Error::other(format!("stale {}", entry.path)));
        }
    }
    let mut files = vec![root.join("README.md")];
    for dir in ["docs", "skills"] {
        markdown_files(&root.join(dir), &mut files)?;
    }
    files.sort();
    let mut examples = Vec::new();
    for file in files {
        let path = file
            .strip_prefix(root)
            .unwrap()
            .to_str()
            .ok_or_else(|| Error::other("non-UTF-8 path"))?;
        if let Some(image) = read(root, path)? {
            examples.extend(validate(app, aliases, path, &image.text).map_err(Error::other)?);
        }
    }
    Ok(examples)
}

fn markdown_files(dir: &Path, files: &mut Vec<std::path::PathBuf>) -> io::Result<()> {
    if !dir.symlink_metadata()?.is_dir() {
        return Err(Error::other(format!(
            "expected directory {}",
            dir.display()
        )));
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            markdown_files(&path, files)?;
        } else if kind.is_symlink() {
            return Err(Error::other(format!("symlink {}", path.display())));
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            files.push(path);
        }
    }
    Ok(())
}
