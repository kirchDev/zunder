use crate::{App, Outcome};
use clap::{Arg, Command, Subcommand};
use clap_complete::{engine, env::Shells};
use std::{env, ffi::OsString};

const SHELLS: [&str; 4] = ["bash", "zsh", "fish", "powershell"];

impl<C: Subcommand> App<'_, C> {
    /// Enable script output and early dynamic completion for this application.
    pub fn completion(mut self) -> Self {
        self.completion = true;
        self.command = self.command.subcommand(
            Command::new("completion")
                .about("Print a shell completion script")
                .arg(Arg::new("shell").required(true).value_parser(SHELLS)),
        );
        self
    }
}

fn variable(name: &str) -> String {
    format!("{}_COMPLETE", name.to_ascii_uppercase().replace('-', "_"))
}

pub fn script(name: &str, shell: &str) -> Outcome {
    if name.is_empty()
        || !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
    {
        return Outcome::Error("invalid name for shell registration\n".into());
    }
    let var = variable(name);
    if shell == "powershell" {
        // Pass AST tokens as arguments. Never evaluate the partial command line.
        return Outcome::Success(format!(
            r#"Register-ArgumentCompleter -Native -CommandName {name} -ScriptBlock {{
    param($wordToComplete, $commandAst, $cursorPosition)
    $words = @($commandAst.CommandElements | Where-Object {{ $_.Extent.StartOffset -lt $cursorPosition }} | ForEach-Object {{ $_.Extent.Text }})
    if (!$wordToComplete) {{ $words += '' }}
    $previous = $env:{var}
    try {{
        $env:{var} = 'powershell'
        & {name} -- @words
    }} finally {{
        $env:{var} = $previous
    }}
}}
"#
        ));
    }
    let mut bytes = Vec::new();
    let shells = Shells::builtins();
    match shells
        .completer(shell)
        .unwrap()
        .write_registration(&var, name, name, name, &mut bytes)
    {
        Ok(()) => Outcome::Success(String::from_utf8(bytes).unwrap()),
        Err(error) => Outcome::Error(format!("completion: {error}\n")),
    }
}

pub fn early(command: &mut Command, args: &[OsString]) -> Option<Outcome> {
    let shell = env::var(variable(command.get_name())).ok()?;
    if shell.is_empty() || shell == "0" {
        return None;
    }
    if !SHELLS.contains(&shell.as_str()) {
        return Some(Outcome::Error("unknown completion shell\n".into()));
    }
    let mut words = args
        .iter()
        .skip_while(|w| *w != "--")
        .skip(1)
        .cloned()
        .collect::<Vec<_>>();
    if words.is_empty() {
        return Some(script(command.get_name(), &shell));
    }
    let indexed = matches!(shell.as_str(), "bash" | "zsh");
    let index = if indexed {
        env::var("_CLAP_COMPLETE_INDEX")
            .ok()
            .and_then(|i| i.parse().ok())
            .unwrap_or(words.len() - 1)
    } else {
        words.len() - 1
    };
    if index == words.len() {
        words.push(OsString::new());
    }
    if index >= words.len() {
        return Some(Outcome::Error("invalid completion index\n".into()));
    }
    let separator = if indexed {
        env::var("_CLAP_IFS").ok()
    } else {
        None
    };
    let prefix = words[index].to_string_lossy().into_owned();

    // clap_complete only descends through command names. Start it at the
    // selected command so a command flag and its name have identical results.
    let mut level = &*command;
    let mut start = 0;
    let mut escaped = false;
    for (i, word) in words.iter().enumerate().take(index).skip(1) {
        if word == "--" {
            escaped = true;
            break;
        }
        let Some(name) = word.to_str() else { continue };
        if let Some(next) = level.find_subcommand(name) {
            if next.is_hide_set() || !next.get_name_and_visible_aliases().contains(&name) {
                return Some(Outcome::Success(String::new()));
            }
            level = next;
            start = i;
        } else if name.starts_with('-')
            && let Some(next) = level
                .get_subcommands()
                .find(|child| crate::command_flags(child).any(|flag| flag == name))
        {
            level = next;
            start = i;
        }
    }

    let candidates = match engine::complete(
        &mut level.clone(),
        words.split_off(start),
        index - start,
        env::current_dir().ok().as_deref(),
    ) {
        Ok(values) => values,
        Err(error) => return Some(Outcome::Error(format!("completion: {error}\n"))),
    };
    // clap_complete groups all spellings by id and returns only the first.
    let mut words = Vec::new();
    for candidate in candidates.iter().filter(|c| !c.is_hide_set()) {
        let word = candidate.get_value().to_string_lossy();
        if let Some(child) = level.find_subcommand(word.as_ref()) {
            if !escaped {
                words.extend(
                    child
                        .get_name_and_visible_aliases()
                        .into_iter()
                        .filter(|s| s.starts_with(&prefix))
                        .map(str::to_owned),
                );
            }
        } else if let Some(id) = candidate.get_id().and_then(|id| id.strip_prefix("arg::"))
            && let Some(arg) = level.get_arguments().find(|arg| arg.get_id() == id)
            && (prefix == "-" || prefix.is_empty() || prefix.starts_with("--"))
        {
            let longs = arg
                .get_long_and_visible_aliases()
                .into_iter()
                .flatten()
                .map(|name| format!("--{name}"));
            let shorts = arg
                .get_short_and_visible_aliases()
                .into_iter()
                .flatten()
                .map(|name| format!("-{name}"));
            words.extend(longs.chain(shorts).filter(|s| s.starts_with(&prefix)));
        } else {
            words.push(word.into_owned());
        }
    }
    let values: Vec<_> = words
        .into_iter()
        .map(|value| {
            if shell == "zsh" {
                value.replace('\\', r"\\").replace(':', r"\:")
            } else {
                value
            }
        })
        .collect();
    Some(Outcome::Success(
        values.join(separator.as_deref().unwrap_or("\n")),
    ))
}
