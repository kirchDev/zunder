use clap::{Arg, Command, Subcommand};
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
        let example = parse(&tree, text)
            .and_then(|(words, literal)| {
                app.check_args(&words)?;
                Ok(Example {
                    line,
                    literal: literal.then_some(words),
                })
            })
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
                if !ch.is_alphanumeric() && !"-_./:=,+@%<>".contains(ch) {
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

fn parse(mut cmd: &Command, text: &str) -> Result<(Vec<String>, bool), String> {
    let mut words = tokenize(text)?;
    let mut positional = 1;
    let mut options = true;
    let mut literal = true;
    let mut pending = None;
    for word in &mut words[1..] {
        let (arg, name, value) = if let Some(arg) = pending.take() {
            (arg, None, word.as_str())
        } else if options && word == "--" {
            options = false;
            continue;
        } else if options && word.starts_with('-') && word != "-" {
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
                pending = Some(arg);
                continue;
            };
            (arg, Some(flag), value)
        } else if options && let Some(child) = cmd.find_subcommand(word.as_str()) {
            if child.is_hide_set()
                || !child
                    .get_name_and_visible_aliases()
                    .contains(&word.as_str())
            {
                return Err(format!("hidden command {word}"));
            }
            cmd = child;
            positional = 1;
            continue;
        } else {
            let arg = cmd
                .get_positionals()
                .find(|a| a.get_index() == Some(positional) && !a.is_hide_set())
                .ok_or_else(|| format!("unexpected command or argument {word}"))?;
            if arg.get_num_args().unwrap().max_values() == 1 {
                positional += 1;
            }
            (arg, None, word.as_str())
        };
        if value.contains(['<', '>']) {
            literal = false;
            let sample = placeholder(arg, value)?;
            *word = match name {
                Some(name) => format!("{name}={sample}"),
                None => sample,
            };
        } else if arg
            .get_possible_values()
            .iter()
            .any(|v| v.is_hide_set() && v.matches(value, arg.is_ignore_case_set()))
        {
            return Err(format!("hidden value for {}", arg.get_id()));
        }
    }
    if let Some(arg) = pending {
        return Err(format!("missing value for {}", arg.get_id()));
    }
    Ok((words, literal))
}

fn placeholder(arg: &Arg, value: &str) -> Result<String, String> {
    let expected = arg
        .get_value_names()
        .and_then(|names| names.first())
        .map_or_else(|| arg.get_id().to_string(), ToString::to_string)
        .to_uppercase();
    if value != format!("<{expected}>") {
        return Err(format!("expected <{expected}>, found {value}"));
    }
    if let Some(choice) = arg
        .get_possible_values()
        .into_iter()
        .find(|v| !v.is_hide_set())
    {
        return Ok(choice.get_name().into());
    }
    Ok(match arg.get_id().as_str() {
        "zunder.format" => "human",
        "zunder.schema" => "v1",
        _ => "1",
    }
    .into())
}
