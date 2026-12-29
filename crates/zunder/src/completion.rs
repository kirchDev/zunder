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
    if shell == "bash" {
        return Outcome::Success(format!(
            r#"_clap_complete_{function}() {{
    local line=${{COMP_LINE-}} raw part prev= trim= reply i index=-1
    local -a words=()
    for ((i=0; i<=COMP_CWORD; i++)); do
        raw=${{COMP_WORDS[i]-}}
        part=$raw
        if ((i == COMP_CWORD)) && [[ $raw != = ]]; then
            part=${{2-$raw}}
        fi
        # Bash breaks at '='. Join only adjacent fragments of the same word.
        if ((index >= 0)) && [[ $line == "$raw"* && ( $raw == = || $prev == = ) ]]; then
            if ((i == COMP_CWORD)); then
                trim=${{words[index]}}
                [[ $raw == = ]] && trim+="="
            fi
            words[index]+=$part
        else
            index=$((index+1))
            words[index]=$part
        fi
        line=${{line#*"$raw"}}
        prev=$raw
    done
    COMPREPLY=()
    while IFS= read -r reply || [[ -n $reply ]]; do
        [[ $reply == "$trim"* ]] || continue
        reply=${{reply#"$trim"}}
        # Readline keeps an opening quote and supplies its closing mate.
        case $raw in
            \'*) reply=${{reply//\'/\'\\\'\'}} ;;
            \"*) reply=${{reply//\\/\\\\}}
                 reply=${{reply//\"/\\\"}}
                 reply=${{reply//\$/\\\$}}
                 reply=${{reply//\`/\\\`}} ;;
            *) printf -v reply '%q' "$reply" ;;
        esac
        COMPREPLY+=("$reply")
    done < <(_CLAP_COMPLETE_INDEX=$index _CLAP_IFS=$'\n' {var}=bash "{name}" -- "${{words[@]}}")
}}
complete -F _clap_complete_{function} {name}
"#,
            function = name.replace('-', "_")
        ));
    }
    if shell == "powershell" {
        // Pass AST tokens as arguments. Never evaluate the partial command line.
        return Outcome::Success(format!(
            r#"Register-ArgumentCompleter -Native -CommandName {name} -ScriptBlock {{
    param($wordToComplete, $commandAst, $cursorPosition)
    $words = @($commandAst.CommandElements | Where-Object {{ $_.Extent.StartOffset -lt $cursorPosition }} | ForEach-Object {{
        if ($_ -is [System.Management.Automation.Language.StringConstantExpressionAst]) {{ $_.Value }}
        else {{ $_.Extent.Text }}
    }})
    if (!$wordToComplete) {{ $words += '' }}
    $previous = $env:{var}
    try {{
        $env:{var} = 'powershell'
        & {name} -- @words | ForEach-Object {{
            if ($_ -cmatch '^[-a-zA-Z0-9_./:=+]+$') {{
                $_
            }} else {{
                "'" + [System.Management.Automation.Language.CodeGeneration]::EscapeSingleQuotedStringContent($_) + "'"
            }}
        }}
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

fn spelling(arg: &Arg) -> OsString {
    if let Some(long) = arg.get_long() {
        format!("--{long}").into()
    } else {
        format!("-{}", arg.get_short().unwrap()).into()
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
    let parsed = crate::argument_structure(command, &words[..index]);
    let mut matched = parsed.as_ref();
    let mut level = &*command;
    let mut start = 0;
    let mut escaped = false;
    let mut pending: Option<(&Arg, usize)> = None;
    let mut input = vec![words[0].clone()];
    for (i, word) in words.iter().enumerate().take(index).skip(1) {
        let name = word.to_str().unwrap_or_default();
        let named = level.find_subcommand(name);
        if let Some((arg, count)) = pending.take()
            && (!name.starts_with('-')
                || name == "-"
                || arg.is_allow_hyphen_values_set()
                || (arg.is_allow_negative_numbers_set() && name.parse::<f64>().is_ok()))
            && !(level.is_subcommand_precedence_over_arg_set() && named.is_some())
        {
            if count + 1 < arg.get_num_args().unwrap().max_values()
                && arg
                    .get_value_terminator()
                    .is_none_or(|v| v.as_str() != name)
            {
                pending = Some((arg, count + 1));
            }
            continue;
        } else if word == "--" {
            escaped = true;
        } else if !escaped {
            let flags = crate::public_flags(level, name).unwrap_or_default();
            for next in named.into_iter().chain(flags.commands) {
                if matched.is_some_and(|m| m.subcommand_name() != Some(next.get_name())) {
                    break;
                }
                if next.is_hide_set()
                    || (named.is_some() && !next.get_name_and_visible_aliases().contains(&name))
                {
                    return Some(Outcome::Success(String::new()));
                }
                matched = matched.and_then(|m| m.subcommand_matches(next.get_name()));
                level = next;
                start = i;
                input.clear();
                input.push(word.clone());
            }
            if let Some((arg, value)) = flags.option {
                if value.is_none() && !arg.is_require_equals_set() {
                    pending = Some((arg, 0));
                }
                continue;
            }
            if start == i {
                continue;
            }
        }
        // clap_complete checks command names before values, even after --.
        input.push(if named.is_some() {
            OsString::new()
        } else {
            word.clone()
        });
    }

    escaped |= level.get_positionals().any(|arg| {
        arg.is_trailing_var_arg_set()
            && matched.is_some_and(|m| {
                m.value_source(arg.get_id().as_str())
                    == Some(clap::parser::ValueSource::CommandLine)
            })
    });

    let mut flags = !escaped
        && pending.is_none_or(|(arg, count)| {
            count >= arg.get_num_args().unwrap().min_values() && !arg.is_allow_hyphen_values_set()
        });
    let mut attached = None;
    if flags
        && let Some(parsed) = crate::public_flags(level, &prefix)
        && let Some((arg, Some(value))) = parsed.option
    {
        if let Some(child) = parsed.commands.last() {
            level = child;
            input.truncate(1);
        }
        attached = Some(&prefix[..prefix.len() - value.len()]);
        pending = Some((arg, 0));
        flags = false;
        input.extend([spelling(arg), OsString::from(value)]);
    } else {
        // Replay only the unfinished option, without ancestor flags from its cluster.
        if let Some((arg, count)) = pending {
            input.push(spelling(arg));
            input.resize(input.len() + count, OsString::new());
        }
        input.push(words[index].clone());
    }

    // Value candidates have no argument ID. Suppress them at their source,
    // including competing positionals while an option still owns the word.
    let mut target = level.clone().mut_args(|arg| {
        if arg.is_hide_set() || (pending.is_some() && arg.is_positional()) {
            arg.add(engine::ArgValueCompleter::new(|_: &std::ffi::OsStr| {
                Vec::new()
            }))
        } else if !flags
            && let Some((option, count)) = pending
            && arg.get_id() == option.get_id()
        {
            arg.num_args(count + 1)
        } else {
            arg
        }
    });
    let cursor = input.len() - 1;
    let candidates = match engine::complete(
        &mut target,
        input,
        cursor,
        env::current_dir().ok().as_deref(),
    ) {
        Ok(values) => values,
        Err(error) => return Some(Outcome::Error(format!("completion: {error}\n"))),
    };
    // clap_complete groups spellings by ID. An optional value can also
    // produce command candidates even when clap consumes the next word.
    let commands = !escaped && (pending.is_none() || level.is_subcommand_precedence_over_arg_set());
    // A positional and a command may offer the same word. Leave it to
    // the command candidate only if clap would actually select that child.
    let selects_child = |value: &str| {
        if !commands || level.find_subcommand(value).is_none() {
            return false;
        }
        let mut path = words[start..index].to_vec();
        path.push(value.into());
        crate::argument_structure(level, &path).is_some_and(|m| m.subcommand_name().is_some())
    };
    let mut words = Vec::new();
    for candidate in candidates.iter().filter(|c| !c.is_hide_set()) {
        let id = candidate.get_id().map(String::as_str).unwrap_or_default();
        if escaped && id.starts_with("arg::") {
            continue;
        }
        if let Some(name) = id.strip_prefix("command::") {
            if commands
                && let Some(child) = level.find_subcommand(name)
                && !child.is_hide_set()
            {
                words.extend(
                    child
                        .get_name_and_visible_aliases()
                        .into_iter()
                        .filter(|s| s.starts_with(&prefix))
                        .map(str::to_owned),
                );
            }
        } else if let Some(id) = id.strip_prefix("arg::")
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
        } else if let Some(flag) = attached {
            words.push(format!("{flag}{}", candidate.get_value().to_string_lossy()));
        } else if !candidate.get_value().to_str().is_some_and(selects_child) {
            words.push(candidate.get_value().to_string_lossy().into_owned());
        }
    }
    if flags {
        words.extend(
            level
                .get_subcommands()
                .flat_map(crate::command_flags)
                .filter(|flag| flag.starts_with(&prefix)),
        );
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
