use clap::{Arg, Command, Subcommand, builder::PossibleValue, parser::ValueSource};
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};
use zunder::App;

/// A successful check is evidence for matching a reviewed invocation.
/// Document tokens are never returned as a command to execute.
#[derive(Debug)]
pub struct Example {
    line: usize,
    literal: Option<Vec<String>>,
}

impl Example {
    pub fn line(&self) -> usize {
        self.line
    }

    pub fn matches(&self, executable: &str, args: &[String]) -> bool {
        self.literal
            .as_ref()
            .is_some_and(|words| words[0] == executable && words[1..] == *args)
    }
}

/// Check Markdown code spans and shell fences. Unsupported syntax fails closed.
pub fn validate<C: Subcommand>(
    app: &App<C>,
    aliases: &[&str],
    path: &str,
    document: &str,
) -> Result<Vec<Example>, String> {
    let tree = app.command()?;
    let published = |word: &str| word == tree.get_name() || aliases.contains(&word);
    let mut examples = Vec::new();
    let mut check = |text: &str, line: usize, shell: bool| -> Result<(), String> {
        let text = text.trim();
        let text = text.strip_prefix("$ ").unwrap_or(text).trim();
        if text.is_empty() || text.starts_with('#') {
            return Ok(());
        }
        let first = text.split_whitespace().next().unwrap();
        if !published(first) {
            if shell
                || text
                    .split(|c: char| c.is_whitespace() || "'\";|&(".contains(c))
                    .any(published)
            {
                return Err(format!("{path}:{line}: unsupported invocation"));
            }
            return Ok(());
        }
        let example = parse(app, &tree, text)
            .map(|literal| Example { line, literal })
            .map_err(|error| format!("{path}:{line}: {error}"))?;
        examples.push(example);
        Ok(())
    };
    let mut shell = false;
    for (event, range) in Parser::new(document).into_offset_iter() {
        let line = || {
            1 + document[..range.start]
                .bytes()
                .filter(|b| *b == b'\n')
                .count()
        };
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang))) => {
                shell = matches!(
                    lang.split_whitespace().next(),
                    Some(
                        "bash"
                            | "shell"
                            | "sh"
                            | "zsh"
                            | "fish"
                            | "powershell"
                            | "pwsh"
                            | "console"
                    )
                );
            }
            Event::End(TagEnd::CodeBlock) => shell = false,
            Event::Text(text) if shell => {
                let start = line();
                for (i, row) in text.lines().enumerate() {
                    check(row, start + i, true)?;
                }
            }
            Event::Code(text) => check(&text, line(), false)?,
            _ => {}
        }
    }
    Ok(examples)
}

// Deliberately small grammar. No command substitution, expansions, operators,
// concatenation, redirects, escapes or line continuations.
fn tokenize(text: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut word = String::new();
        if matches!(c, '\'' | '"') {
            chars.next();
            loop {
                match chars.next() {
                    Some(end) if end == c => break,
                    Some('$' | '`' | '\\') if c == '"' => {
                        return Err("unsupported expansion".into());
                    }
                    Some(ch) => word.push(ch),
                    None => return Err("unterminated quote".into()),
                }
            }
            if chars.peek().is_some_and(|c| !c.is_whitespace()) {
                return Err("ambiguous quoting".into());
            }
        } else {
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() {
                    break;
                }
                // An alternative separator is provisional until the entire
                // placeholder matches this argument's displayed value name.
                let alternative = ch == '|' && word.contains('<') && !word.contains('>');
                if !alternative && !ch.is_alphanumeric() && !"-_./:=,+@%<>".contains(ch) {
                    return Err(format!("unsupported shell syntax {ch}"));
                }
                word.push(ch);
                chars.next();
            }
        }
        words.push(word);
    }
    Ok(words)
}

// Before the first positional value, even a hidden option wins over
// allow_hyphen_values. An active positional takes precedence instead.
fn starts_positional(cmd: &Command, arg: &Arg, word: &str) -> bool {
    if arg.is_allow_negative_numbers_set() && word.parse::<f64>().is_ok() {
        return true;
    }
    if !arg.is_allow_hyphen_values_set() || arg.is_last_set() {
        return false;
    }
    if let Some(long) = word.strip_prefix("--") {
        let name = long.split('=').next().unwrap();
        !cmd.get_arguments().any(|a| {
            a.get_long() == Some(name)
                || a.get_all_aliases()
                    .is_some_and(|aliases| aliases.contains(&name))
        }) && !cmd.get_subcommands().any(|c| {
            c.get_long_flag() == Some(name)
                || c.get_all_long_flag_aliases().any(|alias| alias == name)
        })
    } else {
        word[1..].chars().any(|ch| {
            !cmd.get_arguments().any(|a| {
                a.get_short() == Some(ch)
                    || a.get_all_short_aliases()
                        .is_some_and(|aliases| aliases.contains(&ch))
            })
        })
    }
}

// A variadic argument can leave the last word for another positional.
// Use clap's actual allocation, excluding defaults and counting terminators
// separately because they never appear in the raw matches.
fn positional_slots<'a>(
    cmd: &'a Command,
    matched: Option<&'a clap::ArgMatches>,
) -> impl Iterator<Item = (&'a Arg, usize)> {
    let mut args: Vec<_> = cmd.get_positionals().collect();
    args.sort_by_key(|arg| arg.get_index());
    args.into_iter().flat_map(move |arg| {
        let id = arg.get_id().as_str();
        let count = match matched {
            Some(m) if m.value_source(id) == Some(ValueSource::CommandLine) => {
                m.get_raw(id).unwrap().len()
            }
            Some(_) => 0,
            None => arg.get_num_args().unwrap().max_values(),
        };
        let slots = count.saturating_add(usize::from(arg.get_value_terminator().is_some()));
        (0..slots).map(move |slot| (arg, slot))
    })
}

fn parse<C: Subcommand>(
    app: &App<C>,
    mut cmd: &Command,
    text: &str,
) -> Result<Option<Vec<String>>, String> {
    let words = tokenize(text)?;
    let parsed = zunder::argument_structure(cmd, &words);
    let mut matched = parsed.as_ref();
    let mut depth = 0;
    let mut placeholders = Vec::new();
    let mut positions = positional_slots(cmd, matched).peekable();
    let mut options = true;
    let mut pending: Option<(&Arg, usize)> = None;
    for word in &words[1..] {
        let (arg, slot, value, attached) = if let Some((arg, slot)) = pending.take()
            && (!options
                || !word.starts_with('-')
                || word == "-"
                || arg.is_allow_hyphen_values_set()
                || (arg.is_allow_negative_numbers_set() && word.parse::<f64>().is_ok()))
            && !(options
                && cmd.is_subcommand_precedence_over_arg_set()
                && cmd.find_subcommand(word.as_str()).is_some())
        {
            (arg, slot, word.as_str(), false)
        } else if options && word == "--" {
            options = false;
            continue;
        } else if options
            && word.starts_with('-')
            && word != "-"
            && !positions
                .peek()
                .is_some_and(|(arg, _)| starts_positional(cmd, arg, word))
        {
            if let Some(child) = cmd
                .get_subcommands()
                .find(|child| zunder::command_flags(child).any(|flag| flag == *word))
            {
                matched = matched.and_then(|m| m.subcommand_matches(child.get_name()));
                cmd = child;
                depth += 1;
                positions = positional_slots(cmd, matched).peekable();
                continue;
            }
            let (flag, value) = word
                .split_once('=')
                .map_or((word.as_str(), None), |(f, v)| (f, Some(v)));
            let arg = cmd
                .get_arguments()
                .filter(|a| !a.is_hide_set())
                .find(|a| {
                    if let Some(long) = flag.strip_prefix("--") {
                        a.get_long_and_visible_aliases()
                            .is_some_and(|names| names.contains(&long))
                    } else {
                        a.get_short_and_visible_aliases()
                            .is_some_and(|names| names.iter().any(|c| flag == format!("-{c}")))
                    }
                })
                .ok_or_else(|| format!("unknown or hidden option {flag} on {}", cmd.get_name()))?;
            if !arg.get_action().takes_values() {
                if value.is_some() {
                    return Err(format!("unexpected value for {flag}"));
                }
                continue;
            }
            let Some(value) = value else {
                pending = (!arg.is_require_equals_set()).then_some((arg, 0));
                continue;
            };
            (arg, 0, value, true)
        } else if options && let Some(child) = cmd.find_subcommand(word.as_str()) {
            if child.is_hide_set()
                || !child
                    .get_name_and_visible_aliases()
                    .contains(&word.as_str())
            {
                return Err(format!("hidden command {word}"));
            }
            matched = matched.and_then(|m| m.subcommand_matches(child.get_name()));
            cmd = child;
            depth += 1;
            positions = positional_slots(cmd, matched).peekable();
            continue;
        } else {
            let &(arg, slot) = positions
                .peek()
                .filter(|(arg, _)| !arg.is_hide_set())
                .ok_or_else(|| format!("unexpected command or argument {word}"))?;
            (arg, slot, word.as_str(), false)
        };
        if arg.is_positional() {
            positions.next();
            if arg.is_trailing_var_arg_set() {
                options = false;
            }
        }
        if !attached {
            if arg
                .get_value_terminator()
                .is_some_and(|term| term.as_str() == value)
            {
                continue;
            }
            if slot + 1 < arg.get_num_args().unwrap().max_values()
                && (!arg.is_positional()
                    || positions
                        .peek()
                        .is_some_and(|(next, _)| next.get_id() == arg.get_id()))
            {
                pending = Some((arg, slot + 1));
            }
        }
        if value.contains(['<', '>']) {
            let expected = arg
                .get_value_names()
                .and_then(|names| names.get(slot).or_else(|| names.last()))
                .map_or(arg.get_id().as_str(), |name| name.as_str());
            if value != format!("<{expected}>") {
                return Err(format!("expected <{expected}>, found {value}"));
            }
            placeholders.push((depth, arg.get_id().clone(), value.to_owned()));
        } else {
            let choices = arg.get_possible_values();
            let ignore_case = arg.is_ignore_case_set();
            for part in value.split(|c| Some(c) == arg.get_value_delimiter()) {
                // PossibleValue::matches also accepts aliases, which clap omits from help.
                if let Some(choice) = choices.iter().find(|v| v.matches(part, ignore_case))
                    && (choice.is_hide_set()
                        || !PossibleValue::new(choice.get_name().to_owned())
                            .matches(part, ignore_case))
                {
                    return Err(format!("hidden value for {}", arg.get_id()));
                }
            }
        }
    }
    app.check_example_args(&words, &placeholders)?;
    Ok(placeholders.is_empty().then_some(words))
}
